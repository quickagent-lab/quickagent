//! Phase 5 Hub Room Drive update handlers:
//! - Create 1-person private drive room (`POST /drive/private-room`)
//! - Browse/search/filter room virtual directory tree, mkdir, rename, soft-delete/restore
//! - 8 MiB chunked resumable upload (with SHA-256 instant-upload) & streaming download
//! - Zero-copy Chat <-> Drive bridge (`save-attachment` & `share-to-chat`)
//! - Per-room sync policy (auto-archive chat attachment kinds + bound local directory incremental sync)

use super::*;
use crate::kernel::hub_drive;
use HubAction as A;
use quickagent_bridge::hub_local_db::{
    DriveSyncRule, load_drive_sync_rules, save_drive_sync_rule,
};
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub(crate) struct HubDriveState {
    pub open: bool,
    pub loading: bool,
    pub busy: bool,
    pub pending_ops: usize,
    pub list_serial: u64,
    pub creating_private: bool,
    pub syncing: bool,
    pub sync_panel_open: bool,
    pub current_parent: String,
    pub search: String,
    pub filter: HubDriveFilter,
    pub new_folder_name: String,
    pub renaming_id: Option<String>,
    pub rename_input: String,
    pub status_note: Option<String>,
    pub listing: HubDriveListing,
    pub downloading: std::collections::HashSet<String>,
}

pub(crate) fn drive_download_key(node_id: &str) -> String {
    format!("drv:{node_id}")
}

fn hub_drive_db_path() -> PathBuf {
    desktop_data_dir().join("hub-local.db")
}

impl QuickAgentApp {
    pub(super) fn load_hub_drive_sync_rules(&mut self) {
        let Some(dev) = &self.hub.device else {
            return;
        };
        self.hub.drive_sync_rules =
            load_drive_sync_rules(&hub_drive_db_path(), &dev.server, &dev.id);
    }

    fn persist_current_drive_rule(&self, room_id: &str) {
        if !self.persist_ui_prefs {
            return;
        }
        let Some(dev) = &self.hub.device else {
            return;
        };
        if let Some(rule) = self.hub.drive_sync_rules.get(room_id) {
            save_drive_sync_rule(&hub_drive_db_path(), &dev.server, &dev.id, rule);
        }
    }

    fn hub_drive_download_dir(&self) -> PathBuf {
        if !self.state.download_dir.trim().is_empty() {
            PathBuf::from(strip_verbatim_prefix(self.state.download_dir.trim()))
        } else {
            desktop_data_dir().join("hub-drive-downloads")
        }
    }

    fn seed_partial_drive_downloads(&mut self) {
        let base_dir = self.hub_drive_download_dir();
        let mut changed = false;
        for node in &self.hub.drive.listing.nodes {
            if node.is_dir || self.hub.drive.downloading.contains(&node.id) {
                continue;
            }
            let safe_name = node
                .name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("download.bin");
            let part = base_dir.join(format!("{safe_name}.qapart"));
            if let Ok(m) = std::fs::metadata(&part)
                && m.is_file()
                && m.len() > 0
            {
                let key = drive_download_key(&node.id);
                if self
                    .hub
                    .download_store
                    .seed_paused_if_absent(&key, &node.name, node.size, m.len())
                {
                    changed = true;
                }
            }
        }
        if changed {
            self.hub.downloads = self.hub.download_store.snapshot();
        }
    }

    fn begin_drive_op(&mut self) {
        self.hub.drive.pending_ops = self.hub.drive.pending_ops.saturating_add(1);
        self.hub.drive.busy = true;
    }

    fn end_drive_op(&mut self) {
        self.hub.drive.pending_ops = self.hub.drive.pending_ops.saturating_sub(1);
        self.hub.drive.busy = self.hub.drive.pending_ops > 0;
    }

    fn spawn_drive_refresh(&mut self) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };
        let room_id = self.hub.selected.clone();
        if room_id.is_empty() {
            return Task::none();
        }
        let parent_id = self.hub.drive.current_parent.clone();
        let search = self.hub.drive.search.clone();
        let include_trash = self.hub.drive.filter == HubDriveFilter::Trash;
        self.hub.drive.list_serial = self.hub.drive.list_serial.wrapping_add(1);
        let serial = self.hub.drive.list_serial;
        self.hub.drive.loading = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    hub_drive::list_nodes(
                        &dev.server,
                        &dev.token,
                        &room_id,
                        &parent_id,
                        &search,
                        include_trash,
                    )
                })
                .await
                .unwrap_or_else(|e| Err(format!("读取群云盘失败：{e}")))
            },
            move |result| Message::Hub(A::DriveListingLoaded { serial, result }),
        )
    }

    /// Background zero-copy auto-archive when a room's sync policy enables archiving this attachment kind,
    /// OR automatically for personal private cloud drive rooms so chat files and drive stay unified.
    pub(super) fn maybe_auto_archive_room_attachment(
        &self,
        room_id: &str,
        kind: &str,
        attachment_id: &str,
        name: &str,
    ) -> Task<Message> {
        let Some(dev) = self.hub.device.clone() else {
            return Task::none();
        };
        let is_private_drive = self
            .hub
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .is_some_and(|r| r.is_personal_drive());
        let enabled = is_private_drive
            || self.hub.drive_sync_rules.get(room_id).is_some_and(|rule| {
                match kind {
                    "image" => rule.auto_images,
                    "video" => rule.auto_videos,
                    "audio" | "voice" => rule.auto_audios,
                    "file" => rule.auto_files,
                    _ => false,
                }
            });
        if !enabled || attachment_id.is_empty() {
            return Task::none();
        }
        let room = room_id.to_owned();
        let att_id = attachment_id.to_owned();
        let fname = name.to_owned();
        Task::perform(
            async move {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = hub_drive::save_attachment(
                        &dev.server,
                        &dev.token,
                        &room,
                        &att_id,
                        "",
                        &fname,
                    );
                })
                .await;
                Message::Hub(A::CloseMsgMenu)
            },
            |m| m,
        )
    }

    pub(super) fn register_private_drive_upload(
        &mut self,
        room_id: &str,
        name: &str,
        local_path: PathBuf,
        total_size: u64,
        phase: HubDriveUploadPhase,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.register_drive_upload(room_id, "", true, name, local_path, total_size, phase)
    }

    #[allow(clippy::too_many_arguments)]
    fn register_drive_upload(
        &mut self,
        room_id: &str,
        parent_id: &str,
        share_to_chat: bool,
        name: &str,
        local_path: PathBuf,
        total_size: u64,
        phase: HubDriveUploadPhase,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let id = format!("du-{}-{}", self.hub.serial_next(), now);
        let cancel = self.hub.drive_upload_store.insert(HubDriveUpload {
            id: id.clone(),
            room_id: room_id.to_owned(),
            parent_id: parent_id.to_owned(),
            share_to_chat,
            name: name.to_owned(),
            local_path,
            total_size,
            transferred: 0,
            bytes_per_sec: 0,
            phase,
            created_at: now,
            instant: false,
            resumed: false,
            attachment_id: None,
        });
        self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
        (id, cancel)
    }

    fn spawn_drive_modal_upload(
        &mut self,
        room_id: String,
        parent_id: String,
        path: PathBuf,
    ) -> Option<Task<Message>> {
        let dev = self.hub.device.clone()?;
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("file.bin")
            .to_owned();
        let size = match std::fs::metadata(&path) {
            Ok(m) if m.is_file() && m.len() > 0 => m.len(),
            _ => return None,
        };
        let (upload_id, cancel) = self.register_drive_upload(
            &room_id,
            &parent_id,
            false,
            &fname,
            path.clone(),
            size,
            HubDriveUploadPhase::Hashing,
        );
        let store = self.hub.drive_upload_store.clone();
        let uid = upload_id.clone();
        let rid = room_id.clone();
        let name_ret = fname.clone();
        Some(Task::perform(
            async move {
                let res = tokio::task::spawn_blocking(move || {
                    hub_drive::upload_file_chunked_meta(
                        &dev.server,
                        &dev.token,
                        &rid,
                        &parent_id,
                        &path,
                        Some((&store, &uid, &cancel)),
                    )
                    .map(|(_, msg, _)| msg)
                })
                .await
                .unwrap_or_else(|e| Err(format!("上传中断：{e}")));
                (upload_id, room_id, name_ret, res)
            },
            |(upload_id, room_id, name, result)| {
                Message::Hub(A::DriveUploadDone {
                    upload_id,
                    room_id,
                    name,
                    result,
                })
            },
        ))
    }

    pub(super) fn update_hub_drive(&mut self, action: A) -> Task<Message> {
        match action {
            A::CreatePrivateDrive => {
                let Some(dev) = self.hub.device.clone() else {
                    return self.notify_toast("请先登录 Hub 后打开私密云盘", true);
                };
                // Singleton personal private drive (like WeChat File Transfer Assistant):
                // reuse existing private drive room immediately instead of creating duplicates.
                if let Some(existing) = self
                    .hub
                    .rooms
                    .iter()
                    .find(|r| r.is_personal_drive())
                    .cloned()
                {
                    let already_selected = self.hub.selected == existing.id;
                    self.hub.select(existing.id.clone());
                    self.hub.error.clear();
                    self.hub.notice.clear();
                    self.hub.read_selected(self.persist_ui_prefs);
                    if already_selected {
                        return self.update_hub_drive(A::OpenRoomDrive);
                    }
                    return Task::none();
                }
                if self.hub.drive.creating_private {
                    return Task::none();
                }
                self.hub.drive.creating_private = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::create_private_room(&dev.server, &dev.token, "我的私密云盘")
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("打开私密云盘失败：{e}")))
                    },
                    |res| Message::Hub(A::DrivePrivateRoomCreated(res)),
                )
            }
            A::DrivePrivateRoomCreated(res) => {
                self.hub.drive.creating_private = false;
                match res {
                    Ok((room_id, _name, _existing)) => {
                        self.hub.select(room_id);
                        self.hub.error.clear();
                        self.hub.notice.clear();
                        self.hub.read_selected(self.persist_ui_prefs);
                        self.hub.sync()
                    }
                    Err(e) => {
                        self.hub.notice.clear();
                        self.notify_toast(e, true)
                    }
                }
            }
            A::DriveChatFileUploaded {
                upload_id,
                room_id,
                name: _,
                local_path,
                result,
            } => {
                match result {
                    Ok((att_id, _msg, instant)) => {
                        if !att_id.is_empty() {
                            self.hub.media_cache.insert(att_id.clone(), local_path);
                        }
                        self.hub.drive_upload_store.update(&upload_id, |u| {
                            u.phase = HubDriveUploadPhase::Done;
                            u.transferred = u.total_size;
                            u.bytes_per_sec = 0;
                            u.instant = instant;
                            u.attachment_id = (!att_id.is_empty()).then_some(att_id);
                        });
                        self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                        let mut tasks = vec![self.hub.sync()];
                        if self.hub.drive.open && self.hub.selected == room_id {
                            tasks.push(self.spawn_drive_refresh());
                        }
                        Task::batch(tasks)
                    }
                    Err(e) => {
                        if e.contains("已取消") {
                            self.hub.drive_upload_store.remove(&upload_id);
                        } else {
                            self.hub.drive_upload_store.update(&upload_id, |u| {
                                u.phase = HubDriveUploadPhase::Failed(e);
                                u.bytes_per_sec = 0;
                            });
                        }
                        self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                        Task::none()
                    }
                }
            }
            A::DriveUploadPoll => {
                self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                Task::none()
            }
            A::DriveUploadCancel(id) => {
                self.hub.drive_upload_store.cancel_or_remove(&id);
                self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                Task::none()
            }
            A::DriveUploadRetry(id) => {
                if let Some((room_id, parent_id, path, share_to_chat)) =
                    self.hub.drive_upload_store.take_for_retry(&id)
                {
                    self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                    if share_to_chat {
                        let force_image = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| {
                                matches!(
                                    e.to_ascii_lowercase().as_str(),
                                    "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
                                )
                            });
                        return self.update_hub_media(A::SendLocalPath {
                            room_id,
                            path,
                            force_image,
                        });
                    }
                    if let Some(task) = self.spawn_drive_modal_upload(room_id, parent_id, path) {
                        return task;
                    }
                }
                Task::none()
            }
            A::OpenRoomDrive => {
                if self.hub.selected.is_empty() {
                    return self.notify_toast("请先选择一个群聊或私密盘会话", true);
                }
                if self.hub.drive_sync_rules.is_empty() {
                    self.load_hub_drive_sync_rules();
                }
                self.hub.close_all_modals();
                self.hub.drive.open = true;
                self.hub.drive.renaming_id = None;
                self.hub.drive.busy = self.hub.drive.pending_ops > 0;
                // Only reset folder & cached listing when switching to a different room;
                // reopening the same room preserves the folder the user was working in!
                if self.hub.drive.listing.room_id != self.hub.selected {
                    self.hub.drive.listing = HubDriveListing::default();
                    self.hub.drive.current_parent.clear();
                    self.hub.drive.filter = HubDriveFilter::All;
                    self.hub.drive.search.clear();
                    self.hub.drive.status_note = None;
                }
                self.spawn_drive_refresh()
            }
            A::CloseRoomDrive => {
                self.hub.drive.open = false;
                self.hub.drive.renaming_id = None;
                Task::none()
            }
            A::DriveRefresh => self.spawn_drive_refresh(),
            A::DriveNavigate(parent_id) => {
                self.hub.drive.current_parent = parent_id;
                self.hub.drive.search.clear();
                if self.hub.drive.filter == HubDriveFilter::Trash {
                    self.hub.drive.filter = HubDriveFilter::All;
                }
                self.hub.drive.renaming_id = None;
                self.hub.drive.listing.nodes.clear();
                self.spawn_drive_refresh()
            }
            A::DriveSearch(q) => {
                self.hub.drive.search = q;
                self.spawn_drive_refresh()
            }
            A::DriveSetFilter(f) => {
                let trash_changed =
                    (self.hub.drive.filter == HubDriveFilter::Trash) != (f == HubDriveFilter::Trash);
                self.hub.drive.filter = f;
                self.hub.drive.renaming_id = None;
                if trash_changed {
                    self.spawn_drive_refresh()
                } else {
                    Task::none()
                }
            }
            A::DriveNewFolderInput(v) => {
                self.hub.drive.new_folder_name = v;
                Task::none()
            }
            A::DriveCreateFolder => {
                let name = self.hub.drive.new_folder_name.trim().to_owned();
                if name.is_empty() {
                    return Task::none();
                }
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                let parent_id = self.hub.drive.current_parent.clone();
                self.hub.drive.new_folder_name.clear();
                self.begin_drive_op();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::mkdir(&dev.server, &dev.token, &room_id, &parent_id, &name)
                                .map(|_| format!("已创建文件夹「{name}」"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("创建文件夹失败：{e}")))
                    },
                    |res| Message::Hub(A::DriveOpDone(res)),
                )
            }
            A::DriveStartRename(node_id, cur_name) => {
                self.hub.drive.renaming_id = Some(node_id);
                self.hub.drive.rename_input = cur_name;
                Task::none()
            }
            A::DriveRenameInput(v) => {
                self.hub.drive.rename_input = v;
                Task::none()
            }
            A::DriveCancelRename => {
                self.hub.drive.renaming_id = None;
                self.hub.drive.rename_input.clear();
                Task::none()
            }
            A::DriveSubmitRename => {
                let Some(node_id) = self.hub.drive.renaming_id.take() else {
                    return Task::none();
                };
                let new_name = self.hub.drive.rename_input.trim().to_owned();
                if new_name.is_empty() {
                    return Task::none();
                }
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                self.begin_drive_op();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::rename_node(
                                &dev.server,
                                &dev.token,
                                &room_id,
                                &node_id,
                                &new_name,
                            )
                            .map(|_| format!("已重命名为「{new_name}」"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("重命名失败：{e}")))
                    },
                    |res| Message::Hub(A::DriveOpDone(res)),
                )
            }
            A::DriveDelete { node_id, permanent } => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                self.begin_drive_op();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::delete_node(
                                &dev.server,
                                &dev.token,
                                &room_id,
                                &node_id,
                                permanent,
                            )
                            .map(|_| {
                                if permanent {
                                    "已彻底删除".to_owned()
                                } else {
                                    "已移入回收站".to_owned()
                                }
                            })
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("删除失败：{e}")))
                    },
                    |res| Message::Hub(A::DriveOpDone(res)),
                )
            }
            A::DriveRestore(node_id) => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                self.begin_drive_op();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::restore_node(&dev.server, &dev.token, &room_id, &node_id)
                                .map(|_| "已从回收站还原".to_owned())
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("还原失败：{e}")))
                    },
                    |res| Message::Hub(A::DriveOpDone(res)),
                )
            }
            A::DrivePickUpload => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("选择要上传到本群云盘的文件（支持大文件 8 MiB 分片断点续传）")
                        .pick_files()
                        .await
                        .map(|list| {
                            list.into_iter()
                                .map(|h| PathBuf::from(strip_verbatim_prefix(&h.path().to_string_lossy())))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                },
                |paths| {
                    if paths.is_empty() {
                        Message::Hub(A::CloseMsgMenu)
                    } else {
                        Message::Hub(A::DriveUploadPaths(paths))
                    }
                },
            ),
            A::DriveUploadPaths(paths) => {
                if self.hub.device.is_none() || self.hub.selected.is_empty() {
                    return Task::none();
                }
                let room_id = self.hub.selected.clone();
                let parent_id = self.hub.drive.current_parent.clone();
                if self.hub.drive.filter == HubDriveFilter::Trash {
                    self.hub.drive.filter = HubDriveFilter::All;
                }
                self.hub.drive.status_note = None;
                let mut tasks = Vec::new();
                let mut skipped_empty = 0usize;
                for path in paths {
                    if let Some(t) =
                        self.spawn_drive_modal_upload(room_id.clone(), parent_id.clone(), path)
                    {
                        tasks.push(t);
                    } else {
                        skipped_empty += 1;
                    }
                }
                if tasks.is_empty() && skipped_empty > 0 {
                    self.hub.drive.status_note = Some("跳过空文件或无法读取的文件".into());
                    return Task::none();
                }
                Task::batch(tasks)
            }
            A::DriveUploadDone {
                upload_id,
                room_id,
                name: _,
                result,
            } => match result {
                Ok(msg) => {
                    self.hub.drive_upload_store.remove(&upload_id);
                    self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                    self.hub.drive.status_note = Some(msg.clone());
                    let mut tasks = vec![self.notify_toast(msg, false)];
                    if self.hub.drive.open && self.hub.selected == room_id {
                        tasks.push(self.spawn_drive_refresh());
                    }
                    Task::batch(tasks)
                }
                Err(e) => {
                    if e.contains("已取消") {
                        self.hub.drive_upload_store.remove(&upload_id);
                    } else {
                        self.hub.drive_upload_store.update(&upload_id, |u| {
                            u.phase = HubDriveUploadPhase::Failed(e.clone());
                            u.bytes_per_sec = 0;
                        });
                    }
                    self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                    Task::none()
                }
            },
            A::DriveDownload {
                node_id,
                name,
                open_after,
            } => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                if self.hub.drive.downloading.contains(&node_id) {
                    return Task::none();
                }
                let base_dir = self.hub_drive_download_dir();
                let safe_name = name
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("download.bin")
                    .to_owned();
                let dest = base_dir.join(&safe_name);
                let expected_size = self
                    .hub
                    .drive
                    .listing
                    .nodes
                    .iter()
                    .find(|n| n.id == node_id)
                    .map(|n| n.size)
                    .unwrap_or(0);
                let part_path = base_dir.join(format!("{safe_name}.qapart"));
                let existing_part = std::fs::metadata(&part_path)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
                    .unwrap_or(0);
                if open_after
                    && existing_part == 0
                    && let Ok(m) = std::fs::metadata(&dest)
                    && m.is_file()
                    && (expected_size == 0 || m.len() == expected_size)
                {
                    return self.open_hub_downloaded_file(&dest);
                }
                let key = drive_download_key(&node_id);
                let pause = self.hub.download_store.start(
                    &key,
                    &safe_name,
                    expected_size,
                    existing_part,
                    existing_part > 0,
                );
                self.hub.downloads = self.hub.download_store.snapshot();
                self.hub.drive.downloading.insert(node_id.clone());
                self.hub.drive.status_note = Some(if existing_part > 0 {
                    format!("正在断点续传「{safe_name}」…")
                } else {
                    format!("正在下载「{safe_name}」…")
                });
                let store = self.hub.download_store.clone();
                let nid = node_id.clone();
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            hub_drive::download_drive_file_tracked(
                                &dev.server,
                                &dev.token,
                                &nid,
                                &dest,
                                expected_size,
                                Some((&store, &key, &pause)),
                            )
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("下载失败：{e}")));
                        (node_id, safe_name, open_after, res)
                    },
                    |(node_id, name, open_after, result)| {
                        Message::Hub(A::DriveDownloadDone {
                            node_id,
                            name,
                            open_after,
                            result,
                        })
                    },
                )
            }
            A::PauseDriveDownload(node_id) => {
                let key = drive_download_key(&node_id);
                self.hub.download_store.request_pause(&key);
                self.hub.downloads = self.hub.download_store.snapshot();
                Task::none()
            }
            A::DriveDownloadDone {
                node_id,
                name,
                open_after,
                result,
            } => {
                self.hub.drive.downloading.remove(&node_id);
                let key = drive_download_key(&node_id);
                match result {
                    Ok(Some(path)) => {
                        self.hub.download_store.remove(&key);
                        self.hub.downloads = self.hub.download_store.snapshot();
                        let clean = strip_verbatim_prefix(&path.to_string_lossy());
                        self.hub.drive.status_note = Some(format!("已下载到：{clean}"));
                        if open_after {
                            let open_task = self.open_hub_downloaded_file(&path);
                            return Task::batch([
                                open_task,
                                self.notify_toast(format!("已下载并打开：{name}"), false),
                            ]);
                        }
                        self.notify_toast(format!("已下载：{name}"), false)
                    }
                    Ok(None) => {
                        self.hub.download_store.mark_paused(&key, None);
                        self.hub.downloads = self.hub.download_store.snapshot();
                        self.hub.drive.status_note = Some(format!(
                            "已暂停下载「{name}」（已保留断点，点击继续可续传）"
                        ));
                        Task::none()
                    }
                    Err(e) => {
                        self.hub.download_store.mark_failed(&key, e.clone());
                        self.hub.downloads = self.hub.download_store.snapshot();
                        self.hub.drive.status_note = Some(format!("下载失败：{e}"));
                        self.notify_toast(e, true)
                    }
                }
            }
            A::DriveShareToChat(node_id) => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                self.begin_drive_op();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::share_to_chat(&dev.server, &dev.token, &room_id, &node_id)
                                .map(|_| "已零拷贝分享到本群聊天".to_owned())
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("分享失败：{e}")))
                    },
                    |res| Message::Hub(A::DriveOpDone(res)),
                )
            }
            A::DriveSaveAttachment(seq) => {
                self.hub.msg_menu = None;
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&mail.text) else {
                    return self.notify_toast("该消息不含可转存的云端附件", true);
                };
                let att_id = v["id"].as_str().unwrap_or("").to_owned();
                if att_id.is_empty() {
                    return self.notify_toast("该消息未关联云端附件编号", true);
                }
                let name = v["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if mail.kind == "voice" { "voice.wav" } else { "attachment.bin" })
                    .to_owned();
                let room_id = mail.room_id;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::save_attachment(
                                &dev.server,
                                &dev.token,
                                &room_id,
                                &att_id,
                                "",
                                &name,
                            )
                            .map(|_| format!("已零拷贝转存「{name}」到本群云盘"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("转存失败：{e}")))
                    },
                    |res| Message::Hub(A::DriveOpDone(res)),
                )
            }
            A::DriveListingLoaded { serial, result } => {
                if serial != self.hub.drive.list_serial {
                    return Task::none();
                }
                self.hub.drive.loading = false;
                match result {
                    Ok(listing) => {
                        if listing.room_id == self.hub.selected {
                            self.hub.drive.listing = listing;
                            self.seed_partial_drive_downloads();
                        }
                        Task::none()
                    }
                    Err(e) => {
                        self.hub.drive.status_note = Some(e);
                        Task::none()
                    }
                }
            }
            A::DriveOpDone(res) => {
                self.end_drive_op();
                match res {
                    Ok(msg) => {
                        self.hub.drive.status_note = Some(msg.clone());
                        let mut tasks = vec![self.notify_toast(msg, false)];
                        if self.hub.drive.open {
                            tasks.push(self.spawn_drive_refresh());
                        }
                        tasks.push(self.hub.sync());
                        Task::batch(tasks)
                    }
                    Err(e) => {
                        self.hub.drive.status_note = Some(e.clone());
                        self.notify_toast(e, true)
                    }
                }
            }
            A::DriveToggleSyncSettings => {
                self.hub.drive.sync_panel_open = !self.hub.drive.sync_panel_open;
                Task::none()
            }
            A::DriveSyncToggleKind(idx) => {
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() {
                    return Task::none();
                }
                let entry = self
                    .hub
                    .drive_sync_rules
                    .entry(room_id.clone())
                    .or_insert_with(|| DriveSyncRule {
                        room_id: room_id.clone(),
                        ..Default::default()
                    });
                match idx {
                    0 => entry.auto_images = !entry.auto_images,
                    1 => entry.auto_videos = !entry.auto_videos,
                    2 => entry.auto_audios = !entry.auto_audios,
                    3 => entry.auto_files = !entry.auto_files,
                    _ => {}
                }
                self.persist_current_drive_rule(&room_id);
                Task::none()
            }
            A::DriveSyncPickFolder => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("选择要同步到本群云盘的本机文件夹")
                        .pick_folder()
                        .await
                        .map(|h| PathBuf::from(strip_verbatim_prefix(&h.path().to_string_lossy())))
                },
                |opt| match opt {
                    Some(p) => Message::Hub(A::DriveSyncFolderPicked(p)),
                    None => Message::Hub(A::CloseMsgMenu),
                },
            ),
            A::DriveSyncFolderPicked(path) => {
                let room_id = self.hub.selected.clone();
                let norm = strip_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
                let entry = self
                    .hub
                    .drive_sync_rules
                    .entry(room_id.clone())
                    .or_insert_with(|| DriveSyncRule {
                        room_id: room_id.clone(),
                        ..Default::default()
                    });
                if !entry.local_dirs.iter().any(|d| d.eq_ignore_ascii_case(&norm)) {
                    entry.local_dirs.push(norm);
                }
                self.persist_current_drive_rule(&room_id);
                Task::none()
            }
            A::DriveSyncRemoveFolder(idx) => {
                let room_id = self.hub.selected.clone();
                if let Some(rule) = self.hub.drive_sync_rules.get_mut(&room_id)
                    && idx < rule.local_dirs.len()
                {
                    rule.local_dirs.remove(idx);
                    self.persist_current_drive_rule(&room_id);
                }
                Task::none()
            }
            A::DriveSyncExtsInput(v) => {
                let room_id = self.hub.selected.clone();
                let entry = self
                    .hub
                    .drive_sync_rules
                    .entry(room_id.clone())
                    .or_insert_with(|| DriveSyncRule {
                        room_id: room_id.clone(),
                        ..Default::default()
                    });
                entry.include_exts = v;
                self.persist_current_drive_rule(&room_id);
                Task::none()
            }
            A::DriveSyncExcludesInput(v) => {
                let room_id = self.hub.selected.clone();
                let entry = self
                    .hub
                    .drive_sync_rules
                    .entry(room_id.clone())
                    .or_insert_with(|| DriveSyncRule {
                        room_id: room_id.clone(),
                        ..Default::default()
                    });
                entry.exclude_patterns = v;
                self.persist_current_drive_rule(&room_id);
                Task::none()
            }
            A::DriveSyncRunNow => {
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                let Some(rule) = self.hub.drive_sync_rules.get(&room_id).cloned() else {
                    return self.notify_toast("请先绑定至少一个本机目录", true);
                };
                self.hub.drive.syncing = true;
                self.hub.drive.status_note = Some("正在扫描本机目录并执行增量同步…".into());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            hub_drive::sync_local_folders_to_room(
                                &dev.server,
                                &dev.token,
                                &room_id,
                                &rule,
                            )
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("目录同步失败：{e}")))
                    },
                    |res| Message::Hub(A::DriveSyncFinished(res)),
                )
            }
            A::DriveSyncFinished(res) => {
                self.hub.drive.syncing = false;
                let room_id = self.hub.selected.clone();
                match res {
                    Ok(msg) => {
                        if let Some(rule) = self.hub.drive_sync_rules.get_mut(&room_id) {
                            rule.last_sync_at = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis() as i64;
                        }
                        self.persist_current_drive_rule(&room_id);
                        self.hub.drive.status_note = Some(msg.clone());
                        Task::batch([self.notify_toast(msg, false), self.spawn_drive_refresh()])
                    }
                    Err(e) => {
                        self.hub.drive.status_note = Some(e.clone());
                        self.notify_toast(e, true)
                    }
                }
            }
            _ => Task::none(),
        }
    }
}
