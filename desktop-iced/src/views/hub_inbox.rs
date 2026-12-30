//! Pure-Paper × TIM UI views for:
//! - Borderless soft-shadow in-app Hub notification cards
//! - Borderless soft-shadow message right-click context menu
//! - Clean pure-paper Task Inbox & Digital Employee Whitelist side sheet

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, Message},
    theme::*,
    views::{
        bold_font,
        hub::{hairline_h, paper_shadow_style},
        semibold_font, ui_font,
    },
    widgets::leaf_dot,
};
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Shadow, Vector, mouse,
    widget::{button, column, container, mouse_area, opaque, row, space, text, text_input},
};
use quickagent_bridge::hub_inbox::{DelegationPolicy, InboxStatus};

fn action_btn<'a>(
    label: impl Into<String>,
    icon: Option<UiIcon>,
    event: A,
    bg: Color,
    hover: Color,
    fg: Color,
) -> Element<'a, Message> {
    let mut inner = row![].spacing(4).align_y(Alignment::Center);
    if let Some(ic) = icon {
        inner = inner.push(ui_icon(ic, 12.0, fg));
    }
    inner = inner.push(
        text(label.into())
            .size(11.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    );
    button(inner)
        .padding([5, 9])
        .style(flat_button(bg, hover, fg, 7.0.into()))
        .on_press(Message::Hub(event))
        .into()
}

/// Top-right clickable in-app notification stack (borderless pure-paper + soft shadow).
pub(crate) fn view_hub_notifications(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if h.notifications.is_empty() {
        return None;
    }
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let mut stack_col = column![].spacing(10).width(Length::Fixed(332.0));
    for notif in h.notifications.iter().take(3) {
        let is_ctrl = notif.control_request.is_some();
        let accent = if is_ctrl { coral } else { brand };

        let header = row![
            leaf_dot(7.0, accent),
            text(&notif.title)
                .size(12.5)
                .font(bold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            button(
                container(ui_icon(UiIcon::Close, 12.0, ink3))
                    .width(Length::Fixed(20.0))
                    .height(Length::Fixed(20.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .padding(0)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink2, 6.0.into()))
            .on_press(Message::Hub(A::NotifDismiss(notif.id.clone()))),
        ]
        .spacing(7)
        .align_y(Alignment::Center);

        let mut body_col = column![
            header,
            text(&notif.body)
                .size(12.0)
                .line_height(1.45)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        ]
        .spacing(6)
        .width(Length::Fill);

        if let Some((gid, _)) = &notif.control_request {
            body_col = body_col.push(
                row![
                    action_btn(
                        "同意操控",
                        Some(UiIcon::Check),
                        A::ShareGrantControl {
                            guest_id: gid.clone(),
                            allowed: true,
                        },
                        brand,
                        brand_deep,
                        p.brand_ink,
                    ),
                    action_btn(
                        "拒绝",
                        None,
                        A::ShareDismissRequest(gid.clone()),
                        Color::TRANSPARENT,
                        p.bg_tint_solid,
                        ink2,
                    ),
                    space::horizontal(),
                    text("点击进入")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        } else {
            body_col = body_col.push(
                text(if notif.open_inbox {
                    "点击查看任务收件箱 →"
                } else {
                    "点击进入 Hub 聊天 →"
                })
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
            );
        }

        let card = opaque(
            mouse_area(
                container(body_col)
                    .padding([12, 14])
                    .width(Length::Fill)
                    .style(move |_| paper_shadow_style(p, 13.0, 5.0, 20.0)),
            )
            .on_press(Message::Hub(A::NotifClick(notif.id.clone())))
            .interaction(mouse::Interaction::Pointer),
        );
        stack_col = stack_col.push(card);
    }

    Some(
        container(stack_col)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 14.0,
                right: 16.0,
                bottom: 0.0,
                left: 0.0,
            })
            .into(),
    )
}

/// Floating borderless right-click context menu over any Hub chat message.
pub(crate) fn view_msg_context_menu(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if !h.open {
        return None;
    }
    let menu = h.msg_menu.as_ref()?;
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let brand_deep = rgba(p.brand_deep);
    let seq = menu.seq;

    let menu_item = |label: &'static str, icon: UiIcon, fg: Color, event: A| {
        button(
            row![
                ui_icon(icon, 13.5, fg),
                text(label)
                    .size(12.2)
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
        .padding([7, 10])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, fg, 7.0.into()))
        .on_press(Message::Hub(event))
    };

    let popup_bg = if dark { p.bg_tint_solid } else { p.bg_paper };
    let popup_shadow = if dark { 0.44 } else { 0.14 };
    let popup = opaque(
        container(
            column![
                menu_item(
                    "交给我的 AI（带上下文）",
                    UiIcon::ArrowRight,
                    brand_deep,
                    A::HandToAi(seq),
                ),
                menu_item(
                    "收入任务收件箱",
                    UiIcon::Plus,
                    ink1,
                    A::SaveMsgToInbox(seq),
                ),
                hairline_h(p),
                menu_item("复制消息内容", UiIcon::Copy, ink1, A::CopyMsg(seq)),
            ]
            .spacing(3)
            .width(Length::Fixed(204.0)),
        )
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
    let top = menu.anchor.y.max(12.0);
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

/// Task Inbox + Digital Employee Whitelist rendered cleanly on pure paper (zero nested bordered boxes).
pub(crate) fn view_inbox_panel<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let active_tasks: Vec<_> = h
        .inbox
        .tasks
        .iter()
        .filter(|t| t.status != InboxStatus::Dismissed)
        .take(20)
        .collect();

    let pending_cnt = h.pending_inbox_count();
    let mut inbox_col = column![
        row![
            text("任务收件箱")
                .size(12.8)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            text(format!("{pending_cnt} 待处理"))
                .size(11.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if pending_cnt > 0 { brand_deep } else { ink3 }),
        ]
        .align_y(Alignment::Center),
        text("所有外部派单与右键收藏先入箱；可人工确认，也可由白名单数字员工 AI 自动审阅接单。")
            .size(11.2)
            .line_height(1.45)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
    ]
    .spacing(9);

    if active_tasks.is_empty() {
        inbox_col = inbox_col.push(
            container(
                text("收件箱为空。右键任意 Hub 聊天消息可「交给 AI」或「收入收件箱」。")
                    .size(11.5)
                    .line_height(1.45)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([10, 2])
            .width(Length::Fill),
        );
    }

    for item in active_tasks {
        let (st_label, st_dot, st_fg) = match item.status {
            InboxStatus::Pending => ("待确认", brand, brand_deep),
            InboxStatus::AiReviewing => ("AI 审阅中", brand, brand_deep),
            InboxStatus::Running => ("执行中", brand, brand_deep),
            InboxStatus::NeedsHuman => ("需人工确认", coral, coral),
            InboxStatus::Completed => ("已完成", rgba(p.ink_4), ink3),
            InboxStatus::Dismissed => ("已忽略", rgba(p.ink_4), ink3),
        };
        let mut tcol = column![
            row![
                leaf_dot(6.0, st_dot),
                text(st_label)
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(st_fg),
                space::horizontal(),
                text(&item.sender_name)
                    .size(11.0)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(&item.text)
                .size(12.2)
                .line_height(1.48)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(7);

        if let Some(summary) = &item.result_summary
            && !summary.trim().is_empty()
        {
            tcol = tcol.push(
                text(summary)
                    .size(11.2)
                    .line_height(1.4)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            );
        }

        let mut actions = row![].spacing(6).align_y(Alignment::Center);
        if matches!(item.status, InboxStatus::Pending | InboxStatus::NeedsHuman) {
            actions = actions
                .push(action_btn(
                    "交给 AI",
                    Some(UiIcon::ArrowRight),
                    A::InboxExecute {
                        id: item.id.clone(),
                        auto_send: true,
                    },
                    brand,
                    brand_deep,
                    p.brand_ink,
                ))
                .push(action_btn(
                    "放草稿",
                    None,
                    A::InboxExecute {
                        id: item.id.clone(),
                        auto_send: false,
                    },
                    p.brand_mist,
                    p.brand_soft,
                    brand_deep,
                ))
                .push(action_btn(
                    "忽略",
                    None,
                    A::InboxDismiss(item.id.clone()),
                    Color::TRANSPARENT,
                    p.bg_tint_solid,
                    ink3,
                ));
        } else if item.status == InboxStatus::Completed && !item.replied {
            actions = actions.push(action_btn(
                "回发结论",
                Some(UiIcon::ArrowUp),
                A::InboxReply(item.id.clone()),
                p.brand_mist,
                p.brand_soft,
                brand_deep,
            ));
        }
        tcol = tcol.push(actions);

        inbox_col = inbox_col.push(
            container(tcol)
                .padding([11, 12])
                .width(Length::Fill)
                .style(move |_| paper_shadow_style(p, 11.0, 2.0, 11.0)),
        );
    }

    // Digital Employee Whitelist (clean hairline-separated section on pure paper, no heavy outer card)
    let mut policy_col = column![
        text("数字员工授权白名单")
            .size(12.8)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        text("决定同事发来任务时是「人工确认」还是由本机 AI「自动审阅接单」（风险操作仍退回人工）。")
            .size(11.2)
            .line_height(1.45)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        row![
            container(
                text_input("输入同事账号名", &h.policy_input)
                    .size(12.0)
                    .padding([7, 10])
                    .style(borderless_input(p))
                    .on_input(|v| Message::Hub(A::PolicyColleagueInput(v))),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            action_btn(
                "允许",
                Some(UiIcon::Plus),
                A::PolicySet {
                    colleague: h.policy_input.clone(),
                    ai_auto: true,
                },
                p.brand_mist,
                p.brand_soft,
                brand_deep,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    if h.policy.colleagues.is_empty() {
        policy_col = policy_col.push(
            text("当前所有同事均为「人工确认」（默认最安全）。")
                .size(11.2)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    } else {
        for (name, pol) in &h.policy.colleagues {
            let is_ai = *pol == DelegationPolicy::AiAutoReview;
            policy_col = policy_col.push(
                row![
                    text(name)
                        .size(12.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    action_btn(
                        if is_ai { "AI 自动审阅" } else { "人工确认" },
                        None,
                        A::PolicySet {
                            colleague: name.clone(),
                            ai_auto: !is_ai,
                        },
                        if is_ai { p.brand_mist } else { Color::TRANSPARENT },
                        p.bg_tint_solid,
                        if is_ai { brand_deep } else { ink2 },
                    ),
                    button(text("×").size(12.5).font(ui_font()).color(ink3))
                        .padding([3, 6])
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
                        .on_press(Message::Hub(A::PolicyRemove(name.clone()))),
                ]
                .spacing(6)
                .padding([3, 2])
                .align_y(Alignment::Center),
            );
        }
    }

    column![inbox_col, hairline_h(p), policy_col]
        .spacing(16)
        .width(Length::Fill)
        .into()
}
