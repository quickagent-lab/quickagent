//! Cross-platform screen capture & annotation baker for QuickAgent Hub Phase 3:
//! - Windows: pure in-process Win32 GDI `BitBlt` + `GetDIBits` (zero external CLI, zero console flash)
//! - Linux: pure in-process X11 / XWayland `x11rb` root-window `get_image`
//! - macOS: system `/usr/sbin/screencapture -x`
//! - Annotation baker: `tiny-skia` vector shapes (Rect / Ellipse / Arrow / Pen) + true pixel Mosaic + crop.

use std::path::Path;
use tiny_skia::{
    Color as SkColor, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

#[derive(Debug, Clone)]
pub struct CapturedScreen {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8 pixels (`width * height * 4`).
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotTool {
    #[default]
    Select,
    Rect,
    Ellipse,
    Arrow,
    Pen,
    Mosaic,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropRect {
    /// Normalized `[0.0, 1.0]` coordinates relative to captured image dimensions.
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl CropRect {
    pub fn normalized(self) -> Self {
        Self {
            x0: self.x0.min(self.x1).clamp(0.0, 1.0),
            y0: self.y0.min(self.y1).clamp(0.0, 1.0),
            x1: self.x0.max(self.x1).clamp(0.0, 1.0),
            y1: self.y0.max(self.y1).clamp(0.0, 1.0),
        }
    }

    pub fn to_pixels(self, w: u32, h: u32) -> (u32, u32, u32, u32) {
        let n = self.normalized();
        let x0 = ((n.x0 * w as f32).round() as u32).min(w.saturating_sub(1));
        let y0 = ((n.y0 * h as f32).round() as u32).min(h.saturating_sub(1));
        let x1 = ((n.x1 * w as f32).round() as u32).clamp(x0 + 1, w);
        let y1 = ((n.y1 * h as f32).round() as u32).clamp(y0 + 1, h);
        (x0, y0, x1 - x0, y1 - y0)
    }
}

#[derive(Debug, Clone)]
pub struct AnnotStroke {
    pub tool: AnnotTool,
    /// Straight RGBA8 color.
    pub color: [u8; 4],
    /// Normalized stroke thickness relative to min(width, height), or pixel width hint.
    pub width_px: f32,
    /// Normalized `[0.0, 1.0]` points relative to full captured image.
    pub points: Vec<(f32, f32)>,
}

/// Capture the current desktop screen into RGBA8 pixels (cross-platform, zero console flash).
pub fn capture_desktop_screen() -> Result<CapturedScreen, String> {
    #[cfg(windows)]
    {
        capture_windows_gdi()
    }
    #[cfg(target_os = "macos")]
    {
        capture_macos_screencapture()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        capture_linux_x11()
    }
    #[cfg(not(any(windows, unix)))]
    {
        Err("当前平台暂不支持截屏".into())
    }
}

/// Load any local image file into `CapturedScreen` so users can also annotate Hub chat images.
pub fn load_image_for_annotation(path: &Path) -> Result<CapturedScreen, String> {
    let img = image::open(path)
        .map_err(|e| format!("无法打开图片进行标注：{e}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 {
        return Err("图片尺寸无效".into());
    }
    Ok(CapturedScreen {
        width,
        height,
        rgba: img.into_raw(),
    })
}

#[cfg(windows)]
fn capture_windows_gdi() -> Result<CapturedScreen, String> {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };

    unsafe {
        let mut vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let mut vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let mut vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let mut vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw <= 0 || vh <= 0 {
            vx = 0;
            vy = 0;
            vw = GetSystemMetrics(SM_CXSCREEN);
            vh = GetSystemMetrics(SM_CYSCREEN);
        }
        if vw <= 0 || vh <= 0 {
            return Err("无法获取屏幕分辨率".into());
        }
        let width = vw as u32;
        let height = vh as u32;

        let hdc_screen = GetDC(std::ptr::null_mut());
        if hdc_screen.is_null() {
            return Err("无法获取屏幕 DC".into());
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.is_null() {
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            return Err("无法创建内存 DC".into());
        }
        let hbm = CreateCompatibleBitmap(hdc_screen, vw, vh);
        if hbm.is_null() {
            DeleteDC(hdc_mem);
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            return Err("无法创建屏幕位图".into());
        }
        let old = SelectObject(hdc_mem, hbm);
        let blt_ok = BitBlt(hdc_mem, 0, 0, vw, vh, hdc_screen, vx, vy, SRCCOPY);

        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = vw;
        // Negative height requests top-down DIB scanlines.
        bmi.bmiHeader.biHeight = -vh;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = if blt_ok != 0 {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                height,
                buf.as_mut_ptr().cast(),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(hdc_mem, old);
        DeleteObject(hbm);
        DeleteDC(hdc_mem);
        ReleaseDC(std::ptr::null_mut(), hdc_screen);

        if lines <= 0 {
            return Err("GDI 截屏失败，请重试".into());
        }

        // Convert BGRA -> RGBA (opaque alpha = 255).
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok(CapturedScreen {
            width,
            height,
            rgba: buf,
        })
    }
}

#[cfg(target_os = "macos")]
fn capture_macos_screencapture() -> Result<CapturedScreen, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("quickagent-cap-{ts}.png"));
    let out = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-x", "-t", "png"])
        .arg(&tmp)
        .output()
        .map_err(|e| format!("无法调用系统截屏：{e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err("macOS 截屏失败，请在系统设置中授予屏幕录制权限".into());
    }
    let res = load_image_for_annotation(&tmp);
    let _ = std::fs::remove_file(&tmp);
    res
}

#[cfg(all(unix, not(target_os = "macos")))]
fn capture_linux_x11() -> Result<CapturedScreen, String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};

    let (conn, screen_num) =
        x11rb::connect(None).map_err(|_| "无法连接 X11 屏幕服务（Wayland 下请确保已启用 XWayland）")?;
    let screen = &conn.setup().roots[screen_num];
    let width = screen.width_in_pixels;
    let height = screen.height_in_pixels;
    let reply = conn
        .get_image(
            ImageFormat::Z_PIXMAP,
            screen.root,
            0,
            0,
            width,
            height,
            u32::MAX,
        )
        .map_err(|e| format!("X11 抓屏请求失败：{e}"))?
        .reply()
        .map_err(|e| format!("X11 抓屏响应失败：{e}"))?;

    let w = width as u32;
    let h = height as u32;
    let expected = (w as usize) * (h as usize) * 4;
    if reply.data.len() < expected {
        return Err("X11 屏幕色彩格式不支持（需 24/32-bit RGB）".into());
    }
    let mut rgba = vec![0u8; expected];
    for (src, dst) in reply.data[..expected]
        .chunks_exact(4)
        .zip(rgba.chunks_exact_mut(4))
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }
    Ok(CapturedScreen {
        width: w,
        height: h,
        rgba,
    })
}

fn apply_mosaic_block(rgba: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, radius: f32) {
    let block: i32 = 14;
    let r = radius.max(12.0) as i32;
    let bx0 = ((cx as i32 - r).max(0) / block) * block;
    let by0 = ((cy as i32 - r).max(0) / block) * block;
    let bx1 = (cx as i32 + r).min(w as i32);
    let by1 = (cy as i32 + r).min(h as i32);

    let mut by = by0;
    while by < by1 {
        let mut bx = bx0;
        while bx < bx1 {
            let x_end = (bx + block).min(w as i32);
            let y_end = (by + block).min(h as i32);
            let mut sr: u64 = 0;
            let mut sg: u64 = 0;
            let mut sb: u64 = 0;
            let mut cnt: u64 = 0;
            for y in by..y_end {
                for x in bx..x_end {
                    let idx = ((y as u32 * w + x as u32) * 4) as usize;
                    sr += rgba[idx] as u64;
                    sg += rgba[idx + 1] as u64;
                    sb += rgba[idx + 2] as u64;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                let avg_r = (sr / cnt) as u8;
                let avg_g = (sg / cnt) as u8;
                let avg_b = (sb / cnt) as u8;
                for y in by..y_end {
                    for x in bx..x_end {
                        let idx = ((y as u32 * w + x as u32) * 4) as usize;
                        rgba[idx] = avg_r;
                        rgba[idx + 1] = avg_g;
                        rgba[idx + 2] = avg_b;
                        rgba[idx + 3] = 255;
                    }
                }
            }
            bx += block;
        }
        by += block;
    }
}

/// Bake mosaic + vector annotations onto the captured image, crop to `crop`, and encode PNG.
/// Returns `(png_bytes, out_width, out_height, out_rgba)`.
pub fn bake_annotated_image(
    screen: &CapturedScreen,
    crop: Option<CropRect>,
    strokes: &[AnnotStroke],
) -> Result<(Vec<u8>, u32, u32, Vec<u8>), String> {
    let w = screen.width;
    let h = screen.height;
    let mut work = screen.rgba.clone();

    // 1. Apply pixel mosaic strokes first so vector lines drawn later sit crisply on top.
    for s in strokes.iter().filter(|s| s.tool == AnnotTool::Mosaic) {
        let radius = s.width_px.max(14.0);
        for &(nx, ny) in &s.points {
            apply_mosaic_block(&mut work, w, h, nx * w as f32, ny * h as f32, radius);
        }
    }

    // 2. Convert straight RGBA -> tiny-skia premultiplied Pixmap for crisp vector rendering.
    let mut pixmap = Pixmap::new(w, h).ok_or("无法分配截图标注画布")?;
    let pm_data = pixmap.data_mut();
    for (src, dst) in work.chunks_exact(4).zip(pm_data.chunks_exact_mut(4)) {
        let a = src[3] as u16;
        dst[0] = ((src[0] as u16 * a + 127) / 255) as u8;
        dst[1] = ((src[1] as u16 * a + 127) / 255) as u8;
        dst[2] = ((src[2] as u16 * a + 127) / 255) as u8;
        dst[3] = src[3];
    }

    for s in strokes {
        if s.points.is_empty() || matches!(s.tool, AnnotTool::Select | AnnotTool::Mosaic) {
            continue;
        }
        let mut paint = Paint::default();
        paint.set_color(SkColor::from_rgba8(
            s.color[0], s.color[1], s.color[2], s.color[3],
        ));
        paint.anti_alias = true;
        let stroke_style = Stroke {
            width: s.width_px.max(2.0),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };

        match s.tool {
            AnnotTool::Rect => {
                let p0 = s.points[0];
                let p1 = *s.points.last().unwrap();
                let x0 = p0.0.min(p1.0) * w as f32;
                let y0 = p0.1.min(p1.1) * h as f32;
                let rw = ((p0.0 - p1.0).abs() * w as f32).max(1.0);
                let rh = ((p0.1 - p1.1).abs() * h as f32).max(1.0);
                if let Some(rect) = tiny_skia::Rect::from_xywh(x0, y0, rw, rh) {
                    let path = PathBuilder::from_rect(rect);
                    pixmap.stroke_path(&path, &paint, &stroke_style, Transform::identity(), None);
                }
            }
            AnnotTool::Ellipse => {
                let p0 = s.points[0];
                let p1 = *s.points.last().unwrap();
                let x0 = p0.0.min(p1.0) * w as f32;
                let y0 = p0.1.min(p1.1) * h as f32;
                let rw = ((p0.0 - p1.0).abs() * w as f32).max(1.0);
                let rh = ((p0.1 - p1.1).abs() * h as f32).max(1.0);
                if let Some(rect) = tiny_skia::Rect::from_xywh(x0, y0, rw, rh)
                    && let Some(path) = PathBuilder::from_oval(rect)
                {
                    pixmap.stroke_path(&path, &paint, &stroke_style, Transform::identity(), None);
                }
            }
            AnnotTool::Arrow => {
                let p0 = s.points[0];
                let p1 = *s.points.last().unwrap();
                let x0 = p0.0 * w as f32;
                let y0 = p0.1 * h as f32;
                let x1 = p1.0 * w as f32;
                let y1 = p1.1 * h as f32;
                let mut pb = PathBuilder::new();
                pb.move_to(x0, y0);
                pb.line_to(x1, y1);
                if let Some(path) = pb.finish() {
                    pixmap.stroke_path(&path, &paint, &stroke_style, Transform::identity(), None);
                }
                let dx = x1 - x0;
                let dy = y1 - y0;
                let len = (dx * dx + dy * dy).sqrt();
                if len > 4.0 {
                    let ux = dx / len;
                    let uy = dy / len;
                    let head_len = (s.width_px * 4.2).clamp(12.0, 28.0);
                    let head_w = head_len * 0.55;
                    let bx = x1 - ux * head_len;
                    let by = y1 - uy * head_len;
                    let mut hb = PathBuilder::new();
                    hb.move_to(x1, y1);
                    hb.line_to(bx - uy * head_w, by + ux * head_w);
                    hb.line_to(bx + uy * head_w, by - ux * head_w);
                    hb.close();
                    if let Some(head) = hb.finish() {
                        pixmap.fill_path(&head, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
            AnnotTool::Pen => {
                let mut pb = PathBuilder::new();
                let first = s.points[0];
                pb.move_to(first.0 * w as f32, first.1 * h as f32);
                for &(nx, ny) in s.points.iter().skip(1) {
                    pb.line_to(nx * w as f32, ny * h as f32);
                }
                if let Some(path) = pb.finish() {
                    pixmap.stroke_path(&path, &paint, &stroke_style, Transform::identity(), None);
                }
            }
            AnnotTool::Select | AnnotTool::Mosaic => {}
        }
    }

    // 3. Crop & un-premultiply into final straight RGBA8 image.
    let (cx, cy, cw, ch) = crop
        .map(|r| r.to_pixels(w, h))
        .unwrap_or((0, 0, w, h));
    let mut out_rgba = vec![0u8; (cw as usize) * (ch as usize) * 4];
    let src_pm = pixmap.data();
    for row in 0..ch {
        for col in 0..cw {
            let si = (((cy + row) * w + (cx + col)) * 4) as usize;
            let di = ((row * cw + col) * 4) as usize;
            let a = src_pm[si + 3];
            if a == 255 {
                out_rgba[di] = src_pm[si];
                out_rgba[di + 1] = src_pm[si + 1];
                out_rgba[di + 2] = src_pm[si + 2];
                out_rgba[di + 3] = 255;
            } else if a > 0 {
                let af = a as f32 / 255.0;
                out_rgba[di] = (src_pm[si] as f32 / af).min(255.0) as u8;
                out_rgba[di + 1] = (src_pm[si + 1] as f32 / af).min(255.0) as u8;
                out_rgba[di + 2] = (src_pm[si + 2] as f32 / af).min(255.0) as u8;
                out_rgba[di + 3] = a;
            }
        }
    }

    let img_buf = image::RgbaImage::from_raw(cw, ch, out_rgba.clone())
        .ok_or("截图尺寸编码失败")?;
    let mut png_bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img_buf)
        .write_to(&mut png_bytes, image::ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败：{e}"))?;
    Ok((png_bytes.into_inner(), cw, ch, out_rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bake_annotated_image_applies_mosaic_vectors_and_crop() {
        let mut rgba = vec![0u8; 200 * 100 * 4];
        for y in 0..100u32 {
            for x in 0..200u32 {
                let i = ((y * 200 + x) * 4) as usize;
                rgba[i] = (x % 255) as u8;
                rgba[i + 1] = (y % 255) as u8;
                rgba[i + 2] = 200;
                rgba[i + 3] = 255;
            }
        }
        let screen = CapturedScreen {
            width: 200,
            height: 100,
            rgba,
        };
        let strokes = vec![
            AnnotStroke {
                tool: AnnotTool::Mosaic,
                color: [0, 0, 0, 255],
                width_px: 18.0,
                points: vec![(0.25, 0.5)],
            },
            AnnotStroke {
                tool: AnnotTool::Arrow,
                color: [232, 72, 60, 255],
                width_px: 4.0,
                points: vec![(0.2, 0.2), (0.8, 0.8)],
            },
            AnnotStroke {
                tool: AnnotTool::Rect,
                color: [29, 158, 117, 255],
                width_px: 3.0,
                points: vec![(0.1, 0.1), (0.9, 0.9)],
            },
        ];
        let crop = Some(CropRect {
            x0: 0.1,
            y0: 0.1,
            x1: 0.9,
            y1: 0.9,
        });
        let (png, cw, ch, out_rgba) = bake_annotated_image(&screen, crop, &strokes).unwrap();
        assert_eq!((cw, ch), (160, 80));
        assert_eq!(out_rgba.len(), (160 * 80 * 4) as usize);
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
    }
}
