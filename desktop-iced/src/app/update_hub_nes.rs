//! NES Retro Console <-> QuickAgent Hub integration:
//! - Collapsible floating App-style Hub overlay right inside the NES console
//! - 1-click "Start Netplay Host (if needed) + Capture Live Frame Cover + Send Invite Card"
//! - 1-click "Join Netplay (2P or Spectate)" straight from any invite card in Hub or NES overlay
//! - 1-click "Capture Game Screenshot -> Send to Hub Chat"

use super::*;
use crate::kernel::hub::upload_attachment;
use crate::views::hub_nes_overlay::{HubGameInvite, format_game_invite_text};
use HubAction as A;
use serde_json::json;
use std::path::PathBuf;

/// Pick the best reachable `host:port` for colleagues on the same Hub network.
pub(crate) fn choose_best_netplay_addr(
    netplay: &crate::kernel::NetplayStatus,
    hub_server: &str,
) -> Option<String> {
    if netplay.mode == "guest" {
        return netplay
            .target_addr
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    if netplay.mode != "host" {
        return None;
    }
    let server_host = hub_server
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    let prefix16: Option<String> = {
        let mut parts = server_host.split('.');
        match (parts.next(), parts.next()) {
            (Some(a), Some(b))
                if !a.is_empty()
                    && !b.is_empty()
                    && a.bytes().all(|x| x.is_ascii_digit())
                    && b.bytes().all(|x| x.is_ascii_digit()) =>
            {
                Some(format!("{a}.{b}."))
            }
            _ => None,
        }
    };

    if let Some(ref p16) = prefix16
        && let Some(a) = netplay
            .addresses
            .iter()
            .find(|a| a.ip.starts_with(p16) && !a.host_port.trim().is_empty())
    {
        return Some(a.host_port.clone());
    }
    if let Some(a) = netplay
        .addresses
        .iter()
        .find(|a| a.kind == "lan" && !a.ip.starts_with("127.") && !a.host_port.trim().is_empty())
    {
        return Some(a.host_port.clone());
    }
    if let Some(a) = netplay
        .addresses
        .iter()
        .find(|a| !a.ip.starts_with("127.") && !a.host_port.trim().is_empty())
    {
        return Some(a.host_port.clone());
    }
    if let Some(a) = netplay
        .addresses
        .iter()
        .find(|a| !a.host_port.trim().is_empty())
    {
        return Some(a.host_port.clone());
    }
    (netplay.port > 0).then(|| format!("127.0.0.1:{}", netplay.port))
}

fn save_rgba_frame_png(w: u32, h: u32, rgba: Vec<u8>, max_width: u32) -> Result<PathBuf, String> {
    let img = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| "游戏画面帧尺寸无效".to_string())?;
    let out_img = if max_width > 0 && w > max_width {
        let nh = ((h as f32) * (max_width as f32 / w as f32)).round().max(1.0) as u32;
        image::imageops::resize(&img, max_width, nh, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let dir = super::update_hub_media::hub_media_cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建缓存目录失败：{e}"))?;
    let fname = format!("nes_shot_{}.png", uuid::Uuid::new_v4().simple());
    let path = dir.join(fname);
    out_img
        .save(&path)
        .map_err(|e| format!("保存游戏画面失败：{e}"))?;
    Ok(path)
}

fn capture_nes_frame_png(client: &KernelClient, max_width: u32) -> Result<PathBuf, String> {
    if let Some(Some((_seq, w, h, rgba))) = client.nes_latest_frame_direct(0) {
        return save_rgba_frame_png(w, h, rgba.as_ref().to_vec(), max_width);
    }
    let (_seq, w, h, rgba) = client.nes_frame_rgba().map_err(|e| e.to_string())?;
    save_rgba_frame_png(w, h, rgba, max_width)
}

impl QuickAgentApp {
    pub(super) fn update_hub_nes(&mut self, action: A) -> Task<Message> {
        let persist = self.persist_ui_prefs;
        match action {
            A::NesOverlayToggle => {
                if self.hub.device.is_none() {
                    return self.notify_toast("请先在左侧 Hub 登录账号后再使用游戏内聊天浮窗", false);
                }
                let next = !self.hub.nes_overlay_open;
                self.hub.nes_overlay_open = next;
                self.hub.nes_overlay_stickers = false;
                if next {
                    if self.hub.selected.is_empty()
                        || self.hub.unread_count(&self.hub.selected) == 0
                    {
                        if let Some(unread_room) = self
                            .hub
                            .rooms
                            .iter()
                            .find(|r| self.hub.unread_count(&r.id) > 0)
                            .map(|r| r.id.clone())
                        {
                            self.hub.select(unread_room);
                        } else if self.hub.selected.is_empty()
                            && let Some(first) = self.hub.rooms.first()
                        {
                            self.hub.select(first.id.clone());
                        }
                    }
                    self.hub.read_selected(persist);
                    return self.hub.sync();
                }
                iced::widget::operation::focus(iced::widget::Id::new("nes-stage-unfocus"))
            }
            A::NesOverlayClose => {
                self.hub.nes_overlay_open = false;
                self.hub.nes_overlay_stickers = false;
                iced::widget::operation::focus(iced::widget::Id::new("nes-stage-unfocus"))
            }
            A::NesOverlayDraft(val) => {
                self.hub.nes_overlay_draft = val;
                Task::none()
            }
            A::NesOverlayNote(val) => {
                self.hub.nes_overlay_note = val.chars().take(48).collect();
                Task::none()
            }
            A::NesOverlayToggleStickers => {
                self.hub.nes_overlay_stickers = !self.hub.nes_overlay_stickers;
                Task::none()
            }
            A::NesOverlayStickerPack(pack) => {
                self.hub.nes_overlay_sticker_pack = pack.min(1);
                Task::none()
            }
            A::NesOverlaySend => {
                let text = self.hub.nes_overlay_draft.trim().to_owned();
                let room_id = self.hub.selected.clone();
                if text.is_empty() || room_id.is_empty() || self.hub.device.is_none() {
                    return Task::none();
                }
                if text.len() > 16_384 {
                    return self.notify_toast("单条消息不能超过 16 KiB", true);
                }
                self.hub.nes_overlay_draft.clear();
                self.hub.nes_overlay_stickers = false;
                let cid = format!("nes-msg-{}", self.hub.serial_next());
                self.hub.send_custom_message(&room_id, &cid, "text", text)
            }
            A::NesOverlayCaptureScreenshot => {
                if self.hub.device.is_none() || self.hub.selected.is_empty() {
                    return self.notify_toast("请先在浮窗中选择一个好友或群聊", true);
                }
                if !self.state.nes_studio.snapshot.loaded
                    && self.state.nes_studio.snapshot.netplay.mode != "guest"
                {
                    return self.notify_toast("请先打开一款游戏再截屏发送", true);
                }
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("游戏机内核尚未就绪", true);
                };
                let room_id = self.hub.selected.clone();
                self.hub.nes_overlay_stickers = false;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || capture_nes_frame_png(&client, 640))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    move |res| match res {
                        Ok(path) => Message::Hub(A::SendLocalPath {
                            room_id,
                            path,
                            force_image: true,
                        }),
                        Err(e) => Message::Hub(A::Toast(format!("截取游戏画面失败：{e}"), true)),
                    },
                )
            }
            A::NesOverlaySendInvite => {
                if self.hub.device.is_none() {
                    return self.notify_toast("请先登录 Hub 后再发送联机邀请", true);
                }
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() {
                    return self.notify_toast("请先在上方选择一个好友或群聊", true);
                }
                if self.hub.nes_sending_invite {
                    return Task::none();
                }
                let snap = &self.state.nes_studio.snapshot;
                let is_host = snap.netplay.mode == "host";
                let is_guest = snap.netplay.mode == "guest";
                if !snap.loaded && !is_guest {
                    return self.notify_toast("请先打开一款游戏再发起联机邀请", true);
                }
                self.hub.nes_overlay_stickers = false;
                if is_host || is_guest {
                    return self.dispatch_nes_invite_card(room_id);
                }
                // Auto-start Netplay host room first, then automatically send the invite card once live!
                self.hub.nes_pending_invite_room = Some(room_id);
                self.hub.nes_sending_invite = true;
                let port: u16 = self
                    .state
                    .nes_studio
                    .netplay_host_port
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(0);
                let pin = self.state.nes_studio.netplay_host_pin.trim().to_owned();
                let mut payload = json!({ "action": "netplay_start", "port": port });
                if !pin.is_empty() {
                    payload["pin"] = json!(pin);
                }
                Task::batch([
                    self.notify_toast("正在为你自动开启联机房间并生成邀请卡片…", false),
                    self.run_nes_action(payload),
                ])
            }
            A::NesInviteCoverUploaded {
                room_id,
                invite_json,
                local_path,
                result,
            } => {
                self.hub.nes_sending_invite = false;
                let mut invite: HubGameInvite = match serde_json::from_str(&invite_json) {
                    Ok(inv) => inv,
                    Err(_) => return Task::none(),
                };
                if let Ok(meta) = result {
                    let cached = super::update_hub_media::cache_uploaded_local_file(
                        &meta.id,
                        &meta.name,
                        &local_path,
                    );
                    self.hub.media_cache.insert(meta.id.clone(), cached);
                    invite.cover_id = meta.id;
                }
                if local_path.exists() {
                    let _ = std::fs::remove_file(&local_path);
                }
                let body = format_game_invite_text(&invite);
                let cid = format!("nes-inv-{}", self.hub.serial_next());
                let send = self.hub.send_custom_message(&room_id, &cid, "text", body);
                let toast = self.notify_toast(
                    format!("已发送《{}》联机邀请卡片，好友点击即可直连", invite.title),
                    false,
                );
                Task::batch([send, toast])
            }
            A::NesJoinInvite {
                addr,
                pin,
                title,
                spectate,
            } => {
                let addr = addr.trim().to_owned();
                if addr.is_empty() {
                    return self.notify_toast("该联机邀请卡片缺少房间地址", true);
                }
                let nick = if !self.state.nes_studio.netplay_nick.trim().is_empty() {
                    self.state.nes_studio.netplay_nick.trim().to_owned()
                } else {
                    self.hub
                        .device
                        .as_ref()
                        .map(|d| d.name.clone())
                        .unwrap_or_default()
                };
                self.state.nes_studio.netplay_join_addr = addr.clone();
                self.state.nes_studio.netplay_join_pin = pin.clone();
                if !nick.is_empty() {
                    self.state.nes_studio.netplay_nick = nick.clone();
                }
                self.state.nes_studio.netplay_join_open = false;
                self.state.nes_studio.error = None;
                self.hub.open = false;
                self.hub.nes_overlay_open = false;
                self.hub.nes_overlay_stickers = false;
                self.state.active_dock = ActiveDock::Nes;

                let mut payload = json!({ "action": "netplay_join", "addr": addr });
                if !pin.trim().is_empty() {
                    payload["pin"] = json!(pin.trim());
                }
                if !nick.is_empty() {
                    payload["name"] = json!(nick);
                }
                if spectate {
                    payload["seat"] = json!(0);
                }
                let role = if spectate { "围观" } else { "加入联机" };
                let game_label = if title.trim().is_empty() {
                    addr.clone()
                } else {
                    format!("《{}》", title.trim())
                };
                Task::batch([
                    iced::widget::operation::focus(iced::widget::Id::new("nes-stage-unfocus")),
                    self.notify_toast(format!("正在{role} {game_label}…"), false),
                    self.run_nes_action(payload),
                ])
            }
            _ => Task::none(),
        }
    }

    /// Called after `NesMessage::StateLoaded` completes if an auto-host invite was queued.
    pub(super) fn finish_pending_nes_invite(&mut self) -> Task<Message> {
        let Some(room_id) = self.hub.nes_pending_invite_room.take() else {
            return Task::none();
        };
        if self.state.nes_studio.snapshot.netplay.mode != "host" {
            self.hub.nes_sending_invite = false;
            return self.notify_toast("自动开启联机房未成功，请先检查游戏机联机设置", true);
        }
        self.dispatch_nes_invite_card(room_id)
    }

    fn dispatch_nes_invite_card(&mut self, room_id: String) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            self.hub.nes_sending_invite = false;
            return Task::none();
        };
        let snap = &self.state.nes_studio.snapshot;
        let Some(addr) = choose_best_netplay_addr(&snap.netplay, &dev.server) else {
            self.hub.nes_sending_invite = false;
            return self.notify_toast("未能获取局域网联机地址，请重试", true);
        };
        let pin = snap
            .netplay
            .pin
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if snap.netplay.mode == "guest" {
                    self.state.nes_studio.netplay_join_pin.trim().to_owned()
                } else {
                    String::new()
                }
            });
        let title = if snap.rom_name.trim().is_empty() {
            "联机游戏房".to_string()
        } else {
            snap.rom_name.trim().to_owned()
        };
        let seated_peers = snap
            .netplay
            .peers
            .iter()
            .filter(|peer| (1..=4).contains(&peer.seat))
            .count() as u8;
        let host_seated = u8::from((1..=4).contains(&snap.netplay.host_seat));
        let players = (host_seated + seated_peers).max(1);
        let note = {
            let trimmed = self.hub.nes_overlay_note.trim();
            if trimmed.is_empty() {
                "速来开黑！点卡片一键上车".to_string()
            } else {
                trimmed.to_owned()
            }
        };
        self.hub.nes_overlay_note.clear();

        let invite = HubGameInvite {
            v: 1,
            system: snap.system.clone(),
            title,
            addr,
            pin,
            host: dev.name.clone(),
            max_players: snap.netplay.max_players.clamp(2, 4),
            players,
            cover_id: String::new(),
            note,
            relay_room_id: String::new(),
        };
        let invite_json = serde_json::to_string(&invite).unwrap_or_default();

        if let Some(client) = self.state.client.clone() {
            self.hub.nes_sending_invite = true;
            let srv = dev.server;
            let tok = dev.token;
            let rid = room_id.clone();
            return Task::perform(
                async move {
                    let cap = tokio::task::spawn_blocking(move || {
                        capture_nes_frame_png(&client, 480)
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
                    match cap {
                        Ok(path) => {
                            let res = upload_attachment(srv, tok, rid, path.clone()).await;
                            (path, res)
                        }
                        Err(e) => (PathBuf::new(), Err(e)),
                    }
                },
                move |(local_path, result)| {
                    Message::Hub(A::NesInviteCoverUploaded {
                        room_id,
                        invite_json,
                        local_path,
                        result,
                    })
                },
            );
        }

        // Fallback: no client frame capture available, send text-only card immediately.
        self.hub.nes_sending_invite = false;
        let body = format_game_invite_text(&invite);
        let cid = format!("nes-inv-{}", self.hub.serial_next());
        let send = self.hub.send_custom_message(&room_id, &cid, "text", body);
        let toast = self.notify_toast(
            format!("已发送《{}》联机邀请卡片", invite.title),
            false,
        );
        Task::batch([send, toast])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{NetplayAddress, NetplayStatus};
    use crate::state::{ActiveDock, HubDevice, HubMail, Message};
    use crate::views::hub_nes_overlay::{
        HubGameInvite, format_game_invite_text, game_invite_snippet, parse_game_invite,
    };

    #[test]
    fn game_invite_roundtrip_and_snippet() {
        let inv = HubGameInvite {
            v: 1,
            system: "nes".into(),
            title: "双截龙 2".into(),
            addr: "10.254.0.12:49321".into(),
            pin: "8848".into(),
            host: "梁辰".into(),
            max_players: 2,
            players: 1,
            cover_id: "att_abc123".into(),
            note: "速来开黑！".into(),
            relay_room_id: String::new(),
        };
        let encoded = format_game_invite_text(&inv);
        assert!(encoded.contains("双截龙 2"));
        let mail = HubMail {
            seq: 42,
            from: "u1".into(),
            room_id: "r1".into(),
            sender: "梁辰".into(),
            created_at: 1_700_000_000_000,
            kind: "text".into(),
            text: encoded,
            agent_id: None,
            agent_owner: None,
            agent_name: None,
            reply_to_seq: None,
            recalled_at: None,
        };
        assert_eq!(parse_game_invite(&mail), Some(inv));
        assert_eq!(
            game_invite_snippet(&mail, 20).as_deref(),
            Some("[联机邀请] 双截龙 2")
        );

        // Mobile Hub relay invite card compatibility (`QA_GAME_INVITE::`)
        let mobile_mail = HubMail {
            text: r#"QA_GAME_INVITE::{"room_id":"np_3eZP9pz9k1E","system":"nes","title":"松鼠大作战 2 (简)","host":"梁辰"}"#.into(),
            ..mail
        };
        let parsed_mobile = parse_game_invite(&mobile_mail).expect("parse mobile invite");
        assert_eq!(parsed_mobile.title, "松鼠大作战 2 (简)");
        assert_eq!(parsed_mobile.relay_room_id, "np_3eZP9pz9k1E");
        assert_eq!(
            game_invite_snippet(&mobile_mail, 20).as_deref(),
            Some("[联机邀请] 松鼠大作战 2 (简)")
        );
    }

    #[test]
    fn choose_best_netplay_addr_prefers_hub_server_subnet() {
        let np = NetplayStatus {
            mode: "host".into(),
            port: 49321,
            addresses: vec![
                NetplayAddress {
                    ip: "127.0.0.1".into(),
                    interface: "lo".into(),
                    kind: "loopback".into(),
                    host_port: "127.0.0.1:49321".into(),
                    pad_url: String::new(),
                },
                NetplayAddress {
                    ip: "192.168.1.50".into(),
                    interface: "eth0".into(),
                    kind: "lan".into(),
                    host_port: "192.168.1.50:49321".into(),
                    pad_url: String::new(),
                },
                NetplayAddress {
                    ip: "10.254.0.88".into(),
                    interface: "wg0".into(),
                    kind: "vpn".into(),
                    host_port: "10.254.0.88:49321".into(),
                    pad_url: String::new(),
                },
            ],
            ..NetplayStatus::default()
        };
        assert_eq!(
            choose_best_netplay_addr(&np, "http://10.254.0.1:41201").as_deref(),
            Some("10.254.0.88:49321")
        );
        assert_eq!(
            choose_best_netplay_addr(&np, "https://hub.example.com").as_deref(),
            Some("192.168.1.50:49321")
        );
    }

    #[test]
    fn nes_overlay_requires_hub_login_and_join_invite_switches_dock() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1420.0, 880.0), 1.0);
        // Without Hub device, overlay stays closed.
        let _ = app.update(Message::Hub(A::NesOverlayToggle));
        assert!(!app.hub.nes_overlay_open);

        // With Hub device signed in, overlay toggles cleanly.
        app.hub.device = Some(HubDevice {
            server: "http://10.254.0.1:41201".into(),
            id: "u1".into(),
            name: "梁辰".into(),
            token: "tok".into(),
        });
        let _ = app.update(Message::Hub(A::NesOverlayToggle));
        assert!(app.hub.nes_overlay_open);

        // Clicking an invite card switches straight to NES dock and pre-fills addr/pin/nick.
        app.state.active_dock = ActiveDock::Hub;
        app.hub.open = true;
        let _ = app.update(Message::Hub(A::NesJoinInvite {
            addr: "10.254.0.88:49321".into(),
            pin: "2468".into(),
            title: "双截龙 2".into(),
            spectate: false,
        }));
        assert_eq!(app.state.active_dock, ActiveDock::Nes);
        assert!(!app.hub.open);
        assert!(!app.hub.nes_overlay_open);
        assert_eq!(app.state.nes_studio.netplay_join_addr, "10.254.0.88:49321");
        assert_eq!(app.state.nes_studio.netplay_join_pin, "2468");
        assert_eq!(app.state.nes_studio.netplay_nick, "梁辰");
    }
}
