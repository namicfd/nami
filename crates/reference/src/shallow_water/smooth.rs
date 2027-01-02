//! The smooth solutions of the shallow water equations, and the observed order and the error
//! ceiling on them (the M3 plan, The references; ADR-20261215-2128).
//!
//! Two are waves over a flat bed, and two lie over a bed that is not flat. Each has g = 9.8 and
//! runs on N = 64, 128 and 256 cells of [0, 1] ([`RESOLUTIONS`]) at the Courant number
//! `crate::thresholds::COURANT_NUMBER`. With φ = 16x² (1 − x)², M0's profile, extended with period
//! 1, those over the bed b = 0 are periodic and run to t = 1/4 ([`END_TIME`]):
//!
//! - **the shear wave:** h = 1/g, so that c = 1, u = ½ and v₀ = φ, moved unchanged at the speed u.
//!   Every scheme here keeps h and u uniform in exact arithmetic, so its run is the advection of v,
//!   with the dissipation that its flux puts on a jump of v;
//! - **the simple wave:** c₀ = 1 + φ/8, u₀ = 2 (c₀ − 1), h₀ = c₀²/g and v = 0, so that u − 2c is
//!   uniform. u and c keep their values along the characteristics at the speed u + c = 3c − 2. The
//!   wave would break at t ≈ 0.87.
//!
//! Those over a bed that is not flat anchor the bed's source term (ADR-0042, point 2):
//!
//! - **the steady flow over a bump,** periodic, to t = 1/4: hu = 0.3/g, h = (1 − φ/4)/g and b from
//!   Bernoulli's relation, u²/2 + g (h + b) = const. The flow is subcritical everywhere;
//! - **the wave on a slope,** to t = 1/8 ([`SLOPE_END_TIME`]): the simple wave over the bed b = 2
//!   (1 − x)/g, which speeds the water up by 2t and moves the wave t² further. Its boundaries are
//!   outflow ones, at which the slope stops and the solution is not exact. So its error is that of
//!   the window ¼ ≤ x ≤ ¾ alone, which no characteristic from a boundary reaches. The scheme's own
//!   signals do, and add at most `crate::thresholds::SHALLOW_WATER_WINDOW_SHARE` of the error.
//!
//! The steady flow passes a scheme that changes nothing, and a source that is kept from a step's
//! first stage. So the wave on a slope is the one that catches both, and the one that tests a
//! source that moves with the water.
//!
//! The exact averages are in `super::waves` and `super::bed`. The errors are L1 distances to them,
//! summed over the four variables. The checks, each a [`ShallowWaterCheck`] of its own per
//! solution, those over a flat bed in [`smooth_checks`] and the others in [`bed_checks`]:
//!
//! - **order,** on all four for every row: the finest pair's error ratio is at least 2^(p − δ);
//! - **error ceiling:** on the shear wave for every row, derived for order 1
//!   (`crate::thresholds::SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF` and its like, one per flux);
//!   and on all four for order 2, measured from `reference`'s own PLM controls
//!   (`crate::thresholds::ERROR_CEILINGS_SHALLOW_WATER_PLM`). Order 1 has a ceiling on the shear
//!   wave alone, since no derivation is known for the others.
//!
//! The ceiling is also public on averages, [`error_ceiling_on_averages`], so that a test can apply
//! it to a program's own output of one of these runs.

use base::index::CellCount;

use super::exact::GRAVITY;
use super::waves::exact_smooth_averages;
use super::{
    RiemannSolver, ShallowWaterCheck, ShallowWaterFailure, finite_and_sized, l1_distance,
    run_exact_check,
};
use crate::checks::shallow_water::SteppedShallowWater;
use crate::checks::{Check, run as run_to_end};
use crate::contract::{
    Axis, Boundary, Courant, Limiter, Method, Properties, ShallowWaterInitial, ShallowWaterProblem,
    ShallowWaterScheme, ShallowWaterVariable, System, shallow_water_row,
};
use crate::thresholds::{
    COURANT_NUMBER, ERROR_CEILING_FACTOR, ERROR_CEILINGS_SHALLOW_WATER_PLM,
    ERROR_RATIO_FIRST_ORDER, ERROR_RATIO_SECOND_ORDER, ERROR_RATIO_SECOND_ORDER_MINMOD,
    SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLC, SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE,
    SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF,
};

/// The resolutions of every run on a smooth solution.
pub const RESOLUTIONS: [u32; 3] = [64, 128, 256];

/// The end time of every run on a smooth solution but the wave on a slope.
pub const END_TIME: f64 = 0.25;

/// The end time of every run on the wave on a slope.
pub const SLOPE_END_TIME: f64 = 0.125;

/// One of the plan's smooth solutions: three waves and a steady flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SmoothWave {
    /// The shear wave: a transverse velocity moved by water of a uniform depth and velocity.
    Shear,
    /// The simple wave: the right-moving gravity wave alone.
    Simple,
    /// The steady flow over a bump.
    Steady,
    /// The simple wave on a uniform slope, in a window away from the boundaries.
    Slope,
}

impl SmoothWave {
    /// Every solution.
    pub const ALL: [Self; 4] = [Self::Shear, Self::Simple, Self::Steady, Self::Slope];
    /// The solutions over a bed that is not flat, which the bed's force shapes.
    pub const OVER_A_BED: [Self; 2] = [Self::Steady, Self::Slope];
    /// The waves over a flat bed.
    pub const OVER_A_FLAT_BED: [Self; 2] = [Self::Shear, Self::Simple];

    /// The solution's name in an `ERROR` line.
    #[must_use]
    pub fn label(self) -> &'static str {
        let label = match self {
            Self::Shear => "shear wave",
            Self::Simple => "simple wave",
            Self::Steady => "steady flow over a bump",
            Self::Slope => "wave on a slope",
        };
        assert!(!label.is_empty(), "a wave has a name");
        label
    }

    /// The time t at which every run of the solution ends.
    #[must_use]
    pub fn end_time(self) -> f64 {
        let time = match self {
            Self::Shear | Self::Simple | Self::Steady => END_TIME,
            Self::Slope => SLOPE_END_TIME,
        };
        assert!(time > 0.0, "a run moves the data");
        assert!(time <= 0.25, "the averages' rounding is bounded up to t = 1/4");
        time
    }

    /// The boundary at both ends of the solution's runs.
    #[must_use]
    pub fn boundary(self) -> Boundary {
        match self {
            Self::Shear | Self::Simple | Self::Steady => Boundary::Periodic,
            Self::Slope => Boundary::Outflow,
        }
    }

    /// The averages of `row`, one per cell, that the error reads: all, or those of the window
    /// [¼, ¾] for the wave on a slope.
    pub(crate) fn judged(self, row: &[f64]) -> &[f64] {
        let quarter = row.len().div_euclid(4);
        assert_eq!(4 * quarter, row.len(), "the window's ends are cell edges");
        assert!(quarter > 0, "the window has cells");
        match self {
            Self::Shear | Self::Simple | Self::Steady => row,
            Self::Slope => row
                .get(quarter..3 * quarter)
                .expect("a quarter to three quarters of a row lie in it"),
        }
    }
}

/// One run that the checks make: a smooth solution on N cells of [0, 1], along x, with the
/// solution's boundaries, from t = 0 to its end time, at `crate::thresholds::COURANT_NUMBER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmoothRun {
    /// The solution.
    wave: SmoothWave,
    /// The cell count N, one of [`RESOLUTIONS`].
    cells: u32,
}

impl SmoothRun {
    /// A run of `wave` on `cells` cells, one of [`RESOLUTIONS`], on which the thresholds are
    /// derived and measured.
    #[must_use]
    pub fn new(wave: SmoothWave, cells: u32) -> Self {
        assert!(RESOLUTIONS.contains(&cells), "the checks run at N = 64, 128 or 256, not {cells}");
        assert!(!wave.label().is_empty(), "a wave has a name");
        Self { wave, cells }
    }

    /// The solution.
    #[must_use]
    pub fn wave(self) -> SmoothWave {
        self.wave
    }

    /// The number of cells N; Δx = 1/N.
    #[must_use]
    pub fn cells(self) -> CellCount {
        assert!(self.cells.is_power_of_two(), "N is a power of two");
        assert!(self.cells >= 64, "the coarsest run has 64 cells");
        CellCount::new(self.cells)
    }

    /// The initial cell averages, cell i over [i/N, (i + 1)/N), with g and the boundaries.
    #[must_use]
    pub fn initial(self) -> ShallowWaterInitial {
        let averages = exact_smooth_averages(self.wave, self.cells(), 0.0);
        // The largest is below 2/g < 0.205, of the bed of the wave on a slope. A run from far
        // larger ones would take far more steps.
        let bounded = averages.iter().flatten().all(|average| average.abs() <= 0.25);
        assert!(bounded, "h, hu, hv and b are below 0.205 on every solution");
        ShallowWaterInitial::new(GRAVITY, self.wave.boundary(), averages)
    }

    /// The exact cell averages at the end time.
    pub(crate) fn exact(self) -> [Box<[f64]>; 4] {
        let exact = exact_smooth_averages(self.wave, self.cells(), self.wave.end_time());
        let cells = self.cells().to_usize();
        assert!(exact.iter().all(|row| row.len() == cells), "each variable has every cell");
        exact
    }

    /// The run in an `ERROR` line.
    fn describe(self) -> String {
        let (label, cells) = (self.wave.label(), self.cells().value());
        let line = format!("{label}, N = {cells}, t = {}, along x", self.wave.end_time());
        assert!(!line.contains('\n'), "a run is described on one line");
        line
    }

    /// The averages at the end time of a new scheme `S`, which the contract's driver steps one step
    /// at a time, as it does for the generic checks (`crate::checks`): the four variables one after
    /// another in the order of [`ShallowWaterVariable::ALL`].
    ///
    /// # Errors
    ///
    /// The message of the `ERROR` line if a step leaves a value that is not finite or a depth that
    /// is not positive.
    pub(crate) fn evolve<S: ShallowWaterScheme>(self) -> Result<Box<[f64]>, String> {
        let initial = self.initial();
        let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), &initial);
        let (label, end_time) = (self.wave.label(), self.wave.end_time());
        let finished =
            run_to_end::<SteppedShallowWater<S>>(&problem, end_time, Check::Finite, label)
                .map_err(|failure| failure.message)?;
        assert!(finished.steps > 0, "a run takes at least one step");
        assert_eq!(finished.averages.len(), 4 * self.cells().to_usize(), "a run keeps its cells");
        Ok(finished.averages)
    }

    /// The L1 distance to the exact averages of `averages`, one row per variable at the end time,
    /// over the cells that the solution's error reads ([`SmoothWave::judged`]), or the message of
    /// the `ERROR` line if one is missing or not finite.
    pub(crate) fn error(self, averages: [&[f64]; 4]) -> Result<f64, String> {
        finite_and_sized(averages, self.cells())
            .map_err(|message| format!("{}: {message}", self.describe()))?;
        let exact = self.exact();
        let truth = exact.each_ref().map(|row| self.wave.judged(row));
        let [depth, ..] = truth;
        // The sum is over the judged cells, but each still has the width 1/N.
        let judged = f64::from(CellCount::from_usize(depth.len()).value());
        let share = judged / f64::from(self.cells().value());
        let error = share * l1_distance(averages.map(|row| self.wave.judged(row)), truth);
        assert!(error.is_finite(), "the distance of finite averages is finite");
        Ok(error)
    }
}

/// The checks on the smooth waves over a flat bed that a shallow water row's `properties` and
/// Riemann solver select.
///
/// They are the observed order on both waves, and the error ceiling on every wave that has one for
/// the row's formal order. They come beside those of [`super::checks`], [`super::exact_checks`] and
/// [`bed_checks`].
///
/// # Panics
///
/// If the row does not declare periodic boundaries, which the waves need: a row that could not run
/// them is refused rather than left without these checks.
#[must_use]
pub fn smooth_checks(properties: &Properties, solver: RiemannSolver) -> Box<[ShallowWaterCheck]> {
    assert!(
        properties.boundaries.contains(&Boundary::Periodic),
        "ERROR properties: a shallow water row declares periodic boundaries, which the smooth \
         waves have",
    );
    let waves = SmoothWave::OVER_A_FLAT_BED;
    let bounded: &[SmoothWave] =
        if properties.formal_order == 1 { &[SmoothWave::Shear] } else { &waves };
    checks_on(waves, bounded, properties, solver)
}

/// The checks on the solutions over a bed that is not flat that a shallow water row's `properties`
/// and Riemann solver select.
///
/// They are the observed order on both, and the error ceiling on both for order 2. They come
/// beside those of [`smooth_checks`], and are what a row's source term is held to beside the lake
/// at rest. [`check_shallow_water_bed`] also runs [`ShallowWaterCheck::TransverseMomentum`], on a
/// flow of its own, for every row.
///
/// # Panics
///
/// If the row does not declare both periodic and outflow boundaries, of which the steady flow
/// needs the first and the wave on a slope the second: a row that could not run them is refused
/// rather than left without these checks.
#[must_use]
pub fn bed_checks(properties: &Properties, solver: RiemannSolver) -> Box<[ShallowWaterCheck]> {
    assert!(properties.formal_order >= 1, "a row claims an order");
    let waves = SmoothWave::OVER_A_BED;
    let declared = waves.iter().all(|wave| properties.boundaries.contains(&wave.boundary()));
    assert!(
        declared,
        "ERROR properties: a shallow water row declares periodic and outflow boundaries, which \
         the solutions over a bed have",
    );
    let bounded: &[SmoothWave] = if properties.formal_order == 1 { &[] } else { &waves };
    checks_on(waves, bounded, properties, solver)
}

/// The observed order on each of `waves` and the error ceiling on each of `bounded`, for the row
/// with `properties` and `solver`.
fn checks_on(
    waves: [SmoothWave; 2],
    bounded: &[SmoothWave],
    properties: &Properties,
    solver: RiemannSolver,
) -> Box<[ShallowWaterCheck]> {
    let (formal_order, method) = (properties.formal_order, properties.method);
    assert_eq!(properties.system, System::ShallowWater, "the properties are of shallow water");
    assert!(bounded.iter().all(|wave| waves.contains(wave)), "a ceiling comes with an order");
    let orders = waves.map(|wave| ShallowWaterCheck::Order { wave, formal_order, method });
    let ceilings = bounded.iter().map(|&wave| ShallowWaterCheck::ErrorCeiling {
        wave,
        formal_order,
        method,
        solver,
    });
    let checks: Box<[ShallowWaterCheck]> = orders.into_iter().chain(ceilings).collect();
    assert_eq!(checks.len(), waves.len() + bounded.len(), "one check of each kind per solution");
    checks
}

/// Runs every check of [`smooth_checks`] on the scheme `S`, and returns the failures, at most one
/// per check, in the order they ran.
#[must_use]
pub fn check_shallow_water_smooth<S: ShallowWaterScheme>(
    properties: &Properties,
    solver: RiemannSolver,
) -> Box<[ShallowWaterFailure]> {
    let failures = failures_of::<S>(&smooth_checks(properties, solver));
    let flat = |wave| SmoothWave::OVER_A_FLAT_BED.contains(&wave);
    let own = failures.iter().all(|failure| failure.check.wave().is_some_and(flat));
    assert!(own, "each failure is on a wave over a flat bed: {failures:?}");
    failures
}

/// Runs every check of [`bed_checks`] and then [`ShallowWaterCheck::TransverseMomentum`] on the
/// scheme `S`, and returns the failures, at most one per check, in the order they ran.
#[must_use]
pub fn check_shallow_water_bed<S: ShallowWaterScheme>(
    properties: &Properties,
    solver: RiemannSolver,
) -> Box<[ShallowWaterFailure]> {
    let on_the_waves = failures_of::<S>(&bed_checks(properties, solver));
    let over_a_bed = |wave| SmoothWave::OVER_A_BED.contains(&wave);
    let own = on_the_waves.iter().all(|failure| failure.check.wave().is_some_and(over_a_bed));
    assert!(own, "each failure is on a solution over a bed: {on_the_waves:?}");
    let across = run_exact_check::<S>(ShallowWaterCheck::TransverseMomentum).err();
    let failures: Box<[ShallowWaterFailure]> = on_the_waves.into_iter().chain(across).collect();
    assert!(
        failures.iter().all(|failure| !failure.message.contains('\n')),
        "a failure is one line: {failures:?}",
    );
    failures
}

/// Runs `checks`, each on a smooth solution, on the scheme `S`, whose runs on a solution its checks
/// share, and returns the failures in order.
fn failures_of<S: ShallowWaterScheme>(checks: &[ShallowWaterCheck]) -> Box<[ShallowWaterFailure]> {
    assert!(!checks.is_empty(), "every row has checks on the smooth solutions");
    let mut waves = SmoothWave::ALL.map(|wave| (wave, None));
    let mut run = |check: ShallowWaterCheck| {
        let own = waves.iter_mut().find(|(wave, _)| check.wave() == Some(*wave));
        let (_, place) = own.expect("a check on a smooth wave names the wave");
        run_smooth_check::<S>(check, place)
    };
    let failures: Box<[ShallowWaterFailure]> =
        checks.iter().filter_map(|&check| run(check).err()).collect();
    for failure in &failures {
        assert!(!failure.message.contains('\n'), "a failure is one line: {failure}");
    }
    assert!(failures.len() <= checks.len(), "at most one failure per check");
    failures
}

/// A scheme's averages at the end time of the runs on one wave at each of [`RESOLUTIONS`], coarsest
/// first, or the message of a run's `ERROR` line ([`SmoothRun::evolve`]).
type Evolved = [Result<Box<[f64]>, String>; 3];

/// The runs of the scheme `S` on `wave`: those that `place` holds, or new ones, which it keeps for
/// the wave's other check.
fn evolved<S: ShallowWaterScheme>(wave: SmoothWave, place: &mut Option<Evolved>) -> &Evolved {
    assert!(RESOLUTIONS.is_sorted(), "the resolutions increase");
    let runs = place
        .get_or_insert_with(|| RESOLUTIONS.map(|cells| SmoothRun::new(wave, cells).evolve::<S>()));
    assert!(runs.iter().flatten().all(|run| !run.is_empty()), "a finished run has averages");
    runs
}

/// Runs one check of [`smooth_checks`] or [`bed_checks`] on the scheme `S`, with the runs on its
/// wave that `place` holds, if any ([`evolved`]).
///
/// # Errors
///
/// The [`ShallowWaterFailure`] of [`super::run_exact_check`].
pub(super) fn run_smooth_check<S: ShallowWaterScheme>(
    check: ShallowWaterCheck,
    place: &mut Option<Evolved>,
) -> Result<(), ShallowWaterFailure> {
    assert!(check.wave().is_some(), "{check} is a check on a smooth wave");
    match check {
        ShallowWaterCheck::Order { wave, formal_order, method } => {
            order::<S>(wave, formal_order, method, place)
                .map_err(|message| ShallowWaterFailure { check, message })
        }
        ShallowWaterCheck::ErrorCeiling { wave, .. } => {
            ceiling(check, wave, evolved::<S>(wave, place))
        }
        ShallowWaterCheck::MovedCorrectly
        | ShallowWaterCheck::ShockPosition
        | ShallowWaterCheck::Outflow
        | ShallowWaterCheck::TransverseMomentum => {
            unreachable!("{check} is not a check on a smooth wave")
        }
    }
}

/// The L1 errors of the scheme `S` on `wave` at each of [`RESOLUTIONS`], coarsest first, for
/// the tests that measure the ceilings.
#[cfg(test)]
pub(crate) fn smooth_errors<S: ShallowWaterScheme>(
    wave: SmoothWave,
) -> Result<[(u32, f64); 3], String> {
    errors_of(wave, evolved::<S>(wave, &mut None))
}

/// The L1 errors of the runs `evolved` on `wave`, coarsest first, or the message of the first that
/// failed.
fn errors_of(wave: SmoothWave, evolved: &Evolved) -> Result<[(u32, f64); 3], String> {
    // #[gamma::skip(literal.float_to_one, reason = "each error is set before it is read")]
    let mut errors = RESOLUTIONS.map(|cells| (cells, 0.0));
    for ((cells, error), ended) in errors.iter_mut().zip(evolved) {
        let run = SmoothRun::new(wave, *cells);
        let averages = ended.as_ref().map_err(String::clone)?;
        assert_eq!(averages.len(), 4 * run.cells().to_usize(), "the run at this N");
        *error = run.error(
            ShallowWaterVariable::ALL.map(|variable| shallow_water_row(averages, variable)),
        )?;
    }
    assert!(errors.is_sorted_by(|(coarse, _), (fine, _)| coarse < fine), "coarsest first");
    assert!(errors.iter().all(|(_, error)| *error >= 0.0), "an L1 error is never negative");
    Ok(errors)
}

/// The observed order of the scheme `S` on `wave`: on the finest pair, `e_coarse` ≥ 2^(p − δ)
/// `e_fine`, which says that the observed order is at least p − δ.
fn order<S: ShallowWaterScheme>(
    wave: SmoothWave,
    formal_order: u8,
    method: Method,
    place: &mut Option<Evolved>,
) -> Result<(), String> {
    // An exhaustive match: a formal order and method with no ratio here have no check, and fail.
    let least_ratio = match (formal_order, method) {
        (1, Method::DonorCellForwardEuler) => ERROR_RATIO_FIRST_ORDER,
        (2, Method::Plm { limiter: Limiter::Minmod, .. }) => ERROR_RATIO_SECOND_ORDER_MINMOD,
        (2, Method::Plm { .. }) => ERROR_RATIO_SECOND_ORDER,
        (other, _) => {
            return Err(format!("no observed-order reference for formal order {other}, {method}"));
        }
    };
    assert!(least_ratio > 1.0, "an order above 0 means the error falls");
    let [.., (coarse_cells, coarse), (fine_cells, fine)] =
        errors_of(wave, evolved::<S>(wave, place))?;
    assert_eq!(2 * coarse_cells, fine_cells, "the ratio is that of a doubling");
    if coarse >= least_ratio * fine {
        return Ok(());
    }
    Err(format!(
        "{}: L1 errors {coarse:.3e} on {coarse_cells} cells and {fine:.3e} on {fine_cells}: their \
         ratio is below 2^(p − δ) = {least_ratio}",
        wave.label(),
    ))
}

/// The error ceiling of a row on `run`: [`ERROR_CEILING_FACTOR`] times the derived leading error
/// for order 1 on the shear wave, and the measured coefficient of Δx² for order 2, or none.
fn error_ceiling(
    run: SmoothRun,
    formal_order: u8,
    method: Method,
    solver: RiemannSolver,
) -> Option<f64> {
    let spacing = f64::from(run.cells().value()).recip();
    let ceiling = match (formal_order, method, run.wave()) {
        (1, Method::DonorCellForwardEuler, SmoothWave::Shear) => {
            let coefficient = match solver {
                RiemannSolver::Llf => SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF,
                RiemannSolver::Hlle => SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE,
                RiemannSolver::Hllc => SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLC,
            };
            ERROR_CEILING_FACTOR * coefficient * spacing
        }
        (2, Method::Plm { limiter, integrator }, wave) => {
            // #[gamma::skip(try.propagate_to_unwrap, reason = "the table has a row for each")]
            let row = ERROR_CEILINGS_SHALLOW_WATER_PLM.iter().find(|row| {
                row.limiter == limiter && row.solver == solver && row.integrator == integrator
            })?;
            let coefficient = match wave {
                SmoothWave::Shear => row.shear,
                SmoothWave::Simple => row.simple,
                SmoothWave::Steady => row.steady,
                SmoothWave::Slope => row.slope,
            };
            coefficient * spacing * spacing
        }
        _ => return None,
    };
    assert!(ceiling > 0.0, "a ceiling is positive, got {ceiling}");
    assert!(ceiling < 0.1, "a ceiling is far below the wave's size, got {ceiling}");
    Some(ceiling)
}

/// The error-ceiling `check` of the runs `evolved` on `wave`, over every resolution, stopping at
/// its first failure.
fn ceiling(
    check: ShallowWaterCheck,
    wave: SmoothWave,
    evolved: &Evolved,
) -> Result<(), ShallowWaterFailure> {
    assert_eq!(check.wave(), Some(wave), "the runs are on the wave of the check");
    assert!(RESOLUTIONS.is_sorted(), "the resolutions increase");
    for (cells, ended) in RESOLUTIONS.into_iter().zip(evolved) {
        let run = SmoothRun::new(wave, cells);
        let averages = ended
            .as_ref()
            .map_err(|message| ShallowWaterFailure { check, message: message.clone() })?;
        assert_eq!(averages.len(), 4 * run.cells().to_usize(), "the run at this N");
        let rows = ShallowWaterVariable::ALL.map(|variable| shallow_water_row(averages, variable));
        ceiling_verdict(check, run, rows)?;
    }
    Ok(())
}

/// The verdict of the error-ceiling `check` on `averages`, those of `run` at its end time, one row
/// per variable in the order of [`ShallowWaterVariable::ALL`].
pub(crate) fn ceiling_verdict(
    check: ShallowWaterCheck,
    run: SmoothRun,
    averages: [&[f64]; 4],
) -> Result<(), ShallowWaterFailure> {
    let ShallowWaterCheck::ErrorCeiling { wave, formal_order, method, solver } = check else {
        unreachable!("the verdict of the error ceiling, not of {check}");
    };
    assert_eq!(run.wave(), wave, "the ceiling is that of the run's wave");
    let fail = |message: String| ShallowWaterFailure { check, message };
    let Some(ceiling) = error_ceiling(run, formal_order, method, solver) else {
        return Err(fail(format!(
            "{}: no error ceiling for formal order {formal_order} with {method} and {solver:?}",
            run.describe(),
        )));
    };
    let error = run.error(averages).map_err(fail)?;
    if error <= ceiling {
        return Ok(());
    }
    let message =
        format!("{}: L1 error {error:.3e}, above the ceiling {ceiling:.3e}", run.describe());
    assert!(!message.contains('\n'), "a failure is one line");
    Err(fail(message))
}

/// The error ceiling of the row with `properties` and `solver` on `averages`, under the ceiling the
/// check uses.
///
/// They are the averages at the end time of `run` of the four variables in the order of
/// [`ShallowWaterVariable::ALL`], N each, for the wave along x.
///
/// # Errors
///
/// An [`ShallowWaterCheck::ErrorCeiling`] failure if the error is above the ceiling, if an average
/// is missing or not finite, or if the row has no ceiling on the run's solution, as a row of order
/// 1 has on the shear wave alone.
pub fn error_ceiling_on_averages(
    properties: &Properties,
    solver: RiemannSolver,
    run: SmoothRun,
    averages: [&[f64]; 4],
) -> Result<(), ShallowWaterFailure> {
    let (formal_order, method) = (properties.formal_order, properties.method);
    assert_eq!(properties.system, System::ShallowWater, "the properties are of shallow water");
    let check = ShallowWaterCheck::ErrorCeiling { wave: run.wave(), formal_order, method, solver };
    let outcome = ceiling_verdict(check, run, averages);
    if let Err(failure) = &outcome {
        assert_eq!(failure.check, check, "the error ceiling fails as itself");
    }
    outcome
}

#[cfg(test)]
mod edge_tests;
