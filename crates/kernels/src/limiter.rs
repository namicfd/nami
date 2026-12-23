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
//! [`in_tvd_region`] checks it on the differences as computed, with no rounding allowance, and
//! `crate::reconstruct::Plm` asserts it once per row, in every build. A limiter returns 0, not a
//! slope of the wrong sign, at an extremum: where Δ⁻ and Δ⁺ have opposite signs or one of them
//! is 0.
//!
//! # In the region as computed, with no allowance
//!
//! Each limiter's slope as computed meets the bound 2 min(|Δ⁻|, |Δ⁺|) itself, for all finite
//! differences, subnormal ones included, so the check needs no rounding allowance. The one
//! exception is van Leer where twice the smaller difference overflows (the known limit below).
//! The proof uses only two properties of rounding to nearest: it is monotone (x ≤ y gives
//! fl(x) ≤ fl(y)), and it leaves a value that is already a float unchanged. Both hold in the
//! subnormal range and at overflow, so underflow does not enter the proof. Doubling a float is
//! exact unless it overflows. Let m be the difference of smaller magnitude and M the other, of
//! the same sign, and take them positive (negating both negates every step exactly):
//!
//! - minmod's slope is m itself;
//! - MC's slope is the argument of smallest magnitude of 2Δ⁻, 2Δ⁺ and their rounded mean, so at
//!   most 2m, the bound itself; the rounded mean lies between Δ⁻ and Δ⁺, so it keeps their sign;
//! - van Leer's slope is computed as 2m/(1 + m/M), which is 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) in exact arithmetic.
//!   m/M lies in (0, 1], so its rounding lies in [0, 1]; one plus that lies in [1, 2], and so does
//!   its rounding, D. The exact quotient 2m/D then lies in [m, 2m], and since m and 2m are floats,
//!   the rounded quotient does too.
//!
//! So van Leer's slope is never 0 where the differences share a sign. The textbook form
//! 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) takes the product Δ⁻Δ⁺, which loses most of its 53 significant bits where it
//! is subnormal, and the rounded slope can then lie well above the bound: for Δ⁻ ≈ 4.3 · 10⁻¹⁴⁷
//! and Δ⁺ ≈ 1.1 · 10⁻¹⁷², whose product keeps about 17 bits, a relative 5 · 10⁻⁶ above it. The
//! product also overflows long before the differences do.
//!
//! # Symmetric and odd, bit for bit
//!
//! Each limiter is written so that L(Δ⁻, Δ⁺) and L(Δ⁺, Δ⁻) have the same bits, and so that
//! L(−Δ⁻, −Δ⁺) has the bits of −L(Δ⁻, Δ⁺) whenever the slope is not 0. The reference's mirror,
//! rotation and translation checks rely on that. Every limiter's slope is 0 only at an extremum,
//! where it is +0.0 under negation too: no rule can be both symmetric and odd for the sign of
//! that zero, since L(a, −a) would have to equal both L(−a, a) and −L(−a, a). A zero slope
//! leaves both face states equal in value to the cell's average.
//!
//! # Known limit: van Leer near overflow
//!
//! Van Leer doubles the smaller difference first, and 2m overflows to infinity once m exceeds
//! half of `f64::MAX`, about 9 · 10³⁰⁷: where both differences, of the same sign, exceed it. The
//! slope is then infinite, and so are the face states that use it, though the averages and
//! their differences are finite. In a checked build, `crate::reconstruct::Plm`'s per-face
//! `debug_assert!` on the face states stops the run first; in a release build,
//! [`in_tvd_region`] fails the slope and the row's assertion stops the run. Minmod only selects
//! a difference. MC's slope stays finite: `f64::midpoint` halves first where the sum would
//! overflow, so the mean of two finite differences is finite, and the slope, the argument of
//! smallest magnitude, is at most the mean in magnitude. Where only 2M overflows, the slope is
//! 2m or the mean, whichever is smaller: for Δ⁻ = 1 and Δ⁺ = 10³⁰⁸ it is 2Δ⁻ = 2, not the mean,
//! 5 · 10³⁰⁷. Where 2m overflows too, it is the mean.

/// A slope limiter: the slope of a cell's linear profile from its two one-sided differences.
pub trait Limiter {
    /// The slope σ of a cell from its `differences`: Δ⁻ = `differences.backward`, the difference
    /// to the cell below, and Δ⁺ = `differences.forward`, the difference to the cell above.
    ///
    /// Both differences are finite. The slope lies in Sweby's TVD region ([`in_tvd_region`]),
    /// except at van Leer's known limit near overflow, and is odd under the negation of both
    /// differences, as the module doc says. Each limiter of this module is also symmetric in Δ⁻
    /// and Δ⁺, bit for bit, and the reference's mirror check relies on that, so a limiter that a
    /// scheme uses must be symmetric. That is the implementor's duty: the trait does not enforce
    /// it, and `crate::reconstruct::Plm` checks only the TVD region, which a limiter that is not
    /// symmetric, such as minmod of Δ⁻ and 2Δ⁺, can meet.
    fn slope(differences: Differences) -> f64;
}

/// The minmod limiter: the difference of smaller magnitude, or 0 at an extremum. The most
/// dissipative of the three, on the lower edge of Sweby's second-order region (φ(r) = min(r, 1)
/// for r > 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minmod;

impl Limiter for Minmod {
    fn slope(differences: Differences) -> f64 {
        let Differences { backward, forward } = differences;
        debug_assert!(backward.is_finite(), "minmod's backward difference must be finite");
        debug_assert!(forward.is_finite(), "minmod's forward difference must be finite");
        if same_sign(backward, forward) { smaller_magnitude(backward, forward) } else { 0.0 }
    }
}

/// The van Leer limiter: the harmonic mean 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) of the two differences, or 0 at an
/// extremum. Smooth in its arguments, inside Sweby's region.
///
/// Computed as 2m/(1 + m/M), with m the difference of smaller magnitude and M the other, which
/// takes no product and lies between m and 2m as computed (the module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VanLeer;

impl Limiter for VanLeer {
    fn slope(differences: Differences) -> f64 {
        let Differences { backward, forward } = differences;
        debug_assert!(backward.is_finite(), "van Leer's backward difference must be finite");
        debug_assert!(forward.is_finite(), "van Leer's forward difference must be finite");
        if same_sign(backward, forward) {
            // M is not 0, so it guards the division, and 1 + m/M is at least 1. m and M are
            // chosen by magnitude, and two differences of the same sign and magnitude are
            // equal, so the slope is symmetric bit for bit. Negating both arguments negates m
            // and M exactly and leaves m/M unchanged, so it is odd.
            let smaller = smaller_magnitude(backward, forward);
            let larger = larger_magnitude(backward, forward);
            2.0 * smaller / (1.0 + smaller / larger)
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
    fn slope(differences: Differences) -> f64 {
        let Differences { backward, forward } = differences;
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

/// The two one-sided differences of a cell: what a [`Limiter`] takes its slope from, and what
/// [`in_tvd_region`] checks that slope against.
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
/// ≥ 0, σ·Δ⁺ ≥ 0 and |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|), with no rounding allowance: each limiter's slope
/// as computed meets the bound itself (the module doc).
///
/// The signs are compared, not the products, which could underflow to a zero of either sign. A
/// zero slope passes for finite differences. A non-finite slope or difference fails, so the flag
/// also stops a NaN that a limiter's comparisons would turn into a zero slope. The bound is
/// checked against each difference in turn, |σ| ≤ 2|Δ⁻| and |σ| ≤ 2|Δ⁺|, which together are
/// |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|): doubling is exact, or overflows to infinity, which any finite slope
/// passes. It uses `&` and `|` on `bool`s, not `&&` and `||`, and takes no branch, so that a row
/// folds its flags without short-circuiting (ADR-20261215-1518).
#[must_use]
pub fn in_tvd_region(slope: f64, differences: Differences) -> bool {
    let Differences { backward, forward } = differences;
    let finite = slope.is_finite() & backward.is_finite() & forward.is_finite();
    let bounded = (slope.abs() <= 2.0 * backward.abs()) & (slope.abs() <= 2.0 * forward.abs());
    let signed = (slope == 0.0) | (same_sign(slope, backward) & same_sign(slope, forward));
    finite & signed & bounded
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
    // #[gamma::skip(relational.lt_to_le, reason = "a tie is between equal values")]
    if second.abs() < first.abs() { second } else { first }
}

/// The one of `first` and `second` of larger magnitude, for two values of the same sign: the one
/// that [`smaller_magnitude`] does not pick.
///
/// # Symmetric
///
/// As for [`smaller_magnitude`], two values of the same sign and equal magnitude are equal, so
/// the result does not depend on their order, bit for bit.
fn larger_magnitude(first: f64, second: f64) -> f64 {
    debug_assert!(same_sign(first, second), "van Leer compares values of the same sign");
    // #[gamma::skip(relational.lt_to_le, reason = "a tie is between equal values")]
    if second.abs() < first.abs() { first } else { second }
}

#[cfg(test)]
mod tests {
    use super::{Differences, Limiter, Minmod, MonotonizedCentral, VanLeer, in_tvd_region};
    use crate::math;

    /// 2⁻¹⁰⁷⁴, the smallest subnormal: 2⁻¹⁰²² times 2⁻⁵², exact.
    const SMALLEST_SUBNORMAL: f64 = f64::MIN_POSITIVE * f64::EPSILON;

    /// The slope of each limiter for the differences (`backward`, `forward`), with its name.
    fn slopes((backward, forward): (f64, f64)) -> [(&'static str, f64); 3] {
        let differences = Differences { backward, forward };
        [
            ("minmod", Minmod::slope(differences)),
            ("van Leer", VanLeer::slope(differences)),
            ("MC", MonotonizedCentral::slope(differences)),
        ]
    }

    /// Differences of both signs and many magnitudes, non-dyadic ones among them, from the
    /// smallest subnormal to 1e300. Subnormal differences are among them, and pairs whose product
    /// Δ⁻Δ⁺ would be subnormal, such as 1e-160 and 1e-160, or would overflow, such as 1e300 and
    /// 1e150.
    fn differences() -> Vec<f64> {
        let magnitudes = [
            0.0,
            SMALLEST_SUBNORMAL,
            3.0 * SMALLEST_SUBNORMAL,
            1.0e-310,
            f64::MIN_POSITIVE,
            1.0e-300,
            1.0e-200,
            1.0e-160,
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
            1.0e300,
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
    /// below the bound 2 min(|Δ⁻|, |Δ⁺|). For R above 2⁵³ the quotient m/M of the computed form
    /// 2m/(1 + m/M) is below 2⁻⁵³ and rounds to at most 2⁻⁵³, so 1 + m/M rounds to 1 (1 + 2⁻⁵³ is
    /// a tie, which goes to the even 1) and the slope as computed is the bound itself: those
    /// pairs test the edge of the region, where the check has no allowance.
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

    // Goal: every limiter's slope lies in Sweby's TVD region with no allowance, on the
    // differences as computed, subnormal ones included, and van Leer's slope reaches the bound,
    // so the test sees the edge of the region. Method: every pair of a grid of signed
    // magnitudes, 4000 pairs of scattered mantissas and 8000 pairs of large ratio, through
    // `in_tvd_region`; count van Leer's non-zero slopes equal to 2 min(|Δ⁻|, |Δ⁺|), which a bound
    // one ulp lower would fail.
    #[test]
    fn every_limiter_lies_in_the_tvd_region() {
        let mut van_leer_at_bound = 0_u32;
        for (backward, forward) in pairs(4000) {
            let differences = Differences { backward, forward };
            for (name, slope) in slopes((backward, forward)) {
                assert!(in_tvd_region(slope, differences), "{name}({backward}, {forward})");
            }
            let bound = 2.0 * math::min(backward.abs(), forward.abs());
            let van_leer = VanLeer::slope(differences).abs();
            van_leer_at_bound += u32::from((bound > 0.0) && van_leer.to_bits() == bound.to_bits());
        }
        assert!(
            van_leer_at_bound > 0,
            "van Leer must reach the bound, or the test misses the edge"
        );
    }

    // Goal: van Leer's slope as computed lies between the smaller difference and twice it in
    // magnitude, with the sign of the differences, as the module doc proves, so it is never 0
    // where they share a sign, even where their product would be subnormal. Method: every pair
    // of the same sign from the grid, the scattered mantissas and the large ratios.
    #[test]
    fn van_leer_lies_between_the_smaller_difference_and_twice_it() {
        for (backward, forward) in pairs(4000).into_iter().filter(|&pair| !is_extremum(pair)) {
            let smaller = math::min(backward.abs(), forward.abs());
            let slope = VanLeer::slope(Differences { backward, forward });
            // A closure, so that the message is formatted only on a failure: Miri formats an f64
            // slowly, and on every pair the test would take minutes there.
            let case = || format!("van Leer({backward}, {forward}) = {slope}");
            assert!(smaller <= slope.abs(), "at least the smaller difference: {}", case());
            assert!(
                slope.abs() <= 2.0 * smaller,
                "at most twice the smaller difference: {}",
                case()
            );
            assert_eq!(slope > 0.0, backward > 0.0, "the sign of the differences: {}", case());
        }
    }

    // Goal: where the product Δ⁻Δ⁺ would be subnormal and the ratio of the differences is below
    // ε/2, van Leer's slope is twice the smaller difference, bit for bit: the bound itself.
    // Method: two such pairs from the tails of the advection reference's pulse runs, in both
    // orders and negated: 4.2935297627168843e-147 and 1.0593834579601478e-172, whose product is
    // about 4.5e-319, and 3.6e-150 and 4.93e-169, about 1.8e-318. The textbook form
    // 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) lies a relative 5e-6 and 1.3e-6 above the bound on them.
    #[test]
    fn van_leer_is_twice_the_smaller_difference_at_a_subnormal_product() {
        let pairs =
            [(4.293_529_762_716_884_3e-147, 1.059_383_457_960_147_8e-172), (3.6e-150, 4.93e-169)];
        for ((larger_magnitude, smaller_magnitude), sign) in
            pairs.into_iter().flat_map(|pair| [(pair, 1.0), (pair, -1.0)])
        {
            let (larger, smaller) = (sign * larger_magnitude, sign * smaller_magnitude);
            for (backward, forward) in [(larger, smaller), (smaller, larger)] {
                let differences = Differences { backward, forward };
                let slope = VanLeer::slope(differences);
                let case = format!("van Leer({backward}, {forward})");
                assert_eq!(slope.to_bits(), (2.0 * smaller).to_bits(), "{case}");
                assert!(in_tvd_region(slope, differences), "{case}");
            }
        }
    }

    /// The bits that the slope for the negated `differences` must have, for the slope `slope` at
    /// `differences`: those of +0.0 for a zero at an extremum, else those of −σ.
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
    // as the reference's mirror check needs; a zero slope at an extremum is +0.0 either way.
    // Method: every pair of the grid, subnormal differences among them, of the scattered
    // differences and of the large ratios.
    #[test]
    fn limiters_are_symmetric_and_odd_bitwise() {
        for (backward, forward) in pairs(1000) {
            let swapped = slopes((forward, backward));
            let negated = slopes((-backward, -forward));
            for (((name, slope), (_, slope_swapped)), (_, slope_negated)) in
                slopes((backward, forward)).into_iter().zip(swapped).zip(negated)
            {
                // A closure, so that the message is formatted only on a failure, as above.
                let case = || format!("{name}({backward}, {forward})");
                assert_eq!(slope.to_bits(), slope_swapped.to_bits(), "symmetric: {}", case());
                let pair = (backward, forward);
                assert_eq!(negated_bits(slope, pair), slope_negated.to_bits(), "odd: {}", case());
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

    // Goal: each limiter's formula, on dyadic differences. Method: (1, 3) gives minmod 1, MC
    // minmod(2, 6, 2) = 2 and van Leer 2/(1 + 1/3), whose roundings give 1.5, the exact 2·3/4;
    // (3, 6) gives MC minmod(6, 12, 4.5) = 4.5, the mean, and van Leer 6/(1 + 1/2) = 4, every
    // step exact; equal differences give that difference from all three.
    #[test]
    fn limiters_match_their_formulas_on_dyadic_differences() {
        let expected = |backward: f64, forward: f64, values: [f64; 3]| {
            for ((name, slope), value) in slopes((backward, forward)).into_iter().zip(values) {
                assert_eq!(slope.to_bits(), value.to_bits(), "{name}({backward}, {forward})");
            }
        };
        expected(1.0, 3.0, [1.0, 1.5, 2.0]);
        expected(-3.0, -1.0, [-1.0, -1.5, -2.0]);
        expected(3.0, 6.0, [3.0, 4.0, 4.5]);
        expected(0.125, 0.125, [0.125, 0.125, 0.125]);
    }

    // Goal: MC's slope stays finite and in the region where twice a difference overflows, as the
    // module doc's known limit says. Method: Δ⁻ = 1 and Δ⁺ = 1e308, where 2Δ⁺ overflows and the
    // slope is 2Δ⁻ = 2, not the mean; 1e308 and 1.5e308, where both doubled differences
    // overflow and the slope is the mean, 1.25e308.
    #[test]
    fn mc_stays_finite_where_twice_a_difference_overflows() {
        let cases: [(f64, f64, f64); 2] = [(1.0, 1.0e308, 2.0), (1.0e308, 1.5e308, 1.25e308)];
        for (backward, forward, expected) in cases {
            let differences = Differences { backward, forward };
            let slope = MonotonizedCentral::slope(differences);
            let case = format!("MC({backward}, {forward}) = {slope}");
            assert_eq!(slope.to_bits(), expected.to_bits(), "{case}");
            assert!(in_tvd_region(slope, differences), "{case}");
        }
    }

    /// [`in_tvd_region`] for `slope` and the differences `backward` and `forward`.
    fn passes(slope: f64, (backward, forward): (f64, f64)) -> bool {
        in_tvd_region(slope, Differences { backward, forward })
    }

    // Goal: the check rejects each way out of Sweby's region and accepts its edge, with no
    // allowance, in the subnormal range too, and each of its clauses rejects a slope on its own.
    // Method: for Δ⁻ = Δ⁺ = 1, whose bound is 2, the slope 2 passes and 2 + 2ε, one ulp above,
    // fails; for Δ⁻ = Δ⁺ = 2⁻¹⁰⁷⁴, the smallest subnormal, 2⁻¹⁰⁷³ passes and 3 · 2⁻¹⁰⁷⁴, one ulp
    // above, fails. The next cases each fail exactly one clause: for the differences 0.1 and 1,
    // in either order, 0.5 fails the bound on the smaller difference only, beside 0.2, the
    // passing control; 0.5 at an extremum fails the sign test against one difference, for each
    // side; an infinite difference fails with a zero slope; and an infinite slope fails beside
    // the differences 10³⁰⁸, whose doubled bounds overflow to infinity. Then a slope against
    // both differences, one beside a flat side, a NaN slope and a NaN difference each fail more
    // than one clause, and a zero slope of either sign passes at an extremum.
    #[test]
    fn the_tvd_check_rejects_slopes_outside_the_region() {
        assert!(passes(2.0, (1.0, 1.0)), "the bound passes");
        assert!(!passes(2.0 + 2.0 * f64::EPSILON, (1.0, 1.0)), "an ulp above fails");
        let tiny = (SMALLEST_SUBNORMAL, SMALLEST_SUBNORMAL);
        assert!(passes(2.0 * SMALLEST_SUBNORMAL, tiny), "the subnormal bound passes");
        assert!(!passes(3.0 * SMALLEST_SUBNORMAL, tiny), "an ulp above the subnormal one fails");
        assert!(passes(0.2, (0.1, 1.0)), "the bound 2Δ⁻ passes");
        assert!(!passes(0.5, (0.1, 1.0)), "above 2Δ⁻ alone fails");
        assert!(passes(0.2, (1.0, 0.1)), "the bound 2Δ⁺ passes");
        assert!(!passes(0.5, (1.0, 0.1)), "above 2Δ⁺ alone fails");
        assert!(!passes(0.5, (-1.0, 1.0)), "a slope against Δ⁻ alone fails");
        assert!(!passes(0.5, (1.0, -1.0)), "a slope against Δ⁺ alone fails");
        assert!(!passes(0.0, (f64::INFINITY, 1.0)), "an infinite Δ⁻ fails");
        assert!(!passes(0.0, (1.0, f64::INFINITY)), "an infinite Δ⁺ fails");
        let huge = (1.0e308, 1.0e308);
        assert!(!passes(f64::INFINITY, huge), "an infinite slope fails under infinite bounds");
        assert!(!passes(-0.5, (1.0, 1.0)), "a slope against both differences fails");
        assert!(!passes(0.5, (0.0, 1.0)), "a non-zero slope beside a flat side fails");
        assert!(!passes(f64::NAN, (1.0, 1.0)), "a NaN slope fails");
        assert!(!passes(0.0, (f64::NAN, 1.0)), "a NaN difference fails with a zero slope");
        assert!(passes(-0.0, (1.0, -1.0)), "a zero slope of either sign passes");
    }
}
