//! Core types shared by every nami crate.
//!
//! This crate is `no_std` without `alloc`, so the numerical kernels can depend on it
//! (ADR-0003).
#![cfg_attr(not(test), no_std)]
#![warn(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc
)]
#![doc(test(attr(deny(warnings))))]

pub mod index;
pub mod morton;
pub mod rows;
