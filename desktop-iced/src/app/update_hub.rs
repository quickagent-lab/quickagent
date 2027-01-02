use super::*;
use crate::kernel::hub::{meeting_code, request, server_origin};
use crate::kernel::hub_voice::{self, Call, Control};
use HubAction as A;
use std::{collections::HashMap, fs};

#[path = "update_hub_storage.rs"]
mod storage;
#[cfg(test)]
#[path = "update_hub_tests.rs"]
mod tests;

use storage::{
    credentials, credentials_mirror, legacy_path, receipts, save_device, save_saved_logins,
    upsert_saved_profile, valid_name,
};

#[derive(Default)]
pub(crate) struct Hub {
    pub open: bool,
    pub device: Option<HubDevice>,
    legacy: Option<HubDevice>,
    pub server: String,
    pub name: String,
    pub password: String,
    pub invite_code: String,
    pub remember_login: bool,
    pub saved_profiles: Vec<HubSavedProfile>,
    pending_login_password: Option<String>,
    pub rooms: Vec<HubRoom>,
    pub invitations: Vec<HubMeeting>,
    pub active: Option<HubMeeting>,
    pub preview: Option<HubMeeting>,
    pub colleague: String,
    pub selected: String,
    pub mails: Vec<HubMail>,
    pub draft: String,
    pub editor: iced::widget::text_editor::Content,
    pub task: bool,
    pub project: String,
    pub agent_name: String,
    pub targets: HashMap<String, (String, bool)>,
    pub voice: Option<Call>,
    pub host_share: Option<HostShareSession>,
    pub guest_share: Option<GuestShareSession>,
    call_id: u64,
    pub code: String,
    pub notice: String,
    pub error: String,
    pub status: String,
    pub busy: bool,
    pub confirming: bool,
    pub panel_open: bool,
    pub panel_tab: HubPanelTab,
    pub room_menu_open: bool,
    pub room_menu_confirm: Option<HubRoomMenuConfirm>,
    pub inbox: quickagent_bridge::hub_inbox::HubInboxStore,
    pub policy: quickagent_bridge::hub_inbox::HubPolicyStore,
    pub policy_input: String,
    pub notifications: Vec<HubNotification>,
    pub msg_menu: Option<HubMsgContextMenu>,
    pub picker_open: bool,
    pub picker_tab: HubPickerTab,
    pub emoji_cat: usize,
    pub avatar_picker_open: bool,
    pub me_avatar: String,
    pub user_avatars: HashMap<String, String>,
    pub avatar_cache: HashMap<String, std::path::PathBuf>,
    pub avatar_fetching: std::collections::HashSet<String>,
    pub uploading: bool,
    pub media_cache: HashMap<String, std::path::PathBuf>,
    pub media_fetching: std::collections::HashSet<String>,
    pub download_store: crate::kernel::hub::HubDownloadStore,
    pub downloads: HashMap<String, HubDownload>,
    pub live_relay: crate::kernel::hub_file_relay::LiveRelayStore,
    pub live_transfers: HashMap<String, HubLiveTransfer>,
    pub room_filter: String,
    pub online_users: Vec<HubDirectoryUser>,
    pub friend_requests: Vec<HubFriendRequest>,
    pub outgoing_requests: Vec<HubFriendRequest>,
    pub directory_query: String,
    pub directory_note: String,
    pub directory_results: Option<HubDirectoryPage>,
    pub notified_friend_reqs: std::collections::HashSet<String>,
    pub initial_sync_done: bool,
    pub staged_files: Vec<HubStagedFile>,
    pub file_drag_hover: bool,
    pub reply_to: HashMap<String, i64>,
    pub highlighted_seq: Option<i64>,
    pub recalled_texts: HashMap<i64, String>,
    pub deleted_seqs: std::collections::HashSet<i64>,
    // Phase 2 state
    pub selecting: bool,
    pub selected_seqs: std::collections::HashSet<i64>,
    pub forward_draft: Option<HubForwardDraft>,
    pub forward_reader: Option<HubForwardBundle>,
    pub pins: HashMap<String, Vec<HubPin>>,
    pub reactions: Vec<HubReaction>,
    pub room_prefs: HashMap<String, HubRoomPref>,
    pub blocked_users: Vec<HubBlockedUser>,
    pub zoom_seq: Option<i64>,
    pub zoom_font_size: f32,
    pub translations: HashMap<i64, String>,
    pub hidden_translations: std::collections::HashSet<i64>,
    pub search_open: bool,
    pub search_query: String,
    pub search_tab: HubSearchTab,
    pub favorites_open: bool,
    pub favorites: Vec<HubFavoriteItem>,
    pub favorites_tab: String,
    pub reminder_seq: Option<i64>,
    pub reminders: Vec<quickagent_bridge::hub_local_db::HubReminder>,
    pub due_reminders: Vec<quickagent_bridge::hub_local_db::HubReminder>,
    // Phase 3 state
    pub screenshot: Option<ScreenshotSession>,
    pub longshot: Option<LongShotPreview>,
    // Phase 4 state
    pub media_player: Option<ActiveMediaPlayer>,
    pub voice_player: Option<ActiveVoicePlayer>,
    pub voice_recorder: Option<ActiveVoiceRecorder>,
    pub voice_played: std::collections::HashSet<i64>,
    // Phase 5 state (Room Drive + per-room sync rules + in-chat private drive upload progress)
    pub drive: super::update_hub_drive::HubDriveState,
    pub drive_sync_rules: HashMap<String, quickagent_bridge::hub_local_db::DriveSyncRule>,
    pub drive_upload_store: crate::kernel::hub_drive::DriveUploadStore,
    pub drive_uploads: Vec<HubDriveUpload>,
    // NES console floating Hub mini-app overlay
    pub nes_overlay_open: bool,
    pub nes_overlay_draft: String,
    pub nes_overlay_note: String,
    pub nes_overlay_stickers: bool,
    pub nes_overlay_sticker_pack: usize,
    pub nes_pending_invite_room: Option<String>,
    pub nes_sending_invite: bool,
    pub group_create_name: String,
    pub group_invite_name: String,
    pub group_details: Option<HubGroupDetails>,
    pub group_loading: bool,
    pub group_confirm: Option<String>,
    polling: bool,
    serial: u64,
    cursor: i64,
    event_cursor: i64,
    seen: HashMap<String, i64>,
    pub(super) retry_id: Option<String>,
    drafts: HashMap<String, (String, bool, Option<String>)>,
    resume: Option<(String, String)>,
    deciding: Option<String>,
}

impl Hub {
    pub fn legacy_server(&self) -> Option<&str> {
        self.legacy.as_ref().map(|d| d.server.as_str())
    }

    pub fn can_upgrade(&self) -> bool {
        self.legacy_server()
            .and_then(|s| server_origin(s).ok())
            .is_some_and(|origin| server_origin(&self.server).ok().as_ref() == Some(&origin))
    }

    pub fn share_active(&self) -> bool {
        self.host_share.is_some() || self.guest_share.is_some()
    }

    pub(crate) fn close_all_modals(&mut self) {
        self.drive.open = false;
        self.drive.renaming_id = None;
        self.search_open = false;
        self.favorites_open = false;
        self.forward_draft = None;
        self.forward_reader = None;
        self.zoom_seq = None;
        self.reminder_seq = None;
        self.screenshot = None;
        self.longshot = None;
        self.media_player = None;
        self.avatar_picker_open = false;
        self.picker_open = false;
        self.msg_menu = None;
        self.room_menu_open = false;
        self.room_menu_confirm = None;
    }

    pub(super) fn select_room_by_id(&mut self, id: String) {
        self.select(id);
    }

    pub(super) fn send_raw_message(
        &mut self,
        room_id: &str,
        client_id: &str,
        kind: &str,
        text: &str,
    ) -> Task<Message> {
        self.call(
            "messages",
            json!({
                "room_id": room_id,
                "client_id": client_id,
                "kind": kind,
                "text": text,
                "agent_id": null,
            }),
        )
    }

    pub(super) fn serial_next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    pub(super) fn send_custom_message(
        &mut self,
        room_id: &str,
        client_id: &str,
        kind: &str,
        body: String,
    ) -> Task<Message> {
        self.call(
            "messages",
            json!({
                "room_id": room_id,
                "client_id": client_id,
                "kind": kind,
                "text": body,
                "agent_id": null,
            }),
        )
    }

    fn key(&self, room: &str) -> String {
        self.device
            .as_ref()
            .map(|d| format!("{}:{}:{}", d.server, d.id, room))
            .unwrap_or_default()
    }

    pub fn unread_count(&self, room: &str) -> usize {
        let Some(d) = &self.device else { return 0 };
        let local_seen = self.seen.get(&self.key(room)).copied().unwrap_or(0);
        let remote_seen = self.room_prefs.get(room).map(|p| p.read_seq).unwrap_or(0);
        let seen = local_seen.max(remote_seen);
        self.mails
            .iter()
            .filter(|m| {
                m.room_id == room
                    && m.from != d.id
                    && m.seq > seen
                    && m.recalled_at.is_none()
                    && !self.deleted_seqs.contains(&m.seq)
            })
            .count()
    }

    pub fn unread(&self, room: &str) -> bool {
        if self.unread_count(room) > 0 {
            return true;
        }
        self.device.is_some()
            && !self.seen.contains_key(&self.key(room))
            && self
                .rooms
                .iter()
                .any(|r| r.id == room && r.kind == "meeting")
    }

    pub(super) fn read_selected(&mut self, persist: bool) {
        if (self.open || self.nes_overlay_open) && !self.confirming && self.unread(&self.selected) {
            self.seen.insert(self.key(&self.selected), self.cursor);
            if persist {
                let _ = fs::write(
                    receipts(),
                    serde_json::to_vec(&self.seen).unwrap_or_default(),
                );
            }
        }
    }

    pub(super) fn select(&mut self, id: String) {
        if id == self.selected {
            return;
        }
        if !self.selected.is_empty() {
            self.drafts.insert(
                self.selected.clone(),
                (
                    std::mem::take(&mut self.draft),
                    self.task,
                    self.retry_id.take(),
                ),
            );
        }
        self.voice = None;
        self.project.clear();
        self.agent_name.clear();
        self.selected = id;
        (self.draft, self.task, self.retry_id) =
            self.drafts.remove(&self.selected).unwrap_or_default();
        self.editor = iced::widget::text_editor::Content::with_text(&self.draft);
    }

    fn sign_out(&mut self, persist: bool, expired: bool) {
        self.live_relay.cancel_all();
        self.drive_upload_store.cancel_all();
        self.drive_uploads.clear();
        self.download_store.cancel_all();
        self.downloads.clear();
        let Some(d) = self.device.take() else { return };
        self.select(String::new());
        let remember_login = self.remember_login;
        let saved_profiles = std::mem::take(&mut self.saved_profiles);
        let restored_pwd = if remember_login {
            saved_profiles
                .iter()
                .find(|p| {
                    p.server.trim().eq_ignore_ascii_case(d.server.trim())
                        && p.name.trim().eq_ignore_ascii_case(d.name.trim())
                })
                .map(|p| p.password.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut next = Self {
            open: self.open,
            serial: self.serial,
            legacy: self.legacy.take(),
            server: d.server.clone(),
            name: d.name,
            password: restored_pwd,
            remember_login,
            saved_profiles,
            seen: std::mem::take(&mut self.seen),
            ..Self::default()
        };
        if expired {
            next.resume = Some((d.server, d.id));
            next.drafts = std::mem::take(&mut self.drafts);
            next.error = "登录已过期，请重新登录".into();
        }
        if persist {
            let _ = fs::remove_file(credentials_mirror());
            if let Err(e) = fs::remove_file(credentials())
                && e.kind() != std::io::ErrorKind::NotFound
            {
                next.error = format!("本地会话文件清理失败：{e}");
            }
        }
        *self = next;
    }

    pub(super) fn call(&mut self, op: &'static str, body: serde_json::Value) -> Task<Message> {
        let (server, token) = match op {
            "upgrade" if self.can_upgrade() => {
                let old = self.legacy.as_ref().unwrap();
                (old.server.clone(), Some(old.token.clone()))
            }
            "upgrade" => {
                self.error = "只能在原服务器升级".into();
                return Task::none();
            }
            "register" | "login" => (self.server.clone(), None),
            _ => {
                let Some(d) = &self.device else {
                    return Task::none();
                };
                (d.server.clone(), Some(d.token.clone()))
            }
        };
        // A foreground operation supersedes an outstanding read, never another write.
        self.serial += 1;
        let serial = self.serial;
        self.polling = op == "sync";
        self.busy = !self.polling;
        if self.busy {
            self.error.clear();
            self.notice.clear();
        }
        Task::perform(request(server, token, op, body), move |result| {
            Message::Hub(A::Finished { serial, op, result })
        })
    }

    pub(super) fn sync(&mut self) -> Task<Message> {
        if self.device.is_none() || self.busy || self.polling || self.confirming {
            return Task::none();
        }
        self.call(
            "sync",
            json!({"after": self.cursor, "event_after": self.event_cursor}),
        )
    }

    pub(super) fn apply_page(&mut self, page: HubPage, persist: bool) -> bool {
        if page.cursor < self.cursor || (page.more && page.cursor == self.cursor) {
            self.status = "同步游标无效".into();
            return false;
        }
        self.rooms = page.rooms;
        self.invitations = page.invitations;
        self.online_users = page.online_users;
        self.friend_requests = page.friend_requests;
        self.outgoing_requests = page.outgoing_requests;
        self.me_avatar = page.me_avatar;
        self.user_avatars = page.avatars;
        self.pins = page.pins;
        self.reactions = page.reactions;
        self.room_prefs = page.room_prefs;
        self.blocked_users = page.blocked_users;
        self.reconcile_directory_from_sync();
        self.notify_new_friend_requests();
        if self.active != page.active {
            self.colleague.clear();
        }
        self.active = page.active;
        if self.selected.is_empty() || !self.rooms.iter().any(|r| r.id == self.selected) {
            if let Some(room) = self.rooms.first() {
                self.select(room.id.clone());
            } else if !self.selected.is_empty() {
                self.select(String::new());
            }
        }
        self.status = "已连接".into();
        let had_updates = !page.messages.is_empty() || !page.events.is_empty();
        self.cursor = page.cursor;
        if page.event_cursor > self.event_cursor {
            self.event_cursor = page.event_cursor;
        }
        for incoming in page.messages {
            if let Some(existing) = self.mails.iter_mut().find(|m| m.seq == incoming.seq) {
                *existing = incoming;
            } else {
                self.mails.push(incoming);
            }
        }
        for ev in page.events {
            if ev.kind == "recall"
                && let Some(seq) = ev.payload["seq"].as_i64()
            {
                let recalled_at = ev.payload["recalled_at"].as_i64().unwrap_or(ev.created_at);
                if let Some(m) = self.mails.iter_mut().find(|m| m.seq == seq) {
                    m.recalled_at = Some(recalled_at);
                    m.text.clear();
                }
            }
        }
        self.read_selected(persist);
        if persist && had_updates {
            self.persist_local_cache();
        }
        page.more
    }
}

impl QuickAgentApp {
    pub(super) fn update_hub(&mut self, action: A) -> Task<Message> {
        let persist = self.persist_ui_prefs;
        match action {
            A::Open => {
                self.state.active_dock = ActiveDock::Hub;
                self.state.active_modal = None;
                self.state.open_row_menu = None;
                let h = &mut self.hub;
                h.open = true;
                h.nes_overlay_open = false;
                h.panel_open = h.rooms.is_empty()
                    || !h.invitations.is_empty()
                    || !h.friend_requests.is_empty()
                    || h.active.is_some()
                    || h.pending_inbox_count() > 0;
                h.read_selected(persist);
                if persist {
                    h.inbox = super::update_hub_inbox::load_desktop_inbox();
                }
                self.load_hub_drive_sync_rules();
                self.scan_hub_file_download_states();
                return self.hub.sync();
            }
            A::Close => {
                let h = &mut self.hub;
                h.voice = None;
                h.guest_share = None;
                h.msg_menu = None;
                h.open = false;
                h.password.clear();
                h.confirming = false;
                if self.state.active_dock == ActiveDock::Hub {
                    self.state.active_dock = ActiveDock::Home;
                }
                return Task::none();
            }
            _ => {}
        }
        let h = &mut self.hub;
        match action {
            A::Open | A::Close => unreachable!(),
            A::NotifClick(_) | A::NotifDismiss(_) | A::InboxReload => {
                return self.update_hub_inbox(action);
            }
            A::SharePoll
            | A::ShareStop
            | A::ShareSetMode(_)
            | A::ShareGrantControl { .. }
            | A::ShareDismissRequest(_) => return self.update_hub_share(action),
            A::NesOverlayToggle
            | A::NesOverlayClose
            | A::NesOverlayDraft(_)
            | A::NesOverlayNote(_)
            | A::NesOverlaySend
            | A::NesOverlayToggleStickers
            | A::NesOverlayStickerPack(_)
            | A::NesOverlaySendInvite
            | A::NesOverlayCaptureScreenshot
            | A::NesInviteCoverUploaded { .. }
            | A::NesJoinInvite { .. } => return self.update_hub_nes(action),
            A::AttachmentFetched { .. }
            | A::AttachmentUploaded { .. }
            | A::AvatarFetched { .. }
            | A::DownloadPoll
            | A::PauseAttachmentDownload(_)
            | A::OpenAttachmentExternal(_)
            | A::RevealAttachmentInOs(_) => return self.update_hub_media(action),
            A::VideoUploaded { .. } | A::AudioUploaded { .. } => {
                return self.update_hub_phase4(action);
            }
            A::DrivePrivateRoomCreated(_)
            | A::DriveChatFileUploaded { .. }
            | A::DriveUploadPoll
            | A::DriveUploadCancel(_)
            | A::DriveUploadRetry(_)
            | A::DriveUploadDone { .. }
            | A::DriveDownloadDone { .. }
            | A::PauseDriveDownload(_)
            | A::DriveListingLoaded { .. }
            | A::DriveOpDone(_)
            | A::DriveSyncFinished(_) => return self.update_hub_drive(action),
            A::FileDragHover(hover) => {
                h.file_drag_hover = hover && h.open;
                return Task::none();
            }
            A::StageLocalPaths(_) => return self.update_hub_actions(action),
            A::TogglePanel => {
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                h.panel_open = !h.panel_open;
            }
            A::SetPanelTab(tab) => {
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                h.panel_open = true;
                h.panel_tab = tab;
                if tab == HubPanelTab::Contacts
                    && h.directory_results.is_none()
                    && h.device.is_some()
                    && !h.busy
                {
                    let q = h.directory_query.trim().to_owned();
                    return h.call("contacts/directory", json!({ "query": q }));
                }
                if tab == HubPanelTab::Room {
                    if let Some(rid) = h.rooms.iter().find(|r| r.id == h.selected && r.is_group_chat()).map(|r| r.id.clone()) {
                        return self.fetch_group_members_task(rid);
                    }
                }
            }
            A::ToggleRoomMenu => {
                let next = !h.room_menu_open;
                if next {
                    h.picker_open = false;
                    h.msg_menu = None;
                    h.avatar_picker_open = false;
                }
                h.room_menu_open = next;
                h.room_menu_confirm = None;
            }
            A::CloseRoomMenu => {
                h.room_menu_open = false;
                h.room_menu_confirm = None;
            }
            A::ArmRoomMenuConfirm(confirm) => {
                h.room_menu_confirm = confirm;
            }
            A::Tick => {
                self.check_due_hub_reminders();
                let av_task = self.poll_hub_av_state();
                return Task::batch([av_task, self.hub.sync()]);
            }
            A::RemoteTick => return self.poll_hub_remote(true),
            A::RemoteCommands(cmds) => return self.handle_hub_remote_commands(cmds),
            A::AvTick => {
                return self.poll_hub_av_state();
            }
            A::VoiceLeave => {
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                h.voice = None;
                h.notice = "已挂断".into();
            }
            A::VoiceMute => {
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                if let Some(c) = &h.voice {
                    c.toggle();
                }
            }
            A::VoiceEnded(id, result) => {
                if h.call_id == id && h.voice.take().is_some() {
                    if let Err(e) = result {
                        h.error = e;
                    }
                }
            }
            A::Finished { serial, op, result } => {
                if serial != h.serial || !(h.busy || h.polling) {
                    return Task::none();
                }
                h.busy = false;
                h.polling = false;
                let deciding = h.deciding.take();
                match result {
                    Err(e) if op == "sync" => {
                        h.status = format!("{e} · 正在重试");
                        for room in &mut h.rooms {
                            room.online = false;
                        }
                    }
                    Err(e) => {
                        if matches!(op, "login" | "register" | "upgrade")
                            && let Some(pwd) = h.pending_login_password.take()
                        {
                            h.password = pwd;
                        }
                        h.error = e;
                    }
                    Ok(HubReply::Expired) => h.sign_out(persist, op != "logout"),
                    Ok(HubReply::Synced(page)) => {
                        let new_mails = page.messages.clone();
                        let more = h.apply_page(page, persist);
                        if !h.drive_uploads.is_empty() {
                            let synced_ids: std::collections::HashSet<String> = h
                                .mails
                                .iter()
                                .filter(|m| {
                                    matches!(
                                        m.kind.as_str(),
                                        "file" | "image" | "video" | "audio" | "voice"
                                    )
                                })
                                .filter_map(|m| {
                                    serde_json::from_str::<serde_json::Value>(&m.text)
                                        .ok()
                                        .and_then(|v| v["id"].as_str().map(str::to_owned))
                                })
                                .collect();
                            h.drive_upload_store.prune_synced(&synced_ids);
                            h.drive_uploads = h.drive_upload_store.snapshot();
                        }
                        let mut tasks = Vec::new();
                        if more {
                            tasks.push(self.hub.sync());
                        }
                        tasks.push(self.process_new_hub_messages(&new_mails));
                        tasks.push(self.queue_missing_hub_image_downloads());
                        tasks.push(self.queue_missing_hub_avatar_downloads());
                        return Task::batch(tasks);
                    }
                    Ok(HubReply::Done) if op == "logout" => h.sign_out(persist, false),
                    Ok(reply) => {
                        if let Some(id) = deciding {
                            h.invitations.retain(|m| m.room_id != id);
                            if h.preview.as_ref().is_some_and(|m| m.room_id == id) {
                                h.preview = None;
                                h.code.clear();
                            }
                        }
                        match reply {
                            HubReply::Session(device) => {
                                let pending_pwd = h.pending_login_password.take().unwrap_or_default();
                                if h.resume.take()
                                    != Some((device.server.clone(), device.id.clone()))
                                {
                                    h.drafts.clear();
                                }
                                let saved_pwd = if h.remember_login {
                                    pending_pwd
                                } else {
                                    String::new()
                                };
                                upsert_saved_profile(
                                    &mut h.saved_profiles,
                                    device.server.clone(),
                                    device.name.clone(),
                                    saved_pwd,
                                );
                                if persist {
                                    save_saved_logins(h.remember_login, &h.saved_profiles);
                                    if let Err(e) = save_device(&device) {
                                        h.error = format!("凭据未保存，仅本次有效：{e}");
                                    }
                                }
                                if op == "upgrade" {
                                    h.legacy = None;
                                    if persist {
                                        let _ = fs::remove_file(legacy_path());
                                    }
                                }
                                h.device = Some(device);
                                if persist {
                                    h.load_local_cache();
                                }
                                h.status = "正在连接…".into();
                            }
                            HubReply::Created(m) => {
                                h.select(m.room_id.clone());
                                h.active = Some(m);
                                h.panel_open = true;
                                h.panel_tab = HubPanelTab::Meetings;
                            }
                            HubReply::Preview(m) => {
                                h.preview = Some(m);
                                h.panel_open = true;
                                h.panel_tab = HubPanelTab::Meetings;
                            }
                            HubReply::Joined(id) => h.select(id),
                            HubReply::Directory(page) => {
                                h.directory_results = Some(page);
                                return Task::none();
                            }
                            HubReply::FriendRequested { status, room_id } => {
                                h.directory_note.clear();
                                match status.as_str() {
                                    "accepted" => {
                                        h.notice = "对方也向你发过申请，已自动成为好友".into();
                                        if let Some(id) = room_id {
                                            h.select(id);
                                        }
                                    }
                                    "already_friend" => {
                                        h.notice = "你们已经是好友了".into();
                                        if let Some(id) = room_id {
                                            h.select(id);
                                        }
                                    }
                                    _ => {
                                        h.notice = "好友申请已发送，等待对方确认".into();
                                    }
                                }
                            }
                            HubReply::FriendAccepted(room_id) => {
                                h.notice = "已通过好友申请，现在可以开始聊天了".into();
                                h.select(room_id);
                            }
                            HubReply::AvatarUpdated(avatar) => {
                                h.me_avatar = avatar.clone();
                                if let Some(d) = &h.device {
                                    if avatar.is_empty() {
                                        h.user_avatars.remove(&d.id);
                                    } else {
                                        h.user_avatars.insert(d.id.clone(), avatar);
                                    }
                                }
                                h.avatar_picker_open = false;
                                h.notice = "头像已更新".into();
                                return Task::none();
                            }
                            HubReply::Done if op == "friends/decline" => {
                                h.notice = "已处理好友申请".into();
                            }
                            HubReply::Done if op == "meetings/close" => {
                                h.active = None;
                                h.colleague.clear();
                                h.notice = "已停止邀请，群聊仍可继续".into();
                            }
                            HubReply::Done if op == "meetings/invite" => {
                                h.colleague.clear();
                                h.notice = "群聊邀请已发送".into();
                            }
                            HubReply::Done if op == "groups/project" => {
                                h.notice = "已更新群聊名称".into();
                                h.project.clear();
                            }
                            HubReply::Done if op == "groups/agent" => {
                                h.notice = "已更新我的 Agent 成员".into();
                                h.agent_name.clear();
                            }
                            HubReply::Done if op == "messages/forward" => {
                                h.notice = "消息已转发".into();
                            }
                            HubReply::Done if op == "messages/pin" => {
                                h.notice = "置顶状态已更新".into();
                            }
                            HubReply::Done if op == "messages/react" => {}
                            HubReply::Done if op == "favorites/add" => {
                                h.notice = "已加入个人收藏夹".into();
                            }
                            HubReply::Done if op == "favorites/remove" => {
                                h.notice = "已移出收藏夹".into();
                            }
                            HubReply::Done if op == "rooms/prefs" => {}
                            HubReply::Done if op == "friends/remove" => {
                                h.selected.clear();
                                h.notice = "已解除好友关系".into();
                            }
                            HubReply::Done if op == "contacts/block" => {
                                h.selected.clear();
                                h.notice = "已加入黑名单，已拦截其私聊与申请".into();
                            }
                            HubReply::Done if op == "contacts/unblock" => {
                                h.notice = "已移出黑名单".into();
                            }
                            HubReply::Done => h.notice = "已拒绝邀请".into(),
                            HubReply::Recalled { seq, recalled_at } => {
                                if let Some(m) = h.mails.iter_mut().find(|m| m.seq == seq) {
                                    m.recalled_at = Some(recalled_at);
                                    m.text.clear();
                                }
                                if persist {
                                    h.persist_local_cache();
                                }
                                h.notice = "消息已撤回".into();
                            }
                            HubReply::Sent => {
                                h.targets.remove(&h.selected);
                                h.reply_to.remove(&h.selected);
                                h.draft.clear();
                                h.editor = Default::default();
                                h.retry_id = None;
                                h.task = false;
                            }
                            HubReply::Synced(_) | HubReply::Expired => unreachable!(),
                        }
                        return h.sync();
                    }
                }
            }
            _ if h.busy || (!h.open && !h.nes_overlay_open) => {}
            A::Server(v) => {
                if v != h.server {
                    if let Some(matched) = h
                        .saved_profiles
                        .iter()
                        .find(|p| p.server.trim().eq_ignore_ascii_case(v.trim()))
                        .cloned()
                    {
                        if h.name.trim().is_empty() {
                            h.name = matched.name.clone();
                        }
                        if h.remember_login
                            && h.name.trim().eq_ignore_ascii_case(matched.name.trim())
                        {
                            h.password = matched.password;
                        } else {
                            h.password.clear();
                        }
                    } else {
                        h.password.clear();
                    }
                }
                h.server = v;
            }
            A::Name(v) => {
                if let Some(matched) = h
                    .saved_profiles
                    .iter()
                    .find(|p| {
                        p.server.trim().eq_ignore_ascii_case(h.server.trim())
                            && p.name.trim().eq_ignore_ascii_case(v.trim())
                    })
                    .cloned()
                    && h.remember_login
                    && !matched.password.is_empty()
                {
                    h.password = matched.password;
                }
                h.name = v;
            }
            A::Password(v) => h.password = v,
            A::InviteCode(v) => h.invite_code = v,
            A::ToggleRememberLogin => {
                h.remember_login = !h.remember_login;
                if !h.remember_login {
                    for p in &mut h.saved_profiles {
                        p.password.clear();
                    }
                }
                if persist {
                    save_saved_logins(h.remember_login, &h.saved_profiles);
                }
            }
            A::SelectSavedProfile(idx) => {
                if let Some(prof) = h.saved_profiles.get(idx).cloned() {
                    h.server = prof.server;
                    h.name = prof.name;
                    h.password = if h.remember_login {
                        prof.password
                    } else {
                        String::new()
                    };
                    h.error.clear();
                }
            }
            A::RemoveSavedProfile(idx) => {
                if idx < h.saved_profiles.len() {
                    h.saved_profiles.remove(idx);
                    if persist {
                        save_saved_logins(h.remember_login, &h.saved_profiles);
                    }
                }
            }
            A::Login | A::Register | A::Upgrade if h.device.is_none() => {
                if !valid_name(h.name.trim()) || !(8..=128).contains(&h.password.chars().count()) {
                    h.error = "账号限 1–32 个字母、汉字、数字或 ._-，密码限 8–128 个字符".into();
                    return Task::none();
                }
                let op = match action {
                    A::Upgrade => "upgrade",
                    A::Login => "login",
                    _ => "register",
                };
                let password = std::mem::take(&mut h.password);
                h.pending_login_password = Some(password.clone());
                let mut payload = json!({
                    "name": h.name.trim(),
                    "password": password,
                    "kind": "desktop",
                });
                if op == "register" && !h.invite_code.trim().is_empty() {
                    payload["invite_code"] = json!(h.invite_code.trim());
                }
                return h.call(op, payload);
            }
            A::Login | A::Register | A::Upgrade => {}
            _ if h.device.is_none() => {}
            A::ConfirmLogout => h.confirming = true,
            A::CancelLogout => h.confirming = false,
            A::Logout if h.confirming => return h.call("logout", json!({})),
            A::Logout => {}
            _ if h.confirming => {}
            A::Create => return h.call("meetings", json!({})),
            A::Copy(link) => {
                if let (Some(m), Some(d)) = (&h.active, &h.device) {
                    let value = if link {
                        format!("{}/agent/#meeting={}", d.server, m.code)
                    } else {
                        m.code.clone()
                    };
                    h.notice = "已复制".into();
                    return iced::clipboard::write(value);
                }
            }
            A::Stop(id) => {
                if let Some(m) = &h.active
                    && m.room_id == id
                {
                    return h.call("meetings/close", json!({"room_id": m.room_id}));
                }
            }
            A::Colleague(v) => h.colleague = v,
            A::Invite(id) => {
                if !valid_name(h.colleague.trim()) {
                    h.error = "请输入有效的同事账号".into();
                } else if let Some(m) = &h.active
                    && m.room_id == id
                {
                    return h.call(
                        "meetings/invite",
                        json!({"room_id": m.room_id, "name": h.colleague.trim()}),
                    );
                }
            }
            A::Code(v) => {
                h.code = v;
                h.preview = None;
            }
            A::Preview => match meeting_code(&h.device.as_ref().unwrap().server, &h.code) {
                Ok(code) => return h.call("meetings/preview", json!({"code": code})),
                Err(e) => h.error = e,
            },
            A::Decide(m, accept) => {
                if h.preview.as_ref() == Some(&m) || h.invitations.contains(&m) {
                    h.deciding = Some(m.room_id.clone());
                    let op = if accept {
                        "meetings/accept"
                    } else {
                        "meetings/decline"
                    };
                    return h.call(op, json!({"code": m.code, "room_id": m.room_id}));
                }
            }
            A::Select(id) => {
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                h.group_confirm = None;
                if let Some(is_group) = h.rooms.iter().find(|r| r.id == id).map(|r| r.is_group_chat()) {
                    let rid = id.clone();
                    h.select(id);
                    h.error.clear();
                    h.read_selected(persist);
                    if is_group && h.panel_open && h.panel_tab == HubPanelTab::Room {
                        return self.fetch_group_members_task(rid);
                    }
                }
            }
            A::GroupCreateNameInput(_) | A::GroupCreateSubmit | A::GroupLoadMembers(_)
            | A::GroupMembersLoaded { .. } | A::GroupInviteMemberInput(_) | A::GroupInviteMemberSubmit(_)
            | A::GroupRefreshCode(_) | A::GroupCopyCode(_) | A::GroupSetAdmin { .. }
            | A::GroupTransferOwner { .. } | A::GroupKick { .. } | A::GroupLeave(_)
            | A::GroupDissolve(_) | A::GroupConfirmAction(_) | A::GroupOpDone { .. } => {
                return self.update_hub_groups(action);
            }
            A::RoomFilter(_)
            | A::OpenContactsTab
            | A::ContactSearchInput(_)
            | A::ContactNoteInput(_)
            | A::ContactSearch
            | A::ContactClearSearch
            | A::FriendRequestSend { .. }
            | A::FriendRequestAccept(_)
            | A::FriendRequestDecline(_)
            | A::OpenDirectRoom(_) => return self.update_hub_contacts(action),
            A::TogglePicker
            | A::SetPickerTab(_)
            | A::SetEmojiCategory(_)
            | A::ClosePicker
            | A::ToggleAvatarPicker
            | A::CloseAvatarPicker
            | A::SelectPresetAvatar(_)
            | A::PickCustomAvatar
            | A::UploadCustomAvatar(_)
            | A::AvatarUploaded(_)
            | A::InsertEmoji(_)
            | A::SendSticker { .. }
            | A::PickImage
            | A::PickFile
            | A::SendLocalPath { .. }
            | A::FetchAttachment { .. }
            | A::PreviewImage { .. }
            | A::LiveFileOfferCreated { .. }
            | A::LiveFileAccept { .. }
            | A::LiveFileStartReceive { .. }
            | A::LiveFileCancel(_)
            | A::LiveFileOpenDir(_)
            | A::LiveFilePoll => return self.update_hub_media(action),
            A::ShareStart { .. }
            | A::ShareJoin { .. }
            | A::ShareLeave
            | A::ShareRequestControl
            | A::ShareGuestDraft(_)
            | A::ShareGuestSend
            | A::ShareGuestStop => return self.update_hub_share(action),
            A::ShareObserveDraft(_)
            | A::ShareObserveSend
            | A::OpenMsgMenu(_)
            | A::CloseMsgMenu
            | A::HandToAi(_)
            | A::SaveMsgToInbox(_)
            | A::CopyMsg(_)
            | A::InboxExecute { .. }
            | A::InboxDismiss(_)
            | A::InboxReply(_)
            | A::PolicyColleagueInput(_)
            | A::PolicySet { .. }
            | A::PolicyRemove(_) => return self.update_hub_inbox(action),
            A::PasteClipboard
            | A::PasteResolved { .. }
            | A::RemoveStagedFile(_)
            | A::ClearStagedFiles
            | A::SendStagedFiles
            | A::SetReplyTo(_)
            | A::JumpToMsg(_)
            | A::RecallMsg(_)
            | A::ReEditRecalled(_)
            | A::DeleteMsgLocal(_)
            | A::CopyImageToClipboard(_)
            | A::SaveAttachmentAs(_)
            | A::SaveAttachmentResolved { .. }
            | A::Toast(_, _) => return self.update_hub_actions(action),
            A::EnterMultiSelect(_)
            | A::ToggleSelectMsg(_)
            | A::ExitMultiSelect
            | A::MultiSelectDelete
            | A::MultiSelectFavorite
            | A::MultiSelectHandToAi
            | A::OpenForwardPicker { .. }
            | A::CloseForwardPicker
            | A::ForwardSetMode(_)
            | A::ForwardToggleTarget(_)
            | A::ForwardSearch(_)
            | A::ForwardNote(_)
            | A::SubmitForward
            | A::OpenForwardBundle(_)
            | A::ForwardBundleLoaded(_)
            | A::CloseForwardReader
            | A::TogglePinMsg(_)
            | A::ToggleReaction { .. }
            | A::OpenZoomReader(_)
            | A::CloseZoomReader
            | A::ZoomFontDelta(_)
            | A::TranslateMsg(_)
            | A::TranslateResolved { .. }
            | A::HideTranslation(_)
            | A::OpenSearch
            | A::CloseSearch
            | A::SearchQuery(_)
            | A::SearchTab(_)
            | A::OpenFavorites
            | A::CloseFavorites
            | A::FavoritesLoaded(_)
            | A::AddFavorite(_)
            | A::RemoveFavorite(_)
            | A::FavoritesTab(_)
            | A::OpenReminderPicker(_)
            | A::CloseReminderPicker
            | A::CreateReminder { .. }
            | A::DismissReminder(_)
            | A::RemoveFriend { .. }
            | A::BlockUser { .. }
            | A::UnblockUser(_)
            | A::ToggleRoomPin(_)
            | A::ToggleRoomMute(_) => return self.update_hub_phase2(action),
            A::StartScreenCapture
            | A::EditImageMsg(_)
            | A::ScreenCaptured(_)
            | A::ShotSetTool(_)
            | A::ShotSetColor(_)
            | A::ShotPointerDown(_, _)
            | A::ShotPointerMove(_, _)
            | A::ShotPointerUp(_, _)
            | A::ShotUndo
            | A::ShotResetCrop
            | A::ShotExport(_)
            | A::ShotClose
            | A::GenerateLongShot(_)
            | A::LongShotReady(_)
            | A::LongShotTogglePrivacy
            | A::LongShotToggleWatermark
            | A::LongShotExport(_)
            | A::LongShotClose => return self.update_hub_phase3(action),
            A::StartVoiceRecord
            | A::CancelVoiceRecord
            | A::FinishVoiceRecord
            | A::VoiceUploaded { .. }
            | A::ToggleVoicePlay(_)
            | A::TranscribeVoice(_)
            | A::OpenMediaPlayer { .. }
            | A::CloseMediaPlayer
            | A::MediaPlayerToggle
            | A::MediaPlayerSeek(_)
            | A::MediaPlayerSpeed(_)
            | A::MediaPlayerVolume(_)
            | A::MediaPlayerToggleMute
            | A::MediaPlayerToggleLoop
            | A::MediaPlayerOpenExternal
            | A::MediaPlayerSaveAs => return self.update_hub_phase4(action),
            A::CreatePrivateDrive
            | A::OpenRoomDrive
            | A::CloseRoomDrive
            | A::DriveRefresh
            | A::DriveNavigate(_)
            | A::DriveSearch(_)
            | A::DriveSetFilter(_)
            | A::DriveNewFolderInput(_)
            | A::DriveCreateFolder
            | A::DriveStartRename(_, _)
            | A::DriveRenameInput(_)
            | A::DriveSubmitRename
            | A::DriveCancelRename
            | A::DriveDelete { .. }
            | A::DriveRestore(_)
            | A::DrivePickUpload
            | A::DriveUploadPaths(_)
            | A::DriveDownload { .. }
            | A::DriveShareToChat(_)
            | A::DriveSaveAttachment(_)
            | A::DriveToggleSyncSettings
            | A::DriveSyncToggleKind(_)
            | A::DriveSyncPickFolder
            | A::DriveSyncFolderPicked(_)
            | A::DriveSyncRemoveFolder(_)
            | A::DriveSyncExtsInput(_)
            | A::DriveSyncExcludesInput(_)
            | A::DriveSyncRunNow => return self.update_hub_drive(action),
            _ if !h.rooms.iter().any(|r| r.id == h.selected) => {}
            A::VoiceJoin => {
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                if h.voice.is_none() {
                    let ctrl = std::sync::Arc::new(Control::default());
                    h.voice = Some(Call(ctrl.clone()));
                    h.error.clear();
                    h.notice.clear();
                    let id = uuid::Uuid::new_v4().as_u128() as u64;
                    h.call_id = id;
                    return Task::perform(
                        hub_voice::talk(h.device.clone().unwrap(), h.selected.clone(), ctrl),
                        move |r| Message::Hub(A::VoiceEnded(id, r)),
                    );
                }
            }
            A::Project(name) => h.project = name,
            A::AgentName(name) => h.agent_name = name,
            A::SetProject => {
                return h.call(
                    "groups/project",
                    json!({"room_id":h.selected,"name":h.project.trim()}),
                );
            }
            A::SetAgent(add) => {
                return h.call(
                    "groups/agent",
                    json!({"room_id":h.selected,"name":if add {h.agent_name.trim()}else{""}}),
                );
            }
            A::Mention(id) => {
                if h.rooms
                    .iter()
                    .any(|r| r.id == h.selected && r.agents.iter().any(|a| a.id == id))
                {
                    h.targets.insert(h.selected.clone(), (id, false));
                    h.task = false;
                    h.retry_id = None;
                }
            }
            A::Quote if h.draft.is_empty() => {
                let last = self
                    .state
                    .transcript_blocks
                    .iter()
                    .rev()
                    .find(|block| match block {
                        TranscriptBlock::Assistant { text, .. } => !text.trim().is_empty(),
                        TranscriptBlock::User { .. } => true,
                        _ => false,
                    });
                match last {
                    Some(TranscriptBlock::Assistant {
                        text,
                        streaming: false,
                        tool_progress: None,
                        ..
                    }) if self.state.active_task_id.is_some()
                        && !self.state.is_active_running() =>
                    {
                        h.task = false;
                        if let Some(a) = h.rooms.iter().find(|r| r.id == h.selected).and_then(|r| {
                            r.agents
                                .iter()
                                .find(|a| a.owner == h.device.as_ref().unwrap().id)
                        }) {
                            h.targets.insert(h.selected.clone(), (a.id.clone(), true));
                            h.draft = text.clone();
                        } else {
                            h.targets.remove(&h.selected);
                            h.draft = format!("【Agent 回复】\n{text}");
                        }
                        h.editor = iced::widget::text_editor::Content::with_text(&h.draft);
                        h.retry_id = None;
                        h.error.clear();
                    }
                    _ => h.error = "当前主会话没有可引用的已完成回复".into(),
                }
            }
            A::Quote => {}
            A::Draft(id, _) | A::Send(id) if id != h.selected => {}
            A::Draft(_, edit) => {
                h.editor.perform(edit);
                let next = h.editor.text();
                if next != h.draft {
                    h.draft = next;
                    h.retry_id = None;
                    h.error.clear();
                }
            }
            A::ToggleKind => {
                if h.targets.remove(&h.selected).is_some() {
                    h.task = false;
                } else {
                    h.task = !h.task;
                }
                h.retry_id = None;
            }
            A::Send(_) => {
                if !h.staged_files.is_empty() {
                    return self.update_hub_actions(A::SendStagedFiles);
                }
                if h.draft.trim().is_empty() || h.selected.is_empty() {
                    return Task::none();
                }
                if h.draft.len() > 16_384 {
                    h.error = "单条消息不能超过 16 KiB".into();
                    return Task::none();
                }
                let room = h.rooms.iter().find(|r| r.id == h.selected).unwrap();
                let mut body = h.draft.as_str();
                let mut kind = if h.task { "task" } else { "text" };
                let mut agent_id = None;
                if let Some((target, as_author)) = h.targets.get(&h.selected) {
                    if !room.agents.iter().any(|a| a.id == *target) {
                        h.error = "该 Agent 已退出，请取消选择".into();
                        return Task::none();
                    }
                    kind = if *as_author { "agent" } else { "mention" };
                    agent_id = Some(target);
                } else if !h.task
                    && let Some(rest) = body.trim_start().strip_prefix('@')
                    && let Some((alias, question)) = rest.split_once(char::is_whitespace)
                    && let Some(a) = room
                        .agents
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case(alias))
                {
                    kind = "mention";
                    agent_id = Some(&a.id);
                    body = question.trim_start();
                }
                let body = body.to_owned();
                let agent_id = agent_id.cloned();
                let reply_to_seq = h.reply_to.get(&h.selected).copied();
                let id = h
                    .retry_id
                    .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
                    .clone();
                return h.call(
                    "messages",
                    json!({
                        "room_id": h.selected, "client_id": id,
                        "kind":kind, "text":body, "agent_id":agent_id,
                        "reply_to_seq": reply_to_seq
                    }),
                );
            }
            A::Stage(seq) => {
                let Some(device) = h.device.as_ref() else {
                    return Task::none();
                };
                let Some(mail) = h.mails.iter().find(|m| {
                    m.seq == seq
                        && h.rooms
                            .iter()
                            .find(|r| r.id == h.selected)
                            .is_some_and(|room| m.may_stage(&device.id, room))
                }) else {
                    return Task::none();
                };
                let text = mail.text.clone();
                let mode = self.state.sidebar_mode;
                let occupied = if self.state.active_task_id.is_none() {
                    !self.state.draft.is_empty() || !self.state.composer_attachments.is_empty()
                } else {
                    self.state
                        .session_drafts
                        .contains_key(&MainDraftKey::New(mode))
                };
                if occupied || self.state.sending {
                    h.error = "新会话已有草稿或正在发送，请先处理后再试".into();
                    return Task::none();
                }
                h.voice = None;
                h.open = false;
                self.state.editor_overview = false;
                let task = self.start_new_main_session(mode);
                self.state.set_draft(text);
                return task;
            }
        }
        Task::none()
    }
}
