// UI test for `nami_float_reduction`'s registration: rustc knows its name in a lint-level
// attribute. An unregistered lint would make rustc warn here that the name is unknown.

#![deny(nami_float_reduction)]

fn main() {}
