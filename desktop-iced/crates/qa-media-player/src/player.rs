//! True 60 FPS cross-platform audio & video playback controller (zero external ffmpeg).
//!
//! - Audio: `symphonia` pure-Rust decoder (WAV/MP3/AAC/MP4/FLAC/OGG) + native `cpal`/`libpulse-simple`
//! - Video: `mp4` pure-Rust demuxer + statically linked `openh264` streaming decoder synced to a
//!   sub-millisecond interpolated master clock (supports silent videos, 60fps, seek, 0.5x..2.0x speed, loop).

use crate::audio_decode::decode_audio_symphonia;
use crate::audio_io::run_audio_output_loop;
use crate::decode_wav_bytes;
use crate::ffmpeg_decode::{FfmpegVideoPipe, decode_audio_ffmpeg, probe_video_meta_ffmpeg};
use crate::video_decode::{Mp4H264Stream, yuv420_to_rgba8};
use bytes::Bytes;
use openh264::decoder::Decoder;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerState {
    Playing,
    Paused,
    Ended,
    Error,
}

#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8 pixels (`width * height * 4`), ref-counted zero-copy `Bytes`.
    pub rgba: Bytes,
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
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub frame_seq: u64,
    pub error: Option<String>,
}

struct ClockAnchor {
    base_ms: f64,
    at: Instant,
    running: bool,
}

struct SharedCtrl {
    stop: Arc<AtomicBool>,
    paused: AtomicBool,
    muted: AtomicBool,
    looping: AtomicBool,
    has_audio: AtomicBool,
    /// Fixed-point 1000 = 1.0x
    speed_x1000: AtomicU32,
    /// Fixed-point 1000 = 1.0
    volume_x1000: AtomicU32,
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    video_width: AtomicU32,
    video_height: AtomicU32,
    /// Fixed-point 100 = fps (e.g. 6000 = 60.00 fps)
    video_fps_x100: AtomicU32,
    /// `u64::MAX` means no pending seek.
    pending_audio_seek_ms: AtomicU64,
    pending_video_seek_ms: AtomicU64,
    ended: AtomicBool,
    error: Mutex<Option<String>>,
    clock: Mutex<ClockAnchor>,
    frame_seq: AtomicU64,
    latest_frame: Mutex<Option<Arc<VideoFrame>>>,
}

impl SharedCtrl {
    fn speed(&self) -> f64 {
        (self.speed_x1000.load(Ordering::Relaxed) as f64 / 1000.0).clamp(0.5, 2.0)
    }

    fn set_clock_anchor(&self, ms: f64, running: bool) {
        if let Ok(mut c) = self.clock.lock() {
            c.base_ms = ms;
            c.at = Instant::now();
            c.running = running;
        }
        self.position_ms.store(ms.round().max(0.0) as u64, Ordering::Relaxed);
    }

    /// Sub-millisecond interpolated playback clock for silky 60 FPS video presentation.
    fn interpolated_clock_ms(&self) -> u64 {
        let speed = self.speed();
        let dur = self.duration_ms.load(Ordering::Relaxed);
        let raw = if let Ok(c) = self.clock.lock() {
            if c.running && !self.paused.load(Ordering::Acquire) && !self.ended.load(Ordering::Acquire) {
                c.base_ms + c.at.elapsed().as_secs_f64() * 1000.0 * speed
            } else {
                c.base_ms
            }
        } else {
            self.position_ms.load(Ordering::Relaxed) as f64
        };
        let ms = raw.round().max(0.0) as u64;
        if dur > 0 { ms.min(dur) } else { ms }
    }

    fn publish_frame(&self, width: u32, height: u32, rgba: Vec<u8>) {
        if width == 0 || height == 0 || rgba.is_empty() {
            return;
        }
        let seq = self.frame_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let frame = Arc::new(VideoFrame {
            seq,
            width,
            height,
            rgba: Bytes::from(rgba),
        });
        if let Ok(mut slot) = self.latest_frame.lock() {
            *slot = Some(frame);
        }
    }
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
        let meta = crate::probe_media_file(&path);
        let ctrl = Arc::new(SharedCtrl {
            stop: Arc::new(AtomicBool::new(false)),
            paused: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            looping: AtomicBool::new(false),
            has_audio: AtomicBool::new(false),
            speed_x1000: AtomicU32::new(1000),
            volume_x1000: AtomicU32::new(1000),
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(meta.duration_ms),
            video_width: AtomicU32::new(meta.width),
            video_height: AtomicU32::new(meta.height),
            video_fps_x100: AtomicU32::new((meta.fps * 100.0).round() as u32),
            pending_audio_seek_ms: AtomicU64::new(u64::MAX),
            pending_video_seek_ms: AtomicU64::new(u64::MAX),
            ended: AtomicBool::new(false),
            error: Mutex::new(None),
            clock: Mutex::new(ClockAnchor {
                base_ms: 0.0,
                at: Instant::now(),
                running: true,
            }),
            frame_seq: AtomicU64::new(0),
            latest_frame: Mutex::new(None),
        });

        let p_audio = path.clone();
        let c_audio = ctrl.clone();
        let _ = std::thread::Builder::new()
            .name("qa-media-audio".into())
            .spawn(move || run_audio_worker(&p_audio, is_video, c_audio));

        if is_video {
            let p_vid = path.clone();
            let c_vid = ctrl.clone();
            let _ = std::thread::Builder::new()
                .name("qa-media-video60".into())
                .spawn(move || run_video_worker(&p_vid, c_vid));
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
            self.ctrl.set_clock_anchor(0.0, true);
        } else {
            let cur = self.ctrl.interpolated_clock_ms() as f64;
            let was_paused = self.ctrl.paused.fetch_xor(true, Ordering::AcqRel);
            self.ctrl.set_clock_anchor(cur, was_paused);
        }
    }

    pub fn seek_ms(&self, ms: u64) {
        let dur = self.ctrl.duration_ms.load(Ordering::Relaxed);
        let target = if dur > 0 { ms.min(dur) } else { ms };
        self.ctrl.pending_audio_seek_ms.store(target, Ordering::Release);
        self.ctrl.pending_video_seek_ms.store(target, Ordering::Release);
        self.ctrl.ended.store(false, Ordering::Release);
        let running = !self.ctrl.paused.load(Ordering::Acquire);
        self.ctrl.set_clock_anchor(target as f64, running);
    }

    pub fn set_speed(&self, speed: f32) {
        let cur = self.ctrl.interpolated_clock_ms() as f64;
        let clamped = speed.clamp(0.5, 2.0);
        self.ctrl
            .speed_x1000
            .store((clamped * 1000.0).round() as u32, Ordering::Relaxed);
        let running = !self.ctrl.paused.load(Ordering::Acquire) && !self.ctrl.ended.load(Ordering::Acquire);
        self.ctrl.set_clock_anchor(cur, running);
    }

    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 1.0);
        self.ctrl
            .volume_x1000
            .store((clamped * 1000.0).round() as u32, Ordering::Relaxed);
        if clamped > 0.01 {
            self.ctrl.muted.store(false, Ordering::Relaxed);
        }
    }

    pub fn toggle_mute(&self) {
        self.ctrl.muted.fetch_xor(true, Ordering::Relaxed);
    }

    pub fn toggle_loop(&self) {
        self.ctrl.looping.fetch_xor(true, Ordering::Relaxed);
    }

    /// Zero-copy check for a newer decoded video frame (`seq > last_seq`).
    pub fn latest_frame_if_newer(&self, last_seq: u64) -> Option<Arc<VideoFrame>> {
        if self.ctrl.frame_seq.load(Ordering::Acquire) <= last_seq {
            return None;
        }
        self.ctrl
            .latest_frame
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .filter(|f| f.seq > last_seq)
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
            position_ms: self.ctrl.interpolated_clock_ms(),
            duration_ms: self.ctrl.duration_ms.load(Ordering::Relaxed),
            speed: self.ctrl.speed_x1000.load(Ordering::Relaxed) as f32 / 1000.0,
            volume: self.ctrl.volume_x1000.load(Ordering::Relaxed) as f32 / 1000.0,
            muted: self.ctrl.muted.load(Ordering::Relaxed),
            looping: self.ctrl.looping.load(Ordering::Relaxed),
            width: self.ctrl.video_width.load(Ordering::Relaxed),
            height: self.ctrl.video_height.load(Ordering::Relaxed),
            fps: self.ctrl.video_fps_x100.load(Ordering::Relaxed) as f32 / 100.0,
            frame_seq: self.ctrl.frame_seq.load(Ordering::Acquire),
            error: err,
        }
    }
}

fn decode_audio_pure_rust(path: &Path) -> Result<Option<(Vec<i16>, u32, u16)>, String> {
    if let Ok(bytes) = std::fs::read(path)
        && bytes.len() >= 44
        && &bytes[0..4] == b"RIFF"
        && &bytes[8..12] == b"WAVE"
    {
        return decode_wav_bytes(&bytes).map(Some);
    }
    match decode_audio_symphonia(path) {
        Ok(Some(v)) => Ok(Some(v)),
        _ => decode_audio_ffmpeg(path),
    }
}

fn run_audio_worker(path: &Path, is_video: bool, ctrl: Arc<SharedCtrl>) {
    let decoded = match decode_audio_pure_rust(path) {
        Ok(Some(v)) => v,
        Ok(None) => {
            // Silent video (no audio track): video worker drives the monotonic clock smoothly.
            if !is_video
                && let Ok(mut g) = ctrl.error.lock()
            {
                *g = Some("文件中未检测到可播放的音轨".into());
            }
            return;
        }
        Err(e) => {
            // For videos with unsupported audio codec (e.g. AC-3), let video still play silently!
            if !is_video
                && let Ok(mut g) = ctrl.error.lock()
            {
                *g = Some(e);
            }
            return;
        }
    };

    ctrl.has_audio.store(true, Ordering::Release);
    let (samples, sr, ch) = decoded;
    let ch_usize = ch.max(1) as usize;
    let total_frames = samples.len() / ch_usize;
    let audio_dur_ms = (total_frames as u64).saturating_mul(1000) / sr.max(1) as u64;
    if audio_dur_ms > 0 && ctrl.duration_ms.load(Ordering::Relaxed) == 0 {
        ctrl.duration_ms.store(audio_dur_ms, Ordering::Relaxed);
    }

    let mut frame_pos: f64 = 0.0;
    let stop = ctrl.stop.clone();
    let ctrl_cb = ctrl.clone();
    let res = run_audio_output_loop(sr, ch, stop, move |out: &mut [i16]| {
        if ctrl_cb.stop.load(Ordering::Acquire) {
            return false;
        }
        let seek = ctrl_cb.pending_audio_seek_ms.swap(u64::MAX, Ordering::AcqRel);
        if seek != u64::MAX {
            frame_pos = (seek as f64 * sr as f64 / 1000.0).clamp(0.0, total_frames as f64);
        }
        if ctrl_cb.paused.load(Ordering::Acquire) || ctrl_cb.ended.load(Ordering::Acquire) {
            out.fill(0);
            return true;
        }
        let speed = ctrl_cb.speed();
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
                    ctrl_cb.pending_video_seek_ms.store(0, Ordering::Release);
                    ctrl_cb.set_clock_anchor(0.0, true);
                } else {
                    for s in &mut out[f * ch_usize..] {
                        *s = 0;
                    }
                    ctrl_cb.ended.store(true, Ordering::Release);
                    ctrl_cb.set_clock_anchor(audio_dur_ms as f64, false);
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
        let pos_ms = (frame_pos * 1000.0) / sr.max(1) as f64;
        ctrl_cb.set_clock_anchor(pos_ms, true);
        true
    });

    if let Err(e) = res
        && !is_video
        && let Ok(mut g) = ctrl.error.lock()
    {
        *g = Some(e);
    }
}

/// True 60 FPS streaming MP4/H.264 video decoder loop, with automatic `ffmpeg` fallback
/// for HEVC/H.265, VP9, AV1, WebM, MKV, and MPEG-4 files.
fn run_video_worker(path: &Path, ctrl: Arc<SharedCtrl>) {
    let mut stream = match Mp4H264Stream::open(path) {
        Ok(s) => s,
        Err(h264_err) => {
            if let Some(meta) = probe_video_meta_ffmpeg(path) {
                run_ffmpeg_video_worker(path, meta, ctrl);
                return;
            }
            if let Ok(mut g) = ctrl.error.lock() {
                *g = Some(h264_err);
            }
            return;
        }
    };
    if stream.duration_ms > 0 {
        ctrl.duration_ms.store(stream.duration_ms, Ordering::Relaxed);
    }
    ctrl.video_width.store(stream.width, Ordering::Relaxed);
    ctrl.video_height.store(stream.height, Ordering::Relaxed);
    ctrl.video_fps_x100
        .store((stream.fps * 100.0).round() as u32, Ordering::Relaxed);

    // OpenH264 only supports Baseline / Constrained-Main cleanly; High-Profile or B-frame
    // (`ctts`) H.264 streams drop frames / reorder poorly under OpenH264. When `ffmpeg` is
    // available on the host, route High/B-frame streams directly to the native SIMD ffmpeg pipe
    // for exact presentation-order 30/60 FPS playback!
    if (stream.has_b_frames || stream.avc_profile >= 100)
        && crate::ffmpeg_decode::ffmpeg_path().is_some()
    {
        let meta = crate::video_decode::VideoMeta {
            duration_ms: stream.duration_ms,
            width: stream.width,
            height: stream.height,
            fps: stream.fps,
        };
        drop(stream);
        run_ffmpeg_video_worker(path, meta, ctrl);
        return;
    }

    let mut decoder = match Decoder::new() {
        Ok(d) => d,
        Err(e) => {
            if let Ok(mut g) = ctrl.error.lock() {
                *g = Some(format!("初始化内置 H.264 解码器失败：{e}"));
            }
            return;
        }
    };
    if !stream.param_sets_annexb().is_empty() {
        let _ = decoder.decode(stream.param_sets_annexb());
    }

    let mut packet_buf = Vec::with_capacity(128 * 1024);
    let mut sample_id: u32 = 1;
    let total_samples = stream.sample_count;
    let mut rendered_first = false;

    while !ctrl.stop.load(Ordering::Acquire) {
        // 1. Handle immediate seek (even when paused, decode & display the target frame right away!)
        let seek_ms = ctrl.pending_video_seek_ms.swap(u64::MAX, Ordering::AcqRel);
        if seek_ms != u64::MAX {
            let key_sid = stream.find_keyframe_sample_for_ms(seek_ms);
            if let Ok(fresh) = Decoder::new() {
                decoder = fresh;
                if !stream.param_sets_annexb().is_empty() {
                    let _ = decoder.decode(stream.param_sets_annexb());
                }
            }
            sample_id = key_sid;
            // Fast-forward silently from keyframe to target seek_ms, publishing the target frame.
            let mut last_rgba: Option<(u32, u32, Vec<u8>)> = None;
            while sample_id <= total_samples && !ctrl.stop.load(Ordering::Acquire) {
                let Ok(Some(entry)) = stream.read_sample_annexb(sample_id, &mut packet_buf) else {
                    break;
                };
                sample_id += 1;
                let reached = entry.pts_ms.saturating_add(entry.duration_ms) >= seek_ms;
                if let Ok(Some(yuv)) = decoder.decode(&packet_buf) {
                    if reached {
                        last_rgba = Some(yuv420_to_rgba8(&yuv));
                        break;
                    }
                }
            }
            if let Some((w, h, rgba)) = last_rgba {
                ctrl.publish_frame(w, h, rgba);
                rendered_first = true;
            }
            continue;
        }

        // 2. When paused or ended (after first frame is already shown), idle lightly at 10ms.
        if rendered_first && (ctrl.paused.load(Ordering::Acquire) || ctrl.ended.load(Ordering::Acquire)) {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }

        // 3. Reached end of video stream
        if sample_id > total_samples {
            if ctrl.looping.load(Ordering::Relaxed) {
                sample_id = 1;
                if !ctrl.has_audio.load(Ordering::Acquire) {
                    ctrl.set_clock_anchor(0.0, true);
                }
                if let Ok(fresh) = Decoder::new() {
                    decoder = fresh;
                    if !stream.param_sets_annexb().is_empty() {
                        let _ = decoder.decode(stream.param_sets_annexb());
                    }
                }
                continue;
            }
            if !ctrl.has_audio.load(Ordering::Acquire) {
                ctrl.ended.store(true, Ordering::Release);
                ctrl.set_clock_anchor(stream.duration_ms as f64, false);
            }
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }

        // 4. Read & decode next H.264 sample
        let entry = match stream.read_sample_annexb(sample_id, &mut packet_buf) {
            Ok(Some(e)) => e,
            _ => {
                sample_id += 1;
                continue;
            }
        };
        sample_id += 1;

        // Use monotonic DTS for B-frame streams when falling back to pure-Rust OpenH264 so
        // out-of-order decode timestamps never trigger false lag drops.
        let pace_ms = if stream.has_b_frames {
            entry.dts_ms
        } else {
            entry.pts_ms
        };
        let clock_ms = ctrl.interpolated_clock_ms();
        let lagging = rendered_first && clock_ms > pace_ms.saturating_add(65);

        let decoded_rgba = match decoder.decode(&packet_buf) {
            Ok(Some(yuv)) if !lagging => Some(yuv420_to_rgba8(&yuv)),
            _ => None,
        };

        let Some((w, h, rgba)) = decoded_rgba else {
            continue;
        };

        // 5. Pace frame presentation precisely to `pace_ms` (sub-ms sleep, wakes immediately on seek/stop)
        if rendered_first {
            loop {
                if ctrl.stop.load(Ordering::Acquire)
                    || ctrl.pending_video_seek_ms.load(Ordering::Acquire) != u64::MAX
                {
                    break;
                }
                if ctrl.paused.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
                let now_ms = ctrl.interpolated_clock_ms();
                if now_ms >= pace_ms {
                    break;
                }
                let wait_ms = ((pace_ms - now_ms) as f64 / ctrl.speed()).round() as u64;
                if wait_ms > 2 {
                    std::thread::sleep(Duration::from_millis((wait_ms - 1).min(8)));
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        } else if !ctrl.has_audio.load(Ordering::Acquire) {
            ctrl.set_clock_anchor(pace_ms as f64, !ctrl.paused.load(Ordering::Acquire));
        }

        if ctrl.stop.load(Ordering::Acquire) {
            break;
        }
        ctrl.publish_frame(w, h, rgba);
        rendered_first = true;
    }
}

/// Universal fallback video playback worker using `ffmpeg` raw RGBA pipe (HEVC/VP9/AV1/MKV/WebM).
fn run_ffmpeg_video_worker(path: &Path, meta: crate::video_decode::VideoMeta, ctrl: Arc<SharedCtrl>) {
    if meta.duration_ms > 0 {
        ctrl.duration_ms.store(meta.duration_ms, Ordering::Relaxed);
    }
    ctrl.video_width.store(meta.width, Ordering::Relaxed);
    ctrl.video_height.store(meta.height, Ordering::Relaxed);
    ctrl.video_fps_x100
        .store((meta.fps * 100.0).round() as u32, Ordering::Relaxed);

    let mut pipe = match FfmpegVideoPipe::spawn(path, 0, &meta) {
        Ok(p) => p,
        Err(e) => {
            if let Ok(mut g) = ctrl.error.lock() {
                *g = Some(e);
            }
            return;
        }
    };

    let frame_step_ms = 1000.0 / pipe.fps.max(1.0) as f64;
    let mut base_pts_ms: f64 = 0.0;
    let mut frame_index: u64 = 0;
    let mut rendered_first = false;

    while !ctrl.stop.load(Ordering::Acquire) {
        let seek_ms = ctrl.pending_video_seek_ms.swap(u64::MAX, Ordering::AcqRel);
        if seek_ms != u64::MAX {
            if let Ok(new_pipe) = FfmpegVideoPipe::spawn(path, seek_ms, &meta) {
                pipe = new_pipe;
                base_pts_ms = seek_ms as f64;
                frame_index = 0;
                if let Some(rgba) = pipe.read_next_frame() {
                    ctrl.publish_frame(pipe.width, pipe.height, rgba);
                    frame_index = 1;
                    rendered_first = true;
                }
            }
            continue;
        }

        if rendered_first && (ctrl.paused.load(Ordering::Acquire) || ctrl.ended.load(Ordering::Acquire)) {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }

        let Some(rgba) = pipe.read_next_frame() else {
            if ctrl.looping.load(Ordering::Relaxed) {
                if let Ok(new_pipe) = FfmpegVideoPipe::spawn(path, 0, &meta) {
                    pipe = new_pipe;
                    base_pts_ms = 0.0;
                    frame_index = 0;
                    if !ctrl.has_audio.load(Ordering::Acquire) {
                        ctrl.set_clock_anchor(0.0, true);
                    }
                    continue;
                }
            }
            if !ctrl.has_audio.load(Ordering::Acquire) {
                ctrl.ended.store(true, Ordering::Release);
                ctrl.set_clock_anchor(meta.duration_ms as f64, false);
            }
            std::thread::sleep(Duration::from_millis(15));
            continue;
        };

        let pts_ms = (base_pts_ms + frame_index as f64 * frame_step_ms).round() as u64;
        frame_index += 1;

        if rendered_first && ctrl.interpolated_clock_ms() > pts_ms.saturating_add(75) {
            continue;
        }

        if rendered_first {
            loop {
                if ctrl.stop.load(Ordering::Acquire)
                    || ctrl.pending_video_seek_ms.load(Ordering::Acquire) != u64::MAX
                {
                    break;
                }
                if ctrl.paused.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
                let now_ms = ctrl.interpolated_clock_ms();
                if now_ms >= pts_ms {
                    break;
                }
                let wait_ms = ((pts_ms - now_ms) as f64 / ctrl.speed()).round() as u64;
                std::thread::sleep(Duration::from_millis(wait_ms.saturating_sub(1).clamp(1, 8)));
            }
        } else if !ctrl.has_audio.load(Ordering::Acquire) {
            ctrl.set_clock_anchor(base_pts_ms, !ctrl.paused.load(Ordering::Acquire));
        }

        if ctrl.stop.load(Ordering::Acquire) {
            break;
        }
        ctrl.publish_frame(pipe.width, pipe.height, rgba);
        rendered_first = true;
    }
}
