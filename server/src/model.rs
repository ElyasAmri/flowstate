//! The flow/channel data model: serde twins of the TS types in
//! `app/src/lib/flow/types.ts`, which is the schema authority. Free-form
//! strings (`kind`, `op`, `direction`, outcomes) stay strings here so a file
//! authored by a newer frontend still loads; the engine treats unknown values
//! leniently, exactly like the TS interpreter's switch fall-throughs.

use serde::{Deserialize, Serialize};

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
