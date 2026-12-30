//! Offscreen 2x DPI Pure-Paper chat long-screenshot synthesizer for QuickAgent Hub Phase 3.
//! Uses `tiny-skia` + `qa_iced_core::font_engine::PptFontEngine` (Mac-2x CJK/Latin rasterizer)
//! for razor-sharp seamless PNG export with zero scrollbar artifacts and optional privacy masking.

use cosmic_text::Weight;
use qa_iced_core::font_engine::{PptFontEngine, RasterizedText, TextRenderConfig};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use tiny_skia::{Color as SkColor, FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};

const LOGICAL_WIDTH: f32 = 720.0;
const SCALE: f32 = 2.0;
const MAX_MESSAGES: usize = 80;
const MAX_PHYSICAL_HEIGHT: u32 = 16_000;

#[derive(Debug, Clone)]
pub struct LongShotMessage {
    pub sender: String,
    pub own: bool,
    pub time_str: String,
    pub kind: String,
    pub text: String,
    pub reply_snippet: Option<String>,
    pub image_path: Option<PathBuf>,
    pub sticker_bytes: Option<&'static [u8]>,
}

#[derive(Debug, Clone)]
pub struct LongShotRequest {
    pub room_name: String,
    pub subtitle: String,
    pub messages: Vec<LongShotMessage>,
    pub dark: bool,
    pub privacy_mask: bool,
    pub show_watermark: bool,
}

#[derive(Debug, Clone)]
pub struct LongShotResult {
    pub png_path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn font_engine() -> &'static Mutex<PptFontEngine> {
    static ENGINE: OnceLock<Mutex<PptFontEngine>> = OnceLock::new();
    ENGINE.get_or_init(|| Mutex::new(PptFontEngine::new()))
}

fn text_cfg() -> TextRenderConfig {
    TextRenderConfig {
        device_scale: SCALE,
        oversample: 2.0,
        disable_hinting: true,
        alpha_gamma: 1.0,
        downsample: qa_iced_core::font_engine::DownsampleMode::CpuSupersample,
        split_cjk_latin: true,
    }
}

fn fill_rounded_rect(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: [u8; 4],
) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(SkColor::from_rgba8(color[0], color[1], color[2], color[3]));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn fill_circle(pm: &mut Pixmap, cx: f32, cy: f32, radius: f32, color: [u8; 4]) {
    if let Some(rect) = Rect::from_xywh(cx - radius, cy - radius, radius * 2.0, radius * 2.0)
        && let Some(path) = PathBuilder::from_oval(rect)
    {
        let mut paint = Paint::default();
        paint.set_color(SkColor::from_rgba8(color[0], color[1], color[2], color[3]));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

/// Alpha-blend straight RGBA8 bitmap onto premultiplied `tiny_skia::Pixmap` at physical `(dx, dy)`.
fn blit_straight_rgba(pm: &mut Pixmap, src: &[u8], sw: u32, sh: u32, dx: i32, dy: i32) {
    let pw = pm.width() as i32;
    let ph = pm.height() as i32;
    let dst = pm.data_mut();
    for sy in 0..sh as i32 {
        let ty = dy + sy;
        if ty < 0 || ty >= ph {
            continue;
        }
        for sx in 0..sw as i32 {
            let tx = dx + sx;
            if tx < 0 || tx >= pw {
                continue;
            }
            let si = ((sy as u32 * sw + sx as u32) * 4) as usize;
            let sa = src[si + 3] as f32 / 255.0;
            if sa <= 0.001 {
                continue;
            }
            let di = ((ty as u32 * pw as u32 + tx as u32) * 4) as usize;
            let inv = 1.0 - sa;
            let sr = src[si] as f32 * sa;
            let sg = src[si + 1] as f32 * sa;
            let sb = src[si + 2] as f32 * sa;
            dst[di] = (sr + dst[di] as f32 * inv).min(255.0) as u8;
            dst[di + 1] = (sg + dst[di + 1] as f32 * inv).min(255.0) as u8;
            dst[di + 2] = (sb + dst[di + 2] as f32 * inv).min(255.0) as u8;
            dst[di + 3] = (sa * 255.0 + dst[di + 3] as f32 * inv).min(255.0) as u8;
        }
    }
}

fn blit_text(pm: &mut Pixmap, rt: &RasterizedText, logical_x: f32, logical_y: f32) {
    blit_straight_rgba(
        pm,
        &rt.pixels,
        rt.pixel_width,
        rt.pixel_height,
        (logical_x * SCALE).round() as i32,
        (logical_y * SCALE).round() as i32,
    );
}

struct MeasuredRow {
    own: bool,
    avatar_char: String,
    avatar_color: [u8; 4],
    meta_rt: RasterizedText,
    reply_rt: Option<RasterizedText>,
    body_rt: Option<RasterizedText>,
    media_rgba: Option<(Vec<u8>, u32, u32)>,
    bubble_w: f32,
    bubble_h: f32,
    row_h: f32,
}

fn mask_sender_name(
    raw: &str,
    own: bool,
    privacy_mask: bool,
    alias_map: &mut HashMap<String, String>,
) -> String {
    if !privacy_mask {
        return raw.to_owned();
    }
    if own {
        return "我".into();
    }
    if let Some(existing) = alias_map.get(raw) {
        return existing.clone();
    }
    let idx = alias_map.len();
    let letter = char::from_u32('A' as u32 + (idx as u32 % 26)).unwrap_or('X');
    let masked = format!("同事 {letter}");
    alias_map.insert(raw.to_owned(), masked.clone());
    masked
}

fn load_scaled_media(
    msg: &LongShotMessage,
    max_w_phys: u32,
    max_h_phys: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    let img = if let Some(bytes) = msg.sticker_bytes {
        image::load_from_memory(bytes).ok()?
    } else if let Some(path) = &msg.image_path {
        image::open(path).ok()?
    } else {
        return None;
    };
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    let scale = (max_w_phys as f32 / iw as f32)
        .min(max_h_phys as f32 / ih as f32)
        .min(1.0);
    let tw = ((iw as f32 * scale).round() as u32).max(1);
    let th = ((ih as f32 * scale).round() as u32).max(1);
    let resized = img
        .resize_exact(tw, th, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    Some((resized.into_raw(), tw, th))
}

/// Synthesize a crisp 2x DPI PNG chat long-screenshot offscreen.
pub fn synthesize_chat_longshot(req: LongShotRequest) -> Result<LongShotResult, String> {
    if req.messages.is_empty() {
        return Err("没有可生成长截图的消息".into());
    }

    let bg = if req.dark { [22, 27, 25, 255] } else { [255, 255, 255, 255] };
    let header_bg = if req.dark { [28, 35, 32, 255] } else { [248, 251, 249, 255] };
    let hairline = if req.dark { [48, 58, 54, 255] } else { [228, 235, 231, 255] };
    let ink1 = if req.dark { [238, 244, 240, 255] } else { [24, 38, 31, 255] };
    let ink2 = if req.dark { [176, 192, 184, 255] } else { [82, 102, 93, 255] };
    let ink3 = if req.dark { [124, 140, 132, 255] } else { [132, 149, 140, 255] };
    let brand = [29, 158, 117, 255];
    let bubble_own = if req.dark { [28, 58, 48, 255] } else { [232, 246, 239, 255] };
    let bubble_other = if req.dark { [34, 42, 38, 255] } else { [245, 248, 246, 255] };
    let quote_bg = if req.dark { [44, 54, 50, 255] } else { [236, 242, 239, 255] };

    let cfg = text_cfg();
    let mut eng = font_engine()
        .lock()
        .map_err(|_| "字体引擎忙，请重试".to_owned())?;

    let room_title = if req.privacy_mask {
        "QuickAgent Hub 聊天记录".to_owned()
    } else {
        req.room_name.clone()
    };
    let title_rt = eng.rasterize_text(&room_title, 17.0, 24.0, LOGICAL_WIDTH - 64.0, ink1, Weight::BOLD, false, cfg);
    let sub_rt = eng.rasterize_text(&req.subtitle, 11.5, 16.0, LOGICAL_WIDTH - 64.0, ink3, Weight::NORMAL, false, cfg);

    let header_h = 20.0 + title_rt.logical_height + 4.0 + sub_rt.logical_height + 16.0;
    let footer_h = if req.show_watermark { 42.0 } else { 20.0 };

    let mut alias_map = HashMap::new();
    let mut rows: Vec<MeasuredRow> = Vec::new();
    let mut total_logical_h = header_h + 18.0;
    let max_bubble_content_w = 480.0;

    let avatar_palette: &[[u8; 4]] = &[
        [29, 158, 117, 255],
        [52, 130, 198, 255],
        [214, 128, 56, 255],
        [142, 102, 196, 255],
        [204, 88, 102, 255],
    ];

    for msg in req.messages.iter().take(MAX_MESSAGES) {
        let sender = mask_sender_name(&msg.sender, msg.own, req.privacy_mask, &mut alias_map);
        let avatar_char = if req.privacy_mask {
            if msg.own { "我".into() } else { "●".into() }
        } else {
            sender
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "U".into())
        };
        let color_idx = sender
            .bytes()
            .fold(0usize, |acc, b| acc.wrapping_add(b as usize))
            % avatar_palette.len();
        let avatar_color = if req.privacy_mask {
            if msg.own { brand } else { [130, 146, 138, 255] }
        } else {
            avatar_palette[color_idx]
        };

        let meta_str = if msg.time_str.is_empty() {
            sender.clone()
        } else {
            format!("{sender}  {}", msg.time_str)
        };
        let meta_rt = eng.rasterize_text(&meta_str, 11.2, 15.0, max_bubble_content_w, ink3, Weight::SEMIBOLD, false, cfg);

        let reply_rt = msg.reply_snippet.as_deref().map(|snip| {
            eng.rasterize_text(snip, 11.0, 15.0, max_bubble_content_w - 20.0, ink2, Weight::NORMAL, false, cfg)
        });

        let media_rgba = if msg.sticker_bytes.is_some() {
            load_scaled_media(msg, (96.0 * SCALE) as u32, (96.0 * SCALE) as u32)
        } else if msg.image_path.is_some() {
            load_scaled_media(msg, (340.0 * SCALE) as u32, (240.0 * SCALE) as u32)
        } else {
            None
        };

        let body_rt = if media_rgba.is_none() {
            let txt = if msg.text.trim().is_empty() {
                format!("[{}]", msg.kind)
            } else {
                msg.text.clone()
            };
            Some(eng.rasterize_text(
                &txt,
                13.5,
                21.0,
                max_bubble_content_w,
                ink1,
                Weight::NORMAL,
                false,
                cfg,
            ))
        } else {
            None
        };

        let pad_x = 14.0;
        let pad_y = 10.0;
        let mut content_w: f32 = 40.0;
        let mut content_h: f32 = 0.0;

        if let Some(rrt) = &reply_rt {
            content_w = content_w.max(rrt.logical_width + 18.0);
            content_h += rrt.logical_height + 12.0 + 6.0;
        }
        if let Some((_, mw, mh)) = &media_rgba {
            let lw = *mw as f32 / SCALE;
            let lh = *mh as f32 / SCALE;
            content_w = content_w.max(lw);
            content_h += lh;
        } else if let Some(brt) = &body_rt {
            content_w = content_w.max(brt.logical_width);
            content_h += brt.logical_height;
        }

        let bubble_w = (content_w + pad_x * 2.0).min(max_bubble_content_w + pad_x * 2.0);
        let bubble_h = content_h + pad_y * 2.0;
        let row_h = meta_rt.logical_height + 4.0 + bubble_h.max(34.0) + 16.0;

        if ((total_logical_h + row_h + footer_h) * SCALE) as u32 > MAX_PHYSICAL_HEIGHT {
            break;
        }
        total_logical_h += row_h;
        rows.push(MeasuredRow {
            own: msg.own,
            avatar_char,
            avatar_color,
            meta_rt,
            reply_rt,
            body_rt,
            media_rgba,
            bubble_w,
            bubble_h,
            row_h,
        });
    }

    let watermark_rt = if req.show_watermark {
        Some(eng.rasterize_text(
            "QuickAgent Hub · 聊天长图",
            11.0,
            16.0,
            300.0,
            ink3,
            Weight::NORMAL,
            false,
            cfg,
        ))
    } else {
        None
    };

    // Pre-rasterize avatar glyphs while still holding the font engine lock.
    let avatar_rts: Vec<RasterizedText> = rows
        .iter()
        .map(|r| {
            eng.rasterize_text(
                &r.avatar_char,
                13.0,
                16.0,
                28.0,
                [255, 255, 255, 255],
                Weight::BOLD,
                false,
                cfg,
            )
        })
        .collect();
    drop(eng);

    total_logical_h += footer_h;
    let phys_w = (LOGICAL_WIDTH * SCALE).round() as u32;
    let phys_h = (total_logical_h * SCALE).ceil().min(MAX_PHYSICAL_HEIGHT as f32) as u32;
    let mut pm = Pixmap::new(phys_w, phys_h).ok_or("无法分配长截图画布")?;
    pm.fill(SkColor::from_rgba8(bg[0], bg[1], bg[2], bg[3]));

    // Header band
    fill_rounded_rect(&mut pm, 0.0, 0.0, LOGICAL_WIDTH * SCALE, header_h * SCALE, 0.0, header_bg);
    fill_rounded_rect(&mut pm, 24.0 * SCALE, 22.0 * SCALE, 4.0 * SCALE, 34.0 * SCALE, 2.0 * SCALE, brand);
    blit_text(&mut pm, &title_rt, 36.0, 18.0);
    blit_text(&mut pm, &sub_rt, 36.0, 18.0 + title_rt.logical_height + 4.0);
    fill_rounded_rect(&mut pm, 0.0, (header_h - 1.0) * SCALE, LOGICAL_WIDTH * SCALE, SCALE, 0.0, hairline);

    // Message rows
    let mut y = header_h + 18.0;
    for (row, av_rt) in rows.iter().zip(avatar_rts.iter()) {
        let av_r = 16.0;
        let av_cx = if row.own { LOGICAL_WIDTH - 24.0 - av_r } else { 24.0 + av_r };
        let av_cy = y + av_r + 2.0;
        fill_circle(&mut pm, av_cx * SCALE, av_cy * SCALE, av_r * SCALE, row.avatar_color);
        blit_text(
            &mut pm,
            av_rt,
            av_cx - av_rt.logical_width * 0.5,
            av_cy - av_rt.logical_height * 0.5,
        );

        let bubble_x = if row.own {
            LOGICAL_WIDTH - 24.0 - av_r * 2.0 - 12.0 - row.bubble_w
        } else {
            24.0 + av_r * 2.0 + 12.0
        };
        let meta_x = if row.own {
            bubble_x + row.bubble_w - row.meta_rt.logical_width
        } else {
            bubble_x
        };
        blit_text(&mut pm, &row.meta_rt, meta_x, y);

        let bubble_y = y + row.meta_rt.logical_height + 4.0;
        let b_color = if row.own { bubble_own } else { bubble_other };
        fill_rounded_rect(
            &mut pm,
            bubble_x * SCALE,
            bubble_y * SCALE,
            row.bubble_w * SCALE,
            row.bubble_h * SCALE,
            12.0 * SCALE,
            b_color,
        );

        let mut cy = bubble_y + 10.0;
        let cx = bubble_x + 14.0;
        if let Some(rrt) = &row.reply_rt {
            let qh = rrt.logical_height + 10.0;
            let qw = (row.bubble_w - 28.0).max(rrt.logical_width + 16.0);
            fill_rounded_rect(&mut pm, cx * SCALE, cy * SCALE, qw * SCALE, qh * SCALE, 6.0 * SCALE, quote_bg);
            fill_rounded_rect(&mut pm, (cx + 4.0) * SCALE, (cy + 4.0) * SCALE, 2.5 * SCALE, (qh - 8.0) * SCALE, 1.5 * SCALE, brand);
            blit_text(&mut pm, rrt, cx + 11.0, cy + 5.0);
            cy += qh + 6.0;
        }
        if let Some((mrgba, mw, mh)) = &row.media_rgba {
            blit_straight_rgba(
                &mut pm,
                mrgba,
                *mw,
                *mh,
                (cx * SCALE).round() as i32,
                (cy * SCALE).round() as i32,
            );
        } else if let Some(brt) = &row.body_rt {
            blit_text(&mut pm, brt, cx, cy);
        }

        y += row.row_h;
    }

    if let Some(wm) = watermark_rt {
        fill_rounded_rect(
            &mut pm,
            24.0 * SCALE,
            (total_logical_h - footer_h) * SCALE,
            (LOGICAL_WIDTH - 48.0) * SCALE,
            SCALE,
            0.0,
            hairline,
        );
        blit_text(
            &mut pm,
            &wm,
            (LOGICAL_WIDTH - wm.logical_width) * 0.5,
            total_logical_h - footer_h + 12.0,
        );
    }

    // Un-premultiply & encode PNG
    let mut out_rgba = vec![0u8; (phys_w as usize) * (phys_h as usize) * 4];
    for (src, dst) in pm.data().chunks_exact(4).zip(out_rgba.chunks_exact_mut(4)) {
        let a = src[3];
        if a == 255 {
            dst.copy_from_slice(src);
        } else if a > 0 {
            let af = a as f32 / 255.0;
            dst[0] = (src[0] as f32 / af).min(255.0) as u8;
            dst[1] = (src[1] as f32 / af).min(255.0) as u8;
            dst[2] = (src[2] as f32 / af).min(255.0) as u8;
            dst[3] = a;
        }
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let png_path = std::env::temp_dir().join(format!("quickagent-longshot-{ts}.png"));
    let img = image::RgbaImage::from_raw(phys_w, phys_h, out_rgba.clone())
        .ok_or("长截图图像构建失败")?;
    img.save(&png_path)
        .map_err(|e| format!("保存长截图失败：{e}"))?;

    Ok(LongShotResult {
        png_path,
        width: phys_w,
        height: phys_h,
        rgba: out_rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizes_2x_dpi_chat_longshot_light_and_privacy_masked() {
        let req = LongShotRequest {
            room_name: "QuickAgent 联调群".into(),
            subtitle: "共 2 条消息 · 2026-12-30".into(),
            messages: vec![
                LongShotMessage {
                    sender: "李明".into(),
                    own: false,
                    time_str: "19:01".into(),
                    kind: "text".into(),
                    text: "已经定位到代理问题了，准备发版验证！".into(),
                    reply_snippet: None,
                    image_path: None,
                    sticker_bytes: None,
                },
                LongShotMessage {
                    sender: "梁辰".into(),
                    own: true,
                    time_str: "19:02".into(),
                    kind: "text".into(),
                    text: "收到，长截图隐私打码也一并测下。".into(),
                    reply_snippet: Some("李明：已经定位到代理问题了".into()),
                    image_path: None,
                    sticker_bytes: None,
                },
            ],
            dark: false,
            privacy_mask: true,
            show_watermark: true,
        };
        let res = synthesize_chat_longshot(req).unwrap();
        assert_eq!(res.width, 1440);
        assert!(res.height > 200);
        assert!(res.png_path.is_file());
        let _ = std::fs::remove_file(&res.png_path);
    }
}
