//! QuickAgent Hub v3 — Pure-Paper × Tencent TIM Clean Office IM & Collaboration UI.
//! Continuous pure-paper surfaces, whisper 1px hairlines, minimal color blocks,
//! zero bordered cards (elevation expressed strictly via soft ambient shadows).

use crate::{
    app::Hub,
    icons::{DockIcon, UiIcon, dock_icon, ui_icon},
    state::{HubAction as A, HubMeeting, HubPanelTab, HubRoom, Message},
    theme::*,
    views::{bold_font, mono_font, semibold_font, ui_font},
    widgets::leaf_dot,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Vector,
    keyboard::{Key, key::Named},
    widget::{
        button, column, container, mouse_area, row, scrollable, space, stack, text, text_editor,
        text_input,
    },
};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
#[allow(dead_code)]
enum BtnKind {
    Primary,
    Soft,
    Danger,
    DangerSoft,
    Ghost,
}

fn is_dark_palette(p: Palette) -> bool {
    p.bg_paper.r < 0.25
}

/// Borderless pure-paper floating surface: zero border, soft whisper shadow.
pub(crate) fn paper_shadow_style(p: Palette, radius: f32, y: f32, blur: f32) -> container::Style {
    let dark = is_dark_palette(p);
    let bg = if dark { p.bg_tint_solid } else { p.bg_paper };
    let shadow_alpha = if dark { 0.34 } else { 0.07 };
    container::Style {
        background: Some(bg.into()),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.05, 0.09, 0.14, shadow_alpha),
            offset: Vector::new(0.0, y),
            blur_radius: blur,
        },
        ..Default::default()
    }
}

fn btn<'a>(
    label: impl Into<String>,
    icon: Option<UiIcon>,
    event: A,
    enabled: bool,
    kind: BtnKind,
    p: Palette,
) -> Element<'a, Message> {
    let (bg, hover, fg) = if !enabled {
        (Color::TRANSPARENT, Color::TRANSPARENT, rgba(p.ink_4))
    } else {
        match kind {
            BtnKind::Primary => (rgba(p.brand), rgba(p.brand_deep), p.brand_ink),
            BtnKind::Soft => (p.brand_mist, p.brand_soft, rgba(p.brand_deep)),
            BtnKind::Danger => (rgba(p.coral), rgba(p.coral), p.brand_ink),
            BtnKind::DangerSoft => (p.coral_soft, p.coral_soft, rgba(p.coral)),
            BtnKind::Ghost => (Color::TRANSPARENT, p.bg_tint_solid, rgba(p.ink_2)),
        }
    };
    let font = match kind {
        BtnKind::Primary | BtnKind::Soft | BtnKind::Danger | BtnKind::DangerSoft => semibold_font(),
        BtnKind::Ghost => ui_font(),
    };
    let mut content = row![].spacing(5).align_y(Alignment::Center);
    if let Some(ic) = icon {
        content = content.push(ui_icon(ic, 13.0, fg));
    }
    content = content.push(
        text(label.into())
            .size(12.2)
            .font(font)
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    );
    button(content)
        .padding([6, 11])
        .style(flat_button(bg, hover, fg, 8.0.into()))
        .on_press_maybe(enabled.then_some(Message::Hub(event)))
        .into()
}

pub(crate) fn hairline_v<'a>(p: Palette) -> Element<'a, Message> {
    let alpha = if is_dark_palette(p) { 0.14 } else { 0.11 };
    let c = rgba(p.ink_4).scale_alpha(alpha);
    container(space())
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(move |_| flat_surface(c, 0.0.into()))
        .into()
}

pub(crate) fn hairline_h<'a>(p: Palette) -> Element<'a, Message> {
    let alpha = if is_dark_palette(p) { 0.14 } else { 0.11 };
    let c = rgba(p.ink_4).scale_alpha(alpha);
    container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| flat_surface(c, 0.0.into()))
        .into()
}

fn tag_text<'a>(label: impl Into<String>, fg: Color) -> Element<'a, Message> {
    text(label.into())
        .size(10.8)
        .font(semibold_font())
        .wrapping(text::Wrapping::None)
        .shaping(text::Shaping::Advanced)
        .color(fg)
        .into()
}

fn soft_pill<'a>(label: impl Into<String>, bg: Color, fg: Color) -> Element<'a, Message> {
    container(
        text(label.into())
            .size(10.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([2, 7])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

fn avatar<'a>(name: &str, size: f32, active: bool, p: Palette) -> Element<'a, Message> {
    let initial: String = name
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "H".into());
    let dark = is_dark_palette(p);
    let hash = name
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    let (bg, fg) = if active {
        (rgba(p.brand), p.brand_ink)
    } else if dark {
        match hash % 4 {
            0 => (Color::from_rgb8(0x1B, 0x38, 0x2F), Color::from_rgb8(0x6C, 0xE2, 0xB8)),
            1 => (Color::from_rgb8(0x1B, 0x30, 0x44), Color::from_rgb8(0x7D, 0xC4, 0xFA)),
            2 => (Color::from_rgb8(0x36, 0x2C, 0x1D), Color::from_rgb8(0xF0, 0xC9, 0x7A)),
            _ => (Color::from_rgb8(0x2B, 0x27, 0x3E), Color::from_rgb8(0xBA, 0xAC, 0xF7)),
        }
    } else {
        match hash % 4 {
            0 => (Color::from_rgb8(0xE3, 0xF4, 0xED), Color::from_rgb8(0x0E, 0x6B, 0x4E)),
            1 => (Color::from_rgb8(0xE6, 0xF1, 0xFC), Color::from_rgb8(0x1D, 0x5E, 0xA8)),
            2 => (Color::from_rgb8(0xFB, 0xF2, 0xE0), Color::from_rgb8(0x9A, 0x62, 0x0A)),
            _ => (Color::from_rgb8(0xF0, 0xEC, 0xFA), Color::from_rgb8(0x5B, 0x43, 0x9C)),
        }
    };
    container(
        text(initial)
            .size((size * 0.43).round())
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(move |_| flat_surface(bg, (size / 2.0).into()))
    .into()
}

/// Borderless elevated card — used sparingly only for actionable items (invitations, active code).
fn elevated_card<'a>(
    content: impl Into<Element<'a, Message>>,
    p: Palette,
) -> Element<'a, Message> {
    container(content)
        .padding([12, 13])
        .width(Length::Fill)
        .style(move |_| paper_shadow_style(p, 12.0, 2.0, 12.0))
        .into()
}

/// Borderless soft input field (no 1px outline box).
fn input_field<'a>(
    hint: &'a str,
    value: &'a str,
    event: fn(String) -> A,
    enabled: bool,
    p: Palette,
) -> Element<'a, Message> {
    let mut field = text_input(hint, value)
        .size(12.8)
        .padding([8, 11])
        .style(borderless_input(p));
    if enabled {
        field = field.on_input(move |s| Message::Hub(event(s)));
    }
    container(field)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()))
        .into()
}

fn labeled_input<'a>(
    label: &'static str,
    hint: &'a str,
    value: &'a str,
    event: fn(String) -> A,
    enabled: bool,
    p: Palette,
) -> Element<'a, Message> {
    column![
        text(label)
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_2)),
        input_field(hint, value, event, enabled, p),
    ]
    .spacing(5)
    .width(Length::Fill)
    .into()
}

fn format_mail_time(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let ts_secs = if ms > 10_000_000_000 { ms / 1000 } else { ms };
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let delta = now_secs.saturating_sub(ts_secs).max(0);
    if delta < 60 {
        "刚刚".into()
    } else if delta < 3600 {
        format!("{} 分钟前", delta / 60)
    } else if delta < 86400 {
        format!("{} 小时前", delta / 3600)
    } else {
        format!("{} 天前", delta / 86400)
    }
}

fn view_login(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let header = row![
        dock_icon(DockIcon::Hub, 34.0, brand),
        column![
            text("登录 QuickAgent Hub")
                .size(17.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text("团队私聊、项目群协作与会议语音")
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(2),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let mut password_input = text_input("8–128 个字符", &h.password)
        .secure(true)
        .size(12.8)
        .padding([8, 11])
        .style(borderless_input(p));
    if ready {
        password_input = password_input
            .on_input(|v| Message::Hub(A::Password(v)))
            .on_submit(Message::Hub(A::Login));
    }
    let password_box = column![
        text("密码")
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
        container(password_input)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
    ]
    .spacing(5)
    .width(Length::Fill);

    let enabled = ready
        && !h.server.trim().is_empty()
        && !h.name.trim().is_empty()
        && !h.password.is_empty();

    let login_btn = button(
        container(
            text("登录")
                .size(13.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if enabled { p.brand_ink } else { rgba(p.ink_4) }),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(2))
    .padding([9, 14])
    .style(flat_button(
        if enabled { rgba(p.brand) } else { p.bg_tint_solid },
        if enabled { rgba(p.brand_deep) } else { p.bg_tint_solid },
        if enabled { p.brand_ink } else { rgba(p.ink_4) },
        9.0.into(),
    ))
    .on_press_maybe(enabled.then_some(Message::Hub(A::Login)));

    let register_btn = button(
        container(
            text("注册账号")
                .size(12.8)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if enabled { ink2 } else { rgba(p.ink_4) }),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .padding([9, 12])
    .style(flat_button(
        Color::TRANSPARENT,
        if enabled { p.bg_tint_solid } else { Color::TRANSPARENT },
        if enabled { ink1 } else { rgba(p.ink_4) },
        9.0.into(),
    ))
    .on_press_maybe(enabled.then_some(Message::Hub(A::Register)));

    let mut form = column![
        header,
        hairline_h(p),
        text("公网地址必须使用 https:// 加密连接（仅内网或 VPN 允许 http://）。")
            .size(11.8)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        labeled_input(
            "服务器地址",
            "例如 https://hub.example.com 或内网 http://10.8.0.1:41201",
            &h.server,
            A::Server,
            ready,
            p,
        ),
        labeled_input(
            "账号",
            "1–32 个汉字、字母、数字或 ._-",
            &h.name,
            A::Name,
            ready,
            p,
        ),
        password_box,
        labeled_input(
            "邀请码（公网注册必填，登录留空）",
            "由 Hub 管理员提供的邀请码",
            &h.invite_code,
            A::InviteCode,
            ready,
            p,
        ),
        row![login_btn, register_btn]
            .spacing(10)
            .align_y(Alignment::Center),
    ]
    .spacing(13);

    if let Some(server) = h.legacy_server() {
        form = form.push(elevated_card(
            column![
                text(format!(
                    "检测到旧版记录，在原服务器 {server} 设置新账号和密码即可升级保留历史。"
                ))
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
                btn(
                    "升级旧账号",
                    Some(UiIcon::ArrowUp),
                    A::Upgrade,
                    enabled && h.can_upgrade(),
                    BtnKind::Soft,
                    p,
                ),
            ]
            .spacing(8),
            p,
        ));
    }

    if let Some(banner) = status_banner(h, p) {
        form = form.push(banner);
    }

    form.into()
}

fn status_banner(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if h.busy {
        Some(
            row![
                leaf_dot(6.0, rgba(p.brand)),
                text("处理中…")
                    .size(11.8)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_3)),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .into(),
        )
    } else if !h.error.is_empty() {
        Some(
            row![
                leaf_dot(6.0, rgba(p.coral)),
                text(&h.error)
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.coral)),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .into(),
        )
    } else if !h.notice.is_empty() {
        Some(
            row![
                leaf_dot(6.0, rgba(p.brand)),
                text(&h.notice)
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.brand_deep)),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .into(),
        )
    } else {
        None
    }
}

/// TIM-style left contact / room rail on pure paper (zero tinted background slabs).
fn view_room_list(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let list_header = row![
        text(format!("消息 · {}", h.rooms.len()))
            .size(12.2)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        space::horizontal(),
        btn("私密盘", Some(UiIcon::CloudCheck), A::CreatePrivateDrive, ready, BtnKind::Ghost, p),
        button(
            row![
                ui_icon(UiIcon::Plus, 11.5, brand_deep),
                text("发起会议")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([4, 8])
        .style(flat_button(
            Color::TRANSPARENT,
            p.brand_mist,
            brand_deep,
            7.0.into(),
        ))
        .on_press_maybe(ready.then_some(Message::Hub(if h.active.is_some() {
            A::SetPanelTab(HubPanelTab::Meetings)
        } else {
            A::Create
        }))),
    ]
    .padding(Padding::from([12, 14]))
    .align_y(Alignment::Center);

    let mut rows = column![].spacing(2).padding(Padding {
        top: 4.0,
        right: 8.0,
        bottom: 12.0,
        left: 8.0,
    });

    let filter_q = h.room_filter.trim().to_lowercase();
    let visible_rooms: Vec<&HubRoom> = h
        .rooms
        .iter()
        .filter(|room| {
            filter_q.is_empty()
                || room.name.to_lowercase().contains(&filter_q)
                || room
                    .project
                    .as_deref()
                    .is_some_and(|proj| proj.to_lowercase().contains(&filter_q))
        })
        .collect();

    if h.rooms.is_empty() {
        rows = rows.push(
            container(
                column![
                    text("暂无会话")
                        .size(12.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.ink_2)),
                    text("可从右侧「发现」自动查找同服在线同事并加好友，或点击上方「+ 发起会议」开始协作。")
                        .size(11.5)
                        .line_height(1.45)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    row![btn(
                        "发现同服好友",
                        Some(UiIcon::Search),
                        A::OpenContactsTab,
                        ready,
                        BtnKind::Soft,
                        p,
                    )],
                ]
                .spacing(8),
            )
            .padding(14)
            .width(Length::Fill),
        );
    } else if visible_rooms.is_empty() {
        rows = rows.push(
            container(
                column![
                    text("本地会话无匹配")
                        .size(12.4)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.ink_2)),
                    btn(
                        format!("搜全服「{}」加好友", h.room_filter.trim()),
                        Some(UiIcon::Search),
                        A::OpenContactsTab,
                        ready,
                        BtnKind::Soft,
                        p,
                    ),
                ]
                .spacing(8),
            )
            .padding(12)
            .width(Length::Fill),
        );
    }

    for room in visible_rooms {
        let selected = h.selected == room.id;
        let unread = h.unread(&room.id);
        let last_mail = h
            .mails
            .iter()
            .rev()
            .find(|m| m.room_id == room.id && !h.deleted_seqs.contains(&m.seq));
        let last_time = last_mail.map(|m| format_mail_time(m.created_at)).unwrap_or_default();

        let status_line: String = if !room.shares.is_empty() {
            "● 正在实时共享会话".into()
        } else if !room.voice.is_empty() {
            format!("● 语音中 · {} 人", room.voice.len())
        } else if let Some(m) = last_mail {
            crate::views::hub_msg_menu::summarize_mail_snippet(m, 20)
        } else if room.is_personal_drive() {
            "私密云盘 · 仅自己可见".into()
        } else if room.kind == "meeting" {
            format!(
                "{} · {} 人",
                if room.project.is_some() { "项目群" } else { "群聊" },
                room.members
            )
        } else if room.online {
            "在线".into()
        } else {
            "离线".into()
        };

        let status_color = if !room.shares.is_empty() {
            rgba(p.coral)
        } else if !room.voice.is_empty() || (room.kind != "meeting" && room.online && last_mail.is_none()) {
            brand_deep
        } else {
            ink3
        };

        let display_name = crate::views::hub_emoji::truncate_graphemes(&room.name, 11);
        let display_status = crate::views::hub_emoji::truncate_graphemes(&status_line, 12);
        let mut top_line = row![
            container(
                text(display_name)
                    .size(13.0)
                    .font(if selected || unread {
                        semibold_font()
                    } else {
                        ui_font()
                    })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if !last_time.is_empty() {
            top_line = top_line.push(
                text(last_time)
                    .size(10.2)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_4)),
            );
        }

        let mut sub_line = row![
            container(
                crate::views::hub_emoji::render_emoji_aware_single_line(
                    &display_status,
                    11.2,
                    status_color,
                ),
            )
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        let unread_n = h.unread_count(&room.id);
        let room_muted = h.room_prefs.get(&room.id).is_some_and(|pr| pr.muted);
        if unread_n > 0 && !selected {
            sub_line = sub_line.push(crate::views::hub_msg_menu::view_unread_badge(
                unread_n, room_muted, p,
            ));
        } else if unread && !selected {
            sub_line = sub_line.push(leaf_dot(6.5, brand));
        }

        let item_row = row![
            crate::views::hub_avatars::user_avatar(
                h,
                room.peer_id.as_deref(),
                &room.name,
                34.0,
                selected,
                p,
            ),
            column![top_line, sub_line]
                .spacing(3)
                .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        rows = rows.push(
            button(item_row)
                .width(Length::Fill)
                .padding([9, 10])
                .style(flat_button(
                    if selected {
                        p.brand_mist
                    } else {
                        Color::TRANSPARENT
                    },
                    if selected {
                        p.brand_mist
                    } else {
                        p.bg_tint_solid
                    },
                    ink1,
                    10.0.into(),
                ))
                .on_press_maybe(ready.then_some(Message::Hub(A::Select(room.id.clone())))),
        );
    }

    container(
        column![
            list_header,
            crate::views::hub_contacts::view_left_search_and_discovery(h, p),
            hairline_h(p),
            scrollable(rows.width(Length::Fill)).height(Length::Fill),
        ]
        .height(Length::Fill),
    )
    .width(Length::Fixed(242.0))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
    .into()
}

/// Center pure-paper TIM office chat stage: minimal header, airy whisper-shadow bubbles,
/// and integrated hairline-separated bottom composer.
fn view_chat_stage<'a>(h: &'a Hub, room: Option<&'a HubRoom>, p: Palette) -> Element<'a, Message> {
    if h.guest_share.is_some() {
        return crate::views::hub_share::view_guest_share_stage(h, p);
    }
    let ready = !h.busy;
    let dark = is_dark_palette(p);
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let Some(room) = room else {
        return container(
            column![
                dock_icon(DockIcon::Hub, 46.0, brand),
                text("欢迎来到 QuickAgent Hub")
                    .size(16.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("在左侧选择联系人或项目群开始对话，或右上角发起会议邀请同事加入。")
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                btn(
                    "发起会议邀请",
                    Some(UiIcon::Plus),
                    A::Create,
                    ready,
                    BtnKind::Primary,
                    p,
                ),
            ]
            .spacing(12)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into();
    };

    let device = h.device.as_ref();
    let meta_desc = if room.is_personal_drive() {
        "私密云盘 · 仅自己可见".into()
    } else if room.kind == "meeting" {
        let kind_word = if room.project.is_some() { "项目群" } else { "群聊" };
        if room.agents.is_empty() {
            format!("{kind_word} · {} 人", room.members)
        } else {
            format!("{kind_word} · {} 人 · {} 个 Agent", room.members, room.agents.len())
        }
    } else if room.online {
        "私聊 · 在线".into()
    } else {
        "私聊 · 离线".into()
    };

    let mut top_bar = row![
        container(
            row![
                text(&room.name)
                    .size(14.8)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(meta_desc)
                    .size(11.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(4)
    .padding(Padding::from([11, 20]))
    .align_y(Alignment::Center);

    let sharing_here = h
        .host_share
        .as_ref()
        .is_some_and(|s| s.room_id == room.id);
    if sharing_here {
        top_bar = top_bar.push(btn(
            "结束共享",
            Some(UiIcon::Close),
            A::ShareStop,
            true,
            BtnKind::DangerSoft,
            p,
        ));
    }

    if let Some(call) = &h.voice {
        top_bar = top_bar
            .push(
                row![
                    leaf_dot(6.5, brand),
                    text(if call.connected() { "语音中" } else { "连接中…" })
                        .size(11.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .push(btn(
                if call.muted() { "取消静音" } else { "静音" },
                None,
                A::VoiceMute,
                true,
                BtnKind::Ghost,
                p,
            ))
            .push(btn("挂断", None, A::VoiceLeave, true, BtnKind::DangerSoft, p));
    } else if !room.voice.is_empty() {
        top_bar = top_bar.push(btn("加入语音", None, A::VoiceJoin, ready, BtnKind::Primary, p));
    }

    let more_fg = if h.room_menu_open {
        brand_deep
    } else {
        rgba(p.ink_2)
    };
    let more_bg = if h.room_menu_open {
        p.brand_mist
    } else {
        Color::TRANSPARENT
    };
    let more_hover = if h.room_menu_open {
        p.brand_soft
    } else {
        p.bg_tint_solid
    };
    let more_btn = button(ui_icon(UiIcon::MoreDots, 15.0, more_fg))
        .padding([7, 9])
        .style(flat_button(more_bg, more_hover, more_fg, 8.0.into()))
        .on_press(Message::Hub(A::ToggleRoomMenu));

    top_bar = top_bar
        .push(btn("云盘", Some(UiIcon::CloudCheck), A::OpenRoomDrive, ready, BtnKind::Soft, p))
        .push(btn("记录", Some(UiIcon::Search), A::OpenSearch, ready, BtnKind::Ghost, p))
        .push(more_btn);

    let mut stage = column![top_bar, hairline_h(p)]
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(due_bar) = crate::views::hub_msg_menu::view_due_reminder_bar(h, p) {
        stage = stage.push(due_bar).push(hairline_h(p));
    }
    if let Some(pin_bar) = crate::views::hub_msg_menu::view_room_pins_bar(h, &room.id, p) {
        stage = stage.push(pin_bar).push(hairline_h(p));
    }

    if !room.voice.is_empty() {
        stage = stage
            .push(
                container(
                    row![
                        leaf_dot(6.0, brand),
                        text(format!("当前语音成员：{}", room.voice.join("、")))
                            .size(11.8)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                )
                .padding([7, 20])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 0.0.into())),
            )
            .push(hairline_h(p));
    }

    if let Some(share_cards) = crate::views::hub_share::view_room_share_cards(h, room, p) {
        stage = stage.push(share_cards).push(hairline_h(p));
    }

    let mut history = column![]
        .spacing(16)
        .padding(Padding::from([18, 22]))
        .width(Length::Fill);
    let mut empty = true;

    for mail in h
        .mails
        .iter()
        .filter(|m| m.room_id == room.id && !h.deleted_seqs.contains(&m.seq))
    {
        empty = false;
        let own = device.is_some_and(|d| mail.from == d.id);
        if mail.recalled_at.is_some() {
            history = history.push(crate::views::hub_msg_menu::view_recalled_row(
                h, mail, own, p,
            ));
            continue;
        }
        let time_str = format_mail_time(mail.created_at);
        let alias = mail.agent_name.as_deref().unwrap_or("Agent");
        let badge: Option<(String, Color)> = match mail.kind.as_str() {
            "mention"
                if device.is_some_and(|d| mail.agent_owner.as_deref() == Some(d.id.as_str())) =>
            {
                Some((format!("@{alias} · 提到我的 Agent"), brand_deep))
            }
            "mention" => Some((format!("@{alias}"), brand_deep)),
            "agent" => Some((format!("{alias} · Agent"), brand_deep)),
            "task" => Some(("任务派单".into(), rgba(p.coral))),
            _ => None,
        };

        // Classic TIM layout: sender & timestamp cleanly outside above the bubble.
        let mut meta = row![].spacing(7).align_y(Alignment::Center);
        if own {
            if let Some((b_txt, b_fg)) = badge {
                meta = meta.push(tag_text(b_txt, b_fg));
            }
            if !time_str.is_empty() {
                meta = meta.push(text(time_str).size(10.5).color(ink3));
            }
        } else {
            meta = meta.push(
                text(&mail.sender)
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            );
            if !time_str.is_empty() {
                meta = meta.push(text(time_str).size(10.5).color(ink3));
            }
            if let Some((b_txt, b_fg)) = badge {
                meta = meta.push(tag_text(b_txt, b_fg));
            }
        }

        let bubble: Element<'_, Message> =
            if let Some(fwd_el) = crate::views::hub_msg_menu::view_forward_card(h, mail, own, p) {
                fwd_el
            } else if let Some(inv_el) = crate::views::hub_nes_overlay::view_game_invite_card(h, mail, own, false, p) {
                inv_el
            } else if let Some(av_el) = crate::views::hub_av::view_av_message(h, mail, own, p) {
                av_el
            } else if let Some(media_el) = crate::views::hub_media::view_media_message(h, mail, own, p) {
                if let Some(rseq) = mail.reply_to_seq {
                    column![
                        crate::views::hub_msg_menu::view_reply_quote_pill(h, rseq, own, p),
                        media_el,
                    ]
                    .spacing(4)
                    .align_x(if own { Alignment::End } else { Alignment::Start })
                    .into()
                } else {
                    media_el
                }
            } else {
                let mut bubble_col = column![].spacing(6);
                if let Some(rseq) = mail.reply_to_seq {
                    bubble_col = bubble_col.push(
                        crate::views::hub_msg_menu::view_reply_quote_pill(h, rseq, own, p),
                    );
                }
                bubble_col = bubble_col.push(
                    crate::views::hub_emoji::render_selectable_emoji_text(
                        &mail.text,
                        13.5,
                        1.56,
                        492.0,
                        ink1,
                        p.brand_soft,
                    ),
                );

                if device.is_some_and(|d| mail.may_stage(&d.id, room)) {
                    bubble_col = bubble_col.push(
                        row![btn(
                            "放入 Agent 新会话草稿",
                            Some(UiIcon::ArrowRight),
                            A::Stage(mail.seq),
                            ready,
                            BtnKind::Soft,
                            p,
                        )]
                        .align_y(Alignment::Center),
                    );
                }

                // Borderless pure-paper bubble with whisper shadow (outgoing matches QuickAgent's p.bg_user).
                let bubble_bg = if own {
                    p.bg_user
                } else if dark {
                    p.bg_tint_solid
                } else {
                    p.bg_paper
                };
                let highlighted = h.highlighted_seq == Some(mail.seq);
                let shadow_alpha = if own {
                    if dark { 0.22 } else { 0.04 }
                } else if dark {
                    0.30
                } else {
                    0.075
                };
                mouse_area(
                    container(bubble_col)
                        .padding([10, 14])
                        .max_width(520.0)
                        .style(move |_| container::Style {
                            background: Some(bubble_bg.into()),
                            border: Border {
                                color: if highlighted { brand } else { Color::TRANSPARENT },
                                width: if highlighted { 1.5 } else { 0.0 },
                                radius: 12.0.into(),
                            },
                            shadow: Shadow {
                                color: Color::from_rgba(0.05, 0.09, 0.14, shadow_alpha),
                                offset: Vector::new(0.0, 2.0),
                                blur_radius: if own { 8.0 } else { 11.0 },
                            },
                            ..Default::default()
                        }),
                )
                .on_right_press(Message::Hub(A::OpenMsgMenu(mail.seq)))
                .into()
            };

        let mut msg_stack = column![meta, bubble]
            .spacing(4)
            .align_x(if own { Alignment::End } else { Alignment::Start });
        if let Some(rx) = crate::views::hub_msg_menu::view_reaction_pills(h, &room.id, mail.seq, p) {
            msg_stack = msg_stack.push(rx);
        }
        if let Some(tr) = crate::views::hub_msg_menu::view_translation_card(h, mail.seq, p) {
            msg_stack = msg_stack.push(tr);
        }

        let mut msg_row = row![].spacing(10).width(Length::Fill).align_y(Alignment::Start);
        if h.selecting {
            msg_row = msg_row.push(crate::views::hub_msg_menu::view_select_checkbox(h, mail.seq, p));
        }
        if own {
            let own_id = device.map(|d| d.id.as_str());
            let own_name = device.map(|d| d.name.as_str()).unwrap_or(&mail.sender);
            msg_row = msg_row
                .push(space::horizontal())
                .push(msg_stack)
                .push(crate::views::hub_avatars::user_avatar(h, own_id, own_name, 30.0, false, p));
        } else {
            msg_row = msg_row
                .push(crate::views::hub_avatars::user_avatar(
                    h,
                    Some(&mail.from),
                    &mail.sender,
                    30.0,
                    false,
                    p,
                ))
                .push(msg_stack)
                .push(space::horizontal());
        }
        history = history.push(msg_row);
    }

    for up in h
        .drive_uploads
        .iter()
        .filter(|u| u.share_to_chat && u.room_id == room.id)
    {
        empty = false;
        history = history.push(crate::views::hub_drive::view_drive_upload_row(h, up, p));
    }

    if empty {
        history = history.push(
            container(
                column![
                    text("暂无消息")
                        .size(13.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("在下方输入内容开始对话，或右键消息直接交给本机 AI 处理。")
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(5)
                .align_x(Alignment::Center),
            )
            .padding([48, 12])
            .width(Length::Fill)
            .align_x(Alignment::Center),
        );
    }

    stage = stage.push(
        scrollable(history)
            .anchor_bottom()
            .height(Length::Fill)
            .width(Length::Fill),
    );

    if let Some((id, reply)) = h.targets.get(&room.id) {
        let name = room
            .agents
            .iter()
            .find(|a| a.id == *id)
            .map(|a| a.name.as_str())
            .unwrap_or("已退出");
        stage = stage.push(hairline_h(p)).push(
            container(
                row![
                    tag_text(
                        if *reply {
                            format!("以 {name} 回复")
                        } else {
                            format!("@{name}")
                        },
                        brand_deep,
                    ),
                    text(if *reply {
                        "消息将以该 Agent 身份发到群里"
                    } else {
                        "全群可见，仅该 Agent 主人可一键放入草稿"
                    })
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                    space::horizontal(),
                    btn("取消", None, A::ToggleKind, ready, BtnKind::Ghost, p),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([6, 20])
            .width(Length::Fill),
        );
    }

    if let Some(reply_bar) =
        crate::views::hub_msg_menu::view_composer_reply_bar(h, &room.id, p)
    {
        stage = stage.push(hairline_h(p)).push(reply_bar);
    }

    if h.picker_open {
        stage = stage.push(crate::views::hub_media::view_picker_popover(h, p));
    }

    // Classic TIM integrated bottom composer directly on pure paper, separated by a single hairline.
    let can_send = ready && !h.uploading && (!h.draft.trim().is_empty() || !h.staged_files.is_empty());
    let mode_label = if h.targets.contains_key(&room.id) {
        "取消 @"
    } else if h.task {
        "任务模式"
    } else {
        "普通消息"
    };

    let composer_toolbar = row![
        btn(
            "表情",
            None,
            A::TogglePicker,
            ready,
            if h.picker_open {
                BtnKind::Soft
            } else {
                BtnKind::Ghost
            },
            p,
        ),
        btn(
            "图片",
            Some(UiIcon::Paperclip),
            A::PickImage,
            ready && !h.uploading,
            BtnKind::Ghost,
            p,
        ),
        btn("文件", Some(UiIcon::Folder), A::PickFile, ready && !h.uploading, BtnKind::Ghost, p),
        btn("截图", None, A::StartScreenCapture, ready && !h.uploading, BtnKind::Ghost, p),
        btn("长图", None, A::GenerateLongShot(Vec::new()), ready && !h.uploading, BtnKind::Ghost, p),
        btn("发语音", None, A::StartVoiceRecord, ready && !h.uploading && h.voice.is_none(), BtnKind::Ghost, p),
        btn(
            mode_label,
            None,
            A::ToggleKind,
            ready,
            if h.task || h.targets.contains_key(&room.id) {
                BtnKind::Soft
            } else {
                BtnKind::Ghost
            },
            p,
        ),
        btn(
            "引用主会话",
            Some(UiIcon::Copy),
            A::Quote,
            ready && h.draft.is_empty(),
            BtnKind::Ghost,
            p,
        ),
        space::horizontal(),
        text(if h.uploading {
            "正在上传附件…"
        } else if h.voice.is_some() {
            "切会话或关窗将挂断语音"
        } else {
            "Enter 发送 · Ctrl+V 贴图/文件 · 拖入发送"
        })
        .size(11.0)
        .wrapping(text::Wrapping::None)
        .shaping(text::Shaping::Advanced)
        .color(if h.uploading { brand_deep } else { rgba(p.ink_4) }),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let send_room_id = room.id.clone();
    let editor_h = if h.staged_files.is_empty() { 68 } else { 44 };
    let editor_widget = text_editor(&h.editor)
        .placeholder(if h.staged_files.is_empty() {
            "输入消息，或直接 Ctrl+V 粘贴图片/文件、拖入文件发送…"
        } else {
            "可附带一句说明，按 Enter 或点右下角「发送」一并发出…"
        })
        .size(13.5)
        .height(editor_h)
        .on_action(move |edit| Message::Hub(A::Draft(h.selected.clone(), edit)))
        .key_binding(move |key_press| {
            let mods = key_press.modifiers;
            if matches!(key_press.key, Key::Named(Named::Enter)) {
                if mods.shift() {
                    return Some(text_editor::Binding::Enter);
                }
                if !mods.command() && !mods.alt() && !mods.control() {
                    return Some(text_editor::Binding::Custom(Message::Hub(A::Send(
                        send_room_id.clone(),
                    ))));
                }
            }
            let is_cmd_v = mods.command()
                && !mods.shift()
                && !mods.alt()
                && (key_press.key.to_latin(key_press.physical_key) == Some('v')
                    || matches!(&key_press.key, Key::Character(c) if c.eq_ignore_ascii_case("v")));
            let is_shift_insert = mods.shift()
                && !mods.command()
                && !mods.alt()
                && matches!(key_press.key, Key::Named(Named::Insert));
            if is_cmd_v || is_shift_insert {
                return Some(text_editor::Binding::Custom(Message::Hub(
                    A::PasteClipboard,
                )));
            }
            text_editor::Binding::from_key_press(key_press)
        })
        .style(move |_theme, _status| text_editor::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 0.0.into(),
            },
            placeholder: rgba(p.ink_3),
            value: rgba(p.ink_1),
            selection: p.brand_soft,
        });

    let send_label = if h.staged_files.is_empty() {
        "发送".to_string()
    } else if h.staged_files.len() == 1 {
        "发送".to_string()
    } else {
        format!("发送 ({})", h.staged_files.len())
    };
    let composer_footer = row![
        space::horizontal(),
        btn(
            send_label,
            Some(UiIcon::ArrowUp),
            A::Send(room.id.clone()),
            can_send,
            BtnKind::Primary,
            p,
        ),
    ]
    .align_y(Alignment::Center);

    if h.selecting {
        stage = stage
            .push(hairline_h(p))
            .push(crate::views::hub_msg_menu::view_multiselect_bar(h, p));
    } else if let Some(rec) = &h.voice_recorder {
        stage = stage
            .push(hairline_h(p))
            .push(crate::views::hub_av::view_voice_recorder_bar(rec, p));
    } else {
        let mut composer_col = column![composer_toolbar].spacing(6);
        if let Some(staged_cards) = crate::views::hub_msg_menu::view_staged_files_bar(h, p) {
            composer_col = composer_col.push(staged_cards);
        }
        composer_col = composer_col.push(editor_widget).push(composer_footer);
        let composer_box = container(composer_col)
            .padding(Padding {
                top: 8.0,
                right: 20.0,
                bottom: 12.0,
                left: 16.0,
            })
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 0.0.into()));
        let mut composer_layers = stack![composer_box].width(Length::Fill);
        if h.file_drag_hover && !h.drive.open {
            composer_layers = composer_layers.push(
                crate::views::hub_msg_menu::view_composer_drop_overlay(room, p),
            );
        }
        stage = stage.push(hairline_h(p)).push(composer_layers);
    }

    // Keep `stage` unconditionally at Child[0] of `stack!` so toggling the `···`
    // header menu never remounts or resets the message transcript scroll position.
    let mut stage_layers = stack![stage].width(Length::Fill).height(Length::Fill);
    if h.room_menu_open {
        stage_layers = stage_layers.push(crate::views::hub_overlays::view_room_header_menu(
            h, room, p,
        ));
    }
    stage_layers.into()
}

/// Clean TIM-style pure-paper right side sheet with flat underline tabs & whisper-shadow cards.
fn view_right_panel<'a>(h: &'a Hub, room: Option<&'a HubRoom>, p: Palette) -> Element<'a, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let is_meeting_room = room.is_some_and(|r| r.kind == "meeting");
    let active_tab = if !is_meeting_room && h.panel_tab == HubPanelTab::Room {
        HubPanelTab::Contacts
    } else {
        h.panel_tab
    };

    let tab_btn = |label: String, tab: HubPanelTab| -> Element<'a, Message> {
        let on = active_tab == tab;
        let underline = container(space())
            .width(Length::Fixed(22.0))
            .height(Length::Fixed(2.0))
            .style(move |_| {
                flat_surface(
                    if on { brand } else { Color::TRANSPARENT },
                    999.0.into(),
                )
            });
        button(
            column![
                text(label)
                    .size(12.2)
                    .font(if on { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if on { ink1 } else { ink3 }),
                underline,
            ]
            .spacing(5)
            .align_x(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding {
            top: 10.0,
            right: 4.0,
            bottom: 0.0,
            left: 4.0,
        })
        .style(flat_button(
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            if on { ink1 } else { ink2 },
            0.0.into(),
        ))
        .on_press(Message::Hub(A::SetPanelTab(tab)))
        .into()
    };

    let contacts_label = if h.friend_requests.is_empty() {
        "发现".to_owned()
    } else {
        format!("发现 {}", h.friend_requests.len())
    };
    let invite_label = if h.invitations.is_empty() {
        "会议".to_owned()
    } else {
        format!("会议 {}", h.invitations.len())
    };
    let inbox_count = h.pending_inbox_count();
    let inbox_label = if inbox_count == 0 {
        "收件箱".to_owned()
    } else {
        format!("收件箱 {inbox_count}")
    };
    let mut tab_row = row![
        tab_btn(contacts_label, HubPanelTab::Contacts),
        tab_btn(invite_label, HubPanelTab::Meetings),
        tab_btn(inbox_label, HubPanelTab::Inbox),
    ]
    .spacing(2);
    if is_meeting_room {
        tab_row = tab_row.push(tab_btn("群聊".to_owned(), HubPanelTab::Room));
    }

    let mut content = column![].spacing(16).padding(Padding {
        top: 14.0,
        right: 16.0,
        bottom: 18.0,
        left: 16.0,
    });

    match active_tab {
        HubPanelTab::Contacts => {
            content = content.push(crate::views::hub_contacts::view_contacts_panel(h, p));
        }
        HubPanelTab::Inbox => {
            content = content.push(crate::views::hub_inbox::view_inbox_panel(h, p));
        }
        HubPanelTab::Room => {
            if let (Some(room), Some(device)) = (room, h.device.as_ref()) {
                if room.host {
                    content = content
                        .push(
                            column![
                                text("项目群设置")
                                    .size(12.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                                input_field(
                                    "项目名称（不上传本机路径）",
                                    &h.project,
                                    A::Project,
                                    ready,
                                    p,
                                ),
                                row![btn(
                                    if room.project.is_some() {
                                        "更新项目名称"
                                    } else {
                                        "设为项目群"
                                    },
                                    Some(UiIcon::Folder),
                                    A::SetProject,
                                    ready && !h.project.trim().is_empty(),
                                    BtnKind::Soft,
                                    p,
                                )],
                            ]
                            .spacing(8),
                        )
                        .push(hairline_h(p));
                }

                let mut agent_list = column![
                    row![
                        text("Agent 成员")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        space::horizontal(),
                        text(format!("{} 位", room.agents.len()))
                            .size(11.2)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(6);

                if room.agents.is_empty() {
                    agent_list = agent_list.push(
                        text("暂无 Agent 加入，可在下方添加你的专属 Agent。")
                            .size(11.5)
                            .line_height(1.45)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                }
                for a in &room.agents {
                    let selected = h
                        .targets
                        .get(&room.id)
                        .is_some_and(|(id, reply)| id == &a.id && !reply);
                    agent_list = agent_list.push(
                        button(
                            row![
                                avatar(&a.name, 26.0, selected, p),
                                column![
                                    text(format!("@{}", a.name))
                                        .size(12.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(if selected { brand_deep } else { ink1 }),
                                    text(&a.account)
                                        .size(10.8)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(1),
                                space::horizontal(),
                                text(if selected { "已选" } else { "@" })
                                    .size(11.2)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            ]
                            .spacing(9)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([7, 8])
                        .style(flat_button(
                            if selected { p.brand_mist } else { Color::TRANSPARENT },
                            p.bg_tint_solid,
                            ink1,
                            9.0.into(),
                        ))
                        .on_press_maybe(ready.then_some(Message::Hub(A::Mention(a.id.clone())))),
                    );
                }

                let mine = room.agents.iter().any(|a| a.owner == device.id);
                let mut my_btns = row![btn(
                    if mine { "更名" } else { "添加我的 Agent" },
                    Some(UiIcon::Plus),
                    A::SetAgent(true),
                    ready && !h.agent_name.trim().is_empty(),
                    BtnKind::Primary,
                    p,
                )]
                .spacing(6);
                if mine {
                    my_btns = my_btns.push(btn(
                        "退出",
                        None,
                        A::SetAgent(false),
                        ready,
                        BtnKind::DangerSoft,
                        p,
                    ));
                }

                content = content
                    .push(agent_list)
                    .push(hairline_h(p))
                    .push(
                        column![
                            text("我的 Agent")
                                .size(12.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            input_field("输入 Agent 名称", &h.agent_name, A::AgentName, ready, p),
                            my_btns,
                            text("点击成员或以 @名称 空格开头提问；仅 Agent 主人可一键放入草稿。")
                                .size(11.0)
                                .line_height(1.45)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(8),
                    );
            }
        }
        HubPanelTab::Meetings => {
            if let Some(m) = &h.active {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;
                let minutes = (m.expires_at.saturating_sub(now).max(0) + 59999) / 60000;
                content = content.push(elevated_card(
                    column![
                        row![
                            text("当前会议邀请")
                                .size(12.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            space::horizontal(),
                            tag_text(format!("剩余 {minutes} 分钟"), brand_deep),
                        ]
                        .align_y(Alignment::Center),
                        container(
                            text(&m.code)
                                .size(16.5)
                                .font(mono_font())
                                .color(brand_deep),
                        )
                        .padding([7, 10])
                        .width(Length::Fill)
                        .align_x(Alignment::Center)
                        .style(move |_| flat_surface(p.brand_mist, 8.0.into())),
                        row![
                            btn("复制会议号", Some(UiIcon::Copy), A::Copy(false), ready, BtnKind::Ghost, p),
                            btn("复制链接", Some(UiIcon::Copy), A::Copy(true), ready, BtnKind::Ghost, p),
                        ]
                        .spacing(6),
                        hairline_h(p),
                        row![
                            input_field("输入同事账号", &h.colleague, A::Colleague, ready, p),
                            btn(
                                "邀请",
                                None,
                                A::Invite(m.room_id.clone()),
                                ready && !h.colleague.trim().is_empty(),
                                BtnKind::Primary,
                                p,
                            ),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        row![
                            btn(
                                "停止邀请",
                                None,
                                A::Stop(m.room_id.clone()),
                                ready,
                                BtnKind::DangerSoft,
                                p,
                            ),
                            text("不影响已有群聊")
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(9),
                    p,
                ));
            } else {
                content = content
                    .push(
                        column![
                            text("发起会议邀请")
                                .size(12.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text("生成 12 位临时会议号与邀请链接（有效期 30 分钟），邀请同事即时协作。")
                                .size(11.5)
                                .line_height(1.45)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                            row![btn("发起新会议", Some(UiIcon::Plus), A::Create, ready, BtnKind::Primary, p)],
                        ]
                        .spacing(8),
                    )
                    .push(hairline_h(p));
            }

            content = content.push(
                column![
                    text("加入会议")
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    input_field("12 位会议号或会议链接", &h.code, A::Code, ready, p),
                    row![
                        btn(
                            "预览会议",
                            Some(UiIcon::Search),
                            A::Preview,
                            ready && !h.code.trim().is_empty(),
                            BtnKind::Soft,
                            p,
                        ),
                        text("加入后仅与邀请人加好友")
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(8),
            );

            let pending: Vec<&HubMeeting> = h
                .preview
                .iter()
                .chain(
                    h.invitations
                        .iter()
                        .filter(|i| !h.preview.as_ref().is_some_and(|m| m.room_id == i.room_id)),
                )
                .collect();
            for m in pending {
                content = content.push(elevated_card(
                    column![
                        row![
                            soft_pill(
                                m.project.as_deref().unwrap_or("会议邀请"),
                                p.brand_mist,
                                brand_deep,
                            ),
                            space::horizontal(),
                            text(&m.code).size(11.2).font(mono_font()).color(brand_deep),
                        ]
                        .align_y(Alignment::Center),
                        text(format!("邀请人：{}", m.host))
                            .size(12.8)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        row![
                            btn(
                                "同意并加好友",
                                Some(UiIcon::Check),
                                A::Decide(m.clone(), true),
                                ready,
                                BtnKind::Primary,
                                p,
                            ),
                            btn(
                                "拒绝",
                                None,
                                A::Decide(m.clone(), false),
                                ready,
                                BtnKind::Ghost,
                                p,
                            ),
                        ]
                        .spacing(6),
                    ]
                    .spacing(8),
                    p,
                ));
            }
        }
    }

    container(
        column![
            container(tab_row).padding(Padding::from([0, 10])),
            hairline_h(p),
            scrollable(content.width(Length::Fill)).height(Length::Fill),
        ]
        .height(Length::Fill),
    )
    .width(Length::Fixed(292.0))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
    .into()
}

pub(crate) fn page(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);

    if let Some(device) = &h.device {
        let selected_room = h.rooms.iter().find(|r| r.id == h.selected);
        let online_ok = h.status == "已连接";
        let badge_total =
            h.invitations.len() + h.friend_requests.len() + h.pending_inbox_count();
        let panel_label = if badge_total > 0 {
            format!("侧栏 ({badge_total})")
        } else {
            "侧栏".into()
        };

        // Clean full-canvas Pure-Paper × TIM header bar (embedded native page, zero modal chrome).
        let my_profile_btn = button(
            row![
                crate::views::hub_avatars::user_avatar(
                    h,
                    Some(&device.id),
                    &device.name,
                    26.0,
                    false,
                    p,
                ),
                leaf_dot(6.0, if online_ok { brand } else { rgba(p.ink_4) }),
                text(format!("{} · {}", device.name, h.status))
                    .size(11.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                text("换头像")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.brand_deep)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([4, 9])
        .style(flat_button(
            Color::TRANSPARENT,
            p.brand_mist,
            ink2,
            999.0.into(),
        ))
        .on_press_maybe((!h.confirming).then_some(Message::Hub(A::ToggleAvatarPicker)));

        let header = row![
            dock_icon(DockIcon::Hub, 22.0, brand),
            text("Hub")
                .size(15.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            my_profile_btn,
            text(&device.server)
                .size(11.0)
                .font(mono_font())
                .color(rgba(p.ink_4)),
            space::horizontal(),
            btn(
                panel_label,
                Some(UiIcon::RightPanel),
                A::TogglePanel,
                !h.confirming,
                if h.panel_open {
                    BtnKind::Soft
                } else {
                    BtnKind::Ghost
                },
                p,
            ),
            btn(
                "退出登录",
                None,
                A::ConfirmLogout,
                ready && !h.confirming,
                BtnKind::Ghost,
                p,
            ),
        ]
        .spacing(10)
        .padding(Padding::from([10, 18]))
        .align_y(Alignment::Center);

        let mut root_col = column![header, hairline_h(p)]
            .width(Length::Fill)
            .height(Length::Fill);

        if h.confirming {
            root_col = root_col.push(crate::views::hub_msg_menu::view_confirm_logout(ready, p));
        } else {
            let mut workspace = row![
                view_room_list(h, p),
                hairline_v(p),
                view_chat_stage(h, selected_room, p),
            ]
            .width(Length::Fill)
            .height(Length::Fill);
            if h.panel_open {
                workspace = workspace
                    .push(hairline_v(p))
                    .push(view_right_panel(h, selected_room, p));
            }
            root_col = root_col.push(workspace);
        }

        if let Some(banner) = status_banner(h, p) {
            root_col = root_col.push(hairline_h(p)).push(
                container(banner)
                    .padding([8, 18])
                    .width(Length::Fill),
            );
        }

        let base = container(root_col)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 0.0.into()));
        let mut layers = stack![base].width(Length::Fill).height(Length::Fill);
        if h.avatar_picker_open {
            layers = layers.push(crate::views::hub_avatars::view_avatar_picker_overlay(h, p));
        }
        if let Some(overlay) = crate::views::hub_overlays::view_active_overlay(h, p) {
            layers = layers.push(overlay);
        }
        if let Some(shot) = crate::views::hub_screenshot::view_screenshot_overlay(h, p) {
            layers = layers.push(shot);
        }
        if let Some(mp) = crate::views::hub_av::view_media_player_overlay(h, p) {
            layers = layers.push(mp);
        }
        if let Some(drv) = crate::views::hub_drive::view_room_drive_overlay(h, p) {
            layers = layers.push(drv);
        }
        layers.into()
    } else {
        let login_card = container(view_login(h, p))
            .padding(28)
            .max_width(440.0)
            .width(Length::Fill)
            .style(move |_| paper_shadow_style(p, 16.0, 8.0, 28.0));

        container(login_card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center(Length::Fill)
            .padding(24)
            .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
            .into()
    }
}
