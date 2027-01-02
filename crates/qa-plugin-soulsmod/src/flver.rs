//! Pure-Rust FromSoftware `FLVER2` mesh parser, Wavefront `.obj` exporter, and
//! PBR material/UV/SpeedTree scene mesh extractor for QuickAgent Studio3D.
//!
//! Supports standard Elden Ring MapPiece / AEG / Weapon / Character FLVER2 meshes AND
//! SpeedTree `aeg801_*` vegetation/tree vertex buffers (`stream == 0` IEEE-754 `Half4` f16).

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::{
    bnd4::Bnd4Archive,
    dcx::{ExternalToolchain, clean_path_display, decompress_dcx, is_dcx},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlverExportReport {
    pub source_path: String,
    pub entry_name: String,
    pub output_obj_path: String,
    pub flver_version: String,
    pub mesh_count: usize,
    pub bone_count: usize,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
struct LayoutMember {
    stream: i32,
    struct_offset: usize,
    val_type: u32,
    semantic: u32,
    index: u32,
}

#[derive(Clone, Debug)]
struct MaterialInfo {
    name: String,
    mtd_path: String,
    texture_count: usize,
    texture_index: usize,
}

#[derive(Clone, Debug)]
struct TextureInfo {
    path: String,
    tex_type: String,
}

#[derive(Clone, Debug)]
struct VertexBufferInfo {
    layout_index: usize,
    vertex_size: usize,
    vertex_count: usize,
    buffer_offset: usize,
}

#[derive(Clone, Debug)]
struct FaceSetInfo {
    flags: u32,
    triangle_strip: bool,
    cull_backfaces: bool,
    index_count: usize,
    index_buffer_offset: usize,
    index_size: usize,
}

#[derive(Clone, Debug)]
struct MeshInfo {
    material_index: i32,
    default_bone_index: i32,
    face_set_indices: Vec<usize>,
    vertex_buffer_indices: Vec<usize>,
}

#[derive(Clone, Copy, Debug)]
struct BoneInfo {
    parent_index: i16,
    scale: [f32; 3],
}

/// Rich parsed FLVER2 submesh preserving PBR material/MTD metadata, UVs, and normals.
#[derive(Clone, Debug)]
pub struct Flver2Submesh {
    pub material_name: String,
    pub mtd_path: String,
    pub albedo_tex_hint: Option<String>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    pub is_speedtree: bool,
    pub cull_backfaces: bool,
}

/// Complete multi-material FLVER2 scene mesh (used by textured GLB Studio3D map builder).
#[derive(Clone, Debug)]
pub struct Flver2SceneMesh {
    pub version: u32,
    pub bone_count: usize,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub submeshes: Vec<Flver2Submesh>,
}

/// Lightweight parsed FLVER2 triangle mesh in memory (backwards-compatible helper).
#[derive(Clone, Debug)]
pub struct Flver2Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

fn r_u8(b: &[u8], o: usize) -> Result<u8> {
    b.get(o).copied().ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))
}
fn r_u16(b: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        b.get(o..o + 2).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_i16(b: &[u8], o: usize) -> Result<i16> {
    Ok(i16::from_le_bytes(
        b.get(o..o + 2).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_u32(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(o..o + 4).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_i32(b: &[u8], o: usize) -> Result<i32> {
    Ok(i32::from_le_bytes(
        b.get(o..o + 4).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_f32(b: &[u8], o: usize) -> Result<f32> {
    Ok(f32::from_le_bytes(
        b.get(o..o + 4).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) as u32) << 31;
    let exp = ((bits >> 10) & 0x1F) as i32;
    let frac = (bits & 0x3FF) as u32;
    if exp == 0 {
        if frac == 0 {
            f32::from_bits(sign)
        } else {
            let v = (frac as f32) * 2.0f32.powi(-24);
            if sign != 0 { -v } else { v }
        }
    } else if exp == 31 {
        f32::from_bits(sign | 0x7F80_0000 | (frac << 13))
    } else {
        f32::from_bits(sign | (((exp + 112) as u32) << 23) | (frac << 13))
    }
}

fn read_str(b: &[u8], off: usize, unicode: bool) -> String {
    if off == 0 || off >= b.len() {
        return String::new();
    }
    if unicode {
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
    } else {
        let end = b[off..]
            .iter()
            .position(|&c| c == 0)
            .map(|i| off + i)
            .unwrap_or(b.len());
        String::from_utf8_lossy(&b[off..end]).into_owned()
    }
}

fn is_valid_local_pos(p: [f32; 3]) -> bool {
    p[0].is_finite()
        && p[1].is_finite()
        && p[2].is_finite()
        && p[0].abs() <= 4_500.0
        && p[1].abs() <= 4_500.0
        && p[2].abs() <= 4_500.0
}

impl Flver2SceneMesh {
    /// Parse raw `FLVER2` binary at full LOD0 detail.
    pub fn parse(b: &[u8]) -> Result<Self> {
        Self::parse_with_lod(b, 0)
    }

    /// Parse raw `FLVER2` binary preferring `prefer_lod` (`0` = LOD0, `1` = LOD1, `2` = LOD2).
    /// Using `prefer_lod = 2` on open-world AEG assets cuts triangle count by 5x–7x while
    /// preserving silhouettes & UVs, letting entire Elden Ring castles load 1,000+ objects smoothly!
    pub fn parse_with_lod(b: &[u8], prefer_lod: u8) -> Result<Self> {
        if b.len() < 0x80 || &b[0..6] != b"FLVER\0" {
            bail!("Not a valid FLVER2 binary (missing FLVER\\0 magic)");
        }
        if &b[6..8] != b"L\0" {
            bail!("Only little-endian FLVER2 files are supported");
        }
        let version = r_u32(b, 0x08)?;
        let data_offset = r_i32(b, 0x0C)? as usize;
        let dummy_count = r_i32(b, 0x14)?.max(0) as usize;
        let material_count = r_i32(b, 0x18)?.max(0) as usize;
        let bone_count = r_i32(b, 0x1C)?.max(0) as usize;
        let mesh_count = r_i32(b, 0x20)?.max(0) as usize;
        let vb_count = r_i32(b, 0x24)?.max(0) as usize;
        let bbox_min = [r_f32(b, 0x28)?, r_f32(b, 0x2C)?, r_f32(b, 0x30)?];
        let bbox_max = [r_f32(b, 0x34)?, r_f32(b, 0x38)?, r_f32(b, 0x3C)?];
        let header_index_size = r_u8(b, 0x48)? as usize; // 16 or 32
        let unicode = r_u8(b, 0x49)? != 0;
        let face_set_count = r_i32(b, 0x50)?.max(0) as usize;
        let layout_count = r_i32(b, 0x54)?.max(0) as usize;
        let texture_count = r_i32(b, 0x58).unwrap_or(0).max(0) as usize;

        let mut cursor = 0x80usize;
        cursor = cursor.saturating_add(dummy_count * 64);

        // Materials (32B each)
        let mut materials = Vec::with_capacity(material_count);
        for i in 0..material_count {
            let base = cursor + i * 32;
            let name_off = r_i32(b, base).unwrap_or(0).max(0) as usize;
            let mtd_off = r_i32(b, base + 0x04).unwrap_or(0).max(0) as usize;
            let tex_cnt = r_i32(b, base + 0x08).unwrap_or(0).max(0) as usize;
            let tex_idx = r_i32(b, base + 0x0C).unwrap_or(0).max(0) as usize;
            let mut name = read_str(b, name_off, unicode);
            if name.trim().is_empty() {
                name = format!("mat_{i}");
            }
            let mtd_path = read_str(b, mtd_off, unicode);
            materials.push(MaterialInfo {
                name,
                mtd_path,
                texture_count: tex_cnt,
                texture_index: tex_idx,
            });
        }
        cursor = cursor.saturating_add(material_count * 32);

        // Bones (128B each): parentIndex @ +0x10 (i16), scale @ +0x24 ([f32; 3])
        // Needed for Maya centimeter-authored assets (e.g. aeg099_720 Rowa Berry bush with bone scale 0.01!)
        let mut bones = Vec::with_capacity(bone_count);
        for i in 0..bone_count {
            let base = cursor + i * 128;
            if base + 0x30 <= b.len() {
                let parent_index = r_i16(b, base + 0x10).unwrap_or(-1);
                let sx = r_f32(b, base + 0x24).unwrap_or(1.0);
                let sy = r_f32(b, base + 0x28).unwrap_or(1.0);
                let sz = r_f32(b, base + 0x2C).unwrap_or(1.0);
                let scale = [
                    if sx.is_finite() && sx.abs() > 1e-5 { sx } else { 1.0 },
                    if sy.is_finite() && sy.abs() > 1e-5 { sy } else { 1.0 },
                    if sz.is_finite() && sz.abs() > 1e-5 { sz } else { 1.0 },
                ];
                bones.push(BoneInfo { parent_index, scale });
            }
        }
        cursor = cursor.saturating_add(bone_count * 128);

        // Compute effective root scale from FLVER header bbox vs bone hierarchy
        let hdr_valid = bbox_min.iter().all(|v| v.is_finite())
            && bbox_max.iter().all(|v| v.is_finite())
            && (bbox_max[0] - bbox_min[0]).abs() < 4000.0
            && (bbox_max[1] - bbox_min[1]).abs() < 4000.0
            && (bbox_max[2] - bbox_min[2]).abs() < 4000.0;
        let hdr_diag = if hdr_valid {
            let dx = (bbox_max[0] - bbox_min[0]).max(0.0);
            let dy = (bbox_max[1] - bbox_min[1]).max(0.0);
            let dz = (bbox_max[2] - bbox_min[2]).max(0.0);
            (dx * dx + dy * dy + dz * dz).sqrt()
        } else {
            0.0
        };

        // Meshes (48B each)
        let mut meshes = Vec::with_capacity(mesh_count);
        for i in 0..mesh_count {
            let base = cursor + i * 48;
            let material_index = r_i32(b, base + 0x04)?;
            let default_bone_index = r_i32(b, base + 0x10).unwrap_or(-1);
            let fs_count = r_i32(b, base + 0x20)?.max(0) as usize;
            let fs_off = r_i32(b, base + 0x24)?.max(0) as usize;
            let m_vb_count = r_i32(b, base + 0x28)?.max(0) as usize;
            let m_vb_off = r_i32(b, base + 0x2C)?.max(0) as usize;
            let mut face_set_indices = Vec::with_capacity(fs_count);
            for k in 0..fs_count {
                face_set_indices.push(r_i32(b, fs_off + k * 4)?.max(0) as usize);
            }
            let mut vertex_buffer_indices = Vec::with_capacity(m_vb_count);
            for k in 0..m_vb_count {
                vertex_buffer_indices.push(r_i32(b, m_vb_off + k * 4)?.max(0) as usize);
            }
            meshes.push(MeshInfo {
                material_index,
                default_bone_index,
                face_set_indices,
                vertex_buffer_indices,
            });
        }
        cursor = cursor.saturating_add(mesh_count * 48);

        // FaceSets (32B each)
        let mut face_sets = Vec::with_capacity(face_set_count);
        for i in 0..face_set_count {
            let base = cursor + i * 32;
            let flags = r_u32(b, base)?;
            let triangle_strip = r_u8(b, base + 0x04)? != 0;
            let cull_backfaces = r_u8(b, base + 0x05)? != 0;
            let index_count = r_i32(b, base + 0x08)?.max(0) as usize;
            let index_buffer_offset = r_i32(b, base + 0x0C)?.max(0) as usize;
            let fs_index_size = r_i32(b, base + 0x18).unwrap_or(0).max(0) as usize;
            let index_size = if fs_index_size == 16 || fs_index_size == 32 {
                fs_index_size
            } else if header_index_size == 16 || header_index_size == 32 {
                header_index_size
            } else {
                16
            };
            face_sets.push(FaceSetInfo {
                flags,
                triangle_strip,
                cull_backfaces,
                index_count,
                index_buffer_offset,
                index_size,
            });
        }
        cursor = cursor.saturating_add(face_set_count * 32);

        // VertexBuffers (32B each)
        let mut vbs = Vec::with_capacity(vb_count);
        for i in 0..vb_count {
            let base = cursor + i * 32;
            let layout_index = r_i32(b, base + 0x04)?.max(0) as usize;
            let vertex_size = r_i32(b, base + 0x08)?.max(0) as usize;
            let vertex_count = r_i32(b, base + 0x0C)?.max(0) as usize;
            let buffer_offset = r_i32(b, base + 0x1C)?.max(0) as usize;
            vbs.push(VertexBufferInfo {
                layout_index,
                vertex_size,
                vertex_count,
                buffer_offset,
            });
        }
        cursor = cursor.saturating_add(vb_count * 32);

        // BufferLayouts (16B each)
        let mut layouts = Vec::with_capacity(layout_count);
        for i in 0..layout_count {
            let base = cursor + i * 16;
            let member_count = r_i32(b, base)?.max(0) as usize;
            let member_off = r_i32(b, base + 0x0C)?.max(0) as usize;
            let mut members = Vec::with_capacity(member_count);
            let mut calc_off = 0usize;
            for m in 0..member_count {
                let mb = member_off + m * 20;
                let stream = r_i32(b, mb).unwrap_or(0);
                let struct_offset_raw = r_i32(b, mb + 0x04).unwrap_or(-1);
                let val_type = r_u32(b, mb + 0x08)?;
                let semantic = r_u32(b, mb + 0x0C)?;
                let index = r_u32(b, mb + 0x10)?;
                let struct_offset = if struct_offset_raw >= 0 {
                    struct_offset_raw as usize
                } else {
                    calc_off
                };
                members.push(LayoutMember {
                    stream,
                    struct_offset,
                    val_type,
                    semantic,
                    index,
                });
                if stream == 0 {
                    calc_off = struct_offset + layout_type_size(val_type);
                }
            }
            layouts.push(members);
        }
        cursor = cursor.saturating_add(layout_count * 16);

        // Textures (32B each)
        let mut textures = Vec::with_capacity(texture_count);
        for i in 0..texture_count {
            let base = cursor + i * 32;
            if base + 8 > b.len() {
                break;
            }
            let path_off = r_i32(b, base).unwrap_or(0).max(0) as usize;
            let type_off = r_i32(b, base + 0x04).unwrap_or(0).max(0) as usize;
            textures.push(TextureInfo {
                path: read_str(b, path_off, unicode),
                tex_type: read_str(b, type_off, unicode),
            });
        }

        let uv_factor = if version >= 0x2000F { 2048.0f32 } else { 1024.0f32 };
        let mut submeshes = Vec::new();
        let mut seen_speedtree_mats: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut speedtree_lod0_done = false;

        for (mi, mesh) in meshes.iter().enumerate() {
            let mat_info_pre = materials.get(mesh.material_index.max(0) as usize);
            let mat_name_pre = mat_info_pre.map(|m| m.name.as_str()).unwrap_or("");
            let mat_low_pre = mat_name_pre.to_ascii_lowercase();
            if mat_low_pre.contains("billboard") {
                continue;
            }
            if mat_low_pre.starts_with("speedtree") {
                if speedtree_lod0_done {
                    continue;
                }
                if !seen_speedtree_mats.insert(mat_low_pre) {
                    // SpeedTree FLVER2s stack LOD0 -> LOD1 -> LOD2 -> Billboard; stop right at LOD1!
                    speedtree_lod0_done = true;
                    continue;
                }
            }
            let mut pos_list: Vec<[f32; 3]> = Vec::new();
            let mut norm_list: Vec<[f32; 3]> = Vec::new();
            let mut uv_list: Vec<[f32; 2]> = Vec::new();
            let mut is_speedtree = false;

            for &vbi in &mesh.vertex_buffer_indices {
                let Some(vb) = vbs.get(vbi) else { continue };
                if vb.vertex_size == 0 || vb.vertex_count == 0 {
                    continue;
                }
                let Some(layout) = layouts.get(vb.layout_index) else { continue };

                // Only inspect members that actually reside in stream 0 (ignore instanced stream 0x80000001!)
                let s0: Vec<&LayoutMember> = layout.iter().filter(|m| m.stream == 0).collect();

                if pos_list.is_empty() {
                    if let Some(pos_m) = s0.iter().find(|m| m.semantic == 0) {
                        pos_list.reserve(vb.vertex_count);
                        for vi in 0..vb.vertex_count {
                            let vo = data_offset
                                + vb.buffer_offset
                                + vi * vb.vertex_size
                                + pos_m.struct_offset;
                            let p = decode_position(b, vo, pos_m.val_type);
                            pos_list.push(p);
                        }
                    } else if let Some(st_m) = s0.iter().find(|m| m.struct_offset == 0 && (m.val_type == 0x2E || m.val_type == 0x03 || m.val_type == 0x02)) {
                        // SpeedTree vegetation/tree VB (e.g. aeg801_*):
                        // stream 0 off=0 is Half4 (0x2E) [x, y, z, w] or Float4 (0x03) [x, y, z, w],
                        // and off=8 (Half4) or off=16 (Float2) holds [u, v]!
                        is_speedtree = true;
                        pos_list.reserve(vb.vertex_count);
                        uv_list.reserve(vb.vertex_count);
                        for vi in 0..vb.vertex_count {
                            let vo = data_offset + vb.buffer_offset + vi * vb.vertex_size;
                            let p = decode_position(b, vo, st_m.val_type);
                            pos_list.push(p);
                            let uv = if st_m.val_type == 0x2E && vo + 12 <= b.len() {
                                let u = f16_to_f32(r_u16(b, vo + 8).unwrap_or(0));
                                let v = f16_to_f32(r_u16(b, vo + 10).unwrap_or(0));
                                if u.is_finite() && v.is_finite() { [u, v] } else { [0.0, 0.0] }
                            } else if st_m.val_type == 0x03 && vo + 24 <= b.len() {
                                let u = r_f32(b, vo + 16).unwrap_or(0.0);
                                let v = r_f32(b, vo + 20).unwrap_or(0.0);
                                if u.is_finite() && v.is_finite() { [u, v] } else { [0.0, 0.0] }
                            } else {
                                [0.0, 0.0]
                            };
                            uv_list.push(uv);
                        }
                    }
                }

                if norm_list.is_empty() {
                    if let Some(norm_m) = s0.iter().find(|m| m.semantic == 3) {
                        norm_list.reserve(vb.vertex_count);
                        for vi in 0..vb.vertex_count {
                            let vo = data_offset
                                + vb.buffer_offset
                                + vi * vb.vertex_size
                                + norm_m.struct_offset;
                            norm_list.push(decode_normal(b, vo, norm_m.val_type));
                        }
                    }
                }

                if uv_list.is_empty() {
                    if let Some(uv_m) = s0
                        .iter()
                        .find(|m| m.semantic == 5 && m.index == 0)
                        .or_else(|| s0.iter().find(|m| m.semantic == 5))
                    {
                        uv_list.reserve(vb.vertex_count);
                        for vi in 0..vb.vertex_count {
                            let vo = data_offset
                                + vb.buffer_offset
                                + vi * vb.vertex_size
                                + uv_m.struct_offset;
                            uv_list.push(decode_uv(b, vo, uv_m.val_type, uv_factor));
                        }
                    }
                }
            }

            if pos_list.is_empty() {
                continue;
            }
            // Apply bone hierarchy scale for centimeter-authored Maya assets (e.g. aeg099_720 Rowa Berry bush
            // has bone scale 0.01; without it a 1.4m bush becomes a 150m monster!)
            let mut bone_scale = [1.0f32; 3];
            let mut bi = mesh.default_bone_index;
            let mut hops = 0usize;
            while bi >= 0 && (bi as usize) < bones.len() && hops < 16 {
                let bn = bones[bi as usize];
                bone_scale[0] *= bn.scale[0];
                bone_scale[1] *= bn.scale[1];
                bone_scale[2] *= bn.scale[2];
                bi = bn.parent_index as i32;
                hops += 1;
            }
            // Fallback: if bone scale didn't normalize a centimeter-authored Maya asset (e.g. 100x hdr_bbox)
            // or any scaled rig whose vertices vastly exceed the FLVER header bbox, rescale to match hdr_bbox!
            if hdr_diag > 0.05 {
                let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
                for p in &pos_list {
                    if is_valid_local_pos(*p) {
                        for k in 0..3 {
                            lo[k] = lo[k].min(p[k] * bone_scale[k]);
                            hi[k] = hi[k].max(p[k] * bone_scale[k]);
                        }
                    }
                }
                if lo[0].is_finite() {
                    let dec_diag = ((hi[0] - lo[0]).powi(2)
                        + (hi[1] - lo[1]).powi(2)
                        + (hi[2] - lo[2]).powi(2))
                    .sqrt();
                    if dec_diag > hdr_diag * 4.0 {
                        let s = hdr_diag / dec_diag;
                        bone_scale[0] *= s;
                        bone_scale[1] *= s;
                        bone_scale[2] *= s;
                    }
                }
            }
            if (bone_scale[0] - 1.0).abs() > 1e-3
                || (bone_scale[1] - 1.0).abs() > 1e-3
                || (bone_scale[2] - 1.0).abs() > 1e-3
            {
                for p in &mut pos_list {
                    p[0] *= bone_scale[0];
                    p[1] *= bone_scale[1];
                    p[2] *= bone_scale[2];
                }
            }

            let v_count = pos_list.len();
            if uv_list.len() != v_count {
                uv_list = vec![[0.0, 0.0]; v_count];
            }
            if norm_list.len() != v_count {
                norm_list = vec![[0.0, 1.0, 0.0]; v_count];
            }

            // Pick FaceSets by LOD level (flags top byte: 0x00=LOD0, 0x01=LOD1, 0x02=LOD2; ignore 0x80=edge/motion!)
            let lod_candidates: &[u32] = match prefer_lod {
                2 => &[0x0200_0000, 0x0100_0000, 0x0000_0000],
                1 => &[0x0100_0000, 0x0000_0000, 0x0200_0000],
                _ => &[0x0000_0000, 0x0100_0000, 0x0200_0000],
            };
            let mut chosen_fs: Vec<&FaceSetInfo> = Vec::new();
            for &want_flag in lod_candidates {
                chosen_fs = mesh
                    .face_set_indices
                    .iter()
                    .filter_map(|&idx| face_sets.get(idx))
                    .filter(|fs| fs.flags == want_flag && fs.index_count >= 3)
                    .collect();
                if !chosen_fs.is_empty() {
                    break;
                }
            }
            if chosen_fs.is_empty() {
                if let Some(first) = mesh
                    .face_set_indices
                    .iter()
                    .filter_map(|&idx| face_sets.get(idx))
                    .find(|fs| (fs.flags & 0x8000_0000) == 0 && fs.index_count >= 3)
                {
                    chosen_fs.push(first);
                }
            }
            if chosen_fs.is_empty() {
                continue;
            }

            let cull_backfaces = chosen_fs.iter().all(|fs| fs.cull_backfaces);
            let mut triangles: Vec<[u32; 3]> = Vec::new();
            let has_explicit_normals = !is_speedtree;
            for fs in chosen_fs {
                let indices = read_indices(
                    b,
                    data_offset + fs.index_buffer_offset,
                    fs.index_count,
                    fs.index_size,
                );
                for [a, b_i, c] in
                    triangulate(&indices, fs.triangle_strip, fs.index_size, v_count, fs.cull_backfaces)
                {
                    if is_valid_local_pos(pos_list[a])
                        && is_valid_local_pos(pos_list[b_i])
                        && is_valid_local_pos(pos_list[c])
                    {
                        // Convert DirectX/FromSoftware CW winding -> glTF 2.0/WGPU CCW winding!
                        // When explicit vertex normals exist, align triangle winding with the vertex normal
                        // so WGPU's doubleSided fragment shader NEVER negates sunlit ground/wall normals!
                        let mut tri = [a as u32, c as u32, b_i as u32];
                        if has_explicit_normals {
                            let p0 = pos_list[tri[0] as usize];
                            let p1 = pos_list[tri[1] as usize];
                            let p2 = pos_list[tri[2] as usize];
                            let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                            let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
                            let gx = e1[1] * e2[2] - e1[2] * e2[1];
                            let gy = e1[2] * e2[0] - e1[0] * e2[2];
                            let gz = e1[0] * e2[1] - e1[1] * e2[0];
                            let n0 = norm_list[tri[0] as usize];
                            let n1 = norm_list[tri[1] as usize];
                            let n2 = norm_list[tri[2] as usize];
                            let dot = gx * (n0[0] + n1[0] + n2[0])
                                + gy * (n0[1] + n1[1] + n2[1])
                                + gz * (n0[2] + n1[2] + n2[2]);
                            if dot < 0.0 {
                                tri.swap(1, 2);
                            }
                        }
                        triangles.push(tri);
                    }
                }
            }
            if triangles.is_empty() {
                continue;
            }

            // Compute smooth vertex normals for SpeedTree / meshes lacking normal channel
            if is_speedtree {
                let mut acc = vec![[0.0f32; 3]; v_count];
                for &[i0, i1, i2] in &triangles {
                    let p0 = pos_list[i0 as usize];
                    let p1 = pos_list[i1 as usize];
                    let p2 = pos_list[i2 as usize];
                    let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                    let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
                    let nx = e1[1] * e2[2] - e1[2] * e2[1];
                    let ny = e1[2] * e2[0] - e1[0] * e2[2];
                    let nz = e1[0] * e2[1] - e1[1] * e2[0];
                    for idx in [i0 as usize, i1 as usize, i2 as usize] {
                        acc[idx][0] += nx;
                        acc[idx][1] += ny;
                        acc[idx][2] += nz;
                    }
                }
                for (i, n) in acc.into_iter().enumerate() {
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    norm_list[i] = if len > 1e-6 {
                        [n[0] / len, n[1] / len, n[2] / len]
                    } else {
                        [0.0, 1.0, 0.0]
                    };
                }
            }

            let mat_info = materials.get(mesh.material_index.max(0) as usize);
            let material_name = mat_info
                .map(|m| m.name.clone())
                .unwrap_or_else(|| format!("mesh_{mi}"));
            let mtd_path = mat_info.map(|m| m.mtd_path.clone()).unwrap_or_default();

            let mut albedo_tex_hint = None;
            if let Some(m) = mat_info {
                let end = (m.texture_index + m.texture_count).min(textures.len());
                for t in &textures[m.texture_index.min(end)..end] {
                    if t.path.trim().is_empty() {
                        continue;
                    }
                    let tt = t.tex_type.to_ascii_lowercase();
                    let tp = t.path.to_ascii_lowercase();
                    if tt.contains("albedo")
                        || tt.contains("diffuse")
                        || tp.contains("_a.")
                        || tp.ends_with("_a")
                    {
                        albedo_tex_hint = Some(t.path.clone());
                        break;
                    }
                }
            }

            submeshes.push(Flver2Submesh {
                material_name,
                mtd_path,
                albedo_tex_hint,
                positions: pos_list,
                normals: norm_list,
                uvs: uv_list,
                triangles,
                is_speedtree,
                cull_backfaces,
            });
        }

        if submeshes.is_empty() {
            bail!(
                "该容器中的 FLVER 仅含骨架/空节点（{mesh_count} 个网格，如玩家 c0000.chrbnd）；请打开 parts/*.partsbnd.dcx（武器/护甲）或 Boss chr/c2xxx.chrbnd.dcx 预览 3D 模型"
            );
        }

        Ok(Self {
            version,
            bone_count,
            bbox_min,
            bbox_max,
            submeshes,
        })
    }

    pub fn bbox_diagonal(&self) -> f32 {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for sm in &self.submeshes {
            for &[i0, i1, i2] in &sm.triangles {
                for idx in [i0 as usize, i1 as usize, i2 as usize] {
                    let v = sm.positions[idx];
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                    }
                }
            }
        }
        if !lo[0].is_finite() {
            return 0.0;
        }
        let dx = hi[0] - lo[0];
        let dy = hi[1] - lo[1];
        let dz = hi[2] - lo[2];
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    pub fn total_triangles(&self) -> usize {
        self.submeshes.iter().map(|s| s.triangles.len()).sum()
    }
}

/// Convert raw `FLVER2` bytes into Wavefront `.obj` text + summary statistics.
pub fn flver2_to_obj(
    b: &[u8],
    source_path: &str,
    entry_name: &str,
    output_obj_path: &str,
) -> Result<(String, FlverExportReport)> {
    let scene = Flver2SceneMesh::parse(b)?;
    let mut obj = String::with_capacity(256 * 1024);
    obj.push_str(&format!(
        "# Extracted by QuickAgent SoulsMod Studio (FLVER2 v0x{:X})\n# Source: {entry_name}\n",
        scene.version
    ));

    let mut total_verts = 0usize;
    let mut total_tris = 0usize;
    let mut base_v_index = 1usize;

    for (mi, sm) in scene.submeshes.iter().enumerate() {
        let clean: String = sm
            .material_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        obj.push_str(&format!("\no mesh_{mi}_{clean}\n"));
        for &[x, y, z] in &sm.positions {
            let [x, y, z] = if is_valid_local_pos([x, y, z]) {
                [x, y, z]
            } else {
                [0.0, 0.0, 0.0]
            };
            obj.push_str(&format!("v {x:.5} {y:.5} {z:.5}\n"));
        }
        for &[u, v] in &sm.uvs {
            obj.push_str(&format!("vt {u:.5} {:.5}\n", 1.0 - v));
        }
        for &[nx, ny, nz] in &sm.normals {
            obj.push_str(&format!("vn {nx:.4} {ny:.4} {nz:.4}\n"));
        }
        for &[i0, i1, i2] in &sm.triangles {
            let a = base_v_index + i0 as usize;
            let b_i = base_v_index + i1 as usize;
            let c = base_v_index + i2 as usize;
            obj.push_str(&format!("f {a}/{a}/{a} {b_i}/{b_i}/{b_i} {c}/{c}/{c}\n"));
            total_tris += 1;
        }
        total_verts += sm.positions.len();
        base_v_index += sm.positions.len();
    }

    let report = FlverExportReport {
        source_path: source_path.to_owned(),
        entry_name: entry_name.to_owned(),
        output_obj_path: output_obj_path.to_owned(),
        flver_version: format!("0x{:X}", scene.version),
        mesh_count: scene.submeshes.len(),
        bone_count: scene.bone_count,
        vertex_count: total_verts,
        triangle_count: total_tris,
        bbox_min: scene.bbox_min,
        bbox_max: scene.bbox_max,
    };
    Ok((obj, report))
}

fn layout_type_size(val_type: u32) -> usize {
    match val_type {
        0x01 => 8,  // Float2
        0x02 => 12, // Float3
        0x03 => 16, // Float4
        0x10 | 0x11 | 0x12 | 0x13 | 0x15 | 0x1A | 0x2D => 4,
        0x16 | 0x18 | 0x2E => 8,
        0x17 => 16,
        _ => 4,
    }
}

fn decode_position(b: &[u8], off: usize, val_type: u32) -> [f32; 3] {
    match val_type {
        0x02 | 0x03 if off + 12 <= b.len() => [
            r_f32(b, off).unwrap_or(0.0),
            r_f32(b, off + 4).unwrap_or(0.0),
            r_f32(b, off + 8).unwrap_or(0.0),
        ],
        // Half4 (IEEE-754 float16 x 4, used by Elden Ring SpeedTree aeg801_* trees!)
        0x2E if off + 6 <= b.len() => [
            f16_to_f32(r_u16(b, off).unwrap_or(0)),
            f16_to_f32(r_u16(b, off + 2).unwrap_or(0)),
            f16_to_f32(r_u16(b, off + 4).unwrap_or(0)),
        ],
        _ => [0.0, 0.0, 0.0],
    }
}

fn decode_normal(b: &[u8], off: usize, val_type: u32) -> [f32; 3] {
    match val_type {
        0x02 | 0x03 if off + 12 <= b.len() => [
            r_f32(b, off).unwrap_or(0.0),
            r_f32(b, off + 4).unwrap_or(1.0),
            r_f32(b, off + 8).unwrap_or(0.0),
        ],
        // Byte4B / Byte4C (0..255 mapped to -1..1)
        0x11 | 0x13 if off + 4 <= b.len() => {
            let nx = (b[off] as f32 - 127.0) / 127.0;
            let ny = (b[off + 1] as f32 - 127.0) / 127.0;
            let nz = (b[off + 2] as f32 - 127.0) / 127.0;
            let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
            [nx / len, ny / len, nz / len]
        }
        // Short4toFloat4A / B
        0x1A | 0x2E if off + 6 <= b.len() => {
            let nx = r_i16(b, off).unwrap_or(0) as f32 / 32767.0;
            let ny = r_i16(b, off + 2).unwrap_or(32767) as f32 / 32767.0;
            let nz = r_i16(b, off + 4).unwrap_or(0) as f32 / 32767.0;
            let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
            [nx / len, ny / len, nz / len]
        }
        _ => [0.0, 1.0, 0.0],
    }
}

fn decode_uv(b: &[u8], off: usize, val_type: u32, factor: f32) -> [f32; 2] {
    match val_type {
        0x01 | 0x02 | 0x03 if off + 8 <= b.len() => [
            r_f32(b, off).unwrap_or(0.0),
            r_f32(b, off + 4).unwrap_or(0.0),
        ],
        // UV (2x i16) or UVPair (4x i16)
        0x15 | 0x16 if off + 4 <= b.len() => [
            r_i16(b, off).unwrap_or(0) as f32 / factor,
            r_i16(b, off + 2).unwrap_or(0) as f32 / factor,
        ],
        // Half4 UV
        0x2E if off + 4 <= b.len() => [
            f16_to_f32(r_u16(b, off).unwrap_or(0)),
            f16_to_f32(r_u16(b, off + 2).unwrap_or(0)),
        ],
        _ => [0.0, 0.0],
    }
}

fn read_indices(b: &[u8], off: usize, count: usize, index_size: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(count);
    if index_size == 32 {
        for i in 0..count {
            let p = off + i * 4;
            if p + 4 <= b.len() {
                out.push(r_u32(b, p).unwrap_or(0));
            }
        }
    } else {
        for i in 0..count {
            let p = off + i * 2;
            if p + 2 <= b.len() {
                out.push(r_u16(b, p).unwrap_or(0) as u32);
            }
        }
    }
    out
}

fn triangulate(
    indices: &[u32],
    triangle_strip: bool,
    index_size: usize,
    v_count: usize,
    _cull: bool,
) -> Vec<[usize; 3]> {
    let restart = if index_size == 32 { u32::MAX } else { 0xFFFF };
    let mut tris = Vec::new();
    if !triangle_strip {
        for chunk in indices.chunks_exact(3) {
            let (a, b, c) = (chunk[0] as usize, chunk[1] as usize, chunk[2] as usize);
            if a < v_count && b < v_count && c < v_count && a != b && b != c && a != c {
                tris.push([a, b, c]);
            }
        }
    } else {
        let mut flip = false;
        let mut i = 0;
        while i + 2 < indices.len() {
            let (i0, i1, i2) = (indices[i], indices[i + 1], indices[i + 2]);
            if i0 == restart || i1 == restart || i2 == restart {
                flip = false;
                i += 1;
                continue;
            }
            let (a, b, c) = (i0 as usize, i1 as usize, i2 as usize);
            if a < v_count && b < v_count && c < v_count && a != b && b != c && a != c {
                if flip {
                    tris.push([a, c, b]);
                } else {
                    tris.push([a, b, c]);
                }
            }
            flip = !flip;
            i += 1;
        }
    }
    tris
}

/// Extract a FLVER2 mesh from either a raw `.flver` / `.flver.dcx` or a BND4 container
/// (`.partsbnd.dcx`, `.chrbnd.dcx`, `.mapbnd.dcx`) and write an `.obj` file ready for Studio3D!
pub fn extract_flver_to_obj(
    src_path: &Path,
    entry_index: Option<usize>,
    out_obj_path: &Path,
    tc: &ExternalToolchain,
) -> Result<FlverExportReport> {
    let raw = std::fs::read(src_path)
        .with_context(|| format!("failed to read {}", src_path.display()))?;
    let bytes = if is_dcx(&raw) {
        decompress_dcx(&raw, tc)?.0
    } else {
        raw
    };

    let (flver_bytes, entry_name) = if bytes.starts_with(b"FLVER\0") {
        let nm = src_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("model.flver")
            .to_owned();
        (bytes, nm)
    } else if bytes.starts_with(b"BND4") {
        let bnd = Bnd4Archive::parse(&bytes)?;
        let flver_entries: Vec<(usize, &crate::bnd4::Bnd4Entry)> = bnd
            .files
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.name.to_ascii_lowercase().ends_with(".flver")
                    || e.data.starts_with(b"FLVER\0")
            })
            .collect();
        if flver_entries.is_empty() {
            bail!(
                "Container '{}' does not contain any FLVER2 mesh entries",
                src_path.display()
            );
        }
        let chosen = if let Some(idx) = entry_index {
            flver_entries
                .iter()
                .find(|(i, _)| *i == idx)
                .map(|(_, e)| *e)
                .or_else(|| flver_entries.get(idx).map(|(_, e)| *e))
                .ok_or_else(|| anyhow!("FLVER entry index {idx} not found"))?
        } else {
            flver_entries
                .iter()
                .max_by_key(|(_, e)| e.data.len())
                .unwrap()
                .1
        };
        let inner = if is_dcx(&chosen.data) {
            decompress_dcx(&chosen.data, tc)?.0
        } else {
            chosen.data.clone()
        };
        (inner, chosen.name.clone())
    } else {
        bail!(
            "Unsupported file '{}': expected .flver, .partsbnd.dcx, or .chrbnd.dcx",
            src_path.display()
        );
    };

    if let Some(parent) = out_obj_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let out_clean = clean_path_display(out_obj_path);
    let src_clean = clean_path_display(src_path);
    let (obj_text, report) = flver2_to_obj(&flver_bytes, &src_clean, &entry_name, &out_clean)?;
    std::fs::write(out_obj_path, obj_text)?;
    Ok(report)
}

impl Flver2Mesh {
    pub fn parse(flver_bytes: &[u8]) -> Result<Self> {
        let scene = Flver2SceneMesh::parse(flver_bytes)?;
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for sm in scene.submeshes {
            let base = vertices.len() as u32;
            vertices.extend_from_slice(&sm.positions);
            for [a, b, c] in sm.triangles {
                triangles.push([base + a, base + b, base + c]);
            }
        }
        Ok(Self {
            vertices,
            triangles,
        })
    }
}
