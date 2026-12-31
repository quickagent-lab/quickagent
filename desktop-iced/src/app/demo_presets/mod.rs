//! Headless & screenshot verification fixture presets (QUICKAGENT_SHOT_STATE / --preset).

mod chat_and_preview;
mod settings_and_blueprint;
mod workbenches_and_studios;

use crate::QuickAgentApp;
use crate::state::*;
use iced::Task;

impl QuickAgentApp {
    pub(super) fn apply_bootstrap_shot_preset(
        &mut self,
        shot_state: Option<&str>,
        tasks_out: &mut Vec<Task<Message>>,
    ) {
        if self.try_apply_chat_and_preview_preset(shot_state, tasks_out)
            || self.try_apply_settings_and_blueprint_preset(shot_state, tasks_out)
            || self.try_apply_workbenches_and_studios_preset(shot_state, tasks_out)
        {
            return;
        }
        match shot_state {
            Some("hub_login") => {
                self.hub.open = true;
                self.state.active_dock = ActiveDock::Hub;
                self.hub.device = None;
                self.hub.server = "https://hub.example.com".into();
                self.hub.name = "梁辰".into();
                self.hub.invite_code = "QA-2026".into();
                self.hub.password.clear();
            }
            Some("hub_share_host") => {
                self.hub.open = false;
                self.hub.device = Some(HubDevice {
                    server: "https://hub.example.com".into(),
                    name: "梁辰".into(),
                    id: "dev_me".into(),
                    token: "demo".into(),
                });
                self.hub.host_share = Some(crate::app::HostShareSession {
                    conn: None,
                    room_id: "room_proj".into(),
                    room_name: "QuickAgent v0.2.6 联调群".into(),
                    task_id: "demo-task".into(),
                    share_id: "sh_demo".into(),
                    mode: HubShareMode::Control,
                    guests: vec![
                        HubShareGuest {
                            id: "dev_li".into(),
                            name: "李明".into(),
                            can_control: true,
                        },
                        HubShareGuest {
                            id: "dev_wang".into(),
                            name: "王芳".into(),
                            can_control: false,
                        },
                    ],
                    pending_requests: vec![("dev_wang".into(), "王芳".into())],
                    remote_draft: Some((
                        "dev_li".into(),
                        "李明 正在输入：帮忙检查下 Cargo.toml 里 tokio 的 feature 配置".into(),
                    )),
                    last_snapshot_sig: 1,
                    connected: true,
                });
            }
            Some("hub_share_guest") => {
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.guest_share = Some(crate::app::GuestShareSession {
                    conn: None,
                    room_id: "room_proj".into(),
                    share_id: "sh_li_01".into(),
                    host_name: "李明".into(),
                    title: "排查 Windows 打包速度与链接缓存".into(),
                    workspace: "codex-workspace-mcp".into(),
                    mode: HubShareMode::Control,
                    can_control: true,
                    requested_control: false,
                    guests: vec![HubShareGuest {
                        id: "dev_me".into(),
                        name: "梁辰".into(),
                        can_control: true,
                    }],
                    snapshot: HubShareSnapshot {
                        title: "排查 Windows 打包速度与链接缓存".into(),
                        workspace: "codex-workspace-mcp".into(),
                        status: "running".into(),
                        host_draft: "我把编译日志发到这边给你看下".into(),
                        blocks: vec![
                            HubShareBlock {
                                role: "user".into(),
                                label: "用户".into(),
                                text: "帮我检查一下为什么二次构建还会重新扫描 target 下的二进制文件。".into(),
                                status: String::new(),
                                streaming: false,
                            },
                            HubShareBlock {
                                role: "tool".into(),
                                label: "workspace.changes".into(),
                                text: "命中 14,820 条 SHA-256 哈希缓存，耗时 18ms".into(),
                                status: "done".into(),
                                streaming: false,
                            },
                            HubShareBlock {
                                role: "assistant".into(),
                                label: "QuickAgent".into(),
                                text: "已经定位到原因：之前大文件未进哈希缓存。现在二次扫描只需 18ms，正在运行回归测试验证…".into(),
                                status: "streaming".into(),
                                streaming: true,
                            },
                        ],
                    },
                    remote_draft: None,
                    draft: "顺便跑一下 hub::tests 验证公网安全限流".into(),
                    observe_draft: String::new(),
                    last_draft_sent: None,
                    status_msg: "已连接 · 协作操控已授权".into(),
                    connected: true,
                });
            }
            Some("hub_observe_chat") => {
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.guest_share = Some(crate::app::GuestShareSession {
                    conn: None,
                    room_id: "room_proj".into(),
                    share_id: "sh_li_01".into(),
                    host_name: "李明".into(),
                    title: "排查 Windows 打包速度".into(),
                    workspace: "codex-workspace-mcp".into(),
                    mode: HubShareMode::Observe,
                    can_control: false,
                    requested_control: false,
                    guests: vec![],
                    snapshot: HubShareSnapshot {
                        title: "排查 Windows 打包速度".into(),
                        workspace: "codex-workspace-mcp".into(),
                        status: "running".into(),
                        host_draft: String::new(),
                        blocks: vec![
                            HubShareBlock {
                                role: "user".into(),
                                label: "用户".into(),
                                text: "看看 release 打包卡在哪一步".into(),
                                status: String::new(),
                                streaming: false,
                            },
                            HubShareBlock {
                                role: "assistant".into(),
                                label: "QuickAgent".into(),
                                text: "正在分析 cargo build --timings 输出…".into(),
                                status: "streaming".into(),
                                streaming: true,
                            },
                        ],
                    },
                    remote_draft: None,
                    draft: String::new(),
                    observe_draft: "建议先检查 sccache 是否命中".into(),
                    last_draft_sent: None,
                    status_msg: "已连接 · 仅观看".into(),
                    connected: true,
                });
            }
            Some("hub_room_drive") => {
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.drive.open = true;
                self.hub.drive.sync_panel_open = true;
                self.hub.drive.listing = HubDriveListing {
                    room_id: "room_proj".into(),
                    breadcrumbs: vec![HubDriveBreadcrumb {
                        id: "dir_release".into(),
                        name: "v0.2.7 资料库".into(),
                    }],
                    nodes: vec![
                        HubDriveNode {
                            id: "dir_1".into(),
                            room_id: "room_proj".into(),
                            parent_id: "dir_release".into(),
                            name: "设计稿与素材".into(),
                            is_dir: true,
                            size: 0,
                            mime: String::new(),
                            sha256: String::new(),
                            uploader_id: "dev_me".into(),
                            uploader_name: "梁辰".into(),
                            created: 1700000000,
                            updated: 1700000000,
                            deleted_at: None,
                            can_modify: true,
                        },
                        HubDriveNode {
                            id: "fil_1".into(),
                            room_id: "room_proj".into(),
                            parent_id: "dir_release".into(),
                            name: "QuickAgent-架构方案.pdf".into(),
                            is_dir: false,
                            size: 4_820_000,
                            mime: "application/pdf".into(),
                            sha256: "abc".into(),
                            uploader_id: "dev_me".into(),
                            uploader_name: "梁辰".into(),
                            created: 1700000000,
                            updated: 1700000000,
                            deleted_at: None,
                            can_modify: true,
                        },
                        HubDriveNode {
                            id: "fil_2".into(),
                            room_id: "room_proj".into(),
                            parent_id: "dir_release".into(),
                            name: "联调回归清单.xlsx".into(),
                            is_dir: false,
                            size: 312_000,
                            mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
                            sha256: "def".into(),
                            uploader_id: "dev_li".into(),
                            uploader_name: "李明".into(),
                            created: 1700000000,
                            updated: 1700000000,
                            deleted_at: None,
                            can_modify: true,
                        },
                        HubDriveNode {
                            id: "fil_3".into(),
                            room_id: "room_proj".into(),
                            parent_id: "dir_release".into(),
                            name: "QuickAgent-v0.2.7-演示录屏.mp4".into(),
                            is_dir: false,
                            size: 42_600_000,
                            mime: "video/mp4".into(),
                            sha256: "ghi".into(),
                            uploader_id: "dev_me".into(),
                            uploader_name: "梁辰".into(),
                            created: 1700000000,
                            updated: 1700000000,
                            deleted_at: None,
                            can_modify: true,
                        },
                        HubDriveNode {
                            id: "fil_4".into(),
                            room_id: "room_proj".into(),
                            parent_id: "dir_release".into(),
                            name: "封面海报.qdesign".into(),
                            is_dir: false,
                            size: 2_150_000,
                            mime: "application/octet-stream".into(),
                            sha256: "jkl".into(),
                            uploader_id: "dev_wang".into(),
                            uploader_name: "王芳".into(),
                            created: 1700000000,
                            updated: 1700000000,
                            deleted_at: None,
                            can_modify: false,
                        },
                        HubDriveNode {
                            id: "fil_5".into(),
                            room_id: "room_proj".into(),
                            parent_id: "dir_release".into(),
                            name: "QuickAgent-0.2.7-Windows-x64-portable.zip".into(),
                            is_dir: false,
                            size: 104_600_000,
                            mime: "application/zip".into(),
                            sha256: "mno".into(),
                            uploader_id: "dev_me".into(),
                            uploader_name: "梁辰".into(),
                            created: 1700000000,
                            updated: 1700000000,
                            deleted_at: None,
                            can_modify: true,
                        },
                    ],
                    total_bytes: 154_482_000,
                    file_count: 5,
                    folder_count: 1,
                };
                self.hub.drive_sync_rules.insert(
                    "room_proj".into(),
                    quickagent_bridge::hub_local_db::DriveSyncRule {
                        room_id: "room_proj".into(),
                        auto_images: true,
                        auto_videos: true,
                        auto_audios: false,
                        auto_files: true,
                        local_dirs: vec!["D:/WorkDocs/QuickAgent".into()],
                        include_exts: "pdf,docx,xlsx,mp4,qdesign".into(),
                        exclude_patterns: ".git,target,node_modules,dist".into(),
                        last_sync_at: 0,
                    },
                );
            }
            Some("hub_inbox_view") => {
                use quickagent_bridge::hub_inbox::{
                    DelegationPolicy, InboxStatus, InboxTask,
                };
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.panel_open = true;
                self.hub.panel_tab = HubPanelTab::Inbox;
                self.hub.inbox.tasks = vec![
                    InboxTask {
                        id: "hub:room_proj:3".into(),
                        room_id: "room_proj".into(),
                        room_name: "QuickAgent v0.2.6 联调群".into(),
                        sender_id: "dev_li".into(),
                        sender_name: "李明".into(),
                        from_ai: false,
                        kind: "mention".into(),
                        text: "@架构助手 帮忙整理一下 v0.2.6 的发版说明和回归清单。".into(),
                        context: "李明: 刚测完编译加速".into(),
                        status: InboxStatus::Pending,
                        created_at: 1000,
                        updated_at: 1000,
                        local_task_id: None,
                        result_summary: None,
                        replied: false,
                    },
                    InboxTask {
                        id: "hub:room_proj:9".into(),
                        room_id: "room_proj".into(),
                        room_name: "QuickAgent v0.2.6 联调群".into(),
                        sender_id: "dev_wang".into(),
                        sender_name: "王芳".into(),
                        from_ai: true,
                        kind: "task".into(),
                        text: "帮我清理生产测试库里的历史临时表并重建索引。".into(),
                        context: String::new(),
                        status: InboxStatus::NeedsHuman,
                        created_at: 900,
                        updated_at: 950,
                        local_task_id: None,
                        result_summary: Some("AI 审阅提示：涉及删表风险，已退回等待主人人工确认。".into()),
                        replied: false,
                    },
                ];
                self.hub.policy.colleagues.clear();
                self.hub
                    .policy
                    .colleagues
                    .insert("李明".into(), DelegationPolicy::AiAutoReview);
                self.hub
                    .policy
                    .colleagues
                    .insert("王芳".into(), DelegationPolicy::HumanConfirm);
                self.hub.msg_menu = Some(HubMsgContextMenu {
                    seq: 1,
                    room_id: "room_proj".into(),
                    anchor: iced::Point::new(560.0, 260.0),
                });
            }
            Some("hub_notif_card") => {
                self.hub.open = false;
                self.hub.host_share = None;
                self.hub.guest_share = None;
                self.hub.msg_menu = None;
                self.hub.notifications = vec![
                    HubNotification {
                        id: "n1".into(),
                        title: "旁观建议 · 李明".into(),
                        body: "[旁观建议] 这里建议先检查一下 target/.cargo-home 权限".into(),
                        room_id: "room_proj".into(),
                        open_inbox: false,
                        control_request: None,
                    },
                    HubNotification {
                        id: "n2".into(),
                        title: "协作操控申请 · 王芳".into(),
                        body: "对方申请直接向你当前共享的会话发送指令".into(),
                        room_id: "room_proj".into(),
                        open_inbox: false,
                        control_request: Some(("dev_wang".into(), "王芳".into())),
                    },
                ];
            }
            Some("hub_rich_media") => {
                use crate::state::{HubLiveTransfer, HubLiveTransferStatus, HubMail, HubPickerTab};
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                let now_ms = 1_760_000_000_000i64;
                self.hub.mails.push(HubMail {
                    seq: 10,
                    from: "dev_li".into(),
                    room_id: "room_proj".into(),
                    sender: "李明".into(),
                    created_at: now_ms - 90_000,
                    kind: "file".into(),
                    text: serde_json::json!({
                        "id": "att_demo_pdf_001",
                        "name": "QuickAgent-v0.2.6-发版清单.pdf",
                        "mime": "application/pdf",
                        "size": 1_482_910,
                        "is_image": false
                    })
                    .to_string(),
                    agent_id: None,
                    agent_owner: None,
                    agent_name: None,
                    reply_to_seq: None,
                    recalled_at: None,
                });
                self.hub.mails.push(HubMail {
                    seq: 11,
                    from: "dev_li".into(),
                    room_id: "room_proj".into(),
                    sender: "李明".into(),
                    created_at: now_ms - 60_000,
                    kind: "file_live".into(),
                    text: serde_json::json!({
                        "offer_id": "fr_demo_live_001",
                        "name": "Qwen3-32B-Q4_K_M.gguf",
                        "size": 2_630_000_000u64
                    })
                    .to_string(),
                    agent_id: None,
                    agent_owner: None,
                    agent_name: None,
                    reply_to_seq: None,
                    recalled_at: None,
                });
                self.hub.live_transfers.insert(
                    "fr_demo_live_001".into(),
                    HubLiveTransfer {
                        offer_id: "fr_demo_live_001".into(),
                        name: "Qwen3-32B-Q4_K_M.gguf".into(),
                        size: 2_630_000_000,
                        is_sender: false,
                        transferred: 1_270_000_000,
                        bytes_per_sec: 9_650_000,
                        status: HubLiveTransferStatus::Transferring,
                        saved_path: None,
                        peer_name: Some("李明".into()),
                    },
                );
                self.hub.mails.push(HubMail {
                    seq: 12,
                    from: "dev_me".into(),
                    room_id: "room_proj".into(),
                    sender: "梁辰".into(),
                    created_at: now_ms - 40_000,
                    kind: "sticker".into(),
                    text: serde_json::json!({"id": "ok", "label": "收到 OK"}).to_string(),
                    agent_id: None,
                    agent_owner: None,
                    agent_name: None,
                    reply_to_seq: None,
                    recalled_at: None,
                });
                self.hub.mails.push(HubMail {
                    seq: 13,
                    from: "dev_li".into(),
                    room_id: "room_proj".into(),
                    sender: "李明".into(),
                    created_at: now_ms - 15_000,
                    kind: "sticker".into(),
                    text: serde_json::json!({"id": "celebrate", "label": "撒花发版"}).to_string(),
                    agent_id: None,
                    agent_owner: None,
                    agent_name: None,
                    reply_to_seq: None,
                    recalled_at: None,
                });
                self.hub.picker_open = false;
                self.hub.picker_tab = HubPickerTab::Stickers;
                self.hub.draft = "太棒了，大文件在线闪传速度很稳 🚀🎉".into();
                self.hub.editor = iced::widget::text_editor::Content::with_text(&self.hub.draft);
            }
            Some("hub_contacts") => {
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                use crate::state::{HubDirectoryPage, HubDirectoryUser, HubFriendRequest, HubPanelTab};
                self.hub.panel_open = true;
                self.hub.panel_tab = HubPanelTab::Contacts;
                self.hub.online_users = vec![
                    HubDirectoryUser {
                        id: "dev_zhou".into(),
                        name: "周航".into(),
                        online: true,
                        last_seen: 0,
                        relation: "none".into(),
                        room_id: None,
                        request_id: None,
                    },
                    HubDirectoryUser {
                        id: "dev_li".into(),
                        name: "李明".into(),
                        online: true,
                        last_seen: 0,
                        relation: "friend".into(),
                        room_id: Some("room_dm_online".into()),
                        request_id: None,
                    },
                    HubDirectoryUser {
                        id: "dev_chen".into(),
                        name: "陈思".into(),
                        online: true,
                        last_seen: 0,
                        relation: "outgoing".into(),
                        room_id: None,
                        request_id: Some("req_out_1".into()),
                    },
                ];
                self.hub.friend_requests = vec![HubFriendRequest {
                    id: "req_in_1".into(),
                    peer_id: "dev_zhao".into(),
                    peer_name: "赵敏".into(),
                    note: "我是刚接入 10.254 节点的测试同事，拉一下联调".into(),
                    created_at: 0,
                    online: true,
                }];
                self.hub.outgoing_requests = vec![HubFriendRequest {
                    id: "req_out_1".into(),
                    peer_id: "dev_chen".into(),
                    peer_name: "陈思".into(),
                    note: "你好".into(),
                    created_at: 0,
                    online: true,
                }];
                self.hub.directory_results = Some(HubDirectoryPage {
                    users: vec![
                        self.hub.online_users[0].clone(),
                        self.hub.online_users[1].clone(),
                        self.hub.online_users[2].clone(),
                        HubDirectoryUser {
                            id: "dev_sun".into(),
                            name: "孙磊".into(),
                            online: false,
                            last_seen: 0,
                            relation: "none".into(),
                            room_id: None,
                            request_id: None,
                        },
                    ],
                    online_count: 3,
                    query: String::new(),
                });
            }
            Some("hub_avatar_picker") => {
                self.apply_bootstrap_shot_preset(Some("hub_contacts"), tasks_out);
                self.hub.avatar_picker_open = true;
            }
            Some("hub_room_menu") => {
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.selected = "room_dm_online".into();
                self.hub.room_menu_open = true;
                self.hub.room_menu_confirm = None;
            }
            Some("hub_stickers_24") => {
                self.apply_bootstrap_shot_preset(Some("hub_rich_media"), tasks_out);
                self.hub.picker_open = true;
                self.hub.picker_tab = HubPickerTab::Stickers;
            }
            Some("hub_stickers_hc") => {
                use crate::state::HubMail;
                self.apply_bootstrap_shot_preset(Some("hub_rich_media"), tasks_out);
                self.hub.me_avatar = "preset:av_hermitcrab".into();
                self.hub
                    .user_avatars
                    .insert("dev_me".into(), "preset:av_hermitcrab".into());
                self.hub.mails.push(HubMail {
                    seq: 14,
                    from: "dev_me".into(),
                    room_id: "room_proj".into(),
                    sender: "梁辰".into(),
                    created_at: 1_760_000_000_000i64,
                    kind: "sticker".into(),
                    text: serde_json::json!({"id": "hc_celebrate", "label": "撒花发版"}).to_string(),
                    agent_id: None,
                    agent_owner: None,
                    agent_name: None,
                    reply_to_seq: None,
                    recalled_at: None,
                });
                self.hub.picker_open = true;
                self.hub.picker_tab = HubPickerTab::HermitCrab;
            }
            Some("hub_emoji_all") => {
                self.apply_bootstrap_shot_preset(Some("hub_rich_media"), tasks_out);
                self.hub.picker_open = true;
                self.hub.picker_tab = HubPickerTab::Emoji;
                self.hub.emoji_cat = 0;
            }
            Some("hub_logged_in") => {
                use crate::state::{
                    HubAgent, HubBlockedUser, HubDevice, HubMail, HubMeeting, HubPanelTab, HubPin,
                    HubReaction, HubRoom,
                };
                self.hub.open = true;
                self.state.active_dock = ActiveDock::Hub;
                self.hub.host_share = None;
                self.hub.guest_share = None;
                self.hub.close_all_modals();
                self.hub.notifications.clear();
                self.hub.panel_open = true;
                self.hub.panel_tab = HubPanelTab::Room;
                self.hub.status = "已连接".into();
                self.hub.device = Some(HubDevice {
                    server: "http://10.8.0.1:41201".into(),
                    name: "梁辰".into(),
                    id: "dev_me".into(),
                    token: "demo".into(),
                });
                self.hub.me_avatar = "preset:av_sprout".into();
                self.hub.user_avatars = [
                    ("dev_me", "preset:av_sprout"),
                    ("dev_li", "preset:av_cat"),
                    ("dev_wang", "preset:av_bunny"),
                    ("dev_zhao", "preset:av_shiba"),
                    ("dev_zhou", "preset:av_bot"),
                    ("dev_chen", "preset:av_fox"),
                    ("dev_sun", "preset:av_capy"),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
                self.hub.rooms = vec![
                    HubRoom {
                        id: "room_proj".into(),
                        name: "QuickAgent v0.2.6 联调群".into(),
                        kind: "meeting".into(),
                        online: true,
                        members: 4,
                        host: true,
                        project: Some("QuickAgent".into()),
                        agents: vec![
                            HubAgent {
                                id: "ag_me".into(),
                                owner: "dev_me".into(),
                                account: "梁辰".into(),
                                name: "架构助手".into(),
                            },
                            HubAgent {
                                id: "ag_col".into(),
                                owner: "dev_li".into(),
                                account: "李明".into(),
                                name: "测试助手".into(),
                            },
                        ],
                        peer_id: None,
                        is_private_drive: false,
                        voice: vec!["李明".into(), "王芳".into()],
                        shares: vec![HubShareSummary {
                            share_id: "sh_li_01".into(),
                            room_id: "room_proj".into(),
                            host_id: "dev_li".into(),
                            host_name: "李明".into(),
                            title: "排查 Windows 打包速度".into(),
                            workspace: "codex-workspace-mcp".into(),
                            mode: HubShareMode::Observe,
                            created_at: 0,
                            guests: vec![],
                        }],
                    },
                    HubRoom {
                        id: "room_dm_online".into(),
                        name: "李明".into(),
                        kind: "dm".into(),
                        online: true,
                        members: 2,
                        host: false,
                        project: None,
                        agents: vec![],
                        peer_id: Some("dev_li".into()),
                        is_private_drive: false,
                        voice: vec![],
                        shares: vec![],
                    },
                    HubRoom {
                        id: "room_dm_offline".into(),
                        name: "王芳".into(),
                        kind: "dm".into(),
                        online: false,
                        members: 2,
                        host: false,
                        project: None,
                        agents: vec![],
                        peer_id: Some("dev_wang".into()),
                        is_private_drive: false,
                        voice: vec![],
                        shares: vec![],
                    },
                ];
                self.hub.selected = "room_proj".into();
                self.hub.project = "QuickAgent".into();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;
                self.hub.active = Some(HubMeeting {
                    room_id: "room_proj".into(),
                    code: "QA84-9217-3056".into(),
                    host: "梁辰".into(),
                    project: Some("QuickAgent".into()),
                    expires_at: now + 24 * 60 * 1000,
                });
                self.hub.mails = vec![
                    HubMail {
                        seq: 1,
                        from: "dev_li".into(),
                        room_id: "room_proj".into(),
                        sender: "李明".into(),
                        created_at: now - 300_000,
                        kind: "text".into(),
                        text: "刚测完编译加速三刀优化，Windows 下二次构建直接快了 15 秒！".into(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                        reply_to_seq: None,
                        recalled_at: None,
                    },
                    HubMail {
                        seq: 2,
                        from: "dev_me".into(),
                        room_id: "room_proj".into(),
                        sender: "梁辰".into(),
                        created_at: now - 180_000,
                        kind: "text".into(),
                        text: "太好了，顺便测下 PDF 中文批注自定义颜色和侧边栏工作区复制地址。".into(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                        reply_to_seq: Some(1),
                        recalled_at: None,
                    },
                    HubMail {
                        seq: 3,
                        from: "dev_li".into(),
                        room_id: "room_proj".into(),
                        sender: "李明".into(),
                        created_at: now - 60_000,
                        kind: "mention".into(),
                        text: "@架构助手 帮忙整理一下 v0.2.6 的发版说明和回归清单。".into(),
                        agent_id: Some("ag_me".into()),
                        agent_owner: Some("dev_me".into()),
                        agent_name: Some("架构助手".into()),
                        reply_to_seq: None,
                        recalled_at: None,
                    },
                    HubMail {
                        seq: 4,
                        from: "dev_li".into(),
                        room_id: "room_dm_online".into(),
                        sender: "李明".into(),
                        created_at: now - 30_000,
                        kind: "text".into(),
                        text: "😄🤣😄 有空看下刚才的联调日志吗？".into(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                        reply_to_seq: None,
                        recalled_at: None,
                    },
                    HubMail {
                        seq: 5,
                        from: "dev_li".into(),
                        room_id: "room_proj".into(),
                        sender: "李明".into(),
                        created_at: now - 20_000,
                        kind: "forward".into(),
                        text: serde_json::json!({
                            "bundle_id": "fwd_demo_001",
                            "title": "QuickAgent v0.2.7 联调群的聊天记录",
                            "count": 3,
                            "preview": [
                                { "sender": "李明", "summary": "已经定位到代理问题了" },
                                { "sender": "梁辰", "summary": "[图片] proxy_trace.png" },
                                { "sender": "王芳", "summary": "👍 回归测试全部通过" }
                            ]
                        })
                        .to_string(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                        reply_to_seq: None,
                        recalled_at: None,
                    },
                    HubMail {
                        seq: 6,
                        from: "dev_li".into(),
                        room_id: "room_proj".into(),
                        sender: "李明".into(),
                        created_at: now - 12_000,
                        kind: "voice".into(),
                        text: serde_json::json!({
                            "id": "att_demo_voice_001",
                            "mime": "audio/wav",
                            "size": 192_000,
                            "duration_ms": 12_000,
                            "peaks": [18, 42, 76, 54, 88, 92, 64, 38, 72, 95, 68, 44, 58, 82, 48, 30]
                        })
                        .to_string(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                        reply_to_seq: None,
                        recalled_at: None,
                    },
                    HubMail {
                        seq: 7,
                        from: "dev_me".into(),
                        room_id: "room_proj".into(),
                        sender: "梁辰".into(),
                        created_at: now - 8_000,
                        kind: "video".into(),
                        text: serde_json::json!({
                            "id": "att_demo_video_001",
                            "name": "QuickAgent-v0.2.8-演示录屏.mp4",
                            "mime": "video/mp4",
                            "size": 8_420_000,
                            "duration_ms": 84_000,
                            "width": 1280,
                            "height": 720,
                            "thumb_id": ""
                        })
                        .to_string(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                        reply_to_seq: None,
                        recalled_at: None,
                    },
                    HubMail {
                        seq: 8,
                        from: "dev_li".into(),
                        room_id: "room_proj".into(),
                        sender: "李明".into(),
                        created_at: now - 5_000,
                        kind: "audio".into(),
                        text: serde_json::json!({
                            "id": "att_demo_audio_001",
                            "name": "周会评审录音.wav",
                            "mime": "audio/wav",
                            "size": 1_240_000,
                            "duration_ms": 62_000,
                            "peaks": [22, 52, 68, 40, 82, 94, 62, 48, 74, 88, 56, 34, 64, 78, 46, 60]
                        })
                        .to_string(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                        reply_to_seq: None,
                        recalled_at: None,
                    },
                ];
                self.hub.pins.insert(
                    "room_proj".into(),
                    vec![HubPin {
                        seq: 1,
                        pinned_by: "dev_me".into(),
                        pinned_at: now - 10_000,
                    }],
                );
                self.hub.reactions = vec![
                    HubReaction {
                        room_id: "room_proj".into(),
                        seq: 1,
                        emoji: "👍".into(),
                        count: 3,
                        mine: true,
                    },
                    HubReaction {
                        room_id: "room_proj".into(),
                        seq: 1,
                        emoji: "🚀".into(),
                        count: 2,
                        mine: false,
                    },
                ];
                self.hub.blocked_users = vec![HubBlockedUser {
                    id: "dev_spam".into(),
                    name: "广告号001".into(),
                    created_at: now - 500_000,
                }];
                self.hub.invitations = vec![HubMeeting {
                    room_id: "room_inv_1".into(),
                    code: "MT55-1029-8841".into(),
                    host: "张工".into(),
                    project: Some("Studio3D 评审".into()),
                    expires_at: now + 18 * 60 * 1000,
                }];
            }
                    _ => {
                        if self.state.active_task_id.is_none() {
                            if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                                let id = first.task_id.clone();
                                tasks_out.push(self.update(Message::SelectTask(id)));
                            }
                        }
                    }
                }
    }
}