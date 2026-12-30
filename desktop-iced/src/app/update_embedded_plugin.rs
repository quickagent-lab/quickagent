//! Elm-architecture update handler for `ActiveDock::EmbeddedPlugin` (`iced-embed-v1`).
//! Manages the offscreen plugin child process (`qa_iced_embed::EmbedHost`), forwards
//! input/theme/resize events, and synchronizes live plugin context to QuickAgent's side AI chat.

use super::*;
use crate::state::EmbeddedPluginMessage as EM;
use qa_iced_embed::{EmbedHost, HostEvent, PluginControl};
use std::path::Path;

impl QuickAgentApp {
    fn embedded_theme_name(&self) -> String {
        match self.state.tone {
            PaperTone::PureWhite => "pure_white",
            PaperTone::WarmCotton => "warm_paper",
            PaperTone::FlatInk => "dark",
        }
        .to_owned()
    }

    pub(super) fn sync_embedded_plugin_theme(&mut self) {
        let name = self.embedded_theme_name();
        if self.state.embedded_plugin.last_theme != name {
            self.state.embedded_plugin.last_theme = name.clone();
            if let Some(host) = &self.embedded_host {
                let _ = host.send(&HostEvent::Theme { name });
            }
        }
        let target_scale = self.state.scale_factor.clamp(1.0, 3.0);
        let (vw, vh) = self.state.embedded_plugin.viewport;
        if vw >= 200.0
            && vh >= 200.0
            && (self.state.embedded_plugin.frame_scale - target_scale).abs() > 0.02
            && let Some(host) = &self.embedded_host
        {
            self.state.embedded_plugin.frame_scale = target_scale;
            let _ = host.send(&HostEvent::Resize {
                width: vw,
                height: vh,
                scale: target_scale,
            });
        }
    }

    pub(super) fn stop_embedded_plugin_host(&mut self) {
        if let Some(host) = self.embedded_host.take() {
            host.shutdown();
        }
        self.state.embedded_plugin.clear_runtime();
    }

    pub(super) fn update_embedded_plugin(&mut self, msg: EM) -> Task<Message> {
        match msg {
            EM::Open { owner, page, title } => {
                // If the exact same embedded plugin is already running, just switch to its dock.
                if self.embedded_host.is_some()
                    && self.state.embedded_plugin.owner == owner
                    && self.state.embedded_plugin.page == page
                    && self.state.embedded_plugin.running
                {
                    self.state.active_dock = ActiveDock::EmbeddedPlugin;
                    self.sync_embedded_plugin_theme();
                    return Task::none();
                }

                self.stop_embedded_plugin_host();
                self.state.embedded_plugin.owner = owner.clone();
                self.state.embedded_plugin.page = page.clone();
                self.state.embedded_plugin.title = title.clone();
                self.state.embedded_plugin.loading = true;
                self.state.embedded_plugin.error = None;
                self.state.embedded_plugin.last_theme = self.embedded_theme_name();
                self.state.active_dock = ActiveDock::EmbeddedPlugin;
                // Automatically reveal QuickAgent's right-side AI companion so embedded plugins
                // inherit QuickAgent's full AI sidebar seamlessly.
                self.state.code_chat.open = true;

                let Some(client) = self.state.client.clone() else {
                    self.state.embedded_plugin.loading = false;
                    self.state.embedded_plugin.error = Some("本地内核尚未连接，请稍后重试".into());
                    return Task::none();
                };
                let owner_req = owner.clone();
                let page_req = page.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .resolve_plugin_native_ui(&owner_req, Some(&page_req))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    move |result| {
                        Message::EmbeddedPlugin(EM::Resolved {
                            owner,
                            page,
                            title,
                            result,
                        })
                    },
                )
            }
            EM::Resolved {
                owner,
                page,
                title,
                result,
            } => {
                // Ignore stale resolution if user switched or closed.
                if self.state.embedded_plugin.owner != owner
                    || self.state.embedded_plugin.page != page
                {
                    return Task::none();
                }
                match result {
                    Ok(spec) => {
                        let (vw, vh) = self.state.embedded_plugin.viewport;
                        let init_w = if vw >= 200.0 {
                            vw
                        } else {
                            (self.state.window_width - 48.0 - 380.0).max(520.0)
                        };
                        let init_h = if vh >= 200.0 {
                            vh
                        } else {
                            (self.state.window_height - 48.0).max(420.0)
                        };
                        let ws = self.state.active_workspace();
                        let init = HostEvent::Init {
                            width: init_w,
                            height: init_h,
                            scale: self.state.scale_factor.clamp(1.0, 3.0),
                            theme: self.embedded_theme_name(),
                            kernel_url: Some(spec.kernel_url.clone()),
                            workspace: (!ws.trim().is_empty()).then_some(ws),
                            file: None,
                        };
                        let extra_args = vec![
                            "--kernel-url".to_owned(),
                            spec.kernel_url,
                            "--plugin-id".to_owned(),
                            owner,
                        ];
                        match EmbedHost::spawn(
                            Path::new(&spec.program),
                            Path::new(&spec.package_root),
                            &extra_args,
                            init,
                        ) {
                            Ok(host) => {
                                self.embedded_host = Some(host);
                                self.state.embedded_plugin.running = true;
                                self.state.embedded_plugin.title = title;
                                self.state.embedded_plugin.error = None;
                            }
                            Err(err) => {
                                self.state.embedded_plugin.loading = false;
                                self.state.embedded_plugin.error =
                                    Some(format!("启动嵌入式进程失败：{err:#}"));
                            }
                        }
                    }
                    Err(err) => {
                        self.state.embedded_plugin.loading = false;
                        self.state.embedded_plugin.error = Some(err);
                    }
                }
                Task::none()
            }
            EM::Poll => {
                self.sync_embedded_plugin_theme();
                let (frame, controls, status) = {
                    let Some(host) = self.embedded_host.as_ref() else {
                        return Task::none();
                    };
                    (
                        host.take_latest_frame(self.state.embedded_plugin.frame_seq),
                        host.drain_controls(),
                        host.status(),
                    )
                };
                if let Some(frame) = frame {
                    self.state.embedded_plugin.set_frame_rgba(
                        frame.seq,
                        frame.width,
                        frame.height,
                        frame.scale,
                        frame.cursor as u8,
                        frame.needs_tick,
                        &frame.rgba,
                    );
                }
                let mut tasks = Vec::new();
                for ctrl in controls {
                    match ctrl {
                        PluginControl::Ready { title } => {
                            if !title.trim().is_empty() {
                                self.state.embedded_plugin.title = title;
                            }
                        }
                        PluginControl::Context {
                            badge,
                            title,
                            summary,
                        } => {
                            self.state.embedded_plugin.context_badge = Some(badge);
                            self.state.embedded_plugin.context_title = Some(title);
                            self.state.embedded_plugin.context_summary = Some(summary);
                        }
                        PluginControl::ClipboardCopy { text } => {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(text);
                            }
                            tasks.push(self.notify_toast("已复制到剪贴板", false));
                        }
                        PluginControl::Toast { message, is_error } => {
                            tasks.push(self.notify_toast(message, is_error));
                        }
                        PluginControl::OpenUrl { url } => {
                            let _ = open_path_in_os(Path::new(&url));
                        }
                    }
                }
                if !status.alive && self.state.embedded_plugin.running {
                    self.state.embedded_plugin.running = false;
                    self.state.embedded_plugin.loading = false;
                    let tail = status.stderr_tail.join("\n");
                    let err_msg = status
                        .exit_error
                        .unwrap_or_else(|| "嵌入式插件进程已退出".into());
                    self.state.embedded_plugin.error = Some(if tail.is_empty() {
                        err_msg
                    } else {
                        format!("{err_msg}\n{tail}")
                    });
                    self.embedded_host = None;
                }
                Task::batch(tasks)
            }
            EM::ViewportResized(w, h) => {
                self.state.embedded_plugin.viewport = (w, h);
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::Resize {
                        width: w,
                        height: h,
                        scale: self.state.scale_factor.clamp(1.0, 3.0),
                    });
                }
                Task::none()
            }
            EM::PointerMove(x, y) => {
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::PointerMove { x, y });
                }
                Task::none()
            }
            EM::PointerDown { button, x, y } => {
                self.state.embedded_plugin.focused = true;
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::PointerDown { button, x, y });
                }
                Task::none()
            }
            EM::PointerUp { button, x, y } => {
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::PointerUp { button, x, y });
                }
                Task::none()
            }
            EM::PointerLeave => {
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::PointerLeave);
                }
                Task::none()
            }
            EM::Scroll { dx, dy } => {
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::Scroll { dx, dy });
                }
                Task::none()
            }
            EM::KeyDown {
                key,
                text,
                shift,
                ctrl,
                alt,
                logo,
            } => {
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::KeyDown {
                        key,
                        text,
                        shift,
                        ctrl,
                        alt,
                        logo,
                    });
                }
                Task::none()
            }
            EM::KeyUp {
                key,
                shift,
                ctrl,
                alt,
                logo,
            } => {
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::KeyUp {
                        key,
                        shift,
                        ctrl,
                        alt,
                        logo,
                    });
                }
                Task::none()
            }
            EM::TextInput(text) => {
                if let Some(host) = &self.embedded_host {
                    let _ = host.send(&HostEvent::TextInput { text });
                }
                Task::none()
            }
            EM::Blur => {
                self.state.embedded_plugin.focused = false;
                Task::none()
            }
            EM::Reload => {
                let owner = self.state.embedded_plugin.owner.clone();
                let page = self.state.embedded_plugin.page.clone();
                let title = self.state.embedded_plugin.title.clone();
                self.stop_embedded_plugin_host();
                self.update_embedded_plugin(EM::Open { owner, page, title })
            }
            EM::PopOut => {
                let owner = self.state.embedded_plugin.owner.clone();
                let page = self.state.embedded_plugin.page.clone();
                self.stop_embedded_plugin_host();
                self.state.active_dock = ActiveDock::Plugins;
                self.update(Message::OpenPluginNativeUi {
                    owner,
                    page,
                    file: None,
                })
            }
            EM::Close => {
                self.stop_embedded_plugin_host();
                self.state.active_dock = ActiveDock::Plugins;
                Task::none()
            }
        }
    }
}
