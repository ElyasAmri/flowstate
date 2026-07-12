//! Golden-vector harness (Rust side). Runs every vector in spec/vectors/
//! through the runtime engine. The TS interpreter (app/tests/unit/
//! vectors.test.ts) runs the same vectors; both engines must agree — see
//! spec/vectors/README.md.

use flowstate_server::engine::{Effects, FlowRun, RunContext, RunStatus};
use flowstate_server::model::{ChannelDefinition, FlowDefinition, Value};
use serde::Deserialize;
use std::collections::{BTreeMap, VecDeque};

#[derive(Deserialize)]
struct ShellScript {
    command: Option<String>,
    exit: i64,
    text: String,
}

#[derive(Deserialize)]
struct AgentScript {
    prompt: Option<String>,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Expect {
    status: String,
    error: Option<String>,
    vars: Option<BTreeMap<String, serde_json::Value>>,
    result: Option<String>,
    visited: Vec<String>,
    pending_node_id: Option<String>,
    pending_prompt: Option<String>,
    pending_timer: Option<ExpectTimer>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpectTimer {
    node_id: String,
    seconds: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vector {
    flow: FlowDefinition,
    channels: Option<Vec<ChannelDefinition>>,
    flows: Option<Vec<FlowDefinition>>,
    entry_node_id: String,
    payload: Option<BTreeMap<String, Value>>,
    shell: Option<Vec<ShellScript>>,
    agent: Option<Vec<AgentScript>>,
    gates: Option<Vec<String>>,
    /// Max timer resumes (absent: resume every timer immediately).
    timers: Option<u32>,
    expect: Expect,
}

/// Scripted effects, consumed FIFO; optional command/prompt assertions.
struct Scripted {
    file: String,
    shell: VecDeque<ShellScript>,
    agent: VecDeque<AgentScript>,
}

impl Effects for Scripted {
    fn run_shell(&mut self, command: &str) -> Result<(i64, String), String> {
        let s = self
            .shell
            .pop_front()
            .unwrap_or_else(|| panic!("{}: unexpected shell call: {command}", self.file));
        if let Some(want) = &s.command {
            assert_eq!(command, want, "{}: templated shell command", self.file);
        }
        Ok((s.exit, s.text))
    }

    fn run_agent(&mut self, prompt: &str, _agent_ref: Option<&str>) -> Result<String, String> {
        let a = self
            .agent
            .pop_front()
            .unwrap_or_else(|| panic!("{}: unexpected agent call: {prompt}", self.file));
        if let Some(want) = &a.prompt {
            assert_eq!(prompt, want, "{}: templated agent prompt", self.file);
        }
        Ok(a.text.clone())
    }
}

/// A run var equals its expected JSON form (numbers compared as f64).
fn value_matches(actual: &Value, expected: &serde_json::Value) -> bool {
    match (actual, expected) {
        (Value::Bool(a), serde_json::Value::Bool(b)) => a == b,
        (Value::Num(a), serde_json::Value::Number(b)) => b.as_f64() == Some(*a),
        (Value::Str(a), serde_json::Value::String(b)) => a == b,
        _ => false,
    }
}

fn run_vector(file: &str, v: Vector) {
    let ctx = if v.channels.is_some() || v.flows.is_some() {
        Some(RunContext {
            channels: v
                .channels
                .unwrap_or_default()
                .into_iter()
                .map(|c| (c.id.clone(), c))
                .collect(),
            flows: v
                .flows
                .unwrap_or_default()
                .into_iter()
                .map(|f| (f.id.clone(), f))
                .collect(),
        })
    } else {
        None
    };

    let mut fx = Scripted {
        file: file.to_string(),
        shell: v.shell.unwrap_or_default().into(),
        agent: v.agent.unwrap_or_default().into(),
    };

    let mut run = FlowRun::new(v.flow);
    run.start(
        &mut fx,
        ctx.as_ref(),
        &v.entry_node_id,
        &v.payload.unwrap_or_default(),
    );
    let mut gates: VecDeque<String> = v.gates.unwrap_or_default().into();
    let mut timer_budget = v.timers.unwrap_or(u32::MAX);
    loop {
        if run.status == RunStatus::Awaiting && !gates.is_empty() {
            let gate = gates.pop_front().unwrap();
            run.resolve(&mut fx, ctx.as_ref(), &gate);
        } else if run.status == RunStatus::Waiting && timer_budget > 0 {
            timer_budget -= 1;
            run.resume_timer(&mut fx, ctx.as_ref());
        } else {
            break;
        }
    }

    assert_eq!(
        run.status.as_str(),
        v.expect.status,
        "{file}: status (error: {:?})",
        run.error
    );
    if let Some(want) = &v.expect.error {
        assert_eq!(&run.error, want, "{file}: error message");
    }

    let expected_vars = v.expect.vars.unwrap_or_default();
    let actual_keys: Vec<&String> = run.vars.keys().collect();
    let expected_keys: Vec<&String> = expected_vars.keys().collect();
    assert_eq!(actual_keys, expected_keys, "{file}: variable names");
    for (name, want) in &expected_vars {
        let got = &run.vars[name];
        assert!(
            value_matches(got, want),
            "{file}: var {name}: got {got:?}, want {want}"
        );
    }

    assert_eq!(
        run.result,
        v.expect.result.unwrap_or_default(),
        "{file}: result"
    );

    let visited: Vec<&str> = run.trace.iter().map(|t| t.node_id.as_str()).collect();
    let expected_visited: Vec<&str> = v.expect.visited.iter().map(|s| s.as_str()).collect();
    assert_eq!(visited, expected_visited, "{file}: visited nodes");

    if let Some(want) = &v.expect.pending_node_id {
        let pending = run.pending.as_ref().unwrap_or_else(|| {
            panic!("{file}: expected pending gate {want}, but nothing is pending")
        });
        assert_eq!(&pending.node_id, want, "{file}: pending node");
        if let Some(prompt) = &v.expect.pending_prompt {
            assert_eq!(&pending.prompt, prompt, "{file}: pending prompt");
        }
    }
    if let Some(want) = &v.expect.pending_timer {
        let timer = run.pending_timer.as_ref().unwrap_or_else(|| {
            panic!("{file}: expected pending timer {}, but none", want.node_id)
        });
        assert_eq!(&timer.node_id, &want.node_id, "{file}: pending timer node");
        assert_eq!(timer.seconds, want.seconds, "{file}: pending timer seconds");
    }

    assert!(
        fx.shell.is_empty() && fx.agent.is_empty() && gates.is_empty(),
        "{file}: unconsumed scripted effects or gate answers"
    );
}

#[test]
fn golden_vectors() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/vectors");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("spec/vectors directory")
        .filter_map(|e| {
            let path = e.ok()?.path();
            (path.extension()? == "json").then_some(path)
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no vectors found in {}", dir.display());
    for path in files {
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{file}: read: {e}"));
        let vector: Vector =
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{file}: parse: {e}"));
        run_vector(&file, vector);
    }
}
