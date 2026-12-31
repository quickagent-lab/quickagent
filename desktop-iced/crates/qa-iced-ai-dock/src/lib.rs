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

/// Starter quick prompt chip displayed in the empty-session hero card.
#[derive(Debug, Clone)]
pub struct AiDockQuickPrompt {
    pub label: String,
    pub prompt: String,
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
    PickFolderAttachment,
    RemoveAttachment(usize),
    EditorAction(text_editor::Action),
    Send,
    Stop,
    OpenModelSettings,
    DismissContextChip,
}

/// View-model driving [`view_ai_dock`]. Only `editor` needs to outlive the returned `Element<'a, AiDockEvent>`.
pub struct AiDockView<'a> {
    /// Theme tone (`PaperTone::PureWhite`, `WarmCotton`, or `FlatInk`).
    pub tone: PaperTone,
    /// Panel title shown beside the QuickAgent Q brand mark (e.g. `"AI 助手"` or `"代码问答"`).
    pub title: String,
    /// Greeting title shown when the active session has no messages yet.
    pub hero_title: String,
    /// Greeting subtitle shown under `hero_title`.
    pub hero_subtitle: String,
    /// Optional status badge next to the title (e.g. `"内网"`).
    pub header_badge: Option<String>,
    /// Show the `加宽 / 还原` width toggle button in the header.
    pub show_wide_toggle: bool,
    /// True when the drawer is currently in widened mode.
    pub is_wide: bool,
    /// Show an `×` close button in the top-right header.
    pub show_close_button: bool,
    /// Optional secondary folder-attach button label (e.g. `Some("+ 影像")` for QuickDICOM).
    pub folder_attach_label: Option<String>,
    /// Active session title shown in the sub-bar pill.
    pub active_session_title: String,
    /// Active session ID (for highlighting in the session list).
    pub active_session_id: Option<String>,
    /// Saved sessions for the inline session switcher drawer.
    pub sessions: Vec<AiDockSession>,
    /// Whether the inline session switcher drawer is expanded.
    pub sessions_open: bool,
    /// Current search query inside the session switcher drawer.
    pub session_query: String,
    /// Scope filter pill labels (e.g. `vec!["全部".into(), "当前病例".into()]`).
    pub scope_labels: Vec<String>,
    /// Currently selected scope index into `scope_labels`.
    pub active_scope: usize,
    /// Messages in the active session.
    pub messages: Vec<AiDockMessage>,
    /// Indices of assistant messages whose thinking/tool process section is expanded.
    pub expanded_processes: &'a HashSet<usize>,
    /// Pending attachments staged inside the composer.
    pub pending_attachments: Vec<AiDockAttachment>,
    /// Multi-line composer editor content.
    pub editor: &'a text_editor::Content,
    /// Plain text mirror of `editor` (used to decide send button state).
    pub input_text: String,
    /// Placeholder text inside the composer.
    pub placeholder: String,
    /// True while the AI turn is actively running.
    pub running: bool,
    /// Status text shown while running (e.g. `"正在分析并操作阅片视口…"`).
    pub running_label: String,
    /// Optional live context chip shown right above the composer input (e.g. `"QuickDICOM · LIDC-0068 · 4 处结节"`).
    pub context_chip: Option<String>,
    /// Whether the context chip can be dismissed.
    pub context_dismissible: bool,
    /// Model name displayed in the bottom-right model selector pill.
    pub model_label: String,
    /// Short feedback toast shown briefly in the sub-bar (e.g. `"已复制"`).
    pub copy_toast: Option<String>,
    /// Starter quick prompts shown in the empty hero card.
    pub quick_prompts: Vec<AiDockQuickPrompt>,
    /// Current panel width in logical pixels.
    pub panel_width: f32,
}
