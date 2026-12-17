// UI test for `nami_generated_indirection`'s registration: rustc knows its name in a lint-level
// attribute. An unregistered lint would make rustc warn here that the name is unknown.

#![deny(nami_generated_indirection)]

fn main() {}
