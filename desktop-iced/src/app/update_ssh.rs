//! SSH workbench (servers, Oh My Zsh human tabs, AI live stream cards, SFTP browser) update handlers.

use crate::QuickAgentApp;
use crate::{ansi};
use crate::kernel::*;
use crate::state::*;
use iced::Task;
use serde_json::json;
use std::path::Path;

impl QuickAgentApp {
    pub(super) fn update_ssh(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::SelectSshTab(t) => {
                self.state.ssh.tab = Some(t);
                if t == SshTab::Sftp && self.state.ssh.sftp_entries.is_empty() {
                    let dir = self.state.ssh.sftp_dir.clone();
                    return self.update(Message::SshSftpList(dir));
                }
                Task::none()
            }
            Message::LoadSsh => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.ssh.loading = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let servers = client.list_ssh_servers().unwrap_or_default();
                            let streams = client.list_ssh_ai_streams().unwrap_or_default();
                            (servers, streams)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(s, a)| Message::SshLoaded(s, a),
                )
            }
            Message::SshLoaded(servers, streams) => {
                self.state.ssh.loading = false;
                let prev_selected = self.state.ssh.selected_id.clone();
                if self.state.ssh.selected_id.is_none() {
                    if let Some(first) = servers.first() {
                        self.state.ssh.selected_id = Some(first.id.clone());
                    }
                }
                self.state.ssh.servers = servers;
                self.state.ssh.ai_streams = streams.clone();
                self.state.ssh.sync_ai_streams(&streams);
                self.state.resolve_ssh_term_server_prefixes();
                if let Some(tid) = self.state.code_chat.task_id.clone() {
                    let blocks_snapshot = self.state.code_chat.blocks.clone();
                    self.state.mirror_ssh_blocks_to_terminal(&tid, &blocks_snapshot);
                }
                if let Some(id) = self.state.ssh.selected_id.clone() {
                    self.state.ssh.ensure_default_tab_for_server(&id);
                }
                let mut batch: Vec<Task<Message>> = Vec::new();
                if let Some(id) = self.state.ssh.selected_id.clone() {
                    if prev_selected.as_deref() != Some(id.as_str()) || self.state.ssh.history.is_empty() {
                        batch.push(self.update(Message::SelectSshServer(id)));
                    }
                }
                if let Some(client) = self.state.client.clone() {
                    for st in streams.into_iter().take(6) {
                        let c = client.clone();
                        let tid = st.task_id.clone();
                        let sid = st.server_id.clone();
                        batch.push(Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    let raw = c.get_ssh_ai_stream_raw_tail(&tid, &sid).ok().flatten();
                                    (tid, sid, raw)
                                })
                                .await
                                .unwrap_or_default()
                            },
                            |(tid, sid, raw)| Message::SshAiStreamRawLoaded(tid, sid, raw),
                        ));
                    }
                }
                Task::batch(batch)
            }
            Message::SshAiStreamTailLoaded(task_id, server_id, lines) => {
                if !lines.is_empty() {
                    self.state
                        .ssh
                        .ai_stream_tails
                        .insert((task_id, server_id), lines);
                }
                Task::none()
            }
            Message::SshAiStreamRawLoaded(task_id, server_id, raw_opt) => {
                if let Some(raw) = raw_opt {
                    let key = SshUiState::ai_tab_key(&task_id, &server_id);
                    self.state.ssh.ai_live_raw_by_tab.insert(key, raw);
                }
                Task::none()
            }
            Message::SshToggleFollowAi => {
                self.state.ssh.follow_ai = !self.state.ssh.follow_ai;
                Task::none()
            }
            Message::SshToggleSftpPanel => {
                self.state.ssh.sftp_panel_open = !self.state.ssh.sftp_panel_open;
                if self.state.ssh.sftp_panel_open && self.state.ssh.sftp_entries.is_empty() {
                    let dir = if self.state.ssh.sftp_dir.trim().is_empty() {
                        ".".to_owned()
                    } else {
                        self.state.ssh.sftp_dir.clone()
                    };
                    return self.update(Message::SshSftpList(dir));
                }
                Task::none()
            }
            Message::SshToggleOmz => {
                self.state.ssh.omz_active = !self.state.ssh.omz_active;
                let msg = if self.state.ssh.omz_active {
                    "✦ 已启用 Oh My Zsh 彩色提示符与彩色 ls/grep"
                } else {
                    "已关闭 Oh My Zsh 彩色提示符"
                };
                self.notify_toast(msg, false)
            }
            Message::SshNewHumanTab(server_id) => {
                self.state.ssh.open_human_tab(&server_id);
                self.state.ssh.restore_sftp_for_server(&server_id);
                Task::none()
            }
            Message::SshSelectTermTab(tab_key) => {
                if let Some(srv_id) = self.state.ssh.select_term_tab(&tab_key) {
                    return self.update(Message::SelectSshServer(srv_id));
                }
                Task::none()
            }
            Message::SshCloseTermTab(tab_key) => {
                self.state.ssh.close_term_tab(&tab_key);
                if self.state.ssh.active_term_tab.is_none() {
                    return self.notify_toast("已断开 SSH 会话，点击「新建终端」或「连接」可重新打开", false);
                }
                Task::none()
            }
            Message::SelectSshServer(id) => {
                self.state.ssh.selected_id = Some(id.clone());
                self.state.ssh.restore_sftp_for_server(&id);
                self.state.ssh.ensure_default_tab_for_server(&id);
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let hist_id = id.clone();
                let c_hist = client.clone();
                let t_hist = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            c_hist.list_ssh_history(&hist_id).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::SshHistoryLoaded,
                );
                if self.state.ssh.sftp_panel_open && self.state.ssh.sftp_entries.is_empty() {
                    let dir = if self.state.ssh.sftp_dir.trim().is_empty() {
                        ".".to_owned()
                    } else {
                        self.state.ssh.sftp_dir.clone()
                    };
                    return Task::batch([t_hist, self.update(Message::SshSftpList(dir))]);
                }
                t_hist
            }
            Message::SshHistoryLoaded(h) => {
                self.state.ssh.history = h;
                Task::none()
            }
            Message::SshTestServer(id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            match client.test_ssh_server_checked(&id) {
                                Ok(Ok(srv)) => Ok(format!("SSH 连接正常：{} ({})", srv.name, srv.host)),
                                Ok(Err((_, fp))) => Err(format!("主机指纹待信任：{fp}")),
                                Err(e) => Err(format!("{e:#}")),
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshSftpList(path) => {
                let (Some(client), Some(id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .list_ssh_sftp(&id, &path)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshSftpLoaded,
                )
            }
            Message::SshSftpLoaded(Ok((dir, entries))) => {
                if let Some(sid) = self.state.ssh.selected_id.clone() {
                    self.state
                        .ssh
                        .sftp_by_server
                        .insert(sid, (dir.clone(), entries.clone()));
                }
                self.state.ssh.sftp_dir = dir;
                self.state.ssh.sftp_entries = entries;
                Task::none()
            }
            Message::SshSftpLoaded(Err(e)) => self.notify_toast(e, true),
            Message::SshSftpPreview(path) => {
                let Some(id) = self.state.ssh.selected_id.clone() else {
                    return Task::none();
                };
                self.update(Message::SshOpenFileEditor {
                    server_id: id,
                    path,
                    allow_missing: false,
                })
            }
            Message::SshSftpPreviewLoaded(Ok(txt)) => {
                self.state.ssh.sftp_preview = txt;
                Task::none()
            }
            Message::SshSftpPreviewLoaded(Err(e)) => self.notify_toast(e, true),
            Message::SshCloseSftpPreview => {
                self.state.ssh.sftp_preview.clear();
                self.state.ssh.sftp_preview_path.clear();
                Task::none()
            }
            Message::SshOpenFileEditor {
                server_id,
                path,
                allow_missing,
            } => {
                let clean_path = path.trim().to_owned();
                if clean_path.is_empty() {
                    return self.notify_toast("远端文件路径为空", true);
                }
                let (tab_key, newly_opened) =
                    self.state.ssh.open_or_focus_file_tab(&server_id, &clean_path);
                let needs_fetch = newly_opened
                    || self
                        .state
                        .ssh
                        .file_tabs
                        .iter()
                        .find(|t| t.tab_key == tab_key)
                        .is_some_and(|t| t.error.is_some());
                if !needs_fetch {
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    if let Some(tab) = self
                        .state
                        .ssh
                        .file_tabs
                        .iter_mut()
                        .find(|t| t.tab_key == tab_key)
                    {
                        tab.loading = false;
                        tab.error = Some("本地内核尚未连接，无法通过 SFTP 读取远端文件".into());
                    }
                    return Task::none();
                };
                if let Some(tab) = self
                    .state
                    .ssh
                    .file_tabs
                    .iter_mut()
                    .find(|t| t.tab_key == tab_key)
                {
                    tab.loading = true;
                    tab.error = None;
                }
                let key_clone = tab_key.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .read_ssh_sftp_text(&server_id, &clean_path, allow_missing)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    move |result| Message::SshFileEditorLoaded {
                        tab_key: key_clone,
                        result,
                    },
                )
            }
            Message::SshFileEditorLoaded { tab_key, result } => {
                let Some(tab) = self
                    .state
                    .ssh
                    .file_tabs
                    .iter_mut()
                    .find(|t| t.tab_key == tab_key)
                else {
                    return Task::none();
                };
                tab.loading = false;
                match result {
                    Ok(file) => {
                        if !file.path.trim().is_empty() {
                            tab.path = file.path;
                        }
                        tab.code = qa_editor_core::CodeDocument::new(&tab.path, &file.text);
                        tab.saved_text = file.text;
                        tab.dirty = !file.exists;
                        tab.exists_on_remote = file.exists;
                        tab.permissions = file.permissions;
                        tab.error = None;
                        tab.focused = true;
                        Task::none()
                    }
                    Err(err) => {
                        tab.error = Some(err.clone());
                        self.notify_toast(format!("打开远端文件失败：{err}"), true)
                    }
                }
            }
            Message::SshFileEditorReload(tab_key) => {
                let Some((server_id, path)) = self
                    .state
                    .ssh
                    .file_tabs
                    .iter()
                    .find(|t| t.tab_key == tab_key)
                    .map(|t| (t.server_id.clone(), t.path.clone()))
                else {
                    return Task::none();
                };
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                if let Some(tab) = self
                    .state
                    .ssh
                    .file_tabs
                    .iter_mut()
                    .find(|t| t.tab_key == tab_key)
                {
                    tab.loading = true;
                    tab.error = None;
                }
                let key_clone = tab_key.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .read_ssh_sftp_text(&server_id, &path, false)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    move |result| Message::SshFileEditorLoaded {
                        tab_key: key_clone,
                        result,
                    },
                )
            }
            Message::SshFileEditorAction { tab_key, action } => {
                use crate::code_editor::{LINE_HEIGHT, TOP_INSET};
                use qa_editor_core::CodeEditorAction::*;

                match action {
                    Save => return self.update(Message::SshFileEditorSave(tab_key)),
                    Focus => {
                        if let Some(tab) = self
                            .state
                            .ssh
                            .file_tabs
                            .iter_mut()
                            .find(|t| t.tab_key == tab_key)
                        {
                            tab.focused = true;
                        }
                        return Task::none();
                    }
                    Blur => {
                        if let Some(tab) = self
                            .state
                            .ssh
                            .file_tabs
                            .iter_mut()
                            .find(|t| t.tab_key == tab_key)
                        {
                            tab.focused = false;
                        }
                        return Task::none();
                    }
                    _ => {}
                }

                let font_size = self.state.editor.font_size;
                let Some(tab) = self
                    .state
                    .ssh
                    .file_tabs
                    .iter_mut()
                    .find(|t| t.tab_key == tab_key)
                else {
                    return Task::none();
                };
                if tab.loading || tab.saving || tab.error.is_some() {
                    return Task::none();
                }

                let ensure_vis = |doc: &mut qa_editor_core::CodeDocument| {
                    let vis_line = doc.folds().doc_to_visual(doc.cursor_pos().line);
                    let y = TOP_INSET + vis_line as f32 * LINE_HEIGHT;
                    let view_h = 24.0 * LINE_HEIGHT;
                    if y < doc.scroll_y {
                        doc.scroll_y = (y - LINE_HEIGHT).max(0.0);
                    } else if y + LINE_HEIGHT * 2.0 > doc.scroll_y + view_h {
                        doc.scroll_y = (y + LINE_HEIGHT * 2.0 - view_h).max(0.0);
                    }
                };

                let prev_ver = tab.code.version();
                let max_scroll_y =
                    ((tab.code.visual_line_count().saturating_sub(1)) as f32 * LINE_HEIGHT)
                        .max(0.0);
                let max_scroll_x =
                    ((tab.code.max_display_columns() as f32) * (font_size * 0.65)).max(0.0);

                match action {
                    Scroll { dx, dy } => {
                        tab.code.scroll_x = (tab.code.scroll_x + dx).clamp(0.0, max_scroll_x);
                        tab.code.scroll_y = (tab.code.scroll_y + dy).clamp(0.0, max_scroll_y);
                        return Task::none();
                    }
                    ScrollTo { x, y } => {
                        tab.code.scroll_x = x.clamp(0.0, max_scroll_x);
                        tab.code.scroll_y = y.clamp(0.0, max_scroll_y);
                        return Task::none();
                    }
                    SetCursor(pos) => tab.code.set_cursor(pos),
                    ExtendSelection(pos) => tab.code.extend_primary_to(pos),
                    SelectWordAt(pos) => tab.code.select_word_at(pos),
                    SelectLine(line) => tab.code.select_line(line),
                    ToggleCursorAt(pos) => tab.code.toggle_cursor_at(pos),
                    MoveHorizontal {
                        dir,
                        word,
                        selecting,
                    } => {
                        tab.code.move_horizontal(dir, word, selecting);
                        ensure_vis(&mut tab.code);
                    }
                    MoveVertical { delta, selecting } => {
                        tab.code.move_vertical(delta, selecting);
                        ensure_vis(&mut tab.code);
                    }
                    MoveHome { selecting } => {
                        tab.code.move_home(selecting);
                        ensure_vis(&mut tab.code);
                    }
                    MoveEnd { selecting } => {
                        tab.code.move_end(selecting);
                        ensure_vis(&mut tab.code);
                    }
                    MoveDocBoundary { to_end, selecting } => {
                        tab.code.move_doc_boundary(to_end, selecting);
                        ensure_vis(&mut tab.code);
                    }
                    Page { delta, selecting } => {
                        tab.code.move_vertical(delta * 20, selecting);
                        ensure_vis(&mut tab.code);
                    }
                    SelectAll => tab.code.select_all(),
                    SelectNextOccurrence => {
                        tab.code.select_next_occurrence();
                        ensure_vis(&mut tab.code);
                    }
                    SelectAllOccurrences => {
                        let _ = tab.code.select_all_occurrences();
                    }
                    AddCursorVertical(delta) => {
                        tab.code.add_cursor_vertical(delta);
                        ensure_vis(&mut tab.code);
                    }
                    AddCursorsToLineEnds => {
                        let _ = tab.code.add_cursors_to_line_ends();
                    }
                    CollapseCursors => {
                        let _ = tab.code.collapse_to_primary_cursor();
                    }
                    InsertText(ref s) => {
                        tab.code.insert_text(s);
                        ensure_vis(&mut tab.code);
                    }
                    PasteText(ref s) => {
                        tab.code.paste_text(s);
                        ensure_vis(&mut tab.code);
                    }
                    CutSelection => {
                        let _ = tab.code.cut_text();
                        ensure_vis(&mut tab.code);
                    }
                    Backspace { word } => {
                        tab.code.backspace(word);
                        ensure_vis(&mut tab.code);
                    }
                    DeleteForward { word } => {
                        tab.code.delete_forward(word);
                        ensure_vis(&mut tab.code);
                    }
                    InsertNewline => {
                        tab.code.insert_newline();
                        ensure_vis(&mut tab.code);
                    }
                    Indent { outdent } => {
                        tab.code.indent_or_outdent(outdent);
                        ensure_vis(&mut tab.code);
                    }
                    ToggleLineComment => tab.code.toggle_line_comment(),
                    ToggleBlockComment => tab.code.toggle_block_comment(),
                    MoveLines(delta) => {
                        tab.code.move_lines(delta);
                        ensure_vis(&mut tab.code);
                    }
                    DuplicateLines { down } => {
                        tab.code.duplicate_lines(down);
                        ensure_vis(&mut tab.code);
                    }
                    DeleteLines => {
                        tab.code.delete_lines();
                        ensure_vis(&mut tab.code);
                    }
                    InsertBlankLine { above } => {
                        tab.code.insert_blank_line(above);
                        ensure_vis(&mut tab.code);
                    }
                    Undo => {
                        tab.code.undo();
                        ensure_vis(&mut tab.code);
                    }
                    Redo => {
                        tab.code.redo();
                        ensure_vis(&mut tab.code);
                    }
                    ToggleFold(doc_line) => {
                        let _ = tab.code.toggle_fold(doc_line);
                    }
                    FoldAtCursor => {
                        let _ = tab.code.fold_at_cursor();
                        ensure_vis(&mut tab.code);
                    }
                    UnfoldAtCursor => {
                        let _ = tab.code.unfold_at_cursor();
                    }
                    _ => {}
                }

                if tab.code.version() != prev_ver {
                    let cur_text = tab.code.text();
                    tab.dirty = !tab.exists_on_remote || cur_text != tab.saved_text;
                }
                Task::none()
            }
            Message::SshFileEditorSave(tab_key) => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接，无法保存到远端", true);
                };
                let Some(tab) = self
                    .state
                    .ssh
                    .file_tabs
                    .iter_mut()
                    .find(|t| t.tab_key == tab_key)
                else {
                    return Task::none();
                };
                if tab.loading || tab.saving || tab.error.is_some() {
                    return Task::none();
                }
                tab.saving = true;
                let server_id = tab.server_id.clone();
                let path = tab.path.clone();
                let text = tab.code.text();
                let create_parents = !tab.exists_on_remote;
                let saved_text_clone = text.clone();
                let key_clone = tab_key.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .write_ssh_sftp_text(&server_id, &path, &text, create_parents)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    move |result| Message::SshFileEditorSaved {
                        tab_key: key_clone,
                        saved_text: saved_text_clone,
                        result,
                    },
                )
            }
            Message::SshFileEditorSaved {
                tab_key,
                saved_text,
                result,
            } => {
                let mut refresh_sftp = None;
                let Some(tab) = self
                    .state
                    .ssh
                    .file_tabs
                    .iter_mut()
                    .find(|t| t.tab_key == tab_key)
                else {
                    return Task::none();
                };
                tab.saving = false;
                match result {
                    Ok(bytes) => {
                        let path = tab.path.clone();
                        tab.saved_text = saved_text;
                        tab.exists_on_remote = true;
                        tab.dirty = tab.code.text() != tab.saved_text;
                        if self.state.ssh.sftp_panel_open
                            && self.state.ssh.selected_id.as_deref()
                                == Some(tab.server_id.as_str())
                        {
                            let dir = if self.state.ssh.sftp_dir.trim().is_empty() {
                                "/".to_owned()
                            } else {
                                self.state.ssh.sftp_dir.clone()
                            };
                            refresh_sftp = Some(dir);
                        }
                        let toast = self
                            .notify_toast(format!("已保存回远端：{path}（{bytes} 字节）"), false);
                        if let Some(dir) = refresh_sftp {
                            Task::batch([toast, self.update(Message::SshSftpList(dir))])
                        } else {
                            toast
                        }
                    }
                    Err(err) => self.notify_toast(format!("保存远端文件失败：{err}"), true),
                }
            }
            Message::SshSftpRemove(remote_path, is_dir) => {
                let (Some(client), Some(id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return Task::none();
                };
                let op = if is_dir { "remove_dir" } else { "remove_file" };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .ssh_sftp_mutate(&id, &remote_path, op, None)
                                .map(|_| format!("已删除：{remote_path}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshOpenServerModal(edit_id) => {
                let modal = if let Some(id) = edit_id
                    && let Some(srv) = self.state.ssh.servers.iter().find(|s| s.id == id)
                {
                    SshServerModalState {
                        editing_id: Some(srv.id.clone()),
                        name: srv.name.clone(),
                        host: srv.host.clone(),
                        port: srv.port.to_string(),
                        username: srv.username.clone(),
                        auth_type: if srv.auth_type.is_empty() {
                            "agent".into()
                        } else {
                            srv.auth_type.clone()
                        },
                        key_path: srv.key_path.clone().unwrap_or_default(),
                        secret: String::new(),
                        env_tier: if srv.env_tier.is_empty() {
                            "dev".into()
                        } else {
                            srv.env_tier.clone()
                        },
                        default_dir: srv.default_dir.clone().unwrap_or_default(),
                        notes: String::new(),
                        saving: false,
                    }
                } else {
                    SshServerModalState {
                        editing_id: None,
                        name: String::new(),
                        host: String::new(),
                        port: "22".into(),
                        username: "root".into(),
                        auth_type: "password".into(),
                        key_path: String::new(),
                        secret: String::new(),
                        env_tier: "dev".into(),
                        default_dir: String::new(),
                        notes: String::new(),
                        saving: false,
                    }
                };
                self.state.ssh.server_modal = Some(modal);
                Task::none()
            }
            Message::SshCloseServerModal => {
                self.state.ssh.server_modal = None;
                Task::none()
            }
            Message::SshModalFieldChanged(field, val) => {
                if let Some(m) = self.state.ssh.server_modal.as_mut() {
                    match field {
                        SshField::Name => m.name = val,
                        SshField::Host => m.host = val,
                        SshField::Port => m.port = val,
                        SshField::Username => m.username = val,
                        SshField::AuthType => m.auth_type = val,
                        SshField::KeyPath => m.key_path = val,
                        SshField::Secret => m.secret = val,
                        SshField::EnvTier => m.env_tier = val,
                        SshField::DefaultDir => m.default_dir = val,
                        SshField::Notes => m.notes = val,
                    }
                }
                Task::none()
            }
            Message::SshSaveServerModal => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let Some(modal) = self.state.ssh.server_modal.clone() else {
                    return Task::none();
                };
                let host = modal.host.trim().to_string();
                if host.is_empty() && modal.editing_id.is_none() {
                    return self.notify_toast("请填写 SSH 主机地址", true);
                }
                let name = if modal.name.trim().is_empty() {
                    host.clone()
                } else {
                    modal.name.trim().to_string()
                };
                let port: u16 = modal.port.trim().parse().unwrap_or(22);
                let user = modal.username.trim().to_string();
                let auth_type = modal.auth_type.clone();
                let key_path = modal.key_path.trim().to_string();
                let secret = modal.secret.clone();
                let env_tier = modal.env_tier.clone();
                let default_dir = modal.default_dir.trim().to_string();
                let notes = modal.notes.trim().to_string();
                let editing_id = modal.editing_id.clone();
                if let Some(m) = self.state.ssh.server_modal.as_mut() {
                    m.saving = true;
                }
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if let Some(id) = editing_id {
                                let mut payload = json!({
                                    "name": name,
                                    "env_tier": env_tier,
                                    "require_approval": env_tier == "prod",
                                });
                                if !default_dir.is_empty() {
                                    payload["default_dir"] = json!(default_dir);
                                }
                                if !notes.is_empty() {
                                    payload["notes"] = json!(notes);
                                }
                                client
                                    .update_ssh_server(&id, &payload)
                                    .map_err(|e| format!("{e:#}"))?;
                                if auth_type != "agent" && !secret.is_empty() {
                                    let _ = client.set_ssh_credential(&id, &secret);
                                }
                                Ok(format!("已更新 SSH 主机：{name}"))
                            } else {
                                let mut payload = json!({
                                    "name": name,
                                    "host": host,
                                    "port": port,
                                    "username": user,
                                    "auth_type": auth_type,
                                    "env_tier": env_tier,
                                    "require_approval": env_tier == "prod",
                                });
                                if auth_type == "key_file" && !key_path.is_empty() {
                                    payload["key_path"] = json!(key_path);
                                }
                                if !default_dir.is_empty() {
                                    payload["default_dir"] = json!(default_dir);
                                }
                                if !notes.is_empty() {
                                    payload["notes"] = json!(notes);
                                }
                                if auth_type != "agent" && !secret.is_empty() {
                                    payload["credential"] = json!(secret);
                                }
                                let srv = client
                                    .create_ssh_server(&payload)
                                    .map_err(|e| format!("{e:#}"))?;
                                Ok(format!("已添加 SSH 主机：{}", srv.name))
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshTermInputChanged(v) => {
                self.state.ssh.term_input = v;
                self.state.ssh.term_history_idx = None;
                Task::none()
            }
            Message::SshTermHistoryStep(delta) => {
                if let Some(ht) = self.state.ssh.active_human_tab_mut() {
                    let len = ht.history.len();
                    if len == 0 {
                        return Task::none();
                    }
                    let next_idx = match ht.history_idx {
                        None if delta < 0 => Some(len - 1),
                        None => None,
                        Some(cur) if delta < 0 => Some(cur.saturating_sub(1)),
                        Some(cur) if cur + 1 < len => Some(cur + 1),
                        Some(_) => None,
                    };
                    ht.history_idx = next_idx;
                    let val = next_idx
                        .and_then(|i| ht.history.get(i).cloned())
                        .unwrap_or_default();
                    self.state.ssh.term_input = val;
                    return Task::none();
                }
                let len = self.state.ssh.term_history.len();
                if len == 0 {
                    return Task::none();
                }
                let next_idx = match self.state.ssh.term_history_idx {
                    None if delta < 0 => Some(len - 1),
                    None => None,
                    Some(cur) if delta < 0 => Some(cur.saturating_sub(1)),
                    Some(cur) if cur + 1 < len => Some(cur + 1),
                    Some(_) => None,
                };
                self.state.ssh.term_history_idx = next_idx;
                self.state.ssh.term_input = next_idx
                    .and_then(|i| self.state.ssh.term_history.get(i).cloned())
                    .unwrap_or_default();
                Task::none()
            }
            Message::SshTermClear => {
                if let Some(ht) = self.state.ssh.active_human_tab_mut() {
                    ht.entries.clear();
                } else {
                    self.state.ssh.term_lines.clear();
                    self.state.ssh.mirrored_ssh_calls.clear();
                }
                Task::none()
            }
            Message::SshOpenWebTerminal => {
                if let Some(client) = self.state.client.as_ref() {
                    let url = format!("{}/", client.base_url);
                    let _ = open_path_in_os(Path::new(&url));
                    return self.notify_toast("已在浏览器中打开完整 Web PTY 终端", false);
                }
                self.notify_toast("本地内核尚未连接", true)
            }
            Message::SshTermRun => {
                let cmd = self.state.ssh.term_input.trim().to_string();
                if cmd.is_empty() || self.state.ssh.term_running {
                    return Task::none();
                }
                if cmd.eq_ignore_ascii_case("exit") || cmd.eq_ignore_ascii_case("logout") {
                    self.state.ssh.term_input.clear();
                    self.state.ssh.term_history_idx = None;
                    if let Some(active_key) = self.state.ssh.active_term_tab.clone() {
                        self.state.ssh.close_term_tab(&active_key);
                    }
                    return self.notify_toast("已退出当前 SSH 会话", false);
                }
                // If user is on an AI read-only tab or no human tab exists, open a human tab for the selected server!
                if self.state.ssh.active_human_tab().is_none() {
                    let Some(sid) = self.state.ssh.selected_id.clone() else {
                        return self.notify_toast("请先选择左侧 SSH 服务器", true);
                    };
                    self.state.ssh.open_human_tab(&sid);
                }
                let Some(srv) = self
                    .state
                    .ssh
                    .active_human_tab()
                    .and_then(|ht| self.state.ssh.servers.iter().find(|s| s.id == ht.server_id))
                    .or_else(|| {
                        self.state
                            .ssh
                            .selected_id
                            .as_deref()
                            .and_then(|id| self.state.ssh.servers.iter().find(|s| s.id == id))
                    })
                    .cloned()
                else {
                    return self.notify_toast("请先选择左侧 SSH 服务器", true);
                };
                self.state.ssh.term_input.clear();
                self.state.ssh.term_history_idx = None;
                if self.state.ssh.term_history.last().map(String::as_str) != Some(cmd.as_str()) {
                    self.state.ssh.term_history.push(cmd.clone());
                }
                let cwd_now_preview = self
                    .state
                    .ssh
                    .active_human_tab()
                    .map(|ht| ht.cwd.clone())
                    .filter(|d| !d.trim().is_empty())
                    .or_else(|| srv.default_dir.clone())
                    .unwrap_or_else(|| "/".to_owned());

                if let Some(intercept) = parse_terminal_editor_intercept(&cmd, &cwd_now_preview) {
                    match intercept {
                        TerminalIntercept::OpenEditor {
                            path,
                            editor_name,
                            is_sudo,
                        } => {
                            let mut note = format!(
                                "✦ 已拦截 `{editor_name}`，直接在内置可视化代码编辑器中打开：{path}\n提示：编辑完成后按 Ctrl+S 即可原子保存回远端服务器（自动保留原有 Unix 权限）。"
                            );
                            if is_sudo {
                                note.push_str("\n注意：SFTP 保存使用当前 SSH 登录用户权限；若该文件仅限 root 可写，请使用 root 账号或命令行写回。");
                            }
                            if let Some(ht) = self.state.ssh.active_human_tab_mut() {
                                ht.history_idx = None;
                                if ht.history.last().map(String::as_str) != Some(cmd.as_str()) {
                                    ht.history.push(cmd.clone());
                                }
                                let seq = ht.entries.len() as i64 + 1;
                                ht.entries.push(SshCommandCard {
                                    seq,
                                    is_ai: false,
                                    tool_name: "editor".into(),
                                    server_id: srv.id.clone(),
                                    host_label: format!("{}@{}", srv.username, srv.host),
                                    cwd: ht.cwd.clone(),
                                    git_branch: ht.git_branch.clone(),
                                    git_dirty: ht.git_dirty,
                                    command: cmd.clone(),
                                    output_ansi: note,
                                    stderr_ansi: String::new(),
                                    running: false,
                                    exit_code: Some(0),
                                    elapsed_ms: Some(0),
                                });
                            }
                            return self.update(Message::SshOpenFileEditor {
                                server_id: srv.id,
                                path,
                                allow_missing: true,
                            });
                        }
                        TerminalIntercept::FullscreenTuiBlocked { cmd_name, hint } => {
                            let err_text = format!(
                                "当前交互终端为非 PTY 命令卡片模式，无法直接运行全屏交互程序 `{cmd_name}`。\n{hint}"
                            );
                            if let Some(ht) = self.state.ssh.active_human_tab_mut() {
                                ht.history_idx = None;
                                if ht.history.last().map(String::as_str) != Some(cmd.as_str()) {
                                    ht.history.push(cmd.clone());
                                }
                                let seq = ht.entries.len() as i64 + 1;
                                ht.entries.push(SshCommandCard {
                                    seq,
                                    is_ai: false,
                                    tool_name: "exec".into(),
                                    server_id: srv.id.clone(),
                                    host_label: format!("{}@{}", srv.username, srv.host),
                                    cwd: ht.cwd.clone(),
                                    git_branch: ht.git_branch.clone(),
                                    git_dirty: ht.git_dirty,
                                    command: cmd.clone(),
                                    output_ansi: String::new(),
                                    stderr_ansi: err_text,
                                    running: false,
                                    exit_code: Some(2),
                                    elapsed_ms: Some(0),
                                });
                            }
                            return Task::none();
                        }
                    }
                }
                let omz_active = self.state.ssh.omz_active;
                let (cwd_for_exec, prev_branch, prev_dirty) =
                    if let Some(ht) = self.state.ssh.active_human_tab_mut() {
                        ht.history_idx = None;
                        if ht.history.last().map(String::as_str) != Some(cmd.as_str()) {
                            ht.history.push(cmd.clone());
                        }
                        ht.running = true;
                        let cwd_cur = ht.cwd.clone();
                        let br = ht.git_branch.clone();
                        let dirty = ht.git_dirty;
                        let seq = ht.entries.len() as i64 + 1;
                        ht.entries.push(SshCommandCard {
                            seq,
                            is_ai: false,
                            tool_name: "exec".into(),
                            server_id: srv.id.clone(),
                            host_label: format!("{}@{}", srv.username, srv.host),
                            cwd: cwd_cur.clone(),
                            git_branch: br.clone(),
                            git_dirty: dirty,
                            command: cmd.clone(),
                            output_ansi: String::new(),
                            stderr_ansi: String::new(),
                            running: true,
                            exit_code: None,
                            elapsed_ms: None,
                        });
                        (cwd_cur, br, dirty)
                    } else {
                        ("~".to_owned(), None, false)
                    };
                let _ = (prev_branch, prev_dirty);
                self.state.ssh.term_lines.push(SshTermLine {
                    kind: SshTermLineKind::Prompt,
                    text: format!("{}@{}:{} $ {}", srv.username, srv.host, cwd_for_exec, cmd),
                });
                self.state.ssh.term_running = true;
                let client_opt = self.state.client.clone();
                let wrapped_cmd = ansi::wrap_omz_remote_command(&cmd, omz_active);
                let cwd_arg = if cwd_for_exec.trim().is_empty() || cwd_for_exec == "~" {
                    srv.default_dir.clone()
                } else {
                    Some(cwd_for_exec)
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if let Some(client) = client_opt {
                                client
                                    .exec_ssh_command(
                                        &srv.id,
                                        &wrapped_cmd,
                                        cwd_arg.as_deref(),
                                        true,
                                    )
                                    .map_err(|e| format!("{e:#}"))
                            } else {
                                run_ssh_oneshot_command(
                                    &srv.host,
                                    srv.port,
                                    &srv.username,
                                    srv.key_path.as_deref(),
                                    &wrapped_cmd,
                                )
                                .map_err(|e| format!("{e:#}"))
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshTermCommandDone,
                )
            }
            Message::SshTermCommandDone(result) => {
                self.state.ssh.term_running = false;
                match result {
                    Ok((code, raw_stdout, raw_stderr)) => {
                        let (clean_stdout, meta) = ansi::extract_omz_state_sentinel(&raw_stdout);
                        let final_code = meta.as_ref().map(|m| m.exit_code).unwrap_or(code);
                        if let Some(ht) = self.state.ssh.active_human_tab_mut() {
                            ht.running = false;
                            ht.last_exit_code = final_code;
                            if let Some(ref m) = meta {
                                if !m.cwd.trim().is_empty() {
                                    ht.cwd = m.cwd.clone();
                                }
                                ht.git_branch = m.git_branch.clone();
                                ht.git_dirty = m.git_dirty;
                            }
                            if let Some(last) = ht.entries.last_mut() {
                                last.running = false;
                                last.exit_code = Some(final_code);
                                last.output_ansi = clean_stdout.clone();
                                last.stderr_ansi = raw_stderr.clone();
                            }
                        }
                        if !clean_stdout.trim().is_empty() {
                            self.state.ssh.term_lines.push(SshTermLine {
                                kind: SshTermLineKind::Output,
                                text: crate::kernel::strip_ansi_escapes(clean_stdout.trim_end()),
                            });
                        }
                        if !raw_stderr.trim().is_empty() {
                            self.state.ssh.term_lines.push(SshTermLine {
                                kind: SshTermLineKind::Error,
                                text: crate::kernel::strip_ansi_escapes(raw_stderr.trim_end()),
                            });
                        }
                        if final_code != 0 {
                            self.state.ssh.term_lines.push(SshTermLine {
                                kind: SshTermLineKind::Info,
                                text: format!("[退出码 {final_code}]"),
                            });
                        }
                    }
                    Err(e) => {
                        if let Some(ht) = self.state.ssh.active_human_tab_mut() {
                            ht.running = false;
                            ht.last_exit_code = 1;
                            if let Some(last) = ht.entries.last_mut() {
                                last.running = false;
                                last.exit_code = Some(1);
                                last.stderr_ansi = format!("执行失败：{e}");
                            }
                        }
                        self.state.ssh.term_lines.push(SshTermLine {
                            kind: SshTermLineKind::Error,
                            text: format!("执行失败：{e}"),
                        });
                    }
                }
                Task::none()
            }
            Message::SshSftpMkdirDraftChanged(v) => {
                self.state.ssh.sftp_mkdir_draft = v;
                Task::none()
            }
            Message::SshSftpMkdirSubmit => {
                let name = self.state.ssh.sftp_mkdir_draft.trim().to_string();
                if name.is_empty() {
                    return Task::none();
                }
                let (Some(client), Some(srv_id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return self.notify_toast("请先选择 SSH 服务器", true);
                };
                let dir_now = if self.state.ssh.sftp_dir.is_empty() {
                    "/".to_string()
                } else {
                    self.state.ssh.sftp_dir.clone()
                };
                let target = join_remote_posix(&dir_now, &name);
                self.state.ssh.sftp_mkdir_draft.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .ssh_sftp_mutate(&srv_id, "mkdir", &target, None)
                                .map(|_| format!("已创建远端目录：{target}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshSftpUploadPick => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                Message::SshSftpUploadFiles,
            ),
            Message::SshSftpUploadFiles(paths) => {
                if paths.is_empty() {
                    return Task::none();
                }
                let (Some(client), Some(srv_id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return self.notify_toast("请先选择 SSH 服务器", true);
                };
                let dir_now = if self.state.ssh.sftp_dir.is_empty() {
                    "/".to_string()
                } else {
                    self.state.ssh.sftp_dir.clone()
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let mut uploaded = 0usize;
                            for p in paths {
                                let clean = strip_verbatim_prefix(&p);
                                let fname = workspace_basename(&clean);
                                let remote = join_remote_posix(&dir_now, &fname);
                                client
                                    .ssh_sftp_upload(&srv_id, &remote, Path::new(&clean))
                                    .map_err(|e| format!("上传 {fname} 失败: {e:#}"))?;
                                uploaded += 1;
                            }
                            Ok(format!("已上传 {uploaded} 个文件到 {dir_now}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshSftpDownload(remote_path) => {
                let (Some(client), Some(srv_id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return self.notify_toast("请先选择 SSH 服务器", true);
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let bytes = client
                                .ssh_sftp_download(&srv_id, &remote_path)
                                .map_err(|e| format!("下载失败: {e:#}"))?;
                            let fname = workspace_basename(&remote_path);
                            let dl_dir = std::env::var_os("USERPROFILE")
                                .or_else(|| std::env::var_os("HOME"))
                                .map(|h| std::path::PathBuf::from(h).join("Downloads"))
                                .filter(|d| d.is_dir())
                                .unwrap_or_else(std::env::temp_dir);
                            let target = dl_dir.join(&fname);
                            std::fs::write(&target, &bytes)
                                .map_err(|e| format!("写入本地文件失败: {e}"))?;
                            Ok(format!("已下载到 {}", strip_verbatim_prefix(&target.to_string_lossy())))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshOpDone(res) => {
                self.state.ssh.server_modal = None;
                match res {
                    Ok(m) => {
                        let mut batch = vec![
                            self.notify_toast(m, false),
                            self.update(Message::LoadSsh),
                        ];
                        if self.state.ssh.tab == Some(SshTab::Sftp) {
                            let dir = if self.state.ssh.sftp_dir.is_empty() {
                                "/".into()
                            } else {
                                self.state.ssh.sftp_dir.clone()
                            };
                            batch.push(self.update(Message::SshSftpList(dir)));
                        }
                        Task::batch(batch)
                    }
                    Err(e) => self.notify_toast(e, true),
                }
            }

            // Office Studio & Skills
            _ => unreachable!("message routed to wrong domain handler"),
        }
    }

    /// Apply React-parity SSH follow-AI actions after mirroring main-chat blocks:
    /// auto-switch to `ActiveDock::Ssh` on newly observed remote `ssh__*` calls,
    /// open & link the companion `CodeChatDock` to the active session, load server
    /// profiles/streams, and sync SFTP directory.
    pub(super) fn apply_ssh_follow_action(
        &mut self,
        task_id: &str,
        ssh_act: SshFollowAction,
    ) -> Vec<Task<Message>> {
        let mut tasks = Vec::new();
        if !self.state.ssh.follow_ai {
            return tasks;
        }
        if let Some(server_id) = ssh_act.auto_open_server_id {
            let tab_key = SshUiState::ai_tab_key(task_id, &server_id);
            self.state.active_dock = ActiveDock::Ssh;
            self.state.active_modal = None;
            self.state.open_row_menu = None;
            self.state.workspace_menu_open = false;
            self.state.model_menu_open = false;
            self.state.perm_menu_open = false;
            self.state.ssh.selected_id = Some(server_id.clone());
            self.state.ssh.active_term_tab = Some(tab_key);

            // Auto-open & link companion CodeChatDock to the triggering main session.
            self.state.code_chat.open = true;
            self.state.code_chat.sessions_open = false;
            if self.state.code_chat.task_id.as_deref() != Some(task_id) {
                self.state.code_chat.reset_history();
            }
            self.state.switch_side_draft(self.state.sidebar_mode, Some(task_id.to_owned()));
            self.state.sync_side_transcript_from_main(task_id, false);

            tasks.push(self.update(Message::LoadSsh));
            if let Some((_, dir)) = ssh_act.follow_sftp_dir {
                tasks.push(self.update(Message::SshSftpList(dir)));
            } else if self.state.ssh.sftp_panel_open {
                let dir = self
                    .state
                    .ssh
                    .servers
                    .iter()
                    .find(|s| s.id == server_id)
                    .and_then(|s| s.default_dir.as_deref())
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                    .unwrap_or(".")
                    .to_owned();
                tasks.push(self.update(Message::SshSftpList(dir)));
            }
            return tasks;
        }
        if ssh_act.changed {
            if let Some((_, dir)) = ssh_act.follow_sftp_dir {
                tasks.push(self.update(Message::SshSftpList(dir)));
            }
            if self.state.active_dock == ActiveDock::Ssh {
                tasks.push(self.update(Message::LoadSsh));
            }
        }
        tasks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_server() -> SshServerItem {
        SshServerItem {
            id: "srv-1".into(),
            name: "prod-node".into(),
            host: "10.0.0.1".into(),
            port: 22,
            username: "root".into(),
            auth_type: "agent".into(),
            key_path: None,
            env_tier: "dev".into(),
            default_dir: Some("~".into()),
            require_approval: false,
            host_key_fingerprint: None,
        }
    }

    #[test]
    fn closing_last_ssh_tab_does_not_auto_reconnect_on_refresh_poll() {
        let mut app = crate::QuickAgentApp::boot_headless(iced::Size::new(1240.0, 760.0), 1.0);
        let srv = sample_server();
        let _ = app.update(Message::SshLoaded(vec![srv.clone()], vec![]));
        assert_eq!(app.state.ssh.human_tabs.len(), 1);
        let tab_key = app.state.ssh.active_term_tab.clone().unwrap();

        let _ = app.update(Message::SshCloseTermTab(tab_key));
        assert!(app.state.ssh.human_tabs.is_empty());
        assert!(app.state.ssh.active_term_tab.is_none());
        assert!(app.state.ssh.user_closed_tabs);

        // Background RefreshTick -> SshLoaded must NOT reopen or reconnect the closed tab!
        let _ = app.update(Message::SshLoaded(vec![srv.clone()], vec![]));
        assert!(app.state.ssh.human_tabs.is_empty());
        assert!(app.state.ssh.active_term_tab.is_none());

        // Explicit user reconnect reopens cleanly
        let _ = app.update(Message::SshNewHumanTab(srv.id));
        assert_eq!(app.state.ssh.human_tabs.len(), 1);
        assert!(!app.state.ssh.user_closed_tabs);
    }

    #[test]
    fn typing_exit_closes_active_ssh_tab_without_reconnect() {
        let mut app = crate::QuickAgentApp::boot_headless(iced::Size::new(1240.0, 760.0), 1.0);
        let srv = sample_server();
        let _ = app.update(Message::SshLoaded(vec![srv], vec![]));
        app.state.ssh.term_input = "exit".into();
        let _ = app.update(Message::SshTermRun);
        assert!(app.state.ssh.human_tabs.is_empty());
        assert!(app.state.ssh.active_term_tab.is_none());
        assert!(app.state.ssh.user_closed_tabs);
    }

    #[test]
    fn startup_monitor_clamp_prevents_window_overflow_on_high_dpi_laptop() {
        let mut app = crate::QuickAgentApp::boot_headless(iced::Size::new(1240.0, 760.0), 1.5);
        // Simulate 1920x1080 laptop at 150% DPI -> logical monitor size is 1280x720
        let _ = app.update(Message::WindowMonitorDetected(Some(iced::Size::new(
            1280.0, 720.0,
        ))));
        assert!(
            app.state.window_width <= 1280.0 - 36.0,
            "width {} overflowed 1280 logical monitor",
            app.state.window_width
        );
        assert!(
            app.state.window_height <= 720.0 - 76.0,
            "height {} overflowed 720 logical monitor",
            app.state.window_height
        );
    }

    #[test]
    fn vim_and_tui_intercept_opens_visual_editor_and_blocks_hanging_tuis() {
        let mut app = crate::QuickAgentApp::boot_headless(iced::Size::new(1240.0, 760.0), 1.0);
        let srv = sample_server();
        let _ = app.update(Message::SshLoaded(vec![srv], vec![]));
        app.state.ssh.human_tabs[0].cwd = "/etc/nginx".into();

        // Relative path `vim nginx.conf` should resolve against cwd and open a visual editor tab.
        app.state.ssh.term_input = "vim nginx.conf".into();
        let _ = app.update(Message::SshTermRun);
        assert_eq!(app.state.ssh.file_tabs.len(), 1);
        assert_eq!(app.state.ssh.file_tabs[0].path, "/etc/nginx/nginx.conf");
        assert_eq!(
            app.state.ssh.active_term_tab.as_deref(),
            Some(app.state.ssh.file_tabs[0].tab_key.as_str())
        );

        // Simulate successful load + user edit marks dirty.
        let tab_key = app.state.ssh.file_tabs[0].tab_key.clone();
        let _ = app.update(Message::SshFileEditorLoaded {
            tab_key: tab_key.clone(),
            result: Ok(SshRemoteFileRead {
                path: "/etc/nginx/nginx.conf".into(),
                text: "worker_processes auto;\n".into(),
                size: 23,
                exists: true,
                permissions: Some(0o644),
            }),
        });
        assert!(!app.state.ssh.file_tabs[0].dirty);
        let _ = app.update(Message::SshFileEditorAction {
            tab_key: tab_key.clone(),
            action: qa_editor_core::CodeEditorAction::InsertText("# edited\n".into()),
        });
        assert!(app.state.ssh.file_tabs[0].dirty);
        assert!(app.state.ssh.file_tabs[0].code.text().starts_with("# edited\n"));

        // `top` without `-b` is intercepted; `top -bn1` is allowed through!
        assert!(matches!(
            parse_terminal_editor_intercept("top", "/root"),
            Some(TerminalIntercept::FullscreenTuiBlocked { .. })
        ));
        assert!(parse_terminal_editor_intercept("top -bn1 | head -n 20", "/root").is_none());
        assert!(matches!(
            parse_terminal_editor_intercept("sudo vi +12 '/var/log/app.conf'", "/root"),
            Some(TerminalIntercept::OpenEditor {
                path,
                is_sudo: true,
                ..
            }) if path == "/var/log/app.conf"
        ));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TerminalIntercept {
    OpenEditor {
        path: String,
        editor_name: String,
        is_sudo: bool,
    },
    FullscreenTuiBlocked {
        cmd_name: String,
        hint: String,
    },
}

fn split_simple_shell_tokens(cmd: &str) -> Option<Vec<String>> {
    // Do not intercept chained/piped/redirected commands.
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = cmd.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => quote = Some(ch),
                '|' | ';' | '&' | '>' | '<' | '`' => return None,
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                }
                _ => cur.push(ch),
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    Some(tokens)
}

fn parse_terminal_editor_intercept(cmd: &str, cwd: &str) -> Option<TerminalIntercept> {
    let tokens = split_simple_shell_tokens(cmd)?;
    if tokens.is_empty() {
        return None;
    }
    let mut idx = 0usize;
    let mut is_sudo = false;
    if tokens[idx] == "sudo" {
        is_sudo = true;
        idx += 1;
        while idx < tokens.len() && tokens[idx].starts_with('-') {
            // Skip sudo flags like -E, -i, -u root
            if matches!(tokens[idx].as_str(), "-u" | "-g") {
                idx += 2;
            } else {
                idx += 1;
            }
        }
    }
    let raw_bin = tokens.get(idx)?.as_str();
    let bin = raw_bin.rsplit('/').next().unwrap_or(raw_bin);
    let args = &tokens[idx + 1..];

    if matches!(
        bin,
        "vim" | "vi" | "nvim" | "nano" | "emacs" | "pico" | "edit" | "code"
    ) {
        let mut target: Option<&str> = None;
        let mut after_dd = false;
        for a in args {
            if !after_dd {
                if a == "--" {
                    after_dd = true;
                    continue;
                }
                if a.starts_with('-') || a.starts_with('+') {
                    continue;
                }
            }
            target = Some(a.as_str());
            break;
        }
        if let Some(raw_path) = target {
            let resolved = if raw_path.starts_with('/') || raw_path.starts_with('~') {
                raw_path.to_owned()
            } else {
                let base = if cwd.trim().is_empty() { "." } else { cwd };
                join_remote_posix(base, raw_path)
            };
            return Some(TerminalIntercept::OpenEditor {
                path: resolved,
                editor_name: bin.to_owned(),
                is_sudo,
            });
        }
        return Some(TerminalIntercept::FullscreenTuiBlocked {
            cmd_name: bin.to_owned(),
            hint: "请指定要编辑的文件名（例如 `vim /etc/nginx/nginx.conf`）以自动用内置代码编辑器打开，或直接点击右侧「SFTP 文件」列表中的文件进行编辑。".into(),
        });
    }

    match bin {
        "top" => {
            let batch_mode = args
                .iter()
                .any(|a| a == "-b" || (a.starts_with('-') && !a.starts_with("--") && a.contains('b')));
            if !batch_mode {
                return Some(TerminalIntercept::FullscreenTuiBlocked {
                    cmd_name: "top".into(),
                    hint: "建议改用非交互快照命令 `top -bn1 | head -n 30`，或点击上方「Web PTY ↗」使用完整交互终端。".into(),
                });
            }
        }
        "htop" | "btop" | "nmtui" | "alsamixer" | "mc" | "tmux" | "screen" => {
            return Some(TerminalIntercept::FullscreenTuiBlocked {
                cmd_name: bin.to_owned(),
                hint: "如需完整全屏 TUI 交互，请点击上方「Web PTY ↗」在完整 PTY 终端中操作。".into(),
            });
        }
        "less" | "more" => {
            let target = args.iter().find(|a| !a.starts_with('-') && !a.starts_with('+'));
            if let Some(raw_path) = target {
                let resolved = if raw_path.starts_with('/') || raw_path.starts_with('~') {
                    raw_path.to_owned()
                } else {
                    let base = if cwd.trim().is_empty() { "." } else { cwd };
                    join_remote_posix(base, raw_path)
                };
                return Some(TerminalIntercept::OpenEditor {
                    path: resolved,
                    editor_name: bin.to_owned(),
                    is_sudo,
                });
            }
            return Some(TerminalIntercept::FullscreenTuiBlocked {
                cmd_name: bin.to_owned(),
                hint: "请改用 `cat` / `head -n 100` / `tail -n 100`，或直接输入 `vim <文件名>` 用内置编辑器打开查看。".into(),
            });
        }
        "watch" => {
            return Some(TerminalIntercept::FullscreenTuiBlocked {
                cmd_name: "watch".into(),
                hint: "请直接运行目标命令单次查看，或点击上方「Web PTY ↗」打开完整 PTY 终端。".into(),
            });
        }
        "man" => {
            return Some(TerminalIntercept::FullscreenTuiBlocked {
                cmd_name: "man".into(),
                hint: "请改用 `PAGER=cat man <命令>` 或 `<命令> --help` 查看帮助文档。".into(),
            });
        }
        _ => {}
    }

    None
}
