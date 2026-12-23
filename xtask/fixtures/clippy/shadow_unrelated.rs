// expect: clippy::shadow_unrelated
// A name rebound to a value that has nothing to do with the old one.

/// Returns `right`, by way of a shadowed name.
pub fn second(left: u32, right: u32) -> u32 {
    let value = left;
    let value = right;
    value
}
