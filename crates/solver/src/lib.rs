//! Orchestration for nami: the control plane (`TIGER_STYLE.md`, Performance).
//!
//! The modules are empty yet. What each will hold, and in which order it is built, is planned in
//! `docs/exec-plans/active/m0-advection/plan.md`.

pub mod build_fields;
pub mod cli;
pub mod config;
pub mod diagnostics;
pub mod output;
pub mod problem;
pub mod restart;
pub mod time_loop;
