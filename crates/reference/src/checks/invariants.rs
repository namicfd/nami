//! The invariant checks: finite first, conservation, step count, the maximum principle and the
//! wave-speed bound (ADR-0007, the invariants tier).
//!
//! Each compares a run with bounds derived in `crate::thresholds`, written so that a NaN fails:
//! a bound that holds is the `if` branch, and anything else, NaN included, the `else`.

use super::{Case, Check, Failure, Run, describe, each_run, run};
use crate::contract::{Problem, Scheme};
use crate::thresholds::{CONSERVATION_CONSTANT, OVERSHOOT_CONSTANT, STEP_COUNT_ROUNDING};

/// Every run's averages and wave-speed bound are finite, before any other comparison.
pub(super) fn finite<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the finite check runs at least one case");
    each_run(cases, |case, problem| {
        let finished: Run = run::<S>(&problem, case.end_time(), Check::Finite, case.label())?;
        assert_eq!(finished.averages.len(), problem.initial().averages().len(), "cells kept");
        Ok(())
    })
}

/// The mass M = Σ ū Δx changes by at most `C_mass` · ε · scale · steps, with
/// scale = Σ |ū⁰| Δx (`crate::thresholds::CONSERVATION_CONSTANT`).
///
/// Every term carries the same factor Δx = 1/N, so the check compares the sums of the
/// averages, Σ ū, with N times the bound, which is the same inequality with fewer roundings.
pub(super) fn conservation<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the conservation check runs at least one case");
    each_run(cases, |case, problem| {
        let finished = run::<S>(&problem, case.end_time(), Check::Conservation, case.label())?;
        let initial = problem.initial().averages();
        let mass_start = sum_compensated(initial.iter().copied());
        let mass_end = sum_compensated(finished.averages.iter().copied());
        let scale = sum_compensated(initial.iter().map(|average| average.abs()));
        let change = (mass_end - mass_start).abs();
        let allowed = CONSERVATION_CONSTANT * f64::EPSILON * scale * f64::from(finished.steps);
        assert!(allowed >= 0.0, "the conservation bound {allowed} is not negative");
        assert!(change.is_finite(), "the mass of finite averages changes by a finite amount");
        if change <= allowed {
            Ok(())
        } else {
            Err(Failure {
                check: Check::Conservation,
                message: format!(
                    "{}: N |M_end − M_0| = {change:e} exceeds N C_mass ε scale steps = \
                     {allowed:e} after {} steps",
                    describe(&problem, case.label()),
                    finished.steps,
                ),
            })
        }
    })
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
pub(super) fn step_count<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the step-count check runs at least one case");
    each_run(cases, |case, problem| {
        let finished = run::<S>(&problem, case.end_time(), Check::StepCount, case.label())?;
        let cells = f64::from(problem.cells().value());
        let quotient = case.end_time() * problem.speed().abs() * cells / problem.courant();
        let steps_least = (quotient * (1.0 - STEP_COUNT_ROUNDING)).ceil();
        let steps_most = (quotient * (1.0 + STEP_COUNT_ROUNDING)).ceil();
        assert!(steps_least >= 1.0, "a run to a positive time takes at least one step");
        assert!(steps_most - steps_least <= 1.0, "the bounds are at most one step apart");
        let steps = f64::from(finished.steps);
        if steps_least <= steps && steps <= steps_most {
            Ok(())
        } else {
            Err(Failure {
                check: Check::StepCount,
                message: format!(
                    "{}: {} steps to t = {}, outside the {steps_least} to {steps_most} that ν = {} \
                     gives",
                    describe(&problem, case.label()),
                    finished.steps,
                    case.end_time(),
                    problem.courant(),
                ),
            })
        }
    })
}

/// Every average stays within [min ū⁰ − η, max ū⁰ + η], η = 6 ε max |ū⁰| steps
/// (`crate::thresholds::OVERSHOOT_CONSTANT`).
pub(super) fn range_preserved<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the maximum principle runs at least one case");
    each_run(cases, |case, problem| {
        let finished = run::<S>(&problem, case.end_time(), Check::MaximumPrinciple, case.label())?;
        let range = Range::spanning(problem.initial().averages());
        let margin =
            OVERSHOOT_CONSTANT * f64::EPSILON * range.magnitude * f64::from(finished.steps);
        assert!(margin >= 0.0, "the round-off margin {margin} is not negative");
        let (lower, upper) = (range.least - margin, range.greatest + margin);
        assert!(lower <= upper, "the widened range [{lower}, {upper}] is not empty");
        for (position, average) in finished.averages.iter().enumerate() {
            if lower <= *average && *average <= upper {
                continue;
            }
            return Err(Failure {
                check: Check::MaximumPrinciple,
                message: format!(
                    "{}: the average {average:e} of cell {position} leaves [{lower:e}, {upper:e}], \
                     the initial range widened by 6 ε max |ū⁰| steps",
                    describe(&problem, case.label()),
                ),
            });
        }
        Ok(())
    })
}

/// The scheme's wave-speed bound is at least |a|, which `reference` knows from the problem it
/// set up, not from the scheme's system.
pub(super) fn wave_speed_bound<S: Scheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the wave-speed check runs at least one case");
    each_run(cases, |case, problem: Problem<'_>| {
        let finished = run::<S>(&problem, case.end_time(), Check::WaveSpeedBound, case.label())?;
        let speed_true = problem.speed().abs();
        assert!(speed_true > 0.0, "the problem's speed is not zero");
        if finished.wave_speed >= speed_true {
            Ok(())
        } else {
            Err(Failure {
                check: Check::WaveSpeedBound,
                message: format!(
                    "{}: the wave-speed bound {:e} is below the true speed |a| = {speed_true}",
                    describe(&problem, case.label()),
                    finished.wave_speed,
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
            if *average < range.least {
                range.least = *average;
            }
            if *average > range.greatest {
                range.greatest = *average;
            }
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
