// expect: clippy::missing_asserts_for_indexing
// Several constant indices without one length assertion before them.

/// The sum of the first three bytes.
pub fn first_three(values: &[u8]) -> u8 {
    values[0].wrapping_add(values[1]).wrapping_add(values[2])
}
