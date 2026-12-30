//! Phase 2 Hub messaging actions (`forward-v1`, `pins-v1`, `reactions-v1`, `favorites-v1`, `room-prefs-v1`):
//! - Individual & bundled (merged) forwarding with zero-duplicate cross-room attachment cloning
//! - Room message pins (`room_pins`) with incremental `room_events`
//! - Emoji reactions (`post_reactions`) with incremental `room_events`
//! - Personal favorites (`user_favorites`)
//! - Multi-device room preferences (`user_room_prefs`: read_seq, pinned, muted)

use super::{
    Error, Result, Store, auth, contacts, error, internal, member, random, run,
    security::HubSecurity,
};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

const MAX_FORWARD_ITEMS: usize = 80;
const MAX_FORWARD_TARGETS: usize = 16;
const MAX_FORWARD_NESTING_DEPTH: usize = 3;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ForwardInput {
    /// "individual" | "merged"
    mode: String,
    source_room_id: String,
    seqs: Vec<i64>,
    target_room_ids: Vec<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PinInput {
    room_id: String,
    seq: i64,
    pinned: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReactInput {
    room_id: String,
    seq: i64,
    emoji: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FavoriteAddInput {
    room_id: String,
    seq: i64,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FavoriteRemoveInput {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RoomPrefsInput {
    room_id: String,
    #[serde(default)]
    read_seq: Option<i64>,
    #[serde(default)]
    pinned: Option<bool>,
    #[serde(default)]
    muted: Option<bool>,
}

/// Clone an existing attachment row for a target room sharing the exact same underlying
/// `sha256` / `remote_ref` blob (zero disk copy, zero Drive re-upload, strict room isolation).
fn clone_attachment_for_room(
    db: &Connection,
    source_att_id: &str,
    target_room: &str,
    actor: &str,
    now: i64,
) -> Result<String> {
    let Some((src_room, name, mime, size, is_image, sha256, remote_ref)): Option<(
        String,
        String,
        String,
        i64,
        bool,
        Vec<u8>,
        String,
    )> = db
        .query_row(
            "SELECT room, name, mime, size, is_image, sha256, remote_ref FROM attachments WHERE id=?1",
            params![source_att_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )
        .optional()
        .map_err(internal)?
    else {
        return Err(error(StatusCode::NOT_FOUND, "源附件不存在或已清理"));
    };
    if !member(db, &src_room, actor)? {
        return Err(error(StatusCode::FORBIDDEN, "无权转发该附件"));
    }
    if src_room == target_room {
        return Ok(source_att_id.to_owned());
    }
    let new_id = format!("att_{}", random::<18>()?);
    db.execute(
        "INSERT INTO attachments(id,room,uploader,name,mime,size,is_image,sha256,created,remote_ref)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            new_id,
            target_room,
            actor,
            name,
            mime,
            size,
            is_image,
            sha256,
            now,
            remote_ref
        ],
    )
    .map_err(internal)?;
    Ok(new_id)
}

fn rewrite_attachment_body_for_room(
    db: &Connection,
    kind: &str,
    body: &str,
    target_room: &str,
    actor: &str,
    now: i64,
) -> Result<String> {
    if !matches!(kind, "image" | "file" | "video" | "audio" | "voice") {
        return Ok(body.to_owned());
    }
    let mut parsed: Value = serde_json::from_str(body)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "附件消息格式无效"))?;
    if let Some(old_id) = parsed["id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned) {
        let new_id = clone_attachment_for_room(db, &old_id, target_room, actor, now)?;
        parsed["id"] = Value::String(new_id);
    } else if kind != "video" {
        return Err(error(StatusCode::BAD_REQUEST, "附件编号缺失"));
    }
    if kind == "video"
        && let Some(old_thumb) = parsed["thumb_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    {
        let new_thumb = clone_attachment_for_room(db, &old_thumb, target_room, actor, now)?;
        parsed["thumb_id"] = Value::String(new_thumb);
    }
    Ok(parsed.to_string())
}

fn summarize_item_preview(kind: &str, body: &str) -> String {
    match kind {
        "image" => {
            let name = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["name"].as_str().map(str::to_owned))
                .unwrap_or_default();
            if name.is_empty() {
                "[图片]".into()
            } else {
                format!("[图片] {name}")
            }
        }
        "file" => {
            let name = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "文件".into());
            format!("[文件] {name}")
        }
        "file_live" => {
            let name = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "闪传文件".into());
            format!("[闪传] {name}")
        }
        "video" => {
            let name = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "视频".into());
            format!("[视频] {name}")
        }
        "audio" => {
            let name = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "音频".into());
            format!("[音频] {name}")
        }
        "voice" => {
            let secs = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["duration_ms"].as_u64())
                .map(|ms| ((ms + 500) / 1000).max(1))
                .unwrap_or(1);
            format!("[语音] {secs}\"")
        }
        "sticker" => {
            let label = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["label"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "表情".into());
            format!("[表情] {label}")
        }
        "forward" => {
            let title = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["title"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "聊天记录".into());
            format!("[聊天记录] {title}")
        }
        _ => {
            let clean = body.replace(['\r', '\n'], " ");
            let mut out = String::new();
            for (i, ch) in clean.chars().enumerate() {
                if i >= 48 {
                    out.push('…');
                    break;
                }
                out.push(ch);
            }
            out
        }
    }
}

fn default_room_title(db: &Connection, room_id: &str, me: &str) -> Result<String> {
    let info: Option<(String, Option<String>, String, Option<String>)> = db
        .query_row(
            "SELECT r.kind, r.project,
                    COALESCE(a1.name, a1.legacy_label, r.owner),
                    COALESCE(a2.name, a2.legacy_label, r.other)
             FROM rooms r
             LEFT JOIN accounts a1 ON a1.id = r.owner
             LEFT JOIN accounts a2 ON a2.id = r.other
             WHERE r.id = ?1",
            params![room_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(internal)?;
    let Some((kind, project, owner_name, other_name)) = info else {
        return Ok("聊天记录".into());
    };
    if kind == "direct" {
        let other = other_name.unwrap_or_else(|| me.to_owned());
        Ok(format!("{owner_name}和{other}的聊天记录"))
    } else if let Some(p) = project.filter(|s| !s.trim().is_empty()) {
        Ok(format!("{p} 的聊天记录"))
    } else {
        Ok(format!("{owner_name} 群聊的聊天记录"))
    }
}

/// Forward selected messages individually or bundled into a single `kind: "forward"` card.
pub(super) async fn forward(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<ForwardInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("forward", me, 30, 60)?;
        let mode = input.mode.trim();
        if !matches!(mode, "individual" | "merged") {
            return Err(error(StatusCode::BAD_REQUEST, "转发模式无效"));
        }
        if input.seqs.is_empty() || input.seqs.len() > MAX_FORWARD_ITEMS {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "转发消息条数需在 1–80 条之间",
            ));
        }
        if input.target_room_ids.is_empty() || input.target_room_ids.len() > MAX_FORWARD_TARGETS {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "转发目标会话数需在 1–16 个之间",
            ));
        }
        if !member(db, &input.source_room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是源会话成员"));
        }

        // Deduplicate targets and validate membership + direct room friend/block state.
        let mut targets: Vec<String> = Vec::new();
        for tid in &input.target_room_ids {
            let t = tid.trim();
            if t.is_empty() || targets.iter().any(|x| x == t) {
                continue;
            }
            if !member(db, t, me)? {
                return Err(error(StatusCode::FORBIDDEN, "无权转发到目标会话"));
            }
            contacts::ensure_direct_can_interact(db, t, me)?;
            targets.push(t.to_owned());
        }
        if targets.is_empty() {
            return Err(error(StatusCode::BAD_REQUEST, "请选择至少一个目标会话"));
        }

        // Fetch source messages in ascending chronological order.
        let mut sorted_seqs = input.seqs.clone();
        sorted_seqs.sort_unstable();
        sorted_seqs.dedup();
        struct SrcMsg {
            sender_id: String,
            sender_name: String,
            avatar: String,
            kind: String,
            body: String,
            created_at: i64,
        }
        let mut src_msgs: Vec<SrcMsg> = Vec::new();
        for seq in sorted_seqs {
            let row: Option<(String, String, String, String, String, i64, Option<i64>)> = db
                .query_row(
                    "SELECT p.sender, COALESCE(a.name, a.legacy_label, p.sender), a.avatar,
                            p.kind, p.body, p.created, p.recalled_at
                     FROM posts p JOIN accounts a ON a.id = p.sender
                     WHERE p.seq=?1 AND p.room=?2",
                    params![seq, input.source_room_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                        ))
                    },
                )
                .optional()
                .map_err(internal)?;
            let Some((sender_id, sender_name, avatar, kind, body, created_at, recalled_at)) = row
            else {
                continue;
            };
            if recalled_at.is_some() || kind == "file_live" {
                continue;
            }
            src_msgs.push(SrcMsg {
                sender_id,
                sender_name,
                avatar,
                kind,
                body,
                created_at,
            });
        }
        if src_msgs.is_empty() {
            return Err(error(StatusCode::BAD_REQUEST, "没有可转发的有效消息"));
        }

        let note = input
            .note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(1000).collect::<String>());
        let bundle_title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(80).collect::<String>())
            .unwrap_or(default_room_title(db, &input.source_room_id, me)?);

        let mut delivered = 0usize;
        for target_room in &targets {
            if mode == "individual" {
                for m in &src_msgs {
                    let forward_kind = match m.kind.as_str() {
                        "image" | "file" | "video" | "audio" | "voice" | "sticker" | "forward" => {
                            m.kind.as_str()
                        }
                        _ => "text",
                    };
                    let mut forward_body = rewrite_attachment_body_for_room(
                        db,
                        forward_kind,
                        &m.body,
                        target_room,
                        me,
                        now,
                    )?;
                    if forward_kind == "forward" {
                        forward_body = clone_forward_bundle_ref_for_room(
                            db,
                            &forward_body,
                            target_room,
                            me,
                            now,
                            1,
                        )?;
                    }
                    let cid = format!("fwdi-{}", random::<12>()?);
                    db.execute(
                        "INSERT INTO posts(room,sender,client_id,kind,body,created) VALUES(?1,?2,?3,?4,?5,?6)",
                        params![target_room, me, cid, forward_kind, forward_body, now],
                    )
                    .map_err(internal)?;
                    delivered += 1;
                }
            } else {
                // Bundled (merged) forwarding: store full items in `forward_bundles`, post compact card.
                let mut items_json: Vec<Value> = Vec::with_capacity(src_msgs.len());
                let mut preview: Vec<Value> = Vec::new();
                for m in &src_msgs {
                    let item_kind = match m.kind.as_str() {
                        "image" | "file" | "video" | "audio" | "voice" | "sticker" | "forward" => {
                            m.kind.as_str()
                        }
                        _ => "text",
                    };
                    let mut item_body = rewrite_attachment_body_for_room(
                        db,
                        item_kind,
                        &m.body,
                        target_room,
                        me,
                        now,
                    )?;
                    if item_kind == "forward" {
                        item_body = clone_forward_bundle_ref_for_room(
                            db,
                            &item_body,
                            target_room,
                            me,
                            now,
                            1,
                        )?;
                    }
                    if preview.len() < 4 {
                        preview.push(json!({
                            "sender": m.sender_name,
                            "summary": summarize_item_preview(item_kind, &item_body),
                        }));
                    }
                    items_json.push(json!({
                        "sender_id": m.sender_id,
                        "sender": m.sender_name,
                        "avatar": m.avatar,
                        "created_at": m.created_at,
                        "kind": item_kind,
                        "text": item_body,
                    }));
                }
                let bundle_id = format!("fwd_{}", random::<14>()?);
                let payload = json!({
                    "title": bundle_title,
                    "items": items_json,
                })
                .to_string();
                db.execute(
                    "INSERT INTO forward_bundles(id,room,creator,title,payload,created) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![bundle_id, target_room, me, bundle_title, payload, now],
                )
                .map_err(internal)?;

                let card_body = json!({
                    "bundle_id": bundle_id,
                    "title": bundle_title,
                    "count": src_msgs.len(),
                    "preview": preview,
                })
                .to_string();
                let cid = format!("fwdm-{}", random::<12>()?);
                db.execute(
                    "INSERT INTO posts(room,sender,client_id,kind,body,created) VALUES(?1,?2,?3,'forward',?4,?5)",
                    params![target_room, me, cid, card_body, now],
                )
                .map_err(internal)?;
                delivered += 1;
            }

            if let Some(ref note_text) = note {
                let cid = format!("fwdn-{}", random::<12>()?);
                db.execute(
                    "INSERT INTO posts(room,sender,client_id,kind,body,created) VALUES(?1,?2,?3,'text',?4,?5)",
                    params![target_room, me, cid, note_text, now],
                )
                .map_err(internal)?;
            }
        }

        Ok(json!({
            "ok": true,
            "mode": mode,
            "delivered": delivered,
            "targets": targets.len(),
        }))
    })
    .await
}

fn clone_forward_bundle_ref_for_room(
    db: &Connection,
    card_body: &str,
    target_room: &str,
    actor: &str,
    now: i64,
    depth: usize,
) -> Result<String> {
    if depth > MAX_FORWARD_NESTING_DEPTH {
        return Err(error(StatusCode::BAD_REQUEST, "合并转发嵌套超过 3 层上限"));
    }
    let mut parsed: Value = serde_json::from_str(card_body)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "合并转发卡片格式无效"))?;
    let Some(old_bundle_id) = parsed["bundle_id"].as_str().map(str::to_owned) else {
        return Ok(card_body.to_owned());
    };
    let Some((src_room, title, raw_payload)): Option<(String, String, String)> = db
        .query_row(
            "SELECT room, title, payload FROM forward_bundles WHERE id=?1",
            params![old_bundle_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(internal)?
    else {
        return Err(error(StatusCode::NOT_FOUND, "源聊天记录包不存在"));
    };
    if !member(db, &src_room, actor)? {
        return Err(error(StatusCode::FORBIDDEN, "无权转发该聊天记录包"));
    }
    if src_room == target_room {
        return Ok(card_body.to_owned());
    }
    let mut payload_val: Value = serde_json::from_str(&raw_payload).unwrap_or(json!({"items": []}));
    if let Some(items) = payload_val["items"].as_array_mut() {
        for item in items.iter_mut() {
            let kind = item["kind"].as_str().unwrap_or("text").to_owned();
            let text = item["text"].as_str().unwrap_or("").to_owned();
            if matches!(kind.as_str(), "image" | "file") {
                let rewritten =
                    rewrite_attachment_body_for_room(db, &kind, &text, target_room, actor, now)?;
                item["text"] = Value::String(rewritten);
            } else if kind == "forward" {
                let rewritten = clone_forward_bundle_ref_for_room(
                    db,
                    &text,
                    target_room,
                    actor,
                    now,
                    depth + 1,
                )?;
                item["text"] = Value::String(rewritten);
            }
        }
    }
    let new_bundle_id = format!("fwd_{}", random::<14>()?);
    db.execute(
        "INSERT INTO forward_bundles(id,room,creator,title,payload,created) VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            new_bundle_id,
            target_room,
            actor,
            title,
            payload_val.to_string(),
            now
        ],
    )
    .map_err(internal)?;
    parsed["bundle_id"] = Value::String(new_bundle_id);
    Ok(parsed.to_string())
}

/// Fetch full items of a merged-forward bundle (`GET /forward-bundles/{id}`).
pub(super) async fn get_forward_bundle(
    State(db): State<Store>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let token = auth::bearer(&headers)?;
    tokio::task::spawn_blocking(move || {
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
        let Some((room, title, payload, created)): Option<(String, String, String, i64)> = conn
            .query_row(
                "SELECT room, title, payload, created FROM forward_bundles WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(internal)?
        else {
            return Err(error(StatusCode::NOT_FOUND, "聊天记录包不存在"));
        };
        if !member(&conn, &room, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "无权查看该聊天记录包"));
        }
        let parsed: Value = serde_json::from_str(&payload).unwrap_or(json!({"items": []}));
        Ok::<_, Error>(Json(json!({
            "id": id,
            "room_id": room,
            "title": title,
            "created_at": created,
            "items": parsed["items"],
        })))
    })
    .await
    .map_err(internal)?
}

/// Pin or unpin a message in a room.
pub(super) async fn set_pin(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<PinInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("pins", me, 30, 60)?;
        if !member(db, &input.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM posts WHERE seq=?1 AND room=?2 AND recalled_at IS NULL)",
                params![input.seq, input.room_id],
                |r| r.get(0),
            )
            .map_err(internal)?;
        if input.pinned && !exists {
            return Err(error(StatusCode::NOT_FOUND, "消息不存在或已撤回"));
        }
        if input.pinned {
            db.execute(
                "INSERT INTO room_pins(room,seq,pinned_by,pinned_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(room,seq) DO UPDATE SET pinned_by=excluded.pinned_by, pinned_at=excluded.pinned_at",
                params![input.room_id, input.seq, me, now],
            )
            .map_err(internal)?;
        } else {
            db.execute(
                "DELETE FROM room_pins WHERE room=?1 AND seq=?2",
                params![input.room_id, input.seq],
            )
            .map_err(internal)?;
        }
        let payload = json!({
            "seq": input.seq,
            "pinned": input.pinned,
            "by": me,
        })
        .to_string();
        db.execute(
            "INSERT INTO room_events(room,kind,payload,created) VALUES(?1,'pin',?2,?3)",
            params![input.room_id, payload, now],
        )
        .map_err(internal)?;
        Ok(json!({ "ok": true, "seq": input.seq, "pinned": input.pinned }))
    })
    .await
}

/// Toggle an emoji reaction on a message.
pub(super) async fn toggle_reaction(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<ReactInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("reactions", me, 60, 60)?;
        if !member(db, &input.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        let emoji = input.emoji.trim();
        if emoji.is_empty() || emoji.len() > 24 || emoji.chars().count() > 8 {
            return Err(error(StatusCode::BAD_REQUEST, "无效的表情回应"));
        }
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM posts WHERE seq=?1 AND room=?2 AND recalled_at IS NULL)",
                params![input.seq, input.room_id],
                |r| r.get(0),
            )
            .map_err(internal)?;
        if !exists {
            return Err(error(StatusCode::NOT_FOUND, "消息不存在或已撤回"));
        }
        let already: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM post_reactions WHERE room=?1 AND seq=?2 AND account=?3 AND emoji=?4)",
                params![input.room_id, input.seq, me, emoji],
                |r| r.get(0),
            )
            .map_err(internal)?;
        let active = if already {
            db.execute(
                "DELETE FROM post_reactions WHERE room=?1 AND seq=?2 AND account=?3 AND emoji=?4",
                params![input.room_id, input.seq, me, emoji],
            )
            .map_err(internal)?;
            false
        } else {
            db.execute(
                "INSERT INTO post_reactions(room,seq,account,emoji,created) VALUES(?1,?2,?3,?4,?5)",
                params![input.room_id, input.seq, me, emoji, now],
            )
            .map_err(internal)?;
            true
        };
        let payload = json!({
            "seq": input.seq,
            "emoji": emoji,
            "active": active,
            "by": me,
        })
        .to_string();
        db.execute(
            "INSERT INTO room_events(room,kind,payload,created) VALUES(?1,'reaction',?2,?3)",
            params![input.room_id, payload, now],
        )
        .map_err(internal)?;
        Ok(json!({ "ok": true, "active": active, "emoji": emoji }))
    })
    .await
}

pub(super) async fn favorite_add(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<FavoriteAddInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("favorites", me, 40, 60)?;
        if !member(db, &input.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        let Some((sender, kind, body, created_at, recalled_at)): Option<(
            String,
            String,
            String,
            i64,
            Option<i64>,
        )> = db
            .query_row(
                "SELECT COALESCE(a.name, a.legacy_label, p.sender), p.kind, p.body, p.created, p.recalled_at
                 FROM posts p JOIN accounts a ON a.id=p.sender
                 WHERE p.seq=?1 AND p.room=?2",
                params![input.seq, input.room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(internal)?
        else {
            return Err(error(StatusCode::NOT_FOUND, "消息不存在"));
        };
        if recalled_at.is_some() {
            return Err(error(StatusCode::BAD_REQUEST, "已撤回的消息无法收藏"));
        }
        let id = format!("fav_{}", random::<12>()?);
        let title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(80).collect::<String>())
            .unwrap_or_else(|| sender.clone());
        let payload = json!({
            "sender": sender,
            "kind": kind,
            "text": body,
            "created_at": created_at,
        })
        .to_string();
        db.execute(
            "INSERT INTO user_favorites(id,account,room,seq,kind,title,payload,created)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![id, me, input.room_id, input.seq, kind, title, payload, now],
        )
        .map_err(internal)?;
        Ok(json!({ "ok": true, "id": id }))
    })
    .await
}

pub(super) async fn favorite_remove(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<FavoriteRemoveInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        db.execute(
            "DELETE FROM user_favorites WHERE id=?1 AND account=?2",
            params![input.id.trim(), me],
        )
        .map_err(internal)?;
        Ok(json!({ "ok": true }))
    })
    .await
}

pub(super) async fn favorite_list(
    State(db): State<Store>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let mut stmt = db
            .prepare(
                "SELECT id, room, seq, kind, title, payload, created
                 FROM user_favorites WHERE account=?1 ORDER BY created DESC LIMIT 200",
            )
            .map_err(internal)?;
        let items = stmt
            .query_map(params![me], |r| {
                let raw_payload: String = r.get(5)?;
                let payload = serde_json::from_str::<Value>(&raw_payload).unwrap_or(Value::Null);
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "room_id": r.get::<_, String>(1)?,
                    "seq": r.get::<_, i64>(2)?,
                    "kind": r.get::<_, String>(3)?,
                    "title": r.get::<_, String>(4)?,
                    "payload": payload,
                    "created_at": r.get::<_, i64>(6)?,
                }))
            })
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        Ok(json!({ "items": items }))
    })
    .await
}

pub(super) async fn set_room_prefs(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<RoomPrefsInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        if !member(db, &input.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        let (cur_read, cur_pin, cur_mute): (i64, bool, bool) = db
            .query_row(
                "SELECT read_seq, pinned, muted FROM user_room_prefs WHERE account=?1 AND room=?2",
                params![me, input.room_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0)),
            )
            .optional()
            .map_err(internal)?
            .unwrap_or((0, false, false));
        let next_read = input.read_seq.map(|v| v.max(cur_read)).unwrap_or(cur_read);
        let next_pin = input.pinned.unwrap_or(cur_pin);
        let next_mute = input.muted.unwrap_or(cur_mute);
        db.execute(
            "INSERT INTO user_room_prefs(account,room,read_seq,pinned,muted,updated)
             VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(account,room) DO UPDATE SET
               read_seq=excluded.read_seq, pinned=excluded.pinned, muted=excluded.muted, updated=excluded.updated",
            params![
                me,
                input.room_id,
                next_read,
                i64::from(next_pin),
                i64::from(next_mute),
                now
            ],
        )
        .map_err(internal)?;
        Ok(json!({
            "ok": true,
            "room_id": input.room_id,
            "read_seq": next_read,
            "pinned": next_pin,
            "muted": next_mute,
        }))
    })
    .await
}

/// Sync helper: all pins across rooms the user belongs to.
pub(super) fn sync_pins(db: &Connection, me: &str) -> Result<Value> {
    let mut stmt = db
        .prepare(
            "SELECT rp.room, rp.seq, rp.pinned_by, rp.pinned_at
             FROM members m JOIN room_pins rp ON rp.room = m.room
             WHERE m.account=?1
             ORDER BY rp.pinned_at DESC",
        )
        .map_err(internal)?;
    let rows = stmt
        .query_map(params![me], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    let mut map = serde_json::Map::new();
    for (room, seq, by, at) in rows {
        let entry = map.entry(room).or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = entry.as_array_mut() {
            arr.push(json!({ "seq": seq, "pinned_by": by, "pinned_at": at }));
        }
    }
    Ok(Value::Object(map))
}

/// Sync helper: aggregated reactions across rooms the user belongs to.
pub(super) fn sync_reactions(db: &Connection, me: &str) -> Result<Vec<Value>> {
    let mut stmt = db
        .prepare(
            "SELECT pr.room, pr.seq, pr.emoji, COUNT(*), MAX(CASE WHEN pr.account=?1 THEN 1 ELSE 0 END)
             FROM members m JOIN post_reactions pr ON pr.room = m.room
             WHERE m.account=?1
             GROUP BY pr.room, pr.seq, pr.emoji
             ORDER BY pr.seq ASC",
        )
        .map_err(internal)?;
    stmt.query_map(params![me], |r| {
        Ok(json!({
            "room_id": r.get::<_, String>(0)?,
            "seq": r.get::<_, i64>(1)?,
            "emoji": r.get::<_, String>(2)?,
            "count": r.get::<_, i64>(3)?,
            "mine": r.get::<_, i64>(4)? != 0,
        }))
    })
    .map_err(internal)?
    .collect::<rusqlite::Result<Vec<_>>>()
    .map_err(internal)
}

/// Sync helper: user room preferences (read_seq, pinned, muted).
pub(super) fn sync_room_prefs(db: &Connection, me: &str) -> Result<Value> {
    let mut stmt = db
        .prepare(
            "SELECT room, read_seq, pinned, muted FROM user_room_prefs WHERE account=?1",
        )
        .map_err(internal)?;
    let rows = stmt
        .query_map(params![me], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)? != 0,
            ))
        })
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    let mut map = serde_json::Map::new();
    for (room, read_seq, pinned, muted) in rows {
        map.insert(
            room,
            json!({ "read_seq": read_seq, "pinned": pinned, "muted": muted }),
        );
    }
    Ok(Value::Object(map))
}
