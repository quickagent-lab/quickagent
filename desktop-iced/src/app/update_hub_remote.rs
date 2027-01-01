//! Desktop-side personal remote-control handler (`remote-control-v1`).
//! Bridges mobile QuickAgent commands via Hub relay into this desktop instance safely.

use super::*;
use crate::kernel::hub_remote::{
    RemoteCommand, collect_workspace_diff, desktop_display_name, desktop_node_id,
    list_workspace_files, post_remote_result, read_workspace_file, register_remote_node,
};
use HubAction as A;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

static REMOTE_POLL_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn is_internal_background_task(task_id: &str, title: Option<&str>) -> bool {
    if task_id.starts_with("task_archivist_") || task_id.starts_with("archivist_") {
        return true;
    }
    matches!(
        title.map(str::trim),
        Some("Blueprint Archivist") | Some("Archivist")
    )
}

fn serialize_plan_steps(steps: &[PlanStepItem]) -> Vec<Value> {
    steps
        .iter()
        .map(|s| {
            json!({
                "title": s.title,
                "status": s.status,
                "note": s.note.as_deref().unwrap_or(""),
                "substeps": serialize_plan_steps(&s.substeps),
            })
        })
        .collect()
}

fn truncate_remote_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

impl QuickAgentApp {
    fn build_remote_transcript_blocks(&self) -> Vec<Value> {
        let total = self.state.transcript_blocks.len();
        // Keep ALL user / assistant / error turns (so long chats never lose history),
        // while keeping tool details only for the last 40 raw blocks to stay compact.
        let recent_tool_cutoff = total.saturating_sub(40);
        let mut out = Vec::new();
        for (idx, blk) in self.state.transcript_blocks.iter().enumerate() {
            match blk {
                TranscriptBlock::User {
                    text, interjection, ..
                } => {
                    out.push(json!({
                        "role": "user",
                        "label": if *interjection { "插话" } else { "用户" },
                        "text": truncate_remote_str(text, 4000),
                        "status": "",
                        "streaming": false,
                    }));
                }
                TranscriptBlock::Assistant {
                    text,
                    streaming,
                    tool_progress,
                    ..
                } => {
                    let body = if !text.trim().is_empty() {
                        truncate_remote_str(text, 12000)
                    } else if let Some(tp) = tool_progress {
                        truncate_remote_str(tp, 500)
                    } else if *streaming {
                        "正在思考并生成回复…".into()
                    } else {
                        continue;
                    };
                    out.push(json!({
                        "role": "assistant",
                        "label": "QuickAgent",
                        "text": body,
                        "status": if *streaming { "streaming" } else { "done" },
                        "streaming": *streaming,
                    }));
                }
                TranscriptBlock::Tool {
                    name,
                    status,
                    result_preview,
                    ..
                } => {
                    if idx < recent_tool_cutoff && name != "plan_set" && name != "plan_update" {
                        continue;
                    }
                    out.push(json!({
                        "role": "tool",
                        "label": truncate_remote_str(name, 80),
                        "text": truncate_remote_str(result_preview, 600),
                        "status": status,
                        "streaming": status == "running",
                    }));
                }
                TranscriptBlock::Subagent {
                    title,
                    status,
                    summary,
                    ..
                } => {
                    if idx < recent_tool_cutoff {
                        continue;
                    }
                    out.push(json!({
                        "role": "tool",
                        "label": format!("子任务 · {}", truncate_remote_str(title, 60)),
                        "text": truncate_remote_str(summary, 500),
                        "status": status,
                        "streaming": status == "running",
                    }));
                }
                TranscriptBlock::TurnError { message, .. } => {
                    out.push(json!({
                        "role": "error",
                        "label": "执行异常",
                        "text": truncate_remote_str(message, 1500),
                        "status": "error",
                        "streaming": false,
                    }));
                }
                TranscriptBlock::ObserverCard { .. } => {}
            }
        }
        if out.len() > 240 {
            out.drain(..out.len() - 240);
        }
        out
    }

    pub(super) fn poll_hub_remote(&mut self, long_poll: bool) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };
        if long_poll
            && REMOTE_POLL_IN_FLIGHT
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return Task::none();
        }
        if !long_poll {
            REMOTE_POLL_IN_FLIGHT.store(true, Ordering::SeqCst);
        }

        let remote_blocks = self.build_remote_transcript_blocks();
        let plan_steps = serialize_plan_steps(&self.state.cached_plan);
        let active_ws = self.state.active_workspace();
        let active_task_id = self.state.active_task_id.clone().unwrap_or_default();
        let running = self.state.is_active_running();
        let active_model = self
            .state
            .active_task_id
            .as_deref()
            .and_then(|tid| self.state.tasks.iter().find(|t| t.task_id == tid))
            .map(|t| t.model.clone())
            .filter(|m| !m.trim().is_empty())
            .or_else(|| {
                self.state
                    .settings_summary
                    .as_ref()
                    .map(|s| s.orchestrator_model.clone())
                    .filter(|m| !m.trim().is_empty())
            })
            .unwrap_or_default();
        let models: Vec<Value> = self
            .state
            .settings_summary
            .as_ref()
            .map(|s| {
                s.models
                    .iter()
                    .map(|m| {
                        json!({
                            "provider_id": m.provider_id,
                            "provider_name": m.provider_name,
                            "model_id": m.model_id,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let sessions: Vec<Value> = self
            .state
            .tasks
            .iter()
            .filter(|t| !is_internal_background_task(&t.task_id, t.title.as_deref()))
            .take(30)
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
            "blocks": remote_blocks,
            "plan": plan_steps,
            "model": active_model,
            "models": models,
            "pending_approval": pending_approval,
            "edited_files": [],
            "wait_ms": if long_poll { 2800 } else { 0 },
        });

        Task::perform(
            async move {
                let res = register_remote_node(dev.server, dev.token, body).await;
                REMOTE_POLL_IN_FLIGHT.store(false, Ordering::SeqCst);
                res
            },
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
                        tasks.push(Task::perform(
                            async {
                                tokio::time::sleep(std::time::Duration::from_millis(450)).await;
                            },
                            |_| Message::Hub(A::RemoteTick),
                        ));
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
                        tasks.push(Task::perform(
                            async {
                                tokio::time::sleep(std::time::Duration::from_millis(280)).await;
                            },
                            |_| Message::Hub(A::RemoteTick),
                        ));
                    }
                }
                "new_session" => {
                    tasks.push(self.update(Message::StartNewChat));
                    tasks.push(Task::perform(
                        async {
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        },
                        |_| Message::Hub(A::RemoteTick),
                    ));
                }
                "set_model" => {
                    let model = cmd.payload["model"].as_str().unwrap_or("").trim().to_owned();
                    let provider_hint = cmd.payload["provider"].as_str().unwrap_or("").trim().to_owned();
                    if !model.is_empty() {
                        let provider = if !provider_hint.is_empty() {
                            provider_hint
                        } else {
                            self.state
                                .settings_summary
                                .as_ref()
                                .and_then(|s| s.find_model("", &model))
                                .map(|m| m.provider_id.clone())
                                .unwrap_or_default()
                        };
                        tasks.push(self.update(Message::SelectModel(provider, model)));
                        tasks.push(Task::perform(
                            async {
                                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            },
                            |_| Message::Hub(A::RemoteTick),
                        ));
                    }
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
