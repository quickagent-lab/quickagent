//! Reusable desktop automation skills persisted as executable `BP.user.desktop.*` JS modules.
//!
//! Each saved skill is a first-class ES2022 class stored under
//! `<personal_root>/.quickagent/blueprint/modules/user/desktop/<id>.js`, so it:
//! - auto-loads into `BP.user.desktop.<id>` across all chats & projects,
//! - hot-reloads immediately in the same turn,
//! - renders in the Blueprint Workbench as a read-only Chinese step-by-step card
//!   with one-click "让 AI 运行" and "让 AI 调整此模块".

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn personal_blueprint_root(fallback_root: &Path) -> PathBuf {
    std::env::var_os("GROW_CHAT_ASSETS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| fallback_root.to_path_buf())
}

pub(super) fn sanitize_skill_id(raw: &str) -> Result<String> {
    let clean: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('_').to_owned();
    ensure!(
        !trimmed.is_empty() && trimmed.len() <= 48 && trimmed.as_bytes()[0].is_ascii_alphabetic(),
        "skill id must start with an ASCII letter and contain only letters, digits, or underscores: {raw}"
    );
    Ok(trimmed)
}

fn to_pascal_case(id: &str) -> String {
    let mut out = String::new();
    for seg in id.split('_').filter(|s| !s.is_empty()) {
        let mut chars = seg.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        "DesktopSkill".to_owned()
    } else {
        out
    }
}

fn describe_action_zh(action: &Value) -> String {
    match action["op"].as_str().unwrap_or("") {
        "focus" => "置顶并聚焦目标窗口".into(),
        "click" => {
            if let Some(a) = action["anchor"].as_str() {
                format!("点击视觉锚点「{a}」")
            } else {
                format!(
                    "点击窗口位置 ({}, {})",
                    action["x"].as_i64().unwrap_or(0),
                    action["y"].as_i64().unwrap_or(0)
                )
            }
        }
        "double_click" => format!(
            "双击窗口位置 ({}, {})",
            action["x"].as_i64().unwrap_or(0),
            action["y"].as_i64().unwrap_or(0)
        ),
        "right_click" => format!(
            "右键点击 ({}, {})",
            action["x"].as_i64().unwrap_or(0),
            action["y"].as_i64().unwrap_or(0)
        ),
        "type" => {
            let preview: String = action["text"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(24)
                .collect();
            format!("输入文本「{preview}」")
        }
        "keys" => {
            let combo: Vec<&str> = action["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!("按下快捷键 {}", combo.join("+"))
        }
        "wait" => format!("等待 {} 毫秒", action["ms"].as_u64().unwrap_or(200)),
        "scroll" => "滚动页面区域".into(),
        "capture" => "截图确认执行结果".into(),
        other => format!("执行操作 {other}"),
    }
}

fn generate_skill_js(
    id: &str,
    class_name: &str,
    title: &str,
    app_query: &str,
    open_app: &str,
    params: &[String],
    steps_zh: &[String],
    actions: &[Value],
) -> Result<String> {
    let summary_json = serde_json::to_string(title)?;
    let mut tags = vec!["desktop".to_owned(), "skill".to_owned()];
    if !app_query.trim().is_empty() {
        tags.push(app_query.trim().to_owned());
    }
    let tags_json = serde_json::to_string(&tags)?;
    let rules: Vec<String> = steps_zh
        .iter()
        .enumerate()
        .map(|(i, s)| format!("步骤 {}: {}", i + 1, s.trim()))
        .collect();
    let rules_json = serde_json::to_string(&rules)?;
    let app_query_json = serde_json::to_string(app_query)?;
    let open_app_json = serde_json::to_string(open_app)?;
    let actions_json = serde_json::to_string_pretty(actions)?;
    let params_doc = if params.is_empty() {
        String::new()
    } else {
        format!("（参数: {}）", params.join(", "))
    };
    let method_comment = format!("{title}{params_doc}").replace("*/", "* /");

    Ok(format!(
        r#"/**
 * 桌面自动化技能：{title}
 * 调用方式：new BP.user.desktop.{id}.{class_name}().run({{ ... }})
 */
export class {class_name} {{
  static entity_kind = "workflow";
  static summary = {summary_json};
  static tags = {tags_json};
  static rules = {rules_json};

  /** {method_comment} */
  run(params = {{}}) {{
    const appQuery = {app_query_json};
    const openTarget = {open_app_json};
    const fill = (raw) => {{
      if (typeof raw !== "string") return raw;
      return raw.replace(/\{{\{{\s*([a-zA-Z0-9_]+)\s*\}}\}}/g, (_, k) =>
        Object.hasOwn(params, k) && params[k] != null ? String(params[k]) : ""
      );
    }};
    let win = null;
    if (appQuery) {{
      const found = desktop.list_windows({{ query: appQuery }});
      win = found && Array.isArray(found.windows) ? found.windows[0] : null;
    }}
    if (!win && openTarget) {{
      desktop.open_app({{ target: fill(openTarget) }});
      if (appQuery) {{
        const retry = desktop.list_windows({{ query: appQuery }});
        win = retry && Array.isArray(retry.windows) ? retry.windows[0] : null;
      }}
    }}
    const rawActions = {actions_json};
    const resolvedActions = rawActions.map((step) => {{
      const next = Object.assign({{}}, step);
      if (typeof next.text === "string") next.text = fill(next.text);
      return next;
    }});
    const payload = {{ actions: resolvedActions, capture_on_failure: true }};
    if (win && win.window_id) payload.window_id = win.window_id;
    const result = desktop.act(payload);
    return {{
      ok: Boolean(result && result.ok !== false),
      skill: "BP.user.desktop.{id}.{class_name}",
      window: win ? win.title : null,
      result,
    }};
  }}
}}
"#
    ))
}

pub(super) fn save_skill(root: &Path, args: &Value) -> Result<Value> {
    let id = sanitize_skill_id(args["id"].as_str().context("id is required")?)?;
    let title = args["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .context("title is required")?;
    let actions = args["actions"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= super::MAX_ACT_STEPS)
        .context("actions must be a non-empty array of desktop.act steps (max 32)")?;
    let app_query = args["app_query"].as_str().unwrap_or("").trim();
    let open_app = args["open_app"].as_str().unwrap_or("").trim();
    let params: Vec<String> = args["params"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    let steps_zh: Vec<String> = match args["steps_zh"].as_array() {
        Some(list) if !list.is_empty() => list
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => actions.iter().map(describe_action_zh).collect(),
    };

    let class_name = to_pascal_case(&id);
    let namespace = format!("user.desktop.{id}");
    let code = generate_skill_js(
        &id, &class_name, title, app_query, open_app, &params, &steps_zh, actions,
    )?;

    let target_root = personal_blueprint_root(root);
    let rel_file = crate::server::builtin_plugins::blueprint::upsert_js_module_file(
        &target_root,
        &namespace,
        &code,
    )?;

    Ok(json!({
        "ok": true,
        "id": id,
        "namespace": namespace,
        "class_name": class_name,
        "title": title,
        "steps_zh": steps_zh,
        "rel_file": rel_file,
        "usage": format!("new BP.{namespace}.{class_name}().run({{}})"),
    }))
}

pub(super) fn list_skills(root: &Path) -> Result<Value> {
    let target_root = personal_blueprint_root(root);
    let skills = crate::server::builtin_plugins::blueprint::list_modules_by_prefix(
        &target_root,
        "user.desktop.",
    )?;
    Ok(json!({
        "ok": true,
        "count": skills.len(),
        "skills": skills,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent_program::{Action, Runtime, State, libraries, runtime::ActionKind};

    #[test]
    fn desktop_save_skill_generates_executable_bp_user_desktop_module() {
        let personal = tempfile::TempDir::new().unwrap();
        let saved = save_skill(
            personal.path(),
            &json!({
                "id": "meeting_note",
                "title": "一键新建会议纪要",
                "app_query": "记事本",
                "params": ["topic"],
                "steps_zh": ["激活记事本窗口", "粘贴会议主题并截图确认"],
                "actions": [
                    { "op": "focus" },
                    { "op": "type", "text": "# {{topic}}", "paste": true },
                    { "op": "capture", "ruler": true }
                ]
            }),
        )
        .unwrap();
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["namespace"], "user.desktop.meeting_note");
        assert_eq!(saved["class_name"], "MeetingNote");

        let listed = list_skills(personal.path()).unwrap();
        assert_eq!(listed["count"], 1);
        assert_eq!(listed["skills"][0]["title"], "一键新建会议纪要");

        // Preload into qa-agent-vm as BP.user.desktop.meeting_note and execute with parameter substitution!
        let bundle = crate::server::builtin_plugins::blueprint::turn_vm_bundle_with_personal(
            None,
            Some(personal.path()),
            false,
        )
        .expect("personal bundle");
        let mut libs = libraries::builtin();
        libs.insert(
            "desktop".into(),
            std::collections::BTreeMap::from([
                ("list_windows".into(), "desktop__list_windows".into()),
                ("act".into(), "desktop__act".into()),
                ("open_app".into(), "desktop__open_app".into()),
            ]),
        );
        let mut vm = Runtime::new_repl(libs.clone()).unwrap();
        let report = crate::runtime::agent_program::runtime::blueprint::preload(&mut vm, &libs, &bundle);
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        assert!(report.namespaces.contains(&"user.desktop.meeting_note".to_owned()));

        vm.prepare_segment(
            "return new BP.user.desktop.meeting_note.MeetingNote().run({ topic: 'Q1复盘' });",
            libs,
            false,
        )
        .unwrap();

        let State::Action(Action { id, kind: ActionKind::Tool { name, args }, .. }) = vm.next() else {
            panic!("expected desktop__list_windows");
        };
        assert_eq!(name, "desktop__list_windows");
        assert_eq!(args["query"], "记事本");
        vm.resume_action(&id, json!({ "windows": [{ "window_id": "w-1", "title": "无标题 - 记事本" }] }), false).unwrap();

        let State::Action(Action { id, kind: ActionKind::Tool { name, args }, .. }) = vm.next() else {
            panic!("expected desktop__act");
        };
        assert_eq!(name, "desktop__act");
        assert_eq!(args["window_id"], "w-1");
        assert_eq!(args["actions"][1]["text"], "# Q1复盘");
        vm.resume_action(&id, json!({ "ok": true, "completed_steps": 3 }), false).unwrap();

        match vm.next() {
            State::Returned(v) => {
                assert_eq!(v["ok"], true);
                assert_eq!(v["window"], "无标题 - 记事本");
            }
            other => panic!("expected Returned, got {other:?}"),
        }
    }
}
