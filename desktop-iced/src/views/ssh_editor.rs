//! Built-in visual remote file editor tab inside the SSH Workbench.
//! Powered by QuickAgent's GPU-accelerated `CodeEditor` (`qa-editor-core`),
//! giving full syntax highlighting, line numbers, folding, multi-cursor, and `Ctrl+S` save-to-remote.

use crate::code_editor::CodeEditor;
use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::state::*;
use crate::theme::*;
use crate::views::editor::language_label;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length};

pub fn view_ssh_file_editor<'a>(
    tab: &'a SshFileEditorTab,
    server_name: &str,
    font_size: f32,
    is_dark: bool,
    p: Palette,
) -> (Element<'a, Message>, Element<'a, Message>) {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let file_name = tab
        .path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&tab.path);
    let lang = language_label(&tab.path);
    let cur = tab.code.cursor_pos();
    let total_lines = tab.code.line_count();
    let tab_key = tab.tab_key.clone();

    let status_pill: Element<'a, Message> = if tab.loading {
        container(
            text("读取远端文件…")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into()))
        .into()
    } else if tab.saving {
        container(
            text("正在保存回远端…")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.brand_soft, 999.0.into()))
        .into()
    } else if tab.error.is_some() {
        container(
            text("读取失败")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(coral),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(coral.scale_alpha(0.12), 999.0.into()))
        .into()
    } else if !tab.exists_on_remote {
        container(
            text("新文件 · 未保存")
                .size(10.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.brand_soft, 999.0.into()))
        .into()
    } else if tab.dirty {
        container(
            text("● 未保存")
                .size(10.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(coral),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(coral.scale_alpha(0.12), 999.0.into()))
        .into()
    } else {
        container(
            text("已同步远端")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.brand_soft, 999.0.into()))
        .into()
    };

    let perms_label = tab
        .permissions
        .map(|m| format!("{m:03o}"))
        .unwrap_or_default();

    let mut left_info = row![
        material_file_icon(file_name, 15.0),
        text(tab.path.clone())
            .size(11.8)
            .font(mono_font())
            .wrapping(text::Wrapping::None)
            .color(ink1),
        container(
            text(server_name.to_owned())
                .size(10.2)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([1, 7])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        status_pill,
    ]
    .spacing(7)
    .align_y(Alignment::Center);

    if !perms_label.is_empty() {
        left_info = left_info.push(
            text(format!("chmod {perms_label}"))
                .size(10.2)
                .font(mono_font())
                .color(ink3),
        );
    }

    let reload_key = tab_key.clone();
    let save_key = tab_key.clone();
    let copy_path = tab.path.clone();

    let tools_bar = container(
        row![
            left_info,
            space::horizontal(),
            text(format!(
                "{lang} · Ln {}, Col {} · {} 行",
                cur.line + 1,
                cur.col + 1,
                total_lines
            ))
            .size(10.5)
            .font(mono_font())
            .wrapping(text::Wrapping::None)
            .color(ink3),
            button(ui_icon(UiIcon::Copy, 12.0, ink2))
                .padding([4, 6])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::CopyToClipboard(copy_path, "已复制远端文件路径".into())),
            button(
                text("↻ 重载")
                    .size(10.8)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([4, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
            .on_press(Message::SshFileEditorReload(reload_key)),
            leaf_primary_btn(
                if tab.saving {
                    "保存中…"
                } else {
                    "保存 (Ctrl+S)"
                },
                p,
                Message::SshFileEditorSave(save_key),
            ),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([6, 12])
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    let canvas: Element<'a, Message> = if tab.loading {
        container(
            column![
                text("正在通过 SFTP 读取远端文件…")
                    .size(13.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(tab.path.clone())
                    .size(11.5)
                    .font(mono_font())
                    .color(ink3),
            ]
            .spacing(8)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
    } else if let Some(err) = &tab.error {
        let retry_key = tab.tab_key.clone();
        container(
            column![
                text("无法以文本模式打开此远端文件")
                    .size(14.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
                text(err.clone())
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                button(
                    text("重新尝试读取")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([6, 14])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into()))
                .on_press(Message::SshFileEditorReload(retry_key)),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(24)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
    } else {
        let action_key = tab.tab_key.clone();
        let editor = CodeEditor::new(&tab.code, &tab.path, p, is_dark, move |action| {
            Message::SshFileEditorAction {
                tab_key: action_key.clone(),
                action,
            }
        })
        .font_size(font_size)
        .editable(!tab.saving)
        .focused(tab.focused)
        .into_element();

        container(editor)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
            .into()
    };

    (tools_bar.into(), canvas)
}
