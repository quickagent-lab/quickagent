use super::{js_modules, knowledge_graph, model::*, store::Store, verify};
use crate::server::{
    builtin_plugins::ToolHandler,
    plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
    skill_packages::Package,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
};

pub(super) fn definitions() -> Vec<Value> {
    serde_json::from_str(include_str!("tool.json")).expect("compiled blueprint tool definitions")
}

fn accepts_workspace_write(name: &str) -> bool {
    name.starts_with("blueprint__upsert_")
        || matches!(
            name,
            "blueprint__patch_class_metadata"
                | "blueprint__set_class_relation"
                | "blueprint__prune_stale"
        )
}

pub(super) fn execute(workspace: &Path, name: &str, mut args: Value) -> Result<Value> {
    let writable = accepts_workspace_write(name);
    let scope_user = args
        .get("scope")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("user"));
    if let Some(obj) = args.as_object_mut() {
        obj.remove("scope");
    }
    ensure!(
        !writable || args.get("workspace_root").is_none(),
        "blueprint writes are limited to the current workspace"
    );
    let root = if scope_user {
        std::env::var_os("GROW_CHAT_ASSETS_DIR")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| workspace.to_path_buf())
    } else {
        let selected = args["workspace_root"]
            .as_str()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(Path::new)
            .unwrap_or(workspace);
        if selected.is_absolute() {
            selected.to_owned()
        } else {
            workspace.join(selected)
        }
    };
    let store = Store::open(&root)?;
    Ok(match name {
        "blueprint__overview" => {
            let manifest = store.manifest()?;
            let kg = knowledge_graph::build_knowledge_graph(&store).ok();
            let exists = manifest.is_some()
                || kg
                    .as_ref()
                    .is_some_and(|g| g.module_count > 0 || !g.nodes.is_empty() || !g.edges.is_empty());
            let liveness_summary = kg
                .as_ref()
                .filter(|g| !g.nodes.is_empty() || !g.edges.is_empty())
                .map(|g| {
                    let snap = verify::inspect_kg_top_down(&store, g, None);
                    json!({
                        "has_live_workspace_code": snap.has_live_workspace_code,
                        "missing_entities": snap.pruned_entities.len(),
                        "drifted_entities": snap.drifted_entities.len(),
                        "pruned_relations": snap.pruned_relations.len(),
                        "drifted_relations": snap.drifted_relations.len(),
                        "minimal_update_count": snap.minimal_updates.len(),
                        "needs_repair": snap.has_live_workspace_code && !snap.minimal_updates.is_empty()
                    })
                });
            json!({
                "exists": exists,
                "manifest": manifest,
                "module_count": kg.as_ref().map(|g| g.module_count).unwrap_or(0),
                "node_count": kg.as_ref().map(|g| g.nodes.len()).unwrap_or(0),
                "relation_count": kg.as_ref().map(|g| g.edges.len()).unwrap_or(0),
                "namespaces": kg.map(|g| g.namespaces).unwrap_or_default(),
                "liveness": liveness_summary
            })
        }
        "blueprint__search" => knowledge_graph::search_knowledge_graph(
            &store,
            args["query"].as_str(),
            args["namespace"].as_str(),
            args["file_path"].as_str(),
            args["limit"].as_u64().unwrap_or(12) as usize,
        )?,
        "blueprint__graph_path" => knowledge_graph::shortest_path(
            &store,
            args["from"].as_str().context("from class is required")?,
            args["to"].as_str().context("to class is required")?,
            args["max_depth"].as_u64().unwrap_or(6) as usize,
        )?,
        "blueprint__read_module" => {
            let ns = args["namespace"].as_str().context("namespace is required")?;
            let module = store
                .read_js_module(ns)?
                .with_context(|| format!("blueprint module `{ns}` not found"))?;
            let parsed = js_modules::parse_js_module(&module.namespace, &module.code)?;
            super::ast_patch::module_value(parsed)?
        }
        "blueprint__patch_class_metadata" => {
            serde_json::to_value(store.patch_class_metadata(serde_json::from_value(args)?)?)?
        }
        "blueprint__upsert_class_method" => {
            let patch: super::ast_patch::MethodPatch = serde_json::from_value(args)?;
            serde_json::to_value(store.upsert_class_method(patch)?)?
        }
        "blueprint__set_class_relation" => {
            let patch: super::ast_patch::RelationPatch = serde_json::from_value(args)?;
            serde_json::to_value(store.set_class_relation(patch)?)?
        }
        "blueprint__upsert_module" => {
            let ns = args["namespace"].as_str().context("namespace is required")?;
            let code = args["code"].as_str().context("code is required")?;
            let parsed = store.upsert_js_module(ns, code)?;
            json!({
                "namespace": parsed.namespace,
                "rel_file": parsed.rel_file,
                "classes": parsed.classes.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
                "class_count": parsed.classes.len()
            })
        }
        "blueprint__upsert_relations" => {
            let replace_all = args["replace_all"].as_bool().unwrap_or(false);
            let incoming = parse_semantic_relations_arg(&args, replace_all)?;
            let count_incoming = incoming.len();
            let stored = store.upsert_relations(incoming, replace_all)?;
            json!({
                "upserted": count_incoming,
                "relation_count": stored.relations.len()
            })
        }
        "blueprint__recall_turn" => {
            ensure!(workspace.join(".codex-workspace-mcp/codex_state.db").is_file(), "blueprint__recall_turn requires host state database context");
            let task = args["task_id"].as_str().context("task_id is required")?;
            let turn = args["turn"].as_u64().context("turn is required")? as usize;
            let project_workspace = crate::context::session_browser::task_workspace(workspace, task)
                .unwrap_or_else(|_| workspace.to_path_buf());
            let conn = crate::server::agent_service::open_db(workspace)?;
            serde_json::to_value(super::turn_evidence::read_or_extract(&conn, &project_workspace, task, turn)?)?
        }
        "blueprint__inspect_session" => {
            ensure!(
                workspace.join(".codex-workspace-mcp/codex_state.db").is_file(),
                "blueprint__inspect_session requires host state database context"
            );
            crate::server::builtin_plugins::observer::dossier::inspect_session(workspace, &args)?
        }
        "blueprint__verify_sync" => serde_json::to_value(verify::verify(&store))?,
        "blueprint__prune_stale" => {
            let dry_run = args["dry_run"].as_bool().unwrap_or(false);
            let report = verify::prune_stale(&store, dry_run)?;
            #[cfg(all(feature = "experimental-smart-search", not(test)))]
            if !dry_run {
                let mut rec_ids: Vec<String> = report
                    .pruned_entities
                    .iter()
                    .map(|e| format!("bp:module:{}", e.trim_start_matches("js:")))
                    .collect();
                rec_ids.extend(
                    report
                        .pruned_semantic_relations
                        .iter()
                        .map(|r| format!("bp:rel:{r}")),
                );
                crate::server::builtin_plugins::smart_search::spawn_background_invalidate(
                    workspace.to_path_buf(),
                    rec_ids,
                    Vec::new(),
                );
            }
            serde_json::to_value(report)?
        }
        _ => anyhow::bail!("unknown blueprint tool"),
    })
}

fn first_non_empty_str<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        obj.get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn normalize_relation_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    out.trim_end_matches('_').to_owned()
}

fn parse_semantic_relations_arg(args: &Value, replace_all: bool) -> Result<Vec<SemanticRelation>> {
    let raw_list = args
        .get("relations")
        .filter(|v| !v.is_null())
        .or_else(|| args.get("edges").filter(|v| !v.is_null()))
        .and_then(Value::as_array)
        .context(
            "relations must be an array of { source_entity, target_entity, relation?, label?, invariant?, severity? }",
        )?;
    ensure!(
        replace_all || !raw_list.is_empty(),
        "relations array is empty; provide at least one {{ source_entity, target_entity, relation?, label? }} item or set replace_all: true"
    );

    let mut parsed = Vec::with_capacity(raw_list.len());
    for (idx, item) in raw_list.iter().enumerate() {
        let obj = item.as_object().with_context(|| {
            format!("relations[{idx}] must be an object with source_entity and target_entity")
        })?;
        let explicit_source_entity =
            first_non_empty_str(obj, &["source_entity", "from", "from_id", "source_id"]);
        let (source_entity, used_source_as_entity) = match explicit_source_entity {
            Some(s) => (s.to_owned(), false),
            None => match first_non_empty_str(obj, &["source"]) {
                Some(s) => (s.to_owned(), true),
                None => anyhow::bail!(
                    "relations[{idx}] requires non-empty source_entity (e.g. \"js:namespace.ClassName\")"
                ),
            },
        };
        let target_entity = first_non_empty_str(
            obj,
            &["target_entity", "to", "to_id", "target_id", "target"],
        )
        .with_context(|| {
            format!(
                "relations[{idx}] requires non-empty target_entity (e.g. \"js:namespace.ClassName\")"
            )
        })?
        .to_owned();

        let id = first_non_empty_str(obj, &["id"]).unwrap_or("").to_owned();
        let source_port =
            first_non_empty_str(obj, &["source_port", "from_port"]).unwrap_or("").to_owned();
        let target_port =
            first_non_empty_str(obj, &["target_port", "to_port"]).unwrap_or("").to_owned();
        let mut label = first_non_empty_str(obj, &["label"]).unwrap_or("").to_owned();
        let invariant = first_non_empty_str(obj, &["invariant"]).map(str::to_owned);

        let relation = match first_non_empty_str(obj, &["relation", "kind", "relation_type"]) {
            Some(raw_rel) => {
                let norm = normalize_relation_token(raw_rel);
                match serde_json::from_value::<Relation>(Value::String(norm)) {
                    Ok(rel) => rel,
                    Err(_) => {
                        if label.is_empty() {
                            label = raw_rel.to_owned();
                        }
                        Relation::RelatesTo
                    }
                }
            }
            None => Relation::default(),
        };

        let severity = obj
            .get("severity")
            .and_then(|v| serde_json::from_value::<Severity>(v.clone()).ok())
            .unwrap_or_default();

        let origin_source = if used_source_as_entity {
            None
        } else {
            first_non_empty_str(obj, &["source"]).map(str::to_owned)
        };

        let provenance: Vec<TurnProvenance> = match obj.get("provenance") {
            Some(Value::Array(_)) => {
                serde_json::from_value(obj["provenance"].clone()).unwrap_or_default()
            }
            Some(Value::Object(_)) => {
                serde_json::from_value::<TurnProvenance>(obj["provenance"].clone())
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        };

        parsed.push(SemanticRelation {
            id,
            source_entity,
            source_port,
            target_entity,
            target_port,
            relation,
            label,
            invariant,
            severity,
            source: origin_source,
            provenance,
        });
    }
    Ok(parsed)
}

pub(in crate::server::builtin_plugins) fn package() -> Result<Package> {
    let tools = definitions()
        .into_iter()
        .map(|definition| {
            let name = definition["name"]
                .as_str()
                .expect("blueprint tool name")
                .to_owned();
            let permission =
                if accepts_workspace_write(&name) {
                    ToolPermission::WorkspaceWrite
                } else {
                    ToolPermission::ReadOnly
                };
            let target = name.clone();
            let handler: ToolHandler = Arc::new(move |workspace, _, args| {
                let target = target.clone();
                Box::pin(async move {
                    #[cfg(all(not(test), feature = "experimental-smart-search"))]
                    let (ws_root, target_for_hook) = (workspace.root().to_path_buf(), target.clone());
                    let res = tokio::task::spawn_blocking(move || execute(workspace.root(), &target, args))
                        .await??;
                    #[cfg(all(not(test), feature = "experimental-smart-search"))]
                    if accepts_workspace_write(&target_for_hook) {
                        crate::server::builtin_plugins::smart_search::spawn_background_blueprint_train(ws_root);
                    }
                    Ok(res)
                })
            });
            (
                name,
                NativeTool {
                    definition,
                    handler,
                    permission,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    let root = crate::resources::root();
    crate::server::skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/blueprint"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: vec!["blueprint.workbench".into()],
            on_unmount: None,
        }),
    )
}

#[cfg(test)]
mod metadata_tool_tests {
    use super::*;

    #[test]
    fn provenance_patch_is_idempotent_bounded_and_preserves_class_source() {
        let workspace = tempfile::TempDir::new().unwrap();
        let root = workspace.path();
        let source = "// file note\nexport class App {\n  // preserve method note\n  run() { return 7; }\n}\n";
        execute(root, "blueprint__upsert_module", json!({"namespace":"app","code":source})).unwrap();
        let mut module = execute(root, "blueprint__read_module", json!({"namespace":"app"})).unwrap();
        let patch = |hash: &Value, turn: usize, note: &str| json!({
            "namespace":"app", "class_name":"App", "expected_code_hash":hash,
            "add_provenance":{"task_id":"task-a","turn":turn,"seq":turn as i64,"note":note,"updated_at":format!("2026-01-{turn:02}")}
        });
        execute(root, "blueprint__patch_class_metadata", patch(&module["code_hash"], 1, "first")).unwrap();
        module = execute(root, "blueprint__read_module", json!({"namespace":"app"})).unwrap();
        execute(root, "blueprint__patch_class_metadata", patch(&module["code_hash"], 1, "updated")).unwrap();
        for turn in 2..=7 {
            module = execute(root, "blueprint__read_module", json!({"namespace":"app"})).unwrap();
            execute(root, "blueprint__patch_class_metadata", patch(&module["code_hash"], turn, "note")).unwrap();
        }
        module = execute(root, "blueprint__read_module", json!({"namespace":"app"})).unwrap();
        let provenance = module["classes"][0]["provenance"].as_array().unwrap();
        assert_eq!(provenance.len(), 5);
        assert!(provenance.iter().all(|item| item["turn"].as_u64().unwrap() >= 3));
        assert!(provenance.iter().any(|item| item["turn"] == 7));
        assert!(module["code"].as_str().unwrap().contains("// file note"));
        assert!(module["code"].as_str().unwrap().contains("// preserve method note\n  run() { return 7; }"));
    }

    #[test]
    fn recall_tool_reads_and_caches_a_historical_turn_card() {
        let workspace = tempfile::TempDir::new().unwrap();
        let conn = crate::server::agent_service::open_db(workspace.path()).unwrap();
        conn.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('historical','hello','fake','completed',0,0)", []).unwrap();
        conn.execute("INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data,node_id) VALUES ('historical',1,1,'user/message',?1,'request')",
            [json!({"turn":1,"message":{"content":"Explain architecture"}}).to_string()]).unwrap();
        drop(conn);
        let card = execute(workspace.path(), "blueprint__recall_turn", json!({"task_id":"historical","turn":1})).unwrap();
        assert_eq!(card["user_intent"], "Explain architecture");
        let conn = crate::server::agent_service::open_db(workspace.path()).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM blueprint_turn_evidence WHERE task_id='historical' AND turn=1", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn knowledge_graph_exposes_class_and_relation_provenance() {
        let workspace = tempfile::TempDir::new().unwrap();
        let store = Store::open(workspace.path()).unwrap();
        store.upsert_js_module("app", "export class A { static provenance = [{task_id:'t',turn:2,note:'class',updated_at:'2026-02-02'}]; } export class B {}").unwrap();
        store.upsert_relations(vec![serde_json::from_value(json!({
            "id":"ab","source_entity":"app.A","target_entity":"app.B","relation":"calls",
            "provenance":[{"task_id":"t","turn":2,"note":"edge","updated_at":"2026-02-02"}]
        })).unwrap()], false).unwrap();
        let graph = knowledge_graph::build_knowledge_graph(&store).unwrap();
        assert_eq!(graph.nodes.iter().find(|node| node.name == "A").unwrap().provenance[0].turn, 2);
        assert_eq!(graph.edges.iter().find(|edge| edge.id == "ab").unwrap().provenance[0].note, "edge");
    }

    #[test]
    fn blueprint_metadata_tool_uses_read_hash_and_is_workspace_scoped() {
        let workspace = tempfile::TempDir::new().unwrap();
        let root = workspace.path();
        execute(root, "blueprint__upsert_module", json!({
            "namespace": "app", "code": "export class App {}",
        })).unwrap();
        let before = execute(root, "blueprint__read_module", json!({"namespace": "app"})).unwrap();
        let mut patch = json!({
            "namespace": "app", "class_name": "App", "summary": "Application",
            "expected_code_hash": before["code_hash"],
        });
        execute(root, "blueprint__patch_class_metadata", patch.clone()).unwrap();
        let after = execute(root, "blueprint__read_module", json!({"namespace": "app"})).unwrap();
        assert_ne!(after["code_hash"], before["code_hash"]);
        assert_eq!(after["classes"][0]["summary"], "Application");
        let stale = execute(root, "blueprint__patch_class_metadata", patch.clone()).unwrap_err();
        assert!(stale.to_string().contains("read it again"));
        patch["workspace_root"] = json!(root);
        let denied = execute(root, "blueprint__patch_class_metadata", patch).unwrap_err();
        assert!(denied.to_string().contains("current workspace"));
    }
}
