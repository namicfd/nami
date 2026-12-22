//! The `viewer-core` app: the viewer of nami's outputs without a GUI (ADR-20261217-0004, point 1).
//!
//! It reads runs and their outputs through `ndf` ([`run`]), answers requests with typed arrays
//! ([`request`], [`field`]), evaluates exact solutions ([`producer`]), computes the views'
//! numbers ([`scalars`], [`compare`], [`convergence`], [`spacetime`]), and builds plot scenes
//! ([`scene`], [`axes`], [`raster`], [`colormap`]) and their SVG ([`svg`]). It depends on no
//! GUI, so it builds with the pinned toolchain alone (ADR-20261217-0002, points 1 and 3).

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
