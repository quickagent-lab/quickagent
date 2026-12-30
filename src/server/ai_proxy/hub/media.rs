//! Authenticated room-scoped file & image attachment storage for QuickAgent Hub v2.
//! - Binary blobs are stored outside SQLite in `<db_dir>/hub-blobs/<id>` (max 20 MiB).
//! - Both upload and download verify Bearer session + room membership (zero cross-room leakage).
//! - Strict ID validation prevents any path traversal across Linux/Windows/macOS.

use super::{Error, Result, Store, auth, error, internal, member, random, security};
use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(super) const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
const MAX_FILENAME_CHARS: usize = 180;

#[derive(Clone)]
pub(super) struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub(super) fn beside_db(db_path: &std::path::Path) -> Self {
        let base = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        Self {
            root: base.join("hub-blobs"),
        }
    }

    fn blob_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_attachment_id(id) {
            return Err(error(StatusCode::BAD_REQUEST, "附件编号无效"));
        }
        Ok(self.root.join(id))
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

fn sanitize_filename(raw: &str) -> String {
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

fn resolve_mime(header_mime: Option<&str>, filename: &str, bytes: &[u8]) -> (String, bool) {
    if let Some(img) = sniff_image_mime(bytes) {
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
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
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

pub(super) async fn upload(
    State(db): State<Store>,
    axum::Extension(blobs): axum::Extension<BlobStore>,
    axum::Extension(security): axum::Extension<security::HubSecurity>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    if body.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "附件内容为空"));
    }
    if body.len() > MAX_ATTACHMENT_BYTES {
        return Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "附件大小超过 20 MiB 上限",
        ));
    }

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
    let (mime, is_image) = resolve_mime(hdr_mime.as_deref(), &filename, &body);
    let size = body.len() as i64;
    let digest = Sha256::digest(&body).to_vec();
    let token = auth::bearer(&headers)?;

    tokio::task::spawn_blocking(move || {
        let mut conn = db.lock().map_err(internal)?;
        let tx = conn.transaction().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        let me: String = tx
            .query_row(
                "SELECT account FROM sessions WHERE token_hash=?1 AND expires>?2",
                params![token, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(auth::unauthorized)?;
        security.check_rate("uploads", &me, 30, 60)?;
        if !member(&tx, &room_id, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }

        let id = format!("att_{}", random::<18>()?);
        let target = blobs.blob_path(&id)?;
        std::fs::create_dir_all(&blobs.root).map_err(internal)?;
        let tmp = blobs.root.join(format!(".{id}.tmp"));
        std::fs::write(&tmp, &body).map_err(internal)?;
        if let Err(err) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(internal(err));
        }

        tx.execute(
            "INSERT INTO attachments(id,room,uploader,name,mime,size,is_image,sha256,created)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![id, room_id, me, filename, mime, size, is_image, digest, now],
        )
        .map_err(|e| {
            let _ = std::fs::remove_file(&target);
            internal(e)
        })?;
        tx.commit().map_err(internal)?;

        Ok(Json(json!({
            "id": id,
            "name": filename,
            "mime": mime,
            "size": size,
            "is_image": is_image,
        })))
    })
    .await
    .map_err(internal)?
}

pub(super) async fn download(
    State(db): State<Store>,
    axum::Extension(blobs): axum::Extension<BlobStore>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> std::result::Result<axum::response::Response, Error> {
    let token = auth::bearer(&headers)?;
    let target = blobs.blob_path(&id)?;
    let id_c = id.clone();

    let (name, mime, bytes) = tokio::task::spawn_blocking(move || {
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

        let (room, name, mime): (String, String, String) = conn
            .query_row(
                "SELECT room, name, mime FROM attachments WHERE id=?1",
                params![id_c],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "附件不存在或已清理"))?;

        if !member(&conn, &room, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权访问该附件"));
        }
        let data = std::fs::read(&target)
            .map_err(|_| error(StatusCode::NOT_FOUND, "附件文件不存在"))?;
        Ok::<_, Error>((name, mime, data))
    })
    .await
    .map_err(internal)??;

    let encoded_name = percent_encode_utf8(&name);
    let mut resp = (StatusCode::OK, bytes).into_response();
    let hdrs = resp.headers_mut();
    if let Ok(ct) = HeaderValue::from_str(&mime) {
        hdrs.insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(cd) = HeaderValue::from_str(&format!(
        "attachment; filename*=UTF-8''{encoded_name}"
    )) {
        hdrs.insert(header::CONTENT_DISPOSITION, cd);
    }
    hdrs.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    hdrs.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}
