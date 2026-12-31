//! Optional Google Drive API v3 streaming blob backend for QuickAgent Hub.
//!
//! Configured purely via environment variables (never stored in source code):
//! - `HUB_BLOB_BACKEND=gdrive`
//! - `HUB_GDRIVE_CLIENT_ID`
//! - `HUB_GDRIVE_CLIENT_SECRET`
//! - `HUB_GDRIVE_REFRESH_TOKEN`
//! - `HUB_GDRIVE_FOLDER_ID` (optional; auto-creates `QuickAgent-Hub-Blobs` under `drive.file` scope)
//! - `HUB_GDRIVE_CACHE_MB` (optional; local hot LRU cache for small files <= 2 MiB, default 512)
//!
//! Memory safety for 1 GiB RAM servers:
//! - Uploads use Drive v3 Resumable Upload streaming directly from a temp file (no full-file RAM buffer).
//! - Downloads stream via `reqwest::Response::bytes_stream()` with HTTP `Range` passthrough.

use super::{Error, Result, error, internal};
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use futures::TryStreamExt;
use serde::Deserialize;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tokio_util::io::ReaderStream;

pub(super) const GDRIVE_REF_PREFIX: &str = "gdrive:";
pub(super) const HOT_CACHE_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB
const DEFAULT_HOT_CACHE_MB: u64 = 512;
const DEFAULT_GDRIVE_MAX_ATTACHMENT_BYTES: usize = 100 * 1024 * 1024; // 100 MiB

#[derive(Default)]
struct CachedToken {
    access_token: String,
    expires_at: Option<Instant>,
}

#[derive(Clone)]
pub(super) struct GoogleDriveBackend {
    client: reqwest::Client,
    client_id: String,
    client_secret: String,
    refresh_token: String,
    folder_id: Arc<Mutex<Option<String>>>,
    token: Arc<Mutex<CachedToken>>,
    cache_dir: PathBuf,
    cache_max_bytes: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
}

#[derive(Deserialize)]
struct DriveFileId {
    id: String,
}

#[derive(Deserialize)]
struct DriveFileList {
    #[serde(default)]
    files: Vec<DriveFileId>,
}

impl GoogleDriveBackend {
    /// Load Google Drive backend if `HUB_BLOB_BACKEND=gdrive` and OAuth credentials are present.
    pub(super) fn from_env(blob_root: &Path) -> Option<Self> {
        let mode = std::env::var("HUB_BLOB_BACKEND").ok()?;
        if !mode.trim().eq_ignore_ascii_case("gdrive") {
            return None;
        }
        let client_id = std::env::var("HUB_GDRIVE_CLIENT_ID")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())?;
        let client_secret = std::env::var("HUB_GDRIVE_CLIENT_SECRET")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())?;
        let refresh_token = std::env::var("HUB_GDRIVE_REFRESH_TOKEN")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())?;
        let folder_id = std::env::var("HUB_GDRIVE_FOLDER_ID")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let cache_mb = std::env::var("HUB_GDRIVE_CACHE_MB")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_HOT_CACHE_MB);

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .ok()?;

        Some(Self {
            client,
            client_id,
            client_secret,
            refresh_token,
            folder_id: Arc::new(Mutex::new(folder_id)),
            token: Arc::new(Mutex::new(CachedToken::default())),
            cache_dir: blob_root.join("gdrive-cache"),
            cache_max_bytes: cache_mb.saturating_mul(1024 * 1024),
        })
    }

    pub(super) fn default_max_attachment_bytes() -> usize {
        DEFAULT_GDRIVE_MAX_ATTACHMENT_BYTES
    }

    pub(super) fn cache_path(&self, sha256_hex: &str) -> PathBuf {
        self.cache_dir.join(sha256_hex)
    }

    async fn access_token(&self) -> Result<String> {
        let mut guard = self.token.lock().await;
        if let Some(exp) = guard.expires_at
            && Instant::now() + Duration::from_secs(120) < exp
            && !guard.access_token.is_empty()
        {
            return Ok(guard.access_token.clone());
        }

        let resp = self
            .client
            .post("https://oauth2.googleapis.com/token")
            .form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("refresh_token", self.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| {
                tracing::error!("hub gdrive token refresh failed: {e}");
                error(StatusCode::BAD_GATEWAY, "云端存储鉴权暂时不可用")
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            tracing::error!("hub gdrive token HTTP {status}: {text}");
            return Err(error(StatusCode::BAD_GATEWAY, "云端存储令牌刷新失败"));
        }
        let parsed: TokenResponse = resp.json().await.map_err(internal)?;
        if parsed.access_token.is_empty() {
            return Err(error(StatusCode::BAD_GATEWAY, "云端存储返回空令牌"));
        }
        let ttl = parsed.expires_in.clamp(300, 7200);
        guard.access_token = parsed.access_token.clone();
        guard.expires_at = Some(Instant::now() + Duration::from_secs(ttl));
        Ok(parsed.access_token)
    }

    async fn ensure_folder_id(&self, token: &str) -> Result<String> {
        let mut guard = self.folder_id.lock().await;
        if let Some(id) = guard.as_ref() {
            return Ok(id.clone());
        }

        // Look for existing QuickAgent-Hub-Blobs folder created under drive.file scope.
        let list_resp = self
            .client
            .get("https://www.googleapis.com/drive/v3/files")
            .bearer_auth(token)
            .query(&[
                (
                    "q",
                    "name='QuickAgent-Hub-Blobs' and mimeType='application/vnd.google-apps.folder' and trashed=false",
                ),
                ("fields", "files(id)"),
                ("pageSize", "1"),
            ])
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(internal)?;
        if list_resp.status().is_success()
            && let Ok(list) = list_resp.json::<DriveFileList>().await
            && let Some(first) = list.files.into_iter().next()
        {
            *guard = Some(first.id.clone());
            return Ok(first.id);
        }

        let create_resp = self
            .client
            .post("https://www.googleapis.com/drive/v3/files?fields=id")
            .bearer_auth(token)
            .json(&json!({
                "name": "QuickAgent-Hub-Blobs",
                "mimeType": "application/vnd.google-apps.folder",
            }))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(internal)?;
        if !create_resp.status().is_success() {
            let status = create_resp.status();
            let text = create_resp.text().await.unwrap_or_default();
            tracing::error!("hub gdrive folder create HTTP {status}: {text}");
            return Err(error(StatusCode::BAD_GATEWAY, "云端存储目录创建失败"));
        }
        let created: DriveFileId = create_resp.json().await.map_err(internal)?;
        *guard = Some(created.id.clone());
        Ok(created.id)
    }

    /// Stream-upload a local temp file into Google Drive via Resumable Upload (zero full-file RAM buffer).
    /// Returns `gdrive:<file_id>`.
    pub(super) async fn upload_file_streaming(
        &self,
        local_tmp: &Path,
        sha256_hex: &str,
        total_len: u64,
    ) -> Result<String> {
        let token = self.access_token().await?;
        let folder_id = self.ensure_folder_id(&token).await?;

        // Step 1: Initiate resumable upload session.
        let init_resp = self
            .client
            .post("https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&fields=id")
            .bearer_auth(&token)
            .header("X-Upload-Content-Type", "application/octet-stream")
            .header("X-Upload-Content-Length", total_len.to_string())
            .json(&json!({
                "name": sha256_hex,
                "parents": [folder_id],
            }))
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| {
                tracing::error!("hub gdrive resumable init failed: {e}");
                error(StatusCode::BAD_GATEWAY, "云端上传初始化失败")
            })?;
        if !init_resp.status().is_success() {
            let status = init_resp.status();
            let text = init_resp.text().await.unwrap_or_default();
            tracing::error!("hub gdrive init HTTP {status}: {text}");
            return Err(error(StatusCode::BAD_GATEWAY, "云端上传初始化被拒绝"));
        }
        let upload_uri = init_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| error(StatusCode::BAD_GATEWAY, "云端上传缺少会话地址"))?;

        // Step 2: Stream file bytes directly from disk to the upload URI.
        let file = tokio::fs::File::open(local_tmp).await.map_err(internal)?;
        let stream = ReaderStream::with_capacity(file, 64 * 1024);
        let put_resp = self
            .client
            .put(&upload_uri)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, total_len.to_string())
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await
            .map_err(|e| {
                tracing::error!("hub gdrive stream upload failed: {e}");
                error(StatusCode::BAD_GATEWAY, "云端文件上传中断")
            })?;
        if !put_resp.status().is_success() {
            let status = put_resp.status();
            let text = put_resp.text().await.unwrap_or_default();
            tracing::error!("hub gdrive upload HTTP {status}: {text}");
            return Err(error(StatusCode::BAD_GATEWAY, "云端文件写入失败"));
        }
        let uploaded: DriveFileId = put_resp.json().await.map_err(internal)?;
        Ok(format!("{GDRIVE_REF_PREFIX}{}", uploaded.id))
    }

    /// Initiate a zero-disk Google Drive Resumable Upload session for multi-chunk uploads (e.g. 8 MiB chunks).
    pub(super) async fn initiate_resumable_upload(
        &self,
        name: &str,
        total_len: u64,
    ) -> Result<String> {
        let token = self.access_token().await?;
        let folder_id = self.ensure_folder_id(&token).await?;
        let init_resp = self
            .client
            .post("https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&fields=id")
            .bearer_auth(&token)
            .header("X-Upload-Content-Type", "application/octet-stream")
            .header("X-Upload-Content-Length", total_len.to_string())
            .json(&json!({
                "name": name,
                "parents": [folder_id],
            }))
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| {
                tracing::error!("hub gdrive chunked init failed: {e}");
                error(StatusCode::BAD_GATEWAY, "云盘分片上传初始化失败")
            })?;
        if !init_resp.status().is_success() {
            let status = init_resp.status();
            let text = init_resp.text().await.unwrap_or_default();
            tracing::error!("hub gdrive chunked init HTTP {status}: {text}");
            return Err(error(StatusCode::BAD_GATEWAY, "云盘分片上传初始化被拒绝"));
        }
        init_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| error(StatusCode::BAD_GATEWAY, "云盘上传缺少会话地址"))
    }

    /// Relay a single sequential chunk directly to Google Drive without touching VPS disk.
    /// Returns `Ok(None)` when Drive responds `308 Resume Incomplete`, or `Ok(Some("gdrive:<id>"))`
    /// once the final chunk completes (`200`/`201`).
    pub(super) async fn upload_resumable_chunk(
        &self,
        upload_uri: &str,
        chunk: Vec<u8>,
        start: u64,
        total_len: u64,
    ) -> Result<Option<String>> {
        let len = chunk.len() as u64;
        if len == 0 {
            return Err(error(StatusCode::BAD_REQUEST, "上传分片为空"));
        }
        let end = start.saturating_add(len).saturating_sub(1);
        let content_range = format!("bytes {start}-{end}/{total_len}");
        let resp = self
            .client
            .put(upload_uri)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, len.to_string())
            .header(header::CONTENT_RANGE, content_range)
            .body(chunk)
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .map_err(|e| {
                tracing::error!("hub gdrive chunk PUT failed: {e}");
                error(StatusCode::BAD_GATEWAY, "云盘分片转发中断")
            })?;
        let status = resp.status();
        if status.as_u16() == 308 {
            return Ok(None);
        }
        if status.is_success() {
            let uploaded: DriveFileId = resp.json().await.map_err(internal)?;
            return Ok(Some(format!("{GDRIVE_REF_PREFIX}{}", uploaded.id)));
        }
        let text = resp.text().await.unwrap_or_default();
        tracing::error!("hub gdrive chunk PUT HTTP {status}: {text}");
        Err(error(StatusCode::BAD_GATEWAY, "云盘分片写入失败"))
    }

    /// Query the confirmed byte offset of an existing Google Drive Resumable Upload session
    /// (`PUT` with `Content-Range: bytes */<total_len>`). Returns `None` if expired or invalid.
    pub(super) async fn query_resumable_offset(
        &self,
        upload_uri: &str,
        total_len: u64,
    ) -> Option<u64> {
        let resp = self
            .client
            .put(upload_uri)
            .header(header::CONTENT_LENGTH, "0")
            .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .ok()?;
        if resp.status().as_u16() != 308 {
            return None;
        }
        let Some(range_hdr) = resp.headers().get(header::RANGE).and_then(|v| v.to_str().ok()) else {
            return Some(0);
        };
        // Format: `bytes=0-8388607`
        let end_str = range_hdr.strip_prefix("bytes=0-")?;
        let end_byte: u64 = end_str.trim().parse().ok()?;
        let next = end_byte.saturating_add(1);
        (next < total_len).then_some(next)
    }

    /// Persist a small file (`<= 2 MiB`) into local LRU hot-cache and trim excess entries asynchronously.
    pub(super) async fn store_hot_cache_from_tmp(&self, tmp: &Path, sha256_hex: &str) {
        let dest = self.cache_path(sha256_hex);
        if tokio::fs::metadata(&dest).await.is_ok() {
            let _ = tokio::fs::remove_file(tmp).await;
            return;
        }
        if tokio::fs::create_dir_all(&self.cache_dir).await.is_err() {
            let _ = tokio::fs::remove_file(tmp).await;
            return;
        }
        if tokio::fs::rename(tmp, &dest).await.is_err() {
            let _ = tokio::fs::remove_file(tmp).await;
            return;
        }
        self.spawn_trim_cache();
    }

    pub(super) fn spawn_trim_cache(&self) {
        let dir = self.cache_dir.clone();
        let limit = self.cache_max_bytes;
        tokio::task::spawn_blocking(move || {
            trim_directory_lru(&dir, limit);
        });
    }

    /// Stream-download a Drive file with optional HTTP `Range` passthrough.
    /// Small full downloads (`<= 2 MiB`, no Range) are cached locally to prevent Drive QPS throttling.
    pub(super) async fn stream_download(
        &self,
        file_id: &str,
        sha256_hex: &str,
        total_size: u64,
        range_hdr: Option<&str>,
        content_type: &str,
        content_disposition: &str,
    ) -> std::result::Result<axum::response::Response, Error> {
        let token = self.access_token().await?;
        let url = format!("https://www.googleapis.com/drive/v3/files/{file_id}?alt=media");
        let mut req = self.client.get(&url).bearer_auth(&token);
        if let Some(r) = range_hdr {
            req = req.header(header::RANGE, r);
        }
        let resp = req.send().await.map_err(|e| {
            tracing::error!("hub gdrive download failed: {e}");
            error(StatusCode::BAD_GATEWAY, "云端附件读取失败")
        })?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(error(StatusCode::NOT_FOUND, "云端附件不存在或已删除"));
        }
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(error(StatusCode::RANGE_NOT_SATISFIABLE, "请求分片范围无效"));
        }
        if !status.is_success() {
            tracing::error!("hub gdrive download HTTP {status}");
            return Err(error(StatusCode::BAD_GATEWAY, "云端附件拉取失败"));
        }

        // Cache small un-ranged files (<= 2 MiB) into local hot-cache so chat thumbnails/avatars
        // serve in milliseconds without repeatedly hitting Drive QPS limits.
        if range_hdr.is_none() && total_size > 0 && total_size <= HOT_CACHE_MAX_FILE_BYTES {
            let bytes = resp.bytes().await.map_err(|e| {
                tracing::error!("hub gdrive small read failed: {e}");
                error(StatusCode::BAD_GATEWAY, "云端附件读取中断")
            })?;
            let cache_dir = self.cache_dir.clone();
            let dest = self.cache_path(sha256_hex);
            let bytes_clone = bytes.clone();
            let this = self.clone();
            tokio::spawn(async move {
                if tokio::fs::create_dir_all(&cache_dir).await.is_ok() {
                    let tmp = dest.with_extension("part");
                    if tokio::fs::write(&tmp, &bytes_clone).await.is_ok()
                        && tokio::fs::rename(&tmp, &dest).await.is_ok()
                    {
                        this.spawn_trim_cache();
                    } else {
                        let _ = tokio::fs::remove_file(&tmp).await;
                    }
                }
            });
            let mut out = (StatusCode::OK, bytes).into_response();
            apply_download_headers(
                out.headers_mut(),
                content_type,
                content_disposition,
                Some(total_size),
                None,
            );
            return Ok(out);
        }

        let content_range = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let content_length = resp
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let axum_status = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK);
        let stream = resp
            .bytes_stream()
            .map_err(|e| std::io::Error::other(e.to_string()));
        let mut out = (axum_status, Body::from_stream(stream)).into_response();
        apply_download_headers(
            out.headers_mut(),
            content_type,
            content_disposition,
            content_length,
            content_range.as_deref(),
        );
        Ok(out)
    }
}

pub(super) fn apply_download_headers(
    hdrs: &mut axum::http::HeaderMap,
    content_type: &str,
    content_disposition: &str,
    content_length: Option<u64>,
    content_range: Option<&str>,
) {
    if let Ok(ct) = HeaderValue::from_str(content_type) {
        hdrs.insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(cd) = HeaderValue::from_str(content_disposition) {
        hdrs.insert(header::CONTENT_DISPOSITION, cd);
    }
    if let Some(len) = content_length
        && let Ok(cl) = HeaderValue::from_str(&len.to_string())
    {
        hdrs.insert(header::CONTENT_LENGTH, cl);
    }
    if let Some(cr) = content_range
        && let Ok(v) = HeaderValue::from_str(cr)
    {
        hdrs.insert(header::CONTENT_RANGE, v);
    }
    hdrs.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    hdrs.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    hdrs.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
}

/// Trim files in `dir` by oldest modified time until total bytes <= `max_bytes`.
pub(super) fn trim_directory_lru(dir: &Path, max_bytes: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let mtime = meta
            .modified()
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        total = total.saturating_add(len);
        entries.push((path, len, mtime));
    }
    if total <= max_bytes {
        return;
    }
    entries.sort_by_key(|(_, _, t)| *t);
    for (path, len, _) in entries {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}
