//! Kernel Observer Daemon HTTP Control API.

use super::daemon::{self, ObserverConfigPatch};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Query, State},
    http::StatusCode,
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) fn router(state: crate::server::agent_service::AgentServiceState) -> Router {
    Router::new()
        .route(
            "/api/blueprint/observer/config",
            get(get_observer_config).put(put_observer_config),
        )
        .route("/api/blueprint/observer/state", get(get_observer_state))
        .route("/api/blueprint/observer/inspect", post(post_observer_inspect))
        .route("/api/blueprint/observer/chat", post(post_observer_chat))
        .route("/api/blueprint/observer/dismiss", post(post_observer_dismiss))
        .route("/api/blueprint/observer/goal", post(post_observer_goal))
        .route("/api/blueprint/observer/reset", post(post_observer_reset))
        .with_state(state)
        .layer(DefaultBodyLimit::max(512 * 1024))
        .route_layer(middleware::from_fn(
            crate::server::builtin_plugins::blueprint::routes::same_origin_guard,
        ))
}

#[derive(Deserialize)]
struct ObserverStateQuery {
    watched_task_id: String,
}

#[derive(Deserialize)]
struct ObserverInspectBody {
    watched_task_id: String,
    #[serde(default)]
    trigger_kind: Option<String>,
    #[serde(default)]
    detail: Option<String>,
}

#[derive(Deserialize)]
struct ObserverChatBody {
    watched_task_id: String,
    message: String,
}

#[derive(Deserialize)]
struct ObserverDismissBody {
    watched_task_id: String,
    suggestion_id: String,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Deserialize)]
struct ObserverResetBody {
    watched_task_id: String,
}

#[derive(Deserialize)]
struct ObserverGoalBody {
    watched_task_id: String,
    op: String,
    #[serde(default)]
    goal: Option<String>,
    #[serde(default)]
    max_auto_turns: Option<i64>,
}

async fn get_observer_config(
    State(state): State<crate::server::agent_service::AgentServiceState>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || daemon::load_config(&root)).await {
        Ok(Ok(cfg)) => Json(json!({ "config": cfg })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "observer config read failed" }))).into_response(),
    }
}

async fn put_observer_config(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Json(patch): Json<ObserverConfigPatch>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || daemon::update_config(&root, patch)).await {
        Ok(Ok(cfg)) => Json(json!({ "config": cfg })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "observer config update failed" }))).into_response(),
    }
}

async fn get_observer_state(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Query(q): Query<ObserverStateQuery>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    let watched = q.watched_task_id;
    match tokio::task::spawn_blocking(move || -> Result<Value> {
        let config = daemon::load_config(&root)?;
        let link = daemon::load_link(&root, &watched)?;
        let observer_status: String = link
            .observer_task_id
            .as_deref()
            .and_then(|obs_id| {
                let conn = crate::server::agent_service::open_db(&root).ok()?;
                conn.query_row(
                    "SELECT status FROM agent_tasks WHERE id = ?1",
                    [obs_id],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            })
            .unwrap_or_default();
        Ok(json!({ "config": config, "link": link, "observer_status": observer_status }))
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "observer state read failed" }))).into_response(),
    }
}

async fn post_observer_inspect(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Json(body): Json<ObserverInspectBody>,
) -> Response {
    let kind = body
        .trigger_kind
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "manual".to_owned());
    match daemon::trigger_inspect(state, body.watched_task_id, kind, body.detail).await {
        Ok(observer_task_id) => Json(json!({ "observer_task_id": observer_task_id })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn post_observer_chat(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Json(body): Json<ObserverChatBody>,
) -> Response {
    match daemon::dispatch_observer_prompt(
        state,
        body.watched_task_id,
        body.message,
        None,
        false,
    )
    .await
    {
        Ok(observer_task_id) => Json(json!({ "observer_task_id": observer_task_id })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn post_observer_goal(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Json(body): Json<ObserverGoalBody>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    let watched = body.watched_task_id.clone();
    let op = body.op.clone();
    let goal = body.goal.clone();
    let max_turns = body.max_auto_turns;
    let res = tokio::task::spawn_blocking(move || {
        daemon::apply_goal_action(&root, &watched, &op, goal.as_deref(), max_turns)
    })
    .await;
    match res {
        Ok(Ok(link)) => Json(json!({ "link": link })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "observer goal update failed" }))).into_response(),
    }
}

async fn post_observer_dismiss(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Json(body): Json<ObserverDismissBody>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || {
        daemon::dismiss_suggestion(
            &root,
            &body.watched_task_id,
            &body.suggestion_id,
            body.title.as_deref(),
        )
    })
    .await
    {
        Ok(Ok(link)) => Json(json!({ "link": link })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "observer dismiss failed" }))).into_response(),
    }
}

async fn post_observer_reset(
    State(state): State<crate::server::agent_service::AgentServiceState>,
    Json(body): Json<ObserverResetBody>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || daemon::reset_link(&root, &body.watched_task_id)).await {
        Ok(Ok(())) => Json(json!({ "ok": true })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "observer reset failed" }))).into_response(),
    }
}
