//! The finished outputs of a run: each output's `<run>/<name>/NNNNNN.ndf/` directories in number
//! order, and the `scalars` files `<run>/<name>.jsonl` (ADR-20261217-0001, points 2 and 7).
//!
//! It lists only names that end in `.ndf`, so never a `.partial` or `.old` directory that a
//! writer has not finished or is replacing. The plan task `ndf-container` builds the listing
//! here.
