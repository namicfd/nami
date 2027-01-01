//! The tests of `super` at its edges: what a contract reads back of a run whose largest average
//! grows and falls, its default way to an accounted time, the far states of a row and the reach of
//! a step. `crate::checks::tests` runs the checks on whole schemes.

use base::index::CellCount;

use super::{Advected, Contract, Stepped, far_cells_of, reach_per_step};
use crate::checks::schemes::{Sound, Upwind, cells_along};
use crate::checks::{Check, run};
use crate::contract::{
    Axis, BurgersProblem, BurgersScheme, Courant, Initial, Limiter, Method, Problem, SspRungeKutta,
    System,
};
use crate::thresholds::{BURGERS_COURANT_NUMBER, COURANT_NUMBER};

/// The end time of the runs.
const END_TIME: f64 = 0.25;

/// PLM with a two-stage and with a three-stage integrator.
const PLM: [Method; 2] = [
    Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Two },
    Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Three },
];

/// A row that takes two steps to the time asked for: after the first it holds 3 in every cell, and
/// after the second 2.5. Its wave-speed bound is the average that the step started from.
#[derive(Debug)]
struct Swells {
    /// The cell averages.
    averages: Box<[f64]>,
    /// The axis the row lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The wave-speed bound of the last step.
    wave_speed: f64,
}

impl BurgersScheme for Swells {
    fn new(problem: &BurgersProblem<'_>) -> Self {
        let averages: Box<[f64]> = problem.initial().averages().into();
        assert!(!averages.is_empty(), "a row has at least one cell");
        assert_eq!(problem.axis(), Axis::AlongX, "the run lies along x");
        Self { averages, axis: problem.axis(), time: 0.0, steps: 0, wave_speed: 0.0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(self.steps < 2, "the row takes two steps");
        assert!(time > self.time, "a step is taken toward a later time");
        assert!(!self.averages.is_empty(), "a row has at least one cell");
        let (level, end) = if self.steps == 0 { (3.0, 0.5 * time) } else { (2.5, time) };
        self.wave_speed = self.averages[0];
        self.averages.fill(level);
        self.time = end;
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

    fn time(&self) -> f64 {
        self.time
    }

    fn wave_speed_max(&self) -> f64 {
        self.wave_speed
    }
}

// Goal: the scale of a Burgers total is N max |ū| over the run, not over its start or its end
// (`crate::thresholds::CONSERVATION_CONSTANT_BURGERS`), and the run keeps the bound of its last
// step. Method: 32 cells that start at 2, rise to 3 and fall to 2.5: the scale is 96 and the bound
// 3, both exact.
#[test]
fn a_burgers_run_keeps_its_largest_average_and_its_last_bound() {
    let initial = Initial::new(vec![2.0; 32].into());
    let problem = BurgersProblem::new(Axis::AlongX, Courant(BURGERS_COURANT_NUMBER), &initial);
    let outcome = run::<Stepped<Swells>>(&problem, END_TIME, Check::Finite, "level");
    let ended = outcome.expect("every value is finite");
    assert_eq!(ended.steps, 2, "the row takes two steps");
    assert_eq!(ended.totals.len(), 1, "Burgers' equation has one variable");
    assert_eq!(ended.totals[0].inflow, Some(0.0), "nothing flows into a periodic run");
    let scale = ended.totals[0].scale;
    assert_eq!(scale.to_bits(), 96.0_f64.to_bits(), "N max |ū| = {scale}");
    assert_eq!(ended.wave_speed.to_bits(), 3.0_f64.to_bits(), "the bound {}", ended.wave_speed);
}

// Goal: a contract whose runs are all periodic accounts for its totals to the time asked for
// (`Contract::advance_accounted`). Method: upwind from a step, advanced so and run to the same
// time: the steps and the averages agree, bit for bit.
#[test]
fn a_periodic_contract_accounts_to_the_time_asked_for() {
    let averages = (0..32_u32).map(|cell| if cell < 16 { 1.0 } else { 0.0 });
    let initial = Initial::new(averages.collect());
    let problem = Problem::new(Axis::AlongX, 1.0, Courant(COURANT_NUMBER), &initial);
    let check = Check::Conservation { method: Method::DonorCellForwardEuler };
    let outcome = run::<Advected<Upwind<Sound>>>(&problem, END_TIME, check, "step");
    let ended = outcome.expect("upwind stays finite");
    let mut scheme = <Advected<Upwind<Sound>> as Contract>::start(&problem);
    let strides = scheme.advance_accounted(END_TIME, check, "step").expect("upwind stays finite");
    assert!(strides.is_empty(), "the scheme advances in one call");
    assert!(ended.steps > 1, "the run takes steps: {}", ended.steps);
    assert_eq!(scheme.steps(), ended.steps, "the steps to the same time");
    let bits = |row: &[f64]| row.iter().map(|average| average.to_bits()).collect::<Box<[u64]>>();
    assert_eq!(bits(scheme.averages()), bits(&ended.averages), "the averages at the same time");
}

// Goal: a contract takes the conservation constant of its own system. Method: advection's and
// Burgers' for PLM with three stages, 3 · 10 and 3 · 7.5.
#[test]
fn a_contract_takes_the_conservation_constant_of_its_system() {
    let advection = Advected::<Upwind<Sound>>::conservation_per_step(PLM[1]);
    assert_eq!(advection.to_bits(), 30.0_f64.to_bits(), "advection's {advection}");
    let burgers = Stepped::<Swells>::conservation_per_step(PLM[1]);
    assert_eq!(burgers.to_bits(), 22.5_f64.to_bits(), "Burgers' {burgers}");
}

// Goal: the far states are the cells that equal the end cell, on the side that has fewer. Method: a
// row with two such cells on one side and three on the other, and its mirror image.
#[test]
fn the_far_cells_are_those_of_the_shorter_side() {
    assert_eq!(far_cells_of(&[1.0, 1.0, 2.0, 2.0, 2.0], System::Advection), 2, "two on the left");
    assert_eq!(far_cells_of(&[2.0, 2.0, 2.0, 1.0, 1.0], System::Advection), 2, "on the right");
}

// Goal: data cross one cell per stage of donor cell and two per stage of PLM (`reach_per_step`).
// Method: compare with the products written out here.
#[test]
fn a_step_reaches_the_cells_of_its_stages() {
    assert_eq!(reach_per_step(Method::DonorCellForwardEuler), 1, "one stage of one cell");
    assert_eq!(PLM.map(reach_per_step), [4, 6], "two and three stages of two cells");
}
