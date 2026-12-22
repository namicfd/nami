//! Reading a `.ndf` output, after checking it (ADR-20261217-0003, point 7).
//!
//! Before it trusts anything, a reader checks the block table's magic, that `record_bytes` is at
//! least 32, that the counts of blocks and files match the table, that the keys are distinct and
//! in the tree's order, that each record's length is its variables' sizes, and that each data
//! file's size is the sum of its records' lengths. It refuses another major version and a
//! `[requires]` feature it does not know (ADR-20261217-0001, point 6). Each refusal names the
//! file and the fix. The plan task `ndf-container` builds the reader here.
