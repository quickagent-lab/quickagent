//! Reusable 100% self-contained cross-platform 60 FPS audio & video playback, WAV codec,
//! waveform peaks, MP4/H.264 prober & thumbnailer, and microphone voice recorder for QuickAgent.
//!
//! Zero external dependencies required on the user's machine (NO `ffmpeg` / `ffprobe` CLI!):
//! - Audio decoding: pure-Rust `symphonia` (WAV, MP3, AAC/M4A/MP4, FLAC, OGG Vorbis, ALAC)
//! - Video demux & 60fps decode: pure-Rust `mp4` + statically compiled `openh264` + integer YUV->RGBA
//! - Audio I/O: native `cpal` on Windows/macOS; dynamic `libpulse-simple.so.0` on Linux.

mod audio_decode;
mod audio_io;
mod ffmpeg_decode;
mod player;
mod video_decode;

pub use audio_io::{RecordedVoice, VoiceRecorder};
pub use player::{MediaPlayer, PlayerSnapshot, PlayerState, VideoFrame};

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaMeta {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub sample_rate: u32,
    pub channels: u16,
    pub peaks: Vec<u8>,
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
        _ => {
            return Err(format!(
                "不支持的 WAV 编码 (fmt={audio_format}, bits={bits_per_sample})"
            ));
        }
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

/// Probe audio/video metadata 100% natively in Rust (WAV / MP3 / AAC / FLAC / OGG / MP4 / MOV).
pub fn probe_media_file(path: &Path) -> MediaMeta {
    let mut meta = MediaMeta::default();

    // 1. Fast WAV path (exact duration + 24-bar waveform peaks)
    if let Ok(bytes) = std::fs::read(path)
        && bytes.len() >= 44
        && &bytes[0..4] == b"RIFF"
        && &bytes[8..12] == b"WAVE"
        && let Ok((samples, sr, ch)) = decode_wav_bytes(&bytes)
    {
        let frames = samples.len() as u64 / ch.max(1) as u64;
        meta.duration_ms = frames.saturating_mul(1000) / sr.max(1) as u64;
        meta.sample_rate = sr;
        meta.channels = ch;
        meta.peaks = compute_waveform_peaks(&samples, 24);
        return meta;
    }

    // 2. Pure-Rust MP4/MOV video track probe (width, height, fps, duration),
    //    with optional ffmpeg fallback for H.265/HEVC/VP9/AV1/WebM/MKV.
    if let Some(vm) = video_decode::probe_mp4_video_meta(path)
        .or_else(|| ffmpeg_decode::probe_video_meta_ffmpeg(path))
    {
        meta.duration_ms = vm.duration_ms;
        meta.width = vm.width;
        meta.height = vm.height;
        meta.fps = vm.fps;
    }

    // 3. Pure-Rust Symphonia audio metadata + peaks for audio files
    if let Some((dur_ms, sr, ch)) = audio_decode::probe_audio_meta(path) {
        if meta.duration_ms == 0 {
            meta.duration_ms = dur_ms;
        }
        meta.sample_rate = sr;
        meta.channels = ch;
    }

    // For pure audio files (no video track), compute real 24-bar waveform peaks natively.
    if meta.width == 0
        && let Ok(Some((samples, sr, ch))) = audio_decode::decode_audio_symphonia(path)
    {
        let frames = samples.len() as u64 / ch.max(1) as u64;
        if meta.duration_ms == 0 && sr > 0 {
            meta.duration_ms = frames.saturating_mul(1000) / sr as u64;
        }
        meta.sample_rate = sr;
        meta.channels = ch;
        meta.peaks = compute_waveform_peaks(&samples, 24);
    }

    if meta.peaks.is_empty() {
        meta.peaks = vec![
            18, 34, 52, 42, 70, 86, 62, 44, 78, 92, 68, 48, 60, 84, 56, 38, 66, 74, 50, 32, 44, 58,
            36, 22,
        ];
    }
    meta
}

/// Extract a first-frame JPEG thumbnail (pure-Rust H.264 first, with ffmpeg fallback for HEVC/VP9/WebM/MKV).
pub fn extract_video_thumbnail(video_path: &Path, out_dir: &Path) -> Option<PathBuf> {
    let (w, h, rgba) = video_decode::decode_first_mp4_frame_rgba(video_path)
        .or_else(|| ffmpeg_decode::decode_first_frame_ffmpeg(video_path))?;
    let img = image::RgbaImage::from_raw(w, h, rgba)?;
    let dyn_img = image::DynamicImage::ImageRgba8(img);
    let thumb = if w > 480 {
        let nh = ((h as f32 * 480.0) / w as f32).round().max(1.0) as u32;
        dyn_img.resize_exact(480, nh, image::imageops::FilterType::Triangle)
    } else {
        dyn_img
    };
    let _ = std::fs::create_dir_all(out_dir);
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let thumb_path = out_dir.join(format!("{stem}_thumb.jpg"));
    thumb
        .to_rgb8()
        .save_with_format(&thumb_path, image::ImageFormat::Jpeg)
        .ok()?;
    Some(thumb_path)
}

/// Decode WAV / MP3 / AAC / FLAC / OGG / MP4 audio natively in Rust (zero ffmpeg).
pub fn decode_audio_to_pcm16(path: &Path) -> Result<(Vec<i16>, u32, u16), String> {
    if let Ok(bytes) = std::fs::read(path)
        && bytes.len() >= 44
        && &bytes[0..4] == b"RIFF"
        && &bytes[8..12] == b"WAVE"
    {
        return decode_wav_bytes(&bytes);
    }
    audio_decode::decode_audio_symphonia(path)?
        .ok_or_else(|| "文件中未检测到可解码的音频轨道".to_owned())
}

pub fn format_duration_mmss(ms: u64) -> String {
    let total_secs = (ms + 500) / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip_and_waveform_peaks() {
        let sr = 16_000u32;
        let samples: Vec<i16> = (0..sr as usize)
            .map(|i| {
                let t = i as f32 / sr as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 16_000.0) as i16
            })
            .collect();
        let wav = encode_wav_pcm16(&samples, sr, 1);
        let (decoded, d_sr, d_ch) = decode_wav_bytes(&wav).expect("decode wav");
        assert_eq!(d_sr, sr);
        assert_eq!(d_ch, 1);
        assert_eq!(decoded.len(), samples.len());
        assert_eq!(decoded[100], samples[100]);

        let peaks = compute_waveform_peaks(&decoded, 24);
        assert_eq!(peaks.len(), 24);
        assert!(peaks.iter().all(|&p| (8..=100).contains(&p)));
    }

    #[test]
    fn mp4_mvhd_duration_parser_reads_v0_box() {
        let mut mvhd = vec![0u8; 28];
        mvhd[0..4].copy_from_slice(&28u32.to_be_bytes());
        mvhd[4..8].copy_from_slice(b"mvhd");
        mvhd[20..24].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[24..28].copy_from_slice(&65_000u32.to_be_bytes());

        let mut moov = Vec::new();
        let moov_len = (8 + mvhd.len()) as u32;
        moov.extend_from_slice(&moov_len.to_be_bytes());
        moov.extend_from_slice(b"moov");
        moov.extend_from_slice(&mvhd);

        assert_eq!(parse_mp4_duration_ms(&moov), Some(65_000));
    }

    #[test]
    fn openh264_and_yuv420_to_rgba8_decode_synthetic_frame() {
        use openh264::decoder::Decoder;
        use openh264::encoder::Encoder;
        use openh264::formats::YUVBuffer;

        let (w, h) = (128usize, 96usize);
        let mut rgb = vec![0u8; w * h * 3];
        for px in rgb.chunks_exact_mut(3) {
            px[0] = 36;
            px[1] = 178;
            px[2] = 122;
        }
        let yuv_in = YUVBuffer::from_rgb_source(openh264::formats::RgbSliceU8::new(&rgb, (w, h)));
        let mut encoder = Encoder::new().expect("init openh264 encoder");
        let bitstream = encoder.encode(&yuv_in).expect("encode synthetic h264 frame");
        let annexb = bitstream.to_vec();
        assert!(!annexb.is_empty());

        let mut decoder = Decoder::new().expect("init openh264 decoder");
        let decoded = decoder
            .decode(&annexb)
            .expect("decode annexb")
            .expect("decoded yuv frame");
        let (dw, dh, rgba) = video_decode::yuv420_to_rgba8(&decoded);
        assert_eq!((dw, dh), (w as u32, h as u32));
        assert_eq!(rgba.len(), w * h * 4);
        // Verify green-dominant pixel reconstructed cleanly through H.264 + YUV420->RGBA8
        let mid = ((h / 2) * w + (w / 2)) * 4;
        assert!(rgba[mid + 1] > rgba[mid] + 60, "expected green-dominant pixel, got {:?}", &rgba[mid..mid+4]);
        assert_eq!(rgba[mid + 3], 255);
    }

    #[test]
    fn avcc_to_annexb_converts_multiple_nals() {
        let mut src = Vec::new();
        src.extend_from_slice(&3u32.to_be_bytes());
        src.extend_from_slice(&[0x65, 0x11, 0x22]);
        src.extend_from_slice(&2u32.to_be_bytes());
        src.extend_from_slice(&[0x41, 0x33]);
        let mut dst = Vec::new();
        video_decode::avcc_to_annexb(&src, 4, &mut dst);
        assert_eq!(dst, vec![0, 0, 0, 1, 0x65, 0x11, 0x22, 0, 0, 0, 1, 0x41, 0x33]);
    }

    #[test]
    fn format_duration_rounds_cleanly() {
        assert_eq!(format_duration_mmss(0), "00:00");
        assert_eq!(format_duration_mmss(65_400), "01:05");
        assert_eq!(format_duration_mmss(65_600), "01:06");
    }

    #[test]
    fn scaled_display_dims_stays_below_2mib_sync_limit() {
        for (sw, sh) in [(1024, 1048), (1920, 1080), (2560, 1440), (3840, 2160), (960, 720)] {
            let (dw, dh) = ffmpeg_decode::scaled_display_dims(sw, sh);
            assert_eq!(dw % 2, 0);
            assert_eq!(dh % 2, 0);
            let bytes = (dw as usize) * (dh as usize) * 4;
            assert!(
                bytes < 1_800_000,
                "{sw}x{sh} -> {dw}x{dh} ({bytes} bytes) exceeded iced_wgpu sync texture budget"
            );
        }
    }

    #[test]
    fn real_video_playback_delivers_steady_frames_when_env_set() {
        let Ok(path) = std::env::var("QA_TEST_VIDEO") else {
            return;
        };
        let player = MediaPlayer::open(std::path::PathBuf::from(path), true);
        let start = std::time::Instant::now();
        let mut last_seq = 0u64;
        let mut received = 0u64;
        let mut dims = (0u32, 0u32, 0usize);
        while start.elapsed() < std::time::Duration::from_millis(1200) {
            if let Some(frame) = player.latest_frame_if_newer(last_seq) {
                last_seq = frame.seq;
                received += 1;
                dims = (frame.width, frame.height, frame.rgba.len());
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        let snap = player.snapshot();
        eprintln!(
            "VIDEO BENCH: received={received} frames in 1.2s, frame_seq={}, dims={}x{} ({} bytes), fps={:.1}, pos={}ms",
            snap.frame_seq, dims.0, dims.1, dims.2, snap.fps, snap.position_ms
        );
        assert!(received >= 25, "expected steady ~30fps delivery, got only {received} frames");
        assert!(dims.2 < 1_800_000, "frame exceeded 1.8MB sync upload budget: {}", dims.2);
    }
}
