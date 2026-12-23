// expect: clippy::mod_module_files
// A module in a `mod.rs` file, not in a file named after it: the test plants this fixture as
// `src/mod_module_files/mod.rs`.

/// Only the file's name is wrong.
pub const ANSWER: u32 = 42;
