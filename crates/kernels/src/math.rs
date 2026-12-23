//! The only entry point for non-elementary math functions (ADR-0005).
//!
//! `core` has no `sqrt` and similar functions on stable Rust, and the `std` versions call the
//! platform libm, whose results differ between platforms. Every function here wraps the pure-Rust
//! `libm` crate and asserts its domain, so that an invalid argument fails loudly instead of
//! producing a NaN that travels through the solver.
//!
//! Add a wrapper here when a kernel first needs a function; do not call `libm` directly.

/// Square root of a non-negative, finite value. Correctly rounded on every platform.
#[must_use]
pub fn sqrt(value: f64) -> f64 {
    assert!(value.is_finite(), "sqrt argument must be finite");
    assert!(value >= 0.0, "sqrt argument must be non-negative");
    let root = libm::sqrt(value);
    assert!(root >= 0.0, "sqrt result must be non-negative");
    root
}

/// Natural logarithm of a positive, finite value, subnormal ones included. The bits are those of
/// `libm::log` on every platform, whose result need not be the correctly rounded one.
#[must_use]
pub fn log(value: f64) -> f64 {
    assert!(value.is_finite(), "log argument must be finite, got {value}");
    assert!(value > 0.0, "log argument must be positive, got {value}");
    let logarithm = libm::log(value);
    assert!(logarithm.is_finite(), "log result must be finite, got {logarithm}");
    logarithm
}

/// The smaller of two finite values, `first` when they compare equal.
///
/// `f64::min` is banned (ADR-0033, point 5): it returns the other argument for a NaN, which hides
/// the NaN, and may return either zero for `+0.0` and `-0.0`. This one asserts that both
/// arguments are finite, and returns `first` for equal arguments, so `min(-0.0, 0.0)` is `-0.0`
/// and `min(0.0, -0.0)` is `+0.0` on every platform.
///
/// # Symmetric
///
/// The smaller of two values is the same value whichever comes first. The order only picks which
/// of two equal arguments is returned, `+0.0` or `-0.0`, and that choice is the caller's.
#[must_use]
pub fn min(first: f64, second: f64) -> f64 {
    assert!(first.is_finite(), "min's first argument must be finite, got {first}");
    assert!(second.is_finite(), "min's second argument must be finite, got {second}");
    if second < first { second } else { first }
}

/// The larger of two finite values, `first` when they compare equal.
///
/// `f64::max` is banned (ADR-0033, point 5), for the reasons [`min`] gives. This one asserts that
/// both arguments are finite, and returns `first` for equal arguments, so `max(-0.0, 0.0)` is
/// `-0.0` and `max(0.0, -0.0)` is `+0.0` on every platform.
///
/// # Symmetric
///
/// The larger of two values is the same value whichever comes first. The order only picks which
/// of two equal arguments is returned, `+0.0` or `-0.0`, and that choice is the caller's.
#[must_use]
pub fn max(first: f64, second: f64) -> f64 {
    assert!(first.is_finite(), "max's first argument must be finite, got {first}");
    assert!(second.is_finite(), "max's second argument must be finite, got {second}");
    if second > first { second } else { first }
}

#[cfg(test)]
mod tests {
    use super::{log, max, min, sqrt};

    // Goal: for two equal zeros, the result is the first argument, bit for bit, so that the sign
    // of a zero result does not depend on the platform (ADR-0033, point 5).
    #[test]
    fn max_of_equal_zeros_is_the_first_argument() {
        let (positive, negative) = (0.0_f64.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(max(0.0, -0.0).to_bits(), positive, "max(+0, -0) is +0");
        assert_eq!(max(-0.0, 0.0).to_bits(), negative, "max(-0, +0) is -0");
        assert_eq!(min(0.0, -0.0).to_bits(), positive, "min(+0, -0) is +0");
        assert_eq!(min(-0.0, 0.0).to_bits(), negative, "min(-0, +0) is -0");
    }

    // Goal: unequal arguments give the smaller and the larger, whichever comes first.
    #[test]
    fn min_and_max_select_by_value() {
        assert_eq!(min(1.5, -2.0).to_bits(), (-2.0_f64).to_bits(), "the second is smaller");
        assert_eq!(min(-2.0, 1.5).to_bits(), (-2.0_f64).to_bits(), "the first is smaller");
        assert_eq!(max(1.5, -2.0).to_bits(), 1.5_f64.to_bits(), "the first is larger");
        assert_eq!(max(-2.0, 1.5).to_bits(), 1.5_f64.to_bits(), "the second is larger");
    }

    // Goal: a NaN argument fails at the call, instead of vanishing as `f64::max` lets it.
    #[test]
    #[should_panic(expected = "max's second argument must be finite")]
    fn max_rejects_nan() {
        let larger = max(1.0, f64::NAN);
        unreachable!("max must panic, not return {larger}");
    }

    // Goal: an infinite argument fails too: a kernel's values are finite.
    #[test]
    #[should_panic(expected = "min's first argument must be finite")]
    fn min_rejects_infinity() {
        let smaller = min(f64::NEG_INFINITY, 1.0);
        unreachable!("min must panic, not return {smaller}");
    }

    // Goal: exact squares give exact roots (IEEE sqrt is correctly rounded).
    #[test]
    fn sqrt_of_exact_squares_is_exact() {
        assert_eq!(sqrt(0.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(sqrt(2.25).to_bits(), 1.5_f64.to_bits());
        assert_eq!(sqrt(1.0e300).to_bits(), 1.0e150_f64.to_bits());
    }

    // Goal: the negative space is asserted; a negative argument is a programmer error.
    #[test]
    #[should_panic(expected = "sqrt argument must be non-negative")]
    fn sqrt_rejects_negative_arguments() {
        let root = sqrt(-1.0);
        unreachable!("sqrt must panic, not return {root}");
    }

    // Goal: a NaN argument fails at the call, not three kernels later.
    #[test]
    #[should_panic(expected = "sqrt argument must be finite")]
    fn sqrt_rejects_nan() {
        let root = sqrt(f64::NAN);
        unreachable!("sqrt must panic, not return {root}");
    }

    // Goal: the wrapper returns `libm::log`'s bits unchanged, over the whole domain. Method:
    // compare the bits at both ends of the domain, in the subnormals, around 1, where the
    // logarithm changes sign, and between; and pin log(1), which is exactly +0.
    #[test]
    fn log_is_libms_log_bitwise() {
        let around_one = [1.0 - f64::EPSILON / 2.0, 1.0, 1.0 + f64::EPSILON];
        let ends = [f64::from_bits(1), f64::MIN_POSITIVE, f64::MAX];
        let between = [1.0e-300, 1.0e-16, 0.1, 0.5, 2.0, 10.0, 1024.0, 1.0e22];
        for value in around_one.into_iter().chain(ends).chain(between) {
            assert_eq!(log(value).to_bits(), libm::log(value).to_bits(), "the log of {value:e}");
        }
        assert_eq!(log(1.0).to_bits(), 0.0_f64.to_bits(), "log(1) is +0");
        assert!(log(0.5) < 0.0, "a value below 1 has a negative logarithm");
        assert!(log(2.0) > 0.0, "a value above 1 has a positive logarithm");
    }

    // Goal: zero, whose logarithm is not finite, is outside the domain.
    #[test]
    #[should_panic(expected = "log argument must be positive")]
    fn log_rejects_zero() {
        let logarithm = log(0.0);
        unreachable!("log must panic, not return {logarithm}");
    }

    // Goal: a NaN argument fails at the call.
    #[test]
    #[should_panic(expected = "log argument must be finite")]
    fn log_rejects_nan() {
        let logarithm = log(f64::NAN);
        unreachable!("log must panic, not return {logarithm}");
    }
}
