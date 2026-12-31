//! Phase 5 Hub Room Drive HTTP client & local folder incremental sync engine.
//! - Uses 8 MiB chunked resumable uploads with SHA-256 instant-upload (`秒传`) and offset resume.
//! - Streams downloads directly to disk with cross-platform path sanitization (`strip_verbatim_prefix`).

use crate::state::{
    HubDriveBreadcrumb, HubDriveListing, HubDriveNode, HubDriveUpload, HubDriveUploadPhase,
};
use quickagent_bridge::hub_local_db::DriveSyncRule;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const CHUNK_SIZE: usize = 8 * 1024 * 1024;

struct DriveUploadEntry {
    info: HubDriveUpload,
    cancel: Arc<AtomicBool>,
}

/// Thread-safe tracker for in-chat private cloud drive uploads (renders live progress bars
/// directly inside the chat message timeline without cluttering the composer).
#[derive(Clone, Default)]
pub(crate) struct DriveUploadStore {
    entries: Arc<Mutex<Vec<DriveUploadEntry>>>,
}

impl DriveUploadStore {
    pub fn insert(&self, info: HubDriveUpload) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut list) = self.entries.lock() {
            list.push(DriveUploadEntry {
                info,
                cancel: Arc::clone(&cancel),
            });
        }
        cancel
    }

    pub fn update(&self, id: &str, f: impl FnOnce(&mut HubDriveUpload)) {
        if let Ok(mut list) = self.entries.lock()
            && let Some(e) = list.iter_mut().find(|e| e.info.id == id)
        {
            f(&mut e.info);
        }
    }

    pub fn snapshot(&self) -> Vec<HubDriveUpload> {
        self.entries
            .lock()
            .map(|list| list.iter().map(|e| e.info.clone()).collect())
            .unwrap_or_default()
    }

    pub fn has_active(&self) -> bool {
        self.entries
            .lock()
            .map(|list| {
                list.iter().any(|e| {
                    matches!(
                        e.info.phase,
                        HubDriveUploadPhase::Hashing
                            | HubDriveUploadPhase::Uploading
                            | HubDriveUploadPhase::Finalizing
                    )
                })
            })
            .unwrap_or(false)
    }

    pub fn cancel_or_remove(&self, id: &str) {
        if let Ok(mut list) = self.entries.lock() {
            if let Some(pos) = list.iter().position(|e| e.info.id == id) {
                list[pos].cancel.store(true, Ordering::Release);
                list.remove(pos);
            }
        }
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut list) = self.entries.lock() {
            list.retain(|e| e.info.id != id);
        }
    }

    pub fn take_for_retry(&self, id: &str) -> Option<(String, String, PathBuf, bool)> {
        let mut list = self.entries.lock().ok()?;
        let pos = list.iter().position(|e| e.info.id == id)?;
        let entry = list.remove(pos);
        Some((
            entry.info.room_id,
            entry.info.parent_id,
            entry.info.local_path,
            entry.info.share_to_chat,
        ))
    }

    pub fn prune_synced(&self, synced_attachment_ids: &HashSet<String>) {
        if let Ok(mut list) = self.entries.lock() {
            list.retain(|e| {
                if !e.info.share_to_chat || !matches!(e.info.phase, HubDriveUploadPhase::Done) {
                    return true;
                }
                match &e.info.attachment_id {
                    Some(att_id) => !synced_attachment_ids.contains(att_id),
                    None => false,
                }
            });
        }
    }

    pub fn cancel_all(&self) {
        if let Ok(mut list) = self.entries.lock() {
            for e in list.iter_mut() {
                e.cancel.store(true, Ordering::Release);
            }
            list.clear();
        }
    }
}

struct ChunkProgressReader {
    inner: Cursor<Vec<u8>>,
    base_offset: u64,
    sent_in_chunk: u64,
    last_report_bytes: u64,
    last_report_at: Instant,
    store: DriveUploadStore,
    upload_id: String,
    cancel: Arc<AtomicBool>,
}

impl Read for ChunkProgressReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消上传"));
        }
        let max_slice = out.len().min(64 * 1024);
        let n = self.inner.read(&mut out[..max_slice])?;
        if n > 0 {
            self.sent_in_chunk = self.sent_in_chunk.saturating_add(n as u64);
            let now = Instant::now();
            let elapsed = now.duration_since(self.last_report_at);
            if elapsed >= Duration::from_millis(120)
                || self.sent_in_chunk.saturating_sub(self.last_report_bytes) >= 256 * 1024
            {
                let delta = self.sent_in_chunk.saturating_sub(self.last_report_bytes);
                let bps = if elapsed.as_secs_f64() > 0.001 {
                    (delta as f64 / elapsed.as_secs_f64()) as u64
                } else {
                    0
                };
                self.last_report_bytes = self.sent_in_chunk;
                self.last_report_at = now;
                let total_done = self.base_offset.saturating_add(self.sent_in_chunk);
                self.store.update(&self.upload_id, |u| {
                    u.phase = HubDriveUploadPhase::Uploading;
                    u.transferred = total_done.min(u.total_size);
                    if bps > 0 {
                        u.bytes_per_sec = if u.bytes_per_sec == 0 {
                            bps
                        } else {
                            (u.bytes_per_sec * 3 + bps) / 4
                        };
                    }
                });
            }
        }
        Ok(n)
    }
}

fn drive_client(server: &str, timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    let mut b = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(timeout_secs));
    if crate::kernel::hub::should_bypass_proxy(server) {
        b = b.no_proxy();
    }
    b.build()
        .map_err(|e| format!("初始化云盘网络客户端失败：{e}"))
}

fn api_base(server: &str) -> String {
    format!("{}/agent/hub/v2", server.trim().trim_end_matches('/'))
}

fn parse_error(resp: reqwest::blocking::Response) -> String {
    let status = resp.status();
    let txt = resp.text().unwrap_or_default();
    if let Ok(v) = serde_json::from_str::<Value>(&txt)
        && let Some(msg) = v["error"].as_str()
    {
        return msg.to_owned();
    }
    format!("请求失败（HTTP {status}）")
}

fn post_json(server: &str, token: &str, path: &str, body: Value) -> Result<Value, String> {
    let resp = drive_client(server, 30)?
        .post(format!("{}/{path}", api_base(server)))
        .bearer_auth(token)
        .json(&body)
        .send()
        .map_err(|e| format!("连接 Hub 失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(parse_error(resp));
    }
    resp.json::<Value>()
        .map_err(|e| format!("解析响应失败：{e}"))
}

pub(crate) fn create_private_room(
    server: &str,
    token: &str,
    name: &str,
) -> Result<(String, String, bool), String> {
    let v = post_json(server, token, "drive/private-room", json!({ "name": name }))?;
    let id = v["room_id"]
        .as_str()
        .ok_or_else(|| "服务端未返回私密盘房间号".to_owned())?
        .to_owned();
    let title = v["name"].as_str().unwrap_or(name).to_owned();
    let existing = v["existing"].as_bool().unwrap_or(false);
    Ok((id, title, existing))
}

pub(crate) fn list_nodes(
    server: &str,
    token: &str,
    room_id: &str,
    parent_id: &str,
    query: &str,
    include_trash: bool,
) -> Result<HubDriveListing, String> {
    let url = format!(
        "{}/drive/{}/nodes",
        api_base(server),
        urlencoding::encode(room_id)
    );
    let resp = drive_client(server, 25)?
        .get(url)
        .bearer_auth(token)
        .query(&[
            ("parent_id", parent_id),
            ("q", query),
            ("include_trash", if include_trash { "true" } else { "false" }),
        ])
        .send()
        .map_err(|e| format!("读取群云盘失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(parse_error(resp));
    }
    let v = resp
        .json::<Value>()
        .map_err(|e| format!("解析云盘列表失败：{e}"))?;
    let breadcrumbs = v["breadcrumbs"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|b| {
                    Some(HubDriveBreadcrumb {
                        id: b["id"].as_str()?.to_owned(),
                        name: b["name"].as_str()?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let nodes = v["nodes"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|n| {
                    Some(HubDriveNode {
                        id: n["id"].as_str()?.to_owned(),
                        room_id: n["room_id"].as_str().unwrap_or(room_id).to_owned(),
                        parent_id: n["parent_id"].as_str().unwrap_or("").to_owned(),
                        name: n["name"].as_str()?.to_owned(),
                        is_dir: n["is_dir"].as_bool().unwrap_or(false),
                        size: n["size"].as_u64().unwrap_or(0),
                        mime: n["mime"].as_str().unwrap_or("").to_owned(),
                        sha256: n["sha256"].as_str().unwrap_or("").to_owned(),
                        uploader_id: n["uploader_id"].as_str().unwrap_or("").to_owned(),
                        uploader_name: n["uploader_name"].as_str().unwrap_or("").to_owned(),
                        created: n["created"].as_i64().unwrap_or(0),
                        updated: n["updated"].as_i64().unwrap_or(0),
                        deleted_at: n["deleted_at"].as_i64(),
                        can_modify: n["can_modify"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(HubDriveListing {
        room_id: room_id.to_owned(),
        breadcrumbs,
        nodes,
        total_bytes: v["total_bytes"].as_u64().unwrap_or(0),
        file_count: v["file_count"].as_u64().unwrap_or(0),
        folder_count: v["folder_count"].as_u64().unwrap_or(0),
    })
}

pub(crate) fn mkdir(
    server: &str,
    token: &str,
    room_id: &str,
    parent_id: &str,
    name: &str,
) -> Result<String, String> {
    let v = post_json(
        server,
        token,
        "drive/mkdir",
        json!({ "room_id": room_id, "parent_id": parent_id, "name": name }),
    )?;
    Ok(v["node"]["id"].as_str().unwrap_or("").to_owned())
}

pub(crate) fn rename_node(
    server: &str,
    token: &str,
    room_id: &str,
    node_id: &str,
    name: &str,
) -> Result<(), String> {
    post_json(
        server,
        token,
        "drive/rename",
        json!({ "room_id": room_id, "node_id": node_id, "name": name }),
    )?;
    Ok(())
}

pub(crate) fn delete_node(
    server: &str,
    token: &str,
    room_id: &str,
    node_id: &str,
    permanent: bool,
) -> Result<(), String> {
    post_json(
        server,
        token,
        "drive/delete",
        json!({ "room_id": room_id, "node_id": node_id, "permanent": permanent }),
    )?;
    Ok(())
}

pub(crate) fn delete_by_attachment(
    server: &str,
    token: &str,
    room_id: &str,
    attachment_id: &str,
    seq: Option<i64>,
) -> Result<usize, String> {
    let v = post_json(
        server,
        token,
        "drive/delete-by-attachment",
        json!({
            "room_id": room_id,
            "attachment_id": attachment_id,
            "seq": seq,
            "permanent": false,
        }),
    )?;
    Ok(v["deleted_drive_nodes"].as_u64().unwrap_or(0) as usize)
}

pub(crate) fn restore_node(
    server: &str,
    token: &str,
    room_id: &str,
    node_id: &str,
) -> Result<(), String> {
    post_json(
        server,
        token,
        "drive/restore",
        json!({ "room_id": room_id, "node_id": node_id }),
    )?;
    Ok(())
}

pub(crate) fn save_attachment(
    server: &str,
    token: &str,
    room_id: &str,
    attachment_id: &str,
    parent_id: &str,
    name: &str,
) -> Result<(), String> {
    post_json(
        server,
        token,
        "drive/save-attachment",
        json!({
            "room_id": room_id,
            "attachment_id": attachment_id,
            "parent_id": parent_id,
            "name": name,
        }),
    )?;
    Ok(())
}

pub(crate) fn share_to_chat(
    server: &str,
    token: &str,
    room_id: &str,
    node_id: &str,
) -> Result<String, String> {
    let v = post_json(
        server,
        token,
        "drive/share-to-chat",
        json!({ "room_id": room_id, "node_id": node_id }),
    )?;
    Ok(v["attachment_id"].as_str().unwrap_or("").to_owned())
}

fn sha256_file_streaming(
    path: &Path,
    tracker: Option<(&DriveUploadStore, &str, &Arc<AtomicBool>)>,
) -> Result<(String, u64), String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("无法读取文件 {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    let mut last_report = Instant::now();
    loop {
        if let Some((_, _, cancel)) = tracker
            && cancel.load(Ordering::Acquire)
        {
            return Err("已取消上传".to_owned());
        }
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
        if let Some((store, uid, _)) = tracker
            && last_report.elapsed() >= Duration::from_millis(120)
        {
            last_report = Instant::now();
            store.update(uid, |u| {
                u.phase = HubDriveUploadPhase::Hashing;
                u.transferred = total.min(u.total_size);
            });
        }
    }
    if let Some((store, uid, _)) = tracker {
        store.update(uid, |u| {
            u.transferred = total.min(u.total_size);
        });
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, total))
}

/// Upload a local file via SHA-256 instant-upload (`秒传`) or 8 MiB resumable chunks,
/// returning `(node_id, status_message, instant)` while optionally streaming progress to `tracker`.
pub(crate) fn upload_file_chunked_meta(
    server: &str,
    token: &str,
    room_id: &str,
    parent_id: &str,
    path: &Path,
    tracker: Option<(&DriveUploadStore, &str, &Arc<AtomicBool>)>,
) -> Result<(String, String, bool), String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file.bin")
        .to_owned();
    let (sha_hex, total_size) = sha256_file_streaming(path, tracker)?;
    if total_size == 0 {
        return Err(format!("跳过空文件：{name}"));
    }
    if let Some((_, _, cancel)) = tracker
        && cancel.load(Ordering::Acquire)
    {
        return Err("已取消上传".to_owned());
    }
    let init = post_json(
        server,
        token,
        "drive/uploads/init",
        json!({
            "room_id": room_id,
            "parent_id": parent_id,
            "name": name,
            "mime": "",
            "total_size": total_size,
            "sha256": sha_hex,
        }),
    )?;
    if init["instant"].as_bool().unwrap_or(false) {
        let node_id = init["node"]["id"].as_str().unwrap_or("").to_owned();
        if let Some((store, uid, _)) = tracker {
            store.update(uid, |u| {
                u.phase = HubDriveUploadPhase::Finalizing;
                u.transferred = total_size;
                u.bytes_per_sec = 0;
                u.instant = true;
            });
        }
        return Ok((node_id, format!("秒传完成：{name}"), true));
    }
    let upload_id = init["upload_id"]
        .as_str()
        .ok_or_else(|| "服务端未返回上传任务编号".to_owned())?
        .to_owned();
    let chunk_size = (init["chunk_size"].as_u64().unwrap_or(CHUNK_SIZE as u64) as usize)
        .clamp(256 * 1024, CHUNK_SIZE);

    let client = drive_client(server, 180)?;
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("打开上传文件失败：{e}"))?;
    let mut offset: u64 = init["uploaded_bytes"].as_u64().unwrap_or(0);
    let resumed = init["resumed"].as_bool().unwrap_or(false) && offset > 0;
    let mut buf = vec![0u8; chunk_size];
    let mut final_node_id = String::new();

    if let Some((store, uid, _)) = tracker {
        store.update(uid, |u| {
            u.phase = HubDriveUploadPhase::Uploading;
            u.resumed = resumed;
            u.transferred = offset.min(total_size);
        });
    }

    while offset < total_size {
        if let Some((_, _, cancel)) = tracker
            && cancel.load(Ordering::Acquire)
        {
            return Err("已取消上传".to_owned());
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| format!("文件定位失败：{e}"))?;
        let want = ((total_size - offset) as usize).min(chunk_size);
        let mut filled = 0;
        while filled < want {
            let n = file
                .read(&mut buf[filled..want])
                .map_err(|e| format!("读取分片失败：{e}"))?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        let chunk_url = format!("{}/drive/uploads/{upload_id}/chunk", api_base(server));
        let mut attempts = 0;
        loop {
            if let Some((_, _, cancel)) = tracker
                && cancel.load(Ordering::Acquire)
            {
                return Err("已取消上传".to_owned());
            }
            attempts += 1;
            let body = if let Some((store, uid, cancel)) = tracker {
                let reader = ChunkProgressReader {
                    inner: Cursor::new(buf[..filled].to_vec()),
                    base_offset: offset,
                    sent_in_chunk: 0,
                    last_report_bytes: 0,
                    last_report_at: Instant::now(),
                    store: store.clone(),
                    upload_id: uid.to_owned(),
                    cancel: Arc::clone(cancel),
                };
                reqwest::blocking::Body::sized(reader, filled as u64)
            } else {
                reqwest::blocking::Body::from(buf[..filled].to_vec())
            };
            let res = client
                .put(&chunk_url)
                .bearer_auth(token)
                .header("X-Hub-Offset", offset.to_string())
                .body(body)
                .send();
            match res {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(v) = resp.json::<Value>()
                        && let Some(nid) = v["node"]["id"].as_str()
                        && !nid.is_empty()
                    {
                        final_node_id = nid.to_owned();
                    }
                    offset = offset.saturating_add(filled as u64);
                    if let Some((store, uid, _)) = tracker {
                        store.update(uid, |u| {
                            u.transferred = offset.min(total_size);
                        });
                    }
                    break;
                }
                Ok(resp) if attempts < 3 && (resp.status().is_server_error() || resp.status().as_u16() == 409) => {
                    std::thread::sleep(Duration::from_millis(400 * attempts as u64));
                    // Re-sync offset from server before retrying
                    if let Ok(st_resp) = client
                        .get(format!("{}/drive/uploads/{upload_id}", api_base(server)))
                        .bearer_auth(token)
                        .send()
                        && let Ok(st_val) = st_resp.json::<Value>()
                        && let Some(srv_off) = st_val["uploaded_bytes"].as_u64()
                    {
                        offset = srv_off;
                        break;
                    }
                }
                Ok(resp) => return Err(parse_error(resp)),
                Err(_) if tracker.is_some_and(|(_, _, c)| c.load(Ordering::Acquire)) => {
                    return Err("已取消上传".to_owned());
                }
                Err(_) if attempts < 3 => {
                    std::thread::sleep(Duration::from_millis(500 * attempts as u64));
                    if let Ok(st_resp) = client
                        .get(format!("{}/drive/uploads/{upload_id}", api_base(server)))
                        .bearer_auth(token)
                        .send()
                        && let Ok(st_val) = st_resp.json::<Value>()
                        && let Some(srv_off) = st_val["uploaded_bytes"].as_u64()
                        && srv_off != offset
                    {
                        offset = srv_off;
                        break;
                    }
                    continue;
                }
                Err(e) => return Err(format!("上传分片中断：{e}")),
            }
        }
    }
    if let Some((store, uid, _)) = tracker {
        store.update(uid, |u| {
            u.phase = HubDriveUploadPhase::Finalizing;
            u.transferred = total_size;
            u.bytes_per_sec = 0;
        });
    }
    Ok((final_node_id, format!("已上传：{name}"), false))
}

/// Upload a local file via SHA-256 instant-upload (`秒传`) or 8 MiB resumable chunks.
pub(crate) fn upload_file_chunked(
    server: &str,
    token: &str,
    room_id: &str,
    parent_id: &str,
    path: &Path,
) -> Result<String, String> {
    upload_file_chunked_meta(server, token, room_id, parent_id, path, None).map(|(_, msg, _)| msg)
}

/// Upload a file directly to a room's cloud drive (8 MiB chunks + SHA-256 instant-upload)
/// with live progress tracking, and zero-copy share it into the room's chat timeline.
#[allow(clippy::too_many_arguments)]
pub(crate) fn upload_file_chunked_and_share_tracked(
    store: &DriveUploadStore,
    upload_id: &str,
    cancel: &Arc<AtomicBool>,
    server: &str,
    token: &str,
    room_id: &str,
    parent_id: &str,
    path: &Path,
) -> Result<(String, String, bool), String> {
    let (node_id, msg, instant) = upload_file_chunked_meta(
        server,
        token,
        room_id,
        parent_id,
        path,
        Some((store, upload_id, cancel)),
    )?;
    if node_id.is_empty() {
        return Err("文件已上传到云盘，但服务端未返回文件编号".to_owned());
    }
    let att_id = share_to_chat(server, token, room_id, &node_id)?;
    let full_msg = if instant {
        format!("{msg}（已秒存至私密云盘）")
    } else {
        format!("{msg}（已存至私密云盘，随时可下载）")
    };
    Ok((att_id, full_msg, instant))
}

pub(crate) fn download_drive_file_tracked(
    server: &str,
    token: &str,
    node_id: &str,
    dest: &Path,
    expected_size: u64,
    tracker: Option<(&crate::kernel::hub::HubDownloadStore, &str, &crate::kernel::hub::HubDownloadPause)>,
) -> Result<Option<PathBuf>, String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建下载目录：{e}"))?;
    }
    let url = format!(
        "{}/drive/files/{}",
        api_base(server),
        urlencoding::encode(node_id)
    );
    let part_name = format!(
        "{}.qapart",
        dest.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("download.bin")
    );
    let tmp = dest.with_file_name(part_name);
    let mut b = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(None);
    if crate::kernel::hub::should_bypass_proxy(server) {
        b = b.no_proxy();
    }
    let client = b
        .build()
        .map_err(|e| format!("初始化云盘下载客户端失败：{e}"))?;

    for attempt in 0..2 {
        if let Some((_, _, pause)) = tracker
            && pause.is_paused()
        {
            return Ok(None);
        }
        let existing_len = std::fs::metadata(&tmp)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .unwrap_or(0);
        let mut req = client.get(&url).bearer_auth(token);
        if existing_len > 0 {
            req = req.header("Range", format!("bytes={existing_len}-"));
        }
        let mut resp = req
            .send()
            .map_err(|e| format!("下载云盘文件失败：{e}"))?;
        let status = resp.status();
        if status.as_u16() == 416 && existing_len > 0 && attempt == 0 {
            // Existing `.qapart` exceeded or didn't match remote length; reset and download cleanly.
            let _ = std::fs::remove_file(&tmp);
            continue;
        }
        if !status.is_success() {
            return Err(parse_error(resp));
        }
        let resuming = status.as_u16() == 206 && existing_len > 0;
        let content_range_total = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(crate::kernel::hub::parse_content_range_total);
        let total_size = if resuming {
            content_range_total
                .or_else(|| resp.content_length().map(|cl| existing_len.saturating_add(cl)))
                .unwrap_or(expected_size)
        } else {
            resp.content_length().unwrap_or(expected_size)
        };
        let mut downloaded = if resuming { existing_len } else { 0 };
        if let Some((store, key, _)) = tracker {
            store.update(key, |d| {
                d.total_size = total_size.max(d.total_size);
                d.downloaded = downloaded;
                d.resumed = resuming;
                d.phase = crate::state::HubDownloadPhase::Downloading;
            });
        }

        let mut out = if resuming {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .open(&tmp)
                .map_err(|e| format!("打开续传临时文件失败：{e}"))?;
            f.set_len(existing_len)
                .map_err(|e| format!("定位续传临时文件失败：{e}"))?;
            f.seek(SeekFrom::Start(existing_len))
                .map_err(|e| format!("定位续传临时文件失败：{e}"))?;
            f
        } else {
            std::fs::File::create(&tmp).map_err(|e| format!("创建目标文件失败：{e}"))?
        };

        let mut buf = vec![0u8; 64 * 1024];
        let mut last_report_at = Instant::now();
        let mut last_report_bytes = downloaded;

        // Keep `.qapart` intact on pause or mid-stream interruption so the next download resumes via HTTP Range.
        loop {
            if let Some((store, key, pause)) = tracker
                && pause.is_paused()
            {
                let _ = out.flush();
                store.mark_paused(key, Some(downloaded));
                return Ok(None);
            }
            let n = match resp.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    let _ = out.flush();
                    if let Some((store, key, pause)) = tracker {
                        if pause.is_paused() {
                            store.mark_paused(key, Some(downloaded));
                            return Ok(None);
                        }
                        store.update(key, |d| {
                            d.downloaded = downloaded;
                            d.bytes_per_sec = 0;
                        });
                    }
                    return Err(format!("下载中断（已保留断点，点击继续可续传）：{e}"));
                }
            };
            if let Err(e) = out.write_all(&buf[..n]) {
                let _ = out.flush();
                return Err(format!("写入下载文件失败：{e}"));
            }
            downloaded = downloaded.saturating_add(n as u64);
            if let Some((store, key, _)) = tracker {
                let now = Instant::now();
                let elapsed = now.duration_since(last_report_at);
                let delta = downloaded.saturating_sub(last_report_bytes);
                if elapsed >= Duration::from_millis(120) || delta >= 256 * 1024 {
                    let bps = if elapsed.as_secs_f64() > 0.001 {
                        (delta as f64 / elapsed.as_secs_f64()) as u64
                    } else {
                        0
                    };
                    last_report_at = now;
                    last_report_bytes = downloaded;
                    store.update(key, |d| {
                        d.downloaded = downloaded;
                        if total_size > 0 {
                            d.total_size = total_size;
                        }
                        if bps > 0 {
                            d.bytes_per_sec = if d.bytes_per_sec == 0 {
                                bps
                            } else {
                                (d.bytes_per_sec * 3 + bps) / 4
                            };
                        }
                    });
                }
            }
        }
        out.flush().ok();
        drop(out);
        if dest.exists() {
            let _ = std::fs::remove_file(dest);
        }
        std::fs::rename(&tmp, dest).map_err(|e| format!("保存文件失败：{e}"))?;
        if let Some((store, key, _)) = tracker {
            store.remove(key);
        }
        return Ok(Some(dest.to_path_buf()));
    }
    Err("下载云盘文件失败：断点校验重试次数已用尽".to_owned())
}

#[allow(dead_code)]
pub(crate) fn download_drive_file(
    server: &str,
    token: &str,
    node_id: &str,
    dest: &Path,
) -> Result<PathBuf, String> {
    download_drive_file_tracked(server, token, node_id, dest, 0, None)?
        .ok_or_else(|| "下载已暂停".to_owned())
}

fn ensure_remote_folder_path(
    server: &str,
    token: &str,
    room_id: &str,
    segments: &[String],
    dir_cache: &mut HashMap<(String, String), String>,
) -> Result<String, String> {
    let mut cur_parent = String::new();
    for seg in segments {
        let key = (cur_parent.clone(), seg.to_lowercase());
        if let Some(existing) = dir_cache.get(&key) {
            cur_parent = existing.clone();
            continue;
        }
        let listing = list_nodes(server, token, room_id, &cur_parent, "", false)?;
        for n in &listing.nodes {
            if n.is_dir {
                dir_cache.insert((cur_parent.clone(), n.name.to_lowercase()), n.id.clone());
            }
        }
        if let Some(existing) = dir_cache.get(&key) {
            cur_parent = existing.clone();
        } else {
            let created = mkdir(server, token, room_id, &cur_parent, seg)?;
            dir_cache.insert(key, created.clone());
            cur_parent = created;
        }
    }
    Ok(cur_parent)
}

/// Incrementally sync bound local folders into a room drive, respecting include extensions and excludes.
pub(crate) fn sync_local_folders_to_room(
    server: &str,
    token: &str,
    room_id: &str,
    rule: &DriveSyncRule,
) -> Result<String, String> {
    if rule.local_dirs.is_empty() {
        return Err("尚未绑定本机同步目录，请先点击「添加本机目录」".into());
    }
    let include_exts: HashSet<String> = rule
        .include_exts
        .split([',', ';', ' ', '\n'])
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let excludes: Vec<String> = rule
        .exclude_patterns
        .split([',', ';', '\n'])
        .map(|s| s.trim().trim_matches(['/', '\\']).to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut dir_cache: HashMap<(String, String), String> = HashMap::new();
    let mut existing_files_cache: HashMap<String, HashSet<(String, u64)>> = HashMap::new();
    let mut uploaded = 0usize;
    let mut skipped = 0usize;

    for raw_dir in &rule.local_dirs {
        let root = PathBuf::from(raw_dir);
        if !root.is_dir() {
            continue;
        }
        let root_name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("本地同步")
            .to_owned();
        let mut stack = vec![(root.clone(), vec!["本地同步".to_owned(), root_name])];
        while let Some((cur_fs, rel_segs)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&cur_fs) else {
                continue;
            };
            for entry in rd.flatten() {
                let path = entry.path();
                let fname = entry.file_name().to_string_lossy().into_owned();
                let lower = fname.to_ascii_lowercase();
                if excludes.iter().any(|ex| lower == *ex) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if meta.is_dir() {
                    let mut next = rel_segs.clone();
                    next.push(fname);
                    stack.push((path, next));
                } else if meta.is_file() {
                    let len = meta.len();
                    if len == 0 {
                        continue;
                    }
                    if !include_exts.is_empty() {
                        let ext = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|s| s.to_ascii_lowercase())
                            .unwrap_or_default();
                        if !include_exts.contains(&ext) {
                            continue;
                        }
                    }
                    let remote_parent = ensure_remote_folder_path(
                        server,
                        token,
                        room_id,
                        &rel_segs,
                        &mut dir_cache,
                    )?;
                    let seen = existing_files_cache.entry(remote_parent.clone()).or_insert_with(|| {
                        list_nodes(server, token, room_id, &remote_parent, "", false)
                            .map(|l| {
                                l.nodes
                                    .into_iter()
                                    .filter(|n| !n.is_dir)
                                    .map(|n| (n.name.to_ascii_lowercase(), n.size))
                                    .collect()
                            })
                            .unwrap_or_default()
                    });
                    if seen.contains(&(lower.clone(), len)) {
                        skipped += 1;
                        continue;
                    }
                    upload_file_chunked(server, token, room_id, &remote_parent, &path)?;
                    seen.insert((lower, len));
                    uploaded += 1;
                }
            }
        }
    }
    Ok(format!(
        "目录同步完成：新上传 {uploaded} 个文件，跳过已存在 {skipped} 个"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn hub_drive_download_resumes_partial_file_via_http_range() {
        let payload: Vec<u8> = (0u8..=255u8).collect();
        let payload_srv = payload.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut range_start: Option<usize> = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(rest) = lower.strip_prefix("range: bytes=")
                    && let Some(start_str) = rest.trim().strip_suffix('-')
                {
                    range_start = start_str.parse::<usize>().ok();
                }
            }
            let start = range_start.expect("expected Range header from resumable download");
            assert_eq!(start, 100);
            let slice = &payload_srv[start..];
            let resp_head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                slice.len(),
                start,
                payload_srv.len() - 1,
                payload_srv.len()
            );
            stream.write_all(resp_head.as_bytes()).unwrap();
            stream.write_all(slice).unwrap();
            stream.flush().unwrap();
        });

        let dir = std::env::temp_dir().join(format!(
            "qa_hub_drive_range_resume_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("sample.bin");
        let part = dir.join("sample.bin.qapart");
        std::fs::write(&part, &payload[..100]).unwrap();

        let out = download_drive_file(&format!("http://{addr}"), "tok", "fil_1", &dest).unwrap();
        assert_eq!(out, dest);
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        assert!(!part.exists());

        srv.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
