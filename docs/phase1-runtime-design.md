# Phase 1: the Flowstate runtime service — design

Companion to `ROADMAP.md` (Phase 1) and its locked decisions: server runtime +
web clients, the new runtime subsumes maestro, single-tenant per deployment.

## Goal

Flows execute headlessly, durably, and concurrently on a server. The desktop
app keeps its in-app interpreter for authoring-time simulation; the server is
the only production execution path.

**Acceptance test (the whole phase in one scenario):** submit a
residence-certificate case via the HTTP API → validation action → live agent
verdict → human gate suspends the run → **the server restarts** → the task is
still pending → resolve it via the API → the run resumes and issues the
outcome → the full audit trail is retrievable and replayable.

## Architecture

One Rust service (`server/` crate at the repo root, independent of the Tauri
build) + Postgres:

- **HTTP API** (axum): submissions, case status, human tasks, flow/channel
  CRUD, audit reads.
- **Engine**: the interpreter core, a port of `app/src/lib/flow/run/run.svelte.ts`
  semantics (guarded-first edge ordering, single unconditional fall-through,
  `{{var}}` templating, `VERDICT:` parsing until agent contract v2 lands,
  1000-step guard, nested flows).
- **Worker pool**: claims due work from a Postgres job queue
  (`FOR UPDATE SKIP LOCKED`); every effect (agent call, connector) runs as a
  job with timeout, retry + backoff, and an idempotency key.
- **Timer scheduler**: wakes runs whose `timers.due_at` has passed.
- **Audit writer**: every state transition appends an event; nothing mutates
  history.

### Keeping two interpreters honest

The TS interpreter stays (studio simulation). To stop semantic drift, both
engines must pass the same **golden test vectors**: JSON files under
`spec/vectors/` (flow definition + submitted payload + scripted effect results
→ expected trace, variables, and outcome). Vitest runs them against the TS
interpreter; `cargo test` runs them against the Rust engine. A new vector is
required for every semantics change.

## Execution model

- **Case**: one submission through a door. Carries a public reference number,
  the payload, and a pointer to the flow *version* it runs under (pinned at
  submission; published flows are immutable).
- **Run**: the execution of a case (child runs for nested flows, with
  `parent_run_id`; a suspended child suspends the parent — fixes the
  interpreter's throw-on-nested-gate limitation; the demo depth-8 cap is
  replaced by a config limit).
- **Run states**: `running` → `awaiting_human` | `awaiting_timer` | `done` |
  `failed`. State is a projection of the event log; the `runs` row caches it.
- **Timer/wait node** (new node kind, Phase-1 schema work): relative
  (`wait: 60d`) or until-expression; compiles to a `timers` row, engine parks
  the run. Schema + validator + both interpreters + a vector.
- **Human gate**: durable `human_tasks` row (open → claimed → resolved), not
  an in-memory promise. Resolution is an API call; the engine resumes from
  the event log.

## Data model

> **M2 resolution:** shipped on **SQLite** (rusqlite, bundled — zero system
> dependencies, air-gap friendly) behind the `store` seam, because neither the
> dev machine nor the smallest target installs have Postgres. Postgres lands
> with M3, where the concurrent job queue actually needs `SKIP LOCKED`; the
> schema below is written as portable SQL and `server/src/store.rs` is the
> only file that changes.

| Table | Key columns |
| --- | --- |
| `flows` | `id`, `version`, `status` (draft/published), `definition` jsonb, timestamps |
| `channels` | `id`, `version`, `definition` jsonb |
| `cases` | `id`, `reference_no` (public), `flow_id`+`flow_version`, `payload` jsonb, `status` |
| `runs` | `id`, `case_id`, `parent_run_id?`, `status`, `current_node`, `vars` jsonb |
| `run_events` | `run_id`, `seq`, `kind`, `node_id`, `detail` jsonb, `hash`, `prev_hash` |
| `human_tasks` | `id`, `run_id`, `node_id`, `status`, `assignee?`, `prompt`, `decision?`, `resolved_by?`, `resolved_at?` |
| `timers` | `run_id`, `node_id`, `due_at`, `fired` |
| `jobs` | `id`, `run_id`, `kind`, `payload` jsonb, `attempts`, `run_after`, `idempotency_key` |

**Audit is a feature, not a log.** `run_events` is append-only and
hash-chained (`hash = H(prev_hash ‖ canonical(event))`). Agent events record
the backend name, model id, exact prompt, raw reply, and parsed verdict.
Replay = re-walk the chain. This is the product's "auditable, replayable,
appealable" claim, implemented.

## Agent contract v2

- `agentRef` on the node selects a backend from the server's backend registry
  (same shape as `.maestro/backends.json`) — no more hardcoded `fanar`.
- Structured output: request a constrained label set (JSON schema where the
  backend supports it; otherwise parse + one retry on malformed output).
  Replaces the bare `VERDICT:` regex.
- Per-call timeout and bounded retries; budget for `<think>` preambles
  (Fanar-2 lesson: parse after `</think>`, don't clip input).
- Escalation hook: a node-level option to route to the human gate on model
  uncertainty (logprobs where available; ensemble disagreement later), not
  only when the model volunteers "ambiguous".

## API v0

Single static bearer token for Phase 1 (real auth/RBAC is Phase 2).

```
POST /api/flows/{flowId}/doors/{doorId}/submit   → { caseId, referenceNo }
GET  /api/cases/{referenceNo}                    → status, outcome, public trace
GET  /api/tasks?status=open                      → pending human tasks
POST /api/tasks/{id}/claim                       → assign to caller
POST /api/tasks/{id}/resolve { decision, note }  → resume the run
GET  /api/runs/{id}/audit                        → full hash-chained trail
CRUD /api/flows, /api/channels                   → studio persistence (draft/publish)
```

The Tauri studio switches from local `.flowstate/` files to these endpoints in
Phase 2; the compiled maestro YAML remains available as an export artifact
from the studio, not something the server consumes.

## Current intake contract

The submission endpoint enforces a public entry door: a channel node with no
incoming edge, bound to an inbound/both UI channel. Declared `returns` fields
use the same first-declaration-wins union as door discovery. Undeclared payload
keys are rejected, including attempts to seed workflow-only variables.

Required fields default to required and reject missing/blank input. Numbers and
booleans must be JSON numbers/booleans (`0` and `false` are valid); dates must be
real `YYYY-MM-DD` dates. Omit blank optional fields instead of sending a string
for an optional number/boolean/date. Unknown field types fail closed.

**File-field contract change:** the field value is the upload ID, not a filename,
and the ID must also occur in `attachments`. Filenames remain document metadata.
All attachment IDs must be unique, exist, and be unclaimed. A case cannot silently
lose an attachment because another submission already claimed it.

Validation failures return HTTP 400 with an `error` summary and `fieldErrors`
map of field names to stable codes (`required`, `expected_string`,
`expected_number`, `expected_boolean`, `invalid_date`, `invalid_file`,
`unknown_field`, `unsupported_type`). `_attachments: invalid_attachments` reports
unavailable/duplicate uploads. The citizen surface translates these codes.

This is not applicant identity or ownership verification (#5), durable intake
before execution (#11), or full idempotency (#12). A concurrent attachment claim
is rechecked transactionally at persistence, but effects still execute before
that transaction. Authenticated drafts and authoritative prefilling remain in #7.

## Milestones

1. **M1 — deterministic spine.** Schema + engine walking action/decision/
   channel nodes headless (effects stubbed), golden vectors green on both
   interpreters. *Exit: a vector-driven flow runs via `curl`.* ✅
2. **M2 — durable gates + agent v2.** Human tasks survive restart; agent
   calls through the backend registry with structured output and timeouts.
   *Exit: the acceptance scenario minus timers.* ✅ (registry selection via
   `agentRef`, per-call timeout, audit capture of prompt/raw reply, and the
   restart acceptance test are in; **structured output and the uncertainty
   escalation hook remain open** and move to M3's scope.)
3. **M3 — timers + concurrency.** Timer node end-to-end; N concurrent runs;
   retry/backoff proven by fault injection. *Exit: kill -9 mid-run loses
   nothing.* ✅ Delivered: the `timer` node kind through schema, both engines,
   vectors, studio UI, and the durable server half (timers table + 1s
   scheduler; a timer stays unfired until its resume commits, so crashes
   re-fire it); startup recovery applies resolutions whose process died
   between reserve and apply; transient agent failures (timeout/connect/
   429/5xx) retry with exponential backoff; concurrent submits tested.
   Durability limitation: persisted cases, reserved tasks, and armed timers have
   recovery paths, but an initial submission still executes before persistence.
   Durable receipt before execution and external-effect reconciliation are
   tracked in GitHub #11 and #12; do not present these as complete crash safety.
4. **M4 — audit + API polish + the deferred hard parts.** Structured agent
   output + the uncertainty escalation hook (from M2/M3 scope); Postgres and
   the SKIP LOCKED job queue; hash-chain verification endpoint exists — add
   replay tooling; docker-compose (server + Postgres + optional vLLM).
   *Exit: the full acceptance test, scripted in CI.* ✅ Delivered:
   **structured verdicts** (`verdicts` on agent nodes: allowed set appended
   to the prompt, parsed verdict validated, one corrective retry, fail-closed
   — protocol pinned by three vectors on both engines); **replay tooling**
   (`GET /api/runs/{id}/replay` re-executes a run from nothing but its audit
   trail — the flow definition is pinned into `case_submitted`, so replay is
   immune to later edits and catches semantic tampering the hash chain also
   flags); the acceptance tests run in CI via `cargo test`.

   Still deferred, with reasons: **Postgres + SKIP LOCKED queue** (no
   Postgres/Docker on the dev machine; the store seam is ready, and the need
   arrives with multi-process workers), **uncertainty escalation hook**
   (logprobs quality must be validated against a live model — slots into the
   Phase-3 pilot integration), **docker-compose packaging** (Phase 3's
   deployment story; unverifiable locally today).

## Non-goals (Phase 1)

Web inbox/citizen UIs, login/RBAC, i18n/RTL, real connectors (notify/registry
stay log-stubs), document upload, flow migration of in-flight cases,
multi-tenancy, mining/analytics. These are Phases 2–4.

## Open questions

- Reference-number scheme (public, unguessable, per-department prefix?).
- Postgres vs SQLite for the smallest air-gapped installs (design targets
  Postgres; SQLite would forfeit `SKIP LOCKED` concurrency — revisit only if
  a pilot demands zero-dependency install).
- Where the guard/expression grammar spec lives so the TS and Rust
  implementations cite one document (`docs/channel-model.md` sibling?).
