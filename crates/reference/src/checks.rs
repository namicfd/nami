//! The generic checks that the declared properties select (ADR-0042, point 1).
//!
//! A combination's [`Properties`] select its checks ([`select`]); the implementer does not pick
//! them. Each check runs a [`Scheme`] on every [`Case`] it is given, with both signs of the speed
//! ([`SPEEDS`]) and at every resolution of the case, and fails with one `ERROR` line (ADR-0007,
//! Rules for writing references). A correct scheme of a 1D conservation law passes the generic
//! checks that its properties select ([`select`]), and they show whether a given scheme does;
//! what they compare with is the scheme's own runs and the problem's data (the step count's
//! bounds, |a|, the initial averages), never an exact solution:
//!
//! - **finite first:** every value a run produces is finite, so that no comparison passes on a NaN
//!   (`invariants`);
//! - **conservation,** **step count,** **maximum principle** and **wave-speed bound**: the
//!   invariants tier of ADR-0007 (`invariants`);
//! - **determinism,** **mirror symmetry** and **rotation:** the symmetry and determinism tier, all
//!   bitwise (`symmetry`).
//!
//! The checks that compare with an exact solution, and the boundary checks, come with the
//! system's references (`docs/exec-plans/active/m0-advection/plan.md`, `m0-reference-advection`).
//! The self-tests below prove each check on a bad scheme that fails it (`schemes`), and on upwind,
//! which passes every check. The shift scheme, upwind at ν = 1, passes every check but the step
//! count, whose limit it breaks by stepping at ν = 1.

mod invariants;
#[cfg(test)]
pub(crate) mod schemes;
mod symmetry;

use core::fmt;

use crate::contract::{Axis, Courant, Initial, Problem, Properties, Scheme};
use crate::thresholds::COURANT_NUMBER;

/// The speeds of every run: |a| = 1, both signs, as the thresholds assume (`crate::thresholds`).
pub const SPEEDS: [f64; 2] = [1.0, -1.0];

/// The coarsest resolution a check may run at (the plan's run conditions).
pub const CELLS_COARSEST: u32 = 32;

/// A check that properties can select.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Check {
    /// Every cell average and the wave-speed bound of every run are finite.
    Finite,
    /// The total mass Σ ū Δx changes by no more than the round-off of the steps taken.
    Conservation,
    /// The scheme takes the steps of length ν Δx / |a| that reach the end time: not fewer, and
    /// up to round-off not more.
    StepCount,
    /// Two runs of the same problem agree bitwise.
    Determinism,
    /// The problem reflected about x = ½, with the speed reversed, gives the reflected averages,
    /// bitwise.
    MirrorSymmetry,
    /// The problem along x, y and z gives the same averages, bitwise.
    Rotation,
    /// No average leaves the range of the initial data by more than round-off.
    MaximumPrinciple,
    /// The scheme's wave-speed bound is at least the true largest wave speed |a|.
    WaveSpeedBound,
}

impl Check {
    /// Every generic check, in the order a report lists them.
    pub const GENERIC: [Self; 8] = [
        Self::Finite,
        Self::Conservation,
        Self::StepCount,
        Self::Determinism,
        Self::MirrorSymmetry,
        Self::Rotation,
        Self::MaximumPrinciple,
        Self::WaveSpeedBound,
    ];

    /// The name of the check in an `ERROR` line.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::Finite => "finite-first",
            Self::Conservation => "conservation",
            Self::StepCount => "step-count",
            Self::Determinism => "determinism",
            Self::MirrorSymmetry => "mirror-symmetry",
            Self::Rotation => "rotation",
            Self::MaximumPrinciple => "maximum-principle",
            Self::WaveSpeedBound => "wave-speed-bound",
        };
        assert!(
            name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "a check's name is one greppable kebab-case word: {name}",
        );
        name
    }
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A failed check: which check, and what it saw. Its `Display` is the one `ERROR` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The check that failed. A non-finite value fails [`Check::Finite`] whichever check ran.
    pub check: Check,
    /// The run and the values that failed it, on one line.
    pub message: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ERROR {}: {}", self.check, self.message)
    }
}

/// The initial data of one profile at every resolution, and the time each run ends at.
#[derive(Clone, Debug)]
pub struct Case {
    /// The profile's name in an `ERROR` line, such as `pulse`.
    label: &'static str,
    /// The end time t of every run, positive.
    end_time: f64,
    /// The initial averages at each resolution, at least two, none coarser than
    /// [`CELLS_COARSEST`], finer ones later.
    initials: Box<[Initial]>,
}

impl Case {
    /// A case, asserting the run conditions: at least two resolutions, none coarser than
    /// [`CELLS_COARSEST`], each a power of two (as `crate::thresholds::COURANT_NUMBER` and
    /// `crate::thresholds::STEP_COUNT_ROUNDING` assume), in increasing order, and a positive end
    /// time.
    #[must_use]
    pub fn new(label: &'static str, end_time: f64, initials: Box<[Initial]>) -> Self {
        assert!(end_time.is_finite(), "the end time {end_time} of {label} is finite");
        assert!(end_time > 0.0, "the end time {end_time} of {label} is positive");
        assert!(initials.len() >= 2, "{label} runs on at least two resolutions");
        let mut cells_previous = 0;
        for initial in &initials {
            let cells = initial.cells().value();
            assert!(cells >= CELLS_COARSEST, "{label} runs at N = {cells}, coarser than 32");
            assert!(cells > cells_previous, "the resolutions of {label} increase");
            assert!(cells.is_power_of_two(), "{label} runs at N = {cells}, not a power of two");
            cells_previous = cells;
        }
        Self { label, end_time, initials }
    }

    /// The profile's name in an `ERROR` line.
    #[must_use]
    pub fn label(&self) -> &'static str {
        self.label
    }

    /// The end time t of every run.
    #[must_use]
    pub fn end_time(&self) -> f64 {
        assert!(self.end_time > 0.0, "the end time is positive");
        self.end_time
    }

    /// The initial averages at each resolution, coarsest first.
    #[must_use]
    pub fn initials(&self) -> &[Initial] {
        assert!(self.initials.len() >= 2, "a case has at least two resolutions");
        &self.initials
    }
}

/// The checks that `properties` select, in the order of [`Check::GENERIC`].
///
/// A correct scheme of a conservation law in flux-difference form takes its steps, conserves,
/// is deterministic, mirror- and rotation-symmetric, and bounds its wave speed, so those checks
/// always run: they show whether a given scheme does. A correct monotone scheme also obeys the
/// maximum principle. The observed order and the boundary checks compare with an exact
/// solution and come with the system's references.
///
/// A monotone scheme is at most first order (Harten, Hyman and Lax, Comm. Pure Appl. Math. 29,
/// 1976), so properties that claim both are refused.
#[must_use]
pub fn select(properties: &Properties) -> Box<[Check]> {
    assert!(properties.formal_order >= 1, "a consistent scheme is at least first order");
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order, so it cannot claim order {}",
        properties.formal_order,
    );
    let selected: Box<[Check]> = Check::GENERIC
        .into_iter()
        .filter(|check| *check != Check::MaximumPrinciple || properties.monotone)
        .collect();
    assert!(selected.contains(&Check::Finite), "every selection checks finite values first");
    selected
}

/// Runs `check` on the scheme type `S` for every case, speed and resolution, stopping at its
/// first failure.
///
/// # Errors
///
/// The [`Failure`] of the first run that fails the check, or [`Check::Finite`] if a run
/// produced a value that is not finite.
pub fn run_check<S: Scheme>(check: Check, cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    let outcome = match check {
        Check::Finite => invariants::finite::<S>(cases),
        Check::Conservation => invariants::conservation::<S>(cases),
        Check::StepCount => invariants::step_count::<S>(cases),
        Check::MaximumPrinciple => invariants::range_preserved::<S>(cases),
        Check::WaveSpeedBound => invariants::wave_speed_bound::<S>(cases),
        Check::Determinism => symmetry::determinism::<S>(cases),
        Check::MirrorSymmetry => symmetry::mirror_symmetry::<S>(cases),
        Check::Rotation => symmetry::rotation::<S>(cases),
    };
    if let Err(failure) = &outcome {
        assert!(
            failure.check == check || failure.check == Check::Finite,
            "{check} fails as itself or as finite first, not as {}",
            failure.check,
        );
        assert!(!failure.message.contains('\n'), "a failure is one line: {}", failure.message);
    }
    outcome
}

/// The failures of a set of checks, at most one per check.
#[derive(Clone, Debug)]
pub struct Report {
    /// The failures, in the order the checks ran.
    failures: Box<[Failure]>,
}

impl Report {
    /// The failures, one per failed check, in the order the checks ran.
    #[must_use]
    pub fn failures(&self) -> &[Failure] {
        for failure in &self.failures {
            assert!(!failure.message.is_empty(), "a failure says what it saw");
        }
        &self.failures
    }

    /// The checks that failed, sorted, each once.
    #[must_use]
    pub fn failed_checks(&self) -> Box<[Check]> {
        let mut checks: Vec<Check> = self.failures.iter().map(|failure| failure.check).collect();
        checks.sort_unstable();
        checks.dedup();
        checks.into_boxed_slice()
    }

    /// Prints each failure's `ERROR` line to standard error, and panics if there is any.
    pub fn assert_passed(&self) {
        for failure in &self.failures {
            eprintln!("{failure}");
        }
        assert!(self.failures.is_empty(), "{} reference checks failed", self.failures.len());
    }
}

/// Runs each of `checks` on the scheme type `S` for every case, and reports every failure.
#[must_use]
pub fn run_checks<S: Scheme>(checks: &[Check], cases: &[Case]) -> Report {
    assert!(!checks.is_empty(), "a report runs at least one check");
    assert!(!cases.is_empty(), "a report runs at least one case");
    let failures: Box<[Failure]> =
        checks.iter().filter_map(|check| run_check::<S>(*check, cases).err()).collect();
    Report { failures }
}

/// What one run left behind once it reached its end time, every value checked finite.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    /// The cell averages at the end time, cell i at position i.
    pub(crate) averages: Box<[f64]>,
    /// The number of steps the scheme took.
    pub(crate) steps: u32,
    /// The scheme's wave-speed bound in its last step.
    pub(crate) wave_speed: f64,
}

/// Runs `problem` on a new `S` to `end_time`, and reads it back.
///
/// # Errors
///
/// A [`Check::Finite`] failure, naming `check` and the run, if an average or the wave-speed
/// bound is not finite.
pub(crate) fn run<S: Scheme>(
    problem: &Problem<'_>,
    end_time: f64,
    check: Check,
    label: &str,
) -> Result<Run, Failure> {
    assert!(end_time > 0.0, "a run ends after time 0");
    assert!(end_time.is_finite(), "a run ends at a finite time");
    let mut scheme = S::new(problem);
    assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
    scheme.advance_to(end_time);
    let averages: Box<[f64]> = scheme.cell_averages().into();
    assert_eq!(averages.len(), problem.initial().averages().len(), "a run keeps its cells");
    let wave_speed = scheme.wave_speed_max();
    let context = describe(problem, label);
    if let Some((position, average)) =
        averages.iter().enumerate().find(|(_, average)| !average.is_finite())
    {
        return Err(Failure {
            check: Check::Finite,
            message: format!("{context}, in {check}: the average of cell {position} is {average}"),
        });
    }
    if !wave_speed.is_finite() {
        return Err(Failure {
            check: Check::Finite,
            message: format!("{context}, in {check}: the wave-speed bound is {wave_speed}"),
        });
    }
    Ok(Run { averages, steps: scheme.steps(), wave_speed })
}

/// The run in an `ERROR` line: the case, the resolution, the speed and the axis.
pub(crate) fn describe(problem: &Problem<'_>, label: &str) -> String {
    assert!(!label.is_empty(), "a case has a name");
    assert!(problem.cells().value() >= CELLS_COARSEST, "a check runs at N ≥ 32");
    format!(
        "{label}, N = {}, a = {}, along {}",
        problem.cells().value(),
        problem.speed(),
        problem.axis()
    )
}

/// Calls `body` for every case, initial resolution and speed, along x, stopping at the first
/// failure.
pub(crate) fn each_run<F>(cases: &[Case], mut body: F) -> Result<(), Failure>
where
    F: FnMut(&Case, Problem<'_>) -> Result<(), Failure>,
{
    assert!(!cases.is_empty(), "a check runs at least one case");
    assert_eq!(SPEEDS[0].to_bits(), (-SPEEDS[1]).to_bits(), "the speeds are ±|a|");
    for case in cases {
        for initial in case.initials() {
            for speed in SPEEDS {
                body(case, Problem::new(Axis::AlongX, speed, Courant(COURANT_NUMBER), initial))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
