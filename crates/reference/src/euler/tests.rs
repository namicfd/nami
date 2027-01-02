//! The self-tests of `crate::euler`: the star states against Toro's table; the iterations' limits;
//! the exact averages against a quadrature and their totals, of the Riemann problems and of the
//! smooth waves; every positive control against every check of its properties, and every Euler row
//! of the table against its control; and each negative control against the check that targets it.

use std::panic::catch_unwind;

use base::index::CellCount;

use super::controls::{
    AsDeclared, Donor, DonorCell, DoubleDissipation, Ends, Face, Flux, Godunov, Hllc, Hlle, Llf,
    PeriodicHigh, PeriodicLow, ReflectingHigh, ReflectingLow, Solver, Stepping, StillAcross,
};
use super::exact::{
    NEWTON_ITERATIONS_MAX, Piece, Riemann, SEVENTH_ROOT_ARGUMENT_MAX, SEVENTH_ROOT_ARGUMENT_MIN,
    Solution, State, component, exact_cell_averages, larger, seventh_power, seventh_root,
    seventh_root_within, star_pressure,
};
use super::plm::{Linear, Plm, WrongGasLlf};
use super::smooth::{
    END_TIME, SmoothRun, SmoothWave, ceiling_verdict, check_euler_smooth,
    error_ceiling_on_averages, smooth_checks,
};
use super::waves::exact_smooth_averages;
use super::{
    EulerCheck, EulerFailure, Flow, ISOLATED_SHOCKS, RESOLUTIONS, RiemannProblem, RiemannSolver,
    Run, cases, check_euler_exact, checks, exact_checks, moved_correctly_on_averages,
    outflow_verdict, run_exact_check, shock_errors, verdict,
};
use crate::burgers::exact::{FOOT_ITERATIONS, Point, foot};
use crate::checks::euler::{root_within, square_root};
use crate::checks::invariants::sum_compensated;
use crate::checks::plm::{Central, Minmod, Rk2, Rk3, Slope, Stages, VanLeer, method_of};
use crate::checks::rusanov::{KeepsAverages, PrimitiveUpdate, Rusanov, Sound, WrongGas};
use crate::checks::{Check, run_euler_checks};
use crate::combinations::{Combination, Row, TABLE};
use crate::contract::{
    Boundary, EulerScheme, EulerVariable, Method, Properties, System, euler_row,
};
use crate::thresholds::{
    COURANT_NUMBER, EULER_EXACT_AVERAGE_ROUNDING, EULER_SHOCK_POSITION_TOLERANCE,
    EULER_SIMPLE_WAVE_FOOT_ROUNDING, EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT,
    EULER_SMOOTH_AVERAGE_ROUNDING,
};

/// The properties of a donor-cell Euler row that runs with both boundary types.
const DONOR_CELL: Properties = Properties {
    system: System::Euler,
    formal_order: 1,
    monotone: false,
    tvd: false,
    well_balanced: false,
    method: Method::DonorCellForwardEuler,
    boundaries: &[Boundary::Periodic, Boundary::Outflow],
};

/// The solution of `problem`.
fn solved(problem: RiemannProblem) -> Solution {
    Solution::new(problem.riemann())
}

// Goal: the star states are Toro's, so a wrong wave function, iteration or end state is caught
// (ADR-0007, point 3: the anchor lies outside the agent swarm). Method: p* and u* of tests 1 to 4,
// rounded to the digits of Toro's Table 4.3, are the table's digits, with no tolerance. The table's
// values are as the test suite of the public solver sod-1d transcribes them from the third edition.
// Guermond and Popov (2016) print p* of tests 3 and 4 to 16 digits, as 460.8937874913834 and
// 46.09504424886797, which round to the same.
#[test]
fn the_star_states_of_tests_one_to_four_round_to_toros_table() {
    let pressure = |problem| solved(problem).stars()[0].pressure;
    let normal = |problem| solved(problem).stars()[0].velocity[0];
    assert_eq!(format!("{:.5}", pressure(RiemannProblem::ToroOne)), "0.30313", "p* of test 1");
    assert_eq!(format!("{:.5}", normal(RiemannProblem::ToroOne)), "0.92745", "u* of test 1");
    assert_eq!(format!("{:.5}", pressure(RiemannProblem::ToroTwo)), "0.00189", "p* of test 2");
    let still = normal(RiemannProblem::ToroTwo).abs();
    assert_eq!(still.to_bits(), 0.0_f64.to_bits(), "u* of test 2 is 0, by its symmetry");
    assert_eq!(format!("{:.3}", pressure(RiemannProblem::ToroThree)), "460.894", "p* of test 3");
    assert_eq!(format!("{:.4}", normal(RiemannProblem::ToroThree)), "19.5975", "u* of test 3");
    assert_eq!(format!("{:.4}", pressure(RiemannProblem::ToroFour)), "46.0950", "p* of test 4");
    assert_eq!(format!("{:.5}", normal(RiemannProblem::ToroFour)), "-6.19633", "u* of test 4");
}

// Goal: test 5 is anchored too, though its printed data are rounded: they are the right star state
// of test 3 and the left one of test 4, and Toro's star state comes from the unrounded ones (the
// plan's anchor). Method: a chain of rounded digits with no tolerance: the two star states round to
// test 5's data, and the star state between them to the table's p* and u*. The star state of the
// printed data rounds to neither, so the chain is needed.
#[test]
fn test_five_is_the_rounded_collision_of_tests_three_and_four() {
    let [_, left] = solved(RiemannProblem::ToroThree).stars();
    let [right, _] = solved(RiemannProblem::ToroFour).stars();
    let printed = RiemannProblem::ToroFive.riemann();
    let rounded = |text: String| -> f64 { text.parse().expect("the digits are a number") };
    let bits = |state: State| [state.density, state.velocity[0], state.pressure].map(f64::to_bits);
    let left_rounded = State {
        density: rounded(format!("{:.5}", left.density)),
        velocity: [rounded(format!("{:.4}", left.velocity[0])), 0.0, 0.0],
        pressure: rounded(format!("{:.3}", left.pressure)),
    };
    assert_eq!(bits(left_rounded), bits(printed.left), "test 3's right star state");
    let right_rounded = State {
        density: rounded(format!("{:.5}", right.density)),
        velocity: [rounded(format!("{:.5}", right.velocity[0])), 0.0, 0.0],
        pressure: rounded(format!("{:.4}", right.pressure)),
    };
    assert_eq!(bits(right_rounded), bits(printed.right), "test 4's left star state");
    let digits = |riemann: Riemann| {
        let [star, _] = Solution::new(riemann).stars();
        (format!("{:.2}", star.pressure), format!("{:.5}", star.velocity[0]))
    };
    let chained = digits(Riemann { left, right, origin: 0.5 });
    assert_eq!(chained, ("1691.64".into(), "8.68975".into()), "the table's test 5");
    let direct = digits(printed);
    assert_eq!(direct, ("1691.65".into(), "8.68977".into()), "from the printed data");
}

// Goal: Newton's method converges on every problem within its named limit and with room, and the
// mirrored problem has the mirrored star state, bit for bit, as Godunov's flux needs. Method: the
// iterations of each problem, of its mirror image and of the outflow runs are at most 12, as
// `NEWTON_ITERATIONS_MAX` says, below the limit of 32.
#[test]
fn the_newton_iteration_converges_within_its_limit() {
    const { assert!(NEWTON_ITERATIONS_MAX >= 24, "twice the iterations that the problems take") };
    for problem in RiemannProblem::ALL {
        let Riemann { left, right, origin } = problem.riemann();
        let star = star_pressure(left, right, NEWTON_ITERATIONS_MAX);
        assert!(star.iterations <= 12, "{problem:?} takes {} iterations", star.iterations);
        let mirrored = Riemann { left: right.mirrored(), right: left.mirrored(), origin };
        let reflected = star_pressure(mirrored.left, mirrored.right, NEWTON_ITERATIONS_MAX);
        assert_eq!(reflected.iterations, star.iterations, "{problem:?} mirrored takes as many");
        assert_eq!(reflected.pressure.to_bits(), star.pressure.to_bits(), "{problem:?}, p*");
        let [one, other] = solved(problem).stars();
        let [other_mirrored, one_mirrored] = Solution::new(mirrored).stars().map(State::mirrored);
        assert_eq!((one, other), (one_mirrored, other_mirrored), "{problem:?}, the star states");
    }
}

// Goal: Newton's convergence assertion fires, so a limit that is too small cannot pass unnoticed
// (AGENTS.md, non-negotiable 1). Method: two iterations for test 3, whose guess lies a factor
// 4.6 · 10⁴ below its star pressure.
#[test]
#[should_panic(expected = "converges within 2 iterations")]
fn the_newton_iteration_fails_its_assertion_with_too_few_iterations() {
    let Riemann { left, right, .. } = RiemannProblem::ToroThree.riemann();
    let star = star_pressure(left, right, 2);
    assert!(star.iterations <= 2, "unreachable: the iteration must be refused");
}

// Goal: so do the roots' assertions, and the roots are roots. Method: three iterations for √1000
// and for the seventh root of 10⁻⁵ panic, each as itself; within their own limits the root of 2⁷ᵏ
// is 2ᵏ exactly for |k| ≤ 5, √1000 is found, and the seventh roots of the least and the largest
// value converge within the 32 iterations that the limit's doc derives.
#[test]
fn the_roots_fail_their_assertion_with_too_few_iterations() {
    let refusals = [
        catch_unwind(|| root_within(1000.0, 3)),
        catch_unwind(|| seventh_root_within(0.000_01, 3)),
    ];
    for refusal in refusals {
        let payload = refusal.expect_err("three iterations are too few");
        let message = payload.downcast_ref::<String>().expect("the assertion formats its message");
        assert!(message.contains("converges within 3 iterations"), "it says why: {message}");
    }
    for root in [0.031_25, 0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0_f64] {
        assert_eq!(seventh_root(seventh_power(root)).to_bits(), root.to_bits(), "of {root}⁷");
    }
    for end in [SEVENTH_ROOT_ARGUMENT_MIN, SEVENTH_ROOT_ARGUMENT_MAX] {
        let root = seventh_root_within(end, 32);
        assert_eq!(root.to_bits(), seventh_root(end).to_bits(), "of {end:e} in 32 iterations");
    }
    assert!(square_root(1000.0) > 31.6, "√1000 converges within its own limit");
}

/// The scales `M_k` of the five conserved variables of `solution`
/// (`crate::thresholds::EULER_EXACT_AVERAGE_ROUNDING`), from its four constant states: inside a fan
/// ρ, p and |u| + c lie between their values at its ends.
fn scales(riemann: Riemann) -> [f64; 5] {
    let [star_left, star_right] = Solution::new(riemann).stars();
    let states = [riemann.left, star_left, star_right, riemann.right];
    let most = |values: [f64; 4]| values.into_iter().fold(0.0, larger);
    let density = most(states.map(|state| state.density));
    let speed = most(states.map(|state| state.velocity[0].abs() + state.sound()));
    let second = most(states.map(|state| state.velocity[1].abs()));
    let third = most(states.map(|state| state.velocity[2].abs()));
    let motion = speed * speed + second * second + third * third;
    let energy = most(states.map(|state| state.pressure)) / 0.4 + density * motion;
    assert!(energy > 0.0, "a gas has a positive energy scale");
    [density, density * speed, density * second, density * third, energy]
}

/// The nodes on [−1, 1] and the weights of the four-point Gauss–Legendre rule, exact for a
/// polynomial of degree 7: ±√(3/7 ∓ (2/7) √(6/5)) with (18 ± √30)/36.
fn gauss() -> [(f64, f64); 4] {
    let spread = 2.0 / 7.0 * square_root(1.2);
    let (inner, outer) = (square_root(3.0 / 7.0 - spread), square_root(3.0 / 7.0 + spread));
    let part = square_root(30.0);
    let (heavy, light) = ((18.0 + part) / 36.0, (18.0 - part) / 36.0);
    assert!(inner < outer, "the heavier weights are the inner nodes'");
    assert!(outer < 1.0, "the nodes lie inside");
    [(-outer, light), (-inner, heavy), (inner, heavy), (outer, light)]
}

// Goal: the closed-form averages inside a rarefaction are the averages of the sampled solution, so
// a wrong antiderivative, frame or fan is caught. Method: on every cell of every problem that lies
// inside a fan, the four-point Gauss rule on the solution sampled at (x − x₀)/t, which is exact for
// it, since ρ, ρu, p and ρu² are polynomials in x of degree 5, 6 and 7: the two differ by rounding
// alone (`EULER_EXACT_AVERAGE_ROUNDING`). All seven rarefactions are read.
#[test]
fn fan_averages_match_a_quadrature_of_the_sampled_solution() {
    let mut fans = 0;
    for problem in RiemannProblem::ALL {
        let time = problem.end_time();
        let [head_left, tail_left, _, tail_right, head_right] = solved(problem).places(time);
        for (start, end) in [(head_left, tail_left), (tail_right, head_right)] {
            if start < end {
                let read =
                    RESOLUTIONS.map(|cells| fan_matches_quadrature(problem, cells, (start, end)));
                assert!(read.iter().all(|count| *count >= 1), "{problem:?}: whole cells, {read:?}");
                fans += 1;
            }
        }
    }
    assert_eq!(fans, 7, "one fan in five problems and two in the 123 problem");
}

/// Asserts that every exact average of `problem` on `cells` cells inside the fan `fan` is its
/// quadrature, and returns the number of those cells.
fn fan_matches_quadrature(problem: RiemannProblem, cells: u32, fan: (f64, f64)) -> u32 {
    let (time, scale) = (problem.end_time(), f64::from(cells));
    let (riemann, solution) = (problem.riemann(), solved(problem));
    let sizes = scales(riemann);
    let mut read = 0;
    for cell in 0..cells {
        let (start, end) = (f64::from(cell) / scale, f64::from(cell + 1) / scale);
        if start < fan.0 || end > fan.1 {
            continue;
        }
        let average = solution.average(Piece { start, end, time });
        let mut quadrature = [0.0; 5];
        for (node, weight) in gauss() {
            let place = start.midpoint(end) + 0.5 * node / scale;
            let sampled = solution.sample((place - riemann.origin) / time).conserved();
            for (total, value) in quadrature.iter_mut().zip(sampled) {
                *total += 0.5 * weight * value;
            }
        }
        for variable in EulerVariable::ALL {
            let (found, expected) = (component(average, variable), component(quadrature, variable));
            let allowed =
                EULER_EXACT_AVERAGE_ROUNDING * f64::EPSILON * scale * component(sizes, variable);
            let error = (found - expected).abs();
            assert!(
                error <= allowed,
                "{problem:?}, N = {cells}, cell {cell}: the {variable} {found} is {expected}, off \
                 by {error:e}, more than {allowed:e}",
            );
        }
        read += 1;
    }
    read
}

// Goal: the exact averages conserve every total, as the solution does, so a wave with a wrong
// speed or a star state that breaks the jump conditions is caught. Method: until a wave reaches a
// boundary each total changes by t times the difference of the end states' fluxes. The mean of the
// averages of every problem at its end time, and half way there, at every N, with a compensated
// sum, is the initial mean plus that, within the rounding bound.
#[test]
fn exact_averages_conserve_every_total() {
    for problem in RiemannProblem::ALL {
        for time in [0.5 * problem.end_time(), problem.end_time()] {
            let places = solved(problem).places(time);
            assert!(places.iter().all(|place| (0.0..1.0).contains(place)), "inside: {places:?}");
            for cells in RESOLUTIONS {
                conserves_every_total(problem.riemann(), CellCount::new(cells), time);
            }
        }
    }
}

/// Asserts that the means of the exact averages of `riemann` at `time` are the initial ones and
/// what has flowed in at the ends since.
fn conserves_every_total(riemann: Riemann, cells: CellCount, time: f64) {
    let sizes = scales(riemann);
    let (inflow, outflow) = (riemann.left.flux(), riemann.right.flux());
    let [start, end] = [0.0, time].map(|moment| {
        exact_cell_averages(riemann, cells, moment)
            .map(|row| sum_compensated(row.iter().copied()) / f64::from(cells.value()))
    });
    for part in 0..5 {
        let expected = start[part] + time * (inflow[part] - outflow[part]);
        let error = (end[part] - expected).abs();
        assert!(
            error <= EULER_EXACT_AVERAGE_ROUNDING * f64::EPSILON * sizes[part],
            "{riemann:?}, {cells:?}, t = {time}, total {part}: {} is {expected}",
            end[part],
        );
    }
}

// Goal: the averages exist, and are right, at the times when the right rarefaction fills a sliver
// of a cell about one rounding step wide, whose two ends round to one place when it is reflected.
// Method: ρ = 1.4 and p = 1 with u = −5 and −3 and the jump at 1/2, on 8 cells, near t = 1/16, when
// the head of the right rarefaction is at 3/8, and near 5/64, when its tail is at 1/4. The mirrored
// problem has the same rarefaction on its left, which is not reflected: its averages, in the
// opposite order and with the opposite momentum, are the same within the bounds of both, each
// (112 N + 79) ε of the scale (`EULER_EXACT_AVERAGE_ROUNDING`), which is below 128 N ε at N = 8.
#[test]
fn a_sliver_of_the_right_fan_leaves_the_averages_of_the_mirrored_problem() {
    let gas = |normal: f64| State { density: 1.4, velocity: [normal, 0.0, 0.0], pressure: 1.0 };
    let riemann = Riemann { left: gas(-5.0), right: gas(-3.0), origin: 0.5 };
    let mirrored = Riemann { left: gas(3.0), right: gas(5.0), origin: 0.5 };
    for moment in [0.0625_f64, 0.078_125] {
        // The spacing of `f64` below the moment, the finer one at 1/16.
        let step = moment - moment.next_down();
        for time in (-512..512).map(|steps| moment + f64::from(steps) * step) {
            mirrors_the_averages(riemann, mirrored, time);
        }
    }
}

/// Asserts that the exact averages of `riemann` on 8 cells at `time` are those of `mirrored`, in
/// the opposite order and with the opposite normal momentum.
fn mirrors_the_averages(riemann: Riemann, mirrored: Riemann, time: f64) {
    let [left, right] = [riemann.left, riemann.right].map(State::mirrored);
    assert_eq!([mirrored.left, mirrored.right], [right, left], "the problems mirror each other");
    let (cells, sizes) = (CellCount::new(8), scales(riemann));
    let found = exact_cell_averages(riemann, cells, time);
    let other = exact_cell_averages(mirrored, cells, time);
    for (part, sign) in [1.0, -1.0, 1.0, 1.0, 1.0].into_iter().enumerate() {
        let allowed = EULER_EXACT_AVERAGE_ROUNDING * f64::EPSILON * 8.0 * sizes[part];
        for (value, expected) in found[part].iter().zip(other[part].iter().rev()) {
            let error = (value - sign * expected).abs();
            assert!(error <= allowed, "variable {part} at t = {time:?}: off by {error:e}");
        }
    }
}

/// Asserts that the control with the flux `F` passes every check that the properties of its row
/// select: the generic and the boundary ones on [`cases`] ([`checks`]), and those against the
/// exact solution.
fn passes_every_check<F: Flux>(name: &str) {
    let selected = checks(&DONOR_CELL);
    assert!(selected.contains(&Check::Admissible), "admissible states among them");
    assert!(selected.contains(&Check::TranslationInvariance), "and the periodic boundary's check");
    assert!(exact_checks(&DONOR_CELL).contains(&EulerCheck::Outflow), "and the outflow one's");
    let report = run_euler_checks::<DonorCell<F>>(&selected, &cases());
    let failures = check_euler_exact::<DonorCell<F>>(&DONOR_CELL);
    let lines: Vec<String> = report
        .failures()
        .iter()
        .map(ToString::to_string)
        .chain(failures.iter().map(ToString::to_string))
        .collect();
    assert!(lines.is_empty(), "donor cell with {name} fails:\n{}", lines.join("\n"));
}

// Goal: every check passes a correct scheme, so a check that fails everything is caught, and the
// controls keep every state admissible on every problem (the plan's open question 3). Method:
// donor cell with LLF, HLLE, HLLC and Godunov's flux, against every check their properties select.
#[test]
fn every_riemann_control_passes_every_check_of_its_properties() {
    passes_every_check::<Llf>("LLF");
    passes_every_check::<Hlle>("HLLE");
    passes_every_check::<Hllc>("HLLC");
    passes_every_check::<Godunov>("Godunov's flux");
}

// Goal: at S* = 0, as between two equal states at rest, HLLC's flux is defined and symmetric (the
// plan's Numerics, HLLC), which the runs' checks show only through whole runs. Method: the 123
// problem's jump, whose contact stands still by its symmetry, carries no mass, no transverse
// momentum and no energy. And at a contact at rest between two densities, with transverse
// velocities, the reflected face, which is another face, has the same normal momentum flux and the
// others negated, bit for bit.
#[test]
fn hllc_is_symmetric_where_its_contact_stands_still() {
    let Riemann { left, right, .. } = RiemannProblem::ToroTwo.riemann();
    let still = Hllc::flux(&Face { left, right });
    for part in [0, 2, 3, 4] {
        assert_eq!(still[part].abs().to_bits(), 0.0_f64.to_bits(), "no flux of variable {part}");
    }
    let dense = State { density: 1.0, velocity: [0.0, 0.5, -0.25], pressure: 0.4 };
    let thin = State { density: 0.3, velocity: [0.0, 0.25, 0.5], pressure: 0.4 };
    let flux = Hllc::flux(&Face { left: dense, right: thin });
    let mirrored = Hllc::flux(&Face { left: thin.mirrored(), right: dense.mirrored() });
    assert_eq!(flux[1].to_bits(), mirrored[1].to_bits(), "the momentum flux is reflected");
    for part in [0, 2, 3, 4] {
        let sum = flux[part] + mirrored[part];
        assert_eq!(sum.to_bits(), 0.0_f64.to_bits(), "the flux of variable {part} is negated");
    }
}

/// The averages at the end time of `run` of the control `S`, one row per variable.
fn averages_of<S: EulerScheme>(run: Run) -> [Box<[f64]>; 5] {
    let averages = run
        .problem()
        .flow()
        .evolve::<S>(run.cells())
        .unwrap_or_else(|message| panic!("a control fails: {message}"));
    assert_eq!(averages.len(), 5 * run.cells().to_usize(), "five averages per cell");
    EulerVariable::ALL.map(|variable| euler_row(&averages, variable).into())
}

/// Asserts that `check` fails `S` on every run of `problems`, with an `ERROR` line of its name.
fn fails_every_run<S: EulerScheme>(check: EulerCheck, problems: &[RiemannProblem]) {
    assert!(!problems.is_empty(), "at least one problem");
    for problem in problems {
        for cells in RESOLUTIONS {
            let run = Run::new(*problem, cells);
            let averages = averages_of::<S>(run);
            let failure = verdict(check, run, averages.each_ref().map(|row| &**row))
                .expect_err("the negative control fails the check on every run");
            let line = failure.to_string();
            let prefix = format!("ERROR {}: {}, N = {cells}", check.name(), problem.label());
            assert!(line.starts_with(&prefix), "the line names the check and the run: {line}");
        }
    }
}

// Goal: the moved-correctly check catches a scheme that does not move the waves. Method: the no-op,
// which steps and keeps its averages, fails it on each of the seven problems at every N, and
// Rusanov's scheme, the same code with its update, passes it.
#[test]
fn a_no_op_fails_every_moved_correctly_check() {
    fails_every_run::<Rusanov<KeepsAverages>>(EulerCheck::MovedCorrectly, &RiemannProblem::ALL);
    let moved = run_exact_check::<Rusanov<Sound>>(EulerCheck::MovedCorrectly);
    assert_eq!(moved, Ok(()), "the scheme that updates moves the waves");
}

// Goal: the shock position catches a scheme of another gas, which conserves and converges, to the
// wrong solution (the plan, `m2-reference-riemann`, Negative controls). Method: Rusanov's scheme
// with γ = 5/3 for 7/5 fails on Sod at every N, from the momentum, whose estimate lies too far
// right whatever the window; the same scheme of the right gas passes.
#[test]
fn a_control_with_the_wrong_gamma_fails_the_shock_position() {
    fails_every_run::<Rusanov<WrongGas>>(EulerCheck::ShockPosition, &[RiemannProblem::ToroOne]);
    for cells in RESOLUTIONS {
        let run = Run::new(RiemannProblem::ToroOne, cells);
        let averages = averages_of::<Rusanov<WrongGas>>(run);
        let rows = averages.each_ref().map(|row| &**row);
        let [_, momentum, _] = shock_errors(RiemannProblem::ToroOne, rows);
        assert!(momentum > EULER_SHOCK_POSITION_TOLERANCE, "N = {cells}: by ρu, {momentum}");
    }
    let right = run_exact_check::<Rusanov<Sound>>(EulerCheck::ShockPosition);
    assert_eq!(right, Ok(()), "the scheme of the problem's gas places the shocks");
}

// Goal: the shock position catches the wrong shock speed of an update that is not in conservation
// form (FVM §12.9). Method: the quasi-linear update of ρ, u, v, w and p, on each isolated shock at
// every N.
#[test]
fn a_non_conservative_scheme_fails_the_shock_position() {
    fails_every_run::<Rusanov<PrimitiveUpdate>>(EulerCheck::ShockPosition, &ISOLATED_SHOCKS);
    let conservative = run_exact_check::<DonorCell<Llf>>(EulerCheck::ShockPosition);
    assert_eq!(conservative, Ok(()), "the conservative update places the shocks");
}

/// Asserts that the outflow check fails the control with the flux `F` and the ghost cells `E` on
/// the `flow` at every N, and passes it with the ghost cells that the boundary asks for.
fn fails_the_outflow<F: Flux, E: Ends>(flow: &Flow) {
    for cells in RESOLUTIONS.map(CellCount::new) {
        let judge = |averages: &[f64]| outflow_verdict(flow, cells, averages);
        let wrong = flow
            .evolve::<DonorCell<F, E>>(cells)
            .unwrap_or_else(|message| panic!("the control's states are admissible: {message}"));
        let failure = judge(&wrong).expect_err("the wrong ghost cells fail on every run");
        assert_eq!(failure.check, EulerCheck::Outflow, "it fails as itself: {failure}");
        let sound = flow
            .evolve::<DonorCell<F, AsDeclared>>(cells)
            .unwrap_or_else(|message| panic!("the control's states are admissible: {message}"));
        assert_eq!(judge(&sound), Ok(()), "outflow at both faces passes");
    }
}

/// Asserts that wrong ghost cells at one face fail the outflow check with the flux `F`: reflecting
/// ones on the run whose shock leaves there, periodic ones on both runs.
fn wrong_ends_fail<F: Flux>() {
    let [sod, mirrored] = Flow::past_the_ends();
    let [contact, shock] = [2, 4].map(|edge| Solution::new(sod.riemann).places(sod.end_time)[edge]);
    assert!(contact < 1.0, "Sod's contact is still inside, at {contact}");
    assert!(shock > 1.0, "its shock has left through the face at x = 1");
    fails_the_outflow::<F, ReflectingHigh>(&sod);
    fails_the_outflow::<F, ReflectingLow>(&mirrored);
    for flow in [sod, mirrored] {
        fails_the_outflow::<F, PeriodicLow>(&flow);
        fails_the_outflow::<F, PeriodicHigh>(&flow);
    }
}

// Goal: the outflow check catches wrong ghost cells at each face alone (ADR-0007: a boundary type
// has its own reference), and through the entry that a row's checks run. Method: with each of the
// four fluxes, reflecting ghost cells at the face the shock leaves through, and periodic ones at
// either face, fail at every N where outflow passes; and `run_exact_check` fails a scheme with a
// wall at either face.
#[test]
fn periodic_or_reflecting_ghosts_at_either_face_fail_the_outflow_check() {
    wrong_ends_fail::<Llf>();
    wrong_ends_fail::<Hlle>();
    wrong_ends_fail::<Hllc>();
    wrong_ends_fail::<Godunov>();
    let verdicts = [
        run_exact_check::<DonorCell<Hllc, ReflectingLow>>(EulerCheck::Outflow),
        run_exact_check::<DonorCell<Hllc, ReflectingHigh>>(EulerCheck::Outflow),
    ];
    for reported in verdicts {
        let line = reported.expect_err("a wall reflects the shock").to_string();
        assert!(line.starts_with("ERROR outflow: "), "the line names the check: {line}");
    }
}

// Goal: the entry points that a row's checks run report a broken scheme, so a verdict that they
// dropped is caught. Method: `run_exact_check` fails the no-op's moved correctly and the
// non-conservative update's shock position, each on its first run; and `check_euler_exact` reports
// all three checks for the no-op, in their order, and two for the other: it also fails moved
// correctly on test 5, whose two strong shocks it moves at wrong speeds, and it passes outflow.
#[test]
fn the_entry_points_report_each_check_that_fails() {
    let still = run_exact_check::<Rusanov<KeepsAverages>>(EulerCheck::MovedCorrectly);
    let line = still.expect_err("a no-op does not move the waves").to_string();
    assert!(line.starts_with("ERROR moved-correctly: Toro 1, N = 32"), "the first run: {line}");
    let update = run_exact_check::<Rusanov<PrimitiveUpdate>>(EulerCheck::ShockPosition);
    let misplaced = update.expect_err("the shock moves at a wrong speed").to_string();
    let first = "ERROR shock-position: Toro 1, N = 32";
    assert!(misplaced.starts_with(first), "the first run: {misplaced}");

    let failed = |failures: Box<[EulerFailure]>| -> Vec<EulerCheck> {
        failures.iter().map(|failure| failure.check).collect()
    };
    let every = failed(check_euler_exact::<Rusanov<KeepsAverages>>(&DONOR_CELL));
    assert_eq!(every, exact_checks(&DONOR_CELL), "a no-op fails every check");
    let shocks = failed(check_euler_exact::<Rusanov<PrimitiveUpdate>>(&DONOR_CELL));
    let expected = [EulerCheck::MovedCorrectly, EulerCheck::ShockPosition];
    assert_eq!(shocks, expected, "the update moves shocks at wrong speeds");
}

// Goal: an Euler row that declares no outflow boundary is refused, not left without its checks.
// Method: a periodic row; the selection panics.
#[test]
#[should_panic(expected = "ERROR properties: an Euler row declares outflow boundaries")]
fn a_row_without_outflow_is_refused() {
    let periodic = Properties { boundaries: &[Boundary::Periodic], ..DONOR_CELL };
    let selected = exact_checks(&periodic);
    assert!(selected.is_empty(), "unreachable: the row must be refused");
}

// Goal: the public moved-correctly check judges a program's own output as the check judges a
// scheme's: it passes a correct run and fails one that has not moved, one with an average missing
// and one with a NaN. Method: on every problem and N, HLLC's averages pass, and the initial ones,
// HLLC's without the first density and HLLC's with a NaN for it fail.
#[test]
fn the_public_moved_correctly_check_passes_a_control_and_fails_the_initial_state() {
    for problem in RiemannProblem::ALL {
        for cells in RESOLUTIONS {
            let run = Run::new(problem, cells);
            let averages = averages_of::<DonorCell<Hllc>>(run);
            let moved = averages.each_ref().map(|row| &**row);
            assert_eq!(moved_correctly_on_averages(run, moved), Ok(()), "{run:?}");
            let initial = run.initial();
            let still = EulerVariable::ALL.map(|variable| initial.averages(variable));
            let failure = moved_correctly_on_averages(run, still)
                .expect_err("the initial averages have not moved");
            assert_eq!(failure.check, EulerCheck::MovedCorrectly, "{failure}");
            let [density, rest @ ..] = moved;
            let [along_x, along_y, along_z, energy] = rest;
            let short = [&density[1..], along_x, along_y, along_z, energy];
            assert!(moved_correctly_on_averages(run, short).is_err(), "a density is missing");
            let mut broken: Box<[f64]> = density.into();
            broken[0] = f64::NAN;
            let not_a_number = [&*broken, along_x, along_y, along_z, energy];
            assert!(moved_correctly_on_averages(run, not_a_number).is_err(), "a density is NaN");
        }
    }
}

/// The properties of a PLM Euler row with the slope `L` and the integrator `I` that runs with both
/// boundary types.
fn plm_properties<L: Slope, I: Stages>() -> Properties {
    let method = method_of::<L, I>();
    assert!(matches!(method, Method::Plm { .. }), "{method} is PLM");
    Properties { formal_order: 2, method, ..DONOR_CELL }
}

/// One cell of a grid on [0, 1).
#[derive(Clone, Copy, Debug)]
struct GridCell {
    /// Its index.
    index: u32,
    /// The number of cells N.
    count: u32,
}

impl GridCell {
    /// The ends of the cell, left then right.
    fn edges(self) -> [f64; 2] {
        assert!(self.index < self.count, "{self:?} is on its grid");
        [self.index, self.index + 1].map(|edge| f64::from(edge) / f64::from(self.count))
    }

    /// The average of the cell in `row`.
    fn read(self, row: &[f64]) -> f64 {
        assert_eq!(row.len(), CellCount::new(self.count).to_usize(), "a row has every cell");
        row[CellCount::new(self.index).to_usize()]
    }
}

/// The mean of φʲ over `cell`, which lies in one half of [0, 1], from the
/// monomials of φʲ = 16ʲ x²ʲ (1 − x)²ʲ, j = `power`. The right half is read through its mirror
/// image, so that no monomial is large and little cancels.
fn mean_of_power(power: u32, cell: GridCell) -> f64 {
    let [start, end] = cell.edges();
    let (low, high) = if start < 0.5 { (start, end) } else { (1.0 - end, 1.0 - start) };
    assert!(high <= 0.5, "{cell:?} lies in one half");
    let raised = |base: f64, exponent: u32| -> f64 { (0..exponent).map(|_| base).product() };
    let mut binomial = 1.0;
    let mut mean = 0.0;
    for place in 0..=2 * power {
        let exponent = 2 * power + place + 1;
        let change = raised(high, exponent) - raised(low, exponent);
        let sign = if place.is_multiple_of(2) { 1.0 } else { -1.0 };
        mean += sign * binomial * change / f64::from(exponent);
        binomial = binomial * f64::from(2 * power - place) / f64::from(place + 1);
    }
    let average = raised(16.0, power) * mean / (high - low);
    assert!((0.0..=1.0).contains(&average), "φ lies in [0, 1], and so does the mean of a power");
    average
}

// Goal: the averages of the entropy wave and the shear wave are those of the initial profile, moved
// by t, so a wrong profile, coefficient or shift is caught. Method: on N = 4, 64, 128 and 256 cells
// the averages at t = ¼ are the initial ones N/4 cells to the left, bit for bit; and the initial
// ones are the plan's formulas in the means of φ, φ² and φ³, which come from the monomials,
// a second way that shares no code: ρv = ¼ (φ + ½ φ²), ρw = −½ ρv and E = 5/2 + ½ ρ + ½ · 5/64
// (φ² + ½ φ³). The monomials' rounding, below 64 N ε on a half of [0, 1], and the averages' own, 84
// N ε, lie within `EULER_SMOOTH_AVERAGE_ROUNDING`.
#[test]
fn the_entropy_and_shear_wave_averages_are_the_translated_profile() {
    let bits = |row: &[f64]| -> Vec<u64> { row.iter().map(|q| q.to_bits()).collect() };
    for wave in [SmoothWave::Entropy, SmoothWave::Shear] {
        for (count, quarter) in [(4, 1), (64, 16), (128, 32), (256, 64)] {
            assert_eq!(4 * quarter, count, "t = ¼ moves the profile by a quarter of the cells");
            let cells = CellCount::new(count);
            let [initial, moved] =
                [0.0, END_TIME].map(|time| exact_smooth_averages(wave, cells, time));
            for (before, after) in initial.iter().zip(&moved) {
                let mut expected = bits(before);
                expected.rotate_right(CellCount::new(quarter).to_usize());
                assert_eq!(bits(after), expected, "{wave:?}, N = {count}: moved by a quarter");
            }
            for index in 0..count {
                matches_the_formulas(wave, GridCell { index, count }, &initial);
            }
        }
    }
}

/// Asserts that the initial averages of `wave` in `cell` are the plan's formulas in the means of φ,
/// φ² and φ³.
fn matches_the_formulas(wave: SmoothWave, cell: GridCell, initial: &[Box<[f64]>; 5]) {
    let [first, second, third] = [1, 2, 3].map(|power| mean_of_power(power, cell));
    assert!(second <= first, "φ is at most 1, so its powers fall");
    assert!(third <= second, "φ is at most 1, so its powers fall");
    let density = 1.0 + 0.5 * first;
    let across = match wave {
        SmoothWave::Entropy => 0.0,
        SmoothWave::Shear => 0.25 * (first + 0.5 * second),
        SmoothWave::Simple => unreachable!("the simple wave is not moved unchanged"),
    };
    let swirl = if wave == SmoothWave::Shear { second + 0.5 * third } else { 0.0 };
    let energy = 2.5 + 0.5 * density + 0.5 * (5.0 / 64.0) * swirl;
    let formulas = [density, density, across, -0.5 * across, energy];
    let allowed = EULER_SMOOTH_AVERAGE_ROUNDING * f64::from(cell.count) * f64::EPSILON;
    for ((row, expected), variable) in initial.iter().zip(formulas).zip(EulerVariable::ALL) {
        let found = cell.read(row);
        let error = (found - expected).abs();
        assert!(
            error <= allowed,
            "{wave:?}, {cell:?}: the {variable} {found} is {expected}, off by {error:e}",
        );
    }
}

// Goal: the feet of the simple wave's characteristics converge within their named limit and with
// room, and are feet. Method: at every edge of every N the bisection of a bracket of t b = 3/32
// takes at most 47 steps to 2⁻⁵⁰, below the limit of 64; the foot satisfies ξ + t s(ξ) = x within
// `EULER_SIMPLE_WAVE_FOOT_ROUNDING` ε. The other two waves, of a uniform speed, take no step, and
// their feet are x − t.
#[test]
fn the_simple_wave_feet_converge_within_their_iteration_limit() {
    const { assert!(FOOT_ITERATIONS >= 47 + 16, "the limit leaves room") };
    let mut most = 0;
    for cells in super::smooth::RESOLUTIONS {
        for edge in 0..=cells {
            let position = f64::from(edge) / f64::from(cells);
            let point = Point { position, time: END_TIME };
            let speed = SmoothWave::Simple.speed();
            let found = foot(speed, point, FOOT_ITERATIONS);
            let reached = found.position + END_TIME * speed.value(found.position);
            let error = (reached - position).abs();
            let allowed = EULER_SIMPLE_WAVE_FOOT_ROUNDING * f64::EPSILON;
            assert!(error <= allowed, "x = {position}: the foot misses by {error:e}");
            most = most.max(found.iterations);
            for wave in [SmoothWave::Entropy, SmoothWave::Shear] {
                let straight = foot(wave.speed(), point, FOOT_ITERATIONS);
                assert_eq!(straight.iterations, 0, "{wave:?}: a uniform speed needs no step");
                let expected = position - END_TIME;
                assert_eq!(straight.position.to_bits(), expected.to_bits(), "{wave:?}: x − t");
            }
        }
    }
    assert!(most <= 47, "the feet take {most} steps");
    assert!(most >= 40, "and are bisected: {most} steps");
}

// Goal: the bisection's convergence assertion fires for the simple wave, so a limit that is too
// small cannot pass unnoticed (AGENTS.md, non-negotiable 1). Method: ten steps, which leave a
// bracket of 3/32 · 2⁻¹⁰.
#[test]
#[should_panic(expected = "converged within 10 iterations")]
fn the_simple_wave_bisection_fails_its_assertion_with_too_few_iterations() {
    let point = Point { position: 0.5, time: END_TIME };
    let found = foot(SmoothWave::Simple.speed(), point, 10);
    assert!(found.iterations <= 10, "unreachable: the bisection must be refused");
}

/// The conserved variables of the simple wave at `point`, sampled along the
/// characteristic through it: c = 1 + φ(ξ)/16, u = 5 (c − 1), ρ = c⁵ and p = c⁷/γ.
///
/// It asserts that the gas at the foot ξ carries its state to `point` at its own speed u + c, so a
/// wrong speed in `SmoothWave`, which the bisection solves with, fails here.
fn sampled_simple_wave(point: Point) -> [f64; 5] {
    let start = foot(SmoothWave::Simple.speed(), point, FOOT_ITERATIONS);
    let within = start.position.rem_euclid(1.0);
    let product = within * (1.0 - within);
    let sound = 1.0 + product * product;
    let density = sound * sound * sound * sound * sound;
    let pressure = seventh_power(sound) / 1.4;
    assert!(density >= 1.0, "the wave only compresses the gas");
    assert!(sound <= 17.0 / 16.0, "c is at most 17/16, not {sound}");
    let velocity = 5.0 * (sound - 1.0);
    let reached = start.position + point.time * (velocity + sound);
    let error = (reached - point.position).abs();
    let allowed = EULER_SIMPLE_WAVE_FOOT_ROUNDING * f64::EPSILON;
    assert!(error <= allowed, "{point:?}: u + c carries the foot elsewhere, off by {error:e}");
    State { density, velocity: [velocity, 0.0, 0.0], pressure }.conserved()
}

/// The integral over [0, 1] of Σ `coefficients[j]` (φ/16)ʲ, from ∫ (φ/16)ʲ = ((2j)!)²/(4j + 1)!.
fn polynomial_total(coefficients: &[f64]) -> f64 {
    assert!(coefficients.len() <= 8, "powers up to 7");
    let mut moment = 1.0;
    let mut total = 0.0;
    for (coefficient, power) in coefficients.iter().zip(0_u32..) {
        total += coefficient * moment;
        let [one, two] = [2 * power + 1, 2 * power + 2].map(f64::from);
        let below = [4 * power + 2, 4 * power + 3, 4 * power + 4, 4 * power + 5].map(f64::from);
        moment = moment * (one * one * two * two) / below.into_iter().product::<f64>();
    }
    assert!(total >= 0.0, "no coefficient is negative");
    total
}

// Goal: the closed-form averages of the simple wave are those of the solution that its
// characteristics carry, so a wrong profile, speed, foot, Jacobian or product is caught. Method: on
// every cell of N = 64, 128 and 256 at t = 0, ⅛ and ¼, composite Simpson with step h = Δx/32 on the
// solution sampled along the characteristics of speed u + c, whose error is at most
// `EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT` h⁴ (the kink, at x = t, lies on a cell edge); and the
// totals, which the periodic wave keeps, are those of the initial polynomials in φ/16, from the
// moments of φ.
#[test]
fn simple_wave_averages_match_a_quadrature_of_the_characteristic_solution() {
    let density = [1.0, 5.0, 10.0, 10.0, 5.0, 1.0];
    let momentum = [0.0, 5.0, 25.0, 50.0, 50.0, 25.0, 5.0];
    let pressure = [1.0, 7.0, 21.0, 35.0, 35.0, 21.0, 7.0, 1.0].map(|part| part / 0.56);
    let motion = [0.0, 0.0, 12.5, 62.5, 125.0, 125.0, 62.5, 12.5];
    let energy = polynomial_total(&pressure) + polynomial_total(&motion);
    let totals = [polynomial_total(&density), polynomial_total(&momentum), 0.0, 0.0, energy];
    for count in super::smooth::RESOLUTIONS {
        for time in [0.0, 0.5 * END_TIME, END_TIME] {
            let averages = exact_smooth_averages(SmoothWave::Simple, CellCount::new(count), time);
            for index in 0..count {
                matches_simpson(&averages, GridCell { index, count }, time);
            }
            for (row, total) in averages.iter().zip(totals) {
                let mean = sum_compensated(row.iter().copied()) / f64::from(count);
                assert!(
                    (mean - total).abs() <= EULER_SMOOTH_AVERAGE_ROUNDING * f64::EPSILON,
                    "N = {count}, t = {time}: the total {mean} is {total}",
                );
            }
        }
    }
}

/// Asserts that the simple wave's `averages` at `time` in `cell` are the composite
/// Simpson rule on 32 intervals of the sampled solution.
fn matches_simpson(averages: &[Box<[f64]>; 5], cell: GridCell, time: f64) {
    let nodes = 32.0 * f64::from(cell.count);
    let mut quadrature = [0.0; 5];
    for node in 0..=32_u32 {
        let weight = match node {
            0 | 32 => 1.0,
            inner if inner.is_multiple_of(2) => 2.0,
            _ => 4.0,
        };
        let sampled = sampled_simple_wave(Point {
            position: f64::from(32 * cell.index + node) / nodes,
            time,
        });
        for (total, part) in quadrature.iter_mut().zip(sampled) {
            *total += weight / 96.0 * part;
        }
    }
    let step = nodes.recip();
    assert!(quadrature[0] >= 1.0, "the weights add up to 1, and ρ is at least 1");
    let simpson = EULER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT * (step * step) * (step * step);
    let allowed = simpson + EULER_SMOOTH_AVERAGE_ROUNDING * f64::from(cell.count) * f64::EPSILON;
    for (row, expected) in averages.iter().zip(quadrature) {
        let found = cell.read(row);
        let error = (found - expected).abs();
        assert!(
            error <= allowed,
            "{cell:?}, t = {time}: {found} is {expected}, off by {error:e}, more than {allowed:e}",
        );
    }
}

/// Asserts that the control `S` with `properties` and `solver` passes every check they select: the
/// generic and the boundary ones, those against the exact Riemann solutions, and those on the
/// smooth waves.
fn passes_every_smooth_check<S: EulerScheme>(properties: &Properties, solver: RiemannSolver) {
    let ceilings = if properties.formal_order == 1 { 1 } else { 3 };
    let selected = smooth_checks(properties, solver);
    assert_eq!(selected.len(), 3 + ceilings, "the order on three waves, and the ceilings");
    let report = run_euler_checks::<S>(&checks(properties), &cases());
    let exact = check_euler_exact::<S>(properties);
    let smooth = check_euler_smooth::<S>(properties, solver);
    let lines: Vec<String> = report
        .failures()
        .iter()
        .map(ToString::to_string)
        .chain(exact.iter().chain(&smooth).map(ToString::to_string))
        .collect();
    let method = properties.method;
    assert!(lines.is_empty(), "{method} with {solver:?} fails:\n{}", lines.join("\n"));
}

/// The one Euler row of `crate::combinations::TABLE` of `method` with the Riemann solver of `F`.
fn row_with<F: Solver>(method: Method) -> &'static Row {
    let name = match F::SOLVER {
        RiemannSolver::Llf => "LLF",
        RiemannSolver::Hlle => "HLLE",
        RiemannSolver::Hllc => "HLLC",
    };
    let mut rows = TABLE.iter().filter(|row| {
        let ours = row.properties.method == method && row.combination.riemann_solver == name;
        row.properties.system == System::Euler && ours
    });
    let row = rows.next().expect("every control has its row");
    assert!(rows.next().is_none(), "{method} with {name} has one row");
    assert_eq!(row.combination.system, "Euler", "{}: its name says Euler", row.combination);
    let Combination { reconstruction, integrator, .. } = row.combination;
    let spelled = format!("{reconstruction} with {integrator}");
    assert_eq!(spelled, method.to_string(), "{}: its name is its method's", row.combination);
    row
}

/// Runs the control `S`, of `method` with the Riemann solver of `F`, against every check that the
/// properties of its one Euler row select, and returns 1, the rows it served.
fn holds_on_its_row<S: EulerScheme, F: Solver>(method: Method) -> u32 {
    let row = row_with::<F>(method);
    assert!(COURANT_NUMBER < row.courant_limit, "{}: the runs' ν", row.combination);
    let order = if method == Method::DonorCellForwardEuler { 1 } else { 2 };
    assert_eq!(row.properties.formal_order, order, "{}: its method's order", row.combination);
    passes_every_smooth_check::<S>(&row.properties, F::SOLVER);
    1
}

/// Asserts that `served` rows are all the Euler rows of `method` in `crate::combinations::TABLE`,
/// so a row that the family of `method` gains without a control fails here.
fn serves_its_family(method: Method, served: u32) {
    let family = TABLE
        .iter()
        .filter(|row| row.properties.system == System::Euler && row.properties.method == method);
    let rows: u32 = family.map(|_| 1).sum();
    assert!(rows > 0, "{method} has Euler rows");
    assert_eq!(rows, served, "every Euler row of {method} has its control");
}

/// Runs the donor-cell controls, one per Riemann solver, against their rows, which are all the
/// Euler rows of the method.
fn donor_cell_holds() {
    let method = Method::DonorCellForwardEuler;
    let served = holds_on_its_row::<DonorCell<Llf>, Llf>(method)
        + holds_on_its_row::<DonorCell<Hlle>, Hlle>(method)
        + holds_on_its_row::<DonorCell<Hllc>, Hllc>(method);
    serves_its_family(method, served);
}

/// Runs the controls of PLM with `L` and `I`, one per Riemann solver, against their rows, which are
/// all the Euler rows of the method.
fn plm_holds<L: Slope, I: Stages>() {
    let method = method_of::<L, I>();
    let served = holds_on_its_row::<Plm<L, I, Llf>, Llf>(method)
        + holds_on_its_row::<Plm<L, I, Hlle>, Hlle>(method)
        + holds_on_its_row::<Plm<L, I, Hllc>, Hllc>(method);
    serves_its_family(method, served);
}

// Goal: every Euler row's claims hold on `reference`'s own scheme of the row's method and Riemann
// solver at the runs' Courant number, and the scheme keeps every state admissible, so a row that
// claims too much fails before the solver exists. Method: the seven tests named
// `every_euler_row_of_*_holds_on_its_control`, one per method, run the 21 controls: each finds the
// one Euler row of `crate::combinations::TABLE` with its method and Riemann solver, and runs
// against every check that the row's own properties select: the generic and the boundary ones,
// those against the exact Riemann solutions, outflow among them, and those on the smooth waves.
// Each of the seven fails if its method has a row without a control. This test runs no control. It
// fails if an Euler row is of a method that the list below does not name, or names twice; the list
// is kept in step with the seven tests by hand, so a method joins it together with its test. They
// are seven tests because one that calls all 21 controls reaches about as many function instances
// as `nami_recursion` searches.
#[test]
fn every_euler_row_holds_on_its_control() {
    let tested = [
        Method::DonorCellForwardEuler,
        method_of::<Minmod, Rk2>(),
        method_of::<Minmod, Rk3>(),
        method_of::<VanLeer, Rk2>(),
        method_of::<VanLeer, Rk3>(),
        method_of::<Central, Rk2>(),
        method_of::<Central, Rk3>(),
    ];
    let rows = TABLE.iter().filter(|row| row.properties.system == System::Euler);
    let mut count = 0_u32;
    for row in rows {
        let tests = tested.iter().filter(|method| **method == row.properties.method).count();
        assert_eq!(tests, 1, "{}: list its method once, and add its test", row.combination);
        count += 1;
    }
    assert_eq!(count, 21, "three Riemann solvers for each of the seven methods");
}

// Goal and method: `every_euler_row_holds_on_its_control`, for donor cell with forward Euler.
#[test]
fn every_euler_row_of_donor_cell_holds_on_its_control() {
    donor_cell_holds();
}

// Goal and method: `every_euler_row_holds_on_its_control`, for PLM with minmod and SSP-RK2.
#[test]
fn every_euler_row_of_minmod_and_rk2_holds_on_its_control() {
    plm_holds::<Minmod, Rk2>();
}

// Goal and method: `every_euler_row_holds_on_its_control`, for PLM with minmod and SSP-RK3.
#[test]
fn every_euler_row_of_minmod_and_rk3_holds_on_its_control() {
    plm_holds::<Minmod, Rk3>();
}

// Goal and method: `every_euler_row_holds_on_its_control`, for PLM with van Leer's limiter and
// SSP-RK2.
#[test]
fn every_euler_row_of_van_leer_and_rk2_holds_on_its_control() {
    plm_holds::<VanLeer, Rk2>();
}

// Goal and method: `every_euler_row_holds_on_its_control`, for PLM with van Leer's limiter and
// SSP-RK3.
#[test]
fn every_euler_row_of_van_leer_and_rk3_holds_on_its_control() {
    plm_holds::<VanLeer, Rk3>();
}

// Goal and method: `every_euler_row_holds_on_its_control`, for PLM with MC and SSP-RK2.
#[test]
fn every_euler_row_of_central_and_rk2_holds_on_its_control() {
    plm_holds::<Central, Rk2>();
}

// Goal and method: `every_euler_row_holds_on_its_control`, for PLM with MC and SSP-RK3.
#[test]
fn every_euler_row_of_central_and_rk3_holds_on_its_control() {
    plm_holds::<Central, Rk3>();
}

/// Asserts that the rows of the method of `properties` with each Riemann solver claim `properties`,
/// and so select the checks that these select.
fn rows_claim(properties: &Properties) {
    let method = properties.method;
    let rows = [row_with::<Llf>(method), row_with::<Hlle>(method), row_with::<Hllc>(method)];
    for row in rows {
        assert_eq!(row.properties, *properties, "{} claims this", row.combination);
    }
    assert_eq!(properties.boundaries.len(), 2, "{method} runs with both boundary types");
}

// Goal: every check that a row of order 1 or 2 runs passes a correct scheme, so a ceiling, an order
// or a margin that fails everything is caught, and the controls keep every state admissible.
// Method: the claims written out in this file are those of the rows, for each method and Riemann
// solver, so the tests that `every_euler_row_holds_on_its_control` names run the 21 controls of
// donor cell and PLM against every check of these very properties, not a second time here. Donor
// cell with Godunov's flux has no row and runs here, under the ceiling of HLLC, whose dissipation
// on a contact it shares.
#[test]
fn every_smooth_control_passes_every_check_of_its_properties() {
    rows_claim(&DONOR_CELL);
    rows_claim(&plm_properties::<Minmod, Rk2>());
    rows_claim(&plm_properties::<Minmod, Rk3>());
    rows_claim(&plm_properties::<VanLeer, Rk2>());
    rows_claim(&plm_properties::<VanLeer, Rk3>());
    rows_claim(&plm_properties::<Central, Rk2>());
    rows_claim(&plm_properties::<Central, Rk3>());
    passes_every_smooth_check::<DonorCell<Godunov>>(&DONOR_CELL, Hllc::SOLVER);
}

/// The averages of the control `S` at the end of `run`, one row per variable.
fn smooth_averages_of<S: EulerScheme>(run: SmoothRun) -> [Box<[f64]>; 5] {
    let averages = run.evolve::<S>().unwrap_or_else(|message| panic!("a control fails: {message}"));
    assert_eq!(averages.len(), 5 * run.cells().to_usize(), "five averages per cell");
    EulerVariable::ALL.map(|variable| euler_row(&averages, variable).into())
}

/// Asserts that the ceilings of the rows with `properties` and each of `solvers` on `wave` fail the
/// control `S` at every N, with an `ERROR` line that names the check and the run.
fn fails_every_ceiling<S: EulerScheme>(
    properties: &Properties,
    solvers: &[RiemannSolver],
    wave: SmoothWave,
) {
    let (formal_order, method) = (properties.formal_order, properties.method);
    assert!(!solvers.is_empty(), "at least one row");
    for cells in super::smooth::RESOLUTIONS {
        let run = SmoothRun::new(wave, cells);
        let averages = smooth_averages_of::<S>(run);
        for solver in solvers.iter().copied() {
            let check = EulerCheck::ErrorCeiling { wave, formal_order, method, solver };
            assert!(smooth_checks(properties, solver).contains(&check), "the row selects {check}");
            let failure = ceiling_verdict(check, run, averages.each_ref().map(|row| &**row))
                .expect_err("the negative control is above the ceiling at every N");
            let line = failure.to_string();
            let prefix = format!("ERROR error-ceiling: {}, N = {cells}", wave.label());
            assert!(line.starts_with(&prefix), "the line names the check and the run: {line}");
            assert!(line.contains("above the ceiling"), "and why it fails: {line}");
        }
    }
}

/// Asserts that twice the dissipation of the flux `F` fails its row's ceiling at every N, through
/// the entry that a row's checks run too, which passes the flux as it is.
fn doubled_fails<F: Solver>() {
    type Doubled<F> = DonorCell<DoubleDissipation<F>>;
    let (wave, solver) = (SmoothWave::Entropy, F::SOLVER);
    fails_every_ceiling::<Doubled<F>>(&DONOR_CELL, &[solver], wave);
    let Properties { formal_order, method, .. } = DONOR_CELL;
    let check = EulerCheck::ErrorCeiling { wave, formal_order, method, solver };
    let failure = run_exact_check::<Doubled<F>>(check).expect_err("twice the dissipation fails");
    assert_eq!(failure.check, check, "it fails as itself: {failure}");
    assert_eq!(run_exact_check::<DonorCell<F>>(check), Ok(()), "{solver:?} itself passes");
}

// Goal: each derived order-1 ceiling catches a scheme that converges at the right order with too
// large an error (ADR-0007). Method: donor cell with twice the dissipation β of each flux's
// modified equation fails the entropy wave's ceiling at N = 64, 128 and 256, and the flux itself
// passes.
#[test]
fn twice_the_dissipation_fails_each_order_one_ceiling() {
    doubled_fails::<Llf>();
    doubled_fails::<Hlle>();
    doubled_fails::<Hllc>();
    let selected = smooth_checks(&DONOR_CELL, RiemannSolver::Llf);
    let ceilings = selected.iter().filter(|check| check.name() == "error-ceiling").count();
    assert_eq!(ceilings, 1, "order 1 has a ceiling on the entropy wave alone");
}

/// Asserts that PLM with `L` and `I` of a gas of γ = 5/3 fails the simple wave's ceiling of the row
/// with each Riemann solver.
fn wrong_gas_fails<L: Slope, I: Stages>() {
    let properties = plm_properties::<L, I>();
    assert_eq!(properties.formal_order, 2, "PLM is of order 2");
    let solvers = [RiemannSolver::Llf, RiemannSolver::Hlle, RiemannSolver::Hllc];
    fails_every_ceiling::<Plm<L, I, WrongGasLlf>>(&properties, &solvers, SmoothWave::Simple);
}

// Goal: the simple wave's ceilings catch a scheme of another gas, which conserves and converges, to
// the wrong solution. Method: PLM with γ = 5/3 for 7/5, with each limiter and integrator, fails the
// ceiling of the row with each Riemann solver at every N; the controls of the problem's gas pass
// them (the tests `every_euler_row_of_*_holds_on_its_control`).
#[test]
fn a_control_with_the_wrong_gamma_fails_the_simple_wave_ceilings() {
    wrong_gas_fails::<Minmod, Rk2>();
    wrong_gas_fails::<Minmod, Rk3>();
    wrong_gas_fails::<VanLeer, Rk2>();
    wrong_gas_fails::<VanLeer, Rk3>();
    wrong_gas_fails::<Central, Rk2>();
    wrong_gas_fails::<Central, Rk3>();
    const { assert!(WrongGasLlf::GAMMA > 1.6, "the control's gas is another") };
}

/// Asserts that the control `S`, which leaves the transverse momenta as they were, fails every
/// check on the shear wave that a row with `properties` and `solver` runs, and no other on the
/// smooth waves.
fn fails_the_shear_wave_alone<S: EulerScheme>(properties: &Properties, solver: RiemannSolver) {
    let on_the_shear_wave = |check: &EulerCheck| match *check {
        EulerCheck::Order { wave, .. } | EulerCheck::ErrorCeiling { wave, .. } => {
            wave == SmoothWave::Shear
        }
        EulerCheck::MovedCorrectly | EulerCheck::ShockPosition | EulerCheck::Outflow => false,
    };
    let selected = smooth_checks(properties, solver);
    let expected: Vec<EulerCheck> = selected.iter().copied().filter(on_the_shear_wave).collect();
    assert_eq!(expected.len(), usize::from(properties.formal_order), "the order, and a ceiling");
    assert!(selected.len() > expected.len(), "the other waves have checks that must pass");
    let failures = check_euler_smooth::<S>(properties, solver);
    let failed: Vec<EulerCheck> = failures.iter().map(|failure| failure.check).collect();
    assert_eq!(failed, expected, "{} with {solver:?}: {failures:?}", properties.method);
    let ran = failures.iter().all(|failure| failure.message.contains("L1 error"));
    assert!(ran, "each run ends, and its error is too large: {failures:?}");
}

// Goal: the shear wave catches a scheme that never updates ρv and ρw, which passes the checks on
// the Riemann problems as donor cell (`EULER_MOVED_CORRECTLY_RATIO`). Method: donor cell with each
// of the four fluxes, and PLM with minmod, whose order and ceilings are the loosest, under SSP-RK2
// with each of its three; the two momenta are put back after each step. Each fails the observed
// order on the shear wave, PLM its ceiling there too, and none fails a check on the other two
// waves, where ρv and ρw are 0.
#[test]
fn a_scheme_that_leaves_the_transverse_momenta_fails_on_the_shear_wave_alone() {
    type StillDonor<F> = Stepping<StillAcross<Donor<F, AsDeclared>>>;
    type StillPlm<F> = Stepping<StillAcross<Linear<Minmod, Rk2, F>>>;
    fails_the_shear_wave_alone::<StillDonor<Llf>>(&DONOR_CELL, Llf::SOLVER);
    fails_the_shear_wave_alone::<StillDonor<Hlle>>(&DONOR_CELL, Hlle::SOLVER);
    fails_the_shear_wave_alone::<StillDonor<Hllc>>(&DONOR_CELL, Hllc::SOLVER);
    fails_the_shear_wave_alone::<StillDonor<Godunov>>(&DONOR_CELL, Hllc::SOLVER);
    let second = plm_properties::<Minmod, Rk2>();
    assert_eq!(second.formal_order, 2, "PLM is of order 2");
    fails_the_shear_wave_alone::<StillPlm<Llf>>(&second, Llf::SOLVER);
    fails_the_shear_wave_alone::<StillPlm<Hlle>>(&second, Hlle::SOLVER);
    fails_the_shear_wave_alone::<StillPlm<Hllc>>(&second, Hllc::SOLVER);
}

/// Asserts that the control `S`, claimed to be of `formal_order` with `method`, fails the observed
/// order on `wave`, with an `ERROR` line that names the wave.
fn fails_the_order<S: EulerScheme>(wave: SmoothWave, formal_order: u8, method: Method) {
    let check = EulerCheck::Order { wave, formal_order, method };
    let failure = run_exact_check::<S>(check).expect_err("a scheme below its claimed order fails");
    assert_eq!(failure.check, check, "it fails as itself: {failure}");
    let line = failure.to_string();
    let prefix = format!("ERROR order: {}: L1 errors", wave.label());
    assert!(line.starts_with(&prefix), "the line names the check and the wave: {line}");
}

// Goal: the observed-order check catches a scheme below the order it claims, with each of its three
// ratios: first order's, minmod's second order's and the other limiters' second order's. Method: on
// each wave the no-op, of order 0, fails a first-order claim, and donor cell with HLLC, of order 1,
// a second-order claim with minmod, van Leer and MC. And PLM with minmod, whose shortfall δ is the
// larger, fails MC's claim on the entropy wave, which tells the two second-order ratios apart. The
// controls pass their own claims (the tests `every_euler_row_of_*_holds_on_its_control`).
#[test]
fn a_scheme_below_its_claimed_order_fails_the_order_check() {
    for wave in SmoothWave::ALL {
        fails_the_order::<Rusanov<KeepsAverages>>(wave, 1, Method::DonorCellForwardEuler);
        fails_the_order::<DonorCell<Hllc>>(wave, 2, method_of::<Minmod, Rk2>());
        fails_the_order::<DonorCell<Hllc>>(wave, 2, method_of::<VanLeer, Rk2>());
        fails_the_order::<DonorCell<Hllc>>(wave, 2, method_of::<Central, Rk3>());
    }
    let central = method_of::<Central, Rk2>();
    fails_the_order::<Plm<Minmod, Rk2, Llf>>(SmoothWave::Entropy, 2, central);
    assert_ne!(central, method_of::<Minmod, Rk2>(), "MC's claim is not minmod's");
}

// Goal: a claimed order with no observed-order reference fails, rather than passing unchecked.
// Method: order 3 for PLM with MC and SSP-RK3, and order 2 for donor cell, each fail the check on
// every wave with the message that names the missing reference.
#[test]
fn an_order_without_a_reference_fails() {
    let claims = [(3, method_of::<Central, Rk3>()), (2, Method::DonorCellForwardEuler)];
    for wave in SmoothWave::ALL {
        for (formal_order, method) in claims {
            let check = EulerCheck::Order { wave, formal_order, method };
            let failure = run_exact_check::<DonorCell<Hllc>>(check)
                .expect_err("an order without a reference fails");
            assert_eq!(failure.check, check, "{failure}");
            let line = failure.to_string();
            assert!(line.contains("no observed-order reference"), "the line says why: {line}");
        }
    }
}

/// Asserts that the public ceiling of the row with `properties` and `solver` passes the averages
/// of `S` on `run`, and fails them with a density missing.
fn public_ceiling_passes<S: EulerScheme>(
    properties: &Properties,
    solver: RiemannSolver,
    run: SmoothRun,
) {
    let averages = smooth_averages_of::<S>(run);
    let rows = averages.each_ref().map(|row| &**row);
    let judge = |given: [&[f64]; 5]| error_ceiling_on_averages(properties, solver, run, given);
    assert_eq!(judge(rows), Ok(()), "{run:?}");
    let [density, along_x, along_y, along_z, energy] = rows;
    let short = [&density[1..], along_x, along_y, along_z, energy];
    assert!(judge(short).is_err(), "{run:?}: a density is missing");
}

// Goal: the public error ceiling judges a program's own output as the check judges a scheme's: it
// passes a correct run, and fails one with a wrong amplitude, one with an average missing, and a
// wave for which the row has no ceiling. Method: donor cell and PLM with HLLC pass at every N; the
// exact entropy wave with its bump of the density a quarter too high, at the same u and p, fails.
#[test]
fn the_public_error_ceiling_passes_a_control_and_fails_a_wrong_amplitude() {
    let second = plm_properties::<VanLeer, Rk2>();
    let solver = RiemannSolver::Hllc;
    for cells in super::smooth::RESOLUTIONS {
        let run = SmoothRun::new(SmoothWave::Entropy, cells);
        public_ceiling_passes::<DonorCell<Hllc>>(&DONOR_CELL, solver, run);
        for wave in SmoothWave::ALL {
            let each = SmoothRun::new(wave, cells);
            public_ceiling_passes::<Plm<VanLeer, Rk2, Hllc>>(&second, solver, each);
        }
        let [exact, _, still, _, _] = run.exact();
        let density: Box<[f64]> = exact.iter().map(|own| 1.0 + 1.25 * (own - 1.0)).collect();
        let energy: Box<[f64]> = density.iter().map(|own| 2.5 + 0.5 * own).collect();
        let wrong = [&*density, &*density, &*still, &*still, &*energy];
        for properties in [&DONOR_CELL, &second] {
            let failure = error_ceiling_on_averages(properties, solver, run, wrong)
                .expect_err("a quarter more amplitude is above the ceiling");
            assert_eq!(failure.check.name(), "error-ceiling", "it fails as itself: {failure}");
        }
        let sheared = SmoothRun::new(SmoothWave::Shear, cells);
        let truth = sheared.exact();
        let rows = truth.each_ref().map(|row| &**row);
        let none = error_ceiling_on_averages(&DONOR_CELL, solver, sheared, rows)
            .expect_err("order 1 has no ceiling on the shear wave");
        assert!(none.message.contains("no error ceiling"), "it says so: {none}");
    }
}
