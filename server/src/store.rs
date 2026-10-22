//! SQLite persistence. Free functions over a `rusqlite::Connection` so the
//! executor can compose them inside one transaction. This module is the
//! database seam: the schema is portable SQL, and swapping in Postgres (for
//! M3's concurrent `SKIP LOCKED` queue) replaces this file plus the
//! connection type, nothing above it.

use rusqlite::{params, Connection, OptionalExtension, Result};

/// Idempotent schema. Proper migration tooling arrives with the Postgres
/// switch; until then additive changes use `IF NOT EXISTS` / `ALTER TABLE`.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS flows (
  id          TEXT PRIMARY KEY,
  definition  TEXT NOT NULL,
  updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS flow_versions (
  flow_id       TEXT NOT NULL,
  version       INTEGER NOT NULL,
  definition    TEXT NOT NULL,
  published_at  TEXT NOT NULL DEFAULT (datetime('now')),
  published_by  TEXT,
  PRIMARY KEY (flow_id, version)
);
CREATE TABLE IF NOT EXISTS channels (
  id          TEXT PRIMARY KEY,
  definition  TEXT NOT NULL,
  updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS cases (
  id            TEXT PRIMARY KEY,
  reference_no  TEXT NOT NULL UNIQUE,
  flow_id       TEXT NOT NULL,
  flow_version  INTEGER,
  contact       TEXT,
  payload       TEXT NOT NULL,
  status        TEXT NOT NULL,
  created_at    TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS runs (
  id             TEXT PRIMARY KEY,
  case_id        TEXT NOT NULL REFERENCES cases(id),
  flow_id        TEXT NOT NULL,
  flow_version   INTEGER,
  entry_node_id  TEXT NOT NULL,
  status         TEXT NOT NULL,
  current_node   TEXT,
  vars           TEXT NOT NULL,
  result         TEXT NOT NULL DEFAULT '',
  error          TEXT NOT NULL DEFAULT '',
  event_count    INTEGER NOT NULL DEFAULT 0,
  created_at     TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at     TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS run_events (
  run_id      TEXT NOT NULL REFERENCES runs(id),
  seq         INTEGER NOT NULL,
  kind        TEXT NOT NULL,
  node_id     TEXT,
  detail      TEXT NOT NULL,
  hash        TEXT NOT NULL,
  prev_hash   TEXT NOT NULL,
  created_at  TEXT NOT NULL DEFAULT (datetime('now')),
  PRIMARY KEY (run_id, seq)
);
CREATE TABLE IF NOT EXISTS human_tasks (
  id           TEXT PRIMARY KEY,
  run_id       TEXT NOT NULL REFERENCES runs(id),
  case_id      TEXT NOT NULL REFERENCES cases(id),
  node_id      TEXT NOT NULL,
  label        TEXT NOT NULL,
  prompt       TEXT NOT NULL,
  status       TEXT NOT NULL,
  assignee     TEXT,
  decision     TEXT,
  resolved_by  TEXT,
  created_at   TEXT NOT NULL DEFAULT (datetime('now')),
  resolved_at  TEXT
);
CREATE TABLE IF NOT EXISTS timers (
  id          TEXT PRIMARY KEY,
  run_id      TEXT NOT NULL REFERENCES runs(id),
  case_id     TEXT NOT NULL REFERENCES cases(id),
  node_id     TEXT NOT NULL,
  seconds     REAL NOT NULL,
  due_at      TEXT NOT NULL,
  fired       INTEGER NOT NULL DEFAULT 0,
  created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_timers_due ON timers(fired, due_at);
CREATE INDEX IF NOT EXISTS idx_tasks_status ON human_tasks(status);
CREATE INDEX IF NOT EXISTS idx_cases_reference ON cases(reference_no);
CREATE TABLE IF NOT EXISTS users (
  id             TEXT PRIMARY KEY,
  username       TEXT NOT NULL UNIQUE,
  display_name   TEXT NOT NULL,
  role           TEXT NOT NULL,
  password_hash  TEXT NOT NULL,
  created_at     TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS sessions (
  token_hash  TEXT PRIMARY KEY,
  user_id     TEXT NOT NULL REFERENCES users(id),
  created_at  TEXT NOT NULL DEFAULT (datetime('now')),
  expires_at  TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS notifications (
  id               TEXT PRIMARY KEY,
  case_id          TEXT NOT NULL REFERENCES cases(id),
  contact          TEXT NOT NULL,
  body             TEXT NOT NULL,
  status           TEXT NOT NULL,
  attempts         INTEGER NOT NULL DEFAULT 0,
  last_error       TEXT,
  next_attempt_at  TEXT NOT NULL DEFAULT (datetime('now')),
  created_at       TEXT NOT NULL DEFAULT (datetime('now')),
  sent_at          TEXT
);
CREATE INDEX IF NOT EXISTS idx_notifications_due ON notifications(status, next_attempt_at);
CREATE TABLE IF NOT EXISTS documents (
  id          TEXT PRIMARY KEY,
  case_id     TEXT REFERENCES cases(id),
  filename    TEXT NOT NULL,
  mime        TEXT NOT NULL,
  size        INTEGER NOT NULL,
  created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_documents_case ON documents(case_id);
CREATE TABLE IF NOT EXISTS intake_jobs (
  run_id        TEXT PRIMARY KEY REFERENCES runs(id),
  key_hash      TEXT NOT NULL UNIQUE,
  request_hash  TEXT NOT NULL,
  receipt       TEXT NOT NULL,
  context       TEXT NOT NULL,
  status        TEXT NOT NULL DEFAULT 'queued',
  created_at    TEXT NOT NULL DEFAULT (datetime('now')),
  claimed_at    TEXT,
  execution_started INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_intake_jobs_status ON intake_jobs(status);
";

pub fn open(path: &str) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.execute_batch(SCHEMA)?;
    // Additive column migrations for databases created before the column
    // existed ("duplicate column" failures are the already-migrated case).
    for ddl in [
        "ALTER TABLE cases ADD COLUMN flow_version INTEGER",
        "ALTER TABLE runs ADD COLUMN flow_version INTEGER",
        "ALTER TABLE cases ADD COLUMN contact TEXT",
    ] {
        let _ = conn.execute(ddl, []);
    }
    let has_marker: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('intake_jobs') WHERE name = 'execution_started'",
        [], |row| row.get(0),
    )?;
    if has_marker == 0 {
        // Older jobs have no proof that execution never started: fail closed.
        conn.execute("ALTER TABLE intake_jobs ADD COLUMN execution_started INTEGER NOT NULL DEFAULT 1", [])?;
    }
    Ok(conn)
}

// --- durable initial submissions ---------------------------------------------

pub struct NewIntake<'a> {
    pub run_id: &'a str,
    pub key_hash: &'a str,
    pub request_hash: &'a str,
    pub receipt: &'a str,
    pub context: &'a str,
}

pub fn enqueue_intake(conn: &Connection, job: &NewIntake<'_>) -> Result<()> {
    conn.execute(
        "INSERT INTO intake_jobs (run_id, key_hash, request_hash, receipt, context, execution_started)
         VALUES (?1, ?2, ?3, ?4, ?5, 0)",
        params![job.run_id, job.key_hash, job.request_hash, job.receipt, job.context],
    )?;
    Ok(())
}

pub fn intake_receipt(conn: &Connection, key_hash: &str) -> Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT request_hash, receipt FROM intake_jobs WHERE key_hash = ?1",
        params![key_hash],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()
}

pub fn pending_intake_count(conn: &Connection) -> Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM intake_jobs WHERE status IN ('queued', 'running')", [], |row| row.get(0))
}

pub struct IntakeJob {
    pub run_id: String,
    pub context: String,
}

pub fn claim_intake(conn: &Connection) -> Result<Option<IntakeJob>> {
    conn.query_row(
        "UPDATE intake_jobs SET status = 'running', claimed_at = datetime('now')
         WHERE run_id = (SELECT run_id FROM intake_jobs WHERE status = 'queued'
                         ORDER BY created_at, rowid LIMIT 1) AND status = 'queued'
         RETURNING run_id, context",
        [],
        |row| Ok(IntakeJob { run_id: row.get(0)?, context: row.get(1)? }),
    ).optional()
}

pub fn finish_intake(conn: &Connection, run_id: &str, status: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE intake_jobs SET status = ?2 WHERE run_id = ?1 AND status = 'running'",
        params![run_id, status],
    )? == 1)
}

pub fn running_intakes(conn: &Connection) -> Result<Vec<String>> {
    let mut statement = conn.prepare("SELECT run_id FROM intake_jobs WHERE status = 'running'")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    rows.collect()
}

pub fn mark_intake_execution_started(conn: &Connection, run_id: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE intake_jobs SET execution_started = 1 WHERE run_id = ?1 AND status = 'running'",
        params![run_id],
    )? == 1)
}

pub fn requeue_unstarted_intake(conn: &Connection, run_id: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE intake_jobs SET status = 'queued', claimed_at = NULL
         WHERE run_id = ?1 AND status IN ('failed', 'interrupted') AND execution_started = 0",
        params![run_id],
    )? == 1)
}

pub fn cancel_pending_notifications(conn: &Connection, case_id: &str) -> Result<()> {
    conn.execute("UPDATE notifications SET status = 'cancelled' WHERE case_id = ?1 AND status = 'pending'", params![case_id])?;
    Ok(())
}

pub struct RecoveryRow {
    pub run_id: String,
    pub case_id: String,
    pub reference: String,
    pub flow_id: String,
    pub case_status: String,
    pub run_status: String,
    pub error: String,
    pub event_count: i64,
    pub updated_at: String,
    pub intake_status: Option<String>,
    pub execution_started: bool,
    pub last_node_id: Option<String>,
    pub failure_detail: Option<String>,
}

const RECOVERY_SELECT: &str = "SELECT r.id, c.id, c.reference_no, r.flow_id, c.status,
    r.status, r.error, r.event_count, c.updated_at, j.status, COALESCE(j.execution_started, 1),
    (SELECT node_id FROM run_events WHERE run_id = r.id AND kind = 'step' ORDER BY seq DESC LIMIT 1),
    (SELECT detail FROM run_events WHERE run_id = r.id AND kind = 'run_failed' ORDER BY seq DESC LIMIT 1)
    FROM runs r JOIN cases c ON c.id = r.case_id LEFT JOIN intake_jobs j ON j.run_id = r.id";

fn recovery_from_row(row: &rusqlite::Row) -> Result<RecoveryRow> {
    Ok(RecoveryRow {
        run_id: row.get(0)?, case_id: row.get(1)?, reference: row.get(2)?, flow_id: row.get(3)?,
        case_status: row.get(4)?, run_status: row.get(5)?, error: row.get(6)?, event_count: row.get(7)?,
        updated_at: row.get(8)?, intake_status: row.get(9)?, execution_started: row.get(10)?,
        last_node_id: row.get(11)?, failure_detail: row.get(12)?,
    })
}

pub fn recovery_cases(conn: &Connection, offset: u32, limit: u32) -> Result<Vec<RecoveryRow>> {
    let mut statement = conn.prepare(&format!("{RECOVERY_SELECT}
        WHERE c.status = 'failed' AND r.status = 'error' ORDER BY c.updated_at, r.id LIMIT ?1 OFFSET ?2"))?;
    let rows = statement.query_map(params![limit, offset], recovery_from_row)?;
    rows.collect()
}

pub fn recovery_case(conn: &Connection, run_id: &str) -> Result<Option<RecoveryRow>> {
    conn.query_row(&format!("{RECOVERY_SELECT} WHERE r.id = ?1"), params![run_id], recovery_from_row).optional()
}

// --- flows / channels ---------------------------------------------------------

pub fn put_flow(conn: &Connection, id: &str, definition: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO flows (id, definition) VALUES (?1, ?2)
         ON CONFLICT(id) DO UPDATE SET definition = ?2, updated_at = datetime('now')",
        params![id, definition],
    )?;
    Ok(())
}

pub fn get_flow(conn: &Connection, id: &str) -> Result<Option<String>> {
    conn.query_row("SELECT definition FROM flows WHERE id = ?1", params![id], |r| {
        r.get(0)
    })
    .optional()
}

pub fn list_flows(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT definition FROM flows ORDER BY id")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

/// Snapshot the draft as the next immutable version; returns the version.
pub fn publish_flow_version(
    conn: &Connection,
    flow_id: &str,
    definition: &str,
    published_by: Option<&str>,
) -> Result<i64> {
    let next: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM flow_versions WHERE flow_id = ?1",
        params![flow_id],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO flow_versions (flow_id, version, definition, published_by)
         VALUES (?1, ?2, ?3, ?4)",
        params![flow_id, next, definition, published_by],
    )?;
    Ok(next)
}

pub fn latest_published(conn: &Connection, flow_id: &str) -> Result<Option<(i64, String)>> {
    conn.query_row(
        "SELECT version, definition FROM flow_versions
         WHERE flow_id = ?1 ORDER BY version DESC LIMIT 1",
        params![flow_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

pub fn flow_version(conn: &Connection, flow_id: &str, version: i64) -> Result<Option<String>> {
    conn.query_row(
        "SELECT definition FROM flow_versions WHERE flow_id = ?1 AND version = ?2",
        params![flow_id, version],
        |r| r.get(0),
    )
    .optional()
}

pub struct VersionRow {
    pub version: i64,
    pub published_at: String,
    pub published_by: Option<String>,
}

pub fn list_flow_versions(conn: &Connection, flow_id: &str) -> Result<Vec<VersionRow>> {
    let mut stmt = conn.prepare(
        "SELECT version, published_at, published_by FROM flow_versions
         WHERE flow_id = ?1 ORDER BY version DESC",
    )?;
    let rows = stmt.query_map(params![flow_id], |r| {
        Ok(VersionRow {
            version: r.get(0)?,
            published_at: r.get(1)?,
            published_by: r.get(2)?,
        })
    })?;
    rows.collect()
}

/// The latest published definition of every flow (what citizens can reach).
pub fn latest_published_all(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT fv.definition FROM flow_versions fv
         JOIN (SELECT flow_id, MAX(version) AS v FROM flow_versions GROUP BY flow_id) m
           ON m.flow_id = fv.flow_id AND m.v = fv.version
         ORDER BY fv.flow_id",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

pub fn put_channel(conn: &Connection, id: &str, definition: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO channels (id, definition) VALUES (?1, ?2)
         ON CONFLICT(id) DO UPDATE SET definition = ?2, updated_at = datetime('now')",
        params![id, definition],
    )?;
    Ok(())
}

pub fn list_channels(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT definition FROM channels ORDER BY id")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

// --- cases / runs ---------------------------------------------------------------

pub struct CaseRow {
    pub id: String,
    pub reference_no: String,
    pub flow_id: String,
    pub status: String,
}

pub struct NewCase<'a> {
    pub id: &'a str,
    pub reference_no: &'a str,
    pub flow_id: &'a str,
    pub flow_version: i64,
    pub contact: Option<&'a str>,
    pub payload_json: &'a str,
    pub status: &'a str,
}

pub fn create_case(conn: &Connection, case: &NewCase<'_>) -> Result<()> {
    conn.execute(
        "INSERT INTO cases (id, reference_no, flow_id, flow_version, contact, payload, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            case.id,
            case.reference_no,
            case.flow_id,
            case.flow_version,
            case.contact,
            case.payload_json,
            case.status,
        ],
    )?;
    Ok(())
}

pub fn case_contact(conn: &Connection, case_id: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT contact FROM cases WHERE id = ?1",
        params![case_id],
        |r| r.get(0),
    )
    .optional()
    .map(|o| o.flatten())
}

pub fn set_case_status(conn: &Connection, case_id: &str, status: &str) -> Result<()> {
    conn.execute(
        "UPDATE cases SET status = ?2, updated_at = datetime('now') WHERE id = ?1",
        params![case_id, status],
    )?;
    Ok(())
}

pub fn case_reference(conn: &Connection, case_id: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT reference_no FROM cases WHERE id = ?1",
        params![case_id],
        |r| r.get(0),
    )
    .optional()
}

pub fn get_case_by_reference(conn: &Connection, reference: &str) -> Result<Option<CaseRow>> {
    conn.query_row(
        "SELECT id, reference_no, flow_id, status FROM cases WHERE reference_no = ?1",
        params![reference],
        |r| {
            Ok(CaseRow {
                id: r.get(0)?,
                reference_no: r.get(1)?,
                flow_id: r.get(2)?,
                status: r.get(3)?,
            })
        },
    )
    .optional()
}

pub struct RunRow {
    pub id: String,
    pub case_id: String,
    pub flow_id: String,
    /// NULL only for runs created before versioning (they follow the draft).
    pub flow_version: Option<i64>,
    pub entry_node_id: String,
    pub status: String,
    pub vars: String,
    pub result: String,
    pub error: String,
    pub event_count: i64,
}

pub fn create_run(
    conn: &Connection,
    id: &str,
    case_id: &str,
    flow_id: &str,
    flow_version: i64,
    entry_node_id: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO runs (id, case_id, flow_id, flow_version, entry_node_id, status, vars)
         VALUES (?1, ?2, ?3, ?4, ?5, 'running', '{}')",
        params![id, case_id, flow_id, flow_version, entry_node_id],
    )?;
    Ok(())
}

pub struct RunState<'a> {
    pub status: &'a str,
    pub current_node: Option<&'a str>,
    pub vars_json: &'a str,
    pub result: &'a str,
    pub error: &'a str,
    pub event_count: i64,
}

pub fn save_run_state(conn: &Connection, run_id: &str, state: &RunState<'_>) -> Result<()> {
    conn.execute(
        "UPDATE runs SET status = ?2, current_node = ?3, vars = ?4, result = ?5,
                error = ?6, event_count = ?7, updated_at = datetime('now')
         WHERE id = ?1",
        params![
            run_id,
            state.status,
            state.current_node,
            state.vars_json,
            state.result,
            state.error,
            state.event_count,
        ],
    )?;
    Ok(())
}

const RUN_COLS: &str =
    "id, case_id, flow_id, flow_version, entry_node_id, status, vars, result, error, event_count";

fn run_from_row(r: &rusqlite::Row) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: r.get(0)?,
        case_id: r.get(1)?,
        flow_id: r.get(2)?,
        flow_version: r.get(3)?,
        entry_node_id: r.get(4)?,
        status: r.get(5)?,
        vars: r.get(6)?,
        result: r.get(7)?,
        error: r.get(8)?,
        event_count: r.get(9)?,
    })
}

pub fn get_run(conn: &Connection, run_id: &str) -> Result<Option<RunRow>> {
    conn.query_row(
        &format!("SELECT {RUN_COLS} FROM runs WHERE id = ?1"),
        params![run_id],
        run_from_row,
    )
    .optional()
}

pub fn get_run_for_case(conn: &Connection, case_id: &str) -> Result<Option<RunRow>> {
    conn.query_row(
        &format!("SELECT {RUN_COLS} FROM runs WHERE case_id = ?1 ORDER BY created_at LIMIT 1"),
        params![case_id],
        run_from_row,
    )
    .optional()
}

// --- run events (append-only, hash-chained) -------------------------------------

pub struct EventRow {
    pub seq: i64,
    pub kind: String,
    pub node_id: Option<String>,
    pub detail: String,
    pub hash: String,
    pub prev_hash: String,
    pub created_at: String,
}

pub struct NewEvent<'a> {
    pub seq: i64,
    pub kind: &'a str,
    pub node_id: Option<&'a str>,
    pub detail_json: &'a str,
    pub hash: &'a str,
    pub prev_hash: &'a str,
}

pub fn append_event(conn: &Connection, run_id: &str, event: &NewEvent<'_>) -> Result<()> {
    conn.execute(
        "INSERT INTO run_events (run_id, seq, kind, node_id, detail, hash, prev_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            run_id,
            event.seq,
            event.kind,
            event.node_id,
            event.detail_json,
            event.hash,
            event.prev_hash,
        ],
    )?;
    Ok(())
}

pub fn list_events(conn: &Connection, run_id: &str) -> Result<Vec<EventRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, kind, node_id, detail, hash, prev_hash, created_at
         FROM run_events WHERE run_id = ?1 ORDER BY seq",
    )?;
    let rows = stmt.query_map(params![run_id], |r| {
        Ok(EventRow {
            seq: r.get(0)?,
            kind: r.get(1)?,
            node_id: r.get(2)?,
            detail: r.get(3)?,
            hash: r.get(4)?,
            prev_hash: r.get(5)?,
            created_at: r.get(6)?,
        })
    })?;
    rows.collect()
}

pub fn last_event_hash(conn: &Connection, run_id: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT hash FROM run_events WHERE run_id = ?1 ORDER BY seq DESC LIMIT 1",
        params![run_id],
        |r| r.get(0),
    )
    .optional()
}

// --- human tasks -----------------------------------------------------------------

pub struct TaskRow {
    pub id: String,
    pub run_id: String,
    pub case_id: String,
    pub node_id: String,
    pub label: String,
    pub prompt: String,
    pub status: String,
    pub assignee: Option<String>,
    pub decision: Option<String>,
    pub resolved_by: Option<String>,
    pub created_at: String,
}

fn task_from_row(r: &rusqlite::Row) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        id: r.get(0)?,
        run_id: r.get(1)?,
        case_id: r.get(2)?,
        node_id: r.get(3)?,
        label: r.get(4)?,
        prompt: r.get(5)?,
        status: r.get(6)?,
        assignee: r.get(7)?,
        decision: r.get(8)?,
        resolved_by: r.get(9)?,
        created_at: r.get(10)?,
    })
}

const TASK_COLS: &str = "id, run_id, case_id, node_id, label, prompt, status, assignee, decision, resolved_by, created_at";

pub fn create_task(
    conn: &Connection,
    id: &str,
    run_id: &str,
    case_id: &str,
    node_id: &str,
    label: &str,
    prompt: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO human_tasks (id, run_id, case_id, node_id, label, prompt, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open')",
        params![id, run_id, case_id, node_id, label, prompt],
    )?;
    Ok(())
}

pub fn get_task(conn: &Connection, id: &str) -> Result<Option<TaskRow>> {
    conn.query_row(
        &format!("SELECT {TASK_COLS} FROM human_tasks WHERE id = ?1"),
        params![id],
        task_from_row,
    )
    .optional()
}

pub fn list_tasks(conn: &Connection, status: &str) -> Result<Vec<TaskRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {TASK_COLS} FROM human_tasks WHERE status = ?1 ORDER BY created_at"
    ))?;
    let rows = stmt.query_map(params![status], task_from_row)?;
    rows.collect()
}

pub fn open_task_for_case(conn: &Connection, case_id: &str) -> Result<Option<TaskRow>> {
    conn.query_row(
        &format!(
            "SELECT {TASK_COLS} FROM human_tasks
             WHERE case_id = ?1 AND status IN ('open', 'claimed')
             ORDER BY created_at LIMIT 1"
        ),
        params![case_id],
        task_from_row,
    )
    .optional()
}

// --- users / sessions ----------------------------------------------------------------

pub struct UserRow {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub password_hash: String,
}

const USER_COLS: &str = "id, username, display_name, role, password_hash";

fn user_from_row(r: &rusqlite::Row) -> rusqlite::Result<UserRow> {
    Ok(UserRow {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        role: r.get(3)?,
        password_hash: r.get(4)?,
    })
}

pub fn create_user(
    conn: &Connection,
    id: &str,
    username: &str,
    display_name: &str,
    role: &str,
    password_hash: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO users (id, username, display_name, role, password_hash)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, username, display_name, role, password_hash],
    )?;
    Ok(())
}

pub fn user_by_username(conn: &Connection, username: &str) -> Result<Option<UserRow>> {
    conn.query_row(
        &format!("SELECT {USER_COLS} FROM users WHERE username = ?1"),
        params![username],
        user_from_row,
    )
    .optional()
}

pub fn list_users(conn: &Connection) -> Result<Vec<UserRow>> {
    let mut stmt =
        conn.prepare(&format!("SELECT {USER_COLS} FROM users ORDER BY username"))?;
    let rows = stmt.query_map([], user_from_row)?;
    rows.collect()
}

pub fn user_count(conn: &Connection) -> Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
}

pub fn create_session(
    conn: &Connection,
    token_hash: &str,
    user_id: &str,
    expires_in_hours: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO sessions (token_hash, user_id, expires_at)
         VALUES (?1, ?2, datetime('now', ?3))",
        params![token_hash, user_id, format!("+{expires_in_hours} hours")],
    )?;
    Ok(())
}

/// The user for a live (unexpired) session token hash.
pub fn session_user(conn: &Connection, token_hash: &str) -> Result<Option<UserRow>> {
    conn.query_row(
        &format!(
            "SELECT {USER_COLS} FROM users u
             JOIN sessions s ON s.user_id = u.id
             WHERE s.token_hash = ?1 AND s.expires_at > datetime('now')"
        ),
        params![token_hash],
        user_from_row,
    )
    .optional()
}

pub fn delete_session(conn: &Connection, token_hash: &str) -> Result<()> {
    conn.execute("DELETE FROM sessions WHERE token_hash = ?1", params![token_hash])?;
    Ok(())
}

// --- documents -------------------------------------------------------------------------

pub struct DocumentRow {
    pub id: String,
    pub case_id: Option<String>,
    pub filename: String,
    pub mime: String,
    pub size: i64,
    pub created_at: String,
}

const DOC_COLS: &str = "id, case_id, filename, mime, size, created_at";

fn doc_from_row(r: &rusqlite::Row) -> rusqlite::Result<DocumentRow> {
    Ok(DocumentRow {
        id: r.get(0)?,
        case_id: r.get(1)?,
        filename: r.get(2)?,
        mime: r.get(3)?,
        size: r.get(4)?,
        created_at: r.get(5)?,
    })
}

pub fn create_document(
    conn: &Connection,
    id: &str,
    filename: &str,
    mime: &str,
    size: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO documents (id, filename, mime, size) VALUES (?1, ?2, ?3, ?4)",
        params![id, filename, mime, size],
    )?;
    Ok(())
}

/// Attach uploaded documents to the case they were submitted with. Only
/// unattached uploads can be claimed — an id already bound to another case
/// is ignored rather than stolen.
pub fn associate_documents(conn: &Connection, case_id: &str, ids: &[String]) -> Result<usize> {
    let mut attached = 0;
    for id in ids {
        attached += conn.execute(
            "UPDATE documents SET case_id = ?1 WHERE id = ?2 AND case_id IS NULL",
            params![case_id, id],
        )?;
    }
    Ok(attached)
}

pub fn get_document(conn: &Connection, id: &str) -> Result<Option<DocumentRow>> {
    conn.query_row(
        &format!("SELECT {DOC_COLS} FROM documents WHERE id = ?1"),
        params![id],
        doc_from_row,
    )
    .optional()
}

pub fn documents_for_case(conn: &Connection, case_id: &str) -> Result<Vec<DocumentRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {DOC_COLS} FROM documents WHERE case_id = ?1 ORDER BY created_at"
    ))?;
    let rows = stmt.query_map(params![case_id], doc_from_row)?;
    rows.collect()
}

// --- notifications -------------------------------------------------------------------

pub struct NotificationRow {
    pub id: String,
    pub case_id: String,
    pub contact: String,
    pub body: String,
    pub attempts: i64,
}

pub fn create_notification(
    conn: &Connection,
    id: &str,
    case_id: &str,
    contact: &str,
    body: &str,
    status: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO notifications (id, case_id, contact, body, status)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, case_id, contact, body, status],
    )?;
    Ok(())
}

pub fn due_notifications(conn: &Connection) -> Result<Vec<NotificationRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, case_id, contact, body, attempts FROM notifications
         WHERE status = 'pending' AND next_attempt_at <= datetime('now')
         ORDER BY created_at",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(NotificationRow {
            id: r.get(0)?,
            case_id: r.get(1)?,
            contact: r.get(2)?,
            body: r.get(3)?,
            attempts: r.get(4)?,
        })
    })?;
    rows.collect()
}

pub fn mark_notification_sent(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE notifications SET status = 'sent', sent_at = datetime('now'),
                attempts = attempts + 1 WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

/// Record a delivery failure: schedule the next attempt with exponential
/// backoff, or mark the notification failed once attempts are exhausted.
pub fn mark_notification_failed(
    conn: &Connection,
    id: &str,
    error: &str,
    max_attempts: i64,
) -> Result<()> {
    conn.execute(
        "UPDATE notifications SET
            attempts = attempts + 1,
            last_error = ?2,
            status = CASE WHEN attempts + 1 >= ?3 THEN 'failed' ELSE 'pending' END,
            next_attempt_at = datetime('now', '+' || (30 * (1 << attempts)) || ' seconds')
         WHERE id = ?1",
        params![id, error, max_attempts],
    )?;
    Ok(())
}

// --- timers ------------------------------------------------------------------------

pub struct TimerRow {
    pub id: String,
    pub run_id: String,
    pub case_id: String,
    pub node_id: String,
    pub seconds: f64,
}

pub fn create_timer(
    conn: &Connection,
    id: &str,
    run_id: &str,
    case_id: &str,
    node_id: &str,
    seconds: f64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO timers (id, run_id, case_id, node_id, seconds, due_at)
         VALUES (?1, ?2, ?3, ?4, ?5, datetime('now', ?6))",
        params![id, run_id, case_id, node_id, seconds, format!("+{seconds} seconds")],
    )?;
    Ok(())
}

pub fn due_timers(conn: &Connection) -> Result<Vec<TimerRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, run_id, case_id, node_id, seconds FROM timers
         WHERE fired = 0 AND due_at <= datetime('now') ORDER BY due_at",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(TimerRow {
            id: r.get(0)?,
            run_id: r.get(1)?,
            case_id: r.get(2)?,
            node_id: r.get(3)?,
            seconds: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// Mark a timer fired. Returns false when it already fired — the wake is not
/// applied twice.
pub fn mark_timer_fired(conn: &Connection, id: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE timers SET fired = 1 WHERE id = ?1 AND fired = 0",
        params![id],
    )?;
    Ok(n == 1)
}

/// Resolved tasks whose run is still suspended at that gate: the crash window
/// between a resolve's reserve and its final write. Newest per run wins; runs
/// with a newer open/claimed task are excluded (the flow moved on and gated
/// again).
pub fn orphaned_resolutions(conn: &Connection) -> Result<Vec<TaskRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {TASK_COLS} FROM human_tasks t
         WHERE t.status = 'resolved'
           AND t.decision IS NOT NULL
           AND EXISTS (
             SELECT 1 FROM runs r
             WHERE r.id = t.run_id AND r.status = 'awaiting'
               AND r.current_node = t.node_id
           )
           AND NOT EXISTS (
             SELECT 1 FROM human_tasks o
             WHERE o.run_id = t.run_id AND o.status IN ('open', 'claimed')
           )
         ORDER BY t.created_at DESC"
    ))?;
    let rows = stmt.query_map([], task_from_row)?;
    rows.collect()
}

/// Claim an open task. Returns false when it was not open (already claimed or
/// resolved) — the caller reports the conflict.
pub fn claim_task(conn: &Connection, id: &str, assignee: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE human_tasks SET status = 'claimed', assignee = ?2
         WHERE id = ?1 AND status = 'open'",
        params![id, assignee],
    )?;
    Ok(n == 1)
}

/// Mark a task resolved. Returns false when it was already resolved — the
/// resolve is not applied twice.
pub fn resolve_task(
    conn: &Connection,
    id: &str,
    decision: &str,
    resolved_by: Option<&str>,
) -> Result<bool> {
    let n = conn.execute(
        "UPDATE human_tasks SET status = 'resolved', decision = ?2, resolved_by = ?3,
                resolved_at = datetime('now')
         WHERE id = ?1 AND status IN ('open', 'claimed')",
        params![id, decision, resolved_by],
    )?;
    Ok(n == 1)
}
