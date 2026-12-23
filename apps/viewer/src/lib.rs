//! The `viewer` app: the gpui viewer of nami's outputs (ADR-20261217-0004, point 1).
//!
//! The state and its actions are plain Rust ([`app`], [`script`]); gpui only paints the scenes
//! that `viewer-core` builds ([`window`], [`paint`]). Every state also renders headlessly to PNG
//! ([`headless`]) and writes as JSON ([`snapshot`]), so that agents, who cannot see a window, can
//! test it; any view exports as SVG ([`export`]). On a desktop, [`window::open`] shows the view
//! in a window.
//!
//! The views so far are the test scene in [`app`], [`views::profile`], [`views::scalars`] and
//! [`views::compare`]. The other modules of [`views`] hold only their docs until a task of the plan
//! `viewer` fills each with its view.

pub mod app;
#[cfg(target_os = "linux")]
pub mod display;
pub mod export;
mod frame;
pub mod headless;
pub mod paint;
pub mod script;
pub mod snapshot;
pub mod views;
pub mod window;
