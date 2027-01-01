//! Outbound Hub v2 personal remote-control client & cross-platform workspace diff/file helpers.
//! Never opens listening ports on the desktop; strictly enforces workspace root containment.

use super::hub::{hub_async_client, server_origin};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RemoteCommand {
    pub req_id: String,
    pub kind: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Deserialize)]
struct RegisterReply {
    #[serde(default)]
    commands: Vec<RemoteCommand>,
}

pub(crate) fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

pub(crate) fn normalize_rel_posix(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_owned()
}

pub(crate) fn desktop_node_id() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "desktop".into());
    let clean: String = host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(40)
        .collect();
    format!("pc-{}", if clean.is_empty() { "desktop".into() } else { clean.to_lowercase() })
}

pub(crate) fn desktop_display_name() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let os_tag = if cfg!(target_os = "windows") {
        "Win"
    } else if cfg!(target_os = "macos") {
        "Mac"
    } else {
        "Linux"
    };
    if host.trim().is_empty() {
        format!("{os_tag} 桌面端")
    } else {
        format!("{os_tag} · {}", host.trim())
    }
}

pub(crate) async fn register_remote_node(
    server: String,
    token: String,
    body: Value,
) -> Result<Vec<RemoteCommand>, String> {
    let origin = server_origin(&server)?;
    let client = hub_async_client(&origin, Duration::from_secs(10))?;
    let resp = client
        .post(format!("{origin}/agent/hub/v2/remote/register"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("远控网关心跳失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("远控注册失败（HTTP {}）", resp.status()));
    }
    let parsed: RegisterReply = resp
        .json()
        .await
        .map_err(|e| format!("解析远控指令失败：{e}"))?;
    Ok(parsed.commands)
}

pub(crate) async fn post_remote_result(
    server: String,
    token: String,
    req_id: String,
    ok: bool,
    data: Value,
    error: String,
) {
    let Ok(origin) = server_origin(&server) else {
        return;
    };
    let Ok(client) = hub_async_client(&origin, Duration::from_secs(10)) else {
        return;
    };
    let _ = client
        .post(format!("{origin}/agent/hub/v2/remote/result"))
        .bearer_auth(token)
        .json(&json!({
            "req_id": req_id,
            "ok": ok,
            "data": data,
            "error": error,
        }))
        .send()
        .await;
}

fn hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Runs `git diff --unified=3` in the active workspace and parses structured unified diff files.
pub(crate) fn collect_workspace_diff(workspace_root: &Path) -> Result<Value, String> {
    let clean_root = strip_verbatim_prefix(workspace_root);
    let out = hidden_command("git")
        .arg("-C")
        .arg(&clean_root)
        .args(["diff", "--unified=3", "--no-color"])
        .output()
        .map_err(|e| format!("执行 git diff 失败：{e}"))?;
    let raw = String::from_utf8_lossy(&out.stdout);
    Ok(json!({ "files": parse_unified_diff(&raw) }))
}

pub(crate) fn parse_unified_diff(raw: &str) -> Vec<Value> {
    let mut files: Vec<Value> = Vec::new();
    let mut cur_path = String::new();
    let mut additions: usize = 0;
    let mut deletions: usize = 0;
    let mut lines: Vec<Value> = Vec::new();
    let mut new_line_no: i64 = 0;

    let flush = |files: &mut Vec<Value>,
                 cur_path: &mut String,
                 additions: &mut usize,
                 deletions: &mut usize,
                 lines: &mut Vec<Value>| {
        if !cur_path.is_empty() {
            files.push(json!({
                "path": cur_path.replace('\\', "/"),
                "additions": *additions,
                "deletions": *deletions,
                "diff_lines": std::mem::take(lines),
            }));
            cur_path.clear();
            *additions = 0;
            *deletions = 0;
        }
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush(&mut files, &mut cur_path, &mut additions, &mut deletions, &mut lines);
            if let Some((_, b_part)) = rest.split_once(" b/") {
                cur_path = b_part.trim().to_owned();
            }
            continue;
        }
        if cur_path.is_empty() {
            continue;
        }
        if line.starts_with("index ") || line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }
        if lines.len() >= 180 {
            continue;
        }
        if line.starts_with("@@ ") {
            if let Some(plus_part) = line.split('+').nth(1) {
                let num_str = plus_part.split([',', ' ']).next().unwrap_or("1");
                new_line_no = num_str.parse::<i64>().unwrap_or(1);
            }
            lines.push(json!({ "kind": "header", "line_no": "", "text": line }));
        } else if let Some(body) = line.strip_prefix('+') {
            additions += 1;
            lines.push(json!({ "kind": "add", "line_no": "+", "text": body }));
            new_line_no += 1;
        } else if let Some(body) = line.strip_prefix('-') {
            deletions += 1;
            lines.push(json!({ "kind": "del", "line_no": "-", "text": body }));
        } else if let Some(body) = line.strip_prefix(' ') {
            lines.push(json!({
                "kind": "context",
                "line_no": new_line_no.to_string(),
                "text": body,
            }));
            new_line_no += 1;
        }
    }
    flush(&mut files, &mut cur_path, &mut additions, &mut deletions, &mut lines);
    files
}

/// Lists workspace files safely (skipping heavy build/vcs folders, POSIX `/` paths).
pub(crate) fn list_workspace_files(workspace_root: &Path, query: &str) -> Result<Value, String> {
    let canon_root = strip_verbatim_prefix(
        &std::fs::canonicalize(workspace_root).map_err(|e| format!("无法访问工作区：{e}"))?,
    );
    let q = query.trim().to_lowercase();
    let mut out = Vec::new();
    let mut stack = vec![canon_root.clone()];

    while let Some(dir) = stack.pop() {
        if out.len() >= 160 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        children.sort();
        for path in children {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(
                name,
                ".git" | "target" | "node_modules" | "build" | ".dart_tool" | "dist" | "__pycache__"
            ) {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                let clean = strip_verbatim_prefix(&path);
                if let Ok(rel) = clean.strip_prefix(&canon_root) {
                    let rel_str = normalize_rel_posix(rel);
                    if q.is_empty() || rel_str.to_lowercase().contains(&q) {
                        out.push(rel_str);
                        if out.len() >= 160 {
                            break;
                        }
                    }
                }
            }
        }
    }
    out.sort();
    Ok(json!({ "files": out }))
}

/// Reads a single workspace file strictly contained within `workspace_root`.
pub(crate) fn read_workspace_file(workspace_root: &Path, rel_path: &str) -> Result<Value, String> {
    let clean_rel = rel_path.trim().replace('\\', "/");
    if clean_rel.is_empty() || clean_rel.starts_with('/') || clean_rel.contains("..") {
        return Err("无效的文件路径".into());
    }
    let canon_root = strip_verbatim_prefix(
        &std::fs::canonicalize(workspace_root).map_err(|e| format!("无法访问工作区：{e}"))?,
    );
    let target = canon_root.join(clean_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let canon_target = strip_verbatim_prefix(
        &std::fs::canonicalize(&target).map_err(|_| "文件不存在或无法读取".to_owned())?,
    );
    if canon_target.strip_prefix(&canon_root).is_err() {
        return Err("禁止读取工作区之外的文件".into());
    }
    let raw = std::fs::read(&canon_target).map_err(|e| format!("读取文件失败：{e}"))?;
    let slice = if raw.len() > 128 * 1024 { &raw[..128 * 1024] } else { &raw[..] };
    let text = String::from_utf8_lossy(slice);
    let lines: Vec<String> = text.lines().take(400).map(str::to_owned).collect();
    let truncated = raw.len() > 128 * 1024 || text.lines().count() > 400;
    Ok(json!({
        "path": clean_rel,
        "lines": lines,
        "truncated": truncated,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_verbatim_and_posix_normalization_work() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\D:\enterpriseProject\foo")),
            PathBuf::from(r"D:\enterpriseProject\foo")
        );
        assert_eq!(
            normalize_rel_posix(Path::new(r"src\views\hub_media.rs")),
            "src/views/hub_media.rs"
        );
    }

    #[test]
    fn parse_unified_diff_extracts_hunks() {
        let sample = "\
diff --git a/src/a.rs b/src/a.rs
index 111..222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,2 +10,3 @@ fn demo()
 keep();
-old();
+new_one();
+new_two();
";
        let files = parse_unified_diff(sample);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["path"], "src/a.rs");
        assert_eq!(files[0]["additions"], 2);
        assert_eq!(files[0]["deletions"], 1);
        assert_eq!(files[0]["diff_lines"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn read_workspace_file_blocks_traversal() {
        let dir = std::env::temp_dir();
        assert!(read_workspace_file(&dir, "../secret.txt").is_err());
        assert!(read_workspace_file(&dir, "/etc/passwd").is_err());
    }
}
