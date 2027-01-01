//! The tests of `super` at its edges: the flux, the extent and the scales of a state worked out by
//! hand, states just not admissible, a bed that moves by exactly as much as it may, and what a run
//! whose state swells and shrinks leaves behind. `crate::checks::tests` runs the checks on whole
//! schemes.

use core::marker::PhantomData;

use base::index::CellCount;

use super::{Extent, SteppedShallowWater, Water, admissible, bed_kept, inadmissible_cell};
use crate::checks::contracts::Contract;
use crate::checks::hydrostatic::{HydrostaticRusanov, NegativeDepth, Sound};
use crate::checks::schemes::cells_along;
use crate::checks::{Case, Check, Failure, Run, Shared, run};
use crate::contract::{
    Axis, Boundary, Courant, Limiter, Method, ShallowWaterInitial, ShallowWaterProblem,
    ShallowWaterScheme, ShallowWaterVariable, SspRungeKutta, shallow_water_row,
};

/// The gravitational acceleration g of every run here.
const GRAVITY: f64 = 2.0;

/// The end time of the runs.
const END_TIME: f64 = 0.25;

/// Water with h = 2, v = (4, 3) and b = ½: c = 2.
const FAST: [f64; 4] = [2.0, 8.0, 6.0, 0.5];

/// Water at rest with h = ½ and b = ½: c = 1.
const REST: [f64; 4] = [0.5, 0.0, 0.0, 0.5];

/// Water with h = ½, v = (1, 2) and b = ½, whose flux along x is (½, ¾, 1, 0).
const WIND: [f64; 4] = [0.5, 0.5, 1.0, 0.5];

/// A method of two stages a step.
const TWO_STAGES: Method = Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Two };

/// The state that every cell holds after each step of a [`Scripted`] scheme.
trait Script {
    /// The states, one for each step.
    fn states() -> Box<[[f64; 4]]>;
}

/// [`FAST`] after the first step and [`REST`] after the second.
#[derive(Debug)]
struct Swell;

impl Script for Swell {
    fn states() -> Box<[[f64; 4]]> {
        Box::new([FAST, REST])
    }
}

/// Still water over a bed at −2, which `SPACINGS` · ε lift in the third step.
#[derive(Debug)]
struct Lift<const SPACINGS: u32>;

impl<const SPACINGS: u32> Script for Lift<SPACINGS> {
    fn states() -> Box<[[f64; 4]]> {
        let lifted = -2.0 + f64::from(SPACINGS) * f64::EPSILON;
        assert!(lifted > -2.0, "the bed moves");
        Box::new([[1.0, 0.0, 0.0, -2.0], [1.0, 0.0, 0.0, -2.0], [1.0, 0.0, 0.0, lifted]])
    }
}

/// A scheme that takes a step for each state of the script `S` to the time asked for, whatever its
/// data. Its wave-speed bound is 7.
#[derive(Debug)]
struct Scripted<S> {
    /// The averages of the four variables, in the order of [`ShallowWaterVariable::ALL`].
    averages: Box<[f64]>,
    /// The axis the rows lie along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The script.
    script: PhantomData<S>,
}

impl<S: Script> ShallowWaterScheme for Scripted<S> {
    fn new(problem: &ShallowWaterProblem<'_>) -> Self {
        let rows = ShallowWaterVariable::ALL.iter();
        let averages: Box<[f64]> =
            rows.flat_map(|name| problem.initial().averages(*name)).copied().collect();
        assert_eq!(problem.axis(), Axis::AlongX, "the run lies along x");
        assert!(!averages.is_empty(), "a run has at least one cell");
        Self { averages, axis: problem.axis(), time: 0.0, steps: 0, script: PhantomData }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        let states = S::states();
        let count = CellCount::from_usize(states.len()).value();
        assert!(self.steps < count, "the scheme takes one step for each state");
        let state = *states.get(CellCount::new(self.steps).to_usize()).expect("a state is left");
        let cells = self.averages.len().div_euclid(state.len());
        for (row, average) in self.averages.chunks_exact_mut(cells).zip(state) {
            row.fill(average);
        }
        self.steps += 1;
        self.time = time * f64::from(self.steps) / f64::from(count);
    }

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        shallow_water_row(&self.averages, variable)
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(self.cell_averages(ShallowWaterVariable::Depth), self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn time(&self) -> f64 {
        self.time
    }

    fn wave_speed_max(&self) -> f64 {
        7.0
    }
}

/// Data of `cells` cells that hold `low` on the left half and `high` on the right.
fn halves(cells: u32, boundary: Boundary, low: [f64; 4], high: [f64; 4]) -> ShallowWaterInitial {
    assert!(cells.is_multiple_of(2), "x = ½ is a cell edge");
    let mut sides = low.into_iter().zip(high);
    let rows = [(); 4].map(|()| {
        let (left, right) = sides.next().expect("a state has four variables");
        (0..cells).map(|cell| if 2 * cell < cells { left } else { right }).collect()
    });
    assert!(sides.next().is_none(), "each variable has a row");
    ShallowWaterInitial::new(GRAVITY, boundary, rows)
}

/// The case `label` of water in the one state `state`, periodic, at N = 32 and 64.
fn uniform(label: &'static str, state: [f64; 4]) -> [Case<ShallowWaterInitial>; 1] {
    let initials = [32, 64].map(|cells| halves(cells, Boundary::Periodic, state, state));
    assert!(initials.iter().all(ShallowWaterInitial::is_flat), "the bed is flat");
    [Case::new(label, END_TIME, initials.into())]
}

/// The run of [`Swell`] at N = 32 and ν = ½ from [`WIND`] on the left half and [`REST`] on the
/// right, between outflow boundaries.
fn swollen() -> Run {
    type Scheme = SteppedShallowWater<Scripted<Swell>>;
    let initial = halves(32, Boundary::Outflow, WIND, REST);
    let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(0.5), &initial);
    let outcome = run::<Scheme>(&problem, END_TIME, Check::Finite, "swell");
    let ended = outcome.expect("every state is finite and admissible");
    assert_eq!(ended.steps, 2, "the scheme takes two steps");
    assert_eq!(ended.strides.len(), 2, "and the check drives them");
    ended
}

/// What the check of the bed says, for a method of two stages, of a bed at −2 that `SPACINGS` · ε
/// lift in three steps.
fn lifted<const SPACINGS: u32>() -> Result<(), Failure> {
    let cases = uniform("lift", [1.0, 0.0, 0.0, -2.0]);
    let mut shared = Shared::new(&cases, 1);
    let outcome =
        bed_kept::<SteppedShallowWater<Scripted<Lift<SPACINGS>>>>(&cases, TWO_STAGES, &mut shared);
    let first = shared.runs.first().and_then(Option::as_ref).expect("the run at N = 32 is kept");
    assert_eq!(first.steps, 3, "the scheme takes three steps");
    assert_eq!(TWO_STAGES.stages(), 2, "of two stages each");
    outcome
}

/// The bits of `values`.
fn bits<const COUNT: usize>(values: [f64; COUNT]) -> [u64; COUNT] {
    values.map(f64::to_bits)
}

// Goal: the flux along the normal is (hu, hu² + ½gh², huv, 0), none of it the bed's. Method: h = 2,
// (u, v) = (3, −1), b = 5 and g = 8: (6, 18 + 16, −6, 0).
#[test]
fn the_flux_of_water_leaves_the_bed() {
    let flux = Water::new([2.0, 6.0, -2.0, 5.0], 8.0).flux(8.0);
    assert_eq!(bits(flux), bits([6.0, 34.0, -6.0, 0.0]), "{flux:?}");
}

// Goal: the extent of thin water is its own, with no least value of any quantity. Method: one cell
// with h = 1/16, (u, v) = (¼, ⅛), b = ¼ and g = 4, so that c = √¼ = ½, all exact.
#[test]
fn thin_water_has_a_small_extent() {
    let averages = [0.0625, 0.015_625, 0.007_812_5, 0.25];
    let extent = Extent::spanning(&averages, Axis::AlongX, 4.0);
    let Extent { depth, speed, transverse, bed } = extent;
    let found = [depth, speed, transverse, bed];
    assert_eq!(bits(found), bits([0.0625, 0.75, 0.125, 0.25]), "{found:?}");
}

// Goal: the scales of the totals are H, S (H + B), H V and B
// (`crate::thresholds::CONSERVATION_CONSTANT_SHALLOW_WATER`). Method: H = 2, S = 3, V = 5, B = 7.
#[test]
fn the_scales_of_the_water_are_those_of_the_extent() {
    let scales = Extent { depth: 2.0, speed: 3.0, transverse: 5.0, bed: 7.0 }.scales();
    assert_eq!(bits(scales), bits([2.0, 27.0, 10.0, 7.0]), "{scales:?}");
}

// Goal: a depth of 0 is not admissible, nor is one below 0 or NaN, and the phrase names the cell
// and the value. Method: two cells at rest, of which the second has the depth.
#[test]
fn a_state_without_depth_is_not_admissible() {
    let second = |depth: f64| inadmissible_cell(&[1.0, depth, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(second(0.5), None, "shallow water");
    for (depth, shown) in [(0.0, "0e0"), (-1.0, "-1e0"), (f64::NAN, "NaN")] {
        let phrase = format!("the depth of cell 1 is {shown}");
        assert_eq!(second(depth), Some(phrase), "h = {depth}");
    }
}

// Goal: admissible states reads the averages that a shared run ended at, and does not trust that
// the wrapper judged them (`super::admissible`). Method: a finished run whose first depth is then
// made negative; the assertion fires.
#[test]
#[should_panic(expected = "the wrapper judged the state the run ended at")]
fn a_shared_run_that_ends_inadmissible_is_refused() {
    type Scheme = HydrostaticRusanov<Sound>;
    let cases = uniform("rest", REST);
    let mut shared = Shared::new(&cases, 1);
    assert_eq!(admissible::<Scheme>(&cases, &mut shared), Ok(()), "the run as it ended");
    let ended = shared.runs[0].as_mut().expect("the run at N = 32 is kept");
    assert_eq!(ended.averages.len(), 32 * 4, "its averages");
    ended.averages[0] = -1.0;
    let outcome = admissible::<Scheme>(&cases, &mut shared);
    assert!(outcome.is_err(), "unreachable: the state must be refused");
}

// Goal: the check of the bed passes on the failure of a run that it drives itself. Method: the
// control that negates a depth, with no run shared.
#[test]
fn the_check_of_the_bed_passes_on_a_failed_run() {
    type Scheme = SteppedShallowWater<HydrostaticRusanov<NegativeDepth>>;
    let cases = uniform("rest", REST);
    let method = Method::DonorCellForwardEuler;
    let failure = bed_kept::<Scheme>(&cases, method, &mut Shared::new(&cases, 1))
        .expect_err("a depth is negative");
    assert_eq!(failure.check, Check::Admissible, "{failure}");
    assert!(failure.message.contains("the depth of cell 0 is -"), "{failure}");
}

// Goal: a bed may move by 2ε max |b| a stage (`crate::thresholds::SHALLOW_WATER_BED_ROUNDING`), and
// no further. Method: a bed at −2 in three steps of two stages may move by 24ε, and ε more breaks
// the bound. All of it is exact.
#[test]
fn a_bed_may_reach_its_bound_and_not_pass_it() {
    assert_eq!(lifted::<24>(), Ok(()), "at the bound");
    let failure = lifted::<25>().expect_err("the bed is past the bound");
    let (after, allowed) = (-2.0 + 25.0 * f64::EPSILON, 24.0 * f64::EPSILON);
    let line = format!(
        "ERROR conservation: lift, N = 32, along x: the bed of cell 0 moves from -2e0 to {after:e} \
         in 3 steps, by more than {allowed:e}"
    );
    assert_eq!(failure.to_string(), line, "past the bound");
}

// Goal: the slack of a step is 4ε S for its speed S and 4ε τ for its length τ = ν / (N S)
// (`crate::thresholds::SHALLOW_WATER_SPEED_ROUNDING`). Method: the second step of the run starts
// from `FAST`, whose S = 4 + 2 is exact.
#[test]
fn a_step_has_the_slack_of_the_water_it_starts_from() {
    let ended = swollen();
    let second = ended.strides[1];
    let full = 0.5 / (32.0 * 6.0);
    let found = [second.speed, second.speed_slack, second.full, second.full_slack];
    let expected = [6.0, 24.0 * f64::EPSILON, full, 4.0 * f64::EPSILON * full];
    assert_eq!(bits(found), bits(expected), "{found:?}");
}

// Goal: the totals of an outflow run are scaled by the largest states that it passed through, not
// by those at its ends, and have gained t times the flux of the low far state less that of the high
// one; and the run keeps the scheme's bound. Method: `FAST`, held after the first step alone, has
// H = 2, S = 6, V = 3 and B = ½, so the scales are 2, 6 · 2.5, 6 and ½ a cell. The flux of `WIND`
// less the ¼ of pressure of `REST` is (½, ½, 1, 0), for t = ¼ over 32 cells: 4, 4, 8 and 0.
#[test]
fn a_swollen_run_keeps_its_largest_scales_and_its_inflow() {
    let ended = swollen();
    assert_eq!(ended.wave_speed.to_bits(), 7.0_f64.to_bits(), "the bound {}", ended.wave_speed);
    let scales = [2.0, 15.0, 6.0, 0.5].map(|scale: f64| 32.0 * scale);
    let inflows = [4.0, 4.0, 8.0, 0.0];
    assert_eq!(ended.totals.len(), scales.len(), "a total per variable");
    for (total, (scale, inflow)) in ended.totals.iter().zip(scales.into_iter().zip(inflows)) {
        assert_eq!(total.scale.to_bits(), scale.to_bits(), "{total:?} has the scale {scale}");
        assert_eq!(total.inflow, Some(inflow), "the inflow");
    }
}

// Goal: a periodic run accounts for its totals to the time asked for
// (`SteppedShallowWater::advance_accounted`). Method: the swelling scheme, which reaches it in two
// steps.
#[test]
fn a_periodic_run_accounts_to_the_time_asked_for() {
    let initial = halves(32, Boundary::Periodic, WIND, REST);
    let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(0.5), &initial);
    let mut scheme = <SteppedShallowWater<Scripted<Swell>> as Contract>::start(&problem);
    let check = Check::Conservation { method: Method::DonorCellForwardEuler };
    let strides = scheme.advance_accounted(END_TIME, check, "swell").expect("it stays finite");
    assert_eq!(strides.len(), 2, "the scheme takes two steps");
    let reached = strides[1].end;
    assert_eq!(reached.to_bits(), END_TIME.to_bits(), "the run ends at t = {reached}");
}

// Goal: an outflow run over a bed that is not flat accounts for no step, since its inflow is
// unknown from the start (`SteppedShallowWater::advance_accounted`). Method: the sound control over
// a bed that is ½ on the left half and 0 on the right.
#[test]
fn an_outflow_run_over_a_step_accounts_for_no_step() {
    let initial = halves(32, Boundary::Outflow, REST, [0.5, 0.0, 0.0, 0.0]);
    assert!(!initial.is_flat(), "the bed has a step");
    let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(0.5), &initial);
    let mut scheme = <SteppedShallowWater<HydrostaticRusanov<Sound>> as Contract>::start(&problem);
    let check = Check::Conservation { method: Method::DonorCellForwardEuler };
    let strides = scheme.advance_accounted(END_TIME, check, "step").expect("no step fails");
    assert!(strides.is_empty(), "{strides:?}");
    assert_eq!(scheme.steps(), 0, "the steps driven");
}
