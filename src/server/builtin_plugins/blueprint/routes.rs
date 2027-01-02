use super::{js_modules, knowledge_graph, model::*, store::Store, verify};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Query, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub(crate) fn router(state: crate::server::agent_service::AgentServiceState) -> Router {
    Router::new()
        .route("/api/blueprint/projects", post(project_statuses))
        .route("/api/blueprint/state", get(blueprint_state))
        .route("/api/blueprint/verify", get(read_verify))
        .route("/api/blueprint/source", get(read_source))
        .route("/api/blueprint/kg", get(read_knowledge_graph))
        .route("/api/blueprint/search", get(search_kg))
        .route(
            "/api/blueprint/modules/class-metadata",
            axum::routing::patch(patch_class_metadata),
        )
        .route(
            "/api/blueprint/modules",
            get(list_modules).put(upsert_module).delete(delete_module),
        )
        .route(
            "/api/blueprint/relations",
            get(read_relations)
                .put(upsert_relations)
                .delete(delete_relation),
        )
        .route("/agent/blueprint/turn-evidence", get(turn_evidence))
        .route("/agent/blueprint/task-turns", get(task_turns))
        .with_state(state)
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .route_layer(middleware::from_fn(same_origin_guard))
}

/// Same-origin guard shared by Blueprint and Observer routes.
/// Supports both loopback and remote/HTTPS same-origin deployments (`--cloud` / reverse proxy)
/// while rejecting cross-site browser requests and missing `Sec-Fetch-Site: same-origin`.
pub(crate) async fn same_origin_guard(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let valid_host = host
        .map(str::trim)
        .is_some_and(|h| !h.is_empty() && h.parse::<axum::http::uri::Authority>().is_ok());
    let origin_ok = headers.get(header::ORIGIN).is_none_or(|v| {
        v.to_str()
            .ok()
            .zip(host)
            .is_some_and(|(origin, h)| {
                crate::tools::process_sandbox::is_same_origin_for_host(origin, h)
            })
    });
    let sec_fetch_same_origin = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("same-origin"));
    if !valid_host || !origin_ok || !sec_fetch_same_origin {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"Blueprint requires a same-origin request"})),
        )
            .into_response();
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

#[derive(Deserialize)]
struct Root {
    workspace_root: PathBuf,
}

#[derive(Deserialize)]
struct TurnEvidenceQuery {
    #[serde(default)]
    workspace_root: Option<PathBuf>,
    task_id: String,
    turn: usize,
}

#[derive(Deserialize)]
struct TaskTurnsQuery {
    #[serde(default)]
    workspace_root: Option<PathBuf>,
    task_id: String,
}

#[derive(Deserialize)]
struct SourceQuery {
    workspace_root: PathBuf,
    file_path: String,
    line_start: usize,
    line_end: Option<usize>,
    context_lines: Option<usize>,
}

#[derive(Deserialize)]
struct ProjectsQuery {
    workspaces: Vec<PathBuf>,
}

async fn project_statuses(Json(args): Json<ProjectsQuery>) -> Response {
    match tokio::task::spawn_blocking(move || scan_project_statuses(args.workspaces)).await {
        Ok(value) => Json(value).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"blueprint project scan failed"})),
        )
            .into_response(),
    }
}

pub(super) fn scan_project_statuses(workspaces: Vec<PathBuf>) -> Value {
    let mut seen = std::collections::BTreeSet::new();
    let mut items = Vec::new();
    for root in workspaces.into_iter().take(64) {
        if !root.is_absolute() {
            continue;
        }
        let key = crate::tools::file_edit::strip_verbatim_prefix(&root)
            .to_string_lossy()
            .into_owned();
        let dedup_key = if cfg!(windows) {
            key.replace('\\', "/").to_ascii_lowercase()
        } else {
            key.clone()
        };
        if !seen.insert(dedup_key) {
            continue;
        }
        let summary = (|| -> Result<Value> {
            let store = Store::open(&root)?;
            let manifest = store.manifest()?;
            let kg = knowledge_graph::build_knowledge_graph(&store)?;
            let exists = manifest.is_some()
                || kg.module_count > 0
                || !kg.nodes.is_empty()
                || !kg.edges.is_empty();
            if !exists {
                return Ok(json!({
                    "workspace_root": key,
                    "exists": false,
                    "status": "unbuilt",
                    "project_kind": null,
                    "module_count": 0,
                    "entity_count": 0,
                    "relation_count": 0,
                    "updated_at": null,
                    "last_synced_commit": null,
                    "head_commit": null,
                    "changed_files": 0,
                    "stale": false
                }));
            }
            let verify = verify::verify(&store);
            let status = if verify.stale { "stale" } else { "synced" };
            Ok(json!({
                "workspace_root": key,
                "exists": true,
                "status": status,
                "project_kind": manifest.as_ref().map(|m| m.project_kind),
                "module_count": kg.module_count,
                "entity_count": kg.nodes.len(),
                "relation_count": kg.edges.len(),
                "updated_at": manifest
                    .as_ref()
                    .filter(|m| !m.updated_at.is_empty())
                    .map(|m| json!(m.updated_at))
                    .unwrap_or(Value::Null),
                "last_synced_commit": verify.last_synced_commit,
                "head_commit": verify.head_commit,
                "changed_files": verify.changed_files.len(),
                "stale": verify.stale
            }))
        })()
        .unwrap_or_else(|err| {
            json!({
                "workspace_root": key,
                "exists": false,
                "status": "unbuilt",
                "error": err.to_string(),
                "project_kind": null,
                "module_count": 0,
                "entity_count": 0,
                "relation_count": 0,
                "updated_at": null,
                "last_synced_commit": null,
                "head_commit": null,
                "changed_files": 0,
                "stale": false
            })
        });
        items.push(summary);
    }
    json!({ "projects": items })
}

async fn run(root: PathBuf, op: impl FnOnce(&Store) -> Result<Value> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(move || {
        ensure!(
            root.is_absolute(),
            "workspace_root must be an absolute directory"
        );
        op(&Store::open(&root)?)
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(err)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":err.to_string()})),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"blueprint operation failed"})),
        )
            .into_response(),
    }
}

async fn blueprint_state(Query(Root { workspace_root }): Query<Root>) -> Response {
    run(workspace_root, |store| {
        let manifest = store.manifest()?;
        let kg = knowledge_graph::build_knowledge_graph(store)?;
        let verify = verify::verify(store);
        let exists = manifest.is_some()
            || kg.module_count > 0
            || !kg.nodes.is_empty()
            || !kg.edges.is_empty();
        Ok(json!({
            "exists": exists,
            "manifest": manifest,
            "verify": verify,
            "module_count": kg.module_count,
            "node_count": kg.nodes.len(),
            "relation_count": kg.edges.len(),
            "namespaces": kg.namespaces
        }))
    })
    .await
}

async fn read_verify(Query(root): Query<Root>) -> Response {
    run(root.workspace_root, |store| {
        Ok(serde_json::to_value(verify::verify(store))?)
    })
    .await
}

async fn read_source(Query(q): Query<SourceQuery>) -> Response {
    run(q.workspace_root, move |store| {
        Ok(serde_json::to_value(verify::read_source_snippet(
            store,
            &q.file_path,
            q.line_start,
            q.line_end.unwrap_or(q.line_start),
            q.context_lines.unwrap_or(4),
        )?)?)
    })
    .await
}

#[derive(Deserialize)]
struct SearchKgQuery {
    workspace_root: PathBuf,
    query: Option<String>,
    namespace: Option<String>,
    file_path: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct ModuleQuery {
    workspace_root: PathBuf,
    namespace: Option<String>,
}

#[derive(Deserialize)]
struct ModuleUpsertBody {
    namespace: String,
    code: String,
}

#[derive(Deserialize)]
struct RelationsUpsertBody {
    relations: Vec<SemanticRelation>,
    #[serde(default)]
    replace_all: bool,
}

#[derive(Deserialize)]
struct DeleteRelationQuery {
    workspace_root: PathBuf,
    id: String,
}

async fn turn_evidence(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Query(query): Query<TurnEvidenceQuery>,
) -> Response {
    let state_root = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || -> Result<Value> {
        let conn = crate::server::agent_service::open_db(&state_root)?;
        let workspace = crate::context::session_browser::task_workspace(&state_root, &query.task_id)
            .or_else(|_| {
                query
                    .workspace_root
                    .clone()
                    .filter(|path| path.is_absolute())
                    .ok_or_else(|| anyhow::anyhow!("task workspace is not registered"))
            })?;
        let card =
            super::turn_evidence::read_or_extract(&conn, &workspace, &query.task_id, query.turn)?;
        Ok(serde_json::to_value(card)?)
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"turn evidence lookup failed"})),
        )
            .into_response(),
    }
}

async fn task_turns(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Query(query): Query<TaskTurnsQuery>,
) -> Response {
    let state_root = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || -> Result<Value> {
        let _workspace = crate::context::session_browser::task_workspace(&state_root, &query.task_id)
            .or_else(|_| {
                query
                    .workspace_root
                    .clone()
                    .filter(|path| path.is_absolute())
                    .ok_or_else(|| anyhow::anyhow!("task workspace is not registered"))
            })?;
        let conn = crate::server::agent_service::open_db(&state_root)?;
        super::turn_evidence::task_turns(&conn, &query.task_id)
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"task turn lookup failed"})),
        )
            .into_response(),
    }
}

async fn read_knowledge_graph(Query(root): Query<Root>) -> Response {
    run(root.workspace_root, |store| {
        let kg = knowledge_graph::build_knowledge_graph(store)?;
        let (modules, module_errors) = knowledge_graph::load_parsed_modules(store);
        Ok(json!({
            "kg": kg,
            "modules": modules,
            "module_errors": module_errors
        }))
    })
    .await
}

async fn search_kg(Query(q): Query<SearchKgQuery>) -> Response {
    run(q.workspace_root, move |store| {
        knowledge_graph::search_knowledge_graph(
            store,
            q.query.as_deref(),
            q.namespace.as_deref(),
            q.file_path.as_deref(),
            q.limit.unwrap_or(20),
        )
    })
    .await
}

async fn list_modules(Query(q): Query<ModuleQuery>) -> Response {
    run(q.workspace_root, move |store| {
        if let Some(ns) = q.namespace.as_deref().filter(|s| !s.trim().is_empty()) {
            let module = store.read_js_module(ns)?.context("module not found")?;
            let parsed = js_modules::parse_js_module(&module.namespace, &module.code)?;
            return super::ast_patch::module_value(parsed);
        }
        let (modules, errors) = knowledge_graph::load_parsed_modules(store);
        Ok(json!({ "modules": modules, "errors": errors }))
    })
    .await
}

async fn patch_class_metadata(
    Query(root): Query<Root>,
    Json(body): Json<super::ast_patch::MetadataPatch>,
) -> Response {
    run(root.workspace_root, move |store| {
        Ok(serde_json::to_value(store.patch_class_metadata(body)?)?)
    })
    .await
}

async fn upsert_module(
    Query(root): Query<Root>,
    Json(body): Json<ModuleUpsertBody>,
) -> Response {
    run(root.workspace_root, move |store| {
        let parsed = store.upsert_js_module(&body.namespace, &body.code)?;
        Ok(serde_json::to_value(parsed)?)
    })
    .await
}

async fn delete_module(Query(q): Query<ModuleQuery>) -> Response {
    run(q.workspace_root, move |store| {
        let ns = q.namespace.as_deref().context("namespace is required")?;
        store.delete_js_module(ns)?;
        Ok(json!({ "ok": true }))
    })
    .await
}

async fn read_relations(Query(root): Query<Root>) -> Response {
    run(root.workspace_root, |store| {
        Ok(serde_json::to_value(store.relations()?)?)
    })
    .await
}

async fn upsert_relations(
    Query(root): Query<Root>,
    Json(body): Json<RelationsUpsertBody>,
) -> Response {
    run(root.workspace_root, move |store| {
        Ok(serde_json::to_value(
            store.upsert_relations(body.relations, body.replace_all)?,
        )?)
    })
    .await
}

async fn delete_relation(Query(q): Query<DeleteRelationQuery>) -> Response {
    run(q.workspace_root, move |store| {
        Ok(serde_json::to_value(store.delete_relation(&q.id)?)?)
    })
    .await
}

#[cfg(test)]
mod turn_evidence_route_tests {
    use super::*;

    #[tokio::test]
    async fn missing_daily_report_route_does_not_inherit_blueprint_guard() {
        let state_dir = tempfile::TempDir::new().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = crate::server::agent_service::tests::test_state(state_dir.path(), address);
        let app = Router::new()
            .merge(router(state.clone()))
            .merge(crate::server::builtin_plugins::observer::routes::router(state));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        let response = client
            .post(format!("http://{address}/api/daily-report/login"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let response = client
            .get(format!("http://{address}/api/blueprint/state"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        server.abort();
    }

    #[tokio::test]
    async fn evidence_endpoints_use_host_state_db_and_enforce_same_origin() {
        let state_dir = tempfile::TempDir::new().unwrap();
        let project_dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(project_dir.path().join("src")).unwrap();
        std::fs::write(
            project_dir.path().join("src/lib.rs"),
            "pub struct ProjectCode;\n",
        )
        .unwrap();
        {
            let conn = crate::server::agent_service::open_db(state_dir.path()).unwrap();
            conn.execute(
                "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES('route-task','p','m','completed',0,0)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO agent_session_meta(task_id,workspace,kind) VALUES('route-task',?1,'code')",
                [project_dir.path().to_string_lossy().as_ref()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data,node_id) VALUES('route-task',1,1,'user/message',?1,'request')",
                [json!({"turn":1,"message":{"content":"inspect project source"}}).to_string()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data,node_id) VALUES('route-task',2,2,'tool/call',?1,'request')",
                [json!({"turn":1,"name":"io.read","arguments":{"path":"src/lib.rs"}}).to_string()],
            )
            .unwrap();
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = crate::server::agent_service::tests::test_state(state_dir.path(), address);
        let server = tokio::spawn(async move {
            axum::serve(listener, router(state)).await.unwrap();
        });
        let client = reqwest::Client::new();
        let base = format!("http://{address}/agent/blueprint");
        for endpoint in [
            format!("{base}/turn-evidence?task_id=route-task&turn=1"),
            format!("{base}/task-turns?task_id=route-task"),
        ] {
            let denied = client.get(&endpoint).send().await.unwrap();
            assert_eq!(denied.status(), reqwest::StatusCode::FORBIDDEN);
            let allowed = client
                .get(endpoint)
                .header("origin", format!("http://{address}"))
                .header("sec-fetch-site", "same-origin")
                .send()
                .await
                .unwrap();
            assert_eq!(allowed.status(), reqwest::StatusCode::OK);
            let body: Value = allowed.json().await.unwrap();
            assert!(
                body.get("turns").is_some()
                    || body["read_files"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|path| path == "src/lib.rs")
            );
        }
        assert!(!project_dir.path().join(".codex-workspace-mcp").exists());
        server.abort();
    }

    #[tokio::test]
    async fn same_origin_guard_allows_remote_https_same_origin_and_blocks_cross_origin() {
        let state_dir = tempfile::TempDir::new().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = crate::server::agent_service::tests::test_state(state_dir.path(), address);
        let server = tokio::spawn(async move {
            axum::serve(listener, router(state)).await.unwrap();
        });
        let client = reqwest::Client::new();
        let ws = state_dir.path().to_string_lossy().into_owned();
        let url = format!("http://{address}/api/blueprint/state");

        let ok = client
            .get(&url)
            .query(&[("workspace_root", ws.as_str())])
            .header(header::HOST, "studio.example.com")
            .header(header::ORIGIN, "https://studio.example.com")
            .header("sec-fetch-site", "same-origin")
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);

        let bad_origin = client
            .get(&url)
            .query(&[("workspace_root", ws.as_str())])
            .header(header::HOST, "studio.example.com")
            .header(header::ORIGIN, "https://evil.example.com")
            .header("sec-fetch-site", "same-origin")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);
        server.abort();
    }
}
