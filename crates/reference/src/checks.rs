//! The generic checks that the declared properties select (ADR-0042, point 1).
//!
//! A combination's [`Properties`] select its checks ([`select`]); the implementer does not pick
//! them. Each check runs a scheme on every [`Case`] it is given, at every resolution of the
//! case, and fails with one `ERROR` line (ADR-0007, Rules for writing references). A scheme of
//! linear advection implements [`Scheme`] and runs with both signs of the speed ([`SPEEDS`]); a
//! scheme of Burgers' equation implements [`BurgersScheme`], one of the Euler equations
//! [`EulerScheme`] and one of the shallow water equations [`ShallowWaterScheme`], and the checks
//! drive these three one step at a time. A correct scheme of a 1D
//! conservation law passes the generic checks that its properties select, and they show whether a
//! given scheme does; what they compare with is the scheme's own runs and the problem's data (the
//! step count's bounds, |a|, the initial averages, the largest |ū| or |ū| + c of each state a step
//! starts from, the fluxes of the far states), never an exact solution:
//!
//! - **finite first:** every value a run produces is finite, so that no comparison passes on a NaN
//!   (`invariants`);
//! - **admissible** for Euler and shallow water: every state a run produces has ρ > 0 and p > 0
//!   (`euler`), or h > 0 (`shallow_water`);
//! - **conservation,** **maximum principle,** **total variation** and **wave-speed bound**: the
//!   invariants tier of ADR-0007 (`invariants`, and `steps` for the wave-speed bound of Burgers and
//!   Euler and shallow water, which is checked in every step), the round-off margins of the first
//!   three set by the system and the scheme's method. The maximum principle and the total variation
//!   are only for scalar laws, and a claim of either for a system is refused ([`select`]). Shallow
//!   water's conservation also holds the bed to its height in every cell (`shallow_water`);
//! - **step count** for advection (`invariants`), and the **step rule** for Burgers, Euler and
//!   shallow water, whose steps change with the state (`steps`);
//! - **lake at rest** for a shallow water scheme that claims to be well balanced (`lake`), also of
//!   the invariants tier;
//! - **entropy decay** for a monotone Burgers scheme (`burgers`), also of the invariants tier;
//! - **determinism,** **mirror symmetry** and **rotation:** the symmetry and determinism tier, all
//!   bitwise (`symmetry`). Advection's mirror image reverses the speed; Burgers' negates the data,
//!   since −u(1 − x, t) solves Burgers' equation when u(x, t) does; Euler's and shallow water's
//!   negate the normal momentum alone. Shallow water rotates between x and y only, since z is its
//!   vertical, and also over a bed that is not flat (`shallow_water`).
//!
//! Each check that several systems share is written once for them, over the crate-private contract
//! traits (`contracts`, `steps`), but for the wave-speed bound, of which advection has its own.
//! Each system has its own runner: [`run_check`] for advection, [`run_burgers_check`] for Burgers,
//! [`run_euler_check`] for Euler and [`run_shallow_water_check`] for shallow water. In a report of
//! several checks ([`run_checks`] and its like), the checks that need only what a case's own run
//! left behind, or what was read of its steps, share that run (`Shared`).
//!
//! The checks that compare with an exact solution come with the system's references, and set up
//! their own runs: moved correctly, the observed order and the error ceiling for linear
//! advection (`crate::advection`, which also runs every check a combination's properties imply),
//! and Burgers', Euler's and shallow water's own (`crate::burgers`, `crate::euler`,
//! `crate::shallow_water`).
//! The boundary checks follow from the declared boundary types and the system
//! ([`boundary_checks`]): translation invariance, written once (`symmetry`), and for advection
//! also the periodic check against its exact solution (`crate::advection`). An outflow boundary,
//! which the scalar laws do not have, selects a check of the system's own
//! (`crate::euler::exact_checks`, `crate::shallow_water::exact_checks`).
//! The self-tests below prove each generic check on a bad scheme that fails it (`schemes`,
//! `godunov`, `rusanov`, `hydrostatic`), on upwind, which passes every check for advection, on
//! Godunov's method, which passes every check for Burgers, on Rusanov's, which passes every check
//! for Euler, and on Rusanov's with hydrostatic reconstruction, which passes every check for
//! shallow water.
//! The shift scheme, upwind at ν = 1, passes every generic check
//! but the step count, whose limit it breaks by stepping at ν = 1. `crate::advection` proves the
//! rest.

mod burgers;
pub(crate) mod contracts;
pub(crate) mod euler;
#[cfg(test)]
pub(crate) mod godunov;
#[cfg(test)]
pub(crate) mod hydrostatic;
pub(crate) mod invariants;
pub(crate) mod lake;
#[cfg(test)]
pub(crate) mod plm;
#[cfg(test)]
pub(crate) mod rusanov;
#[cfg(test)]
pub(crate) mod schemes;
pub(crate) mod shallow_water;
pub(crate) mod steps;
pub(crate) mod symmetry;

use core::fmt;

use base::index::CellCount;

use self::contracts::{Advected, Contract, OneAxis, Stepped, Total};
use self::euler::SteppedEuler;
use self::shallow_water::SteppedShallowWater;
use self::steps::Stride;
use crate::advection;
use crate::contract::{
    Axis, Boundary, BurgersScheme, EulerInitial, EulerScheme, Initial, InitialAverages, Method,
    Problem, Properties, Scheme, ShallowWaterInitial, ShallowWaterScheme, System,
};

/// The speeds of every run: |a| = 1, both signs, as the thresholds assume (`crate::thresholds`).
pub const SPEEDS: [f64; 2] = [1.0, -1.0];

/// The coarsest resolution a check may run at (the plan's run conditions).
pub const CELLS_COARSEST: u32 = 32;

/// A check that properties can select.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Check {
    /// Every cell average and the wave-speed bound of every run are finite, and for Burgers, Euler
    /// and shallow water the time of every step.
    Finite,
    /// Every cell average of every state has a density and a pressure above 0 for Euler, and a
    /// depth above 0 for shallow water.
    Admissible,
    /// The total Σ Ū Δx of each conserved variable changes, beside what flows in at the ends, by
    /// no more than the round-off of the steps taken, which the system and the method's stages
    /// set. Two kinds of total are not held, both of shallow water over a bed that is not flat: the
    /// normal momentum of every run, and all four totals of an outflow run. The bed is held in each
    /// cell of every run.
    Conservation {
        /// The scheme's family, which sets the round-off per step.
        method: Method,
    },
    /// The scheme takes the steps of length ν Δx / |a| that reach the end time: not fewer, and
    /// up to round-off not more. For linear advection.
    StepCount,
    /// Each step of a run but the last is ν Δx / s, with s the largest signal speed of the state
    /// it starts from, max |ū| or max(|ū| + c), up to round-off from both sides; the last ends
    /// exactly at the time asked for and is no longer; and the scheme counts the steps it takes.
    /// For Burgers, Euler and shallow water.
    StepRule,
    /// Two runs of the same problem agree bitwise.
    Determinism,
    /// The problem reflected about x = ½ gives the reflected averages, bitwise: with the speed
    /// reversed for advection, with the data negated and the averages compared negated for
    /// Burgers, and with only the normal momentum so for Euler and shallow water.
    MirrorSymmetry,
    /// The problem along x, y and z gives the same averages, bitwise, on a scheme that reports
    /// its N cells along the problem's axis and one along each other axis. The momentum of Euler
    /// and of shallow water turns with the axes, shallow water's between x and y only.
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
    /// The scheme's wave-speed bound is at least the true largest wave speed: |a| for advection,
    /// and in each step the largest signal speed of the state the step starts from, |ū| for
    /// Burgers and |ū| + c for Euler and shallow water.
    WaveSpeedBound,
    /// Still water with a level surface over a bed that is not flat stays at rest, up to round-off
    /// that grows with the steps. For a shallow water scheme that claims to be well balanced.
    LakeAtRest {
        /// The scheme's family, which sets the round-off per step.
        method: Method,
    },
    /// The entropy Σ ½ ū² Δx of a Burgers run grows by no more than round-off in any step, and
    /// never exceeds the initial entropy by more than round-off, as a monotone scheme's does not
    /// grow at all in exact arithmetic (Crandall and Majda 1980).
    EntropyDecay {
        /// The scheme's family, which sets the round-off per step.
        method: Method,
    },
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
    /// A pulse moved across x = 0 is near its exact periodic shift (`crate::advection`). For
    /// linear advection.
    Periodic,
    /// The same run from the data rotated by half the cells gives the rotated result and the
    /// same steps, bitwise, as on a periodic grid every cell is treated alike. For every system.
    TranslationInvariance,
}

impl Check {
    /// Every generic check for a scheme of `system` and the family `method`, in the order a
    /// report lists them.
    ///
    /// The systems share all but a few: advection's steps are held to their count, and those of
    /// the others to the step rule. Burgers adds entropy decay. Euler and shallow water add
    /// admissible states and have no maximum principle and no total variation to bound. Shallow
    /// water adds the lake at rest.
    #[must_use]
    pub fn generic(system: System, method: Method) -> Box<[Self]> {
        let states: &[Self] = match system {
            System::Advection | System::Burgers => &[],
            System::Euler | System::ShallowWater => &[Self::Admissible],
        };
        let steps = match system {
            System::Advection => Self::StepCount,
            System::Burgers | System::Euler | System::ShallowWater => Self::StepRule,
        };
        let scalar: &[Self] = match system {
            System::Advection | System::Burgers => {
                &[Self::MaximumPrinciple { method }, Self::TotalVariation { method }]
            }
            System::Euler | System::ShallowWater => &[],
        };
        let own: &[Self] = match system {
            System::Burgers => &[Self::EntropyDecay { method }],
            System::ShallowWater => &[Self::LakeAtRest { method }],
            System::Advection | System::Euler => &[],
        };
        let shared = [
            Self::Conservation { method },
            steps,
            Self::Determinism,
            Self::MirrorSymmetry,
            Self::Rotation,
        ];
        let checks = [&[Self::Finite], states, &shared, scalar, &[Self::WaveSpeedBound], own]
            .concat()
            .into_boxed_slice();
        assert_eq!(checks.first(), Some(&Self::Finite), "finite first runs first");
        // #[gamma::skip(iter.all_to_any, reason = "no list here repeats a check")]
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
            Self::Admissible => "admissible",
            Self::Conservation { .. } => "conservation",
            Self::StepCount => "step-count",
            Self::StepRule => "step-rule",
            Self::Determinism => "determinism",
            Self::MirrorSymmetry => "mirror-symmetry",
            Self::Rotation => "rotation",
            Self::MaximumPrinciple { .. } => "maximum-principle",
            Self::TotalVariation { .. } => "total-variation",
            Self::WaveSpeedBound => "wave-speed-bound",
            Self::EntropyDecay { .. } => "entropy-decay",
            Self::LakeAtRest { .. } => "lake-at-rest",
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
    /// The check that failed. An average that is not finite fails [`Check::Finite`] whichever
    /// check ran, and an Euler or shallow water state that is not admissible
    /// [`Check::Admissible`]. A wave-speed bound that is not finite fails [`Check::Finite`]
    /// too, in every check but the total variation of an advection scheme, which does not read
    /// the bound.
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
///
/// The data is a scalar law's [`Initial`], [`EulerInitial`] or [`ShallowWaterInitial`].
#[derive(Clone, Debug)]
pub struct Case<I = Initial> {
    /// The profile's name in an `ERROR` line, such as `pulse`.
    label: &'static str,
    /// The end time t of every run, positive.
    end_time: f64,
    /// The initial averages at each resolution, at least two, none coarser than
    /// [`CELLS_COARSEST`], finer ones later.
    initials: Box<[I]>,
}

impl<I: InitialAverages> Case<I> {
    /// A case, asserting the run conditions: at least two resolutions, none coarser than
    /// [`CELLS_COARSEST`], each a power of two (as `crate::thresholds::COURANT_NUMBER` and
    /// `crate::thresholds::STEP_COUNT_ROUNDING` assume), in increasing order, and a positive end
    /// time.
    #[must_use]
    pub fn new(label: &'static str, end_time: f64, initials: Box<[I]>) -> Self {
        assert!(end_time.is_finite(), "the end time {end_time} of {label} is finite");
        assert!(end_time > 0.0, "the end time {end_time} of {label} is positive");
        assert!(initials.len() >= 2, "{label} runs on at least two resolutions");
        // #[gamma::skip(literal.int_increment, reason = "no case has fewer than 32 cells")]
        let mut cells_previous = 0;
        for initial in &initials {
            let cells = initial.cells().value();
            assert!(cells >= CELLS_COARSEST, "{label} runs at N = {cells}, coarser than 32");
            assert!(cells > cells_previous, "the resolutions of {label} increase");
            assert!(cells.is_power_of_two(), "{label} runs at N = {cells}, not a power of two");
            cells_previous = cells;
        }
        let case = Self { label, end_time, initials };
        // So a wrong `end_time` fails here, and not after runs that go on for far too long.
        let kept = case.end_time().to_bits() == end_time.to_bits();
        assert!(kept, "{label} keeps its end time {end_time}");
        case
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
    pub fn initials(&self) -> &[I] {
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
/// checks against the exact solution set up their own runs and come with the system's
/// references, and the boundary types select their checks themselves ([`boundary_checks`]).
///
/// A monotone scheme of Burgers' equation also decays the entropy: it satisfies a discrete
/// entropy inequality for every convex entropy (Crandall and Majda, Math. Comp. 34, 1980), and on
/// a periodic grid the entropy fluxes cancel in the sum, so monotone selects entropy decay. No
/// such theorem covers the TVD schemes that are not monotone, so they do not select it.
///
/// No such theorem covers a system either: the total variation of its variables may grow, as where
/// two waves cross (`LeVeque`, FVM §15.8), and Harten's monotone schemes are those of a scalar
/// law. So a system of several variables that claims to be TVD or monotone is refused, with an
/// `ERROR` line, rather than left without the checks it claims.
///
/// A shallow water scheme that claims to be well balanced also keeps a lake at rest. No other
/// system has a bed, so such a claim for one is refused alike.
///
/// Two claims of a scalar law are refused too. A monotone scheme is TVD (Harten 1983), so a
/// monotone claim without TVD is inconsistent. A monotone scheme is at most first order (Harten,
/// Hyman and Lax, Comm. Pure Appl. Math. 29, 1976), so properties that claim both are refused.
#[must_use]
pub fn select(properties: &Properties) -> Box<[Check]> {
    assert!(properties.formal_order >= 1, "a consistent scheme is at least first order");
    let (system, variables) = (properties.system, properties.system.variables());
    assert!(
        variables == 1 || !(properties.tvd || properties.monotone),
        "ERROR properties: {system} has {variables} variables, and no scheme for a system is \
         proven TVD or monotone, so a row for it claims neither",
    );
    assert!(
        system == System::ShallowWater || !properties.well_balanced,
        "ERROR properties: {system} has no bed, so a row for it cannot claim to be well balanced",
    );
    assert!(
        !properties.monotone || properties.tvd,
        "a monotone scheme is TVD (Harten 1983), so a monotone claim must also claim tvd",
    );
    assert!(
        !properties.monotone || properties.formal_order == 1,
        "a monotone scheme is at most first order, so it cannot claim order {}",
        properties.formal_order,
    );
    let selected: Box<[Check]> = Check::generic(properties.system, properties.method)
        .into_iter()
        .filter(|check| {
            let bounds_variation =
                matches!(check, Check::MaximumPrinciple { .. } | Check::TotalVariation { .. });
            let decays_entropy = matches!(check, Check::EntropyDecay { .. });
            let keeps_lakes = matches!(check, Check::LakeAtRest { .. });
            (!bounds_variation || properties.tvd)
                && (!decays_entropy || properties.monotone)
                && (!keeps_lakes || properties.well_balanced)
        })
        .collect();
    assert!(selected.contains(&Check::Finite), "every selection checks finite values first");
    selected
}

/// The boundary checks that the declared boundary types select, each type's in the order
/// `properties` lists the types (ADR-0007: each boundary type gets its own reference).
///
/// The `match` is exhaustive, so a new [`Boundary`] or [`System`] does not compile until an arm
/// gives it its checks or refuses it. A periodic boundary always gets translation invariance, which
/// compares two runs of the scheme, on the cases it is given, and catches a wrong wrap whose error
/// is too small for advection's periodic check, such as one shared flux at x = 0 that reads a cell
/// one off. The flux must depend on the state the wrap reads wrongly, so the cases must make the
/// flux at x = 0 depend on each of its states in turn (`symmetry`, translation invariance).
/// Linear advection's also gets the periodic check, its pulse moved across x = 0 against its
/// exact shift (`crate::advection`). Burgers' gets no such check of its own, since its moved
/// correctly already holds each Riemann problem, each with a wave at x = 0, against its exact
/// solution (`crate::burgers`). Euler's and shallow water's get translation invariance alone.
///
/// Euler's and shallow water's outflow boundary selects no [`Check`]: its check compares with the
/// exact Riemann solution, so it is one of the system's own, `crate::euler::EulerCheck::Outflow`
/// or `crate::shallow_water::ShallowWaterCheck::Outflow`, which the system's `exact_checks` selects
/// for every row that declares the boundary.
///
/// # Panics
///
/// If a scalar law declares an outflow boundary, which has no check there, so that none goes
/// unchecked.
#[must_use]
pub fn boundary_checks(properties: &Properties) -> Box<[Check]> {
    let selected: Box<[Check]> = properties
        .boundaries
        .iter()
        .flat_map(|boundary| -> &'static [Check] {
            match (boundary, properties.system) {
                (Boundary::Periodic, System::Advection) => {
                    &[Check::Periodic, Check::TranslationInvariance]
                }
                (Boundary::Periodic, System::Burgers | System::Euler | System::ShallowWater) => {
                    &[Check::TranslationInvariance]
                }
                (Boundary::Outflow, System::Euler | System::ShallowWater) => &[],
                (Boundary::Outflow, system @ (System::Advection | System::Burgers)) => {
                    unreachable!("ERROR properties: no check of an outflow boundary for {system}")
                }
            }
        })
        .copied()
        .collect();
    for check in &selected {
        assert!(
            !Check::generic(properties.system, properties.method).contains(check),
            "{check} is a boundary check, not a generic one",
        );
    }
    selected
}

/// Runs `check` on the advection scheme type `S` for every case, speed and resolution, stopping
/// at its first failure.
///
/// The advection checks, [`Check::MovedCorrectly`] to [`Check::Periodic`], set up their own
/// runs (`crate::advection`) and do not read `cases`: they compare with the exact solution.
///
/// # Panics
///
/// If `check` is one of the other systems' own: [`Check::Admissible`], [`Check::StepRule`],
/// [`Check::EntropyDecay`] or [`Check::LakeAtRest`].
///
/// # Errors
///
/// The [`Failure`] of the first run that fails the check, or [`Check::Finite`] if a run produced
/// an average that is not finite, or a wave-speed bound that is not and that the check reads
/// ([`Failure::check`]).
pub fn run_check<S: Scheme>(check: Check, cases: &[Case]) -> Result<(), Failure> {
    run_check_sharing::<S>(check, cases, &mut Shared::new(cases, 2))
}

/// [`run_check`], with the runs that the report's checks share.
fn run_check_sharing<S: Scheme>(
    check: Check,
    cases: &[Case],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    let outcome = match check {
        Check::MovedCorrectly
        | Check::Order { .. }
        | Check::ErrorCeiling { .. }
        | Check::Periodic => advection::run_advection_check::<S>(check),
        Check::StepCount => invariants::step_count::<S>(cases, shared),
        Check::WaveSpeedBound => invariants::wave_speed_bound::<S>(cases, shared),
        Check::Finite
        | Check::Conservation { .. }
        | Check::Determinism
        | Check::MirrorSymmetry
        | Check::Rotation
        | Check::MaximumPrinciple { .. }
        | Check::TotalVariation { .. }
        | Check::TranslationInvariance => run_shared::<Advected<S>>(check, cases, shared),
        Check::Admissible
        | Check::StepRule
        | Check::EntropyDecay { .. }
        | Check::LakeAtRest { .. } => {
            unreachable!("{check} is not a check of linear advection")
        }
    };
    verified(check, outcome)
}

/// Runs `check` on the Burgers scheme type `S` for every case and resolution, stopping at its
/// first failure.
///
/// # Panics
///
/// If `check` is one of linear advection's own, the step count and the checks against its exact
/// solution, the periodic check included, or another system's: [`Check::Admissible`] or
/// [`Check::LakeAtRest`].
///
/// # Errors
///
/// The [`Failure`] of the first run that fails the check, or [`Check::Finite`] if a run
/// produced a value that is not finite.
pub fn run_burgers_check<S: BurgersScheme>(check: Check, cases: &[Case]) -> Result<(), Failure> {
    run_burgers_check_sharing::<S>(check, cases, &mut Shared::new(cases, 1))
}

/// [`run_burgers_check`], with the runs that the report's checks share.
fn run_burgers_check_sharing<S: BurgersScheme>(
    check: Check,
    cases: &[Case],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    let outcome = match check {
        Check::StepRule => steps::step_rule::<Stepped<S>>(cases, shared),
        Check::WaveSpeedBound => steps::wave_speed_bound::<Stepped<S>>(cases, shared),
        Check::EntropyDecay { method } => burgers::entropy_decay::<S>(cases, method, shared),
        Check::Finite
        | Check::Conservation { .. }
        | Check::Determinism
        | Check::MirrorSymmetry
        | Check::Rotation
        | Check::MaximumPrinciple { .. }
        | Check::TotalVariation { .. }
        | Check::TranslationInvariance => run_shared::<Stepped<S>>(check, cases, shared),
        Check::Admissible
        | Check::LakeAtRest { .. }
        | Check::StepCount
        | Check::MovedCorrectly
        | Check::Order { .. }
        | Check::ErrorCeiling { .. }
        | Check::Periodic => {
            unreachable!("{check} is not a check of Burgers' equation")
        }
    };
    verified(check, outcome)
}

/// Runs `check` on the Euler scheme type `S` for every case and resolution, stopping at its first
/// failure.
///
/// # Panics
///
/// If `check` is not one of Euler's: a check of the scalar laws alone, one against an exact
/// solution, or [`Check::LakeAtRest`]. If [`Check::TranslationInvariance`] gets no periodic case.
///
/// # Errors
///
/// The [`Failure`] of the first run that fails the check; [`Check::Finite`] if a run produced a
/// value that is not finite, or [`Check::Admissible`] if one produced a state with ρ ≤ 0 or p ≤ 0.
pub fn run_euler_check<S: EulerScheme>(
    check: Check,
    cases: &[Case<EulerInitial>],
) -> Result<(), Failure> {
    run_euler_check_sharing::<S>(check, cases, &mut Shared::new(cases, 1))
}

/// [`run_euler_check`], with the runs that the report's checks share.
fn run_euler_check_sharing<S: EulerScheme>(
    check: Check,
    cases: &[Case<EulerInitial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    let outcome = match check {
        Check::Admissible => euler::admissible::<S>(cases, shared),
        Check::StepRule => steps::step_rule::<SteppedEuler<S>>(cases, shared),
        Check::WaveSpeedBound => steps::wave_speed_bound::<SteppedEuler<S>>(cases, shared),
        Check::Finite
        | Check::Conservation { .. }
        | Check::Determinism
        | Check::MirrorSymmetry
        | Check::Rotation
        | Check::TranslationInvariance => run_shared::<SteppedEuler<S>>(check, cases, shared),
        Check::StepCount
        | Check::MaximumPrinciple { .. }
        | Check::TotalVariation { .. }
        | Check::EntropyDecay { .. }
        | Check::LakeAtRest { .. }
        | Check::MovedCorrectly
        | Check::Order { .. }
        | Check::ErrorCeiling { .. }
        | Check::Periodic => unreachable!("{check} is not a check of the Euler equations"),
    };
    verified(check, outcome)
}

/// Runs `check` on the shallow water scheme type `S` for every case and resolution, stopping at
/// its first failure.
///
/// [`Check::LakeAtRest`] sets up its own runs and does not read `cases`. [`Check::Rotation`] runs
/// `cases` and two flows over a bump of its own.
///
/// # Panics
///
/// If `check` is not one of shallow water's: a check of the scalar laws alone, or one against an
/// exact solution. If [`Check::TranslationInvariance`] gets no periodic case, or
/// [`Check::Conservation`] none but outflow runs over beds that are not flat.
///
/// # Errors
///
/// The [`Failure`] of the first run that fails the check; [`Check::Finite`] if a run produced a
/// value that is not finite, or [`Check::Admissible`] if one produced a depth h ≤ 0.
pub fn run_shallow_water_check<S: ShallowWaterScheme>(
    check: Check,
    cases: &[Case<ShallowWaterInitial>],
) -> Result<(), Failure> {
    run_shallow_water_check_sharing::<S>(check, cases, &mut Shared::new(cases, 1))
}

/// [`run_shallow_water_check`], with the runs that the report's checks share.
fn run_shallow_water_check_sharing<S: ShallowWaterScheme>(
    check: Check,
    cases: &[Case<ShallowWaterInitial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    let outcome = match check {
        Check::Admissible => shallow_water::admissible::<S>(cases, shared),
        Check::Conservation { method } => shallow_water::conservation::<S>(cases, method, shared),
        Check::LakeAtRest { method } => lake::at_rest::<S>(method),
        Check::Rotation => shallow_water::rotation::<S>(cases, shared),
        Check::StepRule => steps::step_rule::<SteppedShallowWater<S>>(cases, shared),
        Check::WaveSpeedBound => steps::wave_speed_bound::<SteppedShallowWater<S>>(cases, shared),
        Check::Finite
        | Check::Determinism
        | Check::MirrorSymmetry
        | Check::TranslationInvariance => {
            run_shared::<SteppedShallowWater<S>>(check, cases, shared)
        }
        Check::StepCount
        | Check::MaximumPrinciple { .. }
        | Check::TotalVariation { .. }
        | Check::EntropyDecay { .. }
        | Check::MovedCorrectly
        | Check::Order { .. }
        | Check::ErrorCeiling { .. }
        | Check::Periodic => unreachable!("{check} is not a check of the shallow water equations"),
    };
    verified(check, outcome)
}

/// Runs one of the checks that several systems share, written once over the contract `C`.
fn run_shared<C: OneAxis>(
    check: Check,
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
) -> Result<(), Failure> {
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    assert!(cases.iter().all(|case| case.end_time() > 0.0), "every run ends after time 0");
    let system = C::SYSTEM;
    match check {
        Check::Finite => invariants::reaches_the_end::<C>(cases, check, shared),
        Check::Conservation { method } => invariants::conservation::<C>(cases, method, shared),
        Check::MaximumPrinciple { method } => {
            invariants::range_preserved::<C>(cases, method, shared)
        }
        Check::TotalVariation { method } => {
            invariants::variation_bounded::<C>(cases, method, shared)
        }
        Check::Determinism => symmetry::determinism::<C>(cases, shared),
        Check::MirrorSymmetry => symmetry::mirror_symmetry::<C>(cases, shared),
        Check::Rotation => symmetry::rotation::<C>(cases, shared),
        Check::TranslationInvariance => symmetry::translation_invariance::<C>(cases, shared),
        Check::Admissible
        | Check::StepCount
        | Check::StepRule
        | Check::WaveSpeedBound
        | Check::EntropyDecay { .. }
        | Check::LakeAtRest { .. }
        | Check::MovedCorrectly
        | Check::Order { .. }
        | Check::ErrorCeiling { .. }
        | Check::Periodic => {
            unreachable!("{check} is not one of the checks written once for {system}")
        }
    }
}

/// `outcome` of `check`, asserting that a failure is of the check itself, of finite first or of
/// admissible states, on one line.
fn verified(check: Check, outcome: Result<(), Failure>) -> Result<(), Failure> {
    if let Err(failure) = &outcome {
        assert!(
            [check, Check::Finite, Check::Admissible].contains(&failure.check),
            "{check} fails as itself, as finite first or as admissible, not as {}",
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
        assert!(checks.len() <= self.failures.len(), "a failure is of one check");
        assert_eq!(checks.is_empty(), self.failures.is_empty(), "each failure names its check");
        checks.into_boxed_slice()
    }

    /// Panics if there is any failure, with each failure's `ERROR` line in the message.
    pub fn assert_passed(&self) {
        assert!(
            self.failures.is_empty(),
            "{} reference checks failed:\n{self}",
            self.failures.len()
        );
    }
}

impl fmt::Display for Report {
    /// Writes each failure's `ERROR` line, in the order the checks ran.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for failure in &self.failures {
            writeln!(f, "{failure}")?;
        }
        Ok(())
    }
}

/// Runs each of `checks` on the advection scheme type `S` for every case, and reports every
/// failure.
#[must_use]
pub fn run_checks<S: Scheme>(checks: &[Check], cases: &[Case]) -> Report {
    assert!(!checks.is_empty(), "a report runs at least one check");
    assert!(!cases.is_empty(), "a report runs at least one case");
    let mut shared = Shared::new(cases, 2);
    let failures: Box<[Failure]> = checks
        .iter()
        .filter_map(|check| run_check_sharing::<S>(*check, cases, &mut shared).err())
        .collect();
    Report { failures }
}

/// Runs each of `checks` on the Burgers scheme type `S` for every case, and reports every
/// failure.
#[must_use]
pub fn run_burgers_checks<S: BurgersScheme>(checks: &[Check], cases: &[Case]) -> Report {
    assert!(!checks.is_empty(), "a report runs at least one check");
    assert!(!cases.is_empty(), "a report runs at least one case");
    let mut shared = Shared::new(cases, 1);
    let failures: Box<[Failure]> = checks
        .iter()
        .filter_map(|check| run_burgers_check_sharing::<S>(*check, cases, &mut shared).err())
        .collect();
    Report { failures }
}

/// Runs each of `checks` on the Euler scheme type `S` for every case, and reports every
/// failure.
#[must_use]
pub fn run_euler_checks<S: EulerScheme>(checks: &[Check], cases: &[Case<EulerInitial>]) -> Report {
    assert!(!checks.is_empty(), "a report runs at least one check");
    assert!(!cases.is_empty(), "a report runs at least one case");
    let mut shared = Shared::new(cases, 1);
    let failures: Box<[Failure]> = checks
        .iter()
        .filter_map(|check| run_euler_check_sharing::<S>(*check, cases, &mut shared).err())
        .collect();
    Report { failures }
}

/// Runs each of `checks` on the shallow water scheme type `S` for every case, and reports every
/// failure.
#[must_use]
pub fn run_shallow_water_checks<S: ShallowWaterScheme>(
    checks: &[Check],
    cases: &[Case<ShallowWaterInitial>],
) -> Report {
    assert!(!checks.is_empty(), "a report runs at least one check");
    assert!(!cases.is_empty(), "a report runs at least one case");
    let mut shared = Shared::new(cases, 1);
    let failures: Box<[Failure]> = checks
        .iter()
        .filter_map(|check| run_shallow_water_check_sharing::<S>(*check, cases, &mut shared).err())
        .collect();
    Report { failures }
}

/// What one run left behind where it ended, every value checked finite.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    /// The cell averages at the end, as [`Contract::averages`] lists them.
    pub(crate) averages: Box<[f64]>,
    /// The cells along x, y and z that the scheme reported, in the order of [`Axis::ALL`].
    pub(crate) cells: [CellCount; 3],
    /// The number of steps the scheme took, as the margins count them.
    pub(crate) steps: u32,
    /// The scheme's wave-speed bound in its last step.
    pub(crate) wave_speed: f64,
    /// What the conservation check holds the total of each variable to.
    pub(crate) totals: Box<[Total]>,
    /// The steps that the check drove ([`Contract::advance_to`]).
    pub(crate) strides: Box<[Stride]>,
}

/// The runs that the checks of one report share: the cases' own runs ([`Contract::problems`]) to
/// their end times, in the order in which [`each_run`] makes them, each once [`finished`] has made
/// it.
///
/// A run depends on its problem alone, which determinism holds the scheme to with two runs of its
/// own. So a check that reads what a finished run left behind, or the [`Stride`]s of its steps,
/// reads the same from the first one. The runs from mirrored, turned or moved data, those that stop
/// on the way, and that of the entropy decay, which reads the averages after every step, are each
/// check's own too, and so are those that the step rule and the wave-speed bound of a stepped
/// system drive when no check has finished the run before them. A run that fails is not kept: every
/// check that needs it makes it again, so that its failure names that check.
#[derive(Debug)]
pub(crate) struct Shared {
    /// The place of each run, empty until a check has finished it.
    runs: Box<[Option<Run>]>,
}

impl Shared {
    /// An empty place for every one of the own runs of `cases`, `runs_each` from each initial data
    /// ([`Contract::problems`]): one for each sign of the speed for advection, else one.
    pub(crate) fn new<I: InitialAverages>(cases: &[Case<I>], runs_each: u32) -> Self {
        assert!(!cases.is_empty(), "a report runs at least one case");
        assert!(runs_each >= 1, "each resolution has at least one run");
        let initials = cases.iter().flat_map(Case::initials);
        let runs: Box<[Option<Run>]> =
            initials.flat_map(|_initial| (0..runs_each).map(|_run| None)).collect();
        assert!(runs.len() >= cases.len(), "every case has a run");
        Self { runs }
    }
}

/// The run of `problem`, one of `case`'s own ([`Contract::problems`]), to its end time: the one
/// that `place` holds, or a new one, which it keeps.
///
/// # Errors
///
/// The failure of [`run`], which leaves the place empty.
pub(crate) fn finished<'place, C: Contract>(
    place: &'place mut Option<Run>,
    problem: &C::Problem<'_>,
    case: &Case<C::Initial>,
    check: Check,
) -> Result<&'place Run, Failure> {
    let ended = match place.take() {
        Some(ended) => ended,
        None => run::<C>(problem, case.end_time(), check, case.label())?,
    };
    assert_eq!(ended.averages.len(), C::initial(problem).values().len(), "the problem's run");
    assert_eq!(ended.totals.len(), C::VARIABLES.len(), "each variable has a total");
    assert!(ended.wave_speed.is_finite(), "a finished run has a finite wave-speed bound");
    Ok(place.insert(ended))
}

/// Runs `problem` on a new scheme of the contract `C` to `end_time`, and reads it back.
///
/// # Errors
///
/// The failure of [`Contract::advance_to`], or of [`read_back`].
pub(crate) fn run<C: Contract>(
    problem: &C::Problem<'_>,
    end_time: f64,
    check: Check,
    label: &str,
) -> Result<Run, Failure> {
    assert!(end_time > 0.0, "a run ends after time 0");
    assert!(end_time.is_finite(), "a run ends at a finite time");
    let context = C::describe(problem, label);
    let mut scheme = C::start(problem);
    let strides = scheme.advance_to(end_time, check, &context)?;
    let finished = read_back(&scheme, strides, check, &context)?;
    assert_eq!(finished.averages.len(), C::initial(problem).values().len(), "the cells are kept");
    Ok(finished)
}

/// Reads back the run `context` that `check` advanced `scheme` through, in the steps `strides`.
///
/// # Errors
///
/// A [`Check::Finite`] failure, naming `check` and the run, if the wave-speed bound is not finite.
/// The averages were checked as the scheme advanced.
pub(crate) fn read_back<C: Contract>(
    scheme: &C,
    strides: Box<[Stride]>,
    check: Check,
    context: &str,
) -> Result<Run, Failure> {
    assert!(!context.is_empty(), "a failure names its run");
    let wave_speed = scheme.wave_speed();
    if !wave_speed.is_finite() {
        return Err(Failure {
            check: Check::Finite,
            message: format!("{context}, in {check}: the wave-speed bound is {wave_speed}"),
        });
    }
    let averages: Box<[f64]> = scheme.averages().into();
    assert!(!averages.is_empty(), "a run has at least one cell");
    let cells = Axis::ALL.map(|axis| scheme.cells_along(axis));
    let (steps, totals) = (scheme.steps(), scheme.totals());
    assert_eq!(totals.len(), C::VARIABLES.len(), "each variable has a total");
    let all = strides.last().is_none_or(|last| last.driven == steps);
    assert!(all, "the strides are those of every step driven");
    Ok(Run { averages, cells, steps, wave_speed, totals, strides })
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

/// Calls `body` for every case, initial data and own run of it ([`Contract::problems`]: both signs
/// of the speed for advection, one run for each other system), with the run's place among the
/// `shared` ones ([`finished`]), stopping at the first failure.
pub(crate) fn each_run<C, F>(
    cases: &[Case<C::Initial>],
    shared: &mut Shared,
    mut body: F,
) -> Result<(), Failure>
where
    C: Contract,
    F: FnMut(&Case<C::Initial>, C::Problem<'_>, &mut Option<Run>) -> Result<(), Failure>,
{
    assert!(!cases.is_empty(), "a check runs at least one case");
    let mut places = shared.runs.iter_mut();
    for case in cases {
        for initial in case.initials() {
            let problems = C::problems(initial);
            assert!(!problems.is_empty(), "each resolution has at least one run");
            for problem in problems {
                let place = places.next().expect("a place for every run of the cases");
                body(case, problem, place)?;
            }
        }
    }
    assert!(places.next().is_none(), "the places are those of these cases");
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod edge_tests;
