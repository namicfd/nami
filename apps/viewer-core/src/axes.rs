//! Linear and logarithmic axes: the range an axis covers, its ticks at round numbers and their
//! labels (ADR-20261217-0004, point 5).
//!
//! A linear axis covers its values: it runs from the tick at or below the lowest value to the tick
//! at or above the highest, so a tick stands at each end. Its ticks are one round step apart,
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
//!
//! A logarithmic axis covers positive values and ticks at powers of ten, a whole number of decades
//! apart: the fewest that divide it into at most the intervals asked for and keep its ends from
//! 10⁻³⁰⁰ to 10³⁰⁰. A tick stands at each of its ends too. [`Axis::fraction`] says where a value
//! lies along either kind of axis.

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

/// The largest value that a logarithmic axis takes, and [`WIDENED_SMALLEST`] is the smallest: one
/// decade inside those of the ticks, which leaves room to widen a range of one power of ten.
const LOGARITHMIC_LIMIT: f64 = 1.0e299;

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
        Self { low: value, high: value }
    }

    /// This extent, grown to include `value`, which must be finite.
    #[must_use]
    pub fn including(self, value: f64) -> Self {
        self.assert_valid();
        assert!(value.is_finite(), "an extent's value must be finite, got {value}");
        Self { low: math::min(self.low, value), high: math::max(self.high, value) }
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

/// How the values of an axis are spread along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// Equal differences lie equally far apart.
    Linear,
    /// Equal ratios lie equally far apart.
    Logarithmic,
}

/// An axis: the range it covers and its ticks, from its low end to its high end.
#[derive(Clone, Debug)]
pub struct Axis {
    /// How its values are spread along it.
    pub scale: Scale,
    /// The low end, the value of the first tick.
    pub low: f64,
    /// The high end, the value of the last tick, above `low`.
    pub high: f64,
    /// The ticks from `low` to `high`, one step apart, or a whole number of decades on a
    /// logarithmic axis.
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
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        assert_intervals(intervals);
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

    /// The logarithmic axis that covers `extent` with ticks at powers of ten, divided into at most
    /// `intervals` intervals, from 2 to 100. A range of one value that is itself a tick's, such as
    /// 100, is widened by a decade on each side. Beyond 10⁻²² to 10²² a tick's power of ten is
    /// itself rounded, so there the double nearest a power of ten may lie just beside its tick, and
    /// is then inside a decade like any other value.
    ///
    /// # Errors
    ///
    /// A value that is not above zero, which has no logarithm, or one below 10⁻²⁹⁹ or above 10²⁹⁹.
    pub fn logarithmic(extent: Extent, intervals: u32) -> Result<Self> {
        extent.assert_valid();
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        assert_intervals(intervals);
        ensure!(
            extent.low > 0.0,
            "a logarithmic axis takes values above zero only, got {:e}",
            extent.low
        );
        ensure!(
            extent.low >= WIDENED_SMALLEST && extent.high <= LOGARITHMIC_LIMIT,
            "a logarithmic axis takes values from {WIDENED_SMALLEST:e} to {LOGARITHMIC_LIMIT:e}, \
             got {:e} to {:e}",
            extent.low,
            extent.high
        );
        let axis = Decades::fitting(extent, intervals).axis();
        assert!(axis.low <= extent.low, "the axis {axis:?} must reach down to {extent:?}");
        assert!(axis.high >= extent.high, "the axis {axis:?} must reach up to {extent:?}");
        Ok(axis)
    }

    /// How far along the axis `value` lies, as a fraction of its length: 0 at the low end and 1 at
    /// the high end. The axis must cover `value`.
    #[must_use]
    pub fn fraction(&self, value: f64) -> f64 {
        assert!(value >= self.low, "{value} lies below the axis from {}", self.low);
        assert!(value <= self.high, "{value} lies above the axis up to {}", self.high);
        match self.scale {
            Scale::Linear => (value - self.low) / (self.high - self.low),
            Scale::Logarithmic => {
                let low = math::log(self.low);
                (math::log(value) - low) / (math::log(self.high) - low)
            }
        }
    }

    /// How far `value` lies from the axis's high end, as a fraction of its length: 1 at the low
    /// end and 0 at the high end. It is [`Axis::fraction`] from the other end, computed from there
    /// and so rounded on its own. The axis must cover `value`.
    #[must_use]
    pub fn fraction_from_high(&self, value: f64) -> f64 {
        assert!(value >= self.low, "{value} lies below the axis from {}", self.low);
        assert!(value <= self.high, "{value} lies above the axis up to {}", self.high);
        match self.scale {
            Scale::Linear => (self.high - value) / (self.high - self.low),
            Scale::Logarithmic => {
                let high = math::log(self.high);
                (high - math::log(value)) / (high - math::log(self.low))
            }
        }
    }
}

/// Asserts that an axis may be divided into `intervals` intervals.
fn assert_intervals(intervals: u32) {
    assert!(
        intervals >= INTERVALS_FEWEST,
        "an axis has at least {INTERVALS_FEWEST} intervals, got {intervals}"
    );
    assert!(
        intervals <= INTERVALS_LIMIT,
        "an axis has at most {INTERVALS_LIMIT} intervals, got {intervals}"
    );
}

/// The ticks of a logarithmic axis: the powers of ten from `10^low` to `10^high`, `stride` decades
/// apart.
#[derive(Clone, Copy, Debug)]
struct Decades {
    /// The exponent at the low end, a multiple of the stride.
    low: i32,
    /// The exponent at the high end, a multiple of the stride above `low`.
    high: i32,
    /// The decades from one tick to the next, at least 1.
    stride: i32,
}

impl Decades {
    /// The ticks with the smallest stride that cover `extent`, whose ends lie from 10⁻²⁹⁹ to
    /// 10²⁹⁹, in at most `intervals` intervals, and that lie from 10⁻³⁰⁰ to 10³⁰⁰ themselves.
    fn fitting(extent: Extent, intervals: u32) -> Self {
        assert!(extent.low > 0.0, "a logarithm needs positive values, got {extent:?}");
        // #[gamma::skip(range, expr, reason = "the extent lies a decade inside the range")]
        let mut decades = DECADE_LOWEST..=DECADE_HIGHEST;
        let above = decades.clone().find(|&decade| scaled(1.0, decade) >= extent.high);
        let below = decades.rfind(|&decade| scaled(1.0, decade) <= extent.low);
        let (Some(mut low), Some(mut high)) = (below, above) else {
            unreachable!("1e-300 and 1e300 lie around {extent:?}")
        };
        if low == high {
            low -= 1;
            high += 1;
        }
        // #[gamma::skip(literal.int_increment, literal.int_decrement, reason = "it is not read")]
        let each = Self { low, high, stride: 1 };
        let limit = i32::try_from(intervals).expect("an axis has at most 100 intervals");
        // #[gamma::skip(range, expr, reason = "a stride of 299 decades covers every range")]
        let strides = 1..=DECADE_HIGHEST;
        let mut candidates = strides.map(|stride| each.rounded_out(stride));
        let fit = candidates.find(|ticks| {
            let is_inside = ticks.low >= DECADE_LOWEST && ticks.high <= DECADE_HIGHEST;
            is_inside && ticks.intervals() <= limit
        });
        fit.expect("a stride of 300 decades covers every range in two intervals")
    }

    /// The ticks `stride` decades apart, from the multiple of `stride` at or below this low end to
    /// the one at or above this high end.
    fn rounded_out(self, stride: i32) -> Self {
        assert!(stride >= 1, "ticks lie at least a decade apart, got {stride}");
        let low = self.low.div_euclid(stride) * stride;
        let high = -(-self.high).div_euclid(stride) * stride;
        assert!(low <= self.low, "{low} is at or below the low end of {self:?}");
        assert!(high >= self.high, "{high} is at or above the high end of {self:?}");
        Self { low, high, stride }
    }

    /// The number of intervals between the ticks.
    fn intervals(self) -> i32 {
        assert!(self.low < self.high, "an axis has a length, got {self:?}");
        let length = self.high - self.low;
        assert_eq!(length.rem_euclid(self.stride), 0, "a tick at each end, got {self:?}");
        length.div_euclid(self.stride)
    }

    /// The axis with these ticks. Its labels are plain, such as `0.01`, if both ends' decades lie
    /// from [`PLAIN_LOWEST`] to [`PLAIN_HIGHEST`], and else scientific, such as `1e-2`.
    fn axis(self) -> Axis {
        let is_plain = self.low >= PLAIN_LOWEST && self.high <= PLAIN_HIGHEST;
        let ticks: Box<[Tick]> = (0..=self.intervals())
            .map(|index| {
                let decade = self.low + index * self.stride;
                let label = if is_plain { plain("1", decade) } else { format!("1e{decade}") };
                Tick { value: scaled(1.0, decade), label }
            })
            .collect();
        assert!(ticks.len() >= 2, "an axis has two ticks at least, got {ticks:?}");
        let (low, high) = (scaled(1.0, self.low), scaled(1.0, self.high));
        assert!(low < high, "an axis has a length, got {self:?}");
        Axis { scale: Scale::Logarithmic, low, high, ticks }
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
                    // #[gamma::skip(arith.mul_to_add, reason = "no step that fits is lost")]
                    let twice = 2.0 * step.mantissa;
                    // #[gamma::skip(relational.ge_to_gt, reason = "half the target never fits")]
                    twice * power >= target && step.ends(extent).intervals() <= limit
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
        // #[gamma::skip(arith.add_to_mul, literal.float_to_zero, reason = "it is undone below")]
        let next = index + 1.0;
        // #[gamma::skip(expr.decrement, reason = "it is undone below")]
        if self.tick(next) <= value {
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
        // #[gamma::skip(arith.sub_to_div, literal.float_to_zero, reason = "it is undone below")]
        let previous = index - 1.0;
        // #[gamma::skip(expr.increment, reason = "it is undone below")]
        if self.tick(previous) >= value {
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
        // #[gamma::skip(expr.increment, reason = "the loop breaks past the high end")]
        let offsets = 0..=INTERVALS_LIMIT;
        for offset in offsets {
            let index = ends.low + f64::from(offset);
            if index > ends.high {
                // #[gamma::skip(loop.break_to_continue, reason = "later indices are higher")]
                break;
            }
            ticks.push(Tick { value: self.tick(index), label: self.label(index) });
        }
        let (low, high) = (self.tick(ends.low), self.tick(ends.high));
        Axis { scale: Scale::Linear, low, high, ticks: ticks.into() }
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
    // #[gamma::skip(relational.ge_to_gt, literal.int_increment, reason = "10^0 is 1 either way")]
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
    use super::{Axis, Extent, MAGNITUDE_LIMIT, Scale, Step, WIDENED_SMALLEST, widened};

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

    /// The logarithmic axis over `extent` with at most `intervals` intervals, after checking that
    /// it covers them, that its ends are its first and last ticks, and that each label reads
    /// back as its tick's value.
    fn logarithmic(extent: Extent, intervals: u32) -> Axis {
        let axis = Axis::logarithmic(extent, intervals).expect("an axis");
        assert_eq!(axis.scale, Scale::Logarithmic, "its scale");
        assert!(axis.low <= extent.low, "{axis:?} reaches down to {extent:?}");
        assert!(axis.high >= extent.high, "{axis:?} reaches up to {extent:?}");
        let first = axis.ticks.first().expect("a first tick");
        let last = axis.ticks.last().expect("a last tick");
        assert_eq!(first.value.to_bits(), axis.low.to_bits(), "{axis:?} starts at a tick");
        assert_eq!(last.value.to_bits(), axis.high.to_bits(), "{axis:?} ends at a tick");
        let count = u32::try_from(axis.ticks.len()).expect("a few ticks");
        assert!(count <= intervals + 1, "{axis:?} has at most {intervals} intervals");
        for tick in &axis.ticks {
            let read: f64 = tick.label.parse().expect("a label is a number");
            // Beyond 10²² the power of ten is itself rounded.
            let slack = 1.0e-13 * read;
            assert!((read - tick.value).abs() <= slack, "{tick:?} is labelled with its value");
        }
        axis
    }

    // Goal: a logarithmic axis ticks at powers of ten, the fewest whole decades apart that fit,
    // with a tick at each end, and covers its values; a range inside one decade covers that decade,
    // and a range of one tick's value a decade on each side. Method: pin the labels of ranges of a
    // few decades, of many, and of one value, and check the ends of the domain.
    #[test]
    fn a_logarithmic_axis_ticks_at_powers_of_ten() {
        let labels = |low: f64, high: f64, intervals: u32| -> Vec<String> {
            let axis = logarithmic(Extent { low, high }, intervals);
            axis.ticks.iter().map(|tick| tick.label.clone()).collect()
        };
        assert_eq!(labels(32.0, 1024.0, 5), ["10", "100", "1000", "10000"], "cell counts");
        assert_eq!(labels(0.02, 1.0, 5), ["0.01", "0.1", "1"], "a power of ten is an end");
        assert_eq!(labels(3.0e-7, 0.5, 8)[..3], ["1e-7", "1e-6", "1e-5"], "scientific");
        assert_eq!(labels(3.0e-7, 0.5, 5), ["1e-8", "1e-6", "1e-4", "1e-2", "1e0"], "every other");
        assert_eq!(labels(20.0, 30.0, 5), ["10", "100"], "inside one decade");
        assert_eq!(labels(100.0, 100.0, 5), ["10", "100", "1000"], "one power of ten");
        for intervals in [2, 3, 5, 7, 100] {
            for (low, high) in [(1.0e-299, 1.0e299), (1.0e-299, 1.0e-299), (1.0e299, 1.0e299)] {
                let _axis = logarithmic(Extent { low, high }, intervals);
            }
        }
    }

    // Goal: a value without a logarithm, or beyond the ticks' decades, is refused, not clamped.
    #[test]
    fn a_logarithmic_axis_refuses_what_it_cannot_cover() {
        for (low, high, reason) in [
            (0.0, 1.0, "above zero only"),
            (-1.0, 1.0, "above zero only"),
            (1.0e-300, 1.0, "values from"),
            (1.0, 1.0e300, "values from"),
        ] {
            let refused = Axis::logarithmic(Extent { low, high }, 5).expect_err("not covered");
            assert!(refused.to_string().contains(reason), "{low:e} to {high:e}: {refused}");
        }
    }

    // Goal: equal ratios lie equally far apart on a logarithmic axis, and equal differences on a
    // linear one, with the ends at 0 and 1.
    #[test]
    fn a_value_lies_at_its_fraction_of_the_axis() {
        let decades = logarithmic(Extent { low: 1.0, high: 10_000.0 }, 5);
        for (value, expected) in [(1.0, 0.0), (10.0, 0.25), (100.0, 0.5), (10_000.0, 1.0)] {
            let fraction = decades.fraction(value);
            assert!((fraction - expected).abs() <= 1.0e-15, "{value} lies at {fraction}");
            let rest = decades.fraction_from_high(value);
            assert!((rest - (1.0 - expected)).abs() <= 1.0e-15, "{value} lies {rest} from the end");
        }
        let even = Axis::linear(Extent { low: 0.0, high: 4.0 }, 4).expect("an axis");
        assert_eq!(even.scale, Scale::Linear, "its scale");
        assert_eq!(even.fraction(1.0).to_bits(), 0.25_f64.to_bits(), "a quarter of the way");
        let rest = even.fraction_from_high(1.0);
        assert_eq!(rest.to_bits(), 0.75_f64.to_bits(), "three quarters from the end");
    }

    /// The labels of `axis`'s ticks.
    fn labels_of(axis: &Axis) -> Vec<&str> {
        assert!(axis.ticks.len() >= 2, "{axis:?} has two ticks at least");
        axis.ticks.iter().map(|tick| tick.label.as_str()).collect()
    }

    // Goal: growing an extent whose ends are out of order is a bug.
    #[test]
    #[should_panic(expected = "an extent's ends must be in order")]
    fn an_extent_out_of_order_cannot_grow() {
        let grown = Extent { low: 2.0, high: 1.0 }.including(5.0);
        assert!(grown.low <= grown.high, "the ends are in order");
    }

    // Goal: a linear axis over an extent whose ends are out of order is a bug.
    #[test]
    #[should_panic(expected = "an extent's ends must be in order")]
    fn a_linear_axis_takes_no_extent_out_of_order() {
        let _axis = Axis::linear(Extent { low: 2.0, high: 1.0 }, 4).expect("an axis");
    }

    // Goal: a logarithmic axis over an extent whose ends are out of order is a bug.
    #[test]
    #[should_panic(expected = "an extent's ends must be in order")]
    fn a_logarithmic_axis_takes_no_extent_out_of_order() {
        let _axis = Axis::logarithmic(Extent { low: 3.0, high: 2.0 }, 4).expect("an axis");
    }

    // Goal: looking for a step that divides an extent whose ends are out of order is a bug.
    #[test]
    #[should_panic(expected = "an extent's ends must be in order")]
    fn no_step_divides_an_extent_out_of_order() {
        let _step = Step::fitting(Extent { low: 2.0, high: 1.0 }, 4);
    }

    // Goal: a linear axis divided into fewer than 2 intervals is a bug.
    #[test]
    #[should_panic(expected = "an axis has at least 2 intervals, got 1")]
    fn a_linear_axis_has_two_intervals_at_least() {
        let _axis = Axis::linear(Extent { low: 0.0, high: 1.0 }, 1).expect("an axis");
    }

    // Goal: a logarithmic axis divided into more than 100 intervals is a bug.
    #[test]
    #[should_panic(expected = "an axis has at most 100 intervals, got 101")]
    fn a_logarithmic_axis_has_a_hundred_intervals_at_most() {
        let _axis = Axis::logarithmic(Extent { low: 1.0, high: 10.0 }, 101).expect("an axis");
    }

    // Goal: a range of one value whose largest magnitude is just large enough for an axis, but
    // whose midpoint's is not, is refused with an error, not a panic. Method: end the range at
    // the smallest magnitude, 10⁻²⁹⁹, and start it four doubles below.
    #[test]
    fn a_range_whose_midpoint_is_too_small_is_refused() {
        let high = WIDENED_SMALLEST;
        let low = f64::from_bits(high.to_bits() - 4);
        let refused = Axis::linear(Extent { low, high }, 4).expect_err("too small to widen");
        assert!(refused.to_string().contains("too narrow"), "the refusal says why: {refused}");
    }

    // Goal: a value's fraction is measured from the axis's own ends, also when the low end is
    // neither 0 nor 1, whose logarithm is 0. Method: a linear axis from 2 to 6 and a logarithmic
    // one from 10 to 1000, each at a value a quarter or half of the way.
    #[test]
    fn a_fraction_is_measured_from_the_axis_ends() {
        let even = Axis::linear(Extent { low: 2.0, high: 6.0 }, 4).expect("an axis");
        assert_eq!(even.low.to_bits(), 2.0_f64.to_bits(), "it starts at 2");
        assert_eq!(even.fraction(3.0).to_bits(), 0.25_f64.to_bits(), "a quarter of the way");
        let rest = even.fraction_from_high(3.0);
        assert_eq!(rest.to_bits(), 0.75_f64.to_bits(), "three quarters from the end");
        let decades = logarithmic(Extent { low: 10.0, high: 1000.0 }, 4);
        let middle = decades.fraction(100.0);
        assert!((middle - 0.5).abs() <= 1.0e-15, "100 lies at {middle}");
        let from_high = decades.fraction_from_high(100.0);
        assert!((from_high - 0.5).abs() <= 1.0e-15, "100 lies {from_high} from the end");
    }

    // Goal: the ticks of a logarithmic axis never leave the decades from 10⁻³⁰⁰ to 10³⁰⁰, and
    // may stand at both. Method: 10⁻²⁹⁹ to 1 in seven intervals, which 43 decades would divide
    // with a tick at 10⁻³⁰¹, so that the next stride inside, 50, is taken; and its mirror image.
    #[test]
    fn a_logarithmic_axis_stays_inside_the_decades() {
        let below = logarithmic(Extent { low: 1.0e-299, high: 1.0 }, 7);
        let expected = ["1e-300", "1e-250", "1e-200", "1e-150", "1e-100", "1e-50", "1e0"];
        assert_eq!(labels_of(&below), expected, "down to the lowest decade");
        let above = logarithmic(Extent { low: 1.0, high: 1.0e299 }, 7);
        let mirrored = ["1e0", "1e50", "1e100", "1e150", "1e200", "1e250", "1e300"];
        assert_eq!(labels_of(&above), mirrored, "up to the highest decade");
    }

    // Goal: a logarithmic axis's labels are plain up to the decades 10⁻⁵ and 10⁵, both
    // included, and scientific once either end lies beyond.
    #[test]
    fn a_logarithmic_axis_is_labelled_plainly_up_to_five_decades() {
        let plain = logarithmic(Extent { low: 1.0e-5, high: 1.0e5 }, 2);
        assert_eq!(labels_of(&plain), ["0.00001", "1", "100000"], "five decades each way");
        let low = logarithmic(Extent { low: 1.0e-6, high: 1.0 }, 2);
        assert_eq!(labels_of(&low), ["1e-6", "1e-3", "1e0"], "six decades below 1");
        let high = logarithmic(Extent { low: 1.0, high: 1.0e6 }, 2);
        assert_eq!(labels_of(&high), ["1e0", "1e3", "1e6"], "six decades above 1");
    }

    // Goal: a linear axis's labels are plain for steps of the decades from 10⁻⁵ to 10⁵, both
    // included, and scientific beyond, where zero is still written `0`.
    #[test]
    fn a_linear_axis_is_labelled_plainly_for_steps_up_to_five_decades() {
        let labelled = |high: f64, expected: [&str; 3]| {
            assert_labels(Extent { low: 0.0, high }, 2, &expected);
        };
        labelled(2.0e-5, ["0.00000", "0.00001", "0.00002"]);
        labelled(2.0e-6, ["0", "1e-6", "2e-6"]);
        labelled(2.0e5, ["0", "100000", "200000"]);
        labelled(2.0e6, ["0", "1e6", "2e6"]);
    }

    // Goal: the smallest step, 10⁻³⁰⁰, and the decade of the largest, 10³⁰⁰, are both used.
    // Method: a tenth of the smallest range in at most a hundred intervals, and the largest range
    // in two.
    #[test]
    fn an_axis_uses_the_smallest_and_the_largest_decade() {
        let small = Axis::linear(Extent { low: 0.0, high: WIDENED_SMALLEST }, 100);
        let ticks = small.expect("an axis").ticks;
        assert_eq!(ticks[1].label, "1e-300", "one smallest step from zero");
        let large = Axis::linear(Extent { low: -MAGNITUDE_LIMIT, high: MAGNITUDE_LIMIT }, 2);
        let axis = large.expect("an axis");
        assert_eq!(labels_of(&axis), ["-1e300", "0", "1e300"], "steps of the largest decade");
    }

    // Goal: a range that no step up to 5 × 10³⁰⁰ divides, which an axis never asks for, is a bug.
    #[test]
    #[should_panic(expected = "5e300 divides")]
    fn no_step_lies_beyond_the_decades() {
        let _step = Step::fitting(Extent { low: -3.0e301, high: 3.0e301 }, 2);
    }

    // Goal: a step's value is its mantissa times its power of ten.
    #[test]
    fn a_step_has_its_value() {
        let fifth = Step { mantissa: 2.0, decade: -1 };
        assert_eq!(fifth.value().to_bits(), 0.2_f64.to_bits(), "2 × 10⁻¹");
        let fifty = Step { mantissa: 5.0, decade: 1 };
        assert_eq!(fifty.value().to_bits(), 50.0_f64.to_bits(), "5 × 10¹");
    }

    // Goal: the ticks around a value are right also where the quotient of the value and the step
    // rounds across a whole number. Method: values whose quotient does so, each way, for the tick
    // below and for the tick above: 0.29 × 100 rounds down to 28.999999999999996 and 0.28 × 100 up
    // to 28.000000000000004, and ten times the double below 0.9 or above 1.7 rounds to 9 or 17.
    #[test]
    fn the_ticks_around_a_value_survive_a_rounded_quotient() {
        let hundredth = Step { mantissa: 1.0, decade: -2 };
        assert_eq!(hundredth.at_or_below(0.29).to_bits(), 29.0_f64.to_bits(), "0.29 is a tick");
        assert_eq!(hundredth.at_or_above(0.28).to_bits(), 28.0_f64.to_bits(), "0.28 is a tick");
        let tenth = Step { mantissa: 1.0, decade: -1 };
        let below = tenth.at_or_below(0.9_f64.next_down());
        assert_eq!(below.to_bits(), 8.0_f64.to_bits(), "0.8 lies below the double below 0.9");
        let above = tenth.at_or_above(1.7_f64.next_up());
        assert_eq!(above.to_bits(), 18.0_f64.to_bits(), "1.8 lies above the double above 1.7");
    }
}
