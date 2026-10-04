//! The flow/channel data model: serde twins of the TS types in
//! `app/src/lib/flow/types.ts`, which is the schema authority. Free-form
//! strings (`kind`, `op`, `direction`, outcomes) stay strings here so a file
//! authored by a newer frontend still loads; the engine treats unknown values
//! leniently, exactly like the TS interpreter's switch fall-throughs.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A scalar flow value (the TS `Value = string | number | boolean`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Num(f64),
    Str(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

/// One `var = expression` assignment (edge `set` or a set-action row).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VarAssignment {
    pub var: String,
    pub expr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub position: Option<Position>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub agent_ref: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    /// `agent`: allowed verdict labels; parsed verdicts are validated with
    /// one corrective retry, and fail the run when still invalid.
    #[serde(default)]
    pub verdicts: Option<Vec<String>>,
    #[serde(default)]
    pub op: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub send_to: Option<String>,
    #[serde(default)]
    pub assignments: Option<Vec<VarAssignment>>,
    /// `timer`: how long the run parks at this node, in seconds.
    #[serde(default)]
    pub wait_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub guard: Option<String>,
    #[serde(default)]
    pub set: Option<Vec<VarAssignment>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowDefinition {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
}

/// What implements the far side of a channel (serde-tagged like the TS union).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ChannelBinding {
    Ui,
    Flow {
        #[serde(rename = "flowId")]
        flow_id: String,
    },
    Service {
        scope: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelField {
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub required: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelMessage {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub fields: Vec<ChannelField>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelDefinition {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// "inbound" | "outbound" | "both"
    pub direction: String,
    pub binding: ChannelBinding,
    #[serde(default)]
    pub accepts: Vec<ChannelMessage>,
    #[serde(default)]
    pub returns: Vec<ChannelMessage>,
}

/// Validate the same first-declaration-wins field union exposed by door discovery.
/// File fields contain upload IDs, not client-supplied filenames.
pub fn validate_intake(
    channel: &ChannelDefinition,
    payload: &BTreeMap<String, Value>,
    attachments: &[String],
) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    for field in channel.returns.iter().flat_map(|message| &message.fields) {
        fields.entry(field.name.as_str()).or_insert(field);
    }
    let mut errors = BTreeMap::new();
    for name in payload.keys() {
        if !fields.contains_key(name.as_str()) {
            errors.insert(name.clone(), "unknown_field".into());
        }
    }
    for (name, field) in fields {
        let value = payload.get(name);
        let empty = value.is_none() || matches!(value, Some(Value::Str(s)) if s.trim().is_empty());
        let error = if !matches!(
            field.field_type.as_str(),
            "string" | "number" | "boolean" | "date" | "file"
        ) {
            Some("unsupported_type")
        } else if empty && field.required.unwrap_or(true) {
            Some("required")
        } else if value.is_none() {
            None
        } else {
            match (field.field_type.as_str(), value) {
                ("string", Some(Value::Str(_))) => None,
                ("number", Some(Value::Num(n))) if n.is_finite() => None,
                ("boolean", Some(Value::Bool(_))) => None,
                ("date", Some(Value::Str(s))) if valid_date(s) => None,
                ("file", Some(Value::Str(id))) if attachments.contains(id) => None,
                ("string", _) => Some("expected_string"),
                ("number", _) => Some("expected_number"),
                ("boolean", _) => Some("expected_boolean"),
                ("date", _) => Some("invalid_date"),
                ("file", _) => Some("invalid_file"),
                _ => unreachable!(),
            }
        };
        if let Some(error) = error {
            errors.insert(name.into(), error.into());
        }
    }
    errors
}

fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes
            .iter()
            .enumerate()
            .any(|(i, b)| i != 4 && i != 7 && !b.is_ascii_digit())
    {
        return false;
    }
    let year: u32 = value[..4].parse().unwrap();
    let month: u32 = value[5..7].parse().unwrap();
    let day: u32 = value[8..].parse().unwrap();
    let days = match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    year > 0 && day > 0 && day <= days
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_fields_require_real_iso_calendar_dates() {
        for value in ["2026-10-04", "2000-02-29", "2024-02-29"] {
            assert!(valid_date(value), "{value}");
        }
        for value in [
            "1900-02-29",
            "2026-02-29",
            "2026-04-31",
            "0000-01-01",
            "2026-00-01",
            "2026-01-00",
            "2026-1-01",
            "not-a-date",
        ] {
            assert!(!valid_date(value), "{value}");
        }
    }
}
