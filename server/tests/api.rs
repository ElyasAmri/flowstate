//! The Phase-1 acceptance scenario (docs/phase1-runtime-design.md):
//! submit → agent verdict → human gate suspends → THE SERVER RESTARTS →
//! the task is still there → resolve via API → outcome issued → the audit
//! chain verifies. Uses the "static" simulation backend so the test is
//! hermetic; the openai backend shares every code path after the reply.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use flowstate_server::api::app as api_router;
use flowstate_server::effects::{Backend, BackendRegistry};
use flowstate_server::executor::Core;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::util::ServiceExt;

fn registry() -> BackendRegistry {
    let assessor = Backend {
        name: "assessor".to_string(),
        kind: "static".to_string(),
        base_url: None,
        model: None,
        api_key: None,
        api_key_env: None,
        max_tokens: None,
        timeout_secs: None,
        max_attempts: None,
        reply: Some("hmm\nVERDICT: ambiguous".to_string()),
    };
    [("assessor".to_string(), assessor)].into()
}

/// The gate flow from spec/vectors/06: door → agent → human gate → issue/reject.
fn gate_flow() -> Value {
    json!({
        "id": "gate",
        "title": "Gate",
        "nodes": [
            { "id": "n-door", "kind": "channel", "label": "Door", "channelId": "ch-app", "position": { "x": 0, "y": 0 } },
            { "id": "n-agent", "kind": "agent", "label": "Assess", "agentRef": "assessor", "prompt": "Assess {{proof}}", "position": { "x": 200, "y": 0 } },
            { "id": "n-gate", "kind": "channel", "label": "Bureaucrat desk", "channelId": "ch-desk", "description": "Review case for {{applicant}}", "position": { "x": 400, "y": 0 } },
            { "id": "n-issue", "kind": "action", "op": "log", "label": "Issue", "message": "issued", "position": { "x": 600, "y": -100 } },
            { "id": "n-reject", "kind": "action", "op": "log", "label": "Reject", "message": "rejected", "position": { "x": 600, "y": 100 } }
        ],
        "edges": [
            { "id": "e1", "from": "n-door", "to": "n-agent" },
            { "id": "e2", "from": "n-agent", "to": "n-gate", "set": [ { "var": "addr_verdict", "expr": "outcome.verdict" } ] },
            { "id": "e-app", "from": "n-gate", "to": "n-issue", "guard": "outcome.verdict == \"approve\"", "set": [ { "var": "outcome", "expr": "'issued'" } ] },
            { "id": "e-rej", "from": "n-gate", "to": "n-reject", "set": [ { "var": "outcome", "expr": "'rejected'" } ] }
        ]
    })
}

fn ui_channel(id: &str, title: &str) -> Value {
    json!({
        "id": id, "title": title, "direction": "both",
        "binding": { "kind": "ui" }, "accepts": [],
        "returns": [{ "name": "submit", "fields": [
            { "name": "applicant", "type": "string", "required": false },
            { "name": "proof", "type": "string", "required": false },
            { "name": "fine_id", "type": "string", "required": false }
        ] }]
    })
}

// Existing workflow scenarios wait for the initial worker segment. Receipt-only
// and restart-before-execution behavior are tested separately in intake.rs.
fn app(core: Arc<Core>) -> Router {
    let worker = Arc::downgrade(&core);
    tokio::spawn(async move {
        loop {
            let Some(core) = worker.upgrade() else { break };
            tokio::task::spawn_blocking(move || core.process_next_intake()).await.unwrap().unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });
    api_router(core)
}

/// Request helper; submissions wait for processing and return the case GET response.
async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let result = raw_call(app, method, uri, body).await;
    if result.0 != StatusCode::ACCEPTED { return result; }
    let path = format!("/api/cases/{}", result.1["referenceNo"].as_str().unwrap());
    for _ in 0..1000 {
        let current = raw_call(app, "GET", &path, None).await;
        if !matches!(current.1["runStatus"].as_str(), Some("queued" | "running")) { return current; }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("initial processing did not finish for {path}");
}

async fn raw_call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::String(
            String::from_utf8_lossy(&bytes).to_string(),
        ))
    };
    (status, parsed)
}

fn temp_db() -> String {
    std::env::temp_dir()
        .join(format!("flowstate-test-{}.db", uuid::Uuid::new_v4()))
        .to_string_lossy()
        .to_string()
}

fn cleanup(db: &str) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{db}{suffix}"));
    }
}

/// Publish the draft so citizens can submit against it (versioned lifecycle).
async fn publish(app: &Router, id: &str) {
    let (s, body) = call(app, "POST", &format!("/api/flows/{id}/publish"), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "publish {id}: {body}");
}

#[tokio::test]
async fn intake_rejects_invalid_fields_doors_and_attachments_before_creating_cases() {
    let db = temp_db();
    let uploads_dir = std::env::temp_dir().join(format!("fs-intake-{}", uuid::Uuid::new_v4()));
    let mut core = Core::open(&db, registry(), None).unwrap();
    core.uploads_dir = uploads_dir.clone();
    let doc = core.save_upload("proof.png", "image/png", b"test").unwrap();
    let api = app(Arc::new(core));
    let mut channel = ui_channel("ch-app", "App");
    channel["returns"] = json!([{ "name": "submit", "fields": [
        { "name": "applicant", "type": "string" },
        { "name": "credits", "type": "number" },
        { "name": "consent", "type": "boolean" },
        { "name": "on_date", "type": "date" },
        { "name": "proof", "type": "file" },
        { "name": "optional_count", "type": "number", "required": false }
    ] }]);
    call(&api, "PUT", "/api/channels/ch-app", Some(channel.clone())).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;
    let valid = json!({ "applicant": "Student", "credits": 0, "consent": false,
        "on_date": "2024-02-29", "proof": doc.id });
    let endpoint = "/api/flows/gate/doors/n-door/submit";
    for (field, value, code) in [
        ("applicant", json!("  "), "required"),
        ("applicant", json!(42), "expected_string"),
        ("credits", json!("0"), "expected_number"),
        ("consent", json!("false"), "expected_boolean"),
        ("on_date", json!("2026-02-29"), "invalid_date"),
        ("proof", json!("proof.png"), "invalid_file"),
        ("outcome", json!("issued"), "unknown_field"),
        ("optional_count", json!(""), "expected_number"),
    ] {
        let mut payload = valid.clone();
        payload[field] = value;
        let (status, error) = call(&api, "POST", endpoint,
            Some(json!({ "payload": payload, "attachments": [doc.id] }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {error}");
        assert_eq!(error["fieldErrors"][field], code);
    }
    let mut missing = valid.clone();
    missing.as_object_mut().unwrap().remove("consent");
    let (status, error) = call(&api, "POST", endpoint,
        Some(json!({ "payload": missing, "attachments": [doc.id] }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["fieldErrors"]["consent"], "required");
    for ids in [json!([]), json!([doc.id, doc.id]), json!([doc.id, "missing-upload"])] {
        let (status, _) = call(&api, "POST", endpoint,
            Some(json!({ "payload": valid, "attachments": ids }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for door in ["n-agent", "n-gate", "missing"] {
        let (status, _) = call(&api, "POST", &format!("/api/flows/gate/doors/{door}/submit"),
            Some(json!({ "payload": valid, "attachments": [doc.id] }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for (direction, binding) in [
        ("outbound", json!({ "kind": "ui" })),
        ("inbound", json!({ "kind": "service", "scope": "external" })),
    ] {
        let mut private_channel = channel.clone();
        private_channel["direction"] = json!(direction);
        private_channel["binding"] = binding;
        call(&api, "PUT", "/api/channels/ch-app", Some(private_channel)).await;
        let (status, _) = call(&api, "POST", endpoint,
            Some(json!({ "payload": valid, "attachments": [doc.id] }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let conn = rusqlite::Connection::open(&db).unwrap();
    let cases: i64 = conn.query_row("SELECT COUNT(*) FROM cases", [], |row| row.get(0)).unwrap();
    assert_eq!(cases, 0);
    call(&api, "PUT", "/api/channels/ch-app", Some(channel)).await;
    let (status, case) = call(&api, "POST", endpoint,
        Some(json!({ "payload": valid, "attachments": [doc.id] }))).await;
    assert_eq!(status, StatusCode::OK, "{case}");
    let (_, audit) = call(&api, "GET", &format!("/api/runs/{}/audit", case["runId"].as_str().unwrap()), None).await;
    assert_eq!(audit["events"][0]["detail"]["payload"]["consent"], false);
    assert_eq!(audit["events"][0]["detail"]["payload"]["credits"].as_f64(), Some(0.0));
    let (status, error) = call(&api, "POST", endpoint,
        Some(json!({ "payload": valid, "attachments": [doc.id] }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["fieldErrors"]["_attachments"], "invalid_attachments");
    drop(conn);
    drop(api);
    std::fs::remove_dir_all(uploads_dir).unwrap();
    cleanup(&db);
}

#[tokio::test]
async fn gate_survives_restart_and_resolves() {
    let db = temp_db();

    // --- boot 1: author the flow, submit a case, suspend at the gate --------
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core);

    let (s, _) = call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    publish(&api, "gate").await;

    let (s, case) = call(
        &api,
        "POST",
        "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Ahmad", "proof": "P.O. Box lease" } })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "submit failed: {case}");
    assert_eq!(case["status"], "awaiting_human");
    assert_eq!(case["pendingTask"]["nodeId"], "n-gate");
    assert_eq!(case["pendingTask"]["prompt"], "Review case for Ahmad");
    let reference = case["referenceNo"].as_str().unwrap().to_string();
    let task_id = case["pendingTask"]["id"].as_str().unwrap().to_string();
    let run_id = case["runId"].as_str().unwrap().to_string();
    assert!(reference.starts_with("FS-"), "reference: {reference}");

    // --- restart: drop everything in memory, reopen from the database -------
    drop(api);
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core);

    // The gate survived: the task is still open, with its prompt intact.
    let (s, tasks) = call(&api, "GET", "/api/tasks?status=open", None).await;
    assert_eq!(s, StatusCode::OK);
    let tasks = tasks.as_array().unwrap();
    assert_eq!(tasks.len(), 1, "expected the suspended task to survive");
    assert_eq!(tasks[0]["id"], task_id.as_str());
    assert_eq!(tasks[0]["caseReference"], reference.as_str());
    assert_eq!(tasks[0]["prompt"], "Review case for Ahmad");

    // Claim, then resolve with approve.
    let (s, _) = call(
        &api,
        "POST",
        &format!("/api/tasks/{task_id}/claim"),
        Some(json!({ "assignee": "reviewer-1" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, resolved) = call(
        &api,
        "POST",
        &format!("/api/tasks/{task_id}/resolve"),
        Some(json!({ "decision": "approve", "by": "reviewer-1" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "resolve failed: {resolved}");
    assert_eq!(resolved["status"], "done");
    assert_eq!(resolved["outcome"], "issued");

    // Double-resolve is refused.
    let (s, _) = call(
        &api,
        "POST",
        &format!("/api/tasks/{task_id}/resolve"),
        Some(json!({ "decision": "reject" })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // The case reads back complete, with the agent's text as the result.
    let (s, case) = call(&api, "GET", &format!("/api/cases/{reference}"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(case["status"], "done");
    assert_eq!(case["outcome"], "issued");
    assert_eq!(case["result"], "hmm\nVERDICT: ambiguous");
    assert!(case["pendingTask"].is_null());

    // The audit chain verifies across the restart, and the agent step carries
    // the exact prompt and raw reply.
    let (s, audit) = call(&api, "GET", &format!("/api/runs/{run_id}/audit"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(audit["chainValid"], true);
    let events = audit["events"].as_array().unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"case_submitted"));
    assert_eq!(kinds.last(), Some(&"run_finished"));
    assert!(kinds.contains(&"gate_opened"));
    assert!(kinds.contains(&"gate_resolved"));
    let agent_step = events
        .iter()
        .find(|e| e["detail"]["agent"].is_object())
        .expect("an agent step with captured call");
    assert_eq!(agent_step["detail"]["agent"]["prompt"], "Assess P.O. Box lease");
    assert_eq!(agent_step["detail"]["agent"]["reply"], "hmm\nVERDICT: ambiguous");
    assert_eq!(agent_step["detail"]["agent"]["backend"], "assessor");
    // The resolver's identity is in the trail.
    let resolved_event = events.iter().find(|e| e["kind"] == "gate_resolved").unwrap();
    assert_eq!(resolved_event["detail"]["resolvedBy"], "reviewer-1");

    cleanup(&db);
}

#[tokio::test]
async fn api_token_gates_the_api_but_not_healthz() {
    let db = temp_db();
    let core = Arc::new(Core::open(&db, registry(), Some("sekrit".to_string())).unwrap());
    let api = app(core);

    let (s, _) = call(&api, "GET", "/api/tasks", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(&api, "GET", "/healthz", None).await;
    assert_eq!(s, StatusCode::OK);

    let req = Request::builder()
        .method("GET")
        .uri("/api/tasks")
        .header("authorization", "Bearer sekrit")
        .body(Body::empty())
        .unwrap();
    let resp = api.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    cleanup(&db);
}

#[tokio::test]
async fn a_clean_case_runs_straight_through() {
    let db = temp_db();
    let mut reg = BackendRegistry::new();
    reg.insert(
        "assessor".to_string(),
        Backend {
            name: "assessor".to_string(),
            kind: "static".to_string(),
            base_url: None,
            model: None,
            api_key: None,
            api_key_env: None,
            max_tokens: None,
            timeout_secs: None,
            max_attempts: None,
            reply: Some("clear\nVERDICT: approve".to_string()),
        },
    );
    let core = Arc::new(Core::open(&db, reg, None).unwrap());
    let api = app(core);

    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;

    // The gate's approve guard reads outcome.verdict — on a straight-through
    // pass the gate still suspends (it has a guarded split); this asserts the
    // suspension is unconditional on the graph shape, not the verdict.
    let (s, case) = call(
        &api,
        "POST",
        "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Sara", "proof": "utility bill" } })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(case["status"], "awaiting_human");

    cleanup(&db);
}

/// A flow that parks at a 0-second timer between door and outcome.
fn timer_flow() -> Value {
    json!({
        "id": "timed",
        "title": "Timed",
        "nodes": [
            { "id": "n-door", "kind": "channel", "label": "Door", "channelId": "ch-app", "position": { "x": 0, "y": 0 } },
            { "id": "n-wait", "kind": "timer", "label": "Cooling-off", "waitSeconds": 0, "position": { "x": 200, "y": 0 } },
            { "id": "n-out", "kind": "action", "op": "log", "label": "Issue", "message": "issued", "position": { "x": 400, "y": 0 } }
        ],
        "edges": [
            { "id": "e1", "from": "n-door", "to": "n-wait" },
            { "id": "e2", "from": "n-wait", "to": "n-out", "set": [ { "var": "outcome", "expr": "'issued'" } ] }
        ]
    })
}

#[tokio::test]
async fn timer_parks_the_run_and_fires_after_a_restart() {
    let db = temp_db();

    // Boot 1: submit; the run parks at the timer (case stays "running").
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core);
    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    let (s, _) = call(&api, "PUT", "/api/flows/timed", Some(timer_flow())).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    publish(&api, "timed").await;
    let (s, case) = call(
        &api,
        "POST",
        "/api/flows/timed/doors/n-door/submit",
        Some(json!({ "payload": { "fine_id": "F-1" } })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "submit failed: {case}");
    assert_eq!(case["status"], "running", "parked run reads as processing");
    let reference = case["referenceNo"].as_str().unwrap().to_string();
    let run_id = case["runId"].as_str().unwrap().to_string();

    // Restart before the scheduler ever fired the timer.
    drop(api);
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core.clone());

    // The due timer survived; one sweep fires it, a second finds nothing.
    let fired = core.fire_due_timers().unwrap();
    assert_eq!(fired, 1, "the parked timer must fire after restart");
    assert_eq!(core.fire_due_timers().unwrap(), 0, "firing is idempotent");

    let (s, case) = call(&api, "GET", &format!("/api/cases/{reference}"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(case["status"], "done");
    assert_eq!(case["outcome"], "issued");

    // The audit records the park and the wake, and the chain still verifies.
    let (_, audit) = call(&api, "GET", &format!("/api/runs/{run_id}/audit"), None).await;
    assert_eq!(audit["chainValid"], true);
    let kinds: Vec<&str> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"timer_started"));
    assert!(kinds.contains(&"timer_fired"));
    assert_eq!(kinds.last(), Some(&"run_finished"));

    cleanup(&db);
}

#[tokio::test]
async fn an_interrupted_resolution_is_recovered_at_startup() {
    let db = temp_db();

    // Suspend a case at the gate.
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core);
    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;
    let (_, case) = call(
        &api,
        "POST",
        "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Noor", "proof": "lease" } })),
    )
    .await;
    assert_eq!(case["status"], "awaiting_human");
    let reference = case["referenceNo"].as_str().unwrap().to_string();
    let task_id = case["pendingTask"]["id"].as_str().unwrap().to_string();
    drop(api);

    // Simulate the crash window: the resolve's reserve committed (task marked
    // resolved) but the process died before applying it to the run.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let reserved =
            flowstate_server::store::resolve_task(&conn, &task_id, "approve", Some("rana"))
                .unwrap();
        assert!(reserved);
    }

    // Boot 2: recovery applies the orphaned decision.
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let recovered = core.recover().unwrap();
    assert_eq!(recovered, 1, "the orphaned resolution must be applied");
    assert_eq!(core.recover().unwrap(), 0, "recovery is idempotent");

    let api = app(core);
    let (_, case) = call(&api, "GET", &format!("/api/cases/{reference}"), None).await;
    assert_eq!(case["status"], "done");
    assert_eq!(case["outcome"], "issued");
    // The recovered decision is attributed in the audit trail.
    let run_id = case["runId"].as_str().unwrap();
    let (_, audit) = call(&api, "GET", &format!("/api/runs/{run_id}/audit"), None).await;
    assert_eq!(audit["chainValid"], true);
    let resolved = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "gate_resolved")
        .expect("gate_resolved event");
    assert_eq!(resolved["detail"]["resolvedBy"], "rana");

    cleanup(&db);
}

#[tokio::test]
async fn concurrent_submits_all_land() {
    let db = temp_db();
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core);
    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;

    let handles: Vec<_> = (0..8)
        .map(|i| {
            let api = api.clone();
            tokio::spawn(async move {
                let (s, case) = call(
                    &api,
                    "POST",
                    "/api/flows/gate/doors/n-door/submit",
                    Some(json!({ "payload": { "applicant": format!("Applicant {i}"), "proof": "lease" } })),
                )
                .await;
                assert_eq!(s, StatusCode::OK, "submit {i} failed: {case}");
                case["referenceNo"].as_str().unwrap().to_string()
            })
        })
        .collect();
    let mut references = Vec::new();
    for h in handles {
        references.push(h.await.unwrap());
    }
    references.sort();
    references.dedup();
    assert_eq!(references.len(), 8, "every submit got a distinct reference");

    let (_, tasks) = call(&api, "GET", "/api/tasks?status=open", None).await;
    assert_eq!(tasks.as_array().unwrap().len(), 8, "one open task per case");

    cleanup(&db);
}

#[tokio::test]
async fn replay_reproduces_a_run_and_catches_tampering() {
    let db = temp_db();
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core);
    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;

    // A full lifecycle: submit, approve at the gate.
    let (_, case) = call(
        &api,
        "POST",
        "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Ahmad", "proof": "P.O. Box lease" } })),
    )
    .await;
    let task_id = case["pendingTask"]["id"].as_str().unwrap().to_string();
    let run_id = case["runId"].as_str().unwrap().to_string();
    call(
        &api,
        "POST",
        &format!("/api/tasks/{task_id}/resolve"),
        Some(json!({ "decision": "approve", "by": "reviewer-1" })),
    )
    .await;

    // Replay reproduces the recorded run exactly.
    let (s, replay) = call(&api, "GET", &format!("/api/runs/{run_id}/replay"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(replay["matches"], true, "divergence: {}", replay["divergence"]);
    assert!(replay["recordedSteps"].as_u64().unwrap() > 0);
    assert_eq!(replay["recordedSteps"], replay["replayedSteps"]);

    // Editing the flow AFTER the run must not affect replay: the audit trail
    // pinned the definition as-run. Swap the gate guard so the current
    // definition would route approve -> reject.
    let mut edited = gate_flow();
    edited["edges"][2]["guard"] = json!("outcome.verdict == \"reject\"");
    let (s, _) = call(&api, "PUT", "/api/flows/gate", Some(edited)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    publish(&api, "gate").await; // v2 goes live; the recorded run stays v1
    let (_, replay) = call(&api, "GET", &format!("/api/runs/{run_id}/replay"), None).await;
    assert_eq!(replay["matches"], true, "replay must use the pinned flow");

    // Tamper with the recorded agent reply (semantic tampering, not just a
    // broken hash): replay re-derives the verdict from the tampered reply and
    // reports the divergence.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let detail: String = conn
            .query_row(
                "SELECT detail FROM run_events WHERE run_id = ?1 AND kind = 'step'
                 AND detail LIKE '%\"agent\"%'",
                [&run_id],
                |r| r.get(0),
            )
            .unwrap();
        let tampered = detail.replace("VERDICT: ambiguous", "VERDICT: sufficient");
        assert_ne!(detail, tampered, "tamper target must exist");
        conn.execute(
            "UPDATE run_events SET detail = ?1 WHERE run_id = ?2 AND kind = 'step'
             AND detail LIKE '%\"agent\"%'",
            rusqlite::params![tampered, run_id],
        )
        .unwrap();
    }
    let (_, replay) = call(&api, "GET", &format!("/api/runs/{run_id}/replay"), None).await;
    assert_eq!(replay["matches"], false, "tampered recording must diverge");
    assert!(replay["divergence"].is_string());
    // And the hash chain independently flags the rewrite.
    let (_, audit) = call(&api, "GET", &format!("/api/runs/{run_id}/audit"), None).await;
    assert_eq!(audit["chainValid"], false);

    cleanup(&db);
}

#[tokio::test]
async fn citizen_routes_are_public_and_doors_expose_field_schemas() {
    let db = temp_db();
    // Staff token configured: staff routes gated, citizen routes open.
    let core = Arc::new(Core::open(&db, registry(), Some("sekrit".to_string())).unwrap());
    let api = app(core);
    let auth_hdr = |method: &str, uri: &str, body: Option<Value>| {
        let mut b = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", "Bearer sekrit");
        let body = match body {
            Some(v) => {
                b = b.header("content-type", "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        b.body(body).unwrap()
    };

    // Author (staff) a flow whose door channel declares payload fields.
    let channel = json!({
        "id": "ch-app", "title": "Citizen app", "direction": "both",
        "binding": { "kind": "ui" }, "accepts": [],
        "returns": [ { "name": "submit_application", "fields": [
            { "name": "applicant_name", "type": "string", "description": "اسم مقدم الطلب" },
            { "name": "national_id", "type": "string" },
            { "name": "proof", "type": "string", "required": false, "default": "lease" }
        ] } ]
    });
    let r = api.clone().oneshot(auth_hdr("PUT", "/api/channels/ch-app", Some(channel))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(auth_hdr("PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk")))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(auth_hdr("PUT", "/api/flows/gate", Some(gate_flow()))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(auth_hdr("POST", "/api/flows/gate/publish", Some(json!({})))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Staff routes refuse anonymous callers…
    let (s, _) = call(&api, "GET", "/api/tasks", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(&api, "GET", "/api/flows", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // …while the citizen surface works without any token: door discovery…
    let (s, doors) = call(&api, "GET", "/api/doors", None).await;
    assert_eq!(s, StatusCode::OK);
    let doors = doors.as_array().unwrap();
    assert_eq!(doors.len(), 1, "one submittable door");
    assert_eq!(doors[0]["flowId"], "gate");
    assert_eq!(doors[0]["doorId"], "n-door");
    let fields = doors[0]["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 3);
    assert_eq!(fields[0]["name"], "applicant_name");
    assert_eq!(fields[0]["required"], true);
    assert_eq!(fields[2]["required"], false);
    assert_eq!(fields[2]["default"], "lease");

    // …submission…
    let (s, case) = call(
        &api,
        "POST",
        "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant_name": "Huda", "national_id": "12345678", "proof": "lease" } })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let reference = case["referenceNo"].as_str().unwrap().to_string();

    // …and status lookup by reference.
    let (s, tracked) = call(&api, "GET", &format!("/api/cases/{reference}"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(tracked["status"], "awaiting_human");

    // A resolve records the decision note in the audit trail.
    let task_id = tracked["pendingTask"]["id"].as_str().unwrap().to_string();
    let run_id = tracked["runId"].as_str().unwrap().to_string();
    let r = api
        .clone()
        .oneshot(auth_hdr(
            "POST",
            &format!("/api/tasks/{task_id}/resolve"),
            Some(json!({ "decision": "reject", "by": "huda-r", "note": "إثبات غير كافٍ" })),
        ))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let r = api
        .clone()
        .oneshot(auth_hdr("GET", &format!("/api/runs/{run_id}/audit"), None))
        .await
        .unwrap();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    let audit: Value = serde_json::from_slice(&bytes).unwrap();
    let resolved = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "gate_resolved")
        .unwrap();
    assert_eq!(resolved["detail"]["note"], "إثبات غير كافٍ");

    cleanup(&db);
}

/// Request with a specific bearer token.
fn with_token(method: &str, uri: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    let body = match body {
        Some(v) => {
            b = b.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    b.body(body).unwrap()
}

async fn json_of(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

#[tokio::test]
async fn rbac_roles_gate_actions_and_identity_is_attributed() {
    let db = temp_db();
    let core = Arc::new(Core::open(&db, registry(), Some("machinetok".to_string())).unwrap());
    core.create_user("pm", "Policy Maker", "policy_maker", "password123").unwrap();
    core.create_user("clerk", "Clerk One", "bureaucrat", "password123").unwrap();
    let api = app(core);

    // Login for both users; a bad password is refused.
    let r = api.clone().oneshot(with_token("POST", "/api/auth/login", "none",
        Some(json!({ "username": "pm", "password": "wrong" })))).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let r = api.clone().oneshot(with_token("POST", "/api/auth/login", "none",
        Some(json!({ "username": "pm", "password": "password123" })))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let pm_token = json_of(r).await["token"].as_str().unwrap().to_string();
    let r = api.clone().oneshot(with_token("POST", "/api/auth/login", "none",
        Some(json!({ "username": "clerk", "password": "password123" })))).await.unwrap();
    let clerk_token = json_of(r).await["token"].as_str().unwrap().to_string();

    // /me identifies the caller and role.
    let r = api.clone().oneshot(with_token("GET", "/api/auth/me", &clerk_token, None)).await.unwrap();
    let who = json_of(r).await;
    assert_eq!(who["user"]["role"], "bureaucrat");
    assert_eq!(who["user"]["displayName"], "Clerk One");

    // Authoring: the policy maker may write flows; the bureaucrat may not.
    let r = api.clone().oneshot(with_token("PUT", "/api/channels/ch-app", &pm_token,
        Some(ui_channel("ch-app", "App")))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(with_token("PUT", "/api/channels/ch-desk", &pm_token,
        Some(ui_channel("ch-desk", "Desk")))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(with_token("PUT", "/api/flows/gate", &pm_token,
        Some(gate_flow()))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(with_token("PUT", "/api/flows/gate", &clerk_token,
        Some(gate_flow()))).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = api.clone().oneshot(with_token("POST", "/api/flows/gate/publish", &clerk_token,
        Some(json!({})))).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = api.clone().oneshot(with_token("POST", "/api/flows/gate/publish", &pm_token,
        Some(json!({})))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // User management is admin-only.
    let r = api.clone().oneshot(with_token("GET", "/api/users", &pm_token, None)).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = api.clone().oneshot(with_token("GET", "/api/users", "machinetok", None)).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Anonymous staff access is refused outright (public citizen routes work).
    let (s, _) = call(&api, "GET", "/api/tasks", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, case) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Omar", "proof": "lease" } }))).await;
    assert_eq!(s, StatusCode::OK);
    let task_id = case["pendingTask"]["id"].as_str().unwrap().to_string();
    let run_id = case["runId"].as_str().unwrap().to_string();

    // Deciding is a bureaucrat action, not a policy-maker one.
    let r = api.clone().oneshot(with_token("POST", &format!("/api/tasks/{task_id}/claim"),
        &pm_token, Some(json!({})))).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    // The clerk's claim and decision are attributed to their real identity,
    // ignoring any client-supplied name.
    let r = api.clone().oneshot(with_token("POST", &format!("/api/tasks/{task_id}/claim"),
        &clerk_token, Some(json!({ "assignee": "Impostor" })))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(json_of(r).await["assignee"], "Clerk One");
    let r = api.clone().oneshot(with_token("POST", &format!("/api/tasks/{task_id}/resolve"),
        &clerk_token, Some(json!({ "decision": "approve", "by": "Impostor" })))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let r = api.clone().oneshot(with_token("GET", &format!("/api/runs/{run_id}/audit"),
        "machinetok", None)).await.unwrap();
    let audit = json_of(r).await;
    let resolved = audit["events"].as_array().unwrap().iter()
        .find(|e| e["kind"] == "gate_resolved").unwrap();
    assert_eq!(resolved["detail"]["resolvedBy"], "Clerk One");

    // Logout invalidates the session.
    let r = api.clone().oneshot(with_token("POST", "/api/auth/logout", &clerk_token,
        Some(json!({})))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(with_token("GET", "/api/auth/me", &clerk_token, None)).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

    cleanup(&db);
}

#[tokio::test]
async fn first_boot_creates_admin_with_a_generated_password() {
    let db = temp_db();
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let generated = core.ensure_admin(None).unwrap().expect("generated password");
    assert!(core.ensure_admin(None).unwrap().is_none(), "bootstrap is once");
    let api = app(core);
    let r = api.clone().oneshot(with_token("POST", "/api/auth/login", "none",
        Some(json!({ "username": "admin", "password": generated })))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(json_of(r).await["user"]["role"], "admin");
    // With users present, anonymous staff access is closed even without a
    // machine token.
    let (s, _) = call(&api, "GET", "/api/tasks", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    cleanup(&db);
}

#[tokio::test]
async fn running_cases_stay_pinned_to_their_published_version() {
    let db = temp_db();
    let core = Arc::new(Core::open(&db, registry(), None).unwrap());
    let api = app(core);
    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;

    // Before any publish: no doors, and submission is refused.
    let (s, _) = call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, doors) = call(&api, "GET", "/api/doors", None).await;
    assert_eq!(doors.as_array().unwrap().len(), 0, "drafts expose no doors");
    let (s, _) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": {} }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "unpublished flows cannot be run");

    // v1 goes live; case A starts on it and suspends at the gate.
    publish(&api, "gate").await;
    let (_, doors) = call(&api, "GET", "/api/doors", None).await;
    assert_eq!(doors.as_array().unwrap().len(), 1);
    let (_, case_a) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "A", "proof": "lease" } }))).await;
    let task_a = case_a["pendingTask"]["id"].as_str().unwrap().to_string();
    let ref_a = case_a["referenceNo"].as_str().unwrap().to_string();

    // The draft changes meaning: v2 swaps the approve branch's outcome.
    let mut v2 = gate_flow();
    v2["edges"][2]["set"] = json!([ { "var": "outcome", "expr": "'issued-v2'" } ]);
    call(&api, "PUT", "/api/flows/gate", Some(v2)).await;
    publish(&api, "gate").await;

    // Case B starts after v2 and follows the new semantics.
    let (_, case_b) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "B", "proof": "lease" } }))).await;
    let task_b = case_b["pendingTask"]["id"].as_str().unwrap().to_string();
    let (_, resolved_b) = call(&api, "POST", &format!("/api/tasks/{task_b}/resolve"),
        Some(json!({ "decision": "approve" }))).await;
    assert_eq!(resolved_b["outcome"], "issued-v2");

    // Case A, resolved AFTER v2 went live, still completes under v1.
    let (_, resolved_a) = call(&api, "POST", &format!("/api/tasks/{task_a}/resolve"),
        Some(json!({ "decision": "approve" }))).await;
    assert_eq!(resolved_a["outcome"], "issued", "case A must stay pinned to v1");
    let (_, tracked_a) = call(&api, "GET", &format!("/api/cases/{ref_a}"), None).await;
    assert_eq!(tracked_a["status"], "done");

    // The version history records both publishes.
    let (_, versions) = call(&api, "GET", "/api/flows/gate/versions", None).await;
    let versions = versions.as_array().unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["version"], 2);

    // Flow summaries expose publish state for the studio.
    let (_, flows) = call(&api, "GET", "/api/flows", None).await;
    let flows = flows.as_array().unwrap();
    assert_eq!(flows[0]["latestVersion"], 2);
    assert_eq!(flows[0]["draftDirty"], false);

    cleanup(&db);
}

/// Rows in the notifications table as (status, attempts, contact).
fn notification_rows(db: &str) -> Vec<(String, i64, String)> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare("SELECT status, attempts, contact FROM notifications ORDER BY created_at")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows
}

#[tokio::test]
async fn notifications_deliver_to_the_webhook_gateway() {
    // An in-process gateway that records what it receives.
    type Seen = Arc<tokio::sync::Mutex<Vec<(Option<String>, Value)>>>;
    let seen: Seen = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let gateway = Router::new()
        .route(
            "/hook",
            axum::routing::post(
                |axum::extract::State(seen): axum::extract::State<Seen>,
                 headers: axum::http::HeaderMap,
                 axum::Json(body): axum::Json<Value>| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    seen.lock().await.push((auth, body));
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway_addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, gateway).await.unwrap() });

    let db = temp_db();
    let mut core = Core::open(&db, registry(), None).unwrap();
    core.notify = Some(flowstate_server::notify::NotifyConfig {
        webhook_url: format!("http://{gateway_addr}/hook"),
        token: Some("gw-secret".to_string()),
    });
    let core = Arc::new(core);
    let api = app(core.clone());
    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;

    // With a contact: nothing is sent while the case is merely suspended.
    let (_, case) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Huda", "proof": "lease" },
                     "contact": "huda@example.qa" }))).await;
    assert_eq!(case["status"], "awaiting_human");
    assert!(notification_rows(&db).is_empty(), "no notification before resolution");

    // Resolution enqueues; the sweep delivers exactly once.
    let task_id = case["pendingTask"]["id"].as_str().unwrap().to_string();
    call(&api, "POST", &format!("/api/tasks/{task_id}/resolve"),
        Some(json!({ "decision": "approve" }))).await;
    let rows = notification_rows(&db);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "pending");
    let c = core.clone();
    let delivered = tokio::task::spawn_blocking(move || c.deliver_due_notifications())
        .await.unwrap().unwrap();
    assert_eq!(delivered, 1);
    let c = core.clone();
    let again = tokio::task::spawn_blocking(move || c.deliver_due_notifications())
        .await.unwrap().unwrap();
    assert_eq!(again, 0, "delivery is once");
    assert_eq!(notification_rows(&db)[0].0, "sent");

    // The gateway received the structured payload, authenticated.
    let seen = seen.lock().await;
    assert_eq!(seen.len(), 1);
    let (auth, body) = &seen[0];
    assert_eq!(auth.as_deref(), Some("Bearer gw-secret"));
    assert_eq!(body["reference"], case["referenceNo"]);
    assert_eq!(body["contact"], "huda@example.qa");
    assert_eq!(body["caseStatus"], "done");
    assert_eq!(body["outcome"], "issued");
    drop(seen);

    // Without a contact: no notification at all.
    let (_, case2) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Omar", "proof": "lease" } }))).await;
    let task2 = case2["pendingTask"]["id"].as_str().unwrap().to_string();
    call(&api, "POST", &format!("/api/tasks/{task2}/resolve"),
        Some(json!({ "decision": "reject" }))).await;
    assert_eq!(notification_rows(&db).len(), 1, "contactless cases notify nobody");

    cleanup(&db);
}

#[tokio::test]
async fn notification_failures_back_off_and_unconfigured_gateways_skip() {
    // Gateway that refuses connections (nothing listens on the port).
    let db = temp_db();
    let mut core = Core::open(&db, registry(), None).unwrap();
    core.notify = Some(flowstate_server::notify::NotifyConfig {
        webhook_url: "http://127.0.0.1:9/hook".to_string(),
        token: None,
    });
    let core = Arc::new(core);
    let api = app(core.clone());
    call(&api, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api, "gate").await;
    let (_, case) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "A", "proof": "x" },
                     "contact": "a@example.qa" }))).await;
    let task = case["pendingTask"]["id"].as_str().unwrap().to_string();
    call(&api, "POST", &format!("/api/tasks/{task}/resolve"),
        Some(json!({ "decision": "approve" }))).await;

    let c = core.clone();
    let delivered = tokio::task::spawn_blocking(move || c.deliver_due_notifications())
        .await.unwrap().unwrap();
    assert_eq!(delivered, 0);
    let rows = notification_rows(&db);
    assert_eq!(rows[0].0, "pending", "failed delivery stays pending for retry");
    assert_eq!(rows[0].1, 1, "one attempt recorded");
    // The next attempt is backed off into the future, so an immediate sweep
    // does not retry.
    let c = core.clone();
    let retried = tokio::task::spawn_blocking(move || c.deliver_due_notifications())
        .await.unwrap().unwrap();
    assert_eq!(retried, 0);
    assert_eq!(notification_rows(&db)[0].1, 1, "backoff prevents hot-looping");
    cleanup(&db);

    // No gateway configured at all: the row is recorded as skipped.
    let db2 = temp_db();
    let core2 = Arc::new(Core::open(&db2, registry(), None).unwrap());
    let api2 = app(core2);
    call(&api2, "PUT", "/api/channels/ch-app", Some(ui_channel("ch-app", "App"))).await;
    call(&api2, "PUT", "/api/channels/ch-desk", Some(ui_channel("ch-desk", "Desk"))).await;
    call(&api2, "PUT", "/api/flows/gate", Some(gate_flow())).await;
    publish(&api2, "gate").await;
    let (_, case) = call(&api2, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "B", "proof": "x" },
                     "contact": "b@example.qa" }))).await;
    let task = case["pendingTask"]["id"].as_str().unwrap().to_string();
    call(&api2, "POST", &format!("/api/tasks/{task}/resolve"),
        Some(json!({ "decision": "approve" }))).await;
    assert_eq!(notification_rows(&db2)[0].0, "skipped");
    cleanup(&db2);
}

#[tokio::test]
async fn documents_upload_attach_and_serve() {
    let db = temp_db();
    let uploads_dir = std::env::temp_dir().join(format!("fs-uploads-{}", uuid::Uuid::new_v4()));
    let mut core = Core::open(&db, registry(), Some("machinetok".to_string())).unwrap();
    core.uploads_dir = uploads_dir.clone();
    let core = Arc::new(core);
    let api = app(core);
    let tok = "machinetok";

    let r = api.clone().oneshot(with_token("PUT", "/api/channels/ch-app", tok,
        Some(ui_channel("ch-app", "App")))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(with_token("PUT", "/api/channels/ch-desk", tok,
        Some(ui_channel("ch-desk", "Desk")))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(with_token("PUT", "/api/flows/gate", tok,
        Some(gate_flow()))).await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let r = api.clone().oneshot(with_token("POST", "/api/flows/gate/publish", tok,
        Some(json!({})))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Upload is public (citizens have no accounts); a fake tiny PNG.
    let png: &[u8] = b"\x89PNG\r\n\x1a\nfakebytesforthetest";
    let req = Request::builder()
        .method("POST")
        .uri("/api/uploads?filename=lease-scan.png")
        .header("content-type", "image/png")
        .body(Body::from(png.to_vec()))
        .unwrap();
    let r = api.clone().oneshot(req).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let doc = json_of(r).await;
    let doc_id = doc["id"].as_str().unwrap().to_string();
    assert_eq!(doc["filename"], "lease-scan.png");
    assert_eq!(doc["mime"], "image/png");

    // Executables are refused.
    let req = Request::builder()
        .method("POST")
        .uri("/api/uploads?filename=evil.sh")
        .header("content-type", "application/x-sh")
        .body(Body::from("echo pwned"))
        .unwrap();
    let r = api.clone().oneshot(req).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // Submit with the attachment; it binds to the case.
    let (s, case) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "Ahmad", "proof": "lease-scan.png" },
                     "attachments": [doc_id] }))).await;
    assert_eq!(s, StatusCode::OK);
    let reference = case["referenceNo"].as_str().unwrap().to_string();

    // Staff list the case documents; anonymous callers cannot.
    let (s, _) = call(&api, "GET", &format!("/api/cases/{reference}/documents"), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let r = api.clone().oneshot(with_token("GET",
        &format!("/api/cases/{reference}/documents"), tok, None)).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let docs = json_of(r).await;
    assert_eq!(docs.as_array().unwrap().len(), 1);
    assert_eq!(docs[0]["filename"], "lease-scan.png");

    // A second submission cannot steal an already-attached document.
    let (s, error) = call(&api, "POST", "/api/flows/gate/doors/n-door/submit",
        Some(json!({ "payload": { "applicant": "X", "proof": "y" },
                     "attachments": [docs[0]["id"]] }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(error["fieldErrors"]["_attachments"], "invalid_attachments");

    // Serving: bearer header works, ?access_token= works (for <img>), and
    // anonymous is refused.
    let doc_id = docs[0]["id"].as_str().unwrap();
    let r = api.clone().oneshot(with_token("GET",
        &format!("/api/documents/{doc_id}"), tok, None)).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["content-type"], "image/png");
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], png);
    let r = api.clone().oneshot(Request::builder().method("GET")
        .uri(format!("/api/documents/{doc_id}?access_token={tok}"))
        .body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let r = api.clone().oneshot(Request::builder().method("GET")
        .uri(format!("/api/documents/{doc_id}"))
        .body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&uploads_dir);
    cleanup(&db);
}
