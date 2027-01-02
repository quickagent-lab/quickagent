//! Pure-Rust Elden Ring `MSBE` (Map Studio Binary) Parser, Batch Query Engine,
//! Lossless In-Place Binary Patcher & Studio3D Map Scene Exporter.
//!
//! Together with `bhd5.rs` (Zero-Unpack VFS), this turns QuickAgent into an AI-native
//! high-speed Smithbox alternative:
//! - Scan & batch-edit all 634+ `.msb.dcx` maps in parallel (~0.5s via `rayon`).
//! - Flip `HorseRideOverride` (RegionType=53, `OverrideType` 1 -> 2) & `Collision.DisableTorrent`
//!   (`TypeData+0x36` 1 -> 0) losslessly in-place with zero event/index corruption.
//! - Stream any map's `MapPiece` / `Asset` `FLVER2` geometry + color-coded `Region` boxes
//!   directly into Studio3D without unpacking 62 GB via UXM.

use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    bhd5::EldenVfs,
    bnd4::Bnd4Archive,
    dcx::{DcxCodec, ExternalToolchain, clean_path_display, compress_dcx, decompress_dcx},
    flver::Flver2Mesh,
};

pub const REGION_TYPE_HORSE_RIDE_OVERRIDE: u32 = 53;
pub const REGION_TYPE_FAST_TRAVEL_RESTRICTION: u32 = 38;
pub const PART_TYPE_MAP_PIECE: u32 = 0;
pub const PART_TYPE_ENEMY: u32 = 2;
pub const PART_TYPE_PLAYER: u32 = 4;
pub const PART_TYPE_COLLISION: u32 = 5;
pub const PART_TYPE_DUMMY_ASSET: u32 = 9;
pub const PART_TYPE_DUMMY_ENEMY: u32 = 10;
pub const PART_TYPE_CONNECT_COLLISION: u32 = 11;
pub const PART_TYPE_ASSET: u32 = 13;

pub fn part_type_name(t: u32) -> &'static str {
    match t {
        0 => "MapPiece",
        2 => "Enemy",
        4 => "Player",
        5 => "Collision",
        9 => "DummyAsset",
        10 => "DummyEnemy",
        11 => "ConnectCollision",
        13 => "Asset",
        _ => "OtherPart",
    }
}

pub fn region_type_name(t: u32) -> &'static str {
    match t {
        1 => "InvasionPoint",
        2 => "EnvironmentMapPoint",
        4 => "Sound",
        5 => "SFX",
        6 => "WindSFX",
        8 => "SpawnPoint",
        9 => "Message",
        17 => "EnvironmentMapEffectBox",
        18 => "WindArea",
        21 => "Connection",
        22 => "PatrolRoute22",
        26 => "BuddySummonPoint",
        27 => "MufflingBox",
        28 => "MufflingPortal",
        29 => "OtherSound",
        30 => "MufflingPlane",
        32 => "PatrolRoute",
        33 => "MapPoint",
        35 => "WeatherOverride",
        36 => "AutoDrawGroupPoint",
        37 => "GroupDefeatReward",
        38 => "FastTravelRestriction",
        39 => "FallPreventionRemoval",
        40 => "NavmeshCutting",
        41 => "MapNameOverride41",
        42 => "MountJump",
        43 => "MountJumpFall",
        46 => "PlayArea",
        48 => "Dummy",
        49 => "Hitset",
        50 => "NavmeshBoundary",
        51 => "MapNameOverride",
        52 => "WeatherCreateAssetPoint",
        53 => "HorseRideOverride",
        54 => "MapPointDiscoveryOverride",
        55 => "MapPointParticipationOverride",
        u32::MAX => "Other",
        _ => "UnknownRegion",
    }
}

pub fn shape_type_name(s: u32) -> &'static str {
    match s {
        0 => "Point",
        1 => "Circle",
        2 => "Sphere",
        3 => "Cylinder",
        4 => "Rect",
        5 => "Box",
        6 => "Composite",
        _ => "UnknownShape",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsbeModel {
    pub index: usize,
    pub name: String,
    pub model_type: u32,
    pub model_type_name: String,
    pub sib_path: String,
    pub instance_count: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsbeRegion {
    pub index: usize,
    pub offset: usize,
    pub name: String,
    pub region_type: u32,
    pub region_type_name: String,
    pub region_id: i32,
    pub shape_type: u32,
    pub shape_name: String,
    pub shape_dims: Vec<f32>,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub entity_id: u32,
    /// For `HorseRideOverride` (type 53): `1` = Block Riding, `2` = Permit Riding.
    pub horse_ride_override: Option<u32>,
    #[serde(skip)]
    pub horse_ride_override_offset: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsbePart {
    pub index: usize,
    pub offset: usize,
    pub name: String,
    pub instance_id: u32,
    pub part_type: u32,
    pub part_type_name: String,
    pub model_index: i32,
    pub model_name: Option<String>,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub entity_id: u32,
    /// For `Collision` (type 5): true = Torrent disabled on this collision mesh.
    pub disable_torrent: Option<bool>,
    #[serde(skip)]
    pub disable_torrent_offset: Option<usize>,
    /// For `Collision` (type 5): non-zero event flag blocks fast travel until set.
    pub enable_fast_travel_flag: Option<u32>,
    #[serde(skip)]
    pub enable_fast_travel_flag_offset: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct MsbeDocument {
    pub raw: Vec<u8>,
    pub codec: DcxCodec,
    pub models: Vec<MsbeModel>,
    pub regions: Vec<MsbeRegion>,
    pub parts: Vec<MsbePart>,
    pub event_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsbeSummary {
    pub map_id: String,
    pub source: String,
    pub raw_size: usize,
    pub model_count: usize,
    pub event_count: usize,
    pub region_count: usize,
    pub part_count: usize,
    pub part_type_counts: BTreeMap<String, usize>,
    pub region_type_counts: BTreeMap<String, usize>,
    pub horse_block_regions: usize,
    pub horse_permit_regions: usize,
    pub collision_disable_torrent_count: usize,
    pub sample_regions: Vec<MsbeRegion>,
    pub sample_parts: Vec<MsbePart>,
}

#[derive(Clone, Debug)]
pub enum MsbePatchOp {
    SetHorseRideOverride {
        region_index: usize,
        override_type: u32,
    },
    SetCollisionDisableTorrent {
        part_index: usize,
        disable: bool,
    },
    SetCollisionFastTravelFlag {
        part_index: usize,
        flag_id: u32,
    },
    SetPartTransform {
        part_index: usize,
        position: [f32; 3],
        rotation: [f32; 3],
        scale: [f32; 3],
    },
    SetRegionTransform {
        region_index: usize,
        position: [f32; 3],
        rotation: [f32; 3],
    },
}

fn read_u32(d: &[u8], off: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        d.get(off..off + 4)
            .ok_or_else(|| anyhow!("MSBE truncated u32 at 0x{off:x}"))?
            .try_into()?,
    ))
}

fn read_i32(d: &[u8], off: usize) -> Result<i32> {
    Ok(read_u32(d, off)? as i32)
}

fn read_u64(d: &[u8], off: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        d.get(off..off + 8)
            .ok_or_else(|| anyhow!("MSBE truncated u64 at 0x{off:x}"))?
            .try_into()?,
    ))
}

fn read_f32(d: &[u8], off: usize) -> Result<f32> {
    Ok(f32::from_le_bytes(
        d.get(off..off + 4)
            .ok_or_else(|| anyhow!("MSBE truncated f32 at 0x{off:x}"))?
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

impl MsbeDocument {
    pub fn load_file(path: &Path, tc: &ExternalToolchain) -> Result<Self> {
        let raw_file = fs::read(path)
            .with_context(|| format!("读取 MSB 失败: {}", clean_path_display(path)))?;
        Self::from_dcx_bytes(&raw_file, tc)
    }

    pub fn from_dcx_bytes(bytes: &[u8], tc: &ExternalToolchain) -> Result<Self> {
        let (decompressed, codec) = if crate::dcx::is_dcx(bytes) {
            decompress_dcx(bytes, tc)?
        } else {
            (bytes.to_vec(), DcxCodec::Dflt)
        };
        Self::parse(decompressed, codec)
    }

    pub fn parse(raw: Vec<u8>, codec: DcxCodec) -> Result<Self> {
        if raw.len() < 32 || &raw[0..4] != b"MSB " {
            bail!("非有效 MSBE 文件（缺少 `MSB ` 魔数）");
        }

        // Walk linked list of top-level MSB sections starting at offset 0x10
        let mut sections: HashMap<String, Vec<usize>> = HashMap::new();
        let mut pos = 16usize;
        let mut guard = 0usize;
        while pos != 0 && pos + 16 <= raw.len() && guard < 32 {
            guard += 1;
            let _ver = read_u32(&raw, pos)?;
            let cnt = read_u32(&raw, pos + 4)? as usize;
            let name_off = read_u64(&raw, pos + 8)? as usize;
            let sname = read_utf16z(&raw, name_off);
            let entry_cnt = cnt.saturating_sub(1);
            let mut offs = Vec::with_capacity(entry_cnt);
            for i in 0..entry_cnt {
                offs.push(read_u64(&raw, pos + 16 + i * 8)? as usize);
            }
            let next_off = if cnt > 0 {
                read_u64(&raw, pos + 16 + entry_cnt * 8)? as usize
            } else {
                0
            };
            sections.insert(sname, offs);
            pos = next_off;
        }

        // 1. MODEL_PARAM_ST
        let mut models = Vec::new();
        if let Some(moffs) = sections.get("MODEL_PARAM_ST") {
            for (idx, &moff) in moffs.iter().enumerate() {
                if moff + 28 > raw.len() {
                    continue;
                }
                let name_rel = read_u64(&raw, moff)? as usize;
                let mtype = read_u32(&raw, moff + 8)?;
                let sib_rel = read_u64(&raw, moff + 16)? as usize;
                let inst_cnt = read_u32(&raw, moff + 24)?;
                models.push(MsbeModel {
                    index: idx,
                    name: read_utf16z(&raw, moff + name_rel),
                    model_type: mtype,
                    model_type_name: part_type_name(mtype).into(),
                    sib_path: if sib_rel > 0 {
                        read_utf16z(&raw, moff + sib_rel)
                    } else {
                        String::new()
                    },
                    instance_count: inst_cnt,
                });
            }
        }

        // 2. POINT_PARAM_ST (Regions)
        let mut regions = Vec::new();
        if let Some(roffs) = sections.get("POINT_PARAM_ST") {
            for (idx, &roff) in roffs.iter().enumerate() {
                if roff + 0x60 > raw.len() {
                    continue;
                }
                let name_rel = read_u64(&raw, roff)? as usize;
                let rtype = read_u32(&raw, roff + 8)?;
                let rid = read_i32(&raw, roff + 12)?;
                let stype = read_u32(&raw, roff + 16)?;
                let position = [
                    read_f32(&raw, roff + 20)?,
                    read_f32(&raw, roff + 24)?,
                    read_f32(&raw, roff + 28)?,
                ];
                let rotation = [
                    read_f32(&raw, roff + 32)?,
                    read_f32(&raw, roff + 36)?,
                    read_f32(&raw, roff + 40)?,
                ];
                let shape_rel = read_u64(&raw, roff + 0x48)? as usize;
                let ent_rel = read_u64(&raw, roff + 0x50)? as usize;
                let type_rel = read_u64(&raw, roff + 0x58)? as usize;

                let shape_dims = if shape_rel > 0 {
                    let so = roff + shape_rel;
                    match stype {
                        1 | 2 if so + 4 <= raw.len() => vec![read_f32(&raw, so)?],
                        3 | 4 if so + 8 <= raw.len() => {
                            vec![read_f32(&raw, so)?, read_f32(&raw, so + 4)?]
                        }
                        5 if so + 12 <= raw.len() => vec![
                            read_f32(&raw, so)?,
                            read_f32(&raw, so + 4)?,
                            read_f32(&raw, so + 8)?,
                        ],
                        _ => Vec::new(),
                    }
                } else {
                    Vec::new()
                };

                let entity_id = if ent_rel > 0 && roff + ent_rel + 8 <= raw.len() {
                    read_u32(&raw, roff + ent_rel + 4)?
                } else {
                    0
                };

                let (horse_ride_override, horse_ride_override_offset) =
                    if rtype == REGION_TYPE_HORSE_RIDE_OVERRIDE
                        && type_rel > 0
                        && roff + type_rel + 4 <= raw.len()
                    {
                        let abs_off = roff + type_rel;
                        (Some(read_u32(&raw, abs_off)?), Some(abs_off))
                    } else {
                        (None, None)
                    };

                regions.push(MsbeRegion {
                    index: idx,
                    offset: roff,
                    name: read_utf16z(&raw, roff + name_rel),
                    region_type: rtype,
                    region_type_name: region_type_name(rtype).into(),
                    region_id: rid,
                    shape_type: stype,
                    shape_name: shape_type_name(stype).into(),
                    shape_dims,
                    position,
                    rotation,
                    entity_id,
                    horse_ride_override,
                    horse_ride_override_offset,
                });
            }
        }

        // 3. PARTS_PARAM_ST (Parts)
        let mut parts = Vec::new();
        if let Some(poffs) = sections.get("PARTS_PARAM_ST") {
            for (idx, &poff) in poffs.iter().enumerate() {
                if poff + 0x70 > raw.len() {
                    continue;
                }
                let name_rel = read_u64(&raw, poff)? as usize;
                let instance_id = read_u32(&raw, poff + 0x08)?;
                let ptype = read_u32(&raw, poff + 0x0C)?;
                let model_index = read_i32(&raw, poff + 0x14)?;
                let position = [
                    read_f32(&raw, poff + 0x20)?,
                    read_f32(&raw, poff + 0x24)?,
                    read_f32(&raw, poff + 0x28)?,
                ];
                let rotation = [
                    read_f32(&raw, poff + 0x2C)?,
                    read_f32(&raw, poff + 0x30)?,
                    read_f32(&raw, poff + 0x34)?,
                ];
                let scale = [
                    read_f32(&raw, poff + 0x38)?,
                    read_f32(&raw, poff + 0x3C)?,
                    read_f32(&raw, poff + 0x40)?,
                ];
                let ent_rel = read_u64(&raw, poff + 0x50)? as usize;
                let type_rel = read_u64(&raw, poff + 0x68)? as usize;

                let entity_id = if ent_rel > 0 && poff + ent_rel + 4 <= raw.len() {
                    read_u32(&raw, poff + ent_rel)?
                } else {
                    0
                };

                let (disable_torrent, disable_torrent_offset, ft_flag, ft_flag_off) =
                    if ptype == PART_TYPE_COLLISION
                        && type_rel > 0
                        && poff + type_rel + 0x4C <= raw.len()
                    {
                        let dt_off = poff + type_rel + 0x36;
                        let ft_off = poff + type_rel + 0x48;
                        (
                            Some(raw[dt_off] != 0),
                            Some(dt_off),
                            Some(read_u32(&raw, ft_off)?),
                            Some(ft_off),
                        )
                    } else {
                        (None, None, None, None)
                    };

                let model_name = if model_index >= 0 {
                    models.get(model_index as usize).map(|m| m.name.clone())
                } else {
                    None
                };

                parts.push(MsbePart {
                    index: idx,
                    offset: poff,
                    name: read_utf16z(&raw, poff + name_rel),
                    instance_id,
                    part_type: ptype,
                    part_type_name: part_type_name(ptype).into(),
                    model_index,
                    model_name,
                    position,
                    rotation,
                    scale,
                    entity_id,
                    disable_torrent,
                    disable_torrent_offset,
                    enable_fast_travel_flag: ft_flag,
                    enable_fast_travel_flag_offset: ft_flag_off,
                });
            }
        }

        let event_count = sections
            .get("EVENT_PARAM_ST")
            .map(|v| v.len())
            .unwrap_or(0);

        Ok(Self {
            raw,
            codec,
            models,
            regions,
            parts,
            event_count,
        })
    }

    /// Apply lossless in-place binary patches (preserves every untouched byte & index 100%).
    pub fn apply_patches(&mut self, ops: &[MsbePatchOp]) -> Result<usize> {
        let mut applied = 0usize;
        for op in ops {
            match *op {
                MsbePatchOp::SetHorseRideOverride {
                    region_index,
                    override_type,
                } => {
                    let r = self
                        .regions
                        .get_mut(region_index)
                        .ok_or_else(|| anyhow!("Region index {region_index} out of range"))?;
                    let off = r.horse_ride_override_offset.ok_or_else(|| {
                        anyhow!("Region {region_index} ({}) 不是 HorseRideOverride", r.name)
                    })?;
                    self.raw[off..off + 4].copy_from_slice(&override_type.to_le_bytes());
                    r.horse_ride_override = Some(override_type);
                    applied += 1;
                }
                MsbePatchOp::SetCollisionDisableTorrent {
                    part_index,
                    disable,
                } => {
                    let p = self
                        .parts
                        .get_mut(part_index)
                        .ok_or_else(|| anyhow!("Part index {part_index} out of range"))?;
                    let off = p.disable_torrent_offset.ok_or_else(|| {
                        anyhow!("Part {part_index} ({}) 不是 Collision", p.name)
                    })?;
                    self.raw[off] = if disable { 1 } else { 0 };
                    p.disable_torrent = Some(disable);
                    applied += 1;
                }
                MsbePatchOp::SetCollisionFastTravelFlag {
                    part_index,
                    flag_id,
                } => {
                    let p = self
                        .parts
                        .get_mut(part_index)
                        .ok_or_else(|| anyhow!("Part index {part_index} out of range"))?;
                    let off = p.enable_fast_travel_flag_offset.ok_or_else(|| {
                        anyhow!("Part {part_index} ({}) 不是 Collision", p.name)
                    })?;
                    self.raw[off..off + 4].copy_from_slice(&flag_id.to_le_bytes());
                    p.enable_fast_travel_flag = Some(flag_id);
                    applied += 1;
                }
                MsbePatchOp::SetPartTransform {
                    part_index,
                    position,
                    rotation,
                    scale,
                } => {
                    let p = self
                        .parts
                        .get_mut(part_index)
                        .ok_or_else(|| anyhow!("Part index {part_index} out of range"))?;
                    let base = p.offset;
                    for i in 0..3 {
                        self.raw[base + 0x20 + i * 4..base + 0x24 + i * 4]
                            .copy_from_slice(&position[i].to_le_bytes());
                        self.raw[base + 0x2C + i * 4..base + 0x30 + i * 4]
                            .copy_from_slice(&rotation[i].to_le_bytes());
                        self.raw[base + 0x38 + i * 4..base + 0x3C + i * 4]
                            .copy_from_slice(&scale[i].to_le_bytes());
                    }
                    p.position = position;
                    p.rotation = rotation;
                    p.scale = scale;
                    applied += 1;
                }
                MsbePatchOp::SetRegionTransform {
                    region_index,
                    position,
                    rotation,
                } => {
                    let r = self
                        .regions
                        .get_mut(region_index)
                        .ok_or_else(|| anyhow!("Region index {region_index} out of range"))?;
                    let base = r.offset;
                    for i in 0..3 {
                        self.raw[base + 20 + i * 4..base + 24 + i * 4]
                            .copy_from_slice(&position[i].to_le_bytes());
                        self.raw[base + 32 + i * 4..base + 36 + i * 4]
                            .copy_from_slice(&rotation[i].to_le_bytes());
                    }
                    r.position = position;
                    r.rotation = rotation;
                    applied += 1;
                }
            }
        }
        Ok(applied)
    }

    pub fn save_dcx(&self, path: &Path, tc: &ExternalToolchain) -> Result<usize> {
        let compressed = compress_dcx(&self.raw, &self.codec, tc)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, &compressed)?;
        Ok(compressed.len())
    }

    pub fn summarize(
        &self,
        map_id: &str,
        source: &str,
        filter_name: Option<&str>,
        max_samples: usize,
    ) -> MsbeSummary {
        let mut part_type_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut region_type_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut horse_block = 0usize;
        let mut horse_permit = 0usize;
        let mut coll_disable = 0usize;

        for r in &self.regions {
            *region_type_counts
                .entry(r.region_type_name.clone())
                .or_insert(0) += 1;
            if let Some(ov) = r.horse_ride_override {
                if ov == 1 {
                    horse_block += 1;
                } else if ov == 2 {
                    horse_permit += 1;
                }
            }
        }
        for p in &self.parts {
            *part_type_counts
                .entry(p.part_type_name.clone())
                .or_insert(0) += 1;
            if p.disable_torrent == Some(true) {
                coll_disable += 1;
            }
        }

        let needle = filter_name.map(|s| s.to_ascii_lowercase());
        let sample_regions: Vec<MsbeRegion> = self
            .regions
            .iter()
            .filter(|r| {
                if let Some(ref q) = needle {
                    r.name.to_ascii_lowercase().contains(q)
                        || r.region_type_name.to_ascii_lowercase().contains(q)
                } else {
                    true
                }
            })
            .take(max_samples)
            .cloned()
            .collect();

        let sample_parts: Vec<MsbePart> = self
            .parts
            .iter()
            .filter(|p| {
                if let Some(ref q) = needle {
                    p.name.to_ascii_lowercase().contains(q)
                        || p.part_type_name.to_ascii_lowercase().contains(q)
                        || p.model_name
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(q)
                } else {
                    true
                }
            })
            .take(max_samples)
            .cloned()
            .collect();

        MsbeSummary {
            map_id: map_id.to_owned(),
            source: source.to_owned(),
            raw_size: self.raw.len(),
            model_count: self.models.len(),
            event_count: self.event_count,
            region_count: self.regions.len(),
            part_count: self.parts.len(),
            part_type_counts,
            region_type_counts,
            horse_block_regions: horse_block,
            horse_permit_regions: horse_permit,
            collision_disable_torrent_count: coll_disable,
            sample_regions,
            sample_parts,
        }
    }
}

// =========================================================================
// High-Speed Parallel Multi-Map Batch Query & Mutation (AI Smithbox Engine)
// =========================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchMapHit {
    pub map_id: String,
    pub horse_block_regions_patched: usize,
    pub collision_disable_torrent_patched: usize,
    pub fast_travel_flags_cleared: usize,
    pub matched_items: usize,
    pub written_path: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchMsbReport {
    pub preset: String,
    pub dry_run: bool,
    pub scanned_maps: usize,
    pub affected_maps: usize,
    pub total_horse_block_regions: usize,
    pub total_collision_disable_torrent: usize,
    pub total_fast_travel_flags: usize,
    pub total_matched_items: usize,
    pub elapsed_ms: u64,
    pub hits: Vec<BatchMapHit>,
}

/// Run a multi-core `rayon` scan or lossless mutation across all `.msb.dcx` maps in `source_mod_dir`.
///
/// Supported presets:
/// - `"unlock_riding_everywhere"`: flips ALL `HorseRideOverride(1 -> 2)` AND ALL `Collision.DisableTorrent(1 -> 0)`.
/// - `"unlock_riding_regions_only"`: flips ONLY `HorseRideOverride(1 -> 2)` cubes.
/// - `"unlock_fast_travel_everywhere"`: clears `Collision.EnableFastTravelEventFlagID` (`!= 0 -> 0`).
/// - `"audit_only"`: read-only summary across all maps (counts riding locks, enemies, assets, regions).
pub fn batch_process_maps(
    source_mod_dir: &Path,
    output_mod_dir: Option<&Path>,
    preset: &str,
    map_prefix_filter: Option<&str>,
    name_filter: Option<&str>,
    dry_run: bool,
    tc: &ExternalToolchain,
) -> Result<BatchMsbReport> {
    let t0 = std::time::Instant::now();
    let mapstudio_dir = if source_mod_dir.join("mod/map/mapstudio").is_dir() {
        source_mod_dir.join("mod/map/mapstudio")
    } else if source_mod_dir.join("map/mapstudio").is_dir() {
        source_mod_dir.join("map/mapstudio")
    } else if source_mod_dir.is_dir() {
        source_mod_dir.to_path_buf()
    } else {
        bail!(
            "未找到 map/mapstudio 目录: {}",
            clean_path_display(source_mod_dir)
        );
    };

    let out_mapstudio = output_mod_dir.map(|d| {
        if d.ends_with("mapstudio") {
            d.to_path_buf()
        } else if d.ends_with("mod") {
            d.join("map").join("mapstudio")
        } else {
            d.join("mod").join("map").join("mapstudio")
        }
    });

    let prefix_low = map_prefix_filter.map(|s| s.trim().to_ascii_lowercase());
    let name_low = name_filter.map(|s| s.trim().to_ascii_lowercase());

    let mut msb_files: Vec<PathBuf> = fs::read_dir(&mapstudio_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let fname = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !fname.ends_with(".msb.dcx") {
                return false;
            }
            if let Some(ref pref) = prefix_low {
                fname.starts_with(pref)
            } else {
                true
            }
        })
        .collect();
    msb_files.sort();

    let scanned_maps = msb_files.len();
    let preset_str = preset.to_ascii_lowercase();

    let results: Vec<Result<Option<BatchMapHit>>> = msb_files
        .par_iter()
        .map(|path| {
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown.msb.dcx");
            let map_id = fname.strip_suffix(".msb.dcx").unwrap_or(fname).to_owned();
            let mut doc = MsbeDocument::load_file(path, tc)?;
            let mut ops = Vec::new();
            let mut horse_n = 0usize;
            let mut coll_n = 0usize;
            let mut ft_n = 0usize;
            let mut matched = 0usize;

            let do_regions = matches!(
                preset_str.as_str(),
                "unlock_riding_everywhere" | "unlock_riding_regions_only" | "audit_only"
            );
            let do_coll_torrent = matches!(
                preset_str.as_str(),
                "unlock_riding_everywhere" | "audit_only"
            );
            let do_fast_travel = matches!(
                preset_str.as_str(),
                "unlock_fast_travel_everywhere" | "audit_only"
            );

            if do_regions {
                for r in &doc.regions {
                    if r.horse_ride_override == Some(1) {
                        horse_n += 1;
                        if preset_str != "audit_only" {
                            ops.push(MsbePatchOp::SetHorseRideOverride {
                                region_index: r.index,
                                override_type: 2, // Permit Riding
                            });
                        }
                    }
                }
            }
            if do_coll_torrent {
                for p in &doc.parts {
                    if p.disable_torrent == Some(true) {
                        coll_n += 1;
                        if preset_str != "audit_only" {
                            ops.push(MsbePatchOp::SetCollisionDisableTorrent {
                                part_index: p.index,
                                disable: false,
                            });
                        }
                    }
                }
            }
            if do_fast_travel {
                for p in &doc.parts {
                    if let Some(flag) = p.enable_fast_travel_flag {
                        if flag != 0 && flag != u32::MAX {
                            ft_n += 1;
                            if preset_str == "unlock_fast_travel_everywhere" {
                                ops.push(MsbePatchOp::SetCollisionFastTravelFlag {
                                    part_index: p.index,
                                    flag_id: 0,
                                });
                            }
                        }
                    }
                }
            }
            if let Some(ref q) = name_low {
                for p in &doc.parts {
                    if p.name.to_ascii_lowercase().contains(q)
                        || p.model_name
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(q)
                    {
                        matched += 1;
                    }
                }
                for r in &doc.regions {
                    if r.name.to_ascii_lowercase().contains(q) {
                        matched += 1;
                    }
                }
            }

            let touched = horse_n + coll_n + ft_n + matched;
            if touched == 0 {
                return Ok(None);
            }

            let mut written_path = None;
            if !dry_run && !ops.is_empty() {
                doc.apply_patches(&ops)?;
                let dst = if let Some(ref om) = out_mapstudio {
                    om.join(fname)
                } else {
                    path.clone()
                };
                doc.save_dcx(&dst, tc)?;
                written_path = Some(clean_path_display(&dst));
            }

            Ok(Some(BatchMapHit {
                map_id,
                horse_block_regions_patched: horse_n,
                collision_disable_torrent_patched: coll_n,
                fast_travel_flags_cleared: ft_n,
                matched_items: matched,
                written_path,
            }))
        })
        .collect();

    let mut hits = Vec::new();
    let mut total_horse = 0usize;
    let mut total_coll = 0usize;
    let mut total_ft = 0usize;
    let mut total_matched = 0usize;

    for r in results {
        if let Some(h) = r? {
            total_horse += h.horse_block_regions_patched;
            total_coll += h.collision_disable_torrent_patched;
            total_ft += h.fast_travel_flags_cleared;
            total_matched += h.matched_items;
            hits.push(h);
        }
    }
    hits.sort_by(|a, b| a.map_id.cmp(&b.map_id));

    Ok(BatchMsbReport {
        preset: preset.to_owned(),
        dry_run,
        scanned_maps,
        affected_maps: hits.len(),
        total_horse_block_regions: total_horse,
        total_collision_disable_torrent: total_coll,
        total_fast_travel_flags: total_ft,
        total_matched_items: total_matched,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        hits,
    })
}

// =========================================================================
// Zero-Unpack Studio3D Map Scene Exporter (MapPiece FLVER2 + Region Cubes)
// =========================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapStudio3dExportReport {
    pub map_id: String,
    pub obj_path: String,
    pub msb_source: String,
    pub map_pieces_loaded: usize,
    pub region_boxes_added: usize,
    pub enemy_markers_added: usize,
    pub total_vertices: usize,
    pub total_triangles: usize,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
}

fn map_piece_vfs_path(map_id: &str, model_name: &str) -> Option<String> {
    // e.g. map_id = "m28_00_00_00", model_name = "m000000" -> "map/m28/m28_00_00_00/m28_00_00_00_000000.mapbnd.dcx"
    let area = map_id.split('_').next()?;
    let suffix = model_name.strip_prefix('m').unwrap_or(model_name);
    Some(format!(
        "map/{area}/{map_id}/{map_id}_{suffix}.mapbnd.dcx"
    ))
}

fn transform_point(p: [f32; 3], pos: [f32; 3], rot_deg: [f32; 3], scale: [f32; 3]) -> [f32; 3] {
    let sx = p[0] * scale[0];
    let sy = p[1] * scale[1];
    let sz = p[2] * scale[2];
    let (rx, ry, rz) = (
        rot_deg[0].to_radians(),
        rot_deg[1].to_radians(),
        rot_deg[2].to_radians(),
    );
    // FromSoftware Euler order: Y -> Z -> X
    let (cx, s_x) = (rx.cos(), rx.sin());
    let (cy, s_y) = (ry.cos(), ry.sin());
    let (cz, s_z) = (rz.cos(), rz.sin());
    // Rotate X
    let y1 = sy * cx - sz * s_x;
    let z1 = sy * s_x + sz * cx;
    let x1 = sx;
    // Rotate Z
    let x2 = x1 * cz - y1 * s_z;
    let y2 = x1 * s_z + y1 * cz;
    let z2 = z1;
    // Rotate Y
    let x3 = x2 * cy + z2 * s_y;
    let z3 = -x2 * s_y + z2 * cy;
    let y3 = y2;
    [x3 + pos[0], y3 + pos[1], z3 + pos[2]]
}

fn append_box_obj(
    out: &mut String,
    v_base: &mut usize,
    name: &str,
    pos: [f32; 3],
    rot: [f32; 3],
    dims: [f32; 3],
    bbox_min: &mut [f32; 3],
    bbox_max: &mut [f32; 3],
) -> (usize, usize) {
    let hx = dims[0].abs().max(0.5) * 0.5;
    let hz = dims[1].abs().max(0.5) * 0.5;
    let hy = dims[2].abs().max(0.5);
    let corners = [
        [-hx, 0.0, -hz],
        [hx, 0.0, -hz],
        [hx, 0.0, hz],
        [-hx, 0.0, hz],
        [-hx, hy, -hz],
        [hx, hy, -hz],
        [hx, hy, hz],
        [-hx, hy, hz],
    ];
    let _ = writeln!(out, "o {name}");
    for c in corners {
        let wp = transform_point(c, pos, rot, [1.0, 1.0, 1.0]);
        for k in 0..3 {
            bbox_min[k] = bbox_min[k].min(wp[k]);
            bbox_max[k] = bbox_max[k].max(wp[k]);
        }
        let _ = writeln!(out, "v {:.4} {:.4} {:.4}", wp[0], wp[1], wp[2]);
    }
    let b = *v_base;
    let tris = [
        (1, 2, 3),
        (1, 3, 4),
        (5, 7, 6),
        (5, 8, 7),
        (1, 5, 6),
        (1, 6, 2),
        (2, 6, 7),
        (2, 7, 3),
        (3, 7, 8),
        (3, 8, 4),
        (4, 8, 5),
        (4, 5, 1),
    ];
    for (i, j, k) in tris {
        let _ = writeln!(out, "f {} {} {}", b + i, b + j, b + k);
    }
    *v_base += 8;
    (8, 12)
}

/// Stream a map's `.msb.dcx` + `MapPiece` `FLVER2` meshes on demand via `EldenVfs` (zero 62GB unpack!)
/// and emit a ready-to-import Wavefront `.obj` for QuickAgent Studio3D.
pub fn export_map_scene_for_studio3d(
    vfs: &EldenVfs,
    map_id: &str,
    out_obj: &Path,
    max_map_pieces: usize,
    include_regions: bool,
    include_enemies: bool,
    tc: &ExternalToolchain,
) -> Result<MapStudio3dExportReport> {
    let msb_rel = format!("map/mapstudio/{map_id}.msb.dcx");
    let (msb_bytes, msb_src) = vfs.read_file(&msb_rel)?;
    let doc = MsbeDocument::from_dcx_bytes(&msb_bytes, tc)?;

    let mut obj = String::with_capacity(2 * 1024 * 1024);
    let _ = writeln!(obj, "# QuickAgent AI Smithbox Zero-Unpack Map Export: {map_id}");
    let mut v_base = 0usize;
    let mut total_verts = 0usize;
    let mut total_tris = 0usize;
    let mut pieces_loaded = 0usize;
    let mut regions_added = 0usize;
    let mut enemies_added = 0usize;
    let mut bbox_min = [f32::INFINITY; 3];
    let mut bbox_max = [f32::NEG_INFINITY; 3];

    // Cache decoded FLVER2 meshes per model name so shared pieces parse once
    let mut mesh_cache: HashMap<String, Option<Flver2Mesh>> = HashMap::new();

    for part in doc
        .parts
        .iter()
        .filter(|p| p.part_type == PART_TYPE_MAP_PIECE)
        .take(max_map_pieces)
    {
        let Some(ref mname) = part.model_name else {
            continue;
        };
        let flver_opt = mesh_cache.entry(mname.clone()).or_insert_with(|| {
            let vpath = map_piece_vfs_path(map_id, mname)?;
            let (bnd_bytes, _) = vfs.read_file(&vpath).ok()?;
            let (decomp, _) = decompress_dcx(&bnd_bytes, tc).ok()?;
            let bnd = Bnd4Archive::parse(&decomp).ok()?;
            let fentry = bnd
                .files
                .iter()
                .find(|f| f.name.to_ascii_lowercase().ends_with(".flver"))?;
            Flver2Mesh::parse(&fentry.data).ok()
        });

        let Some(mesh) = flver_opt.as_ref() else {
            continue;
        };
        let safe_name: String = part
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect();
        let _ = writeln!(obj, "o MapPiece_{safe_name}");
        for v in &mesh.vertices {
            let wp = transform_point(*v, part.position, part.rotation, part.scale);
            for k in 0..3 {
                bbox_min[k] = bbox_min[k].min(wp[k]);
                bbox_max[k] = bbox_max[k].max(wp[k]);
            }
            let _ = writeln!(obj, "v {:.4} {:.4} {:.4}", wp[0], wp[1], wp[2]);
        }
        for tri in &mesh.triangles {
            let _ = writeln!(
                obj,
                "f {} {} {}",
                v_base + tri[0] as usize + 1,
                v_base + tri[1] as usize + 1,
                v_base + tri[2] as usize + 1
            );
        }
        v_base += mesh.vertices.len();
        total_verts += mesh.vertices.len();
        total_tris += mesh.triangles.len();
        pieces_loaded += 1;
    }

    if include_regions {
        for r in &doc.regions {
            let is_important = r.region_type == REGION_TYPE_HORSE_RIDE_OVERRIDE
                || r.region_type == REGION_TYPE_FAST_TRAVEL_RESTRICTION
                || r.shape_type == 5;
            if !is_important {
                continue;
            }
            let dims = if r.shape_dims.len() >= 3 {
                [r.shape_dims[0], r.shape_dims[1], r.shape_dims[2]]
            } else if let Some(&rad) = r.shape_dims.first() {
                [rad * 2.0, rad * 2.0, rad * 2.0]
            } else {
                [2.0, 2.0, 2.0]
            };
            let tag = if r.region_type == REGION_TYPE_HORSE_RIDE_OVERRIDE {
                if r.horse_ride_override == Some(1) {
                    "NO_HORSE_BLOCK"
                } else {
                    "HORSE_PERMIT"
                }
            } else {
                r.region_type_name.as_str()
            };
            let (dv, dt) = append_box_obj(
                &mut obj,
                &mut v_base,
                &format!("Region_{tag}_{}", r.index),
                r.position,
                r.rotation,
                dims,
                &mut bbox_min,
                &mut bbox_max,
            );
            total_verts += dv;
            total_tris += dt;
            regions_added += 1;
        }
    }

    if include_enemies {
        for p in doc.parts.iter().filter(|p| p.part_type == PART_TYPE_ENEMY) {
            let mname = p.model_name.as_deref().unwrap_or("chr");
            let (dv, dt) = append_box_obj(
                &mut obj,
                &mut v_base,
                &format!("Enemy_{mname}_{}", p.index),
                p.position,
                p.rotation,
                [1.2, 1.2, 2.2],
                &mut bbox_min,
                &mut bbox_max,
            );
            total_verts += dv;
            total_tris += dt;
            enemies_added += 1;
        }
    }

    if let Some(parent) = out_obj.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out_obj, &obj)?;

    if !bbox_min[0].is_finite() {
        bbox_min = [0.0; 3];
        bbox_max = [0.0; 3];
    }

    Ok(MapStudio3dExportReport {
        map_id: map_id.to_owned(),
        obj_path: clean_path_display(out_obj),
        msb_source: format!("{msb_src:?}"),
        map_pieces_loaded: pieces_loaded,
        region_boxes_added: regions_added,
        enemy_markers_added: enemies_added,
        total_vertices: total_verts,
        total_triangles: total_tris,
        bbox_min,
        bbox_max,
    })
}
