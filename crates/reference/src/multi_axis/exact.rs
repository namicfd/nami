//! The checks with several active axes against exact solutions: order and error ceiling on the
//! moving vortex, and the oblique wave in 3D moved correctly.
//!
//! They are those of the M4 plan, The references, with the ceilings of ADR-20261215-2128.
//!
//! The vortex ([`check_euler_vortex`], [`check_shallow_water_vortex`]) runs to t = ⅛ ([`END_TIME`])
//! on N × N cells for each N of [`RESOLUTIONS`], at the share
//! [`MULTI_AXIS_COURANT_SHARE`](crate::thresholds::MULTI_AXIS_COURANT_SHARE) of the row's Courant
//! limit for two axes. The errors are L1 distances to its cell averages, summed over the conserved
//! variables. A row selects ([`vortex_checks`]):
//!
//! - **order:** the finest pair's error ratio is at least 2^(p − δ), as in 1D. It is what catches
//!   PLM with SSP-RK2 that takes a full step along one axis after the other, which passes every
//!   generic check and embedding. For Euler, the error in the plane (z, x) also is that in (x, y)
//!   up to [`VORTEX_PLANE_SHARE`], on the coarsest grid: there the runs agree up to round-off only,
//!   since the update adds the axes in the order x, y, z, so rotation does not compare their bits.
//!   That comparison also catches donor cell that takes the axes in turn;
//! - **error ceiling,** for order 2: measured from `reference`'s own controls, the field `vortex`
//!   of [`ERROR_CEILINGS_EULER_PLM`] and [`ERROR_CEILINGS_SHALLOW_WATER_PLM`]. Order 1 has none,
//!   since no error term is derived for the vortex. Its ceilings in 1D stay.
//!
//! The ceiling is also public on averages, and the oblique wave in 3D has a moved-correctly check
//! on averages alone ([`euler_wave_moved_correctly`]), so that a test can apply them to a program's
//! own output.
//!
//! `reference`'s controls that never change an average, and those of donor cell and of PLM with
//! SSP-RK2 that take the axes in turn, pass every check of [`checks`](super::checks) in both
//! systems, run once and held by no test. With SSP-RK3 the axes in turn fail the embedding, by
//! round-off alone: its weights ⅓ and ⅔ do not give back the bits of an average that a sweep leaves
//! unchanged. Here a control that never changes an average fails, and so does one that takes the
//! axes in turn, but for donor cell in shallow water. `a_control_split_by_axis_fails_the_order`
//! holds that for PLM with each limiter, SSP-RK2 and LLF in both systems. Every other flux and
//! SSP-RK3 leave a lower ratio, measured once, as was donor cell for Euler with each flux. The
//! nearest to its bound is minmod in shallow water, at 3.446 against 3.482. With HLLC there, the
//! finest ratios with SSP-RK2 and SSP-RK3 are 3.337 and 3.335 for minmod, and against 3.732 they
//! are 2.90 and 2.89 for van Leer and 2.64 and 2.63 for MC.
//!
//! Known limits: donor cell for shallow water that takes the axes in turn passes every check, here
//! and in [`checks`](super::checks). Its order is 1 either way, with finest ratios of 1.875 for
//! LLF, 1.925 for HLLE and 1.932 for HLLC, measured once; order 1 has no ceiling; and the system
//! has no plane (z, x). Only PLM's rows judge the sweep of a shallow water scheme. No order is
//! measured in 3D. The leading error of taking the axes in turn is a sum over pairs of axes, and
//! each pair has the vortex in its plane, (y, z) by the rotation. The oblique wave does not show
//! that every axis is updated: a scheme that skips y or z is at 0.27 of its initial distance by the
//! plan's prototype, under the ½. The embedding shows it.

use base::index::CellCount;

#[cfg(test)]
use super::oblique::Oblique;
use super::oblique::space_averages;
#[cfg(test)]
use super::plm::{Fluid, Recipe, evolved};
use super::stepped::SteppedBox;
use super::vortex::{Whirl, averages as vortex_averages};
use super::{
    BoxCheck, BoxFailure, BoxProblem, BoxScheme, BoxSystem, Euler, Grid, Setting, ShallowWater,
    courant_of,
};
use crate::checks::invariants::sum_compensated;
use crate::checks::{Check, run as run_to_end};
use crate::combinations::Row;
use crate::contract::{Axis, Boundary, Courant, Limiter, Method, Properties, System};
use crate::euler::RiemannSolver;
#[cfg(test)]
use crate::euler::exact::larger;
use crate::shallow_water::RiemannSolver as WaterSolver;
#[cfg(test)]
use crate::thresholds::{COURANT_NUMBER, ERROR_CEILING_FACTOR};
use crate::thresholds::{
    ERROR_CEILINGS_EULER_PLM, ERROR_CEILINGS_SHALLOW_WATER_PLM, ERROR_RATIO_FIRST_ORDER,
    ERROR_RATIO_SECOND_ORDER, ERROR_RATIO_SECOND_ORDER_MINMOD, EULER_MOVED_CORRECTLY_RATIO,
    VORTEX_PLANE_SHARE,
};

/// The cells N along each of the two axes of the runs on the vortex.
pub const RESOLUTIONS: [u32; 3] = [32, 64, 128];

/// The cells N along each of the three axes of the run on the oblique wave.
pub const WAVE_CELLS: u32 = 32;

/// The end time of every run on the vortex and on the oblique wave.
pub const END_TIME: f64 = 0.125;

/// The checks on the vortex that `properties`, of Euler or of shallow water, select: the observed
/// order, and for order 2 the error ceiling.
///
/// They come beside those of [`checks`](super::checks).
#[must_use]
pub fn vortex_checks(properties: &Properties) -> Box<[BoxCheck]> {
    let (formal_order, method) = (properties.formal_order, properties.method);
    let several = matches!(properties.system, System::Euler | System::ShallowWater);
    assert!(several, "ERROR properties: {} has no vortex", properties.system);
    let periodic = properties.boundaries.contains(&Boundary::Periodic);
    assert!(periodic, "ERROR properties: the vortex runs with periodic boundaries");
    let order = BoxCheck::Generic(Check::Order { formal_order, method });
    let ceiling = BoxCheck::Generic(Check::ErrorCeiling { formal_order, method });
    if formal_order == 1 { Box::new([order]) } else { Box::new([order, ceiling]) }
}

/// Runs every check of [`vortex_checks`] that the Euler row `row`, with the Riemann solver
/// `solver`, selects on the scheme `S`, and returns the failures, at most one per check.
///
/// A run in the plane (x, y) that leaves a value that is not finite or a state that is not
/// admissible is the one failure. In the plane (z, x) its failure, whose check is `Finite` or
/// `Admissible`, takes the place of the order's, and the ceiling may fail beside it.
#[must_use]
pub fn check_euler_vortex<S: BoxScheme<System = Euler>>(
    row: &Row,
    solver: RiemannSolver,
) -> Box<[BoxFailure]> {
    assert_eq!(row.properties.system, System::Euler, "{} is an Euler row", row.combination);
    let failures = vortex_failures::<S, 5>(row, euler_ceiling(&row.properties, solver));
    assert!(failures.len() <= 2, "at most one failure per check");
    failures
}

/// Runs every check of [`vortex_checks`] that the shallow water row `row`, with the Riemann solver
/// `solver`, selects on the scheme `S`, and returns the failures, as [`check_euler_vortex`] does.
#[must_use]
pub fn check_shallow_water_vortex<S: BoxScheme<System = ShallowWater>>(
    row: &Row,
    solver: WaterSolver,
) -> Box<[BoxFailure]> {
    let system = row.properties.system;
    assert_eq!(system, System::ShallowWater, "{} is a shallow water row", row.combination);
    let failures = vortex_failures::<S, 4>(row, water_ceiling(&row.properties, solver));
    assert!(failures.len() <= 2, "at most one failure per check");
    failures
}

/// The error ceiling of the Euler row with `properties` and `solver` on `averages`, under the
/// ceiling that [`check_euler_vortex`] uses.
///
/// They are the averages of the vortex in the plane (x, y) at [`END_TIME`] on N × N cells, N one of
/// [`RESOLUTIONS`]: of the five conserved variables in the order of
/// [`EulerVariable::ALL`](crate::contract::EulerVariable::ALL), each with x fastest.
///
/// # Errors
///
/// A [`Check::ErrorCeiling`] failure if the error is above the ceiling, if an average is missing or
/// not finite, or if the row has no ceiling, as one of order 1 has none.
pub fn euler_vortex_ceiling_on_averages(
    properties: &Properties,
    solver: RiemannSolver,
    cells: CellCount,
    averages: [&[f64]; 5],
) -> Result<(), BoxFailure> {
    assert_eq!(properties.system, System::Euler, "the properties are of the Euler equations");
    let outcome = ceiling_on_averages::<Euler, 5>(
        properties,
        euler_ceiling(properties, solver),
        cells,
        averages,
    );
    assert!(outcome.is_err() || properties.formal_order == 2, "order 2 alone has a ceiling");
    outcome
}

/// The error ceiling of the shallow water row with `properties` and `solver` on `averages`, of the
/// four variables in the order of
/// [`ShallowWaterVariable::ALL`](crate::contract::ShallowWaterVariable::ALL), as
/// [`euler_vortex_ceiling_on_averages`].
///
/// # Errors
///
/// As [`euler_vortex_ceiling_on_averages`].
pub fn shallow_water_vortex_ceiling_on_averages(
    properties: &Properties,
    solver: WaterSolver,
    cells: CellCount,
    averages: [&[f64]; 4],
) -> Result<(), BoxFailure> {
    assert_eq!(properties.system, System::ShallowWater, "the properties are of shallow water");
    let outcome = ceiling_on_averages::<ShallowWater, 4>(
        properties,
        water_ceiling(properties, solver),
        cells,
        averages,
    );
    assert!(outcome.is_err() || properties.formal_order == 2, "order 2 alone has a ceiling");
    outcome
}

/// Moved correctly, on the oblique wave in 3D: the distance of `averages` to the exact ones is at
/// most [`EULER_MOVED_CORRECTLY_RATIO`] of the initial averages' distance to them.
///
/// They are the averages at [`END_TIME`] on [`WAVE_CELLS`]³ cells of the five conserved variables
/// in the order of [`EulerVariable::ALL`](crate::contract::EulerVariable::ALL), each with x
/// fastest. The wave is ρ = 1 + ⅛ f(x + y + z − 2t) at the velocity (1, ½, ½) and p = 1/γ, with
/// f(s) = 16z² (1 − z)² and z the fraction of s, periodic on the unit cube.
///
/// # Errors
///
/// A [`Check::MovedCorrectly`] failure if they are farther away, or if an average is missing or not
/// finite.
pub fn euler_wave_moved_correctly(averages: [&[f64]; 5]) -> Result<(), BoxFailure> {
    let check = BoxCheck::Generic(Check::MovedCorrectly);
    let cells = CellCount::new(WAVE_CELLS);
    let grid = Grid::new([WAVE_CELLS; 3]);
    let label = format!("oblique wave, {grid} cells, t = {END_TIME}");
    let fail = |message: String| BoxFailure { check, message: format!("{label}: {message}") };
    let ended = joined::<Euler, 5>(averages, grid).map_err(fail)?;
    let exact = space_averages(cells, END_TIME);
    let distance = l1_distance(&ended, &exact, grid);
    let initial = l1_distance(&space_averages(cells, 0.0), &exact, grid);
    assert!(initial > 0.0, "the wave moves");
    assert!(distance.is_finite(), "the distance of finite averages is finite");
    if distance <= EULER_MOVED_CORRECTLY_RATIO * initial {
        return Ok(());
    }
    Err(fail(format!(
        "L1 distance {distance:.3e} to the exact averages, above {EULER_MOVED_CORRECTLY_RATIO} of \
         the initial averages' {initial:.3e}",
    )))
}

/// The measured ceiling of the Euler row with `properties` and `solver` on the vortex, as the
/// coefficient of Δx², if it has one.
pub(super) fn euler_ceiling(properties: &Properties, solver: RiemannSolver) -> Option<f64> {
    let Method::Plm { limiter, integrator } = properties.method else {
        return None;
    };
    assert_eq!(properties.system, System::Euler, "the ceilings are of the Euler rows");
    let mut rows = ERROR_CEILINGS_EULER_PLM.iter().filter(|row| {
        row.limiter == limiter && row.solver == solver && row.integrator == integrator
    });
    let found = rows.next().map(|row| row.vortex);
    assert!(rows.next().is_none(), "{} with {solver:?} has one row", properties.method);
    assert!(found.is_none_or(|ceiling| ceiling > 0.0), "a ceiling is positive");
    found
}

/// The measured ceiling of the shallow water row with `properties` and `solver` on the vortex, as
/// the coefficient of Δx², if it has one.
pub(super) fn water_ceiling(properties: &Properties, solver: WaterSolver) -> Option<f64> {
    let Method::Plm { limiter, integrator } = properties.method else {
        return None;
    };
    assert_eq!(properties.system, System::ShallowWater, "the ceilings are of the water's rows");
    let mut rows = ERROR_CEILINGS_SHALLOW_WATER_PLM.iter().filter(|row| {
        row.limiter == limiter && row.solver == solver && row.integrator == integrator
    });
    let found = rows.next().map(|row| row.vortex);
    assert!(rows.next().is_none(), "{} with {solver:?} has one row", properties.method);
    assert!(found.is_none_or(|ceiling| ceiling > 0.0), "a ceiling is positive");
    found
}

/// The rows of `averages`, one for each variable of `E`, one after another, or what is wrong with
/// them if one does not have the cells of `grid` or a value is not finite.
fn joined<E: BoxSystem, const VARIABLES: usize>(
    averages: [&[f64]; VARIABLES],
    grid: Grid,
) -> Result<Box<[f64]>, String> {
    assert_eq!(E::VARIABLES.len(), VARIABLES, "a row for each variable");
    let cells = grid.cells();
    for (row, variable) in averages.into_iter().zip(E::VARIABLES) {
        if row.len() != cells.to_usize() {
            return Err(format!("{} averages of the {variable}, not {}", row.len(), cells.value()));
        }
        let found = (0_u32..).zip(row).find(|(_, average)| !average.is_finite());
        if let Some((cell, average)) = found {
            return Err(format!("the {variable} of cell {cell} is {average}"));
        }
    }
    let joined: Box<[f64]> = averages.into_iter().flatten().copied().collect();
    assert_eq!(joined.len(), VARIABLES * cells.to_usize(), "each variable has every cell");
    Ok(joined)
}

/// The L1 distance Σ |ūᵢ − v̄ᵢ| ΔV of two sets of averages on `grid`, summed over the variables.
fn l1_distance(left: &[f64], right: &[f64], grid: Grid) -> f64 {
    assert_eq!(left.len(), right.len(), "the averages are of the same cells and variables");
    assert!(left.len().is_multiple_of(grid.cells().to_usize()), "each variable has every cell");
    let distances = left.iter().zip(right).map(|(own, other)| (own - other).abs());
    sum_compensated(distances) / f64::from(grid.cells().value())
}

/// The plane of a run on the vortex, whose flow turns from its first axis to its second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plane {
    /// (x, y).
    Flat,
    /// (z, x), which the cyclic permutation of the axes that takes x to z takes (x, y) to.
    Turned,
}

impl Plane {
    /// The grid of a run with N = `cells` cells along each axis of the plane.
    pub(super) fn grid(self, cells: CellCount) -> Grid {
        let count = cells.value();
        assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
        let grid = match self {
            Self::Flat => Grid::new([count, count, 1]),
            Self::Turned => Grid::new([count, 1, count]),
        };
        assert_eq!(grid.active().len(), 2, "a plane has two axes");
        grid
    }

    /// The averages of the vortex in the plane at `time`.
    pub(super) fn vortex<E: Whirl<VARIABLES>, const VARIABLES: usize>(
        self,
        cells: CellCount,
        time: f64,
    ) -> Box<[f64]> {
        let flat = vortex_averages::<E, VARIABLES>(cells, time, 1);
        assert_eq!(flat.len(), VARIABLES * self.grid(cells).cells().to_usize(), "every cell");
        match self {
            Self::Flat => flat,
            Self::Turned => {
                assert!(E::AXES.contains(&Axis::AlongZ), "{} runs along z", E::SYSTEM);
                let turned = E::turned(&flat, Axis::AlongZ);
                let source = |[second, _, first]: [u32; 3]| [first, second, 0];
                Self::Flat.grid(cells).gathered(&turned, self.grid(cells), source)
            }
        }
    }

    /// The run of `row` on the vortex in the plane.
    pub(super) fn problem<E: Whirl<VARIABLES>, const VARIABLES: usize>(
        self,
        row: &Row,
        cells: CellCount,
    ) -> BoxProblem<E> {
        let Courant(courant) = courant_of(row, 2);
        assert!(courant < 1.0, "ν is below 1");
        assert_eq!(row.properties.system, E::SYSTEM, "{} is a row of it", row.combination);
        let setting = Setting { constant: E::CONSTANT, boundary: Boundary::Periodic, courant };
        E::problem(self.grid(cells), setting, self.vortex::<E, VARIABLES>(cells, 0.0))
    }

    /// The L1 error of `averages`, those at the end time of the run on N = `cells`.
    pub(super) fn error<E: Whirl<VARIABLES>, const VARIABLES: usize>(
        self,
        cells: CellCount,
        averages: &[f64],
    ) -> f64 {
        let exact = self.vortex::<E, VARIABLES>(cells, END_TIME);
        let error = l1_distance(averages, &exact, self.grid(cells));
        assert!(error.is_finite(), "the distance of finite averages is finite");
        assert!(error >= 0.0, "an L1 error is never negative");
        error
    }
}

/// The L1 error of the scheme `S` of `row` on the vortex in `plane`, on N = `cells`.
fn vortex_error<S, const VARIABLES: usize>(
    row: &Row,
    plane: Plane,
    cells: CellCount,
) -> Result<f64, BoxFailure>
where
    S: BoxScheme,
    S::System: Whirl<VARIABLES>,
{
    let problem = plane.problem::<S::System, VARIABLES>(row, cells);
    let ended = run_to_end::<SteppedBox<S>>(&&problem, END_TIME, Check::Finite, "vortex")?;
    assert!(ended.steps > 0, "a run takes at least one step");
    assert_eq!(ended.averages.len(), problem.averages.len(), "a run keeps its cells");
    Ok(plane.error::<S::System, VARIABLES>(cells, &ended.averages))
}

/// The failures of the scheme `S` of `row` on the vortex, with the row's `ceiling` as the
/// coefficient of Δx², if it has one.
fn vortex_failures<S, const VARIABLES: usize>(row: &Row, ceiling: Option<f64>) -> Box<[BoxFailure]>
where
    S: BoxScheme,
    S::System: Whirl<VARIABLES>,
{
    let failures = match scheme_errors::<S, VARIABLES>(row) {
        Ok(errors) => judged::<S, VARIABLES>(row, ceiling, &errors),
        Err(failure) => Box::new([failure]),
    };
    let one_line = failures.iter().all(|failure| !failure.message.contains('\n'));
    assert!(one_line, "a failure is one line: {failures:?}");
    failures
}

/// The L1 errors of the scheme `S` of `row` on the vortex in the plane (x, y), each with its N of
/// [`RESOLUTIONS`], or the failure of the first run that does not end.
pub(super) fn scheme_errors<S, const VARIABLES: usize>(
    row: &Row,
) -> Result<[(CellCount, f64); 3], BoxFailure>
where
    S: BoxScheme,
    S::System: Whirl<VARIABLES>,
{
    let mut errors = RESOLUTIONS.map(|cells| (CellCount::new(cells), 0.0));
    for (cells, error) in &mut errors {
        *error = vortex_error::<S, VARIABLES>(row, Plane::Flat, *cells)?;
    }
    assert!(errors.is_sorted_by(|(coarse, _), (fine, _)| coarse < fine), "coarsest first");
    Ok(errors)
}

/// The failures of the checks of `row` on the vortex, on the `errors` of [`scheme_errors`], with
/// the row's `ceiling` as the coefficient of Δx², if it has one.
pub(super) fn judged<S, const VARIABLES: usize>(
    row: &Row,
    ceiling: Option<f64>,
    errors: &[(CellCount, f64); 3],
) -> Box<[BoxFailure]>
where
    S: BoxScheme,
    S::System: Whirl<VARIABLES>,
{
    let checks = vortex_checks(&row.properties);
    let failures: Box<[BoxFailure]> = checks
        .iter()
        .filter_map(|check| {
            let outcome = if matches!(check, BoxCheck::Generic(Check::Order { .. })) {
                order(*check, errors)
                    .and_then(|()| planes_agree::<S, VARIABLES>(*check, row, errors[0]))
            } else {
                errors
                    .iter()
                    .try_for_each(|(cells, error)| under_ceiling(*check, ceiling, *cells, *error))
            };
            outcome.err()
        })
        .collect();
    assert!(!checks.is_empty(), "every row has a check on the vortex");
    assert!(failures.len() <= checks.len(), "at most one failure per check");
    failures
}

/// The observed order of the errors `errors`, coarsest first: on the finest pair, `e_coarse` ≥
/// 2^(p − δ) `e_fine`.
fn order(check: BoxCheck, errors: &[(CellCount, f64); 3]) -> Result<(), BoxFailure> {
    let BoxCheck::Generic(Check::Order { formal_order, method }) = check else {
        unreachable!("the observed order, not {check}");
    };
    // An exhaustive match: a formal order and method with no ratio here have no check, and fail.
    let least_ratio = match (formal_order, method) {
        (1, Method::DonorCellForwardEuler) => ERROR_RATIO_FIRST_ORDER,
        (2, Method::Plm { limiter: Limiter::Minmod, .. }) => ERROR_RATIO_SECOND_ORDER_MINMOD,
        (2, Method::Plm { .. }) => ERROR_RATIO_SECOND_ORDER,
        (other, _) => {
            let message = format!("no observed-order reference for formal order {other}, {method}");
            return Err(BoxFailure { check, message });
        }
    };
    assert!(least_ratio > 1.0, "an order above 0 means the error falls");
    let [.., (coarse_cells, coarse), (fine_cells, fine)] = *errors;
    assert_eq!(2 * coarse_cells.value(), fine_cells.value(), "the ratio is that of a doubling");
    if coarse >= least_ratio * fine {
        return Ok(());
    }
    let message = format!(
        "vortex: L1 errors {coarse:.3e} on {} cells along each axis and {fine:.3e} on {}: their \
         ratio is below 2^(p − δ) = {least_ratio}",
        coarse_cells.value(),
        fine_cells.value(),
    );
    Err(BoxFailure { check, message })
}

/// For a system with a third axis, the error of `S` on the vortex in the plane (z, x) is that in
/// (x, y), given with its N as `flat`, up to the share [`VORTEX_PLANE_SHARE`]; `check` fails if
/// not.
fn planes_agree<S, const VARIABLES: usize>(
    check: BoxCheck,
    row: &Row,
    (cells, flat): (CellCount, f64),
) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Whirl<VARIABLES>,
{
    if !S::System::AXES.contains(&Axis::AlongZ) {
        return Ok(());
    }
    let turned = vortex_error::<S, VARIABLES>(row, Plane::Turned, cells)?;
    assert!(flat >= 0.0, "an L1 error is never negative");
    assert!(turned.is_finite(), "the error of finite averages is finite");
    if (turned - flat).abs() <= VORTEX_PLANE_SHARE * flat {
        return Ok(());
    }
    let message = format!(
        "vortex, {} cells: L1 error {turned:.6e}, not the {flat:.6e} of the plane (x, y)",
        Plane::Turned.grid(cells),
    );
    Err(BoxFailure { check, message })
}

/// `check` on the L1 error `error` on N = `cells`: it is at most `ceiling` Δx².
fn under_ceiling(
    check: BoxCheck,
    ceiling: Option<f64>,
    cells: CellCount,
    error: f64,
) -> Result<(), BoxFailure> {
    let grid = Plane::Flat.grid(cells);
    let Some(coefficient) = ceiling else {
        let message = format!("vortex, {grid} cells: the row has no measured error ceiling");
        return Err(BoxFailure { check, message });
    };
    let spacing = f64::from(cells.value()).recip();
    let most = coefficient * spacing * spacing;
    assert!(most > 0.0, "a ceiling is positive");
    assert!(error.is_finite(), "the error of finite averages is finite");
    if error <= most {
        return Ok(());
    }
    let message =
        format!("vortex, {grid} cells: L1 error {error:.3e}, above the ceiling {most:.3e}");
    Err(BoxFailure { check, message })
}

/// The ceiling check of a row with `properties` and the coefficient `ceiling` on `averages`, on N =
/// `cells`.
fn ceiling_on_averages<E: Whirl<VARIABLES>, const VARIABLES: usize>(
    properties: &Properties,
    ceiling: Option<f64>,
    cells: CellCount,
    averages: [&[f64]; VARIABLES],
) -> Result<(), BoxFailure> {
    let (formal_order, method) = (properties.formal_order, properties.method);
    let check = BoxCheck::Generic(Check::ErrorCeiling { formal_order, method });
    let count = cells.value();
    assert!(RESOLUTIONS.contains(&count), "the vortex runs at N = 32, 64 or 128, not {count}");
    let grid = Plane::Flat.grid(cells);
    let ended = joined::<E, VARIABLES>(averages, grid).map_err(|message| BoxFailure {
        check,
        message: format!("vortex, {grid} cells: {message}"),
    })?;
    assert_eq!(E::SYSTEM, properties.system, "the averages are of the row's system");
    under_ceiling(check, ceiling, cells, Plane::Flat.error::<E, VARIABLES>(cells, &ended))
}

/// The L1 errors of the scheme `recipe` on the vortex in the plane (x, y) at the Courant number of
/// `row`, each with its N of `counts`, coarsest first: those that the checks of the row compare.
#[cfg(test)]
pub(crate) fn vortex_errors<M, const VARIABLES: usize, const RUNS: usize>(
    row: &Row,
    recipe: Recipe<M::Flux>,
    counts: [u32; RUNS],
) -> [(CellCount, f64); RUNS]
where
    M: Fluid<VARIABLES> + Whirl<VARIABLES>,
{
    let errors = counts.map(|count| {
        let cells = CellCount::new(count);
        let problem = Plane::Flat.problem::<M, VARIABLES>(row, cells);
        let ended = evolved(&problem, recipe, END_TIME);
        (cells, Plane::Flat.error::<M, VARIABLES>(cells, &ended))
    });
    assert!(errors.is_sorted_by(|(_, coarse), (_, fine)| coarse > fine), "the error falls");
    assert!(errors.iter().all(|(_, error)| *error > 0.0), "every scheme errs");
    errors
}

/// The ceiling that ADR-20261215-2128 makes of a control's `errors`, each with its N:
/// [`ERROR_CEILING_FACTOR`] times the largest error · N², rounded up to a multiple of 1/`scale`.
#[cfg(test)]
pub(crate) fn vortex_ceiling(errors: &[(CellCount, f64)], scale: f64) -> f64 {
    let scaled = errors.iter().map(|(cells, error)| {
        let count = f64::from(cells.value());
        error * count * count
    });
    let most = ERROR_CEILING_FACTOR * scaled.fold(0.0, larger);
    let ceiling = (most * scale).ceil() / scale;
    assert!(most > 0.0, "the control errs");
    assert!(ceiling >= most, "rounded up");
    ceiling
}

/// The L1 error of the scheme `recipe` on the oblique wave of `M` in 2D on N = `cells` cells along
/// each axis, at the Courant number 9/40 of the PLM rows.
#[cfg(test)]
pub(crate) fn oblique_error<M, const VARIABLES: usize>(
    recipe: Recipe<M::Flux>,
    cells: CellCount,
) -> f64
where
    M: Fluid<VARIABLES> + Oblique,
{
    let grid = Plane::Flat.grid(cells);
    let setting = Setting {
        constant: <M as Fluid<VARIABLES>>::CONSTANT,
        boundary: Boundary::Periodic,
        courant: 0.5 * COURANT_NUMBER,
    };
    let problem = M::problem(grid, setting, M::plane_averages(cells, 0.0));
    let ended = evolved(&problem, recipe, END_TIME);
    let error = l1_distance(&ended, &M::plane_averages(cells, END_TIME), grid);
    assert!(error > 0.0, "every scheme errs");
    assert!(error < 0.1, "but by less than the wave's size: {error}");
    error
}
