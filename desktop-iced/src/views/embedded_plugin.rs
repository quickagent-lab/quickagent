//! Generic zero-window embedded native Iced plugin view (`iced-embed-v1`).
//! Renders any external plugin implementing `--embed-stdio` directly inside QuickAgent's
//! workspace canvas, sharing QuickAgent's Pure-Paper chrome and right-side AI chat panel.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{ActiveDock, AppRuntime, EmbeddedPluginMessage as EM, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{bold_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::advanced::image as adv_image;
use iced::advanced::layout;
use iced::advanced::renderer as adv_renderer;
use iced::advanced::widget::{self, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget};
use iced::keyboard::{self, Key, key::Named};
use iced::mouse;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Color, Element, Event, Length, Padding, Rectangle, Renderer, Size, Theme};

pub fn view_embedded_plugin<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ep = &app.embedded_plugin;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let title = if ep.title.trim().is_empty() {
        ep.owner.as_str()
    } else {
        ep.title.as_str()
    };

    let status_dot_color = if ep.error.is_some() {
        coral
    } else if ep.running && !ep.loading {
        brand
    } else {
        rgba(p.ink_4)
    };
    let status_label = if ep.error.is_some() {
        "连接异常"
    } else if ep.loading {
        "正在启动…"
    } else if ep.running {
        "已内置运行"
    } else {
        "已停止"
    };

    let top_bar = container(
        row![
            button(
                row![
                    text("←")
                        .size(13.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("插件中心")
                        .size(12.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 9])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 8.0.into()))
            .on_press(Message::SelectDock(ActiveDock::Plugins)),
            row![
                leaf_dot(7.0, status_dot_color),
                text(title)
                    .size(14.0)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(status_label)
                    .size(11.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if ep.running && !ep.loading {
                        brand_deep
                    } else {
                        ink3
                    }),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            space::horizontal(),
            button(
                text("重载")
                    .size(11.8)
                    .font(ui_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 10])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 8.0.into()))
            .on_press(Message::EmbeddedPlugin(EM::Reload)),
            button(
                text("独立窗口 ↗")
                    .size(11.8)
                    .font(ui_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 10])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 8.0.into()))
            .on_press(Message::EmbeddedPlugin(EM::PopOut)),
            button(
                container(ui_icon(UiIcon::Close, 14.0, ink3))
                    .width(Length::Fixed(24.0))
                    .height(Length::Fixed(24.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .padding(0)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 8.0.into()))
            .on_press(Message::EmbeddedPlugin(EM::Close)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(46.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 14]))
    .align_y(Alignment::Center)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    let hairline = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.12), 0.0.into()));

    let body: Element<'a, Message> = if let Some(err) = ep.error.as_deref() {
        container(
            column![
                text("嵌入式插件启动失败")
                    .size(15.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
                text(err)
                    .size(12.5)
                    .line_height(1.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                row![
                    button(
                        text("重试加载")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.brand_ink),
                    )
                    .padding([7, 14])
                    .style(flat_button(brand, brand_deep, p.brand_ink, 9.0.into()))
                    .on_press(Message::EmbeddedPlugin(EM::Reload)),
                    button(
                        text("改用独立窗口打开")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([7, 14])
                    .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 9.0.into()))
                    .on_press(Message::EmbeddedPlugin(EM::PopOut)),
                ]
                .spacing(10),
            ]
            .spacing(12)
            .max_width(520.0)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
    } else if ep.frame_strips.is_empty() {
        let placeholder = Element::new(EmbeddedViewport {
            strips: &ep.frame_strips,
            frame_size: ep.frame_size,
            cursor: ep.cursor,
            focused: ep.focused,
            bg: p.bg_paper,
        });
        iced::widget::stack![
            placeholder,
            container(
                row![
                    leaf_dot(8.0, brand),
                    text(format!("正在加载内置工作台「{title}」…"))
                        .size(13.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        Element::new(EmbeddedViewport {
            strips: &ep.frame_strips,
            frame_size: ep.frame_size,
            cursor: ep.cursor,
            focused: ep.focused,
            bg: p.bg_paper,
        })
    };

    column![top_bar, hairline, body]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[derive(Default)]
struct ViewportWidgetState {
    last_size: (f32, f32),
    last_cursor: Option<(f32, f32)>,
    hovered: bool,
}

struct EmbeddedViewport<'a> {
    strips: &'a [(iced::widget::image::Handle, u32)],
    frame_size: (u32, u32),
    cursor: u8,
    focused: bool,
    bg: Color,
}

fn cursor_from_u8(v: u8) -> mouse::Interaction {
    match v {
        1 => mouse::Interaction::Pointer,
        2 => mouse::Interaction::Text,
        3 => mouse::Interaction::Grab,
        4 => mouse::Interaction::Grabbing,
        5 => mouse::Interaction::Crosshair,
        6 => mouse::Interaction::ResizingHorizontally,
        7 => mouse::Interaction::ResizingVertically,
        8 => mouse::Interaction::NotAllowed,
        _ => mouse::Interaction::None,
    }
}

fn encode_key(key: &Key) -> String {
    match key {
        Key::Named(Named::Enter) => "Enter".into(),
        Key::Named(Named::Backspace) => "Backspace".into(),
        Key::Named(Named::Delete) => "Delete".into(),
        Key::Named(Named::Tab) => "Tab".into(),
        Key::Named(Named::Escape) => "Escape".into(),
        Key::Named(Named::Space) => "Space".into(),
        Key::Named(Named::ArrowLeft) => "ArrowLeft".into(),
        Key::Named(Named::ArrowRight) => "ArrowRight".into(),
        Key::Named(Named::ArrowUp) => "ArrowUp".into(),
        Key::Named(Named::ArrowDown) => "ArrowDown".into(),
        Key::Named(Named::Home) => "Home".into(),
        Key::Named(Named::End) => "End".into(),
        Key::Named(Named::PageUp) => "PageUp".into(),
        Key::Named(Named::PageDown) => "PageDown".into(),
        Key::Character(c) => c.to_string(),
        _ => String::new(),
    }
}

fn mouse_btn_name(btn: mouse::Button) -> &'static str {
    match btn {
        mouse::Button::Right => "right",
        mouse::Button::Middle => "middle",
        _ => "left",
    }
}

impl Widget<Message, Theme, Renderer> for EmbeddedViewport<'_> {
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<ViewportWidgetState>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(ViewportWidgetState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let st = tree.state.downcast_mut::<ViewportWidgetState>();
        let bounds = layout.bounds();
        if bounds.width >= 64.0
            && bounds.height >= 64.0
            && ((bounds.width - st.last_size.0).abs() > 1.5
                || (bounds.height - st.last_size.1).abs() > 1.5)
        {
            st.last_size = (bounds.width, bounds.height);
            shell.publish(Message::EmbeddedPlugin(EM::ViewportResized(
                bounds.width,
                bounds.height,
            )));
        }

        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if bounds.contains(*position) {
                    st.hovered = true;
                    let lx = position.x - bounds.x;
                    let ly = position.y - bounds.y;
                    let moved_enough = st
                        .last_cursor
                        .is_none_or(|(px, py)| (px - lx).abs() > 1.5 || (py - ly).abs() > 1.5);
                    if moved_enough {
                        st.last_cursor = Some((lx, ly));
                        shell.publish(Message::EmbeddedPlugin(EM::PointerMove(lx, ly)));
                    }
                } else if st.hovered {
                    st.hovered = false;
                    st.last_cursor = None;
                    shell.publish(Message::EmbeddedPlugin(EM::PointerLeave));
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(btn)) => {
                if let Some(pos) = cursor.position_in(bounds) {
                    st.hovered = true;
                    st.last_cursor = Some((pos.x, pos.y));
                    shell.publish(Message::EmbeddedPlugin(EM::PointerDown {
                        button: mouse_btn_name(*btn).into(),
                        x: pos.x,
                        y: pos.y,
                    }));
                    shell.capture_event();
                } else if self.focused {
                    shell.publish(Message::EmbeddedPlugin(EM::Blur));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(btn)) => {
                if let Some(pos) = cursor.position_in(bounds) {
                    shell.publish(Message::EmbeddedPlugin(EM::PointerUp {
                        button: mouse_btn_name(*btn).into(),
                        x: pos.x,
                        y: pos.y,
                    }));
                    shell.capture_event();
                } else if self.focused {
                    let (lx, ly) = st.last_cursor.unwrap_or((0.0, 0.0));
                    shell.publish(Message::EmbeddedPlugin(EM::PointerUp {
                        button: mouse_btn_name(*btn).into(),
                        x: lx,
                        y: ly,
                    }));
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.is_over(bounds) {
                    let (dx, dy) = match *delta {
                        mouse::ScrollDelta::Lines { x, y } => (x * 36.0, y * 36.0),
                        mouse::ScrollDelta::Pixels { x, y } => (x, y),
                    };
                    shell.publish(Message::EmbeddedPlugin(EM::Scroll { dx, dy }));
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) if self.focused => {
                // Handle Ctrl+V / Cmd+V directly via host clipboard.
                if (modifiers.control() || modifiers.logo())
                    && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("v"))
                {
                    if let Some(clip) = clipboard.read(iced::advanced::clipboard::Kind::Standard)
                        && !clip.is_empty()
                    {
                        shell.publish(Message::EmbeddedPlugin(EM::TextInput(clip)));
                    }
                    shell.capture_event();
                    return;
                }
                let encoded = encode_key(key);
                if !encoded.is_empty() || text.is_some() {
                    shell.publish(Message::EmbeddedPlugin(EM::KeyDown {
                        key: encoded,
                        text: text.as_ref().map(|t| t.to_string()),
                        shift: modifiers.shift(),
                        ctrl: modifiers.control(),
                        alt: modifiers.alt(),
                        logo: modifiers.logo(),
                    }));
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::KeyReleased { key, modifiers, .. })
                if self.focused =>
            {
                let encoded = encode_key(key);
                if !encoded.is_empty() {
                    shell.publish(Message::EmbeddedPlugin(EM::KeyUp {
                        key: encoded,
                        shift: modifiers.shift(),
                        ctrl: modifiers.control(),
                        alt: modifiers.alt(),
                        logo: modifiers.logo(),
                    }));
                    shell.capture_event();
                }
            }
            Event::InputMethod(iced::advanced::input_method::Event::Commit(txt))
                if self.focused =>
            {
                if !txt.is_empty() {
                    shell.publish(Message::EmbeddedPlugin(EM::TextInput(txt.clone())));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            cursor_from_u8(self.cursor)
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &adv_renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        adv_renderer::Renderer::fill_quad(
            renderer,
            adv_renderer::Quad {
                bounds,
                ..adv_renderer::Quad::default()
            },
            self.bg,
        );

        let (fw, fh) = self.frame_size;
        if self.strips.is_empty() || fw == 0 || fh == 0 {
            return;
        }

        let total_h = fh as f32;
        let mut y_acc = 0.0f32;
        for (handle, strip_h) in self.strips {
            let frac_y = y_acc / total_h;
            let frac_h = (*strip_h as f32) / total_h;
            let rect = Rectangle {
                x: bounds.x,
                y: bounds.y + frac_y * bounds.height,
                width: bounds.width,
                height: (frac_h * bounds.height).ceil(),
            };
            adv_image::Renderer::draw_image(
                renderer,
                adv_image::Image::new(handle.clone())
                    .filter_method(iced::widget::image::FilterMethod::Linear),
                rect,
                *viewport,
            );
            y_acc += *strip_h as f32;
        }
    }
}
