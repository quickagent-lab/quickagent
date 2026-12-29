use super::*;
use iced::Size;
use serde_json::json;

fn event(seq: i64, time: i64, kind: &str, data: serde_json::Value) -> AgentEventItem {
    AgentEventItem {
        seq,
        time,
        event_type: kind.into(),
        data,
    }
}

#[test]
fn session_metrics_match_after_switch_prepend_duplicate_delta_and_rewind() {
    let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
    let id = "long".to_owned();
    let usage = |seq, time, amount| {
        event(
            seq,
            time,
            "context/usage",
            json!({
                "actor":"agent", "source":"provider_usage", "cost_amount":amount, "cost_currency":"USD",
                "estimated_input_tokens":100,"input_budget":1000,"cached_tokens":75
            }),
        )
    };
    let older = vec![
        event(
            1,
            100,
            "context/usage",
            json!({"cost_currency":"CNY","cost_amount":0.5}),
        ),
        event(
            2,
            1000,
            "user/message",
            json!({"turn":2,"text":"long turn"}),
        ),
        usage(3, 2_000, 3.54),
    ];
    let tail = vec![
        event(300, 759_000, "step/start", json!({"turn":2})),
        usage(301, 1_280_000, 3.19),
        event(302, 1_290_000, "turn/end", json!({"turn":2})),
        event(303, 1_295_000, "blueprint/archivist_status", json!({})),
    ];
    let all = [older.clone(), tail.clone()].concat();
    let _ = app.update(Message::SelectTask(id.clone()));
    let _ = app.update(Message::TaskEventsLoaded {
        task_id: id.clone(),
        events: all.clone(),
    });
    let expected = app.state.cached_context.unwrap();
    assert_eq!(
        expected.formatted_session_cost().as_deref(),
        Some("¥0.50 / $6.73")
    );
    let page = EventsPage {
        events: tail,
        metrics: Some(HistoryMetrics {
            turn_start_time: Some(1000),
            turn_end_time: Some(1_290_000),
            context: Some(expected),
            ..Default::default()
        }),
        has_more: true,
        oldest_seq: Some(300),
        high_water: Some(303),
        reset: false,
    };
    let _ = app.update(Message::SelectTask("other".into()));
    let _ = app.update(Message::TaskEventsPageLoaded {
        task_id: id.clone(),
        page: page.clone(),
    });
    assert!(app.state.cached_context.is_none());
    let _ = app.update(Message::SelectTask(id.clone()));
    app.state.code_chat.open = true;
    app.state.code_chat.task_id = Some(id.clone());
    let _ = app.update(Message::TaskEventsPageLoaded {
        task_id: id.clone(),
        page: page.clone(),
    });
    assert_eq!(app.state.events.head, Some(300));
    assert_eq!(app.state.events.turn_start_time, Some(1000));
    assert_eq!(app.state.events.turn_end_time, Some(1_290_000));
    assert_eq!(
        app.state.code_chat.cached_context.unwrap().input_tokens,
        200
    );
    let _ = app.update(Message::EarlierTaskEventsLoaded {
        task_id: id.clone(),
        page: EventsPage {
            events: older,
            ..Default::default()
        },
    });
    let ctx = app.state.cached_context.unwrap();
    assert_eq!(
        ctx.formatted_session_cost(),
        expected.formatted_session_cost()
    );
    assert_eq!(ctx.input_tokens, 200);
    assert_eq!(ctx.cache_hit_rate, Some(75));
    for _ in 0..2 {
        let _ = app.update(Message::TaskEventsDelta {
            task_id: id.clone(),
            task: None,
            reset: false,
            high_water: Some(305),
            events: vec![
                event(304, 1_400_000, "turn/start", json!({"turn":3})),
                usage(305, 1_410_000, 0.25),
            ],
        });
    }
    let _ = app.update(Message::TaskEventsPageLoaded {
        task_id: id.clone(),
        page,
    });
    assert_eq!(app.state.events.turn_start_time, Some(1_400_000));
    assert_eq!(app.state.events.turn_end_time, None);
    assert_eq!(
        app.state
            .cached_context
            .unwrap()
            .formatted_session_cost()
            .as_deref(),
        Some("¥0.50 / $6.98")
    );
    let _ = app.update(Message::TaskEventsDelta {
        task_id: id,
        task: None,
        reset: true,
        high_water: Some(1),
        events: vec![all[0].clone()],
    });
    assert_eq!(
        app.state
            .cached_context
            .unwrap()
            .formatted_session_cost()
            .as_deref(),
        Some("¥0.50")
    );
    assert_eq!(app.state.events.turn_start_time, None);
}

#[test]
fn session_metrics_legacy_pages_recover_boundaries_and_count_only_unseen_usage() {
    let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
    app.state.apply_chat_events(vec![
        event(3, 500, "context/usage", json!({"cost_usd":1.0})),
        event(4, 600, "turn/end", json!({})),
    ]);
    assert!(app.state.events.turn_start_time.is_none());
    let earlier = vec![
        event(1, 100, "turn/start", json!({})),
        event(2, 300, "context/usage", json!({"cost_usd":2.0})),
    ];
    for _ in 0..2 {
        app.state
            .prepend_earlier_chat_events(earlier.clone(), false, Some(1));
    }
    assert_eq!(app.state.events.turn_start_time, Some(100));
    assert_eq!(app.state.events.turn_end_time, Some(600));
    let ctx = app.state.cached_context.unwrap();
    assert_eq!(ctx.formatted_session_cost().as_deref(), Some("$3.00"));
    assert_eq!(ctx.formatted_latest_cost().as_deref(), Some("$1.00"));
}

#[test]
fn cross_page_duration_lands_on_final_reply_and_old_plan_never_resurrects() {
    let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
    let id = "long-session".to_owned();
    let _ = app.update(Message::SelectTask(id.clone()));

    // Tail starts mid-turn 2 (assistant #2 & #3) followed by turn 3 with NO plan.
    let mut ranges = std::collections::BTreeMap::new();
    ranges.insert(1, (1_000, Some(5_000)));
    ranges.insert(2, (10_000, Some(644_000))); // 10m 34s
    ranges.insert(3, (700_000, Some(726_000))); // 26s
    let tail = vec![
        event(200, 300_000, "assistant/message", json!({"turn": 2, "text": "middle progress"})),
        event(250, 643_000, "assistant/message", json!({"turn": 2, "text": "final answer turn 2"})),
        event(251, 644_000, "turn/end", json!({"turn": 2})),
        event(260, 700_000, "turn/start", json!({"turn": 3})),
        event(261, 700_100, "user/message", json!({"turn": 3, "text": "pushed?"})),
        event(262, 725_000, "assistant/message", json!({"turn": 3, "text": "yes pushed"})),
        event(263, 726_000, "turn/end", json!({"turn": 3})),
    ];
    let _ = app.update(Message::TaskEventsPageLoaded {
        task_id: id.clone(),
        page: EventsPage {
            events: tail,
            metrics: Some(HistoryMetrics {
                turn_start_time: Some(700_000),
                turn_end_time: Some(726_000),
                context: None,
                turn_ranges: ranges,
            }),
            has_more: true,
            oldest_seq: Some(200),
            high_water: Some(263),
            reset: false,
        },
    });
    // Turn 3 has no plan.
    assert!(app.state.cached_plan.is_empty());
    // Turn 2 duration is ALREADY known from HistoryMetrics.turn_ranges!
    assert_eq!(app.state.events.turn_duration_ms(2), Some(634_000));

    // Prepend earlier page containing Turn 1's unfinished 3/4 ghost plan + Turn 2's start & first commentary!
    let older = vec![
        event(10, 1_000, "turn/start", json!({"turn": 1})),
        event(11, 1_100, "user/message", json!({"turn": 1, "text": "old train task"})),
        event(12, 2_000, "plan/updated", json!({"turn": 1, "steps": [
            {"id": "s1", "title": "step 1", "status": "done"},
            {"id": "s2", "title": "step 2", "status": "pending"}
        ]})),
        event(13, 5_000, "turn/end", json!({"turn": 1})),
        event(100, 10_000, "turn/start", json!({"turn": 2})),
        event(101, 10_100, "user/message", json!({"turn": 2, "text": "push now"})),
        event(102, 15_000, "assistant/message", json!({"turn": 2, "text": "first commentary"})),
    ];
    let _ = app.update(Message::EarlierTaskEventsLoaded {
        task_id: id,
        page: EventsPage {
            events: older,
            metrics: None,
            has_more: false,
            oldest_seq: Some(10),
            high_water: Some(263),
            reset: false,
        },
    });

    // 1. Old unfinished plan from turn 1 MUST NOT resurrect as a ghost plan!
    assert!(app.state.cached_plan.is_empty(), "old turn plan must not resurrect on prepend");

    // 2. Turn 2's last assistant body seq MUST be seq 250 ("final answer turn 2"), NOT seq 102 ("first commentary")!
    let by_turn = crate::views::chat::assistant_body_seqs_by_turn(&app.state.transcript_blocks);
    assert_eq!(by_turn.get(&2), Some(&250));
    assert_eq!(by_turn.get(&3), Some(&262));
}

#[test]
fn empty_plan_update_clears_active_plan_instead_of_resurrecting_older_snapshot() {
    let events = vec![
        event(1, 100, "turn/start", json!({"turn": 1})),
        event(2, 200, "plan/updated", json!({"turn": 1, "steps": [{"id": "a", "title": "A", "status": "in_progress"}]})),
        event(3, 300, "plan/updated", json!({"turn": 1, "steps": []})),
    ];
    assert!(extract_latest_plan(&events).is_empty());

    let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
    let _ = app.update(Message::SelectTask("plan-clear".into()));
    let _ = app.update(Message::TaskEventsLoaded {
        task_id: "plan-clear".into(),
        events: events[..2].to_vec(),
    });
    assert_eq!(app.state.cached_plan.len(), 1);
    let _ = app.update(Message::TaskEventsDelta {
        task_id: "plan-clear".into(),
        task: None,
        reset: false,
        high_water: Some(3),
        events: vec![events[2].clone()],
    });
    assert!(app.state.cached_plan.is_empty(), "empty plan/updated delta must clear active plan");
}

#[test]
fn session_lru_cache_preserves_loaded_turns_and_flow_state_across_switches() {
    let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
    let a = "sess-a".to_owned();
    let b = "sess-b".to_owned();
    let _ = app.update(Message::SelectTask(a.clone()));
    let _ = app.update(Message::TaskEventsPageLoaded {
        task_id: a.clone(),
        page: EventsPage {
            events: vec![
                event(10, 1000, "turn/start", json!({"turn": 2})),
                event(11, 1100, "user/message", json!({"turn": 2, "text": "turn 2"})),
                event(12, 2000, "assistant/message", json!({"turn": 2, "text": "ans 2"})),
                event(13, 2100, "turn/end", json!({"turn": 2})),
            ],
            metrics: None,
            has_more: true,
            oldest_seq: Some(10),
            high_water: Some(13),
            reset: false,
        },
    });
    // Load earlier turn 1 + set a Flow selected turn.
    let _ = app.update(Message::EarlierTaskEventsLoaded {
        task_id: a.clone(),
        page: EventsPage {
            events: vec![
                event(1, 100, "turn/start", json!({"turn": 1})),
                event(2, 200, "user/message", json!({"turn": 1, "text": "turn 1"})),
                event(3, 500, "assistant/message", json!({"turn": 1, "text": "ans 1"})),
                event(4, 600, "turn/end", json!({"turn": 1})),
            ],
            metrics: None,
            has_more: false,
            oldest_seq: Some(1),
            high_water: Some(13),
            reset: false,
        },
    });
    let _ = app.update(Message::SelectFlowTurn(Some(1)));
    assert_eq!(app.state.transcript_blocks.len(), 4);

    // Switch to session B -> A is parked in LRU cache.
    let _ = app.update(Message::SelectTask(b.clone()));
    assert!(app.state.session_cache.contains(&a));
    assert!(app.state.transcript_blocks.is_empty());

    // Switch back to session A -> 0ms instant restore with all 4 blocks, pagination state & Flow selection!
    let _ = app.update(Message::SelectTask(a.clone()));
    assert!(!app.state.loading_task);
    assert_eq!(app.state.transcript_blocks.len(), 4);
    assert_eq!(app.state.chat_oldest_seq, Some(1));
    assert!(!app.state.chat_has_more_history);
    assert_eq!(app.state.flow.selected_turn, Some(1));

    // Rewind invalidates the session cache cleanly.
    let _ = app.update(Message::SelectTask(b));
    assert!(app.state.session_cache.contains(&a));
    let _ = app.update(Message::RewindDone(a.clone(), Ok(String::new())));
    assert!(!app.state.session_cache.contains(&a));
}
