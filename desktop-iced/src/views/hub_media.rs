//! QuickAgent Hub rich media views:
//! - Original cute 2.5D "小绿团 Sprouty" (40) & "寄居蟹少女" (40) transparent sticker packs (bundled offline)
//! - Categorized full-color Unicode Emoji picker popover
//! - Inline image thumbnail preview (click to open full-screen Lightbox)
//! - Pure-Paper TIM-style file attachment & zero-disk live relay cards

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{
        HubAction as A, HubAttachmentMeta, HubDownloadPhase, HubLiveFileMeta,
        HubLiveTransferStatus, HubMail, HubPickerTab, Message,
    },
    theme::*,
    views::{
        hub::{hairline_h, paper_shadow_style},
        semibold_font, ui_font,
    },
    widgets::leaf_dot,
};
use iced::{
    Alignment, Border, Color, ContentFit, Element, Length, Padding, Shadow, Vector,
    widget::{button, column, container, image, mouse_area, row, scrollable, space, text},
};
use std::sync::OnceLock;

pub struct StickerDef {
    pub id: &'static str,
    pub label: &'static str,
    bytes: &'static [u8],
}

pub const SPROUTY_STICKERS: &[StickerDef] = &[
    StickerDef { id: "ok", label: "收到 OK", bytes: include_bytes!("../../assets/hub-stickers/ok.png") },
    StickerDef { id: "haha", label: "笑哭", bytes: include_bytes!("../../assets/hub-stickers/haha.png") },
    StickerDef { id: "coffee", label: "摸鱼咖啡", bytes: include_bytes!("../../assets/hub-stickers/coffee.png") },
    StickerDef { id: "work", label: "狂敲代码", bytes: include_bytes!("../../assets/hub-stickers/work.png") },
    StickerDef { id: "bug", label: "发现 Bug", bytes: include_bytes!("../../assets/hub-stickers/bug.png") },
    StickerDef { id: "love", label: "贴贴比心", bytes: include_bytes!("../../assets/hub-stickers/love.png") },
    StickerDef { id: "sleep", label: "困了想下班", bytes: include_bytes!("../../assets/hub-stickers/sleep.png") },
    StickerDef { id: "celebrate", label: "撒花发版", bytes: include_bytes!("../../assets/hub-stickers/celebrate.png") },
    StickerDef { id: "hi", label: "打招呼", bytes: include_bytes!("../../assets/hub-stickers/hi.png") },
    StickerDef { id: "thanks", label: "谢谢大佬", bytes: include_bytes!("../../assets/hub-stickers/thanks.png") },
    StickerDef { id: "thinking", label: "思考中", bytes: include_bytes!("../../assets/hub-stickers/thinking.png") },
    StickerDef { id: "clap", label: "鼓掌厉害", bytes: include_bytes!("../../assets/hub-stickers/clap.png") },
    StickerDef { id: "cry", label: "委屈哭哭", bytes: include_bytes!("../../assets/hub-stickers/cry.png") },
    StickerDef { id: "angry", label: "气鼓鼓", bytes: include_bytes!("../../assets/hub-stickers/angry.png") },
    StickerDef { id: "shy", label: "害羞脸红", bytes: include_bytes!("../../assets/hub-stickers/shy.png") },
    StickerDef { id: "cool", label: "稳了墨镜", bytes: include_bytes!("../../assets/hub-stickers/cool.png") },
    StickerDef { id: "rush", label: "火速赶来", bytes: include_bytes!("../../assets/hub-stickers/rush.png") },
    StickerDef { id: "idea", label: "灵光一现", bytes: include_bytes!("../../assets/hub-stickers/idea.png") },
    StickerDef { id: "loading", label: "大脑转圈", bytes: include_bytes!("../../assets/hub-stickers/loading.png") },
    StickerDef { id: "eat", label: "干饭去", bytes: include_bytes!("../../assets/hub-stickers/eat.png") },
    StickerDef { id: "cheer", label: "加油冲鸭", bytes: include_bytes!("../../assets/hub-stickers/cheer.png") },
    StickerDef { id: "sweat", label: "汗流浃背", bytes: include_bytes!("../../assets/hub-stickers/sweat.png") },
    StickerDef { id: "peek", label: "暗中观察", bytes: include_bytes!("../../assets/hub-stickers/peek.png") },
    StickerDef { id: "bye", label: "下班拜拜", bytes: include_bytes!("../../assets/hub-stickers/bye.png") },
    StickerDef { id: "milk_tea", label: "喝奶茶", bytes: include_bytes!("../../assets/hub-stickers/milk_tea.png") },
    StickerDef { id: "fish", label: "摸鱼中", bytes: include_bytes!("../../assets/hub-stickers/fish.png") },
    StickerDef { id: "rich", label: "发财暴富", bytes: include_bytes!("../../assets/hub-stickers/rich.png") },
    StickerDef { id: "check", label: "已阅收到", bytes: include_bytes!("../../assets/hub-stickers/check.png") },
    StickerDef { id: "praise", label: "大佬牛逼", bytes: include_bytes!("../../assets/hub-stickers/praise.png") },
    StickerDef { id: "hug", label: "抱抱贴贴", bytes: include_bytes!("../../assets/hub-stickers/hug.png") },
    StickerDef { id: "beg", label: "求求了", bytes: include_bytes!("../../assets/hub-stickers/beg.png") },
    StickerDef { id: "wink", label: "比耶 Wink", bytes: include_bytes!("../../assets/hub-stickers/wink.png") },
    StickerDef { id: "melt", label: "躺平融化", bytes: include_bytes!("../../assets/hub-stickers/melt.png") },
    StickerDef { id: "popcorn", label: "吃瓜看戏", bytes: include_bytes!("../../assets/hub-stickers/popcorn.png") },
    StickerDef { id: "shock", label: "震惊石化", bytes: include_bytes!("../../assets/hub-stickers/shock.png") },
    StickerDef { id: "facepalm", label: "无语扶额", bytes: include_bytes!("../../assets/hub-stickers/facepalm.png") },
    StickerDef { id: "rocket", label: "起飞上线", bytes: include_bytes!("../../assets/hub-stickers/rocket.png") },
    StickerDef { id: "music", label: "听歌摸鱼", bytes: include_bytes!("../../assets/hub-stickers/music.png") },
    StickerDef { id: "fire", label: "燃起来了", bytes: include_bytes!("../../assets/hub-stickers/fire.png") },
    StickerDef { id: "sleep_mask", label: "秒睡晚安", bytes: include_bytes!("../../assets/hub-stickers/sleep_mask.png") },
];

pub const HERMITCRAB_STICKERS: &[StickerDef] = &[
    StickerDef { id: "hc_ok", label: "收到 OK", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_ok.png") },
    StickerDef { id: "hc_haha", label: "笑哭", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_haha.png") },
    StickerDef { id: "hc_coffee", label: "摸鱼咖啡", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_coffee.png") },
    StickerDef { id: "hc_work", label: "狂敲代码", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_work.png") },
    StickerDef { id: "hc_bug", label: "发现 Bug", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_bug.png") },
    StickerDef { id: "hc_love", label: "贴贴比心", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_love.png") },
    StickerDef { id: "hc_sleep", label: "困了想下班", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_sleep.png") },
    StickerDef { id: "hc_celebrate", label: "撒花发版", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_celebrate.png") },
    StickerDef { id: "hc_hi", label: "打招呼", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_hi.png") },
    StickerDef { id: "hc_thanks", label: "谢谢大佬", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_thanks.png") },
    StickerDef { id: "hc_thinking", label: "思考中", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_thinking.png") },
    StickerDef { id: "hc_clap", label: "鼓掌厉害", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_clap.png") },
    StickerDef { id: "hc_cry", label: "委屈哭哭", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_cry.png") },
    StickerDef { id: "hc_angry", label: "气鼓鼓", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_angry.png") },
    StickerDef { id: "hc_shy", label: "害羞脸红", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_shy.png") },
    StickerDef { id: "hc_cool", label: "稳了墨镜", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_cool.png") },
    StickerDef { id: "hc_rush", label: "火速赶来", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_rush.png") },
    StickerDef { id: "hc_idea", label: "灵光一现", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_idea.png") },
    StickerDef { id: "hc_loading", label: "大脑转圈", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_loading.png") },
    StickerDef { id: "hc_eat", label: "干饭去", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_eat.png") },
    StickerDef { id: "hc_cheer", label: "加油冲鸭", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_cheer.png") },
    StickerDef { id: "hc_sweat", label: "汗流浃背", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_sweat.png") },
    StickerDef { id: "hc_peek", label: "暗中观察", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_peek.png") },
    StickerDef { id: "hc_bye", label: "下班拜拜", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_bye.png") },
    StickerDef { id: "hc_milk_tea", label: "喝奶茶", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_milk_tea.png") },
    StickerDef { id: "hc_fish", label: "摸鱼中", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_fish.png") },
    StickerDef { id: "hc_rich", label: "发财暴富", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_rich.png") },
    StickerDef { id: "hc_check", label: "已阅收到", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_check.png") },
    StickerDef { id: "hc_praise", label: "大佬牛逼", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_praise.png") },
    StickerDef { id: "hc_hug", label: "抱抱贴贴", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_hug.png") },
    StickerDef { id: "hc_beg", label: "求求了", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_beg.png") },
    StickerDef { id: "hc_wink", label: "比耶 Wink", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_wink.png") },
    StickerDef { id: "hc_melt", label: "躺平融化", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_melt.png") },
    StickerDef { id: "hc_popcorn", label: "吃瓜看戏", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_popcorn.png") },
    StickerDef { id: "hc_shock", label: "震惊石化", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_shock.png") },
    StickerDef { id: "hc_facepalm", label: "无语扶额", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_facepalm.png") },
    StickerDef { id: "hc_rocket", label: "起飞上线", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_rocket.png") },
    StickerDef { id: "hc_music", label: "听歌摸鱼", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_music.png") },
    StickerDef { id: "hc_fire", label: "燃起来了", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_fire.png") },
    StickerDef { id: "hc_sleep_mask", label: "秒睡晚安", bytes: include_bytes!("../../assets/hub-stickers-hc/hc_sleep_mask.png") },
];

fn sticker_handles() -> &'static [image::Handle] {
    static HANDLES: OnceLock<Vec<image::Handle>> = OnceLock::new();
    HANDLES.get_or_init(|| {
        SPROUTY_STICKERS
            .iter()
            .map(|s| image::Handle::from_bytes(s.bytes.to_vec()))
            .collect()
    })
}

fn hermitcrab_handles() -> &'static [image::Handle] {
    static HANDLES: OnceLock<Vec<image::Handle>> = OnceLock::new();
    HANDLES.get_or_init(|| {
        HERMITCRAB_STICKERS
            .iter()
            .map(|s| image::Handle::from_bytes(s.bytes.to_vec()))
            .collect()
    })
}

pub fn sticker_raw_bytes(id: &str) -> Option<&'static [u8]> {
    SPROUTY_STICKERS
        .iter()
        .chain(HERMITCRAB_STICKERS.iter())
        .find(|s| s.id == id)
        .map(|s| s.bytes)
}

pub fn sticker_handle(id: &str) -> Option<(image::Handle, &'static str)> {
    if let Some(idx) = SPROUTY_STICKERS.iter().position(|s| s.id == id) {
        return Some((
            sticker_handles()[idx].clone(),
            SPROUTY_STICKERS[idx].label,
        ));
    }
    let idx = HERMITCRAB_STICKERS.iter().position(|s| s.id == id)?;
    Some((
        hermitcrab_handles()[idx].clone(),
        HERMITCRAB_STICKERS[idx].label,
    ))
}

pub fn parse_attachment_meta(mail: &HubMail) -> Option<HubAttachmentMeta> {
    if !matches!(mail.kind.as_str(), "image" | "file") {
        return None;
    }
    serde_json::from_str::<HubAttachmentMeta>(&mail.text).ok()
}

pub fn parse_sticker_payload(mail: &HubMail) -> Option<(String, String)> {
    if mail.kind != "sticker" {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(&mail.text).ok()?;
    let id = val["id"].as_str()?.to_owned();
    let label = val["label"].as_str().unwrap_or("表情").to_owned();
    Some((id, label))
}

pub fn parse_live_file_meta(mail: &HubMail) -> Option<HubLiveFileMeta> {
    if mail.kind != "file_live" {
        return None;
    }
    serde_json::from_str::<HubLiveFileMeta>(&mail.text).ok()
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Renders a media message (`sticker` | `image` | `file`).
/// Returns `Some(element)` if handled as rich media; `None` falls back to normal text bubble.
pub fn view_media_message<'a>(
    h: &'a Hub,
    mail: &'a HubMail,
    own: bool,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let dark = p.bg_paper.r < 0.25;

    // 1. Floating transparent Sprouty sticker (ZERO bubble box, WeChat/TIM native feel)
    if let Some((sid, fallback_label)) = parse_sticker_payload(mail) {
        let body: Element<'a, Message> = if let Some((handle, label)) = sticker_handle(&sid) {
            column![
                image(handle)
                    .width(Length::Fixed(108.0))
                    .height(Length::Fixed(108.0))
                    .content_fit(ContentFit::Contain),
                text(label)
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_4)),
            ]
            .spacing(2)
            .align_x(if own { Alignment::End } else { Alignment::Start })
            .into()
        } else {
            container(
                text(format!("[表情：{fallback_label}]"))
                    .size(13.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([8, 12])
            .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
            .into()
        };
        return Some(
            mouse_area(body)
                .on_right_press(Message::Hub(A::OpenMsgMenu(mail.seq)))
                .into(),
        );
    }

    // 2. Inline image thumbnail (auto-cached locally, click opens full-screen Lightbox)
    if mail.kind == "image"
        && let Some(meta) = parse_attachment_meta(mail)
    {
        let cached = h.media_cache.get(&meta.id).cloned();
        let fetching = h.media_fetching.contains(&meta.id);
        let img_el: Element<'a, Message> = if let Some(path) = cached {
            let handle = image::Handle::from_path(&path);
            let title = meta.name.clone();
            let path_for_preview = path.clone();
            let card = container(
                column![
                    button(
                        image(handle)
                            .width(Length::Fixed(240.0))
                            .height(Length::Fixed(180.0))
                            .content_fit(ContentFit::Contain),
                    )
                    .padding(0)
                    .style(flat_button(
                        Color::TRANSPARENT,
                        Color::TRANSPARENT,
                        ink1,
                        10.0.into(),
                    ))
                    .on_press(Message::Hub(A::PreviewImage {
                        title,
                        path: path_for_preview,
                    })),
                    row![
                        text(meta.name.clone())
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        space::horizontal(),
                        text(format_bytes(meta.size))
                            .size(10.5)
                            .color(rgba(p.ink_4)),
                    ]
                    .spacing(8)
                    .width(Length::Fixed(240.0))
                    .align_y(Alignment::Center),
                ]
                .spacing(6),
            )
            .padding(8)
            .style(move |_| paper_shadow_style(p, 12.0, 2.0, 10.0));
            card.into()
        } else {
            let label = if fetching {
                format!("正在加载图片 {}…", meta.name)
            } else {
                format!("点击加载图片 · {} ({})", meta.name, format_bytes(meta.size))
            };
            button(
                row![
                    ui_icon(UiIcon::Download, 16.0, brand),
                    text(label)
                        .size(12.2)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([12, 16])
            .style(flat_button(
                if dark { p.bg_tint_solid } else { p.bg_paper },
                p.bg_tint_solid,
                ink1,
                12.0.into(),
            ))
            .on_press(Message::Hub(A::FetchAttachment {
                id: meta.id.clone(),
                name: meta.name.clone(),
                open_after: false,
            }))
            .into()
        };
        return Some(
            mouse_area(img_el)
                .on_right_press(Message::Hub(A::OpenMsgMenu(mail.seq)))
                .into(),
        );
    }

    // 3. TIM Pure-Paper file card (borderless soft shadow + progress bar + pause/resume + in-app open)
    if mail.kind == "file"
        && let Some(meta) = parse_attachment_meta(mail)
    {
        let downloaded = h.media_cache.contains_key(&meta.id);
        let fetching = h.media_fetching.contains(&meta.id);
        let dl = (!downloaded).then(|| h.downloads.get(&meta.id)).flatten();
        let coral = rgba(p.coral);
        let badge = crate::views::hub_msg_menu::hub_file_type_icon(&meta.name, 34.0);

        let action_btn: Element<'a, Message> = if fetching {
            let pausing = dl.is_some_and(|d| matches!(d.phase, HubDownloadPhase::Paused));
            if pausing {
                button(
                    text("暂停中…")
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .padding([6, 11])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_solid, ink3, 8.0.into()))
                .into()
            } else {
                button(
                    text("暂停")
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                )
                .padding([6, 11])
                .style(flat_button(p.coral_soft, p.coral_soft, coral, 8.0.into()))
                .on_press(Message::Hub(A::PauseAttachmentDownload(meta.id.clone())))
                .into()
            }
        } else if downloaded {
            button(
                text("打开文件")
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([6, 11])
            .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 8.0.into()))
            .on_press(Message::Hub(A::FetchAttachment {
                id: meta.id.clone(),
                name: meta.name.clone(),
                open_after: true,
            }))
            .into()
        } else if let Some(d) = dl {
            let (lbl, primary) = match &d.phase {
                HubDownloadPhase::Paused => ("继续下载", true),
                HubDownloadPhase::Failed(_) if d.downloaded > 0 => ("继续下载", true),
                HubDownloadPhase::Failed(_) => ("重试下载", false),
                HubDownloadPhase::Downloading => ("暂停", false),
            };
            button(
                text(lbl)
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if primary { p.brand_ink } else { brand_deep }),
            )
            .padding([6, 11])
            .style(if primary {
                flat_button(brand, brand_deep, p.brand_ink, 8.0.into())
            } else {
                flat_button(p.brand_mist, p.brand_soft, brand_deep, 8.0.into())
            })
            .on_press(Message::Hub(A::FetchAttachment {
                id: meta.id.clone(),
                name: meta.name.clone(),
                open_after: true,
            }))
            .into()
        } else {
            button(
                text("下载并打开")
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([6, 11])
            .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 8.0.into()))
            .on_press(Message::Hub(A::FetchAttachment {
                id: meta.id.clone(),
                name: meta.name.clone(),
                open_after: true,
            }))
            .into()
        };

        let subtitle = if downloaded {
            format!("{} · 已下载", format_bytes(meta.size))
        } else {
            format_bytes(meta.size)
        };

        let top_row = row![
            badge,
            column![
                text(meta.name.clone())
                    .size(13.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(subtitle)
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(2)
            .width(Length::Fill),
            action_btn,
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let mut card_col = column![top_row].spacing(8);

        if let Some(d) = dl {
            let total = if d.total_size > 0 {
                d.total_size
            } else {
                meta.size
            };
            let pct = if total > 0 {
                (d.downloaded as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pct_int = (pct * 100.0).round() as u32;
            let bar_w = 334.0;
            let show_bar = matches!(d.phase, HubDownloadPhase::Downloading | HubDownloadPhase::Paused)
                || d.downloaded > 0;
            if show_bar {
                let min_fill = if matches!(d.phase, HubDownloadPhase::Downloading) || d.downloaded > 0 {
                    6.0
                } else {
                    0.0
                };
                let filled_w = (bar_w * pct).max(min_fill);
                let fill_color = match &d.phase {
                    HubDownloadPhase::Downloading => brand,
                    HubDownloadPhase::Paused => rgba(p.brand_deep),
                    HubDownloadPhase::Failed(_) => coral,
                };
                let track_color = if own && !dark {
                    p.bg_paper
                } else {
                    p.bg_tint_solid
                };
                card_col = card_col.push(
                    container(
                        container(space())
                            .width(Length::Fixed(filled_w))
                            .height(Length::Fixed(5.5))
                            .style(move |_| flat_surface(fill_color, 999.0.into())),
                    )
                    .width(Length::Fixed(bar_w))
                    .height(Length::Fixed(5.5))
                    .style(move |_| flat_surface(track_color, 999.0.into())),
                );
            }

            let (status_txt, status_color) = match &d.phase {
                HubDownloadPhase::Downloading => {
                    let prefix = if d.resumed { "断点续传" } else { "下载中" };
                    let txt = if total > 0 && d.bytes_per_sec > 0 {
                        format!(
                            "{prefix} · {pct_int}% · {} / {} · {}/s",
                            format_bytes(d.downloaded),
                            format_bytes(total),
                            format_bytes(d.bytes_per_sec),
                        )
                    } else if total > 0 && d.downloaded > 0 {
                        format!(
                            "{prefix} · {pct_int}% · {} / {}",
                            format_bytes(d.downloaded),
                            format_bytes(total),
                        )
                    } else if d.downloaded > 0 {
                        format!("{prefix} · 已下载 {}", format_bytes(d.downloaded))
                    } else {
                        "正在连接服务器…".to_owned()
                    };
                    (txt, brand_deep)
                }
                HubDownloadPhase::Paused => {
                    let txt = if total > 0 {
                        format!(
                            "已暂停 · {pct_int}%（{} / {}）· 支持断点续传",
                            format_bytes(d.downloaded),
                            format_bytes(total),
                        )
                    } else {
                        format!("已暂停 · 已下载 {} · 支持断点续传", format_bytes(d.downloaded))
                    };
                    (txt, ink2)
                }
                HubDownloadPhase::Failed(err) => (err.clone(), coral),
            };

            card_col = card_col.push(
                text(status_txt)
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(status_color),
            );
        }

        let card = container(card_col)
            .padding([11, 14])
            .width(Length::Fixed(362.0))
            .style(move |_| container::Style {
                background: Some((if own { p.bg_user } else if dark { p.bg_tint_solid } else { p.bg_paper }).into()),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 12.0.into(),
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.05, 0.09, 0.14, if dark { 0.30 } else { 0.075 }),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 10.0,
                },
                ..Default::default()
            });

        return Some(
            mouse_area(card)
                .on_right_press(Message::Hub(A::OpenMsgMenu(mail.seq)))
                .into(),
        );
    }

    // 4. Zero-disk live large-file streaming relay card (`file_live`, up to 10 GiB)
    if mail.kind == "file_live"
        && let Some(meta) = parse_live_file_meta(mail)
    {
        let transfer = h.live_transfers.get(&meta.offer_id);
        let pct = transfer
            .map(|t| {
                if t.size == 0 {
                    0.0
                } else {
                    (t.transferred as f32 / t.size as f32).clamp(0.0, 1.0)
                }
            })
            .unwrap_or(0.0);

        let header_row = row![
            leaf_dot(
                6.5,
                match transfer.map(|t| &t.status) {
                    Some(HubLiveTransferStatus::Done) => brand,
                    Some(HubLiveTransferStatus::Failed(_)) => rgba(p.coral),
                    Some(HubLiveTransferStatus::Cancelled) => rgba(p.ink_4),
                    _ => brand,
                }
            ),
            text("在线闪传 · 不占服务器空间")
                .size(10.8)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
            space::horizontal(),
            text(format_bytes(meta.size))
                .size(11.0)
                .color(ink3),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let mut body_col = column![
            header_row,
            text(meta.name.clone())
                .size(13.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(8);

        match transfer {
            Some(t) => match &t.status {
                HubLiveTransferStatus::Waiting => {
                    body_col = body_col.push(
                        row![
                            text("等待对方点击接收…（保持双方在线）")
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                            space::horizontal(),
                            button(
                                text("取消")
                                    .size(11.2)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(rgba(p.coral)),
                            )
                            .padding([4, 10])
                            .style(flat_button(p.coral_soft, p.coral_soft, rgba(p.coral), 8.0.into()))
                            .on_press(Message::Hub(A::LiveFileCancel(meta.offer_id.clone()))),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                HubLiveTransferStatus::Transferring | HubLiveTransferStatus::Verifying => {
                    let filled_w = (330.0 * pct).max(6.0);
                    let bar = container(
                        container(space())
                            .width(Length::Fixed(filled_w))
                            .height(Length::Fixed(5.0))
                            .style(move |_| flat_surface(brand, 999.0.into())),
                    )
                    .width(Length::Fixed(330.0))
                    .height(Length::Fixed(5.0))
                    .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into()));
                    let speed = if matches!(t.status, HubLiveTransferStatus::Verifying) {
                        "正在校验 SHA-256…".to_owned()
                    } else if t.bytes_per_sec > 0 {
                        format!(
                            "{} / {} · {}/s",
                            format_bytes(t.transferred),
                            format_bytes(t.size),
                            format_bytes(t.bytes_per_sec)
                        )
                    } else {
                        format!("{} / {}", format_bytes(t.transferred), format_bytes(t.size))
                    };
                    body_col = body_col.push(bar).push(
                        row![
                            text(speed)
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                            space::horizontal(),
                            button(
                                text("取消")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(rgba(p.coral)),
                            )
                            .padding([4, 9])
                            .style(flat_button(p.coral_soft, p.coral_soft, rgba(p.coral), 8.0.into()))
                            .on_press(Message::Hub(A::LiveFileCancel(meta.offer_id.clone()))),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                HubLiveTransferStatus::Done => {
                    let mut done_row = row![
                        text(if t.is_sender {
                            "✓ 对方已完整接收并校验通过"
                        } else {
                            "✓ 接收完成 · SHA-256 校验通过"
                        })
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                        space::horizontal(),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center);
                    if !t.is_sender
                        && let Some(saved) = t.saved_path.clone()
                    {
                        done_row = done_row.push(
                            button(
                                text("打开目录")
                                    .size(11.2)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([5, 10])
                            .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 8.0.into()))
                            .on_press(Message::Hub(A::LiveFileOpenDir(saved))),
                        );
                    }
                    body_col = body_col.push(done_row);
                }
                HubLiveTransferStatus::Cancelled => {
                    body_col = body_col.push(
                        text("已取消在线闪传")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                }
                HubLiveTransferStatus::Failed(err) => {
                    body_col = body_col.push(
                        text(format!("传输失败：{err}"))
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.coral)),
                    );
                }
            },
            None => {
                if own {
                    body_col = body_col.push(
                        text("离线记录（在线闪传需发送方保持在线）")
                            .size(11.2)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                } else {
                    body_col = body_col.push(
                        row![
                            text("发送方在线时可实时流式接收")
                                .size(11.2)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                            space::horizontal(),
                            button(
                                text("另存为并接收")
                                    .size(11.5)
                                    .font(semibold_font())
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(p.brand_ink),
                            )
                            .padding([6, 12])
                            .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
                            .on_press(Message::Hub(A::LiveFileAccept {
                                offer_id: meta.offer_id.clone(),
                                name: meta.name.clone(),
                                size: meta.size,
                            })),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
            }
        }

        let card = container(body_col)
            .padding([12, 15])
            .width(Length::Fixed(362.0))
            .style(move |_| container::Style {
                background: Some((if own { p.bg_user } else if dark { p.bg_tint_solid } else { p.bg_paper }).into()),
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

        return Some(
            mouse_area(card)
                .on_right_press(Message::Hub(A::OpenMsgMenu(mail.seq)))
                .into(),
        );
    }

    None
}

/// Floating Pure-Paper Emoji + Cute "小绿团" Sticker Picker shown above the Hub composer.
pub fn view_picker_popover<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let tab_btn = |label: &'static str, tab: HubPickerTab| -> Element<'a, Message> {
        let on = h.picker_tab == tab;
        button(
            column![
                text(label)
                    .size(12.2)
                    .font(if on { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if on { ink1 } else { ink3 }),
                container(space())
                    .width(Length::Fixed(24.0))
                    .height(Length::Fixed(2.0))
                    .style(move |_| flat_surface(
                        if on { brand } else { Color::TRANSPARENT },
                        999.0.into(),
                    )),
            ]
            .spacing(4)
            .align_x(Alignment::Center),
        )
        .padding([6, 12])
        .style(flat_button(
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            ink1,
            0.0.into(),
        ))
        .on_press(Message::Hub(A::SetPickerTab(tab)))
        .into()
    };

    let header = row![
        tab_btn("小绿团 (40)", HubPickerTab::Stickers),
        tab_btn("寄居蟹 (40)", HubPickerTab::HermitCrab),
        tab_btn("全部 Emoji", HubPickerTab::Emoji),
        space::horizontal(),
        button(
            container(ui_icon(UiIcon::Close, 13.0, ink3))
                .width(Length::Fixed(24.0))
                .height(Length::Fixed(24.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .padding(0)
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 6.0.into()))
        .on_press(Message::Hub(A::ClosePicker)),
    ]
    .spacing(4)
    .padding(Padding::from([4, 10]))
    .align_y(Alignment::Center);

    let render_sticker_grid = |defs: &'static [StickerDef], handles: &'static [image::Handle]| -> Element<'a, Message> {
        let mut rows_col = column![].spacing(8);
        for (row_idx, items) in defs.chunks(4).enumerate() {
            let mut r = row![].spacing(8);
            for (col_idx, def) in items.iter().enumerate() {
                let handle = handles[row_idx * 4 + col_idx].clone();
                let cell = button(
                    column![
                        image(handle)
                            .width(Length::Fixed(62.0))
                            .height(Length::Fixed(62.0))
                            .content_fit(ContentFit::Contain),
                        text(def.label)
                            .size(10.6)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(3)
                    .align_x(Alignment::Center),
                )
                .padding([6, 6])
                .width(Length::Fixed(86.0))
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.bg_tint_solid,
                    ink1,
                    10.0.into(),
                ))
                .on_press(Message::Hub(A::SendSticker {
                    id: def.id.to_owned(),
                    label: def.label.to_owned(),
                }));
                r = r.push(cell);
            }
            rows_col = rows_col.push(r);
        }
        scrollable(container(rows_col).padding([8, 12]))
            .height(Length::Fixed(276.0))
            .into()
    };

    let body: Element<'a, Message> = match h.picker_tab {
        HubPickerTab::Stickers => render_sticker_grid(SPROUTY_STICKERS, sticker_handles()),
        HubPickerTab::HermitCrab => render_sticker_grid(HERMITCRAB_STICKERS, hermitcrab_handles()),
        HubPickerTab::Emoji => {
            let cats = crate::views::hub_emoji::EMOJI_CATEGORIES;
            let active_idx = h.emoji_cat.min(cats.len().saturating_sub(1));
            let active_cat = &cats[active_idx];

            let mut cat_bar = row![].spacing(4).padding(Padding::from([6, 10]));
            for (idx, cat) in cats.iter().enumerate() {
                let on = idx == active_idx;
                let pill = button(
                    row![
                        text(cat.icon)
                            .size(13.0)
                            .font(crate::views::emoji_font())
                            .shaping(text::Shaping::Advanced),
                        text(cat.label)
                            .size(11.0)
                            .font(if on { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if on { rgba(p.brand_deep) } else { ink3 }),
                    ]
                    .spacing(3)
                    .align_y(Alignment::Center),
                )
                .padding([4, 7])
                .style(flat_button(
                    if on { p.brand_mist } else { Color::TRANSPARENT },
                    p.brand_mist,
                    ink1,
                    7.0.into(),
                ))
                .on_press(Message::Hub(A::SetEmojiCategory(idx)));
                cat_bar = cat_bar.push(pill);
            }

            let mut rows_col = column![].spacing(4);
            for chunk in active_cat.emojis.chunks(9) {
                let mut r = row![].spacing(4);
                for &emo in chunk {
                    let cell = button(
                        container(
                            text(emo)
                                .size(20.0)
                                .font(crate::views::emoji_font())
                                .shaping(text::Shaping::Advanced),
                        )
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fixed(36.0))
                    .height(Length::Fixed(36.0))
                    .padding(0)
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_solid,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::Hub(A::InsertEmoji(emo.to_owned())));
                    r = r.push(cell);
                }
                rows_col = rows_col.push(r);
            }
            column![
                cat_bar,
                hairline_h(p),
                scrollable(container(rows_col).padding([8, 12])).height(Length::Fixed(242.0)),
            ]
            .spacing(0)
            .into()
        }
    };

    container(
        container(column![header, hairline_h(p), body].spacing(0))
            .width(Length::Fixed(404.0))
            .style(move |_| paper_shadow_style(p, 14.0, 4.0, 20.0)),
    )
    .padding(Padding {
        top: 0.0,
        right: 18.0,
        bottom: 6.0,
        left: 16.0,
    })
    .width(Length::Fill)
    .into()
}
