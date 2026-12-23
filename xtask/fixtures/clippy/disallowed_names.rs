// expect: clippy::disallowed_names
// An abbreviation that `disallowed-names` in `clippy.toml` lists, and one of the names that clippy
// lists by default (ADR-20261223-0701).

/// The sum of a count and one.
#[must_use]
pub fn next_count(cnt: u32) -> u32 {
    let foo = 1;
    cnt.saturating_add(foo)
}
