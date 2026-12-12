// Flow authoring model.
//
// A *flow* is the deterministic state machine a Policy Maker authors in this
// editor and the harness later executes. It is a graph of typed `FlowNode`s
// connected by `FlowEdge`s. Edges may carry a `guard` -- the condition under
// which the harness takes that branch. This module is the single source of
// truth for the shape the editor reads/writes; it has no UI or runtime
// behaviour of its own.
//
// The harness is deterministic and sealed: it reaches the outside world ONLY
// across a *channel* (see channel-model.md). Channels are first-class and live
// in a registry; nodes reference them by id. The four node kinds and the
// 4-color scheme follow from that boundary rule:
//   - channel  -> crosses a boundary; colored by its channel's binding
//                 (ui = yellow, service = green, flow = purple)
//   - agent    -> internal, AI does the work (cyan, non-deterministic)
//   - action   -> internal deterministic logic/computation (gray-light)
//   - decision -> internal deterministic branch point (gray-dark)

import type { NodeColor } from "./node-color";

/** The kind of a node, which determines its role in the executed flow. */
export type NodeKind =
  | "channel" // crosses a boundary; references a channel by id
  | "agent" // an AI agent reasons / classifies / extracts / drafts
  | "action" // deterministic internal logic / computation
  | "decision" // deterministic branch on data (guarded out-edges)
  | "timer" // wait a fixed duration, then continue (runs park durably)
  | "group"; // purely visual container; stacks member nodes, no runtime behaviour

/** How an ending (outbound) channel node resolves the case. */
export type TerminalOutcome = "approved" | "rejected" | "issued";

/** A 2D position on the editor canvas (pixels). */
export interface Position {
  x: number;
  y: number;
}

/** The deterministic operation an `action` node performs when compiled. */
export type ActionOp =
  | "shell" // run a shell command; branch on its exit code / output
  | "set" // assign flow variables from expressions
  | "log" // emit a message (also the pass-through used for decisions/channels)
  | "send"; // send a message into another node's mailbox

/**
 * One `var = expression` assignment. `expr` is written in the harness guard
 * language: a bare word is a VARIABLE path (e.g. `outcome.text`); a literal
 * string must be quoted inside the expression (e.g. `"issued"`).
 */
export interface VarAssignment {
  var: string;
  expr: string;
}

/** A single node in the flow graph. */
export interface FlowNode {
  id: string;
  kind: NodeKind;
  label: string;
  /** Optional author-facing note describing what this step does / why. */
  description?: string;
  position: Position;
  /**
   * The channel this node crosses. Required when `kind === "channel"`; its value
   * is a `ChannelDefinition.id` from the registry. The node's color is derived
   * from that channel's binding -- it is not stored on the node.
   */
  channelId?: string;
  /**
   * How this node resolves the case. Only meaningful on an ending (outbound)
   * `channel` node that returns a result to the consumer.
   */
  outcome?: TerminalOutcome;
  /**
   * Id of the `group` node this node is stacked inside, if any. Purely a visual
   * organisation; it has no effect on compilation or runtime. A `group` node
   * never has its own `groupId`.
   */
  groupId?: string;
  /**
   * Explicit color override. Used by `group` containers so the author can
   * color-code stacks; ignored for kinds whose color is derived (channels,
   * agent, action, decision).
   */
  color?: NodeColor;

  // --- executable detail (used by the compiler; optional while authoring) ---

  /** `agent`: which agent definition runs (a `.maestro/agents/<id>.md`). */
  agentRef?: string;
  /** `agent`: the instruction sent to the agent for this step. */
  prompt?: string;
  /**
   * `agent`: the allowed verdict labels (lowercase). When set, the runtime
   * appends the allowed set to the prompt, validates the parsed verdict,
   * retries once with a corrective instruction, and fails the run rather
   * than branch on a malformed verdict.
   */
  verdicts?: string[];
  /**
   * `agent`: name of a flow variable holding a base64 image (data URL or raw
   * base64) to send alongside the prompt: e.g. a receipt for OCR/extraction.
   * When set, the agent call uses Fanar's multimodal (vision) request shape.
   */
  imageVar?: string;
  /**
   * `agent`: backend name override resolved from `.maestro/backends.json`.
   * Defaults to `"fanar"` (text) at run time; set to a vision backend (e.g.
   * `"fanar-oryx"`) for image nodes.
   */
  backend?: string;
  /** `action`: which deterministic operation this node performs. */
  op?: ActionOp;
  /** `action`/`op === "shell"`: the command to run. */
  command?: string;
  /** `action`/`op === "log" | "send"`: the message body. */
  message?: string;
  /** `action`/`op === "send"`: target node id whose mailbox receives the message. */
  sendTo?: string;
  /** `action`/`op === "set"`: the variable assignments to apply. */
  assignments?: VarAssignment[];
  /** `timer`: how long the run waits at this node, in seconds. Government
   *  flows measure this in days; seconds keep the schema exact. */
  waitSeconds?: number;
}

/** A directed connection between two nodes. */
export interface FlowEdge {
  id: string;
  from: string; // source node id
  to: string; // target node id
  /** Author-facing label, e.g. "eligible" / "missing documents". */
  label?: string;
  /** The condition under which the harness takes this branch. */
  guard?: string;
  /** Variable assignments applied when this branch is taken (compiled to `set`). */
  set?: VarAssignment[];
}

/** A complete authored flow. */
export interface FlowDefinition {
  id: string;
  title: string;
  description?: string;
  nodes: FlowNode[];
  edges: FlowEdge[];
}

// --- Channels ---------------------------------------------------------------

/** Which way messages flow across a channel relative to the harness. */
export type ChannelDirection = "inbound" | "outbound" | "both";

/**
 * What implements the far side of a channel. Exactly one variant:
 *  - `ui`      a human-operated program (consumer app, bureaucrat desktop).
 *  - `flow`    another flow, referenced by id -- how flows nest/compose.
 *  - `service` a core service, internal or external.
 */
export type ChannelBinding =
  | { kind: "ui" }
  | { kind: "flow"; flowId: string }
  | { kind: "service"; scope: "internal" | "external" };

/** Tag for a binding, used by color/icon derivation. */
export type ChannelBindingKind = ChannelBinding["kind"];

/**
 * One message in a channel's typed contract. `fields` describe its payload;
 * the editor treats them as documentation now and the harness as a schema later.
 */
export interface ChannelMessage {
  /** Stable identifier for the message, e.g. "submit_application". */
  name: string;
  /** Human-facing description of when/why this message is exchanged. */
  description?: string;
  fields: ChannelField[];
}

/** A single typed field within a channel message payload. */
export interface ChannelField {
  name: string;
  type: ChannelFieldType;
  /** Whether the field must be present. Defaults to true when omitted. */
  required?: boolean;
  description?: string;
  /** Optional value the run panel pre-fills into the submit form (demo/example). */
  default?: string;
}

/** The primitive types a channel field may carry. */
export type ChannelFieldType =
  | "string"
  | "number"
  | "boolean"
  | "date"
  | "file";

/** A registered channel: a typed boundary the harness exchanges messages over. */
export interface ChannelDefinition {
  id: string;
  title: string;
  description?: string;
  direction: ChannelDirection;
  binding: ChannelBinding;
  /** Messages sent INTO the channel (out of the harness). */
  accepts: ChannelMessage[];
  /** Messages received BACK from the channel (into the harness). */
  returns: ChannelMessage[];
}

/** A read-only view of the channel registry keyed by id, for fast lookup. */
export type ChannelRegistry = Record<string, ChannelDefinition>;

/**
 * True when `node` is an entry "door": a channel node whose referenced channel
 * accepts inbound traffic (`direction` is `inbound` or `both`) AND which nothing
 * in the flow routes to (no incoming edge), so it is where a run begins. A
 * consumer submits a payload to such a node to trigger the flow -- there is no
 * global Run button. The no-incoming-edge rule distinguishes a consumer-facing
 * door from a mid-flow `both` channel (e.g. a reviewer desk the flow routes to).
 * Returns false for unresolved/outbound channels and non-channels.
 */
export function isEntryChannel(
  node: FlowNode,
  registry: ChannelRegistry,
  edges: FlowEdge[] = [],
): boolean {
  if (node.kind !== "channel" || !node.channelId) return false;
  const ch = registry[node.channelId];
  if (!ch) return false;
  if (ch.direction !== "inbound" && ch.direction !== "both") return false;
  return !edges.some((e) => e.to === node.id);
}

/**
 * The payload fields a consumer submits to an entry channel node: the union of
 * fields across the channel's `returns` messages (the messages the outside world
 * sends INTO the harness). De-duplicated by field name, first declaration wins.
 */
export function entryPayloadFields(
  channel: ChannelDefinition,
): ChannelField[] {
  const seen = new Set<string>();
  const fields: ChannelField[] = [];
  for (const msg of channel.returns) {
    for (const f of msg.fields) {
      if (seen.has(f.name)) continue;
      seen.add(f.name);
      fields.push(f);
    }
  }
  return fields;
}

// --- Node display metadata --------------------------------------------------

/** Display metadata for each node kind, used by the palette and canvas. */
export interface NodeKindMeta {
  kind: NodeKind;
  label: string;
  blurb: string;
}

export const NODE_KINDS: NodeKindMeta[] = [
  {
    kind: "channel",
    label: "Channel",
    blurb: "Cross a boundary via a registered channel.",
  },
  {
    kind: "agent",
    label: "Agent",
    blurb: "An AI agent reasons, classifies, or drafts.",
  },
  { kind: "action", label: "Action", blurb: "Deterministic internal logic." },
  {
    kind: "decision",
    label: "Decision",
    blurb: "Branch on data with guarded edges.",
  },
  {
    kind: "timer",
    label: "Timer",
    blurb: "Wait a fixed duration before continuing.",
  },
  {
    kind: "group",
    label: "Group",
    blurb: "Visual container: drag nodes in to stack them.",
  },
];

/** Look up display metadata for a node kind. */
export function nodeKindMeta(kind: NodeKind): NodeKindMeta {
  const meta = NODE_KINDS.find((m) => m.kind === kind);
  // NODE_KINDS is exhaustive over NodeKind, so this is always defined.
  return meta!;
}
