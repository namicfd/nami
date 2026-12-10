//! The mesh of nami: blocks, the pools that hold their state, and their ghost cells (ADR-0038).
//!
//! This crate uses `std` and allocates only at init (ADR-0003). `kernels` never depends on it,
//! so that a second mesh kind can share the kernels. [`block`] holds a block's layout, geometry
//! and state views, [`pool`] the fixed-capacity storage of every block's state, and [`ghost`] how
//! the ghost cells are filled.

pub mod block;
pub mod ghost;
pub mod pool;
