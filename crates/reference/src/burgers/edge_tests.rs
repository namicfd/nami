//! The tests of `crate::burgers` at the edges of its checks: averages exactly at a threshold and
//! just past it, the first and last cells of a window, input that a check refuses, and what an
//! `ERROR` line says. `super::tests` runs the checks on whole schemes.
//!
//! Every threshold case perturbs the exact averages in one cell by a δ worked out by hand, so
//! that the check's distance is δ/N. The Riemann problems' averages, their ratios and N are
//! exact in binary, so the distances are too.

use base::index::CellCount;

use super::controls::{DonorCell, Godunov, NoOp, Row, Stepping};
use super::{
    BurgersCheck, BurgersFailure, Interval, Profile, RiemannProblem, RiemannSolver, Run, Sign,
    Window, cases, error_ceiling, error_ceiling_on_averages, evolve, exact_checks,
    finite_and_sized, l1_distance, l1_distance_over, riemann_verdict, run_exact_check,
    transonic_rarefaction_on_averages, window,
};
use crate::checks::plm::{Central, Rk3, method_of};
use crate::contract::{Boundary, Method, Properties, System};
use crate::thresholds::{
    BURGERS_ORDER_ONE_ERROR_COEFFICIENT, ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3,
    ERROR_CEILING_FACTOR, ERROR_RATIO_FIRST_ORDER,
};

/// The properties of a donor-cell Burgers row.
const DONOR_CELL: Properties = Properties {
    system: System::Burgers,
    formal_order: 1,
    monotone: true,
    tvd: true,
    well_balanced: false,
    method: Method::DonorCellForwardEuler,
    boundaries: &[Boundary::Periodic],
};

/// The first-order observed-order check.
const FIRST_ORDER: BurgersCheck =
    BurgersCheck::Order { formal_order: 1, method: Method::DonorCellForwardEuler };

/// The first-order error ceiling.
const FIRST_CEILING: BurgersCheck = BurgersCheck::ErrorCeiling {
    formal_order: 1,
    method: Method::DonorCellForwardEuler,
    solver: RiemannSolver::Exact,
};

/// A step past a threshold: small beside every δ here, and exact in binary with them.
const PAST: f64 = 1.0 / 1024.0;

/// The coarsest run of `problem`, on 32 cells.
fn coarsest(problem: RiemannProblem) -> Run {
    let run = Run::new(Profile::Riemann(problem), 32);
    assert_eq!(run.cells().value(), 32, "the coarsest run has 32 cells");
    run
}

/// The exact averages of `run` with `change` added to the one of cell `cell`.
fn perturbed(run: &Run, cell: u32, change: f64) -> Box<[f64]> {
    assert!(cell < run.cells().value(), "the cell is one of the run's");
    assert!(change.is_finite(), "the change {change} is finite");
    let mut averages = run.exact();
    averages[CellCount::new(cell).to_usize()] += change;
    averages
}

/// A row whose first step leaves NaN in every cell.
#[derive(Debug)]
struct NanRow {
    /// The cell averages.
    averages: Box<[f64]>,
}

impl Row for NanRow {
    fn start(averages: &[f64]) -> Self {
        assert!(!averages.is_empty(), "a row has cells");
        Self { averages: averages.into() }
    }

    fn averages(&self) -> &[f64] {
        &self.averages
    }

    fn step(&mut self, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert!(!self.averages.is_empty(), "the row keeps its cells");
        self.averages.fill(f64::NAN);
    }
}

/// A row on a smooth run that holds, from its start, the exact averages at the end time moved
/// toward 0 in cell 0: by 1 on 128 cells and by half the first-order ratio r on fewer, so that
/// its L1 errors on 64 and 128 cells are r/128 and 1/128, whose ratio is r. Both are exact: the
/// average of cell 0 lies in [1, 3/2], and what is left of it is below 1 and a multiple of 2⁻⁵³.
#[derive(Debug)]
struct OnTheRatioRow {
    /// The cell averages.
    averages: Box<[f64]>,
}

impl Row for OnTheRatioRow {
    fn start(averages: &[f64]) -> Self {
        let positive = averages.iter().all(|&average| average > 0.0);
        let sign = if positive { Sign::Positive } else { Sign::Negative };
        let cells = CellCount::from_usize(averages.len()).value();
        let size = if cells == 128 { 1.0 } else { 0.5 * ERROR_RATIO_FIRST_ORDER };
        let toward_zero = if positive { -size } else { size };
        let run = Run::new(Profile::Smooth(sign), cells);
        assert_eq!(run.profile(), Profile::Smooth(sign), "a run of that sign");
        assert_eq!(run.initial().averages(), averages, "the row starts a smooth run");
        Self { averages: perturbed(&run, 0, toward_zero) }
    }

    fn averages(&self) -> &[f64] {
        &self.averages
    }

    fn step(&mut self, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert!(!self.averages.is_empty(), "the row keeps its cells");
    }
}

// Goal: an `ERROR` line names its check and its run. Method: each check's name,
// each profile's label among the cases', in their order, and one run's whole description,
// written out.
#[test]
fn an_error_line_names_the_check_and_the_run() {
    let names = exact_checks(&DONOR_CELL, RiemannSolver::Exact).map(BurgersCheck::name);
    let expected =
        ["moved-correctly", "shock-position", "transonic-rarefaction", "order", "error-ceiling"];
    assert_eq!(names, expected, "the five checks, in the order they run");
    let labels: Vec<&str> = cases().iter().map(super::Case::label).collect();
    let profiles =
        ["smooth", "negated smooth", "Riemann problem 1", "Riemann problem 2", "Riemann problem 3"];
    assert_eq!(labels, profiles, "the five profiles");
    let run = Run::new(Profile::Smooth(Sign::Negative), 64);
    assert_eq!(run.cells().value(), 64, "a run on 64 cells");
    assert_eq!(run.describe(), "negated smooth, N = 64, t = 0.25, along x", "one run");
}

// Goal: the generic checks run each case to the runs' end time, ¼. Method: each case's.
#[test]
fn every_case_ends_at_a_quarter() {
    let cases = cases();
    assert_eq!(cases.len(), 5, "two smooth profiles and three Riemann problems");
    for case in &cases {
        assert_eq!(case.end_time().to_bits(), 0.25_f64.to_bits(), "{} ends", case.label());
    }
}

// Goal: only a smooth profile has an offset and a bump. Method: the five profiles.
#[test]
fn a_riemann_problem_has_no_offset_and_bump() {
    for problem in RiemannProblem::ALL {
        assert_eq!(Profile::Riemann(problem).offset_and_bump(), None, "{problem:?}");
    }
    assert_eq!(Profile::Smooth(Sign::Positive).offset_and_bump(), Some((1.0, 0.5)), "c and b");
    assert_eq!(Profile::Smooth(Sign::Negative).offset_and_bump(), Some((-1.0, -0.5)), "negated");
}

// Goal: 256 cells are only for the smooth profile. Method: a Riemann problem on 256.
#[test]
#[should_panic(expected = "the checks run Riemann(One) at N = 32, 64 or 128")]
fn a_riemann_run_on_256_cells_is_refused() {
    let run = Run::new(Profile::Riemann(RiemannProblem::One), 256);
    assert_eq!(run.cells().value(), 256, "not reached: the call above panics");
}

// Goal: the smooth profile runs only at the checks' resolutions. Method: 512 cells.
#[test]
#[should_panic(expected = "or 256 if smooth, not 512")]
fn a_smooth_run_on_512_cells_is_refused() {
    let run = Run::new(Profile::Smooth(Sign::Positive), 512);
    assert_eq!(run.cells().value(), 512, "not reached: the call above panics");
}

// Goal: a scheme that leaves NaN fails a check with an `ERROR` line, and does not panic in it.
// Method: a scheme whose first step fills its cells with NaN, against a check of the Riemann
// problems, the order and the error ceiling.
#[test]
fn a_scheme_that_leaves_nan_fails_each_kind_of_check() {
    let run = coarsest(RiemannProblem::One);
    let message = evolve::<Stepping<NanRow>>(&run).expect_err("NaN is not finite");
    assert!(message.contains("the average of cell 0 is NaN"), "the first NaN: {message}");
    for check in [BurgersCheck::MovedCorrectly, FIRST_ORDER, FIRST_CEILING] {
        let failure = run_exact_check::<Stepping<NanRow>>(check).expect_err("NaN fails it");
        assert_eq!(failure.check, check, "it fails as itself: {failure}");
        assert!(failure.message.contains("cell 0 is NaN"), "it says why: {failure}");
    }
}

// Goal: a check stops at its first failing run, and the runs come in their order: problem 1 and
// the positive profile first. Method: the no-op fails every run of each check, so the line names
// the first one.
#[test]
fn a_check_reports_its_first_failing_run() {
    let firsts = [
        (BurgersCheck::MovedCorrectly, "Riemann problem 1, N = 32, "),
        (FIRST_ORDER, "smooth: L1 errors "),
        (FIRST_CEILING, "smooth, N = 32, "),
    ];
    for (check, first) in firsts {
        let failure = run_exact_check::<NoOp>(check).expect_err("the no-op fails every run");
        assert!(failure.message.starts_with(first), "{failure} is of {first}");
    }
}

// Goal: averages of the wrong count or with a value that is not finite are refused, whichever
// cell holds it. Method: 31 averages for 32 cells, and NaN or ∞ in the first and the last cell.
#[test]
fn averages_of_the_wrong_count_or_not_finite_are_refused() {
    let cells = CellCount::new(32);
    let sound = [1.0; 32];
    assert_eq!(finite_and_sized(&sound, cells), Ok(()), "32 finite averages");
    let short = finite_and_sized(&sound[1..], cells);
    assert_eq!(short, Err("31 averages, not 32".to_owned()), "one is missing");
    for (cell, value, phrase) in [(0, f64::NAN, "0 is NaN"), (31, f64::INFINITY, "31 is inf")] {
        let mut averages = sound;
        averages[cell] = value;
        let refused = finite_and_sized(&averages, cells);
        assert_eq!(refused, Err(format!("the average of cell {phrase}")), "{value} is refused");
    }
}

// Goal: the L1 distance reads the first cell, also when it is the only one. Method: |3 − 1| on
// one cell, and (1 + 0 + 0 + 2)/4 on four.
#[test]
fn the_l1_distance_reads_every_cell() {
    let one = l1_distance(&[3.0], &[1.0]);
    assert_eq!(one.to_bits(), 2.0_f64.to_bits(), "one cell: {one}");
    let four = l1_distance(&[1.0, 5.0, 5.0, 3.0], &[2.0, 5.0, 5.0, 5.0]);
    assert_eq!(four.to_bits(), 0.75_f64.to_bits(), "four cells: {four}");
}

// Goal: a window's ends are cell edges from −1 to 2, both included, and its first cell is counted
// from the wrap. Method: on 32 cells, [−¼, ½) starts 8 cells before the wrap, at 24, and holds 24;
// a period from −1 and one up to 2 start at cell 0 and hold all 32.
#[test]
fn a_window_wraps_and_reaches_from_minus_one_to_two() {
    let windows = [(-0.25, 0.5, 24, 24), (-1.0, 0.0, 0, 32), (1.0, 2.0, 0, 32)];
    for (start, end, first, count) in windows {
        let found: Window = window(Interval { start, end }, 32);
        assert_eq!(found.first, first, "the first cell of [{start}, {end})");
        assert_eq!(found.count, count, "the cells of [{start}, {end})");
    }
}

// Goal: a window does not start before −1. Method: one cell before it.
#[test]
#[should_panic(expected = "x = -1.03125 is a cell edge")]
fn a_window_from_before_minus_one_is_refused() {
    let found = window(Interval { start: -1.03125, end: -1.0 }, 32);
    assert_eq!(found.count, 1, "not reached: the call above panics");
}

// Goal: a window does not end after 2. Method: one cell after it.
#[test]
#[should_panic(expected = "x = 2.03125 is a cell edge")]
fn a_window_to_after_two_is_refused() {
    let found = window(Interval { start: 2.0, end: 2.03125 }, 32);
    assert_eq!(found.count, 1, "not reached: the call above panics");
}

/// Asserts that `check` passes the exact averages of `run` with `limit` added in cell `cell`, and
/// fails with `limit` + [`PAST`], and returns that failure.
fn just_past(check: BurgersCheck, run: &Run, cell: u32, limit: f64) -> BurgersFailure {
    assert!(limit > PAST, "the step past the threshold is small beside δ = {limit}");
    let allowed = riemann_verdict(check, run, &perturbed(run, cell, limit));
    assert_eq!(allowed, Ok(()), "{check} includes its threshold");
    riemann_verdict(check, run, &perturbed(run, cell, limit + PAST)).expect_err("just past it")
}

// Goal: moved correctly allows a distance of just half the initial averages' and no more. Method:
// problem 1 starts ¾ from its solution: 1 over [0, ¼), a triangle of ⅛ over [¼, ½) and 1 over
// [½, 7/8). Half of it is ⅜, which is δ = 12 in one of 32 cells.
#[test]
fn moved_correctly_allows_just_half_the_initial_distance() {
    let run = coarsest(RiemannProblem::One);
    let failure = just_past(BurgersCheck::MovedCorrectly, &run, 0, 12.0);
    assert!(failure.message.contains("initial distance 7.500e-1"), "¾: {failure}");
}

// Goal: the shock position allows just half a cell. Method: problem 1's shock lies between 2 and
// 1 at 7/8, in cell 28 of 32. A δ there moves the mass by δ/N and the shock by δ/(2 − 1) cells,
// so δ = ½ is half a cell.
#[test]
fn the_shock_position_allows_just_half_a_cell() {
    let run = coarsest(RiemannProblem::One);
    let failure = just_past(BurgersCheck::ShockPosition, &run, 28, 0.5);
    assert!(failure.message.contains("position 0.875, more than 0.5"), "7/8: {failure}");
}

// Goal: the transonic check allows just a quarter of the unopened jump's distance, and that
// distance is the solution's. Method: at t = ¼ the fan is 4 (x − x₀). Problem 2's, over ±¼ from
// ½, lies ∫ (1 − 4|y|) dy = ¼ from its jump between −1 and 1, and a quarter of it is δ = 2 in one
// of 32 cells. Problem 3's, over [−¼, ½] from 0, lies ⅛ + ½ = ⅝ from its jump between −1 and 2,
// and a quarter of it is δ = 5. Each cell's average is the fan's value at its middle, and no cell
// holds the jump, so the sums over the cells are the integrals.
#[test]
fn the_transonic_check_allows_just_a_quarter_of_the_jump() {
    let problems =
        [(RiemannProblem::Two, 16, 2.0, "2.500e-1"), (RiemannProblem::Three, 0, 5.0, "6.250e-1")];
    for (problem, cell, limit, jump) in problems {
        let check = BurgersCheck::TransonicRarefaction;
        let failure = just_past(check, &coarsest(problem), cell, limit);
        let says = failure.message.ends_with(&format!("of the unopened jump's {jump}"));
        assert!(says, "the jump lies {jump} from the solution: {failure}");
    }
}

// Goal: the transonic check reads the fan and just two cells either side. Method: problem 2's fan
// covers cells 8 to 23 of 32, and problem 3's, over the wrap, 24 to 15. A change of 100 in the
// second cell outside the fan, on either side, fails the check, and in the third it does not.
#[test]
fn the_transonic_check_reads_two_cells_either_side() {
    let problems =
        [(RiemannProblem::Two, [6, 25], [5, 26]), (RiemannProblem::Three, [22, 17], [21, 18])];
    for (problem, read, unread) in problems {
        let run = coarsest(problem);
        for cell in read {
            let verdict = transonic_rarefaction_on_averages(&run, &perturbed(&run, cell, 100.0));
            assert!(verdict.is_err(), "{problem:?}: cell {cell} is in the window");
        }
        for cell in unread {
            let verdict = transonic_rarefaction_on_averages(&run, &perturbed(&run, cell, 100.0));
            assert_eq!(verdict, Ok(()), "{problem:?}: cell {cell} is outside the window");
        }
    }
}

// Goal: the observed order may be just the least one. Method: a scheme whose errors on 64 and 128
// cells stand in just the first-order ratio (`OnTheRatioRow`) passes, for both signs.
#[test]
fn an_error_ratio_at_its_threshold_passes_the_order() {
    let verdict = run_exact_check::<Stepping<OnTheRatioRow>>(FIRST_ORDER);
    assert_eq!(verdict, Ok(()), "the ratio is the threshold");
    let godunov = run_exact_check::<DonorCell<Godunov>>(FIRST_ORDER);
    assert_eq!(godunov, Ok(()), "a first-order scheme passes too");
}

// Goal: a ceiling is the row's coefficient times Δx for order 1 and Δx² for order 2, and a row
// without a coefficient has none. Method: N = 64, where Δx and Δx² are powers of two, so that the
// products are exact.
#[test]
fn an_error_ceiling_scales_with_the_order() {
    let solver = RiemannSolver::Exact;
    let ceiling = |formal_order: u8, method: Method| {
        error_ceiling(formal_order, method, solver, 64).map(f64::to_bits)
    };
    let first = ERROR_CEILING_FACTOR * BURGERS_ORDER_ONE_ERROR_COEFFICIENT / 64.0;
    let second = ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3 / 4096.0;
    let (donor_cell, plm) = (Method::DonorCellForwardEuler, method_of::<Central, Rk3>());
    assert_eq!(ceiling(1, donor_cell), Some(first.to_bits()), "order 1");
    assert_eq!(ceiling(2, plm), Some(second.to_bits()), "order 2");
    assert_eq!(ceiling(2, donor_cell), None, "donor cell has no second-order ceiling");
    assert_eq!(ceiling(3, plm), None, "no row is of order 3");
}

// Goal: an error of just the ceiling passes, and one past it fails. Method: the first-order
// ceiling is C/N with C the factor times the coefficient, so moving cell 0, whose average lies in
// [1, 3/2], down by C, about 1.13, is an error of just the ceiling, exact as the difference is.
#[test]
fn an_error_at_its_ceiling_passes() {
    let run = Run::new(Profile::Smooth(Sign::Positive), 32);
    let limit = ERROR_CEILING_FACTOR * BURGERS_ORDER_ONE_ERROR_COEFFICIENT;
    let verdict = |change: f64| {
        let averages = perturbed(&run, 0, change);
        error_ceiling_on_averages(&DONOR_CELL, RiemannSolver::Exact, &run, &averages)
    };
    assert_eq!(verdict(-limit), Ok(()), "the ceiling itself is allowed");
    let failure = verdict(-limit - PAST).expect_err("past the ceiling");
    assert!(failure.message.contains("above the ceiling"), "{failure}");
}

// Goal: the public error ceiling refuses what it has no ceiling for, and averages that are not
// finite, rather than passing them. Method: the exact averages, whose error is 0, at a resolution
// that order 1 does not run at and for a row without a ceiling; and one NaN.
#[test]
fn the_error_ceiling_refuses_what_it_cannot_judge() {
    let finest = Run::new(Profile::Smooth(Sign::Positive), 256);
    let shared = Run::new(Profile::Smooth(Sign::Positive), 64);
    let second = Properties { formal_order: 2, ..DONOR_CELL };
    let refusals = [
        (DONOR_CELL, finest, finest.exact(), "no ceiling of formal order 1 at N = 256"),
        (second, shared, shared.exact(), "no error ceiling for formal order 2 with "),
        (DONOR_CELL, shared, perturbed_to_nan(&shared), "the average of cell 0 is NaN"),
    ];
    for (properties, run, averages, phrase) in refusals {
        let verdict = error_ceiling_on_averages(&properties, RiemannSolver::Exact, &run, &averages);
        let failure = verdict.expect_err("it cannot be judged");
        assert!(failure.message.contains(phrase), "{failure} says: {phrase}");
    }
}

/// The exact averages of `run` with NaN in cell 0.
fn perturbed_to_nan(run: &Run) -> Box<[f64]> {
    let mut averages = run.exact();
    assert!(averages.iter().all(|average| average.is_finite()), "the exact averages are finite");
    averages[0] = f64::NAN;
    averages
}

// Goal: an L1 error over a window counts the window's cells and no other, so that the wave on a
// slope can leave out the cells near its boundaries (the M3 plan, Problems). Method: eight
// cells that all differ, by distinct powers of two, over the middle half and over a window
// that wraps: (4 + 8 + 16 + 32)/8 and (128 + 1)/8.
#[test]
fn a_windowed_l1_distance_counts_the_windows_cells_alone() {
    let averages = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0];
    let exact = [0.0; 8];
    let middle = l1_distance_over(&averages, &exact, Window { first: 2, count: 4 });
    assert_eq!(middle.to_bits(), 7.5_f64.to_bits(), "the middle half: {middle}");
    let wrapped = l1_distance_over(&exact, &averages, Window { first: 7, count: 2 });
    assert_eq!(wrapped.to_bits(), 16.125_f64.to_bits(), "the window wraps: {wrapped}");
}
