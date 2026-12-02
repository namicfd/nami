// expect: clippy::absolute_paths
// A path written out from its crate root, instead of an imported name.

/// Returns the larger of `left` and `right`, by way of a path written out in full.
pub fn larger(left: u32, right: u32) -> u32 {
    std::cmp::max(left, right)
}
