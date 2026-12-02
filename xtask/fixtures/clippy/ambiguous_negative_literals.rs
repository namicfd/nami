// expect: ambiguous_negative_literals
// A minus that binds after the method call: `-1_i32.abs()` is -1, not 1.

/// Minus the absolute value of one.
pub fn minus_one() -> i32 {
    -1_i32.abs()
}
