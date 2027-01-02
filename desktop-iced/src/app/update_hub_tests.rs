use super::*;

#[test]
fn upgrade_requires_original_origin() {
    let mut h = Hub::default();
    h.legacy = Some(HubDevice {
        server: "https://hub.local/agent/".into(),
        name: "旧账号".into(),
        token: String::new(),
        id: String::new(),
    });
    h.server = "https://HUB.local:443".into();
    assert!(h.can_upgrade());
    for server in [
        "http://hub.local",
        "https://hub.local:444",
        "https://hub.local.example",
    ] {
        h.server = server.into();
        assert!(!h.can_upgrade());
    }
}

#[test]
fn switching_rooms_preserves_only_the_matching_draft_and_retry() {
    let mut h = Hub::default();
    h.select("private".into());
    h.draft = "私聊草稿".into();
    h.task = true;
    h.retry_id = Some("retry".into());
    h.select("meeting".into());
    assert!(h.draft.is_empty() && h.retry_id.is_none() && !h.task);
    h.draft = "会议草稿".into();
    h.select("private".into());
    assert_eq!(h.draft, "私聊草稿");
    assert_eq!(h.retry_id.as_deref(), Some("retry"));
    assert!(h.task);
}

#[test]
fn panel_toggle_and_tab_switch_update_hub_drawer_state() {
    let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
    let _ = app.update_hub(A::Open);
    assert!(app.hub.open);
    assert!(app.hub.panel_open, "empty rooms should default panel open");

    let _ = app.update_hub(A::TogglePanel);
    assert!(!app.hub.panel_open);

    let _ = app.update_hub(A::SetPanelTab(HubPanelTab::Room));
    assert!(app.hub.panel_open);
    assert_eq!(app.hub.panel_tab, HubPanelTab::Room);

    let _ = app.update_hub(A::SetPanelTab(HubPanelTab::Meetings));
    assert_eq!(app.hub.panel_tab, HubPanelTab::Meetings);

    app.hub.device = Some(HubDevice {
        server: "http://10.254.0.1:41201".into(),
        name: "梁辰".into(),
        id: "me".into(),
        token: "tok".into(),
    });
    let _ = app.update_hub(A::RoomFilter("赵敏".into()));
    assert_eq!(app.hub.room_filter, "赵敏");
    let _ = app.update_hub(A::OpenContactsTab);
    assert!(app.hub.panel_open);
    assert_eq!(app.hub.panel_tab, HubPanelTab::Contacts);
    assert_eq!(app.hub.directory_query, "赵敏");
}

#[test]
fn room_header_menu_toggle_confirm_and_dismiss_rules() {
    let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
    app.hub.open = true;
    app.hub.picker_open = true;

    let _ = app.update_hub(A::ToggleRoomMenu);
    assert!(app.hub.room_menu_open);
    assert!(!app.hub.picker_open, "opening room menu closes emoji picker");
    assert!(app.hub.room_menu_confirm.is_none());

    let _ = app.update_hub(A::ArmRoomMenuConfirm(Some(HubRoomMenuConfirm::BlockUser)));
    assert_eq!(app.hub.room_menu_confirm, Some(HubRoomMenuConfirm::BlockUser));

    let _ = app.update_hub(A::ToggleRoomMenu);
    assert!(!app.hub.room_menu_open);
    assert!(app.hub.room_menu_confirm.is_none());

    let _ = app.update_hub(A::ToggleRoomMenu);
    let _ = app.update_hub(A::ArmRoomMenuConfirm(Some(HubRoomMenuConfirm::RemoveFriend)));
    app.hub.close_all_modals();
    assert!(!app.hub.room_menu_open);
    assert!(app.hub.room_menu_confirm.is_none());
}

#[test]
fn host_share_mode_toggle_grant_and_stop_work_even_when_hub_closed() {
    let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
    app.hub.open = false;
    app.hub.host_share = Some(HostShareSession {
        conn: None,
        room_id: "r1".into(),
        room_name: "联调群".into(),
        task_id: "t1".into(),
        share_id: "sh_1".into(),
        mode: HubShareMode::Observe,
        guests: vec![HubShareGuest {
            id: "g1".into(),
            name: "李明".into(),
            can_control: false,
        }],
        pending_requests: vec![("g1".into(), "李明".into())],
        remote_draft: None,
        last_snapshot_sig: 0,
        connected: true,
    });

    let _ = app.update_hub(A::ShareGrantControl {
        guest_id: "g1".into(),
        allowed: true,
    });
    let host = app.hub.host_share.as_ref().unwrap();
    assert_eq!(host.mode, HubShareMode::Control);
    assert!(host.guests[0].can_control);
    assert!(host.pending_requests.is_empty());

    let _ = app.update_hub(A::ShareSetMode(HubShareMode::Observe));
    let host = app.hub.host_share.as_ref().unwrap();
    assert_eq!(host.mode, HubShareMode::Observe);
    assert!(!host.guests[0].can_control);

    let _ = app.update_hub(A::ShareStop);
    assert!(app.hub.host_share.is_none());
}

#[test]
fn inbox_ingestion_policy_toggle_and_clickable_notification_routing() {
    use quickagent_bridge::hub_inbox::{DelegationPolicy, InboxStatus};

    let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
    app.persist_ui_prefs = false;
    app.hub.open = false;
    app.hub.initial_sync_done = true;
    app.hub.device = Some(HubDevice {
        server: "https://hub.example.com".into(),
        name: "梁辰".into(),
        id: "u_me".into(),
        token: "tok".into(),
    });
    app.hub.rooms = vec![HubRoom {
        id: "r_proj".into(),
        name: "联调群".into(),
        kind: "meeting".into(),
        online: true,
        members: 2,
        host: true,
        my_role: "owner".into(),
        project: Some("QA".into()),
        ..Default::default()
    }];

    // Default colleague policy -> HumanConfirm -> Pending + clickable notification.
    let mail_human = HubMail {
        seq: 10,
        from: "u_wang".into(),
        room_id: "r_proj".into(),
        sender: "王芳".into(),
        created_at: 1000,
        kind: "task".into(),
        text: "请帮我核对一下发布包哈希".into(),
        agent_id: None,
        agent_owner: None,
        agent_name: None,
        reply_to_seq: None,
        recalled_at: None,
    };
    let _ = app.process_new_hub_messages(&[mail_human]);
    assert_eq!(app.hub.inbox.tasks.len(), 1);
    assert_eq!(app.hub.inbox.tasks[0].status, InboxStatus::Pending);
    assert_eq!(app.hub.notifications.len(), 1);

    // Clicking notification opens Hub, selects room, switches to Inbox tab, and dismisses notif.
    let notif_id = app.hub.notifications[0].id.clone();
    let _ = app.update_hub(A::NotifClick(notif_id));
    assert!(app.hub.open);
    assert_eq!(app.hub.selected, "r_proj");
    assert_eq!(app.hub.panel_tab, HubPanelTab::Inbox);
    assert!(app.hub.notifications.is_empty());

    // Whitelist colleague for AI auto-review -> incoming task enters AiReviewing.
    let _ = app.update_hub(A::PolicySet {
        colleague: "李明".into(),
        ai_auto: true,
    });
    assert_eq!(
        app.hub.colleague_policy("李明"),
        DelegationPolicy::AiAutoReview
    );
    let mail_ai = HubMail {
        seq: 11,
        from: "u_li".into(),
        room_id: "r_proj".into(),
        sender: "李明".into(),
        created_at: 2000,
        kind: "task".into(),
        text: "帮我检查最近的单元测试日志".into(),
        agent_id: None,
        agent_owner: None,
        agent_name: None,
        reply_to_seq: None,
        recalled_at: None,
    };
    let _ = app.process_new_hub_messages(&[mail_ai]);
    assert_eq!(app.hub.inbox.tasks[0].status, InboxStatus::AiReviewing);
}

#[test]
fn hub_private_drive_is_singleton_and_uploads_large_files_directly_to_drive() {
    let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
    app.persist_ui_prefs = false;
    app.hub.open = true;
    app.hub.device = Some(HubDevice {
        server: "http://127.0.0.1:41201".into(),
        name: "zhaowh".into(),
        id: "u_zhao".into(),
        token: "tok".into(),
    });
    let priv_room = HubRoom {
        id: "drv_abc123".into(),
        name: "我的私密云盘".into(),
        kind: "meeting".into(),
        online: true,
        members: 1,
        host: true,
        project: Some("我的私密云盘".into()),
        ..Default::default()
    };
    let dm_room = HubRoom {
        id: "dm:u_a:u_b".into(),
        name: "梁辰".into(),
        kind: "direct".into(),
        online: true,
        members: 2,
        peer_id: Some("u_b".into()),
        ..Default::default()
    };
    assert!(priv_room.is_personal_drive());
    assert!(!dm_room.is_personal_drive());
    app.hub.rooms = vec![dm_room, priv_room];
    app.hub.selected = "dm:u_a:u_b".into();

    // Clicking `私密盘` when a private drive already exists switches to it without creating a duplicate.
    let _ = app.update_hub(A::CreatePrivateDrive);
    assert_eq!(app.hub.selected, "drv_abc123");
    assert!(!app.hub.drive.creating_private);
    assert!(!app.hub.drive.open);

    // Clicking `私密盘` again while already inside opens the drive browser instead of creating a duplicate.
    let _ = app.update_hub(A::CreatePrivateDrive);
    assert_eq!(app.hub.selected, "drv_abc123");
    assert!(!app.hub.drive.creating_private);
    assert!(app.hub.drive.open);

    // Dropping/picking a >20 MiB file in private drive stages it in composer first (not auto-uploading),
    // then clicking Send / pressing Enter sends it as an in-chat upload progress card without composer/footer status!
    let tmp_dir = std::env::temp_dir().join(format!(
        "qa_hub_priv_drive_test_{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let big_file = tmp_dir.join("archive.zip");
    let f = std::fs::File::create(&big_file).unwrap();
    f.set_len(22 * 1024 * 1024).unwrap();
    drop(f);

    app.hub.drive.open = false;
    let _ = app.update_hub(A::StageLocalPaths(vec![big_file
        .to_string_lossy()
        .into_owned()]));
    assert_eq!(
        app.hub.staged_files.len(),
        1,
        "dropping into private drive must stage file in composer until user clicks Send"
    );
    assert!(
        app.hub.drive_uploads.is_empty(),
        "must not start uploading before user sends the message"
    );

    let _ = app.update_hub(A::Send("drv_abc123".into()));
    assert!(app.hub.staged_files.is_empty());
    assert!(
        !app.hub.uploading,
        "private drive upload must not block or show status in composer toolbar"
    );
    assert!(
        app.hub.notice.is_empty(),
        "private drive upload must not show status banner below composer, got: {}",
        app.hub.notice
    );
    assert_eq!(app.hub.drive_uploads.len(), 1);
    assert_eq!(app.hub.drive_uploads[0].room_id, "drv_abc123");
    assert_eq!(app.hub.drive_uploads[0].name, "archive.zip");
    assert_eq!(app.hub.drive_uploads[0].total_size, 22 * 1024 * 1024);
    assert_eq!(app.hub.drive_uploads[0].phase, HubDriveUploadPhase::Hashing);

    // Cancelling the in-chat upload card removes it cleanly.
    let uid = app.hub.drive_uploads[0].id.clone();
    let _ = app.update_hub(A::DriveUploadCancel(uid));
    assert!(app.hub.drive_uploads.is_empty());

    // Regression test for Drive modal upload: uploading inside a subfolder must NOT lock `busy`
    // (so `上传文件` stays clickable), and closing + reopening the modal preserves folder & progress!
    let _ = app.update_hub(A::OpenRoomDrive);
    assert!(app.hub.drive.open);
    app.hub.drive.listing.room_id = "drv_abc123".into();
    let _ = app.update_hub(A::DriveNavigate("dir_test".into()));
    assert_eq!(app.hub.drive.current_parent, "dir_test");

    let _ = app.update_hub(A::DriveUploadPaths(vec![big_file.clone()]));
    assert!(
        !app.hub.drive.busy,
        "Drive modal uploads must never lock `busy` and freeze the Upload button"
    );
    assert_eq!(app.hub.drive_uploads.len(), 1);
    assert_eq!(app.hub.drive_uploads[0].parent_id, "dir_test");
    assert!(!app.hub.drive_uploads[0].share_to_chat);

    // Close modal mid-upload and reopen it: folder & upload progress must still be intact!
    let _ = app.update_hub(A::CloseRoomDrive);
    assert!(!app.hub.drive.open);
    let _ = app.update_hub(A::OpenRoomDrive);
    assert!(app.hub.drive.open);
    assert_eq!(app.hub.drive.current_parent, "dir_test");
    assert_eq!(app.hub.drive_uploads.len(), 1);
    assert!(!app.hub.drive.busy);

    // Out-of-order stale `DriveListingLoaded` with wrong serial must be ignored.
    let stale_serial = app.hub.drive.list_serial.wrapping_sub(1);
    let _ = app.update_hub(A::DriveListingLoaded {
        serial: stale_serial,
        result: Ok(HubDriveListing {
            room_id: "dm:u_a:u_b".into(),
            ..Default::default()
        }),
    });
    assert_eq!(app.hub.drive.listing.room_id, "drv_abc123");

    // Pressing Escape closes the Drive modal.
    let _ = app.update(Message::KeyShortcut(ShortcutKey::Escape));
    assert!(!app.hub.drive.open);

    let modal_uid = app.hub.drive_uploads[0].id.clone();
    let _ = app.update_hub(A::DriveUploadCancel(modal_uid));
    assert!(app.hub.drive_uploads.is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
