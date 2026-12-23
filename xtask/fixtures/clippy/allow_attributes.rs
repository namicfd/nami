// expect: clippy::allow_attributes
// `#[allow]` instead of `#[expect]`, even with a reason.

/// Silences a lint the wrong way.
#[allow(clippy::needless_return, reason = "the fixture plants it")]
pub fn silenced() -> u32 {
    return 1;
}
