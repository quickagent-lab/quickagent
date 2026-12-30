//! Pure-Paper × TIM UI views for Hub live session sharing:
//! - Borderless floating top status & kill-switch bar over main chat
//! - Minimal room live-share strip (no heavy tinted banners)
//! - Clean pure-paper Guest live collaborative session stage

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, HubRoom, HubShareMode, Message},
    theme::*,
    views::{
        bold_font,
        hub::{hairline_h, paper_shadow_style},
        mono_font, semibold_font,
    },
    widgets::leaf_dot,
};
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Shadow, Vector,
    widget::{button, column, container, opaque, row, scrollable, space, text, text_input},
};

fn share_tag<'a>(label: impl Into<String>, fg: Color) -> Element<'a, Message> {
    text(label.into())
        .size(11.0)
        .font(semibold_font())
        .wrapping(text::Wrapping::None)
        .shaping(text::Shaping::Advanced)
        .color(fg)
        .into()
}

fn share_btn<'a>(
    label: impl Into<String>,
    icon: Option<UiIcon>,
    event: A,
    bg: Color,
    hover: Color,
    fg: Color,
) -> Element<'a, Message> {
    let mut inner = row![].spacing(5).align_y(Alignment::Center);
    if let Some(ic) = icon {
        inner = inner.push(ui_icon(ic, 12.5, fg));
    }
    inner = inner.push(
        text(label.into())
            .size(12.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    );
    button(inner)
        .padding([6, 10])
        .style(flat_button(bg, hover, fg, 8.0.into()))
        .on_press(Message::Hub(event))
        .into()
}

/// Always-visible borderless soft-shadow floating status bar over main chat while sharing.
pub(crate) fn view_host_share_overlay(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    let host = h.host_share.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let is_control = host.mode == HubShareMode::Control;
    let accent = if is_control { coral } else { brand };

    let status_text = if host.guests.is_empty() && host.connected {
        format!("已共享到「{}」· 等待同事进入", host.room_name)
    } else {
        format!("「{}」· {} 位同事在线", host.room_name, host.guests.len())
    };

    let top_row = row![
        leaf_dot(7.5, accent),
        share_tag(
            if is_control { "协作操控中" } else { "实时共享 · 仅观看" },
            if is_control { coral } else { brand_deep },
        ),
        text(status_text)
            .size(12.2)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        space::horizontal(),
        share_btn(
            if is_control { "切回仅观看" } else { "允许协作" },
            None,
            A::ShareSetMode(if is_control {
                HubShareMode::Observe
            } else {
                HubShareMode::Control
            }),
            Color::TRANSPARENT,
            p.bg_tint_solid,
            ink2,
        ),
        share_btn(
            "结束共享",
            Some(UiIcon::Close),
            A::ShareStop,
            p.coral_soft,
            p.coral_soft,
            coral,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut card_col = column![top_row].spacing(8);

    if let Some((_, preview)) = &host.remote_draft {
        card_col = card_col.push(
            row![
                leaf_dot(6.0, brand),
                text(preview)
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }

    for (gid, gname) in &host.pending_requests {
        card_col = card_col.push(hairline_h(p)).push(
            row![
                text(format!("「{gname}」申请协作操控你的当前会话"))
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                share_btn(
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
                share_btn(
                    "拒绝",
                    None,
                    A::ShareDismissRequest(gid.clone()),
                    Color::TRANSPARENT,
                    p.bg_tint_solid,
                    ink2,
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    let bar = opaque(
        container(card_col)
            .padding([10, 16])
            .width(Length::Fixed(660.0))
            .style(move |_| paper_shadow_style(p, 14.0, 6.0, 22.0)),
    );

    Some(
        container(bar)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 10.0,
                right: 16.0,
                bottom: 0.0,
                left: 16.0,
            })
            .into(),
    )
}

/// Clean minimal live session share strip rendered at the top of a Hub room.
pub(crate) fn view_room_share_cards<'a>(
    h: &'a Hub,
    room: &'a HubRoom,
    p: Palette,
) -> Option<Element<'a, Message>> {
    if room.shares.is_empty() {
        return None;
    }
    let me = h.device.as_ref().map(|d| d.id.as_str()).unwrap_or("");
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let mut list = column![].spacing(4).width(Length::Fill);
    for sh in &room.shares {
        let is_mine = sh.host_id == me;
        let is_control = sh.mode == HubShareMode::Control;
        let mut r = row![
            leaf_dot(6.5, if is_control { coral } else { brand }),
            share_tag(
                if is_control { "可协作" } else { "仅观看" },
                if is_control { coral } else { brand_deep },
            ),
            text(format!("{} 共享了会话「{}」", sh.host_name, sh.title))
                .size(12.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if !sh.workspace.is_empty() {
            r = r.push(text(&sh.workspace).size(11.0).font(mono_font()).color(ink3));
        }
        r = r.push(space::horizontal());
        if is_mine {
            r = r.push(share_btn(
                "结束共享",
                Some(UiIcon::Close),
                A::ShareStop,
                p.coral_soft,
                p.coral_soft,
                coral,
            ));
        } else {
            r = r.push(share_btn(
                if is_control { "进入协作" } else { "进入观看" },
                Some(UiIcon::ArrowRight),
                A::ShareJoin {
                    room_id: room.id.clone(),
                    share_id: sh.share_id.clone(),
                },
                p.brand_mist,
                p.brand_soft,
                brand_deep,
            ));
        }

        list = list.push(
            container(r)
                .padding([7, 20])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 0.0.into())),
        );
    }

    Some(list.into())
}

/// Guest live collaborative view rendered inside the Hub center stage on pure paper.
pub(crate) fn view_guest_share_stage(h: &Hub, p: Palette) -> Element<'_, Message> {
    let Some(guest) = h.guest_share.as_ref() else {
        return space().into();
    };
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let running = guest.snapshot.status == "running";
    let header = row![
        share_btn(
            "← 返回聊天",
            None,
            A::ShareLeave,
            Color::TRANSPARENT,
            p.bg_tint_solid,
            ink2,
        ),
        share_tag(
            if guest.can_control { "协作操控中" } else { "仅观看" },
            if guest.can_control { coral } else { brand_deep },
        ),
        container(
            column![
                text(format!("{} · {}", guest.host_name, guest.title))
                    .size(13.5)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(if guest.workspace.is_empty() {
                    guest.status_msg.clone()
                } else {
                    format!("工作区 {} · {}", guest.workspace, guest.status_msg)
                })
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            ]
            .spacing(1)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .clip(true),
        share_tag(
            if running { "● AI 执行中" } else { "实时同步" },
            if running { brand_deep } else { ink3 },
        ),
    ]
    .spacing(10)
    .padding(Padding::from([10, 18]))
    .align_y(Alignment::Center);

    let mut feed = column![]
        .spacing(14)
        .padding(Padding::from([16, 22]))
        .width(Length::Fill);

    if guest.snapshot.blocks.is_empty() {
        feed = feed.push(
            container(
                text("已接入实时会话，等待对方对话内容同步…")
                    .size(13.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([36, 12])
            .width(Length::Fill)
            .align_x(Alignment::Center),
        );
    }

    for blk in &guest.snapshot.blocks {
        match blk.role.as_str() {
            "user" => {
                let bubble = container(
                    text(&blk.text)
                        .size(13.2)
                        .line_height(1.52)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([10, 14])
                .max_width(520.0)
                .style(move |_| container::Style {
                    background: Some(p.bg_user.into()),
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: 12.0.into(),
                    },
                    shadow: Shadow {
                        color: Color::from_rgba(0.05, 0.09, 0.14, if dark { 0.22 } else { 0.04 }),
                        offset: Vector::new(0.0, 1.5),
                        blur_radius: 8.0,
                    },
                    ..Default::default()
                });
                feed = feed.push(
                    row![
                        space::horizontal(),
                        column![
                            text(&blk.label)
                                .size(10.8)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                            bubble,
                        ]
                        .spacing(4)
                        .align_x(Alignment::End),
                    ]
                    .width(Length::Fill),
                );
            }
            "tool" => {
                let st_fg = if blk.status == "running" {
                    brand_deep
                } else if blk.status == "error" || blk.status == "failed" {
                    coral
                } else {
                    ink3
                };
                let mut tcol = column![
                    row![
                        leaf_dot(5.5, st_fg),
                        text(&blk.label)
                            .size(11.5)
                            .font(semibold_font())
                            .color(ink2),
                        text(&blk.status)
                            .size(10.5)
                            .font(mono_font())
                            .color(st_fg),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                ]
                .spacing(4);
                if !blk.text.trim().is_empty() {
                    tcol = tcol.push(text(&blk.text).size(11.5).font(mono_font()).color(ink2));
                }
                feed = feed.push(
                    container(tcol)
                        .padding([8, 12])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
                );
            }
            "error" => {
                feed = feed.push(
                    container(
                        text(&blk.text)
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([8, 12])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                );
            }
            _ => {
                let mut acol = column![
                    row![
                        text(&blk.label)
                            .size(11.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        if blk.streaming {
                            share_tag("生成中…", brand_deep)
                        } else {
                            space().width(0).into()
                        },
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    text(&blk.text)
                        .size(13.2)
                        .line_height(1.56)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(5);
                if blk.text.is_empty() {
                    acol = acol.push(text("…").size(12.0).color(ink3));
                }
                feed = feed.push(
                    container(acol)
                        .padding([11, 15])
                        .width(Length::Fill)
                        .style(move |_| paper_shadow_style(p, 12.0, 2.0, 11.0)),
                );
            }
        }
    }

    let mut stage = column![
        header,
        hairline_h(p),
        scrollable(feed)
            .anchor_bottom()
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    let typing_text = if !guest.snapshot.host_draft.trim().is_empty() {
        Some(format!("{} 正在输入：{}", guest.host_name, guest.snapshot.host_draft))
    } else {
        guest
            .remote_draft
            .as_ref()
            .map(|(who, t)| format!("{who} 正在输入：{t}"))
    };
    if let Some(typing) = typing_text {
        stage = stage.push(hairline_h(p)).push(
            container(
                row![
                    leaf_dot(6.0, brand),
                    text(typing)
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 20])
            .width(Length::Fill),
        );
    }

    let footer: Element<'_, Message> = if guest.can_control {
        let input = text_input("输入指令，实时同步并发送到对方会话执行…", &guest.draft)
            .size(13.0)
            .padding([9, 12])
            .style(borderless_input(p))
            .on_input(|v| Message::Hub(A::ShareGuestDraft(v)))
            .on_submit(Message::Hub(A::ShareGuestSend));
        let can_send = !guest.draft.trim().is_empty();
        let mut bar_row = row![
            container(input)
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if running {
            bar_row = bar_row.push(share_btn(
                "停止",
                None,
                A::ShareGuestStop,
                p.coral_soft,
                p.coral_soft,
                coral,
            ));
        }
        bar_row = bar_row.push(
            button(
                row![
                    ui_icon(
                        UiIcon::ArrowUp,
                        13.0,
                        if can_send { p.brand_ink } else { rgba(p.ink_4) },
                    ),
                    text(if running { "插话" } else { "发送" })
                        .size(12.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if can_send { p.brand_ink } else { rgba(p.ink_4) }),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([8, 14])
            .style(flat_button(
                if can_send { brand } else { p.bg_tint_solid },
                if can_send { brand_deep } else { p.bg_tint_solid },
                if can_send { p.brand_ink } else { rgba(p.ink_4) },
                9.0.into(),
            ))
            .on_press_maybe(can_send.then_some(Message::Hub(A::ShareGuestSend))),
        );

        column![
            hairline_h(p),
            container(
                column![
                    bar_row,
                    text("你输入的内容会实时同步给分享方查看；高危工具审批权始终保留在分享方本机。")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6),
            )
            .padding([10, 20])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 0.0.into())),
        ]
        .into()
    } else {
        column![
            hairline_h(p),
            container(
                column![
                    row![
                        container(
                            text_input("仅观看模式：可在此给对方发建议/消息（对方会弹通知窗）…", &guest.observe_draft)
                                .size(12.5)
                                .padding([8, 11])
                                .style(borderless_input(p))
                                .on_input(|v| Message::Hub(A::ShareObserveDraft(v)))
                                .on_submit(Message::Hub(A::ShareObserveSend)),
                        )
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
                        share_btn(
                            "发消息",
                            Some(UiIcon::ArrowUp),
                            A::ShareObserveSend,
                            p.brand_mist,
                            p.brand_soft,
                            brand_deep,
                        ),
                        share_btn(
                            if guest.requested_control {
                                "已申请操控"
                            } else {
                                "申请操控权"
                            },
                            Some(UiIcon::ArrowRight),
                            A::ShareRequestControl,
                            brand,
                            brand_deep,
                            p.brand_ink,
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text("只读模式不会干扰对方执行；发出的消息会以应用内通知弹窗提醒对方，点击即进入聊天。")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6),
            )
            .padding([10, 20])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 0.0.into())),
        ]
        .into()
    };

    stage = stage.push(footer);
    stage.into()
}
