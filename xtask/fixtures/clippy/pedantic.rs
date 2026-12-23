// expect: clippy::must_use_candidate
// A lint of the pedantic group stands for the group: a pure public function without
// `#[must_use]`.

/// Doubles a number.
pub fn double(value: u32) -> u32 {
    value.wrapping_mul(2)
}
