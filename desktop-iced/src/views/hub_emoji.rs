//! Complete categorized Unicode Emoji catalog + color-emoji text span renderer for QuickAgent Hub.

use crate::state::Message;
use crate::views::{emoji_font, ui_font};
use crate::widgets::{OwnedTextSpan, selectable_rich_text};
use iced::{
    Color, Element,
    widget::{rich_text, span, text},
};
use unicode_segmentation::UnicodeSegmentation;

fn is_emoji_grapheme(g: &str) -> bool {
    let mut chars = g.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let cp = first as u32;
    if matches!(
        cp,
        0x1F300..=0x1FAFF
            | 0x1F000..=0x1F2FF
            | 0x2600..=0x27BF
            | 0x2300..=0x23FF
            | 0x2B00..=0x2BFF
            | 0x2190..=0x21FF
    ) {
        return true;
    }
    // Keycap / variation selector-16 sequences (e.g. 1️⃣, ©️, ❤️)
    g.chars().any(|c| c == '\u{FE0F}' || c == '\u{20E3}')
}

/// Truncate a string by Unicode extended grapheme clusters so ZWJ / skin-tone emojis
/// are never sliced in half into mojibake.
pub fn truncate_graphemes(content: &str, max_graphemes: usize) -> String {
    let single_line = content.replace(['\r', '\n'], " ");
    let mut iter = single_line.graphemes(true);
    let mut out = String::new();
    let mut count = 0usize;
    for g in iter.by_ref() {
        if count >= max_graphemes {
            out.push('…');
            return out;
        }
        out.push_str(g);
        count += 1;
    }
    out
}

/// Render mixed text + Unicode emojis so emojis always select the platform color emoji font
/// instead of falling back to monochrome outline glyphs in DejaVu Sans / Noto Sans Symbols.
#[allow(dead_code)]
pub fn render_emoji_aware_text<'a>(
    content: &str,
    size: f32,
    line_height: f32,
    color: Color,
) -> Element<'a, Message> {
    if !content.graphemes(true).any(is_emoji_grapheme) {
        return text(content.to_owned())
            .size(size)
            .line_height(line_height)
            .shaping(text::Shaping::Advanced)
            .color(color)
            .into();
    }
    let spans = build_rich_spans(content, color);
    rich_text(spans).size(size).line_height(line_height).into()
}

/// Single-line non-wrapping emoji-aware text for room list previews, reply bars, and headers.
pub fn render_emoji_aware_single_line<'a>(
    content: &str,
    size: f32,
    color: Color,
) -> Element<'a, Message> {
    if !content.graphemes(true).any(is_emoji_grapheme) {
        return text(content.to_owned())
            .size(size)
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(color)
            .into();
    }
    let spans = build_rich_spans(content, color);
    rich_text(spans)
        .size(size)
        .wrapping(text::Wrapping::None)
        .into()
}

/// Drag-selectable, double/triple-click copyable emoji-aware text for Hub chat message bubbles.
pub fn render_selectable_emoji_text<'a>(
    content: &str,
    size: f32,
    line_height: f32,
    max_width: f32,
    color: Color,
    selection_color: Color,
) -> Element<'a, Message> {
    let mut spans: Vec<OwnedTextSpan> = Vec::new();
    let mut buf = String::new();
    let mut cur_emoji = false;
    for g in content.graphemes(true) {
        let emo = is_emoji_grapheme(g);
        if !buf.is_empty() && emo != cur_emoji {
            let chunk = std::mem::take(&mut buf);
            spans.push(OwnedTextSpan::new(
                chunk,
                color,
                if cur_emoji { emoji_font() } else { ui_font() },
            ));
        }
        cur_emoji = emo;
        buf.push_str(g);
    }
    if !buf.is_empty() {
        spans.push(OwnedTextSpan::new(
            buf,
            color,
            if cur_emoji { emoji_font() } else { ui_font() },
        ));
    }
    if spans.is_empty() {
        spans.push(OwnedTextSpan::new(String::new(), color, ui_font()));
    }
    // `selectable_rich_text` expects absolute pixel line height; convert relative multipliers (e.g. 1.56).
    let abs_line_height = if line_height < 4.0 {
        (size * line_height).max(size + 2.0)
    } else {
        line_height
    };
    selectable_rich_text(
        spans,
        size,
        abs_line_height,
        max_width,
        ui_font(),
        color,
        selection_color,
    )
}

fn build_rich_spans<'a>(content: &str, color: Color) -> Vec<iced::widget::text::Span<'a, ()>> {
    let mut spans: Vec<iced::widget::text::Span<'a, ()>> = Vec::new();
    let mut buf = String::new();
    let mut cur_emoji = false;
    for g in content.graphemes(true) {
        let emo = is_emoji_grapheme(g);
        if !buf.is_empty() && emo != cur_emoji {
            let chunk = std::mem::take(&mut buf);
            spans.push(
                span(chunk)
                    .font(if cur_emoji { emoji_font() } else { ui_font() })
                    .color(color),
            );
        }
        cur_emoji = emo;
        buf.push_str(g);
    }
    if !buf.is_empty() {
        spans.push(
            span(buf)
                .font(if cur_emoji { emoji_font() } else { ui_font() })
                .color(color),
        );
    }
    spans
}

pub struct EmojiCategory {
    pub label: &'static str,
    pub icon: &'static str,
    pub emojis: &'static [&'static str],
}

pub const EMOJI_CATEGORIES: &[EmojiCategory] = &[
    EmojiCategory {
        label: "笑脸",
        icon: "😀",
        emojis: &[
            "😀", "😃", "😄", "😁", "😆", "😅", "🤣", "😂", "🙂", "🙃", "🫠", "😉",
            "😊", "😇", "🥰", "😍", "🤩", "😘", "😗", "☺️", "😚", "😙", "🥲", "😋",
            "😛", "😜", "🤪", "😝", "🤑", "🤗", "🤭", "🫢", "🫣", "🤫", "🤔", "🫡",
            "🤐", "🤨", "😐", "😑", "😶", "🫥", "😏", "😒", "🙄", "😬", "😮‍💨", "🤥",
            "😌", "😔", "😪", "🤤", "😴", "😷", "🤒", "🤕", "🤢", "🤮", "🤧", "🥵",
            "🥶", "🥴", "😵", "😵‍💫", "🤯", "🤠", "🥳", "🥸", "😎", "🤓", "🧐", "😕",
            "🫤", "😟", "🙁", "☹️", "😮", "😯", "😲", "😳", "🥺", "🥹", "😦", "😧",
            "😨", "😰", "😥", "😢", "😭", "😱", "😖", "😣", "😞", "😓", "😩", "😫",
            "🥱", "😤", "😡", "😠", "🤬", "😈", "👿", "💀", "☠️", "💩", "🤡", "👹",
            "👺", "👻", "👽", "👾", "🤖", "😺", "😸", "😹", "😻", "😼", "😽", "🙀",
            "😿", "😾",
        ],
    },
    EmojiCategory {
        label: "手势",
        icon: "👍",
        emojis: &[
            "👋", "🤚", "🖐️", "✋", "🖖", "🫱", "🫲", "🫳", "🫴", "👌", "🤌", "🤏",
            "✌️", "🤞", "🫰", "🤟", "🤘", "🤙", "👈", "👉", "👆", "👇", "☝️", "🫵",
            "👍", "👎", "✊", "👊", "🤛", "🤜", "👏", "🙌", "🫶", "👐", "🤲", "🤝",
            "🙏", "✍️", "💅", "🤳", "💪", "🦾", "👀", "👁️", "🧠", "🫀", "🗣️", "👤",
            "👥", "🫂", "🧑‍💻", "👨‍💻", "👩‍💻", "🧑‍🎨", "🧑‍🚀", "🧑‍🔬", "🧑‍🔧", "🕵️", "🦸", "🧙",
            "❤️", "🧡", "💛", "💚", "💙", "🩵", "💜", "🤎", "🖤", "🩶", "🤍", "🩷",
            "💔", "❤️‍🔥", "❤️‍🩹", "❣️", "💕", "💞", "💓", "💗", "💖", "💘", "💝", "💟",
            "💋", "💯", "💢", "💥", "💫", "💦", "💨", "🕳️", "💬", "💭", "🗯️", "💤",
        ],
    },
    EmojiCategory {
        label: "办公",
        icon: "💻",
        emojis: &[
            "💻", "🖥️", "⌨️", "🖱️", "🖨️", "📱", "📲", "☎️", "📡", "🔋", "🪫", "🔌",
            "💡", "🔦", "🕯️", "🔧", "🔨", "⚒️", "🛠️", "⛏️", "🪛", "🔩", "⚙️", "🧲",
            "🧰", "🪜", "🧪", "🧫", "🧬", "🔬", "🔭", "📐", "📏", "🧮", "📊", "📈",
            "📉", "📋", "📁", "📂", "🗂️", "📅", "📆", "🗓️", "🗒️", "📝", "✏️", "✒️",
            "🖊️", "🖌️", "🖍️", "📎", "🖇️", "📌", "📍", "✂️", "🗑️", "🔒", "🔓", "🔏",
            "🔐", "🔑", "🗝️", "🔍", "🔎", "📧", "📨", "📩", "✉️", "📥", "📤", "📦",
            "🏷️", "🧾", "📄", "📃", "📑", "📜", "📕", "📗", "📘", "📙", "📚", "📖",
            "🔖", "💰", "💴", "💵", "💶", "💷", "💸", "💳", "🪙", "💎", "⚖️", "⏰",
            "⏱️", "⏲️", "⌛", "⏳", "🧭", "🔔", "🔕", "📣", "📢", "🎙️", "🎧", "🎯",
        ],
    },
    EmojiCategory {
        label: "动物",
        icon: "🐱",
        emojis: &[
            "🐶", "🐱", "🐭", "🐹", "🐰", "🦊", "🐻", "🐼", "🐻‍❄️", "🐨", "🐯", "🦁",
            "🐮", "🐷", "🐸", "🐵", "🙈", "🙉", "🙊", "🐒", "🐔", "🐧", "🐦", "🐤",
            "🐣", "🦆", "🦅", "🦉", "🦇", "🐺", "🐴", "🦄", "🐝", "🐛", "🦋", "🐌",
            "🐞", "🐜", "🪲", "🕷️", "🐢", "🐍", "🦎", "🦖", "🦕", "🐙", "🦑", "🦐",
            "🦀", "🐠", "🐟", "🐬", "🐳", "🐋", "🦈", "🐊", "🐅", "🐆", "🦓", "🐘",
            "🦒", "🦘", "🐕", "🐈", "🦚", "🦜", "🦢", "🦩", "🕊️", "🐇", "🦝", "🦦",
            "🦥", "🐿️", "🦔", "🐾", "🐉", "🐲", "🌵", "🎄", "🌲", "🌳", "🌴", "🪴",
            "🌱", "🌿", "☘️", "🍀", "🍃", "🍂", "🍁", "🍄", "💐", "🌷", "🌹", "🌺",
            "🌸", "🌼", "🌻", "🌞", "🌝", "🌙", "🌎", "🌍", "🌏", "🪐", "⭐", "🌟",
            "✨", "⚡", "☄️", "🔥", "🌪️", "🌈", "☀️", "⛅", "☁️", "🌧️", "⛈️", "❄️",
            "☃️", "💧", "🌊",
        ],
    },
    EmojiCategory {
        label: "美食",
        icon: "☕",
        emojis: &[
            "🍏", "🍎", "🍐", "🍊", "🍋", "🍌", "🍉", "🍇", "🍓", "🫐", "🍈", "🍒",
            "🍑", "🥭", "🍍", "🥥", "🥝", "🍅", "🥑", "🥦", "🥬", "🥒", "🌶️", "🌽",
            "🥕", "🧄", "🧅", "🥔", "🍠", "🥐", "🥯", "🍞", "🥖", "🥨", "🧀", "🥚",
            "🍳", "🥞", "🧇", "🥓", "🥩", "🍗", "🍖", "🌭", "🍔", "🍟", "🍕", "🥪",
            "🌮", "🌯", "🥗", "🍝", "🍜", "🍲", "🍛", "🍣", "🍱", "🥟", "🍤", "🍙",
            "🍚", "🍘", "🍥", "🥮", "🍢", "🍡", "🍧", "🍨", "🍦", "🥧", "🧁", "🍰",
            "🎂", "🍮", "🍭", "🍬", "🍫", "🍿", "🍩", "🍪", "🍯", "🥛", "🫖", "☕",
            "🍵", "🧃", "🥤", "🧋", "🍶", "🍺", "🍻", "🥂", "🍷", "🥃", "🍸", "🍹",
            "🍾", "🧊", "🥣", "🥢",
        ],
    },
    EmojiCategory {
        label: "符号",
        icon: "🚀",
        emojis: &[
            "🚀", "🛸", "✈️", "🛫", "🛬", "🚂", "🚄", "🚇", "🚗", "🚕", "🚙", "🚌",
            "🏎️", "🚲", "🛵", "🏍️", "⛵", "🚢", "⚓", "⛽", "🚦", "🗺️", "🏔️", "🏖️",
            "🏝️", "🏕️", "🏠", "🏢", "🏥", "🏦", "🏫", "🏛️", "⚽", "🏀", "🏈", "⚾",
            "🎾", "🏐", "🏓", "🏸", "⛳", "🥊", "🛹", "🎿", "🏋️", "🧘", "🏊", "🚴",
            "🏆", "🥇", "🥈", "🥉", "🏅", "🎖️", "🎫", "🎨", "🎬", "🎤", "🎹", "🎸",
            "🥁", "🎲", "♟️", "🎮", "🎰", "🧩", "🎉", "🎊", "🎈", "🎁", "🎀", "🪄",
            "🧧", "🏮", "✅", "❌", "⭕", "🛑", "⛔", "🚫", "❗", "❓", "‼️", "⁉️",
            "⚠️", "♻️", "✳️", "❇️", "🌐", "🌀", "🆗", "🆙", "🆒", "🆕", "🆓", "0️⃣",
            "1️⃣", "2️⃣", "3️⃣", "4️⃣", "5️⃣", "6️⃣", "7️⃣", "8️⃣", "9️⃣", "🔟", "▶️", "⏸️",
            "⏹️", "⏭️", "⏮️", "🔄", "🔀", "🔁", "⬆️", "⬇️", "⬅️", "➡️", "↗️", "↘️",
            "🎵", "🎶", "➕", "➖", "✖️", "➗", "♾️", "✔️", "☑️", "🔴", "🟠", "🟡",
            "🟢", "🔵", "🟣", "⚫", "⚪", "🟤", "🟥", "🟧", "🟨", "🟩", "🟦", "🟪",
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_graphemes_preserves_zwj_and_variation_emojis() {
        let s = "👨‍💻❤️‍🔥😄hello\nworld";
        assert_eq!(truncate_graphemes(s, 3), "👨‍💻❤️‍🔥😄…");
        assert_eq!(truncate_graphemes("😄🤣😄", 10), "😄🤣😄");
        assert_eq!(truncate_graphemes("a\nb", 5), "a b");
    }
}
