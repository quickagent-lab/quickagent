use super::*;
use futures::StreamExt;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn direct_operations_and_broadcast_work_without_binding_http() {
    let dir = tempfile::tempdir().unwrap();
    let mut options = EmbeddedKernelOptions::new(dir.path().to_path_buf());
    options.restore_external_plugins = false;
    options.config_path = Some(dir.path().join("config/providers.yml"));
    let kernel = EmbeddedKernel::start(options).await.unwrap();
    assert!(!kernel.0.loopback.initialized());
    assert_eq!(kernel.get_server_info().await["ready"], false);
    assert!(kernel.get_settings().await.unwrap().is_object());

    let root = kernel.0.services.agent.workspace.root();
    let conn = agent_service::open_db(root).unwrap();
    conn.execute("UPDATE agent_projects SET title='sample project'", []).unwrap();
    conn.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('task','sample chat','','running',1,1)", []).unwrap();
    drop(conn);
    let (projects, tasks) = tokio::join!(kernel.list_projects(), kernel.list_tasks(20));
    assert_eq!(projects.unwrap()[0]["title"], "sample project");
    assert_eq!(tasks.unwrap()[0]["task_id"], "task");
    let mut events = kernel.subscribe_task_events("task", -1);
    let message = agent_service::emit(root, "task", "turn/start", json!({"turn": 1}),);
    let next = tokio::time::timeout(Duration::from_secs(1), events.next());
    let (write, received) = tokio::join!(message, next);
    write.unwrap();
    let event = received.unwrap().unwrap();
    assert_eq!(event.kind, "turn/start");
    let page = kernel.get_task_events("task", None).await.unwrap();
    assert_eq!(page.high_water, Some(event.seq));
    let tree = kernel.get_task_event_tree("task", None, page.high_water, None, Some(1)).await.unwrap();
    assert_eq!(tree["entries"][0]["kind"], "turn");
    assert_eq!(tree["entries"][0]["seq"], event.seq);
    assert_eq!(page.events[0].kind, event.kind);
    assert!(kernel.get_task_events("task", Some(event.seq)).await.unwrap().events.is_empty());
    assert!(kernel.send_message("task", json!({"prompt":"hi"})).await.is_err());
    kernel.cancel_task("task").await.unwrap();
    kernel.cancel_task("task").await.unwrap();
    assert_eq!(kernel.list_tasks(20).await.unwrap()[0]["status"], "cancelled");
    assert!(!kernel.0.loopback.initialized());
}

#[tokio::test]
async fn orphan_recovery_does_not_compact_terminal_history_before_start_returns() {
    let dir = tempfile::tempdir().unwrap();
    let conn = agent_service::open_db(dir.path()).unwrap();
    for (task, status) in [("orphan", "running"), ("terminal", "completed")] {
        conn.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES (?1,'chat','',?2,1,1)", [task, status]).unwrap();
    }
    conn.execute("INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES ('terminal',0,1,'assistant/delta','{}')", []).unwrap();
    drop(conn);
    let lock = agent_service::acquire_service_lock_and_recover(dir.path()).await.unwrap();
    assert!(lock.is_some());
    let conn = agent_service::open_db(dir.path()).unwrap();
    let status: String = conn.query_row("SELECT status FROM agent_tasks WHERE id='orphan'", [], |r| r.get(0)).unwrap();
    assert_eq!(status, "interrupted");
    let remaining: i64 = conn.query_row("SELECT COUNT(*) FROM agent_task_events WHERE task_id='terminal'", [], |r| r.get(0)).unwrap();
    assert_eq!(remaining, 1);
}

#[tokio::test]
async fn task_events_preview_cache_and_tail_pagination_keep_tool_pairs_intact() {
    let dir = tempfile::tempdir().unwrap();
    let mut options = EmbeddedKernelOptions::new(dir.path().to_path_buf());
    options.restore_external_plugins = false;
    options.config_path = Some(dir.path().join("config/providers.yml"));
    let kernel = EmbeddedKernel::start(options).await.unwrap();

    let root = kernel.0.services.agent.workspace.root();
    let conn = agent_service::open_db(root).unwrap();
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('big','perf chat','','completed',1,1)",
        [],
    )
    .unwrap();
    drop(conn);

    // Emit 2 turns: turn 1 has a user message + huge 64KB tool/result; turn 2 has user + tool pair + assistant.
    agent_service::emit(root, "big", "turn/start", json!({"turn": 1})).await.unwrap();
    agent_service::emit(root, "big", "user/message", json!({"turn": 1, "text": "first question"})).await.unwrap();
    agent_service::emit(root, "big", "tool/call", json!({"turn": 1, "callId": "c1", "name": "read_file"})).await.unwrap();
    let huge_text = "x".repeat(64 * 1024);
    agent_service::emit(
        root,
        "big",
        "tool/result",
        json!({
            "turn": 1,
            "message": { "toolCallId": "c1", "content": [{ "type": "text", "text": huge_text }] },
            "meta": { "result": { "status": "ok", "blob": "y".repeat(32 * 1024) } }
        }),
    )
    .await
    .unwrap();
    agent_service::emit(root, "big", "assistant/message", json!({"turn": 1, "text": "first answer"})).await.unwrap();
    agent_service::emit(root, "big", "turn/end", json!({"turn": 1})).await.unwrap();

    agent_service::emit(root, "big", "turn/start", json!({"turn": 2})).await.unwrap();
    agent_service::emit(root, "big", "user/message", json!({"turn": 2, "text": "second question"})).await.unwrap();
    agent_service::emit(root, "big", "tool/call", json!({"turn": 2, "callId": "c2", "name": "grep"})).await.unwrap();
    agent_service::emit(
        root,
        "big",
        "tool/result",
        json!({
            "turn": 2,
            "message": { "toolCallId": "c2", "content": [{ "type": "text", "text": "z".repeat(40 * 1024) }] }
        }),
    )
    .await
    .unwrap();
    agent_service::emit(root, "big", "assistant/message", json!({"turn": 2, "text": "second answer"})).await.unwrap();
    agent_service::emit(root, "big", "turn/end", json!({"turn": 2})).await.unwrap();

    // 1. Both large tool/result rows must already have cached previews written at insert time.
    let conn = agent_service::open_db(root).unwrap();
    let cached_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM agent_task_event_previews WHERE task_id='big'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cached_count, 2);

    // 2. Tail window of 3 rows ends inside turn 2's tool/result -> must auto-extend to include matching tool/call `c2`!
    let tail = kernel.get_task_events_page("big", None, None, Some(3)).await.unwrap();
    assert!(tail.has_more);
    assert!(tail.oldest_seq.is_some());
    assert!(tail.high_water.is_some());
    assert!(
        tail.events.iter().any(|e| e.kind == "tool/call" && e.data.get().contains("\"c2\"")),
        "tail window must keep matching tool/call paired with its tool/result"
    );
    let c2_res = tail.events.iter().find(|e| e.kind == "tool/result").unwrap();
    let c2_val: serde_json::Value = serde_json::from_str(c2_res.data.get()).unwrap();
    assert_eq!(c2_val["truncated"], true);
    assert!(c2_val["full_bytes"].as_u64().unwrap() > 40 * 1024);

    // 3. Simulate a legacy database with empty preview table -> reading earlier page lazily backfills preview cache!
    conn.execute("DELETE FROM agent_task_event_previews WHERE task_id='big'", []).unwrap();
    drop(conn);

    let older = kernel
        .get_task_events_page("big", None, tail.oldest_seq, Some(20))
        .await
        .unwrap();
    assert!(!older.has_more);
    assert!(older.events.iter().any(|e| e.kind == "user/message" && e.data.get().contains("first question")));
    let c1_res = older.events.iter().find(|e| e.kind == "tool/result").unwrap();
    let c1_val: serde_json::Value = serde_json::from_str(c1_res.data.get()).unwrap();
    assert_eq!(c1_val["truncated"], true);
    assert!(c1_val["full_bytes"].as_u64().unwrap() > 64 * 1024);

    let conn = agent_service::open_db(root).unwrap();
    let backfilled: i64 = conn
        .query_row("SELECT COUNT(*) FROM agent_task_event_previews WHERE task_id='big'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(backfilled, 1, "legacy large tool/result must be lazily backfilled into preview cache");
}

#[tokio::test]
async fn turn_based_pagination_returns_complete_turns_and_full_turn_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let mut options = EmbeddedKernelOptions::new(dir.path().to_path_buf());
    options.restore_external_plugins = false;
    options.config_path = Some(dir.path().join("config/providers.yml"));
    let kernel = EmbeddedKernel::start(options).await.unwrap();
    let root = kernel.0.services.agent.workspace.root();

    let conn = agent_service::open_db(root).unwrap();
    conn.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('paged','t1','gpt-5','completed',1,1)",
        [],
    )
    .unwrap();
    drop(conn);
    for turn in 1usize..=5 {
        agent_service::emit(root, "paged", "turn/start", json!({"turn": turn})).await.unwrap();
        agent_service::emit(root, "paged", "user/message", json!({"turn": turn, "text": format!("q{turn}")})).await.unwrap();
        for step in 1..=3 {
            let cid = format!("c-{turn}-{step}");
            agent_service::emit(root, "paged", "tool/call", json!({"turn": turn, "callId": cid, "name": "io.read", "input": {}})).await.unwrap();
            agent_service::emit(root, "paged", "tool/result", json!({"turn": turn, "callId": cid, "output": {"ok": true}})).await.unwrap();
        }
        agent_service::emit(root, "paged", "assistant/message", json!({"turn": turn, "text": format!("a{turn}")})).await.unwrap();
        agent_service::emit(root, "paged", "turn/end", json!({"turn": turn})).await.unwrap();
    }

    // Request latest 2 complete turns -> must start at turn 4's turn/start and carry turn_ranges for all 5 turns.
    let page1 = kernel
        .get_task_events_page_with_turns("paged", None, None, None, Some(2))
        .await
        .unwrap();
    assert!(page1.has_more);
    assert_eq!(page1.events.first().unwrap().kind, "turn/start");
    let first_data: serde_json::Value = serde_json::from_str(page1.events.first().unwrap().data.get()).unwrap();
    assert_eq!(first_data["turn"], 4);
    let metrics = page1.metrics.expect("initial turn page must include HistoryMetrics");
    assert_eq!(metrics.turn_ranges.len(), 5);
    for t in 1usize..=5 {
        let (start, end) = metrics.turn_ranges[&t];
        assert!(start > 0 && end.is_some(), "turn {t} must have start and end");
    }

    // Next page of 2 complete turns -> turns 2 and 3, still has_more = true (turn 1 remains).
    let page2 = kernel
        .get_task_events_page_with_turns("paged", None, page1.oldest_seq, None, Some(2))
        .await
        .unwrap();
    assert!(page2.has_more);
    assert_eq!(page2.events.first().unwrap().kind, "turn/start");
    let p2_first: serde_json::Value = serde_json::from_str(page2.events.first().unwrap().data.get()).unwrap();
    assert_eq!(p2_first["turn"], 2);
    assert!(page2.events.iter().any(|e| e.kind == "assistant/message" && e.data.get().contains("\"a3\"")));

    // Final page -> turn 1, has_more = false.
    let page3 = kernel
        .get_task_events_page_with_turns("paged", None, page2.oldest_seq, None, Some(2))
        .await
        .unwrap();
    assert!(!page3.has_more);
    assert_eq!(page3.events.first().unwrap().kind, "turn/start");
    let p3_first: serde_json::Value = serde_json::from_str(page3.events.first().unwrap().data.get()).unwrap();
    assert_eq!(p3_first["turn"], 1);
}
