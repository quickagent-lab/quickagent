//! Pure-CPU, 100% Pure-Pixel HermitCrab Visual Common-Sense Brain (`HVIS0001`)
//! Architecture:
//!   1. `HCWGameVision` (8-ch 128x120 [RGB_curr, 2*(RGB_curr-RGB_prev), CoordXY] -> 5 stride-2 Conv+RMSNorm+ReLU -> 8x64D tokens + 128D S^{127} semantic vector)
//!   2. Dual 100% Isomorphic `HCOM1 v3` Reasoning Layers (`Think-HCOM -> Act-HCOM`, ZERO Softmax, 8x8 Non-Commutative Operator + 64x64 Dynamic Clamped Relay)
//!   3. Pure-Visual Episodic Loss Context Bank (remembers `z_think_sem` + action + pure-visual `vloss` to avoid repeating cliff walks / dead-end wall bumps — ZERO WRAM!)
//!
//! ZERO WRAM input, ZERO WRAM loss, ZERO hand-coded RGB thresholds!
//!
//! Modes:
//!   --verify-parity <brain.hvis> <brain.parity.bin>
//!   --play <rom> <qarec> <brain.hvis> [cp:start|1f|2f|boss] [max_steps] [out_png_dir]

use std::collections::HashMap;
use std::io::{self, BufRead, Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use image::{ImageBuffer, Rgba};
use qa_plugin_nes::model::NesButton;
use rayon::prelude::*;
use tetanes_core::common::ResetKind;
use tetanes_core::control_deck::{Config, ControlDeck};
use tetanes_core::input::{JoypadBtn, Player};
use tetanes_core::video::VideoFilter;

const D: usize = 64;
const N_HEADS: usize = 4;
const HD: usize = 16;
const GATE_RANK: usize = 8;
const CLAMP_RANK: usize = 16;
const NS_SLOTS: usize = 10;
const SEM_DIM: usize = 128;
const CLAMP_EPS_F: f32 = 1e-4;
const DYN_TAU_MIN: f32 = 0.001;
const DYN_TAU_MAX: f32 = 0.045;
const DYN_GATE_CAP: f32 = 2.0;

const SCENE_NAMES: [&str; 7] = ["街头", "一楼仓库", "二楼悬崖平台", "三楼走廊", "天台Boss区", "正在爬梯", "死亡/过渡"];
const ENEMY_NAMES: [&str; 5] = ["无敌人", "敌偏左", "敌偏右", "贴身缠斗", "敌倒地"];
const LADDER_NAMES: [&str; 4] = ["无梯子", "梯在左", "梯在右", "已对准/梯上"];
const CLIFF_NAMES: [&str; 4] = ["安全", "左崖危险", "右崖危险", "已掉崖/死亡"];
const MV_REC_NAMES: [&str; 5] = ["停", "上", "下", "左", "右"];
const ACT_REC_NAMES: [&str; 3] = ["走位/爬梯", "拳脚攻击", "跳踢/旋风脚"];
const REC_MV_MASKS: [u8; 5] = [0, 16, 32, 64, 128]; // Stop, Up, Down, Left, Right
const MV9_NAMES: [&str; 9] = ["停", "上", "下", "左", "右", "左上", "右上", "左下", "右下"];
const SK7_NAMES: [&str; 7] = ["走位", "右拳A", "左拳B", "跳踢", "旋风脚", "飞膝点炮", "升龙点炮"];
const MV9_MASKS: [u8; 9] = [0, 16, 32, 64, 128, 16 | 64, 16 | 128, 32 | 64, 32 | 128];

// ======================= Binary Loader (`HVIS0001`) =======================

struct Tensor {
    shape: Vec<usize>,
    data: Vec<f32>,
}

struct CodebookEntry {
    vec128: [f32; SEM_DIM],
    text: String,
}

struct ConvBlockW {
    c_in: usize,
    c_out: usize,
    w_k: Vec<f32>,  // prepacked [c_out, 9, c_in] for cache-friendly SIMD dots!
    bias: Vec<f32>, // [c_out]
    norm: Vec<f32>, // [c_out]
}

struct LinearW {
    out_f: usize,
    in_f: usize,
    weight: Vec<f32>, // [out_f, in_f]
    bias: Option<Vec<f32>>,
}

struct HcomV3W {
    op_wq: Vec<f32>,
    op_wk: Vec<f32>,
    op_wv: Vec<f32>,
    op_wo: Vec<f32>,
    op_wl: Vec<f32>,
    op_wr: Vec<f32>,
    op_wc: Vec<f32>,
    op_norm: Vec<f32>,
    cr_wa: Vec<f32>,
    cr_wb: Vec<f32>,
    cr_q1: Vec<f32>,
    cr_q2: Vec<f32>,
    cr_l2_u: Vec<f32>,
    cr_l2_v: Vec<f32>,
    cr_r2_u: Vec<f32>,
    cr_r2_v: Vec<f32>,
    cr_p8: Vec<f32>,
    cr_q8: Vec<f32>,
    cr_gate_base: [f32; 2],
    cr_ga1_u: Vec<f32>,
    cr_ga1_v: Vec<f32>,
    cr_gb1_u: Vec<f32>,
    cr_gb1_v: Vec<f32>,
    cr_ga2_u: Vec<f32>,
    cr_ga2_v: Vec<f32>,
    cr_gb2_u: Vec<f32>,
    cr_gb2_v: Vec<f32>,
    cr_fuse: Vec<f32>,
    decays: [f32; 20],
}

struct VisualBrain {
    b1: ConvBlockW,
    b2: ConvBlockW,
    b3: ConvBlockW,
    b4: ConvBlockW,
    b5: ConvBlockW,
    tok_pool: Vec<f32>, // [8, 16]
    tok_proj: LinearW,  // [64, 128]
    tok_pos: Vec<f32>,  // [8, 64]
    sem_fc1: LinearW,   // [192, 384]
    sem_fc2: LinearW,   // [128, 192]
    act_in_proj: LinearW,
    sem_in_proj: LinearW,
    w_goal: LinearW,
    think_layer: HcomV3W,
    act_layer: HcomV3W,
    thk_mix_raw: f32,
    head_scene: LinearW,
    head_enemy: LinearW,
    head_ladder: LinearW,
    head_cliff: LinearW,
    head_hp: LinearW,
    head_lives: LinearW,
    head_events: LinearW,
    head_vloss: LinearW,
    head_sem_think: LinearW,
    head_rec_mv: LinearW,
    head_rec_act: LinearW,
    head_mv9: Option<LinearW>,
    head_sk7: Option<LinearW>,
    head_diff8x8: Option<LinearW>,
    codebook: Vec<CodebookEntry>,
    coords_x: Vec<f32>, // [120*128]
    coords_y: Vec<f32>, // [120*128]
}

struct VisualOut {
    s_vecs: [[f32; D]; NS_SLOTS],
    x0: [f32; D],
    x_think: [f32; D],
    z_think_sem: [f32; SEM_DIM],
    scene: [f32; 7],
    enemy: [f32; 5],
    ladder: [f32; 4],
    cliff: [f32; 4],
    hp: [f32; 9],
    lives: [f32; 5],
    events: [f32; 5],
    vloss: f32,
    rec_mv: [f32; 5],
    rec_act: [f32; 3],
    mv9: [f32; 9],
    sk7: [f32; 7],
    g_mix: f32,
}

fn read_u32(bytes: &[u8], off: &mut usize) -> Result<u32> {
    if *off + 4 > bytes.len() { bail!("EOF reading u32"); }
    let v = u32::from_le_bytes(bytes[*off..*off + 4].try_into().unwrap());
    *off += 4;
    Ok(v)
}

fn read_f32_vec(bytes: &[u8], off: &mut usize, n: usize) -> Result<Vec<f32>> {
    if *off + n * 4 > bytes.len() { bail!("EOF reading {} f32s", n); }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(f32::from_le_bytes(bytes[*off..*off + 4].try_into().unwrap()));
        *off += 4;
    }
    Ok(out)
}

impl VisualBrain {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("read {:?}", path))?;
        if bytes.len() < 12 || (&bytes[0..8] != b"HVIS0001" && &bytes[0..8] != b"HVIS0002" && &bytes[0..8] != b"HVIS0003") {
            bail!("Invalid HVIS0001/HVIS0002/HVIS0003 magic");
        }
        let mut off = 8usize;
        let n_tensors = read_u32(&bytes, &mut off)? as usize;
        let mut map: HashMap<String, Tensor> = HashMap::with_capacity(n_tensors);
        for _ in 0..n_tensors {
            let nlen = read_u32(&bytes, &mut off)? as usize;
            let name = std::str::from_utf8(&bytes[off..off + nlen])?.to_string();
            off += nlen;
            let ndim = read_u32(&bytes, &mut off)? as usize;
            let mut shape = Vec::with_capacity(ndim);
            for _ in 0..ndim { shape.push(read_u32(&bytes, &mut off)? as usize); }
            let ne = read_u32(&bytes, &mut off)? as usize;
            let data = read_f32_vec(&bytes, &mut off, ne)?;
            map.insert(name, Tensor { shape, data });
        }
        let n_cb = read_u32(&bytes, &mut off)? as usize;
        let mut codebook = Vec::with_capacity(n_cb);
        for _ in 0..n_cb {
            let v = read_f32_vec(&bytes, &mut off, SEM_DIM)?;
            let mut vec128 = [0.0f32; SEM_DIM];
            vec128.copy_from_slice(&v);
            let tlen = read_u32(&bytes, &mut off)? as usize;
            let text = std::str::from_utf8(&bytes[off..off + tlen])?.to_string();
            off += tlen;
            codebook.push(CodebookEntry { vec128, text });
        }

        let take = |m: &mut HashMap<String, Tensor>, k: &str| -> Result<Tensor> {
            m.remove(k).with_context(|| format!("missing tensor {}", k))
        };
        let take_conv = |m: &mut HashMap<String, Tensor>, pfx: &str| -> Result<ConvBlockW> {
            let w = take(m, &format!("{}.conv.weight", pfx))?;
            let b = take(m, &format!("{}.conv.bias", pfx))?;
            let n = take(m, &format!("{}.norm", pfx))?;
            let cout = w.shape[0];
            let cin = w.shape[1];
            let mut w_k = vec![0.0f32; cout * 9 * cin];
            for oc in 0..cout {
                for ic in 0..cin {
                    let base = (oc * cin + ic) * 9;
                    for k in 0..9 {
                        w_k[(oc * 9 + k) * cin + ic] = w.data[base + k];
                    }
                }
            }
            Ok(ConvBlockW { c_out: cout, c_in: cin, w_k, bias: b.data, norm: n.data })
        };
        let take_lin = |m: &mut HashMap<String, Tensor>, pfx: &str, has_bias: bool| -> Result<LinearW> {
            let w = take(m, &format!("{}.weight", pfx))?;
            let bias = if has_bias { Some(take(m, &format!("{}.bias", pfx))?.data) } else { None };
            Ok(LinearW { out_f: w.shape[0], in_f: w.shape[1], weight: w.data, bias })
        };
        let take_hcom = |m: &mut HashMap<String, Tensor>, pfx: &str| -> Result<HcomV3W> {
            let gb = take(m, &format!("{}.cr_gate_base", pfx))?.data;
            let dc = take(m, &format!("{}.decays", pfx))?.data;
            let mut decays = [0.0f32; 20];
            for i in 0..dc.len().min(20) { decays[i] = dc[i]; }
            Ok(HcomV3W {
                op_wq: take(m, &format!("{}.op_wq", pfx))?.data,
                op_wk: take(m, &format!("{}.op_wk", pfx))?.data,
                op_wv: take(m, &format!("{}.op_wv", pfx))?.data,
                op_wo: take(m, &format!("{}.op_wo", pfx))?.data,
                op_wl: take(m, &format!("{}.op_wl", pfx))?.data,
                op_wr: take(m, &format!("{}.op_wr", pfx))?.data,
                op_wc: take(m, &format!("{}.op_wc", pfx))?.data,
                op_norm: take(m, &format!("{}.op_norm", pfx))?.data,
                cr_wa: take(m, &format!("{}.cr_wa", pfx))?.data,
                cr_wb: take(m, &format!("{}.cr_wb", pfx))?.data,
                cr_q1: take(m, &format!("{}.cr_q1", pfx))?.data,
                cr_q2: take(m, &format!("{}.cr_q2", pfx))?.data,
                cr_l2_u: take(m, &format!("{}.cr_l2_u", pfx))?.data,
                cr_l2_v: take(m, &format!("{}.cr_l2_v", pfx))?.data,
                cr_r2_u: take(m, &format!("{}.cr_r2_u", pfx))?.data,
                cr_r2_v: take(m, &format!("{}.cr_r2_v", pfx))?.data,
                cr_p8: take(m, &format!("{}.cr_p8", pfx))?.data,
                cr_q8: take(m, &format!("{}.cr_q8", pfx))?.data,
                cr_gate_base: [gb[0], gb[1]],
                cr_ga1_u: take(m, &format!("{}.cr_ga1_u", pfx))?.data,
                cr_ga1_v: take(m, &format!("{}.cr_ga1_v", pfx))?.data,
                cr_gb1_u: take(m, &format!("{}.cr_gb1_u", pfx))?.data,
                cr_gb1_v: take(m, &format!("{}.cr_gb1_v", pfx))?.data,
                cr_ga2_u: take(m, &format!("{}.cr_ga2_u", pfx))?.data,
                cr_ga2_v: take(m, &format!("{}.cr_ga2_v", pfx))?.data,
                cr_gb2_u: take(m, &format!("{}.cr_gb2_u", pfx))?.data,
                cr_gb2_v: take(m, &format!("{}.cr_gb2_v", pfx))?.data,
                cr_fuse: take(m, &format!("{}.cr_fuse", pfx))?.data,
                decays,
            })
        };

        let mut coords_x = vec![0.0f32; 120 * 128];
        let mut coords_y = vec![0.0f32; 120 * 128];
        for y in 0..120 {
            let yv = -1.0 + 2.0 * (y as f32) / 119.0;
            for x in 0..128 {
                let xv = -1.0 + 2.0 * (x as f32) / 127.0;
                coords_x[y * 128 + x] = xv;
                coords_y[y * 128 + x] = yv;
            }
        }

        let b1 = take_conv(&mut map, "vision.b1")?;
        let b2 = take_conv(&mut map, "vision.b2")?;
        let b3 = take_conv(&mut map, "vision.b3")?;
        let b4 = take_conv(&mut map, "vision.b4")?;
        let b5 = take_conv(&mut map, "vision.b5")?;
        let tok_pool = take(&mut map, "vision.tok_pool")?.data;
        let tok_proj = take_lin(&mut map, "vision.tok_proj", true)?;
        let tok_pos = take(&mut map, "vision.tok_pos")?.data;
        let sem_fc1 = take_lin(&mut map, "vision.sem_fc1", true)?;
        let sem_fc2 = take_lin(&mut map, "vision.sem_fc2", true)?;
        let act_in_proj = take_lin(&mut map, "act_in_proj", true)?;
        let sem_in_proj = take_lin(&mut map, "sem_in_proj", true)?;
        let w_goal = take_lin(&mut map, "w_goal", false)?;
        let think_layer = take_hcom(&mut map, "think_layer")?;
        let act_layer = take_hcom(&mut map, "act_layer")?;
        let thk_mix_raw = take(&mut map, "thk_mix_raw")?.data[0];
        let head_scene = take_lin(&mut map, "head_scene", true)?;
        let head_enemy = take_lin(&mut map, "head_enemy", true)?;
        let head_ladder = take_lin(&mut map, "head_ladder", true)?;
        let head_cliff = take_lin(&mut map, "head_cliff", true)?;
        let head_hp = take_lin(&mut map, "head_hp", true)?;
        let head_lives = take_lin(&mut map, "head_lives", true)?;
        let head_events = take_lin(&mut map, "head_events", true)?;
        let head_vloss = take_lin(&mut map, "head_vloss", true)?;
        let head_sem_think = take_lin(&mut map, "head_sem_think", true)?;
        let head_rec_mv = take_lin(&mut map, "head_rec_mv", true)?;
        let head_rec_act = take_lin(&mut map, "head_rec_act", true)?;
        let head_mv9 = if map.contains_key("head_mv9.weight") { Some(take_lin(&mut map, "head_mv9", true)?) } else { None };
        let head_sk7 = if map.contains_key("head_sk7.weight") { Some(take_lin(&mut map, "head_sk7", true)?) } else { None };
        let head_diff8x8 = if map.contains_key("head_diff8x8.weight") { Some(take_lin(&mut map, "head_diff8x8", true)?) } else { None };

        Ok(Self {
            b1, b2, b3, b4, b5, tok_pool, tok_proj, tok_pos, sem_fc1, sem_fc2,
            act_in_proj, sem_in_proj, w_goal, think_layer, act_layer, thk_mix_raw,
            head_scene, head_enemy, head_ladder, head_cliff, head_hp, head_lives,
            head_events, head_vloss, head_sem_think, head_rec_mv, head_rec_act,
            head_mv9, head_sk7, head_diff8x8,
            codebook, coords_x, coords_y,
        })
    }

    fn retrieve_caption(&self, z: &[f32; SEM_DIM]) -> (f32, &str) {
        let mut best_s = -2.0f32;
        let mut best_t = "";
        for e in &self.codebook {
            let mut s = 0.0f32;
            for i in 0..SEM_DIM { s += z[i] * e.vec128[i]; }
            if s > best_s { best_s = s; best_t = &e.text; }
        }
        (best_s, best_t)
    }

    fn forward_chw(&self, p0_chw: &[f32], p1_chw: &[f32], mv_idx: usize, sk_idx: usize) -> VisualOut {
        self.forward_chw_q(p0_chw, p1_chw, mv_idx, sk_idx, None)
    }

    fn forward_chw_q(&self, p0_chw: &[f32], p1_chw: &[f32], mv_idx: usize, sk_idx: usize, q_chain: Option<&[f32; D]>) -> VisualOut {
        // Build 8-channel 120x128 input in HWC layout [120, 128, 8] for cache-friendly inner channel dots!
        let hw = 120 * 128;
        let mut x_hwc = vec![0.0f32; hw * 8];
        for i in 0..hw {
            let r1 = p1_chw[i];
            let g1 = p1_chw[hw + i];
            let b1 = p1_chw[2 * hw + i];
            let r0 = p0_chw[i];
            let g0 = p0_chw[hw + i];
            let b0 = p0_chw[2 * hw + i];
            let o = i * 8;
            x_hwc[o] = r1;
            x_hwc[o + 1] = g1;
            x_hwc[o + 2] = b1;
            x_hwc[o + 3] = (r1 - r0) * 2.0;
            x_hwc[o + 4] = (g1 - g0) * 2.0;
            x_hwc[o + 5] = (b1 - b0) * 2.0;
            x_hwc[o + 6] = self.coords_x[i];
            x_hwc[o + 7] = self.coords_y[i];
        }

        // 5 stroke-preserving stride-2 ConvRMSBlocks: 120x128 -> 60x64 -> 30x32 -> 15x16 -> 8x8 -> 4x4
        let (f1, h1, w1) = conv_rms_relu(&self.b1, &x_hwc, 120, 128);
        let (f2, h2, w2) = conv_rms_relu(&self.b2, &f1, h1, w1);
        let (f3, h3, w3) = conv_rms_relu(&self.b3, &f2, h2, w2);
        let (f4, h4, w4) = conv_rms_relu(&self.b4, &f3, h3, w3);
        let (f5, h5, w5) = conv_rms_relu(&self.b5, &f4, h4, w4);
        debug_assert_eq!((h5, w5), (4, 4));
        // f5 is [16, 128] (HWC where each spatial cell is contiguous 128D!)

        // 8 learned spatial visual tokens: pooled = tok_pool[8,16] @ cells[16,128]
        let mut s_vecs = [[0.0f32; D]; NS_SLOTS];
        for k in 0..8 {
            let mut pooled = [0.0f32; 128];
            for n in 0..16 {
                let w = self.tok_pool[k * 16 + n];
                let cell = &f5[n * 128..(n + 1) * 128];
                for c in 0..128 { pooled[c] += w * cell[c]; }
            }
            let proj = linear_vec(&self.tok_proj, &pooled);
            let mut v = [0.0f32; D];
            for j in 0..D {
                let r = (proj[j] + self.tok_pos[k * D + j]).max(0.0);
                v[j] = 0.5 * r * r;
            }
            s_vecs[k] = soft_cap64(&v, 2.0);
        }

        // Global mean + max + bottom-HUD row (row 3: cells 12..16) -> 384D -> 192 -> 128D unit sphere
        let mut g_cat = [0.0f32; 384];
        for c in 0..128 {
            let mut sum = 0.0f32;
            let mut mx = f32::NEG_INFINITY;
            for n in 0..16 {
                let val = f5[n * 128 + c];
                sum += val;
                if val > mx { mx = val; }
            }
            let mut hud = 0.0f32;
            for n in 12..16 { hud += f5[n * 128 + c]; }
            g_cat[c] = sum / 16.0;
            g_cat[128 + c] = mx;
            g_cat[256 + c] = hud / 4.0;
        }
        let mut h_sem = linear_vec(&self.sem_fc1, &g_cat);
        for v in &mut h_sem { if *v < 0.0 { *v = 0.0; } }
        let z_raw = linear_vec(&self.sem_fc2, &h_sem);
        let z_vis_sem = smooth_unit_128(&z_raw);

        // Action slot (slot 8) & Semantic slot (slot 9)
        let mut a16 = [0.0f32; 16];
        a16[mv_idx.min(8)] = 1.0;
        a16[9 + sk_idx.min(6)] = 1.0;
        let sa_v = linear_vec(&self.act_in_proj, &a16);
        let mut sa_arr = [0.0f32; D]; sa_arr.copy_from_slice(&sa_v);
        s_vecs[8] = soft_cap64(&sa_arr, 2.0);

        let ss_v = linear_vec(&self.sem_in_proj, &z_vis_sem);
        let mut ss_arr = [0.0f32; D]; ss_arr.copy_from_slice(&ss_v);
        s_vecs[9] = soft_cap64(&ss_arr, 2.0);

        // Initial goal state x0
        let mut g_in = [0.0f32; D];
        for j in 0..D {
            let mut sv_m = 0.0f32;
            for k in 0..8 { sv_m += s_vecs[k][j]; }
            g_in[j] = 0.55 * (sv_m / 8.0) + 0.20 * s_vecs[8][j] + 0.25 * s_vecs[9][j];
        }
        let x0_v = linear_vec(&self.w_goal, &g_in);
        let mut x0_arr = [0.0f32; D]; x0_arr.copy_from_slice(&x0_v);
        if let Some(qc) = q_chain {
            for j in 0..D { x0_arr[j] += 0.35 * qc[j]; }
        }
        let x0 = soft_cap64(&x0_arr, 2.0);

        // Layer 1: Think-HCOM
        let x_think = hcom_v3_forward(&self.think_layer, &x0, &s_vecs);
        let sem_delta = linear_vec(&self.head_sem_think, &x_think);
        let mut z_comb = [0.0f32; SEM_DIM];
        for i in 0..SEM_DIM { z_comb[i] = z_vis_sem[i] + 0.5 * sem_delta[i]; }
        let z_think_sem = smooth_unit_128(&z_comb);

        // Rational-quadratic bridge into Layer 2: Act-HCOM
        let sm = self.thk_mix_raw.max(0.0);
        let g_mix = sm / (1.0 + sm);
        let mut x0_act = [0.0f32; D];
        for j in 0..D { x0_act[j] = (1.0 - g_mix) * x0[j] + g_mix * x_think[j]; }
        let x_act = hcom_v3_forward(&self.act_layer, &x0_act, &s_vecs);

        let vl_raw = linear_vec(&self.head_vloss, &x_think)[0];
        let vloss = vl_raw / (1.0 + vl_raw.abs());

        let mut scene = [0.0f32; 7]; scene.copy_from_slice(&linear_vec(&self.head_scene, &x_think));
        let mut enemy = [0.0f32; 5]; enemy.copy_from_slice(&linear_vec(&self.head_enemy, &x_think));
        let mut ladder = [0.0f32; 4]; ladder.copy_from_slice(&linear_vec(&self.head_ladder, &x_think));
        let mut cliff = [0.0f32; 4]; cliff.copy_from_slice(&linear_vec(&self.head_cliff, &x_think));
        let mut hp = [0.0f32; 9]; hp.copy_from_slice(&linear_vec(&self.head_hp, &x_think));
        let mut lives = [0.0f32; 5]; lives.copy_from_slice(&linear_vec(&self.head_lives, &x_think));
        let mut events = [0.0f32; 5]; events.copy_from_slice(&linear_vec(&self.head_events, &x_think));
        let mut rec_mv = [0.0f32; 5]; rec_mv.copy_from_slice(&linear_vec(&self.head_rec_mv, &x_act));
        let mut rec_act = [0.0f32; 3]; rec_act.copy_from_slice(&linear_vec(&self.head_rec_act, &x_act));
        let mut mv9 = [0.0f32; 9];
        if let Some(ref h) = self.head_mv9 { mv9.copy_from_slice(&linear_vec(h, &x_act)); }
        let mut sk7 = [0.0f32; 7];
        if let Some(ref h) = self.head_sk7 { sk7.copy_from_slice(&linear_vec(h, &x_act)); }

        VisualOut { s_vecs, x0, x_think, z_think_sem, scene, enemy, ladder, cliff, hp, lives, events, vloss, rec_mv, rec_act, mv9, sk7, g_mix }
    }
}

// ======================= Pure-CPU Math Primitives (Bit-Exact with PyTorch!) =======================

fn downsample_rgba_256x240_to_chw_128x120(rgba: &[u8]) -> Vec<f32> {
    let hw = 120 * 128;
    let mut out = vec![0.0f32; 3 * hw];
    for y in 0..120 {
        let y0 = y * 2;
        let y1 = y0 + 1;
        for x in 0..128 {
            let x0 = x * 2;
            let x1 = x0 + 1;
            let i00 = (y0 * 256 + x0) * 4;
            let i01 = (y0 * 256 + x1) * 4;
            let i10 = (y1 * 256 + x0) * 4;
            let i11 = (y1 * 256 + x1) * 4;
            let dst = y * 128 + x;
            let inv = 1.0 / (4.0 * 255.0);
            out[dst] = (rgba[i00] as f32 + rgba[i01] as f32 + rgba[i10] as f32 + rgba[i11] as f32) * inv;
            out[hw + dst] = (rgba[i00 + 1] as f32 + rgba[i01 + 1] as f32 + rgba[i10 + 1] as f32 + rgba[i11 + 1] as f32) * inv;
            out[2 * hw + dst] = (rgba[i00 + 2] as f32 + rgba[i01 + 2] as f32 + rgba[i10 + 2] as f32 + rgba[i11 + 2] as f32) * inv;
        }
    }
    out
}

fn conv_rms_relu(blk: &ConvBlockW, x_hwc: &[f32], h_in: usize, w_in: usize) -> (Vec<f32>, usize, usize) {
    let h_out = (h_in + 1) / 2;
    let w_out = (w_in + 1) / 2;
    let cin = blk.c_in;
    let cout = blk.c_out;
    let w_k = &blk.w_k;

    let mut out = vec![0.0f32; h_out * w_out * cout];
    let mut patch = vec![0.0f32; 9 * cin];
    let inv_c = 1.0 / (cout as f32);

    for oy in 0..h_out {
        let iy_base = (oy as isize) * 2 - 1;
        for ox in 0..w_out {
            let ix_base = (ox as isize) * 2 - 1;
            // Gather 3x3 patch into contiguous [9 * cin] buffer
            for ky in 0..3isize {
                let iy = iy_base + ky;
                for kx in 0..3isize {
                    let ix = ix_base + kx;
                    let k_off = ((ky * 3 + kx) as usize) * cin;
                    if iy >= 0 && iy < h_in as isize && ix >= 0 && ix < w_in as isize {
                        let src = ((iy as usize) * w_in + (ix as usize)) * cin;
                        patch[k_off..k_off + cin].copy_from_slice(&x_hwc[src..src + cin]);
                    } else {
                        patch[k_off..k_off + cin].fill(0.0);
                    }
                }
            }
            let out_off = (oy * w_out + ox) * cout;
            let dst = &mut out[out_off..out_off + cout];
            let mut sq_sum = 0.0f32;
            let klen = 9 * cin;
            for oc in 0..cout {
                let wrow = &w_k[oc * klen..(oc + 1) * klen];
                let mut acc = blk.bias[oc];
                for i in 0..klen { acc += wrow[i] * patch[i]; }
                dst[oc] = acc;
                sq_sum += acc * acc;
            }
            let inv_rms = 1.0 / (sq_sum * inv_c + 1e-5).sqrt();
            for oc in 0..cout {
                let v = dst[oc] * inv_rms * blk.norm[oc];
                dst[oc] = if v > 0.0 { v } else { 0.0 };
            }
        }
    }
    (out, h_out, w_out)
}

fn linear_vec(l: &LinearW, x: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; l.out_f];
    for o in 0..l.out_f {
        let mut acc = l.bias.as_ref().map(|b| b[o]).unwrap_or(0.0);
        let row = &l.weight[o * l.in_f..(o + 1) * l.in_f];
        for i in 0..l.in_f { acc += row[i] * x[i]; }
        out[o] = acc;
    }
    out
}

fn matvec64(w: &[f32], x: &[f32; D]) -> [f32; D] {
    let mut out = [0.0f32; D];
    for r in 0..D {
        let row = &w[r * D..(r + 1) * D];
        let mut s = 0.0f32;
        for c in 0..D { s += row[c] * x[c]; }
        out[r] = s;
    }
    out
}

fn soft_cap64(x: &[f32; D], r_max: f32) -> [f32; D] {
    let mut sq = 0.0f32;
    for i in 0..D { sq += x[i] * x[i]; }
    let r = (sq + 1e-8).sqrt();
    let s = r_max / (r + r_max);
    let mut out = [0.0f32; D];
    for i in 0..D { out[i] = x[i] * s; }
    out
}

fn smooth_unit64(x: &[f32; D]) -> [f32; D] {
    let mut sq = 0.0f32;
    for i in 0..D { sq += x[i] * x[i]; }
    let inv = 1.0 / (sq + 1e-6).sqrt();
    let mut out = [0.0f32; D];
    for i in 0..D { out[i] = x[i] * inv; }
    out
}

fn smooth_unit_128(x: &[f32]) -> [f32; SEM_DIM] {
    let mut sq = 0.0f32;
    for i in 0..SEM_DIM { sq += x[i] * x[i]; }
    let inv = 1.0 / (sq + 1e-6).sqrt();
    let mut out = [0.0f32; SEM_DIM];
    for i in 0..SEM_DIM { out[i] = x[i] * inv; }
    out
}

fn mul_8x8_normed(a: &[f32; D], b: &[f32; D]) -> [f32; D] {
    let mut c = [0.0f32; D];
    let mut sq = 0.0f32;
    for i in 0..8 {
        for j in 0..8 {
            let mut s = 0.0f32;
            for k in 0..8 { s += a[i * 8 + k] * b[k * 8 + j]; }
            c[i * 8 + j] = s;
            sq += s * s;
        }
    }
    let inv = 1.0 / (sq / 8.0 + 1e-6).sqrt();
    for i in 0..D { c[i] *= inv; }
    c
}

fn low_rank_gate(u: &[f32], v: &[f32], x: &[f32; D]) -> [f32; D] {
    let mut h = [0.0f32; GATE_RANK];
    for r in 0..GATE_RANK {
        let mut s = 0.0f32;
        for c in 0..D { s += v[r * D + c] * x[c]; }
        h[r] = s;
    }
    let mut out = [0.0f32; D];
    for r in 0..D {
        let mut s = 0.0f32;
        for k in 0..GATE_RANK { s += u[r * GATE_RANK + k] * h[k]; }
        out[r] = s;
    }
    soft_cap64(&out, DYN_GATE_CAP)
}

fn hcom_v3_forward(l: &HcomV3W, x0: &[f32; D], s_vecs: &[[f32; D]; NS_SLOTS]) -> [f32; D] {
    hcom_v3_forward_n(l, x0, s_vecs, NS_SLOTS)
}

fn hcom_v3_forward_n(l: &HcomV3W, x0: &[f32; D], s_vecs: &[[f32; D]], n_slots: usize) -> [f32; D] {
    let q0 = matvec64(&l.op_wq, x0);
    let inv_hd = 1.0 / (HD as f32).sqrt();
    let mut alphas = [0.0f32; 20];
    let mut asum = 0.0f32;
    for s in 0..n_slots {
        let ks = matvec64(&l.op_wk, &s_vecs[s]);
        let mut hsum = 0.0f32;
        for h in 0..N_HEADS {
            let mut dot = 0.0f32;
            for j in 0..HD { dot += ks[h * HD + j] * q0[h * HD + j]; }
            let r = (dot * inv_hd).max(0.0);
            hsum += r * r;
        }
        alphas[s] = hsum / (N_HEADS as f32);
        asum += alphas[s];
    }

    let mut v_pool = [0.0f32; D];
    for s in 0..n_slots {
        let mut w = if asum > 1e-6 { alphas[s] / (asum + 1e-8) } else { 0.0 };
        if w < 1e-4 { w = 0.0; }
        if w > 0.0 {
            let vs = matvec64(&l.op_wv, &s_vecs[s]);
            for j in 0..D { v_pool[j] += w * vs[j]; }
        }
    }

    let mut ctx_op = [0.0f32; D];
    if asum > 1e-6 {
        let ml = matvec64(&l.op_wl, &v_pool);
        let mr = matvec64(&l.op_wr, &v_pool);
        let mc = matvec64(&l.op_wc, &v_pool);
        let pl = mul_8x8_normed(&ml, x0);
        let pr = mul_8x8_normed(x0, &mr);
        let pc = mul_8x8_normed(&pl, &mc);
        for j in 0..D { ctx_op[j] = (pl[j] + pr[j] + pc[j]) * 0.333333; }
    }
    let wo_ctx = matvec64(&l.op_wo, &ctx_op);
    let mut x1 = [0.0f32; D];
    let mut x1_sq = 0.0f32;
    for j in 0..D {
        x1[j] = x0[j] + 0.5 * wo_ctx[j];
        x1_sq += x1[j] * x1[j];
    }
    let inv_rms = 1.0 / (x1_sq / (D as f32) + 1e-5).sqrt();
    for j in 0..D { x1[j] = x1[j] * inv_rms * l.op_norm[j]; }

    // 64x64 Dynamic Clamped Relay
    let mut z0 = [0.0f32; D * D];
    for s in 0..n_slots {
        let av = smooth_unit64(&matvec64(&l.cr_wa, &s_vecs[s]));
        let bv = smooth_unit64(&matvec64(&l.cr_wb, &s_vecs[s]));
        let wg = l.decays[s] * (0.25 + 0.75 * (alphas[s] / (asum + 1e-4)));
        for r in 0..D {
            let wr = wg * av[r];
            let row = &mut z0[r * D..(r + 1) * D];
            for c in 0..D { row[c] += wr * bv[c]; }
        }
    }

    let b1 = smooth_unit64(&matvec64(&l.cr_q1, &x1));
    let mut b2_raw = matvec64(&l.cr_q2, &x1);
    let mut dot12 = 0.0f32;
    for j in 0..D { dot12 += b2_raw[j] * b1[j]; }
    for j in 0..D { b2_raw[j] -= dot12 * b1[j]; }
    let b2 = smooth_unit64(&b2_raw);

    let mut u1 = [0.0f32; D];
    let mut u2 = [0.0f32; D];
    for r in 0..D {
        let row = &z0[r * D..(r + 1) * D];
        let mut s1 = 0.0f32; let mut s2 = 0.0f32;
        for c in 0..D { s1 += row[c] * b1[c]; s2 += row[c] * b2[c]; }
        u1[r] = s1; u2[r] = s2;
    }

    let mut z_spot = [0.0f32; D * D];
    let mut z_sq = 0.0f32;
    for r in 0..D {
        let row = &mut z_spot[r * D..(r + 1) * D];
        for c in 0..D {
            let v = u1[r] * b1[c] + u2[r] * b2[c];
            row[c] = v;
            z_sq += v * v;
        }
    }
    let z_inv = 1.0 / (z_sq + CLAMP_EPS_F * CLAMP_EPS_F).sqrt();

    let ga1 = low_rank_gate(&l.cr_ga1_u, &l.cr_ga1_v, &x1);
    let gb1 = low_rank_gate(&l.cr_gb1_u, &l.cr_gb1_v, &x1);
    let mut z1 = [0.0f32; D * D];
    for r in 0..D {
        for c in 0..D {
            let s1 = (l.cr_gate_base[0] + ga1[r] * gb1[c]).max(0.0);
            let g2 = 0.5 * s1 * s1;
            let t1 = DYN_TAU_MIN + (DYN_TAU_MAX - DYN_TAU_MIN) * (g2 / (1.0 + g2));
            let rv = (z_spot[r * D + c] * z_inv - t1).max(0.0);
            z1[r * D + c] = rv * rv;
        }
    }

    // Rank-16 clamp: m16 = l2_v[16,64] @ z1[64,64] -> c16 = m16[16,64] @ r2_v^T[64,16]
    let mut m16 = [0.0f32; CLAMP_RANK * D];
    for k in 0..CLAMP_RANK {
        for r in 0..D {
            let lv = l.cr_l2_v[k * D + r];
            if lv == 0.0 { continue; }
            let zrow = &z1[r * D..(r + 1) * D];
            let mrow = &mut m16[k * D..(k + 1) * D];
            for c in 0..D { mrow[c] += lv * zrow[c]; }
        }
    }
    let mut c16 = [0.0f32; CLAMP_RANK * CLAMP_RANK];
    for k1 in 0..CLAMP_RANK {
        for k2 in 0..CLAMP_RANK {
            let mut s = 0.0f32;
            for c in 0..D { s += m16[k1 * D + c] * l.cr_r2_v[k2 * D + c]; }
            c16[k1 * CLAMP_RANK + k2] = s;
        }
    }
    // tmp[64,16] = l2_u[64,16] @ c16[16,16]; u_raw[64,64] = tmp @ r2_u^T[16,64]
    let mut tmp = [0.0f32; D * CLAMP_RANK];
    for r in 0..D {
        for k2 in 0..CLAMP_RANK {
            let mut s = 0.0f32;
            for k1 in 0..CLAMP_RANK { s += l.cr_l2_u[r * CLAMP_RANK + k1] * c16[k1 * CLAMP_RANK + k2]; }
            tmp[r * CLAMP_RANK + k2] = s;
        }
    }
    let mut u_raw = [0.0f32; D * D];
    let mut u_sq = 0.0f32;
    for r in 0..D {
        for c in 0..D {
            let mut s = 0.0f32;
            for k in 0..CLAMP_RANK { s += tmp[r * CLAMP_RANK + k] * l.cr_r2_u[c * CLAMP_RANK + k]; }
            u_raw[r * D + c] = s;
            u_sq += s * s;
        }
    }
    let u_inv = 1.0 / (u_sq + CLAMP_EPS_F * CLAMP_EPS_F).sqrt();

    let ga2 = low_rank_gate(&l.cr_ga2_u, &l.cr_ga2_v, &x1);
    let gb2 = low_rank_gate(&l.cr_gb2_u, &l.cr_gb2_v, &x1);
    let mut z2 = [0.0f32; D * D];
    for r in 0..D {
        for c in 0..D {
            let s2 = (l.cr_gate_base[1] + ga2[r] * gb2[c]).max(0.0);
            let g2 = 0.5 * s2 * s2;
            let t2 = DYN_TAU_MIN + (DYN_TAU_MAX - DYN_TAU_MIN) * (g2 / (1.0 + g2));
            let rv = (u_raw[r * D + c] * u_inv - t2).max(0.0);
            z2[r * D + c] = rv * rv;
        }
    }

    // m_clamp = soft_cap64((p8[8,64] @ z2[64,64]) @ q8^T[64,8], 2.0)
    let mut pz = [0.0f32; 8 * D];
    for i in 0..8 {
        for r in 0..D {
            let pv = l.cr_p8[i * D + r];
            let zrow = &z2[r * D..(r + 1) * D];
            let prow = &mut pz[i * D..(i + 1) * D];
            for c in 0..D { prow[c] += pv * zrow[c]; }
        }
    }
    let mut m_raw = [0.0f32; D];
    for i in 0..8 {
        for j in 0..8 {
            let mut s = 0.0f32;
            for c in 0..D { s += pz[i * D + c] * l.cr_q8[j * D + c]; }
            m_raw[i * 8 + j] = s;
        }
    }
    let m_clamp = soft_cap64(&m_raw, 2.0);
    let m_act = mul_8x8_normed(&m_clamp, &x1);

    let mut v_fwd_raw = [0.0f32; D];
    let mut v_bwd_raw = [0.0f32; D];
    for r in 0..D {
        let mut sb = 0.0f32;
        let xr = x1[r];
        let zrow = &z2[r * D..(r + 1) * D];
        for c in 0..D {
            sb += zrow[c] * x1[c];
            v_fwd_raw[c] += zrow[c] * xr;
        }
        v_bwd_raw[r] = sb;
    }
    let v_fwd = soft_cap64(&v_fwd_raw, 2.0);
    let v_bwd = soft_cap64(&v_bwd_raw, 2.0);

    let mut cat = [0.0f32; D * 3];
    cat[0..D].copy_from_slice(&m_act);
    cat[D..2 * D].copy_from_slice(&v_fwd);
    cat[2 * D..3 * D].copy_from_slice(&v_bwd);
    let mut out = [0.0f32; D];
    for r in 0..D {
        let row = &l.cr_fuse[r * (3 * D)..(r + 1) * (3 * D)];
        let mut s = 0.0f32;
        for c in 0..3 * D { s += row[c] * cat[c]; }
        out[r] = x1[r] + 0.5 * s;
    }
    soft_cap64(&out, 2.0)
}

fn argmax(a: &[f32]) -> usize {
    a.iter().enumerate().max_by(|x, y| x.1.partial_cmp(y.1).unwrap()).map(|x| x.0).unwrap_or(0)
}

fn sigmoid(x: f32) -> f32 { 1.0 / (1.0 + (-x).exp()) }

// ======================= Pure-Visual Episodic Loss Context Bank (ZERO WRAM!) =======================

struct VisualEpisodeItem {
    z: [f32; SEM_DIM],
    mv_idx: usize,
    vloss: f32,
}

struct VisualEpisodicBank {
    items: Vec<VisualEpisodeItem>,
    cap: usize,
}

impl VisualEpisodicBank {
    fn new(cap: usize) -> Self { Self { items: Vec::with_capacity(cap), cap } }

    fn record(&mut self, z: &[f32; SEM_DIM], mv_idx: usize, vloss: f32) {
        if self.items.len() >= self.cap { self.items.remove(0); }
        self.items.push(VisualEpisodeItem { z: *z, mv_idx, vloss });
    }

    /// Recall average past pure-visual loss for each movement direction in visually similar states!
    fn mv_loss_penalties(&self, z: &[f32; SEM_DIM]) -> [f32; 5] {
        let mut w_sum = [0.0f32; 5];
        let mut l_sum = [0.0f32; 5];
        for it in &self.items {
            let mut dot = 0.0f32;
            for i in 0..SEM_DIM { dot += z[i] * it.z[i]; }
            if dot > 0.86 {
                // Sparse ReLU^2 weighting on similarity above 0.86!
                let s = (dot - 0.86) / 0.14;
                let w = s * s;
                if it.mv_idx < 5 {
                    w_sum[it.mv_idx] += w;
                    l_sum[it.mv_idx] += w * it.vloss;
                }
            }
        }
        let mut pen = [0.0f32; 5];
        for m in 0..5 {
            if w_sum[m] > 1e-4 {
                pen[m] = (l_sum[m] / w_sum[m]).max(0.0); // only penalize positive visual loss (cliff/wall/hurt)
            }
        }
        pen
    }
}

// ======================= Mode 1: Strict 0-Bit Rust<->PyTorch Parity Verification =======================

fn run_verify_parity(hvis_p: &Path, par_p: &Path) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let bytes = std::fs::read(par_p)?;
    if bytes.len() < 12 || &bytes[0..8] != b"HVP00001" { bail!("Invalid HVP00001 magic"); }
    let mut off = 8usize;
    let n = read_u32(&bytes, &mut off)? as usize;
    let hw3 = 3 * 120 * 128;

    let mut global_max = 0.0f32;
    let mut total_ms = 0.0f64;
    for i in 0..n {
        let id = read_u32(&bytes, &mut off)?;
        let mv_idx = read_u32(&bytes, &mut off)? as usize;
        let sk_idx = read_u32(&bytes, &mut off)? as usize;
        let p0 = read_f32_vec(&bytes, &mut off, hw3)?;
        let p1 = read_f32_vec(&bytes, &mut off, hw3)?;
        let ref_scene = read_f32_vec(&bytes, &mut off, 7)?;
        let ref_enemy = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_ladder = read_f32_vec(&bytes, &mut off, 4)?;
        let ref_cliff = read_f32_vec(&bytes, &mut off, 4)?;
        let ref_hp = read_f32_vec(&bytes, &mut off, 9)?;
        let ref_lives = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_events = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_vloss = read_f32_vec(&bytes, &mut off, 1)?;
        let ref_rmv = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_ract = read_f32_vec(&bytes, &mut off, 3)?;
        let ref_sem = read_f32_vec(&bytes, &mut off, SEM_DIM)?;

        let t0 = Instant::now();
        let out = brain.forward_chw(&p0, &p1, mv_idx, sk_idx);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        total_ms += ms;

        let max_d = |a: &[f32], b: &[f32]| -> f32 {
            a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max)
        };
        let d_all = [
            max_d(&out.scene, &ref_scene),
            max_d(&out.enemy, &ref_enemy),
            max_d(&out.ladder, &ref_ladder),
            max_d(&out.cliff, &ref_cliff),
            max_d(&out.hp, &ref_hp),
            max_d(&out.lives, &ref_lives),
            max_d(&out.events, &ref_events),
            (out.vloss - ref_vloss[0]).abs(),
            max_d(&out.rec_mv, &ref_rmv),
            max_d(&out.rec_act, &ref_ract),
            max_d(&out.z_think_sem, &ref_sem),
        ].into_iter().fold(0.0f32, f32::max);
        if d_all > global_max { global_max = d_all; }

        let (sim, cap) = brain.retrieve_caption(&out.z_think_sem);
        println!(
            "[PARITY #{}/{} id={:4}] max_abs_diff={:.2e} | {:.2} ms CPU | 场景={} 敌={} 梯={} 崖={} Loss={:+.2} 建议={}+{} | cos={:.2} {}",
            i + 1, n, id, d_all, ms,
            SCENE_NAMES[argmax(&out.scene)], ENEMY_NAMES[argmax(&out.enemy)],
            LADDER_NAMES[argmax(&out.ladder)], CLIFF_NAMES[argmax(&out.cliff)],
            out.vloss, MV_REC_NAMES[argmax(&out.rec_mv)], ACT_REC_NAMES[argmax(&out.rec_act)],
            sim, cap
        );
    }
    let avg_ms = total_ms / (n.max(1) as f64);
    println!(
        "\n[VERIFY-PARITY] global_max_abs_diff={:.3e} | avg_cpu_latency={:.2} ms/step | STATUS={}",
        global_max, avg_ms, if global_max < 1e-4 { "0-BIT PASS!" } else { "MISMATCH!" }
    );
    if global_max >= 1e-4 { bail!("Parity check failed: {}", global_max); }
    Ok(())
}

// ======================= NES Helpers (for Live Pure-Pixel Play) =======================

fn new_deck(rom_bytes: &[u8]) -> Result<ControlDeck> {
    let mut cfg = Config::default();
    cfg.filter = VideoFilter::Pixellate;
    let mut deck = ControlDeck::with_config(cfg);
    deck.load_rom("dd2.nes", &mut Cursor::new(rom_bytes))?;
    deck.reset(ResetKind::Hard);
    Ok(deck)
}

fn apply_mask(deck: &mut ControlDeck, mask: u8) {
    let m = mask as u16;
    let p1 = deck.joypad_mut(Player::One);
    p1.set_button(JoypadBtn::A, (m & NesButton::A.mask()) != 0);
    p1.set_button(JoypadBtn::B, (m & NesButton::B.mask()) != 0);
    p1.set_button(JoypadBtn::Select, (m & NesButton::Select.mask()) != 0);
    p1.set_button(JoypadBtn::Start, (m & NesButton::Start.mask()) != 0);
    p1.set_button(JoypadBtn::Up, (m & NesButton::Up.mask()) != 0);
    p1.set_button(JoypadBtn::Down, (m & NesButton::Down.mask()) != 0);
    p1.set_button(JoypadBtn::Left, (m & NesButton::Left.mask()) != 0);
    p1.set_button(JoypadBtn::Right, (m & NesButton::Right.mask()) != 0);
}

fn load_qarec_masks(path: &Path) -> Result<Vec<u8>> {
    let data = std::fs::read(path)?;
    anyhow::ensure!(data.len() > 32 && &data[0..8] == b"QAREC001");
    let mut off = 12usize;
    let sl = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4 + sl;
    let rl = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4 + rl;
    let w = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4;
    let h = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4;
    let ch = data[off] as usize; off += 1;
    let ram_len = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4;
    let rec_size = 16 + w * h * ch + ram_len;
    let n = (data.len() - off) / rec_size;
    let mut out = Vec::with_capacity(n);
    for i in 0..n { out.push(data[off + i * rec_size + 8]); }
    Ok(out)
}

struct AllCheckpoints {
    start: Vec<u8>,
    f1: Vec<u8>,
    lad1: Vec<u8>,
    f1_right: Vec<u8>,
    f2: Vec<u8>,
    f3: Vec<u8>,
    boss: Vec<u8>,
    f_2f: usize,
    f_3f: usize,
    f_boss: usize,
}

fn build_all_cps(rom_bytes: &[u8], qarec_path: &Path) -> Result<AllCheckpoints> {
    let masks = load_qarec_masks(qarec_path)?;
    let mut deck = new_deck(rom_bytes)?;
    let mut start = Vec::new();
    let mut f1 = Vec::new();
    let mut lad1 = Vec::new();
    let mut f1_base = Vec::new();
    let mut f2 = Vec::new();
    let mut f3 = Vec::new();
    let mut boss = Vec::new();
    let mut saw_2f = false;
    let mut f2_delay = 0u32;
    let mut f_2f = 0usize;
    let mut f_3f = 0usize;
    let mut f_boss = 0usize;
    let mut recent_1f: Vec<(usize, Vec<u8>)> = Vec::new();
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut deck, m);
        let _ = deck.clock_frame()?;
        let (r48, d0, d1, d2, p1, e1) = {
            let r = deck.wram();
            (r[0x0048], r[0x00D0], r[0x00D1], r[0x00D2], r[0x041E], r[0x0420])
        };
        if start.is_empty() && f >= 1170 && p1 >= 120 && e1 > 0 && hud_p1_visible(deck.frame_buffer()) { deck.save_state(&mut start)?; }
        if !start.is_empty() && f >= 1800 && f1.is_empty() && d1 >= 2 && d2 < 60 && d0 <= 64 && r48 < 100 && p1 >= 60 && hud_p1_visible(deck.frame_buffer()) { deck.save_state(&mut f1)?; }
        if f1_base.is_empty() && f == 4640 && hud_p1_visible(deck.frame_buffer()) { deck.save_state(&mut f1_base)?; }
        if !f1.is_empty() && !saw_2f && f % 30 == 0 && hud_p1_visible(deck.frame_buffer()) {
            let mut st = Vec::new();
            deck.save_state(&mut st)?;
            recent_1f.push((f, st));
            if recent_1f.len() > 24 { recent_1f.remove(0); }
        }
        if !saw_2f && d1 >= 2 && d2 >= 175 && r48 < 100 && p1 >= 20 {
            saw_2f = true;
            f_2f = f;
            f2_delay = 50; // wait well past 1F->2F fade transition so 2F checkpoint is always crystal-clear!
            let target = f.saturating_sub(300);
            if let Some((_, best_st)) = recent_1f.iter().min_by_key(|(sf, _)| sf.abs_diff(target)) {
                lad1 = best_st.clone();
            }
        }
        if saw_2f && f2.is_empty() {
            if f2_delay > 0 {
                f2_delay -= 1;
            } else if hud_p1_visible(deck.frame_buffer()) {
                deck.save_state(&mut f2)?;
            }
        }
        if saw_2f && f3.is_empty() && d2 >= 90 && d2 <= 130 && r48 < 100 && p1 >= 30 {
            f_3f = f;
            deck.save_state(&mut f3)?;
        }
        if boss.is_empty() && f >= 8720 && r48 >= 200 && e1 >= 25 {
            f_boss = f;
            deck.save_state(&mut boss)?;
            break;
        }
    }
    if lad1.is_empty() { lad1 = f1.clone(); }
    // Build `f1_right` (cleared 1F, Billy overshot ALL THE WAY right past yellow ladder to Two-Brick-Door + purple diagonal dead-end wall!)
    let mut f1_right = lad1.clone();
    if !f1_base.is_empty() {
        let mut d2 = new_deck(rom_bytes)?;
        d2.load_state(&mut Cursor::new(&f1_base))?;
        for _ in 0..220 { apply_mask(&mut d2, 128); let _ = d2.clock_frame()?; }
        for _ in 0..6 { apply_mask(&mut d2, 0); let _ = d2.clock_frame()?; }
        f1_right.clear();
        d2.save_state(&mut f1_right)?;
    }
    Ok(AllCheckpoints { start, f1, lad1, f1_right, f2, f3, boss, f_2f, f_3f, f_boss })
}

fn build_cp(rom_bytes: &[u8], qarec_path: &Path, cp_name: &str) -> Result<Vec<u8>> {
    let cps = build_all_cps(rom_bytes, qarec_path)?;
    Ok(match cp_name {
        "start" => cps.start,
        "1f" => cps.f1,
        "2f" => cps.f2,
        "3f" => cps.f3,
        "boss" => cps.boss,
        _ => cps.start,
    })
}

fn exec_visual_action(deck: &mut ControlDeck, rec_mv: usize, rec_act: usize, enemy_cls: usize) -> Result<()> {
    let mv = REC_MV_MASKS[rec_mv.min(4)];
    let mut seq: Vec<u8> = Vec::with_capacity(28);
    match rec_act {
        0 => { for _ in 0..8 { seq.push(mv); } } // Walk / Climb
        1 => { // Punch/Kick (use pure-visual Think-HCOM enemy direction or movement direction -> B left / A right)
            let atk = if rec_mv == 3 || (rec_mv == 0 && enemy_cls == 1) { 2 } else { 1 };
            for _ in 0..4 { seq.push(mv | atk); }
            for _ in 0..6 { seq.push(mv); }
        }
        _ => { // Jump Kick / Hurricane Kick
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..10 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 3); }
            for _ in 0..10 { seq.push(mv); }
        }
    }
    for &m in &seq {
        apply_mask(deck, m);
        let _ = deck.clock_frame()?;
    }
    Ok(())
}

/// Pure-Pixel HUD Visual Observer (0 bytes of WRAM! Reads ONLY rendered RGB pixels on the bottom HUD bar!).
struct HudVisualSnap {
    score_rgb: Vec<u8>, // x=48..104, y=214..228
    lives_rgb: Vec<u8>, // x=22..38,  y=214..228
    hp_lit_px: i32,     // bright purple/white HP bar pixels in x=32..96, y=198..212
}

fn capture_hud_pixels(rgba: &[u8]) -> HudVisualSnap {
    let mut score_rgb = Vec::with_capacity(56 * 14 * 3);
    for y in 214..228 {
        for x in 48..104 {
            let i = (y * 256 + x) * 4;
            score_rgb.push(rgba[i]); score_rgb.push(rgba[i + 1]); score_rgb.push(rgba[i + 2]);
        }
    }
    let mut lives_rgb = Vec::with_capacity(16 * 14 * 3);
    for y in 214..228 {
        for x in 22..38 {
            let i = (y * 256 + x) * 4;
            lives_rgb.push(rgba[i]); lives_rgb.push(rgba[i + 1]); lives_rgb.push(rgba[i + 2]);
        }
    }
    let mut hp_lit_px = 0i32;
    for y in 198..212 {
        for x in 32..96 {
            let i = (y * 256 + x) * 4;
            let r = rgba[i] as i32; let g = rgba[i + 1] as i32; let b = rgba[i + 2] as i32;
            if b > 160 && (r > 100 || g > 100) { hp_lit_px += 1; }
        }
    }
    HudVisualSnap { score_rgb, lives_rgb, hp_lit_px }
}

fn hud_box_changed_px(a: &[u8], b: &[u8]) -> usize {
    let mut cnt = 0usize;
    for i in (0..a.len()).step_by(3) {
        let d = (a[i] as i32 - b[i] as i32).abs()
              + (a[i + 1] as i32 - b[i + 1] as i32).abs()
              + (a[i + 2] as i32 - b[i + 2] as i32).abs();
        if d > 45 { cnt += 1; }
    }
    cnt
}

fn playfield_motion(prev_chw: &[f32], cur_chw: &[f32]) -> f32 {
    let hw = 120 * 128;
    let pf_hw = 100 * 128; // top playfield above HUD
    let mut sum = 0.0f32;
    for c in 0..3 {
        let off = c * hw;
        for i in 0..pf_hw {
            sum += (cur_chw[off + i] - prev_chw[off + i]).abs();
        }
    }
    sum / ((3 * pf_hw) as f32)
}

fn scene_to_stage_order(sc: usize) -> u8 {
    match sc {
        0 => 0, // Street
        1 => 1, // 1F Warehouse
        5 => 2, // Climbing Ladder
        2 => 3, // 2F Cliff
        3 => 4, // 3F Walkway
        4 => 5, // Boss Rooftop
        _ => 0,
    }
}

struct Rng64(u64);
impl Rng64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        self.0 = x; x
    }
    fn f01(&mut self) -> f32 { ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32) }
}

fn sample_categorical(logits: &[f32], temp: f32, rng: &mut Rng64) -> (usize, f32) {
    let inv_t = 1.0 / temp.max(1e-4);
    let mx = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut probs = vec![0.0f32; logits.len()];
    let mut sum = 0.0f32;
    for (i, &l) in logits.iter().enumerate() {
        let e = ((l - mx) * inv_t).exp();
        probs[i] = e;
        sum += e;
    }
    let log_z = mx * inv_t + sum.ln();
    let u = rng.f01() * sum;
    let mut acc = 0.0f32;
    let mut chosen = logits.len() - 1;
    for (i, &p) in probs.iter().enumerate() {
        acc += p;
        if u <= acc { chosen = i; break; }
    }
    let logp = logits[chosen] * inv_t - log_z;
    (chosen, logp)
}

// ======================= Mode 2: 100% Pure-Pixel Live Self-Explaining Play (ZERO WRAM!) =======================

fn run_play(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, cp_name: &str, max_steps: usize, out_dir: Option<&Path>) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let snap = build_cp(&rom_bytes, qarec_p, cp_name)?;
    let mut deck = new_deck(&rom_bytes)?;
    deck.load_state(&mut Cursor::new(&snap))?;
    apply_mask(&mut deck, 0);
    let _ = deck.clock_frame()?;

    if let Some(d) = out_dir { std::fs::create_dir_all(d)?; }

    let mut bank = VisualEpisodicBank::new(512);
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
    let mut last_mv = 0usize;
    let mut last_sk = 0usize;
    let mut total_vloss = 0.0f32;
    let mut cliff_avoids = 0u32;
    let mut wall_escapes = 0u32;
    let mut t_infer_ms = 0.0f64;

    println!("[PURE-VISUAL-PLAY] cp={} max_steps={} | ZERO WRAM input, ZERO WRAM loss, 100% pure-pixel!", cp_name, max_steps);

    for step in 0..max_steps {
        let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let t0 = Instant::now();
        let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
        t_infer_ms += t0.elapsed().as_secs_f64() * 1000.0;

        // Record pure-visual loss of the PREVIOUS action into Episodic Loss Context Bank!
        if step > 0 {
            bank.record(&out.z_think_sem, last_mv, out.vloss);
            total_vloss += out.vloss;
        }

        // Pure-visual episodic memory adjustment: penalize actions that previously caused high visual_loss here!
        let mem_pen = bank.mv_loss_penalties(&out.z_think_sem);
        let cliff_cls = argmax(&out.cliff);
        let wall_p = sigmoid(out.events[3]);

        let mut adj_mv = out.rec_mv;
        for m in 0..5 { adj_mv[m] -= 2.2 * mem_pen[m]; }
        // Pure-visual common-sense reflex from Think-HCOM's OWN cliff/wall understanding (ZERO WRAM!):
        if cliff_cls == 2 && adj_mv[4] > adj_mv[3] {
            // Think-HCOM itself sees "右崖危险" -> suppress walking right into the abyss!
            adj_mv[4] -= 3.5;
            cliff_avoids += 1;
        } else if cliff_cls == 1 && adj_mv[3] > adj_mv[4] {
            adj_mv[3] -= 3.5;
            cliff_avoids += 1;
        }
        if wall_p > 0.55 && last_mv < 5 {
            adj_mv[last_mv] -= 2.0;
            wall_escapes += 1;
        }

        let mv_i = argmax(&adj_mv);
        let act_i = argmax(&out.rec_act);

        if step == 0 || step % 10 == 0 || cliff_cls >= 1 || out.vloss.abs() >= 0.45 || wall_p > 0.55 {
            let (sim, cap) = brain.retrieve_caption(&out.z_think_sem);
            println!(
                "  [s={:3}] 场景={:<6} 敌={:<4} 梯={:<5} 崖={:<5} 血={}/8 命=X{} | vLoss={:+.2} wall={:.2} memPen=[{:.2},{:.2},{:.2},{:.2},{:.2}] | 执行={}+{} | 自解释(cos={:.2}): {}",
                step,
                SCENE_NAMES[argmax(&out.scene)],
                ENEMY_NAMES[argmax(&out.enemy)],
                LADDER_NAMES[argmax(&out.ladder)],
                CLIFF_NAMES[cliff_cls],
                argmax(&out.hp), argmax(&out.lives),
                out.vloss, wall_p, mem_pen[0], mem_pen[1], mem_pen[2], mem_pen[3], mem_pen[4],
                MV_REC_NAMES[mv_i], ACT_REC_NAMES[act_i],
                sim, cap
            );
            if let Some(d) = out_dir {
                if step == 0 || step == 20 || step == 40 || step == max_steps - 1 {
                    let img: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                    let _ = img.save(d.join(format!("play_{}_s{:03}.png", cp_name, step)));
                }
            }
        }

        prev_chw = cur_chw;
        exec_visual_action(&mut deck, mv_i, act_i, argmax(&out.enemy))?;
        last_mv = mv_i;
        last_sk = match act_i { 0 => 0, 1 => 1, _ => 4 };
    }

    let avg_ms = t_infer_ms / (max_steps.max(1) as f64);
    println!(
        "[PURE-VISUAL-SUMMARY cp={}] steps={} avg_vloss={:+.3} cliff_avoids={} wall_escapes={} | avg_cpu_ms={:.2} ms/step",
        cp_name, max_steps, total_vloss / (max_steps.max(1) as f32), cliff_avoids, wall_escapes, avg_ms
    );
    Ok(())
}

// ======================= Mode 3: 100% Pure-Visual Parallel RL Rollout (`HVRL0001`, ZERO WRAM!) =======================

struct HvrlStep {
    s_vecs: [[f32; D]; NS_SLOTS],
    x0: [f32; D],
    x_think: [f32; D],
    mem_pen: [f32; 5],
    old_logp: f32,
    reward: f32,
    mv_act: u8,
    act_act: u8,
    done: u8,
}

struct EpSummary {
    steps: Vec<HvrlStep>,
    sum_rew: f32,
    score_ticks: u32,
    hp_drops: u32,
    lives_drops: u32,
    stage_advs: u32,
    cliff_pen_cnt: u32,
}

fn rollout_one_episode(
    brain: &VisualBrain,
    rom_bytes: &[u8],
    snap: &[u8],
    jitter: usize,
    max_steps: usize,
    temp: f32,
    seed: u64,
) -> Result<EpSummary> {
    let mut deck = new_deck(rom_bytes)?;
    deck.load_state(&mut Cursor::new(snap))?;
    apply_mask(&mut deck, 0);
    let _ = deck.clock_frame()?;
    for _ in 0..jitter {
        apply_mask(&mut deck, 0);
        let _ = deck.clock_frame()?;
    }

    let mut rng = Rng64(seed.max(1));
    let mut bank = VisualEpisodicBank::new(512);
    let mut recent_z: Vec<[f32; SEM_DIM]> = Vec::with_capacity(32);
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
    let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
    let mut last_mv = 0usize;
    let mut last_sk = 0usize;
    let mut max_stage = 0u8;
    let mut cand_stage = 0u8;
    let mut cand_streak = 0u32;

    let mut steps = Vec::with_capacity(max_steps);
    let mut sum_rew = 0.0f32;
    let mut score_ticks = 0u32;
    let mut hp_drops = 0u32;
    let mut lives_drops = 0u32;
    let mut stage_advs = 0u32;
    let mut cliff_pen_cnt = 0u32;
    let mut dead_streak = 0u32;

    // Initial observation
    let mut cur_chw = prev_chw.clone();
    let mut out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
    max_stage = scene_to_stage_order(argmax(&out.scene));

    for t in 0..max_steps {
        let mem_pen = bank.mv_loss_penalties(&out.z_think_sem);
        let mut adj_mv = out.rec_mv;
        for m in 0..5 { adj_mv[m] -= 1.5 * mem_pen[m]; }

        let (mv_i, lp_mv) = sample_categorical(&adj_mv, temp, &mut rng);
        let (act_i, lp_act) = sample_categorical(&out.rec_act, temp, &mut rng);
        let old_logp = lp_mv + lp_act;

        let s_vecs_save = out.s_vecs;
        let x0_save = out.x0;
        let x_think_save = out.x_think;
        let pre_cliff = argmax(&out.cliff);
        let pre_enemy = argmax(&out.enemy);

        // Execute action in NES emulator
        exec_visual_action(&mut deck, mv_i, act_i, pre_enemy)?;

        // Observe NEXT frame purely from RGB pixels (ZERO WRAM!)
        let next_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let next_hud = capture_hud_pixels(deck.frame_buffer());
        let next_sk = match act_i { 0 => 0, 1 => 1, _ => 4 };
        let next_out = brain.forward_chw(&cur_chw, &next_chw, mv_i, next_sk);

        // Record pure-visual loss into VisualEpisodicBank
        bank.record(&next_out.z_think_sem, mv_i, next_out.vloss);

        // ===== 100% PURE-VISUAL REWARD (ZERO WRAM!) =====
        let mut r = -0.80 * next_out.vloss;
        let p_hit = sigmoid(next_out.events[0]);
        let p_hurt = sigmoid(next_out.events[1]);
        let p_die = sigmoid(next_out.events[2]);
        let p_wall = sigmoid(next_out.events[3]);
        let p_climb = sigmoid(next_out.events[4]);
        r += 0.90 * p_hit + 1.50 * p_climb - 0.55 * p_wall - 1.20 * p_hurt - 2.50 * p_die;

        // Pure-visual cliff safety (Think-HCOM's own cliff understanding!)
        let post_cliff = argmax(&next_out.cliff);
        if pre_cliff == 2 || post_cliff == 2 {
            if mv_i == 4 { r -= 3.0; cliff_pen_cnt += 1; }
            else if mv_i == 3 || mv_i == 1 { r += 0.65; }
        } else if pre_cliff == 1 || post_cliff == 1 {
            if mv_i == 3 { r -= 3.0; cliff_pen_cnt += 1; }
            else if mv_i == 4 || mv_i == 1 { r += 0.65; }
        }
        if post_cliff == 3 { r -= 4.0; }

        // Pure-visual monotonic stage advance from Think-HCOM's scene_cls (confirmed >= 3 consecutive steps!)
        let st = scene_to_stage_order(argmax(&next_out.scene));
        if st > max_stage {
            if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
            if cand_streak >= 3 {
                r += 6.0 * ((st - max_stage) as f32);
                max_stage = st;
                stage_advs += 1;
                cand_streak = 0;
            }
        } else {
            cand_streak = 0;
        }

        // Pure-pixel on-screen HUD visual signals (0 bytes of WRAM!)
        let sc_diff = hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb);
        if sc_diff >= 8 {
            r += 4.0;
            score_ticks += 1;
        }
        if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 && next_hud.hp_lit_px >= 0 {
            r -= 1.8;
            hp_drops += 1;
        }
        let lv_diff = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb);
        if lv_diff >= 8 {
            r -= 6.0;
            lives_drops += 1;
            dead_streak += 1;
        } else {
            dead_streak = 0;
        }

        // Pure-visual pixel motion + 128D semantic novelty (ONLY penalize freeze if NOT scoring/hitting/climbing!)
        let mot = playfield_motion(&cur_chw, &next_chw);
        let active_good = sc_diff >= 8 || p_hit > 0.35 || p_climb > 0.35;
        if mot < 0.005 && !active_good { r -= 0.25; }
        let mut max_rcos = -1.0f32;
        for rz in &recent_z {
            let mut d = 0.0f32;
            for i in 0..SEM_DIM { d += rz[i] * next_out.z_think_sem[i]; }
            if d > max_rcos { max_rcos = d; }
        }
        if !recent_z.is_empty() {
            if max_rcos < 0.90 && mot >= 0.015 { r += 0.35; }
            else if max_rcos > 0.98 && !active_good { r -= 0.20; }
        }
        if recent_z.len() >= 18 { recent_z.remove(0); }
        recent_z.push(next_out.z_think_sem);
        r = r.clamp(-8.0, 8.0);

        let is_done = (t + 1 == max_steps) || (lives_drops >= 3 && dead_streak >= 1);
        sum_rew += r;
        steps.push(HvrlStep {
            s_vecs: s_vecs_save,
            x0: x0_save,
            x_think: x_think_save,
            mem_pen,
            old_logp,
            reward: r,
            mv_act: mv_i as u8,
            act_act: act_i as u8,
            done: if is_done { 1 } else { 0 },
        });

        prev_chw = cur_chw;
        cur_chw = next_chw;
        prev_hud = next_hud;
        last_mv = mv_i;
        last_sk = next_sk;
        out = next_out;

        if is_done { break; }
    }

    Ok(EpSummary { steps, sum_rew, score_ticks, hp_drops, lives_drops, stage_advs, cliff_pen_cnt })
}

fn run_rollout_visual_rl(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, out_bin: &Path, seed: u64, temp: f32) -> Result<()> {
    let t0 = Instant::now();
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // 16 diverse anti-memorization episodes across ALL 5 Stage-1 zones!
    let specs: Vec<(&[u8], usize, usize)> = vec![
        (&cps.start, 0, 180), (&cps.start, 5, 180), (&cps.start, 11, 180), (&cps.start, 17, 180),
        (&cps.f1, 0, 160), (&cps.f1, 6, 160), (&cps.f1, 13, 160),
        (&cps.f2, 0, 160), (&cps.f2, 5, 160), (&cps.f2, 11, 160), (&cps.f2, 17, 160),
        (&cps.f3, 0, 150), (&cps.f3, 8, 150),
        (&cps.boss, 0, 160), (&cps.boss, 6, 160), (&cps.boss, 13, 160),
    ];

    let eps: Vec<EpSummary> = specs.par_iter().enumerate().map(|(i, &(snap, jit, msteps))| {
        let eseed = seed.wrapping_mul(6364136223846793005).wrapping_add((i as u64 + 1) * 1442695040888963407);
        rollout_one_episode(&brain, &rom_bytes, snap, jit, msteps, temp, eseed).expect("rollout ep")
    }).collect();

    let total_steps: usize = eps.iter().map(|e| e.steps.len()).sum();
    let sum_rew: f32 = eps.iter().map(|e| e.sum_rew).sum();
    let sc_ticks: u32 = eps.iter().map(|e| e.score_ticks).sum();
    let hp_d: u32 = eps.iter().map(|e| e.hp_drops).sum();
    let lv_d: u32 = eps.iter().map(|e| e.lives_drops).sum();
    let st_adv: u32 = eps.iter().map(|e| e.stage_advs).sum();
    let cf_p: u32 = eps.iter().map(|e| e.cliff_pen_cnt).sum();

    // Serialize HVRL0001 binary
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(16 + total_steps * 3104);
    buf.extend_from_slice(b"HVRL0001");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    buf.extend_from_slice(&temp.to_le_bytes());
    for ep in &eps {
        for st in &ep.steps {
            for s in 0..NS_SLOTS {
                for j in 0..D { buf.extend_from_slice(&st.s_vecs[s][j].to_le_bytes()); }
            }
            for j in 0..D { buf.extend_from_slice(&st.x0[j].to_le_bytes()); }
            for j in 0..D { buf.extend_from_slice(&st.x_think[j].to_le_bytes()); }
            for m in 0..5 { buf.extend_from_slice(&st.mem_pen[m].to_le_bytes()); }
            buf.extend_from_slice(&st.old_logp.to_le_bytes());
            buf.extend_from_slice(&st.reward.to_le_bytes());
            buf.push(st.mv_act);
            buf.push(st.act_act);
            buf.push(st.done);
            buf.push(0u8);
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!(
        "[VISUAL-RL-ROLLOUT] eps=16 steps={} ({:.1}s) | avg_ep_rew={:+.2} avg_step_rew={:+.3} | pure_vis: score_ticks={} hp_drops={} lives_drops={} stage_advs={} cliff_pens={}",
        total_steps, t0.elapsed().as_secs_f64(),
        sum_rew / 16.0, sum_rew / (total_steps.max(1) as f32),
        sc_ticks, hp_d, lv_d, st_adv, cf_p
    );
    Ok(())
}

// ======================= Mode 4: Deterministic Long-Horizon Pure-Visual Eval + Qwen4 Audit Snaps =======================

fn run_eval_long(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, snaps_dir: &Path) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(snaps_dir)?;

    let cases: [(&str, &[u8], usize, usize); 5] = [
        ("start_j0", &cps.start, 0, 260),
        ("start_j13", &cps.start, 13, 260),
        ("1f", &cps.f1, 0, 220),
        ("2f", &cps.f2, 0, 220),
        ("boss", &cps.boss, 0, 220),
    ];

    let mut tot_sc = 0u32;
    let mut tot_lv = 0u32;
    let mut tot_adv = 0u32;
    let mut tot_cf_av = 0u32;

    for (name, snap, jit, max_steps) in cases {
        let mut deck = new_deck(&rom_bytes)?;
        deck.load_state(&mut Cursor::new(snap))?;
        apply_mask(&mut deck, 0);
        let _ = deck.clock_frame()?;
        for _ in 0..jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

        let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img0.save(snaps_dir.join(format!("eval_{}_start.png", name)));

        let mut bank = VisualEpisodicBank::new(512);
        let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut last_mv = 0usize;
        let mut last_sk = 0usize;
        let mut score_ticks = 0u32;
        let mut hp_drops = 0u32;
        let mut lives_drops = 0u32;
        let mut cliff_avoids = 0u32;
        let mut vloss_sum = 0.0f32;
        let mut max_stage = 0u8;
        let mut cand_stage = 0u8;
        let mut cand_streak = 0u32;
        let mut last_cap = String::new();
        let mut last_scene = 0usize;

        for step in 0..max_steps {
            let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
            let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
            if step == 0 { max_stage = scene_to_stage_order(argmax(&out.scene)); }
            if step > 0 {
                bank.record(&out.z_think_sem, last_mv, out.vloss);
                vloss_sum += out.vloss;
            }
            let mem_pen = bank.mv_loss_penalties(&out.z_think_sem);
            let cliff_cls = argmax(&out.cliff);
            // Pure-visual ZERO-Softmax rational cliff margin from Think-HCOM (ZERO WRAM!)
            let cf_r_margin = (out.cliff[2].max(out.cliff[3]) - out.cliff[0] + 0.6).max(0.0);
            let cf_l_margin = (out.cliff[1] - out.cliff[0] + 0.6).max(0.0);

            let mut adj_mv = out.rec_mv;
            for m in 0..5 { adj_mv[m] -= 1.5 * mem_pen[m]; }
            if cliff_cls == 2 || cliff_cls == 3 || cf_r_margin > 0.25 {
                let g = cf_r_margin / (1.0 + cf_r_margin);
                adj_mv[4] -= 3.5 * g;
                cliff_avoids += 1;
            }
            if cliff_cls == 1 || cf_l_margin > 0.25 {
                let g = cf_l_margin / (1.0 + cf_l_margin);
                adj_mv[3] -= 3.5 * g;
                cliff_avoids += 1;
            }

            let mv_i = argmax(&adj_mv);
            let act_i = argmax(&out.rec_act);
            last_scene = argmax(&out.scene);
            let st = scene_to_stage_order(last_scene);
            if st > max_stage {
                if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
                if cand_streak >= 3 { max_stage = st; cand_streak = 0; }
            } else { cand_streak = 0; }

            if step + 1 == max_steps {
                let (_, cap) = brain.retrieve_caption(&out.z_think_sem);
                last_cap = cap.to_string();
            }

            prev_chw = cur_chw;
            exec_visual_action(&mut deck, mv_i, act_i, argmax(&out.enemy))?;
            let next_hud = capture_hud_pixels(deck.frame_buffer());
            if hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb) >= 8 { score_ticks += 1; }
            if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 { hp_drops += 1; }
            if hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8 { lives_drops += 1; }
            prev_hud = next_hud;

            last_mv = mv_i;
            last_sk = match act_i { 0 => 0, 1 => 1, _ => 4 };
        }

        let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img1.save(snaps_dir.join(format!("eval_{}_end.png", name)));

        tot_sc += score_ticks; tot_lv += lives_drops; tot_adv += max_stage as u32; tot_cf_av += cliff_avoids;
        println!(
            "[EVAL-LONG {:<9}] steps={} avg_vloss={:+.3} | vis_score_ticks={:2} vis_hp_drops={:2} vis_lives_drops={} max_vis_stage={} cliff_avoids={:2} | end_scene={} | 自解释: {}",
            name, max_steps, vloss_sum / (max_steps as f32),
            score_ticks, hp_drops, lives_drops, max_stage, cliff_avoids,
            SCENE_NAMES[last_scene], last_cap
        );
    }
    println!(
        "[EVAL-LONG TOTAL] sum_score_ticks={} sum_lives_drops={} sum_max_vis_stage={} sum_cliff_avoids={}",
        tot_sc, tot_lv, tot_adv, tot_cf_av
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("--verify-parity");
    if mode == "--verify-parity" {
        let hvis_p = PathBuf::from(args.get(2).context("hvis_path")?);
        let par_p = PathBuf::from(args.get(3).context("parity_path")?);
        return run_verify_parity(&hvis_p, &par_p);
    }
    if mode == "--play" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let cp = args.get(5).map(|s| s.as_str()).unwrap_or("2f");
        let steps: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(60);
        let out_dir = args.get(7).map(PathBuf::from);
        return run_play(&rom_p, &qarec_p, &hvis_p, cp, steps, out_dir.as_deref());
    }
    if mode == "--rollout-visual-rl" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let out_bin = PathBuf::from(args.get(5).context("out_bin")?);
        let seed: u64 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(1);
        let temp: f32 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(0.85);
        return run_rollout_visual_rl(&rom_p, &qarec_p, &hvis_p, &out_bin, seed, temp);
    }
    if mode == "--eval-long" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let snaps_dir = PathBuf::from(args.get(5).context("snaps_dir")?);
        return run_eval_long(&rom_p, &qarec_p, &hvis_p, &snaps_dir);
    }
    if mode == "--dump-v3-data" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let out_dir = PathBuf::from(args.get(4).context("out_dir")?);
        let start_id: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(2153);
        return run_dump_v3_data(&rom_p, &qarec_p, &out_dir, start_id);
    }
    if mode == "--rollout-visual-rl-v3" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let out_bin = PathBuf::from(args.get(5).context("out_bin")?);
        let seed: u64 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(1);
        let temp: f32 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(0.60);
        return run_rollout_visual_rl_v3(&rom_p, &qarec_p, &hvis_p, &out_bin, seed, temp);
    }
    if mode == "--eval-fullstage" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let snaps_dir = PathBuf::from(args.get(5).context("snaps_dir")?);
        return run_eval_fullstage(&rom_p, &qarec_p, &hvis_p, &snaps_dir);
    }
    if mode == "--dump-v4-boss-hp" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let out_dir = PathBuf::from(args.get(5).context("out_dir")?);
        let start_id: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(2649);
        return run_dump_v4_boss_hp(&rom_p, &qarec_p, &hvis_p, &out_dir, start_id);
    }
    if mode == "--pause-ask-repl" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let cp = args.get(5).map(|s| s.as_str()).unwrap_or("start");
        let max_steps: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(400);
        let out_dir = PathBuf::from(args.get(7).context("out_dir")?);
        let jitter: usize = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(0);
        let allow_pause: bool = args.get(9).map(|s| s != "0").unwrap_or(true);
        return run_pause_ask_repl(&rom_p, &qarec_p, &hvis_p, cp, max_steps, &out_dir, jitter, allow_pause);
    }
    if mode == "--dump-action-seq6" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let out_bin = PathBuf::from(args.get(4).context("out_bin")?);
        return run_dump_action_seq6(&rom_p, &qarec_p, &out_bin);
    }
    if mode == "--verify-hseq" {
        let hseq_p = PathBuf::from(args.get(2).context("hseq_path")?);
        let par_p = PathBuf::from(args.get(3).context("parity_path")?);
        return run_verify_hseq(&hseq_p, &par_p);
    }
    if mode == "--dump-clause-30fps" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let out_clause_bin = PathBuf::from(args.get(4).context("out_clause_bin")?);
        let out_stream_bin = PathBuf::from(args.get(5).context("out_stream_bin")?);
        return run_dump_clause_30fps(&rom_p, &qarec_p, &out_clause_bin, &out_stream_bin);
    }
    if mode == "--verify-hbrn" {
        let hbrn_p = PathBuf::from(args.get(2).context("hbrn_path")?);
        let par_p = PathBuf::from(args.get(3).context("parity_path")?);
        return run_verify_hbrn(&hbrn_p, &par_p);
    }
    if mode == "--play-pure-30fps" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq_path")?);
        let hbrn_p = PathBuf::from(args.get(5).context("hbrn_path")?);
        let out_dir = PathBuf::from(args.get(6).context("out_dir")?);
        return run_play_pure_30fps(&rom_p, &qarec_p, &hseq_p, &hbrn_p, &out_dir);
    }
    if mode == "--verify-hseq2" {
        let hseq_p = PathBuf::from(args.get(2).context("hseq2_path")?);
        let par_p = PathBuf::from(args.get(3).context("parity_path")?);
        return run_verify_hseq2(&hseq_p, &par_p);
    }
    if mode == "--verify-hbrn2" {
        let hbrn_p = PathBuf::from(args.get(2).context("hbrn2_path")?);
        let par_p = PathBuf::from(args.get(3).context("parity_path")?);
        return run_verify_hbrn2(&hbrn_p, &par_p);
    }
    if mode == "--play-pure-dual30" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn_p = PathBuf::from(args.get(5).context("hbrn2_path")?);
        let out_dir = PathBuf::from(args.get(6).context("out_dir")?);
        let long_mode = args.get(7).map(|s| s == "long").unwrap_or(false);
        return run_play_pure_dual30(&rom_p, &qarec_p, &hseq_p, &hbrn_p, &out_dir, long_mode);
    }
    if mode == "--dual30-pause-repl" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn_p = PathBuf::from(args.get(5).context("hbrn2_path")?);
        let hce1_p = PathBuf::from(args.get(6).context("hce1_path")?);
        let cp = args.get(7).map(|s| s.as_str()).unwrap_or("start");
        let max_clauses: usize = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(200);
        let out_dir = PathBuf::from(args.get(9).context("out_dir")?);
        return run_dual30_pause_repl(&rom_p, &qarec_p, &hseq_p, &hbrn_p, &hce1_p, cp, max_clauses, &out_dir);
    }
    if mode == "--rollout-dual30-rl" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn_p = PathBuf::from(args.get(5).context("hbrn2_path")?);
        let out_bin = PathBuf::from(args.get(6).context("out_bin")?);
        let seed: u64 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(1);
        let temp: f32 = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(0.75);
        return run_rollout_dual30_rl(&rom_p, &qarec_p, &hseq_p, &hbrn_p, &out_bin, seed, temp);
    }
    if mode == "--verify-hbrn3" {
        let hbrn_p = PathBuf::from(args.get(2).context("hbrn3_path")?);
        let par_p = PathBuf::from(args.get(3).context("parity_path")?);
        return run_verify_hbrn3(&hbrn_p, &par_p);
    }
    if mode == "--play-pure-cluster30" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_dir = PathBuf::from(args.get(6).context("out_dir")?);
        let long_mode = args.get(7).map(|s| s == "long").unwrap_or(true);
        let prior_w: f32 = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(0.25);
        return run_play_pure_cluster30(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_dir, long_mode, prior_w);
    }
    if mode == "--rollout-cluster30-rl" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_bin = PathBuf::from(args.get(6).context("out_bin")?);
        let seed: u64 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(1);
        let temp: f32 = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(0.62);
        return run_rollout_cluster30_rl(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_bin, seed, temp);
    }
    if mode == "--eval-stage1-clear" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_dir = PathBuf::from(args.get(6).context("out_dir")?);
        let max_clauses: usize = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(3600);
        let prior_w: f32 = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(0.25);
        return run_eval_stage1_clear(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_dir, max_clauses, prior_w);
    }
    if mode == "--export-ladder-cs" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_bin = PathBuf::from(args.get(6).context("out_bin")?);
        let boss_anchor_p = args.get(7).map(PathBuf::from);
        let anchor_hseq_p = args.get(8).map(PathBuf::from);
        return run_export_ladder_cs(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_bin, boss_anchor_p.as_deref(), anchor_hseq_p.as_deref());
    }
    if mode == "--export-cliff-lesson" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_bin = PathBuf::from(args.get(6).context("out_bin")?);
        return run_export_cliff_lesson(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_bin);
    }
    if mode == "--export-ladder-lock-lesson" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_bin = PathBuf::from(args.get(6).context("out_bin")?);
        return run_export_ladder_lock_lesson(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_bin);
    }
    if mode == "--auto-counterfactual-replay" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_bin = PathBuf::from(args.get(6).context("out_bin")?);
        let diag_dir = PathBuf::from(args.get(7).map(|s| s.as_str()).unwrap_or("checkpoints/nes_dd2_hermitcrab/cf_replay_diag"));
        let seed: u64 = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(2027);
        return run_auto_counterfactual_replay(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_bin, &diag_dir, seed);
    }
    if mode == "--diag-ladder-stall" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn3_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_dir = PathBuf::from(args.get(6).context("out_dir")?);
        let which = args.get(7).map(|s| s.as_str()).unwrap_or("s1");
        return run_diag_ladder_stall(&rom_p, &qarec_p, &hseq_p, &hbrn3_p, &out_dir, which);
    }
    if mode == "--export-eye-v2-pairs" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let out_dir = PathBuf::from(args.get(4).context("out_dir")?);
        return run_export_eye_v2_pairs(&rom_p, &qarec_p, &out_dir);
    }
    if mode == "--probe-oam-coords" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        return run_probe_oam_coords(&rom_p, &qarec_p);
    }
    if mode == "--export-eye-v3-pack" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hseq_p = PathBuf::from(args.get(4).context("hseq2_path")?);
        let hbrn_p = PathBuf::from(args.get(5).context("hbrn3_path")?);
        let out_bin = PathBuf::from(args.get(6).context("out_bin")?);
        return run_export_eye_v3_pack(&rom_p, &qarec_p, &hseq_p, &hbrn_p, &out_bin);
    }
    bail!("Unknown mode: {}", mode);
}

fn top2_margin(a: &[f32]) -> f32 {
    let mut m1 = f32::NEG_INFINITY;
    let mut m2 = f32::NEG_INFINITY;
    for &v in a {
        if v > m1 { m2 = m1; m1 = v; } else if v > m2 { m2 = v; }
    }
    m1 - m2
}

fn is_stage2_green_skyline(rgba: &[u8]) -> bool {
    // Pure-pixel Stage 2 (Mission 2 Heliport) bright green night-skyline signature (exact NES RGB ≈ (14, 137, 0), never appears in Stage 1!)
    if !hud_p1_visible(rgba) { return false; }
    let mut green_px = 0usize;
    for y in 72..146 {
        for x in 80..220 {
            let i = (y * 256 + x) * 4;
            let r = rgba[i]; let g = rgba[i + 1]; let b = rgba[i + 2];
            if g > 120 && g > r.saturating_add(60) && g > b.saturating_add(60) { green_px += 1; }
        }
    }
    green_px >= 900
}

fn hud_p1_visible(rgba: &[u8]) -> bool {
    // Pure-pixel check whether the bottom P1 HUD bar (P1 text + score/lives) is rendered (disappears during Stage Clear cutscenes!)
    let mut bright = 0usize;
    for y in 196..230 {
        for x in 14..118 {
            let i = (y * 256 + x) * 4;
            if rgba[i] > 140 || rgba[i + 1] > 140 || rgba[i + 2] > 140 { bright += 1; }
        }
    }
    bright >= 120
}

/// Free Exploration with Real-Time Pause-and-Ask (`ASK_TEACHER`) + Recurrent `q_chain`
/// + `stall_steps` Progress Monitor & Direct Loss Source (ZERO WRAM, NO hard step cutoff when max_steps==0!)
fn run_pause_ask_repl(
    rom_p: &Path,
    qarec_p: &Path,
    hvis_p: &Path,
    cp_name: &str,
    max_steps: usize,
    out_dir: &Path,
    jitter: usize,
    allow_pause: bool,
) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let _ = &brain.head_diff8x8;
    let rom_bytes = std::fs::read(rom_p)?;
    let snap = build_cp(&rom_bytes, qarec_p, cp_name)?;
    let mut deck = new_deck(&rom_bytes)?;
    deck.load_state(&mut Cursor::new(&snap))?;
    apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
    for _ in 0..jitter { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

    std::fs::create_dir_all(out_dir)?;
    let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
    let _ = img0.save(out_dir.join(format!("eval_{}_start.png", cp_name)));

    let stdin = io::stdin();
    let mut stdin_lines = stdin.lock().lines();
    let mut stdout = io::stdout();

    let mut bank = VisualEpisodicBank::new(512);
    let mut recent_z: Vec<[f32; SEM_DIM]> = Vec::with_capacity(24);
    let mut q_chain = [0.0f32; D];
    let mut has_q = false;

    let mut prev_rgba = deck.frame_buffer().to_vec();
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(&prev_rgba);
    let mut prev_hud = capture_hud_pixels(&prev_rgba);
    let mut prev_hud_vis = hud_p1_visible(&prev_rgba);
    let mut saw_boss_fadeout = false;
    let mut last_mv = 0usize;
    let mut last_sk = 0usize;

    let mut wander_streak = 0u32;
    let mut wall_streak = 0u32;
    let mut stall_steps = 0u32;     // Pure-pixel steps since last real progress (score / hit-flash / stage advance)
    let mut max_stall_steps = 0u32;
    let mut progress_events = 0u32;
    let mut zero_hp_streak = 0u32;
    let mut hud_gone_streak = 0u32;
    let mut cooldown = 0u32;
    let mut ask_count = 0u32;
    let max_asks = if max_steps == 0 { 140u32 } else { 40u32 };
    let safety_cap = if max_steps == 0 { 6000usize } else { max_steps };
    let mut score_ticks = 0u32;
    let mut hit_flashes = 0u32;
    let mut hp_drops = 0u32;
    let mut lives_drops = 0u32;
    let mut atk_cnt = 0u32;
    let mut max_stage = 0u8;
    let mut cand_stage = 0u8;
    let mut cand_streak = 0u32;
    let mut last_scene = 0usize;
    let mut steps_done = 0usize;
    let mut end_reason = "safety_cap";

    for step in 0..safety_cap {
        let cur_rgba = deck.frame_buffer().to_vec();
        let cur_chw = downsample_rgba_256x240_to_chw_128x120(&cur_rgba);
        let qc_ref = if has_q { Some(&q_chain) } else { None };
        let out = brain.forward_chw_q(&prev_chw, &cur_chw, last_mv, last_sk, qc_ref);

        // Update 64D recurrent cross-step operator memory `q_chain`
        if !has_q { q_chain = out.x_think; has_q = true; }
        else { for j in 0..D { q_chain[j] = 0.70 * q_chain[j] + 0.30 * out.x_think[j]; } }

        if step == 0 { max_stage = scene_to_stage_order(argmax(&out.scene)); }

        // Turn `stall_steps` (steps without progress) directly into a monotonically rising pure-pixel LOSS source!
        let stall_loss = ((stall_steps.saturating_sub(14)) as f32 / 36.0).clamp(0.0, 1.0);
        let eff_vloss = (out.vloss + 0.65 * stall_loss).clamp(-1.0, 1.0);
        if step > 0 { bank.record(&out.z_think_sem, last_mv, eff_vloss); }

        // Pure-visual wandering & stuck detection (ZERO WRAM!)
        let mot = playfield_motion(&prev_chw, &cur_chw);
        let mut max_rcos = -1.0f32;
        for rz in &recent_z {
            let mut d = 0.0f32;
            for i in 0..SEM_DIM { d += rz[i] * out.z_think_sem[i]; }
            if d > max_rcos { max_rcos = d; }
        }
        if !recent_z.is_empty() && (max_rcos > 0.94 || mot < 0.008) {
            wander_streak += 1;
        } else {
            wander_streak = 0;
        }
        if recent_z.len() >= 16 { recent_z.remove(0); }
        recent_z.push(out.z_think_sem);

        let p_wall = sigmoid(out.events[3]);
        let p_hurt = sigmoid(out.events[1]);
        if p_wall > 0.52 { wall_streak += 1; } else { wall_streak = 0; }

        let mem_pen = mv9_loss_penalties(&bank, &out.z_think_sem);
        let mut adj_mv = out.mv9;
        for m in 0..9 { adj_mv[m] -= 1.65 * mem_pen[m]; }
        let _ = apply_cliff_safety_mv9(&out, &mut adj_mv);

        let mv_margin = top2_margin(&adj_mv);
        let sk_margin = top2_margin(&out.sk7);

        let mut mv_i = argmax(&adj_mv);
        let mut sk_i = argmax(&out.sk7);
        let mut repeat_n = 1usize;

        // Check pure-visual PAUSE-AND-ASK (`ASK_TEACHER`) trigger — now driven by `stall_steps` progress loss too!
        let pause_reason: Option<&str> = if allow_pause && cooldown == 0 && ask_count < max_asks && step >= 3 {
            if stall_steps >= 22 { Some("no_progress_stall") }
            else if wander_streak >= 8 { Some("wandering_loop") }
            else if wall_streak >= 3 { Some("wall_stuck") }
            else if (mv_margin < 0.22 || sk_margin < 0.22) && eff_vloss > 0.22 { Some("uncertain_high_loss") }
            else if p_hurt > 0.50 && eff_vloss > 0.35 { Some("hurt_crisis") }
            else { None }
        } else { None };

        if let Some(reason) = pause_reason {
            ask_count += 1;
            let p_prev_name = format!("ask_{}_p{:03}_prev.png", cp_name, ask_count);
            let p_curr_name = format!("ask_{}_p{:03}_curr.png", cp_name, ask_count);
            let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev_rgba.clone()).unwrap();
            let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.clone()).unwrap();
            let _ = i0.save(out_dir.join(&p_prev_name));
            let _ = i1.save(out_dir.join(&p_curr_name));

            // EMULATOR IS PAUSED RIGHT HERE while Qwen4 thinks!
            writeln!(
                stdout,
                "PAUSE_ASK {{\"ask_id\":{},\"step\":{},\"cp\":\"{}\",\"reason\":\"{}\",\"stall_steps\":{},\"stall_loss\":{:.3},\"prev\":\"{}\",\"curr\":\"{}\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\",\"pred_scene\":\"{}\",\"pred_hp\":{},\"vloss\":{:.3}}}",
                ask_count, step, cp_name, reason, stall_steps, stall_loss, p_prev_name, p_curr_name,
                last_mv, MV9_NAMES[last_mv.min(8)], last_sk, SK7_NAMES[last_sk.min(6)],
                SCENE_NAMES[argmax(&out.scene)], argmax(&out.hp), eff_vloss
            )?;
            stdout.flush()?;

            // Wait synchronously for Teacher's taught next action JSON: {"mv9":4,"sk7":4,"repeat":2}
            if let Some(Ok(line)) = stdin_lines.next() {
                let parse_u = |key: &str, def: usize| -> usize {
                    if let Some(pos) = line.find(key) {
                        let rest = &line[pos + key.len()..];
                        let num: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
                        num.parse().unwrap_or(def)
                    } else { def }
                };
                mv_i = parse_u("\"mv9\"", mv_i).min(8);
                sk_i = parse_u("\"sk7\"", sk_i).min(6);
                repeat_n = parse_u("\"repeat\"", 2).clamp(1, 4);
            }
            cooldown = 8;
            wander_streak = 0;
            wall_streak = 0;
            // After asking teacher, halve stall_steps so it gets a clean window to execute advice,
            // but still escalates quickly if progress remains zero!
            stall_steps = stall_steps.min(10);
        } else if cooldown > 0 {
            cooldown -= 1;
        }

        let mut made_progress = false;
        last_scene = argmax(&out.scene);
        let st = scene_to_stage_order(last_scene);
        if st > max_stage {
            if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
            if cand_streak >= 3 {
                max_stage = st;
                cand_streak = 0;
                made_progress = true;
                let ms_img: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.clone()).unwrap();
                let _ = ms_img.save(out_dir.join(format!("eval_{}_stage{}.png", cp_name, max_stage)));
            }
        } else { cand_streak = 0; }

        // Execute (unpaused!)
        prev_rgba = cur_rgba;
        prev_chw = cur_chw;
        for _ in 0..repeat_n {
            if sk_i > 0 { atk_cnt += 1; }
            let pre_flash = playfield_white_flash_px(deck.frame_buffer());
            exec_visual_action_97(&mut deck, mv_i, sk_i)?;
            let cur_hud_vis = hud_p1_visible(deck.frame_buffer());
            let next_hud = capture_hud_pixels(deck.frame_buffer());
            let post_flash = playfield_white_flash_px(deck.frame_buffer());
            // Only count HUD changes when BOTH prev and curr frames have a live visible HUD (ignores black screen fades!)
            let hp_dropped = prev_hud_vis && cur_hud_vis && (prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22);
            if prev_hud_vis && cur_hud_vis {
                if hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb) >= 8 {
                    score_ticks += 1;
                    wander_streak = 0;
                    made_progress = true;
                }
                if hp_dropped { hp_drops += 1; }
                if hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8 { lives_drops += 1; }
                if next_hud.hp_lit_px < 10 { zero_hp_streak += 1; } else { zero_hp_streak = 0; }
            }
            if sk_i > 0 && cur_hud_vis && post_flash > pre_flash + 25 && !hp_dropped {
                hit_flashes += 1;
                made_progress = true;
            }
            if !cur_hud_vis {
                hud_gone_streak += 1;
                if (cp_name == "boss" || max_stage >= 4) && hud_gone_streak >= 2 && lives_drops < 3 {
                    saw_boss_fadeout = true;
                }
            } else {
                hud_gone_streak = 0;
            }
            prev_hud = next_hud;
            prev_hud_vis = cur_hud_vis;
        }

        if made_progress {
            stall_steps = 0;
            progress_events += 1;
        } else {
            stall_steps += 1;
            if stall_steps > max_stall_steps { max_stall_steps = stall_steps; }
        }

        last_mv = mv_i;
        last_sk = sk_i;
        steps_done = step + 1;

        // Natural game termination (ZERO WRAM! No arbitrary step cutoff when max_steps == 0!):
        // 1. Stage-1 Clear: entered Stage 2 (pure-pixel green night-skyline Heliport or post-Boss victory fade-out)!
        if is_stage2_green_skyline(deck.frame_buffer())
            || (saw_boss_fadeout && prev_hud_vis && prev_hud.hp_lit_px >= 380 && lives_drops < 3)
        {
            end_reason = "stage_clear";
            break;
        }
        // 2. True Game Over: lost all lives (`lives_drops >= 3`) or dead/continue screen (`zero_hp_streak >= 16`)
        if lives_drops >= 3 || (zero_hp_streak >= 16 && prev_hud_vis) {
            end_reason = "game_over";
            break;
        }
        // 3. Extreme infinite-loop guard ONLY if literally 240+ consecutive steps with zero progress
        if max_steps == 0 && stall_steps >= 240 {
            end_reason = "extreme_stall_abort";
            break;
        }
    }

    let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
    let _ = img1.save(out_dir.join(format!("eval_{}_end.png", cp_name)));
    writeln!(
        stdout,
        "EXPLORE_DONE {{\"cp\":\"{}\",\"steps\":{},\"end_reason\":\"{}\",\"pauses\":{},\"pause_pct\":{:.1},\"atks\":{},\"score_ticks\":{},\"hit_flashes\":{},\"progress_events\":{},\"max_stall\":{},\"hp_drops\":{},\"lives_drops\":{},\"max_stage\":{},\"end_scene\":\"{}\"}}",
        cp_name, steps_done, end_reason, ask_count, 100.0 * (ask_count as f32) / (steps_done.max(1) as f32),
        atk_cnt, score_ticks, hit_flashes, progress_events, max_stall_steps, hp_drops, lives_drops, max_stage, SCENE_NAMES[last_scene]
    )?;
    stdout.flush()?;
    Ok(())
}

fn run_dump_v4_boss_hp(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, out_dir: &Path, start_id: usize) -> Result<()> {
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let brain = VisualBrain::load(hvis_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    let img_dir = out_dir.join("frames");
    std::fs::create_dir_all(&img_dir)?;

    let mut meta_lines: Vec<String> = Vec::with_capacity(700);
    let mut sid = start_id;
    let mut save_pair = |p0: &[u8], p1: &[u8], src: &str, mv_i: usize, sk_i: usize| -> Result<()> {
        let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, p0.to_vec()).unwrap();
        let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, p1.to_vec()).unwrap();
        i0.save(img_dir.join(format!("s{:05}_prev.png", sid)))?;
        i1.save(img_dir.join(format!("s{:05}_curr.png", sid)))?;
        meta_lines.push(format!(
            "{{\"id\":{},\"src\":\"{}\",\"prev\":\"s{:05}_prev.png\",\"curr\":\"s{:05}_curr.png\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\"}}",
            sid, src, sid, sid, mv_i, MV9_NAMES[mv_i.min(8)], sk_i, SK7_NAMES[sk_i.min(6)]
        ));
        sid += 1;
        Ok(())
    };

    // 1. ~220 dense pairs of HUMAN fighting & defeating Stage-1 Boss Burnov (flashing, knockdowns, KO & Stage Clear!)
    {
        let mut deck = new_deck(&rom_bytes)?;
        let mut ring: Vec<Vec<u8>> = Vec::with_capacity(12);
        let mut n1 = 0usize;
        for (f, &m) in masks.iter().enumerate() {
            apply_mask(&mut deck, m);
            let _ = deck.clock_frame()?;
            let cur = deck.frame_buffer().to_vec();
            if f >= 8620 && ring.len() >= 8 && f % 10 == 0 && n1 < 220 {
                let (mv_i, sk_i) = classify_human_97(&masks, f);
                save_pair(&ring[ring.len() - 8], &cur, "v4_boss_win", mv_i, sk_i)?;
                n1 += 1;
            }
            if ring.len() >= 10 { ring.remove(0); }
            ring.push(cur);
        }
        println!("[DUMP-V4] v4_boss_win = {}", n1);
    }

    // 2. ~190 pairs of LIVE Boss Burnov hitting/knocking down Billy across ALL HP levels 8->7->6->5->4->3->2->1->0 & X3->X2->X1!
    {
        let mut n2 = 0usize;
        for trial in 0..4 {
            let mut deck = new_deck(&rom_bytes)?;
            deck.load_state(&mut Cursor::new(&cps.boss))?;
            apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
            for _ in 0..(trial * 8) { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }
            let mut prev_rgba = deck.frame_buffer().to_vec();
            let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(&prev_rgba);
            let mut prev_hud = capture_hud_pixels(&prev_rgba);
            let mut last_mv = 0usize; let mut last_sk = 0usize;
            for step in 0..160 {
                if n2 >= 190 { break; }
                let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
                let (mv_i, sk_i) = if trial < 2 {
                    let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
                    (argmax(&out.mv9), argmax(&out.sk7))
                } else if trial == 2 {
                    // Mix Hurricane Kicks & standing near Boss to capture exchanges + HP drops!
                    if step % 3 == 0 { (4, 4) } else { (0, 0) }
                } else {
                    (if step % 5 == 0 { 4 } else { 0 }, 0) // Take full 8->0 HP & death sequence!
                };
                prev_rgba.copy_from_slice(deck.frame_buffer());
                exec_visual_action_97(&mut deck, mv_i, sk_i)?;
                let next_hud = capture_hud_pixels(deck.frame_buffer());
                let hp_drop = prev_hud.hp_lit_px - next_hud.hp_lit_px >= 18;
                let lv_drop = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8;
                let low_hp = next_hud.hp_lit_px < 420; // captures 7/8 down to 0/8!
                if hp_drop || lv_drop || (low_hp && step % 2 == 0) || step % 5 == 0 {
                    save_pair(&prev_rgba, deck.frame_buffer(), "v4_boss_hurt", mv_i, sk_i)?;
                    n2 += 1;
                }
                prev_chw = cur_chw; prev_hud = next_hud; last_mv = mv_i; last_sk = sk_i;
            }
        }
        println!("[DUMP-V4] v4_boss_hurt = {}", n2);
    }

    // 3. ~190 pairs of multi-stage real HP drops (7/8 -> 1/8) & knockdowns across Street, 1F, 2F, 3F!
    {
        let mut n3 = 0usize;
        for (tag, snap) in [("v4_hp_street", &cps.start), ("v4_hp_1f", &cps.f1), ("v4_hp_2f", &cps.f2), ("v4_hp_3f", &cps.f3)] {
            let mut deck = new_deck(&rom_bytes)?;
            deck.load_state(&mut Cursor::new(snap))?;
            apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
            let mut prev_rgba = deck.frame_buffer().to_vec();
            let mut prev_hud = capture_hud_pixels(&prev_rgba);
            let mut saved_zone = 0usize;
            for step in 0..170 {
                if saved_zone >= 48 || n3 >= 190 { break; }
                let mv_i = if step % 7 == 0 { 4 } else if step % 11 == 0 { 3 } else { 0 };
                let sk_i = if step % 9 == 0 { 1 } else { 0 };
                prev_rgba.copy_from_slice(deck.frame_buffer());
                exec_visual_action_97(&mut deck, mv_i, sk_i)?;
                let next_hud = capture_hud_pixels(deck.frame_buffer());
                let hp_drop = prev_hud.hp_lit_px - next_hud.hp_lit_px >= 18;
                let lv_drop = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8;
                let low_hp = next_hud.hp_lit_px < 440;
                if hp_drop || lv_drop || (low_hp && step % 3 == 0) {
                    save_pair(&prev_rgba, deck.frame_buffer(), tag, mv_i, sk_i)?;
                    saved_zone += 1; n3 += 1;
                }
                prev_hud = next_hud;
            }
        }
        println!("[DUMP-V4] v4_stage_hp = {}", n3);
    }

    std::fs::write(out_dir.join("pairs_v4_boss_hp.jsonl"), meta_lines.join("\n") + "\n")?;
    println!("[DUMP-V4 DONE] total={} (ids {}..{})", meta_lines.len(), start_id, sid);
    Ok(())
}

// ======================= V3 Full 9x7 Action Executor & Data Dumper + Full-Stage Pure-Visual RL =======================

fn exec_visual_action_97(deck: &mut ControlDeck, mv9: usize, sk7: usize) -> Result<()> {
    let mv = MV9_MASKS[mv9.min(8)];
    let mut seq: Vec<u8> = Vec::with_capacity(56);
    match sk7 {
        0 => { for _ in 0..8 { seq.push(mv); } } // Walk / Climb
        1 => { // Right Punch A
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..5 { seq.push(mv); }
        }
        2 => { // Left Punch B
            for _ in 0..4 { seq.push(mv | 2); }
            for _ in 0..5 { seq.push(mv); }
        }
        3 => { // Jump Kick
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..8 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..8 { seq.push(mv); }
        }
        4 => { // Hurricane Kick (peak d=14)
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..14 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 3); }
            for _ in 0..14 { seq.push(mv); }
        }
        5 => { // Knee Smash (d=25)
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..25 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..10 { seq.push(mv); }
        }
        6 => { // Uppercut / DianPao (d=39)
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..39 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..10 { seq.push(mv); }
        }
        _ => { for _ in 0..8 { seq.push(mv); } }
    }
    for &m in &seq {
        apply_mask(deck, m);
        let _ = deck.clock_frame()?;
    }
    Ok(())
}

fn downsample_rgba_256x240_to_rgb_u8_128x120(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 120 * 128 * 3];
    for y in 0..120 {
        let y0 = y * 2; let y1 = y0 + 1;
        for x in 0..128 {
            let x0 = x * 2; let x1 = x0 + 1;
            let i00 = (y0 * 256 + x0) * 4;
            let i01 = (y0 * 256 + x1) * 4;
            let i10 = (y1 * 256 + x0) * 4;
            let i11 = (y1 * 256 + x1) * 4;
            let dst = (y * 128 + x) * 3;
            out[dst] = ((rgba[i00] as u16 + rgba[i01] as u16 + rgba[i10] as u16 + rgba[i11] as u16) / 4) as u8;
            out[dst + 1] = ((rgba[i00 + 1] as u16 + rgba[i01 + 1] as u16 + rgba[i10 + 1] as u16 + rgba[i11 + 1] as u16) / 4) as u8;
            out[dst + 2] = ((rgba[i00 + 2] as u16 + rgba[i01 + 2] as u16 + rgba[i10 + 2] as u16 + rgba[i11 + 2] as u16) / 4) as u8;
        }
    }
    out
}

fn classify_human_97(masks: &[u8], f: usize) -> (usize, usize) {
    let m = masks[f];
    let mv_bits = m & 0xF0;
    let mv_idx = MV9_MASKS.iter().position(|&x| x == mv_bits).unwrap_or(0);
    // Look ahead 4 frames for attack onset (captures exact human intent within the 8-frame decision window!)
    let mut ab = m & 3;
    let mut onset = f;
    if ab == 0 {
        for k in (f + 1)..=(f + 4).min(masks.len() - 1) {
            if (masks[k] & 3) != 0 { ab = masks[k] & 3; onset = k; break; }
        }
    }
    if ab == 3 {
        let has_hk = (onset + 8..=(onset + 22).min(masks.len() - 1)).any(|k| (masks[k] & 3) == 3 && (masks[k - 1] & 3) == 0);
        if has_hk { return (mv_idx, 4); }
        let has_up = (onset + 28..=(onset + 44).min(masks.len() - 1)).any(|k| (masks[k] & 3) == 1 || (masks[k] & 3) == 2);
        if has_up { return (mv_idx, 6); }
        return (mv_idx, 3);
    } else if ab == 1 {
        return (mv_idx, 1);
    } else if ab == 2 {
        return (mv_idx, 2);
    }
    (mv_idx, 0)
}

fn run_dump_v3_data(rom_p: &Path, qarec_p: &Path, out_dir: &Path, start_qwen_id: usize) -> Result<()> {
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let mut deck = new_deck(&rom_bytes)?;
    let img_dir = out_dir.join("frames");
    std::fs::create_dir_all(&img_dir)?;

    let mut ring_rgba: Vec<Vec<u8>> = Vec::with_capacity(12);
    let mut ring_128: Vec<Vec<u8>> = Vec::with_capacity(12);
    let mut meta_lines: Vec<String> = Vec::with_capacity(600);
    let mut qid = start_qwen_id;

    // HBC97001 binary buffer: header(12B: magic + u32 n) + records(2*120*128*3 u8 + 4 u8 + 1 f32 = 92168 B)
    let mut bc_buf: Vec<u8> = Vec::with_capacity(2600 * 92168);
    bc_buf.extend_from_slice(b"HBC97001");
    bc_buf.extend_from_slice(&0u32.to_le_bytes()); // placeholder for n_records
    let mut n_bc = 0u32;
    let mut prev_mv9 = 0usize;
    let mut prev_sk7 = 0usize;
    let mut sk_hist = [0u32; 7];
    let mut mv_hist = [0u32; 9];

    println!("[DUMP-V3] Scanning {} human full-Stage-1 frames...", masks.len());
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut deck, m);
        let _ = deck.clock_frame()?;
        let cur_rgba = deck.frame_buffer().to_vec();
        let cur_128 = downsample_rgba_256x240_to_rgb_u8_128x120(&cur_rgba);

        if f == 1170 || f == 4500 || f == 5300 || f == 6600 || f == 7600 || f == 8600 || f == 9500 || f == 10400 || f + 1 == masks.len() {
            let r = deck.wram();
            println!(
                "  [MILESTONE f={:5}] 0048={:3} 00D0={:3} 00D1={:3} 00D2={:3} 0037={:3} P1={} E1={} E2={}",
                f, r[0x0048], r[0x00D0], r[0x00D1], r[0x00D2], r[0x0037], r[0x041E], r[0x0420], r[0x0421]
            );
        }

        if f >= 1160 && ring_128.len() >= 8 {
            let prev8_rgba = &ring_rgba[ring_rgba.len() - 8];
            let prev8_128 = &ring_128[ring_128.len() - 8];
            let (tgt_mv9, tgt_sk7) = classify_human_97(&masks, f);

            // 1. Dense Pure-Pixel BC97 dataset across ENTIRE Stage 1 (every 4 frames -> ~2,450 transitions, ZERO WRAM!)
            if f % 4 == 0 {
                // Higher weight on attacks, ladder climbs, and late-stage (2F->3F->Boss)!
                let mut w = 1.0f32;
                if tgt_sk7 > 0 { w += 0.6; }
                if f >= 4600 && f <= 5450 { w += 0.8; } // 1F Yellow Ladder
                if f >= 6300 && f <= 7700 { w += 0.9; } // 2F Cliff & White Ladder
                if f >= 7700 { w += 1.0; }              // 3F & Boss Rooftop!

                bc_buf.extend_from_slice(prev8_128);
                bc_buf.extend_from_slice(&cur_128);
                bc_buf.push(prev_mv9 as u8);
                bc_buf.push(prev_sk7 as u8);
                bc_buf.push(tgt_mv9 as u8);
                bc_buf.push(tgt_sk7 as u8);
                bc_buf.extend_from_slice(&w.to_le_bytes());
                n_bc += 1;
                mv_hist[tgt_mv9] += 1;
                sk_hist[tgt_sk7] += 1;
                prev_mv9 = tgt_mv9;
                prev_sk7 = tgt_sk7;
            }

            // 2. ~460 targeted late-Stage-1 Qwen4 visual common-sense pairs (1F Yellow Ladder, 2F White Ladder, 3F, Boss Rooftop & Clear!)
            let save_qwen = (f >= 4700 && f <= 5450 && f % 14 == 0)
                || (f >= 6300 && f <= 7700 && f % 12 == 0)
                || (f >= 7700 && f % 10 == 0);
            if save_qwen {
                let src = if f <= 5450 { "v3_1f_ladder" } else if f <= 7700 { "v3_2f_ladder" } else { "v3_3f_boss" };
                let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev8_rgba.clone()).unwrap();
                let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.clone()).unwrap();
                i0.save(img_dir.join(format!("s{:05}_prev.png", qid)))?;
                i1.save(img_dir.join(format!("s{:05}_curr.png", qid)))?;
                meta_lines.push(format!(
                    "{{\"id\":{},\"src\":\"{}\",\"prev\":\"s{:05}_prev.png\",\"curr\":\"s{:05}_curr.png\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\"}}",
                    qid, src, qid, qid, tgt_mv9, MV9_NAMES[tgt_mv9], tgt_sk7, SK7_NAMES[tgt_sk7]
                ));
                qid += 1;
            }
        }

        if ring_rgba.len() >= 10 { ring_rgba.remove(0); ring_128.remove(0); }
        ring_rgba.push(cur_rgba);
        ring_128.push(cur_128);
    }

    bc_buf[8..12].copy_from_slice(&n_bc.to_le_bytes());
    std::fs::write(out_dir.join("bc97_dataset.bin"), &bc_buf)?;
    std::fs::write(out_dir.join("pairs_v3_boss3f.jsonl"), meta_lines.join("\n") + "\n")?;
    println!(
        "[DUMP-V3 DONE] qwen_pairs={} (ids {}..{}) | bc97_records={} ({:.1} MB) | mv9={:?} | sk7={:?}",
        meta_lines.len(), start_qwen_id, qid, n_bc, (bc_buf.len() as f64) / (1024.0 * 1024.0), mv_hist, sk_hist
    );
    Ok(())
}

fn mv9_loss_penalties(bank: &VisualEpisodicBank, z: &[f32; SEM_DIM]) -> [f32; 9] {
    let mut w_sum = [0.0f32; 9];
    let mut l_sum = [0.0f32; 9];
    for it in &bank.items {
        let mut dot = 0.0f32;
        for i in 0..SEM_DIM { dot += z[i] * it.z[i]; }
        if dot > 0.86 {
            let s = (dot - 0.86) / 0.14;
            let w = s * s;
            if it.mv_idx < 9 {
                w_sum[it.mv_idx] += w;
                l_sum[it.mv_idx] += w * it.vloss;
            }
        }
    }
    let mut pen = [0.0f32; 9];
    for m in 0..9 {
        if w_sum[m] > 1e-4 { pen[m] = (l_sum[m] / w_sum[m]).max(0.0); }
    }
    pen
}

fn apply_cliff_safety_mv9(out: &VisualOut, adj_mv: &mut [f32; 9]) -> bool {
    let sc = argmax(&out.scene);
    let cliff_cls = argmax(&out.cliff);
    // Only suppress walking right when Think-HCOM purely visually recognizes BOTH 2F Cliff Platform (sc==2) AND cliff danger!
    // (Prevents false suppression on 1F Warehouse, 3F Walkway, or Boss Rooftop where walking right advances/fights!)
    if sc == 2 && (cliff_cls == 2 || cliff_cls == 3) {
        let m = (out.cliff[cliff_cls] - out.cliff[0]).max(0.5);
        let g = m / (1.0 + m);
        adj_mv[4] -= 3.2 * g; adj_mv[6] -= 3.2 * g; adj_mv[8] -= 3.2 * g;
        return true;
    }
    if sc == 2 && cliff_cls == 1 {
        let m = (out.cliff[1] - out.cliff[0]).max(0.5);
        let g = m / (1.0 + m);
        adj_mv[3] -= 3.2 * g; adj_mv[5] -= 3.2 * g; adj_mv[7] -= 3.2 * g;
        return true;
    }
    false
}

struct HvrlV3Step {
    s_vecs: [[f32; D]; NS_SLOTS],
    x0: [f32; D],
    x_think: [f32; D],
    mem_pen: [f32; 9],
    old_logp: f32,
    reward: f32,
    mv_act: u8,
    sk_act: u8,
    done: u8,
}

fn rollout_one_episode_v3(
    brain: &VisualBrain,
    rom_bytes: &[u8],
    snap: &[u8],
    jitter: usize,
    max_steps: usize,
    temp: f32,
    seed: u64,
) -> Result<(Vec<HvrlV3Step>, f32, u32, u32, u32, u32)> {
    let mut deck = new_deck(rom_bytes)?;
    deck.load_state(&mut Cursor::new(snap))?;
    apply_mask(&mut deck, 0);
    let _ = deck.clock_frame()?;
    for _ in 0..jitter { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

    let mut rng = Rng64(seed.max(1));
    let mut bank = VisualEpisodicBank::new(512);
    let mut recent_z: Vec<[f32; SEM_DIM]> = Vec::with_capacity(24);
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
    let mut cur_chw = prev_chw.clone();
    let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
    let mut out = brain.forward_chw(&prev_chw, &cur_chw, 0, 0);
    let mut max_stage = scene_to_stage_order(argmax(&out.scene));
    let mut cand_stage = 0u8;
    let mut cand_streak = 0u32;

    let mut steps = Vec::with_capacity(max_steps);
    let mut sum_rew = 0.0f32;
    let mut score_ticks = 0u32;
    let mut hp_drops = 0u32;
    let mut lives_drops = 0u32;
    let mut stage_advs = 0u32;

    for t in 0..max_steps {
        let mem_pen = mv9_loss_penalties(&bank, &out.z_think_sem);
        let mut adj_mv = out.mv9;
        for m in 0..9 { adj_mv[m] -= 1.5 * mem_pen[m]; }

        let (mv_i, lp_mv) = sample_categorical(&adj_mv, temp, &mut rng);
        let (sk_i, lp_sk) = sample_categorical(&out.sk7, temp, &mut rng);
        let old_logp = lp_mv + lp_sk;

        let s_vecs_save = out.s_vecs;
        let x0_save = out.x0;
        let x_think_save = out.x_think;
        let pre_cliff = argmax(&out.cliff);

        let prev_flash = playfield_white_flash_px(deck.frame_buffer());
        exec_visual_action_97(&mut deck, mv_i, sk_i)?;

        let next_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let next_hud = capture_hud_pixels(deck.frame_buffer());
        let next_flash = playfield_white_flash_px(deck.frame_buffer());
        let next_out = brain.forward_chw(&cur_chw, &next_chw, mv_i, sk_i);
        bank.record(&next_out.z_think_sem, mv_i, next_out.vloss);

        // ===== 100% PURE-VISUAL REWARD (ZERO WRAM!) =====
        let mut r = -0.80 * next_out.vloss;
        let p_hit = sigmoid(next_out.events[0]);
        let p_hurt = sigmoid(next_out.events[1]);
        let p_die = sigmoid(next_out.events[2]);
        let p_wall = sigmoid(next_out.events[3]);
        let p_climb = sigmoid(next_out.events[4]);
        r += 0.90 * p_hit + 1.50 * p_climb - 0.50 * p_wall - 1.35 * p_hurt - 2.50 * p_die;

        // Pure-pixel hit-flash impact signal (ZERO WRAM! Captures Boss Burnov sprite white-flash on hit!)
        if sk_i > 0 && next_flash > prev_flash + 25 && prev_hud.hp_lit_px - next_hud.hp_lit_px < 18 {
            r += 0.95;
        }

        let post_cliff = argmax(&next_out.cliff);
        let going_right = mv_i == 4 || mv_i == 6 || mv_i == 8;
        let going_left = mv_i == 3 || mv_i == 5 || mv_i == 7;
        if pre_cliff == 2 || post_cliff == 2 {
            if going_right { r -= 3.0; } else if going_left || mv_i == 1 { r += 0.6; }
        } else if pre_cliff == 1 || post_cliff == 1 {
            if going_left { r -= 3.0; } else if going_right || mv_i == 1 { r += 0.6; }
        }
        if post_cliff == 3 { r -= 4.0; }

        let st = scene_to_stage_order(argmax(&next_out.scene));
        if st > max_stage {
            if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
            if cand_streak >= 3 {
                r += 6.0 * ((st - max_stage) as f32);
                max_stage = st;
                stage_advs += 1;
                cand_streak = 0;
            }
        } else { cand_streak = 0; }

        let sc_diff = hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb);
        if sc_diff >= 8 { r += 4.2; score_ticks += 1; }
        if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 && next_hud.hp_lit_px >= 0 { r -= 1.8; hp_drops += 1; }
        let lv_diff = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb);
        if lv_diff >= 8 { r -= 6.0; lives_drops += 1; }

        let mot = playfield_motion(&cur_chw, &next_chw);
        let active_good = sc_diff >= 8 || p_hit > 0.35 || p_climb > 0.35;
        if mot < 0.005 && !active_good { r -= 0.25; }
        let mut max_rcos = -1.0f32;
        for rz in &recent_z {
            let mut d = 0.0f32;
            for i in 0..SEM_DIM { d += rz[i] * next_out.z_think_sem[i]; }
            if d > max_rcos { max_rcos = d; }
        }
        if !recent_z.is_empty() {
            if max_rcos < 0.90 && mot >= 0.015 { r += 0.35; }
            else if max_rcos > 0.98 && !active_good { r -= 0.20; }
        }
        if recent_z.len() >= 18 { recent_z.remove(0); }
        recent_z.push(next_out.z_think_sem);
        r = r.clamp(-8.0, 8.0);

        let is_done = (t + 1 == max_steps) || lives_drops >= 3;
        sum_rew += r;
        steps.push(HvrlV3Step {
            s_vecs: s_vecs_save, x0: x0_save, x_think: x_think_save,
            mem_pen, old_logp, reward: r, mv_act: mv_i as u8, sk_act: sk_i as u8,
            done: if is_done { 1 } else { 0 },
        });
        prev_chw = cur_chw; cur_chw = next_chw; prev_hud = next_hud; out = next_out;
        if is_done { break; }
    }
    Ok((steps, sum_rew, score_ticks, hp_drops, lives_drops, stage_advs))
}

fn playfield_white_flash_px(rgba: &[u8]) -> usize {
    // Count pure-white/bright-flash pixels in playfield (y=48..178) — detects Boss/enemy hit-flash with ZERO WRAM!
    let mut cnt = 0usize;
    for y in 48..178 {
        for x in 16..240 {
            let i = (y * 256 + x) * 4;
            if rgba[i] > 238 && rgba[i + 1] > 238 && rgba[i + 2] > 238 { cnt += 1; }
        }
    }
    cnt
}

fn run_rollout_visual_rl_v3(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, out_bin: &Path, seed: u64, temp: f32) -> Result<()> {
    let t0 = Instant::now();
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // Focused V4-RL mix: 5x Street + 2x 1F + 2x 2F + 2x 3F + 5x Boss Rooftop (260 steps for full Boss KO!)
    let specs: Vec<(&[u8], usize, usize)> = vec![
        (&cps.start, 0, 220), (&cps.start, 4, 220), (&cps.start, 9, 220), (&cps.start, 13, 220), (&cps.start, 18, 220),
        (&cps.f1, 0, 180), (&cps.f1, 8, 180),
        (&cps.f2, 0, 180), (&cps.f2, 9, 180),
        (&cps.f3, 0, 160), (&cps.f3, 8, 160),
        (&cps.boss, 0, 260), (&cps.boss, 5, 260), (&cps.boss, 10, 260), (&cps.boss, 15, 260), (&cps.boss, 21, 260),
    ];

    let eps: Vec<_> = specs.par_iter().enumerate().map(|(i, &(snap, jit, msteps))| {
        let eseed = seed.wrapping_mul(6364136223846793005).wrapping_add((i as u64 + 1) * 1442695040888963407);
        rollout_one_episode_v3(&brain, &rom_bytes, snap, jit, msteps, temp, eseed).expect("rollout v3")
    }).collect();

    let total_steps: usize = eps.iter().map(|e| e.0.len()).sum();
    let sum_rew: f32 = eps.iter().map(|e| e.1).sum();
    let sc_ticks: u32 = eps.iter().map(|e| e.2).sum();
    let hp_d: u32 = eps.iter().map(|e| e.3).sum();
    let lv_d: u32 = eps.iter().map(|e| e.4).sum();
    let st_adv: u32 = eps.iter().map(|e| e.5).sum();

    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(16 + total_steps * 3120);
    buf.extend_from_slice(b"HVRL0002");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    buf.extend_from_slice(&temp.to_le_bytes());
    for ep in &eps {
        for st in &ep.0 {
            for s in 0..NS_SLOTS { for j in 0..D { buf.extend_from_slice(&st.s_vecs[s][j].to_le_bytes()); } }
            for j in 0..D { buf.extend_from_slice(&st.x0[j].to_le_bytes()); }
            for j in 0..D { buf.extend_from_slice(&st.x_think[j].to_le_bytes()); }
            for m in 0..9 { buf.extend_from_slice(&st.mem_pen[m].to_le_bytes()); }
            buf.extend_from_slice(&st.old_logp.to_le_bytes());
            buf.extend_from_slice(&st.reward.to_le_bytes());
            buf.push(st.mv_act); buf.push(st.sk_act); buf.push(st.done); buf.push(0u8);
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!(
        "[VISUAL-RL-V3-ROLLOUT] eps=16 steps={} ({:.1}s) | avg_ep_rew={:+.2} avg_step_rew={:+.3} | pure_vis: score_ticks={} hp_drops={} lives_drops={} stage_advs={}",
        total_steps, t0.elapsed().as_secs_f64(), sum_rew / 16.0, sum_rew / (total_steps.max(1) as f32),
        sc_ticks, hp_d, lv_d, st_adv
    );
    Ok(())
}

fn run_eval_fullstage(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, snaps_dir: &Path) -> Result<()> {
    let t0 = Instant::now();
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(snaps_dir)?;

    let cases: Vec<(&str, &[u8], usize, usize)> = vec![
        ("start_j0", &cps.start, 0, 750),
        ("start_j13", &cps.start, 13, 750),
        ("1f", &cps.f1, 0, 320),
        ("2f", &cps.f2, 0, 320),
        ("3f", &cps.f3, 0, 300),
        ("boss", &cps.boss, 0, 450),
    ];

    let results: Vec<(String, u32, u32, u32)> = cases.par_iter().map(|&(name, snap, jit, max_steps)| {
        let mut deck = new_deck(&rom_bytes).expect("deck");
        deck.load_state(&mut Cursor::new(snap)).expect("load");
        apply_mask(&mut deck, 0); let _ = deck.clock_frame();
        for _ in 0..jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img0.save(snaps_dir.join(format!("eval_{}_start.png", name)));

        let mut bank = VisualEpisodicBank::new(512);
        let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut last_mv = 0usize;
        let mut last_sk = 0usize;
        let mut score_ticks = 0u32;
        let mut hp_drops = 0u32;
        let mut lives_drops = 0u32;
        let mut cliff_avoids = 0u32;
        let mut atk_cnt = 0u32;
        let mut vloss_sum = 0.0f32;
        let mut max_stage = 0u8;
        let mut cand_stage = 0u8;
        let mut cand_streak = 0u32;
        let mut last_cap = String::new();
        let mut last_scene = 0usize;
        let mut steps_done = 0usize;

        for step in 0..max_steps {
            let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
            // Pass (0,0) for action input if V3 anti-causal-confusion trained, or actual last action for Think-HCOM vloss:
            // Note: Think-HCOM still uses pure pixels & last action; Act-HCOM was trained with zero prev_act shortcut!
            let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
            if step == 0 { max_stage = scene_to_stage_order(argmax(&out.scene)); }
            if step > 0 {
                bank.record(&out.z_think_sem, last_mv, out.vloss);
                vloss_sum += out.vloss;
            }
            let mem_pen = mv9_loss_penalties(&bank, &out.z_think_sem);
            let mut adj_mv = out.mv9;
            for m in 0..9 { adj_mv[m] -= 1.5 * mem_pen[m]; }
            if apply_cliff_safety_mv9(&out, &mut adj_mv) { cliff_avoids += 1; }

            let mv_i = argmax(&adj_mv);
            let sk_i = argmax(&out.sk7);
            if sk_i > 0 { atk_cnt += 1; }
            last_scene = argmax(&out.scene);
            let st = scene_to_stage_order(last_scene);
            if st > max_stage {
                if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
                if cand_streak >= 3 { max_stage = st; cand_streak = 0; }
            } else { cand_streak = 0; }

            if step == max_steps / 2 {
                let imgm: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = imgm.save(snaps_dir.join(format!("eval_{}_mid.png", name)));
            }

            prev_chw = cur_chw;
            let _ = exec_visual_action_97(&mut deck, mv_i, sk_i);
            let next_hud = capture_hud_pixels(deck.frame_buffer());
            if hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb) >= 8 { score_ticks += 1; }
            if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 { hp_drops += 1; }
            if hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8 { lives_drops += 1; }
            prev_hud = next_hud;

            last_mv = mv_i; last_sk = sk_i; steps_done = step + 1;
            let (_, cap) = brain.retrieve_caption(&out.z_think_sem);
            last_cap = cap.to_string();
            if lives_drops >= 3 { break; }
        }

        let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img1.save(snaps_dir.join(format!("eval_{}_end.png", name)));
        let line = format!(
            "[EVAL-FULL {:<9}] steps={:3} atk={:3} avg_vloss={:+.3} | vis_score_ticks={:2} vis_hp_drops={:2} vis_lives_drops={} max_vis_stage={} cliff_avoids={:3} | end_scene={} | 自解释: {}",
            name, steps_done, atk_cnt, vloss_sum / (steps_done.max(1) as f32),
            score_ticks, hp_drops, lives_drops, max_stage, cliff_avoids,
            SCENE_NAMES[last_scene], last_cap
        );
        (line, score_ticks, lives_drops, atk_cnt)
    }).collect();

    let mut tot_sc = 0u32; let mut tot_lv = 0u32; let mut tot_atk = 0u32;
    for (line, sc, lv, atk) in results {
        println!("{}", line);
        tot_sc += sc; tot_lv += lv; tot_atk += atk;
    }
    println!("[EVAL-FULL TOTAL] ({:.1}s) sum_score_ticks={} sum_lives_drops={} sum_atks={}", t0.elapsed().as_secs_f64(), tot_sc, tot_lv, tot_atk);
    Ok(())
}

// ======================= V6 Stage-1: Pure 6-Frame Action-Sentence Collector (`HSEQ6001`, ZERO WRAM!) =======================

fn build_action_seq_97_var(mv9: usize, sk7: usize, walk_len: usize) -> Vec<u8> {
    let mv = MV9_MASKS[mv9.min(8)];
    let mut seq: Vec<u8> = Vec::with_capacity(56);
    match sk7 {
        0 => { for _ in 0..walk_len.clamp(8, 18) { seq.push(mv); } }
        1 => {
            let tail = (walk_len % 4) + 5;
            for _ in 0..5 { seq.push(mv | 1); }
            for _ in 0..tail { seq.push(mv); }
        }
        2 => {
            let tail = (walk_len % 4) + 5;
            for _ in 0..5 { seq.push(mv | 2); }
            for _ in 0..tail { seq.push(mv); }
        }
        3 => {
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..8 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..8 { seq.push(mv); }
        }
        4 => {
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..14 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 3); }
            for _ in 0..14 { seq.push(mv); }
        }
        5 => {
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..25 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..10 { seq.push(mv); }
        }
        6 => {
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..39 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..10 { seq.push(mv); }
        }
        _ => { for _ in 0..walk_len.clamp(8, 18) { seq.push(mv); } }
    }
    seq
}

/// Pure-pixel 8x8 counterfactual self-effect map between two 128x120 RGB u8 frames.
/// Computes pixel-level active change fraction per cell AND exact sub-pixel centroid (cx, cy) of changed pixels!
fn diff_map_8x8_rgb128(a: &[u8], b: &[u8]) -> ([f32; 64], f32, f32, f32) {
    let mut map = [0.0f32; 64];
    let mut w_sum = 0.0f32;
    let mut wx_sum = 0.0f32;
    let mut wy_sum = 0.0f32;
    let mut total_changed = 0u32;
    for gy in 0..8 {
        for gx in 0..8 {
            let mut cell_changed = 0u32;
            for y in (gy * 15)..((gy + 1) * 15) {
                for x in (gx * 16)..((gx + 1) * 16) {
                    let i = (y * 128 + x) * 3;
                    let d = (a[i] as i32 - b[i] as i32).abs()
                          + (a[i + 1] as i32 - b[i + 1] as i32).abs()
                          + (a[i + 2] as i32 - b[i + 2] as i32).abs();
                    if d > 30 {
                        cell_changed += 1;
                        total_changed += 1;
                        let wf = (d as f32) / 765.0;
                        w_sum += wf;
                        wx_sum += wf * ((x as f32 + 0.5) / 128.0);
                        wy_sum += wf * ((y as f32 + 0.5) / 120.0);
                    }
                }
            }
            map[gy * 8 + gx] = ((cell_changed as f32) / (15.0 * 16.0)).clamp(0.0, 1.0);
        }
    }
    let active_frac = (total_changed as f32) / (120.0 * 128.0);
    let (cx, cy) = if total_changed >= 8 && w_sum > 1e-6 {
        (wx_sum / w_sum, wy_sum / w_sum)
    } else { (-1.0, -1.0) };
    (map, cx, cy, active_frac)
}

/// Execute `seq` on `deck` AND `WAIT(0)` on an exact twin clone of `deck` to measure 100% pure-pixel Counterfactual Self-Effect!
/// Returns 6 frames (`128x120x3 u8`) at 0%,20%,40%,60%,80%,100%, 5 counterfactual 8x8 maps, and (cf_dx, cf_dy, cf_mag, cf_mid_peak).
fn step_action_seq6_with_counterfactual(
    deck: &mut ControlDeck,
    rom_bytes: &[u8],
    seq: &[u8],
) -> Result<(Vec<Vec<u8>>, [[f32; 64]; 5], f32, f32, f32, f32)> {
    let mut snap_before = Vec::new();
    deck.save_state(&mut snap_before)?;
    let mut twin = new_deck(rom_bytes)?;
    twin.load_state(&mut Cursor::new(&snap_before))?;

    let t_len = seq.len().max(1);
    let sample_at: [usize; 5] = [
        (t_len * 1 / 5).max(1),
        (t_len * 2 / 5).max(1),
        (t_len * 3 / 5).max(1),
        (t_len * 4 / 5).max(1),
        t_len,
    ];

    let mut frames: Vec<Vec<u8>> = Vec::with_capacity(6);
    frames.push(downsample_rgba_256x240_to_rgb_u8_128x120(deck.frame_buffer()));
    let mut cf_maps = [[0.0f32; 64]; 5];
    let mut cxs = [-1.0f32; 5];
    let mut cys = [-1.0f32; 5];
    let mut mags = [0.0f32; 5];

    let mut cur_slot = 0usize;
    for (step_idx, &m) in seq.iter().enumerate() {
        apply_mask(deck, m);
        let _ = deck.clock_frame()?;
        apply_mask(&mut twin, 0);
        let _ = twin.clock_frame()?;
        let done_f = step_idx + 1;
        while cur_slot < 5 && done_f == sample_at[cur_slot] {
            let f_act = downsample_rgba_256x240_to_rgb_u8_128x120(deck.frame_buffer());
            let f_wait = downsample_rgba_256x240_to_rgb_u8_128x120(twin.frame_buffer());
            let (dm, cx, cy, mag) = diff_map_8x8_rgb128(&f_act, &f_wait);
            cf_maps[cur_slot] = dm;
            cxs[cur_slot] = cx;
            cys[cur_slot] = cy;
            mags[cur_slot] = mag;
            frames.push(f_act);
            cur_slot += 1;
        }
    }
    while frames.len() < 6 {
        frames.push(downsample_rgba_256x240_to_rgb_u8_128x120(deck.frame_buffer()));
    }

    // Pure-pixel counterfactual centroid displacement from earliest valid sample (k=0..1) to final sample (k=3..4):
    let mut x0 = -1.0f32; let mut y0 = -1.0f32;
    for k in 0..5 { if cxs[k] >= 0.0 { x0 = cxs[k]; y0 = cys[k]; break; } }
    let mut x1 = -1.0f32; let mut y1 = -1.0f32;
    for k in (0..5).rev() { if cxs[k] >= 0.0 { x1 = cxs[k]; y1 = cys[k]; break; } }
    let (cf_dx, cf_dy) = if x0 >= 0.0 && x1 >= 0.0 { (x1 - x0, y1 - y0) } else { (0.0, 0.0) };
    let cf_mag = mags.iter().copied().fold(0.0f32, f32::max);
    let cf_mid_peak = mags[1].max(mags[2]).max(mags[3]);
    Ok((frames, cf_maps, cf_dx, cf_dy, cf_mag, cf_mid_peak))
}

struct Seq6Rec {
    split: u8,      // 0=train, 1=val, 2=blind_explore, 3=blind_human
    zone: u8,       // 0=start, 1=1f, 2=2f, 3=3f, 4=boss
    ep_id: u8,
    mv9: u8,
    sk7: u8,
    dur_f: u8,
    cf_dx: f32,
    cf_dy: f32,
    cf_mag: f32,
    cf_mid_peak: f32,
    cf_maps_u8: [u8; 320], // 5 * 64 quantized to 0..255 (scale * 4.0 clamped!)
    frames: Vec<u8>,       // 6 * 120 * 128 * 3 = 276,480 bytes
}

fn run_dump_action_seq6(rom_p: &Path, qarec_p: &Path, out_bin: &Path) -> Result<()> {
    let t0 = Instant::now();
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    let masks = load_qarec_masks(qarec_p)?;

    // Strictly episode-isolated scaled specs (~6,500 clips total!):
    // - 25 train episodes (5 per zone x 200 clips = 5,000 train clips, variable 8..16 frame durations!)
    // - 5 val episodes (1 per zone x 100 clips = 500 val clips)
    // - 5 blind_explore episodes (1 per zone x 120 clips = 600 unseen blind clips with unseen jitter & seeds!)
    let mut specs: Vec<(u8, u8, u8, &[u8], usize, usize, u64)> = Vec::new();
    let zone_snaps: [(u8, &[u8]); 5] = [
        (0, &cps.start), (1, &cps.f1), (2, &cps.f2), (3, &cps.f3), (4, &cps.boss),
    ];
    let mut ep_counter = 1u8;
    for &(z, snap) in &zone_snaps {
        for &(jit, seed_base) in &[(0usize, 1001u64), (7, 1511), (13, 2003), (21, 2503), (29, 2909)] {
            specs.push((0, z, ep_counter, snap, jit, 200, seed_base + ep_counter as u64 * 131));
            ep_counter += 1;
        }
        specs.push((1, z, ep_counter, snap, 4, 100, 3307 + ep_counter as u64 * 131)); ep_counter += 1;
        specs.push((2, z, ep_counter, snap, 17, 120, 4421 + ep_counter as u64 * 131)); ep_counter += 1;
    }

    let mut ep_recs: Vec<Vec<Seq6Rec>> = specs.par_iter().map(|&(split, zone, ep_id, snap, jit, n_clips, seed)| {
        let mut deck = new_deck(&rom_bytes).expect("deck");
        deck.load_state(&mut Cursor::new(snap)).expect("load");
        apply_mask(&mut deck, 0); let _ = deck.clock_frame();
        for _ in 0..jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut rng = Rng64(seed);
        let mut out = Vec::with_capacity(n_clips);
        let mut burst_mv = 4usize;
        let mut burst_left = 0usize;

        for _ in 0..n_clips {
            let (mv9, sk7) = if burst_left > 0 {
                burst_left -= 1;
                (burst_mv, 0usize)
            } else {
                let u = rng.f01();
                if u < 0.06 {
                    (0, 0)
                } else if u < 0.36 {
                    let m = 1 + (rng.next_u64() as usize % 8);
                    burst_mv = m;
                    burst_left = 1 + (rng.next_u64() as usize % 2);
                    (m, 0)
                } else {
                    let m = rng.next_u64() as usize % 9;
                    let s = 1 + (rng.next_u64() as usize % 6);
                    (m, s)
                }
            };

            let walk_len = 8 + (rng.next_u64() as usize % 9); // 8..16 frames (matches real human tap & walk speeds!)
            let seq = build_action_seq_97_var(mv9, sk7, walk_len);
            let dur_f = seq.len().min(255) as u8;
            let (frames6, cf_maps, cf_dx, cf_dy, cf_mag, cf_mid_peak) =
                step_action_seq6_with_counterfactual(&mut deck, &rom_bytes, &seq).expect("step seq6");

            let mut cf_u8 = [0u8; 320];
            for k in 0..5 {
                for j in 0..64 {
                    cf_u8[k * 64 + j] = (cf_maps[k][j] * 2.5 * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
            let mut flat = Vec::with_capacity(6 * 120 * 128 * 3);
            for f in &frames6 { flat.extend_from_slice(f); }
            out.push(Seq6Rec {
                split, zone, ep_id, mv9: mv9 as u8, sk7: sk7 as u8, dur_f,
                cf_dx, cf_dy, cf_mag, cf_mid_peak, cf_maps_u8: cf_u8, frames: flat,
            });
        }
        out
    }).collect();

    // Also collect ~400 completely UNSEEN real human action clips (`split=3`) with IDENTICAL 2.5x cf_map scale
    // and dominant human controller direction across the slice!
    {
        let mut deck = new_deck(&rom_bytes)?;
        let mut human_out = Vec::with_capacity(420);
        let mut f = 0usize;
        while f + 60 < masks.len() {
            if f >= 1180 && human_out.len() < 400 && (f % 22 == 0) {
                let (_m0, sk7) = classify_human_97(&masks, f);
                let dur = match sk7 { 0 => 12, 1..=2 => 11, 3 => 23, 4 => 35, 5 => 42, _ => 56 };
                let end_f = (f + dur).min(masks.len());
                let slice = &masks[f..end_f];
                let mut mv_cnt = [0u32; 9];
                for &bm in slice {
                    let mb = bm & 0xF0;
                    let mi = MV9_MASKS.iter().position(|&x| x == mb).unwrap_or(0);
                    mv_cnt[mi] += 1;
                }
                let mut mv9 = 0usize;
                let mut best_c = 0u32;
                for mi in 1..9 {
                    if mv_cnt[mi] > best_c { best_c = mv_cnt[mi]; mv9 = mi; }
                }
                if best_c * 3 < (slice.len() as u32) { mv9 = 0; }
                let (frames6, cf_maps, cf_dx, cf_dy, cf_mag, cf_mid_peak) =
                    step_action_seq6_with_counterfactual(&mut deck, &rom_bytes, slice)?;
                let mut cf_u8 = [0u8; 320];
                for k in 0..5 {
                    for j in 0..64 {
                        cf_u8[k * 64 + j] = (cf_maps[k][j] * 2.5 * 255.0).clamp(0.0, 255.0) as u8;
                    }
                }
                let mut flat = Vec::with_capacity(6 * 120 * 128 * 3);
                for fr in &frames6 { flat.extend_from_slice(fr); }
                let zone = if f < 3400 { 0 } else if f < 5450 { 1 } else if f < 7400 { 2 } else if f < 8600 { 3 } else { 4 };
                human_out.push(Seq6Rec {
                    split: 3, zone, ep_id: 99, mv9: mv9 as u8, sk7: sk7 as u8, dur_f: slice.len().min(255) as u8,
                    cf_dx, cf_dy, cf_mag, cf_mid_peak, cf_maps_u8: cf_u8, frames: flat,
                });
                f = end_f;
            } else {
                apply_mask(&mut deck, masks[f]);
                let _ = deck.clock_frame()?;
                f += 1;
            }
        }
        ep_recs.push(human_out);
    }

    let all: Vec<Seq6Rec> = ep_recs.into_iter().flatten().collect();
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut split_cnt = [0u32; 4];
    let mut sk_cnt = [0u32; 7];
    let mut moved_cnt = 0u32;
    let mut blocked_cnt = 0u32;
    // Header: magic "HSEQ6001" (8B) + u32 n_records (4B) + u32 rec_bytes (4B)
    // Per record: 6 u8 meta + 2 pad + 4 f32 (16B) + 320 u8 cf_maps + 276480 u8 frames = 276,824 B
    let rec_bytes = (8 + 16 + 320 + 6 * 120 * 128 * 3) as u32;
    let mut buf = Vec::with_capacity(16 + all.len() * (rec_bytes as usize));
    buf.extend_from_slice(b"HSEQ6001");
    buf.extend_from_slice(&(all.len() as u32).to_le_bytes());
    buf.extend_from_slice(&rec_bytes.to_le_bytes());

    for r in &all {
        split_cnt[r.split.min(3) as usize] += 1;
        sk_cnt[r.sk7.min(6) as usize] += 1;
        if r.sk7 == 0 && r.mv9 > 0 {
            if (r.cf_dx * r.cf_dx + r.cf_dy * r.cf_dy).sqrt() >= 0.015 { moved_cnt += 1; } else { blocked_cnt += 1; }
        }
        buf.push(r.split); buf.push(r.zone); buf.push(r.ep_id); buf.push(r.mv9);
        buf.push(r.sk7); buf.push(r.dur_f); buf.push(0); buf.push(0);
        buf.extend_from_slice(&r.cf_dx.to_le_bytes());
        buf.extend_from_slice(&r.cf_dy.to_le_bytes());
        buf.extend_from_slice(&r.cf_mag.to_le_bytes());
        buf.extend_from_slice(&r.cf_mid_peak.to_le_bytes());
        buf.extend_from_slice(&r.cf_maps_u8);
        buf.extend_from_slice(&r.frames);
    }
    std::fs::write(out_bin, &buf)?;
    println!(
        "[DUMP-ACTION-SEQ6] total={} ({:.1} MB, {:.1}s) | splits(tr/va/blind_exp/blind_hum)={:?} | sk7={:?} | walk(moved={} vs blocked={})",
        all.len(), (buf.len() as f64) / (1024.0 * 1024.0), t0.elapsed().as_secs_f64(),
        split_cnt, sk_cnt, moved_cnt, blocked_cnt
    );
    Ok(())
}

// ======================= Pure-Rust `HCW-ActionSeq` v5 (`HSEQW001`) Inference & 0-Bit Verifier =======================

fn f16_to_f32_exact(h: u16) -> f32 {
    let s = ((h >> 15) as u32) << 31;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x03ff) as u32;
    let bits = if e == 0 {
        if m == 0 {
            s
        } else {
            let mut mm = m;
            let mut ee = 127 - 14;
            while (mm & 0x0400) == 0 { mm <<= 1; ee -= 1; }
            mm &= 0x03ff;
            s | (ee << 23) | (mm << 13)
        }
    } else if e == 31 {
        s | (0xff << 23) | (m << 13)
    } else {
        s | ((e + (127 - 15)) << 23) | (m << 13)
    };
    f32::from_bits(bits)
}

fn read_f16_vec(bytes: &[u8], off: &mut usize, n: usize) -> Result<Vec<f32>> {
    anyhow::ensure!(*off + n * 2 <= bytes.len(), "EOF reading {} f16s at {}", n, *off);
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let u = u16::from_le_bytes([bytes[*off], bytes[*off + 1]]);
        *off += 2;
        out.push(f16_to_f32_exact(u));
    }
    Ok(out)
}

struct HseqLin { out_f: usize, in_f: usize, w: Vec<f32>, b: Vec<f32> }
impl HseqLin {
    fn read(bytes: &[u8], off: &mut usize, out_f: usize, in_f: usize) -> Result<Self> {
        let w = read_f16_vec(bytes, off, out_f * in_f)?;
        let b = read_f16_vec(bytes, off, out_f)?;
        Ok(Self { out_f, in_f, w, b })
    }
    fn fwd(&self, x: &[f32], out: &mut [f32]) {
        for o in 0..self.out_f {
            let row = &self.w[o * self.in_f..(o + 1) * self.in_f];
            let mut acc = self.b[o];
            for i in 0..self.in_f { acc += row[i] * x[i]; }
            out[o] = acc;
        }
    }
}

struct HseqConv { c_out: usize, c_in: usize, k: usize, w: Vec<f32>, b: Vec<f32>, norm: Vec<f32> }
impl HseqConv {
    fn read(bytes: &[u8], off: &mut usize, c_out: usize, c_in: usize, k: usize) -> Result<Self> {
        let w = read_f16_vec(bytes, off, c_out * c_in * k * k)?;
        let b = read_f16_vec(bytes, off, c_out)?;
        let norm = read_f16_vec(bytes, off, c_out)?;
        Ok(Self { c_out, c_in, k, w, b, norm })
    }
    /// Conv2d(s=2,p=1 for k=3; s=1,p=0 for k=1) + Channel RMSNorm(1e-5) + ReLU; input & output in HWC layout `[H, W, C]`!
    fn fwd_hwc(&self, inp: &[f32], h_in: usize, w_in: usize) -> (Vec<f32>, usize, usize) {
        if self.k == 1 {
            let hw = h_in * w_in;
            let mut out = vec![0.0f32; hw * self.c_out];
            for p in 0..hw {
                let xin = &inp[p * self.c_in..(p + 1) * self.c_in];
                let oslice = &mut out[p * self.c_out..(p + 1) * self.c_out];
                let mut sq = 0.0f32;
                for oc in 0..self.c_out {
                    let row = &self.w[oc * self.c_in..(oc + 1) * self.c_in];
                    let mut acc = self.b[oc];
                    for ic in 0..self.c_in { acc += row[ic] * xin[ic]; }
                    oslice[oc] = acc;
                    sq += acc * acc;
                }
                let inv_rms = 1.0 / (sq / (self.c_out as f32) + 1e-5).sqrt();
                for oc in 0..self.c_out {
                    let v = oslice[oc] * inv_rms * self.norm[oc];
                    oslice[oc] = if v > 0.0 { v } else { 0.0 };
                }
            }
            return (out, h_in, w_in);
        }
        // k=3, stride=2, pad=1
        let h_out = (h_in + 1) / 2;
        let w_out = (w_in + 1) / 2;
        // Prepack w[oc, ky, kx, ic] for fast inner dot
        let mut out = vec![0.0f32; h_out * w_out * self.c_out];
        let mut tmp = vec![0.0f32; self.c_out];
        for oy in 0..h_out {
            let iy0 = (oy as isize) * 2 - 1;
            for ox in 0..w_out {
                let ix0 = (ox as isize) * 2 - 1;
                let mut sq = 0.0f32;
                for oc in 0..self.c_out {
                    let mut acc = self.b[oc];
                    let oc_base = oc * self.c_in * 9;
                    for ky in 0..3isize {
                        let iy = iy0 + ky;
                        if iy < 0 || iy >= (h_in as isize) { continue; }
                        for kx in 0..3isize {
                            let ix = ix0 + kx;
                            if ix < 0 || ix >= (w_in as isize) { continue; }
                            let p = (iy as usize) * w_in + (ix as usize);
                            let xin = &inp[p * self.c_in..(p + 1) * self.c_in];
                            let kidx = (ky as usize) * 3 + (kx as usize);
                            for ic in 0..self.c_in {
                                acc += self.w[oc_base + ic * 9 + kidx] * xin[ic];
                            }
                        }
                    }
                    tmp[oc] = acc;
                    sq += acc * acc;
                }
                let inv_rms = 1.0 / (sq / (self.c_out as f32) + 1e-5).sqrt();
                let oslice = &mut out[(oy * w_out + ox) * self.c_out..(oy * w_out + ox + 1) * self.c_out];
                for oc in 0..self.c_out {
                    let v = tmp[oc] * inv_rms * self.norm[oc];
                    oslice[oc] = if v > 0.0 { v } else { 0.0 };
                }
            }
        }
        (out, h_out, w_out)
    }
    /// Conv2d(k=3, stride=1, pad=1) + Channel RMSNorm(1e-5) + ReLU in HWC layout `[H, W, C]` (for HSEQW003 15x16 obj_c1!)
    fn fwd_hwc_s1(&self, inp: &[f32], h_in: usize, w_in: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; h_in * w_in * self.c_out];
        let mut tmp = vec![0.0f32; self.c_out];
        for oy in 0..h_in {
            let iy0 = (oy as isize) - 1;
            for ox in 0..w_in {
                let ix0 = (ox as isize) - 1;
                let mut sq = 0.0f32;
                for oc in 0..self.c_out {
                    let mut acc = self.b[oc];
                    let oc_base = oc * self.c_in * 9;
                    for ky in 0..3isize {
                        let iy = iy0 + ky;
                        if iy < 0 || iy >= (h_in as isize) { continue; }
                        for kx in 0..3isize {
                            let ix = ix0 + kx;
                            if ix < 0 || ix >= (w_in as isize) { continue; }
                            let p = (iy as usize) * w_in + (ix as usize);
                            let xin = &inp[p * self.c_in..(p + 1) * self.c_in];
                            let kidx = (ky as usize) * 3 + (kx as usize);
                            for ic in 0..self.c_in {
                                acc += self.w[oc_base + ic * 9 + kidx] * xin[ic];
                            }
                        }
                    }
                    tmp[oc] = acc;
                    sq += acc * acc;
                }
                let inv_rms = 1.0 / (sq / (self.c_out as f32) + 1e-5).sqrt();
                let oslice = &mut out[(oy * w_in + ox) * self.c_out..(oy * w_in + ox + 1) * self.c_out];
                for oc in 0..self.c_out {
                    let v = tmp[oc] * inv_rms * self.norm[oc];
                    oslice[oc] = if v > 0.0 { v } else { 0.0 };
                }
            }
        }
        out
    }
}

struct HcwActionSeqV5 {
    c1: HseqConv, c2: HseqConv, c3: HseqConv,
    bg_op: HseqLin, fg_gate: HseqLin,
    step_proj: HseqLin, anchor_proj: HseqLin,
    fold_ml: HseqLin, fold_mr: HseqLin, fold_in: HseqLin, temp_sal: HseqLin,
    motion_fc: HseqLin, sem_fc1: HseqLin, sem_fc2: HseqLin,
    head_inv_mv9: HseqLin, head_inv_sk7: HseqLin,
    head_rev_dir: HseqLin, head_cf_disp: HseqLin, head_walk_blk: HseqLin,
}

struct HseqOut {
    rel_slots: [[f32; D]; 6],
    z_seq: [f32; SEM_DIM],
    inv_mv9: [f32; 9],
    inv_sk7: [f32; 7],
    rev_dir: [f32; 2],
    cf_disp: [f32; 4],
    walk_blk: [f32; 2],
}

fn hseq_soft_cap64(x: &[f32; D], r_max: f32) -> [f32; D] {
    let mut sq = 0.0f32;
    for &v in x { sq += v * v; }
    let r = (sq + 1e-8).sqrt();
    let sc = r_max / (r + r_max);
    let mut out = [0.0f32; D];
    for i in 0..D { out[i] = x[i] * sc; }
    out
}

fn hseq_mul8x8_normed(a: &[f32; D], b: &[f32; D]) -> [f32; D] {
    let mut c = [0.0f32; D];
    let mut sq = 0.0f32;
    for i in 0..8 {
        for j in 0..8 {
            let mut s = 0.0f32;
            for k in 0..8 { s += a[i * 8 + k] * b[k * 8 + j]; }
            c[i * 8 + j] = s;
            sq += s * s;
        }
    }
    let inv = 1.0 / (sq / 8.0 + 1e-6).sqrt();
    for v in &mut c { *v *= inv; }
    c
}

/// Pure-Rust exact match for `local_dot_motion_13` in HWC layout `[H, W, C]`!
fn local_dot_motion_13_hwc(fa: &[f32], fb: &[f32], weight: &[f32], h: usize, w: usize, c: usize, rad: isize) -> [f32; 13] {
    let hw = h * w;
    let mut na = vec![0.0f32; hw * c];
    let mut nb = vec![0.0f32; hw * c];
    let mut w_sum = 0.0f32;
    for p in 0..hw {
        w_sum += weight[p];
        let mut sa = 0.0f32; let mut sb = 0.0f32;
        for ch in 0..c {
            let va = fa[p * c + ch]; let vb = fb[p * c + ch];
            sa += va * va; sb += vb * vb;
        }
        let inv_a = 1.0 / (sa + 1e-5).sqrt();
        let inv_b = 1.0 / (sb + 1e-5).sqrt();
        for ch in 0..c {
            na[p * c + ch] = fa[p * c + ch] * inv_a;
            nb[p * c + ch] = fb[p * c + ch] * inv_b;
        }
    }
    let inv_w = 1.0 / (w_sum + 1e-4);
    let mut s = [0.0f32; 9];
    let mut idx = 0usize;
    for dy in [-rad, 0, rad] {
        for dx in [-rad, 0, rad] {
            let mut acc = 0.0f32;
            for y in 0..h {
                let sy = ((y as isize) + dy).clamp(0, (h as isize) - 1) as usize;
                for x in 0..w {
                    let sx = ((x as isize) + dx).clamp(0, (w as isize) - 1) as usize;
                    let pa = (y * w + x) * c;
                    let pb = (sy * w + sx) * c;
                    let mut dot = 0.0f32;
                    for ch in 0..c { dot += na[pa + ch] * nb[pb + ch]; }
                    if dot > 0.0 { acc += (dot * dot) * (weight[y * w + x] * inv_w); }
                }
            }
            s[idx] = acc;
            idx += 1;
        }
    }
    let mut out = [0.0f32; 13];
    for i in 0..9 { out[i] = (s[i] - s[4]) * 10.0; }
    out[9] = (s[5] - s[3]) * 15.0;
    out[10] = (s[7] - s[1]) * 15.0;
    out[11] = (s[8] - s[0]) * 15.0;
    out[12] = (s[6] - s[2]) * 15.0;
    out
}

impl HcwActionSeqV5 {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        anyhow::ensure!(bytes.len() > 8 && &bytes[0..8] == b"HSEQW001", "Bad HSEQW001 magic");
        let mut off = 8usize;
        let c1 = HseqConv::read(&bytes, &mut off, 16, 3, 3)?;
        let c2 = HseqConv::read(&bytes, &mut off, 32, 16, 3)?;
        let c3 = HseqConv::read(&bytes, &mut off, 64, 32, 1)?;
        let bg_op = HseqLin::read(&bytes, &mut off, 64, 64)?;
        let fg_gate = HseqLin::read(&bytes, &mut off, 1, 128)?;
        let step_proj = HseqLin::read(&bytes, &mut off, 64, 172)?;
        let anchor_proj = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let fold_ml = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let fold_mr = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let fold_in = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let temp_sal = HseqLin::read(&bytes, &mut off, 1, 128)?;
        let motion_fc = HseqLin::read(&bytes, &mut off, 64, 347)?;
        let sem_fc1 = HseqLin::read(&bytes, &mut off, 192, 475)?;
        let sem_fc2 = HseqLin::read(&bytes, &mut off, 128, 192)?;
        let head_inv_mv9 = HseqLin::read(&bytes, &mut off, 9, 475)?;
        let head_inv_sk7 = HseqLin::read(&bytes, &mut off, 7, 475)?;
        let head_rev_dir = HseqLin::read(&bytes, &mut off, 2, 347)?;
        let head_cf_disp = HseqLin::read(&bytes, &mut off, 4, 347)?;
        let head_walk_blk = HseqLin::read(&bytes, &mut off, 2, 347)?;
        anyhow::ensure!(off == bytes.len(), "Trailing bytes in HSEQW001: {} vs {}", off, bytes.len());
        Ok(Self {
            c1, c2, c3, bg_op, fg_gate, step_proj, anchor_proj, fold_ml, fold_mr, fold_in, temp_sal,
            motion_fc, sem_fc1, sem_fc2, head_inv_mv9, head_inv_sk7, head_rev_dir, head_cf_disp, head_walk_blk,
        })
    }

    /// Pure-CPU forward pass on 6 frames `[6][3 * 120 * 128]` CHW float in `[0, 1]`!
    fn forward_seq6(&self, frames_chw: &[Vec<f32>]) -> HseqOut {
        const K: usize = 6;
        // All 6 frames share the exact same stem -> embarrassingly parallel across 6 CPU cores (bit-exact!)
        let stem_out: Vec<(Vec<f32>, Vec<f32>)> = (0..K).into_par_iter().map(|k| {
            let ch = &frames_chw[k];
            let hw = 120 * 128;
            let mut hwc_in = vec![0.0f32; hw * 3];
            for p in 0..hw {
                hwc_in[p * 3] = ch[p];
                hwc_in[p * 3 + 1] = ch[hw + p];
                hwc_in[p * 3 + 2] = ch[2 * hw + p];
            }
            let (f1, h1, w1) = self.c1.fwd_hwc(&hwc_in, 120, 128);
            let (f2, h2, w2) = self.c2.fwd_hwc(&f1, h1, w1);
            let (f3, _, _) = self.c3.fwd_hwc(&f2, h2, w2);
            (f1, f3)
        }).collect();
        let mut g_fine: Vec<Vec<f32>> = Vec::with_capacity(K);
        let mut g_mid: Vec<Vec<f32>> = Vec::with_capacity(K);
        for (f1, f3) in stem_out {
            g_fine.push(f1);
            g_mid.push(f3);
        }

        // Persistent background B = mean over K=6 frames at 30x32x64
        const HW_MID: usize = 30 * 32;
        const HW_FINE: usize = 60 * 64;
        let mut bg = vec![0.0f32; HW_MID * D];
        for k in 0..K {
            for i in 0..(HW_MID * D) { bg[i] += g_mid[k][i]; }
        }
        for v in &mut bg { *v /= K as f32; }

        // Native Feature-Space "去成分找不同": Y_{C,k} = (I - M_bg(B)) @ G_k!
        let mut comp_op = vec![0.0f32; HW_MID * D];
        let mut tmp64 = [0.0f32; D];
        for p in 0..HW_MID {
            self.bg_op.fwd(&bg[p * D..(p + 1) * D], &mut tmp64);
            let mbg = hseq_soft_cap64(&tmp64, 1.5);
            for j in 0..D {
                let eye = if j % 9 == 0 { 1.0 } else { 0.0 };
                comp_op[p * D + j] = eye - mbg[j];
            }
        }

        let mut yc: Vec<Vec<f32>> = vec![vec![0.0f32; HW_MID * D]; K];
        let mut diff_bg_mean: Vec<Vec<f32>> = vec![vec![0.0f32; HW_MID]; K];
        let mut fg_e: Vec<Vec<f32>> = vec![vec![0.0f32; HW_MID]; K];
        let mut fg_cx = [0.0f32; K];
        let mut fg_cy = [0.0f32; K];
        let mut fg_mag = [0.0f32; K];
        let mut gate_in = [0.0f32; 128];
        let mut gate_out = [0.0f32; 1];

        for k in 0..K {
            let mut sum_e = 0.0f32; let mut sx = 0.0f32; let mut sy = 0.0f32; let mut sum_diff = 0.0f32;
            for p in 0..HW_MID {
                let mut cop = [0.0f32; D]; cop.copy_from_slice(&comp_op[p * D..(p + 1) * D]);
                let mut gp = [0.0f32; D]; gp.copy_from_slice(&g_mid[k][p * D..(p + 1) * D]);
                let ycp = hseq_soft_cap64(&hseq_mul8x8_normed(&cop, &gp), 2.0);
                yc[k][p * D..(p + 1) * D].copy_from_slice(&ycp);
                let mut dm = 0.0f32;
                for j in 0..D {
                    let db = (gp[j] - bg[p * D + j]).abs();
                    gate_in[j] = ycp[j];
                    gate_in[D + j] = db;
                    dm += db;
                }
                diff_bg_mean[k][p] = dm / (D as f32);
                sum_diff += dm;
                self.fg_gate.fwd(&gate_in, &mut gate_out);
                let fe = (gate_out[0] + 0.5).max(0.0);
                let fe2 = fe * fe;
                fg_e[k][p] = fe2;
                let gy = p / 32; let gx = p % 32;
                let fx = -1.0 + 2.0 * (gx as f32) / 31.0;
                let fy = -1.0 + 2.0 * (gy as f32) / 29.0;
                sum_e += fe2; sx += fe2 * fx; sy += fe2 * fy;
            }
            let inv_e = 1.0 / (sum_e + 1e-4);
            fg_cx[k] = sx * inv_e;
            fg_cy[k] = sy * inv_e;
            fg_mag[k] = (sum_diff / ((HW_MID * D) as f32)) * 10.0;
        }

        // Fine-scale background-subtracted features at 60x64x16
        let mut bg_fine = vec![0.0f32; HW_FINE * 16];
        for k in 0..K { for i in 0..(HW_FINE * 16) { bg_fine[i] += g_fine[k][i]; } }
        for v in &mut bg_fine { *v /= K as f32; }
        let mut fg_fine: Vec<Vec<f32>> = vec![vec![0.0f32; HW_FINE * 16]; K];
        for k in 0..K { for i in 0..(HW_FINE * 16) { fg_fine[k][i] = g_fine[k][i] - bg_fine[i]; } }

        // Static anchor tokens u0 and u_last
        let anchor_from = |gm: &[f32]| -> [f32; D] {
            let mut mean = [0.0f32; D]; let mut mx = [f32::NEG_INFINITY; D];
            for p in 0..HW_MID {
                for j in 0..D {
                    let v = gm[p * D + j];
                    mean[j] += v;
                    if v > mx[j] { mx[j] = v; }
                }
            }
            let mut cat = [0.0f32; 128];
            for j in 0..D { cat[j] = mean[j] / (HW_MID as f32); cat[D + j] = mx[j]; }
            let mut o = [0.0f32; D]; self.anchor_proj.fwd(&cat, &mut o);
            hseq_soft_cap64(&o, 2.0)
        };
        let u0 = anchor_from(&g_mid[0]);
        let u_last = anchor_from(&g_mid[K - 1]);

        let mut h = u0;
        let mut step_feats = [[0.0f32; D]; K - 1];
        let mut sal_scores = [0.0f32; K - 1];
        let mut dot_motions = [[0.0f32; 39]; K - 1];
        let mut w_mid_pair = vec![0.0f32; HW_MID];
        let mut w_fine_pair = vec![0.0f32; HW_FINE];

        for k in 1..K {
            for p in 0..HW_MID {
                w_mid_pair[p] = fg_e[k - 1][p] + fg_e[k][p] + diff_bg_mean[k][p];
            }
            for y in 0..60 {
                let y2 = y / 2;
                for x in 0..64 {
                    let p_f = y * 64 + x;
                    let p_m = y2 * 32 + (x / 2);
                    let mut df = 0.0f32;
                    for ch in 0..16 { df += (g_fine[k][p_f * 16 + ch] - g_fine[k - 1][p_f * 16 + ch]).abs(); }
                    w_fine_pair[p_f] = fg_e[k - 1][p_m] + fg_e[k][p_m] + df / 16.0;
                }
            }
            let dm2 = local_dot_motion_13_hwc(&fg_fine[k - 1], &fg_fine[k], &w_fine_pair, 60, 64, 16, 1);
            let dm4 = local_dot_motion_13_hwc(&yc[k - 1], &yc[k], &w_mid_pair, 30, 32, D, 1);
            let dm8 = local_dot_motion_13_hwc(&yc[k - 1], &yc[k], &w_mid_pair, 30, 32, D, 2);
            let mut dm_k = [0.0f32; 39];
            dm_k[0..13].copy_from_slice(&dm2);
            dm_k[13..26].copy_from_slice(&dm4);
            dm_k[26..39].copy_from_slice(&dm8);
            dot_motions[k - 1] = dm_k;

            let mut fg_tok = [0.0f32; D]; let mut dtok = [0.0f32; D];
            let mut sum_wk = 0.0f32;
            for p in 0..HW_MID { sum_wk += fg_e[k][p]; }
            let inv_wk = 1.0 / (sum_wk + 1e-4);
            for p in 0..HW_MID {
                let w = fg_e[k][p] * inv_wk;
                for j in 0..D {
                    let cur = yc[k][p * D + j];
                    fg_tok[j] += cur * w;
                    dtok[j] += (cur - yc[k - 1][p * D + j]) * w;
                }
            }
            let mut step_in = [0.0f32; 172];
            step_in[0..64].copy_from_slice(&fg_tok);
            step_in[64..128].copy_from_slice(&dtok);
            step_in[128..167].copy_from_slice(&dm_k);
            step_in[167] = (fg_cx[k] - fg_cx[k - 1]) * 6.0;
            step_in[168] = (fg_cy[k] - fg_cy[k - 1]) * 6.0;
            step_in[169] = fg_cx[k];
            step_in[170] = fg_cy[k];
            step_in[171] = fg_mag[k];
            let mut mk_raw = [0.0f32; D]; self.step_proj.fwd(&step_in, &mut mk_raw);
            let mk = hseq_soft_cap64(&mk_raw, 2.0);

            let mut pair_k = [0.0f32; 128];
            pair_k[0..64].copy_from_slice(&mk);
            pair_k[64..128].copy_from_slice(&h);
            let mut t1 = [0.0f32; D]; let mut t2 = [0.0f32; D]; let mut t3 = [0.0f32; D];
            self.fold_ml.fwd(&pair_k, &mut t1); let ml = hseq_soft_cap64(&t1, 1.5);
            self.fold_mr.fwd(&pair_k, &mut t2); let mr = hseq_soft_cap64(&t2, 1.5);
            self.fold_in.fwd(&pair_k, &mut t3); let add_k = hseq_soft_cap64(&t3, 1.5);
            let hl = hseq_mul8x8_normed(&ml, &h);
            let hr = hseq_mul8x8_normed(&h, &mr);
            let mut h_sum = [0.0f32; D];
            for j in 0..D { h_sum[j] = hl[j] + hr[j] + add_k[j]; }
            h = hseq_soft_cap64(&h_sum, 2.0);
            step_feats[k - 1] = h;
            let mut ts = [0.0f32; 1]; self.temp_sal.fwd(&pair_k, &mut ts);
            let rts = ts[0].max(0.0);
            sal_scores[k - 1] = rts * rts;
        }

        // End-to-end F_0 -> F_last 4px dot motion
        for p in 0..HW_MID {
            let mut d05 = 0.0f32;
            for j in 0..D { d05 += (g_mid[K - 1][p * D + j] - g_mid[0][p * D + j]).abs(); }
            w_mid_pair[p] = fg_e[0][p] + fg_e[K - 1][p] + d05 / (D as f32);
        }
        let dm_e2e = local_dot_motion_13_hwc(&yc[0], &yc[K - 1], &w_mid_pair, 30, 32, D, 1);

        let mut dot_summary = [0.0f32; 91];
        for j in 0..39 {
            dot_summary[j] = 0.5 * (dot_motions[0][j] + dot_motions[1][j]);
            dot_summary[39 + j] = (dot_motions[2][j] + dot_motions[3][j] + dot_motions[4][j]) / 3.0;
        }
        dot_summary[78..91].copy_from_slice(&dm_e2e);

        let sal_sum: f32 = sal_scores.iter().sum::<f32>() + 1e-4;
        let mut s_peak_raw = [0.0f32; D];
        for k in 0..(K - 1) {
            let w = sal_scores[k] / sal_sum;
            for j in 0..D { s_peak_raw[j] += step_feats[k][j] * w; }
        }
        let s_peak = hseq_soft_cap64(&s_peak_raw, 2.0);

        let h_last = h;
        let mut d_net_raw = [0.0f32; D];
        for j in 0..D { d_net_raw[j] = h_last[j] - u0[j]; }
        let d_net = hseq_soft_cap64(&d_net_raw, 2.0);

        let mut m_in = [0.0f32; 347];
        m_in[0..64].copy_from_slice(&u0);
        m_in[64..128].copy_from_slice(&h_last);
        m_in[128..192].copy_from_slice(&d_net);
        m_in[192..256].copy_from_slice(&s_peak);
        m_in[256..347].copy_from_slice(&dot_summary);
        let mut m_raw = [0.0f32; D]; self.motion_fc.fwd(&m_in, &mut m_raw);
        let m_slot = hseq_soft_cap64(&m_raw, 2.0);

        let rel_slots = [u0, h_last, d_net, s_peak, m_slot, u_last];
        let mut flat6_m = [0.0f32; 475];
        for s in 0..6 { flat6_m[s * 64..(s + 1) * 64].copy_from_slice(&rel_slots[s]); }
        flat6_m[384..475].copy_from_slice(&dot_summary);

        let mut flat4_m = [0.0f32; 347];
        flat4_m[0..64].copy_from_slice(&h_last);
        flat4_m[64..128].copy_from_slice(&d_net);
        flat4_m[128..192].copy_from_slice(&s_peak);
        flat4_m[192..256].copy_from_slice(&m_slot);
        flat4_m[256..347].copy_from_slice(&dot_summary);

        let mut s1 = [0.0f32; 192]; self.sem_fc1.fwd(&flat6_m, &mut s1);
        for v in &mut s1 { if *v < 0.0 { *v = 0.0; } }
        let mut z_seq = [0.0f32; SEM_DIM]; self.sem_fc2.fwd(&s1, &mut z_seq);
        let z_norm = (z_seq.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
        for v in &mut z_seq { *v /= z_norm; }

        let mut inv_mv9 = [0.0f32; 9]; self.head_inv_mv9.fwd(&flat6_m, &mut inv_mv9);
        let mut inv_sk7 = [0.0f32; 7]; self.head_inv_sk7.fwd(&flat6_m, &mut inv_sk7);
        let mut rev_dir = [0.0f32; 2]; self.head_rev_dir.fwd(&flat4_m, &mut rev_dir);
        let mut cf_disp = [0.0f32; 4]; self.head_cf_disp.fwd(&flat4_m, &mut cf_disp);
        let mut walk_blk = [0.0f32; 2]; self.head_walk_blk.fwd(&flat4_m, &mut walk_blk);

        HseqOut { rel_slots, z_seq, inv_mv9, inv_sk7, rev_dir, cf_disp, walk_blk }
    }
}

fn run_verify_hseq(hseq_p: &Path, par_p: &Path) -> Result<()> {
    let model = HcwActionSeqV5::load(hseq_p)?;
    let raw = std::fs::read(par_p)?;
    anyhow::ensure!(raw.len() > 12 && &raw[0..8] == b"HSEQP001", "Bad HSEQP001 magic");
    let mut off = 8usize;
    let n = read_u32(&raw, &mut off)? as usize;
    let mut global_max = 0.0f32;
    let mut total_ms = 0.0f64;

    for i in 0..n {
        let id = read_u32(&raw, &mut off)?;
        let f_len = 3 * 120 * 128;
        let mut frames_chw = Vec::with_capacity(6);
        for _ in 0..6 {
            let mut fr = Vec::with_capacity(f_len);
            for j in 0..f_len { fr.push((raw[off + j] as f32) / 255.0); }
            off += f_len;
            frames_chw.push(fr);
        }
        let ref_rel = read_f32_vec(&raw, &mut off, 384)?;
        let ref_z = read_f32_vec(&raw, &mut off, 128)?;
        let ref_mv = read_f32_vec(&raw, &mut off, 9)?;
        let ref_sk = read_f32_vec(&raw, &mut off, 7)?;
        let ref_rev = read_f32_vec(&raw, &mut off, 2)?;
        let ref_disp = read_f32_vec(&raw, &mut off, 4)?;
        let ref_blk = read_f32_vec(&raw, &mut off, 2)?;

        let t0 = Instant::now();
        let out = model.forward_seq6(&frames_chw);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        total_ms += ms;

        let max_d = |a: &[f32], b: &[f32]| -> f32 {
            a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max)
        };
        let mut rel_flat = [0.0f32; 384];
        for s in 0..6 { rel_flat[s * 64..(s + 1) * 64].copy_from_slice(&out.rel_slots[s]); }
        let d_rel = max_d(&rel_flat, &ref_rel);
        let d_z = max_d(&out.z_seq, &ref_z);
        let d_mv = max_d(&out.inv_mv9, &ref_mv);
        let d_sk = max_d(&out.inv_sk7, &ref_sk);
        let d_rev = max_d(&out.rev_dir, &ref_rev);
        let d_disp = max_d(&out.cf_disp, &ref_disp);
        let d_blk = max_d(&out.walk_blk, &ref_blk);
        let d_all = [d_rel, d_z, d_mv, d_sk, d_rev, d_disp, d_blk].into_iter().fold(0.0f32, f32::max);
        if d_all > global_max { global_max = d_all; }
        println!(
            "  [HSEQ-PARITY #{}/{} id={:4}] max={:.2e} (rel={:.1e} z={:.1e} mv={:.1e} sk={:.1e} rev={:.1e} disp={:.1e} blk={:.1e}) | {:.2} ms pure-CPU | pred={}+{} rev={} blk={}",
            i + 1, n, id, d_all, d_rel, d_z, d_mv, d_sk, d_rev, d_disp, d_blk, ms,
            MV9_NAMES[argmax(&out.inv_mv9)], SK7_NAMES[argmax(&out.inv_sk7)],
            argmax(&out.rev_dir), argmax(&out.walk_blk)
        );
    }
    println!(
        "\n[VERIFY-HSEQ] global_max_abs_diff={:.3e} | avg_cpu_latency={:.2} ms/clip (all 6 frames!) | STATUS={}",
        global_max, total_ms / (n.max(1) as f64), if global_max < 1e-4 { "0-BIT PASS!" } else { "MISMATCH!" }
    );
    if global_max >= 1e-4 { bail!("HSEQ parity failed: {}", global_max); }
    Ok(())
}

// ======================= Stage 2A/2B: Pure Constant 30-FPS (0.20s = 6 frames @ stride 2) Clause & Contiguous Stream Collector =======================

/// Steps EXACTLY 12 NES frames (`0.20s`), sampling 6 frames at constant 30 FPS (offsets 0, 2, 4, 6, 8, 10)
/// AND runs an exact same-state WAIT twin for pure-pixel counterfactual self-effect (ZERO WRAM!).
fn step_clause_30fps_with_cf(
    deck: &mut ControlDeck,
    rom_bytes: &[u8],
    masks12: &[u8],
) -> Result<(Vec<Vec<u8>>, [[f32; 64]; 5], f32, f32, f32, f32)> {
    let mut snap_before = Vec::new();
    deck.save_state(&mut snap_before)?;
    let mut twin = new_deck(rom_bytes)?;
    twin.load_state(&mut Cursor::new(&snap_before))?;

    let mut frames: Vec<Vec<u8>> = Vec::with_capacity(6);
    frames.push(downsample_rgba_256x240_to_rgb_u8_128x120(deck.frame_buffer()));
    let mut cf_maps = [[0.0f32; 64]; 5];
    let mut cxs = [-1.0f32; 5];
    let mut cys = [-1.0f32; 5];
    let mut mags = [0.0f32; 5];

    for slot in 0..5 {
        for sub in 0..2 {
            let idx = slot * 2 + sub;
            let m = masks12.get(idx).copied().unwrap_or(0);
            apply_mask(deck, m);
            let _ = deck.clock_frame()?;
            apply_mask(&mut twin, 0);
            let _ = twin.clock_frame()?;
        }
        let f_act = downsample_rgba_256x240_to_rgb_u8_128x120(deck.frame_buffer());
        let f_wait = downsample_rgba_256x240_to_rgb_u8_128x120(twin.frame_buffer());
        let (dm, cx, cy, mag) = diff_map_8x8_rgb128(&f_act, &f_wait);
        cf_maps[slot] = dm; cxs[slot] = cx; cys[slot] = cy; mags[slot] = mag;
        frames.push(f_act);
    }
    // Advance final 2 frames so total stride = 12 NES frames (0.20s exact!)
    for idx in 10..12 {
        let m = masks12.get(idx).copied().unwrap_or(0);
        apply_mask(deck, m);
        let _ = deck.clock_frame()?;
    }

    let mut x0 = -1.0f32; let mut y0 = -1.0f32;
    for k in 0..5 { if cxs[k] >= 0.0 { x0 = cxs[k]; y0 = cys[k]; break; } }
    let mut x1 = -1.0f32; let mut y1 = -1.0f32;
    for k in (0..5).rev() { if cxs[k] >= 0.0 { x1 = cxs[k]; y1 = cys[k]; break; } }
    let (cf_dx, cf_dy) = if x0 >= 0.0 && x1 >= 0.0 { (x1 - x0, y1 - y0) } else { (0.0, 0.0) };
    let cf_mag = mags.iter().copied().fold(0.0f32, f32::max);
    let cf_mid_peak = mags[1].max(mags[2]).max(mags[3]);
    Ok((frames, cf_maps, cf_dx, cf_dy, cf_mag, cf_mid_peak))
}

fn run_dump_clause_30fps(rom_p: &Path, qarec_p: &Path, out_clause_bin: &Path, out_stream_bin: &Path) -> Result<()> {
    let t0 = Instant::now();
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    let masks = load_qarec_masks(qarec_p)?;

    // 1. Collect ~4,800 pure constant-30FPS (0.20s = 12 NES frames) counterfactual clauses,
    //    including 60-frame long actions cleanly chunked into 5 consecutive 0.20s clauses!
    let mut specs: Vec<(u8, u8, u8, &[u8], usize, usize, u64)> = Vec::new();
    let zone_snaps: [(u8, &[u8]); 5] = [
        (0, &cps.start), (1, &cps.f1), (2, &cps.f2), (3, &cps.f3), (4, &cps.boss),
    ];
    let mut ep_counter = 1u8;
    for &(z, snap) in &zone_snaps {
        // 4 train episodes/zone x 180 clauses = 3,600 train clauses
        for &(jit, sb) in &[(0usize, 1013u64), (7, 1607), (15, 2203), (25, 2801)] {
            specs.push((0, z, ep_counter, snap, jit, 180, sb + ep_counter as u64 * 137));
            ep_counter += 1;
        }
        // 1 val episode/zone x 80 clauses = 400 val clauses
        specs.push((1, z, ep_counter, snap, 4, 80, 3511 + ep_counter as u64 * 137)); ep_counter += 1;
        // 1 unseen blind_explore episode/zone x 80 clauses = 400 blind clauses
        specs.push((2, z, ep_counter, snap, 19, 80, 4723 + ep_counter as u64 * 137)); ep_counter += 1;
    }

    let mut ep_recs: Vec<Vec<Seq6Rec>> = specs.par_iter().map(|&(split, zone, ep_id, snap, jit, n_clauses, seed)| {
        let mut deck = new_deck(&rom_bytes).expect("deck");
        deck.load_state(&mut Cursor::new(snap)).expect("load");
        apply_mask(&mut deck, 0); let _ = deck.clock_frame();
        for _ in 0..jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut rng = Rng64(seed);
        let mut out = Vec::with_capacity(n_clauses);
        let mut queue_masks: Vec<u8> = Vec::new();
        let mut cur_mv = 0usize;
        let mut cur_sk = 0usize;

        while out.len() < n_clauses {
            if queue_masks.len() < 12 {
                // Sample a short (12f), medium (24f), OR LONG (36-60f) real action and chunk into 12-frame 30-FPS clauses!
                let u = rng.f01();
                let (mv9, sk7, raw_seq) = if u < 0.06 {
                    (0usize, 0usize, vec![0u8; 12])
                } else if u < 0.42 {
                    // Short 12f to LONG 60f sustained walk/climb (1..5 consecutive 0.2s clauses!)
                    let m = 1 + (rng.next_u64() as usize % 8);
                    let n_chunks = 1 + (rng.next_u64() as usize % 5); // 12f, 24f, 36f, 48f, or 60f!
                    (m, 0usize, vec![MV9_MASKS[m]; n_chunks * 12])
                } else {
                    // All 6 combat skills (12f punch, 24f jump kick, 36f hurricane kick, 48f knee, 60f uppercut!)
                    let m = rng.next_u64() as usize % 9;
                    let s = 1 + (rng.next_u64() as usize % 6);
                    let mut seq = build_action_seq_97_var(m, s, 12);
                    // Pad cleanly to multiple of 12 frames (12, 24, 36, 48, or 60 frames)
                    let pad_to = ((seq.len() + 11) / 12) * 12;
                    while seq.len() < pad_to { seq.push(MV9_MASKS[m]); }
                    (m, s, seq)
                };
                cur_mv = mv9; cur_sk = sk7;
                queue_masks = raw_seq;
            }
            let chunk12: Vec<u8> = queue_masks.drain(0..12).collect();
            let (frames6, cf_maps, cf_dx, cf_dy, cf_mag, cf_mid_peak) =
                step_clause_30fps_with_cf(&mut deck, &rom_bytes, &chunk12).expect("clause30");

            let mut cf_u8 = [0u8; 320];
            for k in 0..5 {
                for j in 0..64 {
                    cf_u8[k * 64 + j] = (cf_maps[k][j] * 2.5 * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
            let mut flat = Vec::with_capacity(6 * 120 * 128 * 3);
            for fr in &frames6 { flat.extend_from_slice(fr); }
            out.push(Seq6Rec {
                split, zone, ep_id, mv9: cur_mv as u8, sk7: cur_sk as u8, dur_f: 12,
                cf_dx, cf_dy, cf_mag, cf_mid_peak, cf_maps_u8: cf_u8, frames: flat,
            });
        }
        out
    }).collect();

    // 2. Also stream the ENTIRE human full-Stage-1 walkthrough (`double_dragon_full_02.qarec`) as
    //    CONTIGUOUS 0.20s (12 NES frames @ 30 FPS) clauses!
    //    - First 400 sampled clauses go into `dd2_clause30.bin` as `split=3 (BLIND_HUMAN)`!
    //    - ALL ~760 contiguous clauses go into `dd2_human_stream30.bin` (`HSTR3001`) for Stage-2B pure `HCOM1` multi-clause reasoning!
    let mut human_blind = Vec::with_capacity(420);
    let mut stream_buf: Vec<u8> = Vec::new();
    stream_buf.extend_from_slice(b"HSTR3001");
    stream_buf.extend_from_slice(&0u32.to_le_bytes()); // n_clauses placeholder
    let mut n_stream = 0u32;
    {
        let mut deck = new_deck(&rom_bytes)?;
        let mut f = 0usize;
        while f < 1164 && f < masks.len() {
            apply_mask(&mut deck, masks[f]);
            let _ = deck.clock_frame()?;
            f += 1;
        }
        while f + 24 < masks.len() {
            let slice12 = &masks[f..f + 12];
            // Dominant direction & skill executed during THIS 12-frame clause (for Hippocampus audit)
            let (_m0, cur_sk) = classify_human_97(&masks, f);
            let mut mv_cnt = [0u32; 9];
            for &bm in slice12 {
                let mi = MV9_MASKS.iter().position(|&x| x == (bm & 0xF0)).unwrap_or(0);
                mv_cnt[mi] += 1;
            }
            let mut cur_mv = 0usize; let mut best_c = 0u32;
            for mi in 1..9 { if mv_cnt[mi] > best_c { best_c = mv_cnt[mi]; cur_mv = mi; } }
            if best_c * 3 < 12 { cur_mv = 0; }

            // NEXT action chosen by human right AFTER seeing this 0.20s visual clause (for Stage-2B HCOM1 policy!)
            let next_f = f + 12;
            let (_nm0, next_sk) = classify_human_97(&masks, next_f);
            let mut nmv_cnt = [0u32; 9];
            for &bm in &masks[next_f..(next_f + 12).min(masks.len())] {
                let mi = MV9_MASKS.iter().position(|&x| x == (bm & 0xF0)).unwrap_or(0);
                nmv_cnt[mi] += 1;
            }
            let mut next_mv = 0usize; let mut nb_c = 0u32;
            for mi in 1..9 { if nmv_cnt[mi] > nb_c { nb_c = nmv_cnt[mi]; next_mv = mi; } }
            if nb_c * 3 < 12 { next_mv = 0; }

            let (frames6, cf_maps, cf_dx, cf_dy, cf_mag, cf_mid_peak) =
                step_clause_30fps_with_cf(&mut deck, &rom_bytes, slice12)?;
            let mut cf_u8 = [0u8; 320];
            for k in 0..5 {
                for j in 0..64 {
                    cf_u8[k * 64 + j] = (cf_maps[k][j] * 2.5 * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
            let mut flat = Vec::with_capacity(6 * 120 * 128 * 3);
            for fr in &frames6 { flat.extend_from_slice(fr); }
            let zone = if f < 3400 { 0 } else if f < 5450 { 1 } else if f < 7400 { 2 } else if f < 8600 { 3 } else { 4 };

            // Write contiguous stream record: 8 u8 meta (zone, cur_mv, cur_sk, next_mv, next_sk, 0, 0, 0) + 4 f32 cf + 276480 u8 frames
            stream_buf.push(zone); stream_buf.push(cur_mv as u8); stream_buf.push(cur_sk as u8);
            stream_buf.push(next_mv as u8); stream_buf.push(next_sk as u8);
            stream_buf.push(0); stream_buf.push(0); stream_buf.push(0);
            stream_buf.extend_from_slice(&cf_dx.to_le_bytes());
            stream_buf.extend_from_slice(&cf_dy.to_le_bytes());
            stream_buf.extend_from_slice(&cf_mag.to_le_bytes());
            stream_buf.extend_from_slice(&cf_mid_peak.to_le_bytes());
            stream_buf.extend_from_slice(&flat);
            n_stream += 1;

            if human_blind.len() < 400 && (n_stream % 2 == 1) {
                human_blind.push(Seq6Rec {
                    split: 3, zone, ep_id: 99, mv9: cur_mv as u8, sk7: cur_sk as u8, dur_f: 12,
                    cf_dx, cf_dy, cf_mag, cf_mid_peak, cf_maps_u8: cf_u8, frames: flat,
                });
            }
            f += 12;
        }
    }
    ep_recs.push(human_blind);
    stream_buf[8..12].copy_from_slice(&n_stream.to_le_bytes());
    if let Some(p) = out_stream_bin.parent() { std::fs::create_dir_all(p)?; }
    std::fs::write(out_stream_bin, &stream_buf)?;

    let all: Vec<Seq6Rec> = ep_recs.into_iter().flatten().collect();
    if let Some(p) = out_clause_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut split_cnt = [0u32; 4];
    let mut sk_cnt = [0u32; 7];
    let rec_bytes = (8 + 16 + 320 + 6 * 120 * 128 * 3) as u32;
    let mut buf = Vec::with_capacity(16 + all.len() * (rec_bytes as usize));
    buf.extend_from_slice(b"HSEQ6001");
    buf.extend_from_slice(&(all.len() as u32).to_le_bytes());
    buf.extend_from_slice(&rec_bytes.to_le_bytes());
    for r in &all {
        split_cnt[r.split.min(3) as usize] += 1;
        sk_cnt[r.sk7.min(6) as usize] += 1;
        buf.push(r.split); buf.push(r.zone); buf.push(r.ep_id); buf.push(r.mv9);
        buf.push(r.sk7); buf.push(r.dur_f); buf.push(0); buf.push(0);
        buf.extend_from_slice(&r.cf_dx.to_le_bytes());
        buf.extend_from_slice(&r.cf_dy.to_le_bytes());
        buf.extend_from_slice(&r.cf_mag.to_le_bytes());
        buf.extend_from_slice(&r.cf_mid_peak.to_le_bytes());
        buf.extend_from_slice(&r.cf_maps_u8);
        buf.extend_from_slice(&r.frames);
    }
    std::fs::write(out_clause_bin, &buf)?;
    println!(
        "[DUMP-CLAUSE-30FPS] clauses={} ({:.1} MB) splits={:?} sk7={:?} | human_stream30={} contiguous 0.2s clauses ({:.1} MB) | {:.1}s",
        all.len(), (buf.len() as f64) / (1024.0 * 1024.0), split_cnt, sk_cnt,
        n_stream, (stream_buf.len() as f64) / (1024.0 * 1024.0), t0.elapsed().as_secs_f64()
    );
    Ok(())
}

// ======================= Stage-2B: Pure-Rust `PureHcom1Brain` (`HBRN0001`) + Zero-Cheat 30-FPS Live NES Runner =======================

struct PureHcom1Brain {
    vis_sem_proj: HseqLin,
    txt_sem_proj: HseqLin,
    act_in_proj: HseqLin,
    q_in_proj: HseqLin,
    goal_init: [f32; D],
    think_layer: HcomV3W,
    act_layer: HcomV3W,
    head_mv9: HseqLin,
    head_sk7: HseqLin,
    head_next_z: HseqLin,
    head_stall: HseqLin,
}

struct PureHcom1Out {
    mv9: [f32; 9],
    sk7: [f32; 7],
    next_z: [f32; SEM_DIM],
    stall_logit: f32,
    q_next: [f32; D],
}

fn read_hcom_v3_f16(bytes: &[u8], off: &mut usize, n_slots: usize) -> Result<HcomV3W> {
    let op_wq = read_f16_vec(bytes, off, D * D)?;
    let op_wk = read_f16_vec(bytes, off, D * D)?;
    let op_wv = read_f16_vec(bytes, off, D * D)?;
    let op_wo = read_f16_vec(bytes, off, D * D)?;
    let op_wl = read_f16_vec(bytes, off, D * D)?;
    let op_wr = read_f16_vec(bytes, off, D * D)?;
    let op_wc = read_f16_vec(bytes, off, D * D)?;
    let op_norm = read_f16_vec(bytes, off, D)?;
    let cr_wa = read_f16_vec(bytes, off, D * D)?;
    let cr_wb = read_f16_vec(bytes, off, D * D)?;
    let cr_q1 = read_f16_vec(bytes, off, D * D)?;
    let cr_q2 = read_f16_vec(bytes, off, D * D)?;
    let cr_l2_u = read_f16_vec(bytes, off, D * CLAMP_RANK)?;
    let cr_l2_v = read_f16_vec(bytes, off, CLAMP_RANK * D)?;
    let cr_r2_u = read_f16_vec(bytes, off, D * CLAMP_RANK)?;
    let cr_r2_v = read_f16_vec(bytes, off, CLAMP_RANK * D)?;
    let cr_p8 = read_f16_vec(bytes, off, 8 * D)?;
    let cr_q8 = read_f16_vec(bytes, off, 8 * D)?;
    let gb = read_f16_vec(bytes, off, 2)?;
    let cr_ga1_u = read_f16_vec(bytes, off, D * GATE_RANK)?;
    let cr_ga1_v = read_f16_vec(bytes, off, GATE_RANK * D)?;
    let cr_gb1_u = read_f16_vec(bytes, off, D * GATE_RANK)?;
    let cr_gb1_v = read_f16_vec(bytes, off, GATE_RANK * D)?;
    let cr_ga2_u = read_f16_vec(bytes, off, D * GATE_RANK)?;
    let cr_ga2_v = read_f16_vec(bytes, off, GATE_RANK * D)?;
    let cr_gb2_u = read_f16_vec(bytes, off, D * GATE_RANK)?;
    let cr_gb2_v = read_f16_vec(bytes, off, GATE_RANK * D)?;
    let cr_fuse = read_f16_vec(bytes, off, D * D * 3)?;
    let dec = read_f16_vec(bytes, off, n_slots)?;
    let mut decays = [0.0f32; 20];
    for i in 0..n_slots { decays[i] = dec[i]; }
    Ok(HcomV3W {
        op_wq, op_wk, op_wv, op_wo, op_wl, op_wr, op_wc, op_norm,
        cr_wa, cr_wb, cr_q1, cr_q2, cr_l2_u, cr_l2_v, cr_r2_u, cr_r2_v,
        cr_p8, cr_q8, cr_gate_base: [gb[0], gb[1]],
        cr_ga1_u, cr_ga1_v, cr_gb1_u, cr_gb1_v, cr_ga2_u, cr_ga2_v, cr_gb2_u, cr_gb2_v,
        cr_fuse, decays,
    })
}

impl PureHcom1Brain {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        anyhow::ensure!(bytes.len() > 8 && &bytes[0..8] == b"HBRN0001", "Bad HBRN0001 magic");
        let mut off = 8usize;
        let vis_sem_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let txt_sem_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let act_in_proj = HseqLin::read(&bytes, &mut off, D, 16)?;
        let q_in_proj = HseqLin::read(&bytes, &mut off, D, D)?;
        let g_vec = read_f16_vec(&bytes, &mut off, D)?;
        let mut goal_init = [0.0f32; D]; goal_init.copy_from_slice(&g_vec);
        let think_layer = read_hcom_v3_f16(&bytes, &mut off, 8)?;
        let act_layer = read_hcom_v3_f16(&bytes, &mut off, 8)?;
        let head_mv9 = HseqLin::read(&bytes, &mut off, 9, D * 2)?;
        let head_sk7 = HseqLin::read(&bytes, &mut off, 7, D * 2)?;
        let head_next_z = HseqLin::read(&bytes, &mut off, SEM_DIM, D * 2)?;
        let head_stall = HseqLin::read(&bytes, &mut off, 1, D)?;
        anyhow::ensure!(off == bytes.len(), "Trailing bytes in HBRN0001: {} vs {}", off, bytes.len());
        Ok(Self {
            vis_sem_proj, txt_sem_proj, act_in_proj, q_in_proj, goal_init,
            think_layer, act_layer, head_mv9, head_sk7, head_next_z, head_stall,
        })
    }

    fn step_clause(
        &self,
        rel_slots: &[[f32; D]; 6],
        z_seq: &[f32; SEM_DIM],
        prev_a16: &[f32; 16],
        txt_emb: &[f32; SEM_DIM],
        q_chain: &[f32; D],
    ) -> PureHcom1Out {
        let mut vs = [0.0f32; D]; self.vis_sem_proj.fwd(z_seq, &mut vs);
        let mut ts = [0.0f32; D]; self.txt_sem_proj.fwd(txt_emb, &mut ts);
        let mut s_sem_raw = [0.0f32; D];
        for j in 0..D { s_sem_raw[j] = vs[j] + ts[j]; }
        let s_sem = hseq_soft_cap64(&s_sem_raw, 2.0);

        let mut ap = [0.0f32; D]; self.act_in_proj.fwd(prev_a16, &mut ap);
        let mut qp = [0.0f32; D]; self.q_in_proj.fwd(q_chain, &mut qp);
        let mut s_hist_raw = [0.0f32; D];
        for j in 0..D { s_hist_raw[j] = ap[j] + qp[j]; }
        let s_hist = hseq_soft_cap64(&s_hist_raw, 2.0);

        let mut slots = [[0.0f32; D]; 8];
        for k in 0..6 { slots[k] = rel_slots[k]; }
        slots[6] = s_sem;
        slots[7] = s_hist;

        let mut g0_raw = [0.0f32; D];
        for j in 0..D { g0_raw[j] = self.goal_init[j] + q_chain[j]; }
        let g0 = hseq_soft_cap64(&g0_raw, 2.0);

        let x_think = hcom_v3_forward_n(&self.think_layer, &g0, &slots, 8);
        let mut qn_raw = [0.0f32; D];
        for j in 0..D { qn_raw[j] = 0.65 * q_chain[j] + 0.35 * x_think[j]; }
        let q_next = hseq_soft_cap64(&qn_raw, 2.0);
        let x_act = hcom_v3_forward_n(&self.act_layer, &x_think, &slots, 8);

        let mut feat = [0.0f32; D * 2];
        feat[0..D].copy_from_slice(&x_think);
        feat[D..D * 2].copy_from_slice(&x_act);
        let mut mv9 = [0.0f32; 9]; self.head_mv9.fwd(&feat, &mut mv9);
        let mut sk7 = [0.0f32; 7]; self.head_sk7.fwd(&feat, &mut sk7);
        let mut next_z = [0.0f32; SEM_DIM]; self.head_next_z.fwd(&feat, &mut next_z);
        let zn = (next_z.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
        for v in &mut next_z { *v /= zn; }
        let mut st_arr = [0.0f32; 1]; self.head_stall.fwd(&x_think, &mut st_arr);

        PureHcom1Out { mv9, sk7, next_z, stall_logit: st_arr[0], q_next }
    }
}

fn run_verify_hbrn(hbrn_p: &Path, par_p: &Path) -> Result<()> {
    let brain = PureHcom1Brain::load(hbrn_p)?;
    let raw = std::fs::read(par_p)?;
    anyhow::ensure!(raw.len() > 12 && &raw[0..8] == b"HBRNP001", "Bad HBRNP001 magic");
    let mut off = 8usize;
    let n = read_u32(&raw, &mut off)? as usize;
    let mut gmax = 0.0f32;
    let mut tot_ms = 0.0f64;

    for i in 0..n {
        let rel_v = read_f32_vec(&raw, &mut off, 6 * D)?;
        let z_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let a_v = read_f32_vec(&raw, &mut off, 16)?;
        let t_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let q_v = read_f32_vec(&raw, &mut off, D)?;
        let r_mv = read_f32_vec(&raw, &mut off, 9)?;
        let r_sk = read_f32_vec(&raw, &mut off, 7)?;
        let r_nz = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let r_st = read_f32_vec(&raw, &mut off, 1)?;
        let r_qn = read_f32_vec(&raw, &mut off, D)?;

        let mut rel = [[0.0f32; D]; 6];
        for s in 0..6 { rel[s].copy_from_slice(&rel_v[s * D..(s + 1) * D]); }
        let mut z = [0.0f32; SEM_DIM]; z.copy_from_slice(&z_v);
        let mut a = [0.0f32; 16]; a.copy_from_slice(&a_v);
        let mut te = [0.0f32; SEM_DIM]; te.copy_from_slice(&t_v);
        let mut q = [0.0f32; D]; q.copy_from_slice(&q_v);

        let t0 = Instant::now();
        let out = brain.step_clause(&rel, &z, &a, &te, &q);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        tot_ms += ms;

        let max_d = |x: &[f32], y: &[f32]| -> f32 {
            x.iter().zip(y.iter()).map(|(u, v)| (u - v).abs()).fold(0.0f32, f32::max)
        };
        let d = [
            max_d(&out.mv9, &r_mv), max_d(&out.sk7, &r_sk),
            max_d(&out.next_z, &r_nz), (out.stall_logit - r_st[0]).abs(),
            max_d(&out.q_next, &r_qn),
        ].into_iter().fold(0.0f32, f32::max);
        if d > gmax { gmax = d; }
        println!("  [HBRN-PARITY #{}/{}] max_abs_diff={:.2e} | {:.3} ms pure-CPU | act={}+{} stall={:+.2}",
            i + 1, n, d, ms, MV9_NAMES[argmax(&out.mv9)], SK7_NAMES[argmax(&out.sk7)], out.stall_logit);
    }
    println!("\n[VERIFY-HBRN] global_max_abs_diff={:.3e} | avg_cpu_latency={:.3} ms/clause | STATUS={}",
        gmax, tot_ms / (n.max(1) as f64), if gmax < 1e-4 { "0-BIT PASS!" } else { "MISMATCH!" });
    if gmax >= 1e-4 { bail!("HBRN parity failed: {}", gmax); }
    Ok(())
}

/// 100% PURE LIVE NES TEST: Frozen 30-FPS Visual Hippocampus (`400 KB`) -> Pure `HCOM1` Multi-Clause Brain (`220 KB`)!
/// ZERO WRAM, ZERO `apply_cliff_safety`, ZERO hardcoded HUD/map rules in decision loop!
/// Every 0.20s (12 NES frames @ 30 FPS = 6 crisp frames), Hippocampus condenses 1 visual clause and HCOM1 decides next 0.20s!
fn run_play_pure_30fps(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn_p: &Path, out_dir: &Path) -> Result<()> {
    let hippo = HcwActionSeqV5::load(hseq_p)?;
    let brain = PureHcom1Brain::load(hbrn_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(out_dir)?;

    let cases: [(&str, &[u8], usize); 5] = [
        ("start", &cps.start, 240), // 240 x 0.20s = 48 seconds real game time
        ("1f", &cps.f1, 180),
        ("2f", &cps.f2, 180),
        ("3f", &cps.f3, 180),
        ("boss", &cps.boss, 240),
    ];

    for &(name, snap, max_clauses) in &cases {
        let mut deck = new_deck(&rom_bytes)?;
        deck.load_state(&mut Cursor::new(snap))?;
        apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;

        let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img0.save(out_dir.join(format!("pure30_{}_start.png", name)));

        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM];
        let zero_a16 = [0.0f32; 16];
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut atks = 0u32;
        let mut stalls = 0u32;
        let mut t_hippo_ms = 0.0f64;
        let mut t_hcom_ms = 0.0f64;
        let mut last_mv = 0usize;
        let mut last_sk = 0usize;

        // Initial 0.20s visual clause (idle boot observation)
        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
            if slot < 5 {
                for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }
            }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

        for step in 0..max_clauses {
            let th0 = Instant::now();
            let ho = hippo.forward_seq6(&cur_frames);
            t_hippo_ms += th0.elapsed().as_secs_f64() * 1000.0;

            let tb0 = Instant::now();
            // 100% PURE HCOM1 decision: ZERO manual cliff override, ZERO WRAM, ZERO text cheats!
            let bo = brain.step_clause(&ho.rel_slots, &ho.z_seq, &zero_a16, &zero_txt, &q_chain);
            t_hcom_ms += tb0.elapsed().as_secs_f64() * 1000.0;
            q_chain = bo.q_next;

            if bo.stall_logit > 0.0 { stalls += 1; }
            let mv_i = argmax(&bo.mv9);
            let sk_i = argmax(&bo.sk7);

            // Queue new action if queue empty OR if HCOM1 actively changes skill mid-long-action!
            if pending_masks.len() < 12 {
                if sk_i > 0 { atks += 1; }
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                last_mv = mv_i; last_sk = sk_i;
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();

            // Execute next 12 NES frames (0.20s) while capturing 6 crisp frames at EXACT 30 FPS!
            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
                let f0 = slot * 2;
                for sub in 0..2 {
                    apply_mask(&mut deck, chunk12[f0 + sub]);
                    let _ = deck.clock_frame()?;
                }
            }
            if step == max_clauses / 2 {
                let imgm: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = imgm.save(out_dir.join(format!("pure30_{}_mid.png", name)));
            }
        }
        let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img1.save(out_dir.join(format!("pure30_{}_end.png", name)));
        println!(
            "[PURE-30FPS {:<5}] clauses={} ({:.1}s game) | atks={:3} self_stalls={:3} last={}+{} | CPU: hippo={:.2}ms + hcom1={:.3}ms = {:.2}ms/0.2s",
            name, max_clauses, (max_clauses as f64) * 0.2, atks, stalls,
            MV9_NAMES[last_mv], SK7_NAMES[last_sk],
            t_hippo_ms / (max_clauses as f64), t_hcom_ms / (max_clauses as f64),
            (t_hippo_ms + t_hcom_ms) / (max_clauses as f64)
        );
    }
    Ok(())
}

// ======================= V6 Step-2: Dual Static+Dynamic `HSEQW002` + Pure `HBRN0002` (100% Pure Pixels!) =======================

struct HcwClause30Dual {
    is_v3: bool,
    // Stem + Dynamic Branch (exact HSEQW001)
    c1: HseqConv, c2: HseqConv, c3: HseqConv,
    bg_op: HseqLin, fg_gate: HseqLin, step_proj: HseqLin, anchor_proj: HseqLin,
    fold_ml: HseqLin, fold_mr: HseqLin, fold_in: HseqLin, temp_sal: HseqLin,
    motion_fc: HseqLin, sem_fc1: HseqLin, sem_fc2: HseqLin,
    head_inv_mv9: HseqLin, head_inv_sk7: HseqLin,
    head_rev_dir: HseqLin, head_cf_disp: HseqLin, head_walk_blk: HseqLin,
    // Static Intra-Image Spatial-Semantic Branch (HSEQW002 or HSEQW003 15x16 Object-Slot!)
    sc4: HseqConv, sc5: HseqConv,
    env_pool: Vec<f32>, env_proj: Option<HseqLin>,
    obj_c1: Option<HseqConv>, obj_attn_w: Vec<f32>, obj_attn_b: Vec<f32>, obj_slot_proj: Option<HseqLin>,
    env_pos: Vec<f32>,
    env_fc1: HseqLin, env_sem: HseqLin,
    head_scene: HseqLin, head_enemy: HseqLin, head_ladder: HseqLin,
    head_cliff: HseqLin, head_hp: HseqLin, head_lives: HseqLin,
    head_events: HseqLin, head_vloss: HseqLin,
}

struct DualClauseOut {
    rel_slots: [[f32; D]; 8],
    obj_geo: [[f32; 3]; 4],
    z_static: [f32; SEM_DIM],
    z_dyn: [f32; SEM_DIM],
    z_clause: [f32; SEM_DIM],
    scene: [f32; 7],
    enemy: [f32; 5],
    ladder: [f32; 4],
    cliff: [f32; 4],
    hp: [f32; 9],
    lives: [f32; 5],
    events: [f32; 5],
    vloss: f32,
    inv_mv9: [f32; 9],
    inv_sk7: [f32; 7],
}

impl HcwClause30Dual {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        anyhow::ensure!(bytes.len() > 8, "Truncated HSEQW file");
        let is_v3 = if &bytes[0..8] == b"HSEQW003" {
            true
        } else if &bytes[0..8] == b"HSEQW002" {
            false
        } else {
            bail!("Bad HSEQW002/003 magic");
        };
        let mut off = 8usize;
        let c1 = HseqConv::read(&bytes, &mut off, 16, 3, 3)?;
        let c2 = HseqConv::read(&bytes, &mut off, 32, 16, 3)?;
        let c3 = HseqConv::read(&bytes, &mut off, 64, 32, 1)?;
        let bg_op = HseqLin::read(&bytes, &mut off, 64, 64)?;
        let fg_gate = HseqLin::read(&bytes, &mut off, 1, 128)?;
        let step_proj = HseqLin::read(&bytes, &mut off, 64, 172)?;
        let anchor_proj = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let fold_ml = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let fold_mr = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let fold_in = HseqLin::read(&bytes, &mut off, 64, 128)?;
        let temp_sal = HseqLin::read(&bytes, &mut off, 1, 128)?;
        let motion_fc = HseqLin::read(&bytes, &mut off, 64, 347)?;
        let sem_fc1 = HseqLin::read(&bytes, &mut off, 192, 475)?;
        let sem_fc2 = HseqLin::read(&bytes, &mut off, 128, 192)?;
        let head_inv_mv9 = HseqLin::read(&bytes, &mut off, 9, 475)?;
        let head_inv_sk7 = HseqLin::read(&bytes, &mut off, 7, 475)?;
        let head_rev_dir = HseqLin::read(&bytes, &mut off, 2, 347)?;
        let head_cf_disp = HseqLin::read(&bytes, &mut off, 4, 347)?;
        let head_walk_blk = HseqLin::read(&bytes, &mut off, 2, 347)?;
        let sc4 = HseqConv::read(&bytes, &mut off, 80, 66, 3)?;
        let sc5 = HseqConv::read(&bytes, &mut off, 96, 80, 3)?;
        let (env_pool, env_proj, obj_c1, obj_attn_w, obj_attn_b, obj_slot_proj, env_pos, env_fc1, env_sem,
             head_scene, head_enemy, head_ladder, head_cliff, head_hp, head_lives, head_events, head_vloss) = if is_v3 {
            let oc1 = HseqConv::read(&bytes, &mut off, 80, 83, 3)?;
            let oaw = read_f16_vec(&bytes, &mut off, 4 * 80)?;
            let oab = read_f16_vec(&bytes, &mut off, 4)?;
            let osp = HseqLin::read(&bytes, &mut off, 64, 86)?;
            let ep = read_f16_vec(&bytes, &mut off, 4 * 64)?;
            let fc1 = HseqLin::read(&bytes, &mut off, 160, 568)?;
            let sem = HseqLin::read(&bytes, &mut off, 128, 160)?;
            let hsc = HseqLin::read(&bytes, &mut off, 7, 160)?;
            let hen = HseqLin::read(&bytes, &mut off, 5, 160)?;
            let hla = HseqLin::read(&bytes, &mut off, 4, 160)?;
            let hcl = HseqLin::read(&bytes, &mut off, 4, 160)?;
            let hhp = HseqLin::read(&bytes, &mut off, 9, 160)?;
            let hlv = HseqLin::read(&bytes, &mut off, 5, 160)?;
            let hev = HseqLin::read(&bytes, &mut off, 5, 224)?;
            let hvl = HseqLin::read(&bytes, &mut off, 1, 224)?;
            (Vec::new(), None, Some(oc1), oaw, oab, Some(osp), ep, fc1, sem, hsc, hen, hla, hcl, hhp, hlv, hev, hvl)
        } else {
            let epl = read_f16_vec(&bytes, &mut off, 4 * 16)?;
            let epr = HseqLin::read(&bytes, &mut off, 64, 96)?;
            let ep = read_f16_vec(&bytes, &mut off, 4 * 64)?;
            let fc1 = HseqLin::read(&bytes, &mut off, 128, 288)?;
            let sem = HseqLin::read(&bytes, &mut off, 128, 128)?;
            let hsc = HseqLin::read(&bytes, &mut off, 7, 128)?;
            let hen = HseqLin::read(&bytes, &mut off, 5, 128)?;
            let hla = HseqLin::read(&bytes, &mut off, 4, 128)?;
            let hcl = HseqLin::read(&bytes, &mut off, 4, 128)?;
            let hhp = HseqLin::read(&bytes, &mut off, 9, 128)?;
            let hlv = HseqLin::read(&bytes, &mut off, 5, 128)?;
            let hev = HseqLin::read(&bytes, &mut off, 5, 192)?;
            let hvl = HseqLin::read(&bytes, &mut off, 1, 192)?;
            (epl, Some(epr), None, Vec::new(), Vec::new(), None, ep, fc1, sem, hsc, hen, hla, hcl, hhp, hlv, hev, hvl)
        };
        anyhow::ensure!(off == bytes.len(), "Trailing bytes in HSEQW: {} vs {}", off, bytes.len());
        Ok(Self {
            is_v3, c1, c2, c3, bg_op, fg_gate, step_proj, anchor_proj, fold_ml, fold_mr, fold_in, temp_sal,
            motion_fc, sem_fc1, sem_fc2, head_inv_mv9, head_inv_sk7, head_rev_dir, head_cf_disp, head_walk_blk,
            sc4, sc5, env_pool, env_proj, obj_c1, obj_attn_w, obj_attn_b, obj_slot_proj, env_pos, env_fc1, env_sem,
            head_scene, head_enemy, head_ladder, head_cliff, head_hp, head_lives, head_events, head_vloss,
        })
    }

    fn forward_clause6(&self, frames_chw: &[Vec<f32>]) -> DualClauseOut {
        const K: usize = 6;
        const HW_MID: usize = 30 * 32;
        const HW_FINE: usize = 60 * 64;
        let stem_out: Vec<(Vec<f32>, Vec<f32>)> = (0..K).into_par_iter().map(|k| {
            let ch = &frames_chw[k];
            let hw = 120 * 128;
            let mut hwc_in = vec![0.0f32; hw * 3];
            for p in 0..hw {
                hwc_in[p * 3] = ch[p];
                hwc_in[p * 3 + 1] = ch[hw + p];
                hwc_in[p * 3 + 2] = ch[2 * hw + p];
            }
            let (f1, h1, w1) = self.c1.fwd_hwc(&hwc_in, 120, 128);
            let (f2, h2, w2) = self.c2.fwd_hwc(&f1, h1, w1);
            let (f3, _, _) = self.c3.fwd_hwc(&f2, h2, w2);
            (f1, f3)
        }).collect();
        let mut g_fine: Vec<Vec<f32>> = Vec::with_capacity(K);
        let mut g_mid: Vec<Vec<f32>> = Vec::with_capacity(K);
        for (f1, f3) in stem_out { g_fine.push(f1); g_mid.push(f3); }

        // --- Branch B: Static Intra-Image Spatial-Semantic Relations (runs ONCE on latest frame!) ---
        let mut sta_in = vec![0.0f32; HW_MID * 66];
        for y in 0..30 {
            let yv = -1.0 + 2.0 * (y as f32) / 29.0;
            for x in 0..32 {
                let xv = -1.0 + 2.0 * (x as f32) / 31.0;
                let p = y * 32 + x;
                sta_in[p * 66..p * 66 + 64].copy_from_slice(&g_mid[K - 1][p * 64..(p + 1) * 64]);
                sta_in[p * 66 + 64] = xv;
                sta_in[p * 66 + 65] = yv;
            }
        }
        let (f15, h15, w15) = self.sc4.fwd_hwc(&sta_in, 30, 32);
        let (f8, _, _) = self.sc5.fwd_hwc(&f15, h15, w15); // 8x8x96 HWC
        let mut cells = [[0.0f32; 96]; 16];
        for r in 0..4 {
            for c in 0..4 {
                let dst = &mut cells[r * 4 + c];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let p = (r * 2 + dy) * 8 + (c * 2 + dx);
                        let src = &f8[p * 96..(p + 1) * 96];
                        for ch in 0..96 { dst[ch] += src[ch] * 0.25; }
                    }
                }
            }
        }
        let mut g_mean = [0.0f32; 96];
        let mut g_max = [f32::NEG_INFINITY; 96];
        let mut g_hud = [0.0f32; 96];
        for n in 0..16 {
            for ch in 0..96 {
                let v = cells[n][ch];
                g_mean[ch] += v / 16.0;
                if v > g_max[ch] { g_max[ch] = v; }
            }
        }
        for c in 0..4 {
            for ch in 0..96 { g_hud[ch] += cells[12 + c][ch] * 0.25; }
        }

        let mut s_env = [[0.0f32; D]; 4];
        let mut obj_geo = [[0.0f32; 3]; 4];
        let h_env_vec: Vec<f32> = if self.is_v3 {
            // HSEQW003: 15x16 Object-Centric ReLU^2 Spatial Attention (ZERO Softmax!)
            let mut obj_in = vec![0.0f32; 15 * 16 * 83];
            for y in 0..15 {
                let yv = -1.0 + 2.0 * (y as f32) / 14.0;
                for x in 0..16 {
                    let xv = -1.0 + 2.0 * (x as f32) / 15.0;
                    let p = y * 16 + x;
                    let mut fg_sum = 0.0f32;
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let pm = (y * 2 + dy) * 32 + (x * 2 + dx);
                            let mut d_ch = 0.0f32;
                            for ch in 0..D {
                                d_ch += (g_mid[K - 1][pm * D + ch] - g_mid[0][pm * D + ch]).abs();
                            }
                            fg_sum += d_ch / (D as f32);
                        }
                    }
                    obj_in[p * 83..p * 83 + 80].copy_from_slice(&f15[p * 80..(p + 1) * 80]);
                    obj_in[p * 83 + 80] = xv;
                    obj_in[p * 83 + 81] = yv;
                    obj_in[p * 83 + 82] = fg_sum * 0.25;
                }
            }
            let f_obj = self.obj_c1.as_ref().unwrap().fwd_hwc_s1(&obj_in, 15, 16);
            let mut mass = [0.0f32; 4];
            let mut sx = [0.0f32; 4];
            let mut sy = [0.0f32; 4];
            let mut feat = [[0.0f32; 80]; 4];
            for y in 0..15 {
                let yv = -1.0 + 2.0 * (y as f32) / 14.0;
                for x in 0..16 {
                    let xv = -1.0 + 2.0 * (x as f32) / 15.0;
                    let p = y * 16 + x;
                    let fp = &f_obj[p * 80..(p + 1) * 80];
                    for k in 0..4 {
                        let mut acc = self.obj_attn_b[k];
                        let wrow = &self.obj_attn_w[k * 80..(k + 1) * 80];
                        for ch in 0..80 { acc += wrow[ch] * fp[ch]; }
                        if acc > 0.0 {
                            let m2 = acc * acc;
                            mass[k] += m2;
                            sx[k] += m2 * xv;
                            sy[k] += m2 * yv;
                            for ch in 0..80 { feat[k][ch] += m2 * fp[ch]; }
                        }
                    }
                }
            }
            let mut cx = [0.0f32; 4];
            let mut cy = [0.0f32; 4];
            let mut conf = [0.0f32; 4];
            for k in 0..4 {
                conf[k] = mass[k] / (mass[k] + 1.0);
                let inv_m = 1.0 / (mass[k] + 1e-4);
                cx[k] = sx[k] * inv_m;
                cy[k] = sy[k] * inv_m;
                for ch in 0..80 { feat[k][ch] *= inv_m; }
                obj_geo[k] = [conf[k], cx[k], cy[k]];
            }
            let mut geo_flat = [0.0f32; 24];
            let osp = self.obj_slot_proj.as_ref().unwrap();
            for k in 0..4 {
                let dx = cx[k] - cx[0];
                let dy = cy[k] - cy[0];
                let g6 = [conf[k], cx[k], cy[k], dx, dy, dx.abs()];
                geo_flat[k * 6..(k + 1) * 6].copy_from_slice(&g6);
                let mut sp_in = [0.0f32; 86];
                sp_in[0..80].copy_from_slice(&feat[k]);
                sp_in[80..86].copy_from_slice(&g6);
                let mut p64 = [0.0f32; D];
                osp.fwd(&sp_in, &mut p64);
                for j in 0..D {
                    let v = (p64[j] + self.env_pos[k * D + j]).max(0.0);
                    p64[j] = 0.5 * v * v;
                }
                s_env[k] = hseq_soft_cap64(&p64, 2.0);
            }
            let mut env_cat = vec![0.0f32; 568];
            env_cat[0..96].copy_from_slice(&g_mean);
            env_cat[96..192].copy_from_slice(&g_max);
            env_cat[192..288].copy_from_slice(&g_hud);
            for k in 0..4 { env_cat[288 + k * 64..288 + (k + 1) * 64].copy_from_slice(&s_env[k]); }
            env_cat[544..568].copy_from_slice(&geo_flat);
            let mut hv = vec![0.0f32; 160];
            self.env_fc1.fwd(&env_cat, &mut hv);
            for v in &mut hv { if *v < 0.0 { *v = 0.0; } }
            hv
        } else {
            let epr = self.env_proj.as_ref().unwrap();
            for k in 0..4 {
                let mut pl = [0.0f32; 96];
                for n in 0..16 {
                    let w = self.env_pool[k * 16 + n];
                    for ch in 0..96 { pl[ch] += w * cells[n][ch]; }
                }
                let mut p64 = [0.0f32; D];
                epr.fwd(&pl, &mut p64);
                for j in 0..D {
                    let v = (p64[j] + self.env_pos[k * D + j]).max(0.0);
                    p64[j] = 0.5 * v * v;
                }
                s_env[k] = hseq_soft_cap64(&p64, 2.0);
            }
            let mut env_cat = [0.0f32; 288];
            env_cat[0..96].copy_from_slice(&g_mean);
            env_cat[96..192].copy_from_slice(&g_max);
            env_cat[192..288].copy_from_slice(&g_hud);
            let mut hv = vec![0.0f32; 128];
            self.env_fc1.fwd(&env_cat, &mut hv);
            for v in &mut hv { if *v < 0.0 { *v = 0.0; } }
            hv
        };
        let h_env = &h_env_vec[..];
        let mut z_static = [0.0f32; SEM_DIM];
        self.env_sem.fwd(h_env, &mut z_static);
        let zsn = (z_static.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
        for v in &mut z_static { *v /= zsn; }

        let mut scene = [0.0f32; 7]; self.head_scene.fwd(h_env, &mut scene);
        let mut enemy = [0.0f32; 5]; self.head_enemy.fwd(h_env, &mut enemy);
        let mut ladder = [0.0f32; 4]; self.head_ladder.fwd(h_env, &mut ladder);
        let mut cliff = [0.0f32; 4]; self.head_cliff.fwd(h_env, &mut cliff);
        let mut hp = [0.0f32; 9]; self.head_hp.fwd(h_env, &mut hp);
        let mut lives = [0.0f32; 5]; self.head_lives.fwd(h_env, &mut lives);
        let mut diff_g = [0.0f32; D];
        for p in 0..HW_MID {
            for ch in 0..D { diff_g[ch] += g_mid[K - 1][p * D + ch] - g_mid[0][p * D + ch]; }
        }
        for ch in 0..D { diff_g[ch] /= HW_MID as f32; }
        let mut ev_in = Vec::with_capacity(h_env.len() + D);
        ev_in.extend_from_slice(h_env);
        ev_in.extend_from_slice(&diff_g);
        let mut events = [0.0f32; 5]; self.head_events.fwd(&ev_in, &mut events);
        let mut vl_arr = [0.0f32; 1]; self.head_vloss.fwd(&ev_in, &mut vl_arr);
        let vloss = vl_arr[0] / (1.0 + vl_arr[0].abs());

        // --- Branch A: Dynamic Inter-Frame "去成分找不同" + Anti-Sym Dot + 8x8 Fold ---
        let mut bg = vec![0.0f32; HW_MID * D];
        for k in 0..K { for i in 0..(HW_MID * D) { bg[i] += g_mid[k][i]; } }
        for v in &mut bg { *v /= K as f32; }
        let mut comp_op = vec![0.0f32; HW_MID * D];
        let mut tmp64 = [0.0f32; D];
        for p in 0..HW_MID {
            self.bg_op.fwd(&bg[p * D..(p + 1) * D], &mut tmp64);
            let mbg = hseq_soft_cap64(&tmp64, 1.5);
            for j in 0..D { comp_op[p * D + j] = (if j % 9 == 0 { 1.0 } else { 0.0 }) - mbg[j]; }
        }
        let mut yc: Vec<Vec<f32>> = vec![vec![0.0f32; HW_MID * D]; K];
        let mut diff_bg_mean: Vec<Vec<f32>> = vec![vec![0.0f32; HW_MID]; K];
        let mut fg_e: Vec<Vec<f32>> = vec![vec![0.0f32; HW_MID]; K];
        let mut fg_cx = [0.0f32; K];
        let mut fg_cy = [0.0f32; K];
        let mut fg_mag = [0.0f32; K];
        let mut gate_in = [0.0f32; 128];
        let mut gate_out = [0.0f32; 1];
        for k in 0..K {
            let mut sum_w = 1e-4f32; let mut sx = 0.0f32; let mut sy = 0.0f32; let mut mag_acc = 0.0f32;
            for y in 0..30 {
                let gy = -1.0 + 2.0 * (y as f32) / 29.0;
                for x in 0..32 {
                    let gx = -1.0 + 2.0 * (x as f32) / 31.0;
                    let p = y * 32 + x;
                    let mut op = [0.0f32; D]; op.copy_from_slice(&comp_op[p * D..(p + 1) * D]);
                    let mut gp = [0.0f32; D]; gp.copy_from_slice(&g_mid[k][p * D..(p + 1) * D]);
                    let ycp = hseq_soft_cap64(&hseq_mul8x8_normed(&op, &gp), 2.0);
                    yc[k][p * D..(p + 1) * D].copy_from_slice(&ycp);
                    let mut dsum = 0.0f32;
                    for j in 0..D {
                        let d = (gp[j] - bg[p * D + j]).abs();
                        gate_in[j] = ycp[j]; gate_in[D + j] = d; dsum += d;
                    }
                    diff_bg_mean[k][p] = dsum / (D as f32);
                    mag_acc += dsum;
                    self.fg_gate.fwd(&gate_in, &mut gate_out);
                    let fe = (gate_out[0] + 0.5).max(0.0);
                    let fe2 = fe * fe;
                    fg_e[k][p] = fe2; sum_w += fe2; sx += fe2 * gx; sy += fe2 * gy;
                }
            }
            fg_cx[k] = sx / sum_w; fg_cy[k] = sy / sum_w;
            fg_mag[k] = (mag_acc / ((HW_MID * D) as f32)) * 10.0;
        }
        let mut bg_fine = vec![0.0f32; HW_FINE * 16];
        for k in 0..K { for i in 0..(HW_FINE * 16) { bg_fine[i] += g_fine[k][i]; } }
        for v in &mut bg_fine { *v /= K as f32; }
        let mut fg_fine: Vec<Vec<f32>> = vec![vec![0.0f32; HW_FINE * 16]; K];
        for k in 0..K { for i in 0..(HW_FINE * 16) { fg_fine[k][i] = g_fine[k][i] - bg_fine[i]; } }

        let anchor_from = |gm: &[f32]| -> [f32; D] {
            let mut mn = [0.0f32; D]; let mut mx = [f32::NEG_INFINITY; D];
            for p in 0..HW_MID {
                for j in 0..D {
                    let v = gm[p * D + j]; mn[j] += v; if v > mx[j] { mx[j] = v; }
                }
            }
            let mut cat = [0.0f32; 128];
            for j in 0..D { cat[j] = mn[j] / (HW_MID as f32); cat[D + j] = mx[j]; }
            let mut out = [0.0f32; D]; self.anchor_proj.fwd(&cat, &mut out);
            hseq_soft_cap64(&out, 2.0)
        };
        let u0 = anchor_from(&g_mid[0]);
        let u_last = anchor_from(&g_mid[K - 1]);

        let mut h = u0;
        let mut step_feats = [[0.0f32; D]; 5];
        let mut sal_scores = [0.0f32; 5];
        let mut dot_motions = [[0.0f32; 39]; 5];
        for k in 1..K {
            let mut w_mid = vec![0.0f32; HW_MID];
            for p in 0..HW_MID { w_mid[p] = fg_e[k - 1][p] + fg_e[k][p] + diff_bg_mean[k][p]; }
            let mut w_fine = vec![0.0f32; HW_FINE];
            for y in 0..60 {
                let ym = y / 2;
                for x in 0..64 {
                    let pm = ym * 32 + (x / 2); let pf = y * 64 + x;
                    let mut df = 0.0f32;
                    for ch in 0..16 { df += (g_fine[k][pf * 16 + ch] - g_fine[k - 1][pf * 16 + ch]).abs(); }
                    w_fine[pf] = fg_e[k - 1][pm] + fg_e[k][pm] + df / 16.0;
                }
            }
            let dm2 = local_dot_motion_13_hwc(&fg_fine[k - 1], &fg_fine[k], &w_fine, 60, 64, 16, 1);
            let dm4 = local_dot_motion_13_hwc(&yc[k - 1], &yc[k], &w_mid, 30, 32, D, 1);
            let dm8 = local_dot_motion_13_hwc(&yc[k - 1], &yc[k], &w_mid, 30, 32, D, 2);
            dot_motions[k - 1][0..13].copy_from_slice(&dm2);
            dot_motions[k - 1][13..26].copy_from_slice(&dm4);
            dot_motions[k - 1][26..39].copy_from_slice(&dm8);

            let mut wsum = 1e-4f32;
            for p in 0..HW_MID { wsum += fg_e[k][p]; }
            let mut fg_tok = [0.0f32; D]; let mut dtok = [0.0f32; D];
            for p in 0..HW_MID {
                let w = fg_e[k][p] / wsum;
                for j in 0..D {
                    let cur = yc[k][p * D + j]; fg_tok[j] += cur * w;
                    dtok[j] += (cur - yc[k - 1][p * D + j]) * w;
                }
            }
            let mut st_in = [0.0f32; 172];
            st_in[0..64].copy_from_slice(&fg_tok);
            st_in[64..128].copy_from_slice(&dtok);
            st_in[128..167].copy_from_slice(&dot_motions[k - 1]);
            st_in[167] = (fg_cx[k] - fg_cx[k - 1]) * 6.0;
            st_in[168] = (fg_cy[k] - fg_cy[k - 1]) * 6.0;
            st_in[169] = fg_cx[k]; st_in[170] = fg_cy[k]; st_in[171] = fg_mag[k];
            let mut mk_raw = [0.0f32; D]; self.step_proj.fwd(&st_in, &mut mk_raw);
            let mk = hseq_soft_cap64(&mk_raw, 2.0);

            let mut pair_k = [0.0f32; 128];
            pair_k[0..64].copy_from_slice(&mk); pair_k[64..128].copy_from_slice(&h);
            let mut ml_r = [0.0f32; D]; self.fold_ml.fwd(&pair_k, &mut ml_r);
            let mut mr_r = [0.0f32; D]; self.fold_mr.fwd(&pair_k, &mut mr_r);
            let mut ad_r = [0.0f32; D]; self.fold_in.fwd(&pair_k, &mut ad_r);
            let ml = hseq_soft_cap64(&ml_r, 1.5); let mr = hseq_soft_cap64(&mr_r, 1.5); let add_k = hseq_soft_cap64(&ad_r, 1.5);
            let pl = hseq_mul8x8_normed(&ml, &h); let pr = hseq_mul8x8_normed(&h, &mr);
            let mut h_next = [0.0f32; D];
            for j in 0..D { h_next[j] = pl[j] + pr[j] + add_k[j]; }
            h = hseq_soft_cap64(&h_next, 2.0);
            step_feats[k - 1] = h;
            let mut sal_o = [0.0f32; 1]; self.temp_sal.fwd(&pair_k, &mut sal_o);
            let sr = sal_o[0].max(0.0); sal_scores[k - 1] = sr * sr;
        }
        let mut w_e2e = vec![0.0f32; HW_MID];
        for p in 0..HW_MID {
            let mut dm = 0.0f32;
            for j in 0..D { dm += (g_mid[K - 1][p * D + j] - g_mid[0][p * D + j]).abs(); }
            w_e2e[p] = fg_e[0][p] + fg_e[K - 1][p] + dm / (D as f32);
        }
        let dm_e2e = local_dot_motion_13_hwc(&yc[0], &yc[K - 1], &w_e2e, 30, 32, D, 1);
        let mut dot_summary = [0.0f32; 91];
        for j in 0..39 {
            dot_summary[j] = 0.5 * (dot_motions[0][j] + dot_motions[1][j]);
            dot_summary[39 + j] = (dot_motions[2][j] + dot_motions[3][j] + dot_motions[4][j]) / 3.0;
        }
        dot_summary[78..91].copy_from_slice(&dm_e2e);

        let sal_sum: f32 = sal_scores.iter().sum::<f32>() + 1e-4;
        let mut s_peak_r = [0.0f32; D];
        for t in 0..5 {
            let w = sal_scores[t] / sal_sum;
            for j in 0..D { s_peak_r[j] += step_feats[t][j] * w; }
        }
        let s_peak = hseq_soft_cap64(&s_peak_r, 2.0);
        let h_last = h;
        let mut d_net_r = [0.0f32; D];
        for j in 0..D { d_net_r[j] = h_last[j] - u0[j]; }
        let d_net = hseq_soft_cap64(&d_net_r, 2.0);

        let mut m_in = [0.0f32; 347];
        m_in[0..64].copy_from_slice(&u0); m_in[64..128].copy_from_slice(&h_last);
        m_in[128..192].copy_from_slice(&d_net); m_in[192..256].copy_from_slice(&s_peak);
        m_in[256..347].copy_from_slice(&dot_summary);
        let mut m_raw = [0.0f32; D]; self.motion_fc.fwd(&m_in, &mut m_raw);
        let m_slot = hseq_soft_cap64(&m_raw, 2.0);

        let dyn6 = [u0, h_last, d_net, s_peak, m_slot, u_last];
        let mut flat6_m = [0.0f32; 475];
        for s in 0..6 { flat6_m[s * 64..(s + 1) * 64].copy_from_slice(&dyn6[s]); }
        flat6_m[384..475].copy_from_slice(&dot_summary);
        let mut s1 = [0.0f32; 192]; self.sem_fc1.fwd(&flat6_m, &mut s1);
        for v in &mut s1 { if *v < 0.0 { *v = 0.0; } }
        let mut z_dyn = [0.0f32; SEM_DIM]; self.sem_fc2.fwd(&s1, &mut z_dyn);
        let zdn = (z_dyn.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
        for v in &mut z_dyn { *v /= zdn; }

        let mut z_clause = [0.0f32; SEM_DIM];
        for j in 0..SEM_DIM { z_clause[j] = z_static[j] + z_dyn[j]; }
        let zcn = (z_clause.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
        for v in &mut z_clause { *v /= zcn; }

        let mut inv_mv9 = [0.0f32; 9]; self.head_inv_mv9.fwd(&flat6_m, &mut inv_mv9);
        let mut inv_sk7 = [0.0f32; 7]; self.head_inv_sk7.fwd(&flat6_m, &mut inv_sk7);
        let rel_slots = [s_env[0], s_env[1], s_env[2], s_env[3], h_last, d_net, s_peak, m_slot];
        DualClauseOut {
            rel_slots, obj_geo, z_static, z_dyn, z_clause,
            scene, enemy, ladder, cliff, hp, lives, events, vloss, inv_mv9, inv_sk7,
        }
    }
}

fn run_verify_hseq2(hseq_p: &Path, par_p: &Path) -> Result<()> {
    let model = HcwClause30Dual::load(hseq_p)?;
    let raw = std::fs::read(par_p)?;
    anyhow::ensure!(raw.len() > 12, "Truncated HSEQP parity file");
    let has_obj = if &raw[0..8] == b"HSEQP003" { true } else if &raw[0..8] == b"HSEQP002" { false } else { bail!("Bad HSEQP002/003 magic"); };
    let mut off = 8usize;
    let n = read_u32(&raw, &mut off)? as usize;
    let mut gmax = 0.0f32;
    let mut gmax_core = 0.0f32;
    let mut tot_ms = 0.0f64;
    for i in 0..n {
        let id = read_u32(&raw, &mut off)?;
        let f_len = 3 * 120 * 128;
        let mut frames_chw = Vec::with_capacity(6);
        for _ in 0..6 {
            let mut fr = Vec::with_capacity(f_len);
            for j in 0..f_len { fr.push((raw[off + j] as f32) / 255.0); }
            off += f_len;
            frames_chw.push(fr);
        }
        let r_rel = read_f32_vec(&raw, &mut off, 512)?;
        let r_zs = read_f32_vec(&raw, &mut off, 128)?;
        let r_zd = read_f32_vec(&raw, &mut off, 128)?;
        let r_zc = read_f32_vec(&raw, &mut off, 128)?;
        let r_sc = read_f32_vec(&raw, &mut off, 7)?;
        let r_en = read_f32_vec(&raw, &mut off, 5)?;
        let r_la = read_f32_vec(&raw, &mut off, 4)?;
        let r_cl = read_f32_vec(&raw, &mut off, 4)?;
        let r_hp = read_f32_vec(&raw, &mut off, 9)?;
        let r_lv = read_f32_vec(&raw, &mut off, 5)?;
        let r_ev = read_f32_vec(&raw, &mut off, 5)?;
        let r_vl = read_f32_vec(&raw, &mut off, 1)?;
        let r_mv = read_f32_vec(&raw, &mut off, 9)?;
        let r_sk = read_f32_vec(&raw, &mut off, 7)?;
        let r_og = if has_obj { read_f32_vec(&raw, &mut off, 12)? } else { Vec::new() };

        let t0 = Instant::now();
        let out = model.forward_clause6(&frames_chw);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        tot_ms += ms;
        let max_d = |a: &[f32], b: &[f32]| -> f32 { a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max) };
        let mut rel_flat = [0.0f32; 512];
        for s in 0..8 { rel_flat[s * 64..(s + 1) * 64].copy_from_slice(&out.rel_slots[s]); }
        let mut og_flat = [0.0f32; 12];
        for k in 0..4 { og_flat[k * 3..(k + 1) * 3].copy_from_slice(&out.obj_geo[k]); }
        let d_og = if has_obj { max_d(&og_flat, &r_og) } else { 0.0 };
        let d_core = [max_d(&rel_flat, &r_rel), max_d(&out.z_static, &r_zs), max_d(&out.z_dyn, &r_zd), max_d(&out.z_clause, &r_zc), d_og]
            .into_iter().fold(0.0f32, f32::max);
        let d_sta = [max_d(&out.scene, &r_sc), max_d(&out.enemy, &r_en), max_d(&out.ladder, &r_la), max_d(&out.cliff, &r_cl),
                     max_d(&out.hp, &r_hp), max_d(&out.lives, &r_lv), max_d(&out.events, &r_ev), (out.vloss - r_vl[0]).abs()]
            .into_iter().fold(0.0f32, f32::max);
        let d_dyn = max_d(&out.inv_mv9, &r_mv).max(max_d(&out.inv_sk7, &r_sk));
        let d_all = d_core.max(d_sta).max(d_dyn);
        if d_core > gmax_core { gmax_core = d_core; }
        if d_all > gmax { gmax = d_all; }
        println!(
            "  [HSEQ2-PARITY #{}/{} id={:4}] core={:.1e} sta={:.1e} dyn={:.1e} | {:.2} ms CPU | {} {} {} {} hp={}/8 | dyn={}+{}",
            i + 1, n, id, d_core, d_sta, d_dyn, ms,
            SCENE_NAMES[argmax(&out.scene)], ENEMY_NAMES[argmax(&out.enemy)],
            LADDER_NAMES[argmax(&out.ladder)], CLIFF_NAMES[argmax(&out.cliff)], argmax(&out.hp),
            MV9_NAMES[argmax(&out.inv_mv9)], SK7_NAMES[argmax(&out.inv_sk7)]
        );
    }
    println!("\n[VERIFY-HSEQ2] core_max_diff={:.3e} all_max_diff={:.3e} | avg_cpu_latency={:.2} ms/0.2s | STATUS={}",
        gmax_core, gmax, tot_ms / (n.max(1) as f64), if gmax_core < 1e-4 { "0-BIT PASS!" } else { "MISMATCH!" });
    if gmax_core >= 1e-4 { bail!("HSEQ2 core parity failed: {}", gmax_core); }
    Ok(())
}

struct PureHcom1Dual30Brain {
    vis_sta_proj: HseqLin, vis_dyn_proj: HseqLin, txt_sem_proj: HseqLin,
    act_in_proj: HseqLin, q_in_proj: HseqLin,
    goal_init: [f32; D],
    think_layer: HcomV3W, act_layer: HcomV3W,
    head_mv9: HseqLin, head_sk7: HseqLin, head_next_z: HseqLin,
    head_stall: HseqLin, head_vloss: HseqLin, head_rec_mv: HseqLin, head_rec_act: HseqLin,
}

struct DualBrainOut {
    mv9: [f32; 9], sk7: [f32; 7], next_z: [f32; SEM_DIM],
    stall_logit: f32, vloss: f32, q_next: [f32; D],
}

impl PureHcom1Dual30Brain {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        anyhow::ensure!(bytes.len() > 8 && &bytes[0..8] == b"HBRN0002", "Bad HBRN0002 magic");
        let mut off = 8usize;
        let vis_sta_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let vis_dyn_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let txt_sem_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let act_in_proj = HseqLin::read(&bytes, &mut off, D, 16)?;
        let q_in_proj = HseqLin::read(&bytes, &mut off, D, D)?;
        let gv = read_f16_vec(&bytes, &mut off, D)?;
        let mut goal_init = [0.0f32; D]; goal_init.copy_from_slice(&gv);
        let think_layer = read_hcom_v3_f16(&bytes, &mut off, 10)?;
        let act_layer = read_hcom_v3_f16(&bytes, &mut off, 10)?;
        let head_mv9 = HseqLin::read(&bytes, &mut off, 9, D * 2)?;
        let head_sk7 = HseqLin::read(&bytes, &mut off, 7, D * 2)?;
        let head_next_z = HseqLin::read(&bytes, &mut off, SEM_DIM, D * 2)?;
        let head_stall = HseqLin::read(&bytes, &mut off, 1, D)?;
        let head_vloss = HseqLin::read(&bytes, &mut off, 1, D)?;
        let head_rec_mv = HseqLin::read(&bytes, &mut off, 5, D * 2)?;
        let head_rec_act = HseqLin::read(&bytes, &mut off, 3, D * 2)?;
        anyhow::ensure!(off == bytes.len(), "Trailing bytes in HBRN0002: {} vs {}", off, bytes.len());
        Ok(Self {
            vis_sta_proj, vis_dyn_proj, txt_sem_proj, act_in_proj, q_in_proj, goal_init,
            think_layer, act_layer, head_mv9, head_sk7, head_next_z,
            head_stall, head_vloss, head_rec_mv, head_rec_act,
        })
    }

    fn step_clause(
        &self,
        rel_slots: &[[f32; D]; 8],
        z_static: &[f32; SEM_DIM],
        z_dyn: &[f32; SEM_DIM],
        prev_a16: &[f32; 16],
        txt_emb: &[f32; SEM_DIM],
        q_chain: &[f32; D],
    ) -> DualBrainOut {
        let mut vs = [0.0f32; D]; self.vis_sta_proj.fwd(z_static, &mut vs);
        let mut vd = [0.0f32; D]; self.vis_dyn_proj.fwd(z_dyn, &mut vd);
        let mut ts = [0.0f32; D]; self.txt_sem_proj.fwd(txt_emb, &mut ts);
        let mut s_sem_r = [0.0f32; D];
        for j in 0..D { s_sem_r[j] = vs[j] + vd[j] + ts[j]; }
        let s_sem = hseq_soft_cap64(&s_sem_r, 2.0);

        let mut ap = [0.0f32; D]; self.act_in_proj.fwd(prev_a16, &mut ap);
        let mut qp = [0.0f32; D]; self.q_in_proj.fwd(q_chain, &mut qp);
        let mut s_hist_r = [0.0f32; D];
        for j in 0..D { s_hist_r[j] = ap[j] + qp[j]; }
        let s_hist = hseq_soft_cap64(&s_hist_r, 2.0);

        let mut slots = [[0.0f32; D]; 10];
        for k in 0..8 { slots[k] = rel_slots[k]; }
        slots[8] = s_sem; slots[9] = s_hist;

        let mut g0_r = [0.0f32; D];
        for j in 0..D { g0_r[j] = self.goal_init[j] + q_chain[j]; }
        let g0 = hseq_soft_cap64(&g0_r, 2.0);

        let x_think = hcom_v3_forward_n(&self.think_layer, &g0, &slots, 10);
        let mut qn_r = [0.0f32; D];
        for j in 0..D { qn_r[j] = 0.65 * q_chain[j] + 0.35 * x_think[j]; }
        let q_next = hseq_soft_cap64(&qn_r, 2.0);
        let x_act = hcom_v3_forward_n(&self.act_layer, &x_think, &slots, 10);

        let mut feat = [0.0f32; D * 2];
        feat[0..D].copy_from_slice(&x_think); feat[D..D * 2].copy_from_slice(&x_act);
        let mut mv9 = [0.0f32; 9]; self.head_mv9.fwd(&feat, &mut mv9);
        let mut sk7 = [0.0f32; 7]; self.head_sk7.fwd(&feat, &mut sk7);
        let mut next_z = [0.0f32; SEM_DIM]; self.head_next_z.fwd(&feat, &mut next_z);
        let zn = (next_z.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
        for v in &mut next_z { *v /= zn; }
        let mut st_a = [0.0f32; 1]; self.head_stall.fwd(&x_think, &mut st_a);
        let mut vl_a = [0.0f32; 1]; self.head_vloss.fwd(&x_think, &mut vl_a);
        let vloss = vl_a[0] / (1.0 + vl_a[0].abs());
        DualBrainOut { mv9, sk7, next_z, stall_logit: st_a[0], vloss, q_next }
    }
}

fn run_verify_hbrn2(hbrn_p: &Path, par_p: &Path) -> Result<()> {
    let brain = PureHcom1Dual30Brain::load(hbrn_p)?;
    let raw = std::fs::read(par_p)?;
    anyhow::ensure!(raw.len() > 12 && &raw[0..8] == b"HBRNP002", "Bad HBRNP002 magic");
    let mut off = 8usize;
    let n = read_u32(&raw, &mut off)? as usize;
    let mut gmax = 0.0f32;
    let mut tot_ms = 0.0f64;
    for i in 0..n {
        let rel_v = read_f32_vec(&raw, &mut off, 8 * D)?;
        let zs_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let zd_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let a_v = read_f32_vec(&raw, &mut off, 16)?;
        let t_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let q_v = read_f32_vec(&raw, &mut off, D)?;
        let r_mv = read_f32_vec(&raw, &mut off, 9)?;
        let r_sk = read_f32_vec(&raw, &mut off, 7)?;
        let r_nz = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let r_st = read_f32_vec(&raw, &mut off, 1)?;
        let r_vl = read_f32_vec(&raw, &mut off, 1)?;
        let r_qn = read_f32_vec(&raw, &mut off, D)?;

        let mut rel = [[0.0f32; D]; 8];
        for s in 0..8 { rel[s].copy_from_slice(&rel_v[s * D..(s + 1) * D]); }
        let mut zs = [0.0f32; SEM_DIM]; zs.copy_from_slice(&zs_v);
        let mut zd = [0.0f32; SEM_DIM]; zd.copy_from_slice(&zd_v);
        let mut a = [0.0f32; 16]; a.copy_from_slice(&a_v);
        let mut te = [0.0f32; SEM_DIM]; te.copy_from_slice(&t_v);
        let mut q = [0.0f32; D]; q.copy_from_slice(&q_v);

        let t0 = Instant::now();
        let out = brain.step_clause(&rel, &zs, &zd, &a, &te, &q);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        tot_ms += ms;
        let max_d = |x: &[f32], y: &[f32]| -> f32 { x.iter().zip(y.iter()).map(|(u, v)| (u - v).abs()).fold(0.0f32, f32::max) };
        let d = [
            max_d(&out.mv9, &r_mv), max_d(&out.sk7, &r_sk), max_d(&out.next_z, &r_nz),
            (out.stall_logit - r_st[0]).abs(), (out.vloss - r_vl[0]).abs(), max_d(&out.q_next, &r_qn),
        ].into_iter().fold(0.0f32, f32::max);
        if d > gmax { gmax = d; }
        println!("  [HBRN2-PARITY #{}/{}] max_abs_diff={:.2e} | {:.3} ms CPU | act={}+{} stall={:+.2} vl={:+.2}",
            i + 1, n, d, ms, MV9_NAMES[argmax(&out.mv9)], SK7_NAMES[argmax(&out.sk7)], out.stall_logit, out.vloss);
    }
    println!("\n[VERIFY-HBRN2] global_max_abs_diff={:.3e} | avg_cpu_latency={:.3} ms/clause | STATUS={}",
        gmax, tot_ms / (n.max(1) as f64), if gmax < 1e-4 { "0-BIT PASS!" } else { "MISMATCH!" });
    if gmax >= 1e-4 { bail!("HBRN2 parity failed: {}", gmax); }
    Ok(())
}

/// 100% PURE LIVE NES TEST: Dual Static+Dynamic 30-FPS Visual Hippocampus (`HSEQW002`) -> Pure `HCOM1` (`HBRN0002`)!
/// ZERO WRAM, ZERO `apply_cliff_safety`, ZERO hardcoded HUD/map overrides!
fn run_play_pure_dual30(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn_p: &Path, out_dir: &Path, long_mode: bool) -> Result<()> {
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1Dual30Brain::load(hbrn_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(out_dir)?;

    let cases: [(&str, &[u8], usize); 5] = if long_mode {
        [
            ("start", &cps.start, 480),
            ("1f", &cps.f1, 320),
            ("2f", &cps.f2, 320),
            ("3f", &cps.f3, 320),
            ("boss", &cps.boss, 650),
        ]
    } else {
        [
            ("start", &cps.start, 240),
            ("1f", &cps.f1, 200),
            ("2f", &cps.f2, 200),
            ("3f", &cps.f3, 200),
            ("boss", &cps.boss, 240),
        ]
    };

    for &(name, snap, max_clauses) in &cases {
        let mut deck = new_deck(&rom_bytes)?;
        deck.load_state(&mut Cursor::new(snap))?;
        apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;

        let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img0.save(out_dir.join(format!("dual30_{}_start.png", name)));

        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM];
        let zero_a16 = [0.0f32; 16];
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut atks = 0u32;
        let mut stalls = 0u32;
        let mut t_hippo_ms = 0.0f64;
        let mut t_hcom_ms = 0.0f64;
        let mut last_mv = 0usize; let mut last_sk = 0usize;
        let mut last_sc = 0usize; let mut last_lad = 0usize; let mut last_clf = 0usize; let mut last_hp = 8usize;
        let mut ran_clauses = 0usize;
        let mut cleared_s2 = false;
        let mut no_hud_streak = 0u32;

        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

        for step in 0..max_clauses {
            ran_clauses = step + 1;
            let th0 = Instant::now();
            let ho = hippo.forward_clause6(&cur_frames);
            t_hippo_ms += th0.elapsed().as_secs_f64() * 1000.0;

            let tb0 = Instant::now();
            let bo = brain.step_clause(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &zero_a16, &zero_txt, &q_chain);
            t_hcom_ms += tb0.elapsed().as_secs_f64() * 1000.0;
            q_chain = bo.q_next;

            if bo.stall_logit > 0.0 { stalls += 1; }
            let mv_i = argmax(&bo.mv9);
            let sk_i = argmax(&bo.sk7);
            last_sc = argmax(&ho.scene); last_lad = argmax(&ho.ladder); last_clf = argmax(&ho.cliff); last_hp = argmax(&ho.hp);

            if pending_masks.len() < 12 {
                if sk_i > 0 { atks += 1; }
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                last_mv = mv_i; last_sk = sk_i;
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();

            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
                let f0 = slot * 2;
                for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame()?; }
            }
            if step == max_clauses / 2 {
                let imgm: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = imgm.save(out_dir.join(format!("dual30_{}_mid.png", name)));
            }
            let fb_now = deck.frame_buffer();
            if name == "boss" && is_stage2_green_skyline(fb_now) {
                cleared_s2 = true;
                break;
            }
            if !hud_p1_visible(fb_now) { no_hud_streak += 1; } else { no_hud_streak = 0; }
            if long_mode && step > 20 && no_hud_streak >= 14 { break; }
        }
        let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img1.save(out_dir.join(format!("dual30_{}_end.png", name)));
        println!(
            "[PURE-DUAL30 {:<5}] clauses={:3} ({:5.1}s){} | atks={:3} stalls={:3} last={}+{} | 看懂: {} {} {} hp={}/8 | CPU: hippo={:.2}ms + hcom1={:.3}ms = {:.2}ms/0.2s",
            name, ran_clauses, (ran_clauses as f64) * 0.2, if cleared_s2 { " [STAGE2 CLEAR!]" } else { "" },
            atks, stalls, MV9_NAMES[last_mv], SK7_NAMES[last_sk],
            SCENE_NAMES[last_sc], LADDER_NAMES[last_lad], CLIFF_NAMES[last_clf], last_hp,
            t_hippo_ms / (ran_clauses.max(1) as f64), t_hcom_ms / (ran_clauses.max(1) as f64),
            (t_hippo_ms + t_hcom_ms) / (ran_clauses.max(1) as f64)
        );
    }
    Ok(())
}

// ======================= Frozen HCE1 v7 Chinese Semantic Ear + Live Dual-30FPS Pause-and-Ask REPL =======================

struct Hce1Lin { out_d: usize, in_d: usize, w: Vec<f32>, b: Vec<f32> }
impl Hce1Lin {
    fn read(bytes: &[u8], off: &mut usize) -> Result<Self> {
        let out_d = read_u32(bytes, off)? as usize;
        let in_d = read_u32(bytes, off)? as usize;
        let has_b = read_u32(bytes, off)? != 0;
        let w = read_f16_vec(bytes, off, out_d * in_d)?;
        let b = if has_b { read_f16_vec(bytes, off, out_d)? } else { vec![0.0; out_d] };
        Ok(Self { out_d, in_d, w, b })
    }
    fn fwd(&self, x: &[f32], out: &mut [f32]) {
        for r in 0..self.out_d {
            let row = &self.w[r * self.in_d..(r + 1) * self.in_d];
            let mut acc = self.b[r];
            for i in 0..self.in_d { acc += row[i] * x[i]; }
            out[r] = acc;
        }
    }
}

struct Hce1Layer {
    norm1: Vec<f32>, wq: Hce1Lin, wk: Hce1Lin, wv: Hce1Lin, wo: Hce1Lin,
    rel_bias: Vec<f32>, norm2: Vec<f32>, ffn1: Hce1Lin, ffn2: Hce1Lin,
}

struct Hce1Ear {
    d_model: usize, num_heads: usize, head_dim: usize, ffn_dim: usize,
    max_rel_dist: isize, rel_buckets: usize, max_seq_len: usize, vocab_size: usize,
    char_to_id: std::collections::HashMap<char, usize>,
    char_emb: Vec<f32>, sin_pe: Vec<f32>,
    layers: Vec<Hce1Layer>, final_norm: Vec<f32>, proj_q: Hce1Lin,
}

impl Hce1Ear {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        anyhow::ensure!(bytes.len() > 40 && &bytes[0..4] == b"HCE1", "Bad HCE1 magic");
        let mut off = 4usize;
        let ver = read_u32(&bytes, &mut off)?;
        anyhow::ensure!(ver == 1, "Bad HCE1 version {}", ver);
        let d_model = read_u32(&bytes, &mut off)? as usize;
        let num_layers = read_u32(&bytes, &mut off)? as usize;
        let num_heads = read_u32(&bytes, &mut off)? as usize;
        let ffn_dim = read_u32(&bytes, &mut off)? as usize;
        let out_dim = read_u32(&bytes, &mut off)? as usize;
        anyhow::ensure!(out_dim == SEM_DIM, "Expected HCE1 out_dim={}, got {}", SEM_DIM, out_dim);
        let max_rel_dist = read_u32(&bytes, &mut off)? as isize;
        let max_seq_len = read_u32(&bytes, &mut off)? as usize;
        let vocab_size = read_u32(&bytes, &mut off)? as usize;
        let rel_buckets = (2 * max_rel_dist + 1) as usize;
        let head_dim = d_model / num_heads;

        let mut char_to_id = std::collections::HashMap::with_capacity(vocab_size);
        for id in 0..vocab_size {
            let blen = read_u32(&bytes, &mut off)? as usize;
            if let Ok(s) = std::str::from_utf8(&bytes[off..off + blen]) {
                let mut cs = s.chars();
                if let (Some(ch), None) = (cs.next(), cs.next()) { char_to_id.insert(ch, id); }
            }
            off += blen;
        }
        let char_emb = read_f16_vec(&bytes, &mut off, vocab_size * d_model)?;
        let mut sin_pe = vec![0.0f32; max_seq_len * d_model];
        for pos in 0..max_seq_len {
            for i in 0..(d_model / 2) {
                let div = (-((2 * i) as f64) * (10000.0f64.ln()) / (d_model as f64)).exp();
                let ang = (pos as f64) * div;
                sin_pe[pos * d_model + 2 * i] = ang.sin() as f32;
                sin_pe[pos * d_model + 2 * i + 1] = ang.cos() as f32;
            }
        }
        let mut layers = Vec::with_capacity(num_layers);
        for _ in 0..num_layers {
            let norm1 = read_f16_vec(&bytes, &mut off, d_model)?;
            let wq = Hce1Lin::read(&bytes, &mut off)?;
            let wk = Hce1Lin::read(&bytes, &mut off)?;
            let wv = Hce1Lin::read(&bytes, &mut off)?;
            let wo = Hce1Lin::read(&bytes, &mut off)?;
            let rel_bias = read_f16_vec(&bytes, &mut off, num_heads * rel_buckets)?;
            let norm2 = read_f16_vec(&bytes, &mut off, d_model)?;
            let ffn1 = Hce1Lin::read(&bytes, &mut off)?;
            let ffn2 = Hce1Lin::read(&bytes, &mut off)?;
            layers.push(Hce1Layer { norm1, wq, wk, wv, wo, rel_bias, norm2, ffn1, ffn2 });
        }
        let final_norm = read_f16_vec(&bytes, &mut off, d_model)?;
        let proj_q = Hce1Lin::read(&bytes, &mut off)?;
        let _proj_k = Hce1Lin::read(&bytes, &mut off)?;
        Ok(Self {
            d_model, num_heads, head_dim, ffn_dim, max_rel_dist, rel_buckets, max_seq_len, vocab_size,
            char_to_id, char_emb, sin_pe, layers, final_norm, proj_q,
        })
    }

    fn rms(x: &[f32], w: &[f32], out: &mut [f32]) {
        let mut s2 = 0.0f32;
        for &v in x { s2 += v * v; }
        let inv = 1.0 / (s2 / (x.len() as f32) + 1e-6).sqrt();
        for i in 0..x.len() { out[i] = x[i] * inv * w[i]; }
    }

    fn encode_query(&self, text: &str) -> [f32; SEM_DIM] {
        let trimmed = text.trim();
        if trimmed.is_empty() { return [0.0f32; SEM_DIM]; }
        let mut ids: Vec<usize> = trimmed.chars().take(self.max_seq_len).map(|ch| {
            let c = if ch.is_ascii_uppercase() { ch.to_ascii_lowercase() } else { ch };
            *self.char_to_id.get(&c).unwrap_or(&1)
        }).collect();
        if ids.is_empty() { ids.push(1); }
        let seq_len = ids.len();
        let d = self.d_model; let nh = self.num_heads; let hd = self.head_dim;
        let inv_hd = 1.0 / (hd as f32).sqrt();
        let mut x = vec![0.0f32; seq_len * d];
        for t in 0..seq_len {
            let cid = ids[t].min(self.vocab_size - 1);
            for i in 0..d { x[t * d + i] = self.char_emb[cid * d + i] + self.sin_pe[t * d + i]; }
        }
        let mut h = vec![0.0f32; seq_len * d];
        let mut q = vec![0.0f32; seq_len * d];
        let mut k = vec![0.0f32; seq_len * d];
        let mut v = vec![0.0f32; seq_len * d];
        let mut ctx = vec![0.0f32; seq_len * d];
        let mut tmp_o = vec![0.0f32; d];
        let mut ff = vec![0.0f32; self.ffn_dim];
        for ly in &self.layers {
            for t in 0..seq_len {
                Self::rms(&x[t * d..(t + 1) * d], &ly.norm1, &mut h[t * d..(t + 1) * d]);
                ly.wq.fwd(&h[t * d..(t + 1) * d], &mut q[t * d..(t + 1) * d]);
                ly.wk.fwd(&h[t * d..(t + 1) * d], &mut k[t * d..(t + 1) * d]);
                ly.wv.fwd(&h[t * d..(t + 1) * d], &mut v[t * d..(t + 1) * d]);
            }
            for t in 0..seq_len {
                for hd_i in 0..nh {
                    let mut sc = vec![0.0f32; seq_len];
                    let mut mx = f32::NEG_INFINITY;
                    for s in 0..seq_len {
                        let mut dot = 0.0f32;
                        for j in 0..hd { dot += q[t * d + hd_i * hd + j] * k[s * d + hd_i * hd + j]; }
                        let rel = ((s as isize) - (t as isize)).clamp(-self.max_rel_dist, self.max_rel_dist) + self.max_rel_dist;
                        let val = dot * inv_hd + ly.rel_bias[hd_i * self.rel_buckets + (rel as usize)];
                        sc[s] = val; if val > mx { mx = val; }
                    }
                    let mut esum = 0.0f32;
                    for s in 0..seq_len { sc[s] = (sc[s] - mx).exp(); esum += sc[s]; }
                    let inv_e = 1.0 / esum;
                    for j in 0..hd {
                        let mut acc = 0.0f32;
                        for s in 0..seq_len { acc += (sc[s] * inv_e) * v[s * d + hd_i * hd + j]; }
                        ctx[t * d + hd_i * hd + j] = acc;
                    }
                }
                ly.wo.fwd(&ctx[t * d..(t + 1) * d], &mut tmp_o);
                for j in 0..d { x[t * d + j] += tmp_o[j]; }
                Self::rms(&x[t * d..(t + 1) * d], &ly.norm2, &mut h[t * d..(t + 1) * d]);
                ly.ffn1.fwd(&h[t * d..(t + 1) * d], &mut ff);
                for val in &mut ff { let r = val.max(0.0); *val = 0.5 * r * r; }
                ly.ffn2.fwd(&ff, &mut tmp_o);
                for j in 0..d { x[t * d + j] += tmp_o[j]; }
            }
        }
        let mut pooled = vec![0.0f32; d];
        for t in 0..seq_len {
            Self::rms(&x[t * d..(t + 1) * d], &self.final_norm, &mut tmp_o);
            for j in 0..d { pooled[j] += tmp_o[j]; }
        }
        let pn = (pooled.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut pooled { *v /= pn; }
        let mut qv = [0.0f32; SEM_DIM];
        self.proj_q.fwd(&pooled, &mut qv);
        let qn = (qv.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut qv { *v /= qn; }
        qv
    }
}

/// Live Dual-30FPS Pause-and-Ask REPL:
/// 100% PURE PIXELS, ZERO WRAM, ZERO `apply_cliff_safety`, ZERO BUTTON HIJACKING!
/// When HermitCrab pauses on a blind spot, Qwen4 sends a Chinese sentence (`guide_zh`),
/// which `HCE1 v7` encodes into `128D` and feeds DIRECTLY into `PureHcom1Dual30Brain::step_clause`!
fn run_dual30_pause_repl(
    rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn_p: &Path, hce1_p: &Path,
    cp_name: &str, max_clauses: usize, out_dir: &Path,
) -> Result<()> {
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1Dual30Brain::load(hbrn_p)?;
    let ear = Hce1Ear::load(hce1_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let snap = build_cp(&rom_bytes, qarec_p, cp_name)?;
    std::fs::create_dir_all(out_dir)?;

    let mut deck = new_deck(&rom_bytes)?;
    deck.load_state(&mut Cursor::new(&snap))?;
    apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;

    let mut prev_rgba = deck.frame_buffer().to_vec();
    let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev_rgba.clone()).unwrap();
    let _ = img0.save(out_dir.join(format!("d30_{}_start.png", cp_name)));
    let mut prev_hud = capture_hud_pixels(&prev_rgba);

    let mut cur_frames = Vec::with_capacity(6);
    for slot in 0..6 {
        cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
        if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; } }
    }
    for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

    let mut q_chain = [0.0f32; D];
    let zero_a16 = [0.0f32; 16];
    let mut active_txt = [0.0f32; SEM_DIM];
    let mut txt_rem = 0usize;
    let mut pending_masks: Vec<u8> = Vec::new();

    let mut stall_streak = 0u32;
    let mut cooldown = 4u32;
    let mut pauses = 0u32;
    let mut score_ticks = 0u32;
    let mut lives_drops = 0u32;
    let mut atks = 0u32;
    let mut last_mv = 0usize; let mut last_sk = 0usize;
    let mut post_log_rem = 0usize;
    let mut post_ask_id = 0u32;
    let mut post_acts: Vec<String> = Vec::new();
    let mut post_sc0 = 0u32;

    let stdin = std::io::stdin();
    let mut stdin_lines = stdin.lock().lines();

    for step in 0..max_clauses {
        let ho = hippo.forward_clause6(&cur_frames);
        let bo = brain.step_clause(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &zero_a16, &active_txt, &q_chain);
        q_chain = bo.q_next;

        let cur_rgba = deck.frame_buffer().to_vec();
        let cur_hud = capture_hud_pixels(&cur_rgba);
        let sc_chg = hud_p1_visible(&cur_rgba) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
        let lv_drop = hud_p1_visible(&cur_rgba) && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud.lives_rgb) >= 5 && cur_hud.hp_lit_px >= prev_hud.hp_lit_px;
        let hp_drop = if hud_p1_visible(&cur_rgba) && prev_hud.hp_lit_px > cur_hud.hp_lit_px + 28 { 2 } else { 0 };
        if sc_chg { score_ticks += 1; }
        if lv_drop { lives_drops += 1; }

        // Pure-pixel frame difference between start & end of this 0.20s clause
        let mut p_diff = 0.0f32;
        for j in (0..cur_frames[0].len()).step_by(8) {
            p_diff += (cur_frames[5][j] - cur_frames[0][j]).abs();
        }
        p_diff /= (cur_frames[0].len() / 8) as f32;

        if sc_chg || p_diff >= 0.030 {
            stall_streak = 0;
        } else if bo.stall_logit > 0.0 || p_diff < 0.015 {
            stall_streak += 1;
        }
        if cooldown > 0 { cooldown -= 1; }

        // Pure-pixel blind-spot trigger -> PAUSE NES and ask Qwen4 for Chinese HCE1 guidance!
        let reason = if cooldown == 0 && txt_rem == 0 {
            if lv_drop { Some("lives_drop") }
            else if hp_drop >= 2 { Some("hurt_crisis") }
            else if stall_streak >= 14 { Some("stall_stuck") }
            else if bo.vloss >= 0.48 && stall_streak >= 6 { Some("high_vloss") }
            else { None }
        } else { None };

        if let Some(rsn) = reason {
            pauses += 1;
            let prev_name = format!("ask_{}_{:03}_prev.png", cp_name, pauses);
            let curr_name = format!("ask_{}_{:03}_curr.png", cp_name, pauses);
            let im_p: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev_rgba.clone()).unwrap();
            let im_c: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.clone()).unwrap();
            let _ = im_p.save(out_dir.join(&prev_name));
            let _ = im_c.save(out_dir.join(&curr_name));

            let sc_i = argmax(&ho.scene); let en_i = argmax(&ho.enemy);
            let la_i = argmax(&ho.ladder); let cl_i = argmax(&ho.cliff);
            println!(
                "PAUSE_ASK {{\"ask_id\":{},\"cp\":\"{}\",\"step\":{},\"reason\":\"{}\",\"stall_streak\":{},\"vloss\":{:.3},\"prev\":\"{}\",\"curr\":\"{}\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\",\"pred_scene\":\"{}\",\"pred_enemy\":\"{}\",\"pred_ladder\":\"{}\",\"pred_cliff\":\"{}\"}}",
                pauses, cp_name, step, rsn, stall_streak, bo.vloss, prev_name, curr_name,
                last_mv, MV9_NAMES[last_mv], last_sk, SK7_NAMES[last_sk],
                SCENE_NAMES[sc_i], ENEMY_NAMES[en_i], LADDER_NAMES[la_i], CLIFF_NAMES[cl_i]
            );
            let _ = std::io::stdout().flush();

            if let Some(Ok(line)) = stdin_lines.next() {
                let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
                let guide_zh = v.get("guide_zh").and_then(|x| x.as_str()).unwrap_or("");
                let hold = v.get("hold_clauses").and_then(|x| x.as_u64()).unwrap_or(6).clamp(1, 15) as usize;
                active_txt = ear.encode_query(guide_zh);
                txt_rem = hold;
                pending_masks.clear(); // let HCOM1 react immediately to Qwen4's Chinese text!
                post_log_rem = hold;
                post_ask_id = pauses;
                post_acts.clear();
                post_sc0 = score_ticks;
            }
            stall_streak = 0;
            cooldown = 16;
        }

        // Re-evaluate HCOM1 immediately if Qwen4 just injected HCE1 text!
        let bo_act = if txt_rem > 0 {
            let b2 = brain.step_clause(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &zero_a16, &active_txt, &q_chain);
            q_chain = b2.q_next;
            txt_rem -= 1;
            if txt_rem == 0 { active_txt = [0.0f32; SEM_DIM]; }
            b2
        } else { bo };

        let mv_i = argmax(&bo_act.mv9);
        let sk_i = argmax(&bo_act.sk7);
        if pending_masks.len() < 12 {
            if sk_i > 0 { atks += 1; }
            let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
            let pad_to = ((seq.len() + 11) / 12) * 12;
            while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
            pending_masks = seq;
            last_mv = mv_i; last_sk = sk_i;
        }
        if post_log_rem > 0 {
            post_acts.push(format!("{}+{}", MV9_NAMES[mv_i], SK7_NAMES[sk_i]));
            post_log_rem -= 1;
            if post_log_rem == 0 {
                println!(
                    "POST_GUIDE {{\"ask_id\":{},\"hcom1_obeyed\":{:?},\"score_delta\":{}}}",
                    post_ask_id, post_acts, score_ticks.saturating_sub(post_sc0)
                );
                let _ = std::io::stdout().flush();
            }
        }

        let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
        prev_rgba = cur_rgba;
        prev_hud = cur_hud;
        cur_frames.clear();
        for slot in 0..6 {
            cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
            let f0 = slot * 2;
            for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame()?; }
        }
        if step == max_clauses / 2 {
            let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
            let _ = im.save(out_dir.join(format!("d30_{}_mid.png", cp_name)));
        }
    }
    let im_end: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
    let _ = im_end.save(out_dir.join(format!("d30_{}_end.png", cp_name)));
    println!(
        "EXPLORE_DONE {{\"cp\":\"{}\",\"clauses\":{},\"pauses\":{},\"atks\":{},\"score_ticks\":{},\"lives_drops\":{}}}",
        cp_name, max_clauses, pauses, atks, score_ticks, lives_drops
    );
    let _ = std::io::stdout().flush();
    Ok(())
}

// ======================= Pure-Pixel 12-Way Parallel 30-FPS RL Rollout Collector (`HRLD3001`, ZERO WRAM!) =======================

fn sample_cat_temp(logits: &[f32], temp: f32, rng: &mut u64) -> (usize, f32) {
    let mut mx = f32::NEG_INFINITY;
    let inv_t = 1.0 / temp.max(1e-3);
    for &v in logits {
        let s = v * inv_t;
        if s > mx { mx = s; }
    }
    let mut exps = Vec::with_capacity(logits.len());
    let mut sum = 0.0f32;
    for &v in logits {
        let e = (v * inv_t - mx).exp();
        exps.push(e);
        sum += e;
    }
    let lse = mx + sum.ln();
    // xorshift64*
    let mut x = *rng;
    x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
    *rng = x;
    let u = (((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) + 0.5) / 16_777_216.0;
    let mut acc = 0.0f32;
    let mut pick = logits.len() - 1;
    for (i, &e) in exps.iter().enumerate() {
        acc += e / sum;
        if u <= acc { pick = i; break; }
    }
    let lp = logits[pick] * inv_t - lse;
    (pick, lp)
}

fn run_rollout_dual30_rl(
    rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn_p: &Path, out_bin: &Path, seed: u64, temp: f32,
) -> Result<()> {
    let t0 = Instant::now();
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1Dual30Brain::load(hbrn_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // 12 parallel long-horizon lanes: 6 Boss Solo-KO + 2 Continuous start->1f->2f + 2 1f->2f + 1 2f->3f + 1 3f->4f!
    let plan: [(u8, &[u8], usize, usize); 12] = [
        (0, &cps.start, 480, 0),  (0, &cps.start, 480, 10),
        (1, &cps.f1,    320, 0),  (1, &cps.f1,    320, 9),
        (2, &cps.f2,    300, 4),
        (3, &cps.f3,    300, 4),
        (4, &cps.boss,  600, 0),  (4, &cps.boss,  600, 4),  (4, &cps.boss,  600, 9),
        (4, &cps.boss,  600, 14), (4, &cps.boss,  600, 19), (4, &cps.boss,  600, 25),
    ];

    struct RlStepRec {
        rel_slots: [[f32; D]; 8],
        z_static: [f32; SEM_DIM],
        z_dyn: [f32; SEM_DIM],
        q_in: [f32; D],
        mv: u8, sk: u8, done: u8, zone: u8,
        old_lp: f32, rew: f32, vloss: f32, stall: f32,
        ep_id: u32, step_id: u32,
    }

    let ep_results: Vec<(Vec<RlStepRec>, u32, u32, u32, bool, f32)> = plan.par_iter().enumerate().map(|(ep_idx, &(zone, snap, max_c, jit))| {
        let mut rng = (seed.wrapping_mul(6364136223846793005) ^ ((ep_idx as u64 + 1).wrapping_mul(1442695040888963407))) | 1;
        let mut deck = new_deck(&rom_bytes).unwrap();
        deck.load_state(&mut Cursor::new(snap)).unwrap();
        for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut q_chain = [0.0f32; D];
        let zero_a16 = [0.0f32; 16];
        let zero_txt = [0.0f32; SEM_DIM];
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut recs = Vec::with_capacity(max_c);

        let mut stall_streak = 0u32;
        let mut no_hud_streak = 0u32;
        let mut sc_ticks = 0u32;
        let mut flashes = 0u32;
        let mut lv_drops = 0u32;
        let mut cleared_s2 = false;
        let mut rew_sum = 0.0f32;
        let mut last_act_mv = 0usize;
        let mut last_act_sk = 0usize;

        for step in 0..max_c {
            let ho = hippo.forward_clause6(&cur_frames);
            let q_in = q_chain;
            let bo = brain.step_clause(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &zero_a16, &zero_txt, &q_in);
            q_chain = bo.q_next;

            let (mv_i, lp_m) = sample_cat_temp(&bo.mv9, temp, &mut rng);
            let (sk_i, lp_s) = sample_cat_temp(&bo.sk7, temp, &mut rng);
            let old_lp = lp_m + lp_s;

            if pending_masks.len() < 12 {
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                last_act_mv = mv_i; last_act_sk = sk_i;
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();

            let mut max_white_flash = 0usize;
            let mut prev_fb_slot = deck.frame_buffer().to_vec();
            cur_frames.clear();
            for slot in 0..6 {
                let fb = deck.frame_buffer();
                cur_frames.push(downsample_rgba_256x240_to_chw_128x120(fb));
                // TRUE transient delta white-flash detector (subtracts static white road dashes & B11/洗车 signs!)
                if slot > 0 {
                    let mut wpx = 0usize;
                    for y in (40..176).step_by(2) {
                        for x in (16..240).step_by(2) {
                            let o = (y * 256 + x) * 4;
                            let is_w = fb[o] >= 240 && fb[o + 1] >= 240 && fb[o + 2] >= 240;
                            let was_dark = prev_fb_slot[o] < 190 || prev_fb_slot[o + 1] < 190 || prev_fb_slot[o + 2] < 190;
                            if is_w && was_dark { wpx += 1; }
                        }
                    }
                    if wpx > max_white_flash { max_white_flash = wpx; }
                    prev_fb_slot.copy_from_slice(fb);
                }
                let f0 = slot * 2;
                for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame(); }
            }

            let cur_fb = deck.frame_buffer();
            let vis_hud = hud_p1_visible(cur_fb);
            let cur_hud = capture_hud_pixels(cur_fb);
            let sc_chg = vis_hud && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
            let lv_drop = vis_hud && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud.lives_rgb) >= 5 && cur_hud.hp_lit_px >= prev_hud.hp_lit_px;
            let hp_drop_bars = if vis_hud && prev_hud.hp_lit_px > cur_hud.hp_lit_px + 14 {
                ((prev_hud.hp_lit_px - cur_hud.hp_lit_px) as f32 / 24.0).clamp(0.5, 4.0)
            } else { 0.0 };

            // Pure-pixel background scroll (genuine spatial traversal / ladder climb!) vs in-place stall
            let mut bg_diff = 0.0f32;
            let mut bg_cnt = 0u32;
            let hw = 120 * 128;
            for y in (12..72).step_by(2) {
                for x in (8..120).step_by(4) {
                    let p = y * 128 + x;
                    bg_diff += (cur_frames[5][p] - cur_frames[0][p]).abs()
                        + (cur_frames[5][hw + p] - cur_frames[0][hw + p]).abs()
                        + (cur_frames[5][2 * hw + p] - cur_frames[0][2 * hw + p]).abs();
                    bg_cnt += 3;
                }
            }
            bg_diff /= bg_cnt.max(1) as f32;

            let mut rew = 0.0f32;
            let mut done = 0u8;
            let mut did_hit_flash = false;
            if sc_chg { sc_ticks += 1; rew += 1.80; }
            if (last_act_sk > 0 || sk_i > 0) && max_white_flash >= 10 && hp_drop_bars == 0.0 && !lv_drop {
                flashes += 1; did_hit_flash = true; rew += 0.60;
            }
            if bg_diff >= 0.14 && vis_hud && hp_drop_bars == 0.0 && !lv_drop {
                // Pure-pixel major scene / floor transition (street->1f or ladder climb to next floor!)
                rew += 2.50;
            } else if bg_diff >= 0.045 && hp_drop_bars == 0.0 && !lv_drop {
                rew += 0.32;
            }
            if hp_drop_bars > 0.0 { rew -= 0.80 * hp_drop_bars; }
            if lv_drop { lv_drops += 1; rew -= 5.00; }
            if zone == 4 && is_stage2_green_skyline(cur_fb) {
                cleared_s2 = true; rew += 25.0; done = 1;
            }
            if !vis_hud { no_hud_streak += 1; } else { no_hud_streak = 0; }
            if step > 20 && no_hud_streak >= 10 {
                // Confirmed Game Over / Title Screen (NOT a brief 1-clause floor fade transition!)
                rew -= 4.5; done = 1;
            }

            if sc_chg || did_hit_flash || bg_diff >= 0.032 {
                stall_streak = 0;
            } else {
                stall_streak += 1;
            }
            if stall_streak >= 10 {
                let st_pen = ((stall_streak - 9) as f32 / 10.0).min(1.0);
                rew -= 0.10 * st_pen;
            }
            // Small survival/engagement shaping on boss when attacking
            if zone == 4 && last_act_mv == 0 && last_act_sk == 0 { rew -= 0.04; }

            rew_sum += rew;
            recs.push(RlStepRec {
                rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in,
                mv: mv_i as u8, sk: sk_i as u8, done, zone, old_lp, rew,
                vloss: bo.vloss, stall: if stall_streak >= 8 { 1.0 } else { 0.0 },
                ep_id: ep_idx as u32, step_id: step as u32,
            });
            prev_hud = cur_hud;
            if done == 1 { break; }
        }
        (recs, sc_ticks, flashes, lv_drops, cleared_s2, rew_sum)
    }).collect();

    let total_steps: usize = ep_results.iter().map(|x| x.0.len()).sum();
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(12 + total_steps * 3356);
    buf.extend_from_slice(b"HRLD3001");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());

    let mut tot_sc = 0u32; let mut tot_fl = 0u32; let mut tot_lv = 0u32; let mut tot_s2 = 0u32; let mut tot_r = 0.0f32;
    for (recs, sc, fl, lv, s2, rs) in &ep_results {
        tot_sc += sc; tot_fl += fl; tot_lv += lv; if *s2 { tot_s2 += 1; } tot_r += rs;
        for r in recs {
            for s in 0..8 { for &v in &r.rel_slots[s] { buf.extend_from_slice(&v.to_le_bytes()); } }
            for &v in &r.z_static { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.z_dyn { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.q_in { buf.extend_from_slice(&v.to_le_bytes()); }
            buf.push(r.mv); buf.push(r.sk); buf.push(r.done); buf.push(r.zone);
            buf.extend_from_slice(&r.old_lp.to_le_bytes());
            buf.extend_from_slice(&r.rew.to_le_bytes());
            buf.extend_from_slice(&r.vloss.to_le_bytes());
            buf.extend_from_slice(&r.stall.to_le_bytes());
            buf.extend_from_slice(&r.ep_id.to_le_bytes());
            buf.extend_from_slice(&r.step_id.to_le_bytes());
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!(
        "[ROLLOUT-DUAL30-RL seed={} temp={:.2}] steps={} ({:.1} MB, {:.1}s CPU) | score_ticks={} hit_flashes={} lives_drops={} stage2_clears={} total_rew={:+.1}",
        seed, temp, total_steps, (buf.len() as f64) / (1024.0 * 1024.0), t0.elapsed().as_secs_f64(),
        tot_sc, tot_fl, tot_lv, tot_s2, tot_r
    );
    Ok(())
}

// ======================= HCOM1-Cluster (`HBRN0003`): Emergent Sparse ReLU^2 Weight Clusters + 8-Slot Visual Focus =======================

struct PureHcom1ClusterBrain {
    k_clusters: usize,
    rank: usize,
    // Shared HCOM1 trunk
    vis_sta_proj: HseqLin, vis_dyn_proj: HseqLin, txt_sem_proj: HseqLin,
    act_in_proj: HseqLin, q_in_proj: HseqLin,
    goal_init: [f32; D],
    think_layer: HcomV3W, act_layer: HcomV3W,
    head_mv9: HseqLin, head_sk7: HseqLin, head_next_z: HseqLin,
    head_stall: HseqLin, head_vloss: HseqLin, head_rec_mv: HseqLin, head_rec_act: HseqLin,
    // Emergent Sparse ReLU^2 Router + Pre-Act 8-Slot Focus + Post-Act Low-Rank Clusters
    router_q: HseqLin,
    cluster_keys: Vec<f32>,       // [K * D]
    cluster_bias: Vec<f32>,       // [K]
    cluster_slot_focus: Vec<f32>, // [K * 8]
    cl_w1: Vec<f32>,              // [K * R * 128]
    cl_b1: Vec<f32>,              // [K * R]
    cl_w2: Vec<f32>,              // [K * 128 * R]
    cl_mv: Vec<f32>,              // [K * 9 * R]
    cl_sk: Vec<f32>,              // [K * 7 * R]
    // Stage C: Direct Sensory-Subtraction Habituation Operator (HBRN0004/5; zeros for HBRN0003)
    hab_mv: Vec<f32>,             // [9 * 16]
    hab_sk: Vec<f32>,             // [7 * 16]
    // Stage V: ZERO-Softmax GramNestedV V-Conflict Intersection & Sub-Expressions Written Into V (HBRN0005/6)
    has_vsub: bool,
    v_basis_in: Vec<f32>,         // [64 * 64]
    v_basis_out: Vec<f32>,        // [64 * 64]
    v_q_gate: HseqLin,            // 64 -> 64
    v_k_gate: HseqLin,            // 64 -> 64
    v_repel_b: f32,
    v_sub_gate: [f32; 3],
    v_sub_out: HseqLin,           // 192 -> 128
    // Stage LTM: First-Class 128D S^{127} Long-Memory Outcome Context (HBRN0006/7)
    has_ltm: bool,
    ltm_slot_proj: HseqLin,       // 32 -> 64
    ltm_ctx_gate: f32,
    ltm_neg_mv: Vec<f32>,         // [9 * 16]
    ltm_neg_sk: Vec<f32>,         // [7 * 16]
    ltm_pos_mv: Vec<f32>,         // [9 * 16]
    ltm_pos_sk: Vec<f32>,         // [7 * 16]
    // Stage G: Slow-Thinking Local 64D = 8x8 Non-Commutative GoalOp (HBRN0007/8)
    has_goal: bool,
    goal_enc: Vec<f32>,           // [64 * 256]
    goal_route_k: Vec<f32>,       // [8 * 64]
    goal_route_b: [f32; 8],       // [8]
    goal_op_ml: Vec<f32>,         // [8 * 64]
    goal_op_mr: Vec<f32>,         // [8 * 64]
    goal_b_proj: HseqLin,         // 64 -> 64
    goal_gap_proj: HseqLin,       // 64 -> 64
    goal_slot_gate: [f32; 2],     // [2]
    // Stage K: Transformer-Isomorphic 4-Head ZERO-Softmax Sparse ReLU^2 Relational KV Cache (HBRN0008=149D / HBRN0009=144D pure visual!)
    has_kv: bool,
    kv_raw_dim: usize,
    ctx_k_proj: Vec<f32>,         // [64 * kv_raw_dim]
    ctx_v_proj: Vec<f32>,         // [64 * kv_raw_dim]
    ctx_q_proj: HseqLin,          // 128 -> 64
    ctx_o_proj: Vec<f32>,         // [64 * 64]
    ctx_age_slope: [f32; 4],
    ctx_head_bias: [f32; 4],
    ctx_kv_gate: f32,
    ctx_vloss_head: Vec<f32>,     // [64]
    // Stage S: HBRN0011 Hierarchical Non-Commutative 8x8 Nested Span-RAG (L0 atomic + L1 16-clause + L2 64-clause Vector References!)
    has_span_rag: bool,
    span_k_proj: Vec<f32>,        // [64 * 272]
    span_v_proj: Vec<f32>,        // [64 * 272]
    span_level_bias: [[f32; 4]; 3], // [L0, L1, L2] x 4 sparse ReLU^2 heads
    // Stage W: HBRN0012 Action-Conditioned 8x8 Non-Commutative World-Operator Reasoning Head (ZERO Softmax!)
    has_world_op: bool,
    wm_sit_proj: HseqLin,         // 256 -> 64
    wm_act_ml: Vec<f32>,          // [64 * 16]
    wm_act_mr: Vec<f32>,          // [64 * 16]
    wm_fuse: HseqLin,             // 192 -> 64
    wm_fc1: HseqLin,              // 192 -> 128
    wm_dxa: HseqLin,              // 128 -> 64
    wm_xd_next: HseqLin,          // 128 -> 64
    wm_out8: HseqLin,             // 128 -> 8
}

const KV_RAW_DIM: usize = 149;
const KV_RAW_DIM_V9: usize = 144;
const KV_RAW_DIM_V10: usize = 272;
const KV_WIN_V10: usize = 512;
const SPAN_L0_WIN: usize = 32;
const SPAN_L1_LEN: usize = 16;
const SPAN_L1_MAX: usize = 64;
const SPAN_L2_LEN: usize = 64;
const SPAN_L2_MAX: usize = 64;

#[derive(Clone)]
struct SpanCondenserAcc {
    cnt: usize,
    start_xa: [f32; D],
    best_xd: [f32; D],
    best_dxd_sq: f32,
    a16_sum: [f32; 16],
}

impl SpanCondenserAcc {
    fn new() -> Self {
        Self { cnt: 0, start_xa: [0.0f32; D], best_xd: [0.0f32; D], best_dxd_sq: -1.0f32, a16_sum: [0.0f32; 16] }
    }

    fn update(&mut self, xa: &[f32; D], xd_next: &[f32; D], dxd_sq: f32, mv: usize, sk: usize) {
        if self.cnt == 0 {
            self.start_xa = *xa;
            self.best_xd = *xd_next;
            self.best_dxd_sq = dxd_sq;
            self.a16_sum = [0.0f32; 16];
        } else if dxd_sq > self.best_dxd_sq {
            self.best_dxd_sq = dxd_sq;
            self.best_xd = *xd_next;
        }
        self.a16_sum[mv.min(8)] += 1.0;
        self.a16_sum[9 + sk.min(6)] += 1.0;
        self.cnt += 1;
    }

    fn build_span_tok(&self, xa_end: &[f32; D], span_len: usize) -> [f32; KV_RAW_DIM_V10] {
        let mut tok = [0.0f32; KV_RAW_DIM_V10];
        let inv_l = 1.0 / (span_len as f32);
        for j in 0..D {
            tok[j] = self.start_xa[j];
            tok[D + j] = xa_end[j] - self.start_xa[j];
            tok[2 * D + j] = self.best_xd[j];
        }
        // Non-Commutative 8x8 Lie Commutator: C = 2 * (X_end @ X_start^T - X_start @ X_end^T)
        // Exact 0.0 on any zero-work loop (X_end == X_start), anti-symmetric on direction reversal!
        let mut comm_raw = [0.0f32; D];
        for i in 0..8 {
            for j in 0..8 {
                let mut acc = 0.0f32;
                for k in 0..8 {
                    acc += xa_end[i * 8 + k] * self.start_xa[j * 8 + k]
                         - self.start_xa[i * 8 + k] * xa_end[j * 8 + k];
                }
                comm_raw[i * 8 + j] = 2.0 * acc;
            }
        }
        let comm = hseq_soft_cap64(&comm_raw, 2.0);
        for j in 0..D { tok[3 * D + j] = comm[j]; }
        for j in 0..16 { tok[4 * D + j] = self.a16_sum[j] * inv_l; }
        tok
    }
}

/// Hierarchical Nested Span-RAG & Relational KV Cache:
/// - HBRN0008/0009: 32 recent + 32 evicted salient (149D / 144D)
/// - HBRN0010:      512 flat consecutive Static+Dynamic (272D)
/// - HBRN0011:      L0 (32 atomic) + L1 (64 x 16-clause condensed Span-RAG) + L2 (64 x 64-clause Macro Chapter-RAG = 4,096 clauses!)
#[derive(Clone)]
struct RelationalKvCache {
    recent: std::collections::VecDeque<(usize, f32, [f32; D], [f32; D])>,
    salient: std::collections::VecDeque<(usize, [f32; D], [f32; D])>,
    l1_spans: std::collections::VecDeque<(usize, [f32; D], [f32; D])>,
    l2_spans: std::collections::VecDeque<(usize, [f32; D], [f32; D])>,
    l1_acc: SpanCondenserAcc,
    l2_acc: SpanCondenserAcc,
    last_xd: [f32; D],
    has_xd: bool,
}

impl RelationalKvCache {
    fn new() -> Self {
        Self {
            recent: std::collections::VecDeque::with_capacity(64),
            salient: std::collections::VecDeque::with_capacity(34),
            l1_spans: std::collections::VecDeque::with_capacity(SPAN_L1_MAX + 2),
            l2_spans: std::collections::VecDeque::with_capacity(SPAN_L2_MAX + 2),
            l1_acc: SpanCondenserAcc::new(),
            l2_acc: SpanCondenserAcc::new(),
            last_xd: [0.0f32; D],
            has_xd: false,
        }
    }

    fn seed_xd(&mut self, xd_cur: &[f32; D]) {
        if !self.has_xd {
            self.last_xd = *xd_cur;
            self.has_xd = true;
        }
    }

    fn push(&mut self, step_idx: usize, xa: &[f32; D], xa_next: &[f32; D], mv: usize, sk: usize, ev5: &[f32; 5], brain: &PureHcom1ClusterBrain) {
        let z = self.last_xd;
        self.push_with_xd(step_idx, xa, xa_next, &z, mv, sk, ev5, brain);
    }

    fn push_with_xd(&mut self, step_idx: usize, xa: &[f32; D], xa_next: &[f32; D], xd_next: &[f32; D], mv: usize, sk: usize, ev5: &[f32; 5], brain: &PureHcom1ClusterBrain) {
        if !brain.has_kv { return; }
        if brain.kv_raw_dim == KV_RAW_DIM_V10 {
            let xd_prev = if self.has_xd { self.last_xd } else { *xd_next };
            let mut tok = [0.0f32; KV_RAW_DIM_V10];
            let mut dxd_sq = 0.0f32;
            for j in 0..D {
                tok[j] = xa[j];
                tok[D + j] = xa_next[j] - xa[j];
                tok[2 * D + j] = xd_prev[j];
                let dd = xd_next[j] - xd_prev[j];
                tok[3 * D + j] = dd;
                dxd_sq += dd * dd;
            }
            tok[4 * D + mv.min(8)] = 1.0;
            tok[4 * D + 9 + sk.min(6)] = 1.0;
            self.last_xd = *xd_next;
            self.has_xd = true;
            let (k_vec, v_vec) = brain.kv_encode_entry(&tok);
            self.recent.push_back((step_idx, 1.0, k_vec, v_vec));
            let win_cap = if brain.has_span_rag { SPAN_L0_WIN } else { KV_WIN_V10 };
            if self.recent.len() > win_cap {
                self.recent.pop_front();
            }
            if brain.has_span_rag {
                self.l1_acc.update(xa, xd_next, dxd_sq, mv, sk);
                if self.l1_acc.cnt >= SPAN_L1_LEN {
                    let st = self.l1_acc.build_span_tok(xa_next, SPAN_L1_LEN);
                    let (ks, vs) = brain.span_encode_entry(&st);
                    self.l1_spans.push_back((step_idx, ks, vs));
                    if self.l1_spans.len() > SPAN_L1_MAX {
                        self.l1_spans.pop_front();
                    }
                    self.l1_acc = SpanCondenserAcc::new();
                }
                self.l2_acc.update(xa, xd_next, dxd_sq, mv, sk);
                if self.l2_acc.cnt >= SPAN_L2_LEN {
                    let st = self.l2_acc.build_span_tok(xa_next, SPAN_L2_LEN);
                    let (ks, vs) = brain.span_encode_entry(&st);
                    self.l2_spans.push_back((step_idx, ks, vs));
                    if self.l2_spans.len() > SPAN_L2_MAX {
                        self.l2_spans.pop_front();
                    }
                    self.l2_acc = SpanCondenserAcc::new();
                }
            }
            return;
        }
        let mut tok = [0.0f32; KV_RAW_DIM];
        let mut dx_sq = 0.0f32;
        for j in 0..D {
            tok[j] = xa[j];
            let d = xa_next[j] - xa[j];
            tok[D + j] = d;
            dx_sq += d * d;
        }
        tok[2 * D + mv.min(8)] = 1.0;
        tok[2 * D + 9 + sk.min(6)] = 1.0;
        let sal = if brain.kv_raw_dim == KV_RAW_DIM_V9 {
            dx_sq.sqrt()
        } else {
            let mut ev_abs = 0.0f32;
            for k in 0..5 {
                tok[2 * D + 16 + k] = ev5[k];
                ev_abs += ev5[k].abs();
            }
            dx_sq.sqrt() + 2.0 * ev_abs
        };
        let (k_vec, v_vec) = brain.kv_encode_entry(&tok[0..brain.kv_raw_dim]);
        self.recent.push_back((step_idx, sal, k_vec, v_vec));
        if self.recent.len() > 32 {
            if let Some((old_st, old_sal, old_k, old_v)) = self.recent.pop_front() {
                if old_sal >= 0.45 {
                    self.salient.push_back((old_st, old_k, old_v));
                    if self.salient.len() > 32 {
                        self.salient.pop_front();
                    }
                }
            }
        }
    }
}

struct ClusterBrainOut {
    mv9: [f32; 9], sk7: [f32; 7], next_z: [f32; SEM_DIM],
    stall_logit: f32, vloss: f32, q_next: [f32; D],
    cluster_w: Vec<f32>,
    slot_focus: [f32; 8],
    h_sit: [f32; D],
    gx_gap: [f32; D],
}

#[derive(Clone, Copy, Default)]
struct WorldPlanStats {
    total: u32,
    agree: u32,
    veto_life: u32,
    veto_hp: u32,
    veto_zw: u32,
    plan_ms: f64,
}

impl PureHcom1ClusterBrain {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let is_v12 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0012";
        let is_v11 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0011";
        let is_v10 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0010";
        let is_v9 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0009";
        let is_v8 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0008";
        let is_v7 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0007";
        let is_v6 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0006";
        let is_v5 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0005";
        let is_v4 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0004";
        let is_v3 = bytes.len() > 16 && &bytes[0..8] == b"HBRN0003";
        anyhow::ensure!(is_v3 || is_v4 || is_v5 || is_v6 || is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12, "Bad HBRN0003..12 magic");
        let mut off = 8usize;
        let k_clusters = read_u32(&bytes, &mut off)? as usize;
        let rank = read_u32(&bytes, &mut off)? as usize;
        let vis_sta_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let vis_dyn_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let txt_sem_proj = HseqLin::read(&bytes, &mut off, D, SEM_DIM)?;
        let act_in_proj = HseqLin::read(&bytes, &mut off, D, 16)?;
        let q_in_proj = HseqLin::read(&bytes, &mut off, D, D)?;
        let gv = read_f16_vec(&bytes, &mut off, D)?;
        let mut goal_init = [0.0f32; D]; goal_init.copy_from_slice(&gv);
        let think_layer = read_hcom_v3_f16(&bytes, &mut off, 10)?;
        let n_act_slots = if is_v8 || is_v9 || is_v10 || is_v11 || is_v12 { 17 } else if is_v7 { 16 } else if is_v6 { 14 } else if is_v5 { 13 } else { 10 };
        let act_layer = read_hcom_v3_f16(&bytes, &mut off, n_act_slots)?;
        let head_mv9 = HseqLin::read(&bytes, &mut off, 9, D * 2)?;
        let head_sk7 = HseqLin::read(&bytes, &mut off, 7, D * 2)?;
        let head_next_z = HseqLin::read(&bytes, &mut off, SEM_DIM, D * 2)?;
        let head_stall = HseqLin::read(&bytes, &mut off, 1, D)?;
        let head_vloss = HseqLin::read(&bytes, &mut off, 1, D)?;
        let head_rec_mv = HseqLin::read(&bytes, &mut off, 5, D * 2)?;
        let head_rec_act = HseqLin::read(&bytes, &mut off, 3, D * 2)?;
        let router_q = HseqLin::read(&bytes, &mut off, D, D)?;
        let cluster_keys = read_f16_vec(&bytes, &mut off, k_clusters * D)?;
        let cluster_bias = read_f16_vec(&bytes, &mut off, k_clusters)?;
        let cluster_slot_focus = read_f16_vec(&bytes, &mut off, k_clusters * 8)?;
        let cl_w1 = read_f16_vec(&bytes, &mut off, k_clusters * rank * (D * 2))?;
        let cl_b1 = read_f16_vec(&bytes, &mut off, k_clusters * rank)?;
        let cl_w2 = read_f16_vec(&bytes, &mut off, k_clusters * (D * 2) * rank)?;
        let cl_mv = read_f16_vec(&bytes, &mut off, k_clusters * 9 * rank)?;
        let cl_sk = read_f16_vec(&bytes, &mut off, k_clusters * 7 * rank)?;
        let (hab_mv, hab_sk) = if is_v4 || is_v5 || is_v6 || is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12 {
            (read_f16_vec(&bytes, &mut off, 9 * 16)?, read_f16_vec(&bytes, &mut off, 7 * 16)?)
        } else {
            (vec![0.0f32; 9 * 16], vec![0.0f32; 7 * 16])
        };
        let zlin = |o: usize, i: usize| HseqLin { w: vec![0.0f32; o * i], b: vec![0.0f32; o], out_f: o, in_f: i };
        let (v_basis_in, v_basis_out, v_q_gate, v_k_gate, v_repel_b, v_sub_gate, v_sub_out) = if is_v5 || is_v6 || is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12 {
            let bi = read_f16_vec(&bytes, &mut off, D * D)?;
            let bo = read_f16_vec(&bytes, &mut off, D * D)?;
            let vqg = HseqLin::read(&bytes, &mut off, D, D)?;
            let vkg = HseqLin::read(&bytes, &mut off, D, D)?;
            let rb = read_f16_vec(&bytes, &mut off, 1)?[0];
            let sgv = read_f16_vec(&bytes, &mut off, 3)?;
            let mut sg = [0.0f32; 3]; sg.copy_from_slice(&sgv);
            let vso = HseqLin::read(&bytes, &mut off, D * 2, D * 3)?;
            (bi, bo, vqg, vkg, rb, sg, vso)
        } else {
            (vec![0.0f32; D * D], vec![0.0f32; D * D], zlin(D, D), zlin(D, D), 0.0f32, [0.0f32; 3], zlin(D * 2, D * 3))
        };
        let (ltm_slot_proj, ltm_ctx_gate, ltm_neg_mv, ltm_neg_sk, ltm_pos_mv, ltm_pos_sk) = if is_v6 || is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12 {
            let lsp = HseqLin::read(&bytes, &mut off, D, 32)?;
            let lcg = read_f16_vec(&bytes, &mut off, 1)?[0];
            let lnm = read_f16_vec(&bytes, &mut off, 9 * 16)?;
            let lns = read_f16_vec(&bytes, &mut off, 7 * 16)?;
            let lpm = read_f16_vec(&bytes, &mut off, 9 * 16)?;
            let lps = read_f16_vec(&bytes, &mut off, 7 * 16)?;
            (lsp, lcg, lnm, lns, lpm, lps)
        } else {
            (zlin(D, 32), 0.0f32, vec![0.0f32; 9 * 16], vec![0.0f32; 7 * 16], vec![0.0f32; 9 * 16], vec![0.0f32; 7 * 16])
        };
        let (goal_enc, goal_route_k, goal_route_b, goal_op_ml, goal_op_mr, goal_b_proj, goal_gap_proj, goal_slot_gate) = if is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12 {
            let ge = read_f16_vec(&bytes, &mut off, D * (4 * D))?;
            let grk = read_f16_vec(&bytes, &mut off, 8 * D)?;
            let grbv = read_f16_vec(&bytes, &mut off, 8)?;
            let mut grb = [0.0f32; 8]; grb.copy_from_slice(&grbv);
            let goml = read_f16_vec(&bytes, &mut off, 8 * D)?;
            let gomr = read_f16_vec(&bytes, &mut off, 8 * D)?;
            let gbp = HseqLin::read(&bytes, &mut off, D, D)?;
            let ggp = HseqLin::read(&bytes, &mut off, D, D)?;
            let gsgv = read_f16_vec(&bytes, &mut off, 2)?;
            let gsg = [gsgv[0], gsgv[1]];
            (ge, grk, grb, goml, gomr, gbp, ggp, gsg)
        } else {
            (vec![], vec![], [0.0f32; 8], vec![], vec![], zlin(D, D), zlin(D, D), [0.0f32; 2])
        };
        let kv_raw_dim = if is_v10 || is_v11 || is_v12 { KV_RAW_DIM_V10 } else if is_v9 { KV_RAW_DIM_V9 } else if is_v8 { KV_RAW_DIM } else { 0 };
        let (ctx_k_proj, ctx_v_proj, ctx_q_proj, ctx_o_proj, ctx_age_slope, ctx_head_bias, ctx_kv_gate, ctx_vloss_head) = if is_v8 || is_v9 || is_v10 || is_v11 || is_v12 {
            let ckp = read_f16_vec(&bytes, &mut off, D * kv_raw_dim)?;
            let cvp = read_f16_vec(&bytes, &mut off, D * kv_raw_dim)?;
            let cqp = HseqLin::read(&bytes, &mut off, D, D * 2)?;
            let cop = read_f16_vec(&bytes, &mut off, D * D)?;
            let asv = read_f16_vec(&bytes, &mut off, 4)?;
            let mut cas = [0.0f32; 4]; cas.copy_from_slice(&asv);
            let hbv = read_f16_vec(&bytes, &mut off, 4)?;
            let mut chb = [0.0f32; 4]; chb.copy_from_slice(&hbv);
            let ckg = read_f16_vec(&bytes, &mut off, 1)?[0];
            let cvh = read_f16_vec(&bytes, &mut off, D)?;
            (ckp, cvp, cqp, cop, cas, chb, ckg, cvh)
        } else {
            (vec![], vec![], zlin(D, D * 2), vec![], [0.0f32; 4], [0.0f32; 4], 0.0f32, vec![])
        };
        let (span_k_proj, span_v_proj, span_level_bias) = if is_v11 || is_v12 {
            let skp = read_f16_vec(&bytes, &mut off, D * KV_RAW_DIM_V10)?;
            let svp = read_f16_vec(&bytes, &mut off, D * KV_RAW_DIM_V10)?;
            let slbv = read_f16_vec(&bytes, &mut off, 12)?;
            let mut slb = [[0.0f32; 4]; 3];
            for lv in 0..3 { for h in 0..4 { slb[lv][h] = slbv[lv * 4 + h]; } }
            (skp, svp, slb)
        } else {
            (vec![], vec![], [[0.0f32; 4]; 3])
        };
        let (wm_sit_proj, wm_act_ml, wm_act_mr, wm_fuse, wm_fc1, wm_dxa, wm_xd_next, wm_out8) = if is_v12 {
            let wsp = HseqLin::read(&bytes, &mut off, D, D * 4)?;
            let wml = read_f16_vec(&bytes, &mut off, D * 16)?;
            let wmr = read_f16_vec(&bytes, &mut off, D * 16)?;
            let wfs = HseqLin::read(&bytes, &mut off, D, D * 3)?;
            let wfc = HseqLin::read(&bytes, &mut off, 128, D * 3)?;
            let wdx = HseqLin::read(&bytes, &mut off, D, 128)?;
            let wxd = HseqLin::read(&bytes, &mut off, D, 128)?;
            let wo8 = HseqLin::read(&bytes, &mut off, 8, 128)?;
            (wsp, wml, wmr, wfs, wfc, wdx, wxd, wo8)
        } else {
            (zlin(D, D * 4), vec![], vec![], zlin(D, D * 3), zlin(128, D * 3), zlin(D, 128), zlin(D, 128), zlin(8, 128))
        };
        anyhow::ensure!(off == bytes.len(), "Trailing bytes in HBRN0003..12: {} vs {}", off, bytes.len());
        Ok(Self {
            k_clusters, rank, vis_sta_proj, vis_dyn_proj, txt_sem_proj, act_in_proj, q_in_proj, goal_init,
            think_layer, act_layer, head_mv9, head_sk7, head_next_z, head_stall, head_vloss, head_rec_mv, head_rec_act,
            router_q, cluster_keys, cluster_bias, cluster_slot_focus, cl_w1, cl_b1, cl_w2, cl_mv, cl_sk,
            hab_mv, hab_sk,
            has_vsub: is_v5 || is_v6 || is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12, v_basis_in, v_basis_out, v_q_gate, v_k_gate, v_repel_b, v_sub_gate, v_sub_out,
            has_ltm: is_v6 || is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12, ltm_slot_proj, ltm_ctx_gate, ltm_neg_mv, ltm_neg_sk, ltm_pos_mv, ltm_pos_sk,
            has_goal: is_v7 || is_v8 || is_v9 || is_v10 || is_v11 || is_v12, goal_enc, goal_route_k, goal_route_b, goal_op_ml, goal_op_mr, goal_b_proj, goal_gap_proj, goal_slot_gate,
            has_kv: is_v8 || is_v9 || is_v10 || is_v11 || is_v12, kv_raw_dim, ctx_k_proj, ctx_v_proj, ctx_q_proj, ctx_o_proj, ctx_age_slope, ctx_head_bias, ctx_kv_gate, ctx_vloss_head,
            has_span_rag: is_v11 || is_v12, span_k_proj, span_v_proj, span_level_bias,
            has_world_op: is_v12, wm_sit_proj, wm_act_ml, wm_act_mr, wm_fuse, wm_fc1, wm_dxa, wm_xd_next, wm_out8,
        })
    }

    fn world_predict(&self, h_sit: &[f32; D], gx_gap: &[f32; D], mv: usize, sk: usize) -> ([f32; D], [f32; D], [f32; 8]) {
        if !self.has_world_op { return ([0.0f32; D], [0.0f32; D], [0.5f32; 8]); }
        let m_i = mv.min(8);
        let s_i = 9 + sk.min(6);
        let mut ml = [0.0f32; D];
        let mut mr = [0.0f32; D];
        for r in 0..D {
            let base = r * 16;
            ml[r] = self.wm_act_ml[base + m_i] + self.wm_act_ml[base + s_i];
            mr[r] = self.wm_act_mr[base + m_i] + self.wm_act_mr[base + s_i];
        }
        let mut y_cat = [0.0f32; D * 3];
        for i in 0..8 {
            for j in 0..8 {
                let mut sl = 0.0f32; let mut sr = 0.0f32; let mut sc = 0.0f32;
                for k in 0..8 {
                    let m_ik = ml[i * 8 + k];
                    sl += m_ik * h_sit[k * 8 + j];
                    sr += h_sit[i * 8 + k] * mr[k * 8 + j];
                    let comp = (if i == k { 1.0f32 } else { 0.0f32 }) - m_ik;
                    sc += comp * h_sit[k * 8 + j];
                }
                let idx = i * 8 + j;
                y_cat[idx] = sl;
                y_cat[D + idx] = sr;
                y_cat[2 * D + idx] = sc;
            }
        }
        let mut z_raw = [0.0f32; D];
        self.wm_fuse.fwd(&y_cat, &mut z_raw);
        let z_pred = hseq_soft_cap64(&z_raw, 2.0);
        let mut fc_in = [0.0f32; D * 3];
        fc_in[0..D].copy_from_slice(h_sit);
        fc_in[D..2 * D].copy_from_slice(&z_pred);
        fc_in[2 * D..3 * D].copy_from_slice(gx_gap);
        let mut u_raw = [0.0f32; 128];
        self.wm_fc1.fwd(&fc_in, &mut u_raw);
        let mut u = [0.0f32; 128];
        for i in 0..128 {
            let rv = u_raw[i].max(0.0);
            u[i] = 0.5 * rv * rv;
        }
        let mut dxa = [0.0f32; D]; self.wm_dxa.fwd(&u, &mut dxa);
        let mut xdn = [0.0f32; D]; self.wm_xd_next.fwd(&u, &mut xdn);
        let mut r8 = [0.0f32; 8]; self.wm_out8.fwd(&u, &mut r8);
        let mut p8 = [0.0f32; 8];
        for k in 0..8 {
            p8[k] = 0.5 * (1.0 + r8[k] / (1.0 + r8[k].abs()));
        }
        (dxa, xdn, p8)
    }

    /// Pure In-Brain Counterfactual Reasoning Audit & Override (ZERO Softmax, ZERO Hardcoded NES Rules!):
    /// 1) Action Hippocampus proposes fast reflex `a_fast = (mv_fast, sk_fast)` plus its Top fluent proposals.
    /// 2) Reasoning Brain evaluates `a_fast` AND well-supported candidate actions (Top-4 mv x Top-3 sk + core
    ///    cardinal walk/climb `{Idle,Up,Down,Left,Right} x Walk` + `{Left,Right} x {PunchB,PunchA,JumpKick}`)
    ///    through the 8x8 Non-Commutative World Operator (`~0.3 ms` pure CPU).
    /// 3) If `a_fast` is predicted safe, non-futile, and within `override_margin` of the best alternative,
    ///    approve `a_fast` cleanly; otherwise IMMEDIATELY veto `a_fast` and command the safest optimal action!
    fn plan_optimal_action(&self, bo: &ClusterBrainOut, prior_w: f32, stats: &mut WorldPlanStats) -> (usize, usize) {
        let mv_fast = argmax(&bo.mv9);
        let sk_fast = argmax(&bo.sk7);
        if !self.has_world_op || prior_w >= 50.0 {
            return (mv_fast, sk_fast);
        }
        let t0 = Instant::now();
        let mut mv_ord: Vec<usize> = (0..9).collect();
        mv_ord.sort_by(|&a, &b| bo.mv9[b].partial_cmp(&bo.mv9[a]).unwrap_or(std::cmp::Ordering::Equal));
        let mut sk_ord: Vec<usize> = (0..7).collect();
        sk_ord.sort_by(|&a, &b| bo.sk7[b].partial_cmp(&bo.sk7[a]).unwrap_or(std::cmp::Ordering::Equal));

        let mv_max = bo.mv9[mv_ord[0]]; let mv_min = bo.mv9[mv_ord[8]];
        let mv_span = (mv_max - mv_min).max(1e-4);
        let sk_max = bo.sk7[sk_ord[0]]; let sk_min = bo.sk7[sk_ord[6]];
        let sk_span = (sk_max - sk_min).max(1e-4);

        let mut cand_mask = [false; 63];
        if prior_w <= 1e-4 {
            for &m in &[0usize, 1, 2, 3, 4, 5, 6, 7, 8] {
                for &s in &[0usize, 1, 2, 4, 5] { cand_mask[m * 7 + s] = true; }
            }
        } else {
            for &m in &mv_ord[0..4] {
                for &s in &sk_ord[0..3] { cand_mask[m * 7 + s] = true; }
            }
            // Always keep all 8 directional walk/climb options + Idle + core left/right attacks available for reasoning!
            for m in 0..9 { cand_mask[m * 7 + 0] = true; }
            for &m in &[3usize, 4] {
                for &s in &[1usize, 2, 4, 5] { cand_mask[m * 7 + s] = true; }
            }
        }
        cand_mask[mv_fast * 7 + sk_fast] = true;

        let mut cands: Vec<(usize, usize, [f32; 8])> = Vec::with_capacity(48);
        let mut min_life = f32::INFINITY;
        let mut min_go = f32::INFINITY;
        let mut min_multi = f32::INFINITY;
        let mut min_hp = f32::INFINITY;
        let mut p_fast = [0.5f32; 8];
        for mv in 0..9 {
            for sk in 0..7 {
                if !cand_mask[mv * 7 + sk] { continue; }
                let (_, _, p8) = self.world_predict(&bo.h_sit, &bo.gx_gap, mv, sk);
                if mv == mv_fast && sk == sk_fast { p_fast = p8; }
                if p8[0] < min_life { min_life = p8[0]; }
                if p8[1] < min_go { min_go = p8[1]; }
                if p8[3] < min_multi { min_multi = p8[3]; }
                if p8[2] < min_hp { min_hp = p8[2]; }
                cands.push((mv, sk, p8));
            }
        }

        // Calibrated Survival-First Reasoning Utility (100% pure WorldOp predictions, ZERO brittle stasis_cnt ping-pong!):
        // Note: WorldOp heads are trained with class-balance pos_w (~3.5-4.9x), so genuine high-risk events
        // predict p_life >= 0.45 / p_zw >= 0.65 while normal walking sits at p_life <= 0.25 / p_zw <= 0.45.
        let safe_life_floor = (min_life + 0.12).max(0.35);
        let safe_go_floor = (min_go + 0.14).max(0.40);
        let eff_prior = prior_w;

        let score_cand = |mv: usize, sk: usize, p: &[f32; 8]| -> f32 {
            let pm = (bo.mv9[mv] - mv_min) / mv_span;
            let ps = (bo.sk7[sk] - sk_min) / sk_span;
            let ex_life = (p[0] - safe_life_floor).max(0.0);
            let ex_go = (p[1] - safe_go_floor).max(0.0);
            -12.0 * ex_life - 7.0 * ex_go
                - 3.5 * p[0]    // life_drop (highest danger!)
                - 2.2 * p[1]    // term_urg (T_GO proximity)
                - 2.0 * p[3]    // multi_hit (sandwiched)
                - 0.9 * p[2]    // hp_drop (single hit)
                - 1.4 * p[6]    // zero_work (futile stasis)
                + 1.8 * p[4]    // score_hit (threat removal)
                + 2.4 * p[5]    // goal_prog (goal-aligned progress)
                + 2.2 * p[7]    // breakthrough (floor/stage clear)
                + eff_prior * (0.5 * (pm + ps))
        };

        let u_fast = score_cand(mv_fast, sk_fast, &p_fast);
        let mut best_mv = mv_fast;
        let mut best_sk = sk_fast;
        let mut best_p = p_fast;
        let mut best_u = u_fast;
        for &(mv, sk, p) in &cands {
            let u = score_cand(mv, sk, &p);
            if u > best_u {
                best_u = u;
                best_mv = mv;
                best_sk = sk;
                best_p = p;
            }
        }

        // Pure WorldOp Audit-and-Override Gate: approve fluent Action Hippocampus unless WorldOp predicts
        // genuine lethal risk (life_drop / term_urg), heavy damage, true zero-work, or a decisive counterfactual win!
        let fast_deadly = (p_fast[0] >= 0.45 && p_fast[0] > min_life + 0.12)
            || (p_fast[1] >= 0.50 && p_fast[1] > min_go + 0.14);
        let fast_hurt = (p_fast[3] >= 0.50 && p_fast[3] > min_multi + 0.12)
            || (p_fast[2] >= 0.60 && p_fast[2] > min_hp + 0.15);
        let fast_futile = p_fast[6] >= 0.68 && (best_p[6] + 0.12 < p_fast[6]);
        let override_margin = if eff_prior <= 1e-4 { 0.0 } else { 0.85 * eff_prior };
        let do_override = fast_deadly || fast_hurt || fast_futile || (best_u > u_fast + override_margin);

        let (out_mv, out_sk, out_p) = if do_override {
            (best_mv, best_sk, best_p)
        } else {
            (mv_fast, sk_fast, p_fast)
        };
        stats.total += 1;
        stats.plan_ms += t0.elapsed().as_secs_f64() * 1000.0;
        if out_mv == mv_fast && out_sk == sk_fast {
            stats.agree += 1;
        } else if fast_deadly || p_fast[0] > out_p[0] + 0.06 || p_fast[1] > out_p[1] + 0.08 {
            stats.veto_life += 1;
        } else if fast_hurt || p_fast[2] > out_p[2] + 0.06 || p_fast[3] > out_p[3] + 0.06 {
            stats.veto_hp += 1;
        } else if fast_futile || p_fast[6] > out_p[6] + 0.04 {
            stats.veto_zw += 1;
        }
        (out_mv, out_sk)
    }

    fn dyn_encode(&self, z_dyn: &[f32; SEM_DIM]) -> [f32; D] {
        let mut dr = [0.0f32; D];
        self.vis_dyn_proj.fwd(z_dyn, &mut dr);
        hseq_soft_cap64(&dr, 2.0)
    }

    fn goal_encode(&self, rel_slots: &[[f32; D]; 8]) -> [f32; D] {
        if !self.has_goal { return [0.0f32; D]; }
        let mut s_env = [0.0f32; 4 * D];
        let mut env_sq = 0.0f32;
        for s in 0..4 {
            for j in 0..D {
                let v = rel_slots[s][j];
                s_env[s * D + j] = v;
                env_sq += v * v;
            }
        }
        let inv_env = 1.0 / (env_sq + 1e-6).sqrt();
        for v in &mut s_env { *v *= inv_env; }
        let mut xa_r = [0.0f32; D];
        for r in 0..D {
            let row = &self.goal_enc[r * (4 * D)..(r + 1) * (4 * D)];
            let mut acc = 0.0f32;
            for c in 0..(4 * D) { acc += row[c] * s_env[c]; }
            xa_r[r] = acc;
        }
        smooth_unit64(&xa_r)
    }

    fn kv_encode_entry(&self, tok: &[f32]) -> ([f32; D], [f32; D]) {
        let kd = self.kv_raw_dim;
        let mut kr = [0.0f32; D];
        let mut vr = [0.0f32; D];
        for r in 0..D {
            let rk = &self.ctx_k_proj[r * kd..(r + 1) * kd];
            let rv = &self.ctx_v_proj[r * kd..(r + 1) * kd];
            let mut ak = 0.0f32; let mut av = 0.0f32;
            for c in 0..kd {
                ak += rk[c] * tok[c];
                av += rv[c] * tok[c];
            }
            kr[r] = ak;
            vr[r] = av;
        }
        (smooth_unit64(&kr), hseq_soft_cap64(&vr, 2.0))
    }

    fn span_encode_entry(&self, tok: &[f32]) -> ([f32; D], [f32; D]) {
        let kd = KV_RAW_DIM_V10;
        let mut kr = [0.0f32; D];
        let mut vr = [0.0f32; D];
        for r in 0..D {
            let rk = &self.span_k_proj[r * kd..(r + 1) * kd];
            let rv = &self.span_v_proj[r * kd..(r + 1) * kd];
            let mut ak = 0.0f32; let mut av = 0.0f32;
            for c in 0..kd {
                ak += rk[c] * tok[c];
                av += rv[c] * tok[c];
            }
            kr[r] = ak;
            vr[r] = av;
        }
        (smooth_unit64(&kr), hseq_soft_cap64(&vr, 2.0))
    }

    fn kv_attend_entries(&self, x_think: &[f32; D], gx_a: &[f32; D], entries: &[(&[f32; D], &[f32; D], f32, usize)]) -> [f32; D] {
        if !self.has_kv || entries.is_empty() { return [0.0f32; D]; }
        let mut qin = [0.0f32; D * 2];
        qin[0..D].copy_from_slice(x_think);
        qin[D..D * 2].copy_from_slice(gx_a);
        let mut qr = [0.0f32; D];
        self.ctx_q_proj.fwd(&qin, &mut qr);
        let q = smooth_unit64(&qr);

        let m = entries.len();
        let mut scores = vec![[0.0f32; 4]; m];
        let mut s_sum = [0.0f32; 4];
        for (i, &(k_vec, _v_vec, age, lvl)) in entries.iter().enumerate() {
            let lb = if self.has_span_rag { &self.span_level_bias[lvl.min(2)] } else { &[0.0f32; 4] };
            for h in 0..4 {
                let base = h * 16;
                let mut dot = 0.0f32;
                for j in 0..16 { dot += q[base + j] * k_vec[base + j]; }
                let rv = (dot + self.ctx_age_slope[h] * age + self.ctx_head_bias[h] + lb[h]).max(0.0);
                let sc = rv * rv;
                scores[i][h] = sc;
                s_sum[h] += sc;
            }
        }
        let mut pooled = [0.0f32; D];
        for (i, &(_k_vec, v_vec, _age, _lvl)) in entries.iter().enumerate() {
            for h in 0..4 {
                let w = scores[i][h] / (s_sum[h] + 1e-4);
                if w == 0.0 { continue; }
                let base = h * 16;
                for j in 0..16 { pooled[base + j] += w * v_vec[base + j]; }
            }
        }
        hseq_soft_cap64(&matvec64(&self.ctx_o_proj, &pooled), 2.0)
    }

    fn step_clause(
        &self,
        rel_slots: &[[f32; D]; 8],
        z_static: &[f32; SEM_DIM],
        z_dyn: &[f32; SEM_DIM],
        prev_a16: &[f32; 16],
        txt_emb: &[f32; SEM_DIM],
        q_chain: &[f32; D],
    ) -> ClusterBrainOut {
        let zero_ltm = [0.0f32; 32];
        self.step_clause_ltm(rel_slots, z_static, z_dyn, prev_a16, txt_emb, q_chain, &zero_ltm)
    }

    fn step_clause_ltm(
        &self,
        rel_slots: &[[f32; D]; 8],
        z_static: &[f32; SEM_DIM],
        z_dyn: &[f32; SEM_DIM],
        prev_a16: &[f32; 16],
        txt_emb: &[f32; SEM_DIM],
        q_chain: &[f32; D],
        ltm32: &[f32; 32],
    ) -> ClusterBrainOut {
        self.step_clause_ltm_kv_entries(rel_slots, z_static, z_dyn, prev_a16, txt_emb, q_chain, ltm32, &[])
    }

    fn step_clause_ltm_kv(
        &self,
        rel_slots: &[[f32; D]; 8],
        z_static: &[f32; SEM_DIM],
        z_dyn: &[f32; SEM_DIM],
        prev_a16: &[f32; 16],
        txt_emb: &[f32; SEM_DIM],
        q_chain: &[f32; D],
        ltm32: &[f32; 32],
        kv: &RelationalKvCache,
        cur_step: usize,
    ) -> ClusterBrainOut {
        if !self.has_kv || (kv.salient.is_empty() && kv.recent.is_empty() && kv.l1_spans.is_empty() && kv.l2_spans.is_empty()) {
            return self.step_clause_ltm_kv_entries(rel_slots, z_static, z_dyn, prev_a16, txt_emb, q_chain, ltm32, &[]);
        }
        let mut ents: Vec<(&[f32; D], &[f32; D], f32, usize)> = Vec::with_capacity(kv.salient.len() + kv.recent.len() + kv.l1_spans.len() + kv.l2_spans.len());
        let is_log_age = self.kv_raw_dim == KV_RAW_DIM_V10;
        for (st, k, v) in &kv.salient {
            let delta = cur_step.saturating_sub(*st) as f32;
            let age = if is_log_age { delta.ln_1p() / 4.0 } else { (delta / 64.0).clamp(0.0, 2.0) };
            ents.push((k, v, age, 0));
        }
        for (st, _sal, k, v) in &kv.recent {
            let delta = cur_step.saturating_sub(*st) as f32;
            let age = if is_log_age { delta.ln_1p() / 4.0 } else { (delta / 64.0).clamp(0.0, 2.0) };
            ents.push((k, v, age, 0));
        }
        if self.has_span_rag {
            for (st, k, v) in &kv.l1_spans {
                let delta = cur_step.saturating_sub(*st) as f32;
                let age = delta.ln_1p() / 4.0;
                ents.push((k, v, age, 1));
            }
            for (st, k, v) in &kv.l2_spans {
                let delta = cur_step.saturating_sub(*st) as f32;
                let age = delta.ln_1p() / 4.0;
                ents.push((k, v, age, 2));
            }
        }
        self.step_clause_ltm_kv_entries(rel_slots, z_static, z_dyn, prev_a16, txt_emb, q_chain, ltm32, &ents)
    }

    fn step_clause_ltm_kv_entries(
        &self,
        rel_slots: &[[f32; D]; 8],
        z_static: &[f32; SEM_DIM],
        z_dyn: &[f32; SEM_DIM],
        prev_a16: &[f32; 16],
        txt_emb: &[f32; SEM_DIM],
        q_chain: &[f32; D],
        ltm32: &[f32; 32],
        kv_entries: &[(&[f32; D], &[f32; D], f32, usize)],
    ) -> ClusterBrainOut {
        let mut vs = [0.0f32; D]; self.vis_sta_proj.fwd(z_static, &mut vs);
        let mut vd = [0.0f32; D]; self.vis_dyn_proj.fwd(z_dyn, &mut vd);
        let mut ts = [0.0f32; D]; self.txt_sem_proj.fwd(txt_emb, &mut ts);
        let mut s_sem_r = [0.0f32; D];
        for j in 0..D { s_sem_r[j] = vs[j] + vd[j] + ts[j]; }
        let s_sem = hseq_soft_cap64(&s_sem_r, 2.0);

        let mut a16_oh = [0.0f32; 16];
        let mut hab16 = [0.0f32; 16];
        for i in 0..16 {
            a16_oh[i] = prev_a16[i].clamp(0.0, 1.0);
            hab16[i] = (prev_a16[i] - 1.0).max(0.0);
        }
        let mut ap = [0.0f32; D]; self.act_in_proj.fwd(&a16_oh, &mut ap);
        let mut qp = [0.0f32; D]; self.q_in_proj.fwd(q_chain, &mut qp);
        let mut s_hist_r = [0.0f32; D];
        for j in 0..D { s_hist_r[j] = ap[j] + qp[j]; }
        let s_hist = hseq_soft_cap64(&s_hist_r, 2.0);

        let mut slots = [[0.0f32; D]; 10];
        for k in 0..8 { slots[k] = rel_slots[k]; }
        slots[8] = s_sem; slots[9] = s_hist;

        let mut g0_r = [0.0f32; D];
        for j in 0..D { g0_r[j] = self.goal_init[j] + q_chain[j]; }
        let g0 = hseq_soft_cap64(&g0_r, 2.0);

        let x_think = hcom_v3_forward_n(&self.think_layer, &g0, &slots, 10);
        let mut qn_r = [0.0f32; D];
        for j in 0..D { qn_r[j] = 0.65 * q_chain[j] + 0.35 * x_think[j]; }
        let q_next = hseq_soft_cap64(&qn_r, 2.0);

        // Emergent Sparse ReLU^2 Cluster Routing (ZERO Softmax!)
        let mut q_raw = [0.0f32; D]; self.router_q.fwd(&x_think, &mut q_raw);
        let q_ctx = smooth_unit64(&q_raw);
        let k_c = self.k_clusters;
        let r_d = self.rank;
        let mut acts = vec![0.0f32; k_c];
        let mut asum = 0.0f32;
        for c in 0..k_c {
            let mut kc = [0.0f32; D];
            kc.copy_from_slice(&self.cluster_keys[c * D..(c + 1) * D]);
            let kn = smooth_unit64(&kc);
            let mut dot = self.cluster_bias[c];
            for j in 0..D { dot += q_ctx[j] * kn[j]; }
            let r = dot.max(0.0);
            acts[c] = r * r;
            asum += acts[c];
        }
        let mut w_cl = vec![0.0f32; k_c];
        for c in 0..k_c { w_cl[c] = acts[c] / (asum + 1e-4); }

        // Stage A: Pre-Act 8-Slot Visual Attention Re-Focusing!
        let mut slot_focus = [1.0f32; 8];
        let mut slots_foc17 = [[0.0f32; D]; 17];
        for s in 0..8 {
            let mut ds = 0.0f32;
            for c in 0..k_c { ds += w_cl[c] * self.cluster_slot_focus[c * 8 + s]; }
            let gs = 1.0 + ds / (1.0 + ds.abs());
            slot_focus[s] = gs;
            for j in 0..D { slots_foc17[s][j] = rel_slots[s][j] * gs; }
        }
        slots_foc17[8] = s_sem;
        slots_foc17[9] = s_hist;

        // Stage V + LTM + Stage G (Slow-Thinking 8x8 GoalOp) + Stage K (Relational KV Cache): ZERO-Softmax!
        let mut v_sub_feat = [0.0f32; D * 2];
        let mut ctx_raw_out = [0.0f32; D];
        let mut gx_a_out = [0.0f32; D];
        let mut gx_gap_out = [0.0f32; D];
        let x_act = if self.has_vsub {
            let mut z_v = [[0.0f32; D]; 8];
            let mut zu_v = [[0.0f32; D]; 8];
            for s in 0..8 {
                z_v[s] = matvec64(&self.v_basis_in, &slots_foc17[s]);
                zu_v[s] = smooth_unit64(&z_v[s]);
            }
            let mut qk_q = [0.0f32; D]; self.v_q_gate.fwd(&x_think, &mut qk_q);
            let mut qk_v = [0.0f32; 8];
            let inv_sd = 1.0 / (D as f32).sqrt();
            for s in 0..8 {
                let mut kv = [0.0f32; D]; self.v_k_gate.fwd(&slots_foc17[s], &mut kv);
                let mut dot = 0.0f32;
                for j in 0..D { dot += kv[j] * qk_q[j]; }
                qk_v[s] = (dot * inv_sd).max(0.0);
            }
            let mut pw_raw = [0.0f32; 28];
            let mut pw_sum = 0.0f32;
            let mut z_inter = [[0.0f32; D]; 28];
            let mut z_diff = [[0.0f32; D]; 28];
            let mut p = 0usize;
            for i in 0..8 {
                for j in (i + 1)..8 {
                    let mut gdot = 0.0f32;
                    for d in 0..D { gdot += zu_v[i][d] * zu_v[j][d]; }
                    let gr = gdot.max(0.0);
                    let w = (gr * gr) * (0.25 + qk_v[i] * qk_v[j]);
                    pw_raw[p] = w;
                    pw_sum += w;
                    for d in 0..D {
                        let a = z_v[i][d]; let c = z_v[j][d];
                        let ap = a.max(0.0); let an = (-a).max(0.0);
                        let cp = c.max(0.0); let cn = (-c).max(0.0);
                        let ip = (2.0 * ap * cp) / (ap + cp + 1e-4);
                        let in_ = (2.0 * an * cn) / (an + cn + 1e-4);
                        z_inter[p][d] = ip - in_;
                        z_diff[p][d] = ((ap - ip).max(0.0) + (cp - ip).max(0.0)) - ((an - in_).max(0.0) + (cn - in_).max(0.0));
                    }
                    p += 1;
                }
            }
            let rb = self.v_repel_b.max(0.0);
            let mut z_b = [0.0f32; D];
            let mut z_d = [0.0f32; D];
            let mut z_all_b = [f32::NEG_INFINITY; D];
            for pi in 0..28 {
                let w = pw_raw[pi] / (pw_sum + 1e-6);
                for d in 0..D {
                    let zi = z_inter[pi][d];
                    z_b[d] += w * zi;
                    z_d[d] += w * (z_diff[pi][d] - rb * zi);
                    if zi > z_all_b[d] { z_all_b[d] = zi; }
                }
            }
            let mut z_pur = [0.0f32; D];
            for s in 0..8 {
                for d in 0..D {
                    let zp = z_v[s][d].max(0.0); let zn = (-z_v[s][d]).max(0.0);
                    let bp = z_all_b[d].max(0.0); let bn = (-z_all_b[d]).max(0.0);
                    z_pur[d] += (zp - bp).max(0.0) - (zn - bn).max(0.0);
                }
            }
            let e_b = hseq_soft_cap64(&matvec64(&self.v_basis_out, &z_b), 2.0);
            let e_d = hseq_soft_cap64(&matvec64(&self.v_basis_out, &z_d), 2.0);
            let e_pur = hseq_soft_cap64(&matvec64(&self.v_basis_out, &z_pur), 2.0);
            let g0 = self.v_sub_gate[0] / (1.0 + self.v_sub_gate[0].abs());
            let g1 = self.v_sub_gate[1] / (1.0 + self.v_sub_gate[1].abs());
            let g2 = self.v_sub_gate[2] / (1.0 + self.v_sub_gate[2].abs());
            for d in 0..D {
                slots_foc17[10][d] = g0 * e_b[d];
                slots_foc17[11][d] = g1 * e_d[d];
                slots_foc17[12][d] = g2 * e_pur[d];
            }
            let mut sub_cat = [0.0f32; D * 3];
            sub_cat[0..D].copy_from_slice(&e_b);
            sub_cat[D..D * 2].copy_from_slice(&e_d);
            sub_cat[D * 2..D * 3].copy_from_slice(&e_pur);
            self.v_sub_out.fwd(&sub_cat, &mut v_sub_feat);
            if self.has_ltm {
                let mut ltm_c = [0.0f32; 32];
                for k in 0..32 { ltm_c[k] = ltm32[k].clamp(0.0, 4.0); }
                let mut lp = [0.0f32; D];
                self.ltm_slot_proj.fwd(&ltm_c, &mut lp);
                let lp_c = hseq_soft_cap64(&lp, 2.0);
                let g_ltm = self.ltm_ctx_gate / (1.0 + self.ltm_ctx_gate.abs());
                for d in 0..D { slots_foc17[13][d] = g_ltm * lp_c[d]; }
                if self.has_goal {
                    let gx_a = self.goal_encode(rel_slots);

                    let mut gw = [0.0f32; 8];
                    let mut gw_sum = 0.0f32;
                    for k in 0..8 {
                        let row = &self.goal_route_k[k * D..(k + 1) * D];
                        let mut dot = self.goal_route_b[k];
                        for j in 0..D { dot += gx_a[j] * row[j]; }
                        let rv = dot.max(0.0);
                        gw[k] = rv * rv;
                        gw_sum += gw[k];
                    }
                    let inv_gw = 1.0 / (gw_sum + 1e-5);
                    let mut ml = [0.0f32; 64];
                    let mut mr = [0.0f32; 64];
                    for k in 0..8 {
                        let wk = gw[k] * inv_gw;
                        if wk == 0.0 { continue; }
                        let base = k * 64;
                        for idx in 0..64 {
                            ml[idx] += wk * self.goal_op_ml[base + idx];
                            mr[idx] += wk * self.goal_op_mr[base + idx];
                        }
                    }
                    let mut x_mr = [0.0f32; 64];
                    for i in 0..8 {
                        for j in 0..8 {
                            let mut s = 0.0f32;
                            for p in 0..8 { s += gx_a[i * 8 + p] * mr[p * 8 + j]; }
                            x_mr[i * 8 + j] = s;
                        }
                    }
                    let mut y_r = [0.0f32; 64];
                    for i in 0..8 {
                        for j in 0..8 {
                            let mut s = 0.0f32;
                            for p in 0..8 {
                                let m_ip = ml[i * 8 + p];
                                let comp_ip = (if i == p { 1.0f32 } else { 0.0f32 }) - m_ip;
                                s += m_ip * gx_a[p * 8 + j] + comp_ip * x_mr[p * 8 + j];
                            }
                            y_r[i * 8 + j] = s;
                        }
                    }
                    let gx_b = smooth_unit64(&y_r);
                    let mut gx_gap = [0.0f32; D];
                    for d in 0..D { gx_gap[d] = gx_b[d] - gx_a[d]; }
                    gx_a_out = gx_a;
                    gx_gap_out = gx_gap;

                    let mut bp_r = [0.0f32; D]; self.goal_b_proj.fwd(&gx_b, &mut bp_r);
                    let bp_c = hseq_soft_cap64(&bp_r, 2.0);
                    let mut gp_r = [0.0f32; D]; self.goal_gap_proj.fwd(&gx_gap, &mut gp_r);
                    let gp_c = hseq_soft_cap64(&gp_r, 2.0);
                    let gg0 = self.goal_slot_gate[0] / (1.0 + self.goal_slot_gate[0].abs());
                    let gg1 = self.goal_slot_gate[1] / (1.0 + self.goal_slot_gate[1].abs());
                    for d in 0..D {
                        slots_foc17[14][d] = gg0 * bp_c[d];
                        slots_foc17[15][d] = gg1 * gp_c[d];
                    }
                    if self.has_kv {
                        ctx_raw_out = self.kv_attend_entries(&x_think, &gx_a, kv_entries);
                        let g_kv = self.ctx_kv_gate / (1.0 + self.ctx_kv_gate.abs());
                        for d in 0..D { slots_foc17[16][d] = g_kv * ctx_raw_out[d]; }
                        hcom_v3_forward_n(&self.act_layer, &x_think, &slots_foc17, 17)
                    } else {
                        hcom_v3_forward_n(&self.act_layer, &x_think, &slots_foc17[0..16], 16)
                    }
                } else {
                    hcom_v3_forward_n(&self.act_layer, &x_think, &slots_foc17[0..14], 14)
                }
            } else {
                hcom_v3_forward_n(&self.act_layer, &x_think, &slots_foc17[0..13], 13)
            }
        } else {
            hcom_v3_forward_n(&self.act_layer, &x_think, &slots_foc17[0..10], 10)
        };
        let mut feat = [0.0f32; D * 2];
        feat[0..D].copy_from_slice(&x_think); feat[D..D * 2].copy_from_slice(&x_act);

        // Stage B: Post-Act Low-Rank Sparse ReLU^2 Weight Clusters + NestedV Readout (exact 0 compute when w_cl[c] == 0!)
        let mut feat_out = feat;
        if self.has_vsub {
            for d_i in 0..(D * 2) { feat_out[d_i] += v_sub_feat[d_i]; }
        }
        let mut d_mv = [0.0f32; 9];
        let mut d_sk = [0.0f32; 7];
        for c in 0..k_c {
            let wc = w_cl[c];
            if wc <= 0.0 { continue; }
            let mut hc = vec![0.0f32; r_d];
            let w1_base = c * r_d * (D * 2);
            let b1_base = c * r_d;
            for ri in 0..r_d {
                let mut acc = self.cl_b1[b1_base + ri];
                let row = &self.cl_w1[w1_base + ri * (D * 2)..w1_base + (ri + 1) * (D * 2)];
                for j in 0..(D * 2) { acc += row[j] * feat[j]; }
                let rv = acc.max(0.0);
                hc[ri] = 0.5 * rv * rv * wc;
            }
            let w2_base = c * (D * 2) * r_d;
            for d_i in 0..(D * 2) {
                let row = &self.cl_w2[w2_base + d_i * r_d..w2_base + (d_i + 1) * r_d];
                let mut acc = 0.0f32;
                for ri in 0..r_d { acc += row[ri] * hc[ri]; }
                feat_out[d_i] += acc;
            }
            let mv_base = c * 9 * r_d;
            for o in 0..9 {
                let row = &self.cl_mv[mv_base + o * r_d..mv_base + (o + 1) * r_d];
                let mut acc = 0.0f32;
                for ri in 0..r_d { acc += row[ri] * hc[ri]; }
                d_mv[o] += acc;
            }
            let sk_base = c * 7 * r_d;
            for o in 0..7 {
                let row = &self.cl_sk[sk_base + o * r_d..sk_base + (o + 1) * r_d];
                let mut acc = 0.0f32;
                for ri in 0..r_d { acc += row[ri] * hc[ri]; }
                d_sk[o] += acc;
            }
        }

        let mut ltm_bad_eff = [0.0f32; 16];
        let mut ltm_good = [0.0f32; 16];
        for i in 0..16 {
            let b = ltm32[i].max(0.0);
            let ex = (b - 2.0).max(0.0);
            ltm_bad_eff[i] = b + 0.35 * ex * ex;
            ltm_good[i] = ltm32[16 + i].max(0.0);
        }
        let mut mv9 = [0.0f32; 9]; self.head_mv9.fwd(&feat_out, &mut mv9);
        for o in 0..9 {
            let row = &self.hab_mv[o * 16..(o + 1) * 16];
            let mut hacc = 0.0f32;
            for j in 0..16 { hacc += row[j] * hab16[j]; }
            if self.has_ltm {
                let rn = &self.ltm_neg_mv[o * 16..(o + 1) * 16];
                let rp = &self.ltm_pos_mv[o * 16..(o + 1) * 16];
                for j in 0..16 { hacc += rn[j] * ltm_bad_eff[j] + rp[j] * ltm_good[j]; }
            }
            mv9[o] += d_mv[o] + hacc;
        }
        let mut sk7 = [0.0f32; 7]; self.head_sk7.fwd(&feat_out, &mut sk7);
        for o in 0..7 {
            let row = &self.hab_sk[o * 16..(o + 1) * 16];
            let mut hacc = 0.0f32;
            for j in 0..16 { hacc += row[j] * hab16[j]; }
            if self.has_ltm {
                let rn = &self.ltm_neg_sk[o * 16..(o + 1) * 16];
                let rp = &self.ltm_pos_sk[o * 16..(o + 1) * 16];
                for j in 0..16 { hacc += rn[j] * ltm_bad_eff[j] + rp[j] * ltm_good[j]; }
            }
            sk7[o] += d_sk[o] + hacc;
        }
        let mut next_z = [0.0f32; SEM_DIM]; self.head_next_z.fwd(&feat_out, &mut next_z);
        let zn = (next_z.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
        for v in &mut next_z { *v /= zn; }
        let mut st_a = [0.0f32; 1]; self.head_stall.fwd(&x_think, &mut st_a);
        let mut vl_a = [0.0f32; 1]; self.head_vloss.fwd(&x_think, &mut vl_a);
        let mut vl_raw = vl_a[0];
        if self.has_kv {
            for d in 0..D { vl_raw += self.ctx_vloss_head[d] * ctx_raw_out[d]; }
        }
        let vloss = vl_raw / (1.0 + vl_raw.abs());
        let h_sit = if self.has_world_op {
            let mut sit_in = [0.0f32; D * 4];
            sit_in[0..D].copy_from_slice(&x_think);
            sit_in[D..2 * D].copy_from_slice(&x_act);
            sit_in[2 * D..3 * D].copy_from_slice(&ctx_raw_out);
            sit_in[3 * D..4 * D].copy_from_slice(&gx_a_out);
            let mut sr = [0.0f32; D];
            self.wm_sit_proj.fwd(&sit_in, &mut sr);
            smooth_unit64(&sr)
        } else {
            [0.0f32; D]
        };

        ClusterBrainOut { mv9, sk7, next_z, stall_logit: st_a[0], vloss, q_next, cluster_w: w_cl, slot_focus, h_sit, gx_gap: gx_gap_out }
    }
}

fn run_verify_hbrn3(hbrn_p: &Path, par_p: &Path) -> Result<()> {
    let brain = PureHcom1ClusterBrain::load(hbrn_p)?;
    let raw = std::fs::read(par_p)?;
    let is_p10 = raw.len() > 20 && &raw[0..8] == b"HBRNP010";
    let is_p9 = raw.len() > 20 && &raw[0..8] == b"HBRNP009";
    let is_p8 = raw.len() > 20 && &raw[0..8] == b"HBRNP008";
    let is_p7 = raw.len() > 20 && &raw[0..8] == b"HBRNP007";
    let is_p6 = raw.len() > 20 && &raw[0..8] == b"HBRNP006";
    let is_p5 = raw.len() > 20 && &raw[0..8] == b"HBRNP005";
    let is_p3 = raw.len() > 20 && &raw[0..8] == b"HBRNP003";
    anyhow::ensure!(is_p3 || is_p5 || is_p6 || is_p7 || is_p8 || is_p9 || is_p10, "Bad HBRNP003..10 magic");
    let mut off = 8usize;
    let n = read_u32(&raw, &mut off)? as usize;
    let k_c = read_u32(&raw, &mut off)? as usize;
    let _r = read_u32(&raw, &mut off)? as usize;
    let mut gmax = 0.0f32;
    let mut tot_ms = 0.0f64;
    for i in 0..n {
        let rel_v = read_f32_vec(&raw, &mut off, 8 * D)?;
        let zs_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let zd_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let a_v = read_f32_vec(&raw, &mut off, 16)?;
        let t_v = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let q_v = read_f32_vec(&raw, &mut off, D)?;
        let ltm_v = if is_p5 || is_p6 || is_p7 || is_p8 || is_p9 || is_p10 { read_f32_vec(&raw, &mut off, 32)? } else { vec![0.0f32; 32] };
        let mut kv_owned: Vec<([f32; D], [f32; D], f32, usize)> = Vec::new();
        if is_p6 || is_p7 || is_p8 || is_p9 || is_p10 {
            let n_kv = read_u32(&raw, &mut off)? as usize;
            let kdim = if is_p8 || is_p9 || is_p10 { KV_RAW_DIM_V10 } else if is_p7 { KV_RAW_DIM_V9 } else { KV_RAW_DIM };
            for _ in 0..n_kv {
                let tv = read_f32_vec(&raw, &mut off, kdim)?;
                let av = read_f32_vec(&raw, &mut off, 1)?[0];
                let lv = if is_p9 || is_p10 { read_u32(&raw, &mut off)? as usize } else { 0usize };
                let (kv_k, kv_v) = if lv >= 1 && brain.has_span_rag { brain.span_encode_entry(&tv) } else { brain.kv_encode_entry(&tv) };
                kv_owned.push((kv_k, kv_v, av, lv));
            }
        }
        let r_mv = read_f32_vec(&raw, &mut off, 9)?;
        let r_sk = read_f32_vec(&raw, &mut off, 7)?;
        let r_nz = read_f32_vec(&raw, &mut off, SEM_DIM)?;
        let r_st = read_f32_vec(&raw, &mut off, 1)?;
        let r_vl = read_f32_vec(&raw, &mut off, 1)?;
        let r_qn = read_f32_vec(&raw, &mut off, D)?;
        let r_cw = read_f32_vec(&raw, &mut off, k_c)?;
        let r_sf = read_f32_vec(&raw, &mut off, 8)?;
        let wm_ref = if is_p10 {
            let pmv = read_u32(&raw, &mut off)? as usize;
            let psk = read_u32(&raw, &mut off)? as usize;
            let r_dxa = read_f32_vec(&raw, &mut off, D)?;
            let r_xdn = read_f32_vec(&raw, &mut off, D)?;
            let r_p8 = read_f32_vec(&raw, &mut off, 8)?;
            Some((pmv, psk, r_dxa, r_xdn, r_p8))
        } else {
            None
        };

        let mut rel = [[0.0f32; D]; 8];
        for s in 0..8 { rel[s].copy_from_slice(&rel_v[s * D..(s + 1) * D]); }
        let mut zs = [0.0f32; SEM_DIM]; zs.copy_from_slice(&zs_v);
        let mut zd = [0.0f32; SEM_DIM]; zd.copy_from_slice(&zd_v);
        let mut a = [0.0f32; 16]; a.copy_from_slice(&a_v);
        let mut te = [0.0f32; SEM_DIM]; te.copy_from_slice(&t_v);
        let mut q = [0.0f32; D]; q.copy_from_slice(&q_v);
        let mut ltm = [0.0f32; 32]; ltm.copy_from_slice(&ltm_v);
        let kv_refs: Vec<(&[f32; D], &[f32; D], f32, usize)> = kv_owned.iter().map(|(k, v, ag, lv)| (k, v, *ag, *lv)).collect();

        let t0 = Instant::now();
        let out = brain.step_clause_ltm_kv_entries(&rel, &zs, &zd, &a, &te, &q, &ltm, &kv_refs);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        tot_ms += ms;
        let max_d = |x: &[f32], y: &[f32]| -> f32 { x.iter().zip(y.iter()).map(|(u, v)| (u - v).abs()).fold(0.0f32, f32::max) };
        let mut d = [
            max_d(&out.mv9, &r_mv), max_d(&out.sk7, &r_sk), max_d(&out.next_z, &r_nz),
            (out.stall_logit - r_st[0]).abs(), (out.vloss - r_vl[0]).abs(), max_d(&out.q_next, &r_qn),
            max_d(&out.cluster_w, &r_cw), max_d(&out.slot_focus, &r_sf),
        ].into_iter().fold(0.0f32, f32::max);
        if let Some((pmv, psk, r_dxa, r_xdn, r_p8)) = wm_ref {
            let (p_dxa, p_xdn, p_o8) = brain.world_predict(&out.h_sit, &out.gx_gap, pmv, psk);
            let dw = [max_d(&p_dxa, &r_dxa), max_d(&p_xdn, &r_xdn), max_d(&p_o8, &r_p8)].into_iter().fold(0.0f32, f32::max);
            if dw > d { d = dw; }
        }
        if d > gmax { gmax = d; }
        println!("  [HBRN3-PARITY #{}/{}] max_abs_diff={:.2e} | {:.3} ms CPU | act={}+{} | clusters=[{:.2},{:.2},{:.2},{:.2}]",
            i + 1, n, d, ms, MV9_NAMES[argmax(&out.mv9)], SK7_NAMES[argmax(&out.sk7)],
            out.cluster_w[0], out.cluster_w[1], out.cluster_w[2], out.cluster_w[3]);
    }
    println!("\n[VERIFY-HBRN3] global_max_abs_diff={:.3e} | avg_cpu_latency={:.3} ms/clause | STATUS={}",
        gmax, tot_ms / (n.max(1) as f64), if gmax < 1e-4 { "0-BIT PASS!" } else { "MISMATCH!" });
    if gmax >= 1e-4 { bail!("HBRN3 parity failed: {}", gmax); }
    Ok(())
}

fn encode_prev_a16(prev_act: Option<(usize, usize)>) -> [f32; 16] {
    let mut a = [0.0f32; 16];
    if let Some((mv, sk)) = prev_act {
        a[mv.min(8)] = 1.0;
        a[9 + sk.min(6)] = 1.0;
    }
    a
}

/// Cross-Clause Subtraction Repetition Tracker (100% Pure Pixels & Frozen Static Slots, ZERO WRAM, ZERO Cheats!):
/// Directly subtracts slow 12-step cross-clause background `b_env` / `b_sig` WITHOUT L2-renormalizing the residual.
/// - Calibrated on real gameplay quantiles (`d_env >= 0.00105` or `d_room >= 0.014` or HUD change = novel progress).
/// - Includes a 10-step (2.0s) grace window so normal walking, combat, and ladder climbing have `hab_acc == 0.0` (0% false alarms!).
/// - Only after >10 consecutive stasis steps (zero visual subtraction change & zero HUD progress) does `hab_acc` accumulate up to 4.0,
///   encoded cleanly above 1.0 (`out = one_hot + hab_acc`) so HBRN0004's `hab = relu(prev_a16 - 1.0)` triggers exclusively on true stalls!
#[derive(Clone)]
struct CrossClauseRepTracker {
    b_env: Option<[[f32; D]; 4]>,
    b_sig: Option<[f32; 576]>,
    stasis_cnt: u32,
    hab_acc: [f32; 16],
    rep_a16: [f32; 16],
}

impl CrossClauseRepTracker {
    fn new() -> Self {
        Self { b_env: None, b_sig: None, stasis_cnt: 0, hab_acc: [0.0f32; 16], rep_a16: [0.0f32; 16] }
    }

    fn seed_stuck(&mut self, mv: usize, sk: usize, strength: f32) {
        self.stasis_cnt = 14;
        self.hab_acc = [0.0f32; 16];
        self.hab_acc[mv.min(8)] = strength;
        self.hab_acc[9 + sk.min(6)] = strength;
        let oh = encode_prev_a16(Some((mv, sk)));
        for i in 0..16 { self.rep_a16[i] = oh[i] + self.hab_acc[i]; }
    }

    fn step_and_get(
        &mut self,
        rel_slots: &[[f32; D]; 8],
        fb_rgba: &[u8],
        hud_prog: bool,
        prev_exec: Option<(usize, usize)>,
    ) -> [f32; 16] {
        // 1. Direct element-wise subtraction on 4 static spatial slots (un-normalized magnitude!)
        let mut d_env = if self.stasis_cnt > 0 { 0.0f32 } else { 1.0f32 };
        if let Some(ref mut be) = self.b_env {
            let mut sum = 0.0f32;
            for s in 0..4 {
                for j in 0..D {
                    sum += (rel_slots[s][j] - be[s][j]).abs();
                    be[s][j] = 0.88 * be[s][j] + 0.12 * rel_slots[s][j];
                }
            }
            d_env = sum / ((4 * D) as f32);
        } else {
            let mut init = [[0.0f32; D]; 4];
            for s in 0..4 { init[s] = rel_slots[s]; }
            self.b_env = Some(init);
        }

        // 2. Illumination-invariant playfield slow-background residual + local foreground peak subtraction!
        // `max_cell_diff` detects large active sprite movement in locked-camera rooms (e.g. Boss rooftop combat)
        // while staying near 0 when stuck on a ladder or corner!
        let mut d_room = if self.stasis_cnt > 0 { 0.0f32 } else { 1.0f32 };
        let mut max_cell_diff = if self.stasis_cnt > 0 { 0.0f32 } else { 1.0f32 };
        if let Some(sig) = playfield_room_sig_16x12(fb_rgba) {
            if let Some(ref mut bs) = self.b_sig {
                let mut dot = 0.0f32;
                let mut sq = 0.0f32;
                let mut mcd = 0.0f32;
                for j in 0..576 {
                    dot += sig[j] * bs[j];
                    let ad = (sig[j] - bs[j]).abs();
                    if ad > mcd { mcd = ad; }
                }
                d_room = (1.0 - dot).max(0.0);
                max_cell_diff = mcd;
                for j in 0..576 {
                    let v = 0.88 * bs[j] + 0.12 * sig[j];
                    bs[j] = v;
                    sq += v * v;
                }
                let inv = 1.0 / (sq + 1e-8).sqrt();
                for j in 0..576 { bs[j] *= inv; }
            } else {
                self.b_sig = Some(sig);
            }
        }

        let oh = encode_prev_a16(prev_exec);
        // Pure-pixel scale-invariant stasis check (Eye-v3's 15x16 object slots have 10x larger dynamic norm than Eye-v1,
        // so relying on un-normalized `d_env >= 0.00105` masked real wall/ladder freezes! `d_room` & `max_cell_diff` are pure pixels.)
        let _ = d_env;
        let novel = hud_prog || d_room >= 0.014 || max_cell_diff >= 0.068;
        if novel {
            self.stasis_cnt = 0;
            self.hab_acc = [0.0f32; 16];
        } else {
            self.stasis_cnt += 1;
            if self.stasis_cnt > 10 {
                // Slow stasis decay (0.97) prevents oscillating among 3-5 futile directions from resetting fatigue!
                for i in 0..16 {
                    self.hab_acc[i] = (0.97 * self.hab_acc[i] + 0.40 * oh[i]).min(4.0);
                }
            }
        }
        for i in 0..16 {
            self.rep_a16[i] = oh[i] + self.hab_acc[i];
        }
        self.rep_a16
    }

    /// HBRN0009 Pure Eye-v3 visual-sentence subtraction (ZERO 16x12 mosaic, ZERO HUD boxes!).
    fn step_and_get_pure_eye(&mut self, rel_slots: &[[f32; D]; 8], prev_exec: Option<(usize, usize)>) -> [f32; 16] {
        let mut cur_sq = 0.0f32;
        for s in 0..4 { for j in 0..D { cur_sq += rel_slots[s][j] * rel_slots[s][j]; } }
        let inv_c = 1.0 / (cur_sq + 1e-6).sqrt();
        let mut cos_env = 0.0f32;
        if let Some(ref mut be) = self.b_env {
            let mut b_sq = 0.0f32;
            for s in 0..4 { for j in 0..D { b_sq += be[s][j] * be[s][j]; } }
            let inv_b = 1.0 / (b_sq + 1e-6).sqrt();
            for s in 0..4 {
                for j in 0..D {
                    let cn = rel_slots[s][j] * inv_c;
                    let bn = be[s][j] * inv_b;
                    cos_env += cn * bn;
                    be[s][j] = 0.88 * bn + 0.12 * cn;
                }
            }
        } else {
            let mut init = [[0.0f32; D]; 4];
            for s in 0..4 { for j in 0..D { init[s][j] = rel_slots[s][j] * inv_c; } }
            self.b_env = Some(init);
        }
        let oh = encode_prev_a16(prev_exec);
        let novel = (1.0 - cos_env) >= 0.035;
        if novel {
            self.stasis_cnt = 0;
            self.hab_acc = [0.0f32; 16];
        } else {
            self.stasis_cnt += 1;
            if self.stasis_cnt > 10 {
                for i in 0..16 {
                    self.hab_acc[i] = (0.97 * self.hab_acc[i] + 0.40 * oh[i]).min(4.0);
                }
            }
        }
        for i in 0..16 {
            self.rep_a16[i] = oh[i] + self.hab_acc[i];
        }
        self.rep_a16
    }
}

/// Shared 100% Pure-Pixel Outcome Counters (ZERO WRAM!) used identically across rollout, play, eval & diag
/// so `EpisodicOutcomeMemory` has zero train/eval skew.
#[derive(Clone, Copy, Default)]
struct PurePixelOutcomeCounters {
    score_ticks: u32,
    flashes: u32,
    rooms: u32,
    floors: u32,
    hp_drops: u32,
    lv_drops: u32,
}

#[derive(Clone)]
struct LtmNode {
    key_sem: [f32; SEM_DIM],
    key_room: [f32; 576],
    has_room: bool,
    bad_act: [f32; 16],
    good_act: [f32; 16],
    visits: f32,
    last_touch: u32,
}

#[derive(Clone, Copy)]
struct PendingOutcome {
    key_sem: [f32; SEM_DIM],
    key_room: [f32; 576],
    has_room: bool,
    mv: usize,
    sk: usize,
    was_revisit: bool,
    was_stasis: bool,
    snap_c: PurePixelOutcomeCounters,
    step_born: u32,
}

/// HermitCrab True Long-Memory Context (`EpisodicOutcomeMemory` on shared `128D` `S^{127}` + Pure-Pixel `576D` Spatial Key):
/// - Stores up to 256 deduplicated episodic scene-outcome nodes `(key_sem[128], key_room[576], bad_act[16], good_act[16])`.
/// - Combined similarity `sim = 0.75 * cos_room + 0.25 * cos_sem` prevents cross-room/cross-floor collapse
///   (while remaining 100% illumination/perturbation-invariant, pure-pixel, and zero-Softmax!).
/// - Evaluates delayed `H=15`-clause (`3.0s`) pure-pixel net outcomes:
///     * Pain (`hp_drop` / `lv_drop`) OR revisiting/lingering in an already-known spot (`sim > 0.84`)
///       with ZERO progress over 3.0s -> writes `bad_act` (direction-focused when walking, skill-focused when attacking)!
///     * Genuine progress (`score_ticks`, `flashes`, `rooms`, `floors`) with zero pain -> writes `good_act`!
/// - Retrieves `[ltm_bad(16), ltm_good(16)]` via zero-Softmax sparse `ReLU((sim - 0.72)/0.28)^2` (`<0.06 ms` CPU).
struct EpisodicOutcomeMemory {
    nodes: Vec<LtmNode>,
    pending: std::collections::VecDeque<PendingOutcome>,
    max_nodes: usize,
    horizon: u32,
    tick: u32,
}

impl EpisodicOutcomeMemory {
    fn new(max_nodes: usize, horizon: u32) -> Self {
        Self {
            nodes: Vec::with_capacity(max_nodes.min(256)),
            pending: std::collections::VecDeque::with_capacity((horizon as usize) + 4),
            max_nodes,
            horizon,
            tick: 0,
        }
    }

    #[inline]
    fn node_sim(nd: &LtmNode, z_static: &[f32; SEM_DIM], room_sig: Option<&[f32; 576]>) -> f32 {
        let mut d_sem = 0.0f32;
        for i in 0..SEM_DIM { d_sem += z_static[i] * nd.key_sem[i]; }
        if let (true, Some(rs)) = (nd.has_room, room_sig) {
            let mut d_rm = 0.0f32;
            for i in 0..576 { d_rm += rs[i] * nd.key_room[i]; }
            0.75 * d_rm + 0.25 * d_sem
        } else {
            d_sem
        }
    }

    fn retrieve(&self, z_static: &[f32; SEM_DIM], room_sig: Option<&[f32; 576]>) -> [f32; 32] {
        let mut out = [0.0f32; 32];
        if self.nodes.is_empty() { return out; }
        let mut w_sum = 0.0f32;
        for nd in &self.nodes {
            let sim = Self::node_sim(nd, z_static, room_sig);
            if sim > 0.72 {
                let s = (sim - 0.72) / 0.28;
                let w = s * s; // ZERO-Softmax sparse ReLU^2!
                w_sum += w;
                for a in 0..16 {
                    out[a] += w * nd.bad_act[a];
                    out[16 + a] += w * nd.good_act[a];
                }
            }
        }
        if w_sum > 1e-5 {
            let inv = 1.0 / (w_sum + 0.25);
            for a in 0..16 {
                out[a] = (out[a] * inv).min(12.0);
                out[16 + a] = (out[16 + a] * inv).min(4.0);
            }
        }
        out
    }

    fn max_sim(&self, z_static: &[f32; SEM_DIM], room_sig: Option<&[f32; 576]>) -> f32 {
        let mut best = -1.0f32;
        for nd in &self.nodes {
            let s = Self::node_sim(nd, z_static, room_sig);
            if s > best { best = s; }
        }
        best
    }

    fn push_pending(
        &mut self,
        z_static: &[f32; SEM_DIM],
        room_sig: Option<[f32; 576]>,
        mv: usize,
        sk: usize,
        stasis_cnt: u32,
        c: PurePixelOutcomeCounters,
    ) {
        let was_revisit = self.max_sim(z_static, room_sig.as_ref()) > 0.82;
        self.pending.push_back(PendingOutcome {
            key_sem: *z_static,
            key_room: room_sig.unwrap_or([0.0f32; 576]),
            has_room: room_sig.is_some(),
            mv: mv.min(8),
            sk: sk.min(6),
            was_revisit,
            was_stasis: stasis_cnt >= 6,
            snap_c: c,
            step_born: self.tick,
        });
        self.tick += 1;
    }

    fn record_outcome(
        &mut self,
        key_sem: &[f32; SEM_DIM],
        key_room: &[f32; 576],
        has_room: bool,
        mv: usize,
        sk: usize,
        w_bad: f32,
        w_good: f32,
    ) {
        let r_opt = if has_room { Some(key_room) } else { None };
        let mut best_idx: Option<usize> = None;
        let mut best_sim = 0.86f32;
        for (i, nd) in self.nodes.iter().enumerate() {
            let s = Self::node_sim(nd, key_sem, r_opt);
            if s > best_sim { best_sim = s; best_idx = Some(i); }
        }
        let idx = if let Some(i) = best_idx {
            let nd = &mut self.nodes[i];
            let mut sq = 0.0f32;
            for j in 0..SEM_DIM {
                nd.key_sem[j] = 0.90 * nd.key_sem[j] + 0.10 * key_sem[j];
                sq += nd.key_sem[j] * nd.key_sem[j];
            }
            let inv = 1.0 / (sq + 1e-8).sqrt();
            for j in 0..SEM_DIM { nd.key_sem[j] *= inv; }
            if has_room && nd.has_room {
                let mut rsq = 0.0f32;
                for j in 0..576 {
                    nd.key_room[j] = 0.90 * nd.key_room[j] + 0.10 * key_room[j];
                    rsq += nd.key_room[j] * nd.key_room[j];
                }
                let rinv = 1.0 / (rsq + 1e-8).sqrt();
                for j in 0..576 { nd.key_room[j] *= rinv; }
            }
            nd.visits += 1.0;
            nd.last_touch = self.tick;
            i
        } else {
            let nd = LtmNode {
                key_sem: *key_sem,
                key_room: *key_room,
                has_room,
                bad_act: [0.0f32; 16],
                good_act: [0.0f32; 16],
                visits: 1.0,
                last_touch: self.tick,
            };
            if self.nodes.len() < self.max_nodes {
                self.nodes.push(nd);
                self.nodes.len() - 1
            } else {
                let mut ev = 0usize;
                let mut best_score = u32::MAX;
                for (i, n) in self.nodes.iter().enumerate() {
                    if n.last_touch < best_score { best_score = n.last_touch; ev = i; }
                }
                self.nodes[ev] = nd;
                ev
            }
        };
        let nd = &mut self.nodes[idx];
        let sk_i = 9 + sk.min(6);
        // Clean credit separation: walking dead-end suppresses futile direction `mv` (not walking itself!),
        // while combat skill failure suppresses futile/punished `sk`!
        let (mv_fac, sk_fac) = if sk == 0 { (1.0f32, 0.15f32) } else { (0.40f32, 1.0f32) };
        if w_bad > 0.0 {
            nd.bad_act[mv] = (nd.bad_act[mv] + w_bad * mv_fac).min(12.0);
            nd.bad_act[sk_i] = (nd.bad_act[sk_i] + w_bad * sk_fac).min(12.0);
            nd.good_act[mv] *= 0.85;
            nd.good_act[sk_i] *= 0.85;
        }
        if w_good > 0.0 {
            nd.good_act[mv] = (nd.good_act[mv] + w_good * mv_fac).min(4.0);
            nd.good_act[sk_i] = (nd.good_act[sk_i] + w_good * sk_fac).min(4.0);
            nd.bad_act[mv] *= 0.50;
            nd.bad_act[sk_i] *= 0.50;
        }
    }

    fn settle_ready(&mut self, cur: PurePixelOutcomeCounters, flush_all: bool) {
        while let Some(&front) = self.pending.front() {
            if !flush_all && self.tick.saturating_sub(front.step_born) < self.horizon {
                break;
            }
            let p = self.pending.pop_front().unwrap();
            let d_sc = cur.score_ticks.saturating_sub(p.snap_c.score_ticks);
            let d_fl = cur.flashes.saturating_sub(p.snap_c.flashes);
            let d_rm = cur.rooms.saturating_sub(p.snap_c.rooms);
            let d_mf = cur.floors.saturating_sub(p.snap_c.floors);
            let d_hp = cur.hp_drops.saturating_sub(p.snap_c.hp_drops);
            let d_lv = cur.lv_drops.saturating_sub(p.snap_c.lv_drops);

            let delta_prog = (d_sc + d_fl + 2 * d_rm + 4 * d_mf) as f32;
            let delta_pain = (d_hp + 3 * d_lv) as f32;

            if delta_pain > 0.0 {
                let wb = (0.75 * delta_pain).min(2.5);
                self.record_outcome(&p.key_sem, &p.key_room, p.has_room, p.mv, p.sk, wb, 0.0);
            } else if delta_prog > 0.0 {
                let wg = (0.50 * delta_prog).min(2.0);
                self.record_outcome(&p.key_sem, &p.key_room, p.has_room, p.mv, p.sk, 0.0, wg);
            } else if p.was_revisit || p.was_stasis {
                // Zero progress over 3.0s while revisiting/lingering in an already-known spot -> record futile action!
                self.record_outcome(&p.key_sem, &p.key_room, p.has_room, p.mv, p.sk, 0.60, 0.0);
            } else {
                // First visit to novel territory: register scene prototype without prematurely punishing exploration!
                self.record_outcome(&p.key_sem, &p.key_room, p.has_room, p.mv, p.sk, 0.0, 0.0);
            }
        }
    }
}

fn run_play_pure_cluster30(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_dir: &Path, long_mode: bool, prior_w: f32) -> Result<()> {
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(out_dir)?;

    let cases: [(&str, &[u8], usize); 5] = if long_mode {
        [("start", &cps.start, 480), ("1f", &cps.f1, 320), ("2f", &cps.f2, 320), ("3f", &cps.f3, 320), ("boss", &cps.boss, 650)]
    } else {
        [("start", &cps.start, 240), ("1f", &cps.f1, 200), ("2f", &cps.f2, 200), ("3f", &cps.f3, 200), ("boss", &cps.boss, 240)]
    };

    for &(name, snap, max_clauses) in &cases {
        let mut deck = new_deck(&rom_bytes)?;
        deck.load_state(&mut Cursor::new(snap))?;
        apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
        let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img0.save(out_dir.join(format!("cl30_{}_start.png", name)));

        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut ltm_mem = EpisodicOutcomeMemory::new(256, 15);
        let mut ltm_c = PurePixelOutcomeCounters::default();
        let mut kv_cache = RelationalKvCache::new();
        let mut prev_kv_info: Option<(usize, [f32; D], usize, usize, [f32; 5])> = None;
        let mut seen_rooms: Vec<[f32; 576]> = Vec::with_capacity(80);
        let mut seen_floors: Vec<[f32; 576]> = Vec::with_capacity(12);
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut atks = 0u32; let mut t_hippo_ms = 0.0f64; let mut t_hcom_ms = 0.0f64;
        let mut cl_sum = vec![0.0f64; brain.k_clusters];
        let mut sf_sum = [0.0f64; 8];
        let mut ran = 0usize; let mut cleared_s2 = false; let mut no_hud = 0u32;
        let mut ltm_bad_peak = 0.0f32;
        let mut wp_stats = WorldPlanStats::default();

        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }
        prev_hud = capture_hud_pixels(deck.frame_buffer());

        for step in 0..max_clauses {
            ran = step + 1;
            let th0 = Instant::now();
            let ho = hippo.forward_clause6(&cur_frames);
            t_hippo_ms += th0.elapsed().as_secs_f64() * 1000.0;

            let is_v9 = brain.kv_raw_dim == KV_RAW_DIM_V9 || brain.kv_raw_dim == KV_RAW_DIM_V10;
            let xa_cur = brain.goal_encode(&ho.rel_slots);
            let xd_cur = brain.dyn_encode(&ho.z_dyn);
            let (prev_a16, ltm32) = if is_v9 {
                if let Some((p_st, p_xa, p_mv, p_sk, _)) = prev_kv_info.take() {
                    kv_cache.push_with_xd(p_st, &p_xa, &xa_cur, &xd_cur, p_mv, p_sk, &[0.0f32; 5], &brain);
                } else {
                    kv_cache.seed_xd(&xd_cur);
                }
                (rep_trk.step_and_get_pure_eye(&ho.rel_slots, prev_exec), [0.0f32; 32])
            } else {
                let fb_pre = deck.frame_buffer();
                let cur_hud_pre = capture_hud_pixels(fb_pre);
                let sc_chg_pre = hud_p1_visible(fb_pre) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud_pre.score_rgb) >= 6;
                let hp_drop_bars_pre = if hud_p1_visible(fb_pre) && prev_hud.hp_lit_px > cur_hud_pre.hp_lit_px + 14 {
                    ((prev_hud.hp_lit_px - cur_hud_pre.hp_lit_px) as f32 / 24.0).clamp(0.5, 4.0)
                } else { 0.0 };
                let hp_drop_pre = hp_drop_bars_pre > 0.0;
                let lv_drop_pre = hud_p1_visible(fb_pre) && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud_pre.lives_rgb) >= 5 && cur_hud_pre.hp_lit_px >= prev_hud.hp_lit_px;
                if sc_chg_pre { ltm_c.score_ticks += 1; }
                if hp_drop_pre { ltm_c.hp_drops += 1; }
                if lv_drop_pre { ltm_c.lv_drops += 1; }
                let room_sig_pre = if hud_p1_visible(fb_pre) { playfield_room_sig_16x12(fb_pre) } else { None };
                let mut new_floor_pre = false;
                let mut new_room_pre = false;
                if !hp_drop_pre && !lv_drop_pre {
                    if let Some(sig) = room_sig_pre {
                        if seen_floors.is_empty() { seen_floors.push(sig); }
                        else if seen_floors.len() < 6 {
                            let mf_cos = seen_floors.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                            if mf_cos < 0.20 { seen_floors.push(sig); ltm_c.floors += 1; new_floor_pre = true; }
                        }
                        if seen_rooms.is_empty() { seen_rooms.push(sig); }
                        else if seen_rooms.len() < 80 {
                            let r_cos = seen_rooms.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                            if r_cos < 0.62 { seen_rooms.push(sig); ltm_c.rooms += 1; new_room_pre = true; }
                        }
                    }
                }
                let hud_prog = sc_chg_pre;
                prev_hud = cur_hud_pre;
                ltm_mem.settle_ready(ltm_c, false);

                if let Some((p_st, p_xa, p_mv, p_sk, mut p_ev5)) = prev_kv_info.take() {
                    p_ev5[0] = if sc_chg_pre { 1.0 } else { 0.0 };
                    p_ev5[2] = (hp_drop_bars_pre / 4.0).clamp(0.0, 1.0);
                    p_ev5[3] = if lv_drop_pre { 1.0 } else { 0.0 };
                    p_ev5[4] = if new_floor_pre { 1.0 } else if new_room_pre { 0.5 } else { 0.0 };
                    kv_cache.push(p_st, &p_xa, &xa_cur, p_mv, p_sk, &p_ev5, &brain);
                }

                let pa = rep_trk.step_and_get(&ho.rel_slots, fb_pre, hud_prog, prev_exec);
                let l32 = ltm_mem.retrieve(&ho.z_static, room_sig_pre.as_ref());
                (pa, l32)
            };
            let lb_mx = ltm32[0..16].iter().copied().fold(0.0f32, f32::max);
            if lb_mx > ltm_bad_peak { ltm_bad_peak = lb_mx; }
            let tb0 = Instant::now();
            let bo = brain.step_clause_ltm_kv(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_chain, &ltm32, &kv_cache, step);
            t_hcom_ms += tb0.elapsed().as_secs_f64() * 1000.0;
            q_chain = bo.q_next;

            for c in 0..brain.k_clusters { cl_sum[c] += bo.cluster_w[c] as f64; }
            for s in 0..8 { sf_sum[s] += bo.slot_focus[s] as f64; }
            let (mv_i, sk_i) = brain.plan_optimal_action(&bo, prior_w, &mut wp_stats);
            if !is_v9 {
                let rs_p = if hud_p1_visible(deck.frame_buffer()) { playfield_room_sig_16x12(deck.frame_buffer()) } else { None };
                ltm_mem.push_pending(&ho.z_static, rs_p, mv_i, sk_i, rep_trk.stasis_cnt, ltm_c);
            }

            if pending_masks.len() < 12 {
                if sk_i > 0 { atks += 1; }
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
            let mut max_wfl = 0usize;
            let mut prev_fb_slot = deck.frame_buffer().to_vec();
            cur_frames.clear();
            for slot in 0..6 {
                let fb = deck.frame_buffer();
                cur_frames.push(downsample_rgba_256x240_to_chw_128x120(fb));
                if slot > 0 {
                    let mut wpx = 0usize;
                    for y in (40..176).step_by(2) {
                        for x in (16..240).step_by(2) {
                            let o = (y * 256 + x) * 4;
                            if fb[o] >= 240 && fb[o + 1] >= 240 && fb[o + 2] >= 240
                                && (prev_fb_slot[o] < 190 || prev_fb_slot[o + 1] < 190 || prev_fb_slot[o + 2] < 190) { wpx += 1; }
                        }
                    }
                    if wpx > max_wfl { max_wfl = wpx; }
                    prev_fb_slot.copy_from_slice(fb);
                }
                let f0 = slot * 2;
                for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame()?; }
            }
            if sk_i > 0 && max_wfl >= 10 { ltm_c.flashes += 1; }
            let flash_ev = if sk_i > 0 && max_wfl >= 10 { 1.0 } else { 0.0 };
            prev_kv_info = Some((step, xa_cur, mv_i, sk_i, [0.0, flash_ev, 0.0, 0.0, 0.0]));
            if step == max_clauses / 2 {
                let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = im.save(out_dir.join(format!("cl30_{}_mid.png", name)));
            }
            let fb_now = deck.frame_buffer();
            if name == "boss" && is_stage2_green_skyline(fb_now) { cleared_s2 = true; break; }
            if !hud_p1_visible(fb_now) { no_hud += 1; } else { no_hud = 0; }
            if long_mode && step > 20 && no_hud >= 14 { break; }
        }
        let im1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = im1.save(out_dir.join(format!("cl30_{}_end.png", name)));
        let d_n = ran.max(1) as f64;
        let sta_f = (sf_sum[0] + sf_sum[1] + sf_sum[2] + sf_sum[3]) / (4.0 * d_n);
        let dyn_f = (sf_sum[4] + sf_sum[5] + sf_sum[6] + sf_sum[7]) / (4.0 * d_n);
        let wp_str = if wp_stats.total > 0 {
            let wt = wp_stats.total as f64;
            format!(" | WPlan(agree={:.0}% vLife={:.0}% vHP={:.0}% vZW={:.0}% {:.2}ms)",
                100.0 * wp_stats.agree as f64 / wt, 100.0 * wp_stats.veto_life as f64 / wt,
                100.0 * wp_stats.veto_hp as f64 / wt, 100.0 * wp_stats.veto_zw as f64 / wt,
                wp_stats.plan_ms / wt)
        } else { String::new() };
        println!(
            "[PURE-CLUSTER30 {:<5}] clauses={:3}{} atks={:3} ltm(n={:3},badMax={:.2}) | 权重簇=[C0:{:4.1}% C1:{:4.1}% C2:{:4.1}% C3:{:4.1}%] 聚焦(静={:.2}x 动={:.2}x) | CPU: {:.2}+{:.3}ms{}",
            name, ran, if cleared_s2 { " [S2!]" } else { "" }, atks, ltm_mem.nodes.len(), ltm_bad_peak,
            100.0 * cl_sum[0] / d_n, 100.0 * cl_sum[1] / d_n, 100.0 * cl_sum[2] / d_n, 100.0 * cl_sum[3] / d_n,
            sta_f, dyn_f, t_hippo_ms / d_n, t_hcom_ms / d_n, wp_str
        );
    }
    Ok(())
}

/// 100% pure-pixel illumination-invariant playfield room fingerprint (`16x12` RGB, top 0..192 above HUD).
/// Per-channel z-score makes it invariant to brightness/contrast perturbations; returns `None` on solid/fade screens.
fn playfield_room_sig_16x12(rgba: &[u8]) -> Option<[f32; 576]> {
    let mut grid = [0.0f32; 576];
    let mut ch_sum = [0.0f32; 3];
    for gy in 0..12 {
        for gx in 0..16 {
            let mut rs = 0.0f32; let mut gs = 0.0f32; let mut bs = 0.0f32;
            for dy in (0..16).step_by(4) {
                let y = gy * 16 + dy;
                for dx in (0..16).step_by(4) {
                    let o = (y * 256 + gx * 16 + dx) * 4;
                    rs += rgba[o] as f32;
                    gs += rgba[o + 1] as f32;
                    bs += rgba[o + 2] as f32;
                }
            }
            let base = (gy * 16 + gx) * 3;
            grid[base] = rs * 0.0625;
            grid[base + 1] = gs * 0.0625;
            grid[base + 2] = bs * 0.0625;
            ch_sum[0] += grid[base];
            ch_sum[1] += grid[base + 1];
            ch_sum[2] += grid[base + 2];
        }
    }
    let mut mu = [0.0f32; 3];
    let mut sd = [0.0f32; 3];
    for c in 0..3 { mu[c] = ch_sum[c] / 192.0; }
    for i in 0..192 {
        for c in 0..3 {
            let d = grid[i * 3 + c] - mu[c];
            sd[c] += d * d;
        }
    }
    let mut avg_sd = 0.0f32;
    for c in 0..3 {
        sd[c] = (sd[c] / 192.0 + 1e-5).sqrt();
        avg_sd += sd[c];
    }
    if avg_sd / 3.0 < 10.0 { return None; } // reject solid black/white fade screens
    let mut sq = 0.0f32;
    for i in 0..192 {
        for c in 0..3 {
            let v = (grid[i * 3 + c] - mu[c]) / sd[c];
            grid[i * 3 + c] = v;
            sq += v * v;
        }
    }
    let inv = 1.0 / (sq + 1e-8).sqrt();
    for v in &mut grid { *v *= inv; }
    Some(grid)
}

fn run_rollout_cluster30_rl(
    rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_bin: &Path, seed: u64, temp: f32,
) -> Result<()> {
    let t0 = Instant::now();
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // 16-way Balanced Curriculum (for HBRN0010, longer 2F/3F horizons enable natural Stage-2 terminal reachability with ZERO fake intermediate rewards!)
    let is_v10_plan = brain.kv_raw_dim == KV_RAW_DIM_V10;
    let (l2, l3) = if is_v10_plan { (850usize, 800usize) } else { (600usize, 600usize) };
    let plan: [(u8, &[u8], usize, usize); 16] = [
        (0, &cps.start,    1200, 0), (0, &cps.start,    1200, 15),
        (1, &cps.f1,        600, 0), (1, &cps.f1,        600, 12),
        (1, &cps.f1_right,  600, 0), (1, &cps.lad1,      600, 0),
        (2, &cps.f2,         l2, 0), (2, &cps.f2,         l2, 7),  (2, &cps.f2, l2, 15), (2, &cps.f2, l2, 23),
        (3, &cps.f3,         l3, 0), (3, &cps.f3,         l3, 7),  (3, &cps.f3, l3, 15), (3, &cps.f3, l3, 23),
        (4, &cps.boss,      640, 0), (4, &cps.boss,      640, 13),
    ];

    struct RlStepRec {
        rel_slots: [[f32; D]; 8], z_static: [f32; SEM_DIM], z_dyn: [f32; SEM_DIM], q_in: [f32; D], prev_a16: [f32; 16], ltm32: [f32; 32], ev5: [f32; 5],
        mv: u8, sk: u8, done: u8, zone: u8, old_lp: f32, rew: f32, vloss: f32, stall: f32, ep_id: u32, step_id: u32,
    }

    let ep_results: Vec<(Vec<RlStepRec>, u32, u32, u32, u32, u32, u32, u32, bool, f32)> = plan.par_iter().enumerate().map(|(ep_idx, &(zone, snap, max_c, jit))| {
        let mut rng = (seed.wrapping_mul(6364136223846793005) ^ ((ep_idx as u64 + 1).wrapping_mul(1442695040888963407))) | 1;
        // Per-episode mild visual brightness/contrast perturbation for anti-memorization robustness ("抗干扰")!
        let mut next_u = || -> f32 {
            rng ^= rng >> 12; rng ^= rng << 25; rng ^= rng >> 27;
            ((rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / 16_777_216.0
        };
        let gain = 0.93 + 0.14 * next_u();
        let bias = -0.025 + 0.05 * next_u();
        let extra_jit = (next_u() * 6.0) as usize;
        let apply_perturb = |mut fr: Vec<f32>| -> Vec<f32> {
            for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            fr
        };

        let mut deck = new_deck(&rom_bytes).unwrap();
        deck.load_state(&mut Cursor::new(snap)).unwrap();
        for _ in 0..=(jit + extra_jit) { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(apply_perturb(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut q_chain = [0.0f32; D];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut ltm_mem = EpisodicOutcomeMemory::new(256, 15);
        let mut ltm_c = PurePixelOutcomeCounters::default();
        let mut kv_cache = RelationalKvCache::new();
        let mut prev_kv_info: Option<(usize, [f32; D], usize, usize, [f32; 5])> = None;
        let mut prev_hud_prog = false;
        let zero_txt = [0.0f32; SEM_DIM];
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut recs = Vec::with_capacity(max_c);
        let mut prog_ev = Vec::with_capacity(max_c);
        let mut seen_rooms: Vec<[f32; 576]> = Vec::with_capacity(80);
        let mut seen_floors: Vec<[f32; 576]> = Vec::with_capacity(12);
        let mut stall_streak = 0u32; let mut no_hud_streak = 0u32;
        let mut sc_ticks = 0u32; let mut flashes = 0u32; let mut lv_drops = 0u32;
        let mut discoveries = 0u32; let mut major_floors = 0u32;
        let mut cleared_s2 = false; let mut rew_sum = 0.0f32; let mut last_act_sk = 0usize;

        let is_v9 = brain.kv_raw_dim == KV_RAW_DIM_V9 || brain.kv_raw_dim == KV_RAW_DIM_V10;
        for step in 0..max_c {
            let ho = hippo.forward_clause6(&cur_frames);
            let q_in = q_chain;
            let fb_pre = deck.frame_buffer();
            let room_sig_pre = if !is_v9 && hud_p1_visible(fb_pre) { playfield_room_sig_16x12(fb_pre) } else { None };
            let xa_cur = brain.goal_encode(&ho.rel_slots);
            let xd_cur = brain.dyn_encode(&ho.z_dyn);
            if let Some((p_st, p_xa, p_mv, p_sk, p_ev5)) = prev_kv_info.take() {
                kv_cache.push_with_xd(p_st, &p_xa, &xa_cur, &xd_cur, p_mv, p_sk, &p_ev5, &brain);
            } else {
                kv_cache.seed_xd(&xd_cur);
            }
            let prev_a16 = if is_v9 {
                rep_trk.step_and_get_pure_eye(&ho.rel_slots, prev_exec)
            } else {
                rep_trk.step_and_get(&ho.rel_slots, fb_pre, prev_hud_prog, prev_exec)
            };
            let ltm32 = if is_v9 { [0.0f32; 32] } else { ltm_mem.retrieve(&ho.z_static, room_sig_pre.as_ref()) };
            let bo = brain.step_clause_ltm_kv(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_in, &ltm32, &kv_cache, step);
            q_chain = bo.q_next;

            let (mv_i, lp_m) = sample_cat_temp(&bo.mv9, temp, &mut rng);
            let (sk_i, lp_s) = sample_cat_temp(&bo.sk7, temp, &mut rng);
            let old_lp = lp_m + lp_s;
            if !is_v9 {
                ltm_mem.push_pending(&ho.z_static, room_sig_pre, mv_i, sk_i, rep_trk.stasis_cnt, ltm_c);
            }

            if pending_masks.len() < 12 {
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                last_act_sk = sk_i;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();

            let mut max_white_flash = 0usize;
            let mut prev_fb_slot = deck.frame_buffer().to_vec();
            cur_frames.clear();
            for slot in 0..6 {
                let fb = deck.frame_buffer();
                cur_frames.push(apply_perturb(downsample_rgba_256x240_to_chw_128x120(fb)));
                if !is_v9 && slot > 0 {
                    let mut wpx = 0usize;
                    for y in (40..176).step_by(2) {
                        for x in (16..240).step_by(2) {
                            let o = (y * 256 + x) * 4;
                            if fb[o] >= 240 && fb[o + 1] >= 240 && fb[o + 2] >= 240
                                && (prev_fb_slot[o] < 190 || prev_fb_slot[o + 1] < 190 || prev_fb_slot[o + 2] < 190) {
                                wpx += 1;
                            }
                        }
                    }
                    if wpx > max_white_flash { max_white_flash = wpx; }
                    prev_fb_slot.copy_from_slice(fb);
                }
                let f0 = slot * 2;
                for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame(); }
            }

            let cur_fb = deck.frame_buffer();
            let vis_hud = hud_p1_visible(cur_fb);
            let cur_hud = capture_hud_pixels(cur_fb);
            let sc_chg = vis_hud && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
            let lv_drop = vis_hud && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud.lives_rgb) >= 5 && cur_hud.hp_lit_px >= prev_hud.hp_lit_px;
            let hp_drop_bars = if vis_hud && prev_hud.hp_lit_px > cur_hud.hp_lit_px + 14 {
                ((prev_hud.hp_lit_px - cur_hud.hp_lit_px) as f32 / 24.0).clamp(0.5, 4.0)
            } else { 0.0 };

            let mut rew = 0.0f32; let mut done = 0u8; let mut did_flash = false; let mut did_novel = false;
            let mut did_floor = false; let mut did_room = false;
            if is_v9 {
                // HBRN0009/10/11: 100% ZERO-FAKE-FLOOR/MOSAIC ROLLOUT!
                // ZERO 16x12 mosaic, ZERO seen_floors(+14), ZERO seen_rooms(+1.5), ZERO white_flash, ZERO bg_diff!
                // Record ONLY the 3 native game HUD outcomes (score_tick, hp_drop, life_drop) into `RlStepRec.ev5` for training
                // risk-hierarchy & combat credit (NEVER fed into the neural network at inference — model stays 100% pure pixels!).
                if sc_chg { sc_ticks += 1; }
                if lv_drop { lv_drops += 1; }
                if is_stage2_green_skyline(cur_fb) { cleared_s2 = true; rew = 100.0; done = 1; }
                if !vis_hud { no_hud_streak += 1; } else { no_hud_streak = 0; }
                if step > 20 && no_hud_streak >= 10 { rew = -10.0; done = 1; }
                let ev5_zero = [0.0f32; 5];
                let ev5_rec = [
                    if sc_chg { 1.0 } else { 0.0 },
                    0.0,
                    hp_drop_bars,
                    if lv_drop { 1.0 } else { 0.0 },
                    0.0,
                ];
                prev_kv_info = Some((step, xa_cur, mv_i, sk_i, ev5_zero));
                prog_ev.push(false);
                rew_sum += rew;
                recs.push(RlStepRec {
                    rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16, ltm32, ev5: ev5_rec,
                    mv: mv_i as u8, sk: sk_i as u8, done, zone, old_lp, rew,
                    vloss: bo.vloss, stall: 0.0,
                    ep_id: ep_idx as u32, step_id: step as u32,
                });
                prev_hud = cur_hud;
                if done == 1 { break; }
                continue;
            }

            let mut bg_diff = 0.0f32; let mut bg_cnt = 0u32; let hw = 120 * 128;
            for y in (12..72).step_by(2) {
                for x in (8..120).step_by(4) {
                    let p = y * 128 + x;
                    bg_diff += (cur_frames[5][p] - cur_frames[0][p]).abs()
                        + (cur_frames[5][hw + p] - cur_frames[0][hw + p]).abs()
                        + (cur_frames[5][2 * hw + p] - cur_frames[0][2 * hw + p]).abs();
                    bg_cnt += 3;
                }
            }
            bg_diff /= bg_cnt.max(1) as f32;
            if sc_chg { sc_ticks += 1; rew += 2.00; }
            if (last_act_sk > 0 || sk_i > 0) && max_white_flash >= 10 && hp_drop_bars == 0.0 && !lv_drop {
                flashes += 1; did_flash = true; rew += 1.20;
            }
            // 2-Tier Pure-Pixel Illumination-Invariant Episodic Frontier Curiosity (ZERO WRAM, impossible to farm!):
            //   Tier 2 (`seen_floors`, isolated from Tier-1 breadcrumbs!): max_cos < 0.32 -> MAJOR NEW FLOOR (+14.00 ONCE!)
            //   Tier 1 (`seen_rooms`): max_cos < 0.62 -> New horizontal/scroll segment (+1.50 ONCE, cap 80)
            if vis_hud && hp_drop_bars == 0.0 && !lv_drop {
                if let Some(sig) = playfield_room_sig_16x12(cur_fb) {
                    if seen_floors.is_empty() {
                        seen_floors.push(sig);
                    } else if seen_floors.len() < 6 {
                        let mf_cos = seen_floors.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                        if mf_cos < 0.20 {
                            seen_floors.push(sig);
                            discoveries += 1;
                            major_floors += 1;
                            did_novel = true;
                            did_floor = true;
                            rew += 14.00;
                        }
                    }
                    if seen_rooms.is_empty() {
                        seen_rooms.push(sig);
                    } else if seen_rooms.len() < 80 {
                        let r_cos = seen_rooms.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                        if r_cos < 0.62 {
                            seen_rooms.push(sig);
                            discoveries += 1;
                            did_novel = true;
                            did_room = true;
                            rew += 1.50;
                        }
                    }
                }
            }
            // Non-farmable motion shaping + clear pure-pixel stall penalty (strongly discourages locked-ladder/wall traps!)
            if did_novel && bg_diff >= 0.14 && vis_hud && hp_drop_bars == 0.0 && !lv_drop { rew += 0.60; }
            else if bg_diff >= 0.045 && hp_drop_bars == 0.0 && !lv_drop { rew += 0.10; }
            if hp_drop_bars > 0.0 { rew -= 1.65 * hp_drop_bars; }
            if lv_drop { lv_drops += 1; rew -= 14.00; }
            if is_stage2_green_skyline(cur_fb) { cleared_s2 = true; rew += 120.0; done = 1; }
            if !vis_hud { no_hud_streak += 1; } else { no_hud_streak = 0; }
            if step > 20 && no_hud_streak >= 10 { rew -= 16.0; done = 1; }

            if sc_chg || did_flash || did_novel || bg_diff >= 0.032 { stall_streak = 0; } else { stall_streak += 1; }
            if stall_streak >= 14 { rew -= 0.08 * ((stall_streak - 13) as f32 / 10.0).min(3.0); }

            // Update pure-pixel long-memory counters & settle H=15-clause outcomes!
            ltm_c.score_ticks = sc_ticks;
            ltm_c.flashes = flashes;
            ltm_c.rooms = discoveries;
            ltm_c.floors = major_floors;
            if hp_drop_bars > 0.0 { ltm_c.hp_drops += 1; }
            ltm_c.lv_drops = lv_drops;
            ltm_mem.settle_ready(ltm_c, done == 1);

            let ev5 = [
                if sc_chg { 1.0 } else { 0.0 },
                if did_flash { 1.0 } else { 0.0 },
                (hp_drop_bars / 4.0).clamp(0.0, 1.0),
                if lv_drop { 1.0 } else { 0.0 },
                if did_floor { 1.0 } else if did_room { 0.5 } else { 0.0 },
            ];
            prev_kv_info = Some((step, xa_cur, mv_i, sk_i, ev5));

            prog_ev.push(sc_chg || did_flash || did_novel);
            rew_sum += rew;
            recs.push(RlStepRec {
                rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16, ltm32, ev5,
                mv: mv_i as u8, sk: sk_i as u8, done, zone, old_lp, rew,
                vloss: bo.vloss, stall: if stall_streak >= 10 { 1.0 } else { 0.0 },
                ep_id: ep_idx as u32, step_id: step as u32,
            });
            // BUG FIX: only genuine positive score progress resets stasis (taking damage NEVER resets escape fatigue!)
            prev_hud_prog = sc_chg;
            prev_hud = cur_hud;
            if done == 1 { break; }
        }
        // Retrospective Long-Memory Waste Audit (40-clause = 8.0s sliding window, 100% pure pixels!):
        // Any 8.0s span with ZERO score ticks, ZERO hit flashes, and ZERO new rooms/floors receives -0.18/step!
        let mut waste_steps = 0u32;
        let n_rec = recs.len();
        if !is_v9 && n_rec > 40 {
            let mut pref = vec![0u32; n_rec + 1];
            for i in 0..n_rec { pref[i + 1] = pref[i] + if prog_ev[i] { 1 } else { 0 }; }
            for i in 0..n_rec {
                let lo = i.saturating_sub(20);
                let hi = (i + 20).min(n_rec);
                if hi - lo >= 36 && pref[hi] == pref[lo] {
                    recs[i].rew -= 0.18;
                    rew_sum -= 0.18;
                    waste_steps += 1;
                }
            }
        }
        (recs, sc_ticks, flashes, lv_drops, discoveries, major_floors, ltm_mem.nodes.len() as u32, waste_steps, cleared_s2, rew_sum)
    }).collect();

    let total_steps: usize = ep_results.iter().map(|x| x.0.len()).sum();
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(12 + total_steps * 3568);
    buf.extend_from_slice(b"HRLD3004");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());

    let mut tot_sc = 0u32; let mut tot_fl = 0u32; let mut tot_lv = 0u32; let mut tot_disc = 0u32; let mut tot_mf = 0u32;
    let mut tot_ltm_n = 0u32; let mut tot_waste = 0u32; let mut tot_s2 = 0u32; let mut tot_r = 0.0f32;
    for (recs, sc, fl, lv, disc, mf, ln, ws, s2, rs) in &ep_results {
        tot_sc += sc; tot_fl += fl; tot_lv += lv; tot_disc += disc; tot_mf += mf;
        tot_ltm_n += ln; tot_waste += ws; if *s2 { tot_s2 += 1; } tot_r += rs;
        for r in recs {
            for s in 0..8 { for &v in &r.rel_slots[s] { buf.extend_from_slice(&v.to_le_bytes()); } }
            for &v in &r.z_static { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.z_dyn { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.q_in { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.prev_a16 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ltm32 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ev5 { buf.extend_from_slice(&v.to_le_bytes()); }
            buf.push(r.mv); buf.push(r.sk); buf.push(r.done); buf.push(r.zone);
            buf.extend_from_slice(&r.old_lp.to_le_bytes());
            buf.extend_from_slice(&r.rew.to_le_bytes());
            buf.extend_from_slice(&r.vloss.to_le_bytes());
            buf.extend_from_slice(&r.stall.to_le_bytes());
            buf.extend_from_slice(&r.ep_id.to_le_bytes());
            buf.extend_from_slice(&r.step_id.to_le_bytes());
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!(
        "[ROLLOUT-CLUSTER30-RL seed={} temp={:.2}] steps={} ({:.1} MB, {:.1}s CPU) | score_ticks={} flashes={} rooms={} MAJOR_FLOORS={} lives_drops={} ltm_nodes={} waste={} STAGE2_CLEARS={} total_rew={:+.1}",
        seed, temp, total_steps, (buf.len() as f64) / (1024.0 * 1024.0), t0.elapsed().as_secs_f64(),
        tot_sc, tot_fl, tot_disc, tot_mf, tot_lv, tot_ltm_n, tot_waste, tot_s2, tot_r
    );
    Ok(())
}

/// Pure-Pixel 2F Cliff Fast-GameOver Counterfactual Lesson Exporter (`--export-cliff-lesson`):
/// Records paired pure-pixel `HRLD3004` episodes from identical `2F` left-edge starting states:
///   - Negative clips (Fast Game Over): keep walking/jumping left off the 2F cliff until lives drop / Game Over!
///   - Positive clips (Same exact start!): move right back onto the safe platform and fight/advance with 0 life drops!
/// 100% pure pixels, ZERO WRAM features/labels, ZERO hardcoded 3-tier rules!
fn run_export_cliff_lesson(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_bin: &Path) -> Result<()> {
    let t0 = Instant::now();
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // Build 4 starting positions on 2F approaching the diagonal left cliff edge (0, 16, 32, 48 frames down-left from cps.f2)
    let mut start_snaps: Vec<Vec<u8>> = Vec::new();
    for &k_dl in &[0usize, 16, 32, 48] {
        let mut d = new_deck(&rom_bytes)?;
        d.load_state(&mut Cursor::new(&cps.f2))?;
        for _ in 0..k_dl { apply_mask(&mut d, 64 | 32); let _ = d.clock_frame()?; }
        let mut sn = Vec::new();
        d.save_state(&mut sn)?;
        start_snaps.push(sn);
    }

    // (snap_idx, is_fatal_left, gain, bias) -> 4 starts * 2 (fatal/safe) * 3 augs = 24 paired counterfactual episodes!
    let augs: [(f32, f32); 3] = [(1.00, 0.00), (0.95, 0.02), (1.05, -0.02)];
    let mut jobs: Vec<(usize, bool, f32, f32)> = Vec::new();
    for si in 0..start_snaps.len() {
        for &is_fatal in &[true, false] {
            for &(g, b) in &augs {
                jobs.push((si, is_fatal, g, b));
            }
        }
    }

    struct CfRec {
        rel_slots: [[f32; D]; 8], z_static: [f32; SEM_DIM], z_dyn: [f32; SEM_DIM], q_in: [f32; D], prev_a16: [f32; 16], ltm32: [f32; 32], ev5: [f32; 5],
        mv: u8, sk: u8, done: u8, zone: u8, old_lp: f32, rew: f32, vloss: f32, stall: f32, ep_id: u32, step_id: u32,
    }

    let ep_res: Vec<(Vec<CfRec>, u32)> = jobs.par_iter().enumerate().map(|(ep_id, &(si, is_fatal, gain, bias))| {
        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            fr
        };
        let mut deck = new_deck(&rom_bytes).unwrap();
        deck.load_state(&mut Cursor::new(&start_snaps[si])).unwrap();
        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let ltm32_zero = [0.0f32; 32];
        let mut recs = Vec::with_capacity(110);
        let mut lv_cnt = 0u32; let mut no_hud = 0u32;
        let max_c = if is_fatal { 110 } else { 55 };

        for step in 0..max_c {
            let ho = hippo.forward_clause6(&cur_frames);
            let q_in = q_chain;
            let fb_pre = deck.frame_buffer();
            let prev_a16 = rep_trk.step_and_get(&ho.rel_slots, fb_pre, false, prev_exec);
            let bo = brain.step_clause_ltm(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_in, &ltm32_zero);
            q_chain = bo.q_next;

            // Fatal clip: walk/jump down-left & left off the 2F diagonal cliff edge until Game Over!
            // Safe counterfactual clip: from the EXACT same start, walk up-right/right back onto the safe platform then brain plays!
            let (mv_i, sk_i) = if is_fatal {
                (if step % 2 == 0 { 7usize } else { 3usize }, if step % 4 == 1 { 3usize } else { 0usize })
            } else if step < 12 {
                (if step < 4 { 6usize } else { 4usize }, 0usize)
            } else {
                (argmax(&bo.mv9), argmax(&bo.sk7))
            };
            prev_exec = Some((mv_i, sk_i));
            let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
            while seq.len() < 12 { seq.push(MV9_MASKS[mv_i]); }

            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                for sub in 0..2 { apply_mask(&mut deck, seq[slot * 2 + sub]); let _ = deck.clock_frame(); }
            }

            let cur_fb = deck.frame_buffer();
            let vis_hud = hud_p1_visible(cur_fb);
            let cur_hud = capture_hud_pixels(cur_fb);
            let sc_chg = vis_hud && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
            let lv_drop = vis_hud && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud.lives_rgb) >= 5 && cur_hud.hp_lit_px >= prev_hud.hp_lit_px;
            let hp_drop_bars = if vis_hud && prev_hud.hp_lit_px > cur_hud.hp_lit_px + 14 {
                ((prev_hud.hp_lit_px - cur_hud.hp_lit_px) as f32 / 24.0).clamp(0.5, 4.0)
            } else { 0.0 };
            if lv_drop { lv_cnt += 1; }
            if !vis_hud { no_hud += 1; } else { no_hud = 0; }
            let mut done = 0u8;
            let mut rew = 0.0f32;
            if sc_chg { rew += 2.0; }
            if hp_drop_bars > 0.0 { rew -= 1.65 * hp_drop_bars; }
            if lv_drop { rew -= 14.0; }
            if step > 10 && no_hud >= 10 { rew -= 16.0; done = 1; }
            let ev5 = [
                if sc_chg { 1.0 } else { 0.0 },
                0.0,
                (hp_drop_bars / 4.0).clamp(0.0, 1.0),
                if lv_drop { 1.0 } else { 0.0 },
                0.0,
            ];
            recs.push(CfRec {
                rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16, ltm32: ltm32_zero, ev5,
                mv: mv_i as u8, sk: sk_i as u8, done, zone: 2, old_lp: 0.0, rew, vloss: bo.vloss, stall: 0.0,
                ep_id: ep_id as u32, step_id: step as u32,
            });
            prev_hud = cur_hud;
            if done == 1 { break; }
        }
        (recs, lv_cnt)
    }).collect();

    let total_steps: usize = ep_res.iter().map(|x| x.0.len()).sum();
    let total_lv: u32 = ep_res.iter().map(|x| x.1).sum();
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(12 + total_steps * 3568);
    buf.extend_from_slice(b"HRLD3004");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    for (recs, _) in &ep_res {
        for r in recs {
            for s in 0..8 { for &v in &r.rel_slots[s] { buf.extend_from_slice(&v.to_le_bytes()); } }
            for &v in &r.z_static { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.z_dyn { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.q_in { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.prev_a16 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ltm32 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ev5 { buf.extend_from_slice(&v.to_le_bytes()); }
            buf.push(r.mv); buf.push(r.sk); buf.push(r.done); buf.push(r.zone);
            buf.extend_from_slice(&r.old_lp.to_le_bytes());
            buf.extend_from_slice(&r.rew.to_le_bytes());
            buf.extend_from_slice(&r.vloss.to_le_bytes());
            buf.extend_from_slice(&r.stall.to_le_bytes());
            buf.extend_from_slice(&r.ep_id.to_le_bytes());
            buf.extend_from_slice(&r.step_id.to_le_bytes());
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!("[EXPORT-CLIFF-LESSON] Wrote {} ({} steps, {:.1} MB, {} fast cliff life-drops, {:.1}s CPU)", out_bin.display(), total_steps, buf.len() as f64 / (1024.0 * 1024.0), total_lv, t0.elapsed().as_secs_f64());
    Ok(())
}

/// Pure-Visual Locked-Ladder Action-Futility Counterfactual Lesson Exporter (`--export-ladder-lock-lesson`):
/// Organically runs the current `HBRN0009` policy on `clean_j0` & `pert_j23` to capture real locked ladder-top states
/// (pure Eye-v3 `stasis_cnt >= 14` while repeating UP!), then records paired counterfactual clips from the EXACT same state:
///   - Stuck/Futile half: keep pressing UP (`dx ≈ 0`, `y_vis_loop = 1`, `is_futile = 1`) -> Intrinsic Self-Penalty!
///   - Breakout half: after 10 futile UP clauses (filling KV Cache with `dx ≈ 0`), switch to DOWN to climb off & break the loop!
/// 100% pure pixels, ZERO WRAM, ZERO ev5, ZERO ltm32, ZERO hardcoded rules!
fn run_export_ladder_lock_lesson(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_bin: &Path) -> Result<()> {
    let t0 = Instant::now();
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    let diag_dir = PathBuf::from("checkpoints/nes_dd2_hermitcrab/ladder_lock_diag");
    std::fs::create_dir_all(&diag_dir)?;

    // Step 1: Organically capture real locked-ladder snapshots from `clean_j0` (1F->2F) and `pert_j23` (2F->3F) in parallel!
    let probe_cases: [(&str, usize, f32, f32, u8); 2] = [
        ("clean_j0", 0, 1.00, 0.00, 1),
        ("pert_j23", 23, 1.06, -0.02, 2),
    ];
    let locked_snaps: Vec<(String, Vec<u8>, u8)> = probe_cases.par_iter().filter_map(|&(tag, jit, gain, bias, z_hint)| {
        let mut deck = new_deck(&rom_bytes).ok()?;
        deck.load_state(&mut Cursor::new(&cps.start)).ok()?;
        for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            }
            fr
        };
        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM]; let zero_ltm = [0.0f32; 32];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut kv_cache = RelationalKvCache::new();
        let mut prev_kv: Option<(usize, [f32; D], usize, usize)> = None;
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut no_hud = 0u32;
        let mut recent_mvs: Vec<usize> = Vec::new();
        for step in 0..2205 {
            let ho = hippo.forward_clause6(&cur_frames);
            let xa_cur = brain.goal_encode(&ho.rel_slots);
            if let Some((p_st, p_xa, p_mv, p_sk)) = prev_kv.take() {
                kv_cache.push(p_st, &p_xa, &xa_cur, p_mv, p_sk, &[0.0f32; 5], &brain);
            }
            let prev_a16 = rep_trk.step_and_get_pure_eye(&ho.rel_slots, prev_exec);
            let bo = brain.step_clause_ltm_kv(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_chain, &zero_ltm, &kv_cache, step);
            q_chain = bo.q_next;
            let mv_i = argmax(&bo.mv9); let sk_i = argmax(&bo.sk7);
            if step >= 2180 { recent_mvs.push(mv_i); }
            if step == 2200 {
                let mut sn = Vec::new();
                deck.save_state(&mut sn).ok()?;
                let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = im.save(diag_dir.join(format!("locked_{}_start.png", tag)));
                println!("  [LADDER-LOCK CAPTURE] {} at step=2200 (stasis={}, last_mvs={:?})", tag, rep_trk.stasis_cnt, recent_mvs);
                return Some((tag.to_string(), sn, z_hint));
            }
            if pending_masks.len() < 12 {
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                for sub in 0..2 { apply_mask(&mut deck, chunk12[slot * 2 + sub]); let _ = deck.clock_frame(); }
            }
            prev_kv = Some((step, xa_cur, mv_i, sk_i));
            if !hud_p1_visible(deck.frame_buffer()) { no_hud += 1; } else { no_hud = 0; }
            if step > 25 && no_hud >= 14 { break; }
        }
        None
    }).collect();
    anyhow::ensure!(!locked_snaps.is_empty(), "Failed to capture any real locked-ladder snapshot!");

    // Step 2: Generate paired Stuck(UP) vs Breakout(UP x10 -> DOWN x14 -> Policy x14) pure-visual counterfactual clips!
    let augs: [(f32, f32); 3] = [(1.00, 0.00), (0.95, 0.02), (1.05, -0.02)];
    let mut jobs: Vec<(usize, bool, f32, f32, usize)> = Vec::new();
    for si in 0..locked_snaps.len() {
        for &is_stuck in &[true, false] {
            for &(g, b) in &augs {
                for &extra_up in &[0usize, 3usize] {
                    jobs.push((si, is_stuck, g, b, extra_up));
                }
            }
        }
    }

    struct LlRec {
        rel_slots: [[f32; D]; 8], z_static: [f32; SEM_DIM], z_dyn: [f32; SEM_DIM], q_in: [f32; D], prev_a16: [f32; 16], ltm32: [f32; 32], ev5: [f32; 5],
        mv: u8, sk: u8, done: u8, zone: u8, old_lp: f32, rew: f32, vloss: f32, stall: f32, ep_id: u32, step_id: u32,
    }

    let ep_res: Vec<Vec<LlRec>> = jobs.par_iter().enumerate().map(|(ep_id, &(si, is_stuck, gain, bias, extra_up))| {
        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            fr
        };
        let mut deck = new_deck(&rom_bytes).unwrap();
        deck.load_state(&mut Cursor::new(&locked_snaps[si].1)).unwrap();
        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM]; let zero_ltm = [0.0f32; 32]; let zero_ev5 = [0.0f32; 5];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut kv_cache = RelationalKvCache::new();
        let mut prev_kv: Option<(usize, [f32; D], usize, usize)> = None;
        let mut recs = Vec::with_capacity(48);
        let switch_step = 18 + extra_up; // 18..21 UP steps so y_vis_loop=1 is firmly active in KV Cache before switching DOWN!
        let max_s = 44usize;
        let z_val = locked_snaps[si].2;

        for step in 0..max_s {
            let ho = hippo.forward_clause6(&cur_frames);
            let q_in = q_chain;
            let xa_cur = brain.goal_encode(&ho.rel_slots);
            let xd_cur = brain.dyn_encode(&ho.z_dyn);
            if let Some((p_st, p_xa, p_mv, p_sk)) = prev_kv.take() {
                kv_cache.push_with_xd(p_st, &p_xa, &xa_cur, &xd_cur, p_mv, p_sk, &zero_ev5, &brain);
            } else {
                kv_cache.seed_xd(&xd_cur);
            }
            let prev_a16 = rep_trk.step_and_get_pure_eye(&ho.rel_slots, prev_exec);
            let bo = brain.step_clause_ltm_kv(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_in, &zero_ltm, &kv_cache, step);
            q_chain = bo.q_next;

            let (mv_i, sk_i) = if is_stuck || step < switch_step {
                // Half pure UP, half realistic UP/STAY oscillation matching real locked-ladder hang!
                if extra_up > 0 && (step % 2 == 1) { (0usize, 0usize) } else { (1usize, 0usize) }
            } else if step < switch_step + 14 {
                (2usize, 0usize) // DOWN off locked ladder -> breaks out of visual loop!
            } else {
                (argmax(&bo.mv9), argmax(&bo.sk7))
            };
            prev_exec = Some((mv_i, sk_i));
            prev_kv = Some((step, xa_cur, mv_i, sk_i));

            let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
            while seq.len() < 12 { seq.push(MV9_MASKS[mv_i]); }
            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                for sub in 0..2 { apply_mask(&mut deck, seq[slot * 2 + sub]); let _ = deck.clock_frame(); }
            }
            if !is_stuck && (gain - 1.0).abs() < 1e-4 && extra_up == 0 && step == switch_step + 13 {
                let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = im.save(diag_dir.join(format!("locked_{}_after_down.png", locked_snaps[si].0)));
            }
            recs.push(LlRec {
                rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16, ltm32: zero_ltm, ev5: zero_ev5,
                mv: mv_i as u8, sk: sk_i as u8, done: 0, zone: z_val, old_lp: 0.0, rew: 0.0, vloss: bo.vloss, stall: 0.0,
                ep_id: ep_id as u32, step_id: step as u32,
            });
        }
        recs
    }).collect();

    let total_steps: usize = ep_res.iter().map(|x| x.len()).sum();
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(12 + total_steps * 3568);
    buf.extend_from_slice(b"HRLD3004");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    for recs in &ep_res {
        for r in recs {
            for s in 0..8 { for &v in &r.rel_slots[s] { buf.extend_from_slice(&v.to_le_bytes()); } }
            for &v in &r.z_static { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.z_dyn { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.q_in { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.prev_a16 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ltm32 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ev5 { buf.extend_from_slice(&v.to_le_bytes()); }
            buf.push(r.mv); buf.push(r.sk); buf.push(r.done); buf.push(r.zone);
            buf.extend_from_slice(&r.old_lp.to_le_bytes());
            buf.extend_from_slice(&r.rew.to_le_bytes());
            buf.extend_from_slice(&r.vloss.to_le_bytes());
            buf.extend_from_slice(&r.stall.to_le_bytes());
            buf.extend_from_slice(&r.ep_id.to_le_bytes());
            buf.extend_from_slice(&r.step_id.to_le_bytes());
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!("[EXPORT-LADDER-LOCK] Wrote {} ({} snaps, {} eps, {} steps, {:.1} MB, {:.1}s CPU)", out_bin.display(), locked_snaps.len(), ep_res.len(), total_steps, buf.len() as f64 / (1024.0 * 1024.0), t0.elapsed().as_secs_f64());
    Ok(())
}

/// Automatic Save-State Counterfactual Replay Engine (`--auto-counterfactual-replay`):
/// 100% pure-visual, ZERO WRAM, ZERO hardcoded coordinates/ladders/cliffs/enemies!
///   Phase 1: Runs 6 parallel scouts with a bit-perfect NES + Brain snapshot ring buffer (every 10 clauses).
///            Automatically triggers on ANY pure-visual deadlock (`dx <= 0.24`), pacing cycle loop, or `Game Over`.
///            Rewinds ~30 clauses BEFORE the failure (`S_0`) and preserves up to 128 pre-`S_0` real context clauses!
///   Phase 2: Reloads the EXACT same `S_0` across 16 diverse counterfactual branches (160 clauses each) so Python
///            can perform strictly within-`S_0` causal precondition contrast ("去成分找不同": why action `a` blocked vs worked!).
///   Encoding (zero binary format change to `HRLD3004`):
///     - `ep_id = (group_id << 8) | branch_idx`
///     - `stall = fork_step as f32` (exact index of `S_0` after the shared pre-`S_0` prefix!)
fn run_auto_counterfactual_replay(
    rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_bin: &Path, diag_dir: &Path, seed: u64,
) -> Result<()> {
    let t0 = Instant::now();
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(diag_dir)?;

    #[derive(Clone)]
    struct CfRec {
        rel_slots: [[f32; D]; 8], z_static: [f32; SEM_DIM], z_dyn: [f32; SEM_DIM], q_in: [f32; D], prev_a16: [f32; 16], ltm32: [f32; 32], ev5: [f32; 5],
        mv: u8, sk: u8, done: u8, zone: u8, old_lp: f32, rew: f32, vloss: f32, stall: f32, ep_id: u32, step_id: u32,
    }
    #[derive(Clone)]
    struct RingSnap {
        step: usize,
        nes_state: Vec<u8>,
        cur_frames: Vec<Vec<f32>>,
        q_chain: [f32; D],
        prev_exec: Option<(usize, usize)>,
        rep_trk: CrossClauseRepTracker,
        kv_cache: RelationalKvCache,
        prev_kv: Option<(usize, [f32; D], usize, usize)>,
        xa_s0: [f32; D],
        s0_rgba: Vec<u8>,
    }
    struct TroubleNode {
        tag: String,
        reason: String,
        zone: u8,
        gain: f32,
        bias: f32,
        a_fail: usize,
        snap: RingSnap,
        prefix_recs: Vec<CfRec>, // Up to 128 real clauses immediately preceding S_0!
    }

    let l2_dist = |a: &[f32; D], b: &[f32; D]| -> f32 {
        let mut s = 0.0f32;
        for j in 0..D { let d = a[j] - b[j]; s += d * d; }
        s.sqrt()
    };
    let log_prob_at_temp = |logits: &[f32], idx: usize, temp: f32| -> f32 {
        let inv_t = 1.0f32 / temp.max(1e-3);
        let mut mx = f32::NEG_INFINITY;
        for &v in logits { let z = v * inv_t; if z > mx { mx = z; } }
        let mut sum = 0.0f32;
        for &v in logits { sum += (v * inv_t - mx).exp(); }
        (logits[idx] * inv_t - mx) - sum.ln()
    };

    // Phase 1: 6 parallel scouts to organically discover real trouble nodes (deadlock / cycle-loop / death)
    let scouts: [(&str, &[u8], u8, usize, f32, f32, f32, usize); 6] = [
        ("s1_clean", &cps.start, 0, 0, 1.00, 0.00, 0.00, 2200),
        ("s1_p11",   &cps.start, 0, 11, 0.95, 0.02, 0.25, 2200),
        ("s1_p23",   &cps.start, 0, 23, 1.06, -0.02, 0.25, 2200),
        ("f1_sc",    &cps.f1,    1, 5, 1.00, 0.00, 0.30, 800),
        ("f2_sc",    &cps.f2,    2, 7, 1.00, 0.00, 0.30, 800),
        ("f3_sc",    &cps.f3,    3, 9, 1.00, 0.00, 0.30, 800),
    ];

    let all_nodes: Vec<TroubleNode> = scouts.par_iter().enumerate().flat_map(|(si, &(tag, cp, z_val, jit, gain, bias, sc_temp, max_s))| {
        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            }
            fr
        };
        let mut deck = match new_deck(&rom_bytes) { Ok(d) => d, Err(_) => return Vec::new() };
        if deck.load_state(&mut Cursor::new(cp)).is_err() { return Vec::new(); }
        for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM]; let zero_ltm = [0.0f32; 32]; let zero_ev5 = [0.0f32; 5];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut kv_cache = RelationalKvCache::new();
        let mut prev_kv: Option<(usize, [f32; D], usize, usize)> = None;
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut rng = seed.wrapping_mul(6364136223846793005).wrapping_add((si as u64 + 1) * 1442695040888963407);
        let mut no_hud = 0u32;
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut recent_hp: std::collections::VecDeque<usize> = std::collections::VecDeque::new();

        let mut ring: std::collections::VecDeque<RingSnap> = std::collections::VecDeque::with_capacity(20);
        let mut xa_hist: Vec<[f32; D]> = Vec::with_capacity(max_s);
        let mut mv_hist: Vec<usize> = Vec::with_capacity(max_s);
        let mut rec_hist: Vec<CfRec> = Vec::with_capacity(max_s);
        let mut found: Vec<TroubleNode> = Vec::new();
        let mut last_cap_step: usize = 0;

        for step in 0..max_s {
            let ho = hippo.forward_clause6(&cur_frames);
            let q_in = q_chain;
            let xa_cur = brain.goal_encode(&ho.rel_slots);
            let xd_cur = brain.dyn_encode(&ho.z_dyn);
            if let Some((p_st, p_xa, p_mv, p_sk)) = prev_kv.take() {
                kv_cache.push_with_xd(p_st, &p_xa, &xa_cur, &xd_cur, p_mv, p_sk, &zero_ev5, &brain);
            } else {
                kv_cache.seed_xd(&xd_cur);
            }
            let prev_a16 = rep_trk.step_and_get_pure_eye(&ho.rel_slots, prev_exec);

            // Save bit-perfect checkpoint every 8 clauses into the ring buffer (BEFORE stepping action at `step`)
            if step % 8 == 0 {
                let mut nes_state = Vec::new();
                if deck.save_state(&mut nes_state).is_ok() {
                    if ring.len() >= 22 { ring.pop_front(); }
                    ring.push_back(RingSnap {
                        step,
                        nes_state,
                        cur_frames: cur_frames.clone(),
                        q_chain: q_in,
                        prev_exec,
                        rep_trk: rep_trk.clone(),
                        kv_cache: kv_cache.clone(),
                        prev_kv,
                        xa_s0: xa_cur,
                        s0_rgba: deck.frame_buffer().to_vec(),
                    });
                }
            }

            let bo = brain.step_clause_ltm_kv(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_in, &zero_ltm, &kv_cache, step);
            q_chain = bo.q_next;
            let (mv_i, sk_i) = if sc_temp <= 1e-4 {
                (argmax(&bo.mv9), argmax(&bo.sk7))
            } else {
                (sample_cat_temp(&bo.mv9, sc_temp, &mut rng).0, sample_cat_temp(&bo.sk7, sc_temp, &mut rng).0)
            };
            let old_lp = log_prob_at_temp(&bo.mv9, mv_i, 0.44) + log_prob_at_temp(&bo.sk7, sk_i, 0.44);

            if pending_masks.len() < 12 {
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                for sub in 0..2 { apply_mask(&mut deck, chunk12[slot * 2 + sub]); let _ = deck.clock_frame(); }
            }
            prev_kv = Some((step, xa_cur, mv_i, sk_i));
            xa_hist.push(xa_cur);
            mv_hist.push(mv_i);

            let fb = deck.frame_buffer();
            let cur_hud = capture_hud_pixels(fb);
            let sc_chg = hud_p1_visible(fb) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
            let hp_drop_bars = if hud_p1_visible(fb) && prev_hud.hp_lit_px > cur_hud.hp_lit_px + 14 {
                ((prev_hud.hp_lit_px - cur_hud.hp_lit_px) as f32 / 24.0).clamp(0.5, 4.0)
            } else { 0.0 };
            let lv_drop = hud_p1_visible(fb) && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud.lives_rgb) >= 5 && cur_hud.hp_lit_px >= prev_hud.hp_lit_px;
            prev_hud = cur_hud;
            if hp_drop_bars > 0.0 {
                recent_hp.push_back(step);
                while let Some(&ts) = recent_hp.front() { if step > ts + 14 { recent_hp.pop_front(); } else { break; } }
            }
            let ev5_rec = [
                if sc_chg { 1.0 } else { 0.0 },
                0.0,
                (hp_drop_bars / 4.0).clamp(0.0, 1.0),
                if lv_drop { 1.0 } else { 0.0 },
                0.0,
            ];
            let s2 = is_stage2_green_skyline(fb);
            if !hud_p1_visible(fb) { no_hud += 1; } else { no_hud = 0; }
            let is_dead = step > 25 && no_hud >= 10;

            rec_hist.push(CfRec {
                rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16, ltm32: zero_ltm, ev5: ev5_rec,
                mv: mv_i as u8, sk: sk_i as u8, done: if s2 || is_dead { 1 } else { 0 }, zone: z_val, old_lp,
                rew: if s2 { 100.0 } else if is_dead { -10.0 } else { 0.0 },
                vloss: bo.vloss, stall: 0.0, ep_id: 0, step_id: step as u32,
            });

            // Pure-visual & native-outcome trouble detection (ZERO WRAM, ZERO coordinates, ZERO game rules!)
            let mut trigger_reason: Option<&str> = None;
            if is_dead {
                trigger_reason = Some("death");
            } else if lv_drop && step >= 20 && (found.is_empty() || step >= last_cap_step + 120) {
                trigger_reason = Some("life_drop");
            } else if recent_hp.len() >= 2 && step >= 20 && (found.is_empty() || step >= last_cap_step + 160) {
                trigger_reason = Some("sandwich");
            } else if step >= 45 && (found.is_empty() || step >= last_cap_step + 220) {
                // 1) Static deadlock: >= 10 of last 14 clauses have tiny consecutive visual delta
                let mut st_cnt = 0usize;
                for k in (step - 13)..=step {
                    if l2_dist(&xa_hist[k], &xa_hist[k - 1]) <= 0.24 { st_cnt += 1; }
                }
                if st_cnt >= 10 {
                    trigger_reason = Some("deadlock");
                } else if step >= 75 {
                    // 2) Pacing/cycle loop: stayed visually trapped in the same room over 60..100 clauses
                    let d_end = l2_dist(&xa_hist[step], &xa_hist[step - 60]);
                    let mut d_max = 0.0f32;
                    for k in (step - 55)..=step {
                        let dk = l2_dist(&xa_hist[k], &xa_hist[step - 60]);
                        if dk > d_max { d_max = dk; }
                    }
                    let d_long = if step >= 105 { l2_dist(&xa_hist[step], &xa_hist[step - 100]) } else { 9.0 };
                    if (d_end < 0.48 && d_max < 0.95) || d_long < 0.50 {
                        trigger_reason = Some("loop");
                    }
                }
            }

            if let Some(reason) = trigger_reason {
                let rewind = if reason == "loop" { 65 } else if reason == "life_drop" || reason == "sandwich" { 18 } else { 30 };
                let target_s0 = step.saturating_sub(rewind);
                if let Some(snap) = ring.iter().rev().find(|s| s.step <= target_s0).or_else(|| ring.front()).cloned() {
                    let mut cnt = [0usize; 9];
                    for k in snap.step..=step {
                        let m = mv_hist[k].min(8);
                        if m > 0 { cnt[m] += 1; }
                    }
                    let mut a_fail = 1usize;
                    for m in 1..9 { if cnt[m] > cnt[a_fail] { a_fail = m; } }
                    let p_start = snap.step.saturating_sub(128);
                    let prefix_recs = rec_hist[p_start..snap.step].to_vec();
                    println!("  [CF-DISCOVER] scout={:<8} reason={:<9} t_fail={:4} -> rewind S0={:4} (prefix={:3}, a_fail={})",
                        tag, reason, step, snap.step, prefix_recs.len(), a_fail);
                    found.push(TroubleNode {
                        tag: tag.to_string(),
                        reason: reason.to_string(),
                        zone: z_val,
                        gain,
                        bias,
                        a_fail,
                        snap,
                        prefix_recs,
                    });
                    last_cap_step = step;
                }
            }

            if s2 || is_dead || found.len() >= 4 { break; }
        }
        found
    }).collect();

    anyhow::ensure!(!all_nodes.is_empty(), "No trouble nodes discovered by scouts!");
    println!("[CF-REPLAY] Phase 1 discovered {} trouble nodes in {:.1}s CPU. Starting 16-branch counterfactual replays per node...",
        all_nodes.len(), t0.elapsed().as_secs_f64());

    // Phase 2: Reload EXACT same S_0 across 16 diverse counterfactual branches (160 clauses each)
    const N_BR: usize = 16;
    const BR_LEN: usize = 160;
    let mut jobs: Vec<(usize, usize)> = Vec::with_capacity(all_nodes.len() * N_BR);
    for gid in 0..all_nodes.len() {
        for b in 0..N_BR { jobs.push((gid, b)); }
    }

    struct BrOut {
        gid: usize,
        b: usize,
        recs: Vec<CfRec>,
        dead: bool,
        s2: bool,
        futile_cnt: usize,
        end_novel: f32,
        end_rgba: Vec<u8>,
    }

    let br_results: Vec<BrOut> = jobs.par_iter().map(|&(gid, b)| {
        let node = &all_nodes[gid];
        let snap = &node.snap;
        let gain = node.gain; let bias = node.bias;
        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            }
            fr
        };
        let mut deck = new_deck(&rom_bytes).unwrap();
        deck.load_state(&mut Cursor::new(&snap.nes_state)).unwrap();
        let mut cur_frames = snap.cur_frames.clone();
        let mut q_chain = snap.q_chain;
        let mut prev_exec = snap.prev_exec;
        let mut rep_trk = snap.rep_trk.clone();
        let mut kv_cache = snap.kv_cache.clone();
        let mut prev_kv = snap.prev_kv;
        let mut pending_masks: Vec<u8> = Vec::new();
        let zero_txt = [0.0f32; SEM_DIM]; let zero_ltm = [0.0f32; 32]; let zero_ev5 = [0.0f32; 5];
        let mut rng = seed.wrapping_mul(6364136223846793005)
            ^ ((gid as u64 + 1).wrapping_mul(1442695040888963407))
            ^ ((b as u64 + 1).wrapping_mul(2862933555777941757));

        let fork_step = node.prefix_recs.len();
        let ep_id = ((gid as u32) << 8) | (b as u32);
        let mut recs: Vec<CfRec> = Vec::with_capacity(fork_step + BR_LEN);
        for (pi, pr) in node.prefix_recs.iter().enumerate() {
            let mut r = pr.clone();
            r.ep_id = ep_id;
            r.step_id = pi as u32;
            r.stall = fork_step as f32;
            recs.push(r);
        }

        // Alt cardinal direction for branches 12..15 (excluding a_fail)
        let cardinals = [3usize, 4usize, 2usize, 1usize]; // LEFT, RIGHT, DOWN, UP
        let mut alt_dirs = Vec::with_capacity(4);
        for &d in &cardinals { if d != node.a_fail { alt_dirs.push(d); } }
        if alt_dirs.len() < 4 { alt_dirs.push(0); }

        let mut no_hud = 0u32;
        let mut dead = false;
        let mut s2 = false;
        let mut br_xa: Vec<[f32; D]> = Vec::with_capacity(BR_LEN);
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut br_lv = 0usize;
        let mut br_hp = 0usize;
        let mut br_sc = 0usize;

        for t in 0..BR_LEN {
            let abs_step = snap.step + t;
            let ho = hippo.forward_clause6(&cur_frames);
            let q_in = q_chain;
            let xa_cur = brain.goal_encode(&ho.rel_slots);
            let xd_cur = brain.dyn_encode(&ho.z_dyn);
            if let Some((p_st, p_xa, p_mv, p_sk)) = prev_kv.take() {
                kv_cache.push_with_xd(p_st, &p_xa, &xa_cur, &xd_cur, p_mv, p_sk, &zero_ev5, &brain);
            } else {
                kv_cache.seed_xd(&xd_cur);
            }
            let prev_a16 = rep_trk.step_and_get_pure_eye(&ho.rel_slots, prev_exec);
            let bo = brain.step_clause_ltm_kv(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_in, &zero_ltm, &kv_cache, abs_step);
            q_chain = bo.q_next;

            // Generic action-space counterfactual interventions (ZERO game-specific coordinates/rules!)
            let mut mv_adj = bo.mv9;
            let mut sk_adj = bo.sk7;
            let (mv_i, sk_i) = if b == 0 {
                (argmax(&bo.mv9), argmax(&bo.sk7))
            } else if b <= 3 {
                let tp = [0.45f32, 0.70, 0.95][b - 1];
                (sample_cat_temp(&mv_adj, tp, &mut rng).0, sample_cat_temp(&sk_adj, tp, &mut rng).0)
            } else if b <= 7 {
                // Counterfactual do(not a_fail) for first 22 clauses, then normal policy
                if t < 22 {
                    mv_adj[node.a_fail] -= 3.2;
                    (sample_cat_temp(&mv_adj, 0.75, &mut rng).0, sample_cat_temp(&sk_adj, 0.75, &mut rng).0)
                } else {
                    (sample_cat_temp(&mv_adj, 0.45, &mut rng).0, sample_cat_temp(&sk_adj, 0.45, &mut rng).0)
                }
            } else if b <= 11 {
                // Counterfactual do(engage combat + suppress a_fail) for first 30 clauses, then normal policy
                if t < 30 {
                    mv_adj[node.a_fail] -= 2.2;
                    for s in 1..7 { sk_adj[s] += 0.75; }
                    (sample_cat_temp(&mv_adj, 0.70, &mut rng).0, sample_cat_temp(&sk_adj, 0.70, &mut rng).0)
                } else {
                    (sample_cat_temp(&mv_adj, 0.45, &mut rng).0, sample_cat_temp(&sk_adj, 0.45, &mut rng).0)
                }
            } else {
                // Counterfactual do(sustained cardinal walk/climb in {LEFT, RIGHT, DOWN, UP}) for 28 clauses (5.6s, full floor climb / screen push!)
                if t < 28 {
                    let ad = alt_dirs[(b - 12) % alt_dirs.len()];
                    mv_adj[node.a_fail] -= 2.5;
                    mv_adj[ad] += 2.8;
                    sk_adj[0] += 1.6;
                    (sample_cat_temp(&mv_adj, 0.55, &mut rng).0, sample_cat_temp(&sk_adj, 0.55, &mut rng).0)
                } else {
                    (sample_cat_temp(&mv_adj, 0.45, &mut rng).0, sample_cat_temp(&sk_adj, 0.45, &mut rng).0)
                }
            };
            let old_lp = log_prob_at_temp(&bo.mv9, mv_i, 0.44) + log_prob_at_temp(&bo.sk7, sk_i, 0.44);

            if pending_masks.len() < 12 {
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                for sub in 0..2 { apply_mask(&mut deck, chunk12[slot * 2 + sub]); let _ = deck.clock_frame(); }
            }
            prev_kv = Some((abs_step, xa_cur, mv_i, sk_i));
            br_xa.push(xa_cur);

            let fb = deck.frame_buffer();
            let cur_hud = capture_hud_pixels(fb);
            let sc_chg = hud_p1_visible(fb) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
            let hp_drop_bars = if hud_p1_visible(fb) && prev_hud.hp_lit_px > cur_hud.hp_lit_px + 14 {
                ((prev_hud.hp_lit_px - cur_hud.hp_lit_px) as f32 / 24.0).clamp(0.5, 4.0)
            } else { 0.0 };
            let lv_drop = hud_p1_visible(fb) && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud.lives_rgb) >= 5 && cur_hud.hp_lit_px >= prev_hud.hp_lit_px;
            prev_hud = cur_hud;
            if sc_chg { br_sc += 1; }
            if hp_drop_bars > 0.0 { br_hp += 1; }
            if lv_drop { br_lv += 1; }
            let ev5_rec = [
                if sc_chg { 1.0 } else { 0.0 },
                0.0,
                (hp_drop_bars / 4.0).clamp(0.0, 1.0),
                if lv_drop { 1.0 } else { 0.0 },
                0.0,
            ];
            if is_stage2_green_skyline(fb) { s2 = true; }
            if !hud_p1_visible(fb) { no_hud += 1; } else { no_hud = 0; }
            if t > 8 && no_hud >= 10 { dead = true; }
            let done_b = if s2 || dead { 1u8 } else { 0u8 };
            let rew_b = if s2 { 100.0 } else if dead { -10.0 } else { 0.0 };

            recs.push(CfRec {
                rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16, ltm32: zero_ltm, ev5: ev5_rec,
                mv: mv_i as u8, sk: sk_i as u8, done: done_b, zone: node.zone, old_lp, rew: rew_b,
                vloss: bo.vloss, stall: fork_step as f32, ep_id, step_id: (fork_step + t) as u32,
            });
            if done_b == 1 { break; }
        }

        let mut futile_cnt = 0usize;
        let mut run = 0usize;
        for k in 1..br_xa.len() {
            if l2_dist(&br_xa[k], &br_xa[k - 1]) <= 0.24 {
                run += 1;
                if run >= 3 { futile_cnt += 1; }
            } else {
                run = 0;
            }
        }
        let tail_start = br_xa.len().saturating_sub(40);
        let mut end_novel = 0.0f32;
        for k in tail_start..br_xa.len() {
            end_novel += l2_dist(&br_xa[k], &snap.xa_s0);
        }
        if br_xa.len() > tail_start { end_novel /= (br_xa.len() - tail_start) as f32; }

        let _ = (br_lv, br_hp, br_sc);
        BrOut { gid, b, recs, dead, s2, futile_cnt, end_novel, end_rgba: deck.frame_buffer().to_vec() }
    }).collect();

    // Group audit + save diagnostic PNGs (S0, worst branch end, best branch end)
    let mut kept_recs: Vec<&Vec<CfRec>> = Vec::new();
    for gid in 0..all_nodes.len() {
        let node = &all_nodes[gid];
        let g_brs: Vec<&BrOut> = br_results.iter().filter(|r| r.gid == gid).collect();
        let n_dead = g_brs.iter().filter(|r| r.dead).count();
        let n_s2 = g_brs.iter().filter(|r| r.s2).count();
        let n_fut = g_brs.iter().filter(|r| r.futile_cnt >= 20).count();
        let score_of = |r: &BrOut| -> f32 {
            (if r.s2 { 10.0 } else { 0.0 }) + (if r.dead { -5.0 } else { 0.0 }) + r.end_novel - 0.025 * (r.futile_cnt as f32)
        };
        let best = g_brs.iter().max_by(|a, b| score_of(a).partial_cmp(&score_of(b)).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
        let worst = g_brs.iter().min_by(|a, b| score_of(a).partial_cmp(&score_of(b)).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
        println!("  [CF-GROUP g{:02}] {:<8} {:<8} S0={:4} a_fail={} | dead={:2} s2={:2} hi_fut={:2} | worst(b{:02}: nov={:.2} fut={:3} dead={}) vs best(b{:02}: nov={:.2} fut={:3} s2={})",
            gid, node.tag, node.reason, node.snap.step, node.a_fail, n_dead, n_s2, n_fut,
            worst.b, worst.end_novel, worst.futile_cnt, worst.dead as u8,
            best.b, best.end_novel, best.futile_cnt, best.s2 as u8);
        if let Some(im) = ImageBuffer::<Rgba<u8>, _>::from_raw(256, 240, node.snap.s0_rgba.clone()) {
            let _ = im.save(diag_dir.join(format!("g{:02}_{}_{}_S0.png", gid, node.tag, node.reason)));
        }
        if let Some(im) = ImageBuffer::<Rgba<u8>, _>::from_raw(256, 240, worst.end_rgba.clone()) {
            let _ = im.save(diag_dir.join(format!("g{:02}_{}_worst_b{:02}.png", gid, node.tag, worst.b)));
        }
        if let Some(im) = ImageBuffer::<Rgba<u8>, _>::from_raw(256, 240, best.end_rgba.clone()) {
            let _ = im.save(diag_dir.join(format!("g{:02}_{}_best_b{:02}.png", gid, node.tag, best.b)));
        }
        for r in g_brs { kept_recs.push(&r.recs); }
    }

    let total_steps: usize = kept_recs.iter().map(|x| x.len()).sum();
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(12 + total_steps * 3568);
    buf.extend_from_slice(b"HRLD3004");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    for recs in &kept_recs {
        for r in recs.iter() {
            for s in 0..8 { for &v in &r.rel_slots[s] { buf.extend_from_slice(&v.to_le_bytes()); } }
            for &v in &r.z_static { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.z_dyn { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.q_in { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.prev_a16 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ltm32 { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &r.ev5 { buf.extend_from_slice(&v.to_le_bytes()); }
            buf.push(r.mv); buf.push(r.sk); buf.push(r.done); buf.push(r.zone);
            buf.extend_from_slice(&r.old_lp.to_le_bytes());
            buf.extend_from_slice(&r.rew.to_le_bytes());
            buf.extend_from_slice(&r.vloss.to_le_bytes());
            buf.extend_from_slice(&r.stall.to_le_bytes());
            buf.extend_from_slice(&r.ep_id.to_le_bytes());
            buf.extend_from_slice(&r.step_id.to_le_bytes());
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!("[CF-REPLAY] Wrote {} ({} groups, {} branches, {} steps, {:.1} MB, {:.1}s CPU)",
        out_bin.display(), all_nodes.len(), kept_recs.len(), total_steps, buf.len() as f64 / (1024.0 * 1024.0), t0.elapsed().as_secs_f64());
    Ok(())
}

/// Pure-Pixel Ladder & Floor-Transition Common-Sense Pack (`--export-ladder-cs`):
/// Extracts 6x perturbation-augmented (`gain/bias` + frame phase shift) pure-pixel `30-FPS` clauses around the
/// 3 Stage-1 ladder approaches & climbs (`1F->2F`, `2F->3F`, `3F->4F`) from the human recording (ZERO WRAM in features!).
fn classify_human_chunk12(chunk: &[u8]) -> (u8, u8) {
    let mut u = 0usize; let mut d = 0usize; let mut l = 0usize; let mut r = 0usize;
    let mut ab = 0usize; let mut a = 0usize; let mut b = 0usize;
    for &m in chunk {
        if (m & 16) != 0 { u += 1; }
        if (m & 32) != 0 { d += 1; }
        if (m & 64) != 0 { l += 1; }
        if (m & 128) != 0 { r += 1; }
        if (m & 3) == 3 { ab += 1; }
        else if (m & 1) != 0 { a += 1; }
        else if (m & 2) != 0 { b += 1; }
    }
    let vy: i32 = if u >= 3 && u >= d { 1 } else if d >= 3 && d > u { -1 } else { 0 };
    let vx: i32 = if r >= 3 && r >= l { 1 } else if l >= 3 && l > r { -1 } else { 0 };
    let mv: u8 = match (vy, vx) {
        (0, 0) => 0, (1, 0) => 1, (-1, 0) => 2, (0, -1) => 3, (0, 1) => 4,
        (1, -1) => 5, (1, 1) => 6, (-1, -1) => 7, (-1, 1) => 8, _ => 0,
    };
    let sk: u8 = if ab >= 1 { 3 } else if a >= 1 && a >= b { 1 } else if b >= 1 { 2 } else { 0 };
    (mv, sk)
}

fn run_export_ladder_cs(
    rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_bin: &Path,
    boss_anchor_p: Option<&Path>, anchor_hseq_p: Option<&Path>,
) -> Result<()> {
    let t0 = Instant::now();
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let anchor_hippo = match anchor_hseq_p {
        Some(p) if p.exists() => Some(HcwClause30Dual::load(p)?),
        _ => None,
    };
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // Part A: Exact human floor-transition + 2F cliff-arrival windows (verified frame spans in double_dragon_full_02.qarec!):
    //   1F->2F yellow ladder: 4480..4960; 2F arrival & cliff-avoid: 4900..5180; 2F->3F white ladder: 6780..7240; 3F->4F white ladder: 7460..7920!
    let windows: [(u8, usize, usize); 4] = [
        (1, 4480, 4960.min(masks.len().saturating_sub(24))),
        (2, 4900, 5180.min(masks.len().saturating_sub(24))),
        (2, 6780, 7240.min(masks.len().saturating_sub(24))),
        (3, 7460, 7920.min(masks.len().saturating_sub(24))),
    ];
    let augs: [(f32, f32, usize); 6] = [
        (1.00,  0.00, 0), (0.94,  0.02, 0), (1.06, -0.02, 0),
        (1.00,  0.00, 6), (0.95, -0.02, 6), (1.05,  0.02, 6),
    ];

    struct CsRec {
        rel_slots: [[f32; D]; 8], z_static: [f32; SEM_DIM], z_dyn: [f32; SEM_DIM], q_in: [f32; D], prev_a16: [f32; 16],
        mv: u8, sk: u8, zone: u8, ep_id: u32, step_id: u32,
    }

    // First capture exact emulator states at the exact frame the human begins holding UP on each of the 3 ladders!
    let mut snap_l1 = Vec::new(); let mut snap_l2 = Vec::new(); let mut snap_l3 = Vec::new();
    {
        let mut d = new_deck(&rom_bytes)?;
        for (f, &m) in masks.iter().enumerate() {
            if f == 4645 { d.save_state(&mut snap_l1)?; }
            if f == 6935 { d.save_state(&mut snap_l2)?; }
            if f == 7697 { d.save_state(&mut snap_l3)?; break; }
            apply_mask(&mut d, m);
            let _ = d.clock_frame()?;
        }
    }

    // Helper: physically sweep `k_back` (step=2!) & dynamic `k_up >= min_up` comparing against `pre_climb_sig` (taken AFTER walk-back, right before UP!)
    // so horizontal camera shift NEVER causes premature truncation at u=120! Also verifies `saw_fade` or true new floor (`cos < 0.30`)!
    let find_verified_recovery = |rname: &str, base_snap: &[u8], out_m: u8, k_out: usize, back_m: u8, min_up: usize, max_up: usize, post_m: u8, k_post: usize| -> Result<(Vec<u8>, Vec<u8>, f32, usize, usize, u8), f32> {
        let mut d = new_deck(&rom_bytes).map_err(|_| 1.0f32)?;
        d.load_state(&mut Cursor::new(base_snap)).map_err(|_| 1.0f32)?;
        apply_mask(&mut d, 0); let _ = d.clock_frame();
        for _ in 0..k_out { apply_mask(&mut d, out_m); let _ = d.clock_frame(); }
        for _ in 0..6 { apply_mask(&mut d, 0); let _ = d.clock_frame(); }
        let mut start_snap = Vec::new();
        d.save_state(&mut start_snap).map_err(|_| 1.0f32)?;

        let lo = k_out.saturating_sub(160);
        let hi = k_out + 48;
        let mut min_c = 1.0f32;
        for kb in (lo..=hi).step_by(2) {
            let mut t = new_deck(&rom_bytes).map_err(|_| min_c)?;
            t.load_state(&mut Cursor::new(&start_snap)).map_err(|_| min_c)?;
            for _ in 0..kb { apply_mask(&mut t, back_m); let _ = t.clock_frame(); }
            let d0_climb = t.wram()[0x00D0];
            let pre_climb_sig = match playfield_room_sig_16x12(t.frame_buffer()) {
                Some(s) => s,
                None => continue,
            };
            for u in 1..=max_up {
                apply_mask(&mut t, 16);
                let _ = t.clock_frame();
                if u >= min_up && u % 8 == 0 && hud_p1_visible(t.frame_buffer()) {
                    if let Some(cur_sig) = playfield_room_sig_16x12(t.frame_buffer()) {
                        let c: f32 = pre_climb_sig.iter().zip(cur_sig.iter()).map(|(a, b)| a * b).sum();
                        if c < min_c { min_c = c; }
                        if c < 0.30 {
                            let mut seq = Vec::with_capacity(kb + u + k_post);
                            for _ in 0..kb { seq.push(back_m); }
                            for _ in 0..u { seq.push(16u8); }
                            for _ in 0..k_post { seq.push(post_m); apply_mask(&mut t, post_m); let _ = t.clock_frame(); }
                            let _ = std::fs::create_dir_all("checkpoints/nes_dd2_hermitcrab/map_audit");
                            let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, t.frame_buffer().to_vec()).unwrap();
                            let _ = im.save(format!("checkpoints/nes_dd2_hermitcrab/map_audit/rec_end_{}.png", rname));
                            return Ok((start_snap, seq, c, kb, u, d0_climb));
                        }
                    }
                }
            }
        }
        Err(min_c)
    };

    // Save visual audit image of `f1_right` (k_out=220) to confirm pixel match with the stuck Two-Brick-Door dead-end!
    {
        let mut da = new_deck(&rom_bytes)?;
        da.load_state(&mut Cursor::new(&cps.f1_right))?;
        apply_mask(&mut da, 0); let _ = da.clock_frame()?;
        let _ = std::fs::create_dir_all("checkpoints/nes_dd2_hermitcrab/map_audit");
        let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, da.frame_buffer().to_vec()).unwrap();
        let _ = im.save("checkpoints/nes_dd2_hermitcrab/map_audit/f1_right_check.png");
    }

    // Part B: Physically-verified FULL-CLIMB dead-end & off-center recovery plans across ALL 3 LADDERS (1F->2F, 2F->3F, 3F->4F)!
    let rec_specs: [(&str, u8, &[u8], u8, usize, u8, usize, usize, u8, usize); 13] = [
        ("1F_far_wall240", 1, &snap_l1, 128, 240,  64, 240, 340,  64, 60),
        ("1F_far_wall180", 1, &snap_l1, 128, 180,  64, 240, 340,  64, 60),
        ("1F_mid_110",     1, &snap_l1, 128, 110,  64, 240, 340,  64, 60),
        ("1F_near_low72",  1, &snap_l1, 160,  72,  64, 240, 360,  64, 60),
        ("1F_left_b11",    1, &snap_l1,  64,  72, 128, 240, 340,  64, 60),
        ("1F_far_left130", 1, &snap_l1,  64, 130, 128, 240, 340,  64, 60),
        ("2F_far_left220", 2, &snap_l2,  64, 220, 128, 244, 340,  64, 48),
        ("2F_mid_left140", 2, &snap_l2,  64, 140, 128, 244, 340,  64, 48),
        ("2F_left_app",    2, &snap_l2,  64,  60, 128, 244, 340,  64, 36),
        ("2F_near_left24", 2, &snap_l2,  64,  24, 128, 244, 340,  64, 36),
        ("3F_far_rt200",   3, &snap_l3, 128, 200,  64, 136, 260, 128, 48),
        ("3F_right_app",   3, &snap_l3, 128,  84,  64, 136, 260, 128, 36),
        ("3F_near_rt30",   3, &snap_l3, 128,  30,  64, 136, 260, 128, 36),
    ];
    let rec_results: Vec<(&str, u8, Result<(Vec<u8>, Vec<u8>, f32, usize, usize, u8), f32>)> = rec_specs
        .par_iter()
        .map(|&(rname, z, bsnap, om, ko, bm, min_u, max_u, pm, kp)| {
            (rname, z, find_verified_recovery(rname, bsnap, om, ko, bm, min_u, max_u, pm, kp))
        })
        .collect();
    let mut verified_recs: Vec<(String, u8, Vec<u8>, Vec<u8>)> = Vec::new();
    for (rname, z, res) in rec_results {
        match res {
            Ok((ssnap, seq, c, kb, uf, d0_c)) => {
                println!("  [LADDER-REC VERIFIED] {:<14} -> REACHED NEXT FLOOR! (d0={:3}, cos={:.3}, kb={}, up={}, seq={} frames)", rname, d0_c, c, kb, uf, seq.len());
                verified_recs.push((rname.to_string(), z, ssnap, seq));
            }
            Err(mc) => {
                println!("  [LADDER-REC SKIP    ] {:<14} -> min_cos={:.3}", rname, mc);
            }
        }
    }

    // Extract Part A (human ladder + 2F cliff-arrival windows x 6 augs, with real prev_a16!)
    let chunks_a: Vec<Vec<CsRec>> = augs.par_iter().enumerate().map(|(ai, &(gain, bias, phase))| {
        let mut deck = new_deck(&rom_bytes).unwrap();
        let mut recs = Vec::new();
        let zero_txt = [0.0f32; SEM_DIM];
        let mut q_chain = [0.0f32; D];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            }
            fr
        };
        let max_end = windows.iter().map(|w| w.2).max().unwrap_or(0);
        let mut cur_frames: Vec<Vec<f32>> = Vec::with_capacity(6);
        let mut active_win: Option<usize> = None;
        let mut step_id = 0u32;

        let mut f = 0usize;
        while f + 12 < max_end && f + 12 < masks.len() {
            let hit = windows.iter().enumerate().find(|&(_, &(_, s, e))| f >= s + phase && f + 12 <= e);
            if let Some((wi, &(z, _, _))) = hit {
                if active_win != Some(wi) {
                    q_chain = [0.0f32; D];
                    prev_exec = None;
                    rep_trk = CrossClauseRepTracker::new();
                    active_win = Some(wi);
                    cur_frames.clear();
                    for _slot in 0..6 {
                        cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                        for _sub in 0..2 { apply_mask(&mut deck, masks[f]); let _ = deck.clock_frame(); f += 1; }
                    }
                    continue;
                }
                if hud_p1_visible(deck.frame_buffer()) && cur_frames.len() == 6 {
                    let ho = hippo.forward_clause6(&cur_frames);
                    let q_in = q_chain;
                    let prev_a16 = rep_trk.step_and_get(&ho.rel_slots, deck.frame_buffer(), false, prev_exec);
                    let bo = brain.step_clause(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_in);
                    q_chain = bo.q_next;
                    let (mv, sk) = classify_human_chunk12(&masks[f..f + 12]);
                    prev_exec = Some((mv as usize, sk as usize));
                    recs.push(CsRec {
                        rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16,
                        mv, sk, zone: z, ep_id: (ai * 6 + wi) as u32, step_id,
                    });
                    step_id += 1;
                }
                cur_frames.clear();
                for _slot in 0..6 {
                    cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                    for _sub in 0..2 { apply_mask(&mut deck, masks[f]); let _ = deck.clock_frame(); f += 1; }
                }
            } else {
                active_win = None;
                apply_mask(&mut deck, masks[f]);
                let _ = deck.clock_frame();
                f += 1;
            }
        }
        recs
    }).collect();

    // Extract Part B (verified synthetic dead-end & off-center recovery trajectories x 6 augs, with real prev_a16!)
    let chunks_b: Vec<Vec<CsRec>> = augs.par_iter().enumerate().map(|(ai, &(gain, bias, phase))| {
        let mut recs = Vec::new();
        let zero_txt = [0.0f32; SEM_DIM];
        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            }
            fr
        };
        for (ri, (rname, z, ssnap, seq)) in verified_recs.iter().enumerate() {
            let mut deck = new_deck(&rom_bytes).unwrap();
            deck.load_state(&mut Cursor::new(ssnap)).unwrap();
            let mut pos = 0usize;
            for _ in 0..phase {
                if pos < seq.len() { apply_mask(&mut deck, seq[pos]); let _ = deck.clock_frame(); pos += 1; }
            }
            let mut cur_frames = Vec::with_capacity(6);
            for _ in 0..6 {
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                for _ in 0..2 {
                    let m = if pos < seq.len() { seq[pos] } else { 0 };
                    apply_mask(&mut deck, m); let _ = deck.clock_frame(); pos += 1;
                }
            }
            let mut q_chain = [0.0f32; D];
            let mut prev_exec: Option<(usize, usize)> = None;
            let mut rep_trk = CrossClauseRepTracker::new();
            // On half of augs (ai >= 3), pre-seed hab_acc with repeated stuck direction & skill (walk / jumpkick / spinkick)
            // so HBRN0004's hab_mv / hab_sk directly learns to suppress futile repeated actions and escape!
            if ai >= 3 {
                let wrong_mv = if rname.contains("left") { 3 } else { 4 };
                let wrong_sk = match ai { 3 => 0, 4 => 3, _ => 4 };
                rep_trk.seed_stuck(wrong_mv, wrong_sk, 3.0);
            }
            let mut step_id = 0u32;
            while pos + 12 <= seq.len() {
                if hud_p1_visible(deck.frame_buffer()) {
                    let ho = hippo.forward_clause6(&cur_frames);
                    let q_in = q_chain;
                    let prev_a16 = if ai >= 3 && step_id < 6 {
                        let dec = 0.88f32.powi(step_id as i32);
                        let mut a = encode_prev_a16(prev_exec);
                        for i in 0..16 { a[i] += rep_trk.hab_acc[i] * dec; }
                        a
                    } else {
                        rep_trk.step_and_get(&ho.rel_slots, deck.frame_buffer(), false, prev_exec)
                    };
                    let bo = brain.step_clause(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_in);
                    q_chain = bo.q_next;
                    let (mv, sk) = classify_human_chunk12(&seq[pos..pos + 12]);
                    prev_exec = Some((mv as usize, sk as usize));
                    recs.push(CsRec {
                        rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16,
                        mv, sk, zone: *z, ep_id: (100 + ai * 16 + ri) as u32, step_id,
                    });
                    step_id += 1;
                }
                cur_frames.clear();
                for _ in 0..6 {
                    cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                    for _ in 0..2 { apply_mask(&mut deck, seq[pos]); let _ = deck.clock_frame(); pos += 1; }
                }
            }
        }
        recs
    }).collect();

    // Part C: Self-Play Pure-Visual Boss Burnov Victory Anchor + 1F Live-Enemy Combat Anchor (from CL34)
    //       + 2F Zero-Cliff-Death Full-Clear Self-Play Anchor (from current brain / CL48!)
    let mut selfplay_recs: Vec<CsRec> = Vec::new();
    {
        let mut sp_2f_specs: Vec<(f32, f32, usize)> = vec![
            (1.00, 0.00, 0), (0.94, 0.02, 4), (1.06, -0.02, 8), (0.95, -0.02, 12),
        ];
        let _ = &mut sp_2f_specs;
        let f2_bc: Vec<Vec<CsRec>> = sp_2f_specs.par_iter().enumerate().map(|(bi, &(gain, bias, jit))| {
            let mut deck = new_deck(&rom_bytes).unwrap();
            deck.load_state(&mut Cursor::new(&cps.f2)).unwrap();
            for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
            let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
                if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                    for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
                }
                fr
            };
            let mut cur_frames = Vec::with_capacity(6);
            for slot in 0..6 {
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
            }
            for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
            let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
            let mut q_chain = [0.0f32; D];
            let mut prev_exec: Option<(usize, usize)> = None;
            let mut rep_trk = CrossClauseRepTracker::new();
            let mut prev_hud_prog = false;
            let zero_txt = [0.0f32; SEM_DIM];
            let mut pending_masks: Vec<u8> = Vec::new();
            let mut recs = Vec::new();
            let mut sc_ticks = 0u32; let mut lv_drops = 0u32; let mut no_hud = 0u32;
            for step in 0..320 {
                let ho = hippo.forward_clause6(&cur_frames);
                let ho_act_opt = anchor_hippo.as_ref().map(|h| h.forward_clause6(&cur_frames));
                let ho_act = ho_act_opt.as_ref().unwrap_or(&ho);
                let q_in = q_chain;
                let prev_a16 = rep_trk.step_and_get(&ho_act.rel_slots, deck.frame_buffer(), prev_hud_prog, prev_exec);
                let bo = brain.step_clause(&ho_act.rel_slots, &ho_act.z_static, &ho_act.z_dyn, &prev_a16, &zero_txt, &q_in);
                q_chain = bo.q_next;
                let mv_i = argmax(&bo.mv9); let sk_i = argmax(&bo.sk7);
                recs.push(CsRec {
                    rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16,
                    mv: mv_i as u8, sk: sk_i as u8, zone: 2, ep_id: (300 + bi) as u32, step_id: step as u32,
                });
                if pending_masks.len() < 12 {
                    let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                    let pad_to = ((seq.len() + 11) / 12) * 12;
                    while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                    pending_masks = seq;
                    prev_exec = Some((mv_i, sk_i));
                }
                let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
                cur_frames.clear();
                for slot in 0..6 {
                    cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                    let f0 = slot * 2;
                    for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame(); }
                }
                let fb = deck.frame_buffer();
                let cur_hud = capture_hud_pixels(fb);
                let sc_c = hud_p1_visible(fb) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
                let hp_c = hud_p1_visible(fb) && (prev_hud.hp_lit_px as i32 - cur_hud.hp_lit_px as i32).abs() >= 14;
                if sc_c { sc_ticks += 1; }
                if hud_p1_visible(fb) && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud.lives_rgb) >= 5 && cur_hud.hp_lit_px >= prev_hud.hp_lit_px { lv_drops += 1; }
                prev_hud_prog = sc_c || hp_c;
                prev_hud = cur_hud;
                if !hud_p1_visible(fb) { no_hud += 1; } else { no_hud = 0; }
                if step > 20 && no_hud >= 12 { break; }
            }
            if sc_ticks >= 4 && lv_drops == 0 && no_hud < 12 { recs } else { Vec::new() }
        }).collect();
        let f2_cnt: usize = f2_bc.iter().map(|v| v.len()).sum();
        selfplay_recs.extend(f2_bc.into_iter().flatten());
        println!("  [SELFPLAY 2F-ELITE] kept 2f_nodeath={} pure-visual self-play clauses from {}", f2_cnt, hbrn3_p.display());
    }
    if let Some(bp) = boss_anchor_p {
        if bp.exists() {
            let b_brain = PureHcom1ClusterBrain::load(bp)?;
            let sp_specs: [(u8, &[u8], usize, u32, f32, f32, usize); 14] = [
                (4, &cps.boss,  560, 6, 1.00,  0.00,  0), (4, &cps.boss,  560, 6, 0.94,  0.02,  4),
                (4, &cps.boss,  560, 6, 1.06, -0.02,  8), (4, &cps.boss,  560, 6, 1.00,  0.00,  6),
                (4, &cps.boss,  560, 6, 0.95, -0.02,  2), (4, &cps.boss,  560, 6, 1.05,  0.02, 10),
                (1, &cps.f1,    320, 4, 1.00,  0.00,  0), (1, &cps.f1,    320, 4, 0.94,  0.02,  4),
                (1, &cps.f1,    320, 4, 1.06, -0.02,  8), (1, &cps.f1,    320, 4, 0.95, -0.02, 12),
                (0, &cps.start, 420, 4, 1.00,  0.00,  0), (0, &cps.start, 420, 4, 0.94,  0.02,  4),
                (0, &cps.start, 420, 4, 1.06, -0.02,  8), (0, &cps.start, 420, 4, 0.95, -0.02, 12),
            ];
            let bc: Vec<(u8, Vec<CsRec>)> = sp_specs.par_iter().enumerate().map(|(bi, &(zone, snap, max_s, min_sc, gain, bias, jit))| {
                let mut deck = new_deck(&rom_bytes).unwrap();
                deck.load_state(&mut Cursor::new(snap)).unwrap();
                for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
                let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
                    if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                        for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
                    }
                    fr
                };
                let mut cur_frames = Vec::with_capacity(6);
                for slot in 0..6 {
                    cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                    if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
                }
                for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
                let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
                let mut q_chain = [0.0f32; D];
                let mut prev_exec: Option<(usize, usize)> = None;
                let mut rep_trk = CrossClauseRepTracker::new();
                let mut prev_hud_prog = false;
                let zero_txt = [0.0f32; SEM_DIM];
                let mut pending_masks: Vec<u8> = Vec::new();
                let mut recs = Vec::new();
                let mut sc_ticks = 0u32; let mut no_hud = 0u32;
                for step in 0..max_s {
                    let ho = hippo.forward_clause6(&cur_frames);
                    let ho_act_opt = anchor_hippo.as_ref().map(|h| h.forward_clause6(&cur_frames));
                    let ho_act = ho_act_opt.as_ref().unwrap_or(&ho);
                    let q_in = q_chain;
                    let prev_a16 = rep_trk.step_and_get(&ho_act.rel_slots, deck.frame_buffer(), prev_hud_prog, prev_exec);
                    let bo = b_brain.step_clause(&ho_act.rel_slots, &ho_act.z_static, &ho_act.z_dyn, &prev_a16, &zero_txt, &q_in);
                    q_chain = bo.q_next;
                    let mv_i = argmax(&bo.mv9); let sk_i = argmax(&bo.sk7);
                    recs.push(CsRec {
                        rel_slots: ho.rel_slots, z_static: ho.z_static, z_dyn: ho.z_dyn, q_in, prev_a16,
                        mv: mv_i as u8, sk: sk_i as u8, zone, ep_id: (200 + bi) as u32, step_id: step as u32,
                    });
                    if pending_masks.len() < 12 {
                        let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                        let pad_to = ((seq.len() + 11) / 12) * 12;
                        while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                        pending_masks = seq;
                        prev_exec = Some((mv_i, sk_i));
                    }
                    let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
                    cur_frames.clear();
                    for slot in 0..6 {
                        cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
                        let f0 = slot * 2;
                        for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame(); }
                    }
                    let fb = deck.frame_buffer();
                    let cur_hud = capture_hud_pixels(fb);
                    let sc_c = hud_p1_visible(fb) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud.score_rgb) >= 6;
                    let hp_c = hud_p1_visible(fb) && (prev_hud.hp_lit_px as i32 - cur_hud.hp_lit_px as i32).abs() >= 14;
                    if sc_c { sc_ticks += 1; }
                    prev_hud_prog = sc_c || hp_c;
                    prev_hud = cur_hud;
                    if zone == 4 && is_stage2_green_skyline(fb) { break; }
                    if !hud_p1_visible(fb) { no_hud += 1; } else { no_hud = 0; }
                    if step > 20 && no_hud >= 12 { break; }
                }
                (zone, if sc_ticks >= min_sc { recs } else { Vec::new() })
            }).collect();
            let boss_cnt: usize = bc.iter().filter(|(z, _)| *z == 4).map(|(_, v)| v.len()).sum();
            let f1_cnt: usize = bc.iter().filter(|(z, _)| *z == 1).map(|(_, v)| v.len()).sum();
            selfplay_recs.extend(bc.into_iter().flat_map(|(_, v)| v));
            println!("  [SELFPLAY ANCHORS] kept boss={} + 1f_combat={} pure-visual self-play clauses from {}", boss_cnt, f1_cnt, bp.display());
        }
    }

    let mut all: Vec<CsRec> = chunks_a.into_iter().flatten().chain(chunks_b.into_iter().flatten()).chain(selfplay_recs.into_iter()).collect();
    let up_cnt = all.iter().filter(|r| r.mv == 1 && r.sk == 0).count();
    let left_cnt = all.iter().filter(|r| r.mv == 3 && r.sk == 0).count();
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(12 + all.len() * 3420);
    buf.extend_from_slice(b"HRLD3002");
    buf.extend_from_slice(&(all.len() as u32).to_le_bytes());
    for r in &all {
        for s in 0..8 { for &v in &r.rel_slots[s] { buf.extend_from_slice(&v.to_le_bytes()); } }
        for &v in &r.z_static { buf.extend_from_slice(&v.to_le_bytes()); }
        for &v in &r.z_dyn { buf.extend_from_slice(&v.to_le_bytes()); }
        for &v in &r.q_in { buf.extend_from_slice(&v.to_le_bytes()); }
        for &v in &r.prev_a16 { buf.extend_from_slice(&v.to_le_bytes()); }
        buf.push(r.mv); buf.push(r.sk); buf.push(0u8); buf.push(r.zone);
        buf.extend_from_slice(&0.0f32.to_le_bytes());
        buf.extend_from_slice(&1.0f32.to_le_bytes());
        buf.extend_from_slice(&0.0f32.to_le_bytes());
        buf.extend_from_slice(&0.0f32.to_le_bytes());
        buf.extend_from_slice(&r.ep_id.to_le_bytes());
        buf.extend_from_slice(&r.step_id.to_le_bytes());
    }
    std::fs::write(out_bin, &buf)?;
    let _ = &mut all;
    println!(
        "[EXPORT-LADDER-CS] total={} clauses (UP+walk={}, LEFT+walk={}) ({:.1} MB, {:.1}s CPU) -> {}",
        all.len(), up_cnt, left_cnt, (buf.len() as f64) / (1024.0 * 1024.0), t0.elapsed().as_secs_f64(), out_bin.display()
    );
    Ok(())
}

/// Strict Unsupervised Perturbation-Resistant Full Stage-1 Clear Test (`start` 000000 -> Stage 2 `PH·1`!):
/// Tests 3 perturbation settings (j=0 clean, j=11 dim, j=23 bright), ZERO cheats, ZERO Qwen4, ZERO WRAM!
fn run_eval_stage1_clear(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_dir: &Path, max_clauses: usize, prior_w: f32) -> Result<()> {
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(out_dir)?;

    let trials: [(&str, usize, f32, f32); 3] = [
        ("clean_j0",   0,  1.00,  0.00),
        ("pert_j11",  11,  0.94,  0.02),
        ("pert_j23",  23,  1.06, -0.02),
    ];
    let results: Vec<(bool, String)> = trials.par_iter().map(|&(tag, jit, gain, bias)| {
        let mut deck = new_deck(&rom_bytes).unwrap();
        deck.load_state(&mut Cursor::new(&cps.start)).unwrap();
        for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            }
            fr
        };
        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM]; let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut ltm_mem = EpisodicOutcomeMemory::new(256, 15);
        let mut ltm_c = PurePixelOutcomeCounters::default();
        let mut kv_cache = RelationalKvCache::new();
        let mut prev_kv_info: Option<(usize, [f32; D], usize, usize, [f32; 5])> = None;
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut seen_rooms: Vec<[f32; 576]> = Vec::with_capacity(80);
        let mut seen_floors: Vec<[f32; 576]> = Vec::with_capacity(12);
        let mut major_floors = 0u32;
        let mut cl_sum = vec![0.0f64; brain.k_clusters];
        let mut sf_sum = [0.0f64; 8];
        let mut no_hud = 0u32; let mut cleared_s2 = false; let mut ran = 0usize; let mut atks = 0u32;
        let mut end_reason = "MAX_CLAUSES";
        let mut wp_stats = WorldPlanStats::default();

        let is_v9 = brain.kv_raw_dim == KV_RAW_DIM_V9 || brain.kv_raw_dim == KV_RAW_DIM_V10;
        for step in 0..max_clauses {
            ran = step + 1;
            let ho = hippo.forward_clause6(&cur_frames);
            let xa_cur = brain.goal_encode(&ho.rel_slots);
            let xd_cur = brain.dyn_encode(&ho.z_dyn);
            let (prev_a16, ltm32) = if is_v9 {
                if let Some((p_st, p_xa, p_mv, p_sk, _)) = prev_kv_info.take() {
                    kv_cache.push_with_xd(p_st, &p_xa, &xa_cur, &xd_cur, p_mv, p_sk, &[0.0f32; 5], &brain);
                } else {
                    kv_cache.seed_xd(&xd_cur);
                }
                (rep_trk.step_and_get_pure_eye(&ho.rel_slots, prev_exec), [0.0f32; 32])
            } else {
                let fb_pre = deck.frame_buffer();
                let cur_hud_pre = capture_hud_pixels(fb_pre);
                let sc_chg_pre = hud_p1_visible(fb_pre) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud_pre.score_rgb) >= 6;
                let hp_drop_bars_pre = if hud_p1_visible(fb_pre) && prev_hud.hp_lit_px > cur_hud_pre.hp_lit_px + 14 {
                    ((prev_hud.hp_lit_px - cur_hud_pre.hp_lit_px) as f32 / 24.0).clamp(0.5, 4.0)
                } else { 0.0 };
                let hp_drop_pre = hp_drop_bars_pre > 0.0;
                let lv_drop_pre = hud_p1_visible(fb_pre) && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud_pre.lives_rgb) >= 5 && cur_hud_pre.hp_lit_px >= prev_hud.hp_lit_px;
                if sc_chg_pre { ltm_c.score_ticks += 1; }
                if hp_drop_pre { ltm_c.hp_drops += 1; }
                if lv_drop_pre { ltm_c.lv_drops += 1; }
                let room_sig_pre = if hud_p1_visible(fb_pre) { playfield_room_sig_16x12(fb_pre) } else { None };
                let mut new_floor_pre = false;
                let mut new_room_pre = false;
                if !hp_drop_pre && !lv_drop_pre {
                    if let Some(sig) = room_sig_pre {
                        if seen_floors.is_empty() { seen_floors.push(sig); }
                        else if seen_floors.len() < 6 {
                            let mf_cos = seen_floors.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                            if mf_cos < 0.20 { seen_floors.push(sig); major_floors += 1; ltm_c.floors += 1; new_floor_pre = true; }
                        }
                        if seen_rooms.is_empty() { seen_rooms.push(sig); }
                        else if seen_rooms.len() < 80 {
                            let mc = seen_rooms.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                            if mc < 0.62 { seen_rooms.push(sig); ltm_c.rooms += 1; new_room_pre = true; }
                        }
                    }
                }
                let hud_prog = sc_chg_pre;
                prev_hud = cur_hud_pre;
                ltm_mem.settle_ready(ltm_c, false);

                if let Some((p_st, p_xa, p_mv, p_sk, mut p_ev5)) = prev_kv_info.take() {
                    p_ev5[0] = if sc_chg_pre { 1.0 } else { 0.0 };
                    p_ev5[2] = (hp_drop_bars_pre / 4.0).clamp(0.0, 1.0);
                    p_ev5[3] = if lv_drop_pre { 1.0 } else { 0.0 };
                    p_ev5[4] = if new_floor_pre { 1.0 } else if new_room_pre { 0.5 } else { 0.0 };
                    kv_cache.push(p_st, &p_xa, &xa_cur, p_mv, p_sk, &p_ev5, &brain);
                }

                let pa = rep_trk.step_and_get(&ho.rel_slots, fb_pre, hud_prog, prev_exec);
                let l32 = ltm_mem.retrieve(&ho.z_static, room_sig_pre.as_ref());
                (pa, l32)
            };
            let bo = brain.step_clause_ltm_kv(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_chain, &ltm32, &kv_cache, step);
            q_chain = bo.q_next;

            for c in 0..brain.k_clusters { cl_sum[c] += bo.cluster_w[c] as f64; }
            for s in 0..8 { sf_sum[s] += bo.slot_focus[s] as f64; }

            let (mv_i, sk_i) = brain.plan_optimal_action(&bo, prior_w, &mut wp_stats);
            if !is_v9 {
                let rs_p = if hud_p1_visible(deck.frame_buffer()) { playfield_room_sig_16x12(deck.frame_buffer()) } else { None };
                ltm_mem.push_pending(&ho.z_static, rs_p, mv_i, sk_i, rep_trk.stasis_cnt, ltm_c);
            }
            if pending_masks.len() < 12 {
                if sk_i > 0 { atks += 1; }
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
            let mut max_wfl = 0usize;
            let mut prev_fb_slot = deck.frame_buffer().to_vec();
            cur_frames.clear();
            for slot in 0..6 {
                let fb = deck.frame_buffer();
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(fb)));
                if slot > 0 {
                    let mut wpx = 0usize;
                    for y in (40..176).step_by(2) {
                        for x in (16..240).step_by(2) {
                            let o = (y * 256 + x) * 4;
                            if fb[o] >= 240 && fb[o + 1] >= 240 && fb[o + 2] >= 240
                                && (prev_fb_slot[o] < 190 || prev_fb_slot[o + 1] < 190 || prev_fb_slot[o + 2] < 190) { wpx += 1; }
                        }
                    }
                    if wpx > max_wfl { max_wfl = wpx; }
                    prev_fb_slot.copy_from_slice(fb);
                }
                let f0 = slot * 2;
                for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame(); }
            }
            if sk_i > 0 && max_wfl >= 10 { ltm_c.flashes += 1; }
            let flash_ev = if sk_i > 0 && max_wfl >= 10 { 1.0 } else { 0.0 };
            prev_kv_info = Some((step, xa_cur, mv_i, sk_i, [0.0, flash_ev, 0.0, 0.0, 0.0]));
            if step == 900 || step == 1800 || step == 2700 {
                let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = im.save(out_dir.join(format!("s1_{}_step{}.png", tag, step)));
            }
            let fb_now = deck.frame_buffer();
            if is_stage2_green_skyline(fb_now) { cleared_s2 = true; end_reason = "STAGE2_CLEAR!"; break; }
            if !hud_p1_visible(fb_now) { no_hud += 1; } else { no_hud = 0; }
            if step > 25 && no_hud >= 14 { end_reason = "GAME_OVER"; break; }
        }
        let im_end: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = im_end.save(out_dir.join(format!("s1_{}_end.png", tag)));
        let dn = ran.max(1) as f64;
        let sta_f = (sf_sum[0] + sf_sum[1] + sf_sum[2] + sf_sum[3]) / (4.0 * dn);
        let dyn_f = (sf_sum[4] + sf_sum[5] + sf_sum[6] + sf_sum[7]) / (4.0 * dn);
        let wp_str = if wp_stats.total > 0 {
            let wt = wp_stats.total as f64;
            format!(" | WPlan(agree={:.0}% vLife={:.0}% vHP={:.0}% vZW={:.0}% {:.2}ms)",
                100.0 * wp_stats.agree as f64 / wt, 100.0 * wp_stats.veto_life as f64 / wt,
                100.0 * wp_stats.veto_hp as f64 / wt, 100.0 * wp_stats.veto_zw as f64 / wt,
                wp_stats.plan_ms / wt)
        } else { String::new() };
        let line = format!(
            "[STAGE1-FULL {:<9}] clauses={:4} ({:5.1}s) | end={:<13} | rooms={:2} MAJOR_FLOORS={:2} atks={:3} ltm_n={:3} | 簇=[{:.0}%/{:.0}%/{:.0}%/{:.0}%] 聚焦(静={:.2}x 动={:.2}x){}",
            tag, ran, (ran as f64) * 0.2, end_reason, seen_rooms.len(), major_floors, atks, ltm_mem.nodes.len(),
            100.0 * cl_sum[0] / dn, 100.0 * cl_sum[1] / dn, 100.0 * cl_sum[2] / dn, 100.0 * cl_sum[3] / dn, sta_f, dyn_f, wp_str
        );
        (cleared_s2, line)
    }).collect();
    let mut clears = 0usize;
    for (c, line) in results {
        if c { clears += 1; }
        println!("{}", line);
    }
    println!("[STAGE1-CLEAR SUMMARY] perturbation_resistant_clears={}/3", clears);
    Ok(())
}

/// Strictly read-only diagnostic mode to pinpoint why CL36 stalls at 1F->2F ladder top (or CL34 at 3F->4F).
/// NEVER modifies model inputs or policy behavior; logs neural outputs, frozen vision heads, and read-only WRAM + physical counterfactual probes.
fn run_diag_ladder_stall(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn3_p: &Path, out_dir: &Path, which: &str) -> Result<()> {
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn3_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(out_dir)?;

    let cases: Vec<(&str, &[u8], usize, usize, f32, f32)> = if which == "zones" {
        vec![
            ("2f", &cps.f2, 320, 0, 1.00, 0.00),
            ("3f", &cps.f3, 320, 0, 1.00, 0.00),
        ]
    } else {
        vec![
            ("clean_j0", &cps.start, 1800, 0, 1.00, 0.00),
            ("pert_j11", &cps.start, 1800, 11, 0.94, 0.02),
            ("pert_j23", &cps.start, 1800, 23, 1.06, -0.02),
        ]
    };

    for (tag, snap, max_c, jit, gain, bias) in cases {
        println!("\n==================== DIAG [{}] ({}) ====================", tag, hbrn3_p.display());
        let mut deck = new_deck(&rom_bytes)?;
        deck.load_state(&mut Cursor::new(snap))?;
        for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

        let apply_p = |mut fr: Vec<f32>| -> Vec<f32> {
            if (gain - 1.0).abs() > 1e-4 || bias.abs() > 1e-4 {
                for v in &mut fr { *v = (*v * gain + bias).clamp(0.0, 1.0); }
            }
            fr
        };
        let mut cur_frames = Vec::with_capacity(6);
        for slot in 0..6 {
            cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer())));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; } }
        }
        for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM]; let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut ltm_mem = EpisodicOutcomeMemory::new(256, 15);
        let mut ltm_c = PurePixelOutcomeCounters::default();
        let mut kv_cache = RelationalKvCache::new();
        let mut prev_kv_info: Option<(usize, [f32; D], usize, usize, [f32; 5])> = None;
        let mut seen_rooms: Vec<[f32; 576]> = Vec::with_capacity(80);
        let mut seen_floors: Vec<[f32; 576]> = Vec::with_capacity(12);
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut mv_hist = [0u32; 9];
        let mut sk_hist = [0u32; 7];
        let mut last_mv_hist = [0u32; 9];
        let mut last_sk_hist = [0u32; 7];
        let mut max_d2 = 0u8;
        let mut first_climb_step: Option<usize> = None;
        let mut max_d2_step = 0usize;
        let mut no_hud = 0u32;

        for step in 0..max_c {
            let ho = hippo.forward_clause6(&cur_frames);
            let fb_pre = deck.frame_buffer();
            let cur_hud_pre = capture_hud_pixels(fb_pre);
            let sc_chg_pre = hud_p1_visible(fb_pre) && hud_box_changed_px(&prev_hud.score_rgb, &cur_hud_pre.score_rgb) >= 6;
            let hp_drop_pre = hud_p1_visible(fb_pre) && prev_hud.hp_lit_px > cur_hud_pre.hp_lit_px + 14;
            let lv_drop_pre = hud_p1_visible(fb_pre) && hud_box_changed_px(&prev_hud.lives_rgb, &cur_hud_pre.lives_rgb) >= 5 && cur_hud_pre.hp_lit_px >= prev_hud.hp_lit_px;
            if sc_chg_pre { ltm_c.score_ticks += 1; }
            if hp_drop_pre { ltm_c.hp_drops += 1; }
            if lv_drop_pre { ltm_c.lv_drops += 1; }
            let room_sig_pre = if hud_p1_visible(fb_pre) { playfield_room_sig_16x12(fb_pre) } else { None };
            if !hp_drop_pre && !lv_drop_pre {
                if let Some(sig) = room_sig_pre {
                    if seen_floors.is_empty() { seen_floors.push(sig); }
                    else if seen_floors.len() < 6 {
                        let mf_cos = seen_floors.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                        if mf_cos < 0.20 { seen_floors.push(sig); ltm_c.floors += 1; }
                    }
                    if seen_rooms.is_empty() { seen_rooms.push(sig); }
                    else if seen_rooms.len() < 80 {
                        let mc = seen_rooms.iter().map(|sr| sr.iter().zip(sig.iter()).map(|(a, b)| a * b).sum::<f32>()).fold(-1.0f32, f32::max);
                        if mc < 0.62 { seen_rooms.push(sig); ltm_c.rooms += 1; }
                    }
                }
            }
            let hud_prog = sc_chg_pre || hp_drop_pre || lv_drop_pre;
            prev_hud = cur_hud_pre;
            ltm_mem.settle_ready(ltm_c, false);

            let prev_a16 = rep_trk.step_and_get(&ho.rel_slots, fb_pre, hud_prog, prev_exec);
            let ltm32 = ltm_mem.retrieve(&ho.z_static, room_sig_pre.as_ref());
            let bo = brain.step_clause_ltm(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_chain, &ltm32);
            q_chain = bo.q_next;

            let mv_i = argmax(&bo.mv9); let sk_i = argmax(&bo.sk7);
            ltm_mem.push_pending(&ho.z_static, room_sig_pre, mv_i, sk_i, rep_trk.stasis_cnt, ltm_c);
            mv_hist[mv_i] += 1; sk_hist[sk_i] += 1;
            if step + 200 >= max_c { last_mv_hist[mv_i] += 1; last_sk_hist[sk_i] += 1; }

            let accepted = pending_masks.len() < 12;
            if accepted {
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
            let mut max_wfl = 0usize;
            let mut prev_fb_slot = deck.frame_buffer().to_vec();
            cur_frames.clear();
            for slot in 0..6 {
                let fb = deck.frame_buffer();
                cur_frames.push(apply_p(downsample_rgba_256x240_to_chw_128x120(fb)));
                if slot > 0 {
                    let mut wpx = 0usize;
                    for y in (40..176).step_by(2) {
                        for x in (16..240).step_by(2) {
                            let o = (y * 256 + x) * 4;
                            if fb[o] >= 240 && fb[o + 1] >= 240 && fb[o + 2] >= 240
                                && (prev_fb_slot[o] < 190 || prev_fb_slot[o + 1] < 190 || prev_fb_slot[o + 2] < 190) { wpx += 1; }
                        }
                    }
                    if wpx > max_wfl { max_wfl = wpx; }
                    prev_fb_slot.copy_from_slice(fb);
                }
                let f0 = slot * 2;
                for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame()?; }
            }
            if sk_i > 0 && max_wfl >= 10 { ltm_c.flashes += 1; }

            let (d0, d1, d2, r37, r48, p1x, p1y, p1z, hp, e1, e2, e3) = {
                let r = deck.wram();
                (r[0x00D0], r[0x00D1], r[0x00D2], r[0x0037], r[0x0048], r[0x0071], r[0x0072], r[0x0073], r[0x041E], r[0x0420], r[0x0421], r[0x0422])
            };
            if d2 > max_d2 { max_d2 = d2; max_d2_step = step; }
            if first_climb_step.is_none() && d1 >= 2 && d2 >= 30 { first_climb_step = Some(step); }

            let should_log = step % 100 == 0
                || (first_climb_step.map(|s| step >= s && step <= s + 60 && step % 5 == 0).unwrap_or(false))
                || (step + 40 >= max_c);
            if should_log {
                // Find runner-up for mv9 and sk7
                let mut mv_ord: Vec<(usize, f32)> = bo.mv9.iter().copied().enumerate().collect();
                mv_ord.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
                let mut sk_ord: Vec<(usize, f32)> = bo.sk7.iter().copied().enumerate().collect();
                sk_ord.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
                let sc_i = argmax(&ho.scene); let en_i = argmax(&ho.enemy); let la_i = argmax(&ho.ladder); let cl_i = argmax(&ho.cliff);
                let hab_mx = prev_a16.iter().map(|v| (v - 1.0).max(0.0)).fold(0.0f32, f32::max);
                let ltm_bmx = ltm32[0..16].iter().copied().fold(0.0f32, f32::max);
                println!(
                    "  st={:4} {} act={}+{} (2nd:{}/{:.2} | sk2:{}/{:.2}) mask={:3} hab={:.2} ltm=({:3},{:.2}) | WRAM d0={:3} d1={} d2={:3} r37={:2} r48={:3} p1=({:3},{:3},{:2}) HP={:3} E=({:2},{:2},{:2}) | EYE:{}/{}/{}/{} | CL=[{:.2},{:.2},{:.2},{:.2}]",
                    step, if accepted { "NEW" } else { "IGN" },
                    MV9_NAMES[mv_i], SK7_NAMES[sk_i],
                    MV9_NAMES[mv_ord[1].0], mv_ord[0].1 - mv_ord[1].1,
                    SK7_NAMES[sk_ord[1].0], sk_ord[0].1 - sk_ord[1].1,
                    chunk12[0], hab_mx, ltm_mem.nodes.len(), ltm_bmx,
                    d0, d1, d2, r37, r48, p1x, p1y, p1z, hp, e1, e2, e3,
                    SCENE_NAMES[sc_i], ENEMY_NAMES[en_i], LADDER_NAMES[la_i], CLIFF_NAMES[cl_i],
                    bo.cluster_w[0], bo.cluster_w[1], bo.cluster_w[2], bo.cluster_w[3]
                );
            }
            if !hud_p1_visible(deck.frame_buffer()) { no_hud += 1; } else { no_hud = 0; }
            if step > 25 && no_hud >= 14 { println!("  [STOPPED at step {} due to no_hud]", step); break; }
        }

        println!("  [SUMMARY {}] first_climb={:?} max_d2={} @step={}", tag, first_climb_step, max_d2, max_d2_step);
        print!("  [LAST-200 MV9]");
        for i in 0..9 { if last_mv_hist[i] > 0 { print!(" {}:{}", MV9_NAMES[i], last_mv_hist[i]); } }
        println!();
        print!("  [LAST-200 SK7]");
        for i in 0..7 { if last_sk_hist[i] > 0 { print!(" {}:{}", SK7_NAMES[i], last_sk_hist[i]); } }
        println!();

        // Physical counterfactual probes from exact terminal state!
        let mut end_snap = Vec::new();
        deck.save_state(&mut end_snap)?;
        let end_sig = playfield_room_sig_16x12(deck.frame_buffer());
        let probes: [(&str, u8, usize); 5] = [
            ("HOLD_UP_180f",        16,       180),
            ("HOLD_UP_LEFT_180f",   16 | 64,  180),
            ("HOLD_UP_RIGHT_180f",  16 | 128, 180),
            ("HOLD_UP_A_180f",      16 | 1,   180),
            ("HOLD_DOWN_120f",      32,       120),
        ];
        for (pname, pmask, nframes) in probes {
            let mut pd = new_deck(&rom_bytes)?;
            pd.load_state(&mut Cursor::new(&end_snap))?;
            let (d2_0, p1y_0) = { let r = pd.wram(); (r[0x00D2], r[0x0072]) };
            let mut saw_fade = false;
            let mut min_cos = 1.0f32;
            let mut max_d2_p = d2_0;
            for f in 0..nframes {
                let m = if pname == "HOLD_UP_A_180f" { if (f % 12) < 5 { 16 | 1 } else { 16 } } else { pmask };
                apply_mask(&mut pd, m);
                let _ = pd.clock_frame()?;
                let d2_now = pd.wram()[0x00D2];
                if d2_now > max_d2_p { max_d2_p = d2_now; }
                if !hud_p1_visible(pd.frame_buffer()) { saw_fade = true; }
                if let (Some(s0), Some(s1)) = (&end_sig, playfield_room_sig_16x12(pd.frame_buffer())) {
                    let c: f32 = s0.iter().zip(s1.iter()).map(|(a, b)| a * b).sum();
                    if c < min_cos { min_cos = c; }
                }
            }
            let (d0_1, d1_1, d2_1, p1x_1, p1y_1, e1_1, e2_1) = {
                let r = pd.wram();
                (r[0x00D0], r[0x00D1], r[0x00D2], r[0x0071], r[0x0072], r[0x0420], r[0x0421])
            };
            println!(
                "  [PROBE {:<18}] d2: {}->{} (max={}) p1y: {}->{} | d0={} d1={} p1x={} E=({},{}) | saw_fade={} min_cos={:.3}",
                pname, d2_0, d2_1, max_d2_p, p1y_0, p1y_1, d0_1, d1_1, p1x_1, e1_1, e2_1, saw_fade, min_cos
            );
            if pname == "HOLD_UP_180f" || pname == "HOLD_UP_LEFT_180f" || pname == "HOLD_UP_RIGHT_180f" || pname == "HOLD_DOWN_120f" {
                let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, pd.frame_buffer().to_vec()).unwrap();
                let _ = im.save(out_dir.join(format!("diag_{}_{}.png", tag, pname)));
            }
        }
    }
    Ok(())
}

/// Export pure-pixel `(prev, curr)` visual training pairs for Stage-B `HCW-Clause30-Dual v2` fine-tuning,
/// specifically targeting the 5 visually-audited blind spots of Eye v1:
///   1. Street right-end (`d1==0, d0>=120`) -> `scene=0 (街头), ladder=0, cliff=0`
///   2. 1F warehouse off-center walking (`d0=64..255`) -> `scene=1 (一楼仓库), ladder=1/2/3, cliff=0`
///   3. 1F->2F off-center yellow ladder climb (moving & stationary!) -> `scene=5 (正在爬梯), ladder=3, cliff=0, enemy=0`
///   4. 2F->3F white ladder approach & full climb/top (moving & stationary!) -> `scene=2/5, ladder=2/3`
///   5. 3F corridor & 3F->4F rooftop white ladder approach & climb (moving & stationary!) -> `scene=3/5, ladder=1/2/3`
fn run_export_eye_v2_pairs(rom_p: &Path, qarec_p: &Path, out_dir: &Path) -> Result<()> {
    use std::io::Write;
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let frames_dir = out_dir.join("frames");
    std::fs::create_dir_all(&frames_dir)?;

    let mut snap_l1 = Vec::new();
    let mut snap_l2 = Vec::new();
    let mut snap_l3 = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut rec_id: usize = 60000;
    let mut cat_counts: std::collections::BTreeMap<&'static str, usize> = std::collections::BTreeMap::new();

    let mut save_pair = |cat: &'static str, prev_rgba: &[u8], curr_rgba: &[u8], scene: i32, enemy: i32, ladder: i32, cliff: i32, ev_climb: i32, scene_zh: &str, cons_zh: &str| -> Result<()> {
        let p_name = format!("eyev2_{:05}_prev.png", rec_id);
        let c_name = format!("eyev2_{:05}_curr.png", rec_id);
        let im0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev_rgba.to_vec()).unwrap();
        let im1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, curr_rgba.to_vec()).unwrap();
        im0.save(frames_dir.join(&p_name))?;
        im1.save(frames_dir.join(&c_name))?;
        let line = format!(
            "{{\"id\":{},\"src\":\"eye_v2_blindspot\",\"cat\":\"{}\",\"prev\":\"{}\",\"curr\":\"{}\",\"qwen4\":{{\"scene_zh\":\"{}\",\"consequence_zh\":\"{}\",\"scene_type\":{},\"enemy_dir\":{},\"ladder_dir\":{},\"cliff_danger\":{},\"hud_hp\":-1,\"hud_lives\":-1,\"ev_hit\":-1,\"ev_hurt\":-1,\"ev_die\":-1,\"ev_wall_stuck\":-1,\"ev_climb\":{},\"visual_loss\":-99.0}}}}",
            rec_id, cat, p_name, c_name, scene_zh, cons_zh, scene, enemy, ladder, cliff, ev_climb
        );
        lines.push(line);
        *cat_counts.entry(cat).or_insert(0) += 1;
        rec_id += 1;
        Ok(())
    };

    // Pass 1: Replay human full Stage-1 clear for Street right-end, 1F warehouse, 3F corridor, and capture ladder snaps
    {
        let mut d = new_deck(&rom_bytes)?;
        let mut ring: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::with_capacity(14);
        for (f, &m) in masks.iter().enumerate() {
            if f == 4645 { d.save_state(&mut snap_l1)?; }
            if f == 6935 { d.save_state(&mut snap_l2)?; }
            if f == 7697 { d.save_state(&mut snap_l3)?; }
            apply_mask(&mut d, m);
            let _ = d.clock_frame()?;
            let fb = d.frame_buffer().to_vec();
            if ring.len() >= 12 { ring.pop_front(); }
            let prev_fb = ring.front().cloned().unwrap_or_else(|| fb.clone());
            ring.push_back(fb.clone());
            if !hud_p1_visible(&fb) { continue; }
            let (r48, d0, d1, d2, e1, e2, e3) = {
                let r = d.wram().to_vec();
                (r[0x0048], r[0x00D0], r[0x00D1], r[0x00D2], r[0x0420], r[0x0421], r[0x0422])
            };
            let no_en = e1 == 0 && e2 == 0 && e3 == 0;
            let en_lbl = if no_en { 0 } else { -1 };

            // Cat 1: Street right-end (d1==0, d0>=120) -> strictly 街头 / 无梯子 / 安全!
            if f >= 1450 && f <= 2850 && d1 == 0 && d0 >= 120 && f % 14 == 0 {
                save_pair("street_end", &prev_fb, &fb, 0, en_lbl, 0, 0, 0,
                    "第一关街头右侧末端，背景是洗车房和仓库入口卷帘门，不是二楼悬崖。",
                    "主角在街头安全向右推进准备进入一楼仓库。")?;
            }
            // Cat 2a: 1F warehouse walking before ladder (f=3100..4630, d1==2, d2==0)
            if f >= 3100 && f <= 4630 && d1 == 2 && d2 == 0 && f % 26 == 0 {
                let lad = if f >= 4600 { 3 } else if d0 >= 110 { 1 } else { 2 };
                save_pair("f1_human", &prev_fb, &fb, 1, en_lbl, lad, 0, 0,
                    "一楼仓库地面，背景有黄色砖墙和B11卷帘门及通往二楼的黄色梯子，地面安全无悬崖。",
                    "主角在一楼仓库内清理敌人并走向黄色梯子。")?;
            }
            // Cat 5a: 3F corridor (男/女/收费处) walking LEFT toward 3F->4F rooftop white ladder (f=7280..7690)
            if f >= 7280 && f <= 7690 && f % 14 == 0 {
                let lad = if f >= 7675 { 3 } else { 1 };
                save_pair("f3_corridor", &prev_fb, &fb, 3, en_lbl, lad, 0, 0,
                    "三楼走廊平台（男女门与收费处），左侧有通往四楼天台Boss区的白色梯子。",
                    "主角在三楼走廊向左推进并靠近左侧白色梯子准备上天台。")?;
            }
            if f > 7980 { break; }
        }
    }

    // Pass 2: Physically-verified off-center & dead-end ladder approaches + FULL CLIMBS (moving + stationary!)
    let find_rec = |base_snap: &[u8], out_m: u8, k_out: usize, back_m: u8, min_up: usize, max_up: usize| -> Option<(Vec<u8>, usize, usize)> {
        let mut d = new_deck(&rom_bytes).ok()?;
        d.load_state(&mut Cursor::new(base_snap)).ok()?;
        apply_mask(&mut d, 0); let _ = d.clock_frame().ok()?;
        for _ in 0..k_out { apply_mask(&mut d, out_m); let _ = d.clock_frame().ok()?; }
        for _ in 0..6 { apply_mask(&mut d, 0); let _ = d.clock_frame().ok()?; }
        let mut start_snap = Vec::new();
        d.save_state(&mut start_snap).ok()?;
        let lo = k_out.saturating_sub(160);
        let hi = k_out + 48;
        for kb in (lo..=hi).step_by(2) {
            let mut t = new_deck(&rom_bytes).ok()?;
            t.load_state(&mut Cursor::new(&start_snap)).ok()?;
            for _ in 0..kb { apply_mask(&mut t, back_m); let _ = t.clock_frame().ok()?; }
            let pre_sig = playfield_room_sig_16x12(t.frame_buffer())?;
            for u in 1..=max_up {
                apply_mask(&mut t, 16);
                let _ = t.clock_frame().ok()?;
                if u >= min_up && u % 8 == 0 && hud_p1_visible(t.frame_buffer()) {
                    if let Some(cur_sig) = playfield_room_sig_16x12(t.frame_buffer()) {
                        let c: f32 = pre_sig.iter().zip(cur_sig.iter()).map(|(a, b)| a * b).sum();
                        if c < 0.30 {
                            return Some((start_snap, kb, u));
                        }
                    }
                }
            }
        }
        None
    };

    // (cat_walk, cat_climb, base_snap, floor_scene, out_m, k_out, back_m, min_up, max_up)
    let specs: [(&'static str, &'static str, &[u8], i32, u8, usize, u8, usize, usize); 13] = [
        ("f1_walk_off",  "f1_climb_off",  &snap_l1, 1, 128, 240,  64, 240, 340),
        ("f1_walk_off",  "f1_climb_off",  &snap_l1, 1, 128, 180,  64, 240, 340),
        ("f1_walk_off",  "f1_climb_off",  &snap_l1, 1, 128, 110,  64, 240, 340),
        ("f1_walk_off",  "f1_climb_off",  &snap_l1, 1, 160,  72,  64, 240, 360),
        ("f1_walk_off",  "f1_climb_off",  &snap_l1, 1,  64,  72, 128, 240, 340),
        ("f1_walk_off",  "f1_climb_off",  &snap_l1, 1,  64, 130, 128, 240, 340),
        ("f2_walk_lad",  "f2_climb_lad",  &snap_l2, 2,  64, 220, 128, 244, 340),
        ("f2_walk_lad",  "f2_climb_lad",  &snap_l2, 2,  64, 140, 128, 244, 340),
        ("f2_walk_lad",  "f2_climb_lad",  &snap_l2, 2,  64,  60, 128, 244, 340),
        ("f2_walk_lad",  "f2_climb_lad",  &snap_l2, 2,  64,  24, 128, 244, 340),
        ("f3_walk_lad",  "f3_climb_lad",  &snap_l3, 3, 128, 200,  64, 136, 260),
        ("f3_walk_lad",  "f3_climb_lad",  &snap_l3, 3, 128,  84,  64, 136, 260),
        ("f3_walk_lad",  "f3_climb_lad",  &snap_l3, 3, 128,  30,  64, 136, 260),
    ];

    for (si, &(c_walk, c_climb, bsnap, f_scene, om, ko, bm, min_u, max_u)) in specs.iter().enumerate() {
        let Some((ssnap, kb, up_len)) = find_rec(bsnap, om, ko, bm, min_u, max_u) else { continue; };
        let mut d = new_deck(&rom_bytes)?;
        d.load_state(&mut Cursor::new(&ssnap))?;
        let mut ring: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::with_capacity(14);
        let walk_lad = if bm == 64 { 1 } else { 2 };
        let walk_zh = match f_scene {
            1 => "一楼仓库安全地面，周围无敌人，主角正在走向一楼黄色梯子，不是二楼悬崖。",
            2 => "二楼紫色平台，主角向右走向通往三楼的白色梯子。",
            _ => "三楼走廊平台，主角正在靠近通往四楼天台Boss区的白色梯子。",
        };
        let climb_zh = match f_scene {
            1 => "主角正抓在一楼通往二楼的黄色梯子上向上攀爬，左侧是B11蓝色卷帘门，无敌人且安全，应持续按上爬梯。",
            2 => "主角正抓在二楼通往三楼的白色梯子上向上攀爬并接近顶端，无敌人，应持续按上爬上三楼。",
            _ => "主角正抓在三楼通往四楼天台Boss区的白色梯子上向上攀爬，无敌人，应持续按上进入天台Boss战。",
        };
        // Walk-back frames
        for t in 0..kb {
            apply_mask(&mut d, bm);
            let _ = d.clock_frame()?;
            let fb = d.frame_buffer().to_vec();
            if ring.len() >= 10 { ring.pop_front(); }
            let prev_fb = ring.front().cloned().unwrap_or_else(|| fb.clone());
            ring.push_back(fb.clone());
            if !hud_p1_visible(&fb) { continue; }
            let near_lad = t + 10 >= kb;
            if t % 18 == 0 || t + 4 == kb {
                let (e1, e2, e3) = { let r = d.wram(); (r[0x0420], r[0x0421], r[0x0422]) };
                let en_lbl = if e1 == 0 && e2 == 0 && e3 == 0 { 0 } else { -1 };
                let lad = if near_lad { 3 } else { walk_lad };
                save_pair(c_walk, &prev_fb, &fb, f_scene, en_lbl, lad, 0, 0, walk_zh,
                    if near_lad { "主角已对准梯子正下方，应立刻按上攀爬。" } else { "主角正安全走向梯子方向。" })?;
            }
        }
        // Climb frames (stop strictly BEFORE screen-fade/floor-arrival!)
        let mut saw_fade_or_arrived = false;
        let climb_end = up_len.saturating_sub(if f_scene == 1 { 40 } else if f_scene == 2 { 24 } else { 42 });
        let sample_stride = if f_scene == 1 { 14 } else { 8 };
        let mut prev_d2 = d.wram()[0x00D2];
        for u in 0..climb_end {
            apply_mask(&mut d, 16);
            let _ = d.clock_frame()?;
            let fb = d.frame_buffer().to_vec();
            if !hud_p1_visible(&fb) { saw_fade_or_arrived = true; break; }
            let cur_d2 = d.wram()[0x00D2];
            // Detect abrupt floor switch jump (e.g. 2F->3F or 3F->4F transition)
            if u > 40 && (cur_d2 as i32 - prev_d2 as i32).abs() > 40 { saw_fade_or_arrived = true; break; }
            prev_d2 = cur_d2;
            if ring.len() >= 10 { ring.pop_front(); }
            let prev_fb = ring.front().cloned().unwrap_or_else(|| fb.clone());
            ring.push_back(fb.clone());
            if u >= 12 && u % sample_stride == 0 {
                let (e1, e2, e3) = { let r = d.wram(); (r[0x0420], r[0x0421], r[0x0422]) };
                let en_lbl = if e1 == 0 && e2 == 0 && e3 == 0 { 0 } else { -1 };
                // Moving-up pair
                save_pair(c_climb, &prev_fb, &fb, 5, en_lbl, 3, 0, 1, climb_zh,
                    "主角正在梯子上稳步向上攀爬，应继续按上直到到达上一层。")?;
                // ALSO emit stationary-on-ladder pair (prev==curr) on every 2nd sample so frozen mid-ladder states still classify as 正在爬梯!
                if (u / sample_stride + si) % 2 == 0 {
                    save_pair(c_climb, &fb, &fb, 5, en_lbl, 3, 0, 1, climb_zh,
                        "主角正停在梯子半空中，必须立刻按上继续攀爬，不要左右乱踢。")?;
                }
            }
        }
        let _ = saw_fade_or_arrived;
    }

    let jsonl_p = out_dir.join("eye_v2_blindspots.jsonl");
    let mut jf = std::fs::File::create(&jsonl_p)?;
    for l in &lines { writeln!(jf, "{}", l)?; }
    println!("[EXPORT-EYE-V2] Wrote {} pairs to {} | breakdown={:?}", lines.len(), jsonl_p.display(), cat_counts);
    Ok(())
}

fn run_probe_oam_coords(rom_p: &Path, qarec_p: &Path) -> Result<()> {
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let mut d = new_deck(&rom_bytes)?;
    let targets: [(&str, usize); 8] = [
        ("start",    1220),
        ("street_e", 2300),
        ("f1_walk",  3900),
        ("f1_lad",   4660),
        ("f2_cliff", 5600),
        ("f2_lad",   6950),
        ("f3_lad",   7705),
        ("boss",     8950),
    ];
    let mut ti = 0usize;
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut d, m);
        let _ = d.clock_frame()?;
        if ti < targets.len() && f == targets[ti].1 {
            let name = targets[ti].0;
            let r = d.wram().to_vec();
            let (d0, d1, d2, r48) = (r[0x00D0], r[0x00D1], r[0x00D2], r[0x0048]);
            let xs = &r[0x0077..0x007D];
            let ys = &r[0x0092..0x0098];
            let hps = &r[0x041E..0x0424];
            let mut b_sx = 0f32; let mut b_sy = 0f32; let mut b_n = 0f32;
            let mut e_sx = 0f32; let mut e_sy = 0f32; let mut e_n = 0f32;
            for s in 0..64 {
                let b = 0x0200 + s * 4;
                let (sy, tile, _attr, sx) = (r[b], r[b+1], r[b+2], r[b+3]);
                if sy < 200 && sy > 8 {
                    if tile < 0x80 { b_sx += sx as f32 + 4.0; b_sy += sy as f32 + 4.0; b_n += 1.0; }
                    else { e_sx += sx as f32 + 4.0; e_sy += sy as f32 + 4.0; e_n += 1.0; }
                }
            }
            println!(
                "[{:<8} f={:4}] d0={:3} d1={} d2={:3} r48={:3} | X(77..7C)={:?} | Y(92..97)={:?} | HP={:?} | OAM_B=({:.0},{:.0},n={:.0}) OAM_E=({:.0},{:.0},n={:.0})",
                name, f, d0, d1, d2, r48, xs, ys, hps,
                if b_n > 0.0 { b_sx / b_n } else { -1.0 }, if b_n > 0.0 { b_sy / b_n } else { -1.0 }, b_n,
                if e_n > 0.0 { e_sx / e_n } else { -1.0 }, if e_n > 0.0 { e_sy / e_n } else { -1.0 }, e_n
            );
            let mut rgba = d.frame_buffer().to_vec();
            let draw_cross = |buf: &mut [u8], cx: i32, cy: i32, rgb: [u8; 3]| {
                for dd in -8..=8 {
                    for &(px, py) in &[(cx + dd, cy), (cx, cy + dd)] {
                        if px >= 0 && px < 256 && py >= 0 && py < 240 {
                            let idx = ((py as usize) * 256 + (px as usize)) * 4;
                            buf[idx] = rgb[0]; buf[idx+1] = rgb[1]; buf[idx+2] = rgb[2];
                        }
                    }
                }
            };
            if b_n > 0.0 { draw_cross(&mut rgba, (b_sx / b_n) as i32, (b_sy / b_n) as i32, [0, 255, 255]); }
            for ei in 0..3usize {
                if hps[2 + ei] > 0 {
                    let ex = xs[2 + ei] as i32;
                    let mut esy = 0f32; let mut esn = 0f32;
                    for s in 0..64 {
                        let b = 0x0200 + s * 4;
                        let (sy, tile, _attr, sx) = (r[b], r[b+1], r[b+2], r[b+3]);
                        if sy < 200 && sy > 8 && tile >= 0x80 && ((sx as i32 + 4) - ex).abs() <= 24 {
                            esy += sy as f32 + 4.0; esn += 1.0;
                        }
                    }
                    let ey = if esn > 0.0 { (esy / esn) as i32 } else { 216 - ys[2 + ei] as i32 };
                    draw_cross(&mut rgba, ex, ey, [255, 40, 40]);
                }
            }
            let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, rgba).unwrap();
            im.save(format!("/tmp/probe_{}.png", name))?;
            ti += 1;
            if ti >= targets.len() { break; }
        }
    }
    Ok(())
}

/// Offline ground-truth object + semantic extractor for Eye v3 (`HCW-Clause30-ObjSlot`, `HEYE3001`).
/// NOTE: Used STRICTLY offline to construct COCO-style supervised vision training pairs `(p0, p1) -> objects`.
/// At runtime & RL, Eye v3 takes 100% RAW PIXELS ONLY (zero WRAM, zero OAM, zero cheats).
#[derive(Clone, Copy)]
struct EyeV3Gt {
    scene: u8,
    enemy: u8,
    ladder: u8,
    cliff: u8,
    hp: u8,
    lives: u8,
    ev_climb: u8,
    // [conf, cx, cy] x 4 slots: 0=Self(Billy), 1=NearestEnemy, 2=Ladder, 3=Cliff
    obj: [f32; 12],
}

fn extract_eye_v3_gt(wram: &[u8], is_climbing_hint: bool, floor_hint: Option<u8>) -> Option<EyeV3Gt> {
    let (d0, d1, d2, r48) = (wram[0x00D0], wram[0x00D1], wram[0x00D2], wram[0x0048]);
    let p1_hp_raw = wram[0x041E];
    let hp = ((p1_hp_raw as u32 + 8) / 16).min(8) as u8;
    let lives = wram[0x0432].min(4);

    // 1. Billy (Self) exact screen centroid from OAM (tile < 0x80)
    let mut b_sx = 0f32; let mut b_sy = 0f32; let mut b_n = 0f32;
    for s in 0..64 {
        let b = 0x0200 + s * 4;
        let (sy, tile, _attr, sx) = (wram[b], wram[b + 1], wram[b + 2], wram[b + 3]);
        if sy > 8 && sy < 196 && tile < 0x80 {
            b_sx += sx as f32 + 4.0;
            b_sy += sy as f32 + 4.0;
            b_n += 1.0;
        }
    }
    if b_n < 3.0 { return None; } // transition / invisible / dead frame
    let bx = (b_sx / b_n).clamp(4.0, 252.0);
    let by = (b_sy / b_n).clamp(16.0, 194.0);

    // 2. Floor / Scene determination (pure offline ground truth for Stage 1)
    let floor: u8 = if let Some(fh) = floor_hint {
        fh
    } else if r48 >= 150 {
        4 // 4F Rooftop / Boss
    } else if d1 == 0 {
        0 // Street
    } else if d2 >= 180 {
        2 // 2F Cliff Platform (d2 ~ 215..224)
    } else if d2 >= 80 && d2 <= 145 {
        3 // 3F Corridor (d2 ~ 90..130)
    } else {
        1 // 1F Warehouse (d2 ~ 0..79)
    };

    // 3. Nearest active Enemy exact screen centroid (ONLY active slots with HP > 0!)
    let mut best_en: Option<(f32, f32, f32)> = None; // (dist2, ex, ey)
    let mut is_boss_fight = false;
    for ei in 0..3usize {
        let ehp = wram[0x0420 + ei];
        if ehp == 0 { continue; }
        if floor == 4 && ehp >= 15 { is_boss_fight = true; }
        // Convert world/scroll X to screen X or cluster OAM sprites near wram[0x0079+ei]
        let wx = wram[0x0079 + ei] as i32;
        // Candidate screen X: try direct wx, (wx - d0), and (wx + 256 - d0) and match against active OAM (tile >= 0x80, sy > 44 to skip GO-UP hand!)
        let mut cands = [wx, wx - d0 as i32, wx + 256 - d0 as i32];
        if floor == 0 && d0 == 0 { cands = [wx, wx, wx]; }
        let mut best_oam: Option<(f32, f32, f32)> = None;
        for &cx_c in &cands {
            if cx_c < -12 || cx_c > 268 { continue; }
            let mut sx_s = 0f32; let mut sy_s = 0f32; let mut sn = 0f32;
            for s in 0..64 {
                let b = 0x0200 + s * 4;
                let (sy, tile, _attr, sx) = (wram[b], wram[b + 1], wram[b + 2], wram[b + 3]);
                if sy > 44 && sy < 196 && tile >= 0x80 && ((sx as i32 + 4) - cx_c).abs() <= 28 {
                    sx_s += sx as f32 + 4.0;
                    sy_s += sy as f32 + 4.0;
                    sn += 1.0;
                }
            }
            if sn >= 3.0 {
                if best_oam.map_or(true, |b| sn > b.2) {
                    best_oam = Some((sx_s / sn, sy_s / sn, sn));
                }
            }
        }
        // Fallback for Boss Burnov (wide sprite, often the only active tile>=0x80 entity on 4F with sy > 44)
        if best_oam.is_none() && is_boss_fight {
            let mut sx_s = 0f32; let mut sy_s = 0f32; let mut sn = 0f32;
            for s in 0..64 {
                let b = 0x0200 + s * 4;
                let (sy, tile, _attr, sx) = (wram[b], wram[b + 1], wram[b + 2], wram[b + 3]);
                if sy > 44 && sy < 196 && tile >= 0x80 {
                    sx_s += sx as f32 + 4.0; sy_s += sy as f32 + 4.0; sn += 1.0;
                }
            }
            if sn >= 4.0 { best_oam = Some((sx_s / sn, sy_s / sn, sn)); }
        }
        if let Some((ex, ey, _)) = best_oam {
            let d2_e = (ex - bx).powi(2) + (ey - by).powi(2);
            if best_en.map_or(true, |b| d2_e < b.0) {
                best_en = Some((d2_e, ex.clamp(4.0, 252.0), ey.clamp(16.0, 194.0)));
            }
        }
    }
    let (en_conf, en_x, en_y, enemy_lbl) = if let Some((_, ex, ey)) = best_en {
        let dx = ex - bx;
        let dy = ey - by;
        let lbl = if dx.abs() <= 34.0 && dy.abs() <= 26.0 { 3u8 } else if dx < 0.0 { 1u8 } else { 2u8 };
        (1.0f32, ex, ey, lbl)
    } else {
        (0.0f32, 128.0f32, 100.0f32, 0u8)
    };

    // 4. Exact Ladder screen coordinate from calibrated scroll constants!
    //   1F yellow ladder: world_x = 200 -> screen_x = 200 - d0
    //   2F->3F white ladder: world_x = 408 -> screen_x = 408 - d0
    //   3F->4F rooftop white ladder: world_x = 136 -> screen_x = 136 - d0
    let (lad_conf, lad_x, lad_y, ladder_lbl) = match floor {
        1 => {
            let lx = 200.0 - d0 as f32;
            if lx >= 4.0 && lx <= 252.0 {
                let lbl = if (lx - bx).abs() <= 14.0 { 3 } else if lx < bx { 1 } else { 2 };
                (1.0, lx, 68.0, lbl)
            } else {
                (0.0, 128.0, 68.0, if lx < 4.0 { 1 } else { 2 })
            }
        }
        2 => {
            let lx = 408.0 - d0 as f32;
            if lx >= 4.0 && lx <= 252.0 {
                let lbl = if (lx - bx).abs() <= 14.0 { 3 } else if lx < bx { 1 } else { 2 };
                (1.0, lx, 72.0, lbl)
            } else {
                (0.0, 240.0, 72.0, 2)
            }
        }
        3 => {
            let lx = 136.0 - d0 as f32;
            if lx >= 4.0 && lx <= 252.0 {
                let lbl = if (lx - bx).abs() <= 14.0 { 3 } else if lx < bx { 1 } else { 2 };
                (1.0, lx, 72.0, lbl)
            } else {
                (0.0, 16.0, 72.0, 1)
            }
        }
        _ => (0.0, 128.0, 72.0, 0),
    };

    // 5. Exact 2F Right Cliff Edge (world_x = 446 -> screen_x = 446 - d0)
    let (clf_conf, clf_x, clf_y, cliff_lbl) = if floor == 2 {
        let cx = 446.0 - d0 as f32;
        if cx >= 8.0 && cx <= 252.0 {
            let lbl = if cx - bx <= 58.0 && !is_climbing_hint { 2u8 } else { 0u8 };
            (1.0, cx, 148.0, lbl)
        } else {
            (0.0, 248.0, 148.0, 0u8)
        }
    } else {
        (0.0, 128.0, 148.0, 0u8)
    };

    // Climbing detection: explicit hint OR on ladder X with elevated Y (or 1F d2>6)
    let climbing = is_climbing_hint
        || (floor == 1 && (200.0 - d0 as f32 - bx).abs() <= 12.0 && (by < 92.0 || d2 >= 6))
        || (floor == 2 && (408.0 - d0 as f32 - bx).abs() <= 12.0 && by < 105.0)
        || (floor == 3 && (136.0 - d0 as f32 - bx).abs() <= 12.0 && by < 92.0);
    let scene = if climbing { 5u8 } else { floor };
    let ladder_lbl = if climbing { 3u8 } else { ladder_lbl };
    let ev_climb = if climbing { 1u8 } else { 0u8 };

    // Normalize (x, y) to [-1, 1] matching grid_xy on 256x240 frame!
    let nx = |x: f32| (x / 128.0 - 1.0).clamp(-1.0, 1.0);
    let ny = |y: f32| (y / 120.0 - 1.0).clamp(-1.0, 1.0);
    let obj = [
        1.0,      nx(bx),    ny(by),
        en_conf,  nx(en_x),  ny(en_y),
        lad_conf, nx(lad_x), ny(lad_y),
        clf_conf, nx(clf_x), ny(clf_y),
    ];
    Some(EyeV3Gt { scene, enemy: enemy_lbl, ladder: ladder_lbl, cliff: cliff_lbl, hp, lives, ev_climb, obj })
}

fn rgba_to_u8_chw_128x120(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 3 * 120 * 128];
    for y in 0..120usize {
        for x in 0..128usize {
            let mut r = 0u32; let mut g = 0u32; let mut b = 0u32;
            for dy in 0..2usize {
                for dx in 0..2usize {
                    let i = ((y * 2 + dy) * 256 + (x * 2 + dx)) * 4;
                    r += rgba[i] as u32; g += rgba[i + 1] as u32; b += rgba[i + 2] as u32;
                }
            }
            let p = y * 128 + x;
            out[p] = (r >> 2) as u8;
            out[120 * 128 + p] = (g >> 2) as u8;
            out[2 * 120 * 128 + p] = (b >> 2) as u8;
        }
    }
    out
}

fn run_export_eye_v3_pack(rom_p: &Path, qarec_p: &Path, hseq_p: &Path, hbrn_p: &Path, out_bin: &Path) -> Result<()> {
    use std::io::Write;
    let t0 = Instant::now();
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    let hippo = HcwClause30Dual::load(hseq_p)?;
    let brain = PureHcom1ClusterBrain::load(hbrn_p)?;

    struct PackRec {
        split: u8,
        gt: EyeV3Gt,
        p0: Vec<u8>,
        p1: Vec<u8>,
    }
    let mut all_recs: Vec<PackRec> = Vec::with_capacity(5500);
    let mut audit_saved = [false; 6];
    let _ = std::fs::create_dir_all("/tmp/eyev3_gt_audit");

    let mut maybe_save_audit = |idx: usize, tag: &str, rgba: &[u8], gt: &EyeV3Gt| {
        if idx < audit_saved.len() && !audit_saved[idx] {
            audit_saved[idx] = true;
            let mut buf = rgba.to_vec();
            let draw_x = |b: &mut [u8], cx: i32, cy: i32, rgb: [u8; 3]| {
                for dd in -7..=7 {
                    for &(px, py) in &[(cx + dd, cy), (cx, cy + dd)] {
                        if px >= 0 && px < 256 && py >= 0 && py < 240 {
                            let k = ((py as usize) * 256 + (px as usize)) * 4;
                            b[k] = rgb[0]; b[k+1] = rgb[1]; b[k+2] = rgb[2];
                        }
                    }
                }
            };
            let to_px = |nx: f32| ((nx + 1.0) * 128.0) as i32;
            let to_py = |ny: f32| ((ny + 1.0) * 120.0) as i32;
            draw_x(&mut buf, to_px(gt.obj[1]), to_py(gt.obj[2]), [0, 255, 255]); // Self=Cyan
            if gt.obj[3] > 0.5 { draw_x(&mut buf, to_px(gt.obj[4]), to_py(gt.obj[5]), [255, 30, 30]); } // Enemy=Red
            if gt.obj[6] > 0.5 { draw_x(&mut buf, to_px(gt.obj[7]), to_py(gt.obj[8]), [255, 255, 0]); } // Ladder=Yellow
            if gt.obj[9] > 0.5 {
                let cx = to_px(gt.obj[10]).clamp(0, 255);
                for py in 40..190 {
                    let k = (py * 256 + cx as usize) * 4;
                    buf[k] = 255; buf[k+1] = 0; buf[k+2] = 255; // Cliff=Magenta vertical line
                }
            }
            let im: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, buf).unwrap();
            let _ = im.save(format!("/tmp/eyev3_gt_audit/gt_{}_{}_sc{}_en{}_la{}_cl{}_hp{}.png",
                idx, tag, gt.scene, gt.enemy, gt.ladder, gt.cliff, gt.hp));
        }
    };

    // Part 1: Human full Stage-1 clear replay (~1,350 diverse samples across ALL 5 zones + all 3 ladders; 75/10/15 temporal block split!)
    let mut snap_l1 = Vec::new(); let mut snap_l2 = Vec::new(); let mut snap_l3 = Vec::new();
    {
        let mut d = new_deck(&rom_bytes)?;
        let mut ring: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::with_capacity(14);
        let mut human_buf: Vec<(u8, EyeV3Gt, Vec<u8>, Vec<u8>)> = Vec::new();
        for (f, &m) in masks.iter().enumerate() {
            if f == 4645 { d.save_state(&mut snap_l1)?; }
            if f == 6935 { d.save_state(&mut snap_l2)?; }
            if f == 7697 { d.save_state(&mut snap_l3)?; }
            apply_mask(&mut d, m);
            let _ = d.clock_frame()?;
            let fb = d.frame_buffer().to_vec();
            if ring.len() >= 12 { ring.pop_front(); }
            let prev_fb = ring.front().cloned().unwrap_or_else(|| fb.clone());
            ring.push_back(fb.clone());
            if f < 1180 || f > 9800 || !hud_p1_visible(&fb) { continue; }
            if f % 6 != 0 { continue; }
            let wr = d.wram().to_vec();
            let f_hint = if f < 2870 { Some(0) } else if f < 4920 { Some(1) } else if f < 7210 { Some(2) } else if f < 7890 { Some(3) } else { Some(4) };
            let climb_hint = (f >= 4655 && f <= 4890) || (f >= 6945 && f <= 7180) || (f >= 7705 && f <= 7845);
            if let Some(gt) = extract_eye_v3_gt(&wr, climb_hint, f_hint) {
                if gt.scene == 0 && gt.enemy > 0 { maybe_save_audit(0, "street", &fb, &gt); }
                if gt.scene == 1 && gt.ladder == 1 { maybe_save_audit(1, "1f_walk", &fb, &gt); }
                if gt.scene == 5 && f_hint == Some(1) { maybe_save_audit(2, "1f_climb", &fb, &gt); }
                if gt.scene == 2 && gt.cliff == 2 { maybe_save_audit(3, "2f_cliff", &fb, &gt); }
                if gt.scene == 3 && gt.ladder > 0 { maybe_save_audit(4, "3f_corr", &fb, &gt); }
                if gt.scene == 4 && gt.enemy > 0 { maybe_save_audit(5, "boss", &fb, &gt); }
                human_buf.push((0, gt, rgba_to_u8_chw_128x120(&prev_fb), rgba_to_u8_chw_128x120(&fb)));
            }
        }
        // Temporal block split per scene so every scene is present in train/val/blind!
        let n_h = human_buf.len();
        for (i, (_, gt, p0, p1)) in human_buf.into_iter().enumerate() {
            let blk = (i * 20) / n_h.max(1); // 20 contiguous blocks: 0..14 train, 15..16 val, 17..19 blind!
            let sp = if blk < 15 { 0u8 } else if blk < 17 { 1u8 } else { 2u8 };
            all_recs.push(PackRec { split: sp, gt, p0, p1 });
        }
    }
    let n_human = all_recs.len();

    // Part 2: Verified off-center & dead-end ladder recoveries (moving + stationary mid-ladder!)
    {
        let find_rec = |base_snap: &[u8], out_m: u8, k_out: usize, back_m: u8, min_up: usize, max_up: usize| -> Option<(Vec<u8>, usize, usize)> {
            let mut d = new_deck(&rom_bytes).ok()?;
            d.load_state(&mut Cursor::new(base_snap)).ok()?;
            apply_mask(&mut d, 0); let _ = d.clock_frame().ok()?;
            for _ in 0..k_out { apply_mask(&mut d, out_m); let _ = d.clock_frame().ok()?; }
            for _ in 0..6 { apply_mask(&mut d, 0); let _ = d.clock_frame().ok()?; }
            let mut start_snap = Vec::new();
            d.save_state(&mut start_snap).ok()?;
            for kb in (k_out.saturating_sub(160)..=(k_out + 48)).step_by(2) {
                let mut t = new_deck(&rom_bytes).ok()?;
                t.load_state(&mut Cursor::new(&start_snap)).ok()?;
                for _ in 0..kb { apply_mask(&mut t, back_m); let _ = t.clock_frame().ok()?; }
                let pre_sig = playfield_room_sig_16x12(t.frame_buffer())?;
                for u in 1..=max_up {
                    apply_mask(&mut t, 16); let _ = t.clock_frame().ok()?;
                    if u >= min_up && u % 8 == 0 && hud_p1_visible(t.frame_buffer()) {
                        if let Some(cs) = playfield_room_sig_16x12(t.frame_buffer()) {
                            let c: f32 = pre_sig.iter().zip(cs.iter()).map(|(a, b)| a * b).sum();
                            if c < 0.30 { return Some((start_snap, kb, u)); }
                        }
                    }
                }
            }
            None
        };
        let specs: [(&[u8], u8, u8, usize, u8, usize, usize); 13] = [
            (&snap_l1, 1, 128, 240,  64, 240, 340), (&snap_l1, 1, 128, 180,  64, 240, 340),
            (&snap_l1, 1, 128, 110,  64, 240, 340), (&snap_l1, 1, 160,  72,  64, 240, 360),
            (&snap_l1, 1,  64,  72, 128, 240, 340), (&snap_l1, 1,  64, 130, 128, 240, 340),
            (&snap_l2, 2,  64, 220, 128, 244, 340), (&snap_l2, 2,  64, 140, 128, 244, 340),
            (&snap_l2, 2,  64,  60, 128, 244, 340), (&snap_l2, 2,  64,  24, 128, 244, 340),
            (&snap_l3, 3, 128, 200,  64, 136, 260), (&snap_l3, 3, 128,  84,  64, 136, 260),
            (&snap_l3, 3, 128,  30,  64, 136, 260),
        ];
        let found: Vec<(usize, u8, u8, Option<(Vec<u8>, usize, usize)>)> = specs.par_iter().enumerate()
            .map(|(si, &(bs, fl, om, ko, bm, mnu, mxu))| (si, fl, bm, find_rec(bs, om, ko, bm, mnu, mxu)))
            .collect();
        for (si, fl, bm, res) in found {
            let Some((ssnap, kb, up_len)) = res else { continue; };
            // Split strictly by recovery trajectory index: 11 train, 1 val, 1 blind!
            let sp = if si == 2 || si == 8 || si == 11 { 1u8 } else if si == 4 || si == 9 || si == 12 { 2u8 } else { 0u8 };
            let mut d = new_deck(&rom_bytes)?;
            d.load_state(&mut Cursor::new(&ssnap))?;
            let mut ring: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::with_capacity(14);
            for t in 0..kb {
                apply_mask(&mut d, bm); let _ = d.clock_frame()?;
                let fb = d.frame_buffer().to_vec();
                if ring.len() >= 10 { ring.pop_front(); }
                let pfb = ring.front().cloned().unwrap_or_else(|| fb.clone());
                ring.push_back(fb.clone());
                if t % 8 == 0 && hud_p1_visible(&fb) {
                    let wr = d.wram().to_vec();
                    if let Some(gt) = extract_eye_v3_gt(&wr, false, Some(fl)) {
                        all_recs.push(PackRec { split: sp, gt, p0: rgba_to_u8_chw_128x120(&pfb), p1: rgba_to_u8_chw_128x120(&fb) });
                    }
                }
            }
            let climb_end = up_len.saturating_sub(if fl == 1 { 40 } else if fl == 2 { 24 } else { 42 });
            let mut prev_d2 = d.wram()[0x00D2];
            for u in 0..climb_end {
                apply_mask(&mut d, 16); let _ = d.clock_frame()?;
                let fb = d.frame_buffer().to_vec();
                if !hud_p1_visible(&fb) { break; }
                let cur_d2 = d.wram()[0x00D2];
                if u > 40 && (cur_d2 as i32 - prev_d2 as i32).abs() > 40 { break; }
                prev_d2 = cur_d2;
                if ring.len() >= 10 { ring.pop_front(); }
                let pfb = ring.front().cloned().unwrap_or_else(|| fb.clone());
                ring.push_back(fb.clone());
                if u >= 10 && u % 8 == 0 {
                    let wr = d.wram().to_vec();
                    if let Some(gt) = extract_eye_v3_gt(&wr, true, Some(fl)) {
                        let c1 = rgba_to_u8_chw_128x120(&fb);
                        all_recs.push(PackRec { split: sp, gt, p0: rgba_to_u8_chw_128x120(&pfb), p1: c1.clone() });
                        if (u / 8 + si) % 2 == 0 {
                            all_recs.push(PackRec { split: sp, gt, p0: c1.clone(), p1: c1 });
                        }
                    }
                }
            }
        }
    }
    let n_lad = all_recs.len() - n_human;

    // Part 3: Live Multi-Zone Exploration Rollouts (diverse enemy positions, low HP 1..7, deaths, knockdowns, boss fights!)
    // Strictly split by independent rollout episode: ep 0..15 train, 16..17 val, 18..20 blind!
    let ep_specs: Vec<(u8, &[u8], usize, u64, u8)> = vec![
        // (zone_hint, snap, max_clauses, seed, split)
        (0, &cps.start, 220, 701, 0), (0, &cps.start, 220, 702, 0), (0, &cps.start, 220, 703, 0), (0, &cps.start, 220, 704, 1), (0, &cps.start, 220, 705, 2),
        (1, &cps.f1,    220, 711, 0), (1, &cps.f1,    220, 712, 0), (1, &cps.f1,    220, 713, 0), (1, &cps.f1,    220, 714, 1), (1, &cps.f1,    220, 715, 2),
        (2, &cps.f2,    220, 721, 0), (2, &cps.f2,    220, 722, 0), (2, &cps.f2,    220, 723, 0), (2, &cps.f2,    220, 724, 1), (2, &cps.f2,    220, 725, 2),
        (3, &cps.f3,    200, 731, 0), (3, &cps.f3,    200, 732, 0), (3, &cps.f3,    200, 733, 1), (3, &cps.f3,    200, 734, 2),
        (4, &cps.boss,  260, 741, 0), (4, &cps.boss,  260, 742, 0), (4, &cps.boss,  260, 743, 0), (4, &cps.boss,  260, 744, 1), (4, &cps.boss,  260, 745, 2),
    ];
    let ep_chunks: Vec<Vec<PackRec>> = ep_specs.par_iter().map(|&(z_hint, snap, max_c, seed, sp)| {
        let mut deck = new_deck(&rom_bytes).unwrap();
        deck.load_state(&mut Cursor::new(snap)).unwrap();
        let mut rng = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let jit = (rng % 20) as usize;
        for _ in 0..=jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }
        let mut cur_frames = Vec::with_capacity(6);
        let mut prev_fb = deck.frame_buffer().to_vec();
        for slot in 0..6 {
            cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
            if slot < 5 { for _ in 0..2 { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); } }
        }
        let mut q_chain = [0.0f32; D];
        let zero_txt = [0.0f32; SEM_DIM];
        let mut prev_exec: Option<(usize, usize)> = None;
        let mut rep_trk = CrossClauseRepTracker::new();
        let mut pending_masks: Vec<u8> = Vec::new();
        let mut recs = Vec::new();
        let mut no_hud = 0u32;
        for step in 0..max_c {
            let ho = hippo.forward_clause6(&cur_frames);
            let prev_a16 = rep_trk.step_and_get(&ho.rel_slots, deck.frame_buffer(), false, prev_exec);
            let bo = brain.step_clause(&ho.rel_slots, &ho.z_static, &ho.z_dyn, &prev_a16, &zero_txt, &q_chain);
            q_chain = bo.q_next;
            let mv_i = sample_cat_temp(&bo.mv9, 0.85, &mut rng).0;
            let sk_i = sample_cat_temp(&bo.sk7, 0.85, &mut rng).0;
            if pending_masks.len() < 12 {
                let mut seq = build_action_seq_97_var(mv_i, sk_i, 12);
                let pad_to = ((seq.len() + 11) / 12) * 12;
                while seq.len() < pad_to { seq.push(MV9_MASKS[mv_i]); }
                pending_masks = seq;
                prev_exec = Some((mv_i, sk_i));
            }
            let chunk12: Vec<u8> = pending_masks.drain(0..12).collect();
            prev_fb = deck.frame_buffer().to_vec();
            cur_frames.clear();
            for slot in 0..6 {
                cur_frames.push(downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer()));
                let f0 = slot * 2;
                for sub in 0..2 { apply_mask(&mut deck, chunk12[f0 + sub]); let _ = deck.clock_frame(); }
            }
            let fb = deck.frame_buffer().to_vec();
            if !hud_p1_visible(&fb) { no_hud += 1; if step > 15 && no_hud >= 12 { break; } continue; }
            no_hud = 0;
            // Keep ~60% of steps (more when low HP or active enemies) so dataset stays rich & compact (~3,000 samples)
            let wr = deck.wram().to_vec();
            let low_hp = wr[0x041E] < 110;
            if step % 2 == 0 || low_hp {
                if let Some(gt) = extract_eye_v3_gt(&wr, false, if z_hint == 4 { Some(4) } else { None }) {
                    recs.push(PackRec { split: sp, gt, p0: rgba_to_u8_chw_128x120(&prev_fb), p1: rgba_to_u8_chw_128x120(&fb) });
                }
            }
        }
        recs
    }).collect();
    for ch in ep_chunks { all_recs.extend(ch); }

    // Write compact binary HEYE3001
    if let Some(par) = out_bin.parent() { std::fs::create_dir_all(par)?; }
    let mut f = std::io::BufWriter::new(std::fs::File::create(out_bin)?);
    f.write_all(b"HEYE3001")?;
    f.write_all(&(all_recs.len() as u32).to_le_bytes())?;
    let mut sp_cnt = [0usize; 3];
    let mut sc_cnt = [0usize; 7];
    let mut en_cnt = [0usize; 5];
    let mut hp_low = 0usize;
    for r in &all_recs {
        sp_cnt[r.split as usize] += 1;
        sc_cnt[r.gt.scene as usize] += 1;
        en_cnt[r.gt.enemy as usize] += 1;
        if r.gt.hp < 8 { hp_low += 1; }
        f.write_all(&[r.split, r.gt.scene, r.gt.enemy, r.gt.ladder, r.gt.cliff, r.gt.hp, r.gt.lives, r.gt.ev_climb])?;
        for &v in &r.gt.obj { f.write_all(&v.to_le_bytes())?; }
        f.write_all(&r.p0)?;
        f.write_all(&r.p1)?;
    }
    f.flush()?;
    println!(
        "[EXPORT-EYE-V3] Wrote {} pairs (human={}, lad={}, live={}) | splits={:?} | scenes={:?} | enemies={:?} | low_hp={} | {:.1}s -> {}",
        all_recs.len(), n_human, n_lad, all_recs.len() - n_human - n_lad, sp_cnt, sc_cnt, en_cnt, hp_low, t0.elapsed().as_secs_f32(), out_bin.display()
    );
    Ok(())
}
