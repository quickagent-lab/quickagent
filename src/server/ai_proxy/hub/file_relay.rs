//! Zero-disk, bounded-memory (`<= 256 KiB`/stream) live streaming large-file relay (`file-relay-v1`).
//! Supports up to 10 GiB transfers when both sender and receiver are online simultaneously:
//! - Server NEVER writes file bytes to disk and enforces strict TCP backpressure via a 4-slot
//!   64 KiB `mpsc` pipe between sender's `POST /upload` and receiver's `GET /download`.
//! - Every endpoint verifies Bearer session + room membership; `offer_id` is single-use.

use super::{Error, Result, Store, auth, error, internal, member, random, security};
use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use futures::StreamExt;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

pub(super) const MAX_LIVE_FILE_BYTES: u64 = 10 * 1024 * 1024 * 1024; // 10 GiB
const MAX_CONCURRENT_OFFERS: usize = 8;
const PIPE_CAPACITY_CHUNKS: usize = 4; // 4 x 64 KiB = 256 KiB hard RAM ceiling per stream
const OFFER_WAIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const COMPLETED_KEEP_TTL: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelayState {
    Waiting,
    Accepted,
    Transferring,
    Done,
    Cancelled,
    Expired,
}

impl RelayState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Accepted => "accepted",
            Self::Transferring => "transferring",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }
}

struct RelayOffer {
    room_id: String,
    sender_id: String,
    name: String,
    size: u64,
    state: RelayState,
    created: Instant,
    finished: Option<Instant>,
    receiver_id: Option<String>,
    receiver_name: Option<String>,
    transferred: Arc<AtomicU64>,
    sha256: Option<String>,
    /// Notifies sender's `/wait` when a receiver accepts or the offer is cancelled.
    accept_tx: Option<oneshot::Sender<std::result::Result<String, String>>>,
    /// Bounded pipe sender handed to `/upload` once receiver connects.
    pipe_tx: Option<mpsc::Sender<std::result::Result<Bytes, std::io::Error>>>,
}

#[derive(Clone, Default)]
pub(super) struct FileRelayHub {
    offers: Arc<Mutex<HashMap<String, RelayOffer>>>,
}

impl FileRelayHub {
    fn sweep(&self) {
        let now = Instant::now();
        if let Ok(mut map) = self.offers.lock() {
            map.retain(|_, o| match o.state {
                RelayState::Waiting => now.duration_since(o.created) < OFFER_WAIT_TIMEOUT,
                RelayState::Accepted | RelayState::Transferring => {
                    now.duration_since(o.created) < Duration::from_secs(6 * 3600)
                }
                RelayState::Done | RelayState::Cancelled | RelayState::Expired => o
                    .finished
                    .map(|t| now.duration_since(t) < COMPLETED_KEEP_TTL)
                    .unwrap_or(false),
            });
        }
    }

    pub(super) fn offer_belongs_to_room(&self, offer_id: &str, room_id: &str) -> bool {
        self.offers
            .lock()
            .ok()
            .and_then(|m| m.get(offer_id).map(|o| o.room_id == room_id))
            .unwrap_or(false)
    }
}

fn sanitize_name(raw: &str) -> String {
    let base = raw
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() && *c != '\0')
        .take(180)
        .collect::<String>();
    let clean = base.trim().trim_matches('.');
    if clean.is_empty() {
        "file.bin".to_owned()
    } else {
        clean.to_owned()
    }
}

async fn authenticate_and_check_room(
    db: Store,
    headers: &HeaderMap,
    room_id: String,
) -> Result<(String, String)> {
    let token = auth::bearer(headers)?;
    tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        let (me, name): (String, String) = conn
            .query_row(
                "SELECT s.account, COALESCE(a.name, a.legacy_label, s.account)
                 FROM sessions s JOIN accounts a ON a.id=s.account
                 WHERE s.token_hash=?1 AND s.expires>?2",
                params![token, now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(auth::unauthorized)?;
        if !member(&conn, &room_id, &me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        super::contacts::ensure_direct_can_interact(&conn, &room_id, &me)?;
        Ok((me, name))
    })
    .await
    .map_err(internal)?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OfferInput {
    room_id: String,
    name: String,
    size: u64,
}

pub(super) async fn offer(
    State(db): State<Store>,
    axum::Extension(hub): axum::Extension<FileRelayHub>,
    axum::Extension(security): axum::Extension<security::HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<OfferInput>,
) -> Result<Json<Value>> {
    if input.size == 0 || input.size > MAX_LIVE_FILE_BYTES {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "在线闪传文件大小必须在 1 B 至 10 GiB 之间",
        ));
    }
    let (me, _) = authenticate_and_check_room(db.clone(), &headers, input.room_id.clone()).await?;
    {
        let db_check = db.clone();
        let rid_check = input.room_id.clone();
        let is_priv = tokio::task::spawn_blocking(move || {
            let conn = db_check.lock().map_err(internal)?;
            super::drive::is_private_drive_room(&conn, &rid_check)
        })
        .await
        .map_err(internal)??;
        if is_priv {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "私密云盘仅自己可见，不支持在线闪传，请直接上传到云盘",
            ));
        }
    }
    security.check_rate("file_relay", &me, 20, 60)?;
    hub.sweep();

    let name = sanitize_name(&input.name);
    let offer_id = format!("fr_{}", random::<18>()?);

    {
        let mut map = hub.offers.lock().map_err(internal)?;
        let active = map
            .values()
            .filter(|o| {
                matches!(
                    o.state,
                    RelayState::Waiting | RelayState::Accepted | RelayState::Transferring
                )
            })
            .count();
        if active >= MAX_CONCURRENT_OFFERS {
            return Err(error(
                StatusCode::TOO_MANY_REQUESTS,
                "当前在线闪传通道已满，请稍后再试",
            ));
        }
        map.insert(
            offer_id.clone(),
            RelayOffer {
                room_id: input.room_id,
                sender_id: me,
                name: name.clone(),
                size: input.size,
                state: RelayState::Waiting,
                created: Instant::now(),
                finished: None,
                receiver_id: None,
                receiver_name: None,
                transferred: Arc::new(AtomicU64::new(0)),
                sha256: None,
                accept_tx: None,
                pipe_tx: None,
            },
        );
    }

    Ok(Json(json!({
        "offer_id": offer_id,
        "name": name,
        "size": input.size,
    })))
}

/// Sender long-polls here until a receiver accepts (clicks "另存为并接收") or cancels/expires.
pub(super) async fn wait_accept(
    State(db): State<Store>,
    axum::Extension(hub): axum::Extension<FileRelayHub>,
    Path(offer_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let room_id = {
        let map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务不存在或已过期"))?;
        o.room_id.clone()
    };
    let (me, _) = authenticate_and_check_room(db, &headers, room_id).await?;

    let rx = {
        let mut map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get_mut(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务不存在或已过期"))?;
        if o.sender_id != me {
            return Err(error(StatusCode::FORBIDDEN, "仅发送方可等待该闪传任务"));
        }
        match o.state {
            RelayState::Accepted | RelayState::Transferring => {
                return Ok(Json(json!({
                    "accepted": true,
                    "receiver_name": o.receiver_name,
                })));
            }
            RelayState::Cancelled | RelayState::Expired | RelayState::Done => {
                return Ok(Json(json!({
                    "accepted": false,
                    "state": o.state.as_str(),
                })));
            }
            RelayState::Waiting => {
                let (tx, rx) = oneshot::channel();
                o.accept_tx = Some(tx);
                rx
            }
        }
    };

    // Guard cancels the offer cleanly if sender disconnects while waiting.
    struct WaitGuard {
        hub: FileRelayHub,
        offer_id: String,
        armed: bool,
    }
    impl Drop for WaitGuard {
        fn drop(&mut self) {
            if self.armed
                && let Ok(mut map) = self.hub.offers.lock()
                && let Some(o) = map.get_mut(&self.offer_id)
                && o.state == RelayState::Waiting
            {
                o.state = RelayState::Cancelled;
                o.finished = Some(Instant::now());
            }
        }
    }
    let mut guard = WaitGuard {
        hub: hub.clone(),
        offer_id: offer_id.clone(),
        armed: true,
    };

    match tokio::time::timeout(OFFER_WAIT_TIMEOUT, rx).await {
        Ok(Ok(Ok(receiver_name))) => {
            guard.armed = false;
            Ok(Json(json!({
                "accepted": true,
                "receiver_name": receiver_name,
            })))
        }
        Ok(Ok(Err(reason))) => {
            guard.armed = false;
            Ok(Json(json!({
                "accepted": false,
                "reason": reason,
            })))
        }
        Ok(Err(_)) => {
            guard.armed = false;
            Ok(Json(json!({
                "accepted": false,
                "reason": "已取消",
            })))
        }
        Err(_) => {
            guard.armed = false;
            if let Ok(mut map) = hub.offers.lock()
                && let Some(o) = map.get_mut(&offer_id)
                && o.state == RelayState::Waiting
            {
                o.state = RelayState::Expired;
                o.finished = Some(Instant::now());
            }
            Ok(Json(json!({
                "accepted": false,
                "reason": "等待超时（10 分钟无人接收）",
            })))
        }
    }
}

/// Receiver connects here to accept & stream the live file directly without touching VPS disk.
pub(super) async fn download(
    State(db): State<Store>,
    axum::Extension(hub): axum::Extension<FileRelayHub>,
    Path(offer_id): Path<String>,
    headers: HeaderMap,
) -> std::result::Result<axum::response::Response, Error> {
    let (room_id, name, size) = {
        let map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务已过期或发送方已离线"))?;
        (o.room_id.clone(), o.name.clone(), o.size)
    };
    let (me, my_name) = authenticate_and_check_room(db, &headers, room_id).await?;

    let (tx, rx) = mpsc::channel::<std::result::Result<Bytes, std::io::Error>>(PIPE_CAPACITY_CHUNKS);
    {
        let mut map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get_mut(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务已过期或发送方已离线"))?;
        if o.state != RelayState::Waiting {
            return Err(error(
                StatusCode::CONFLICT,
                match o.state {
                    RelayState::Accepted | RelayState::Transferring => "该闪传已被接收中",
                    RelayState::Done => "该闪传已完成",
                    _ => "该闪传已取消或发送方已离线",
                },
            ));
        }
        o.state = RelayState::Accepted;
        o.receiver_id = Some(me);
        o.receiver_name = Some(my_name.clone());
        o.pipe_tx = Some(tx);
        if let Some(wake) = o.accept_tx.take() {
            let _ = wake.send(Ok(my_name));
        }
    }

    let stream = futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    let mut resp = (StatusCode::OK, Body::from_stream(stream)).into_response();
    let hdrs = resp.headers_mut();
    hdrs.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(cl) = HeaderValue::from_str(&size.to_string()) {
        hdrs.insert(header::CONTENT_LENGTH, cl);
    }
    let enc = super::media::percent_encode_utf8(&name);
    if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{enc}")) {
        hdrs.insert(header::CONTENT_DISPOSITION, cd);
    }
    hdrs.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    hdrs.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

/// Sender streams raw file bytes directly into the receiver's bounded 256 KiB pipe.
pub(super) async fn upload(
    State(db): State<Store>,
    axum::Extension(hub): axum::Extension<FileRelayHub>,
    Path(offer_id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>> {
    let room_id = {
        let map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务不存在或已取消"))?;
        o.room_id.clone()
    };
    let (me, _) = authenticate_and_check_room(db, &headers, room_id).await?;

    let (pipe_tx, expected_size, counter) = {
        let mut map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get_mut(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务不存在或已取消"))?;
        if o.sender_id != me {
            return Err(error(StatusCode::FORBIDDEN, "仅发送方可推流该闪传任务"));
        }
        let Some(tx) = o.pipe_tx.take() else {
            return Err(error(StatusCode::CONFLICT, "接收方尚未就绪或任务已结束"));
        };
        o.state = RelayState::Transferring;
        (tx, o.size, Arc::clone(&o.transferred))
    };

    let mut stream = body.into_data_stream();
    let mut sent_total: u64 = 0;
    while let Some(chunk_res) = stream.next().await {
        match chunk_res {
            Ok(bytes) => {
                if bytes.is_empty() {
                    continue;
                }
                sent_total = sent_total.saturating_add(bytes.len() as u64);
                if sent_total > expected_size {
                    let _ = pipe_tx
                        .send(Err(std::io::Error::other("upload exceeded declared size")))
                        .await;
                    mark_finished(&hub, &offer_id, RelayState::Cancelled);
                    return Err(error(StatusCode::BAD_REQUEST, "上传字节数超出声明大小"));
                }
                if pipe_tx.send(Ok(bytes)).await.is_err() {
                    mark_finished(&hub, &offer_id, RelayState::Cancelled);
                    return Err(error(StatusCode::GONE, "对方已取消或断开接收"));
                }
                counter.store(sent_total, Ordering::Relaxed);
            }
            Err(_) => {
                let _ = pipe_tx
                    .send(Err(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "sender disconnected",
                    )))
                    .await;
                mark_finished(&hub, &offer_id, RelayState::Cancelled);
                return Err(error(StatusCode::BAD_REQUEST, "发送流中断"));
            }
        }
    }

    if sent_total != expected_size {
        let _ = pipe_tx
            .send(Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "incomplete upload",
            )))
            .await;
        mark_finished(&hub, &offer_id, RelayState::Cancelled);
        return Err(error(StatusCode::BAD_REQUEST, "文件未传输完整"));
    }

    // Drop pipe_tx cleanly so receiver stream hits EOF cleanly.
    drop(pipe_tx);
    mark_finished(&hub, &offer_id, RelayState::Done);
    Ok(Json(json!({ "ok": true, "transferred": sent_total })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SealInput {
    sha256: String,
}

pub(super) async fn seal(
    State(db): State<Store>,
    axum::Extension(hub): axum::Extension<FileRelayHub>,
    Path(offer_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<SealInput>,
) -> Result<Json<Value>> {
    let room_id = {
        let map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务不存在"))?;
        o.room_id.clone()
    };
    let (me, _) = authenticate_and_check_room(db, &headers, room_id).await?;
    let hex = input.sha256.trim().to_ascii_lowercase();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(error(StatusCode::BAD_REQUEST, "SHA-256 校验值无效"));
    }
    if let Ok(mut map) = hub.offers.lock()
        && let Some(o) = map.get_mut(&offer_id)
    {
        if o.sender_id != me {
            return Err(error(StatusCode::FORBIDDEN, "仅发送方可写入校验值"));
        }
        o.sha256 = Some(hex);
    }
    Ok(Json(json!({ "ok": true })))
}

pub(super) async fn cancel(
    State(db): State<Store>,
    axum::Extension(hub): axum::Extension<FileRelayHub>,
    Path(offer_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let room_id = {
        let map = hub.offers.lock().map_err(internal)?;
        let Some(o) = map.get(&offer_id) else {
            return Ok(Json(json!({ "ok": true })));
        };
        o.room_id.clone()
    };
    let _ = authenticate_and_check_room(db, &headers, room_id).await?;
    if let Ok(mut map) = hub.offers.lock()
        && let Some(o) = map.get_mut(&offer_id)
    {
        if let Some(wake) = o.accept_tx.take() {
            let _ = wake.send(Err("已取消".into()));
        }
        o.pipe_tx = None;
        if !matches!(o.state, RelayState::Done) {
            o.state = RelayState::Cancelled;
            o.finished = Some(Instant::now());
        }
    }
    Ok(Json(json!({ "ok": true })))
}

pub(super) async fn status(
    State(db): State<Store>,
    axum::Extension(hub): axum::Extension<FileRelayHub>,
    Path(offer_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let snapshot = {
        let map = hub.offers.lock().map_err(internal)?;
        let o = map
            .get(&offer_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "闪传任务已过期或不存在"))?;
        (
            o.room_id.clone(),
            o.state.as_str().to_owned(),
            o.transferred.load(Ordering::Relaxed),
            o.size,
            o.sha256.clone(),
            o.receiver_name.clone(),
        )
    };
    let _ = authenticate_and_check_room(db, &headers, snapshot.0).await?;
    Ok(Json(json!({
        "state": snapshot.1,
        "transferred": snapshot.2,
        "size": snapshot.3,
        "sha256": snapshot.4,
        "receiver_name": snapshot.5,
    })))
}

fn mark_finished(hub: &FileRelayHub, offer_id: &str, state: RelayState) {
    if let Ok(mut map) = hub.offers.lock()
        && let Some(o) = map.get_mut(offer_id)
    {
        o.state = state;
        o.finished = Some(Instant::now());
        o.pipe_tx = None;
    }
}
