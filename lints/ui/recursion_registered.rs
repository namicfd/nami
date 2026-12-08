// UI test for `nami_recursion`'s registration: rustc knows its name in a lint-level
// attribute. An unregistered lint would make rustc warn here that the name is unknown.

#![deny(nami_recursion)]

fn main() {}
