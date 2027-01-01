//! The tests of `super` at its edges: the iterations of a root, the extent and the scales of a
//! state worked out by hand, states just not admissible, and what a run whose state swells and
//! shrinks leaves behind. `crate::checks::tests` runs the checks on whole schemes.

use base::index::CellCount;

use super::{
    Extent, ROOT_ARGUMENT_MAX, ROOT_ARGUMENT_MIN, SteppedEuler, admissible, inadmissible_cell,
    root_within, square_root,
};
use crate::checks::contracts::Contract;
use crate::checks::rusanov::{Rusanov, Sound};
use crate::checks::schemes::cells_along;
use crate::checks::{Case, Check, Run, Shared, run};
use crate::contract::{
    Axis, Boundary, Courant, EulerInitial, EulerProblem, EulerScheme, EulerVariable, Method,
    euler_row,
};

/// The ratio of specific heats γ of every state here.
const GAMMA: f64 = 1.5;

/// The end time of the runs.
const END_TIME: f64 = 0.25;

/// A gas with ρ = 2, v = (4, 1, −1) and p = 3: c = 3/2 and E = 24.
const FAST: [f64; 5] = [2.0, 8.0, 2.0, -2.0, 24.0];

/// A gas at rest with ρ = 1 and p = ½.
const REST: [f64; 5] = [1.0, 0.0, 0.0, 0.0, 1.0];

/// A gas with ρ = 1, v = (1, 0, 0) and p = ½, whose flux along x is (1, 3/2, 0, 0, 2).
const WIND: [f64; 5] = [1.0, 1.0, 0.0, 0.0, 1.5];

/// A scheme that takes two steps to the time asked for, whatever its data: after the first every
/// cell holds [`FAST`], and after the second [`REST`]. Its wave-speed bound is 7.
#[derive(Debug)]
struct Swells {
    /// The averages of the five variables, in the order of [`EulerVariable::ALL`].
    averages: Box<[f64]>,
    /// The axis the rows lie along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
}

impl EulerScheme for Swells {
    fn new(problem: &EulerProblem<'_>) -> Self {
        let rows = EulerVariable::ALL.iter().flat_map(|name| problem.initial().averages(*name));
        let averages: Box<[f64]> = rows.copied().collect();
        assert_eq!(problem.axis(), Axis::AlongX, "the run lies along x");
        assert!(!averages.is_empty(), "a run has at least one cell");
        Self { averages, axis: problem.axis(), time: 0.0, steps: 0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(self.steps < 2, "the scheme takes two steps");
        assert!(time > self.time, "a step is taken toward a later time");
        let (state, end) = if self.steps == 0 { (FAST, 0.5 * time) } else { (REST, time) };
        let cells = self.averages.len().div_euclid(state.len());
        for (row, average) in self.averages.chunks_exact_mut(cells).zip(state) {
            row.fill(average);
        }
        self.time = end;
        self.steps += 1;
    }

    fn cell_averages(&self, variable: EulerVariable) -> &[f64] {
        euler_row(&self.averages, variable)
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(self.cell_averages(EulerVariable::Density), self.axis, axis)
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
fn halves(cells: u32, boundary: Boundary, low: [f64; 5], high: [f64; 5]) -> EulerInitial {
    assert!(cells.is_multiple_of(2), "x = ½ is a cell edge");
    let mut sides = low.into_iter().zip(high);
    let rows = [(); 5].map(|()| {
        let (left, right) = sides.next().expect("a state has five variables");
        (0..cells).map(|cell| if 2 * cell < cells { left } else { right }).collect()
    });
    assert!(sides.next().is_none(), "each variable has a row");
    EulerInitial::new(GAMMA, boundary, rows)
}

/// The run of [`Swells`] at N = 32 and ν = ½ from [`WIND`] on the left half and [`REST`] on the
/// right, between outflow boundaries.
fn swollen() -> Run {
    let initial = halves(32, Boundary::Outflow, WIND, REST);
    let problem = EulerProblem::new(Axis::AlongX, Courant(0.5), &initial);
    let outcome = run::<SteppedEuler<Swells>>(&problem, END_TIME, Check::Finite, "swell");
    let ended = outcome.expect("every state is finite and admissible");
    assert_eq!(ended.steps, 2, "the scheme takes two steps");
    assert_eq!(ended.strides.len(), 2, "and the check drives them");
    ended
}

/// The bits of `values`.
fn bits<const COUNT: usize>(values: [f64; COUNT]) -> [u64; COUNT] {
    values.map(f64::to_bits)
}

// Goal: the iteration starts at (1 + x)/2, and one iteration is enough where that is the root.
// Method: √1 within one iteration.
#[test]
fn the_root_of_one_takes_one_iteration() {
    let root = root_within(1.0, 1);
    assert_eq!(root.to_bits(), 1.0_f64.to_bits(), "√1 = {root}");
}

// Goal: a root takes no more iterations than it may. Method: √1, which needs one, within none.
#[test]
#[should_panic(expected = "the root of 1 converges within 0 iterations")]
fn a_root_without_iterations_is_refused() {
    let root = root_within(1.0, 0);
    assert!(root > 0.0, "unreachable: the iteration must be refused");
}

// Goal: the iterations suffice at both ends of the range that a root is taken of, where they are
// the most (`super::ROOT_ITERATIONS_MAX`). Method: the roots of 10⁻³⁰ and 10³⁰, to 4ε.
#[test]
fn a_root_converges_at_the_ends_of_its_range() {
    for (value, expected) in [(ROOT_ARGUMENT_MIN, 1.0e-15), (ROOT_ARGUMENT_MAX, 1.0e15)] {
        let root = square_root(value);
        let error = (root / expected - 1.0).abs();
        assert!(error <= 4.0 * f64::EPSILON, "√{value:e} = {root:e}, off by {error:e}");
    }
}

// Goal: the extent of a thin gas is its own, with no least value of any quantity. Method: one cell
// at rest with ρ = 5/8, p = 1/32 and γ = 5/4, so that c = √(γp/ρ) = ¼ and E = 1/8, all exact.
#[test]
fn a_thin_gas_has_a_small_extent() {
    let extent = Extent::spanning(&[0.625, 0.0, 0.0, 0.0, 0.125], Axis::AlongX, 1.25);
    let Extent { density, speed, transverse: [second, third], pressure, width } = extent;
    let found = [density, speed, second, third, pressure, width];
    assert_eq!(bits(found), bits([0.625, 0.25, 0.0, 0.0, 0.031_25, 0.25]), "{found:?}");
}

// Goal: the scales of the totals are R, R S, R V₁, R V₂ and P/(γ − 1) + R (S² + V₁² + V₂²)
// (`crate::thresholds::CONSERVATION_CONSTANT_EULER`). Method: R = 2, S = 3, V = (5, 7), P = 11 and
// γ = 3/2: the last is 22 + 2 · 83 = 188.
#[test]
fn the_scales_of_the_totals_are_those_of_the_extent() {
    let transverse = [5.0, 7.0];
    let extent = Extent { density: 2.0, speed: 3.0, transverse, pressure: 11.0, width: 3.0 };
    let scales = extent.scales(GAMMA);
    assert_eq!(bits(scales), bits([2.0, 6.0, 10.0, 14.0, 188.0]), "{scales:?}");
}

// Goal: a density or a pressure of 0 is not admissible, nor is one below 0 or NaN, and the phrase
// names the cell and the value. Method: two cells, of which the second has ρ = `density` and
// E = `energy` at rest, so that p = E/2.
#[test]
fn a_state_without_density_or_pressure_is_not_admissible() {
    let second = |density: f64, energy: f64| {
        let averages = [1.0, density, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, energy];
        inadmissible_cell(&averages, Axis::AlongX, GAMMA)
    };
    assert_eq!(second(1.0, 1.0), None, "a gas at rest");
    for (density, shown) in [(0.0, "0e0"), (-1.0, "-1e0"), (f64::NAN, "NaN")] {
        let phrase = format!("the density of cell 1 is {shown}");
        assert_eq!(second(density, 1.0), Some(phrase), "ρ = {density}");
    }
    for (energy, shown) in [(0.0, "0e0"), (-1.0, "-5e-1"), (f64::NAN, "NaN")] {
        let phrase = format!("the pressure of cell 1 is {shown}");
        assert_eq!(second(1.0, energy), Some(phrase), "E = {energy}");
    }
}

// Goal: admissible states reads the averages that a shared run ended at, and does not trust that
// the wrapper judged them (`super::admissible`). Method: a finished run whose first density is then
// made negative; the assertion fires.
#[test]
#[should_panic(expected = "the wrapper judged the state the run ended at")]
fn a_shared_run_that_ends_inadmissible_is_refused() {
    type Scheme = SteppedEuler<Rusanov<Sound>>;
    let start = |cells: u32| halves(cells, Boundary::Periodic, REST, REST);
    let cases = [Case::new("rest", END_TIME, [32, 64].map(start).into())];
    let mut shared = Shared::new(&cases, 1);
    assert_eq!(admissible::<Rusanov<Sound>>(&cases, &mut shared), Ok(()), "the run as it ended");
    let ended = shared.runs[0].as_mut().expect("the run at N = 32 is kept");
    assert_eq!(ended.averages.len(), 32 * Scheme::VARIABLES.len(), "its averages");
    ended.averages[0] = -1.0;
    let outcome = admissible::<Rusanov<Sound>>(&cases, &mut shared);
    assert!(outcome.is_err(), "unreachable: the state must be refused");
}

// Goal: the slack of a step is 6ε W for its speed S and τ · 6ε W/S for its length τ = ν / (N S)
// (`crate::thresholds::EULER_SPEED_ROUNDING`). Method: the second step of the run starts from
// `FAST`, whose S = 4 + 3/2 and W = 4 + 3/2 · 4 = 10 are exact.
#[test]
fn a_step_has_the_slack_of_the_state_it_starts_from() {
    let ended = swollen();
    let second = ended.strides[1];
    let slack = 60.0 * f64::EPSILON;
    let full = 0.5 / (32.0 * 5.5);
    let found = [second.speed, second.speed_slack, second.full, second.full_slack];
    assert_eq!(bits(found), bits([5.5, slack, full, full * (slack / 5.5)]), "{found:?}");
}

// Goal: the totals of an outflow run are scaled by the largest states that it passed through, not
// by those at its ends, and have gained t times the flux of the low far state less that of the high
// one; and the run keeps the scheme's bound. Method: `FAST`, held after the first step alone, has
// S = 5.5, V = (1, 1) and P = 3, so its energy scale is 6 + 2 · 32.25 = 70.5 a cell. The flux of
// `WIND` less the ½ of pressure of `REST` is (1, 1, 0, 0, 2), for t = ¼ over 32 cells: 8 of each.
#[test]
fn a_swollen_run_keeps_its_largest_scales_and_its_inflow() {
    let ended = swollen();
    assert_eq!(ended.wave_speed.to_bits(), 7.0_f64.to_bits(), "the bound {}", ended.wave_speed);
    let scales = [2.0, 11.0, 2.0, 2.0, 70.5].map(|scale: f64| 32.0 * scale);
    let inflows = [8.0, 8.0, 0.0, 0.0, 16.0];
    assert_eq!(ended.totals.len(), scales.len(), "a total per variable");
    for (total, (scale, inflow)) in ended.totals.iter().zip(scales.into_iter().zip(inflows)) {
        assert_eq!(total.scale.to_bits(), scale.to_bits(), "{total:?} has the scale {scale}");
        assert_eq!(total.inflow, Some(inflow), "the inflow");
    }
}

// Goal: a periodic run accounts for its totals to the time asked for
// (`SteppedEuler::advance_accounted`). Method: the swelling scheme, which reaches it in two steps.
#[test]
fn a_periodic_run_accounts_to_the_time_asked_for() {
    let initial = halves(32, Boundary::Periodic, WIND, REST);
    let problem = EulerProblem::new(Axis::AlongX, Courant(0.5), &initial);
    let mut scheme = <SteppedEuler<Swells> as Contract>::start(&problem);
    let check = Check::Conservation { method: Method::DonorCellForwardEuler };
    let strides = scheme.advance_accounted(END_TIME, check, "swell").expect("it stays finite");
    assert_eq!(strides.len(), 2, "the scheme takes two steps");
    let reached = strides[1].end;
    assert_eq!(reached.to_bits(), END_TIME.to_bits(), "the run ends at t = {reached}");
}
