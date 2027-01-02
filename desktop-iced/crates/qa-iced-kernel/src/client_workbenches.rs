//! KernelClient HTTP endpoints for SSH, blueprint graphs/playbooks/inbox, workflows, shell setup, and daily reports.

use super::*;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::PathBuf;

impl KernelClient {
    pub fn list_ssh_servers(&self) -> Result<Vec<SshServerItem>> {
        self.get_json("/agent/ssh/servers", true)
    }

    pub fn create_ssh_server(&self, payload: &Value) -> Result<SshServerItem> {
        self.send_json(reqwest::Method::POST, "/agent/ssh/servers", payload, true)
    }

    pub fn delete_ssh_server(&self, id: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http()?
            .delete(format!("{}/agent/ssh/servers/{enc}", self.base_url))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn list_ssh_history(&self, id: &str) -> Result<Vec<SshUsageItem>> {
        let enc = urlencoding::encode(id);
        let raw: Value = self.get_json(&format!("/agent/ssh/servers/{enc}/history"), true)?;
        let list = raw["history"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|u| SshUsageItem {
                        action: u["action"].as_str().unwrap_or("").to_owned(),
                        summary: u["summary"].as_str().unwrap_or("").to_owned(),
                        remote_path: u["remote_path"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        task_id: u["task_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        created_at: u["created_at"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub fn list_ssh_ai_streams(&self) -> Result<Vec<SshAiStreamItem>> {
        let raw: Value = self.get_json("/agent/ssh/ai-streams", true)?;
        let mut list: Vec<SshAiStreamItem> = raw["streams"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|s| SshAiStreamItem {
                        task_id: s["task_id"].as_str().unwrap_or("").to_owned(),
                        server_id: s["server_id"].as_str().unwrap_or("").to_owned(),
                        touched: s["touched"].as_u64().unwrap_or(0),
                        buffered_bytes: s["buffered_bytes"].as_u64().unwrap_or(0) as usize,
                    })
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by(|a, b| b.touched.cmp(&a.touched));
        Ok(list)
    }

    pub fn exec_ssh_command(
        &self,
        id: &str,
        command: &str,
        cwd: Option<&str>,
        approved: bool,
    ) -> Result<(i32, String, String)> {
        let enc = urlencoding::encode(id);
        let mut body = serde_json::json!({
            "command": command,
            "approved": approved,
            "keep_ansi": true,
        });
        if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
            body["cwd"] = Value::String(dir.to_owned());
        }
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/ssh/servers/{enc}/exec"),
            &body,
            true,
        )?;
        let code = raw["exit_code"].as_i64().unwrap_or(0) as i32;
        let stdout = raw["stdout"].as_str().unwrap_or("").to_owned();
        let stderr = raw["stderr"].as_str().unwrap_or("").to_owned();
        Ok((code, stdout, stderr))
    }

    pub fn get_ssh_ai_stream_tail(
        &self,
        task_id: &str,
        server_id: &str,
        max_lines: usize,
    ) -> Result<Vec<String>> {
        let enc_task = urlencoding::encode(task_id);
        let enc_srv = urlencoding::encode(server_id);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/ai-streams/{enc_task}/{enc_srv}/tail?max_lines={max_lines}"),
            true,
        )?;
        Ok(raw["lines"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_ssh_ai_stream_raw_tail(
        &self,
        task_id: &str,
        server_id: &str,
    ) -> Result<Option<String>> {
        let enc_task = urlencoding::encode(task_id);
        let enc_srv = urlencoding::encode(server_id);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/ai-streams/{enc_task}/{enc_srv}/tail?max_lines=200&raw=1"),
            true,
        )?;
        Ok(raw["raw"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned))
    }

    pub fn list_ssh_sftp(&self, id: &str, path: &str) -> Result<(String, Vec<SshSftpEntry>)> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let raw: Value =
            self.get_json(&format!("/agent/ssh/servers/{enc}/sftp/list?path={p}"), true)?;
        let resolved = raw["path"].as_str().unwrap_or(path).to_owned();
        let entries = raw["entries"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|e| SshSftpEntry {
                        name: e["name"].as_str().unwrap_or("").to_owned(),
                        kind: e["kind"].as_str().unwrap_or("file").to_owned(),
                        size: e["size"].as_u64(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok((resolved, entries))
    }

    pub fn preview_ssh_sftp(&self, id: &str, path: &str) -> Result<String> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/servers/{enc}/sftp/preview?path={p}&approved=true"),
            true,
        )?;
        Ok(raw["text"].as_str().unwrap_or("").to_owned())
    }

    pub fn read_ssh_sftp_text(
        &self,
        id: &str,
        path: &str,
        allow_missing: bool,
    ) -> Result<SshRemoteFileRead> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let allow = if allow_missing { "true" } else { "false" };
        let raw: Value = self.get_json(
            &format!(
                "/agent/ssh/servers/{enc}/sftp/read?path={p}&approved=true&allow_missing={allow}"
            ),
            true,
        )?;
        Ok(SshRemoteFileRead {
            path: raw["path"].as_str().unwrap_or(path).to_owned(),
            text: raw["text"].as_str().unwrap_or("").to_owned(),
            size: raw["size"].as_u64().unwrap_or(0),
            exists: raw["exists"].as_bool().unwrap_or(true),
            permissions: raw["permissions"].as_u64().map(|v| v as u32),
        })
    }

    pub fn write_ssh_sftp_text(
        &self,
        id: &str,
        path: &str,
        text: &str,
        create_parents: bool,
    ) -> Result<u64> {
        let enc = urlencoding::encode(id);
        let raw: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/sftp/write"),
            &json!({
                "path": path,
                "text": text,
                "create_parents": create_parents,
                "approved": true,
            }),
            true,
        )?;
        Ok(raw["bytes"].as_u64().unwrap_or(text.len() as u64))
    }

    pub fn update_ssh_server(&self, id: &str, payload: &Value) -> Result<SshServerItem> {
        let enc = urlencoding::encode(id);
        self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/ssh/servers/{enc}"),
            payload,
            true,
        )
    }

    pub fn set_ssh_credential(&self, id: &str, value: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/credential"),
            &json!({ "value": value }),
            true,
        )?;
        Ok(())
    }

    pub fn ssh_sftp_mutate(
        &self,
        id: &str,
        operation: &str,
        path: &str,
        destination: Option<&str>,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let mut body = json!({
            "operation": operation,
            "path": path,
            "approved": true,
        });
        if let Some(dest) = destination {
            body["destination"] = json!(dest);
        }
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/ssh/servers/{enc}/sftp/mutate"),
            &body,
            true,
        )?;
        Ok(())
    }

    pub fn ssh_sftp_upload(
        &self,
        id: &str,
        remote_path: &str,
        local_path: &std::path::Path,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(remote_path);
        let bytes = std::fs::read(local_path)?;
        let resp = self
            .http()?
            .put(format!(
                "{}/agent/ssh/servers/{enc}/sftp/upload?path={p}&approved=true",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .send()?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            bail!("HTTP {status}: {text}");
        }
        Ok(())
    }

    pub fn ssh_sftp_download(&self, id: &str, remote_path: &str) -> Result<Vec<u8>> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(remote_path);
        let resp = self
            .http()?
            .get(format!(
                "{}/agent/ssh/servers/{enc}/sftp/download?path={p}&approved=true",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(resp.bytes()?.to_vec())
    }

    pub fn trust_ssh_host_key(
        &self,
        id: &str,
        trusted: Option<&str>,
        received: &str,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/host-key"),
            &json!({ "trusted": trusted, "received": received }),
            true,
        )?;
        Ok(())
    }

    pub fn test_ssh_server_checked(&self, id: &str) -> Result<Result<SshServerItem, (Option<String>, String)>> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http()?
            .post(format!("{}/agent/ssh/servers/{enc}/test", self.base_url))
            .header("Sec-Fetch-Site", "same-origin")
            .json(&json!({}))
            .send()?;
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        if status.is_success() {
            let srv: SshServerItem = serde_json::from_str(&text)?;
            return Ok(Ok(srv));
        }
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            let received = v["received"]
                .as_str()
                .or_else(|| v["detail"]["received"].as_str())
                .map(str::to_owned);
            if let Some(rec) = received
                && !rec.is_empty()
            {
                let trusted = v["trusted"]
                    .as_str()
                    .or_else(|| v["detail"]["trusted"].as_str())
                    .map(str::to_owned);
                return Ok(Err((trusted, rec)));
            }
            let msg = v["error"]
                .as_str()
                .or_else(|| v["message"].as_str())
                .unwrap_or(&text);
            bail!("{msg}");
        }
        bail!("HTTP {status}: {text}")
    }

    pub fn get_blueprint_task_turns(&self, workspace_root: &str, task_id: &str) -> Result<Vec<BlueprintTurnStatus>> {
        let ws = urlencoding::encode(workspace_root);
        let task = urlencoding::encode(task_id);
        let raw: Value = self.get_json(
            &format!("/agent/blueprint/task-turns?workspace_root={ws}&task_id={task}"),
            true,
        )?;
        Ok(raw["turns"]
            .as_array()
            .map(|turns| {
                turns
                    .iter()
                    .filter_map(|turn| serde_json::from_value(turn.clone()).ok())
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_blueprint_state(&self, workspace_root: &str) -> Result<BlueprintStateSummary> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value = self.get_json(&format!("/api/blueprint/state?workspace_root={ws}"), true)?;
        Ok(BlueprintStateSummary {
            exists: raw["exists"].as_bool().unwrap_or(false),
            module_count: raw["module_count"].as_u64().unwrap_or(0) as usize,
            node_count: raw["node_count"].as_u64().unwrap_or(0) as usize,
            relation_count: raw["relation_count"].as_u64().unwrap_or(0) as usize,
            stale: raw["verify"]["stale"].as_bool().unwrap_or(false),
            pruned_entities: raw["verify"]["pruned_entities"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0),
            drifted_entities: raw["verify"]["drifted_entities"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0),
        })
    }

    pub fn create_workflow_draft(&self, task_id: &str) -> Result<String> {
        let id = urlencoding::encode(task_id);
        let res: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/workflow-drafts"),
            &json!({}),
            false,
        )?;
        Ok(res["title"]
            .as_str()
            .or_else(|| res["id"].as_str())
            .unwrap_or("草稿")
            .to_owned())
    }

    pub fn list_workflow_drafts(&self) -> Result<Vec<WorkflowDraftItem>> {
        let raw: Value = self.get_json("/agent/workflow-drafts", false)?;
        let list = raw["drafts"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|d| WorkflowDraftItem {
                        id: d["id"].as_str().unwrap_or("").to_owned(),
                        title: d["title"]
                            .as_str()
                            .or_else(|| d["name"].as_str())
                            .or_else(|| d["id"].as_str())
                            .unwrap_or("工作流草稿")
                            .to_owned(),
                        summary: d["summary"]
                            .as_str()
                            .or_else(|| d["goal"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        source_task: d["source_task"].as_str().unwrap_or("").to_owned(),
                        chat_task: d["chat_task"].as_str().map(str::to_owned),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub fn get_workflow_draft_files(&self, draft_id: &str) -> Result<Vec<WorkflowDraftFile>> {
        let id = urlencoding::encode(draft_id);
        let raw: Value = self.get_json(&format!("/agent/workflow-drafts/{id}"), false)?;
        let files = raw["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|f| WorkflowDraftFile {
                        path: f["path"].as_str().unwrap_or("").to_owned(),
                        status: f["status"].as_str().unwrap_or("unchanged").to_owned(),
                        original: f["original"].as_str().map(str::to_owned),
                        current: f["current"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(files)
    }

    pub fn get_context_debug(&self, task_id: &str) -> Result<bool> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/context-debug"), false)?;
        Ok(raw["enabled"].as_bool().unwrap_or(false))
    }

    pub fn set_context_debug(&self, task_id: &str, enabled: bool) -> Result<bool> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/tasks/{id}/context-debug"),
            &json!({ "enabled": enabled }),
            false,
        )?;
        Ok(raw["enabled"].as_bool().unwrap_or(enabled))
    }

    pub fn list_request_contexts(&self, task_id: &str) -> Result<Vec<RequestContextMeta>> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/request-contexts"), false)?;
        let items = raw["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| RequestContextMeta {
                        id: it["id"]
                            .as_i64()
                            .or_else(|| it["request_id"].as_i64())
                            .unwrap_or(0),
                        model: it["model"].as_str().unwrap_or("").to_owned(),
                        message_count: it["message_count"].as_u64().unwrap_or(0) as usize,
                        estimated_tokens: it["estimated_input_tokens"]
                            .as_u64()
                            .or_else(|| it["tokens"].as_u64())
                            .unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    pub fn get_request_context(&self, task_id: &str, req_id: i64) -> Result<String> {
        let id = urlencoding::encode(task_id);
        let raw: Value =
            self.get_json(&format!("/agent/tasks/{id}/request-contexts/{req_id}"), false)?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn get_session_programs(&self, task_id: &str) -> Result<Vec<(usize, String)>> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/programs"), false)?;
        let mut out = Vec::new();
        if let Some(turns) = raw["turns"].as_array() {
            for (idx, t) in turns.iter().enumerate() {
                let turn_no = t["turn"].as_u64().map(|n| n as usize).unwrap_or(idx + 1);
                let mut code_parts = Vec::new();
                if let Some(runs) = t["programs"].as_array().or_else(|| t["runs"].as_array()) {
                    for r in runs {
                        if let Some(src) = r["source"].as_str().or_else(|| r["code"].as_str())
                            && !src.trim().is_empty()
                        {
                            code_parts.push(src.to_owned());
                        }
                    }
                } else if let Some(src) = t["source"].as_str().or_else(|| t["code"].as_str()) {
                    code_parts.push(src.to_owned());
                }
                if !code_parts.is_empty() {
                    out.push((turn_no, code_parts.join("\n\n// ---\n\n")));
                }
            }
        }
        Ok(out)
    }

    pub fn open_workflow_draft_chat(&self, draft_id: &str) -> Result<String> {
        let id = urlencoding::encode(draft_id);
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/workflow-drafts/{id}/chat"),
            &json!({}),
            false,
        )?;
        raw["task_id"]
            .as_str()
            .map(str::to_owned)
            .context("missing task_id")
    }

    pub fn verify_blueprint(&self, workspace_root: &str) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value =
            self.get_json(&format!("/api/blueprint/verify?workspace_root={ws}"), true)?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn get_shell_status(&self) -> Result<ShellEnvStatus> {
        let raw: Value = self.get_json("/agent/settings/shell", false)?;
        Ok(parse_shell_status(&raw))
    }

    pub fn detect_shell(&self, path: Option<&str>) -> Result<ShellEnvStatus> {
        let body = match path.filter(|s| !s.trim().is_empty()) {
            Some(p) => json!({ "path": p }),
            None => json!({}),
        };
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/shell/detect",
            &body,
            false,
        )?;
        Ok(parse_shell_status(&raw))
    }

    pub fn start_shell_install(&self) -> Result<String> {
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/shell/install",
            &json!({}),
            false,
        )?;
        Ok(raw["status"].as_str().unwrap_or("已触发安装").to_owned())
    }

    pub fn get_shell_install_status(&self) -> Result<ShellInstallState> {
        let raw: Value = self.get_json("/agent/settings/shell/install", false)?;
        Ok(parse_shell_install_state(&raw))
    }

    pub fn cancel_shell_install(&self) -> Result<()> {
        let resp = self
            .http()?
            .delete(format!("{}/agent/settings/shell/install", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn save_session_as_skill(&self, task_id: &str) -> Result<(String, String)> {
        let id = urlencoding::encode(task_id);
        let draft: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/skill-draft"),
            &json!({}),
            false,
        )?;
        let mut save_payload = draft.clone();
        if let Some(obj) = save_payload.as_object_mut() {
            obj.insert("overwrite".into(), json!(true));
        }
        let saved: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/skills"),
            &save_payload,
            false,
        )?;
        let name = saved["name"]
            .as_str()
            .or_else(|| draft["name"].as_str())
            .unwrap_or("project-skill")
            .to_owned();
        let path = saved["path"].as_str().unwrap_or(".agents/skills").to_owned();
        Ok((name, path))
    }

    pub fn get_daily_report_snapshot(&self, workspace_root: &str) -> Result<DailyReportSnapshot> {
        let status: Value = self
            .get_json("/api/daily-report/status", false)
            .context("无法读取当前内核的日报状态")?;
        let ws = urlencoding::encode(workspace_root);
        let today_act: Value = self
            .get_json(
                &format!("/api/daily-report/today-activity?workspace_root={ws}"),
                false,
            )
            .unwrap_or_default();
        let reports_raw: Value = self
            .get_json("/api/daily-report/reports", false)
            .unwrap_or_default();
        let projects_raw: Value = self
            .get_json("/api/daily-report/projects", false)
            .unwrap_or_default();
        let guide_raw: Value = self
            .get_json("/api/daily-report/guide", false)
            .unwrap_or_default();

        let sess = &status["session"];
        let draft = &status["draft"];
        let first_proj = &draft["projects"][0];
        let today_items = today_act["projects"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|p| {
                        let name = p["project"].as_str().unwrap_or("项目");
                        let sc = p["sessions"].as_array().map(|a| a.len()).unwrap_or(0);
                        let fc = p["files"].as_array().map(|a| a.len()).unwrap_or(0);
                        let cc = p["commits"].as_array().map(|a| a.len()).unwrap_or(0);
                        format!("{name} · {sc} 会话 · {fc} 文件 · {cc} 提交")
                    })
                    .collect()
            })
            .unwrap_or_default();

        let projects_catalog = projects_raw["projects"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| {
                        let name = p["project_name"]
                            .as_str()
                            .or_else(|| p["name"].as_str())?
                            .trim()
                            .to_owned();
                        if name.is_empty() {
                            return None;
                        }
                        let id = p["project_id"]
                            .as_i64()
                            .or_else(|| p["project_id"].as_str().and_then(|s| s.parse().ok()));
                        Some(DailyReportProjectOption { id, name })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let reports: Vec<DailyReportHistoryRow> = reports_raw["rows"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .take(60)
                    .map(|r| {
                        let id = r["id"]
                            .as_str()
                            .map(str::to_owned)
                            .or_else(|| r["id"].as_i64().map(|n| n.to_string()))
                            .unwrap_or_default();
                        let report_date = r["reportDate"]
                            .as_str()
                            .or_else(|| r["report_date"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        let projects: Vec<(Option<i64>, String, String)> = r["projects"]
                            .as_array()
                            .map(|ps| {
                                ps.iter()
                                    .map(|p| {
                                        let pid = p["projectId"]
                                            .as_i64()
                                            .or_else(|| p["project_id"].as_i64())
                                            .or_else(|| {
                                                p["projectId"]
                                                    .as_str()
                                                    .and_then(|s| s.parse().ok())
                                            });
                                        let pname = p["projectName"]
                                            .as_str()
                                            .or_else(|| p["project_name"].as_str())
                                            .unwrap_or("")
                                            .to_owned();
                                        let work = p["workContent"]
                                            .as_str()
                                            .or_else(|| p["work_content"].as_str())
                                            .unwrap_or("")
                                            .to_owned();
                                        (pid, pname, work)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let summary = projects
                            .first()
                            .map(|(_, _, w)| w.clone())
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| r["remark"].as_str().map(str::to_owned))
                            .unwrap_or_default();
                        DailyReportHistoryRow {
                            id,
                            report_date,
                            projects,
                            problems: r["problems"].as_str().unwrap_or("").to_owned(),
                            remark: r["remark"].as_str().unwrap_or("").to_owned(),
                            overtime_hours: r["overtimeHours"]
                                .as_u64()
                                .or_else(|| r["overtime_hours"].as_u64())
                                .unwrap_or(0) as u32,
                            leave_hours: r["leaveHours"]
                                .as_u64()
                                .or_else(|| r["leave_hours"].as_u64())
                                .unwrap_or(0) as u32,
                            reimbursement: r["reimbursement"].as_f64().unwrap_or(0.0),
                            reimbursement_reason: r["reimbursementReason"]
                                .as_str()
                                .or_else(|| r["reimbursement_reason"].as_str())
                                .unwrap_or("")
                                .to_owned(),
                            summary,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let history_rows = reports
            .iter()
            .map(|r| (r.report_date.clone(), r.summary.clone()))
            .collect();

        Ok(DailyReportSnapshot {
            logged_in: sess["logged_in"].as_bool().unwrap_or(false),
            nick_name: sess["nick_name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| sess["user_name"].as_str())
                .unwrap_or("未登录")
                .to_owned(),
            base_url: sess["base_url"].as_str().unwrap_or("").to_owned(),
            draft_date: draft["report_date"]
                .as_str()
                .or_else(|| today_act["date"].as_str())
                .unwrap_or("")
                .to_owned(),
            draft_project: first_proj["project_name"].as_str().unwrap_or("").to_owned(),
            draft_work: first_proj["work_content"].as_str().unwrap_or("").to_owned(),
            draft_problems: draft["problems"].as_str().unwrap_or("").to_owned(),
            draft_remark: draft["remark"].as_str().unwrap_or("").to_owned(),
            draft_reimbursement: draft["reimbursement"].as_f64().unwrap_or(0.0),
            draft_reimbursement_reason: draft["reimbursement_reason"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
            draft_action: draft["action"].as_str().unwrap_or("create").to_owned(),
            draft_report_id: draft["report_id"].as_str().map(str::to_owned),
            overtime_hours: draft["overtime_hours"].as_u64().unwrap_or(0) as u32,
            leave_hours: draft["leave_hours"].as_u64().unwrap_or(0) as u32,
            sessions_count: today_act["totals"]["sessions"].as_u64().unwrap_or(0) as usize,
            files_count: today_act["totals"]["files"].as_u64().unwrap_or(0) as usize,
            commits_count: today_act["totals"]["commits"].as_u64().unwrap_or(0) as usize,
            today_items,
            history_rows,
            reports,
            projects_catalog,
            guide_content: guide_raw["content"].as_str().unwrap_or("").to_owned(),
            guide_path: guide_raw["path"].as_str().unwrap_or("guide.md").to_owned(),
        })
    }

    pub fn daily_report_login(&self, base_url: &str, username: &str, password: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/login",
            &json!({ "base_url": base_url, "username": username, "password": password }),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_login_token(&self, base_url: &str, token: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/login",
            &json!({ "base_url": base_url, "token": token }),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_logout(&self) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/logout",
            &json!({}),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_save_draft(&self, payload: &Value) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            "/api/daily-report/draft",
            payload,
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_submit(&self, payload: &Value) -> Result<()> {
        let is_update = payload["action"].as_str() == Some("update");
        let (method, path) = if is_update {
            (reqwest::Method::PUT, "/api/daily-report/reports/update")
        } else {
            (reqwest::Method::POST, "/api/daily-report/reports")
        };
        let _: Value = self.send_json(method, path, payload, false)?;
        Ok(())
    }

    pub fn daily_report_delete(&self, id: &str) -> Result<()> {
        let eid = urlencoding::encode(id);
        let resp = self
            .http()?
            .delete(format!("{}/api/daily-report/reports/{eid}", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn daily_report_save_guide(&self, content: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            "/api/daily-report/guide",
            &json!({ "content": content }),
            false,
        )?;
        Ok(())
    }

    pub fn fetch_attachment_cached(
        &self,
        task_id: &str,
        attachment_id: &str,
        filename: &str,
    ) -> Result<PathBuf> {
        let tid = urlencoding::encode(task_id);
        let aid = urlencoding::encode(attachment_id);
        let resp = self
            .http()?
            .get(format!(
                "{}/agent/tasks/{tid}/attachments/{aid}",
                self.base_url
            ))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        let bytes = resp.bytes()?;
        let dir = std::env::temp_dir().join("quickagent-iced-att-cache");
        let _ = std::fs::create_dir_all(&dir);
        let safe_name = filename.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        let safe_id = attachment_id.replace(['/', '\\', ':'], "_");
        let out_path = dir.join(format!("{safe_id}_{safe_name}"));
        std::fs::write(&out_path, &bytes)?;
        Ok(out_path)
    }
}
