//! Phase 2 Hub modal overlays (Pure-Paper × TIM borderless shadow surfaces):
//! - Forward target picker (`逐条转发` vs `合并转发` with mode toggle, multi-select targets & optional note)
//! - Merged forward bundle reader modal (`kind: "forward"` timeline detail)
//! - Zoom reader modal (`放大阅读` with A-/A+ and copy)
//! - Reminder picker modal (`15 分钟 / 1 小时 / 明天 09:00`)
//! - Full-text search & categorized media wall modal (`全部 / 图片 / 文件 / 链接 / 代码`)
//! - Personal favorites modal (`收藏夹`)

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{
        HubAction as A, HubForwardMode, HubMail, HubRoom, HubRoomMenuConfirm, HubSearchTab,
        HubShareMode, Message,
    },
    theme::*,
    views::{
        bold_font,
        hub::{hairline_h, paper_shadow_style},
        hub_emoji::{
            render_emoji_aware_single_line, render_selectable_emoji_text, truncate_graphemes,
        },
        hub_media::format_bytes,
        hub_msg_menu::summarize_mail_snippet,
        semibold_font, ui_font,
    },
};
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Shadow, Vector,
    widget::{button, column, container, mouse_area, opaque, row, scrollable, space, text, text_input},
};

fn overlay_shell<'a>(
    title: impl Into<String>,
    subtitle: Option<String>,
    close_action: A,
    body: Element<'a, Message>,
    max_w: f32,
    max_h: f32,
    p: Palette,
) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let scrim = Color::from_rgba(0.03, 0.06, 0.09, if dark { 0.62 } else { 0.26 });

    let mut header = row![
        text(title.into())
            .size(15.0)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(sub) = subtitle {
        header = header.push(
            text(sub)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    header = header.push(space::horizontal()).push(
        button(ui_icon(UiIcon::Close, 14.0, ink3))
            .padding([5, 7])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_solid,
                ink3,
                7.0.into(),
            ))
            .on_press(Message::Hub(close_action.clone())),
    );

    let card = opaque(
        container(
            column![
                container(header).padding([12, 18]),
                hairline_h(p),
                container(body)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding([12, 18]),
            ]
            .height(Length::Fill),
        )
        .max_width(max_w)
        .max_height(max_h)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| paper_shadow_style(p, 16.0, 10.0, 32.0)),
    );

    mouse_area(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(28)
            .center(Length::Fill)
            .style(move |_| flat_surface(scrim, 0.0.into())),
    )
    .on_press(Message::Hub(close_action))
    .into()
}

fn pill_btn<'a>(
    label: impl Into<String>,
    active: bool,
    event: A,
    p: Palette,
) -> Element<'a, Message> {
    let (bg, hover, fg) = if active {
        (rgba(p.brand), rgba(p.brand_deep), p.brand_ink)
    } else {
        (p.bg_tint_solid, p.brand_mist, rgba(p.ink_2))
    };
    button(
        text(label.into())
            .size(11.6)
            .font(if active { semibold_font() } else { ui_font() })
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([5, 11])
    .style(flat_button(bg, hover, fg, 8.0.into()))
    .on_press(Message::Hub(event))
    .into()
}

/// Active Phase 2 modal overlay (if any) rendered above the Hub page.
pub(crate) fn view_active_overlay(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if !h.open {
        return None;
    }
    if h.forward_draft.is_some() {
        return Some(view_forward_picker(h, p));
    }
    if h.forward_reader.is_some() {
        return Some(view_forward_reader(h, p));
    }
    if h.zoom_seq.is_some() {
        return Some(view_zoom_reader(h, p));
    }
    if h.reminder_seq.is_some() {
        return Some(view_reminder_picker(h, p));
    }
    if h.search_open {
        return Some(view_search_modal(h, p));
    }
    if h.favorites_open {
        return Some(view_favorites_modal(h, p));
    }
    None
}

fn view_forward_picker(h: &Hub, p: Palette) -> Element<'_, Message> {
    let draft = h.forward_draft.as_ref().unwrap();
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let count = draft.seqs.len();
    let is_merged = draft.mode == HubForwardMode::Merged;

    let mode_row = row![
        pill_btn(
            format!("逐条转发（共 {count} 条）"),
            !is_merged,
            A::ForwardSetMode(HubForwardMode::Individual),
            p,
        ),
        pill_btn(
            "合并转发（打包为 1 条聊天记录）",
            is_merged,
            A::ForwardSetMode(HubForwardMode::Merged),
            p,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let search_box = container(
        text_input("搜索目标好友或群聊…", &draft.query)
            .size(12.2)
            .padding([7, 10])
            .style(borderless_input(p))
            .on_input(|s| Message::Hub(A::ForwardSearch(s))),
    )
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let q = draft.query.trim().to_lowercase();
    let mut room_list = column![].spacing(4);
    for r in &h.rooms {
        if !q.is_empty() && !r.name.to_lowercase().contains(&q) {
            continue;
        }
        let picked = draft.selected_targets.iter().any(|id| id == &r.id);
        let check = container(
            text(if picked { "✓" } else { "" })
                .size(11.0)
                .font(bold_font())
                .color(Color::WHITE),
        )
        .width(Length::Fixed(18.0))
        .height(Length::Fixed(18.0))
        .center(Length::Fixed(18.0))
        .style(move |_| container::Style {
            background: Some(if picked { brand } else { Color::TRANSPARENT }.into()),
            border: Border {
                color: if picked { brand } else { rgba(p.ink_4) },
                width: 1.5,
                radius: 999.0.into(),
            },
            ..Default::default()
        });

        let kind_tag = if r.kind == "meeting" { "群聊" } else { "好友" };
        room_list = room_list.push(
            button(
                row![
                    check,
                    crate::views::hub_avatars::user_avatar(
                        h,
                        r.peer_id.as_deref(),
                        &r.name,
                        28.0,
                        r.kind == "meeting",
                        p,
                    ),
                    text(&r.name)
                        .size(12.8)
                        .font(if picked { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text(kind_tag)
                        .size(10.8)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(9)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(flat_button(
                if picked { p.brand_mist } else { Color::TRANSPARENT },
                p.bg_tint_solid,
                ink1,
                9.0.into(),
            ))
            .on_press(Message::Hub(A::ForwardToggleTarget(r.id.clone()))),
        );
    }

    let note_box = container(
        text_input("给对方附言（选填，例如：看下这段排查记录）…", &draft.note)
            .size(12.2)
            .padding([7, 10])
            .style(borderless_input(p))
            .on_input(|s| Message::Hub(A::ForwardNote(s))),
    )
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let target_n = draft.selected_targets.len();
    let can_submit = !h.busy && target_n > 0;
    let footer = row![
        text(format!("已选 {target_n} 个会话"))
            .size(11.6)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(brand_deep),
        space::horizontal(),
        button(
            text("取消")
                .size(12.0)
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
        .on_press(Message::Hub(A::CloseForwardPicker)),
        button(
            text(if target_n > 0 {
                format!("发送 ({target_n})")
            } else {
                "发送".into()
            })
            .size(12.2)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(p.brand_ink),
        )
        .padding([6, 16])
        .style(flat_button(
            if can_submit { brand } else { p.bg_tint_solid },
            brand_deep,
            if can_submit { p.brand_ink } else { ink3 },
            8.0.into(),
        ))
        .on_press_maybe(can_submit.then_some(Message::Hub(A::SubmitForward))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let body = column![
        mode_row,
        search_box,
        scrollable(room_list).height(Length::Fill),
        note_box,
        footer,
    ]
    .spacing(10)
    .height(Length::Fill);

    overlay_shell(
        "转发消息",
        Some(if is_merged {
            "合并打包为 1 条聊天记录卡片".into()
        } else {
            format!("逐条依次发送 {count} 条独立消息")
        }),
        A::CloseForwardPicker,
        body.into(),
        520.0,
        580.0,
        p,
    )
}

fn view_forward_reader(h: &Hub, p: Palette) -> Element<'_, Message> {
    let bundle = h.forward_reader.as_ref().unwrap();
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let mut list = column![].spacing(12).padding([4, 2]);
    for item in &bundle.items {
        let preview_el: Element<'_, Message> = match item.kind.as_str() {
            "image" => {
                let name = serde_json::from_str::<serde_json::Value>(&item.text)
                    .ok()
                    .and_then(|v| v["name"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| "图片".into());
                let att_id = serde_json::from_str::<serde_json::Value>(&item.text)
                    .ok()
                    .and_then(|v| v["id"].as_str().map(str::to_owned));
                if let Some(id) = att_id {
                    let cached = h.media_cache.get(&id).cloned();
                    if let Some(path) = cached {
                        button(
                            iced::widget::image(iced::widget::image::Handle::from_path(&path))
                                .width(Length::Fixed(220.0))
                                .height(Length::Fixed(160.0))
                                .content_fit(iced::ContentFit::Contain),
                        )
                        .padding(0)
                        .style(flat_button(
                            Color::TRANSPARENT,
                            Color::TRANSPARENT,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::Hub(A::PreviewImage { title: name, path }))
                        .into()
                    } else {
                        button(
                            text(format!("[点击加载图片] {name}"))
                                .size(12.2)
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.brand_deep)),
                        )
                        .padding([6, 10])
                        .style(flat_button(
                            p.brand_mist,
                            p.brand_soft,
                            rgba(p.brand_deep),
                            8.0.into(),
                        ))
                        .on_press(Message::Hub(A::FetchAttachment {
                            id,
                            name,
                            open_after: false,
                        }))
                        .into()
                    }
                } else {
                    text(format!("[图片] {name}")).size(12.5).color(ink2).into()
                }
            }
            "file" => {
                let parsed = serde_json::from_str::<serde_json::Value>(&item.text).ok();
                let name = parsed
                    .as_ref()
                    .and_then(|v| v["name"].as_str())
                    .unwrap_or("文件")
                    .to_owned();
                let size = parsed
                    .as_ref()
                    .and_then(|v| v["size"].as_u64())
                    .unwrap_or(0);
                let id = parsed
                    .as_ref()
                    .and_then(|v| v["id"].as_str())
                    .map(str::to_owned);
                let lbl = format!("[文件] {name} · {}", format_bytes(size));
                if let Some(id) = id {
                    button(
                        text(lbl)
                            .size(12.2)
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.brand_deep)),
                    )
                    .padding([6, 10])
                    .style(flat_button(
                        p.bg_tint_solid,
                        p.brand_mist,
                        rgba(p.brand_deep),
                        8.0.into(),
                    ))
                    .on_press(Message::Hub(A::FetchAttachment {
                        id,
                        name,
                        open_after: true,
                    }))
                    .into()
                } else {
                    text(lbl).size(12.2).color(ink2).into()
                }
            }
            "forward" => {
                let parsed = serde_json::from_str::<serde_json::Value>(&item.text).ok();
                let title = parsed
                    .as_ref()
                    .and_then(|v| v["title"].as_str())
                    .unwrap_or("嵌套聊天记录")
                    .to_owned();
                let bid = parsed
                    .as_ref()
                    .and_then(|v| v["bundle_id"].as_str())
                    .map(str::to_owned);
                if let Some(bid) = bid {
                    button(
                        text(format!("[聊天记录] {title} →"))
                            .size(12.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.brand_deep)),
                    )
                    .padding([6, 10])
                    .style(flat_button(
                        p.brand_mist,
                        p.brand_soft,
                        rgba(p.brand_deep),
                        8.0.into(),
                    ))
                    .on_press(Message::Hub(A::OpenForwardBundle(bid)))
                    .into()
                } else {
                    text(format!("[聊天记录] {title}")).size(12.2).color(ink2).into()
                }
            }
            "sticker" => {
                let label = serde_json::from_str::<serde_json::Value>(&item.text)
                    .ok()
                    .and_then(|v| v["label"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| "表情".into());
                text(format!("[表情] {label}")).size(12.5).color(ink2).into()
            }
            _ => render_selectable_emoji_text(&item.text, 13.0, 1.55, 480.0, ink1, p.brand_soft),
        };

        let sender_id = if item.sender_id.is_empty() {
            None
        } else {
            Some(item.sender_id.as_str())
        };
        list = list.push(
            row![
                crate::views::hub_avatars::user_avatar(h, sender_id, &item.sender, 28.0, false, p),
                column![
                    text(&item.sender)
                        .size(11.6)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    preview_el,
                ]
                .spacing(4)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Start),
        );
    }

    if bundle.items.is_empty() {
        list = list.push(
            text("暂无记录内容")
                .size(12.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    overlay_shell(
        &bundle.title,
        Some(format!("共 {} 条聊天记录", bundle.items.len())),
        A::CloseForwardReader,
        scrollable(list).height(Length::Fill).into(),
        600.0,
        640.0,
        p,
    )
}

fn view_zoom_reader(h: &Hub, p: Palette) -> Element<'_, Message> {
    let seq = h.zoom_seq.unwrap();
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let mail = h.mails.iter().find(|m| m.seq == seq);
    let content = mail.map(|m| m.text.as_str()).unwrap_or("");
    let sender = mail.map(|m| m.sender.as_str()).unwrap_or("消息");
    let size = h.zoom_font_size.clamp(14.0, 32.0);

    let controls = row![
        pill_btn("A-", false, A::ZoomFontDelta(-2.0), p),
        text(format!("{} px", size.round() as i32))
            .size(11.5)
            .color(ink3),
        pill_btn("A+", false, A::ZoomFontDelta(2.0), p),
        space::horizontal(),
        pill_btn("复制全文", true, A::CopyMsg(seq), p),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let body = column![
        controls,
        hairline_h(p),
        scrollable(
            container(render_selectable_emoji_text(
                content,
                size,
                1.65,
                680.0,
                ink1,
                p.brand_soft,
            ))
            .padding([8, 4])
            .width(Length::Fill),
        )
        .height(Length::Fill),
    ]
    .spacing(10)
    .height(Length::Fill);

    overlay_shell(
        format!("放大阅读 · {sender}"),
        Some("支持直接鼠标划选局部复制".into()),
        A::CloseZoomReader,
        body.into(),
        760.0,
        620.0,
        p,
    )
}

fn view_reminder_picker(h: &Hub, p: Palette) -> Element<'_, Message> {
    let seq = h.reminder_seq.unwrap();
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let snippet = h
        .mails
        .iter()
        .find(|m| m.seq == seq)
        .map(|m| summarize_mail_snippet(m, 36))
        .unwrap_or_else(|| "聊天消息".into());

    let preset_row = row![
        pill_btn(
            "15 分钟后",
            false,
            A::CreateReminder {
                seq,
                minutes: 15,
                label: snippet.clone(),
            },
            p,
        ),
        pill_btn(
            "1 小时后",
            false,
            A::CreateReminder {
                seq,
                minutes: 60,
                label: snippet.clone(),
            },
            p,
        ),
        pill_btn(
            "3 小时后",
            false,
            A::CreateReminder {
                seq,
                minutes: 180,
                label: snippet.clone(),
            },
            p,
        ),
        pill_btn(
            "明天此时",
            false,
            A::CreateReminder {
                seq,
                minutes: 1440,
                label: snippet.clone(),
            },
            p,
        ),
    ]
    .spacing(8);

    let mut active_list = column![].spacing(6);
    for r in h.reminders.iter().filter(|r| !r.fired) {
        active_list = active_list.push(
            row![
                text(&r.label)
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                button(
                    text("删除")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.coral)),
                )
                .padding([3, 7])
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.bg_tint_solid,
                    rgba(p.coral),
                    6.0.into(),
                ))
                .on_press(Message::Hub(A::DismissReminder(r.id.clone()))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    let body = column![
        container(render_emoji_aware_single_line(&snippet, 12.2, ink1))
            .padding([8, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        text("选择提醒时间")
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        preset_row,
        hairline_h(p),
        text(format!(
            "待触发提醒 ({})",
            h.reminders.iter().filter(|r| !r.fired).count()
        ))
        .size(12.0)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(ink3),
        scrollable(active_list).height(Length::Fill),
    ]
    .spacing(10)
    .height(Length::Fill);

    overlay_shell(
        "设置消息提醒",
        Some("到期后在顶部弹出提醒横幅，点击直达原消息".into()),
        A::CloseReminderPicker,
        body.into(),
        480.0,
        420.0,
        p,
    )
}

fn mail_matches_search(m: &HubMail, q: &str, tab: HubSearchTab) -> bool {
    if m.recalled_at.is_some() {
        return false;
    }
    let tab_ok = match tab {
        HubSearchTab::All => true,
        HubSearchTab::Images => m.kind == "image",
        HubSearchTab::Files => matches!(m.kind.as_str(), "file" | "file_live"),
        HubSearchTab::Links => m.text.contains("http://") || m.text.contains("https://"),
        HubSearchTab::Code => m.text.contains("```") || m.text.contains("fn ") || m.text.contains("error"),
    };
    if !tab_ok {
        return false;
    }
    if q.is_empty() {
        return true;
    }
    let ql = q.to_lowercase();
    m.text.to_lowercase().contains(&ql) || m.sender.to_lowercase().contains(&ql)
}

fn view_search_modal(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);

    let search_box = container(
        text_input("按关键词全文检索本会话聊天记录…", &h.search_query)
            .size(12.6)
            .padding([8, 12])
            .style(borderless_input(p))
            .on_input(|s| Message::Hub(A::SearchQuery(s))),
    )
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let tabs = row![
        pill_btn("全部", h.search_tab == HubSearchTab::All, A::SearchTab(HubSearchTab::All), p),
        pill_btn("图片", h.search_tab == HubSearchTab::Images, A::SearchTab(HubSearchTab::Images), p),
        pill_btn("文件", h.search_tab == HubSearchTab::Files, A::SearchTab(HubSearchTab::Files), p),
        pill_btn("链接", h.search_tab == HubSearchTab::Links, A::SearchTab(HubSearchTab::Links), p),
        pill_btn("代码", h.search_tab == HubSearchTab::Code, A::SearchTab(HubSearchTab::Code), p),
    ]
    .spacing(6);

    let q = h.search_query.trim();
    let matches: Vec<&HubMail> = h
        .mails
        .iter()
        .rev()
        .filter(|m| {
            m.room_id == h.selected
                && !h.deleted_seqs.contains(&m.seq)
                && mail_matches_search(m, q, h.search_tab)
        })
        .take(80)
        .collect();

    let mut list = column![].spacing(6);
    for m in &matches {
        let snippet = summarize_mail_snippet(m, 56);
        list = list.push(
            button(
                column![
                    row![
                        text(&m.sender)
                            .size(11.6)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.brand_deep)),
                        space::horizontal(),
                        text(format!("#{}", m.seq)).size(10.5).color(ink3),
                    ],
                    container(render_emoji_aware_single_line(&snippet, 12.2, ink1))
                        .width(Length::Fill)
                        .clip(true),
                ]
                .spacing(3)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(flat_button(
                p.bg_tint_solid,
                p.brand_mist,
                ink1,
                9.0.into(),
            ))
            .on_press(Message::Hub(A::JumpToMsg(m.seq))),
        );
    }

    if matches.is_empty() {
        list = list.push(
            container(
                text("没有匹配的聊天记录")
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([24, 0])
            .width(Length::Fill)
            .align_x(Alignment::Center),
        );
    }

    let body = column![
        search_box,
        tabs,
        scrollable(list).height(Length::Fill),
    ]
    .spacing(10)
    .height(Length::Fill);

    overlay_shell(
        "聊天记录与媒体墙",
        Some(format!("命中 {} 条", matches.len())),
        A::CloseSearch,
        body.into(),
        620.0,
        620.0,
        p,
    )
}

fn view_favorites_modal(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let tab = h.favorites_tab.as_str();

    let tabs = row![
        pill_btn("全部", tab.is_empty() || tab == "all", A::FavoritesTab("all".into()), p),
        pill_btn("文本", tab == "text", A::FavoritesTab("text".into()), p),
        pill_btn("图片", tab == "image", A::FavoritesTab("image".into()), p),
        pill_btn("文件", tab == "file", A::FavoritesTab("file".into()), p),
    ]
    .spacing(6);

    let mut list = column![].spacing(8);
    let mut shown = 0usize;
    for item in &h.favorites {
        let match_tab = match tab {
            "text" => matches!(item.kind.as_str(), "text" | "task" | "mention" | "agent"),
            "image" => item.kind == "image",
            "file" => matches!(item.kind.as_str(), "file" | "file_live"),
            _ => true,
        };
        if !match_tab {
            continue;
        }
        shown += 1;
        let sender = item.payload["sender"].as_str().unwrap_or(&item.title);
        let raw_text = item.payload["text"].as_str().unwrap_or("");
        let preview = if let Some(v) = serde_json::from_str::<serde_json::Value>(raw_text).ok()
            && let Some(name) = v["name"].as_str()
        {
            format!("[{}] {}", item.kind, name)
        } else {
            truncate_graphemes(raw_text, 64)
        };
        let fav_id = item.id.clone();
        list = list.push(
            container(
                column![
                    row![
                        text(sender)
                            .size(11.6)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.brand_deep)),
                        space::horizontal(),
                        button(
                            text("移除")
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.coral)),
                        )
                        .padding([2, 7])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_paper,
                            rgba(p.coral),
                            6.0.into(),
                        ))
                        .on_press(Message::Hub(A::RemoveFavorite(fav_id))),
                    ]
                    .align_y(Alignment::Center),
                    render_emoji_aware_single_line(&preview, 12.4, ink1),
                ]
                .spacing(5),
            )
            .padding([9, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
        );
    }

    if shown == 0 {
        list = list.push(
            container(
                text("暂无收藏内容，右键任意消息点击「收藏」即可保存")
                    .size(12.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([28, 0])
            .width(Length::Fill)
            .align_x(Alignment::Center),
        );
    }

    let body = column![tabs, scrollable(list).height(Length::Fill)]
        .spacing(10)
        .height(Length::Fill);

    overlay_shell(
        "个人收藏夹",
        Some(format!("共 {shown} 条")),
        A::CloseFavorites,
        body.into(),
        580.0,
        580.0,
        p,
    )
}

/// Option A grouped `···` dropdown menu anchored to the top-right of the Hub chat stage.
/// Pure-Paper × TIM borderless shadow card with three sections:
/// 1. 协作与语音 (共享仅看 / 共享协作 / 发起语音 or active share/voice controls)
/// 2. 消息与内容 (我的收藏 / 置顶会话 / 消息免打扰)
/// 3. 关系管理 (private chats only: 删除好友 / 拉黑此联系人, each with inline 2-click confirm)
pub(crate) fn view_room_header_menu<'a>(
    h: &'a Hub,
    room: &'a HubRoom,
    p: Palette,
) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.25;
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let section_title = |label: &'static str| -> Element<'a, Message> {
        container(
            text(label)
                .size(10.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink4),
        )
        .padding([4, 10])
        .into()
    };

    let menu_row = |label: String,
                    badge: Option<&'static str>,
                    icon: UiIcon,
                    fg: Color,
                    hover_bg: Color,
                    enabled: bool,
                    event: A|
     -> Element<'a, Message> {
        let eff_fg = if enabled { fg } else { ink4 };
        let mut r = row![
            ui_icon(icon, 13.0, eff_fg),
            text(label)
                .size(12.2)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(eff_fg),
            space::horizontal(),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if let Some(tag) = badge {
            r = r.push(
                text(tag)
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if enabled { brand_deep } else { ink4 }),
            );
        }

        button(r)
            .width(Length::Fill)
            .padding([7, 10])
            .style(flat_button(
                Color::TRANSPARENT,
                if enabled { hover_bg } else { Color::TRANSPARENT },
                eff_fg,
                8.0.into(),
            ))
            .on_press_maybe(enabled.then_some(Message::Hub(event)))
            .into()
    };

    let sharing_here = h
        .host_share
        .as_ref()
        .is_some_and(|s| s.room_id == room.id);
    let can_start_share = ready && h.host_share.is_none();
    let has_voice = !room.voice.is_empty();
    let pref = h.room_prefs.get(&room.id);
    let is_pinned = pref.is_some_and(|pr| pr.pinned);
    let is_muted = pref.is_some_and(|pr| pr.muted);
    let is_private_drive = room.is_personal_drive();

    let mut items = column![]
        .spacing(2)
        .width(Length::Fixed(224.0));

    if !is_private_drive {
        items = items.push(section_title("协作与语音"));
        if sharing_here {
            items = items.push(menu_row(
                "结束当前共享".into(),
                None,
                UiIcon::Close,
                coral,
                p.coral_soft,
                true,
                A::ShareStop,
            ));
        } else {
            items = items
                .push(menu_row(
                    "共享仅看".into(),
                    None,
                    UiIcon::Layers,
                    ink1,
                    p.bg_tint_solid,
                    can_start_share,
                    A::ShareStart {
                        room_id: room.id.clone(),
                        mode: HubShareMode::Observe,
                    },
                ))
                .push(menu_row(
                    "共享协作".into(),
                    None,
                    UiIcon::Bolt,
                    brand_deep,
                    p.brand_mist,
                    can_start_share,
                    A::ShareStart {
                        room_id: room.id.clone(),
                        mode: HubShareMode::Control,
                    },
                ));
        }

        if let Some(call) = &h.voice {
            items = items
                .push(menu_row(
                    if call.muted() {
                        "取消语音静音".into()
                    } else {
                        "语音静音".into()
                    },
                    None,
                    UiIcon::Chat,
                    ink1,
                    p.bg_tint_solid,
                    true,
                    A::VoiceMute,
                ))
                .push(menu_row(
                    "挂断语音".into(),
                    None,
                    UiIcon::Close,
                    coral,
                    p.coral_soft,
                    true,
                    A::VoiceLeave,
                ));
        } else {
            items = items.push(menu_row(
                if has_voice {
                    "加入语音".into()
                } else {
                    "发起语音".into()
                },
                has_voice.then_some("通话中"),
                UiIcon::Chat,
                if has_voice { brand_deep } else { ink1 },
                if has_voice {
                    p.brand_mist
                } else {
                    p.bg_tint_solid
                },
                ready,
                A::VoiceJoin,
            ));
        }

        items = items.push(container(hairline_h(p)).padding([3, 6]));
    }

    items = items
        .push(section_title("消息与内容"))
        .push(menu_row(
            "我的收藏".into(),
            None,
            UiIcon::Doc,
            ink1,
            p.bg_tint_solid,
            ready,
            A::OpenFavorites,
        ))
        .push(menu_row(
            if is_pinned {
                "取消置顶会话".into()
            } else {
                "置顶此会话".into()
            },
            is_pinned.then_some("已置顶"),
            UiIcon::Pin,
            if is_pinned { brand_deep } else { ink1 },
            p.bg_tint_solid,
            ready,
            A::ToggleRoomPin(room.id.clone()),
        ))
        .push(menu_row(
            if is_muted {
                "恢复消息提醒".into()
            } else {
                "消息免打扰".into()
            },
            is_muted.then_some("已静音"),
            UiIcon::ShieldAsk,
            if is_muted { brand_deep } else { ink1 },
            p.bg_tint_solid,
            ready,
            A::ToggleRoomMute(room.id.clone()),
        ));

    let confirm_box = |prompt: &'static str, confirm_label: &'static str, confirm_action: A| -> Element<'a, Message> {
        container(
            column![
                text(prompt)
                    .size(11.4)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
                row![
                    space::horizontal(),
                    button(
                        text("取消")
                            .size(11.2)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([4, 9])
                    .style(flat_button(Color::TRANSPARENT, p.bg_paper, ink2, 6.0.into()))
                    .on_press(Message::Hub(A::ArmRoomMenuConfirm(None))),
                    button(
                        text(confirm_label)
                            .size(11.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.brand_ink),
                    )
                    .padding([4, 9])
                    .style(flat_button(coral, coral, p.brand_ink, 6.0.into()))
                    .on_press_maybe(ready.then_some(Message::Hub(confirm_action))),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(6),
        )
        .padding([8, 10])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.coral_soft, 8.0.into()))
        .into()
    };

    if room.is_group_chat() {
        items = items
            .push(container(hairline_h(p)).padding([3, 6]))
            .push(section_title("群聊管理"))
            .push(menu_row(
                "群成员与角色管理".into(),
                Some(if room.is_owner() {
                    "群主"
                } else if room.is_admin() {
                    "管理员"
                } else {
                    "成员"
                }),
                UiIcon::Chat,
                brand_deep,
                p.brand_mist,
                ready,
                A::SetPanelTab(crate::state::HubPanelTab::Room),
            ));
        if room.is_owner() {
            if h.room_menu_confirm == Some(HubRoomMenuConfirm::DissolveGroup) {
                items = items.push(confirm_box(
                    "解散后群消息与云盘将被永久删除",
                    "确认解散群聊",
                    A::GroupDissolve(room.id.clone()),
                ));
            } else {
                items = items.push(menu_row(
                    "解散群聊".into(),
                    None,
                    UiIcon::Trash,
                    coral,
                    p.coral_soft,
                    ready,
                    A::ArmRoomMenuConfirm(Some(HubRoomMenuConfirm::DissolveGroup)),
                ));
            }
        } else if h.room_menu_confirm == Some(HubRoomMenuConfirm::LeaveGroup) {
            items = items.push(confirm_box(
                "确认退出该群聊？",
                "确认退出",
                A::GroupLeave(room.id.clone()),
            ));
        } else {
            items = items.push(menu_row(
                "退出群聊".into(),
                None,
                UiIcon::Close,
                coral,
                p.coral_soft,
                ready,
                A::ArmRoomMenuConfirm(Some(HubRoomMenuConfirm::LeaveGroup)),
            ));
        }
    } else if room.kind != "meeting"
        && let Some(peer_id) = &room.peer_id
    {
        items = items
            .push(container(hairline_h(p)).padding([3, 6]))
            .push(section_title("关系管理"));

        if h.room_menu_confirm == Some(HubRoomMenuConfirm::RemoveFriend) {
            items = items.push(confirm_box(
                "确认删除该好友？",
                "确认删除",
                A::RemoveFriend {
                    peer_id: peer_id.clone(),
                    name: room.name.clone(),
                },
            ));
        } else {
            items = items.push(menu_row(
                "删除好友".into(),
                None,
                UiIcon::Trash,
                ink2,
                p.bg_tint_solid,
                ready,
                A::ArmRoomMenuConfirm(Some(HubRoomMenuConfirm::RemoveFriend)),
            ));
        }

        if h.room_menu_confirm == Some(HubRoomMenuConfirm::BlockUser) {
            items = items.push(confirm_box(
                "拉黑后将不再接收对方消息",
                "确认拉黑",
                A::BlockUser {
                    target_id: peer_id.clone(),
                    name: room.name.clone(),
                },
            ));
        } else {
            items = items.push(menu_row(
                "拉黑此联系人".into(),
                None,
                UiIcon::Close,
                coral,
                p.coral_soft,
                ready,
                A::ArmRoomMenuConfirm(Some(HubRoomMenuConfirm::BlockUser)),
            ));
        }
    }

    let popup_bg = if dark { p.bg_tint_solid } else { p.bg_paper };
    let popup_shadow = if dark { 0.44 } else { 0.14 };
    let popup = opaque(
        container(items)
            .padding(7)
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
                    blur_radius: 26.0,
                },
                ..Default::default()
            }),
    );

    mouse_area(
        container(popup)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 48.0,
                right: 16.0,
                bottom: 12.0,
                left: 12.0,
            }),
    )
    .on_press(Message::Hub(A::CloseRoomMenu))
    .into()
}
