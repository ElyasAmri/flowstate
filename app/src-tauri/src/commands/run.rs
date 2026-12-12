//! Run-time side effects for the in-app flow runner.
//!
//! The interpreter that walks an authored flow lives in the frontend
//! (`app/src/lib/flow/run/`); it stays deterministic and testable by delegating
//! the only two impure node kinds to these commands: `run_shell` executes an
//! action node's command, and `run_agent` calls a configured agent backend. Both
//! run relative to the project dir so they see the same `.maestro/` config the
//! Compile step writes to.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Result of running a shell action: the process exit code and combined output.
#[derive(Serialize, Debug)]
pub struct ShellResult {
    pub exit: i32,
    pub text: String,
}

/// Shell actions execute arbitrary command strings with the app's full
/// privileges, and those strings interpolate flow variables seeded from
/// submitted payloads — so they are opt-in, for development only, until they
/// are replaced by typed connectors. The operator must set
/// `FLOWSTATE_ENABLE_SHELL=1` in the app's environment to enable them.
fn shell_enabled() -> bool {
    std::env::var("FLOWSTATE_ENABLE_SHELL").is_ok_and(|v| v == "1")
}

/// Run `command` in `dir` using the platform's native shell: PowerShell on
/// Windows (`-NoProfile -ExecutionPolicy Bypass`, mirroring the harness) and
/// `/bin/sh -c` on macOS/Linux. Synchronous: Tauri runs it off the UI thread.
/// Disabled unless `FLOWSTATE_ENABLE_SHELL=1` (see `shell_enabled`).
#[tauri::command]
pub fn run_shell(dir: String, command: String) -> Result<ShellResult, String> {
    if !shell_enabled() {
        return Err(
            "shell actions are disabled: this build only runs them when the app is \
             launched with FLOWSTATE_ENABLE_SHELL=1 (a development-only override; \
             shell nodes execute arbitrary commands with your full privileges)"
                .into(),
        );
    }
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &command,
        ]);
        c
    } else {
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", &command]);
        c
    };
    let output = cmd.current_dir(&dir).output().map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&output.stderr);
    if !err.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(err.trim());
    }
    Ok(ShellResult {
        exit: output.status.code().unwrap_or(-1),
        text,
    })
}

/// One backend entry from `.maestro/backends.json` (only the fields we need).
#[derive(Deserialize)]
struct BackendSpec {
    name: String,
    base_url: String,
    model: String,
    #[serde(default = "default_backend_kind")]
    kind: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
}

fn default_backend_kind() -> String {
    "openai".into()
}

impl BackendSpec {
    fn supported(&self) -> bool {
        matches!(self.kind.as_str(), "openai" | "openai-prompted")
    }
}

#[derive(Serialize)]
pub struct AgentBackend {
    name: String,
    model: String,
}

fn load_backends(dir: &str) -> Result<Vec<BackendSpec>, String> {
    let path = Path::new(dir).join(".maestro").join("backends.json");
    let raw =
        std::fs::read_to_string(&path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("parsing backends.json: {e}"))
}

/// List only chat-completions backends, never credentials or environment values.
#[tauri::command]
pub fn list_agent_backends(dir: String) -> Result<Vec<AgentBackend>, String> {
    Ok(load_backends(&dir)?
        .into_iter()
        .filter(BackendSpec::supported)
        .map(|b| AgentBackend {
            name: b.name,
            model: b.model,
        })
        .collect())
}

fn load_backend(dir: &str, name: &str) -> Result<BackendSpec, String> {
    let backend = load_backends(dir)?
        .into_iter()
        .find(|b| b.name == name)
        .ok_or_else(|| format!("no backend named {name:?} in backends.json"))?;
    if !backend.supported() {
        return Err(format!("backend {name:?} uses unsupported protocol {:?}; desktop runs require an OpenAI-compatible chat-completions backend", backend.kind));
    }
    Ok(backend)
}

/// Read a `KEY=value` from `<dir>/.env.local` (the harness's secret file). Used
/// as a fallback when the secret isn't already in the process environment.
fn read_env_local(dir: &str, key: &str) -> Option<String> {
    let raw = std::fs::read_to_string(Path::new(dir).join(".env.local")).ok()?;
    for line in raw.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix(key) {
            if let Some(val) = rest.strip_prefix('=') {
                return Some(val.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

/// Resolve a backend's API key: inline, else env var, else `.env.local`.
fn resolve_key(dir: &str, b: &BackendSpec) -> Result<String, String> {
    if let Some(k) = &b.api_key {
        return Ok(k.clone());
    }
    if let Some(env_name) = &b.api_key_env {
        if let Ok(k) = std::env::var(env_name) {
            return Ok(k);
        }
        if let Some(k) = read_env_local(dir, env_name) {
            return Ok(k);
        }
        return Err(format!("API key {env_name} not set (env or .env.local)"));
    }
    Err("backend has no api_key or api_key_env".into())
}

#[derive(Deserialize)]
struct ChatResp {
    choices: Vec<Choice>,
}
#[derive(Deserialize)]
struct Choice {
    message: ChatMsg,
}
#[derive(Deserialize)]
struct ChatMsg {
    content: Option<String>,
}

/// Run against the selected chat-completions backend; older callers default to Fanar.
#[tauri::command]
pub async fn run_agent(
    dir: String,
    prompt: String,
    image: Option<String>,
    backend: Option<String>,
) -> Result<String, String> {
    let backend = load_backend(&dir, backend.as_deref().unwrap_or("fanar"))?;
    let key = resolve_key(&dir, &backend)?;
    let url = format!(
        "{}/chat/completions",
        backend.base_url.trim_end_matches('/')
    );
    // Text-only stays a plain string content; an image promotes the message to
    // OpenAI multimodal parts so the vision model receives both prompt and image.
    let messages = match &image {
        Some(img) => {
            let data_url = if img.starts_with("data:") {
                img.clone()
            } else {
                format!("data:image/jpeg;base64,{img}")
            };
            serde_json::json!([{
                "role": "user",
                "content": [
                    { "type": "text", "text": prompt },
                    { "type": "image_url", "image_url": { "url": data_url } },
                ],
            }])
        }
        None => serde_json::json!([{ "role": "user", "content": prompt }]),
    };
    let body = serde_json::json!({
        "model": backend.model,
        "messages": messages,
        "max_tokens": 1024,
        "temperature": 0,
    });
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(&url)
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("backend {:?} request failed: {e}", backend.name))?;
    if !resp.status().is_success() {
        let code = resp.status();
        return Err(format!("backend {:?} returned {code}", backend.name));
    }
    let parsed: ChatResp = resp
        .json()
        .await
        .map_err(|e| format!("decoding backend {:?} response: {e}", backend.name))?;
    parsed
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .ok_or_else(|| format!("backend {:?} response had no content", backend.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BackendFixture(std::path::PathBuf);

    impl BackendFixture {
        fn new(backends: serde_json::Value) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "flowstate-backends-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(dir.join(".maestro")).unwrap();
            std::fs::write(dir.join(".maestro/backends.json"), backends.to_string()).unwrap();
            Self(dir)
        }

        fn dir(&self) -> String {
            self.0.display().to_string()
        }
    }

    impl Drop for BackendFixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn backend_catalog_filters_protocols_and_never_returns_secrets() {
        let fixture = BackendFixture::new(serde_json::json!([
            {"name":"fanar", "kind":"openai-prompted", "model":"one", "base_url":"https://example.com", "api_key":"secret"},
            {"name":"other", "model":"two", "base_url":"https://example.com", "api_key_env":"PRIVATE_KEY"},
            {"name":"claude", "kind":"anthropic", "model":"three", "base_url":"https://example.com"}
        ]));
        let listed = serde_json::to_value(list_agent_backends(fixture.dir()).unwrap()).unwrap();
        assert_eq!(
            listed,
            serde_json::json!([
                {"name":"fanar", "model":"one"}, {"name":"other", "model":"two"}
            ])
        );
        assert!(load_backend(&fixture.dir(), "other").is_ok());
        assert!(load_backend(&fixture.dir(), "missing")
            .err()
            .unwrap()
            .contains("no backend named"));
        assert!(load_backend(&fixture.dir(), "claude")
            .err()
            .unwrap()
            .contains("unsupported protocol"));
    }

    #[test]
    fn selected_backend_receives_its_model_prompt_and_key() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let fixture = BackendFixture::new(serde_json::json!([
            {"name":"selected", "model":"selected-model", "base_url":url, "api_key":"test-key"}
        ]));
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            loop {
                let mut buf = [0; 4096];
                let n = socket.read(&mut buf).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&buf[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
                    let size: usize = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .unwrap()
                        .parse()
                        .unwrap();
                    if request.len() >= end + 4 + size {
                        break;
                    }
                }
            }
            let body = r#"{"choices":[{"message":{"content":"selected reply"}}]}"#;
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            String::from_utf8(request).unwrap()
        });
        let reply = tauri::async_runtime::block_on(run_agent(
            fixture.dir(),
            "test prompt".into(),
            Some("selected".into()),
        ))
        .unwrap();
        assert_eq!(reply, "selected reply");
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /v1/chat/completions "));
        assert!(request
            .to_lowercase()
            .contains("authorization: bearer test-key"));
        let body: serde_json::Value =
            serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["model"], "selected-model");
        assert_eq!(body["messages"][0]["content"], "test prompt");
    }

    #[test]
    fn run_shell_is_disabled_by_default() {
        // The gate must fail closed: without the explicit env opt-in, no
        // command string may reach the shell.
        std::env::remove_var("FLOWSTATE_ENABLE_SHELL");
        let err = run_shell(".".into(), "echo pwned".into()).unwrap_err();
        assert!(
            err.contains("FLOWSTATE_ENABLE_SHELL"),
            "unexpected error: {err}"
        );
    }
}
