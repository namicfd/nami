//! Diagnostics: per-step JSON Lines and one-line error messages (ADR-0041).
//!
//! They are written without allocating after init (ADR-0003). The task `m0-diagnostics` of
//! `docs/exec-plans/active/m0-advection/plan.md` builds them.
