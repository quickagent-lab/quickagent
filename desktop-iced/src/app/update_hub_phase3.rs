//! Phase 3 Hub update handlers:
//! - Cross-platform screen capture & Hub image annotation (`StartScreenCapture`, `EditImageMsg`)
//! - Interactive crop / Rect / Ellipse / Arrow / Pen / Mosaic studio
//! - 2x DPI offscreen chat long-screenshot synthesis (`GenerateLongShot`, privacy mask, watermark)

use super::*;
use crate::kernel::hub_longshot::{LongShotMessage, LongShotRequest, synthesize_chat_longshot};
use crate::kernel::hub_screenshot::{
    AnnotStroke, AnnotTool, CapturedScreen, CropRect, bake_annotated_image, capture_desktop_screen,
    load_image_for_annotation,
};
use HubAction as A;
use std::path::PathBuf;

pub(crate) struct ScreenshotSession {
    pub screen: CapturedScreen,
    pub handle: iced::widget::image::Handle,
    pub tool: AnnotTool,
    pub color: [u8; 4],
    pub crop: Option<CropRect>,
    pub strokes: Vec<AnnotStroke>,
    pub active_stroke: Option<AnnotStroke>,
    pub dragging_crop: Option<(f32, f32)>,
}

pub(crate) struct LongShotPreview {
    pub seqs: Vec<i64>,
    pub privacy_mask: bool,
    pub show_watermark: bool,
    pub rendering: bool,
    pub png_path: Option<PathBuf>,
    pub handle: Option<iced::widget::image::Handle>,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn tool_from_code(code: u8) -> AnnotTool {
    match code {
        1 => AnnotTool::Rect,
        2 => AnnotTool::Ellipse,
        3 => AnnotTool::Arrow,
        4 => AnnotTool::Pen,
        5 => AnnotTool::Mosaic,
        _ => AnnotTool::Select,
    }
}

fn copy_rgba_to_clipboard(width: u32, height: u32, rgba: Vec<u8>) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("无法访问系统剪贴板：{e}"))?;
    cb.set_image(arboard::ImageData {
        width: width as usize,
        height: height as usize,
        bytes: std::borrow::Cow::Owned(rgba),
    })
    .map_err(|e| format!("写入剪贴板失败：{e}"))
}

impl QuickAgentApp {
    fn spawn_longshot_render(&mut self) -> Task<Message> {
        let Some(preview) = self.hub.longshot.as_mut() else {
            return Task::none();
        };
        let room_id = self.hub.selected.clone();
        let room_name = self
            .hub
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "QuickAgent Hub".into());
        let me_id = self.hub.device.as_ref().map(|d| d.id.as_str()).unwrap_or("");
        let selected_seqs = preview.seqs.clone();
        let privacy_mask = preview.privacy_mask;
        let show_watermark = preview.show_watermark;
        let dark = self.state.tone.is_dark();
        preview.rendering = true;

        let mut source_mails: Vec<&HubMail> = if selected_seqs.is_empty() {
            let mut room_mails: Vec<&HubMail> = self
                .hub
                .mails
                .iter()
                .filter(|m| {
                    m.room_id == room_id
                        && m.recalled_at.is_none()
                        && !self.hub.deleted_seqs.contains(&m.seq)
                })
                .collect();
            if room_mails.len() > 24 {
                let start = room_mails.len() - 24;
                room_mails = room_mails.split_off(start);
            }
            room_mails
        } else {
            self.hub
                .mails
                .iter()
                .filter(|m| {
                    m.room_id == room_id
                        && selected_seqs.contains(&m.seq)
                        && m.recalled_at.is_none()
                })
                .collect()
        };
        source_mails.sort_by_key(|m| m.seq);

        let messages: Vec<LongShotMessage> = source_mails
            .iter()
            .map(|m| {
                let reply_snippet = m.reply_to_seq.and_then(|rseq| {
                    self.hub.mails.iter().find(|x| x.seq == rseq).map(|t| {
                        let who = if privacy_mask {
                            if t.from == me_id { "我" } else { "同事" }
                        } else {
                            t.sender.as_str()
                        };
                        format!(
                            "{who}：{}",
                            crate::views::hub_msg_menu::summarize_mail_snippet(t, 30)
                        )
                    })
                });
                let image_path = if m.kind == "image" {
                    crate::views::hub_media::parse_attachment_meta(m)
                        .and_then(|meta| self.hub.media_cache.get(&meta.id).cloned())
                } else {
                    None
                };
                let sticker_bytes = if m.kind == "sticker" {
                    crate::views::hub_media::parse_sticker_payload(m)
                        .and_then(|(sid, _)| crate::views::hub_media::sticker_raw_bytes(&sid))
                } else {
                    None
                };
                let display_text = if image_path.is_some() || sticker_bytes.is_some() {
                    String::new()
                } else if matches!(m.kind.as_str(), "file" | "file_live" | "forward" | "sticker") {
                    crate::views::hub_msg_menu::summarize_mail_snippet(m, 80)
                } else {
                    m.text.clone()
                };
                LongShotMessage {
                    sender: m.sender.clone(),
                    own: m.from == me_id,
                    time_str: String::new(),
                    kind: m.kind.clone(),
                    text: display_text,
                    reply_snippet,
                    image_path,
                    sticker_bytes,
                }
            })
            .collect();

        let count = messages.len();
        let subtitle = format!("共 {count} 条消息 · 2x DPI 离屏高清合成");
        let req = LongShotRequest {
            room_name,
            subtitle,
            messages,
            dark,
            privacy_mask,
            show_watermark,
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || synthesize_chat_longshot(req))
                    .await
                    .unwrap_or_else(|e| Err(format!("长截图合成线程异常：{e}")))
                    .map(|r| (r.png_path, r.width, r.height, r.rgba))
            },
            |res| Message::Hub(A::LongShotReady(res)),
        )
    }

    pub(super) fn update_hub_phase3(&mut self, action: A) -> Task<Message> {
        match action {
            A::StartScreenCapture => {
                self.hub.msg_menu = None;
                self.hub.picker_open = false;
                Task::perform(
                    async {
                        tokio::task::spawn_blocking(capture_desktop_screen)
                            .await
                            .unwrap_or_else(|e| Err(format!("截屏线程异常：{e}")))
                            .map(|s| (s.width, s.height, s.rgba))
                    },
                    |res| Message::Hub(A::ScreenCaptured(res)),
                )
            }
            A::EditImageMsg(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let Some(meta) = crate::views::hub_media::parse_attachment_meta(&mail) else {
                    return Task::none();
                };
                let Some(path) = self.hub.media_cache.get(&meta.id).cloned() else {
                    let fetch = self.update_hub_media(A::FetchAttachment {
                        id: meta.id,
                        name: meta.name,
                        open_after: false,
                    });
                    return Task::batch([
                        fetch,
                        self.notify_toast("正在下载原图，下载完成后可再次点击编辑", false),
                    ]);
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || load_image_for_annotation(&path))
                            .await
                            .unwrap_or_else(|e| Err(format!("加载图片线程异常：{e}")))
                            .map(|s| (s.width, s.height, s.rgba))
                    },
                    |res| Message::Hub(A::ScreenCaptured(res)),
                )
            }
            A::ScreenCaptured(res) => match res {
                Ok((width, height, rgba)) => {
                    let handle = iced::widget::image::Handle::from_rgba(width, height, rgba.clone());
                    self.hub.screenshot = Some(ScreenshotSession {
                        screen: CapturedScreen {
                            width,
                            height,
                            rgba,
                        },
                        handle,
                        tool: AnnotTool::Select,
                        color: [232, 72, 60, 255],
                        crop: None,
                        strokes: Vec::new(),
                        active_stroke: None,
                        dragging_crop: None,
                    });
                    Task::none()
                }
                Err(e) => self.notify_toast(e, true),
            },
            A::ShotSetTool(code) => {
                if let Some(s) = &mut self.hub.screenshot {
                    s.tool = tool_from_code(code);
                    s.active_stroke = None;
                    s.dragging_crop = None;
                }
                Task::none()
            }
            A::ShotSetColor(color) => {
                if let Some(s) = &mut self.hub.screenshot {
                    s.color = color;
                }
                Task::none()
            }
            A::ShotPointerDown(nx, ny) => {
                if let Some(s) = &mut self.hub.screenshot {
                    let nx = nx.clamp(0.0, 1.0);
                    let ny = ny.clamp(0.0, 1.0);
                    if s.tool == AnnotTool::Select {
                        s.dragging_crop = Some((nx, ny));
                        s.crop = Some(CropRect {
                            x0: nx,
                            y0: ny,
                            x1: nx,
                            y1: ny,
                        });
                    } else {
                        let width_px = if s.tool == AnnotTool::Mosaic { 20.0 } else { 4.0 };
                        s.active_stroke = Some(AnnotStroke {
                            tool: s.tool,
                            color: s.color,
                            width_px,
                            points: vec![(nx, ny)],
                        });
                    }
                }
                Task::none()
            }
            A::ShotPointerMove(nx, ny) => {
                if let Some(s) = &mut self.hub.screenshot {
                    let nx = nx.clamp(0.0, 1.0);
                    let ny = ny.clamp(0.0, 1.0);
                    if let Some((x0, y0)) = s.dragging_crop {
                        s.crop = Some(CropRect {
                            x0,
                            y0,
                            x1: nx,
                            y1: ny,
                        });
                    } else if let Some(st) = &mut s.active_stroke {
                        if matches!(st.tool, AnnotTool::Pen | AnnotTool::Mosaic) {
                            st.points.push((nx, ny));
                        } else if st.points.len() == 1 {
                            st.points.push((nx, ny));
                        } else if let Some(last) = st.points.last_mut() {
                            *last = (nx, ny);
                        }
                    }
                }
                Task::none()
            }
            A::ShotPointerUp(nx, ny) => {
                if let Some(s) = &mut self.hub.screenshot {
                    let nx = nx.clamp(0.0, 1.0);
                    let ny = ny.clamp(0.0, 1.0);
                    if let Some((x0, y0)) = s.dragging_crop.take() {
                        let r = CropRect {
                            x0,
                            y0,
                            x1: nx,
                            y1: ny,
                        }
                        .normalized();
                        if (r.x1 - r.x0) < 0.008 || (r.y1 - r.y0) < 0.008 {
                            s.crop = None;
                        } else {
                            s.crop = Some(r);
                        }
                    } else if let Some(mut st) = s.active_stroke.take() {
                        if st.points.len() == 1 {
                            st.points.push((nx, ny));
                        }
                        s.strokes.push(st);
                    }
                }
                Task::none()
            }
            A::ShotUndo => {
                if let Some(s) = &mut self.hub.screenshot {
                    s.strokes.pop();
                }
                Task::none()
            }
            A::ShotResetCrop => {
                if let Some(s) = &mut self.hub.screenshot {
                    s.crop = None;
                }
                Task::none()
            }
            A::ShotClose => {
                self.hub.screenshot = None;
                Task::none()
            }
            A::ShotExport(mode) => {
                let Some(sess) = self.hub.screenshot.take() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                let screen = sess.screen;
                let crop = sess.crop;
                let strokes = sess.strokes;
                Task::perform(
                    async move {
                        let baked = tokio::task::spawn_blocking(move || {
                            bake_annotated_image(&screen, crop, &strokes)
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("截图合成异常：{e}")))?;
                        let (png_bytes, w, h, rgba) = baked;
                        match mode {
                            1 => {
                                tokio::task::spawn_blocking(move || copy_rgba_to_clipboard(w, h, rgba))
                                    .await
                                    .unwrap_or_else(|e| Err(format!("剪贴板线程异常：{e}")))?;
                                Ok((mode, None))
                            }
                            2 => {
                                let ts = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_secs())
                                    .unwrap_or(0);
                                let dest = rfd::AsyncFileDialog::new()
                                    .set_title("保存截图")
                                    .set_file_name(format!("quickagent-shot-{ts}.png"))
                                    .save_file()
                                    .await
                                    .map(|f| f.path().to_path_buf());
                                if let Some(path) = dest {
                                    tokio::fs::write(&path, &png_bytes)
                                        .await
                                        .map_err(|e| format!("写入文件失败：{e}"))?;
                                    Ok((mode, Some(path)))
                                } else {
                                    Ok((mode, None))
                                }
                            }
                            _ => {
                                let ts = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0);
                                let path =
                                    std::env::temp_dir().join(format!("quickagent-shot-{ts}.png"));
                                tokio::fs::write(&path, &png_bytes)
                                    .await
                                    .map_err(|e| format!("写入临时截图失败：{e}"))?;
                                Ok((mode, Some(path)))
                            }
                        }
                    },
                    move |res: Result<(u8, Option<PathBuf>), String>| match res {
                        Ok((0, Some(path))) => Message::Hub(A::SendLocalPath {
                            room_id,
                            path,
                            force_image: true,
                        }),
                        Ok((1, _)) => Message::Hub(A::Toast("截图已复制到系统剪贴板".into(), false)),
                        Ok((2, Some(path))) => Message::Hub(A::Toast(
                            format!("截图已保存到 {}", strip_verbatim_prefix(&path.to_string_lossy())),
                            false,
                        )),
                        Ok(_) => Message::Hub(A::CloseMsgMenu),
                        Err(e) => Message::Hub(A::Toast(e, true)),
                    },
                )
            }
            A::GenerateLongShot(seqs) => {
                self.hub.selecting = false;
                self.hub.selected_seqs.clear();
                self.hub.msg_menu = None;
                self.hub.longshot = Some(LongShotPreview {
                    seqs,
                    privacy_mask: false,
                    show_watermark: true,
                    rendering: true,
                    png_path: None,
                    handle: None,
                    width: 0,
                    height: 0,
                    rgba: Vec::new(),
                });
                self.spawn_longshot_render()
            }
            A::LongShotTogglePrivacy => {
                if let Some(ls) = &mut self.hub.longshot {
                    ls.privacy_mask = !ls.privacy_mask;
                    return self.spawn_longshot_render();
                }
                Task::none()
            }
            A::LongShotToggleWatermark => {
                if let Some(ls) = &mut self.hub.longshot {
                    ls.show_watermark = !ls.show_watermark;
                    return self.spawn_longshot_render();
                }
                Task::none()
            }
            A::LongShotReady(res) => {
                match res {
                    Ok((png_path, width, height, rgba)) => {
                        if let Some(ls) = &mut self.hub.longshot {
                            ls.rendering = false;
                            ls.png_path = Some(png_path);
                            ls.handle = Some(iced::widget::image::Handle::from_rgba(
                                width,
                                height,
                                rgba.clone(),
                            ));
                            ls.width = width;
                            ls.height = height;
                            ls.rgba = rgba;
                        }
                        Task::none()
                    }
                    Err(e) => {
                        self.hub.longshot = None;
                        self.notify_toast(e, true)
                    }
                }
            }
            A::LongShotClose => {
                self.hub.longshot = None;
                Task::none()
            }
            A::LongShotExport(mode) => {
                let Some(ls) = self.hub.longshot.take() else {
                    return Task::none();
                };
                let Some(src_path) = ls.png_path else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                match mode {
                    1 => {
                        let (w, h, rgba) = (ls.width, ls.height, ls.rgba);
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    copy_rgba_to_clipboard(w, h, rgba)
                                })
                                .await
                                .unwrap_or_else(|e| Err(format!("剪贴板线程异常：{e}")))
                            },
                            |res| match res {
                                Ok(()) => Message::Hub(A::Toast("聊天长图已复制到剪贴板".into(), false)),
                                Err(e) => Message::Hub(A::Toast(e, true)),
                            },
                        )
                    }
                    2 => Task::perform(
                        async move {
                            let ts = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            rfd::AsyncFileDialog::new()
                                .set_title("保存聊天长截图")
                                .set_file_name(format!("quickagent-chat-longshot-{ts}.png"))
                                .save_file()
                                .await
                                .map(|f| (src_path, f.path().to_path_buf()))
                        },
                        |picked| match picked {
                            Some((source, dest)) => {
                                Message::Hub(A::SaveAttachmentResolved { source, dest })
                            }
                            None => Message::Hub(A::CloseMsgMenu),
                        },
                    ),
                    _ => self.update_hub_media(A::SendLocalPath {
                        room_id,
                        path: src_path,
                        force_image: true,
                    }),
                }
            }
            _ => Task::none(),
        }
    }
}
