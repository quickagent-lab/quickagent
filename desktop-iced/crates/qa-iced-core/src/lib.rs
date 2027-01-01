//! Core UI foundation crate for `quickagent-iced`:
//! theme tokens, SVG/PNG/ICO icon assets, macOS-2x cosmic-text font engine,
//! LaTeX math layout, ANSI terminal parser, workspace column math, and UI font helpers.

pub mod ansi;
pub mod font_engine;
pub mod icons;
pub mod icons_material;
pub mod math_format;
pub mod theme;
pub mod workspace_columns;

use iced::Font;
use std::sync::OnceLock;

fn resolved_ui_families() -> &'static (&'static str, &'static str) {
    static FAMILIES: OnceLock<(&'static str, &'static str)> = OnceLock::new();
    FAMILIES.get_or_init(font_engine::resolve_ui_family_names_static)
}

pub fn ui_font() -> Font {
    Font::with_name(resolved_ui_families().0)
}

pub fn bold_font() -> Font {
    Font {
        weight: iced::font::Weight::Bold,
        ..ui_font()
    }
}

pub fn semibold_font() -> Font {
    Font {
        weight: iced::font::Weight::Semibold,
        ..ui_font()
    }
}

pub fn mono_font() -> Font {
    Font::with_name(resolved_ui_families().1)
}

/// Platform color emoji font so Unicode 6.0 emojis (😀👍💻☕) never fall back
/// to monochrome outline glyphs in DejaVu Sans / Noto Sans Symbols.
pub fn emoji_font() -> Font {
    #[cfg(target_os = "macos")]
    {
        Font::with_name("Apple Color Emoji")
    }
    #[cfg(target_os = "windows")]
    {
        Font::with_name("Segoe UI Emoji")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Font::with_name("Noto Color Emoji")
    }
}
