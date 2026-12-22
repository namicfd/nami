//! Linear axes: the range an axis covers, its ticks at round numbers and their labels
//! (ADR-20261217-0004, point 5).
//!
//! An axis covers its values: it runs from the tick at or below the lowest value to the tick at
//! or above the highest, so a tick stands at each end. Its ticks are one round step apart,
//! 1, 2 or 5 × 10ᵏ, the smallest such step that divides the axis into at most the intervals
//! asked for. The step is found with a bounded loop over the decades and `floor`, without a
//! logarithm. A tick's value is its count of 10ᵏ, `index × mantissa`, times or over the power of
//! ten. For steps from 10⁻²² to 5 × 10²², whose powers of ten a double holds exactly, that is the
//! decimal rounded once, so the tick's label reads back as its value. Beyond, the power is
//! itself rounded, the same way on every platform, so a tick can fall just short of the round
//! end it is labelled, and a larger step be the smallest that fits: 0 to 10²⁵ in at most five
//! intervals takes the step 5 × 10²⁴, up to 1.5 × 10²⁵, because the tick labelled `1e25` of the
//! step 2 × 10²⁴ lies just below 10²⁵. The axis still covers the range.
//!
//! A range of one value has no scale: [`widened`] states the rule that widens it. A range
//! narrower than 10⁻¹² of its magnitude counts as one value, its midpoint.

use anyhow::{Result, ensure};
use kernels::math;

/// The decade of the smallest step, 1 × 10⁻³⁰⁰.
const DECADE_LOWEST: i32 = -300;

/// The decade of the largest step, 5 × 10³⁰⁰.
const DECADE_HIGHEST: i32 = 300;

/// The mantissas of a round step, smallest first.
const MANTISSAS: [f64; 3] = [1.0, 2.0, 5.0];

/// The largest magnitude of a value that an axis takes. Widened and rounded out to ticks, its
/// range stays within two intervals of the largest step.
const MAGNITUDE_LIMIT: f64 = 1.0e300;

/// The smallest that the largest magnitude of the values an axis takes may be, other than zero,
/// and the smallest magnitude of a value that [`widened`] takes, other than zero. A tenth of it,
/// the half-width it is widened by, is the smallest step. A range of such values, wider than
/// [`RESOLUTION`] of their magnitude, has a target step, its width over at most [`INTERVALS_LIMIT`]
/// intervals, of at least 10⁻³¹³, which never underflows to zero.
const WIDENED_SMALLEST: f64 = 1.0e-299;

/// A value is widened by its magnitude divided by this: by a tenth, on each side.
const WIDENING_DIVISOR: f64 = 10.0;

/// A range narrower than this fraction of its magnitude counts as one value. A step tried on a
/// wider range, at least half the range over at most [`INTERVALS_LIMIT`] intervals, is then at
/// least 5 × 10⁻¹⁵ of the magnitude, so a tick's count of `10ᵏ`, `index × mantissa`, stays
/// near 10¹⁵ at most: a whole number that a double holds exactly.
const RESOLUTION: f64 = 1.0e-12;

/// The fewest intervals an axis is divided into: values on both sides of zero need two.
const INTERVALS_FEWEST: u32 = 2;

/// The most intervals an axis is divided into.
const INTERVALS_LIMIT: u32 = 100;

/// 2⁵³: every whole number of smaller magnitude is a double.
const WHOLE_LIMIT: f64 = 9_007_199_254_740_992.0;

/// The lowest decade of a step whose labels are plain decimals, such as `0.99995`. Labels of
/// smaller and larger steps are written in scientific form, such as `2.5e-7`.
const PLAIN_LOWEST: i32 = -5;

/// The highest decade of a step whose labels are plain decimals, such as `1500000`.
const PLAIN_HIGHEST: i32 = 5;

/// The lowest and the highest of some values.
#[derive(Clone, Copy, Debug)]
pub struct Extent {
    /// The lowest value.
    pub low: f64,
    /// The highest value, at least `low`.
    pub high: f64,
}

impl Extent {
    /// The extent of one value, which must be finite.
    #[must_use]
    pub fn single(value: f64) -> Self {
        assert!(value.is_finite(), "an extent's value must be finite, got {value}");
        let extent = Self { low: value, high: value };
        extent.assert_valid();
        extent
    }

    /// This extent, grown to include `value`, which must be finite.
    #[must_use]
    pub fn including(self, value: f64) -> Self {
        self.assert_valid();
        assert!(value.is_finite(), "an extent's value must be finite, got {value}");
        let grown = Self { low: math::min(self.low, value), high: math::max(self.high, value) };
        grown.assert_valid();
        grown
    }

    /// Asserts that both ends are finite and in order.
    fn assert_valid(self) {
        assert!(self.low.is_finite(), "an extent's low end must be finite, got {}", self.low);
        assert!(self.high.is_finite(), "an extent's high end must be finite, got {}", self.high);
        assert!(self.low <= self.high, "an extent's ends must be in order, got {self:?}");
    }
}

/// A tick of an axis: a round value and its label.
#[derive(Clone, Debug)]
pub struct Tick {
    /// The value of a round decimal, as a double: the decimal rounded once, for steps from
    /// 10⁻²² to 5 × 10²².
    pub value: f64,
    /// The decimal, written out.
    pub label: String,
}

/// A linear axis: the range it covers and its ticks, from its low end to its high end.
#[derive(Clone, Debug)]
pub struct Axis {
    /// The low end, the value of the first tick.
    pub low: f64,
    /// The high end, the value of the last tick, above `low`.
    pub high: f64,
    /// The ticks, one step apart, from `low` to `high`.
    pub ticks: Box<[Tick]>,
}

impl Axis {
    /// The linear axis that covers `extent` with round ticks, divided into at most `intervals`
    /// intervals, from 2 to 100. A range of one value is first [`widened`].
    ///
    /// # Errors
    ///
    /// A value of magnitude above 10³⁰⁰, or values whose largest magnitude is below 10⁻²⁹⁹ but
    /// not zero, or a range of one value whose midpoint's magnitude is ([`widened`]).
    pub fn linear(extent: Extent, intervals: u32) -> Result<Self> {
        extent.assert_valid();
        assert!(
            intervals >= INTERVALS_FEWEST,
            "an axis has at least {INTERVALS_FEWEST} intervals, got {intervals}"
        );
        assert!(
            intervals <= INTERVALS_LIMIT,
            "an axis has at most {INTERVALS_LIMIT} intervals, got {intervals}"
        );
        let magnitude = math::max(extent.low.abs(), extent.high.abs());
        ensure!(
            magnitude <= MAGNITUDE_LIMIT,
            "an axis takes values of magnitude up to {MAGNITUDE_LIMIT:e}, got {magnitude:e}"
        );
        ensure!(
            magnitude == 0.0 || magnitude >= WIDENED_SMALLEST,
            "the values {extent:?} are too small for an axis: their largest magnitude is below \
             {WIDENED_SMALLEST:e} and not zero"
        );
        let span = extent.high - extent.low;
        let covered =
            if span <= RESOLUTION * magnitude { widened(extent.low + span / 2.0)? } else { extent };
        let axis = Step::fitting(covered, intervals).axis(covered);
        assert!(axis.low <= extent.low, "the axis {axis:?} must reach down to {extent:?}");
        assert!(axis.high >= extent.high, "the axis {axis:?} must reach up to {extent:?}");
        Ok(axis)
    }
}

/// The range that a range of one value, `value`, is widened to: `value ± |value| / 10`, or −1
/// to 1 for zero.
///
/// So 3 becomes 2.7 to 3.3, −2 becomes −2.2 to −1.8, and 0 becomes −1 to 1. The axis then rounds
/// these ends out to its ticks.
///
/// # Errors
///
/// A value of magnitude above 10³⁰⁰, or a value other than zero of magnitude below 10⁻²⁹⁹, whose
/// widened range would span fewer than two of the smallest steps, 10⁻³⁰⁰.
pub fn widened(value: f64) -> Result<Extent> {
    assert!(value.is_finite(), "a widened value must be finite, got {value}");
    let magnitude = value.abs();
    ensure!(
        magnitude <= MAGNITUDE_LIMIT,
        "an axis takes values of magnitude up to {MAGNITUDE_LIMIT:e}, got {magnitude:e}"
    );
    if magnitude == 0.0 {
        return Ok(Extent { low: -1.0, high: 1.0 });
    }
    ensure!(
        magnitude >= WIDENED_SMALLEST,
        "a range of the one value {value:e} is too narrow for an axis: its magnitude is below \
         {WIDENED_SMALLEST:e}"
    );
    let half = magnitude / WIDENING_DIVISOR;
    let extent = Extent { low: value - half, high: value + half };
    extent.assert_valid();
    assert!(extent.low < extent.high, "widening {value:e} must give a range, got {extent:?}");
    Ok(extent)
}

/// A round step, `mantissa × 10^decade`.
#[derive(Clone, Copy, Debug)]
struct Step {
    /// 1, 2 or 5.
    mantissa: f64,
    /// The power of ten, from [`DECADE_LOWEST`] to [`DECADE_HIGHEST`].
    decade: i32,
}

/// The indices of an axis's end ticks. Tick `index` lies `index` steps from zero.
#[derive(Clone, Copy, Debug)]
struct Ends {
    /// The index of the tick at the low end.
    low: f64,
    /// The index of the tick at the high end.
    high: f64,
}

impl Step {
    /// The smallest round step that divides `extent`, rounded out to its ticks, into at most
    /// `intervals` intervals. `extent` is wider than 10⁻¹² of its magnitude, which is at most
    /// 1.1 × 10³⁰⁰.
    fn fitting(extent: Extent, intervals: u32) -> Self {
        extent.assert_valid();
        let limit = f64::from(intervals);
        let target = (extent.high - extent.low) / limit;
        assert!(target > 0.0, "a step divides a range wider than zero, got {extent:?}");
        // A running power of ten, a few roundings off. It only skips the steps below half the
        // target, which cannot fit, before their indices grow large; the fit is decided on
        // each candidate's own ticks (`tick`).
        let mut power = 1.0 / power_of_ten(DECADE_LOWEST.unsigned_abs());
        for decade in DECADE_LOWEST..=DECADE_HIGHEST {
            let fit =
                MANTISSAS.into_iter().map(|mantissa| Self { mantissa, decade }).find(|step| {
                    2.0 * step.mantissa * power >= target && step.ends(extent).intervals() <= limit
                });
            if let Some(step) = fit {
                return step;
            }
            power *= 10.0;
        }
        unreachable!("5e300 divides {extent:?}, of magnitude at most 1.1e300, into two intervals")
    }

    /// The step's value.
    fn value(self) -> f64 {
        let value = scaled(self.mantissa, self.decade);
        assert!(value.is_finite(), "the step {self:?} must be finite");
        assert!(value > 0.0, "the step {self:?} must be above zero");
        value
    }

    /// The value of tick `index`: its count, `index × mantissa`, scaled by `10^decade`
    /// ([`scaled`]).
    fn tick(self, index: f64) -> f64 {
        let count = self.count(index);
        let value = scaled(count, self.decade);
        assert!(value.is_finite(), "tick {index} of {self:?} must be finite");
        value
    }

    /// The count of `10^decade` that tick `index` stands for: a whole number below 2⁵³.
    fn count(self, index: f64) -> f64 {
        assert!(index.fract() == 0.0, "a tick's index must be whole, got {index}");
        let count = index * self.mantissa;
        assert!(count.abs() < WHOLE_LIMIT, "tick {index} of {self:?} must count exactly");
        // A ceiling of a small negative quotient is −0; the tick at zero is +0 from either side.
        if count == 0.0 { 0.0 } else { count }
    }

    /// The indices of the ticks at or below `extent.low` and at or above `extent.high`.
    fn ends(self, extent: Extent) -> Ends {
        let step = self.value();
        assert!(
            (extent.low / step).is_finite(),
            "the step {self:?} must be large enough for {extent:?}"
        );
        assert!(
            (extent.high / step).is_finite(),
            "the step {self:?} must be large enough for {extent:?}"
        );
        Ends { low: self.at_or_below(extent.low), high: self.at_or_above(extent.high) }
    }

    /// The index of the highest tick at or below `value`.
    fn at_or_below(self, value: f64) -> f64 {
        // The quotient is rounded twice, so its floor may be one off either way.
        let mut index = (scaled(value, -self.decade) / self.mantissa).floor();
        if self.tick(index + 1.0) <= value {
            index += 1.0;
        }
        if self.tick(index) > value {
            index -= 1.0;
        }
        assert!(self.tick(index) <= value, "tick {index} of {self:?} must be at or below {value}");
        assert!(self.tick(index + 1.0) > value, "tick {index} of {self:?} must be the highest");
        index
    }

    /// The index of the lowest tick at or above `value`.
    fn at_or_above(self, value: f64) -> f64 {
        // The quotient is rounded twice, so its ceiling may be one off either way.
        let mut index = (scaled(value, -self.decade) / self.mantissa).ceil();
        if self.tick(index - 1.0) >= value {
            index -= 1.0;
        }
        if self.tick(index) < value {
            index += 1.0;
        }
        assert!(self.tick(index) >= value, "tick {index} of {self:?} must be at or above {value}");
        assert!(self.tick(index - 1.0) < value, "tick {index} of {self:?} must be the lowest");
        index
    }

    /// The axis from the tick at or below `extent.low` to the tick at or above `extent.high`.
    fn axis(self, extent: Extent) -> Axis {
        let ends = self.ends(extent);
        let intervals = ends.intervals();
        assert!(intervals >= 1.0, "an axis has at least one interval, got {ends:?}");
        assert!(
            intervals <= f64::from(INTERVALS_LIMIT),
            "an axis has at most {INTERVALS_LIMIT} intervals, got {ends:?}"
        );
        let mut ticks = Vec::new();
        for offset in 0..=INTERVALS_LIMIT {
            let index = ends.low + f64::from(offset);
            if index > ends.high {
                break;
            }
            ticks.push(Tick { value: self.tick(index), label: self.label(index) });
        }
        Axis { low: self.tick(ends.low), high: self.tick(ends.high), ticks: ticks.into() }
    }

    /// The label of tick `index`: plain for the decades from [`PLAIN_LOWEST`] to
    /// [`PLAIN_HIGHEST`], with as many decimals as the step has, else scientific.
    fn label(self, index: f64) -> String {
        let count = self.count(index);
        // A whole number below 2⁵³ displays as its digits, with no exponent and no point.
        let digits = format!("{}", count.abs());
        assert!(
            digits.chars().all(|character| character.is_ascii_digit()),
            "a count displays as digits, got {digits}"
        );
        let sign = if count < 0.0 { "-" } else { "" };
        let unsigned = if (PLAIN_LOWEST..=PLAIN_HIGHEST).contains(&self.decade) {
            plain(&digits, self.decade)
        } else {
            scientific(&digits, self.decade)
        };
        format!("{sign}{unsigned}")
    }
}

impl Ends {
    /// The number of intervals between the two ends.
    fn intervals(self) -> f64 {
        assert!(self.low.is_finite(), "an end index must be finite, got {self:?}");
        assert!(self.low <= self.high, "the end indices must be in order, got {self:?}");
        self.high - self.low
    }
}

/// `digits × 10^decade`, written as a plain decimal with `-decade` decimals when `decade` is
/// negative: `5` at −2 is `0.05`, `125` at −1 is `12.5`, and `15` at 2 is `1500`.
fn plain(digits: &str, decade: i32) -> String {
    assert!(!digits.is_empty(), "a count has at least one digit");
    assert!(
        (PLAIN_LOWEST..=PLAIN_HIGHEST).contains(&decade),
        "a plain label's decade lies from {PLAIN_LOWEST} to {PLAIN_HIGHEST}, got {decade}"
    );
    if decade >= 0 {
        if digits == "0" {
            return digits.to_owned();
        }
        let mut text = digits.to_owned();
        for _ in 0..decade {
            text.push('0');
        }
        return text;
    }
    let places = decade.unsigned_abs();
    let length = u32::try_from(digits.len()).expect("a count below 2^53 has at most 16 digits");
    // Leading zeros, so that at least one digit stands before the point.
    let mut padded = String::new();
    for _ in length..=places {
        padded.push('0');
    }
    padded.push_str(digits);
    let whole = length.max(places + 1) - places;
    let mut text = String::new();
    for (written, digit) in (0..).zip(padded.chars()) {
        if written == whole {
            text.push('.');
        }
        text.push(digit);
    }
    assert!(text.contains('.'), "a label with decimals has a point, got {text}");
    text
}

/// `digits × 10^decade` in scientific form, with no trailing zeros: `15` at −15 is `1.5e-14`,
/// `10` at −14 is `1e-13`, and `0` is `0`.
fn scientific(digits: &str, decade: i32) -> String {
    assert!(!digits.is_empty(), "a count has at least one digit");
    assert!(
        !(PLAIN_LOWEST..=PLAIN_HIGHEST).contains(&decade),
        "a scientific label's decade lies outside {PLAIN_LOWEST} to {PLAIN_HIGHEST}, got {decade}"
    );
    if digits == "0" {
        return digits.to_owned();
    }
    let mut characters = digits.chars();
    let lead = characters.next().expect("a count has at least one digit");
    let rest = characters.as_str();
    let shift = i32::try_from(rest.len()).expect("a count below 2^53 has at most 16 digits");
    let exponent = decade + shift;
    let fraction = rest.trim_end_matches('0');
    if fraction.is_empty() {
        format!("{lead}e{exponent}")
    } else {
        format!("{lead}.{fraction}e{exponent}")
    }
}

/// `value` times or over `10^|decade|`, for a decade of magnitude at most 300, with one rounding.
/// The power is exact up to 10²², so there the result is `value × 10^decade` rounded once;
/// beyond, the power is itself rounded, the same way on every platform.
fn scaled(value: f64, decade: i32) -> f64 {
    let power = power_of_ten(decade.unsigned_abs());
    let product = if decade >= 0 { value * power } else { value / power };
    assert!(value.is_finite(), "a scaled value must be finite, got {value}");
    assert!(product.is_finite(), "{value} × 10^{decade} must be finite");
    product
}

/// 10^exponent, for an exponent of at most 300: a fixed sequence of multiplications, exact up to
/// 10²², the largest power of ten that a double holds.
fn power_of_ten(exponent: u32) -> f64 {
    assert!(exponent <= DECADE_HIGHEST.unsigned_abs(), "10^{exponent} is beyond the decades");
    let mut power = 1.0_f64;
    for _ in 0..exponent {
        power *= 10.0;
    }
    assert!(power.is_finite(), "10^{exponent} must be finite");
    power
}

#[cfg(test)]
mod tests {
    use super::{Axis, Extent, widened};

    /// Asserts what every axis holds, on the axis over `extent` with at most `intervals`
    /// intervals, and returns it: its ends are its first and last ticks and cover the extent, it
    /// has at most `intervals` intervals, its ticks are one round step apart, and each label
    /// reads back as its tick's value, bit for bit.
    fn assert_covers(extent: Extent, intervals: u32) -> Axis {
        let axis = Axis::linear(extent, intervals).expect("an axis");
        let first = axis.ticks.first().expect("a first tick");
        let last = axis.ticks.last().expect("a last tick");
        assert_eq!(first.value.to_bits(), axis.low.to_bits(), "{axis:?} starts at its first tick");
        assert_eq!(last.value.to_bits(), axis.high.to_bits(), "{axis:?} ends at its last tick");
        assert!(axis.low <= extent.low, "{axis:?} covers {extent:?}");
        assert!(axis.high >= extent.high, "{axis:?} covers {extent:?}");
        let count = u32::try_from(axis.ticks.len()).expect("a few ticks");
        assert!(count >= 2, "{axis:?} has two ticks at least");
        assert!(count <= intervals + 1, "{axis:?} has at most {intervals} intervals");
        for tick in &axis.ticks {
            let read: f64 = tick.label.parse().expect("a label is a number");
            assert_eq!(read.to_bits(), tick.value.to_bits(), "{tick:?} reads back as its value");
        }
        let step = axis.ticks[1].value - axis.ticks[0].value;
        let round = (-30..=30).any(|decade| {
            ["1", "2", "5"].iter().any(|mantissa| {
                let candidate: f64 = format!("{mantissa}e{decade}").parse().expect("a number");
                (step - candidate).abs() <= 1.0e-9 * candidate
            })
        });
        assert!(round, "{axis:?} has a round step, got {step}");
        for (index, tick) in (0..).zip(axis.ticks.iter()) {
            let expected = axis.low + f64::from(index) * step;
            let slack = 1.0e-9 * (expected.abs() + step);
            assert!((tick.value - expected).abs() <= slack, "{tick:?} is a whole step on");
        }
        axis
    }

    /// Asserts that the axis over `extent` with at most `intervals` intervals has the tick labels
    /// `expected`, and what [`assert_covers`] checks.
    fn assert_labels(extent: Extent, intervals: u32, expected: &[&str]) {
        let axis = assert_covers(extent, intervals);
        let labels: Vec<&str> = axis.ticks.iter().map(|tick| tick.label.as_str()).collect();
        assert_eq!(labels, expected, "the labels of the axis over {extent:?}");
    }

    // Goal: an axis's ticks are round numbers, 1, 2 or 5 × 10ᵏ apart, the smallest such step
    // that fits, and they cover the range, a tick at each end of the axis. Method: pin the labels
    // of ranges below one, across zero, far above one and needing scientific labels, which read
    // back as the ticks' values; then check the properties on more ranges and interval counts.
    #[test]
    fn ticks_are_round_numbers_that_cover_the_range() {
        let unit = Extent { low: 0.13, high: 0.87 };
        assert_labels(unit, 5, &["0.0", "0.2", "0.4", "0.6", "0.8", "1.0"]);
        let across = Extent { low: -0.37, high: 12.4 };
        assert_labels(across, 8, &["-2", "0", "2", "4", "6", "8", "10", "12", "14"]);
        let large = Extent { low: 1234.0, high: 98_765.0 };
        assert_labels(large, 5, &["0", "20000", "40000", "60000", "80000", "100000"]);
        let small = Extent { low: 1.0e-9, high: 3.0e-9 };
        assert_labels(small, 4, &["1e-9", "1.5e-9", "2e-9", "2.5e-9", "3e-9"]);
        let close = Extent { low: 0.999, high: 1.0 };
        assert_labels(close, 5, &["0.9990", "0.9992", "0.9994", "0.9996", "0.9998", "1.0000"]);
        let ranges = [(-1.0e-13, 7.0e-14), (0.001, 0.0042), (-5.5, -0.25), (17.0, 17.3)];
        let more = [(-3.0e7, 9.9e8), (1.0e20, 3.0e21), (0.999, 1.0), (-1.0, 1.0)];
        for (low, high) in ranges.into_iter().chain(more) {
            for intervals in [2, 3, 5, 8, 10, 100] {
                let _axis = assert_covers(Extent { low, high }, intervals);
            }
        }
    }

    // Goal: a range of one value is widened by the rule that `widened` states, the value ± a
    // tenth of its magnitude, or −1 to 1 for zero, and a range narrower than 10⁻¹² of its
    // magnitude counts as one value; a value too small to widen, values too small or too large
    // for an axis, and a range as narrow as the smallest subnormal, whose step would underflow,
    // are refused rather than floored. Method: pin the widened ranges bit for bit and the labels
    // of the axes over them, and check each refusal's message.
    #[test]
    fn a_range_of_one_value_is_widened_by_its_rule() {
        let three = widened(3.0).expect("a range");
        assert_eq!(three.low.to_bits(), 2.7_f64.to_bits(), "3 widens down to 2.7");
        assert_eq!(three.high.to_bits(), 3.3_f64.to_bits(), "3 widens up to 3.3");
        let negative = widened(-2.0).expect("a range");
        assert_eq!(negative.low.to_bits(), (-2.2_f64).to_bits(), "-2 widens down to -2.2");
        assert_eq!(negative.high.to_bits(), (-1.8_f64).to_bits(), "-2 widens up to -1.8");
        let zero = widened(0.0).expect("a range");
        assert_eq!(zero.low.to_bits(), (-1.0_f64).to_bits(), "0 widens down to -1");
        assert_eq!(zero.high.to_bits(), 1.0_f64.to_bits(), "0 widens up to 1");
        assert_labels(Extent::single(3.0), 5, &["2.6", "2.8", "3.0", "3.2", "3.4"]);
        assert_labels(Extent::single(-2.0), 4, &["-2.2", "-2.1", "-2.0", "-1.9", "-1.8"]);
        assert_labels(Extent::single(0.0), 4, &["-1.0", "-0.5", "0.0", "0.5", "1.0"]);
        let nearly_one = Extent { low: 1.0, high: 1.0 + f64::EPSILON };
        assert_labels(nearly_one, 4, &["0.90", "0.95", "1.00", "1.05", "1.10"]);
        let tiny = widened(1.0e-305).expect_err("too small to widen");
        assert!(tiny.to_string().contains("too narrow"), "the refusal says why: {tiny}");
        let one_tiny = Axis::linear(Extent::single(1.0e-305), 4).expect_err("too small");
        assert!(one_tiny.to_string().contains("too small"), "the refusal says why: {one_tiny}");
        let subnormal = Extent { low: 0.0, high: f64::from_bits(1) };
        let underflow = Axis::linear(subnormal, 4).expect_err("too small for an axis");
        assert!(underflow.to_string().contains("too small"), "the refusal says why: {underflow}");
        let huge = Axis::linear(Extent { low: 0.0, high: 1.0e301 }, 4).expect_err("too large");
        assert!(huge.to_string().contains("magnitude up to"), "the refusal says why: {huge}");
    }
}
