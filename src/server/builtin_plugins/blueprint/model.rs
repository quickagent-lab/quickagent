use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

macro_rules! kind {
    ($name:ident, $first:ident $(, $other:ident)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub(super) enum $name { #[default] $first, $($other),* }
    }
}
kind!(ProjectKind, Fullstack, Frontend, Backend, Cli, Library);
kind!(
    EntityKind, Service, TriggerUi, TriggerApi, TriggerJob, Store, External, TestGuard,
    Concept, Document, Dataset, Person, Organization, Process, Policy, Decision, Asset, Host, Incident
);
kind!(Direction, Both, In, Out);
kind!(
    PortKind, Method, Event, Route, Tool, Query, Mutation, State, Guard
);
kind!(
    Relation, Calls, Triggers, Http, Reads, Writes, Emits, MustSync, Guards, Extends, Composes,
    RelatesTo, DependsOn, BelongsTo, PartOf, Defines, References, Owns, Produces, Consumes,
    Causes, Mitigates, Supersedes, DerivedFrom
);
kind!(Severity, Info, Warning, Critical);
kind!(PortStatus, Ok, Drifted, Missing);
kind!(PropertyKind, File, Symbol, Config, Env, Rule, ClassRef);

/// Strip optional `:line`, `:line-end`, `:line:col`, or `#Lline` suffix from an anchor path.
pub(super) fn strip_line_suffix(raw: &str) -> &str {
    let s = raw.trim();
    if let Some((head, tail)) = s.rsplit_once("#L")
        && !head.is_empty()
        && tail
            .split("-L")
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return head;
    }
    if !s.contains("://")
        && let Some((head, tail)) = s.rsplit_once(':')
        && head.len() > 1
        && !tail.is_empty()
        && tail
            .split(['-', ':'])
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return head;
    }
    s
}

/// Clean and validate a workspace-relative anchor path across Windows/Linux/macOS.
/// Rejects absolute paths, Windows drive letters, `..` traversal, and obvious temp artifacts.
pub(super) fn clean_anchor_ref(raw: &str) -> Option<String> {
    let value = raw.trim();
    let scheme = ["https://", "http://", "db://", "ssh://", "doc://", "session://"]
        .iter().find(|prefix| value.to_ascii_lowercase().starts_with(*prefix));
    if let Some(scheme) = scheme {
        let rest = &value[scheme.len()..];
        if rest.is_empty() || rest.split(['/', '?', '#']).any(|part| part == "..") {
            return None;
        }
        return Some(value.to_owned());
    }
    clean_anchor_path(value)
}

pub(super) fn clean_anchor_path(raw: &str) -> Option<String> {
    let stripped = strip_line_suffix(raw);
    let stripped = stripped
        .strip_prefix(r"\\?\")
        .or_else(|| stripped.strip_prefix("//?/"))
        .unwrap_or(stripped);
    let norm = normalize_rel_path(stripped);
    if norm.is_empty() || norm == "." || norm.starts_with('/') {
        return None;
    }
    let bytes = norm.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    if norm.split('/').any(|seg| seg == "..") {
        return None;
    }
    let lower = norm.to_ascii_lowercase();
    if lower.starts_with("tmp/")
        || lower.starts_with(".staging/")
        || lower.contains("/.staging/")
        || lower.ends_with(".tmp")
        || lower.ends_with(".log")
        || lower.contains(".part-")
    {
        return None;
    }
    Some(norm)
}

/// Normalize workspace-relative paths to POSIX `/` separators for cross-platform storage & matching.
pub(super) fn normalize_rel_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let mut s = replaced.as_str();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    let mut out = String::with_capacity(s.len());
    let mut prev_slash = false;
    for ch in s.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Manifest {
    pub version: u32,
    pub project_kind: ProjectKind,
    pub last_synced_commit: Option<String>,
    pub updated_at: String,
}
impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: 1,
            project_kind: ProjectKind::default(),
            last_synced_commit: None,
            updated_at: String::new(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct EntityProperty {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: PropertyKind,
    pub value: String,
    #[serde(default)]
    pub summary: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Port {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub direction: Direction,
    #[serde(default)]
    pub kind: PortKind,
    pub symbol: Option<String>,
    pub line_start: Option<usize>,
    pub line_end: Option<usize>,
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub summary: String,
}
#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct KgEntityLiveness {
    pub entity_id: String,
    pub qualified_name: String,
    pub status: PortStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic_anchors: Vec<String>,
    pub local_anchor_count: usize,
    pub alive_anchor_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_anchors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drifted_anchors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_ports: Vec<String>,
    #[serde(default)]
    pub relations_pruned: bool,
    #[serde(default)]
    pub pruned_relation_count: usize,
}
#[derive(Debug, Clone, Serialize)]
pub(super) struct PrunedRelation {
    pub edge_id: String,
    pub source_entity: String,
    pub target_entity: String,
    pub relation: Relation,
    pub origin: String,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize)]
pub(super) struct DriftedRelation {
    pub edge_id: String,
    pub source_entity: String,
    pub source_port: String,
    pub target_entity: String,
    pub target_port: String,
    pub relation: Relation,
    pub origin: String,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize)]
pub(super) struct MinimalUpdateItem {
    pub kind: String,
    pub target_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic_anchors: Vec<String>,
    pub reason: String,
    pub suggested_action: String,
}
#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct KgSyncSnapshot {
    pub has_live_workspace_code: bool,
    pub entities: BTreeMap<String, KgEntityLiveness>,
    pub pruned_entities: Vec<String>,
    pub drifted_entities: Vec<String>,
    pub pruned_relations: Vec<PrunedRelation>,
    pub drifted_relations: Vec<DriftedRelation>,
    pub minimal_updates: Vec<MinimalUpdateItem>,
}
#[derive(Debug, Default, Serialize)]
pub(super) struct VerifyReport {
    pub exists: bool,
    pub head_commit: Option<String>,
    pub last_synced_commit: Option<String>,
    #[serde(default)]
    pub base_commit_missing: bool,
    pub changed_files: Vec<String>,
    pub module_count: usize,
    pub node_count: usize,
    pub relation_count: usize,
    pub stale: bool,
    #[serde(default)]
    pub kg_entities: BTreeMap<String, KgEntityLiveness>,
    #[serde(default)]
    pub pruned_entities: Vec<String>,
    #[serde(default)]
    pub drifted_entities: Vec<String>,
    #[serde(default)]
    pub pruned_relations: Vec<PrunedRelation>,
    #[serde(default)]
    pub drifted_relations: Vec<DriftedRelation>,
    #[serde(default)]
    pub minimal_updates: Vec<MinimalUpdateItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct TurnProvenance {
    pub task_id: String,
    pub turn: usize,
    #[serde(default)]
    pub seq: Option<i64>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub updated_at: String,
}

impl TurnProvenance {
    pub(super) fn merge_recent(target: &mut Vec<Self>, incoming: Self) {
        if let Some(existing) = target.iter_mut().find(|item| item.task_id == incoming.task_id && item.turn == incoming.turn) {
            *existing = incoming;
        } else {
            target.push(incoming);
        }
        target.sort_by(|a,b| a.updated_at.cmp(&b.updated_at).then(a.task_id.cmp(&b.task_id)).then(a.turn.cmp(&b.turn)));
        if target.len() > 5 { target.drain(..target.len() - 5); }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SemanticRelation {
    #[serde(default)]
    pub id: String,
    pub source_entity: String,
    #[serde(default)]
    pub source_port: String,
    pub target_entity: String,
    #[serde(default)]
    pub target_port: String,
    #[serde(default)]
    pub relation: Relation,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub invariant: Option<String>,
    #[serde(default)]
    pub severity: Severity,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub provenance: Vec<TurnProvenance>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct SemanticRelationStore {
    #[serde(default)]
    pub relations: Vec<SemanticRelation>,
}
