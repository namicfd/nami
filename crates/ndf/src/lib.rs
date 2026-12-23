//! The output container of nami, `.ndf`, and the subset of TOML that its index and the
//! solver's configuration are written in (ADR-20261217-0001, ADR-20261217-0003).
//!
//! It is the crate through which the solver is to write its outputs, and the viewer and later
//! the remote server to read them. The apps may depend on it and `solver` stays out of every
//! app (ADR-20261217-0002, point 1), so it depends on `base` at most and on no other nami crate
//! (`docs/exec-plans/active/outputs/plan.md`, Rules for every task). It is a `std` crate, for
//! the file I/O that the container's writer and reader do. Its reader may allocate: only
//! readers outside the time loop use it. The solver's writers allocate only at init (ADR-0003).
//!
//! [`toml`] reads and writes the subset, and the solver's configuration is read through it. The
//! container's modules: [`names`] names a run's outputs and the files of an output time;
//! [`index`] and [`blocks`] handle two of those files, the text that says what an output holds
//! and the table that says where each block's record lies; [`mod@write`] and [`read`] write and
//! read a whole output time, [`listing`] lists a run's finished outputs, and [`error`] holds
//! the errors they all return.
#![warn(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc
)]
#![doc(test(attr(deny(warnings))))]

pub mod blocks;
pub mod error;
pub mod index;
pub mod listing;
pub mod names;
pub mod read;
pub mod toml;
pub mod write;
