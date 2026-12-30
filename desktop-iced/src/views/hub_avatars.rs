//! QuickAgent Hub built-in 16 cartoon avatars & custom avatar picker UI.

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, Message},
    theme::*,
    views::{bold_font, hub::{hairline_h, paper_shadow_style}, semibold_font, ui_font},
};
use iced::{
    Alignment, Border, Color, ContentFit, Element, Length, Padding,
    widget::{button, column, container, image, mouse_area, row, scrollable, space, text},
};
use std::sync::OnceLock;

pub struct AvatarPresetDef {
    pub id: &'static str,
    pub label: &'static str,
    bytes: &'static [u8],
}

pub const BUILTIN_AVATARS: &[AvatarPresetDef] = &[
    AvatarPresetDef { id: "av_sprout", label: "小绿团", bytes: include_bytes!("../../assets/hub-avatars/av_sprout.png") },
    AvatarPresetDef { id: "av_cat", label: "橘猫工", bytes: include_bytes!("../../assets/hub-avatars/av_cat.png") },
    AvatarPresetDef { id: "av_shiba", label: "柴犬", bytes: include_bytes!("../../assets/hub-avatars/av_shiba.png") },
    AvatarPresetDef { id: "av_bunny", label: "白兔", bytes: include_bytes!("../../assets/hub-avatars/av_bunny.png") },
    AvatarPresetDef { id: "av_panda", label: "熊猫", bytes: include_bytes!("../../assets/hub-avatars/av_panda.png") },
    AvatarPresetDef { id: "av_fox", label: "小狐狸", bytes: include_bytes!("../../assets/hub-avatars/av_fox.png") },
    AvatarPresetDef { id: "av_bear", label: "暖心熊", bytes: include_bytes!("../../assets/hub-avatars/av_bear.png") },
    AvatarPresetDef { id: "av_penguin", label: "企鹅", bytes: include_bytes!("../../assets/hub-avatars/av_penguin.png") },
    AvatarPresetDef { id: "av_frog", label: "青蛙王", bytes: include_bytes!("../../assets/hub-avatars/av_frog.png") },
    AvatarPresetDef { id: "av_corgi", label: "柯基", bytes: include_bytes!("../../assets/hub-avatars/av_corgi.png") },
    AvatarPresetDef { id: "av_koala", label: "考拉", bytes: include_bytes!("../../assets/hub-avatars/av_koala.png") },
    AvatarPresetDef { id: "av_owl", label: "猫头鹰", bytes: include_bytes!("../../assets/hub-avatars/av_owl.png") },
    AvatarPresetDef { id: "av_bot", label: "小机灵", bytes: include_bytes!("../../assets/hub-avatars/av_bot.png") },
    AvatarPresetDef { id: "av_astro", label: "星际猫", bytes: include_bytes!("../../assets/hub-avatars/av_astro.png") },
    AvatarPresetDef { id: "av_dino", label: "小恐龙", bytes: include_bytes!("../../assets/hub-avatars/av_dino.png") },
    AvatarPresetDef { id: "av_capy", label: "水豚君", bytes: include_bytes!("../../assets/hub-avatars/av_capy.png") },
    AvatarPresetDef { id: "av_labrador", label: "拉布拉多", bytes: include_bytes!("../../assets/hub-avatars/av_labrador.png") },
    AvatarPresetDef { id: "av_ragdoll", label: "布偶猫", bytes: include_bytes!("../../assets/hub-avatars/av_ragdoll.png") },
    AvatarPresetDef { id: "av_dalang", label: "大狼", bytes: include_bytes!("../../assets/hub-avatars/av_dalang.png") },
    AvatarPresetDef { id: "av_hermitcrab", label: "寄居蟹", bytes: include_bytes!("../../assets/hub-avatars/av_hermitcrab.png") },
];

fn preset_handles() -> &'static [image::Handle] {
    static HANDLES: OnceLock<Vec<image::Handle>> = OnceLock::new();
    HANDLES.get_or_init(|| {
        BUILTIN_AVATARS
            .iter()
            .map(|a| image::Handle::from_bytes(a.bytes.to_vec()))
            .collect()
    })
}

pub fn preset_handle(preset_id: &str) -> Option<image::Handle> {
    let clean = preset_id.strip_prefix("preset:").unwrap_or(preset_id);
    let idx = BUILTIN_AVATARS.iter().position(|a| a.id == clean)?;
    Some(preset_handles()[idx].clone())
}

fn is_dark_palette(p: Palette) -> bool {
    p.bg_paper.r < 0.25
}

fn letter_avatar<'a>(name: &str, size: f32, active: bool, p: Palette) -> Element<'a, Message> {
    let initial: String = name
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "H".into());
    let dark = is_dark_palette(p);
    let hash = name
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    let (bg, fg) = if active {
        (rgba(p.brand), p.brand_ink)
    } else if dark {
        match hash % 4 {
            0 => (Color::from_rgb8(0x1B, 0x38, 0x2F), Color::from_rgb8(0x6C, 0xE2, 0xB8)),
            1 => (Color::from_rgb8(0x1B, 0x30, 0x44), Color::from_rgb8(0x7D, 0xC4, 0xFA)),
            2 => (Color::from_rgb8(0x36, 0x2C, 0x1D), Color::from_rgb8(0xF0, 0xC9, 0x7A)),
            _ => (Color::from_rgb8(0x2B, 0x27, 0x3E), Color::from_rgb8(0xBA, 0xAC, 0xF7)),
        }
    } else {
        match hash % 4 {
            0 => (Color::from_rgb8(0xE3, 0xF4, 0xED), Color::from_rgb8(0x0E, 0x6B, 0x4E)),
            1 => (Color::from_rgb8(0xE6, 0xF1, 0xFC), Color::from_rgb8(0x1D, 0x5E, 0xA8)),
            2 => (Color::from_rgb8(0xFB, 0xF2, 0xE0), Color::from_rgb8(0x9A, 0x62, 0x0A)),
            _ => (Color::from_rgb8(0xF0, 0xEC, 0xFA), Color::from_rgb8(0x5B, 0x43, 0x9C)),
        }
    };
    container(
        text(initial)
            .size((size * 0.43).round())
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(move |_| flat_surface(bg, (size / 2.0).into()))
    .into()
}

/// Resolve avatar spec (`preset:av_*` or `custom:<ver>`) for an account and render crisp circular UI.
pub(crate) fn user_avatar<'a>(
    h: &'a Hub,
    account_id: Option<&str>,
    fallback_name: &str,
    size: f32,
    active: bool,
    p: Palette,
) -> Element<'a, Message> {
    let spec: Option<&str> = account_id.and_then(|aid| {
        if h.device.as_ref().is_some_and(|d| d.id == aid) && !h.me_avatar.is_empty() {
            Some(h.me_avatar.as_str())
        } else {
            h.user_avatars.get(aid).map(String::as_str)
        }
    });

    if let Some(raw) = spec {
        if let Some(handle) = preset_handle(raw) {
            return container(
                image(handle)
                    .width(Length::Fixed(size))
                    .height(Length::Fixed(size))
                    .content_fit(ContentFit::Cover),
            )
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .into();
        }
        if raw.starts_with("custom:")
            && let Some(aid) = account_id
            && let Some(path) = h.avatar_cache.get(&format!("{aid}:{raw}"))
        {
            return container(
                image(image::Handle::from_path(path.clone()))
                    .width(Length::Fixed(size))
                    .height(Length::Fixed(size))
                    .content_fit(ContentFit::Cover),
            )
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .into();
        }
    }

    letter_avatar(fallback_name, size, active, p)
}

/// Borderless Pure-Paper floating avatar selector card (16 built-in cartoon avatars + upload custom image).
pub(crate) fn view_avatar_picker_overlay<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let ready = !h.busy && !h.uploading;

    let me_id = h.device.as_ref().map(|d| d.id.as_str());
    let me_name = h
        .device
        .as_ref()
        .map(|d| d.name.as_str())
        .unwrap_or("用户");

    let header = row![
        user_avatar(h, me_id, me_name, 46.0, false, p),
        column![
            text("设置我的 Hub 头像")
                .size(15.2)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text("选择 20 款内置头像，或上传自定义图片（自动居中裁圆）")
                .size(11.4)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(3)
        .width(Length::Fill),
        button(ui_icon(UiIcon::Close, 14.0, ink3))
            .padding([6, 8])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_solid,
                ink2,
                8.0.into(),
            ))
            .on_press(Message::Hub(A::CloseAvatarPicker)),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let action_row = row![
        button(
            row![
                ui_icon(UiIcon::Paperclip, 13.0, p.brand_ink),
                text(if h.uploading { "上传中…" } else { "上传本地头像" })
                    .size(12.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([7, 13])
        .style(flat_button(brand, brand_deep, p.brand_ink, 9.0.into()))
        .on_press_maybe(ready.then_some(Message::Hub(A::PickCustomAvatar))),
        button(
            text("恢复默认字母头像")
                .size(11.8)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([7, 11])
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_solid,
            ink2,
            9.0.into(),
        ))
        .on_press_maybe(
            (ready && !h.me_avatar.is_empty())
                .then_some(Message::Hub(A::SelectPresetAvatar(String::new()))),
        ),
        space::horizontal(),
        text(if h.me_avatar.starts_with("custom:") {
            "当前：自定义头像"
        } else if let Some(pid) = h.me_avatar.strip_prefix("preset:") {
            BUILTIN_AVATARS
                .iter()
                .find(|a| a.id == pid)
                .map(|a| a.label)
                .unwrap_or("内置卡通头像")
        } else {
            "当前：默认首字母"
        })
        .size(11.4)
        .shaping(text::Shaping::Advanced)
        .color(brand_deep),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let handles = preset_handles();
    let mut grid = column![].spacing(10);
    const COLS: usize = 5;
    for chunk_idx in (0..BUILTIN_AVATARS.len()).step_by(COLS) {
        let mut r = row![].spacing(8);
        for i in chunk_idx..(chunk_idx + COLS).min(BUILTIN_AVATARS.len()) {
            let av = &BUILTIN_AVATARS[i];
            let full_id = format!("preset:{}", av.id);
            let selected = h.me_avatar == full_id;
            let cell = button(
                column![
                    container(
                        image(handles[i].clone())
                            .width(Length::Fixed(58.0))
                            .height(Length::Fixed(58.0))
                            .content_fit(ContentFit::Cover),
                    )
                    .padding(3)
                    .style(move |_| container::Style {
                        background: Some(Color::TRANSPARENT.into()),
                        border: Border {
                            color: if selected { brand } else { Color::TRANSPARENT },
                            width: if selected { 2.0 } else { 0.0 },
                            radius: 999.0.into(),
                        },
                        ..Default::default()
                    }),
                    text(av.label)
                        .size(11.0)
                        .font(if selected { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if selected { brand_deep } else { ink2 }),
                ]
                .spacing(4)
                .align_x(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([7, 2])
            .style(flat_button(
                if selected { p.brand_mist } else { Color::TRANSPARENT },
                p.brand_mist,
                ink1,
                12.0.into(),
            ))
            .on_press_maybe(ready.then_some(Message::Hub(A::SelectPresetAvatar(full_id))));
            r = r.push(cell);
        }
        let remainder = COLS - (BUILTIN_AVATARS.len() - chunk_idx).min(COLS);
        for _ in 0..remainder {
            r = r.push(space().width(Length::Fill));
        }
        grid = grid.push(r);
    }

    let card = container(
        column![
            header,
            hairline_h(p),
            action_row,
            scrollable(grid.padding(Padding::from([4, 2]))).height(Length::Fixed(434.0)),
        ]
        .spacing(12),
    )
    .padding(20)
    .width(Length::Fixed(520.0))
    .style(move |_| paper_shadow_style(p, 16.0, 10.0, 32.0));

    mouse_area(
        container(mouse_area(card).on_press(Message::Hub(A::CloseMsgMenu)))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_| flat_surface(Color::from_rgba(0.03, 0.05, 0.08, 0.34), 0.0.into())),
    )
    .on_press(Message::Hub(A::CloseAvatarPicker))
    .into()
}
