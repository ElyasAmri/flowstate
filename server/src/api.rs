//! HTTP API (design: docs/phase1-runtime-design.md §API v0).
//!
//! All /api routes require `Authorization: Bearer <FLOWSTATE_API_TOKEN>` when
//! the token is configured; /healthz never does. Handlers run the synchronous
//! core via spawn_blocking — SQLite work is short, agent calls may not be.

use crate::executor::{CaseView, Core, CoreError, TaskView};
use crate::model::{ChannelDefinition, FlowDefinition, Value};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header::AUTHORIZATION, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn app(core: Arc<Core>) -> Router {
    // Citizen-facing routes are public: submission needs no account, and case
    // status is guarded by the unguessable reference number. Everything else
    // is staff surface, gated by the bearer token when one is configured.
    let public = Router::new()
        .route("/api/doors", get(doors))
        .route("/api/flows/{flow_id}/doors/{door_id}/submit", post(submit))
        .route("/api/cases/{reference}", get(get_case));
    let staff = Router::new()
        .route("/api/flows", get(list_flows))
        .route("/api/flows/{id}", put(put_flow).get(get_flow))
        .route("/api/channels", get(list_channels))
        .route("/api/channels/{id}", put(put_channel))
        .route("/api/tasks", get(list_tasks))
        .route("/api/tasks/{id}/claim", post(claim))
        .route("/api/tasks/{id}/resolve", post(resolve))
        .route("/api/runs/{id}/audit", get(audit))
        .route("/api/runs/{id}/replay", get(replay))
        .layer(middleware::from_fn_with_state(core.clone(), auth));
    Router::new()
        .merge(public)
        .merge(staff)
        .route("/healthz", get(|| async { "ok" }))
        .with_state(core)
}

impl IntoResponse for CoreError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            CoreError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            CoreError::Conflict(m) => (StatusCode::CONFLICT, m),
            CoreError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            CoreError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

async fn auth(State(core): State<Arc<Core>>, req: Request, next: Next) -> Response {
    if let Some(token) = &core.api_token {
        let presented = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        if presented != Some(format!("Bearer {token}").as_str()) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "unauthorized" })),
            )
                .into_response();
        }
    }
    next.run(req).await
}

/// Run a synchronous core operation off the async worker threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CoreError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| CoreError::Internal(format!("blocking task: {e}")))?
}

// --- flows / channels -------------------------------------------------------------

async fn put_flow(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
    Json(flow): Json<FlowDefinition>,
) -> Result<StatusCode, CoreError> {
    if flow.id != id {
        return Err(CoreError::BadRequest(format!(
            "path id {id:?} does not match flow id {:?}",
            flow.id
        )));
    }
    blocking(move || core.put_flow(&flow)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_flow(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
) -> Result<Json<FlowDefinition>, CoreError> {
    blocking(move || core.get_flow(&id)).await.map(Json)
}

async fn list_flows(
    State(core): State<Arc<Core>>,
) -> Result<Json<Vec<FlowDefinition>>, CoreError> {
    blocking(move || core.list_flows()).await.map(Json)
}

async fn put_channel(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
    Json(channel): Json<ChannelDefinition>,
) -> Result<StatusCode, CoreError> {
    if channel.id != id {
        return Err(CoreError::BadRequest(format!(
            "path id {id:?} does not match channel id {:?}",
            channel.id
        )));
    }
    blocking(move || core.put_channel(&channel)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_channels(
    State(core): State<Arc<Core>>,
) -> Result<Json<Vec<ChannelDefinition>>, CoreError> {
    blocking(move || core.list_channels()).await.map(Json)
}

// --- cases / tasks ------------------------------------------------------------------

#[derive(Deserialize)]
struct SubmitBody {
    /// Scalar payload fields; each becomes a flow variable of the same name.
    #[serde(default)]
    payload: BTreeMap<String, Value>,
}

async fn submit(
    State(core): State<Arc<Core>>,
    Path((flow_id, door_id)): Path<(String, String)>,
    Json(body): Json<SubmitBody>,
) -> Result<Json<CaseView>, CoreError> {
    blocking(move || core.submit(&flow_id, &door_id, body.payload))
        .await
        .map(Json)
}

async fn get_case(
    State(core): State<Arc<Core>>,
    Path(reference): Path<String>,
) -> Result<Json<CaseView>, CoreError> {
    blocking(move || core.case_by_reference(&reference))
        .await
        .map(Json)
}

#[derive(Deserialize)]
struct TasksQuery {
    status: Option<String>,
}

async fn list_tasks(
    State(core): State<Arc<Core>>,
    Query(q): Query<TasksQuery>,
) -> Result<Json<Vec<TaskView>>, CoreError> {
    let status = q.status.unwrap_or_else(|| "open".to_string());
    if !["open", "claimed", "resolved"].contains(&status.as_str()) {
        return Err(CoreError::BadRequest(format!(
            "status must be open, claimed, or resolved, got {status:?}"
        )));
    }
    blocking(move || core.tasks(&status)).await.map(Json)
}

#[derive(Deserialize)]
struct ClaimBody {
    assignee: String,
}

async fn claim(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
    Json(body): Json<ClaimBody>,
) -> Result<Json<TaskView>, CoreError> {
    blocking(move || core.claim(&id, &body.assignee))
        .await
        .map(Json)
}

#[derive(Deserialize)]
struct ResolveBody {
    /// "approve" | "reject"
    decision: String,
    /// Who decided — recorded in the audit trail.
    #[serde(default)]
    by: Option<String>,
    /// Free-text reasoning for the decision — recorded in the audit trail.
    #[serde(default)]
    note: Option<String>,
}

async fn resolve(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
    Json(body): Json<ResolveBody>,
) -> Result<Json<CaseView>, CoreError> {
    blocking(move || {
        core.resolve(&id, &body.decision, body.by.as_deref(), body.note.as_deref())
    })
    .await
    .map(Json)
}

async fn doors(
    State(core): State<Arc<Core>>,
) -> Result<Json<Vec<crate::executor::DoorView>>, CoreError> {
    blocking(move || core.doors()).await.map(Json)
}

async fn audit(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
) -> Result<Json<crate::executor::AuditView>, CoreError> {
    blocking(move || core.audit(&id)).await.map(Json)
}

async fn replay(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
) -> Result<Json<crate::executor::ReplayView>, CoreError> {
    blocking(move || core.replay(&id)).await.map(Json)
}
