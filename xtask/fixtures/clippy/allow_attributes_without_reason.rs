// expect: clippy::allow_attributes_without_reason
// A suppression without a reason.

/// Silences a lint without saying why.
#[expect(clippy::needless_return)]
pub fn silenced() -> u32 {
    return 1;
}
