//! Exact cell averages for linear advection, and its checks (ADR-0007).
//!
//! The problem is ∂u/∂t + a ∂u/∂x = 0 on [0, 1) with periodic boundaries; its exact solution is
//! u(x, t) = u₀(x − a t), extended periodically. Cell i covers [i Δx, (i + 1) Δx) with
//! Δx = 1/N. The exact cell averages are computed with arithmetic only, with neither `libm` nor
//! `kernels::math`.
//!
//! The averages are computed in cell units: the shift a t is N a t = j + φ cells, with j whole
//! and φ in [0, 1), and cell i is the image of the cell (i − j) mod N of the initial profile,
//! moved by φ. So moving a profile by a whole number of cells moves its exact averages by an
//! index rotation alone, bitwise.
//!
//! The advection checks set up their own runs, with both signs of a, |a| = 1, at N = 32, 64 and
//! 128 (64, 128 and 256 for the order and the ceiling of order 2), at the Courant number
//! `crate::thresholds::COURANT_NUMBER`, and each fails with one `ERROR` line. Each compares with
//! the exact solution:
//!
//! - **moved correctly:** the pulse on [0.3, 0.45), moved by 0.3, is near its exact shift, by the
//!   ratio and the ceiling of `crate::thresholds::MOVED_CORRECTLY_RATIO` and
//!   `crate::thresholds::MOVED_CORRECTLY_CEILING_COEFFICIENT`;
//! - **observed order** and **error ceiling:** on the smooth profile at t = 1/4, the error ratio of
//!   the finest pair is at least 2^(p − δ), and each error is under the ceiling of the row's
//!   method: 1.5 t D ‖u₀″‖₁ for order 1, on N = 32, 64 and 128, and the measured coefficient of Δx²
//!   that `crate::thresholds` records for each PLM method of order 2, on N = 64, 128 and 256;
//! - **periodic:** the pulse on [−0.075, 0.075), across x = 0, moved by 0.3, is near its exact
//!   periodic shift, by the same ratio and ceiling.
//!
//! The periodic boundary's other check, translation invariance, compares two runs of the scheme
//! and catches a wrong wrap too small for the periodic check. It is written once for every
//! system (`crate::checks::boundary_checks`) and runs on [`cases`], whose pulse across x = 0
//! the periodic check also runs. [`check_advection`] runs the checks above, the boundary checks
//! and every generic check that a combination's properties imply (`crate::checks`).

use base::index::CellCount;

use crate::checks::contracts::Advected;
use crate::checks::invariants::sum_compensated;
use crate::checks::{
    CELLS_COARSEST, Case, Check, Failure, Report, Run, SPEEDS, boundary_checks, describe, run,
    run_checks, select,
};
use crate::contract::{
    Axis, Boundary, Courant, Initial, Limiter, Method, Problem, Properties, Scheme, SspRungeKutta,
    System,
};
use crate::thresholds::{
    COURANT_NUMBER, ERROR_CEILING_FACTOR, ERROR_CEILING_PLM_MC_SSP_RK2,
    ERROR_CEILING_PLM_MC_SSP_RK3, ERROR_CEILING_PLM_MINMOD_SSP_RK2,
    ERROR_CEILING_PLM_MINMOD_SSP_RK3, ERROR_CEILING_PLM_VAN_LEER_SSP_RK2,
    ERROR_CEILING_PLM_VAN_LEER_SSP_RK3, ERROR_RATIO_FIRST_ORDER, ERROR_RATIO_SECOND_ORDER,
    ERROR_RATIO_SECOND_ORDER_MINMOD, MOVED_CORRECTLY_CEILING_COEFFICIENT, MOVED_CORRECTLY_RATIO,
    SMOOTH_CURVATURE_L1_NORM,
};

/// The most cells an exact average is computed for: the whole part of a shift in cells fits in
/// an `i32`, and the edges in cell units, at most N = 2²⁰, keep 33 bits below a cell's width.
const CELLS_LIMIT: u32 = 1 << 20;

/// The shape of an initial profile on [0, 1), extended with period 1.
///
/// It is public so that the viewer can evaluate the exact solution next to a run
/// (ADR-20261217-0004, point 3). A scheme still receives only cell averages: neither `kernels`
/// nor the library of `solver`, which uses `reference` only in its tests, depends on `reference`.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// The smooth profile u₀(x) = 16 x² (1 − x)², whose value and first two derivatives match
    /// at the wrap, so it is C² periodic. Its mass over a period is 8/15.
    Smooth,
    /// The square pulse of height 1 on [start, end), and 0 elsewhere in its period.
    ///
    /// Its width, `end - start` as `f64` computes it, is at least 8ε (`8.0 * f64::EPSILON`) and
    /// at most 1. [`exact_cell_averages`] asserts this and the range of each end.
    Pulse {
        /// The left end of the pulse, in [−1, 1).
        start: f64,
        /// The right end of the pulse, above `start` and at most 1.
        end: f64,
    },
}

/// An initial profile: a shape, moved along +x by a whole number of cells.
#[derive(Clone, Copy, Debug)]
pub struct Profile {
    /// The shape on [0, 1).
    pub shape: Shape,
    /// How many cells the shape is moved along +x, below the cell count N: the averages of the
    /// moved profile are those of the shape, with average i taken from cell (i − rotation) mod N.
    pub rotation: u32,
}

/// The exact cell averages of `profile` at the shift a t, on `cells` cells of [0, 1).
///
/// Average i is that of cell [i/N, (i + 1)/N), with N the value of `cells`. Each is within
/// [`EXACT_AVERAGE_ROUNDING`](crate::thresholds::EXACT_AVERAGE_ROUNDING) · N · ε of the exact
/// value.
///
/// # Panics
///
/// The function asserts each of these limits, so a caller whose input comes from outside the
/// program checks them first:
///
/// - `cells` is a power of two from 4 to 2²⁰;
/// - `shift` is finite, at most 1 in magnitude and not in (−1/(2N), 0);
/// - the profile's `rotation` is below N;
/// - a [`Shape::Pulse`] has its `start` in [−1, 1) and its `end` above `start` and at most 1, and
///   its width `end - start`, as `f64` computes it, is at least 8ε (`8.0 * f64::EPSILON`) and at
///   most 1.
#[must_use]
pub fn exact_cell_averages(profile: Profile, cells: CellCount, shift: f64) -> Box<[f64]> {
    let count = cells.value();
    assert!(count >= 4, "the rounding bound needs at least 4 cells, got {count}");
    assert!(count.is_power_of_two(), "the rounding bound needs N a power of two, got {count}");
    assert!(count <= CELLS_LIMIT, "at most {CELLS_LIMIT} cells, got {count}");
    assert!(shift.abs() <= 1.0, "the shift must be finite and at most 1, got {shift}");
    assert!(profile.rotation < count, "the rotation must be below {count} cells");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    assert_shape(profile.shape);
    let (whole, fraction) = whole_and_fraction(shift * f64::from(count), count);
    let period = i64::from(count);
    let averages: Box<[f64]> = cells
        .indices()
        .map(|cell| {
            let image = i64::from(cell.value()) - whole - i64::from(profile.rotation);
            let source = u32::try_from(image.rem_euclid(period)).expect("below the cell count");
            cell_average(profile.shape, source, fraction, count)
        })
        .collect();
    assert_eq!(averages.len(), cells.to_usize(), "one average per cell");
    assert!(averages.iter().all(|average| average.is_finite()), "every average is finite");
    averages
}

/// Asserts that `shape` is one this module can average.
fn assert_shape(shape: Shape) {
    match shape {
        Shape::Smooth => {}
        Shape::Pulse { start, end } => {
            assert!((-1.0..1.0).contains(&start), "the pulse must start in [−1, 1), at {start}");
            assert!(end > start, "the pulse must end after it starts, [{start}, {end})");
            assert!(end <= 1.0, "the pulse must end in (−1, 1], at {end}");
            assert!(end - start <= 1.0, "the pulse must fit in one period, [{start}, {end})");
            // The copies a period away have ends of at most 2 periods in magnitude: below that
            // they round to a multiple of ε of a period, and at 2 periods they are exact. A width
            // of at least 8ε keeps each copy's ends distinct.
            let narrowest = 8.0 * f64::EPSILON;
            assert!(
                end - start >= narrowest,
                "the pulse [{start}, {end}) must be at least 8ε wide"
            );
        }
    }
}

/// Splits `value`, of magnitude at most `bound`, into a whole number j and a fraction φ in
/// [0, 1) with j + φ = `value` exactly.
///
/// The value must not lie in (−½, 0): there φ = 1 + `value` is not always an `f64` (for
/// −10⁻²⁰ it rounds to 1). Below −½ and from 0 up, φ is a multiple of the unit in the last
/// place of `value` below 1, or 1 + `value` by Sterbenz's lemma, so it is exact.
fn whole_and_fraction(value: f64, bound: u32) -> (i64, f64) {
    assert!(value.abs() <= f64::from(bound), "|{value}| must be at most {bound}");
    assert!(
        value >= 0.0 || value <= -0.5,
        "the value {value} must not lie in (−½, 0), where its fraction may round to 1",
    );
    let limit = i32::try_from(bound).expect("the bound is at most CELLS_LIMIT");
    // The largest whole number not above `value`, by a search over the bounded range: `reference`
    // uses arithmetic only.
    // #[gamma::skip(expr.decrement, reason = "no value lies below the bound")]
    let whole = (-limit..=limit)
        .rev()
        .find(|&candidate| f64::from(candidate) <= value)
        .expect("−bound is not above the value");
    // Exact, as the doc comment shows.
    let fraction = value - f64::from(whole);
    assert!((0.0..1.0).contains(&fraction), "the fraction {fraction} must be in [0, 1)");
    (i64::from(whole), fraction)
}

/// An interval of the line, its ends named at the call site.
#[derive(Clone, Copy, Debug)]
struct Interval {
    /// The lower end.
    start: f64,
    /// The upper end.
    end: f64,
}

/// A cell [`left`, `right`) of the line, in cell units. Its own type, not an [`Interval`], so
/// that `overlap` cannot be called with the cell and the pulse swapped.
#[derive(Clone, Copy, Debug)]
struct CellEdges {
    /// The left edge.
    left: f64,
    /// The right edge.
    right: f64,
}

/// A copy of the pulse [`start`, `end`), in cell units. Its own type, not an [`Interval`], so
/// that `overlap` cannot be called with the cell and the pulse swapped.
#[derive(Clone, Copy, Debug)]
struct PulseEdges {
    /// The lower end.
    start: f64,
    /// The upper end.
    end: f64,
}

/// The average over the cell [k − φ, k + 1 − φ) of `shape`, in cell units of 1/N, with
/// k = `source` and φ = `fraction`.
///
/// N is a power of two, so scaling by N or 1/N is exact, and each edge of the cell and of the
/// pulse rounds once (`crate::thresholds::EXACT_AVERAGE_ROUNDING` counts the roundings).
fn cell_average(shape: Shape, source: u32, fraction: f64, count: u32) -> f64 {
    assert!(source < count, "the source cell {source} must be below {count}");
    assert!((0.0..1.0).contains(&fraction), "the fraction {fraction} must be in [0, 1)");
    assert!(count.is_power_of_two(), "the cell count {count} must be a power of two");
    let cells = f64::from(count);
    let left = f64::from(source) - fraction;
    let right = f64::from(source + 1) - fraction;
    let average = match shape {
        // #[gamma::skip(logical.and_remove_right, relational.gt_to_ge, reason = "both arms agree")]
        Shape::Smooth if source == 0 && fraction > 0.0 => {
            // The cell straddles the wrap: a part of length φ below 1, the rest above 0.
            let below = smooth_mean(Interval { start: (cells - fraction) / cells, end: 1.0 });
            let above = smooth_mean(Interval { start: 0.0, end: (1.0 - fraction) / cells });
            fraction * below + (1.0 - fraction) * above
        }
        Shape::Smooth => smooth_mean(Interval { start: left / cells, end: right / cells }),
        Shape::Pulse { start, end } => {
            // The copies of the pulse one period before, in and after [0, 1). They are a period
            // apart and the cell is narrower, so at most two meet it and the sum rounds once.
            let (low, high) = (start * cells, end * cells);
            let cell = CellEdges { left, right };
            let before = overlap(cell, PulseEdges { start: low - cells, end: high - cells });
            let inside = overlap(cell, PulseEdges { start: low, end: high });
            let after = overlap(cell, PulseEdges { start: low + cells, end: high + cells });
            before + inside + after
        }
    };
    assert!(average.is_finite(), "the average of cell {source} must be finite");
    average
}

/// The mean of u₀(y) = 16 y² (1 − y)² over `interval` = [`start`, `end`] ⊂ [0, 1].
///
/// With midpoint m and half-width h, the mean of a quartic is the Taylor sum
/// u₀(m) + u₀″(m) h²/6 + u₀⁗ h⁴/120, with u₀″ = 32 (6m² − 6m + 1) and u₀⁗ = 384. Unlike the
/// difference of antiderivatives divided by the width, it does not cancel.
fn smooth_mean(interval: Interval) -> f64 {
    let Interval { start, end } = interval;
    assert!(start >= 0.0, "the interval [{start}, {end}] must start in [0, 1]");
    assert!(end <= 1.0, "the interval [{start}, {end}] must end in [0, 1]");
    assert!(start <= end, "the interval [{start}, {end}] must not be reversed");
    let middle = start.midpoint(end);
    // #[gamma::skip(literal.float_negate, reason = "only its square is read")]
    let half_width = 0.5 * (end - start);
    let product = middle * (1.0 - middle);
    let value = 16.0 * product * product;
    let curvature = (6.0 * middle - 6.0) * middle + 1.0;
    let half_width_squared = half_width * half_width;
    let mean = value
        + 16.0 / 3.0 * curvature * half_width_squared
        + 16.0 / 5.0 * half_width_squared * half_width_squared;
    assert!(mean >= 0.0, "the mean of a non-negative profile is non-negative, got {mean}");
    mean
}

/// The length of the overlap of `cell` = [`left`, `right`), one unit wide up to the rounding
/// of its edges, with `pulse` = [`start`, `end`), in cell units.
///
/// Written as 1 minus the parts of the cell outside the pulse, so a cell inside the pulse gets
/// exactly 1.
fn overlap(cell: CellEdges, pulse: PulseEdges) -> f64 {
    let CellEdges { left, right } = cell;
    let PulseEdges { start, end } = pulse;
    assert!(start < end, "the pulse [{start}, {end}) must not be empty");
    assert!(left < right, "the cell [{left}, {right}) must not be empty");
    if right <= start || left >= end {
        return 0.0;
    }
    // #[gamma::skip(relational.gt_to_ge, reason = "equal ends give 0 too")]
    let outside_left = if start > left { start - left } else { 0.0 };
    // #[gamma::skip(relational.gt_to_ge, reason = "equal ends give 0 too")]
    let outside_right = if right > end { right - end } else { 0.0 };
    let length = 1.0 - outside_left - outside_right;
    assert!(length >= 0.0, "an overlap must not be negative, got {length}");
    length
}

/// The L1 distance Σ |ūᵢ − v̄ᵢ| Δx of two sets of finite averages on the same cells, with a
/// compensated sum.
fn l1_distance(left: &[f64], right: &[f64]) -> f64 {
    assert_eq!(left.len(), right.len(), "the averages must be on the same cells");
    let cells = CellCount::from_usize(left.len()).value();
    assert!(cells > 0, "an L1 distance needs at least one cell");
    let terms = left
        .iter()
        .zip(right)
        .map(|(left_average, right_average)| (left_average - right_average).abs());
    let distance = sum_compensated(terms) / f64::from(cells);
    assert!(distance >= 0.0, "an L1 distance is never negative, got {distance}");
    distance
}

/// The first cell whose average is NaN or infinite, if any.
fn non_finite_cell(averages: &[f64]) -> Option<(u32, f64)> {
    assert!(!averages.is_empty(), "there must be averages to inspect");
    let found = (0_u32..)
        .zip(averages)
        .find(|(_, average)| !average.is_finite())
        .map(|(cell, &average)| (cell, average));
    let every_finite = averages.iter().all(|average| average.is_finite());
    assert_eq!(found.is_none(), every_finite, "a cell is found exactly when one is not finite");
    found
}

/// The verdict of moved correctly on one run of a pulse of height 1 (ADR-0007): its L1
/// distance E to the exact averages is at most [`MOVED_CORRECTLY_RATIO`] of the initial
/// averages' distance, and E² is at most [`MOVED_CORRECTLY_CEILING_COEFFICIENT`] · |s| Δx, for
/// the shift s = a t. `Err` holds the failure's description.
fn moved_correctly_verdict(
    initial: &[f64],
    result: &[f64],
    exact: &[f64],
    shift: f64,
) -> Result<(), String> {
    assert_eq!(initial.len(), exact.len(), "the initial averages must be on the exact's cells");
    assert!(shift.abs() > 0.0, "the run must move the pulse, shift {shift}");
    if let Some((cell, average)) = non_finite_cell(result) {
        return Err(format!("the average of cell {cell} is {average}"));
    }
    if result.len() != exact.len() {
        return Err(format!("{} averages, not {}", result.len(), exact.len()));
    }
    let cells = CellCount::from_usize(exact.len()).value();
    let distance = l1_distance(result, exact);
    let initial_distance = l1_distance(initial, exact);
    assert!(initial_distance > 0.0, "the exact solution must differ from the initial data");
    let within_ratio = distance <= MOVED_CORRECTLY_RATIO * initial_distance;
    if !within_ratio {
        return Err(format!(
            "L1 distance {distance:.3e} to the exact solution, above {MOVED_CORRECTLY_RATIO} of \
             the initial distance {initial_distance:.3e}",
        ));
    }
    let ceiling = MOVED_CORRECTLY_CEILING_COEFFICIENT * shift.abs() / f64::from(cells);
    let within_ceiling = distance * distance <= ceiling;
    if !within_ceiling {
        return Err(format!(
            "L1 distance {distance:.3e} to the exact solution, whose square is above \
             {MOVED_CORRECTLY_CEILING_COEFFICIENT} · |s| Δx = {ceiling:.3e}",
        ));
    }
    Ok(())
}

/// How a run moves the profile, named at the call site.
#[derive(Clone, Copy, Debug)]
struct Motion {
    /// The advection speed a, either sign, not zero.
    speed: f64,
    /// The time t at which the run ends.
    time: f64,
}

/// The error ceiling of formal order 1 on `cells` cells, for a run with speed a = `motion.speed`
/// that ends at t = `motion.time`: [`ERROR_CEILING_FACTOR`] · t D ‖u₀″‖₁, with the numerical
/// diffusion D = |a| Δx (1 − ν)/2 of upwind at ν = [`COURANT_NUMBER`].
fn error_ceiling_order_one(cells: u32, motion: Motion) -> f64 {
    let Motion { speed, time } = motion;
    assert!(cells > 0, "the ceiling needs at least one cell");
    assert!(time > 0.0, "the ceiling needs a positive time, got {time}");
    let diffusion = speed.abs() / f64::from(cells) * (1.0 - COURANT_NUMBER) / 2.0;
    let ceiling = ERROR_CEILING_FACTOR * time * diffusion * SMOOTH_CURVATURE_L1_NORM;
    assert!(ceiling > 0.0, "the ceiling must be positive, got {ceiling}");
    ceiling
}

/// Asserts that `errors` hold at least two resolutions, each twice the one before.
fn assert_doubling(errors: &[(u32, f64)]) {
    assert!(errors.len() >= 2, "the order needs at least two resolutions");
    for pair in errors.windows(2) {
        let &[(coarse, _), (fine, _)] = pair else {
            unreachable!("a window of two holds two resolutions");
        };
        assert_eq!(u64::from(fine), 2 * u64::from(coarse), "each resolution doubles the last");
    }
}

/// The verdict of the observed order on the smooth profile's L1 errors at resolutions that
/// double (ADR-0007): on the finest pair, `e_coarse ≥ 2^(p − δ) e_fine`, which says that the
/// observed order is at least p − δ, without a logarithm. δ is 0.1, but 0.2 for PLM with minmod
/// (`crate::thresholds::ORDER_SHORTFALL_MINMOD`).
fn order_verdict(errors: &[(u32, f64)], formal_order: u8, method: Method) -> Result<(), String> {
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    assert_doubling(errors);
    assert!(formal_order >= 1, "a consistent scheme is at least first order");
    // An exhaustive match: a formal order and method with no ratio here have no check, and fail.
    let least_ratio = match (formal_order, method) {
        (1, Method::DonorCellForwardEuler) => ERROR_RATIO_FIRST_ORDER,
        (2, Method::Plm { limiter: Limiter::Minmod, .. }) => ERROR_RATIO_SECOND_ORDER_MINMOD,
        (2, Method::Plm { .. }) => ERROR_RATIO_SECOND_ORDER,
        (other, _) => {
            return Err(format!(
                "no observed-order reference for formal order {other} with {method}"
            ));
        }
    };
    let &[.., (coarse_cells, coarse), (fine_cells, fine)] = errors else {
        unreachable!("at least two resolutions are asserted above");
    };
    let fast_enough = coarse >= least_ratio * fine;
    if fast_enough {
        Ok(())
    } else {
        Err(format!(
            "L1 errors {coarse:.3e} on {coarse_cells} cells and {fine:.3e} on {fine_cells}: \
             their ratio is below 2^(p − δ) = {least_ratio}",
        ))
    }
}

/// The error ceiling of PLM with `limiter` and `integrator` on `cells` cells, for a run of the
/// smooth profile with |a| = 1 that ends at t = 1/4: the coefficient that
/// `crate::thresholds` records for it, times Δx².
fn error_ceiling_order_two(cells: u32, motion: Motion, method: Method) -> Option<f64> {
    let Motion { speed, time } = motion;
    assert!(cells > 0, "the ceiling needs at least one cell");
    assert_eq!(speed.abs().to_bits(), 1.0_f64.to_bits(), "the ceilings are recorded at |a| = 1");
    assert_eq!(time.to_bits(), SMOOTH.time.to_bits(), "the ceilings are recorded at t = 1/4");
    let Method::Plm { limiter, integrator } = method else {
        return None;
    };
    let coefficient = match (limiter, integrator) {
        (Limiter::Minmod, SspRungeKutta::Two) => ERROR_CEILING_PLM_MINMOD_SSP_RK2,
        (Limiter::Minmod, SspRungeKutta::Three) => ERROR_CEILING_PLM_MINMOD_SSP_RK3,
        (Limiter::VanLeer, SspRungeKutta::Two) => ERROR_CEILING_PLM_VAN_LEER_SSP_RK2,
        (Limiter::VanLeer, SspRungeKutta::Three) => ERROR_CEILING_PLM_VAN_LEER_SSP_RK3,
        (Limiter::MonotonizedCentral, SspRungeKutta::Two) => ERROR_CEILING_PLM_MC_SSP_RK2,
        (Limiter::MonotonizedCentral, SspRungeKutta::Three) => ERROR_CEILING_PLM_MC_SSP_RK3,
    };
    // #[gamma::skip(literal.float_negate, reason = "only its square is read")]
    let spacing = 1.0 / f64::from(cells);
    let ceiling = coefficient * spacing * spacing;
    assert!(ceiling > 0.0, "the ceiling must be positive, got {ceiling}");
    Some(ceiling)
}

/// The verdict of the error ceiling on the smooth profile's L1 errors of runs that move it by
/// `motion`: every error is under the ceiling of the formal order p and the method.
fn ceiling_verdict(
    errors: &[(u32, f64)],
    motion: Motion,
    formal_order: u8,
    method: Method,
) -> Result<(), String> {
    let Motion { time, .. } = motion;
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    assert_doubling(errors);
    assert!(time > 0.0, "the runs must end after time 0, at {time}");
    for &(cells, error) in errors {
        // An exhaustive match: a formal order and method with no ceiling here fail.
        let ceiling = match (formal_order, method) {
            (1, Method::DonorCellForwardEuler) => Some(error_ceiling_order_one(cells, motion)),
            (2, _) => error_ceiling_order_two(cells, motion, method),
            _ => None,
        };
        let Some(bound) = ceiling else {
            return Err(format!("no error ceiling for formal order {formal_order} with {method}"));
        };
        let within_ceiling = error <= bound;
        if !within_ceiling {
            return Err(format!(
                "L1 error {error:.3e} on {cells} cells, above the ceiling {bound:.3e}",
            ));
        }
    }
    Ok(())
}

/// One profile that runs start from, with its name and end time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Setup {
    /// The profile's name in an `ERROR` line.
    pub(crate) label: &'static str,
    /// The shape on [0, 1).
    pub(crate) shape: Shape,
    /// The end time t of every run.
    pub(crate) time: f64,
}

/// The smooth profile to t = 1/4, for the order and the error ceiling (the plan's "Order").
pub(crate) const SMOOTH: Setup = Setup { label: "smooth", shape: Shape::Smooth, time: 0.25 };

/// The pulse on [0.3, 0.45) to t = 0.3, for moved correctly: it moves by twice its width.
pub(crate) const PULSE: Setup =
    Setup { label: "pulse", shape: Shape::Pulse { start: 0.3, end: 0.45 }, time: 0.3 };

/// The pulse on [−0.075, 0.075), across x = 0, to t = 0.3, for the periodic checks.
pub(crate) const PULSE_ACROSS: Setup = Setup {
    label: "pulse across x = 0",
    shape: Shape::Pulse { start: -0.075, end: 0.075 },
    time: 0.3,
};

/// Every setup, in the order the generic checks run them.
pub(crate) const SETUPS: [Setup; 3] = [SMOOTH, PULSE, PULSE_ACROSS];

/// The resolutions of every run: N = 32, 64 and 128, none coarser than [`CELLS_COARSEST`].
pub(crate) const RESOLUTIONS: [u32; 3] = [32, 64, 128];

/// The resolutions of the observed order and the error ceiling of formal order 2: N = 64, 128
/// and 256, on which minmod meets its shortfall `crate::thresholds::ORDER_SHORTFALL_MINMOD`
/// and the measured ceilings were taken (ADR-20261215-2128, rules 1 and 6).
pub(crate) const RESOLUTIONS_ORDER_TWO: [u32; 3] = [64, 128, 256];

const _: () = assert!(RESOLUTIONS[0] >= CELLS_COARSEST, "no run is coarser than N = 32");
const _: () = assert!(RESOLUTIONS_ORDER_TWO[0] >= CELLS_COARSEST, "no run is coarser than 32");

/// The resolutions of the smooth runs of the observed order and the error ceiling of
/// `formal_order`: [`RESOLUTIONS_ORDER_TWO`] for order 2, else [`RESOLUTIONS`].
fn smooth_resolutions(formal_order: u8) -> [u32; 3] {
    assert!(formal_order >= 1, "a consistent scheme is at least first order");
    let resolutions = if formal_order == 2 { RESOLUTIONS_ORDER_TWO } else { RESOLUTIONS };
    assert!(resolutions[0] >= CELLS_COARSEST, "no run is coarser than N = 32");
    resolutions
}

/// The initial averages of `profile`, its shape moved by its rotation in cells, on `cells`
/// cells.
pub(crate) fn initial(profile: Profile, cells: u32) -> Initial {
    let Profile { rotation, .. } = profile;
    assert!(cells >= CELLS_COARSEST, "a run has at least {CELLS_COARSEST} cells, not {cells}");
    assert!(rotation < cells, "the rotation {rotation} must be below {cells} cells");
    // #[gamma::skip(literal.float_to_one, reason = "a shift of 1 is a whole period")]
    Initial::new(exact_cell_averages(profile, CellCount::new(cells), 0.0))
}

/// The cases of the generic checks and of translation invariance: each setup at N = 32, 64 and
/// 128 cells (`RESOLUTIONS`).
#[must_use]
pub fn cases() -> Box<[Case]> {
    let cases: Box<[Case]> = SETUPS
        .iter()
        .map(|setup| {
            let initials = RESOLUTIONS
                .map(|cells| initial(Profile { shape: setup.shape, rotation: 0 }, cells));
            Case::new(setup.label, setup.time, initials.into())
        })
        .collect();
    for case in &cases {
        let named = cases.iter().filter(|other| other.label() == case.label()).count();
        assert_eq!(named, 1, "the label {} names one case, as its ERROR lines do", case.label());
    }
    cases
}

/// Every check that `properties` imply for linear advection.
///
/// They are the generic ones ([`select`]), moved correctly, the observed order and the error
/// ceiling of the formal order, and the checks of each boundary type ([`boundary_checks`]).
#[must_use]
pub fn checks(properties: &Properties) -> Box<[Check]> {
    let (formal_order, method) = (properties.formal_order, properties.method);
    let exact = [
        Check::MovedCorrectly,
        Check::Order { formal_order, method },
        Check::ErrorCeiling { formal_order, method },
    ];
    let generic = select(properties);
    let boundaries = boundary_checks(properties);
    let all: Box<[Check]> =
        generic.iter().copied().chain(exact).chain(boundaries.iter().copied()).collect();
    for (position, check) in all.iter().enumerate() {
        assert!(!all.iter().take(position).any(|earlier| earlier == check), "{check} runs once");
    }
    all
}

/// Runs every check that `properties` imply on the scheme `S` (ADR-0042, point 1), and reports
/// each failure as one `ERROR` line.
///
/// # Panics
///
/// If `properties` are not of [`System::Advection`], if they do not declare
/// [`Boundary::Periodic`] exactly once (the runs and their exact solution are periodic), or if
/// [`select`] refuses them: an order below 1, a monotone scheme that does not claim TVD, or a
/// monotone scheme that claims more than first order.
#[must_use]
pub fn check_advection<S: Scheme>(properties: &Properties) -> Report {
    assert_eq!(properties.system, System::Advection, "the properties are of linear advection");
    assert!(
        properties.boundaries.contains(&Boundary::Periodic),
        "the advection runs and their exact solution are periodic, so the boundaries must be",
    );
    let checks = checks(properties);
    run_checks::<S>(&checks, &cases())
}

/// Runs one of the advection checks, which set up their own runs, on the scheme `S`, with both
/// signs of the speed and at every resolution of [`RESOLUTIONS`].
pub(crate) fn run_advection_check<S: Scheme>(check: Check) -> Result<(), Failure> {
    let outcome = match check {
        Check::MovedCorrectly => moved::<S>(PULSE, check),
        Check::Order { formal_order, method } => order::<S>(formal_order, method),
        Check::ErrorCeiling { formal_order, method } => error_ceiling::<S>(formal_order, method),
        Check::Periodic => moved::<S>(PULSE_ACROSS, check),
        Check::Finite
        | Check::Admissible
        | Check::Conservation { .. }
        | Check::StepCount
        | Check::Determinism
        | Check::MirrorSymmetry
        | Check::Rotation
        | Check::MaximumPrinciple { .. }
        | Check::TotalVariation { .. }
        | Check::WaveSpeedBound
        | Check::StepRule
        | Check::EntropyDecay { .. }
        | Check::TranslationInvariance => {
            unreachable!("{check} runs on the cases it is given, not on the advection setups")
        }
        Check::LakeAtRest { .. } => unreachable!("{check} is not a check of linear advection"),
    };
    if let Err(failure) = &outcome {
        assert!(
            failure.check == check || failure.check == Check::Finite,
            "{check} fails as itself or as finite first, not as {}",
            failure.check,
        );
    }
    outcome
}

/// A finished run with what the checks compare it with.
struct Finished {
    /// The initial averages.
    initial: Box<[f64]>,
    /// The run, every value finite.
    run: Run,
    /// The run in an `ERROR` line.
    context: String,
}

/// Runs `setup` from `initial`, its averages on some cells, with speed `speed` along x.
fn run_setup<S: Scheme>(
    setup: Setup,
    initial: &Initial,
    speed: f64,
    check: Check,
) -> Result<Finished, Failure> {
    let problem = Problem::new(Axis::AlongX, speed, Courant(COURANT_NUMBER), initial);
    let finished = run::<Advected<S>>(&problem, setup.time, check, setup.label)?;
    let context = describe(&problem, setup.label);
    assert_eq!(finished.averages.len(), initial.averages().len(), "a run keeps its cells");
    Ok(Finished { initial: initial.averages().into(), run: finished, context })
}

/// Moved correctly, or the periodic check: `setup`'s pulse against its exact shift a t.
fn moved<S: Scheme>(setup: Setup, check: Check) -> Result<(), Failure> {
    assert!(matches!(setup.shape, Shape::Pulse { .. }), "moved correctly runs a pulse");
    for cells in RESOLUTIONS {
        for speed in SPEEDS {
            let finished = run_setup::<S>(
                setup,
                &initial(Profile { shape: setup.shape, rotation: 0 }, cells),
                speed,
                check,
            )?;
            let shift = speed * setup.time;
            let profile = Profile { shape: setup.shape, rotation: 0 };
            let exact = exact_cell_averages(profile, CellCount::new(cells), shift);
            moved_correctly_verdict(&finished.initial, &finished.run.averages, &exact, shift)
                .map_err(|message| Failure {
                    check,
                    message: format!("{}: {message}", finished.context),
                })?;
        }
    }
    Ok(())
}

/// The smooth profile's L1 errors against the exact solution at each of `resolutions`, with
/// speed `speed`.
pub(crate) fn smooth_errors<S: Scheme>(
    speed: f64,
    check: Check,
    resolutions: [u32; 3],
) -> Result<Box<[(u32, f64)]>, Failure> {
    assert!(speed.abs() > 0.0, "the smooth runs must move the profile");
    let mut errors = Vec::with_capacity(resolutions.len());
    for cells in resolutions {
        let finished = run_setup::<S>(
            SMOOTH,
            &initial(Profile { shape: SMOOTH.shape, rotation: 0 }, cells),
            speed,
            check,
        )?;
        let profile = Profile { shape: SMOOTH.shape, rotation: 0 };
        let exact = exact_cell_averages(profile, CellCount::new(cells), speed * SMOOTH.time);
        errors.push((cells, l1_distance(&finished.run.averages, &exact)));
    }
    Ok(errors.into_boxed_slice())
}

/// The observed order on the smooth profile, with both signs of the speed.
fn order<S: Scheme>(formal_order: u8, method: Method) -> Result<(), Failure> {
    assert!(formal_order >= 1, "a consistent scheme is at least first order");
    let check = Check::Order { formal_order, method };
    for speed in SPEEDS {
        let errors = smooth_errors::<S>(speed, check, smooth_resolutions(formal_order))?;
        order_verdict(&errors, formal_order, method).map_err(|message| Failure {
            check,
            message: format!("{}, a = {speed}, along x: {message}", SMOOTH.label),
        })?;
    }
    Ok(())
}

/// The error ceiling on the smooth profile, with both signs of the speed.
fn error_ceiling<S: Scheme>(formal_order: u8, method: Method) -> Result<(), Failure> {
    assert!(formal_order >= 1, "a consistent scheme is at least first order");
    let check = Check::ErrorCeiling { formal_order, method };
    for speed in SPEEDS {
        let errors = smooth_errors::<S>(speed, check, smooth_resolutions(formal_order))?;
        let motion = Motion { speed, time: SMOOTH.time };
        ceiling_verdict(&errors, motion, formal_order, method).map_err(|message| Failure {
            check,
            message: format!("{}, a = {speed}, along x: {message}", SMOOTH.label),
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use base::index::CellCount;

    use super::{
        Motion, Profile, SETUPS, Shape, assert_shape, cases, ceiling_verdict, check_advection,
        checks, exact_cell_averages, initial, moved_correctly_verdict, order_verdict,
        whole_and_fraction,
    };
    use crate::checks::invariants::sum_compensated;
    use crate::checks::plm::{
        Central, Doubled, Minmod, Plm, Rk2, Rk3, Slope, Stages, VanLeer, method_of,
    };
    use crate::checks::schemes::{
        CountingNoOp, CountsByPosition, DoubleDiffusion, Exact, HalfSpeed, HalvingError, NoOp,
        OffByOneWrap, ProducesNan, QuarteringError, Reversed, SlowError, Sound, ThreeTenthsError,
        Unperturbed, Upwind, ZeroGradientWrap,
    };
    use crate::checks::symmetry::translation_verdict;
    use crate::checks::{Check, Report, boundary_checks, run_check, run_checks, select};
    use crate::combinations::TABLE;
    use crate::contract::{Boundary, Limiter, Method, Properties, Scheme, SspRungeKutta, System};
    use crate::thresholds::EXACT_AVERAGE_ROUNDING;

    /// The method of the M0 row, donor cell with forward Euler.
    const M0_METHOD: Method = Method::DonorCellForwardEuler;

    /// The observed order of formal order 1 for the M0 row's method.
    const ORDER_ONE: Check = Check::Order { formal_order: 1, method: M0_METHOD };

    /// The error ceiling of formal order 1 for the M0 row's method.
    const CEILING_ONE: Check = Check::ErrorCeiling { formal_order: 1, method: M0_METHOD };

    /// The properties of the M0 row: formal order 1, monotone, periodic boundaries.
    fn m0_properties() -> Properties {
        let properties = TABLE[0].properties;
        assert_eq!(properties.formal_order, 1, "the M0 row is first order");
        properties
    }

    /// Asserts that exactly `expected` failed, naming the `ERROR` lines if not.
    fn assert_failed(report: &Report, expected: &[Check]) {
        assert_eq!(&*report.failed_checks(), expected, "the checks that fail:\n{report}");
    }

    /// Asserts that `check` alone fails on `S`, as itself.
    fn assert_fails<S: Scheme>(check: Check) {
        let outcome = run_check::<S>(check, &cases());
        let failure = outcome.expect_err("the scheme must fail the check");
        assert_eq!(failure.check, check, "the failure comes from the check itself: {failure}");
        assert!(failure.to_string().starts_with("ERROR "), "a failure is an ERROR line");
    }

    // Goal: upwind, the M0 scheme itself, passes every check that its row implies, so none of
    // them fails a correct scheme. Method: run `check_advection` with the M0 row's properties;
    // no check may fail.
    #[test]
    fn upwind_passes_every_advection_check() {
        let report = check_advection::<Upwind<Sound>>(&m0_properties());
        assert_failed(&report, &[]);
        report.assert_passed();
    }

    // Goal: the exact solution passes every check but its two exemptions, so no check fails on
    // the reference itself. Method: run every check the M0 row implies but mirror symmetry and
    // the observed order on the exact scheme. They are exempt as the plan says: its error is
    // exactly zero, so its error ratio is meaningless, and the exact averages of the mirrored
    // problem agree with the mirrored ones only to rounding.
    #[test]
    fn the_exact_scheme_passes_every_check_but_its_two_exemptions() {
        let properties = m0_properties();
        let exempt = [Check::MirrorSymmetry, ORDER_ONE];
        let all = checks(&properties);
        let selected: Box<[Check]> =
            all.iter().copied().filter(|check| !exempt.contains(check)).collect();
        assert_eq!(selected.len() + exempt.len(), all.len(), "both exemptions are selected");
        assert_failed(&run_checks::<Exact<Unperturbed>>(&selected, &cases()), &[]);
    }

    // Goal: a scheme that does nothing fails moved correctly (ADR-0007: a no-op solver must
    // fail). Method: the no-op of the generic self-tests, which takes no step.
    #[test]
    fn a_no_op_scheme_fails_moved_correctly() {
        assert_fails::<Upwind<NoOp>>(Check::MovedCorrectly);
    }

    // Goal: a no-op that counts its steps and reports the right wave speed, which passes every
    // generic check, still fails (ADR-0007: a no-op solver must fail). Method: the generic
    // selection passes it, and the checks against the exact solution catch it: moved
    // correctly, the order, the ceiling and the periodic check. It treats every cell alike, so
    // translation invariance holds.
    #[test]
    fn a_no_op_that_counts_its_steps_fails_only_against_the_exact_solution() {
        let generic = run_checks::<Upwind<CountingNoOp>>(&select(&m0_properties()), &cases());
        assert_failed(&generic, &[]);
        assert_fails::<Upwind<CountingNoOp>>(Check::MovedCorrectly);
        let report = check_advection::<Upwind<CountingNoOp>>(&m0_properties());
        assert_failed(&report, &WRONG_MOTION);
    }

    /// What a scheme that moves the solution at the wrong speed or the wrong way, or a no-op that
    /// counts its steps, fails: moved correctly, the order, the ceiling and the periodic check,
    /// and nothing that compares a scheme with its own runs.
    const WRONG_MOTION: [Check; 4] =
        [Check::MovedCorrectly, ORDER_ONE, CEILING_ONE, Check::Periodic];

    // Goal: a scheme that moves the solution at half the speed fails moved correctly
    // (exact-solution tier). Method: upwind with the speed a/2 in its fluxes, stepping as
    // upwind does; moved correctly alone fails it, as itself.
    #[test]
    fn a_half_speed_scheme_fails() {
        assert_fails::<Upwind<HalfSpeed>>(Check::MovedCorrectly);
        assert_failed(&check_advection::<Upwind<HalfSpeed>>(&m0_properties()), &WRONG_MOTION);
    }

    // Goal: a scheme that moves the solution the wrong way fails moved correctly
    // (exact-solution tier). Method: upwind with the speed −a in its fluxes; moved correctly
    // alone fails it, as itself.
    #[test]
    fn a_reversed_scheme_fails() {
        assert_fails::<Upwind<Reversed>>(Check::MovedCorrectly);
        assert_failed(&check_advection::<Upwind<Reversed>>(&m0_properties()), &WRONG_MOTION);
    }

    // Goal: upwind passes both periodic checks, so neither fails a correct wrap (ADR-0007: each
    // boundary type gets its own reference). Method: run the periodic check and translation
    // invariance alone on upwind.
    #[test]
    fn upwind_passes_the_periodic_check() {
        let cases = cases();
        for check in [Check::Periodic, Check::TranslationInvariance] {
            assert_eq!(run_check::<Upwind<Sound>>(check, &cases), Ok(()), "upwind passes {check}");
        }
    }

    // Goal: the error ceiling catches the right order with the wrong constant (ADR-0007: error
    // ceilings catch "right order, wrong constant" bugs). Method: upwind with twice its
    // numerical diffusion, still first order, conservative, monotone and symmetric, fails the
    // ceiling and nothing else.
    #[test]
    fn double_diffusion_fails_the_error_ceiling() {
        let report = check_advection::<Upwind<DoubleDiffusion>>(&m0_properties());
        assert_failed(&report, &[CEILING_ONE]);
    }

    // Goal: the order check separates first order from less (convergence tier). Method: the
    // exact averages plus c q^k g at the k-th resolution: with q = ½ the error halves, order
    // 1, and passes; with q = 0.6, order 0.74, below 1 − δ, it fails. Both stay under the error
    // ceiling, so the ratio alone decides.
    #[test]
    fn known_order_passes_with_one_half_and_fails_with_six_tenths() {
        let order = ORDER_ONE;
        let ceiling = CEILING_ONE;
        let cases = cases();
        assert_eq!(run_check::<Exact<HalvingError>>(order, &cases), Ok(()), "q = ½ passes");
        assert_eq!(run_check::<Exact<HalvingError>>(ceiling, &cases), Ok(()), "under 1/1.5");
        assert_fails::<Exact<SlowError>>(order);
        assert_eq!(run_check::<Exact<SlowError>>(ceiling, &cases), Ok(()), "q = 0.6 is under");
    }

    // Goal: the order check separates second order from less, for both shortfalls of order 2,
    // δ = 0.1 (MC) and δ = 0.2 (minmod), on N = 64, 128 and 256 (convergence tier). Method: the
    // exact averages plus c q^k g at the k-th resolution: with q = ¼ the error quarters, order
    // 2, and passes; with q = 0.3, order 1.74, below 2 − δ for both, it fails. Both stay under
    // the error ceiling, so the ratio alone decides.
    #[test]
    fn known_order_two_passes_with_one_quarter_and_fails_with_three_tenths() {
        let cases = cases();
        let methods = [
            Method::Plm { limiter: Limiter::MonotonizedCentral, integrator: SspRungeKutta::Three },
            Method::Plm { limiter: Limiter::Minmod, integrator: SspRungeKutta::Two },
        ];
        for method in methods {
            let order = Check::Order { formal_order: 2, method };
            let ceiling = Check::ErrorCeiling { formal_order: 2, method };
            let quartering = run_check::<Exact<QuarteringError>>(order, &cases);
            assert_eq!(quartering, Ok(()), "q = ¼ passes order 2 for {method}");
            let under = run_check::<Exact<QuarteringError>>(ceiling, &cases);
            assert_eq!(under, Ok(()), "q = ¼ is under the ceiling of {method}");
            assert_fails::<Exact<ThreeTenthsError>>(order);
            let slow = run_check::<Exact<ThreeTenthsError>>(ceiling, &cases);
            assert_eq!(slow, Ok(()), "q = 0.3 is under the ceiling of {method}");
        }
    }

    // Goal: each limiter's error ceiling catches the right order with the wrong constant
    // (ADR-0007: error ceilings catch "right order, wrong constant" bugs), with either
    // integrator. Method: `reference`'s PLM control passes its ceiling, and the same control with
    // its error against the exact solution doubled fails it, as itself, and passes the order.
    #[test]
    fn twice_each_limiters_error_fails_its_ceiling() {
        twice_the_error_fails_the_ceiling::<Minmod, Rk2>();
        twice_the_error_fails_the_ceiling::<Minmod, Rk3>();
        twice_the_error_fails_the_ceiling::<VanLeer, Rk2>();
        twice_the_error_fails_the_ceiling::<VanLeer, Rk3>();
        twice_the_error_fails_the_ceiling::<Central, Rk2>();
        twice_the_error_fails_the_ceiling::<Central, Rk3>();
    }

    /// Asserts that PLM with `L` and `I` passes its error ceiling and its order, and that the
    /// same scheme with twice its error fails the ceiling and passes the order.
    fn twice_the_error_fails_the_ceiling<L: Slope, I: Stages>() {
        let method = method_of::<L, I>();
        let ceiling = Check::ErrorCeiling { formal_order: 2, method };
        let order = Check::Order { formal_order: 2, method };
        let cases = cases();
        assert_eq!(run_check::<Plm<L, I>>(ceiling, &cases), Ok(()), "{method} is under");
        assert_eq!(run_check::<Plm<L, I>>(order, &cases), Ok(()), "{method} has order 2");
        assert_fails::<Doubled<Plm<L, I>>>(ceiling);
        let doubled = run_check::<Doubled<Plm<L, I>>>(order, &cases);
        assert_eq!(doubled, Ok(()), "twice the error of {method} keeps its order");
    }

    // Goal: `reference`'s own PLM, with each limiter and each integrator, passes every check that
    // the properties of its row would select: formal order 2, TVD, not monotone, periodic, its
    // method's thresholds (the plan's positive controls), and a no-op does not. Method: run
    // `check_advection` on each control, and on the no-op that counts its steps.
    #[test]
    fn plm_with_each_limiter_passes_every_check_of_its_properties() {
        plm_passes_and_a_no_op_does_not::<Minmod, Rk2>();
        plm_passes_and_a_no_op_does_not::<Minmod, Rk3>();
        plm_passes_and_a_no_op_does_not::<VanLeer, Rk2>();
        plm_passes_and_a_no_op_does_not::<VanLeer, Rk3>();
        plm_passes_and_a_no_op_does_not::<Central, Rk2>();
        plm_passes_and_a_no_op_does_not::<Central, Rk3>();
    }

    /// Asserts that PLM with `L` and `I` passes every check of its properties, and that a no-op
    /// that counts its steps fails the checks of a wrong motion, at order 2.
    fn plm_passes_and_a_no_op_does_not<L: Slope, I: Stages>() {
        let properties = Properties {
            system: System::Advection,
            formal_order: 2,
            monotone: false,
            tvd: true,
            well_balanced: false,
            method: method_of::<L, I>(),
            boundaries: &[Boundary::Periodic],
        };
        let selected = checks(&properties);
        assert!(selected.contains(&Check::TotalVariation { method: properties.method }), "TVD");
        let report = check_advection::<Plm<L, I>>(&properties);
        assert_failed(&report, &[]);
        let no_op = check_advection::<Upwind<CountingNoOp>>(&properties);
        let method = properties.method;
        let expected = [
            Check::MovedCorrectly,
            Check::Order { formal_order: 2, method },
            Check::ErrorCeiling { formal_order: 2, method },
            Check::Periodic,
        ];
        assert_failed(&no_op, &expected);
    }

    // Goal: a wrong periodic wrap fails the periodic check (ADR-0007: each boundary type gets
    // its own reference). Method: zero-gradient ghosts, the plan's wrong wrap; the periodic
    // check alone fails on it, as itself. The scheme also breaks conservation, the order, the
    // error ceiling and translation invariance.
    #[test]
    fn a_wrong_wrap_scheme_fails_the_periodic_check() {
        assert_fails::<Upwind<ZeroGradientWrap>>(Check::Periodic);
        let expected = [
            Check::Conservation { method: M0_METHOD },
            ORDER_ONE,
            CEILING_ONE,
            Check::Periodic,
            Check::TranslationInvariance,
        ];
        assert_failed(&check_advection::<Upwind<ZeroGradientWrap>>(&m0_properties()), &expected);
    }

    // Goal: a wrong wrap that keeps the mass and errs by a cell fails a boundary check of its
    // own, translation invariance: one shared flux at x = 0 that reads the upwind cell one too
    // far. Method: translation invariance fails it, and so does the smooth profile's
    // error ceiling, by a factor of 1.55 to 1.57, which is not a boundary check. Today the
    // periodic check passes it (ratios 0.48, 0.31 and 0.21 of the initial distance); the test
    // allows a tighter periodic check to fail it too, and the total-variation check, since the
    // wrong wrap is not TVD, and every other check must pass.
    #[test]
    fn an_off_by_one_shared_flux_wrap_fails_translation_invariance() {
        assert_fails::<Upwind<OffByOneWrap>>(Check::TranslationInvariance);
        let report = check_advection::<Upwind<OffByOneWrap>>(&m0_properties());
        let failed = report.failed_checks();
        let ceiling = CEILING_ONE;
        for check in [ceiling, Check::TranslationInvariance] {
            assert!(failed.contains(&check), "the off-by-one wrap fails {check}:\n{report}");
        }
        let variation = Check::TotalVariation { method: M0_METHOD };
        let allowed = [ceiling, Check::Periodic, Check::TranslationInvariance, variation];
        for check in &failed {
            assert!(allowed.contains(check), "the off-by-one wrap passes {check}:\n{report}");
        }
    }

    // Goal: translation invariance compares the steps of its two runs, not only their averages,
    // so a scheme whose step count depends on where the data lies on the periodic grid fails it.
    // Method: upwind that counts one step more where its first average is above the one N/2 cells
    // on gives the moved run's averages bitwise, and fails translation invariance on the steps,
    // on the first run: the smooth data at N = 32, whose moved run counts one step more.
    #[test]
    fn a_step_count_that_depends_on_the_position_fails_translation_invariance() {
        let check = Check::TranslationInvariance;
        let failure = run_check::<Upwind<CountsByPosition>>(check, &cases())
            .expect_err("the moved run counts one step more");
        assert_eq!(failure.check, check, "it fails translation invariance itself: {failure}");
        let message = &failure.message;
        assert!(message.starts_with("smooth, N = 32, a = 1"), "on the first run: {message}");
        assert!(message.ends_with("19 steps against 18"), "the steps differ: {message}");
    }

    // Goal: declared periodic boundaries select the periodic checks, and properties without
    // them do not, so the checks follow from the claims. Method: compare the selected sets;
    // M0 has no other boundary type, so the set is asserted rather than a run.
    #[test]
    fn declaring_periodic_boundaries_selects_the_periodic_check() {
        let periodic = m0_properties();
        let none = Properties { boundaries: &[], ..periodic };
        let boundary = [Check::Periodic, Check::TranslationInvariance];
        assert_eq!(&*boundary_checks(&periodic), boundary, "periodic selects both");
        assert!(boundary_checks(&none).is_empty(), "no boundary type selects no check");
        let (with, without) = (checks(&periodic), checks(&none));
        for check in boundary {
            assert!(with.contains(&check), "periodic boundaries select {check}");
            assert!(!without.contains(&check), "no boundaries do not select {check}");
        }
        let exact = [Check::MovedCorrectly, ORDER_ONE, CEILING_ONE];
        for check in exact {
            assert!(without.contains(&check), "{check} is selected whatever the boundaries");
        }
    }

    // Goal: a formal order with no reference fails, rather than passing unchecked. Method: the
    // order check and the error ceiling for a claim of order 3, which has no reference.
    #[test]
    fn an_order_without_a_reference_fails() {
        let order = Check::Order { formal_order: 3, method: M0_METHOD };
        let ceiling = Check::ErrorCeiling { formal_order: 3, method: M0_METHOD };
        for check in [order, ceiling] {
            let failure = run_check::<Upwind<Sound>>(check, &cases()).expect_err("no reference");
            let line = failure.to_string();
            assert!(line.contains("formal order 3"), "the line names the order: {line}");
        }
    }

    /// Dyadic shifts, as a numerator over [`SHIFT_DENOMINATOR`]: zero, whole cells, fractions of
    /// a cell, both signs, and a whole period.
    const DYADIC_SHIFTS: [i128; 8] = [0, 16, -16, 40, -24, 11, -5, 64];

    /// The denominator of [`DYADIC_SHIFTS`]. With [`EXACT_CELLS`] it makes D = N · 64 = 512,
    /// lengths counted in units of 1/D, so that 15 D⁵ and every scaled antiderivative stay below
    /// 2⁵³.
    const SHIFT_DENOMINATOR: i128 = 64;

    /// The cell count of the rational exactness test.
    const EXACT_CELLS: u32 = 8;

    /// The cell count of the rotation test.
    const ROTATION_CELLS: u32 = 32;

    // Goal: the smooth profile's exact averages are its integral over each cell, computed
    // independently of the Taylor sum. Method: at dyadic shifts every input is exact, so the
    // averages follow in i128 rational arithmetic from the antiderivative of u₀; each must be
    // within EXACT_AVERAGE_ROUNDING · N · ε of it. The mass must also be 8/15, at shifts that
    // include ones that are not dyadic, ±0.3 and ±0.7.
    #[test]
    fn polynomial_cell_averages_match_the_integral() {
        let compared = compare_with_rationals(&[Shape::Smooth]);
        assert_eq!(compared, 2 * 8 * EXACT_CELLS, "every average was compared");
        let checked = compare_masses(&[(Shape::Smooth, 8.0 / 15.0)]);
        assert_eq!(checked, 3 * 7, "every mass was checked");
    }

    // Goal: a pulse's exact averages are its overlap with each cell, computed independently of
    // the overlap formula. Method: at dyadic shifts and pulse ends the overlaps follow in i128
    // arithmetic, for a pulse inside the period and one across x = 0.
    #[test]
    fn pulse_cell_averages_match_their_overlaps() {
        let pulses = [
            Shape::Pulse { start: 0.375, end: 0.531_25 },
            Shape::Pulse { start: -0.0625, end: 0.125 },
        ];
        let compared = compare_with_rationals(&pulses);
        assert_eq!(compared, 2 * 2 * 8 * EXACT_CELLS, "every average was compared");
    }

    // Goal: the exact averages of the checks' pulses keep the mass at the shifts the checks
    // use, which are not dyadic. Method: the mean of the averages must be the pulse width,
    // within EXACT_AVERAGE_ROUNDING · N · ε, at N = 32, 64 and 128.
    #[test]
    fn pulse_cell_averages_conserve_mass() {
        let pulses = [
            (Shape::Pulse { start: 0.3, end: 0.45 }, 0.45 - 0.3),
            (Shape::Pulse { start: -0.075, end: 0.075 }, 0.075 + 0.075),
        ];
        let checked = compare_masses(&pulses);
        assert_eq!(checked, 2 * 3 * 7, "every mass was checked");
    }

    /// Compares the exact averages of each of `shapes`, unmoved and rotated, at every shift of
    /// [`DYADIC_SHIFTS`], with the rational ones, and returns how many it compared.
    fn compare_with_rationals(shapes: &[Shape]) -> u32 {
        assert!(!shapes.is_empty(), "there must be shapes to compare");
        let cases = shapes.iter().flat_map(|&shape| {
            [0, 5].into_iter().flat_map(move |rotation| {
                DYADIC_SHIFTS.into_iter().map(move |numerator| (shape, rotation, numerator))
            })
        });
        let mut compared = 0_u32;
        for (shape, rotation, numerator) in cases {
            compared += compare_case_with_rationals(shape, rotation, numerator);
        }
        assert!(compared > 0, "at least one average was compared");
        compared
    }

    /// Checks that the mean of the exact averages of each shape is its mass, at N = 32, 64 and
    /// 128 and at the checks' shifts, and returns how many it checked.
    fn compare_masses(shapes: &[(Shape, f64)]) -> u32 {
        assert!(!shapes.is_empty(), "there must be shapes to check");
        let shifts = [0.0, 0.25, -0.25, 0.3, -0.3, 0.7, -0.7];
        let cases = [32_u32, 64, 128].into_iter().flat_map(|count| {
            shapes.iter().flat_map(move |&(shape, mass)| {
                shifts.into_iter().map(move |shift| (count, shape, mass, shift))
            })
        });
        let mut checked = 0_u32;
        for (count, shape, mass, shift) in cases {
            let tolerance = EXACT_AVERAGE_ROUNDING * f64::from(count) * f64::EPSILON;
            let profile = Profile { shape, rotation: 0 };
            let averages = exact_cell_averages(profile, CellCount::new(count), shift);
            let mean = sum_compensated(averages.iter().copied()) / f64::from(count);
            assert!(
                (mean - mass).abs() <= tolerance,
                "{shape:?} shifted {shift} on {count} cells has mass {mean}, not {mass}",
            );
            checked += 1;
        }
        checked
    }

    // Goal: moving a profile by whole cells, by a shift or by a rotation, only rotates its
    // averages, bitwise, which translation invariance, the second periodic-boundary check, needs
    // from the exact scheme. Method: compare the averages rotated by m cells, shifted by m/N, and
    // the unmoved averages read m cells back, bit for bit.
    #[test]
    fn a_whole_cell_move_rotates_the_averages_bitwise() {
        let cells = CellCount::new(ROTATION_CELLS);
        for shape in [Shape::Smooth, Shape::Pulse { start: 0.3, end: 0.45 }] {
            for (base_shift, moved) in [(0.3, 7_u32), (-0.3, 16), (0.0, 31)] {
                let unmoved =
                    exact_cell_averages(Profile { shape, rotation: 0 }, cells, base_shift);
                let rotated =
                    exact_cell_averages(Profile { shape, rotation: moved }, cells, base_shift);
                let whole = f64::from(moved) / f64::from(ROTATION_CELLS);
                let shifted = exact_cell_averages(Profile { shape, rotation: 0 }, cells, whole);
                let reference = exact_cell_averages(Profile { shape, rotation: 0 }, cells, 0.0);
                let by_rotation = translation_verdict(&unmoved, &rotated, moved);
                assert_eq!(by_rotation, Ok(()), "{shape:?} rotated by {moved} cells");
                let by_shift = translation_verdict(&reference, &shifted, moved);
                assert_eq!(by_shift, Ok(()), "{shape:?} shifted by {moved} cells");
            }
        }
    }

    // Goal: `Initial::rotated`, with which translation invariance moves a run's data, moves it
    // along +x as a profile's rotation does, bit for bit, so that the moved run starts from the
    // exact averages of the moved profile, the pulse across x = 0 included. Method: rotate the
    // initial averages of each setup by m = 5, 16 and 31 cells and compare them with those of
    // the profile rotated by m cells; m = 5 and 31 tell the two directions apart, N/2 = 16 not.
    #[test]
    fn rotating_the_initial_averages_moves_the_profile_along_plus_x() {
        let bits = |averages: &[f64]| -> Vec<u64> {
            averages.iter().map(|average| average.to_bits()).collect()
        };
        for setup in SETUPS {
            let unmoved = initial(Profile { shape: setup.shape, rotation: 0 }, ROTATION_CELLS);
            for rotation in [5_u32, 16, 31] {
                let moved = initial(Profile { shape: setup.shape, rotation }, ROTATION_CELLS);
                let rotated = unmoved.rotated(rotation);
                let label = setup.label;
                assert_ne!(bits(moved.averages()), bits(unmoved.averages()), "{label} moves");
                assert_eq!(
                    bits(rotated.averages()),
                    bits(moved.averages()),
                    "{label}: rotated by {rotation} cells along +x",
                );
            }
        }
    }

    /// Compares the exact averages of `shape`, rotated by `rotation` cells and shifted by
    /// `numerator` / [`SHIFT_DENOMINATOR`], with the rational ones, and returns how many.
    fn compare_case_with_rationals(shape: Shape, rotation: u32, numerator: i128) -> u32 {
        let tolerance = EXACT_AVERAGE_ROUNDING * f64::from(EXACT_CELLS) * f64::EPSILON;
        let shift = rational_to_f64(Ratio { numerator, denominator: SHIFT_DENOMINATOR });
        let averages =
            exact_cell_averages(Profile { shape, rotation }, CellCount::new(EXACT_CELLS), shift);
        let mut compared = 0_u32;
        for (cell, average) in (0_u32..).zip(averages.iter()) {
            let rational = rational_average(Profile { shape, rotation }, cell, numerator);
            let difference = (average - rational).abs();
            assert!(
                difference <= tolerance,
                "{shape:?} shifted {shift}, rotated {rotation}: cell {cell} is {average}, the \
                 rational average {rational}",
            );
            compared += 1;
        }
        compared
    }

    // Goal: the split of a shift into whole cells and a fraction is exact at its edges. Method:
    // whole numbers, values just below them, the bounds ±N, and −½ and −¾, where the fraction
    // is 1 + value.
    #[test]
    fn a_shift_splits_into_whole_cells_and_a_fraction() {
        let cases = [
            (0.0, 0, 0.0),
            (9.6, 9, 9.6 - 9.0),
            (-9.6, -10, -9.6 + 10.0),
            (32.0, 32, 0.0),
            (-32.0, -32, 0.0),
            (3.0_f64.next_down(), 2, 3.0_f64.next_down() - 2.0),
            (-0.5, -1, 0.5),
            (-0.75, -1, 0.25),
        ];
        for (value, whole, fraction) in cases {
            let (split_whole, split_fraction) = whole_and_fraction(value, 32);
            assert_eq!(split_whole, whole, "the whole part of {value}");
            assert_eq!(split_fraction.to_bits(), fraction.to_bits(), "the fraction of {value}");
        }
    }

    // Goal: the verdicts fail on what they must, whatever a scheme does: a formal order with no
    // reference, a single differing bit after a rotation, and NaN. Method: synthetic averages
    // and errors, each one step from passing data that is checked to pass.
    #[test]
    fn the_verdicts_fail_unsupported_orders_single_bits_and_nan() {
        let errors = [(32, 4.0e-3), (64, 2.0e-3), (128, 1.0e-3)];
        assert_eq!(order_verdict(&errors, 1, M0_METHOD), Ok(()), "halving errors pass order 1");
        assert!(order_verdict(&errors, 3, M0_METHOD).is_err(), "order 3 has no reference");
        assert_eq!(
            ceiling_verdict(&errors, Motion { speed: 1.0, time: 0.25 }, 1, M0_METHOD),
            Ok(()),
            "small errors pass"
        );
        assert!(
            ceiling_verdict(&errors, Motion { speed: 1.0, time: 0.25 }, 3, M0_METHOD).is_err(),
            "order 3 has no ceiling"
        );
        let nan_errors = [(32, 4.0e-3), (64, 2.0e-3), (128, f64::NAN)];
        assert!(order_verdict(&nan_errors, 1, M0_METHOD).is_err(), "a NaN error fails the order");
        assert!(
            ceiling_verdict(&nan_errors, Motion { speed: 1.0, time: 0.25 }, 1, M0_METHOD).is_err(),
            "and the ceiling"
        );

        let result = [0.0, 0.25, 1.0, 0.5];
        let moved = [1.0, 0.5, 0.0, 0.25];
        assert_eq!(translation_verdict(&result, &moved, 2), Ok(()), "a rotation by 2 passes");
        let off_by_one_bit = [1.0, 0.5_f64.next_up(), 0.0, 0.25];
        assert!(translation_verdict(&result, &off_by_one_bit, 2).is_err(), "one ulp fails");

        let initial = [1.0, 0.0, 0.0, 0.0];
        let exact = [0.0, 0.0, 1.0, 0.0];
        assert_eq!(moved_correctly_verdict(&initial, &exact, &exact, 0.5), Ok(()), "exact");
        let with_nan = [0.0, 0.0, f64::NAN, 0.0];
        assert!(moved_correctly_verdict(&initial, &with_nan, &exact, 0.5).is_err(), "NaN fails");
        assert!(moved_correctly_verdict(&initial, &initial, &exact, 0.5).is_err(), "no-op fails");
    }

    // Goal: moved correctly's absolute ceiling fails a result that its ratio passes, so the
    // ceiling is a check of its own (the plan: "below an absolute L1 ceiling"). Method: the
    // pulse on [0.3, 0.45), whose exact shift is 0.3, against the pulse moved by 0.24 only. Its
    // L1 distance 0.12 is within ½ of the initial distance 0.3, and 0.12² = 0.0144 is above
    // K |s| Δx = 3.3 · 0.3/128 ≈ 0.0077 at N = 128, but below 3.3 · 0.3/32 ≈ 0.031 at N = 32.
    #[test]
    fn the_moved_correctly_ceiling_fails_what_the_ratio_passes() {
        let shape = Shape::Pulse { start: 0.3, end: 0.45 };
        let averages = |cells: u32, shift: f64| {
            exact_cell_averages(Profile { shape, rotation: 0 }, CellCount::new(cells), shift)
        };
        let fine = moved_correctly_verdict(
            &averages(128, 0.0),
            &averages(128, 0.24),
            &averages(128, 0.3),
            0.3,
        );
        let message = fine.expect_err("a pulse moved 0.24 instead of 0.3 fails at N = 128");
        assert!(message.contains("whose square is above"), "it fails the ceiling: {message}");
        let coarse = moved_correctly_verdict(
            &averages(32, 0.0),
            &averages(32, 0.24),
            &averages(32, 0.3),
            0.3,
        );
        assert_eq!(coarse, Ok(()), "at N = 32 the same distance is within both bounds");
    }

    // Goal: a value in (−½, 0), whose fraction 1 + value need not be an `f64`, is refused
    // rather than split wrongly. Method: −10⁻²⁰, whose fraction would round to 1.
    #[test]
    #[should_panic(expected = "must not lie in (−½, 0)")]
    fn a_value_just_below_zero_is_refused() {
        let (whole, fraction) = whole_and_fraction(-1.0e-20, 32);
        assert_eq!(whole, -1, "unreachable: the split must be refused, got {fraction}");
    }

    /// The exact average of cell `cell` of `profile`, rotated by its rotation in cells and
    /// shifted by `numerator` / [`SHIFT_DENOMINATOR`], as the nearest `f64`.
    fn rational_average(profile: Profile, cell: u32, numerator: i128) -> f64 {
        let Profile { shape, rotation } = profile;
        // Lengths in units of 1/D, with D = N · SHIFT_DENOMINATOR; the cell's pre-image is
        // [i − m − s N, i + 1 − m − s N) in cells, here times SHIFT_DENOMINATOR.
        let cells = i128::from(EXACT_CELLS);
        let unit = cells * SHIFT_DENOMINATOR;
        let left =
            (i128::from(cell) - i128::from(rotation)) * SHIFT_DENOMINATOR - numerator * cells;
        let right = left + SHIFT_DENOMINATOR;
        match shape {
            Shape::Smooth => {
                // N (P(b) − P(a)), with 15 D⁵ P(y)/8 = Q(y D) as in `scaled_antiderivative`.
                let difference =
                    scaled_antiderivative(Ratio { numerator: right, denominator: unit })
                        - scaled_antiderivative(Ratio { numerator: left, denominator: unit });
                let scale = 15 * unit * unit * unit * unit * unit;
                rational_to_f64(Ratio { numerator: 8 * cells * difference, denominator: scale })
            }
            Shape::Pulse { start, end } => {
                let start_units = dyadic_units(start, unit);
                let end_units = dyadic_units(end, unit);
                let mut covered = 0_i128;
                for period in -2_i128..=2 {
                    let low = left.max(start_units + period * unit);
                    let high = right.min(end_units + period * unit);
                    covered += (high - low).max(0);
                }
                rational_to_f64(Ratio { numerator: covered, denominator: SHIFT_DENOMINATOR })
            }
        }
    }

    /// A ratio of two integers, its terms named at the call site.
    #[derive(Clone, Copy, Debug)]
    struct Ratio {
        /// The numerator.
        numerator: i128,
        /// The denominator, positive.
        denominator: i128,
    }

    /// Q(A) = 15 D⁵ P(A/D) / 8, with A = `argument.numerator` and D = `argument.denominator`,
    /// where P is the periodic antiderivative of u₀, P(y) = 8/15 for a whole period and
    /// U(y) = (8/15)(10 y³ − 15 y⁴ + 6 y⁵) within one.
    fn scaled_antiderivative(argument: Ratio) -> i128 {
        let Ratio { numerator: position, denominator: unit } = argument;
        assert!(unit > 0, "the unit must be positive");
        let periods = position.div_euclid(unit);
        let rest = position.rem_euclid(unit);
        let unit_squared = unit * unit;
        let rest_cubed = rest * rest * rest;
        let polynomial = 10 * rest_cubed * unit_squared - 15 * rest_cubed * rest * unit
            + 6 * rest_cubed * rest * rest;
        assert!(polynomial >= 0, "U is non-negative on a period");
        periods * unit_squared * unit_squared * unit + polynomial
    }

    // Goal: every shape that `assert_shape` must take passes: the smooth profile, a pulse of
    // exactly 8ε at the left end of the range, and one that fills the whole period.
    #[test]
    fn shapes_in_range_are_taken() {
        let narrowest = Shape::Pulse { start: -1.0, end: -1.0 + 8.0 * f64::EPSILON };
        for shape in [Shape::Smooth, narrowest, Shape::Pulse { start: 0.0, end: 1.0 }] {
            assert_shape(shape);
        }
    }

    // Goal: a pulse narrower than 8ε is refused, since a copy a period away could round its
    // ends together. Method: a pulse 4ε wide.
    #[test]
    #[should_panic(expected = "must be at least 8ε wide")]
    fn a_pulse_narrower_than_eight_epsilon_is_refused() {
        assert_shape(Shape::Pulse { start: 0.0, end: 4.0 * f64::EPSILON });
    }

    // Goal: a pulse that starts outside [−1, 1) is refused. Method: a pulse [1, 1.5), which
    // starts at the range's open end; the start is checked first.
    #[test]
    #[should_panic(expected = "the pulse must start in [−1, 1)")]
    fn a_pulse_that_starts_at_one_is_refused() {
        assert_shape(Shape::Pulse { start: 1.0, end: 1.5 });
    }

    // Goal: a pulse that ends where it starts is refused. Method: the empty pulse [0.5, 0.5).
    #[test]
    #[should_panic(expected = "the pulse must end after it starts")]
    fn an_empty_pulse_is_refused() {
        assert_shape(Shape::Pulse { start: 0.5, end: 0.5 });
    }

    // Goal: a pulse that ends after 1 is refused. Method: a pulse [0.5, 1.25), which fits in
    // one period and starts in range.
    #[test]
    #[should_panic(expected = "the pulse must end in (−1, 1]")]
    fn a_pulse_that_ends_after_one_is_refused() {
        assert_shape(Shape::Pulse { start: 0.5, end: 1.25 });
    }

    // Goal: a pulse wider than a period is refused. Method: a pulse [−0.5, 0.75), whose ends
    // are both in range.
    #[test]
    #[should_panic(expected = "the pulse must fit in one period")]
    fn a_pulse_wider_than_a_period_is_refused() {
        assert_shape(Shape::Pulse { start: -0.5, end: 0.75 });
    }

    // Goal: a run that fails inside an advection check comes back as that check's failure, a
    // `Failure` the caller reports, not a panic: each check that runs the scheme, those on
    // the smooth profile among them, fails as finite first on a scheme that produces NaN.
    #[test]
    fn a_failed_run_is_a_failure_of_each_advection_check() {
        let cases = cases();
        let advection = [
            Check::MovedCorrectly,
            ORDER_ONE,
            CEILING_ONE,
            Check::Periodic,
            Check::TranslationInvariance,
        ];
        for check in advection {
            let failure = run_check::<Upwind<ProducesNan>>(check, &cases).expect_err("NaN fails");
            assert_eq!(failure.check, Check::Finite, "{check} fails as finite: {failure}");
        }
    }

    /// `value` · `unit`, which must be a whole number: the dyadic ends of the test pulses. The
    /// ends lie in [−1, 1], so |`value` · `unit`| ≤ `unit`, which bounds the search.
    fn dyadic_units(value: f64, unit: i128) -> i128 {
        let scaled = value * rational_to_f64(Ratio { numerator: unit, denominator: 1 });
        let bound = u32::try_from(unit).expect("the unit fits in u32");
        let (whole, fraction) = whole_and_fraction(scaled, bound);
        assert_eq!(fraction.to_bits(), 0.0_f64.to_bits(), "{value} · {unit} must be whole");
        i128::from(whole)
    }

    /// `ratio` = `numerator` / `denominator` as an `f64`: exact conversions of both, which must be
    /// below 2⁵³ in magnitude, and one rounding of the quotient.
    fn rational_to_f64(ratio: Ratio) -> f64 {
        let Ratio { numerator, denominator } = ratio;
        assert!(denominator > 0, "the denominator must be positive");
        let limit = 1_i128 << 53;
        assert!(numerator.abs() < limit, "the numerator {numerator} must be below 2⁵³");
        assert!(denominator < limit, "the denominator {denominator} must be below 2⁵³");
        exact_f64(numerator) / exact_f64(denominator)
    }

    /// `value`, below 2⁵³ in magnitude, as an exact `f64`, from two 32-bit halves.
    fn exact_f64(value: i128) -> f64 {
        let half = 1_i128 << 32;
        let high = i32::try_from(value.div_euclid(half)).expect("below 2⁵³ in magnitude");
        let low = u32::try_from(value.rem_euclid(half)).expect("a remainder below 2³²");
        let converted = f64::from(high) * 4_294_967_296.0 + f64::from(low);
        assert!(converted.is_finite(), "{value} converts to a finite value");
        converted
    }
}

#[cfg(test)]
mod edge_tests;
