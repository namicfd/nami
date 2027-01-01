//! The tests of `super` at its edges: the constants of a step, averages and step counts exactly at
//! a bound and just past it, the times that the total variation reads a run at, and failures on
//! the way of an outflow run. `crate::checks::tests` runs the checks on whole schemes.

use base::index::CellCount;

use super::{Range, conservation_per_step, overshoot_per_step, variation_of};
use crate::checks::rusanov::{self, Rusanov};
use crate::checks::schemes::{Leaks, Upwind, cells_along};
use crate::checks::{Case, Check, Failure, run_check, run_euler_check, run_shallow_water_check};
use crate::contract::{
    Axis, Boundary, EulerInitial, Initial, Limiter, Method, Problem, Scheme, ShallowWaterInitial,
    ShallowWaterProblem, ShallowWaterScheme, ShallowWaterVariable, SspRungeKutta, System,
};

/// Donor cell with forward Euler, whose overshoot constant for advection is K = 6.
const METHOD: Method = Method::DonorCellForwardEuler;

/// The end time of the runs.
const END_TIME: f64 = 0.25;

/// PLM with a two-stage and with a three-stage integrator.
const PLM: [Method; 2] = [
    Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Two },
    Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Three },
];

/// Data of 1 on the left half and −2 on the right, whose range is [−2, 1], whose largest magnitude
/// is 2 and whose total variation is 6, at N = 32 and 64, run to `end_time`.
fn cases(end_time: f64) -> [Case; 1] {
    let initials: Box<[Initial]> = [32_u32, 64]
        .into_iter()
        .map(|cells| {
            let averages = (0..cells).map(|cell| if 2 * cell < cells { 1.0 } else { -2.0 });
            Initial::new(averages.collect())
        })
        .collect();
    assert_eq!(initials.len(), 2, "one start per resolution");
    assert!(end_time > 0.0, "a run ends after time 0");
    [Case::new("jump", end_time, initials)]
}

/// A scheme that keeps its averages and counts four steps per advance. At the time
/// `FOURTH`/4 · [`END_TIME`] alone it reports the average of cell `CELL` larger in magnitude by the
/// factor 1 + `SPACINGS` ε, which is exact for the averages 1 and −2 of [`cases`].
#[derive(Debug)]
struct Raised<const FOURTH: u32, const CELL: u32, const SPACINGS: u32> {
    /// The averages it started from.
    initial: Box<[f64]>,
    /// The averages it reports.
    averages: Box<[f64]>,
    /// The axis the row lies along.
    axis: Axis,
    /// The steps it counts.
    steps: u32,
}

impl<const FOURTH: u32, const CELL: u32, const SPACINGS: u32> Scheme
    for Raised<FOURTH, CELL, SPACINGS>
{
    fn new(problem: &Problem<'_>) -> Self {
        let initial: Box<[f64]> = problem.initial().averages().into();
        assert!(CELL < problem.cells().value(), "the cell lies in the row");
        assert!(FOURTH <= 5, "the time is at most one fourth past the end");
        Self { averages: initial.clone(), initial, axis: problem.axis(), steps: 0 }
    }

    fn advance_to(&mut self, time: f64) {
        assert!(time >= 0.0, "a run goes forward from time 0");
        assert!(SPACINGS > 0, "the average is raised by at least one spacing");
        self.averages.copy_from_slice(&self.initial);
        if time.to_bits() == (END_TIME * f64::from(FOURTH) / 4.0).to_bits() {
            let factor = 1.0 + f64::from(SPACINGS) * f64::EPSILON;
            assert!(factor > 1.0, "the raised average is larger in magnitude");
            self.averages[CellCount::new(CELL).to_usize()] *= factor;
        }
        self.steps += 4;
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
        1.0
    }
}

/// A scheme that keeps its averages and, with N cells, counts N/8 − 1 + `MORE` steps.
#[derive(Debug)]
struct Counted<const MORE: u32> {
    /// The averages.
    averages: Box<[f64]>,
    /// The axis the row lies along.
    axis: Axis,
    /// The steps it counts.
    steps: u32,
}

impl<const MORE: u32> Scheme for Counted<MORE> {
    fn new(problem: &Problem<'_>) -> Self {
        let averages: Box<[f64]> = problem.initial().averages().into();
        assert!(!averages.is_empty(), "a row has at least one cell");
        assert!(MORE <= 3, "the count is at most two past Q");
        Self { averages, axis: problem.axis(), steps: 0 }
    }

    fn advance_to(&mut self, time: f64) {
        assert!(time > 0.0, "a run goes forward from time 0");
        let cells = CellCount::from_usize(self.averages.len()).value();
        assert!(cells >= 32, "a check runs at N ≥ 32");
        self.steps = cells.div_euclid(8) - 1 + MORE;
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
        1.0
    }
}

/// A shallow water scheme that takes one step to the time asked for and keeps its state, but for
/// the momentum along y, which it halves. Its wave-speed bound is NaN until it has taken the step,
/// against its contract ([`ShallowWaterScheme::wave_speed_max`]).
#[derive(Debug)]
struct HalvesTransverse {
    /// The averages of the four variables, in the order of [`ShallowWaterVariable::ALL`].
    rows: [Box<[f64]>; 4],
    /// The axis the rows lie along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
}

impl ShallowWaterScheme for HalvesTransverse {
    fn new(problem: &ShallowWaterProblem<'_>) -> Self {
        let rows: [Box<[f64]>; 4] =
            ShallowWaterVariable::ALL.map(|variable| problem.initial().averages(variable).into());
        assert_eq!(problem.axis(), Axis::AlongX, "conservation runs along x");
        assert!(rows[2].iter().all(|momentum: &f64| *momentum > 0.0), "there is some to lose");
        Self { rows, axis: problem.axis(), time: 0.0, steps: 0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        assert_eq!(self.steps, 0, "one step reaches the end");
        for momentum in &mut self.rows[2] {
            *momentum *= 0.5;
        }
        self.time = time;
        self.steps += 1;
    }

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        let mut held = ShallowWaterVariable::ALL.iter().zip(&self.rows);
        let (_, row) = held.find(|(own, _)| **own == variable).expect("a row per variable");
        assert!(!row.is_empty(), "a row has at least one cell");
        assert_eq!(row.len(), self.rows[0].len(), "every variable has the same cells");
        row
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(&self.rows[0], self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn time(&self) -> f64 {
        self.time
    }

    fn wave_speed_max(&self) -> f64 {
        if self.steps == 0 { f64::NAN } else { 8.0 }
    }
}

/// Water of depth 1 with the velocity (½, ¼) down a slope, at N = 32 and 64.
fn slope(boundary: Boundary) -> [Case<ShallowWaterInitial>; 1] {
    let initials: Box<[ShallowWaterInitial]> = [32_u32, 64]
        .into_iter()
        .map(|cells| {
            let row = |average: f64| (0..cells).map(|_cell| average).collect::<Box<[f64]>>();
            let count = f64::from(cells);
            let bed = (0..cells).map(|cell| 0.25 * (1.0 - f64::from(cell) / count)).collect();
            ShallowWaterInitial::new(9.8, boundary, [row(1.0), row(0.5), row(0.25), bed])
        })
        .collect();
    assert!(initials.iter().all(|initial| !initial.is_flat()), "a slope is not flat");
    assert_eq!(initials.len(), 2, "one start per resolution");
    assert!(initials.iter().all(|start| start.boundary() == boundary), "the boundary asked for");
    [Case::new("slope", END_TIME, initials)]
}

/// The outcome of the maximum principle on `S`.
fn maximum_principle<S: Scheme>() -> Result<(), Failure> {
    let check = Check::MaximumPrinciple { method: METHOD };
    let outcome = run_check::<S>(check, &cases(END_TIME));
    assert!(outcome.as_ref().err().is_none_or(|failure| failure.check == check), "{outcome:?}");
    outcome
}

/// The outcome of the total variation on `S`.
fn total_variation<S: Scheme>() -> Result<(), Failure> {
    let check = Check::TotalVariation { method: METHOD };
    let outcome = run_check::<S>(check, &cases(END_TIME));
    assert!(outcome.as_ref().err().is_none_or(|failure| failure.check == check), "{outcome:?}");
    outcome
}

/// Asserts that `outcome` is a failure whose line starts with `start`.
fn assert_fails(outcome: Result<(), Failure>, start: &str) {
    assert!(!start.is_empty(), "a failure names its run");
    let failure = outcome.expect_err("the scheme is past the bound");
    assert!(failure.message.starts_with(start), "the line starts with {start}: {failure}");
}

// Goal: the conservation constant of a step is that of donor cell, or the PLM stage's times the
// stages (`crate::thresholds`). Method: compare it with the products worked out here, for donor
// cell and for PLM with two and three stages.
#[test]
fn the_conservation_constant_of_a_step_is_its_stages() {
    let expected = [
        (System::Advection, [8.0, 20.0, 30.0]),
        (System::Burgers, [8.0, 15.0, 22.5]),
        (System::Euler, [25.0, 100.0, 150.0]),
        (System::ShallowWater, [12.0, 56.0, 84.0]),
    ];
    for (system, constants) in expected {
        let found = [METHOD, PLM[0], PLM[1]].map(|method| conservation_per_step(system, method));
        assert_eq!(found.map(f64::to_bits), constants.map(f64::to_bits), "{system}: {found:?}");
    }
}

// Goal: the overshoot constant of a step is that of donor cell, or the PLM stage's times the
// stages (`crate::thresholds`). Method: as for conservation, for the two scalar laws.
#[test]
fn the_overshoot_constant_of_a_step_is_its_stages() {
    let expected = [(System::Advection, [6.0, 24.0, 36.0]), (System::Burgers, [9.0, 36.0, 54.0])];
    for (system, constants) in expected {
        let found = [METHOD, PLM[0], PLM[1]].map(|method| overshoot_per_step(system, method));
        assert_eq!(found.map(f64::to_bits), constants.map(f64::to_bits), "{system}: {found:?}");
    }
}

// Goal: the maximum principle lets an average pass the initial range by K ε max |ū⁰| steps on
// either side, and no more (`super::range_preserved`). Method: with K = 6, max |ū⁰| = 2 and four
// steps the margin is 48 ε. A cell of 1, not the first, passes at 1 + 48 ε and fails at 1 + 49 ε;
// at N = 32 cell 20 is −2, and passes at −2 − 48 ε and fails at −2 − 50 ε.
#[test]
fn an_average_may_reach_the_margin_of_the_range_and_not_pass_it() {
    let [case] = cases(END_TIME);
    let largest = case.initials()[0].largest();
    assert_eq!(largest.to_bits(), 2.0_f64.to_bits(), "max |ū⁰| = {largest}");
    assert_eq!(maximum_principle::<Raised<4, 1, 48>>(), Ok(()), "at the upper bound");
    let run = "jump, N = 32, a = 1, along x: the average ";
    assert_fails(maximum_principle::<Raised<4, 1, 49>>(), &format!("{run}1.00000000000001"));
    assert_eq!(maximum_principle::<Raised<4, 20, 24>>(), Ok(()), "at the lower bound");
    assert_fails(maximum_principle::<Raised<4, 20, 25>>(), &format!("{run}-2.00000000000001"));
}

// Goal: the total variation may exceed the initial one by 2N K ε max |ū⁰| (steps + 1), and no more
// (`super::variation_bounded`). Method: at N = 32 with K = 6, max |ū⁰| = 2 and four steps the
// margin is 2 · 32 · 6 · 2 · 5 ε = 3840 ε. Raising one cell inside the half of 1 by 1920 ε adds
// twice that to the variation of 6, and passes; 1922 ε adds 4 ε more, one spacing of `f64` at 6.
#[test]
fn the_variation_may_reach_its_margin_and_not_pass_it() {
    let [case] = cases(END_TIME);
    let initial = variation_of(case.initials()[0].averages());
    assert_eq!(initial.to_bits(), 6.0_f64.to_bits(), "TV(ū⁰) = {initial}");
    assert_eq!(total_variation::<Raised<1, 1, 1920>>(), Ok(()), "at the bound");
    let start = "jump, N = 32, a = 1, along x: at t = 0.0625 the total variation ";
    assert_fails(total_variation::<Raised<1, 1, 1922>>(), start);
}

// Goal: the total variation reads a run at 1/4, 2/4 and 3/4 of its end time and at the end, and
// neither at the start nor past the end (`super::VARIATION_STOPS`). Method: a scheme whose
// variation is raised far past the margin at one time alone fails there, and passes if that time is
// 0 or 5/4 of the end time.
#[test]
fn the_variation_is_read_at_every_fourth_of_the_run() {
    let start = |time: f64| format!("jump, N = 32, a = 1, along x: at t = {time} the total");
    assert_fails(total_variation::<Raised<1, 1, 1_000_000>>(), &start(0.0625));
    assert_fails(total_variation::<Raised<2, 1, 1_000_000>>(), &start(0.125));
    assert_fails(total_variation::<Raised<3, 1, 1_000_000>>(), &start(0.1875));
    assert_fails(total_variation::<Raised<4, 1, 1_000_000>>(), &start(0.25));
    assert_eq!(total_variation::<Raised<0, 1, 1_000_000>>(), Ok(()), "not at the start");
    assert_eq!(total_variation::<Raised<5, 1, 1_000_000>>(), Ok(()), "not past the end");
}

// Goal: where the quotient Q of the step count is a whole number, Q and Q + 1 steps both pass, as
// a clock may round to either side, and no other count does (`super::step_count`). Method: at
// t = ν/8 with ν = 0.45, Q = N/8 exactly; count from Q − 1 to Q + 2 steps.
#[test]
fn a_whole_quotient_takes_its_steps_or_one_more() {
    let cases = cases(0.45 / 8.0);
    let quotient = cases[0].end_time() * 32.0 / 0.45;
    assert_eq!(quotient.to_bits(), 4.0_f64.to_bits(), "Q = {quotient} at N = 32");
    let check = Check::StepCount;
    assert_eq!(run_check::<Counted<1>>(check, &cases), Ok(()), "Q steps");
    assert_eq!(run_check::<Counted<2>>(check, &cases), Ok(()), "Q + 1 steps");
    let run = "jump, N = 32, a = 1, along x: ";
    assert_fails(run_check::<Counted<0>>(check, &cases), &format!("{run}3 steps"));
    assert_fails(run_check::<Counted<3>>(check, &cases), &format!("{run}6 steps"));
}

// Goal: the line of a periodic run that loses mass names no inflow, as there is none
// (`super::conserves`). Method: upwind that leaks.
#[test]
fn a_periodic_loss_names_no_inflow() {
    let check = Check::Conservation { method: METHOD };
    let outcome = run_check::<Upwind<Leaks>>(check, &cases(END_TIME));
    assert_fails(outcome, "jump, N = 32, a = 1, along x: N |M_end − M_0| = ");
}

// Goal: a value that is not finite in an outflow run fails conservation as finite first, and not
// as a panic (invariants tier). Method: Rusanov's scheme that writes a NaN after each step, on a
// gas at rest between outflow boundaries.
#[test]
fn a_nan_in_an_outflow_run_fails_finite_first() {
    let initials: Box<[EulerInitial]> = [32_u32, 64]
        .into_iter()
        .map(|cells| {
            let row = |average: f64| (0..cells).map(|_cell| average).collect::<Box<[f64]>>();
            EulerInitial::new(1.5, Boundary::Outflow, [1.0, 0.0, 0.0, 0.0, 1.0].map(row))
        })
        .collect();
    let cases = [Case::new("rest", END_TIME, initials)];
    let check = Check::Conservation { method: METHOD };
    let outcome = run_euler_check::<Rusanov<rusanov::ProducesNan>>(check, &cases);
    let failure = outcome.expect_err("NaN is not finite");
    assert_eq!(failure.check, Check::Finite, "it fails as finite first: {failure}");
    assert!(failure.message.starts_with("rest, N = 32, along x"), "the run: {failure}");
    assert!(failure.message.contains(", in conservation after step 1: "), "the step: {failure}");
}

// Goal: a run that conservation stops before its first step, as it knows no inflow over a bed that
// is not flat, still has a finite wave-speed bound (`ShallowWaterScheme::wave_speed_max`), and
// another fails as finite first, not as a panic. Method: a scheme whose bound starts as NaN, on a
// slope with outflow.
#[test]
fn a_nan_bound_before_the_first_step_fails_finite_first() {
    let check = Check::Conservation { method: METHOD };
    let outcome = run_shallow_water_check::<HalvesTransverse>(check, &slope(Boundary::Outflow));
    let failure = outcome.expect_err("NaN is not finite");
    assert_eq!(failure.check, Check::Finite, "it fails as finite first: {failure}");
    assert!(failure.message.starts_with("slope, N = 32, along x"), "the run: {failure}");
    let ending = ", in conservation: the wave-speed bound is NaN";
    assert!(failure.message.ends_with(ending), "the line ends with {ending}: {failure}");
}

// Goal: a total that is held to nothing, the momentum along x over a bed that is not flat, does not
// keep conservation from the totals after it (`super::conservation`). Method: a scheme that halves
// the momentum along y alone, on a periodic slope.
#[test]
fn a_total_after_one_that_is_not_held_is_checked() {
    let check = Check::Conservation { method: METHOD };
    let outcome = run_shallow_water_check::<HalvesTransverse>(check, &slope(Boundary::Periodic));
    let failure = outcome.expect_err("half of the momentum along y is lost");
    assert_eq!(failure.check, check, "it fails conservation itself: {failure}");
    assert!(failure.message.starts_with("slope, N = 32, along x"), "the run: {failure}");
    assert!(failure.message.contains(": in hu along y, N |M_end"), "the variable: {failure}");
}

// Goal: the total variation sums the differences of neighbours, the pair across the wrap included.
// Method: four averages worked by hand and exact: 1 + 2 + 4 + 7 = 14.
#[test]
fn the_total_variation_is_that_of_the_neighbours() {
    let variation = variation_of(&[1.0, 2.0, 4.0, 8.0]);
    assert_eq!(variation.to_bits(), 14.0_f64.to_bits(), "TV = {variation}");
}

// Goal: the range holds the least and the greatest average, and the largest magnitude, also where
// that is below 1 and of a negative average in the middle. Method: compare bit for bit.
#[test]
fn a_range_spans_its_averages() {
    let range = Range::spanning(&[0.25, -0.5, 0.125]);
    let found = [range.least, range.greatest, range.magnitude];
    assert_eq!(found.map(f64::to_bits), [-0.5, 0.25, 0.5].map(f64::to_bits), "{found:?}");
}
