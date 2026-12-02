//! Orchestration for nami: the control plane (`TIGER_STYLE.md`, Performance).
//!
//! The crate holds no code yet. It is where all allocation will happen, so that nothing allocates
//! after initialisation (ADR-0003), and where the time loop will call into the allocation-free
//! kernels in `kernels`. What it will hold, and in which order it is built, is planned in
//! `docs/exec-plans/active/m0-advection/plan.md`.
