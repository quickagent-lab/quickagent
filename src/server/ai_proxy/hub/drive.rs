//! Phase 5 Hub Room Drive (`room-drive-v1`, `drive-chunked-v1`):
//! - Every room (group or 1-person private group) owns an isolated virtual folder/file tree in SQLite.
//! - Real file blobs are stored in the pluggable `BlobStore` (30 TB Google Drive or content-addressed local disk).
//! - Large files (> 100 MiB up to 50 GiB on Google Drive) use 8 MiB sequential chunked resumable upload
//!   relayed straight to Google Drive Resumable Upload without writing to VPS disk (8 MiB bounded RAM).
//! - SHA-256 instant-upload (`秒传`) and zero-copy Chat <-> Drive conversion reuse existing blobs in 0 bytes.

use super::{
    Error, Result, Store, auth, error,
    gdrive::GDRIVE_REF_PREFIX,
    internal,
    media::{BlobStore, hex_encode, sanitize_filename, serve_blob},
    member, random, run,
    security::HubSecurity,
};
use axum::{
    Extension, Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

/// 8 MiB chunk size (exact multiple of Google Drive's 256 KiB resumable upload granularity).
pub(super) const DRIVE_CHUNK_SIZE: u64 = 8 * 1024 * 1024;
/// Maximum upload size per drive file (50 GiB on Google Drive; bounded by local quota on local disk).
const MAX_GDRIVE_FILE_BYTES: u64 = 50 * 1024 * 1024 * 1024;
const MAX_FOLDER_NAME_CHARS: usize = 120;

#[derive(Deserialize)]
pub(super) struct PrivateRoomReq {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
pub(super) struct ListNodesQuery {
    #[serde(default)]
    parent_id: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    include_trash: bool,
}

#[derive(Deserialize)]
pub(super) struct MkdirReq {
    room_id: String,
    #[serde(default)]
    parent_id: String,
    name: String,
}

#[derive(Deserialize)]
pub(super) struct RenameReq {
    room_id: String,
    node_id: String,
    name: String,
}

#[derive(Deserialize)]
pub(super) struct MoveReq {
    room_id: String,
    node_id: String,
    #[serde(default)]
    target_parent_id: String,
}

#[derive(Deserialize)]
pub(super) struct DeleteReq {
    room_id: String,
    node_id: String,
    #[serde(default)]
    permanent: bool,
}

#[derive(Deserialize)]
pub(super) struct DeleteByAttachmentReq {
    room_id: String,
    #[serde(default)]
    attachment_id: String,
    #[serde(default)]
    seq: Option<i64>,
    #[serde(default)]
    permanent: bool,
}

#[derive(Deserialize)]
pub(super) struct RestoreReq {
    room_id: String,
    node_id: String,
}

#[derive(Deserialize)]
pub(super) struct SaveAttachmentReq {
    room_id: String,
    attachment_id: String,
    #[serde(default)]
    parent_id: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
pub(super) struct ShareToChatReq {
    room_id: String,
    node_id: String,
}

#[derive(Deserialize)]
pub(super) struct InitUploadReq {
    room_id: String,
    #[serde(default)]
    parent_id: String,
    name: String,
    #[serde(default)]
    mime: String,
    total_size: u64,
    #[serde(default)]
    sha256: String,
}

fn clean_folder_name(raw: &str) -> Result<String> {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | '\0'))
        .take(MAX_FOLDER_NAME_CHARS)
        .collect();
    let clean = clean.trim().trim_matches('.');
    if clean.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "名称不能为空"));
    }
    Ok(clean.to_owned())
}

fn parse_sha256_hex(hex_str: &str) -> Option<Vec<u8>> {
    let s = hex_str.trim();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = Vec::with_capacity(32);
    for i in (0..64).step_by(2) {
        let byte = u8::from_str_radix(&s[i..i + 2], 16).ok()?;
        out.push(byte);
    }
    Some(out)
}

fn is_room_owner(db: &Connection, room_id: &str, me: &str) -> Result<bool> {
    let owner: Option<String> = db
        .query_row("SELECT owner FROM rooms WHERE id=?1", params![room_id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(internal)?;
    Ok(owner.as_deref() == Some(me))
}

fn verify_parent_dir(db: &Connection, room_id: &str, parent_id: &str) -> Result<()> {
    if parent_id.is_empty() {
        return Ok(());
    }
    let ok: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM room_drive_nodes WHERE id=?1 AND room=?2 AND is_dir=1 AND deleted_at IS NULL)",
            params![parent_id, room_id],
            |r| r.get(0),
        )
        .map_err(internal)?;
    if !ok {
        return Err(error(StatusCode::NOT_FOUND, "目标文件夹不存在"));
    }
    Ok(())
}

fn resolve_unique_name(
    db: &Connection,
    room_id: &str,
    parent_id: &str,
    desired: &str,
    exclude_node_id: Option<&str>,
) -> Result<String> {
    let exists = |candidate: &str| -> Result<bool> {
        let found: bool = if let Some(ex) = exclude_node_id {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM room_drive_nodes WHERE room=?1 AND parent_id=?2 AND name=?3 COLLATE NOCASE AND deleted_at IS NULL AND id<>?4)",
                params![room_id, parent_id, candidate, ex],
                |r| r.get(0),
            )
            .map_err(internal)?
        } else {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM room_drive_nodes WHERE room=?1 AND parent_id=?2 AND name=?3 COLLATE NOCASE AND deleted_at IS NULL)",
                params![room_id, parent_id, candidate],
                |r| r.get(0),
            )
            .map_err(internal)?
        };
        Ok(found)
    };
    if !exists(desired)? {
        return Ok(desired.to_owned());
    }
    let (stem, ext) = match desired.rfind('.') {
        Some(dot) if dot > 0 => (&desired[..dot], &desired[dot..]),
        _ => (desired, ""),
    };
    for idx in 1..=999 {
        let candidate = format!("{stem} ({idx}){ext}");
        if !exists(&candidate)? {
            return Ok(candidate);
        }
    }
    Ok(format!("{stem}_{}{ext}", random::<4>()?))
}

fn node_json(
    db: &Connection,
    id: &str,
    me: &str,
    room_owner: bool,
) -> Result<Value> {
    db.query_row(
        "SELECT n.id, n.room, n.parent_id, n.name, n.is_dir, n.size, n.mime, n.sha256,
                n.uploader, COALESCE(a.name, ''), n.created, n.updated, n.deleted_at
         FROM room_drive_nodes n
         LEFT JOIN accounts a ON a.id = n.uploader
         WHERE n.id=?1",
        params![id],
        |r| {
            let uploader: String = r.get(8)?;
            let sha: Vec<u8> = r.get(7)?;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "room_id": r.get::<_, String>(1)?,
                "parent_id": r.get::<_, String>(2)?,
                "name": r.get::<_, String>(3)?,
                "is_dir": r.get::<_, i64>(4)? != 0,
                "size": r.get::<_, i64>(5)?,
                "mime": r.get::<_, String>(6)?,
                "sha256": hex_encode(&sha),
                "uploader_id": uploader,
                "uploader_name": r.get::<_, String>(9)?,
                "created": r.get::<_, i64>(10)?,
                "updated": r.get::<_, i64>(11)?,
                "deleted_at": r.get::<_, Option<i64>>(12)?,
                "can_modify": room_owner || uploader == me,
            }))
        },
    )
    .map_err(internal)
}

fn build_breadcrumbs(db: &Connection, room_id: &str, mut cur: String) -> Result<Vec<Value>> {
    let mut chain = Vec::new();
    let mut guard = 0;
    while !cur.is_empty() && guard < 32 {
        guard += 1;
        let row: Option<(String, String)> = db
            .query_row(
                "SELECT parent_id, name FROM room_drive_nodes WHERE id=?1 AND room=?2 AND is_dir=1",
                params![cur, room_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(internal)?;
        let Some((parent, name)) = row else { break };
        chain.push(json!({"id": cur, "name": name}));
        cur = parent;
    }
    chain.reverse();
    Ok(chain)
}

fn find_existing_blob_by_sha256(
    db: &Connection,
    digest: &[u8],
    use_gdrive: bool,
) -> Result<Option<String>> {
    if digest.len() != 32 {
        return Ok(None);
    }
    if use_gdrive {
        let from_att: Option<String> = db
            .query_row(
                "SELECT remote_ref FROM attachments WHERE sha256=?1 AND remote_ref LIKE 'gdrive:%' LIMIT 1",
                params![digest],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?;
        if from_att.is_some() {
            return Ok(from_att);
        }
        let from_drive: Option<String> = db
            .query_row(
                "SELECT remote_ref FROM room_drive_nodes WHERE sha256=?1 AND remote_ref LIKE 'gdrive:%' LIMIT 1",
                params![digest],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?;
        return Ok(from_drive);
    }
    let exists_local: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM attachments WHERE sha256=?1 AND remote_ref='')
             OR EXISTS(SELECT 1 FROM room_drive_nodes WHERE sha256=?1 AND remote_ref='' AND is_dir=0)",
            params![digest],
            |r| r.get(0),
        )
        .map_err(internal)?;
    Ok(exists_local.then(String::new))
}

/// Check whether a room is a 1-person personal private cloud drive room.
pub(super) fn is_private_drive_room(db: &Connection, room_id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM rooms r
            WHERE r.id=?1
              AND r.kind='meeting'
              AND (r.id LIKE 'drv_%' OR r.code LIKE 'priv_%')
              AND (SELECT COUNT(*) FROM members m WHERE m.room=r.id) <= 1
        )",
        params![room_id],
        |r| r.get(0),
    )
    .map_err(internal)
}

/// Merge any duplicate 1-person personal private drive rooms belonging to `owner`
/// into a single canonical room (preserving all files, uploads, attachments, and chat messages).
pub(super) fn consolidate_private_rooms_for_owner(
    db: &Connection,
    owner: &str,
) -> std::result::Result<Option<(String, String)>, rusqlite::Error> {
    let mut stmt = db.prepare(
        "SELECT r.id, COALESCE(NULLIF(TRIM(r.project), ''), '我的私密云盘'),
                (SELECT COUNT(*) FROM room_drive_nodes n WHERE n.room=r.id)
                + (SELECT COUNT(*) FROM posts p WHERE p.room=r.id) AS activity,
                r.rowid
         FROM rooms r
         WHERE r.kind='meeting'
           AND r.owner=?1
           AND (r.id LIKE 'drv_%' OR r.code LIKE 'priv_%')
           AND (SELECT COUNT(*) FROM members m WHERE m.room=r.id) <= 1
         ORDER BY activity DESC, r.rowid ASC",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map(params![owner], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let Some((primary_id, primary_name)) = rows.first().cloned() else {
        return Ok(None);
    };
    db.execute(
        "INSERT OR IGNORE INTO members(room, account) VALUES(?1, ?2)",
        params![primary_id, owner],
    )?;

    for (dup_id, _) in rows.iter().skip(1) {
        let has_agents: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE room=?1)",
            params![dup_id],
            |r| r.get(0),
        )?;
        if has_agents {
            continue;
        }
        // Re-unique top-level drive node names in `dup_id` before moving them into `primary_id`.
        let mut root_stmt = db.prepare(
            "SELECT id, name FROM room_drive_nodes WHERE room=?1 AND parent_id='' AND deleted_at IS NULL",
        )?;
        let root_nodes: Vec<(String, String)> = root_stmt
            .query_map(params![dup_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        drop(root_stmt);
        for (nid, orig_name) in root_nodes {
            let exists: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM room_drive_nodes WHERE room=?1 AND parent_id='' AND name=?2 COLLATE NOCASE AND deleted_at IS NULL)",
                params![primary_id, orig_name],
                |r| r.get(0),
            )?;
            if exists {
                let (stem, ext) = match orig_name.rfind('.') {
                    Some(dot) if dot > 0 => (&orig_name[..dot], &orig_name[dot..]),
                    _ => (orig_name.as_str(), ""),
                };
                for idx in 1..=999 {
                    let cand = format!("{stem} ({idx}){ext}");
                    let taken: bool = db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM room_drive_nodes WHERE room=?1 AND parent_id='' AND name=?2 COLLATE NOCASE AND deleted_at IS NULL)",
                        params![primary_id, cand],
                        |r| r.get(0),
                    )?;
                    if !taken {
                        db.execute(
                            "UPDATE room_drive_nodes SET name=?1 WHERE id=?2",
                            params![cand, nid],
                        )?;
                        break;
                    }
                }
            }
        }
        db.execute(
            "UPDATE room_drive_nodes SET room=?1 WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute(
            "UPDATE room_drive_uploads SET room=?1 WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute(
            "UPDATE attachments SET room=?1 WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute(
            "UPDATE posts SET room=?1 WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute(
            "UPDATE room_events SET room=?1 WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute(
            "INSERT OR IGNORE INTO room_pins(room, seq, pinned_by, pinned_at)
             SELECT ?1, seq, pinned_by, pinned_at FROM room_pins WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute("DELETE FROM room_pins WHERE room=?1", params![dup_id])?;
        db.execute(
            "INSERT OR IGNORE INTO post_reactions(room, seq, account, emoji, created)
             SELECT ?1, seq, account, emoji, created FROM post_reactions WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute("DELETE FROM post_reactions WHERE room=?1", params![dup_id])?;
        db.execute(
            "UPDATE forward_bundles SET room=?1 WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute(
            "UPDATE user_favorites SET room=?1 WHERE room=?2",
            params![primary_id, dup_id],
        )?;
        db.execute("DELETE FROM user_room_prefs WHERE room=?1", params![dup_id])?;
        db.execute("DELETE FROM invites WHERE room=?1", params![dup_id])?;
        db.execute("DELETE FROM members WHERE room=?1", params![dup_id])?;
        db.execute("DELETE FROM rooms WHERE id=?1", params![dup_id])?;
    }

    Ok(Some((primary_id, primary_name)))
}

/// Startup cleanup: consolidate duplicate personal private drive rooms across all accounts.
pub(super) fn consolidate_all_duplicate_private_rooms(db: &Connection) -> rusqlite::Result<()> {
    let mut stmt = db.prepare(
        "SELECT owner FROM rooms
         WHERE kind='meeting'
           AND (id LIKE 'drv_%' OR code LIKE 'priv_%')
         GROUP BY owner
         HAVING COUNT(*) > 1",
    )?;
    let owners: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);
    for owner in owners {
        let _ = consolidate_private_rooms_for_owner(db, &owner)?;
    }
    Ok(())
}

/// Get or create the caller's singleton 1-person personal private cloud drive room
/// (analogous to WeChat's File Transfer Assistant: strictly one per user).
pub(super) async fn create_private_room(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(req): Json<PrivateRoomReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _now| {
        security.check_rate("drive_private_room", me, 10, 60)?;
        if let Some((existing_id, existing_name)) =
            consolidate_private_rooms_for_owner(db, me).map_err(internal)?
        {
            return Ok(json!({
                "room_id": existing_id,
                "name": existing_name,
                "existing": true,
            }));
        }
        let title = {
            let trimmed = req.name.trim();
            if trimmed.is_empty() {
                "我的私密云盘".to_owned()
            } else {
                trimmed.chars().take(64).collect()
            }
        };
        let room_id = format!("drv_{}", random::<14>()?);
        let code = format!("priv_{}", random::<12>()?);
        db.execute(
            "INSERT INTO rooms(id, kind, owner, code, expires, project) VALUES(?1, 'meeting', ?2, ?3, 0, ?4)",
            params![room_id, me, code, title],
        )
        .map_err(internal)?;
        db.execute(
            "INSERT INTO members(room, account) VALUES(?1, ?2)",
            params![room_id, me],
        )
        .map_err(internal)?;
        Ok(json!({
            "room_id": room_id,
            "name": title,
            "existing": false,
        }))
    })
    .await
}

/// List folders and files in a room drive (with breadcrumbs, search, trash view, and usage summary).
pub(super) async fn list_nodes(
    State(db): State<Store>,
    Path(room_id): Path<String>,
    Query(q): Query<ListNodesQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _now| {
        if !member(db, &room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权访问该群云盘"));
        }
        let owner = is_room_owner(db, &room_id, me)?;
        let search = q.q.trim().to_owned();
        let mut nodes = Vec::new();

        if q.include_trash {
            let mut stmt = db
                .prepare(
                    "SELECT n.id, n.room, n.parent_id, n.name, n.is_dir, n.size, n.mime, n.sha256,
                            n.uploader, COALESCE(a.name, ''), n.created, n.updated, n.deleted_at
                     FROM room_drive_nodes n
                     LEFT JOIN accounts a ON a.id = n.uploader
                     WHERE n.room=?1 AND n.deleted_at IS NOT NULL
                     ORDER BY n.deleted_at DESC, n.is_dir DESC, n.name COLLATE NOCASE ASC
                     LIMIT 300",
                )
                .map_err(internal)?;
            let rows = stmt
                .query_map(params![room_id], |r| {
                    let uploader: String = r.get(8)?;
                    let sha: Vec<u8> = r.get(7)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "room_id": r.get::<_, String>(1)?,
                        "parent_id": r.get::<_, String>(2)?,
                        "name": r.get::<_, String>(3)?,
                        "is_dir": r.get::<_, i64>(4)? != 0,
                        "size": r.get::<_, i64>(5)?,
                        "mime": r.get::<_, String>(6)?,
                        "sha256": hex_encode(&sha),
                        "uploader_id": uploader,
                        "uploader_name": r.get::<_, String>(9)?,
                        "created": r.get::<_, i64>(10)?,
                        "updated": r.get::<_, i64>(11)?,
                        "deleted_at": r.get::<_, Option<i64>>(12)?,
                        "can_modify": owner || uploader == me,
                    }))
                })
                .map_err(internal)?;
            for item in rows {
                nodes.push(item.map_err(internal)?);
            }
        } else if !search.is_empty() {
            let like = format!("%{}%", search.replace('%', "\\%").replace('_', "\\_"));
            let mut stmt = db
                .prepare(
                    "SELECT n.id, n.room, n.parent_id, n.name, n.is_dir, n.size, n.mime, n.sha256,
                            n.uploader, COALESCE(a.name, ''), n.created, n.updated, n.deleted_at
                     FROM room_drive_nodes n
                     LEFT JOIN accounts a ON a.id = n.uploader
                     WHERE n.room=?1 AND n.deleted_at IS NULL AND n.name LIKE ?2 ESCAPE '\\' COLLATE NOCASE
                     ORDER BY n.is_dir DESC, n.updated DESC
                     LIMIT 300",
                )
                .map_err(internal)?;
            let rows = stmt
                .query_map(params![room_id, like], |r| {
                    let uploader: String = r.get(8)?;
                    let sha: Vec<u8> = r.get(7)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "room_id": r.get::<_, String>(1)?,
                        "parent_id": r.get::<_, String>(2)?,
                        "name": r.get::<_, String>(3)?,
                        "is_dir": r.get::<_, i64>(4)? != 0,
                        "size": r.get::<_, i64>(5)?,
                        "mime": r.get::<_, String>(6)?,
                        "sha256": hex_encode(&sha),
                        "uploader_id": uploader,
                        "uploader_name": r.get::<_, String>(9)?,
                        "created": r.get::<_, i64>(10)?,
                        "updated": r.get::<_, i64>(11)?,
                        "deleted_at": r.get::<_, Option<i64>>(12)?,
                        "can_modify": owner || uploader == me,
                    }))
                })
                .map_err(internal)?;
            for item in rows {
                nodes.push(item.map_err(internal)?);
            }
        } else {
            let mut stmt = db
                .prepare(
                    "SELECT n.id, n.room, n.parent_id, n.name, n.is_dir, n.size, n.mime, n.sha256,
                            n.uploader, COALESCE(a.name, ''), n.created, n.updated, n.deleted_at
                     FROM room_drive_nodes n
                     LEFT JOIN accounts a ON a.id = n.uploader
                     WHERE n.room=?1 AND n.parent_id=?2 AND n.deleted_at IS NULL
                     ORDER BY n.is_dir DESC, n.name COLLATE NOCASE ASC
                     LIMIT 500",
                )
                .map_err(internal)?;
            let rows = stmt
                .query_map(params![room_id, q.parent_id], |r| {
                    let uploader: String = r.get(8)?;
                    let sha: Vec<u8> = r.get(7)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "room_id": r.get::<_, String>(1)?,
                        "parent_id": r.get::<_, String>(2)?,
                        "name": r.get::<_, String>(3)?,
                        "is_dir": r.get::<_, i64>(4)? != 0,
                        "size": r.get::<_, i64>(5)?,
                        "mime": r.get::<_, String>(6)?,
                        "sha256": hex_encode(&sha),
                        "uploader_id": uploader,
                        "uploader_name": r.get::<_, String>(9)?,
                        "created": r.get::<_, i64>(10)?,
                        "updated": r.get::<_, i64>(11)?,
                        "deleted_at": r.get::<_, Option<i64>>(12)?,
                        "can_modify": owner || uploader == me,
                    }))
                })
                .map_err(internal)?;
            for item in rows {
                nodes.push(item.map_err(internal)?);
            }
        }

        let (total_bytes, file_count, folder_count): (i64, i64, i64) = db
            .query_row(
                "SELECT COALESCE(SUM(CASE WHEN is_dir=0 THEN size ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN is_dir=0 THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN is_dir=1 THEN 1 ELSE 0 END), 0)
                 FROM room_drive_nodes
                 WHERE room=?1 AND deleted_at IS NULL",
                params![room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(internal)?;
        let breadcrumbs = if q.include_trash {
            Vec::new()
        } else {
            build_breadcrumbs(db, &room_id, q.parent_id)?
        };
        Ok(json!({
            "room_id": room_id,
            "breadcrumbs": breadcrumbs,
            "nodes": nodes,
            "total_bytes": total_bytes,
            "file_count": file_count,
            "folder_count": folder_count,
        }))
    })
    .await
}

pub(super) async fn mkdir(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<MkdirReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权操作该群云盘"));
        }
        verify_parent_dir(db, &req.room_id, &req.parent_id)?;
        let name = clean_folder_name(&req.name)?;
        let unique = resolve_unique_name(db, &req.room_id, &req.parent_id, &name, None)?;
        let id = format!("dir_{}", random::<14>()?);
        db.execute(
            "INSERT INTO room_drive_nodes(id, room, parent_id, name, is_dir, size, mime, sha256, remote_ref, uploader, created, updated)
             VALUES(?1, ?2, ?3, ?4, 1, 0, '', X'', '', ?5, ?6, ?6)",
            params![id, req.room_id, req.parent_id, unique, me, now],
        )
        .map_err(internal)?;
        let owner = is_room_owner(db, &req.room_id, me)?;
        Ok(json!({ "node": node_json(db, &id, me, owner)? }))
    })
    .await
}

pub(super) async fn rename(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<RenameReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权操作该群云盘"));
        }
        let (parent_id, is_dir, uploader): (String, i64, String) = db
            .query_row(
                "SELECT parent_id, is_dir, uploader FROM room_drive_nodes WHERE id=?1 AND room=?2 AND deleted_at IS NULL",
                params![req.node_id, req.room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "文件或文件夹不存在"))?;
        let owner = is_room_owner(db, &req.room_id, me)?;
        if !owner && uploader != me {
            return Err(error(StatusCode::FORBIDDEN, "仅上传者或群主可重命名"));
        }
        let cleaned = if is_dir != 0 {
            clean_folder_name(&req.name)?
        } else {
            sanitize_filename(&req.name)
        };
        let unique = resolve_unique_name(db, &req.room_id, &parent_id, &cleaned, Some(&req.node_id))?;
        db.execute(
            "UPDATE room_drive_nodes SET name=?1, updated=?2 WHERE id=?3",
            params![unique, now, req.node_id],
        )
        .map_err(internal)?;
        Ok(json!({ "node": node_json(db, &req.node_id, me, owner)? }))
    })
    .await
}

pub(super) async fn move_node(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<MoveReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权操作该群云盘"));
        }
        let (name, is_dir, uploader): (String, i64, String) = db
            .query_row(
                "SELECT name, is_dir, uploader FROM room_drive_nodes WHERE id=?1 AND room=?2 AND deleted_at IS NULL",
                params![req.node_id, req.room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "文件或文件夹不存在"))?;
        let owner = is_room_owner(db, &req.room_id, me)?;
        if !owner && uploader != me {
            return Err(error(StatusCode::FORBIDDEN, "仅上传者或群主可移动"));
        }
        verify_parent_dir(db, &req.room_id, &req.target_parent_id)?;
        if is_dir != 0 {
            // Prevent moving a folder into itself or one of its own descendants.
            let mut cur = req.target_parent_id.clone();
            let mut hops = 0;
            while !cur.is_empty() && hops < 64 {
                if cur == req.node_id {
                    return Err(error(StatusCode::BAD_REQUEST, "不能将文件夹移动到自身子目录"));
                }
                hops += 1;
                cur = db
                    .query_row(
                        "SELECT parent_id FROM room_drive_nodes WHERE id=?1 AND room=?2",
                        params![cur, req.room_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(internal)?
                    .unwrap_or_default();
            }
        }
        let unique = resolve_unique_name(
            db,
            &req.room_id,
            &req.target_parent_id,
            &name,
            Some(&req.node_id),
        )?;
        db.execute(
            "UPDATE room_drive_nodes SET parent_id=?1, name=?2, updated=?3 WHERE id=?4",
            params![req.target_parent_id, unique, now, req.node_id],
        )
        .map_err(internal)?;
        Ok(json!({ "node": node_json(db, &req.node_id, me, owner)? }))
    })
    .await
}

fn collect_descendant_ids(db: &Connection, room_id: &str, root_id: &str) -> Result<Vec<String>> {
    let mut result = vec![root_id.to_owned()];
    let mut frontier = vec![root_id.to_owned()];
    while let Some(cur) = frontier.pop() {
        let mut stmt = db
            .prepare("SELECT id FROM room_drive_nodes WHERE room=?1 AND parent_id=?2")
            .map_err(internal)?;
        let children: Vec<String> = stmt
            .query_map(params![room_id, cur], |r| r.get(0))
            .map_err(internal)?
            .collect::<rusqlite::Result<_>>()
            .map_err(internal)?;
        for child in children {
            result.push(child.clone());
            frontier.push(child);
        }
    }
    Ok(result)
}

pub(super) async fn delete_node(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<DeleteReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权操作该群云盘"));
        }
        let uploader: String = db
            .query_row(
                "SELECT uploader FROM room_drive_nodes WHERE id=?1 AND room=?2",
                params![req.node_id, req.room_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "文件或文件夹不存在"))?;
        let owner = is_room_owner(db, &req.room_id, me)?;
        if !owner && uploader != me {
            return Err(error(StatusCode::FORBIDDEN, "仅上传者或群主可删除"));
        }
        let ids = collect_descendant_ids(db, &req.room_id, &req.node_id)?;
        if req.permanent {
            for id in &ids {
                db.execute("DELETE FROM room_drive_nodes WHERE id=?1", params![id])
                    .map_err(internal)?;
            }
        } else {
            for id in &ids {
                db.execute(
                    "UPDATE room_drive_nodes SET deleted_at=?1, updated=?1 WHERE id=?2 AND deleted_at IS NULL",
                    params![now, id],
                )
                .map_err(internal)?;
            }
        }
        Ok(json!({ "ok": true, "affected": ids.len() }))
    })
    .await
}

/// Delete matching cloud drive file node(s) when a chat message attachment is deleted
/// (and in a 1-person personal private drive room, also remove the chat post on the server).
pub(super) async fn delete_by_attachment(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<DeleteByAttachmentReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权操作该群云盘"));
        }
        let owner = is_room_owner(db, &req.room_id, me)?;
        let is_priv = is_private_drive_room(db, &req.room_id)?;

        // Resolve attachment_id either from request or from the target post body.
        let mut att_id = req.attachment_id.trim().to_owned();
        if att_id.is_empty()
            && let Some(seq) = req.seq
            && let Some(body) = db
                .query_row(
                    "SELECT body FROM posts WHERE seq=?1 AND room=?2",
                    params![seq, req.room_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(internal)?
            && let Ok(v) = serde_json::from_str::<Value>(&body)
            && let Some(id) = v["id"].as_str()
        {
            att_id = id.to_owned();
        }

        let mut deleted_nodes = 0usize;
        if !att_id.is_empty()
            && let Some((sha, name, size)) = db
                .query_row(
                    "SELECT sha256, name, size FROM attachments WHERE id=?1 AND room=?2",
                    params![att_id, req.room_id],
                    |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
                )
                .optional()
                .map_err(internal)?
        {
            // Prefer exact (sha256 + name) match inside the room; fall back to (sha256 + size)
            // if the file was renamed or deduplicated with a ` (1)` suffix.
            let mut candidates: Vec<(String, String)> = {
                let mut stmt = db
                    .prepare(
                        "SELECT id, uploader FROM room_drive_nodes
                         WHERE room=?1 AND is_dir=0 AND deleted_at IS NULL
                           AND sha256=?2 AND name=?3 COLLATE NOCASE",
                    )
                    .map_err(internal)?;
                stmt.query_map(params![req.room_id, sha, name], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .map_err(internal)?
                .collect::<rusqlite::Result<_>>()
                .map_err(internal)?
            };
            if candidates.is_empty() {
                let mut stmt = db
                    .prepare(
                        "SELECT id, uploader FROM room_drive_nodes
                         WHERE room=?1 AND is_dir=0 AND deleted_at IS NULL
                           AND sha256=?2 AND size=?3",
                    )
                    .map_err(internal)?;
                candidates = stmt
                    .query_map(params![req.room_id, sha, size], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })
                    .map_err(internal)?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(internal)?;
            }
            for (node_id, uploader) in candidates {
                if !owner && uploader != me {
                    continue;
                }
                if req.permanent {
                    db.execute("DELETE FROM room_drive_nodes WHERE id=?1", params![node_id])
                        .map_err(internal)?;
                } else {
                    db.execute(
                        "UPDATE room_drive_nodes SET deleted_at=?1, updated=?1 WHERE id=?2 AND deleted_at IS NULL",
                        params![now, node_id],
                    )
                    .map_err(internal)?;
                }
                deleted_nodes += 1;
            }
        }

        // In a 1-person private drive room, also remove the chat post itself on the server
        // so deleting it stays consistent across devices and restarts.
        let mut deleted_post = false;
        if is_priv && let Some(seq) = req.seq {
            let sender_ok: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM posts WHERE seq=?1 AND room=?2 AND sender=?3)",
                    params![seq, req.room_id, me],
                    |r| r.get(0),
                )
                .map_err(internal)?;
            if sender_ok {
                db.execute(
                    "DELETE FROM room_pins WHERE room=?1 AND seq=?2",
                    params![req.room_id, seq],
                )
                .map_err(internal)?;
                db.execute(
                    "DELETE FROM post_reactions WHERE room=?1 AND seq=?2",
                    params![req.room_id, seq],
                )
                .map_err(internal)?;
                let n = db
                    .execute(
                        "DELETE FROM posts WHERE seq=?1 AND room=?2",
                        params![seq, req.room_id],
                    )
                    .map_err(internal)?;
                deleted_post = n > 0;
            }
        }

        Ok(json!({
            "ok": true,
            "deleted_drive_nodes": deleted_nodes,
            "deleted_post": deleted_post,
        }))
    })
    .await
}

pub(super) async fn restore_node(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<RestoreReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权操作该群云盘"));
        }
        let (parent_id, name, uploader): (String, String, String) = db
            .query_row(
                "SELECT parent_id, name, uploader FROM room_drive_nodes WHERE id=?1 AND room=?2 AND deleted_at IS NOT NULL",
                params![req.node_id, req.room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "回收站中未找到该项目"))?;
        let owner = is_room_owner(db, &req.room_id, me)?;
        if !owner && uploader != me {
            return Err(error(StatusCode::FORBIDDEN, "仅上传者或群主可还原"));
        }
        let target_parent = if verify_parent_dir(db, &req.room_id, &parent_id).is_ok() {
            parent_id
        } else {
            String::new()
        };
        let unique = resolve_unique_name(db, &req.room_id, &target_parent, &name, Some(&req.node_id))?;
        let ids = collect_descendant_ids(db, &req.room_id, &req.node_id)?;
        db.execute(
            "UPDATE room_drive_nodes SET parent_id=?1, name=?2, deleted_at=NULL, updated=?3 WHERE id=?4",
            params![target_parent, unique, now, req.node_id],
        )
        .map_err(internal)?;
        for id in ids.iter().skip(1) {
            db.execute(
                "UPDATE room_drive_nodes SET deleted_at=NULL, updated=?1 WHERE id=?2",
                params![now, id],
            )
            .map_err(internal)?;
        }
        Ok(json!({ "node": node_json(db, &req.node_id, me, owner)? }))
    })
    .await
}

/// Zero-copy instant save of a chat attachment into the same room's cloud drive.
pub(super) async fn save_attachment(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<SaveAttachmentReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权操作该群云盘"));
        }
        verify_parent_dir(db, &req.room_id, &req.parent_id)?;
        let (att_room, att_name, mime, size, sha, remote_ref): (String, String, String, i64, Vec<u8>, String) = db
            .query_row(
                "SELECT room, name, mime, size, sha256, remote_ref FROM attachments WHERE id=?1",
                params![req.attachment_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "附件不存在"))?;
        if att_room != req.room_id && !member(db, &att_room, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权转存该附件"));
        }
        let desired = if req.name.trim().is_empty() {
            att_name
        } else {
            sanitize_filename(&req.name)
        };
        let unique = resolve_unique_name(db, &req.room_id, &req.parent_id, &desired, None)?;
        let node_id = format!("fil_{}", random::<14>()?);
        db.execute(
            "INSERT INTO room_drive_nodes(id, room, parent_id, name, is_dir, size, mime, sha256, remote_ref, uploader, created, updated)
             VALUES(?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![node_id, req.room_id, req.parent_id, unique, size, mime, sha, remote_ref, me, now],
        )
        .map_err(internal)?;
        let owner = is_room_owner(db, &req.room_id, me)?;
        Ok(json!({ "node": node_json(db, &node_id, me, owner)? }))
    })
    .await
}

/// Zero-copy share of a drive file into the same room's chat timeline.
pub(super) async fn share_to_chat(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(req): Json<ShareToChatReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &req.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权访问该群云盘"));
        }
        let (name, is_dir, size, mime, sha, remote_ref): (String, i64, i64, String, Vec<u8>, String) = db
            .query_row(
                "SELECT name, is_dir, size, mime, sha256, remote_ref FROM room_drive_nodes
                 WHERE id=?1 AND room=?2 AND deleted_at IS NULL",
                params![req.node_id, req.room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "云盘文件不存在"))?;
        if is_dir != 0 {
            return Err(error(StatusCode::BAD_REQUEST, "暂不支持直接分享整个文件夹到聊天"));
        }
        let is_image = mime.starts_with("image/");
        let att_id = format!("att_{}", random::<18>()?);
        db.execute(
            "INSERT INTO attachments(id, room, uploader, name, mime, size, is_image, sha256, created, remote_ref)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![att_id, req.room_id, me, name, mime, size, is_image, sha, now, remote_ref],
        )
        .map_err(internal)?;
        let kind = if is_image {
            "image"
        } else if mime.starts_with("video/") {
            "video"
        } else if mime.starts_with("audio/") {
            "audio"
        } else {
            "file"
        };
        let body = json!({
            "id": att_id,
            "name": name,
            "mime": mime,
            "size": size,
            "is_image": is_image,
        })
        .to_string();
        let client_id = format!("drv_share_{}", random::<10>()?);
        db.execute(
            "INSERT INTO posts(room, sender, client_id, kind, body, created) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![req.room_id, me, client_id, kind, body, now],
        )
        .map_err(internal)?;
        let seq = db.last_insert_rowid();
        Ok(json!({
            "ok": true,
            "seq": seq,
            "attachment_id": att_id,
            "kind": kind,
        }))
    })
    .await
}

/// Initialize a chunked resumable upload (8 MiB chunks, zero-disk on Google Drive)
/// or instant-upload (`秒传`) when an identical SHA-256 blob already exists.
pub(super) async fn init_upload(
    State(db): State<Store>,
    Extension(blobs): Extension<BlobStore>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(req): Json<InitUploadReq>,
) -> Result<Json<Value>> {
    let token = auth::bearer(&headers)?;
    let filename = sanitize_filename(&req.name);
    let mime = if req.mime.trim().is_empty() {
        mime_guess::from_path(&filename)
            .first_or_octet_stream()
            .essence_str()
            .to_owned()
    } else {
        req.mime.trim().chars().take(128).collect()
    };
    if req.total_size == 0 {
        return Err(error(StatusCode::BAD_REQUEST, "文件为空"));
    }
    let use_gdrive = blobs.gdrive().is_some();
    let max_size = if use_gdrive {
        MAX_GDRIVE_FILE_BYTES
    } else {
        blobs.local_quota_bytes()
    };
    if req.total_size > max_size {
        return Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "文件超出当前云盘单文件大小限制",
        ));
    }

    let sha_hint_bytes = parse_sha256_hex(&req.sha256);
    let room_id = req.room_id.clone();
    let parent_id = req.parent_id.clone();
    let filename_c = filename.clone();
    let mime_c = mime.clone();
    let sha_hint_c = sha_hint_bytes.clone();
    let sha_hint_str = req.sha256.trim().to_ascii_lowercase();
    let sha_hint_lookup = sha_hint_str.clone();
    let total_size = req.total_size;

    // Step 1: Validate session, room membership, parent folder, check SHA-256 instant-upload,
    // and look up any existing unfinished resumable upload session for the same file.
    let db_pre = db.clone();
    let precheck = tokio::task::spawn_blocking(move || {
        let mut conn = db_pre.lock().map_err(internal)?;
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
        security.check_rate("drive_upload_init", &me, 60, 60)?;
        if !member(&tx, &room_id, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权上传到该群云盘"));
        }
        verify_parent_dir(&tx, &room_id, &parent_id)?;

        // Instant upload (SHA-256 dedup): zero bytes uploaded!
        if let Some(digest) = &sha_hint_c
            && let Some(remote_ref) = find_existing_blob_by_sha256(&tx, digest, use_gdrive)?
        {
            let unique = resolve_unique_name(&tx, &room_id, &parent_id, &filename_c, None)?;
            let node_id = format!("fil_{}", random::<14>()?);
            tx.execute(
                "INSERT INTO room_drive_nodes(id, room, parent_id, name, is_dir, size, mime, sha256, remote_ref, uploader, created, updated)
                 VALUES(?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
                params![
                    node_id,
                    room_id,
                    parent_id,
                    unique,
                    total_size as i64,
                    mime_c,
                    digest,
                    remote_ref,
                    me,
                    now
                ],
            )
            .map_err(internal)?;
            let owner = is_room_owner(&tx, &room_id, &me)?;
            let node = node_json(&tx, &node_id, &me, owner)?;
            tx.commit().map_err(internal)?;
            return Ok::<_, Error>((me, Some(node), None));
        }

        // Look up an existing unfinished upload session for the same (room, uploader, sha256, total_size)
        // to support true cross-retry / cross-restart resumable uploads.
        let resumable: Option<(String, i64, i64, String, String)> = if sha_hint_c.is_some() {
            tx.query_row(
                "SELECT id, uploaded_bytes, chunk_size, gdrive_session_uri, temp_path
                 FROM room_drive_uploads
                 WHERE room=?1 AND uploader=?2 AND sha256_hint=?3 AND total_size=?4
                   AND uploaded_bytes >= 0 AND uploaded_bytes < total_size
                 ORDER BY updated DESC
                 LIMIT 1",
                params![room_id, me, sha_hint_lookup, total_size as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(internal)?
        } else {
            None
        };

        tx.commit().map_err(internal)?;
        Ok((me, None, resumable))
    })
    .await
    .map_err(internal)??;

    let (me, instant_node, resumable_candidate) = precheck;
    if let Some(node) = instant_node {
        return Ok(Json(json!({
            "instant": true,
            "node": node,
        })));
    }

    // Step 1.5: Verify and reuse existing resumable upload session if its backing storage is intact.
    if let Some((old_id, old_uploaded_i64, old_chunk_size, old_gdrive_uri, old_temp_path)) =
        resumable_candidate
    {
        let old_uploaded = old_uploaded_i64.max(0) as u64;
        let confirmed_offset: Option<u64> = if let Some(gdrive) = blobs.gdrive() {
            if !old_gdrive_uri.is_empty() {
                gdrive
                    .query_resumable_offset(&old_gdrive_uri, total_size)
                    .await
            } else {
                None
            }
        } else if old_gdrive_uri.is_empty() && !old_temp_path.is_empty() {
            let p = PathBuf::from(&old_temp_path);
            match tokio::fs::metadata(&p).await {
                Ok(m) if m.is_file() && m.len() >= old_uploaded && old_uploaded < total_size => {
                    if m.len() > old_uploaded {
                        // Trim any partial uncommitted chunk tail so the file matches exact `old_uploaded`.
                        if let Ok(f) = tokio::fs::OpenOptions::new().write(true).open(&p).await {
                            let _ = f.set_len(old_uploaded).await;
                        }
                    }
                    Some(old_uploaded)
                }
                _ => {
                    let _ = tokio::fs::remove_file(&p).await;
                    None
                }
            }
        } else {
            None
        };

        if let Some(resume_offset) = confirmed_offset {
            let db_upd = db.clone();
            let old_id_u = old_id.clone();
            let parent_u = req.parent_id.clone();
            let name_u = filename.clone();
            let mime_u = mime.clone();
            tokio::task::spawn_blocking(move || {
                let conn = db_upd.lock().map_err(internal)?;
                let now = chrono::Utc::now().timestamp_millis();
                conn.execute(
                    "UPDATE room_drive_uploads
                     SET uploaded_bytes=?1, parent_id=?2, name=?3, mime=?4, updated=?5
                     WHERE id=?6",
                    params![resume_offset as i64, parent_u, name_u, mime_u, now, old_id_u],
                )
                .map_err(internal)?;
                Ok::<_, Error>(())
            })
            .await
            .map_err(internal)??;

            return Ok(Json(json!({
                "instant": false,
                "resumed": resume_offset > 0,
                "upload_id": old_id,
                "chunk_size": old_chunk_size.max(256 * 1024),
                "uploaded_bytes": resume_offset,
            })));
        } else {
            // Stale or expired backing session: discard so we create a clean new one below.
            let db_del = db.clone();
            let old_id_d = old_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(conn) = db_del.lock() {
                    let _ = conn.execute("DELETE FROM room_drive_uploads WHERE id=?1", params![old_id_d]);
                }
            })
            .await;
        }
    }

    // Step 2: Prepare backend session (zero-disk Google Drive Resumable Upload or local staging file).
    let upload_id = format!("dup_{}", random::<16>()?);
    let drive_name = if sha_hint_bytes.is_some() {
        sha_hint_str.clone()
    } else {
        format!("{upload_id}_{filename}")
    };
    let (gdrive_uri, temp_path_str) = if let Some(gdrive) = blobs.gdrive() {
        let uri = gdrive
            .initiate_resumable_upload(&drive_name, total_size)
            .await?;
        (uri, String::new())
    } else {
        let tmp_dir = blobs.root().join("drive-tmp");
        tokio::fs::create_dir_all(&tmp_dir)
            .await
            .map_err(internal)?;
        let tmp = tmp_dir.join(format!("{upload_id}.part"));
        tokio::fs::File::create(&tmp).await.map_err(internal)?;
        (String::new(), tmp.to_string_lossy().into_owned())
    };

    let upload_id_c = upload_id.clone();
    let room_id_c = req.room_id;
    let parent_id_c = req.parent_id;
    tokio::task::spawn_blocking(move || {
        let mut conn = db.lock().map_err(internal)?;
        let tx = conn.transaction().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        tx.execute(
            "INSERT INTO room_drive_uploads(id, room, parent_id, name, mime, total_size, uploaded_bytes, chunk_size, uploader, gdrive_session_uri, temp_path, sha256_hint, created, updated)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
            params![
                upload_id_c,
                room_id_c,
                parent_id_c,
                filename,
                mime,
                total_size as i64,
                DRIVE_CHUNK_SIZE as i64,
                me,
                gdrive_uri,
                temp_path_str,
                sha_hint_str,
                now
            ],
        )
        .map_err(internal)?;
        tx.commit().map_err(internal)?;
        Ok::<_, Error>(())
    })
    .await
    .map_err(internal)??;

    Ok(Json(json!({
        "instant": false,
        "upload_id": upload_id,
        "chunk_size": DRIVE_CHUNK_SIZE,
        "uploaded_bytes": 0,
    })))
}

/// Query resumable upload progress so interrupted clients can continue from `uploaded_bytes`.
pub(super) async fn upload_status(
    State(db): State<Store>,
    Path(upload_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _now| {
        let (room, total, uploaded, chunk_size, uploader): (String, i64, i64, i64, String) = db
            .query_row(
                "SELECT room, total_size, uploaded_bytes, chunk_size, uploader FROM room_drive_uploads WHERE id=?1",
                params![upload_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "上传任务不存在或已完成"))?;
        if uploader != me || !member(db, &room, me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权查询该上传任务"));
        }
        Ok(json!({
            "upload_id": upload_id,
            "total_size": total,
            "uploaded_bytes": uploaded,
            "chunk_size": chunk_size,
        }))
    })
    .await
}

/// Upload one sequential chunk (up to 8 MiB). Relays directly to Google Drive without VPS disk writes.
pub(super) async fn upload_chunk(
    State(db): State<Store>,
    Extension(blobs): Extension<BlobStore>,
    Path(upload_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    let token = auth::bearer(&headers)?;
    let offset = headers
        .get("x-hub-offset")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .ok_or_else(|| error(StatusCode::BAD_REQUEST, "缺少有效的 X-Hub-Offset 头"))?;
    let chunk_len = body.len() as u64;
    if chunk_len == 0 || chunk_len > DRIVE_CHUNK_SIZE {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "分片大小必须在 1 字节至 8 MiB 之间",
        ));
    }

    let uid_c = upload_id.clone();
    let db_meta = db.clone();
    let meta = tokio::task::spawn_blocking(move || {
        let conn = db_meta.lock().map_err(internal)?;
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
        let row: (String, String, String, String, i64, i64, String, String, String, String) = conn
            .query_row(
                "SELECT room, parent_id, name, mime, total_size, uploaded_bytes, uploader, gdrive_session_uri, temp_path, sha256_hint
                 FROM room_drive_uploads WHERE id=?1",
                params![uid_c],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                    ))
                },
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "上传任务不存在或已过期"))?;
        if row.6 != me || !member(&conn, &row.0, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权写入该上传任务"));
        }
        Ok::<_, Error>((me, row))
    })
    .await
    .map_err(internal)??;

    let (me, (room_id, parent_id, name, mime, total_i64, uploaded_i64, _uploader, gdrive_uri, temp_path_str, sha_hint)) = meta;
    let total_size = total_i64.max(0) as u64;
    let expected_offset = uploaded_i64.max(0) as u64;
    if offset != expected_offset {
        return Err(error(
            StatusCode::CONFLICT,
            &format!("分片偏移不匹配：期望 {expected_offset}，收到 {offset}"),
        ));
    }
    let next_offset = offset.saturating_add(chunk_len);
    if next_offset > total_size {
        return Err(error(StatusCode::BAD_REQUEST, "分片超出声明的文件总大小"));
    }

    let is_final = next_offset == total_size;
    let mut final_remote_ref = String::new();
    let mut final_digest: Vec<u8> = parse_sha256_hex(&sha_hint).unwrap_or_default();

    if !gdrive_uri.is_empty() {
        let gdrive = blobs.gdrive().ok_or_else(|| {
            error(StatusCode::SERVICE_UNAVAILABLE, "Google Drive 后端未启用")
        })?;
        // Non-final chunks on Google Drive MUST be multiples of 256 KiB.
        if !is_final && (chunk_len % (256 * 1024) != 0) {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "非末尾分片长度必须是 256 KiB 的整数倍",
            ));
        }
        let maybe_ref = gdrive
            .upload_resumable_chunk(&gdrive_uri, body.to_vec(), offset, total_size)
            .await?;
        if is_final {
            final_remote_ref = maybe_ref.ok_or_else(|| {
                error(StatusCode::BAD_GATEWAY, "云端未返回最终文件编号")
            })?;
        }
    } else {
        let tmp_path = PathBuf::from(&temp_path_str);
        let mut f = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .open(&tmp_path)
            .await
            .map_err(internal)?;
        // Truncate/seek to the exact committed `offset` so retrying a half-written chunk is 100% idempotent.
        f.set_len(offset).await.map_err(internal)?;
        f.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(internal)?;
        f.write_all(&body).await.map_err(internal)?;
        f.flush().await.map_err(internal)?;
        drop(f);

        if is_final {
            // Compute SHA-256 streaming from disk and commit into content-addressed local store.
            let tmp_hash = tmp_path.clone();
            let digest = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
                use std::io::Read;
                let mut f = std::fs::File::open(&tmp_hash)?;
                let mut hasher = Sha256::new();
                let mut buf = [0u8; 64 * 1024];
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                }
                Ok(hasher.finalize().to_vec())
            })
            .await
            .map_err(internal)?
            .map_err(internal)?;
            if !final_digest.is_empty() && final_digest != digest {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                let db_del = db.clone();
                let uid_del = upload_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(conn) = db_del.lock() {
                        let _ = conn.execute("DELETE FROM room_drive_uploads WHERE id=?1", params![uid_del]);
                    }
                })
                .await;
                return Err(error(
                    StatusCode::CONFLICT,
                    "文件校验不一致（源文件可能在续传期间发生变化），请重新上传",
                ));
            }
            let sha_hex = hex_encode(&digest);
            final_digest = digest;
            let sha_dir = blobs.sha256_dir();
            let target = blobs.sha256_path(&sha_hex);
            if tokio::fs::metadata(&target).await.is_ok() {
                let _ = tokio::fs::remove_file(&tmp_path).await;
            } else {
                tokio::fs::create_dir_all(&sha_dir).await.map_err(internal)?;
                tokio::fs::rename(&tmp_path, &target)
                    .await
                    .map_err(internal)?;
            }
        }
    }

    if !is_final {
        let uid_u = upload_id.clone();
        tokio::task::spawn_blocking(move || {
            let conn = db.lock().map_err(internal)?;
            let now = chrono::Utc::now().timestamp_millis();
            conn.execute(
                "UPDATE room_drive_uploads SET uploaded_bytes=?1, updated=?2 WHERE id=?3",
                params![next_offset as i64, now, uid_u],
            )
            .map_err(internal)?;
            Ok::<_, Error>(())
        })
        .await
        .map_err(internal)??;
        return Ok(Json(json!({
            "upload_id": upload_id,
            "uploaded_bytes": next_offset,
            "total_size": total_size,
            "completed": false,
        })));
    }

    // Finalize: insert room_drive_nodes row and remove upload session.
    let node_id = format!("fil_{}", random::<14>()?);
    let node_id_c = node_id.clone();
    let node_val = tokio::task::spawn_blocking(move || {
        let mut conn = db.lock().map_err(internal)?;
        let tx = conn.transaction().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        let unique = resolve_unique_name(&tx, &room_id, &parent_id, &name, None)?;
        tx.execute(
            "INSERT INTO room_drive_nodes(id, room, parent_id, name, is_dir, size, mime, sha256, remote_ref, uploader, created, updated)
             VALUES(?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![
                node_id_c,
                room_id,
                parent_id,
                unique,
                total_size as i64,
                mime,
                final_digest,
                final_remote_ref,
                me,
                now
            ],
        )
        .map_err(internal)?;
        tx.execute("DELETE FROM room_drive_uploads WHERE id=?1", params![upload_id])
            .map_err(internal)?;
        let owner = is_room_owner(&tx, &room_id, &me)?;
        let val = node_json(&tx, &node_id_c, &me, owner)?;
        tx.commit().map_err(internal)?;
        Ok::<_, Error>(val)
    })
    .await
    .map_err(internal)??;

    Ok(Json(json!({
        "uploaded_bytes": total_size,
        "total_size": total_size,
        "completed": true,
        "node": node_val,
    })))
}

/// Stream-download a room drive file (with HTTP `Range: bytes=...` / `206 Partial Content` support).
pub(super) async fn download_file(
    State(db): State<Store>,
    Extension(blobs): Extension<BlobStore>,
    Path(node_id): Path<String>,
    headers: HeaderMap,
) -> std::result::Result<axum::response::Response, Error> {
    let token = auth::bearer(&headers)?;
    let range_hdr = headers
        .get(axum::http::header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let nid_c = node_id.clone();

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

        let (room, name, is_dir, mime, size, sha, remote_ref): (String, String, i64, String, i64, Vec<u8>, String) = conn
            .query_row(
                "SELECT room, name, is_dir, mime, size, sha256, remote_ref FROM room_drive_nodes WHERE id=?1 AND deleted_at IS NULL",
                params![nid_c],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "云盘文件不存在或已删除"))?;
        if is_dir != 0 {
            return Err(error(StatusCode::BAD_REQUEST, "无法直接下载文件夹"));
        }
        if !member(&conn, &room, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权访问该云盘文件"));
        }
        let _ = GDRIVE_REF_PREFIX;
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
        None,
        range_hdr.as_deref(),
    )
    .await
}
