//! Plugin-side offscreen Iced 0.14 runtime for `iced-embed-v1` (`--embed-stdio`).
//! Drives any `EmbeddedApp` via `iced::advanced::renderer::Headless` (`wgpu` GPU with
//! automatic `tiny-skia` CPU fallback), reads `HostEvent` NDJSON lines from `stdin`,
//! and streams binary `QAEM` RGBA frames + `PluginControl` packets to `stdout`.

use crate::protocol::{
    EmbeddedCursor, EmbeddedFrame, HostEvent, PluginControl, write_control_packet,
    write_frame_packet,
};
use anyhow::{Result, anyhow};
use iced::advanced::renderer::Headless as _;
use iced::keyboard::{self, Key, Location, Modifiers, key::Named};
use iced::mouse;
use iced::{Color, Element, Event, Font, Pixels, Point, Size, Task, Theme};
use iced_runtime::Action;
use iced_runtime::futures::futures::StreamExt as _;
use iced_runtime::user_interface::{self, UserInterface};
use std::io::{BufRead, BufReader, BufWriter};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering},
};
use std::time::{Duration, Instant};

/// Thread-safe handle allowing the plugin to send control packets (`Context`, `Toast`,
/// `ClipboardCopy`) back to QuickAgent from anywhere inside `update()`.
#[derive(Clone)]
pub struct HostBridge {
    out: Arc<Mutex<BufWriter<std::io::Stdout>>>,
    seq: Arc<AtomicU32>,
}

impl HostBridge {
    pub fn send_control(&self, ctrl: PluginControl) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut w) = self.out.lock() {
            let _ = write_control_packet(&mut *w, seq, &ctrl);
        }
    }

    pub fn send_context(
        &self,
        badge: impl Into<String>,
        title: impl Into<String>,
        summary: impl Into<String>,
    ) {
        self.send_control(PluginControl::Context {
            badge: badge.into(),
            title: title.into(),
            summary: summary.into(),
        });
    }

    pub fn send_toast(&self, message: impl Into<String>, is_error: bool) {
        self.send_control(PluginControl::Toast {
            message: message.into(),
            is_error,
        });
    }

    pub fn copy_clipboard(&self, text: impl Into<String>) {
        self.send_control(PluginControl::ClipboardCopy { text: text.into() });
    }
}

pub struct InitContext {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub theme: String,
    pub kernel_url: Option<String>,
    pub workspace: Option<String>,
    pub file: Option<String>,
}

/// Implement this tiny trait on any Iced 0.14 app to embed it natively inside QuickAgent.
pub trait EmbeddedApp: Sized + 'static {
    type Message: Send + 'static;

    fn title(&self) -> String;
    fn default_font(&self) -> Font {
        Font::DEFAULT
    }
    fn background_color(&self) -> Color;
    fn text_color(&self) -> Color;
    fn theme(&self) -> Theme;
    /// Return `true` when the UI has active animations or live polling that needs periodic ticks.
    fn needs_tick(&self) -> bool {
        false
    }
    /// Called on periodic ticks (~15 Hz when `needs_tick()` is true, or ~2 Hz background sync).
    fn on_tick(&mut self, _bridge: &HostBridge) -> Task<Self::Message> {
        Task::none()
    }
    fn on_theme_change(&mut self, _theme_name: &str) {}
    fn update(&mut self, msg: Self::Message, bridge: &HostBridge) -> Task<Self::Message>;
    fn view(&self) -> Element<'_, Self::Message>;
}

struct BridgeClipboard {
    bridge: HostBridge,
    last_paste: String,
}

impl iced_runtime::core::Clipboard for BridgeClipboard {
    fn read(&self, _kind: iced_runtime::core::clipboard::Kind) -> Option<String> {
        (!self.last_paste.is_empty()).then(|| self.last_paste.clone())
    }

    fn write(&mut self, _kind: iced_runtime::core::clipboard::Kind, contents: String) {
        self.last_paste = contents.clone();
        self.bridge.copy_clipboard(contents);
    }
}

fn map_cursor(interaction: mouse::Interaction) -> EmbeddedCursor {
    match interaction {
        mouse::Interaction::Pointer => EmbeddedCursor::Pointer,
        mouse::Interaction::Text => EmbeddedCursor::Text,
        mouse::Interaction::Grab => EmbeddedCursor::Grab,
        mouse::Interaction::Grabbing => EmbeddedCursor::Grabbing,
        mouse::Interaction::Crosshair => EmbeddedCursor::Crosshair,
        mouse::Interaction::ResizingHorizontally => EmbeddedCursor::ResizingHorizontal,
        mouse::Interaction::ResizingVertically => EmbeddedCursor::ResizingVertical,
        mouse::Interaction::NotAllowed => EmbeddedCursor::NotAllowed,
        _ => EmbeddedCursor::Idle,
    }
}

fn parse_mouse_button(raw: &str) -> mouse::Button {
    match raw {
        "right" => mouse::Button::Right,
        "middle" => mouse::Button::Middle,
        _ => mouse::Button::Left,
    }
}

fn parse_key(raw: &str) -> Key {
    match raw {
        "Enter" => Key::Named(Named::Enter),
        "Backspace" => Key::Named(Named::Backspace),
        "Delete" => Key::Named(Named::Delete),
        "Tab" => Key::Named(Named::Tab),
        "Escape" => Key::Named(Named::Escape),
        "Space" | " " => Key::Named(Named::Space),
        "ArrowLeft" => Key::Named(Named::ArrowLeft),
        "ArrowRight" => Key::Named(Named::ArrowRight),
        "ArrowUp" => Key::Named(Named::ArrowUp),
        "ArrowDown" => Key::Named(Named::ArrowDown),
        "Home" => Key::Named(Named::Home),
        "End" => Key::Named(Named::End),
        "PageUp" => Key::Named(Named::PageUp),
        "PageDown" => Key::Named(Named::PageDown),
        other => Key::Character(other.into()),
    }
}

fn build_modifiers(shift: bool, ctrl: bool, alt: bool, logo: bool) -> Modifiers {
    let mut m = Modifiers::empty();
    if shift {
        m |= Modifiers::SHIFT;
    }
    if ctrl {
        m |= Modifiers::CTRL;
    }
    if alt {
        m |= Modifiers::ALT;
    }
    if logo {
        m |= Modifiers::LOGO;
    }
    m
}

/// Entrypoint for `--embed-stdio` mode: runs an offscreen Iced loop until `Shutdown` or EOF.
pub fn run_embedded<A, F>(boot: F) -> Result<()>
where
    A: EmbeddedApp,
    F: FnOnce(InitContext, &HostBridge) -> (A, Task<A::Message>),
{
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(run_embedded_async(boot))
}

async fn run_embedded_async<A, F>(boot: F) -> Result<()>
where
    A: EmbeddedApp,
    F: FnOnce(InitContext, &HostBridge) -> (A, Task<A::Message>),
{
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<HostEvent>();
    std::thread::Builder::new()
        .name("qa-embed-stdin".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            let reader = BufReader::new(stdin.lock());
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(ev) = serde_json::from_str::<HostEvent>(trimmed) {
                    let is_shutdown = matches!(ev, HostEvent::Shutdown);
                    let _ = tx.send(ev);
                    if is_shutdown {
                        break;
                    }
                }
            }
        })?;

    // Wait for Init (or fall back to sane defaults if host sends another event first).
    let init = match rx.recv().await {
        Some(HostEvent::Init {
            width,
            height,
            scale,
            theme,
            kernel_url,
            workspace,
            file,
        }) => InitContext {
            width: width.max(320.0),
            height: height.max(240.0),
            scale: scale.clamp(0.75, 3.0),
            theme,
            kernel_url,
            workspace,
            file,
        },
        Some(HostEvent::Shutdown) | None => return Ok(()),
        Some(_) => InitContext {
            width: 960.0,
            height: 680.0,
            scale: 1.0,
            theme: "pure_white".into(),
            kernel_url: None,
            workspace: None,
            file: None,
        },
    };

    let out = Arc::new(Mutex::new(BufWriter::with_capacity(
        512 * 1024,
        std::io::stdout(),
    )));
    let seq = Arc::new(AtomicU32::new(0));
    let bridge = HostBridge {
        out: Arc::clone(&out),
        seq: Arc::clone(&seq),
    };

    let mut size = Size::new(init.width, init.height);
    let mut scale = init.scale;
    let (mut app, init_task) = boot(init, &bridge);
    let default_font = app.default_font();

    let mut renderer = iced::Renderer::new(default_font, Pixels(15.0), None)
        .await
        .ok_or_else(|| anyhow!("failed to initialize offscreen iced renderer"))?;

    bridge.send_control(PluginControl::Ready { title: app.title() });

    let mut ui_cache = Some(user_interface::Cache::new());
    let mut cursor = mouse::Cursor::Unavailable;
    let mut clipboard = BridgeClipboard {
        bridge: bridge.clone(),
        last_paste: String::new(),
    };
    let (msg_tx, mut msg_rx) = tokio::sync::mpsc::unbounded_channel::<A::Message>();

    pump_task_async(init_task, &msg_tx);

    // Initial two-pass render so embedded images upload to the GPU atlas on frame 1.
    render_and_send(
        &app,
        &mut renderer,
        &mut ui_cache,
        size,
        scale,
        cursor,
        &mut clipboard,
        &out,
        &seq,
        true,
    )?;

    let mut dirty = false;
    let mut last_tick = Instant::now();
    let mut frame_timer = tokio::time::interval(Duration::from_millis(33));
    frame_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            maybe_ev = rx.recv() => {
                let Some(ev) = maybe_ev else { break; };
                let mut iced_events = Vec::new();
                let mut should_exit = false;

                // Drain any queued host events together to coalesce rapid mouse moves/resizes.
                let mut batch = vec![ev];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }

                for item in batch {
                    match item {
                        HostEvent::Shutdown => {
                            should_exit = true;
                            break;
                        }
                        HostEvent::Init { width, height, scale: s, theme, .. } => {
                            size = Size::new(width.max(320.0), height.max(240.0));
                            scale = s.clamp(0.75, 3.0);
                            app.on_theme_change(&theme);
                            iced_events.push(Event::Window(iced::window::Event::Resized(size)));
                            dirty = true;
                        }
                        HostEvent::Resize { width, height, scale: s } => {
                            let nw = width.max(320.0);
                            let nh = height.max(240.0);
                            let ns = s.clamp(0.75, 3.0);
                            if (nw - size.width).abs() > 0.5
                                || (nh - size.height).abs() > 0.5
                                || (ns - scale).abs() > 0.01
                            {
                                size = Size::new(nw, nh);
                                scale = ns;
                                iced_events.push(Event::Window(iced::window::Event::Resized(size)));
                                dirty = true;
                            }
                        }
                        HostEvent::Theme { name } => {
                            app.on_theme_change(&name);
                            dirty = true;
                        }
                        HostEvent::PointerMove { x, y } => {
                            let pos = Point::new(x, y);
                            cursor = mouse::Cursor::Available(pos);
                            iced_events.push(Event::Mouse(mouse::Event::CursorMoved { position: pos }));
                            dirty = true;
                        }
                        HostEvent::PointerDown { button, x, y } => {
                            let pos = Point::new(x, y);
                            cursor = mouse::Cursor::Available(pos);
                            iced_events.push(Event::Mouse(mouse::Event::CursorMoved { position: pos }));
                            iced_events.push(Event::Mouse(mouse::Event::ButtonPressed(parse_mouse_button(&button))));
                            dirty = true;
                        }
                        HostEvent::PointerUp { button, x, y } => {
                            let pos = Point::new(x, y);
                            cursor = mouse::Cursor::Available(pos);
                            iced_events.push(Event::Mouse(mouse::Event::CursorMoved { position: pos }));
                            iced_events.push(Event::Mouse(mouse::Event::ButtonReleased(parse_mouse_button(&button))));
                            dirty = true;
                        }
                        HostEvent::PointerLeave => {
                            cursor = mouse::Cursor::Unavailable;
                            iced_events.push(Event::Mouse(mouse::Event::CursorLeft));
                            dirty = true;
                        }
                        HostEvent::Scroll { dx, dy } => {
                            iced_events.push(Event::Mouse(mouse::Event::WheelScrolled {
                                delta: mouse::ScrollDelta::Pixels { x: dx, y: dy },
                            }));
                            dirty = true;
                        }
                        HostEvent::KeyDown { key, text, shift, ctrl, alt, logo } => {
                            let mods = build_modifiers(shift, ctrl, alt, logo);
                            let parsed = parse_key(&key);
                            let txt = text.map(Into::into).or_else(|| match &parsed {
                                Key::Character(c) if !ctrl && !alt && !logo => Some(c.clone()),
                                Key::Named(Named::Space) if !ctrl && !alt && !logo => Some(" ".into()),
                                _ => None,
                            });
                            iced_events.push(Event::Keyboard(keyboard::Event::ModifiersChanged(mods)));
                            iced_events.push(Event::Keyboard(keyboard::Event::KeyPressed {
                                key: parsed.clone(),
                                modified_key: parsed,
                                physical_key: keyboard::key::Physical::Unidentified(
                                    keyboard::key::NativeCode::Unidentified,
                                ),
                                location: Location::Standard,
                                modifiers: mods,
                                text: txt,
                                repeat: false,
                            }));
                            dirty = true;
                        }
                        HostEvent::KeyUp { key, shift, ctrl, alt, logo } => {
                            let mods = build_modifiers(shift, ctrl, alt, logo);
                            let parsed = parse_key(&key);
                            iced_events.push(Event::Keyboard(keyboard::Event::ModifiersChanged(mods)));
                            iced_events.push(Event::Keyboard(keyboard::Event::KeyReleased {
                                key: parsed.clone(),
                                modified_key: parsed,
                                physical_key: keyboard::key::Physical::Unidentified(
                                    keyboard::key::NativeCode::Unidentified,
                                ),
                                location: Location::Standard,
                                modifiers: mods,
                            }));
                            dirty = true;
                        }
                        HostEvent::TextInput { text } => {
                            for ch in text.chars() {
                                let s: iced::advanced::graphics::core::SmolStr = ch.to_string().into();
                                iced_events.push(Event::Keyboard(keyboard::Event::KeyPressed {
                                    key: Key::Character(s.clone()),
                                    modified_key: Key::Character(s.clone()),
                                    physical_key: keyboard::key::Physical::Unidentified(
                                        keyboard::key::NativeCode::Unidentified,
                                    ),
                                    location: Location::Standard,
                                    modifiers: Modifiers::empty(),
                                    text: Some(s),
                                    repeat: false,
                                }));
                            }
                            dirty = true;
                        }
                        HostEvent::ClipboardPaste { text } => {
                            clipboard.last_paste = text.clone();
                            for ch in text.chars() {
                                let s: iced::advanced::graphics::core::SmolStr = ch.to_string().into();
                                iced_events.push(Event::Keyboard(keyboard::Event::KeyPressed {
                                    key: Key::Character(s.clone()),
                                    modified_key: Key::Character(s.clone()),
                                    physical_key: keyboard::key::Physical::Unidentified(
                                        keyboard::key::NativeCode::Unidentified,
                                    ),
                                    location: Location::Standard,
                                    modifiers: Modifiers::empty(),
                                    text: Some(s),
                                    repeat: false,
                                }));
                            }
                            dirty = true;
                        }
                        HostEvent::Tick => {
                            let t = app.on_tick(&bridge);
                            pump_task_async(t, &msg_tx);
                            dirty = true;
                        }
                    }
                }
                if should_exit {
                    break;
                }
                if !iced_events.is_empty() {
                    let cache = ui_cache.take().unwrap_or_else(user_interface::Cache::new);
                    let mut ui = UserInterface::build(app.view(), size, cache, &mut renderer);
                    let mut messages = Vec::new();
                    let _ = ui.update(&iced_events, cursor, &mut renderer, &mut clipboard, &mut messages);
                    ui_cache = Some(ui.into_cache());
                    for msg in messages {
                        let t = app.update(msg, &bridge);
                        pump_task_async(t, &msg_tx);
                    }
                }
            }
            maybe_msg = msg_rx.recv() => {
                if let Some(msg) = maybe_msg {
                    let t = app.update(msg, &bridge);
                    pump_task_async(t, &msg_tx);
                    while let Ok(more) = msg_rx.try_recv() {
                        let t2 = app.update(more, &bridge);
                        pump_task_async(t2, &msg_tx);
                    }
                    dirty = true;
                }
            }
            _ = frame_timer.tick() => {
                let tick_interval = if app.needs_tick() {
                    Duration::from_millis(250)
                } else {
                    Duration::from_millis(1200)
                };
                if last_tick.elapsed() >= tick_interval {
                    last_tick = Instant::now();
                    let t = app.on_tick(&bridge);
                    pump_task_async(t, &msg_tx);
                    if app.needs_tick() {
                        dirty = true;
                    }
                }
                if dirty {
                    dirty = false;
                    render_and_send(
                        &app,
                        &mut renderer,
                        &mut ui_cache,
                        size,
                        scale,
                        cursor,
                        &mut clipboard,
                        &out,
                        &seq,
                        false,
                    )?;
                }
            }
        }
    }

    Ok(())
}

fn pump_task_async<M: Send + 'static>(
    task: Task<M>,
    msg_tx: &tokio::sync::mpsc::UnboundedSender<M>,
) {
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return;
    };
    let tx = msg_tx.clone();
    tokio::spawn(async move {
        while let Some(action) = stream.next().await {
            if let Action::Output(msg) = action {
                let _ = tx.send(msg);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_and_send<A: EmbeddedApp>(
    app: &A,
    renderer: &mut iced::Renderer,
    ui_cache: &mut Option<user_interface::Cache>,
    size: Size,
    scale: f32,
    cursor: mouse::Cursor,
    clipboard: &mut BridgeClipboard,
    out: &Arc<Mutex<BufWriter<std::io::Stdout>>>,
    seq: &Arc<AtomicU32>,
    warmup_pass: bool,
) -> Result<()> {
    let theme = app.theme();
    let bg = app.background_color();
    let fg = app.text_color();
    let phys_w = (size.width * scale).round().max(1.0) as u32;
    let phys_h = (size.height * scale).round().max(1.0) as u32;

    let passes = if warmup_pass { 2 } else { 1 };
    let mut cursor_interaction = mouse::Interaction::None;
    for pass in 0..passes {
        let cache = ui_cache.take().unwrap_or_else(user_interface::Cache::new);
        let mut ui = UserInterface::build(app.view(), size, cache, renderer);
        let mut ignored = Vec::new();
        let (state, _) = ui.update(&[], cursor, renderer, clipboard, &mut ignored);
        if let user_interface::State::Updated {
            mouse_interaction, ..
        } = state
        {
            cursor_interaction = mouse_interaction;
        }
        ui.draw(
            renderer,
            &theme,
            &iced::advanced::renderer::Style { text_color: fg },
            cursor,
        );
        *ui_cache = Some(ui.into_cache());
        if warmup_pass && pass == 0 {
            let _ = renderer.screenshot(Size::new(phys_w.min(64), phys_h.min(64)), scale, bg);
        }
    }

    let rgba = renderer.screenshot(Size::new(phys_w, phys_h), scale, bg);
    let next_seq = seq.fetch_add(1, Ordering::Relaxed) + 1;
    let frame = EmbeddedFrame {
        seq: next_seq,
        width: phys_w,
        height: phys_h,
        scale,
        cursor: map_cursor(cursor_interaction),
        needs_tick: app.needs_tick(),
        rgba,
    };
    if let Ok(mut w) = out.lock() {
        write_frame_packet(&mut *w, &frame)?;
    }
    Ok(())
}
