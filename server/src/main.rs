//! Service entry point. M1 exposes only a health check; the run/case/task API
//! lands with the persistence layer (see docs/phase1-runtime-design.md).

use axum::{routing::get, Router};

#[tokio::main]
async fn main() {
    let app = Router::new().route("/healthz", get(|| async { "ok" }));
    let addr =
        std::env::var("FLOWSTATE_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("cannot bind {addr}: {e}"));
    println!("flowstate-server listening on {addr}");
    axum::serve(listener, app).await.expect("server error");
}
