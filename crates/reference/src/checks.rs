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
//! - **conservation,** **step count,** **maximum principle,** **total variation** and **wave-speed
//!   bound**: the invariants tier of ADR-0007 (`invariants`), the round-off margins of the first,
//!   third and fourth set by the scheme's method;
//! - **determinism,** **mirror symmetry** and **rotation:** the symmetry and determinism tier, all
//!   bitwise (`symmetry`).
//!
//! The checks that compare with an exact solution come with the system's references, and set up
//! their own runs: moved correctly, the observed order and the error ceiling for linear
//! advection (`crate::advection`, which also runs every check a combination's properties imply).
//! The boundary checks follow from the declared boundary types ([`boundary_checks`]).
//! The self-tests below prove each generic check on a bad scheme that fails it (`schemes`), and
//! on upwind, which passes every check. The shift scheme, upwind at ν = 1, passes every generic
//! check but the step count, whose limit it breaks by stepping at ν = 1. `crate::advection`
//! proves the rest.

pub(crate) mod invariants;
#[cfg(test)]
pub(crate) mod plm;
#[cfg(test)]
pub(crate) mod schemes;
mod symmetry;

use core::fmt;

use base::index::CellCount;

use crate::advection;
use crate::contract::{Axis, Boundary, Courant, Initial, Method, Problem, Properties, Scheme};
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
    /// The total mass Σ ū Δx changes by no more than the round-off of the steps taken, which
    /// the method's stages set.
    Conservation {
        /// The scheme's family, which sets the round-off per step.
        method: Method,
    },
    /// The scheme takes the steps of length ν Δx / |a| that reach the end time: not fewer, and
    /// up to round-off not more.
    StepCount,
    /// Two runs of the same problem agree bitwise.
    Determinism,
    /// The problem reflected about x = ½, with the speed reversed, gives the reflected averages,
    /// bitwise.
    MirrorSymmetry,
    /// The problem along x, y and z gives the same averages, bitwise, on a scheme that reports
    /// its N cells along the problem's axis and one along each other axis.
    Rotation,
    /// No average leaves the range of the initial data by more than round-off.
    MaximumPrinciple {
        /// The scheme's family, which sets the round-off per step.
        method: Method,
    },
    /// The total variation of the averages, at the end and at each intermediate time the check
    /// advances to, exceeds the initial one by no more than round-off.
    TotalVariation {
        /// The scheme's family, which sets the round-off per step.
        method: Method,
    },
    /// The scheme's wave-speed bound is at least the true largest wave speed |a|.
    WaveSpeedBound,
    /// A pulse moved by twice its width is near its exact shift (`crate::advection`).
    MovedCorrectly,
    /// On the smooth profile, the error falls at least as fast as the formal order claims, up to
    /// the shortfall δ (`crate::advection`).
    Order {
        /// The formal order the combination claims.
        formal_order: u8,
        /// The scheme's family, which sets the shortfall δ.
        method: Method,
    },
    /// On the smooth profile, the error is under the ceiling of the method: the leading error
    /// term of the formal order where it is derived, else a measured one (`crate::advection`).
    ErrorCeiling {
        /// The formal order the combination claims.
        formal_order: u8,
        /// The scheme's family, which sets the ceiling.
        method: Method,
    },
    /// A pulse moved across x = 0 is near its exact periodic shift (`crate::advection`).
    Periodic,
    /// The same run from the data rotated by half the cells gives the rotated result, bitwise,
    /// as on a periodic grid every cell is treated alike (`crate::advection`).
    TranslationInvariance,
}

impl Check {
    /// Every generic check for a scheme of the family `method`, in the order a report lists
    /// them.
    #[must_use]
    pub fn generic(method: Method) -> [Self; 9] {
        let checks = [
            Self::Finite,
            Self::Conservation { method },
            Self::StepCount,
            Self::Determinism,
            Self::MirrorSymmetry,
            Self::Rotation,
            Self::MaximumPrinciple { method },
            Self::TotalVariation { method },
            Self::WaveSpeedBound,
        ];
        let distinct = checks
            .iter()
            .enumerate()
            .all(|(position, check)| checks.iter().take(position).all(|earlier| earlier != check));
        assert!(distinct, "each generic check is listed once");
        checks
    }

    /// The name of the check in an `ERROR` line.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::Finite => "finite-first",
            Self::Conservation { .. } => "conservation",
            Self::StepCount => "step-count",
            Self::Determinism => "determinism",
            Self::MirrorSymmetry => "mirror-symmetry",
            Self::Rotation => "rotation",
            Self::MaximumPrinciple { .. } => "maximum-principle",
            Self::TotalVariation { .. } => "total-variation",
            Self::WaveSpeedBound => "wave-speed-bound",
            Self::MovedCorrectly => "moved-correctly",
            Self::Order { .. } => "order",
            Self::ErrorCeiling { .. } => "error-ceiling",
            Self::Periodic => "periodic",
            Self::TranslationInvariance => "translation-invariance",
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

/// The checks that `properties` select, in the order of [`Check::generic`].
///
/// A correct scheme of a conservation law in flux-difference form takes its steps, conserves,
/// is deterministic, mirror- and rotation-symmetric, and bounds its wave speed, so those checks
/// always run: they show whether a given scheme does. A correct TVD scheme also keeps its total
/// variation and obeys the maximum principle: each TVD method of `crate::contract::Method` is,
/// per stage, in Harten's incremental form ūᵢ + Cᵢ (ūᵢ₊₁ − ūᵢ) − Dᵢ (ūᵢ − ūᵢ₋₁) with Cᵢ, Dᵢ ≥ 0
/// and Cᵢ + Dᵢ ≤ 1 (Harten, J. Comput. Phys. 49, 1983), a convex combination of each average
/// and its neighbours, and SSP Runge–Kutta stages are convex combinations of such steps. The
/// observed order and the boundary checks set up their own runs and come with the system's
/// references.
///
/// Two claims are refused. A monotone scheme is TVD (Harten 1983), so a monotone claim without
/// TVD is inconsistent. A monotone scheme is at most first order (Harten, Hyman and Lax, Comm.
/// Pure Appl. Math. 29, 1976), so properties that claim both are refused.
#[must_use]
pub fn select(properties: &Properties) -> Box<[Check]> {
    assert!(properties.formal_order >= 1, "a consistent scheme is at least first order");
    assert!(
        !properties.monotone || properties.tvd,
        "a monotone scheme is TVD (Harten 1983), so a monotone claim must also claim tvd",
    );
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order, so it cannot claim order {}",
        properties.formal_order,
    );
    let selected: Box<[Check]> = Check::generic(properties.method)
        .into_iter()
        .filter(|check| {
            let bounds_variation =
                matches!(check, Check::MaximumPrinciple { .. } | Check::TotalVariation { .. });
            !bounds_variation || properties.tvd
        })
        .collect();
    assert!(selected.contains(&Check::Finite), "every selection checks finite values first");
    selected
}

/// The boundary checks that the declared boundary types select, each type's in the order
/// `properties` lists the types (ADR-0007: each boundary type gets its own reference).
///
/// The `match` is exhaustive, so a new [`Boundary`] does not compile without its checks. A
/// periodic boundary gets two: the pulse moved across x = 0 against its exact shift, and
/// translation invariance, which compares two runs of the scheme and catches a wrong wrap whose
/// error is too small for the first, such as one shared flux at x = 0 that reads a cell one off.
#[must_use]
pub fn boundary_checks(properties: &Properties) -> Box<[Check]> {
    let selected: Box<[Check]> = properties
        .boundaries
        .iter()
        .flat_map(|boundary| match boundary {
            Boundary::Periodic => [Check::Periodic, Check::TranslationInvariance],
        })
        .collect();
    for check in &selected {
        assert!(
            !Check::generic(properties.method).contains(check),
            "{check} is a boundary check, not a generic one",
        );
    }
    selected
}

/// Runs `check` on the scheme type `S` for every case, speed and resolution, stopping at its
/// first failure.
///
/// The advection checks, [`Check::MovedCorrectly`] to [`Check::TranslationInvariance`], set up
/// their own runs (`crate::advection`) and do not read `cases`: four compare with the exact
/// solution, and translation invariance compares two runs of the scheme.
///
/// # Errors
///
/// The [`Failure`] of the first run that fails the check, or [`Check::Finite`] if a run
/// produced a value that is not finite.
pub fn run_check<S: Scheme>(check: Check, cases: &[Case]) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    let outcome = match check {
        Check::MovedCorrectly
        | Check::Order { .. }
        | Check::ErrorCeiling { .. }
        | Check::Periodic
        | Check::TranslationInvariance => advection::run_advection_check::<S>(check),
        Check::Finite => invariants::finite::<S>(cases),
        Check::Conservation { method } => invariants::conservation::<S>(cases, method),
        Check::StepCount => invariants::step_count::<S>(cases),
        Check::MaximumPrinciple { method } => invariants::range_preserved::<S>(cases, method),
        Check::TotalVariation { method } => invariants::variation_bounded::<S>(cases, method),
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
    /// The cells along x, y and z that the scheme reported, in the order of [`Axis::ALL`].
    pub(crate) cells: [CellCount; 3],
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
    let cells = Axis::ALL.map(|axis| scheme.cells_along(axis));
    Ok(Run { averages, cells, steps: scheme.steps(), wave_speed })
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
