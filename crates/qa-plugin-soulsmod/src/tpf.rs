//! Pure-Rust Elden Ring `MATBIN` (`MAB\0`), `TPF\0`, and `DDS` (BC1/BC2/BC3/BC4/BC5/BC7/RGBA)
//! texture streaming & decoding engine for zero-unpack Studio3D PBR map rendering.
//!
//! Zero external C/C++ texture libraries and zero 62 GB UXM unpack required:
//! - Parses `material/allmaterial.matbinbnd.dcx` (+ DLC) directly from `EldenVfs`.
//! - Resolves any FLVER2 `.mtd` / `.matxml` material stem to its exact `AET` albedo texture
//!   (`asset/aet/aetXXX/aetXXX_YYY_l.tpf.dcx` or `.tpf.dcx`) and UV tiling scale.
//! - Decodes BC1/BC2/BC3/BC4/BC5/BC7 DDS textures directly to RGBA8 and encodes compact
//!   JPEG (opaque) or PNG (alpha-masked foliage/trees) bytes ready to embed in glTF 2.0 `.glb`.

use std::collections::HashMap;
use std::io::Cursor;

use anyhow::{Result, anyhow, bail};

use crate::{
    bhd5::EldenVfs,
    bnd4::Bnd4Archive,
    dcx::{ExternalToolchain, decompress_dcx, is_dcx},
};

// =========================================================================
// 1. Pure-Rust MATBIN (`MAB\0`) Library
// =========================================================================

#[derive(Clone, Debug)]
pub struct MatbinInfo {
    pub shader_name: String,
    pub albedo_tex_stem: Option<String>,
    pub albedo_vfs_group: Option<String>,
    pub uv_scale: [f32; 2],
    pub alpha_masked: bool,
    pub double_sided: bool,
    pub diffuse_tint: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct MatbinLibrary {
    /// Keyed by lowercase material stem without extension (e.g. `field_01_grass_base`, `m60_fort_015`).
    pub entries: HashMap<String, MatbinInfo>,
}

fn read_utf16le_z(b: &[u8], off: usize) -> String {
    if off == 0 || off + 1 >= b.len() {
        return String::new();
    }
    let mut units = Vec::new();
    let mut p = off;
    while p + 1 < b.len() {
        let u = u16::from_le_bytes([b[p], b[p + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        p += 2;
        if units.len() > 512 {
            break;
        }
    }
    String::from_utf16_lossy(&units)
}

fn read_cstr_z(b: &[u8], off: usize) -> String {
    if off == 0 || off >= b.len() {
        return String::new();
    }
    let end = b[off..]
        .iter()
        .position(|&c| c == 0)
        .map(|i| off + i)
        .unwrap_or(b.len());
    String::from_utf8_lossy(&b[off..end]).into_owned()
}

/// Extract normalized lowercase stem from a FromSoftware path (`...\Foo\Bar_01.matxml` -> `bar_01`).
pub fn normalize_material_stem(raw: &str) -> String {
    let fname = raw
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase();
    for ext in [".matbin", ".matxml", ".mtd", ".tif", ".tga", ".dds", ".png"] {
        if let Some(s) = fname.strip_suffix(ext) {
            return s.to_owned();
        }
    }
    fname
}

/// Convert an albedo texture stem like `aet030_000_a` or `aet007_425_a` into its VFS AET group (`aet030`, `aet007`).
pub fn extract_aet_group(stem: &str) -> Option<(String, String)> {
    let low = stem.to_ascii_lowercase();
    if !low.starts_with("aet") {
        return None;
    }
    let mut parts = low.split('_');
    let grp = parts.next()?.to_owned();
    let num = parts.next()?;
    let base_file = format!("{grp}_{num}");
    Some((grp, base_file))
}

fn parse_single_matbin(d: &[u8]) -> Option<MatbinInfo> {
    if d.len() < 0x38 || &d[0..4] != b"MAB\0" {
        return None;
    }
    let shader_off = u64::from_le_bytes(d[0x08..0x10].try_into().ok()?) as usize;
    let param_cnt = i32::from_le_bytes(d[0x1C..0x20].try_into().ok()?).max(0) as usize;
    let sampler_cnt = i32::from_le_bytes(d[0x20..0x24].try_into().ok()?).max(0) as usize;

    let shader_path = read_utf16le_z(d, shader_off);
    let shader_name = shader_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&shader_path)
        .to_owned();
    let shader_low = shader_name.to_ascii_lowercase();

    let mut alpha_masked = shader_low.contains("[at]")
        || shader_low.contains("_at_")
        || shader_low.contains("_at]")
        || shader_low.contains("foliage")
        || shader_low.contains("leaf")
        || shader_low.contains("grass")
        || shader_low.contains("tree")
        || shader_low.contains("ivy")
        || shader_low.contains("speedtree");
    let mut double_sided = alpha_masked
        || shader_low.contains("cloth")
        || shader_low.contains("flag")
        || shader_low.contains("banner");
    let mut diffuse_tint = [1.0f32, 1.0, 1.0];

    // Inspect params (each 0x28 = 40 bytes starting at 0x38)
    let params_base = 0x38usize;
    for i in 0..param_cnt {
        let p = params_base + i * 0x28;
        if p + 0x28 > d.len() {
            break;
        }
        let name_off = u64::from_le_bytes(d[p..p + 8].try_into().ok()?) as usize;
        let val_off = u64::from_le_bytes(d[p + 8..p + 16].try_into().ok()?) as usize;
        let ptype = u32::from_le_bytes(d[p + 20..p + 24].try_into().ok()?);
        let pname = read_utf16le_z(d, name_off);
        if pname == "g_BlendMode" && ptype == 4 && val_off + 4 <= d.len() {
            let mode = i32::from_le_bytes(d[val_off..val_off + 4].try_into().ok()?);
            if mode == 1 || mode == 2 || mode == 4 {
                alpha_masked = true;
                double_sided = true;
            }
        } else if pname == "g_DiffuseMapColor" && (ptype == 10 || ptype == 11) && val_off + 12 <= d.len()
        {
            let r = f32::from_le_bytes(d[val_off..val_off + 4].try_into().ok()?);
            let g = f32::from_le_bytes(d[val_off + 4..val_off + 8].try_into().ok()?);
            let b = f32::from_le_bytes(d[val_off + 8..val_off + 12].try_into().ok()?);
            if r.is_finite() && g.is_finite() && b.is_finite() && (r + g + b) > 0.05 {
                diffuse_tint = [r.clamp(0.15, 1.4), g.clamp(0.15, 1.4), b.clamp(0.15, 1.4)];
            }
        }
    }

    // Inspect samplers (each 0x30 = 48 bytes right after params)
    let samp_base = params_base + param_cnt * 0x28;
    let mut best_albedo: Option<(i32, String, [f32; 2])> = None;

    for i in 0..sampler_cnt {
        let s = samp_base + i * 0x30;
        if s + 0x20 > d.len() {
            break;
        }
        let type_off = u64::from_le_bytes(d[s..s + 8].try_into().ok()?) as usize;
        let path_off = u64::from_le_bytes(d[s + 8..s + 16].try_into().ok()?) as usize;
        let sx = f32::from_le_bytes(d[s + 20..s + 24].try_into().ok()?);
        let sy = f32::from_le_bytes(d[s + 24..s + 28].try_into().ok()?);

        let stype = read_utf16le_z(d, type_off).to_ascii_lowercase();
        let spath = read_utf16le_z(d, path_off);
        if spath.is_empty() {
            continue;
        }
        let stem = normalize_material_stem(&spath);
        if stem.is_empty() || stem.contains("systex") || stem.contains("dummy") {
            continue;
        }

        let priority = if stype.contains("albedomap_0") || stype.contains("g_diffusetexture") {
            100
        } else if stype.contains("albedomap_1") || stype.contains("albedo") || stype.contains("diffuse") {
            80
        } else if stem.ends_with("_a") || stem.contains("_a_") {
            60
        } else {
            0
        };

        if priority > 0 {
            let scale = [
                if sx.is_finite() && sx.abs() > 0.01 && sx.abs() < 64.0 { sx } else { 1.0 },
                if sy.is_finite() && sy.abs() > 0.01 && sy.abs() < 64.0 { sy } else { 1.0 },
            ];
            let replace = best_albedo
                .as_ref()
                .map(|(p, _, _)| priority > *p)
                .unwrap_or(true);
            if replace {
                best_albedo = Some((priority, stem, scale));
            }
        }
    }

    let (albedo_tex_stem, albedo_vfs_group, uv_scale) = if let Some((_, stem, scale)) = best_albedo {
        let grp = extract_aet_group(&stem).map(|(g, _)| g);
        (Some(stem), grp, scale)
    } else {
        (None, None, [1.0, 1.0])
    };

    Some(MatbinInfo {
        shader_name,
        albedo_tex_stem,
        albedo_vfs_group,
        uv_scale,
        alpha_masked,
        double_sided,
        diffuse_tint,
    })
}

impl MatbinLibrary {
    /// Load Elden Ring vanilla + DLC `allmaterial.matbinbnd.dcx` directly from `EldenVfs`.
    pub fn load_from_vfs(vfs: &EldenVfs, tc: &ExternalToolchain) -> Self {
        let mut entries = HashMap::with_capacity(18_000);
        for vpath in [
            "material/allmaterial.matbinbnd.dcx",
            "material/allmaterial_dlc01.matbinbnd.dcx",
        ] {
            let Ok((raw, _)) = vfs.read_file(vpath) else {
                continue;
            };
            let Ok((dec, _)) = (if is_dcx(&raw) {
                decompress_dcx(&raw, tc)
            } else {
                Ok((raw, crate::dcx::DcxCodec::Dflt))
            }) else {
                continue;
            };
            let Ok(bnd) = Bnd4Archive::parse(&dec) else {
                continue;
            };
            for file in &bnd.files {
                let key = normalize_material_stem(&file.name);
                if key.is_empty() {
                    continue;
                }
                if let Some(info) = parse_single_matbin(&file.data) {
                    entries.insert(key, info);
                }
            }
        }
        Self { entries }
    }

    pub fn lookup(&self, mtd_or_name: &str) -> Option<&MatbinInfo> {
        let key = normalize_material_stem(mtd_or_name);
        self.entries.get(&key)
    }
}

// =========================================================================
// 2. Pure-Rust TPF (`TPF\0`) Container Parser
// =========================================================================

#[derive(Clone, Debug)]
pub struct TpfTextureEntry {
    pub name: String,
    pub dds_bytes: Vec<u8>,
}

/// Parse a FromSoftware `TPF\0` texture container into its named DDS payloads.
pub fn parse_tpf(b: &[u8]) -> Result<Vec<TpfTextureEntry>> {
    if b.len() < 16 || &b[0..4] != b"TPF\0" {
        bail!("Not a valid TPF\\0 archive");
    }
    let count = u32::from_le_bytes(b[8..12].try_into()?) as usize;
    let encoding = b[14];
    let mut pos = 16usize;
    let mut out = Vec::with_capacity(count.min(64));

    for _ in 0..count {
        if pos + 20 > b.len() {
            break;
        }
        let data_off = u32::from_le_bytes(b[pos..pos + 4].try_into()?) as usize;
        let data_sz = u32::from_le_bytes(b[pos + 4..pos + 8].try_into()?) as usize;
        let name_off = u32::from_le_bytes(b[pos + 12..pos + 16].try_into()?) as usize;
        let has_float_struct = u32::from_le_bytes(b[pos + 16..pos + 20].try_into()?);
        pos += 20;
        if has_float_struct != 0 {
            // Optional FloatStruct header (8 bytes in PC TPF)
            pos = pos.saturating_add(8);
        }
        let name = if encoding == 1 {
            read_utf16le_z(b, name_off)
        } else {
            read_cstr_z(b, name_off)
        };
        if data_off + data_sz <= b.len() && data_sz >= 128 && &b[data_off..data_off + 4] == b"DDS " {
            out.push(TpfTextureEntry {
                name,
                dds_bytes: b[data_off..data_off + data_sz].to_vec(),
            });
        }
    }

    // Fallback scan if header stride differed on an exotic TPF variant
    if out.is_empty() {
        let mut cursor = 0usize;
        while let Some(rel) = b[cursor..].windows(4).position(|w| w == b"DDS ") {
            let idx = cursor + rel;
            let end = b[idx + 4..]
                .windows(4)
                .position(|w| w == b"DDS ")
                .map(|r| idx + 4 + r)
                .unwrap_or(b.len());
            out.push(TpfTextureEntry {
                name: format!("tex_{}", out.len()),
                dds_bytes: b[idx..end].to_vec(),
            });
            cursor = end;
        }
    }
    Ok(out)
}

// =========================================================================
// 3. Pure-Rust DDS Decoder (BC1 / BC2 / BC3 / BC4 / BC5 / BC7 / RGBA8)
// =========================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DdsPixelFormat {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Bc7,
    Rgba8,
    Bgra8,
}

#[derive(Clone, Debug)]
pub struct DecodedTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub has_alpha_cutout: bool,
}

/// Decode a DDS file (supporting BC1/DXT1, BC2/DXT3, BC3/DXT5, BC4/ATI1, BC5/ATI2, BC7/DX10, RGBA8/BGRA8)
/// into RGBA8 pixels. If the DDS has mipmaps larger than `max_dim`, skips straight to the first mip
/// level `<= max_dim` for ultra-fast decoding.
pub fn decode_dds_to_rgba(dds: &[u8], max_dim: u32) -> Result<DecodedTexture> {
    if dds.len() < 128 || &dds[0..4] != b"DDS " {
        bail!("Invalid DDS magic");
    }
    let height = u32::from_le_bytes(dds[12..16].try_into()?);
    let width = u32::from_le_bytes(dds[16..20].try_into()?);
    let mip_count = u32::from_le_bytes(dds[28..32].try_into()?).max(1);
    let pf_flags = u32::from_le_bytes(dds[80..84].try_into()?);
    let fourcc = &dds[84..88];

    let (fmt, data_start) = if (pf_flags & 0x4) != 0 {
        if fourcc == b"DX10" {
            if dds.len() < 148 {
                bail!("Truncated DX10 DDS header");
            }
            let dxgi = u32::from_le_bytes(dds[128..132].try_into()?);
            let f = match dxgi {
                70..=72 => DdsPixelFormat::Bc1,
                73..=75 => DdsPixelFormat::Bc2,
                76..=78 => DdsPixelFormat::Bc3,
                79..=81 => DdsPixelFormat::Bc4,
                82..=84 => DdsPixelFormat::Bc5,
                97..=99 => DdsPixelFormat::Bc7,
                27..=32 => DdsPixelFormat::Rgba8,
                87 | 88 | 90 | 91 => DdsPixelFormat::Bgra8,
                other => bail!("Unsupported DXGI format {other}"),
            };
            (f, 148usize)
        } else {
            let f = match fourcc {
                b"DXT1" => DdsPixelFormat::Bc1,
                b"DXT2" | b"DXT3" => DdsPixelFormat::Bc2,
                b"DXT4" | b"DXT5" => DdsPixelFormat::Bc3,
                b"ATI1" | b"BC4U" | b"BC4S" => DdsPixelFormat::Bc4,
                b"ATI2" | b"BC5U" | b"BC5S" => DdsPixelFormat::Bc5,
                _ => bail!("Unsupported DDS FourCC {:?}", String::from_utf8_lossy(fourcc)),
            };
            (f, 128usize)
        }
    } else {
        let bpp = u32::from_le_bytes(dds[88..92].try_into()?);
        let rmask = u32::from_le_bytes(dds[92..96].try_into()?);
        if bpp == 32 {
            let f = if rmask == 0x00FF_0000 {
                DdsPixelFormat::Bgra8
            } else {
                DdsPixelFormat::Rgba8
            };
            (f, 128usize)
        } else {
            bail!("Unsupported uncompressed DDS bpp={bpp}");
        }
    };

    let block_bytes = match fmt {
        DdsPixelFormat::Bc1 | DdsPixelFormat::Bc4 => 8usize,
        DdsPixelFormat::Bc2 | DdsPixelFormat::Bc3 | DdsPixelFormat::Bc5 | DdsPixelFormat::Bc7 => 16usize,
        DdsPixelFormat::Rgba8 | DdsPixelFormat::Bgra8 => 4usize,
    };
    let is_block = !matches!(fmt, DdsPixelFormat::Rgba8 | DdsPixelFormat::Bgra8);

    // Pick first mip level <= max_dim when mipmaps exist
    let mut cur_w = width;
    let mut cur_h = height;
    let mut offset = data_start;
    for _mip in 0..mip_count.saturating_sub(1) {
        if cur_w <= max_dim && cur_h <= max_dim {
            break;
        }
        let mip_size = if is_block {
            ((cur_w.max(1) as usize + 3) / 4) * ((cur_h.max(1) as usize + 3) / 4) * block_bytes
        } else {
            (cur_w as usize) * (cur_h as usize) * 4
        };
        let next_w = (cur_w / 2).max(1);
        let next_h = (cur_h / 2).max(1);
        let next_size = if is_block {
            ((next_w as usize + 3) / 4) * ((next_h as usize + 3) / 4) * block_bytes
        } else {
            (next_w as usize) * (next_h as usize) * 4
        };
        if offset + mip_size + next_size > dds.len() {
            break;
        }
        offset += mip_size;
        cur_w = next_w;
        cur_h = next_h;
    }

    let w = cur_w.max(1) as usize;
    let h = cur_h.max(1) as usize;
    let mut rgba = vec![255u8; w * h * 4];
    let payload = dds.get(offset..).ok_or_else(|| anyhow!("DDS mip offset OOB"))?;

    if !is_block {
        let n = (w * h).min(payload.len() / 4);
        for i in 0..n {
            let s = &payload[i * 4..i * 4 + 4];
            if fmt == DdsPixelFormat::Bgra8 {
                rgba[i * 4] = s[2];
                rgba[i * 4 + 1] = s[1];
                rgba[i * 4 + 2] = s[0];
                rgba[i * 4 + 3] = s[3];
            } else {
                rgba[i * 4..i * 4 + 4].copy_from_slice(s);
            }
        }
    } else {
        let bw = (w + 3) / 4;
        let bh = (h + 3) / 4;
        let mut blk_rgba = [[0u8; 4]; 16];
        for by in 0..bh {
            for bx in 0..bw {
                let boff = (by * bw + bx) * block_bytes;
                if boff + block_bytes > payload.len() {
                    break;
                }
                let blk = &payload[boff..boff + block_bytes];
                match fmt {
                    DdsPixelFormat::Bc1 => decode_bc1_block(blk, &mut blk_rgba),
                    DdsPixelFormat::Bc2 => decode_bc2_block(blk, &mut blk_rgba),
                    DdsPixelFormat::Bc3 => decode_bc3_block(blk, &mut blk_rgba),
                    DdsPixelFormat::Bc4 => decode_bc4_block(blk, &mut blk_rgba),
                    DdsPixelFormat::Bc5 => decode_bc5_block(blk, &mut blk_rgba),
                    DdsPixelFormat::Bc7 => decode_bc7_block(blk, &mut blk_rgba),
                    _ => {}
                }
                for py in 0..4 {
                    let y = by * 4 + py;
                    if y >= h {
                        continue;
                    }
                    for px in 0..4 {
                        let x = bx * 4 + px;
                        if x >= w {
                            continue;
                        }
                        let dst = (y * w + x) * 4;
                        rgba[dst..dst + 4].copy_from_slice(&blk_rgba[py * 4 + px]);
                    }
                }
            }
        }
    }

    let transparent_px = rgba.chunks_exact(4).filter(|p| p[3] < 200).count();
    let has_alpha_cutout = transparent_px * 100 > (w * h); // >1% transparent pixels

    Ok(DecodedTexture {
        width: w as u32,
        height: h as u32,
        rgba,
        has_alpha_cutout,
    })
}

fn rgb565_to_rgb8(c: u16) -> [u8; 3] {
    let r5 = ((c >> 11) & 0x1F) as u8;
    let g6 = ((c >> 5) & 0x3F) as u8;
    let b5 = (c & 0x1F) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
    ]
}

fn decode_bc1_colors(blk: &[u8], opaque_only: bool) -> ([[u8; 4]; 4], u32) {
    let c0 = u16::from_le_bytes([blk[0], blk[1]]);
    let c1 = u16::from_le_bytes([blk[2], blk[3]]);
    let rgb0 = rgb565_to_rgb8(c0);
    let rgb1 = rgb565_to_rgb8(c1);
    let mut pal = [[0u8; 4]; 4];
    pal[0] = [rgb0[0], rgb0[1], rgb0[2], 255];
    pal[1] = [rgb1[0], rgb1[1], rgb1[2], 255];
    if c0 > c1 || opaque_only {
        for k in 0..3 {
            pal[2][k] = ((2 * rgb0[k] as u16 + rgb1[k] as u16 + 1) / 3) as u8;
            pal[3][k] = ((rgb0[k] as u16 + 2 * rgb1[k] as u16 + 1) / 3) as u8;
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for k in 0..3 {
            pal[2][k] = ((rgb0[k] as u16 + rgb1[k] as u16) / 2) as u8;
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }
    let idx = u32::from_le_bytes([blk[4], blk[5], blk[6], blk[7]]);
    (pal, idx)
}

fn decode_bc1_block(blk: &[u8], out: &mut [[u8; 4]; 16]) {
    let (pal, mut bits) = decode_bc1_colors(blk, false);
    for p in out.iter_mut() {
        *p = pal[(bits & 3) as usize];
        bits >>= 2;
    }
}

fn decode_bc2_block(blk: &[u8], out: &mut [[u8; 4]; 16]) {
    let (pal, mut bits) = decode_bc1_colors(&blk[8..16], true);
    for (i, p) in out.iter_mut().enumerate() {
        *p = pal[(bits & 3) as usize];
        bits >>= 2;
        let a4 = (blk[i / 2] >> ((i & 1) * 4)) & 0xF;
        p[3] = a4 | (a4 << 4);
    }
}

fn decode_bc4_channel(blk: &[u8]) -> [u8; 16] {
    let a0 = blk[0];
    let a1 = blk[1];
    let mut lut = [0u8; 8];
    lut[0] = a0;
    lut[1] = a1;
    if a0 > a1 {
        for i in 1..=6 {
            lut[i + 1] = (((7 - i) as u16 * a0 as u16 + i as u16 * a1 as u16 + 3) / 7) as u8;
        }
    } else {
        for i in 1..=4 {
            lut[i + 1] = (((5 - i) as u16 * a0 as u16 + i as u16 * a1 as u16 + 2) / 5) as u8;
        }
        lut[6] = 0;
        lut[7] = 255;
    }
    let mut bits: u64 = 0;
    for i in 0..6 {
        bits |= (blk[2 + i] as u64) << (i * 8);
    }
    let mut out = [0u8; 16];
    for o in &mut out {
        *o = lut[(bits & 7) as usize];
        bits >>= 3;
    }
    out
}

fn decode_bc3_block(blk: &[u8], out: &mut [[u8; 4]; 16]) {
    let alphas = decode_bc4_channel(&blk[0..8]);
    let (pal, mut bits) = decode_bc1_colors(&blk[8..16], true);
    for (i, p) in out.iter_mut().enumerate() {
        *p = pal[(bits & 3) as usize];
        p[3] = alphas[i];
        bits >>= 2;
    }
}

fn decode_bc4_block(blk: &[u8], out: &mut [[u8; 4]; 16]) {
    let ch = decode_bc4_channel(blk);
    for (i, p) in out.iter_mut().enumerate() {
        *p = [ch[i], ch[i], ch[i], 255];
    }
}

fn decode_bc5_block(blk: &[u8], out: &mut [[u8; 4]; 16]) {
    let r = decode_bc4_channel(&blk[0..8]);
    let g = decode_bc4_channel(&blk[8..16]);
    for (i, p) in out.iter_mut().enumerate() {
        *p = [r[i], g[i], 128, 255];
    }
}

// ---------- Full Pure-Rust BC7 (BPTC, Modes 0..7) Block Decoder ----------

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }
    fn read(&mut self, n: usize) -> u32 {
        let mut v = 0u32;
        for i in 0..n {
            let byte_idx = self.bit_pos >> 3;
            let bit_idx = self.bit_pos & 7;
            if byte_idx < self.data.len() && ((self.data[byte_idx] >> bit_idx) & 1) != 0 {
                v |= 1 << i;
            }
            self.bit_pos += 1;
        }
        v
    }
}

const BC7_WEIGHTS2: [u16; 4] = [0, 21, 43, 64];
const BC7_WEIGHTS3: [u16; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const BC7_WEIGHTS4: [u16; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

const BC7_ANCHOR2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
    15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6,
    6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];

const BC7_ANCHOR3_1: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3,
    3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5, 15, 15,
    8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15,
    3, 15, 5, 5, 5, 8, 5, 10, 5, 10, 8, 13, 15, 12, 3, 3,
];

const BC7_ANCHOR3_2: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8,
    15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6, 10, 15, 15, 10, 8,
    15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8,
    15, 3, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

/// Standard 2-subset BC7 partition table (64 entries, 16 bits each: 1 bit per texel).
const BC7_PART2: [u16; 64] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80,
    0xC800, 0xFFEC, 0xFE80, 0xE800, 0xFFE8, 0xFF00, 0xFFF0, 0xF000,
    0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE,
    0x088C, 0x3110, 0x6666, 0x366C, 0x17E8, 0x0FF0, 0x718E, 0x399C,
    0xAAAA, 0xF0F0, 0x5A5A, 0x33CC, 0x3C3C, 0x55AA, 0x9696, 0xA55A,
    0x73CE, 0x13C8, 0x324C, 0x3BDC, 0x6996, 0xC33C, 0x9966, 0x0660,
    0x0272, 0x04E4, 0x4E40, 0x2720, 0xC936, 0x936C, 0x39C6, 0x639C,
    0x9336, 0x9CC6, 0x817E, 0xE718, 0xCCF0, 0x0FCC, 0x7744, 0xEE22,
];

/// Standard 3-subset BC7 partition table (64 entries, 32 bits each: 2 bits per texel).
const BC7_PART3: [u32; 64] = [
    0xAA685050, 0x6A5A5040, 0x5A5A4200, 0x5450A0A8, 0xA5A50000, 0xA0A05050, 0x5555A0A0, 0x5A5A5050,
    0xAA550000, 0xAA555500, 0xAAAA5500, 0x90909090, 0x94949494, 0xA4A4A4A4, 0xA9A59450, 0x2A0A4250,
    0xA5945040, 0x0A425054, 0xA5A5A500, 0x55A0A0A0, 0xA8A85454, 0x6A6A4040, 0xA4A45000, 0x1A1A0500,
    0x0050A4A4, 0xAAA59090, 0x14696914, 0x69691400, 0xA08585A0, 0xAA821414, 0x50A4A450, 0x6A5A0200,
    0xA9A58000, 0x5090A0A8, 0xA8A09050, 0x24242424, 0x00AA5500, 0x24924924, 0x24499224, 0x50A50A50,
    0x500AA550, 0xAAAA4444, 0x66660000, 0xA5A0A5A0, 0x50A050A0, 0x69286928, 0x44AAAA44, 0x66666600,
    0xAA444444, 0x54A854A8, 0x95809580, 0x96969600, 0xA85454A8, 0x80959580, 0xAA141414, 0x96960000,
    0xAAAA1414, 0xA05050A0, 0xA0A5A5A0, 0x96000000, 0x40804080, 0xA9A8A9A8, 0xAAAAAA44, 0x2A4A5254,
];

fn bc7_unquant(val: u32, bits: usize) -> u8 {
    let shifted = val << (8 - bits);
    (shifted | (shifted >> bits)) as u8
}

fn bc7_interp(a: u8, b: u8, idx: u32, idx_bits: usize) -> u8 {
    let w = match idx_bits {
        2 => BC7_WEIGHTS2[(idx & 3) as usize],
        3 => BC7_WEIGHTS3[(idx & 7) as usize],
        _ => BC7_WEIGHTS4[(idx & 15) as usize],
    };
    (((64 - w) * a as u16 + w * b as u16 + 32) >> 6) as u8
}

fn decode_bc7_block(blk: &[u8], out: &mut [[u8; 4]; 16]) {
    let mut br = BitReader::new(blk);
    let mut mode = 0usize;
    while mode < 8 && br.read(1) == 0 {
        mode += 1;
    }
    if mode >= 8 {
        out.fill([0, 0, 0, 255]);
        return;
    }

    // Mode table: (subsets, part_bits, rot_bits, idx_sel_bits, color_bits, alpha_bits, ep_pbits, sh_pbits, idx_bits, idx2_bits)
    const MODES: [(usize, usize, usize, usize, usize, usize, bool, bool, usize, usize); 8] = [
        (3, 4, 0, 0, 4, 0, true, false, 3, 0),  // 0
        (2, 6, 0, 0, 6, 0, false, true, 3, 0),  // 1
        (3, 6, 0, 0, 5, 0, false, false, 2, 0), // 2
        (2, 6, 0, 0, 7, 0, true, false, 2, 0),  // 3
        (1, 0, 2, 1, 5, 6, false, false, 2, 3), // 4
        (1, 0, 2, 0, 7, 8, false, false, 2, 2), // 5
        (1, 0, 0, 0, 7, 7, true, false, 4, 0),  // 6
        (2, 6, 0, 0, 5, 5, true, false, 2, 0),  // 7
    ];

    let (subsets, part_bits, rot_bits, idx_sel_bits, c_bits, a_bits, ep_p, sh_p, idx_bits, idx2_bits) =
        MODES[mode];
    let part = if part_bits > 0 { br.read(part_bits) as usize } else { 0 };
    let rot = if rot_bits > 0 { br.read(rot_bits) as usize } else { 0 };
    let idx_sel = if idx_sel_bits > 0 { br.read(idx_sel_bits) as usize } else { 0 };

    let num_eps = subsets * 2;
    let mut r = [0u32; 6];
    let mut g = [0u32; 6];
    let mut b = [0u32; 6];
    let mut a = [255u32; 6];

    for i in 0..num_eps { r[i] = br.read(c_bits); }
    for i in 0..num_eps { g[i] = br.read(c_bits); }
    for i in 0..num_eps { b[i] = br.read(c_bits); }
    if a_bits > 0 {
        for i in 0..num_eps { a[i] = br.read(a_bits); }
    }

    let c_eff = c_bits + usize::from(ep_p || sh_p);
    let a_eff = if a_bits > 0 { a_bits + usize::from(ep_p || sh_p) } else { 0 };

    if ep_p {
        for i in 0..num_eps {
            let p = br.read(1);
            r[i] = (r[i] << 1) | p;
            g[i] = (g[i] << 1) | p;
            b[i] = (b[i] << 1) | p;
            if a_bits > 0 { a[i] = (a[i] << 1) | p; }
        }
    } else if sh_p {
        for s in 0..subsets {
            let p = br.read(1);
            for k in 0..2 {
                let i = s * 2 + k;
                r[i] = (r[i] << 1) | p;
                g[i] = (g[i] << 1) | p;
                b[i] = (b[i] << 1) | p;
            }
        }
    }

    let mut ep = [[255u8; 4]; 6];
    for i in 0..num_eps {
        ep[i][0] = bc7_unquant(r[i], c_eff);
        ep[i][1] = bc7_unquant(g[i], c_eff);
        ep[i][2] = bc7_unquant(b[i], c_eff);
        ep[i][3] = if a_bits > 0 { bc7_unquant(a[i], a_eff) } else { 255 };
    }

    let subset_of = |texel: usize| -> usize {
        match subsets {
            1 => 0,
            2 => ((BC7_PART2[part & 63] >> texel) & 1) as usize,
            _ => ((BC7_PART3[part & 63] >> (texel * 2)) & 3) as usize,
        }
    };
    let is_anchor = |texel: usize| -> bool {
        if texel == 0 {
            return true;
        }
        match subsets {
            1 => false,
            2 => texel == BC7_ANCHOR2[part & 63] as usize,
            _ => texel == BC7_ANCHOR3_1[part & 63] as usize || texel == BC7_ANCHOR3_2[part & 63] as usize,
        }
    };

    let mut idx1 = [0u32; 16];
    for t in 0..16 {
        let bits = if is_anchor(t) { idx_bits - 1 } else { idx_bits };
        idx1[t] = br.read(bits);
    }
    let mut idx2 = [0u32; 16];
    if idx2_bits > 0 {
        for t in 0..16 {
            let bits = if t == 0 { idx2_bits - 1 } else { idx2_bits };
            idx2[t] = br.read(bits);
        }
    }

    for t in 0..16 {
        let s = subset_of(t).min(subsets - 1);
        let e0 = ep[s * 2];
        let e1 = ep[s * 2 + 1];
        let (c_idx, c_ib, a_idx, a_ib) = if idx2_bits == 0 {
            (idx1[t], idx_bits, idx1[t], idx_bits)
        } else if idx_sel == 0 {
            (idx1[t], idx_bits, idx2[t], idx2_bits)
        } else {
            (idx2[t], idx2_bits, idx1[t], idx_bits)
        };
        let mut px = [
            bc7_interp(e0[0], e1[0], c_idx, c_ib),
            bc7_interp(e0[1], e1[1], c_idx, c_ib),
            bc7_interp(e0[2], e1[2], c_idx, c_ib),
            if a_bits > 0 { bc7_interp(e0[3], e1[3], a_idx, a_ib) } else { 255 },
        ];
        match rot {
            1 => px.swap(0, 3),
            2 => px.swap(1, 3),
            3 => px.swap(2, 3),
            _ => {}
        }
        out[t] = px;
    }
}

// =========================================================================
// 4. High-Level Elden Ring Albedo Texture Fetcher + GLB Image Encoder
// =========================================================================

#[derive(Clone, Debug)]
pub struct EncodedGlbTexture {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
    pub has_alpha_cutout: bool,
}

/// Stream an Elden Ring AET albedo texture directly from `EldenVfs` (preferring `_l.tpf.dcx` for speed,
/// falling back to full `.tpf.dcx` if `_l` is missing or tiny `< 32px`), decode DDS to RGBA,
/// and encode as compact JPEG (opaque) or PNG (alpha-masked foliage/trees) for GLB embedding.
pub fn fetch_albedo_texture_for_glb(
    vfs: &EldenVfs,
    albedo_stem: &str,
    force_alpha_png: bool,
    max_dim: u32,
    tc: &ExternalToolchain,
) -> Option<EncodedGlbTexture> {
    let mut best_decoded: Option<DecodedTexture> = None;
    let stem_low = albedo_stem.to_ascii_lowercase();

    // Support custom/local AEG textures packed inside `asset/aeg/{grp}/{aeg}.geombnd.dcx`!
    if stem_low.starts_with("aeg") {
        let mut sp = stem_low.split('_');
        if let (Some(grp), Some(sub)) = (sp.next(), sp.next()) {
            let aeg = format!("{grp}_{sub}");
            let geo_vp = format!("asset/aeg/{grp}/{aeg}.geombnd.dcx");
            if let Ok((raw, _)) = vfs.read_file(&geo_vp) {
                let dec = if is_dcx(&raw) {
                    decompress_dcx(&raw, tc).ok().map(|(d, _)| d)
                } else {
                    Some(raw)
                };
                if let Some(bnd_bytes) = dec {
                    if let Ok(bnd) = Bnd4Archive::parse(&bnd_bytes) {
                        for f in &bnd.files {
                            if f.name.to_ascii_lowercase().ends_with(".tpf") || f.data.starts_with(b"TPF\0") {
                                if let Ok(entries) = parse_tpf(&f.data) {
                                    let chosen = entries
                                        .iter()
                                        .find(|e| e.name.to_ascii_lowercase() == stem_low)
                                        .or_else(|| entries.first());
                                    if let Some(entry) = chosen {
                                        if let Ok(tex) = decode_dds_to_rgba(&entry.dds_bytes, max_dim) {
                                            best_decoded = Some(tex);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if best_decoded.is_none() {
        let (grp, base_file) = extract_aet_group(albedo_stem)?;
        let candidates = [
            format!("asset/aet/{grp}/{base_file}_l.tpf.dcx"),
            format!("asset/aet/{grp}/{base_file}.tpf.dcx"),
        ];

        for vp in &candidates {
            let Ok((raw, _)) = vfs.read_file(vp) else {
                continue;
            };
            let Ok((dec, _)) = (if is_dcx(&raw) {
                decompress_dcx(&raw, tc)
            } else {
                Ok((raw, crate::dcx::DcxCodec::Dflt))
            }) else {
                continue;
            };
            let Ok(entries) = parse_tpf(&dec) else {
                continue;
            };
            // Pick the exact albedo `_a` / `_a_l` entry (avoid `_n` normal, `_r` roughness, `_1m` mask!)
            let chosen = entries
                .iter()
                .find(|e| {
                    let n = e.name.to_ascii_lowercase();
                    n.ends_with("_a") || n.ends_with("_a_l") || n.contains("_a_")
                })
                .or_else(|| {
                    entries.iter().find(|e| {
                        let n = e.name.to_ascii_lowercase();
                        !n.ends_with("_n")
                            && !n.ends_with("_n_l")
                            && !n.ends_with("_r")
                            && !n.ends_with("_r_l")
                            && !n.contains("_1m")
                            && !n.contains("_3m")
                    })
                })
                .or_else(|| entries.first());
            let Some(entry) = chosen else {
                continue;
            };
            if let Ok(tex) = decode_dds_to_rgba(&entry.dds_bytes, max_dim) {
                let good_res = tex.width >= 32 && tex.height >= 32;
                best_decoded = Some(tex);
                if good_res {
                    break;
                }
            }
        }
    }

    let decoded = best_decoded?;
    let use_png = force_alpha_png || decoded.has_alpha_cutout;

    if use_png {
        use image::ImageEncoder;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &decoded.rgba,
                decoded.width,
                decoded.height,
                image::ExtendedColorType::Rgba8,
            )
            .ok()?;
        Some(EncodedGlbTexture {
            bytes: png,
            mime_type: "image/png",
            has_alpha_cutout: decoded.has_alpha_cutout,
        })
    } else {
        // Opaque stone/grass/cliff/bark: JPEG Q82 is ~6x smaller & faster than PNG!
        let mut rgb = Vec::with_capacity((decoded.width * decoded.height * 3) as usize);
        for px in decoded.rgba.chunks_exact(4) {
            rgb.extend_from_slice(&px[0..3]);
        }
        let mut jpg = Cursor::new(Vec::new());
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 82);
        enc.encode(&rgb, decoded.width, decoded.height, image::ExtendedColorType::Rgb8)
            .ok()?;
        Some(EncodedGlbTexture {
            bytes: jpg.into_inner(),
            mime_type: "image/jpeg",
            has_alpha_cutout: false,
        })
    }
}

/// Realistic Elden Ring PBR fallback color/roughness when a material has no AET texture (e.g. SYSTEX_Dummy).
pub fn heuristic_pbr_for_material(name: &str, shader: &str) -> ([f32; 4], f32, f32, bool) {
    let s = format!("{} {}", name.to_ascii_lowercase(), shader.to_ascii_lowercase());
    if s.contains("grass") || s.contains("meadow") || s.contains("field_01_grass") || s.contains("moss") {
        ([0.27, 0.34, 0.19, 1.0], 0.0, 0.92, false)
    } else if s.contains("leaf") || s.contains("foliage") || s.contains("bush") || s.contains("tree") || s.contains("ivy") || s.contains("aeg801") {
        ([0.20, 0.30, 0.15, 1.0], 0.0, 0.88, true)
    } else if s.contains("beach") || s.contains("sand") || s.contains("dirt") || s.contains("soil") {
        ([0.42, 0.38, 0.30, 1.0], 0.0, 0.94, false)
    } else if s.contains("cliff") || s.contains("rock") || s.contains("crag") || s.contains("stone") || s.contains("fort") || s.contains("wall") || s.contains("castle") {
        ([0.38, 0.36, 0.33, 1.0], 0.02, 0.88, false)
    } else if s.contains("wood") || s.contains("plank") || s.contains("timber") || s.contains("bark") {
        ([0.31, 0.23, 0.16, 1.0], 0.0, 0.86, false)
    } else if s.contains("water") || s.contains("sea") || s.contains("ocean") {
        ([0.14, 0.24, 0.28, 0.85], 0.1, 0.22, false)
    } else if s.contains("iron") || s.contains("metal") || s.contains("steel") {
        ([0.28, 0.29, 0.31, 1.0], 0.72, 0.42, false)
    } else if s.contains("gold") || s.contains("brass") {
        ([0.62, 0.50, 0.26, 1.0], 0.80, 0.35, false)
    } else if s.contains("cloth") || s.contains("banner") || s.contains("flag") || s.contains("tent") {
        ([0.46, 0.22, 0.18, 1.0], 0.0, 0.85, true)
    } else {
        ([0.45, 0.43, 0.39, 1.0], 0.04, 0.85, false)
    }
}
