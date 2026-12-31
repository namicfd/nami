//! Numerical kernels for nami.
//!
//! This crate is `no_std` and links neither `std` nor `alloc` outside its tests, so that it does
//! not allocate (ADR-0003). The bare-metal build (`//bazel:bare_metal`) rejects `std` in the
//! library; tidy's `alloc-free-crate` ban rejects `extern crate alloc` and `alloc::` paths, on
//! the host too. Every kernel is bitwise deterministic across platforms (ADR-0005).
#![cfg_attr(not(test), no_std)]
#![warn(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc
)]
#![doc(test(attr(deny(warnings))))]

pub mod advection;
pub mod burgers;
pub mod coordinates;
pub mod euler;
pub mod exact_sum;
pub mod integrator;
pub mod limiter;
pub mod math;
pub mod reconstruct;
pub mod reduce;
pub mod riemann;
pub mod shallow_water;
pub mod source;
pub mod system;
pub mod update;
