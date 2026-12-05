//! `Solver::init` and the time loop: the phases of a step and the time step (ADR-0038).
//!
//! All allocation happens in `Solver::init` (ADR-0003). The task `m0-time-loop` of
//! `docs/exec-plans/active/m0-advection/plan.md` builds it.
