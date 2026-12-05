//! The fixed-capacity pool that holds the blocks' state (ADR-0038).
//!
//! It is sized at init and never grows, so the time loop does not allocate (ADR-0003). The
//! task `m0-block` of `docs/exec-plans/active/m0-advection/plan.md` builds it.
