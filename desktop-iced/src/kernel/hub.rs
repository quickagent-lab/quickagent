//! Outbound only. Never reuse the Agent kernel's credentials or follow redirects.
use crate::state::{HubDevice, HubDownload, HubDownloadPhase, HubGroupDetails, HubReply};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::Notify;

#[derive(Clone, Default)]
pub(crate) struct HubDownloadPause {
    flag: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl HubDownloadPause {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn trigger(&self) {
        self.flag.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn is_paused(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub async fn wait_paused(&self) {
        if self.is_paused() {
            return;
        }
        let notified = self.notify.notified();
        if self.is_paused() {
            return;
        }
        notified.await;
    }
}

struct HubDownloadEntry {
    info: HubDownload,
    pause: HubDownloadPause,
}

/// Thread-safe tracker for Hub attachment & Room Drive streaming downloads
/// (live progress bar, speed, immediate pause, and HTTP Range resumable download).
#[derive(Clone, Default)]
pub(crate) struct HubDownloadStore {
    entries: Arc<Mutex<HashMap<String, HubDownloadEntry>>>,
}

impl HubDownloadStore {
    pub fn start(
        &self,
        key: &str,
        name: &str,
        total_size: u64,
        initial_downloaded: u64,
        resumed: bool,
    ) -> HubDownloadPause {
        let pause = HubDownloadPause::new();
        if let Ok(mut map) = self.entries.lock() {
            if let Some(prev) = map.get(key) {
                prev.pause.trigger();
            }
            map.insert(
                key.to_owned(),
                HubDownloadEntry {
                    info: HubDownload {
                        key: key.to_owned(),
                        name: name.to_owned(),
                        total_size,
                        downloaded: initial_downloaded,
                        bytes_per_sec: 0,
                        resumed,
                        phase: HubDownloadPhase::Downloading,
                    },
                    pause: pause.clone(),
                },
            );
        }
        pause
    }

    pub fn seed_paused_if_absent(
        &self,
        key: &str,
        name: &str,
        total_size: u64,
        downloaded: u64,
    ) -> bool {
        if downloaded == 0 {
            return false;
        }
        if let Ok(mut map) = self.entries.lock()
            && !map.contains_key(key)
        {
            map.insert(
                key.to_owned(),
                HubDownloadEntry {
                    info: HubDownload {
                        key: key.to_owned(),
                        name: name.to_owned(),
                        total_size,
                        downloaded,
                        bytes_per_sec: 0,
                        resumed: true,
                        phase: HubDownloadPhase::Paused,
                    },
                    pause: HubDownloadPause::new(),
                },
            );
            return true;
        }
        false
    }

    pub fn update(&self, key: &str, f: impl FnOnce(&mut HubDownload)) {
        if let Ok(mut map) = self.entries.lock()
            && let Some(entry) = map.get_mut(key)
        {
            f(&mut entry.info);
        }
    }

    pub fn request_pause(&self, key: &str) {
        if let Ok(mut map) = self.entries.lock()
            && let Some(entry) = map.get_mut(key)
        {
            entry.pause.trigger();
            entry.info.phase = HubDownloadPhase::Paused;
            entry.info.bytes_per_sec = 0;
        }
    }

    pub fn mark_paused(&self, key: &str, downloaded: Option<u64>) {
        if let Ok(mut map) = self.entries.lock()
            && let Some(entry) = map.get_mut(key)
        {
            if let Some(d) = downloaded {
                entry.info.downloaded = d;
            }
            entry.info.phase = HubDownloadPhase::Paused;
            entry.info.bytes_per_sec = 0;
            entry.info.resumed = entry.info.downloaded > 0;
        }
    }

    pub fn mark_failed(&self, key: &str, err: String) {
        if let Ok(mut map) = self.entries.lock()
            && let Some(entry) = map.get_mut(key)
        {
            entry.info.phase = HubDownloadPhase::Failed(err);
            entry.info.bytes_per_sec = 0;
        }
    }

    pub fn remove(&self, key: &str) {
        if let Ok(mut map) = self.entries.lock() {
            if let Some(entry) = map.remove(key) {
                entry.pause.trigger();
            }
        }
    }

    pub fn snapshot(&self) -> HashMap<String, HubDownload> {
        self.entries
            .lock()
            .map(|map| {
                map.iter()
                    .map(|(k, e)| (k.clone(), e.info.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn has_active(&self) -> bool {
        self.entries
            .lock()
            .map(|map| {
                map.values()
                    .any(|e| matches!(e.info.phase, HubDownloadPhase::Downloading))
            })
            .unwrap_or(false)
    }

    pub fn cancel_all(&self) {
        if let Ok(mut map) = self.entries.lock() {
            for entry in map.values() {
                entry.pause.trigger();
            }
            map.clear();
        }
    }
}

pub(crate) fn parse_content_range_total(header_val: &str) -> Option<u64> {
    let (_, total_part) = header_val.rsplit_once('/')?;
    let trimmed = total_part.trim();
    if trimmed == "*" {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

fn is_private_or_local_host(host: &str) -> bool {
    let lower = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") || lower.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                let [a, b, ..] = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    // CGNAT / Tailscale / WireGuard RFC6598 100.64.0.0/10
                    || (a == 100 && (64..=127).contains(&b))
            }
            IpAddr::V6(v6) => {
                let seg0 = v6.segments()[0];
                v6.is_loopback()
                    || (seg0 & 0xfe00) == 0xfc00 // ULA fc00::/7
                    || (seg0 & 0xffc0) == 0xfe80 // link-local fe80::/10
            }
        };
    }
    false
}

pub(crate) fn should_bypass_proxy(server: &str) -> bool {
    reqwest::Url::parse(server)
        .ok()
        .and_then(|u| u.host_str().map(is_private_or_local_host))
        .unwrap_or(false)
}

pub(crate) fn hub_async_client(server: &str, timeout: Duration) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if should_bypass_proxy(server) {
        b = b.no_proxy();
    }
    b.build().map_err(|e| e.to_string())
}

pub(crate) fn hub_download_async_client(server: &str) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60));
    if should_bypass_proxy(server) {
        b = b.no_proxy();
    }
    b.build().map_err(|e| e.to_string())
}

pub(crate) fn hub_blocking_client(
    server: &str,
    timeout: Option<Duration>,
) -> Result<reqwest::blocking::Client, String> {
    let mut b = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15));
    b = match timeout {
        Some(t) => b.timeout(t),
        None => b.timeout(None),
    };
    if should_bypass_proxy(server) {
        b = b.no_proxy();
    }
    b.build().map_err(|e| e.to_string())
}

pub fn server_origin(raw: &str) -> Result<String, String> {
    let invalid = "请输入云端地址，例如 https://hub.example.com 或内网 http://10.8.0.1:41201";
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| invalid)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "/" | "/agent/" | "/agent")
    {
        return Err(invalid.into());
    }
    if url.scheme() == "http" {
        let host = url.host_str().unwrap_or("");
        if !is_private_or_local_host(host) {
            return Err("公网服务器必须使用 https:// 加密连接（仅内网或 VPN 地址允许 http://）".into());
        }
    }
    Ok(url.origin().ascii_serialization())
}

pub fn meeting_code(server: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let invalid = "请输入 12 位群号或本服务器的群聊链接";
    let digits = |s: &str| s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit());
    if digits(raw) {
        return Ok(raw.to_owned());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| invalid)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.origin().ascii_serialization() != server_origin(server)?
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/agent/"
        || url.query().is_some()
        || raw.chars().any(char::is_whitespace)
    {
        return Err(invalid.into());
    }
    url.fragment()
        .and_then(|s| s.strip_prefix("meeting=").or_else(|| s.strip_prefix("group=")))
        .filter(|s| digits(s))
        .map(String::from)
        .ok_or_else(|| invalid.into())
}

#[derive(Deserialize)]
struct Registered {
    id: String,
    name: String,
    token: String,
}

#[derive(Deserialize)]
struct Sent {
    seq: i64,
}

pub async fn request(
    server: String,
    token: Option<String>,
    op: &'static str,
    body: Value,
) -> Result<HubReply, String> {
    let server = server_origin(&server)?;
    let client = hub_async_client(&server, Duration::from_secs(12))?;
    let base = format!("{server}/agent/hub/v2");
    let authenticating = matches!(op, "login" | "register" | "upgrade");
    if authenticating {
        let info = client
            .get(format!("{base}/info"))
            .send()
            .await
            .map_err(|_| "无法连接 Hub，请检查地址和网络")?;
        if !info.status().is_success()
            || info
                .json::<Value>()
                .await
                .map_err(|_| "无法确认 Hub 版本")?["version"]
                != 2
        {
            return Err("请确认服务器以 --hub-only 或 --cloud 启动并支持 Hub v2".into());
        }
    }
    let mut req = client.post(format!("{base}/{op}")).json(&body);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    let mut response = req
        .send()
        .await
        .map_err(|_| "无法连接 Hub，请检查地址和网络")?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED && !authenticating {
        return Ok(HubReply::Expired);
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Hub 连接中断")? {
        if data.len() + chunk.len() > 10 * 1024 * 1024 {
            return Err("Hub 响应过大".into());
        }
        data.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&data).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("Hub HTTP {status} · 请确认服务器以 --cloud 启动")));
    }
    let invalid = |_: serde_json::Error| "Hub 响应格式错误";
    Ok(match op {
        "register" | "login" | "upgrade" => {
            let Registered { id, name, token } = serde_json::from_slice(&data).map_err(invalid)?;
            if id.is_empty() || name.is_empty() || token.is_empty() {
                return Err("Hub 登录回执无效".into());
            }
            HubReply::Session(HubDevice {
                server,
                id,
                name,
                token,
            })
        }
        "meetings" => HubReply::Created(serde_json::from_slice(&data).map_err(invalid)?),
        "meetings/preview" => HubReply::Preview(serde_json::from_slice(&data).map_err(invalid)?),
        "meetings/accept" => {
            let value: Value = serde_json::from_slice(&data).map_err(invalid)?;
            let room = value["room_id"].as_str().ok_or("群聊回执无效")?;
            if room.is_empty() || value["room_id"] != body["room_id"] {
                return Err("群聊回执不匹配".into());
            }
            HubReply::Joined(room.to_owned())
        }
        "groups/agent" | "groups/project" | "logout" | "meetings/close" | "meetings/invite"
        | "meetings/decline" | "friends/decline" | "friends/remove" | "contacts/block"
        | "contacts/unblock" | "messages/forward" | "messages/pin" | "messages/react"
        | "favorites/add" | "favorites/remove" | "rooms/prefs" => {
            if serde_json::from_slice::<Value>(&data).map_err(invalid)?["ok"] != true {
                return Err("Hub 操作未确认".into());
            }
            HubReply::Done
        }
        "contacts/directory" => {
            HubReply::Directory(serde_json::from_slice(&data).map_err(invalid)?)
        }
        "friends/request" => {
            let value: Value = serde_json::from_slice(&data).map_err(invalid)?;
            let status = value["status"]
                .as_str()
                .ok_or("好友申请回执无效")?
                .to_owned();
            let room_id = value["room_id"].as_str().map(String::from);
            HubReply::FriendRequested { status, room_id }
        }
        "friends/accept" => {
            let value: Value = serde_json::from_slice(&data).map_err(invalid)?;
            let room = value["room_id"].as_str().ok_or("同意好友回执无效")?;
            if room.is_empty() {
                return Err("同意好友回执无效".into());
            }
            HubReply::FriendAccepted(room.to_owned())
        }
        "profile/avatar" => {
            let value: Value = serde_json::from_slice(&data).map_err(invalid)?;
            if value["ok"] != true {
                return Err("头像更新未确认".into());
            }
            HubReply::AvatarUpdated(value["avatar"].as_str().unwrap_or_default().to_owned())
        }
        "messages/recall" => {
            let value: Value = serde_json::from_slice(&data).map_err(invalid)?;
            if value["ok"] != true {
                return Err("撤回操作未确认".into());
            }
            let seq = value["seq"].as_i64().unwrap_or(0);
            let recalled_at = value["recalled_at"].as_i64().unwrap_or(0);
            HubReply::Recalled { seq, recalled_at }
        }
        "messages" => {
            let Sent { seq } = serde_json::from_slice(&data).map_err(invalid)?;
            if seq <= 0 {
                return Err("Hub 消息回执无效".into());
            }
            HubReply::Sent
        }
        "sync" => HubReply::Synced(serde_json::from_slice(&data).map_err(invalid)?),
        _ => return Err("未知通讯操作".into()),
    })
}

pub async fn fetch_group_members(
    server: String,
    token: String,
    room_id: String,
) -> Result<HubGroupDetails, String> {
    let server = server_origin(&server)?;
    let client = hub_async_client(&server, Duration::from_secs(12))?;
    let url = format!("{server}/agent/hub/v2/groups/{room_id}/members");
    let resp = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| "无法获取群成员列表，请检查网络".to_owned())?;
    let status = resp.status();
    let data = resp
        .bytes()
        .await
        .map_err(|_| "读取群成员响应失败".to_owned())?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&data).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("获取群成员失败（HTTP {status}）")));
    }
    serde_json::from_slice::<HubGroupDetails>(&data)
        .map_err(|_| "群成员响应格式无效".to_owned())
}

pub async fn post_group_op(
    server: String,
    token: String,
    op: &'static str,
    body: Value,
) -> Result<Option<String>, String> {
    let server = server_origin(&server)?;
    let client = hub_async_client(&server, Duration::from_secs(12))?;
    let url = format!("{server}/agent/hub/v2/{op}");
    let resp = client
        .post(url)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|_| "无法连接 Hub，请检查网络".to_owned())?;
    let status = resp.status();
    let data = resp
        .bytes()
        .await
        .map_err(|_| "Hub 连接中断".to_owned())?;
    let parsed = serde_json::from_slice::<Value>(&data).unwrap_or(json!({}));
    if !status.is_success() {
        return Err(parsed["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("群聊操作失败（HTTP {status}）")));
    }
    Ok(parsed["room_id"].as_str().map(String::from))
}

pub async fn upload_attachment(
    server: String,
    token: String,
    room_id: String,
    path: std::path::PathBuf,
) -> Result<crate::state::HubAttachmentMeta, String> {
    let server = server_origin(&server)?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| format!("无法读取本地文件：{e}"))?;
    if bytes.is_empty() {
        return Err("不能发送空文件".into());
    }
    if bytes.len() > 512 * 1024 * 1024 {
        return Err("文件超过离线附件上限，请使用在线闪传".into());
    }
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("file.bin")
        .to_owned();
    let client = hub_async_client(&server, Duration::from_secs(60))?;
    let resp = client
        .post(format!("{server}/agent/hub/v2/attachments/upload"))
        .bearer_auth(token)
        .header("X-Hub-Room", room_id)
        .header("X-Hub-Filename", urlencoding::encode(&filename).as_ref())
        .header("Content-Type", "application/octet-stream")
        .body(bytes)
        .send()
        .await
        .map_err(|_| "附件上传失败，请检查网络连接")?;
    let status = resp.status();
    let body = resp.bytes().await.map_err(|_| "上传连接中断")?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&body).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("附件上传失败 (HTTP {status})")));
    }
    serde_json::from_slice(&body).map_err(|_| "附件回执格式无效".into())
}

pub(crate) async fn download_attachment_tracked(
    server: String,
    token: String,
    id: String,
    name: String,
    cache_dir: std::path::PathBuf,
    expected_size: u64,
    tracker: Option<(HubDownloadStore, HubDownloadPause)>,
) -> Result<Option<std::path::PathBuf>, String> {
    let server = server_origin(&server)?;
    let safe_name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    let dest_name = if safe_name.trim().is_empty() {
        id.clone()
    } else {
        format!("{id}_{safe_name}")
    };
    let dest = cache_dir.join(&dest_name);
    if tokio::fs::metadata(&dest).await.is_ok() {
        if let Some((store, _)) = &tracker {
            store.remove(&id);
        }
        return Ok(Some(dest));
    }
    tokio::fs::create_dir_all(&cache_dir)
        .await
        .map_err(|e| format!("无法创建缓存目录：{e}"))?;

    let tmp = cache_dir.join(format!("{dest_name}.part"));
    let url = format!(
        "{server}/agent/hub/v2/attachments/{}",
        urlencoding::encode(&id)
    );
    let client = hub_download_async_client(&server)?;
    use tokio::io::{AsyncSeekExt, AsyncWriteExt};

    for attempt in 0..2 {
        if let Some((_, pause)) = &tracker
            && pause.is_paused()
        {
            return Ok(None);
        }
        let existing_len = tokio::fs::metadata(&tmp)
            .await
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .unwrap_or(0);
        let mut req = client.get(&url).bearer_auth(&token);
        if existing_len > 0 {
            req = req.header("Range", format!("bytes={existing_len}-"));
        }
        let mut resp = if let Some((_, pause)) = &tracker {
            tokio::select! {
                _ = pause.wait_paused() => {
                    return Ok(None);
                }
                res = req.send() => res.map_err(|_| "附件下载失败，请检查网络连接")?,
            }
        } else {
            req.send()
                .await
                .map_err(|_| "附件下载失败，请检查网络连接")?
        };
        let status = resp.status();
        if status.as_u16() == 416 && existing_len > 0 && attempt == 0 {
            let _ = tokio::fs::remove_file(&tmp).await;
            continue;
        }
        if !status.is_success() {
            return Err(format!("附件下载失败 (HTTP {status})"));
        }
        let resuming = status.as_u16() == 206 && existing_len > 0;
        let content_range_total = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_total);
        let total_size = if resuming {
            content_range_total
                .or_else(|| resp.content_length().map(|cl| existing_len.saturating_add(cl)))
                .unwrap_or(expected_size)
        } else {
            resp.content_length().unwrap_or(expected_size)
        };
        let mut downloaded = if resuming { existing_len } else { 0 };
        if let Some((store, _)) = &tracker {
            store.update(&id, |d| {
                d.total_size = total_size.max(d.total_size);
                d.downloaded = downloaded;
                d.resumed = resuming;
                d.phase = HubDownloadPhase::Downloading;
            });
        }

        let mut out = if resuming {
            let mut f = tokio::fs::OpenOptions::new()
                .write(true)
                .open(&tmp)
                .await
                .map_err(|e| format!("打开续传缓存失败：{e}"))?;
            f.set_len(existing_len)
                .await
                .map_err(|e| format!("定位续传缓存失败：{e}"))?;
            f.seek(std::io::SeekFrom::Start(existing_len))
                .await
                .map_err(|e| format!("定位续传缓存失败：{e}"))?;
            f
        } else {
            tokio::fs::File::create(&tmp)
                .await
                .map_err(|e| format!("创建本地缓存文件失败：{e}"))?
        };

        let mut last_report_at = Instant::now();
        let mut last_report_bytes = downloaded;

        // Preserve `.part` on pause or mid-stream disconnect so the next click resumes from `downloaded`.
        loop {
            if let Some((store, pause)) = &tracker
                && pause.is_paused()
            {
                let _ = out.flush().await;
                store.mark_paused(&id, Some(downloaded));
                return Ok(None);
            }
            let next_chunk = if let Some((store, pause)) = &tracker {
                tokio::select! {
                    biased;
                    _ = pause.wait_paused() => {
                        let _ = out.flush().await;
                        store.mark_paused(&id, Some(downloaded));
                        return Ok(None);
                    }
                    c = resp.chunk() => c,
                }
            } else {
                resp.chunk().await
            };
            let chunk = match next_chunk {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(_) => {
                    let _ = out.flush().await;
                    if let Some((store, pause)) = &tracker {
                        if pause.is_paused() {
                            store.mark_paused(&id, Some(downloaded));
                            return Ok(None);
                        }
                        store.update(&id, |d| {
                            d.downloaded = downloaded;
                            d.bytes_per_sec = 0;
                        });
                    }
                    return Err("下载连接中断（已保留断点，点击继续可续传）".into());
                }
            };
            if let Err(e) = out.write_all(&chunk).await {
                let _ = out.flush().await;
                return Err(format!("写入本地缓存失败：{e}"));
            }
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if let Some((store, _)) = &tracker {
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
                    store.update(&id, |d| {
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
        let _ = out.flush().await;
        drop(out);
        if tokio::fs::metadata(&dest).await.is_ok() {
            let _ = tokio::fs::remove_file(&dest).await;
        }
        if let Err(e) = tokio::fs::rename(&tmp, &dest).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(format!("保存附件失败：{e}"));
        }
        if let Some((store, _)) = &tracker {
            store.remove(&id);
        }
        return Ok(Some(dest));
    }
    Err("附件下载失败：断点校验重试次数已用尽".into())
}

pub async fn download_attachment(
    server: String,
    token: String,
    id: String,
    name: String,
    cache_dir: std::path::PathBuf,
) -> Result<std::path::PathBuf, String> {
    download_attachment_tracked(server, token, id, name, cache_dir, 0, None)
        .await?
        .ok_or_else(|| "下载已暂停".to_owned())
}

/// Center-crop, resize to 192×192, apply an anti-aliased circular alpha mask, and encode PNG.
fn prepare_circular_avatar_png(raw_bytes: &[u8]) -> Result<Vec<u8>, String> {
    use image::imageops::FilterType;
    let img = image::load_from_memory(raw_bytes)
        .map_err(|_| "无法识别该图片，请选择 PNG / JPEG / WebP / GIF 图片".to_owned())?;
    let (w, h) = (img.width(), img.height());
    let side = w.min(h).max(1);
    let x0 = (w - side) / 2;
    let y0 = (h - side) / 2;
    let cropped = img.crop_imm(x0, y0, side, side);
    let mut rgba = cropped.resize_exact(192, 192, FilterType::Lanczos3).to_rgba8();
    let cx = 95.5_f32;
    let cy = 95.5_f32;
    let r_outer = 95.0_f32;
    let r_inner = 93.2_f32;
    for (x, y, px) in rgba.enumerate_pixels_mut() {
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist >= r_outer {
            px[3] = 0;
        } else if dist > r_inner {
            let t = ((r_outer - dist) / (r_outer - r_inner)).clamp(0.0, 1.0);
            px[3] = ((px[3] as f32) * t).round() as u8;
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("头像编码失败：{e}"))?;
    Ok(out.into_inner())
}

pub async fn upload_custom_avatar(
    server: String,
    token: String,
    path: std::path::PathBuf,
) -> Result<String, String> {
    let server = server_origin(&server)?;
    let raw = tokio::fs::read(&path)
        .await
        .map_err(|e| format!("无法读取本地图片：{e}"))?;
    if raw.is_empty() {
        return Err("图片文件为空".into());
    }
    if raw.len() > 16 * 1024 * 1024 {
        return Err("原图超过 16 MiB，请换一张更小的图片".into());
    }
    let png_bytes = tokio::task::spawn_blocking(move || prepare_circular_avatar_png(&raw))
        .await
        .map_err(|e| format!("头像处理失败：{e}"))??;
    if png_bytes.len() > 2 * 1024 * 1024 {
        return Err("处理后头像仍超过 2 MiB".into());
    }
    let client = hub_async_client(&server, Duration::from_secs(30))?;
    let resp = client
        .post(format!("{server}/agent/hub/v2/profile/avatar/upload"))
        .bearer_auth(token)
        .header("Content-Type", "image/png")
        .body(png_bytes)
        .send()
        .await
        .map_err(|_| "头像上传失败，请检查网络连接")?;
    let status = resp.status();
    let body = resp.bytes().await.map_err(|_| "上传连接中断")?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&body).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("头像上传失败 (HTTP {status})")));
    }
    let parsed: Value = serde_json::from_slice(&body).map_err(|_| "头像回执格式无效")?;
    parsed["avatar"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| "头像回执无效".into())
}

pub async fn download_custom_avatar(
    server: String,
    token: String,
    account_id: String,
    version: String,
    cache_dir: std::path::PathBuf,
) -> Result<std::path::PathBuf, String> {
    let server = server_origin(&server)?;
    let safe_ver: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect();
    let safe_id: String = account_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(64)
        .collect();
    let avatars_dir = cache_dir.join("avatars");
    let dest = avatars_dir.join(format!("{safe_id}_{safe_ver}.png"));
    if tokio::fs::metadata(&dest).await.is_ok() {
        return Ok(dest);
    }
    tokio::fs::create_dir_all(&avatars_dir)
        .await
        .map_err(|e| format!("无法创建头像缓存目录：{e}"))?;
    let client = hub_async_client(&server, Duration::from_secs(20))?;
    let resp = client
        .get(format!(
            "{server}/agent/hub/v2/avatars/{}",
            urlencoding::encode(&account_id)
        ))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| "头像下载失败")?;
    if !resp.status().is_success() {
        return Err(format!("头像下载失败 (HTTP {})", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|_| "头像下载中断")?;
    let circular = tokio::task::spawn_blocking(move || prepare_circular_avatar_png(&bytes))
        .await
        .map_err(|e| format!("头像处理失败：{e}"))??;
    let tmp = dest.with_extension("part");
    tokio::fs::write(&tmp, &circular)
        .await
        .map_err(|e| format!("保存头像缓存失败：{e}"))?;
    if let Err(e) = tokio::fs::rename(&tmp, &dest).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(format!("保存头像缓存失败：{e}"));
    }
    Ok(dest)
}

pub async fn fetch_forward_bundle(
    server: String,
    token: String,
    bundle_id: String,
) -> Result<crate::state::HubForwardBundle, String> {
    let server = server_origin(&server)?;
    let client = hub_async_client(&server, Duration::from_secs(20))?;
    let resp = client
        .get(format!(
            "{server}/agent/hub/v2/forward-bundles/{}",
            urlencoding::encode(&bundle_id)
        ))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| "拉取合并聊天记录失败，请检查网络连接")?;
    let status = resp.status();
    let body = resp.bytes().await.map_err(|_| "连接中断")?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&body).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("拉取聊天记录失败 (HTTP {status})")));
    }
    serde_json::from_slice(&body).map_err(|_| "合并聊天记录格式无效".into())
}

pub async fn fetch_favorites(
    server: String,
    token: String,
) -> Result<Vec<crate::state::HubFavoriteItem>, String> {
    let server = server_origin(&server)?;
    let client = hub_async_client(&server, Duration::from_secs(20))?;
    let resp = client
        .get(format!("{server}/agent/hub/v2/favorites"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| "获取收藏列表失败，请检查网络连接")?;
    let status = resp.status();
    let body = resp.bytes().await.map_err(|_| "连接中断")?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&body).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("获取收藏列表失败 (HTTP {status})")));
    }
    let val: Value = serde_json::from_slice(&body).map_err(|_| "收藏列表格式无效")?;
    serde_json::from_value(val["items"].clone()).map_err(|_| "收藏列表数据无效".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hub_restricts_server_and_credentials() {
        assert_eq!(
            server_origin("http://10.8.0.1:41201/agent/").unwrap(),
            "http://10.8.0.1:41201"
        );
        assert_eq!(
            server_origin("http://100.64.1.2:41201").unwrap(),
            "http://100.64.1.2:41201"
        );
        assert_eq!(
            server_origin("https://hub.example.com/").unwrap(),
            "https://hub.example.com"
        );
        for url in [
            "file:///a",
            "https://name:pass@host",
            "https://host/command",
            "http://host/?token=x",
            "http://hub.example.com:41201",
            "http://8.8.8.8:41201",
        ] {
            assert!(server_origin(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn hub_meeting_links_are_origin_bound() {
        let server = "https://Example.com:443/agent/";
        let code = "000123456789";
        for raw in [code, " https://example.com/agent/#meeting=000123456789 "] {
            assert_eq!(meeting_code(server, raw).unwrap(), code);
        }
        for raw in [
            "12345678901",
            "0001234567890",
            "00012345678x",
            "https://example.com.evil/agent/#meeting=000123456789",
            "https://user@example.com/agent/#meeting=000123456789",
            "https://example.com:444/agent/#meeting=000123456789",
            "http://example.com/agent/#meeting=000123456789",
            "https://example.com/agent/?foo#meeting=000123456789",
            "https://example.com/#meeting=000123456789",
            "https://example.com/agent/#meeting=000123456789&x",
        ] {
            assert!(meeting_code(server, raw).is_err());
        }
    }

    #[test]
    fn parse_content_range_total_handles_valid_and_wildcard() {
        assert_eq!(parse_content_range_total("bytes 0-99/1000"), Some(1000));
        assert_eq!(
            parse_content_range_total("bytes 1048576-87765810/87765811"),
            Some(87765811)
        );
        assert_eq!(parse_content_range_total("bytes 0-99/*"), None);
        assert_eq!(parse_content_range_total("invalid"), None);
    }

    #[test]
    fn hub_download_store_tracks_progress_pause_and_resume() {
        let store = HubDownloadStore::default();
        assert!(!store.has_active());

        let pause1 = store.start("att_pdf", "story.pdf", 83_700_000, 0, false);
        assert!(store.has_active());
        assert!(!pause1.is_paused());

        store.update("att_pdf", |d| {
            d.downloaded = 20_000_000;
            d.bytes_per_sec = 5_000_000;
        });
        let snap = store.snapshot();
        assert_eq!(snap["att_pdf"].downloaded, 20_000_000);
        assert_eq!(snap["att_pdf"].bytes_per_sec, 5_000_000);
        assert_eq!(snap["att_pdf"].phase, HubDownloadPhase::Downloading);

        store.request_pause("att_pdf");
        assert!(pause1.is_paused());
        assert!(!store.has_active());
        let snap = store.snapshot();
        assert_eq!(snap["att_pdf"].phase, HubDownloadPhase::Paused);
        assert_eq!(snap["att_pdf"].bytes_per_sec, 0);
        assert_eq!(snap["att_pdf"].downloaded, 20_000_000);

        // Resume with a new pause token while keeping existing bytes
        let pause2 = store.start("att_pdf", "story.pdf", 83_700_000, 20_000_000, true);
        assert!(!pause2.is_paused());
        assert!(store.has_active());
        let snap = store.snapshot();
        assert!(snap["att_pdf"].resumed);
        assert_eq!(snap["att_pdf"].downloaded, 20_000_000);

        // Seeding must not overwrite an existing tracked entry
        assert!(!store.seed_paused_if_absent("att_pdf", "story.pdf", 83_700_000, 100));
        assert!(store.seed_paused_if_absent("att_other", "other.pdf", 1000, 400));
        let snap = store.snapshot();
        assert_eq!(snap["att_other"].phase, HubDownloadPhase::Paused);
        assert_eq!(snap["att_other"].downloaded, 400);

        store.remove("att_pdf");
        assert!(pause2.is_paused());
        assert!(!store.has_active());
    }

    #[test]
    fn download_attachment_tracked_pauses_and_resumes_over_http_range() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let payload: Vec<u8> = (0u8..=255u8).cycle().take(512 * 1024).collect();
        let payload_srv = payload.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let (sent_first_tx, sent_first_rx) = std::sync::mpsc::channel::<()>();
        let (release_first_tx, release_first_rx) = std::sync::mpsc::channel::<()>();

        let srv = std::thread::spawn(move || {
            // Connection 1: send first 128 KiB, then stall so client pauses cleanly mid-stream.
            {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload_srv.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&payload_srv[..128 * 1024]);
                let _ = stream.flush();
                let _ = sent_first_tx.send(());
                let _ = release_first_rx.recv_timeout(Duration::from_secs(5));
            }
            // Connection 2: verify Range header & send remaining bytes as 206 Partial Content.
            {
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
                        && let Some(s) = rest.trim().strip_suffix('-')
                    {
                        range_start = s.parse::<usize>().ok();
                    }
                }
                let start = range_start.expect("resumed attachment download must send Range header");
                assert!(start > 0 && start < payload_srv.len());
                let slice = &payload_srv[start..];
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                    slice.len(),
                    start,
                    payload_srv.len() - 1,
                    payload_srv.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(slice).unwrap();
                stream.flush().unwrap();
            }
        });

        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = HubDownloadStore::default();
        let server = format!("http://{addr}");

        // Attempt 1: start download, wait until first 128 KiB received, then pause.
        let pause1 = store.start("att_range", "book.pdf", payload.len() as u64, 0, false);
        let store_bg = store.clone();
        let store_watch = store.clone();
        let server_bg = server.clone();
        let dir_bg = dir.path().to_path_buf();
        let total = payload.len() as u64;
        let res1 = rt.block_on(async move {
            let handle = tokio::spawn(async move {
                download_attachment_tracked(
                    server_bg,
                    "tok".into(),
                    "att_range".into(),
                    "book.pdf".into(),
                    dir_bg,
                    total,
                    Some((store_bg, pause1)),
                )
                .await
            });
            sent_first_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            // Poll briefly until client has written the first chunk to disk/store.
            for _ in 0..50 {
                if store_watch
                    .snapshot()
                    .get("att_range")
                    .is_some_and(|d| d.downloaded >= 64 * 1024)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            store_watch.request_pause("att_range");
            let paused_res = handle.await.unwrap();
            let _ = release_first_tx.send(());
            paused_res
        });
        assert_eq!(res1.unwrap(), None, "paused download must return Ok(None)");
        let part_file = dir.path().join("att_range_book.pdf.part");
        let part_len = std::fs::metadata(&part_file).unwrap().len();
        assert!(part_len > 0 && part_len < payload.len() as u64);

        // Attempt 2: resume from preserved `.part` via HTTP Range 206.
        let pause2 = store.start("att_range", "book.pdf", total, part_len, true);
        let res2 = rt.block_on(download_attachment_tracked(
            server,
            "tok".into(),
            "att_range".into(),
            "book.pdf".into(),
            dir.path().to_path_buf(),
            total,
            Some((store.clone(), pause2)),
        ));
        let final_path = res2.unwrap().expect("resumed download must finish");
        assert_eq!(std::fs::read(&final_path).unwrap(), payload);
        assert!(!part_file.exists());
        assert!(!store.snapshot().contains_key("att_range"));

        srv.join().unwrap();
    }
}
