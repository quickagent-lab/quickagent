//! Optional cross-platform `ffmpeg` / `ffprobe` fallback for non-H.264 video containers & codecs
//! (H.265/HEVC, VP9, AV1, WebM, MKV, MPEG-4, AC-3/Opus audio).
//!
//! Primary path remains 100% pure-Rust `mp4 + openh264 + symphonia`; this fallback only activates
//! when the pure-Rust demuxer/decoder cannot open a file and `ffmpeg` exists on the host machine.

use crate::video_decode::VideoMeta;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::OnceLock;

const MAX_FFMPEG_W: u32 = 864;
const MAX_FFMPEG_H: u32 = 656;
/// Strict pixel budget (< 2 MiB RGBA = 524,288 px) so iced_wgpu ALWAYS uploads
/// video frames synchronously on the same GPU frame without async worker stutter.
const MAX_FFMPEG_PIXELS: f64 = 420_000.0;

fn configure_bg_cmd(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

fn find_binary(name: &str) -> Option<PathBuf> {
    let mut probe = Command::new(name);
    probe.arg("-version").stdout(Stdio::null()).stderr(Stdio::null());
    configure_bg_cmd(&mut probe);
    if probe.status().is_ok_and(|s| s.success()) {
        return Some(PathBuf::from(name));
    }
    None
}

pub fn ffmpeg_path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| find_binary(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }))
        .as_ref()
}

pub fn ffprobe_path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| find_binary(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" }))
        .as_ref()
}

fn parse_fps(raw: &str) -> f32 {
    let s = raw.trim();
    if let Some((num, den)) = s.split_once('/') {
        let n = num.trim().parse::<f32>().unwrap_or(0.0);
        let d = den.trim().parse::<f32>().unwrap_or(1.0);
        if d > 0.0 && n > 0.0 {
            return (n / d).clamp(1.0, 120.0);
        }
    }
    s.parse::<f32>().unwrap_or(30.0).clamp(1.0, 120.0)
}

/// Probe video metadata via `ffprobe` when pure-Rust MP4/H.264 probing fails.
pub fn probe_video_meta_ffmpeg(path: &Path) -> Option<VideoMeta> {
    let ffprobe = ffprobe_path()?;
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,r_frame_rate,duration:format=duration",
        "-of",
        "default=noprint_wrappers=1",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    configure_bg_cmd(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps = 30.0f32;
    let mut duration_ms = 0u64;
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "width" => width = v.trim().parse().unwrap_or(width),
            "height" => height = v.trim().parse().unwrap_or(height),
            "r_frame_rate" => fps = parse_fps(v),
            "duration" => {
                if let Ok(sec) = v.trim().parse::<f64>()
                    && sec.is_finite()
                    && sec > 0.0
                {
                    let ms = (sec * 1000.0).round() as u64;
                    if ms > duration_ms {
                        duration_ms = ms;
                    }
                }
            }
            _ => {}
        }
    }
    if width == 0 || height == 0 {
        return None;
    }
    Some(VideoMeta {
        duration_ms,
        width,
        height,
        fps,
    })
}

/// Compute smooth scaled display dimensions (even width & height, strictly < 2 MiB RGBA).
pub fn scaled_display_dims(src_w: u32, src_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (640, 360);
    }
    let scale_w = MAX_FFMPEG_W as f64 / src_w as f64;
    let scale_h = MAX_FFMPEG_H as f64 / src_h as f64;
    let area = (src_w as f64) * (src_h as f64);
    let scale_area = if area > MAX_FFMPEG_PIXELS {
        (MAX_FFMPEG_PIXELS / area).sqrt()
    } else {
        1.0
    };
    let scale = scale_w.min(scale_h).min(scale_area).min(1.0);
    let w = (((src_w as f64 * scale).floor() as u32) & !1).max(2);
    let h = (((src_h as f64 * scale).floor() as u32) & !1).max(2);
    (w, h)
}

/// Extract a single RGBA frame via `ffmpeg` for non-H.264 thumbnail generation.
pub fn decode_first_frame_ffmpeg(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let ffmpeg = ffmpeg_path()?;
    let meta = probe_video_meta_ffmpeg(path)?;
    let (w, h) = scaled_display_dims(meta.width, meta.height);
    let expected = (w as usize) * (h as usize) * 4;

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={w}:{h}"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    configure_bg_cmd(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() || out.stdout.len() < expected {
        return None;
    }
    let mut buf = out.stdout;
    buf.truncate(expected);
    Some((w, h, buf))
}

/// Decode audio track to 48kHz stereo PCM16 via `ffmpeg` fallback (for Opus/AC-3/WebM/MKV).
pub fn decode_audio_ffmpeg(path: &Path) -> Result<Option<(Vec<i16>, u32, u16)>, String> {
    let Some(ffmpeg) = ffmpeg_path() else {
        return Ok(None);
    };
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-vn",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    configure_bg_cmd(&mut cmd);
    let out = cmd.output().map_err(|e| format!("启动 ffmpeg 音频解码失败：{e}"))?;
    if !out.status.success() || out.stdout.len() < 4 {
        return Ok(None);
    }
    let samples: Vec<i16> = out
        .stdout
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    if samples.is_empty() {
        return Ok(None);
    }
    Ok(Some((samples, 48_000, 2)))
}

/// Streaming RGBA frame pipe backed by `ffmpeg` for universal & High-Profile/B-frame video playback.
pub struct FfmpegVideoPipe {
    child: Child,
    reader: BufReader<ChildStdout>,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    frame_bytes: usize,
}

impl FfmpegVideoPipe {
    pub fn spawn(path: &Path, start_ms: u64, meta: &VideoMeta) -> Result<Self, String> {
        let ffmpeg = ffmpeg_path().ok_or_else(|| {
            "未在文件中找到 H.264 视频轨，且本机未安装 ffmpeg（可点击「系统打开」播放）"
                .to_owned()
        })?;
        let (w, h) = scaled_display_dims(meta.width, meta.height);
        let fps = meta.fps.clamp(1.0, 120.0);
        let start_sec = format!("{:.3}", start_ms as f64 / 1000.0);
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-v", "error", "-ss", &start_sec, "-i"])
            .arg(path)
            .args([
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &format!("scale={w}:{h}:flags=fast_bilinear"),
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        configure_bg_cmd(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动 ffmpeg 解码视频：{e}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法连接 ffmpeg 视频输出流".to_owned())?;
        let frame_bytes = (w as usize) * (h as usize) * 4;
        let reader = BufReader::with_capacity((frame_bytes * 2).min(4 * 1024 * 1024), stdout);
        Ok(Self {
            child,
            reader,
            width: w,
            height: h,
            fps,
            frame_bytes,
        })
    }

    pub fn read_next_frame(&mut self) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; self.frame_bytes];
        self.reader.read_exact(&mut buf).ok()?;
        Some(buf)
    }
}

impl Drop for FfmpegVideoPipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
