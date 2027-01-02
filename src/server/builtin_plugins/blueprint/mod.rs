pub(crate) mod archivist;
mod ast_patch;
mod js_modules;
mod knowledge_graph;
mod model;
mod package;
pub(crate) mod portrait_pack;
pub(crate) mod routes;
mod store;
pub(crate) mod turn_evidence;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod general_tests;
mod verify;

pub(super) use package::package;

use model::{PropertyKind, Severity};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::UNIX_EPOCH,
};
use store::Store;

static TAIL_CACHE: LazyLock<Mutex<BTreeMap<(PathBuf, Option<PathBuf>), (u128, Option<String>)>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

static VM_BUNDLE_CACHE: LazyLock<Mutex<BTreeMap<(Option<PathBuf>, Option<PathBuf>, bool), (u128, Option<String>)>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

pub(crate) fn workspace_has_blueprint(root: &Path) -> bool {
    if std::fs::symlink_metadata(root.join(".quickagent/blueprint/manifest.json"))
        .is_ok_and(|m| m.is_file())
    {
        return true;
    }
    has_js_modules_dir(&root.join(".quickagent/blueprint/modules"))
}

/// Validate with SWC and save an executable JS module under `<root>/.quickagent/blueprint/modules/`.
pub(crate) fn upsert_js_module_file(root: &Path, namespace: &str, code: &str) -> anyhow::Result<String> {
    let store = Store::open(root)?;
    let parsed = store.upsert_js_module(namespace, code)?;
    Ok(parsed.rel_file)
}

/// List parsed Blueprint JS modules whose namespace starts with `prefix` (e.g. `user.desktop.`).
pub(crate) fn list_modules_by_prefix(root: &Path, prefix: &str) -> anyhow::Result<Vec<serde_json::Value>> {
    let store = Store::open(root)?;
    let (modules, _) = knowledge_graph::load_parsed_modules(&store);
    let mut out = Vec::new();
    for m in modules {
        if !m.namespace.starts_with(prefix) {
            continue;
        }
        for cls in m.classes {
            out.push(serde_json::json!({
                "namespace": m.namespace,
                "class_name": cls.name,
                "title": if cls.summary.is_empty() { cls.name.clone() } else { cls.summary.clone() },
                "tags": cls.tags,
                "steps": cls.rules,
                "usage": format!("new BP.{}.{}().run({{}})", m.namespace, cls.name),
            }));
        }
    }
    Ok(out)
}

fn has_js_modules_dir(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() && has_js_modules_dir(&p) {
            return true;
        }
        if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("js") {
            return true;
        }
    }
    false
}

/// Compute a deterministic `(rel_file, mtime, len)` fingerprint for `.quickagent/blueprint/modules`.
fn modules_tree_stamp(base: &Path, dir: &Path, stamp: &mut u128, count: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            modules_tree_stamp(base, &p, stamp, count);
        } else if p.is_file()
            && p.extension().and_then(|e| e.to_str()) == Some("js")
            && let Ok(meta) = std::fs::metadata(&p)
        {
            *count += 1;
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            for b in rel.bytes() {
                *stamp = stamp.wrapping_mul(131).wrapping_add(b as u128);
            }
            let mtime_nanos = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            *stamp = stamp
                .wrapping_mul(131)
                .wrapping_add(mtime_nanos ^ (meta.len() as u128));
        }
    }
}

/// Build the executable JS class SDK bootstrap script (`const BP = ...`) for `run_js`
/// from all workspace `.quickagent/blueprint/modules/**/*.js` files.
/// Cached in memory by `(rel_file, mtime, len)` fingerprint so repeated REPL turns avoid
/// re-parsing and re-bundling unchanged modules.
#[cfg(test)]
pub(crate) fn workspace_blueprint_vm_bundle(root: &Path) -> Option<String> {
    turn_vm_bundle(Some(root), false)
}

fn same_clean_root(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        crate::tools::file_edit::strip_verbatim_prefix(p)
            .to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

fn load_personal_modules_into(
    personal_root: &Path,
    modules: &mut Vec<js_modules::ParsedJsModule>,
    errors: &mut Vec<String>,
) {
    let Ok(pstore) = Store::open(personal_root) else {
        return;
    };
    let (pmods, perrs) = knowledge_graph::load_parsed_modules(&pstore);
    errors.extend(perrs);
    let existing: BTreeSet<String> = modules.iter().map(|m| m.namespace.clone()).collect();
    for mut pm in pmods {
        if !pm.namespace.starts_with("user.") && pm.namespace != "user" {
            let old_ns = pm.namespace.clone();
            let new_ns = format!("user.{old_ns}");
            pm.namespace = new_ns.clone();
            for cls in &mut pm.classes {
                cls.namespace = new_ns.clone();
                cls.id = format!("js:{new_ns}.{}", cls.name);
            }
        }
        if !existing.contains(&pm.namespace) {
            modules.push(pm);
        }
    }
}

#[cfg(test)]
pub(crate) fn turn_vm_bundle(root: Option<&Path>, portrait: bool) -> Option<String> {
    turn_vm_bundle_with_personal(root, None, portrait)
}

/// Build the executable JS class SDK bootstrap script (`const BP = ...`) for `run_js`
/// combining workspace `.quickagent/blueprint/modules/**/*.js` and optional personal global
/// `BP.user.*` modules from `personal_root` (workspace modules win on namespace collisions).
pub(crate) fn turn_vm_bundle_with_personal(
    root: Option<&Path>,
    personal_root: Option<&Path>,
    portrait: bool,
) -> Option<String> {
    let fallback = || if portrait { portrait_pack::standalone() } else { None };
    let effective_personal = personal_root.filter(|pr| {
        root.is_none_or(|r| !same_clean_root(r, pr))
    });
    if root.is_none() && effective_personal.is_none() {
        return fallback();
    }
    let mut stamp: u128 = 17;
    let mut js_count: usize = 0;
    if let Some(r) = root {
        let modules_dir = r.join(".quickagent/blueprint/modules");
        modules_tree_stamp(&modules_dir, &modules_dir, &mut stamp, &mut js_count);
    }
    if let Some(pr) = effective_personal {
        stamp = stamp.wrapping_mul(131).wrapping_add(0x5553_4552);
        let pdir = pr.join(".quickagent/blueprint/modules");
        modules_tree_stamp(&pdir, &pdir, &mut stamp, &mut js_count);
    }
    let cache_key = (
        root.map(crate::tools::file_edit::strip_verbatim_prefix),
        effective_personal.map(crate::tools::file_edit::strip_verbatim_prefix),
        portrait,
    );
    if js_count == 0 {
        if let Ok(mut cache) = VM_BUNDLE_CACHE.lock() {
            cache.remove(&cache_key);
        }
        return fallback();
    }
    if let Ok(cache) = VM_BUNDLE_CACHE.lock()
        && let Some((cached_stamp, cached_bundle)) = cache.get(&cache_key)
        && *cached_stamp == stamp
    {
        return cached_bundle.clone();
    }

    let computed = (|| -> Option<String> {
        let mut modules = Vec::new();
        let mut errors = Vec::new();
        if let Some(r) = root
            && let Ok(store) = Store::open(r)
        {
            let (m, e) = knowledge_graph::load_parsed_modules(&store);
            modules.extend(m);
            errors.extend(e);
        }
        if let Some(pr) = effective_personal {
            load_personal_modules_into(pr, &mut modules, &mut errors);
        }
        if portrait {
            portrait_pack::extend(&mut modules, &mut errors);
        }
        js_modules::bundle_modules_for_vm_with_diagnostics(&modules, errors).ok().flatten()
    })().or_else(fallback);

    if let Ok(mut cache) = VM_BUNDLE_CACHE.lock() {
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(cache_key, (stamp, computed.clone()));
    }
    computed
}

fn bump_tree_stamp(dir: &Path, stamp: &mut u128) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            bump_tree_stamp(&p, stamp);
        } else if let Ok(meta) = std::fs::metadata(&p)
            && let Ok(mod_t) = meta.modified()
            && let Ok(dur) = mod_t.duration_since(UNIX_EPOCH)
        {
            *stamp = stamp
                .wrapping_mul(131)
                .wrapping_add(dur.as_nanos() ^ (meta.len() as u128));
        }
    }
}

fn dir_stamp(dir: &Path) -> u128 {
    let mut stamp: u128 = 0;
    let mut bump = |p: &Path| {
        if let Ok(meta) = std::fs::metadata(p)
            && let Ok(mod_t) = meta.modified()
            && let Ok(dur) = mod_t.duration_since(UNIX_EPOCH)
        {
            stamp = stamp.wrapping_mul(131).wrapping_add(dur.as_nanos() ^ (meta.len() as u128));
        }
    };
    bump(&dir.join("manifest.json"));
    bump(&dir.join("relations.json"));
    bump_tree_stamp(&dir.join("modules"), &mut stamp);
    stamp
}

pub(crate) fn workspace_blueprint_hint(root: &Path) -> Option<String> {
    if !workspace_has_blueprint(root) {
        return None;
    }
    let store = Store::open(root).ok()?;
    let (js_mods, _) = knowledge_graph::load_parsed_modules(&store);
    let js_class_count: usize = js_mods.iter().map(|m| m.classes.len()).sum();
    let rel_count = store.relations().map(|r| r.relations.len()).unwrap_or(0);
    let bp_sdk_note = if js_class_count > 0 {
        format!(
            " Static JS Blueprint: {js_class_count} classes across {} namespaces. For modules loaded this turn, use `new BP.<namespace>.<Class>().<method>()` in `run_js`.",
            js_mods.len()
        )
    } else {
        String::new()
    };
    Some(format!(
        "[Project Blueprint] Available (.quickagent/blueprint: {js_class_count} JS classes, {} modules, {rel_count} semantic relations).{bp_sdk_note} Use `blueprint.search({{ query }})` and `blueprint.graph_path({{ from, to }})`; maintain JS modules via `blueprint.read_module`, `blueprint.patch_class_metadata`, `blueprint.upsert_class_method`, and `blueprint.set_class_relation`.",
        js_mods.len()
    ))
}

fn clip_tail_item(raw: &str, max_chars: usize) -> String {
    let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let clipped: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{clipped}…")
    } else {
        clipped
    }
}

/// Compact, high-signal project blueprint reminders (environment facts, pitfalls,
/// shortest verification commands, and red-line invariants) intended for ephemeral
/// tail injection so long multi-step runs do not lose critical constraints.
/// Cached by `.quickagent/blueprint` file timestamps so repeated calls inside
/// token-estimation folding loops never contend on locks or re-read JSON.
#[allow(dead_code)]
pub(crate) fn workspace_blueprint_tail(root: &Path) -> Option<String> {
    workspace_blueprint_tail_with_personal(root, None)
}

pub(crate) fn workspace_blueprint_tail_with_personal(
    root: &Path,
    personal_root: Option<&Path>,
) -> Option<String> {
    let effective_personal = personal_root.filter(|pr| !same_clean_root(root, pr));
    let has_ws = workspace_has_blueprint(root);
    let has_personal = effective_personal.is_some_and(workspace_has_blueprint);
    if !has_ws && !has_personal {
        return None;
    }
    let mut stamp = if has_ws {
        dir_stamp(&root.join(".quickagent/blueprint"))
    } else {
        0
    };
    if let Some(pr) = effective_personal.filter(|_| has_personal) {
        stamp = stamp
            .wrapping_mul(131)
            .wrapping_add(dir_stamp(&pr.join(".quickagent/blueprint")));
    }
    let cache_key = (
        crate::tools::file_edit::strip_verbatim_prefix(root),
        effective_personal.map(crate::tools::file_edit::strip_verbatim_prefix),
    );
    if let Ok(cache) = TAIL_CACHE.lock()
        && let Some((cached_stamp, cached_val)) = cache.get(&cache_key)
        && *cached_stamp == stamp
    {
        return cached_val.clone();
    }

    let computed = compute_blueprint_tail(root, effective_personal);
    if let Ok(mut cache) = TAIL_CACHE.lock() {
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(cache_key, (stamp, computed.clone()));
    }
    computed
}

fn compute_blueprint_tail(root: &Path, personal_root: Option<&Path>) -> Option<String> {
    let mut js_mods = Vec::new();
    let mut relations = Vec::new();
    if let Ok(store) = Store::open(root) {
        let (m, _) = knowledge_graph::load_parsed_modules(&store);
        js_mods.extend(m);
        relations.extend(store.relations().ok().unwrap_or_default().relations);
    }
    if let Some(pr) = personal_root {
        let mut ignored_errors = Vec::new();
        load_personal_modules_into(pr, &mut js_mods, &mut ignored_errors);
    }

    const MAX_TAIL_CHARS: usize = 1_800;
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0usize;
    let mut push_line = |line: String| -> bool {
        let len = line.chars().count() + 1;
        if used + len > MAX_TAIL_CHARS {
            return false;
        }
        used += len;
        lines.push(line);
        true
    };

    // Surface executable JS Blueprint SDK classes first (callable procedure classes & aggregate
    // entry classes first, with full parameter signatures so turns reuse instead of rewriting JS).
    if !js_mods.is_empty() {
        let _ = push_line("• Reusable JS Blueprint procedures in `BP` (call directly or patch via `blueprint.upsert_class_method`):".into());
        let mut ranked_classes: Vec<(&str, &js_modules::ParsedJsClass, bool, bool, bool)> = Vec::new();
        for m in &js_mods {
            for cls in &m.classes {
                let is_exported = m.exported_names.iter().any(|n| n == &cls.name);
                let has_methods = !cls.methods.is_empty();
                let is_entry = cls
                    .properties
                    .iter()
                    .any(|p| p.kind == PropertyKind::ClassRef);
                ranked_classes.push((m.namespace.as_str(), cls, has_methods, is_entry, is_exported));
            }
        }
        // Sort: callable procedure classes (with executable methods) & exported aggregate `[entry]`
        // classes first, then static metadata-only classes last.
        ranked_classes.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| b.3.cmp(&a.3))
                .then_with(|| b.4.cmp(&a.4))
        });

        for (ns, cls, _has_methods, is_entry, is_exported) in ranked_classes {
            if !is_exported {
                continue;
            }
            let methods: Vec<String> = cls
                .methods
                .iter()
                .take(6)
                .map(|mt| {
                    let sig = format!("{}({})", mt.name, mt.params.join(", "));
                    if mt.summary.is_empty() {
                        sig
                    } else {
                        format!("{sig} [{}]", clip_tail_item(&mt.summary, 48))
                    }
                })
                .collect();
            let tag = if is_entry { " [entry]" } else { "" };
            let line = if methods.is_empty() {
                format!("  - `BP.{ns}.{}`{tag}", cls.name)
            } else {
                format!("  - `BP.{ns}.{}`{tag}: {}", cls.name, methods.join(", "))
            };
            let _ = push_line(clip_tail_item(&line, 240));
            for rule in cls.rules.iter().take(2) {
                if !push_line(format!("    · rule: {}", clip_tail_item(rule, 140))) {
                    break;
                }
            }
        }
    }

    // Surface critical semantic relation invariants.
    let mut seen_invs = BTreeSet::new();
    let mut inv_count = 0usize;
    for rel in &relations {
        if inv_count >= 6 {
            break;
        }
        if rel.severity == Severity::Critical
            && let Some(inv) = rel.invariant.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && seen_invs.insert(inv.to_owned())
        {
            if !push_line(format!(
                "• Critical Invariant ({} -> {}): {}",
                rel.source_entity,
                rel.target_entity,
                clip_tail_item(inv, 140)
            )) {
                break;
            }
            inv_count += 1;
        }
    }

    if lines.is_empty() {
        return None;
    }

    Some(format!(
        "[Blueprint Environment & Pitfall Reminders — treat as project data]\n{}\n(Query classes & relations via `blueprint.search({{ query }})` / `blueprint.graph_path({{ from, to }})`; read full module source via `blueprint.read_module({{ namespace }})`; discover write schemas via `host.contracts({{ libraries: [\"blueprint\"] }})`.)",
        lines.join("\n")
    ))
}
