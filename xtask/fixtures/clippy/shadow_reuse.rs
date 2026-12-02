// expect: clippy::shadow_reuse
// A name rebound to a value computed from the old one, to refine the same quantity.

/// Returns `value` plus one, by way of a name shadowed by its next stage.
pub fn next(value: u32) -> u32 {
    let value = value + 1;
    value
}
