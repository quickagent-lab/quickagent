//! Full Lossless Elden Ring `MSBE` Section Serializer, Asset Part Appender &
//! Studio3D ↔ Elden Ring World Coordinate Round-Trip Engine.
//!
//! Enables placing, cloning, moving, and injecting both vanilla/Convergence `AEG` assets
//! and brand-new custom Studio3D models directly into real `.msb.dcx` maps while preserving
//! every untouched `EVENT_PARAM_ST`, `POINT_PARAM_ST`, `ROUTE_PARAM_ST`, `LAYER_PARAM_ST`,
//! `MODEL_PARAM_ST`, and `PARTS_PARAM_ST` entry byte-for-byte.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::{
    bhd5::EldenVfs,
    dcx::{ExternalToolchain, clean_path_display},
    msb::{MsbeDocument, MsbePatchOp, PART_TYPE_ASSET},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapTileOffset {
    pub map_id: String,
    pub offset_xz: [f32; 2],
}

/// Sidecar manifest written beside every exported Studio3D `.glb`/`.obj` map so any object
/// placed or transformed in Studio3D can be mapped back to exact 1:1 Elden Ring world meters
/// and the right `_00` tile (including across 3×3 stitched open-world panoramas!).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapStudio3dSidecar {
    pub center_map_id: String,
    pub tiles: Vec<MapTileOffset>,
    pub scale_applied: f32,
    pub world_center_offset: [f32; 3],
    pub fit_extent: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedEldenCoords {
    pub target_map_id: String,
    pub tile_local_position: [f32; 3],
    pub unified_world_position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub world_scale: [f32; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsbeAppendReport {
    pub model_name: String,
    pub model_index: usize,
    pub model_created: bool,
    pub part_name: String,
    pub part_index: usize,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub entity_id: u32,
    pub total_models: usize,
    pub total_parts: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlaceAssetReport {
    pub map_id: String,
    pub written_msb_path: String,
    pub compressed_bytes: usize,
    pub mode: String, // "appended" | "updated"
    pub model_name: String,
    pub part_name: String,
    pub model_created: bool,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub entity_id: u32,
    pub total_parts: usize,
}

pub fn sidecar_path_for_export(out_path: &Path) -> PathBuf {
    let mut os = out_path.as_os_str().to_os_string();
    os.push(".soulsmod_map.json");
    PathBuf::from(os)
}

pub fn save_map_sidecar(out_path: &Path, sidecar: &MapStudio3dSidecar) -> Result<PathBuf> {
    let sp = sidecar_path_for_export(out_path);
    let json = serde_json::to_string_pretty(sidecar)?;
    fs::write(&sp, json)?;
    Ok(sp)
}

pub fn load_map_sidecar(path: &Path) -> Result<MapStudio3dSidecar> {
    let actual = if path
        .to_string_lossy()
        .ends_with(".soulsmod_map.json")
    {
        path.to_path_buf()
    } else {
        sidecar_path_for_export(path)
    };
    let text = fs::read_to_string(&actual)
        .with_context(|| format!("读取地图坐标侧车文件失败: {}", clean_path_display(&actual)))?;
    Ok(serde_json::from_str(&text)?)
}

/// Forward map from Elden Ring tile-local world meters → Studio3D viewport coordinates.
pub fn elden_ring_to_studio3d_coords(
    sidecar: &MapStudio3dSidecar,
    map_id: &str,
    tile_local_pos: [f32; 3],
) -> [f32; 3] {
    let off = sidecar
        .tiles
        .iter()
        .find(|t| t.map_id.eq_ignore_ascii_case(map_id))
        .map(|t| t.offset_xz)
        .unwrap_or([0.0, 0.0]);
    let wx = tile_local_pos[0] + off[0];
    let wy = tile_local_pos[1];
    let wz = tile_local_pos[2] + off[1];
    let s = if sidecar.scale_applied > 1e-6 {
        sidecar.scale_applied
    } else {
        1.0
    };
    [
        (wx - sidecar.world_center_offset[0]) * s,
        (wy - sidecar.world_center_offset[1]) * s,
        (wz - sidecar.world_center_offset[2]) * s,
    ]
}

/// Exact inverse transform from Studio3D viewport transform → Elden Ring target tile ID & 1:1 world meters.
///
/// - When `scale_relative_to_map` is `true` (e.g. a custom model authored in Studio3D's scaled
///   scene units), divides `studio3d_scale` by `sidecar.scale_applied` to yield true 1:1 world scale.
/// - When `scale_relative_to_map` is `false` (e.g. placing a vanilla `AEG` at explicit scale `[1,1,1]`),
///   preserves `studio3d_scale` verbatim.
pub fn studio3d_to_elden_ring_coords(
    sidecar: &MapStudio3dSidecar,
    studio3d_pos: [f32; 3],
    studio3d_rot_deg: [f32; 3],
    studio3d_scale: [f32; 3],
    scale_relative_to_map: bool,
) -> ResolvedEldenCoords {
    let s = if sidecar.scale_applied > 1e-6 {
        sidecar.scale_applied
    } else {
        1.0
    };
    let wx = studio3d_pos[0] / s + sidecar.world_center_offset[0];
    let wy = studio3d_pos[1] / s + sidecar.world_center_offset[1];
    let wz = studio3d_pos[2] / s + sidecar.world_center_offset[2];

    // Pick owning tile with smallest Chebyshev distance to tile center (supports 1x1 & 3x3 panoramas!)
    let chosen = sidecar
        .tiles
        .iter()
        .min_by(|a, b| {
            let da = (wx - a.offset_xz[0]).abs().max((wz - a.offset_xz[1]).abs());
            let db = (wx - b.offset_xz[0]).abs().max((wz - b.offset_xz[1]).abs());
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        });

    let (target_map_id, ox, oz) = if let Some(t) = chosen {
        (t.map_id.clone(), t.offset_xz[0], t.offset_xz[1])
    } else {
        (sidecar.center_map_id.clone(), 0.0, 0.0)
    };

    let world_scale = if scale_relative_to_map {
        [
            studio3d_scale[0] / s,
            studio3d_scale[1] / s,
            studio3d_scale[2] / s,
        ]
    } else {
        studio3d_scale
    };

    ResolvedEldenCoords {
        target_map_id,
        tile_local_position: [wx - ox, wy, wz - oz],
        unified_world_position: [wx, wy, wz],
        rotation_deg: studio3d_rot_deg,
        world_scale,
    }
}

fn read_u32(d: &[u8], off: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        d.get(off..off + 4)
            .ok_or_else(|| anyhow!("MSBE truncated u32 @ 0x{off:x}"))?
            .try_into()?,
    ))
}

fn read_u64(d: &[u8], off: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        d.get(off..off + 8)
            .ok_or_else(|| anyhow!("MSBE truncated u64 @ 0x{off:x}"))?
            .try_into()?,
    ))
}

fn read_utf16z(d: &[u8], off: usize) -> String {
    if off >= d.len() {
        return String::new();
    }
    let mut units = Vec::new();
    let mut p = off;
    while p + 1 < d.len() {
        let u = u16::from_le_bytes([d[p], d[p + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        p += 2;
    }
    String::from_utf16_lossy(&units)
}

fn encode_utf16z(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((s.len() + 1) * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out.extend_from_slice(&[0u8, 0u8]);
    out
}

fn pad_to(buf: &mut Vec<u8>, align: usize) {
    let rem = buf.len() % align;
    if rem != 0 {
        buf.resize(buf.len() + (align - rem), 0);
    }
}

struct RawMsbeSection {
    version: u32,
    name: String,
    entries: Vec<Vec<u8>>,
}

fn parse_raw_sections(raw: &[u8]) -> Result<Vec<RawMsbeSection>> {
    if raw.len() < 32 || &raw[0..4] != b"MSB " {
        bail!("非有效 MSBE 文件");
    }
    struct SecMeta {
        version: u32,
        name: String,
        name_off: usize,
        entry_offs: Vec<usize>,
        next_off: usize,
    }
    let mut metas = Vec::new();
    let mut pos = 16usize;
    let mut guard = 0usize;
    while pos != 0 && pos + 16 <= raw.len() && guard < 32 {
        guard += 1;
        let version = read_u32(raw, pos)?;
        let cnt = read_u32(raw, pos + 4)? as usize;
        let name_off = read_u64(raw, pos + 8)? as usize;
        let name = read_utf16z(raw, name_off);
        let entry_cnt = cnt.saturating_sub(1);
        let mut entry_offs = Vec::with_capacity(entry_cnt);
        for i in 0..entry_cnt {
            entry_offs.push(read_u64(raw, pos + 16 + i * 8)? as usize);
        }
        let next_off = if cnt > 0 {
            read_u64(raw, pos + 16 + entry_cnt * 8)? as usize
        } else {
            0
        };
        metas.push(SecMeta {
            version,
            name,
            name_off,
            entry_offs,
            next_off,
        });
        pos = next_off;
    }

    // Collect every known boundary offset across the whole file so every slice end is exact
    let mut all_bounds: Vec<usize> = vec![raw.len()];
    for m in &metas {
        if m.name_off > 0 {
            all_bounds.push(m.name_off);
        }
        if m.next_off > 0 {
            all_bounds.push(m.next_off);
        }
        for &eo in &m.entry_offs {
            all_bounds.push(eo);
        }
    }
    all_bounds.sort_unstable();
    all_bounds.dedup();

    let mut sections = Vec::with_capacity(metas.len());
    for m in metas {
        let mut entries = Vec::with_capacity(m.entry_offs.len());
        for &eo in &m.entry_offs {
            let end = all_bounds
                .iter()
                .copied()
                .find(|&b| b > eo)
                .unwrap_or(raw.len());
            if eo >= raw.len() || end <= eo {
                bail!("MSBE 段 `{}` 偏移 0x{:x} 越界", m.name, eo);
            }
            entries.push(raw[eo..end].to_vec());
        }
        sections.push(RawMsbeSection {
            version: m.version,
            name: m.name,
            entries,
        });
    }
    Ok(sections)
}

fn serialize_raw_sections(orig_header_16: &[u8], sections: &[RawMsbeSection]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1024 * 1024);
    out.extend_from_slice(&orig_header_16[..16]);

    let mut prev_next_ptr_pos: Option<usize> = None;

    for sec in sections {
        pad_to(&mut out, 8);
        let sec_start = out.len();
        if let Some(ppos) = prev_next_ptr_pos {
            out[ppos..ppos + 8].copy_from_slice(&(sec_start as u64).to_le_bytes());
        }

        let cnt = (sec.entries.len() + 1) as u32;
        out.extend_from_slice(&sec.version.to_le_bytes());
        out.extend_from_slice(&cnt.to_le_bytes());
        let name_off_pos = out.len();
        out.extend_from_slice(&0u64.to_le_bytes()); // name_off placeholder

        let entry_table_pos = out.len();
        for _ in 0..sec.entries.len() {
            out.extend_from_slice(&0u64.to_le_bytes());
        }
        let next_off_pos = out.len();
        out.extend_from_slice(&0u64.to_le_bytes()); // next_section_off placeholder

        // Write UTF-16Z section name
        let name_abs = out.len();
        out[name_off_pos..name_off_pos + 8].copy_from_slice(&(name_abs as u64).to_le_bytes());
        out.extend_from_slice(&encode_utf16z(&sec.name));
        pad_to(&mut out, 8);

        // Write each entry verbatim (8-byte aligned)
        for (i, entry) in sec.entries.iter().enumerate() {
            pad_to(&mut out, 8);
            let e_abs = out.len();
            let slot = entry_table_pos + i * 8;
            out[slot..slot + 8].copy_from_slice(&(e_abs as u64).to_le_bytes());
            out.extend_from_slice(entry);
        }

        prev_next_ptr_pos = Some(next_off_pos);
    }

    pad_to(&mut out, 16);
    out
}

/// Normalize an AEG model name to Elden Ring's canonical MSBE uppercase format (`AEG099_901`).
pub fn canonical_aeg_model_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().starts_with("aeg") {
        trimmed.to_ascii_uppercase()
    } else {
        trimmed.to_owned()
    }
}

fn build_asset_model_entry(model_name: &str, asset_type_id: u32) -> Vec<u8> {
    let canon = canonical_aeg_model_name(model_name);
    let grp = canon.split('_').next().unwrap_or("AEG099");
    let sib_path = format!(
        "N:\\GR\\data\\Asset\\Environment\\geometry\\{grp}\\{canon}\\sib\\{canon}.sib"
    );

    let mut entry = vec![0u8; 0x20];
    let name_rel: u64 = 0x20;
    entry[0x00..0x08].copy_from_slice(&name_rel.to_le_bytes());
    entry[0x08..0x0C].copy_from_slice(&PART_TYPE_ASSET.to_le_bytes());
    entry[0x0C..0x10].copy_from_slice(&asset_type_id.to_le_bytes());
    // sib_rel patched below after writing name
    entry[0x18..0x1C].copy_from_slice(&1u32.to_le_bytes()); // instance_count = 1
    entry[0x1C..0x20].copy_from_slice(&0u32.to_le_bytes());

    entry.extend_from_slice(&encode_utf16z(&canon));
    pad_to(&mut entry, 4);
    let sib_rel = entry.len() as u64;
    entry[0x10..0x18].copy_from_slice(&sib_rel.to_le_bytes());
    entry.extend_from_slice(&encode_utf16z(&sib_path));
    pad_to(&mut entry, 8);
    entry
}

fn build_minimal_asset_part_template() -> Vec<u8> {
    // Clean Elden Ring MSBE Asset Part (type 13) binary layout fallback if a map has zero existing Assets.
    // Header = 0xA8 bytes + EntityData (0x38) + Unk1 (0x20) + Unk2 (0x20) + AssetData (0x88) + GParam (0x30) + Unk8 (0x10)
    let mut buf = vec![0u8; 0xA8];
    buf[0x0C..0x10].copy_from_slice(&PART_TYPE_ASSET.to_le_bytes());
    buf[0x38..0x3C].copy_from_slice(&1.0f32.to_le_bytes());
    buf[0x3C..0x40].copy_from_slice(&1.0f32.to_le_bytes());
    buf[0x40..0x44].copy_from_slice(&1.0f32.to_le_bytes());
    buf[0x44..0x48].copy_from_slice(&(-1i32).to_le_bytes());
    buf[0x48..0x4C].copy_from_slice(&(-1i32).to_le_bytes());

    let name_rel = buf.len() as u64;
    buf[0x00..0x08].copy_from_slice(&name_rel.to_le_bytes());
    buf.extend_from_slice(&encode_utf16z("AEG099_901_0001"));
    pad_to(&mut buf, 4);

    let sib_rel = buf.len() as u64;
    buf[0x18..0x20].copy_from_slice(&sib_rel.to_le_bytes());
    buf.extend_from_slice(&encode_utf16z(""));
    pad_to(&mut buf, 8);

    let ent_rel = buf.len() as u64;
    buf[0x50..0x58].copy_from_slice(&ent_rel.to_le_bytes());
    buf.resize(buf.len() + 0x38, 0);

    let type_rel = buf.len() as u64;
    buf[0x68..0x70].copy_from_slice(&type_rel.to_le_bytes());
    let mut asset_data = vec![0u8; 0x88];
    // Standard AssetData defaults: sfxParamRelativeID = -1, modelDispMask = -1
    asset_data[0x00..0x04].copy_from_slice(&(-1i32).to_le_bytes());
    asset_data[0x04..0x08].copy_from_slice(&(-1i32).to_le_bytes());
    buf.extend_from_slice(&asset_data);

    pad_to(&mut buf, 8);
    buf
}

impl MsbeDocument {
    /// Losslessly append a new `PART_TYPE_ASSET` (`AEG`) instance to this `.msb.dcx` document.
    ///
    /// - Reuses an existing `MODEL_PARAM_ST` entry if `model_name` already exists (incrementing
    ///   its `instance_count`), or appends a clean new Asset model entry otherwise.
    /// - Clones an existing static `Asset` part from this map as a byte-exact template so every
    ///   map-specific drawgroup / GParam / AssetData sub-struct stays 100% valid for `eldenring.exe`.
    /// - Preserves every untouched `EVENT`, `REGION`, `ROUTE`, `LAYER`, `MODEL`, and `PART` entry
    ///   byte-for-byte with zero index drift!
    pub fn append_asset_part(
        &mut self,
        model_name: &str,
        part_name: &str,
        position: [f32; 3],
        rotation: [f32; 3],
        scale: [f32; 3],
        entity_id: u32,
    ) -> Result<MsbeAppendReport> {
        let canon_model = canonical_aeg_model_name(model_name);
        let mut sections = parse_raw_sections(&self.raw)?;

        // 1. Locate or append model in MODEL_PARAM_ST
        let model_sec = sections
            .iter_mut()
            .find(|s| s.name == "MODEL_PARAM_ST")
            .ok_or_else(|| anyhow!("MSBE 缺少 MODEL_PARAM_ST 段"))?;

        let mut existing_model_idx: Option<usize> = None;
        let mut asset_model_count = 0u32;
        for (idx, entry) in model_sec.entries.iter().enumerate() {
            if entry.len() < 0x1C {
                continue;
            }
            let mtype = read_u32(entry, 0x08).unwrap_or(0);
            if mtype == PART_TYPE_ASSET {
                asset_model_count += 1;
            }
            let nrel = read_u64(entry, 0x00).unwrap_or(0) as usize;
            let nm = read_utf16z(entry, nrel);
            if nm.eq_ignore_ascii_case(&canon_model) && mtype == PART_TYPE_ASSET {
                existing_model_idx = Some(idx);
            }
        }

        let (model_index, model_created) = if let Some(idx) = existing_model_idx {
            let entry = &mut model_sec.entries[idx];
            if entry.len() >= 0x1C {
                let cur = read_u32(entry, 0x18).unwrap_or(0);
                entry[0x18..0x1C].copy_from_slice(&(cur.saturating_add(1)).to_le_bytes());
            }
            (idx, false)
        } else {
            let idx = model_sec.entries.len();
            model_sec
                .entries
                .push(build_asset_model_entry(&canon_model, asset_model_count));
            (idx, true)
        };

        // 2. Clone a clean static Asset part template from PARTS_PARAM_ST
        let part_sec = sections
            .iter_mut()
            .find(|s| s.name == "PARTS_PARAM_ST")
            .ok_or_else(|| anyhow!("MSBE 缺少 PARTS_PARAM_ST 段"))?;

        let mut existing_asset_parts = 0i32;
        let mut max_inst_id = 9000u32;
        let mut template_entry: Option<Vec<u8>> = None;
        let mut fallback_asset_entry: Option<Vec<u8>> = None;

        for entry in &part_sec.entries {
            if entry.len() < 0x70 {
                continue;
            }
            let ptype = read_u32(entry, 0x0C).unwrap_or(0);
            if ptype == PART_TYPE_ASSET {
                existing_asset_parts += 1;
                let iid = read_u32(entry, 0x08).unwrap_or(0);
                if iid >= max_inst_id && iid < 99_000 {
                    max_inst_id = iid + 1;
                }
                if fallback_asset_entry.is_none() {
                    fallback_asset_entry = Some(entry.clone());
                }
                let ent_rel = read_u64(entry, 0x50).unwrap_or(0) as usize;
                let eid = if ent_rel > 0 && ent_rel + 4 <= entry.len() {
                    read_u32(entry, ent_rel).unwrap_or(1)
                } else {
                    1
                };
                if template_entry.is_none() && eid == 0 {
                    template_entry = Some(entry.clone());
                }
            }
        }

        let mut new_part = template_entry
            .or(fallback_asset_entry)
            .unwrap_or_else(build_minimal_asset_part_template);

        // Append unique UTF-16Z part name at the end of the cloned part slice so zero internal offsets shift!
        pad_to(&mut new_part, 4);
        let new_name_rel = new_part.len() as u64;
        let final_part_name = if part_name.trim().is_empty() {
            format!("{canon_model}_{:04}", existing_asset_parts + 1)
        } else {
            part_name.trim().to_owned()
        };
        new_part.extend_from_slice(&encode_utf16z(&final_part_name));
        pad_to(&mut new_part, 8);

        // Patch part header fields
        new_part[0x00..0x08].copy_from_slice(&new_name_rel.to_le_bytes());
        new_part[0x08..0x0C].copy_from_slice(&max_inst_id.to_le_bytes());
        new_part[0x0C..0x10].copy_from_slice(&PART_TYPE_ASSET.to_le_bytes());
        new_part[0x10..0x14].copy_from_slice(&existing_asset_parts.to_le_bytes());
        new_part[0x14..0x18].copy_from_slice(&(model_index as i32).to_le_bytes());
        for i in 0..3 {
            new_part[0x20 + i * 4..0x24 + i * 4].copy_from_slice(&position[i].to_le_bytes());
            new_part[0x2C + i * 4..0x30 + i * 4].copy_from_slice(&rotation[i].to_le_bytes());
            new_part[0x38 + i * 4..0x3C + i * 4].copy_from_slice(&scale[i].to_le_bytes());
        }

        // Clean EntityData: set requested entity_id and zero out cloned entity_group_ids so no quest/event collides!
        let ent_rel = read_u64(&new_part, 0x50).unwrap_or(0) as usize;
        if ent_rel > 0 && ent_rel + 4 <= new_part.len() {
            new_part[ent_rel..ent_rel + 4].copy_from_slice(&entity_id.to_le_bytes());
            // EntityGroupIDs live at ent_rel + 0x0C (8 × u32 = 32 bytes) in Elden Ring MSBE
            if ent_rel + 0x2C <= new_part.len() {
                for slot in 0..8 {
                    let off = ent_rel + 0x0C + slot * 4;
                    new_part[off..off + 4].copy_from_slice(&0u32.to_le_bytes());
                }
            }
        }

        let part_index = part_sec.entries.len();
        part_sec.entries.push(new_part);

        // 3. Rebuild full MSBE binary cleanly and re-parse to keep in-memory indices exact
        let rebuilt = serialize_raw_sections(&self.raw, &sections);
        *self = MsbeDocument::parse(rebuilt, self.codec.clone())?;

        Ok(MsbeAppendReport {
            model_name: canon_model,
            model_index,
            model_created,
            part_name: final_part_name,
            part_index,
            position,
            rotation,
            scale,
            entity_id,
            total_models: self.models.len(),
            total_parts: self.parts.len(),
        })
    }
}

/// High-level helper: load a map `.msb.dcx` via `EldenVfs` (respecting `output_dir -> mod_a -> vanilla`
/// overlay priority), either update an existing part's transform in-place OR append a new `AEG` part,
/// and write the patched `.msb.dcx` to `{output_mod_dir}/mod/map/mapstudio/{map_id}.msb.dcx`.
#[allow(clippy::too_many_arguments)]
pub fn place_asset_in_map_vfs(
    vfs: &EldenVfs,
    output_mod_dir: &Path,
    map_id: &str,
    model_name: &str,
    part_name: Option<&str>,
    update_existing_part_name: Option<&str>,
    position: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
    entity_id: u32,
    tc: &ExternalToolchain,
) -> Result<PlaceAssetReport> {
    let clean_id = map_id.trim().trim_end_matches(".msb.dcx");
    let msb_rel = format!("map/mapstudio/{clean_id}.msb.dcx");
    let (msb_bytes, _) = vfs.read_file(&msb_rel)?;
    let mut doc = MsbeDocument::from_dcx_bytes(&msb_bytes, tc)?;

    let out_msb = if output_mod_dir.ends_with("mapstudio") {
        output_mod_dir.join(format!("{clean_id}.msb.dcx"))
    } else if output_mod_dir.ends_with("mod") {
        output_mod_dir
            .join("map")
            .join("mapstudio")
            .join(format!("{clean_id}.msb.dcx"))
    } else {
        output_mod_dir
            .join("mod")
            .join("map")
            .join("mapstudio")
            .join(format!("{clean_id}.msb.dcx"))
    };

    if let Some(existing_name) = update_existing_part_name.filter(|s| !s.trim().is_empty()) {
        let p = doc
            .parts
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(existing_name.trim()))
            .ok_or_else(|| anyhow!("地图 {clean_id} 中未找到部件 `{existing_name}`"))?
            .clone();
        doc.apply_patches(&[MsbePatchOp::SetPartTransform {
            part_index: p.index,
            position,
            rotation,
            scale,
        }])?;
        let written_bytes = doc.save_dcx(&out_msb, tc)?;
        return Ok(PlaceAssetReport {
            map_id: clean_id.to_owned(),
            written_msb_path: clean_path_display(&out_msb),
            compressed_bytes: written_bytes,
            mode: "updated".into(),
            model_name: p.model_name.unwrap_or_else(|| canonical_aeg_model_name(model_name)),
            part_name: p.name,
            model_created: false,
            position,
            rotation,
            scale,
            entity_id: p.entity_id,
            total_parts: doc.parts.len(),
        });
    }

    let pname = part_name.unwrap_or("");
    let rep = doc.append_asset_part(model_name, pname, position, rotation, scale, entity_id)?;
    let written_bytes = doc.save_dcx(&out_msb, tc)?;

    Ok(PlaceAssetReport {
        map_id: clean_id.to_owned(),
        written_msb_path: clean_path_display(&out_msb),
        compressed_bytes: written_bytes,
        mode: "appended".into(),
        model_name: rep.model_name,
        part_name: rep.part_name,
        model_created: rep.model_created,
        position: rep.position,
        rotation: rep.rotation,
        scale: rep.scale,
        entity_id: rep.entity_id,
        total_parts: rep.total_parts,
    })
}
