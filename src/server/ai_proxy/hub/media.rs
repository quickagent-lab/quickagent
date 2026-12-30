//! Authenticated room-scoped file & image attachment storage for QuickAgent Hub v2.
//! - Pluggable storage: content-addressed local disk (`<db_dir>/hub-blobs/sha256/<hex>`)
//!   or optional Google Drive API v3 (`HUB_BLOB_BACKEND=gdrive`) with 512 MiB small-file LRU cache.
//! - Streaming uploads (`BodyDataStream` -> temp file -> SHA-256 dedup -> commit) and
//!   streaming HTTP `Range` downloads (`ReaderStream` / Drive `alt=media` passthrough) keep RAM bounded
//!   on 1 GiB VPS servers.
//! - Both upload and download verify Bearer session + room membership (zero cross-room leakage).
//! - Strict ID validation prevents any path traversal across Linux/Windows/macOS.

use super::{
    Error, Result, Store, auth, error,
    gdrive::{
        GDRIVE_REF_PREFIX, GoogleDriveBackend, HOT_CACHE_MAX_FILE_BYTES, apply_download_headers,
    },
    internal, member, random, security,
};
use axum::{
    Json,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use futures::StreamExt;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

pub(super) const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
const DEFAULT_LOCAL_QUOTA_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB
const MAX_FILENAME_CHARS: usize = 180;

#[derive(Clone)]
pub(super) struct BlobStore {
    root: PathBuf,
    gdrive: Option<GoogleDriveBackend>,
    max_attachment_bytes: usize,
    local_quota_bytes: u64,
}

impl BlobStore {
    pub(super) fn beside_db(db_path: &std::path::Path) -> Self {
        let base = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let root = base.join("hub-blobs");
        let gdrive = GoogleDriveBackend::from_env(&root);
        let default_max = if gdrive.is_some() {
            GoogleDriveBackend::default_max_attachment_bytes()
        } else {
            MAX_ATTACHMENT_BYTES
        };
        let max_attachment_bytes = std::env::var("HUB_MAX_ATTACHMENT_BYTES")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&v| v >= 1024 * 1024 && v <= 512 * 1024 * 1024)
            .unwrap_or(default_max);
        let local_quota_bytes = std::env::var("HUB_LOCAL_BLOB_QUOTA_MB")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v >= 64)
            .map(|mb| mb.saturating_mul(1024 * 1024))
            .unwrap_or(DEFAULT_LOCAL_QUOTA_BYTES);

        if gdrive.is_some() {
            tracing::info!(
                "hub blob backend: gdrive (max_attachment_bytes={})",
                max_attachment_bytes
            );
        }
        Self {
            root,
            gdrive,
            max_attachment_bytes,
            local_quota_bytes,
        }
    }

    pub(super) fn backend_name(&self) -> &'static str {
        if self.gdrive.is_some() {
            "gdrive"
        } else {
            "local"
        }
    }

    pub(super) fn max_attachment_bytes(&self) -> usize {
        self.max_attachment_bytes
    }

    pub(super) fn gdrive(&self) -> Option<&GoogleDriveBackend> {
        self.gdrive.as_ref()
    }

    pub(super) fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub(super) fn local_quota_bytes(&self) -> u64 {
        self.local_quota_bytes
    }

    fn legacy_blob_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_attachment_id(id) {
            return Err(error(StatusCode::BAD_REQUEST, "附件编号无效"));
        }
        Ok(self.root.join(id))
    }

    pub(super) fn sha256_dir(&self) -> PathBuf {
        self.root.join("sha256")
    }

    pub(super) fn sha256_path(&self, sha256_hex: &str) -> PathBuf {
        self.sha256_dir().join(sha256_hex)
    }

    pub(super) fn avatar_path(&self, account_id: &str) -> Result<PathBuf> {
        if account_id.is_empty()
            || account_id.len() > 64
            || !account_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(error(StatusCode::BAD_REQUEST, "账号编号无效"));
        }
        Ok(self.root.join("avatars").join(format!("{account_id}.bin")))
    }
}

pub(super) fn valid_attachment_id(id: &str) -> bool {
    (12..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn percent_decode_utf8(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(super) fn percent_encode_utf8(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(super) fn sanitize_filename(raw: &str) -> String {
    let decoded = percent_decode_utf8(raw.trim());
    let base = decoded
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() && *c != '\0')
        .take(MAX_FILENAME_CHARS)
        .collect::<String>();
    let clean = base.trim().trim_matches('.');
    if clean.is_empty() {
        "file.bin".to_owned()
    } else {
        clean.to_owned()
    }
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

fn resolve_mime(header_mime: Option<&str>, filename: &str, head_bytes: &[u8]) -> (String, bool) {
    if let Some(img) = sniff_image_mime(head_bytes) {
        return (img.to_owned(), true);
    }
    let ext = filename
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let guessed = match ext.as_str() {
        "pdf" => "application/pdf",
        "txt" | "log" | "md" | "rs" | "ts" | "tsx" | "js" | "py" | "json" | "toml" | "yaml"
        | "yml" | "csv" => "text/plain; charset=utf-8",
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "gz" | "tgz" => "application/gzip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        _ => header_mime
            .map(str::trim)
            .filter(|m| !m.is_empty() && m.len() <= 120 && !m.contains(['\r', '\n']))
            .unwrap_or("application/octet-stream"),
    };
    // Never mark arbitrary HTML/SVG as inline-rendered image to eliminate XSS risk.
    let safe = if guessed.eq_ignore_ascii_case("text/html")
        || guessed.to_ascii_lowercase().starts_with("image/svg")
    {
        "application/octet-stream"
    } else {
        guessed
    };
    (safe.to_owned(), false)
}

/// Parse a single HTTP `Range: bytes=...` header into inclusive `(start, end)`.
/// Returns `Ok(None)` when absent or non-bytes; returns `Err(())` when unsatisfiable.
fn parse_single_byte_range(raw: Option<&str>, total: u64) -> std::result::Result<Option<(u64, u64)>, ()> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return Ok(None);
    };
    // Multi-range requests fall back to full stream to keep framing simple.
    if spec.contains(',') {
        return Ok(None);
    }
    if total == 0 {
        return Err(());
    }
    let Some((start_s, end_s)) = spec.split_once('-') else {
        return Err(());
    };
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = total.saturating_sub(suffix);
        return Ok(Some((start, total - 1)));
    }
    let start: u64 = start_s.parse().map_err(|_| ())?;
    if start >= total {
        return Err(());
    }
    let end = if end_s.is_empty() {
        total - 1
    } else {
        let parsed: u64 = end_s.parse().map_err(|_| ())?;
        if parsed < start {
            return Err(());
        }
        parsed.min(total - 1)
    };
    Ok(Some((start, end)))
}

fn directory_total_bytes(dir: &std::path::Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

async fn stream_local_file(
    path: &std::path::Path,
    range_hdr: Option<&str>,
    content_type: &str,
    content_disposition: &str,
) -> std::result::Result<axum::response::Response, Error> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|_| error(StatusCode::NOT_FOUND, "附件文件不存在"))?;
    let total = meta.len();
    let range = parse_single_byte_range(range_hdr, total)
        .map_err(|_| error(StatusCode::RANGE_NOT_SATISFIABLE, "请求分片范围无效"))?;

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|_| error(StatusCode::NOT_FOUND, "附件文件不存在"))?;

    if let Some((start, end)) = range {
        let len = end - start + 1;
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(internal)?;
        let limited = file.take(len);
        let stream = ReaderStream::with_capacity(limited, 64 * 1024);
        let mut resp = (StatusCode::PARTIAL_CONTENT, Body::from_stream(stream)).into_response();
        let cr = format!("bytes {start}-{end}/{total}");
        apply_download_headers(
            resp.headers_mut(),
            content_type,
            content_disposition,
            Some(len),
            Some(&cr),
        );
        Ok(resp)
    } else {
        let stream = ReaderStream::with_capacity(file, 64 * 1024);
        let mut resp = (StatusCode::OK, Body::from_stream(stream)).into_response();
        apply_download_headers(
            resp.headers_mut(),
            content_type,
            content_disposition,
            Some(total),
            None,
        );
        Ok(resp)
    }
}

pub(super) async fn upload(
    State(db): State<Store>,
    axum::Extension(blobs): axum::Extension<BlobStore>,
    axum::Extension(security): axum::Extension<security::HubSecurity>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>> {
    let room_id = headers
        .get("x-hub-room")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(|| error(StatusCode::BAD_REQUEST, "缺少目标会话标识 (X-Hub-Room)"))?
        .to_owned();
    let raw_name = headers
        .get("x-hub-filename")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("file.bin");
    let filename = sanitize_filename(raw_name);
    let hdr_mime = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").trim().to_owned());
    let token = auth::bearer(&headers)?;

    // Authenticate, rate-limit, and verify room membership BEFORE streaming any bytes to disk.
    let db_auth = db.clone();
    let room_auth = room_id.clone();
    let sec_auth = security.clone();
    let me: String = tokio::task::spawn_blocking(move || {
        let conn = db_auth.lock().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        let me: String = conn
            .query_row(
                "SELECT account FROM sessions WHERE token_hash=?1 AND expires>?2",
                params![token, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(auth::unauthorized)?;
        sec_auth.check_rate("uploads", &me, 30, 60)?;
        if !member(&conn, &room_auth, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        Ok::<_, Error>(me)
    })
    .await
    .map_err(internal)??;

    // Stream request body to temp file while computing SHA-256 and sniffing magic bytes.
    let tmp_name = format!(".up_{}.tmp", random::<12>()?);
    let tmp_path = blobs.root.join(&tmp_name);
    tokio::fs::create_dir_all(&blobs.root)
        .await
        .map_err(internal)?;
    let mut tmp_file = tokio::fs::File::create(&tmp_path).await.map_err(internal)?;

    let max_bytes = blobs.max_attachment_bytes;
    let mut hasher = Sha256::new();
    let mut head = Vec::with_capacity(32);
    let mut total_size: usize = 0;
    let mut stream = body.into_data_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(_) => {
                drop(tmp_file);
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(error(StatusCode::BAD_REQUEST, "附件上传连接中断"));
            }
        };
        if chunk.is_empty() {
            continue;
        }
        total_size = total_size.saturating_add(chunk.len());
        if total_size > max_bytes {
            drop(tmp_file);
            let _ = tokio::fs::remove_file(&tmp_path).await;
            let limit_mb = max_bytes / (1024 * 1024);
            return Err(error(
                StatusCode::PAYLOAD_TOO_LARGE,
                &format!("附件大小超过 {limit_mb} MiB 上限"),
            ));
        }
        if head.len() < 32 {
            let take = (32 - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        hasher.update(&chunk);
        if let Err(e) = tmp_file.write_all(&chunk).await {
            drop(tmp_file);
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(internal(e));
        }
    }
    if let Err(e) = tmp_file.flush().await {
        drop(tmp_file);
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(internal(e));
    }
    drop(tmp_file);

    if total_size == 0 {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(error(StatusCode::BAD_REQUEST, "附件内容为空"));
    }

    let (mime, is_image) = resolve_mime(hdr_mime.as_deref(), &filename, &head);
    let digest = hasher.finalize().to_vec();
    let sha_hex = hex_encode(&digest);

    // Content-addressed SHA-256 dedup: check if an existing attachment already stored this exact blob.
    let db_dedup = db.clone();
    let digest_q = digest.clone();
    let existing_remote: Option<String> = tokio::task::spawn_blocking(move || {
        let conn = db_dedup.lock().map_err(internal)?;
        let mut stmt = conn
            .prepare("SELECT remote_ref FROM attachments WHERE sha256=?1 ORDER BY created DESC LIMIT 8")
            .map_err(internal)?;
        let refs = stmt
            .query_map(params![digest_q], |r| r.get::<_, String>(0))
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        Ok::<_, Error>(refs.into_iter().find(|r| !r.is_empty()))
    })
    .await
    .map_err(internal)??;

    let remote_ref = if let Some(gdrive) = &blobs.gdrive {
        if let Some(existing) = existing_remote.filter(|r| r.starts_with(GDRIVE_REF_PREFIX)) {
            if (total_size as u64) <= HOT_CACHE_MAX_FILE_BYTES {
                gdrive.store_hot_cache_from_tmp(&tmp_path, &sha_hex).await;
            } else {
                let _ = tokio::fs::remove_file(&tmp_path).await;
            }
            existing
        } else {
            let uploaded = match gdrive
                .upload_file_streaming(&tmp_path, &sha_hex, total_size as u64)
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return Err(e);
                }
            };
            if (total_size as u64) <= HOT_CACHE_MAX_FILE_BYTES {
                gdrive.store_hot_cache_from_tmp(&tmp_path, &sha_hex).await;
            } else {
                let _ = tokio::fs::remove_file(&tmp_path).await;
            }
            uploaded
        }
    } else {
        let sha_dir = blobs.sha256_dir();
        let target = blobs.sha256_path(&sha_hex);
        if tokio::fs::metadata(&target).await.is_ok() {
            // Identical local blob already present -> zero extra disk!
            let _ = tokio::fs::remove_file(&tmp_path).await;
        } else {
            let quota = blobs.local_quota_bytes;
            let dir_check = sha_dir.clone();
            let used = tokio::task::spawn_blocking(move || directory_total_bytes(&dir_check))
                .await
                .unwrap_or(0);
            if used.saturating_add(total_size as u64) > quota {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(error(
                    StatusCode::INSUFFICIENT_STORAGE,
                    "服务器附件存储空间已达上限，请使用在线闪传或联系管理员扩容",
                ));
            }
            tokio::fs::create_dir_all(&sha_dir)
                .await
                .map_err(internal)?;
            if let Err(err) = tokio::fs::rename(&tmp_path, &target).await {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(internal(err));
            }
        }
        String::new()
    };

    let size = total_size as i64;
    let id = format!("att_{}", random::<18>()?);
    let id_c = id.clone();
    let filename_c = filename.clone();
    let mime_c = mime.clone();
    tokio::task::spawn_blocking(move || {
        let mut conn = db.lock().map_err(internal)?;
        let tx = conn.transaction().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        tx.execute(
            "INSERT INTO attachments(id,room,uploader,name,mime,size,is_image,sha256,created,remote_ref)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![id_c, room_id, me, filename_c, mime_c, size, is_image, digest, now, remote_ref],
        )
        .map_err(internal)?;
        tx.commit().map_err(internal)?;
        Ok::<_, Error>(())
    })
    .await
    .map_err(internal)??;

    Ok(Json(json!({
        "id": id,
        "name": filename,
        "mime": mime,
        "size": size,
        "is_image": is_image,
    })))
}

pub(super) async fn download(
    State(db): State<Store>,
    axum::Extension(blobs): axum::Extension<BlobStore>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> std::result::Result<axum::response::Response, Error> {
    let token = auth::bearer(&headers)?;
    let legacy_path = blobs.legacy_blob_path(&id)?;
    let range_hdr = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let id_c = id.clone();

    let (name, mime, size, sha_hex, remote_ref) = tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        let me: String = conn
            .query_row(
                "SELECT account FROM sessions WHERE token_hash=?1 AND expires>?2",
                params![token, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(auth::unauthorized)?;

        let (room, name, mime, size, sha, remote_ref): (String, String, String, i64, Vec<u8>, String) = conn
            .query_row(
                "SELECT room, name, mime, size, sha256, remote_ref FROM attachments WHERE id=?1",
                params![id_c],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "附件不存在或已清理"))?;

        if !member(&conn, &room, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权访问该附件"));
        }
        Ok::<_, Error>((name, mime, size.max(0) as u64, hex_encode(&sha), remote_ref))
    })
    .await
    .map_err(internal)??;

    serve_blob(
        &blobs,
        &name,
        &mime,
        size,
        &sha_hex,
        &remote_ref,
        Some(&legacy_path),
        range_hdr.as_deref(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn serve_blob(
    blobs: &BlobStore,
    name: &str,
    mime: &str,
    size: u64,
    sha_hex: &str,
    remote_ref: &str,
    legacy_path: Option<&std::path::Path>,
    range_hdr: Option<&str>,
) -> std::result::Result<axum::response::Response, Error> {
    let encoded_name = percent_encode_utf8(name);
    let content_disposition = format!("attachment; filename*=UTF-8''{encoded_name}");

    // 1. Google Drive backed blob (with local hot-cache check first for instant small files).
    if let Some(file_id) = remote_ref.strip_prefix(GDRIVE_REF_PREFIX) {
        let gdrive = blobs.gdrive.as_ref().ok_or_else(|| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "云端附件后端未启用，无法读取该文件",
            )
        })?;
        if !sha_hex.is_empty() {
            let cached = gdrive.cache_path(sha_hex);
            if tokio::fs::metadata(&cached).await.is_ok() {
                return stream_local_file(&cached, range_hdr, mime, &content_disposition).await;
            }
        }
        return gdrive
            .stream_download(
                file_id,
                sha_hex,
                size,
                range_hdr,
                mime,
                &content_disposition,
            )
            .await;
    }

    // 2. Content-addressed local blob (`hub-blobs/sha256/<hex>`).
    if !sha_hex.is_empty() {
        let sha_path = blobs.sha256_path(sha_hex);
        if tokio::fs::metadata(&sha_path).await.is_ok() {
            return stream_local_file(&sha_path, range_hdr, mime, &content_disposition).await;
        }
    }

    // 3. Backward-compatible legacy pre-v7 blob (`hub-blobs/<att_id>`).
    if let Some(legacy) = legacy_path {
        return stream_local_file(legacy, range_hdr, mime, &content_disposition).await;
    }
    Err(error(StatusCode::NOT_FOUND, "云盘文件数据不存在或已清理"))
}
