//! QuickAgent Hub × NES Retro Console bridge views:
//! - WeChat / Bilibili-style interactive Game Netplay Invite Card (`[QA_GAME_INVITE_V1]`)
//!   rendered identically in both full Hub chat and the in-game floating Hub mini-app.
//! - Collapsible right-docked floating Hub mini-app overlay inside `ActiveDock::Nes`
//!   (shown only when the user has signed into Hub).

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, HubMail, Message, NesStudioState},
    theme::*,
    views::{
        bold_font,
        hub::{hairline_h, paper_shadow_style},
        hub_emoji::{render_emoji_aware_single_line, render_selectable_emoji_text, truncate_graphemes},
        hub_media::{
            HERMITCRAB_STICKERS, SPROUTY_STICKERS, parse_attachment_meta, parse_sticker_payload,
            sticker_handle,
        },
        semibold_font, ui_font,
    },
    widgets::leaf_dot,
};
use iced::{
    Alignment, Border, Color, ContentFit, Element, Length, Padding, Shadow, Vector,
    widget::{
        button, column, container, image, mouse_area, opaque, row, scrollable, space, stack, text,
        text_input,
    },
};
use serde::{Deserialize, Serialize};

pub const GAME_INVITE_MARKER: &str = "[QA_GAME_INVITE_V1]";
pub const MOBILE_GAME_INVITE_PREFIX: &str = "QA_GAME_INVITE::";

fn default_two() -> u8 {
    2
}
fn default_one() -> u8 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HubGameInvite {
    pub v: u8,
    pub system: String,
    pub title: String,
    pub addr: String,
    #[serde(default)]
    pub pin: String,
    pub host: String,
    #[serde(default = "default_two")]
    pub max_players: u8,
    #[serde(default = "default_one")]
    pub players: u8,
    #[serde(default)]
    pub cover_id: String,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relay_room_id: String,
}

pub fn format_game_invite_text(invite: &HubGameInvite) -> String {
    let json = serde_json::to_string(invite).unwrap_or_default();
    format!(
        "🎮 邀请你加入联机：《{}》 · {}\n{GAME_INVITE_MARKER}{json}",
        invite.title, invite.addr
    )
}

pub fn parse_game_invite(mail: &HubMail) -> Option<HubGameInvite> {
    if mail.kind != "text" {
        return None;
    }
    if let Some((_, raw_json)) = mail.text.split_once(GAME_INVITE_MARKER) {
        if let Ok(inv) = serde_json::from_str::<HubGameInvite>(raw_json.trim()) {
            return Some(inv);
        }
    }
    if let Some(raw_json) = mail.text.trim().strip_prefix(MOBILE_GAME_INVITE_PREFIX) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw_json.trim()) {
            let room_id = v["room_id"].as_str().unwrap_or("").trim().to_owned();
            if !room_id.is_empty() {
                let title = v["title"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("复古游戏联机")
                    .to_owned();
                let system = v["system"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("nes")
                    .to_lowercase();
                let host = v["host"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&mail.sender)
                    .to_owned();
                return Some(HubGameInvite {
                    v: 1,
                    system,
                    title,
                    addr: String::new(),
                    pin: String::new(),
                    host,
                    max_players: 2,
                    players: 1,
                    cover_id: String::new(),
                    note: "手机端 Hub 中继 2P 房 · 手机点卡片直接加入".to_owned(),
                    relay_room_id: room_id,
                });
            }
        }
    }
    None
}

pub fn game_invite_snippet(mail: &HubMail, max_graphemes: usize) -> Option<String> {
    let inv = parse_game_invite(mail)?;
    Some(format!(
        "[联机邀请] {}",
        truncate_graphemes(&inv.title, max_graphemes)
    ))
}

fn system_badge(sys: &str) -> (&'static str, Color) {
    match sys {
        "gba" => ("GBA 掌机", Color::from_rgb8(99, 102, 241)),
        "arcade" => ("街机大厅", Color::from_rgb8(217, 119, 6)),
        _ => ("FC 红白机", Color::from_rgb8(225, 29, 72)),
    }
}

fn format_mini_time(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let ts_secs = if ms > 10_000_000_000 { ms / 1000 } else { ms };
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let delta = now_secs.saturating_sub(ts_secs).max(0);
    if delta < 60 {
        "刚刚".into()
    } else if delta < 3600 {
        format!("{}m前", delta / 60)
    } else if delta < 86400 {
        format!("{}h前", delta / 3600)
    } else {
        format!("{}d前", delta / 86400)
    }
}

/// WeChat / Bilibili-style interactive game netplay invite card.
/// Works in both the full Hub timeline (`compact = false`) and the NES floating mini-app (`compact = true`).
pub fn view_game_invite_card<'a>(
    h: &'a Hub,
    mail: &'a HubMail,
    _own: bool,
    compact: bool,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let inv = parse_game_invite(mail)?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let dark = p.bg_paper.r < 0.25;

    let card_w = if compact { 252.0 } else { 286.0 };
    let cover_h = if compact { 112.0 } else { 136.0 };
    let (sys_label, sys_color) = system_badge(&inv.system);

    let cover_bg = Color::from_rgb8(14, 19, 29);
    let cover_inner: Element<'a, Message> = if !inv.cover_id.is_empty()
        && let Some(path) = h.media_cache.get(&inv.cover_id)
    {
        image(image::Handle::from_path(path))
            .width(Length::Fill)
            .height(Length::Fixed(cover_h))
            .content_fit(ContentFit::Contain)
            .into()
    } else {
        container(
            column![
                text("QUICKNES NETPLAY")
                    .size(10.0)
                    .font(semibold_font())
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.55)),
                text(truncate_graphemes(&inv.title, 14))
                    .size(15.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(Color::WHITE),
            ]
            .spacing(4)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(cover_h))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
    };

    let seats_text = if inv.players < inv.max_players {
        format!("{}/{}P · 有空位", inv.players, inv.max_players)
    } else {
        format!("{}/{}P · 可围观", inv.players, inv.max_players)
    };
    let top_badges = container(
        row![
            container(
                text(sys_label)
                    .size(10.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(Color::WHITE),
            )
            .padding([3, 7])
            .style(move |_| container::Style {
                background: Some(sys_color.into()),
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
            space::horizontal(),
            container(
                row![
                    leaf_dot(6.0, Color::from_rgb8(52, 211, 153)),
                    text(seats_text)
                        .size(10.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(Color::WHITE),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 7])
            .style(|_| container::Style {
                background: Some(Color::from_rgba(0.05, 0.08, 0.14, 0.78).into()),
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(cover_h))
    .padding(8)
    .align_y(Alignment::Start);

    let hero = container(stack![cover_inner, top_badges])
        .width(Length::Fill)
        .height(Length::Fixed(cover_h))
        .clip(true)
        .style(move |_| container::Style {
            background: Some(cover_bg.into()),
            border: Border {
                radius: iced::border::Radius {
                    top_left: 13.0,
                    top_right: 13.0,
                    bottom_right: 0.0,
                    bottom_left: 0.0,
                },
                ..Default::default()
            },
            ..Default::default()
        });

    let is_mobile_relay = !inv.relay_room_id.is_empty();
    let pin_tag = if is_mobile_relay {
        "手机 Hub 2P 房"
    } else if inv.pin.trim().is_empty() {
        "直连免密"
    } else {
        "已自动带入暗号"
    };
    let host_line = format!(
        "房主 {} · {pin_tag}",
        truncate_graphemes(&inv.host, 10)
    );
    let note_line = if inv.note.trim().is_empty() {
        "点下方按钮直接进房联机".to_string()
    } else {
        truncate_graphemes(inv.note.trim(), 28)
    };

    let join_btn: Element<'a, Message> = if is_mobile_relay {
        button(
            row![
                ui_icon(UiIcon::Copy, 12.0, brand_deep),
                text(format!("手机点卡 2P · 房号 {}", truncate_graphemes(&inv.relay_room_id, 12)))
                    .size(11.4)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 9.0.into()))
        .on_press(Message::Hub(A::GroupCopyCode(inv.relay_room_id.clone())))
        .into()
    } else {
        button(
            row![
                ui_icon(UiIcon::ArrowRight, 12.0, Color::WHITE),
                text("立即加入联机")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(Color::WHITE),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .style(flat_button(brand, brand_deep, Color::WHITE, 9.0.into()))
        .on_press(Message::Hub(A::NesJoinInvite {
            addr: inv.addr.clone(),
            pin: inv.pin.clone(),
            title: inv.title.clone(),
            spectate: false,
        }))
        .into()
    };

    let watch_bg = if dark { p.bg_tint_solid } else { p.bg_tint_hover };
    let watch_btn: Element<'a, Message> = if is_mobile_relay {
        space::horizontal().width(0).into()
    } else {
        button(
            text("围观")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([7, 11])
        .style(flat_button(watch_bg, p.bg_tint_solid, ink1, 9.0.into()))
        .on_press(Message::Hub(A::NesJoinInvite {
            addr: inv.addr.clone(),
            pin: inv.pin.clone(),
            title: inv.title.clone(),
            spectate: true,
        }))
        .into()
    };

    let body = container(
        column![
            text(truncate_graphemes(&inv.title, 20))
                .size(14.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text(note_line)
                .size(11.8)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            text(host_line)
                .size(10.8)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            row![join_btn, watch_btn]
                .spacing(6)
                .width(Length::Fill)
                .align_y(Alignment::Center),
        ]
        .spacing(6),
    )
    .padding([10, 12]);

    let footer = container(
        row![
            leaf_dot(5.5, brand),
            text("QuickNES 联机卡片 · 局域网零延迟")
                .size(10.2)
                .shaping(text::Shaping::Advanced)
                .color(ink4),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([6, 12]);

    let card = container(column![hero, body, hairline_h(p), footer].spacing(0))
        .width(Length::Fixed(card_w))
        .style(move |_| paper_shadow_style(p, 14.0, 3.0, 14.0));

    if compact {
        Some(card.into())
    } else {
        Some(
            mouse_area(card)
                .on_right_press(Message::Hub(A::OpenMsgMenu(mail.seq)))
                .into(),
        )
    }
}

/// Collapsible floating Hub App-style overlay inside the NES Retro Console.
/// Only shown when the user has logged into Hub (`h.device.is_some()`).
pub fn view_nes_hub_overlay<'a>(
    h: &'a Hub,
    nes: &'a NesStudioState,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let device = h.device.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let dark = p.bg_paper.r < 0.25;

    let total_unread: usize = h.rooms.iter().map(|r| h.unread_count(&r.id)).sum();

    // ── Collapsed State: Sleek top-right floating Hub capsule + latest unread toast chip ──
    if !h.nes_overlay_open {
        let mut pill_row = row![
            ui_icon(UiIcon::Chat, 14.0, brand_deep),
            text("Hub 联机")
                .size(12.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if total_unread > 0 {
            let badge_txt = if total_unread > 99 {
                "99+".to_string()
            } else {
                total_unread.to_string()
            };
            pill_row = pill_row.push(
                container(
                    text(badge_txt)
                        .size(10.0)
                        .font(bold_font())
                        .color(Color::WHITE),
                )
                .padding([1, 6])
                .style(move |_| container::Style {
                    background: Some(coral.into()),
                    border: Border {
                        radius: 999.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
            );
        } else {
            pill_row = pill_row.push(
                text("F2")
                    .size(10.0)
                    .font(semibold_font())
                    .color(ink4),
            );
        }

        let launcher_bg = if dark {
            Color::from_rgba(0.11, 0.13, 0.18, 0.94)
        } else {
            Color::from_rgba(0.99, 0.995, 1.0, 0.96)
        };
        let launcher_hover = if dark { p.bg_tint_solid } else { p.bg_tint_hover };
        let launcher_btn = button(pill_row)
            .padding([7, 13])
            .style(move |_, status| {
                let bg = if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    launcher_hover
                } else {
                    launcher_bg
                };
                button::Style {
                    background: Some(bg.into()),
                    text_color: ink1,
                    border: Border {
                        color: if total_unread > 0 {
                            Color::from_rgba(coral.r, coral.g, coral.b, 0.45)
                        } else {
                            Color::from_rgba(brand.r, brand.g, brand.b, 0.28)
                        },
                        width: 1.0,
                        radius: 999.0.into(),
                    },
                    shadow: Shadow {
                        color: Color::from_rgba(0.04, 0.08, 0.14, if dark { 0.38 } else { 0.14 }),
                        offset: Vector::new(0.0, 3.0),
                        blur_radius: 12.0,
                    },
                    ..Default::default()
                }
            })
            .on_press(Message::Hub(A::NesOverlayToggle));

        let mut stack_col = column![launcher_btn].spacing(6).align_x(Alignment::End);

        // If there is an unread message from a friend, show a clean 1-line clickable preview chip.
        if total_unread > 0
            && let Some(latest) = h.mails.iter().rev().find(|m| {
                m.from != device.id
                    && m.recalled_at.is_none()
                    && !h.deleted_seqs.contains(&m.seq)
                    && h.unread_count(&m.room_id) > 0
            })
        {
            let snippet = crate::views::hub_msg_menu::summarize_mail_snippet(latest, 18);
            let preview_line = format!("{}: {snippet}", truncate_graphemes(&latest.sender, 8));
            let preview_chip = button(
                row![
                    leaf_dot(6.0, brand),
                    text(preview_line)
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 11])
            .style(move |_, _| button::Style {
                background: Some(launcher_bg.into()),
                text_color: ink1,
                border: Border {
                    color: Color::from_rgba(brand.r, brand.g, brand.b, 0.22),
                    width: 1.0,
                    radius: 10.0.into(),
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.04, 0.08, 0.14, 0.14),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 10.0,
                },
                ..Default::default()
            })
            .on_press(Message::Hub(A::NesOverlayToggle));
            stack_col = stack_col.push(preview_chip);
        }

        return Some(
            container(opaque(stack_col))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::End)
                .align_y(Alignment::Start)
                .padding(Padding {
                    top: 64.0,
                    right: 16.0,
                    bottom: 0.0,
                    left: 0.0,
                })
                .into(),
        );
    }

    // ── Expanded State: Right-docked App-style Floating Hub Mini Drawer ──
    let header = container(
        row![
            ui_icon(UiIcon::Chat, 15.0, brand_deep),
            text("Hub 迷你聊")
                .size(13.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            leaf_dot(6.5, brand),
            space::horizontal(),
            button(
                text("完整 Hub")
                    .size(11.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 9])
            .style(flat_button(p.brand_soft, p.bg_tint_solid, brand_deep, 999.0.into()))
            .on_press(Message::Hub(A::Open)),
            button(
                row![
                    ui_icon(UiIcon::Close, 12.0, ink2),
                    text("收起")
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
            )
            .padding([4, 8])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::Hub(A::NesOverlayClose)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([10, 12]);

    // Room / Friend horizontal switcher strip
    let mut sorted_rooms: Vec<&crate::state::HubRoom> = h.rooms.iter().collect();
    sorted_rooms.sort_by(|a, b| {
        let ua = h.unread_count(&a.id) > 0;
        let ub = h.unread_count(&b.id) > 0;
        let la = h
            .mails
            .iter()
            .rev()
            .find(|m| m.room_id == a.id && !h.deleted_seqs.contains(&m.seq))
            .map(|m| m.created_at)
            .unwrap_or(0);
        let lb = h
            .mails
            .iter()
            .rev()
            .find(|m| m.room_id == b.id && !h.deleted_seqs.contains(&m.seq))
            .map(|m| m.created_at)
            .unwrap_or(0);
        ub.cmp(&ua).then_with(|| lb.cmp(&la))
    });

    let room_bar: Element<'a, Message> = if sorted_rooms.is_empty() {
        container(
            text("暂无好友或群聊，点右上「完整 Hub」添加好友")
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([8, 12])
        .into()
    } else {
        let mut pills = row![].spacing(6).align_y(Alignment::Center);
        for room in sorted_rooms.into_iter().take(16) {
            let active = h.selected == room.id;
            let unread_n = h.unread_count(&room.id);
            let mut label_row = row![].spacing(5).align_y(Alignment::Center);
            if room.online {
                label_row = label_row.push(leaf_dot(5.5, brand));
            }
            label_row = label_row.push(
                text(truncate_graphemes(&room.name, 9))
                    .size(11.8)
                    .font(if active || unread_n > 0 {
                        semibold_font()
                    } else {
                        ui_font()
                    })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if active { Color::WHITE } else { ink1 }),
            );
            if unread_n > 0 && !active {
                label_row = label_row.push(
                    container(
                        text(if unread_n > 99 {
                            "99+".to_string()
                        } else {
                            unread_n.to_string()
                        })
                        .size(9.5)
                        .font(bold_font())
                        .color(Color::WHITE),
                    )
                    .padding([1, 5])
                    .style(move |_| container::Style {
                        background: Some(coral.into()),
                        border: Border {
                            radius: 999.0.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                );
            }
            let bg = if active {
                brand
            } else if dark {
                p.bg_tint_solid
            } else {
                p.bg_tint_hover
            };
            let hover = if active { brand_deep } else { p.bg_tint_solid };
            pills = pills.push(
                button(label_row)
                    .padding([5, 10])
                    .style(flat_button(bg, hover, if active { Color::WHITE } else { ink1 }, 999.0.into()))
                    .on_press(Message::Hub(A::Select(room.id.clone()))),
            );
        }
        container(
            scrollable(container(pills).padding([0, 12]))
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(3).scroller_width(3),
                )),
        )
        .padding([6, 0])
        .width(Length::Fill)
        .into()
    };

    // Compact message feed (last 60 messages of active room for crisp 60 FPS alongside NES)
    let room_mails: Vec<&HubMail> = h
        .mails
        .iter()
        .filter(|m| {
            m.room_id == h.selected
                && !h.deleted_seqs.contains(&m.seq)
                && m.recalled_at.is_none()
        })
        .collect();
    let start_idx = room_mails.len().saturating_sub(60);
    let mut feed = column![].spacing(14).width(Length::Fill);

    if room_mails.is_empty() {
        feed = feed.push(
            container(
                column![
                    text("发一张游戏联机卡片，喊好友一键开黑")
                        .size(12.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("点击下方「邀请联机」将自动开房、截封面并发送卡片。")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(4)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([36, 16])
            .align_x(Alignment::Center),
        );
    } else {
        for mail in &room_mails[start_idx..] {
            let own = mail.from == device.id;
            let time_s = format_mini_time(mail.created_at);
            let meta_row = if own {
                row![text(time_s).size(9.8).color(ink4)]
            } else {
                row![
                    text(truncate_graphemes(&mail.sender, 10))
                        .size(10.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text(time_s).size(9.8).color(ink4),
                ]
                .spacing(5)
            };

            let body: Element<'a, Message> = if let Some(card) =
                view_game_invite_card(h, mail, own, true, p)
            {
                card
            } else if let Some((sid, lbl)) = parse_sticker_payload(mail) {
                if let Some((handle, _)) = sticker_handle(&sid) {
                    image(handle)
                        .width(Length::Fixed(72.0))
                        .height(Length::Fixed(72.0))
                        .content_fit(ContentFit::Contain)
                        .into()
                } else {
                    text(format!("[表情：{lbl}]")).size(11.8).color(ink2).into()
                }
            } else if mail.kind == "image"
                && let Some(meta) = parse_attachment_meta(mail)
            {
                if let Some(path) = h.media_cache.get(&meta.id) {
                    let title = meta.name.clone();
                    let p_clone = path.clone();
                    button(
                        image(image::Handle::from_path(path))
                            .width(Length::Fixed(180.0))
                            .height(Length::Fixed(130.0))
                            .content_fit(ContentFit::Contain),
                    )
                    .padding(4)
                    .style(flat_button(
                        if dark { p.bg_tint_solid } else { p.bg_paper },
                        p.bg_tint_hover,
                        ink1,
                        10.0.into(),
                    ))
                    .on_press(Message::Hub(A::PreviewImage {
                        title,
                        path: p_clone,
                    }))
                    .into()
                } else {
                    container(
                        text(format!("[图片] {}", truncate_graphemes(&meta.name, 16)))
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([6, 10])
                    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
                    .into()
                }
            } else if matches!(
                mail.kind.as_str(),
                "video" | "audio" | "voice" | "file" | "file_live" | "forward"
            ) {
                let summary = crate::views::hub_msg_menu::summarize_mail_snippet(mail, 22);
                button(
                    row![
                        text(summary)
                            .size(11.8)
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                        text("去查看 →").size(10.5).color(ink3),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([7, 10])
                .style(flat_button(
                    p.brand_soft,
                    p.bg_tint_solid,
                    brand_deep,
                    10.0.into(),
                ))
                .on_press(Message::Hub(A::Open))
                .into()
            } else {
                let bubble_bg = if own {
                    p.bg_user
                } else if dark {
                    p.bg_tint_solid
                } else {
                    p.bg_tint_hover
                };
                let bubble_col = column![render_selectable_emoji_text(
                    &mail.text,
                    13.0,
                    1.52,
                    240.0,
                    ink1,
                    p.brand_soft,
                )]
                .spacing(4);
                container(bubble_col)
                    .padding([10, 14])
                    .max_width(268.0)
                    .style(move |_| container::Style {
                        background: Some(bubble_bg.into()),
                        border: Border {
                            radius: 12.0.into(),
                            ..Default::default()
                        },
                        shadow: Shadow {
                            color: Color::from_rgba(0.05, 0.09, 0.14, if dark { 0.24 } else { 0.05 }),
                            offset: Vector::new(0.0, 2.0),
                            blur_radius: 8.0,
                        },
                        ..Default::default()
                    })
                    .into()
            };

            let item = column![meta_row, body]
                .spacing(5)
                .align_x(if own { Alignment::End } else { Alignment::Start });
            let msg_line = if own {
                row![space::horizontal(), item].width(Length::Fill)
            } else {
                row![item, space::horizontal()].width(Length::Fill)
            };
            feed = feed.push(msg_line);
        }
    }

    let feed_scroll = scrollable(container(feed).padding([14, 14]))
        .width(Length::Fill)
        .height(Length::Fill)
        .anchor_bottom();

    // Game invite + quick capture + sticker action bar
    let snap = &nes.snapshot;
    let can_invite = (snap.loaded || snap.netplay.mode == "guest")
        && !h.selected.is_empty()
        && !h.nes_sending_invite;
    let invite_label = if h.nes_sending_invite {
        "正在发卡…"
    } else if snap.netplay.mode == "host" || snap.netplay.mode == "guest" {
        "发送本房联机卡片"
    } else {
        "一键开房并邀请联机"
    };

    let invite_btn = {
        let mut b = button(
            row![
                ui_icon(UiIcon::ArrowRight, 12.0, Color::WHITE),
                text(invite_label)
                    .size(11.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(Color::WHITE),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([6, 11])
        .style(flat_button(
            if can_invite { brand } else { p.bg_tint_solid },
            brand_deep,
            if can_invite { Color::WHITE } else { ink3 },
            999.0.into(),
        ));
        if can_invite {
            b = b.on_press(Message::Hub(A::NesOverlaySendInvite));
        }
        b
    };

    let shot_btn = {
        let can_shot = (snap.loaded || snap.netplay.mode == "guest") && !h.selected.is_empty();
        let mut b = button(
            text("截屏发群")
                .size(11.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if can_shot { ink1 } else { ink4 }),
        )
        .padding([6, 9])
        .style(flat_button(
            if dark { p.bg_tint_solid } else { p.bg_tint_hover },
            p.bg_tint_solid,
            ink1,
            999.0.into(),
        ));
        if can_shot {
            b = b.on_press(Message::Hub(A::NesOverlayCaptureScreenshot));
        }
        b
    };

    let sticker_btn = button(
        text("表情")
            .size(11.2)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(if h.nes_overlay_stickers {
                Color::WHITE
            } else {
                ink1
            }),
    )
    .padding([6, 9])
    .style(flat_button(
        if h.nes_overlay_stickers {
            brand
        } else if dark {
            p.bg_tint_solid
        } else {
            p.bg_tint_hover
        },
        if h.nes_overlay_stickers {
            brand_deep
        } else {
            p.bg_tint_solid
        },
        if h.nes_overlay_stickers {
            Color::WHITE
        } else {
            ink1
        },
        999.0.into(),
    ))
    .on_press(Message::Hub(A::NesOverlayToggleStickers));

    let action_strip = container(
        row![invite_btn, space::horizontal(), shot_btn, sticker_btn]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .padding([8, 12]);

    // Optional compact sticker drawer (Sprouty + HermitCrab)
    let sticker_tray: Option<Element<'a, Message>> = if h.nes_overlay_stickers {
        let pack = h.nes_overlay_sticker_pack;
        let defs = if pack == 1 {
            HERMITCRAB_STICKERS
        } else {
            SPROUTY_STICKERS
        };
        let tabs = row![
            button(
                text("小绿团")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(if pack == 0 { brand_deep } else { ink3 }),
            )
            .padding([3, 8])
            .style(flat_button(
                if pack == 0 { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                brand_deep,
                999.0.into(),
            ))
            .on_press(Message::Hub(A::NesOverlayStickerPack(0))),
            button(
                text("寄居蟹")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(if pack == 1 { brand_deep } else { ink3 }),
            )
            .padding([3, 8])
            .style(flat_button(
                if pack == 1 { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                brand_deep,
                999.0.into(),
            ))
            .on_press(Message::Hub(A::NesOverlayStickerPack(1))),
        ]
        .spacing(6);

        let mut grid_row = row![].spacing(6).align_y(Alignment::Center);
        for def in defs.iter().take(24) {
            if let Some((handle, label)) = sticker_handle(def.id) {
                grid_row = grid_row.push(
                    button(
                        column![
                            image(handle)
                                .width(Length::Fixed(46.0))
                                .height(Length::Fixed(46.0))
                                .content_fit(ContentFit::Contain),
                            text(truncate_graphemes(label, 4))
                                .size(9.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(2)
                        .align_x(Alignment::Center),
                    )
                    .padding(4)
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 8.0.into()))
                    .on_press(Message::Hub(A::SendSticker {
                        id: def.id.to_owned(),
                        label: def.label.to_owned(),
                    })),
                );
            }
        }
        Some(
            container(
                column![
                    tabs,
                    scrollable(grid_row).direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(3).scroller_width(3),
                    )),
                ]
                .spacing(6),
            )
            .padding([6, 12])
            .width(Length::Fill)
            .into(),
        )
    } else {
        None
    };

    // Quick message input row
    let can_send = !h.nes_overlay_draft.trim().is_empty() && !h.selected.is_empty();
    let input = text_input("聊两句，Enter 发送…", &h.nes_overlay_draft)
        .on_input(|v| Message::Hub(A::NesOverlayDraft(v)))
        .on_submit(Message::Hub(A::NesOverlaySend))
        .padding([7, 10])
        .size(12.4)
        .width(Length::Fill)
        .style(move |_, status| {
            let focused = matches!(status, text_input::Status::Focused { .. });
            text_input::Style {
                background: (if dark { p.bg_tint_solid } else { p.bg_tint_hover }).into(),
                border: Border {
                    color: if focused {
                        brand
                    } else {
                        Color::from_rgba(ink3.r, ink3.g, ink3.b, 0.22)
                    },
                    width: 1.0,
                    radius: 9.0.into(),
                },
                icon: ink3,
                placeholder: ink4,
                value: ink1,
                selection: p.brand_soft,
            }
        });

    let send_btn = {
        let mut b = button(
            text("发送")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if can_send { Color::WHITE } else { ink4 }),
        )
        .padding([7, 12])
        .style(flat_button(
            if can_send { brand } else { p.bg_tint_solid },
            brand_deep,
            if can_send { Color::WHITE } else { ink4 },
            9.0.into(),
        ));
        if can_send {
            b = b.on_press(Message::Hub(A::NesOverlaySend));
        }
        b
    };

    let input_bar = container(
        row![input, send_btn]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .padding([6, 12]);

    // Room context footer hint (shows active room + game title so user always knows where invite goes)
    let room_name = h
        .rooms
        .iter()
        .find(|r| r.id == h.selected)
        .map(|r| r.name.as_str())
        .unwrap_or("未选择会话");
    let game_hint = if snap.loaded {
        format!("当前游戏：{}", truncate_graphemes(&snap.rom_name, 14))
    } else if snap.netplay.mode == "guest" {
        "联机中".into()
    } else {
        "未加载卡带".into()
    };
    let status_foot = container(
        row![
            render_emoji_aware_single_line(
                &format!("发送到：{}", truncate_graphemes(room_name, 10)),
                10.5,
                ink3,
            ),
            space::horizontal(),
            text(game_hint)
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink4),
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding {
        top: 0.0,
        right: 12.0,
        bottom: 8.0,
        left: 12.0,
    });

    let mut panel_col = column![
        header,
        hairline_h(p),
        room_bar,
        hairline_h(p),
        feed_scroll,
        hairline_h(p),
        action_strip,
    ]
    .spacing(0)
    .height(Length::Fill);

    if let Some(tray) = sticker_tray {
        panel_col = panel_col.push(hairline_h(p)).push(tray);
    }
    panel_col = panel_col.push(input_bar).push(status_foot);

    let panel_bg = p.bg_paper;
    let drawer = container(panel_col)
        .width(Length::Fixed(372.0))
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(panel_bg.into()),
            border: Border {
                color: Color::from_rgba(brand.r, brand.g, brand.b, if dark { 0.26 } else { 0.18 }),
                width: 1.0,
                radius: 16.0.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.03, 0.07, 0.14, if dark { 0.50 } else { 0.20 }),
                offset: Vector::new(0.0, 6.0),
                blur_radius: 26.0,
            },
            ..Default::default()
        });

    Some(
        container(opaque(drawer))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 62.0,
                right: 14.0,
                bottom: 76.0,
                left: 0.0,
            })
            .into(),
    )
}
