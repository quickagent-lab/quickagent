//! Modular Phase 1 + Phase 2 Hub message overlays and inline strips:
//! - Full Phase 2 right-click menu (quick reactions, copy/image-copy, save as, zoom, translate,
//!   search, forward, multi-select, reply, pin/unpin, favorite, reminder, recall, local delete, AI)
//! - Multi-select bottom action bar (`逐条转发` / `合并转发` / `收藏` / `交给 AI 总结` / `本地删除`)
//! - Merged-forward card (`kind: "forward"`), pinned banner, due-reminder banner, reaction pills,
//!   inline translation card, reply quote pill, recalled row, and staged file strip.

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, HubForwardCardMeta, HubForwardMode, HubMail, Message},
    theme::*,
    views::{
        bold_font,
        hub::{hairline_h, paper_shadow_style},
        hub_emoji::{render_emoji_aware_single_line, truncate_graphemes},
        hub_media::{format_bytes, parse_attachment_meta, parse_live_file_meta, parse_sticker_payload},
        semibold_font,
    },
};
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Shadow, Vector,
    widget::{button, column, container, mouse_area, opaque, row, space, text},
};
use std::time::{SystemTime, UNIX_EPOCH};

const RECALL_WINDOW_MS: i64 = 120_000;
const QUICK_REACTIONS: &[&str] = &["👍", "✅", "👀", "😂", "❤️"];

pub(crate) fn can_recall_mail(h: &Hub, mail: &HubMail) -> bool {
    if mail.recalled_at.is_some() {
        return false;
    }
    let Some(dev) = &h.device else {
        return false;
    };
    if mail.from != dev.id {
        return false;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    now.saturating_sub(mail.created_at) <= RECALL_WINDOW_MS
}

pub(crate) fn parse_forward_card(mail: &HubMail) -> Option<HubForwardCardMeta> {
    if mail.kind != "forward" {
        return None;
    }
    serde_json::from_str::<HubForwardCardMeta>(&mail.text).ok()
}

pub(crate) fn summarize_mail_snippet(mail: &HubMail, max_graphemes: usize) -> String {
    if mail.recalled_at.is_some() {
        return "[已撤回一条消息]".into();
    }
    if let Some(inv) = crate::views::hub_nes_overlay::game_invite_snippet(mail, max_graphemes) {
        return inv;
    }
    if let Some(fwd) = parse_forward_card(mail) {
        return format!("[聊天记录] {}", truncate_graphemes(&fwd.title, max_graphemes));
    }
    if let Some(v) = crate::views::hub_av::parse_video_meta(mail) {
        return format!("[视频] {}", truncate_graphemes(&v.name, max_graphemes));
    }
    if let Some(a) = crate::views::hub_av::parse_audio_meta(mail) {
        return format!("[音频] {}", truncate_graphemes(&a.name, max_graphemes));
    }
    if let Some(voc) = crate::views::hub_av::parse_voice_meta(mail) {
        let s = ((voc.duration_ms + 500) / 1000).max(1);
        return format!("[语音] {s}\"");
    }
    if let Some((_, lbl)) = parse_sticker_payload(mail) {
        return format!("[表情] {lbl}");
    }
    if let Some(live) = parse_live_file_meta(mail) {
        return format!("[闪传] {}", truncate_graphemes(&live.name, max_graphemes));
    }
    if let Some(meta) = parse_attachment_meta(mail) {
        let tag = if mail.kind == "image" { "[图片]" } else { "[文件]" };
        return format!("{tag} {}", truncate_graphemes(&meta.name, max_graphemes));
    }
    truncate_graphemes(&mail.text, max_graphemes)
}

/// Floating Pure-Paper right-click context menu tailored to text / image / file / sticker / forward messages.
pub(crate) fn view_msg_context_menu(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if !h.open {
        return None;
    }
    let menu = h.msg_menu.as_ref()?;
    let mail = h.mails.iter().find(|m| m.seq == menu.seq)?;
    if mail.recalled_at.is_some() {
        return None;
    }

    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let coral = rgba(p.coral);
    let brand_deep = rgba(p.brand_deep);
    let seq = menu.seq;
    let is_image = mail.kind == "image" && parse_attachment_meta(mail).is_some();
    let is_file = mail.kind == "file" && parse_attachment_meta(mail).is_some();
    let is_voice_or_audio = matches!(mail.kind.as_str(), "voice" | "audio");
    let is_text_like = !is_image
        && !is_file
        && !matches!(
            mail.kind.as_str(),
            "sticker" | "file_live" | "forward" | "video" | "audio" | "voice"
        );
    let recallable = can_recall_mail(h, mail);
    let is_pinned = h
        .pins
        .get(&mail.room_id)
        .is_some_and(|list| list.iter().any(|pin| pin.seq == seq));

    let menu_item = |label: &'static str, icon: UiIcon, fg: Color, event: A| {
        button(
            row![
                ui_icon(icon, 13.0, fg),
                text(label)
                    .size(12.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding([6, 10])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, fg, 7.0.into()))
        .on_press(Message::Hub(event))
    };

    // Quick Emoji Reaction strip across the top of the context menu
    let mut react_row = row![].spacing(4).align_y(Alignment::Center);
    for &emo in QUICK_REACTIONS {
        react_row = react_row.push(
            button(render_emoji_aware_single_line(emo, 15.0, ink1))
                .padding([4, 7])
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.brand_mist,
                    ink1,
                    7.0.into(),
                ))
                .on_press(Message::Hub(A::ToggleReaction {
                    seq,
                    emoji: emo.to_owned(),
                })),
        );
    }

    let mut items = column![
        container(react_row).padding([2, 4]),
        hairline_h(p),
    ]
    .spacing(2)
    .width(Length::Fixed(218.0));

    if is_image {
        items = items
            .push(menu_item(
                "复制图片",
                UiIcon::Copy,
                ink1,
                A::CopyImageToClipboard(seq),
            ))
            .push(menu_item(
                "编辑标注",
                UiIcon::Plus,
                ink1,
                A::EditImageMsg(seq),
            ))
            .push(menu_item(
                "另存为…",
                UiIcon::Folder,
                ink1,
                A::SaveAttachmentAs(seq),
            ))
            .push(menu_item(
                "转存到本群云盘",
                UiIcon::CloudCheck,
                brand_deep,
                A::DriveSaveAttachment(seq),
            ));
    } else if is_file {
        items = items
            .push(menu_item(
                "打开文件所在位置",
                UiIcon::Folder,
                ink1,
                A::RevealAttachmentInOs(seq),
            ))
            .push(menu_item(
                "用系统应用打开",
                UiIcon::ArrowRight,
                ink1,
                A::OpenAttachmentExternal(seq),
            ))
            .push(menu_item(
                "另存为…",
                UiIcon::Download,
                ink1,
                A::SaveAttachmentAs(seq),
            ))
            .push(menu_item(
                "转存到本群云盘",
                UiIcon::CloudCheck,
                brand_deep,
                A::DriveSaveAttachment(seq),
            ));
    } else if let Some(live) = parse_live_file_meta(mail)
        && h.live_transfers
            .get(&live.offer_id)
            .and_then(|t| t.saved_path.as_ref())
            .is_some()
    {
        items = items.push(menu_item(
            "打开文件所在位置",
            UiIcon::Folder,
            ink1,
            A::RevealAttachmentInOs(seq),
        ));
    } else if is_voice_or_audio {
        items = items
            .push(menu_item(
                "播放 / 暂停",
                UiIcon::ArrowRight,
                ink1,
                A::ToggleVoicePlay(seq),
            ))
            .push(menu_item(
                "转文字（AI 语音识别）",
                UiIcon::Search,
                brand_deep,
                A::TranscribeVoice(seq),
            ))
            .push(menu_item(
                "转存到本群云盘",
                UiIcon::CloudCheck,
                ink1,
                A::DriveSaveAttachment(seq),
            ));
    } else if is_text_like {
        items = items
            .push(menu_item("复制消息内容", UiIcon::Copy, ink1, A::CopyMsg(seq)))
            .push(menu_item("放大阅读", UiIcon::Search, ink1, A::OpenZoomReader(seq)))
            .push(menu_item("AI 翻译", UiIcon::ArrowRight, ink1, A::TranslateMsg(seq)))
            .push(menu_item("搜一搜记录", UiIcon::Search, ink1, A::OpenSearch));
    }

    items = items
        .push(menu_item(
            "转发…",
            UiIcon::ArrowRight,
            ink1,
            A::OpenForwardPicker {
                seqs: vec![seq],
                mode: HubForwardMode::Individual,
            },
        ))
        .push(menu_item("多选", UiIcon::Check, ink1, A::EnterMultiSelect(seq)))
        .push(menu_item(
            "引用回复",
            UiIcon::ArrowRight,
            ink1,
            A::SetReplyTo(Some(seq)),
        ))
        .push(menu_item(
            if is_pinned { "取消置顶" } else { "置顶消息" },
            UiIcon::Plus,
            ink1,
            A::TogglePinMsg(seq),
        ))
        .push(menu_item("收藏", UiIcon::Plus, ink1, A::AddFavorite(seq)))
        .push(menu_item("设置提醒", UiIcon::Plus, ink1, A::OpenReminderPicker(seq)));

    if recallable {
        items = items.push(menu_item("撤回消息", UiIcon::Close, coral, A::RecallMsg(seq)));
    }

    let is_private_drive = h
        .rooms
        .iter()
        .find(|r| r.id == mail.room_id)
        .is_some_and(|r| r.is_personal_drive());
    let has_drive_media = matches!(
        mail.kind.as_str(),
        "image" | "file" | "video" | "audio" | "voice"
    );
    let (delete_label, delete_icon, delete_color) = if is_private_drive && has_drive_media {
        ("删除（同步删云盘）", UiIcon::Trash, coral)
    } else if is_private_drive {
        ("删除消息", UiIcon::Trash, coral)
    } else {
        ("本地删除", UiIcon::Close, rgba(p.ink_3))
    };

    items = items
        .push(menu_item(
            delete_label,
            delete_icon,
            delete_color,
            A::DeleteMsgLocal(seq),
        ))
        .push(hairline_h(p))
        .push(menu_item(
            "交给我的 AI（带上下文）",
            UiIcon::ArrowRight,
            brand_deep,
            A::HandToAi(seq),
        ))
        .push(menu_item(
            "收入任务收件箱",
            UiIcon::Plus,
            ink1,
            A::SaveMsgToInbox(seq),
        ));

    let popup_bg = if dark { p.bg_tint_solid } else { p.bg_paper };
    let popup_shadow = if dark { 0.44 } else { 0.14 };
    let popup = opaque(
        container(items)
            .padding(6)
            .style(move |_| container::Style {
                background: Some(popup_bg.into()),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 12.0.into(),
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.04, 0.08, 0.12, popup_shadow),
                    offset: Vector::new(0.0, 8.0),
                    blur_radius: 24.0,
                },
                ..Default::default()
            }),
    );

    let left = menu.anchor.x.max(12.0);
    let top = menu.anchor.y.clamp(12.0, 320.0);
    Some(
        mouse_area(
            container(popup)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    top,
                    right: 12.0,
                    bottom: 12.0,
                    left,
                }),
        )
        .on_press(Message::Hub(A::CloseMsgMenu))
        .on_right_press(Message::Hub(A::CloseMsgMenu))
        .into(),
    )
}

/// Pure-Paper merged chat-history card (`kind: "forward"`).
pub(crate) fn view_forward_card<'a>(
    h: &'a Hub,
    mail: &'a HubMail,
    own: bool,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let card = parse_forward_card(mail)?;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);

    let mut col = column![
        text(card.title)
            .size(13.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(4);

    for line in card.preview.iter().take(4) {
        let preview_text = format!("{}：{}", line.sender, line.summary);
        col = col.push(
            container(render_emoji_aware_single_line(&preview_text, 11.4, ink3))
                .max_width(270.0)
                .clip(true),
        );
    }

    col = col.push(hairline_h(p)).push(
        text(format!("聊天记录 · 共 {} 条", card.count))
            .size(10.5)
            .shaping(text::Shaping::Advanced)
            .color(ink4),
    );

    let bundle_id = card.bundle_id.clone();
    let seq = mail.seq;
    let selecting = h.selecting;
    let btn_el = button(col)
        .padding([10, 14])
        .width(Length::Fixed(300.0))
        .style(move |_, _| button::Style {
            background: Some(paper_shadow_style(p, 12.0, 2.0, 10.0).background.unwrap()),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 12.0.into(),
            },
            shadow: paper_shadow_style(p, 12.0, if own { 2.0 } else { 3.0 }, 10.0).shadow,
            text_color: ink1,
            ..Default::default()
        })
        .on_press(Message::Hub(if selecting {
            A::ToggleSelectMsg(seq)
        } else {
            A::OpenForwardBundle(bundle_id)
        }));

    Some(
        mouse_area(btn_el)
            .on_right_press(Message::Hub(A::OpenMsgMenu(seq)))
            .into(),
    )
}

/// Top pinned-message banner shown below room header when the room has pinned messages.
pub(crate) fn view_room_pins_bar<'a>(
    h: &'a Hub,
    room_id: &str,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let pins = h.pins.get(room_id)?;
    let latest = pins.first()?;
    let seq = latest.seq;
    let snippet = h
        .mails
        .iter()
        .find(|m| m.seq == seq)
        .map(|m| format!("{}：{}", m.sender, summarize_mail_snippet(m, 44)))
        .unwrap_or_else(|| format!("置顶消息 #{seq}"));
    let count_tag = if pins.len() > 1 {
        format!("置顶 ({})", pins.len())
    } else {
        "置顶".into()
    };

    Some(
        container(
            row![
                text(count_tag)
                    .size(11.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.brand_deep)),
                button(
                    container(render_emoji_aware_single_line(&snippet, 11.6, rgba(p.ink_2)))
                        .width(Length::Fill)
                        .clip(true),
                )
                .width(Length::Fill)
                .padding([2, 6])
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.brand_mist,
                    rgba(p.ink_2),
                    6.0.into(),
                ))
                .on_press(Message::Hub(A::JumpToMsg(seq))),
                button(
                    text("取消置顶")
                        .size(10.8)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.ink_3)),
                )
                .padding([2, 7])
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.bg_tint_solid,
                    rgba(p.ink_3),
                    6.0.into(),
                ))
                .on_press(Message::Hub(A::TogglePinMsg(seq))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([6, 20])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into(),
    )
}

/// Top alert strip for due local reminders.
pub(crate) fn view_due_reminder_bar<'a>(h: &'a Hub, p: Palette) -> Option<Element<'a, Message>> {
    let rem = h.due_reminders.first()?;
    let id = rem.id.clone();
    let seq = rem.seq;
    Some(
        container(
            row![
                text("提醒到期")
                    .size(11.2)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.coral)),
                button(
                    container(render_emoji_aware_single_line(&rem.label, 11.8, rgba(p.ink_1)))
                        .width(Length::Fill)
                        .clip(true),
                )
                .width(Length::Fill)
                .padding([2, 6])
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.bg_paper,
                    rgba(p.ink_1),
                    6.0.into(),
                ))
                .on_press(Message::Hub(A::JumpToMsg(seq))),
                button(
                    text("知道了")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.brand_deep)),
                )
                .padding([3, 8])
                .style(flat_button(
                    p.bg_paper,
                    p.brand_mist,
                    rgba(p.brand_deep),
                    6.0.into(),
                ))
                .on_press(Message::Hub(A::DismissReminder(id))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([7, 20])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.brand_mist, 0.0.into()))
        .into(),
    )
}

/// Compact clickable reaction chips displayed below a message bubble.
pub(crate) fn view_reaction_pills<'a>(
    h: &'a Hub,
    room_id: &str,
    seq: i64,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let mut rrow = row![].spacing(4).align_y(Alignment::Center);
    let mut any = false;
    for r in &h.reactions {
        if r.room_id != room_id || r.seq != seq || r.count == 0 {
            continue;
        }
        any = true;
        let bg = if r.mine { p.brand_mist } else { p.bg_tint_solid };
        let fg = if r.mine { rgba(p.brand_deep) } else { rgba(p.ink_2) };
        rrow = rrow.push(
            button(
                row![
                    render_emoji_aware_single_line(&r.emoji, 12.0, fg),
                    text(r.count.to_string())
                        .size(10.8)
                        .font(semibold_font())
                        .color(fg),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
            )
            .padding([2, 7])
            .style(flat_button(bg, p.brand_soft, fg, 999.0.into()))
            .on_press(Message::Hub(A::ToggleReaction {
                seq,
                emoji: r.emoji.clone(),
            })),
        );
    }
    any.then(|| rrow.into())
}

/// Inline collapsible translation card under a message bubble.
pub(crate) fn view_translation_card<'a>(
    h: &'a Hub,
    seq: i64,
    p: Palette,
) -> Option<Element<'a, Message>> {
    if h.hidden_translations.contains(&seq) {
        return None;
    }
    let translated = h.translations.get(&seq)?;
    Some(
        container(
            column![
                row![
                    text("AI 译文")
                        .size(10.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.brand_deep)),
                    space::horizontal(),
                    button(
                        text("收起")
                            .size(10.4)
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.ink_3)),
                    )
                    .padding([1, 5])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_paper,
                        rgba(p.ink_3),
                        4.0.into(),
                    ))
                    .on_press(Message::Hub(A::HideTranslation(seq))),
                ]
                .align_y(Alignment::Center),
                text(translated)
                    .size(12.2)
                    .line_height(1.5)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_2)),
            ]
            .spacing(4),
        )
        .padding([7, 11])
        .max_width(480.0)
        .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()))
        .into(),
    )
}

/// Bottom Pure-Paper batch toolbar shown in place of the composer during multi-select mode.
pub(crate) fn view_multiselect_bar<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let n = h.selected_seqs.len();
    let seqs: Vec<i64> = h.selected_seqs.iter().copied().collect();
    let enabled = n > 0 && !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let act = |label: &'static str, event: A, primary: bool, danger: bool| {
        let (bg, hover, fg) = if !enabled {
            (p.bg_tint_solid, p.bg_tint_solid, rgba(p.ink_4))
        } else if primary {
            (brand, brand_deep, p.brand_ink)
        } else if danger {
            (p.coral_soft, p.coral_soft, rgba(p.coral))
        } else {
            (p.bg_tint_solid, p.brand_mist, ink1)
        };
        button(
            text(label)
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(fg),
        )
        .padding([7, 12])
        .style(flat_button(bg, hover, fg, 8.0.into()))
        .on_press_maybe(enabled.then_some(Message::Hub(event)))
    };

    container(
        row![
            text(format!("已选 {n} 条"))
                .size(12.6)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
            act(
                "逐条转发",
                A::OpenForwardPicker {
                    seqs: seqs.clone(),
                    mode: HubForwardMode::Individual,
                },
                false,
                false,
            ),
            act(
                "合并转发（打包）",
                A::OpenForwardPicker {
                    seqs: seqs.clone(),
                    mode: HubForwardMode::Merged,
                },
                true,
                false,
            ),
            act("生成长截图", A::GenerateLongShot(seqs), false, false),
            act("收藏", A::MultiSelectFavorite, false, false),
            act("交给 AI 总结", A::MultiSelectHandToAi, false, false),
            act("本地删除", A::MultiSelectDelete, false, true),
            space::horizontal(),
            button(
                text("取消多选")
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([7, 12])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_solid,
                ink3,
                8.0.into(),
            ))
            .on_press(Message::Hub(A::ExitMultiSelect)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([12, 20])
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
    .into()
}

/// Compact clickable quote strip rendered inside a bubble when `reply_to_seq` is present.
pub(crate) fn view_reply_quote_pill<'a>(
    h: &'a Hub,
    reply_seq: i64,
    own: bool,
    p: Palette,
) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.25;
    let bar_color = rgba(p.brand);
    let label_color = rgba(p.ink_3);
    let bg = if own {
        if dark {
            Color::from_rgba(1.0, 1.0, 1.0, 0.06)
        } else {
            Color::from_rgba(0.08, 0.25, 0.18, 0.06)
        }
    } else if dark {
        Color::from_rgba(1.0, 1.0, 1.0, 0.05)
    } else {
        p.bg_tint_solid
    };

    let (author, snippet) = if let Some(target) = h.mails.iter().find(|m| m.seq == reply_seq) {
        (target.sender.clone(), summarize_mail_snippet(target, 32))
    } else {
        ("原消息".into(), "已不可见或尚未加载".into())
    };

    let content = row![
        container(space())
            .width(Length::Fixed(2.5))
            .height(Length::Fixed(18.0))
            .style(move |_| flat_surface(bar_color, 2.0.into())),
        text(format!("{author}："))
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_2)),
        container(render_emoji_aware_single_line(&snippet, 11.0, label_color))
            .clip(true)
            .max_width(340.0),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    button(content)
        .padding([4, 8])
        .style(flat_button(bg, p.brand_mist, label_color, 7.0.into()))
        .on_press(Message::Hub(A::JumpToMsg(reply_seq)))
        .into()
}

/// Centered gray notice row for a recalled message (with "重新编辑" for sender's own recalled text).
pub(crate) fn view_recalled_row<'a>(
    h: &'a Hub,
    mail: &'a HubMail,
    own: bool,
    p: Palette,
) -> Element<'a, Message> {
    let label = if own {
        "你撤回了一条消息".to_owned()
    } else {
        format!("「{}」撤回了一条消息", mail.sender)
    };
    let mut inner = row![
        text(label)
            .size(11.5)
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_4)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if own && h.recalled_texts.contains_key(&mail.seq) {
        inner = inner.push(
            button(
                text("重新编辑")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.brand_deep)),
            )
            .padding([2, 6])
            .style(flat_button(
                Color::TRANSPARENT,
                p.brand_mist,
                rgba(p.brand_deep),
                6.0.into(),
            ))
            .on_press(Message::Hub(A::ReEditRecalled(mail.seq))),
        );
    }

    container(inner)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .padding([2, 0])
        .into()
}

/// Reply target banner shown above the Hub composer.
pub(crate) fn view_composer_reply_bar<'a>(
    h: &'a Hub,
    room_id: &str,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let reply_seq = *h.reply_to.get(room_id)?;
    let target = h.mails.iter().find(|m| m.seq == reply_seq)?;
    let snippet = summarize_mail_snippet(target, 42);
    let brand_deep = rgba(p.brand_deep);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    Some(
        container(
            row![
                container(space())
                    .width(Length::Fixed(3.0))
                    .height(Length::Fixed(18.0))
                    .style(move |_| flat_surface(rgba(p.brand), 2.0.into())),
                text(format!("回复 {}", target.sender))
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                container(render_emoji_aware_single_line(&snippet, 11.5, ink2))
                    .width(Length::Fill)
                    .clip(true),
                button(
                    text("取消")
                        .size(11.2)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .padding([3, 7])
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.bg_tint_solid,
                    ink3,
                    6.0.into(),
                ))
                .on_press(Message::Hub(A::SetReplyTo(None))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([6, 20])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()))
        .into(),
    )
}

/// Drop-zone highlight rendered directly INSIDE the bottom Hub composer box
/// (overlaid inside the input box itself — zero layout shift, not over the top message list).
pub(crate) fn view_composer_drop_overlay<'a>(
    room: &'a crate::state::HubRoom,
    p: Palette,
) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.25;
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let ink3 = rgba(p.ink_3);
    let is_private_drive = room.is_personal_drive();

    let title = if is_private_drive {
        "松开鼠标添加到待发送区，按 Enter 或点「发送」上传到私密云盘"
    } else {
        "松开鼠标添加到待发送区，按 Enter 或点「发送」发出"
    };
    let subtitle = if is_private_drive {
        "支持大文件 8 MiB 分片断点续传与秒传"
    } else {
        "支持图片 / 视频 / 音频 / 任意文件"
    };

    let fill_bg = if dark {
        Color::from_rgba(0.11, 0.19, 0.16, 0.92)
    } else {
        Color::from_rgba(0.92, 0.98, 0.95, 0.94)
    };

    container(
        container(
            row![
                container(ui_icon(UiIcon::CloudCheck, 18.0, brand))
                    .width(Length::Fixed(34.0))
                    .height(Length::Fixed(34.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.brand_mist, 999.0.into())),
                column![
                    text(title)
                        .size(12.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                    text(subtitle)
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(2),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: Some(fill_bg.into()),
            border: Border {
                color: brand,
                width: 1.8,
                radius: 10.0.into(),
            },
            ..Default::default()
        }),
    )
    .padding(Padding::from([8, 14]))
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Shared colorful file-type icon used consistently across staged chips, in-chat uploading
/// progress bubbles, and completed chat file cards.
pub(crate) fn hub_file_type_icon<'a>(name: &str, size: f32) -> Element<'a, Message> {
    let ext = name
        .rsplit('.')
        .next()
        .filter(|e| *e != name)
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    let icon_el: Element<'a, Message> = match ext.as_str() {
        "ppt" | "pptx" | "odp" => crate::icons::material_studio_icon("ppt", size),
        "doc" | "docx" | "odt" | "rtf" => crate::icons::material_studio_icon("word", size),
        "xls" | "xlsx" | "csv" | "ods" => crate::icons::material_studio_icon("excel", size),
        "pdf" => crate::icons::material_studio_icon("pdf", size),
        "md" | "markdown" | "mdx" => crate::icons::material_studio_icon("markdown", size),
        "qdesign" | "svg" => crate::icons::material_studio_icon("design", size),
        "glb" | "gltf" | "obj" | "stl" | "fbx" => {
            crate::icons::material_studio_icon("studio3d", size)
        }
        "dcm" | "dicom" | "nii" => crate::icons::material_studio_icon("medical", size),
        "sql" | "db" | "sqlite" | "sqlite3" => {
            crate::icons::material_studio_icon("database", size)
        }
        "nes" | "gba" | "gb" | "gbc" => crate::icons::material_studio_icon("nes", size),
        _ => crate::icons::material_file_icon(name, (size * 0.88).round()),
    };

    container(icon_el)
        .width(Length::Fixed(size + 2.0))
        .height(Length::Fixed(size + 2.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

/// Reuse QuickAgent's own 2.5D clay Studio icons for Office/Design/3D/Medical/DB/NES files,
/// live thumbnails for images, and Material file icons for all other formats.
fn staged_file_type_tile<'a>(
    item: &'a crate::state::HubStagedFile,
    p: Palette,
) -> Element<'a, Message> {
    if item.is_image {
        return container(
            iced::widget::image(iced::widget::image::Handle::from_path(&item.path))
                .width(Length::Fixed(34.0))
                .height(Length::Fixed(34.0))
                .content_fit(iced::ContentFit::Cover),
        )
        .clip(true)
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()))
        .into();
    }

    hub_file_type_icon(&item.name, 32.0)
}

/// Inline staged file cards displayed directly inside the Hub composer input area
/// (WeChat / TIM desktop style — press Enter or click the bottom-right 发送 button to send).
pub(crate) fn view_staged_files_bar<'a>(h: &'a Hub, p: Palette) -> Option<Element<'a, Message>> {
    if h.staged_files.is_empty() {
        return None;
    }
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let dark = p.bg_paper.r < 0.25;
    let ready = !h.busy && !h.uploading;

    let is_private_drive = h
        .rooms
        .iter()
        .find(|r| r.id == h.selected)
        .is_some_and(|r| r.is_personal_drive());
    let mut chips = row![].spacing(8).align_y(Alignment::Center);
    for (idx, item) in h.staged_files.iter().take(8).enumerate() {
        let size_line = if item.size > 20 * 1024 * 1024 && !is_private_drive {
            format!("{} · 闪传", format_bytes(item.size))
        } else {
            format_bytes(item.size)
        };

        let inner = row![
            staged_file_type_tile(item, p),
            column![
                text(truncate_graphemes(&item.name, 22))
                    .size(12.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(size_line)
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(if item.size > 20 * 1024 * 1024 {
                        brand_deep
                    } else {
                        ink3
                    }),
            ]
            .spacing(2),
            button(
                text("×")
                    .size(13.0)
                    .font(semibold_font())
                    .color(ink3),
            )
            .padding([2, 6])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_solid,
                ink1,
                5.0.into(),
            ))
            .on_press(Message::Hub(A::RemoveStagedFile(idx))),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let card_bg = if dark {
            p.bg_tint_solid
        } else {
            p.bg_tint_hover
        };
        chips = chips.push(
            container(inner)
                .padding([6, 10])
                .style(move |_| container::Style {
                    background: Some(card_bg.into()),
                    border: Border {
                        color: if item.is_video {
                            Color::from_rgba(brand.r, brand.g, brand.b, 0.45)
                        } else {
                            Color::from_rgba(ink3.r, ink3.g, ink3.b, 0.16)
                        },
                        width: 1.0,
                        radius: 10.0.into(),
                    },
                    ..Default::default()
                }),
        );
    }
    if h.staged_files.len() > 8 {
        chips = chips.push(
            text(format!("+{} 项", h.staged_files.len() - 8))
                .size(11.0)
                .color(ink3),
        );
    }

    let mut strip = row![
        iced::widget::scrollable(chips)
            .direction(iced::widget::scrollable::Direction::Horizontal(
                iced::widget::scrollable::Scrollbar::new()
                    .width(3)
                    .scroller_width(3),
            ))
            .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if h.staged_files.len() > 1 {
        strip = strip.push(
            button(
                text("清空")
                    .size(11.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([4, 8])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                ink1,
                6.0.into(),
            ))
            .on_press_maybe(ready.then_some(Message::Hub(A::ClearStagedFiles))),
        );
    }

    Some(
        container(strip)
            .padding(Padding {
                top: 4.0,
                right: 0.0,
                bottom: 2.0,
                left: 0.0,
            })
            .width(Length::Fill)
            .into(),
    )
}

/// Circular multi-select toggle checkbox rendered to the left of a message row.
pub(crate) fn view_select_checkbox<'a>(h: &'a Hub, seq: i64, p: Palette) -> Element<'a, Message> {
    let checked = h.selected_seqs.contains(&seq);
    let brand = rgba(p.brand);
    button(
        container(
            text(if checked { "✓" } else { "" })
                .size(10.5)
                .font(bold_font())
                .color(Color::WHITE),
        )
        .width(Length::Fixed(18.0))
        .height(Length::Fixed(18.0))
        .center(Length::Fixed(18.0))
        .style(move |_| container::Style {
            background: Some(if checked { brand } else { Color::TRANSPARENT }.into()),
            border: Border {
                color: if checked { brand } else { rgba(p.ink_4) },
                width: 1.5,
                radius: 999.0.into(),
            },
            ..Default::default()
        }),
    )
    .padding([4, 2])
    .style(flat_button(
        Color::TRANSPARENT,
        Color::TRANSPARENT,
        Color::WHITE,
        999.0.into(),
    ))
    .on_press(Message::Hub(A::ToggleSelectMsg(seq)))
    .into()
}

/// Numeric unread count badge pill for the left room rail (respects muted styling).
pub(crate) fn view_unread_badge<'a>(count: usize, muted: bool, p: Palette) -> Element<'a, Message> {
    let label = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let bg = if muted { rgba(p.ink_4) } else { rgba(p.brand) };
    container(
        text(label)
            .size(10.0)
            .font(bold_font())
            .color(Color::WHITE),
    )
    .padding([1, 6])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

/// Centered Pure-Paper logout confirmation view.
pub(crate) fn view_confirm_logout<'a>(ready: bool, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);
    container(
        container(
            column![
                row![
                    crate::widgets::leaf_dot(8.0, coral),
                    text("确认退出 Hub 登录？")
                        .size(15.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                text("仅退出本机当前登录，未发送的 Hub 草稿将被清除；服务器记录和其他设备不受影响。")
                    .size(12.8)
                    .line_height(1.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                row![
                    space::horizontal(),
                    button(
                        text("取消")
                            .size(12.2)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([6, 12])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_solid,
                        ink3,
                        8.0.into(),
                    ))
                    .on_press_maybe(ready.then_some(Message::Hub(A::CancelLogout))),
                    button(
                        text("确认退出")
                            .size(12.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(Color::WHITE),
                    )
                    .padding([6, 14])
                    .style(flat_button(coral, coral, Color::WHITE, 8.0.into()))
                    .on_press_maybe(ready.then_some(Message::Hub(A::Logout))),
                ]
                .spacing(8),
            ]
            .spacing(14),
        )
        .padding(24)
        .max_width(420.0)
        .style(move |_| paper_shadow_style(p, 14.0, 6.0, 22.0)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}
