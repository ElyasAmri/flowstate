# E2E tests

End-to-end test for the **flow editor**, driven through the *real* Tauri binary
via [`tauri-driver`] + WebdriverIO. This is the Tauri-official path: it exercises
the full native command surface (`project_dir`, `read_flow`, `write_flow`) with
no mocks — UI edit → write IPC → file on disk → re-read → UI reflects it.

`flow-editor.e2e.ts` is a standalone WebdriverIO script (no `@wdio/cli`): it
spawns `tauri-driver` itself and owns setup/teardown, which is the most robust
shape on Windows. It runs under [Bun]. The tests run serially — that is expected.

> **Platform:** Windows or Linux only. macOS WKWebView has no WebDriver.

## Dependency compatibility check

`npm run test:driver -w app` exercises WebdriverIO against a local mock WebDriver
server (session, title, teardown). It does not launch the desktop app.
The root override pins `@wdio/utils` to `@puppeteer/browsers` 3.2.3 to avoid
its older vulnerable ZIP/proxy dependency chain. Keep this check when updating
the override; remove it once WebdriverIO selects the fixed manager itself.

## Prereqs

WebdriverIO 10 requires Node.js 22.19.0 or later for installation and the
`test:driver` compatibility check. The native E2E script runs under Bun.

1. **tauri-driver** — `cargo install tauri-driver`. Resolved from
   `~/.cargo/bin` by default; override with `TAURI_DRIVER_PATH`.
2. **msedgedriver** (Windows) whose **major version matches** the installed
   WebView2 runtime. There is **no bundled default** — you must point
   `MSEDGEDRIVER_PATH` at the staged driver:

   ```pwsh
   $env:MSEDGEDRIVER_PATH = "C:\path\to\msedgedriver.exe"
   ```

   (On Linux use `WebKitWebDriver` + `xvfb` in CI; set `MSEDGEDRIVER_PATH` to it.)
3. **A built debug binary** of the app with demo fixtures enabled:

   ```pwsh
   $env:VITE_DEMO_MODE = "1"
   npm --prefix app run tauri build -- --debug --no-bundle
   ```

   Produces `app/src-tauri/target/debug/flowstate.exe` (named after the Cargo
   package). Override the path with `FLOWSTATE_APP_BINARY`.
4. **Bun** on `PATH` (the `test:e2e` script runs `bun tests/e2e/...`).

## Run

```pwsh
$env:MSEDGEDRIVER_PATH = "C:\path\to\msedgedriver.exe"   # staged driver
npm --prefix app run test:e2e
```

The test prints `[e2e] ...` progress and ends with
`[e2e] ALL E2E ASSERTIONS PASSED` on success (non-zero exit on any failure).

## What it asserts (disk-proof loop)

1. App shell renders; the **flow selector** is the default view (navigation is
   the in-app sidebar — there is no native menubar). Click the fixture's selector
   card (`[data-flow-id="residence-certificate-runnable"]`) to open it in the editor.
2. The fixture flow loads with **9 nodes / 11 transitions**
   (`[data-testid="flow-counts"]`).
3. The persisted fixture exists at
   `<sandbox>/.flowstate/flows/residence-certificate-runnable.json` and parses
   to 9 nodes (triggered via an inbound channel node, so there is no `startNodeId`).
4. Ctrl+S exports the fixture to
   `<sandbox>/.maestro/workflows/residence-certificate-runnable.yaml`; the returned
   artifact contains the expected flow and entry node, with no obsolete export directory.
5. Add a disconnected action node via the palette (`[data-flow-kind="action"]`)
   and observe **10 nodes**, a **Saved** indicator, and 10 nodes in the authored JSON.
6. The compile error banner reports an unreachable node. The last good exported
   YAML remains unchanged.
7. Undo returns the editor and authored JSON to 9 nodes, clears the compile error,
   and reproduces the good YAML.

This is automated native UI coverage of export paths and editor validation, not
proof of Maestro loader acceptance. The fixture's interpolated shell command is
rejected by Maestro; see demo.md section 4.5 for this and other validation gaps.
No provider calls are made.

## Env vars

| Var                    | Purpose                          | Default                                          |
| ---------------------- | -------------------------------- | ------------------------------------------------ |
| `MSEDGEDRIVER_PATH`    | Path to the native WebDriver     | *(none — required)*                              |
| `FLOWSTATE_APP_BINARY` | Path to the built debug binary   | `app/src-tauri/target/debug/flowstate(.exe)`     |
| `TAURI_DRIVER_PATH`    | Path to `tauri-driver`           | `~/.cargo/bin/tauri-driver(.exe)`                |
| `FLOWSTATE_PROJECT_DIR`| Sandbox dir for the flow library | `<repo>/.local/e2e-sandbox` (wiped each run)     |
| `WEBVIEW2_USER_DATA_FOLDER` | Isolated WebView2 browser profile | WebView2 default |

Use a fresh, explicit sandbox and WebView2 profile for isolated checks. The test
removes the sandbox at startup, so never point it at a user project. Port 4444
must be free; do not stop an unrelated process to claim it.

`FLOWSTATE_PROJECT_DIR` is the same env var the Rust backend reads
(`flows::project_dir`), so the app under test writes flows into the test sandbox.

[`tauri-driver`]: https://v2.tauri.app/develop/tests/webdriver/
[Bun]: https://bun.sh/
