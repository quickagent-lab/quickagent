//! Outbound only. Never reuse the Agent kernel's credentials or follow redirects.
use crate::state::{HubDevice, HubReply};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::IpAddr;
use std::time::Duration;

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
    let invalid = "请输入 12 位会议号或本服务器的会议链接";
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
        .and_then(|s| s.strip_prefix("meeting="))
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
            let room = value["room_id"].as_str().ok_or("会议回执无效")?;
            if room.is_empty() || value["room_id"] != body["room_id"] {
                return Err("会议回执不匹配".into());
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

pub async fn download_attachment(
    server: String,
    token: String,
    id: String,
    name: String,
    cache_dir: std::path::PathBuf,
) -> Result<std::path::PathBuf, String> {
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
        return Ok(dest);
    }
    tokio::fs::create_dir_all(&cache_dir)
        .await
        .map_err(|e| format!("无法创建缓存目录：{e}"))?;

    let tmp = cache_dir.join(format!("{dest_name}.part"));
    let url = format!(
        "{server}/agent/hub/v2/attachments/{}",
        urlencoding::encode(&id)
    );
    let client = hub_async_client(&server, Duration::from_secs(600))?;
    use tokio::io::{AsyncSeekExt, AsyncWriteExt};

    for attempt in 0..2 {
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
        let mut resp = req
            .send()
            .await
            .map_err(|_| "附件下载失败，请检查网络连接")?;
        let status = resp.status();
        if status.as_u16() == 416 && existing_len > 0 && attempt == 0 {
            let _ = tokio::fs::remove_file(&tmp).await;
            continue;
        }
        if !status.is_success() {
            return Err(format!("附件下载失败 (HTTP {status})"));
        }
        let resuming = status.as_u16() == 206 && existing_len > 0;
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
        // Preserve `.part` on mid-stream disconnect so the next click resumes from `existing_len`.
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|_| "下载连接中断（已保留断点，再次点击可继续下载）")?
        {
            if let Err(e) = out.write_all(&chunk).await {
                let _ = out.flush().await;
                return Err(format!("写入本地缓存失败：{e}"));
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
        return Ok(dest);
    }
    Err("附件下载失败：断点校验重试次数已用尽".into())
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
}
