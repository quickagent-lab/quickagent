//! Phase 1 Hub message interaction handlers:
//! - Clipboard `Ctrl+V` paste (images, copied local files, plain text) & drag-and-drop staging
//! - Reply (`reply_to_seq`), jump-highlight, recall & re-edit, local message deletion
//! - Copy image pixels to OS clipboard (`arboard`), Save attachment as (`rfd`)

use super::*;
use HubAction as A;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn is_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
            )
        })
        .unwrap_or(false)
}

fn copy_image_file_to_clipboard(path: &Path) -> Result<(), String> {
    let img = image::open(path)
        .map_err(|e| format!("无法解码图片：{e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("无法访问系统剪贴板：{e}"))?;
    cb.set_image(arboard::ImageData {
        width: w as usize,
        height: h as usize,
        bytes: std::borrow::Cow::Owned(img.into_raw()),
    })
    .map_err(|e| format!("写入剪贴板失败：{e}"))?;
    Ok(())
}

impl QuickAgentApp {
    pub(super) fn update_hub_actions(&mut self, action: A) -> Task<Message> {
        let persist = self.persist_ui_prefs;
        match action {
            A::PasteClipboard => {
                if self.hub.device.is_none() || self.hub.selected.is_empty() {
                    return Task::none();
                }
                Task::perform(
                    async {
                        tokio::task::spawn_blocking(read_os_clipboard_files_or_image)
                            .await
                            .unwrap_or_default()
                    },
                    |files| {
                        Message::Hub(A::PasteResolved {
                            files,
                            fallback_text: None,
                        })
                    },
                )
            }
            A::PasteResolved {
                files,
                fallback_text,
            } => {
                if !files.is_empty() {
                    return self.update_hub_actions(A::StageLocalPaths(files));
                }
                if let Some(text) = fallback_text {
                    if !text.is_empty() {
                        self.hub.editor.perform(
                            iced::widget::text_editor::Action::Edit(
                                iced::widget::text_editor::Edit::Paste(Arc::new(text)),
                            ),
                        );
                        self.hub.draft = self.hub.editor.text();
                        self.hub.retry_id = None;
                        self.hub.error.clear();
                    }
                    return Task::none();
                }
                iced::clipboard::read().then(|value| {
                    if let Some(text) = value.filter(|t| !t.is_empty()) {
                        return Task::done(Message::Hub(A::PasteResolved {
                            files: Vec::new(),
                            fallback_text: Some(text),
                        }));
                    }
                    Task::perform(
                        async {
                            tokio::task::spawn_blocking(|| {
                                read_os_clipboard_text_fallback()
                                    .or_else(crate::widgets::recent_internal_clipboard_copy)
                                    .unwrap_or_default()
                            })
                            .await
                            .unwrap_or_default()
                        },
                        |text| {
                            Message::Hub(A::PasteResolved {
                                files: Vec::new(),
                                fallback_text: Some(text),
                            })
                        },
                    )
                })
            }
            A::StageLocalPaths(paths) => {
                self.hub.file_drag_hover = false;
                if self.hub.device.is_none() || self.hub.selected.is_empty() {
                    return Task::none();
                }
                let mut added = 0usize;
                let mut skipped_dirs = 0usize;
                for raw in paths {
                    let trimmed = raw.trim();
                    let decoded = if let Some(rest) = trimmed.strip_prefix("file://") {
                        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
                        let unescaped = urlencoding::decode(rest)
                            .map(|c| c.into_owned())
                            .unwrap_or_else(|_| rest.to_owned());
                        #[cfg(windows)]
                        let unescaped = unescaped
                            .strip_prefix('/')
                            .filter(|s| s.as_bytes().get(1) == Some(&b':'))
                            .unwrap_or(&unescaped)
                            .to_owned();
                        unescaped
                    } else {
                        trimmed.to_owned()
                    };
                    let clean = strip_verbatim_prefix(&decoded);
                    let path = PathBuf::from(&clean);
                    let Ok(meta) = std::fs::metadata(&path) else {
                        continue;
                    };
                    if meta.is_dir() {
                        skipped_dirs += 1;
                        continue;
                    }
                    let size = meta.len();
                    if size == 0 {
                        continue;
                    }
                    if self.hub.staged_files.iter().any(|s| s.path == path) {
                        continue;
                    }
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("file.bin")
                        .to_owned();
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .unwrap_or_default();
                    let is_image = is_image_ext(&path);
                    let is_video = matches!(ext.as_str(), "mp4" | "mov" | "webm" | "mkv" | "avi");
                    let is_audio = matches!(
                        ext.as_str(),
                        "mp3" | "wav" | "m4a" | "ogg" | "opus" | "flac"
                    );
                    self.hub.staged_files.push(HubStagedFile {
                        path,
                        name,
                        size,
                        is_image,
                        is_video,
                        is_audio,
                    });
                    added += 1;
                }
                if added > 0 {
                    let msg = if skipped_dirs > 0 {
                        format!("已加入 {added} 个待发附件（已跳过 {skipped_dirs} 个文件夹）")
                    } else {
                        format!("已加入 {added} 个待发附件，按 Enter 或点「发送」发出")
                    };
                    return self.notify_toast(msg, false);
                } else if skipped_dirs > 0 {
                    return self.notify_toast("暂不支持直接发送文件夹，请先打包为压缩包", true);
                }
                Task::none()
            }
            A::RemoveStagedFile(idx) => {
                if idx < self.hub.staged_files.len() {
                    self.hub.staged_files.remove(idx);
                }
                Task::none()
            }
            A::ClearStagedFiles => {
                self.hub.staged_files.clear();
                Task::none()
            }
            A::SendStagedFiles => {
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() || self.hub.device.is_none() {
                    return Task::none();
                }
                let queued = std::mem::take(&mut self.hub.staged_files);
                let mut tasks = Vec::new();
                for item in queued {
                    tasks.push(self.update_hub_media(A::SendLocalPath {
                        room_id: room_id.clone(),
                        path: item.path,
                        force_image: item.is_image,
                    }));
                }
                if !self.hub.draft.trim().is_empty() {
                    tasks.push(self.update_hub(A::Send(room_id)));
                }
                Task::batch(tasks)
            }
            A::SetReplyTo(opt_seq) => {
                self.hub.msg_menu = None;
                let room_id = self.hub.selected.clone();
                if !room_id.is_empty() {
                    match opt_seq {
                        Some(seq) => {
                            self.hub.reply_to.insert(room_id, seq);
                        }
                        None => {
                            self.hub.reply_to.remove(&room_id);
                        }
                    }
                }
                Task::none()
            }
            A::JumpToMsg(seq) => {
                self.hub.highlighted_seq = Some(seq);
                if self.hub.mails.iter().any(|m| m.seq == seq) {
                    self.notify_toast("已定位到引用消息", false)
                } else {
                    self.notify_toast("原消息不在当前缓存中", true)
                }
            }
            A::RecallMsg(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                if !crate::views::hub_msg_menu::can_recall_mail(&self.hub, &mail) {
                    return self.notify_toast("仅支持撤回 2 分钟内自己发送的消息", true);
                }
                if matches!(mail.kind.as_str(), "text" | "task" | "mention" | "agent")
                    && !mail.text.trim().is_empty()
                {
                    self.hub.recalled_texts.insert(seq, mail.text);
                }
                self.hub.call(
                    "messages/recall",
                    json!({
                        "room_id": mail.room_id,
                        "seq": seq,
                    }),
                )
            }
            A::ReEditRecalled(seq) => {
                if let Some(original) = self.hub.recalled_texts.get(&seq).cloned() {
                    self.hub.draft = original.clone();
                    self.hub.editor = iced::widget::text_editor::Content::with_text(&original);
                    self.hub.retry_id = None;
                    return self.notify_toast("已将撤回内容填回输入框", false);
                }
                Task::none()
            }
            A::DeleteMsgLocal(seq) => {
                self.hub.msg_menu = None;
                let mail_opt = self.hub.mails.iter().find(|m| m.seq == seq).cloned();
                self.hub.deleted_seqs.insert(seq);
                if persist {
                    self.hub.persist_local_cache();
                }
                if let Some(mail) = mail_opt
                    && let Some(dev) = self.hub.device.clone()
                    && self
                        .hub
                        .rooms
                        .iter()
                        .find(|r| r.id == mail.room_id)
                        .is_some_and(|r| r.is_personal_drive())
                {
                    let att_id = if matches!(
                        mail.kind.as_str(),
                        "image" | "file" | "video" | "audio" | "voice"
                    ) {
                        serde_json::from_str::<serde_json::Value>(&mail.text)
                            .ok()
                            .and_then(|v| v["id"].as_str().map(str::to_owned))
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let room_id = mail.room_id;
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                crate::kernel::hub_drive::delete_by_attachment(
                                    &dev.server,
                                    &dev.token,
                                    &room_id,
                                    &att_id,
                                    Some(seq),
                                )
                                .map(|n| {
                                    if n > 0 {
                                        "已删除消息并同步移出私密云盘".to_owned()
                                    } else {
                                        "已删除该消息".to_owned()
                                    }
                                })
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("同步删除云盘失败：{e}")))
                        },
                        |res| Message::Hub(A::DriveOpDone(res)),
                    );
                }
                self.notify_toast("已从本机删除该消息", false)
            }
            A::CopyImageToClipboard(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let Some(meta) = crate::views::hub_media::parse_attachment_meta(&mail) else {
                    return Task::none();
                };
                let Some(cached) = self.hub.media_cache.get(&meta.id).cloned() else {
                    let fetch = self.update_hub_media(A::FetchAttachment {
                        id: meta.id,
                        name: meta.name,
                        open_after: false,
                    });
                    return Task::batch([
                        fetch,
                        self.notify_toast("正在下载原图，下载完成后可再次点击复制", false),
                    ]);
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || copy_image_file_to_clipboard(&cached))
                            .await
                            .unwrap_or_else(|e| Err(format!("复制线程异常：{e}")))
                    },
                    |res| match res {
                        Ok(()) => Message::Hub(A::Toast("图片已复制到系统剪贴板".into(), false)),
                        Err(e) => Message::Hub(A::Toast(e, true)),
                    },
                )
            }
            A::SaveAttachmentAs(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let Some(meta) = crate::views::hub_media::parse_attachment_meta(&mail) else {
                    return Task::none();
                };
                let Some(source) = self.hub.media_cache.get(&meta.id).cloned() else {
                    let fetch = self.update_hub_media(A::FetchAttachment {
                        id: meta.id,
                        name: meta.name,
                        open_after: false,
                    });
                    return Task::batch([
                        fetch,
                        self.notify_toast("正在下载文件，下载完成后再点击另存为", false),
                    ]);
                };
                let suggest = meta.name;
                Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title("另存为")
                            .set_file_name(&suggest)
                            .save_file()
                            .await
                            .map(|f| (source, f.path().to_path_buf()))
                    },
                    |picked| match picked {
                        Some((source, dest)) => {
                            Message::Hub(A::SaveAttachmentResolved { source, dest })
                        }
                        None => Message::Hub(A::CloseMsgMenu),
                    },
                )
            }
            A::SaveAttachmentResolved { source, dest } => Task::perform(
                async move {
                    tokio::fs::copy(&source, &dest)
                        .await
                        .map(|_| dest)
                        .map_err(|e| format!("保存失败：{e}"))
                },
                |res| match res {
                    Ok(p) => {
                        let clean = strip_verbatim_prefix(&p.to_string_lossy());
                        Message::Hub(A::Toast(format!("已保存到 {clean}"), false))
                    }
                    Err(e) => Message::Hub(A::Toast(e, true)),
                },
            ),
            A::Toast(msg, is_err) => self.notify_toast(msg, is_err),
            _ => Task::none(),
        }
    }
}
