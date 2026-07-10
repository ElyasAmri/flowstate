//! Embed maestro control in a Tauri app.
//!
//! Call [`attach`] once in your Tauri `setup` and a running maestro can drive
//! this app's windows, DOM, and Rust backend through its `desktop` tool:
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
//! Direction of the link: the app is the WebSocket *client*. It discovers a
//! running maestro from `~/.maestro/servers/<port>.json`, dials that server's
//! `/ext` route, and registers as kind `"desktop"` -- exactly how the Chrome
//! extension attaches. There is no server hosted in the app, and nothing happens
//! until maestro issues a request frame. When no maestro is running the connector
//! simply retries quietly in the background, so `attach` is always safe to call.
//!
//! Reusable across apps: `attach` is generic over the Tauri `Runtime`, reads no
//! app-specific config, and depends only on `tauri` + a small WS client.

mod actions;
mod discovery;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tauri::{AppHandle, Listener, Runtime};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use actions::{
    backend_action, batch_action, is_webview_action, webview_action, Pending, RESULT_EVENT,
};
use discovery::{discover_all, forget, Server};

/// Must equal the harness `MAP_PROTOCOL_VERSION`; the server rejects a mismatch.
const PROTOCOL_VERSION: u32 = 1;

/// Reconnect backoff bounds for the dial loop.
const RECONNECT_BASE_MS: u64 = 1_000;
const RECONNECT_CAP_MS: u64 = 10_000;

/// Attach this Tauri app to a running maestro. Spawns a background task on the
/// app's async runtime that keeps a connection to maestro's `/ext` bridge and
/// answers its `desktop` tool requests. Returns immediately; safe to call once
/// during `setup`, whether or not a maestro is currently running.
pub fn attach<R: Runtime>(app: AppHandle<R>) {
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
                .unwrap_or("desktop action failed")
                .to_string();
            listener_pending.resolve(id, Err(msg));
        }
    });

    tauri::async_runtime::spawn(connect_loop(app, pending));
}

/// Dial maestro forever. Each pass tries every advertised server in turn and
/// stops at the first that accepts our registration; that session then runs
/// until the socket closes. When no advertised server accepts us (none running
/// yet, or only stale/foreign ones), back off with a capped exponential delay
/// before re-discovering. A real session resets the backoff so a restarted
/// engine is picked up promptly.
async fn connect_loop<R: Runtime>(app: AppHandle<R>, pending: Pending) {
    let mut backoff = RECONNECT_BASE_MS;
    loop {
        let mut attached = false;
        for server in discover_all() {
            let port = server.port;
            match connect_once(&app, &pending, server).await {
                // Registered, ran a session, then the socket closed: reconnect
                // promptly rather than walking the rest of the candidate list.
                Ok(true) => {
                    attached = true;
                    break;
                }
                // Connected but closed before registering: skip to the next
                // candidate. Ambiguous (could be a live server's transient
                // hiccup), so its lockfile is left alone.
                Ok(false) => {}
                // Dial failed/timed out, or the server said "unauthorized":
                // either way the lockfile no longer describes a listener we
                // can use (crashed owner, or the port was reused by something
                // else). Prune it so it is not retried on every future sweep --
                // otherwise dead entries accumulate under ~/.maestro/servers
                // forever and slow down every reconnect.
                Err(e) => {
                    log::debug!("maestro-connect: {e}");
                    forget(port);
                }
            }
        }
        if attached {
            backoff = RECONNECT_BASE_MS;
        } else {
            backoff = (backoff * 2).min(RECONNECT_CAP_MS);
        }
        tokio::time::sleep(std::time::Duration::from_millis(backoff)).await;
    }
}

/// One connection attempt against a specific `server`: dial, register, then pump
/// frames until the socket closes. Returns `Ok(true)` if we registered and ran
/// a session, `Ok(false)` if the socket closed before registering, and `Err`
/// with a reason if the dial failed or the server rejected us -- the caller uses
/// this to decide whether to try the next candidate.
async fn connect_once<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    server: Server,
) -> Result<bool, String> {
    let url = format!("ws://127.0.0.1:{}/ext", server.port);
    // Cap the dial so a stale lockfile whose port is now owned by an unrelated,
    // non-responsive service cannot stall the whole candidate sweep.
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
    let writer = tauri::async_runtime::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if write.send(Message::Text(frame.into())).await.is_err() {
                break;
            }
        }
    });

    // First frame: register as kind "desktop" with the discovered token.
    let register = json!({
        "t": "register",
        "kind": "desktop",
        "token": server.token,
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

    writer.abort();
    Ok(registered)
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

    log::debug!("maestro-connect: handling desktop request {req_id} ({action})");
    if action == "batch" {
        // A batch may mix webview and backend sub-actions, so it always runs on
        // the async path (the read loop keeps pumping while it is in flight).
        tauri::async_runtime::spawn(async move {
            let result = batch_action(&app, &pending, &req_id, &payload).await;
            send_response(&out, &req_id, result);
        });
    } else if is_webview_action(&action) {
        tauri::async_runtime::spawn(async move {
            let result = webview_action(&app, &pending, &req_id, &payload).await;
            send_response(&out, &req_id, result);
        });
    } else {
        let result = backend_action(&app, &action, &payload);
        send_response(&out, &req_id, result);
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
