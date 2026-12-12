//! Embed maestro control in a Tauri app.
//!
//! Call [`attach`] once in your Tauri `setup` and a running maestro can drive
//! this app's windows, DOM, and Rust backend through its `tauri` tool:
//!
//! ```ignore
//! tauri::Builder::default()
//!     .setup(|app| {
//!         maestro_tauri_connect::attach(app.handle().clone());
//!         Ok(())
//!     })
//!     // ...
//! ```
//!
//! Direction of the link: the app is the WebSocket client. It advertises only
//! in its launch main Git worktree, then waits for a Maestro tool invocation
//! to claim that worktree. It dials only that live process owner's `/ext` route.
//! Linked worktrees and non-Git launch directories are unsupported.

mod actions;
mod discovery;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tauri::{AppHandle, Listener, Runtime};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use actions::{backend_action, batch_action, webview_action, ActionTier, Pending, RESULT_EVENT};
pub use discovery::project_dir;
use maestro_host::tauri::{AppLaunch, Request as Server};

/// Must equal the harness `MAP_PROTOCOL_VERSION`; the server rejects a mismatch.
const PROTOCOL_VERSION: u32 = 1;

/// Advertise this app in its frozen launch main worktree. The background task
/// waits for a lazy claim, then maintains only that owner's `/ext` connection.
/// Returns immediately; call once during `setup`.
pub fn attach<R: Runtime>(app: AppHandle<R>) {
    let cwd = match project_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            log::debug!("maestro-connect: {error}");
            return;
        }
    };
    let pending = Pending::default();

    // The injected bridge JS reports webview-action results by emitting this
    // event; correlate it back to the waiting request by req_id.
    let listener_pending = pending.clone();
    app.listen_any(RESULT_EVENT, move |event| {
        let Ok(v) = serde_json::from_str::<Value>(event.payload()) else {
            return;
        };
        let id = v.get("req_id").and_then(|x| x.as_str()).unwrap_or("");
        if id.is_empty() {
            return;
        }
        if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
            let value = v.get("value").cloned().unwrap_or(Value::Null);
            listener_pending.resolve(id, Ok(value));
        } else {
            let msg = v
                .get("value")
                .and_then(|x| x.as_str())
                .unwrap_or("tauri action failed")
                .to_string();
            listener_pending.resolve(id, Err(msg));
        }
    });

    tauri::async_runtime::spawn(async move {
        // Git discovery must not block the GUI or async runtime threads.
        let discovery =
            tauri::async_runtime::spawn_blocking(move || AppLaunch::from_launch_dir(&cwd)).await;
        let launch = match discovery {
            Ok(Ok(launch)) => launch,
            Ok(Err(error)) => {
                log::debug!("maestro-connect: {error}");
                return;
            }
            Err(error) => {
                log::debug!("maestro-connect: launch discovery task failed: {error}");
                return;
            }
        };
        connect_loop(app, pending, launch).await;
    });
}

/// Advertise availability but do not dial until a tool claims this worktree.
async fn connect_loop<R: Runtime>(app: AppHandle<R>, pending: Pending, launch: AppLaunch) {
    let _advertisement = match launch.advertise() {
        Ok(advertisement) => advertisement,
        Err(error) => {
            log::debug!("maestro-connect: {error}");
            return;
        }
    };
    let Some(tree) = launch.worktree() else {
        // Keep the diagnostic advertisement alive, but never dial an owner.
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if let Some(server) = tree.request() {
            let nonce = server.nonce.clone();
            // A failed provisional claim or dead owner also closes an existing
            // socket, preventing old connections from outliving ownership.
            let revoked = async {
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    if !tree.request().is_some_and(|request| request.nonce == nonce) {
                        break;
                    }
                }
            };
            tokio::select! {
                result = connect_once(&app, &pending, server) => {
                    if let Err(error) = result { log::debug!("maestro-connect: {error}"); }
                }
                _ = revoked => {}
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// One connection attempt against a specific `server`: dial, register, then pump
/// frames until the socket closes. Returns `Ok(true)` if we registered and ran
/// a session, `Ok(false)` if the socket closed before registering, and `Err`
/// with a reason if the dial failed or the owner rejected registration.
async fn connect_once<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    server: Server,
) -> Result<bool, String> {
    let url = format!("ws://127.0.0.1:{}/ext", server.port);
    // Bound a stalled owner's dial; retry only while its claim remains live.
    let connect = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio_tungstenite::connect_async(&url),
    );
    let (ws, _) = match connect.await {
        Ok(Ok(ws)) => ws,
        Ok(Err(e)) => return Err(format!("connect {url}: {e}")),
        Err(_) => return Err(format!("connect {url}: timed out")),
    };
    let (mut write, mut read) = ws.split();

    // All outbound frames (register, pong, responses) funnel through one channel
    // so the read loop and spawned action tasks never touch the sink directly.
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let writer = AbortWriter(tauri::async_runtime::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if write.send(Message::Text(frame.into())).await.is_err() {
                break;
            }
        }
    }));

    // Register with the owner's token and per-claim nonce.
    let register = json!({
        "t": "register",
        "kind": "tauri",
        "token": server.token,
        "claim": server.nonce,
        "protocol_version": PROTOCOL_VERSION,
    })
    .to_string();
    let _ = out_tx.send(register);

    let mut registered = false;
    while let Some(msg) = read.next().await {
        let Ok(msg) = msg else { break };
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            // tungstenite answers protocol ping/pong itself; ignore the rest.
            _ => continue,
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        match v.get("t").and_then(|x| x.as_str()).unwrap_or("") {
            "registered" => {
                registered = true;
                log::info!("maestro-connect: attached to {url}");
            }
            "error" => {
                let m = v.get("message").and_then(|x| x.as_str()).unwrap_or("error");
                return Err(format!("registration rejected: {m}"));
            }
            "ping" => {
                let _ = out_tx.send(json!({ "t": "pong" }).to_string());
            }
            "request" => {
                let req_id = v
                    .get("req_id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if req_id.is_empty() {
                    continue;
                }
                let payload = v.get("payload").cloned().unwrap_or_else(|| json!({}));
                dispatch(
                    app.clone(),
                    pending.clone(),
                    out_tx.clone(),
                    req_id,
                    payload,
                );
            }
            _ => {}
        }
    }

    drop(writer);
    Ok(registered)
}

struct AbortWriter(tauri::async_runtime::JoinHandle<()>);
impl Drop for AbortWriter {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Route one request to the right tier and send its `response` frame. Backend
/// actions resolve inline; webview actions spawn so the read loop keeps pumping
/// (and stays responsive to pings) while the eval round-trip is in flight.
fn dispatch<R: Runtime>(
    app: AppHandle<R>,
    pending: Pending,
    out: mpsc::UnboundedSender<String>,
    req_id: String,
    payload: Value,
) {
    let action = payload
        .get("action")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    log::debug!("maestro-connect: handling tauri request {req_id} ({action})");
    match ActionTier::of(&action) {
        // A batch may mix webview and backend sub-actions, so it always runs on
        // the async path (the read loop keeps pumping while it is in flight).
        ActionTier::Batch => {
            tauri::async_runtime::spawn(async move {
                let result = batch_action(&app, &pending, &req_id, &payload).await;
                send_response(&out, &req_id, result);
            });
        }
        ActionTier::Webview => {
            tauri::async_runtime::spawn(async move {
                let result = webview_action(&app, &pending, &req_id, &payload).await;
                send_response(&out, &req_id, result);
            });
        }
        ActionTier::Backend => {
            let result = backend_action(&app, &action, &payload);
            send_response(&out, &req_id, result);
        }
    }
}

/// Serialize and queue a `response` frame for `req_id`.
fn send_response(out: &mpsc::UnboundedSender<String>, req_id: &str, result: Result<Value, String>) {
    let frame = match result {
        Ok(value) => json!({ "t": "response", "req_id": req_id, "result": value }),
        Err(error) => json!({ "t": "response", "req_id": req_id, "error": error }),
    };
    let _ = out.send(frame.to_string());
}
