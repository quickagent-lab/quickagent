//! Playback controller for audio & video files with pause/resume, seek, speed (0.5x..2.0x),
//! volume/mute, loop, and optional synchronized video frame snapshots.

use crate::audio_io::run_audio_output_loop;
use crate::{bg_command, decode_audio_to_pcm16, probe_media_file};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerState {
    Playing,
    Paused,
    Ended,
    Error,
}

#[derive(Debug, Clone)]
pub struct PlayerSnapshot {
    pub state: PlayerState,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub speed: f32,
    pub volume: f32,
    pub muted: bool,
    pub looping: bool,
    pub error: Option<String>,
    /// Latest decoded video frame `(width, height, straight RGBA8)` if this is a video file.
    pub video_frame: Option<(u32, u32, Vec<u8>)>,
}

struct SharedCtrl {
    stop: Arc<AtomicBool>,
    paused: AtomicBool,
    muted: AtomicBool,
    looping: AtomicBool,
    /// Fixed-point 1000 = 1.0x
    speed_x1000: AtomicU32,
    /// Fixed-point 1000 = 1.0
    volume_x1000: AtomicU32,
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    /// `u64::MAX` means no pending seek.
    pending_seek_ms: AtomicU64,
    ended: AtomicBool,
    error: Mutex<Option<String>>,
    video_frame: Mutex<Option<(u32, u32, Vec<u8>)>>,
}

pub struct MediaPlayer {
    pub path: PathBuf,
    pub is_video: bool,
    ctrl: Arc<SharedCtrl>,
}

impl Drop for MediaPlayer {
    fn drop(&mut self) {
        self.ctrl.stop.store(true, Ordering::Release);
    }
}

impl MediaPlayer {
    /// Open and start playing an audio or video file asynchronously on background worker threads.
    pub fn open(path: PathBuf, is_video: bool) -> Self {
        let meta = probe_media_file(&path);
        let ctrl = Arc::new(SharedCtrl {
            stop: Arc::new(AtomicBool::new(false)),
            paused: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            looping: AtomicBool::new(false),
            speed_x1000: AtomicU32::new(1000),
            volume_x1000: AtomicU32::new(1000),
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(meta.duration_ms),
            pending_seek_ms: AtomicU64::new(u64::MAX),
            ended: AtomicBool::new(false),
            error: Mutex::new(None),
            video_frame: Mutex::new(None),
        });

        let p_audio = path.clone();
        let c_audio = ctrl.clone();
        let _ = std::thread::Builder::new()
            .name("qa-media-audio".into())
            .spawn(move || run_audio_worker(&p_audio, c_audio));

        if is_video {
            let p_vid = path.clone();
            let c_vid = ctrl.clone();
            let _ = std::thread::Builder::new()
                .name("qa-media-video".into())
                .spawn(move || run_video_frame_worker(&p_vid, c_vid));
        }

        Self {
            path,
            is_video,
            ctrl,
        }
    }

    pub fn toggle_pause(&self) {
        if self.ctrl.ended.load(Ordering::Acquire) {
            self.seek_ms(0);
            self.ctrl.ended.store(false, Ordering::Release);
            self.ctrl.paused.store(false, Ordering::Release);
        } else {
            self.ctrl.paused.fetch_xor(true, Ordering::AcqRel);
        }
    }

    pub fn seek_ms(&self, ms: u64) {
        let dur = self.ctrl.duration_ms.load(Ordering::Relaxed);
        let target = if dur > 0 { ms.min(dur) } else { ms };
        self.ctrl.pending_seek_ms.store(target, Ordering::Release);
        self.ctrl.position_ms.store(target, Ordering::Relaxed);
        self.ctrl.ended.store(false, Ordering::Release);
    }

    pub fn set_speed(&self, speed: f32) {
        let clamped = speed.clamp(0.5, 2.0);
        self.ctrl
            .speed_x1000
            .store((clamped * 1000.0).round() as u32, Ordering::Relaxed);
    }

    pub fn toggle_mute(&self) {
        self.ctrl.muted.fetch_xor(true, Ordering::Relaxed);
    }

    pub fn toggle_loop(&self) {
        self.ctrl.looping.fetch_xor(true, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        let err = self.ctrl.error.lock().ok().and_then(|e| e.clone());
        let state = if err.is_some() {
            PlayerState::Error
        } else if self.ctrl.ended.load(Ordering::Acquire) {
            PlayerState::Ended
        } else if self.ctrl.paused.load(Ordering::Acquire) {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        };
        PlayerSnapshot {
            state,
            position_ms: self.ctrl.position_ms.load(Ordering::Relaxed),
            duration_ms: self.ctrl.duration_ms.load(Ordering::Relaxed),
            speed: self.ctrl.speed_x1000.load(Ordering::Relaxed) as f32 / 1000.0,
            volume: self.ctrl.volume_x1000.load(Ordering::Relaxed) as f32 / 1000.0,
            muted: self.ctrl.muted.load(Ordering::Relaxed),
            looping: self.ctrl.looping.load(Ordering::Relaxed),
            error: err,
            video_frame: self.ctrl.video_frame.lock().ok().and_then(|f| f.clone()),
        }
    }
}

fn run_audio_worker(path: &Path, ctrl: Arc<SharedCtrl>) {
    let (samples, sr, ch) = match decode_audio_to_pcm16(path) {
        Ok(v) => v,
        Err(e) => {
            if let Ok(mut g) = ctrl.error.lock() {
                *g = Some(e);
            }
            return;
        }
    };
    let ch_usize = ch.max(1) as usize;
    let total_frames = samples.len() / ch_usize;
    let dur_ms = (total_frames as u64).saturating_mul(1000) / sr.max(1) as u64;
    if dur_ms > 0 {
        ctrl.duration_ms.store(dur_ms, Ordering::Relaxed);
    }

    let mut frame_pos: f64 = 0.0;
    let stop = ctrl.stop.clone();
    let ctrl_cb = ctrl.clone();
    let res = run_audio_output_loop(sr, ch, stop, move |out: &mut [i16]| {
        if ctrl_cb.stop.load(Ordering::Acquire) {
            return false;
        }
        let seek = ctrl_cb.pending_seek_ms.swap(u64::MAX, Ordering::AcqRel);
        if seek != u64::MAX {
            frame_pos = (seek as f64 * sr as f64 / 1000.0).clamp(0.0, total_frames as f64);
        }
        if ctrl_cb.paused.load(Ordering::Acquire) || ctrl_cb.ended.load(Ordering::Acquire) {
            out.fill(0);
            return true;
        }
        let speed = (ctrl_cb.speed_x1000.load(Ordering::Relaxed) as f64 / 1000.0).clamp(0.5, 2.0);
        let gain = if ctrl_cb.muted.load(Ordering::Relaxed) {
            0.0_f32
        } else {
            (ctrl_cb.volume_x1000.load(Ordering::Relaxed) as f32 / 1000.0).clamp(0.0, 1.5)
        };
        let out_frames = out.len() / ch_usize;
        for f in 0..out_frames {
            let idx = frame_pos as usize;
            if idx >= total_frames {
                if ctrl_cb.looping.load(Ordering::Relaxed) {
                    frame_pos = 0.0;
                } else {
                    for s in &mut out[f * ch_usize..] {
                        *s = 0;
                    }
                    ctrl_cb.ended.store(true, Ordering::Release);
                    ctrl_cb.position_ms.store(dur_ms, Ordering::Relaxed);
                    return true;
                }
            }
            let idx = (frame_pos as usize).min(total_frames.saturating_sub(1));
            for c in 0..ch_usize {
                let sample = samples[idx * ch_usize + c] as f32 * gain;
                out[f * ch_usize + c] = sample.clamp(-32768.0, 32767.0) as i16;
            }
            frame_pos += speed;
        }
        let pos_ms = ((frame_pos * 1000.0) / sr.max(1) as f64).round() as u64;
        ctrl_cb.position_ms.store(pos_ms.min(dur_ms), Ordering::Relaxed);
        true
    });

    if let Err(e) = res
        && let Ok(mut g) = ctrl.error.lock()
    {
        *g = Some(e);
    }
}

/// Optional video frame sampler synced to `ctrl.position_ms` via `ffmpeg` (`CREATE_NO_WINDOW`).
/// Renders smooth preview frames without linking heavy C codec libraries into the binary.
fn run_video_frame_worker(path: &Path, ctrl: Arc<SharedCtrl>) {
    let mut last_sampled_ms = u64::MAX;
    while !ctrl.stop.load(Ordering::Acquire) {
        let pos_ms = ctrl.position_ms.load(Ordering::Relaxed);
        let should_fetch = last_sampled_ms == u64::MAX || pos_ms.abs_diff(last_sampled_ms) >= 180;
        if should_fetch {
            let secs = format!("{:.2}", pos_ms as f64 / 1000.0);
            if let Ok(out) = bg_command("ffmpeg")
                .args(["-v", "error", "-ss", &secs, "-i"])
                .arg(path)
                .args([
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale='min(720,iw)':-2",
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "mjpeg",
                    "pipe:1",
                ])
                .output()
                && out.status.success()
                && !out.stdout.is_empty()
                && let Ok(img) = image::load_from_memory(&out.stdout)
            {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                if let Ok(mut g) = ctrl.video_frame.lock() {
                    *g = Some((w, h, rgba.into_raw()));
                }
                last_sampled_ms = pos_ms;
            } else {
                // ffmpeg unavailable on host: stop retrying frame loop silently; audio still plays.
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
}
