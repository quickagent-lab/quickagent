//! Phase 4 Hub Audio / Video & Voice Message Views:
//! - Video cover card (`kind: "video"`) with thumbnail, play badge, duration & size
//! - Audio file card (`kind: "audio"`) with play/pause, 24-bar waveform & expand-to-player button
//! - Voice message bubble (`kind: "voice"`) with adaptive width, waveform, duration & unplayed dot
//! - Live voice recording bar replacing the composer while speaking
//! - Embedded `qa-media-player` modal overlay (video frame / audio waveform, scrubber, speed, mute, loop)

use crate::{
    app::{ActiveMediaPlayer, ActiveVoiceRecorder, Hub},
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, HubAudioMeta, HubMail, HubVideoMeta, HubVoiceMeta, Message},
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
    Alignment, Border, Color, ContentFit, Element, Length, Padding, Shadow, Vector,
    widget::{button, column, container, image, mouse_area, opaque, row, space, stack, text},
};
use qa_media_player::{PlayerState, format_duration_mmss};

pub fn parse_video_meta(mail: &HubMail) -> Option<HubVideoMeta> {
    if mail.kind != "video" {
        return None;
    }
    serde_json::from_str::<HubVideoMeta>(&mail.text).ok()
}

pub fn parse_audio_meta(mail: &HubMail) -> Option<HubAudioMeta> {
    if mail.kind != "audio" {
        return None;
    }
    serde_json::from_str::<HubAudioMeta>(&mail.text).ok()
}

pub fn parse_voice_meta(mail: &HubMail) -> Option<HubVoiceMeta> {
    if mail.kind != "voice" {
        return None;
    }
    serde_json::from_str::<HubVoiceMeta>(&mail.text).ok()
}

fn render_waveform_bars<'a>(
    peaks: &[u8],
    progress: f32,
    active_col: Color,
    idle_col: Color,
    max_h: f32,
) -> Element<'a, Message> {
    let bars = if peaks.is_empty() {
        &[24u8, 48, 72, 40, 66, 84, 52, 36, 74, 90, 58, 32, 62, 78, 44, 68][..]
    } else {
        peaks
    };
    let n = bars.len().max(1);
    let mut r = row![].spacing(2.5).align_y(Alignment::Center);
    for (i, &v) in bars.iter().take(24).enumerate() {
        let ratio = (i as f32 + 0.5) / n as f32;
        let col = if progress > 0.0 && ratio <= progress {
            active_col
        } else {
            idle_col
        };
        let h = ((v as f32 / 100.0) * max_h).clamp(4.0, max_h);
        r = r.push(
            container(space())
                .width(Length::Fixed(3.0))
                .height(Length::Fixed(h))
                .style(move |_| flat_surface(col, 999.0.into())),
        );
    }
    r.into()
}

/// Render `video`, `audio`, or `voice` message bubbles cleanly.
pub(crate) fn view_av_message<'a>(
    h: &'a Hub,
    mail: &'a HubMail,
    own: bool,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    // 1. Video message card (`kind: "video"`)
    if let Some(meta) = parse_video_meta(mail) {
        let card_w = 272.0_f32;
        let card_h = if meta.width > 0 && meta.height > 0 {
            ((meta.height as f32 / meta.width as f32) * card_w).clamp(136.0, 210.0)
        } else {
            162.0
        };
        let thumb_path = (!meta.thumb_id.is_empty())
            .then(|| h.media_cache.get(&meta.thumb_id).cloned())
            .flatten();
        let backdrop: Element<'a, Message> = if let Some(tp) = thumb_path {
            image(image::Handle::from_path(&tp))
                .width(Length::Fixed(card_w))
                .height(Length::Fixed(card_h))
                .content_fit(ContentFit::Cover)
                .into()
        } else {
            container(
                column![
                    container(
                        text("VIDEO")
                            .size(9.8)
                            .font(bold_font())
                            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
                    )
                    .padding([2, 8])
                    .style(move |_| {
                        flat_surface(Color::from_rgba(1.0, 1.0, 1.0, 0.12), 999.0.into())
                    }),
                    text(meta.name.clone())
                        .size(11.4)
                        .shaping(text::Shaping::Advanced)
                        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85)),
                ]
                .spacing(6)
                .align_x(Alignment::Center),
            )
            .width(Length::Fixed(card_w))
            .height(Length::Fixed(card_h))
            .align_x(Alignment::Center)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 14.0,
                right: 12.0,
                bottom: 12.0,
                left: 12.0,
            })
            .style(move |_| flat_surface(Color::from_rgb8(0x18, 0x23, 0x20), 12.0.into()))
            .into()
        };

        let play_circle = container(
            text("▶")
                .size(16.0)
                .font(bold_font())
                .color(Color::WHITE),
        )
        .width(Length::Fixed(46.0))
        .height(Length::Fixed(46.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| {
            flat_surface(Color::from_rgba(0.05, 0.09, 0.08, 0.62), 999.0.into())
        });

        let dur_txt = if meta.duration_ms > 0 {
            format_duration_mmss(meta.duration_ms)
        } else {
            "视频".into()
        };
        let badge_txt = format!("{dur_txt} · {}", format_bytes(meta.size));
        let bottom_badge = container(
            text(badge_txt)
                .size(10.2)
                .font(semibold_font())
                .color(Color::WHITE),
        )
        .padding([2, 7])
        .style(move |_| flat_surface(Color::from_rgba(0.0, 0.0, 0.0, 0.55), 6.0.into()));

        let overlay_ui = stack![
            backdrop,
            container(play_circle)
                .width(Length::Fixed(card_w))
                .height(Length::Fixed(card_h))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            container(bottom_badge)
                .width(Length::Fixed(card_w))
                .height(Length::Fixed(card_h))
                .align_x(Alignment::End)
                .align_y(Alignment::End)
                .padding(8),
        ]
        .width(Length::Fixed(card_w))
        .height(Length::Fixed(card_h));

        let title = meta.name.clone();
        let seq = mail.seq;
        let card = button(overlay_ui)
            .padding(0)
            .style(flat_button(Color::TRANSPARENT, Color::TRANSPARENT, Color::WHITE, 12.0.into()))
            .on_press(Message::Hub(A::OpenMediaPlayer {
                seq,
                title,
                is_video: true,
            }));

        return Some(
            mouse_area(
                container(card)
                    .clip(true)
                    .style(move |_| paper_shadow_style(p, 12.0, 3.0, 12.0)),
            )
            .on_right_press(Message::Hub(A::OpenMsgMenu(seq)))
            .into(),
        );
    }

    // 2. Audio file card (`kind: "audio"`)
    if let Some(meta) = parse_audio_meta(mail) {
        let playing_here = h
            .voice_player
            .as_ref()
            .is_some_and(|vp| vp.seq == mail.seq && vp.snap.state == PlayerState::Playing);
        let progress = h
            .voice_player
            .as_ref()
            .filter(|vp| vp.seq == mail.seq && vp.snap.duration_ms > 0)
            .map(|vp| vp.snap.position_ms as f32 / vp.snap.duration_ms as f32)
            .unwrap_or(0.0);
        let dur = if meta.duration_ms > 0 {
            format_duration_mmss(meta.duration_ms)
        } else {
            format_bytes(meta.size)
        };
        let seq = mail.seq;
        let title = meta.name.clone();

        let play_btn = button(
            container(
                text(if playing_here { "❚❚" } else { "▶" })
                    .size(11.5)
                    .font(bold_font())
                    .color(p.brand_ink),
            )
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(32.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .padding(0)
        .style(flat_button(brand, brand_deep, p.brand_ink, 999.0.into()))
        .on_press(Message::Hub(A::ToggleVoicePlay(seq)));

        let card = container(
            row![
                play_btn,
                column![
                    row![
                        container(
                            text(meta.name.clone())
                                .size(12.2)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        )
                        .width(Length::Fill)
                        .clip(true),
                        text(dur).size(10.8).color(ink3),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    render_waveform_bars(&meta.peaks, progress, brand, rgba(p.ink_4), 18.0),
                ]
                .spacing(5)
                .width(Length::Fill),
                button(
                    text("展开")
                        .size(10.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([4, 8])
                .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 6.0.into()))
                .on_press(Message::Hub(A::OpenMediaPlayer {
                    seq,
                    title,
                    is_video: false,
                })),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([9, 12])
        .width(Length::Fixed(316.0))
        .style(move |_| paper_shadow_style(p, 12.0, 2.0, 10.0));

        return Some(
            mouse_area(card)
                .on_right_press(Message::Hub(A::OpenMsgMenu(seq)))
                .into(),
        );
    }

    // 3. Voice bubble (`kind: "voice"`)
    if let Some(meta) = parse_voice_meta(mail) {
        let secs = ((meta.duration_ms + 500) / 1000).clamp(1, 60);
        let bubble_w = (138.0 + (secs as f32 / 60.0) * 142.0).clamp(138.0, 280.0);
        let playing_here = h
            .voice_player
            .as_ref()
            .is_some_and(|vp| vp.seq == mail.seq && vp.snap.state == PlayerState::Playing);
        let progress = h
            .voice_player
            .as_ref()
            .filter(|vp| vp.seq == mail.seq && vp.snap.duration_ms > 0)
            .map(|vp| vp.snap.position_ms as f32 / vp.snap.duration_ms as f32)
            .unwrap_or(0.0);
        let unplayed = !own && !h.voice_played.contains(&mail.seq);
        let seq = mail.seq;

        let bg = if own {
            p.bg_user
        } else if dark {
            p.bg_tint_solid
        } else {
            p.bg_paper
        };
        let idle_wave = if own {
            rgba(p.ink_3)
        } else {
            rgba(p.ink_4)
        };

        let inner = row![
            text(if playing_here { "❚❚" } else { "▶" })
                .size(11.5)
                .font(bold_font())
                .color(brand_deep),
            render_waveform_bars(&meta.peaks, progress, brand, idle_wave, 16.0),
            space::horizontal(),
            text(format!("{secs}\""))
                .size(12.2)
                .font(semibold_font())
                .color(ink2),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        let bubble_btn = button(inner)
            .padding([9, 13])
            .width(Length::Fixed(bubble_w))
            .style(move |_, _| button::Style {
                background: Some(bg.into()),
                border: Border {
                    color: if playing_here { brand } else { Color::TRANSPARENT },
                    width: if playing_here { 1.2 } else { 0.0 },
                    radius: 12.0.into(),
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.05, 0.09, 0.14, if dark { 0.25 } else { 0.06 }),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 9.0,
                },
                text_color: ink1,
                ..Default::default()
            })
            .on_press(Message::Hub(A::ToggleVoicePlay(seq)));

        let mut row_el = row![].spacing(6).align_y(Alignment::Center);
        if own {
            row_el = row_el.push(bubble_btn);
        } else {
            row_el = row_el.push(bubble_btn);
            if unplayed {
                row_el = row_el.push(leaf_dot(7.0, rgba(p.coral)));
            }
        }

        return Some(
            mouse_area(row_el)
                .on_right_press(Message::Hub(A::OpenMsgMenu(seq)))
                .into(),
        );
    }

    None
}

/// Live voice recording bar rendered in place of the Hub composer while speaking.
pub(crate) fn view_voice_recorder_bar<'a>(
    rec: &'a ActiveVoiceRecorder,
    p: Palette,
) -> Element<'a, Message> {
    let elapsed_ms = rec.recorder.elapsed_ms();
    let timer = format!("{} / 01:00", format_duration_mmss(elapsed_ms));
    let coral = rgba(p.coral);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let ink3 = rgba(p.ink_3);

    let wave = render_waveform_bars(&rec.history, 1.0, coral, rgba(p.ink_4), 24.0);

    container(
        row![
            leaf_dot(9.0, coral),
            text("正在录音")
                .size(12.6)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(coral),
            text(timer).size(12.2).font(semibold_font()).color(rgba(p.ink_1)),
            container(wave).padding([0, 8]),
            space::horizontal(),
            button(
                text("取消")
                    .size(12.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([7, 14])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 8.0.into()))
            .on_press(Message::Hub(A::CancelVoiceRecord)),
            button(
                text("发送语音")
                    .size(12.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([7, 16])
            .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
            .on_press(Message::Hub(A::FinishVoiceRecord)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([16, 20])
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
    .into()
}

/// Embedded `qa-media-player` Pure-Paper modal overlay for video & audio playback.
pub(crate) fn view_media_player_overlay(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if !h.open {
        return None;
    }
    let mp: &ActiveMediaPlayer = h.media_player.as_ref()?;
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let scrim = Color::from_rgba(0.03, 0.06, 0.09, if dark { 0.72 } else { 0.36 });

    let snap = &mp.snap;
    let playing = snap.state == PlayerState::Playing;
    let pos_str = format_duration_mmss(snap.position_ms);
    let dur_str = format_duration_mmss(snap.duration_ms);
    let ratio = if snap.duration_ms > 0 {
        (snap.position_ms as f32 / snap.duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let meta_badge = if mp.is_video && snap.width > 0 && snap.height > 0 {
        if snap.fps >= 1.0 {
            format!("{}×{} · {:.0}fps", snap.width, snap.height, snap.fps)
        } else {
            format!("{}×{}", snap.width, snap.height)
        }
    } else {
        String::new()
    };

    let mut header = row![
        text(&mp.title)
            .size(14.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if !meta_badge.is_empty() {
        header = header.push(
            container(
                text(meta_badge)
                    .size(10.6)
                    .font(semibold_font())
                    .color(brand_deep),
            )
            .padding([2, 7])
            .style(move |_| flat_surface(p.brand_mist, 999.0.into())),
        );
    }

    header = header
        .push(space::horizontal())
        .push(
            button(
                text("系统打开")
                    .size(11.4)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 9])
            .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 6.0.into()))
            .on_press(Message::Hub(A::MediaPlayerOpenExternal)),
        )
        .push(
            button(
                text("另存为")
                    .size(11.4)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([4, 9])
            .style(flat_button(p.bg_tint_solid, p.brand_mist, ink3, 6.0.into()))
            .on_press(Message::Hub(A::MediaPlayerSaveAs)),
        )
        .push(
            button(ui_icon(UiIcon::Close, 14.0, ink3))
                .padding([4, 7])
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
                .on_press(Message::Hub(A::CloseMediaPlayer)),
        );

    let stage: Element<'_, Message> = if let Some(handle) = &mp.frame_handle {
        container(
            image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Contain),
        )
        .width(Length::Fill)
        .height(Length::Fixed(340.0))
        .center(Length::Fill)
        .style(move |_| flat_surface(Color::from_rgb8(0x0E, 0x13, 0x11), 10.0.into()))
        .into()
    } else if let Some(err) = &snap.error {
        container(
            column![
                text(err)
                    .size(12.8)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.coral)),
                button(
                    text("使用系统默认播放器打开")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(p.brand_ink),
                )
                .padding([7, 14])
                .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
                .on_press(Message::Hub(A::MediaPlayerOpenExternal)),
            ]
            .spacing(12)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(220.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
        .into()
    } else {
        container(
            column![
                text(if mp.is_video { "正在播放视频…" } else { "QuickAgent 音频播放器" })
                    .size(13.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                render_waveform_bars(&[], ratio, brand, rgba(p.ink_4), 48.0),
            ]
            .spacing(14)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(if mp.is_video { 280.0 } else { 180.0 }))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
        .into()
    };

    // Clickable segmented scrubber bar (20 segments for clean seeking)
    let mut scrubber = row![].spacing(2).width(Length::Fill).align_y(Alignment::Center);
    for idx in 0..20u64 {
        let seg_ratio = (idx as f32 + 0.5) / 20.0;
        let filled = ratio >= seg_ratio;
        let seek_ms = snap.duration_ms.saturating_mul(idx) / 20;
        scrubber = scrubber.push(
            button(space().height(Length::Fixed(6.0)))
                .width(Length::Fill)
                .padding(0)
                .style(flat_button(
                    if filled { brand } else { p.bg_tint_solid },
                    brand_deep,
                    brand,
                    3.0.into(),
                ))
                .on_press(Message::Hub(A::MediaPlayerSeek(seek_ms))),
        );
    }

    let mut speed_row = row![].spacing(4).align_y(Alignment::Center);
    for spd in [0.5_f32, 1.0, 1.25, 1.5, 2.0] {
        let on = (snap.speed - spd).abs() < 0.05;
        speed_row = speed_row.push(
            button(
                text(format!("{spd}x"))
                    .size(10.8)
                    .font(if on { bold_font() } else { ui_font() })
                    .color(if on { p.brand_ink } else { ink3 }),
            )
            .padding([3, 7])
            .style(flat_button(
                if on { brand } else { p.bg_tint_solid },
                p.brand_mist,
                if on { p.brand_ink } else { ink3 },
                6.0.into(),
            ))
            .on_press(Message::Hub(A::MediaPlayerSpeed(spd))),
        );
    }

    let controls = row![
        button(
            text(if playing { "❚❚ 暂停" } else { "▶ 播放" })
                .size(12.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([6, 14])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press(Message::Hub(A::MediaPlayerToggle)),
        text(format!("{pos_str} / {dur_str}"))
            .size(11.6)
            .font(semibold_font())
            .color(rgba(p.ink_2)),
        space::horizontal(),
        speed_row,
        button(
            text(if snap.muted { "已静音" } else { "声音" })
                .size(11.2)
                .shaping(text::Shaping::Advanced)
                .color(if snap.muted { rgba(p.coral) } else { ink3 }),
        )
        .padding([4, 9])
        .style(flat_button(p.bg_tint_solid, p.brand_mist, ink3, 6.0.into()))
        .on_press(Message::Hub(A::MediaPlayerToggleMute)),
        button(
            text(if snap.looping { "循环开" } else { "循环" })
                .size(11.2)
                .shaping(text::Shaping::Advanced)
                .color(if snap.looping { brand_deep } else { ink3 }),
        )
        .padding([4, 9])
        .style(flat_button(
            if snap.looping { p.brand_mist } else { p.bg_tint_solid },
            p.brand_mist,
            if snap.looping { brand_deep } else { ink3 },
            6.0.into(),
        ))
        .on_press(Message::Hub(A::MediaPlayerToggleLoop)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let card = opaque(
        container(
            column![
                container(header).padding([12, 18]),
                hairline_h(p),
                container(column![stage, scrubber, controls].spacing(12)).padding([14, 18]),
            ],
        )
        .max_width(680.0)
        .width(Length::Fill)
        .style(move |_| paper_shadow_style(p, 16.0, 10.0, 32.0)),
    );

    Some(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(28)
            .center(Length::Fill)
            .style(move |_| flat_surface(scrim, 0.0.into()))
            .into(),
    )
}
