//! Action dispatch: turn a request `payload` from maestro into work against the
//! Tauri app and produce a JSON result (or an error string).
//!
//! Two tiers, matching the harness `tauri` tool:
//!   - backend: handled in-process via the AppHandle (list_windows, emit, window).
//!   - webview: JS is eval'd into the target window (read, find, click, type,
//!     eval, invoke); the result returns asynchronously via a Tauri event, so
//!     those go through [`webview_action`] which awaits the reply.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Runtime};
use tokio::sync::oneshot;

/// How long a webview action waits for its `maestro://tauri-result` event
/// before giving up. Kept under the harness-side 30s request timeout so the tool
/// surfaces our message rather than a generic bridge timeout.
const WEBVIEW_TIMEOUT: Duration = Duration::from_secs(25);

/// The Tauri event the injected bridge emits its result on.
pub const RESULT_EVENT: &str = "maestro://tauri-result";

/// One-shot sender that delivers a webview action's outcome back to the task
/// awaiting it.
type ResultTx = oneshot::Sender<Result<Value, String>>;

/// Outstanding webview requests keyed by req_id, each holding the oneshot that
/// the result-event listener fires. Cheap to clone (an `Arc`).
#[derive(Clone, Default)]
pub struct Pending(Arc<Mutex<HashMap<String, ResultTx>>>);

impl Pending {
    fn insert(&self, req_id: String, tx: ResultTx) {
        if let Ok(mut g) = self.0.lock() {
            g.insert(req_id, tx);
        }
    }

    fn take(&self, req_id: &str) -> Option<ResultTx> {
        self.0.lock().ok().and_then(|mut g| g.remove(req_id))
    }

    /// Fire the waiter for `req_id` (from the result-event listener). Unknown ids
    /// are dropped silently: the request may have already timed out.
    pub fn resolve(&self, req_id: &str, result: Result<Value, String>) {
        if let Some(tx) = self.take(req_id) {
            let _ = tx.send(result);
        }
    }
}

/// Where an action runs. The name is forwarded verbatim (a webview action
/// becomes bridge JS, a backend one is matched in [`backend_action`]); this
/// only decides the execution path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTier {
    /// `batch`: a list of sub-actions that may mix the other two tiers, so it
    /// always runs on the async path.
    Batch,
    /// Runs JS inside a webview and replies asynchronously.
    Webview,
    /// Runs synchronously against the `AppHandle` (unknown names land here
    /// and are rejected by [`backend_action`]).
    Backend,
}

impl ActionTier {
    pub fn of(action: &str) -> Self {
        match action {
            "batch" => ActionTier::Batch,
            "read" | "find" | "click" | "type" | "eval" | "invoke" => ActionTier::Webview,
            _ => ActionTier::Backend,
        }
    }
}

/// Run a backend-tier action synchronously against the AppHandle.
pub fn backend_action<R: Runtime>(
    app: &AppHandle<R>,
    action: &str,
    payload: &Value,
) -> Result<Value, String> {
    match action {
        "list_windows" => {
            let mut windows = Vec::new();
            for (label, w) in app.webview_windows() {
                let size = w.inner_size().ok();
                windows.push(json!({
                    "label": label,
                    "title": w.title().unwrap_or_default(),
                    "url": w.url().map(|u| u.to_string()).unwrap_or_default(),
                    "focused": w.is_focused().unwrap_or(false),
                    "visible": w.is_visible().unwrap_or(false),
                    "width": size.map(|s| s.width),
                    "height": size.map(|s| s.height),
                }));
            }
            Ok(json!({ "windows": windows }))
        }
        "emit" => {
            let event = payload
                .get("event")
                .and_then(|x| x.as_str())
                .ok_or("emit requires `event`")?;
            let data = payload.get("payload").cloned().unwrap_or(Value::Null);
            app.emit(event, data).map_err(|e| e.to_string())?;
            Ok(json!({ "emitted": true, "event": event }))
        }
        "window" => window_action(app, payload),
        other => Err(format!("unknown backend action: {other}")),
    }
}

fn window_action<R: Runtime>(app: &AppHandle<R>, payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(|x| x.as_str())
        .ok_or("window requires `op`")?;
    let label = target_label(payload);
    let w = app
        .get_webview_window(&label)
        .ok_or_else(|| format!("no window labeled {label}"))?;
    let to_err = |e: tauri::Error| e.to_string();
    match op {
        "focus" => w.set_focus().map_err(to_err)?,
        "show" => w.show().map_err(to_err)?,
        "hide" => w.hide().map_err(to_err)?,
        "close" => w.close().map_err(to_err)?,
        "minimize" => w.minimize().map_err(to_err)?,
        "maximize" => w.maximize().map_err(to_err)?,
        "unmaximize" => w.unmaximize().map_err(to_err)?,
        "set_size" => {
            let width = num(payload, "width").ok_or("set_size requires `width`")?;
            let height = num(payload, "height").ok_or("set_size requires `height`")?;
            w.set_size(LogicalSize::new(width, height))
                .map_err(to_err)?;
        }
        "set_position" => {
            let x = num(payload, "x").ok_or("set_position requires `x`")?;
            let y = num(payload, "y").ok_or("set_position requires `y`")?;
            w.set_position(LogicalPosition::new(x, y)).map_err(to_err)?;
        }
        other => return Err(format!("unknown window op: {other}")),
    }
    Ok(json!({ "ok": true, "op": op, "label": label }))
}

/// Run a single action payload, routing it to the right tier. Used directly for
/// one-off requests and per-entry by [`batch_action`]. A nested `batch` is
/// rejected rather than recursing.
async fn run_one<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    req_id: &str,
    payload: &Value,
) -> Result<Value, String> {
    let action = payload.get("action").and_then(|x| x.as_str()).unwrap_or("");
    match ActionTier::of(action) {
        ActionTier::Batch => Err("nested batch is not allowed".to_string()),
        ActionTier::Webview => webview_action(app, pending, req_id, payload).await,
        ActionTier::Backend => backend_action(app, action, payload),
    }
}

/// Run a `batch` action: execute each entry of `actions` in order and collect a
/// per-entry `{ ok, result | error }`, mirroring the browser tool's batch shape.
/// A failing entry is recorded and the batch continues, so the model sees the
/// outcome of every step. Sub-actions reuse the parent req_id with an index
/// suffix so their webview replies correlate. The whole batch shares the single
/// harness request, so keep batches short.
pub async fn batch_action<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    req_id: &str,
    payload: &Value,
) -> Result<Value, String> {
    let actions = payload
        .get("actions")
        .and_then(|x| x.as_array())
        .ok_or("batch requires `actions`")?;
    let mut results = Vec::with_capacity(actions.len());
    for (i, item) in actions.iter().enumerate() {
        let outcome = run_one(app, pending, &format!("{req_id}-{i}"), item).await;
        results.push(batch_entry(outcome));
    }
    Ok(json!({ "results": results }))
}

/// Shape one sub-action outcome into the `{ ok, result | error }` entry the
/// browser tool's batch also returns, so both tools report batches alike.
fn batch_entry(outcome: Result<Value, String>) -> Value {
    match outcome {
        Ok(value) => json!({ "ok": true, "result": value }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

/// Eval the bridge JS into the target window and await its result event.
pub async fn webview_action<R: Runtime>(
    app: &AppHandle<R>,
    pending: &Pending,
    req_id: &str,
    payload: &Value,
) -> Result<Value, String> {
    let label = target_label(payload);
    let window = app
        .get_webview_window(&label)
        .ok_or_else(|| format!("no window labeled {label}"))?;

    let (tx, rx) = oneshot::channel();
    pending.insert(req_id.to_string(), tx);

    if let Err(e) = window.eval(build_js(req_id, payload)) {
        // Drop the waiter we just registered; the bridge never ran.
        let _ = pending.take(req_id);
        return Err(format!("eval failed: {e}"));
    }

    match tokio::time::timeout(WEBVIEW_TIMEOUT, rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("tauri result channel closed".to_string()),
        Err(_) => {
            let _ = pending.take(req_id);
            Err("window did not respond in time".to_string())
        }
    }
}

/// The JS bridge, included verbatim. It is an `async (reqId, P) => { ... }`
/// arrow expression; [`build_js`] appends the call arguments so the whole thing
/// is an immediately-invoked expression that leaks nothing to global scope.
const BRIDGE_JS: &str = include_str!("bridge.js");

/// Build the eval script: the bridge arrow function invoked with the req_id and
/// payload (both JSON-encoded for safe injection). Keeping the values as call
/// arguments (rather than top-level `const`s) means repeated injections
/// never collide ("already declared"), which would otherwise break every action
/// after the first.
fn build_js(req_id: &str, payload: &Value) -> String {
    let req = serde_json::to_string(req_id).unwrap_or_else(|_| "\"\"".to_string());
    let pl = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    let mut s = String::with_capacity(BRIDGE_JS.len() + req.len() + pl.len() + 16);
    s.push('(');
    s.push_str(BRIDGE_JS.trim().trim_end_matches(';'));
    s.push_str(")(");
    s.push_str(&req);
    s.push_str(", ");
    s.push_str(&pl);
    s.push_str(");");
    s
}

/// Target window label for an action; defaults to "main".
fn target_label(payload: &Value) -> String {
    payload
        .get("label")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
        .to_string()
}

/// Read a numeric field as f64 (accepts JSON integers and floats).
fn num(payload: &Value, key: &str) -> Option<f64> {
    payload.get(key).and_then(|x| x.as_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_are_classified_by_tier() {
        for a in ["read", "find", "click", "type", "eval", "invoke"] {
            assert_eq!(ActionTier::of(a), ActionTier::Webview, "{a}");
        }
        assert_eq!(ActionTier::of("batch"), ActionTier::Batch);
        for a in ["list_windows", "emit", "window", "bogus"] {
            assert_eq!(ActionTier::of(a), ActionTier::Backend, "{a}");
        }
    }

    #[test]
    fn batch_entry_shapes_ok_and_error() {
        assert_eq!(
            batch_entry(Ok(json!({ "clicked": true }))),
            json!({ "ok": true, "result": { "clicked": true } })
        );
        assert_eq!(
            batch_entry(Err("no element".to_string())),
            json!({ "ok": false, "error": "no element" })
        );
    }

    #[test]
    fn build_js_injects_req_and_payload_safely() {
        let payload = json!({ "action": "read", "selector": "a\"b</script>" });
        let js = build_js("r-1", &payload);
        // The bridge arrow expression is wrapped in parens and invoked with the
        // args, so nothing is declared at global scope (repeated injection is
        // safe). The leading `(` opens the wrap; the arrow follows the file's
        // comment header.
        assert!(js.starts_with('('));
        assert!(js.contains("async (reqId, P) =>"));
        assert!(js
            .trim_end()
            .ends_with(")(\"r-1\", {\"action\":\"read\",\"selector\":\"a\\\"b</script>\"});"));
        // serde_json escapes the embedded quote so the script stays valid.
        assert!(js.contains("a\\\"b"));
        assert!(js.contains("window.__TAURI_INTERNALS__"));
        assert!(js.contains("\n})(\"r-1\""));
        assert!(js.contains(RESULT_EVENT));
    }

    #[test]
    fn target_label_defaults_to_main() {
        assert_eq!(target_label(&json!({})), "main");
        assert_eq!(target_label(&json!({ "label": "" })), "main");
        assert_eq!(target_label(&json!({ "label": "side" })), "side");
    }

    #[test]
    fn num_reads_ints_and_floats() {
        assert_eq!(num(&json!({ "w": 800 }), "w"), Some(800.0));
        assert_eq!(num(&json!({ "w": 1.5 }), "w"), Some(1.5));
        assert_eq!(num(&json!({}), "w"), None);
    }
}
