//! The durable executor: wraps the deterministic engine with persistence.
//!
//! Initial submissions commit a queued case, receipt, audit event, and work item
//! before effects run. The intake worker persists the first execution segment;
//! human and timer continuations persist their own segments. Agent steps retain
//! the prompt and raw reply in the hash-chained audit trail.
//!
//! One runtime process owns each SQLite database. Its connection is protected
//! by a mutex; agent calls run outside the lock. Initial intake has one bounded
//! worker. Startup flags claimed-but-uncommitted intake for review instead of
//! blindly repeating effects; existing human/timer recovery paths are separate.

use crate::effects::{AgentCall, BackendRegistry, ServerEffects};
use crate::engine::{FlowRun, Pending, PendingTimer, RunContext, RunStatus};
use crate::model::{ChannelDefinition, FlowDefinition, Value};
use crate::store;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Mutex;
use uuid::Uuid;

pub struct Core {
    conn: Mutex<Connection>,
    pub backends: BackendRegistry,
    /// When set, /api requests must carry `Authorization: Bearer <token>`.
    pub api_token: Option<String>,
    /// Outbound notification gateway; None records notifications as skipped.
    pub notify: Option<crate::notify::NotifyConfig>,
    /// Where uploaded citizen documents are stored.
    pub uploads_dir: std::path::PathBuf,
    pub intake_queue_limit: u32,
}

/// Document metadata exposed to the inbox.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentView {
    pub id: String,
    pub filename: String,
    pub mime: String,
    pub size: i64,
    pub created_at: String,
}

/// Types a citizen may upload: scans and photos of paper, nothing executable.
pub const UPLOAD_MIMES: [&str; 4] =
    ["image/jpeg", "image/png", "image/webp", "application/pdf"];
pub const UPLOAD_MAX_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug)]
pub enum CoreError {
    NotFound(String),
    Conflict(String),
    BadRequest(String),
    InvalidInput(BTreeMap<String, String>),
    Unauthorized(String),
    Forbidden(String),
    Internal(String),
    Unavailable(String),
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Internal(format!("db: {e}"))
    }
}
impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::Internal(format!("json: {e}"))
    }
}

type CoreResult<T> = Result<T, CoreError>;

// --- API views -----------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub id: String,
    pub run_id: String,
    pub case_reference: String,
    pub node_id: String,
    pub label: String,
    pub prompt: String,
    pub status: String,
    pub assignee: Option<String>,
    pub created_at: String,
}

/// One payload field a citizen submits through a door (from the entry
/// channel's `returns` message contract).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoorField {
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    pub required: bool,
    pub description: Option<String>,
    pub default: Option<String>,
}

/// A submittable entry point: flow + door node + the payload schema.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoorView {
    pub flow_id: String,
    pub flow_title: String,
    pub door_id: String,
    pub door_label: String,
    pub description: Option<String>,
    pub fields: Vec<DoorField>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowVersionView {
    pub version: i64,
    pub published_at: String,
    pub published_by: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowSummary {
    pub id: String,
    pub title: String,
    pub node_count: usize,
    /// Latest published version, if any.
    pub latest_version: Option<i64>,
    /// True when the draft differs from the latest published version.
    pub draft_dirty: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseView {
    pub reference_no: String,
    pub flow_id: String,
    pub status: String,
    /// Execution state distinguishes a timer wait from active processing.
    pub run_status: String,
    /// The flow's `outcome` variable, when it set one (e.g. issued/rejected).
    pub outcome: Option<String>,
    /// The citizen-facing result message, if the flow produced one.
    pub result: String,
    pub error: Option<String>,
    pub pending_task: Option<TaskView>,
    pub run_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCase {
    pub run_id: String,
    pub case_reference: String,
    pub flow_id: String,
    pub case_status: String,
    pub run_status: String,
    pub failure_reason: String,
    pub diagnostic: Option<String>,
    pub event_count: i64,
    pub updated_at: String,
    pub intake_status: Option<String>,
    pub last_node_id: Option<String>,
    pub retry_safe: bool,
}

#[derive(Debug, Serialize)]
pub struct RecoveryDetail {
    pub case: RecoveryCase,
    pub audit: AuditView,
    pub documents: Vec<DocumentView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryAction { Retry, RecordReview, CloseExternal, Cancel }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoveryDecision {
    pub action: RecoveryAction,
    pub expected_event_count: i64,
    pub note: String,
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub seq: i64,
    pub kind: String,
    pub node_id: Option<String>,
    pub detail: serde_json::Value,
    pub hash: String,
    pub prev_hash: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditView {
    pub run_id: String,
    pub chain_valid: bool,
    pub events: Vec<AuditEvent>,
}

// --- staff identity ----------------------------------------------------------------

pub const ROLES: [&str; 3] = ["admin", "policy_maker", "bureaucrat"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub role: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginView {
    pub token: String,
    pub user: UserView,
}

fn user_view(u: store::UserRow) -> UserView {
    UserView {
        id: u.id,
        username: u.username,
        display_name: u.display_name,
        role: u.role,
    }
}

fn token_hash(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    hex::encode(h.finalize())
}

// --- event hashing ---------------------------------------------------------------

/// Chain hash: sha256(prev_hash ‖ seq ‖ kind ‖ node_id ‖ detail-json), hex.
/// The genesis event's prev_hash is "".
fn event_hash(prev: &str, seq: i64, kind: &str, node_id: Option<&str>, detail: &str) -> String {
    let mut h = Sha256::new();
    h.update(prev.as_bytes());
    h.update(seq.to_string().as_bytes());
    h.update(b"\n");
    h.update(kind.as_bytes());
    h.update(b"\n");
    h.update(node_id.unwrap_or("").as_bytes());
    h.update(b"\n");
    h.update(detail.as_bytes());
    hex::encode(h.finalize())
}

/// Appends events for one run segment, continuing the stored chain.
struct EventWriter {
    run_id: String,
    seq: i64,
    prev: String,
}

impl EventWriter {
    fn append(
        &mut self,
        conn: &Connection,
        kind: &str,
        node_id: Option<&str>,
        detail: serde_json::Value,
    ) -> CoreResult<()> {
        let detail_str = detail.to_string();
        let hash = event_hash(&self.prev, self.seq, kind, node_id, &detail_str);
        store::append_event(
            conn,
            &self.run_id,
            &store::NewEvent {
                seq: self.seq,
                kind,
                node_id,
                detail_json: &detail_str,
                hash: &hash,
                prev_hash: &self.prev,
            },
        )?;
        self.prev = hash;
        self.seq += 1;
        Ok(())
    }
}

fn retry_safe(row: &store::RecoveryRow) -> bool {
    row.case_status == "failed" && row.run_status == "error"
        && matches!(row.intake_status.as_deref(), Some("failed" | "interrupted"))
        && !row.execution_started && row.last_node_id.is_none()
}

fn recovery_view(row: store::RecoveryRow) -> RecoveryCase {
    let safe = retry_safe(&row);
    let detail = row.failure_detail.as_deref().and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
    let diagnostic = detail.as_ref().and_then(|value| value["diagnostic"].as_str()).map(str::to_owned);
    let failure_reason = detail.as_ref().and_then(|value| value["error"].as_str()).map(str::to_owned).unwrap_or(row.error);
    RecoveryCase {
        run_id: row.run_id, case_reference: row.reference, flow_id: row.flow_id,
        case_status: row.case_status, run_status: row.run_status, failure_reason, diagnostic,
        event_count: row.event_count, updated_at: row.updated_at, intake_status: row.intake_status,
        last_node_id: row.last_node_id, retry_safe: safe,
    }
}

fn valid_event_chain(rows: &[store::EventRow]) -> bool {
    if rows.first().is_none_or(|row| row.kind != "case_submitted") { return false; }
    let mut previous = "";
    for (index, row) in rows.iter().enumerate() {
        if row.seq != index as i64 || row.prev_hash != previous
            || row.hash != event_hash(previous, row.seq, &row.kind, row.node_id.as_deref(), &row.detail) {
            return false;
        }
        previous = &row.hash;
    }
    true
}

fn audit_view(run_id: &str, rows: Vec<store::EventRow>) -> AuditView {
    let chain_valid = valid_event_chain(&rows);
    let events = rows.into_iter().map(|row| AuditEvent {
        seq: row.seq, kind: row.kind, node_id: row.node_id,
        detail: serde_json::from_str(&row.detail).unwrap_or(serde_json::Value::Null),
        hash: row.hash, prev_hash: row.prev_hash, created_at: row.created_at,
    }).collect();
    AuditView { run_id: run_id.into(), chain_valid, events }
}

// --- the core ---------------------------------------------------------------------

impl Core {
    pub fn open(
        db_path: &str,
        backends: BackendRegistry,
        api_token: Option<String>,
    ) -> CoreResult<Self> {
        let conn = store::open(db_path)?;
        Ok(Core {
            conn: Mutex::new(conn),
            backends,
            api_token,
            notify: None,
            uploads_dir: std::path::PathBuf::from("uploads"),
            intake_queue_limit: 1000,
        })
    }

    // --- citizen documents ---------------------------------------------------------

    /// Store an uploaded document (bytes to disk, metadata to the database).
    /// Unattached until a submission claims it via `attachments`.
    pub fn save_upload(&self, filename: &str, mime: &str, bytes: &[u8]) -> CoreResult<DocumentView> {
        if !UPLOAD_MIMES.contains(&mime) {
            return Err(CoreError::BadRequest(format!(
                "unsupported document type {mime:?} (allowed: {})",
                UPLOAD_MIMES.join(", ")
            )));
        }
        if bytes.is_empty() || bytes.len() > UPLOAD_MAX_BYTES {
            return Err(CoreError::BadRequest(format!(
                "document must be 1 byte to {UPLOAD_MAX_BYTES} bytes"
            )));
        }
        let id = Uuid::new_v4().to_string();
        std::fs::create_dir_all(&self.uploads_dir)
            .map_err(|e| CoreError::Internal(format!("uploads dir: {e}")))?;
        std::fs::write(self.uploads_dir.join(&id), bytes)
            .map_err(|e| CoreError::Internal(format!("writing upload: {e}")))?;
        // The stored name is display metadata only; the file on disk is the
        // opaque id, so a hostile filename never touches a path.
        let filename = filename.trim();
        let filename = if filename.is_empty() { "document" } else { filename };
        store::create_document(&self.lock(), &id, filename, mime, bytes.len() as i64)?;
        let doc = store::get_document(&self.lock(), &id)?
            .ok_or_else(|| CoreError::Internal("upload row vanished".into()))?;
        Ok(document_view(doc))
    }

    /// The documents attached to a case, for the inbox.
    pub fn case_documents(&self, reference: &str) -> CoreResult<Vec<DocumentView>> {
        let guard = self.lock();
        let case = store::get_case_by_reference(&guard, reference)?
            .ok_or_else(|| CoreError::NotFound(format!("case {reference:?} not found")))?;
        Ok(store::documents_for_case(&guard, &case.id)?
            .into_iter()
            .map(document_view)
            .collect())
    }

    /// A document's metadata and file path, for serving its bytes.
    pub fn document(&self, id: &str) -> CoreResult<(DocumentView, std::path::PathBuf)> {
        let doc = store::get_document(&self.lock(), id)?
            .ok_or_else(|| CoreError::NotFound(format!("document {id:?} not found")))?;
        let path = self.uploads_dir.join(&doc.id);
        Ok((document_view(doc), path))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    // --- staff accounts + sessions ------------------------------------------------

    pub fn create_user(
        &self,
        username: &str,
        display_name: &str,
        role: &str,
        password: &str,
    ) -> CoreResult<UserView> {
        if !ROLES.contains(&role) {
            return Err(CoreError::BadRequest(format!(
                "role must be one of {}, got {role:?}",
                ROLES.join(", ")
            )));
        }
        if username.trim().is_empty() || password.len() < 8 {
            return Err(CoreError::BadRequest(
                "username required; password must be at least 8 characters".into(),
            ));
        }
        use argon2::{Argon2, PasswordHasher};
        let hash = Argon2::default()
            .hash_password(password.as_bytes())
            .map_err(|e| CoreError::Internal(format!("hashing password: {e}")))?
            .to_string();
        let id = Uuid::new_v4().to_string();
        let guard = self.lock();
        if store::user_by_username(&guard, username)?.is_some() {
            return Err(CoreError::Conflict(format!("username {username:?} taken")));
        }
        store::create_user(&guard, &id, username, display_name, role, &hash)?;
        Ok(UserView {
            id,
            username: username.to_string(),
            display_name: display_name.to_string(),
            role: role.to_string(),
        })
    }

    /// Verify credentials and mint a session token (returned once, stored
    /// hashed, valid 7 days).
    pub fn login(&self, username: &str, password: &str) -> CoreResult<LoginView> {
        use argon2::{Argon2, PasswordHash, PasswordVerifier};
        let user = store::user_by_username(&self.lock(), username)?
            .ok_or_else(|| CoreError::Unauthorized("invalid username or password".into()))?;
        let parsed = PasswordHash::new(&user.password_hash)
            .map_err(|e| CoreError::Internal(format!("stored hash: {e}")))?;
        if Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_err()
        {
            return Err(CoreError::Unauthorized("invalid username or password".into()));
        }
        let token = format!(
            "{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
        store::create_session(&self.lock(), &token_hash(&token), &user.id, 24 * 7)?;
        Ok(LoginView {
            token,
            user: user_view(user),
        })
    }

    pub fn logout(&self, token: &str) -> CoreResult<()> {
        store::delete_session(&self.lock(), &token_hash(token))?;
        Ok(())
    }

    /// The user behind a session token, if the session is live.
    pub fn auth_user(&self, token: &str) -> CoreResult<Option<UserView>> {
        Ok(store::session_user(&self.lock(), &token_hash(token))?.map(user_view))
    }

    pub fn users(&self) -> CoreResult<Vec<UserView>> {
        Ok(store::list_users(&self.lock())?
            .into_iter()
            .map(user_view)
            .collect())
    }

    pub fn has_users(&self) -> CoreResult<bool> {
        Ok(store::user_count(&self.lock())? > 0)
    }

    /// First-boot bootstrap: when no users exist, create the admin account.
    /// Uses `password` when given, else generates one and returns it (the
    /// caller prints it exactly once).
    pub fn ensure_admin(&self, password: Option<String>) -> CoreResult<Option<String>> {
        if self.has_users()? {
            return Ok(None);
        }
        let (pw, generated) = match password {
            Some(p) => (p, None),
            None => {
                let p = Uuid::new_v4().simple().to_string();
                (p.clone(), Some(p))
            }
        };
        self.create_user("admin", "Administrator", "admin", &pw)?;
        Ok(generated)
    }

    // --- flows / channels -------------------------------------------------------

    pub fn put_flow(&self, flow: &FlowDefinition) -> CoreResult<()> {
        store::put_flow(&self.lock(), &flow.id, &serde_json::to_string(flow)?)?;
        Ok(())
    }

    pub fn get_flow(&self, id: &str) -> CoreResult<FlowDefinition> {
        let raw = store::get_flow(&self.lock(), id)?
            .ok_or_else(|| CoreError::NotFound(format!("flow {id:?} not found")))?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn list_flows(&self) -> CoreResult<Vec<FlowDefinition>> {
        store::list_flows(&self.lock())?
            .iter()
            .map(|raw| serde_json::from_str(raw).map_err(CoreError::from))
            .collect()
    }

    pub fn put_channel(&self, channel: &ChannelDefinition) -> CoreResult<()> {
        store::put_channel(&self.lock(), &channel.id, &serde_json::to_string(channel)?)?;
        Ok(())
    }

    pub fn list_channels(&self) -> CoreResult<Vec<ChannelDefinition>> {
        store::list_channels(&self.lock())?
            .iter()
            .map(|raw| serde_json::from_str(raw).map_err(CoreError::from))
            .collect()
    }

    /// Everything a run can reach: the channel registry plus the latest
    /// published flows (for nested-flow channels — drafts are never run on a
    /// citizen's behalf). Loaded up front; fine at pilot scale. Known
    /// limitation: nested flows resolve to latest-published at execution
    /// time, not pinned at submission (full graph pinning is future work).
    fn run_context(&self) -> CoreResult<RunContext> {
        let channels = self
            .list_channels()?
            .into_iter()
            .map(|c| (c.id.clone(), c))
            .collect();
        let flows = self
            .published_flows()?
            .into_iter()
            .map(|f| (f.id.clone(), f))
            .collect();
        Ok(RunContext { channels, flows })
    }

    // --- publish lifecycle -----------------------------------------------------

    /// Snapshot the draft as the next immutable published version. Citizens
    /// submit against published versions only; running cases stay pinned to
    /// the version they started on.
    pub fn publish(&self, flow_id: &str, published_by: Option<&str>) -> CoreResult<(String, i64)> {
        let flow = self.get_flow(flow_id)?;
        // Structural sanity; full validation lives in the studio compiler.
        for edge in &flow.edges {
            let ok = |id: &str| flow.nodes.iter().any(|n| n.id == id);
            if !ok(&edge.from) || !ok(&edge.to) {
                return Err(CoreError::BadRequest(format!(
                    "edge {} references a missing node; fix the flow before publishing",
                    edge.id
                )));
            }
        }
        if flow.nodes.is_empty() {
            return Err(CoreError::BadRequest("cannot publish an empty flow".into()));
        }
        let version = store::publish_flow_version(
            &self.lock(),
            flow_id,
            &serde_json::to_string(&flow)?,
            published_by,
        )?;
        Ok((flow_id.to_string(), version))
    }

    /// The latest published definition, or a clear error when none exists.
    fn latest_published(&self, flow_id: &str) -> CoreResult<(i64, FlowDefinition)> {
        let (version, raw) = store::latest_published(&self.lock(), flow_id)?.ok_or_else(|| {
            CoreError::BadRequest(format!(
                "flow {flow_id:?} has no published version; publish it first"
            ))
        })?;
        Ok((version, serde_json::from_str(&raw)?))
    }

    /// The definition a run must execute: its pinned published version, or
    /// the draft for legacy runs created before versioning.
    fn pinned_flow(&self, run: &store::RunRow) -> CoreResult<FlowDefinition> {
        match run.flow_version {
            Some(v) => {
                let raw = store::flow_version(&self.lock(), &run.flow_id, v)?.ok_or_else(|| {
                    CoreError::Internal(format!(
                        "run {} pins {}@v{v}, which is missing",
                        run.id, run.flow_id
                    ))
                })?;
                Ok(serde_json::from_str(&raw)?)
            }
            None => self.get_flow(&run.flow_id),
        }
    }

    fn published_flows(&self) -> CoreResult<Vec<FlowDefinition>> {
        store::latest_published_all(&self.lock())?
            .iter()
            .map(|raw| serde_json::from_str(raw).map_err(CoreError::from))
            .collect()
    }

    pub fn flow_versions(&self, flow_id: &str) -> CoreResult<Vec<FlowVersionView>> {
        // 404 for a flow that never existed; a draft with no versions is [].
        self.get_flow(flow_id)?;
        Ok(store::list_flow_versions(&self.lock(), flow_id)?
            .into_iter()
            .map(|v| FlowVersionView {
                version: v.version,
                published_at: v.published_at,
                published_by: v.published_by,
            })
            .collect())
    }

    pub fn flow_version(&self, flow_id: &str, version: i64) -> CoreResult<FlowDefinition> {
        let raw = store::flow_version(&self.lock(), flow_id, version)?.ok_or_else(|| {
            CoreError::NotFound(format!("flow {flow_id:?} has no version {version}"))
        })?;
        Ok(serde_json::from_str(&raw)?)
    }

    /// Studio listing: drafts with their publish state.
    pub fn flow_summaries(&self) -> CoreResult<Vec<FlowSummary>> {
        let guard = self.lock();
        let mut out = Vec::new();
        for raw in store::list_flows(&guard)? {
            let flow: FlowDefinition = serde_json::from_str(&raw)?;
            let latest = store::latest_published(&guard, &flow.id)?;
            let (latest_version, dirty) = match &latest {
                Some((v, published_raw)) => (Some(*v), *published_raw != raw),
                None => (None, true),
            };
            out.push(FlowSummary {
                id: flow.id,
                title: flow.title,
                node_count: flow.nodes.len(),
                latest_version,
                draft_dirty: dirty,
            });
        }
        Ok(out)
    }

    /// Every submittable door across published flows: channel nodes bound to
    /// an inbound ui channel with no incoming edge, plus the payload schema
    /// (the union of the channel's `returns` fields, first declaration wins).
    /// This is what a citizen-facing client renders as a form.
    pub fn doors(&self) -> CoreResult<Vec<DoorView>> {
        let flows = self.published_flows()?;
        let channels: std::collections::BTreeMap<String, ChannelDefinition> = self
            .list_channels()?
            .into_iter()
            .map(|c| (c.id.clone(), c))
            .collect();
        let mut out = Vec::new();
        for flow in &flows {
            for node in &flow.nodes {
                if node.kind != "channel" {
                    continue;
                }
                let Some(ch) = node.channel_id.as_ref().and_then(|id| channels.get(id)) else {
                    continue;
                };
                if ch.direction != "inbound" && ch.direction != "both" {
                    continue;
                }
                if !matches!(ch.binding, crate::model::ChannelBinding::Ui) {
                    continue;
                }
                if flow.edges.iter().any(|e| e.to == node.id) {
                    continue;
                }
                let mut seen = std::collections::BTreeSet::new();
                let mut fields = Vec::new();
                for msg in &ch.returns {
                    for f in &msg.fields {
                        if !seen.insert(f.name.clone()) {
                            continue;
                        }
                        fields.push(DoorField {
                            name: f.name.clone(),
                            field_type: f.field_type.clone(),
                            required: f.required.unwrap_or(true),
                            description: f.description.clone(),
                            default: f.default.clone(),
                        });
                    }
                }
                out.push(DoorView {
                    flow_id: flow.id.clone(),
                    flow_title: flow.title.clone(),
                    door_id: node.id.clone(),
                    door_label: node.label.clone(),
                    description: node.description.clone().or_else(|| ch.description.clone()),
                    fields,
                });
            }
        }
        Ok(out)
    }

    // --- submit -------------------------------------------------------------------

    pub fn submit(
        &self,
        flow_id: &str,
        door_id: &str,
        payload: BTreeMap<String, Value>,
        contact: Option<&str>,
        attachments: &[String],
        idempotency_key: Option<&str>,
    ) -> CoreResult<CaseView> {
        let key = idempotency_key.map(str::to_owned).unwrap_or_else(|| Uuid::new_v4().to_string());
        if !(16..=128).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(CoreError::BadRequest("Idempotency-Key must be 16-128 non-space ASCII characters".into()));
        }
        let key_hash = token_hash(&key);
        let contact = contact.map(str::trim).filter(|value| !value.is_empty());
        let mut sorted_attachments = attachments.to_vec();
        sorted_attachments.sort();
        let request_hash = token_hash(&serde_json::to_string(&(flow_id, door_id, &payload, contact, &sorted_attachments))?);
        if let Some(receipt) = Self::existing_receipt(&self.lock(), &key_hash, &request_hash)? {
            return Ok(receipt);
        }

        let (flow_version, flow) = self.latest_published(flow_id)?;
        let door = flow.nodes.iter().find(|node| node.id == door_id && node.kind == "channel")
            .ok_or_else(|| CoreError::BadRequest("not a public entry door".into()))?;
        let ctx = self.run_context()?;
        let channel = door.channel_id.as_ref().and_then(|id| ctx.channels.get(id));
        let channel = channel.filter(|channel| {
            matches!(channel.binding, crate::model::ChannelBinding::Ui)
                && matches!(channel.direction.as_str(), "inbound" | "both")
                && !flow.edges.iter().any(|edge| edge.to == door.id)
        }).ok_or_else(|| CoreError::BadRequest("not a public entry door".into()))?;
        let mut errors = crate::model::validate_intake(channel, &payload, attachments);
        let payload_json = serde_json::to_string(&payload)?;
        let context_json = serde_json::to_string(&ctx)?;
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Recheck under the write transaction: concurrent identical requests share one receipt.
        if let Some(receipt) = Self::existing_receipt(&tx, &key_hash, &request_hash)? {
            return Ok(receipt);
        }
        let mut seen = std::collections::BTreeSet::new();
        for id in attachments {
            let available = store::get_document(&tx, id)?.is_some_and(|doc| doc.case_id.is_none());
            if !seen.insert(id) || !available {
                errors.insert("_attachments".into(), "invalid_attachments".into());
            }
        }
        if !errors.is_empty() {
            return Err(CoreError::InvalidInput(errors));
        }
        if store::pending_intake_count(&tx)? >= i64::from(self.intake_queue_limit) {
            return Err(CoreError::Unavailable("submission queue is full; retry the same request later".into()));
        }
        let case_id = Uuid::new_v4().to_string();
        let reference = new_reference();
        let run_id = Uuid::new_v4().to_string();
        let receipt = CaseView {
            reference_no: reference.clone(), flow_id: flow_id.into(), status: "queued".into(), run_status: "queued".into(),
            outcome: None, result: String::new(), error: None, pending_task: None, run_id: run_id.clone(),
        };
        store::create_case(&tx, &store::NewCase {
            id: &case_id, reference_no: &reference, flow_id, flow_version, contact,
            payload_json: &payload_json, status: "queued",
        })?;
        store::create_run(&tx, &run_id, &case_id, flow_id, flow_version, door_id)?;
        if store::associate_documents(&tx, &case_id, attachments)? != attachments.len() {
            return Err(CoreError::Conflict("an attachment is no longer available".into()));
        }
        let mut writer = EventWriter { run_id: run_id.clone(), seq: 0, prev: String::new() };
        writer.append(&tx, "case_submitted", Some(door_id), serde_json::json!({
            "payload": payload, "flowId": flow_id, "flowVersion": flow_version, "flow": flow,
        }))?;
        store::save_run_state(&tx, &run_id, &store::RunState {
            status: "queued", current_node: Some(door_id), vars_json: &payload_json,
            result: "", error: "", event_count: writer.seq,
        })?;
        store::enqueue_intake(&tx, &store::NewIntake {
            run_id: &run_id, key_hash: &key_hash, request_hash: &request_hash,
            receipt: &serde_json::to_string(&receipt)?, context: &context_json,
        })?;
        tx.commit()?;
        Ok(receipt)
    }

    fn existing_receipt(conn: &Connection, key_hash: &str, request_hash: &str) -> CoreResult<Option<CaseView>> {
        match store::intake_receipt(conn, key_hash)? {
            None => Ok(None),
            Some((expected, receipt)) if expected == request_hash => Ok(Some(serde_json::from_str(&receipt)?)),
            Some(_) => Err(CoreError::Conflict("Idempotency-Key was already used for a different request".into())),
        }
    }

    /// Claim and execute at most one initial segment. The runtime starts one intake worker.
    pub fn process_next_intake(&self) -> CoreResult<bool> {
        let (job, run) = {
            let mut guard = self.lock();
            let tx = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let Some(job) = store::claim_intake(&tx)? else { return Ok(false) };
            let run = store::get_run(&tx, &job.run_id)?
                .ok_or_else(|| CoreError::Internal("intake run missing".into()))?;
            store::set_case_status(&tx, &run.case_id, "running")?;
            store::save_run_state(&tx, &run.id, &store::RunState {
                status: "running", current_node: Some(&run.entry_node_id), vars_json: &run.vars,
                result: "", error: "", event_count: run.event_count,
            })?;
            tx.commit()?;
            (job, run)
        };
        let result = self.execute_intake(&job, &run);
        if let Err(error) = &result {
            self.fail_intake(&run, "failed", "Processing failed; staff review is required before retry.", Some(&format!("{error:?}")))?;
        }
        result.map(|()| true)
    }

    fn execute_intake(&self, job: &store::IntakeJob, run: &store::RunRow) -> CoreResult<()> {
        let ctx: RunContext = serde_json::from_str(&job.context)?;
        let payload: BTreeMap<String, Value> = serde_json::from_str(&run.vars)?;
        let flow = self.pinned_flow(run)?;
        let mut effects = ServerEffects::new(&self.backends);
        for node in &flow.nodes {
            if node.kind == "agent" {
                effects.validate_agent_backend(node.agent_ref.as_deref()).map_err(CoreError::BadRequest)?;
            }
        }
        let mut engine = FlowRun::new(flow);
        // Commit the conservative boundary before any engine work or external call.
        if !store::mark_intake_execution_started(&self.lock(), &run.id)? {
            return Err(CoreError::Conflict("intake is no longer running".into()));
        }
        engine.start(&mut effects, Some(&ctx), &run.entry_node_id, &payload);
        let mut guard = self.lock();
        let tx = guard.transaction()?;
        if !store::finish_intake(&tx, &run.id, "completed")? {
            return Err(CoreError::Conflict("intake is no longer owned by this worker".into()));
        }
        let mut writer = EventWriter {
            run_id: run.id.clone(), seq: run.event_count,
            prev: store::last_event_hash(&tx, &run.id)?.unwrap_or_default(),
        };
        persist_segment(&tx, &mut writer, &run.case_id, &engine, effects.calls)?;
        save_snapshot(&tx, &run.id, &run.case_id, &engine, writer.seq, self.notify.is_some())?;
        tx.commit()?;
        Ok(())
    }

    fn fail_intake(&self, run: &store::RunRow, status: &str, message: &str, diagnostic: Option<&str>) -> CoreResult<()> {
        let mut guard = self.lock();
        let tx = guard.transaction()?;
        if !store::finish_intake(&tx, &run.id, status)? { return Ok(()) }
        let mut writer = EventWriter {
            run_id: run.id.clone(), seq: run.event_count,
            prev: store::last_event_hash(&tx, &run.id)?.unwrap_or_default(),
        };
        writer.append(&tx, "run_failed", None, serde_json::json!({ "error": message, "diagnostic": diagnostic }))?;
        store::save_run_state(&tx, &run.id, &store::RunState {
            status: "error", current_node: None, vars_json: &run.vars,
            result: "", error: message, event_count: writer.seq,
        })?;
        store::set_case_status(&tx, &run.case_id, "failed")?;
        tx.commit()?;
        Ok(())
    }

    // --- resolve --------------------------------------------------------------------

    pub fn resolve(
        &self,
        task_id: &str,
        decision: &str,
        resolved_by: Option<&str>,
        note: Option<&str>,
    ) -> CoreResult<CaseView> {
        if decision != "approve" && decision != "reject" {
            return Err(CoreError::BadRequest(format!(
                "decision must be \"approve\" or \"reject\", got {decision:?}"
            )));
        }

        // Reserve phase: mark the task resolved so a concurrent resolve of the
        // same task loses with a conflict, and snapshot what the run needs.
        let (task, run) = {
            let mut guard = self.lock();
            let tx = guard.transaction().map_err(CoreError::from)?;
            let task = store::get_task(&tx, task_id)?
                .ok_or_else(|| CoreError::NotFound(format!("task {task_id:?} not found")))?;
            if !store::resolve_task(&tx, task_id, decision, resolved_by)? {
                return Err(CoreError::Conflict(format!(
                    "task {task_id:?} is already resolved"
                )));
            }
            let run = store::get_run(&tx, &task.run_id)?
                .ok_or_else(|| CoreError::Internal(format!("run {} missing", task.run_id)))?;
            if run.status != "awaiting" {
                return Err(CoreError::Conflict(format!(
                    "run {} is {}, not awaiting",
                    run.id, run.status
                )));
            }
            tx.commit().map_err(CoreError::from)?;
            (task, run)
        };

        self.apply_resolution(&task, &run, decision, resolved_by, note)?;
        let reference = store::case_reference(&self.lock(), &task.case_id)?
            .ok_or_else(|| CoreError::Internal("case vanished".to_string()))?;
        self.case_by_reference(&reference)
    }

    /// The apply half of a resolve: resume the suspended run and persist the
    /// segment. Also used by `recover()` to finish resolutions whose process
    /// crashed between the reserve and this write.
    fn apply_resolution(
        &self,
        task: &store::TaskRow,
        run: &store::RunRow,
        decision: &str,
        resolved_by: Option<&str>,
        note: Option<&str>,
    ) -> CoreResult<()> {
        // Execute (no lock): rebuild the suspended run — on the flow version
        // it is pinned to — and resume it.
        let flow = self.pinned_flow(run)?;
        let ctx = self.run_context()?;
        let vars: BTreeMap<String, Value> = serde_json::from_str(&run.vars)?;
        let mut engine = FlowRun::restore(
            flow,
            Some(run.entry_node_id.clone()),
            vars,
            run.result.clone(),
            Pending {
                node_id: task.node_id.clone(),
                label: task.label.clone(),
                prompt: task.prompt.clone(),
            },
        );
        let mut effects = ServerEffects::new(&self.backends);
        engine.resolve(&mut effects, Some(&ctx), decision);

        // Write phase: continue the event chain and persist the new segment.
        let mut guard = self.lock();
        let tx = guard.transaction().map_err(CoreError::from)?;
        let prev = store::last_event_hash(&tx, &run.id)?.unwrap_or_default();
        let mut writer = EventWriter {
            run_id: run.id.clone(),
            seq: run.event_count,
            prev,
        };
        writer.append(
            &tx,
            "gate_resolved",
            Some(&task.node_id),
            serde_json::json!({
                "taskId": task.id,
                "decision": decision,
                "resolvedBy": resolved_by,
                "note": note,
            }),
        )?;
        persist_segment(&tx, &mut writer, &task.case_id, &engine, effects.calls)?;
        save_snapshot(&tx, &run.id, &task.case_id, &engine, writer.seq, self.notify.is_some())?;
        tx.commit().map_err(CoreError::from)?;
        Ok(())
    }

    /// Fire every due timer: resume each parked run and persist its next
    /// segment. Crash-safe: the timer stays unfired until the resume commits,
    /// so a crash mid-fire re-fires it after restart. Returns the fired count.
    pub fn fire_due_timers(&self) -> CoreResult<usize> {
        let due = store::due_timers(&self.lock())?;
        let mut fired = 0;
        for timer in due {
            match self.fire_timer(&timer) {
                Ok(true) => fired += 1,
                Ok(false) => {}
                Err(e) => {
                    // One broken timer must not starve the rest.
                    eprintln!("timer {} failed: {e:?}", timer.id);
                }
            }
        }
        Ok(fired)
    }

    fn fire_timer(&self, timer: &store::TimerRow) -> CoreResult<bool> {
        // Read phase: the run must still be parked at this timer.
        let Some(run) = store::get_run(&self.lock(), &timer.run_id)? else {
            return Ok(false);
        };
        if run.status != "waiting" {
            return Ok(false);
        }
        let flow = self.pinned_flow(&run)?;
        let ctx = self.run_context()?;
        let vars: BTreeMap<String, Value> = serde_json::from_str(&run.vars)?;
        let mut engine = FlowRun::restore_timer(
            flow,
            Some(run.entry_node_id.clone()),
            vars,
            run.result.clone(),
            PendingTimer {
                node_id: timer.node_id.clone(),
                seconds: timer.seconds,
            },
        );
        let mut effects = ServerEffects::new(&self.backends);
        engine.resume_timer(&mut effects, Some(&ctx));

        // Write phase: marking the timer fired is part of the same
        // transaction as the segment — all-or-nothing.
        let mut guard = self.lock();
        let tx = guard.transaction().map_err(CoreError::from)?;
        if !store::mark_timer_fired(&tx, &timer.id)? {
            return Ok(false); // another firing won; drop our work
        }
        let prev = store::last_event_hash(&tx, &run.id)?.unwrap_or_default();
        let mut writer = EventWriter {
            run_id: run.id.clone(),
            seq: run.event_count,
            prev,
        };
        writer.append(
            &tx,
            "timer_fired",
            Some(&timer.node_id),
            serde_json::json!({ "timerId": timer.id, "seconds": timer.seconds }),
        )?;
        persist_segment(&tx, &mut writer, &timer.case_id, &engine, effects.calls)?;
        save_snapshot(&tx, &run.id, &timer.case_id, &engine, writer.seq, self.notify.is_some())?;
        tx.commit().map_err(CoreError::from)?;
        Ok(true)
    }

    /// Deliver every due notification through the configured gateway,
    /// recording success or scheduling the next backoff attempt. Returns the
    /// count delivered.
    pub fn deliver_due_notifications(&self) -> CoreResult<usize> {
        let due = store::due_notifications(&self.lock())?;
        if due.is_empty() {
            return Ok(0);
        }
        let Some(config) = &self.notify else {
            return Ok(0);
        };
        let mut delivered = 0;
        for n in due {
            let (reference, status, outcome) = {
                let guard = self.lock();
                let reference = store::case_reference(&guard, &n.case_id)?
                    .unwrap_or_else(|| n.case_id.clone());
                let case = store::get_case_by_reference(&guard, &reference)?;
                let status = case.map(|c| c.status).unwrap_or_default();
                let outcome = store::get_run_for_case(&guard, &n.case_id)?
                    .and_then(|r| {
                        let vars: BTreeMap<String, Value> =
                            serde_json::from_str(&r.vars).ok()?;
                        match vars.get("outcome") {
                            Some(Value::Str(s)) => Some(s.clone()),
                            _ => None,
                        }
                    });
                (reference, status, outcome)
            };
            let payload = crate::notify::NotificationPayload {
                reference: &reference,
                contact: &n.contact,
                case_status: &status,
                outcome: outcome.as_deref(),
                message: &n.body,
            };
            // Delivery happens outside the lock; the gateway may be slow.
            match crate::notify::deliver(config, &payload) {
                Ok(()) => {
                    store::mark_notification_sent(&self.lock(), &n.id)?;
                    delivered += 1;
                }
                Err(e) => {
                    store::mark_notification_failed(&self.lock(), &n.id, &e, 5)?;
                }
            }
        }
        Ok(delivered)
    }

    /// Startup only: flag uncertain initial work for review, then recover
    /// interrupted human resolutions. Queued intake is picked up by the worker;
    /// due timers retain their existing scheduler recovery behavior.
    pub fn recover(&self) -> CoreResult<usize> {
        // Single-process startup only. A claimed segment may have produced effects;
        // retain it for review instead of blindly executing it again.
        let interrupted = store::running_intakes(&self.lock())?;
        let mut recovered = 0;
        for id in interrupted {
            let run = store::get_run(&self.lock(), &id)?
                .ok_or_else(|| CoreError::Internal("intake run missing".into()))?;
            self.fail_intake(&run, "interrupted", "Processing was interrupted; staff review is required before retry.", None)?;
            recovered += 1;
        }
        let orphans = store::orphaned_resolutions(&self.lock())?;
        let mut seen_runs = std::collections::BTreeSet::new();
        for task in orphans {
            // Newest-first ordering: only the latest resolution per run applies.
            if !seen_runs.insert(task.run_id.clone()) {
                continue;
            }
            let Some(run) = store::get_run(&self.lock(), &task.run_id)? else {
                continue;
            };
            if run.status != "awaiting" {
                continue;
            }
            let Some(decision) = task.decision.clone() else {
                continue;
            };
            self.apply_resolution(&task, &run, &decision, task.resolved_by.as_deref(), None)?;
            recovered += 1;
        }
        Ok(recovered)
    }

    // --- reads ----------------------------------------------------------------------

    pub fn case_by_reference(&self, reference: &str) -> CoreResult<CaseView> {
        let guard = self.lock();
        let case = store::get_case_by_reference(&guard, reference)?
            .ok_or_else(|| CoreError::NotFound(format!("case {reference:?} not found")))?;
        let run = store::get_run_for_case(&guard, &case.id)?
            .ok_or_else(|| CoreError::Internal(format!("case {reference:?} has no run")))?;
        let vars: BTreeMap<String, Value> = serde_json::from_str(&run.vars)?;
        let outcome = match vars.get("outcome") {
            Some(Value::Str(s)) if case.status != "closed" && case.status != "cancelled" => Some(s.clone()),
            _ => None,
        };
        let pending = store::open_task_for_case(&guard, &case.id)?
            .map(|t| task_view(&guard, t))
            .transpose()?;
        Ok(CaseView {
            reference_no: case.reference_no,
            flow_id: case.flow_id,
            status: case.status,
            run_status: run.status,
            outcome,
            result: run.result,
            error: (!run.error.is_empty()).then_some(run.error),
            pending_task: pending,
            run_id: run.id,
        })
    }

    pub fn tasks(&self, status: &str) -> CoreResult<Vec<TaskView>> {
        let guard = self.lock();
        store::list_tasks(&guard, status)?
            .into_iter()
            .map(|t| task_view(&guard, t))
            .collect()
    }

    pub fn claim(&self, task_id: &str, assignee: &str) -> CoreResult<TaskView> {
        let guard = self.lock();
        if !store::claim_task(&guard, task_id, assignee)? {
            return Err(CoreError::Conflict(format!(
                "task {task_id:?} is not open (already claimed or resolved)"
            )));
        }
        let task = store::get_task(&guard, task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("task {task_id:?} not found")))?;
        task_view(&guard, task)
    }

    pub fn recovery_cases(&self, offset: u32, limit: u32) -> CoreResult<Vec<RecoveryCase>> {
        if limit == 0 || limit > 100 {
            return Err(CoreError::BadRequest("limit must be between 1 and 100".into()));
        }
        Ok(store::recovery_cases(&self.lock(), offset, limit)?.into_iter().map(recovery_view).collect())
    }

    pub fn recovery_detail(&self, run_id: &str) -> CoreResult<RecoveryDetail> {
        let guard = self.lock();
        let row = store::recovery_case(&guard, run_id)?
            .ok_or_else(|| CoreError::NotFound("run not found".into()))?;
        let mut audit = audit_view(run_id, store::list_events(&guard, run_id)?);
        audit.chain_valid &= row.event_count == audit.events.len() as i64;
        let documents = store::documents_for_case(&guard, &row.case_id)?.into_iter().map(document_view).collect();
        Ok(RecoveryDetail { case: recovery_view(row), audit, documents })
    }

    pub fn decide_recovery(&self, run_id: &str, decision: RecoveryDecision, actor: serde_json::Value) -> CoreResult<CaseView> {
        let note = decision.note.trim();
        let evidence = decision.evidence.as_deref().map(str::trim).filter(|value| !value.is_empty());
        if note.is_empty() || note.len() > 4000 || evidence.is_some_and(|value| value.len() > 2000) {
            return Err(CoreError::BadRequest("a reason is required (maximum 4000 bytes); evidence is limited to 2000 bytes".into()));
        }
        if decision.action == RecoveryAction::CloseExternal && evidence.is_none() {
            return Err(CoreError::BadRequest("external closure requires a reconciliation reference".into()));
        }
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row = store::recovery_case(&tx, run_id)?
            .ok_or_else(|| CoreError::NotFound("run not found".into()))?;
        if row.case_status != "failed" || row.run_status != "error" || row.event_count != decision.expected_event_count {
            return Err(CoreError::Conflict("case changed or is not failed; reload before deciding".into()));
        }
        let run = store::get_run(&tx, run_id)?.ok_or_else(|| CoreError::NotFound("run not found".into()))?;
        let events = store::list_events(&tx, run_id)?;
        if !valid_event_chain(&events) || events.len() as i64 != row.event_count {
            return Err(CoreError::Conflict("audit chain is inconsistent; recovery is blocked".into()));
        }
        let (case_status, run_status, vars, result, error) = match decision.action {
            RecoveryAction::Retry => {
                if !retry_safe(&row) {
                    return Err(CoreError::Conflict("execution may have started; retry requires effect reconciliation and is blocked".into()));
                }
                if store::pending_intake_count(&tx)? >= i64::from(self.intake_queue_limit) {
                    return Err(CoreError::Unavailable("submission queue is full; retry later".into()));
                }
                let submitted: serde_json::Value = serde_json::from_str(&events[0].detail)?;
                let payload: BTreeMap<String, Value> = serde_json::from_value(submitted["payload"].clone())?;
                if !store::requeue_unstarted_intake(&tx, run_id)? {
                    return Err(CoreError::Conflict("intake is no longer retryable".into()));
                }
                ("queued", "queued", serde_json::to_string(&payload)?, String::new(), String::new())
            }
            RecoveryAction::RecordReview => ("failed", "error", run.vars.clone(), run.result.clone(), run.error.clone()),
            RecoveryAction::CloseExternal => ("closed", "closed", run.vars.clone(), String::new(), String::new()),
            RecoveryAction::Cancel => ("cancelled", "cancelled", run.vars.clone(), String::new(), String::new()),
        };
        let mut writer = EventWriter {
            run_id: run_id.into(), seq: row.event_count,
            prev: events.last().map(|event| event.hash.clone()).unwrap_or_default(),
        };
        writer.append(&tx, "recovery_decision", None, serde_json::json!({
            "action": decision.action, "actor": actor, "note": note, "evidence": evidence,
            "previousEventCount": row.event_count, "previousCaseStatus": row.case_status,
            "previousIntakeStatus": row.intake_status,
            "retryBasis": if decision.action == RecoveryAction::Retry { Some("execution_not_started") } else { None },
        }))?;
        store::save_run_state(&tx, run_id, &store::RunState {
            status: run_status, current_node: if decision.action == RecoveryAction::Retry { Some(&run.entry_node_id) } else { None },
            vars_json: &vars, result: &result, error: &error, event_count: writer.seq,
        })?;
        store::set_case_status(&tx, &run.case_id, case_status)?;
        if matches!(decision.action, RecoveryAction::Cancel | RecoveryAction::CloseExternal) {
            store::cancel_pending_notifications(&tx, &run.case_id)?;
        }
        tx.commit()?;
        drop(guard);
        self.case_by_reference(&row.reference)
    }

    /// The full event chain for a run, with the hash chain re-verified.
    pub fn audit(&self, run_id: &str) -> CoreResult<AuditView> {
        let guard = self.lock();
        let run = store::get_run(&guard, run_id)?
            .ok_or_else(|| CoreError::NotFound(format!("run {run_id:?} not found")))?;
        let mut view = audit_view(run_id, store::list_events(&guard, run_id)?);
        view.chain_valid &= run.event_count == view.events.len() as i64;
        Ok(view)
    }
}

// --- replay ---------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayView {
    pub run_id: String,
    /// True when re-executing the pinned flow with the recorded effects
    /// reproduces the recorded steps, final variables, status, and result.
    pub matches: bool,
    /// Human-readable description of the first divergence, when any.
    pub divergence: Option<String>,
    pub recorded_steps: usize,
    pub replayed_steps: usize,
}

/// Effects scripted from the audit trail: each agent call must match the
/// recorded prompt and returns the recorded reply. Prompt mismatches are
/// collected (not fatal) so the replay can continue and report precisely.
struct ReplayEffects {
    agent: std::collections::VecDeque<(String, String)>,
    mismatches: Vec<String>,
}

impl crate::engine::Effects for ReplayEffects {
    fn run_shell(&mut self, _command: &str) -> Result<(i64, String), String> {
        // Parity with live runs: the service refuses shell actions, so a
        // recorded run can only contain refused shell steps.
        Err("shell actions are not available in the runtime service; \
             they are replaced by typed connectors (ROADMAP Phase 3)"
            .to_string())
    }

    fn run_agent(&mut self, prompt: &str, _agent_ref: Option<&str>) -> Result<String, String> {
        let Some((recorded_prompt, reply)) = self.agent.pop_front() else {
            self.mismatches
                .push(format!("agent call not in the recording: {prompt:?}"));
            return Err("replay: unrecorded agent call".to_string());
        };
        if prompt != recorded_prompt {
            self.mismatches.push(format!(
                "agent prompt diverged: recorded {recorded_prompt:?}, replayed {prompt:?}"
            ));
        }
        Ok(reply)
    }
}

impl Core {
    /// Re-execute a run from nothing but its audit trail: the pinned flow
    /// definition, the submitted payload, the recorded agent replies, gate
    /// decisions, and timer fires. Reports whether the engine reproduces the
    /// recorded steps and final state. (Channels/nested flows are resolved
    /// from the current registry until flow versioning pins them — Phase 2.)
    pub fn replay(&self, run_id: &str) -> CoreResult<ReplayView> {
        let run = store::get_run(&self.lock(), run_id)?
            .ok_or_else(|| CoreError::NotFound(format!("run {run_id:?} not found")))?;
        let events = store::list_events(&self.lock(), run_id)?;
        let first = events
            .first()
            .filter(|e| e.kind == "case_submitted")
            .ok_or_else(|| CoreError::BadRequest("run has no case_submitted event".into()))?;
        let submitted: serde_json::Value = serde_json::from_str(&first.detail)?;
        let flow: FlowDefinition = serde_json::from_value(submitted["flow"].clone())
            .map_err(|_| {
                CoreError::BadRequest(
                    "run predates pinned flow definitions and cannot be replayed".into(),
                )
            })?;
        let payload: BTreeMap<String, Value> =
            serde_json::from_value(submitted["payload"].clone())?;
        let entry_id = first
            .node_id
            .clone()
            .ok_or_else(|| CoreError::Internal("case_submitted has no door".into()))?;

        // Script the recorded world: agent calls, decisions, timer fires,
        // and the step sequence to reproduce.
        let mut agent = std::collections::VecDeque::new();
        let mut decisions = std::collections::VecDeque::new();
        let mut timer_fires = 0u32;
        let mut recorded: Vec<(String, String)> = Vec::new();
        for e in &events {
            let detail: serde_json::Value =
                serde_json::from_str(&e.detail).unwrap_or(serde_json::Value::Null);
            match e.kind.as_str() {
                "step" => {
                    recorded.push((
                        e.node_id.clone().unwrap_or_default(),
                        detail["detail"].as_str().unwrap_or_default().to_string(),
                    ));
                    if let Some(call) = detail.get("agent").filter(|a| a.is_object()) {
                        agent.push_back((
                            call["prompt"].as_str().unwrap_or_default().to_string(),
                            call["reply"].as_str().unwrap_or_default().to_string(),
                        ));
                    }
                }
                "gate_resolved" => decisions
                    .push_back(detail["decision"].as_str().unwrap_or_default().to_string()),
                "timer_fired" => timer_fires += 1,
                _ => {}
            }
        }

        // Re-execute.
        let ctx = self.run_context()?;
        let mut effects = ReplayEffects {
            agent,
            mismatches: Vec::new(),
        };
        let mut engine = FlowRun::new(flow);
        engine.start(&mut effects, Some(&ctx), &entry_id, &payload);
        loop {
            if engine.status == RunStatus::Awaiting && !decisions.is_empty() {
                let d = decisions.pop_front().unwrap();
                engine.resolve(&mut effects, Some(&ctx), &d);
            } else if engine.status == RunStatus::Waiting && timer_fires > 0 {
                timer_fires -= 1;
                engine.resume_timer(&mut effects, Some(&ctx));
            } else {
                break;
            }
        }

        // Compare the replayed world against the recorded one.
        let replayed: Vec<(String, String)> = engine
            .trace
            .iter()
            .map(|t| (t.node_id.clone(), t.detail.clone()))
            .collect();
        let mut divergence = effects.mismatches.first().cloned();
        if divergence.is_none() {
            for (i, r) in recorded.iter().enumerate() {
                match replayed.get(i) {
                    Some(p) if p == r => {}
                    other => {
                        divergence = Some(format!(
                            "step {i}: recorded {r:?}, replayed {other:?}"
                        ));
                        break;
                    }
                }
            }
        }
        if divergence.is_none() && replayed.len() != recorded.len() {
            divergence = Some(format!(
                "step count: recorded {}, replayed {}",
                recorded.len(),
                replayed.len()
            ));
        }
        if divergence.is_none() && engine.status.as_str() != run.status {
            divergence = Some(format!(
                "status: recorded {:?}, replayed {:?}",
                run.status,
                engine.status.as_str()
            ));
        }
        if divergence.is_none() {
            let recorded_vars: BTreeMap<String, Value> = serde_json::from_str(&run.vars)?;
            if engine.vars != recorded_vars {
                divergence = Some("final variables diverged".to_string());
            }
        }
        if divergence.is_none() && engine.result != run.result {
            divergence = Some("citizen-facing result diverged".to_string());
        }

        Ok(ReplayView {
            run_id: run_id.to_string(),
            matches: divergence.is_none(),
            divergence,
            recorded_steps: recorded.len(),
            replayed_steps: replayed.len(),
        })
    }
}

/// Public case reference: short, uppercase, no ambiguity with run/case ids.
fn new_reference() -> String {
    let id = Uuid::new_v4().simple().to_string().to_uppercase();
    format!("FS-{}", &id[..8])
}

fn document_view(d: store::DocumentRow) -> DocumentView {
    DocumentView {
        id: d.id,
        filename: d.filename,
        mime: d.mime,
        size: d.size,
        created_at: d.created_at,
    }
}

fn task_view(conn: &Connection, t: store::TaskRow) -> CoreResult<TaskView> {
    let reference = store::case_reference(conn, &t.case_id)?
        .ok_or_else(|| CoreError::Internal(format!("task {} has no case", t.id)))?;
    Ok(TaskView {
        id: t.id,
        run_id: t.run_id,
        case_reference: reference,
        node_id: t.node_id,
        label: t.label,
        prompt: t.prompt,
        status: t.status,
        assignee: t.assignee,
        created_at: t.created_at,
    })
}

/// Persist one engine segment: each trace entry becomes a `step` event (agent
/// steps enriched with the captured backend/model/prompt/raw reply), then the
/// terminal state: a durable task on suspension, or the finished/failed event.
fn persist_segment(
    conn: &Connection,
    writer: &mut EventWriter,
    case_id: &str,
    engine: &FlowRun,
    calls: Vec<AgentCall>,
) -> CoreResult<()> {
    let mut calls = calls.into_iter();
    for entry in &engine.trace {
        let mut detail = serde_json::json!({
            "label": entry.label,
            "kind": entry.kind,
            "detail": entry.detail,
        });
        if entry.kind == "agent" {
            if let Some(call) = calls.next() {
                detail["agent"] = serde_json::to_value(&call)?;
            }
        }
        writer.append(conn, "step", Some(&entry.node_id), detail)?;
    }
    match engine.status {
        RunStatus::Awaiting => {
            let pending = engine
                .pending
                .as_ref()
                .ok_or_else(|| CoreError::Internal("awaiting with no pending gate".into()))?;
            let task_id = Uuid::new_v4().to_string();
            store::create_task(
                conn,
                &task_id,
                &writer.run_id,
                case_id,
                &pending.node_id,
                &pending.label,
                &pending.prompt,
            )?;
            writer.append(
                conn,
                "gate_opened",
                Some(&pending.node_id),
                serde_json::json!({
                    "taskId": task_id,
                    "label": pending.label,
                    "prompt": pending.prompt,
                }),
            )?;
        }
        RunStatus::Waiting => {
            let timer = engine
                .pending_timer
                .as_ref()
                .ok_or_else(|| CoreError::Internal("waiting with no pending timer".into()))?;
            let timer_id = Uuid::new_v4().to_string();
            store::create_timer(
                conn,
                &timer_id,
                &writer.run_id,
                case_id,
                &timer.node_id,
                timer.seconds,
            )?;
            writer.append(
                conn,
                "timer_started",
                Some(&timer.node_id),
                serde_json::json!({ "timerId": timer_id, "seconds": timer.seconds }),
            )?;
        }
        RunStatus::Done => {
            writer.append(
                conn,
                "run_finished",
                None,
                serde_json::json!({ "result": engine.result, "vars": engine.vars }),
            )?;
        }
        RunStatus::Error => {
            writer.append(
                conn,
                "run_failed",
                None,
                serde_json::json!({ "error": engine.error }),
            )?;
        }
        RunStatus::Running | RunStatus::Idle => {
            return Err(CoreError::Internal(format!(
                "engine segment ended in unexpected status {}",
                engine.status.as_str()
            )));
        }
    }
    Ok(())
}

/// Map engine → (run status, case status), store the run snapshot, and — on
/// a terminal state with a contact on file — enqueue the citizen
/// notification in the same transaction.
fn save_snapshot(
    conn: &Connection,
    run_id: &str,
    case_id: &str,
    engine: &FlowRun,
    event_count: i64,
    notifier_configured: bool,
) -> CoreResult<()> {
    let (run_status, case_status) = match engine.status {
        RunStatus::Awaiting => ("awaiting", "awaiting_human"),
        // A parked run is still "processing" from the citizen's side.
        RunStatus::Waiting => ("waiting", "running"),
        RunStatus::Done => ("done", "done"),
        RunStatus::Error => ("error", "failed"),
        RunStatus::Running | RunStatus::Idle => ("running", "running"),
    };
    store::save_run_state(
        conn,
        run_id,
        &store::RunState {
            status: run_status,
            current_node: engine.current_id.as_deref(),
            vars_json: &serde_json::to_string(&engine.vars)?,
            result: &engine.result,
            error: &engine.error,
            event_count,
        },
    )?;
    store::set_case_status(conn, case_id, case_status)?;
    if matches!(case_status, "done" | "failed") {
        if let Some(contact) = store::case_contact(conn, case_id)? {
            let reference =
                store::case_reference(conn, case_id)?.unwrap_or_else(|| case_id.to_string());
            // The flow's citizen-facing message when it drafted one, else a
            // neutral bilingual line the gateway can pass through as-is.
            let body = if engine.result.is_empty() {
                format!("تم تحديث حالة طلبك {reference}. / Your application {reference} has been updated.")
            } else {
                engine.result.clone()
            };
            let status = if notifier_configured { "pending" } else { "skipped" };
            store::create_notification(
                conn,
                &Uuid::new_v4().to_string(),
                case_id,
                &contact,
                &body,
                status,
            )?;
        }
    }
    Ok(())
}
