//! An exact sum of `f64` values, whatever their order, rounded once at the end (ADR-0039).
//!
//! [`ExactSum`] is the small superaccumulator of Neal (2015), "Fast exact summation using small
//! and large superaccumulators", arXiv:1505.05571: a fixed-point number wide enough for every
//! finite `f64`, held in an array of integer limbs. Adding a value is integer arithmetic without
//! rounding, so the result depends on the values alone, not on their order or on how they are
//! split among several accumulators.
//!
//! # The limbs
//!
//! Every finite `f64` is an integer multiple of 2⁻¹⁰⁷⁴, the smallest subnormal number. Limb i
//! counts multiples of 2³²ⁱ⁻¹⁰⁷⁴. The limbs are 64 bits wide and signed, so neighbours overlap, and
//! a limb takes many additions before it must pass a carry to the next one. Passing the carries on
//! leaves each limb but the last in 0..2³², a base-2³² digit, and the sign in the last limb. That
//! form is unique: equal sums have equal limbs.

use core::cmp::Ordering;

/// Number of limbs. A finite `f64` reaches limbs 0 to 64, and its bits end below 2²⁰⁹⁸ multiples
/// of 2⁻¹⁰⁷⁴. The last limb starts at 2²¹¹², so it stays within [`LIMB_MAX`] for more than 2⁷⁶
/// additions of the largest value.
const LIMB_COUNT: usize = 67;

/// Bits by which each limb lies above the one before it.
const DIGIT_BITS: u32 = 32;

/// The largest base-2³² digit, whose bits select the part of a limb that stays when it passes its
/// carry on.
const DIGIT_MAX: u64 = (1 << DIGIT_BITS) - 1;

/// Bits of an `f64` below its exponent.
const FRACTION_BITS: u32 = 52;

/// Selects the bits of an `f64` below its exponent.
const FRACTION_MASK: u64 = (1 << FRACTION_BITS) - 1;

/// Selects the exponent of an `f64`, once its fraction is shifted out.
const EXPONENT_MASK: u64 = 0x7FF;

/// Bound on what one value adds to a limb. The part above the low digit is the largest: a
/// significand of 53 bits, shifted left by at most 31 bits and then right by 32.
const CONTRIBUTION_MAX: u64 = 1 << 52;

/// Bound on the magnitude of each limb, half of what an `i64` holds, so that a carry, which is
/// below 2³¹, always fits on top.
const LIMB_MAX: u64 = 1 << 62;

/// Limit on the values added between two passes of the carries.
const ADDITIONS_MAX: u64 = 1023;

const _: () = assert!(DIGIT_MAX < CONTRIBUTION_MAX, "a digit is at most one more contribution");
const _: () = assert!(
    (ADDITIONS_MAX + 1) * CONTRIBUTION_MAX <= LIMB_MAX,
    "the additions between two passes of the carries, on top of a digit, fit in a limb"
);

/// From this value on, the window of [`rounded_bits`] takes no further digit: it holds at least 65
/// bits, more than the 53 that stay and the one after them that decides the rounding.
const WINDOW_FULL: u128 = 1 << 64;

/// The exact sum of the values added so far.
///
/// It has a fixed size and allocates nothing. Adding is slower than in `reduce::sum_fixed`, so it
/// is for diagnostics, not for the hot path (ADR-0039).
#[derive(Clone, Debug)]
pub struct ExactSum {
    /// The sum in multiples of 2⁻¹⁰⁷⁴, limb i times 2³²ⁱ, with carries not yet passed on.
    limbs: [i64; LIMB_COUNT],
    /// Values added since the carries were last passed on, at most [`ADDITIONS_MAX`].
    additions: u64,
}

impl ExactSum {
    /// The sum of no values.
    #[must_use]
    pub const fn zero() -> Self {
        Self { limbs: [0; LIMB_COUNT], additions: 0 }
    }

    /// Adds a finite value, exactly.
    pub fn add_value(&mut self, value: f64) {
        assert!(value.is_finite(), "a summand must be finite, got {value} (ADR-0005)");
        if self.additions == ADDITIONS_MAX {
            *self = Self::from_limbs(&self.limbs);
        }
        assert!(self.additions < ADDITIONS_MAX, "the limbs have room for one more value");

        // The value is ±significand · 2^(shift − 1074). A subnormal number has the exponent field
        // 0, no implicit leading bit, and the shift of the field 1.
        let bits = value.to_bits();
        let exponent = (bits >> FRACTION_BITS) & EXPONENT_MASK;
        let fraction = bits & FRACTION_MASK;
        let (significand, shift) = if exponent == 0 {
            (fraction, 0)
        } else {
            (fraction | (1 << FRACTION_BITS), exponent - 1)
        };

        let shift_in_digit = shift & u64::from(DIGIT_BITS - 1);
        let digit_low = (significand << shift_in_digit) & DIGIT_MAX;
        let rest_high = significand >> (u64::from(DIGIT_BITS) - shift_in_digit);
        assert!(rest_high < CONTRIBUTION_MAX, "a value adds less than the bound to each limb");

        let Ok(position) = usize::try_from(shift >> DIGIT_BITS.ilog2()) else {
            unreachable!("a limb's position is at most 63");
        };
        let Some([limb_low, limb_high, ..]) = self.limbs.get_mut(position..) else {
            unreachable!("limbs {position} and the next one exist for every finite value");
        };
        if value.is_sign_negative() {
            *limb_low -= digit_low.cast_signed();
            *limb_high -= rest_high.cast_signed();
        } else {
            *limb_low += digit_low.cast_signed();
            *limb_high += rest_high.cast_signed();
        }
        self.additions += 1;
    }

    /// Adds the sum that another accumulator holds, exactly.
    pub fn add_sum(&mut self, other: &Self) {
        *self = Self::from_limbs(&limbs_added(&self.limbs(), &other.limbs()));
    }

    /// The limbs, with the carries passed on: equal sums give equal limbs.
    ///
    /// The limbs of up to 2³⁰ accumulators can be added one by one, with wrapping additions in any
    /// order, and given to [`ExactSum::from_limbs`]. Each limb is below 2³², the last one while the
    /// accumulator holds fewer than 2⁴⁶ values, so the sums are within the bound asserted there.
    #[must_use]
    pub fn limbs(&self) -> [i64; LIMB_COUNT] {
        assert!(self.additions <= ADDITIONS_MAX, "the limbs hold a limited number of additions");
        carried(&self.limbs)
    }

    /// The accumulator that holds the sum of `limbs`, where limb i counts multiples of 2³²ⁱ⁻¹⁰⁷⁴.
    #[must_use]
    pub fn from_limbs(limbs: &[i64; LIMB_COUNT]) -> Self {
        assert!(
            limbs.iter().all(|limb| limb.unsigned_abs() <= LIMB_MAX),
            "each limb is within its bound of 2^62: the sum of too many accumulators' limbs?"
        );
        Self { limbs: carried(limbs), additions: 0 }
    }

    /// The nearest `f64` to the exact sum, and of two equally near ones the one with an even last
    /// bit. A sum of zero is `+0.0`, whatever the signs of the zeros added.
    #[must_use]
    pub fn rounded(&self) -> f64 {
        let digits = self.limbs();
        let [.., last] = digits;
        let negative = last < 0;
        let magnitude = if negative { carried(&digits.map(|digit| -digit)) } else { digits };
        let bits = rounded_bits(&magnitude);
        assert!(bits < f64::INFINITY.to_bits(), "the sum must be within the range of f64");
        let rounded = f64::from_bits(bits);
        if negative { -rounded } else { rounded }
    }
}

/// The limbs of the sum of two accumulators, whose carries have been passed on.
fn limbs_added(first: &[i64; LIMB_COUNT], second: &[i64; LIMB_COUNT]) -> [i64; LIMB_COUNT] {
    let mut sums = *first;
    for (sum, &limb) in sums.iter_mut().zip(second) {
        *sum += limb;
    }
    sums
}

/// The same number with every carry passed on: each limb but the last is in 0..2³², and the last
/// one has the sign of the number.
fn carried(limbs: &[i64; LIMB_COUNT]) -> [i64; LIMB_COUNT] {
    let mut digits = *limbs;
    let [lower @ .., last] = &mut digits;
    let mut carry = 0_i64;
    for limb in lower {
        let total = *limb + carry;
        // In two's complement the low bits are the remainder of the division by 2³² that rounds
        // down, and the arithmetic shift is its quotient, for negative numbers too.
        *limb = total & DIGIT_MAX.cast_signed();
        carry = total >> DIGIT_BITS;
    }
    *last += carry;
    digits
}

/// The bits of the `f64` nearest to a number that is not negative, ties to even, from its digits.
///
/// A number beyond the range of `f64` gives bits from those of infinity on, which are no finite
/// value's: the caller asserts on them.
fn rounded_bits(digits: &[i64; LIMB_COUNT]) -> u64 {
    let [lower @ .., last] = digits;
    assert!(
        lower.iter().all(|digit| (0..=DIGIT_MAX.cast_signed()).contains(digit)),
        "every limb but the last is a digit below 2^32: the carries are passed on"
    );
    assert!(*last >= 0, "the number is a magnitude, so its last limb is not negative");

    // The window takes the digits from the highest down until it has more bits than the rounding
    // needs. Of the digits below it, only whether any is not zero matters.
    let mut window = 0_u128;
    let mut window_shift = 0_u32;
    let mut below_window = 0_u64;
    for digit in digits.iter().rev() {
        if window < WINDOW_FULL {
            window = (window << DIGIT_BITS) | u128::from(digit.cast_unsigned());
        } else {
            below_window |= digit.cast_unsigned();
            window_shift += DIGIT_BITS;
        }
    }

    // The highest 53 bits stay. A number of fewer bits fits as it is, and then the window has
    // reached the lowest digit.
    let window_bits = window.bit_width();
    let dropped_bits = window_bits.saturating_sub(FRACTION_BITS + 1);
    let significand = window >> dropped_bits;
    if dropped_bits == 0 {
        assert_eq!(window_shift, 0, "a number whose bits all stay lies in the window");
    }

    // With the shift in the exponent's place, the leading bit of a normal number adds the 1 by
    // which its exponent field exceeds the shift. A subnormal number has shift 0 and no such bit.
    let Ok(significand_bits) = u64::try_from(significand) else {
        unreachable!("the significand has at most 53 bits");
    };
    let shift = u64::from(window_shift + dropped_bits);
    let bits_down = (shift << FRACTION_BITS) + significand_bits;

    // Twice what is dropped, against one unit of the last bit that stays. Rounding up is the next
    // integer, also where it carries into the exponent.
    let dropped = window - (significand << dropped_bits);
    let dropped_twice = (dropped << 1) | u128::from(below_window != 0);
    match dropped_twice.cmp(&(1 << dropped_bits)) {
        Ordering::Less => bits_down,
        Ordering::Equal => bits_down + (bits_down & 1),
        Ordering::Greater => bits_down + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::{ADDITIONS_MAX, ExactSum, FRACTION_BITS, FRACTION_MASK, LIMB_COUNT, LIMB_MAX};
    use crate::reduce::sum_fixed;

    /// The smallest positive `f64`, 2⁻¹⁰⁷⁴.
    const SMALLEST: f64 = f64::from_bits(1);

    /// 2 to the power of `exponent`, which is that of a normal number.
    fn power_of_two(exponent: i64) -> f64 {
        assert!((-1022..=1023).contains(&exponent), "the power is a normal number");
        f64::from_bits(u64::try_from(exponent + 1023).unwrap() << FRACTION_BITS)
    }

    /// The accumulator that holds the sum of `values`, added one by one.
    fn sum_of(values: &[f64]) -> ExactSum {
        let mut sum = ExactSum::zero();
        for &value in values {
            sum.add_value(value);
        }
        sum
    }

    /// The limbs of all `pieces` added one by one, the last piece first, as threads would add them.
    fn limbs_added_wrapping(pieces: &[ExactSum]) -> [i64; LIMB_COUNT] {
        let mut limbs = [0_i64; LIMB_COUNT];
        for piece in pieces.iter().rev() {
            for (limb, piece_limb) in limbs.iter_mut().zip(piece.limbs()) {
                *limb = limb.wrapping_add(piece_limb);
            }
        }
        limbs
    }

    /// Asserts that `values` add up to `expected`, bit for bit, and their negatives to its
    /// negative.
    fn assert_sum(values: &[f64], expected: f64) {
        let rounded = sum_of(values).rounded();
        assert_eq!(rounded.to_bits(), expected.to_bits(), "{values:?}: {rounded:e}");
        let negatives: Vec<f64> = values.iter().map(|value| -value).collect();
        let rounded_negative = sum_of(&negatives).rounded();
        // A sum of zero is +0.0 for the negatives too.
        let expected_negative = 0.0 - expected;
        assert_eq!(rounded_negative.to_bits(), expected_negative.to_bits(), "{negatives:?}");
    }

    /// A hundred terms ±1/k over 160 powers of two, then the negative of their rounded sum.
    fn terms_that_cancel() -> Vec<f64> {
        let mut terms: Vec<f64> = (1_u32..=100)
            .map(|k_term| {
                let sign = if k_term.is_multiple_of(3) { -1.0 } else { 1.0 };
                let exponent = 40 * i64::from(k_term.rem_euclid(5)) - 80;
                sign / f64::from(k_term) * power_of_two(exponent)
            })
            .collect();
        terms.push(-f64::from_bits(TERMS_ROUNDED_BITS));
        terms
    }

    /// The first hundred of [`terms_that_cancel`], summed exactly and rounded once. Computed with
    /// Python's `fractions.Fraction`.
    const TERMS_ROUNDED_BITS: u64 = 0x44D5_0272_AAA6_8D78;

    /// What the rounding to [`TERMS_ROUNDED_BITS`] leaves: the exact sum of [`terms_that_cancel`],
    /// rounded once. Computed with Python's `fractions.Fraction`.
    const REMAINDER_BITS: u64 = 0x4170_E412_2348_8D1D;

    // Goal: what is left when large terms cancel is exact, however small. Method: compare the
    // bits with sums known exactly, and with one that Python's exact fractions give.
    #[test]
    fn sums_that_cancel_leave_the_exact_remainder() {
        let tiny = power_of_two(-1000);
        assert_sum(&[1.0, tiny, -1.0], tiny);
        assert_sum(&[1.0, 1.0e100, 1.0, -1.0e100], 2.0);
        assert_sum(&[1.0, -tiny, -1.0, tiny], 0.0);
        assert_sum(&[], 0.0);
        assert_sum(&[-0.0, -0.0], 0.0);
        assert_sum(&terms_that_cancel(), f64::from_bits(REMAINDER_BITS));
    }

    // Goal: the ends of the range are exact, and a partial sum may leave the range. Method: add
    // the largest value once and twice and take it away, and count in units of the smallest,
    // across the border between subnormal and normal numbers.
    #[test]
    fn the_largest_and_the_smallest_values_add_exactly() {
        assert_sum(&[f64::MAX], f64::MAX);
        assert_sum(&[f64::MAX, SMALLEST, -f64::MAX], SMALLEST);
        assert_sum(&[f64::MAX, f64::MAX, -f64::MAX], f64::MAX);
        assert_sum(&[SMALLEST, SMALLEST, SMALLEST], f64::from_bits(3));
        let subnormal_max = f64::MIN_POSITIVE.next_down();
        assert_sum(&[subnormal_max, SMALLEST], f64::MIN_POSITIVE);
        assert_sum(&[subnormal_max, f64::MIN_POSITIVE], (2.0 * f64::MIN_POSITIVE).next_down());
        assert_sum(&[f64::MIN_POSITIVE, -SMALLEST], subnormal_max);
    }

    // Goal: a sum halfway between two values rounds to the one with an even last bit, and the
    // smallest value on either side of the tie decides it. Method: 1 is even and its successor
    // odd; the last cases carry into the exponent and stay below infinity.
    #[test]
    fn ties_round_to_even() {
        let half_unit = power_of_two(-53);
        let above_one = 1.0_f64.next_up();
        assert_sum(&[1.0, half_unit], 1.0);
        assert_sum(&[1.0, half_unit, SMALLEST], above_one);
        assert_sum(&[1.0, half_unit, -SMALLEST], 1.0);
        assert_sum(&[above_one, half_unit], above_one.next_up());
        assert_sum(&[above_one, half_unit, SMALLEST], above_one.next_up());
        assert_sum(&[above_one, half_unit, -SMALLEST], above_one);
        assert_sum(&[2.0_f64.next_down(), half_unit], 2.0);
        assert_sum(&[f64::MAX, power_of_two(970), -SMALLEST], f64::MAX);
    }

    // Goal: neither the order nor the split of the values among accumulators changes a bit of the
    // limbs or of the rounded sum. Method: take the terms backwards and in steps of 37, which
    // visits each once, since 37 and 101 have no common factor; and sum pieces apart, then add the
    // accumulators to one another, and their limbs with wrapping additions, last piece first.
    #[test]
    fn any_order_and_any_split_give_the_same_bits() {
        let terms = terms_that_cancel();
        let whole = sum_of(&terms);
        assert_eq!(whole.rounded().to_bits(), REMAINDER_BITS, "the sum is the exact one");

        let backwards: Vec<f64> = terms.iter().rev().copied().collect();
        let count = terms.len();
        let strided: Vec<f64> =
            (0..count).map(|step| terms[(37 * step).rem_euclid(count)]).collect();
        for order in [backwards, strided] {
            assert_eq!(sum_of(&order).limbs(), whole.limbs(), "the order does not matter");
        }

        for piece_length in [7, 50] {
            let pieces: Vec<ExactSum> = terms.chunks(piece_length).map(sum_of).collect();
            let mut merged = ExactSum::zero();
            for piece in pieces.iter().rev() {
                merged.add_sum(piece);
            }
            assert_eq!(merged.limbs(), whole.limbs(), "pieces of {piece_length}, added");
            let taken = ExactSum::from_limbs(&limbs_added_wrapping(&pieces));
            assert_eq!(taken.limbs(), whole.limbs(), "pieces of {piece_length}, by their limbs");
            assert_eq!(taken.rounded().to_bits(), REMAINDER_BITS, "pieces of {piece_length}");
        }
    }

    // Goal: more values than the limbs hold without passing their carries on add exactly. Method:
    // add one value, whose bits are all ones and shifted as far as they go within a digit, so that
    // it fills a limb fastest. IEEE multiplication rounds n times the value once, as the sum does.
    #[test]
    fn many_values_pass_their_carries_on() {
        let fullest = f64::from_bits((1056 << FRACTION_BITS) | FRACTION_MASK);
        let count = u32::try_from(2 * ADDITIONS_MAX + 3).unwrap();
        for value in [fullest, -fullest] {
            let mut sum = ExactSum::zero();
            for _ in 0..count {
                sum.add_value(value);
            }
            let product = f64::from(count) * value;
            assert_eq!(sum.rounded().to_bits(), product.to_bits(), "{count} times {value:e}");
        }
    }

    // Goal: where `sum_fixed` is exact, on small integers, the two agree.
    #[test]
    fn integers_add_as_in_sum_fixed() {
        let values: Vec<f64> = (-20..=83).map(f64::from).collect();
        assert_sum(&values, sum_fixed(&values));
    }

    // Goal: an infinite value fails at the addition (negative space).
    #[test]
    #[should_panic(expected = "a summand must be finite")]
    fn a_value_that_is_not_finite_is_refused() {
        let sum = sum_of(&[1.0, f64::NEG_INFINITY]);
        unreachable!("the sum must panic, not return {sum:?}");
    }

    // Goal: a NaN fails at the addition too (negative space).
    #[test]
    #[should_panic(expected = "a summand must be finite")]
    fn a_nan_is_refused() {
        let sum = sum_of(&[f64::NAN]);
        unreachable!("the sum must panic, not return {sum:?}");
    }

    // Goal: a sum beyond the range fails instead of giving an infinity. Method: the largest value
    // is odd, so half a unit of its last bit more is a tie that rounds away from it, out of range.
    #[test]
    #[should_panic(expected = "the sum must be within the range of f64")]
    fn a_sum_beyond_the_range_is_refused() {
        let rounded = sum_of(&[f64::MAX, power_of_two(970)]).rounded();
        unreachable!("the sum must panic, not round to {rounded}");
    }

    // Goal: limbs that no permitted number of accumulators adds up to are refused.
    #[test]
    #[should_panic(expected = "each limb is within its bound")]
    fn a_limb_beyond_its_bound_is_refused() {
        let mut limbs = [0_i64; LIMB_COUNT];
        limbs[3] = -LIMB_MAX.cast_signed() - 1;
        let sum = ExactSum::from_limbs(&limbs);
        unreachable!("the limbs must panic, not give {sum:?}");
    }
}
