//! QuickAgent Hub Group Chat Creation, Join-by-Code, Member Role Management
//! (Owner / Admin / Member), Ownership Transfer, Leave & Dissolve UI.

use crate::{
    app::Hub,
    icons::UiIcon,
    state::{HubAction as A, HubDevice, HubMeeting, HubRoom, Message},
    theme::*,
    views::{
        hub::{BtnKind, avatar, btn, elevated_card, hairline_h, input_field, soft_pill, tag_text},
        mono_font, semibold_font,
    },
    widgets::leaf_dot,
};
use iced::{
    Alignment, Color, Element, Length,
    widget::{button, column, container, row, space, text},
};

fn role_badge<'a>(role: &str, p: Palette) -> Option<Element<'a, Message>> {
    match role {
        "owner" => Some(soft_pill("群主", p.brand_mist, rgba(p.brand_deep))),
        "admin" => Some(soft_pill("管理员", p.ochre_soft, rgba(p.ochre))),
        _ => None,
    }
}

fn mini_action_btn<'a>(
    label: &'static str,
    action: A,
    enabled: bool,
    danger: bool,
    p: Palette,
) -> Element<'a, Message> {
    let fg = if !enabled {
        rgba(p.ink_4)
    } else if danger {
        rgba(p.coral)
    } else {
        rgba(p.brand_deep)
    };
    let hover = if danger { p.coral_soft } else { p.brand_mist };
    button(
        text(label)
            .size(10.8)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([3, 7])
    .style(flat_button(Color::TRANSPARENT, hover, fg, 6.0.into()))
    .on_press_maybe(enabled.then_some(Message::Hub(action)))
    .into()
}

/// Right-panel "建群" tab: Create a new group chat, join by 12-digit group code,
/// and accept/decline pending group invitations.
pub(crate) fn view_groups_create_join_panel<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let ready = !h.busy && !h.group_loading;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mut content = column![].spacing(14);

    // 1. Create a new named group chat
    content = content
        .push(
            column![
                text("创建群聊")
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("可随时创建多个群聊，自动成为群主，支持设置管理员、邀请成员与解散群聊。")
                    .size(11.3)
                    .line_height(1.45)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                input_field(
                    "输入群聊名称（可选，如 研发讨论群）",
                    &h.group_create_name,
                    A::GroupCreateNameInput,
                    ready,
                    p,
                ),
                row![btn(
                    if h.group_loading { "创建中…" } else { "创建新群聊" },
                    Some(UiIcon::Plus),
                    A::GroupCreateSubmit,
                    ready,
                    BtnKind::Primary,
                    p,
                )],
            ]
            .spacing(8),
        )
        .push(hairline_h(p));

    // 2. Join an existing group by 12-digit code
    content = content.push(
        column![
            text("通过群号加入群聊")
                .size(12.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            input_field("输入 12 位群号或群聊邀请链接", &h.code, A::Code, ready, p),
            row![
                btn(
                    "查找群聊",
                    Some(UiIcon::Search),
                    A::Preview,
                    ready && !h.code.trim().is_empty(),
                    BtnKind::Soft,
                    p,
                ),
                text("加入后即可参与群聊")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8),
    );

    // 3. Pending group previews & invitations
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
                        m.project.as_deref().unwrap_or("群聊邀请"),
                        p.brand_mist,
                        brand_deep,
                    ),
                    space::horizontal(),
                    text(&m.code).size(11.2).font(mono_font()).color(brand_deep),
                ]
                .align_y(Alignment::Center),
                text(format!("群主：{}", m.host))
                    .size(12.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                row![
                    btn(
                        "加入群聊",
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

    content.into()
}

/// Right-panel "群聊" tab for the currently selected group room:
/// rename, invite code & direct invite, member list with Owner/Admin management,
/// Agent roster, and Leave / Dissolve group controls.
pub(crate) fn view_group_room_panel<'a>(
    h: &'a Hub,
    room: &'a HubRoom,
    device: &'a HubDevice,
    p: Palette,
) -> Element<'a, Message> {
    let ready = !h.busy && !h.group_loading;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let details = h
        .group_details
        .as_ref()
        .filter(|d| d.room_id == room.id);
    let my_role = details
        .map(|d| d.my_role.as_str())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| {
            if room.is_owner() {
                "owner"
            } else if room.is_admin() {
                "admin"
            } else {
                "member"
            }
        });
    let is_owner = my_role == "owner";
    let is_manager = is_owner || my_role == "admin";

    let mut content = column![].spacing(14);

    // 1. Group identity & rename (Owner / Admin)
    let mut header_row = row![
        text("群聊信息")
            .size(12.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        space::horizontal(),
    ]
    .align_y(Alignment::Center);
    if let Some(badge) = role_badge(my_role, p) {
        header_row = header_row.push(badge);
    } else {
        header_row = header_row.push(tag_text("成员", ink3));
    }

    let mut info_col = column![header_row].spacing(8);
    if is_manager {
        info_col = info_col
            .push(input_field(
                "修改群聊名称（1–60 字）",
                &h.project,
                A::Project,
                ready,
                p,
            ))
            .push(row![btn(
                "保存群名",
                Some(UiIcon::Check),
                A::SetProject,
                ready && !h.project.trim().is_empty(),
                BtnKind::Soft,
                p,
            )]);
    } else {
        info_col = info_col.push(
            text(&room.name)
                .size(13.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        );
    }
    content = content.push(info_col).push(hairline_h(p));

    // 2. Invite code & direct member invite (Owner / Admin)
    if is_manager {
        let active_code = details
            .and_then(|d| d.code.as_deref())
            .or(room.invite_code.as_deref());
        let mut invite_col = column![
            row![
                text("群号与邀请")
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                mini_action_btn(
                    "刷新群号",
                    A::GroupRefreshCode(room.id.clone()),
                    ready,
                    false,
                    p,
                ),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(8);

        if let Some(code) = active_code {
            invite_col = invite_col.push(
                row![
                    container(text(code).size(13.8).font(mono_font()).color(brand_deep))
                        .padding([6, 10])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.brand_mist, 8.0.into())),
                    btn(
                        "复制",
                        Some(UiIcon::Copy),
                        A::GroupCopyCode(code.to_owned()),
                        true,
                        BtnKind::Ghost,
                        p,
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        } else {
            invite_col = invite_col.push(
                text("群号已失效，点击上方「刷新群号」生成新的 7 天有效群号。")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        }

        invite_col = invite_col.push(
            row![
                input_field(
                    "输入同事账号直接拉入群",
                    &h.group_invite_name,
                    A::GroupInviteMemberInput,
                    ready,
                    p,
                ),
                btn(
                    "拉入",
                    None,
                    A::GroupInviteMemberSubmit(room.id.clone()),
                    ready && !h.group_invite_name.trim().is_empty(),
                    BtnKind::Primary,
                    p,
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );

        content = content.push(invite_col).push(hairline_h(p));
    }

    // 3. Members roster with Owner / Admin / Member controls
    let member_count = details.map(|d| d.members.len()).unwrap_or(room.members);
    let mut member_section = column![
        row![
            text("群成员")
                .size(12.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            text(format!("{member_count} 人"))
                .size(11.2)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            mini_action_btn(
                if h.group_loading { "加载中" } else { "刷新" },
                A::GroupLoadMembers(room.id.clone()),
                ready,
                false,
                p,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(6);

    if let Some(d) = details {
        for m in &d.members {
            let is_me = m.id == device.id;
            let mut top_line = row![
                avatar(&m.name, 26.0, is_me, p),
                column![
                    row![
                        text(&m.name)
                            .size(12.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        if m.online {
                            Element::from(leaf_dot(5.5, brand))
                        } else {
                            Element::from(space::horizontal().width(0))
                        },
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                    text(if is_me {
                        "我"
                    } else if m.online {
                        "在线"
                    } else {
                        "离线"
                    })
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                ]
                .spacing(1),
                space::horizontal(),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if let Some(badge) = role_badge(&m.role, p) {
                top_line = top_line.push(badge);
            }

            let mut item_col = column![top_line].spacing(4);

            // Role management actions for other members
            if !is_me {
                let mut ops = row![].spacing(4).align_y(Alignment::Center);
                let mut has_ops = false;
                if is_owner && m.role != "owner" {
                    has_ops = true;
                    let make_admin = m.role != "admin";
                    ops = ops.push(mini_action_btn(
                        if make_admin { "设管理员" } else { "取消管理" },
                        A::GroupSetAdmin {
                            room_id: room.id.clone(),
                            target_id: m.id.clone(),
                            is_admin: make_admin,
                        },
                        ready,
                        false,
                        p,
                    ));
                    let xfer_key = format!("transfer:{}", m.id);
                    if h.group_confirm.as_deref() == Some(xfer_key.as_str()) {
                        ops = ops
                            .push(mini_action_btn(
                                "确认转让",
                                A::GroupTransferOwner {
                                    room_id: room.id.clone(),
                                    target_id: m.id.clone(),
                                },
                                ready,
                                true,
                                p,
                            ))
                            .push(mini_action_btn(
                                "取消",
                                A::GroupConfirmAction(None),
                                true,
                                false,
                                p,
                            ));
                    } else {
                        ops = ops.push(mini_action_btn(
                            "转群主",
                            A::GroupConfirmAction(Some(xfer_key)),
                            ready,
                            false,
                            p,
                        ));
                    }
                    ops = ops.push(mini_action_btn(
                        "移出",
                        A::GroupKick {
                            room_id: room.id.clone(),
                            target_id: m.id.clone(),
                        },
                        ready,
                        true,
                        p,
                    ));
                } else if my_role == "admin" && m.role == "member" {
                    has_ops = true;
                    ops = ops.push(mini_action_btn(
                        "移出群聊",
                        A::GroupKick {
                            room_id: room.id.clone(),
                            target_id: m.id.clone(),
                        },
                        ready,
                        true,
                        p,
                    ));
                }
                if has_ops {
                    item_col = item_col.push(row![space::horizontal().width(34), ops]);
                }
            }

            member_section = member_section.push(
                container(item_col)
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
            );
        }
    } else {
        member_section = member_section.push(
            text(if h.group_loading {
                "正在加载群成员…"
            } else {
                "点击上方「刷新」查看群成员与管理权限。"
            })
            .size(11.3)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        );
    }

    content = content.push(member_section).push(hairline_h(p));

    // 4. Agent roster in group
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
                .size(11.3)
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
                if selected {
                    p.brand_mist
                } else {
                    Color::TRANSPARENT
                },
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
        BtnKind::Soft,
        p,
    )]
    .spacing(6);
    if mine {
        my_btns = my_btns.push(btn(
            "移出",
            None,
            A::SetAgent(false),
            ready,
            BtnKind::DangerSoft,
            p,
        ));
    }

    content = content
        .push(agent_list)
        .push(
            column![
                input_field("输入我的 Agent 名称", &h.agent_name, A::AgentName, ready, p),
                my_btns,
            ]
            .spacing(8),
        )
        .push(hairline_h(p));

    // 5. Danger zone: Dissolve group (Owner) or Leave group (Non-owner)
    let danger_block: Element<'a, Message> = if is_owner {
        if h.group_confirm.as_deref() == Some("dissolve") {
            container(
                column![
                    text("确认永久解散该群聊？")
                        .size(12.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                    text("群消息、群云盘记录和成员关系将被永久删除且无法恢复。")
                        .size(11.0)
                        .line_height(1.4)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    row![
                        btn(
                            "确认解散",
                            Some(UiIcon::Trash),
                            A::GroupDissolve(room.id.clone()),
                            ready,
                            BtnKind::Danger,
                            p,
                        ),
                        btn(
                            "取消",
                            None,
                            A::GroupConfirmAction(None),
                            true,
                            BtnKind::Ghost,
                            p,
                        ),
                    ]
                    .spacing(8),
                ]
                .spacing(8),
            )
            .padding(10)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.coral_soft, 10.0.into()))
            .into()
        } else {
            column![
                row![btn(
                    "解散群聊",
                    Some(UiIcon::Trash),
                    A::GroupConfirmAction(Some("dissolve".into())),
                    ready,
                    BtnKind::DangerSoft,
                    p,
                )],
                text("如需保留群聊，可先在上方成员列表中将群主转让给其他成员后再退出。")
                    .size(10.8)
                    .line_height(1.4)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(6)
            .into()
        }
    } else if h.group_confirm.as_deref() == Some("leave") {
        container(
            column![
                text("确认退出该群聊？")
                    .size(12.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
                row![
                    btn(
                        "确认退出",
                        None,
                        A::GroupLeave(room.id.clone()),
                        ready,
                        BtnKind::Danger,
                        p,
                    ),
                    btn(
                        "取消",
                        None,
                        A::GroupConfirmAction(None),
                        true,
                        BtnKind::Ghost,
                        p,
                    ),
                ]
                .spacing(8),
            ]
            .spacing(8),
        )
        .padding(10)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.coral_soft, 10.0.into()))
        .into()
    } else {
        row![btn(
            "退出群聊",
            Some(UiIcon::Close),
            A::GroupConfirmAction(Some("leave".into())),
            ready,
            BtnKind::DangerSoft,
            p,
        )]
        .into()
    };

    content = content.push(danger_block);
    content.into()
}
