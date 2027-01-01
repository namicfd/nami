//! The tests of `super` at its edges: the problems' data typed out again, the window round a shock
//! and the L1 distance worked out by hand, averages exactly at a threshold and just past it, and
//! runs that break off. `super::tests` runs the checks on whole schemes.

use base::index::CellCount;

use super::exact::{Riemann, Solution, State};
use super::smooth::SmoothWave;
use super::{
    Flow, ISOLATED_SHOCKS, RESOLUTIONS, RiemannProblem, RiemannSolver, Run,
    SHALLOW_WATER_MOVED_CORRECTLY_RATIO, SHALLOW_WATER_SHOCK_POSITION_TOLERANCE, ShallowWaterCheck,
    ShallowWaterFailure, ShockWindow, cases, component, exact_checks, finite_and_sized,
    l1_distance, moved_correctly_on_averages, run_exact_check, shock_errors, shock_position,
};
use crate::checks::hydrostatic::{HydrostaticRusanov, NegativeDepth};
use crate::contract::{Boundary, Method, Properties, ShallowWaterVariable, System};

/// The rows of four variables as slices.
fn slices(rows: &[Box<[f64]>; 4]) -> [&[f64]; 4] {
    rows.each_ref().map(|row| &**row)
}

/// Water of the depth and the velocity given, its normal component first.
fn water(depth: f64, velocity: [f64; 2]) -> State {
    assert!(depth > 0.0, "every problem has water on both sides");
    let slow = velocity.iter().all(|part| part.abs() <= 5.0);
    assert!(slow, "the fastest water of the plan's problems has |u| = 5");
    State { depth, velocity }
}

// Goal: the problems are those of the M3 plan (The references), with the names that an `ERROR`
// line gives them. Method: the states, x₀ and the end times are typed again from the plan's table,
// which names the problems.
#[test]
fn the_problems_are_those_of_the_plan() {
    let (deep, shallow) = (water(1.0, [0.0, 0.0]), water(0.7, [0.0, 0.0]));
    let expected = [
        ("dam break", 0.1_f64, deep, shallow, 0.5),
        ("near-dry bore", 0.08, water(0.001, [0.0, 0.0]), deep, 0.6),
        ("two shocks", 0.1, water(1.0, [3.0, 0.0]), water(0.5, [0.0, 0.0]), 0.4),
        ("two rarefactions", 0.05, water(1.0, [-5.0, 0.0]), water(1.0, [5.0, 0.0]), 0.5),
        ("sheared dam break", 0.1, water(1.0, [0.0, 0.5]), water(0.7, [0.0, -0.25]), 0.5),
    ];
    assert_eq!(RiemannProblem::ALL.len(), expected.len(), "every problem is in the table");
    for (problem, (label, end_time, left, right, origin)) in
        RiemannProblem::ALL.into_iter().zip(expected)
    {
        assert_eq!(problem.label(), label, "the name of {problem:?}");
        assert_eq!(problem.end_time().to_bits(), end_time.to_bits(), "the end of {label}");
        assert_eq!(problem.riemann(), Riemann { left, right, origin }, "the states of {label}");
        let run = Run::new(problem, 32);
        assert_eq!(run.end_time().to_bits(), end_time.to_bits(), "the end of a run of {label}");
    }
}

// Goal: the cases of the generic checks are the problems and the periodic dam break, each to its
// end time at N = 32, 64 and 128 (`super::cases`). Method: their labels, end times and cells, in
// order: the plan's times, and for the periodic one that of the sheared dam break, whose states it
// has.
#[test]
fn the_cases_are_the_problems_and_the_periodic_dam_break() {
    let found: Vec<(&str, u64)> =
        cases().iter().map(|case| (case.label(), case.end_time().to_bits())).collect();
    let expected = [
        ("dam break", 0.1_f64),
        ("near-dry bore", 0.08),
        ("two shocks", 0.1),
        ("two rarefactions", 0.05),
        ("sheared dam break", 0.1),
        ("periodic dam break", 0.1),
    ];
    assert_eq!(found, expected.map(|(label, time)| (label, time.to_bits())), "label and end time");
    for case in &cases() {
        let cells: Vec<u32> = case.initials().iter().map(|own| own.cells().value()).collect();
        assert_eq!(cells, [32, 64, 128], "the grids of the {}", case.label());
    }
}

// Goal: the outflow runs are the dam break and then its mirror image, each to t = ¼, under the
// names that their `ERROR` lines give. Method: their descriptions on 32 cells, and the depths: the
// mirror image has the shallow water on the left.
#[test]
fn the_outflow_runs_are_the_dam_break_and_its_mirror_image() {
    let runs = Flow::past_the_ends();
    let described = runs.map(|flow| flow.describe(CellCount::new(32)));
    let expected =
        ["dam break, N = 32, t = 0.25, along x", "mirrored dam break, N = 32, t = 0.25, along x"];
    assert_eq!(described, expected, "the runs in order");
    let depths = runs.map(|flow| [flow.riemann.left.depth, flow.riemann.right.depth]);
    let bits = |pairs: [[f64; 2]; 2]| pairs.map(|pair| pair.map(f64::to_bits));
    assert_eq!(bits(depths), bits([[1.0, 0.7], [0.7, 1.0]]), "h on each side");
}

// Goal: a row's checks against the exact solution run in the order of the module's doc: moved
// correctly, the shock position, outflow (`super::exact_checks`). Method: the list, typed out.
#[test]
fn the_exact_checks_run_in_their_order() {
    let row = Properties {
        system: System::ShallowWater,
        formal_order: 1,
        monotone: false,
        tvd: false,
        well_balanced: true,
        method: Method::DonorCellForwardEuler,
        boundaries: &[Boundary::Outflow],
    };
    let expected = [
        ShallowWaterCheck::MovedCorrectly,
        ShallowWaterCheck::ShockPosition,
        ShallowWaterCheck::Outflow,
    ];
    assert_eq!(exact_checks(&row), expected, "the checks in order");
}

// Goal: each check has the name that an `ERROR` line gives it, and the smooth checks alone read a
// smooth wave (`ShallowWaterCheck::name`, `ShallowWaterCheck::wave`). Method: one check of each
// kind, against the module's list, and the whole line of a failure.
#[test]
fn a_check_has_its_name_and_its_wave() {
    let (wave, formal_order) = (SmoothWave::Shear, 1);
    let method = Method::DonorCellForwardEuler;
    let order = ShallowWaterCheck::Order { wave, formal_order, method };
    let solver = RiemannSolver::Hlle;
    let ceiling = ShallowWaterCheck::ErrorCeiling { wave, formal_order, method, solver };
    for (check, name, read) in [
        (ShallowWaterCheck::MovedCorrectly, "moved-correctly", None),
        (ShallowWaterCheck::ShockPosition, "shock-position", None),
        (ShallowWaterCheck::Outflow, "outflow", None),
        (order, "order", Some(wave)),
        (ceiling, "error-ceiling", Some(wave)),
    ] {
        assert_eq!(check.name(), name, "the name of {check:?}");
        assert_eq!(check.wave(), read, "the wave of {check:?}");
        let failure = ShallowWaterFailure { check, message: "seen".into() };
        assert_eq!(failure.to_string(), format!("ERROR {name}: seen"), "its line");
    }
}

// Goal: a run that leaves an inadmissible state ends each check with its failure, not with a panic
// (`super::run_exact_check`, Errors). Method: the control whose first cell has a negative depth
// after its first step; the message names the cell.
#[test]
fn a_run_that_breaks_off_is_a_failure_of_its_check() {
    for check in [
        ShallowWaterCheck::MovedCorrectly,
        ShallowWaterCheck::ShockPosition,
        ShallowWaterCheck::Outflow,
    ] {
        let failure = run_exact_check::<HydrostaticRusanov<NegativeDepth>>(check)
            .expect_err("a negative depth is not admissible");
        assert_eq!(failure.check, check, "it fails as the check that ran");
        let found = failure.message.contains("the depth of cell 0 is -");
        assert!(found, "the message names the cell: {failure}");
    }
}

// Goal: the L1 distance is Σ |ūᵢ − v̄ᵢ| / N over all four variables. Method: N = 2, with h = (1, 2)
// against (3, 5/2), b = (0, 1) against (4, 1) and equal momenta: (2 + ½ + 4) / 2 = 13/4.
#[test]
fn the_l1_distance_sums_the_variables_over_the_cells() {
    let momentum = [5.0, -7.0];
    let left = [&[1.0, 2.0], &momentum, &momentum, &[0.0, 1.0]].map(|row| &row[..]);
    let right = [&[3.0, 2.5], &momentum, &momentum, &[4.0, 1.0]].map(|row| &row[..]);
    for distance in [l1_distance(left, right), l1_distance(right, left)] {
        assert_eq!(distance.to_bits(), 3.25_f64.to_bits(), "13/4, not {distance}");
    }
}

// Goal: an L1 distance reads the same cells on both sides, in every variable. Method: one row of
// four is a cell short; the assertion fires.
#[test]
#[should_panic(expected = "the averages must be on the same cells")]
fn an_l1_distance_of_different_cells_is_refused() {
    let (whole, short): (&[f64], &[f64]) = (&[1.0, 2.0], &[1.0]);
    let distance = l1_distance([whole; 4], [whole, whole, whole, short]);
    assert!(distance >= 0.0, "unreachable: the rows must be refused");
}

// Goal: averages that are missing or not finite are named by variable and cell. Method: N = 2 and
// rows of ones, with a bed a cell short, with a cell too many, and with one height not finite in
// the first or the last cell.
#[test]
fn a_missing_or_infinite_average_is_named() {
    let judge = |bed: &[f64]| {
        let ones: &[f64] = &[1.0; 2];
        finite_and_sized([ones, ones, ones, bed], CellCount::new(2))
    };
    assert_eq!(judge(&[1.0, 2.0]), Ok(()), "finite averages of the right count");
    let refused = |message: &str| Err(message.to_owned());
    assert_eq!(judge(&[1.0]), refused("1 averages of the bed, not 2"), "a cell short");
    assert_eq!(judge(&[1.0; 3]), refused("3 averages of the bed, not 2"), "a cell too many");
    assert_eq!(judge(&[f64::NAN, 1.0]), refused("the bed of cell 0 is NaN"), "the first cell");
    assert_eq!(judge(&[1.0, f64::INFINITY]), refused("the bed of cell 1 is inf"), "the last cell");
}

// Goal: averages whose distance to the exact ones is exactly the ratio's share of the initial
// distance pass, and the next number above fails (`Flow::near_exact`). Method: the dam break at N =
// 32, where hv is 0: the exact averages but for hv = ½ D N in the first cell, with D the initial
// distance, lie at the distance ½ D, with no rounding, since ½ and N are powers of two.
#[test]
fn a_distance_exactly_at_the_ratio_passes() {
    let (flow, cells) = (RiemannProblem::DamBreak.flow(), CellCount::new(32));
    let exact = flow.exact(cells);
    let [none, start] = flow.distances(cells, slices(&exact));
    assert_eq!(none.to_bits(), 0.0_f64.to_bits(), "the exact averages lie at 0, not {none}");
    let judge = |transverse: f64| {
        let mut moved = exact.clone();
        let [_, _, along_y, _] = &mut moved;
        assert!(along_y.iter().all(|average| *average == 0.0), "the dam break has no hv");
        along_y[0] = transverse;
        let [distance, _] = flow.distances(cells, slices(&moved));
        (distance, flow.near_exact(cells, slices(&moved), SHALLOW_WATER_MOVED_CORRECTLY_RATIO))
    };
    let most = SHALLOW_WATER_MOVED_CORRECTLY_RATIO * start;
    let (distance, outcome) = judge(32.0 * most);
    assert_eq!(distance.to_bits(), most.to_bits(), "{distance} is half of {start}");
    assert_eq!(outcome, Ok(()), "exactly at the ratio");
    let (above, refused) = judge((32.0 * most).next_up());
    assert!(above > most, "{above} is above {most}");
    let message = refused.expect_err("just above the ratio");
    assert!(message.starts_with("L1 distance "), "it says what it saw: {message}");
    let run = Run::new(RiemannProblem::DamBreak, 32);
    assert_eq!(moved_correctly_on_averages(run, slices(&exact)), Ok(()), "the public check");
    let initial = run.initial();
    let still = ShallowWaterVariable::ALL.map(|variable| initial.averages(variable));
    let failure = moved_correctly_on_averages(run, still).expect_err("the data did not move");
    assert_eq!(failure.check, ShallowWaterCheck::MovedCorrectly, "it fails as itself: {failure}");
}

// Goal: the window round a shock starts and ends at the 32nds nearest to the middle between the
// contact and the shock and the middle between the shock and x = 1 (`ShockWindow`). Method: the
// published star velocities and shock speeds (arXiv:2005.04898, Tables 10 and 11), 0.5121 and
// 3.0177 for the dam break and 2.4959 and 4.3667 for the two shocks, put the contact at 0.55121 and
// 0.64959 and the shock at 0.80177 and 0.83667 at t = 0.1. So the middles are 21.65 and 28.83
// 32nds, and 23.78 and 29.39: 22 and 29, and 24 and 29. Each edge lies within half a 32nd of its
// middle, and the states are those on both sides.
#[test]
fn the_window_round_a_shock_has_the_nearest_edges() {
    for (problem, edges) in ISOLATED_SHOCKS.into_iter().zip([(22, 29), (24, 29)]) {
        let ShockWindow { first, last, shock, behind, ahead } = ShockWindow::new(problem);
        assert_eq!((first, last), edges, "{problem:?}: the window in 32nds");
        let solution = Solution::new(problem.riemann());
        let [_, _, contact, _, exact] = solution.places(problem.end_time());
        assert_eq!(shock.to_bits(), exact.to_bits(), "{problem:?}: the shock");
        for (edge, middle) in [(first, 16.0 * (contact + shock)), (last, 16.0 * (shock + 1.0))] {
            let away = (f64::from(edge) - middle).abs();
            assert!(away < 0.5, "{problem:?}: the edge {edge} is {away} from {middle}");
        }
        assert_eq!(behind, solution.stars()[1], "{problem:?}: the star state");
        assert_eq!(ahead, problem.riemann().right, "{problem:?}: the state ahead");
    }
}

/// The averages of `problem` that hold in the first cell of the shock's window, for each of h and
/// hu, N times the integral that puts the shock `shifts` cells from its place, and 0 elsewhere.
fn integrals_shifted_by(problem: RiemannProblem, shifts: [f64; 2], cells: u32) -> [Box<[f64]>; 4] {
    assert!(cells.is_multiple_of(32), "a 32nd is a cell edge");
    assert!(shifts.iter().all(|shift| shift.abs() <= 1.0), "a shift is at most a cell");
    let window = ShockWindow::new(problem);
    let (behind, ahead) = (window.behind.conserved(), window.ahead.conserved());
    let (from, until) = (f64::from(window.first) / 32.0, f64::from(window.last) / 32.0);
    let [mass, normal] = shifts;
    let first = CellCount::new(window.first * cells.div_euclid(32)).to_usize();
    ShallowWaterVariable::ALL.map(|variable| {
        let shift = match variable {
            ShallowWaterVariable::Depth => mass,
            ShallowWaterVariable::MomentumX => normal,
            ShallowWaterVariable::MomentumY | ShallowWaterVariable::Bed => 0.0,
        };
        let (high, low) = (component(behind, variable), component(ahead, variable));
        let exact = high * (window.shock - from) + low * (until - window.shock);
        let mut row = vec![0.0; CellCount::new(cells).to_usize()].into_boxed_slice();
        row[first] = f64::from(cells) * (exact + shift * (high - low) / f64::from(cells));
        row
    })
}

// Goal: an integral larger by D puts the shock D/(U_b − U_a) further right, in cells, for h and
// then hu (`super::shock_errors`). Method: integrals that put it ¼ and −½ of a cell away, at every
// N of the runs and at 1024, where a 32nd is 32 cells, to 2¹⁶ ε = 2⁻³⁶: the integrals, below 1,
// round by less than 2⁻⁵⁰, which N / (U_b − U_a) ≤ 1024 / 0.14 < 2¹³ raises to 2⁻³⁷.
#[test]
fn the_shock_errors_are_the_shifts_of_the_integrals() {
    let shifts = [0.25, -0.5];
    for problem in ISOLATED_SHOCKS {
        for cells in RESOLUTIONS.into_iter().chain([1024]) {
            let rows = integrals_shifted_by(problem, shifts, cells);
            let errors = shock_errors(problem, slices(&rows));
            for (error, shift) in errors.into_iter().zip(shifts) {
                let off = (error - shift).abs();
                let near = off <= 65_536.0 * f64::EPSILON;
                assert!(near, "{problem:?}, N = {cells}: {error} cells, not {shift}");
            }
        }
    }
}

// Goal: each of the two integrals has to place the shock within the tolerance, to either side.
// Method: shifts of half a cell pass, and one of a whole cell in either one fails, as do both.
#[test]
fn each_integral_alone_can_misplace_the_shock() {
    let problem = RiemannProblem::DamBreak;
    let judge = |shifts: [f64; 2]| {
        shock_position(problem, slices(&integrals_shifted_by(problem, shifts, 32)))
    };
    assert_eq!(judge([0.5, -0.5]), Ok(()), "half a cell");
    for far in [1.0, -1.0] {
        for shifts in [[far, 0.0], [0.0, far], [far; 2]] {
            let message = judge(shifts).expect_err("a whole cell is too far");
            assert!(message.contains("places the shock"), "{shifts:?}: {message}");
        }
    }
}

// Goal: a shock placed exactly at the tolerance passes, to either side, and one just past it fails.
// Method: on 3552 = 111 · 32 cells the integral of hu that puts the dam break's shock ¾ of a cell
// away gives exactly ±¾, by a rounding that the test asserts, and 2¹² ε of it more fails. On the
// cells of the runs the numbers next to such an integral round past ¾ or short of it.
#[test]
fn a_shock_exactly_at_the_tolerance_passes() {
    let problem = RiemannProblem::DamBreak;
    let judge = |shift: f64| {
        let rows = integrals_shifted_by(problem, [0.0, shift], 3552);
        let [_, momentum] = shock_errors(problem, slices(&rows));
        (momentum, shock_position(problem, slices(&rows)))
    };
    for side in [1.0, -1.0] {
        let most = side * SHALLOW_WATER_SHOCK_POSITION_TOLERANCE;
        let (error, outcome) = judge(most);
        assert_eq!(error.to_bits(), most.to_bits(), "hu puts it {error} cells away");
        assert_eq!(outcome, Ok(()), "exactly at the tolerance");
        let (above, refused) = judge(most * (1.0 + 4096.0 * f64::EPSILON));
        assert!(above.abs() > SHALLOW_WATER_SHOCK_POSITION_TOLERANCE, "{above} is past {most}");
        assert!(refused.is_err(), "just past the tolerance");
    }
}
