//! The output container of nami, `.ndf`, and the subset of TOML that its index and the
//! solver's configuration are written in (ADR-20261217-0001, ADR-20261217-0003).
//!
//! The solver writes its outputs through this crate, and the viewer and later the remote server
//! read them through it, so it depends on `base` at most and on no other nami crate
//! (ADR-20261217-0002, point 1). It uses `std`, since it does file I/O. Its reader may allocate:
//! only readers outside the time loop use it. The solver's writers allocate only at init
//! (ADR-0003).
//!
//! [`toml`] reads and writes the subset. A `.ndf` directory's parts are [`index`], the text that
//! says what an output holds, and [`blocks`], the table that says where each block's record
//! lies; [`write`] and [`read`] write and read a whole output, and [`listing`] lists a run's
//! outputs.

pub mod blocks;
pub mod index;
pub mod listing;
pub mod read;
pub mod toml;
pub mod write;
