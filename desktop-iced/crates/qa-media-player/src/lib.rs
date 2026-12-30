//! Reusable cross-platform audio/video playback, WAV codec, waveform peaks, MP4 prober,
//! and microphone voice recorder for QuickAgent (`desktop-iced` Hub, file previews, AI attachments).
//!
//! Cross-platform guarantees:
//! - Windows & macOS: native `cpal` audio I/O; any optional `ffmpeg`/`ffprobe` helper sets
//!   `CREATE_NO_WINDOW (0x08000000)` on Windows so no console window ever flashes.
//! - Linux: dynamic `libpulse-simple.so.0` via `libloading` (zero build-time ALSA dependency).

mod audio_io;
mod player;

pub use audio_io::{RecordedVoice, VoiceRecorder};
pub use player::{MediaPlayer, PlayerSnapshot, PlayerState};

use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaMeta {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    pub channels: u16,
    pub peaks: Vec<u8>,
}

/// Configure a background `Command` so Windows never flashes a console window.
pub(crate) fn bg_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Compute `bars` (typically 24) normalized peak values (`0..=100`) from mono/interleaved PCM16 samples.
pub fn compute_waveform_peaks(samples: &[i16], bars: usize) -> Vec<u8> {
    let bars = bars.max(1);
    if samples.is_empty() {
        return vec![12; bars];
    }
    let chunk = (samples.len() / bars).max(1);
    let mut raw: Vec<f32> = Vec::with_capacity(bars);
    let mut global_max: f32 = 1.0;
    for i in 0..bars {
        let start = (i * chunk).min(samples.len());
        let end = if i + 1 == bars {
            samples.len()
        } else {
            (start + chunk).min(samples.len())
        };
        if start >= end {
            raw.push(0.0);
            continue;
        }
        let mut sum_sq: f64 = 0.0;
        let mut peak: f32 = 0.0;
        for &s in &samples[start..end] {
            let v = (s as f32).abs();
            if v > peak {
                peak = v;
            }
            sum_sq += (v as f64) * (v as f64);
        }
        let rms = (sum_sq / (end - start) as f64).sqrt() as f32;
        let level = (rms * 0.65 + peak * 0.35).max(0.0);
        if level > global_max {
            global_max = level;
        }
        raw.push(level);
    }
    let norm = global_max.max(800.0);
    raw.into_iter()
        .map(|v| ((v / norm) * 100.0).round().clamp(8.0, 100.0) as u8)
        .collect()
}

/// Encode mono/stereo PCM16LE samples into a standard RIFF WAV byte buffer.
pub fn encode_wav_pcm16(samples: &[i16], sample_rate: u32, channels: u16) -> Vec<u8> {
    let channels = channels.max(1);
    let byte_rate = sample_rate * channels as u32 * 2;
    let block_align = channels * 2;
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Pure-Rust RIFF WAV decoder (PCM8 / PCM16LE / IEEE_FLOAT32) returning `(samples_i16, sample_rate, channels)`.
pub fn decode_wav_bytes(bytes: &[u8]) -> Result<(Vec<i16>, u32, u16), String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("不是有效的 WAV 音频文件".into());
    }
    let mut pos = 12usize;
    let mut audio_format: u16 = 0;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        let end = pos.saturating_add(size).min(bytes.len());
        if id == b"fmt " && end - pos >= 16 {
            audio_format = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            channels = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
            sample_rate = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            bits_per_sample = u16::from_le_bytes([bytes[pos + 14], bytes[pos + 15]]);
        } else if id == b"data" {
            data_slice = Some(&bytes[pos..end]);
        }
        pos = end + (size & 1);
    }

    let raw = data_slice.ok_or("WAV 缺少 data 块")?;
    if channels == 0 || sample_rate == 0 {
        return Err("WAV 格式参数无效".into());
    }
    let samples: Vec<i16> = match (audio_format, bits_per_sample) {
        (1, 16) => raw
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect(),
        (1, 8) => raw.iter().map(|&b| ((b as i16) - 128) * 256).collect(),
        (3, 32) => raw
            .chunks_exact(4)
            .map(|c| {
                let f = f32::from_le_bytes([c[0], c[1], c[2], c[3]]).clamp(-1.0, 1.0);
                (f * 32767.0) as i16
            })
            .collect(),
        _ => return Err(format!("不支持的 WAV 编码 (fmt={audio_format}, bits={bits_per_sample})")),
    };
    Ok((samples, sample_rate, channels))
}

/// Pure-Rust MP4/MOV `moov -> mvhd` duration parser (in milliseconds).
pub fn parse_mp4_duration_ms(bytes: &[u8]) -> Option<u64> {
    fn walk(slice: &[u8], depth: usize) -> Option<u64> {
        if depth > 4 {
            return None;
        }
        let mut pos = 0usize;
        while pos + 8 <= slice.len() {
            let size32 = u32::from_be_bytes(slice[pos..pos + 4].try_into().ok()?) as usize;
            let kind = &slice[pos + 4..pos + 8];
            let (header_len, box_size) = if size32 == 1 && pos + 16 <= slice.len() {
                let s64 = u64::from_be_bytes(slice[pos + 8..pos + 16].try_into().ok()?) as usize;
                (16, s64)
            } else if size32 == 0 {
                (8, slice.len() - pos)
            } else {
                (8, size32)
            };
            if box_size < header_len || pos + box_size > slice.len() {
                break;
            }
            let body = &slice[pos + header_len..pos + box_size];
            if kind == b"moov" {
                if let Some(ms) = walk(body, depth + 1) {
                    return Some(ms);
                }
            } else if kind == b"mvhd" && body.len() >= 20 {
                let version = body[0];
                if version == 0 && body.len() >= 20 {
                    let timescale = u32::from_be_bytes(body[12..16].try_into().ok()?) as u64;
                    let duration = u32::from_be_bytes(body[16..20].try_into().ok()?) as u64;
                    if timescale > 0 {
                        return Some(duration.saturating_mul(1000) / timescale);
                    }
                } else if version == 1 && body.len() >= 32 {
                    let timescale = u32::from_be_bytes(body[20..24].try_into().ok()?) as u64;
                    let duration = u64::from_be_bytes(body[24..32].try_into().ok()?);
                    if timescale > 0 {
                        return Some(duration.saturating_mul(1000) / timescale);
                    }
                }
            }
            pos += box_size;
        }
        None
    }
    walk(bytes, 0)
}

/// Probe audio/video metadata (pure Rust WAV/MP4 first, with optional `ffprobe` enrichment).
pub fn probe_media_file(path: &Path) -> MediaMeta {
    let mut meta = MediaMeta::default();

    // 1. Pure-Rust WAV fast path (exact duration + 24-bar waveform peaks)
    if let Ok(bytes) = std::fs::read(path) {
        if bytes.len() >= 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
            && let Ok((samples, sr, ch)) = decode_wav_bytes(&bytes)
        {
            let frames = samples.len() as u64 / ch.max(1) as u64;
            meta.duration_ms = frames.saturating_mul(1000) / sr.max(1) as u64;
            meta.sample_rate = sr;
            meta.channels = ch;
            meta.peaks = compute_waveform_peaks(&samples, 24);
            return meta;
        }
        if let Some(ms) = parse_mp4_duration_ms(&bytes) {
            meta.duration_ms = ms;
        }
    }

    // 2. Optional `ffprobe` enrichment for MP3/M4A/OGG/MP4/MOV/WebM/MKV (zero console flash on Windows)
    if let Ok(out) = bg_command("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=width,height,sample_rate,channels",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
        && out.status.success()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "duration" => {
                    if let Ok(sec) = v.parse::<f64>()
                        && sec.is_finite()
                        && sec > 0.0
                    {
                        meta.duration_ms = (sec * 1000.0).round() as u64;
                    }
                }
                "width" if meta.width == 0 => {
                    meta.width = v.parse().unwrap_or(0);
                }
                "height" if meta.height == 0 => {
                    meta.height = v.parse().unwrap_or(0);
                }
                "sample_rate" if meta.sample_rate == 0 => {
                    meta.sample_rate = v.parse().unwrap_or(0);
                }
                "channels" if meta.channels == 0 => {
                    meta.channels = v.parse().unwrap_or(0);
                }
                _ => {}
            }
        }
    }

    if meta.peaks.is_empty() {
        meta.peaks = vec![
            22, 48, 72, 35, 64, 88, 52, 40, 76, 92, 60, 30, 58, 84, 46, 68, 90, 54, 38, 74, 62,
            44, 56, 28,
        ];
    }
    meta
}

/// Extract a JPEG cover thumbnail for a video file into `dest_dir` via optional `ffmpeg` (`CREATE_NO_WINDOW`).
pub fn extract_video_thumbnail(video_path: &Path, dest_dir: &Path) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(dest_dir);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let out_jpg = dest_dir.join(format!("vthumb-{ts}.jpg"));
    let status = bg_command("ffmpeg")
        .args(["-y", "-ss", "0.2", "-i"])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale='min(480,iw)':-2",
            "-q:v",
            "5",
        ])
        .arg(&out_jpg)
        .output()
        .ok()?
        .status;
    if status.success() && out_jpg.is_file() {
        Some(out_jpg)
    } else {
        let _ = std::fs::remove_file(&out_jpg);
        None
    }
}

/// Decode any audio file (or audio track of a video) into mono/stereo PCM16LE `(samples, sample_rate, channels)`.
/// Uses pure-Rust WAV decoder natively; falls back to optional `ffmpeg` pipe (`CREATE_NO_WINDOW`) for MP3/M4A/OGG/MP4.
pub fn decode_audio_to_pcm16(path: &Path) -> Result<(Vec<i16>, u32, u16), String> {
    if let Ok(bytes) = std::fs::read(path)
        && bytes.len() >= 44
        && &bytes[0..4] == b"RIFF"
        && &bytes[8..12] == b"WAVE"
    {
        return decode_wav_bytes(&bytes);
    }

    let out = bg_command("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            "24000",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
        .map_err(|_| "该音视频格式需要系统安装 ffmpeg，或点击「系统打开」使用本机播放器播放".to_owned())?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("无法解码该音频轨道，请点击「系统打开」使用系统播放器".into());
    }
    let samples: Vec<i16> = out
        .stdout
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    Ok((samples, 24000, 1))
}

/// Format milliseconds into `MM:SS` (e.g. `01:24`).
pub fn format_duration_mmss(ms: u64) -> String {
    let secs = (ms + 500) / 1000;
    let m = secs / 60;
    let s = secs % 60;
    format!("{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip_and_waveform_peaks() {
        let mut samples = Vec::with_capacity(16000);
        for i in 0..16000 {
            let t = i as f32 / 16000.0;
            let amp = if i < 8000 { 6000.0 } else { 24000.0 };
            samples.push(((t * 440.0 * std::f32::consts::TAU).sin() * amp) as i16);
        }
        let wav = encode_wav_pcm16(&samples, 16000, 1);
        let (decoded, sr, ch) = decode_wav_bytes(&wav).unwrap();
        assert_eq!(sr, 16000);
        assert_eq!(ch, 1);
        assert_eq!(decoded, samples);

        let peaks = compute_waveform_peaks(&decoded, 24);
        assert_eq!(peaks.len(), 24);
        assert!(peaks[18] > peaks[4], "second half louder than first half");
    }

    #[test]
    fn parse_mp4_mvhd_duration_pure_rust() {
        // Minimal synthetic moov -> mvhd (version 0, timescale=1000, duration=84000 => 84s)
        let mut mvhd = Vec::new();
        mvhd.extend_from_slice(&36u32.to_be_bytes());
        mvhd.extend_from_slice(b"mvhd");
        mvhd.extend_from_slice(&[0u8; 12]); // version=0, flags, ctime, mtime
        mvhd.extend_from_slice(&1000u32.to_be_bytes()); // timescale
        mvhd.extend_from_slice(&84_000u32.to_be_bytes()); // duration
        mvhd.extend_from_slice(&[0u8; 8]);

        let mut moov = Vec::new();
        moov.extend_from_slice(&((8 + mvhd.len()) as u32).to_be_bytes());
        moov.extend_from_slice(b"moov");
        moov.extend_from_slice(&mvhd);

        assert_eq!(parse_mp4_duration_ms(&moov), Some(84_000));
        assert_eq!(format_duration_mmss(84_000), "01:24");
    }
}
