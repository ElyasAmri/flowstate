//! HTTP API (design: docs/phase1-runtime-design.md §API v0).
//!
//! All /api routes require `Authorization: Bearer <FLOWSTATE_API_TOKEN>` when
//! the token is configured; /healthz never does. Handlers run the synchronous
//! core via spawn_blocking — SQLite work is short, agent calls may not be.

use crate::executor::{CaseView, Core, CoreError, RecoveryCase, RecoveryDecision, RecoveryDetail, TaskView, UserView};
use crate::model::{ChannelDefinition, FlowDefinition, Value};
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{header::AUTHORIZATION, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The authenticated caller on a staff route.
#[derive(Debug, Clone)]
pub enum Auth {
    /// The configured machine token (automation/CI), or dev-open mode when
    /// neither a token nor any user account is configured. Full access.
    Machine,
    /// A logged-in staff member; actions are attributed to this identity.
    User(UserView),
}

impl Auth {
    fn require(&self, allowed: &[&str]) -> Result<(), CoreError> {
        match self {
            Auth::Machine => Ok(()),
            Auth::User(u) if allowed.contains(&u.role.as_str()) => Ok(()),
            Auth::User(u) => Err(CoreError::Forbidden(format!(
                "role {} may not perform this action (needs {})",
                u.role,
                allowed.join(" or ")
            ))),
        }
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string)
}

pub fn app(core: Arc<Core>) -> Router {
    // Citizen-facing routes are public: submission needs no account, and case
    // status is guarded by the unguessable reference number. Everything else
    // is staff surface, gated by the bearer token when one is configured.
    let public = Router::new()
        .route("/api/doors", get(doors))
        .route("/api/flows/{flow_id}/doors/{door_id}/submit", post(submit))
        .route("/api/cases/{reference}", get(get_case))
        .route(
            "/api/uploads",
            post(upload).layer(axum::extract::DefaultBodyLimit::max(
                crate::executor::UPLOAD_MAX_BYTES + 4096,
            )),
        )
        // Staff-only in effect, but lives here so an <img> tag can present the
        // session via ?access_token= (headers are impossible on an img src).
        .route("/api/documents/{id}", get(get_document))
        .route("/api/auth/login", post(login));
    let staff = Router::new()
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
        .route("/api/users", get(list_users).post(create_user))
        .route("/api/flows", get(list_flows))
        .route("/api/flows/{id}", put(put_flow).get(get_flow))
        .route("/api/flows/{id}/publish", post(publish_flow))
        .route("/api/flows/{id}/versions", get(flow_versions))
        .route("/api/flows/{id}/versions/{version}", get(flow_version))
        .route("/api/channels", get(list_channels))
        .route("/api/channels/{id}", put(put_channel))
        .route("/api/cases/{reference}/documents", get(case_documents))
        .route("/api/recovery", get(list_recovery))
        .route("/api/recovery/{id}", get(recovery_detail).post(decide_recovery))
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
        // Bearer-token auth, no cookies: permissive CORS is safe and lets the
        // studio (a Tauri webview on another origin) deploy flows.
        .layer(tower_http::cors::CorsLayer::permissive())
        .with_state(core)
}

impl IntoResponse for CoreError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            CoreError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            CoreError::Conflict(m) => (StatusCode::CONFLICT, m),
            CoreError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            CoreError::InvalidInput(fields) => {
                return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
                    "error": "invalid submission",
                    "fieldErrors": fields,
                }))).into_response();
            }
            CoreError::Unauthorized(m) => (StatusCode::UNAUTHORIZED, m),
            CoreError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            CoreError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
            CoreError::Unavailable(m) => (StatusCode::SERVICE_UNAVAILABLE, m),
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

/// Resolve a presented token (or none) to a caller: the machine token, a
/// session token, or dev-open mode (no token configured AND no accounts).
async fn resolve_auth(core: Arc<Core>, presented: Option<String>) -> Result<Auth, CoreError> {
    match presented {
        Some(tok) if core.api_token.as_deref() == Some(tok.as_str()) => Ok(Auth::Machine),
        Some(tok) => match blocking(move || core.auth_user(&tok)).await? {
            Some(user) => Ok(Auth::User(user)),
            None => Err(CoreError::Unauthorized("invalid or expired session".into())),
        },
        None => {
            let open =
                blocking(move || Ok(core.api_token.is_none() && !core.has_users()?)).await?;
            if open {
                Ok(Auth::Machine)
            } else {
                Err(CoreError::Unauthorized("authentication required".into()))
            }
        }
    }
}

async fn auth(State(core): State<Arc<Core>>, mut req: Request, next: Next) -> Response {
    let presented = bearer(req.headers());
    match resolve_auth(core, presented).await {
        Ok(auth) => {
            req.extensions_mut().insert(auth);
            next.run(req).await
        }
        Err(e) => e.into_response(),
    }
}

/// Run a synchronous core operation off the async worker threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CoreError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| CoreError::Internal(format!("blocking task: {e}")))?
}

// --- auth -----------------------------------------------------------------------

#[derive(Deserialize)]
struct LoginBody {
    username: String,
    password: String,
}

async fn login(
    State(core): State<Arc<Core>>,
    Json(body): Json<LoginBody>,
) -> Result<Json<crate::executor::LoginView>, CoreError> {
    blocking(move || core.login(&body.username, &body.password))
        .await
        .map(Json)
}

async fn logout(
    State(core): State<Arc<Core>>,
    headers: HeaderMap,
) -> Result<StatusCode, CoreError> {
    if let Some(token) = bearer(&headers) {
        blocking(move || core.logout(&token)).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn me(Extension(auth): Extension<Auth>) -> Result<Json<serde_json::Value>, CoreError> {
    Ok(Json(match auth {
        Auth::Machine => serde_json::json!({ "machine": true }),
        Auth::User(u) => serde_json::json!({ "machine": false, "user": u }),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateUserBody {
    username: String,
    display_name: String,
    role: String,
    password: String,
}

async fn create_user(
    State(core): State<Arc<Core>>,
    Extension(auth): Extension<Auth>,
    Json(body): Json<CreateUserBody>,
) -> Result<Json<UserView>, CoreError> {
    auth.require(&["admin"])?;
    blocking(move || {
        core.create_user(&body.username, &body.display_name, &body.role, &body.password)
    })
    .await
    .map(Json)
}

async fn list_users(
    State(core): State<Arc<Core>>,
    Extension(auth): Extension<Auth>,
) -> Result<Json<Vec<UserView>>, CoreError> {
    auth.require(&["admin"])?;
    blocking(move || core.users()).await.map(Json)
}

// --- flows / channels -------------------------------------------------------------

async fn put_flow(
    State(core): State<Arc<Core>>,
    Extension(auth): Extension<Auth>,
    Path(id): Path<String>,
    Json(flow): Json<FlowDefinition>,
) -> Result<StatusCode, CoreError> {
    auth.require(&["admin", "policy_maker"])?;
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
) -> Result<Json<Vec<crate::executor::FlowSummary>>, CoreError> {
    blocking(move || core.flow_summaries()).await.map(Json)
}

async fn publish_flow(
    State(core): State<Arc<Core>>,
    Extension(auth): Extension<Auth>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, CoreError> {
    auth.require(&["admin", "policy_maker"])?;
    let by = match &auth {
        Auth::User(u) => Some(u.display_name.clone()),
        Auth::Machine => None,
    };
    let (flow_id, version) =
        blocking(move || core.publish(&id, by.as_deref())).await?;
    Ok(Json(serde_json::json!({ "flowId": flow_id, "version": version })))
}

async fn flow_versions(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<crate::executor::FlowVersionView>>, CoreError> {
    blocking(move || core.flow_versions(&id)).await.map(Json)
}

async fn flow_version(
    State(core): State<Arc<Core>>,
    Path((id, version)): Path<(String, i64)>,
) -> Result<Json<FlowDefinition>, CoreError> {
    blocking(move || core.flow_version(&id, version)).await.map(Json)
}

async fn put_channel(
    State(core): State<Arc<Core>>,
    Extension(auth): Extension<Auth>,
    Path(id): Path<String>,
    Json(channel): Json<ChannelDefinition>,
) -> Result<StatusCode, CoreError> {
    auth.require(&["admin", "policy_maker"])?;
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
    /// Optional contact (email/phone) notified when the case resolves.
    #[serde(default)]
    contact: Option<String>,
    /// Upload ids (from POST /api/uploads) to attach to the case.
    #[serde(default)]
    attachments: Vec<String>,
}

async fn submit(
    State(core): State<Arc<Core>>,
    Path((flow_id, door_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<SubmitBody>,
) -> Result<(StatusCode, Json<CaseView>), CoreError> {
    let idempotency_key = headers.get("idempotency-key")
        .map(|value| value.to_str().map(str::to_owned))
        .transpose()
        .map_err(|_| CoreError::BadRequest("invalid Idempotency-Key header".into()))?;
    let contact = body
        .contact
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    blocking(move || {
        core.submit(
            &flow_id,
            &door_id,
            body.payload,
            contact.as_deref(),
            &body.attachments,
            idempotency_key.as_deref(),
        )
    })
    .await
    .map(|receipt| (StatusCode::ACCEPTED, Json(receipt)))
}

// --- citizen documents ----------------------------------------------------------

#[derive(Deserialize)]
struct UploadQuery {
    filename: Option<String>,
}

async fn upload(
    State(core): State<Arc<Core>>,
    Query(q): Query<UploadQuery>,
    headers: HeaderMap,
    bytes: axum::body::Bytes,
) -> Result<Json<crate::executor::DocumentView>, CoreError> {
    let mime = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let filename = q.filename.unwrap_or_default();
    blocking(move || core.save_upload(&filename, &mime, &bytes))
        .await
        .map(Json)
}

async fn case_documents(
    State(core): State<Arc<Core>>,
    Path(reference): Path<String>,
) -> Result<Json<Vec<crate::executor::DocumentView>>, CoreError> {
    blocking(move || core.case_documents(&reference))
        .await
        .map(Json)
}

#[derive(Deserialize)]
struct DocumentQuery {
    /// Session/machine token, for contexts that cannot set headers (<img>).
    access_token: Option<String>,
}

async fn get_document(
    State(core): State<Arc<Core>>,
    Path(id): Path<String>,
    Query(q): Query<DocumentQuery>,
    headers: HeaderMap,
) -> Result<Response, CoreError> {
    // Staff-gated by hand: accept the bearer header or ?access_token=.
    let presented = bearer(&headers).or(q.access_token);
    resolve_auth(core.clone(), presented).await?;
    let (doc, path) = blocking({
        let core = core.clone();
        move || core.document(&id)
    })
    .await?;
    let bytes = tokio::task::spawn_blocking(move || std::fs::read(&path))
        .await
        .map_err(|e| CoreError::Internal(format!("blocking task: {e}")))?
        .map_err(|e| CoreError::Internal(format!("reading document: {e}")))?;
    let safe_name = doc.filename.replace(['"', '\\', '\n', '\r'], "_");
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, doc.mime.clone()),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("inline; filename=\"{safe_name}\""),
            ),
        ],
        bytes,
    )
        .into_response())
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
struct RecoveryQuery {
    #[serde(default)]
    offset: u32,
    limit: Option<u32>,
}

async fn list_recovery(
    State(core): State<Arc<Core>>, Extension(auth): Extension<Auth>, Query(query): Query<RecoveryQuery>,
) -> Result<Json<Vec<RecoveryCase>>, CoreError> {
    auth.require(&["admin"])?;
    blocking(move || core.recovery_cases(query.offset, query.limit.unwrap_or(50))).await.map(Json)
}

async fn recovery_detail(
    State(core): State<Arc<Core>>, Extension(auth): Extension<Auth>, Path(id): Path<String>,
) -> Result<Json<RecoveryDetail>, CoreError> {
    auth.require(&["admin"])?;
    blocking(move || core.recovery_detail(&id)).await.map(Json)
}

async fn decide_recovery(
    State(core): State<Arc<Core>>, Extension(auth): Extension<Auth>, Path(id): Path<String>,
    Json(decision): Json<RecoveryDecision>,
) -> Result<Json<CaseView>, CoreError> {
    auth.require(&["admin"])?;
    let actor = match auth {
        Auth::User(user) => serde_json::json!({ "kind": "user", "id": user.id, "username": user.username, "displayName": user.display_name, "role": user.role }),
        Auth::Machine => serde_json::json!({ "kind": "machine" }),
    };
    blocking(move || core.decide_recovery(&id, decision, actor)).await.map(Json)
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
    /// Assignee name; honored only for machine callers. A logged-in user's
    /// claim is attributed to their own identity, whatever the body says.
    #[serde(default)]
    assignee: Option<String>,
}

async fn claim(
    State(core): State<Arc<Core>>,
    Extension(auth): Extension<Auth>,
    Path(id): Path<String>,
    Json(body): Json<ClaimBody>,
) -> Result<Json<TaskView>, CoreError> {
    auth.require(&["admin", "bureaucrat"])?;
    let assignee = match &auth {
        Auth::User(u) => u.display_name.clone(),
        Auth::Machine => body.assignee.unwrap_or_else(|| "machine".to_string()),
    };
    blocking(move || core.claim(&id, &assignee)).await.map(Json)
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
    Extension(auth): Extension<Auth>,
    Path(id): Path<String>,
    Json(body): Json<ResolveBody>,
) -> Result<Json<CaseView>, CoreError> {
    auth.require(&["admin", "bureaucrat"])?;
    // A logged-in user's decision is attributed to their own identity; the
    // client-supplied name is honored only for machine callers.
    let by = match &auth {
        Auth::User(u) => Some(u.display_name.clone()),
        Auth::Machine => body.by.clone(),
    };
    blocking(move || core.resolve(&id, &body.decision, by.as_deref(), body.note.as_deref()))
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
