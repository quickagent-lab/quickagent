//! Pixel-authentic QuickAgent Pure-Paper / FlatInk side AI chat dock widget.
//!
//! Mirrors `desktop-iced/src/views/right_panel/code_chat.rs` (52px header with QuickAgent Q mark,
//! session switcher drawer with search/scope/pin/delete, hero greeting card with starter prompts,
//! collapsible thinking/tool execution traces, shared GFM+LaTeX Markdown body, and elevated
//! composer with context chip, Material/clay attachment chips, model pill & leaf send/stop button).

use crate::markdown::{reasoning_summary_line, render_markdown, render_reasoning_markdown};
use crate::{AiDockEvent, AiDockRole, AiDockView};
use iced::keyboard::{Key, key::Named};
use iced::widget::{
    button, column, container, image, row, scrollable, space, text, text_editor, text_input,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding, Shadow, Vector};
use qa_iced_core::icons::{
    UiIcon, brand_mark, chevron_icon, material_file_icon, material_studio_icon, ui_icon,
};
use qa_iced_core::theme::{
    Palette, borderless_input, flat_button, flat_surface, leaf_stamp_radius, rgba,
};
use qa_iced_core::{bold_font, mono_font, semibold_font, ui_font};

fn leaf_dot<'a>(size: f32, color: Color) -> Element<'a, AiDockEvent> {
    container(space().width(size).height(size))
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: (size * 0.5).into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let cleaned: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() > max_chars {
        format!(
            "{}…",
            cleaned
                .chars()
                .take(max_chars.saturating_sub(1))
                .collect::<String>()
        )
    } else {
        cleaned
    }
}

fn attachment_icon<'a>(att: &crate::AiDockAttachment, size: f32) -> Element<'a, AiDockEvent> {
    if att.is_image
        && let Some(path) = &att.path
    {
        return container(
            image(image::Handle::from_path(path))
                .width(Length::Fixed(size))
                .height(Length::Fixed(size))
                .content_fit(ContentFit::Cover),
        )
        .clip(true)
        .style(|_| container::Style {
            border: Border {
                radius: 5.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into();
    }
    let ext = att
        .name
        .rsplit('.')
        .next()
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "ppt" | "pptx" => material_studio_icon("ppt", size),
        "doc" | "docx" => material_studio_icon("word", size),
        "xls" | "xlsx" | "csv" => material_studio_icon("excel", size),
        "pdf" => material_studio_icon("pdf", size),
        "md" | "markdown" => material_studio_icon("markdown", size),
        "dcm" | "dicom" | "nii" => material_studio_icon("medical", size),
        "glb" | "gltf" | "obj" | "stl" => material_studio_icon("studio3d", size),
        _ => material_file_icon(&att.name, size),
    }
}

/// Render the shared QuickAgent side AI chat dock.
pub fn view_ai_dock<'a>(st: AiDockView<'a>) -> Element<'a, AiDockEvent> {
    let p = st.tone.palette();
    let is_dark = st.tone.is_dark();
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    // ── 1. 48px QuickAgent Header: [SidebarToggle] [Q Brand Mark] [Title] [Badge] ... [+ 新建] [宽屏] [×] ──
    let mut header_row = row![
        button(
            container(ui_icon(
                UiIcon::SidebarToggle,
                14.5,
                if st.sessions_open { brand_deep } else { ink2 },
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(28.0))
        .padding(0)
        .style(flat_button(
            if st.sessions_open {
                p.brand_soft
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(AiDockEvent::ToggleSessions),
        brand_mark(16.0, is_dark),
        text(st.title.clone())
            .size(13.4)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(7)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if let Some(badge) = st.header_badge.as_deref().filter(|b| !b.trim().is_empty()) {
        header_row = header_row.push(
            container(
                text(badge.to_owned())
                    .size(10.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([2, 7])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        );
    }

    header_row = header_row.push(space::horizontal());
    header_row = header_row.push(
        button(
            text("+ 新建")
                .size(11.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([4, 10])
        .style(flat_button(
            p.brand_soft,
            p.bg_tint_hover,
            brand_deep,
            999.0.into(),
        ))
        .on_press(AiDockEvent::NewSession),
    );

    if st.show_wide_toggle {
        header_row = header_row.push(
            button(
                text(if st.is_wide { "还原" } else { "加宽" })
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([4, 8])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                ink1,
                8.0.into(),
            ))
            .on_press(AiDockEvent::ToggleWide),
        );
    }

    if st.show_close_button {
        header_row = header_row.push(
            button(
                container(ui_icon(UiIcon::Close, 14.0, ink2))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(26.0))
            .height(Length::Fixed(26.0))
            .padding(0)
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                ink1,
                8.0.into(),
            ))
            .on_press(AiDockEvent::CloseDock),
        );
    }

    let header = container(header_row)
        .height(Length::Fixed(46.0))
        .width(Length::Fill)
        .padding(Padding::from([0, 12]))
        .align_y(Alignment::Center);

    // ── 2. Sub-bar: [Session Pill ▾] ... [Toast / Turns] [历史 N] ──
    let max_title_chars = ((st.panel_width - 175.0) / 11.0).clamp(10.0, 26.0) as usize;
    let session_label = truncate_chars(&st.active_session_title, max_title_chars);
    let session_pill = button(
        row![
            ui_icon(UiIcon::Chat, 12.2, brand_deep),
            text(if session_label.is_empty() {
                "新对话".to_string()
            } else {
                session_label
            })
            .size(11.4)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink2),
            chevron_icon(st.sessions_open, is_dark),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([4, 10])
    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
    .on_press(AiDockEvent::ToggleSessions);

    let turns = st
        .messages
        .iter()
        .filter(|m| m.role == AiDockRole::User)
        .count();
    let mut sub_row = row![session_pill, space::horizontal()]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    if let Some(toast) = st.copy_toast.as_deref() {
        sub_row = sub_row.push(
            container(
                text(toast.to_owned())
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 8])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        );
    } else if turns > 0 {
        sub_row = sub_row.push(
            text(format!("{turns} 轮"))
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink4),
        );
    }

    sub_row = sub_row.push(
        button(
            text(format!("历史 {}", st.sessions.len()))
                .size(10.6)
                .shaping(text::Shaping::Advanced)
                .color(if st.sessions_open { brand_deep } else { ink3 }),
        )
        .padding([4, 9])
        .style(flat_button(
            if st.sessions_open {
                p.brand_soft
            } else {
                p.bg_paper
            },
            p.bg_tint_hover,
            ink2,
            999.0.into(),
        ))
        .on_press(AiDockEvent::ToggleSessions),
    );

    let sub_bar = container(sub_row)
        .width(Length::Fill)
        .padding(Padding::from([0, 12]));

    // ── 3. Center Body: Session Switcher OR Greeting Hero OR Transcript ──
    let center_body: Element<'a, AiDockEvent> = if st.sessions_open {
        view_session_switcher(&st, p)
    } else if st.messages.is_empty() && !st.running {
        view_empty_hero(&st, p, is_dark)
    } else {
        view_transcript(&st, p, is_dark)
    };

    // ── 4. Bottom Elevated Pure-Paper Composer ──
    let composer = view_composer(&st, p, is_dark, coral);

    container(
        column![header, sub_bar, center_body, composer]
            .spacing(4)
            .height(Length::Fill)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
    .into()
}

fn view_session_switcher<'a>(st: &AiDockView<'a>, p: Palette) -> Element<'a, AiDockEvent> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let mut scope_row = row![].spacing(4);
    for (idx, label) in st.scope_labels.iter().enumerate() {
        let active = st.active_scope == idx;
        scope_row = scope_row.push(
            button(
                text(label.clone())
                    .size(11.0)
                    .font(if active { bold_font() } else { semibold_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink3 }),
            )
            .padding([3, 9])
            .style(flat_button(
                if active {
                    p.brand_soft
                } else {
                    Color::TRANSPARENT
                },
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(AiDockEvent::SetSessionScope(idx)),
        );
    }

    let mut list = column![].spacing(4).width(Length::Fill);
    if st.sessions.is_empty() {
        list = list.push(
            container(
                text("没有找到匹配的历史会话")
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([18, 8]),
        );
    } else {
        for sess in &st.sessions {
            let is_cur = st.active_session_id.as_deref() == Some(sess.id.as_str());
            let short = truncate_chars(&sess.title, 24);
            let meta = match &sess.context_tag {
                Some(tag) if !tag.is_empty() => format!(
                    "{} · {} · {} 条",
                    sess.updated_label,
                    truncate_chars(tag, 12),
                    sess.message_count
                ),
                _ => format!("{} · {} 条", sess.updated_label, sess.message_count),
            };

            let item_row = row![
                button(
                    column![
                        row![
                            leaf_dot(5.5, if is_cur { brand } else { ink4 }),
                            text(if short.is_empty() {
                                "新对话".to_string()
                            } else {
                                short
                            })
                            .size(12.0)
                            .font(if is_cur { bold_font() } else { ui_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if is_cur { ink1 } else { ink2 }),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        text(meta)
                            .size(10.4)
                            .shaping(text::Shaping::Advanced)
                            .color(ink4),
                    ]
                    .spacing(2),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(flat_button(
                    if is_cur { p.brand_mist } else { p.bg_paper },
                    p.bg_tint_hover,
                    ink1,
                    10.0.into(),
                ))
                .on_press(AiDockEvent::SelectSession(sess.id.clone())),
                button(
                    container(ui_icon(
                        UiIcon::Pin,
                        12.5,
                        if sess.pinned { brand } else { ink4 },
                    ))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .style(flat_button(
                    if sess.pinned {
                        p.brand_soft
                    } else {
                        Color::TRANSPARENT
                    },
                    p.bg_tint_hover,
                    ink1,
                    8.0.into(),
                ))
                .on_press(AiDockEvent::TogglePinSession(sess.id.clone())),
                button(
                    container(ui_icon(UiIcon::Trash, 12.5, ink4))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.coral_soft,
                    coral,
                    8.0.into(),
                ))
                .on_press(AiDockEvent::DeleteSession(sess.id.clone())),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill);

            list = list.push(item_row);
        }
    }

    container(
        column![
            row![
                container(
                    text_input("搜索会话…", &st.session_query)
                        .on_input(AiDockEvent::SessionQueryChanged)
                        .size(12.0)
                        .padding([6, 10])
                        .style(borderless_input(p)),
                )
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                button(
                    text("+ 新建")
                        .size(11.4)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([6, 10])
                .style(flat_button(
                    p.brand_soft,
                    p.bg_tint_hover,
                    brand_deep,
                    10.0.into(),
                ))
                .on_press(AiDockEvent::NewSession),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            scope_row,
            scrollable(list).height(Length::Fill).width(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(Padding::from([8, 12]))
    .into()
}

fn view_empty_hero<'a>(st: &AiDockView<'a>, p: Palette, is_dark: bool) -> Element<'a, AiDockEvent> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let mut hero_col = column![
        brand_mark(28.0, is_dark),
        text(st.hero_title.clone())
            .size(14.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        text(st.hero_subtitle.clone())
            .size(12.0)
            .line_height(1.52)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
    ]
    .spacing(8);

    if !st.quick_prompts.is_empty() {
        let mut quick_col = column![].spacing(6).width(Length::Fill);
        for pair in st.quick_prompts.chunks(2) {
            let mut r = row![].spacing(6).width(Length::Fill);
            for qp in pair {
                r = r.push(
                    button(
                        text(qp.label.clone())
                            .size(11.4)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .width(Length::Fill)
                    .padding([8, 10])
                    .style(flat_button(
                        p.bg_tint_solid,
                        p.bg_tint_hover,
                        ink1,
                        10.0.into(),
                    ))
                    .on_press(AiDockEvent::QuickPrompt(qp.prompt.clone())),
                );
            }
            quick_col = quick_col.push(r);
        }
        hero_col = hero_col.push(container(quick_col).padding(Padding {
            top: 6.0,
            ..Padding::ZERO
        }));
    }

    let card = container(hero_col)
        .width(Length::Fill)
        .padding(16)
        .style(move |_| flat_surface(p.bg_paper, 16.0.into()));

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([10, 12]))
        .into()
}

fn view_transcript<'a>(st: &AiDockView<'a>, p: Palette, is_dark: bool) -> Element<'a, AiDockEvent> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let mut feed = column![].spacing(14).width(Length::Fill).padding([8, 12]);

    for (idx, msg) in st.messages.iter().enumerate() {
        match msg.role {
            AiDockRole::User => {
                let mut ucol = column![].spacing(6);
                if !msg.attachments.is_empty() {
                    let mut att_row = row![].spacing(6).align_y(Alignment::Center);
                    for att in msg.attachments.iter().take(4) {
                        att_row = att_row.push(
                            container(
                                row![
                                    attachment_icon(att, 16.0),
                                    text(truncate_chars(&att.name, 16))
                                        .size(10.8)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                ]
                                .spacing(5)
                                .align_y(Alignment::Center),
                            )
                            .padding([4, 8])
                            .style(move |_| flat_surface(p.bg_paper, 7.0.into())),
                        );
                    }
                    ucol = ucol.push(att_row);
                }
                if !msg.content.trim().is_empty() {
                    ucol = ucol.push(
                        text(msg.content.clone())
                            .size(12.8)
                            .line_height(1.52)
                            .shaping(text::Shaping::Advanced)
                            .wrapping(text::Wrapping::WordOrGlyph)
                            .color(ink1),
                    );
                }
                let bubble = container(ucol)
                    .padding([10, 14])
                    .max_width((st.panel_width - 44.0).max(200.0))
                    .style(move |_| flat_surface(p.bg_user, 14.0.into()));
                feed = feed.push(row![space::horizontal(), bubble].width(Length::Fill));
            }
            AiDockRole::Assistant => {
                let mut acol = column![].spacing(8).width(Length::Fill);

                let has_reasoning = msg
                    .reasoning
                    .as_deref()
                    .is_some_and(|r| !r.trim().is_empty());
                let has_tools = !msg.tool_traces.is_empty();
                if has_reasoning || has_tools {
                    let expanded = st.expanded_processes.contains(&idx);
                    let summary = if has_tools && has_reasoning {
                        format!("思考过程 · 已调用 {} 项工具", msg.tool_traces.len())
                    } else if has_tools {
                        format!("已调用 {} 项工具", msg.tool_traces.len())
                    } else {
                        msg.reasoning
                            .as_deref()
                            .and_then(reasoning_summary_line)
                            .map(|s| format!("思考：{}", truncate_chars(&s, 26)))
                            .unwrap_or_else(|| "思考过程".into())
                    };
                    acol = acol.push(
                        button(
                            row![
                                leaf_dot(5.5, brand),
                                text(summary)
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                                space::horizontal(),
                                chevron_icon(expanded, is_dark),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(flat_button(
                            p.bg_paper,
                            p.bg_tint_hover,
                            ink2,
                            10.0.into(),
                        ))
                        .on_press(AiDockEvent::ToggleProcess(idx)),
                    );

                    if expanded {
                        let mut detail = column![].spacing(6).width(Length::Fill);
                        if let Some(r) = msg.reasoning.as_deref().filter(|s| !s.trim().is_empty()) {
                            detail = detail.push(
                                container(render_reasoning_markdown(r, p))
                                    .padding([8, 10])
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
                            );
                        }
                        for t in &msg.tool_traces {
                            detail = detail.push(
                                container(
                                    column![
                                        row![
                                            leaf_dot(5.5, if t.ok { brand } else { coral }),
                                            text(t.name.clone())
                                                .size(11.0)
                                                .font(mono_font())
                                                .color(ink1),
                                        ]
                                        .spacing(6)
                                        .align_y(Alignment::Center),
                                        text(truncate_chars(&t.summary, 140))
                                            .size(10.6)
                                            .shaping(text::Shaping::Advanced)
                                            .wrapping(text::Wrapping::WordOrGlyph)
                                            .color(ink3),
                                    ]
                                    .spacing(3),
                                )
                                .padding([6, 9])
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
                            );
                        }
                        acol = acol.push(container(detail).padding(Padding {
                            left: 10.0,
                            ..Padding::ZERO
                        }));
                    }
                }

                // Full shared GFM + LaTeX Markdown body
                acol = acol.push(render_markdown(&msg.content, p));

                // Footer row: [复制] + duration
                let mut footer = row![
                    button(
                        row![
                            ui_icon(UiIcon::Copy, 11.0, ink3),
                            text("复制")
                                .size(10.6)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .padding([3, 8])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press(AiDockEvent::CopyText {
                        text: msg.content.clone(),
                        toast: "已复制助手回复".into(),
                    }),
                ]
                .spacing(10)
                .align_y(Alignment::Center);

                if let Some(ms) = msg.elapsed_ms
                    && ms > 0
                {
                    let dur = if ms >= 1000 {
                        format!("{:.1}s", ms as f64 / 1000.0)
                    } else {
                        format!("{ms}ms")
                    };
                    footer = footer.push(
                        text(format!("用时 {dur}"))
                            .size(10.4)
                            .font(mono_font())
                            .color(ink4),
                    );
                }
                acol = acol.push(footer);
                feed = feed.push(acol);
            }
        }
    }

    if st.running {
        feed = feed.push(
            row![
                leaf_dot(6.5, brand),
                text(st.running_label.clone())
                    .size(11.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        );
    }

    scrollable(feed)
        .anchor_bottom()
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_composer<'a>(
    st: &AiDockView<'a>,
    p: Palette,
    is_dark: bool,
    coral: Color,
) -> Element<'a, AiDockEvent> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let has_payload = !st.input_text.trim().is_empty() || !st.pending_attachments.is_empty();
    let mut inner = column![].spacing(6).width(Length::Fill);

    // 1. Studio / Case Context Chip (matches `• QuickBox · 10.254.0.10 · LA-Reality-梁辰`)
    if let Some(ctx) = st.context_chip.as_deref().filter(|c| !c.trim().is_empty()) {
        let max_c = ((st.panel_width - 84.0) / 6.5).max(18.0) as usize;
        let mut ctx_row = row![
            leaf_dot(6.0, brand),
            text(truncate_chars(ctx, max_c))
                .size(11.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
            space::horizontal(),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if st.context_dismissible {
            ctx_row = ctx_row.push(
                button(ui_icon(UiIcon::Close, 11.0, brand_deep))
                    .padding([2, 4])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press(AiDockEvent::DismissContextChip),
            );
        }
        inner = inner.push(
            container(ctx_row)
                .padding([5, 9])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.brand_mist, 9.0.into())),
        );
    }

    // 2. Pending Attachments Strip (with QuickAgent 2.5D clay & Material file icons)
    if !st.pending_attachments.is_empty() {
        let mut att_row = row![].spacing(6).align_y(Alignment::Center);
        for (idx, att) in st.pending_attachments.iter().enumerate() {
            att_row = att_row.push(
                container(
                    row![
                        attachment_icon(att, 22.0),
                        column![
                            text(truncate_chars(&att.name, 16))
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(att.size_label.clone().unwrap_or_else(|| "附件".to_string()))
                                .size(9.8)
                                .color(ink3),
                        ]
                        .spacing(1),
                        button(ui_icon(UiIcon::Close, 10.5, ink3))
                            .padding([2, 4])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.bg_tint_hover,
                                ink1,
                                5.0.into(),
                            ))
                            .on_press(AiDockEvent::RemoveAttachment(idx)),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([5, 8])
                .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
            );
        }
        inner = inner.push(
            scrollable(att_row).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(3).scroller_width(3),
            )),
        );
    }

    // 3. Borderless Multi-Line Composer Editor (`Enter` sends, `Shift+Enter` newline)
    let editor = text_editor(st.editor)
        .placeholder(st.placeholder.clone())
        .size(12.8)
        .height(64)
        .on_action(AiDockEvent::EditorAction)
        .key_binding(|kp| {
            if matches!(kp.key, Key::Named(Named::Enter)) {
                if kp.modifiers.shift() {
                    return Some(text_editor::Binding::Enter);
                }
                if !kp.modifiers.command() && !kp.modifiers.alt() && !kp.modifiers.control() {
                    return Some(text_editor::Binding::Custom(AiDockEvent::Send));
                }
            }
            text_editor::Binding::from_key_press(kp)
        })
        .style(move |_theme, _status| text_editor::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 0.0.into(),
            },
            placeholder: ink3,
            value: ink1,
            selection: p.brand_soft,
        });
    inner = inner.push(editor);

    // 4. Bottom Controls Row: [+ 附件] ... [模型名 ▾] [Leaf ↑ 发送 / ■ 停止]
    let attach_btn = button(
        container(ui_icon(UiIcon::Plus, 15.0, ink2))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(30.0))
    .height(Length::Fixed(30.0))
    .padding(0)
    .style(flat_button(
        Color::TRANSPARENT,
        p.bg_tint_hover,
        ink1,
        leaf_stamp_radius(),
    ))
    .on_press(AiDockEvent::PickAttachment);

    let model_pill = button(
        row![
            leaf_dot(5.5, brand),
            text(truncate_chars(&st.model_label, 18))
                .size(11.2)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            chevron_icon(false, is_dark),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([5, 10])
    .style(flat_button(
        p.bg_tint_solid,
        p.bg_tint_hover,
        ink1,
        999.0.into(),
    ))
    .on_press(AiDockEvent::OpenModelSettings);

    let action_btn: Element<'a, AiDockEvent> = if st.running {
        button(
            container(ui_icon(UiIcon::StopSquare, 13.0, Color::WHITE))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(32.0))
        .height(Length::Fixed(32.0))
        .padding(0)
        .style(flat_button(coral, coral, Color::WHITE, leaf_stamp_radius()))
        .on_press(AiDockEvent::Stop)
        .into()
    } else {
        let mut b = button(
            container(ui_icon(
                UiIcon::ArrowUp,
                15.0,
                if has_payload { p.brand_ink } else { ink3 },
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(32.0))
        .height(Length::Fixed(32.0))
        .padding(0)
        .style(flat_button(
            if has_payload { brand } else { p.bg_tint_solid },
            brand_deep,
            p.brand_ink,
            leaf_stamp_radius(),
        ));
        if has_payload {
            b = b.on_press(AiDockEvent::Send);
        }
        b.into()
    };

    let mut controls = row![attach_btn].spacing(6).align_y(Alignment::Center).width(Length::Fill);
    if let Some(folder_lbl) = st.folder_attach_label.as_deref().filter(|s| !s.trim().is_empty()) {
        controls = controls.push(
            button(
                row![
                    ui_icon(UiIcon::Folder, 12.5, ink2),
                    text(folder_lbl.to_owned())
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 9])
            .style(flat_button(
                p.bg_tint_solid,
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(AiDockEvent::PickFolderAttachment),
        );
    }
    controls = controls
        .push(space::horizontal())
        .push(model_pill)
        .push(action_btn);
    inner = inner.push(controls);

    let border_col = Color::from_rgba(ink3.r, ink3.g, ink3.b, if is_dark { 0.22 } else { 0.16 });
    let card = container(inner)
        .padding([10, 12])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.bg_paper)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 16.0.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.04, 0.08, 0.12, if is_dark { 0.30 } else { 0.06 }),
                offset: Vector::new(0.0, 2.0),
                blur_radius: 10.0,
            },
            ..Default::default()
        });

    container(card)
        .width(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 12.0,
            bottom: 12.0,
            left: 12.0,
        })
        .into()
}
