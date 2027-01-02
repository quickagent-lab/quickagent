//! Pure-Rust Studio3D `.glb`/`.obj` → Elden Ring Native `FLVER2 (v0x2001A)` + `TPF` (`DXT1 DDS`)
//! + `BND4 (Ext=4)` `.geombnd.dcx` + `regulation.bin` (`AssetEnvironmentGeometryParam`) + `.msb.dcx`
//! One-Click Custom Model Compiler & Map Injector!
//!
//! Turns any custom 3D model authored in QuickAgent Studio3D (or imported `.glb`/`.obj`) into
//! a native FromSoftware `AEG` static environment asset and injects it directly into any Elden Ring
//! map at exact 1:1 world coordinates (or reverse-mapped from the Studio3D viewport sidecar!).

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    bhd5::EldenVfs,
    bnd4::{Bnd4Archive, Bnd4Entry},
    dcx::{DcxCodec, ExternalToolchain, clean_path_display, compress_dcx},
    msb_writer::{canonical_aeg_model_name, place_asset_in_map_vfs},
    regulation::{ParamRow, RegulationFile},
};

#[derive(Clone, Debug)]
pub struct CustomMeshPrimitive {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    pub base_color: [f32; 4],
    pub albedo_rgba: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InjectCustomModelReport {
    pub asset_id: String,
    pub asset_param_row_id: i64,
    pub geombnd_path: String,
    pub geombnd_bytes: usize,
    pub collision_hkx_path: Option<String>,
    pub regulation_updated: bool,
    pub regulation_path: Option<String>,
    pub map_id: String,
    pub part_name: String,
    pub written_msb_path: String,
    pub mesh_count: usize,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub texture_count: usize,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

/// Parse an AEG asset identifier like `"AEG099_901"` or `"aeg099_901"` into:
/// `(canonical_upper, lower, group_lower, param_row_id)`.
pub fn parse_aeg_asset_id(raw: &str) -> Result<(String, String, String, i64)> {
    let up = canonical_aeg_model_name(raw);
    let low = up.to_ascii_lowercase();
    let rest = low
        .strip_prefix("aeg")
        .ok_or_else(|| anyhow!("资产 ID `{raw}` 必须符合 AEGxxx_yyy 格式（如 AEG099_901）"))?;
    let mut parts = rest.split('_');
    let grp_str = parts
        .next()
        .ok_or_else(|| anyhow!("资产 ID `{raw}` 缺少分组号"))?;
    let sub_str = parts
        .next()
        .ok_or_else(|| anyhow!("资产 ID `{raw}` 缺少子编号（需如 AEG099_901）"))?;
    let grp_num: i64 = grp_str
        .parse()
        .with_context(|| format!("资产分组号 `{grp_str}` 不是数字"))?;
    let sub_num: i64 = sub_str
        .parse()
        .with_context(|| format!("资产子编号 `{sub_str}` 不是数字"))?;
    let canon_low = format!("aeg{grp_num:03}_{sub_num:03}");
    let canon_up = canon_low.to_ascii_uppercase();
    let grp_low = format!("aeg{grp_num:03}");
    let row_id = grp_num * 1000 + sub_num;
    Ok((canon_up, canon_low, grp_low, row_id))
}

// =========================================================================
// 1. Load Custom Studio3D Model (.glb or .obj)
// =========================================================================

fn mat4_identity() -> [[f32; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn mat4_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] = a[0][r] * b[c][0]
                + a[1][r] * b[c][1]
                + a[2][r] * b[c][2]
                + a[3][r] * b[c][3];
        }
    }
    out
}

fn mat4_from_trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> [[f32; 4]; 4] {
    let [x, y, z, w] = q;
    let x2 = x + x;
    let y2 = y + y;
    let z2 = z + z;
    let xx = x * x2;
    let xy = x * y2;
    let xz = x * z2;
    let yy = y * y2;
    let yz = y * z2;
    let zz = z * z2;
    let wx = w * x2;
    let wy = w * y2;
    let wz = w * z2;
    [
        [(1.0 - (yy + zz)) * s[0], (xy + wz) * s[0], (xz - wy) * s[0], 0.0],
        [(xy - wz) * s[1], (1.0 - (xx + zz)) * s[1], (yz + wx) * s[1], 0.0],
        [(xz + wy) * s[2], (yz - wx) * s[2], (1.0 - (xx + yy)) * s[2], 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

fn mat4_transform_pt(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + m[3][0],
        m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + m[3][1],
        m[0][2] * p[0] + m[1][2] * p[1] + m[2][2] * p[2] + m[3][2],
    ]
}

fn mat4_transform_dir(m: &[[f32; 4]; 4], n: [f32; 3]) -> [f32; 3] {
    let v = [
        m[0][0] * n[0] + m[1][0] * n[1] + m[2][0] * n[2],
        m[0][1] * n[0] + m[1][1] * n[1] + m[2][1] * n[2],
        m[0][2] * n[0] + m[1][2] * n[1] + m[2][2] * n[2],
    ];
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-6 && len.is_finite() {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn glb_read_accessor_slice<'a>(
    doc: &Value,
    bin: &'a [u8],
    acc_idx: usize,
) -> Option<(&'a [u8], usize, usize, usize, u32)> {
    let acc = doc["accessors"].as_array()?.get(acc_idx)?;
    let bv_idx = acc["bufferView"].as_u64()? as usize;
    let bv = doc["bufferViews"].as_array()?.get(bv_idx)?;
    let bv_off = bv["byteOffset"].as_u64().unwrap_or(0) as usize;
    let acc_off = acc["byteOffset"].as_u64().unwrap_or(0) as usize;
    let count = acc["count"].as_u64()? as usize;
    let comp_type = acc["componentType"].as_u64()? as u32;
    let comp_sz = match comp_type {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => return None,
    };
    let elem_cnt = match acc["type"].as_str()? {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        _ => return None,
    };
    let default_stride = comp_sz * elem_cnt;
    let stride = bv["byteStride"].as_u64().unwrap_or(default_stride as u64) as usize;
    let start = bv_off + acc_off;
    if start >= bin.len() {
        return None;
    }
    Some((&bin[start..], count, stride.max(default_stride), elem_cnt, comp_type))
}

fn load_glb_primitives(path: &Path) -> Result<Vec<CustomMeshPrimitive>> {
    let raw = fs::read(path).with_context(|| format!("读取 GLB 失败: {}", clean_path_display(path)))?;
    if raw.len() < 20 || &raw[0..4] != b"glTF" {
        bail!("非有效 GLB 文件（缺少 glTF 魔数）");
    }
    let json_len = u32::from_le_bytes(raw[12..16].try_into()?) as usize;
    if 20 + json_len > raw.len() {
        bail!("GLB JSON chunk 越界");
    }
    let doc: Value = serde_json::from_slice(&raw[20..20 + json_len])?;
    let bin_hdr = 20 + json_len;
    let bin: &[u8] = if bin_hdr + 8 <= raw.len() {
        let blen = u32::from_le_bytes(raw[bin_hdr..bin_hdr + 4].try_into()?) as usize;
        &raw[bin_hdr + 8..(bin_hdr + 8 + blen).min(raw.len())]
    } else {
        &[]
    };

    // Pre-decode embedded images
    let mut decoded_images: Vec<Option<(u32, u32, Vec<u8>)>> = Vec::new();
    if let Some(imgs) = doc["images"].as_array() {
        for img in imgs {
            let mut decoded = None;
            if let Some(bv_idx) = img["bufferView"].as_u64() {
                if let Some(bv) = doc["bufferViews"].as_array().and_then(|a| a.get(bv_idx as usize)) {
                    let off = bv["byteOffset"].as_u64().unwrap_or(0) as usize;
                    let len = bv["byteLength"].as_u64().unwrap_or(0) as usize;
                    if off + len <= bin.len() {
                        if let Ok(im) = image::load_from_memory(&bin[off..off + len]) {
                            let rgba = im.to_rgba8();
                            decoded = Some((rgba.width(), rgba.height(), rgba.into_raw()));
                        }
                    }
                }
            }
            decoded_images.push(decoded);
        }
    }

    // Walk scene node hierarchy to compute world transforms for each node
    let nodes = doc["nodes"].as_array().cloned().unwrap_or_default();
    let mut world_mats = vec![mat4_identity(); nodes.len()];
    let mut has_parent = vec![false; nodes.len()];
    for n in &nodes {
        if let Some(ch) = n["children"].as_array() {
            for c in ch {
                if let Some(ci) = c.as_u64() {
                    if (ci as usize) < has_parent.len() {
                        has_parent[ci as usize] = true;
                    }
                }
            }
        }
    }

    fn node_local_mat(n: &Value) -> [[f32; 4]; 4] {
        if let Some(arr) = n["matrix"].as_array() {
            if arr.len() == 16 {
                let mut m = [[0.0f32; 4]; 4];
                for c in 0..4 {
                    for r in 0..4 {
                        m[c][r] = arr[c * 4 + r].as_f64().unwrap_or(0.0) as f32;
                    }
                }
                return m;
            }
        }
        let t = n["translation"]
            .as_array()
            .filter(|a| a.len() >= 3)
            .map(|a| {
                [
                    a[0].as_f64().unwrap_or(0.0) as f32,
                    a[1].as_f64().unwrap_or(0.0) as f32,
                    a[2].as_f64().unwrap_or(0.0) as f32,
                ]
            })
            .unwrap_or([0.0, 0.0, 0.0]);
        let r = n["rotation"]
            .as_array()
            .filter(|a| a.len() >= 4)
            .map(|a| {
                [
                    a[0].as_f64().unwrap_or(0.0) as f32,
                    a[1].as_f64().unwrap_or(0.0) as f32,
                    a[2].as_f64().unwrap_or(0.0) as f32,
                    a[3].as_f64().unwrap_or(1.0) as f32,
                ]
            })
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let s = n["scale"]
            .as_array()
            .filter(|a| a.len() >= 3)
            .map(|a| {
                [
                    a[0].as_f64().unwrap_or(1.0) as f32,
                    a[1].as_f64().unwrap_or(1.0) as f32,
                    a[2].as_f64().unwrap_or(1.0) as f32,
                ]
            })
            .unwrap_or([1.0, 1.0, 1.0]);
        mat4_from_trs(t, r, s)
    }

    fn visit_node(
        idx: usize,
        parent: [[f32; 4]; 4],
        nodes: &[Value],
        world_mats: &mut [[[f32; 4]; 4]],
    ) {
        if idx >= nodes.len() {
            return;
        }
        let wm = mat4_mul(parent, node_local_mat(&nodes[idx]));
        world_mats[idx] = wm;
        if let Some(ch) = nodes[idx]["children"].as_array() {
            for c in ch {
                if let Some(ci) = c.as_u64() {
                    visit_node(ci as usize, wm, nodes, world_mats);
                }
            }
        }
    }

    for i in 0..nodes.len() {
        if !has_parent[i] {
            visit_node(i, mat4_identity(), &nodes, &mut world_mats);
        }
    }

    let meshes = doc["meshes"].as_array().cloned().unwrap_or_default();
    let materials = doc["materials"].as_array().cloned().unwrap_or_default();
    let textures = doc["textures"].as_array().cloned().unwrap_or_default();

    let mut out = Vec::new();
    let mut emit_mesh = |mesh_idx: usize, wm: [[f32; 4]; 4], node_name: &str| {
        let Some(mesh) = meshes.get(mesh_idx) else { return };
        let Some(prims) = mesh["primitives"].as_array() else { return };
        for (pi, prim) in prims.iter().enumerate() {
            let attrs = &prim["attributes"];
            let Some(pos_acc) = attrs["POSITION"].as_u64() else { continue };
            let Some((pbytes, pcnt, pstride, _, 5126)) =
                glb_read_accessor_slice(&doc, bin, pos_acc as usize)
            else {
                continue;
            };
            let mut positions = Vec::with_capacity(pcnt);
            for i in 0..pcnt {
                let o = i * pstride;
                if o + 12 > pbytes.len() {
                    break;
                }
                let p = [
                    f32::from_le_bytes(pbytes[o..o + 4].try_into().unwrap()),
                    f32::from_le_bytes(pbytes[o + 4..o + 8].try_into().unwrap()),
                    f32::from_le_bytes(pbytes[o + 8..o + 12].try_into().unwrap()),
                ];
                positions.push(mat4_transform_pt(&wm, p));
            }
            if positions.is_empty() {
                continue;
            }

            let mut normals = Vec::with_capacity(positions.len());
            if let Some(n_acc) = attrs["NORMAL"].as_u64() {
                if let Some((nbytes, ncnt, nstride, _, 5126)) =
                    glb_read_accessor_slice(&doc, bin, n_acc as usize)
                {
                    for i in 0..ncnt.min(positions.len()) {
                        let o = i * nstride;
                        if o + 12 <= nbytes.len() {
                            let n = [
                                f32::from_le_bytes(nbytes[o..o + 4].try_into().unwrap()),
                                f32::from_le_bytes(nbytes[o + 4..o + 8].try_into().unwrap()),
                                f32::from_le_bytes(nbytes[o + 8..o + 12].try_into().unwrap()),
                            ];
                            normals.push(mat4_transform_dir(&wm, n));
                        }
                    }
                }
            }

            let mut uvs = Vec::with_capacity(positions.len());
            if let Some(uv_acc) = attrs["TEXCOORD_0"].as_u64() {
                if let Some((ubytes, ucnt, ustride, _, 5126)) =
                    glb_read_accessor_slice(&doc, bin, uv_acc as usize)
                {
                    for i in 0..ucnt.min(positions.len()) {
                        let o = i * ustride;
                        if o + 8 <= ubytes.len() {
                            let u = f32::from_le_bytes(ubytes[o..o + 4].try_into().unwrap());
                            let v = f32::from_le_bytes(ubytes[o + 4..o + 8].try_into().unwrap());
                            uvs.push([u, v]);
                        }
                    }
                }
            }

            let mut indices = Vec::new();
            if let Some(idx_acc) = prim["indices"].as_u64() {
                if let Some((ibytes, icnt, istride, _, ctype)) =
                    glb_read_accessor_slice(&doc, bin, idx_acc as usize)
                {
                    for i in 0..icnt {
                        let o = i * istride;
                        let val = match ctype {
                            5121 if o + 1 <= ibytes.len() => ibytes[o] as u32,
                            5123 if o + 2 <= ibytes.len() => {
                                u16::from_le_bytes(ibytes[o..o + 2].try_into().unwrap()) as u32
                            }
                            5125 if o + 4 <= ibytes.len() => {
                                u32::from_le_bytes(ibytes[o..o + 4].try_into().unwrap())
                            }
                            _ => continue,
                        };
                        indices.push(val);
                    }
                }
            } else {
                indices.extend(0..positions.len() as u32);
            }

            let mut triangles = Vec::with_capacity(indices.len() / 3);
            for tri in indices.chunks_exact(3) {
                if (tri[0] as usize) < positions.len()
                    && (tri[1] as usize) < positions.len()
                    && (tri[2] as usize) < positions.len()
                {
                    triangles.push([tri[0], tri[1], tri[2]]);
                }
            }
            if triangles.is_empty() {
                continue;
            }

            let mut base_color = [0.76f32, 0.72, 0.65, 1.0];
            let mut albedo_rgba = None;
            if let Some(mi) = prim["material"].as_u64() {
                if let Some(mat) = materials.get(mi as usize) {
                    let pbr = &mat["pbrMetallicRoughness"];
                    if let Some(bcf) = pbr["baseColorFactor"].as_array() {
                        if bcf.len() >= 3 {
                            base_color = [
                                bcf[0].as_f64().unwrap_or(0.8) as f32,
                                bcf[1].as_f64().unwrap_or(0.8) as f32,
                                bcf[2].as_f64().unwrap_or(0.8) as f32,
                                bcf.get(3).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                            ];
                        }
                    }
                    if let Some(ti) = pbr["baseColorTexture"]["index"].as_u64() {
                        if let Some(src_i) = textures
                            .get(ti as usize)
                            .and_then(|t| t["source"].as_u64())
                        {
                            if let Some(Some(img)) = decoded_images.get(src_i as usize) {
                                albedo_rgba = Some(img.clone());
                            }
                        }
                    }
                }
            }

            out.push(CustomMeshPrimitive {
                name: format!("{node_name}_{pi}"),
                positions,
                normals,
                uvs,
                triangles,
                base_color,
                albedo_rgba,
            });
        }
    };

    if nodes.is_empty() {
        for mi in 0..meshes.len() {
            emit_mesh(mi, mat4_identity(), &format!("mesh_{mi}"));
        }
    } else {
        for (ni, n) in nodes.iter().enumerate() {
            if let Some(mi) = n["mesh"].as_u64() {
                let nm = n["name"].as_str().unwrap_or("node");
                emit_mesh(mi as usize, world_mats[ni], nm);
            }
        }
    }

    if out.is_empty() {
        bail!("GLB 中未找到任何可导出的三角面网格");
    }
    Ok(out)
}

fn load_obj_primitives(path: &Path) -> Result<Vec<CustomMeshPrimitive>> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("读取 OBJ 失败: {}", clean_path_display(path)))?;
    let mut raw_v: Vec<[f32; 3]> = Vec::new();
    let mut raw_vn: Vec<[f32; 3]> = Vec::new();
    let mut raw_vt: Vec<[f32; 2]> = Vec::new();
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();

    for line in text.lines() {
        let l = line.trim();
        if l.starts_with("v ") {
            let nums: Vec<f32> = l[2..]
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() >= 3 {
                raw_v.push([nums[0], nums[1], nums[2]]);
            }
        } else if l.starts_with("vn ") {
            let nums: Vec<f32> = l[3..]
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() >= 3 {
                raw_vn.push([nums[0], nums[1], nums[2]]);
            }
        } else if l.starts_with("vt ") {
            let nums: Vec<f32> = l[3..]
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() >= 2 {
                raw_vt.push([nums[0], nums[1]]);
            }
        } else if l.starts_with("f ") {
            let mut face_verts = Vec::new();
            for tok in l[2..].split_whitespace() {
                let mut sp = tok.split('/');
                let vi: isize = sp.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let ti: isize = sp.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let ni: isize = sp.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let v_idx = if vi > 0 {
                    (vi - 1) as usize
                } else if vi < 0 {
                    raw_v.len().saturating_sub((-vi) as usize)
                } else {
                    continue;
                };
                if v_idx >= raw_v.len() {
                    continue;
                }
                let out_idx = positions.len() as u32;
                positions.push(raw_v[v_idx]);
                let uv = if ti > 0 && (ti - 1) as usize <= raw_vt.len().saturating_sub(1) {
                    raw_vt[(ti - 1) as usize]
                } else {
                    [0.0, 0.0]
                };
                uvs.push(uv);
                let n = if ni > 0 && (ni - 1) as usize <= raw_vn.len().saturating_sub(1) {
                    raw_vn[(ni - 1) as usize]
                } else {
                    [0.0, 1.0, 0.0]
                };
                normals.push(n);
                face_verts.push(out_idx);
            }
            for k in 1..face_verts.len().saturating_sub(1) {
                triangles.push([face_verts[0], face_verts[k], face_verts[k + 1]]);
            }
        }
    }

    if triangles.is_empty() {
        bail!("OBJ 文件 `{}` 不包含三角面", clean_path_display(path));
    }
    Ok(vec![CustomMeshPrimitive {
        name: path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("custom_obj")
            .to_owned(),
        positions,
        normals,
        uvs,
        triangles,
        base_color: [0.78, 0.72, 0.62, 1.0],
        albedo_rgba: None,
    }])
}

pub fn load_custom_model_primitives(path: &Path) -> Result<Vec<CustomMeshPrimitive>> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "glb" => load_glb_primitives(path),
        "obj" => load_obj_primitives(path),
        other => bail!("不支持的自定义模型格式 `.{other}`（请使用 Studio3D 导出的 .glb 或 .obj）"),
    }
}

// =========================================================================
// 2. Pure-Rust DXT1 (BC1) DDS Encoder & FromSoftware TPF\0 Writer
// =========================================================================

fn rgb8_to_rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
}

fn rgb565_to_rgb8_f(c: u16) -> [f32; 3] {
    let r = (((c >> 11) & 0x1F) * 255 / 31) as f32;
    let g = (((c >> 5) & 0x3F) * 255 / 63) as f32;
    let b = ((c & 0x1F) * 255 / 31) as f32;
    [r, g, b]
}

fn encode_bc1_block(pixels: &[[u8; 4]; 16]) -> [u8; 8] {
    // Pick min/max luminance colors in block for clean 4-color opaque DXT1 interpolation
    let mut min_lum = f32::INFINITY;
    let mut max_lum = f32::NEG_INFINITY;
    let mut c_min = [0u8; 3];
    let mut c_max = [0u8; 3];
    for p in pixels {
        let lum = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
        if lum < min_lum {
            min_lum = lum;
            c_min = [p[0], p[1], p[2]];
        }
        if lum > max_lum {
            max_lum = lum;
            c_max = [p[0], p[1], p[2]];
        }
    }
    let mut c0 = rgb8_to_rgb565(c_max[0], c_max[1], c_max[2]);
    let mut c1 = rgb8_to_rgb565(c_min[0], c_min[1], c_min[2]);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    if c0 == c1 {
        // Ensure opaque 4-color mode (c0 > c1) if possible
        if c0 < 0xFFFF {
            c0 += 1;
        } else {
            c1 -= 1;
        }
    }
    let p0 = rgb565_to_rgb8_f(c0);
    let p1 = rgb565_to_rgb8_f(c1);
    let pal = [
        p0,
        p1,
        [
            (2.0 * p0[0] + p1[0]) / 3.0,
            (2.0 * p0[1] + p1[1]) / 3.0,
            (2.0 * p0[2] + p1[2]) / 3.0,
        ],
        [
            (p0[0] + 2.0 * p1[0]) / 3.0,
            (p0[1] + 2.0 * p1[1]) / 3.0,
            (p0[2] + 2.0 * p1[2]) / 3.0,
        ],
    ];
    let mut mask = 0u32;
    for (i, px) in pixels.iter().enumerate() {
        let mut best_k = 0u32;
        let mut best_d = f32::INFINITY;
        for (k, c) in pal.iter().enumerate() {
            let dr = px[0] as f32 - c[0];
            let dg = px[1] as f32 - c[1];
            let db = px[2] as f32 - c[2];
            let d = dr * dr + dg * dg + db * db;
            if d < best_d {
                best_d = d;
                best_k = k as u32;
            }
        }
        mask |= best_k << (i * 2);
    }
    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&mask.to_le_bytes());
    out
}

/// Encode an RGBA8 image into a standard power-of-two `DXT1` (BC1) DDS file.
pub fn encode_rgba_to_dxt1_dds(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    // Resize to nearest clean power-of-two in [64, 512]
    let target_w = width.next_power_of_two().clamp(64, 512);
    let target_h = height.next_power_of_two().clamp(64, 512);

    let img_rgba: Vec<u8> = if target_w == width && target_h == height && rgba.len() >= (width * height * 4) as usize {
        rgba[..(width * height * 4) as usize].to_vec()
    } else {
        let src = image::RgbaImage::from_raw(width, height, rgba.to_vec())
            .ok_or_else(|| anyhow!("无效 RGBA 图像尺寸 {width}x{height}"))?;
        image::imageops::resize(&src, target_w, target_h, image::imageops::FilterType::Triangle)
            .into_raw()
    };

    let bw = (target_w / 4) as usize;
    let bh = (target_h / 4) as usize;
    let linear_size = (bw * bh * 8) as u32;
    let mut dds = vec![0u8; 128 + linear_size as usize];
    dds[0..4].copy_from_slice(b"DDS ");
    dds[4..8].copy_from_slice(&124u32.to_le_bytes()); // dwSize
    dds[8..12].copy_from_slice(&0x000A_1007u32.to_le_bytes()); // CAPS|HEIGHT|WIDTH|PIXELFORMAT|MIPMAPCOUNT|LINEARSIZE
    dds[12..16].copy_from_slice(&target_h.to_le_bytes());
    dds[16..20].copy_from_slice(&target_w.to_le_bytes());
    dds[20..24].copy_from_slice(&linear_size.to_le_bytes());
    dds[28..32].copy_from_slice(&1u32.to_le_bytes()); // mipMapCount = 1
    // DDS_PIXELFORMAT at offset 76
    dds[76..80].copy_from_slice(&32u32.to_le_bytes());
    dds[80..84].copy_from_slice(&0x0000_0004u32.to_le_bytes()); // DDPF_FOURCC
    dds[84..88].copy_from_slice(b"DXT1");
    dds[108..112].copy_from_slice(&0x0000_1000u32.to_le_bytes()); // DDSCAPS_TEXTURE

    let mut dst = 128usize;
    let mut blk = [[0u8; 4]; 16];
    for by in 0..bh {
        for bx in 0..bw {
            for py in 0..4 {
                for px in 0..4 {
                    let x = bx * 4 + px;
                    let y = by * 4 + py;
                    let s = (y * target_w as usize + x) * 4;
                    blk[py * 4 + px] = [img_rgba[s], img_rgba[s + 1], img_rgba[s + 2], 255];
                }
            }
            let enc = encode_bc1_block(&blk);
            dds[dst..dst + 8].copy_from_slice(&enc);
            dst += 8;
        }
    }
    Ok(dds)
}

fn solid_rgba_swatch(base_color: [f32; 4]) -> (u32, u32, Vec<u8>) {
    let w = 64u32;
    let h = 64u32;
    let r = (base_color[0].clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    let g = (base_color[1].clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    let b = (base_color[2].clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        rgba.extend_from_slice(&[r, g, b, 255]);
    }
    (w, h, rgba)
}

/// Build a standard PC Elden Ring `TPF\0` archive containing `(name, dds_bytes)` entries.
pub fn build_tpf_archive(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let count = entries.len();
    let header_len = 16 + count * 20;
    let mut out = vec![0u8; header_len];
    out[0..4].copy_from_slice(b"TPF\0");
    out[8..12].copy_from_slice(&(count as u32).to_le_bytes());
    out[12] = 0; // platform = PC
    out[13] = 3; // tpfFlags = 3 (PC Elden Ring)
    out[14] = 1; // encoding = 1 (UTF-16LE)
    out[15] = 0;

    let mut name_offs = Vec::with_capacity(count);
    for (name, _) in entries {
        let off = out.len() as u32;
        name_offs.push(off);
        for u in name.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(&[0u8, 0u8]);
    }

    let mut total_data = 0u32;
    for (i, (_, dds)) in entries.iter().enumerate() {
        while out.len() % 16 != 0 {
            out.push(0);
        }
        let data_off = out.len() as u32;
        let data_sz = dds.len() as u32;
        out.extend_from_slice(dds);
        total_data = total_data.saturating_add(data_sz);

        let epos = 16 + i * 20;
        out[epos..epos + 4].copy_from_slice(&data_off.to_le_bytes());
        out[epos + 4..epos + 8].copy_from_slice(&data_sz.to_le_bytes());
        out[epos + 8] = 0; // format = 0 (DXT1)
        out[epos + 9] = 0; // texture type = 2D
        out[epos + 10] = 1; // mipmaps = 1
        out[epos + 11] = 0; // flags = 0
        out[epos + 12..epos + 16].copy_from_slice(&name_offs[i].to_le_bytes());
        out[epos + 16..epos + 20].copy_from_slice(&0u32.to_le_bytes()); // has_float_struct = 0
    }
    out[4..8].copy_from_slice(&total_data.to_le_bytes());
    out
}

// =========================================================================
// 3. Pure-Rust Elden Ring FLVER2 (v0x2001A) Binary Writer
// =========================================================================

fn pack_byte4b(v: [f32; 3], w: u8) -> [u8; 4] {
    let enc = |x: f32| -> u8 { ((x.clamp(-1.0, 1.0) * 127.0 + 127.0).round() as i32).clamp(0, 255) as u8 };
    [enc(v[0]), enc(v[1]), enc(v[2]), w]
}

fn compute_missing_normals(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f32; 3]; positions.len()];
    for &[a, b, c] in triangles {
        let p0 = positions[a as usize];
        let p1 = positions[b as usize];
        let p2 = positions[c as usize];
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for idx in [a as usize, b as usize, c as usize] {
            acc[idx][0] += n[0];
            acc[idx][1] += n[1];
            acc[idx][2] += n[2];
        }
    }
    acc.into_iter()
        .map(|n| {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len > 1e-6 && len.is_finite() {
                [n[0] / len, n[1] / len, n[2] / len]
            } else {
                [0.0, 1.0, 0.0]
            }
        })
        .collect()
}

fn ortho_tangent_bitangent(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let ref_v = if n[1].abs() < 0.9 {
        [0.0f32, 1.0, 0.0]
    } else {
        [1.0f32, 0.0, 0.0]
    };
    let tx = ref_v[1] * n[2] - ref_v[2] * n[1];
    let ty = ref_v[2] * n[0] - ref_v[0] * n[2];
    let tz = ref_v[0] * n[1] - ref_v[1] * n[0];
    let tlen = (tx * tx + ty * ty + tz * tz).sqrt().max(1e-6);
    let t = [tx / tlen, ty / tlen, tz / tlen];
    let b = [
        n[1] * t[2] - n[2] * t[1],
        n[2] * t[0] - n[0] * t[2],
        n[0] * t[1] - n[1] * t[0],
    ];
    (t, b)
}

fn pad16(v: &mut Vec<u8>) {
    while v.len() % 16 != 0 {
        v.push(0);
    }
}

fn push_utf16z(v: &mut Vec<u8>, s: &str) -> i32 {
    let off = v.len() as i32;
    for u in s.encode_utf16() {
        v.extend_from_slice(&u.to_le_bytes());
    }
    v.extend_from_slice(&[0u8, 0u8]);
    off
}

/// Compile one or more [`CustomMeshPrimitive`]s into a valid Elden Ring `FLVER2 (v0x2001A)` binary
/// + matching `TPF\0` texture container, baking `pre_scale` into vertex positions so the header
/// bounding box matches true 1:1 Elden Ring world meters!
pub fn compile_primitives_to_flver2_and_tpf(
    aeg_lower: &str,
    primitives: &[CustomMeshPrimitive],
    pre_scale: [f32; 3],
) -> Result<(Vec<u8>, Vec<u8>, [f32; 3], [f32; 3], usize, usize)> {
    if primitives.is_empty() {
        bail!("无可编译的网格图元");
    }

    // Prepare textures (1 DXT1 albedo DDS per primitive)
    let mut tpf_entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(primitives.len());
    let mut tex_names: Vec<String> = Vec::with_capacity(primitives.len());
    for (i, prim) in primitives.iter().enumerate() {
        let tname = if primitives.len() == 1 {
            format!("{aeg_lower}_a")
        } else {
            format!("{aeg_lower}_{i:02}_a")
        };
        let (w, h, rgba) = if let Some((iw, ih, ref buf)) = prim.albedo_rgba {
            (iw, ih, buf.clone())
        } else {
            solid_rgba_swatch(prim.base_color)
        };
        let dds = encode_rgba_to_dxt1_dds(w, h, &rgba)?;
        tpf_entries.push((tname.clone(), dds));
        tex_names.push(tname);
    }
    let tpf_bytes = build_tpf_archive(&tpf_entries);

    // Pre-process vertex & index buffers for every submesh (36B/vertex standard ER static layout)
    const VERTEX_SIZE: usize = 36;
    struct PreparedMesh {
        vb_bytes: Vec<u8>,
        ib_bytes: Vec<u8>,
        vertex_count: usize,
        index_count: usize,
        index_size_bits: u32,
        bbox_min: [f32; 3],
        bbox_max: [f32; 3],
    }

    let mut prepared = Vec::with_capacity(primitives.len());
    let mut global_min = [f32::INFINITY; 3];
    let mut global_max = [f32::NEG_INFINITY; 3];
    let mut total_verts = 0usize;
    let mut total_tris = 0usize;

    for prim in primitives {
        let mut scaled_pos: Vec<[f32; 3]> = Vec::with_capacity(prim.positions.len());
        let mut m_min = [f32::INFINITY; 3];
        let mut m_max = [f32::NEG_INFINITY; 3];
        for &p in &prim.positions {
            let sp = [p[0] * pre_scale[0], p[1] * pre_scale[1], p[2] * pre_scale[2]];
            for k in 0..3 {
                m_min[k] = m_min[k].min(sp[k]);
                m_max[k] = m_max[k].max(sp[k]);
                global_min[k] = global_min[k].min(sp[k]);
                global_max[k] = global_max[k].max(sp[k]);
            }
            scaled_pos.push(sp);
        }
        let norms = if prim.normals.len() == scaled_pos.len() {
            prim.normals.clone()
        } else {
            compute_missing_normals(&scaled_pos, &prim.triangles)
        };
        let uvs = if prim.uvs.len() == scaled_pos.len() {
            prim.uvs.clone()
        } else {
            scaled_pos
                .iter()
                .map(|p| [(p[0] + p[2]) * 0.25, p[1] * 0.25])
                .collect()
        };

        let mut vb_bytes = Vec::with_capacity(scaled_pos.len() * VERTEX_SIZE);
        for i in 0..scaled_pos.len() {
            let p = scaled_pos[i];
            let n = norms[i];
            let (t, b) = ortho_tangent_bitangent(n);
            let uv = uvs[i];
            // Position (Float3 @ 0x00)
            vb_bytes.extend_from_slice(&p[0].to_le_bytes());
            vb_bytes.extend_from_slice(&p[1].to_le_bytes());
            vb_bytes.extend_from_slice(&p[2].to_le_bytes());
            // Normal (Byte4B @ 0x0C)
            vb_bytes.extend_from_slice(&pack_byte4b(n, 127));
            // Tangent (Byte4B @ 0x10)
            vb_bytes.extend_from_slice(&pack_byte4b(t, 255));
            // Bitangent (Byte4B @ 0x14)
            vb_bytes.extend_from_slice(&pack_byte4b(b, 127));
            // VertexColor (Byte4C @ 0x18)
            vb_bytes.extend_from_slice(&[255u8, 255, 255, 255]);
            // UVPair (Short4 / 2048.0 @ 0x1C)
            let u16v = (uv[0] * 2048.0).clamp(-32767.0, 32767.0).round() as i16;
            let v16v = (uv[1] * 2048.0).clamp(-32767.0, 32767.0).round() as i16;
            vb_bytes.extend_from_slice(&u16v.to_le_bytes());
            vb_bytes.extend_from_slice(&v16v.to_le_bytes());
            vb_bytes.extend_from_slice(&u16v.to_le_bytes());
            vb_bytes.extend_from_slice(&v16v.to_le_bytes());
        }

        // Flip winding glTF CCW -> Elden Ring DirectX CW so front faces render lit and unculled!
        let use_u32 = scaled_pos.len() > 65535;
        let index_size_bits = if use_u32 { 32u32 } else { 16u32 };
        let mut ib_bytes = Vec::with_capacity(prim.triangles.len() * 3 * (index_size_bits as usize / 8));
        for &[a, b, c] in &prim.triangles {
            if use_u32 {
                ib_bytes.extend_from_slice(&a.to_le_bytes());
                ib_bytes.extend_from_slice(&c.to_le_bytes());
                ib_bytes.extend_from_slice(&b.to_le_bytes());
            } else {
                ib_bytes.extend_from_slice(&(a as u16).to_le_bytes());
                ib_bytes.extend_from_slice(&(c as u16).to_le_bytes());
                ib_bytes.extend_from_slice(&(b as u16).to_le_bytes());
            }
        }

        total_verts += scaled_pos.len();
        total_tris += prim.triangles.len();
        prepared.push(PreparedMesh {
            vb_bytes,
            ib_bytes,
            vertex_count: scaled_pos.len(),
            index_count: prim.triangles.len() * 3,
            index_size_bits,
            bbox_min: m_min,
            bbox_max: m_max,
        });
    }

    let n = prepared.len();
    let mut flver = vec![0u8; 0x80];
    flver[0..8].copy_from_slice(b"FLVER\0L\0");
    flver[0x08..0x0C].copy_from_slice(&0x2001Au32.to_le_bytes()); // Elden Ring FLVER2 version
    // data_offset @ 0x0C, data_size @ 0x10 patched after writing tables
    flver[0x14..0x18].copy_from_slice(&0i32.to_le_bytes()); // dummy_count
    flver[0x18..0x1C].copy_from_slice(&(n as i32).to_le_bytes()); // material_count
    flver[0x1C..0x20].copy_from_slice(&1i32.to_le_bytes()); // bone_count = 1
    flver[0x20..0x24].copy_from_slice(&(n as i32).to_le_bytes()); // mesh_count
    flver[0x24..0x28].copy_from_slice(&(n as i32).to_le_bytes()); // vb_count
    for k in 0..3 {
        flver[0x28 + k * 4..0x2C + k * 4].copy_from_slice(&global_min[k].to_le_bytes());
        flver[0x34 + k * 4..0x38 + k * 4].copy_from_slice(&global_max[k].to_le_bytes());
    }
    flver[0x40..0x44].copy_from_slice(&(total_tris as i32).to_le_bytes());
    flver[0x44..0x48].copy_from_slice(&(total_tris as i32).to_le_bytes());
    flver[0x48] = 0; // per-FaceSet index size
    flver[0x49] = 1; // unicode = UTF-16LE
    flver[0x50..0x54].copy_from_slice(&(n as i32).to_le_bytes()); // face_set_count
    flver[0x54..0x58].copy_from_slice(&1i32.to_le_bytes()); // layout_count = 1
    flver[0x58..0x5C].copy_from_slice(&(n as i32).to_le_bytes()); // texture_count = n (1 Albedo per mesh)

    // Reserve fixed-size header tables in exact FLVER2 order:
    // Materials (32B * n) -> Bones (128B * 1) -> Meshes (48B * n) -> FaceSets (32B * n)
    // -> VertexBuffers (32B * n) -> BufferLayouts (16B * 1) -> Textures (32B * n)
    let mat_table_off = flver.len();
    flver.resize(flver.len() + n * 32, 0);

    let bone_table_off = flver.len();
    flver.resize(flver.len() + 128, 0);

    let mesh_table_off = flver.len();
    flver.resize(flver.len() + n * 48, 0);

    let fs_table_off = flver.len();
    flver.resize(flver.len() + n * 32, 0);

    let vb_table_off = flver.len();
    flver.resize(flver.len() + n * 32, 0);

    let layout_table_off = flver.len();
    flver.resize(flver.len() + 16, 0);

    let tex_table_off = flver.len();
    flver.resize(flver.len() + n * 32, 0);

    // Auxiliary data section (layout members, mesh bbox/fs/vb index arrays, UTF-16LE strings)
    pad16(&mut flver);

    // 1. BufferLayout 0 members (6 × 20B = 120B)
    let layout_members: [(i32, i32, u32, u32, u32); 6] = [
        (0, 0x00, 0x02, 0, 0),  // Position Float3
        (0, 0x0C, 0x11, 3, 0),  // Normal Byte4B
        (0, 0x10, 0x11, 6, 0),  // Tangent Byte4B
        (0, 0x14, 0x11, 4, 0),  // Bitangent Byte4B
        (0, 0x18, 0x13, 10, 0), // VertexColor Byte4C
        (0, 0x1C, 0x16, 5, 0),  // UVPair Short4
    ];
    let members_off = flver.len() as i32;
    for (stream, off, vtype, sem, idx) in layout_members {
        flver.extend_from_slice(&stream.to_le_bytes());
        flver.extend_from_slice(&off.to_le_bytes());
        flver.extend_from_slice(&vtype.to_le_bytes());
        flver.extend_from_slice(&sem.to_le_bytes());
        flver.extend_from_slice(&idx.to_le_bytes());
    }
    flver[layout_table_off..layout_table_off + 4]
        .copy_from_slice(&(layout_members.len() as i32).to_le_bytes());
    flver[layout_table_off + 12..layout_table_off + 16].copy_from_slice(&members_off.to_le_bytes());

    // 2. Root Bone 0
    let bone_name_off = push_utf16z(&mut flver, aeg_lower);
    flver[bone_table_off + 0x0C..bone_table_off + 0x10].copy_from_slice(&bone_name_off.to_le_bytes());
    flver[bone_table_off + 0x10..bone_table_off + 0x12].copy_from_slice(&(-1i16).to_le_bytes()); // parent
    flver[bone_table_off + 0x12..bone_table_off + 0x14].copy_from_slice(&(-1i16).to_le_bytes()); // child
    flver[bone_table_off + 0x20..bone_table_off + 0x22].copy_from_slice(&(-1i16).to_le_bytes()); // next
    flver[bone_table_off + 0x22..bone_table_off + 0x24].copy_from_slice(&(-1i16).to_le_bytes()); // prev
    for k in 0..3 {
        flver[bone_table_off + 0x24 + k * 4..bone_table_off + 0x28 + k * 4]
            .copy_from_slice(&1.0f32.to_le_bytes());
        flver[bone_table_off + 0x34 + k * 4..bone_table_off + 0x38 + k * 4]
            .copy_from_slice(&global_min[k].to_le_bytes());
        flver[bone_table_off + 0x40 + k * 4..bone_table_off + 0x44 + k * 4]
            .copy_from_slice(&global_max[k].to_le_bytes());
    }

    // 3. Materials, Textures, Meshes metadata
    let mtd_off = push_utf16z(&mut flver, "C[AMSN].matxml");
    let tex_type_off = push_utf16z(&mut flver, "g_DiffuseTexture");

    for i in 0..n {
        let mat_name_off = push_utf16z(&mut flver, &format!("{aeg_lower}_mat_{i:02}"));
        let mb = mat_table_off + i * 32;
        flver[mb..mb + 4].copy_from_slice(&mat_name_off.to_le_bytes());
        flver[mb + 4..mb + 8].copy_from_slice(&mtd_off.to_le_bytes());
        flver[mb + 8..mb + 12].copy_from_slice(&1i32.to_le_bytes()); // texture_count = 1
        flver[mb + 12..mb + 16].copy_from_slice(&(i as i32).to_le_bytes()); // texture_index = i

        let tpath_off = push_utf16z(
            &mut flver,
            &format!("N:\\GR\\data\\Asset\\Environment\\texture\\{}.tif", tex_names[i]),
        );
        let tb = tex_table_off + i * 32;
        flver[tb..tb + 4].copy_from_slice(&tpath_off.to_le_bytes());
        flver[tb + 4..tb + 8].copy_from_slice(&tex_type_off.to_le_bytes());
        flver[tb + 8..tb + 12].copy_from_slice(&1.0f32.to_le_bytes()); // scaleX
        flver[tb + 12..tb + 16].copy_from_slice(&1.0f32.to_le_bytes()); // scaleY
        flver[tb + 16] = 1; // unk10 = 1
        flver[tb + 17] = 1; // unk11 = 1

        // Mesh auxiliary arrays: BoundingBox (24B), FaceSet indices (4B), VB indices (4B)
        while flver.len() % 4 != 0 {
            flver.push(0);
        }
        let m_bbox_off = flver.len() as i32;
        for k in 0..3 {
            flver.extend_from_slice(&prepared[i].bbox_min[k].to_le_bytes());
        }
        for k in 0..3 {
            flver.extend_from_slice(&prepared[i].bbox_max[k].to_le_bytes());
        }
        let m_fs_off = flver.len() as i32;
        flver.extend_from_slice(&(i as i32).to_le_bytes());
        let m_vb_off = flver.len() as i32;
        flver.extend_from_slice(&(i as i32).to_le_bytes());

        let meb = mesh_table_off + i * 48;
        flver[meb + 0x04..meb + 0x08].copy_from_slice(&(i as i32).to_le_bytes()); // material_index
        flver[meb + 0x10..meb + 0x14].copy_from_slice(&0i32.to_le_bytes()); // default_bone_index = 0
        flver[meb + 0x18..meb + 0x1C].copy_from_slice(&m_bbox_off.to_le_bytes()); // bbox_offset
        flver[meb + 0x20..meb + 0x24].copy_from_slice(&1i32.to_le_bytes()); // fs_count
        flver[meb + 0x24..meb + 0x28].copy_from_slice(&m_fs_off.to_le_bytes());
        flver[meb + 0x28..meb + 0x2C].copy_from_slice(&1i32.to_le_bytes()); // vb_count
        flver[meb + 0x2C..meb + 0x30].copy_from_slice(&m_vb_off.to_le_bytes());
    }

    // 4. Data Buffer Section (16-byte aligned Vertex Buffers + Index Buffers)
    pad16(&mut flver);
    let data_offset = flver.len();
    for (i, pm) in prepared.iter().enumerate() {
        pad16(&mut flver);
        let vb_rel = (flver.len() - data_offset) as i32;
        flver.extend_from_slice(&pm.vb_bytes);

        pad16(&mut flver);
        let ib_rel = (flver.len() - data_offset) as i32;
        flver.extend_from_slice(&pm.ib_bytes);

        let vbb = vb_table_off + i * 32;
        flver[vbb..vbb + 4].copy_from_slice(&0i32.to_le_bytes()); // buffer_index
        flver[vbb + 4..vbb + 8].copy_from_slice(&0i32.to_le_bytes()); // layout_index = 0
        flver[vbb + 8..vbb + 12].copy_from_slice(&(VERTEX_SIZE as i32).to_le_bytes());
        flver[vbb + 12..vbb + 16].copy_from_slice(&(pm.vertex_count as i32).to_le_bytes());
        flver[vbb + 24..vbb + 28].copy_from_slice(&(pm.vb_bytes.len() as i32).to_le_bytes());
        flver[vbb + 28..vbb + 32].copy_from_slice(&vb_rel.to_le_bytes());

        let fsb = fs_table_off + i * 32;
        flver[fsb..fsb + 4].copy_from_slice(&0u32.to_le_bytes()); // flags = 0 (LOD0)
        flver[fsb + 4] = 0; // triangle_strip = false
        flver[fsb + 5] = 1; // cull_backfaces = true
        flver[fsb + 8..fsb + 12].copy_from_slice(&(pm.index_count as i32).to_le_bytes());
        flver[fsb + 12..fsb + 16].copy_from_slice(&ib_rel.to_le_bytes());
        flver[fsb + 16..fsb + 20].copy_from_slice(&(pm.ib_bytes.len() as i32).to_le_bytes());
        flver[fsb + 24..fsb + 28].copy_from_slice(&(pm.index_size_bits as i32).to_le_bytes());
    }
    pad16(&mut flver);
    let data_size = flver.len() - data_offset;
    flver[0x0C..0x10].copy_from_slice(&(data_offset as i32).to_le_bytes());
    flver[0x10..0x14].copy_from_slice(&(data_size as i32).to_le_bytes());

    Ok((flver, tpf_bytes, global_min, global_max, total_verts, total_tris))
}

// =========================================================================
// 4. End-to-End One-Click Custom Model → Elden Ring Asset & Map Injection
// =========================================================================

fn register_aeg_in_regulation(
    output_mod_dir: &Path,
    fallback_reg_dirs: &[&Path],
    asset_upper: &str,
    row_id: i64,
    tc: &ExternalToolchain,
) -> Result<(bool, Option<String>)> {
    let target_reg = if output_mod_dir.ends_with("mod") {
        output_mod_dir.join("regulation.bin")
    } else {
        output_mod_dir.join("mod").join("regulation.bin")
    };

    // Find best existing regulation.bin (output_dir first, then mod_a / vanilla)
    let mut source_reg: Option<PathBuf> = if target_reg.is_file() {
        Some(target_reg.clone())
    } else {
        None
    };
    if source_reg.is_none() {
        for dir in fallback_reg_dirs {
            for cand in [dir.join("mod").join("regulation.bin"), dir.join("regulation.bin")] {
                if cand.is_file() {
                    source_reg = Some(cand);
                    break;
                }
            }
            if source_reg.is_some() {
                break;
            }
        }
    }
    let Some(src) = source_reg else {
        return Ok((false, None));
    };

    let mut reg = RegulationFile::load(&src, tc)?;
    let Some(table) = reg.tables.get_mut("AssetEnvironmentGeometryParam") else {
        return Ok((false, None));
    };

    if table.rows.contains_key(&row_id) {
        return Ok((false, Some(clean_path_display(&target_reg))));
    }

    // Clone a proven static-prop template row (preferring 99001 or lowest existing row > 0)
    let template_bytes = table
        .rows
        .get(&99001)
        .or_else(|| table.rows.get(&1000))
        .or_else(|| table.rows.values().find(|r| r.id > 0))
        .map(|r| r.data.clone())
        .unwrap_or_else(|| vec![0u8; table.row_size]);

    table.rows.insert(
        row_id,
        ParamRow {
            id: row_id,
            name: format!("{asset_upper} (QuickAgent Studio3D Custom)"),
            data: template_bytes,
        },
    );
    reg.dirty_tables.insert("AssetEnvironmentGeometryParam".to_owned());
    reg.save(&target_reg, tc)?;
    Ok((true, Some(clean_path_display(&target_reg))))
}

/// Complete one-click pipeline:
/// 1. Load custom Studio3D `.glb` / `.obj`
/// 2. Compile to Elden Ring `FLVER2 (v0x2001A)` + `TPF\0` (`DXT1 DDS`)
/// 3. Package as `BND4 (Extended=4)` + `DCX` → `{output_dir}/mod/asset/aeg/{grp}/{aeg}.geombnd.dcx`
/// 4. Optional: copy a vanilla static box collision `.geomhkxbnd.dcx` template from VFS
/// 5. Auto-register `row_id` in `regulation.bin` → `AssetEnvironmentGeometryParam`
/// 6. Inject the new `AEG` into `{output_dir}/mod/map/mapstudio/{map_id}.msb.dcx`!
#[allow(clippy::too_many_arguments)]
pub fn inject_custom_model_into_map(
    vfs: &EldenVfs,
    model_path: &Path,
    output_mod_dir: &Path,
    fallback_reg_dirs: &[&Path],
    map_id: &str,
    asset_id: &str,
    part_name: Option<&str>,
    position: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
    bake_scale_into_flver: bool,
    entity_id: u32,
    attach_collision_template: Option<&str>,
    update_regulation: bool,
    tc: &ExternalToolchain,
) -> Result<InjectCustomModelReport> {
    let (aeg_upper, aeg_lower, grp_lower, row_id) = parse_aeg_asset_id(asset_id)?;
    let primitives = load_custom_model_primitives(model_path)?;

    let (flver_pre_scale, msb_scale) = if bake_scale_into_flver {
        (scale, [1.0, 1.0, 1.0])
    } else {
        ([1.0, 1.0, 1.0], scale)
    };

    let (flver_bytes, tpf_bytes, bbox_min, bbox_max, vertex_count, triangle_count) =
        compile_primitives_to_flver2_and_tpf(&aeg_lower, &primitives, flver_pre_scale)?;

    let grp_upper = grp_lower.to_ascii_uppercase();
    let bnd = Bnd4Archive {
        version: "07D7R6".to_owned(),
        format: 0x2E,
        extended: 4,
        unicode: true,
        big_endian: false,
        bit_big_endian: false,
        files: vec![
            Bnd4Entry {
                id: 200,
                flags: 0x40,
                name: format!(
                    "N:\\GR\\data\\Asset\\Environment\\geometry\\{grp_upper}\\{aeg_upper}\\{aeg_lower}.flver"
                ),
                data: flver_bytes,
            },
            Bnd4Entry {
                id: 300,
                flags: 0x40,
                name: format!(
                    "N:\\GR\\data\\Asset\\Environment\\geometry\\{grp_upper}\\{aeg_upper}\\{aeg_lower}.tpf"
                ),
                data: tpf_bytes,
            },
        ],
    };
    let bnd_bytes = bnd.write();
    let codec = if tc.oo2core_dll.is_some() {
        DcxCodec::Krak { compression_level: 6 }
    } else {
        DcxCodec::Dflt
    };
    let geombnd_dcx = compress_dcx(&bnd_bytes, &codec, tc)?;

    let mod_root = if output_mod_dir.ends_with("mod") {
        output_mod_dir.to_path_buf()
    } else {
        output_mod_dir.join("mod")
    };
    let geombnd_path = mod_root
        .join("asset")
        .join("aeg")
        .join(&grp_lower)
        .join(format!("{aeg_lower}.geombnd.dcx"));
    if let Some(p) = geombnd_path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(&geombnd_path, &geombnd_dcx)?;

    // Optional vanilla static collision template copy (e.g. "aeg099_001")
    let mut collision_hkx_path = None;
    if let Some(tpl) = attach_collision_template.filter(|s| !s.trim().is_empty()) {
        if let Ok((_, tpl_low, tpl_grp, _)) = parse_aeg_asset_id(tpl) {
            for suffix in ["_l.geomhkxbnd.dcx", "_h.geomhkxbnd.dcx"] {
                let vpath = format!("asset/aeg/{tpl_grp}/{tpl_low}{suffix}");
                if let Ok((hkx_bytes, _)) = vfs.read_file(&vpath) {
                    let dst = mod_root
                        .join("asset")
                        .join("aeg")
                        .join(&grp_lower)
                        .join(format!("{aeg_lower}{suffix}"));
                    fs::write(&dst, &hkx_bytes)?;
                    if collision_hkx_path.is_none() {
                        collision_hkx_path = Some(clean_path_display(&dst));
                    }
                }
            }
        }
    }

    // Optional regulation.bin AssetEnvironmentGeometryParam auto-registration
    let (regulation_updated, regulation_path) = if update_regulation {
        register_aeg_in_regulation(output_mod_dir, fallback_reg_dirs, &aeg_upper, row_id, tc)?
    } else {
        (false, None)
    };

    // Inject the newly compiled AEG into target map .msb.dcx
    let place_rep = place_asset_in_map_vfs(
        vfs,
        output_mod_dir,
        map_id,
        &aeg_upper,
        part_name,
        None,
        position,
        rotation,
        msb_scale,
        entity_id,
        tc,
    )?;

    Ok(InjectCustomModelReport {
        asset_id: aeg_upper,
        asset_param_row_id: row_id,
        geombnd_path: clean_path_display(&geombnd_path),
        geombnd_bytes: geombnd_dcx.len(),
        collision_hkx_path,
        regulation_updated,
        regulation_path,
        map_id: place_rep.map_id,
        part_name: place_rep.part_name,
        written_msb_path: place_rep.written_msb_path,
        mesh_count: primitives.len(),
        vertex_count,
        triangle_count,
        texture_count: primitives.len(),
        bbox_min,
        bbox_max,
        position: place_rep.position,
        rotation: place_rep.rotation,
        scale: place_rep.scale,
    })
}
