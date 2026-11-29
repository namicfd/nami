// expect: clippy::float_cmp_const
// Exact equality between a float and a named constant.

/// A named float.
pub const THRESHOLD: f64 = 0.5;

/// True if `value` equals the constant.
pub fn at_threshold(value: f64) -> bool {
    value == THRESHOLD
}
