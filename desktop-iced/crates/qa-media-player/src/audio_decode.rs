//! 100% pure-Rust audio decoder & prober powered by `symphonia`
//! (supports WAV, MP3, AAC/M4A/MP4 audio track, FLAC, OGG Vorbis, ALAC — zero external ffmpeg).

use std::fs::File;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Fast pure-Rust audio metadata probe `(duration_ms, sample_rate, channels)`.
pub fn probe_audio_meta(path: &Path) -> Option<(u64, u32, u16)> {
    let file = File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(&ext.to_ascii_lowercase());
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;
    let track = probed
        .format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())?;
    let sr = track.codec_params.sample_rate.unwrap_or(0);
    let ch = track
        .codec_params
        .channels
        .map(|c| c.count() as u16)
        .unwrap_or(2);
    let dur_ms = match (track.codec_params.n_frames, sr) {
        (Some(frames), sr) if sr > 0 => frames.saturating_mul(1000) / sr as u64,
        _ => 0,
    };
    Some((dur_ms, sr, ch))
}

/// Decode any supported audio file or MP4 audio track into interleaved PCM16 `(samples, sample_rate, channels)`.
/// Returns `Ok(None)` when the container (e.g. a silent MP4 screen recording) has no audio track.
pub fn decode_audio_symphonia(path: &Path) -> Result<Option<(Vec<i16>, u32, u16)>, String> {
    let file = File::open(path).map_err(|e| format!("无法打开媒体文件：{e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(&ext.to_ascii_lowercase());
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("不支持的音频容器格式：{e}"))?;

    let mut format = probed.format;
    let Some(track) = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
    else {
        return Ok(None);
    };
    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let mut channels = track
        .codec_params
        .channels
        .map(|c| c.count() as u16)
        .unwrap_or(2);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("不支持的音频编码格式：{e}"))?;

    let mut out: Vec<i16> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<i16>> = None;
    // Cap decoded PCM memory to ~30 min stereo 48 kHz (~172M samples) for safety.
    const MAX_SAMPLES: usize = 172_800_000;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                sample_rate = spec.rate;
                channels = spec.channels.count().max(1) as u16;
                let cap = decoded.capacity() as u64;
                let buf = match sample_buf.as_mut() {
                    Some(b) if b.capacity() >= cap as usize => b,
                    _ => {
                        sample_buf = Some(SampleBuffer::<i16>::new(cap, spec));
                        sample_buf.as_mut().unwrap()
                    }
                };
                buf.copy_interleaved_ref(decoded);
                let slice = buf.samples();
                if out.len().saturating_add(slice.len()) > MAX_SAMPLES {
                    let rem = MAX_SAMPLES.saturating_sub(out.len());
                    out.extend_from_slice(&slice[..rem]);
                    break;
                }
                out.extend_from_slice(slice);
            }
            Err(SymphError::DecodeError(_)) => continue,
            Err(SymphError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        }
    }

    if out.is_empty() {
        return Ok(None);
    }
    Ok(Some((out, sample_rate, channels.max(1))))
}
