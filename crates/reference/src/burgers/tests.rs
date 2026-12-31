//! The self-tests of `crate::burgers`: the exact averages against the published formulas, a
//! quadrature and their mass; the bisection's limit; every positive control against every check
//! of its properties, the generic and boundary ones included, and every Burgers row of the table
//! against its control; and each negative control against the check that targets it.

use base::index::{CellCount, CellIndex};

use super::controls::{
    DonorCell, DonorRow, DoubleDissipation, FaceStates, Godunov, Hlle, Llf, NoOp, NonConservative,
    PlmBurgers, Roe, Row as _, Solver, Squared,
};
use super::exact::{FOOT_ITERATIONS, Point, Shape, Smooth, States, exact_cell_averages, foot};
use super::{
    BurgersCheck, END_TIME, Profile, RESOLUTIONS, RESOLUTIONS_ORDER_TWO, RiemannProblem,
    RiemannSolver, Run, Sign, cases, check_burgers_exact, checks, error_ceiling_on_averages,
    evolve, riemann_verdict, run_exact_check, transonic_rarefaction_on_averages,
};
use crate::checks::invariants::sum_compensated;
use crate::checks::plm::{Central, Minmod, Rk2, Rk3, Slope, Stages, VanLeer, method_of};
use crate::checks::{Check, godunov, run_burgers_check, run_burgers_checks};
use crate::combinations::{Row, TABLE};
use crate::contract::{Boundary, BurgersScheme, Method, Properties, System};
use crate::thresholds::{
    BURGERS_COURANT_NUMBER, BURGERS_EXACT_AVERAGE_ROUNDING, BURGERS_QUADRATURE_COEFFICIENT,
};

/// The resolutions of the exact averages' own tests: the runs', and two coarse ones.
const TEST_RESOLUTIONS: [u32; 6] = [4, 8, 32, 64, 128, 256];

/// The Simpson panels per cell of the quadrature test, each of two steps h = Δx / 32.
const PANELS: u32 = 16;

/// The two smooth profiles, c + b · 16 x² (1 − x)² with c = 1, b = ½, and its negation.
const SMOOTH: [Smooth; 2] =
    [Smooth { offset: 1.0, bump: 0.5 }, Smooth { offset: -1.0, bump: -0.5 }];

/// The properties of a donor-cell Burgers row: order 1, monotone and TVD.
const DONOR_CELL: Properties = Properties {
    system: System::Burgers,
    formal_order: 1,
    monotone: true,
    tvd: true,
    well_balanced: false,
    method: Method::DonorCellForwardEuler,
    boundaries: &[Boundary::Periodic],
};

/// A piece of a Riemann solution at t = ¼ from a published formula: a constant state, or the
/// centred rarefaction u = (x − x₀)/t (FVM §11.10).
#[derive(Clone, Copy, Debug)]
enum Piece {
    /// A constant state.
    Constant(f64),
    /// A centred fan from x₀.
    Fan(f64),
}

/// The solution of `problem` at t = ¼ as pieces between breakpoints, each written out from the
/// Rankine–Hugoniot speed s = ½ (`u_L` + `u_R`) (FVM §11.8) and the fan's ends x₀ + `u_L` t and
/// x₀ + `u_R` t (FVM §11.10), with the waves from x = 0 between `u_B` and `u_A` and from x = ½
/// between `u_A` and `u_B`.
fn published(problem: RiemannProblem) -> Vec<(f64, f64, Piece)> {
    let pieces: Vec<(f64, f64, Piece)> = match problem {
        // Problem 1, u_A = 2 and u_B = 1: a fan from 0 over [t, 2t] = [¼, ½] and a shock
        // from ½ at s = 3/2, at ½ + 3/8 = 7/8.
        RiemannProblem::One => vec![
            (0.0, 0.25, Piece::Constant(1.0)),
            (0.25, 0.5, Piece::Fan(0.0)),
            (0.5, 0.875, Piece::Constant(2.0)),
            (0.875, 1.0, Piece::Constant(1.0)),
        ],
        // Problem 2, u_A = −1 and u_B = 1: a stationary shock at 0 (s = 0) and a fan from ½ over
        // [½ − t, ½ + t] = [¼, ¾].
        RiemannProblem::Two => vec![
            (0.0, 0.25, Piece::Constant(-1.0)),
            (0.25, 0.75, Piece::Fan(0.5)),
            (0.75, 1.0, Piece::Constant(1.0)),
        ],
        // Problem 3, u_A = 2 and u_B = −1: a fan from 0 over [−t, 2t] = [−¼, ½], its copy from 1
        // over [¾, 1], and a shock from ½ at s = ½, at ½ + ⅛ = 5/8.
        RiemannProblem::Three => vec![
            (0.0, 0.5, Piece::Fan(0.0)),
            (0.5, 0.625, Piece::Constant(2.0)),
            (0.625, 0.75, Piece::Constant(-1.0)),
            (0.75, 1.0, Piece::Fan(1.0)),
        ],
    };
    for pair in pieces.windows(2) {
        let &[(_, end, _), (start, _, _)] = pair else {
            unreachable!("a window of two holds two pieces");
        };
        assert_eq!(end.to_bits(), start.to_bits(), "the pieces are contiguous");
    }
    let (first, last) = (pieces.first().expect("a piece"), pieces.last().expect("a piece"));
    assert_eq!(first.0.to_bits(), 0.0_f64.to_bits(), "the pieces start at 0");
    assert_eq!(last.1.to_bits(), 1.0_f64.to_bits(), "the pieces end at 1");
    pieces
}

// Goal: the exact Riemann averages are the published solution, so a wrong wave speed, fan or
// wrap is caught (the plan's anchor). Method: at t = ¼ every breakpoint of the published
// solution is a multiple of 1/32, so on N = 32, 64 and 128 each cell lies in one piece, linear
// there, and its average is the piece's value at the cell's midpoint, exact in binary; the
// averages must match bitwise.
#[test]
fn the_riemann_solution_matches_the_published_formulas() {
    for problem in RiemannProblem::ALL {
        let pieces = published(problem);
        for cells in RESOLUTIONS {
            let averages = Run::new(Profile::Riemann(problem), cells).exact();
            assert_eq!(averages.len(), CellCount::new(cells).to_usize(), "one average per cell");
            let scale = f64::from(cells);
            for (cell, average) in (0..cells).zip(&averages) {
                let middle = (f64::from(cell) + 0.5) / scale;
                let (_, _, piece) = pieces
                    .iter()
                    .find(|(start, end, _)| *start < middle && middle < *end)
                    .expect("the pieces cover [0, 1)");
                let expected = match *piece {
                    Piece::Constant(value) => value,
                    Piece::Fan(origin) => (middle - origin) / END_TIME,
                };
                assert_eq!(
                    average.to_bits(),
                    expected.to_bits(),
                    "problem {} at N = {cells}, cell {cell}: {average} is {expected}",
                    problem.number(),
                );
            }
        }
    }
}

/// The characteristic solution u(x, t) = u₀(ξ) at the foot ξ of x.
fn characteristic(profile: Smooth, point: Point) -> f64 {
    let found = foot(profile, point, FOOT_ITERATIONS);
    assert!(found.iterations <= FOOT_ITERATIONS, "the bisection kept to its limit");
    let value = profile.value(found.position);
    assert!(value.is_finite(), "u at {point:?} is finite");
    value
}

/// The composite Simpson average of the characteristic solution over cell `cell` of N =
/// `cells` at `time`, with [`PANELS`] panels.
fn simpson_average(profile: Smooth, cell: CellIndex, cells: CellCount, time: f64) -> f64 {
    assert!(cell.value() < cells.value(), "the cell is one of the N");
    let points = 2 * PANELS;
    let scale = f64::from(cells.value()) * f64::from(points);
    let weighted: Vec<f64> = (0..=points)
        .map(|point| {
            let weight = if point == 0 || point == points {
                1.0
            } else if point.is_multiple_of(2) {
                2.0
            } else {
                4.0
            };
            let start = f64::from(cell.value()) * f64::from(points);
            let position = (start + f64::from(point)) / scale;
            weight * characteristic(profile, Point { position, time })
        })
        .collect();
    assert_eq!(weighted.len(), CellCount::new(points + 1).to_usize(), "2 · PANELS + 1 points");
    let average = sum_compensated(weighted) / (3.0 * f64::from(points));
    assert!(average.is_finite(), "the quadrature is finite");
    average
}

// Goal: the smooth exact averages, which come from the primitive U₀ + ½ t u₀² at the feet, are
// the averages of the characteristic solution, so a wrong primitive, foot or wrap is caught.
// Method: composite Simpson with 16 panels per cell on the solution u₀(ξ(x)), whose error is at
// most K h⁴ (`BURGERS_QUADRATURE_COEFFICIENT`) since the kink's image lies on a cell edge, at
// t = 0 and t = ¼ on N = 32 to 256 for both profiles, within that plus the averages' rounding.
#[test]
fn smooth_cell_averages_match_a_quadrature_of_the_characteristic_solution() {
    for profile in SMOOTH {
        for cells in [32, 64, 128, 256] {
            matches_its_quadrature(profile, cells, 0.0);
            matches_its_quadrature(profile, cells, END_TIME);
        }
    }
}

/// Asserts that every exact average of `profile` on `cells` cells at `time` is its Simpson
/// quadrature, within Simpson's term and the averages' rounding.
fn matches_its_quadrature(profile: Smooth, cells: u32, time: f64) {
    let panel = 1.0 / (f64::from(cells) * f64::from(2 * PANELS));
    let tolerance = BURGERS_QUADRATURE_COEFFICIENT * (panel * panel) * (panel * panel)
        + BURGERS_EXACT_AVERAGE_ROUNDING * f64::from(cells) * f64::EPSILON;
    let averages = exact_cell_averages(Shape::Smooth(profile), CellCount::new(cells), time);
    assert_eq!(averages.len(), CellCount::new(cells).to_usize(), "one average per cell");
    for (cell, average) in (0..cells).zip(&averages) {
        let quadrature =
            simpson_average(profile, CellIndex::new(cell), CellCount::new(cells), time);
        let error = (average - quadrature).abs();
        assert!(
            error <= tolerance,
            "{profile:?} at N = {cells}, t = {time}, cell {cell}: {average} is {quadrature} to \
             within {tolerance:e}, off by {error:e}",
        );
    }
}

// Goal: the exact averages conserve mass, as the solution does, so a primitive that drifts or a
// wave that loses mass is caught. Method: the mean of the averages of every profile on N = 4 to
// 256 at t = 0 and ¼, with a compensated sum, is the mass of a period, c + 8b/15 for the smooth
// profiles and ½ (u_A + u_B) for the Riemann problems, within the rounding bound.
#[test]
fn exact_averages_conserve_mass() {
    let smooth = SMOOTH.map(|profile| (Shape::Smooth(profile), profile.mass()));
    let riemann = RiemannProblem::ALL.map(|problem| {
        let (left, right) = problem.states();
        (Shape::Riemann(States { left, right }), left.midpoint(right))
    });
    for (shape, mass) in smooth.into_iter().chain(riemann) {
        for cells in TEST_RESOLUTIONS {
            for time in [0.0, END_TIME] {
                let averages = exact_cell_averages(shape, CellCount::new(cells), time);
                assert_eq!(averages.len(), CellCount::new(cells).to_usize(), "one per cell");
                let mean = sum_compensated(averages.iter().copied()) / f64::from(cells);
                let error = (mean - mass).abs();
                assert!(
                    error <= BURGERS_EXACT_AVERAGE_ROUNDING * f64::EPSILON,
                    "{shape:?} at N = {cells}, t = {time}: mean {mean}, mass {mass}",
                );
            }
        }
    }
}

// Goal: the bisection converges on every cell edge of every smooth run, within its named limit
// and with room, so that no run hits the limit. Method: each edge of N = 32 to 256 at t = ¼, for
// both profiles: at most 48 steps, as `FOOT_ITERATIONS`'s doc derives, and the foot within its
// bracket [x − t max u₀, x − t min u₀]; at t = 0 the foot is the edge, in no steps.
#[test]
fn the_characteristic_feet_converge_within_their_iteration_limit() {
    for profile in SMOOTH {
        let (least, largest) = profile.range();
        for cells in [32, 64, 128, 256] {
            for edge in 0..=cells {
                let position = f64::from(edge) / f64::from(cells);
                let found = foot(profile, Point { position, time: END_TIME }, FOOT_ITERATIONS);
                assert!(found.iterations <= 48, "{profile:?}, x = {position}: {found:?}");
                assert!(found.position >= position - END_TIME * largest, "above the bracket");
                assert!(found.position <= position - END_TIME * least, "below the bracket");
                let start = foot(profile, Point { position, time: 0.0 }, FOOT_ITERATIONS);
                assert_eq!(start.position.to_bits(), position.to_bits(), "at t = 0, ξ = x");
                assert_eq!(start.iterations, 0, "at t = 0 the bracket is a point");
            }
        }
    }
}

// Goal: the bisection's convergence assertion fires, so a limit that is too small cannot pass
// unnoticed. Method: ten steps narrow a bracket of width 1/8 to 2⁻¹³, far above 2⁻⁵⁰.
#[test]
#[should_panic(expected = "converged within 10 iterations")]
fn the_bisection_fails_its_assertion_with_too_few_iterations() {
    let [profile, _] = SMOOTH;
    let found = foot(profile, Point { position: 0.3, time: END_TIME }, 10);
    assert!(found.iterations <= 10, "the limit holds");
}

/// The averages at the end time of `run` of the control `S`, which is finite.
fn averages_of<S: BurgersScheme>(run: &Run) -> Box<[f64]> {
    let averages = evolve::<S>(run).unwrap_or_else(|message| panic!("a control fails: {message}"));
    assert_eq!(averages.len(), run.cells().to_usize(), "one average per cell");
    averages
}

/// Asserts that the control `S` passes every check that `properties` and `solver` select: the
/// generic and the boundary ones on [`cases`] ([`checks`]), and those against the exact solution.
fn passes_every_check<S: BurgersScheme>(properties: &Properties, solver: RiemannSolver) {
    assert!(properties.tvd, "every control claims TVD");
    assert_eq!(properties.system, System::Burgers, "a Burgers row");
    let report = run_burgers_checks::<S>(&checks(properties), &cases());
    let failures = check_burgers_exact::<S>(properties, solver);
    let lines: Vec<String> = report
        .failures()
        .iter()
        .map(ToString::to_string)
        .chain(failures.iter().map(ToString::to_string))
        .collect();
    assert!(lines.is_empty(), "{} with {solver:?} fails:\n{}", properties.method, lines.join("\n"));
}

/// The properties of a PLM Burgers row with the slope `L` and the integrator `I`: order 2, TVD,
/// not monotone.
fn plm_properties<L: Slope, I: Stages>() -> Properties {
    let method = method_of::<L, I>();
    assert!(matches!(method, Method::Plm { .. }), "a PLM row");
    Properties {
        system: System::Burgers,
        formal_order: 2,
        monotone: false,
        tvd: true,
        well_balanced: false,
        method,
        boundaries: &[Boundary::Periodic],
    }
}

/// Asserts that the rows of the method of `properties` with each Riemann solver claim `properties`,
/// and so select the checks that these select.
fn rows_claim(properties: &Properties) {
    let method = properties.method;
    for name in ["LLF", "HLLE", "exact"] {
        let row = burgers_row(method, name);
        assert_eq!(row.properties, *properties, "{} claims this", row.combination);
    }
    assert!(properties.tvd, "{method}: every control claims TVD");
}

// Goal: the claims written out in this file are the rows' claims, so every check that they select
// passes a correct scheme, and a check that fails everything is caught. Method: compare them with
// the row of each method and Riemann solver. So the tests that
// `every_burgers_row_holds_on_its_control` names run the 21 controls, donor cell with LLF, HLLE and
// Godunov, and PLM with each limiter, each integrator and each flux, against every check that these
// very properties select, not a second time here.
#[test]
fn every_control_passes_every_check_of_its_properties() {
    rows_claim(&DONOR_CELL);
    rows_claim(&plm_properties::<Minmod, Rk2>());
    rows_claim(&plm_properties::<Minmod, Rk3>());
    rows_claim(&plm_properties::<VanLeer, Rk2>());
    rows_claim(&plm_properties::<VanLeer, Rk3>());
    rows_claim(&plm_properties::<Central, Rk2>());
    rows_claim(&plm_properties::<Central, Rk3>());
}

/// The one Burgers row of `crate::combinations::TABLE` of `method` with the Riemann solver that
/// it names `name`.
fn burgers_row(method: Method, name: &str) -> &'static Row {
    let mut rows = TABLE.iter().filter(|row| {
        let properties = row.properties;
        let ours = properties.method == method && row.combination.riemann_solver == name;
        properties.system == System::Burgers && ours
    });
    let row = rows.next().expect("every control has its row");
    assert!(rows.next().is_none(), "{method} with {name} has one row");
    let combination = row.combination;
    assert_eq!(combination.system, "Burgers", "{combination}: its name says Burgers' equation");
    let spelled = format!("{} with {}", combination.reconstruction, combination.integrator);
    assert_eq!(spelled, method.to_string(), "{combination}: its name is its method's");
    row
}

/// Runs the control `S`, of `method` with the Riemann solver that `crate::combinations::TABLE`
/// names `name` (`solver`), against every check that the properties of its one Burgers row
/// select, and returns 1, the rows it served.
fn holds_on_its_row<S: BurgersScheme>(method: Method, name: &str, solver: RiemannSolver) -> u32 {
    let row = burgers_row(method, name);
    assert!(BURGERS_COURANT_NUMBER < row.courant_limit, "{}: the runs' ν", row.combination);
    let order = if method == Method::DonorCellForwardEuler { 1 } else { 2 };
    assert_eq!(row.properties.formal_order, order, "{}: its method's order", row.combination);
    passes_every_check::<S>(&row.properties, solver);
    1
}

/// Asserts that `served` rows are all the Burgers rows of `method` in
/// `crate::combinations::TABLE`, so a row that the family of `method` gains without a control fails
/// here.
fn serves_its_family(method: Method, served: u32) {
    let family = TABLE
        .iter()
        .filter(|row| row.properties.system == System::Burgers && row.properties.method == method);
    let rows: u32 = family.map(|_| 1).sum();
    assert!(rows > 0, "{method} has Burgers rows");
    assert_eq!(rows, served, "every Burgers row of {method} has its control");
}

/// Runs the donor-cell controls, one per Riemann solver, against their rows, which are all the
/// Burgers rows of the method.
fn donor_cell_holds() {
    let method = Method::DonorCellForwardEuler;
    let served = holds_on_its_row::<DonorCell<Llf>>(method, "LLF", Llf::SOLVER)
        + holds_on_its_row::<DonorCell<Hlle>>(method, "HLLE", Hlle::SOLVER)
        + holds_on_its_row::<DonorCell<Godunov>>(method, "exact", Godunov::SOLVER);
    serves_its_family(method, served);
}

/// Runs the controls of PLM with `L` and `I`, one per Riemann solver, against their rows, which are
/// all the Burgers rows of the method.
fn plm_holds<L: Slope, I: Stages>() {
    let method = method_of::<L, I>();
    assert!(matches!(method, Method::Plm { .. }), "a PLM control");
    let served = holds_on_its_row::<PlmBurgers<L, I, Llf>>(method, "LLF", Llf::SOLVER)
        + holds_on_its_row::<PlmBurgers<L, I, Hlle>>(method, "HLLE", Hlle::SOLVER)
        + holds_on_its_row::<PlmBurgers<L, I, Godunov>>(method, "exact", Godunov::SOLVER);
    serves_its_family(method, served);
}

// Goal: every Burgers row's claims hold on `reference`'s own scheme of the row's method and
// Riemann solver at the runs' Courant number, so a row whose TVD or monotone claim its control
// breaks, as a wrongly derived Courant limit would make it, fails before the solver exists.
// Method: the seven tests named `every_burgers_row_of_*_holds_on_its_control`, one per method, run
// the 21 controls: each finds the one Burgers row of `crate::combinations::TABLE` with its method
// and Riemann solver, and runs against every check that the row's own properties select, the
// checks against the exact solution included. Each of the seven fails if its method has a row
// without a control. This test runs no control. It fails if a Burgers row is of a method that the
// list below does not name, or names twice; the list is kept in step with the seven tests by hand,
// so a method joins it together with its test. They are seven tests because one that calls all 21
// controls reaches almost as many function instances as `nami_recursion` searches.
#[test]
fn every_burgers_row_holds_on_its_control() {
    let tested = [
        Method::DonorCellForwardEuler,
        method_of::<Minmod, Rk2>(),
        method_of::<Minmod, Rk3>(),
        method_of::<VanLeer, Rk2>(),
        method_of::<VanLeer, Rk3>(),
        method_of::<Central, Rk2>(),
        method_of::<Central, Rk3>(),
    ];
    let rows = TABLE.iter().filter(|row| row.properties.system == System::Burgers);
    let mut count = 0_u32;
    for row in rows {
        let tests = tested.iter().filter(|method| **method == row.properties.method).count();
        assert_eq!(tests, 1, "{}: list its method once, and add its test", row.combination);
        count += 1;
    }
    assert_eq!(count, 21, "three Riemann solvers for each of the seven methods");
}

// Goal and method: `every_burgers_row_holds_on_its_control`, for donor cell with forward Euler.
#[test]
fn every_burgers_row_of_donor_cell_holds_on_its_control() {
    donor_cell_holds();
}

// Goal and method: `every_burgers_row_holds_on_its_control`, for PLM with minmod and SSP-RK2.
#[test]
fn every_burgers_row_of_minmod_and_rk2_holds_on_its_control() {
    plm_holds::<Minmod, Rk2>();
}

// Goal and method: `every_burgers_row_holds_on_its_control`, for PLM with minmod and SSP-RK3.
#[test]
fn every_burgers_row_of_minmod_and_rk3_holds_on_its_control() {
    plm_holds::<Minmod, Rk3>();
}

// Goal and method: `every_burgers_row_holds_on_its_control`, for PLM with van Leer's limiter and
// SSP-RK2.
#[test]
fn every_burgers_row_of_van_leer_and_rk2_holds_on_its_control() {
    plm_holds::<VanLeer, Rk2>();
}

// Goal and method: `every_burgers_row_holds_on_its_control`, for PLM with van Leer's limiter and
// SSP-RK3.
#[test]
fn every_burgers_row_of_van_leer_and_rk3_holds_on_its_control() {
    plm_holds::<VanLeer, Rk3>();
}

// Goal and method: `every_burgers_row_holds_on_its_control`, for PLM with MC and SSP-RK2.
#[test]
fn every_burgers_row_of_central_and_rk2_holds_on_its_control() {
    plm_holds::<Central, Rk2>();
}

// Goal and method: `every_burgers_row_holds_on_its_control`, for PLM with MC and SSP-RK3.
#[test]
fn every_burgers_row_of_central_and_rk3_holds_on_its_control() {
    plm_holds::<Central, Rk3>();
}

/// The step h of the Courant-limit test, 2⁻¹⁰, exact in binary: its middle states are 1 − 2h and
/// 1 − h, and LLF's neighbours are −(1 − 3h), of a size just below both.
const LIMIT_STEP: f64 = 1.0 / 1024.0;

/// The middle average after one step of the donor-cell control with `F` and λ = `ratio` from the
/// periodic row of the `neighbours`' left state, `middle` and their right state.
fn donor_cell_middle<F: Solver>(ratio: f64, neighbours: FaceStates, middle: f64) -> f64 {
    let FaceStates { left, right } = neighbours;
    let states = [left, middle, right];
    assert!(states.iter().all(|state| state.abs() <= 1.0), "M = 1 bounds every state");
    let mut row = DonorRow::<F>::start(&states);
    row.step(ratio);
    let &[_, stepped, _] = row.averages() else { panic!("the row keeps its three cells") };
    assert!(stepped.is_finite(), "a step of finite states is finite");
    stepped
}

/// The rise of the middle average over one donor-cell step with `F` at `fraction` of the
/// Courant limit of its row, the Burgers row of donor cell and `name`, as the middle state rises
/// from 1 − 2h to 1 − h between the `neighbours`. The step takes λ = `fraction` times the limit,
/// ν / M with M = 1: a bound of every state, which is all that the row's derivation needs of M.
fn rise_at<F: Solver>(name: &str, neighbours: FaceStates, fraction: f64) -> f64 {
    let limit = burgers_row(Method::DonorCellForwardEuler, name).courant_limit;
    assert!(limit > 0.0, "{name}: a scheme steps forward at some ν");
    assert!(limit <= 1.0, "{name}: no donor-cell row is monotone above ν = 1");
    let ratio = fraction * limit;
    let upper = donor_cell_middle::<F>(ratio, neighbours, 1.0 - LIMIT_STEP);
    let lower = donor_cell_middle::<F>(ratio, neighbours, 1.0 - 2.0 * LIMIT_STEP);
    upper - lower
}

// Goal: each donor-cell Burgers row's Courant limit is the one that the states of its doc comment
// reach, so a limit more than about 1 % too high or too low for them fails.
// Method: one step of the row's control, the middle state between the neighbours at which the
// row's doc comment says S is reached: −1 for HLLE and ½ for the exact solver, which attain it,
// and −(1 − 3h) for LLF, whose S is approached as the neighbours tend to −M. The rise
// over h is 1 − λ S′, with S′ the mean of ∂₁F(u, b) − ∂₂F(a, u) over the middle states u between
// 1 − 2h and 1 − h: LLF's 3 − 6h, HLLE's 2 − 3h/2 and the exact solver's 1 − 3h/2, each within
// 2h ≈ 0.2 % of S. So at 0.99 of the limit the middle average rises with the middle state, and
// at 1.01 of it, since 0.2 % < 1 − 1/1.01, it falls.
#[test]
fn each_burgers_donor_cell_limit_is_reached_at_its_states() {
    let below = 0.99;
    let above = 1.01;
    let llf = FaceStates { left: -(1.0 - 3.0 * LIMIT_STEP), right: -(1.0 - 3.0 * LIMIT_STEP) };
    let hlle = FaceStates { left: -1.0, right: -1.0 };
    let exact = FaceStates { left: 0.5, right: 0.5 };
    assert!(rise_at::<Llf>("LLF", llf, below) > 0.0, "LLF is monotone there below ⅓");
    assert!(rise_at::<Llf>("LLF", llf, above) < 0.0, "and not above it");
    assert!(rise_at::<Hlle>("HLLE", hlle, below) > 0.0, "HLLE is monotone there below ½");
    assert!(rise_at::<Hlle>("HLLE", hlle, above) < 0.0, "and not above it");
    assert!(rise_at::<Godunov>("exact", exact, below) > 0.0, "exact is monotone there below 1");
    assert!(rise_at::<Godunov>("exact", exact, above) < 0.0, "and not above it");
}

/// Asserts that `check` fails `S` on every run of `problems`, with an `ERROR` line of its name.
fn fails_every_run<S: BurgersScheme>(check: BurgersCheck, problems: &[RiemannProblem]) {
    assert!(!problems.is_empty(), "at least one problem");
    for &problem in problems {
        for cells in RESOLUTIONS {
            let run = Run::new(Profile::Riemann(problem), cells);
            let failure = riemann_verdict(check, &run, &averages_of::<S>(&run))
                .expect_err("the negative control fails the check on every run");
            let line = failure.to_string();
            let prefix = format!("ERROR {}: ", check.name());
            assert!(line.starts_with(&prefix), "the line names the check: {line}");
        }
    }
}

// Goal: the moved-correctly check catches a scheme that does not move the waves. Method: the
// no-op fails it on each of the three problems at N = 32, 64 and 128.
#[test]
fn a_no_op_fails_every_moved_correctly_check() {
    fails_every_run::<NoOp>(BurgersCheck::MovedCorrectly, &RiemannProblem::ALL);
    assert_eq!(
        run_exact_check::<DonorCell<Godunov>>(BurgersCheck::MovedCorrectly),
        Ok(()),
        "Godunov moves the waves",
    );
}

// Goal: the moved-correctly check catches a periodic wrap that keeps the mass but swaps the
// states of the face at x = 0, so Burgers needs no periodic check of its own for a wrap this
// wrong. One that reads a state one cell too far is translation invariance's to catch.
// Method: `reference`'s Godunov control with the states of the face at x = 0 swapped fails it on
// each of the three problems at N = 32, 64 and 128, keeps conservation and the step rule, and
// passes the check with the face put right. As Δx → 0 the swapped face takes the flux 2, 0 and 2
// for ½, ½ and 0, which leaves at t = ¼, for problem
// - 1: 2 up to x = 7/8, then −2, behind a shock from x = 1 at −½, an L1 error of ¾;
// - 2: the mass ⅛ piled up in the last cell and missing from the first, an L1 error of ¼;
// - 3: 2 up to x = 5/8, then −2, behind a shock from x = 1 at −3/2, an L1 error of 1.
// Each error equals the initial averages' distance to the exact solution, twice what the check
// allows.
#[test]
fn a_swapped_wrap_fails_every_moved_correctly_check() {
    type Swapped = godunov::Godunov<godunov::SwappedWrap>;
    fails_every_run::<Swapped>(BurgersCheck::MovedCorrectly, &RiemannProblem::ALL);
    for kept in [Check::Conservation { method: DONOR_CELL.method }, Check::StepRule] {
        let verdict = run_burgers_check::<Swapped>(kept, &cases());
        assert_eq!(verdict, Ok(()), "the swapped wrap keeps {kept}");
    }
    let sound = run_exact_check::<godunov::Godunov<godunov::Sound>>(BurgersCheck::MovedCorrectly);
    assert_eq!(sound, Ok(()), "the same scheme with its wrap put right moves the waves");
}

// Goal: the shock position catches the wrong shock speed of a non-conservative update.
// Method: uᵢ − λ uᵢ (uᵢ − uᵢ₋₁), upwinded by the sign of uᵢ, on problems 1 and 3 at every N.
#[test]
fn a_non_conservative_scheme_fails_the_shock_position() {
    let shocks = [RiemannProblem::One, RiemannProblem::Three];
    fails_every_run::<NonConservative>(BurgersCheck::ShockPosition, &shocks);
    let conservative = run_exact_check::<DonorCell<Godunov>>(BurgersCheck::ShockPosition);
    assert_eq!(conservative, Ok(()), "the conservative upwind update places the shocks");
}

// Goal: the shock position catches a wrong flux. Method: twice Godunov's flux, the flux of u²,
// which moves the shock at u_L + u_R, on problems 1 and 3 at every N.
#[test]
fn a_flux_of_u_squared_fails_the_shock_position() {
    let shocks = [RiemannProblem::One, RiemannProblem::Three];
    fails_every_run::<DonorCell<Squared>>(BurgersCheck::ShockPosition, &shocks);
    let half = run_exact_check::<DonorCell<Godunov>>(BurgersCheck::ShockPosition);
    assert_eq!(half, Ok(()), "the flux of ½ u² places the shocks");
}

// Goal: the three Riemann problems are the plan's, in its order (The references, Problems):
// problem k is the k-th of `RiemannProblem::ALL`, with the plan's states `u_A` and `u_B`, which
// differ, so that the periodic run moves: of its two jumps, the one with `u_L` < `u_R` opens a
// fan. Method: compare each problem's number and states with the plan's, bitwise.
#[test]
fn the_riemann_problems_are_the_plans_in_order() {
    let plan = [(2.0_f64, 1.0_f64), (-1.0, 1.0), (2.0, -1.0)];
    for ((expected, problem), (u_a, u_b)) in (1_u8..).zip(RiemannProblem::ALL).zip(plan) {
        assert_eq!(problem.number(), expected, "{problem:?} is problem {expected}");
        let (left, right) = problem.states();
        assert_eq!(left.to_bits(), u_a.to_bits(), "u_A of problem {expected} is {u_a}");
        assert_eq!(right.to_bits(), u_b.to_bits(), "u_B of problem {expected} is {u_b}");
        assert!((left - right).abs() > 0.0, "the two states of problem {expected} differ");
    }
}

/// Asserts that the observed-order check of `formal_order` and `method` fails `S` with an
/// `ERROR order: ` line.
fn fails_the_order<S: BurgersScheme>(formal_order: u8, method: Method) {
    let check = BurgersCheck::Order { formal_order, method };
    let failure = run_exact_check::<S>(check).expect_err("the scheme is below the claimed order");
    assert_eq!(failure.check, check, "{failure}");
    let line = failure.to_string();
    assert!(line.starts_with("ERROR order: "), "the line names the check: {line}");
}

// Goal: the observed-order check catches a scheme below the order it claims, with each of its
// three ratios: first order's, minmod's second order's and the other limiters' second order's.
// Method: the no-op, of order 0, fails a first-order claim; donor cell with Godunov's flux, of
// order 1, fails a second-order claim with minmod and with MC; and donor cell passes its own
// first-order claim.
#[test]
fn a_scheme_below_its_claimed_order_fails_the_order_check() {
    fails_the_order::<NoOp>(1, Method::DonorCellForwardEuler);
    fails_the_order::<DonorCell<Godunov>>(2, method_of::<Minmod, Rk2>());
    fails_the_order::<DonorCell<Godunov>>(2, method_of::<Central, Rk3>());
    let first = BurgersCheck::Order { formal_order: 1, method: Method::DonorCellForwardEuler };
    assert_eq!(run_exact_check::<DonorCell<Godunov>>(first), Ok(()), "donor cell is first order");
}

// Goal: a claimed order with no observed-order reference fails, rather than passing unchecked.
// Method: order 3 for PLM with MC and SSP-RK3, and order 2 for donor cell, each fail the check
// with the message that names the missing reference.
#[test]
fn an_order_without_a_reference_fails() {
    let claims = [(3, method_of::<Central, Rk3>()), (2, Method::DonorCellForwardEuler)];
    for (formal_order, method) in claims {
        let check = BurgersCheck::Order { formal_order, method };
        let failure = run_exact_check::<DonorCell<Godunov>>(check)
            .expect_err("an order without a reference fails");
        assert_eq!(failure.check, check, "{failure}");
        let line = failure.to_string();
        assert!(line.contains("no observed-order reference"), "the line says why: {line}");
    }
}

// Goal: the transonic check catches an entropy violation (decision 3). Method: donor cell with
// Roe's flux and no entropy fix keeps problem 2's jump from −1 to 1 in place, and keeps the part
// from −1 to 1 of problem 3's transonic jump in place as a stationary expansion shock, opening
// only the fan from 1 to 2, on every N.
#[test]
fn roe_without_an_entropy_fix_fails_the_transonic_rarefaction() {
    let transonic = [RiemannProblem::Two, RiemannProblem::Three];
    fails_every_run::<DonorCell<Roe>>(BurgersCheck::TransonicRarefaction, &transonic);
    let fixed = run_exact_check::<DonorCell<Godunov>>(BurgersCheck::TransonicRarefaction);
    assert_eq!(fixed, Ok(()), "Godunov's flux opens the fans");
}

// Goal: the public transonic check fails a fan that has not opened and passes one that has.
// Method: the initial averages, each jump left in place, of problems 2 and 3 at every N fail it;
// Godunov's averages pass it.
#[test]
fn the_transonic_check_on_averages_fails_a_jump_left_in_place() {
    for problem in [RiemannProblem::Two, RiemannProblem::Three] {
        for cells in RESOLUTIONS {
            let run = Run::new(Profile::Riemann(problem), cells);
            let initial = run.initial();
            let failure = transonic_rarefaction_on_averages(&run, initial.averages())
                .expect_err("a jump left in place has not opened");
            assert_eq!(failure.check, BurgersCheck::TransonicRarefaction, "{failure}");
            let opened = averages_of::<DonorCell<Godunov>>(&run);
            assert_eq!(transonic_rarefaction_on_averages(&run, &opened), Ok(()), "{run:?}");
        }
    }
}

// Goal: the public error ceiling passes a control's averages and fails those of a wrong profile.
// Method: on every smooth run of each order, the averages of donor cell with Godunov and of PLM
// MC with HLLE and SSP-RK3 pass; the exact averages of c = 1.1 or b = ¾, against c = 1, b = ½,
// fail.
#[test]
fn the_error_ceiling_on_averages_fails_a_wrong_profile() {
    let plm = plm_properties::<Central, Rk3>();
    for sign in [Sign::Positive, Sign::Negative] {
        for cells in RESOLUTIONS {
            let run = Run::new(Profile::Smooth(sign), cells);
            let averages = averages_of::<DonorCell<Godunov>>(&run);
            ceiling_passes_and_fails_wrong_profiles(&DONOR_CELL, Godunov::SOLVER, &run, &averages);
        }
        for cells in RESOLUTIONS_ORDER_TWO {
            let run = Run::new(Profile::Smooth(sign), cells);
            let averages = averages_of::<PlmBurgers<Central, Rk3, Hlle>>(&run);
            ceiling_passes_and_fails_wrong_profiles(&plm, Hlle::SOLVER, &run, &averages);
        }
    }
}

/// Asserts that the public error ceiling of the row passes `averages`, a control's on `run`, and
/// fails the exact averages of c = 1.1 and of b = ¾ in place of c = 1 and b = ½.
fn ceiling_passes_and_fails_wrong_profiles(
    properties: &Properties,
    solver: RiemannSolver,
    run: &Run,
    averages: &[f64],
) {
    let verdict = error_ceiling_on_averages(properties, solver, run, averages);
    assert_eq!(verdict, Ok(()), "the control passes on {run:?}");
    let flip = if run.profile() == Profile::Smooth(Sign::Positive) { 1.0 } else { -1.0 };
    let wrong = [
        Smooth { offset: 1.1 * flip, bump: 0.5 * flip },
        Smooth { offset: flip, bump: 0.75 * flip },
    ];
    for profile in wrong {
        let mistaken = exact_cell_averages(Shape::Smooth(profile), run.cells(), END_TIME);
        let failure = error_ceiling_on_averages(properties, solver, run, &mistaken);
        assert!(failure.is_err(), "{profile:?} on {run:?} is the wrong profile");
    }
}

/// Whether the error ceiling of the row with `properties` and `solver` fails the control `S`
/// with its error doubled, the exact average plus twice its difference from it, on some smooth
/// run of order 2.
fn doubled_fails<S: BurgersScheme>(properties: &Properties, solver: RiemannSolver) -> bool {
    assert_eq!(properties.formal_order, 2, "the measured ceilings are of order 2");
    let mut failed = false;
    for sign in [Sign::Positive, Sign::Negative] {
        for cells in RESOLUTIONS_ORDER_TWO {
            let run = Run::new(Profile::Smooth(sign), cells);
            let exact = exact_cell_averages(run.profile().shape(), run.cells(), END_TIME);
            let doubled: Box<[f64]> = averages_of::<S>(&run)
                .iter()
                .zip(&exact)
                .map(|(average, truth)| truth + 2.0 * (average - truth))
                .collect();
            assert_eq!(doubled.len(), exact.len(), "one average per cell");
            failed |= error_ceiling_on_averages(properties, solver, &run, &doubled).is_err();
        }
    }
    failed
}

/// Asserts that the doubled error of PLM with `L` and `I` fails each flux's measured ceiling.
fn doubled_plm_fails<L: Slope, I: Stages>() {
    let properties = plm_properties::<L, I>();
    let method = properties.method;
    let llf = doubled_fails::<PlmBurgers<L, I, Llf>>(&properties, Llf::SOLVER);
    let hlle = doubled_fails::<PlmBurgers<L, I, Hlle>>(&properties, Hlle::SOLVER);
    let exact = doubled_fails::<PlmBurgers<L, I, Godunov>>(&properties, Godunov::SOLVER);
    assert!(llf, "{method} with LLF and twice its error fails its ceiling");
    assert!(hlle, "{method} with HLLE and twice its error fails its ceiling");
    assert!(exact, "{method} with Godunov and twice its error fails its ceiling");
}

// Goal: the error ceiling catches a scheme with too much error: the derived order-1 ceiling
// fails twice the dissipation, as the plan's decision 4 asks, and each measured order-2 ceiling
// fails twice its control's error (ADR-20261215-2128). Method: donor cell with LLF and the
// dissipation β doubled fails the ceiling on every smooth run, both signs; each PLM control
// with its error doubled fails its row's ceiling.
#[test]
fn twice_the_dissipation_fails_the_error_ceiling() {
    let check = BurgersCheck::ErrorCeiling {
        formal_order: 1,
        method: Method::DonorCellForwardEuler,
        solver: RiemannSolver::Llf,
    };
    for sign in [Sign::Positive, Sign::Negative] {
        for cells in RESOLUTIONS {
            let run = Run::new(Profile::Smooth(sign), cells);
            let averages = averages_of::<DonorCell<DoubleDissipation>>(&run);
            let verdict =
                error_ceiling_on_averages(&DONOR_CELL, RiemannSolver::Llf, &run, &averages);
            let failure = verdict.expect_err("twice the dissipation is above the ceiling");
            assert_eq!(failure.check, check, "{failure}");
        }
    }
    assert_eq!(run_exact_check::<DonorCell<Llf>>(check), Ok(()), "LLF itself is under it");
    doubled_plm_fails::<Minmod, Rk2>();
    doubled_plm_fails::<Minmod, Rk3>();
    doubled_plm_fails::<VanLeer, Rk2>();
    doubled_plm_fails::<VanLeer, Rk3>();
    doubled_plm_fails::<Central, Rk2>();
    doubled_plm_fails::<Central, Rk3>();
}
