//! Private-network relay. No access to the Agent runtime, filesystem tools or sessions.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

type Store = Arc<Mutex<Connection>>;
type Error = (StatusCode, Json<Value>);
type Result<T> = std::result::Result<T, Error>;

fn error(status: StatusCode, message: &str) -> Error {
    (status, Json(json!({"error":message})))
}
fn internal(e: impl std::fmt::Display) -> Error {
    tracing::error!("hub storage: {e}");
    error(StatusCode::INTERNAL_SERVER_ERROR, "通讯服务暂不可用")
}
fn random<const N: usize>() -> Result<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(internal)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn hash(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

mod actions;
mod auth;
mod avatars;
mod contacts;
mod drive;
mod file_relay;
mod games;
mod gdrive;
mod groups;
mod media;
mod meetings;
mod netplay;
mod remote_nodes;
mod schema;
pub(crate) mod security;
mod session_relay;
mod voice;

pub(crate) use security::HubSecurityConfig;

pub(super) fn router(path: &Path) -> anyhow::Result<Router> {
    router_with_config(path, HubSecurityConfig::default())
}

pub(crate) fn router_with_config(path: &Path, config: HubSecurityConfig) -> anyhow::Result<Router> {
    let mut conn = Connection::open(path)?;
    schema::init(&mut conn)?;
    let security = security::HubSecurity::new(config.clone());
    let invite_required = security.invite_required();
    let blobs = media::BlobStore::beside_db(path);
    let games_lib = games::GamesLibrary::from_db_path(path);
    let max_attachment_bytes = blobs.max_attachment_bytes();
    let storage_backend = blobs.backend_name();
    let file_relays = file_relay::FileRelayHub::default();
    let upload_route = Router::new()
        .route("/attachments/upload", post(media::upload))
        .layer(DefaultBodyLimit::disable());
    let avatar_upload_route = Router::new()
        .route("/profile/avatar/upload", post(avatars::upload_custom))
        .layer(DefaultBodyLimit::max(avatars::MAX_AVATAR_BYTES + 4096));
    let stream_upload_route = Router::new()
        .route("/file-relay/{offer_id}/upload", post(file_relay::upload))
        .layer(DefaultBodyLimit::disable());
    let drive_chunk_route = Router::new()
        .route("/drive/uploads/{upload_id}/chunk", put(drive::upload_chunk))
        .layer(DefaultBodyLimit::max(
            (drive::DRIVE_CHUNK_SIZE as usize) + 64 * 1024,
        ));
    let remote_route = Router::new()
        .route("/remote/register", post(remote_nodes::register))
        .route("/remote/result", post(remote_nodes::post_result))
        .route("/remote/nodes", get(remote_nodes::list_nodes))
        .route("/remote/command", post(remote_nodes::send_command))
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024));
    let api = Router::new()
        .route(
            "/info",
            get(move || async move {
                Json(json!({
                    "version": 2,
                    "invite_required": invite_required,
                    "max_attachment_bytes": max_attachment_bytes,
                    "storage_backend": storage_backend,
                    "features": [
                        "relay-session-v1",
                        "media-v1",
                        "stickers-v1",
                        "file-relay-v1",
                        "contacts-v1",
                        "avatars-v1",
                        "events-v1",
                        "reply-v1",
                        "recall-v1",
                        "forward-v1",
                        "pins-v1",
                        "reactions-v1",
                        "favorites-v1",
                        "blocks-v1",
                        "room-prefs-v1",
                        "media-av-v1",
                        "voice-msg-v1",
                        "room-drive-v1",
                        "drive-chunked-v1",
                        "remote-control-v1",
                        "games-library-v1",
                        "games-covers-v1",
                        "games-netplay-v1",
                        "groups-manage-v1"
                    ],
                }))
            }),
        )
        .route("/register", post(auth::register))
        .route("/login", post(auth::login))
        .route("/upgrade", post(auth::upgrade))
        .route("/logout", post(auth::logout))
        .route("/meetings", post(meetings::create))
        .route("/meetings/invite", post(meetings::invite))
        .route("/meetings/preview", post(meetings::preview))
        .route("/meetings/accept", post(meetings::accept))
        .route("/meetings/decline", post(meetings::decline))
        .route("/meetings/close", post(meetings::close))
        .route("/groups/create", post(groups::create))
        .route("/groups/{room_id}/members", get(groups::members))
        .route("/groups/rename", post(groups::project))
        .route("/groups/refresh-code", post(groups::refresh_code))
        .route("/groups/set-admin", post(groups::set_admin))
        .route("/groups/transfer-owner", post(groups::transfer_owner))
        .route("/groups/kick", post(groups::kick))
        .route("/groups/leave", post(groups::leave))
        .route("/groups/dissolve", post(groups::dissolve))
        .route("/groups/invite-member", post(groups::invite_member))
        .route("/groups/project", post(groups::project))
        .route("/groups/agent", post(groups::agent))
        .route("/contacts/directory", post(contacts::directory))
        .route("/contacts/block", post(contacts::block_user))
        .route("/contacts/unblock", post(contacts::unblock_user))
        .route("/contacts/blocks", get(contacts::list_blocks))
        .route("/friends/request", post(contacts::send_request))
        .route("/friends/accept", post(contacts::accept_request))
        .route("/friends/decline", post(contacts::decline_request))
        .route("/friends/remove", post(contacts::remove_friend))
        .route("/profile/avatar", post(avatars::set_preset))
        .route("/avatars/{account_id}", get(avatars::download_custom))
        .route("/voice/{room}", get(voice::connect))
        .route("/shares/{room}/host", get(session_relay::host_connect))
        .route(
            "/shares/{room}/join/{share_id}",
            get(session_relay::guest_connect),
        )
        .route("/attachments/{id}", get(media::download))
        .route("/file-relay/offer", post(file_relay::offer))
        .route("/file-relay/{offer_id}/wait", get(file_relay::wait_accept))
        .route("/file-relay/{offer_id}/download", get(file_relay::download))
        .route("/file-relay/{offer_id}/seal", post(file_relay::seal))
        .route("/file-relay/{offer_id}/cancel", post(file_relay::cancel))
        .route("/file-relay/{offer_id}/status", get(file_relay::status))
        .route("/messages", post(send))
        .route("/messages/recall", post(recall))
        .route("/messages/forward", post(actions::forward))
        .route("/messages/pin", post(actions::set_pin))
        .route("/messages/react", post(actions::toggle_reaction))
        .route("/forward-bundles/{id}", get(actions::get_forward_bundle))
        .route("/favorites", get(actions::favorite_list))
        .route("/favorites/add", post(actions::favorite_add))
        .route("/favorites/remove", post(actions::favorite_remove))
        .route("/rooms/prefs", post(actions::set_room_prefs))
        .route("/drive/private-room", post(drive::create_private_room))
        .route("/drive/{room_id}/nodes", get(drive::list_nodes))
        .route("/drive/mkdir", post(drive::mkdir))
        .route("/drive/rename", post(drive::rename))
        .route("/drive/move", post(drive::move_node))
        .route("/drive/delete", post(drive::delete_node))
        .route(
            "/drive/delete-by-attachment",
            post(drive::delete_by_attachment),
        )
        .route("/drive/restore", post(drive::restore_node))
        .route("/drive/save-attachment", post(drive::save_attachment))
        .route("/drive/share-to-chat", post(drive::share_to_chat))
        .route("/drive/uploads/init", post(drive::init_upload))
        .route("/drive/uploads/{upload_id}", get(drive::upload_status))
        .route("/drive/files/{node_id}", get(drive::download_file))
        .route("/games", get(games::list_games))
        .route("/games/{platform}/{file}", get(games::download_game))
        .route("/games/{platform}/{file}/cover", get(games::download_cover))
        .route("/netplay/rooms", post(netplay::create_room))
        .route("/netplay/rooms/{room_id}/ws", get(netplay::connect_ws))
        .route("/sync", post(sync))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .merge(upload_route)
        .merge(avatar_upload_route)
        .merge(stream_upload_route)
        .merge(drive_chunk_route)
        .merge(remote_route)
        .layer(axum::Extension(blobs))
        .layer(axum::Extension(file_relays))
        .layer(axum::Extension(voice::Calls::default()))
        .layer(axum::Extension(session_relay::ShareHub::default()))
        .layer(axum::Extension(remote_nodes::RemoteNodeHub::default()))
        .layer(axum::Extension(games_lib))
        .layer(axum::Extension(netplay::NetplayHub::default()))
        .layer(axum::Extension(security))
        .layer(axum::middleware::from_fn(security::security_headers))
        .with_state(Arc::new(Mutex::new(conn)));
    let mut app = Router::new().nest("/agent/hub/v2", api);
    if let Some(cors) = security::build_cors_layer(&config.allowed_origins) {
        app = app.layer(cors);
    }
    Ok(app)
}

/// Standalone `--hub-only` public relay server: mounts ONLY `/healthz` and `/agent/hub/v2/*`.
/// Never initializes Agent runtime, workspaces, filesystem tools, or provider credentials.
pub(crate) async fn run_standalone(
    listener: tokio::net::TcpListener,
    path: &Path,
    config: HubSecurityConfig,
) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let invite_required = config.invite_required();
    let app = router_with_config(path, config)?
        .route(
            "/healthz",
            get(move || async move {
                Json(json!({
                    "ok": true,
                    "mode": "hub-only",
                    "version": 2,
                    "invite_required": invite_required,
                }))
            }),
        )
        .layer(axum::middleware::from_fn(security::security_headers));
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(super::shutdown_signal())
    .await?;
    Ok(())
}

async fn run(
    db: Store,
    headers: Option<HeaderMap>,
    op: impl FnOnce(&Connection, &str, i64) -> Result<Value> + std::marker::Send + 'static,
) -> Result<Json<Value>> {
    tokio::task::spawn_blocking(move || {
        let mut db = db.lock().map_err(internal)?;
        let tx = db.transaction().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut me = String::new();
        if let Some(headers) = headers {
            let token = auth::bearer(&headers)?;
            me = tx
                .query_row(
                    "SELECT account FROM sessions WHERE token_hash=?1 AND expires>?2",
                    params![token, now],
                    |r| r.get(0),
                )
                .optional()
                .map_err(internal)?
                .ok_or_else(auth::unauthorized)?;
            tx.execute(
                "UPDATE sessions SET seen=?1 WHERE token_hash=?2 AND seen<?1-5000",
                params![now, token],
            )
            .map_err(internal)?;
        }
        let out = op(&tx, &me, now)?;
        tx.commit().map_err(internal)?;
        Ok(Json(out))
    })
    .await
    .map_err(internal)?
}

fn member(db: &Connection, room: &str, me: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM members WHERE room=?1 AND account=?2)",
        params![room, me],
        |r| r.get(0),
    )
    .map_err(internal)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Outgoing {
    room_id: String,
    client_id: String,
    kind: String,
    text: String,
    agent_id: Option<String>,
    #[serde(default)]
    reply_to_seq: Option<i64>,
}
async fn send(
    State(db): State<Store>,
    axum::Extension(security): axum::Extension<security::HubSecurity>,
    axum::Extension(file_relays): axum::Extension<file_relay::FileRelayHub>,
    headers: HeaderMap,
    Json(input): Json<Outgoing>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("messages", me, 90, 60)?;
        let Outgoing { room_id, client_id, kind, text, agent_id, reply_to_seq } = input;
        if !matches!(
            kind.as_str(),
            "text"
                | "task"
                | "mention"
                | "agent"
                | "image"
                | "file"
                | "file_live"
                | "sticker"
                | "video"
                | "audio"
                | "voice"
        ) || matches!(kind.as_str(), "mention" | "agent") != agent_id.is_some()
            || client_id.trim().is_empty()
            || client_id.len() > 100
            || text.trim().is_empty()
            || text.len() > 16_384
        {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "消息为空、超过 16 KiB 或格式无效",
            ));
        }
        if !member(db, &room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        contacts::ensure_direct_can_interact(db, &room_id, me)?;
        if let Some(rseq) = reply_to_seq {
            let valid_reply: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM posts WHERE seq=?1 AND room=?2)",
                    params![rseq, room_id],
                    |r| r.get(0),
                )
                .map_err(internal)?;
            if !valid_reply {
                return Err(error(StatusCode::BAD_REQUEST, "引用的原消息不存在或不属于当前会话"));
            }
        }
        if matches!(kind.as_str(), "image" | "file" | "audio" | "voice") {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|_| error(StatusCode::BAD_REQUEST, "附件消息格式无效"))?;
            let att_id = parsed["id"]
                .as_str()
                .filter(|s| media::valid_attachment_id(s))
                .ok_or_else(|| error(StatusCode::BAD_REQUEST, "附件编号无效"))?;
            let belongs: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM attachments WHERE id=?1 AND room=?2)",
                    params![att_id, room_id],
                    |r| r.get(0),
                )
                .map_err(internal)?;
            if !belongs {
                return Err(error(StatusCode::FORBIDDEN, "附件不属于当前会话或不存在"));
            }
        } else if kind == "video" {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|_| error(StatusCode::BAD_REQUEST, "视频消息格式无效"))?;
            let has_att = if let Some(att_id) = parsed["id"].as_str().filter(|s| !s.is_empty()) {
                if !media::valid_attachment_id(att_id) {
                    return Err(error(StatusCode::BAD_REQUEST, "视频附件编号无效"));
                }
                let belongs: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM attachments WHERE id=?1 AND room=?2)",
                        params![att_id, room_id],
                        |r| r.get(0),
                    )
                    .map_err(internal)?;
                if !belongs {
                    return Err(error(StatusCode::FORBIDDEN, "视频附件不属于当前会话"));
                }
                true
            } else {
                false
            };
            let has_offer = if let Some(oid) = parsed["offer_id"].as_str().filter(|s| !s.is_empty()) {
                if !file_relays.offer_belongs_to_room(oid, &room_id) {
                    return Err(error(StatusCode::FORBIDDEN, "视频闪传任务不属于当前会话"));
                }
                true
            } else {
                false
            };
            if !has_att && !has_offer {
                return Err(error(StatusCode::BAD_REQUEST, "视频消息缺少附件或闪传编号"));
            }
            if let Some(tid) = parsed["thumb_id"].as_str().filter(|s| !s.is_empty()) {
                if !media::valid_attachment_id(tid) {
                    return Err(error(StatusCode::BAD_REQUEST, "视频封面编号无效"));
                }
                let ok: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM attachments WHERE id=?1 AND room=?2)",
                        params![tid, room_id],
                        |r| r.get(0),
                    )
                    .map_err(internal)?;
                if !ok {
                    return Err(error(StatusCode::FORBIDDEN, "视频封面不属于当前会话"));
                }
            }
        } else if kind == "file_live" {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|_| error(StatusCode::BAD_REQUEST, "在线闪传消息格式无效"))?;
            let offer_id = parsed["offer_id"].as_str().unwrap_or("");
            if !file_relays.offer_belongs_to_room(offer_id, &room_id) {
                return Err(error(StatusCode::FORBIDDEN, "在线闪传任务不属于当前会话"));
            }
        } else if kind == "sticker" {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|_| error(StatusCode::BAD_REQUEST, "表情包消息格式无效"))?;
            let sid = parsed["id"].as_str().unwrap_or("");
            if sid.is_empty()
                || sid.len() > 32
                || !sid
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err(error(StatusCode::BAD_REQUEST, "表情包标识无效"));
            }
        }
        // A retry still acknowledges the original post after an Agent is withdrawn.
        if let Some((seq, same)) = db.query_row(
            "SELECT seq,room=?3 AND kind=?4 AND body=?5 AND agent IS ?6 FROM posts WHERE sender=?1 AND client_id=?2",
            params![me, client_id, room_id, kind, text, agent_id], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?))
        ).optional().map_err(internal)? {
            return if same { Ok(json!({"seq":seq})) } else { Err(error(StatusCode::CONFLICT, "消息编号已被使用")) };
        }
        if let Some(agent) = &agent_id {
            let owner: String = db.query_row("SELECT owner FROM agents WHERE id=?1 AND room=?2 AND enabled=1",
                params![agent,room_id], |r| r.get(0)).optional().map_err(internal)?
                .ok_or_else(|| error(StatusCode::NOT_FOUND,"Agent 不在本群，请重新选择"))?;
            if kind == "agent" && owner != me {
                return Err(error(StatusCode::FORBIDDEN,"只能以自己的 Agent 回复"));
            }
        }
        db.execute(
            "INSERT INTO posts(room,sender,client_id,kind,body,created,agent,reply_to_seq) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![room_id,me,client_id,kind,text,now,agent_id,reply_to_seq],
        )
        .map_err(internal)?;
        Ok(json!({"seq":db.last_insert_rowid()}))
    }).await
}

const RECALL_WINDOW_MS: i64 = 120_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecallInput {
    room_id: String,
    seq: i64,
}

async fn recall(
    State(db): State<Store>,
    axum::Extension(security): axum::Extension<security::HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<RecallInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("recall", me, 30, 60)?;
        if !member(db, &input.room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        let Some((sender, created, recalled_at)): Option<(String, i64, Option<i64>)> = db
            .query_row(
                "SELECT sender, created, recalled_at FROM posts WHERE seq=?1 AND room=?2",
                params![input.seq, input.room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(internal)?
        else {
            return Err(error(StatusCode::NOT_FOUND, "消息不存在"));
        };
        if sender != me {
            return Err(error(StatusCode::FORBIDDEN, "只能撤回自己发送的消息"));
        }
        if let Some(existing) = recalled_at {
            return Ok(json!({ "ok": true, "seq": input.seq, "recalled_at": existing }));
        }
        if now.saturating_sub(created) > RECALL_WINDOW_MS {
            return Err(error(StatusCode::BAD_REQUEST, "发送超过 2 分钟的消息无法撤回"));
        }
        db.execute(
            "UPDATE posts SET recalled_at=?1, body='' WHERE seq=?2",
            params![now, input.seq],
        )
        .map_err(internal)?;
        let payload = json!({
            "seq": input.seq,
            "recalled_at": now,
            "by": me,
        })
        .to_string();
        db.execute(
            "INSERT INTO room_events(room,kind,payload,created) VALUES(?1,'recall',?2,?3)",
            params![input.room_id, payload, now],
        )
        .map_err(internal)?;
        Ok(json!({ "ok": true, "seq": input.seq, "recalled_at": now }))
    })
    .await
}

fn rooms(
    db: &Connection,
    me: &str,
    now: i64,
    calls: &voice::Calls,
    shares: &session_relay::ShareHub,
) -> Result<Vec<Value>> {
    let mut stmt=db.prepare("SELECT r.id,r.kind,
        CASE WHEN r.kind='direct' THEN COALESCE(a.name,a.legacy_label||'（待升级）') ELSE COALESCE(r.project,a.name||' 的群聊 · '||substr(r.code,-4)) END,
        EXISTS(SELECT 1 FROM sessions s WHERE s.account=a.id AND s.seen>?2-30000 AND s.expires>?2)
          AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker=a.id AND b.blocked=?1) OR (b.blocker=?1 AND b.blocked=a.id)),
        (SELECT COUNT(*) FROM members m2 WHERE m2.room=r.id),r.owner=?1,r.project,
        (SELECT json_group_array(json_object('id',g.id,'name',g.name,'owner',g.owner,'account',a2.name))
         FROM agents g JOIN accounts a2 ON a2.id=g.owner WHERE g.room=r.id AND g.enabled=1),
        CASE WHEN r.kind='direct' THEN a.id ELSE NULL END,
        (r.kind='meeting' AND (r.id LIKE 'drv_%' OR r.code LIKE 'priv_%')),
        CASE WHEN r.kind='meeting' AND r.owner=?1 THEN 'owner'
             WHEN r.kind='meeting' AND m.role='admin' THEN 'admin'
             ELSE 'member' END,
        r.owner,
        CASE WHEN r.kind='meeting' AND r.expires>?2 AND r.id NOT LIKE 'drv_%' AND r.code NOT LIKE 'priv_%' THEN r.code ELSE NULL END
        FROM members m JOIN rooms r ON r.id=m.room
        JOIN accounts a ON a.id=CASE WHEN r.kind='direct' AND r.owner=?1 THEN r.other ELSE r.owner END
        WHERE m.account=?1 ORDER BY r.rowid DESC").map_err(internal)?;
    stmt.query_map(params![me,now],|r|{
        let room_id: String = r.get(0)?;
        Ok(json!({"id":room_id,"kind":r.get::<_,String>(1)?,
            "name":r.get::<_,String>(2)?,"online":r.get::<_,bool>(3)?,"members":r.get::<_,i64>(4)?,"host":r.get::<_,bool>(5)?,
            "project":r.get::<_,Option<String>>(6)?,
            "agents":serde_json::from_str::<Value>(&r.get::<_,String>(7)?).map_err(|_| rusqlite::Error::InvalidQuery)?,
            "peer_id":r.get::<_,Option<String>>(8)?,
            "is_private_drive":r.get::<_,bool>(9)?,
            "my_role":r.get::<_,String>(10)?,
            "owner_id":r.get::<_,String>(11)?,
            "invite_code":r.get::<_,Option<String>>(12)?,
            "voice":calls.names(&room_id),
            "shares":shares.summaries_for_room(&room_id)}))
    }).map_err(internal)?.collect::<rusqlite::Result<_>>().map_err(internal)
}

#[derive(Deserialize)]
struct SyncRequest {
    after: i64,
    #[serde(default)]
    event_after: i64,
}
async fn sync(
    axum::Extension(calls): axum::Extension<voice::Calls>,
    axum::Extension(shares): axum::Extension<session_relay::ShareHub>,
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<SyncRequest>,
) -> Result<Json<Value>> {
    run(db,Some(headers),move|db,me,now|{
        let mut stmt=db.prepare("SELECT p.seq,p.room,p.sender,COALESCE(a.name,a.legacy_label),p.kind,p.body,p.created,p.agent,g.name,g.owner,p.reply_to_seq,p.recalled_at
            FROM members m JOIN posts p ON p.room=m.room JOIN accounts a ON a.id=p.sender LEFT JOIN agents g ON g.id=p.agent
            WHERE m.account=?1 AND p.seq>m.after_seq AND p.seq>?2 ORDER BY p.seq LIMIT 101").map_err(internal)?;
        let mut messages=stmt.query_map(params![me,input.after],|r|{
            let recalled_at: Option<i64> = r.get(11)?;
            let text: String = if recalled_at.is_some() { String::new() } else { r.get(5)? };
            Ok(json!({"seq":r.get::<_,i64>(0)?,"room_id":r.get::<_,String>(1)?,"from":r.get::<_,String>(2)?,
                "sender":r.get::<_,String>(3)?,"kind":r.get::<_,String>(4)?,"text":text,"created_at":r.get::<_,i64>(6)?,
                "agent_id":r.get::<_,Option<String>>(7)?,"agent_name":r.get::<_,Option<String>>(8)?,
                "agent_owner":r.get::<_,Option<String>>(9)?,
                "reply_to_seq":r.get::<_,Option<i64>>(10)?,
                "recalled_at":recalled_at}))
        }).map_err(internal)?.collect::<rusqlite::Result<Vec<_>>>().map_err(internal)?;
        let more=messages.len()>100;
        messages.truncate(100);
        let cursor=messages.last().and_then(|m|m["seq"].as_i64()).unwrap_or(input.after);

        let mut ev_stmt = db.prepare(
            "SELECT e.event_id, e.room, e.kind, e.payload, e.created
             FROM members m JOIN room_events e ON e.room = m.room
             WHERE m.account=?1 AND e.event_id>?2
             ORDER BY e.event_id LIMIT 200",
        ).map_err(internal)?;
        let events = ev_stmt.query_map(params![me, input.event_after], |r| {
            let raw_payload: String = r.get(3)?;
            let payload = serde_json::from_str::<Value>(&raw_payload).unwrap_or(Value::Null);
            Ok(json!({
                "event_id": r.get::<_, i64>(0)?,
                "room_id": r.get::<_, String>(1)?,
                "kind": r.get::<_, String>(2)?,
                "payload": payload,
                "created_at": r.get::<_, i64>(4)?,
            }))
        }).map_err(internal)?.collect::<rusqlite::Result<Vec<_>>>().map_err(internal)?;
        let event_cursor = events
            .last()
            .and_then(|e| e["event_id"].as_i64())
            .unwrap_or(input.event_after);

        Ok(json!({
            "rooms": rooms(db, me, now, &calls, &shares)?,
            "invitations": meetings::pending(db, me, now)?,
            "active": meetings::active(db, me, now)?,
            "online_users": contacts::online_users(db, me, now)?,
            "friend_requests": contacts::incoming_requests(db, me, now)?,
            "outgoing_requests": contacts::outgoing_requests(db, me, now)?,
            "me_avatar": avatars::me_avatar(db, me)?,
            "avatars": avatars::avatar_map(db)?,
            "messages": messages,
            "cursor": cursor,
            "more": more,
            "events": events,
            "event_cursor": event_cursor,
            "pins": actions::sync_pins(db, me)?,
            "reactions": actions::sync_reactions(db, me)?,
            "room_prefs": actions::sync_room_prefs(db, me)?,
            "blocked_users": contacts::blocked_users(db, me)?,
        }))
    }).await
}

#[cfg(test)]
mod tests;
