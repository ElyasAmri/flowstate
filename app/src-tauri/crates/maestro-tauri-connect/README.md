# maestro-tauri-connect

Embed in a [Tauri](https://tauri.app) app so a running [maestro](https://github.com/ElyasAmri/maestro)
can drive it -- windows, DOM, and Rust backend -- through maestro's `desktop`
tool.

## Vendored source

Based on `crates/tauri-connect` at Maestro commit
`fee00e6bee16d8bfc2c3a2811a0d2f97e14621ff` (crate version `0.1.0`).
Local patches share project resolution with Flowstate (`FLOWSTATE_PROJECT_DIR`,
then `MAESTRO_PROJECT_DIR`, then cwd), leave server-owned discovery files intact
on connection failures, abort the writer on rejection, test home precedence,
and use tokio-tungstenite 0.30.
Preserve these patches when refreshing from upstream.

## How it works

The app is the WebSocket **client**. On startup the connector:

1. Discovers a running maestro from `~/.config/maestro/servers/<port>.json`
   (overridden by `MAESTRO_HOME`, then `XDG_CONFIG_HOME/maestro`), or from the
   `MAESTRO_SERVER_PORT` + `MAESTRO_TOKEN` environment pair.
2. Dials that server's `/ext` route and registers as kind `"desktop"` -- exactly
   how the Chrome extension attaches.
3. Answers the request frames maestro's `desktop` tool sends.

Nothing happens until maestro issues a request, and when no maestro is running
the connector retries quietly in the background. There is no server hosted in
the app, so `attach` is always safe to call.

## Usage

Add the dependency (path, git, or a published version):

```toml
[dependencies]
maestro-tauri-connect = { path = "crates/maestro-tauri-connect" }
```

Call `attach` once in your Tauri `setup`:

```rust
tauri::Builder::default()
    .setup(|app| {
        maestro_tauri_connect::attach(app.handle().clone());
        Ok(())
    })
    // ...
```

That is the whole integration. `attach` is generic over the Tauri `Runtime`.
Flowstate uses the exported `project_dir` resolver for the editor and discovery.

## Actions

maestro's `desktop` tool exposes these verbs; the connector handles them in two
tiers.

**Backend tier** (the app's Rust process, via `AppHandle`):

- `list_windows` -- label, title, url, focused, visible, size of each webview window
- `emit` -- emit a Tauri event with a payload to the app
- `window` -- `focus`/`show`/`hide`/`close`/`minimize`/`maximize`/`unmaximize`/`set_size`/`set_position`

**Webview tier** (JS eval'd into the target window, result returned via a Tauri event):

- `read` -- innerText of a selector, or the body
- `find` -- elements matching a CSS selector and/or text
- `click`, `type` -- interact with elements
- `eval` -- evaluate a JavaScript expression and return its value
- `invoke` -- call a Tauri command in the app backend and return its result

Every action targets the window named by `label` (defaults to `"main"`).

## Requirements

- Install the desktop utility with `maestro ext --install desktop` and enable
  `utilities.desktop.enabled` in the project's `.maestro/config.json`.
- The app's capabilities must allow the frontend to emit events
  (`core:event:default`, included in `core:default`). The webview tier reports
  results by emitting `maestro://desktop-result`.
- A strict Content-Security-Policy that forbids `eval` will block the `eval`
  action (other actions are unaffected).
- The connector uses the stable `window.__TAURI_INTERNALS__`, so
  `withGlobalTauri` does **not** need to be enabled.
