//! Production side effects for the runtime service.
//!
//! Agent contract v2 (first slice): the node's `agentRef` selects a named
//! backend from the registry — no hardcoded model. Every call is captured
//! (backend, model, exact prompt, raw reply) so the executor can write it
//! into the audit trail. Shell actions are refused: the runtime service gets
//! typed connectors, not arbitrary command strings (see ROADMAP Phase 3).

use crate::engine::Effects;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// One backend entry, same shape as the desktop app's `.maestro/backends.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Backend {
    pub name: String,
    /// "openai" (chat-completions contract; Fanar, vLLM, any compatible
    /// server) or "static" (a fixed reply — the simulation backend used by
    /// dry-runs and tests; never call it production).
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Total attempts for transient failures (timeout/connect/429/5xx).
    #[serde(default)]
    pub max_attempts: Option<u32>,
    /// kind = "static": the canned reply text.
    #[serde(default)]
    pub reply: Option<String>,
}

fn default_kind() -> String {
    "openai".to_string()
}

pub type BackendRegistry = BTreeMap<String, Backend>;

/// Load a registry from a JSON array file (the backends.json shape).
pub fn load_registry(path: &str) -> Result<BackendRegistry, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("reading {path}: {e}"))?;
    let list: Vec<Backend> =
        serde_json::from_str(&raw).map_err(|e| format!("parsing {path}: {e}"))?;
    Ok(list.into_iter().map(|b| (b.name.clone(), b)).collect())
}

/// A captured agent call, for the audit trail.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCall {
    pub backend: String,
    pub model: Option<String>,
    pub prompt: String,
    pub reply: String,
}

/// Effects wired to the backend registry. Owns the audit capture for one run
/// segment; the executor drains `calls` after the engine returns.
pub struct ServerEffects<'a> {
    pub backends: &'a BackendRegistry,
    pub calls: Vec<AgentCall>,
}

impl<'a> ServerEffects<'a> {
    pub fn new(backends: &'a BackendRegistry) -> Self {
        ServerEffects {
            backends,
            calls: Vec::new(),
        }
    }

    /// Configuration checks only; no request or workflow execution is performed.
    pub fn validate_agent_backend(&self, agent_ref: Option<&str>) -> Result<(), String> {
        let backend = self.select(agent_ref)?;
        match backend.kind.as_str() {
            "static" if backend.reply.is_some() => Ok(()),
            "static" => Err(format!("static backend {:?} has no reply", backend.name)),
            "openai" => {
                if backend.base_url.as_deref().is_none_or(str::is_empty)
                    || backend.model.as_deref().is_none_or(str::is_empty) {
                    return Err(format!("backend {:?} requires base_url and model", backend.name));
                }
                resolve_key(backend).map(|_| ())
            }
            kind => Err(format!("backend {:?}: unknown kind {kind:?}", backend.name)),
        }
    }

    /// `agentRef` names the backend; with no ref, a backend named "default";
    /// with a single registered backend, that one.
    fn select(&self, agent_ref: Option<&str>) -> Result<&Backend, String> {
        if let Some(name) = agent_ref {
            return self
                .backends
                .get(name)
                .ok_or_else(|| format!("no backend named {name:?} in the registry"));
        }
        if let Some(b) = self.backends.get("default") {
            return Ok(b);
        }
        if self.backends.len() == 1 {
            return Ok(self.backends.values().next().unwrap());
        }
        Err("agent node has no agentRef and the registry has no \"default\" backend".to_string())
    }
}

impl Effects for ServerEffects<'_> {
    fn run_shell(&mut self, _command: &str) -> Result<(i64, String), String> {
        Err(
            "shell actions are not available in the runtime service; \
             they are replaced by typed connectors (ROADMAP Phase 3)"
                .to_string(),
        )
    }

    fn run_agent(&mut self, prompt: &str, agent_ref: Option<&str>) -> Result<String, String> {
        let backend = self.select(agent_ref)?;
        let reply = match backend.kind.as_str() {
            "static" => backend
                .reply
                .clone()
                .ok_or_else(|| format!("static backend {:?} has no reply", backend.name))?,
            "openai" => chat_completion(backend, prompt)?,
            other => return Err(format!("backend {:?}: unknown kind {other:?}", backend.name)),
        };
        self.calls.push(AgentCall {
            backend: backend.name.clone(),
            model: backend.model.clone(),
            prompt: prompt.to_string(),
            reply: reply.clone(),
        });
        Ok(reply)
    }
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

/// A call failure, classified for retry: transient failures (timeout,
/// connect, 429, 5xx) are retried with exponential backoff; permanent ones
/// (4xx, malformed response) fail the call immediately.
enum CallError {
    Transient(String),
    Permanent(String),
}

/// Run `f` up to `max_attempts` times, sleeping `base_delay * 2^n` between
/// transient failures.
fn retry_transient<T>(
    max_attempts: u32,
    base_delay: Duration,
    mut f: impl FnMut() -> Result<T, CallError>,
) -> Result<T, String> {
    let mut attempt = 0u32;
    loop {
        match f() {
            Ok(v) => return Ok(v),
            Err(CallError::Permanent(e)) => return Err(e),
            Err(CallError::Transient(e)) => {
                attempt += 1;
                if attempt >= max_attempts.max(1) {
                    return Err(format!("{e} (after {attempt} attempts)"));
                }
                std::thread::sleep(base_delay * 2u32.pow(attempt - 1));
            }
        }
    }
}

/// One OpenAI-compatible chat-completions call: hard timeout so a hung
/// backend can never hang a run, bounded retries for transient failures.
fn chat_completion(backend: &Backend, prompt: &str) -> Result<String, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(backend.timeout_secs.unwrap_or(60)))
        .build()
        .map_err(|e| format!("building http client: {e}"))?;
    retry_transient(
        backend.max_attempts.unwrap_or(3),
        Duration::from_millis(500),
        || chat_completion_once(&client, backend, prompt),
    )
}

fn chat_completion_once(
    client: &reqwest::blocking::Client,
    backend: &Backend,
    prompt: &str,
) -> Result<String, CallError> {
    let base = backend
        .base_url
        .as_deref()
        .ok_or_else(|| CallError::Permanent(format!("backend {:?} has no base_url", backend.name)))?;
    let model = backend
        .model
        .as_deref()
        .ok_or_else(|| CallError::Permanent(format!("backend {:?} has no model", backend.name)))?;
    let key = resolve_key(backend).map_err(CallError::Permanent)?;
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": model,
        "messages": [{ "role": "user", "content": prompt }],
        "max_tokens": backend.max_tokens.unwrap_or(1024),
        "temperature": 0,
    });
    let resp = client.post(&url).bearer_auth(key).json(&body).send().map_err(|e| {
        // Network-level failures are worth retrying; builder misuse is not.
        let msg = format!("backend {:?} request failed: {e}", backend.name);
        if e.is_builder() {
            CallError::Permanent(msg)
        } else {
            CallError::Transient(msg)
        }
    })?;
    let status = resp.status();
    if !status.is_success() {
        let detail = resp.text().unwrap_or_default();
        let msg = format!("backend {:?} returned {status}: {detail}", backend.name);
        return if status.is_server_error() || status.as_u16() == 429 {
            Err(CallError::Transient(msg))
        } else {
            Err(CallError::Permanent(msg))
        };
    }
    let parsed: ChatResp = resp.json().map_err(|e| {
        CallError::Permanent(format!("decoding backend {:?} response: {e}", backend.name))
    })?;
    parsed
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .ok_or_else(|| {
            CallError::Permanent(format!("backend {:?} response had no content", backend.name))
        })
}

/// Resolve a backend's API key: inline, else the named environment variable.
/// No `.env.local` fallback: the service takes secrets from its environment.
fn resolve_key(backend: &Backend) -> Result<String, String> {
    if let Some(k) = &backend.api_key {
        return Ok(k.clone());
    }
    if let Some(env_name) = &backend.api_key_env {
        return std::env::var(env_name)
            .map_err(|_| format!("API key env {env_name} not set for backend {:?}", backend.name));
    }
    Err(format!(
        "backend {:?} has no api_key or api_key_env",
        backend.name
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_recovers_from_transient_failures() {
        let mut calls = 0;
        let out = retry_transient(3, Duration::ZERO, || {
            calls += 1;
            if calls < 3 {
                Err(CallError::Transient("flaky".to_string()))
            } else {
                Ok("ok")
            }
        });
        assert_eq!(out, Ok("ok"));
        assert_eq!(calls, 3);
    }

    #[test]
    fn retry_gives_up_after_max_attempts() {
        let mut calls = 0;
        let out: Result<(), String> = retry_transient(3, Duration::ZERO, || {
            calls += 1;
            Err(CallError::Transient("down".to_string()))
        });
        assert_eq!(out, Err("down (after 3 attempts)".to_string()));
        assert_eq!(calls, 3);
    }

    #[test]
    fn permanent_failures_do_not_retry() {
        let mut calls = 0;
        let out: Result<(), String> = retry_transient(3, Duration::ZERO, || {
            calls += 1;
            Err(CallError::Permanent("bad request".to_string()))
        });
        assert_eq!(out, Err("bad request".to_string()));
        assert_eq!(calls, 1);
    }
}
