//! The checks that read every step of a run, for the systems whose speed is their state's: the
//! step rule and the wave-speed bound (ADR-0007, the invariants tier).
//!
//! The signal speed of Burgers' equation is |u| and that of the Euler and of the shallow water
//! equations |u| + c, each with its own c, so the time step ν Δx / s, with s the largest over the
//! cells, and the true largest wave speed change from step to step. These checks judge the steps of
//! a run that is driven one step at a time
//! ([`Stepwise::step`]): the report's shared run if a check has finished it (`super::Shared`), else
//! one of their own. They judge each step by the state it starts from, which the driver reads
//! before the step, never by what the scheme reports about it. They are written once, over
//! [`Stepwise`]. As in `super::invariants`, each bound that holds is the `if` branch, so a NaN
//! fails.

use super::contracts::Contract;
use super::{Case, Check, Failure, Run, Shared, each_run};
use crate::thresholds::STEP_RULE_ROUNDING;

/// The most steps a run may take: far above the steps of any reference run, such as the
/// ⌈t N max |ū⁰| / ν⌉ = 214 of Burgers' equation at t = 1/4, N = 128, max |ū⁰| = 2 and ν = 3/10
/// (`crate::thresholds::BURGERS_COURANT_NUMBER`) while max |ū| does not grow.
pub(crate) const STEP_LIMIT: u32 = 1 << 20;

/// One step that a check drove a scheme through, as the checks read it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stride {
    /// The largest signal speed s of the averages the step started from: the true largest wave
    /// speed, max |ū| for Burgers and max(|ū| + c) for Euler and shallow water.
    pub(crate) speed: f64,
    /// How far below `speed` a correct scheme's own value of it may lie by round-off: 0 for
    /// Burgers, whose maximum is exact.
    pub(crate) speed_slack: f64,
    /// The full step that the reference computes for that state, ν / (N s) = ν Δx / s, infinite
    /// for a Burgers state at rest.
    pub(crate) full: f64,
    /// How far a correct scheme's step may lie from `full` because its speed differs from `speed`
    /// by round-off, beside the roundings of the step itself: 0 for Burgers.
    pub(crate) full_slack: f64,
    /// The scheme's time before the step.
    pub(crate) start: f64,
    /// The scheme's time after it.
    pub(crate) end: f64,
    /// The wave-speed bound the scheme reports for the step.
    pub(crate) bound: f64,
    /// The steps the scheme reports after it.
    pub(crate) steps: u32,
    /// The steps the check has driven, this one included.
    pub(crate) driven: u32,
}

/// A contract whose scheme the check drives one step at a time. Its [`Contract::steps`] are the
/// steps driven, which the step rule holds the scheme's own count to.
pub(crate) trait Stepwise: Contract {
    /// The largest signal speed of a state in an `ERROR` line.
    const SPEED: &'static str;

    /// Drives one step toward `time`, later than the scheme's time, and reads it back.
    ///
    /// # Errors
    ///
    /// A [`Check::Finite`] failure, naming `check` and the run `context`, if an average, the time
    /// or the wave-speed bound after the step is not finite; for Euler and shallow water, a
    /// [`Check::Admissible`] one if a cell is not admissible.
    fn step(&mut self, time: f64, check: Check, context: &str) -> Result<Stride, Failure>;

    /// The scheme's time, finite: [`Stepwise::step`] fails a time that is not.
    fn time(&self) -> f64;
}

/// Where a check drives a scheme to, and what a failure on the way names.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Course<'run> {
    /// The time the steps go toward.
    pub(crate) time: f64,
    /// The most steps the scheme may have taken when the drive ends.
    pub(crate) steps_most: u32,
    /// The check that drives.
    pub(crate) check: Check,
    /// The run in an `ERROR` line.
    pub(crate) context: &'run str,
}

/// Drives `scheme` one step at a time along `course`, calling `body` with the scheme after each
/// step, and stops at the first failure.
///
/// A scheme already past the time is left there. The drive ends early, without a failure, at a
/// step that does not advance the time, which would never reach the end, and at the course's most
/// steps: the step rule fails both, except where the course sets fewer steps than [`STEP_LIMIT`].
///
/// # Errors
///
/// The failure of [`Stepwise::step`], or `body`'s.
pub(super) fn drive<C, F>(scheme: &mut C, course: Course<'_>, mut body: F) -> Result<(), Failure>
where
    C: Stepwise,
    F: FnMut(Stride, &C) -> Result<(), Failure>,
{
    let Course { time, steps_most, check, context } = course;
    assert!(time.is_finite(), "a run advances to a finite time");
    assert!(!context.is_empty(), "a failure names its run");
    assert!(steps_most <= STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
    // #[gamma::skip(expr.increment, range.exclusive_to_inclusive, reason = "steps_most ends it")]
    let turns = 0..STEP_LIMIT;
    for _ in turns {
        if scheme.time() >= time || scheme.steps() >= steps_most {
            // #[gamma::skip(loop.break_to_continue, reason = "the rest of the loop does nothing")]
            break;
        }
        let stride = scheme.step(time, check, context)?;
        body(stride, scheme)?;
        if stride.end <= stride.start {
            break;
        }
    }
    Ok(())
}

/// Drives `scheme` along `course` ([`drive`]), and returns the steps in order.
///
/// # Errors
///
/// The failure of [`Stepwise::step`].
pub(crate) fn drive_through<C: Stepwise>(
    scheme: &mut C,
    course: Course<'_>,
) -> Result<Box<[Stride]>, Failure> {
    let mut strides = Vec::new();
    drive(scheme, course, |stride, _| {
        strides.push(stride);
        Ok(())
    })?;
    assert!(strides.iter().all(|stride| stride.driven >= 1), "each step was driven");
    // #[gamma::skip(relational.lt_to_le, reason = "a scheme counts each step it drives")]
    let ordered = strides.is_sorted_by(|before, after| before.driven < after.driven);
    assert!(ordered, "the steps are in the order driven");
    Ok(strides.into())
}

/// Drives a new scheme of `problem` one step at a time to the case's end time, and calls `body`
/// with each step, the averages after it and the run's name, stopping at the first failure.
/// Returns the time reached, as [`drive`] leaves it.
///
/// # Errors
///
/// The failure of [`Stepwise::step`], or `body`'s.
pub(crate) fn each_step<C, F>(
    case: &Case<C::Initial>,
    problem: &C::Problem<'_>,
    check: Check,
    mut body: F,
) -> Result<f64, Failure>
where
    C: Stepwise,
    F: FnMut(Stride, &[f64], &str) -> Result<(), Failure>,
{
    let time = case.end_time();
    assert!(time > 0.0, "a run ends after time 0");
    let context = C::describe(problem, case.label());
    let mut scheme = C::start(problem);
    let course = Course { time, steps_most: STEP_LIMIT, check, context: &context };
    drive(&mut scheme, course, |stride, after| body(stride, after.averages(), &context))?;
    let reached = scheme.time();
    assert!(scheme.steps() <= STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
    Ok(reached)
}

/// Judges each step of the run of `problem` to the case's end time with the verdict of `check`, the
/// step rule or the wave-speed bound, stopping at the first failure, and returns the time reached.
/// The steps are those of the run in `place`, if the report's checks have finished it.
///
/// Otherwise this drives a run of its own, and judges each step before it takes the next, so that
/// a step that breaks its rule fails as that and not as the state that it leads to.
///
/// # Errors
///
/// The failure of [`Stepwise::step`], or of `check` with the verdict's phrase.
fn judge_strides<C: Stepwise>(
    case: &Case<C::Initial>,
    problem: &C::Problem<'_>,
    check: Check,
    place: Option<&Run>,
) -> Result<f64, Failure> {
    assert!(case.end_time() > 0.0, "a run ends after time 0");
    let judge = |stride: Stride, context: &str| {
        let verdict = if check == Check::StepRule {
            stride_verdict(stride, case.end_time(), C::SPEED)
        } else {
            assert_eq!(check, Check::WaveSpeedBound, "the other check that judges the steps");
            bound_verdict(stride, C::SPEED)
        };
        verdict.map_err(|message| Failure { check, message: format!("{context}: {message}") })
    };
    let Some(ended) = place else {
        return each_step::<C, _>(case, problem, check, |stride, _, context| {
            judge(stride, context)
        });
    };
    let context = C::describe(problem, case.label());
    assert!(!context.is_empty(), "a failure names its run");
    for stride in &ended.strides {
        judge(*stride, &context)?;
    }
    let last = ended.strides.last().expect("a run to a time after 0 takes a step");
    assert!(last.end.is_finite(), "a finished run ends at a finite time");
    Ok(last.end)
}

/// Each step but the last is ν Δx / s of the state it starts from, τ = ν / (N s), with s its
/// largest signal speed, within 4ε (τ + t) from both sides, with t the time it ends at
/// (`crate::thresholds::STEP_RULE_ROUNDING`), and for Euler and shallow water the round-off of s
/// beside it ([`Stride::full_slack`]). The last ends exactly at the end time and is at most as much
/// longer than τ. Every step advances the time and none passes the end, the scheme counts each step
/// it takes once, and the run reaches the end time.
///
/// The lower bound catches a step shorter than the rule, which would raise the step count, and
/// with it the margins that grow with the count; the upper bound a step longer than the CFL
/// limit of the configured ν. A scheme whose count differs from the steps the check drove fails
/// too, though the margins count the driven steps, since the count is part of the contract.
pub(crate) fn step_rule<C: Stepwise>(
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the step rule runs at least one case");
    let check = Check::StepRule;
    each_run::<C, _>(cases, shared, |case, problem, place| {
        let end_time = case.end_time();
        let reached = judge_strides::<C>(case, &problem, check, place.as_ref())?;
        assert!(reached.is_finite(), "each step ends at a finite time");
        if reached.to_bits() == end_time.to_bits() {
            Ok(())
        } else {
            Err(Failure {
                check,
                message: format!(
                    "{}: the run stops at t = {reached}, not at the end time {end_time}",
                    C::describe(&problem, case.label()),
                ),
            })
        }
    })
}

/// Whether one step keeps the step rule toward `end_time`, and if not, why, as a phrase for an
/// `ERROR` line that names the largest signal speed `speed`.
fn stride_verdict(stride: Stride, end_time: f64, speed: &str) -> Result<(), String> {
    let Stride { speed: largest, full, full_slack, start, end, steps, driven, .. } = stride;
    assert!(largest >= 0.0, "a largest speed is not negative");
    assert!(driven >= 1, "a step was driven");
    assert!(end_time > 0.0, "the run ends after time 0");
    assert!(full_slack >= 0.0, "round-off has a size");
    assert!(driven <= STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
    if steps != driven {
        return Err(format!("the scheme counts {steps} steps after step {driven}"));
    }
    if !(start < end && end <= end_time) {
        return Err(format!("step {driven} goes from t = {start} to {end}, toward {end_time}"));
    }
    let length = end - start;
    let tolerance = STEP_RULE_ROUNDING * (full + end) + full_slack;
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
            "{kind} {driven} is {length:e} long, where ν Δx / {speed} = {full:e} \
             (within {tolerance:e}{})",
            if last { ", or shorter" } else { "" },
        ))
    }
}

/// In each step, the scheme's wave-speed bound is at least the largest signal speed of the state
/// the step starts from, which `reference` reads from the averages before the step: exactly for
/// Burgers, and up to the round-off of that speed for Euler and shallow water
/// ([`Stride::speed_slack`]).
pub(crate) fn wave_speed_bound<C: Stepwise>(
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "the wave-speed check runs at least one case");
    let check = Check::WaveSpeedBound;
    each_run::<C, _>(cases, shared, |case, problem, place| {
        judge_strides::<C>(case, &problem, check, place.as_ref()).map(|_reached| ())
    })
}

/// Whether the wave-speed bound of one step is at least the largest signal speed of the state it
/// starts from, up to round-off, and if not, why, as a phrase for an `ERROR` line that names that
/// speed `name`.
fn bound_verdict(stride: Stride, name: &str) -> Result<(), String> {
    let Stride { speed, speed_slack, bound, driven, .. } = stride;
    assert!(speed >= 0.0, "a largest speed is not negative");
    assert!(speed_slack >= 0.0, "round-off has a size");
    assert!(driven >= 1, "a step was driven");
    assert!(driven <= STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
    if bound >= speed - speed_slack {
        Ok(())
    } else {
        Err(format!(
            "in step {driven} the wave-speed bound {bound:e} is below {name} = {speed:e} of the \
             state it starts from",
        ))
    }
}

#[cfg(test)]
mod edge_tests;
