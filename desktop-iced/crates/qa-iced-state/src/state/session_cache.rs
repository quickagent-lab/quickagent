//! Bounded LRU in-memory session cache shared between Chat and Flow views.
//!
//! Switching between sessions parks the outgoing session's projected transcript,
//! event index, pagination cursors, derived evidence, disclosures, and Flow state
//! in O(1) via `std::mem::take`. Switching back restores everything instantaneously
//! (0ms, no blank flash, no lost earlier pages) while a silent `?after_seq=` delta
//! catches up any events emitted in the background.

use super::*;
use crate::kernel::*;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

const DEFAULT_MAX_CACHED_SESSIONS: usize = 12;
const DEFAULT_MAX_CACHED_BLOCKS: usize = 12_000;

pub struct CachedSessionTranscript {
    pub events: EventIndex,
    pub transcript_cursor: TranscriptCursor,
    pub transcript_blocks: Arc<Vec<TranscriptBlock>>,
    pub chat_history_start: Option<usize>,
    pub chat_has_more_history: bool,
    pub chat_oldest_seq: Option<i64>,
    pub cached_changes: Vec<TurnChangeSummary>,
    pub cached_approvals: Vec<PendingApproval>,
    pub cached_plan: Vec<PlanStepItem>,
    pub cached_notes: Vec<NoteProposalItem>,
    pub cached_context: Option<ContextUsageSummary>,
    pub cached_visuals: Vec<VisualEvidenceItem>,
    pub expanded_tools: HashSet<i64>,
    pub tool_details: HashMap<i64, CompactText>,
    pub toggled_json_paths: HashSet<String>,
    pub expanded_process: HashSet<i64>,
    pub plan_expanded: Option<bool>,
    pub chat_scrolled_away: bool,
    pub flow_frames: Vec<TaskFrameItem>,
    pub flow_turn_statuses: Vec<BlueprintTurnStatus>,
    pub flow_selected_turn: Option<usize>,
    pub flow_selected_frame_id: Option<String>,
}

pub struct SessionTranscriptCache {
    max_sessions: usize,
    max_total_blocks: usize,
    order: VecDeque<String>,
    entries: HashMap<String, CachedSessionTranscript>,
}

impl Default for SessionTranscriptCache {
    fn default() -> Self {
        Self::with_limits(DEFAULT_MAX_CACHED_SESSIONS, DEFAULT_MAX_CACHED_BLOCKS)
    }
}

impl SessionTranscriptCache {
    pub fn with_limits(max_sessions: usize, max_total_blocks: usize) -> Self {
        Self {
            max_sessions: max_sessions.max(1),
            max_total_blocks: max_total_blocks.max(1),
            order: VecDeque::new(),
            entries: HashMap::new(),
        }
    }

    pub fn put(&mut self, task_id: String, entry: CachedSessionTranscript) {
        self.order.retain(|id| id != &task_id);
        self.entries.insert(task_id.clone(), entry);
        self.order.push_back(task_id);
        self.evict_excess();
    }

    pub fn take(&mut self, task_id: &str) -> Option<CachedSessionTranscript> {
        let entry = self.entries.remove(task_id)?;
        self.order.retain(|id| id != task_id);
        Some(entry)
    }

    pub fn invalidate(&mut self, task_id: &str) {
        if self.entries.remove(task_id).is_some() {
            self.order.retain(|id| id != task_id);
        }
    }

    pub fn contains(&self, task_id: &str) -> bool {
        self.entries.contains_key(task_id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn total_blocks(&self) -> usize {
        self.entries
            .values()
            .map(|entry| entry.transcript_blocks.len())
            .sum()
    }

    fn evict_excess(&mut self) {
        while self.entries.len() > self.max_sessions {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        while self.entries.len() > 1 && self.total_blocks() > self.max_total_blocks {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

impl AppRuntime {
    /// Park the currently active session's loaded transcript + Flow state into the LRU cache
    /// before switching away so returning to it restores in 0ms without re-fetching earlier turns.
    pub fn park_active_session_cache(&mut self) {
        let Some(task_id) = self.active_task_id.clone() else {
            return;
        };
        if self.events.tail.is_none() && self.transcript_blocks.is_empty() {
            return;
        }
        let flow_matches = self.flow.task_id.as_deref() == Some(task_id.as_str());
        let entry = CachedSessionTranscript {
            events: std::mem::take(&mut self.events),
            transcript_cursor: std::mem::take(&mut self.transcript_cursor),
            transcript_blocks: std::mem::take(&mut self.transcript_blocks),
            chat_history_start: self.chat_history_start.take(),
            chat_has_more_history: std::mem::take(&mut self.chat_has_more_history),
            chat_oldest_seq: self.chat_oldest_seq.take(),
            cached_changes: std::mem::take(&mut self.cached_changes),
            cached_approvals: std::mem::take(&mut self.cached_approvals),
            cached_plan: std::mem::take(&mut self.cached_plan),
            cached_notes: std::mem::take(&mut self.cached_notes),
            cached_context: self.cached_context.take(),
            cached_visuals: std::mem::take(&mut self.cached_visuals),
            expanded_tools: std::mem::take(&mut self.expanded_tools),
            tool_details: std::mem::take(&mut self.tool_details),
            toggled_json_paths: std::mem::take(&mut self.toggled_json_paths),
            expanded_process: std::mem::take(&mut self.expanded_process),
            plan_expanded: self.plan_expanded.take(),
            chat_scrolled_away: std::mem::take(&mut self.chat_scrolled_away),
            flow_frames: if flow_matches {
                std::mem::take(&mut self.flow.frames)
            } else {
                Vec::new()
            },
            flow_turn_statuses: if flow_matches {
                std::mem::take(&mut self.flow.turn_statuses)
            } else {
                Vec::new()
            },
            flow_selected_turn: if flow_matches {
                self.flow.selected_turn.take()
            } else {
                None
            },
            flow_selected_frame_id: if flow_matches {
                self.flow.selected_frame_id.take()
            } else {
                None
            },
        };
        self.pending_tool_details.clear();
        self.select_mode = false;
        self.select_editor = iced::widget::text_editor::Content::new();
        self.session_cache.put(task_id, entry);
    }

    /// Restore a previously parked session from the LRU cache in O(1).
    /// Returns `true` on a cache hit.
    pub fn restore_session_from_cache(&mut self, task_id: &str) -> bool {
        let Some(entry) = self.session_cache.take(task_id) else {
            return false;
        };
        self.events = entry.events;
        self.transcript_cursor = entry.transcript_cursor;
        self.transcript_blocks = entry.transcript_blocks;
        self.chat_history_start = entry.chat_history_start;
        self.chat_has_more_history = entry.chat_has_more_history;
        self.chat_oldest_seq = entry.chat_oldest_seq;
        self.loading_earlier_chat = false;
        self.cached_changes = entry.cached_changes;
        self.cached_approvals = entry.cached_approvals;
        self.cached_plan = entry.cached_plan;
        self.cached_notes = entry.cached_notes;
        self.cached_context = entry.cached_context;
        self.cached_visuals = entry.cached_visuals;
        self.expanded_tools = entry.expanded_tools;
        self.tool_details = entry.tool_details;
        self.pending_tool_details.clear();
        self.toggled_json_paths = entry.toggled_json_paths;
        self.expanded_process = entry.expanded_process;
        self.plan_expanded = entry.plan_expanded;
        self.chat_scrolled_away = entry.chat_scrolled_away;
        self.select_mode = false;
        self.select_editor = iced::widget::text_editor::Content::new();
        self.flow.task_id = Some(task_id.to_owned());
        self.flow.frames = entry.flow_frames;
        self.flow.turn_statuses = entry.flow_turn_statuses;
        self.flow.selected_turn = entry.flow_selected_turn;
        self.flow.selected_frame_id = entry.flow_selected_frame_id;
        self.flow.turn_status_error = None;
        self.sync_main_stream_cursor();
        true
    }

    pub fn invalidate_session_cache(&mut self, task_id: &str) {
        self.session_cache.invalidate(task_id);
    }

    /// Smallest positive turn number currently loaded in the shared transcript.
    pub fn oldest_loaded_turn(&self) -> Option<usize> {
        self.transcript_blocks
            .iter()
            .filter_map(|blk| match blk {
                TranscriptBlock::User { turn, .. } | TranscriptBlock::Assistant { turn, .. }
                    if *turn > 0 =>
                {
                    Some(*turn)
                }
                _ => None,
            })
            .min()
    }

    /// Set of all positive turn numbers currently loaded in the shared transcript.
    pub fn loaded_turns_set(&self) -> BTreeSet<usize> {
        self.transcript_blocks
            .iter()
            .filter_map(|blk| match blk {
                TranscriptBlock::User { turn, .. } | TranscriptBlock::Assistant { turn, .. }
                    if *turn > 0 =>
                {
                    Some(*turn)
                }
                _ => None,
            })
            .collect()
    }
}
