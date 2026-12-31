//! Reusable QuickAgent Pure-Paper / FlatInk side AI chat dock and GFM + LaTeX Markdown renderer.
//!
//! Designed so standalone QuickAgent Lab desktop apps (`QuickDICOM`, `QuickBox`, etc.) share the
//! exact same side AI chat visual DNA, brand marks, icons, theme tokens, Markdown renderer,
//! session switcher, execution trace collapse, and elevated composer as QuickAgent itself — with
//! zero dependency on the QuickAgent host kernel.

pub mod dock;
pub mod markdown;

use iced::widget::text_editor;
use std::collections::HashSet;
use std::path::PathBuf;

pub use dock::view_ai_dock;
pub use markdown::{
    MdBlock, MdInlineRun, parse_inline_runs, parse_markdown_blocks, reasoning_summary_line,
    render_markdown, render_reasoning_markdown,
};
pub use qa_iced_core::theme::{Palette, PaperTone};

/// Role of a message rendered in the shared AI chat timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiDockRole {
    User,
    Assistant,
}

/// Summary of a single tool invocation shown inside an assistant message's collapsible process trace.
#[derive(Debug, Clone)]
pub struct AiDockToolTrace {
    pub name: String,
    pub summary: String,
    pub ok: bool,
}

/// File or image attachment attached to a user message or pending inside the composer.
#[derive(Debug, Clone)]
pub struct AiDockAttachment {
    pub name: String,
    pub path: Option<PathBuf>,
    pub is_image: bool,
    pub size_label: Option<String>,
}

/// Single chat message in the AI dock timeline.
#[derive(Debug, Clone)]
pub struct AiDockMessage {
    pub role: AiDockRole,
    pub content: String,
    pub reasoning: Option<String>,
    pub tool_traces: Vec<AiDockToolTrace>,
    pub attachments: Vec<AiDockAttachment>,
    pub elapsed_ms: Option<u64>,
}

/// Summary of a saved session shown inside the inline session switcher drawer.
#[derive(Debug, Clone)]
pub struct AiDockSession {
    pub id: String,
    pub title: String,
    pub updated_label: String,
    pub message_count: usize,
    pub pinned: bool,
    pub context_tag: Option<String>,
}

/// Quick starter prompt chip displayed in the empty-session hero card.
#[derive(Debug, Clone, Copy)]
pub struct AiDockQuickPrompt<'a> {
    pub label: &'a str,
    pub prompt: &'a str,
}

/// Events emitted by [`view_ai_dock`]. Host apps map these directly into their own `Message` enum.
#[derive(Debug, Clone)]
pub enum AiDockEvent {
    ToggleSessions,
    NewSession,
    SelectSession(String),
    TogglePinSession(String),
    DeleteSession(String),
    SessionQueryChanged(String),
    SetSessionScope(usize),
    ToggleWide,
    CloseDock,
    ToggleProcess(usize),
    CopyText { text: String, toast: String },
    QuickPrompt(String),
    PickAttachment,
    RemoveAttachment(usize),
    EditorAction(text_editor::Action),
    Send,
    Stop,
    OpenModelSettings,
    DismissContextChip,
}

/// Borrowed view-model driving [`view_ai_dock`].
pub struct AiDockView<'a> {
    /// Theme tone (`PaperTone::PureWhite`, `WarmCotton`, or `FlatInk`).
    pub tone: PaperTone,
    /// Panel title shown beside the QuickAgent Q brand mark (e.g. `"AI 助手"` or `"代码问答"`).
    pub title: &'a str,
    /// Greeting title shown when the active session has no messages yet.
    pub hero_title: &'a str,
    /// Greeting subtitle shown under `hero_title`.
    pub hero_subtitle: &'a str,
    /// Optional status badge next to the title (e.g. `"内网"`).
    pub header_badge: Option<&'a str>,
    /// Show the `⤢ 加宽 / ⤡ 还原` width toggle button in the header.
    pub show_wide_toggle: bool,
    /// True when the drawer is currently in widened mode.
    pub is_wide: bool,
    /// Show an `×` close button in the top-right header.
    pub show_close_button: bool,
    /// Active session title shown in the sub-bar pill.
    pub active_session_title: &'a str,
    /// Active session ID (for highlighting in the session list).
    pub active_session_id: Option<&'a str>,
    /// Saved sessions for the inline session switcher drawer.
    pub sessions: &'a [AiDockSession],
    /// Whether the inline session switcher drawer is expanded.
    pub sessions_open: bool,
    /// Current search query inside the session switcher drawer.
    pub session_query: &'a str,
    /// Scope filter pill labels (e.g. `&["全部", "当前病例"]`).
    pub scope_labels: &'a [&'a str],
    /// Currently selected scope index into `scope_labels`.
    pub active_scope: usize,
    /// Messages in the active session.
    pub messages: &'a [AiDockMessage],
    /// Indices of assistant messages whose thinking/tool process section is expanded.
    pub expanded_processes: &'a HashSet<usize>,
    /// Pending attachments staged inside the composer.
    pub pending_attachments: &'a [AiDockAttachment],
    /// Multi-line composer editor content.
    pub editor: &'a text_editor::Content,
    /// Plain text mirror of `editor` (used to decide send button state).
    pub input_text: &'a str,
    /// Placeholder text inside the composer.
    pub placeholder: &'a str,
    /// True while the AI turn is actively running.
    pub running: bool,
    /// Status text shown while running (e.g. `"正在分析并操作阅片视口…"`).
    pub running_label: &'a str,
    /// Optional live context chip shown right above the composer input (e.g. `"QuickDICOM · LIDC-0068 · 4 处结节"`).
    pub context_chip: Option<&'a str>,
    /// Whether the context chip can be dismissed.
    pub context_dismissible: bool,
    /// Model name displayed in the bottom-right model selector pill.
    pub model_label: &'a str,
    /// Short feedback toast shown briefly in the sub-bar (e.g. `"已复制"`).
    pub copy_toast: Option<&'a str>,
    /// Starter quick prompts shown in the empty hero card.
    pub quick_prompts: &'a [AiDockQuickPrompt<'a>],
    /// Current panel width in logical pixels.
    pub panel_width: f32,
}
