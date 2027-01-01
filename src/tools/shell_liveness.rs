//! Multi-signal liveness watchdog for long-running background shell sessions.
//!
//! Instead of imposing a rigid wall-clock deadline that kills healthy long builds
//! (e.g. `docker build`, image pulls, release compilations), this module tracks:
//! 1. Output-stream progress (stdout/stderr byte growth)
//! 2. OS process-tree CPU + I/O + active-process accounting deltas
//! 3. Deterministic hang signatures (interactive input prompts, OS stopped state,
//!    and repetitive error/retry output loops)
//! 4. Exponentially backed-off soft stall check-ins so the agent/user decides
//!    whether to keep waiting or kill the session.

use crate::tools::project_process::ProcessTreeAccounting;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

/// Default silence / zero-progress duration before emitting the first soft stall check-in.
pub const DEFAULT_STALL_THRESHOLD_SECS: u64 = 180;
/// Maximum user-configurable stall threshold (24 hours; 0 disables stall check-ins).
pub const MAX_STALL_THRESHOLD_SECS: u64 = 86_400;
/// Minimum stall threshold when explicitly enabled.
pub const MIN_STALL_THRESHOLD_SECS: u64 = 15;
/// Cap for exponential backoff between repeated stall check-ins (30 minutes).
const MAX_BACKOFF_MS: u64 = 30 * 60 * 1000;
/// Accelerated check-in threshold when an interactive prompt is detected on silent output.
const INTERACTIVE_WAIT_TRIGGER_MS: u64 = 30_000;
/// Accelerated check-in threshold when an OS-stopped process is detected (`T`/`t` state).
const STOPPED_TRIGGER_MS: u64 = 15_000;
/// Accelerated check-in threshold once a repetitive error/retry loop is sustained.
const STUCK_LOOP_TRIGGER_MS: u64 = 15_000;
/// Minimum CPU delta (microseconds) to count as real process-tree compute activity.
const ACTIVE_CPU_DELTA_US: u64 = 50_000; // 50 ms
/// Minimum I/O delta (bytes) to count as real process-tree I/O activity.
const ACTIVE_IO_DELTA_BYTES: u64 = 4 * 1024; // 4 KiB
/// Sliding window of recent non-empty output lines kept for signature analysis.
const RECENT_LINES_CAP: usize = 24;
/// Minimum total lines in the window before checking for stuck repetitive output.
const STUCK_LOOP_MIN_LINES: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LivenessStateKind {
    /// Actively producing new non-repetitive stdout/stderr.
    ActiveOutput,
    /// Output is quiet, but OS process-tree CPU/I/O or PID set is actively changing.
    ActiveSilent,
    /// Temporarily quiet without local CPU/I/O delta, still well within the normal wait window
    /// (common for client-server CLIs such as `docker build` / `kubectl` between log lines).
    Quiet,
    /// No recent output and no measurable OS CPU/I/O progress past half the stall threshold
    /// (may still be waiting on a remote daemon like dockerd).
    SuspectedStall,
    /// Output ended on an interactive prompt (e.g. `Password:`, `[y/N]`) with zero activity.
    InteractiveWait,
    /// Output is growing, but repeating the same few error/retry lines in a loop.
    StuckLoop,
    /// One or more processes in the tree are stopped/traced by the OS (`T`/`t`).
    Stopped,
}

impl LivenessStateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ActiveOutput => "active_output",
            Self::ActiveSilent => "active_silent",
            Self::Quiet => "quiet",
            Self::SuspectedStall => "suspected_stall",
            Self::InteractiveWait => "interactive_wait",
            Self::StuckLoop => "stuck_loop",
            Self::Stopped => "stopped",
        }
    }
}

/// Snapshot emitted for UI heartbeats and stall check-in callbacks.
#[derive(Clone, Debug, Serialize)]
pub struct SessionLivenessSnapshot {
    pub session_id: String,
    pub cmd: String,
    pub workdir: String,
    pub elapsed_ms: u64,
    pub output_idle_ms: u64,
    pub stalled_ms: u64,
    pub state: LivenessStateKind,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub cpu_delta_ms: u64,
    pub io_delta_bytes: u64,
    pub active_processes: Option<u32>,
    pub hint: Option<String>,
    pub stall_warnings_sent: u32,
}

/// Soft-wakeup payload injected into the agent turn when a background shell looks stalled.
#[derive(Clone, Debug)]
pub struct ShellStallNotice {
    pub snapshot: SessionLivenessSnapshot,
    pub stdout_tail: String,
    pub stderr_tail: String,
    pub next_check_in_secs: u64,
}

#[derive(Debug)]
pub struct LivenessTracker {
    started: Instant,
    last_active_at: Instant,
    last_observed_bytes: u64,
    last_output_at: Instant,
    last_accounting: Option<ProcessTreeAccounting>,
    last_cpu_delta_us: u64,
    last_io_delta_bytes: u64,
    active_processes: Option<u32>,
    any_stopped: bool,
    recent_lines: VecDeque<String>,
    stdout_partial: String,
    stderr_partial: String,
    stuck_loop_pattern: Option<String>,
    stuck_loop_since: Option<Instant>,
    interactive_prompt: Option<String>,
    stall_warnings_sent: u32,
    next_stall_check_after: Option<Instant>,
    last_state: LivenessStateKind,
}

impl LivenessTracker {
    pub fn new(now: Instant) -> Self {
        Self {
            started: now,
            last_active_at: now,
            last_observed_bytes: 0,
            last_output_at: now,
            last_accounting: None,
            last_cpu_delta_us: 0,
            last_io_delta_bytes: 0,
            active_processes: None,
            any_stopped: false,
            recent_lines: VecDeque::with_capacity(RECENT_LINES_CAP),
            stdout_partial: String::new(),
            stderr_partial: String::new(),
            stuck_loop_pattern: None,
            stuck_loop_since: None,
            interactive_prompt: None,
            stall_warnings_sent: 0,
            next_stall_check_after: None,
            last_state: LivenessStateKind::ActiveOutput,
        }
    }

    /// Feed newly decoded output text from `pump()` for a specific stream (`"stdout"` or `"stderr"`)
    /// so concurrent stdout/stderr chunks never interleave into the same partial-line buffer.
    pub fn record_output_text(&mut self, stream: &str, text: &str, now: Instant) {
        if text.is_empty() {
            return;
        }
        self.last_output_at = now;
        let partial = if stream == "stderr" {
            &mut self.stderr_partial
        } else {
            &mut self.stdout_partial
        };
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                let trimmed = partial.trim();
                if !trimmed.is_empty() {
                    push_recent_line(&mut self.recent_lines, trimmed);
                }
                partial.clear();
            } else if partial.len() < 512 {
                partial.push(ch);
            }
        }
        // Check trailing partial lines independently per stream (many prompts like `Password: `
        // arrive on stderr without a trailing newline while stdout may hold unrelated partial text).
        let (primary_partial, secondary_partial) = if stream == "stderr" {
            (self.stderr_partial.trim(), self.stdout_partial.trim())
        } else {
            (self.stdout_partial.trim(), self.stderr_partial.trim())
        };
        self.interactive_prompt = detect_interactive_prompt(primary_partial)
            .or_else(|| detect_interactive_prompt(secondary_partial))
            .or_else(|| {
                self.recent_lines
                    .back()
                    .and_then(|line| detect_interactive_prompt(line))
            });
        self.stuck_loop_pattern = detect_stuck_loop(&self.recent_lines);
        if self.stuck_loop_pattern.is_some() {
            self.stuck_loop_since.get_or_insert(now);
        } else {
            self.stuck_loop_since = None;
        }
    }

    /// Evaluate the session at `now` given current cumulative output bytes, optional OS accounting,
    /// and configured `stall_threshold_ms` (`0` disables stall soft-wakeups).
    ///
    /// Returns `(current_state, should_emit_stall_notice, next_check_in_secs)`.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        &mut self,
        now: Instant,
        total_output_bytes: u64,
        last_output_at_ms: u64,
        accounting: Option<ProcessTreeAccounting>,
        stall_threshold_ms: u64,
    ) -> (LivenessStateKind, bool, u64) {
        let output_grew = total_output_bytes > self.last_observed_bytes;
        if output_grew {
            self.last_observed_bytes = total_output_bytes;
            let derived = self.started + Duration::from_millis(last_output_at_ms);
            if derived > self.last_output_at {
                self.last_output_at = derived;
            }
            // Only advance `last_active_at` to the actual output timestamp (not `now`),
            // so a process that printed a prompt at t=0 and hung until the first sample at t=35s
            // does not falsely appear active at t=35s.
            if self.stuck_loop_pattern.is_none() && self.last_output_at > self.last_active_at {
                self.last_active_at = self.last_output_at;
                self.stall_warnings_sent = 0;
                self.next_stall_check_after = None;
            }
        }
        let output_idle_ms = now
            .saturating_duration_since(self.last_output_at)
            .as_millis() as u64;
        let recent_output = output_grew && output_idle_ms < 5_000;

        let mut cpu_delta_us = 0u64;
        let mut io_delta_bytes = 0u64;
        let mut proc_tree_changed = false;
        self.any_stopped = false;
        if let Some(current) = accounting {
            self.active_processes = Some(current.active_processes);
            self.any_stopped = current.any_stopped;
            if let Some(prev) = self.last_accounting {
                cpu_delta_us = current.cpu_time_us.saturating_sub(prev.cpu_time_us);
                io_delta_bytes = current.io_bytes.saturating_sub(prev.io_bytes);
                let pid_set_changed = current.pid_fingerprint != 0
                    && prev.pid_fingerprint != 0
                    && current.pid_fingerprint != prev.pid_fingerprint;
                proc_tree_changed =
                    current.active_processes != prev.active_processes || pid_set_changed;
            }
            self.last_accounting = Some(current);
        }
        self.last_cpu_delta_us = cpu_delta_us;
        self.last_io_delta_bytes = io_delta_bytes;

        let os_active = cpu_delta_us >= ACTIVE_CPU_DELTA_US
            || io_delta_bytes >= ACTIVE_IO_DELTA_BYTES
            || proc_tree_changed;

        let idle_since_active_ms = now
            .saturating_duration_since(self.last_active_at)
            .as_millis() as u64;
        let suspected_mark_ms = if stall_threshold_ms == 0 {
            u64::MAX
        } else {
            (stall_threshold_ms / 2).max(30_000).min(stall_threshold_ms)
        };

        let state = if self.any_stopped {
            LivenessStateKind::Stopped
        } else if self.stuck_loop_pattern.is_some() {
            LivenessStateKind::StuckLoop
        } else if recent_output {
            self.last_active_at = now;
            self.stall_warnings_sent = 0;
            self.next_stall_check_after = None;
            LivenessStateKind::ActiveOutput
        } else if os_active {
            self.last_active_at = now;
            self.stall_warnings_sent = 0;
            self.next_stall_check_after = None;
            LivenessStateKind::ActiveSilent
        } else if self.interactive_prompt.is_some() {
            LivenessStateKind::InteractiveWait
        } else if output_idle_ms < 5_000 {
            LivenessStateKind::ActiveOutput
        } else if idle_since_active_ms < suspected_mark_ms {
            LivenessStateKind::Quiet
        } else {
            LivenessStateKind::SuspectedStall
        };
        self.last_state = state;

        if stall_threshold_ms == 0 {
            return (state, false, 0);
        }

        let stalled_ms = match state {
            LivenessStateKind::StuckLoop => self
                .stuck_loop_since
                .map(|since| now.saturating_duration_since(since).as_millis() as u64)
                .unwrap_or(0),
            _ => now
                .saturating_duration_since(self.last_active_at)
                .as_millis() as u64,
        };
        let trigger_ms = match state {
            LivenessStateKind::ActiveOutput
            | LivenessStateKind::ActiveSilent
            | LivenessStateKind::Quiet => {
                return (state, false, 0);
            }
            LivenessStateKind::Stopped => STOPPED_TRIGGER_MS.min(stall_threshold_ms),
            LivenessStateKind::InteractiveWait => INTERACTIVE_WAIT_TRIGGER_MS.min(stall_threshold_ms),
            LivenessStateKind::StuckLoop => STUCK_LOOP_TRIGGER_MS.min(stall_threshold_ms),
            LivenessStateKind::SuspectedStall => stall_threshold_ms,
        };

        let due = if let Some(next_after) = self.next_stall_check_after {
            now >= next_after
        } else {
            stalled_ms >= trigger_ms
        };

        if !due {
            return (state, false, 0);
        }

        self.stall_warnings_sent = self.stall_warnings_sent.saturating_add(1);
        let shift = self.stall_warnings_sent.saturating_sub(1).min(6);
        let backoff_ms = stall_threshold_ms
            .saturating_mul(1u64 << shift)
            .min(MAX_BACKOFF_MS)
            .max(trigger_ms);
        self.next_stall_check_after = Some(now + Duration::from_millis(backoff_ms));
        (state, true, (backoff_ms / 1000).max(1))
    }

    pub fn build_snapshot(
        &self,
        now: Instant,
        session_id: &str,
        cmd: &str,
        workdir: &str,
        stdout_bytes: u64,
        stderr_bytes: u64,
    ) -> SessionLivenessSnapshot {
        let hint = match self.last_state {
            LivenessStateKind::Stopped => Some(
                "Process group contains an OS-stopped (`T`/`t`) process.".to_owned(),
            ),
            LivenessStateKind::InteractiveWait => self.interactive_prompt.as_ref().map(|p| {
                format!("Output ended on an interactive prompt (`{p}`) with zero CPU/I/O activity.")
            }),
            LivenessStateKind::StuckLoop => self.stuck_loop_pattern.as_ref().map(|p| {
                format!("Output is repeating the same error/retry pattern (`{p}`).")
            }),
            LivenessStateKind::SuspectedStall => Some(
                "No new output and no measurable local process-tree CPU/I/O progress. Note: client-server CLIs (e.g. docker/kubectl/ssh) may appear locally idle while remote work continues."
                    .to_owned(),
            ),
            LivenessStateKind::ActiveSilent => Some(
                "Output is quiet, but local process-tree CPU/I/O or child processes are actively progressing."
                    .to_owned(),
            ),
            LivenessStateKind::Quiet => Some(
                "Waiting quietly between output chunks (within normal idle window).".to_owned(),
            ),
            LivenessStateKind::ActiveOutput => None,
        };
        SessionLivenessSnapshot {
            session_id: session_id.to_owned(),
            cmd: cmd.to_owned(),
            workdir: workdir.to_owned(),
            elapsed_ms: now.saturating_duration_since(self.started).as_millis() as u64,
            output_idle_ms: now.saturating_duration_since(self.last_output_at).as_millis() as u64,
            stalled_ms: now.saturating_duration_since(self.last_active_at).as_millis() as u64,
            state: self.last_state,
            stdout_bytes,
            stderr_bytes,
            cpu_delta_ms: self.last_cpu_delta_us / 1000,
            io_delta_bytes: self.last_io_delta_bytes,
            active_processes: self.active_processes,
            hint,
            stall_warnings_sent: self.stall_warnings_sent,
        }
    }
}

fn push_recent_line(lines: &mut VecDeque<String>, line: &str) {
    let truncated = if line.len() > 240 {
        let end = line.floor_char_boundary(240);
        line[..end].to_owned()
    } else {
        line.to_owned()
    };
    if lines.len() >= RECENT_LINES_CAP {
        lines.pop_front();
    }
    lines.push_back(truncated);
}

/// Normalize volatile digits/timestamps out of a line so repetitive retry errors collapse.
fn normalize_line_pattern(line: &str) -> String {
    let mut out = String::with_capacity(line.len().min(160));
    let mut prev_digit = false;
    for ch in line.trim().chars().take(160) {
        if ch.is_ascii_digit() {
            if !prev_digit {
                out.push('#');
                prev_digit = true;
            }
        } else {
            prev_digit = false;
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

/// Detect when a process is spamming the exact same failure/retry line in a tight loop.
pub fn detect_stuck_loop(lines: &VecDeque<String>) -> Option<String> {
    if lines.len() < STUCK_LOOP_MIN_LINES {
        return None;
    }
    let tail_len = STUCK_LOOP_MIN_LINES;
    let mut counts: BTreeMap<String, (usize, &str)> = BTreeMap::new();
    for line in lines.iter().rev().take(tail_len) {
        let key = normalize_line_pattern(line);
        if key.len() < 8 {
            continue;
        }
        counts
            .entry(key)
            .and_modify(|(c, _)| *c += 1)
            .or_insert((1, line.as_str()));
    }
    // Only flag as a stuck loop when <= 2 normalized patterns account for >= 10 of the last 12 lines
    // AND the dominant pattern contains an error/retry indicator (avoid flagging benign progress bars).
    let (dominant_key, (dominant_count, sample)) = counts
        .iter()
        .max_by_key(|(_, (c, _))| *c)?;
    if counts.len() > 2 || *dominant_count < 10 {
        return None;
    }
    let looks_like_error_or_retry = [
        "error",
        "failed",
        "retry",
        "retrying",
        "refused",
        "timeout",
        "timed out",
        "unreachable",
        "denied",
        "cannot connect",
        "waiting for",
        "reconnecting",
    ]
    .iter()
    .any(|kw| dominant_key.contains(kw));
    looks_like_error_or_retry.then(|| (*sample).to_owned())
}

/// Detect common interactive CLI prompts waiting on stdin/TTY.
pub fn detect_interactive_prompt(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.len() > 200 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let matched = lower.ends_with("password:")
        || lower.contains("enter passphrase")
        || lower.contains("passphrase for")
        || lower.contains("[y/n]")
        || lower.contains("(y/n)")
        || lower.contains("(yes/no)")
        || lower.contains("[yes/no]")
        || lower.contains("press any key")
        || lower.contains("press enter to continue")
        || lower.contains("are you sure you want to continue")
        || lower.ends_with("continue? [y/n]")
        || (lower.starts_with("enter ") && lower.ends_with(':'));
    matched.then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_output_and_active_silent_cpu_io_prevent_stall_trigger() {
        let start = Instant::now();
        let mut tracker = LivenessTracker::new(start);

        // 1. Continuous output keeps the session active well past 15 minutes (900s).
        for minute in 1..=25u64 {
            let now = start + Duration::from_secs(minute * 60);
            tracker.record_output_text(
                "stdout",
                &format!("Step {minute}/25 : RUN apt-get install\n"),
                now,
            );
            let baseline_acc = ProcessTreeAccounting {
                cpu_time_us: minute * 1_000_000,
                io_bytes: minute * 64 * 1024,
                active_processes: 2,
                any_stopped: false,
                pid_fingerprint: 100,
            };
            let (state, stall, _) =
                tracker.evaluate(now, minute * 100, minute * 60_000, Some(baseline_acc), 180_000);
            assert_eq!(state, LivenessStateKind::ActiveOutput);
            assert!(!stall, "active output at minute {minute} must never stall");
        }

        // 2. Output goes silent for 10 minutes, but CPU keeps growing (e.g. LTO linking).
        let base_bytes = 2500;
        let last_out_ms = 25 * 60_000;
        for step in 1..=10u64 {
            let now = start + Duration::from_secs(25 * 60 + step * 60);
            let acc = ProcessTreeAccounting {
                cpu_time_us: 25_000_000 + step * 10_000_000, // +10s CPU each minute
                io_bytes: 25 * 64 * 1024 + step * 1024 * 1024,
                active_processes: 3,
                any_stopped: false,
                pid_fingerprint: 100,
            };
            let (state, stall, _) =
                tracker.evaluate(now, base_bytes, last_out_ms, Some(acc), 180_000);
            assert_eq!(state, LivenessStateKind::ActiveSilent);
            assert!(!stall, "active CPU/IO at silent step {step} must never stall");
        }

        // 3. Short-lived worker PID churn (constant count, lower cumulative CPU on new PID)
        // must still be recognized as ActiveSilent via pid_fingerprint.
        let churn_now = start + Duration::from_secs(36 * 60);
        let churn_acc = ProcessTreeAccounting {
            cpu_time_us: 5_000, // smaller than previous because old child exited
            io_bytes: 512,
            active_processes: 3, // same count as before
            any_stopped: false,
            pid_fingerprint: 999, // different live PID set
        };
        let (state, stall, _) =
            tracker.evaluate(churn_now, base_bytes, last_out_ms, Some(churn_acc), 180_000);
        assert_eq!(state, LivenessStateKind::ActiveSilent);
        assert!(!stall);
    }

    #[test]
    fn zero_progress_transitions_quiet_then_suspected_stall_with_backoff_and_resets() {
        let start = Instant::now();
        let mut tracker = LivenessTracker::new(start);
        let frozen = ProcessTreeAccounting {
            cpu_time_us: 100_000,
            io_bytes: 1024,
            active_processes: 1,
            any_stopped: false,
            pid_fingerprint: 42,
        };
        // Prime baseline accounting.
        let _ = tracker.evaluate(start + Duration::from_secs(10), 10, 0, Some(frozen), 180_000);

        // At 20s (< 90s half-threshold) -> Quiet (not flashing SuspectedStall on brief silence).
        let (state, due, _) = tracker.evaluate(
            start + Duration::from_secs(20),
            10,
            0,
            Some(frozen),
            180_000,
        );
        assert_eq!(state, LivenessStateKind::Quiet);
        assert!(!due);

        // At 120s (>= 90s half-threshold, < 180s) -> SuspectedStall, not yet due for wakeup.
        let (state, due, _) = tracker.evaluate(
            start + Duration::from_secs(120),
            10,
            0,
            Some(frozen),
            180_000,
        );
        assert_eq!(state, LivenessStateKind::SuspectedStall);
        assert!(!due);

        // At 190s -> first soft wakeup fires, next backoff = 180s.
        let (state, due, next_secs) = tracker.evaluate(
            start + Duration::from_secs(190),
            10,
            0,
            Some(frozen),
            180_000,
        );
        assert_eq!(state, LivenessStateKind::SuspectedStall);
        assert!(due);
        assert_eq!(next_secs, 180);

        // At 250s -> still inside backoff window.
        let (_, due, _) = tracker.evaluate(
            start + Duration::from_secs(250),
            10,
            0,
            Some(frozen),
            180_000,
        );
        assert!(!due);

        // At 380s -> second soft wakeup fires, backoff doubles to 360s.
        let (_, due, next_secs) = tracker.evaluate(
            start + Duration::from_secs(380),
            10,
            0,
            Some(frozen),
            180_000,
        );
        assert!(due);
        assert_eq!(next_secs, 360);

        // New output arrives -> resets stall counter and backoff.
        let resume = start + Duration::from_secs(400);
        tracker.record_output_text("stdout", "layer extracted\n", resume);
        let (state, due, _) = tracker.evaluate(resume, 26, 400_000, Some(frozen), 180_000);
        assert_eq!(state, LivenessStateKind::ActiveOutput);
        assert!(!due);
        assert_eq!(tracker.stall_warnings_sent, 0);
    }

    #[test]
    fn interactive_prompt_split_streams_stuck_loop_and_stopped_are_detected() {
        let start = Instant::now();
        let mut tracker = LivenessTracker::new(start);
        // Concurrent partial stdout + stderr prompt must not corrupt each other.
        tracker.record_output_text("stdout", "downloading chunk ", start);
        tracker.record_output_text("stderr", "Enter passphrase for key '/root/.ssh/id_ed25519': ", start);
        tracker.record_output_text("stdout", "42%", start);
        let (state, due, _) = tracker.evaluate(
            start + Duration::from_secs(35),
            90,
            0,
            None,
            180_000,
        );
        assert_eq!(state, LivenessStateKind::InteractiveWait);
        assert!(due, "interactive prompt on stderr should remain intact despite stdout partial chunk");

        let mut loop_tracker = LivenessTracker::new(start);
        for i in 1..=14u64 {
            let t = start + Duration::from_secs(i * 5);
            loop_tracker.record_output_text(
                "stderr",
                &format!("[12:00:{i:02}] Retrying connection to db:5432 - connection refused\n"),
                t,
            );
            let _ = loop_tracker.evaluate(t, i * 60, i * 5000, None, 180_000);
        }
        let (state, due, _) = loop_tracker.evaluate(
            start + Duration::from_secs(75),
            14 * 60,
            70_000,
            None,
            180_000,
        );
        assert_eq!(state, LivenessStateKind::StuckLoop);
        assert!(due);

        let mut stop_tracker = LivenessTracker::new(start);
        let stopped = ProcessTreeAccounting {
            cpu_time_us: 1000,
            io_bytes: 0,
            active_processes: 1,
            any_stopped: true,
            pid_fingerprint: 1,
        };
        let (state, due, _) = stop_tracker.evaluate(
            start + Duration::from_secs(20),
            0,
            0,
            Some(stopped),
            180_000,
        );
        assert_eq!(state, LivenessStateKind::Stopped);
        assert!(due);
    }

    #[test]
    fn disabled_stall_threshold_never_emits_soft_wakeup() {
        let start = Instant::now();
        let mut tracker = LivenessTracker::new(start);
        let (state, due, _) = tracker.evaluate(
            start + Duration::from_secs(7200),
            0,
            0,
            None,
            0,
        );
        assert_eq!(state, LivenessStateKind::Quiet);
        assert!(!due);
    }

    #[test]
    fn linux_proc_stat_io_and_macos_timebase_and_pid_hash_are_accurate() {
        // utime=250, stime=150, cutime=100, cstime=50 => 550 ticks @ 100 Hz => 5_500_000 us
        let stat = "4210 (docker buildx (v2)) S 4200 4200 4200 0 -1 4194304 100 0 0 0 250 150 100 50 20 0 4 0 12345";
        let (cpu_us, is_zombie, is_stopped) =
            crate::tools::project_process::parse_linux_proc_stat(stat, 4200, 100).unwrap();
        assert_eq!(cpu_us, 5_500_000);
        assert!(!is_zombie);
        assert!(!is_stopped);
        assert!(crate::tools::project_process::parse_linux_proc_stat(stat, 9999, 100).is_none());

        let stopped_stat = "4211 (vim) T 4200 4200 4200 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 0 12345";
        let (_, _, is_stopped) =
            crate::tools::project_process::parse_linux_proc_stat(stopped_stat, 4200, 100).unwrap();
        assert!(is_stopped);

        let io = "rchar: 12000\nwchar: 8000\nsyscr: 50\nread_bytes: 4096\n";
        assert_eq!(crate::tools::project_process::parse_linux_proc_io(io), 20_000);

        // Intel Mac (1/1 ns/tick): 1_000_000_000 ticks == 1_000_000 us (1s)
        assert_eq!(
            crate::tools::project_process::mach_ticks_to_micros(1_000_000_000, 1, 1),
            1_000_000
        );
        // Apple Silicon Mac (24 MHz => 125/3 ns/tick): 24_000_000 ticks == 1_000_000 us (1s)
        assert_eq!(
            crate::tools::project_process::mach_ticks_to_micros(24_000_000, 125, 3),
            1_000_000
        );

        // PID fingerprint is order-independent and changes when PIDs rotate.
        let h1 = crate::tools::project_process::hash_sorted_pids(&mut [200, 100]);
        let h2 = crate::tools::project_process::hash_sorted_pids(&mut [100, 200]);
        let h3 = crate::tools::project_process::hash_sorted_pids(&mut [100, 201]);
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }
}
