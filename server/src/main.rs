//! Service entry point. Configuration comes from the environment:
//!
//!   FLOWSTATE_DB         SQLite database path        (default: flowstate.db)
//!   FLOWSTATE_BACKENDS   backends.json path          (default: backends.json, optional)
//!   FLOWSTATE_API_TOKEN  bearer token for staff /api (unset: no auth — dev only)
//!   FLOWSTATE_LISTEN     listen address              (default: 127.0.0.1:8080)
//!   FLOWSTATE_WEB_DIR    built web surfaces to serve (default: web/dist, optional)
//!   FLOWSTATE_NOTIFY_WEBHOOK  gateway URL POSTed when a case resolves (optional)
//!   FLOWSTATE_NOTIFY_TOKEN    bearer token for that gateway (optional)
//!   FLOWSTATE_INTAKE_LIMIT    queued + running initial submissions (default: 1000)

use flowstate_server::api;
use flowstate_server::effects::load_registry;
use flowstate_server::executor::Core;
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let db = std::env::var("FLOWSTATE_DB").unwrap_or_else(|_| "flowstate.db".to_string());
    let backends_path =
        std::env::var("FLOWSTATE_BACKENDS").unwrap_or_else(|_| "backends.json".to_string());
    let backends = match load_registry(&backends_path) {
        Ok(r) => {
            println!("loaded {} backend(s) from {backends_path}", r.len());
            r
        }
        Err(e) => {
            eprintln!("warning: no backend registry ({e}); agent nodes will fail");
            Default::default()
        }
    };
    let api_token = std::env::var("FLOWSTATE_API_TOKEN").ok();
    if api_token.is_none() {
        eprintln!(
            "note: FLOWSTATE_API_TOKEN unset; staff auth is by user account \
             (the API is only open while no accounts exist)"
        );
    }

    let mut core = Core::open(&db, backends, api_token)
        .unwrap_or_else(|e| panic!("opening store {db}: {e:?}"));
    if let Ok(limit) = std::env::var("FLOWSTATE_INTAKE_LIMIT") {
        core.intake_queue_limit = limit.parse::<u32>().ok().filter(|value| *value > 0)
            .expect("FLOWSTATE_INTAKE_LIMIT must be a positive integer");
    }
    if let Ok(dir) = std::env::var("FLOWSTATE_UPLOADS") {
        core.uploads_dir = dir.into();
    }
    if let Ok(url) = std::env::var("FLOWSTATE_NOTIFY_WEBHOOK") {
        core.notify = Some(flowstate_server::notify::NotifyConfig {
            webhook_url: url.clone(),
            token: std::env::var("FLOWSTATE_NOTIFY_TOKEN").ok(),
        });
        println!("citizen notifications -> {url}");
    } else {
        eprintln!("note: FLOWSTATE_NOTIFY_WEBHOOK unset; notifications recorded as skipped");
    }
    let core = Arc::new(core);

    // First boot: create the admin account (password from
    // FLOWSTATE_ADMIN_PASSWORD, else generated and printed exactly once).
    match core.ensure_admin(std::env::var("FLOWSTATE_ADMIN_PASSWORD").ok()) {
        Ok(Some(generated)) => {
            println!("created admin account — username: admin, password: {generated}");
            println!("(printed once; change it or set FLOWSTATE_ADMIN_PASSWORD next boot)");
        }
        Ok(None) => {}
        Err(e) => eprintln!("warning: admin bootstrap failed: {e:?}"),
    }

    // Finish anything a previous process acknowledged but never applied.
    match core.recover() {
        Ok(0) => {}
        Ok(n) => println!("recovered or flagged {n} interrupted work item(s)"),
        Err(e) => eprintln!("warning: startup recovery failed: {e:?}"),
    }

    // One independent intake worker bounds initial execution without blocking timers
    // or receipt creation. Run only one runtime process per SQLite database.
    let intake = core.clone();
    tokio::spawn(async move {
        loop {
            let core = intake.clone();
            match tokio::task::spawn_blocking(move || core.process_next_intake()).await {
                Ok(Ok(true)) => continue,
                Ok(Ok(false)) => {}
                Ok(Err(error)) => eprintln!("intake processing failed: {error:?}"),
                Err(error) => eprintln!("intake worker failed: {error}"),
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    });

    // The scheduler: wake parked runs whose wait has elapsed, and deliver
    // due citizen notifications (with backoff on gateway failures).
    let scheduler = core.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let core = scheduler.clone();
            let swept = tokio::task::spawn_blocking(move || {
                core.fire_due_timers()?;
                core.deliver_due_notifications()
            })
            .await;
            if let Ok(Err(e)) = swept {
                eprintln!("warning: scheduler sweep failed: {e:?}");
            }
        }
    });

    let mut app = api::app(core);

    // Serve the web surfaces (citizen page + inbox) when a build exists; the
    // server stays API-only otherwise.
    let web_dir =
        std::env::var("FLOWSTATE_WEB_DIR").unwrap_or_else(|_| "web/dist".to_string());
    if std::path::Path::new(&web_dir).join("index.html").exists() {
        let dir = std::path::PathBuf::from(&web_dir);
        app = app
            .route_service(
                "/inbox",
                tower_http::services::ServeFile::new(dir.join("inbox.html")),
            )
            .fallback_service(tower_http::services::ServeDir::new(&dir));
        println!("serving web surfaces from {web_dir} (citizen: /, inbox: /inbox)");
    } else {
        eprintln!("note: no web build at {web_dir}; running API-only");
    }

    let addr =
        std::env::var("FLOWSTATE_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("cannot bind {addr}: {e}"));
    println!("flowstate-server listening on {addr} (db: {db})");
    axum::serve(listener, app).await.expect("server error");
}
