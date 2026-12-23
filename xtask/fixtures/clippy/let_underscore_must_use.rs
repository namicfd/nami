// expect: clippy::let_underscore_must_use
// A `#[must_use]` result bound to `_`.

/// A value that must be used.
#[must_use]
pub fn answer() -> u32 {
    42
}

/// Throws the answer away.
pub fn discard() {
    let _ = answer();
}
