# Flowstate product roadmap

## Active startup work

Track implementation in [the pilot backlog](https://github.com/ElyasAmri/flowstate/issues/25).
The [first-pilot packet](docs/first-pilot.md) defines the proposed university
service, discovery questions, policy worksheet, integration prerequisites, and
baseline measurement protocol. No customer or institutional policy is yet agreed.

The server runtime, web intake/inbox, publication, uploads, notifications, and
selected restart/replay paths now exist. Real institutional integration,
verified applicant identity, correction loops, and pilot operational evidence
remain gaps. The phases below are historical planning context, not a current
completion checklist or delivery commitment.

---

## Decisions (locked 2026-07-12)

1. **Product shape: server runtime + web clients.** A headless runtime
   service with a web bureaucrat inbox and citizen page; the existing Tauri
   app remains the policy-maker studio, pointed at the server API instead of
   local files.
2. **Maestro: the new runtime subsumes it.** The Phase-1 service is the one
   execution path (porting the in-app interpreter's semantics). The YAML
   compile stays as an export/debug artifact only. Maestro remains dev
   tooling (the vendored, debug-only `/ext` bridge), not a product
   dependency.
3. **Tenancy: single-tenant per deployment.** One installation per
   department/ministry (docker-compose, optionally air-gapped with
   self-hosted Fanar). Multi-tenancy revisited after the pilot.

Design for the Phase-1 runtime: `docs/phase1-runtime-design.md`.

---

## Phase 0 — Foundations (1–2 weeks)

Goal: a repo a stranger can build, with the demo scaffolding out of the way.

- Split demo assets from product code: `presentation/`, `video/`, `crc/`,
  `demo/` move to a separate repo or clearly-marked archive dir. `eval/` stays
  (it's real validation) but is marked non-product.
- Remove the `maestro-tauri-connect` path dependency (vendor it, publish it, or
  drop the bridge entirely — it's demo remote-control, not product).
- Kill or gate `run_shell`: no arbitrary shell from flow definitions. Interim:
  an explicit allowlist + no shell-string templating of run variables
  (pass args as argv, not interpolated strings).
- Rotate every key in `.env.local`; move the RunPod URL out of
  `eval/run_fanar.py`.
- CI (GitHub Actions): typecheck, vitest, cargo test, frontend + Rust build on
  every push. Multi-OS matrix can wait.
- Strip demo seams behind a flag: seeded fixtures, pre-filled forms, canned
  off-Tauri agent replies (`RunPanel.svelte`), the `greet` scaffold button.

**Exit:** fresh clone → `npm install` → build + all tests green in CI, no
sibling checkout, no live keys on disk.

---

## Phase 1 — The runtime service (4–6 weeks) — the actual product

Goal: flows execute headlessly, durably, concurrently, on a server. This phase
is the moat; do not parallelize it with UI work until the API stabilizes.

**Runtime engine** (port of `run/run.svelte.ts` semantics — its core is already
pure; Rust server is the natural home given the existing crate):

- Durable runs: every state transition persisted (Postgres). A run survives
  server restart; a suspended human gate is a row, not an object.
- Concurrency: N runs in flight; work-queue execution, no animation delays.
- Retries + timeouts on all effects (agent calls, connectors).
- **Timer/wait node kind** — new in schema, compiler, validator, and engine.
  Government flows are mostly waiting ("60 days to pay, then penalty"); the
  engine must sleep cheaply and wake reliably.
- Nested flows that suspend correctly through the parent (fixes the
  throw-on-nested-gate limitation; remove the demo depth-8 cap).

**Data model** (design audit and runs together — audit is a feature, not a log):

- Tables: flows (versioned), channels, runs, cases, human_tasks, audit_events.
- Audit events are append-only and hash-chained; every agent step records the
  exact prompt, raw model reply, backend + model id, and parsed verdict.
  Replay = re-walk the audit trail. This is the "auditable, appealable" claim,
  built.

**Agent contract v2:**

- Honor `agentRef`: per-node backend/model selection (today `run_agent`
  hardcodes `fanar`).
- Structured output instead of `VERDICT:` regex — constrained label set,
  reject/retry on parse failure.
- Escalation hook: route to human gate on model uncertainty (logprobs or
  ensemble disagreement), not only when the model volunteers "ambiguous".

**API** (the contract the Phase-2 clients build on):

- Submit payload to a door → case id.
- Query case status by id.
- List / claim / resolve human tasks.
- CRUD flows + channels (the studio switches from local files to this).

**Exit:** the residence-certificate flow runs end-to-end with no UI attached:
`curl` submits a case → validation → live Fanar verdict → gate suspends →
**server restarts** → task still pending → resolve via API → outcome issued →
full replayable audit trail retrievable. That restart-mid-gate test is the
acceptance test for the whole phase.

---

## Phase 2 — The three surfaces + identity (5–6 weeks)

Goal: three roles on three machines. Can start once the Phase-1 API is stable,
and the two web surfaces can be built in parallel.

**Bureaucrat inbox (web):**

- Persistent queue with assignment/claiming; case view showing the evidence and
  the agent's reasoning; decision form (approve / reject / request-more-info —
  richer than the demo's two buttons); full audit view per case.
- Notification that work exists (email first).

**Citizen surface (web, Arabic/RTL from day one):**

- Submission form generated from the door channel's field schema (the typed
  fields + defaults already exist — reuse them as the form spec).
- File/document upload on payloads (schema + storage + serving to the inbox).
- Case status lookup by reference number.
- Outbound notifications: the first real connector — email/SMS via one provider
  — replacing the `ch-notify` log stub.

**Studio:**

- Point the existing editor at the server API instead of local `.flowstate/`
  files.
- Flow lifecycle: draft vs. published, version history; a published flow is
  immutable, cases pin the version they started on.
- Dry-run/simulation: run a draft against sample payloads (the in-app
  interpreter finds its second life here — it's the perfect simulator).

**Auth & roles:**

- Login + RBAC: admin / policy maker / bureaucrat. Citizens: minimal identity
  (email or phone OTP) — national eID is a Phase-4 connector, but leave the seam.
- i18n framework in all UIs (en/ar), RTL layout tested.

> **Progress:** the two web surfaces (Arabic-first citizen page, bureaucrat
> inbox), login/RBAC with server-side identity attribution, and flow
> versioning are done and verified. Published versions are immutable; running
> cases stay pinned to the version they started on; citizens only ever see
> published flows; the studio deploys (push + publish) to a server from a
> Deploy panel. Remaining in this phase: citizen OTP identity, document
> upload, the notification connector, and dry-run simulation. (Full
> studio-editing-over-server-API was replaced by the deploy model: author
> locally, deploy explicitly — revisit if multi-author editing is needed.)
> The notification connector is in: an optional contact on submission,
> durable notification rows with backoff, delivered as structured JSON to a
> webhook gateway (the shape SMS/email providers consume). Remaining:
> citizen OTP identity and dry-run simulation. Document upload is in:
> file fields upload scans (image/pdf, size-capped), attach to the case, and
> render inline in the inbox.

**Exit:** the full demo scenario, for real: citizen submits with a document on
one machine, agent classifies, bureaucrat gets notified and decides on another
machine, citizen sees status change and receives the decision letter — all
surviving restarts, all in the audit log, all in Arabic.

---

## Phase 3 — Pilot (4–6 weeks, calendar-dependent)

Goal: one real flow, one friendly department, real users. Sales/partnership
work starts *during* Phase 2, not after.

- Pick the pilot flow and build **only** the connectors it needs (likely: one
  registry lookup + the notification connector from Phase 2). Resist building a
  connector framework before the second connector exists.
- Document parsing for evidence: vision-capable model call or OCR→text into the
  agent node (the pitch's "reads uploaded proofs", made real).
- Deployment story: docker-compose (server + Postgres + optional vLLM/Fanar),
  documented air-gapped install. The one-file model swap is a genuine
  differentiator for government — productize it.
- Ops minimum: backups, structured logs, metrics, error alerting, an admin
  view of stuck runs with manual retry/cancel.
- Analytics v1: cases/day, % auto-resolved vs. escalated, time-to-decision,
  where cases pile up. (Also the data feed for the Phase-4 improvement loop.)
- Data-protection review for the pilot jurisdiction: retention, PII in audit
  logs and prompts, citizen access to their own record.

**Exit:** pilot department processing real applications; baseline vs. Flowstate
cycle-time numbers you can put in front of the next customer.

---

## Phase 4 — The differentiators (post-pilot)

In rough priority order; re-rank against pilot feedback.

1. **In-flight migration**: what happens to open cases when a flow is updated —
   version pinning is Phase 2; guided migration is the durable competitive
   feature no low-code competitor does well.
2. **Improvement loop productized**: exception batches → agent-proposed flow
   updates → policy-maker gate → new version. (Validated in eval; make it a
   button, fed by Phase-3 analytics.)
3. **Discovery/mining in-product**: import an event log → draft flow appears in
   the studio (today: `eval/` scripts).
4. **eID connector** for the pilot country + payment connector when a paid
   service demands it.
5. **Hotline / speech channel** (Arabic dialect intake as its own flow).
6. **Confidence-calibrated escalation** at scale: measured escalation precision,
   tunable thresholds per flow.
7. **Multi-department / multi-tenant** if the deployment model demands it.

---

## Explicitly deferred (so nobody builds them by accident)

- Payments, eID before a pilot demands them.
- Languages beyond Arabic/English.
- A connector marketplace / plugin SDK.
- Mobile apps (citizen surface is responsive web until pull exists).
- Multi-tenant SaaS control plane (single-tenant deployments until then).

## Standing risks to keep visible

- **Eval datasets**: BPI 2020 is CC BY-NC; Road-Traffic (4TU terms) and
  Arabic-LJP licenses unresolved. Fine for research; verify before any
  commercial marketing claim built on them.
- **Fanar dependency**: no structured output, no confidence signal, always-on
  `<think>`. Mitigations exist in the harness; track Fanar API evolution and
  keep the backend-swap escape hatch tested against at least one other model.
- **Sales cycle**: government procurement is slower than any engineering phase
  above — start the pilot conversation now, during Phase 0/1.
