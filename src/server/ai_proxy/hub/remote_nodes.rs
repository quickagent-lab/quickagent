//! Memory-only personal multi-device remote control relay (`remote-control-v1`).
//!
//! Strictly owner-scoped (`owner_id == caller_id`): a user's mobile client can discover
//! and command ONLY desktop QuickAgent instances signed into the exact same Hub account.
//! No session transcripts, diffs, or file contents are persisted on the Hub server.

use super::{Result, Store, error, random, run};
use axum::{
    Extension, Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, oneshot};

const NODE_TTL_SECS: u64 = 20;
const MAX_NODES_PER_OWNER: usize = 8;
const MAX_PENDING_COMMANDS: usize = 32;
const MAX_WAIT_MS: u64 = 3_500;
const RPC_TIMEOUT_SECS: u64 = 12;

#[derive(Clone)]
struct QueuedCommand {
    req_id: String,
    kind: String,
    payload: Value,
    created_at: i64,
}

struct NodeEntry {
    owner_id: String,
    node_id: String,
    snapshot: Value,
    last_seen: Instant,
    last_seen_ms: i64,
    queue: VecDeque<QueuedCommand>,
    wake_desktop: Arc<Notify>,
}

#[derive(Default)]
struct Inner {
    /// Keyed by `(owner_id, node_id)`.
    nodes: HashMap<(String, String), NodeEntry>,
    /// Waiting mobile RPC callers keyed by `req_id` -> `(owner_id, sender)`.
    waiters: HashMap<String, (String, oneshot::Sender<Value>)>,
}

#[derive(Clone, Default)]
pub(super) struct RemoteNodeHub(Arc<Mutex<Inner>>);

impl RemoteNodeHub {
    fn prune_stale(inner: &mut Inner) {
        let now = Instant::now();
        inner
            .nodes
            .retain(|_, n| now.duration_since(n.last_seen) < Duration::from_secs(NODE_TTL_SECS));
    }

    pub(super) fn upsert_and_drain(
        &self,
        owner_id: &str,
        node_id: &str,
        snapshot: Value,
        now_ms: i64,
    ) -> std::result::Result<(Vec<Value>, Arc<Notify>), &'static str> {
        let mut inner = self.0.lock().map_err(|_| "远控中继暂不可用")?;
        Self::prune_stale(&mut inner);
        let key = (owner_id.to_owned(), node_id.to_owned());
        if !inner.nodes.contains_key(&key) {
            let owned_count = inner.nodes.keys().filter(|(o, _)| o == owner_id).count();
            if owned_count >= MAX_NODES_PER_OWNER {
                return Err("当前账号在线桌面节点已达上限");
            }
        }
        let entry = inner.nodes.entry(key).or_insert_with(|| NodeEntry {
            owner_id: owner_id.to_owned(),
            node_id: node_id.to_owned(),
            snapshot: json!({}),
            last_seen: Instant::now(),
            last_seen_ms: now_ms,
            queue: VecDeque::new(),
            wake_desktop: Arc::new(Notify::new()),
        });
        entry.snapshot = snapshot;
        entry.last_seen = Instant::now();
        entry.last_seen_ms = now_ms;
        let cmds = Self::drain_entry(entry);
        Ok((cmds, Arc::clone(&entry.wake_desktop)))
    }

    pub(super) fn drain_only(&self, owner_id: &str, node_id: &str) -> Vec<Value> {
        let Ok(mut inner) = self.0.lock() else {
            return Vec::new();
        };
        let key = (owner_id.to_owned(), node_id.to_owned());
        let Some(entry) = inner.nodes.get_mut(&key) else {
            return Vec::new();
        };
        entry.last_seen = Instant::now();
        Self::drain_entry(entry)
    }

    fn drain_entry(entry: &mut NodeEntry) -> Vec<Value> {
        entry
            .queue
            .drain(..)
            .map(|c| {
                json!({
                    "req_id": c.req_id,
                    "kind": c.kind,
                    "payload": c.payload,
                    "created_at": c.created_at,
                })
            })
            .collect()
    }

    pub(super) fn list_for_owner(&self, owner_id: &str) -> Vec<Value> {
        let Ok(mut inner) = self.0.lock() else {
            return Vec::new();
        };
        Self::prune_stale(&mut inner);
        let mut out: Vec<(String, Value)> = inner
            .nodes
            .values()
            .filter(|n| n.owner_id == owner_id)
            .map(|n| {
                let mut v = n.snapshot.clone();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("node_id".into(), json!(n.node_id));
                    obj.insert("online".into(), json!(true));
                    obj.insert("last_seen_ms".into(), json!(n.last_seen_ms));
                }
                (n.node_id.clone(), v)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out.into_iter().map(|(_, v)| v).collect()
    }

    pub(super) fn enqueue_command(
        &self,
        owner_id: &str,
        node_id: &str,
        req_id: String,
        kind: String,
        payload: Value,
        wait_result: bool,
        now_ms: i64,
    ) -> std::result::Result<Option<oneshot::Receiver<Value>>, &'static str> {
        let mut inner = self.0.lock().map_err(|_| "远控中继暂不可用")?;
        Self::prune_stale(&mut inner);
        let key = (owner_id.to_owned(), node_id.to_owned());
        let wake = {
            let Some(entry) = inner.nodes.get_mut(&key) else {
                return Err("目标桌面节点未在线或不属于当前账号");
            };
            if entry.queue.len() >= MAX_PENDING_COMMANDS {
                entry.queue.pop_front();
            }
            entry.queue.push_back(QueuedCommand {
                req_id: req_id.clone(),
                kind,
                payload,
                created_at: now_ms,
            });
            Arc::clone(&entry.wake_desktop)
        };
        let rx = if wait_result {
            let (tx, rx) = oneshot::channel();
            inner.waiters.insert(req_id, (owner_id.to_owned(), tx));
            Some(rx)
        } else {
            None
        };
        drop(inner);
        wake.notify_waiters();
        Ok(rx)
    }

    pub(super) fn complete_result(&self, owner_id: &str, req_id: &str, result: Value) -> bool {
        let Ok(mut inner) = self.0.lock() else {
            return false;
        };
        if let Some((expected_owner, _)) = inner.waiters.get(req_id) {
            if expected_owner != owner_id {
                return false;
            }
        } else {
            return false;
        }
        if let Some((_, tx)) = inner.waiters.remove(req_id) {
            let _ = tx.send(result);
            return true;
        }
        false
    }

    pub(super) fn clear_waiter(&self, req_id: &str) {
        if let Ok(mut inner) = self.0.lock() {
            inner.waiters.remove(req_id);
        }
    }
}

#[derive(Deserialize)]
pub(super) struct RegisterBody {
    node_id: String,
    #[serde(default)]
    node_kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    os: String,
    #[serde(default)]
    workspace: String,
    #[serde(default)]
    workspace_path: String,
    #[serde(default)]
    workspace_root: String,
    #[serde(default)]
    workspaces: Value,
    #[serde(default)]
    active_task_id: String,
    #[serde(default)]
    running: bool,
    #[serde(default)]
    sessions: Value,
    #[serde(default)]
    blocks: Value,
    #[serde(default)]
    pending_approval: Value,
    #[serde(default)]
    edited_files: Value,
    #[serde(default)]
    plan: Value,
    #[serde(default)]
    model: String,
    #[serde(default)]
    models: Value,
    #[serde(default)]
    permission_mode: String,
    #[serde(default)]
    wait_ms: u64,
}

#[derive(Deserialize)]
pub(super) struct CommandBody {
    node_id: String,
    kind: String,
    #[serde(default)]
    payload: Value,
    #[serde(default)]
    wait_result: bool,
}

#[derive(Deserialize)]
pub(super) struct ResultBody {
    req_id: String,
    #[serde(default = "default_true")]
    ok: bool,
    #[serde(default)]
    data: Value,
    #[serde(default)]
    error: String,
}

fn default_true() -> bool {
    true
}

async fn authenticate(db: Store, headers: HeaderMap) -> Result<String> {
    let val = run(db, Some(headers), |_, me, _| Ok(json!({ "me": me }))).await?;
    val.0["me"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "请先登录"))
}

pub(super) async fn register(
    State(db): State<Store>,
    Extension(hub): Extension<RemoteNodeHub>,
    headers: HeaderMap,
    Json(body): Json<RegisterBody>,
) -> Result<Json<Value>> {
    let me = authenticate(db, headers).await?;
    let node_id = body.node_id.trim().to_owned();
    if node_id.is_empty() || node_id.len() > 80 {
        return Err(error(StatusCode::BAD_REQUEST, "无效的节点标识"));
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let node_kind = match body.node_kind.trim() {
        "cloud" => "cloud",
        _ => "desktop",
    };
    let snapshot = json!({
        "node_id": node_id,
        "node_kind": node_kind,
        "name": if body.name.trim().is_empty() {
            if node_kind == "cloud" { "云端 QuickAgent" } else { "桌面 QuickAgent" }
        } else {
            body.name.trim()
        },
        "os": body.os.trim(),
        "workspace": body.workspace.trim(),
        "workspace_path": body.workspace_path.trim(),
        "workspace_root": body.workspace_root.trim(),
        "workspaces": if body.workspaces.is_array() { body.workspaces } else { json!([]) },
        "active_task_id": body.active_task_id.trim(),
        "running": body.running,
        "sessions": if body.sessions.is_array() { body.sessions } else { json!([]) },
        "blocks": if body.blocks.is_array() { body.blocks } else { json!([]) },
        "pending_approval": body.pending_approval,
        "edited_files": if body.edited_files.is_array() { body.edited_files } else { json!([]) },
        "plan": if body.plan.is_array() { body.plan } else { json!([]) },
        "model": body.model.trim(),
        "models": if body.models.is_array() { body.models } else { json!([]) },
        "permission_mode": body.permission_mode.trim(),
    });

    let (mut commands, wake) = hub
        .upsert_and_drain(&me, &node_id, snapshot, now_ms)
        .map_err(|msg| error(StatusCode::TOO_MANY_REQUESTS, msg))?;

    if commands.is_empty() && body.wait_ms > 0 {
        let wait = Duration::from_millis(body.wait_ms.min(MAX_WAIT_MS));
        let _ = tokio::time::timeout(wait, wake.notified()).await;
        commands = hub.drain_only(&me, &node_id);
    }

    Ok(Json(json!({
        "ok": true,
        "commands": commands,
    })))
}

pub(super) async fn list_nodes(
    State(db): State<Store>,
    Extension(hub): Extension<RemoteNodeHub>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let me = authenticate(db, headers).await?;
    let nodes = hub.list_for_owner(&me);
    Ok(Json(json!({
        "ok": true,
        "nodes": nodes,
    })))
}

pub(super) async fn send_command(
    State(db): State<Store>,
    Extension(hub): Extension<RemoteNodeHub>,
    headers: HeaderMap,
    Json(body): Json<CommandBody>,
) -> Result<Json<Value>> {
    let me = authenticate(db, headers).await?;
    let node_id = body.node_id.trim();
    let kind = body.kind.trim();
    if node_id.is_empty() || kind.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "缺少目标节点或指令类型"));
    }
    let req_id = format!("rc_{}", random::<10>()?);
    let now_ms = chrono::Utc::now().timestamp_millis();

    let rx = hub
        .enqueue_command(
            &me,
            node_id,
            req_id.clone(),
            kind.to_owned(),
            body.payload,
            body.wait_result,
            now_ms,
        )
        .map_err(|msg| error(StatusCode::NOT_FOUND, msg))?;

    if let Some(rx) = rx {
        match tokio::time::timeout(Duration::from_secs(RPC_TIMEOUT_SECS), rx).await {
            Ok(Ok(result)) => Ok(Json(result)),
            _ => {
                hub.clear_waiter(&req_id);
                Err(error(
                    StatusCode::GATEWAY_TIMEOUT,
                    "桌面节点响应超时，请确认电脑端 QuickAgent 保持运行",
                ))
            }
        }
    } else {
        Ok(Json(json!({
            "ok": true,
            "req_id": req_id,
            "queued": true,
        })))
    }
}

pub(super) async fn post_result(
    State(db): State<Store>,
    Extension(hub): Extension<RemoteNodeHub>,
    headers: HeaderMap,
    Json(body): Json<ResultBody>,
) -> Result<Json<Value>> {
    let me = authenticate(db, headers).await?;
    let delivered = hub.complete_result(
        &me,
        body.req_id.trim(),
        json!({
            "ok": body.ok,
            "req_id": body.req_id.trim(),
            "data": body.data,
            "error": body.error,
        }),
    );
    Ok(Json(json!({ "ok": true, "delivered": delivered })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn owner_isolation_and_rpc_roundtrip() {
        let hub = RemoteNodeHub::default();
        let (cmds, _) = hub
            .upsert_and_drain(
                "alice",
                "pc-win11",
                json!({"name": "Win11", "workspace": "codex-workspace-mcp"}),
                1000,
            )
            .expect("register alice");
        assert!(cmds.is_empty());

        // Owner sees her own desktop; another account sees nothing.
        assert_eq!(hub.list_for_owner("alice").len(), 1);
        assert!(hub.list_for_owner("bob").is_empty());

        // Bob cannot command Alice's desktop.
        assert!(
            hub.enqueue_command("bob", "pc-win11", "r1".into(), "stop".into(), json!({}), false, 1001)
                .is_err()
        );

        // Alice sends RPC command (wait_result = true), desktop drains and posts result.
        let rx = hub
            .enqueue_command(
                "alice",
                "pc-win11",
                "rc_test1".into(),
                "get_diff".into(),
                json!({}),
                true,
                1002,
            )
            .expect("enqueue")
            .expect("oneshot receiver");

        let drained = hub.drain_only("alice", "pc-win11");
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0]["req_id"], "rc_test1");
        assert_eq!(drained[0]["kind"], "get_diff");

        // Bob cannot hijack Alice's waiter.
        assert!(!hub.complete_result("bob", "rc_test1", json!({"ok": false})));
        // Alice's desktop completes the RPC.
        assert!(hub.complete_result(
            "alice",
            "rc_test1",
            json!({"ok": true, "data": {"files": []}})
        ));
        let reply = rx.await.expect("rpc reply");
        assert_eq!(reply["ok"], true);
    }
}
