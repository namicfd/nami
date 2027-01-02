//! The self-tests of `crate::shallow_water`: the star states and the outer wave speeds against the
//! published tables, and the dam break against Stoker's polynomial; the iteration's limit; the
//! exact averages against a quadrature and their totals, of the Riemann problems and of the smooth
//! waves; the two solutions over a bed against a quadrature, Bernoulli's relation and the balance
//! laws, and the reach of the boundaries into the window of the second; every positive control
//! against every check of its properties, and that of each shallow water row of
//! `crate::combinations::TABLE` and `crate::combinations::HYDROSTATIC_HLLC_ROWS` against every
//! check of the row's in 1D; HLLC's flux against its star states; and each negative control against
//! the check that targets it.

use std::panic::resume_unwind;
use std::thread;

use base::index::CellCount;

use super::bed::{FALL, slope_bed, steady_flow};
use super::controls::{
    BedForce, Donor, DonorCell, DoubleDissipation, Face, FirstStageForce, Flux, Force, Godunov,
    HalfGravity, Hllc, Hlle, Llf, NoForce, Solver, Stepping, Still, StillAcross,
};
use super::exact::{
    GRAVITY, Riemann, STAR_ITERATIONS_MAX, Solution, State, component, exact_cell_averages,
    exact_flux, rarefaction_depth, star_depth,
};
use super::plm::{Linear, Plm};
use super::smooth::{
    END_TIME, SLOPE_END_TIME, SmoothRun, SmoothWave, bed_checks, ceiling_verdict,
    check_shallow_water_bed, check_shallow_water_smooth, error_ceiling_on_averages, smooth_checks,
};
use super::waves::{NODES, Part, exact_smooth_averages, mean_over};
use super::{
    Flow, ISOLATED_SHOCKS, RESOLUTIONS, RiemannProblem, RiemannSolver, Run, ShallowWaterCheck,
    ShallowWaterFailure, cases, check_shallow_water_exact, checks, crossflow, exact_checks,
    moved_correctly_on_averages, outflow_verdict, run_exact_check, verdict,
};
use crate::burgers::exact::{FOOT_ITERATIONS, Point, Smooth, foot};
use crate::checks::euler::square_root;
use crate::checks::hydrostatic::{HydrostaticRusanov, SourceIgnoresFrame};
use crate::checks::invariants::sum_compensated;
use crate::checks::plm::{Central, Minmod, Rk2, Rk3, Slope, Stages, VanLeer, method_of};
use crate::checks::shallow_water::SteppedShallowWater;
use crate::checks::{Check, run as run_to_end, run_shallow_water_checks};
use crate::combinations::{Combination, Row, TABLE, rows_with};
use crate::contract::{
    Axis, Boundary, Courant, Method, Properties, ShallowWaterInitial, ShallowWaterProblem,
    ShallowWaterScheme, ShallowWaterVariable, System, shallow_water_row,
};
use crate::euler::controls::{AsDeclared, Ends, ReflectingHigh, ReflectingLow};
use crate::euler::exact::{Piece, larger};
use crate::thresholds::{
    COURANT_NUMBER, ERROR_CEILING_FACTOR, SHALLOW_WATER_ANCHOR_UNIT,
    SHALLOW_WATER_EXACT_AVERAGE_ROUNDING, SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING,
    SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT, SHALLOW_WATER_SLOPE_BALANCE_ROUNDING,
    SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING, SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING,
    SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT, SHALLOW_WATER_WINDOW_SHARE,
};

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
// claims no lake at rest: `SHALLOW_WATER_LAKE_ROUNDING` counts the roundings of LLF and HLLE,
// whose fluxes of h and hu are those of every row, and not those of an iterated star state.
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

// Goal: a scheme whose bed source is wrong along y alone fails rotation, and nothing else sees it
// (symmetry tier; ADR-0042, point 4). Method: the control that gives the source to the momentum
// along x on every axis, against every check of a donor-cell row, those against the exact solutions
// included. The line names the flow over a bump, along y: every one of [`cases`] has a flat bed,
// over which the source is 0, so the control passes rotation on them.
#[test]
fn a_bed_source_that_ignores_the_axis_fails_rotation_alone() {
    type Control = HydrostaticRusanov<SourceIgnoresFrame>;
    let report = run_shallow_water_checks::<Control>(&checks(&DONOR_CELL), &cases());
    assert_eq!(&*report.failed_checks(), [Check::Rotation], "rotation alone:\n{report}");
    let line = report.to_string();
    let run = "ERROR rotation: steady flow over a bump, N = 64, along y: differs";
    assert!(line.starts_with(run), "the line names the run: {line}");
    let exact = check_shallow_water_exact::<Control>(&DONOR_CELL);
    let smooth = check_shallow_water_smooth::<Control>(&DONOR_CELL, RiemannSolver::Llf);
    let over_a_bed = check_shallow_water_bed::<Control>(&DONOR_CELL, RiemannSolver::Llf);
    let others: Vec<String> =
        exact.iter().chain(&smooth).chain(&over_a_bed).map(ToString::to_string).collect();
    assert!(others.is_empty(), "the checks along x pass it:\n{}", others.join("\n"));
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

/// The properties of a PLM shallow water row with the slope `L` and the integrator `I` that runs
/// with both boundary types and keeps a lake at rest.
fn plm_properties<L: Slope, I: Stages>() -> Properties {
    let method = method_of::<L, I>();
    assert!(matches!(method, Method::Plm { .. }), "{method} is PLM");
    Properties { formal_order: 2, method, ..DONOR_CELL }
}

// Goal: the averages' quadrature rule is the Gauss–Legendre one, exact for every polynomial of
// degree 15 but for rounding, so a node that is wrong by 2·10⁻¹⁴ or more is caught, and a share by
// 2·10⁻¹⁵ or more. Method: the mean of x^k over [−1, 1] by the rule is 1/(k + 1) for each even k up
// to 14, eight equations that determine its four nodes and four shares; the odd powers vanish by
// its symmetry. Each mean is held to 8 ε, of which its rounding takes at most 2. A smaller error
// may pass: 10⁻¹⁵ in any node does, and 5·10⁻¹⁶ in any share. These figures are for one wrong
// value, measured once with a prototype of this test. Errors in several can cancel in the means;
// by the inverse of the equations, linearised at the rule, none above 3·10⁻¹¹ passes.
#[test]
fn the_quadrature_rule_is_exact_up_to_degree_fifteen() {
    for half in 0..8_u32 {
        let mean = sum_compensated(NODES.into_iter().map(|(node, share)| {
            let power: f64 = (0..half).map(|_| node * node).product();
            2.0 * share * power
        }));
        let exact = f64::from(2 * half + 1).recip();
        let error = (mean - exact).abs();
        let allowed = SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING * f64::EPSILON;
        assert!(error <= allowed, "the mean of x^{} is {mean}, not {exact}", 2 * half);
    }
    assert!(NODES.is_sorted_by(|(one, _), (other, _)| one < other), "the nodes increase");
    assert!(NODES.iter().all(|(node, _)| (0.0..1.0).contains(node)), "and lie inside");
}

// Goal: the averages of the shear wave are those of the initial profile, moved by t/2, so a wrong
// profile, velocity or shift is caught. Method: on N = 64, 128 and 256 cells the averages at t = ¼
// are the initial ones N/8 cells to the left, bit for bit; and the initial ones are 1/g, ½/g and
// 1/g times the mean of φ, from the antiderivative of φ in closed form, which shares no code with
// the quadrature. The antiderivative errs by at most 24 u at an edge: with a bump of 1, its bracket
// by 40 u, as `BURGERS_EXACT_AVERAGE_ROUNDING` counts it, times 8/15, and its other products by
// 2.6 u. Two edges times N, divided by g, are below 2.5 N ε, which with the averages' own 2.3 N ε
// is within the 8 N ε allowed.
#[test]
fn the_shear_wave_averages_are_the_translated_profile() {
    let bits = |row: &[f64]| -> Vec<u64> { row.iter().map(|q| q.to_bits()).collect() };
    let profile = Smooth { offset: 0.0, bump: 1.0 };
    for (count, eighth) in [(64, 8), (128, 16), (256, 32)] {
        assert_eq!(8 * eighth, count, "t = ¼ moves the profile by an eighth of the cells");
        let cells = CellCount::new(count);
        let [initial, moved] =
            [0.0, END_TIME].map(|time| exact_smooth_averages(SmoothWave::Shear, cells, time));
        for (before, after) in initial.iter().zip(&moved) {
            let mut expected = bits(before);
            expected.rotate_right(CellCount::new(eighth).to_usize());
            assert_eq!(bits(after), expected, "N = {count}: moved by an eighth");
        }
        let scale = f64::from(count);
        let allowed = SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING * scale * f64::EPSILON;
        let primitive = |edge: u32| {
            if edge == count {
                profile.mass()
            } else {
                profile.antiderivative(f64::from(edge) / scale)
            }
        };
        let means: Box<[f64]> =
            (0..count).map(|cell| scale * (primitive(cell + 1) - primitive(cell))).collect();
        assert!(means.iter().all(|mean| (0.0..=1.0).contains(mean)), "φ lies in [0, 1]");
        // g h, g hu, g hv and g b, each a constant plus a multiple of the mean of φ.
        let forms = [(1.0, 0.0), (0.5, 0.0), (0.0, 1.0), (0.0, 0.0)];
        for (row, (constant, multiple)) in initial.iter().zip(forms) {
            assert_eq!(row.len(), means.len(), "one average per cell");
            for (found, mean) in row.iter().zip(&means) {
                let error = (found - (constant + multiple * mean) / GRAVITY).abs();
                assert!(error <= allowed, "N = {count}: {found}, off by {error:e}");
            }
        }
    }
}

// Goal: the feet of the simple wave's characteristics converge within their named limit and with
// room, and are feet. Method: at every edge of every N the bisection of a bracket of t b = 3/32
// takes at most 47 steps to 2⁻⁵⁰, below the limit of 64; the foot satisfies ξ + t s(ξ) = x within
// `SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING` ε. The shear wave, of a uniform speed, takes no step,
// and its feet are x − t/2.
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
            let allowed = SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING * f64::EPSILON;
            assert!(error <= allowed, "x = {position}: the foot misses by {error:e}");
            most = most.max(found.iterations);
            let straight = foot(SmoothWave::Shear.speed(), point, FOOT_ITERATIONS);
            assert_eq!(straight.iterations, 0, "a uniform speed needs no step");
            let expected = position - 0.5 * END_TIME;
            assert_eq!(straight.position.to_bits(), expected.to_bits(), "x − t/2");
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

/// The conserved variables of the simple wave at `point`, sampled along the characteristic through
/// it: c = 1 + φ(ξ)/8, u = 2 (c − 1) and h = c²/g.
///
/// It asserts that the water at the foot ξ carries its state to `point` at its own speed u + c, so
/// a wrong speed in `SmoothWave`, which the bisection solves with, fails here.
fn sampled_simple_wave(point: Point) -> [f64; 4] {
    let start = foot(SmoothWave::Simple.speed(), point, FOOT_ITERATIONS);
    let within = start.position.rem_euclid(1.0);
    let product = within * (1.0 - within);
    let celerity = 1.0 + 2.0 * (product * product);
    assert!((1.0..=1.125).contains(&celerity), "c = {celerity} lies in [1, 9/8]");
    let velocity = 2.0 * (celerity - 1.0);
    let reached = start.position + point.time * (velocity + celerity);
    let error = (reached - point.position).abs();
    let allowed = SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING * f64::EPSILON;
    assert!(error <= allowed, "{point:?}: u + c carries the foot elsewhere, off by {error:e}");
    State { depth: celerity * celerity / GRAVITY, velocity: [velocity, 0.0] }.conserved()
}

/// One cell of a grid on [0, 1).
#[derive(Clone, Copy, Debug)]
struct GridCell {
    /// Its index.
    index: u32,
    /// The number of cells N.
    count: u32,
}

// Goal: the averages of the simple wave are those of the solution that its characteristics carry,
// so a wrong profile, speed, foot, Jacobian or node is caught. Method: on every cell of N = 64, 128
// and 256 at t = 0, ⅛ and ¼, composite Simpson in x with step h = Δx/32 on the solution sampled
// along the characteristics of speed u + c, whose error is at most
// `SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT` h⁴ (the kink, at x = t, lies on a cell edge);
// and the totals, which the periodic wave keeps, are those of the initial polynomials in φ, from
// its moments 8/15, 128/315 and 1024/3003.
#[test]
fn simple_wave_averages_match_a_quadrature_of_the_characteristic_solution() {
    let [first, second, third] = [8.0 / 15.0, 128.0 / 315.0, 1024.0 / 3003.0_f64];
    let depth = 1.0 + first / 4.0 + second / 64.0;
    let momentum = first / 4.0 + second / 16.0 + third / 256.0;
    let totals = [depth / GRAVITY, momentum / GRAVITY, 0.0, 0.0];
    for count in super::smooth::RESOLUTIONS {
        for time in [0.0, 0.5 * END_TIME, END_TIME] {
            let averages = exact_smooth_averages(SmoothWave::Simple, CellCount::new(count), time);
            for index in 0..count {
                matches_simpson(&averages, GridCell { index, count }, time);
            }
            for (row, total) in averages.iter().zip(totals) {
                let mean = sum_compensated(row.iter().copied()) / f64::from(count);
                assert!(
                    (mean - total).abs() <= SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING * f64::EPSILON,
                    "N = {count}, t = {time}: the total {mean} is {total}",
                );
            }
        }
    }
}

/// Asserts that the simple wave's `averages` at `time` in `cell` are the composite Simpson rule on
/// 32 intervals of the sampled solution.
fn matches_simpson(averages: &[Box<[f64]>; 4], cell: GridCell, time: f64) {
    let nodes = 32.0 * f64::from(cell.count);
    let mut quadrature = [0.0; 4];
    for node in 0..=32_u32 {
        let weight = match node {
            0 | 32 => 1.0,
            inner if inner.is_multiple_of(2) => 2.0,
            _ => 4.0,
        };
        let position = f64::from(32 * cell.index + node) / nodes;
        let sampled = sampled_simple_wave(Point { position, time });
        for (total, part) in quadrature.iter_mut().zip(sampled) {
            *total += weight / 96.0 * part;
        }
    }
    let step = nodes.recip();
    assert!(quadrature[0] * GRAVITY >= 0.999, "the weights add up to 1, and c is at least 1");
    let simpson = SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT * (step * step) * (step * step);
    let rounding = SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING * f64::from(cell.count) * f64::EPSILON;
    let allowed = simpson + rounding;
    for (row, expected) in averages.iter().zip(quadrature) {
        let found = row[CellCount::new(cell.index).to_usize()];
        let error = (found - expected).abs();
        assert!(
            error <= allowed,
            "{cell:?}, t = {time}: {found} is {expected}, off by {error:e}, more than {allowed:e}",
        );
    }
}

/// Asserts that the control `S` with `properties` and `solver` passes every check they select: the
/// generic and the boundary ones, the lake at rest among them where they claim it, those against
/// the exact Riemann solutions, and those on the smooth waves.
fn passes_every_smooth_check<S: ShallowWaterScheme>(
    properties: &Properties,
    solver: RiemannSolver,
) {
    let ceilings = if properties.formal_order == 1 { 1 } else { 2 };
    let selected = smooth_checks(properties, solver);
    assert_eq!(selected.len(), 2 + ceilings, "the order on two waves, and the ceilings");
    let report = run_shallow_water_checks::<S>(&checks(properties), &cases());
    let exact = check_shallow_water_exact::<S>(properties);
    let smooth = check_shallow_water_smooth::<S>(properties, solver);
    let lines: Vec<String> = report
        .failures()
        .iter()
        .map(ToString::to_string)
        .chain(exact.iter().chain(&smooth).map(ToString::to_string))
        .collect();
    let method = properties.method;
    assert!(lines.is_empty(), "{method} with {solver:?} fails:\n{}", lines.join("\n"));
}

/// Runs the donor-cell controls against every check of their properties. Godunov's flux dissipates
/// less than HLLE's on the shear wave, whose ceiling it runs under, and claims no lake at rest
/// (`every_riemann_control_passes_every_check_of_its_properties`).
fn donor_cell_passes() {
    assert_eq!(DONOR_CELL.formal_order, 1, "donor cell is of order 1");
    passes_every_smooth_check::<DonorCell<Llf>>(&DONOR_CELL, Llf::SOLVER);
    passes_every_smooth_check::<DonorCell<Hlle>>(&DONOR_CELL, Hlle::SOLVER);
    let unclaimed = Properties { well_balanced: false, ..DONOR_CELL };
    passes_every_smooth_check::<DonorCell<Godunov>>(&unclaimed, Hlle::SOLVER);
}

/// Runs the controls of PLM with `L` and `I`, one per Riemann solver, against every check of their
/// properties.
fn plm_passes<L: Slope, I: Stages>() {
    let properties = plm_properties::<L, I>();
    assert!(properties.well_balanced, "the controls keep a lake at rest");
    passes_every_smooth_check::<Plm<L, I, Llf>>(&properties, Llf::SOLVER);
    passes_every_smooth_check::<Plm<L, I, Hlle>>(&properties, Hlle::SOLVER);
}

// Goal: every check that a row of order 1 or 2 runs passes a correct scheme, so a ceiling, an order
// or a margin that fails everything is caught, and the controls keep every depth positive on every
// problem. Method: donor cell with LLF, HLLE and Godunov's flux, and PLM with each limiter and each
// of LLF and HLLE under SSP-RK2 and SSP-RK3, each against every check that its properties select
// but those over a bed, which `every_bed_control_passes_every_check_of_its_properties` runs: the
// generic and the boundary ones, the lake at rest, those against the exact Riemann solutions, and
// those on the smooth waves. The controls share nothing and each is deterministic, so a thread for
// donor cell and one for each limiter and integrator change the test's time alone.
#[test]
fn every_smooth_control_passes_every_check_of_its_properties() {
    let finished = thread::scope(|scope| {
        let running = [
            scope.spawn(donor_cell_passes),
            scope.spawn(plm_passes::<Minmod, Rk2>),
            scope.spawn(plm_passes::<Minmod, Rk3>),
            scope.spawn(plm_passes::<VanLeer, Rk2>),
            scope.spawn(plm_passes::<VanLeer, Rk3>),
            scope.spawn(plm_passes::<Central, Rk2>),
            scope.spawn(plm_passes::<Central, Rk3>),
        ];
        running
            .into_iter()
            .map(|family| family.join().unwrap_or_else(|failure| resume_unwind(failure)))
            .count()
    });
    assert_eq!(finished, 7, "every family ran to its end");
}

/// The averages of the control `S` at the end of `run`, one row per variable.
fn smooth_averages_of<S: ShallowWaterScheme>(run: SmoothRun) -> [Box<[f64]>; 4] {
    let averages = run.evolve::<S>().unwrap_or_else(|message| panic!("a control fails: {message}"));
    assert_eq!(averages.len(), 4 * run.cells().to_usize(), "four averages per cell");
    ShallowWaterVariable::ALL.map(|variable| shallow_water_row(&averages, variable).into())
}

/// Asserts that the ceilings of the rows with `properties` and each of `solvers` on `wave` fail the
/// control `S` at every N, with an `ERROR` line that names the check and the run.
fn fails_every_ceiling<S: ShallowWaterScheme>(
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
            let check = ShallowWaterCheck::ErrorCeiling { wave, formal_order, method, solver };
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
    let (wave, solver) = (SmoothWave::Shear, F::SOLVER);
    fails_every_ceiling::<Doubled<F>>(&DONOR_CELL, &[solver], wave);
    let Properties { formal_order, method, .. } = DONOR_CELL;
    let check = ShallowWaterCheck::ErrorCeiling { wave, formal_order, method, solver };
    let failure = run_exact_check::<Doubled<F>>(check).expect_err("twice the dissipation fails");
    assert_eq!(failure.check, check, "it fails as itself: {failure}");
    assert_eq!(run_exact_check::<DonorCell<F>>(check), Ok(()), "{solver:?} itself passes");
}

// Goal: each derived order-1 ceiling catches a scheme that converges at the right order with too
// large an error (ADR-0007). Method: donor cell with twice the dissipation β of each flux's
// modified equation fails the shear wave's ceiling at N = 64, 128 and 256, and the flux itself
// passes.
#[test]
fn twice_the_dissipation_fails_each_order_one_ceiling() {
    doubled_fails::<Llf>();
    doubled_fails::<Hlle>();
    let selected = smooth_checks(&DONOR_CELL, RiemannSolver::Llf);
    let ceilings = selected.iter().filter(|check| check.name() == "error-ceiling").count();
    assert_eq!(ceilings, 1, "order 1 has a ceiling on the shear wave alone");
}

/// Asserts that PLM with `L` and `I` and half the gravity in its flux fails the simple wave's
/// ceilings of the rows with LLF and HLLE. HLLC's fluxes of h and hu are HLLE's.
fn half_gravity_fails<L: Slope, I: Stages>() {
    let properties = plm_properties::<L, I>();
    assert_eq!(properties.formal_order, 2, "PLM is of order 2");
    let solvers = [RiemannSolver::Llf, RiemannSolver::Hlle];
    fails_every_ceiling::<Plm<L, I, HalfGravity>>(&properties, &solvers, SmoothWave::Simple);
}

// Goal: the simple wave's ceilings catch a scheme of the wrong gravity, which conserves and
// converges, to the wrong solution (the plan, `m3-reference-smooth`, Negative controls). Method:
// PLM with half the pressure in its flux, with each limiter and integrator, fails the ceiling of
// the rows with LLF and HLLE at every N; the controls of the problem's gravity pass them
// (`every_smooth_control_passes_every_check_of_its_properties`).
#[test]
fn a_control_with_half_the_gravity_fails_the_simple_wave_ceilings() {
    half_gravity_fails::<Minmod, Rk2>();
    half_gravity_fails::<Minmod, Rk3>();
    half_gravity_fails::<VanLeer, Rk2>();
    half_gravity_fails::<VanLeer, Rk3>();
    half_gravity_fails::<Central, Rk2>();
    half_gravity_fails::<Central, Rk3>();
    let face = Face {
        left: State { depth: 1.0, velocity: [0.0; 2] },
        right: State { depth: 1.0, velocity: [0.0; 2] },
    };
    let [whole, half] = [Llf::flux(&face)[1], HalfGravity::flux(&face)[1]];
    assert_eq!(half.to_bits(), (0.5 * whole).to_bits(), "still water pushes half as hard");
}

/// Asserts that the control `S`, which leaves the transverse momentum as it was, fails every check
/// on the shear wave that a row with `properties` and `solver` runs, and no other on the smooth
/// waves.
fn fails_the_shear_wave_alone<S: ShallowWaterScheme>(
    properties: &Properties,
    solver: RiemannSolver,
) {
    let selected = smooth_checks(properties, solver);
    let expected: Vec<ShallowWaterCheck> =
        selected.iter().copied().filter(|check| check.wave() == Some(SmoothWave::Shear)).collect();
    assert_eq!(expected.len(), 2, "the order, and a ceiling");
    assert!(selected.len() > expected.len(), "the simple wave has checks that must pass");
    let failures = check_shallow_water_smooth::<S>(properties, solver);
    let failed: Vec<ShallowWaterCheck> = failures.iter().map(|failure| failure.check).collect();
    assert_eq!(failed, expected, "{} with {solver:?}: {failures:?}", properties.method);
    let ran = failures.iter().all(|failure| failure.message.contains("L1 error"));
    assert!(ran, "each run ends, and its error is too large: {failures:?}");
}

/// Asserts that PLM with `L` and `I` that leaves the transverse momentum as it was fails the checks
/// on the shear wave alone, of the rows with LLF and HLLE, and that row's ceiling at every N.
fn still_plm_fails<L: Slope, I: Stages>() {
    type StillPlm<L, I, F> = Stepping<StillAcross<Linear<L, I, F>>>;
    let properties = plm_properties::<L, I>();
    assert_eq!(properties.formal_order, 2, "PLM is of order 2");
    fails_the_shear_wave_alone::<StillPlm<L, I, Llf>>(&properties, Llf::SOLVER);
    fails_the_shear_wave_alone::<StillPlm<L, I, Hlle>>(&properties, Hlle::SOLVER);
    let shear = SmoothWave::Shear;
    fails_every_ceiling::<StillPlm<L, I, Llf>>(&properties, &[Llf::SOLVER], shear);
    fails_every_ceiling::<StillPlm<L, I, Hlle>>(&properties, &[Hlle::SOLVER], shear);
}

// Goal: the shear wave catches a scheme that never updates hv, which the checks on the Riemann
// problems may pass (`SHALLOW_WATER_MOVED_CORRECTLY_RATIO`), in every row. Method: donor cell, and
// PLM with each limiter and integrator, with LLF and HLLE each; the momentum is put back after each
// step. Each fails the observed order and the ceiling on the shear wave, PLM the ceiling at every
// N, and none a check on the simple wave, where hv is 0.
#[test]
fn a_scheme_that_leaves_the_transverse_momentum_fails_on_the_shear_wave_alone() {
    type StillDonor<F> = Stepping<StillAcross<Donor<F, AsDeclared>>>;
    fails_the_shear_wave_alone::<StillDonor<Llf>>(&DONOR_CELL, Llf::SOLVER);
    fails_the_shear_wave_alone::<StillDonor<Hlle>>(&DONOR_CELL, Hlle::SOLVER);
    still_plm_fails::<Minmod, Rk2>();
    still_plm_fails::<Minmod, Rk3>();
    still_plm_fails::<VanLeer, Rk2>();
    still_plm_fails::<VanLeer, Rk3>();
    still_plm_fails::<Central, Rk2>();
    still_plm_fails::<Central, Rk3>();
}

/// Asserts that the control `S`, claimed to be of `formal_order` with `method`, fails the observed
/// order on `wave`, with an `ERROR` line that names the wave.
fn fails_the_order<S: ShallowWaterScheme>(wave: SmoothWave, formal_order: u8, method: Method) {
    let check = ShallowWaterCheck::Order { wave, formal_order, method };
    let failure = run_exact_check::<S>(check).expect_err("a scheme below its claimed order fails");
    assert_eq!(failure.check, check, "it fails as itself: {failure}");
    let line = failure.to_string();
    let prefix = format!("ERROR order: {}: L1 errors", wave.label());
    assert!(line.starts_with(&prefix), "the line names the check and the wave: {line}");
}

// Goal: the observed-order check catches a scheme below the order it claims, with each of its three
// ratios: first order's, minmod's second order's and the other limiters' second order's. Method: on
// each solution donor cell without a flux, of order 0, fails a first-order claim, and with HLLE, of
// order 1, a second-order claim with minmod, van Leer and MC. Without a flux it changes nothing
// over a flat bed, but still applies the force of one that is not flat:
// `a_scheme_that_changes_nothing_fails_on_the_slope_alone` has the one without either. And PLM with
// minmod, whose shortfall δ is the larger, fails MC's claim on the shear wave, which tells the two
// second-order ratios apart. The controls pass their own claims
// (`every_smooth_control_passes_every_check_of_its_properties` and
// `every_bed_control_passes_every_check_of_its_properties`).
#[test]
fn a_scheme_below_its_claimed_order_fails_the_order_check() {
    for wave in SmoothWave::ALL {
        fails_the_order::<DonorCell<Still>>(wave, 1, Method::DonorCellForwardEuler);
        fails_the_order::<DonorCell<Hlle>>(wave, 2, method_of::<Minmod, Rk2>());
        fails_the_order::<DonorCell<Hlle>>(wave, 2, method_of::<VanLeer, Rk2>());
        fails_the_order::<DonorCell<Hlle>>(wave, 2, method_of::<Central, Rk3>());
    }
    let central = method_of::<Central, Rk2>();
    fails_the_order::<Plm<Minmod, Rk2, Llf>>(SmoothWave::Shear, 2, central);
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
            let check = ShallowWaterCheck::Order { wave, formal_order, method };
            let failure = run_exact_check::<DonorCell<Hlle>>(check)
                .expect_err("an order without a reference fails");
            assert_eq!(failure.check, check, "{failure}");
            let line = failure.to_string();
            assert!(line.contains("no observed-order reference"), "the line says why: {line}");
        }
    }
}

// Goal: a shallow water row that declares no periodic boundary is refused, not left without the
// checks on the smooth waves. Method: an outflow row; the selection panics.
#[test]
#[should_panic(expected = "ERROR properties: a shallow water row declares periodic boundaries")]
fn a_shallow_water_row_without_periodic_boundaries_is_refused() {
    let outflow = Properties { boundaries: &[Boundary::Outflow], ..DONOR_CELL };
    let selected = smooth_checks(&outflow, RiemannSolver::Llf);
    assert!(selected.is_empty(), "unreachable: the row must be refused");
}

/// Asserts that the public ceiling of the row with `properties` and `solver` passes the averages
/// of `S` on `run`, and fails them with a depth missing.
fn public_ceiling_passes<S: ShallowWaterScheme>(
    properties: &Properties,
    solver: RiemannSolver,
    run: SmoothRun,
) {
    let averages = smooth_averages_of::<S>(run);
    let rows = averages.each_ref().map(|row| &**row);
    let judge = |given: [&[f64]; 4]| error_ceiling_on_averages(properties, solver, run, given);
    assert_eq!(judge(rows), Ok(()), "{run:?}");
    let [depth, along_x, along_y, bed] = rows;
    assert!(judge([&depth[1..], along_x, along_y, bed]).is_err(), "{run:?}: a depth is missing");
}

// Goal: the public error ceiling judges a program's own output as the check judges a scheme's: it
// passes a correct run, and fails one with a wrong amplitude, one with an average missing, and a
// wave for which the row has no ceiling. Method: donor cell and PLM with HLLE pass at every N; the
// exact shear wave with its bump of v a quarter too high fails.
#[test]
fn the_public_error_ceiling_passes_a_control_and_fails_a_wrong_amplitude() {
    let second = plm_properties::<VanLeer, Rk2>();
    let solver = RiemannSolver::Hlle;
    for cells in super::smooth::RESOLUTIONS {
        let run = SmoothRun::new(SmoothWave::Shear, cells);
        public_ceiling_passes::<DonorCell<Hlle>>(&DONOR_CELL, solver, run);
        for wave in SmoothWave::ALL {
            let each = SmoothRun::new(wave, cells);
            public_ceiling_passes::<Plm<VanLeer, Rk2, Hlle>>(&second, solver, each);
        }
        let [depth, along_x, along_y, bed] = run.exact();
        let across: Box<[f64]> = along_y.iter().map(|own| 1.25 * own).collect();
        let wrong = [&*depth, &*along_x, &*across, &*bed];
        for properties in [&DONOR_CELL, &second] {
            let failure = error_ceiling_on_averages(properties, solver, run, wrong)
                .expect_err("a quarter more amplitude is above the ceiling");
            assert_eq!(failure.check.name(), "error-ceiling", "it fails as itself: {failure}");
        }
        let simple = SmoothRun::new(SmoothWave::Simple, cells);
        let truth = simple.exact();
        let rows = truth.each_ref().map(|row| &**row);
        let none = error_ceiling_on_averages(&DONOR_CELL, solver, simple, rows)
            .expect_err("order 1 has no ceiling on the simple wave");
        assert!(none.message.contains("no error ceiling"), "it says so: {none}");
    }
}

/// The profile φ = 16x² (1 − x)² at `position` in [0, 1].
fn bump(position: f64) -> f64 {
    assert!((0.0..=1.0).contains(&position), "x = {position} lies in the domain");
    let product = position * (1.0 - position);
    let profile = 16.0 * (product * product);
    assert!((0.0..=1.0).contains(&profile), "φ = {profile} lies in [0, 1]");
    profile
}

// Goal: the steady flow is a solution, and a subcritical one, so a wrong bed, depth or discharge is
// caught. Method: at 257 places hu is 0.3/g and h is (1 − φ/4)/g, and u²/2 + g (h + b) keeps its
// value 1 + ½ 0.3² where b = 0, by SWASHES (arXiv:1110.0288), equation 8, within
// `SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING`; the bed is 0 at the wrap and 0.022 high at the crest;
// and the Froude number u/c is largest there, 0.3/0.75^1.5 < 0.462.
#[test]
fn the_steady_flow_satisfies_bernoullis_relation_and_stays_subcritical() {
    let allowed = SHALLOW_WATER_STEADY_BERNOULLI_ROUNDING * f64::EPSILON;
    let near = |found: f64, expected: f64, name: &str| {
        let error = (found - expected).abs();
        assert!(error <= allowed, "{name} is {found}, not {expected}, off by {error:e}");
    };
    let mut fastest = 0.0;
    for place in 0..=256_u32 {
        let profile = bump(f64::from(place) / 256.0);
        let [depth, along, across, bed] = steady_flow(profile);
        near(GRAVITY * along, 0.3, "g hu");
        near(GRAVITY * depth, 1.0 - profile / 4.0, "g h");
        assert_eq!(across.to_bits(), 0.0_f64.to_bits(), "no transverse flow");
        let state = State { depth, velocity: [along / depth, 0.0] };
        let [normal, _] = state.velocity;
        near(0.5 * (normal * normal) + GRAVITY * (depth + bed), 1.045, "u²/2 + g (h + b)");
        let froude = normal / state.celerity();
        assert!(froude < 0.462, "φ = {profile}: the Froude number is {froude}");
        fastest = larger(fastest, froude);
    }
    let [_, _, _, start] = steady_flow(0.0);
    assert_eq!(start.to_bits(), 0.0_f64.to_bits(), "the bed starts at 0");
    let [depth, along, _, height] = steady_flow(1.0);
    assert!((0.0219..0.022).contains(&height), "the bump is {height} high");
    let crest = State { depth, velocity: [along / depth, 0.0] };
    let expected = crest.velocity[0] / crest.celerity();
    assert_eq!(fastest.to_bits(), expected.to_bits(), "the flow is fastest over the crest");
}

/// Asserts that the `averages` in `cell` are the composite Simpson rule on 32 intervals of the
/// solution `sampled` at a position, whose error on each variable is at most `coefficient` times
/// the fourth power of the rule's step.
fn is_simpson_of<V: Fn(f64) -> [f64; 4]>(
    averages: &[Box<[f64]>; 4],
    cell: GridCell,
    sampled: V,
    coefficient: f64,
) {
    assert!(cell.index < cell.count, "{cell:?} lies on its grid");
    let nodes = 32.0 * f64::from(cell.count);
    let mut quadrature = [0.0; 4];
    for node in 0..=32_u32 {
        let weight = match node {
            0 | 32 => 1.0,
            inner if inner.is_multiple_of(2) => 2.0,
            _ => 4.0,
        };
        let values = sampled(f64::from(32 * cell.index + node) / nodes);
        for (total, value) in quadrature.iter_mut().zip(values) {
            *total += weight / 96.0 * value;
        }
    }
    let square = nodes.recip() * nodes.recip();
    let rounding = SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING * f64::from(cell.count) * f64::EPSILON;
    let allowed = coefficient * (square * square) + rounding;
    assert!(quadrature[0] > 0.0, "the weights add up, and the solution has water");
    for (row, expected) in averages.iter().zip(quadrature) {
        let found = row[CellCount::new(cell.index).to_usize()];
        let error = (found - expected).abs();
        assert!(error <= allowed, "{cell:?}: {found} is {expected}, off by {error:e}");
    }
}

/// Asserts that the mean of the exact averages `row` of the variable `name` is `total`.
fn has_the_total(row: &[f64], total: f64, name: &str) {
    assert!(!row.is_empty(), "{name} has averages");
    let cells = f64::from(CellCount::from_usize(row.len()).value());
    let mean = sum_compensated(row.iter().copied()) / cells;
    let error = (mean - total).abs();
    let allowed = SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING * f64::EPSILON;
    assert!(error <= allowed, "N = {cells}: the total of {name} is {mean}, not {total}");
}

/// h, hu, hv and b of the steady flow at `position`, with b solved from Bernoulli's relation.
fn sampled_steady_flow(position: f64) -> [f64; 4] {
    let depth = (1.0 - bump(position) / 4.0) / GRAVITY;
    let normal = 0.3 / (GRAVITY * depth);
    assert!(normal < 0.41, "the flow over the crest is the fastest, not {normal}");
    let bed = (1.045 - 0.5 * (normal * normal)) / GRAVITY - depth;
    assert!(bed.abs() < 0.022, "the bed is {bed} high");
    [depth, depth * normal, 0.0, bed]
}

// Goal: the averages of the steady flow, h⁻² among them, are those of the flow that Bernoulli's
// relation gives, so a wrong node, share or cell is caught. Method: on every cell of N = 64, 128
// and 256, composite Simpson with step h = Δx/32, whose error is at most
// `SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT` h⁴; the averages at t = ¼ are the initial ones, bit
// for bit; and the totals of h and hu are (1 − ¼ · 8/15)/g and 0.3/g, from the moment 8/15 of φ.
#[test]
fn the_steady_averages_match_a_quadrature_of_the_flow() {
    let coefficient = SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT;
    for count in super::smooth::RESOLUTIONS {
        let [averages, later] = [0.0, END_TIME]
            .map(|time| exact_smooth_averages(SmoothWave::Steady, CellCount::new(count), time));
        for index in 0..count {
            is_simpson_of(&averages, GridCell { index, count }, sampled_steady_flow, coefficient);
        }
        for (row, kept) in averages.iter().flatten().zip(later.iter().flatten()) {
            assert_eq!(row.to_bits(), kept.to_bits(), "N = {count}: the flow is steady");
        }
        let [depth, along, ..] = &averages;
        has_the_total(depth, (1.0 - 2.0 / 15.0) / GRAVITY, "h");
        has_the_total(along, 0.3 / GRAVITY, "hu");
    }
}

// Goal: the averages of the flow with a transverse velocity are those of the steady flow with v = ½
// everywhere, so a wrong v, or hv in the place of hu, is caught. Method: on every cell of N = 64,
// 128 and 256, composite Simpson with step h = Δx/32 on the sampled flow with hv = ½ h, whose
// fourth derivative is half that of h and so within the steady flow's coefficient; and the total of
// hv is half that of h.
#[test]
fn the_crossflow_averages_match_a_quadrature_of_the_flow() {
    let crossed = |position: f64| {
        let [depth, normal, _, bed] = sampled_steady_flow(position);
        [depth, normal, 0.5 * depth, bed]
    };
    for count in super::smooth::RESOLUTIONS {
        let averages = crossflow::exact(CellCount::new(count));
        for index in 0..count {
            let coefficient = SHALLOW_WATER_STEADY_QUADRATURE_COEFFICIENT;
            is_simpson_of(&averages, GridCell { index, count }, crossed, coefficient);
        }
        let [_, along, across, _] = &averages;
        has_the_total(along, 0.3 / GRAVITY, "hu");
        has_the_total(across, 0.5 * (1.0 - 2.0 / 15.0) / GRAVITY, "hv");
    }
}

/// h, hu, hv and b of the wave on a slope at `point`, as the M3 plan's Problems state it: h =
/// H(X, t) and u = U(X, t) + g s t at X = x − ½ g s t², H and U the simple wave's, over the bed
/// b = s (1 − x) with g s = 2.
fn sampled_wave_on_a_slope(point: Point) -> [f64; 4] {
    let Point { position, time } = point;
    let behind = position - time * time;
    assert!((-0.25..=1.0).contains(&behind), "X = {behind} lies in the wave or the period before");
    let within = if behind < 0.0 { behind + 1.0 } else { behind };
    let [depth, momentum, ..] = sampled_simple_wave(Point { position: within, time });
    let normal = momentum / depth + 2.0 * time;
    let state = State { depth, velocity: [normal, 0.0] };
    let [height, along, across, _] = state.conserved();
    assert_eq!(across.to_bits(), 0.0_f64.to_bits(), "no transverse flow");
    [height, along, across, 2.0 / GRAVITY * (1.0 - position)]
}

// Goal: the averages of the wave on a slope are those of the solution that Problems states, so a
// wrong shift, gain of velocity, bed or wrap is caught. Method: on every cell of N = 64, 128 and
// 256 at t = 0 and ⅛, composite Simpson with step h = Δx/32 on the sampled solution. Its error on h
// is at most `SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT` h⁴, that on hu at most 1 + 2t times
// as much, since hu is the simple wave's plus 2t h, and b is linear. The kink, at x = t + t², lies
// on a cell edge. The totals are the simple wave's, from the moments 8/15, 128/315 and 1024/3003 of
// φ, with 2t times that of h added to that of hu, and 1/g for b.
#[test]
fn the_averages_on_a_slope_match_a_quadrature_of_the_solution() {
    for count in super::smooth::RESOLUTIONS {
        for time in [0.0, SLOPE_END_TIME] {
            let averages = exact_smooth_averages(SmoothWave::Slope, CellCount::new(count), time);
            let sampled = |position: f64| sampled_wave_on_a_slope(Point { position, time });
            let coefficient = (1.0 + 2.0 * time) * SHALLOW_WATER_SIMPLE_WAVE_QUADRATURE_COEFFICIENT;
            for index in 0..count {
                is_simpson_of(&averages, GridCell { index, count }, sampled, coefficient);
            }
            assert_eq!(averages[0].len(), CellCount::new(count).to_usize(), "every cell is read");
            let [depth, along, _, bed] = &averages;
            let water = 1.0 + 2.0 / 15.0 + 2.0 / 315.0;
            let own = 2.0 / 15.0 + 8.0 / 315.0 + 4.0 / 3003.0;
            has_the_total(depth, water / GRAVITY, "h");
            has_the_total(along, (own + 2.0 * time * water) / GRAVITY, "hu");
            has_the_total(bed, GRAVITY.recip(), "b");
        }
    }
}

/// A cell and an interval of time, over which a balance law is integrated.
#[derive(Clone, Copy, Debug)]
struct SpaceTime {
    /// The cell, in x.
    place: Part,
    /// The interval, in t.
    period: Part,
}

/// The residuals of the mass and momentum balance of the wave on a slope over a cell of width 1/64
/// and an interval of ½ of that, divided by the width: what the cell gains, plus what flows out
/// less what flows in, less the bed's force.
fn balance_on_a_slope(region: SpaceTime) -> [f64; 2] {
    let SpaceTime { place, period } = region;
    let (width, length) = (place.end - place.start, period.end - period.start);
    assert_eq!(width.to_bits(), (1.0_f64 / 64.0).to_bits(), "the cell's width");
    assert_eq!(length.to_bits(), (0.5 * width).to_bits(), "the interval is half of it");
    let sample = |position: f64, time: f64| sampled_wave_on_a_slope(Point { position, time });
    let held = |time: f64| mean_over(place, |position| sample(position, time));
    let passed = |position: f64| {
        mean_over(period, |time| {
            let [depth, along, ..] = sample(position, time);
            State { depth, velocity: [along / depth, 0.0] }.flux()
        })
    };
    let ([depth_before, along_before, ..], [depth_after, along_after, ..]) =
        (held(period.start), held(period.end));
    let ([mass_in, push_in, ..], [mass_out, push_out, ..]) =
        (passed(place.start), passed(place.end));
    let [depth, ..] = mean_over(period, held);
    // −g ∂b/∂x, from the bed itself.
    let fall = GRAVITY * (slope_bed(place.start) - slope_bed(place.end)) * 64.0;
    let force = length * fall * depth;
    assert!(force > 1.0e-3, "the bed pushes the water: {force}");
    [
        (depth_after - depth_before) + 0.5 * (mass_out - mass_in),
        (along_after - along_before) + 0.5 * (push_out - push_in) - force,
    ]
}

// Goal: the wave on a slope is a solution of the shallow water equations with the bed's force, so a
// wrong shift, velocity or slope in the statement of the problem is caught (the plan,
// `m3-reference-bed`). Method: the mass and momentum balances over cells of width 1/64 and
// intervals of 1/128 up to t = ⅛, each integral by the Gauss–Legendre rule on eight nodes, within
// `SHALLOW_WATER_SLOPE_BALANCE_ROUNDING`. The cells are those from x = 9/64 on, the window's among
// them: the kink that the profile's wrap carries reaches t + t² = 9/64, and behind it the rule's
// error is not bounded.
#[test]
fn the_wave_on_a_slope_satisfies_the_balance_laws() {
    let allowed = SHALLOW_WATER_SLOPE_BALANCE_ROUNDING * f64::EPSILON;
    for interval in 0..16_u32 {
        let period =
            Part { start: f64::from(interval) / 128.0, end: f64::from(interval + 1) / 128.0 };
        assert!(period.end <= SLOPE_END_TIME, "the run's times");
        for cell in 9..64_u32 {
            let place = Part { start: f64::from(cell) / 64.0, end: f64::from(cell + 1) / 64.0 };
            let region = SpaceTime { place, period };
            for (residual, law) in balance_on_a_slope(region).into_iter().zip(["h", "hu"]) {
                assert!(
                    residual.abs() <= allowed,
                    "{region:?}: {law} is out of balance by {residual:e}",
                );
            }
        }
    }
    assert_eq!(FALL.to_bits(), 2.0_f64.to_bits(), "the exact averages have the same slope");
}

// Goal: the window of the wave on a slope sees nothing of the boundaries, where the solution is not
// exact, but for the scheme's own signals. Method: |u| + c is at most 3 · 9/8 − 2 + 2 · ⅛ = 1.625,
// c being at most 9/8 and u at most 2 (c − 1) + 2t, which the solution sampled at 65 places and 17
// times keeps to and reaches at the crest at t = ⅛. At that speed a characteristic from a boundary
// goes 0.203 by then, and the window that the error reads starts and ends ¼ inside.
#[test]
fn no_characteristic_from_a_boundary_reaches_the_window() {
    let bound = 1.625;
    let rounding = SHALLOW_WATER_SIMPLE_WAVE_FOOT_ROUNDING * f64::EPSILON;
    let mut fastest = 0.0;
    for moment in 0..=16_u32 {
        let time = SLOPE_END_TIME * f64::from(moment) / 16.0;
        for place in 0..=64_u32 {
            let point = Point { position: f64::from(place) / 64.0, time };
            let [depth, along, ..] = sampled_wave_on_a_slope(point);
            let state = State { depth, velocity: [along / depth, 0.0] };
            fastest = larger(fastest, state.velocity[0].abs() + state.celerity());
        }
    }
    assert!((fastest - bound).abs() <= rounding, "the fastest signal has the speed {fastest}");
    let reach = bound * SLOPE_END_TIME;
    assert!(reach < 0.204, "a characteristic from a boundary goes {reach}");
    for cells in super::smooth::RESOLUTIONS {
        let edges: Box<[f64]> = (0..cells).map(|cell| f64::from(cell) / f64::from(cells)).collect();
        let window = SmoothWave::Slope.judged(&edges);
        let (first, last) = (window[0], window[window.len() - 1] + f64::from(cells).recip());
        assert_eq!(first.to_bits(), 0.25_f64.to_bits(), "the window starts at ¼");
        assert_eq!(last.to_bits(), 0.75_f64.to_bits(), "and ends at ¾");
        assert!(reach < first, "nothing from x = 0 reaches the window");
        assert!(1.0 - reach > last, "nor from x = 1");
    }
}

/// The initial averages of the wave on a slope on [−½, 3/2] with cells of width 1/`cells`: the
/// periodic continuation of the depth and the momenta, over the same slope.
fn wide_slope(cells: u32) -> ShallowWaterInitial {
    let narrow = SmoothRun::new(SmoothWave::Slope, cells).initial();
    let half = CellCount::new(cells.div_euclid(2)).to_usize();
    let rows = ShallowWaterVariable::ALL.map(|variable| -> Box<[f64]> {
        let row = narrow.averages(variable);
        if variable == ShallowWaterVariable::Bed {
            let middle = |cell: u32| (f64::from(cell) + 0.5) / f64::from(cells) - 0.5;
            (0..2 * cells).map(|cell| slope_bed(middle(cell))).collect()
        } else {
            row[half..].iter().chain(row).chain(&row[..half]).copied().collect()
        }
    });
    let [_, _, _, bed] = &rows;
    let own = narrow.averages(ShallowWaterVariable::Bed);
    assert_eq!(&bed[half..half + own.len()], own, "the middle half is the narrow domain");
    assert_eq!(bed.len(), 2 * own.len(), "the domain is twice as wide");
    ShallowWaterInitial::new(GRAVITY, Boundary::Outflow, rows)
}

/// The averages of the control `S` for the wave on a slope on the narrow domain's cells, from a run
/// on [−½, 3/2]. A contract's domain is [0, 1], so the run is that of x′ = (x + ½)/2 to half the
/// time, under which the equations and every step of a scheme keep their form.
fn wide_averages<S: ShallowWaterScheme>(cells: u32) -> [Box<[f64]>; 4] {
    let initial = wide_slope(cells);
    let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), &initial);
    let ended = run_to_end::<SteppedShallowWater<S>>(
        &problem,
        0.5 * SLOPE_END_TIME,
        Check::Finite,
        "wide slope",
    );
    let averages = ended.unwrap_or_else(|failure| panic!("a control fails: {failure}")).averages;
    let (half, whole) =
        (CellCount::new(cells.div_euclid(2)).to_usize(), CellCount::new(cells).to_usize());
    assert_eq!(averages.len(), 8 * whole, "twice the cells, of four variables");
    assert_eq!(half + half, whole, "the narrow domain is the middle half");
    ShallowWaterVariable::ALL
        .map(|variable| shallow_water_row(&averages, variable)[half..half + whole].into())
}

/// Asserts that the boundaries move the averages of the control `S` in the window by at most
/// `SHALLOW_WATER_WINDOW_SHARE` of their error at every N, and so change the error by no more.
fn the_window_is_clean<S: ShallowWaterScheme>() {
    let slope = SmoothWave::Slope;
    for cells in super::smooth::RESOLUTIONS {
        let run = SmoothRun::new(slope, cells);
        let (own, wide) = (smooth_averages_of::<S>(run), wide_averages::<S>(cells));
        let [error, alone] = [&own, &wide].map(|rows| {
            run.error(rows.each_ref().map(|row| &**row))
                .unwrap_or_else(|message| panic!("the runs are finite: {message}"))
        });
        let moved = own.iter().zip(&wide).flat_map(|(one, other)| {
            let pairs = slope.judged(one).iter().zip(slope.judged(other));
            pairs.map(|(near, far)| (near - far).abs())
        });
        let added = sum_compensated(moved) / f64::from(cells);
        assert!(added > 0.0, "N = {cells}: the runs differ, as their boundaries do");
        assert!(
            added <= SHALLOW_WATER_WINDOW_SHARE * alone,
            "N = {cells}: the boundaries move the window by {added:e}, of an error of {alone:e}",
        );
        let change = (error - alone).abs();
        let rounding = f64::EPSILON;
        assert!(change <= added + rounding, "N = {cells}: the error changes by {change:e}");
    }
}

/// What a test asserts of each family of controls, chosen at compile time.
trait Claim {
    /// Asserts it of donor cell with forward Euler and each flux that the claim is about.
    fn donor_cell();
    /// Asserts it of PLM with `L` and `I` and each flux that the claim is about.
    fn plm<L: Slope, I: Stages>();
}

/// Asserts the claim `C` of every family of controls. The families share nothing and each is
/// deterministic, so a thread for each changes the test's time alone.
fn holds_for_every_family<C: Claim>() {
    let finished = thread::scope(|scope| {
        let running = [
            scope.spawn(C::donor_cell),
            scope.spawn(C::plm::<Minmod, Rk2>),
            scope.spawn(C::plm::<Minmod, Rk3>),
            scope.spawn(C::plm::<VanLeer, Rk2>),
            scope.spawn(C::plm::<VanLeer, Rk3>),
            scope.spawn(C::plm::<Central, Rk2>),
            scope.spawn(C::plm::<Central, Rk3>),
        ];
        running
            .into_iter()
            .map(|family| family.join().unwrap_or_else(|failure| resume_unwind(failure)))
            .count()
    });
    assert_eq!(finished, 7, "every family ran to its end");
}

/// Claims that the boundaries leave the window of the wave on a slope alone
/// ([`the_window_is_clean`]).
struct CleanWindow;

impl Claim for CleanWindow {
    fn donor_cell() {
        assert_eq!(DONOR_CELL.formal_order, 1, "donor cell is of order 1");
        assert_eq!(
            SmoothWave::Slope.boundary(),
            Boundary::Outflow,
            "boundaries that are not exact"
        );
        the_window_is_clean::<DonorCell<Llf>>();
        the_window_is_clean::<DonorCell<Hlle>>();
        the_window_is_clean::<DonorCell<Godunov>>();
    }

    fn plm<L: Slope, I: Stages>() {
        assert_eq!(plm_properties::<L, I>().formal_order, 2, "PLM is of order 2");
        assert_eq!(
            SmoothWave::Slope.boundary(),
            Boundary::Outflow,
            "boundaries that are not exact"
        );
        the_window_is_clean::<Plm<L, I, Llf>>();
        the_window_is_clean::<Plm<L, I, Hlle>>();
    }
}

// Goal: the error in the window of the wave on a slope is the scheme's own and not the boundaries',
// so its order and its ceilings judge the scheme (the plan, `m3-reference-bed`, The window's
// margin). Method: each control again on [−½, 3/2], whose boundaries lie ½ further from the window.
// The L1 distance of the two runs in the window, which bounds the change of the error, is at most
// `SHALLOW_WATER_WINDOW_SHARE` of the wide run's error at N = 64, 128 and 256. It is largest for
// minmod with SSP-RK2: 7.9 %, 2.0 % and 0.2 %.
#[test]
fn the_boundaries_add_little_to_the_error_in_the_window() {
    const { assert!(SHALLOW_WATER_WINDOW_SHARE < 1.0, "the error is mostly the scheme's") };
    holds_for_every_family::<CleanWindow>();
}

/// Asserts that the control `S` with `properties` and `solver` passes every check over a bed that
/// they select.
fn passes_every_bed_check<S: ShallowWaterScheme>(properties: &Properties, solver: RiemannSolver) {
    let ceilings = if properties.formal_order == 1 { 0 } else { 2 };
    let selected = bed_checks(properties, solver);
    assert_eq!(selected.len(), 2 + ceilings, "the order on both solutions, and the ceilings");
    let failures = check_shallow_water_bed::<S>(properties, solver);
    let lines: Vec<String> = failures.iter().map(ToString::to_string).collect();
    let method = properties.method;
    assert!(lines.is_empty(), "{method} with {solver:?} fails:\n{}", lines.join("\n"));
}

/// Claims that the controls with the bed's force pass every check over a bed.
struct PassesOverABed;

impl Claim for PassesOverABed {
    /// Order 1 has no ceiling over a bed, so Godunov's flux needs no solver of its own.
    fn donor_cell() {
        assert_eq!(DONOR_CELL.formal_order, 1, "donor cell is of order 1");
        let selected = bed_checks(&DONOR_CELL, Hlle::SOLVER);
        assert!(selected.iter().all(|check| check.name() == "order"), "no ceiling: {selected:?}");
        passes_every_bed_check::<DonorCell<Llf>>(&DONOR_CELL, Llf::SOLVER);
        passes_every_bed_check::<DonorCell<Hlle>>(&DONOR_CELL, Hlle::SOLVER);
        passes_every_bed_check::<DonorCell<Godunov>>(&DONOR_CELL, Hlle::SOLVER);
    }

    fn plm<L: Slope, I: Stages>() {
        let properties = plm_properties::<L, I>();
        assert_eq!(properties.formal_order, 2, "PLM is of order 2");
        assert_ne!(Llf::SOLVER, Hlle::SOLVER, "each solver has a ceiling of its own");
        passes_every_bed_check::<Plm<L, I, Llf>>(&properties, Llf::SOLVER);
        passes_every_bed_check::<Plm<L, I, Hlle>>(&properties, Hlle::SOLVER);
    }
}

// Goal: the checks over a bed that is not flat pass a correct scheme, so an order, a ceiling or an
// exact average that fails everything is caught. Method: donor cell with LLF, HLLE and Godunov's
// flux, and PLM with each limiter and each of LLF and HLLE under SSP-RK2 and SSP-RK3, against every
// check of `bed_checks`. `every_smooth_control_passes_every_check_of_its_properties` runs the same
// controls against all the others.
#[test]
fn every_bed_control_passes_every_check_of_its_properties() {
    let both = [SmoothWave::OVER_A_FLAT_BED, SmoothWave::OVER_A_BED].concat();
    assert_eq!(both, SmoothWave::ALL, "each solution is checked here or among the smooth waves");
    holds_for_every_family::<PassesOverABed>();
}

/// Asserts that the averages of the control `S`, with twice their error, are above the ceiling over
/// each bed of the row with `properties` and `solver`, at one N at least.
fn twice_the_error_fails<S: ShallowWaterScheme>(properties: &Properties, solver: RiemannSolver) {
    let Properties { formal_order, method, .. } = *properties;
    let selected = bed_checks(properties, solver);
    for wave in SmoothWave::OVER_A_BED {
        let check = ShallowWaterCheck::ErrorCeiling { wave, formal_order, method, solver };
        assert!(selected.contains(&check), "the row selects {check}");
        let verdicts = super::smooth::RESOLUTIONS.map(|cells| {
            let run = SmoothRun::new(wave, cells);
            let (averages, exact) = (smooth_averages_of::<S>(run), run.exact());
            let doubled = [0, 1, 2, 3].map(|part| -> Box<[f64]> {
                let pairs = averages[part].iter().zip(&exact[part]);
                pairs.map(|(average, truth)| truth + 2.0 * (average - truth)).collect()
            });
            ceiling_verdict(check, run, doubled.each_ref().map(|row| &**row))
        });
        let above = |failure: &ShallowWaterFailure| failure.message.contains("above the ceiling");
        assert!(
            verdicts.iter().any(|verdict| verdict.as_ref().is_err_and(above)),
            "{method} with {solver:?}: twice the error on the {} passes at every N",
            wave.label(),
        );
    }
}

/// Claims that twice the error of each PLM control is above its row's ceilings over a bed.
struct FailsWithTwiceTheError;

impl Claim for FailsWithTwiceTheError {
    /// Order 1 has no ceiling over a bed, so none can fail it.
    fn donor_cell() {
        let run = SmoothRun::new(SmoothWave::Slope, 64);
        let exact = run.exact();
        let rows = exact.each_ref().map(|row| &**row);
        for solver in [Llf::SOLVER, Hlle::SOLVER] {
            let none = error_ceiling_on_averages(&DONOR_CELL, solver, run, rows)
                .expect_err("order 1 has no ceiling over a bed");
            assert!(none.message.contains("no error ceiling"), "it says so: {none}");
        }
        assert_eq!(DONOR_CELL.formal_order, 1, "donor cell is of order 1");
    }

    fn plm<L: Slope, I: Stages>() {
        let properties = plm_properties::<L, I>();
        assert_eq!(properties.formal_order, 2, "PLM is of order 2");
        assert_ne!(Llf::SOLVER, Hlle::SOLVER, "each solver has a ceiling of its own");
        twice_the_error_fails::<Plm<L, I, Llf>>(&properties, Llf::SOLVER);
        twice_the_error_fails::<Plm<L, I, Hlle>>(&properties, Hlle::SOLVER);
    }
}

// Goal: each ceiling over a bed catches a scheme that converges at the right order with too large
// an error (ADR-0007), so one that is too high, or read from another column of the table, is
// caught. Method: the exact averages plus twice the error of each PLM control. The ceiling is 1.5
// times the control's largest error · N², so twice the error is above it at the N of that largest
// one, for both solutions and every row. The controls themselves pass
// (`every_bed_control_passes_every_check_of_its_properties`).
#[test]
fn twice_the_error_fails_each_ceiling_over_a_bed() {
    const { assert!(ERROR_CEILING_FACTOR < 2.0, "twice the error is above the ceiling") };
    holds_for_every_family::<FailsWithTwiceTheError>();
}

/// Asserts that the control `S`, which changes nothing, fails every check on the wave on a slope
/// that a row with `properties` and `solver` runs, and none on the steady flow.
fn fails_on_the_slope_alone<S: ShallowWaterScheme>(properties: &Properties, solver: RiemannSolver) {
    let selected = bed_checks(properties, solver);
    let expected: Vec<ShallowWaterCheck> =
        selected.iter().copied().filter(|check| check.wave() == Some(SmoothWave::Slope)).collect();
    assert_eq!(2 * expected.len(), selected.len(), "each solution has the same checks");
    let failures = check_shallow_water_bed::<S>(properties, solver);
    let failed: Vec<ShallowWaterCheck> = failures.iter().map(|failure| failure.check).collect();
    assert_eq!(failed, expected, "{} with {solver:?}: {failures:?}", properties.method);
}

// Goal: a scheme that changes nothing is caught over a bed. The steady flow cannot catch it, since
// the exact averages do not move, so the wave on a slope has to (ADR-0042, point 2). Method: donor
// cell, and PLM with minmod and SSP-RK2, with neither a flux nor the bed's force. Each fails the
// order on the wave on a slope, and PLM the ceiling there too. Neither fails on the steady flow,
// where the averages keep their bits and so have no error.
#[test]
fn a_scheme_that_changes_nothing_fails_on_the_slope_alone() {
    type Nothing = DonorCell<Still, AsDeclared, NoForce>;
    fails_on_the_slope_alone::<Nothing>(&DONOR_CELL, Llf::SOLVER);
    let second = plm_properties::<Minmod, Rk2>();
    fails_on_the_slope_alone::<Plm<Minmod, Rk2, Still, NoForce>>(&second, Llf::SOLVER);
    let run = SmoothRun::new(SmoothWave::Slope, 64);
    let (kept, initial) = (smooth_averages_of::<Nothing>(run), run.initial());
    for (row, variable) in kept.iter().zip(ShallowWaterVariable::ALL) {
        assert_eq!(&**row, initial.averages(variable), "{variable:?} does not change");
    }
}

/// The one shallow water row of `method` with the Riemann solver of `F`, among those of
/// `crate::combinations::rows_with`.
fn row_with<F: Solver>(method: Method) -> &'static Row {
    let name = match F::SOLVER {
        RiemannSolver::Llf => "hydrostatic LLF",
        RiemannSolver::Hlle => "hydrostatic HLLE",
        RiemannSolver::Hllc => "hydrostatic HLLC",
    };
    let mut rows = rows_with(name).iter().filter(|row| {
        let ours = row.properties.method == method && row.combination.riemann_solver == name;
        row.properties.system == System::ShallowWater && ours
    });
    let row = rows.next().expect("every control has its row");
    assert!(rows.next().is_none(), "{method} with {name} has one row");
    let Combination { system, reconstruction, integrator, .. } = row.combination;
    assert_eq!(system, "Shallow", "{}: its name says shallow water", row.combination);
    let spelled = format!("{reconstruction} with {integrator}");
    assert_eq!(spelled, method.to_string(), "{}: its name is its method's", row.combination);
    row
}

/// Runs the control `S`, of `method` with the Riemann solver of `F`, against every check that the
/// properties of its one row select, over a flat bed and over others, and returns 1, the rows it
/// served.
fn holds_on_its_row<S: ShallowWaterScheme, F: Solver>(method: Method) -> u32 {
    let row = row_with::<F>(method);
    assert!(COURANT_NUMBER < row.courant_limit, "{}: the runs' ν", row.combination);
    assert!(row.properties.well_balanced, "{}: the lake at rest is checked", row.combination);
    passes_every_smooth_check::<S>(&row.properties, F::SOLVER);
    passes_every_bed_check::<S>(&row.properties, F::SOLVER);
    1
}

/// Runs the donor-cell controls, one per Riemann solver, against their rows, and returns the rows
/// they served.
fn donor_cell_holds() -> u32 {
    let method = Method::DonorCellForwardEuler;
    assert_ne!(Llf::SOLVER, Hlle::SOLVER, "each solver has a row of its own");
    let served = holds_on_its_row::<DonorCell<Llf>, Llf>(method)
        + holds_on_its_row::<DonorCell<Hlle>, Hlle>(method);
    assert_eq!(served, 2, "one row per solver");
    served
}

/// Runs the controls of PLM with `L` and `I`, one per Riemann solver, against their rows, and
/// returns the rows they served.
fn plm_holds<L: Slope, I: Stages>() -> u32 {
    let method = method_of::<L, I>();
    assert!(matches!(method, Method::Plm { .. }), "{method} is PLM");
    let served = holds_on_its_row::<Plm<L, I, Llf>, Llf>(method)
        + holds_on_its_row::<Plm<L, I, Hlle>, Hlle>(method);
    assert_eq!(served, 2, "one row per solver");
    served
}

// Goal: every shallow water row's claims hold on `reference`'s own scheme of the row's method and
// Riemann solver at the runs' Courant number, and the scheme keeps every depth positive, so a row
// that claims too much fails before the solver exists. Method: for each of the 14 controls, find
// the one shallow water row of `crate::combinations::TABLE` with its method and Riemann solver, and
// run the control against every check that the row's own properties select: the generic ones, the
// lake at rest among them, and the boundary ones, those against the exact Riemann solutions,
// outflow among them, those on the smooth waves, and those over a bed that is not flat. Every
// shallow water row must have its control. The controls share nothing and each is deterministic, so
// a thread for donor cell and one for each limiter and integrator change the test's time alone.
#[test]
fn every_shallow_water_row_holds_on_its_control() {
    let served: u32 = thread::scope(|scope| {
        let running = [
            scope.spawn(donor_cell_holds),
            scope.spawn(plm_holds::<Minmod, Rk2>),
            scope.spawn(plm_holds::<Minmod, Rk3>),
            scope.spawn(plm_holds::<VanLeer, Rk2>),
            scope.spawn(plm_holds::<VanLeer, Rk3>),
            scope.spawn(plm_holds::<Central, Rk2>),
            scope.spawn(plm_holds::<Central, Rk3>),
        ];
        assert_eq!(running.len(), 7, "a thread per family");
        running
            .into_iter()
            .map(|family| family.join().unwrap_or_else(|failure| resume_unwind(failure)))
            .sum()
    });
    let rows: u32 =
        TABLE.iter().filter(|row| row.properties.system == System::ShallowWater).map(|_| 1).sum();
    assert_eq!(rows, 14, "the plan's fourteen rows");
    assert_eq!(served, rows, "every shallow water row has its control");
}

// Goal: the control's HLLC is HLLE with the contact restored, as its doc comment derives, so the
// ceilings are measured from the scheme that the rows name. Method: at faces of subcritical and
// supercritical flow to either side, with jumps of h, u and v, the fluxes of h, hu and b are HLLE's
// bit for bit, and those of h and hv are the ones of Toro's star states, F(U_K) + S_K (U*_K − U_K)
// on the side of the contact speed S*, up to rounding; the mirrored face has the mirrored flux, bit
// for bit; and a jump of v in water at rest has no flux of hv, where HLLE has one.
#[test]
fn the_hllc_flux_restores_the_contact_between_hlles_waves() {
    let water = |depth: f64, normal: f64, transverse: f64| State {
        depth: depth / GRAVITY,
        velocity: [normal, transverse],
    };
    for normal in [-2.0, -0.75, -0.25, 0.25, 0.75, 2.0] {
        let face =
            Face { left: water(1.0, normal, 0.5), right: water(0.75, normal + 0.125, -0.25) };
        let (flux, hlle) = (Hllc::flux(&face), Hlle::flux(&face));
        for part in [0, 1, 3] {
            assert_eq!(flux[part].to_bits(), hlle[part].to_bits(), "u = {normal}: HLLE's {part}");
        }
        let textbook = star_flux(&face);
        for (found, expected) in [(flux[0], textbook[0]), (flux[2], textbook[1])] {
            let allowed = SHALLOW_WATER_EXACT_AVERAGE_ROUNDING * f64::EPSILON;
            assert!((found - expected).abs() <= allowed, "u = {normal}: {found} is {expected}");
        }
        let mirrored =
            Hllc::flux(&Face { left: face.right.mirrored(), right: face.left.mirrored() });
        let negated = [-flux[0], flux[1], -flux[2]];
        for (own, other) in negated.into_iter().zip(mirrored) {
            assert_eq!(own.to_bits(), other.to_bits(), "u = {normal}: the flux is reflected");
        }
    }
    let still = Face { left: water(1.0, 0.0, 0.5), right: water(1.0, 0.0, -0.25) };
    assert_eq!(Hllc::flux(&still)[2].to_bits(), 0.0_f64.to_bits(), "the jump of v stays");
    assert!(Hlle::flux(&still)[2] > 0.0, "HLLE smears it");
}

// Goal: HLLC takes v from the side that the water comes from by the sign of the flux of h, not by
// that of u, which `the_hllc_flux_restores_the_contact_between_hlles_waves` does not tell apart: at
// each of its faces with flow the two agree. Method: a dam break from rest, u = 0 on both sides,
// with a jump of v: the water flows from the deeper side, so the flux of hv is that of h times the
// v of that side, bit for bit, whichever side it is.
#[test]
fn the_hllc_flux_of_a_dam_break_from_rest_takes_v_from_the_deeper_side() {
    let at_rest =
        |depth: f64, transverse: f64| State { depth: depth / GRAVITY, velocity: [0.0, transverse] };
    let (deep, shallow) = (at_rest(1.0, 0.5), at_rest(0.5, -0.25));
    let from_the_left = Hllc::flux(&Face { left: deep, right: shallow });
    assert!(from_the_left[0] > 0.0, "the water flows to the right");
    assert_eq!(from_the_left[2].to_bits(), (from_the_left[0] * 0.5).to_bits(), "the left v");
    let from_the_right = Hllc::flux(&Face { left: shallow, right: deep });
    assert!(from_the_right[0] < 0.0, "the water flows to the left");
    assert_eq!(from_the_right[2].to_bits(), (from_the_right[0] * 0.5).to_bits(), "the right v");
}

/// The fluxes of h and hv of HLLC at `face` from its star states, as Toro writes them: that of the
/// left or right state outside the fan, and else F(`U_K`) + `S_K` (U*_K − `U_K`), with U*_K = h*
/// (1, `v_K`), h* = `h_K` (`S_K` − `u_K`)/(`S_K` − S*).
fn star_flux(face: &Face) -> [f64; 2] {
    let (bounds, Face { left, right }) = (face.bounds(), *face);
    let ([before, _], [after, _]) = (left.velocity, right.velocity);
    let taken_left = left.depth * (before - bounds.lower);
    let taken_right = right.depth * (after - bounds.upper);
    let contact =
        (bounds.lower * taken_right - bounds.upper * taken_left) / (taken_right - taken_left);
    let (state, outer) = if contact >= 0.0 { (left, bounds.lower) } else { (right, bounds.upper) };
    let [normal, transverse] = state.velocity;
    let own = [state.depth * normal, state.depth * normal * transverse];
    assert!(bounds.lower < contact, "the contact lies above the lower bound");
    assert!(contact < bounds.upper, "and below the upper one");
    if bounds.lower >= 0.0 || bounds.upper <= 0.0 {
        return own;
    }
    let star = state.depth * (outer - normal) / (outer - contact);
    let gained = outer * (star - state.depth);
    [own[0] + gained, own[1] + gained * transverse]
}

/// Claims that the controls with HLLC hold on their rows.
struct HllcHoldsOnItsRows;

impl Claim for HllcHoldsOnItsRows {
    fn donor_cell() {
        let served = holds_on_its_row::<DonorCell<Hllc>, Hllc>(Method::DonorCellForwardEuler);
        assert_eq!(served, 1, "donor cell has a row");
        assert_eq!(DONOR_CELL, row_with::<Hllc>(DONOR_CELL.method).properties, "with its claims");
    }

    fn plm<L: Slope, I: Stages>() {
        let method = method_of::<L, I>();
        assert!(matches!(method, Method::Plm { .. }), "{method} is PLM");
        let served = holds_on_its_row::<Plm<L, I, Hllc>, Hllc>(method);
        assert_eq!(served, 1, "{method} has a row");
    }
}

// Goal: the claims of each of the seven rows of hydrostatic HLLC hold on `reference`'s own scheme
// of its method and that flux, at the runs' Courant number, before the solver runs them. Method: as
// `every_shallow_water_row_holds_on_its_control`, with the rows of
// `crate::combinations::HYDROSTATIC_HLLC_ROWS`: every check in 1D that the row's own properties
// select. `crate::multi_axis` runs those on the vortex.
#[test]
fn every_hydrostatic_hllc_row_holds_on_its_control() {
    let rows = rows_with("hydrostatic HLLC");
    assert_eq!(rows.len(), 7, "one row for each family of controls");
    holds_for_every_family::<HllcHoldsOnItsRows>();
}

/// Claims that a scheme with HLLC that leaves the transverse momentum as it was, or has too large
/// an error in it, fails the checks on the shear wave.
struct HllcFailsWithAWrongTransverseMomentum;

impl Claim for HllcFailsWithAWrongTransverseMomentum {
    fn donor_cell() {
        type StillDonor = Stepping<StillAcross<Donor<Hllc, AsDeclared>>>;
        doubled_fails::<Hllc>();
        fails_the_shear_wave_alone::<StillDonor>(&DONOR_CELL, Hllc::SOLVER);
        fails_every_ceiling::<DonorCell<Hlle>>(&DONOR_CELL, &[Hllc::SOLVER], SmoothWave::Shear);
        assert_ne!(Hllc::SOLVER, Hlle::SOLVER, "each solver has a ceiling of its own");
    }

    fn plm<L: Slope, I: Stages>() {
        type StillPlm<L, I> = Stepping<StillAcross<Linear<L, I, Hllc>>>;
        let properties = plm_properties::<L, I>();
        assert_eq!(properties.formal_order, 2, "PLM is of order 2");
        let shear = SmoothWave::Shear;
        fails_the_shear_wave_alone::<StillPlm<L, I>>(&properties, Hllc::SOLVER);
        fails_every_ceiling::<StillPlm<L, I>>(&properties, &[Hllc::SOLVER], shear);
        twice_the_error_fails::<Plm<L, I, Hllc>>(&properties, Hllc::SOLVER);
    }
}

// Goal: the ceilings of the rows of hydrostatic HLLC catch a wrong transverse momentum, the one
// part in which HLLC differs from HLLE. Method: on the shear wave, donor cell with twice HLLC's
// dissipation, and with HLLE's flux, fail the derived ceiling at every N, and donor cell and PLM
// that leave hv as it was fail the order and the ceiling there and nothing on the simple wave. Over
// the beds, twice each PLM control's error is above its ceiling.
#[test]
fn the_hydrostatic_hllc_ceilings_catch_a_wrong_transverse_momentum() {
    let selected = smooth_checks(&DONOR_CELL, Hllc::SOLVER);
    assert_eq!(selected.len(), 3, "order 1 has a ceiling on the shear wave alone");
    holds_for_every_family::<HllcFailsWithAWrongTransverseMomentum>();
}

/// Claims that the controls without the bed's force fail the order over both beds.
struct FailsWithoutASource;

impl Claim for FailsWithoutASource {
    fn donor_cell() {
        let Properties { formal_order, method, .. } = DONOR_CELL;
        assert_eq!(formal_order, 1, "donor cell is of order 1");
        assert_eq!(method.stages(), 1, "forward Euler has one stage");
        for wave in SmoothWave::OVER_A_BED {
            fails_the_order::<DonorCell<Llf, AsDeclared, NoForce>>(wave, formal_order, method);
            fails_the_order::<DonorCell<Hlle, AsDeclared, NoForce>>(wave, formal_order, method);
        }
    }

    fn plm<L: Slope, I: Stages>() {
        let Properties { formal_order, method, .. } = plm_properties::<L, I>();
        assert_eq!(formal_order, 2, "PLM is of order 2");
        assert_eq!(method.stages(), I::INTEGRATOR.stages(), "the row's method");
        for wave in SmoothWave::OVER_A_BED {
            fails_the_order::<Plm<L, I, Llf, NoForce>>(wave, formal_order, method);
            fails_the_order::<Plm<L, I, Hlle, NoForce>>(wave, formal_order, method);
        }
    }
}

// Goal: a scheme whose water does not feel the bed is caught by the order on each of the two
// solutions (the plan, `m3-reference-bed`, Negative controls). Method: donor cell and PLM, each
// limiter, solver and integrator, without the source. Their errors do not shrink: the finest pair's
// ratio is 0.99 to 1.00, where order 1 needs 1.866. With the source the same code passes
// (`every_bed_control_passes_every_check_of_its_properties`).
#[test]
fn a_control_without_the_bed_source_fails_the_order_over_both_beds() {
    assert_eq!(NoForce::in_stage(&[1.0], &[2.0]), None, "the control applies no force");
    holds_for_every_family::<FailsWithoutASource>();
}

/// Asserts that PLM with `L`, `I` and `F` and the source of each step's first stage fails the order
/// on the wave on a slope, and passes it on the steady flow, which cannot see the flaw.
fn first_stage_source_fails<L: Slope, I: Stages, F: Flux>() {
    let method = method_of::<L, I>();
    assert!(method.stages() >= 2, "a later stage exists");
    fails_the_order::<Plm<L, I, F, FirstStageForce>>(SmoothWave::Slope, 2, method);
    let steady = ShallowWaterCheck::Order { wave: SmoothWave::Steady, formal_order: 2, method };
    let blind = run_exact_check::<Plm<L, I, F, FirstStageForce>>(steady);
    assert_eq!(blind, Ok(()), "{method}: a steady flow has the same source in every stage");
}

/// Claims that the source of a step's first stage in every stage fails the order on a slope for a
/// method of more than one stage.
struct FailsWithTheFirstStagesSource;

impl Claim for FailsWithTheFirstStagesSource {
    /// Forward Euler's one stage is its first, so its source is right.
    fn donor_cell() {
        assert_eq!(DONOR_CELL.method.stages(), 1, "forward Euler has one stage");
        let failures = check_shallow_water_bed::<DonorCell<Hlle, AsDeclared, FirstStageForce>>(
            &DONOR_CELL,
            Hlle::SOLVER,
        );
        assert!(failures.is_empty(), "the first stage is the only one: {failures:?}");
    }

    fn plm<L: Slope, I: Stages>() {
        assert!(L::LIMITER.is_some(), "a row's limiter");
        assert!(I::INTEGRATOR.stages() >= 2, "a later stage exists");
        first_stage_source_fails::<L, I, Llf>();
        first_stage_source_fails::<L, I, Hlle>();
    }
}

// Goal: a source that a scheme computes once a step, from the water the step starts from, is
// caught, which neither the lake at rest nor the steady flow can do (the plan, What each source
// check can and cannot see). Method: PLM with each limiter, solver and integrator and the source of
// the first stage in every stage. On the wave on a slope the finest pair's error ratio is 2.07 to
// 2.60, where order 2 needs 3.482 with minmod and 3.732 with the others. Donor cell, whose first
// stage is its only one, passes with it.
#[test]
fn a_source_kept_from_the_first_stage_fails_the_order_on_a_slope() {
    let (own, first) = ([1.0], [2.0]);
    assert_eq!(BedForce::in_stage(&own, &first), Some(&own[..]), "a sound scheme's own stage");
    assert_eq!(FirstStageForce::in_stage(&own, &first), Some(&first[..]), "the control's first");
    holds_for_every_family::<FailsWithTheFirstStagesSource>();
}

// Goal: a shallow water row that lacks a boundary type that a solution over a bed needs is
// refused, not left without its checks. Method: a periodic row, which could not run the wave on a
// slope; the selection panics.
#[test]
#[should_panic(expected = "declares periodic and outflow boundaries")]
fn a_shallow_water_row_without_outflow_is_refused_over_a_bed() {
    let periodic = Properties { boundaries: &[Boundary::Periodic], ..DONOR_CELL };
    let selected = bed_checks(&periodic, RiemannSolver::Llf);
    assert!(selected.is_empty(), "unreachable: the row must be refused");
}
