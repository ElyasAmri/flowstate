# maestro-tauri-connect

Vendored debug-only developer control for Flowstate through Maestro's `tauri`
tool. Release builds do not attach the bridge; no sibling Maestro checkout is
needed to build.

## Source provenance

Source: [ElyasAmri/maestro](https://github.com/ElyasAmri/maestro), revision
`e2f76cc8310a03dfa4446355a22b7e5ef2df0578` (crate version `0.1.0`).
The connector's `src/{lib.rs,discovery.rs,actions.rs,bridge.js}` is copied verbatim
from `crates/tauri-connect`. The sibling `../host` copies `shell.rs` and `tauri.rs`
verbatim. In `process.rs` only `std_command` and the process identity helpers
through `pid_start_time` are synced; the remaining process tree code stays at
`443739e1e` to avoid pulling in the engine's latency and transfer modules.
The minimal `lib.rs` uses a standard mutex for the test environment lock.

The connector uses the local `../host` path; host
workspace dependencies are replaced with explicit versions and required features.
Editor project overrides live in Flowstate's `src/commands/flows.rs`, not in
connector discovery.

## Launch and ownership

Install `maestro ext --install tauri` and enable `utilities.tauri.enabled` in
`.maestro/config.toml`. Launch both Maestro
and the debug app within the same Git repository's main worktree; subdirectories
count. The connector freezes its cwd at attachment. `FLOWSTATE_PROJECT_DIR` and
`MAESTRO_PROJECT_DIR` affect only the editor, not connector identity.

The app advertises availability without connecting. The first `tauri` tool call
claims it and opens the owner's `/ext` bridge, registering as `tauri` with a
claim nonce. Other Maestro processes report `in-use` until the owner stops.
Ownership survives session changes, socket disconnects, and app restarts; a
failed initial connection releases the provisional claim. Either process can
start first.

Linked worktrees, non-Git directories, and other repositories are unsupported.
There is no fallback server or port/token environment override. Rendezvous
records and the ownership lock live under the Git common directory's
`maestro-tauri/`; do not delete the lock while Maestro is running. Both processes
need access to that directory and the same local network namespace.

## Integration and actions

Call `maestro_tauri_connect::attach(app.handle().clone())` once during Tauri
setup. It is generic over the Tauri runtime.

- Backend: `list_windows`, `emit`, and `window` operations.
- Webview: `read`, `find`, `click`, `type`, `eval`, and `invoke`. For `eval`, an awaited expression returns its value; use an explicit
  `return` in a multi-statement async body.
- `batch` runs sub-actions in order and returns each result or error.

Actions target `label`, defaulting to `main`. Webview results use
`maestro://tauri-result`. Capabilities must allow frontend event emission
(`core:event:default`, included in `core:default`). A CSP forbidding eval blocks
the `eval` action. `withGlobalTauri` is not needed; the bridge uses
`window.__TAURI_INTERNALS__`.
