use super::{daemon, dossier};
use serde_json::json;
use std::fs;

struct Workspace(std::path::PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "observer-test-{}",
            crate::server::agent_service::uuid_like()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn inspect_session_aggregates_sqlite_dossier() {
    let root = Workspace::new();
    let conn = crate::server::agent_service::open_db(&root.0).unwrap();
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at,provider_name)
         VALUES ('task-panoramic','Deploy 201 isolation without touching prod 7002','gpt-6.2-sol','completed',1000,61000,'subapi')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_session_meta(task_id,title,workspace) VALUES ('task-panoramic','201 隔离部署','/repo/rag-go')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_task_plans(task_id,turn,steps_json,updated_at) VALUES ('task-panoramic',1,?1,2000)",
        [json!([{"id":"s1","title":"Deploy 201","status":"done"}]).to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_task_pinned_facts(task_id,turn,facts_json,updated_at) VALUES ('task-panoramic',1,?1,2000)",
        [json!(["18133 uses Python 3.12 venv"]).to_string()],
    )
    .unwrap();
    let events = [
        (1, "step/start", json!({"step":1})),
        (2, "program/start", json!({"step":1,"source":"io.edit(...)"})),
        (3, "tool/call", json!({"step":1,"callId":"c1","name":"apply_edits","arguments":json!({"files":[{"path":"test_kg.py"}]}).to_string()})),
        (4, "tool/result", json!({"step":1,"message":{"toolCallId":"c1","isError":true},"meta":{"result":{"error":"old_text not found"}}})),
        (5, "step/start", json!({"step":2})),
        (6, "tool/call", json!({"step":2,"callId":"c2","name":"apply_edits","arguments":json!({"files":[{"path":"test_kg.py"}]}).to_string()})),
        (7, "tool/result", json!({"step":2,"message":{"toolCallId":"c2","isError":true},"meta":{"result":{"error":"old_text not found"}}})),
        (8, "tool/call", json!({"step":2,"callId":"c3","name":"edit_file","arguments":json!({"path":"test_kg.py"}).to_string()})),
        (9, "tool/result", json!({"step":2,"message":{"toolCallId":"c3","isError":false},"meta":{"result":{"path":"test_kg.py","changed":true}}})),
        (10, "tool/call", json!({"step":3,"callId":"c4","name":"ssh__edit_file","arguments":json!({"server_id":"srv-201","path":"/opt/rag/.env"}).to_string()})),
        (11, "tool/result", json!({"step":3,"message":{"toolCallId":"c4","isError":false},"meta":{"result":{"changed":true}}})),
        (12, "tool/call", json!({"step":4,"callId":"c5","name":"ssh__exec","arguments":json!({"server_id":"srv-201","cwd":"/opt/rag","command":"python3 main.py"}).to_string()})),
        (13, "tool/result", json!({"step":4,"message":{"toolCallId":"c5","isError":false},"meta":{"result":{"exit_code":1,"stderr":"ModuleNotFoundError: No module named 'rapidocr'"}}})),
        (14, "tool/call", json!({"step":5,"callId":"c6","name":"ssh__exec","arguments":json!({"server_id":"srv-201","cwd":"/opt/rag","command":"/opt/anydoc/venv/bin/python main.py"}).to_string()})),
        (15, "tool/result", json!({"step":5,"message":{"toolCallId":"c6","isError":false},"meta":{"result":{"exit_code":0,"stdout":"started on 127.0.0.1:18133"}}})),
        (16, "context/usage", json!({"step":5,"cost_amount":0.25})),
        (17, "assistant/message", json!({"step":5,"message":{"content":"All 201 checks passed."}})),
    ];
    for (seq, kind, data) in events {
        conn.execute(
            "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES ('task-panoramic',?1,?2,?3,?4)",
            rusqlite::params![seq, seq * 1000, kind, data.to_string()],
        )
        .unwrap();
    }
    drop(conn);

    let result = dossier::inspect_session(&root.0, &json!({"task_id": "task-panoramic"})).unwrap();
    assert_eq!(result["task"]["status"], "completed");
    assert_eq!(result["task"]["duration_sec"], 60);
    assert_eq!(result["task"]["estimated_cost_usd"], 0.25);
    assert_eq!(
        result["plan"]["pinned_facts"],
        json!(["18133 uses Python 3.12 venv"])
    );
    assert_eq!(result["changed_files"]["local"], json!(["test_kg.py"]));
    assert_eq!(result["changed_files"]["remote"][0]["path"], "/opt/rag/.env");
    assert_eq!(result["failure_clusters"][0]["tool"], "apply_edits");
    assert_eq!(result["failure_clusters"][0]["count"], 2);
    assert_eq!(
        result["environment_signals"]["env_files_touched"],
        json!(["/opt/rag/.env"])
    );
    assert!(
        result["environment_signals"]["cues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str().unwrap_or("").contains("venv/bin/python"))
    );
    assert_eq!(result["winning_commands"][0]["scope"], "remote");
    assert_eq!(result["final_outcome"], "All 201 checks passed.");
    assert_eq!(result["task"]["latest_seq"], 17);
    let tail = result["recent_tail"].as_array().unwrap();
    assert!(!tail.is_empty());
    assert_eq!(tail.last().unwrap()["seq"], 17);
    assert_eq!(tail.last().unwrap()["kind"], "assistant/message");

    let bounded =
        dossier::inspect_session(&root.0, &json!({"task_id": "task-panoramic", "max_recent": 2}))
            .unwrap();
    let bounded_tail = bounded["recent_tail"].as_array().unwrap();
    assert_eq!(bounded_tail.len(), 2);
    assert_eq!(bounded_tail[0]["seq"], 15);
    assert_eq!(bounded_tail[1]["seq"], 17);
}

#[test]
fn inspect_session_tracks_user_instructions_timeline_and_in_flight_tails() {
    let root = Workspace::new();
    let conn = crate::server::agent_service::open_db(&root.0).unwrap();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let task_id = format!("task-live-{}", crate::server::agent_service::uuid_like());
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at,provider_name)
         VALUES (?1,'第1轮：不要改代码，也不要重启服务','gpt-6.2-sol','running',?2,?3,'subapi')",
        rusqlite::params![task_id, now_ms - 600_000, now_ms],
    )
    .unwrap();

    let long_turn1 = format!("第1轮红线不要改代码 {}", "甲".repeat(1200));
    let long_turn3 = format!(
        "第3轮授权修复 anydoc_image_vlm.go 并仅重启 9005 {}",
        "乙".repeat(1200)
    );
    let events = [
        (1, now_ms - 500_000, "turn/start", json!({"turn": 1})),
        (2, now_ms - 499_000, "user/message", json!({"turn": 1, "message": {"role": "user", "content": long_turn1}})),
        (3, now_ms - 450_000, "turn/end", json!({"turn": 1, "reason": {"kind": "completed"}})),
        (4, now_ms - 400_000, "turn/start", json!({"turn": 2})),
        (5, now_ms - 399_000, "user/message", json!({"turn": 2, "message": {"role": "user", "content": [{"type": "text", "text": "第2轮：先排查日志原因"}]}})),
        (6, now_ms - 350_000, "turn/end", json!({"turn": 2, "reason": {"kind": "completed"}})),
        (7, now_ms - 300_000, "turn/start", json!({"turn": 3})),
        (8, now_ms - 299_000, "user/message", json!({"turn": 3, "message": {"role": "user", "content": long_turn3}})),
        (9, now_ms - 250_000, "user/interjection", json!({"text": "补充授权：如果 9005 报错 422 立即停下来查代码"})),
        (10, now_ms - 240_000, "tool/call", json!({"step": 25, "callId": "call_done", "name": "read_file", "arguments": json!({"path": "anydoc_image_vlm.go"}).to_string()})),
        (11, now_ms - 239_000, "tool/result", json!({"step": 25, "message": {"toolCallId": "call_done", "isError": false}, "meta": {"result": {"ok": true}}})),
        (12, now_ms - 200_000, "tool/call", json!({"step": 26, "callId": "call_26", "name": "ssh__exec", "arguments": json!({"server_id": "srv-201", "command": "bash verify.sh"}).to_string()})),
        (13, now_ms - 90_000, "tool/call", json!({"step": 27, "callId": "call_27", "name": "exec_command", "arguments": json!({"cmd": "cargo test"}).to_string()})),
        (14, now_ms - 30_000, "shell/output", json!({"callId": "call_27", "text": "running 2 tests\nFAIL: assertion failed\n"})),
    ];
    for (seq, ts, kind, data) in events {
        conn.execute(
            "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES (?1,?2,?3,?4,?5)",
            rusqlite::params![task_id, seq, ts, kind, data.to_string()],
        )
        .unwrap();
    }
    drop(conn);

    let mut ssh_stream = String::new();
    for i in 1..=35 {
        ssh_stream.push_str(&format!("\x1b[32mline-{i}\x1b[0m\r\n"));
    }
    ssh_stream.push_str("\x1b[31mHTTP 422: selected document does not exist\x1b[0m\r\n");
    crate::server::builtin_plugins::ssh::live::emit_test_chunk(
        &task_id,
        "srv-201",
        ssh_stream.as_bytes(),
    );

    let result = dossier::inspect_session(&root.0, &json!({"task_id": task_id})).unwrap();

    let instructions = result["user_instructions"].as_array().unwrap();
    assert_eq!(instructions.len(), 4);
    assert_eq!(instructions[0]["turn"], 1);
    assert_eq!(instructions[0]["kind"], "user/message");
    assert!(instructions[0]["text"].as_str().unwrap().chars().count() <= 801);
    assert_eq!(instructions[1]["turn"], 2);
    assert_eq!(instructions[2]["turn"], 3);
    assert!(instructions[2]["text"].as_str().unwrap().chars().count() > 1000);
    assert_eq!(instructions[3]["turn"], 3);
    assert_eq!(instructions[3]["kind"], "user/interjection");
    assert_eq!(result["latest_user_instruction"], instructions[3]);
    assert!(
        result["latest_user_instruction"]["text"]
            .as_str()
            .unwrap()
            .contains("422")
    );

    let in_flight = result["in_flight_tools"].as_array().unwrap();
    assert_eq!(in_flight.len(), 2);

    let ssh_call = &in_flight[0];
    assert_eq!(ssh_call["call_id"], "call_26");
    assert_eq!(ssh_call["step"], 26);
    assert_eq!(ssh_call["tool"], "ssh__exec");
    assert!(ssh_call["target"].as_str().unwrap().contains("srv-201"));
    assert!(ssh_call["elapsed_sec"].as_i64().unwrap() >= 190);
    let ssh_tail = ssh_call["tail_lines"].as_array().unwrap();
    assert_eq!(ssh_tail.len(), 30);
    assert_eq!(
        ssh_tail.last().unwrap().as_str().unwrap(),
        "HTTP 422: selected document does not exist"
    );

    let local_call = &in_flight[1];
    assert_eq!(local_call["call_id"], "call_27");
    assert_eq!(local_call["tool"], "exec_command");
    assert!(local_call["elapsed_sec"].as_i64().unwrap() >= 85);
    assert!(local_call["idle_sec"].as_i64().unwrap() >= 25);
    assert_eq!(
        local_call["tail_lines"],
        json!(["running 2 tests", "FAIL: assertion failed"])
    );
}

#[test]
fn observer_session_meta_resolves_watched_task_only_for_observer_kind() {
    let root = Workspace::new();
    let conn = crate::server::agent_service::open_db(&root.0).unwrap();
    conn.execute(
        "INSERT INTO agent_session_meta(task_id,archived,workspace,kind,watched_task_id)
         VALUES ('obs-1',1,'/repo','observer','main-123'),('code-1',0,'/repo','code','main-123')",
        [],
    )
    .unwrap();
    drop(conn);

    assert_eq!(
        crate::context::session_browser::observer_watched_task(&root.0, "obs-1").unwrap(),
        Some("main-123".to_owned())
    );
    assert_eq!(
        crate::context::session_browser::observer_watched_task(&root.0, "code-1").unwrap(),
        None
    );
    assert_eq!(
        crate::context::session_browser::observer_watched_task(&root.0, "missing").unwrap(),
        None
    );
}

#[test]
fn kernel_observer_daemon_persists_config_and_suggestions_without_writing_blueprint() {
    let state_dir = tempfile::TempDir::new().unwrap();
    let project_dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project_dir.path().join("src")).unwrap();
    std::fs::write(project_dir.path().join("src/app.rs"), "fn main() {}\n").unwrap();

    // 1. Durable SQLite config (zero localStorage)
    let default_cfg = daemon::load_config(state_dir.path()).unwrap();
    assert!(!default_cfg.enabled);
    assert!(default_cfg.auto_inspect);
    assert!(!default_cfg.auto_apply_blueprint);

    let updated_cfg = daemon::update_config(
        state_dir.path(),
        daemon::ObserverConfigPatch {
            enabled: Some(true),
            auto_inspect: Some(true),
            auto_apply_blueprint: Some(true),
            provider: Some(Some("gpt-proxy".into())),
            model: Some(Some("gpt-6.2-sol".into())),
            reasoning_effort: None,
            fast_mode: Some(true),
        },
    )
    .unwrap();
    assert!(updated_cfg.enabled);
    assert_eq!(updated_cfg.provider.as_deref(), Some("gpt-proxy"));
    assert_eq!(updated_cfg.model.as_deref(), Some("gpt-6.2-sol"));

    // 2. Seed a main task + linked observer task + observer assistant reply
    let conn = crate::server::agent_service::open_db(state_dir.path()).unwrap();
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('task_main_1','分析应用','gpt-6.2-sol','completed','2026-11-29T00:00:00Z','2026-11-29T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_session_meta(task_id,title,archived,workspace,kind) VALUES ('task_main_1','分析应用',0,?1,'code')",
        [project_dir.path().to_string_lossy().as_ref()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('task_obs_1','复盘','gpt-6.2-sol','completed','2026-11-29T00:00:01Z','2026-11-29T00:00:01Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_session_meta(task_id,title,archived,workspace,kind,watched_task_id) VALUES ('task_obs_1','[观察者] 分析应用',1,?1,'observer','task_main_1')",
        [project_dir.path().to_string_lossy().as_ref()],
    )
    .unwrap();
    let observer_reply = r#"主会话已完成分析。

```observer-suggestion
{"should_interject":true,"action":"interject","severity":"warn","title":"检查并发锁","reason":"发现未持锁","interject":"补上 mutex.lock()"}
```

```blueprint-js namespace=kernel.demo
export class AppEntry {
  static anchors = ['src/app.rs'];
}
```"#;
    let ev_data = serde_json::json!({
        "message": { "role": "assistant", "content": [{ "type": "text", "text": observer_reply }] }
    });
    conn.execute(
        "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES ('task_obs_1',12,1700000000,'assistant/message',?1)",
        [ev_data.to_string()],
    )
    .unwrap();
    drop(conn);

    // 3. Kernel processes finished Observer turn directly:
    //    persists observer-suggestion for live interjection, advances last_applied_seq
    //    for deduplication, and does NOT write any blueprint files.
    let notice =
        daemon::handle_observer_turn_finished_sync(state_dir.path(), "task_obs_1", "task_main_1")
            .unwrap();
    assert!(notice.is_none());

    assert!(!project_dir.path().join(".quickagent/blueprint").exists());

    let link = daemon::load_link(state_dir.path(), "task_main_1").unwrap();
    assert_eq!(link.last_applied_seq, 12);
    assert_eq!(link.latest_suggestion.as_ref().unwrap().title, "检查并发锁");

    // Re-running on same seq remains a clean no-op
    let second =
        daemon::handle_observer_turn_finished_sync(state_dir.path(), "task_obs_1", "task_main_1")
            .unwrap();
    assert!(second.is_none());

    // Dismiss persists in SQLite
    let dismissed = daemon::dismiss_suggestion(
        state_dir.path(),
        "task_main_1",
        &link.latest_suggestion.unwrap().id,
        Some("检查并发锁"),
    )
    .unwrap();
    assert_eq!(dismissed.dismissed_titles, vec!["检查并发锁"]);
}

#[test]
fn observer_draft_next_and_goal_guardrails_work_end_to_end() {
    let state_dir = tempfile::TempDir::new().unwrap();
    let project_dir = tempfile::TempDir::new().unwrap();
    let conn = crate::server::agent_service::open_db(state_dir.path()).unwrap();
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('task_g1','修复单测','gpt-6.2-sol','completed','2026-12-24T00:00:00Z','2026-12-24T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_session_meta(task_id,title,archived,workspace,kind) VALUES ('task_g1','修复单测',0,?1,'code')",
        [project_dir.path().to_string_lossy().as_ref()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('task_obs_g1','观察','gpt-6.2-sol','completed','2026-12-24T00:00:01Z','2026-12-24T00:00:01Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO agent_session_meta(task_id,title,archived,workspace,kind,watched_task_id) VALUES ('task_obs_g1','[观察者] 修复单测',1,?1,'observer','task_g1')",
        [project_dir.path().to_string_lossy().as_ref()],
    )
    .unwrap();

    let push_obs = |seq: i64, text: &str| {
        let ev = serde_json::json!({
            "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] }
        });
        conn.execute(
            "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES ('task_obs_g1',?1,1700000000,'assistant/message',?2)",
            rusqlite::params![seq, ev.to_string()],
        )
        .unwrap();
    };

    // 1. Parse draft_next
    let draft = daemon::parse_observer_suggestion(
        "```observer-suggestion\n{\"should_interject\":true,\"action\":\"draft_next\",\"severity\":\"tip\",\"title\":\"继续跑测试\",\"reason\":\"刚修完代码\",\"interject\":\"运行 cargo test 验证修复\"}\n```",
        10,
    )
    .unwrap();
    assert_eq!(draft.action, "draft_next");
    assert!(draft.should_interject);
    assert_eq!(draft.interject, "运行 cargo test 验证修复");

    // 2. Observer chat starts Goal mode via goal_control + emits auto_continue -> dispatches turn 1/2
    push_obs(
        1,
        "```observer-suggestion\n{\"should_interject\":true,\"action\":\"auto_continue\",\"severity\":\"tip\",\"title\":\"启动代理\",\"reason\":\"开始盯测\",\"interject\":\"先跑 cargo test --lib\",\"goal_control\":{\"op\":\"start\",\"goal\":\"跑通全部单测\",\"max_auto_turns\":2}}\n```",
    );
    let act1 =
        daemon::handle_observer_turn_finished_sync(state_dir.path(), "task_obs_g1", "task_g1")
            .unwrap();
    assert!(matches!(
        act1,
        Some(daemon::ObserverPostTurnAction::AutoContinueMain { ref prompt })
        if prompt == "先跑 cargo test --lib"
    ));
    let link1 = daemon::load_link(state_dir.path(), "task_g1").unwrap();
    assert!(link1.goal.enabled);
    assert_eq!(link1.goal.status, "active");
    assert_eq!(link1.goal.auto_turns_used, 1);

    // 3. Guardrail #2: Duplicate prompt triggers circuit breaker -> need_user + draft_next
    push_obs(
        2,
        "```observer-suggestion\n{\"should_interject\":true,\"action\":\"auto_continue\",\"severity\":\"tip\",\"title\":\"重复\",\"reason\":\"retry\",\"interject\":\"先跑 cargo test --lib\"}\n```",
    );
    let act2 =
        daemon::handle_observer_turn_finished_sync(state_dir.path(), "task_obs_g1", "task_g1")
            .unwrap();
    assert!(act2.is_none());
    let link2 = daemon::load_link(state_dir.path(), "task_g1").unwrap();
    assert!(!link2.goal.enabled);
    assert_eq!(link2.goal.status, "need_user");
    assert_eq!(link2.latest_suggestion.as_ref().unwrap().action, "draft_next");

    // 4. Resume + Guardrail #3: High-risk prompt is intercepted -> need_user + draft_next
    daemon::apply_goal_action(state_dir.path(), "task_g1", "resume", None, Some(2)).unwrap();
    push_obs(
        3,
        "```observer-suggestion\n{\"should_interject\":true,\"action\":\"auto_continue\",\"severity\":\"tip\",\"title\":\"清理\",\"reason\":\"清理\",\"interject\":\"执行 rm -rf /tmp/prod 并发布上线\"}\n```",
    );
    let act3 =
        daemon::handle_observer_turn_finished_sync(state_dir.path(), "task_obs_g1", "task_g1")
            .unwrap();
    assert!(act3.is_none());
    let link3 = daemon::load_link(state_dir.path(), "task_g1").unwrap();
    assert!(!link3.goal.enabled);
    assert_eq!(link3.goal.status, "need_user");
    assert_eq!(link3.latest_suggestion.as_ref().unwrap().severity, "blocker");
    assert_eq!(link3.latest_suggestion.as_ref().unwrap().action, "draft_next");

    // 5. Resume + Guardrail #1: Max auto-turns cap (already used 1, run 2nd -> hit cap on 3rd)
    daemon::apply_goal_action(state_dir.path(), "task_g1", "resume", None, Some(2)).unwrap();
    push_obs(
        4,
        "```observer-suggestion\n{\"should_interject\":true,\"action\":\"auto_continue\",\"severity\":\"tip\",\"title\":\"第二步\",\"reason\":\"继续修复\",\"interject\":\"修复断言失败\"}\n```",
    );
    let act4 =
        daemon::handle_observer_turn_finished_sync(state_dir.path(), "task_obs_g1", "task_g1")
            .unwrap();
    assert!(act4.is_some());
    push_obs(
        5,
        "```observer-suggestion\n{\"should_interject\":true,\"action\":\"auto_continue\",\"severity\":\"tip\",\"title\":\"第三步\",\"reason\":\"超上限\",\"interject\":\"再跑一次全量集成测试\"}\n```",
    );
    let act5 =
        daemon::handle_observer_turn_finished_sync(state_dir.path(), "task_obs_g1", "task_g1")
            .unwrap();
    assert!(act5.is_none());
    let link5 = daemon::load_link(state_dir.path(), "task_g1").unwrap();
    assert!(!link5.goal.enabled);
    assert_eq!(link5.goal.status, "need_user");
    assert!(link5.goal.reason.contains("上限"));

    // 6. Guardrail #4: User preemption pauses active goal immediately
    daemon::apply_goal_action(state_dir.path(), "task_g1", "start", Some("新目标"), Some(5))
        .unwrap();
    daemon::pause_goal_on_user_action(state_dir.path(), "task_g1", "用户已手动接管");
    let link6 = daemon::load_link(state_dir.path(), "task_g1").unwrap();
    assert!(!link6.goal.enabled);
    assert_eq!(link6.goal.status, "paused");
    assert_eq!(link6.goal.reason, "用户已手动接管");
}
