//! Piped platform-shell sessions. The task owns the process tree until it exits.
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, OnceLock, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering}},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    process::ChildStdin,
    sync::{Mutex, Notify, mpsc},
};
use tokio_util::sync::CancellationToken;
use crate::{
    server::agent_service::AgentServiceState,
    tools::{
        process_sandbox::ExecutionBoundary,
        shell_liveness::{
            DEFAULT_STALL_THRESHOLD_SECS, LivenessTracker, MAX_STALL_THRESHOLD_SECS,
            MIN_STALL_THRESHOLD_SECS, SessionLivenessSnapshot, ShellStallNotice,
        },
    },
};

pub const TOOLS: &[&str] = &["exec_command", "write_stdin", "kill_session"];
pub const PROGRAM_OUTPUT_LIMIT: usize = 8 * 1024 * 1024;
const DEFAULT_YIELD_MS: u64 = 180_000;
const BACKGROUND_YIELD_MS: u64 = 500;
const MAX_YIELD_MS: u64 = 600_000;
const DEFAULT_IDLE_POLL_LIMIT_MS: u64 = 180_000;
const DEFAULT_IDLE_POLL_LIMIT_COUNT: usize = 12;
const COMPLETION_TAIL_MAX_BYTES: usize = 8 * 1024;
const STALL_TAIL_MAX_BYTES: usize = 4 * 1024;

/// Event-driven completion payload emitted when a backgrounded or long-running
/// `exec_command` finishes after returning `running: true`.
#[derive(Clone, Debug)]
pub struct ShellCompletionNotice {
    pub session_id: String,
    pub cmd: String,
    pub workdir: String,
    pub exit_code: Option<i32>,
    pub termination_reason: Option<String>,
    pub duration_ms: u64,
    pub stdout_tail: String,
    pub stderr_tail: String,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub output_asset: Value,
}
#[derive(Debug)]
pub struct OutputCapacityError(pub Value);
impl std::fmt::Display for OutputCapacityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}", self.0) }
}
impl std::error::Error for OutputCapacityError {}
pub fn is_tool(name: &str) -> bool { TOOLS.contains(&name) }

struct Completion {
    exit_code: Option<i32>,
    error: Option<String>,
    reason: Option<String>,
}
struct StartupLease(Option<CancellationToken>);
impl Drop for StartupLease {
    fn drop(&mut self) { if let Some(cancel) = &self.0 { cancel.cancel(); } }
}
#[derive(Default)]
struct Cursor {
    stdout: usize,
    stderr: usize,
    out_decoder: Decoder,
    err_decoder: Decoder,
    idle_polls: usize,
    idle_elapsed_ms: u64,
    last_out_bytes: u64,
    last_err_bytes: u64,
}
struct Session {
    id: String,
    host: PathBuf,
    workspace: PathBuf,
    task: String,
    turn: usize,
    owner: Option<String>,
    command: String,
    cwd: PathBuf,
    dir: PathBuf,
    started: Instant,
    stdin: Mutex<Option<ChildStdin>>,
    cursor: Mutex<Cursor>,
    operation: Mutex<()>,
    completion: Mutex<Completion>,
    finished: AtomicBool,
    detached: bool,
    notify_on_exit: AtomicBool,
    stall_threshold_ms: AtomicU64,
    last_output_at_ms: AtomicU64,
    stdout_total_bytes: AtomicU64,
    stderr_total_bytes: AtomicU64,
    group: Arc<std::sync::Mutex<Option<crate::tools::project_process::ProcessGroup>>>,
    liveness: Mutex<LivenessTracker>,
    latest_liveness: Mutex<Option<SessionLivenessSnapshot>>,
    changed: Notify,
    stop: mpsc::UnboundedSender<String>,
    interval: Option<Arc<Interval>>,
    had_truncation: AtomicBool,
    archive: Mutex<Option<(u64,u64,bool,Value)>>,
}
// Commands from one task/turn share a before/after interval while their
// lifetimes overlap. A background server can therefore be probed by another
// command without falsely attributing the server's writes to that probe.
struct Interval {
    id: String,
    task: String,
    turn: usize,
    remaining: AtomicUsize,
    commands: AtomicUsize,
    settled: AtomicBool,
    snapshot: Mutex<Option<crate::tools::workspace_changes::ShellSnapshot>>,
    slot: IntervalSlot,
    owners: std::sync::Mutex<BTreeSet<String>>,
}
type IntervalSlot = Arc<Mutex<Option<Arc<Interval>>>>;
type IntervalKey = (PathBuf, PathBuf, String, usize);
type IntervalSlots = BTreeMap<IntervalKey, std::sync::Weak<Mutex<Option<Arc<Interval>>>>>;
static INTERVALS: OnceLock<std::sync::Mutex<IntervalSlots>> = OnceLock::new();
fn interval_slot(key: IntervalKey) -> IntervalSlot {
    let mut slots = INTERVALS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    slots.retain(|_, slot| slot.strong_count() > 0);
    if let Some(slot) = slots.get(&key).and_then(std::sync::Weak::upgrade) {
        return slot;
    }
    let slot = IntervalSlot::default();
    slots.insert(key, Arc::downgrade(&slot));
    slot
}

#[derive(Debug, Clone, Copy)]
struct LaunchFailure {
    attempts: usize,
}
static LAUNCH_FAILURES: OnceLock<std::sync::Mutex<BTreeMap<String, LaunchFailure>>> = OnceLock::new();

fn launch_failure_key(host: &Path, task: &str, turn: usize, owner: Option<&str>) -> String {
    format!("{}\0{task}\0{turn}\0{}", host.display(), owner.unwrap_or("main"))
}

fn shell_command_limit() -> usize {
    #[cfg(unix)]
    {
        let limit = unsafe { libc::sysconf(libc::_SC_ARG_MAX) };
        if limit > 0 { (limit as usize).saturating_sub(128 * 1024) } else { 512 * 1024 }
    }
    #[cfg(windows)]
    { 24 * 1024 }
}

fn launch_failure(host: &Path, task: &str, turn: usize, owner: Option<&str>, command_bytes: usize, limit: usize) -> anyhow::Error {
    let key = launch_failure_key(host, task, turn, owner);
    let mut failures = LAUNCH_FAILURES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let attempts = failures.entry(key).and_modify(|failure| failure.attempts += 1)
        .or_insert(LaunchFailure { attempts: 1 }).attempts;
    if attempts > 1 {
        anyhow!("REPEATED_NO_PROGRESS: shell launch failed {attempts} times for the same task turn because the command is too large ({command_bytes} bytes; safe limit {limit}). No process started. Change the command or split it before retrying.")
    } else {
        anyhow!("SHELL_COMMAND_TOO_LARGE: command plus shell overhead is {command_bytes} bytes, above the safe launch limit {limit}. The process was not started; split the command before retrying.")
    }
}

fn clear_launch_failure(host: &Path, task: &str, turn: usize, owner: Option<&str>) {
    let key = launch_failure_key(host, task, turn, owner);
    if let Some(failures) = LAUNCH_FAILURES.get() {
        failures.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
    }
}

fn is_argument_list_too_long(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}");
    text.contains("Argument list too long") || text.contains("os error 7")
}

async fn begin_interval(state: &AgentServiceState, workspace: &crate::tools::Workspace,
    task: &str, turn: usize, owner:Option<&str>, cancel: &CancellationToken) -> Result<Arc<Interval>> {
    let root = workspace.root().canonicalize()?;
    let host = state.workspace.root().canonicalize()?;
    let owner = if let Some(id) = owner {
        let conn = crate::server::agent_service::open_db(&host)?;
        let frame = crate::runtime::function_frames::get(&conn, task, id)?;
        frame.metadata["parallel_owner"].as_str().unwrap_or("@main").to_owned()
    } else { "@main".into() };
    let slot = interval_slot((root, host, task.into(), turn));
    let mut current = slot.lock().await;
    ensure!(!cancel.is_cancelled(), "shell task cancelled");
    if let Some(interval) = current.as_ref() {
        interval.remaining.fetch_add(1, Ordering::AcqRel);
        interval.commands.fetch_add(1, Ordering::AcqRel);
        interval.owners.lock().unwrap_or_else(|e| e.into_inner()).insert(owner);
        return Ok(interval.clone());
    }
    let before = crate::tools::workspace_changes::shell_begin_cancellable(state, workspace, task, turn, cancel).await?;
    let interval = Arc::new(Interval {
        id: before.token().to_owned(),
        task:task.into(), turn, remaining:AtomicUsize::new(1), commands:AtomicUsize::new(1),
        settled:AtomicBool::new(false),
        snapshot:Mutex::new(Some(before)), slot:slot.clone(),
        owners:std::sync::Mutex::new(BTreeSet::from([owner])),
    });
    *current = Some(interval.clone());
    Ok(interval)
}

async fn finish_interval(state: &AgentServiceState, workspace: &crate::tools::Workspace, interval: Option<&Interval>) -> Result<()> {
    let Some(interval) = interval else { return Ok(()) };
    let mut current = interval.slot.lock().await;
    if interval.remaining.fetch_sub(1, Ordering::AcqRel) != 1 { return Ok(()); }
    let before = interval.snapshot.lock().await.take().context("shell interval already finished")?;
    let owners = interval.owners.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect::<Vec<_>>();
    let result = crate::tools::workspace_changes::shell_finish(state, workspace, &interval.task, interval.turn, before, &interval.id, &owners).await;
    *current = None;
    interval.settled.store(true, Ordering::Release);
    result.map(|_| ())
}
static SESSIONS: OnceLock<Mutex<BTreeMap<String, Arc<Session>>>> = OnceLock::new();
fn sessions() -> &'static Mutex<BTreeMap<String, Arc<Session>>> { SESSIONS.get_or_init(Default::default) }

type NoticeEntry = (PathBuf, String, Option<String>, ShellCompletionNotice);
static COMPLETED_NOTICES: OnceLock<Mutex<Vec<NoticeEntry>>> = OnceLock::new();
fn completed_notices() -> &'static Mutex<Vec<NoticeEntry>> {
    COMPLETED_NOTICES.get_or_init(Default::default)
}

static COMPLETION_NOTIFY: OnceLock<Notify> = OnceLock::new();
/// Wakes any waiting agent turn immediately when a background shell session finishes.
pub fn completion_notifier() -> &'static Notify {
    COMPLETION_NOTIFY.get_or_init(Notify::new)
}

fn normalized_host(host: &Path) -> PathBuf {
    host.canonicalize().unwrap_or_else(|_| host.to_path_buf())
}

fn owner_matches(session_owner: Option<&str>, requested: Option<&str>) -> bool {
    match (session_owner.filter(|s| *s != "main"), requested.filter(|s| *s != "main")) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

async fn read_tail_utf8(path: &Path, max_bytes: usize) -> (String, u64) {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return (String::new(), 0);
    };
    let Ok(meta) = file.metadata().await else {
        return (String::new(), 0);
    };
    let total = meta.len();
    if total == 0 {
        return (String::new(), 0);
    }
    let start = total.saturating_sub(max_bytes as u64);
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return (String::new(), total);
    }
    let mut buf = Vec::with_capacity((total - start) as usize);
    if file.read_to_end(&mut buf).await.is_err() {
        return (String::new(), total);
    }
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        if let Some(nl) = text.find('\n') {
            text = format!("...[truncated earlier output]\n{}", &text[nl + 1..]);
        } else {
            text = format!("...[truncated earlier output] {text}");
        }
    }
    (text.replace("\r\n", "\n"), total)
}

async fn enqueue_completion_notice(session: &Session, output_asset: Value) {
    let (stdout_tail, stdout_bytes) =
        read_tail_utf8(&session.dir.join("stdout"), COMPLETION_TAIL_MAX_BYTES).await;
    let (stderr_tail, stderr_bytes) =
        read_tail_utf8(&session.dir.join("stderr"), COMPLETION_TAIL_MAX_BYTES).await;
    let (exit_code, termination_reason) = {
        let comp = session.completion.lock().await;
        (comp.exit_code, comp.reason.clone())
    };
    let notice = ShellCompletionNotice {
        session_id: session.id.clone(),
        cmd: session.command.clone(),
        workdir: crate::tools::file_edit::display_path(&session.cwd),
        exit_code,
        termination_reason,
        duration_ms: session.started.elapsed().as_millis() as u64,
        stdout_tail,
        stderr_tail,
        stdout_bytes,
        stderr_bytes,
        output_asset,
    };
    completed_notices().lock().await.push((
        session.host.clone(),
        session.task.clone(),
        session.owner.clone(),
        notice,
    ));
    completion_notifier().notify_waiters();
}

/// Drain all finished background shell completion callbacks for `(host, task, owner)`.
pub async fn take_completed_notices(
    host: &Path,
    task: &str,
    owner: Option<&str>,
) -> Vec<ShellCompletionNotice> {
    let host = normalized_host(host);
    let mut guard = completed_notices().lock().await;
    let mut matched = Vec::new();
    let mut remaining = Vec::with_capacity(guard.len());
    for entry in guard.drain(..) {
        if entry.0 == host && entry.1 == task && owner_matches(entry.2.as_deref(), owner) {
            matched.push(entry.3);
        } else {
            remaining.push(entry);
        }
    }
    *guard = remaining;
    matched
}

/// True while any `exec_command` session for `(host, task, owner)` is running in the
/// background and armed to fire a completion callback upon exit.
pub async fn has_pending_background_sessions(
    host: &Path,
    task: &str,
    owner: Option<&str>,
) -> bool {
    let host = normalized_host(host);
    let guard = sessions().lock().await;
    guard.values().any(|s| {
        s.host == host
            && s.task == task
            && owner_matches(s.owner.as_deref(), owner)
            && !s.detached
            && s.notify_on_exit.load(Ordering::Acquire)
            && !s.finished.load(Ordering::Acquire)
    })
}

/// Return the latest in-memory liveness snapshots for active background shell sessions
/// without issuing any OS sampling or SQLite writes.
#[allow(dead_code)]
pub async fn active_liveness_snapshots(
    host: &Path,
    task: &str,
    owner: Option<&str>,
) -> Vec<SessionLivenessSnapshot> {
    let host = normalized_host(host);
    let candidates: Vec<Arc<Session>> = {
        let guard = sessions().lock().await;
        guard
            .values()
            .filter(|s| {
                s.host == host
                    && s.task == task
                    && owner_matches(s.owner.as_deref(), owner)
                    && !s.detached
                    && !s.finished.load(Ordering::Acquire)
            })
            .cloned()
            .collect()
    };
    let mut out = Vec::with_capacity(candidates.len());
    for s in candidates {
        if let Some(snap) = s.latest_liveness.lock().await.clone() {
            out.push(snap);
        }
    }
    out
}

/// Sample liveness across all pending background shell sessions for `(host, task, owner)`.
///
/// Updates each session's in-memory `latest_liveness` snapshot (without writing to SQLite)
/// and returns `(snapshots, soft_stall_notices)`. Never kills any process.
pub async fn sample_background_liveness(
    host: &Path,
    task: &str,
    owner: Option<&str>,
) -> (Vec<SessionLivenessSnapshot>, Vec<ShellStallNotice>) {
    let host = normalized_host(host);
    let candidates: Vec<Arc<Session>> = {
        let guard = sessions().lock().await;
        guard
            .values()
            .filter(|s| {
                s.host == host
                    && s.task == task
                    && owner_matches(s.owner.as_deref(), owner)
                    && !s.detached
                    && s.notify_on_exit.load(Ordering::Acquire)
                    && !s.finished.load(Ordering::Acquire)
            })
            .cloned()
            .collect()
    };
    let mut snapshots = Vec::with_capacity(candidates.len());
    let mut stalls = Vec::new();
    for s in candidates {
        if s.finished.load(Ordering::Acquire) {
            continue;
        }
        #[cfg(unix)]
        let accounting = {
            // Copy only the integer PGID under the short lock so `/proc` or `libproc`
            // traversal never contends with termination/cancellation paths.
            let pgid = s
                .group
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().map(|g| g.pgid()));
            match pgid {
                Some(pgid) => tokio::task::spawn_blocking(move || {
                    crate::tools::project_process::ProcessGroup::sample_pgid(pgid)
                })
                .await
                .ok()
                .flatten(),
                None => None,
            }
        };
        #[cfg(windows)]
        let accounting = {
            let group_ref = Arc::clone(&s.group);
            tokio::task::spawn_blocking(move || {
                group_ref
                    .lock()
                    .ok()
                    .and_then(|guard| guard.as_ref().and_then(|g| g.sample_accounting()))
            })
            .await
            .ok()
            .flatten()
        };
        #[cfg(not(any(unix, windows)))]
        let accounting = None;
        let now = Instant::now();
        let stdout_bytes = s.stdout_total_bytes.load(Ordering::Acquire);
        let stderr_bytes = s.stderr_total_bytes.load(Ordering::Acquire);
        let total_bytes = stdout_bytes.saturating_add(stderr_bytes);
        let last_out_ms = s.last_output_at_ms.load(Ordering::Acquire);
        let stall_threshold_ms = s.stall_threshold_ms.load(Ordering::Acquire);
        let workdir_display = crate::tools::file_edit::display_path(&s.cwd);
        let (snapshot, emit_stall, next_check_in_secs) = {
            let mut tracker = s.liveness.lock().await;
            let (_, emit_stall, next_secs) = tracker.evaluate(
                now,
                total_bytes,
                last_out_ms,
                accounting,
                stall_threshold_ms,
            );
            let snap = tracker.build_snapshot(
                now,
                &s.id,
                &s.command,
                &workdir_display,
                stdout_bytes,
                stderr_bytes,
            );
            (snap, emit_stall, next_secs)
        };
        *s.latest_liveness.lock().await = Some(snapshot.clone());
        if emit_stall && !s.finished.load(Ordering::Acquire) {
            let (stdout_tail, _) =
                read_tail_utf8(&s.dir.join("stdout"), STALL_TAIL_MAX_BYTES).await;
            let (stderr_tail, _) =
                read_tail_utf8(&s.dir.join("stderr"), STALL_TAIL_MAX_BYTES).await;
            stalls.push(ShellStallNotice {
                snapshot: snapshot.clone(),
                stdout_tail,
                stderr_tail,
                next_check_in_secs,
            });
        }
        snapshots.push(snapshot);
    }
    (snapshots, stalls)
}

pub async fn active(workspace: &Path) -> Option<String> {
    let root = workspace.canonicalize().ok()?;
    sessions().lock().await.values()
        .find(|s| s.workspace == root && !s.finished.load(Ordering::Acquire)).map(|s| s.id.clone())
}

/// Wait briefly for this task's own write-capable shells, never for another task.
/// Destructive callers still check the durable markers with the workspace lock held.
pub(crate) async fn wait_for_own_writers(workspace: &Path, host: &Path, task: &str) -> Result<()> {
    let root = workspace.canonicalize()?;
    let host = host.canonicalize()?;
    let live = sessions().lock().await.values().filter(|s|
        s.workspace == root && s.interval.is_some() && !s.finished.load(Ordering::Acquire)
    ).cloned().collect::<Vec<_>>();
    if live.iter().any(|s| s.host != host || s.task != task) { return Ok(()); }
    let _ = tokio::time::timeout(Duration::from_millis(2_500), async {
        for session in live {
            wait_finished(&session, Duration::from_secs(3)).await;
        }
    }).await;
    Ok(())
}

async fn owned(host: &Path, task: &str, id: &str) -> Result<Arc<Session>> {
    let s = sessions().lock().await.get(id).cloned()
        .context("SHELL_SESSION_NOT_FOUND: the session ended on a previous host or the id is invalid")?;
    ensure!(s.host == host.canonicalize()? && s.task == task, "SHELL_SESSION_SCOPE_DENIED");
    Ok(s)
}

/// Native shell calls and flow-library calls enter the same session implementation.
#[allow(clippy::too_many_arguments)]
pub async fn execute(
    state: &AgentServiceState, workspace: &crate::tools::Workspace,
    task: &str, turn: usize, owner: Option<&str>, name: &str, args: &Value,
    cancel: &CancellationToken, ban_execution: bool,
) -> Result<Value> {
    execute_with_delivery(state,workspace,task,turn,owner,name,args,cancel,ban_execution,false).await
}

#[allow(clippy::too_many_arguments)]
pub async fn execute_program(
    state:&AgentServiceState,workspace:&crate::tools::Workspace,task:&str,turn:usize,
    owner:Option<&str>,name:&str,args:&Value,cancel:&CancellationToken,ban_execution:bool,
) -> Result<Value> {
    execute_with_delivery(state,workspace,task,turn,owner,name,args,cancel,ban_execution,true).await
}

#[allow(clippy::too_many_arguments)]
async fn execute_with_delivery(
    state:&AgentServiceState,workspace:&crate::tools::Workspace,task:&str,turn:usize,
    owner:Option<&str>,name:&str,args:&Value,cancel:&CancellationToken,ban_execution:bool,program:bool,
) -> Result<Value> {
    ensure!(args.is_object(), "shell arguments must be an object");
    ensure!(!ban_execution && ExecutionBoundary::for_mode(state.permission_mode) != ExecutionBoundary::ReadOnly,
        "permission_denied: process tools are unavailable in read-only sessions");
    ensure!(!cancel.is_cancelled(), "shell task cancelled");
    let mut request_lease = StartupLease(None);
    let s = match name {
        "exec_command" => {
            // Startup must reach its supervisor or rollback even if the request
            // future is dropped halfway through registration or snapshotting.
            let child_cancel = cancel.child_token();
            request_lease.0 = Some(child_cancel.clone());
            let state = state.clone();
            let workspace = crate::tools::Workspace::new(workspace.root())?;
            let (task, owner, args) = (task.to_owned(), owner.map(str::to_owned), args.clone());
            let sandbox_ctx = crate::tools::process_sandbox::current_tool_sandbox();
            let result = tokio::spawn(async move {
                crate::tools::process_sandbox::scope_optional_tool_sandbox(
                    sandbox_ctx,
                    launch(&state,&workspace,&task,turn,owner.as_deref(),&args,&child_cancel),
                ).await
            }).await.context("shell startup task failed")??;
            result
        },
        "write_stdin" | "kill_session" => {
            let id = args["session_id"].as_str().context("session_id is required")?;
            owned(state.workspace.root(), task, id).await?
        }
        _ => anyhow::bail!("unknown shell tool"),
    };
    if name == "kill_session" {
        s.notify_on_exit.store(false, Ordering::Release);
        let _ = s.stop.send("requested_stop".into());
    }
    let _operation = s.operation.lock().await;
    let wrote_stdin = if name == "write_stdin" {
        if let Some(chars) = args["chars"].as_str().filter(|v| !v.is_empty()) {
            ensure!(!s.finished.load(Ordering::Acquire), "shell session has already exited");
            let mut input = s.stdin.lock().await;
            let input = input.as_mut().context("SHELL_STDIN_CLOSED: this command was started without standard input. To send it chars, start it with exec_command {stdin:true}.")?;
            tokio::select! {
                result = async { input.write_all(chars.as_bytes()).await?; input.flush().await } => result?,
                _ = cancel.cancelled() => anyhow::bail!("shell task cancelled"),
            }
            true
        } else {
            false
        }
    } else {
        false
    };
    let detach = name == "exec_command" && args["detach"].as_bool().unwrap_or(false);
    let background =
        name == "exec_command" && (args["background"].as_bool().unwrap_or(false) || detach);
    let default_wait = if background { BACKGROUND_YIELD_MS } else { DEFAULT_YIELD_MS };
    let duration = if name == "kill_session" { 10_000 } else {
        args["yield_time_ms"].as_u64().unwrap_or(default_wait).min(MAX_YIELD_MS)
    };
    let wait_started = Instant::now();
    tokio::select! {
        _ = wait_finished(&s, Duration::from_millis(duration)) => {},
        _ = cancel.cancelled() => { let _ = s.stop.send("task_cancelled".into()); },
    }
    let wait_elapsed_ms = wait_started.elapsed().as_millis() as u64;
    // Arm event-driven exit callback whenever non-detached `exec_command` returns while still running.
    if program && name == "exec_command" && !s.detached && !s.finished.load(Ordering::Acquire) {
        s.notify_on_exit.store(true, Ordering::Release);
        // Race-free check: if the process exited between the check above and arming.
        if s.finished.load(Ordering::Acquire) && s.notify_on_exit.swap(false, Ordering::AcqRel) {
            let asset = s
                .archive
                .lock()
                .await
                .as_ref()
                .map(|(_, _, _, v)| v.clone())
                .unwrap_or(Value::Null);
            enqueue_completion_notice(&s, asset).await;
        }
    }
    let is_idle_poll = program
        && name == "write_stdin"
        && !wrote_stdin
        && args["stream"].as_str().is_none();
    let result = response(&s, args, program, is_idle_poll, wait_elapsed_ms).await;
    if result.is_ok() { request_lease.0.take(); }
    result
}

async fn wait_finished(s: &Session, duration: Duration) {
    let _ = tokio::time::timeout(duration, async {
        loop {
            let notified = s.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if s.finished.load(Ordering::Acquire) { break; }
            notified.await;
        }
    }).await;
}

#[allow(clippy::too_many_arguments)]
async fn launch(
    state: &AgentServiceState, workspace: &crate::tools::Workspace, task: &str,
    turn: usize, owner: Option<&str>, args: &Value, cancel: &CancellationToken,
) -> Result<Arc<Session>> {
    let cmd_text = args["cmd"].as_str().filter(|s| !s.trim().is_empty()).context("cmd is required")?;
    crate::tools::process_sandbox::check_secret_reference(cmd_text)?;
    let root = workspace.root().canonicalize()?;
    let cwd_raw = args["workdir"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(".");
    let cwd = root.join(cwd_raw).canonicalize().context("shell workdir does not exist")?;
    ensure!(cwd.is_dir(), "shell workdir must be a directory");
    let boundary = ExecutionBoundary::for_mode(state.permission_mode);
    ensure!(
        boundary == ExecutionBoundary::Host
            || cwd.starts_with(&root)
            || crate::tools::process_sandbox::is_extra_writable_dir(&cwd),
        "OUTSIDE_WORKSPACE_DENIED: shell workdir requires directory approval"
    );
    let environment = crate::tools::shell_environment::resolve()?;
    let tracking_workspace = crate::tools::Workspace::new(workspace.root())?;
    let id = format!("shell_{}", crate::server::agent_service::uuid_like());
    let host = state.workspace.root().canonicalize()?;
    let dir = host.join(".codex-workspace-mcp/shell-sessions").join(&id);
    tokio::fs::create_dir_all(&dir).await?;
    for stream in ["stdout", "stderr"] { tokio::fs::File::create(dir.join(stream)).await?; }
    let mut command = crate::tools::process_sandbox::command(&environment.executable, &root, &cwd, boundary)?;
    #[cfg(windows)]
    {
        // Execute via clean UTF-8 .ps1 files with `-File` instead of inline
        // `-Command "... Invoke-Expression ..."` to avoid AV/AMSI fileless IEX alerts
        // and command-line escaping/encoding bugs.
        let (run_ps1, cmd_ps1) = write_pwsh_session_scripts(&dir, cmd_text).await?;
        let _ = cmd_ps1;
        let run_ps1_arg = crate::tools::file_edit::display_path(&run_ps1);
        command.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &run_ps1_arg,
        ]);
    }
    #[cfg(not(windows))]
    command.args(["--noprofile", "--norc", "-c", cmd_text]);
    // A command gets no standard input unless it asked to be sent some. With
    // a pipe left open, tools that read stdin when given no file waited on it
    // for good (2026-11-13: `rg pattern` with no path slept 9 minutes while
    // its module polled every 30 seconds).
    let input = if args["stdin"].as_bool().unwrap_or(false) { Stdio::piped() } else { Stdio::null() };
    command.current_dir(&cwd).stdin(input).stdout(Stdio::piped()).stderr(Stdio::piped())
        .kill_on_drop(true);
    environment.apply_environment(&mut command)?;
    command.env_remove("BASH_ENV").env_remove("ENV")
        .env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8")
        .env("GIT_TERMINAL_PROMPT", "0").env("NO_COLOR", "1");
    #[cfg(not(windows))]
    command.env("LANG", "C.UTF-8").env("PAGER", "cat");
    crate::tools::project_process::prepare_process_group(&mut command);
    ensure!(!cancel.is_cancelled(), "shell task cancelled");
    let limit = shell_command_limit();
    let command_bytes = cmd_text.len() + environment.executable.to_string_lossy().len() + 4096;
    if command_bytes > limit {
        return Err(launch_failure(&host, task, turn, owner, command_bytes, limit));
    }
    let detach = args["detach"].as_bool().unwrap_or(false);
    let stall_timeout_secs = match args.get("stall_timeout_secs").and_then(Value::as_u64) {
        Some(0) => 0,
        Some(secs) => secs.clamp(MIN_STALL_THRESHOLD_SECS, MAX_STALL_THRESHOLD_SECS),
        None => DEFAULT_STALL_THRESHOLD_SECS,
    };
    let stall_threshold_ms = stall_timeout_secs.saturating_mul(1000);
    // Finish the tracking interval even when process startup fails.
    // Detached long-lived services do not pin the turn's workspace-change interval.
    let interval = if detach {
        None
    } else {
        Some(begin_interval(state, workspace, task, turn, owner, cancel).await?)
    };
    if cancel.is_cancelled() {
        finish_interval(state, workspace, interval.as_deref()).await?;
        anyhow::bail!("shell task cancelled");
    }
    let mut child = match command.spawn().context("could not launch platform shell") {
        Ok(child) => child,
        Err(error) => {
            finish_interval(state, workspace, interval.as_deref()).await?;
            if is_argument_list_too_long(&error) {
                return Err(launch_failure(&host, task, turn, owner, command_bytes, limit));
            }
            return Err(error);
        }
    };
    clear_launch_failure(&host, task, turn, owner);
    let group = match crate::tools::project_process::ProcessGroup::attach(&child) {
        Ok(group) => group,
        Err(error) => {
            let _ = child.kill().await;
            finish_interval(state, workspace, interval.as_deref()).await?;
            return Err(error);
        }
    };
    let (stop, mut stopped) = mpsc::unbounded_channel();
    let record = match crate::tools::project_process::ShellRecord::register(
        &root, &cwd, &id, child.id().unwrap_or_default(), cmd_text,
        stop.clone(),
    ).await {
        Ok(record) => Arc::new(record),
        Err(error) => {
            let _ = group.terminate();
            let _ = child.wait().await;
            finish_interval(state, workspace, interval.as_deref()).await?;
            return Err(error);
        }
    };
    let started = Instant::now();
    let shared_group = Arc::new(std::sync::Mutex::new(Some(group)));
    let s = Arc::new(Session {
        id:id.clone(), host, workspace:root, task:task.into(), turn,
        owner:Some(owner.unwrap_or("main").to_owned()), command:cmd_text.into(), cwd, dir,
        started, stdin:Mutex::new(child.stdin.take()), cursor:Mutex::new(Cursor::default()),
        operation:Mutex::new(()), completion:Mutex::new(Completion { exit_code:None,error:None,reason:None }),
        finished:AtomicBool::new(false), detached:detach, notify_on_exit:AtomicBool::new(false),
        stall_threshold_ms:AtomicU64::new(stall_threshold_ms),
        last_output_at_ms:AtomicU64::new(0),
        stdout_total_bytes:AtomicU64::new(0),
        stderr_total_bytes:AtomicU64::new(0),
        group:Arc::clone(&shared_group),
        liveness:Mutex::new(LivenessTracker::new(started)),
        latest_liveness:Mutex::new(None),
        changed:Notify::new(), stop, interval,
        had_truncation:AtomicBool::new(false), archive:Mutex::new(None),
    });
    sessions().lock().await.insert(id, s.clone());
    let out = child.stdout.take().context("shell stdout missing")?;
    let err = child.stderr.take().context("shell stderr missing")?;
    let out = tokio::spawn(pump(out, s.clone(), record.clone(), "stdout"));
    let err = tokio::spawn(pump(err, s.clone(), record.clone(), "stderr"));
    let session = s.clone();
    let state = state.clone();
    let workspace = tracking_workspace;
    let cancel = cancel.clone();
    tokio::spawn(async move {
        let terminate_group = |shared: &Arc<std::sync::Mutex<Option<crate::tools::project_process::ProcessGroup>>>| {
            if let Ok(guard) = shared.lock()
                && let Some(grp) = guard.as_ref()
            {
                let _ = grp.terminate();
            }
        };
        let (status, reason) = tokio::select! {
            status = child.wait() => (status, None),
            reason = stopped.recv() => {
                let reason = reason.unwrap_or_else(|| "host_shutdown".into());
                terminate_group(&shared_group);
                (child.wait().await, Some(reason))
            }
            _ = cancel.cancelled() => {
                terminate_group(&shared_group);
                (child.wait().await, Some("task_cancelled".into()))
            }
        };
        // Reap descendants even when the shell itself has already exited.
        if let Ok(mut guard) = shared_group.lock()
            && let Some(grp) = guard.take()
        {
            let _ = grp.terminate();
            drop(grp);
        }
        let mut errors = Vec::new();
        for reader in [out, err] {
            match reader.await {
                Ok(Ok(())) => {},
                other => errors.push(format!("shell output capture failed: {other:?}")),
            }
        }
        let exit_code = match status { Ok(status) => status.code(), Err(error) => { errors.push(error.to_string()); None } };
        if let Err(error) = finish_interval(&state, &workspace, session.interval.as_deref()).await {
            errors.push(format!("change tracking failed: {error:#}"));
        }
        // Completion must publish the final output even if nobody polls again.
        // Raw logs remain recoverable when archival itself fails.
        let archived = async {
            let out_bytes = tokio::fs::metadata(session.dir.join("stdout")).await?.len();
            let err_bytes = tokio::fs::metadata(session.dir.join("stderr")).await?.len();
            archive_output(&session,out_bytes,err_bytes,true).await
        }.await;
        let final_asset = match archived {
            Ok(reference) => reference,
            Err(error) => { errors.push(format!("output archival failed: {error:#}")); Value::Null }
        };
        if let Err(error) = (|| -> Result<()> {
            let mut conn = crate::server::agent_service::open_db(&session.host)?;
            let tx = conn.transaction()?;
            crate::server::agent_service::append_event_tx(&tx,&session.task,"shell/end",
                &json!({"session_id":session.id,"turn":session.turn,"exit_code":exit_code,"task_node_id":session.owner.as_deref().filter(|id|*id!="main"),
                    "termination_reason":reason,"output_asset":final_asset,"errors":errors}),None)?;
            tx.commit()?;
            Ok(())
        })() { errors.push(format!("shell end record failed: {error:#}")); }
        record.finish(exit_code, reason.clone()).await;
        *session.completion.lock().await = Completion {
            exit_code, reason, error:(!errors.is_empty()).then(|| errors.join("\n")),
        };
        session.stdin.lock().await.take();
        session.finished.store(true, Ordering::Release);
        session.changed.notify_waiters();
        if session.notify_on_exit.swap(false, Ordering::AcqRel) {
            enqueue_completion_notice(&session, final_asset).await;
        }
    });
    Ok(s)
}

#[cfg(any(windows, test))]
fn pwsh_wrapper_script() -> &'static str {
    concat!(
        "\u{feff}",
        "try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}\r\n",
        "$OutputEncoding = [System.Text.UTF8Encoding]::new($false)\r\n",
        "$LASTEXITCODE = $null\r\n",
        "try {\r\n",
        "    & (Join-Path $PSScriptRoot 'cmd.ps1')\r\n",
        "    $__grow_ok = $?\r\n",
        "} catch {\r\n",
        "    Write-Error -ErrorRecord $_\r\n",
        "    exit 1\r\n",
        "}\r\n",
        "if ($null -ne $LASTEXITCODE) { exit ([int]$LASTEXITCODE) }\r\n",
        "if ($__grow_ok) { exit 0 } else { exit 1 }\r\n"
    )
}

#[cfg(any(windows, test))]
async fn write_pwsh_session_scripts(dir: &Path, command: &str) -> Result<(PathBuf, PathBuf)> {
    let cmd_ps1 = dir.join("cmd.ps1");
    let run_ps1 = dir.join("run.ps1");
    // Write UTF-8 with BOM so Windows PowerShell / pwsh always parses UTF-8 Chinese paths/text.
    let mut cmd_body = String::with_capacity(command.len() + 3);
    cmd_body.push('\u{feff}');
    cmd_body.push_str(command);
    tokio::fs::write(&cmd_ps1, cmd_body.as_bytes()).await?;
    tokio::fs::write(&run_ps1, pwsh_wrapper_script().as_bytes()).await?;
    Ok((run_ps1, cmd_ps1))
}

async fn pump(
    mut reader: impl tokio::io::AsyncRead + Unpin, s: Arc<Session>,
    record: Arc<crate::tools::project_process::ShellRecord>, stream: &'static str,
) -> Result<()> {
    let raw_file = tokio::fs::OpenOptions::new().append(true).open(s.dir.join(stream)).await?;
    let mut file = tokio::io::BufWriter::with_capacity(64 * 1024, raw_file);
    let mut decoder = Decoder::default();
    let mut buffer = [0u8; 16_384];
    let mut last_flush = Instant::now();
    let mut dirty = false;
    loop {
        let count = if dirty {
            tokio::select! {
                res = reader.read(&mut buffer) => res?,
                _ = tokio::time::sleep(Duration::from_millis(20)) => {
                    file.flush().await?;
                    last_flush = Instant::now();
                    dirty = false;
                    s.changed.notify_waiters();
                    continue;
                }
            }
        } else {
            reader.read(&mut buffer).await?
        };
        if count == 0 { break; }
        let elapsed_ms = s.started.elapsed().as_millis() as u64;
        s.last_output_at_ms.store(elapsed_ms, Ordering::Release);
        if stream == "stdout" {
            s.stdout_total_bytes.fetch_add(count as u64, Ordering::Relaxed);
        } else {
            s.stderr_total_bytes.fetch_add(count as u64, Ordering::Relaxed);
        }
        file.write_all(&buffer[..count]).await?;
        dirty = true;
        if last_flush.elapsed() >= Duration::from_millis(80) {
            file.flush().await?;
            last_flush = Instant::now();
            dirty = false;
        }
        let decoded = decoder.decode(&buffer[..count], false);
        if !decoded.is_empty() {
            s.liveness
                .lock()
                .await
                .record_output_text(stream, &decoded, Instant::now());
        }
        record.push(stream, decoded).await;
        s.changed.notify_waiters();
    }
    if dirty {
        file.flush().await?;
    }
    let tail = decoder.decode(&[], true);
    if !tail.is_empty() {
        s.liveness
            .lock()
            .await
            .record_output_text(stream, &tail, Instant::now());
    }
    record.push(stream, tail).await;
    Ok(())
}

#[derive(Default, Clone)]
pub(crate) struct Decoder {
    pending: Vec<u8>,
    fallback: bool,
    trailing_cr: bool,
}
impl Decoder {
    pub(crate) fn decode(&mut self, bytes: &[u8], ended: bool) -> String {
        let mut text = self.decode_bytes(bytes, ended);
        if self.trailing_cr { text.insert(0, '\r'); self.trailing_cr = false; }
        if !ended && text.ends_with('\r') { text.pop(); self.trailing_cr = true; }
        text.replace("\r\n", "\n")
    }
    fn decode_bytes(&mut self, bytes: &[u8], ended: bool) -> String {
        self.pending.extend_from_slice(bytes);
        if !self.fallback {
            match std::str::from_utf8(&self.pending) {
                Ok(text) => { let text = text.to_owned(); self.pending.clear(); return text; }
                Err(error) if error.error_len().is_none() && !ended => {
                    let prefix = error.valid_up_to();
                    let text = String::from_utf8(self.pending.drain(..prefix).collect()).unwrap();
                    return text;
                }
                Err(_) => self.fallback = true,
            }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::Globalization::{IsDBCSLeadByteEx, MultiByteToWideChar};
            let codepage = 936; // Legacy native programs can still emit GBK.
            let mut count = self.pending.len();
            if !ended {
                let mut index = 0;
                while index < count {
                    let lead = unsafe { IsDBCSLeadByteEx(codepage, self.pending[index]) } != 0;
                    if lead && index + 1 == count { count -= 1; break; }
                    index += if lead { 2 } else { 1 };
                }
            }
            if count == 0 { return String::new(); }
            let bytes: Vec<_> = self.pending.drain(..count).collect();
            let size = unsafe { MultiByteToWideChar(codepage, 0, bytes.as_ptr(), bytes.len() as i32, std::ptr::null_mut(), 0) };
            if size > 0 {
                let mut wide = vec![0u16; size as usize];
                unsafe { MultiByteToWideChar(codepage, 0, bytes.as_ptr(), bytes.len() as i32, wide.as_mut_ptr(), size); }
                return String::from_utf16_lossy(&wide);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        }
        #[cfg(not(windows))]
        { String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned() }
    }
    fn encoding(&self) -> String {
        if !self.fallback { return "utf-8".into(); }
        #[cfg(windows)]
        { "gbk".into() }
        #[cfg(not(windows))]
        { "utf-8-lossy".into() }
    }
}

struct Preview {
    full: Option<String>, head:String, tail:VecDeque<char>,
    head_units:usize, tail_units:usize, total_units:usize, limit:usize,
}
impl Preview {
    fn new(tokens:usize) -> Self {
        Self { full:Some(String::new()),head:String::new(),tail:VecDeque::new(),
            head_units:0,tail_units:0,total_units:0,limit:tokens.saturating_mul(3) }
    }
    fn push(&mut self,text:&str) {
        for ch in text.chars() {
            let units = if ch.is_ascii() {1} else {6};
            self.total_units += units;
            if self.total_units <= self.limit {
                if let Some(full) = &mut self.full { full.push(ch); }
            } else { self.full = None; }
            if self.head_units + units <= self.limit/2 && self.total_units <= self.limit/2 {
                self.head.push(ch); self.head_units += units;
            }
            self.tail.push_back(ch); self.tail_units += units;
            while self.tail_units > self.limit/2 {
                if let Some(ch) = self.tail.pop_front() { self.tail_units -= if ch.is_ascii() {1} else {6}; }
            }
        }
    }
    fn finish(self) -> (String,bool) {
        match self.full {
            Some(text) => (text,false),
            None => (format!("{}\n[… output omitted …]\n{}",self.head,self.tail.iter().collect::<String>()),true),
        }
    }
}

async fn new_output(path:&Path, offset:usize, decoder:&mut Decoder, ended:bool, tokens:usize) -> Result<(String,bool,usize)> {
    let mut file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    file.seek(std::io::SeekFrom::Start(offset as u64)).await?;
    let mut reader = file.take(size.saturating_sub(offset as u64));
    let mut preview = Preview::new(tokens);
    let mut buffer = [0u8;16_384];
    let mut consumed = offset;
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 { break; }
        consumed += count;
        preview.push(&decoder.decode(&buffer[..count],false));
    }
    if ended { preview.push(&decoder.decode(&[],true)); }
    let (text,cut) = preview.finish();
    Ok((text,cut,consumed))
}

async fn output_page(path:&Path, length:u64, offset:usize, amount:usize, ended:bool) -> Result<(String,usize,String)> {
    let mut reader = tokio::fs::File::open(path).await?.take(length);
    let mut decoder = Decoder::default();
    let mut buffer = [0u8;16_384];
    let (mut page,mut total) = (String::new(),0usize);
    loop {
        let count = reader.read(&mut buffer).await?;
        let text = decoder.decode(&buffer[..count],count == 0 && ended);
        for ch in text.chars() {
            if total >= offset && total-offset < amount { page.push(ch); }
            total += 1;
        }
        if count == 0 { break; }
    }
    ensure!(offset <= total,"char_offset exceeds total_chars={total}");
    Ok((page,total,decoder.encoding()))
}

async fn program_output(path:&Path,offset:usize,decoder:&mut Decoder,ended:bool,remaining:&mut usize) -> Result<(String,bool,usize,usize)> {
    let mut file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    file.seek(std::io::SeekFrom::Start(offset as u64)).await?;
    let mut reader = file.take(size.saturating_sub(offset as u64));
    let mut output = String::new();
    let mut buffer = [0u8;16_384];
    let (mut consumed,mut cut,mut decoded_bytes) = (offset,false,0usize);
    loop {
        let count = reader.read(&mut buffer).await?;
        consumed += count;
        let text = decoder.decode(&buffer[..count],count==0 && ended);
        decoded_bytes = decoded_bytes.saturating_add(text.len());
        let mut take = text.len().min(*remaining);
        while !text.is_char_boundary(take) { take -= 1; }
        output.push_str(&text[..take]);
        *remaining -= take;
        cut |= take < text.len();
        if count==0 { break; }
    }
    Ok((output,cut,consumed,decoded_bytes))
}

fn write_output_json(path:&Path,dir:&Path,out_bytes:u64,err_bytes:u64,ended:bool) -> Result<()> {
    use std::io::{Read,Write};
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encodings = serde_json::Map::new();
    file.write_all(b"{")?;
    for (index,(stream,bytes)) in [("stdout",out_bytes),("stderr",err_bytes)].into_iter().enumerate() {
        if index>0 { file.write_all(b",")?; }
        write!(file,"\"{stream}\":\"")?;
        let mut reader = std::fs::File::open(dir.join(stream))?.take(bytes);
        let mut decoder = Decoder::default();
        let mut buffer = [0u8;16_384];
        loop {
            let count = reader.read(&mut buffer)?;
            let text = decoder.decode(&buffer[..count],count==0 && ended);
            let escaped = serde_json::to_vec(&text)?;
            file.write_all(&escaped[1..escaped.len()-1])?;
            if count==0 { break; }
        }
        encodings.insert(stream.into(),json!(decoder.encoding()));
        file.write_all(b"\"")?;
    }
    file.write_all(b",\"encoding\":")?;
    serde_json::to_writer(&mut file,&encodings)?;
    file.write_all(b"}")?;
    file.flush()?;
    file.get_ref().sync_all()?;
    Ok(())
}

async fn archive_output(s:&Session,out_bytes:u64,err_bytes:u64,ended:bool) -> Result<Value> {
    let mut archive = s.archive.lock().await;
    if let Some((out,err,done,reference)) = archive.as_ref()
        && (*out,*err,*done)==(out_bytes,err_bytes,ended) { return Ok(reference.clone()); }
    let (host,dir,task,id,turn,owner) = (s.host.clone(),s.dir.clone(),s.task.clone(),s.id.clone(),s.turn,s.owner.clone().filter(|id|id!="main"));
    let reference = tokio::task::spawn_blocking(move || -> Result<Value> {
        let temporary = dir.join(format!("output-{}.json",crate::server::agent_service::uuid_like()));
        let result = (|| -> Result<Value> {
            write_output_json(&temporary,&dir,out_bytes,err_bytes,ended)?;
            let mut conn = crate::server::agent_service::open_db(&host)?;
            let tx = conn.transaction()?;
            let seq = crate::server::agent_service::append_event_tx(&tx,&task,"shell/output",
                &json!({"session_id":id,"turn":turn,"stdout_bytes":out_bytes,"stderr_bytes":err_bytes,"task_node_id":owner}),None)?;
            tx.commit()?;
            crate::context::context_assets::register_file(&host,&task,seq,"shell_output",&json!({"session_id":id}),&temporary)
        })();
        let _ = std::fs::remove_file(&temporary);
        result
    }).await??;
    *archive = Some((out_bytes,err_bytes,ended,reference.clone()));
    Ok(reference)
}

async fn response(
    s: &Session,
    args: &Value,
    program: bool,
    is_idle_poll: bool,
    wait_elapsed_ms: u64,
) -> Result<Value> {
    let ended = s.finished.load(Ordering::Acquire);
    let max = args["max_output_tokens"].as_u64().unwrap_or(4000).clamp(128, 24_000) as usize;
    let mut cursor = s.cursor.lock().await;
    let paging = args["stream"].as_str().is_some();
    let (out_offset, err_offset) = (cursor.stdout, cursor.stderr);
    let (stdout, out_cut, out_bytes, stderr, err_cut, err_bytes) = if paging {
        (String::new(),false,tokio::fs::metadata(s.dir.join("stdout")).await?.len(),
         String::new(),false,tokio::fs::metadata(s.dir.join("stderr")).await?.len())
    } else if program {
        let mut out_decoder = cursor.out_decoder.clone();
        let mut err_decoder = cursor.err_decoder.clone();
        let mut remaining = PROGRAM_OUTPUT_LIMIT;
        let (stdout,out_cut,out_bytes,out_size) = program_output(&s.dir.join("stdout"),out_offset,&mut out_decoder,ended,&mut remaining).await?;
        let (stderr,err_cut,err_bytes,err_size) = program_output(&s.dir.join("stderr"),err_offset,&mut err_decoder,ended,&mut remaining).await?;
        if out_cut || err_cut {
            drop(cursor);
            let reference = archive_output(s,out_bytes as u64,err_bytes as u64,ended).await?;
            return Err(OutputCapacityError(json!({"name":"ResourceLimitError","code":"SHELL_OUTPUT_OVER_CAPACITY",
                "boundary":"program_heap","message":"Shell output exceeds this delivery's program-memory budget. No stdout/stderr prefix was delivered and the read cursor was not advanced. The command already ran; reuse its saved output or page this session instead of executing it again.",
                "limit_bytes":PROGRAM_OUTPUT_LIMIT,"actual_bytes":out_size.saturating_add(err_size),
                "session_id":s.id,"original_saved":true,"delivered":false,"output_asset":reference,
                "read_output":{"tool":"write_stdin","arguments":{"session_id":s.id,"stream":"stdout","char_offset":0}}})).into());
        }
        cursor.out_decoder = out_decoder;
        cursor.err_decoder = err_decoder;
        cursor.stdout = out_bytes;
        cursor.stderr = err_bytes;
        (stdout,out_cut,out_bytes as u64,stderr,err_cut,err_bytes as u64)
    } else {
        let (stdout,out_cut,out_bytes) = new_output(&s.dir.join("stdout"),out_offset,&mut cursor.out_decoder,ended,max/2).await?;
        let (stderr,err_cut,err_bytes) = new_output(&s.dir.join("stderr"),err_offset,&mut cursor.err_decoder,ended,max/2).await?;
        cursor.stdout = out_bytes;
        cursor.stderr = err_bytes;
        (stdout,out_cut,out_bytes as u64,stderr,err_cut,err_bytes as u64)
    };
    let made_progress = ended
        || !stdout.is_empty()
        || !stderr.is_empty()
        || out_bytes > cursor.last_out_bytes
        || err_bytes > cursor.last_err_bytes;
    let idle_trip = if is_idle_poll && !made_progress {
        cursor.idle_polls = cursor.idle_polls.saturating_add(1);
        cursor.idle_elapsed_ms = cursor.idle_elapsed_ms.saturating_add(wait_elapsed_ms);
        let tight_zero_poll = args["yield_time_ms"].as_u64() == Some(0);
        let poll_count_tripped = cursor.idle_polls >= DEFAULT_IDLE_POLL_LIMIT_COUNT
            && (tight_zero_poll || cursor.idle_elapsed_ms >= 60_000);
        if poll_count_tripped
            || cursor.idle_elapsed_ms >= DEFAULT_IDLE_POLL_LIMIT_MS
        {
            let tripped = (
                cursor.idle_polls,
                cursor.idle_elapsed_ms,
                DEFAULT_IDLE_POLL_LIMIT_MS,
                DEFAULT_IDLE_POLL_LIMIT_COUNT,
            );
            // Reset so an intentional follow-up poll in the next LLM step gets a fresh budget.
            cursor.idle_polls = 0;
            cursor.idle_elapsed_ms = 0;
            Some(tripped)
        } else {
            None
        }
    } else {
        if !paging {
            cursor.idle_polls = 0;
            cursor.idle_elapsed_ms = 0;
            cursor.last_out_bytes = out_bytes;
            cursor.last_err_bytes = err_bytes;
        }
        None
    };
    let encodings = json!({"stdout":cursor.out_decoder.encoding(),"stderr":cursor.err_decoder.encoding()});
    drop(cursor);
    if let Some((idle_polls, idle_ms, limit_ms, limit_count)) = idle_trip {
        return Err(OutputCapacityError(json!({
            "name": "ResourceLimitError",
            "code": "SHELL_POLL_IDLE_TIMEOUT",
            "boundary": "shell_poll_idle",
            "session_id": s.id,
            "running": true,
            "idle_polls": idle_polls,
            "idle_ms": idle_ms,
            "limit_ms": limit_ms,
            "limit_polls": limit_count,
            "duration_ms": s.started.elapsed().as_millis() as u64,
            "stdout_bytes": out_bytes,
            "stderr_bytes": err_bytes,
            "cmd": s.command,
            "message": format!(
                "Shell session {} remained running with no new stdout/stderr across {} consecutive write_stdin polls ({:.1}s idle, {} B stdout / {} B stderr total). Polling was stopped so you can inspect the stalled process or stop it with process.kill_session({{ session_id: {:?} }}) rather than polling indefinitely.",
                s.id,
                idle_polls,
                idle_ms as f64 / 1000.0,
                out_bytes,
                err_bytes,
                s.id,
            ),
        }))
        .into());
    }
    let completion = s.completion.lock().await;
    let mut result = json!({
        "session_id":s.id,"running":!ended,"detached":s.detached,"exit_code":completion.exit_code,
        "duration_ms":s.started.elapsed().as_millis() as u64,"workdir":crate::tools::file_edit::display_path(&s.cwd),
        "cmd":s.command,"encoding":encodings,"capture_error":completion.error,"termination_reason":completion.reason,
        "change_interval":s.interval.as_ref().map(|interval| {
            let commands = interval.commands.load(Ordering::Acquire);
            json!({"id":interval.id,"task":interval.task,"turn":interval.turn,"commands":commands,"merged":commands > 1})
        }),
        "changes_pending":s.interval.as_ref().is_some_and(|interval| !interval.settled.load(Ordering::Acquire)),
        "delivery":if program {"program"} else {"preview"},
        "output_limit_bytes":if program {Some(PROGRAM_OUTPUT_LIMIT)} else {None},
        "stdout_bytes":out_bytes,"stderr_bytes":err_bytes,
    });
    if let Some(stream) = args["stream"].as_str() {
        ensure!(matches!(stream,"stdout"|"stderr"), "stream must be stdout or stderr");
        let offset = args["char_offset"].as_u64().unwrap_or(0) as usize;
        let amount = max / 2;
        let (page,total,encoding) = output_page(&s.dir.join(stream),if stream=="stdout" {out_bytes} else {err_bytes},offset,amount,ended).await?;
        result["encoding"][stream] = json!(encoding);
        result["stream"] = json!(stream);
        result["char_offset"] = json!(offset);
        result["next_char_offset"] = json!((offset.saturating_add(amount) < total).then_some(offset.saturating_add(amount)));
        result["total_chars"] = json!(total);
        result["output"] = json!(page);
    }
    if out_cut || err_cut { s.had_truncation.store(true,Ordering::Release); }
    if out_cut || err_cut || (ended && s.had_truncation.load(Ordering::Acquire)) {
        result["output_asset"] = archive_output(s,out_bytes,err_bytes,ended).await?;
        result["read_output"] = json!({"tool":"write_stdin","arguments":{"session_id":s.id,"stream":"stdout","char_offset":0}});
    }
    result["stdout"] = json!(stdout);
    result["stderr"] = json!(stderr);
    result["truncated"] = json!(out_cut || err_cut);
    Ok(result)
}

/// Clean up shell sessions belonging to `task`. When `include_detached` is `false`
/// (normal turn completion), sessions launched with `detach: true` stay alive across turns.
pub async fn cleanup_task_with_mode(host: &Path, task: &str, include_detached: bool) {
    let Ok(host) = host.canonicalize() else { return };
    let owned = sessions().lock().await.values()
        .filter(|s| s.host == host && s.task == task && (include_detached || !s.detached))
        .cloned()
        .collect::<Vec<_>>();
    for s in &owned {
        s.notify_on_exit.store(false, Ordering::Release);
        let _ = s.stop.send("task_finished".into());
    }
    for s in owned { wait_finished(&s, Duration::from_secs(10)).await; }
    completed_notices()
        .lock()
        .await
        .retain(|entry| !(entry.0 == host && entry.1 == task));
}

#[cfg(test)]
pub async fn cleanup_frame(host: &Path, task: &str, owner: &str) {
    let Ok(host) = host.canonicalize() else { return };
    let records = sessions().lock().await.values()
        .filter(|s| s.host == host && s.task == task && s.owner.as_deref() == Some(owner))
        .cloned().collect::<Vec<_>>();
    for s in &records {
        s.notify_on_exit.store(false, Ordering::Release);
        let _ = s.stop.send("program_failed".into());
    }
    for s in records { wait_finished(&s, Duration::from_secs(10)).await; }
    completed_notices()
        .lock()
        .await
        .retain(|entry| !(entry.0 == host && entry.1 == task && entry.2.as_deref() == Some(owner)));
}

pub fn definitions() -> Vec<Value> {
    let limit = json!({"type":"integer","minimum":128,"maximum":24000,"default":4000});
    let wait = json!({"type":"integer","minimum":0,"maximum":MAX_YIELD_MS,"default":DEFAULT_YIELD_MS});
    let tool = |name: &str, description: &str, properties: Value, required: Value| {
        json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},"outputSchema":output_schema()})
    };
    vec![
        tool("exec_command", if cfg!(windows) {
            "Run PowerShell 7 with pipes, no profile or PTY. Use PowerShell syntax; each call starts a fresh shell. Host auto-injects discovered Node (PATH/fnm/nvm/volta/mise) when available; if a specific Node version is needed, try `fnm list` / `fnm exec --using=<ver>` or `nvm` before concluding Node is absent. Module code receives full stdout/stderr (LF normalized) and exit_code, up to the combined program-memory budget per delivery. Excess output fails with SHELL_OUTPUT_OVER_CAPACITY and a saved-output reference; no partial prefix is returned to code. max_output_tokens limits external MCP previews only. Waits up to 180,000 ms by default (max 600,000 ms) via OS exit callbacks so builds/tests complete in one call without polling. Pass background:true to start a long command asynchronously with NO fixed wall-clock timeout: the host automatically delivers its exit code and tail output via event callback as soon as it exits, while monitoring output + process-tree CPU/I/O liveness and softly waking you only if the command appears stalled. Pass detach:true for persistent daemons/services (e.g. `docker compose up`) that should stay alive without blocking turn completion. Same-task/turn commands may overlap in one change interval. Oversized output is fully saved as an asset."
        } else {
            "Run Bash with pipes, no profile or PTY. Use Bash syntax; each call starts a fresh shell. Host auto-injects discovered Node (PATH/fnm/nvm/volta/mise) when available; if a specific Node version is needed, try `fnm` / `nvm` / `volta` before concluding Node is absent. Module code receives full stdout/stderr and exit_code, up to the combined program-memory budget per delivery. Excess output fails with SHELL_OUTPUT_OVER_CAPACITY and a saved-output reference; no partial prefix is returned to code. max_output_tokens limits external MCP previews only. Waits up to 180,000 ms by default (max 600,000 ms) via OS exit callbacks so builds/tests complete in one call without polling. Pass background:true to start a long command asynchronously with NO fixed wall-clock timeout: the host automatically delivers its exit code and tail output via event callback as soon as it exits, while monitoring output + process-tree CPU/I/O liveness and softly waking you only if the command appears stalled. Pass detach:true for persistent daemons/services (e.g. `docker compose up`) that should stay alive without blocking turn completion. Same-task/turn commands may overlap in one change interval. Oversized output is fully saved as an asset."
        },
            json!({"cmd":{"type":"string","minLength":1},"workdir":{"type":"string","default":"."},"yield_time_ms":wait,"max_output_tokens":limit,
                "background":{"type":"boolean","default":false,"description":"Start immediately in the background with no fixed wall-clock timeout; receive an automatic OS exit callback when the command finishes (no polling needed)."},
                "detach":{"type":"boolean","default":false,"description":"Run as a persistent background service that does not block turn completion and survives normal turn finish or transient turn failures (stop explicitly with kill_session or task cancellation)."},
                "stall_timeout_secs":{"type":"integer","minimum":0,"maximum":MAX_STALL_THRESHOLD_SECS,"default":DEFAULT_STALL_THRESHOLD_SECS,"description":"Seconds of zero output and zero OS CPU/I/O progress before a soft stall check-in wakes the agent without killing the process. Pass 0 to disable stall check-ins."},
                "stdin":{"type":"boolean","default":false,"description":"Keep standard input open if needed. Off by default so commands do not block waiting for stdin."}}),json!(["cmd"])),
        tool("write_stdin", "Legacy MCP compatibility: page saved output or send stdin to a session started with stdin:true.",
            json!({"session_id":{"type":"string"},"chars":{"type":"string","default":""},"yield_time_ms":wait,
                "max_output_tokens":limit,"stream":{"type":"string","enum":["stdout","stderr"]},
                "char_offset":{"type":"integer","minimum":0}}),json!(["session_id"])),
        tool("kill_session", "Stop your shell session's entire process tree and return its final output.",json!({"session_id":{"type":"string"}}),json!(["session_id"])),
    ]
}

pub fn output_schema() -> Value {
    json!({"type":"object","description":"Fields are returned directly at the top level, never nested under data or result. Append stdout/stderr chunks when polling a long session.",
        "required":["session_id","running","exit_code","stdout","stderr","truncated","duration_ms","encoding","capture_error","termination_reason","delivery","output_limit_bytes","stdout_bytes","stderr_bytes","changes_pending","change_interval"],
        "properties":{
            "session_id":{"type":"string","description":"Always present, including after exit; poll only while running is true."},
            "running":{"type":"boolean","description":"True until process exit, capture and finalization finish; do not parse a partial JSON document as complete."},
            "detached":{"type":"boolean","description":"True when started with detach:true (does not block turn completion and survives normal turn finish)."},
            "exit_code":{"type":["integer","null"],"description":"Actual exit status; null while pending or terminated without a numeric exit code. rg uses 0=matches, 1=no matches, 2=error."},
            "stdout":{"type":"string","description":"New decoded stdout since the previous normal delivery. In module code, complete text or a SHELL_OUTPUT_OVER_CAPACITY failure with the original saved; never a successful partial prefix. Paging does not consume this cursor."},
            "stderr":{"type":"string","description":"New decoded stderr; append it across polls separately from stdout."},
            "truncated":{"type":"boolean","description":"Only external MCP preview delivery can truncate. Program delivery exceeds its memory budget by failing explicitly with SHELL_OUTPUT_OVER_CAPACITY and the saved output reference. Explicit stream pages provide next_char_offset."},
            "duration_ms":{"type":"integer"},
            "encoding":{"type":"object","required":["stdout","stderr"],"properties":{"stdout":{"type":"string"},"stderr":{"type":"string"}}},
            "capture_error":{"type":["string","null"]},"termination_reason":{"type":["string","null"]},
            "delivery":{"enum":["program","preview"]},"output_limit_bytes":{"type":["integer","null"]},
            "stdout_bytes":{"type":"integer","description":"Cumulative raw bytes captured; not just this chunk."},"stderr_bytes":{"type":"integer"},
            "changes_pending":{"type":"boolean","description":"Other overlapping commands may keep the shared change interval open after this session exits."},
            "change_interval":{"type":["object","null"],"required":["id","task","turn","commands","merged"],"properties":{
                "id":{"type":"string"},"task":{"type":"string"},"turn":{"type":"integer"},"commands":{"type":"integer"},"merged":{"type":"boolean"}}},
            "output_asset":{"type":"object","description":"Stable reference to an immutable full stdout/stderr snapshot."},
            "read_output":{"type":"object"},
            "stream":{"enum":["stdout","stderr"]},"output":{"type":"string","description":"Requested stream page; only present with stream."},
            "char_offset":{"type":"integer"},"next_char_offset":{"type":["integer","null"]},"total_chars":{"type":"integer"}
        }})
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture { root: PathBuf, state: AgentServiceState, cancel: CancellationToken }
    impl Fixture {
        fn new() -> Result<Self> {
            let root = std::env::temp_dir().join(format!("grow-shell-test-{}", crate::server::agent_service::uuid_like()));
            std::fs::create_dir_all(&root)?;
            let mut state = crate::server::agent_service::tests::test_state(&root, "127.0.0.1:9".parse()?);
            state.permission_mode = crate::server::agent_service::PermissionMode::FullAccess;
            crate::server::agent_service::open_db(&root)?.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('shell-test','','fake','running',0,0)", [])?;
            Ok(Self { root, state, cancel: CancellationToken::new() })
        }
        async fn call(&self, name: &str, args: Value) -> Result<Value> {
            let result = execute(&self.state, &self.state.workspace, "shell-test", 1, None, name, &args, &self.cancel, false).await?;
            let validator = jsonschema::validator_for(&output_schema())?;
            let errors = validator.iter_errors(&result).map(|error| error.to_string()).collect::<Vec<_>>();
            ensure!(errors.is_empty(),"shell output contract mismatch: {errors:?}");
            Ok(result)
        }
        async fn run(&self, cmd: &str) -> Result<Value> {
            self.call("exec_command", json!({"cmd":cmd,"yield_time_ms":10_000})).await
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) { self.cancel.cancel(); /* Keep failed-test artifacts for diagnosis. */ }
    }

    #[tokio::test]
    async fn default_yield_waits_for_short_exec_and_stdin() -> Result<()> {
        let f = Fixture::new()?;
        let sleep = if cfg!(windows) { "Start-Sleep -Milliseconds 1500" } else { "sleep 1.5" };
        let ended = f.call("exec_command", json!({"cmd":sleep})).await?;
        assert_eq!(ended["running"], false, "{ended}");
        assert_eq!(ended["exit_code"], 0, "{ended}");
        assert!(active(&f.root).await.is_none());
        let read = if cfg!(windows) { "[Console]::ReadLine()" } else { "read -r line" };
        let started = f.call("exec_command", json!({"cmd":format!("{read}; {sleep}"),"stdin":true,"yield_time_ms":0})).await?;
        assert_eq!(started["running"], true, "{started}");
        let ended = f.call("write_stdin", json!({"session_id":started["session_id"],"chars":"go\n"})).await?;
        assert_eq!(ended["running"], false, "{ended}");
        assert_eq!(ended["exit_code"], 0, "{ended}");
        Ok(())
    }

    #[test]
    fn decoder_keeps_split_utf8_and_system_codepage_bytes() {
        let mut decoder = Decoder::default();
        assert_eq!(decoder.decode(&[b'a', 0xe4], false), "a");
        assert_eq!(decoder.decode(&[0xb8], false), "");
        assert_eq!(decoder.decode(&[0xad, 0xe6, 0x96], false), "中");
        assert_eq!(decoder.decode(&[0x87], true), "文");
        assert_eq!(decoder.encoding(), "utf-8");
        let mut decoder = Decoder::default();
        let mut result = decoder.decode(&[0xd6], false);
        result += &decoder.decode(&[0xd0, 0xce], false);
        result += &decoder.decode(&[0xc4], true);
        assert!(decoder.fallback);
        #[cfg(windows)]
        {
            assert_eq!(result, "中文");
            assert_eq!(decoder.encoding(), "gbk");
        }
        let mut decoder = Decoder::default();
        assert_eq!(decoder.decode(b"first\r", false), "first");
        assert_eq!(decoder.decode(b"\nnext\r", false), "\nnext");
        assert_eq!(decoder.decode(b"\n", true), "\n");
    }

    #[tokio::test]
    async fn platform_shell_preserves_exit_status_encoding_and_environment() -> Result<()> {
        let f = Fixture::new()?;
        let v = f.run("exit 9").await?;
        assert_eq!(v["running"], false, "{v}");
        assert_eq!(v["exit_code"], 9);
        let v = f.run(if cfg!(windows) { "cmd /c exit 9; Write-Output ok" } else { "false; echo ok" }).await?;
        assert_eq!(v["exit_code"], if cfg!(windows) { 9 } else { 0 });
        assert_eq!(v["stdout"], "ok\n");
        let v = f.run(if cfg!(windows) { "cmd /c exit 0; Write-Output ok" } else { "true; echo ok" }).await?;
        assert_eq!(v["exit_code"], 0);
        assert_eq!(v["stdout"], "ok\n");
        let v = f.run(if cfg!(windows) { "throw 'x'" } else { "exit 1" }).await?;
        assert_eq!(v["exit_code"], 1, "{v}");
        let v = f.run("python3 -c \"print('中文')\"").await?;
        assert_eq!(v["exit_code"], 0, "{v}");
        assert_eq!(v["stdout"].as_str().unwrap().trim(), "中文");
        let v = f.run(if cfg!(windows) { "Get-Command rg,git,node,npm,cargo,python3 -ErrorAction Stop | ForEach-Object { $_.Source }" } else { "command -v rg git node npm cargo python3" }).await?;
        assert_eq!(v["exit_code"], 0, "{v}");
        assert_eq!(v["stdout"].as_str().unwrap().lines().count(), 6, "{v}");
        let v = f.run("node -e 'process.stdout.write(Buffer.from([214,208,206,196]))'").await?;
        assert_eq!(v["encoding"]["stdout"], if cfg!(windows) { "gbk" } else { "utf-8-lossy" }, "{v}");
        #[cfg(windows)]
        {
            let wrapped = pwsh_wrapper_script();
            assert!(!wrapped.contains("Invoke-Expression"), "{wrapped}");
            let v = f.run("$value = '中文$literal'; Write-Output \"$value`\"quote\"\nWrite-Output 'next'").await?;
            assert_eq!(v["exit_code"], 0, "{v}");
            assert_eq!(v["stdout"], "中文$literal\"quote\nnext\n");
            let v = f.run("Write-Output ok # trailing comment").await?;
            assert_eq!(v["exit_code"], 0, "{v}");
            assert_eq!(v["stdout"], "ok\n");
            let v = f.run("Get-Item -LiteralPath '__definitely_missing_quickagent_path__' -ErrorAction Continue").await?;
            assert_eq!(v["exit_code"], 1, "{v}");
        }
        Ok(())
    }

    #[test]
    fn repeated_oversized_launches_are_marked_without_starting_a_process() {
        let task = format!("shell-guard-{}", crate::server::agent_service::uuid_like());
        let host = Path::new("/tmp/shell-guard-host");
        let first = launch_failure(host, &task, 1, None, 900_000, 700_000).to_string();
        assert!(first.starts_with("SHELL_COMMAND_TOO_LARGE:"), "{first}");
        let second = launch_failure(host, &task, 1, None, 900_000, 700_000).to_string();
        assert!(second.starts_with("REPEATED_NO_PROGRESS:"), "{second}");
        clear_launch_failure(host, &task, 1, None);
        let after_clear = launch_failure(host, &task, 1, None, 900_000, 700_000).to_string();
        assert!(after_clear.starts_with("SHELL_COMMAND_TOO_LARGE:"), "{after_clear}");
        clear_launch_failure(host, &task, 1, None);
    }

    #[tokio::test]
    async fn oversized_command_is_rejected_before_process_start() -> Result<()> {
        let f = Fixture::new()?;
        let cmd = "x".repeat(shell_command_limit().saturating_add(1));
        let args = json!({"cmd":cmd,"yield_time_ms":0});
        let first = execute(&f.state, &f.state.workspace, "shell-test", 1, None, "exec_command", &args, &f.cancel, false).await.unwrap_err().to_string();
        assert!(first.starts_with("SHELL_COMMAND_TOO_LARGE:"), "{first}");
        let second = execute(&f.state, &f.state.workspace, "shell-test", 1, None, "exec_command", &args, &f.cancel, false).await.unwrap_err().to_string();
        assert!(second.starts_with("REPEATED_NO_PROGRESS:"), "{second}");
        Ok(())
    }

    /// 2026-11-13: `rg -n 'anthropic' --stats -l` with no path searched its
    /// open stdin pipe instead of the directory and never returned.
    #[cfg(not(windows))]
    #[tokio::test]
    async fn a_command_gets_no_standard_input_unless_it_asks_for_it() -> Result<()> {
        let f = Fixture::new()?;
        // cat with no file reads stdin: it meets end-of-input and exits.
        let v = f.call("exec_command", json!({"cmd":"cat; echo done","yield_time_ms":10_000})).await?;
        assert_eq!((v["running"].clone(), v["exit_code"].clone(), v["stdout"].clone()), (json!(false), json!(0), json!("done\n")), "{v}");
        // A command still running without stdin says how to be sent input.
        let v = f.call("exec_command", json!({"cmd":"sleep 30","yield_time_ms":20})).await?;
        assert_eq!(v["running"], true, "{v}");
        let id = v["session_id"].as_str().unwrap();
        let refused = f.call("write_stdin", json!({"session_id":id,"chars":"hello\n"})).await.unwrap_err().to_string();
        assert!(refused.contains("SHELL_STDIN_CLOSED") && refused.contains("stdin:true"), "{refused}");
        let v = f.call("write_stdin", json!({"session_id":id,"yield_time_ms":20})).await?;
        assert_eq!(v["running"], true, "polling for output still works: {v}");
        f.call("kill_session", json!({"session_id":id})).await?;
        Ok(())
    }

    #[tokio::test]
    async fn sessions_poll_stdin_kill_tree_cancel_and_enforce_ownership() -> Result<()> {
        let f = Fixture::new()?;
        let read = if cfg!(windows) { "$line = [Console]::ReadLine(); Write-Output \"received:$line\"" } else { "read -r line; echo received:$line" };
        let v = f.call("exec_command", json!({"cmd":read,"yield_time_ms":20,"stdin":true})).await?;
        assert_eq!(v["running"], true, "{v}");
        let id = v["session_id"].as_str().unwrap();
        let conn = crate::server::agent_service::open_db(&f.root)?;
        conn.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('foreign-task','','fake','completed',0,0)", [])?;
        for control in ["write_stdin", "kill_session"] {
            let foreign = execute(&f.state, &f.state.workspace, "foreign-task", 1, None, control,
                &json!({"session_id":id,"chars":"must not send\n"}), &f.cancel, false).await.unwrap_err();
            assert!(foreign.to_string().contains("SHELL_SESSION_SCOPE_DENIED"), "{foreign:#}");
        }
        let other = execute(&f.state, &f.state.workspace, "foreign-task", 1, None, "exec_command",
            &json!({"cmd":read,"yield_time_ms":0,"stdin":true}), &f.cancel, false).await?;
        assert_eq!(other["running"], true, "{other}");
        assert_ne!(other["change_interval"]["id"], v["change_interval"]["id"]);
        assert_eq!(other["change_interval"]["task"], "foreign-task");
        let active: usize = conn.query_row("SELECT COUNT(*) FROM agent_shell_change_intervals", [], |row| row.get(0))?;
        assert_eq!(active, 2);
        let other = execute(&f.state, &f.state.workspace, "foreign-task", 1, None, "write_stdin",
            &json!({"session_id":other["session_id"],"chars":"parallel\n"}), &f.cancel, false).await?;
        assert_eq!(other["running"], false, "{other}");
        assert_eq!(other["stdout"], "received:parallel\n");
        let v = f.run(if cfg!(windows) { "Write-Output parallel" } else { "echo parallel" }).await?;
        assert_eq!(v["change_interval"]["merged"], true);
        assert_eq!(v["changes_pending"], true);
        let v = f.call("write_stdin", json!({"session_id":id,"chars":"hello\n","yield_time_ms":10_000})).await?;
        assert_eq!(v["running"], false, "{v}");
        assert_eq!(v["stdout"], "received:hello\n");

        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        std::fs::write(f.root.join("server.cjs"), format!("require('http').createServer((q,s)=>s.end('ok')).listen({port},'127.0.0.1',()=>console.log('ready'));"))?;
        std::fs::write(f.root.join("package.json"), r#"{"private":true,"scripts":{"dev":"node server.cjs"}}"#)?;
        let v = f.call("exec_command", json!({"cmd":"npm run dev","yield_time_ms":300})).await?;
        let id = v["session_id"].as_str().unwrap();
        let mut ready = v["stdout"].as_str().unwrap().contains("ready");
        for _ in 0..30 {
            if ready { break; }
            let v = f.call("write_stdin", json!({"session_id":id,"yield_time_ms":100})).await?;
            ready |= v["stdout"].as_str().unwrap().contains("ready");
        }
        assert!(ready);
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_err());
        let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
        let probe = f.run(&format!("{curl} --fail --silent http://127.0.0.1:{port}/")).await?;
        assert_eq!(probe["exit_code"], 0, "{probe}");
        assert_eq!(probe["stdout"], "ok");
        assert_eq!(probe["change_interval"]["merged"], true);
        assert_eq!(probe["changes_pending"], true);
        let v = f.call("kill_session", json!({"session_id":id})).await?;
        assert_eq!(v["running"], false, "{v}");
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());

        let v = f.call("exec_command", json!({"cmd":"npm run dev","yield_time_ms":200})).await?;
        let id = v["session_id"].as_str().unwrap();
        f.cancel.cancel();
        let session = owned(&f.root, "shell-test", id).await?;
        wait_finished(&session, Duration::from_secs(10)).await;
        assert!(session.finished.load(Ordering::Acquire));
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        Ok(())
    }

    #[tokio::test]
    async fn large_output_is_saved_and_can_be_paged_from_a_module() -> Result<()> {
        let f = Fixture::new()?;
        let v = f.run("node -e 'process.stdout.write(\"BEGIN\"+\"x\".repeat(5*1024*1024)+\"END\");process.stderr.write(\"error-stream\")'").await?;
        assert_eq!(v["running"], false, "{v}");
        assert_eq!(v["exit_code"], 0);
        assert_eq!(v["truncated"], true);
        let preview = v["stdout"].as_str().unwrap();
        assert!(preview.starts_with("BEGIN") && preview.ends_with("END"));
        assert_eq!(v["stderr"], "error-stream");
        let path = f.root.join(v["output_asset"]["snapshot_path"].as_str().context("missing full asset")?);
        let full: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        assert_eq!(full["stdout"].as_str().unwrap().len(), 5*1024*1024+8);
        let args = json!({"session_id":v["session_id"],"stream":"stdout","char_offset":5*1024*1024+5,"yield_time_ms":0});
        let page = execute(&f.state,&f.state.workspace,"shell-test",1,Some("module-reader"),"write_stdin",&args,&f.cancel,false).await?;
        assert_eq!(page["output"], "END");
        assert!(page["next_char_offset"].is_null());
        Ok(())
    }

    #[tokio::test]
    async fn program_delivery_preserves_parseable_json_and_bounds_only_bytes() -> Result<()> {
        let f = Fixture::new()?;
        let args = json!({"cmd":"node -e 'process.stdout.write(JSON.stringify({payload:\"x\".repeat(1000000),n:7}))'",
            "yield_time_ms":10_000,"max_output_tokens":128});
        let value = execute_program(&f.state,&f.state.workspace,"shell-test",1,None,"exec_command",&args,&f.cancel,false).await?;
        assert_eq!(value["truncated"],false,"programs do not receive AI-sized previews");
        let parsed:Value = serde_json::from_str(value["stdout"].as_str().unwrap())?;
        assert_eq!(parsed["payload"].as_str().unwrap().len(),1_000_000);
        assert_eq!(parsed["n"],7);
        assert_eq!(value["delivery"],"program");
        let args = json!({"cmd":"node -e 'process.stdout.write(\"x\".repeat(9*1024*1024)+\"END\")'","yield_time_ms":10_000});
        let error = execute_program(&f.state,&f.state.workspace,"shell-test",1,None,"exec_command",&args,&f.cancel,false).await.unwrap_err();
        let value = &error.downcast_ref::<OutputCapacityError>().context("expected structured capacity error")?.0;
        assert_eq!(value["code"],"SHELL_OUTPUT_OVER_CAPACITY");
        assert_eq!(value["delivered"],false);
        assert!(value.get("stdout").is_none(),"no prefix masquerades as a successful delivery");
        assert!(value["output_asset"].is_object());
        let full:Value=serde_json::from_slice(&std::fs::read(f.root.join(value["output_asset"]["snapshot_path"].as_str().unwrap()))?)?;
        assert_eq!(full["stdout"].as_str().unwrap().len(),9*1024*1024+3);
        let session=owned(&f.root,"shell-test",value["session_id"].as_str().unwrap()).await?;
        assert_eq!(session.cursor.lock().await.stdout,0,"failed delivery must not consume output");
        let page = execute_program(&f.state,&f.state.workspace,"shell-test",1,None,"write_stdin",
            &json!({"session_id":value["session_id"],"stream":"stdout","char_offset":9*1024*1024,"yield_time_ms":0}),&f.cancel,false).await?;
        assert_eq!(page["output"],"END");
        assert_eq!(page["total_chars"],9*1024*1024+3);
        assert_eq!(session.cursor.lock().await.stdout,0,"explicit pages do not consume the normal cursor");
        let again=execute_program(&f.state,&f.state.workspace,"shell-test",1,None,"write_stdin",
            &json!({"session_id":value["session_id"],"yield_time_ms":0}),&f.cancel,false).await.unwrap_err();
        assert_eq!(again.downcast_ref::<OutputCapacityError>().unwrap().0["code"],"SHELL_OUTPUT_OVER_CAPACITY");
        Ok(())
    }

    #[tokio::test]
    async fn dropping_a_start_request_releases_its_process_tree_and_interval() -> Result<()> {
        let f = Fixture::new()?;
        for delay in [0,5,40,100] {
            let state = f.state.clone();
            let cancel = f.cancel.clone();
            let run = tokio::spawn(async move {
                execute(&state,&state.workspace,"shell-test",1,None,"exec_command",
                    &json!({"cmd":if cfg!(windows) {"Start-Sleep -Seconds 120"} else {"sleep 120"},"yield_time_ms":10_000}),&cancel,false).await
            });
            tokio::time::sleep(Duration::from_millis(delay)).await;
            run.abort();
            let _ = run.await;
            let canonical = f.root.canonicalize()?;
            let slot = interval_slot((canonical.clone(), canonical, "shell-test".into(), 1));
            tokio::time::timeout(Duration::from_secs(10),async {
                loop {
                    if slot.lock().await.is_none() && active(&f.root).await.is_none() { break; }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }).await?;
        }
        let v = f.run("echo recovered").await?;
        assert_eq!(v["exit_code"],0,"{v}");
        Ok(())
    }

    #[tokio::test]
    async fn final_output_is_archived_without_a_final_poll() -> Result<()> {
        let f = Fixture::new()?;
        let value = f.call("exec_command",json!({"cmd":"node -e 'setTimeout(()=>process.stdout.write(\"LATE\"+\"x\".repeat(100000)),200)'","yield_time_ms":0})).await?;
        assert_eq!(value["running"],true);
        let s = owned(&f.root,"shell-test",value["session_id"].as_str().unwrap()).await?;
        wait_finished(&s,Duration::from_secs(10)).await;
        assert!(s.finished.load(Ordering::Acquire));
        let archive = s.archive.lock().await;
        let (_,_,ended,reference) = archive.as_ref().context("no final asset was published")?;
        assert!(*ended);
        let full:Value = serde_json::from_slice(&std::fs::read(f.root.join(reference["snapshot_path"].as_str().unwrap()))?)?;
        assert_eq!(full["stdout"].as_str().unwrap().len(),100004);
        assert!(full["stdout"].as_str().unwrap().starts_with("LATE"));
        let conn = crate::server::agent_service::open_db(&f.root)?;
        let recorded:String = conn.query_row("SELECT json_extract(data,'$.output_asset.asset_id') FROM agent_task_events WHERE task_id='shell-test' AND kind='shell/end'",[],|row|row.get(0))?;
        assert_eq!(recorded,reference["asset_id"].as_str().unwrap());
        Ok(())
    }

    #[tokio::test]
    async fn sed_edits_are_tracked_and_undoable_and_program_failure_stops_shell() -> Result<()> {
        let f = Fixture::new()?;
        std::fs::write(f.root.join("sample.txt"), "before\n")?;
        let v = f.run(if cfg!(windows) { "(Get-Content -Raw sample.txt).Replace('before','after') | Set-Content -NoNewline sample.txt" } else { "sed -i 's/before/after/' sample.txt" }).await?;
        assert_eq!(v["exit_code"], 0, "{v}");
        assert_eq!(std::fs::read_to_string(f.root.join("sample.txt"))?, "after\n");
        let summary = crate::tools::workspace_changes::summary(&f.root,"shell-test",1)?;
        assert_eq!(summary["total"], 1, "{summary}");
        assert_eq!(summary["undo_available"], true);
        let conn = crate::server::agent_service::open_db(&f.root)?;
        conn.execute("UPDATE agent_tasks SET status='completed' WHERE id='shell-test'", [])?;
        crate::tools::workspace_changes::undo(&f.root,"shell-test",1)?;
        conn.execute("UPDATE agent_tasks SET status='running' WHERE id='shell-test'", [])?;
        assert_eq!(std::fs::read_to_string(f.root.join("sample.txt"))?, "before\n");
        let v = f.call("exec_command",json!({"cmd":if cfg!(windows) {"[Console]::ReadLine()"} else {"read -r line"},"yield_time_ms":20,"stdin":true})).await?;
        cleanup_frame(&f.root,"shell-test","main").await;
        let s = owned(&f.root,"shell-test",v["session_id"].as_str().unwrap()).await?;
        assert!(s.finished.load(Ordering::Acquire));
        let v = f.run("echo recovered").await?;
        assert_eq!(v["exit_code"], 0, "{v}");
        Ok(())
    }

    #[tokio::test]
    async fn pwsh_session_scripts_avoid_invoke_expression_and_keep_utf8_bom() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (run_ps1, cmd_ps1) =
            write_pwsh_session_scripts(dir.path(), "Get-ChildItem 'D:\\中文目录\\behance项目'")
                .await?;
        let run_src = tokio::fs::read_to_string(&run_ps1).await?;
        let cmd_src = tokio::fs::read_to_string(&cmd_ps1).await?;
        assert!(run_src.starts_with('\u{feff}'));
        assert!(cmd_src.starts_with('\u{feff}'));
        assert!(
            !run_src.contains("Invoke-Expression"),
            "wrapper must invoke cmd.ps1 directly without Invoke-Expression"
        );
        assert!(run_src.contains("Join-Path $PSScriptRoot 'cmd.ps1'"));
        assert!(cmd_src.contains(r"D:\中文目录\behance项目"));
        Ok(())
    }

    #[tokio::test]
    async fn write_stdin_trips_idle_timeout_on_silent_polls_and_resets_budget() -> Result<()> {
        let f = Fixture::new()?;
        let started = execute_program(
            &f.state,
            &f.state.workspace,
            "shell-test",
            1,
            None,
            "exec_command",
            &json!({
                "cmd": if cfg!(windows) { "Start-Sleep -Seconds 30" } else { "sleep 30" },
                "yield_time_ms": 0
            }),
            &f.cancel,
            false,
        )
        .await?;
        let sid = started["session_id"].as_str().context("missing session_id")?.to_owned();
        assert_eq!(started["running"], true);

        for _ in 0..(DEFAULT_IDLE_POLL_LIMIT_COUNT - 1) {
            let r = execute_program(
                &f.state,
                &f.state.workspace,
                "shell-test",
                1,
                None,
                "write_stdin",
                &json!({"session_id": sid, "yield_time_ms": 0}),
                &f.cancel,
                false,
            )
            .await?;
            assert_eq!(r["running"], true);
        }

        let err = execute_program(
            &f.state,
            &f.state.workspace,
            "shell-test",
            1,
            None,
            "write_stdin",
            &json!({"session_id": sid, "yield_time_ms": 0}),
            &f.cancel,
            false,
        )
        .await
        .unwrap_err();
        let cap = &err
            .downcast_ref::<OutputCapacityError>()
            .context("expected structured SHELL_POLL_IDLE_TIMEOUT")?
            .0;
        assert_eq!(cap["code"], "SHELL_POLL_IDLE_TIMEOUT");
        assert_eq!(cap["session_id"], sid);
        assert_eq!(cap["running"], true);
        assert_eq!(cap["idle_polls"], DEFAULT_IDLE_POLL_LIMIT_COUNT);

        // Next LLM step gets a fresh idle budget if it intentionally chooses to poll again.
        let follow = execute_program(
            &f.state,
            &f.state.workspace,
            "shell-test",
            1,
            None,
            "write_stdin",
            &json!({"session_id": sid, "yield_time_ms": 0}),
            &f.cancel,
            false,
        )
        .await?;
        assert_eq!(follow["running"], true);

        let killed = execute_program(
            &f.state,
            &f.state.workspace,
            "shell-test",
            1,
            None,
            "kill_session",
            &json!({"session_id": sid}),
            &f.cancel,
            false,
        )
        .await?;
        assert_eq!(killed["running"], false);
        Ok(())
    }

    #[tokio::test]
    async fn detached_session_does_not_block_turn_and_survives_normal_finish() -> Result<()> {
        let f = Fixture::new()?;
        let started = execute_program(
            &f.state,
            &f.state.workspace,
            "shell-test",
            1,
            None,
            "exec_command",
            &json!({
                "cmd": if cfg!(windows) { "Start-Sleep -Seconds 30" } else { "sleep 30" },
                "detach": true,
                "yield_time_ms": 50
            }),
            &f.cancel,
            false,
        )
        .await?;
        assert_eq!(started["running"], true);
        assert_eq!(started["detached"], true);
        assert!(started["change_interval"].is_null());
        let sid = started["session_id"].as_str().context("missing session_id")?.to_owned();

        // Detached services must NOT arm exit callbacks or block turn completion.
        assert!(!has_pending_background_sessions(&f.root, "shell-test", None).await);

        // Normal turn completion (`include_detached = false`) keeps detached sessions alive.
        cleanup_task_with_mode(&f.root, "shell-test", false).await;
        let session = owned(&f.root, "shell-test", &sid).await?;
        assert!(!session.finished.load(Ordering::Acquire));

        // Task cancellation/failure (`include_detached = true`) reaps detached sessions cleanly.
        cleanup_task_with_mode(&f.root, "shell-test", true).await;
        assert!(session.finished.load(Ordering::Acquire));
        Ok(())
    }

    #[tokio::test]
    async fn background_liveness_samples_live_process_tree_without_killing() -> Result<()> {
        let f = Fixture::new()?;
        let started = execute_program(
            &f.state,
            &f.state.workspace,
            "shell-test",
            1,
            None,
            "exec_command",
            &json!({
                "cmd": if cfg!(windows) {
                    "Write-Output 'booting'; Start-Sleep -Seconds 20"
                } else {
                    "echo booting; sleep 20"
                },
                "background": true,
                "yield_time_ms": 150,
                "stall_timeout_secs": 300
            }),
            &f.cancel,
            false,
        )
        .await?;
        assert_eq!(started["running"], true);
        assert_eq!(started["detached"], false);
        let sid = started["session_id"].as_str().context("missing session_id")?.to_owned();
        assert!(has_pending_background_sessions(&f.root, "shell-test", None).await);

        let (snapshots, stalls) =
            sample_background_liveness(&f.root, "shell-test", None).await;
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].session_id, sid);
        assert!(
            !snapshots[0].workdir.starts_with(r"\\?\"),
            "snapshot workdir must strip Windows verbatim prefix: {}",
            snapshots[0].workdir
        );
        let cached = active_liveness_snapshots(&f.root, "shell-test", None).await;
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].session_id, sid);
        assert!(stalls.is_empty(), "healthy newly-started process must not trigger stall");
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        assert!(
            snapshots[0].active_processes.is_some_and(|n| n >= 1),
            "OS accounting should report active process count: {:?}",
            snapshots[0]
        );

        let killed = execute_program(
            &f.state,
            &f.state.workspace,
            "shell-test",
            1,
            None,
            "kill_session",
            &json!({"session_id": sid}),
            &f.cancel,
            false,
        )
        .await?;
        assert_eq!(killed["running"], false);
        assert!(!has_pending_background_sessions(&f.root, "shell-test", None).await);
        Ok(())
    }
}
