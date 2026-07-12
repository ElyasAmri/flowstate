//! Outbound notifications: tell the citizen their case resolved, so nobody
//! has to keep polling a reference number.
//!
//! One provider for now: a **webhook** — a POST of structured JSON to a
//! configured gateway URL. That is deliberately the integration shape most
//! email/SMS gateways (and government notification hubs) consume; concrete
//! SMTP/SMS providers become additional `kind`s later (typed connectors,
//! ROADMAP Phase 3). Deliveries are durable rows with exponential backoff —
//! the notifications table is the audit record of what was sent, when, and
//! what failed.

use serde::Serialize;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct NotifyConfig {
    /// Gateway URL receiving the JSON payload below.
    pub webhook_url: String,
    /// Optional bearer token for the gateway.
    pub token: Option<String>,
}

/// What the gateway receives — enough to render an email or SMS in either
/// language without calling back.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationPayload<'a> {
    pub reference: &'a str,
    pub contact: &'a str,
    pub case_status: &'a str,
    pub outcome: Option<&'a str>,
    pub message: &'a str,
}

/// One delivery attempt. The caller records success/failure durably.
pub fn deliver(config: &NotifyConfig, payload: &NotificationPayload) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("building http client: {e}"))?;
    let mut req = client.post(&config.webhook_url).json(payload);
    if let Some(token) = &config.token {
        req = req.bearer_auth(token);
    }
    let resp = req.send().map_err(|e| format!("webhook request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("webhook returned {}", resp.status()));
    }
    Ok(())
}
