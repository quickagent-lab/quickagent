//! Pure-Rust Zero-Unpack Elden Ring `BHD5` / `BDT` Dynamic Virtual Filesystem (VFS).
//!
//! Eliminates UXM's 62 GB disk unpack by:
//! 1. Extracting the 5 public PKCS#1 RSA keys directly from the user's local `eldenring.exe`
//!    (zero embedded copyrighted keys in source code).
//! 2. Decrypting only the 15.6 MB `.bhd` index headers in parallel via `rayon` (and caching
//!    the decrypted index to temp cache for <50ms warm loads).
//! 3. Providing a 3-layer overlay VFS (`output_dir/mod` -> `mod_a_dir/mod` -> `Data0..3/DLC.bdt`)
//!    that seeks directly to the exact encrypted byte range on demand and decrypts with AES-128-ECB.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::UNIX_EPOCH,
};

use aes::{
    Aes128Dec,
    cipher::{BlockCipherDecrypt, KeyInit},
};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use num_bigint::BigUint;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::dcx::clean_path_display;

/// FromSoftware Elden Ring 64-bit path hash (`0x85` = 133 multiplier over `/`-prefixed lowercase POSIX path).
pub fn from_path_hash64(path: &str) -> u64 {
    let norm = path.trim().replace('\\', "/").to_ascii_lowercase();
    let with_slash = if norm.starts_with('/') {
        norm
    } else {
        format!("/{norm}")
    };
    with_slash
        .bytes()
        .fold(0u64, |h, b| h.wrapping_mul(0x85).wrapping_add(b as u64))
}

#[derive(Clone, Debug)]
struct RsaPubKey {
    n: BigUint,
    e: BigUint,
}

fn read_der_tlv(buf: &[u8], pos: usize) -> Result<(u8, &[u8], usize)> {
    let tag = *buf.get(pos).ok_or_else(|| anyhow!("DER truncated tag"))?;
    let mut i = pos + 1;
    let first = *buf.get(i).ok_or_else(|| anyhow!("DER truncated len"))?;
    i += 1;
    let len = if (first & 0x80) == 0 {
        first as usize
    } else {
        let nbytes = (first & 0x7F) as usize;
        if nbytes == 0 || nbytes > 4 || i + nbytes > buf.len() {
            bail!("Invalid DER length encoding");
        }
        let mut v = 0usize;
        for &b in &buf[i..i + nbytes] {
            v = (v << 8) | (b as usize);
        }
        i += nbytes;
        v
    };
    if i + len > buf.len() {
        bail!("DER payload out of bounds");
    }
    Ok((tag, &buf[i..i + len], i + len))
}

fn parse_pkcs1_rsa_pem(pem: &[u8]) -> Result<RsaPubKey> {
    let mut b64 = String::with_capacity(pem.len());
    for line in pem.split(|&b| b == b'\n' || b == b'\r') {
        if line.is_empty() || line.starts_with(b"-----") {
            continue;
        }
        b64.push_str(std::str::from_utf8(line)?);
    }
    let der = base64::engine::general_purpose::STANDARD
        .decode(b64.as_bytes())
        .context("decode RSA PEM base64")?;
    let (tag, seq, _) = read_der_tlv(&der, 0)?;
    if tag != 0x30 {
        bail!("Expected ASN.1 SEQUENCE in PKCS#1 key");
    }
    let (_, n_bytes, next) = read_der_tlv(seq, 0)?;
    let (_, e_bytes, _) = read_der_tlv(seq, next)?;
    Ok(RsaPubKey {
        n: BigUint::from_bytes_be(n_bytes),
        e: BigUint::from_bytes_be(e_bytes),
    })
}

/// Extract all embedded PKCS#1 RSA public keys directly from the user's `eldenring.exe`.
fn extract_rsa_keys_from_exe(exe_path: &Path) -> Result<Vec<RsaPubKey>> {
    let bytes = fs::read(exe_path)
        .with_context(|| format!("读取游戏主程序失败: {}", clean_path_display(exe_path)))?;
    let begin = b"-----BEGIN RSA PUBLIC KEY-----";
    let end = b"-----END RSA PUBLIC KEY-----";
    let mut keys = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = bytes[pos..].windows(begin.len()).position(|w| w == begin) {
        let start = pos + rel;
        let search_after = start + begin.len();
        if let Some(end_rel) = bytes[search_after..].windows(end.len()).position(|w| w == end) {
            let stop = search_after + end_rel + end.len();
            if let Ok(k) = parse_pkcs1_rsa_pem(&bytes[start..stop]) {
                keys.push(k);
            }
            pos = stop;
        } else {
            break;
        }
    }
    if keys.is_empty() {
        bail!(
            "未在 {} 中找到 RSA 公钥（请确认指向正版 eldenring.exe）",
            clean_path_display(exe_path)
        );
    }
    Ok(keys)
}

fn decrypt_rsa_block(block: &[u8], key: &RsaPubKey) -> [u8; 255] {
    let c = BigUint::from_bytes_be(block);
    let m = c.modpow(&key.e, &key.n);
    let raw = m.to_bytes_be();
    let mut out = [0u8; 255];
    // Plaintext block is 256 bytes big-endian with a leading 0x00 padding byte (strip byte 0 -> 255 bytes).
    if raw.len() >= 255 {
        let start = raw.len() - 255;
        out.copy_from_slice(&raw[start..]);
    } else {
        let dst_start = 255 - raw.len();
        out[dst_start..].copy_from_slice(&raw);
    }
    out
}

fn decrypt_bhd_with_cache(bhd_path: &Path, keys: &[RsaPubKey]) -> Result<Vec<u8>> {
    let meta = fs::metadata(bhd_path)?;
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fname = bhd_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("archive.bhd");

    let cache_dir = std::env::temp_dir().join("quickagent_er_bhd_cache");
    let cache_file = cache_dir.join(format!("{fname}.{len}.{mtime}.dec"));
    if cache_file.is_file() {
        if let Ok(cached) = fs::read(&cache_file) {
            if cached.starts_with(b"BHD5") {
                return Ok(cached);
            }
        }
    }

    let raw = fs::read(bhd_path)
        .with_context(|| format!("读取 BHD 失败: {}", clean_path_display(bhd_path)))?;
    if raw.starts_with(b"BHD5") {
        return Ok(raw);
    }
    if raw.len() < 256 {
        bail!("BHD 文件过小: {}", clean_path_display(bhd_path));
    }

    // Match the right public key against block 0
    let matched_key = keys
        .iter()
        .find(|k| {
            let blk0 = decrypt_rsa_block(&raw[..256], k);
            &blk0[0..4] == b"BHD5"
        })
        .ok_or_else(|| {
            anyhow!(
                "未能为 {} 匹配到有效的 RSA 公钥",
                clean_path_display(bhd_path)
            )
        })?;

    let block_count = raw.len() / 256;
    let blocks: Vec<[u8; 255]> = (0..block_count)
        .into_par_iter()
        .map(|i| decrypt_rsa_block(&raw[i * 256..(i + 1) * 256], matched_key))
        .collect();

    let mut plain = Vec::with_capacity(block_count * 255);
    for blk in blocks {
        plain.extend_from_slice(&blk);
    }
    if plain.len() >= 16 {
        let declared_size = u32::from_le_bytes(plain[12..16].try_into()?) as usize;
        if declared_size > 0 && declared_size <= plain.len() {
            plain.truncate(declared_size);
        }
    }

    let _ = fs::create_dir_all(&cache_dir);
    let _ = fs::write(&cache_file, &plain);
    Ok(plain)
}

#[derive(Clone, Debug)]
pub struct BhdEntry {
    pub archive_index: usize,
    pub hash: u64,
    pub padded_size: u32,
    pub unpadded_size: u32,
    pub file_offset: u64,
    pub aes_key: Option<[u8; 16]>,
    pub encrypted_ranges: Vec<(i64, i64)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArchiveMountInfo {
    pub name: String,
    pub salt: String,
    pub entry_count: usize,
    pub bdt_size_mb: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VfsStatus {
    pub game_dir: String,
    pub mod_a_dir: Option<String>,
    pub output_dir: Option<String>,
    pub total_vanilla_entries: usize,
    pub total_bdt_gb: f64,
    pub archives: Vec<ArchiveMountInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum VfsSource {
    OutputOverlay,
    ModAOverlay,
    VanillaBdt(String),
}

/// 3-Layer Zero-Unpack Elden Ring Virtual Filesystem.
pub struct EldenVfs {
    pub game_dir: PathBuf,
    pub mod_a_dir: Option<PathBuf>,
    pub output_dir: Option<PathBuf>,
    bdt_paths: Vec<(String, PathBuf)>,
    archive_infos: Vec<ArchiveMountInfo>,
    index: HashMap<u64, BhdEntry>,
    matbin_cache: OnceLock<crate::tpf::MatbinLibrary>,
}

fn read_u32_le(data: &[u8], off: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(off..off + 4)
            .ok_or_else(|| anyhow!("BHD5 truncated at 0x{off:x}"))?
            .try_into()?,
    ))
}

fn read_u64_le(data: &[u8], off: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        data.get(off..off + 8)
            .ok_or_else(|| anyhow!("BHD5 truncated at 0x{off:x}"))?
            .try_into()?,
    ))
}

fn read_i64_le(data: &[u8], off: usize) -> Result<i64> {
    Ok(read_u64_le(data, off)? as i64)
}

impl EldenVfs {
    /// Mount `Data0..Data3` + `DLC` directly from `game_dir` (0 GB disk unpack) plus optional Mod overlays.
    pub fn mount(
        game_dir: &Path,
        mod_a_dir: Option<&Path>,
        output_dir: Option<&Path>,
    ) -> Result<Self> {
        let exe_path = game_dir.join("eldenring.exe");
        if !exe_path.is_file() {
            bail!(
                "未找到原版 eldenring.exe: {}",
                clean_path_display(&exe_path)
            );
        }
        let keys = extract_rsa_keys_from_exe(&exe_path)?;

        let candidates = ["Data0", "Data1", "Data2", "Data3", "DLC"];
        let mut bdt_paths = Vec::new();
        let mut archive_infos = Vec::new();
        let mut index: HashMap<u64, BhdEntry> = HashMap::with_capacity(60_000);

        for name in candidates {
            let bhd_path = game_dir.join(format!("{name}.bhd"));
            let bdt_path = game_dir.join(format!("{name}.bdt"));
            if !bhd_path.is_file() || !bdt_path.is_file() {
                continue;
            }
            let plain = decrypt_bhd_with_cache(&bhd_path, &keys)?;
            if plain.len() < 0x24 || &plain[0..4] != b"BHD5" {
                bail!("BHD5 解密头异常: {}", clean_path_display(&bhd_path));
            }
            let bucket_count = read_u32_le(&plain, 16)? as usize;
            let buckets_offset = read_u32_le(&plain, 20)? as usize;
            let salt_len = read_u32_le(&plain, 24)? as usize;
            let salt = String::from_utf8_lossy(
                plain.get(28..28 + salt_len).unwrap_or_default(),
            )
            .to_string();

            let archive_idx = bdt_paths.len();
            let bdt_mb = fs::metadata(&bdt_path)
                .map(|m| m.len() as f64 / (1024.0 * 1024.0))
                .unwrap_or(0.0);
            bdt_paths.push((name.to_owned(), bdt_path));

            let mut entry_count = 0usize;
            for bi in 0..bucket_count {
                let boff = buckets_offset + bi * 8;
                let cnt = read_u32_le(&plain, boff)? as usize;
                let list_off = read_u32_le(&plain, boff + 4)? as usize;
                for ei in 0..cnt {
                    let eoff = list_off + ei * 40;
                    if eoff + 40 > plain.len() {
                        break;
                    }
                    let hash = read_u64_le(&plain, eoff)?;
                    let padded_size = read_u32_le(&plain, eoff + 8)?;
                    let unpadded_size = read_u32_le(&plain, eoff + 12)?;
                    let file_offset = read_u64_le(&plain, eoff + 16)?;
                    let _sha_off = read_u64_le(&plain, eoff + 24)?;
                    let aes_off = read_u64_le(&plain, eoff + 32)? as usize;

                    let (aes_key, encrypted_ranges) = if aes_off > 0 && aes_off + 20 <= plain.len()
                    {
                        let mut k = [0u8; 16];
                        k.copy_from_slice(&plain[aes_off..aes_off + 16]);
                        let rcnt = read_u32_le(&plain, aes_off + 16)? as usize;
                        let mut ranges = Vec::with_capacity(rcnt.min(16));
                        for ri in 0..rcnt.min(64) {
                            let ro = aes_off + 20 + ri * 16;
                            if ro + 16 > plain.len() {
                                break;
                            }
                            let s = read_i64_le(&plain, ro)?;
                            let e = read_i64_le(&plain, ro + 8)?;
                            if s >= 0 && e > s {
                                ranges.push((s, e));
                            }
                        }
                        (Some(k), ranges)
                    } else {
                        (None, Vec::new())
                    };

                    index.insert(
                        hash,
                        BhdEntry {
                            archive_index: archive_idx,
                            hash,
                            padded_size,
                            unpadded_size,
                            file_offset,
                            aes_key,
                            encrypted_ranges,
                        },
                    );
                    entry_count += 1;
                }
            }
            archive_infos.push(ArchiveMountInfo {
                name: name.to_owned(),
                salt,
                entry_count,
                bdt_size_mb: (bdt_mb * 10.0).round() / 10.0,
            });
        }

        Ok(Self {
            game_dir: game_dir.to_path_buf(),
            mod_a_dir: mod_a_dir.map(Path::to_path_buf),
            output_dir: output_dir.map(Path::to_path_buf),
            bdt_paths,
            archive_infos,
            index,
            matbin_cache: OnceLock::new(),
        })
    }

    /// Lazily load and cache Elden Ring's `allmaterial.matbinbnd.dcx` (+ DLC) material-to-texture library.
    pub fn matbin_library(&self, tc: &crate::dcx::ExternalToolchain) -> &crate::tpf::MatbinLibrary {
        self.matbin_cache
            .get_or_init(|| crate::tpf::MatbinLibrary::load_from_vfs(self, tc))
    }

    pub fn status(&self) -> VfsStatus {
        let total_mb: f64 = self.archive_infos.iter().map(|a| a.bdt_size_mb).sum();
        VfsStatus {
            game_dir: clean_path_display(&self.game_dir),
            mod_a_dir: self.mod_a_dir.as_deref().map(clean_path_display),
            output_dir: self.output_dir.as_deref().map(clean_path_display),
            total_vanilla_entries: self.index.len(),
            total_bdt_gb: (total_mb / 1024.0 * 100.0).round() / 100.0,
            archives: self.archive_infos.clone(),
        }
    }

    fn resolve_overlay(root: &Path, rel_no_slash: &str) -> Option<PathBuf> {
        let p1 = root.join("mod").join(rel_no_slash);
        if p1.is_file() {
            return Some(p1);
        }
        let p2 = root.join(rel_no_slash);
        if p2.is_file() {
            return Some(p2);
        }
        None
    }

    pub fn contains_vanilla(&self, virtual_path: &str) -> bool {
        self.index.contains_key(&from_path_hash64(virtual_path))
    }

    /// Return `(archive_name, unpadded_size)` if `virtual_path` exists in Vanilla/DLC BHD5 index.
    pub fn vanilla_entry_info(&self, virtual_path: &str) -> Option<(&str, u64)> {
        let entry = self.index.get(&from_path_hash64(virtual_path))?;
        let (arch_name, _) = self.bdt_paths.get(entry.archive_index)?;
        Some((arch_name.as_str(), entry.unpadded_size as u64))
    }

    /// Return `(output_dir, mod_a_dir)` overlay roots currently mounted in this VFS.
    pub fn overlay_dirs(&self) -> (Option<&Path>, Option<&Path>) {
        (self.output_dir.as_deref(), self.mod_a_dir.as_deref())
    }

    /// Read any Elden Ring asset (e.g. `map/mapstudio/m28_00_00_00.msb.dcx` or
    /// `asset/aeg/aeg099/aeg099_001.geombnd.dcx`) seamlessly across Output -> Mod A -> Vanilla BDT.
    pub fn read_file(&self, virtual_path: &str) -> Result<(Vec<u8>, VfsSource)> {
        let rel_no_slash = virtual_path
            .trim()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();

        // Layer 1: Output overlay
        if let Some(ref out_dir) = self.output_dir {
            if let Some(p) = Self::resolve_overlay(out_dir, &rel_no_slash) {
                return Ok((fs::read(&p)?, VfsSource::OutputOverlay));
            }
        }
        // Layer 2: Mod A overlay (e.g. Convergence 3.0.4)
        if let Some(ref a_dir) = self.mod_a_dir {
            if let Some(p) = Self::resolve_overlay(a_dir, &rel_no_slash) {
                return Ok((fs::read(&p)?, VfsSource::ModAOverlay));
            }
        }
        // Layer 3: On-demand seek + AES-128-ECB decrypt directly from Vanilla BDT!
        self.read_vanilla_only(&rel_no_slash)
    }

    /// Read directly from Vanilla `Data0..3.bdt` / `DLC.bdt` without overlay fallback.
    pub fn read_vanilla_only(&self, virtual_path: &str) -> Result<(Vec<u8>, VfsSource)> {
        let hash = from_path_hash64(virtual_path);
        let entry = self.index.get(&hash).ok_or_else(|| {
            anyhow!("VFS 未命中资产: {virtual_path} (hash=0x{hash:016X})")
        })?;
        let (arch_name, bdt_path) = &self.bdt_paths[entry.archive_index];
        let mut f = File::open(bdt_path)
            .with_context(|| format!("打开 BDT 失败: {}", clean_path_display(bdt_path)))?;
        f.seek(SeekFrom::Start(entry.file_offset))?;
        let mut buf = vec![0u8; entry.padded_size as usize];
        f.read_exact(&mut buf)?;

        if let Some(key) = entry.aes_key {
            let cipher = Aes128Dec::new_from_slice(&key)
                .map_err(|_| anyhow!("Invalid BHD5 AES-128 key"))?;
            for &(start, end) in &entry.encrypted_ranges {
                let s = (start as usize).min(buf.len());
                let e = (end as usize).min(buf.len());
                let mut pos = s;
                while pos + 16 <= e {
                    let chunk: &mut [u8; 16] = (&mut buf[pos..pos + 16]).try_into().unwrap();
                    cipher.decrypt_block(chunk.into());
                    pos += 16;
                }
            }
        }

        if entry.unpadded_size > 0 && (entry.unpadded_size as usize) <= buf.len() {
            buf.truncate(entry.unpadded_size as usize);
        }

        Ok((buf, VfsSource::VanillaBdt(arch_name.clone())))
    }
}
