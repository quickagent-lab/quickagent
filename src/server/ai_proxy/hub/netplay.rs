//! Authenticated in-memory WebSocket relay for 2P retro-game netplay (`games-netplay-v1`).
//!
//! Uses the exact same binary wire framing as desktop `qa-plugin-nes`:
//! - `0x01` + `seq: u32 LE` + `w: u16 LE` + `h: u16 LE` + raw-deflate RGB24 video frame
//! - `0x02` + `sample_rate: u32 LE` + mono `i16 LE` PCM audio samples
//! - Text JSON for `welcome`, `peer_joined`, `peer_left`, `input`, `ping`, `pong`, `closed`.

use super::{Result, Store, error, random, run};
use axum::{
    Extension, Json,
    extract::{
        Path as Param, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, mpsc};

const MAX_PACKET_BYTES: usize = 256 * 1024;
const MAX_ROOMS: usize = 64;
const ROOM_IDLE_SECS: i64 = 1800;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Default)]
pub(super) struct NetplayHub {
    rooms: Arc<Mutex<HashMap<String, Arc<Mutex<NetplayRoom>>>>>,
}

struct NetplayRoom {
    room_id: String,
    host_account: String,
    host_name: String,
    system: String,
    title: String,
    created_at: i64,
    host_tx: Option<mpsc::Sender<String>>,
    /// Broadcast channel for Host -> Guests (video/audio binary frames + status text).
    guest_tx: broadcast::Sender<Message>,
    /// Currently assigned 2P guest account id & display name (seat 2).
    p2_guest: Option<(String, String)>,
    spectators: usize,
}

#[derive(Deserialize)]
pub(super) struct CreateRoomReq {
    #[serde(default = "default_system")]
    system: String,
    title: String,
}

fn default_system() -> String {
    "nes".to_owned()
}

#[derive(Deserialize)]
pub(super) struct WsQuery {
    #[serde(default)]
    role: String,
    #[serde(default)]
    token: String,
}

async fn auth_account(db: Store, headers: HeaderMap, query_token: Option<&str>) -> Result<(String, String)> {
    let mut hdrs = headers;
    if !hdrs.contains_key(header::AUTHORIZATION)
        && let Some(tok) = query_token.map(str::trim).filter(|s| !s.is_empty())
        && let Ok(val) = HeaderValue::from_str(&format!("Bearer {tok}"))
    {
        hdrs.insert(header::AUTHORIZATION, val);
    }
    let val = run(db, Some(hdrs), |conn, me, _| {
        let name: String = conn
            .query_row(
                "SELECT COALESCE(name, legacy_label, id) FROM accounts WHERE id = ?1",
                [me],
                |r| r.get::<_, String>(0),
            )
            .unwrap_or_else(|_| me.to_owned());
        Ok(json!({ "id": me, "name": name }))
    })
    .await?;
    let id = val.0["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "请先登录"))?;
    let name = val.0["name"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| id.clone());
    Ok((id, name))
}

pub(super) async fn create_room(
    State(db): State<Store>,
    Extension(hub): Extension<NetplayHub>,
    headers: HeaderMap,
    Json(req): Json<CreateRoomReq>,
) -> Result<Json<Value>> {
    let (me, name) = auth_account(db, headers, None).await?;
    let title = req.title.trim();
    if title.is_empty() || title.len() > 160 {
        return Err(error(StatusCode::BAD_REQUEST, "无效的游戏标题"));
    }
    let system = req.system.trim().to_ascii_lowercase();
    if system != "nes" && system != "arcade" {
        return Err(error(StatusCode::BAD_REQUEST, "当前仅支持 NES / 街机联机"));
    }

    let room_id = format!("np_{}", random::<8>()?);
    let (guest_tx, _) = broadcast::channel::<Message>(48);
    let now = now_secs();

    let entry = Arc::new(Mutex::new(NetplayRoom {
        room_id: room_id.clone(),
        host_account: me.clone(),
        host_name: name.clone(),
        system: system.clone(),
        title: title.to_owned(),
        created_at: now,
        host_tx: None,
        guest_tx,
        p2_guest: None,
        spectators: 0,
    }));

    {
        let mut map = hub.rooms.lock().unwrap();
        // Prune stale rooms without a connected host
        map.retain(|_, r| {
            let Ok(g) = r.lock() else { return false };
            g.host_tx.is_some() || (now - g.created_at) < ROOM_IDLE_SECS
        });
        if map.len() >= MAX_ROOMS {
            return Err(error(StatusCode::TOO_MANY_REQUESTS, "当前联机房间已达上限"));
        }
        map.insert(room_id.clone(), entry);
    }

    Ok(Json(json!({
        "ok": true,
        "room_id": room_id,
        "host_name": name,
        "system": system,
        "title": title,
    })))
}

pub(super) async fn connect_ws(
    ws: WebSocketUpgrade,
    State(db): State<Store>,
    Extension(hub): Extension<NetplayHub>,
    Param(room_id): Param<String>,
    Query(query): Query<WsQuery>,
    headers: HeaderMap,
) -> Result<Response> {
    let (account_id, display_name) = auth_account(db, headers, Some(&query.token)).await?;
    let room = {
        let map = hub.rooms.lock().unwrap();
        map.get(&room_id).cloned()
    }
    .ok_or_else(|| error(StatusCode::NOT_FOUND, "联机房间已关闭或不存在"))?;

    let is_host = query.role.eq_ignore_ascii_case("host");
    if is_host {
        let owner = room.lock().unwrap().host_account.clone();
        if owner != account_id {
            return Err(error(StatusCode::FORBIDDEN, "只有房主可以托管该联机房间"));
        }
    }

    Ok(ws
        .max_message_size(MAX_PACKET_BYTES)
        .max_frame_size(MAX_PACKET_BYTES)
        .on_upgrade(move |socket| async move {
            if is_host {
                serve_host(socket, hub, room_id, room).await;
            } else {
                serve_guest(socket, room, account_id, display_name).await;
            }
        }))
}

async fn serve_host(
    socket: WebSocket,
    hub: NetplayHub,
    room_id: String,
    room: Arc<Mutex<NetplayRoom>>,
) {
    let (host_tx, mut host_rx) = mpsc::channel::<String>(64);
    let guest_tx = {
        let mut r = room.lock().unwrap();
        r.host_tx = Some(host_tx);
        r.guest_tx.clone()
    };

    let (mut ws_sink, mut ws_stream) = socket.split();

    let send_task = tokio::spawn(async move {
        while let Some(txt) = host_rx.recv().await {
            if ws_sink.send(Message::Text(txt.into())).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = ws_stream.next().await {
        match msg {
            Message::Binary(bin) => {
                if !bin.is_empty() && bin.len() <= MAX_PACKET_BYTES {
                    let _ = guest_tx.send(Message::Binary(bin));
                }
            }
            Message::Text(txt) => {
                if txt.len() <= 16 * 1024 {
                    let _ = guest_tx.send(Message::Text(txt));
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();

    // Notify all connected guests and remove room
    let _ = guest_tx.send(Message::Text(
        json!({ "type": "closed", "reason": "房主已结束联机" })
            .to_string()
            .into(),
    ));
    if let Ok(mut r) = room.lock() {
        r.host_tx = None;
    }
    if let Ok(mut map) = hub.rooms.lock() {
        map.remove(&room_id);
    }
}

async fn serve_guest(
    socket: WebSocket,
    room: Arc<Mutex<NetplayRoom>>,
    account_id: String,
    display_name: String,
) {
    let (seat, welcome_json, mut guest_rx, host_tx) = {
        let mut r = room.lock().unwrap();
        let seat: u8 = if r.p2_guest.is_none() {
            r.p2_guest = Some((account_id.clone(), display_name.clone()));
            2
        } else {
            r.spectators += 1;
            0
        };
        let welcome = json!({
            "type": "welcome",
            "room_id": r.room_id,
            "seat": seat,
            "system": r.system,
            "title": r.title,
            "host_name": r.host_name,
        })
        .to_string();
        let rx = r.guest_tx.subscribe();
        let htx = r.host_tx.clone();
        (seat, welcome, rx, htx)
    };

    if let Some(htx) = &host_tx {
        let _ = htx.try_send(
            json!({
                "type": "peer_joined",
                "seat": seat,
                "name": display_name,
            })
            .to_string(),
        );
    }

    let (mut ws_sink, mut ws_stream) = socket.split();
    if ws_sink.send(Message::Text(welcome_json.into())).await.is_err() {
        release_guest(&room, seat, &account_id, &display_name);
        return;
    }

    let (direct_tx, mut direct_rx) = mpsc::channel::<Message>(16);

    let send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(direct) = direct_rx.recv() => {
                    if ws_sink.send(direct).await.is_err() {
                        break;
                    }
                }
                res = guest_rx.recv() => {
                    match res {
                        Ok(msg) => {
                            if ws_sink.send(msg).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    while let Some(Ok(msg)) = ws_stream.next().await {
        match msg {
            Message::Text(txt) => {
                if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
                    if kind == "ping" {
                        let t = v.get("t").and_then(Value::as_i64).unwrap_or(0);
                        let _ = direct_tx.try_send(Message::Text(
                            json!({ "type": "pong", "t": t }).to_string().into(),
                        ));
                    } else if kind == "input" && seat == 2 {
                        let mask = v.get("mask").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let htx = room.lock().ok().and_then(|r| r.host_tx.clone());
                        if let Some(htx) = htx {
                            let _ = htx.try_send(
                                json!({ "type": "input", "seat": 2, "mask": mask }).to_string(),
                            );
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
    release_guest(&room, seat, &account_id, &display_name);
}

fn release_guest(
    room: &Arc<Mutex<NetplayRoom>>,
    seat: u8,
    account_id: &str,
    display_name: &str,
) {
    let htx = if let Ok(mut r) = room.lock() {
        if seat == 2 {
            if r.p2_guest
                .as_ref()
                .map(|(id, _)| id == account_id)
                .unwrap_or(false)
            {
                r.p2_guest = None;
            }
        } else {
            r.spectators = r.spectators.saturating_sub(1);
        }
        r.host_tx.clone()
    } else {
        None
    };
    if let Some(htx) = htx {
        let _ = htx.try_send(
            json!({
                "type": "peer_left",
                "seat": seat,
                "name": display_name,
            })
            .to_string(),
        );
    }
}
