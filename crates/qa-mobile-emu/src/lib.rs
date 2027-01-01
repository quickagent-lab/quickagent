//! Lightweight C-ABI NES + GBA native emulator engine for QuickAgent Flutter mobile app.
//!
//! Exports a panic-safe C API called directly via `dart:ffi` from Android `libqa_emu.so`:
//! - NES: `tetanes-core` (256x240 RGBA8888, 44.1 kHz mono i16 PCM, bincode save states)
//! - GBA: `gba-core` (`jgenesis`, 240x160 RGBA8888, 44.1 kHz mono i16 PCM, bincode save states)

use std::fmt;
use std::io::{Cursor, Read};
use std::slice;

use gba_config::{GbaAspectRatio, GbaInputs};
use gba_core::api::{GameBoyAdvanceEmulator, GbaAudioConfig, GbaEmulatorConfig};
use jgenesis_common::frontend::{
    AudioOutput, Color, ColorCorrection, EmulatorTrait, FrameSize, PartialClone,
    RenderFrameOptions, Renderer, SaveWriter, TickEffect,
};
use tetanes_core::common::ResetKind;
use tetanes_core::control_deck::{Config, ControlDeck};
use tetanes_core::input::{JoypadBtn, Player};
use tetanes_core::video::VideoFilter;

const SAMPLE_RATE: f32 = 44_100.0;
const NES_W: i32 = 256;
const NES_H: i32 = 240;
const GBA_W: i32 = 240;
const GBA_H: i32 = 160;
const GBA_BIOS_LEN: usize = 16 * 1024;
const GBA_LOGO_PREFIX: [u8; 12] = [
    0x24, 0xFF, 0xAE, 0x51, 0x69, 0x9A, 0xA2, 0x21, 0x3D, 0x84, 0x82, 0x0A,
];

// Button bitmask shared identically with Dart `EmuButtons`:
const BTN_A: u32 = 1 << 0;
const BTN_B: u32 = 1 << 1;
const BTN_SELECT: u32 = 1 << 2;
const BTN_START: u32 = 1 << 3;
const BTN_UP: u32 = 1 << 4;
const BTN_DOWN: u32 = 1 << 5;
const BTN_LEFT: u32 = 1 << 6;
const BTN_RIGHT: u32 = 1 << 7;
const BTN_L: u32 = 1 << 8;
const BTN_R: u32 = 1 << 9;
const BTN_TURBO_A: u32 = 1 << 10;
const BTN_TURBO_B: u32 = 1 << 11;

#[derive(Debug)]
struct GbaIoErr(String);
impl fmt::Display for GbaIoErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for GbaIoErr {}

struct GbaRenderer {
    rgba: Vec<u8>,
}
impl GbaRenderer {
    fn new() -> Self {
        Self {
            rgba: vec![0u8; (GBA_W * GBA_H * 4) as usize],
        }
    }
}
impl Renderer for GbaRenderer {
    type Err = GbaIoErr;
    fn render_frame(
        &mut self,
        frame_buffer: &[Color],
        frame_size: FrameSize,
        _options: RenderFrameOptions,
    ) -> Result<(), Self::Err> {
        let pixels = (frame_size.width as usize).saturating_mul(frame_size.height as usize);
        let needed = pixels.saturating_mul(4);
        if self.rgba.len() != needed {
            self.rgba.resize(needed, 0);
        }
        for (dst, c) in self.rgba.chunks_exact_mut(4).zip(frame_buffer.iter().take(pixels)) {
            dst[0] = c.r;
            dst[1] = c.g;
            dst[2] = c.b;
            dst[3] = 255;
        }
        Ok(())
    }
}

struct GbaAudio {
    samples: Vec<i16>,
}
impl GbaAudio {
    fn new() -> Self {
        Self {
            samples: Vec::with_capacity(2048),
        }
    }
}
impl AudioOutput for GbaAudio {
    type Err = GbaIoErr;
    fn push_sample(&mut self, l: f64, r: f64) -> Result<(), Self::Err> {
        let mono = ((l + r) * 0.5).clamp(-1.0, 1.0);
        self.samples.push((mono * 32767.0) as i16);
        Ok(())
    }
}

#[derive(Default)]
struct MemSaveWriter {
    sram: Vec<u8>,
}
impl SaveWriter for MemSaveWriter {
    type Err = GbaIoErr;
    fn load_bytes(&mut self, extension: &str) -> Result<Vec<u8>, Self::Err> {
        if extension == "sav" && !self.sram.is_empty() {
            Ok(self.sram.clone())
        } else {
            Err(GbaIoErr("not found".into()))
        }
    }
    fn persist_bytes(&mut self, extension: &str, bytes: &[u8]) -> Result<(), Self::Err> {
        if extension == "sav" {
            self.sram = bytes.to_vec();
        }
        Ok(())
    }
    fn load_serialized<D: bincode::Decode<()>>(&mut self, extension: &str) -> Result<D, Self::Err> {
        let bytes = self.load_bytes(extension)?;
        let (val, _) = bincode::decode_from_slice(&bytes, bincode::config::standard())
            .map_err(|e| GbaIoErr(e.to_string()))?;
        Ok(val)
    }
    fn persist_serialized<E: bincode::Encode>(&mut self, extension: &str, data: E) -> Result<(), Self::Err> {
        let bytes = bincode::encode_to_vec(&data, bincode::config::standard())
            .map_err(|e| GbaIoErr(e.to_string()))?;
        self.persist_bytes(extension, &bytes)
    }
}

enum ActiveCore {
    None,
    Nes(Box<ControlDeck>),
    Gba {
        emu: Box<GameBoyAdvanceEmulator>,
        renderer: GbaRenderer,
        audio: GbaAudio,
        save: MemSaveWriter,
    },
}

pub struct EmuHandle {
    core: ActiveCore,
    buttons: u32,
    buttons_p2: u32,
    frame_count: u64,
}

fn write_err(buf: *mut u8, cap: i32, msg: &str) {
    if buf.is_null() || cap <= 1 {
        return;
    }
    let bytes = msg.as_bytes();
    let n = bytes.len().min((cap as usize) - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, n);
        *buf.add(n) = 0;
    }
}

fn extract_rom_if_zip(raw: &[u8]) -> Result<(Vec<u8>, Option<i32>), String> {
    if raw.len() >= 4 && &raw[0..4] == b"PK\x03\x04" {
        let mut archive = zip::ZipArchive::new(Cursor::new(raw))
            .map_err(|e| format!("无法解压 ZIP 卡带：{e}"))?;
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
            if f.is_dir() {
                continue;
            }
            let lower = f.name().to_ascii_lowercase();
            let kind = if lower.ends_with(".nes") {
                Some(1)
            } else if lower.ends_with(".gba") {
                Some(2)
            } else {
                None
            };
            if kind.is_some() {
                let mut out = Vec::with_capacity(f.size() as usize);
                f.read_to_end(&mut out).map_err(|e| e.to_string())?;
                return Ok((out, kind));
            }
        }
        return Err("ZIP 压缩包内未找到 .nes 或 .gba 卡带".into());
    }
    Ok((raw.to_vec(), None))
}

fn detect_system(rom: &[u8], hint: i32) -> i32 {
    if hint == 1 || hint == 2 {
        return hint;
    }
    if rom.len() >= 4 && &rom[0..4] == b"NES\x1a" {
        return 1;
    }
    if rom.len() >= 0xC0 && rom[0x04..0x10] == GBA_LOGO_PREFIX && rom[0xB2] == 0x96 {
        return 2;
    }
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_create() -> *mut EmuHandle {
    Box::into_raw(Box::new(EmuHandle {
        core: ActiveCore::None,
        buttons: 0,
        buttons_p2: 0,
        frame_count: 0,
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_destroy(handle: *mut EmuHandle) {
    if !handle.is_null() {
        unsafe {
            drop(Box::from_raw(handle));
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_load_rom(
    handle: *mut EmuHandle,
    system_hint: i32,
    rom_ptr: *const u8,
    rom_len: i32,
    bios_ptr: *const u8,
    bios_len: i32,
    err_buf: *mut u8,
    err_cap: i32,
) -> i32 {
    if handle.is_null() || rom_ptr.is_null() || rom_len <= 0 {
        write_err(err_buf, err_cap, "无效的 ROM 缓冲区");
        return -1;
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
        let h = unsafe { &mut *handle };
        let raw = unsafe { slice::from_raw_parts(rom_ptr, rom_len as usize) };
        let (rom_bytes, zip_kind) = extract_rom_if_zip(raw)?;
        let sys = detect_system(&rom_bytes, zip_kind.unwrap_or(system_hint));
        h.buttons = 0;
        h.buttons_p2 = 0;
        h.frame_count = 0;

        if sys == 1 {
            let mut deck = ControlDeck::with_config(
                Config::default()
                    .with_filter(VideoFilter::Pixellate)
                    .with_sram_dir(None),
            );
            deck.set_sample_rate(SAMPLE_RATE);
            let mut cur = Cursor::new(rom_bytes);
            deck.load_rom("mobile.nes", &mut cur)
                .map_err(|e| format!("载入 NES 卡带失败：{e}"))?;
            h.core = ActiveCore::Nes(Box::new(deck));
            Ok(())
        } else if sys == 2 {
            if bios_ptr.is_null() || bios_len as usize != GBA_BIOS_LEN {
                return Err("缺少 16 KB GBA BIOS (gba_bios.bin)".into());
            }
            let bios = unsafe { slice::from_raw_parts(bios_ptr, GBA_BIOS_LEN).to_vec() };
            let cfg = GbaEmulatorConfig {
                skip_bios_animation: true,
                aspect_ratio: GbaAspectRatio::SquarePixels,
                color_correction: ColorCorrection::None,
                frame_blending: false,
                forced_save_memory_type: None,
                audio: GbaAudioConfig::default(),
            };
            let mut save = MemSaveWriter::default();
            let mut emu = GameBoyAdvanceEmulator::create(rom_bytes, bios, cfg, &mut save)
                .map_err(|e| format!("载入 GBA 卡带失败：{e}"))?;
            emu.update_audio_output_frequency(SAMPLE_RATE as u64);
            h.core = ActiveCore::Gba {
                emu: Box::new(emu),
                renderer: GbaRenderer::new(),
                audio: GbaAudio::new(),
                save,
            };
            Ok(())
        } else {
            Err("不支持的游戏机平台".into())
        }
    }));

    match res {
        Ok(Ok(())) => 0,
        Ok(Err(msg)) => {
            write_err(err_buf, err_cap, &msg);
            -2
        }
        Err(_) => {
            write_err(err_buf, err_cap, "模拟器加载卡带时发生内部异常");
            -3
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_width(handle: *const EmuHandle) -> i32 {
    if handle.is_null() {
        return 0;
    }
    let h = unsafe { &*handle };
    match h.core {
        ActiveCore::Nes(_) => NES_W,
        ActiveCore::Gba { .. } => GBA_W,
        ActiveCore::None => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_height(handle: *const EmuHandle) -> i32 {
    if handle.is_null() {
        return 0;
    }
    let h = unsafe { &*handle };
    match h.core {
        ActiveCore::Nes(_) => NES_H,
        ActiveCore::Gba { .. } => GBA_H,
        ActiveCore::None => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_set_buttons(handle: *mut EmuHandle, mask: u32) {
    if !handle.is_null() {
        unsafe {
            (*handle).buttons = mask;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_set_buttons_p2(handle: *mut EmuHandle, mask: u32) {
    if !handle.is_null() {
        unsafe {
            (*handle).buttons_p2 = mask;
        }
    }
}

fn apply_nes_pad(pad: &mut tetanes_core::input::Joypad, mask: u32) {
    let turbo_a = (mask & BTN_TURBO_A) != 0;
    let turbo_b = (mask & BTN_TURBO_B) != 0;
    let a = (mask & BTN_A) != 0;
    let b = (mask & BTN_B) != 0;
    pad.set_button(JoypadBtn::TurboA, turbo_a);
    pad.set_button(JoypadBtn::TurboB, turbo_b);
    if !turbo_a || a {
        pad.set_button(JoypadBtn::A, a);
    }
    if !turbo_b || b {
        pad.set_button(JoypadBtn::B, b);
    }
    pad.set_button(JoypadBtn::Select, (mask & BTN_SELECT) != 0);
    pad.set_button(JoypadBtn::Start, (mask & BTN_START) != 0);
    pad.set_button(JoypadBtn::Up, (mask & BTN_UP) != 0);
    pad.set_button(JoypadBtn::Down, (mask & BTN_DOWN) != 0);
    pad.set_button(JoypadBtn::Left, (mask & BTN_LEFT) != 0);
    pad.set_button(JoypadBtn::Right, (mask & BTN_RIGHT) != 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_reset(handle: *mut EmuHandle) {
    if handle.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let h = unsafe { &mut *handle };
        h.frame_count = 0;
        match &mut h.core {
            ActiveCore::Nes(deck) => deck.reset(ResetKind::Hard),
            ActiveCore::Gba { emu, save, .. } => {
                emu.hard_reset(save);
                emu.update_audio_output_frequency(SAMPLE_RATE as u64);
            }
            ActiveCore::None => {}
        }
    }));
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_step_frame(
    handle: *mut EmuHandle,
    rgba_out: *mut u8,
    rgba_cap: i32,
    pcm_out: *mut i16,
    pcm_cap: i32,
) -> i32 {
    if handle.is_null() || rgba_out.is_null() {
        return -1;
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<i32, ()> {
        let h = unsafe { &mut *handle };
        let mask = h.buttons;
        let mask_p2 = h.buttons_p2;
        match &mut h.core {
            ActiveCore::Nes(deck) => {
                apply_nes_pad(deck.joypad_mut(Player::One), mask);
                apply_nes_pad(deck.joypad_mut(Player::Two), mask_p2);

                let _ = deck.clock_frame().map_err(|_| ())?;
                let fb = deck.frame_buffer();
                let copy_px = fb.len().min(rgba_cap.max(0) as usize);
                unsafe {
                    std::ptr::copy_nonoverlapping(fb.as_ptr(), rgba_out, copy_px);
                }

                let mut written = 0usize;
                if !pcm_out.is_null() && pcm_cap > 0 {
                    let samples = deck.audio_samples();
                    let n = samples.len().min(pcm_cap as usize);
                    let dst = unsafe { slice::from_raw_parts_mut(pcm_out, n) };
                    for (d, &s) in dst.iter_mut().zip(samples.iter().take(n)) {
                        *d = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                    written = n;
                }
                deck.clear_audio_samples();
                h.frame_count = h.frame_count.wrapping_add(1);
                Ok(written as i32)
            }
            ActiveCore::Gba {
                emu,
                renderer,
                audio,
                save,
            } => {
                audio.samples.clear();
                let turbo_pulse = (h.frame_count / 2) % 2 == 0;
                let mut inputs = GbaInputs::default();
                inputs.joypad.up = (mask & BTN_UP) != 0;
                inputs.joypad.down = (mask & BTN_DOWN) != 0;
                inputs.joypad.left = (mask & BTN_LEFT) != 0;
                inputs.joypad.right = (mask & BTN_RIGHT) != 0;
                inputs.joypad.a = (mask & BTN_A) != 0 || ((mask & BTN_TURBO_A) != 0 && turbo_pulse);
                inputs.joypad.b = (mask & BTN_B) != 0 || ((mask & BTN_TURBO_B) != 0 && turbo_pulse);
                inputs.joypad.l = (mask & BTN_L) != 0;
                inputs.joypad.r = (mask & BTN_R) != 0;
                inputs.joypad.start = (mask & BTN_START) != 0;
                inputs.joypad.select = (mask & BTN_SELECT) != 0;

                let mut guard = 0u32;
                loop {
                    match emu.tick(renderer, audio, &inputs, save) {
                        Ok(TickEffect::FrameRendered) => break,
                        Ok(TickEffect::None) => {
                            guard += 1;
                            if guard >= 2_500_000 {
                                let _ = emu.force_render(renderer);
                                break;
                            }
                        }
                        Err(_) => return Err(()),
                    }
                }
                let copy_px = renderer.rgba.len().min(rgba_cap.max(0) as usize);
                unsafe {
                    std::ptr::copy_nonoverlapping(renderer.rgba.as_ptr(), rgba_out, copy_px);
                }
                let mut written = 0usize;
                if !pcm_out.is_null() && pcm_cap > 0 {
                    let n = audio.samples.len().min(pcm_cap as usize);
                    unsafe {
                        std::ptr::copy_nonoverlapping(audio.samples.as_ptr(), pcm_out, n);
                    }
                    written = n;
                }
                h.frame_count = h.frame_count.wrapping_add(1);
                Ok(written as i32)
            }
            ActiveCore::None => Err(()),
        }
    }));

    match res {
        Ok(Ok(n)) => n,
        _ => -2,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_save_state(
    handle: *mut EmuHandle,
    out_buf: *mut u8,
    out_cap: i32,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Vec<u8>, ()> {
        let h = unsafe { &mut *handle };
        match &mut h.core {
            ActiveCore::Nes(deck) => {
                let mut buf = Vec::new();
                deck.save_state(&mut buf).map_err(|_| ())?;
                Ok(buf)
            }
            ActiveCore::Gba { emu, .. } => {
                let cloned = emu.partial_clone();
                bincode::encode_to_vec(&cloned, bincode::config::standard()).map_err(|_| ())
            }
            ActiveCore::None => Err(()),
        }
    }));
    match res {
        Ok(Ok(bytes)) => {
            if out_buf.is_null() || out_cap <= 0 {
                return bytes.len() as i32;
            }
            if bytes.len() > out_cap as usize {
                return -(bytes.len() as i32);
            }
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, bytes.len());
            }
            bytes.len() as i32
        }
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn qa_emu_load_state(
    handle: *mut EmuHandle,
    in_buf: *const u8,
    in_len: i32,
) -> i32 {
    if handle.is_null() || in_buf.is_null() || in_len <= 0 {
        return -1;
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), ()> {
        let h = unsafe { &mut *handle };
        let data = unsafe { slice::from_raw_parts(in_buf, in_len as usize) };
        match &mut h.core {
            ActiveCore::Nes(deck) => deck.load_state(&mut Cursor::new(data)).map_err(|_| ()),
            ActiveCore::Gba { emu, renderer, .. } => {
                let (mut state, _): (GameBoyAdvanceEmulator, usize) =
                    bincode::decode_from_slice(data, bincode::config::standard())
                        .map_err(|_| ())?;
                state.take_rom_from(emu);
                *emu = Box::new(state);
                emu.update_audio_output_frequency(SAMPLE_RATE as u64);
                let _ = emu.force_render(renderer);
                Ok(())
            }
            ActiveCore::None => Err(()),
        }
    }));
    match res {
        Ok(Ok(())) => 0,
        _ => -2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_lifecycle_and_detection_work() {
        let h = qa_emu_create();
        assert!(!h.is_null());
        assert_eq!(qa_emu_width(h), 0);
        assert_eq!(detect_system(b"NES\x1a\x01\x01", 0), 1);
        qa_emu_destroy(h);
    }
}
