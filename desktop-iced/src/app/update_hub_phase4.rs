//! Phase 4 Hub update handlers:
//! - Smart video & audio sending (thumbnail + duration + 24-bar waveform peaks)
//! - Live microphone voice recording (1–60s WAV + peaks -> `kind: "voice"`)
//! - Inline voice/audio playback with sequential unplayed auto-play & local persistence
//! - Embedded `qa-media-player` modal overlay controls & AI voice transcription handoff

use super::*;
use crate::kernel::hub::upload_attachment;
use HubAction as A;
use qa_media_player::{
    MediaPlayer, PlayerSnapshot, PlayerState, VoiceRecorder, extract_video_thumbnail,
    probe_media_file,
};
use serde_json::json;
use std::path::{Path, PathBuf};

pub(crate) struct ActiveMediaPlayer {
    #[allow(dead_code)]
    pub seq: i64,
    pub title: String,
    pub is_video: bool,
    /// Set while the remote media file is still buffering into local `hub-cache/`.
    pub pending_id: Option<String>,
    pub path: Option<PathBuf>,
    pub player: Option<MediaPlayer>,
    pub snap: PlayerSnapshot,
    pub last_frame_seq: u64,
    pub frame_handle: Option<iced::widget::image::Handle>,
}

impl ActiveMediaPlayer {
    pub(crate) fn start_with_path(&mut self, path: PathBuf) {
        let player = MediaPlayer::open(path.clone(), self.is_video);
        let snap = player.snapshot();
        self.pending_id = None;
        self.path = Some(path);
        self.player = Some(player);
        self.snap = snap;
        self.last_frame_seq = 0;
        self.frame_handle = None;
    }

    pub(crate) fn new_loading(seq: i64, title: String, is_video: bool, pending_id: String) -> Self {
        Self {
            seq,
            title,
            is_video,
            pending_id: Some(pending_id),
            path: None,
            player: None,
            snap: PlayerSnapshot {
                state: PlayerState::Paused,
                position_ms: 0,
                duration_ms: 0,
                speed: 1.0,
                volume: 1.0,
                muted: false,
                looping: false,
                width: 0,
                height: 0,
                fps: 0.0,
                frame_seq: 0,
                error: None,
            },
            last_frame_seq: 0,
            frame_handle: None,
        }
    }
}

pub(crate) struct ActiveVoicePlayer {
    pub seq: i64,
    pub room_id: String,
    pub player: MediaPlayer,
    pub snap: PlayerSnapshot,
}

pub(crate) struct ActiveVoiceRecorder {
    pub recorder: VoiceRecorder,
    pub history: Vec<u8>,
}

fn is_video_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "mp4" | "mov" | "webm" | "mkv"))
        .unwrap_or(false)
}

fn is_audio_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "mp3" | "wav" | "m4a" | "ogg" | "opus" | "flac"
            )
        })
        .unwrap_or(false)
}

impl QuickAgentApp {
    /// Poll active voice recorder, inline voice playback (with sequential unplayed auto-play),
    /// and embedded `qa-media-player` modal snapshot on every Hub tick.
    pub(super) fn poll_hub_av_state(&mut self) -> Task<Message> {
        // 1. Live voice recorder meter & 60s auto-send
        if let Some(rec) = &mut self.hub.voice_recorder {
            let lvl = rec.recorder.live_level().max(8);
            rec.history.push(lvl);
            if rec.history.len() > 24 {
                rec.history.remove(0);
            }
            if rec.recorder.reached_limit() {
                return self.update_hub_phase4(A::FinishVoiceRecord);
            }
        }

        // 2. Embedded media player modal refresh (O(1) ref-counted Bytes handle — zero RGBA copy!)
        if let Some(mp) = &mut self.hub.media_player
            && let Some(player) = &mp.player
        {
            if let Some(frame) = player.latest_frame_if_newer(mp.last_frame_seq) {
                mp.last_frame_seq = frame.seq;
                mp.frame_handle = Some(iced::widget::image::Handle::from_rgba(
                    frame.width,
                    frame.height,
                    frame.rgba.clone(),
                ));
            }
            mp.snap = player.snapshot();
        }

        // 3. Inline voice/audio playback & sequential auto-play of next unplayed voice
        let mut next_voice_seq: Option<i64> = None;
        if let Some(vp) = &mut self.hub.voice_player {
            vp.snap = vp.player.snapshot();
            if vp.snap.state == PlayerState::Ended {
                let ended_seq = vp.seq;
                let room_id = vp.room_id.clone();
                let me_id = self.hub.device.as_ref().map(|d| d.id.as_str()).unwrap_or("");
                next_voice_seq = self
                    .hub
                    .mails
                    .iter()
                    .find(|m| {
                        m.room_id == room_id
                            && m.seq > ended_seq
                            && m.kind == "voice"
                            && m.from != me_id
                            && m.recalled_at.is_none()
                            && !self.hub.voice_played.contains(&m.seq)
                    })
                    .map(|m| m.seq);
                self.hub.voice_player = None;
            }
        }
        if let Some(seq) = next_voice_seq {
            return self.update_hub_phase4(A::ToggleVoicePlay(seq));
        }
        Task::none()
    }

    /// Intercept `.mp4/.mov/.webm/.mkv` and `.mp3/.wav/.m4a/.ogg/.flac` <= 20 MiB to send rich AV cards.
    pub(super) fn try_send_hub_av_path(
        &mut self,
        room_id: &str,
        path: &Path,
        size: u64,
    ) -> Option<Task<Message>> {
        if size > 20 * 1024 * 1024 {
            return None;
        }
        let dev = self.hub.device.clone()?;
        let is_private_drive = self
            .hub
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .is_some_and(|r| r.is_personal_drive());
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("media.bin")
            .to_owned();

        if is_video_ext(path) {
            let drive_upload_id = if is_private_drive {
                let (uid, _) = self.register_private_drive_upload(
                    room_id,
                    &file_name,
                    path.to_path_buf(),
                    size,
                    HubDriveUploadPhase::Uploading,
                );
                Some(uid)
            } else {
                self.hub.uploading = true;
                self.hub.error.clear();
                self.hub.notice = format!("正在分析封面并上传视频 {file_name}…");
                None
            };
            let rid = room_id.to_owned();
            let p_owned = path.to_path_buf();
            let cache_dir = desktop_data_dir().join("hub-cache");
            return Some(Task::perform(
                async move {
                    let p_probe = p_owned.clone();
                    let cd = cache_dir.clone();
                    let (meta, thumb_path) = tokio::task::spawn_blocking(move || {
                        let m = probe_media_file(&p_probe);
                        let t = extract_video_thumbnail(&p_probe, &cd);
                        (m, t)
                    })
                    .await
                    .unwrap_or_default();
                    let mut thumb_id = String::new();
                    if let Some(tp) = thumb_path {
                        if let Ok(tmeta) =
                            upload_attachment(dev.server.clone(), dev.token.clone(), rid.clone(), tp.clone()).await
                        {
                            thumb_id = tmeta.id;
                        }
                        let _ = tokio::fs::remove_file(&tp).await;
                    }
                    let p_local = p_owned.clone();
                    let result = upload_attachment(dev.server, dev.token, rid.clone(), p_owned).await;
                    (rid, file_name, size, meta.duration_ms, meta.width, meta.height, thumb_id, p_local, drive_upload_id, result)
                },
                |(room_id, name, size, duration_ms, width, height, thumb_id, local_path, drive_upload_id, result)| {
                    Message::Hub(A::VideoUploaded {
                        room_id,
                        name,
                        size,
                        duration_ms,
                        width,
                        height,
                        thumb_id,
                        local_path,
                        drive_upload_id,
                        result,
                    })
                },
            ));
        }

        if is_audio_ext(path) {
            let drive_upload_id = if is_private_drive {
                let (uid, _) = self.register_private_drive_upload(
                    room_id,
                    &file_name,
                    path.to_path_buf(),
                    size,
                    HubDriveUploadPhase::Uploading,
                );
                Some(uid)
            } else {
                self.hub.uploading = true;
                self.hub.error.clear();
                self.hub.notice = format!("正在提取波形并上传音频 {file_name}…");
                None
            };
            let rid = room_id.to_owned();
            let p_owned = path.to_path_buf();
            return Some(Task::perform(
                async move {
                    let p_probe = p_owned.clone();
                    let meta = tokio::task::spawn_blocking(move || probe_media_file(&p_probe))
                        .await
                        .unwrap_or_default();
                    let p_local = p_owned.clone();
                    let result = upload_attachment(dev.server, dev.token, rid.clone(), p_owned).await;
                    (rid, file_name, size, meta.duration_ms, meta.peaks, p_local, drive_upload_id, result)
                },
                |(room_id, name, size, duration_ms, peaks, local_path, drive_upload_id, result)| {
                    Message::Hub(A::AudioUploaded {
                        room_id,
                        name,
                        size,
                        duration_ms,
                        peaks,
                        local_path,
                        drive_upload_id,
                        result,
                    })
                },
            ));
        }

        None
    }

    pub(super) fn update_hub_phase4(&mut self, action: A) -> Task<Message> {
        let persist = self.persist_ui_prefs;
        match action {
            A::StartVoiceRecord => {
                if self.hub.device.is_none() || self.hub.selected.is_empty() {
                    return Task::none();
                }
                self.hub.voice_player = None;
                self.hub.media_player = None;
                match VoiceRecorder::start() {
                    Ok(recorder) => {
                        self.hub.voice_recorder = Some(ActiveVoiceRecorder {
                            recorder,
                            history: vec![12; 16],
                        });
                        Task::none()
                    }
                    Err(e) => self.notify_toast(e, true),
                }
            }
            A::CancelVoiceRecord => {
                self.hub.voice_recorder = None;
                self.notify_toast("已取消语音录制", false)
            }
            A::FinishVoiceRecord => {
                let Some(active) = self.hub.voice_recorder.take() else {
                    return Task::none();
                };
                let Some(dev) = self.hub.device.clone() else {
                    return Task::none();
                };
                let room_id = self.hub.selected.clone();
                if room_id.is_empty() {
                    return Task::none();
                }
                match active.recorder.finish() {
                    Ok(rec) => {
                        self.hub.uploading = true;
                        self.hub.notice = "正在发送语音…".into();
                        let duration_ms = rec.duration_ms;
                        let peaks = rec.peaks;
                        let wav = rec.wav_bytes;
                        Task::perform(
                            async move {
                                let ts = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0);
                                let tmp = std::env::temp_dir()
                                    .join(format!("quickagent-voice-{ts}.wav"));
                                if let Err(e) = tokio::fs::write(&tmp, &wav).await {
                                    return (
                                        room_id,
                                        duration_ms,
                                        peaks,
                                        Err(format!("写入临时语音失败：{e}")),
                                    );
                                }
                                let res = upload_attachment(
                                    dev.server,
                                    dev.token,
                                    room_id.clone(),
                                    tmp.clone(),
                                )
                                .await;
                                let _ = tokio::fs::remove_file(&tmp).await;
                                (room_id, duration_ms, peaks, res)
                            },
                            |(room_id, duration_ms, peaks, result)| {
                                Message::Hub(A::VoiceUploaded {
                                    room_id,
                                    duration_ms,
                                    peaks,
                                    result,
                                })
                            },
                        )
                    }
                    Err(e) => self.notify_toast(e, true),
                }
            }
            A::VoiceUploaded {
                room_id,
                duration_ms,
                peaks,
                result,
            } => {
                self.hub.uploading = false;
                match result {
                    Ok(meta) => {
                        self.hub.notice.clear();
                        let body = json!({
                            "id": meta.id,
                            "mime": meta.mime,
                            "size": meta.size,
                            "duration_ms": duration_ms,
                            "peaks": peaks,
                        })
                        .to_string();
                        let cid = format!("voc-{}-{}", self.hub.serial_next(), meta.id);
                        self.hub.send_custom_message(&room_id, &cid, "voice", body)
                    }
                    Err(e) => {
                        self.hub.notice.clear();
                        self.notify_toast(e, true)
                    }
                }
            }
            A::VideoUploaded {
                room_id,
                name,
                size,
                duration_ms,
                width,
                height,
                thumb_id,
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
                        let cached = super::update_hub_media::cache_uploaded_local_file(
                            &meta.id,
                            &name,
                            &local_path,
                        );
                        self.hub.media_cache.insert(meta.id.clone(), cached);
                        let body = json!({
                            "id": meta.id,
                            "name": name,
                            "mime": meta.mime,
                            "size": size,
                            "duration_ms": duration_ms,
                            "width": width,
                            "height": height,
                            "thumb_id": thumb_id,
                        })
                        .to_string();
                        let archive_task = self.maybe_auto_archive_room_attachment(
                            &room_id,
                            "video",
                            &meta.id,
                            &name,
                        );
                        let cid = format!("vid-{}-{}", self.hub.serial_next(), meta.id);
                        Task::batch([
                            self.hub.send_custom_message(&room_id, &cid, "video", body),
                            archive_task,
                        ])
                    }
                    Err(e) => {
                        if let Some(uid) = drive_upload_id {
                            self.hub.drive_upload_store.update(&uid, |u| {
                                u.phase = HubDriveUploadPhase::Failed(e);
                                u.bytes_per_sec = 0;
                            });
                            self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                            Task::none()
                        } else {
                            self.hub.notice.clear();
                            self.notify_toast(e, true)
                        }
                    }
                }
            }
            A::AudioUploaded {
                room_id,
                name,
                size,
                duration_ms,
                peaks,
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
                        let cached = super::update_hub_media::cache_uploaded_local_file(
                            &meta.id,
                            &name,
                            &local_path,
                        );
                        self.hub.media_cache.insert(meta.id.clone(), cached);
                        let body = json!({
                            "id": meta.id,
                            "name": name,
                            "mime": meta.mime,
                            "size": size,
                            "duration_ms": duration_ms,
                            "peaks": peaks,
                        })
                        .to_string();
                        let archive_task = self.maybe_auto_archive_room_attachment(
                            &room_id,
                            "audio",
                            &meta.id,
                            &name,
                        );
                        let cid = format!("aud-{}-{}", self.hub.serial_next(), meta.id);
                        Task::batch([
                            self.hub.send_custom_message(&room_id, &cid, "audio", body),
                            archive_task,
                        ])
                    }
                    Err(e) => {
                        if let Some(uid) = drive_upload_id {
                            self.hub.drive_upload_store.update(&uid, |u| {
                                u.phase = HubDriveUploadPhase::Failed(e);
                                u.bytes_per_sec = 0;
                            });
                            self.hub.drive_uploads = self.hub.drive_upload_store.snapshot();
                            Task::none()
                        } else {
                            self.hub.notice.clear();
                            self.notify_toast(e, true)
                        }
                    }
                }
            }
            A::ToggleVoicePlay(seq) => {
                if let Some(vp) = &self.hub.voice_player
                    && vp.seq == seq
                {
                    vp.player.toggle_pause();
                    return Task::none();
                }
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let (att_id, att_name) = if let Some(v) = crate::views::hub_av::parse_voice_meta(&mail)
                {
                    (v.id, format!("voice_{seq}.wav"))
                } else if let Some(a) = crate::views::hub_av::parse_audio_meta(&mail) {
                    (a.id, a.name)
                } else {
                    return Task::none();
                };
                let local_path = self
                    .hub
                    .media_cache
                    .get(&att_id)
                    .cloned()
                    .or_else(|| {
                        super::update_hub_media::find_cached_hub_media(&att_id, &att_name).inspect(
                            |p| {
                                self.hub.media_cache.insert(att_id.clone(), p.clone());
                            },
                        )
                    });
                let Some(local_path) = local_path else {
                    let fetch = self.update_hub_media(A::FetchAttachment {
                        id: att_id,
                        name: att_name,
                        open_after: false,
                    });
                    return Task::batch([
                        fetch,
                        self.notify_toast("正在下载语音，下载完成后再次点击播放", false),
                    ]);
                };
                self.hub.voice_played.insert(seq);
                if persist {
                    self.hub.persist_voice_played(seq);
                }
                let player = MediaPlayer::open(local_path, false);
                let snap = player.snapshot();
                self.hub.voice_player = Some(ActiveVoicePlayer {
                    seq,
                    room_id: mail.room_id,
                    player,
                    snap,
                });
                Task::none()
            }
            A::TranscribeVoice(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let att_id = crate::views::hub_av::parse_voice_meta(&mail)
                    .map(|v| v.id)
                    .or_else(|| crate::views::hub_av::parse_audio_meta(&mail).map(|a| a.id));
                let Some(id) = att_id else {
                    return Task::none();
                };
                let Some(path) = self.hub.media_cache.get(&id).cloned() else {
                    return self.notify_toast("语音文件尚未下载完成，请先点击播放下载后再转文字", true);
                };
                let clean = strip_verbatim_prefix(&path.to_string_lossy());
                let prompt = format!(
                    "请帮我将这条来自 Hub 聊天（发送人：{}）的本地语音文件转写为准确文字，并提炼核心要点：\n文件路径：`{clean}`",
                    mail.sender
                );
                self.hub.open = false;
                self.state.active_dock = ActiveDock::Home;
                self.state.editor_overview = false;
                let mode = self.state.sidebar_mode;
                let task = self.start_new_main_session(mode);
                self.state.set_draft(prompt);
                Task::batch([task, self.notify_toast("已将语音文件交给 AI 转写并提炼要点", false)])
            }
            A::OpenMediaPlayer {
                seq,
                title,
                is_video,
            } => {
                self.hub.msg_menu = None;
                self.hub.voice_player = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let att_id = if is_video {
                    crate::views::hub_av::parse_video_meta(&mail).map(|v| v.id)
                } else {
                    crate::views::hub_av::parse_audio_meta(&mail).map(|a| a.id)
                }
                .filter(|s| !s.is_empty());
                let Some(id) = att_id else {
                    return self.notify_toast("该媒体文件尚未传输完成", true);
                };
                let cached_path = self
                    .hub
                    .media_cache
                    .get(&id)
                    .cloned()
                    .or_else(|| {
                        super::update_hub_media::find_cached_hub_media(&id, &title).inspect(|p| {
                            self.hub.media_cache.insert(id.clone(), p.clone());
                        })
                    });
                self.hub.close_all_modals();
                if let Some(path) = cached_path {
                    let mut mp = ActiveMediaPlayer::new_loading(seq, title, is_video, id);
                    mp.start_with_path(path);
                    self.hub.media_player = Some(mp);
                    return Task::none();
                }
                // Open the cinema player modal immediately in buffering state and auto-start
                // playback the instant download finishes (1 click total, never click twice!).
                self.hub.media_player =
                    Some(ActiveMediaPlayer::new_loading(seq, title.clone(), is_video, id.clone()));
                self.update_hub_media(A::FetchAttachment {
                    id,
                    name: title,
                    open_after: false,
                })
            }
            A::CloseMediaPlayer => {
                self.hub.media_player = None;
                Task::none()
            }
            A::MediaPlayerToggle => {
                if let Some(mp) = &mut self.hub.media_player
                    && let Some(player) = &mp.player
                {
                    player.toggle_pause();
                    mp.snap = player.snapshot();
                }
                Task::none()
            }
            A::MediaPlayerSeek(ms) => {
                if let Some(mp) = &mut self.hub.media_player
                    && let Some(player) = &mp.player
                {
                    player.seek_ms(ms);
                    mp.snap = player.snapshot();
                }
                Task::none()
            }
            A::MediaPlayerSpeed(spd) => {
                if let Some(mp) = &mut self.hub.media_player
                    && let Some(player) = &mp.player
                {
                    player.set_speed(spd);
                    mp.snap = player.snapshot();
                }
                Task::none()
            }
            A::MediaPlayerVolume(vol) => {
                if let Some(mp) = &mut self.hub.media_player
                    && let Some(player) = &mp.player
                {
                    player.set_volume(vol);
                    mp.snap = player.snapshot();
                }
                Task::none()
            }
            A::MediaPlayerToggleMute => {
                if let Some(mp) = &mut self.hub.media_player
                    && let Some(player) = &mp.player
                {
                    player.toggle_mute();
                    mp.snap = player.snapshot();
                }
                Task::none()
            }
            A::MediaPlayerToggleLoop => {
                if let Some(mp) = &mut self.hub.media_player
                    && let Some(player) = &mp.player
                {
                    player.toggle_loop();
                    mp.snap = player.snapshot();
                }
                Task::none()
            }
            A::MediaPlayerOpenExternal => {
                if let Some(mp) = &self.hub.media_player
                    && let Some(path) = &mp.path
                {
                    let _ = open_path_in_os(path);
                }
                Task::none()
            }
            A::MediaPlayerSaveAs => {
                let Some(mp) = &self.hub.media_player else {
                    return Task::none();
                };
                let Some(source) = mp.path.clone() else {
                    return self.notify_toast("文件仍在缓冲中，请稍候…", false);
                };
                let suggest = mp.title.clone();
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
            _ => Task::none(),
        }
    }
}
