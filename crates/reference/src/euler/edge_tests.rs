//! The tests of `super` at its edges: the problems' data typed out again, the window round
//! a shock and the L1 distance worked out by hand, averages exactly at a threshold and just past
//! it, and runs that break off. `super::tests` runs the checks on whole schemes.

use base::index::CellCount;

use super::exact::{Riemann, Solution, State};
use super::{
    EULER_MOVED_CORRECTLY_RATIO, EULER_SHOCK_POSITION_TOLERANCE, EulerCheck, EulerFailure, Flow,
    ISOLATED_SHOCKS, RESOLUTIONS, RiemannProblem, RiemannSolver, Run, ShockWindow, cases,
    component, finite_and_sized, l1_distance, moved_correctly_on_averages, run_exact_check,
    shock_errors, shock_position,
};
use crate::checks::rusanov::{NegativePressure, Rusanov};
use crate::contract::{EulerVariable, Method};
use crate::euler::smooth::SmoothWave;

/// The rows of five variables as slices.
fn slices(rows: &[Box<[f64]>; 5]) -> [&[f64]; 5] {
    rows.each_ref().map(|row| &**row)
}

/// A gas with the density, the velocity and the pressure given.
fn gas(density: f64, velocity: [f64; 3], pressure: f64) -> State {
    State { density, velocity, pressure }
}

// Goal: the problems are those of the M2 plan (The references), with the names that an `ERROR`
// line gives them. Method: ρ, u, p, x₀ and the end times are typed again from the plan's table. The
// names, and v and w of sheared Sod, for which the plan gives no values, are as the module has
// them.
#[test]
fn the_problems_are_those_of_the_plan() {
    let still = [0.0; 3];
    let normal = |speed: f64| [speed, 0.0, 0.0];
    let (dense, thin) = (gas(1.0, still, 1.0), gas(0.125, still, 0.1));
    let expected = [
        ("Toro 1", 0.25_f64, dense, thin, 0.5),
        ("Toro 2", 0.15, gas(1.0, normal(-2.0), 0.4), gas(1.0, normal(2.0), 0.4), 0.5),
        ("Toro 3", 0.012, gas(1.0, still, 1000.0), gas(1.0, still, 0.01), 0.5),
        ("Toro 4", 0.035, gas(1.0, still, 0.01), gas(1.0, still, 100.0), 0.5),
        (
            "Toro 5",
            0.035,
            gas(5.999_24, normal(19.5975), 460.894),
            gas(5.992_42, normal(-6.196_33), 46.0950),
            0.5,
        ),
        ("sonic Sod", 0.2, gas(1.0, normal(0.75), 1.0), thin, 0.3),
        (
            "sheared Sod",
            0.25,
            gas(1.0, [0.0, 0.5, -0.25], 1.0),
            gas(0.125, [0.0, 0.25, 0.5], 0.1),
            0.5,
        ),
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

// Goal: the cases of the generic checks are the problems and periodic Sod, each to its end time
// (`super::cases`). Method: their labels and end times, in order: the plan's end times,
// and t = ¼ for periodic Sod, as the doc of `super::cases` says.
#[test]
fn the_cases_are_the_problems_and_periodic_sod() {
    let found: Vec<(&str, u64)> =
        cases().iter().map(|case| (case.label(), case.end_time().to_bits())).collect();
    let expected = [
        ("Toro 1", 0.25_f64),
        ("Toro 2", 0.15),
        ("Toro 3", 0.012),
        ("Toro 4", 0.035),
        ("Toro 5", 0.035),
        ("sonic Sod", 0.2),
        ("sheared Sod", 0.25),
        ("periodic Sod", 0.25),
    ];
    assert_eq!(found, expected.map(|(label, time)| (label, time.to_bits())), "label and end time");
}

// Goal: the outflow runs are Sod's problem and then its mirror image, each to t = ½, under the
// names that their `ERROR` lines give. Method: their descriptions on 32 cells, and the states: the
// mirror image has the thin gas on the left.
#[test]
fn the_outflow_runs_are_sod_and_its_mirror_image() {
    let runs = Flow::past_the_ends();
    let described = runs.map(|flow| flow.describe(CellCount::new(32)));
    let expected = ["Sod, N = 32, t = 0.5, along x", "mirrored Sod, N = 32, t = 0.5, along x"];
    assert_eq!(described, expected, "the runs in order");
    let densities = runs.map(|flow| [flow.riemann.left.density, flow.riemann.right.density]);
    let bits = |pairs: [[f64; 2]; 2]| pairs.map(|pair| pair.map(f64::to_bits));
    assert_eq!(bits(densities), bits([[1.0, 0.125], [0.125, 1.0]]), "ρ on each side");
}

// Goal: each check has the name that an `ERROR` line gives it, and the smooth checks alone read a
// smooth wave (`EulerCheck::name`, `EulerCheck::wave`). Method: one check of each kind, against the
// module's list, and the whole line of a failure.
#[test]
fn a_check_has_its_name_and_its_wave() {
    let (wave, formal_order) = (SmoothWave::Shear, 1);
    let method = Method::DonorCellForwardEuler;
    let order = EulerCheck::Order { wave, formal_order, method };
    let solver = RiemannSolver::Hlle;
    let ceiling = EulerCheck::ErrorCeiling { wave, formal_order, method, solver };
    for (check, name, read) in [
        (EulerCheck::MovedCorrectly, "moved-correctly", None),
        (EulerCheck::ShockPosition, "shock-position", None),
        (EulerCheck::Outflow, "outflow", None),
        (order, "order", Some(wave)),
        (ceiling, "error-ceiling", Some(wave)),
    ] {
        assert_eq!(check.name(), name, "the name of {check:?}");
        assert_eq!(check.wave(), read, "the wave of {check:?}");
        let failure = EulerFailure { check, message: "seen".into() };
        assert_eq!(failure.to_string(), format!("ERROR {name}: seen"), "its line");
    }
}

// Goal: a run that leaves an inadmissible state ends each check with its failure, not with a panic
// (`super::run_exact_check`, Errors). Method: the control whose first cell has a negative pressure
// after its first step; the message names the cell.
#[test]
fn a_run_that_breaks_off_is_a_failure_of_its_check() {
    for check in [EulerCheck::MovedCorrectly, EulerCheck::ShockPosition, EulerCheck::Outflow] {
        let failure = run_exact_check::<Rusanov<NegativePressure>>(check)
            .expect_err("a negative pressure is not admissible");
        assert_eq!(failure.check, check, "it fails as the check that ran");
        let found = failure.message.contains("the pressure of cell 0 is -");
        assert!(found, "the message names the cell: {failure}");
    }
}

// Goal: the L1 distance is Σ |ūᵢ − v̄ᵢ| / N over all five variables. Method: N = 2, with ρ = (1, 2)
// against (3, 5/2), E = (0, 1) against (4, 1) and equal momenta: (2 + ½ + 4) / 2 = 13/4.
#[test]
fn the_l1_distance_sums_the_variables_over_the_cells() {
    let momentum = [5.0, -7.0];
    let left = [&[1.0, 2.0], &momentum, &momentum, &momentum, &[0.0, 1.0]].map(|row| &row[..]);
    let right = [&[3.0, 2.5], &momentum, &momentum, &momentum, &[4.0, 1.0]].map(|row| &row[..]);
    for distance in [l1_distance(left, right), l1_distance(right, left)] {
        assert_eq!(distance.to_bits(), 3.25_f64.to_bits(), "13/4, not {distance}");
    }
}

// Goal: an L1 distance reads the same cells on both sides, in every variable. Method: one row of
// five is a cell short; the assertion fires.
#[test]
#[should_panic(expected = "the averages must be on the same cells")]
fn an_l1_distance_of_different_cells_is_refused() {
    let (whole, short): (&[f64], &[f64]) = (&[1.0, 2.0], &[1.0]);
    let distance = l1_distance([whole; 5], [whole, whole, whole, whole, short]);
    assert!(distance >= 0.0, "unreachable: the rows must be refused");
}

// Goal: averages that are missing or not finite are named by variable and cell. Method: N = 2 and
// rows of ones, with a row a cell short, with a cell too many, and with one value not finite in the
// first or the last cell.
#[test]
fn a_missing_or_infinite_average_is_named() {
    let judge = |energy: &[f64]| {
        let ones: &[f64] = &[1.0; 2];
        finite_and_sized([ones, ones, ones, ones, energy], CellCount::new(2))
    };
    assert_eq!(judge(&[1.0, 2.0]), Ok(()), "finite averages of the right count");
    let counted = |count: u32| Err(format!("{count} averages of the {}, not 2", energy_name()));
    assert_eq!(judge(&[1.0]), counted(1), "a cell short");
    assert_eq!(judge(&[1.0; 3]), counted(3), "a cell too many");
    let named =
        |cell: u32, shown: &str| Err(format!("the {} of cell {cell} is {shown}", energy_name()));
    assert_eq!(judge(&[f64::NAN, 1.0]), named(0, "NaN"), "the first cell");
    assert_eq!(judge(&[1.0, f64::INFINITY]), named(1, "inf"), "the last cell");
}

/// The name of the energy in a message.
fn energy_name() -> String {
    let name = EulerVariable::Energy.to_string();
    assert!(!name.is_empty(), "a variable has a name");
    name
}

// Goal: averages whose distance to the exact ones is exactly the ratio's share of the initial
// distance pass, and the next number above fails (`Flow::near_exact`). Method: Sod at N = 32, where
// ρv is 0: the exact averages but for ρv = ½ D N in the first cell, with D the initial distance,
// lie at the distance ½ D, with no rounding, since ½ and N are powers of two.
#[test]
fn a_distance_exactly_at_the_ratio_passes() {
    let (flow, cells) = (RiemannProblem::ToroOne.flow(), CellCount::new(32));
    let exact = flow.exact(cells);
    let [none, start] = flow.distances(cells, slices(&exact));
    assert_eq!(none.to_bits(), 0.0_f64.to_bits(), "the exact averages lie at 0, not {none}");
    let judge = |transverse: f64| {
        let mut moved = exact.clone();
        let [_, _, along_y, _, _] = &mut moved;
        assert!(along_y.iter().all(|average| *average == 0.0), "Sod has no transverse momentum");
        along_y[0] = transverse;
        let [distance, _] = flow.distances(cells, slices(&moved));
        (distance, flow.near_exact(cells, slices(&moved), EULER_MOVED_CORRECTLY_RATIO))
    };
    let most = EULER_MOVED_CORRECTLY_RATIO * start;
    let (distance, outcome) = judge(32.0 * most);
    assert_eq!(distance.to_bits(), most.to_bits(), "{distance} is half of {start}");
    assert_eq!(outcome, Ok(()), "exactly at the ratio");
    let (above, refused) = judge((32.0 * most).next_up());
    assert!(above > most, "{above} is above {most}");
    let message = refused.expect_err("just above the ratio");
    assert!(message.starts_with("L1 distance "), "it says what it saw: {message}");
    let run = Run::new(RiemannProblem::ToroOne, 32);
    assert_eq!(moved_correctly_on_averages(run, slices(&exact)), Ok(()), "the public check");
    let initial = run.initial();
    let still = EulerVariable::ALL.map(|variable| initial.averages(variable));
    let failure = moved_correctly_on_averages(run, still).expect_err("the data did not move");
    assert_eq!(failure.check, EulerCheck::MovedCorrectly, "it fails as itself: {failure}");
}

// Goal: the window round a shock starts and ends at the 32nds nearest to the middle between the
// contact and the shock and the middle between the shock and x = 1 (`ShockWindow`). Method: for
// Sod, Toro's u* = 0.92745 and the shock's speed 1.75216 put the contact at 0.73186 and the shock
// at 0.93804 at t = ¼, so the middles are 26.72 and 31.01 32nds: 27 and 31. For every isolated
// shock each edge lies within half a 32nd of its middle, and the states are those on both sides.
#[test]
fn the_window_round_a_shock_has_the_nearest_edges() {
    let sod = ShockWindow::new(RiemannProblem::ToroOne);
    assert_eq!((sod.first, sod.last), (27, 31), "Sod's window in 32nds");
    for problem in ISOLATED_SHOCKS {
        let ShockWindow { first, last, shock, behind, ahead } = ShockWindow::new(problem);
        let solution = Solution::new(problem.riemann());
        let [_, _, contact, _, exact] = solution.places(problem.end_time());
        assert_eq!(shock.to_bits(), exact.to_bits(), "{problem:?}: the shock");
        for (edge, middle) in [(first, 16.0 * (contact + shock)), (last, 16.0 * (shock + 1.0))] {
            let away = (f64::from(edge) - middle).abs();
            assert!(away <= 0.5, "{problem:?}: the edge {edge} is {away} from {middle}");
        }
        assert_eq!(behind, solution.stars()[1], "{problem:?}: the star state");
        assert_eq!(ahead, problem.riemann().right, "{problem:?}: the state ahead");
    }
}

/// The averages of Sod's problem that hold in the first cell of the shock's window, for each of
/// ρ, ρu and E, N times the integral that puts the shock `shifts` cells from its place, and 0
/// elsewhere.
fn integrals_shifted_by(shifts: [f64; 3], cells: u32) -> [Box<[f64]>; 5] {
    assert!(cells.is_multiple_of(32), "a 32nd is a cell edge");
    let window = ShockWindow::new(RiemannProblem::ToroOne);
    let (behind, ahead) = (window.behind.conserved(), window.ahead.conserved());
    let (from, until) = (f64::from(window.first) / 32.0, f64::from(window.last) / 32.0);
    let [mass, normal, energy] = shifts;
    let first = CellCount::new(window.first * cells.div_euclid(32)).to_usize();
    EulerVariable::ALL.map(|variable| {
        let shift = match variable {
            EulerVariable::Density => mass,
            EulerVariable::MomentumX => normal,
            EulerVariable::MomentumY | EulerVariable::MomentumZ => 0.0,
            EulerVariable::Energy => energy,
        };
        let (high, low) = (component(behind, variable), component(ahead, variable));
        let exact = high * (window.shock - from) + low * (until - window.shock);
        let mut row = vec![0.0; CellCount::new(cells).to_usize()].into_boxed_slice();
        row[first] = f64::from(cells) * (exact + shift * (high - low) / f64::from(cells));
        row
    })
}

// Goal: an integral larger by D puts the shock D/(U_b − U_a) further right, in cells, for each of
// ρ, ρu and E in that order (`super::shock_errors`). Method: integrals that put it ¼, −½ and ¾ of a
// cell away, at every N of the runs and at 1024, where a 32nd is 32 cells, to 2¹⁶ ε = 2⁻³⁶: the
// integrals, below 1, round by less than 2⁻⁵⁰, which N / (U_b − U_a) ≤ 1024 / 0.14 < 2¹³ raises to
// 2⁻³⁷.
#[test]
fn the_shock_errors_are_the_shifts_of_the_integrals() {
    let shifts = [0.25, -0.5, 0.75];
    for cells in RESOLUTIONS.into_iter().chain([1024]) {
        let rows = integrals_shifted_by(shifts, cells);
        let errors = shock_errors(RiemannProblem::ToroOne, slices(&rows));
        for (error, shift) in errors.into_iter().zip(shifts) {
            let off = (error - shift).abs();
            assert!(off <= 65_536.0 * f64::EPSILON, "N = {cells}: {error} cells, not {shift}");
        }
    }
}

// Goal: every one of the three integrals has to place the shock within the tolerance, to either
// side. Method: shifts of half a cell pass, and one of 3/2 cells in any one of them fails, as do
// all three.
#[test]
fn each_integral_alone_can_misplace_the_shock() {
    let judge = |shifts: [f64; 3]| {
        shock_position(RiemannProblem::ToroOne, slices(&integrals_shifted_by(shifts, 32)))
    };
    assert_eq!(judge([0.5, -0.5, 0.5]), Ok(()), "half a cell");
    for far in [1.5, -1.5] {
        for shifts in [[far, 0.0, 0.0], [0.0, far, 0.0], [0.0, 0.0, far], [far; 3]] {
            let message = judge(shifts).expect_err("a cell and a half is too far");
            assert!(message.contains("places the shock"), "{shifts:?}: {message}");
        }
    }
}

// Goal: a shock placed exactly at the tolerance passes, to either side, and one just past it fails.
// Method: at N = 32 the integral of ρ that puts Sod's shock one cell away gives exactly ±1, by a
// rounding that the test asserts, and 2¹² ε of a cell more fails.
#[test]
fn a_shock_exactly_at_the_tolerance_passes() {
    let judge = |shift: f64| {
        let rows = integrals_shifted_by([shift, 0.0, 0.0], 32);
        let [density, _, _] = shock_errors(RiemannProblem::ToroOne, slices(&rows));
        (density, shock_position(RiemannProblem::ToroOne, slices(&rows)))
    };
    for side in [1.0, -1.0] {
        let most = side * EULER_SHOCK_POSITION_TOLERANCE;
        let (error, outcome) = judge(most);
        assert_eq!(error.to_bits(), most.to_bits(), "the density puts it {error} cells away");
        assert_eq!(outcome, Ok(()), "exactly at the tolerance");
        let (above, refused) = judge(most * (1.0 + 4096.0 * f64::EPSILON));
        assert!(above.abs() > EULER_SHOCK_POSITION_TOLERANCE, "{above} is past {most}");
        assert!(refused.is_err(), "just past the tolerance");
    }
}
