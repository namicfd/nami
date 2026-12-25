//! The check that only Burgers' equation has: entropy decay (ADR-0007, the invariants tier).
//!
//! It reads every step, as the step rule and the wave-speed bound do (`super::steps`), and judges
//! each by the state it starts from. As in `super::invariants`, the bound that holds is the `if`
//! branch, so a NaN fails.

use super::contracts::Stepped;
use super::invariants::{overshoot_per_step, sum_compensated};
use super::steps::each_step;
use super::{Case, Check, Failure, Shared, each_run};
use crate::contract::{BurgersScheme, Method, System};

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
///   n steps, for every n up to `super::steps::STEP_LIMIT`;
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
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the entropy check runs at least one case");
    let check = Check::EntropyDecay { method };
    let constant = overshoot_per_step(System::Burgers, method);
    assert!(constant >= 1.75, "the extra step covers the comparison's 3.5ε N M² for K ≥ 1.75");
    each_run::<Stepped<S>, _>(cases, shared, |case, problem, _| {
        let initial = problem.initial();
        let entropy_initial = entropy_of(initial.averages());
        let magnitude = initial.largest();
        // 2N K ε, exact: one step's growth in units of the square of its max |ū|.
        let unit = 2.0 * f64::from(problem.cells().value()) * constant * f64::EPSILON;
        let mut entropy_before = entropy_initial;
        each_step::<Stepped<S>, _>(case, &problem, check, |stride, averages, context| {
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

#[cfg(test)]
mod tests;
