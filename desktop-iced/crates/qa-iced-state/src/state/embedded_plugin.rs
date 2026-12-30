//! State and messages for embedded external Iced plugins (`iced-embed-v1`).
//! Renders zero-window native plugin UIs directly inside QuickAgent's workspace canvas
//! while inheriting QuickAgent's right-side AI chat panel.

use crate::kernel::ResolvedNativeUi;

#[derive(Debug, Clone, Default)]
pub struct EmbeddedPluginState {
    pub owner: String,
    pub page: String,
    pub title: String,
    pub running: bool,
    pub loading: bool,
    pub focused: bool,
    pub needs_tick: bool,
    pub frame_seq: u32,
    pub frame_size: (u32, u32),
    pub frame_scale: f32,
    /// Horizontal RGBA strips (each < 1.8 MiB) so `iced_wgpu` uploads synchronously with zero flicker.
    pub frame_strips: Vec<(iced::widget::image::Handle, u32)>,
    pub cursor: u8,
    pub viewport: (f32, f32),
    pub last_theme: String,
    pub context_badge: Option<String>,
    pub context_title: Option<String>,
    pub context_summary: Option<String>,
    pub error: Option<String>,
}

impl EmbeddedPluginState {
    pub fn set_frame_rgba(&mut self, seq: u32, w: u32, h: u32, scale: f32, cursor: u8, needs_tick: bool, rgba: &[u8]) {
        self.frame_seq = seq;
        self.frame_size = (w, h);
        self.frame_scale = scale.clamp(0.5, 4.0);
        self.cursor = cursor;
        self.needs_tick = needs_tick;
        self.loading = false;
        self.error = None;
        self.frame_strips.clear();
        if w == 0 || h == 0 || rgba.len() != (w as usize * h as usize * 4) {
            return;
        }
        // Keep every strip strictly below iced_wgpu's 2 MiB synchronous upload threshold.
        let row_bytes = (w as usize) * 4;
        let max_rows = (1_800_000usize / row_bytes.max(1)).max(1) as u32;
        let mut y = 0u32;
        while y < h {
            let sh = (h - y).min(max_rows);
            let start = (y as usize) * row_bytes;
            let end = ((y + sh) as usize) * row_bytes;
            let handle = iced::widget::image::Handle::from_rgba(w, sh, rgba[start..end].to_vec());
            self.frame_strips.push((handle, sh));
            y += sh;
        }
    }

    pub fn clear_runtime(&mut self) {
        self.running = false;
        self.loading = false;
        self.focused = false;
        self.needs_tick = false;
        self.frame_seq = 0;
        self.frame_size = (0, 0);
        self.frame_strips.clear();
        self.cursor = 0;
        self.context_badge = None;
        self.context_title = None;
        self.context_summary = None;
    }
}

#[derive(Debug, Clone)]
pub enum EmbeddedPluginMessage {
    Open {
        owner: String,
        page: String,
        title: String,
    },
    Resolved {
        owner: String,
        page: String,
        title: String,
        result: Result<ResolvedNativeUi, String>,
    },
    Poll,
    ViewportResized(f32, f32),
    PointerMove(f32, f32),
    PointerDown {
        button: String,
        x: f32,
        y: f32,
    },
    PointerUp {
        button: String,
        x: f32,
        y: f32,
    },
    PointerLeave,
    Scroll {
        dx: f32,
        dy: f32,
    },
    KeyDown {
        key: String,
        text: Option<String>,
        shift: bool,
        ctrl: bool,
        alt: bool,
        logo: bool,
    },
    KeyUp {
        key: String,
        shift: bool,
        ctrl: bool,
        alt: bool,
        logo: bool,
    },
    TextInput(String),
    Blur,
    Reload,
    PopOut,
    Close,
}
