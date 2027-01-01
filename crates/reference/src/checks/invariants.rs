//! The invariant checks: finite first, conservation, step count, the maximum principle, the total
//! variation and the wave-speed bound (ADR-0007, the invariants tier).
//!
//! Each compares a run with bounds derived in `crate::thresholds`, written so that a NaN fails:
//! a bound that holds is the `if` branch, and anything else, NaN included, the `else`. Finite
//! first, conservation, the maximum principle and the total variation are written once over the
//! contract (`super::contracts`), with the margins of the system; the step count and the
//! wave-speed bound here are linear advection's, and those of the systems whose speed is their
//! state's are in `super::steps`.

use super::contracts::{Advected, Contract, Variable, named, rows};
use super::{Case, Check, Failure, Shared, describe, each_run, finished, read_back};
use crate::contract::{Boundary, InitialAverages, Method, Problem, Scheme, System};
use crate::thresholds::{
    CONSERVATION_CONSTANT, CONSERVATION_CONSTANT_BURGERS, CONSERVATION_CONSTANT_BURGERS_PLM_STAGE,
    CONSERVATION_CONSTANT_EULER, CONSERVATION_CONSTANT_EULER_PLM_STAGE,
    CONSERVATION_CONSTANT_PLM_STAGE, CONSERVATION_CONSTANT_SHALLOW_WATER,
    CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE, OVERSHOOT_CONSTANT, OVERSHOOT_CONSTANT_BURGERS,
    OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE, OVERSHOOT_CONSTANT_PLM_STAGE, STEP_COUNT_ROUNDING,
};

/// The times the total-variation check reads a run at: the end time and the equal fractions
/// of it before, 1/4, 2/4 and 3/4. At t = 1/4 and N ≥ 16 each fraction moves the smooth profile
/// by a whole number of cells, so its exact averages, which the exact scheme returns, are the
/// initial ones rotated and keep their total variation.
const VARIATION_STOPS: u32 = 4;

/// The conservation constant of one step of `method` for `system`: `C_mass` for donor cell
/// with forward Euler, and the PLM constant per stage times the stages per step.
pub(crate) fn conservation_per_step(system: System, method: Method) -> f64 {
    let (single, stage) = match system {
        System::Advection => (CONSERVATION_CONSTANT, CONSERVATION_CONSTANT_PLM_STAGE),
        System::Burgers => (CONSERVATION_CONSTANT_BURGERS, CONSERVATION_CONSTANT_BURGERS_PLM_STAGE),
        System::Euler => (CONSERVATION_CONSTANT_EULER, CONSERVATION_CONSTANT_EULER_PLM_STAGE),
        System::ShallowWater => {
            (CONSERVATION_CONSTANT_SHALLOW_WATER, CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE)
        }
    };
    let constant = match method {
        Method::DonorCellForwardEuler => single,
        Method::Plm { .. } => stage * f64::from(method.stages()),
    };
    assert!(constant >= single, "no method rounds less than one donor-cell step");
    assert!(constant.is_finite(), "the constant {constant} is finite");
    constant
}

/// The overshoot constant of one step of `method` for `system`: the margin of donor cell with
/// forward Euler, and the PLM constant per stage times the stages per step.
pub(super) fn overshoot_per_step(system: System, method: Method) -> f64 {
    let (single, stage) = match system {
        System::Advection => (OVERSHOOT_CONSTANT, OVERSHOOT_CONSTANT_PLM_STAGE),
        System::Burgers => (OVERSHOOT_CONSTANT_BURGERS, OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE),
        System::Euler | System::ShallowWater => {
            unreachable!("{system} has no maximum principle, so no overshoot margin")
        }
    };
    let constant = match method {
        Method::DonorCellForwardEuler => single,
        Method::Plm { .. } => stage * f64::from(method.stages()),
    };
    assert!(constant >= single, "no method rounds less than one donor-cell step");
    assert!(constant.is_finite(), "the constant {constant} is finite");
    constant
}

/// Every run reaches its end with nothing that the contract fails on the way, a value that is not
/// finite or, for a system that has them, a state that is not admissible
/// ([`Contract::advance_to`]).
///
/// `check` is the one that asks: finite first, before any other comparison, or admissible states.
pub(crate) fn reaches_the_end<C: Contract>(
    cases: &[Case<C::Initial>],
    check: Check,
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs at least one case");
    let asks = matches!(check, Check::Finite | Check::Admissible);
    assert!(asks, "{check} compares more than whether a run ends");
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let ended = finished::<C>(place, &problem, case, check)?;
        assert_eq!(ended.averages.len(), C::initial(&problem).values().len(), "cells kept");
        Ok(())
    })
}

/// The total M = Σ Ū Δx of each conserved variable changes by at most `C_mass` · ε · scale ·
/// steps, beside what flows in, with `C_mass` the constant of one step of `method` for the
/// system, and scale the system's: Σ |ū⁰| Δx for advection
/// (`crate::thresholds::CONSERVATION_CONSTANT`,
/// `crate::thresholds::CONSERVATION_CONSTANT_PLM_STAGE`), max |ū| over the run for Burgers
/// (`crate::thresholds::CONSERVATION_CONSTANT_BURGERS`,
/// `crate::thresholds::CONSERVATION_CONSTANT_BURGERS_PLM_STAGE`), and one of its own for each of
/// Euler's five (`crate::thresholds::CONSERVATION_CONSTANT_EULER`,
/// `crate::thresholds::CONSERVATION_CONSTANT_EULER_PLM_STAGE`) and of shallow water's four
/// (`crate::thresholds::CONSERVATION_CONSTANT_SHALLOW_WATER`,
/// `crate::thresholds::CONSERVATION_CONSTANT_SHALLOW_WATER_PLM_STAGE`).
///
/// Nothing flows in on a periodic run. On an Euler run with outflow boundaries the inflow by time
/// t is t (F(Ū₀) − F(`Ū_{N−1}`)) while both far states are as they started, F the physical flux:
/// the ghosts of a face copy the cell next to it, so its flux is that of a uniform state, which a
/// consistent scheme makes the physical one. So such a run is compared at the last step before
/// which no signal of the scheme can have reached a face ([`Contract::advance_accounted`]), and
/// not at its end: a captured shock or a rarefaction's foot is smeared over cells well ahead of
/// the exact wave. Shallow water's outflow runs over a flat bed are held alike.
///
/// A total whose inflow is unknown (`super::contracts::Total::inflow`) is held to nothing. Over all
/// the cases at least one total must be held, so that the check never passes on runs that it cannot
/// account for.
///
/// Every term carries the same factor Δx = 1/N, so the check compares the sums of the
/// averages, Σ Ū, with N times the bound, which is the same inequality with fewer roundings.
pub(crate) fn conservation<C: Contract>(
    cases: &[Case<C::Initial>],
    method: Method,
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the conservation check runs at least one case");
    let check = Check::Conservation { method };
    let constant = C::conservation_per_step(method);
    let mut totals_held = 0_u32;
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let context = C::describe(&problem, case.label());
        let stopped;
        let ended = match C::boundary(&problem) {
            // Nothing flows in, so the run is accounted for to its end.
            Boundary::Periodic => finished::<C>(place, &problem, case, check)?,
            Boundary::Outflow => {
                let mut scheme = C::start(&problem);
                let strides = scheme.advance_accounted(case.end_time(), check, &context)?;
                stopped = read_back(&scheme, strides, check, &context)?;
                &stopped
            }
        };
        let initial = C::initial(&problem).values();
        assert_eq!(ended.averages.len(), initial.len(), "a run keeps its cells");
        let starts = rows::<C>(initial);
        let ends = rows::<C>(&ended.averages);
        for (((variable, start), (_, end)), total) in starts.zip(ends).zip(&ended.totals) {
            let Some(inflow) = total.inflow else { continue };
            // #[gamma::skip(literal.int_increment, reason = "only whether it is 0 is read")]
            totals_held += 1;
            let allowed = constant * f64::EPSILON * total.scale * f64::from(ended.steps);
            let changed = Changed { variable, start, end };
            conserves::<C>(&changed, Inflow(inflow), allowed).map_err(|phrase| Failure {
                check,
                message: format!(
                    "{context}: {phrase} after {} steps, C_mass = {constant} for {method}",
                    ended.steps,
                ),
            })?;
        }
        Ok(())
    })?;
    assert!(totals_held > 0, "conservation needs a case whose totals it can account for");
    Ok(())
}

/// What flowed in through the ends of the axis, passed as its own type, so that a caller cannot
/// swap it with the margin beside it.
#[derive(Clone, Copy)]
struct Inflow(f64);

/// One variable's averages at the start and at the end of a run.
struct Changed<'run> {
    /// The variable.
    variable: &'static Variable,
    /// Its averages at the start.
    start: &'run [f64],
    /// Its averages at the end.
    end: &'run [f64],
}

/// Whether the total of `changed` changed by no more than `allowed` beside the inflow, and if
/// not, by how much, as a phrase for an `ERROR` line.
fn conserves<C: Contract>(
    changed: &Changed<'_>,
    Inflow(inflow): Inflow,
    allowed: f64,
) -> Result<(), String> {
    let Changed { variable, start, end } = *changed;
    let mass_start = sum_compensated(start.iter().copied());
    let mass_end = sum_compensated(end.iter().copied());
    let change = (mass_end - mass_start - inflow).abs();
    assert_eq!(start.len(), end.len(), "a run keeps its cells");
    assert!(allowed >= 0.0, "the conservation bound {allowed} is not negative");
    assert!(change.is_finite(), "the mass of finite averages changes by a finite amount");
    if change <= allowed {
        return Ok(());
    }
    let beside = if inflow.abs() > 0.0 { " − inflow" } else { "" };
    let phrase = format!(
        "N |M_end − M_0{beside}| = {change:e} exceeds N C_mass ε scale steps = {allowed:e}"
    );
    Err(named::<C>(variable, &phrase))
}

/// The scheme takes from ⌈Q (1 − 4ε)⌉ to ⌈Q (1 + 4ε)⌉ steps, with Q = t |a| / (ν Δx)
/// (`crate::thresholds::STEP_COUNT_ROUNDING`).
///
/// The lower bound catches a step long enough to lower the count at one of the case's
/// resolutions. The upper bound catches a step short enough to raise it, and a count above the
/// steps taken, such as one that counts stages, which would loosen the conservation and
/// overshoot bounds, both proportional to the count. A correct step is at most 4u shorter than
/// the exact one, so the same factor bounds its count from above: the plan fixes the step at
/// ν Δx / |a|, and only the last is shortened. Where Q is within 4ε Q of a whole number the
/// bounds are one step apart; elsewhere, as in every reference run, both are ⌈Q⌉.
///
/// The bounds count the rounding of one step, not the drift of a clock advanced by adding the
/// step n times, about n u / 2 relative. So they hold for a correct scheme when Q is a whole
/// number or further than that drift from one, as the reference runs' quotients are, at least
/// 1/9 from a whole number (`crate::thresholds::COURANT_NUMBER`).
///
/// Q is computed as t |a| N / ν: with |a| = 1 and N a power of two, its only rounding is the
/// division, within the three the threshold counts.
pub(super) fn step_count<S: Scheme>(cases: &[Case], shared: &mut Shared) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the step-count check runs at least one case");
    each_run::<Advected<S>, _>(cases, shared, |case, problem, place| {
        let ended = finished::<Advected<S>>(place, &problem, case, Check::StepCount)?;
        let cells = f64::from(problem.cells().value());
        // #[gamma::skip(arith.mul_to_div, reason = "every run has |a| = 1")]
        let distance = case.end_time() * problem.speed().abs();
        let quotient = distance * cells / problem.courant();
        let steps_least = (quotient * (1.0 - STEP_COUNT_ROUNDING)).ceil();
        let steps_most = (quotient * (1.0 + STEP_COUNT_ROUNDING)).ceil();
        assert!(steps_least >= 1.0, "a run to a positive time takes at least one step");
        assert!(steps_most - steps_least <= 1.0, "the bounds are at most one step apart");
        let steps = f64::from(ended.steps);
        if steps_least <= steps && steps <= steps_most {
            Ok(())
        } else {
            Err(Failure {
                check: Check::StepCount,
                message: format!(
                    "{}: {} steps to t = {}, outside the {steps_least} to {steps_most} that ν = {} \
                     gives",
                    describe(&problem, case.label()),
                    ended.steps,
                    case.end_time(),
                    problem.courant(),
                ),
            })
        }
    })
}

/// Every average stays within [min ū⁰ − η, max ū⁰ + η], η = K ε max |ū⁰| steps, with K the
/// overshoot constant of one step of `method` for the system
/// (`crate::thresholds::OVERSHOOT_CONSTANT`, `crate::thresholds::OVERSHOOT_CONSTANT_PLM_STAGE`,
/// `crate::thresholds::OVERSHOOT_CONSTANT_BURGERS`,
/// `crate::thresholds::OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE`).
pub(super) fn range_preserved<C: Contract>(
    cases: &[Case<C::Initial>],
    method: Method,
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the maximum principle runs at least one case");
    assert_eq!(C::VARIABLES.len(), 1, "the maximum principle is a property of scalar laws");
    let check = Check::MaximumPrinciple { method };
    let constant = overshoot_per_step(C::SYSTEM, method);
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let ended = finished::<C>(place, &problem, case, check)?;
        let range = Range::spanning(C::initial(&problem).values());
        let margin = constant * f64::EPSILON * range.magnitude * f64::from(ended.steps);
        assert!(margin >= 0.0, "the round-off margin {margin} is not negative");
        let (lower, upper) = (range.least - margin, range.greatest + margin);
        assert!(lower <= upper, "the widened range [{lower}, {upper}] is not empty");
        for (position, average) in ended.averages.iter().enumerate() {
            if lower <= *average && *average <= upper {
                continue;
            }
            return Err(Failure {
                check,
                message: format!(
                    "{}: the average {average:e} of cell {position} leaves [{lower:e}, {upper:e}], \
                     the initial range widened by {constant} ε max |ū⁰| steps for {method}",
                    C::describe(&problem, case.label()),
                ),
            });
        }
        Ok(())
    })
}

/// The total variation TV(ū) = Σ |ūᵢ₊₁ − ūᵢ|, the pair across the periodic wrap included, at
/// the end and at each of the [`VARIATION_STOPS`] fractions of the end time that the
/// check advances to, is at most TV(ū⁰) + 2N K ε max |ū⁰| (steps + 1), with K the overshoot
/// constant of one step of `method` for the system.
///
/// The margin is derived from the overshoot's. A TVD stage in exact arithmetic is a map T with
/// TV(T(ū)) ≤ TV(ū) (Harten 1983), and a convex combination of rows does not raise the larger
/// of their total variations, TV being a seminorm. The computed stage is T(ū) + e, with each
/// |eᵢ| within the per-cell bound that the overshoot constant counts
/// (`crate::thresholds::OVERSHOOT_CONSTANT`, `crate::thresholds::OVERSHOOT_CONSTANT_PLM_STAGE`,
/// and Burgers' `crate::thresholds::OVERSHOOT_CONSTANT_BURGERS`,
/// `crate::thresholds::OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE`), so
/// TV(T(ū) + e) ≤ TV(ū) + 2 Σ |eᵢ| ≤ TV(ū) + 2N max |eᵢ|, and the steps add. The one step
/// more covers the comparison's own roundings: each difference and the compensated sum err by
/// at most 3u TV, and TV ≤ 2N M, so each total errs by at most 6u N M and the two by
/// 12u N M = 6ε N M, at most 2N K ε M for K ≥ 6, which every overshoot constant is.
pub(super) fn variation_bounded<C: Contract>(
    cases: &[Case<C::Initial>],
    method: Method,
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the total-variation check runs at least one case");
    assert_eq!(C::VARIABLES.len(), 1, "the total variation falls only in scalar laws");
    let check = Check::TotalVariation { method };
    let constant = overshoot_per_step(C::SYSTEM, method);
    assert!(constant >= 6.0, "the extra step covers the comparison's 6ε N M for K ≥ 6");
    each_run::<C, _>(cases, shared, |case, problem, _| {
        let initial = C::initial(&problem).values();
        let variation_initial = variation_of(initial);
        let magnitude = Range::spanning(initial).magnitude;
        let cells = f64::from(C::initial(&problem).cells().value());
        let context = C::describe(&problem, case.label());
        let mut scheme = C::start(&problem);
        for stop in 1..=VARIATION_STOPS {
            let time = case.end_time() * f64::from(stop) / f64::from(VARIATION_STOPS);
            let _strides = scheme.advance_to(time, check, &context)?;
            let averages = scheme.averages();
            assert_eq!(averages.len(), initial.len(), "a run keeps its cells");
            let variation = variation_of(averages);
            let steps = f64::from(scheme.steps()) + 1.0;
            let margin = 2.0 * cells * constant * f64::EPSILON * magnitude * steps;
            if variation <= variation_initial + margin {
                continue;
            }
            return Err(Failure {
                check,
                message: format!(
                    "{context}: at t = {time} the total variation {variation:e} exceeds the \
                     initial {variation_initial:e} by more than {margin:e}, 2N {constant} ε \
                     max |ū⁰| (steps + 1) for {method}",
                ),
            });
        }
        Ok(())
    })
}

/// The total variation Σ |ūᵢ₊₁ − ūᵢ| of a periodic row of finite averages, the pair across the
/// wrap included, with a compensated sum.
pub(crate) fn variation_of(averages: &[f64]) -> f64 {
    assert!(!averages.is_empty(), "a total variation needs at least one average");
    let next = averages.iter().cycle().skip(1);
    let variation = sum_compensated(averages.iter().zip(next).map(|(left, right)| {
        assert!(left.is_finite(), "the average {left} is finite");
        assert!(right.is_finite(), "the average {right} is finite");
        (right - left).abs()
    }));
    assert!(variation >= 0.0, "a total variation is never negative, got {variation}");
    variation
}

/// The scheme's wave-speed bound is at least |a|, which `reference` knows from the problem it
/// set up, not from the scheme's system.
pub(super) fn wave_speed_bound<S: Scheme>(
    cases: &[Case],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the wave-speed check runs at least one case");
    each_run::<Advected<S>, _>(cases, shared, |case, problem: Problem<'_>, place| {
        let ended = finished::<Advected<S>>(place, &problem, case, Check::WaveSpeedBound)?;
        let speed_true = problem.speed().abs();
        assert!(speed_true > 0.0, "the problem's speed is not zero");
        if ended.wave_speed >= speed_true {
            Ok(())
        } else {
            Err(Failure {
                check: Check::WaveSpeedBound,
                message: format!(
                    "{}: the wave-speed bound {:e} is below the true speed |a| = {speed_true}",
                    describe(&problem, case.label()),
                    ended.wave_speed,
                ),
            })
        }
    })
}

/// The least and greatest of a set of averages, and the greatest magnitude.
struct Range {
    /// The least average.
    least: f64,
    /// The greatest average.
    greatest: f64,
    /// The greatest absolute value, max |ū|.
    magnitude: f64,
}

impl Range {
    /// The range of `averages`, which are finite and not empty.
    fn spanning(averages: &[f64]) -> Self {
        assert!(!averages.is_empty(), "a range needs at least one average");
        let mut range = Self { least: f64::INFINITY, greatest: f64::NEG_INFINITY, magnitude: 0.0 };
        for average in averages {
            assert!(average.is_finite(), "the initial averages are finite");
            // #[gamma::skip(relational.lt_to_le, reason = "a tie is between equal averages")]
            if *average < range.least {
                range.least = *average;
            }
            // #[gamma::skip(relational.gt_to_ge, reason = "a tie is between equal averages")]
            if *average > range.greatest {
                range.greatest = *average;
            }
            // #[gamma::skip(relational.gt_to_ge, reason = "a tie is between equal magnitudes")]
            if average.abs() > range.magnitude {
                range.magnitude = average.abs();
            }
        }
        assert!(range.least <= range.greatest, "the range is not empty");
        range
    }
}

/// The compensated sum of `values`, Kahan's algorithm as in Higham, *Accuracy and Stability of
/// Numerical Algorithms*, 2nd ed., Algorithm 4.2, whose error is at most
/// (2u + O(n u²)) Σ |xᵢ| (§4.3), the bound `crate::thresholds::CONSERVATION_CONSTANT` counts.
pub(crate) fn sum_compensated<I>(values: I) -> f64
where
    I: IntoIterator<Item = f64>,
{
    let mut sum = 0.0;
    let mut correction = 0.0;
    for value in values {
        assert!(value.is_finite(), "a compensated sum adds finite values");
        let adjusted = value - correction;
        let next = sum + adjusted;
        correction = (next - sum) - adjusted;
        sum = next;
    }
    assert!(sum.is_finite(), "the sum of finite averages is finite");
    sum
}

#[cfg(test)]
mod tests {
    use core::iter;

    use super::sum_compensated;

    // Goal: the compensated sum keeps what a plain sum loses, so conservation is measured to
    // the bound the threshold assumes. Method: 1 followed by ten values of ε/4, each lost in a
    // plain sum at 1; Kahan's sum keeps their total 10 ε/4 to within one rounding.
    #[test]
    fn the_compensated_sum_keeps_small_terms() {
        let small = f64::EPSILON / 4.0;
        let values = iter::once(1.0).chain(iter::repeat_n(small, 10));
        let sum = sum_compensated(values);
        let excess = sum - 1.0;
        assert!(excess >= 2.0 * f64::EPSILON, "the small terms are kept, excess {excess:e}");
        assert!(excess <= 3.0 * f64::EPSILON, "and not overcounted, excess {excess:e}");
    }
}

#[cfg(test)]
mod edge_tests;
