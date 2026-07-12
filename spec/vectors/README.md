# Golden test vectors

The single source of truth for flow-execution semantics. Both engines — the
TS in-app interpreter (`app/src/lib/flow/run/run.svelte.ts`, used for studio
simulation) and the Rust runtime engine (`server/src/engine.rs`, the
production path) — must produce identical results for every vector here.

- TS harness: `app/tests/unit/vectors.test.ts` (vitest)
- Rust harness: `server/tests/vectors.rs` (cargo test)

**Any semantics change requires a new or updated vector.** A change that makes
one engine pass and the other fail is, by definition, a bug in one of them.

## Format

```jsonc
{
  "name": "human gate approves",          // test name
  "description": "why this vector exists",
  "flow": { /* FlowDefinition */ },
  "channels": [ /* ChannelDefinition[] — only when the flow needs a registry */ ],
  "flows": [ /* FlowDefinition[] — resolvable nested flows */ ],
  "entryNodeId": "n-door",
  "payload": { "name": "Amal" },          // seeds the run's variables
  "shell": [                               // scripted shell results, consumed FIFO
    { "command": "expected templated command (optional assertion)",
      "exit": 0, "text": "stdout" }
  ],
  "agent": [                               // scripted agent replies, consumed FIFO
    { "prompt": "expected templated prompt (optional assertion)",
      "text": "reasoning\nVERDICT: ambiguous" }
  ],
  "gates": ["approve", "reject"],         // answers applied whenever the run suspends
  "expect": {
    "status": "done",                      // done | error | awaiting
    "error": "…",                          // exact match when status is error
    "vars": { },                           // exact final variable map
    "result": "…",                          // citizen-facing result ("" when absent)
    "visited": ["n-door", "n-gate"],      // the trace's nodeId sequence, duplicates included
    "pendingNodeId": "n-gate",            // when status is awaiting
    "pendingPrompt": "…"
  }
}
```

Harness rules:

- Effects are consumed in order; an exhausted list on a call, or a leftover
  entry after the run, fails the vector.
- A `RunContext` is provided only when `channels` or `flows` is present
  (matching how the app runs plain flows with a `null` context).
- `visited` maps the trace 1:1 — nodes that log twice (a gate that suspends
  and is then resolved; a terminal node that also logs "done") appear twice.
