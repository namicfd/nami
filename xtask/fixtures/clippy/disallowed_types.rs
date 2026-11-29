// expect: clippy::disallowed_types
// One use of each type that `disallowed-types` in clippy.toml bans.

/// The number of entries in each hashed collection.
pub fn sizes(
    map: &std::collections::HashMap<u32, u32>,
    set: &std::collections::HashSet<u32>,
) -> (usize, usize) {
    (map.len(), set.len())
}
