//! The block table of a `.ndf` output, the file `blocks` (ADR-20261217-0003, point 3).
//!
//! The eight bytes `NDFBLOCK`, then one record per block in the tree's order, `record_bytes`
//! each. In version 1.0 a record is 32 bytes, little-endian: the block's Morton key, its data
//! file, its offset in that file and its length in bytes, each a `u64`. A reader steps by
//! `record_bytes` and skips the bytes after the fields it knows. The plan task `ndf-container`
//! builds the table's encoder and decoder here.
