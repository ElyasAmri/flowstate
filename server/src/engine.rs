//! The deterministic flow engine: a faithful port of the TS in-app interpreter
//! (`app/src/lib/flow/run/run.svelte.ts`). Semantics are locked to the TS
//! engine by the golden vectors in `spec/vectors/` (run by
//! `tests/vectors.rs`); change behaviour there first.
//!
//! Deliberate differences from the TS original, none observable in a vector:
//! - No `stepDelay`/`activeEdgeId` — those exist for canvas animation only.
//! - Effects are a trait (`Effects`) instead of injected async closures, and
//!   execution is synchronous; the durable executor wraps this core later.
//! - Where the TS interpreter `throw`s an `Error` that `fail()` stringifies,
//!   the error text gains JavaScript's "Error: " prefix; the same prefix is
//!   written literally here so both engines report identical `error` strings.

use crate::expr::{eval_expr, eval_guard, to_js_string, EvalContext};
use crate::model::{ChannelBinding, ChannelDefinition, FlowDefinition, FlowEdge, FlowNode, Value};
use std::collections::BTreeMap;

/// The impure operations the engine delegates (shell, agent backends).
pub trait Effects {
    fn run_shell(&mut self, command: &str) -> Result<(i64, String), String>;
    fn run_agent(&mut self, prompt: &str, agent_ref: Option<&str>) -> Result<String, String>;
}

/// Context a run needs to resolve nested flows: the channel registry (to read
/// a channel node's binding) and the resolvable flow definitions.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct RunContext {
    pub channels: BTreeMap<String, ChannelDefinition>,
    pub flows: BTreeMap<String, FlowDefinition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    Idle,
    Running,
    /// Suspended at a human gate (`resolve()` resumes).
    Awaiting,
    /// Parked at a timer node (`resume_timer()` resumes).
    Waiting,
    Done,
    Error,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunStatus::Idle => "idle",
            RunStatus::Running => "running",
            RunStatus::Awaiting => "awaiting",
            RunStatus::Waiting => "waiting",
            RunStatus::Done => "done",
            RunStatus::Error => "error",
        }
    }
}

/// One executed step, for the run trace.
#[derive(Debug, Clone)]
pub struct TraceEntry {
    pub node_id: String,
    pub label: String,
    pub kind: String,
    /// Short human-readable result of running the node.
    pub detail: String,
}

/// Set while `status == Awaiting`: the human gate an operator must answer.
#[derive(Debug, Clone)]
pub struct Pending {
    pub node_id: String,
    pub label: String,
    pub prompt: String,
}

/// Set while `status == Waiting`: the timer node the run is parked at. The
/// host decides how the wait passes (the server parks it durably until
/// `seconds` elapse; the studio simulation resumes immediately).
#[derive(Debug, Clone)]
pub struct PendingTimer {
    pub node_id: String,
    pub seconds: f64,
}

/// Outcome of the immediately-executed node (what guards/sets read).
type Outcome = BTreeMap<String, Value>;

/// Pull a `VERDICT: <word>` line from agent text (lowercased), else "".
fn parse_verdict(text: &str) -> String {
    let mut search = text;
    while let Some(idx) = search.find("VERDICT:") {
        let after = &search[idx + "VERDICT:".len()..];
        let word = after.trim_start();
        let len = word
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
            .unwrap_or(word.len());
        if len > 0 {
            return word[..len].to_lowercase();
        }
        search = &search[idx + 1..];
    }
    String::new()
}

pub struct FlowRun {
    flow: FlowDefinition,
    by_id: BTreeMap<String, FlowNode>,
    pub vars: BTreeMap<String, Value>,
    pub status: RunStatus,
    pub current_id: Option<String>,
    pub trace: Vec<TraceEntry>,
    pub pending: Option<Pending>,
    pub pending_timer: Option<PendingTimer>,
    /// The citizen-facing result once done (the last drafted message, if any).
    pub result: String,
    pub error: String,
    /// The entry channel node the run started from (a flow can have several).
    entry_id: Option<String>,
    /// Recursion depth, incremented per nested sub-flow run (guards loops).
    depth: u32,
}

impl FlowRun {
    pub fn new(flow: FlowDefinition) -> Self {
        let by_id = flow
            .nodes
            .iter()
            .map(|n| (n.id.clone(), n.clone()))
            .collect();
        FlowRun {
            flow,
            by_id,
            vars: BTreeMap::new(),
            status: RunStatus::Idle,
            current_id: None,
            trace: Vec::new(),
            pending: None,
            pending_timer: None,
            result: String::new(),
            error: String::new(),
            entry_id: None,
            depth: 0,
        }
    }

    /// Rebuild a run suspended at a human gate from persisted state, so a
    /// restarted process can `resolve()` it. The trace starts empty: the
    /// caller persists trace entries as they are produced and treats the
    /// restored run's trace as a delta.
    pub fn restore(
        flow: FlowDefinition,
        entry_id: Option<String>,
        vars: BTreeMap<String, Value>,
        result: String,
        pending: Pending,
    ) -> Self {
        let mut run = FlowRun::new(flow);
        run.vars = vars;
        run.result = result;
        run.entry_id = entry_id;
        run.current_id = Some(pending.node_id.clone());
        run.pending = Some(pending);
        run.status = RunStatus::Awaiting;
        run
    }

    /// Rebuild a run parked at a timer node from persisted state, so a
    /// restarted process (or the scheduler) can `resume_timer()` it.
    pub fn restore_timer(
        flow: FlowDefinition,
        entry_id: Option<String>,
        vars: BTreeMap<String, Value>,
        result: String,
        timer: PendingTimer,
    ) -> Self {
        let mut run = FlowRun::new(flow);
        run.vars = vars;
        run.result = result;
        run.entry_id = entry_id;
        run.current_id = Some(timer.node_id.clone());
        run.pending_timer = Some(timer);
        run.status = RunStatus::Waiting;
        run
    }

    fn outgoing(&self, id: &str) -> Vec<FlowEdge> {
        self.flow
            .edges
            .iter()
            .filter(|e| e.from == id)
            .cloned()
            .collect()
    }

    /// Replace `{{name}}` with the current value of that variable ("" if unset).
    fn template(&self, s: &str) -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(start) = rest.find("{{") {
            let after = &rest[start + 2..];
            let name_at = after.trim_start();
            let ws1 = after.len() - name_at.len();
            let name_len = name_at
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(name_at.len());
            let closing = after[ws1 + name_len..].trim_start();
            if name_len > 0 && closing.starts_with("}}") {
                let name = &name_at[..name_len];
                out.push_str(&rest[..start]);
                out.push_str(
                    &self
                        .vars
                        .get(name)
                        .map(to_js_string)
                        .unwrap_or_default(),
                );
                let consumed = after.len() - closing.len() + 2;
                rest = &rest[start + 2 + consumed..];
            } else {
                // Not a placeholder: emit one "{" and rescan (an overlapping
                // "{{" one char later may still open a real placeholder).
                out.push_str(&rest[..start + 1]);
                rest = &rest[start + 1..];
            }
        }
        out.push_str(rest);
        out
    }

    fn log(&mut self, node: &FlowNode, detail: &str) {
        self.trace.push(TraceEntry {
            node_id: node.id.clone(),
            label: node.label.clone(),
            kind: node.kind.clone(),
            detail: detail.to_string(),
        });
    }

    /// Seed variables from the submitted payload, then run from the given
    /// entry channel node until done, error, or a human gate suspends the run.
    pub fn start<E: Effects>(
        &mut self,
        exec: &mut E,
        ctx: Option<&RunContext>,
        entry_id: &str,
        payload: &BTreeMap<String, Value>,
    ) {
        self.vars = payload.clone();
        self.trace.clear();
        self.result.clear();
        self.error.clear();
        self.pending = None;
        self.pending_timer = None;
        self.current_id = Some(entry_id.to_string());
        self.entry_id = Some(entry_id.to_string());
        self.status = RunStatus::Running;
        self.run_loop(exec, ctx);
    }

    /// Answer a human gate; resumes the run with the operator's verdict
    /// ("approve" | "reject").
    pub fn resolve<E: Effects>(
        &mut self,
        exec: &mut E,
        ctx: Option<&RunContext>,
        verdict: &str,
    ) {
        if self.status != RunStatus::Awaiting {
            return;
        }
        let Some(pending) = self.pending.take() else {
            return;
        };
        self.status = RunStatus::Running;
        let Some(node) = self.by_id.get(&pending.node_id).cloned() else {
            return;
        };
        self.log(
            &node,
            if verdict == "approve" {
                "Approved by operator"
            } else {
                "Rejected by operator"
            },
        );
        let mut outcome = Outcome::new();
        outcome.insert("verdict".to_string(), Value::Str(verdict.to_string()));
        self.advance(&node, &outcome);
        self.run_loop(exec, ctx);
    }

    /// Resume a run parked at a timer node (the host decides when).
    pub fn resume_timer<E: Effects>(&mut self, exec: &mut E, ctx: Option<&RunContext>) {
        if self.status != RunStatus::Waiting {
            return;
        }
        let Some(timer) = self.pending_timer.take() else {
            return;
        };
        self.status = RunStatus::Running;
        let Some(node) = self.by_id.get(&timer.node_id).cloned() else {
            return;
        };
        self.log(&node, "timer elapsed");
        self.advance(&node, &Outcome::new());
        self.run_loop(exec, ctx);
    }

    /// Run nodes until the flow finishes or pauses at a human gate.
    fn run_loop<E: Effects>(&mut self, exec: &mut E, ctx: Option<&RunContext>) {
        let mut guard = 0u32;
        while self.status == RunStatus::Running {
            let Some(current) = self.current_id.clone() else {
                break;
            };
            if guard > 1000 {
                self.fail("flow did not terminate (over 1000 steps)");
                return;
            }
            guard += 1;
            let Some(node) = self.by_id.get(&current).cloned() else {
                self.fail(&format!("node {current} does not exist"));
                return;
            };
            match self.execute(exec, ctx, &node) {
                Err(e) => {
                    self.fail(&e);
                    return;
                }
                // Suspended at a human gate; resolve() resumes the run.
                Ok(None) => return,
                Ok(Some(outcome)) => self.advance(&node, &outcome),
            }
        }
    }

    /// Execute one node and return its outcome, or Ok(None) if it suspended
    /// the run at a human gate.
    fn execute<E: Effects>(
        &mut self,
        exec: &mut E,
        ctx: Option<&RunContext>,
        node: &FlowNode,
    ) -> Result<Option<Outcome>, String> {
        match node.kind.as_str() {
            "agent" => self.execute_agent(exec, node).map(Some),
            "action" => self.execute_action(exec, node).map(Some),
            "decision" => {
                self.log(node, "decision (branch on data)");
                Ok(Some(Outcome::new()))
            }
            "timer" => {
                // Park the run; the host resumes it via resume_timer().
                let seconds = node.wait_seconds.unwrap_or(0.0);
                self.status = RunStatus::Waiting;
                self.pending_timer = Some(PendingTimer {
                    node_id: node.id.clone(),
                    seconds,
                });
                self.log(node, &format!("waiting {}s", to_js_string(&Value::Num(seconds))));
                Ok(None)
            }
            "channel" => self.execute_channel(exec, ctx, node),
            // "group" is a visual container, never traversed; unknown kinds
            // behave the same (the TS switch falls through to no outcome).
            _ => Ok(Some(Outcome::new())),
        }
    }

    /// Run an agent node. With a `verdicts` constraint the allowed set is
    /// appended to the prompt, the parsed verdict is validated, one
    /// corrective retry is attempted, and a still-invalid verdict fails the
    /// run — a flow must never branch on a malformed verdict.
    fn execute_agent<E: Effects>(
        &mut self,
        exec: &mut E,
        node: &FlowNode,
    ) -> Result<Outcome, String> {
        let agent_name = node.agent_ref.as_deref().unwrap_or("agent").to_string();
        let base_prompt = self.template(node.prompt.as_deref().unwrap_or(""));
        let allowed: Vec<String> = node
            .verdicts
            .clone()
            .unwrap_or_default()
            .iter()
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .collect();
        let instruction = if allowed.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nEnd your reply with a line \"VERDICT: <verdict>\" where <verdict> is one of: {}.",
                allowed.join(" | ")
            )
        };
        let mut text =
            exec.run_agent(&format!("{base_prompt}{instruction}"), node.agent_ref.as_deref())?;
        let mut verdict = parse_verdict(&text);
        if !allowed.is_empty() && !allowed.contains(&verdict) {
            self.log(node, &format!("{agent_name} -> invalid verdict, retrying"));
            let retry_prompt = format!(
                "{base_prompt}{instruction}\n\nYour previous reply did not include a valid \
                 VERDICT line. Reply again, ending with exactly one VERDICT line."
            );
            text = exec.run_agent(&retry_prompt, node.agent_ref.as_deref())?;
            verdict = parse_verdict(&text);
            if !allowed.contains(&verdict) {
                // "Error: " prefix matches the TS engine's stringified throw.
                return Err(format!(
                    "Error: agent did not return a valid verdict (allowed: {})",
                    allowed.join(", ")
                ));
            }
        }
        let detail = if verdict.is_empty() {
            format!("{agent_name} replied")
        } else {
            format!("{agent_name} -> VERDICT: {verdict}")
        };
        self.log(node, &detail);
        let mut o = Outcome::new();
        o.insert("text".to_string(), Value::Str(text));
        o.insert("verdict".to_string(), Value::Str(verdict));
        Ok(o)
    }

    fn execute_action<E: Effects>(
        &mut self,
        exec: &mut E,
        node: &FlowNode,
    ) -> Result<Outcome, String> {
        match node.op.as_deref() {
            Some("shell") => {
                let command = self.template(node.command.as_deref().unwrap_or(""));
                let (exit, text) = exec.run_shell(&command)?;
                self.log(node, &format!("shell exit {exit}"));
                let mut o = Outcome::new();
                o.insert("exit".to_string(), Value::Num(exit as f64));
                o.insert("text".to_string(), Value::Str(text));
                Ok(o)
            }
            Some("set") => {
                let assignments = node.assignments.clone().unwrap_or_default();
                // Sequential: each assignment sees the ones before it. The
                // outcome is null inside a set node (outcome.* reads false).
                for a in &assignments {
                    let v = eval_expr(
                        &a.expr,
                        &EvalContext {
                            vars: &self.vars,
                            outcome: None,
                        },
                    );
                    self.vars.insert(a.var.clone(), v);
                }
                let names: Vec<&str> = assignments.iter().map(|a| a.var.as_str()).collect();
                self.log(node, &format!("set {}", names.join(", ")));
                Ok(Outcome::new())
            }
            Some("send") => {
                self.log(
                    node,
                    &format!("send -> {}", node.send_to.as_deref().unwrap_or("?")),
                );
                Ok(Outcome::new())
            }
            // "log" and any unknown op: emit the templated message.
            _ => {
                let msg = self.template(node.message.as_deref().unwrap_or(&node.label));
                self.log(node, &msg);
                let mut o = Outcome::new();
                o.insert("text".to_string(), Value::Str(msg));
                Ok(o)
            }
        }
    }

    fn execute_channel<E: Effects>(
        &mut self,
        exec: &mut E,
        ctx: Option<&RunContext>,
        node: &FlowNode,
    ) -> Result<Option<Outcome>, String> {
        let is_entry = self.entry_id.as_deref() == Some(node.id.as_str());
        if !is_entry && node.outcome.is_none() && self.has_guarded_split(&node.id) {
            // A human gate: suspend for the operator's decision.
            let prompt = self.template(node.description.as_deref().unwrap_or(&node.label));
            self.status = RunStatus::Awaiting;
            self.pending = Some(Pending {
                node_id: node.id.clone(),
                label: node.label.clone(),
                prompt,
            });
            self.log(node, "awaiting human decision");
            return Ok(None);
        }
        // A channel bound to another flow runs that sub-flow inline.
        if !is_entry {
            if let Some(sub) = nested_flow_for(node, ctx) {
                return self.run_nested(exec, ctx, node, &sub).map(Some);
            }
        }
        self.log(node, &node.label.clone());
        let mut o = Outcome::new();
        o.insert("text".to_string(), Value::Str(node.label.clone()));
        Ok(Some(o))
    }

    /// Run `sub` as a nested flow from this node, seeded with the parent's
    /// vars, and merge its resulting vars back into the parent.
    fn run_nested<E: Effects>(
        &mut self,
        exec: &mut E,
        ctx: Option<&RunContext>,
        node: &FlowNode,
        sub: &FlowDefinition,
    ) -> Result<Outcome, String> {
        if self.depth >= 8 {
            return Err(format!(
                "Error: nested flows too deep at \"{}\" (over 8 levels)",
                node.label
            ));
        }
        // nested_flow_for only matches with a context present.
        let channels = &ctx.expect("nested flow without context").channels;
        let Some(entry_id) = first_entry(sub, channels).map(|n| n.id.clone()) else {
            return Err(format!(
                "Error: nested flow \"{}\" has no entry channel",
                sub.id
            ));
        };
        let mut child = FlowRun::new(sub.clone());
        child.depth = self.depth + 1;
        let seed = self.vars.clone();
        child.start(exec, ctx, &entry_id, &seed);
        if child.status == RunStatus::Error {
            return Err(format!(
                "Error: nested flow \"{}\": {}",
                sub.id, child.error
            ));
        }
        if child.status != RunStatus::Done {
            // A nested flow that pauses (e.g. its own human gate) can't be
            // resumed through the parent yet; surface it rather than continue
            // with partial state.
            return Err(format!(
                "Error: nested flow \"{}\" did not complete (status: {})",
                sub.id,
                child.status.as_str()
            ));
        }
        // Merge the sub-flow's vars back so the parent can branch on them.
        for (k, v) in &child.vars {
            self.vars.insert(k.clone(), v.clone());
        }
        self.log(node, &format!("ran nested flow \"{}\"", sub.title));
        let mut o: Outcome = child.vars.clone();
        o.insert(
            "text".to_string(),
            Value::Str(if child.result.is_empty() {
                node.label.clone()
            } else {
                child.result.clone()
            }),
        );
        Ok(o)
    }

    /// True when `id` branches: more than one out-edge, at least one guarded.
    fn has_guarded_split(&self, id: &str) -> bool {
        let out = self.outgoing(id);
        out.len() > 1 && out.iter().any(has_guard)
    }

    /// Pick the taken edge (guarded first, then the fall-through), apply its
    /// assignments, and move on — or finish when the node is a leaf.
    fn advance(&mut self, node: &FlowNode, outcome: &Outcome) {
        let out = self.outgoing(&node.id);
        if out.is_empty() {
            self.finish(node);
            return;
        }
        let taken = {
            let ctx = EvalContext {
                vars: &self.vars,
                outcome: Some(outcome),
            };
            let guarded = out.iter().filter(|e| has_guard(e));
            let open = out.iter().filter(|e| !has_guard(e));
            guarded
                .chain(open)
                .find(|e| !has_guard(e) || eval_guard(e.guard.as_deref().unwrap(), &ctx))
                .cloned()
        };
        let Some(taken) = taken else {
            self.fail(&format!("node {}: no transition matched", node.id));
            return;
        };
        // Sequential like the TS engine: each edge assignment sees the ones
        // before it, and all of them see the just-run node's outcome.
        for a in taken.set.clone().unwrap_or_default() {
            let v = eval_expr(
                &a.expr,
                &EvalContext {
                    vars: &self.vars,
                    outcome: Some(outcome),
                },
            );
            self.vars.insert(a.var, v);
        }
        // If the just-run node produced a citizen-facing message, remember it.
        if node.kind == "agent" {
            if let Some(Value::Str(text)) = outcome.get("text") {
                self.result = text.clone();
            }
        }
        self.current_id = Some(taken.to.clone());
    }

    fn finish(&mut self, node: &FlowNode) {
        if let Some(Value::Str(msg)) = self.vars.get("citizen_message") {
            if !msg.is_empty() {
                self.result = msg.clone();
            }
        }
        self.log(node, "done");
        self.current_id = None;
        self.status = RunStatus::Done;
    }

    fn fail(&mut self, message: &str) {
        self.error = message.to_string();
        self.current_id = None;
        self.status = RunStatus::Error;
    }
}

fn has_guard(e: &FlowEdge) -> bool {
    e.guard.as_deref().is_some_and(|g| !g.trim().is_empty())
}

/// If `node` is a channel bound to `{ kind: "flow" }`, resolve the referenced
/// sub-flow definition; otherwise None.
fn nested_flow_for(node: &FlowNode, ctx: Option<&RunContext>) -> Option<FlowDefinition> {
    if node.kind != "channel" {
        return None;
    }
    let ctx = ctx?;
    let ch = ctx.channels.get(node.channel_id.as_deref()?)?;
    let ChannelBinding::Flow { flow_id } = &ch.binding else {
        return None;
    };
    ctx.flows.get(flow_id).cloned()
}

/// The flow's entry "door": the first inbound channel node with no incoming
/// edge. Used to start a nested sub-flow run.
fn first_entry<'a>(
    flow: &'a FlowDefinition,
    registry: &BTreeMap<String, ChannelDefinition>,
) -> Option<&'a FlowNode> {
    flow.nodes.iter().find(|n| {
        if n.kind != "channel" {
            return false;
        }
        let Some(cid) = &n.channel_id else {
            return false;
        };
        let Some(ch) = registry.get(cid) else {
            return false;
        };
        if ch.direction != "inbound" && ch.direction != "both" {
            return false;
        }
        !flow.edges.iter().any(|e| e.to == n.id)
    })
}
