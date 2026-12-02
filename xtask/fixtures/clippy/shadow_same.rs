// expect: clippy::shadow_same
// A name rebound to itself.

/// Returns `value`, by way of a name shadowed by itself.
pub fn same(value: u32) -> u32 {
    let value = value;
    value
}
