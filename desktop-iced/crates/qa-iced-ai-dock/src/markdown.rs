//! Shared QuickAgent GFM + LaTeX Markdown renderer for `iced 0.14`.
//!
//! Powered by `qa_iced_core::theme::Palette` (works identically in PureWhite, WarmCotton, and
//! FlatInk dark mode) and `qa_iced_core::math_format` for clean Unicode math rendering.

use crate::AiDockEvent;
use iced::font::{Font, Style as FontStyle, Weight};
use iced::widget::text::Span;
use iced::widget::{button, column, container, rich_text, row, scrollable, space, text};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};
use qa_iced_core::icons::{UiIcon, ui_icon};
use qa_iced_core::math_format::prettify_latex_math;
use qa_iced_core::theme::{Palette, flat_button, flat_surface, rgba};
use qa_iced_core::{bold_font, mono_font, semibold_font, ui_font};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    BulletList(Vec<String>),
    OrderedList(Vec<(usize, String)>),
    BlockQuote(Vec<String>),
    CodeBlock { lang: String, code: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    HorizontalRule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdInlineRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}

/// Render full assistant Markdown (headings, lists, GFM tables, fenced code blocks with copy,
/// blockquotes, horizontal rules, inline emphasis, links, and LaTeX math).
pub fn render_markdown<'a>(raw: &str, p: Palette) -> Element<'a, AiDockEvent> {
    let blocks = parse_markdown_blocks(raw);
    render_blocks(blocks, false, p)
}

/// Render compact muted Markdown for collapsible `<think>` / reasoning traces.
pub fn render_reasoning_markdown<'a>(raw: &str, p: Palette) -> Element<'a, AiDockEvent> {
    let blocks = parse_markdown_blocks(raw);
    render_blocks(blocks, true, p)
}

/// Extract a concise single-line summary from reasoning text (matching QuickAgent's process header).
pub fn reasoning_summary_line(raw: &str) -> Option<String> {
    let line = raw
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```"))?;
    let stripped: String = parse_inline_runs(line)
        .into_iter()
        .map(|r| r.text)
        .collect();
    let trimmed = stripped.trim().trim_start_matches('#').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn render_blocks<'a>(blocks: Vec<MdBlock>, compact: bool, p: Palette) -> Element<'a, AiDockEvent> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let dark = p.bg_paper.r < 0.25;

    let mut col = column![]
        .spacing(if compact { 5 } else { 8 })
        .width(Length::Fill);
    let body_size = if compact { 11.4 } else { 12.8 };
    let body_color = if compact { ink2 } else { ink1 };

    for (idx, block) in blocks.into_iter().enumerate() {
        match block {
            MdBlock::Heading { level, text: h } => {
                let (sz, top_pad) = if compact {
                    (body_size, if idx > 0 { 3.0 } else { 0.0 })
                } else {
                    match level {
                        1 => (16.5, if idx > 0 { 8.0 } else { 0.0 }),
                        2 => (14.8, if idx > 0 { 7.0 } else { 0.0 }),
                        3 => (13.6, if idx > 0 { 5.0 } else { 0.0 }),
                        _ => (12.8, if idx > 0 { 4.0 } else { 0.0 }),
                    }
                };
                let heading = render_inline_rich(&h, sz, ink1, true, p);
                if top_pad > 0.0 {
                    col = col.push(container(heading).padding(Padding {
                        top: top_pad,
                        ..Padding::ZERO
                    }));
                } else {
                    col = col.push(heading);
                }
            }
            MdBlock::Paragraph(body) => {
                col = col.push(render_inline_rich(&body, body_size, body_color, false, p));
            }
            MdBlock::BulletList(items) => {
                let mut list_col = column![]
                    .spacing(if compact { 3 } else { 5 })
                    .width(Length::Fill);
                for item in items {
                    let dot = container(space().width(4.5).height(4.5)).style(move |_| {
                        container::Style {
                            background: Some(Background::Color(if compact { ink3 } else { brand })),
                            border: Border {
                                radius: 999.0.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        }
                    });
                    let row_item = row![
                        container(dot).padding(Padding {
                            top: (body_size * 0.56).round(),
                            ..Padding::ZERO
                        }),
                        container(render_inline_rich(&item, body_size, body_color, false, p))
                            .width(Length::Fill),
                    ]
                    .spacing(8)
                    .width(Length::Fill);
                    list_col = list_col.push(row_item);
                }
                col = col.push(container(list_col).padding(Padding {
                    left: 4.0,
                    ..Padding::ZERO
                }));
            }
            MdBlock::OrderedList(items) => {
                let mut list_col = column![]
                    .spacing(if compact { 3 } else { 5 })
                    .width(Length::Fill);
                for (num, item) in items {
                    let num_lbl = text(format!("{num}."))
                        .size(body_size - 0.4)
                        .font(semibold_font())
                        .color(if compact { ink3 } else { brand_deep });
                    let row_item = row![
                        container(num_lbl).width(Length::Fixed(22.0)),
                        container(render_inline_rich(&item, body_size, body_color, false, p))
                            .width(Length::Fill),
                    ]
                    .spacing(4)
                    .width(Length::Fill);
                    list_col = list_col.push(row_item);
                }
                col = col.push(container(list_col).padding(Padding {
                    left: 2.0,
                    ..Padding::ZERO
                }));
            }
            MdBlock::BlockQuote(lines) => {
                let mut q_col = column![].spacing(4).width(Length::Fill);
                for line in lines {
                    q_col = q_col.push(render_inline_rich(&line, body_size - 0.4, ink2, false, p));
                }
                let bar = container(space().width(3.0).height(Length::Fill))
                    .style(move |_| flat_surface(brand, 2.0.into()));
                let q_box = container(
                    row![bar, container(q_col).width(Length::Fill)]
                        .spacing(10)
                        .width(Length::Fill),
                )
                .padding([8, 10])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.brand_mist, 8.0.into()));
                col = col.push(q_box);
            }
            MdBlock::CodeBlock { lang, code } => {
                let header_lbl = if lang.is_empty() {
                    "code".to_string()
                } else {
                    lang.clone()
                };
                let copy_code = code.clone();
                let header_bg = if dark {
                    p.bg_tint_hover
                } else {
                    p.bg_tint_solid
                };
                let code_header = container(
                    row![
                        text(header_lbl)
                            .size(10.5)
                            .font(mono_font())
                            .color(ink3),
                        space::horizontal(),
                        button(
                            row![
                                ui_icon(UiIcon::Copy, 11.0, ink2),
                                text("复制")
                                    .size(10.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([2, 8])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_paper,
                            ink1,
                            5.0.into(),
                        ))
                        .on_press(AiDockEvent::CopyText {
                            text: copy_code,
                            toast: "已复制代码块".into(),
                        }),
                    ]
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .padding([5, 10])
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Color(header_bg)),
                    border: Border {
                        radius: iced::border::Radius {
                            top_left: 9.0,
                            top_right: 9.0,
                            bottom_right: 0.0,
                            bottom_left: 0.0,
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                });

                let code_body = container(
                    scrollable(
                        text(code)
                            .size(11.4)
                            .font(mono_font())
                            .line_height(1.48)
                            .wrapping(text::Wrapping::None)
                            .color(ink1),
                    )
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(4).scroller_width(4),
                    )),
                )
                .padding([9, 11])
                .width(Length::Fill);

                let block_border = Color::from_rgba(ink3.r, ink3.g, ink3.b, if dark { 0.22 } else { 0.16 });
                let code_card = container(column![code_header, code_body].width(Length::Fill))
                    .width(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(p.bg_code)),
                        border: Border {
                            color: block_border,
                            width: 1.0,
                            radius: 9.0.into(),
                        },
                        ..Default::default()
                    });
                col = col.push(code_card);
            }
            MdBlock::Table { headers, rows } => {
                let col_count = headers
                    .len()
                    .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                    .max(1);
                let mut table_col = column![].spacing(0).width(Length::Fill);
                let cell_border = Color::from_rgba(ink3.r, ink3.g, ink3.b, if dark { 0.18 } else { 0.14 });

                let mut hrow = row![].spacing(0).width(Length::Fill);
                for c in 0..col_count {
                    let cell_txt = headers.get(c).map(String::as_str).unwrap_or("");
                    hrow = hrow.push(
                        container(render_inline_rich(cell_txt, 11.4, ink1, true, p))
                            .padding([6, 8])
                            .width(Length::FillPortion(1)),
                    );
                }
                table_col = table_col.push(
                    container(hrow)
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_hover, 0.0.into())),
                );

                for (r_idx, r) in rows.iter().enumerate() {
                    let row_bg = if r_idx % 2 == 1 {
                        p.bg_tint_solid
                    } else {
                        p.bg_paper
                    };
                    let mut drow = row![].spacing(0).width(Length::Fill);
                    for c in 0..col_count {
                        let cell_txt = r.get(c).map(String::as_str).unwrap_or("");
                        drow = drow.push(
                            container(render_inline_rich(cell_txt, 11.2, ink2, false, p))
                                .padding([5, 8])
                                .width(Length::FillPortion(1)),
                        );
                    }
                    table_col = table_col.push(
                        container(drow)
                            .width(Length::Fill)
                            .style(move |_| container::Style {
                                background: Some(Background::Color(row_bg)),
                                border: Border {
                                    color: cell_border,
                                    width: 0.5,
                                    radius: 0.0.into(),
                                },
                                ..Default::default()
                            }),
                    );
                }

                let table_card = container(table_col)
                    .width(Length::Fill)
                    .clip(true)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(p.bg_paper)),
                        border: Border {
                            color: cell_border,
                            width: 1.0,
                            radius: 9.0.into(),
                        },
                        ..Default::default()
                    });
                col = col.push(table_card);
            }
            MdBlock::HorizontalRule => {
                let hr_color = Color::from_rgba(ink4.r, ink4.g, ink4.b, 0.45);
                col = col.push(
                    container(space().width(Length::Fill).height(1.0))
                        .padding([4, 0])
                        .style(move |_| flat_surface(hr_color, 0.0.into())),
                );
            }
        }
    }

    col.into()
}

fn format_math_inline(raw: &str) -> String {
    if !raw.contains('$') && !raw.contains("\\(") {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("$$")
            && let Some(end) = after.find("$$")
            && end > 0
        {
            out.push_str(&prettify_latex_math(after[..end].trim()));
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\(")
            && let Some(end) = after.find("\\)")
            && end > 0
        {
            out.push_str(&prettify_latex_math(after[..end].trim()));
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('$')
            && !after.starts_with(' ')
            && let Some(end) = after.find('$')
            && end > 0
            && !after[..end].ends_with(' ')
            && !after[..end].contains('\n')
        {
            out.push_str(&prettify_latex_math(&after[..end]));
            rest = &after[end + 1..];
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn render_inline_rich<'a>(
    raw: &str,
    size: f32,
    base_color: Color,
    default_bold: bool,
    p: Palette,
) -> Element<'a, AiDockEvent> {
    let math_clean = format_math_inline(raw);
    let runs = parse_inline_runs(&math_clean);
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let code_bg = p.brand_soft;

    let spans: Vec<Span<'a, ()>> = runs
        .into_iter()
        .map(|run| {
            let mut sp = Span::new(run.text).size(if run.code { size - 0.8 } else { size });
            if run.code {
                sp = sp
                    .font(mono_font())
                    .color(brand_deep)
                    .background(Background::Color(code_bg))
                    .padding([1.0, 4.0])
                    .border(Border {
                        radius: 4.0.into(),
                        ..Default::default()
                    });
            } else {
                let is_bold = run.bold || default_bold;
                let font = match (is_bold, run.italic) {
                    (true, true) => Font {
                        weight: Weight::Bold,
                        style: FontStyle::Italic,
                        ..ui_font()
                    },
                    (true, false) => bold_font(),
                    (false, true) => Font {
                        style: FontStyle::Italic,
                        ..ui_font()
                    },
                    (false, false) => ui_font(),
                };
                sp = sp.font(font).color(if run.link {
                    brand_deep
                } else if run.strike {
                    ink3
                } else if is_bold {
                    ink1
                } else {
                    base_color
                });
                if run.strike {
                    sp = sp.strikethrough(true);
                }
                if run.link {
                    sp = sp.underline(true);
                }
            }
            sp
        })
        .collect();

    rich_text(spans)
        .size(size)
        .line_height(1.52)
        .wrapping(text::Wrapping::WordOrGlyph)
        .into()
}

/// Parse GFM Markdown into structured blocks (headings, lists, tables, code fences, quotes, rules).
pub fn parse_markdown_blocks(input: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code block (``` or ~~~)
        if let Some(fence_rest) = trimmed
            .strip_prefix("```")
            .or_else(|| trimmed.strip_prefix("~~~"))
        {
            let marker = if trimmed.starts_with("```") { "```" } else { "~~~" };
            let lang = fence_rest.trim().to_string();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with(marker) {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // 2. Horizontal rule
        if is_horizontal_rule(trimmed) {
            blocks.push(MdBlock::HorizontalRule);
            i += 1;
            continue;
        }

        // 3. ATX Heading (# .. ######)
        if let Some((level, heading_text)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading {
                level,
                text: heading_text,
            });
            i += 1;
            continue;
        }

        // 4. GFM Table (header row + separator row `|---|---|`)
        if i + 1 < lines.len() && is_table_separator(lines[i + 1]) && lines[i].contains('|') {
            let headers = split_table_row(lines[i]);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_trim = lines[i].trim();
                if row_trim.is_empty() || !row_trim.contains('|') {
                    break;
                }
                rows.push(split_table_row(lines[i]));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // 5. Blockquote (`> ...`)
        if trimmed.starts_with('>') {
            let mut q_lines = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                let content = lines[i]
                    .trim()
                    .trim_start_matches('>')
                    .trim_start()
                    .to_string();
                q_lines.push(content);
                i += 1;
            }
            blocks.push(MdBlock::BlockQuote(q_lines));
            continue;
        }

        // 6. Bullet list (`- `, `* `, `+ `, `• `)
        if strip_bullet_prefix(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                let lt = lines[i].trim();
                if let Some(item_txt) = strip_bullet_prefix(lt) {
                    items.push(item_txt.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::BulletList(items));
            continue;
        }

        // 7. Ordered list (`1. `, `2) `)
        if parse_ordered_prefix(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                let lt = lines[i].trim();
                if let Some((n, item_txt)) = parse_ordered_prefix(lt) {
                    items.push((n, item_txt.to_string()));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::OrderedList(items));
            continue;
        }

        // 8. Paragraph
        let mut para = Vec::new();
        while i < lines.len() {
            let lt = lines[i].trim();
            if lt.is_empty()
                || lt.starts_with("```")
                || lt.starts_with("~~~")
                || lt.starts_with('>')
                || is_horizontal_rule(lt)
                || parse_heading(lt).is_some()
                || strip_bullet_prefix(lt).is_some()
                || parse_ordered_prefix(lt).is_some()
                || (i + 1 < lines.len() && is_table_separator(lines[i + 1]) && lines[i].contains('|'))
            {
                break;
            }
            para.push(lt);
            i += 1;
        }
        if !para.is_empty() {
            blocks.push(MdBlock::Paragraph(para.join("\n")));
        }
    }

    blocks
}

fn is_horizontal_rule(s: &str) -> bool {
    let chars: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && (chars.iter().all(|&c| c == '-')
            || chars.iter().all(|&c| c == '*')
            || chars.iter().all(|&c| c == '_'))
}

fn parse_heading(s: &str) -> Option<(u8, String)> {
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &s[hashes..];
        if rest.starts_with(' ') || rest.starts_with('\t') {
            let title = rest.trim().trim_end_matches('#').trim();
            if !title.is_empty() {
                return Some((hashes as u8, title.to_string()));
            }
        }
    }
    None
}

fn strip_bullet_prefix(s: &str) -> Option<&str> {
    if let Some(rest) = s
        .strip_prefix("- ")
        .or_else(|| s.strip_prefix("* "))
        .or_else(|| s.strip_prefix("+ "))
        .or_else(|| s.strip_prefix("• "))
    {
        return Some(rest.trim());
    }
    None
}

fn parse_ordered_prefix(s: &str) -> Option<(usize, &str)> {
    let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 4 {
        return None;
    }
    let after = &s[digits..];
    let rest = after.strip_prefix(". ").or_else(|| after.strip_prefix(") "))?;
    let n = s[..digits].parse::<usize>().ok()?;
    Some((n, rest.trim()))
}

fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('-') || !t.contains('|') {
        return false;
    }
    let cells = split_table_row(t);
    !cells.is_empty()
        && cells.iter().all(|c| {
            let ct = c.trim();
            !ct.is_empty() && ct.chars().all(|ch| matches!(ch, '-' | ':' | ' ')) && ct.contains('-')
        })
}

fn split_table_row(line: &str) -> Vec<String> {
    let mut t = line.trim();
    if let Some(s) = t.strip_prefix('|') {
        t = s;
    }
    if let Some(s) = t.strip_suffix('|') {
        t = s;
    }
    t.split('|').map(|c| c.trim().to_string()).collect()
}

/// Parse inline Markdown emphasis (`**bold**`, `*italic*`, `` `code` ``, `~~strike~~`, `[text](url)`).
pub fn parse_inline_runs(s: &str) -> Vec<MdInlineRun> {
    let mut runs = Vec::new();
    let mut buf = String::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;

    let flush = |buf: &mut String, runs: &mut Vec<MdInlineRun>| {
        if !buf.is_empty() {
            runs.push(MdInlineRun {
                text: std::mem::take(buf),
                bold: false,
                italic: false,
                code: false,
                strike: false,
                link: false,
            });
        }
    };

    while i < bytes.len() {
        let rest = &s[i..];

        if rest.starts_with('`') {
            if let Some(end) = rest[1..].find('`') {
                flush(&mut buf, &mut runs);
                runs.push(MdInlineRun {
                    text: rest[1..1 + end].to_string(),
                    bold: false,
                    italic: false,
                    code: true,
                    strike: false,
                    link: false,
                });
                i += end + 2;
                continue;
            }
        }

        if rest.starts_with("**") || rest.starts_with("__") {
            let delim = &rest[..2];
            if let Some(end) = rest[2..].find(delim)
                && end > 0
            {
                flush(&mut buf, &mut runs);
                runs.push(MdInlineRun {
                    text: rest[2..2 + end].to_string(),
                    bold: true,
                    italic: false,
                    code: false,
                    strike: false,
                    link: false,
                });
                i += end + 4;
                continue;
            }
        }

        if rest.starts_with("~~") {
            if let Some(end) = rest[2..].find("~~")
                && end > 0
            {
                flush(&mut buf, &mut runs);
                runs.push(MdInlineRun {
                    text: rest[2..2 + end].to_string(),
                    bold: false,
                    italic: false,
                    code: false,
                    strike: true,
                    link: false,
                });
                i += end + 4;
                continue;
            }
        }

        if rest.starts_with('[') {
            if let Some(close_br) = rest.find("](")
                && let Some(close_par) = rest[close_br + 2..].find(')')
            {
                let label = &rest[1..close_br];
                if !label.is_empty() {
                    flush(&mut buf, &mut runs);
                    runs.push(MdInlineRun {
                        text: label.to_string(),
                        bold: false,
                        italic: false,
                        code: false,
                        strike: false,
                        link: true,
                    });
                    i += close_br + 2 + close_par + 1;
                    continue;
                }
            }
        }

        if rest.starts_with('*') && !rest.starts_with("**") {
            if let Some(end) = rest[1..].find('*')
                && end > 0
                && !rest[1..1 + end].starts_with(' ')
            {
                flush(&mut buf, &mut runs);
                runs.push(MdInlineRun {
                    text: rest[1..1 + end].to_string(),
                    bold: false,
                    italic: true,
                    code: false,
                    strike: false,
                    link: false,
                });
                i += end + 2;
                continue;
            }
        }

        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }

    flush(&mut buf, &mut runs);
    if runs.is_empty() {
        runs.push(MdInlineRun {
            text: String::new(),
            bold: false,
            italic: false,
            code: false,
            strike: false,
            link: false,
        });
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_tables_lists_and_code() {
        let md = "# 影像分析\n\n- **右肺上叶**：实性结节 `8.7 mm`\n\n| 编号 | 直径 |\n|---|---|\n| N01 | 8.7mm |\n\n```json\n{\"ok\":true}\n```\n";
        let blocks = parse_markdown_blocks(md);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], MdBlock::BulletList(_)));
        assert!(matches!(blocks[2], MdBlock::Table { .. }));
        assert!(matches!(blocks[3], MdBlock::CodeBlock { .. }));
    }

    #[test]
    fn inline_runs_extract_bold_code_and_links() {
        let runs = parse_inline_runs("检查 **肺结节** `8.7mm` 参考 [指南](https://example.com)");
        assert!(runs.iter().any(|r| r.bold && r.text == "肺结节"));
        assert!(runs.iter().any(|r| r.code && r.text == "8.7mm"));
        assert!(runs.iter().any(|r| r.link && r.text == "指南"));
    }
}
