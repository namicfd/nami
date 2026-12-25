//! The self-tests of `crate::shallow_water`: the star states and the outer wave speeds against the
//! published tables, and the dam break against Stoker's polynomial; the iteration's limit; the
//! exact averages against a quadrature and their totals; every positive control against every check
//! of its properties; and each negative control against the check that targets it.

use base::index::CellCount;

use super::controls::{DonorCell, Face, Flux, Godunov, HalfGravity, Hlle, Llf, Still};
use super::exact::{
    GRAVITY, Riemann, STAR_ITERATIONS_MAX, Solution, State, component, exact_cell_averages,
    exact_flux, rarefaction_depth, star_depth,
};
use super::{
    Flow, ISOLATED_SHOCKS, RESOLUTIONS, RiemannProblem, Run, ShallowWaterCheck,
    ShallowWaterFailure, cases, check_shallow_water_exact, checks, exact_checks,
    moved_correctly_on_averages, outflow_verdict, run_exact_check, verdict,
};
use crate::checks::euler::square_root;
use crate::checks::invariants::sum_compensated;
use crate::checks::{Check, run_shallow_water_checks};
use crate::contract::{
    Boundary, Method, Properties, ShallowWaterScheme, ShallowWaterVariable, System,
    shallow_water_row,
};
use crate::euler::controls::{Ends, ReflectingHigh, ReflectingLow};
use crate::euler::exact::{Piece, larger};
use crate::thresholds::{SHALLOW_WATER_ANCHOR_UNIT, SHALLOW_WATER_EXACT_AVERAGE_ROUNDING};

/// The properties of a donor-cell shallow water row, which runs with both boundary types and keeps
/// a lake at rest.
const DONOR_CELL: Properties = Properties {
    system: System::ShallowWater,
    formal_order: 1,
    monotone: false,
    tvd: false,
    well_balanced: true,
    method: Method::DonorCellForwardEuler,
    boundaries: &[Boundary::Periodic, Boundary::Outflow],
};

/// One of the anchor's five tests.
#[derive(Clone, Copy, Debug)]
struct Anchor {
    /// The depth and the velocity on the left, then on the right.
    states: [[f64; 2]; 2],
    /// The star depth and velocity of Table 10.
    star: [f64; 2],
    /// The exact outer wave speeds: `S_L` of Table 12 and `S_R` of Table 11.
    speeds: [f64; 2],
}

/// Tables 10 to 12 of Toro, Müller and Siviglia (arXiv:2005.04898), tests 1 to 5, as printed.
const ANCHORS: [Anchor; 5] = [
    Anchor { states: [[1.0, 0.0], [0.7, 0.0]], star: [0.8430, 0.5121], speeds: [-3.1305, 3.0177] },
    Anchor {
        states: [[0.001, 0.0], [1.0, 0.0]],
        star: [0.0668, -4.6424],
        speeds: [-4.7130, 3.1305],
    },
    Anchor { states: [[1.0, 3.0], [0.5, 0.0]], star: [1.1671, 2.4959], speeds: [-0.5204, 4.3667] },
    Anchor {
        states: [[1.0, 100.0], [0.5, 0.0]],
        star: [19.0839, 58.9340],
        speeds: [56.6632, 60.5197],
    },
    Anchor { states: [[1.0, -5.0], [1.0, 5.0]], star: [0.0406, 0.0], speeds: [-8.1305, 8.1305] },
];

impl Anchor {
    /// The Riemann problem of the test, parted at 0.
    fn riemann(&self) -> Riemann {
        let [left, right] =
            self.states.map(|[depth, normal]| State { depth, velocity: [normal, 0.0] });
        assert_ne!(left, right, "the states differ");
        Riemann { left, right, origin: 0.0 }
    }
}

/// A value as a table prints it.
#[derive(Clone, Copy, Debug)]
struct Printed(f64);

/// Asserts that `solved` is `printed` but for one unit of its last digit.
fn is_printed(solved: f64, Printed(printed): Printed, name: &str) {
    let error = (solved - printed).abs();
    assert!(solved.is_finite(), "{name} is finite");
    assert!(error <= SHALLOW_WATER_ANCHOR_UNIT, "{name}: {solved} is printed as {printed}");
}

// Goal: the solver's star states and waves are the published ones, so a wrong wave function,
// iteration or end state is caught (ADR-0007, point 3: the anchor lies outside the agent swarm).
// Method: h*, u* and both outer wave speeds of the five tests lie within one unit of the last
// digit of Tables 10 to 12, and four of the tests are the data of the runs' problems.
//
// Test 4's u* is left out by name. The table prints 58.9340, and the exact value of its data is
// 58.934100, 1.003 units off: with test 1, it shows that Table 10 does not round consistently. A
// wider tolerance for all twenty values would hide more than this one shows. Test 4's outer speeds,
// which rest on its h* alone, are held.
#[test]
fn the_star_states_and_outer_speeds_match_the_published_tables() {
    for (anchor, test) in ANCHORS.iter().zip(1_u32..) {
        let solution = Solution::new(anchor.riemann());
        let [star, _] = solution.stars();
        let [depth, normal] = anchor.star.map(Printed);
        is_printed(star.depth, depth, &format!("h* of test {test}"));
        if test != 4 {
            is_printed(star.velocity[0], normal, &format!("u* of test {test}"));
        }
        let ([slowest, .., fastest], [lower, upper]) =
            (solution.speeds(), anchor.speeds.map(Printed));
        is_printed(slowest, lower, &format!("S_L of test {test}"));
        is_printed(fastest, upper, &format!("S_R of test {test}"));
    }
    let [dam_break, bore, shocks, _, rarefactions] = ANCHORS.map(|anchor| anchor.riemann());
    for (problem, anchor) in [
        (RiemannProblem::DamBreak, dam_break),
        (RiemannProblem::NearDryBore, bore),
        (RiemannProblem::TwoShocks, shocks),
        (RiemannProblem::TwoRarefactions, rarefactions),
    ] {
        let run = Riemann { origin: 0.0, ..problem.riemann() };
        assert_eq!(run, anchor, "{problem:?} has its test's data");
    }
}

/// Stoker's polynomial of the dam break between the depths `deep` and `shallow` at the celerity of
/// the depth `depth`, as SWASHES (arXiv:1110.0288) § 4.1.1 prints it: −8 g `h_r` `c_m`² (√(g `h_l`)
/// − `c_m`)² + (`c_m`² − g `h_r`)² (`c_m`² + g `h_r`).
fn stokers_polynomial([deep, shallow]: [f64; 2], depth: f64) -> f64 {
    let (celerity, low) = (square_root(GRAVITY * depth), GRAVITY * shallow);
    let square = celerity * celerity;
    let fall = square_root(GRAVITY * deep) - celerity;
    let rise = square - low;
    assert!(fall > 0.0, "the rarefaction lowers the water");
    assert!(rise > 0.0, "the shock raises it");
    -8.0 * low * square * (fall * fall) + rise * rise * (square + low)
}

// Goal: a second source agrees with the star state of the dam break, in another form of the
// equations, whose root the solver does not look for. Method: Stoker's polynomial changes its sign
// between the two depths that lie `SHALLOW_WATER_EXACT_AVERAGE_ROUNDING` ε below and above the
// solver's h*, the rounding bound of a state. The polynomial's slope there makes its change over
// that bracket some 50 times its own rounding.
#[test]
fn the_dam_break_satisfies_stokers_polynomial() {
    let dam_break = RiemannProblem::DamBreak.riemann();
    let depths = [dam_break.left.depth, dam_break.right.depth];
    let [State { depth, .. }, _] = Solution::new(dam_break).stars();
    let margin = SHALLOW_WATER_EXACT_AVERAGE_ROUNDING * f64::EPSILON;
    let [below, above] =
        [depth - margin, depth + margin].map(|near| stokers_polynomial(depths, near));
    assert!(below < 0.0, "the polynomial is {below:e} below h*");
    assert!(above > 0.0, "the polynomial is {above:e} above h*");
}

// Goal: Newton's method converges on every problem and test within its named limit and with room,
// and the mirrored problem has the mirrored star state, bit for bit, as Godunov's flux needs.
// Method: the iterations of each problem, of the anchor's tests and of their mirror images are at
// most 6, as `STAR_ITERATIONS_MAX` says, below the limit of 32.
#[test]
fn the_star_depth_converges_within_its_limit() {
    const { assert!(STAR_ITERATIONS_MAX >= 12, "twice the iterations that the problems take") };
    let problems = RiemannProblem::ALL.map(RiemannProblem::riemann);
    for riemann in problems.into_iter().chain(ANCHORS.map(|anchor| anchor.riemann())) {
        let Riemann { left, right, origin } = riemann;
        let star = star_depth(left, right, STAR_ITERATIONS_MAX);
        assert!(star.iterations <= 6, "{riemann:?} takes {} iterations", star.iterations);
        let mirrored = Riemann { left: right.mirrored(), right: left.mirrored(), origin };
        let reflected = star_depth(mirrored.left, mirrored.right, STAR_ITERATIONS_MAX);
        assert_eq!(reflected.iterations, star.iterations, "{riemann:?} mirrored takes as many");
        assert_eq!(reflected.depth.to_bits(), star.depth.to_bits(), "{riemann:?}, h*");
        let [one, other] = Solution::new(riemann).stars();
        let [other_mirrored, one_mirrored] = Solution::new(mirrored).stars().map(State::mirrored);
        assert_eq!((one, other), (one_mirrored, other_mirrored), "{riemann:?}, the star states");
    }
}

// Goal: Newton's convergence assertion fires, so a limit that is too small cannot pass unnoticed
// (AGENTS.md, non-negotiable 1). Method: two iterations for the near-dry bore, whose guess lies a
// factor 67 below its star depth.
#[test]
#[should_panic(expected = "converges within 2 iterations")]
fn the_star_depth_fails_its_assertion_with_too_few_iterations() {
    let Riemann { left, right, .. } = RiemannProblem::NearDryBore.riemann();
    let star = star_depth(left, right, 2);
    assert!(star.iterations <= 2, "unreachable: the iteration must be refused");
}

/// The scales `M_k` of the four variables of the solution of `riemann`
/// (`crate::thresholds::SHALLOW_WATER_EXACT_AVERAGE_ROUNDING`), from its four constant states:
/// inside a fan h and |u| + c lie between their values at its ends.
fn scales(riemann: Riemann) -> [f64; 4] {
    let [star_left, star_right] = Solution::new(riemann).stars();
    let states = [riemann.left, star_left, star_right, riemann.right];
    let most = |values: [f64; 4]| values.into_iter().fold(0.0, larger);
    let depth = most(states.map(|state| state.depth));
    let speed = most(states.map(|state| state.velocity[0].abs() + state.celerity()));
    let transverse = most(states.map(|state| state.velocity[1].abs()));
    assert!(depth > 0.0, "a state has water");
    assert!(speed > 0.0, "and so a celerity");
    [depth, depth * speed, depth * transverse, 0.0]
}

// Goal: the closed-form averages inside a rarefaction are the averages of the sampled solution, so
// a wrong antiderivative, frame or fan is caught. Method: on every cell of every problem that lies
// inside a fan, the two-point Gauss rule on the solution sampled at (x − x₀)/t, which is exact for
// it, since h, hu and hv are polynomials in x of degree 2 and 3: the two differ by rounding alone
// (`SHALLOW_WATER_EXACT_AVERAGE_ROUNDING`). All five rarefactions are read.
#[test]
fn fan_averages_match_a_quadrature_of_the_sampled_solution() {
    let mut fans = 0;
    for problem in RiemannProblem::ALL {
        let places = Solution::new(problem.riemann()).places(problem.end_time());
        let [head_left, tail_left, _, tail_right, head_right] = places;
        for (start, end) in [(head_left, tail_left), (tail_right, head_right)] {
            if start < end {
                let read =
                    RESOLUTIONS.map(|cells| fan_matches_quadrature(problem, cells, (start, end)));
                assert!(read.iter().all(|count| *count >= 1), "{problem:?}: whole cells, {read:?}");
                fans += 1;
            }
        }
    }
    assert_eq!(fans, 5, "one fan in three problems, two in one and none in the two shocks");
}

/// Asserts that every exact average of `problem` on `cells` cells inside the fan `fan` is its
/// quadrature, and returns the number of those cells.
fn fan_matches_quadrature(problem: RiemannProblem, cells: u32, fan: (f64, f64)) -> u32 {
    let (time, scale) = (problem.end_time(), f64::from(cells));
    let riemann = problem.riemann();
    let (solution, sizes) = (Solution::new(riemann), scales(riemann));
    let node = square_root(3.0).recip();
    let mut read = 0;
    for cell in 0..cells {
        let (start, end) = (f64::from(cell) / scale, f64::from(cell + 1) / scale);
        if start < fan.0 || end > fan.1 {
            continue;
        }
        let average = solution.average(Piece { start, end, time });
        let [low, high] = [-node, node].map(|side| {
            let place = start.midpoint(end) + 0.5 * side / scale;
            solution.sample((place - riemann.origin) / time).conserved()
        });
        for variable in ShallowWaterVariable::ALL {
            let expected = component(low, variable).midpoint(component(high, variable));
            let found = component(average, variable);
            let allowed = SHALLOW_WATER_EXACT_AVERAGE_ROUNDING
                * f64::EPSILON
                * scale
                * component(sizes, variable);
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
            let places = Solution::new(problem.riemann()).places(time);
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
    for part in 0..4 {
        let expected = start[part] + time * (inflow[part] - outflow[part]);
        let error = (end[part] - expected).abs();
        assert!(
            error <= SHALLOW_WATER_EXACT_AVERAGE_ROUNDING * f64::EPSILON * sizes[part],
            "{riemann:?}, {cells:?}, t = {time}, total {part}: {} is {expected}",
            end[part],
        );
    }
}

/// Asserts that the control with the flux `F` passes every check that `properties` select: the
/// generic and the boundary ones on [`cases`] ([`checks`]), and those against the exact solution.
fn passes_every_check<F: Flux>(properties: &Properties, name: &str) {
    let selected = checks(properties);
    assert!(selected.contains(&Check::Admissible), "admissible states among them");
    assert!(selected.contains(&Check::TranslationInvariance), "and the periodic boundary's check");
    assert!(
        exact_checks(properties).contains(&ShallowWaterCheck::Outflow),
        "and the outflow one's"
    );
    let report = run_shallow_water_checks::<DonorCell<F>>(&selected, &cases());
    let failures = check_shallow_water_exact::<DonorCell<F>>(properties);
    let lines: Vec<String> = report
        .failures()
        .iter()
        .map(ToString::to_string)
        .chain(failures.iter().map(ToString::to_string))
        .collect();
    assert!(lines.is_empty(), "donor cell with {name} fails:\n{}", lines.join("\n"));
}

// Goal: every check passes a correct scheme, so a check that fails everything is caught, and the
// controls keep every depth positive on every problem (the plan's open question 4). Method: donor
// cell with LLF, HLLE and Godunov's flux, against every check their properties select. Godunov's
// claims no lake at rest: `SHALLOW_WATER_LAKE_ROUNDING` counts the roundings of LLF and HLLE, the
// fluxes of the rows, and not those of an iterated star state.
#[test]
fn every_riemann_control_passes_every_check_of_its_properties() {
    passes_every_check::<Llf>(&DONOR_CELL, "LLF");
    passes_every_check::<Hlle>(&DONOR_CELL, "HLLE");
    let unclaimed = Properties { well_balanced: false, ..DONOR_CELL };
    passes_every_check::<Godunov>(&unclaimed, "Godunov's flux");
}

// Goal: Godunov's flux is right where two states part to a dry bed, which its runs of the two
// rarefactions reach at the middle face after three steps, though no average there ever
// dries. Method: two states of the celerity 1 that part at ±3 leave the bed at ξ = 0 dry, and no
// flux; both moved by 2 put ξ = 0 inside the left rarefaction, where u = c = (u_L + 2c_L)/3 = ⅓;
// both moved by 4.5 put it in the left state, whose flux it is; and the reflected faces have the
// same normal momentum flux and the others negated, bit for bit.
#[test]
fn the_exact_flux_over_a_dry_bed_is_that_of_the_side_that_reaches_the_face() {
    let depth = GRAVITY.recip();
    let state = |normal: f64, transverse: f64| State { depth, velocity: [normal, transverse] };
    let pair = |shift: f64| [state(shift - 3.0, 0.5), state(shift + 3.0, -0.25)];
    let [still_left, still_right] = pair(0.0);
    let dry = rarefaction_depth(still_left, still_right);
    assert_eq!(dry.to_bits(), 0.0_f64.to_bits(), "the states open a dry bed");
    let still = exact_flux(still_left, still_right);
    assert_eq!(still.map(f64::to_bits), [0.0_f64.to_bits(); 4], "nothing flows over it");
    let [left, right] = pair(2.0);
    let third = 1.0 / 3.0;
    let middle = State { depth: third * third / GRAVITY, velocity: [third, 0.5] };
    for (found, expected) in exact_flux(left, right).into_iter().zip(middle.flux()) {
        let allowed = SHALLOW_WATER_EXACT_AVERAGE_ROUNDING * f64::EPSILON;
        assert!((found - expected).abs() <= allowed, "inside the fan: {found} is {expected}");
    }
    let [beside, away] = pair(4.5);
    assert_eq!(exact_flux(beside, away), beside.flux(), "the left state's own");
    for (one, other) in [(left, right), (beside, away)] {
        let flux = exact_flux(one, other);
        let mirrored = Godunov::flux(&Face { left: other.mirrored(), right: one.mirrored() });
        assert_eq!(flux[1].to_bits(), mirrored[1].to_bits(), "the momentum flux is reflected");
        for part in [0, 2, 3] {
            let sum = flux[part] + mirrored[part];
            assert_eq!(sum.to_bits(), 0.0_f64.to_bits(), "the flux of variable {part} is negated");
        }
    }
}

/// The averages at the end time of `run` of the control `S`, one row per variable.
fn averages_of<S: ShallowWaterScheme>(run: Run) -> [Box<[f64]>; 4] {
    let averages = run
        .problem()
        .flow()
        .evolve::<S>(run.cells())
        .unwrap_or_else(|message| panic!("a control fails: {message}"));
    assert_eq!(averages.len(), 4 * run.cells().to_usize(), "four averages per cell");
    ShallowWaterVariable::ALL.map(|variable| shallow_water_row(&averages, variable).into())
}

/// Asserts that `check` fails `S` on every run of `problems`, with an `ERROR` line of its name.
fn fails_every_run<S: ShallowWaterScheme>(check: ShallowWaterCheck, problems: &[RiemannProblem]) {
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
// donor cell without a flux, which steps and keeps its averages, fails it on each of the five
// problems at every N, and the same code with LLF's flux passes it.
#[test]
fn a_no_op_fails_every_moved_correctly_check() {
    fails_every_run::<DonorCell<Still>>(ShallowWaterCheck::MovedCorrectly, &RiemannProblem::ALL);
    let moved = run_exact_check::<DonorCell<Llf>>(ShallowWaterCheck::MovedCorrectly);
    assert_eq!(moved, Ok(()), "the scheme with a flux moves the waves");
}

// Goal: the shock position catches a scheme of the wrong gravity, which conserves and converges, to
// the wrong solution (the plan, `m3-reference-riemann`, Negative controls). Method: LLF with half
// the pressure in its flux fails on both shocks at every N; LLF itself passes.
#[test]
fn a_control_with_half_the_gravity_fails_the_shock_position() {
    fails_every_run::<DonorCell<HalfGravity>>(ShallowWaterCheck::ShockPosition, &ISOLATED_SHOCKS);
    let right = run_exact_check::<DonorCell<Llf>>(ShallowWaterCheck::ShockPosition);
    assert_eq!(right, Ok(()), "the scheme of the problem's gravity places the shocks");
}

/// Asserts that the outflow check fails the control with the flux `F` and the ghost cells `E` on
/// both runs at every N, and through the entry that a row's checks run, and passes it with the
/// ghost cells that the boundary asks for.
fn fails_the_outflow<F: Flux, E: Ends>() {
    let check = ShallowWaterCheck::Outflow;
    for flow in Flow::past_the_ends() {
        for cells in RESOLUTIONS.map(CellCount::new) {
            let wrong = flow
                .evolve::<DonorCell<F, E>>(cells)
                .unwrap_or_else(|message| panic!("the control's depths are positive: {message}"));
            let failure = outflow_verdict(&flow, cells, &wrong)
                .expect_err("the wrong ghost cells fail on every run");
            assert_eq!(failure.check, check, "it fails as itself: {failure}");
        }
    }
    let reported = run_exact_check::<DonorCell<F, E>>(check).expect_err("a wall reflects a wave");
    let line = reported.to_string();
    assert!(line.starts_with("ERROR outflow: dam break, N = 32"), "the first run: {line}");
    assert_eq!(run_exact_check::<DonorCell<F>>(check), Ok(()), "outflow at both faces passes");
}

// Goal: the outflow check catches wrong ghost cells at each face alone (ADR-0007: a boundary type
// has its own reference). Method: with each of the three fluxes, reflecting ghost cells at either
// face fail on the dam break and on its mirror image at every N, where outflow passes.
#[test]
fn reflecting_ghosts_at_either_face_fail_the_outflow_check() {
    fails_the_outflow::<Llf, ReflectingLow>();
    fails_the_outflow::<Llf, ReflectingHigh>();
    fails_the_outflow::<Hlle, ReflectingLow>();
    fails_the_outflow::<Hlle, ReflectingHigh>();
    fails_the_outflow::<Godunov, ReflectingLow>();
    fails_the_outflow::<Godunov, ReflectingHigh>();
}

// Goal: the entry point that a row's checks run reports each check that fails, so a verdict that it
// dropped is caught. Method: `check_shallow_water_exact` reports all three checks for the no-op, in
// their order, each on its first run.
#[test]
fn the_entry_point_reports_each_check_that_fails() {
    let failures: Box<[ShallowWaterFailure]> =
        check_shallow_water_exact::<DonorCell<Still>>(&DONOR_CELL);
    let failed: Vec<ShallowWaterCheck> = failures.iter().map(|failure| failure.check).collect();
    assert_eq!(failed, exact_checks(&DONOR_CELL), "a no-op fails every check");
    for failure in &failures {
        let line = failure.to_string();
        let prefix = format!("ERROR {}: dam break, N = 32", failure.check);
        assert!(line.starts_with(&prefix), "the first run: {line}");
    }
}

// Goal: a shallow water row that declares no outflow boundary is refused, not left without its
// checks. Method: a periodic row; the selection panics.
#[test]
#[should_panic(expected = "ERROR properties: a shallow water row declares outflow boundaries")]
fn a_shallow_water_row_without_outflow_is_refused() {
    let periodic = Properties { boundaries: &[Boundary::Periodic], ..DONOR_CELL };
    let selected = exact_checks(&periodic);
    assert!(selected.is_empty(), "unreachable: the row must be refused");
}

// Goal: the public moved-correctly check judges a program's own output as the check judges a
// scheme's: it passes a correct run and fails one that has not moved, one with an average missing
// and one with a NaN. Method: on every problem and N, HLLE's averages pass, and the initial ones,
// HLLE's without the first depth and HLLE's with a NaN for it fail.
#[test]
fn the_public_moved_correctly_check_passes_a_control_and_fails_the_initial_state() {
    for problem in RiemannProblem::ALL {
        for cells in RESOLUTIONS {
            let run = Run::new(problem, cells);
            let averages = averages_of::<DonorCell<Hlle>>(run);
            let moved = averages.each_ref().map(|row| &**row);
            assert_eq!(moved_correctly_on_averages(run, moved), Ok(()), "{run:?}");
            let initial = run.initial();
            let still = ShallowWaterVariable::ALL.map(|variable| initial.averages(variable));
            let failure = moved_correctly_on_averages(run, still)
                .expect_err("the initial averages have not moved");
            assert_eq!(failure.check, ShallowWaterCheck::MovedCorrectly, "{failure}");
            let [depth, along_x, along_y, bed] = moved;
            let short = [&depth[1..], along_x, along_y, bed];
            assert!(moved_correctly_on_averages(run, short).is_err(), "a depth is missing");
            let mut broken: Box<[f64]> = depth.into();
            broken[0] = f64::NAN;
            let not_a_number = [&*broken, along_x, along_y, bed];
            assert!(moved_correctly_on_averages(run, not_a_number).is_err(), "a depth is NaN");
        }
    }
}
