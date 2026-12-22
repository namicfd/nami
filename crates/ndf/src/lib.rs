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
//! [`toml`] reads and writes the subset, and the solver's configuration is read through it
//! already. The container's modules are declared for the plan tasks that build them
//! (`ndf-container`, then `outputs-checkpoint` in the solver): [`index`] and [`blocks`] handle
//! two of a `.ndf` directory's files, the text that says what an output holds and the table
//! that says where each block's record lies; [`write`] and [`read`] write and read a whole
//! output, and [`listing`] lists a run's outputs.

pub mod blocks;
pub mod index;
pub mod listing;
pub mod read;
pub mod toml;
pub mod write;
