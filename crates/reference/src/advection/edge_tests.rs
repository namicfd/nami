//! The tests of `crate::advection` at its edges: pulses whose copies reach into the period, cells
//! that touch a pulse, distances and errors exactly at their bounds, and data that a verdict
//! refuses. `super::tests` compares the averages with rationals and runs the checks on whole
//! schemes.

use base::index::CellCount;

use super::{
    CellEdges, Motion, Profile, PulseEdges, SMOOTH, Shape, ceiling_verdict, checks,
    error_ceiling_order_one, error_ceiling_order_two, exact_cell_averages, moved_correctly_verdict,
    order_verdict, overlap, whole_and_fraction,
};
use crate::checks::schemes::{cells_along, recognise};
use crate::checks::{Check, boundary_checks, run_check, select};
use crate::combinations::TABLE;
use crate::contract::{Axis, Limiter, Method, Problem, Scheme, SspRungeKutta};
use crate::thresholds::{
    ERROR_RATIO_FIRST_ORDER, MOVED_CORRECTLY_CEILING_COEFFICIENT, MOVED_CORRECTLY_RATIO,
};

/// The method of the M0 row, donor cell with forward Euler.
const M0_METHOD: Method = Method::DonorCellForwardEuler;

/// The motion of the smooth runs, a = 1 to t = 1/4.
const MOTION: Motion = Motion { speed: 1.0, time: SMOOTH.time };

/// The exact averages of the unmoved pulse [`start`, `end`) at `shift`, on 8 cells.
fn pulse_averages(pulse: Shape, shift: f64) -> Box<[f64]> {
    assert!(matches!(pulse, Shape::Pulse { .. }), "the averages are of a pulse");
    let averages =
        exact_cell_averages(Profile { shape: pulse, rotation: 0 }, CellCount::new(8), shift);
    assert_eq!(averages.len(), 8, "one average per cell");
    averages
}

// Goal: the exact averages refuse a shape that they cannot average, rather than return averages
// of a pulse that overlaps its own copies. Method: a pulse 1.25 periods wide, whose ends are both
// in range.
#[test]
#[should_panic(expected = "the pulse must fit in one period")]
fn the_averages_of_a_pulse_wider_than_a_period_are_refused() {
    let averages = pulse_averages(Shape::Pulse { start: -0.5, end: 0.75 }, 0.0);
    assert!(averages.is_empty(), "unreachable: the pulse must be refused, got {averages:?}");
}

// Goal: a pulse that ends at x = 1 enters the first cell through its copy a period before. Method:
// the pulse [½, 1) moved by half a cell of 8 fills cells 5 to 7, and halves of cell 4 and, across
// the wrap, of cell 0. Every input is dyadic, so the averages are exact.
#[test]
fn a_pulse_that_leaves_at_one_enters_the_first_cell() {
    let averages = pulse_averages(Shape::Pulse { start: 0.5, end: 1.0 }, 0.0625);
    assert_eq!(&*averages, [0.5, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0], "half a cell on");
}

// Goal: a pulse that lies below x = 0 altogether appears through its copy a period after, with
// both its ends moved. Method: the pulse [−½, −¼) is [½, ¾) in the period: cells 4 and 5 of 8.
#[test]
fn a_pulse_below_zero_appears_a_period_on() {
    let averages = pulse_averages(Shape::Pulse { start: -0.5, end: -0.25 }, 0.0);
    assert_eq!(&*averages, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0], "a period on");
}

// Goal: a cell that only touches the pulse overlaps it by exactly 0, also when the rounding of its
// edges makes it narrower than 1. Method: a cell 2⁻⁵² narrower than 1 on either side of the pulse:
// 1 minus its width would be 2⁻⁵², not 0.
#[test]
fn a_cell_that_touches_the_pulse_does_not_overlap_it() {
    let cell = CellEdges { left: 1.0, right: 2.0_f64.next_down() };
    assert!(cell.right - cell.left < 1.0, "the cell is narrower than 1");
    let after = PulseEdges { start: cell.right, end: 3.0 };
    let before = PulseEdges { start: 0.0, end: cell.left };
    for pulse in [after, before] {
        assert_eq!(overlap(cell, pulse).to_bits(), 0.0_f64.to_bits(), "{pulse:?} is outside");
    }
}

// Goal: the split takes every bound that an `i32` holds. Method: the largest one, as the value too:
// the search starts at the bound, so it ends at once.
#[test]
fn the_largest_bound_splits() {
    let bound = i32::MAX.unsigned_abs();
    let (whole, fraction) = whole_and_fraction(f64::from(bound), bound);
    assert_eq!(whole, i64::from(bound), "the bound is its own whole part");
    assert_eq!(fraction.to_bits(), 0.0_f64.to_bits(), "a whole number has no fraction");
}

/// The initial averages of the synthetic verdicts, on 4 cells.
const INITIAL: [f64; 4] = [1.0, 0.0, 0.0, 0.0];

/// Their exact averages, half a period on: at an L1 distance of ½ from [`INITIAL`].
const EXACT: [f64; 4] = [0.0, 0.0, 1.0, 0.0];

/// A result at an L1 distance of ¼ from [`EXACT`], half the distance of [`INITIAL`].
const HALFWAY: [f64; 4] = [0.0; 4];

// Goal: the verdict names the cell that is not finite, counted from 0. Method: NaN in cell 2.
#[test]
fn the_verdict_names_the_cell_that_is_not_finite() {
    let result = [0.0, 0.0, f64::NAN, 0.0];
    let verdict = moved_correctly_verdict(&INITIAL, &result, &EXACT, 0.5);
    assert_eq!(verdict, Err("the average of cell 2 is NaN".into()), "the cell of the NaN");
}

// Goal: a result on the wrong number of cells fails the verdict rather than panic, since a scheme
// under test returns it. Method: the exact averages without their last cell.
#[test]
fn a_result_on_other_cells_fails_the_verdict() {
    let verdict = moved_correctly_verdict(&INITIAL, &EXACT[..3], &EXACT, 0.5);
    assert_eq!(verdict, Err("3 averages, not 4".into()), "the counts differ");
}

// Goal: moved correctly's ratio takes a distance exactly at its bound. Method: a result at ¼ where
// the initial averages are at ½, far below the ceiling, passes, and one just above ¼ fails.
#[test]
fn a_distance_at_the_ratio_passes() {
    assert_eq!(MOVED_CORRECTLY_RATIO.to_bits(), 0.5_f64.to_bits(), "¼ is the ratio's bound of ½");
    let verdict = moved_correctly_verdict(&INITIAL, &HALFWAY, &EXACT, 0.5);
    assert_eq!(verdict, Ok(()), "a distance at the ratio's bound passes");
    let above = [0.0, 0.0, -f64::EPSILON, 0.0];
    let message = moved_correctly_verdict(&INITIAL, &above, &EXACT, 0.5)
        .expect_err("a distance above the ratio's bound fails");
    assert!(message.contains("of the initial distance"), "it fails the ratio: {message}");
}

// Goal: moved correctly's ceiling K |s| Δx is that of the run's own cells, and takes a distance
// exactly at it. Method: a distance of ¼ on N = 4 cells, so E² = 1/16. At the shift s = N E²/K the
// ceiling is E² itself, and passes; at 0.9 of that shift it is below E², and fails, though at
// N = 3 it would be 1.2 E².
#[test]
fn a_distance_at_the_ceiling_passes_and_one_above_it_fails() {
    let squared = 0.0625;
    let shift = 4.0 * squared / MOVED_CORRECTLY_CEILING_COEFFICIENT;
    let ceiling = MOVED_CORRECTLY_CEILING_COEFFICIENT * shift / 4.0;
    assert_eq!(ceiling.to_bits(), squared.to_bits(), "the ceiling is exactly the square");
    let exactly = moved_correctly_verdict(&INITIAL, &HALFWAY, &EXACT, shift);
    assert_eq!(exactly, Ok(()), "a distance at the ceiling passes");
    let above = moved_correctly_verdict(&INITIAL, &HALFWAY, &EXACT, 0.9 * shift);
    let message = above.expect_err("a distance above the ceiling fails");
    assert!(message.contains("whose square is above"), "it fails the ceiling: {message}");
}

// Goal: the error ceilings fall as Δx for order 1 and as Δx² for order 2, with N the run's own cell
// count. Method: twice the cells halve or quarter the ceiling bit for bit, since every factor of
// two is exact.
#[test]
fn the_error_ceilings_fall_with_the_order() {
    let [coarse, fine] = [32, 64].map(|cells| error_ceiling_order_one(cells, MOTION));
    assert_eq!(coarse.to_bits(), (2.0 * fine).to_bits(), "order 1: {coarse} and {fine}");
    let method = Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Two };
    let [wide, narrow] = [64, 128].map(|cells| {
        error_ceiling_order_two(cells, MOTION, method).expect("PLM has a ceiling of order 2")
    });
    assert_eq!(wide.to_bits(), (4.0 * narrow).to_bits(), "order 2: {wide} and {narrow}");
}

// Goal: the error ceiling takes errors exactly at it. Method: the ceilings themselves as errors
// pass, and one spacing above the last fails.
#[test]
fn errors_at_the_ceiling_pass_and_one_above_it_fails() {
    let mut errors = [32, 64, 128].map(|cells| (cells, error_ceiling_order_one(cells, MOTION)));
    let exactly = ceiling_verdict(&errors, MOTION, 1, M0_METHOD);
    assert_eq!(exactly, Ok(()), "errors at the ceiling pass");
    errors[2].1 = errors[2].1.next_up();
    let above = ceiling_verdict(&errors, MOTION, 1, M0_METHOD);
    let message = above.expect_err("an error above the ceiling fails");
    assert!(message.contains("on 128 cells, above the ceiling"), "the last fails: {message}");
}

// Goal: the observed order takes an error ratio exactly at its bound. Method: a fine error of 1, so
// that the coarse error is the least ratio itself; one spacing below it fails.
#[test]
fn an_error_ratio_at_its_bound_passes_and_one_below_it_fails() {
    let exactly = [(32, ERROR_RATIO_FIRST_ORDER), (64, 1.0)];
    assert_eq!(order_verdict(&exactly, 1, M0_METHOD), Ok(()), "the least ratio passes");
    let below = [(32, ERROR_RATIO_FIRST_ORDER.next_down()), (64, 1.0)];
    let message = order_verdict(&below, 1, M0_METHOD).expect_err("a ratio below it fails");
    assert!(message.contains("their ratio is below"), "it fails the ratio: {message}");
}

// Goal: a claim of order 2 by a method with no ceiling of order 2 fails as one without a reference,
// not as an error above a ceiling. Method: donor cell with a claim of order 2.
#[test]
fn order_two_without_a_recorded_ceiling_has_no_reference() {
    let verdict = ceiling_verdict(&[(64, 1.0e-3), (128, 2.5e-4)], MOTION, 2, M0_METHOD);
    let message = verdict.expect_err("donor cell has no ceiling of order 2");
    assert!(message.starts_with("no error ceiling for formal order 2"), "it says so: {message}");
}

/// Errors that halve while the cells go up by 3/2 only.
const NOT_DOUBLING: [(u32, f64); 2] = [(32, 2.0e-3), (48, 1.0e-3)];

// Goal: the observed order refuses resolutions that do not double, for which its least ratio says
// nothing. Method: N = 32 and 48, whose errors would pass.
#[test]
#[should_panic(expected = "each resolution doubles the last")]
fn the_order_refuses_resolutions_that_do_not_double() {
    let verdict = order_verdict(&NOT_DOUBLING, 1, M0_METHOD);
    assert!(verdict.is_err(), "unreachable: the resolutions must be refused, got {verdict:?}");
}

// Goal: the error ceiling refuses the same resolutions. Method: as above.
#[test]
#[should_panic(expected = "each resolution doubles the last")]
fn the_ceiling_refuses_resolutions_that_do_not_double() {
    let verdict = ceiling_verdict(&NOT_DOUBLING, MOTION, 1, M0_METHOD);
    assert!(verdict.is_err(), "unreachable: the resolutions must be refused, got {verdict:?}");
}

// Goal: the checks run in the order that `checks` documents: the generic ones, moved correctly, the
// order, the ceiling, and those of the boundaries. Method: the list of the M0 row.
#[test]
fn the_checks_run_in_their_order() {
    let properties = TABLE[0].properties;
    let (formal_order, method) = (properties.formal_order, properties.method);
    let mut expected = select(&properties).into_vec();
    assert!(!expected.contains(&Check::MovedCorrectly), "the generic checks end before it");
    expected.extend([
        Check::MovedCorrectly,
        Check::Order { formal_order, method },
        Check::ErrorCeiling { formal_order, method },
    ]);
    expected.extend(boundary_checks(&properties));
    assert_eq!(&*checks(&properties), expected, "the checks of the M0 row");
}

/// The exact solution of a = 0.8 times the problem's speed, in one step.
#[derive(Debug)]
struct Lagging {
    /// The profile the run started from.
    profile: Profile,
    /// The cell averages at the time reached.
    averages: Box<[f64]>,
    /// The speed that the profile moves at.
    speed: f64,
    /// The axis the problem lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
}

impl Scheme for Lagging {
    fn new(problem: &Problem<'_>) -> Self {
        let averages: Box<[f64]> = problem.initial().averages().into();
        let profile = recognise(problem);
        let speed = 0.8 * problem.speed();
        assert!(speed.abs() > 0.0, "the profile moves");
        Self { profile, averages, speed, axis: problem.axis(), time: 0.0, steps: 0 }
    }

    fn advance_to(&mut self, time: f64) {
        assert_eq!(self.steps, 0, "the run is one step");
        assert!(time > self.time, "the step moves time forward");
        let cells = CellCount::from_usize(self.averages.len());
        self.averages = exact_cell_averages(self.profile, cells, self.speed * time);
        self.time = time;
        self.steps += 1;
    }

    fn cell_averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(&self.averages, self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn wave_speed_max(&self) -> f64 {
        self.speed.abs()
    }
}

// Goal: the check of moved correctly takes its ceiling K |s| Δx at the shift of the run itself,
// s = ±0.3. Method: a scheme that moves the pulse 0.24 of the 0.3, at an L1 distance of 0.12 from
// the exact pulse. That is within ½ of the initial distance 0.3, and 0.12² = 0.0144 is within
// 3.3 · 0.3/64 ≈ 0.0155 at N = 64 but above 3.3 · 0.3/128 ≈ 0.0077 at N = 128, where the check
// must fail; a shift off by one period, 0.7 or 1.3 in magnitude, would pass it there too.
#[test]
fn a_lagging_pulse_fails_the_ceiling_of_its_own_shift() {
    let failure = run_check::<Lagging>(Check::MovedCorrectly, &super::cases())
        .expect_err("a pulse moved 0.24 of 0.3 fails at N = 128");
    assert_eq!(failure.check, Check::MovedCorrectly, "it fails the check itself: {failure}");
    let message = &failure.message;
    assert!(message.starts_with("pulse, N = 128, a = 1"), "on the finest cells: {message}");
    assert!(message.contains("whose square is above"), "it fails the ceiling: {message}");
}
