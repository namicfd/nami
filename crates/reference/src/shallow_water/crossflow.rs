//! The steady flow over a bump with a uniform transverse velocity, and the check of its transverse
//! momentum. It is the one run that the checks of a scheme with one axis make with a transverse
//! velocity over a bed that is not flat.
//!
//! The flow is the steady one of `super::bed` along x, with v = ½ ([`TRANSVERSE`]) everywhere: h,
//! hu and b are that flow's, and hv = v h. It is still exact and steady. The transverse velocity is
//! in no term of the equations of h and hu. That of hv, ∂(hv)/∂t + ∂(hu v)/∂x = 0, has no source,
//! since the bed varies along x alone, and its flux hu v is uniform, as hu and v are. v is a power
//! of two, so the averages of hv are v times those of h without a rounding.
//!
//! **The bound of the check is derived.** Where v is the same on both sides of a face, the flux of
//! hv of LLF, HLLE and HLLC is v times their flux of h. So a scheme that takes v to its faces keeps
//! a uniform v uniform in exact arithmetic: hv stays v times the scheme's own h, and the L1 error
//! of hv is v times that of h. The check allows `crate::thresholds::ERROR_CEILING_FACTOR` times as
//! much, at every N of [`RESOLUTIONS`].
//!
//! The order does not see every such error. Donor cell whose hydrostatic reconstruction lowers h at
//! a face, but not hv with it, still converges at order 1, and its L1 error of hv is four times v
//! times that of h. A scheme of order 1 has no ceiling on the steady flow.
//!
//! Two limits. An error that adds less than half of v times the error of h to that of hv passes,
//! and so does one along y alone, which rotation catches on this same flow (`crate::checks`). And a
//! scheme that kept h to round-off would need a bound on the round-off of hv. None here does.

use base::index::CellCount;

use super::exact::GRAVITY;
use super::smooth::{END_TIME, RESOLUTIONS, SmoothWave};
use super::waves::exact_smooth_averages;
use super::{ShallowWaterCheck, ShallowWaterFailure};
use crate::checks::invariants::sum_compensated;
use crate::checks::shallow_water::SteppedShallowWater;
use crate::checks::{Check, run as run_to_end};
use crate::contract::{
    Axis, Boundary, Courant, ShallowWaterInitial, ShallowWaterProblem, ShallowWaterScheme,
    ShallowWaterVariable, shallow_water_row,
};
use crate::thresholds::{COURANT_NUMBER, ERROR_CEILING_FACTOR};

/// The flow's name in an `ERROR` line.
pub(crate) const LABEL: &str = "crossflow over a bump";

/// The transverse velocity v, a power of two and not one of the normal velocities, 0.3 to 0.4.
pub(crate) const TRANSVERSE: f64 = 0.5;

/// The exact averages of h, hu, hv and b on `cells` cells, at every time.
pub(crate) fn exact(cells: CellCount) -> [Box<[f64]>; 4] {
    let [depth, normal, still, bed] = exact_smooth_averages(SmoothWave::Steady, cells, 0.0);
    assert!(still.iter().all(|average| *average == 0.0), "the steady flow lies along x");
    let transverse: Box<[f64]> = depth.iter().map(|height| TRANSVERSE * height).collect();
    assert_eq!(transverse.len(), cells.to_usize(), "one average per cell");
    [depth, normal, transverse, bed]
}

/// The flow's data on `cells` cells of a periodic grid.
pub(crate) fn initial(cells: CellCount) -> ShallowWaterInitial {
    let initial = ShallowWaterInitial::new(GRAVITY, Boundary::Periodic, exact(cells));
    assert_eq!(initial.cells(), cells, "the data has the cells asked for");
    assert!(!initial.is_flat(), "the bump is not flat");
    initial
}

/// The L1 errors of a run at its end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Errors {
    /// That of h.
    pub(crate) depth: f64,
    /// That of hv.
    pub(crate) transverse: f64,
}

/// The L1 distance of two rows of averages on the same cells.
fn distance(found: &[f64], exact: &[f64]) -> f64 {
    assert_eq!(found.len(), exact.len(), "the averages are on the same cells");
    assert!(!found.is_empty(), "an L1 distance needs at least one cell");
    let apart = found.iter().zip(exact).map(|(average, truth)| (average - truth).abs());
    sum_compensated(apart) / f64::from(CellCount::from_usize(found.len()).value())
}

/// The [`Errors`] of a new scheme `S` at the end of its run on `cells` cells.
///
/// # Errors
///
/// The message of the `ERROR` line if a step leaves a value that is not finite or a depth that is
/// not positive.
pub(crate) fn errors<S: ShallowWaterScheme>(cells: CellCount) -> Result<Errors, String> {
    let start = initial(cells);
    let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), &start);
    let finished = run_to_end::<SteppedShallowWater<S>>(&problem, END_TIME, Check::Finite, LABEL)
        .map_err(|failure| failure.message)?;
    assert!(finished.steps > 0, "a run takes at least one step");
    let error = |variable: ShallowWaterVariable| {
        distance(shallow_water_row(&finished.averages, variable), start.averages(variable))
    };
    let errors = Errors {
        depth: error(ShallowWaterVariable::Depth),
        transverse: error(ShallowWaterVariable::MomentumY),
    };
    assert!(errors.depth.is_finite(), "finite averages have a finite error of h");
    assert!(errors.transverse.is_finite(), "and of hv");
    Ok(errors)
}

/// The check [`ShallowWaterCheck::TransverseMomentum`] of the scheme `S` at every resolution,
/// stopping at the first failure.
///
/// # Errors
///
/// The [`ShallowWaterFailure`] of the first run whose error of hv is above the bound, or that
/// leaves a value that is not finite or a depth that is not positive.
pub(super) fn transverse_momentum<S: ShallowWaterScheme>() -> Result<(), ShallowWaterFailure> {
    let check = ShallowWaterCheck::TransverseMomentum;
    assert!(RESOLUTIONS.is_sorted(), "the resolutions increase");
    for count in RESOLUTIONS {
        errors::<S>(CellCount::new(count))
            .and_then(|found| verdict(count, found))
            .map_err(|message| ShallowWaterFailure { check, message })?;
    }
    Ok(())
}

/// The verdict on the errors of a run on `count` cells.
fn verdict(count: u32, Errors { depth, transverse }: Errors) -> Result<(), String> {
    assert!(depth >= 0.0, "an L1 error is never negative, got {depth}");
    assert!(transverse >= 0.0, "an L1 error is never negative, got {transverse}");
    let allowed = ERROR_CEILING_FACTOR * TRANSVERSE * depth;
    if transverse <= allowed {
        return Ok(());
    }
    Err(format!(
        "{LABEL}, N = {count}, t = {END_TIME}, along x: L1 error {transverse:.3e} of hv, above \
         {allowed:.3e}, which is {ERROR_CEILING_FACTOR} v times the error {depth:.3e} of h",
    ))
}

#[cfg(test)]
mod tests;
