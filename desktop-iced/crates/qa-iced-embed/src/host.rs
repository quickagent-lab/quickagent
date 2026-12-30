//! Host-side process manager for `iced-embed-v1` embedded plugins.

use crate::protocol::{EmbeddedFrame, HostEvent, PluginControl, PluginPacket, read_packet};
use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Clone)]
pub struct EmbedHostStatus {
    pub alive: bool,
    pub exit_error: Option<String>,
    pub stderr_tail: Vec<String>,
}

struct SharedState {
    latest_frame: Option<EmbeddedFrame>,
    controls: VecDeque<PluginControl>,
    stderr_tail: VecDeque<String>,
    exit_error: Option<String>,
}

pub struct EmbedHost {
    child: Mutex<Option<Child>>,
    stdin: Mutex<Option<BufWriter<ChildStdin>>>,
    shared: Arc<Mutex<SharedState>>,
    alive: Arc<AtomicBool>,
}

impl EmbedHost {
    pub fn spawn(
        program: &Path,
        cwd: &Path,
        extra_args: &[String],
        init: HostEvent,
    ) -> Result<Self> {
        let mut cmd = Command::new(program);
        cmd.current_dir(cwd)
            .arg("--embed-stdio")
            .args(extra_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
            if std::env::var_os("HOME").is_none_or(|v| v.is_empty())
                && let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty())
            {
                cmd.env("HOME", profile);
            }
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn embedded plugin {}", program.display()))?;
        #[cfg(windows)]
        attach_windows_kill_on_close_job(&child);
        let stdin = child.stdin.take().context("embedded plugin stdin missing")?;
        let stdout = child.stdout.take().context("embedded plugin stdout missing")?;
        let stderr = child.stderr.take().context("embedded plugin stderr missing")?;

        let shared = Arc::new(Mutex::new(SharedState {
            latest_frame: None,
            controls: VecDeque::new(),
            stderr_tail: VecDeque::with_capacity(40),
            exit_error: None,
        }));
        let alive = Arc::new(AtomicBool::new(true));

        // Stdout reader thread: continuously decodes QAEM frames, keeping only the latest frame.
        {
            let shared = Arc::clone(&shared);
            let alive = Arc::clone(&alive);
            std::thread::Builder::new()
                .name("qa-embed-stdout".into())
                .spawn(move || {
                    let mut reader = BufReader::with_capacity(256 * 1024, stdout);
                    loop {
                        match read_packet(&mut reader) {
                            Ok(Some(PluginPacket::Frame(frame))) => {
                                if let Ok(mut g) = shared.lock() {
                                    g.latest_frame = Some(frame);
                                }
                            }
                            Ok(Some(PluginPacket::Control(ctrl))) => {
                                if let Ok(mut g) = shared.lock() {
                                    if g.controls.len() >= 64 {
                                        g.controls.pop_front();
                                    }
                                    g.controls.push_back(ctrl);
                                }
                            }
                            Ok(None) => {
                                alive.store(false, Ordering::Release);
                                break;
                            }
                            Err(err) => {
                                if let Ok(mut g) = shared.lock() {
                                    g.exit_error = Some(format!("嵌入式插件帧流中断：{err:#}"));
                                }
                                alive.store(false, Ordering::Release);
                                break;
                            }
                        }
                    }
                })
                .ok();
        }

        // Stderr drain thread: keeps last 30 lines for diagnostics, never blocks child.
        {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("qa-embed-stderr".into())
                .spawn(move || {
                    let reader = BufReader::new(stderr);
                    for line in reader.lines().map_while(Result::ok) {
                        if line.trim().is_empty() {
                            continue;
                        }
                        if let Ok(mut g) = shared.lock() {
                            if g.stderr_tail.len() >= 30 {
                                g.stderr_tail.pop_front();
                            }
                            g.stderr_tail.push_back(line);
                        }
                    }
                })
                .ok();
        }

        let host = Self {
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(Some(BufWriter::new(stdin))),
            shared,
            alive,
        };
        host.send(&init)?;
        Ok(host)
    }

    pub fn send(&self, event: &HostEvent) -> Result<()> {
        let mut guard = self.stdin.lock().unwrap();
        let Some(writer) = guard.as_mut() else {
            return Ok(());
        };
        let line = serde_json::to_string(event)?;
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        Ok(())
    }

    pub fn take_latest_frame(&self, last_seq: u32) -> Option<EmbeddedFrame> {
        let mut guard = self.shared.lock().ok()?;
        let newer = guard
            .latest_frame
            .as_ref()
            .is_some_and(|f| f.seq != last_seq);
        if newer {
            guard.latest_frame.take()
        } else {
            None
        }
    }

    pub fn drain_controls(&self) -> Vec<PluginControl> {
        let Ok(mut guard) = self.shared.lock() else {
            return Vec::new();
        };
        guard.controls.drain(..).collect()
    }

    pub fn status(&self) -> EmbedHostStatus {
        let alive_flag = self.alive.load(Ordering::Acquire);
        let mut exit_err = None;
        if let Ok(mut cg) = self.child.lock()
            && let Some(ch) = cg.as_mut()
            && let Ok(Some(st)) = ch.try_wait()
        {
            self.alive.store(false, Ordering::Release);
            if !st.success() {
                exit_err = Some(format!("嵌入式插件进程已退出（status={st}）"));
            }
        }
        let Ok(g) = self.shared.lock() else {
            return EmbedHostStatus {
                alive: alive_flag,
                exit_error: exit_err,
                stderr_tail: Vec::new(),
            };
        };
        EmbedHostStatus {
            alive: self.alive.load(Ordering::Acquire),
            exit_error: g.exit_error.clone().or(exit_err),
            stderr_tail: g.stderr_tail.iter().cloned().collect(),
        }
    }

    pub fn shutdown(&self) {
        let _ = self.send(&HostEvent::Shutdown);
        if let Ok(mut sg) = self.stdin.lock() {
            *sg = None;
        }
        if let Ok(mut cg) = self.child.lock()
            && let Some(mut child) = cg.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.alive.store(false, Ordering::Release);
    }
}

impl Drop for EmbedHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(windows)]
fn attach_windows_kill_on_close_job(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(
            attrs: *const core::ffi::c_void,
            name: *const u16,
        ) -> *mut core::ffi::c_void;
        fn SetInformationJobObject(
            job: *mut core::ffi::c_void,
            class: u32,
            info: *const core::ffi::c_void,
            len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(
            job: *mut core::ffi::c_void,
            process: *mut core::ffi::c_void,
        ) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
    }

    static JOB: OnceLock<usize> = OnceLock::new();
    let job_raw = *JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if h.is_null() {
            return 0;
        }
        let mut info: JobObjectExtendedLimitInformation = std::mem::zeroed();
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            h,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
            (&info as *const JobObjectExtendedLimitInformation).cast(),
            std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
        ) == 0
        {
            let _ = CloseHandle(h);
            return 0;
        }
        h as usize
    });

    if job_raw != 0 {
        unsafe {
            let _ = AssignProcessToJobObject(
                job_raw as *mut core::ffi::c_void,
                child.as_raw_handle().cast(),
            );
        }
    }
}
