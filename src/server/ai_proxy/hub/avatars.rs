//! Hub user avatars (`avatars-v1`):
//! - 16 built-in cartoon avatar presets (`preset:av_*`) rendered zero-latency from client assets.
//! - Custom user-uploaded avatars (`custom:<12-hex-sha>`) stored safely under `hub-blobs/avatars/`.

use super::{Error, Result, Store, auth, error, internal, media::BlobStore, run, security::HubSecurity};
use axum::{
    Extension, Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

pub(super) const MAX_AVATAR_BYTES: usize = 2 * 1024 * 1024;

pub(super) const PRESET_AVATARS: &[&str] = &[
    "av_sprout",
    "av_cat",
    "av_shiba",
    "av_bunny",
    "av_panda",
    "av_fox",
    "av_bear",
    "av_penguin",
    "av_frog",
    "av_corgi",
    "av_koala",
    "av_owl",
    "av_bot",
    "av_astro",
    "av_dino",
    "av_capy",
    "av_labrador",
    "av_ragdoll",
    "av_dalang",
    "av_hermitcrab",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetAvatarInput {
    avatar: String,
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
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

pub(super) fn valid_preset(raw: &str) -> bool {
    raw.is_empty()
        || raw
            .strip_prefix("preset:")
            .is_some_and(|id| PRESET_AVATARS.contains(&id))
}

pub(super) fn me_avatar(db: &Connection, me: &str) -> Result<String> {
    db.query_row("SELECT avatar FROM accounts WHERE id=?1", params![me], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .map_err(internal)
    .map(|v| v.unwrap_or_default())
}

pub(super) fn avatar_map(db: &Connection) -> Result<Map<String, Value>> {
    let mut stmt = db
        .prepare("SELECT id, avatar FROM accounts WHERE avatar <> ''")
        .map_err(internal)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    let mut map = Map::with_capacity(rows.len());
    for (id, av) in rows {
        map.insert(id, Value::String(av));
    }
    Ok(map)
}

/// Choose a built-in cartoon avatar preset (e.g. `preset:av_cat`) or reset to empty `""`.
pub(super) async fn set_preset(
    State(db): State<Store>,
    Extension(blobs): Extension<BlobStore>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<SetAvatarInput>,
) -> Result<Json<Value>> {
    let avatar = input.avatar.trim().to_owned();
    if !valid_preset(&avatar) {
        return Err(error(StatusCode::BAD_REQUEST, "不支持的预设头像编号"));
    }
    let out = run(db, Some(headers), move |db, me, _| {
        security.check_rate("profile_avatar", me, 30, 60)?;
        db.execute(
            "UPDATE accounts SET avatar=?1 WHERE id=?2",
            params![avatar, me],
        )
        .map_err(internal)?;
        Ok(json!({ "ok": true, "avatar": avatar, "account_id": me }))
    })
    .await?;

    // Best-effort cleanup of stale custom avatar blob when switching to a built-in preset.
    if let Some(account_id) = out.0["account_id"].as_str()
        && let Ok(path) = blobs.avatar_path(account_id)
    {
        let _ = tokio::fs::remove_file(path).await;
    }
    Ok(Json(json!({
        "ok": true,
        "avatar": out.0["avatar"],
    })))
}

/// Upload a custom avatar image (PNG/JPEG/WebP/GIF, max 2 MiB).
pub(super) async fn upload_custom(
    State(db): State<Store>,
    Extension(blobs): Extension<BlobStore>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    if body.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "头像文件不能为空"));
    }
    if body.len() > MAX_AVATAR_BYTES {
        return Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "自定义头像不能超过 2 MiB",
        ));
    }
    if sniff_image_mime(&body).is_none() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "仅支持 PNG / JPEG / WebP / GIF 格式的头像图片",
        ));
    }

    let token = auth::bearer(&headers)?;
    let now = chrono::Utc::now().timestamp_millis();
    let me: String = {
        let db_clone = db.clone();
        tokio::task::spawn_blocking(move || {
            let conn = db_clone.lock().map_err(internal)?;
            conn.query_row(
                "SELECT account FROM sessions WHERE token_hash=?1 AND expires>?2",
                params![token, now],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(auth::unauthorized)
        })
        .await
        .map_err(internal)??
    };

    security.check_rate("profile_avatar_upload", &me, 15, 60)?;

    let digest = Sha256::digest(&body);
    let tag: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    let avatar_val = format!("custom:{tag}");

    let dest = blobs.avatar_path(&me)?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(internal)?;
    }
    let tmp = dest.with_extension(format!("part-{tag}"));
    tokio::fs::write(&tmp, &body).await.map_err(internal)?;
    if let Err(e) = tokio::fs::rename(&tmp, &dest).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(internal(e));
    }

    let av_store = avatar_val.clone();
    let me_store = me.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        let conn = db.lock().map_err(internal)?;
        conn.execute(
            "UPDATE accounts SET avatar=?1 WHERE id=?2",
            params![av_store, me_store],
        )
        .map_err(internal)?;
        Ok(())
    })
    .await
    .map_err(internal)??;

    Ok(Json(json!({
        "ok": true,
        "avatar": avatar_val,
    })))
}

/// Authenticated download of a user's custom uploaded avatar.
pub(super) async fn download_custom(
    State(db): State<Store>,
    Extension(blobs): Extension<BlobStore>,
    Path(account_id): Path<String>,
    headers: HeaderMap,
) -> std::result::Result<impl IntoResponse, Error> {
    let token = auth::bearer(&headers)?;
    let now = chrono::Utc::now().timestamp_millis();
    {
        let db_clone = db.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let conn = db_clone.lock().map_err(internal)?;
            let authed: Option<String> = conn
                .query_row(
                    "SELECT account FROM sessions WHERE token_hash=?1 AND expires>?2",
                    params![token, now],
                    |r| r.get(0),
                )
                .optional()
                .map_err(internal)?;
            if authed.is_none() {
                return Err(auth::unauthorized());
            }
            Ok(())
        })
        .await
        .map_err(internal)??;
    }

    let path = blobs.avatar_path(&account_id)?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| error(StatusCode::NOT_FOUND, "未找到自定义头像"))?;
    let mime = sniff_image_mime(&bytes).unwrap_or("application/octet-stream");
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    resp_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok((StatusCode::OK, resp_headers, bytes))
}
