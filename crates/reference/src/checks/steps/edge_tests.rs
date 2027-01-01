//! The tests of `super` at its edges: the most steps of a drive, a step exactly at the tolerance
//! of the step rule and just past it, and the shared run that the step rule judges.
//! `crate::checks::tests` runs the checks on whole schemes.

use base::index::CellCount;

use super::{Course, STEP_LIMIT, Stride, drive, step_rule, stride_verdict};
use crate::checks::contracts::{Contract, Stepped};
use crate::checks::godunov::{Godunov, Sound};
use crate::checks::schemes::cells_along;
use crate::checks::{Case, Check, Failure, Shared, run};
use crate::contract::{Axis, BurgersProblem, BurgersScheme, Courant, Initial};
use crate::thresholds::BURGERS_COURANT_NUMBER;

/// The end time of the runs.
const END_TIME: f64 = 0.25;

/// A scheme that keeps its averages and steps by 2⁻²¹, so that `STEP_LIMIT` = 2²⁰ steps reach ½.
/// After `MOVING` steps its clock stands still.
#[derive(Debug)]
struct Creeps<const MOVING: u32> {
    /// The averages.
    averages: Box<[f64]>,
    /// The axis the row lies along.
    axis: Axis,
    /// The steps taken.
    steps: u32,
}

impl<const MOVING: u32> BurgersScheme for Creeps<MOVING> {
    fn new(problem: &BurgersProblem<'_>) -> Self {
        let averages: Box<[f64]> = problem.initial().averages().into();
        assert!(!averages.is_empty(), "a row has at least one cell");
        assert!(MOVING <= STEP_LIMIT, "the clock moves for at most STEP_LIMIT steps");
        Self { averages, axis: problem.axis(), steps: 0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time(), "a step is taken toward a later time");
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
        let moved = if self.steps < MOVING { self.steps } else { MOVING };
        f64::from(moved) / f64::from(2 * STEP_LIMIT)
    }

    fn wave_speed_max(&self) -> f64 {
        1.0
    }
}

/// The third step of a run, from 0 to 1, where the rule's step is ½.
const THIRD: Stride = Stride {
    speed: 1.0,
    speed_slack: 0.0,
    full: 0.5,
    full_slack: 0.0,
    start: 0.0,
    end: 1.0,
    bound: 1.0,
    steps: 3,
    driven: 3,
};

/// The verdict of the step rule on `stride` toward `end_time`, with `s` for the speed.
fn verdict(stride: Stride, end_time: f64) -> Result<(), String> {
    assert_eq!(stride.steps, stride.driven, "the scheme counts its steps");
    assert!(end_time > 0.0, "a run ends after time 0");
    stride_verdict(stride, end_time, "s")
}

/// The steps that [`drive`] takes of [`Creeps`] on one cell toward t = 1, which it never reaches.
fn steps_driven<const MOVING: u32>() -> u32 {
    let initial = Initial::new([1.0].into());
    let problem = BurgersProblem::new(Axis::AlongX, Courant(BURGERS_COURANT_NUMBER), &initial);
    let mut scheme = <Stepped<Creeps<MOVING>> as Contract>::start(&problem);
    let check = Check::StepRule;
    let course = Course { time: 1.0, steps_most: STEP_LIMIT, check, context: "creep" };
    let mut seen = 0_u32;
    let outcome = drive(&mut scheme, course, |stride, _| {
        seen += 1;
        assert_eq!(stride.driven, seen, "the body sees every step");
        Ok(())
    });
    assert_eq!(outcome, Ok(()), "a drive that stops early is no failure of its own");
    assert_eq!(scheme.steps(), seen, "the steps counted");
    seen
}

// Goal: a drive whose end is further takes STEP_LIMIT steps, and not one fewer (`super::drive`).
// Method: a clock that moves in every step and is at ½ after that many.
#[test]
fn a_drive_takes_the_step_limit() {
    assert_eq!(steps_driven::<STEP_LIMIT>(), STEP_LIMIT, "the steps driven");
}

// Goal: a drive ends at the first step that does not advance the time (`super::drive`). Method: a
// clock that stands still from the sixth step on.
#[test]
fn a_drive_ends_at_a_step_that_stands_still() {
    assert_eq!(steps_driven::<5>(), 6, "the steps driven");
}

// Goal: every step moves the time forward, and none past the end. Method: a step of no length, one
// backward and one past the end each fail with their times, however wide the tolerance is.
#[test]
fn a_step_goes_forward_and_not_past_the_end() {
    let line =
        |start: &str, end: &str| Err(format!("step 3 goes from t = {start} to {end}, toward 1"));
    assert_eq!(
        verdict(Stride { full_slack: 4.0, start: 0.5, end: 0.5, ..THIRD }, 1.0),
        line("0.5", "0.5"),
        "no length"
    );
    assert_eq!(
        verdict(Stride { full_slack: 4.0, start: 0.5, end: 0.25, ..THIRD }, 1.0),
        line("0.5", "0.25"),
        "backward"
    );
    assert_eq!(
        verdict(Stride { full_slack: 4.0, start: 0.5, end: 1.5, ..THIRD }, 1.0),
        line("0.5", "1.5"),
        "past the end"
    );
    assert_eq!(verdict(Stride { start: 0.5, ..THIRD }, 1.0), Ok(()), "to the end");
}

// Goal: a step may be longer than τ by 4ε (τ + t) and the slack of its speed, and no more, whether
// it is the last or not (`super::step_rule`). Method: a step from 0 to 1 with τ = ½, where the
// first term is 6ε. A slack of ½ − 6ε makes the tolerance ½ and the step just long enough; a slack
// of ½ − 7ε leaves it ε too long. All of it is exact.
#[test]
fn a_step_may_reach_the_tolerance_and_not_pass_it() {
    let slack = |spacings: f64| 0.5 - spacings * f64::EPSILON;
    for end_time in [1.0, 2.0] {
        let reached = verdict(Stride { full_slack: slack(6.0), ..THIRD }, end_time);
        assert_eq!(reached, Ok(()), "at the tolerance, toward {end_time}");
    }
    let within = slack(1.0);
    let past = Stride { full_slack: slack(7.0), ..THIRD };
    let step = format!("step 3 is 1e0 long, where ν Δx / s = 5e-1 (within {within:e})");
    assert_eq!(verdict(past, 2.0), Err(step), "a step on the way");
    let last = format!(
        "the last step 3 is 1e0 long, where ν Δx / s = 5e-1 (within {within:e}, or shorter)"
    );
    assert_eq!(verdict(past, 1.0), Err(last), "the last step");
}

// Goal: a state at rest has no full step, so that only the last step may start from one. Method: τ
// infinite, which makes the tolerance infinite too, for a last step and for one on the way.
#[test]
fn only_the_last_step_may_start_from_rest() {
    let rest = Stride { full: f64::INFINITY, ..THIRD };
    assert_eq!(verdict(rest, 1.0), Ok(()), "the last step");
    let message = verdict(rest, 2.0).expect_err("no step on the way is infinite");
    assert!(message.starts_with("step 3 is 1e0 long, where ν Δx / s = inf"), "{message}");
}

// Goal: the step rule judges the steps of the run that the report shares, and fails one that stops
// before the end though each of its steps keeps the rule (`super::step_rule`). Method: Godunov's
// method on a uniform state passes; then the last step is taken off the shared run at N = 32.
#[test]
fn a_shared_run_that_stops_early_fails_the_step_rule() {
    type Scheme = Stepped<Godunov<Sound>>;
    let uniform = |cells: u32| Initial::new((0..cells).map(|_cell| 1.0).collect());
    let cases = [Case::new("uniform", END_TIME, [32, 64].map(uniform).into())];
    let mut shared = Shared::new(&cases, 1);
    for (place, initial) in shared.runs.iter_mut().zip(cases[0].initials()) {
        let problem = <Scheme as Contract>::problems(initial)[0];
        let ended = run::<Scheme>(&problem, END_TIME, Check::Finite, "uniform");
        *place = Some(ended.expect("Godunov's method stays finite"));
    }
    assert_eq!(step_rule::<Scheme>(&cases, &mut shared), Ok(()), "the whole runs");
    let ended = shared.runs[0].as_mut().expect("the run at N = 32 is kept");
    let strides = &ended.strides[..ended.strides.len() - 1];
    let reached = strides.last().expect("the run takes more than one step").end;
    ended.strides = strides.into();
    let line = format!("the run stops at t = {reached}, not at the end time {END_TIME}");
    let message = format!("uniform, N = 32, along x: {line}");
    let expected = Failure { check: Check::StepRule, message };
    assert_eq!(step_rule::<Scheme>(&cases, &mut shared), Err(expected), "a step short");
}
