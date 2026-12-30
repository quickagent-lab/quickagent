//! Cross-platform audio output & 16 kHz mono microphone voice recorder.
//! - Windows & macOS: `cpal` native audio devices.
//! - Linux: dynamic `libpulse-simple.so.0` via `libloading` (zero build-time ALSA dependency).

use crate::{compute_waveform_peaks, encode_wav_pcm16};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
};
use std::time::Instant;

pub const VOICE_SAMPLE_RATE: u32 = 16_000;
pub const MAX_VOICE_DURATION_MS: u64 = 60_000;

#[derive(Debug, Clone)]
pub struct RecordedVoice {
    pub wav_bytes: Vec<u8>,
    pub duration_ms: u64,
    pub peaks: Vec<u8>,
}

/// Active microphone recording session with live amplitude meter & elapsed ms.
pub struct VoiceRecorder {
    stopped: Arc<AtomicBool>,
    live_level: Arc<AtomicU8>,
    started: Instant,
    elapsed_ms: Arc<AtomicU64>,
    samples: Arc<Mutex<Vec<i16>>>,
    error: Arc<Mutex<Option<String>>>,
}

impl Drop for VoiceRecorder {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

impl VoiceRecorder {
    pub fn start() -> Result<Self, String> {
        let stopped = Arc::new(AtomicBool::new(false));
        let live_level = Arc::new(AtomicU8::new(0));
        let elapsed_ms = Arc::new(AtomicU64::new(0));
        let samples = Arc::new(Mutex::new(Vec::<i16>::with_capacity(
            VOICE_SAMPLE_RATE as usize * 15,
        )));
        let error = Arc::new(Mutex::new(None));

        spawn_mic_capture(
            stopped.clone(),
            live_level.clone(),
            elapsed_ms.clone(),
            samples.clone(),
            error.clone(),
        )?;

        Ok(Self {
            stopped,
            live_level,
            started: Instant::now(),
            elapsed_ms,
            samples,
            error,
        })
    }

    pub fn live_level(&self) -> u8 {
        self.live_level.load(Ordering::Relaxed)
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.started
            .elapsed()
            .as_millis()
            .min(MAX_VOICE_DURATION_MS as u128) as u64
    }

    pub fn last_error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }

    pub fn reached_limit(&self) -> bool {
        self.elapsed_ms() >= MAX_VOICE_DURATION_MS
    }

    /// Stop recording and encode 16 kHz mono WAV + 24-bar amplitude peaks.
    pub fn finish(self) -> Result<RecordedVoice, String> {
        self.stopped.store(true, Ordering::Release);
        std::thread::sleep(std::time::Duration::from_millis(35));
        if let Some(err) = self.last_error() {
            return Err(err);
        }
        let pcm = self
            .samples
            .lock()
            .map_err(|_| "录音缓冲读取失败".to_owned())?
            .clone();
        let duration_ms = ((pcm.len() as u64).saturating_mul(1000) / VOICE_SAMPLE_RATE as u64)
            .max(self.elapsed_ms.load(Ordering::Relaxed));
        if pcm.len() < (VOICE_SAMPLE_RATE as usize / 2) {
            return Err("说话时间太短（至少 1 秒）".into());
        }
        let peaks = compute_waveform_peaks(&pcm, 24);
        let wav_bytes = encode_wav_pcm16(&pcm, VOICE_SAMPLE_RATE, 1);
        Ok(RecordedVoice {
            wav_bytes,
            duration_ms: duration_ms.clamp(1000, MAX_VOICE_DURATION_MS),
            peaks,
        })
    }
}

/// Start a PCM16 audio output worker that pulls chunks from `fill_chunk(&mut [i16]) -> bool`
/// (returning `false` stops playback cleanly).
pub(crate) fn run_audio_output_loop(
    sample_rate: u32,
    channels: u16,
    stop: Arc<AtomicBool>,
    fill_chunk: impl FnMut(&mut [i16]) -> bool + Send + 'static,
) -> Result<(), String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        run_cpal_output(sample_rate, channels, stop, fill_chunk)
    }
    #[cfg(target_os = "linux")]
    {
        run_pulse_output(sample_rate, channels, stop, fill_chunk)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = (sample_rate, channels, stop, &mut fill_chunk);
        Err("当前平台暂不支持音频输出".into())
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn spawn_mic_capture(
    stopped: Arc<AtomicBool>,
    live_level: Arc<AtomicU8>,
    elapsed_ms: Arc<AtomicU64>,
    samples: Arc<Mutex<Vec<i16>>>,
    error: Arc<Mutex<Option<String>>>,
) -> Result<(), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| "未检测到可用麦克风设备".to_owned())?;
    let supported = device
        .default_input_config()
        .map_err(|_| "无法读取麦克风配置，请检查系统麦克风权限".to_owned())?;
    let src_rate = supported.sample_rate() as f64;
    let src_ch = supported.channels().max(1) as usize;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    std::thread::Builder::new()
        .name("qa-voice-rec".into())
        .spawn(move || {
            let max_samples = (VOICE_SAMPLE_RATE as usize) * 60;
            let err_cb_store = error.clone();
            let err_fn = move |e| {
                if let Ok(mut g) = err_cb_store.lock() {
                    *g = Some(format!("麦克风读取中断：{e}"));
                }
            };

            let mut frac: f64 = 0.0;
            let step = src_rate / VOICE_SAMPLE_RATE as f64;

            let push_mono = move |mono: &[f32],
                                  stopped: &AtomicBool,
                                  live_level: &AtomicU8,
                                  elapsed_ms: &AtomicU64,
                                  samples: &Mutex<Vec<i16>>,
                                  frac: &mut f64| {
                if stopped.load(Ordering::Acquire) || mono.is_empty() {
                    return;
                }
                let mut peak = 0.0_f32;
                let mut out = Vec::new();
                let mut idx = *frac;
                while (idx as usize) < mono.len() {
                    let s = mono[idx as usize].clamp(-1.0, 1.0);
                    peak = peak.max(s.abs());
                    out.push((s * 32767.0) as i16);
                    idx += step;
                }
                *frac = idx - mono.len() as f64;
                live_level.store((peak * 100.0).clamp(0.0, 100.0) as u8, Ordering::Relaxed);
                if let Ok(mut buf) = samples.lock() {
                    let remain = max_samples.saturating_sub(buf.len());
                    if remain > 0 {
                        let take = out.len().min(remain);
                        buf.extend_from_slice(&out[..take]);
                        let ms = (buf.len() as u64).saturating_mul(1000) / VOICE_SAMPLE_RATE as u64;
                        elapsed_ms.store(ms, Ordering::Relaxed);
                    }
                    if buf.len() >= max_samples {
                        stopped.store(true, Ordering::Release);
                    }
                }
            };

            let s_stop = stopped.clone();
            let s_lvl = live_level.clone();
            let s_ms = elapsed_ms.clone();
            let s_buf = samples.clone();

            let stream_res = match sample_format {
                cpal::SampleFormat::F32 => device.build_input_stream(
                    config,
                    move |data: &[f32], _| {
                        let mono: Vec<f32> = data
                            .chunks_exact(src_ch)
                            .map(|f| f.iter().sum::<f32>() / src_ch as f32)
                            .collect();
                        push_mono(&mono, &s_stop, &s_lvl, &s_ms, &s_buf, &mut frac);
                    },
                    err_fn,
                    None,
                ),
                cpal::SampleFormat::I16 => device.build_input_stream(
                    config,
                    move |data: &[i16], _| {
                        let mono: Vec<f32> = data
                            .chunks_exact(src_ch)
                            .map(|f| {
                                f.iter().map(|&v| v as f32 / 32768.0).sum::<f32>() / src_ch as f32
                            })
                            .collect();
                        push_mono(&mono, &s_stop, &s_lvl, &s_ms, &s_buf, &mut frac);
                    },
                    err_fn,
                    None,
                ),
                _ => {
                    if let Ok(mut g) = error.lock() {
                        *g = Some("不支持的麦克风采样格式".into());
                    }
                    return;
                }
            };

            let Ok(stream) = stream_res else {
                if let Ok(mut g) = error.lock() {
                    *g = Some("无法打开麦克风流，请检查系统权限".into());
                }
                return;
            };
            if stream.play().is_err() {
                if let Ok(mut g) = error.lock() {
                    *g = Some("启动麦克风失败".into());
                }
                return;
            }
            while !stopped.load(Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            drop(stream);
        })
        .map_err(|_| "无法创建录音线程".to_owned())?;
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
fn run_cpal_output(
    sample_rate: u32,
    channels: u16,
    stop: Arc<AtomicBool>,
    mut fill_chunk: impl FnMut(&mut [i16]) -> bool + Send + 'static,
) -> Result<(), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "未检测到可用扬声器设备".to_owned())?;
    let supported = device
        .default_output_config()
        .map_err(|_| "无法读取扬声器配置".to_owned())?;
    let dev_rate = supported.sample_rate() as f64;
    let dev_ch = supported.channels().max(1) as usize;
    let src_ch = channels.max(1) as usize;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let src_buf = Arc::new(Mutex::new((Vec::<i16>::new(), 0.0_f64, false)));
    let src_buf_c = src_buf.clone();
    let stop_c = stop.clone();

    let pull_frame_f32 = move |out_frames: usize, dst: &mut Vec<f32>| {
        dst.clear();
        dst.resize(out_frames * dev_ch, 0.0);
        if stop_c.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut guard) = src_buf_c.lock() else {
            return;
        };
        let (ref mut pcm, ref mut pos, ref mut done) = *guard;
        let ratio = sample_rate as f64 / dev_rate;
        let needed_frames = ((out_frames as f64 * ratio).ceil() as usize) + 4;
        while !*done && (pcm.len() / src_ch).saturating_sub(*pos as usize) < needed_frames {
            let mut chunk = vec![0i16; 1024 * src_ch];
            if !fill_chunk(&mut chunk) {
                *done = true;
                break;
            }
            pcm.extend_from_slice(&chunk);
        }
        let avail_frames = pcm.len() / src_ch;
        for f in 0..out_frames {
            let i0 = *pos as usize;
            if i0 >= avail_frames {
                if *done {
                    stop_c.store(true, Ordering::Release);
                }
                break;
            }
            let l = pcm[i0 * src_ch] as f32 / 32768.0;
            let r = if src_ch > 1 {
                pcm[i0 * src_ch + 1] as f32 / 32768.0
            } else {
                l
            };
            dst[f * dev_ch] = l;
            if dev_ch > 1 {
                dst[f * dev_ch + 1] = r;
            }
            *pos += ratio;
        }
        let consumed = (*pos as usize).min(avail_frames);
        if consumed > 2048 {
            pcm.drain(..consumed * src_ch);
            *pos -= consumed as f64;
        }
    };

    let err_fn = |_e| {};
    let mut scratch = Vec::<f32>::new();
    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let mut pull = pull_frame_f32;
            device.build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    let frames = data.len() / dev_ch;
                    pull(frames, &mut scratch);
                    data.copy_from_slice(&scratch[..data.len()]);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let mut pull = pull_frame_f32;
            device.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    let frames = data.len() / dev_ch;
                    pull(frames, &mut scratch);
                    for (d, &s) in data.iter_mut().zip(scratch.iter()) {
                        *d = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                err_fn,
                None,
            )
        }
        _ => return Err("不支持的扬声器采样格式".into()),
    }
    .map_err(|_| "无法打开扬声器音频流".to_owned())?;

    stream
        .play()
        .map_err(|_| "无法开始音频播放".to_owned())?;
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop(stream);
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux_pulse {
    use super::*;
    use libloading::{Library, Symbol};
    use std::{ffi::{c_char, c_void}, ptr};

    #[repr(C)]
    struct SampleSpec {
        format: i32,
        rate: u32,
        channels: u8,
    }
    type Open = unsafe extern "C" fn(
        *const c_char, *const c_char, i32, *const c_char, *const c_char,
        *const SampleSpec, *const c_void, *const c_void, *mut i32,
    ) -> *mut c_void;
    type Free = unsafe extern "C" fn(*mut c_void);
    type Read = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *mut i32) -> i32;
    type Write = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut i32) -> i32;

    pub(super) fn spawn_mic(
        stopped: Arc<AtomicBool>,
        live_level: Arc<AtomicU8>,
        elapsed_ms: Arc<AtomicU64>,
        samples: Arc<Mutex<Vec<i16>>>,
        error: Arc<Mutex<Option<String>>>,
    ) -> Result<(), String> {
        std::thread::Builder::new()
            .name("qa-voice-pulse".into())
            .spawn(move || unsafe {
                let Ok(lib) = Library::new("libpulse-simple.so.0") else {
                    if let Ok(mut g) = error.lock() {
                        *g = Some("未找到 PulseAudio / PipeWire 音频服务".into());
                    }
                    return;
                };
                let (Ok(open), Ok(free), Ok(read)) = (
                    lib.get::<Open>(b"pa_simple_new"),
                    lib.get::<Free>(b"pa_simple_free"),
                    lib.get::<Read>(b"pa_simple_read"),
                ) else {
                    return;
                };
                let spec = SampleSpec { format: 3, rate: VOICE_SAMPLE_RATE, channels: 1 };
                let h = open(
                    ptr::null(), c"QuickAgent".as_ptr(), 2, ptr::null(),
                    c"Voice Record".as_ptr(), &spec, ptr::null(), ptr::null(), ptr::null_mut(),
                );
                if h.is_null() {
                    if let Ok(mut g) = error.lock() {
                        *g = Some("无法打开麦克风".into());
                    }
                    return;
                }
                let max_samples = (VOICE_SAMPLE_RATE as usize) * 60;
                let mut chunk = vec![0i16; 320];
                while !stopped.load(Ordering::Acquire) {
                    if read(h, chunk.as_mut_ptr().cast(), chunk.len() * 2, ptr::null_mut()) < 0 {
                        break;
                    }
                    let peak = chunk.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                    live_level.store(((peak as f32 / 32768.0) * 100.0).min(100.0) as u8, Ordering::Relaxed);
                    if let Ok(mut buf) = samples.lock() {
                        let remain = max_samples.saturating_sub(buf.len());
                        let take = chunk.len().min(remain);
                        buf.extend_from_slice(&chunk[..take]);
                        elapsed_ms.store((buf.len() as u64 * 1000) / VOICE_SAMPLE_RATE as u64, Ordering::Relaxed);
                        if buf.len() >= max_samples {
                            stopped.store(true, Ordering::Release);
                        }
                    }
                }
                free(h);
            })
            .map_err(|_| "无法创建录音线程".to_owned())?;
        Ok(())
    }

    pub(super) fn run_out(
        sample_rate: u32,
        channels: u16,
        stop: Arc<AtomicBool>,
        mut fill_chunk: impl FnMut(&mut [i16]) -> bool + Send + 'static,
    ) -> Result<(), String> {
        unsafe {
            let lib = Library::new("libpulse-simple.so.0")
                .map_err(|_| "未找到 PulseAudio / PipeWire 音频服务".to_owned())?;
            let open: Symbol<Open> = lib.get(b"pa_simple_new").map_err(|_| "PulseAudio 符号缺失")?;
            let free: Symbol<Free> = lib.get(b"pa_simple_free").map_err(|_| "PulseAudio 符号缺失")?;
            let write: Symbol<Write> = lib.get(b"pa_simple_write").map_err(|_| "PulseAudio 符号缺失")?;
            let spec = SampleSpec { format: 3, rate: sample_rate, channels: channels.clamp(1, 2) as u8 };
            let h = open(
                ptr::null(), c"QuickAgent".as_ptr(), 1, ptr::null(),
                c"Media Player".as_ptr(), &spec, ptr::null(), ptr::null(), ptr::null_mut(),
            );
            if h.is_null() {
                return Err("无法打开扬声器".into());
            }
            let mut chunk = vec![0i16; 1024 * channels.max(1) as usize];
            while !stop.load(Ordering::Acquire) {
                if !fill_chunk(&mut chunk) {
                    break;
                }
                if write(h, chunk.as_ptr().cast(), chunk.len() * 2, ptr::null_mut()) < 0 {
                    break;
                }
            }
            free(h);
            Ok(())
        }
    }
}

#[cfg(target_os = "linux")]
fn spawn_mic_capture(
    stopped: Arc<AtomicBool>,
    live_level: Arc<AtomicU8>,
    elapsed_ms: Arc<AtomicU64>,
    samples: Arc<Mutex<Vec<i16>>>,
    error: Arc<Mutex<Option<String>>>,
) -> Result<(), String> {
    linux_pulse::spawn_mic(stopped, live_level, elapsed_ms, samples, error)
}

#[cfg(target_os = "linux")]
fn run_pulse_output(
    sample_rate: u32,
    channels: u16,
    stop: Arc<AtomicBool>,
    fill_chunk: impl FnMut(&mut [i16]) -> bool + Send + 'static,
) -> Result<(), String> {
    linux_pulse::run_out(sample_rate, channels, stop, fill_chunk)
}
