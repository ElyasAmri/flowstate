//! Durable receipts and initial-worker boundaries; no background worker is
//! started by these tests unless explicitly invoked.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use flowstate_server::{api::app, effects::BackendRegistry, executor::Core};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use tower::util::ServiceExt;

fn setup(limit: u32) -> (PathBuf, Arc<Core>) {
    let dir = std::env::temp_dir().join(format!("flowstate-intake-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut core = Core::open(
        dir.join("db.sqlite").to_str().unwrap(),
        BackendRegistry::new(),
        None,
    )
    .unwrap();
    core.uploads_dir = dir.join("uploads");
    core.intake_queue_limit = limit;
    core.put_channel(
        &serde_json::from_value(json!({
            "id": "form", "title": "Form", "direction": "inbound", "binding": {"kind": "ui"},
            "returns": [{"name": "submit", "fields": [
                {"name": "name", "type": "string"},
                {"name": "scan", "type": "file", "required": false}
            ]}]
        }))
        .unwrap(),
    )
    .unwrap();
    core.put_flow(&serde_json::from_value(json!({
        "id": "service", "title": "Service", "nodes": [
            {"id": "door", "kind": "channel", "label": "Form", "channelId": "form"},
            {"id": "finish", "kind": "action", "label": "Finish", "op": "log", "message": "Hello {{name}}"}
        ], "edges": [{"id": "edge", "from": "door", "to": "finish"}]
    })).unwrap()).unwrap();
    core.publish("service", None).unwrap();
    (dir, Arc::new(core))
}

async fn submit(core: &Arc<Core>, key: &str, body: Value) -> (StatusCode, Value) {
    let response = app(core.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/flows/service/doors/door/submit")
                .header("content-type", "application/json")
                .header("Idempotency-Key", key)
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn body(name: &str) -> Value {
    json!({"payload": {"name": name}})
}
fn key() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn count_cases(dir: &std::path::Path) -> i64 {
    rusqlite::Connection::open(dir.join("db.sqlite"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM cases", [], |row| row.get(0))
        .unwrap()
}

#[tokio::test]
async fn acknowledged_intake_survives_restart_and_replays_the_original_receipt() {
    let (dir, core) = setup(10);
    let key = key();
    let (status, receipt) = submit(&core, &key, body("Student")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(receipt["status"], "queued");
    let reference = receipt["referenceNo"].as_str().unwrap();
    assert_eq!(core.case_by_reference(reference).unwrap().status, "queued");
    let audit =
        serde_json::to_value(core.audit(receipt["runId"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(audit["events"].as_array().unwrap().len(), 1);
    assert_eq!(audit["events"][0]["kind"], "case_submitted");
    drop(core);

    let core = Arc::new(
        Core::open(
            dir.join("db.sqlite").to_str().unwrap(),
            BackendRegistry::new(),
            None,
        )
        .unwrap(),
    );
    assert_eq!(core.recover().unwrap(), 0);
    assert_eq!(
        submit(&core, &key, body("Student")).await,
        (StatusCode::ACCEPTED, receipt.clone())
    );
    assert!(core.process_next_intake().unwrap());
    assert!(!core.process_next_intake().unwrap());
    assert_eq!(core.case_by_reference(reference).unwrap().status, "done");
    assert_eq!(
        submit(&core, &key, body("Student")).await,
        (StatusCode::ACCEPTED, receipt.clone())
    );
    let audit =
        serde_json::to_value(core.audit(receipt["runId"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(audit["chainValid"], true);
    assert_eq!(count_cases(&dir), 1);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn concurrent_retries_share_one_case_and_claim_attachments_once() {
    let (dir, core) = setup(10);
    let doc = core.save_upload("scan.png", "image/png", b"test").unwrap();
    let body = json!({"payload": {"name": "Student", "scan": doc.id}, "attachments": [doc.id]});
    let key = key();
    let mut tasks = Vec::new();
    for _ in 0..12 {
        let (core, key, body) = (core.clone(), key.clone(), body.clone());
        tasks.push(tokio::spawn(async move { submit(&core, &key, body).await }));
    }
    let mut receipts = Vec::new();
    for task in tasks {
        let (status, receipt) = task.await.unwrap();
        assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
        receipts.push(receipt);
    }
    assert!(receipts.iter().all(|receipt| receipt == &receipts[0]));
    assert_eq!(count_cases(&dir), 1);
    assert_eq!(
        core.case_documents(receipts[0]["referenceNo"].as_str().unwrap())
            .unwrap()
            .len(),
        1
    );
    let mut changed = body.clone();
    changed["payload"]["name"] = json!("Other");
    assert_eq!(submit(&core, &key, changed).await.0, StatusCode::CONFLICT);
    assert_eq!(
        submit(&core, &uuid::Uuid::new_v4().to_string(), body)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn queue_limit_rejects_new_work_but_not_retries() {
    let (dir, core) = setup(1);
    let first = key();
    let second = key();
    assert_eq!(
        submit(&core, &first, body("One")).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        submit(&core, &second, body("Two")).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        submit(&core, &first, body("One")).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(count_cases(&dir), 1);
    assert!(core.process_next_intake().unwrap());
    assert_eq!(
        submit(&core, &second, body("Two")).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(count_cases(&dir), 2);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn enqueue_failure_rolls_back_case_events_and_attachment_claims() {
    let (dir, core) = setup(10);
    let doc = core.save_upload("scan.png", "image/png", b"test").unwrap();
    let request = json!({"payload": {"name": "Student", "scan": doc.id}, "attachments": [doc.id]});
    let conn = rusqlite::Connection::open(dir.join("db.sqlite")).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_enqueue BEFORE INSERT ON intake_jobs BEGIN SELECT RAISE(ABORT, 'injected queue failure'); END;").unwrap();
    let key = key();
    assert_eq!(
        submit(&core, &key, request.clone()).await.0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(count_cases(&dir), 0);
    let events: i64 = conn
        .query_row("SELECT COUNT(*) FROM run_events", [], |row| row.get(0))
        .unwrap();
    assert_eq!(events, 0);
    conn.execute_batch("DROP TRIGGER fail_enqueue").unwrap();
    assert_eq!(submit(&core, &key, request).await.0, StatusCode::ACCEPTED);
    drop(conn);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn claimed_work_is_retained_for_review_after_restart_not_blindly_reexecuted() {
    let (dir, core) = setup(10);
    let key = key();
    let (_, receipt) = submit(&core, &key, body("Student")).await;
    let conn = rusqlite::Connection::open(dir.join("db.sqlite")).unwrap();
    // Fault injection: persisted state after a worker claimed the segment,
    // before any result was committed. External success is unknowable here.
    conn.execute_batch("BEGIN; UPDATE intake_jobs SET status = 'running', claimed_at = datetime('now'); UPDATE runs SET status = 'running'; UPDATE cases SET status = 'running'; COMMIT;").unwrap();
    drop(conn);
    drop(core);
    let core = Arc::new(
        Core::open(
            dir.join("db.sqlite").to_str().unwrap(),
            BackendRegistry::new(),
            None,
        )
        .unwrap(),
    );
    assert_eq!(core.recover().unwrap(), 1);
    assert_eq!(core.recover().unwrap(), 0);
    assert!(!core.process_next_intake().unwrap());
    let case = core
        .case_by_reference(receipt["referenceNo"].as_str().unwrap())
        .unwrap();
    assert_eq!(case.status, "failed");
    assert!(case.error.unwrap().contains("staff review"));
    assert_eq!(
        submit(&core, &key, body("Student")).await,
        (StatusCode::ACCEPTED, receipt)
    );
    assert_eq!(count_cases(&dir), 1);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn concurrent_workers_cannot_claim_the_same_initial_segment() {
    let (dir, core) = setup(10);
    submit(&core, &key(), body("Student")).await;
    let a = core.clone();
    let b = core.clone();
    let (a, b) = tokio::join!(
        tokio::task::spawn_blocking(move || a.process_next_intake()),
        tokio::task::spawn_blocking(move || b.process_next_intake()),
    );
    assert_ne!(a.unwrap().unwrap(), b.unwrap().unwrap());
    assert!(!core.process_next_intake().unwrap());
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn runtime_worker_processes_persisted_intake_after_startup() {
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let (dir, core) = setup(10);
    let key = key();
    let payload = serde_json::from_value(json!({"name": "Student"})).unwrap();
    let receipt = core
        .submit("service", "door", payload, None, &[], Some(&key))
        .unwrap();
    drop(core);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut server = Server(
        std::process::Command::new(env!("CARGO_BIN_EXE_flowstate-server"))
            .env("FLOWSTATE_LISTEN", address.to_string())
            .env("FLOWSTATE_DB", dir.join("db.sqlite"))
            .env("FLOWSTATE_UPLOADS", dir.join("uploads"))
            .env("FLOWSTATE_BACKENDS", dir.join("no-backends.json"))
            .env("FLOWSTATE_WEB_DIR", dir.join("no-web"))
            .env("FLOWSTATE_API_TOKEN", "local-worker-test-token")
            .env("FLOWSTATE_ADMIN_PASSWORD", "local-worker-test-password")
            .env("FLOWSTATE_INTAKE_LIMIT", "10")
            .env_remove("FLOWSTATE_NOTIFY_WEBHOOK")
            .env_remove("FLOWSTATE_NOTIFY_TOKEN")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_millis(500))
        .build()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        assert!(
            server.0.try_wait().unwrap().is_none(),
            "runtime exited before processing intake"
        );
        if let Ok(response) = client
            .get(format!(
                "http://{address}/api/cases/{}",
                receipt.reference_no
            ))
            .send()
        {
            let case: Value = response.json().unwrap();
            if case["status"] == "done" {
                break;
            }
            assert_ne!(case["status"], "failed", "{case}");
        }
        assert!(
            std::time::Instant::now() < deadline,
            "runtime did not process queued intake"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let response = client
        .post(format!(
            "http://{address}/api/flows/service/doors/door/submit"
        ))
        .header("Idempotency-Key", key)
        .json(&body("Student"))
        .send()
        .unwrap();
    assert_eq!(response.status().as_u16(), 202);
    assert_eq!(
        response.json::<Value>().unwrap(),
        serde_json::to_value(receipt).unwrap()
    );
    drop(server);
    assert_eq!(count_cases(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn unavailable_backend_fails_the_case_without_losing_its_receipt() {
    let (dir, core) = setup(10);
    let mut flow = core.get_flow("service").unwrap();
    flow.nodes[1].kind = "agent".into();
    flow.nodes[1].agent_ref = Some("unavailable".into());
    core.put_flow(&flow).unwrap();
    core.publish("service", None).unwrap();
    let key = key();
    let (status, receipt) = submit(&core, &key, body("Student")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(core.process_next_intake().unwrap());
    let case = core
        .case_by_reference(receipt["referenceNo"].as_str().unwrap())
        .unwrap();
    assert_eq!(case.status, "failed");
    assert!(case.error.unwrap().contains("no backend named"));
    assert_eq!(submit(&core, &key, body("Student")).await.1, receipt);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_broken_job_is_retained_as_failed_without_starving_the_queue() {
    let (dir, core) = setup(10);
    let (_, first) = submit(&core, &key(), body("One")).await;
    let (_, second) = submit(&core, &key(), body("Two")).await;
    let conn = rusqlite::Connection::open(dir.join("db.sqlite")).unwrap();
    conn.execute(
        "UPDATE intake_jobs SET context = 'invalid JSON' WHERE run_id = ?1",
        [first["runId"].as_str().unwrap()],
    )
    .unwrap();
    assert!(core.process_next_intake().is_err());
    assert_eq!(
        core.case_by_reference(first["referenceNo"].as_str().unwrap())
            .unwrap()
            .status,
        "failed"
    );
    assert!(core.process_next_intake().unwrap());
    assert_eq!(
        core.case_by_reference(second["referenceNo"].as_str().unwrap())
            .unwrap()
            .status,
        "done"
    );
    drop(conn);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn invalid_keys_do_not_create_cases() {
    let (dir, core) = setup(10);
    for key in [
        "short".to_string(),
        "x".repeat(129),
        "key with spaces is invalid".to_string(),
    ] {
        assert_eq!(
            submit(&core, &key, body("Student")).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(count_cases(&dir), 0);
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}
