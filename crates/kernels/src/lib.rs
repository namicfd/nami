//! Numerical kernels for nami.
//!
//! This crate is `no_std` and does not link `alloc`, so it never allocates (ADR-0003). The
//! compiler rejects only `std` here: tidy's `alloc-free-crate` ban rejects `extern crate alloc`
//! and `alloc::` paths. Every kernel is bitwise deterministic across platforms (ADR-0005).
#![cfg_attr(not(test), no_std)]

pub mod advection;
pub mod coordinates;
pub mod integrator;
pub mod math;
pub mod reconstruct;
pub mod reduce;
pub mod riemann;
pub mod system;
pub mod update;
