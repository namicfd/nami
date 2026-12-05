//! Time integrators as tables of stages (ADR-0037).
//!
//! The low-storage 3S* stage tables, forward Euler and the row kernel that combines the
//! registers will live here. The task `m0-integrator` of
//! `docs/exec-plans/active/m0-advection/plan.md` builds them.
