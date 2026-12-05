//! The shape and geometry of a block (ADR-0038).
//!
//! Every block has the same number of cells plus ghost cells, and a uniform Cartesian block
//! stores only its origin and spacing. The task `m0-block` of
//! `docs/exec-plans/active/m0-advection/plan.md` builds it.
