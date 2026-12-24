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

/// The arguments of [`pow`], named so that a caller cannot swap them unnoticed.
#[derive(Clone, Copy, Debug)]
pub struct Power {
    /// The number that is raised to a power: positive and finite.
    pub base: f64,
    /// The power it is raised to: finite, of either sign.
    pub exponent: f64,
}

/// `base` to the power of `exponent`, for a positive, finite base and a finite exponent. The bits
/// are those of `libm::pow` on every platform, whose result need not be the correctly rounded one.
///
/// A power too large for an `f64` fails here instead of returning an infinity. One too small
/// rounds to a subnormal number or to `+0.0`, as IEEE arithmetic does.
#[must_use]
pub fn pow(Power { base, exponent }: Power) -> f64 {
    assert!(base.is_finite(), "pow base must be finite, got {base}");
    assert!(base > 0.0, "pow base must be positive, got {base}");
    assert!(exponent.is_finite(), "pow exponent must be finite, got {exponent}");
    let power = libm::pow(base, exponent);
    assert!(power.is_finite(), "pow result must be finite, got {base} to the power {exponent}");
    assert!(power >= 0.0, "pow result must be non-negative, got {power}");
    power
}

/// ln(1 + `value`) for a finite value above −1, without the rounding of the sum, so that a small
/// value keeps all its digits. The bits are those of `libm::log1p` on every platform, whose result
/// need not be the correctly rounded one.
#[must_use]
pub fn log1p(value: f64) -> f64 {
    assert!(value.is_finite(), "log1p argument must be finite, got {value}");
    assert!(value > -1.0, "log1p argument must be above -1, got {value}");
    let logarithm = libm::log1p(value);
    assert!(logarithm.is_finite(), "log1p result must be finite, got {logarithm}");
    logarithm
}

/// e to the power of a finite `exponent`, less 1, without the rounding of the difference, so that
/// a small exponent keeps all its digits. The bits are those of `libm::expm1` on every platform,
/// whose result need not be the correctly rounded one.
///
/// A power too large for an `f64` fails here instead of returning an infinity.
#[must_use]
pub fn expm1(exponent: f64) -> f64 {
    assert!(exponent.is_finite(), "expm1 argument must be finite, got {exponent}");
    let growth = libm::expm1(exponent);
    assert!(growth.is_finite(), "expm1 result must be finite, got the exponent {exponent}");
    assert!(growth >= -1.0, "expm1 result must be at least -1, got {growth}");
    growth
}

/// Cosine of a finite angle in radians. The bits are those of `libm::cos` on every platform, whose
/// result need not be the correctly rounded one.
#[must_use]
pub fn cos(angle: f64) -> f64 {
    assert!(angle.is_finite(), "cos argument must be finite, got {angle}");
    let cosine = libm::cos(angle);
    assert!((-1.0..=1.0).contains(&cosine), "cos result must be in [-1, 1], got {cosine}");
    cosine
}

#[cfg(test)]
mod tests {
    use core::f64::consts::{FRAC_PI_2, PI};

    use super::{Power, cos, expm1, log, log1p, max, min, pow, sqrt};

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

    // Goal: powers that an `f64` holds exactly come back exact. Method: compare the bits, first for
    // the exponents that `libm::pow` returns early for (0, 1, -1, 2 and 0.5), then for cases that
    // run its general algorithm: integer and fractional exponents, both ends of the range, and a
    // power too small for an `f64`, which is `+0.0`.
    #[test]
    fn pow_of_exact_cases_is_exact() {
        let early = [(3.7, 0.0, 1.0), (3.7, 1.0, 3.7), (8.0, -1.0, 0.125), (1.5, 2.0, 2.25)];
        let root = [(2.25, 0.5, 1.5)];
        let integer = [(2.0, 10.0, 1024.0), (3.0, 5.0, 243.0), (2.0, -3.0, 0.125)];
        let fractional = [(4.0, 1.5, 8.0), (2.25, 1.5, 3.375), (16.0, -0.25, 0.5)];
        let (smallest, large) = (f64::from_bits(1), f64::from_bits(0x7FE0_0000_0000_0000));
        let ends = [(2.0, -1100.0, 0.0), (2.0, -1074.0, smallest), (2.0, 1023.0, large)];
        let general = integer.into_iter().chain(fractional).chain(ends);
        for (base, exponent, expected) in early.into_iter().chain(root).chain(general) {
            let power = pow(Power { base, exponent });
            assert_eq!(power.to_bits(), expected.to_bits(), "{base} to the power {exponent}");
        }
    }

    // Goal: the wrapper returns `libm::pow`'s bits unchanged, also where the power is not exact.
    // Method: compare the bits for bases on both sides of 1, and for exponents of the kind that
    // the gamma law gives: -1/7 and 7 are the fan bounds' at a gamma of 7/5.
    #[test]
    fn pow_is_libms_pow_bitwise() {
        for base in [f64::MIN_POSITIVE, 1.0e-3, 0.1, 0.9, 1.1, 10.0, 460.894, 1.0e40] {
            for exponent in [-0.4, -1.0 / 7.0, 0.2, 5.0 / 7.0, 7.0] {
                let power = pow(Power { base, exponent });
                let expected = libm::pow(base, exponent);
                assert_eq!(power.to_bits(), expected.to_bits(), "{base:e} to the {exponent}");
            }
        }
    }

    // Goal: the negative space is asserted. The exponent is an integer, for which `libm::pow`
    // would return a finite number.
    #[test]
    #[should_panic(expected = "pow base must be positive")]
    fn pow_rejects_a_negative_base() {
        let power = pow(Power { base: -2.0, exponent: 3.0 });
        unreachable!("pow must panic, not return {power}");
    }

    // Goal: a zero base is outside the domain too.
    #[test]
    #[should_panic(expected = "pow base must be positive")]
    fn pow_rejects_a_zero_base() {
        let power = pow(Power { base: 0.0, exponent: 2.0 });
        unreachable!("pow must panic, not return {power}");
    }

    // Goal: an infinite base fails at the call. With this exponent `libm::pow` would return zero,
    // which the checks on the result let through.
    #[test]
    #[should_panic(expected = "pow base must be finite")]
    fn pow_rejects_an_infinite_base() {
        let power = pow(Power { base: f64::INFINITY, exponent: -0.4 });
        unreachable!("pow must panic, not return {power}");
    }

    // Goal: a NaN exponent fails at the call, even for the base 1, whose power `libm::pow` gives
    // as 1 for every exponent.
    #[test]
    #[should_panic(expected = "pow exponent must be finite")]
    fn pow_rejects_a_nan_exponent() {
        let power = pow(Power { base: 1.0, exponent: f64::NAN });
        unreachable!("pow must panic, not return {power}");
    }

    // Goal: a power that overflows fails at the call, instead of returning an infinity.
    #[test]
    #[should_panic(expected = "pow result must be finite")]
    fn pow_rejects_overflow() {
        let power = pow(Power { base: 2.0, exponent: 1024.0 });
        unreachable!("pow must panic, not return {power}");
    }

    // Goal: the wrapper returns `libm::log1p`'s bits unchanged, over the whole domain. Method:
    // compare the bits at both ends of the domain, around 0, on both sides of the value √2 − 1
    // where the algorithm changes, and between; and pin the exact cases: the logarithm of 1, and
    // a value so small that ln(1 + x) rounds to x, where `log(1.0 + x)` would be 0.
    #[test]
    fn log1p_is_libms_log1p_bitwise() {
        let ends = [(-1.0_f64).next_up(), f64::MAX, f64::MIN_POSITIVE, f64::from_bits(1)];
        let between = [-0.5, -0.3, -1.0e-9, 1.0e-9, 0.4, 0.42, 1.0, 10.0, 1.0e22];
        for value in ends.into_iter().chain(between) {
            let expected = libm::log1p(value);
            assert_eq!(log1p(value).to_bits(), expected.to_bits(), "ln(1 + {value:e})");
        }
        for tiny in [0.0, 1.0e-20, -1.0e-20] {
            assert_eq!(log1p(tiny).to_bits(), f64::to_bits(tiny), "ln(1 + {tiny:e}) is {tiny:e}");
        }
        assert!(log1p(-0.5) < 0.0, "a value below 0 has a negative logarithm");
        assert!(log1p(0.5) > 0.0, "a value above 0 has a positive logarithm");
    }

    // Goal: −1, whose logarithm is not finite, is outside the domain.
    #[test]
    #[should_panic(expected = "log1p argument must be above -1")]
    fn log1p_rejects_minus_one() {
        let logarithm = log1p(-1.0);
        unreachable!("log1p must panic, not return {logarithm}");
    }

    // Goal: an infinite argument fails at the call.
    #[test]
    #[should_panic(expected = "log1p argument must be finite")]
    fn log1p_rejects_infinity() {
        let logarithm = log1p(f64::INFINITY);
        unreachable!("log1p must panic, not return {logarithm}");
    }

    // Goal: the wrapper returns `libm::expm1`'s bits unchanged, over the whole domain. Method:
    // compare the bits at the largest exponents whose power is finite, at exponents so negative
    // that the result is −1, around 0 and between; and pin the exact cases: a value so small that
    // eˣ − 1 rounds to x, where `exp(x) - 1.0` would be 0.
    #[test]
    fn expm1_is_libms_expm1_bitwise() {
        let ends = [709.0, 709.78, -800.0, -f64::MAX, f64::MIN_POSITIVE, f64::from_bits(1)];
        let between = [-40.0, -1.0, -0.3, -1.0e-9, 1.0e-9, 0.3, 0.5, 1.0, 1.1, 20.0, 60.0];
        for exponent in ends.into_iter().chain(between) {
            let expected = libm::expm1(exponent);
            assert_eq!(expm1(exponent).to_bits(), expected.to_bits(), "expm1 of {exponent:e}");
        }
        for tiny in [0.0, 1.0e-20, -1.0e-20] {
            assert_eq!(expm1(tiny).to_bits(), f64::to_bits(tiny), "expm1 of {tiny:e} is itself");
        }
        assert_eq!(expm1(-800.0).to_bits(), (-1.0_f64).to_bits(), "a vanishing power gives -1");
    }

    // Goal: a power that overflows fails at the call, instead of returning an infinity.
    #[test]
    #[should_panic(expected = "expm1 result must be finite")]
    fn expm1_rejects_overflow() {
        let growth = expm1(710.0);
        unreachable!("expm1 must panic, not return {growth}");
    }

    // Goal: a NaN argument fails at the call.
    #[test]
    #[should_panic(expected = "expm1 argument must be finite")]
    fn expm1_rejects_nan() {
        let growth = expm1(f64::NAN);
        unreachable!("expm1 must panic, not return {growth}");
    }

    // Goal: the cosine is exact at zero, and is the `f64` nearest the true cosine at the `f64`s
    // nearest pi and 2 pi, where that is -1 and 1. Method: compare the bits. At other angles, among
    // them the `f64` nearest pi / 2, which is not a zero of the cosine, compare with `libm::cos`.
    #[test]
    fn cos_of_exact_cases_is_exact() {
        let exact = [(0.0, 1.0), (-0.0, 1.0), (PI, -1.0), (-PI, -1.0), (2.0 * PI, 1.0)];
        for (angle, expected) in exact {
            assert_eq!(cos(angle).to_bits(), f64::to_bits(expected), "the cosine of {angle}");
        }
        for angle in [0.5, 1.0, FRAC_PI_2, 2.0, 4.0, 5.0, 25.0, 1.0e22, f64::MAX] {
            assert_eq!(cos(angle).to_bits(), libm::cos(angle).to_bits(), "cosine of {angle:e}");
        }
        assert!(cos(1.0) > 0.0, "the cosine is positive below pi / 2");
        assert!(cos(2.0) < 0.0, "the cosine is negative between pi / 2 and pi");
    }

    // Goal: an infinite angle, whose cosine is a NaN, is outside the domain.
    #[test]
    #[should_panic(expected = "cos argument must be finite")]
    fn cos_rejects_infinity() {
        let cosine = cos(f64::INFINITY);
        unreachable!("cos must panic, not return {cosine}");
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
