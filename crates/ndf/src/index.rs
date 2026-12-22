//! The index of a `.ndf` output, `index.toml`: what the output holds, in nami's subset of TOML
//! (ADR-20261217-0003, point 2).
//!
//! Its sections are `[format]`, with the format's name and major and minor version, `[output]`,
//! `[problem]` and `[problem.parameters]`, `[mesh]`, one `[variable.<name>]` per variable,
//! `[blocks]`, `[files]`, `[build]`, and `[requires]` when something is required. It is written
//! with [`crate::toml`]'s values and read with [`crate::toml::parse`], leniently: a reader asks
//! for the keys it knows and ignores the others, except the features that `[requires]` names
//! (ADR-20261217-0001, point 6). The plan task `ndf-container` builds the typed index here.
