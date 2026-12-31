//! Phase 5 Hub Room Drive UI (reusing `material_folder_icon` & `material_file_icon` SVGs):
//! - Per-room virtual directory browser (1-person group = private drive; multi-member group = shared drive)
//! - Breadcrumb trail, search, category filters (All / Folders / Docs / Images / Media / Trash)
//! - 8 MiB chunked upload trigger, inline folder creation & rename, zero-copy Share-to-Chat & Download
//! - Per-room Sync Policy panel (auto-archive chat media types + bind local directories & filter rules)

use crate::{
    app::Hub,
    icons::{UiIcon, material_folder_icon, ui_icon},
    state::{
        HubAction as A, HubDownloadPhase, HubDriveFilter, HubDriveNode, HubDriveUpload,
        HubDriveUploadPhase, Message,
    },
    theme::*,
    views::{
        bold_font,
        hub::{hairline_h, paper_shadow_style},
        hub_media::format_bytes,
        semibold_font, ui_font,
    },
    widgets::leaf_dot,
};
use iced::{
    Alignment, Border, Color, Element, Length, Shadow, Vector,
    widget::{
        button, column, container, mouse_area, opaque, row, scrollable, space, stack, text,
        text_input,
    },
};
use quickagent_bridge::hub_local_db::DriveSyncRule;

fn matches_filter(node: &HubDriveNode, filter: HubDriveFilter) -> bool {
    match filter {
        HubDriveFilter::All | HubDriveFilter::Trash => true,
        HubDriveFilter::Folders => node.is_dir,
        HubDriveFilter::Docs => {
            !node.is_dir && {
                let ext = node
                    .name
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                matches!(
                    ext.as_str(),
                    "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "md" | "txt"
                        | "csv" | "json" | "yaml" | "yml" | "toml" | "rs" | "ts" | "tsx" | "js"
                        | "py" | "sql" | "qdesign"
                )
            }
        }
        HubDriveFilter::Images => !node.is_dir && node.mime.starts_with("image/"),
        HubDriveFilter::Media => {
            !node.is_dir
                && (node.mime.starts_with("video/") || node.mime.starts_with("audio/"))
        }
    }
}

fn filter_pill<'a>(
    label: &'static str,
    target: HubDriveFilter,
    active: HubDriveFilter,
    p: Palette,
) -> Element<'a, Message> {
    let on = target == active;
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let ink2 = rgba(p.ink_2);
    button(
        text(label)
            .size(11.4)
            .font(if on { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(if on { brand_deep } else { ink2 }),
    )
    .padding([4, 10])
    .style(flat_button(
        if on { p.brand_mist } else { Color::TRANSPARENT },
        p.bg_tint_solid,
        if on { brand } else { ink2 },
        7.0.into(),
    ))
    .on_press(Message::Hub(A::DriveSetFilter(target)))
    .into()
}

fn toggle_chip<'a>(
    label: &'static str,
    on: bool,
    idx: u8,
    p: Palette,
) -> Element<'a, Message> {
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let ink2 = rgba(p.ink_2);
    button(
        row![
            ui_icon(if on { UiIcon::Check } else { UiIcon::Plus }, 11.0, if on { p.brand_ink } else { ink2 }),
            text(label)
                .size(11.4)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if on { p.brand_ink } else { ink2 }),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([4, 10])
    .style(flat_button(
        if on { brand } else { p.bg_tint_solid },
        brand_deep,
        if on { p.brand_ink } else { ink2 },
        999.0.into(),
    ))
    .on_press(Message::Hub(A::DriveSyncToggleKind(idx)))
    .into()
}

pub(crate) fn view_room_drive_overlay<'a>(h: &'a Hub, p: Palette) -> Option<Element<'a, Message>> {
    if !h.drive.open {
        return None;
    }
    let room_id = h.selected.as_str();
    let room = h.rooms.iter().find(|r| r.id == room_id);
    let room_name = room.map(|r| r.name.as_str()).unwrap_or("当前群云盘");
    let is_private_drive = room.is_some_and(|r| r.is_personal_drive());
    let dark = p.bg_paper.r < 0.25;
    let scrim = Color::from_rgba(0.0, 0.0, 0.0, if dark { 0.68 } else { 0.44 });
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let d = &h.drive;
    let summary = format!(
        "{} 个文件夹 · {} 个文件 · 已用 {}",
        d.listing.folder_count,
        d.listing.file_count,
        format_bytes(d.listing.total_bytes),
    );

    let header = row![
        ui_icon(UiIcon::CloudCheck, 18.0, brand),
        column![
            row![
                text(format!("{room_name} · 云盘"))
                    .size(14.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                container(
                    text(if is_private_drive { "私密云盘" } else { "群共享盘" })
                        .size(10.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([2, 8])
                .style(move |_| flat_surface(p.brand_mist, 999.0.into())),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(summary)
                .size(11.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(2),
        space::horizontal(),
        button(
            row![
                ui_icon(UiIcon::ArrowUp, 12.0, p.brand_ink),
                text("上传文件")
                    .size(11.8)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press(Message::Hub(A::DrivePickUpload)),
        button(
            text(if d.sync_panel_open { "收起同步设置" } else { "同步策略" })
                .size(11.6)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if d.sync_panel_open { brand_deep } else { ink2 }),
        )
        .padding([6, 11])
        .style(flat_button(
            if d.sync_panel_open { p.brand_mist } else { p.bg_tint_solid },
            p.brand_mist,
            ink2,
            8.0.into(),
        ))
        .on_press(Message::Hub(A::DriveToggleSyncSettings)),
        button(ui_icon(UiIcon::Close, 14.0, ink2))
            .padding([6, 8])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink2, 8.0.into()))
            .on_press(Message::Hub(A::CloseRoomDrive)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // Breadcrumb + New Folder + Search bar
    let mut crumbs = row![].spacing(2).align_y(Alignment::Center);
    if !d.current_parent.is_empty() && d.filter != HubDriveFilter::Trash {
        let up_target = if d.listing.breadcrumbs.len() >= 2 {
            d.listing.breadcrumbs[d.listing.breadcrumbs.len() - 2]
                .id
                .clone()
        } else {
            String::new()
        };
        crumbs = crumbs.push(
            button(
                text("← 返回上一级")
                    .size(11.4)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 8])
            .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 6.0.into()))
            .on_press(Message::Hub(A::DriveNavigate(up_target))),
        );
    }
    crumbs = crumbs.push(
        button(
            text("根目录")
                .size(11.8)
                .font(if d.current_parent.is_empty() { semibold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if d.current_parent.is_empty() { brand_deep } else { ink2 }),
        )
        .padding([3, 7])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink2, 6.0.into()))
        .on_press(Message::Hub(A::DriveNavigate(String::new()))),
    );

    for b in &d.listing.breadcrumbs {
        crumbs = crumbs.push(text("/").size(11.2).color(ink3)).push(
            button(
                text(&b.name)
                    .size(11.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([3, 7])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink2, 6.0.into()))
            .on_press(Message::Hub(A::DriveNavigate(b.id.clone()))),
        );
    }

    let search_box = container(
        text_input(
            if is_private_drive {
                "搜索私密云盘文件…"
            } else {
                "搜索本群云盘文件…"
            },
            &d.search,
        )
            .size(12.0)
            .padding([5, 9])
            .style(borderless_input(p))
            .on_input(|v| Message::Hub(A::DriveSearch(v))),
    )
    .width(Length::Fixed(180.0))
    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let can_mkdir = !d.busy && !d.new_folder_name.trim().is_empty();
    let mkdir_fg = if can_mkdir { brand_deep } else { rgba(p.ink_4) };
    let mkdir_bg = if can_mkdir {
        p.brand_mist
    } else {
        p.bg_tint_solid
    };
    let mkdir_box = row![
        container(
            text_input("新建文件夹名称…", &d.new_folder_name)
                .size(12.0)
                .padding([5, 9])
                .style(borderless_input(p))
                .on_input(|v| Message::Hub(A::DriveNewFolderInput(v)))
                .on_submit(Message::Hub(A::DriveCreateFolder)),
        )
        .width(Length::Fixed(146.0))
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        button(
            row![
                ui_icon(UiIcon::Plus, 11.5, mkdir_fg),
                text("新建")
                    .size(11.4)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(mkdir_fg),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([5, 9])
        .style(flat_button(
            mkdir_bg,
            if can_mkdir { p.brand_soft } else { p.bg_tint_solid },
            mkdir_fg,
            8.0.into(),
        ))
        .on_press_maybe(can_mkdir.then_some(Message::Hub(A::DriveCreateFolder))),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let mut filter_bar = row![
        filter_pill("全部", HubDriveFilter::All, d.filter, p),
        filter_pill("文件夹", HubDriveFilter::Folders, d.filter, p),
        filter_pill("文档代码", HubDriveFilter::Docs, d.filter, p),
        filter_pill("图片", HubDriveFilter::Images, d.filter, p),
        filter_pill("音视频", HubDriveFilter::Media, d.filter, p),
        filter_pill("回收站", HubDriveFilter::Trash, d.filter, p),
        space::horizontal(),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if d.filter != HubDriveFilter::Trash {
        filter_bar = filter_bar.push(mkdir_box);
    }
    filter_bar = filter_bar.push(search_box);

    let mut body_col = column![
        row![
            crumbs,
            space::horizontal(),
            button(
                text(if d.loading { "刷新中…" } else { "刷新" })
                    .size(11.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([3, 8])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
            .on_press(Message::Hub(A::DriveRefresh)),
        ]
        .align_y(Alignment::Center),
        filter_bar,
    ]
    .spacing(8);

    // Optional per-room Sync Policy panel
    if d.sync_panel_open {
        let default_rule = DriveSyncRule::default();
        let rule = h.drive_sync_rules.get(room_id).unwrap_or(&default_rule);
        let mut dir_list = column![].spacing(4);
        if rule.local_dirs.is_empty() {
            dir_list = dir_list.push(
                text("尚未绑定本机文件夹。添加后可一键增量同步到本群云盘「/本地同步/」，支持 8 MiB 分片断点续传。")
                    .size(11.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        } else {
            for (idx, dir_path) in rule.local_dirs.iter().enumerate() {
                dir_list = dir_list.push(
                    row![
                        material_folder_icon(false, 16.0),
                        container(
                            text(dir_path.clone())
                                .size(11.5)
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        )
                        .width(Length::Fill)
                        .clip(true),
                        button(
                            text("移除")
                                .size(10.8)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        )
                        .padding([2, 7])
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, coral, 6.0.into()))
                        .on_press(Message::Hub(A::DriveSyncRemoveFolder(idx))),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                );
            }
        }

        let archive_row: Element<'a, Message> = if is_private_drive {
            row![
                ui_icon(UiIcon::Check, 12.0, brand_deep),
                text("私密云盘默认自动归档所有聊天附件（零拷贝秒存，与聊天面板双向同步）")
                    .size(11.6)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        } else {
            row![
                text("自动归档本群聊天附件（零拷贝秒存）：")
                    .size(11.8)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                toggle_chip("图片", rule.auto_images, 0, p),
                toggle_chip("视频", rule.auto_videos, 1, p),
                toggle_chip("音频", rule.auto_audios, 2, p),
                toggle_chip("文档", rule.auto_files, 3, p),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        };

        let sync_box = container(
            column![
                archive_row,
                hairline_h(p),
                row![
                    text("绑定本机同步目录")
                        .size(11.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(
                        row![
                            ui_icon(UiIcon::Plus, 11.0, brand_deep),
                            text("添加本机目录")
                                .size(11.2)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 9])
                    .style(flat_button(p.brand_mist, p.bg_paper, brand_deep, 7.0.into()))
                    .on_press(Message::Hub(A::DriveSyncPickFolder)),
                    button(
                        text(if d.syncing { "同步中…" } else { "立即增量同步" })
                            .size(11.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.brand_ink),
                    )
                    .padding([4, 11])
                    .style(flat_button(brand, brand_deep, p.brand_ink, 7.0.into()))
                    .on_press_maybe(
                        (!d.syncing && !rule.local_dirs.is_empty())
                            .then_some(Message::Hub(A::DriveSyncRunNow)),
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                dir_list,
                row![
                    text("仅同步后缀:")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    container(
                        text_input("留空=全部，如 pdf,docx,mp4,qdesign", &rule.include_exts)
                            .size(11.2)
                            .padding([4, 8])
                            .style(borderless_input(p))
                            .on_input(|v| Message::Hub(A::DriveSyncExtsInput(v))),
                    )
                    .width(Length::FillPortion(1))
                    .style(move |_| flat_surface(p.bg_paper, 7.0.into())),
                    text("排除目录:")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    container(
                        text_input(".git,target,node_modules,dist", &rule.exclude_patterns)
                            .size(11.2)
                            .padding([4, 8])
                            .style(borderless_input(p))
                            .on_input(|v| Message::Hub(A::DriveSyncExcludesInput(v))),
                    )
                    .width(Length::FillPortion(1))
                    .style(move |_| flat_surface(p.bg_paper, 7.0.into())),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(8),
        )
        .padding([10, 14])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));
        body_col = body_col.push(sync_box);
    }

    if let Some(status) = &d.status_note {
        body_col = body_col.push(
            container(
                text(status)
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([6, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 8.0.into())),
        );
    }

    // Active / failed Drive modal uploads for this room (persist across close/reopen!)
    let current_uploads: Vec<&HubDriveUpload> = h
        .drive_uploads
        .iter()
        .filter(|u| {
            !u.share_to_chat
                && u.room_id == room_id
                && u.parent_id == d.current_parent
                && d.filter != HubDriveFilter::Trash
        })
        .collect();
    let other_folder_uploads: Vec<&HubDriveUpload> = h
        .drive_uploads
        .iter()
        .filter(|u| {
            !u.share_to_chat
                && u.room_id == room_id
                && (u.parent_id != d.current_parent || d.filter == HubDriveFilter::Trash)
        })
        .collect();

    if let Some(first_other) = other_folder_uploads.first() {
        let jump_parent = first_other.parent_id.clone();
        body_col = body_col.push(
            container(
                row![
                    leaf_dot(6.5, brand),
                    text(format!(
                        "其他目录有 {} 个文件正在上传或待重试（{}）",
                        other_folder_uploads.len(),
                        first_other.name
                    ))
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                    space::horizontal(),
                    button(
                        text("跳转查看")
                            .size(11.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([3, 9])
                    .style(flat_button(p.bg_paper, p.brand_soft, brand_deep, 6.0.into()))
                    .on_press(Message::Hub(A::DriveNavigate(jump_parent))),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 8.0.into())),
        );
    }

    // File & Folder table rows using crisp Material icons
    let visible: Vec<&HubDriveNode> = d
        .listing
        .nodes
        .iter()
        .filter(|n| matches_filter(n, d.filter))
        .collect();

    let mut list_col = column![].spacing(4);
    for up in &current_uploads {
        let pct = if up.total_size == 0 {
            0.0
        } else {
            (up.transferred as f32 / up.total_size as f32).clamp(0.0, 1.0)
        };
        let pct_int = (pct * 100.0).round() as u32;
        let is_failed = matches!(up.phase, HubDriveUploadPhase::Failed(_));
        let status_txt = match &up.phase {
            HubDriveUploadPhase::Hashing => format!(
                "正在校验哈希 · {pct_int}% ({} / {})",
                format_bytes(up.transferred),
                format_bytes(up.total_size)
            ),
            HubDriveUploadPhase::Uploading => {
                let prefix = if up.resumed { "断点续传中" } else { "正在上传" };
                if up.bytes_per_sec > 0 {
                    format!(
                        "{prefix} · {pct_int}% · {} / {} · {}/s",
                        format_bytes(up.transferred),
                        format_bytes(up.total_size),
                        format_bytes(up.bytes_per_sec),
                    )
                } else {
                    format!(
                        "{prefix} · {pct_int}% · {} / {}",
                        format_bytes(up.transferred),
                        format_bytes(up.total_size),
                    )
                }
            }
            HubDriveUploadPhase::Finalizing | HubDriveUploadPhase::Done => {
                if up.instant {
                    "秒传完成 · 正在刷新列表…".to_owned()
                } else {
                    "100% · 正在写入云盘…".to_owned()
                }
            }
            HubDriveUploadPhase::Failed(err) => format!("上传失败：{err}"),
        };

        let mut mid_col = column![
            row![
                text(&up.name)
                    .size(12.6)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text(format_bytes(up.total_size)).size(10.8).color(ink3),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(status_txt)
                .size(11.0)
                .shaping(text::Shaping::Advanced)
                .color(if is_failed { coral } else { brand_deep }),
        ]
        .spacing(4)
        .width(Length::Fill);

        if !is_failed {
            let filled_w = match up.phase {
                HubDriveUploadPhase::Finalizing | HubDriveUploadPhase::Done => 380.0,
                _ => (380.0 * pct).max(8.0),
            };
            mid_col = mid_col.push(
                container(
                    container(space())
                        .width(Length::Fixed(filled_w))
                        .height(Length::Fixed(5.0))
                        .style(move |_| flat_surface(brand, 999.0.into())),
                )
                .width(Length::Fixed(380.0))
                .height(Length::Fixed(5.0))
                .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
            );
        }

        let mut up_actions = row![].spacing(6).align_y(Alignment::Center);
        if is_failed {
            up_actions = up_actions
                .push(
                    button(
                        text("重试")
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([4, 9])
                    .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 6.0.into()))
                    .on_press(Message::Hub(A::DriveUploadRetry(up.id.clone()))),
                )
                .push(
                    button(
                        text("关闭")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([4, 8])
                    .style(flat_button(Color::TRANSPARENT, p.bg_paper, ink3, 6.0.into()))
                    .on_press(Message::Hub(A::DriveUploadCancel(up.id.clone()))),
                );
        } else if matches!(
            up.phase,
            HubDriveUploadPhase::Hashing | HubDriveUploadPhase::Uploading
        ) {
            up_actions = up_actions.push(
                button(
                    text("取消")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                )
                .padding([4, 9])
                .style(flat_button(p.coral_soft, p.coral_soft, coral, 6.0.into()))
                .on_press(Message::Hub(A::DriveUploadCancel(up.id.clone()))),
            );
        }

        list_col = list_col.push(
            container(
                row![
                    crate::views::hub_msg_menu::hub_file_type_icon(&up.name, 26.0),
                    mid_col,
                    up_actions,
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .padding([9, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(if is_failed { p.coral_soft } else { p.brand_mist }, 9.0.into())),
        );
    }

    if visible.is_empty() && current_uploads.is_empty() {
        let empty_msg = if d.loading {
            "正在加载云盘目录…"
        } else if d.filter == HubDriveFilter::Trash {
            "回收站为空"
        } else if !d.search.trim().is_empty() {
            "未找到匹配的云盘文件"
        } else {
            "当前目录暂无文件，点击右上角「上传文件」或直接拖入文件即可上传。"
        };
        list_col = list_col.push(
            container(
                column![
                    material_folder_icon(true, 40.0),
                    text(empty_msg)
                        .size(12.2)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([42, 20])
            .align_x(Alignment::Center),
        );
    } else {
        for node in visible {
            let icon_el: Element<'a, Message> = if node.is_dir {
                material_folder_icon(false, 22.0)
            } else {
                crate::views::hub_msg_menu::hub_file_type_icon(&node.name, 22.0)
            };
            let renaming_this = d.renaming_id.as_deref() == Some(node.id.as_str());
            let name_el: Element<'a, Message> = if renaming_this {
                row![
                    container(
                        text_input("输入新名称", &d.rename_input)
                            .size(12.2)
                            .padding([4, 8])
                            .style(borderless_input(p))
                            .on_input(|v| Message::Hub(A::DriveRenameInput(v)))
                            .on_submit(Message::Hub(A::DriveSubmitRename)),
                    )
                    .width(Length::Fixed(220.0))
                    .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
                    button(text("保存").size(11.0).color(p.brand_ink))
                        .padding([4, 8])
                        .style(flat_button(brand, brand_deep, p.brand_ink, 6.0.into()))
                        .on_press(Message::Hub(A::DriveSubmitRename)),
                    button(text("取消").size(11.0).color(ink3))
                        .padding([4, 7])
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
                        .on_press(Message::Hub(A::DriveCancelRename)),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
            } else {
                let click_msg = if node.is_dir && d.filter != HubDriveFilter::Trash {
                    Some(Message::Hub(A::DriveNavigate(node.id.clone())))
                } else if !node.is_dir && d.filter != HubDriveFilter::Trash {
                    Some(Message::Hub(A::DriveDownload {
                        node_id: node.id.clone(),
                        name: node.name.clone(),
                        open_after: true,
                    }))
                } else {
                    None
                };
                button(
                    column![
                        text(&node.name)
                            .size(12.6)
                            .font(if node.is_dir { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text(if node.is_dir {
                            format!("文件夹 · {}", node.uploader_name)
                        } else {
                            format!("{} · {}", format_bytes(node.size), node.uploader_name)
                        })
                        .size(10.6)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    ]
                    .spacing(1),
                )
                .padding([2, 4])
                .style(flat_button(Color::TRANSPARENT, Color::TRANSPARENT, ink1, 6.0.into()))
                .on_press_maybe(click_msg)
                .into()
            };

            let dl_key = format!("drv:{}", node.id);
            let dl_info = (!node.is_dir).then(|| h.downloads.get(&dl_key)).flatten();
            let dl_active = !node.is_dir && d.downloading.contains(&node.id);

            let mut actions = row![].spacing(4).align_y(Alignment::Center);
            if d.filter == HubDriveFilter::Trash {
                if node.can_modify {
                    actions = actions
                        .push(
                            button(
                                text("还原")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([4, 9])
                            .style(flat_button(p.brand_mist, p.bg_tint_solid, brand_deep, 6.0.into()))
                            .on_press(Message::Hub(A::DriveRestore(node.id.clone()))),
                        )
                        .push(
                            button(
                                text("彻底删除")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(coral),
                            )
                            .padding([4, 9])
                            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, coral, 6.0.into()))
                            .on_press(Message::Hub(A::DriveDelete {
                                node_id: node.id.clone(),
                                permanent: true,
                            })),
                        );
                }
            } else {
                if !node.is_dir {
                    let dl_btn: Element<'a, Message> = if dl_active {
                        let pausing =
                            dl_info.is_some_and(|x| matches!(x.phase, HubDownloadPhase::Paused));
                        if pausing {
                            button(
                                text("暂停中…")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            )
                            .padding([4, 8])
                            .style(flat_button(p.bg_tint_solid, p.bg_tint_solid, ink3, 6.0.into()))
                            .into()
                        } else {
                            button(
                                text("暂停")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(coral),
                            )
                            .padding([4, 9])
                            .style(flat_button(p.coral_soft, p.coral_soft, coral, 6.0.into()))
                            .on_press(Message::Hub(A::PauseDriveDownload(node.id.clone())))
                            .into()
                        }
                    } else if let Some(info) = dl_info {
                        let lbl = match &info.phase {
                            HubDownloadPhase::Paused => "继续下载",
                            HubDownloadPhase::Failed(_) if info.downloaded > 0 => "继续下载",
                            HubDownloadPhase::Failed(_) => "重试",
                            HubDownloadPhase::Downloading => "暂停",
                        };
                        button(
                            text(lbl)
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.brand_ink),
                        )
                        .padding([4, 9])
                        .style(flat_button(brand, brand_deep, p.brand_ink, 6.0.into()))
                        .on_press(Message::Hub(A::DriveDownload {
                            node_id: node.id.clone(),
                            name: node.name.clone(),
                            open_after: false,
                        }))
                        .into()
                    } else {
                        button(
                            row![
                                ui_icon(UiIcon::Download, 11.5, ink2),
                                text("下载")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([4, 8])
                        .style(flat_button(p.bg_tint_solid, p.brand_mist, ink2, 6.0.into()))
                        .on_press(Message::Hub(A::DriveDownload {
                            node_id: node.id.clone(),
                            name: node.name.clone(),
                            open_after: false,
                        }))
                        .into()
                    };

                    actions = actions
                        .push(
                            button(
                                text(if is_private_drive { "发到聊天" } else { "发到群聊" })
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([4, 8])
                            .style(flat_button(p.brand_mist, p.bg_tint_solid, brand_deep, 6.0.into()))
                            .on_press(Message::Hub(A::DriveShareToChat(node.id.clone()))),
                        )
                        .push(dl_btn);
                }
                if node.can_modify && !renaming_this {
                    actions = actions
                        .push(
                            button(ui_icon(UiIcon::Pencil, 12.0, ink3))
                                .padding([5, 7])
                                .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
                                .on_press(Message::Hub(A::DriveStartRename(
                                    node.id.clone(),
                                    node.name.clone(),
                                ))),
                        )
                        .push(
                            button(ui_icon(UiIcon::Trash, 12.0, coral))
                                .padding([5, 7])
                                .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, coral, 6.0.into()))
                                .on_press(Message::Hub(A::DriveDelete {
                                    node_id: node.id.clone(),
                                    permanent: false,
                                })),
                        );
                }
            }

            let mut row_col = column![
                row![
                    icon_el,
                    container(name_el).width(Length::Fill).clip(true),
                    actions,
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            ]
            .spacing(6);

            if let Some(info) = dl_info {
                let total = if info.total_size > 0 {
                    info.total_size
                } else {
                    node.size
                };
                let pct = if total > 0 {
                    (info.downloaded as f32 / total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let pct_int = (pct * 100.0).round() as u32;
                let bar_w = 260.0;
                let filled_w = (bar_w * pct).max(
                    if matches!(info.phase, HubDownloadPhase::Downloading) || info.downloaded > 0 {
                        6.0
                    } else {
                        0.0
                    },
                );
                let fill_color = match &info.phase {
                    HubDownloadPhase::Downloading => brand,
                    HubDownloadPhase::Paused => brand_deep,
                    HubDownloadPhase::Failed(_) => coral,
                };
                let (dl_txt, dl_color) = match &info.phase {
                    HubDownloadPhase::Downloading => {
                        let prefix = if info.resumed { "断点续传" } else { "下载中" };
                        let s = if total > 0 && info.bytes_per_sec > 0 {
                            format!(
                                "{prefix} · {pct_int}% · {} / {} · {}/s",
                                format_bytes(info.downloaded),
                                format_bytes(total),
                                format_bytes(info.bytes_per_sec),
                            )
                        } else if total > 0 && info.downloaded > 0 {
                            format!(
                                "{prefix} · {pct_int}% · {} / {}",
                                format_bytes(info.downloaded),
                                format_bytes(total),
                            )
                        } else {
                            "正在连接云盘下载…".to_owned()
                        };
                        (s, brand_deep)
                    }
                    HubDownloadPhase::Paused => (
                        if total > 0 {
                            format!(
                                "已暂停 · {pct_int}%（{} / {}）· 支持断点续传",
                                format_bytes(info.downloaded),
                                format_bytes(total),
                            )
                        } else {
                            format!(
                                "已暂停 · 已下载 {} · 支持断点续传",
                                format_bytes(info.downloaded),
                            )
                        },
                        ink2,
                    ),
                    HubDownloadPhase::Failed(err) => (err.clone(), coral),
                };

                row_col = row_col.push(
                    row![
                        container(
                            container(space())
                                .width(Length::Fixed(filled_w))
                                .height(Length::Fixed(5.0))
                                .style(move |_| flat_surface(fill_color, 999.0.into())),
                        )
                        .width(Length::Fixed(bar_w))
                        .height(Length::Fixed(5.0))
                        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
                        text(dl_txt)
                            .size(10.8)
                            .shaping(text::Shaping::Advanced)
                            .color(dl_color),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            }

            let row_card = container(row_col)
                .padding([8, 12])
                .width(Length::Fill)
                .style(move |_| flat_surface(if dark { p.bg_tint_solid } else { p.bg_paper }, 9.0.into()));

            list_col = list_col.push(row_card);
        }
    }

    let list_h = if d.sync_panel_open { 260.0 } else { 420.0 };
    let list_scroll = scrollable(list_col)
        .height(Length::Fixed(list_h))
        .width(Length::Fill);

    let mut list_layers = stack![list_scroll]
        .width(Length::Fill)
        .height(Length::Fixed(list_h));
    if h.file_drag_hover {
        let drop_bg = if dark {
            Color::from_rgba(0.11, 0.19, 0.16, 0.90)
        } else {
            Color::from_rgba(0.92, 0.98, 0.95, 0.92)
        };
        list_layers = list_layers.push(
            container(
                container(
                    column![
                        ui_icon(UiIcon::CloudCheck, 28.0, brand),
                        text("松开鼠标，立即上传到当前云盘目录")
                            .size(13.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                        text("支持多文件并发上传、8 MiB 分片断点续传与秒传")
                            .size(11.2)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(6)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| container::Style {
                    background: Some(drop_bg.into()),
                    border: Border {
                        color: brand,
                        width: 2.0,
                        radius: 12.0.into(),
                    },
                    ..Default::default()
                }),
            )
            .padding(8)
            .width(Length::Fill)
            .height(Length::Fill),
        );
    }

    body_col = body_col.push(hairline_h(p)).push(list_layers);

    let modal_card = opaque(
        container(
            column![
                container(header).padding([14, 18]),
                hairline_h(p),
                container(body_col).padding([12, 18]),
            ],
        )
        .max_width(880.0)
        .width(Length::Fill)
        .style(move |_| paper_shadow_style(p, 16.0, 10.0, 32.0)),
    );

    Some(
        mouse_area(
            container(modal_card)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(24)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(scrim, 0.0.into())),
        )
        .on_press(Message::Hub(A::CloseRoomDrive))
        .into(),
    )
}

/// Outgoing message bubble rendered directly inside the chat timeline for in-progress
/// (or failed) personal private drive uploads — displays a real-time progress bar & speed
/// right in the chat panel instead of cluttering the composer.
pub(crate) fn view_drive_upload_row<'a>(
    h: &'a Hub,
    upload: &'a HubDriveUpload,
    p: Palette,
) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let pct = if upload.total_size == 0 {
        0.0
    } else {
        (upload.transferred as f32 / upload.total_size as f32).clamp(0.0, 1.0)
    };
    let pct_int = (pct * 100.0).round() as u32;

    let (dot_color, header_label, header_color) = match &upload.phase {
        HubDriveUploadPhase::Hashing => (brand, "私密云盘 · 正在校验哈希", brand_deep),
        HubDriveUploadPhase::Uploading => (
            brand,
            if upload.resumed {
                "私密云盘 · 断点续传中"
            } else {
                "私密云盘 · 正在上传"
            },
            brand_deep,
        ),
        HubDriveUploadPhase::Finalizing => (
            brand,
            if upload.instant {
                "私密云盘 · 秒传完成"
            } else {
                "私密云盘 · 正在同步"
            },
            brand_deep,
        ),
        HubDriveUploadPhase::Done => (
            brand,
            if upload.instant {
                "私密云盘 · 秒传完成"
            } else {
                "私密云盘 · 已存入云盘"
            },
            brand_deep,
        ),
        HubDriveUploadPhase::Failed(_) => (coral, "私密云盘 · 上传失败", coral),
    };

    let header_row = row![
        leaf_dot(6.5, dot_color),
        text(header_label)
            .size(10.8)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(header_color),
        space::horizontal(),
        text(format_bytes(upload.total_size))
            .size(11.0)
            .color(ink3),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let file_row = row![
        crate::views::hub_msg_menu::hub_file_type_icon(&upload.name, 34.0),
        container(
            text(&upload.name)
                .size(13.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut body_col = column![header_row, file_row].spacing(8);

    match &upload.phase {
        HubDriveUploadPhase::Hashing
        | HubDriveUploadPhase::Uploading
        | HubDriveUploadPhase::Finalizing
        | HubDriveUploadPhase::Done => {
            let filled_w = match upload.phase {
                HubDriveUploadPhase::Finalizing | HubDriveUploadPhase::Done => 330.0,
                _ => (330.0 * pct).max(8.0),
            };
            let bar = container(
                container(space())
                    .width(Length::Fixed(filled_w))
                    .height(Length::Fixed(6.0))
                    .style(move |_| flat_surface(brand, 999.0.into())),
            )
            .width(Length::Fixed(330.0))
            .height(Length::Fixed(6.0))
            .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into()));

            let status_txt = match &upload.phase {
                HubDriveUploadPhase::Hashing => format!(
                    "校验中 · {pct_int}% ({} / {})",
                    format_bytes(upload.transferred),
                    format_bytes(upload.total_size),
                ),
                HubDriveUploadPhase::Uploading => {
                    if upload.bytes_per_sec > 0 {
                        format!(
                            "{pct_int}% · {} / {} · {}/s",
                            format_bytes(upload.transferred),
                            format_bytes(upload.total_size),
                            format_bytes(upload.bytes_per_sec),
                        )
                    } else if upload.transferred > 0 {
                        format!(
                            "{pct_int}% · {} / {}",
                            format_bytes(upload.transferred),
                            format_bytes(upload.total_size),
                        )
                    } else {
                        "正在连接云盘上传…".to_owned()
                    }
                }
                HubDriveUploadPhase::Finalizing => "100% · 正在写入聊天记录…".to_owned(),
                HubDriveUploadPhase::Done => "✓ 已上传到私密云盘".to_owned(),
                HubDriveUploadPhase::Failed(_) => unreachable!(),
            };

            let mut footer = row![
                text(status_txt)
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(if matches!(upload.phase, HubDriveUploadPhase::Done) {
                        brand_deep
                    } else {
                        ink2
                    }),
                space::horizontal(),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if matches!(
                upload.phase,
                HubDriveUploadPhase::Hashing | HubDriveUploadPhase::Uploading
            ) {
                footer = footer.push(
                    button(
                        text("取消")
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([3, 9])
                    .style(flat_button(p.coral_soft, p.coral_soft, coral, 7.0.into()))
                    .on_press(Message::Hub(A::DriveUploadCancel(upload.id.clone()))),
                );
            }

            body_col = body_col.push(bar).push(footer);
        }
        HubDriveUploadPhase::Failed(err) => {
            body_col = body_col
                .push(
                    text(err)
                        .size(11.4)
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                )
                .push(
                    row![
                        space::horizontal(),
                        button(
                            text("重试")
                                .size(11.2)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 10])
                        .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 7.0.into()))
                        .on_press(Message::Hub(A::DriveUploadRetry(upload.id.clone()))),
                        button(
                            text("关闭")
                                .size(11.2)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([4, 9])
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 7.0.into()))
                        .on_press(Message::Hub(A::DriveUploadCancel(upload.id.clone()))),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
        }
    }

    let card = container(body_col)
        .padding([12, 15])
        .width(Length::Fixed(362.0))
        .style(move |_| container::Style {
            background: Some(p.bg_user.into()),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 12.0.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.05, 0.09, 0.14, if dark { 0.30 } else { 0.075 }),
                offset: Vector::new(0.0, 2.0),
                blur_radius: 11.0,
            },
            ..Default::default()
        });

    let own_id = h.device.as_ref().map(|d| d.id.as_str());
    let own_name = h.device.as_ref().map(|d| d.name.as_str()).unwrap_or("我");
    let msg_stack = column![
        text("刚刚").size(10.5).color(ink3),
        card,
    ]
    .spacing(4)
    .align_x(Alignment::End);

    row![
        space::horizontal(),
        msg_stack,
        crate::views::hub_avatars::user_avatar(h, own_id, own_name, 30.0, false, p),
    ]
    .spacing(10)
    .width(Length::Fill)
    .align_y(Alignment::Start)
    .into()
}
