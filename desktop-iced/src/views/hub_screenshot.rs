//! Phase 3 Hub overlays:
//! - Interactive Screen Capture & Image Annotation Studio (`Canvas` crop + Rect/Ellipse/Arrow/Pen/Mosaic)
//! - Offscreen 2x DPI Chat Long-Screenshot Preview Modal (privacy mask & watermark toggles, copy/save/send)

use crate::{
    app::{Hub, LongShotPreview, ScreenshotSession},
    icons::{UiIcon, ui_icon},
    kernel::hub_screenshot::{AnnotStroke, AnnotTool},
    state::{HubAction as A, Message},
    theme::*,
    views::{
        bold_font,
        hub::{hairline_h, paper_shadow_style},
        semibold_font, ui_font,
    },
};
use iced::{
    Alignment, Color, ContentFit, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::{
        button,
        canvas::{self, Canvas, Frame, Geometry, Path, Stroke},
        column, container, image, opaque, row, scrollable, space, stack, text,
    },
};

const ANNOT_COLORS: &[[u8; 4]] = &[
    [232, 72, 60, 255],  // Coral Red
    [29, 158, 117, 255], // Brand Emerald
    [234, 152, 24, 255], // Warm Amber
    [24, 38, 31, 255],   // Deep Ink
];

/// Compute the aspect-fit rectangle of an image `(img_w, img_h)` inside `bounds`.
fn fit_rect(bounds: Size, img_w: u32, img_h: u32) -> Rectangle {
    let iw = img_w.max(1) as f32;
    let ih = img_h.max(1) as f32;
    let scale = (bounds.width / iw).min(bounds.height / ih).min(1.0);
    let dw = iw * scale;
    let dh = ih * scale;
    Rectangle {
        x: (bounds.width - dw) * 0.5,
        y: (bounds.height - dh) * 0.5,
        width: dw,
        height: dh,
    }
}

struct ShotCanvas<'a> {
    sess: &'a ScreenshotSession,
}

impl<'a> canvas::Program<Message> for ShotCanvas<'a> {
    type State = bool;

    fn update(
        &self,
        dragging: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let fit = fit_rect(bounds.size(), self.sess.screen.width, self.sess.screen.height);
        let to_norm = |pt: Point| -> (f32, f32) {
            let nx = ((pt.x - fit.x) / fit.width.max(1.0)).clamp(0.0, 1.0);
            let ny = ((pt.y - fit.y) / fit.height.max(1.0)).clamp(0.0, 1.0);
            (nx, ny)
        };
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pt = cursor.position_in(bounds)?;
                if fit.contains(pt) {
                    *dragging = true;
                    let (nx, ny) = to_norm(pt);
                    return Some(
                        canvas::Action::publish(Message::Hub(A::ShotPointerDown(nx, ny)))
                            .and_capture(),
                    );
                }
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if *dragging => {
                if let Some(pt) = cursor.position_in(bounds) {
                    let (nx, ny) = to_norm(pt);
                    return Some(
                        canvas::Action::publish(Message::Hub(A::ShotPointerMove(nx, ny)))
                            .and_capture(),
                    );
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if *dragging =>
            {
                *dragging = false;
                let pt = cursor.position_in(bounds).unwrap_or(Point::new(fit.x, fit.y));
                let (nx, ny) = to_norm(pt);
                return Some(
                    canvas::Action::publish(Message::Hub(A::ShotPointerUp(nx, ny))).and_capture(),
                );
            }
            _ => {}
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let fit = fit_rect(bounds.size(), self.sess.screen.width, self.sess.screen.height);

        let draw_stroke = |frame: &mut Frame, st: &AnnotStroke| {
            if st.points.is_empty() {
                return;
            }
            let to_pt = |(nx, ny): (f32, f32)| {
                Point::new(fit.x + nx * fit.width, fit.y + ny * fit.height)
            };
            let color = Color::from_rgba8(st.color[0], st.color[1], st.color[2], st.color[3] as f32 / 255.0);
            let sw = (st.width_px * (fit.width / self.sess.screen.width.max(1) as f32)).max(2.0);
            let stroke = Stroke::default().with_color(color).with_width(sw);

            match st.tool {
                AnnotTool::Rect => {
                    let a = to_pt(st.points[0]);
                    let b = to_pt(*st.points.last().unwrap());
                    let tl = Point::new(a.x.min(b.x), a.y.min(b.y));
                    let sz = Size::new((a.x - b.x).abs().max(1.0), (a.y - b.y).abs().max(1.0));
                    frame.stroke(&Path::rectangle(tl, sz), stroke);
                }
                AnnotTool::Ellipse => {
                    let a = to_pt(st.points[0]);
                    let b = to_pt(*st.points.last().unwrap());
                    let center = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                    let rx = ((a.x - b.x).abs() * 0.5).max(1.0);
                    let ry = ((a.y - b.y).abs() * 0.5).max(1.0);
                    let path = Path::new(|builder| {
                        let steps = 36;
                        for i in 0..=steps {
                            let theta = (i as f32 / steps as f32) * std::f32::consts::TAU;
                            let p = Point::new(center.x + rx * theta.cos(), center.y + ry * theta.sin());
                            if i == 0 {
                                builder.move_to(p);
                            } else {
                                builder.line_to(p);
                            }
                        }
                        builder.close();
                    });
                    frame.stroke(&path, stroke);
                }
                AnnotTool::Arrow => {
                    let a = to_pt(st.points[0]);
                    let b = to_pt(*st.points.last().unwrap());
                    frame.stroke(&Path::line(a, b), stroke);
                    let dx = b.x - a.x;
                    let dy = b.y - a.y;
                    let len = (dx * dx + dy * dy).sqrt();
                    if len > 4.0 {
                        let ux = dx / len;
                        let uy = dy / len;
                        let hl = (sw * 4.2).clamp(10.0, 22.0);
                        let hw = hl * 0.55;
                        let bx = b.x - ux * hl;
                        let by = b.y - uy * hl;
                        let head = Path::new(|builder| {
                            builder.move_to(b);
                            builder.line_to(Point::new(bx - uy * hw, by + ux * hw));
                            builder.line_to(Point::new(bx + uy * hw, by - ux * hw));
                            builder.close();
                        });
                        frame.fill(&head, color);
                    }
                }
                AnnotTool::Pen => {
                    let path = Path::new(|builder| {
                        builder.move_to(to_pt(st.points[0]));
                        for &pt in st.points.iter().skip(1) {
                            builder.line_to(to_pt(pt));
                        }
                    });
                    frame.stroke(&path, stroke);
                }
                AnnotTool::Mosaic => {
                    let mosaic_col = Color::from_rgba(0.18, 0.22, 0.20, 0.65);
                    let r = (sw * 3.0).clamp(10.0, 24.0);
                    for &pt in &st.points {
                        let c = to_pt(pt);
                        frame.fill_rectangle(
                            Point::new(c.x - r * 0.5, c.y - r * 0.5),
                            Size::new(r, r),
                            mosaic_col,
                        );
                    }
                }
                AnnotTool::Select => {}
            }
        };

        for st in &self.sess.strokes {
            draw_stroke(&mut frame, st);
        }
        if let Some(st) = &self.sess.active_stroke {
            draw_stroke(&mut frame, st);
        }

        // Draw dimmed outer mask + emerald selection box when a crop rectangle is active.
        if let Some(crop) = self.sess.crop {
            let n = crop.normalized();
            let cx0 = fit.x + n.x0 * fit.width;
            let cy0 = fit.y + n.y0 * fit.height;
            let cx1 = fit.x + n.x1 * fit.width;
            let cy1 = fit.y + n.y1 * fit.height;
            let mask = Color::from_rgba(0.0, 0.0, 0.0, 0.45);
            // Top / bottom / left / right dim bands inside fit rect
            frame.fill_rectangle(
                Point::new(fit.x, fit.y),
                Size::new(fit.width, (cy0 - fit.y).max(0.0)),
                mask,
            );
            frame.fill_rectangle(
                Point::new(fit.x, cy1),
                Size::new(fit.width, (fit.y + fit.height - cy1).max(0.0)),
                mask,
            );
            frame.fill_rectangle(
                Point::new(fit.x, cy0),
                Size::new((cx0 - fit.x).max(0.0), (cy1 - cy0).max(0.0)),
                mask,
            );
            frame.fill_rectangle(
                Point::new(cx1, cy0),
                Size::new((fit.x + fit.width - cx1).max(0.0), (cy1 - cy0).max(0.0)),
                mask,
            );
            frame.stroke(
                &Path::rectangle(
                    Point::new(cx0, cy0),
                    Size::new((cx1 - cx0).max(1.0), (cy1 - cy0).max(1.0)),
                ),
                Stroke::default()
                    .with_color(Color::from_rgb8(0x1D, 0x9E, 0x75))
                    .with_width(2.0),
            );
        }

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let fit = fit_rect(bounds.size(), self.sess.screen.width, self.sess.screen.height);
        if cursor.position_in(bounds).is_some_and(|p| fit.contains(p)) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }
}

pub(crate) fn view_screenshot_overlay(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if !h.open {
        return None;
    }
    if let Some(sess) = &h.screenshot {
        return Some(view_annotation_studio(sess, p));
    }
    if let Some(ls) = &h.longshot {
        return Some(view_longshot_modal(ls, p));
    }
    None
}

fn tool_pill<'a>(
    label: &'static str,
    code: u8,
    active: bool,
    p: Palette,
) -> Element<'a, Message> {
    let (bg, hover, fg) = if active {
        (rgba(p.brand), rgba(p.brand_deep), p.brand_ink)
    } else {
        (p.bg_tint_solid, p.brand_mist, rgba(p.ink_2))
    };
    button(
        text(label)
            .size(11.6)
            .font(if active { semibold_font() } else { ui_font() })
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([5, 10])
    .style(flat_button(bg, hover, fg, 7.0.into()))
    .on_press(Message::Hub(A::ShotSetTool(code)))
    .into()
}

fn view_annotation_studio<'a>(sess: &'a ScreenshotSession, p: Palette) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let scrim = Color::from_rgba(0.03, 0.06, 0.09, if dark { 0.72 } else { 0.36 });

    let (_, _, cw, ch) = sess
        .crop
        .map(|r| r.to_pixels(sess.screen.width, sess.screen.height))
        .unwrap_or((0, 0, sess.screen.width, sess.screen.height));

    let mut swatches = row![].spacing(5).align_y(Alignment::Center);
    for &c in ANNOT_COLORS {
        let selected = sess.color == c;
        let col = Color::from_rgba8(c[0], c[1], c[2], 1.0);
        swatches = swatches.push(
            button(space())
                .width(Length::Fixed(if selected { 20.0 } else { 16.0 }))
                .height(Length::Fixed(if selected { 20.0 } else { 16.0 }))
                .style(flat_button(col, col, col, 999.0.into()))
                .on_press(Message::Hub(A::ShotSetColor(c))),
        );
    }

    let top_bar = row![
        text("截图标注")
            .size(14.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        tool_pill("框选", 0, sess.tool == AnnotTool::Select, p),
        tool_pill("矩形", 1, sess.tool == AnnotTool::Rect, p),
        tool_pill("椭圆", 2, sess.tool == AnnotTool::Ellipse, p),
        tool_pill("箭头", 3, sess.tool == AnnotTool::Arrow, p),
        tool_pill("画笔", 4, sess.tool == AnnotTool::Pen, p),
        tool_pill("马赛克", 5, sess.tool == AnnotTool::Mosaic, p),
        swatches,
        space::horizontal(),
        text(format!("{cw} × {ch} px"))
            .size(11.2)
            .color(ink3),
        button(
            text("全图")
                .size(11.4)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([4, 8])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
        .on_press(Message::Hub(A::ShotResetCrop)),
        button(
            text(format!("撤销 ({})", sess.strokes.len()))
                .size(11.4)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([4, 8])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
        .on_press_maybe((!sess.strokes.is_empty()).then_some(Message::Hub(A::ShotUndo))),
        button(ui_icon(UiIcon::Close, 14.0, ink3))
            .padding([4, 7])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
            .on_press(Message::Hub(A::ShotClose)),
    ]
    .spacing(7)
    .align_y(Alignment::Center);

    let canvas_area = container(
        stack![
            container(
                image(sess.handle.clone())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::Contain),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center(Length::Fill),
            Canvas::new(ShotCanvas { sess })
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| flat_surface(Color::from_rgb8(0x10, 0x15, 0x13), 10.0.into()));

    let footer = row![
        text("拖拽框选区域或切换工具添加箭头、红框与马赛克")
            .size(11.5)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        space::horizontal(),
        button(
            text("取消")
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([6, 12])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 8.0.into()))
        .on_press(Message::Hub(A::ShotClose)),
        button(
            text("复制")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([6, 12])
        .style(flat_button(p.bg_tint_solid, p.brand_mist, ink1, 8.0.into()))
        .on_press(Message::Hub(A::ShotExport(1))),
        button(
            text("另存为")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([6, 12])
        .style(flat_button(p.bg_tint_solid, p.brand_mist, ink1, 8.0.into()))
        .on_press(Message::Hub(A::ShotExport(2))),
        button(
            text("完成并发送到聊天")
                .size(12.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([6, 16])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press(Message::Hub(A::ShotExport(0))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let card = opaque(
        container(
            column![
                container(top_bar).padding([10, 16]),
                hairline_h(p),
                container(canvas_area)
                    .padding([10, 16])
                    .width(Length::Fill)
                    .height(Length::Fill),
                hairline_h(p),
                container(footer).padding([10, 16]),
            ]
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| paper_shadow_style(p, 14.0, 10.0, 32.0)),
    );

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(18)
        .style(move |_| flat_surface(scrim, 0.0.into()))
        .into()
}

fn view_longshot_modal<'a>(ls: &'a LongShotPreview, p: Palette) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.25;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let scrim = Color::from_rgba(0.03, 0.06, 0.09, if dark { 0.66 } else { 0.30 });

    let toggle_btn = |label: &'static str, on: bool, event: A| {
        let (bg, hover, fg) = if on {
            (p.brand_mist, p.brand_soft, brand_deep)
        } else {
            (p.bg_tint_solid, p.brand_mist, ink3)
        };
        button(
            text(if on {
                format!("✓ {label}")
            } else {
                label.to_owned()
            })
            .size(11.6)
            .font(if on { semibold_font() } else { ui_font() })
            .shaping(text::Shaping::Advanced)
            .color(fg),
        )
        .padding([5, 10])
        .style(flat_button(bg, hover, fg, 7.0.into()))
        .on_press(Message::Hub(event))
    };

    let header = row![
        text("聊天长截图预览")
            .size(14.8)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        toggle_btn("隐私打码（隐藏昵称/头像）", ls.privacy_mask, A::LongShotTogglePrivacy),
        toggle_btn("底部水印", ls.show_watermark, A::LongShotToggleWatermark),
        space::horizontal(),
        text(if ls.rendering {
            "正在 2x 离屏合成…".into()
        } else {
            format!("{} × {} px", ls.width, ls.height)
        })
        .size(11.2)
        .color(ink3),
        button(ui_icon(UiIcon::Close, 14.0, ink3))
            .padding([4, 7])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 6.0.into()))
            .on_press(Message::Hub(A::LongShotClose)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let preview_body: Element<'a, Message> = if let Some(handle) = &ls.handle {
        let disp_w = 560.0_f32;
        let disp_h = if ls.width > 0 {
            (ls.height as f32 / ls.width as f32) * disp_w
        } else {
            420.0
        };
        scrollable(
            container(
                image(handle.clone())
                    .width(Length::Fixed(disp_w))
                    .height(Length::Fixed(disp_h))
                    .content_fit(ContentFit::Contain),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .padding([12, 8]),
        )
        .height(Length::Fill)
        .into()
    } else {
        container(
            text("正在离屏渲染 2x DPI 高清聊天长图…")
                .size(13.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center(Length::Fill)
        .into()
    };

    let ready = !ls.rendering && ls.png_path.is_some();
    let footer = row![
        space::horizontal(),
        button(
            text("关闭")
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([6, 12])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink3, 8.0.into()))
        .on_press(Message::Hub(A::LongShotClose)),
        button(
            text("复制到剪贴板")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([6, 12])
        .style(flat_button(p.bg_tint_solid, p.brand_mist, ink1, 8.0.into()))
        .on_press_maybe(ready.then_some(Message::Hub(A::LongShotExport(1)))),
        button(
            text("另存为 PNG")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([6, 12])
        .style(flat_button(p.bg_tint_solid, p.brand_mist, ink1, 8.0.into()))
        .on_press_maybe(ready.then_some(Message::Hub(A::LongShotExport(2)))),
        button(
            text("发送到当前聊天")
                .size(12.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([6, 16])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe(ready.then_some(Message::Hub(A::LongShotExport(0)))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let card = opaque(
        container(
            column![
                container(header).padding([12, 18]),
                hairline_h(p),
                container(preview_body)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into())),
                hairline_h(p),
                container(footer).padding([10, 18]),
            ]
            .height(Length::Fill),
        )
        .max_width(720.0)
        .max_height(720.0)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| paper_shadow_style(p, 16.0, 10.0, 32.0)),
    );

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(24)
        .center(Length::Fill)
        .style(move |_| flat_surface(scrim, 0.0.into()))
        .into()
}
