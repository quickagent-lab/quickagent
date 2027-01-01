//! Modular update handlers for Hub group chat creation, member management,
//! owner/admin role controls, ownership transfer, leaving, and dissolving.

use super::*;
use crate::kernel::hub::{fetch_group_members, post_group_op};
use HubAction as A;

impl QuickAgentApp {
    pub(super) fn fetch_group_members_task(&mut self, room_id: String) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };
        if room_id.is_empty() {
            return Task::none();
        }
        self.hub.group_loading = true;
        let rid = room_id.clone();
        Task::perform(
            fetch_group_members(dev.server, dev.token, room_id),
            move |result| {
                Message::Hub(A::GroupMembersLoaded {
                    room_id: rid,
                    result,
                })
            },
        )
    }

    pub(super) fn update_hub_groups(&mut self, action: HubAction) -> Task<Message> {
        let h = &mut self.hub;
        match action {
            A::GroupCreateNameInput(v) => {
                h.group_create_name = v;
                Task::none()
            }
            A::GroupCreateSubmit => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                let name = h.group_create_name.trim().to_owned();
                h.error.clear();
                h.notice.clear();
                h.group_loading = true;
                let body = if name.is_empty() {
                    json!({})
                } else {
                    json!({ "name": name })
                };
                Task::perform(
                    post_group_op(dev.server, dev.token, "groups/create", body),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: String::new(),
                            notice: "已创建群聊".into(),
                            close_room: false,
                            select_room: true,
                            result,
                        })
                    },
                )
            }
            A::GroupLoadMembers(room_id) => self.fetch_group_members_task(room_id),
            A::GroupMembersLoaded { room_id, result } => {
                h.group_loading = false;
                match result {
                    Ok(details) => {
                        if h.selected == room_id || h.group_details.as_ref().is_some_and(|d| d.room_id == room_id) {
                            h.group_details = Some(details);
                        }
                    }
                    Err(e) => {
                        if h.selected == room_id {
                            h.error = e;
                        }
                    }
                }
                Task::none()
            }
            A::GroupInviteMemberInput(v) => {
                h.group_invite_name = v;
                Task::none()
            }
            A::GroupInviteMemberSubmit(room_id) => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                let name = h.group_invite_name.trim().to_owned();
                if name.is_empty() {
                    h.error = "请输入同事账号名".into();
                    return Task::none();
                }
                h.error.clear();
                h.group_loading = true;
                let rid = room_id.clone();
                Task::perform(
                    post_group_op(
                        dev.server,
                        dev.token,
                        "groups/invite-member",
                        json!({ "room_id": room_id, "name": name }),
                    ),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: rid,
                            notice: format!("已将 {name} 加入群聊"),
                            close_room: false,
                            select_room: false,
                            result,
                        })
                    },
                )
            }
            A::GroupRefreshCode(room_id) => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                h.error.clear();
                h.group_loading = true;
                let rid = room_id.clone();
                Task::perform(
                    post_group_op(
                        dev.server,
                        dev.token,
                        "groups/refresh-code",
                        json!({ "room_id": room_id }),
                    ),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: rid,
                            notice: "已刷新 7 天有效群号".into(),
                            close_room: false,
                            select_room: false,
                            result,
                        })
                    },
                )
            }
            A::GroupCopyCode(code) => {
                h.notice = format!("已复制群号：{code}");
                iced::clipboard::write(code)
            }
            A::GroupSetAdmin {
                room_id,
                target_id,
                is_admin,
            } => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                h.error.clear();
                h.group_confirm = None;
                h.group_loading = true;
                let rid = room_id.clone();
                let notice = if is_admin {
                    "已设为群管理员"
                } else {
                    "已取消管理员权限"
                }
                .to_owned();
                Task::perform(
                    post_group_op(
                        dev.server,
                        dev.token,
                        "groups/set-admin",
                        json!({
                            "room_id": room_id,
                            "target_id": target_id,
                            "is_admin": is_admin,
                        }),
                    ),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: rid,
                            notice,
                            close_room: false,
                            select_room: false,
                            result,
                        })
                    },
                )
            }
            A::GroupTransferOwner { room_id, target_id } => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                h.error.clear();
                h.group_confirm = None;
                h.group_loading = true;
                let rid = room_id.clone();
                Task::perform(
                    post_group_op(
                        dev.server,
                        dev.token,
                        "groups/transfer-owner",
                        json!({ "room_id": room_id, "target_id": target_id }),
                    ),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: rid,
                            notice: "已转让群主，你当前为管理员".into(),
                            close_room: false,
                            select_room: false,
                            result,
                        })
                    },
                )
            }
            A::GroupKick { room_id, target_id } => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                h.error.clear();
                h.group_confirm = None;
                h.group_loading = true;
                let rid = room_id.clone();
                Task::perform(
                    post_group_op(
                        dev.server,
                        dev.token,
                        "groups/kick",
                        json!({ "room_id": room_id, "target_id": target_id }),
                    ),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: rid,
                            notice: "已将该成员移出群聊".into(),
                            close_room: false,
                            select_room: false,
                            result,
                        })
                    },
                )
            }
            A::GroupLeave(room_id) => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                h.group_confirm = None;
                h.error.clear();
                h.group_loading = true;
                let rid = room_id.clone();
                Task::perform(
                    post_group_op(
                        dev.server,
                        dev.token,
                        "groups/leave",
                        json!({ "room_id": room_id }),
                    ),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: rid,
                            notice: "已退出群聊".into(),
                            close_room: true,
                            select_room: false,
                            result,
                        })
                    },
                )
            }
            A::GroupDissolve(room_id) => {
                let Some(dev) = h.device.clone() else {
                    return Task::none();
                };
                h.room_menu_open = false;
                h.room_menu_confirm = None;
                h.group_confirm = None;
                h.error.clear();
                h.group_loading = true;
                let rid = room_id.clone();
                Task::perform(
                    post_group_op(
                        dev.server,
                        dev.token,
                        "groups/dissolve",
                        json!({ "room_id": room_id }),
                    ),
                    move |result| {
                        Message::Hub(A::GroupOpDone {
                            room_id: rid,
                            notice: "已解散群聊".into(),
                            close_room: true,
                            select_room: false,
                            result,
                        })
                    },
                )
            }
            A::GroupConfirmAction(confirm) => {
                h.group_confirm = confirm;
                Task::none()
            }
            A::GroupOpDone {
                room_id,
                notice,
                close_room,
                select_room,
                result,
            } => {
                h.group_loading = false;
                match result {
                    Ok(returned_room_id) => {
                        h.notice = notice;
                        h.group_confirm = None;
                        if select_room {
                            h.group_create_name.clear();
                            if let Some(new_id) = returned_room_id.filter(|s| !s.is_empty()) {
                                h.selected = new_id.clone();
                                h.panel_tab = HubPanelTab::Room;
                                let fetch = self.fetch_group_members_task(new_id);
                                return Task::batch([self.hub.sync(), fetch]);
                            }
                        }
                        if close_room {
                            h.rooms.retain(|r| r.id != room_id);
                            if h.selected == room_id {
                                h.selected.clear();
                            }
                            if h.group_details.as_ref().is_some_and(|d| d.room_id == room_id) {
                                h.group_details = None;
                            }
                            return self.hub.sync();
                        }
                        h.group_invite_name.clear();
                        let refresh_id = if !room_id.is_empty() {
                            room_id
                        } else {
                            h.selected.clone()
                        };
                        let fetch = if !refresh_id.is_empty() {
                            self.fetch_group_members_task(refresh_id)
                        } else {
                            Task::none()
                        };
                        Task::batch([self.hub.sync(), fetch])
                    }
                    Err(e) => {
                        h.error = e;
                        Task::none()
                    }
                }
            }
            _ => Task::none(),
        }
    }
}
