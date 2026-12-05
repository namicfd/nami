//! Typed row access into a structure-of-arrays block (ADR-0043).
//!
//! Kernels will read and write a block one row at a time through the stencils here, never by
//! indexing a slice. The task `m0-rows` of `docs/exec-plans/active/m0-advection/plan.md`
//! builds it.
