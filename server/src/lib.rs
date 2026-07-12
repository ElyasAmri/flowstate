//! Flowstate runtime service (Phase 1, milestone M1).
//!
//! The deterministic flow engine: a faithful Rust port of the in-app TS
//! interpreter (`app/src/lib/flow/run/run.svelte.ts` + `run/expr.ts`). Both
//! engines are locked to the same semantics by the golden vectors in
//! `spec/vectors/` — any behaviour change must land there first. Durable
//! execution (Postgres, queue, timers, API) builds on this core; see
//! `docs/phase1-runtime-design.md`.

pub mod api;
pub mod effects;
pub mod engine;
pub mod executor;
pub mod expr;
pub mod model;
pub mod notify;
pub mod store;
