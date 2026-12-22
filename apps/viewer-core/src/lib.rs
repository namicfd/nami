//! The `viewer-core` app: the viewer of nami's outputs without a GUI (ADR-20261217-0004, point 1).
//!
//! It depends on no GUI, so it builds with the pinned toolchain alone (ADR-20261217-0004,
//! point 1). The tasks of the plan `viewer` fill its modules, and one whose task has not landed
//! holds only its doc: it is to read runs and their outputs through `ndf` ([`run`]), answer
//! requests with typed arrays ([`request`], [`field`]), evaluate exact solutions ([`producer`]),
//! compute the views' numbers ([`scalars`], [`compare`], [`convergence`], [`spacetime`]), and build
//! plot scenes ([`scene`], [`axes`], [`raster`], [`colormap`]) and their SVG ([`svg`]).

pub mod axes;
pub mod colormap;
pub mod compare;
pub mod convergence;
pub mod field;
pub mod producer;
pub mod raster;
pub mod request;
pub mod run;
pub mod scalars;
pub mod scene;
pub mod spacetime;
pub mod svg;
