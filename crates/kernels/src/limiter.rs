//! Slope limiters for piecewise linear reconstruction (van Leer 1979; *Finite Volume Methods for
//! Hyperbolic Problems*, 2002, § 6.8–6.12).
//!
//! A limiter maps the two one-sided differences of a cell, Δ⁻ = ūᵢ − ūᵢ₋₁ and Δ⁺ = ūᵢ₊₁ − ūᵢ, to
//! the slope σᵢ of the cell's linear profile, so that `crate::reconstruct::Plm`'s face states are
//! ūᵢ ∓ σᵢ/2. minmod(a, b, …) is the argument of smallest magnitude when all arguments have the
//! same sign, and 0 otherwise. The three limiters are:
//!
//! - [`Minmod`]: σ = minmod(Δ⁻, Δ⁺);
//! - [`VanLeer`]: σ = 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) where Δ⁻ and Δ⁺ have the same sign, and 0 otherwise;
//! - [`MonotonizedCentral`]: σ = minmod(2Δ⁻, 2Δ⁺, (Δ⁻ + Δ⁺)/2).
//!
//! # Sweby's TVD region
//!
//! All three lie in Sweby's TVD region (Sweby 1984), with 0 ≤ φ(r) ≤ 2 and 0 ≤ φ(r)/r ≤ 2. On the
//! differences themselves that reads σ·Δ⁻ ≥ 0, σ·Δ⁺ ≥ 0 and |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|): the condition
//! under which a forward-Euler step of PLM at a Courant number of at most ½ is TVD (Harten 1983).
//! [`in_tvd_region`] checks it on the differences as computed, with the rounding allowance
//! [`TVD_ROUNDING_CONSTANT`], and `crate::reconstruct::Plm` asserts it once per row, in every
//! build. A limiter returns 0, not a slope of the wrong sign, at an extremum: where Δ⁻ and Δ⁺
//! have opposite signs or one of them is 0.
//!
//! # Symmetric and odd, bit for bit
//!
//! Each limiter is written so that L(Δ⁻, Δ⁺) and L(Δ⁺, Δ⁻) have the same bits, and so that
//! L(−Δ⁻, −Δ⁺) has the bits of −L(Δ⁻, Δ⁺) whenever the slope is not 0. The reference's mirror,
//! rotation and translation checks rely on that. A zero slope at an extremum is +0.0 under
//! negation too: no rule can be both symmetric and odd for the sign of that zero, since L(a, −a)
//! would have to equal both L(−a, a) and −L(−a, a). Van Leer's zero from a product that
//! underflows has the sign of the differences, so it is odd like any other slope. A zero slope
//! leaves both face states equal in value to the cell's average.
//!
//! # Known limit: van Leer in the subnormal range
//!
//! [`TVD_ROUNDING_CONSTANT`] assumes that no operation of van Leer's formula underflows. In the
//! subnormal range the product Δ⁻Δ⁺ loses relative precision: Δ⁻ = 10⁻²⁰⁰ and Δ⁺ = 10⁻¹²⁰ give a
//! product near 10⁻³²⁰, with only about 11 significant bits. The computed slope can then lie
//! more than the allowance above 2 min(|Δ⁻|, |Δ⁺|), and the row's assertion stops a valid run.
//! That needs differences whose product is below `f64::MIN_POSITIVE`, about 2.2 · 10⁻³⁰⁸, which
//! data of order 1 reaches only in the far tail of a profile. A product below half the smallest
//! subnormal, about 2.5 · 10⁻³²⁴, rounds to 0, and so does the slope, which is in the region.
//! Minmod and MC take no product, so they have no such limit.
//!
//! # Known limit: van Leer near overflow
//!
//! The doubled product 2Δ⁻Δ⁺ overflows to infinity once it exceeds `f64::MAX`, about
//! 1.8 · 10³⁰⁸: for two differences of about 9.5 · 10¹⁵³ each, the square root of half of
//! `f64::MAX`, or for any pair whose product is above half of `f64::MAX`. The slope is then
//! infinite or NaN, [`in_tvd_region`] fails it, and the row's assertion stops the run, though the
//! averages and their differences are finite. Minmod only selects a difference, and MC's slope
//! stays finite: where twice a difference overflows, the midpoint, which halves first, is the
//! argument of smallest magnitude.

use crate::math;

/// The rounding allowance c of [`in_tvd_region`]: a slope passes when |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|)
/// (1 + c ε).
///
/// Derived from the operation count of [`VanLeer`], as `reference::thresholds::OVERSHOOT_CONSTANT`
/// is from its scheme's. In exact arithmetic 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) ≤ 2 min(|Δ⁻|, |Δ⁺|). The computed
/// slope rounds three times (the product, the sum and the quotient; the factor 2 is exact), each
/// with a relative error of at most u = ε/2, so it exceeds the exact one by at most a factor
/// (1 + u)²/(1 − u) = 1 + 3u + O(u²). The bound itself rounds once more, in its product with
/// 1 + c ε, which is exact as written. That makes 4u = 2ε to first order; 3 allows two roundings
/// more than counted. Minmod and MC need no allowance: their slope is one of their arguments,
/// 2Δ is exact and rounding (Δ⁻ + Δ⁺)/2 keeps its sign and stays between Δ⁻ and Δ⁺. Underflow
/// is not counted (see the module doc's known limit).
pub const TVD_ROUNDING_CONSTANT: f64 = 3.0;

/// A slope limiter: the slope of a cell's linear profile from its two one-sided differences.
pub trait Limiter {
    /// The slope σ of a cell from Δ⁻ = `backward`, the difference to the cell below, and Δ⁺ =
    /// `forward`, the difference to the cell above.
    ///
    /// Both differences are finite. The slope lies in Sweby's TVD region ([`in_tvd_region`]),
    /// is odd under the negation of both arguments, as the module doc says.
    ///
    /// # Symmetric
    ///
    /// Each limiter of this module is symmetric in Δ⁻ and Δ⁺, bit for bit (the module doc), so
    /// swapping them gives the same slope. The reference's mirror check relies on that, so a
    /// limiter that a scheme uses must be symmetric too; the trait does not enforce it, and a
    /// test-only limiter that is not symmetric exists to trip `crate::reconstruct::Plm`'s check.
    fn slope(backward: f64, forward: f64) -> f64;
}

/// The minmod limiter: the difference of smaller magnitude, or 0 at an extremum. The most
/// dissipative of the three, on the lower edge of Sweby's second-order region (φ(r) = min(r, 1)
/// for r > 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minmod;

impl Limiter for Minmod {
    fn slope(backward: f64, forward: f64) -> f64 {
        debug_assert!(backward.is_finite(), "minmod's backward difference must be finite");
        debug_assert!(forward.is_finite(), "minmod's forward difference must be finite");
        if same_sign(backward, forward) { smaller_magnitude(backward, forward) } else { 0.0 }
    }
}

/// The van Leer limiter: the harmonic mean 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) of the two differences, or 0 at an
/// extremum. Smooth in its arguments, inside Sweby's region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VanLeer;

impl Limiter for VanLeer {
    fn slope(backward: f64, forward: f64) -> f64 {
        debug_assert!(backward.is_finite(), "van Leer's backward difference must be finite");
        debug_assert!(forward.is_finite(), "van Leer's forward difference must be finite");
        if same_sign(backward, forward) {
            // The sum of two differences of the same sign is not 0: it guards the division.
            // `backward * forward` and `backward + forward` are commutative in IEEE arithmetic,
            // so the slope is symmetric bit for bit, and negating both arguments negates the
            // sum exactly and leaves the product unchanged, so it is odd.
            2.0 * (backward * forward) / (backward + forward)
        } else {
            0.0
        }
    }
}

/// The monotonized central (MC) limiter: minmod of twice each difference and of their mean, or 0
/// at an extremum, the least dissipative of the three.
///
/// With σ = φ(r) Δ⁻ and r = Δ⁺/Δ⁻ > 0, φ(r) = min(2r, (1 + r)/2, 2), which meets the upper edge
/// of Sweby's region, min(2r, 2), for r ≤ 1/3 and r ≥ 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonotonizedCentral;

impl Limiter for MonotonizedCentral {
    fn slope(backward: f64, forward: f64) -> f64 {
        debug_assert!(backward.is_finite(), "MC's backward difference must be finite");
        debug_assert!(forward.is_finite(), "MC's forward difference must be finite");
        if same_sign(backward, forward) {
            // The mean has the sign of both differences, so all three arguments of minmod share
            // it, and the slope is the one of smallest magnitude. `f64::midpoint` is
            // (Δ⁻ + Δ⁺)/2, whose operands commute. For a sum of at least 2 `f64::MIN_POSITIVE` it
            // rounds once, in the sum, since halving such a value is exact; for a smaller sum
            // the halving rounds too, and the result keeps its sign and is not 0. A difference
            // above half of `f64::MAX` is halved first instead of overflowing.
            let one_sided = smaller_magnitude(2.0 * backward, 2.0 * forward);
            smaller_magnitude(one_sided, f64::midpoint(backward, forward))
        } else {
            0.0
        }
    }
}

/// The two one-sided differences of a cell, which [`in_tvd_region`] checks a slope against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Differences {
    /// Δ⁻ = ūᵢ − ūᵢ₋₁, the difference to the cell below.
    pub backward: f64,
    /// Δ⁺ = ūᵢ₊₁ − ūᵢ, the difference to the cell above.
    pub forward: f64,
}

/// Whether `slope` lies in Sweby's TVD region for the cell's `differences`.
///
/// With Δ⁻ = `differences.backward` and Δ⁺ = `differences.forward`, on the values as computed: σ·Δ⁻
/// ≥ 0, σ·Δ⁺ ≥ 0 and |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|) (1 + c ε), with c = [`TVD_ROUNDING_CONSTANT`].
///
/// The signs are compared, not the products, which could underflow to a zero of either sign. A
/// zero slope passes for finite differences. A non-finite slope or difference fails, so the flag
/// also stops a NaN that a limiter's comparisons would turn into a zero slope. It uses `&` and `|`
/// on `bool`s, not `&&` and `||`, so that a row folds its flags without short-circuiting
/// (ADR-20261215-1518).
#[must_use]
pub fn in_tvd_region(slope: f64, differences: Differences) -> bool {
    let Differences { backward, forward } = differences;
    let finite = slope.is_finite() & backward.is_finite() & forward.is_finite();
    // 0 for a non-finite difference, which `finite` already fails: `math::min` asserts finite
    // arguments.
    let smaller = if finite { math::min(backward.abs(), forward.abs()) } else { 0.0 };
    let bound = 2.0 * smaller * (1.0 + TVD_ROUNDING_CONSTANT * f64::EPSILON);
    let signed = (slope == 0.0) | (same_sign(slope, backward) & same_sign(slope, forward));
    finite & signed & (slope.abs() <= bound)
}

/// Whether `first` and `second` are both positive or both negative; false when either is 0.
///
/// The signs are compared directly, not through the product, which can underflow to 0.
///
/// # Symmetric
///
/// Both values are tested alike, so the order of the arguments does not change the result.
fn same_sign(first: f64, second: f64) -> bool {
    let (positive_first, positive_second) = (first > 0.0, second > 0.0);
    let (negative_first, negative_second) = (first < 0.0, second < 0.0);
    let positive = positive_first & positive_second;
    let negative = negative_first & negative_second;
    positive | negative
}

/// The one of `first` and `second` of smaller magnitude, for two values of the same sign.
///
/// # Symmetric
///
/// Two values of the same sign and equal magnitude are equal, so the result does not depend on
/// their order, bit for bit.
fn smaller_magnitude(first: f64, second: f64) -> f64 {
    debug_assert!(same_sign(first, second), "minmod compares values of the same sign");
    if second.abs() < first.abs() { second } else { first }
}

#[cfg(test)]
mod tests {
    use super::{
        Differences, Limiter, Minmod, MonotonizedCentral, TVD_ROUNDING_CONSTANT, VanLeer,
        in_tvd_region,
    };
    use crate::math;

    /// The slope of each limiter for the differences (`backward`, `forward`), with its name.
    fn slopes((backward, forward): (f64, f64)) -> [(&'static str, f64); 3] {
        [
            ("minmod", Minmod::slope(backward, forward)),
            ("van Leer", VanLeer::slope(backward, forward)),
            ("MC", MonotonizedCentral::slope(backward, forward)),
        ]
    }

    /// Differences of both signs and many magnitudes, non-dyadic ones among them, from 1e-200 to
    /// 1e150. Every product of two of them is normal, finite or rounds to 0, and is never
    /// subnormal (the module doc's known limit): 1e-200 times 1e-150 or less underflows to 0.
    fn differences() -> Vec<f64> {
        let magnitudes = [
            0.0,
            1.0e-200,
            1.0e-150,
            3.0e-17,
            0.1,
            1.0 / 3.0,
            0.5,
            1.0,
            1.0 + f64::EPSILON,
            2.0,
            2.75,
            7.0,
            1.0e10,
            1.0e150,
        ];
        magnitudes.iter().flat_map(|&magnitude| [magnitude, -magnitude]).collect()
    }

    /// A deterministic sequence of `count` differences in [−1, 1), from a linear congruential
    /// generator, so that van Leer's roundings meet many different mantissas.
    fn scattered_differences(count: u32) -> Vec<f64> {
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        (0..count)
            .map(|_| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let mantissa = f64::from(u32::try_from(state >> 32).expect("32 bits fit in u32"));
                mantissa / 2_147_483_648.0 - 1.0
            })
            .collect()
    }

    /// Every pair (Δ⁻, Δ⁺) of [`differences`], then `scattered` pairs of
    /// [`scattered_differences`], then twice as many of the same sign whose ratio is 2⁶⁰ times
    /// that of two scattered magnitudes, from about 2⁴⁶ to 2⁶⁹.
    ///
    /// For a large ratio R van Leer's exact slope 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) lies a relative 1/(1 + R)
    /// below the bound 2 min(|Δ⁻|, |Δ⁺|), mostly less than an ulp, so its roundings take it above
    /// the bound in a few percent of the cases: those use the allowance
    /// [`TVD_ROUNDING_CONSTANT`].
    fn pairs(scattered: u32) -> Vec<(f64, f64)> {
        let grid = differences();
        let mantissas = scattered_differences(2 * scattered);
        let grid_pairs =
            grid.iter().flat_map(|&backward| grid.iter().map(move |&forward| (backward, forward)));
        let backward = mantissas.iter().copied().step_by(2);
        let forward = mantissas.iter().copied().skip(1).step_by(2);
        let scattered_pairs: Vec<(f64, f64)> = backward.zip(forward).collect();
        let ratio = 1_073_741_824.0 * 1_073_741_824.0; // 2³⁰ · 2³⁰ = 2⁶⁰, exact.
        let large = scattered_pairs.iter().flat_map(|&(first, second)| {
            let (smaller, larger) = (first.abs(), second.abs() * ratio);
            [(smaller, larger), (-smaller, -larger)]
        });
        grid_pairs.chain(scattered_pairs.iter().copied()).chain(large).collect()
    }

    // Goal: every limiter's slope lies in Sweby's TVD region with the allowance of
    // `TVD_ROUNDING_CONSTANT`, on the differences as computed, and the allowance is needed.
    // Method: every pair of a grid of signed magnitudes, 4000 pairs of scattered mantissas and
    // 8000 pairs of large ratio, through `in_tvd_region`; count the slopes above
    // 2 min(|Δ⁻|, |Δ⁺|), which would fail without the allowance.
    #[test]
    fn every_limiter_lies_in_the_tvd_region() {
        let mut above_bound = 0_u32;
        for (backward, forward) in pairs(4000) {
            let bound = 2.0 * math::min(backward.abs(), forward.abs());
            for (name, slope) in slopes((backward, forward)) {
                let differences = Differences { backward, forward };
                assert!(in_tvd_region(slope, differences), "{name}({backward}, {forward})");
                above_bound += u32::from(slope.abs() > bound);
            }
        }
        assert!(above_bound > 0, "some slope must use the allowance, or the test cannot see c");
    }

    /// The bits that the slope for the negated `differences` must have, for the slope `slope` at
    /// `differences`: those of +0.0 for a zero at an extremum, else those of −σ, a zero of the
    /// other sign included (van Leer's product can underflow to 0).
    fn negated_bits(slope: f64, differences: (f64, f64)) -> u64 {
        // The exact sentinel 0.
        let zero_at_extremum = is_extremum(differences) && slope == 0.0;
        if zero_at_extremum { 0.0_f64.to_bits() } else { (-slope).to_bits() }
    }

    /// Whether the differences (`backward`, `forward`) are an extremum: not both positive or both
    /// negative.
    fn is_extremum((backward, forward): (f64, f64)) -> bool {
        !((backward > 0.0 && forward > 0.0) || (backward < 0.0 && forward < 0.0))
    }

    // Goal: each limiter is symmetric in its arguments and odd under their negation, bit for bit,
    // as the reference's mirror check needs; a zero slope at an extremum is +0.0 either way, and
    // van Leer's zero from an underflowed product is odd like any slope. Method: every pair of
    // the grid, whose 1e-200 makes such zeros, of the scattered differences and of the large
    // ratios.
    #[test]
    fn limiters_are_symmetric_and_odd_bitwise() {
        for (backward, forward) in pairs(1000) {
            let swapped = slopes((forward, backward));
            let negated = slopes((-backward, -forward));
            for (((name, slope), (_, slope_swapped)), (_, slope_negated)) in
                slopes((backward, forward)).into_iter().zip(swapped).zip(negated)
            {
                let case = format!("{name}({backward}, {forward})");
                assert_eq!(slope.to_bits(), slope_swapped.to_bits(), "symmetric: {case}");
                let pair = (backward, forward);
                assert_eq!(negated_bits(slope, pair), slope_negated.to_bits(), "odd: {case}");
                assert_eq!(
                    negated_bits(-slope, pair),
                    slope.to_bits(),
                    "negating twice gives the slope back: {case}"
                );
            }
        }
    }

    // Goal: at an extremum, where the differences have opposite signs or one of them is 0, every
    // limiter gives the slope +0.0, so PLM falls back to donor cell there. Method: pairs of
    // opposite signs and pairs with a zero of either sign.
    #[test]
    fn limiters_vanish_at_extrema() {
        let pairs = [
            (1.0, -1.0),
            (-0.1, 3.0),
            (1.0e150, -1.0e-150),
            (0.0, 2.0),
            (-0.0, 2.0),
            (2.0, -0.0),
            (-5.0, 0.0),
            (0.0, 0.0),
            (-0.0, -0.0),
        ];
        for (backward, forward) in pairs {
            for (name, slope) in slopes((backward, forward)) {
                assert_eq!(slope.to_bits(), 0.0_f64.to_bits(), "{name}({backward}, {forward})");
            }
        }
    }

    // Goal: each limiter's formula, on dyadic differences. Method: (1, 3) gives minmod 1, van
    // Leer 2·3/4 = 1.5 and MC minmod(2, 6, 2) = 2; (1, 1.5) gives MC minmod(2, 3, 1.25) = 1.25,
    // the mean, and van Leer 3/2.5, which rounds once, as the literal 1.2 does; equal
    // differences give that difference from all three.
    #[test]
    fn limiters_match_their_formulas_on_dyadic_differences() {
        let expected = |backward: f64, forward: f64, values: [f64; 3]| {
            for ((name, slope), value) in slopes((backward, forward)).into_iter().zip(values) {
                assert_eq!(slope.to_bits(), value.to_bits(), "{name}({backward}, {forward})");
            }
        };
        expected(1.0, 3.0, [1.0, 1.5, 2.0]);
        expected(-3.0, -1.0, [-1.0, -1.5, -2.0]);
        expected(1.0, 1.5, [1.0, 1.2, 1.25]);
        expected(0.125, 0.125, [0.125, 0.125, 0.125]);
    }

    /// [`in_tvd_region`] for `slope` and the differences `backward` and `forward`.
    fn passes(slope: f64, (backward, forward): (f64, f64)) -> bool {
        in_tvd_region(slope, Differences { backward, forward })
    }

    // Goal: the check rejects each way out of Sweby's region and accepts its edge with the
    // allowance. Method: for Δ⁻ = Δ⁺ = 1, whose bound 2 (1 + 3ε) = 2 + 6ε is exact, the slope
    // 2 + 6ε passes and 2 + 8ε, one ulp above, fails; a slope of the wrong sign, a non-zero slope
    // at an extremum and a NaN fail; a NaN difference fails even with a zero slope.
    #[test]
    fn the_tvd_check_rejects_slopes_outside_the_region() {
        let edge = 2.0 + 2.0 * TVD_ROUNDING_CONSTANT * f64::EPSILON;
        assert!(passes(edge, (1.0, 1.0)), "the allowance's edge passes");
        assert!(!passes(edge + 2.0 * f64::EPSILON, (1.0, 1.0)), "an ulp above fails");
        assert!(!passes(-0.5, (1.0, 1.0)), "a slope against both differences fails");
        assert!(!passes(0.5, (1.0, -1.0)), "a non-zero slope at an extremum fails");
        assert!(!passes(0.5, (0.0, 1.0)), "a non-zero slope beside a flat side fails");
        assert!(!passes(f64::NAN, (1.0, 1.0)), "a NaN slope fails");
        assert!(!passes(0.0, (f64::NAN, 1.0)), "a NaN difference fails with a zero slope");
        assert!(!passes(0.0, (1.0, f64::INFINITY)), "an infinite difference fails");
        assert!(passes(-0.0, (1.0, -1.0)), "a zero slope of either sign passes");
    }

    // Goal: the allowance covers the rounding count of its doc, 4u = 2ε to first order, and
    // allows two roundings more, not three. Method: compare c ε with the count in units of u.
    #[test]
    fn the_rounding_constant_bounds_its_count() {
        let unit = 0.5;
        let counted = 4.0 * unit;
        assert_eq!(TVD_ROUNDING_CONSTANT.to_bits(), 3.0_f64.to_bits(), "c must be 3");
        assert!(counted <= TVD_ROUNDING_CONSTANT, "c must allow the 4 roundings counted");
        assert!((counted + 2.0 * unit) <= TVD_ROUNDING_CONSTANT, "c must allow 2 more");
        assert!(TVD_ROUNDING_CONSTANT < counted + 3.0 * unit, "c must not allow 3 more");
    }
}
