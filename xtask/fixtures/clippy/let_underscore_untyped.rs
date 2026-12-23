// expect: clippy::let_underscore_untyped
// A value dropped with `let _ =`, which does not say what it drops.

/// Returns how many values there are.
pub fn count(values: &[u8]) -> usize {
    values.len()
}

/// Counts the values, and drops the count.
pub fn discard(values: &[u8]) {
    let _ = count(values);
}
