// expect: clippy::unwrap_used
// `unwrap()` outside a test.

/// The first byte, or a panic.
pub fn first(values: &[u8]) -> u8 {
    *values.first().unwrap()
}
