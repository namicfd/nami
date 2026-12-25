//! The tests of entropy decay at its two bounds: a run whose entropy ends exactly at a bound
//! passes, and one a single rounding past it fails. `super::super::tests` runs the check on whole
//! schemes.
//!
//! With K = 9, the overshoot constant of donor cell, one step's margin per squared speed is
//! 2N K ε = 18 N ε. Every state after a step has averages near 2, so its entropy is near 4N, where
//! the spacing of `f64` is 4N ε, N being a power of two. In those units:
//!
//! - after step 2 from data at 2, the bound over the run is 18 N ε · 2² · (2 + 1) = 216 N ε, 54
//!   spacings above the initial entropy;
//! - in a step from a state at 2, the bound per step is 18 N ε · 2² · 2 = 144 N ε, 36 spacings
//!   above the entropy before the step.

use base::index::CellCount;

use crate::checks::schemes::cells_along;
use crate::checks::{Case, Check, Failure, run_burgers_check};
use crate::contract::{Axis, BurgersProblem, BurgersScheme, Initial, Method, largest_magnitude};
use crate::thresholds::OVERSHOOT_CONSTANT_BURGERS;

/// The check, with donor cell's margins.
const ENTROPY_DECAY: Check = Check::EntropyDecay { method: Method::DonorCellForwardEuler };

/// The end time of the runs, each of two steps of half of it.
const END_TIME: f64 = 1.0;

/// A row that takes two steps and no flux: after each it holds 2 in every cell, but for the first
/// one, raised so that the entropy Σ ū² is 4N and `FIRST` spacings after step 1, and 4N and
/// `SECOND` spacings after step 2.
#[derive(Debug)]
struct Scripted<const FIRST: u32, const SECOND: u32> {
    /// The cell averages.
    averages: Box<[f64]>,
    /// The axis the row lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The largest |ū| of the state that the last step started from.
    wave_speed: f64,
}

impl<const FIRST: u32, const SECOND: u32> BurgersScheme for Scripted<FIRST, SECOND> {
    fn new(problem: &BurgersProblem<'_>) -> Self {
        let averages: Box<[f64]> = problem.initial().averages().into();
        assert!(!averages.is_empty(), "a row has at least one cell");
        Self { averages, axis: problem.axis(), time: 0.0, steps: 0, wave_speed: 0.0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(self.steps < 2, "the script has two steps");
        self.wave_speed = largest_magnitude(&self.averages);
        let (spacings, end) = if self.steps == 0 { (FIRST, 0.5 * time) } else { (SECOND, time) };
        assert!(end > self.time, "a step moves time forward");
        self.averages.fill(2.0);
        self.averages[0] = raised(CellCount::from_usize(self.averages.len()), spacings);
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

/// The average whose square is 4 and `spacings` · 4N ε, for N = `cells`: 2 (1 + ½ `spacings` N ε),
/// whose square exceeds that by a term of order ε², far below the spacing of `f64` at 4.
fn raised(cells: CellCount, spacings: u32) -> f64 {
    assert!(cells.value().is_power_of_two(), "N = {} scales a spacing exactly", cells.value());
    let count = f64::from(cells.value());
    let average = 2.0 + f64::from(spacings) * count * f64::EPSILON;
    let above = average * average - 4.0;
    let expected = f64::from(spacings) * 4.0 * count * f64::EPSILON;
    assert_eq!(above.to_bits(), expected.to_bits(), "the square is raised by {spacings} spacings");
    average
}

/// The outcome of entropy decay on the scripted row from data at `level` in every cell.
fn outcome<const FIRST: u32, const SECOND: u32>(level: f64) -> Result<(), Failure> {
    assert_eq!(OVERSHOOT_CONSTANT_BURGERS.to_bits(), 9.0_f64.to_bits(), "K = 9");
    assert!(level >= 2.0, "the data start at the script's level, 2, or above it");
    let initials: Box<[Initial]> =
        [32, 64].into_iter().map(|cells| Initial::new(vec![level; cells].into())).collect();
    let cases = [Case::new("level", END_TIME, initials)];
    run_burgers_check::<Scripted<FIRST, SECOND>>(ENTROPY_DECAY, &cases)
}

// Goal: entropy decay lets the entropy reach the bound over the run, the initial entropy plus
// 2N K ε (max |ū⁰|)² (n + 1), and no more (the bounds of `super::entropy_decay`). Method: from
// data at 2 the scripted row rises by 36 spacings in step 1, all that either bound allows there,
// and to 54 above the start in step 2, where the bound per step would allow 72. It passes at 54
// and fails at 55, and the line names the bound over the run, with 4N = 128 the initial entropy
// and 2N K ε · 2² · 3 = 6912 ε its margin.
#[test]
fn the_entropy_may_reach_the_bound_over_the_run_and_not_pass_it() {
    assert_eq!(outcome::<36, 54>(2.0), Ok(()), "at the bound over the run");
    let failure = outcome::<36, 55>(2.0).expect_err("one spacing past the bound over the run");
    assert_eq!(failure.check, ENTROPY_DECAY, "it fails entropy decay itself: {failure}");
    let message = &failure.message;
    assert!(message.starts_with("level, N = 32, along x: after step 2 "), "the step: {message}");
    let margin = 6912.0 * f64::EPSILON;
    let bound = format!("exceeds the initial 1.28e2 by more than {margin:e}, 2N 9 ε");
    assert!(message.contains(&bound), "the line names {bound}: {message}");
}

// Goal: entropy decay lets a step raise the entropy by 4N K ε M², with M the max |ū| of the state
// it starts from, and no more (the bounds of `super::entropy_decay`). Method: from data at 4, whose
// entropy 16N leaves the bound over the run far above, step 1 falls to 2 in every cell and step 2
// rises from there. It passes at 36 spacings and fails at 37, and the line names the entropy before
// the step, 4N = 128, and 4N K ε · 2² = 4608 ε, its margin.
#[test]
fn the_entropy_may_reach_the_bound_per_step_and_not_pass_it() {
    assert_eq!(outcome::<0, 36>(4.0), Ok(()), "at the bound per step");
    let failure = outcome::<0, 37>(4.0).expect_err("one spacing past the bound per step");
    assert_eq!(failure.check, ENTROPY_DECAY, "it fails entropy decay itself: {failure}");
    let message = &failure.message;
    assert!(message.starts_with("level, N = 32, along x: after step 2 "), "the step: {message}");
    let margin = 4608.0 * f64::EPSILON;
    let bound = format!("exceeds 1.28e2, the entropy before the step, by more than {margin:e}, 4N");
    assert!(message.contains(&bound), "the line names {bound}: {message}");
    assert!(message.contains("with max |ū| = 2 before it"), "and the speed: {message}");
}
