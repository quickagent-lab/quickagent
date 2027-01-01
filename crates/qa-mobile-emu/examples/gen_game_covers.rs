//! Headless batch cover-screenshot generator for NES & GBA ROM libraries.
//!
//! Usage:
//!   gen_game_covers [roms_root] [--force]
//!
//! Reads `<roms_root>/nes/*` and `<roms_root>/gba/*` (plus `<roms_root>/bios/gba_bios.bin`),
//! steps each ROM in our native `qa_emu` core to capture the highest-scoring title/gameplay frame,
//! and writes lossless pixel-crisp RGB PNGs to `<roms_root>/covers/<platform>/<rom_file>.png`.

use flate2::{Compression, write::ZlibEncoder};
use qa_emu::{
    qa_emu_create, qa_emu_destroy, qa_emu_height, qa_emu_load_rom, qa_emu_set_buttons,
    qa_emu_step_frame, qa_emu_width,
};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

const BTN_A: u32 = 1 << 0;
const BTN_START: u32 = 1 << 3;

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(tag);
    crc_input.extend_from_slice(data);
    let crc = crc32fast::hash(&crc_input);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn encode_rgba_as_rgb_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for y in 0..h {
        // Filter type 1 (Sub) compresses pixel-art flat spans tightly
        raw.push(1u8);
        let row_off = y * w * 4;
        let mut prev_r = 0u8;
        let mut prev_g = 0u8;
        let mut prev_b = 0u8;
        for x in 0..w {
            let p = row_off + x * 4;
            let r = rgba[p];
            let g = rgba[p + 1];
            let b = rgba[p + 2];
            raw.push(r.wrapping_sub(prev_r));
            raw.push(g.wrapping_sub(prev_g));
            raw.push(b.wrapping_sub(prev_b));
            prev_r = r;
            prev_g = g;
            prev_b = b;
        }
    }

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    let _ = enc.write_all(&raw);
    let idat = enc.finish().unwrap_or_default();

    let mut png = Vec::with_capacity(64 + idat.len());
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(2); // color type: Truecolor RGB
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &idat);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

/// Score a captured RGBA frame: rejects blank/single-color screens and strongly
/// prefers colorful, visually rich title / attract screens over sparse copyright text.
fn score_frame(width: usize, height: usize, rgba: &[u8]) -> f64 {
    if rgba.len() < width * height * 4 || width < 32 || height < 32 {
        return 0.0;
    }
    let y0 = 8.min(height / 8);
    let y1 = height.saturating_sub(y0);
    let x0 = 4.min(width / 8);
    let x1 = width.saturating_sub(x0);

    let mut colors: HashSet<u16> = HashSet::with_capacity(256);
    let mut bg_counts = [0u32; 4096];
    let mut total_px = 0usize;
    let mut non_black = 0usize;
    let mut edges = 0usize;

    for y in (y0..y1).step_by(2) {
        let row = y * width * 4;
        for x in (x0..x1).step_by(2) {
            let p = row + x * 4;
            let r = rgba[p];
            let g = rgba[p + 1];
            let b = rgba[p + 2];
            if r > 12 || g > 12 || b > 12 {
                non_black += 1;
            }
            let q = (((r >> 4) as u16) << 8) | (((g >> 4) as u16) << 4) | ((b >> 4) as u16);
            colors.insert(q);
            bg_counts[q as usize] += 1;
            total_px += 1;

            if x + 2 < x1 {
                let p2 = row + (x + 2) * 4;
                let diff = (r as i32 - rgba[p2] as i32).abs()
                    + (g as i32 - rgba[p2 + 1] as i32).abs()
                    + (b as i32 - rgba[p2 + 2] as i32).abs();
                if diff > 42 {
                    edges += 1;
                }
            }
            if y + 2 < y1 {
                let p3 = (y + 2) * width * 4 + x * 4;
                let diff = (r as i32 - rgba[p3] as i32).abs()
                    + (g as i32 - rgba[p3 + 1] as i32).abs()
                    + (b as i32 - rgba[p3 + 2] as i32).abs();
                if diff > 42 {
                    edges += 1;
                }
            }
        }
    }

    if total_px == 0 || colors.len() <= 2 || non_black * 40 < total_px {
        return 0.0;
    }

    let max_bg = *bg_counts.iter().max().unwrap_or(&0) as f64;
    let non_bg_ratio = (1.0 - max_bg / (total_px as f64)).clamp(0.0, 1.0);
    let edge_ratio = (edges as f64 / (total_px as f64 * 2.0)).clamp(0.0, 1.0);
    let color_term = (colors.len().min(96) as f64) * 1.45;
    let edge_term = edge_ratio * 240.0;
    let fill_term = non_bg_ratio.min(0.68) * 110.0;

    color_term + edge_term + fill_term
}

fn capture_best_frame(
    platform: &str,
    rom_bytes: &[u8],
    gba_bios: &[u8],
) -> Result<(u32, u32, Vec<u8>), String> {
    let hint = if platform == "gba" { 2 } else { 1 };
    let handle = qa_emu_create();
    if handle.is_null() {
        return Err("qa_emu_create failed".into());
    }
    let mut err_buf = [0u8; 256];
    let rc = qa_emu_load_rom(
        handle,
        hint,
        rom_bytes.as_ptr(),
        rom_bytes.len() as i32,
        if platform == "gba" && !gba_bios.is_empty() {
            gba_bios.as_ptr()
        } else {
            std::ptr::null()
        },
        if platform == "gba" {
            gba_bios.len() as i32
        } else {
            0
        },
        err_buf.as_mut_ptr(),
        err_buf.len() as i32,
    );
    if rc != 0 {
        qa_emu_destroy(handle);
        let msg = String::from_utf8_lossy(&err_buf)
            .trim_end_matches('\0')
            .to_owned();
        return Err(format!("load_rom rc={rc}: {msg}"));
    }

    let w = qa_emu_width(handle).max(1) as usize;
    let h = qa_emu_height(handle).max(1) as usize;
    let mut rgba = vec![0u8; w * h * 4];
    let mut pcm = vec![0i16; 2048];

    let (total_frames, sample_frames): (usize, &[usize]) = if platform == "gba" {
        (560, &[200, 245, 295, 355, 420, 485, 550])
    } else {
        (390, &[45, 80, 120, 165, 215, 265, 325, 385])
    };

    let mut best_score = -1.0f64;
    let mut best_rgba: Option<Vec<u8>> = None;

    for f in 0..=total_frames {
        let mask = if platform == "gba" {
            if (435..443).contains(&f) {
                BTN_START
            } else if (500..508).contains(&f) {
                BTN_A
            } else {
                0
            }
        } else if (280..288).contains(&f) {
            BTN_START
        } else if (345..353).contains(&f) {
            BTN_START
        } else {
            0
        };
        qa_emu_set_buttons(handle, mask);
        let step_rc = qa_emu_step_frame(
            handle,
            rgba.as_mut_ptr(),
            rgba.len() as i32,
            pcm.as_mut_ptr(),
            pcm.len() as i32,
        );
        if step_rc < 0 {
            break;
        }
        if sample_frames.contains(&f) {
            // Slight bonus for earlier title-screen samples so authentic title screens beat in-game cutscenes
            let title_bonus = if (platform == "nes" && f <= 265) || (platform == "gba" && f <= 420)
            {
                8.0
            } else {
                0.0
            };
            let s = score_frame(w, h, &rgba);
            let adj = if s > 0.0 { s + title_bonus } else { 0.0 };
            if adj > best_score {
                best_score = adj;
                best_rgba = Some(rgba.clone());
            }
            // Fast early exit if we already captured an ultra-rich title screen
            if best_score > 235.0 && ((platform == "nes" && f >= 165) || (platform == "gba" && f >= 355)) {
                break;
            }
        }
    }

    qa_emu_destroy(handle);
    let chosen = best_rgba.unwrap_or(rgba);
    Ok((w as u32, h as u32, chosen))
}

fn is_rom_file(platform: &str, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match platform {
        "nes" => lower.ends_with(".nes") || lower.ends_with(".zip"),
        "gba" => lower.ends_with(".gba") || lower.ends_with(".zip"),
        _ => false,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = args
        .iter()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/yunpan/roms"));
    let force = args.iter().any(|a| a == "--force");

    let gba_bios = fs::read(root.join("bios").join("gba_bios.bin")).unwrap_or_default();
    println!(
        "Cover generator starting: root={}, gba_bios={} bytes, force={}",
        root.display(),
        gba_bios.len(),
        force
    );

    let mut jobs: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for platform in ["nes", "gba"] {
        let src_dir = root.join(platform);
        let dst_dir = root.join("covers").join(platform);
        let _ = fs::create_dir_all(&dst_dir);
        let Ok(entries) = fs::read_dir(&src_dir) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|e| e.metadata().map(|m| m.is_file()).unwrap_or(false))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| is_rom_file(platform, n))
            .collect();
        names.sort();
        for name in names {
            let dst = dst_dir.join(format!("{name}.png"));
            if !force && dst.is_file() {
                continue;
            }
            jobs.push((platform.to_owned(), src_dir.join(&name), dst));
        }
    }

    let total = jobs.len();
    println!("Pending covers to generate: {total}");
    if total == 0 {
        return;
    }

    let started = Instant::now();
    let queue = Mutex::new(jobs);
    let done = AtomicUsize::new(0);
    let ok = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let total_bytes = AtomicUsize::new(0);

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 6))
        .unwrap_or(4);

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let job = {
                    let mut q = queue.lock().unwrap();
                    q.pop()
                };
                let Some((platform, src, dst)) = job else {
                    break;
                };
                let res = fs::read(&src)
                    .map_err(|e| format!("read {}: {e}", src.display()))
                    .and_then(|bytes| capture_best_frame(&platform, &bytes, &gba_bios))
                    .and_then(|(w, h, rgba)| {
                        let png = encode_rgba_as_rgb_png(w, h, &rgba);
                        let len = png.len();
                        let tmp = dst.with_extension("png.tmp");
                        fs::write(&tmp, &png)
                            .map_err(|e| format!("write {}: {e}", tmp.display()))?;
                        fs::rename(&tmp, &dst)
                            .map_err(|e| format!("rename {}: {e}", dst.display()))?;
                        Ok(len)
                    });
                match res {
                    Ok(sz) => {
                        ok.fetch_add(1, Ordering::Relaxed);
                        total_bytes.fetch_add(sz, Ordering::Relaxed);
                    }
                    Err(e) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                        eprintln!("FAIL [{}] {}: {}", platform, Path::new(&src).display(), e);
                    }
                }
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                if n % 50 == 0 || n == total {
                    println!(
                        "Progress: {n}/{total} (ok={}, fail={}, {:.2} MB, {:.1}s)",
                        ok.load(Ordering::Relaxed),
                        failed.load(Ordering::Relaxed),
                        total_bytes.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0),
                        started.elapsed().as_secs_f64()
                    );
                }
            });
        }
    });

    println!(
        "DONE: ok={}, failed={}, total_size={:.2} MB, elapsed={:.1}s",
        ok.load(Ordering::Relaxed),
        failed.load(Ordering::Relaxed),
        total_bytes.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0),
        started.elapsed().as_secs_f64()
    );
}
