//! Service entry point. Configuration comes from the environment:
//!
//!   FLOWSTATE_DB         SQLite database path        (default: flowstate.db)
//!   FLOWSTATE_BACKENDS   backends.json path          (default: backends.json, optional)
//!   FLOWSTATE_API_TOKEN  bearer token for /api       (unset: no auth — dev only)
//!   FLOWSTATE_LISTEN     listen address              (default: 127.0.0.1:8080)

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
        eprintln!("warning: FLOWSTATE_API_TOKEN unset; the API is unauthenticated (dev only)");
    }

    let core = Arc::new(
        Core::open(&db, backends, api_token)
            .unwrap_or_else(|e| panic!("opening store {db}: {e:?}")),
    );

    // Finish anything a previous process acknowledged but never applied.
    match core.recover() {
        Ok(0) => {}
        Ok(n) => println!("recovered {n} interrupted resolution(s)"),
        Err(e) => eprintln!("warning: startup recovery failed: {e:?}"),
    }

    // The timer scheduler: wake parked runs whose wait has elapsed.
    let scheduler = core.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let core = scheduler.clone();
            let fired = tokio::task::spawn_blocking(move || core.fire_due_timers()).await;
            if let Ok(Err(e)) = fired {
                eprintln!("warning: timer sweep failed: {e:?}");
            }
        }
    });

    let app = api::app(core);

    let addr =
        std::env::var("FLOWSTATE_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("cannot bind {addr}: {e}"));
    println!("flowstate-server listening on {addr} (db: {db})");
    axum::serve(listener, app).await.expect("server error");
}
