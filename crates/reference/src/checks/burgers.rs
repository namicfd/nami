//! The checks of Burgers' equation that read every step: the step rule, the wave-speed bound and
//! entropy decay (ADR-0007, the invariants tier).
//!
//! Burgers' signal speed is |u|, so the time step ν Δx / max |ū| and the true largest wave speed
//! change from step to step. These checks drive the scheme one step at a time
//! ([`Stepped::step`]) and judge each step by the state it starts from, which the check reads
//! before the step, never by what the scheme reports about it. As in `super::invariants`, each
//! bound that holds is the `if` branch, so a NaN fails.

use super::contracts::{Contract, STEP_LIMIT, Stepped, Stride};
use super::invariants::{overshoot_per_step, sum_compensated};
use super::{Case, Check, Failure, each_run};
use crate::contract::{BurgersProblem, BurgersScheme, Method, System};
use crate::thresholds::STEP_RULE_ROUNDING;

/// Drives a new scheme of `problem` one step at a time to the case's end time, and calls
/// `body` with each step and the averages after it, stopping at the first failure.
///
/// It stops early, without a failure, at a step that does not advance the time, which the step
/// rule fails, so that no check loops on a clock that stands still.
///
/// # Errors
///
/// A [`Check::Finite`] failure if a step leaves a value that is not finite, or `body`'s.
fn each_step<S, F>(
    case: &Case,
    problem: &BurgersProblem<'_>,
    check: Check,
    mut body: F,
) -> Result<f64, Failure>
where
    S: BurgersScheme,
    F: FnMut(Stride, &[f64], &str) -> Result<(), Failure>,
{
    let end_time = case.end_time();
    assert!(end_time > 0.0, "a run ends after time 0");
    let context = Stepped::<S>::describe(problem, case.label());
    let mut scheme = Stepped::<S>::start(problem);
    for _ in 0..STEP_LIMIT {
        if scheme.time() >= end_time {
            break;
        }
        let stride = scheme.step(end_time, check, &context)?;
        body(stride, scheme.averages(), &context)?;
        if stride.end <= stride.start {
            break;
        }
    }
    let reached = scheme.time();
    assert!(scheme.steps() <= STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
    Ok(reached)
}

/// Each step but the last is ν Δx / max |ū| of the state it starts from, τ = ν / (N max |ū|),
/// within 4ε (τ + t) from both sides, with t the time it ends at
/// (`crate::thresholds::STEP_RULE_ROUNDING`). The last ends exactly at the end time and is at
/// most τ + 4ε (τ + t) long. Every step advances the time and none passes the end, the scheme
/// counts each step it takes once, and the run reaches the end time.
///
/// The lower bound catches a step shorter than the rule, which would raise the step count, and
/// with it the margins that grow with the count; the upper bound a step longer than the CFL
/// limit of the configured ν. A scheme whose count differs from the steps the check drove fails
/// too, though the margins count the driven steps, since the count is part of the contract.
pub(super) fn step_rule<S: BurgersScheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the step rule runs at least one case");
    let check = Check::StepRule;
    each_run::<Stepped<S>, _>(cases, |case, problem| {
        let end_time = case.end_time();
        let reached = each_step::<S, _>(case, &problem, check, |stride, _, context| {
            stride_verdict(stride, end_time)
                .map_err(|message| Failure { check, message: format!("{context}: {message}") })
        })?;
        if reached.to_bits() == end_time.to_bits() {
            Ok(())
        } else {
            Err(Failure {
                check,
                message: format!(
                    "{}: the run stops at t = {reached}, not at the end time {end_time}",
                    Stepped::<S>::describe(&problem, case.label()),
                ),
            })
        }
    })
}

/// Whether one step keeps the step rule toward `end_time`, and if not, why, as a phrase for an
/// `ERROR` line.
fn stride_verdict(stride: Stride, end_time: f64) -> Result<(), String> {
    let Stride { full, start, end, steps, driven, .. } = stride;
    assert!(driven >= 1, "a step was driven");
    assert!(end_time > 0.0, "the run ends after time 0");
    if steps != driven {
        return Err(format!("the scheme counts {steps} steps after step {driven}"));
    }
    if !(start < end && end <= end_time) {
        return Err(format!("step {driven} goes from t = {start} to {end}, toward {end_time}"));
    }
    let length = end - start;
    let tolerance = STEP_RULE_ROUNDING * (full + end);
    let last = end.to_bits() == end_time.to_bits();
    let kept = if last {
        length <= full + tolerance
    } else {
        full.is_finite() && (length - full).abs() <= tolerance
    };
    if kept {
        Ok(())
    } else {
        let kind = if last { "the last step" } else { "step" };
        Err(format!(
            "{kind} {driven} is {length:e} long, where ν Δx / max |ū| = {full:e} \
             (within {tolerance:e}{})",
            if last { ", or shorter" } else { "" },
        ))
    }
}

/// In each step, the scheme's wave-speed bound is at least the largest |ū| of the state the step
/// starts from, which `reference` reads from the averages before the step.
pub(super) fn wave_speed_bound<S: BurgersScheme>(cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the wave-speed check runs at least one case");
    let check = Check::WaveSpeedBound;
    each_run::<Stepped<S>, _>(cases, |case, problem| {
        each_step::<S, _>(case, &problem, check, |stride, _, context| {
            let Stride { speed, bound, driven, .. } = stride;
            assert!(speed >= 0.0, "a largest magnitude is not negative");
            if bound >= speed {
                Ok(())
            } else {
                Err(Failure {
                    check,
                    message: format!(
                        "{context}: in step {driven} the wave-speed bound {bound:e} is below \
                         max |ū| = {speed:e} of the state it starts from",
                    ),
                })
            }
        })
        .map(|_reached| ())
    })
}

/// After every step n, the entropy Σ ūᵢ² exceeds the entropy before the step, and the initial
/// entropy, by no more than round-off. It is at most the former plus 4N K ε M², with M the
/// max |ū| of the state the step starts from, and at most Σ (ū⁰ᵢ)² + 2N K ε (max |ū⁰|)² (n + 1). K
/// is the overshoot constant of one step of `method` for Burgers
/// (`crate::thresholds::OVERSHOOT_CONSTANT_BURGERS`,
/// `crate::thresholds::OVERSHOOT_CONSTANT_BURGERS_PLM_STAGE`). The entropy of the plan,
/// Σ ½ ū² Δx, is this sum times ½ Δx, a power of two, so the comparisons are the same.
///
/// Both margins are derived from the overshoot's, as the total variation's is. A monotone scheme
/// in exact arithmetic is a map H with Σ H(ū)ᵢ² ≤ Σ ūᵢ²: it satisfies the cell entropy
/// inequality U(H(ū)ᵢ) ≤ U(ūᵢ) − λ (Gᵢ₊½ − Gᵢ₋½) for the convex entropy U(u) = u² (Crandall and
/// Majda, Math. Comp. 34, 1980), whose numerical entropy fluxes G cancel in the periodic sum,
/// and each H(ū)ᵢ lies in the range of ū, so |H(ū)ᵢ| ≤ M = max |ū|. The computed step is
/// H(ū) + e with |eᵢ| ≤ ρ = K ε M, the per-cell bound the overshoot constant counts, so
/// Σ (H(ū)ᵢ + eᵢ)² ≤ Σ H(ū)ᵢ² + 2N M ρ + N ρ² = Σ H(ū)ᵢ² + 2N K ε M² + N K² ε² M². Each margin
/// has one step more, 2N K ε M², for the comparison's own roundings: each square rounds once and
/// each compensated sum errs by (2u + O(N u²)) of its total, at most 3u N M² for each of the two
/// sums, and adding the margin rounds once more, u N M²: 7u N M² = 3.5 ε N M², at most
/// 2N K ε M² for K ≥ 1.75. What is left, (2K − 3.5) ε N M², covers the terms of order ε², in
/// units of ε N M² (`crate::thresholds`' tests):
///
/// - in one step, ρ², K² ε; the growth of max |ū| within the step, in the second sum's roundings,
///   3K ε; and the margin's two roundings and its addition's, 6K ε;
/// - over the run, whose steps add while M stays within M₀ (1 + n K ε) by the maximum principle:
///   2n² K² ε from M's growth in the steps' margins, n K² ε from ρ², 3n K ε from M's growth in the
///   last sum's roundings, and the margin's three roundings and its addition's, 4K (n + 1) ε, after
///   n steps, for every n up to `super::contracts::STEP_LIMIT`;
/// - in both, the compensated sums' own terms of order N u², O(N ε) in these units, far below the
///   spare at the N of any run.
///
/// The bound over the run alone would pass a late step that raises the entropy far above
/// round-off, where the steps before it lowered the entropy by more (`LateAntiDiffusive` in the
/// test-only `super::godunov`). The bound per step fails it. Where both fail, the failure names
/// the bound over the run.
pub(super) fn entropy_decay<S: BurgersScheme>(
    cases: &[Case],
    method: Method,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the entropy check runs at least one case");
    let check = Check::EntropyDecay { method };
    let constant = overshoot_per_step(System::Burgers, method);
    assert!(constant >= 1.75, "the extra step covers the comparison's 3.5ε N M² for K ≥ 1.75");
    each_run::<Stepped<S>, _>(cases, |case, problem| {
        let initial = problem.initial();
        let entropy_initial = entropy_of(initial.averages());
        let magnitude = initial.largest();
        // 2N K ε, exact: one step's growth in units of the square of its max |ū|.
        let unit = 2.0 * f64::from(problem.cells().value()) * constant * f64::EPSILON;
        let mut entropy_before = entropy_initial;
        each_step::<S, _>(case, &problem, check, |stride, averages, context| {
            let entropy = entropy_of(averages);
            let total = unit * magnitude * magnitude * (f64::from(stride.driven) + 1.0);
            let step = unit * stride.speed * stride.speed * 2.0;
            let within_total = entropy <= entropy_initial + total;
            let within_step = entropy <= entropy_before + step;
            let before = entropy_before;
            entropy_before = entropy;
            if within_total && within_step {
                return Ok(());
            }
            let exceeded = if within_total {
                format!(
                    "{before:e}, the entropy before the step, by more than {step:e}, \
                     4N {constant} ε (max |ū|)² with max |ū| = {} before it",
                    stride.speed,
                )
            } else {
                format!(
                    "the initial {entropy_initial:e} by more than {total:e}, \
                     2N {constant} ε (max |ū⁰|)² (steps + 1)",
                )
            };
            Err(Failure {
                check,
                message: format!(
                    "{context}: after step {} the entropy Σ ū² = {entropy:e} exceeds {exceeded} \
                     for {method}",
                    stride.driven,
                ),
            })
        })
        .map(|_reached| ())
    })
}

/// The entropy Σ ūᵢ² of a row of finite averages, with a compensated sum.
fn entropy_of(averages: &[f64]) -> f64 {
    assert!(!averages.is_empty(), "an entropy needs at least one average");
    let entropy = sum_compensated(averages.iter().map(|average| average * average));
    assert!(entropy >= 0.0, "a sum of squares is never negative, got {entropy}");
    entropy
}
