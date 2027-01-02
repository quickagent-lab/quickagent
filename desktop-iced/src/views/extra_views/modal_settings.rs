//! SSH Workbench, Office Studio Hub, Skills & Plugins Workbench,
//! plus all Modal overlays (`Settings`, `ChatHistory`, `Workspace`, `Memory`,
//! `ProjectNotes`, `ConfirmDialog`, and floating `Toasts`) in Pure-Paper Flat Poster style.

use crate::icons::{
    SettingsIcon, UiIcon, settings_icon, ui_icon,
};
use crate::kernel::{
    configured_custom_data_dir, default_desktop_data_dir, desktop_config_dir, desktop_data_dir,
    display_storage_path,
};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, semibold_font,
    status_color, ui_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::border::Radius;
use iced::{Alignment, Color, Element, Length, Padding};

const SETTINGS_MODAL_RADIUS: f32 = 22.0;

/// Frameless pure-paper section container (zero border, zero tinted slab).
pub(super) fn settings_card(_p: Palette, _radius: f32) -> iced::widget::container::Style {
    iced::widget::container::Style::default()
}

/// Soft elevation shadow for selectable choice cards (replaces hard 1px borders).
pub(super) fn choice_card_button_style(
    p: Palette,
    active: bool,
    radius: f32,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    let dark = p.bg_paper.r < 0.5;
    let ink1 = rgba(p.ink_1);
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            p.brand_soft
        } else if hovered {
            p.bg_tint_hover
        } else if dark {
            p.bg_tint_solid
        } else {
            p.bg_paper
        };
        let shadow_color = if dark {
            Color::from_rgba(0.0, 0.0, 0.0, if hovered || active { 0.44 } else { 0.34 })
        } else {
            Color::from_rgba(0.05, 0.11, 0.09, if hovered { 0.11 } else if active { 0.09 } else { 0.07 })
        };
        button::Style {
            background: Some(bg.into()),
            text_color: ink1,
            border: iced::Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius.into(),
            },
            shadow: iced::Shadow {
                color: shadow_color,
                offset: iced::Vector::new(0.0, if hovered { 3.0 } else { 2.0 }),
                blur_radius: if hovered { 14.0 } else { 10.0 },
            },
            ..button::Style::default()
        }
    }
}

/// Compact circular `!` button that toggles an inline explanatory tip for a settings row.
pub(super) fn info_tip_button<'a>(
    active: bool,
    tip: GeneralInfoTip,
    p: Palette,
) -> Element<'a, Message> {
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_3) };
    let bg = if active { p.brand_soft } else { p.bg_paper };
    button(
        container(
            text("!")
                .size(10.5)
                .font(bold_font())
                .color(fg),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fixed(19.0))
    .height(Length::Fixed(19.0))
    .padding(0)
    .style(flat_button(bg, p.bg_tint_hover, fg, 999.0.into()))
    .on_press(Message::SettingsToggleGeneralInfo(tip))
    .into()
}

/// Inline compact explanation box revealed only when the user clicks `!`.
pub(super) fn info_tip_banner<'a>(body: impl Into<String>, p: Palette) -> Element<'a, Message> {
    container(
        text(body.into())
            .size(11.2)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_2)),
    )
    .width(Length::Fill)
    .padding(Padding::from([7, 10]))
    .style(move |_| flat_surface(p.bg_paper, 9.0.into()))
    .into()
}

/// Compact disclosure toggle pill (`展开 ▾` / `收起 ▴`) for collapsible settings blocks.
pub(super) fn disclosure_button<'a>(
    open: bool,
    closed_label: &'static str,
    open_label: &'static str,
    section: GeneralSection,
    p: Palette,
) -> Element<'a, Message> {
    let fg = if open { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    let bg = if open { p.brand_soft } else { p.bg_paper };
    button(
        text(if open { open_label } else { closed_label })
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([5, 10])
    .style(flat_button(bg, p.bg_tint_hover, fg, capsule_cut_radius()))
    .on_press(Message::SettingsToggleGeneralSection(section))
    .into()
}

fn render_and_watermark_card(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    use crate::gpu_guard::Mode;
    let g = &app.graphics;
    let active = if app.tone.is_dark() { rgba(p.brand) } else { rgba(p.brand_deep) };
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mode_label = match g.mode {
        Mode::Auto => "自动渲染",
        Mode::Gpu => "GPU 优先",
        Mode::Cpu => "CPU 兼容",
    };
    let details = if g.backend.is_empty() {
        "正在读取渲染设备…".to_owned()
    } else if g.software() {
        "tiny-skia · CPU 软件渲染".to_owned()
    } else {
        let api = match g.backend.as_str() {
            "Dx12" => "DirectX 12",
            "Gl" => "OpenGL",
            name => name,
        };
        format!("wgpu · {api} · {}", g.adapter)
    };
    let help = if g.external {
        "启动环境指定了渲染器。移除 ICED_BACKEND / WGPU_BACKEND 后重启可切换。"
    } else if g.restart {
        "渲染模式已保存，请先保存工作后重启应用生效。"
    } else {
        "默认自动选择最优图形接口；切换渲染模式将在下次重启后生效。水印可调节对角印染布局、浓度与叶脉样式。"
    };

    let open = app.settings_draft.general_render_open || g.restart || g.reason.is_some();
    let tip_open = app.settings_draft.general_info_tip == Some(GeneralInfoTip::Render);

    let mut header = row![
        typo::title("渲染与水印", TitleLevel::H5, p),
        text(format!("{mode_label} · {}", app.stamp_layout.label()))
            .size(11.2)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        info_tip_button(tip_open, GeneralInfoTip::Render, p),
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if g.restart && !g.external {
        header = header.push(
            button(
                text("立即重启")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([5, 11])
            .style(flat_button(
                rgba(p.brand),
                rgba(p.brand_deep),
                p.brand_ink,
                capsule_cut_radius(),
            ))
            .on_press(Message::RelaunchApp),
        );
    }
    header = header.push(disclosure_button(
        open,
        "展开 ▾",
        "收起 ▴",
        GeneralSection::Render,
        p,
    ));

    let mut card = column![header].spacing(10);
    if tip_open {
        card = card.push(info_tip_banner(format!("{details}\n{help}"), p));
    }
    if let Some(reason) = &g.reason && !g.restart {
        card = card.push(
            text(reason.as_str())
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(rgba(p.coral)),
        );
    }

    if open {
        let choice = |label: &'static str, mode| {
            let selected = g.mode == mode;
            let fg = if selected { active } else { ink1 };
            let bg = if selected { p.brand_soft } else { p.bg_paper };
            button(text(label).size(11.5).font(semibold_font()).shaping(text::Shaping::Advanced).color(fg))
                .padding([5, 11])
                .style(flat_button(bg, p.bg_tint_hover, fg, capsule_cut_radius()))
                .on_press_maybe((!g.external && !selected).then_some(Message::SetRenderer(mode)))
        };
        let mut gpu_row = row![
            typo::field_label("渲染模式", p),
            choice("自动选择", Mode::Auto),
            choice("GPU 优先", Mode::Gpu),
            choice("CPU 兼容", Mode::Cpu),
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        if !g.external && !g.restart {
            gpu_row = gpu_row.push(space::horizontal()).push(
                button(text("重新检测").size(11.2).font(semibold_font()).shaping(text::Shaping::Advanced).color(active))
                    .padding([5, 10])
                    .style(flat_button(p.bg_paper, p.bg_tint_hover, active, capsule_cut_radius()))
                    .on_press(Message::SetRenderer(Mode::Auto)),
            );
        }
        let watermark_row = row![
            typo::field_label("纸面水印", p),
            button(
                text(app.stamp_layout.label())
                    .size(11.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 10])
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::CycleStampLayout),
            button(
                text(app.art_intensity.label())
                    .size(11.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 10])
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::CycleArtIntensity),
            button(
                text(if app.veined_logo {
                    "叶纹: 发丝羽脉"
                } else {
                    "叶纹: 经典单脉"
                })
                .size(11.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
            )
            .padding([5, 10])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
            .on_press(Message::ToggleVeinedLogo),
        ]
        .spacing(7)
        .align_y(Alignment::Center);

        card = card.push(gpu_row).push(watermark_row);
    }

    container(card)
        .padding(Padding::from([11, 14]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_panel, 13.0.into()))
        .into()
}



pub(super) fn view_settings_modal_card<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
            let nav_item = |tab: SettingsTab, label: &'static str, icon: Element<'a, Message>, alert_dot: bool| {
                let active = app.settings_tab == tab;
                let mut content = row![
                    icon,
                    text(label)
                        .size(13.0)
                        .font(if active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if active { ink1 } else { ink2 }),
                ]
                .spacing(10)
                .align_y(Alignment::Center)
                .width(Length::Fill);
                if alert_dot {
                    content = content.push(space::horizontal()).push(leaf_dot(6.0, coral));
                }
                button(content)
                .width(Length::Fill)
                .padding(Padding::from([9, 12]))
                .style(flat_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    11.0.into(),
                ))
                .on_press(Message::SelectSettingsTab(tab))
            };

            let nav_rail = container(
                column![
                    typo::title("设置", TitleLevel::H3, p),
                    column![
                        nav_item(
                            SettingsTab::General,
                            "通用",
                            settings_icon(SettingsIcon::General, 18.0),
                            app.app_update.has_pending_badge(),
                        ),
                        nav_item(
                            SettingsTab::Models,
                            "模型与提供商",
                            settings_icon(SettingsIcon::Models, 18.0),
                            false,
                        ),
                        nav_item(
                            SettingsTab::SpecialModels,
                            "专用模型",
                            settings_icon(SettingsIcon::SpecialModels, 18.0),
                            false,
                        ),
                        nav_item(
                            SettingsTab::Usage,
                            "用量统计",
                            settings_icon(SettingsIcon::Usage, 18.0),
                            false,
                        ),
                        nav_item(
                            SettingsTab::PluginsAndMcp,
                            "插件状态",
                            settings_icon(SettingsIcon::Plugins, 18.0),
                            false,
                        ),
                        nav_item(
                            SettingsTab::Import,
                            "导入",
                            settings_icon(SettingsIcon::Import, 18.0),
                            app.import_ui.pending_count > 0,
                        ),
                        nav_item(
                            SettingsTab::Diagnostics,
                            "内存诊断",
                            settings_icon(SettingsIcon::Diagnostics, 18.0),
                            app.memory_diag.alert,
                        ),
                    ]
                    .spacing(4),
                    space::vertical(),
                    text(format!(
                        "v{}  ·  DPI {:.2}×",
                        crate::kernel::CURRENT_APP_VERSION,
                        app.scale_factor
                    ))
                        .size(10.5)
                        .font(mono_font())
                        .color(ink3),
                ]
                .spacing(16)
                .height(Length::Fill),
            )
            .width(Length::Fixed(186.0))
            .height(Length::Fill)
            .padding(Padding::from([20, 14]))
            .style(move |_| {
                flat_surface(
                    p.bg_paper,
                    Radius {
                        top_left: SETTINGS_MODAL_RADIUS,
                        bottom_left: SETTINGS_MODAL_RADIUS,
                        ..Radius::default()
                    },
                )
            });

            let right_content: Element<'a, Message> = match app.settings_tab {
                // T18 · Compact, decluttered General tab: clean theme swatches + collapsible cards + `!` tips
                SettingsTab::General => {
                    let shell_open = app.settings_draft.general_shell_open
                        || app.shell_status.as_ref().is_some_and(|s| !s.available);
                    let shell_tip_open =
                        app.settings_draft.general_info_tip == Some(GeneralInfoTip::Shell);
                    let (shell_dot, shell_badge, shell_tip_text) = match &app.shell_status {
                        Some(sh) if sh.available => {
                            let ver = if sh.version.is_empty() {
                                String::new()
                            } else {
                                format!(" · 版本 {}", sh.version)
                            };
                            (
                                brand,
                                "可用",
                                format!(
                                    "当前已检测：{} · {}{ver}。留空路径将自动检测系统 Shell。",
                                    sh.os,
                                    if sh.executable.is_empty() { "自动检测" } else { &sh.executable }
                                ),
                            )
                        }
                        Some(sh) => (
                            coral,
                            "需配置",
                            format!(
                                "当前环境（{}）未检测到可用 Shell，请点击“引导”安装或手动填写路径。",
                                sh.os
                            ),
                        ),
                        None => (
                            rgba(p.ink_4),
                            "未检测",
                            "尚未检测本地 Shell 环境，点击“检测”可自动探测 Bash / PowerShell。".to_owned(),
                        ),
                    };

                    let mut shell_card_col = column![
                        row![
                            leaf_dot(7.0, shell_dot),
                            typo::title("命令运行环境", TitleLevel::H5, p),
                            text(shell_badge)
                                .size(11.2)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(if shell_badge == "可用" {
                                    brand_deep
                                } else if shell_badge == "需配置" {
                                    coral
                                } else {
                                    ink3
                                }),
                            info_tip_button(shell_tip_open, GeneralInfoTip::Shell, p),
                            space::horizontal(),
                            button(
                                text(if app.shell_status.is_some() { "重新检测" } else { "检测" })
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([5, 10])
                            .style(flat_button(
                                p.brand_soft,
                                p.bg_tint_hover,
                                brand_deep,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::DetectShellNow),
                            button(
                                text("引导")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([5, 9])
                            .style(flat_button(
                                p.bg_paper,
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::OpenModal(ModalKind::ShellSetup)),
                            disclosure_button(
                                shell_open,
                                "路径 ▾",
                                "收起 ▴",
                                GeneralSection::Shell,
                                p,
                            ),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(10);

                    if shell_tip_open {
                        shell_card_col = shell_card_col.push(info_tip_banner(shell_tip_text, p));
                    }
                    if shell_open {
                        shell_card_col = shell_card_col.push(
                            row![
                                column![
                                    typo::field_label("Bash 路径", p),
                                    container(
                                        text_input("留空自动检测（如 /bin/bash）", &app.settings_draft.bash_path)
                                            .on_input(|v| Message::SettingsShellPathChanged(false, v))
                                            .size(11.5)
                                            .font(mono_font())
                                            .padding([6, 9])
                                            .style(borderless_input(p)),
                                    )
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                ]
                                .spacing(4)
                                .width(Length::Fill),
                                column![
                                    typo::field_label("PowerShell 路径", p),
                                    container(
                                        text_input("留空自动检测（pwsh.exe / powershell.exe）", &app.settings_draft.pwsh_path)
                                            .on_input(|v| Message::SettingsShellPathChanged(true, v))
                                            .size(11.5)
                                            .font(mono_font())
                                            .padding([6, 9])
                                            .style(borderless_input(p)),
                                    )
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                ]
                                .spacing(4)
                                .width(Length::Fill),
                            ]
                            .spacing(10),
                        );
                    }
                    let shell_card = container(shell_card_col)
                        .padding(Padding::from([11, 14]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_panel, 13.0.into()));

                    let ws_raw = app.active_workspace();
                    let ws_short = if ws_raw.is_empty() {
                        "未选择工作区".to_string()
                    } else {
                        crate::kernel::workspace_basename(&ws_raw)
                    };
                    let ws_display = if ws_raw.is_empty() {
                        "尚未选择工作区".to_string()
                    } else {
                        ws_raw
                    };
                    let default_dl = crate::kernel::strip_verbatim_prefix(
                        &crate::kernel::default_download_dir().to_string_lossy(),
                    );
                    let effective_dl = crate::kernel::strip_verbatim_prefix(
                        &app.effective_download_dir().to_string_lossy(),
                    );
                    let dl_placeholder = format!("留空使用系统默认（{default_dl}）");
                    let default_data_disp = display_storage_path(&default_desktop_data_dir());
                    let active_data_disp = display_storage_path(&desktop_data_dir());
                    let active_cfg_disp = display_storage_path(&desktop_config_dir());
                    let data_placeholder = format!("留空使用系统默认（{default_data_disp}）");
                    let has_custom_data = configured_custom_data_dir().is_some()
                        || !app.data_dir_draft.trim().is_empty();

                    let storage_open = app.settings_draft.general_storage_open
                        || app.pending_data_dir_restart.is_some()
                        || app.migrating_data_dir;
                    let storage_tip_open =
                        app.settings_draft.general_info_tip == Some(GeneralInfoTip::Storage);

                    let mut storage_card_col = column![
                        row![
                            typo::title("存储与目录", TitleLevel::H5, p),
                            text(ws_short)
                                .size(11.2)
                                .font(mono_font())
                                .color(ink3),
                            info_tip_button(storage_tip_open, GeneralInfoTip::Storage, p),
                            space::horizontal(),
                            disclosure_button(
                                storage_open,
                                "展开 ▾",
                                "收起 ▴",
                                GeneralSection::Storage,
                                p,
                            ),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(10);

                    if storage_tip_open {
                        storage_card_col = storage_card_col.push(info_tip_banner(
                            format!(
                                "数据目录存放会话数据库（SQLite）、模型密钥与插件缓存，迁移后原目录会保留备份；下载目录用于保存 AI 生成的文档、图片与报表。\n当前数据：{active_data_disp}\n当前配置：{active_cfg_disp}"
                            ),
                            p,
                        ));
                    }

                    if storage_open {
                        let mut data_actions = row![
                            button(
                                text("选择")
                                    .size(11.2)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([5, 11])
                            .style(flat_button(
                                p.brand_soft,
                                p.bg_tint_hover,
                                brand_deep,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::PickDataDir),
                            button(
                                text(if app.migrating_data_dir { "迁移中…" } else { "应用并迁移" })
                                    .size(11.2)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(p.brand_ink),
                            )
                            .padding([5, 11])
                            .style(flat_button(
                                rgba(p.brand),
                                rgba(p.brand_deep),
                                p.brand_ink,
                                capsule_cut_radius(),
                            ))
                            .on_press_maybe((!app.migrating_data_dir).then_some(Message::ApplyDataDir)),
                            button(
                                text("打开")
                                    .size(11.2)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            )
                            .padding([5, 10])
                            .style(flat_button(
                                p.bg_paper,
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::OpenDataDir),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center);
                        if has_custom_data {
                            data_actions = data_actions.push(
                                button(
                                    text("恢复默认")
                                        .size(11.2)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                )
                                .padding([5, 10])
                                .style(flat_button(
                                    p.bg_paper,
                                    p.bg_tint_hover,
                                    ink1,
                                    capsule_cut_radius(),
                                ))
                                .on_press_maybe((!app.migrating_data_dir).then_some(Message::ResetDataDir)),
                            );
                        }

                        let mut dl_actions = row![
                            button(
                                text("选择")
                                    .size(11.2)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([5, 11])
                            .style(flat_button(
                                p.brand_soft,
                                p.bg_tint_hover,
                                brand_deep,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::PickDownloadDir),
                            button(
                                text("打开")
                                    .size(11.2)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            )
                            .padding([5, 10])
                            .style(flat_button(
                                p.bg_paper,
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::OpenDownloadDir),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center);
                        if !app.download_dir.trim().is_empty() {
                            dl_actions = dl_actions.push(
                                button(
                                    text("恢复默认")
                                        .size(11.2)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                )
                                .padding([5, 10])
                                .style(flat_button(
                                    p.bg_paper,
                                    p.bg_tint_hover,
                                    ink1,
                                    capsule_cut_radius(),
                                ))
                                .on_press(Message::ResetDownloadDir),
                            );
                        }

                        storage_card_col = storage_card_col
                            .push(
                                column![
                                    typo::field_label("数据与配置目录", p),
                                    container(
                                        text_input(&data_placeholder, &app.data_dir_draft)
                                            .id(iced::widget::Id::new("settings-data-dir-input"))
                                            .on_input(Message::SettingsDataDirChanged)
                                            .size(11.5)
                                            .font(mono_font())
                                            .padding([6, 9])
                                            .style(borderless_input(p)),
                                    )
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                    data_actions,
                                    text(format!("生效中：{active_data_disp}"))
                                        .size(10.6)
                                        .font(mono_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(6),
                            )
                            .push(
                                column![
                                    typo::field_label("默认下载目录", p),
                                    row![
                                        container(
                                            text_input(&dl_placeholder, &app.download_dir)
                                                .id(iced::widget::Id::new("settings-download-dir-input"))
                                                .on_input(Message::SettingsDownloadDirChanged)
                                                .size(11.5)
                                                .font(mono_font())
                                                .padding([6, 9])
                                                .style(borderless_input(p)),
                                        )
                                        .width(Length::Fill)
                                        .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                        dl_actions,
                                    ]
                                    .spacing(8)
                                    .align_y(Alignment::Center),
                                    text(format!("生效中：{effective_dl}"))
                                        .size(10.6)
                                        .font(mono_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(6),
                            )
                            .push(
                                row![
                                    ui_icon(UiIcon::Folder, 13.5, brand_deep),
                                    text(format!("当前工作区：{ws_display}"))
                                        .size(11.0)
                                        .font(mono_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            );

                        if let Some(pending_target) = &app.pending_data_dir_restart {
                            storage_card_col = storage_card_col.push(
                                container(
                                    row![
                                        text(format!("已切换至 {pending_target}（重启应用后生效）"))
                                            .size(11.2)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(rgba(p.ochre))
                                            .width(Length::Fill),
                                        button(
                                            text("立即重启")
                                                .size(11.0)
                                                .font(semibold_font())
                                                .shaping(text::Shaping::Advanced)
                                                .color(p.brand_ink),
                                        )
                                        .padding([5, 12])
                                        .style(flat_button(
                                            rgba(p.brand),
                                            rgba(p.brand_deep),
                                            p.brand_ink,
                                            capsule_cut_radius(),
                                        ))
                                        .on_press(Message::RelaunchApp),
                                    ]
                                    .spacing(8)
                                    .align_y(Alignment::Center),
                                )
                                .padding([8, 10])
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.ochre_soft, 10.0.into())),
                            );
                        }
                    }

                    let storage_card = container(storage_card_col)
                        .padding(Padding::from([11, 14]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_panel, 13.0.into()));

                    let general_col = column![
                        typo::title("通用设置", TitleLevel::H2, p),
                        // Appearance Block: 3-way Paper Tone Swatch Cards (PureWhite / WarmCotton / FlatInk)
                        column![
                            typo::field_label("纸面主题", p),
                            row![
                                paper_swatch_card(
                                    "纯白纸",
                                    Color::from_rgb8(255, 255, 255),
                                    Color::from_rgb8(242, 246, 244),
                                    PaperTone::PureWhite,
                                    app.tone,
                                    p,
                                ),
                                paper_swatch_card(
                                    "暖棉纸",
                                    Color::from_rgb8(250, 248, 243),
                                    Color::from_rgb8(240, 236, 228),
                                    PaperTone::WarmCotton,
                                    app.tone,
                                    p,
                                ),
                                paper_swatch_card(
                                    "墨松夜",
                                    Color::from_rgb8(18, 23, 22),
                                    Color::from_rgb8(28, 37, 34),
                                    PaperTone::FlatInk,
                                    app.tone,
                                    p,
                                ),
                            ]
                            .spacing(12)
                            .padding(Padding::from([4, 4])),
                        ]
                        .spacing(8),
                        super::settings_update::view_update_section(app, p),
                        render_and_watermark_card(app, p),
                        shell_card,
                        storage_card,
                    ]
                    .spacing(12);

                    paper_scroll(
                        container(general_col)
                            .padding(Padding {
                                top: 2.0,
                                right: 12.0,
                                bottom: 16.0,
                                left: 2.0,
                            })
                            .width(Length::Fill),
                        p,
                    )
                    .height(Length::Fill)
                    .into()
                }
                // G05 (T19) · Editable Models & Providers (fixed official vendors + relay decoupling)
                SettingsTab::Models => {
                    super::settings_vendors::view_models_tab(app, p)
                }
                // G05 (T20) · Editable Special Models (`专用模型`)
                SettingsTab::SpecialModels => {
                    super::settings_special_models::view_special_models_tab(app, p)
                }
                SettingsTab::Usage => {
                    super::usage_view::view_usage_stats_tab(app, p)
                }
                // T20 · Plugins Status (`插件状态`)
                SettingsTab::PluginsAndMcp => {
                    let mut pcol = column![
                        row![
                            column![
                                typo::title("插件状态", TitleLevel::H2, p),
                                typo::secondary("查看已安装的技能包、MCP 服务连接与内置运行时插件状态。", p),
                            ]
                            .spacing(4)
                            .width(Length::Fill),
                            leaf_primary_btn(
                                "打开插件工作台 →",
                                p,
                                Message::SelectDock(ActiveDock::Plugins),
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(12);

                    if let Some(inv) = &app.plugins_inventory {
                        pcol = pcol.push(
                            row![
                                stat_pill("技能包", inv.packages.len(), p),
                                stat_pill("MCP 服务", inv.mcp_servers.len(), p),
                                stat_pill("运行时插件", inv.plugins.len(), p),
                            ]
                            .spacing(10),
                        );

                        if !inv.mcp_servers.is_empty() {
                            pcol = pcol.push(typo::field_label("MCP 服务", p));
                            for m in &inv.mcp_servers {
                                pcol = pcol.push(
                                    container(
                                        row![
                                            leaf_dot(7.0, status_color(&m.status, p)),
                                            text(format!("{} · {}", m.name, m.transport))
                                                .size(12.0)
                                                .font(semibold_font())
                                                .color(ink1)
                                                .width(Length::Fill),
                                            text(format!("{} tools", m.tool_count))
                                                .size(11.0)
                                                .font(mono_font())
                                                .color(ink3),
                                            text(m.status.clone())
                                                .size(11.0)
                                                .color(brand_deep),
                                        ]
                                        .spacing(8)
                                        .align_y(Alignment::Center),
                                    )
                                    .padding(Padding::from([9, 12]))
                                    .width(Length::Fill)
                                    .style(move |_| settings_card(p, 12.0)),
                                );
                            }
                        }
                    } else {
                        pcol = pcol.push(
                            text("正在加载插件与 MCP 清单…")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        );
                    }
                    paper_scroll(pcol, p).height(Length::Fill).into()
                }
                SettingsTab::Import => super::modal_import::view_import_tab(app, p),
                SettingsTab::Diagnostics => {
                    super::diagnostics_view::view_memory_diagnostics_tab(app, p)
                }
            };

            let mut right_col = column![
                row![
                    space::horizontal(),
                    button(
                        container(ui_icon(UiIcon::Close, 15.0, ink2))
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
                        p.bg_tint_solid,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::CloseModal),
                ],
                right_content,
            ]
            .spacing(8)
            .height(Length::Fill);

            if app.settings_draft.dirty {
                right_col = right_col.push(
                    container(
                        row![
                            leaf_dot(7.0, brand),
                            text("有未保存的设置更改")
                                .size(12.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                            space::horizontal(),
                            button(
                                text("放弃修改")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([6, 12])
                            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
                            .on_press(Message::SettingsDiscard),
                            leaf_primary_btn(
                                if app.settings_draft.saving {
                                    "保存中…"
                                } else {
                                    "保存设置"
                                },
                                p,
                                Message::SettingsSave,
                            ),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(Padding::from([9, 14]))
                    .style(move |_| flat_surface(p.brand_mist, 14.0.into())),
                );
            } else if matches!(
                app.settings_tab,
                SettingsTab::Models | SettingsTab::SpecialModels
            ) && app.full_settings.is_some()
            {
                right_col = right_col.push(
                    container(
                        row![
                            text("✓ 当前配置已是最新；修改任意选项后可在此保存生效")
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                            space::horizontal(),
                        ]
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(Padding::from([6, 4]))
                    .style(move |_| flat_surface(Color::TRANSPARENT, 0.0.into())),
                );
            }

            let right_pane = container(right_col)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding::from([14, 22]));

            container(
                row![nav_rail, right_pane]
                    .spacing(0)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .max_width(1120.0)
            .max_height(780.0)
            .clip(true)
            .style(move |_| flat_surface(p.bg_paper, SETTINGS_MODAL_RADIUS.into()))
            .into()
}

fn paper_swatch_card<'a>(
    label: &'static str,
    paper_c: Color,
    tint_c: Color,
    target: PaperTone,
    current: PaperTone,
    p: Palette,
) -> Element<'a, Message> {
    let active = target == current;
    let ink1 = rgba(p.ink_1);
    let brand = rgba(p.brand);

    // Visual miniature paper preview chip (zero border, tonal contrast)
    let preview = container(
        column![
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(10.0))
                .style(move |_| flat_surface(tint_c, 4.0.into())),
            row![
                container(space())
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(6.0))
                    .style(move |_| flat_surface(brand, 999.0.into())),
                container(space())
                    .width(Length::Fill)
                    .height(Length::Fixed(6.0))
                    .style(move |_| flat_surface(tint_c, 999.0.into())),
            ]
            .spacing(5),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .height(Length::Fixed(42.0))
    .padding(8)
    .style(move |_| flat_surface(paper_c, 10.0.into()));

    let mut title_row = row![
        text(label)
            .size(12.5)
            .font(if active { bold_font() } else { semibold_font() })
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        space::horizontal(),
    ]
    .align_y(Alignment::Center);

    if active {
        title_row = title_row.push(ui_icon(UiIcon::Check, 13.5, brand));
    }

    button(
        column![preview, title_row]
            .spacing(7)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(10)
    .style(choice_card_button_style(p, active, 14.0))
    .on_press(Message::SetTone(target))
    .into()
}

pub(super) fn stat_pill<'a>(label: &'static str, count: usize, p: Palette) -> Element<'a, Message> {
    container(
        column![
            typo::title(count.to_string(), TitleLevel::H2, p),
            typo::caption(label, p),
        ]
        .spacing(2),
    )
    .width(Length::Fill)
    .padding(Padding::from([10, 14]))
    .style(move |_| settings_card(p, 14.0))
    .into()
}

