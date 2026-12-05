//! The mesh of nami: blocks, the pools that hold their state, and their ghost cells (ADR-0038).
//!
//! This crate uses `std` and allocates only at init (ADR-0003). `kernels` never depends on it,
//! so that a second mesh kind can share the kernels. The modules are empty yet; what each will
//! hold is planned in `docs/exec-plans/active/m0-advection/plan.md`.

pub mod block;
pub mod ghost;
pub mod pool;
