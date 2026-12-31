//! Update handlers for QuickAgent Hub rich media:
//! - Small files/images (<= 20 MiB): offline stored attachments (`/attachments/upload`)
//! - Large files (> 20 MiB, up to 10 GiB): zero-disk live streaming relay (`file-relay-v1`)
//! - Authenticated download & local disk caching (`<desktop_data_dir>/hub-cache`)
//! - Emoji insertion + instant cute "小绿团" sticker sending

use super::*;
use crate::kernel::hub::{
    download_attachment, download_attachment_tracked, download_custom_avatar, upload_attachment,
    upload_custom_avatar,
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

/// Check if a partial `.part` download exists on disk in `hub-cache/` so paused or interrupted
/// downloads display their saved progress and resume via HTTP `Range` even after app restart.
pub(super) fn find_partial_hub_media(id: &str, name: &str) -> Option<u64> {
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
    let part = cache_dir.join(format!("{exact_name}.part"));
    if let Ok(m) = std::fs::metadata(&part)
        && m.is_file()
        && m.len() > 0
    {
        return Some(m.len());
    }
    let prefix = format!("{id}_");
    let entries = std::fs::read_dir(&cache_dir).ok()?;
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let fname_str = fname.to_string_lossy();
        if (fname_str.starts_with(&prefix) || fname_str == format!("{id}.part"))
            && fname_str.ends_with(".part")
            && let Ok(m) = entry.metadata()
            && m.is_file()
            && m.len() > 0
        {
            return Some(m.len());
        }
    }
    None
}

fn lookup_attachment_size(mails: &[HubMail], id: &str) -> u64 {
    for mail in mails.iter().rev() {
        if let Some(meta) = crate::views::hub_media::parse_attachment_meta(mail)
            && meta.id == id
        {
            return meta.size;
        }
        if mail.kind == "video"
            && let Some(meta) = crate::views::hub_av::parse_video_meta(mail)
            && meta.id == id
        {
            return meta.size;
        }
        if mail.kind == "audio"
            && let Some(meta) = crate::views::hub_av::parse_audio_meta(mail)
            && meta.id == id
        {
            return meta.size;
        }
        if mail.kind == "voice"
            && let Some(meta) = crate::views::hub_av::parse_voice_meta(mail)
            && meta.id == id
        {
            return meta.size;
        }
    }
    0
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
    /// Try opening a local file inside QuickAgent's built-in Studios (Word / Markdown / PPT /
    /// Excel / PDF / Design / Database / NES / Image Lightbox). Returns `None` for formats
    /// without a built-in studio so callers can decide whether to fall back to OS open.
    pub(super) fn try_open_in_builtin_studio(&mut self, path: &std::path::Path) -> Option<Task<Message>> {
        let clean = strip_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        let leave_hub = |app: &mut Self| {
            app.hub.open = false;
            app.hub.drive.open = false;
            app.hub.msg_menu = None;
            app.hub.confirming = false;
            app.hub.picker_open = false;
            app.hub.avatar_picker_open = false;
            app.hub.room_menu_open = false;
            app.hub.room_menu_confirm = None;
        };

        match ext.as_str() {
            "pdf" => {
                leave_hub(self);
                Some(self.update(Message::Pdf(PdfMessage::Enter(Some(clean)))))
            }
            "docx" => {
                leave_hub(self);
                Some(self.update(Message::Word(WordMessage::Enter(Some(clean)))))
            }
            "xlsx" => {
                leave_hub(self);
                Some(self.update(Message::Excel(ExcelMessage::Enter(Some(clean)))))
            }
            "pptx" => {
                leave_hub(self);
                Some(self.update(Message::Ppt(PptMessage::Enter(Some(clean)))))
            }
            "md" | "markdown" | "mdx" => {
                leave_hub(self);
                Some(self.update(Message::Markdown(MarkdownMessage::Enter(Some(clean)))))
            }
            "qdesign" | "svg" => {
                leave_hub(self);
                Some(self.update(Message::Design(DesignMessage::Enter(Some(clean)))))
            }
            "db" | "sqlite" | "sqlite3" => {
                leave_hub(self);
                Some(self.update(Message::Db(DbMessage::Enter(Some(clean)))))
            }
            "nes" => {
                leave_hub(self);
                Some(self.update(Message::Nes(NesMessage::Enter(Some(clean)))))
            }
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => {
                let title = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("图片")
                    .to_owned();
                Some(self.update(Message::OpenLightbox {
                    items: vec![LightboxItem {
                        title,
                        subtitle: "QuickAgent Hub 文件".into(),
                        path: path.to_path_buf(),
                        task_id: None,
                    }],
                    index: 0,
                }))
            }
            _ => None,
        }
    }

    /// Open a downloaded Hub file inside QuickAgent's built-in Studios (Word / Markdown / PPT /
    /// Excel / PDF / Design / Database / NES / Image Lightbox) instead of launching external apps.
    /// Falls back to OS default handler only for unsupported binary/archive types (e.g. `.zip`).
    pub(super) fn open_hub_downloaded_file(&mut self, path: &std::path::Path) -> Task<Message> {
        if let Some(task) = self.try_open_in_builtin_studio(path) {
            return task;
        }
        let _ = open_path_in_os(path);
        Task::none()
    }

    /// Populate `media_cache` for already-downloaded file attachments and seed `Paused` resumable
    /// download state from any `.part` files on disk so cards reflect exact state immediately.
    pub(super) fn scan_hub_file_download_states(&mut self) {
        let mut changed = false;
        for mail in &self.hub.mails {
            if mail.kind != "file" {
                continue;
            }
            let Some(meta) = crate::views::hub_media::parse_attachment_meta(mail) else {
                continue;
            };
            if self.hub.media_cache.contains_key(&meta.id) {
                continue;
            }
            if let Some(existing) = find_cached_hub_media(&meta.id, &meta.name) {
                self.hub.media_cache.insert(meta.id.clone(), existing);
                self.hub.download_store.remove(&meta.id);
                changed = true;
                continue;
            }
            if !self.hub.media_fetching.contains(&meta.id)
                && let Some(part_len) = find_partial_hub_media(&meta.id, &meta.name)
                && self.hub.download_store.seed_paused_if_absent(
                    &meta.id,
                    &meta.name,
                    meta.size,
                    part_len,
                )
            {
                changed = true;
            }
        }
        if changed {
            self.hub.downloads = self.hub.download_store.snapshot();
        }
    }

    pub(super) fn queue_missing_hub_image_downloads(&mut self) -> Task<Message> {
        self.scan_hub_file_download_states();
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
                        result: result.map(Some),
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
            A::LiveFileOpenDir(path) => Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || reveal_local_file_in_os(&path))
                        .await
                        .ok()
                        .and_then(Result::err)
                        .map(|e| format!("打开文件所在位置失败：{e}"))
                },
                |err| match err {
                    Some(msg) => Message::Hub(A::Toast(msg, true)),
                    None => Message::Hub(A::CloseMsgMenu),
                },
            ),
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
                    self.hub.download_store.remove(&id);
                    self.hub.downloads = self.hub.download_store.snapshot();
                    if let Some(mp) = &mut self.hub.media_player
                        && mp.pending_id.as_deref() == Some(id.as_str())
                    {
                        mp.start_with_path(cached.clone());
                    }
                    if open_after {
                        return self.open_hub_downloaded_file(&cached);
                    }
                    return Task::none();
                }
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                if self.hub.media_fetching.contains(&id) {
                    return Task::none();
                }
                let expected_size = lookup_attachment_size(&self.hub.mails, &id);
                let existing_part = find_partial_hub_media(&id, &name).unwrap_or(0);
                let pause = self.hub.download_store.start(
                    &id,
                    &name,
                    expected_size,
                    existing_part,
                    existing_part > 0,
                );
                self.hub.downloads = self.hub.download_store.snapshot();
                self.hub.media_fetching.insert(id.clone());
                let cache_dir = hub_media_cache_dir();
                let id_c = id.clone();
                let name_c = name.clone();
                let store = self.hub.download_store.clone();
                Task::perform(
                    async move {
                        download_attachment_tracked(
                            dev.server,
                            dev.token,
                            id_c,
                            name_c,
                            cache_dir,
                            expected_size,
                            Some((store, pause)),
                        )
                        .await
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
            A::PauseAttachmentDownload(id) => {
                self.hub.download_store.request_pause(&id);
                self.hub.downloads = self.hub.download_store.snapshot();
                Task::none()
            }
            A::DownloadPoll => {
                self.hub.downloads = self.hub.download_store.snapshot();
                Task::none()
            }
            A::OpenAttachmentExternal(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let Some(meta) = crate::views::hub_media::parse_attachment_meta(&mail) else {
                    return Task::none();
                };
                if let Some(cached) = self
                    .hub
                    .media_cache
                    .get(&meta.id)
                    .cloned()
                    .or_else(|| find_cached_hub_media(&meta.id, &meta.name))
                {
                    self.hub.media_cache.insert(meta.id, cached.clone());
                    let _ = open_path_in_os(&cached);
                    return Task::none();
                }
                let fetch = self.update_hub_media(A::FetchAttachment {
                    id: meta.id,
                    name: meta.name,
                    open_after: false,
                });
                Task::batch([
                    fetch,
                    self.notify_toast("正在下载文件，完成后可右键使用系统应用打开", false),
                ])
            }
            A::RevealAttachmentInOs(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let local_path = if let Some(meta) = crate::views::hub_media::parse_attachment_meta(&mail) {
                    if let Some(cached) = self
                        .hub
                        .media_cache
                        .get(&meta.id)
                        .cloned()
                        .or_else(|| find_cached_hub_media(&meta.id, &meta.name))
                    {
                        self.hub.media_cache.insert(meta.id, cached.clone());
                        Some(cached)
                    } else {
                        None
                    }
                } else if let Some(live) = crate::views::hub_media::parse_live_file_meta(&mail) {
                    self.hub
                        .live_transfers
                        .get(&live.offer_id)
                        .and_then(|t| t.saved_path.clone())
                        .filter(|p| p.exists())
                } else {
                    None
                };

                let Some(path) = local_path else {
                    return self.notify_toast("文件尚未下载到本地，请先下载后再打开所在位置", false);
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || reveal_local_file_in_os(&path))
                            .await
                            .unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")))
                            .map_err(|e| format!("打开文件所在位置失败：{e}"))
                    },
                    |res| match res {
                        Ok(()) => Message::Hub(A::CloseMsgMenu),
                        Err(msg) => Message::Hub(A::Toast(msg, true)),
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
                    Ok(Some(path)) => {
                        self.hub.download_store.remove(&id);
                        self.hub.downloads = self.hub.download_store.snapshot();
                        self.hub.media_cache.insert(id.clone(), path.clone());
                        if let Some(mp) = &mut self.hub.media_player
                            && mp.pending_id.as_deref() == Some(id.as_str())
                        {
                            mp.start_with_path(path.clone());
                        }
                        if open_after {
                            return self.open_hub_downloaded_file(&path);
                        }
                        Task::none()
                    }
                    Ok(None) => {
                        // Cleanly paused by user; `.part` file preserved on disk for Range resume.
                        self.hub.download_store.mark_paused(&id, None);
                        self.hub.downloads = self.hub.download_store.snapshot();
                        Task::none()
                    }
                    Err(err) => {
                        self.hub.download_store.mark_failed(&id, err.clone());
                        self.hub.downloads = self.hub.download_store.snapshot();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_hub_downloaded_file_routes_studios_in_app_and_closes_hub() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1400.0, 900.0), 1.0);
        let dir = tempfile::tempdir().unwrap();

        let cases: &[(&str, ActiveDock)] = &[
            ("资治通鉴经典故事.pdf", ActiveDock::Pdf),
            ("方案.docx", ActiveDock::Word),
            ("预算.xlsx", ActiveDock::Excel),
            ("汇报.pptx", ActiveDock::Ppt),
            ("说明.md", ActiveDock::Markdown),
            ("笔记.mdx", ActiveDock::Markdown),
            ("海报.qdesign", ActiveDock::Design),
            ("data.sqlite3", ActiveDock::Database),
            ("game.nes", ActiveDock::Nes),
        ];

        for &(fname, expected_dock) in cases {
            let p = dir.path().join(fname);
            std::fs::write(&p, b"placeholder").unwrap();
            app.state.active_dock = ActiveDock::Hub;
            app.hub.open = true;
            app.hub.drive.open = true;
            let _ = app.open_hub_downloaded_file(&p);
            assert_eq!(
                app.state.active_dock, expected_dock,
                "expected {fname} to open in {expected_dock:?}"
            );
            assert!(!app.hub.open, "{fname} must close Hub when entering built-in studio");
            assert!(!app.hub.drive.open, "{fname} must close Drive modal");
        }

        // Main chat user attachments for Word/MD/PPT/Excel/PDF also open in built-in studios.
        let docx = dir.path().join("chat_doc.docx");
        std::fs::write(&docx, b"placeholder").unwrap();
        app.state.active_dock = ActiveDock::Home;
        let _ = app.update(Message::OpenUserAttachment {
            task_id: "t1".into(),
            attachment: UserAttachmentInfo {
                name: "chat_doc.docx".into(),
                attachment_id: "u1".into(),
                is_image: false,
                local_path: Some(docx),
            },
        });
        assert_eq!(app.state.active_dock, ActiveDock::Word);
    }

    #[test]
    fn reveal_attachment_in_os_notifies_when_not_downloaded() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1400.0, 900.0), 1.0);
        app.hub.mails.push(HubMail {
            seq: 9,
            from: "u1".into(),
            room_id: "drv_1".into(),
            sender: "梁辰".into(),
            created_at: 1000,
            kind: "file".into(),
            text: serde_json::json!({
                "id": "att_missing_reveal",
                "name": "not_downloaded_yet.pdf",
                "mime": "application/pdf",
                "size": 1024u64,
                "is_image": false
            })
            .to_string(),
            agent_id: None,
            agent_owner: None,
            agent_name: None,
            reply_to_seq: None,
            recalled_at: None,
        });
        app.hub.msg_menu = Some(HubMsgContextMenu {
            seq: 9,
            room_id: "drv_1".into(),
            anchor: iced::Point::ORIGIN,
        });
        let _ = app.update_hub(A::RevealAttachmentInOs(9));
        assert!(app.hub.msg_menu.is_none());
        assert!(
            app.state
                .toasts
                .iter()
                .any(|t| t.text.contains("尚未下载")),
            "expected toast informing user to download file first"
        );
    }

    #[test]
    fn attachment_download_progress_pause_and_pdf_completion_flow() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1400.0, 900.0), 1.0);
        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("att_demo_book.pdf");
        std::fs::write(&pdf_path, b"%PDF-1.4\n").unwrap();

        app.state.active_dock = ActiveDock::Hub;
        app.hub.open = true;
        app.hub.device = Some(HubDevice {
            server: "http://127.0.0.1:41201".into(),
            id: "u1".into(),
            name: "梁辰".into(),
            token: "tok".into(),
        });
        app.hub.mails.push(HubMail {
            seq: 1,
            from: "u1".into(),
            room_id: "drv_1".into(),
            sender: "梁辰".into(),
            created_at: 1000,
            kind: "file".into(),
            text: serde_json::json!({
                "id": "att_demo",
                "name": "资治通鉴经典故事.pdf",
                "mime": "application/pdf",
                "size": 87_765_811u64,
                "is_image": false
            })
            .to_string(),
            agent_id: None,
            agent_owner: None,
            agent_name: None,
            reply_to_seq: None,
            recalled_at: None,
        });

        // Start download -> tracked in download_store & media_fetching
        let _ = app.update_hub(A::FetchAttachment {
            id: "att_demo".into(),
            name: "资治通鉴经典故事.pdf".into(),
            open_after: true,
        });
        assert!(app.hub.media_fetching.contains("att_demo"));
        assert_eq!(app.hub.downloads["att_demo"].total_size, 87_765_811);
        assert_eq!(app.hub.downloads["att_demo"].phase, HubDownloadPhase::Downloading);

        // Progress tick updates UI snapshot
        app.hub.download_store.update("att_demo", |d| {
            d.downloaded = 35_000_000;
            d.bytes_per_sec = 6_400_000;
        });
        let _ = app.update_hub(A::DownloadPoll);
        assert_eq!(app.hub.downloads["att_demo"].downloaded, 35_000_000);
        assert_eq!(app.hub.downloads["att_demo"].bytes_per_sec, 6_400_000);

        // Pause download -> transitions cleanly to Paused, no error on Ok(None)
        let _ = app.update_hub(A::PauseAttachmentDownload("att_demo".into()));
        assert_eq!(app.hub.downloads["att_demo"].phase, HubDownloadPhase::Paused);
        assert_eq!(app.hub.downloads["att_demo"].bytes_per_sec, 0);

        let _ = app.update_hub(A::AttachmentFetched {
            id: "att_demo".into(),
            name: "资治通鉴经典故事.pdf".into(),
            result: Ok(None),
            open_after: true,
        });
        assert!(!app.hub.media_fetching.contains("att_demo"));
        assert!(app.hub.error.is_empty());
        assert_eq!(app.hub.downloads["att_demo"].phase, HubDownloadPhase::Paused);
        assert_eq!(app.hub.downloads["att_demo"].downloaded, 35_000_000);

        // Finish download -> opens in QuickAgent's built-in PDF Studio (not OS external app)
        let _ = app.update_hub(A::AttachmentFetched {
            id: "att_demo".into(),
            name: "资治通鉴经典故事.pdf".into(),
            result: Ok(Some(pdf_path.clone())),
            open_after: true,
        });
        assert!(!app.hub.downloads.contains_key("att_demo"));
        assert_eq!(app.hub.media_cache.get("att_demo"), Some(&pdf_path));
        assert_eq!(app.state.active_dock, ActiveDock::Pdf);
        assert!(!app.hub.open);
    }
}
