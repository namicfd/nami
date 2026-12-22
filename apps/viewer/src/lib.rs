//! The `viewer` app: the gpui viewer of nami's outputs (ADR-20261217-0004, point 1).
//!
//! The tasks of the plan `viewer` fill its modules, which so far hold only their docs. The state
//! and its actions will be plain Rust ([`app`], [`script`]); gpui will only paint the scenes
//! that `viewer-core` builds ([`paint`]), one view each ([`views`]). Every state will also
//! render headlessly to PNG ([`headless`]) and write as JSON ([`snapshot`]), so that agents, who
//! cannot see a window, can test it; any view will export as SVG ([`export`]).

pub mod app;
pub mod export;
pub mod headless;
pub mod paint;
pub mod script;
pub mod snapshot;
pub mod views;
