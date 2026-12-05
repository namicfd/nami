//! The `taskui` app: a gpui board of nami's plans and claims (ADR-20261201-2115).
//!
//! The state is plain Rust ([`board`]); gpui only draws it ([`view`]). Every board also renders
//! headlessly to an image ([`headless`]), so that agents, who cannot see a window, can test it.

pub mod board;
pub mod headless;
pub mod view;
