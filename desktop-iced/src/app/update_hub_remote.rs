//! Desktop-side personal remote-control handler (`remote-control-v1`).
//! Bridges mobile QuickAgent commands via Hub relay into this desktop instance safely.

use super::*;
use crate::kernel::hub_remote::{
    RemoteCommand, collect_workspace_diff, desktop_display_name, desktop_node_id,
    list_workspace_files, post_remote_result, read_workspace_file, register_remote_node,
};
use HubAction as A;
use serde_json::{Value, json};
use std::path::PathBuf;

impl QuickAgentApp {
    pub(super) fn poll_hub_remote(&mut self) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };

        let snap = self.build_host_share_snapshot();
        let active_ws = self.state.active_workspace();
        let active_task_id = self.state.active_task_id.clone().unwrap_or_default();
        let running = self.state.is_active_running();

        let sessions: Vec<Value> = self
            .state
            .tasks
            .iter()
            .take(20)
            .map(|t| {
                let title = t
                    .title
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        if t.prompt.trim().is_empty() {
                            "未命名会话"
                        } else {
                            t.prompt.trim()
                        }
                    });
                let ws_name = t
                    .workspace
                    .as_deref()
                    .map(workspace_basename)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "默认工作区".to_owned());
                json!({
                    "task_id": t.task_id,
                    "title": title.chars().take(60).collect::<String>(),
                    "workspace": ws_name,
                    "model": t.model,
                    "status": t.status,
                })
            })
            .collect();

        let pending_approval = self
            .state
            .active_task_id
            .as_deref()
            .and_then(|tid| {
                self.state.cached_approvals.first().map(|ap| {
                    json!({
                        "task_id": tid,
                        "call_id": ap.call_id,
                        "seq": ap.seq,
                        "tool": ap.tool,
                        "command": ap.summary,
                        "reason": ap.review_reason,
                        "once_only": ap.once_only,
                        "allow_project": ap.allow_project,
                    })
                })
            })
            .unwrap_or(Value::Null);

        let body = json!({
            "node_id": desktop_node_id(),
            "name": desktop_display_name(),
            "os": std::env::consts::OS,
            "workspace": workspace_basename(&active_ws),
            "active_task_id": active_task_id,
            "running": running,
            "sessions": sessions,
            "blocks": snap.blocks,
            "pending_approval": pending_approval,
            "edited_files": [],
            "wait_ms": 0,
        });

        Task::perform(
            async move { register_remote_node(dev.server, dev.token, body).await },
            |res| match res {
                Ok(cmds) if !cmds.is_empty() => {
                    let vals = cmds
                        .into_iter()
                        .map(|c| {
                            json!({
                                "req_id": c.req_id,
                                "kind": c.kind,
                                "payload": c.payload,
                            })
                        })
                        .collect();
                    Message::Hub(A::RemoteCommands(vals))
                }
                _ => Message::Hub(A::RemoteCommands(Vec::new())),
            },
        )
    }

    pub(super) fn handle_hub_remote_commands(&mut self, raw_cmds: Vec<Value>) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };
        let ws_root = PathBuf::from(self.state.active_workspace());
        let mut tasks = Vec::new();

        for raw in raw_cmds {
            let Ok(cmd) = serde_json::from_value::<RemoteCommand>(raw) else {
                continue;
            };
            match cmd.kind.as_str() {
                "send_prompt" => {
                    let text = cmd.payload["text"].as_str().unwrap_or("").trim().to_owned();
                    let interject = cmd.payload["interject"].as_bool().unwrap_or(false);
                    if !text.is_empty()
                        && let Some(client) = self.state.client.clone()
                    {
                        let running = self.composer_running(PermissionTarget::Main);
                        let active_tid = self.state.active_task_id.clone();
                        tasks.push(self.dispatch_composer(
                            PermissionTarget::Main,
                            client,
                            active_tid,
                            QueuedPrompt {
                                text,
                                attachments: Vec::new(),
                                context: None,
                            },
                            None,
                            running || interject,
                        ));
                        tasks.push(self.notify_toast("已收到手机端远程指令", false));
                    }
                }
                "stop" => {
                    tasks.push(self.update(Message::CancelRunningTask));
                    tasks.push(self.notify_toast("手机端停止了当前执行", false));
                }
                "switch_session" => {
                    if let Some(tid) = cmd.payload["task_id"].as_str()
                        && !tid.trim().is_empty()
                    {
                        tasks.push(self.update(Message::SelectTask(tid.trim().to_owned())));
                    }
                }
                "new_session" => {
                    tasks.push(self.update(Message::StartNewChat));
                }
                "decide_approval" => {
                    let call_id = cmd.payload["call_id"].as_str().unwrap_or("");
                    let decision = cmd.payload["decision"].as_str().unwrap_or("deny").to_owned();
                    if let Some(tid) = self.state.active_task_id.clone()
                        && let Some(ap) = self
                            .state
                            .cached_approvals
                            .iter()
                            .find(|a| call_id.is_empty() || a.call_id == call_id)
                            .cloned()
                    {
                        let key = ApprovalKey::new(&tid, &ap);
                        tasks.push(self.update(Message::DecideApproval(
                            PermissionTarget::Main,
                            key,
                            decision,
                        )));
                        tasks.push(self.notify_toast("已执行手机端远程审批决定", false));
                    }
                }
                "get_diff" => {
                    let srv = dev.server.clone();
                    let tok = dev.token.clone();
                    let req_id = cmd.req_id.clone();
                    let root = ws_root.clone();
                    tasks.push(Task::future(async move {
                        let res = tokio::task::spawn_blocking(move || collect_workspace_diff(&root))
                            .await
                            .unwrap_or_else(|e| Err(format!("任务失败：{e}")));
                        match res {
                            Ok(data) => post_remote_result(srv, tok, req_id, true, data, String::new()).await,
                            Err(err) => post_remote_result(srv, tok, req_id, false, json!({}), err).await,
                        }
                    }).discard());
                }
                "list_files" => {
                    let srv = dev.server.clone();
                    let tok = dev.token.clone();
                    let req_id = cmd.req_id.clone();
                    let root = ws_root.clone();
                    let query = cmd.payload["query"].as_str().unwrap_or("").to_owned();
                    tasks.push(Task::future(async move {
                        let res = tokio::task::spawn_blocking(move || list_workspace_files(&root, &query))
                            .await
                            .unwrap_or_else(|e| Err(format!("任务失败：{e}")));
                        match res {
                            Ok(data) => post_remote_result(srv, tok, req_id, true, data, String::new()).await,
                            Err(err) => post_remote_result(srv, tok, req_id, false, json!({}), err).await,
                        }
                    }).discard());
                }
                "read_file" => {
                    let srv = dev.server.clone();
                    let tok = dev.token.clone();
                    let req_id = cmd.req_id.clone();
                    let root = ws_root.clone();
                    let path = cmd.payload["path"].as_str().unwrap_or("").to_owned();
                    tasks.push(Task::future(async move {
                        let res = tokio::task::spawn_blocking(move || read_workspace_file(&root, &path))
                            .await
                            .unwrap_or_else(|e| Err(format!("任务失败：{e}")));
                        match res {
                            Ok(data) => post_remote_result(srv, tok, req_id, true, data, String::new()).await,
                            Err(err) => post_remote_result(srv, tok, req_id, false, json!({}), err).await,
                        }
                    }).discard());
                }
                _ => {}
            }
        }
        Task::batch(tasks)
    }
}
