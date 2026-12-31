//! The mesh of nami: blocks, the pools that hold their state, and their ghost cells (ADR-0038).
//!
//! This crate uses `std` and allocates only at init (ADR-0003). `kernels` never depends on it,
//! so that a second mesh kind can share the kernels. [`block`] holds a block's layout, geometry
//! and state views, [`pool`] the fixed-capacity storage of every block's state, [`ghost`] how the
//! ghost cells are filled, [`tree`] which blocks cover the domain and which of them touch, and
//! [`team`] the threads that share the blocks out and what they share.
#![warn(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc
)]
#![doc(test(attr(deny(warnings))))]

pub mod block;
pub mod ghost;
pub mod pool;
pub mod team;
pub mod tree;
