//! Update handlers for QuickAgent Hub rich media:
//! - Small files/images (<= 20 MiB): offline stored attachments (`/attachments/upload`)
//! - Large files (> 20 MiB, up to 10 GiB): zero-disk live streaming relay (`file-relay-v1`)
//! - Authenticated download & local disk caching (`<desktop_data_dir>/hub-cache`)
//! - Emoji insertion + instant cute "小绿团" sticker sending

use super::*;
use crate::kernel::hub::{
    download_attachment, download_custom_avatar, upload_attachment, upload_custom_avatar,
};
use crate::kernel::hub_file_relay::{
    cancel_live_offer_remote, offer_live_file, spawn_live_receiver, spawn_live_sender,
};
use HubAction as A;
use serde_json::json;
use std::path::PathBuf;

const OFFLINE_ATTACHMENT_LIMIT: u64 = 20 * 1024 * 1024;
const AUTO_PREFETCH_VIDEO_LIMIT: u64 = 10 * 1024 * 1024;
const LIVE_FILE_LIMIT: u64 = 10 * 1024 * 1024 * 1024;

pub(super) fn hub_media_cache_dir() -> PathBuf {
    desktop_data_dir().join("hub-cache")
}

fn sanitize_cache_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .take(100)
        .collect()
}

/// Check if an attachment already exists on disk in `hub-cache/` (across app restarts)
/// so clicking play opens immediately with zero network download.
pub(super) fn find_cached_hub_media(id: &str, name: &str) -> Option<PathBuf> {
    if id.trim().is_empty() {
        return None;
    }
    let cache_dir = hub_media_cache_dir();
    let safe_name = sanitize_cache_name(name);
    let exact_name = if safe_name.trim().is_empty() {
        id.to_owned()
    } else {
        format!("{id}_{safe_name}")
    };
    let exact = cache_dir.join(&exact_name);
    if std::fs::metadata(&exact).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Some(exact);
    }
    // Also match `<id>_*` if the file was cached under an alternate display name.
    let prefix = format!("{id}_");
    let entries = std::fs::read_dir(&cache_dir).ok()?;
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let fname_str = fname.to_string_lossy();
        if (fname_str == id || fname_str.starts_with(&prefix))
            && !fname_str.ends_with(".part")
            && entry.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Some(entry.path());
        }
    }
    None
}

/// Copy a locally uploaded media file into `hub-cache/<id>_<safe_name>` (or fall back to `src`)
/// so the sender can play their own video/audio immediately without re-downloading.
/// Skips duplicating files larger than `OFFLINE_ATTACHMENT_LIMIT` onto disk.
pub(super) fn cache_uploaded_local_file(id: &str, name: &str, src: &std::path::Path) -> PathBuf {
    if std::fs::metadata(src).is_ok_and(|m| m.len() > OFFLINE_ATTACHMENT_LIMIT) {
        return src.to_path_buf();
    }
    let cache_dir = hub_media_cache_dir();
    let safe_name = sanitize_cache_name(name);
    let dest_name = if safe_name.trim().is_empty() {
        id.to_owned()
    } else {
        format!("{id}_{safe_name}")
    };
    let dest = cache_dir.join(dest_name);
    if std::fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return dest;
    }
    if std::fs::create_dir_all(&cache_dir).is_ok() && std::fs::copy(src, &dest).is_ok() {
        return dest;
    }
    src.to_path_buf()
}

impl QuickAgentApp {
    pub(super) fn queue_missing_hub_image_downloads(&mut self) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };
        let mut tasks = Vec::new();
        let mut wanted: Vec<(String, String)> = Vec::new();
        for mail in &self.hub.mails {
            if mail.kind == "image"
                && let Some(meta) = crate::views::hub_media::parse_attachment_meta(mail)
            {
                wanted.push((meta.id, meta.name));
            } else if mail.kind == "video"
                && let Some(meta) = crate::views::hub_av::parse_video_meta(mail)
            {
                if !meta.thumb_id.is_empty() {
                    wanted.push((meta.thumb_id, format!("{}_thumb.jpg", meta.name)));
                }
                // Warm disk cache quietly for small videos (<= 10 MiB) so first click plays instantly.
                if !meta.id.is_empty() && meta.size > 0 && meta.size <= AUTO_PREFETCH_VIDEO_LIMIT {
                    wanted.push((meta.id, meta.name));
                }
            } else if mail.kind == "voice"
                && let Some(meta) = crate::views::hub_av::parse_voice_meta(mail)
            {
                wanted.push((meta.id, format!("voice_{}.wav", mail.seq)));
            } else if let Some(inv) = crate::views::hub_nes_overlay::parse_game_invite(mail)
                && !inv.cover_id.is_empty()
            {
                wanted.push((inv.cover_id, format!("nes_cover_{}.png", mail.seq)));
            }
        }
        for (id, name) in wanted {
            if self.hub.media_cache.contains_key(&id) || self.hub.media_fetching.contains(&id) {
                continue;
            }
            if let Some(existing) = find_cached_hub_media(&id, &name) {
                self.hub.media_cache.insert(id, existing);
                continue;
            }
            self.hub.media_fetching.insert(id.clone());
            let srv = dev.server.clone();
            let tok = dev.token.clone();
            let cache_dir = hub_media_cache_dir();
            tasks.push(Task::perform(
                async move {
                    let res = download_attachment(srv, tok, id.clone(), name.clone(), cache_dir).await;
                    (id, name, res)
                },
                |(id, name, result)| {
                    Message::Hub(A::AttachmentFetched {
                        id,
                        name,
                        result,
                        open_after: false,
                    })
                },
            ));
        }
        Task::batch(tasks)
    }

    pub(super) fn queue_missing_hub_avatar_downloads(&mut self) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };
        let mut tasks = Vec::new();
        let entries: Vec<(String, String)> = self
            .hub
            .user_avatars
            .iter()
            .filter(|(_, v)| v.starts_with("custom:"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (account_id, version) in entries {
            let cache_key = format!("{account_id}:{version}");
            if self.hub.avatar_cache.contains_key(&cache_key)
                || self.hub.avatar_fetching.contains(&cache_key)
            {
                continue;
            }
            self.hub.avatar_fetching.insert(cache_key);
            let srv = dev.server.clone();
            let tok = dev.token.clone();
            let cache_dir = hub_media_cache_dir();
            tasks.push(Task::perform(
                async move {
                    let res = download_custom_avatar(
                        srv,
                        tok,
                        account_id.clone(),
                        version.clone(),
                        cache_dir,
                    )
                    .await;
                    (account_id, version, res)
                },
                |(account_id, version, result)| {
                    Message::Hub(A::AvatarFetched {
                        account_id,
                        version,
                        result,
                    })
                },
            ));
        }
        Task::batch(tasks)
    }

    pub(super) fn update_hub_media(&mut self, action: A) -> Task<Message> {
        match action {
            A::TogglePicker => {
                self.hub.picker_open = !self.hub.picker_open;
                Task::none()
            }
            A::SetPickerTab(tab) => {
                self.hub.picker_open = true;
                self.hub.picker_tab = tab;
                Task::none()
            }
            A::SetEmojiCategory(idx) => {
                self.hub.emoji_cat = idx;
                Task::none()
            }
            A::ClosePicker => {
                self.hub.picker_open = false;
                Task::none()
            }
            A::ToggleAvatarPicker => {
                self.hub.avatar_picker_open = !self.hub.avatar_picker_open;
                Task::none()
            }
            A::CloseAvatarPicker => {
                self.hub.avatar_picker_open = false;
                Task::none()
            }
            A::SelectPresetAvatar(avatar) => {
                self.hub.call("profile/avatar", json!({ "avatar": avatar }))
            }
            A::PickCustomAvatar => {
                if self.hub.device.is_none() || self.hub.uploading {
                    return Task::none();
                }
                Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title("选择自定义头像图片（自动居中裁圆）")
                            .add_filter("图片", &["png", "jpg", "jpeg", "webp", "gif"])
                            .pick_file()
                            .await
                            .map(|f| f.path().to_path_buf())
                    },
                    |picked| match picked {
                        Some(path) => Message::Hub(A::UploadCustomAvatar(path)),
                        None => Message::Hub(A::CloseMsgMenu),
                    },
                )
            }
            A::UploadCustomAvatar(path) => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                self.hub.uploading = true;
                self.hub.error.clear();
                self.hub.notice = "正在处理并上传头像…".into();
                Task::perform(upload_custom_avatar(dev.server, dev.token, path), |res| {
                    Message::Hub(A::AvatarUploaded(res))
                })
            }
            A::AvatarUploaded(res) => {
                self.hub.uploading = false;
                match res {
                    Ok(av) => {
                        self.hub.me_avatar = av.clone();
                        if let Some(d) = &self.hub.device {
                            self.hub.user_avatars.insert(d.id.clone(), av);
                        }
                        self.hub.avatar_picker_open = false;
                        self.hub.notice = "自定义头像已更新".into();
                        return self.queue_missing_hub_avatar_downloads();
                    }
                    Err(e) => {
                        self.hub.notice.clear();
                        self.hub.error = e;
                    }
                }
                Task::none()
            }
            A::AvatarFetched {
                account_id,
                version,
                result,
            } => {
                let key = format!("{account_id}:{version}");
                self.hub.avatar_fetching.remove(&key);
                if let Ok(path) = result {
                    self.hub.avatar_cache.insert(key, path);
                }
                Task::none()
            }
            A::InsertEmoji(emo) => {
                if self.hub.selected.is_empty() {
                    return Task::none();
                }
                self.hub.draft.push_str(&emo);
                self.hub.editor = iced::widget::text_editor::Content::with_text(&self.hub.draft);
                Task::none()
            }
            A::SendSticker { id, label } => {
                self.hub.picker_open = false;
                self.hub.nes_overlay_stickers = false;
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() || self.hub.device.is_none() {
                    return Task::none();
                }
                let body = json!({ "id": id, "label": label }).to_string();
                let cid = format!("stk-{}-{}", self.hub.serial_next(), id);
                self.hub.send_custom_message(&room_id, &cid, "sticker", body)
            }
            A::PickImage | A::PickFile => {
                self.hub.picker_open = false;
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() || self.hub.device.is_none() {
                    return Task::none();
                }
                let is_img = matches!(action, A::PickImage);
                let is_private_drive = self
                    .hub
                    .rooms
                    .iter()
                    .find(|r| r.id == room_id)
                    .is_some_and(|r| r.is_personal_drive());
                Task::perform(
                    async move {
                        let mut dlg = rfd::AsyncFileDialog::new();
                        if is_img {
                            dlg = dlg
                                .set_title("选择图片添加到待发送区（可多选，按 Enter 或点发送发出）")
                                .add_filter("图片", &["png", "jpg", "jpeg", "webp", "gif"]);
                        } else if is_private_drive {
                            dlg = dlg.set_title(
                                "选择文件添加到待发送区（可多选，发送后自动上传到私密云盘）",
                            );
                        } else {
                            dlg = dlg.set_title("选择视频/音频/文件添加到待发送区（可多选，≤20 MB 离线存，>20 MB 自动闪传）");
                        }
                        dlg.pick_files().await.map(|files| {
                            files
                                .into_iter()
                                .map(|f| f.path().to_string_lossy().into_owned())
                                .collect::<Vec<String>>()
                        })
                    },
                    move |picked| match picked {
                        Some(paths) if !paths.is_empty() => Message::Hub(A::StageLocalPaths(paths)),
                        _ => Message::Hub(A::ClosePicker),
                    },
                )
            }
            A::SendLocalPath {
                room_id,
                path,
                force_image,
            } => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let size = match std::fs::metadata(&path) {
                    Ok(m) => m.len(),
                    Err(e) => {
                        self.hub.error = format!("无法读取文件信息：{e}");
                        return Task::none();
                    }
                };
                let is_private_drive = self
                    .hub
                    .rooms
                    .iter()
                    .find(|r| r.id == room_id)
                    .is_some_and(|r| r.is_personal_drive());
                if size == 0 {
                    self.hub.error = "不能发送空文件".into();
                    return Task::none();
                }
                if !is_private_drive && size > LIVE_FILE_LIMIT {
                    self.hub.error = "单个文件不能超过 10 GiB".into();
                    return Task::none();
                }

                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("file.bin")
                    .to_owned();

                if !force_image
                    && let Some(av_task) = self.try_send_hub_av_path(&room_id, &path, size)
                {
                    return av_task;
                }

                // Large file (> 20 MiB):
                // - In personal private cloud drive: upload directly via 8 MiB chunked resumable
                //   cloud drive upload (+ SHA-256 instant-upload) with an in-chat progress bubble,
                //   never cluttering the composer and never waiting for a peer!
                // - In DM / multi-person group chat: switch to zero-disk live streaming relay.
                if size > OFFLINE_ATTACHMENT_LIMIT && (is_private_drive || !force_image) {
                    if is_private_drive {
                        let (upload_id, cancel) = self.register_private_drive_upload(
                            &room_id,
                            &file_name,
                            path.clone(),
                            size,
                            HubDriveUploadPhase::Hashing,
                        );
                        let store = self.hub.drive_upload_store.clone();
                        let srv = dev.server;
                        let tok = dev.token;
                        let rid = room_id.clone();
                        let local_path = path.clone();
                        let fname = file_name.clone();
                        let uid = upload_id.clone();
                        return Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    crate::kernel::hub_drive::upload_file_chunked_and_share_tracked(
                                        &store,
                                        &uid,
                                        &cancel,
                                        &srv,
                                        &tok,
                                        &rid,
                                        "",
                                        &path,
                                    )
                                })
                                .await
                                .unwrap_or_else(|e| Err(format!("上传任务异常：{e}")))
                            },
                            move |result| {
                                Message::Hub(A::DriveChatFileUploaded {
                                    upload_id,
                                    room_id,
                                    name: fname,
                                    local_path,
                                    result,
                                })
                            },
                        );
                    }
                    self.hub.error.clear();
                    self.hub.notice = format!(
                        "正在发起大文件在线闪传：{file_name}（{}，不占服务器空间）…",
                        crate::views::hub_media::format_bytes(size)
                    );
                    let srv = dev.server;
                    let tok = dev.token;
                    let rid = room_id.clone();
                    let local_path = path.clone();
                    return Task::perform(
                        async move { offer_live_file(srv, tok, rid, file_name, size).await },
                        move |result| {
                            Message::Hub(A::LiveFileOfferCreated {
                                room_id,
                                local_path,
                                result,
                            })
                        },
                    );
                }

                let drive_upload_id = if is_private_drive {
                    let (uid, _) = self.register_private_drive_upload(
                        &room_id,
                        &file_name,
                        path.clone(),
                        size,
                        HubDriveUploadPhase::Uploading,
                    );
                    Some(uid)
                } else {
                    self.hub.uploading = true;
                    self.hub.error.clear();
                    self.hub.notice = format!("正在上传 {file_name}…");
                    None
                };
                let srv = dev.server;
                let tok = dev.token;
                let rid = room_id.clone();
                let local_path = path.clone();
                Task::perform(
                    async move { upload_attachment(srv, tok, rid, path).await },
                    move |result| {
                        Message::Hub(A::AttachmentUploaded {
                            room_id,
                            local_path,
                            drive_upload_id,
                            result,
                        })
                    },
                )
            }
            A::LiveFileOfferCreated {
                room_id,
                local_path,
                result,
            } => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                match result {
                    Ok(meta) => {
                        self.hub.notice =
                            "在线闪传已就绪：保持在线等待对方点击「另存为并接收」…".into();
                        spawn_live_sender(
                            self.hub.live_relay.clone(),
                            dev.server,
                            dev.token,
                            meta.clone(),
                            local_path,
                        );
                        self.hub.live_transfers = self.hub.live_relay.snapshot();
                        let body = serde_json::to_string(&meta).unwrap_or_default();
                        let cid = format!("live-{}-{}", self.hub.serial_next(), meta.offer_id);
                        self.hub.send_custom_message(&room_id, &cid, "file_live", body)
                    }
                    Err(err) => {
                        self.hub.notice.clear();
                        self.hub.error = err;
                        Task::none()
                    }
                }
            }
            A::LiveFileAccept {
                offer_id,
                name,
                size,
            } => {
                let suggest = name.clone();
                Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title("选择大文件保存位置（在线流式接收）")
                            .set_file_name(&suggest)
                            .save_file()
                            .await
                            .map(|f| f.path().to_path_buf())
                    },
                    move |picked| match picked {
                        Some(dest_path) => Message::Hub(A::LiveFileStartReceive {
                            offer_id,
                            name,
                            size,
                            dest_path,
                        }),
                        None => Message::Hub(A::ClosePicker),
                    },
                )
            }
            A::LiveFileStartReceive {
                offer_id,
                name,
                size,
                dest_path,
            } => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                self.hub.error.clear();
                spawn_live_receiver(
                    self.hub.live_relay.clone(),
                    dev.server,
                    dev.token,
                    offer_id,
                    name,
                    size,
                    dest_path,
                );
                self.hub.live_transfers = self.hub.live_relay.snapshot();
                Task::none()
            }
            A::LiveFileCancel(offer_id) => {
                self.hub.live_relay.mark_cancelled(&offer_id);
                self.hub.live_transfers = self.hub.live_relay.snapshot();
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                Task::perform(
                    cancel_live_offer_remote(dev.server, dev.token, offer_id),
                    |_| Message::Hub(A::LiveFilePoll),
                )
            }
            A::LiveFileOpenDir(path) => {
                let target = path.parent().unwrap_or(&path);
                let _ = open_path_in_os(target);
                Task::none()
            }
            A::LiveFilePoll => {
                self.hub.live_transfers = self.hub.live_relay.snapshot();
                Task::none()
            }
            A::AttachmentUploaded {
                room_id,
                local_path,
                drive_upload_id,
                result,
            } => {
                if drive_upload_id.is_none() {
                    self.hub.uploading = false;
                }
                match result {
                    Ok(meta) => {
                        if let Some(uid) = drive_upload_id {
                            self.hub.drive_upload_store.update(&uid, |u| {
                                u.phase = HubDriveUploadPhase::Done;
                                u.transferred = u.total_size;
                                u.bytes_per_sec = 0;
                                u.attachment_id = Some(meta.id.clone());
                            });
                            self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                        } else {
                            self.hub.notice.clear();
                        }
                        let cached = cache_uploaded_local_file(&meta.id, &meta.name, &local_path);
                        self.hub.media_cache.insert(meta.id.clone(), cached);
                        let kind = if meta.is_image { "image" } else { "file" };
                        let archive_task = self.maybe_auto_archive_room_attachment(
                            &room_id,
                            kind,
                            &meta.id,
                            &meta.name,
                        );
                        let body = serde_json::to_string(&meta).unwrap_or_default();
                        let cid = format!("att-{}-{}", self.hub.serial_next(), meta.id);
                        Task::batch([
                            self.hub.send_custom_message(&room_id, &cid, kind, body),
                            archive_task,
                        ])
                    }
                    Err(err) => {
                        if let Some(uid) = drive_upload_id {
                            self.hub.drive_upload_store.update(&uid, |u| {
                                u.phase = HubDriveUploadPhase::Failed(err);
                                u.bytes_per_sec = 0;
                            });
                            self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                        } else {
                            self.hub.notice.clear();
                            self.hub.error = err;
                        }
                        Task::none()
                    }
                }
            }
            A::FetchAttachment {
                id,
                name,
                open_after,
            } => {
                if let Some(cached) = self
                    .hub
                    .media_cache
                    .get(&id)
                    .cloned()
                    .or_else(|| find_cached_hub_media(&id, &name))
                {
                    self.hub.media_cache.insert(id.clone(), cached.clone());
                    if let Some(mp) = &mut self.hub.media_player
                        && mp.pending_id.as_deref() == Some(id.as_str())
                    {
                        mp.start_with_path(cached.clone());
                    }
                    if open_after {
                        let _ = open_path_in_os(&cached);
                    }
                    return Task::none();
                }
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                if self.hub.media_fetching.contains(&id) {
                    return Task::none();
                }
                self.hub.media_fetching.insert(id.clone());
                let cache_dir = hub_media_cache_dir();
                let id_c = id.clone();
                let name_c = name.clone();
                Task::perform(
                    async move {
                        download_attachment(dev.server, dev.token, id_c, name_c, cache_dir).await
                    },
                    move |result| {
                        Message::Hub(A::AttachmentFetched {
                            id,
                            name,
                            result,
                            open_after,
                        })
                    },
                )
            }
            A::AttachmentFetched {
                id,
                name: _,
                result,
                open_after,
            } => {
                self.hub.media_fetching.remove(&id);
                match result {
                    Ok(path) => {
                        self.hub.media_cache.insert(id.clone(), path.clone());
                        if let Some(mp) = &mut self.hub.media_player
                            && mp.pending_id.as_deref() == Some(id.as_str())
                        {
                            mp.start_with_path(path.clone());
                        }
                        if open_after {
                            let _ = open_path_in_os(&path);
                        }
                        Task::none()
                    }
                    Err(err) => {
                        if let Some(mp) = &mut self.hub.media_player
                            && mp.pending_id.as_deref() == Some(id.as_str())
                        {
                            mp.pending_id = None;
                            mp.snap.state = qa_media_player::PlayerState::Error;
                            mp.snap.error = Some(err.clone());
                        }
                        if open_after {
                            self.hub.error = err;
                        }
                        Task::none()
                    }
                }
            }
            A::PreviewImage { title, path } => self.update(Message::OpenLightbox {
                items: vec![LightboxItem {
                    title,
                    subtitle: "QuickAgent Hub 聊天图片".into(),
                    path,
                    task_id: None,
                }],
                index: 0,
            }),
            _ => Task::none(),
        }
    }
}
