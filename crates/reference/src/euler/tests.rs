//! The self-tests of `crate::euler`: the star states against Toro's table; the iterations' limits;
//! the exact averages against a quadrature and their totals; every positive control against every
//! check of its properties; and each negative control against the check that targets it.

use std::panic::catch_unwind;

use base::index::CellCount;

use super::controls::{
    AsDeclared, DonorCell, Ends, Face, Flux, Godunov, Hllc, Hlle, Llf, PeriodicHigh, PeriodicLow,
    ReflectingHigh, ReflectingLow,
};
use super::exact::{
    NEWTON_ITERATIONS_MAX, Piece, Riemann, SEVENTH_ROOT_ARGUMENT_MAX, SEVENTH_ROOT_ARGUMENT_MIN,
    Solution, State, component, exact_cell_averages, larger, seventh_power, seventh_root,
    seventh_root_within, star_pressure,
};
use super::{
    EulerCheck, EulerFailure, Flow, ISOLATED_SHOCKS, RESOLUTIONS, RiemannProblem, Run, cases,
    check_euler_exact, checks, exact_checks, moved_correctly_on_averages, outflow_verdict,
    run_exact_check, shock_errors, verdict,
};
use crate::checks::euler::{root_within, square_root};
use crate::checks::invariants::sum_compensated;
use crate::checks::rusanov::{KeepsAverages, PrimitiveUpdate, Rusanov, Sound, WrongGas};
use crate::checks::{Check, run_euler_checks};
use crate::contract::{
    Boundary, EulerScheme, EulerVariable, Method, Properties, System, euler_row,
};
use crate::thresholds::{EULER_EXACT_AVERAGE_ROUNDING, EULER_SHOCK_POSITION_TOLERANCE};

/// The properties of a donor-cell Euler row that runs with both boundary types.
const DONOR_CELL: Properties = Properties {
    system: System::Euler,
    formal_order: 1,
    monotone: false,
    tvd: false,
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
