// UI test for `nami_unbounded_for`'s registration: rustc knows its name in a lint-level
// attribute. An unregistered lint would make rustc warn here that the name is unknown.

#![deny(nami_unbounded_for)]

fn main() {}
