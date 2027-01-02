//! Built-in Engineering Workbenches in Pure-Paper Flat Poster Style:
//! 1. Blueprint Workbench (interactive Canvas + MiniMap + Inspector + Playbooks + Inbox)
//! 2. Git Workbench (Commit Graph Canvas + Working Tree Stage/Commit/Branch/Stash + Recursive Files)
//! 3. Daily Report Workbench (Monthly Calendar + History Load/Update + 3-Part Editor + Guide + Auth)

use crate::icons::{DockIcon, UiIcon, dock_icon, ui_icon};
use crate::kernel::workspace_basename;
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, ui_font,
};
use crate::widgets::leaf_dot;
use iced::widget::canvas::Canvas;
use iced::widget::{
    button, column, container, row, space, text, text_editor, text_input,
};
use iced::{
    Alignment, Color, Element, Length, Padding,
};

use super::blueprint_drawer::*;
use super::blueprint_graph::*;
use super::daily_report::daily_editor_style;

pub fn view_blueprint<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let tab = app.blueprint.tab.unwrap_or(BlueprintTab::Canvas);
    let ws = app.active_workspace();
    let chat_graph_workspace = app
        .tasks
        .iter()
        .find(|task| task.is_chat())
        .and_then(|task| task.workspace.clone())
        .filter(|s| !s.trim().is_empty());
    let graph_workspace = if !app.blueprint.workspace_root.trim().is_empty() {
        app.blueprint.workspace_root.clone()
    } else if matches!(app.sidebar_mode, SidebarMode::Chat) {
        chat_graph_workspace.clone().unwrap_or_else(|| ws.clone())
    } else {
        ws.clone()
    };
    let is_chat_graph = chat_graph_workspace
        .as_deref()
        .is_some_and(|root| root == graph_workspace);
    let ws_name = if is_chat_graph {
        "个人知识图谱".to_string()
    } else if graph_workspace.trim().is_empty() {
        "未选择知识空间".to_string()
    } else {
        workspace_basename(&graph_workspace)
    };

    let kg_nodes_count = app
        .blueprint
        .kg
        .as_ref()
        .map(|k| k.kg.nodes.len())
        .unwrap_or(0);
    let modules_count = app
        .blueprint
        .kg
        .as_ref()
        .map(|k| k.modules.len())
        .unwrap_or(0);

    // 1. Left Blueprint Navigation Rail (Knowledge Spaces + Unified KG Namespaces + Executable JS Modules)
    let mut rail_col = column![].spacing(14);

    // Knowledge Spaces section (projects + personal/chat graph)
    let space_count = app.projects.len() + usize::from(chat_graph_workspace.is_some());
    if space_count > 0 {
        let mut pcol = column![
            row![
                typo::eyebrow("知识空间", p),
                space::horizontal(),
                container(
                    text(space_count.to_string())
                        .size(11.0)
                        .font(mono_font())
                        .color(ink3),
                )
                .padding([1, 7])
                .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(4);

        if let Some(chat_root) = chat_graph_workspace.as_ref() {
            let active = *chat_root == graph_workspace;
            pcol = pcol.push(
                button(
                    row![
                        ui_icon(UiIcon::Chat, 13.5, if active { brand } else { ink3 }),
                        text("个人 / 聊天图谱")
                            .size(12.0)
                            .font(if active { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if active { ink1 } else { ink2 }),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([6, 9])
                .style(flat_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    9.0.into(),
                ))
                .on_press(Message::BlueprintSelectWorkspace(chat_root.clone())),
            );
        }
        for prj in &app.projects {
            let active = prj.path == graph_workspace;
            let name = if prj.title.trim().is_empty() {
                workspace_basename(&prj.path)
            } else {
                prj.title.clone()
            };
            pcol = pcol.push(
                button(
                    row![
                        ui_icon(UiIcon::Folder, 13.5, if active { brand } else { ink3 }),
                        text(name)
                            .size(12.0)
                            .font(if active { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if active { ink1 } else { ink2 }),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([6, 9])
                .style(flat_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    9.0.into(),
                ))
                .on_press(Message::BlueprintSelectWorkspace(prj.path.clone())),
            );
        }
        rail_col = rail_col.push(pcol);
    }

    // Unified Knowledge Graph & Namespaces section
    {
        let kg_all_active =
            tab == BlueprintTab::Canvas && app.blueprint.active_namespace.is_empty();
        let mut kg_col = column![
            row![
                typo::eyebrow("知识图谱", p),
                space::horizontal(),
                container(
                    text(kg_nodes_count.to_string())
                        .size(11.0)
                        .font(mono_font())
                        .color(if kg_all_active { brand_deep } else { ink3 }),
                )
                .padding([1, 7])
                .style(move |_| {
                    flat_surface(
                        if kg_all_active { p.brand_soft } else { p.bg_paper },
                        999.0.into(),
                    )
                }),
            ]
            .align_y(Alignment::Center),
            button(
                row![
                    leaf_dot(6.5, if kg_all_active { brand } else { rgba(p.ink_4) }),
                    text("全部知识实体")
                        .size(13.0)
                        .line_height(1.45)
                        .font(if kg_all_active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if kg_all_active { ink1 } else { ink2 }),
                ]
                .spacing(7)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([6, 9])
            .style(flat_button(
                if kg_all_active { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                9.0.into(),
            ))
            .on_press(Message::BlueprintSelectKg(String::new())),
        ]
        .spacing(4);

        if let Some(kg) = &app.blueprint.kg {
            for ns in &kg.kg.namespaces {
                let ns_active =
                    tab == BlueprintTab::Canvas && app.blueprint.active_namespace == *ns;
                let ns_count = kg
                    .kg
                    .nodes
                    .iter()
                    .filter(|n| n.namespace == *ns)
                    .count();
                kg_col = kg_col.push(
                    button(
                        row![
                            text("›")
                                .size(11.0)
                                .color(if ns_active { brand_deep } else { ink3 }),
                            text(ns.clone())
                                .size(11.4)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(if ns_active { ink1 } else { ink2 })
                                .width(Length::Fill),
                            text(ns_count.to_string())
                                .size(10.0)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([4, 9])
                    .style(flat_button(
                        if ns_active { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::BlueprintSelectKg(ns.clone())),
                );
            }
        }
        rail_col = rail_col.push(kg_col);
    }

    // Executable JS Blueprint Modules section
    {
        let mut mcol = column![
            row![
                typo::eyebrow("可复用过程库 (JS)", p),
                space::horizontal(),
                container(
                    text(modules_count.to_string())
                        .size(11.0)
                        .font(mono_font())
                        .color(ink3),
                )
                .padding([1, 7])
                .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                button(ui_icon(UiIcon::Plus, 13.0, brand_deep))
                    .padding([2, 4])
                    .style(ghost_button(brand_deep, ink1))
                    .on_press(Message::BlueprintOpenModule(None)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        ]
        .spacing(4);

        let record_desktop_skill_prompt = "我想把一段常用的电脑桌面操作保存成可复用的个人桌面技能（BP.user.desktop.*）。请先简短问我想自动化什么操作以及需要哪些可变参数，演示验证无误后调用 desktop.save_skill 保存到我的个人技能库。".to_owned();
        mcol = mcol.push(
            button(
                row![
                    ui_icon(UiIcon::Plus, 12.0, brand_deep),
                    text("录制桌面技能")
                        .size(11.4)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                    space::horizontal(),
                    text("AI 引导")
                        .size(10.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([6, 9])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                8.0.into(),
            ))
            .on_press(Message::BlueprintAgentSend(Some(record_desktop_skill_prompt))),
        );

        if let Some(kg) = &app.blueprint.kg {
            if kg.modules.is_empty() {
                mcol = mcol.push(
                    text("暂无过程模块（点击 + 新建）")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            } else {
                for m in &kg.modules {
                    let active = tab == BlueprintTab::Modules
                        && app.blueprint.selected_module_ns.as_deref() == Some(m.namespace.as_str());
                    let (badge_label, display_ns) = if let Some(rest) = m.namespace.strip_prefix("user.desktop.") {
                        ("桌面", rest.to_string())
                    } else if let Some(rest) = m.namespace.strip_prefix("user.") {
                        ("个人", rest.to_string())
                    } else {
                        ("JS", m.namespace.clone())
                    };
                    mcol = mcol.push(
                        button(
                            row![
                                container(
                                    text(badge_label)
                                        .size(9.0)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(brand_deep),
                                )
                                .padding([1, 5])
                                .style(move |_| flat_surface(p.brand_soft, 4.0.into())),
                                text(display_ns)
                                    .size(11.4)
                                    .font(mono_font())
                                    .wrapping(text::Wrapping::None)
                                    .color(if active { ink1 } else { ink2 })
                                    .width(Length::Fill),
                                text(format!("{} 类", m.class_names.len()))
                                    .size(9.8)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([5, 8])
                        .style(flat_button(
                            if active { p.bg_paper } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::BlueprintOpenModule(Some(m.namespace.clone()))),
                    );
                }
            }
        }
        rail_col = rail_col.push(mcol);
    }

    let left_rail = container(
        column![
            container(
                row![
                    dock_icon(DockIcon::Workbench, 16.0, brand),
                    text("蓝图与过程库")
                        .size(14.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(48.0))
            .align_y(Alignment::Center),
            paper_scroll(rail_col, p).height(Length::Fill),
        ]
        .spacing(4)
        .height(Length::Fill),
    )
    .width(Length::Fixed(app.splits.blueprint_left_width))
    .height(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: 12.0,
        bottom: 14.0,
        left: 14.0,
    })
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    // 2. Right Top 52px Header (matching CodexHeader & GitHeader)
    let seg_btn = |target: BlueprintTab, label: &'static str| {
        let active = tab == target;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([4, 11])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            if active { p.bg_paper } else { p.bg_tint_hover },
            ink1,
            7.0.into(),
        ))
        .on_press(Message::SelectBlueprintTab(target))
    };

    let mode_switch = container(
        row![
            seg_btn(BlueprintTab::Canvas, "关系图谱"),
            seg_btn(BlueprintTab::Modules, "JS 过程库"),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    let top_title = row![
        ui_icon(UiIcon::Folder, 14.5, brand_deep),
        text(ws_name.clone()).size(13.0).font(semibold_font())
            .shaping(text::Shaping::Advanced).color(ink1),
    ].spacing(7).align_y(Alignment::Center);
    let header_actions = row![
        button(text("自动排版").size(11.5).shaping(text::Shaping::Advanced).color(ink2))
            .padding([5, 11]).style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::BlueprintAutoLayout),
        button(text("校验图谱").size(11.5).wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced).color(ink2))
            .padding([5, 11]).style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::BlueprintVerify),
        button(row![
            ui_icon(UiIcon::Chat, 12.5, if app.blueprint.agent.open { p.brand_ink } else { brand_deep }),
            text("图谱助手").size(11.5).font(semibold_font()).wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if app.blueprint.agent.open { p.brand_ink } else { brand_deep }),
        ].spacing(5).align_y(Alignment::Center))
            .padding([5, 12]).style(flat_button(
                if app.blueprint.agent.open { brand } else { p.brand_soft },
                if app.blueprint.agent.open { brand_deep } else { p.bg_tint_hover },
                if app.blueprint.agent.open { p.brand_ink } else { brand_deep }, capsule_cut_radius(),
            )).on_press(Message::BlueprintToggleAgentDock),
        leaf_primary_btn("刷新", p, Message::LoadBlueprint),
    ].spacing(8).align_y(Alignment::Center);
    let top_header_body: Element<'a, Message> = if app.window_width < 1100.0 {
        column![
            row![top_title, space::horizontal(), mode_switch].align_y(Alignment::Center),
            row![space::horizontal(), header_actions].align_y(Alignment::Center),
        ].spacing(2).width(Length::Fill).into()
    } else {
        row![top_title, mode_switch, space::horizontal(), header_actions]
            .spacing(10).align_y(Alignment::Center).width(Length::Fill).into()
    };
    let top_header = container(top_header_body)
        .height(Length::Fixed(if app.window_width < 1100.0 { 72.0 } else { 52.0 }))
        .width(Length::Fill)
        .padding(Padding::from([0, 18]))
        .align_y(Alignment::Center);

    // 3. Main Content Body per Tab
    let body: Element<'a, Message> = match tab {
        BlueprintTab::Canvas => {
            if let Some(kg) = app.blueprint.kg.as_ref().filter(|k| !k.kg.nodes.is_empty()) {
                let highlight_toggle: Element<'a, Message> =
                    if let Some(highlight) = &app.blueprint.highlight_turn {
                        let label = if app.blueprint.highlight_enabled {
                            format!("清除第 {} 轮高亮", highlight.turn)
                        } else {
                            format!("高亮第 {} 轮", highlight.turn)
                        };
                        button(text(label).size(10.8).font(semibold_font()))
                            .padding([4, 8])
                            .style(flat_button(
                                if app.blueprint.highlight_enabled { p.ochre_soft } else { p.bg_tint_solid },
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::ToggleBlueprintTurnHighlight)
                            .into()
                    } else {
                        space().into()
                    };
                let zoom_summary = text(format!("{} 个实体 · {} 条关系", kg.kg.nodes.len(), kg.kg.edges.len()))
                    .size(11.2).wrapping(text::Wrapping::None).shaping(text::Shaping::Advanced).color(ink3);
                let scope_filter = container(
                    text_input("筛选类型 / 领域 / 标签", &app.blueprint.scope_query)
                        .on_input(|value| Message::BlueprintFieldChanged(BlueprintField::ScopeQuery, value))
                        .size(11.0)
                        .padding([3, 2])
                        .style(borderless_input(p)),
                )
                .padding([2, 9])
                .width(Length::Fixed(192.0))
                .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));
                let reset_view = button(text("重置视角").size(11.0).wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced).color(ink2))
                    .padding([3, 9]).style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                    .on_press(Message::BlueprintResetView);
                let zoom_out = button(text("−").size(13.0).color(ink2)).padding([3, 9])
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                    .on_press(Message::BlueprintZoom((app.blueprint.zoom - 0.15).max(0.45)));
                let zoom_label = text(format!("{:.0}%", app.blueprint.zoom * 100.0)).size(11.0).font(mono_font()).color(ink3);
                let zoom_in = button(text("+").size(13.0).color(ink2)).padding([3, 9])
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                    .on_press(Message::BlueprintZoom((app.blueprint.zoom + 0.15).min(2.0)));
                let zoom_bar: Element<'a, Message> = if app.window_width < 1100.0 {
                    column![
                        row![zoom_summary, scope_filter].spacing(6).width(Length::Fill),
                        row![highlight_toggle, reset_view, space::horizontal(), zoom_out, zoom_label, zoom_in]
                            .spacing(6).align_y(Alignment::Center),
                    ].spacing(4).into()
                } else {
                    row![zoom_summary, scope_filter, space::horizontal(), highlight_toggle, reset_view, zoom_out, zoom_label, zoom_in]
                        .spacing(6).align_y(Alignment::Center).into()
                };

                let right_drawer: Element<'a, Message> = if app.blueprint.agent.open {
                    view_blueprint_agent_dock(app, p)
                } else {
                    view_blueprint_inspector_drawer(app, kg, p)
                };

                let mut canvas_col = column![zoom_bar].spacing(8).height(Length::Fill);

                if !kg.module_errors.is_empty() {
                    canvas_col = canvas_col.push(
                        container(
                            row![
                                text(format!(
                                    "JS 模块解析错误 ({}): {}",
                                    kg.module_errors.len(),
                                    kg.module_errors.first().cloned().unwrap_or_default()
                                ))
                                .size(11.2)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(coral)
                                .width(Length::Fill),
                            ]
                            .align_y(Alignment::Center),
                        )
                        .padding([7, 12])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                    );
                }

                if let Some(pair) = kg.kg.similar_pairs.first() {
                    let merge_prompt = format!(
                        "知识图谱检测到相似类 {} 与 {}（原因：{}），请检查是否需要合并或抽取基类，并更新对应 JS 蓝图模块。",
                        pair.a, pair.b, pair.reason
                    );
                    let ochre = rgba(p.ochre);
                    canvas_col = canvas_col.push(
                        container(
                            row![
                                leaf_dot(6.0, ochre),
                                text(format!(
                                    "相似类提示 ({})：{} ↔ {} · {}",
                                    kg.kg.similar_pairs.len(),
                                    pair.a,
                                    pair.b,
                                    pair.reason
                                ))
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2)
                                .width(Length::Fill),
                                button(
                                    text("交由助手复核 ↗")
                                        .size(10.8)
                                        .font(semibold_font())
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(brand_deep),
                                )
                                .padding([3, 9])
                                .style(flat_button(
                                    p.bg_paper,
                                    p.bg_tint_hover,
                                    brand_deep,
                                    capsule_cut_radius(),
                                ))
                                .on_press(Message::BlueprintAgentSend(Some(merge_prompt))),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        )
                        .padding([6, 12])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
                    );
                }


                let graph_canvas: Element<'a, Message> = container(
                    Canvas::new(BlueprintCanvas {
                        graph: &kg.kg,
                        selected_id: app.blueprint.selected_node_id.as_deref(),
                        highlight_turn: if app.blueprint.highlight_enabled {
                            app.blueprint.highlight_turn.as_ref()
                        } else { None },
                        zoom: app.blueprint.zoom,
                        pan_x: app.blueprint.pan_x,
                        pan_y: app.blueprint.pan_y,
                        scope_query: &app.blueprint.scope_query,
                        scope_namespace: &app.blueprint.scope_namespace,
                        tone: app.tone,
                        p,
                    })
                    .width(Length::Fill)
                    .height(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
                .into();
                let graph_and_inspector: Element<'a, Message> = if app.window_width < 1100.0 {
                    paper_scroll(
                        column![
                            container(graph_canvas).width(Length::Fill).height(Length::Fixed(460.0)),
                            container(right_drawer).width(Length::Fill).height(Length::Fixed(380.0)),
                        ].spacing(8),
                        p,
                    )
                    .height(Length::Fill)
                    .into()
                } else {
                    row![
                        graph_canvas,
                        panel_resizer(app, ResizeSide::BlueprintRight, p),
                        right_drawer,
                    ]
                    .spacing(0)
                    .height(Length::Fill)
                    .into()
                };
                canvas_col = canvas_col.push(graph_and_inspector);
                canvas_col.into()
            } else {
                // Exact React `blueprint/page.tsx` Empty Hero
                container(
                    column![
                        container(dock_icon(DockIcon::Workbench, 32.0, brand))
                            .width(Length::Fixed(60.0))
                            .height(Length::Fixed(60.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                        text(if app.blueprint.loading {
                            "正在加载项目蓝图…"
                        } else {
                            "当前空间暂无蓝图与过程模块"
                        })
                        .size(17.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                        text("集中沉淀项目结构、业务规则与可跨轮复用的 JS 过程方法，AI 后续可直接调用无需重写。")
                            .size(12.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        row![
                            leaf_primary_btn(
                                "一键生成项目蓝图 ↗",
                                p,
                                Message::BlueprintAgentSend(Some(
                                    "梳理当前知识空间中的代码、文档、数据和决策，并沉淀带来源的知识关系与可复用 JS 过程方法。".into()
                                )),
                            ),
                            button(
                                text("新建过程模块")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([8, 16])
                            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                            .on_press(Message::BlueprintOpenModule(None)),
                            button(
                                text("刷新状态")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([8, 16])
                            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
                            .on_press(Message::LoadBlueprint),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(12)
                    .align_x(Alignment::Center)
                    .max_width(520.0),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_tint_panel, 18.0.into()))
                .into()
            }
        }
        BlueprintTab::Modules => {
            let active_mod = app
                .blueprint
                .kg
                .as_ref()
                .and_then(|k| {
                    app.blueprint
                        .selected_module_ns
                        .as_deref()
                        .and_then(|ns| k.modules.iter().find(|m| m.namespace == ns))
                });
            let rel_preview = if app.blueprint.module_ns.trim().is_empty() {
                ".quickagent/blueprint/modules/<namespace>.js".to_string()
            } else {
                format!(
                    ".quickagent/blueprint/modules/{}.js",
                    app.blueprint.module_ns.trim().replace('.', "/")
                )
            };

            let unlocked = app.blueprint.module_edit_unlocked;
            let ns_trim = app.blueprint.module_ns.trim();
            let ns_nodes: Vec<&crate::kernel::KgNode> = app
                .blueprint
                .kg
                .as_ref()
                .map(|k| {
                    k.kg.nodes
                        .iter()
                        .filter(|n| !ns_trim.is_empty() && n.namespace == ns_trim)
                        .collect()
                })
                .unwrap_or_default();

            let mut header_bar = row![
                column![
                    row![
                        typo::title("可复用 JS 过程模块", TitleLevel::H3, p),
                        container(
                            text(if unlocked { "手动编辑中" } else { "只读预览" })
                                .size(10.2)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(if unlocked { brand_deep } else { ink3 }),
                        )
                        .padding([2, 8])
                        .style(move |_| {
                            flat_surface(
                                if unlocked { p.brand_soft } else { p.bg_tint_solid },
                                999.0.into(),
                            )
                        }),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(rel_preview)
                        .size(11.5)
                        .font(mono_font())
                        .color(ink3),
                ]
                .spacing(3),
                space::horizontal(),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if !unlocked && !ns_trim.is_empty() {
                let ask_ai_prompt = format!(
                    "请检查过程模块 `BP.{ns_trim}`（位于 .quickagent/blueprint/modules/{}.js），用中文简述它的功能与参数，并等我告诉你如何调整。",
                    ns_trim.replace('.', "/")
                );
                header_bar = header_bar.push(leaf_primary_btn(
                    "让 AI 调整此模块 ↗",
                    p,
                    Message::BlueprintAgentSend(Some(ask_ai_prompt)),
                ));
            }

            header_bar = header_bar.push(
                button(
                    text(if unlocked { "返回只读" } else { "解锁手动编辑" })
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([6, 12])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                .on_press(Message::BlueprintToggleModuleEdit),
            );

            if let Some(existing_ns) = app.blueprint.selected_module_ns.clone() {
                header_bar = header_bar.push(
                    button(
                        text("删除")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([6, 11])
                    .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, capsule_cut_radius()))
                    .on_press(Message::RequestConfirm(ConfirmDialogState {
                        title: format!("删除过程模块「{existing_ns}」？"),
                        body: "删除后将移除 .quickagent/blueprint/modules 下对应的 JS 文件并重建知识图谱。".into(),
                        confirm_label: "确认删除".into(),
                        action: ConfirmAction::DeleteBlueprintModule(existing_ns),
                    })),
                );
            }

            if unlocked {
                header_bar = header_bar.push(leaf_primary_btn(
                    if app.blueprint.module_saving {
                        "校验保存中…"
                    } else {
                        "校验并保存"
                    },
                    p,
                    Message::BlueprintSaveModule,
                ));
            }

            if !unlocked {
                // Default human-friendly read-only view: Chinese capability summary cards + read-only source reference.
                let mut ro_col = column![header_bar].spacing(12).width(Length::Fill);

                if ns_nodes.is_empty() {
                    ro_col = ro_col.push(
                        container(
                            text("该模块由 AI 在运行时自动沉淀和维护，无需手动编写代码；如需修改功能，点击右上角「让 AI 调整此模块」即可。")
                                .size(12.2)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([12, 14])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_panel, 12.0.into())),
                    );
                } else {
                    for node in &ns_nodes {
                        let headline = if !node.summary.trim().is_empty() {
                            node.summary.clone()
                        } else {
                            node.name.clone()
                        };
                        let mut ccol = column![
                            row![
                                text(headline)
                                    .size(13.5)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1)
                                    .width(Length::Fill),
                                container(
                                    text(format!("BP.{ns_trim}.{}", node.name))
                                        .size(10.2)
                                        .font(mono_font())
                                        .color(brand_deep),
                                )
                                .padding([2, 8])
                                .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        ]
                        .spacing(8);

                        if !node.ports.is_empty() {
                            let mut mlist = column![].spacing(5);
                            for pt in &node.ports {
                                let sig = if !pt.signature.is_empty() {
                                    pt.signature.clone()
                                } else {
                                    format!("{}()", pt.name)
                                };
                                let run_prompt = format!(
                                    "请直接调用已加载的过程方法 `new BP.{ns_trim}.{}().{sig}` 完成对应操作，如缺少必要入参请先向我确认。",
                                    node.name
                                );
                                mlist = mlist.push(
                                    container(
                                        row![
                                            text(format!("fn {sig}"))
                                                .size(11.2)
                                                .font(mono_font())
                                                .color(ink1)
                                                .width(Length::Fill),
                                            button(
                                                text("让 AI 运行 ↗")
                                                    .size(10.8)
                                                    .font(semibold_font())
                                                    .shaping(text::Shaping::Advanced)
                                                    .color(brand_deep),
                                            )
                                            .padding([3, 9])
                                            .style(flat_button(
                                                p.brand_soft,
                                                p.bg_tint_hover,
                                                brand_deep,
                                                capsule_cut_radius(),
                                            ))
                                            .on_press(Message::BlueprintAgentSend(Some(run_prompt))),
                                        ]
                                        .spacing(8)
                                        .align_y(Alignment::Center),
                                    )
                                    .padding([6, 10])
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
                                );
                            }
                            ccol = ccol.push(mlist);
                        }

                        if !node.rules.is_empty() {
                            let mut step_rules: Vec<String> = Vec::new();
                            let mut other_rules: Vec<String> = Vec::new();
                            for rule in &node.rules {
                                let trimmed = rule.trim();
                                if let Some(rest) = strip_step_rule_prefix(trimmed) {
                                    step_rules.push(rest);
                                } else {
                                    other_rules.push(trimmed.to_owned());
                                }
                            }

                            if !step_rules.is_empty() {
                                let mut scol = column![
                                    typo::eyebrow("执行步骤", p),
                                ]
                                .spacing(5);
                                for (idx, step_desc) in step_rules.iter().enumerate() {
                                    scol = scol.push(
                                        container(
                                            row![
                                                container(
                                                    text(format!("{}", idx + 1))
                                                        .size(10.0)
                                                        .font(mono_font())
                                                        .color(brand_deep),
                                                )
                                                .padding([1, 6])
                                                .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                                                text(step_desc.clone())
                                                    .size(11.4)
                                                    .shaping(text::Shaping::Advanced)
                                                    .color(ink1)
                                                    .width(Length::Fill),
                                            ]
                                            .spacing(8)
                                            .align_y(Alignment::Center),
                                        )
                                        .padding([6, 10])
                                        .width(Length::Fill)
                                        .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
                                    );
                                }
                                ccol = ccol.push(scol);
                            }

                            if !other_rules.is_empty() {
                                let mut rcol = column![].spacing(3);
                                for rule in &other_rules {
                                    rcol = rcol.push(
                                        text(format!("· 约束：{rule}"))
                                            .size(11.2)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink2),
                                    );
                                }
                                ccol = ccol.push(rcol);
                            }
                        }

                        ro_col = ro_col.push(
                            container(ccol)
                                .padding([12, 14])
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.bg_tint_panel, 13.0.into())),
                        );
                    }
                }

                let src_text = if app.blueprint.module_code.trim().is_empty() {
                    "// 暂无源码内容".to_owned()
                } else {
                    app.blueprint.module_code.clone()
                };
                ro_col = ro_col.push(
                    column![
                        typo::eyebrow("模块源码（只读）", p),
                        container(
                            text(src_text)
                                .size(11.8)
                                .font(mono_font())
                                .color(ink2),
                        )
                        .padding(14)
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
                    ]
                    .spacing(6),
                );

                paper_scroll(ro_col, p).height(Length::Fill).into()
            } else {
            let mut meta_row = row![
                typo::field_label("命名空间", p),
                container(
                    text_input("例如 ops.deploy 或 user.desktop", &app.blueprint.module_ns)
                        .on_input(|v| Message::BlueprintFieldChanged(BlueprintField::ModuleNamespace, v))
                        .size(13.0)
                        .font(mono_font())
                        .padding([6, 10])
                        .style(borderless_input(p)),
                )
                .width(Length::Fixed(248.0))
                .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            if let Some(m) = active_mod {
                for cname in &m.class_names {
                    meta_row = meta_row.push(
                        container(
                            text(format!("class {cname}"))
                                .size(10.8)
                                .font(mono_font())
                                .color(brand_deep),
                        )
                        .padding([3, 8])
                        .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                    );
                }
            }

            let mut mod_col = column![
                header_bar,
                container(meta_row)
                    .padding([10, 14])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_panel, 12.0.into())),
            ]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill);

            if !app.blueprint.module_error.is_empty() {
                mod_col = mod_col.push(
                    container(
                        text(format!("语法校验失败：{}", app.blueprint.module_error))
                            .size(11.5)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([9, 13])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                );
            }

            let editor_pane = container(
                text_editor(&app.blueprint.module_editor)
                    .placeholder("export class ExampleService {\n  static anchors = ['src/main.rs:1'];\n  static rules = ['声明业务红线'];\n}")
                    .on_action(Message::BlueprintModuleEditorAction)
                    .font(mono_font())
                    .size(13.0)
                    .padding(14)
                    .height(Length::Fill)
                    .style(daily_editor_style(p.bg_tint_solid, p)),
            )
            .width(Length::Fill)
            .height(Length::Fill);

            // Right-side parsed class outline for the active namespace
            let mut outline_col = column![
                text("类与方法大纲")
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(8);

            if ns_nodes.is_empty() {
                outline_col = outline_col.push(
                    text("保存后自动解析类关系、方法签名、源码锚点与业务红线，并自动挂载为 BP.<namespace>.<Class> 供后续会话直接调用。")
                        .size(11.3)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            } else {
                for node in ns_nodes {
                    let mut ccol = column![
                        row![
                            text(format!("class {}", node.name))
                                .size(12.0)
                                .font(mono_font())
                                .color(ink1),
                            space::horizontal(),
                            container(
                                text("BP")
                                    .size(9.5)
                                    .font(mono_font())
                                    .color(brand_deep),
                            )
                            .padding([1, 6])
                            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                        ]
                        .align_y(Alignment::Center),
                    ]
                    .spacing(4);

                    if let Some(ext) = node.extends.as_deref().filter(|s| !s.is_empty()) {
                        ccol = ccol.push(
                            text(format!("◆ extends {ext}"))
                                .size(10.6)
                                .font(mono_font())
                                .color(brand_deep),
                        );
                    }
                    if !node.summary.is_empty() {
                        ccol = ccol.push(
                            text(node.summary.clone())
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        );
                    }
                    for prop in &node.properties {
                        let line = if let Some(cref) = prop.class_ref.as_deref() {
                            format!("• {} : {} (组合)", prop.name, cref)
                        } else {
                            format!("• {} = {}", prop.name, prop.value)
                        };
                        ccol = ccol.push(
                            text(line)
                                .size(10.5)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        );
                    }
                    for pt in &node.ports {
                        let sig = if !pt.signature.is_empty() {
                            pt.signature.clone()
                        } else {
                            format!("{}()", pt.name)
                        };
                        ccol = ccol.push(
                            text(format!("fn {sig}"))
                                .size(10.5)
                                .font(mono_font())
                                .color(brand_deep),
                        );
                    }
                    for rule in &node.rules {
                        ccol = ccol.push(
                            text(format!("! {rule}"))
                                .size(10.6)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        );
                    }
                    outline_col = outline_col.push(
                        container(ccol)
                            .padding([10, 12])
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                    );
                }
            }

            let outline_pane = container(paper_scroll(outline_col, p).height(Length::Fill))
                .width(Length::Fixed(app.splits.blueprint_modules_outline_width))
                .height(Length::Fill)
                .padding(12)
                .style(move |_| flat_surface(p.bg_tint_panel, 14.0.into()));

            mod_col = mod_col.push(
                row![
                    editor_pane,
                    panel_resizer(app, ResizeSide::BlueprintModulesOutline, p),
                    outline_pane,
                ]
                .spacing(2)
                .width(Length::Fill)
                .height(Length::Fill),
            );

            mod_col = mod_col.push(
                text("语法约定：使用纯 ES2022 JS，支持 export class / extends / 属性组合（prop = new Class()）/ static anchors / static rules；保存后自动预加载为 BP.<namespace>.<Class>。")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );

            mod_col.into()
            }
        }
    };

    let mut right_col = column![top_header]
        .spacing(6)
        .width(Length::Fill)
        .height(Length::Fill);
    if !app.blueprint.status_banner.is_empty() {
        right_col = right_col.push(
            container(
                text(app.blueprint.status_banner.clone())
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding(Padding::from([8, 14]))
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 10.0.into())),
        );
    }
    right_col = right_col.push(
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 4.0,
                right: 18.0,
                bottom: 14.0,
                left: 18.0,
            }),
    );

    row![
        left_rail,
        panel_resizer(app, ResizeSide::BlueprintLeft, p),
        right_col,
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Parses step rule lines produced by `desktop.save_skill` (e.g. `步骤 1: 粘贴文本` / `Step 1: ...`)
/// so the Read-Only Module view renders them as a numbered step card list.
fn strip_step_rule_prefix(rule: &str) -> Option<String> {
    let rest = rule
        .strip_prefix("步骤")
        .or_else(|| rule.strip_prefix("Step"))
        .or_else(|| rule.strip_prefix("step"))?;
    let rest = rest.trim_start();
    let digit_end = rest
        .char_indices()
        .take_while(|(_, ch)| ch.is_ascii_digit())
        .last()
        .map(|(idx, ch)| idx + ch.len_utf8())?;
    let after_num = rest[digit_end..].trim_start();
    let body = after_num
        .strip_prefix(':')
        .or_else(|| after_num.strip_prefix('：'))
        .or_else(|| after_num.strip_prefix('.'))
        .unwrap_or(after_num)
        .trim();
    if body.is_empty() {
        None
    } else {
        Some(body.to_owned())
    }
}

