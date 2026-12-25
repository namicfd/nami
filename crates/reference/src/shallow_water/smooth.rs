//! The smooth waves of the shallow water equations over a flat bed, and the observed order and the
//! error ceiling on them (the M3 plan, The references; ADR-20261215-2128).
//!
//! Both waves are periodic on [0, 1), over the bed b = 0 with g = 9.8, and run to t = 1/4
//! ([`END_TIME`]) on N = 64, 128 and 256 cells ([`RESOLUTIONS`]) at the Courant number
//! `crate::thresholds::COURANT_NUMBER`. With φ = 16x² (1 − x)², M0's profile, extended with period
//! 1:
//!
//! - **the shear wave:** h = 1/g, so that c = 1, u = ½ and v₀ = φ, moved unchanged at the speed u.
//!   Every scheme here keeps h and u uniform in exact arithmetic, so its run is the advection of v,
//!   with the dissipation that its flux puts on a jump of v;
//! - **the simple wave:** c₀ = 1 + φ/8, u₀ = 2 (c₀ − 1), h₀ = c₀²/g and v = 0, so that u − 2c is
//!   uniform. u and c keep their values along the characteristics at the speed u + c = 3c − 2. The
//!   wave would break at t ≈ 0.87.
//!
//! The exact averages are in `super::waves`. The errors are L1 distances to them, summed over the
//! four variables. The checks, each a [`ShallowWaterCheck`] of its own per wave:
//!
//! - **order,** on both waves for every row: the finest pair's error ratio is at least 2^(p − δ);
//! - **error ceiling:** on the shear wave for every row, derived for order 1
//!   (`crate::thresholds::SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF` and its like, one per flux);
//!   and on both for order 2, measured from `reference`'s own PLM controls
//!   (`crate::thresholds::ERROR_CEILINGS_SHALLOW_WATER_PLM`). Order 1 has no ceiling on the simple
//!   wave, where no derivation is known.
//!
//! The ceiling is also public on averages, [`error_ceiling_on_averages`], so that a test can apply
//! it to a program's own output of one of these runs.

use base::index::CellCount;

use super::exact::GRAVITY;
use super::waves::exact_smooth_averages;
use super::{RiemannSolver, ShallowWaterCheck, ShallowWaterFailure, finite_and_sized, l1_distance};
use crate::checks::shallow_water::SteppedShallowWater;
use crate::checks::{Check, run as run_to_end};
use crate::contract::{
    Axis, Boundary, Courant, Limiter, Method, Properties, ShallowWaterInitial, ShallowWaterProblem,
    ShallowWaterScheme, ShallowWaterVariable, System, shallow_water_row,
};
use crate::thresholds::{
    COURANT_NUMBER, ERROR_CEILING_FACTOR, ERROR_CEILINGS_SHALLOW_WATER_PLM,
    ERROR_RATIO_FIRST_ORDER, ERROR_RATIO_SECOND_ORDER, ERROR_RATIO_SECOND_ORDER_MINMOD,
    SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_HLLE, SHALLOW_WATER_SHEAR_ERROR_COEFFICIENT_LLF,
};

/// The resolutions of every run on a smooth wave.
pub const RESOLUTIONS: [u32; 3] = [64, 128, 256];

/// The end time of every run on a smooth wave.
pub const END_TIME: f64 = 0.25;

/// One of the plan's smooth waves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SmoothWave {
    /// The shear wave: a transverse velocity moved by water of a uniform depth and velocity.
    Shear,
    /// The simple wave: the right-moving gravity wave alone.
    Simple,
}

impl SmoothWave {
    /// Every wave.
    pub const ALL: [Self; 2] = [Self::Shear, Self::Simple];

    /// The wave's name in an `ERROR` line.
    #[must_use]
    pub fn label(self) -> &'static str {
        let label = match self {
            Self::Shear => "shear wave",
            Self::Simple => "simple wave",
        };
        assert!(!label.is_empty(), "a wave has a name");
        label
    }
}

/// One run that the checks make: a smooth wave on N cells of [0, 1), along x, with periodic
/// boundaries, from t = 0 to [`END_TIME`], at `crate::thresholds::COURANT_NUMBER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmoothRun {
    /// The wave.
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

    /// The wave.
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
        ShallowWaterInitial::new(GRAVITY, Boundary::Periodic, averages)
    }

    /// The exact cell averages at the end time.
    pub(crate) fn exact(self) -> [Box<[f64]>; 4] {
        let exact = exact_smooth_averages(self.wave, self.cells(), END_TIME);
        let cells = self.cells().to_usize();
        assert!(exact.iter().all(|row| row.len() == cells), "each variable has every cell");
        exact
    }

    /// The run in an `ERROR` line.
    fn describe(self) -> String {
        let line =
            format!("{}, N = {}, t = {END_TIME}, along x", self.wave.label(), self.cells().value());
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
        let label = self.wave.label();
        let finished =
            run_to_end::<SteppedShallowWater<S>>(&problem, END_TIME, Check::Finite, label)
                .map_err(|failure| failure.message)?;
        assert!(finished.steps > 0, "a run takes at least one step");
        assert_eq!(finished.averages.len(), 4 * self.cells().to_usize(), "a run keeps its cells");
        Ok(finished.averages)
    }

    /// The L1 distance to the exact averages of `averages`, one row per variable at the end time,
    /// or the message of the `ERROR` line if one is missing or not finite.
    fn error(self, averages: [&[f64]; 4]) -> Result<f64, String> {
        finite_and_sized(averages, self.cells())
            .map_err(|message| format!("{}: {message}", self.describe()))?;
        let exact = self.exact();
        let error = l1_distance(averages, exact.each_ref().map(|row| &**row));
        assert!(error.is_finite(), "the distance of finite averages is finite");
        Ok(error)
    }
}

/// The checks on the smooth waves that a shallow water row's `properties` and Riemann solver
/// select.
///
/// They are the observed order on both waves, and the error ceiling on every wave that has one for
/// the row's formal order. They come beside those of [`super::checks`] and [`super::exact_checks`].
///
/// # Panics
///
/// If the row does not declare periodic boundaries, which the waves need: a row that could not run
/// them is refused rather than left without these checks.
#[must_use]
pub fn smooth_checks(properties: &Properties, solver: RiemannSolver) -> Box<[ShallowWaterCheck]> {
    let (formal_order, method) = (properties.formal_order, properties.method);
    assert_eq!(properties.system, System::ShallowWater, "the properties are of shallow water");
    assert!(
        properties.boundaries.contains(&Boundary::Periodic),
        "ERROR properties: a shallow water row declares periodic boundaries, which the smooth \
         waves have",
    );
    let bounded: &[SmoothWave] =
        if formal_order == 1 { &[SmoothWave::Shear] } else { &SmoothWave::ALL };
    let orders =
        SmoothWave::ALL.map(|wave| ShallowWaterCheck::Order { wave, formal_order, method });
    let ceilings = bounded.iter().map(|&wave| ShallowWaterCheck::ErrorCeiling {
        wave,
        formal_order,
        method,
        solver,
    });
    orders.into_iter().chain(ceilings).collect()
}

/// Runs every check of [`smooth_checks`] on the scheme `S`, and returns the failures, at most one
/// per check, in the order they ran.
#[must_use]
pub fn check_shallow_water_smooth<S: ShallowWaterScheme>(
    properties: &Properties,
    solver: RiemannSolver,
) -> Box<[ShallowWaterFailure]> {
    let checks = smooth_checks(properties, solver);
    assert!(!checks.is_empty(), "every row has checks on the smooth waves");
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

/// Runs one check of [`smooth_checks`] on the scheme `S`, with the runs on its wave that `place`
/// holds, if any ([`evolved`]).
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
        | ShallowWaterCheck::Outflow => {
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
            };
            ERROR_CEILING_FACTOR * coefficient * spacing
        }
        (2, Method::Plm { limiter, integrator }, wave) => {
            let row = ERROR_CEILINGS_SHALLOW_WATER_PLM.iter().find(|row| {
                row.limiter == limiter && row.solver == solver && row.integrator == integrator
            })?;
            let coefficient = match wave {
                SmoothWave::Shear => row.shear,
                SmoothWave::Simple => row.simple,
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
/// is missing or not finite, or if the row has no ceiling on the run's wave, as a row of order 1
/// has on the shear wave alone.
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
