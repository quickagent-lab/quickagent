//! QuickAgent Hub Contacts, Server Auto-Discovery & Friend Requests UI.
//! Follows the Pure-Paper × Tencent TIM aesthetic: zero bordered boxes, soft shadows, crisp hairlines.

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, HubDirectoryUser, HubFriendRequest, Message},
    theme::*,
    views::{hub::{hairline_h, paper_shadow_style}, semibold_font, ui_font},
    widgets::leaf_dot,
};
use iced::{
    Alignment, Color, Element, Length, Padding,
    widget::{button, column, container, row, space, text, text_input},
};

fn compact_btn<'a>(
    label: impl Into<String>,
    event: A,
    enabled: bool,
    primary: bool,
    ghost: bool,
    p: Palette,
) -> Element<'a, Message> {
    let (bg, hover, fg) = if !enabled {
        (Color::TRANSPARENT, Color::TRANSPARENT, rgba(p.ink_4))
    } else if primary {
        (rgba(p.brand), rgba(p.brand_deep), p.brand_ink)
    } else if ghost {
        (Color::TRANSPARENT, p.bg_tint_solid, rgba(p.ink_3))
    } else {
        (p.brand_mist, p.brand_soft, rgba(p.brand_deep))
    };
    button(
        text(label.into())
            .size(11.3)
            .font(if ghost { ui_font() } else { semibold_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([4, 9])
    .style(flat_button(bg, hover, fg, 7.0.into()))
    .on_press_maybe(enabled.then_some(Message::Hub(event)))
    .into()
}

/// Compact search input + online discovery entry strip at the top of the left room rail.
pub(crate) fn view_left_search_and_discovery<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let ready = !h.busy;
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let mut search_input = text_input("搜索会话或同服好友…", &h.room_filter)
        .size(12.0)
        .padding([6, 9])
        .style(borderless_input(p));
    if ready {
        search_input = search_input
            .on_input(|v| Message::Hub(A::RoomFilter(v)))
            .on_submit(Message::Hub(A::OpenContactsTab));
    }

    let search_bar = container(
        row![
            ui_icon(UiIcon::Search, 12.5, rgba(p.ink_4)),
            search_input,
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding(Padding {
        top: 0.0,
        right: 6.0,
        bottom: 0.0,
        left: 9.0,
    })
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let online_n = h.online_users.len();
    let req_n = h.friend_requests.len();
    let discover_text = if online_n > 0 {
        format!("发现 {online_n} 人在线")
    } else {
        "发现与搜好友".into()
    };

    let mut strip_row = row![
        leaf_dot(6.5, if online_n > 0 { brand } else { rgba(p.ink_4) }),
        text(discover_text)
            .size(11.6)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(if online_n > 0 { ink2 } else { ink3 }),
        space::horizontal(),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if req_n > 0 {
        strip_row = strip_row.push(
            container(
                text(format!("申请 {req_n}"))
                    .size(10.4)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([2, 7])
            .style(move |_| flat_surface(rgba(p.coral), 999.0.into())),
        );
    } else {
        strip_row = strip_row.push(
            text("加好友 →")
                .size(11.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        );
    }

    let discover_btn = button(strip_row)
        .width(Length::Fill)
        .padding([7, 10])
        .style(flat_button(
            if req_n > 0 {
                p.brand_mist
            } else {
                Color::TRANSPARENT
            },
            p.brand_mist,
            ink2,
            8.0.into(),
        ))
        .on_press_maybe(ready.then_some(Message::Hub(A::OpenContactsTab)));

    column![search_bar, discover_btn]
        .spacing(6)
        .padding(Padding {
            top: 0.0,
            right: 10.0,
            bottom: 8.0,
            left: 10.0,
        })
        .width(Length::Fill)
        .into()
}

fn view_user_row<'a>(h: &'a Hub, user: &'a HubDirectoryUser, ready: bool, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let status_line = row![
        leaf_dot(5.5, if user.online { brand } else { rgba(p.ink_4) }),
        text(if user.online { "在线" } else { "离线" })
            .size(10.6)
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(if user.online { brand_deep } else { ink3 }),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let action_el: Element<'a, Message> = match user.relation.as_str() {
        "friend" => {
            if let Some(rid) = &user.room_id {
                compact_btn("发消息", A::OpenDirectRoom(rid.clone()), ready, false, false, p)
            } else {
                text("已是好友")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3)
                    .into()
            }
        }
        "incoming" => {
            if let Some(req_id) = &user.request_id {
                compact_btn("同意", A::FriendRequestAccept(req_id.clone()), ready, true, false, p)
            } else {
                text("待确认").size(11.0).color(brand_deep).into()
            }
        }
        "outgoing" => {
            if let Some(req_id) = &user.request_id {
                compact_btn("已申请 · 撤回", A::FriendRequestDecline(req_id.clone()), ready, false, true, p)
            } else {
                text("已申请").size(11.0).color(ink3).into()
            }
        }
        "blocked" => compact_btn(
            "移出黑名单",
            A::UnblockUser(user.id.clone()),
            ready,
            false,
            true,
            p,
        ),
        _ => compact_btn(
            "+ 加好友",
            A::FriendRequestSend {
                target_id: user.id.clone(),
                name: user.name.clone(),
            },
            ready,
            false,
            false,
            p,
        ),
    };

    container(
        row![
            crate::views::hub_avatars::user_avatar(h, Some(&user.id), &user.name, 30.0, false, p),
            column![
                container(
                    text(&user.name)
                        .size(12.6)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .width(Length::Fill)
                .clip(true),
                status_line,
            ]
            .spacing(2)
            .width(Length::Fill),
            action_el,
        ]
        .spacing(9)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([6, 4])
    .width(Length::Fill)
    .into()
}

fn view_incoming_card<'a>(
    h: &'a Hub,
    req: &'a HubFriendRequest,
    ready: bool,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let mut body = column![
        row![
            crate::views::hub_avatars::user_avatar(h, Some(&req.peer_id), &req.peer_name, 32.0, false, p),
            column![
                row![
                    text(&req.peer_name)
                        .size(12.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    leaf_dot(5.5, if req.online { brand } else { rgba(p.ink_4) }),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text("申请添加你为好友")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    if !req.note.trim().is_empty() {
        body = body.push(
            container(
                text(format!("「{}」", req.note.trim()))
                    .size(11.6)
                    .line_height(1.4)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_2)),
            )
            .padding([6, 9])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        );
    }

    body = body.push(
        row![
            compact_btn(
                "同意并聊天",
                A::FriendRequestAccept(req.id.clone()),
                ready,
                true,
                false,
                p,
            ),
            compact_btn(
                "拒绝",
                A::FriendRequestDecline(req.id.clone()),
                ready,
                false,
                true,
                p,
            ),
            compact_btn(
                "拉黑",
                A::BlockUser {
                    target_id: req.peer_id.clone(),
                    name: req.peer_name.clone(),
                },
                ready,
                false,
                true,
                p,
            ),
        ]
        .spacing(6),
    );

    container(body)
        .padding([11, 12])
        .width(Length::Fill)
        .style(move |_| paper_shadow_style(p, 12.0, 2.0, 12.0))
        .into()
}

/// Full right-panel tab: search server users, manage friend requests, and browse auto-discovered online peers.
pub(crate) fn view_contacts_panel<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    // 1. Search bar + optional verification note
    let mut query_input = text_input("搜索同服用户名…", &h.directory_query)
        .size(12.4)
        .padding([7, 10])
        .style(borderless_input(p));
    if ready {
        query_input = query_input
            .on_input(|s| Message::Hub(A::ContactSearchInput(s)))
            .on_submit(Message::Hub(A::ContactSearch));
    }
    let query_box = container(query_input)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let mut note_input = text_input("好友验证附言（选填）", &h.directory_note)
        .size(11.8)
        .padding([6, 10])
        .style(borderless_input(p));
    if ready {
        note_input = note_input.on_input(|s| Message::Hub(A::ContactNoteInput(s)));
    }
    let note_box = container(note_input)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let mut col = column![
        column![
            text("搜索好友")
                .size(12.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            row![
                query_box,
                compact_btn("搜索", A::ContactSearch, ready, false, false, p),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            note_box,
        ]
        .spacing(7),
    ]
    .spacing(14)
    .width(Length::Fill);

    // Show explicit search results when a search query is active
    if !h.directory_query.trim().is_empty() {
        let mut results_col = column![
            row![
                text("搜索结果")
                    .size(12.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                compact_btn("清空", A::ContactClearSearch, ready, false, true, p),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(4);

        if let Some(dir) = &h.directory_results {
            if dir.users.is_empty() {
                results_col = results_col.push(
                    text("未找到匹配的账号，确认对方已注册此 Hub。")
                        .size(11.4)
                        .line_height(1.45)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            } else {
                for user in &dir.users {
                    results_col = results_col.push(view_user_row(h, user, ready, p));
                }
            }
        } else {
            results_col = results_col.push(
                text("按回车或点「搜索」查询全服已注册成员。")
                    .size(11.4)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        }
        col = col.push(results_col).push(hairline_h(p));
    }

    // 2. Incoming & outgoing friend requests
    if !h.friend_requests.is_empty() || !h.outgoing_requests.is_empty() {
        let mut req_col = column![
            row![
                text("好友申请")
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text(format!("{} 条待处理", h.friend_requests.len()))
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(if h.friend_requests.is_empty() {
                        ink3
                    } else {
                        rgba(p.coral)
                    }),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(8);

        for req in &h.friend_requests {
            req_col = req_col.push(view_incoming_card(h, req, ready, p));
        }

        for out in &h.outgoing_requests {
            req_col = req_col.push(
                row![
                    crate::views::hub_avatars::user_avatar(h, Some(&out.peer_id), &out.peer_name, 26.0, false, p),
                    column![
                        text(&out.peer_name)
                            .size(12.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text("已发送申请，等待对方通过")
                            .size(10.6)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(1)
                    .width(Length::Fill),
                    compact_btn(
                        "撤回",
                        A::FriendRequestDecline(out.id.clone()),
                        ready,
                        false,
                        true,
                        p,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .padding([4, 2]),
            );
        }

        col = col.push(req_col).push(hairline_h(p));
    }

    // 3. Auto-discovered live online users connected to this Hub server
    let mut online_col = column![
        row![
            leaf_dot(6.5, if h.online_users.is_empty() { rgba(p.ink_4) } else { brand }),
            text(format!("自动发现 · 当前在线 ({})", h.online_users.len()))
                .size(12.4)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            compact_btn("刷新", A::ContactSearch, ready, false, true, p),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(4);

    if h.online_users.is_empty() {
        online_col = online_col.push(
            text("暂无其他同事在线。只要同事接入同一个 Hub 服务器，就会自动出现在这里。")
                .size(11.4)
                .line_height(1.45)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    } else {
        for user in &h.online_users {
            online_col = online_col.push(view_user_row(h, user, ready, p));
        }
    }
    col = col.push(online_col);

    // 4. Offline registered accounts (when full directory was loaded with empty query)
    if h.directory_query.trim().is_empty()
        && let Some(dir) = &h.directory_results
    {
        let offline_users: Vec<&HubDirectoryUser> = dir
            .users
            .iter()
            .filter(|u| !u.online && !h.online_users.iter().any(|o| o.id == u.id))
            .collect();
        if !offline_users.is_empty() {
            let mut off_col = column![
                row![
                    text(format!("同服离线成员 · {}", offline_users.len()))
                        .size(11.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    space::horizontal(),
                    text("支持提前申请")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(4);
            for user in offline_users {
                off_col = off_col.push(view_user_row(h, user, ready, p));
            }
            col = col.push(hairline_h(p)).push(off_col);
        }
    }

    // 5. Blocklist management (unblock anytime with one click)
    if !h.blocked_users.is_empty() {
        let mut blk_col = column![
            row![
                text(format!("黑名单 · {}", h.blocked_users.len()))
                    .size(11.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.coral)),
                space::horizontal(),
                text("已拦截私聊与申请")
                    .size(10.4)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(5);
        for b in &h.blocked_users {
            blk_col = blk_col.push(
                row![
                    crate::views::hub_avatars::user_avatar(h, Some(&b.id), &b.name, 26.0, false, p),
                    text(&b.name)
                        .size(12.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    compact_btn("解除拉黑", A::UnblockUser(b.id.clone()), ready, false, true, p),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );
        }
        col = col.push(hairline_h(p)).push(blk_col);
    }

    col.into()
}
