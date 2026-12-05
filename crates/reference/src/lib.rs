//! Numerical references for nami (ADR-0007).
//!
//! The modules hold no references yet. Exact Riemann solvers, manufactured solutions, the
//! convergence-order harness, invariant checkers and reference data are planned to live here,
//! starting with `docs/exec-plans/active/m0-advection/plan.md`. This crate is code-owned: every
//! change needs a human review (ADR-0008). A reference lands before the feature it tests, and is
//! written by a different agent session from the one implementing that feature.
//!
//! Every reference is to be anchored to something outside the agent swarm: published tables
//! (Toro), generated source terms (from a planned generator, `tools/reference-gen/`, with
//! `SymPy`), or independent reference data (`PyClaw`) with a provenance file.
//!
//! It depends on nothing but `base`, so that it shares no code with what it checks beyond the
//! index types (`xtask/tests/crate_graph.rs` checks it).

pub mod advection;
pub mod checks;
pub mod combinations;
pub mod contract;
pub mod thresholds;
