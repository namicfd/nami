//! Writing a `.ndf` output, complete or not at all (ADR-20261217-0003, points 5 and 6).
//!
//! A layout gives every block record's data file and offset before anything is written. The
//! writer writes into `NNNNNN.ndf.partial/`, the data files first, then `blocks`,
//! `configuration.toml` and `index.toml`, syncs every file, and renames the directory to
//! `NNNNNN.ndf/`, moving an existing output of that number aside first (ADR-20261217-0001,
//! point 7). A writer made at init holds every buffer it needs, so a write does not allocate
//! (ADR-0003). The plan task `ndf-container` builds the writer here.
