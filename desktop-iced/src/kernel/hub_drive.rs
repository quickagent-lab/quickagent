//! Phase 5 Hub Room Drive HTTP client & local folder incremental sync engine.
//! - Uses 8 MiB chunked resumable uploads with SHA-256 instant-upload (`秒传`) and offset resume.
//! - Streams downloads directly to disk with cross-platform path sanitization (`strip_verbatim_prefix`).

use crate::state::{HubDriveBreadcrumb, HubDriveListing, HubDriveNode};
use quickagent_bridge::hub_local_db::DriveSyncRule;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const CHUNK_SIZE: usize = 8 * 1024 * 1024;

fn drive_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(timeout_secs))
        .build()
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
    let resp = drive_client(30)?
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
    let resp = drive_client(25)?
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

fn sha256_file_streaming(path: &Path) -> Result<(String, u64), String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("无法读取文件 {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, total))
}

/// Upload a local file via SHA-256 instant-upload (`秒传`) or 8 MiB resumable chunks,
/// returning `(node_id, status_message, instant)`.
pub(crate) fn upload_file_chunked_meta(
    server: &str,
    token: &str,
    room_id: &str,
    parent_id: &str,
    path: &Path,
) -> Result<(String, String, bool), String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file.bin")
        .to_owned();
    let (sha_hex, total_size) = sha256_file_streaming(path)?;
    if total_size == 0 {
        return Err(format!("跳过空文件：{name}"));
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
        return Ok((node_id, format!("秒传完成：{name}"), true));
    }
    let upload_id = init["upload_id"]
        .as_str()
        .ok_or_else(|| "服务端未返回上传任务编号".to_owned())?
        .to_owned();
    let chunk_size = (init["chunk_size"].as_u64().unwrap_or(CHUNK_SIZE as u64) as usize)
        .clamp(256 * 1024, CHUNK_SIZE);

    let client = drive_client(180)?;
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("打开上传文件失败：{e}"))?;
    let mut offset: u64 = init["uploaded_bytes"].as_u64().unwrap_or(0);
    let mut buf = vec![0u8; chunk_size];
    let mut final_node_id = String::new();

    while offset < total_size {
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
            attempts += 1;
            let res = client
                .put(&chunk_url)
                .bearer_auth(token)
                .header("X-Hub-Offset", offset.to_string())
                .body(buf[..filled].to_vec())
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
                    break;
                }
                Ok(resp) if attempts < 3 && (resp.status().is_server_error() || resp.status().as_u16() == 409) => {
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
                Err(_) if attempts < 3 => continue,
                Err(e) => return Err(format!("上传分片中断：{e}")),
            }
        }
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
    upload_file_chunked_meta(server, token, room_id, parent_id, path).map(|(_, msg, _)| msg)
}

/// Upload a file directly to a room's cloud drive (8 MiB chunks + SHA-256 instant-upload)
/// and zero-copy share it into the room's chat timeline (ideal for large files in personal private drive).
pub(crate) fn upload_file_chunked_and_share(
    server: &str,
    token: &str,
    room_id: &str,
    parent_id: &str,
    path: &Path,
) -> Result<(String, String, bool), String> {
    let (node_id, msg, instant) =
        upload_file_chunked_meta(server, token, room_id, parent_id, path)?;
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

pub(crate) fn download_drive_file(
    server: &str,
    token: &str,
    node_id: &str,
    dest: &Path,
) -> Result<PathBuf, String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建下载目录：{e}"))?;
    }
    let url = format!(
        "{}/drive/files/{}",
        api_base(server),
        urlencoding::encode(node_id)
    );
    let mut resp = drive_client(600)?
        .get(url)
        .bearer_auth(token)
        .send()
        .map_err(|e| format!("下载云盘文件失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(parse_error(resp));
    }
    let tmp = dest.with_extension("qapart");
    let mut out = std::fs::File::create(&tmp).map_err(|e| format!("创建目标文件失败：{e}"))?;
    std::io::copy(&mut resp, &mut out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("写入下载文件失败：{e}")
    })?;
    out.flush().ok();
    drop(out);
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&tmp, dest).map_err(|e| format!("保存文件失败：{e}"))?;
    Ok(dest.to_path_buf())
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
