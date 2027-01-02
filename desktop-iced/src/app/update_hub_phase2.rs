//! Phase 2 Hub interaction handlers:
//! - Multi-select batch actions (individual/merged forward, favorite, delete, hand to AI summary)
//! - Forward target picker & merged bundle reader
//! - Message pins, emoji reactions, zoom reader, AI translation, search & media wall
//! - Personal favorites, local timed reminders, friend removal, blocklist, and room prefs

use super::*;
use crate::kernel::hub::{fetch_favorites, fetch_forward_bundle};
use HubAction as A;
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl QuickAgentApp {
    pub(super) fn check_due_hub_reminders(&mut self) {
        let now = now_ms();
        let mut newly_due = Vec::new();
        for r in &mut self.hub.reminders {
            if !r.fired && r.remind_at <= now {
                r.fired = true;
                newly_due.push(r.clone());
            }
        }
        for r in newly_due {
            if self.persist_ui_prefs {
                self.hub.persist_reminder(&r);
            }
            if !self.hub.due_reminders.iter().any(|x| x.id == r.id) {
                self.hub.due_reminders.push(r);
            }
        }
    }

    pub(super) fn update_hub_phase2(&mut self, action: A) -> Task<Message> {
        let persist = self.persist_ui_prefs;
        match action {
            A::EnterMultiSelect(seq) => {
                self.hub.msg_menu = None;
                self.hub.selecting = true;
                self.hub.selected_seqs.clear();
                self.hub.selected_seqs.insert(seq);
                Task::none()
            }
            A::ToggleSelectMsg(seq) => {
                if !self.hub.selected_seqs.remove(&seq) {
                    self.hub.selected_seqs.insert(seq);
                }
                Task::none()
            }
            A::ExitMultiSelect => {
                self.hub.selecting = false;
                self.hub.selected_seqs.clear();
                Task::none()
            }
            A::MultiSelectDelete => {
                let seqs: Vec<i64> = self.hub.selected_seqs.iter().copied().collect();
                let mut drive_deletes: Vec<(String, String, i64)> = Vec::new();
                for seq in &seqs {
                    self.hub.deleted_seqs.insert(*seq);
                    if let Some(mail) = self.hub.mails.iter().find(|m| m.seq == *seq)
                        && self
                            .hub
                            .rooms
                            .iter()
                            .find(|r| r.id == mail.room_id)
                            .is_some_and(|r| r.is_personal_drive())
                    {
                        let att_id = if matches!(
                            mail.kind.as_str(),
                            "image" | "file" | "video" | "audio" | "voice"
                        ) {
                            serde_json::from_str::<serde_json::Value>(&mail.text)
                                .ok()
                                .and_then(|v| v["id"].as_str().map(str::to_owned))
                                .unwrap_or_default()
                        } else {
                            String::new()
                        };
                        drive_deletes.push((mail.room_id.clone(), att_id, *seq));
                    }
                }
                self.hub.selecting = false;
                self.hub.selected_seqs.clear();
                if persist {
                    self.hub.persist_local_cache();
                }
                if !drive_deletes.is_empty()
                    && let Some(dev) = self.hub.device.clone()
                {
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let mut removed_files = 0usize;
                                for (room_id, att_id, seq) in drive_deletes {
                                    if let Ok(n) = crate::kernel::hub_drive::delete_by_attachment(
                                        &dev.server,
                                        &dev.token,
                                        &room_id,
                                        &att_id,
                                        Some(seq),
                                    ) {
                                        removed_files += n;
                                    }
                                }
                                Ok(if removed_files > 0 {
                                    format!("已删除选中消息并同步移出 {removed_files} 个云盘文件")
                                } else {
                                    "已删除选中的消息".to_owned()
                                })
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("批量同步删除失败：{e}")))
                        },
                        |res| Message::Hub(A::DriveOpDone(res)),
                    );
                }
                self.notify_toast("已从本机删除选中的消息", false)
            }
            A::MultiSelectFavorite => {
                let Some(first) = self.hub.selected_seqs.iter().copied().min() else {
                    return Task::none();
                };
                self.hub.selecting = false;
                self.hub.selected_seqs.clear();
                self.update_hub_phase2(A::AddFavorite(first))
            }
            A::MultiSelectHandToAi => {
                let mut seqs: Vec<i64> = self.hub.selected_seqs.iter().copied().collect();
                seqs.sort_unstable();
                if seqs.is_empty() {
                    return Task::none();
                }
                let room_id = self.hub.selected.clone();
                let room_name = self
                    .hub
                    .rooms
                    .iter()
                    .find(|r| r.id == room_id)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| "Hub 会话".into());
                let mut transcript = String::new();
                for seq in &seqs {
                    if let Some(m) = self.hub.mails.iter().find(|m| m.seq == *seq) {
                        transcript.push_str(&format!("[{}] {}\n", m.sender, m.text));
                    }
                }
                self.hub.selecting = false;
                self.hub.selected_seqs.clear();
                let prompt = format!(
                    "请总结以下来自 Hub 会话「{room_name}」（共 {} 条）的讨论记录，提炼核心结论、待办事项与后续行动建议：\n\n{transcript}",
                    seqs.len()
                );
                self.hub.open = false;
                self.state.active_dock = ActiveDock::Home;
                self.state.editor_overview = false;
                let mode = self.state.sidebar_mode;
                let task = self.start_new_main_session(mode);
                self.state.set_draft(prompt);
                Task::batch([task, self.notify_toast("已将选中讨论整理为 AI 总结草稿", false)])
            }
            A::OpenForwardPicker { seqs, mode } => {
                self.hub.msg_menu = None;
                let mut clean_seqs = seqs;
                clean_seqs.sort_unstable();
                clean_seqs.dedup();
                if clean_seqs.is_empty() {
                    return self.notify_toast("请先选择要转发的消息", true);
                }
                self.hub.forward_draft = Some(HubForwardDraft {
                    source_room_id: self.hub.selected.clone(),
                    seqs: clean_seqs,
                    mode,
                    selected_targets: Vec::new(),
                    query: String::new(),
                    note: String::new(),
                });
                Task::none()
            }
            A::CloseForwardPicker => {
                self.hub.forward_draft = None;
                Task::none()
            }
            A::ForwardSetMode(mode) => {
                if let Some(d) = &mut self.hub.forward_draft {
                    d.mode = mode;
                }
                Task::none()
            }
            A::ForwardToggleTarget(room_id) => {
                if let Some(d) = &mut self.hub.forward_draft {
                    if let Some(pos) = d.selected_targets.iter().position(|id| id == &room_id) {
                        d.selected_targets.remove(pos);
                    } else if d.selected_targets.len() < 16 {
                        d.selected_targets.push(room_id);
                    }
                }
                Task::none()
            }
            A::ForwardSearch(q) => {
                if let Some(d) = &mut self.hub.forward_draft {
                    d.query = q;
                }
                Task::none()
            }
            A::ForwardNote(note) => {
                if let Some(d) = &mut self.hub.forward_draft {
                    d.note = note;
                }
                Task::none()
            }
            A::SubmitForward => {
                let Some(draft) = self.hub.forward_draft.take() else {
                    return Task::none();
                };
                self.hub.selecting = false;
                self.hub.selected_seqs.clear();
                let mode = match draft.mode {
                    HubForwardMode::Individual => "individual",
                    HubForwardMode::Merged => "merged",
                };
                self.hub.call(
                    "messages/forward",
                    json!({
                        "mode": mode,
                        "source_room_id": draft.source_room_id,
                        "seqs": draft.seqs,
                        "target_room_ids": draft.selected_targets,
                        "note": if draft.note.trim().is_empty() { None } else { Some(draft.note.trim()) },
                    }),
                )
            }
            A::OpenForwardBundle(bundle_id) => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                Task::perform(
                    fetch_forward_bundle(dev.server, dev.token, bundle_id),
                    |res| Message::Hub(A::ForwardBundleLoaded(res)),
                )
            }
            A::ForwardBundleLoaded(res) => match res {
                Ok(bundle) => {
                    self.hub.forward_reader = Some(bundle);
                    Task::none()
                }
                Err(e) => self.notify_toast(e, true),
            },
            A::CloseForwardReader => {
                self.hub.forward_reader = None;
                Task::none()
            }
            A::TogglePinMsg(seq) => {
                self.hub.msg_menu = None;
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() {
                    return Task::none();
                }
                let currently_pinned = self
                    .hub
                    .pins
                    .get(&room_id)
                    .is_some_and(|list| list.iter().any(|p| p.seq == seq));
                self.hub.call(
                    "messages/pin",
                    json!({
                        "room_id": room_id,
                        "seq": seq,
                        "pinned": !currently_pinned,
                    }),
                )
            }
            A::ToggleReaction { seq, emoji } => {
                self.hub.msg_menu = None;
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() {
                    return Task::none();
                }
                self.hub.call(
                    "messages/react",
                    json!({
                        "room_id": room_id,
                        "seq": seq,
                        "emoji": emoji,
                    }),
                )
            }
            A::OpenZoomReader(seq) => {
                self.hub.msg_menu = None;
                self.hub.zoom_seq = Some(seq);
                if self.hub.zoom_font_size < 14.0 {
                    self.hub.zoom_font_size = 18.0;
                }
                Task::none()
            }
            A::CloseZoomReader => {
                self.hub.zoom_seq = None;
                Task::none()
            }
            A::ZoomFontDelta(delta) => {
                self.hub.zoom_font_size = (self.hub.zoom_font_size + delta).clamp(14.0, 32.0);
                Task::none()
            }
            A::TranslateMsg(seq) => {
                self.hub.msg_menu = None;
                if self.hub.translations.contains_key(&seq) {
                    self.hub.hidden_translations.remove(&seq);
                    return Task::none();
                }
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                if mail.text.trim().is_empty() {
                    return Task::none();
                }
                // Hand off cleanly to main AI session when no inline translation is cached yet,
                // or run via embedded kernel if available.
                let has_cjk = mail.text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
                let target_lang = if has_cjk { "英文" } else { "简体中文" };
                let prompt = format!(
                    "请将以下 Hub 聊天消息精准翻译为{target_lang}（只输出译文，保留代码与专有名词）：\n\n{}",
                    mail.text
                );
                self.hub.open = false;
                self.state.active_dock = ActiveDock::Home;
                self.state.editor_overview = false;
                let mode = self.state.sidebar_mode;
                let task = self.start_new_main_session(mode);
                self.state.set_draft(prompt);
                Task::batch([task, self.notify_toast(format!("已交给 AI 翻译为{target_lang}"), false)])
            }
            A::TranslateResolved { seq, result } => match result {
                Ok(text) => {
                    self.hub.hidden_translations.remove(&seq);
                    self.hub.translations.insert(seq, text.clone());
                    if persist {
                        self.hub.persist_translation(seq, &text);
                    }
                    Task::none()
                }
                Err(e) => self.notify_toast(e, true),
            },
            A::HideTranslation(seq) => {
                self.hub.hidden_translations.insert(seq);
                Task::none()
            }
            A::OpenSearch => {
                self.hub.close_all_modals();
                self.hub.search_open = true;
                Task::none()
            }
            A::CloseSearch => {
                self.hub.search_open = false;
                Task::none()
            }
            A::SearchQuery(q) => {
                self.hub.search_query = q;
                Task::none()
            }
            A::SearchTab(tab) => {
                self.hub.search_tab = tab;
                Task::none()
            }
            A::OpenFavorites => {
                self.hub.close_all_modals();
                self.hub.favorites_open = true;
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                Task::perform(fetch_favorites(dev.server, dev.token), |res| {
                    Message::Hub(A::FavoritesLoaded(res))
                })
            }
            A::CloseFavorites => {
                self.hub.favorites_open = false;
                Task::none()
            }
            A::FavoritesLoaded(res) => match res {
                Ok(items) => {
                    self.hub.favorites = items;
                    Task::none()
                }
                Err(e) => self.notify_toast(e, true),
            },
            A::AddFavorite(seq) => {
                self.hub.msg_menu = None;
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() {
                    return Task::none();
                }
                self.hub.call(
                    "favorites/add",
                    json!({ "room_id": room_id, "seq": seq }),
                )
            }
            A::RemoveFavorite(id) => {
                self.hub.favorites.retain(|f| f.id != id);
                self.hub.call("favorites/remove", json!({ "id": id }))
            }
            A::FavoritesTab(tab) => {
                self.hub.favorites_tab = tab;
                Task::none()
            }
            A::OpenReminderPicker(seq) => {
                self.hub.msg_menu = None;
                self.hub.reminder_seq = Some(seq);
                Task::none()
            }
            A::CloseReminderPicker => {
                self.hub.reminder_seq = None;
                Task::none()
            }
            A::CreateReminder {
                seq,
                minutes,
                label,
            } => {
                let remind_at = now_ms() + minutes.max(1) * 60_000;
                let rem = quickagent_bridge::hub_local_db::HubReminder {
                    id: uuid::Uuid::new_v4().to_string(),
                    room_id: self.hub.selected.clone(),
                    seq,
                    label,
                    remind_at,
                    fired: false,
                };
                if persist {
                    self.hub.persist_reminder(&rem);
                }
                self.hub.reminders.push(rem);
                self.hub.reminder_seq = None;
                self.notify_toast(format!("已设置 {minutes} 分钟后提醒"), false)
            }
            A::DismissReminder(id) => {
                self.hub.reminders.retain(|r| r.id != id);
                self.hub.due_reminders.retain(|r| r.id != id);
                if persist {
                    self.hub.delete_reminder(&id);
                }
                Task::none()
            }
            A::RemoveFriend { peer_id, name } => {
                self.hub.room_menu_open = false;
                self.hub.room_menu_confirm = None;
                self.hub.notice = format!("正在删除好友 {name}…");
                self.hub.call("friends/remove", json!({ "peer_id": peer_id }))
            }
            A::BlockUser { target_id, name } => {
                self.hub.room_menu_open = false;
                self.hub.room_menu_confirm = None;
                self.hub.notice = format!("正在拉黑 {name}…");
                self.hub
                    .call("contacts/block", json!({ "target_id": target_id }))
            }
            A::UnblockUser(target_id) => {
                self.hub
                    .call("contacts/unblock", json!({ "target_id": target_id }))
            }
            A::ToggleRoomPin(room_id) => {
                self.hub.room_menu_open = false;
                self.hub.room_menu_confirm = None;
                let next = !self
                    .hub
                    .room_prefs
                    .get(&room_id)
                    .is_some_and(|p| p.pinned);
                self.hub
                    .room_prefs
                    .entry(room_id.clone())
                    .or_default()
                    .pinned = next;
                self.hub.call(
                    "rooms/prefs",
                    json!({ "room_id": room_id, "pinned": next }),
                )
            }
            A::ToggleRoomMute(room_id) => {
                self.hub.room_menu_open = false;
                self.hub.room_menu_confirm = None;
                let next = !self
                    .hub
                    .room_prefs
                    .get(&room_id)
                    .is_some_and(|p| p.muted);
                self.hub
                    .room_prefs
                    .entry(room_id.clone())
                    .or_default()
                    .muted = next;
                self.hub.call(
                    "rooms/prefs",
                    json!({ "room_id": room_id, "muted": next }),
                )
            }
            _ => Task::none(),
        }
    }
}

#[cfg(test)]
mod sync_selection_tests {
    use super::*;

    fn room_json(id: &str) -> serde_json::Value {
        json!({
            "id": id,
            "name": format!("room-{id}"),
            "kind": "meeting",
            "online": true,
            "members": 3,
            "host": true,
            "project": null,
            "agents": [],
            "peer_id": null,
            "is_private_drive": false,
            "my_role": "owner",
            "owner_id": "me",
            "invite_code": null,
            "voice": [],
            "shares": []
        })
    }

    fn page_for(ids: &[&str]) -> HubPage {
        let rooms: Vec<_> = ids.iter().map(|id| room_json(id)).collect();
        serde_json::from_value(json!({
            "rooms": rooms,
            "invitations": [],
            "active": null,
            "messages": [],
            "cursor": 0,
            "more": false
        }))
        .expect("valid HubPage")
    }

    #[test]
    fn apply_page_reselects_when_selected_room_removed_by_sync() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        let h = &mut app.hub;
        assert!(!h.apply_page(page_for(&["m1", "m2"]), false));
        assert_eq!(h.selected, "m1");

        h.apply_page(page_for(&["m2"]), false);
        assert_eq!(h.selected, "m2");
    }

    #[test]
    fn apply_page_keeps_still_present_selected_room() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        let h = &mut app.hub;
        h.apply_page(page_for(&["m1", "m2"]), false);
        h.select("m2".into());

        h.apply_page(page_for(&["m1", "m2"]), false);
        assert_eq!(h.selected, "m2");
    }

    #[test]
    fn apply_page_clears_selection_when_last_room_removed_by_sync() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        let h = &mut app.hub;
        h.apply_page(page_for(&["m1"]), false);
        assert_eq!(h.selected, "m1");

        h.apply_page(page_for(&[]), false);
        assert!(h.selected.is_empty(), "empty room list must clear ghost selection");
        assert!(h.voice.is_none());
    }
}
