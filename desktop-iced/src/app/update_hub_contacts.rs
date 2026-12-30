use super::*;
use HubAction as A;

impl Hub {
    /// Patch cached search directory entries using live `/sync` state so relation buttons
    /// ("+ 加好友" / "已申请" / "同意" / "发消息") and online dots stay instantly accurate.
    pub(super) fn reconcile_directory_from_sync(&mut self) {
        let Some(dir) = self.directory_results.as_mut() else {
            return;
        };
        dir.online_count = self.online_users.len();
        for user in &mut dir.users {
            if let Some(live) = self.online_users.iter().find(|u| u.id == user.id) {
                user.online = live.online;
                user.last_seen = live.last_seen;
                user.relation = live.relation.clone();
                user.room_id = live.room_id.clone();
                user.request_id = live.request_id.clone();
                continue;
            }
            user.online = false;
            if let Some(dm) = self
                .rooms
                .iter()
                .find(|r| r.kind == "direct" && r.name.eq_ignore_ascii_case(&user.name))
            {
                user.relation = "friend".into();
                user.room_id = Some(dm.id.clone());
                user.request_id = None;
            } else if let Some(inc) = self.friend_requests.iter().find(|r| r.peer_id == user.id) {
                user.relation = "incoming".into();
                user.room_id = None;
                user.request_id = Some(inc.id.clone());
            } else if let Some(out) = self.outgoing_requests.iter().find(|r| r.peer_id == user.id) {
                user.relation = "outgoing".into();
                user.room_id = None;
                user.request_id = Some(out.id.clone());
            } else {
                user.relation = "none".into();
                user.room_id = None;
                user.request_id = None;
            }
        }
    }

    /// Surface clickable in-app toast notifications for newly arrived incoming friend requests.
    pub(super) fn notify_new_friend_requests(&mut self) {
        let pending: Vec<HubFriendRequest> = self.friend_requests.clone();
        for req in pending {
            if !self.notified_friend_reqs.insert(req.id.clone()) {
                continue;
            }
            // Don't flood on the very first sync if Hub is already open right on the Contacts tab.
            if !self.initial_sync_done && self.open && self.panel_open && self.panel_tab == HubPanelTab::Contacts {
                continue;
            }
            let body = if req.note.trim().is_empty() {
                "点击查看并同意好友申请".into()
            } else {
                req.note.clone()
            };
            self.push_notification(HubNotification {
                id: format!("friend-req:{}", req.id),
                title: format!("{} 申请加你为好友", req.peer_name),
                body,
                room_id: "__contacts__".into(),
                open_inbox: false,
                control_request: None,
            });
        }
    }
}

impl QuickAgentApp {
    pub(super) fn update_hub_contacts(&mut self, action: A) -> Task<Message> {
        let h = &mut self.hub;
        match action {
            A::RoomFilter(q) => {
                h.room_filter = q;
                Task::none()
            }
            A::OpenContactsTab => {
                h.panel_open = true;
                h.panel_tab = HubPanelTab::Contacts;
                // If user typed something in the left room filter and clicked "搜全服好友", carry it over!
                if h.directory_query.trim().is_empty() && !h.room_filter.trim().is_empty() {
                    h.directory_query = h.room_filter.trim().to_owned();
                }
                if h.device.is_some() && !h.busy {
                    let q = h.directory_query.trim().to_owned();
                    return h.call("contacts/directory", json!({ "query": q }));
                }
                Task::none()
            }
            A::ContactSearchInput(q) => {
                h.directory_query = q;
                if h.directory_query.trim().is_empty() {
                    h.directory_results = None;
                }
                Task::none()
            }
            A::ContactNoteInput(note) => {
                h.directory_note = note;
                Task::none()
            }
            A::ContactSearch => {
                let q = h.directory_query.trim().to_owned();
                h.call("contacts/directory", json!({ "query": q }))
            }
            A::ContactClearSearch => {
                h.directory_query.clear();
                h.directory_results = None;
                h.call("contacts/directory", json!({ "query": "" }))
            }
            A::FriendRequestSend { target_id, name } => {
                let note = h.directory_note.trim().to_owned();
                let mut payload = json!({ "note": note });
                if !target_id.trim().is_empty() {
                    payload["target_id"] = json!(target_id.trim());
                } else {
                    payload["name"] = json!(name.trim());
                }
                h.call("friends/request", payload)
            }
            A::FriendRequestAccept(request_id) => {
                h.call("friends/accept", json!({ "request_id": request_id }))
            }
            A::FriendRequestDecline(request_id) => {
                h.call("friends/decline", json!({ "request_id": request_id }))
            }
            A::OpenDirectRoom(room_id) => {
                if h.rooms.iter().any(|r| r.id == room_id) {
                    h.select_room_by_id(room_id);
                    h.error.clear();
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }
}
