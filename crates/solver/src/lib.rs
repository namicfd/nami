//! Orchestration for nami: the control plane (`TIGER_STYLE.md`, Performance).
//!
//! What each module holds, and in which order it is built, is planned in
//! `docs/exec-plans/active/m0-advection/plan.md`, for [`advection`] in its task `m0-cli`, for
//! [`burgers`] in
//! `docs/exec-plans/active/m1-burgers/plan.md`, task `m1-example`, for [`euler`] in
//! `docs/exec-plans/active/m2-euler/plan.md`, task `m2-example`, and for [`shallow`] in
//! `docs/exec-plans/active/m3-shallow-water/plan.md`, task `m3-example`.
#![warn(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc
)]
#![doc(test(attr(deny(warnings))))]

pub mod advection;
pub mod build_fields;
pub mod burgers;
pub mod cast;
pub mod cli;
pub mod config;
pub mod diagnostics;
pub mod euler;
pub mod output;
pub mod problem;
pub mod reduction;
pub mod restart;
pub mod shallow;
pub mod time_loop;

/// Counts allocations in the solver's unit-test binary, so that
/// `alloc_guard::assert_no_allocations` sees them in every module's tests (ADR-0003).
///
/// A binary has one global allocator, so it is declared here, at the crate root, once.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: alloc_guard::CountingAllocator = alloc_guard::CountingAllocator;
