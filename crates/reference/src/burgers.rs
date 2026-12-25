//! Exact cell averages of inviscid Burgers' equation, and the checks against them (ADR-0007).
//!
//! The problem is ∂u/∂t + ∂(½u²)/∂x = 0 on [0, 1) with periodic boundaries
//! (`docs/exec-plans/active/m1-burgers/plan.md`, The references). Its runs, each a [`Run`], all
//! end at t = 1/4 ([`END_TIME`]) at the Courant number
//! `crate::thresholds::BURGERS_COURANT_NUMBER`, which keeps every Burgers row's claims:
//!
//! - **smooth:** u₀ = c + b · 16 x² (1 − x)² with c = 1 and b = ½, u in [1, 3/2], and its negation,
//!   which is its mirror image; it breaks at 9/(8√3) ≈ 0.65;
//! - **Riemann problems** 1 (`u_A` = 2, `u_B` = 1: a shock at ½ and a rarefaction at 0), 2 (−1 and
//!   1: a transonic rarefaction at ½ and a stationary shock at 0) and 3 (2 and −1: a shock at ½ and
//!   a transonic rarefaction at 0), `u_A` on [0, ½) and `u_B` on [½, 1). Their waves meet at t = 1,
//!   ½ and 1/3.
//!
//! The exact averages are computed with arithmetic only (`exact`). The checks against them,
//! each a [`BurgersCheck`] that fails with one `ERROR` line:
//!
//! - **moved correctly:** on each Riemann problem at N = 32, 64 and 128, the L1 distance to the
//!   exact averages is at most `crate::thresholds::BURGERS_MOVED_CORRECTLY_RATIO` of the initial
//!   averages' distance to them;
//! - **the shock position:** on problems 1 and 3, the mass in a window round the shock places it
//!   within `crate::thresholds::BURGERS_SHOCK_POSITION_TOLERANCE` cells of ½ + s t, with the
//!   Rankine–Hugoniot speed s;
//! - **the transonic rarefaction:** on problems 2 and 3, the L1 distance to the exact averages over
//!   the fan and two cells either side is at most `crate::thresholds::BURGERS_TRANSONIC_RATIO` of
//!   the unopened jump's;
//! - **order** and **error ceiling** on the smooth profile and its negation: the finest pair's
//!   error ratio is at least 2^(p − δ), and every error is under the row's ceiling, derived for
//!   order 1 (`crate::thresholds::BURGERS_ORDER_ONE_ERROR_COEFFICIENT`) and measured from
//!   `reference`'s own PLM controls for order 2, on N = 32, 64 and 128 for order 1 and 64, 128 and
//!   256 for order 2.
//!
//! The Riemann problems have no measured L1 ceiling and no rate bound (the plan's decision 5).
//! Two checks are also public on averages, so that a test can apply them to a program's own
//! output of one of these runs: [`transonic_rarefaction_on_averages`] and
//! [`error_ceiling_on_averages`].
//!
//! A scheme reaches the checks through Burgers' contract, [`BurgersScheme`], which they drive
//! one step at a time to each run's end time as the generic checks do (`crate::checks`). The
//! generic checks and the boundary checks, which [`checks`] lists, run on [`cases`]: the smooth
//! profile, its negation and the three Riemann problems, at N = 32, 64 and 128.

pub(crate) mod exact;

#[cfg(test)]
pub(crate) mod controls;

use core::fmt;

use base::index::CellCount;
use exact::{Shape, Smooth, States, Wave, Waves, exact_cell_averages};

use crate::checks::contracts::Stepped;
use crate::checks::invariants::sum_compensated;
use crate::checks::{Case, Check, boundary_checks, run as run_to_end, select};
use crate::contract::{
    Axis, Boundary, BurgersProblem, BurgersScheme, Courant, Initial, Limiter, Method, Properties,
    SspRungeKutta, System,
};
use crate::thresholds::{
    BURGERS_COURANT_NUMBER, BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3, BURGERS_MOVED_CORRECTLY_RATIO,
    BURGERS_ORDER_ONE_ERROR_COEFFICIENT, BURGERS_SHOCK_POSITION_TOLERANCE, BURGERS_TRANSONIC_RATIO,
    ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK2, ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK2, ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK2, ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK2, ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK2, ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2, ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK2,
    ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK2,
    ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK3,
    ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK2, ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK3,
    ERROR_CEILING_FACTOR, ERROR_RATIO_FIRST_ORDER, ERROR_RATIO_SECOND_ORDER,
    ERROR_RATIO_SECOND_ORDER_MINMOD,
};

/// The end time of every Burgers run: before every Riemann problem's waves meet, the earliest at
/// t = 1/3, and well before the smooth profile breaks.
pub const END_TIME: f64 = 0.25;

/// The resolutions of the Riemann problems and of the smooth runs of order 1.
pub const RESOLUTIONS: [u32; 3] = [32, 64, 128];

/// The resolutions of the smooth runs of order 2, on which the measured ceilings were taken
/// (ADR-20261215-2128, rules 1 and 6).
pub const RESOLUTIONS_ORDER_TWO: [u32; 3] = [64, 128, 256];

/// The cells either side of the transonic fan that the transonic check also reads.
pub const TRANSONIC_MARGIN_CELLS: u32 = 2;

/// The smooth profile's offset c: u₀ = c + b · 16 x² (1 − x)².
pub const SMOOTH_OFFSET: f64 = 1.0;

/// The smooth profile's bump b: u₀ = c + b · 16 x² (1 − x)².
pub const SMOOTH_BUMP: f64 = 0.5;

/// The sign of the smooth profile: as it is, or negated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// The profile u₀ = c + b · 16 x² (1 − x)², u in [1, 3/2].
    Positive,
    /// The profile −u₀, u in [−3/2, −1], the mirror image of the positive profile.
    Negative,
}

/// One of the three Riemann problems: `u_A` on [0, ½) and `u_B` on [½, 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiemannProblem {
    /// Problem 1, `u_A` = 2 and `u_B` = 1: a shock at ½ moving at 3/2 and a rarefaction at 0.
    One,
    /// Problem 2, `u_A` = −1 and `u_B` = 1: a transonic rarefaction at ½, a stationary shock at 0.
    Two,
    /// Problem 3, `u_A` = 2 and `u_B` = −1: a shock at ½ moving at ½, a transonic rarefaction at 0.
    Three,
}

impl RiemannProblem {
    /// The three problems.
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Three];

    /// The states `u_A` on [0, ½) and `u_B` on [½, 1).
    #[must_use]
    pub fn states(self) -> (f64, f64) {
        match self {
            Self::One => (2.0, 1.0),
            Self::Two => (-1.0, 1.0),
            Self::Three => (2.0, -1.0),
        }
    }

    /// The problem's number in the plan.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Three => 3,
        }
    }
}

/// The initial profile of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// The smooth profile with the given sign.
    Smooth(Sign),
    /// A Riemann problem.
    Riemann(RiemannProblem),
}

impl Profile {
    /// The offset and bump (c, b) of a smooth profile, negated for [`Sign::Negative`], or none.
    #[must_use]
    pub fn offset_and_bump(self) -> Option<(f64, f64)> {
        let Self::Smooth(sign) = self else {
            return None;
        };
        let parameters = match sign {
            Sign::Positive => (SMOOTH_OFFSET, SMOOTH_BUMP),
            Sign::Negative => (-SMOOTH_OFFSET, -SMOOTH_BUMP),
        };
        assert!(parameters.0.abs() > parameters.1.abs(), "the smooth profile has no sonic point");
        Some(parameters)
    }

    /// The shape that `exact` averages.
    pub(crate) fn shape(self) -> Shape {
        let shape = match self {
            Self::Smooth(_) => {
                let (offset, bump) = self.offset_and_bump().expect("a smooth profile");
                Shape::Smooth(Smooth { offset, bump })
            }
            Self::Riemann(problem) => {
                let (left, right) = problem.states();
                Shape::Riemann(States { left, right })
            }
        };
        // #[gamma::skip(relational.lt_to_le, reason = "no profile is constant")]
        let varies = match shape {
            Shape::Smooth(smooth) => {
                let (least, greatest) = smooth.range();
                least < greatest
            }
            Shape::Riemann(States { left, right }) => left < right || right < left,
        };
        assert!(varies, "the profile {self:?} is not constant");
        shape
    }

    /// The profile's name in an `ERROR` line.
    fn label(self) -> &'static str {
        let label = match self {
            Self::Smooth(Sign::Positive) => "smooth",
            Self::Smooth(Sign::Negative) => "negated smooth",
            Self::Riemann(RiemannProblem::One) => "Riemann problem 1",
            Self::Riemann(RiemannProblem::Two) => "Riemann problem 2",
            Self::Riemann(RiemannProblem::Three) => "Riemann problem 3",
        };
        assert!(!label.is_empty(), "a profile has a name");
        label
    }
}

/// One run that the checks make: a profile on N cells, at the Courant number
/// `crate::thresholds::BURGERS_COURANT_NUMBER`, from t = 0 to [`END_TIME`], along x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    /// The initial profile.
    profile: Profile,
    /// The cell count N: 32, 64, 128 or 256.
    cells: u32,
    /// The Courant number ν, `crate::thresholds::BURGERS_COURANT_NUMBER`.
    courant: f64,
    /// The end time, [`END_TIME`].
    end_time: f64,
}

impl Run {
    /// A run of `profile` on `cells` cells, one of the resolutions the checks use: N = 32, 64
    /// or 128 for a Riemann problem, and also 256 for the smooth profile.
    #[must_use]
    pub fn new(profile: Profile, cells: u32) -> Self {
        let order_two =
            matches!(profile, Profile::Smooth(_)) && RESOLUTIONS_ORDER_TWO.contains(&cells);
        assert!(
            RESOLUTIONS.contains(&cells) || order_two,
            "the checks run {profile:?} at N = 32, 64 or 128, or 256 if smooth, not {cells}",
        );
        Self { profile, cells, courant: BURGERS_COURANT_NUMBER, end_time: END_TIME }
    }

    /// The initial profile.
    #[must_use]
    pub fn profile(&self) -> Profile {
        self.profile
    }

    /// The number of cells N; Δx = 1/N.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        assert!(self.cells.is_power_of_two(), "N is a power of two");
        assert!(self.cells >= 32, "the coarsest run has 32 cells");
        CellCount::new(self.cells)
    }

    /// The Courant number ν: each step is ν Δx / max |ū| of the state it starts from.
    #[must_use]
    pub fn courant(&self) -> f64 {
        assert!(self.courant > 0.0, "a step moves time forward");
        assert!(self.courant < 1.0 / 3.0, "ν is below ⅓, the least Courant limit of a Burgers row");
        self.courant
    }

    /// The end time t = 1/4.
    #[must_use]
    pub fn end_time(&self) -> f64 {
        assert!(self.end_time > 0.0, "a run moves the data");
        assert!(3.0 * self.end_time < 1.0, "the runs end before problem 3's waves meet at 1/3");
        self.end_time
    }

    /// The initial cell averages, cell i over [i/N, (i + 1)/N), each in the profile's range.
    #[must_use]
    pub fn initial(&self) -> Initial {
        let shape = self.profile.shape();
        let averages = exact_cell_averages(shape, self.cells(), 0.0);
        let (first, second) = match shape {
            Shape::Smooth(smooth) => smooth.range(),
            Shape::Riemann(States { left, right }) => (left, right),
        };
        // The states of a Riemann problem come in either order; a reversed range is empty.
        let in_range = |average: &f64| {
            (first..=second).contains(average) || (second..=first).contains(average)
        };
        assert!(
            averages.iter().all(in_range),
            "the initial averages of {:?} lie between {first} and {second}",
            self.profile
        );
        Initial::new(averages)
    }

    /// The exact cell averages at the end time.
    pub(crate) fn exact(&self) -> Box<[f64]> {
        exact_cell_averages(self.profile.shape(), self.cells(), self.end_time())
    }

    /// The run in an `ERROR` line.
    fn describe(&self) -> String {
        assert!(self.cells > 0, "a run has cells");
        let (label, cells, time) = (self.profile.label(), self.cells, self.end_time());
        let line = format!("{label}, N = {cells}, t = {time}, along x");
        assert!(!line.contains('\n'), "a run is described on one line");
        line
    }
}

/// The averages of a new scheme `S` set up from the initial averages of `run`, which the
/// contract's driver steps one step at a time toward the end time, as it does for the generic
/// checks (`crate::checks`). A scheme that keeps the step rule, as the generic checks hold it to,
/// ends there; the driver stops early, without an error, at a step that does not advance the
/// time or after its step limit.
///
/// # Errors
///
/// The message of the `ERROR` line if a step leaves a value that is not finite.
pub(crate) fn evolve<S: BurgersScheme>(run: &Run) -> Result<Box<[f64]>, String> {
    let initial = run.initial();
    let problem = BurgersProblem::new(Axis::AlongX, Courant(run.courant()), &initial);
    let label = run.profile().label();
    let finished = run_to_end::<Stepped<S>>(&problem, run.end_time(), Check::Finite, label)
        .map_err(|failure| failure.message)?;
    assert_eq!(finished.averages.len(), run.cells().to_usize(), "a run keeps its cells");
    assert!(finished.steps > 0, "a run takes at least one step");
    Ok(finished.averages)
}

/// The cases of the generic and the boundary checks for Burgers ([`checks`]): the smooth profile,
/// its negation and the three Riemann problems, each at N = 32, 64 and 128 ([`RESOLUTIONS`]) and
/// to [`END_TIME`].
///
/// The negation is the one case that makes the flux at x = 0 depend on its right state. An upwind
/// flux depends on the left state of a face only where it is positive and on the right one only
/// where it is negative, so without it translation invariance would miss a wrap that reads the
/// right state of the face at x = 0 one cell too far, ū₁ for ū₀. At x = 0 the Riemann problems
/// hide it:
///
/// - the first has positive data there;
/// - the second has a shock whose flux is max(½ ū_{N−1}², ½ ū₀²). The problem is its own mirror
///   image, so ū_{N−1} = −ū₀, and ū₁, which the rarefaction from x = ½ reaches first, stays at
///   least as near 0 as ū₀. So the flux is ½ ū_{N−1}², whether it reads ū₀ or ū₁;
/// - the third has its sonic point, where the flux is 0 for every right state that is not negative,
///   and ū₀ and ū₁ stay positive.
///
/// In the run moved by N/2 cells, x = 0 holds the data of x = ½, and they hide it there too:
///
/// - the first has positive data everywhere;
/// - the second has its sonic point there: ū_{N−1} stays negative and ū₀ and ū₁ positive, so the
///   flux is 0 whichever it reads;
/// - the third has its shock there, whose left state ū_{N−1} stays above 1. With such a left state
///   the flux is ½ ū_{N−1}² for every right state in [−1, 2], the range the run keeps.
#[must_use]
pub fn cases() -> Box<[Case]> {
    let profiles = [
        Profile::Smooth(Sign::Positive),
        Profile::Smooth(Sign::Negative),
        Profile::Riemann(RiemannProblem::One),
        Profile::Riemann(RiemannProblem::Two),
        Profile::Riemann(RiemannProblem::Three),
    ];
    let cases: Box<[Case]> = profiles
        .into_iter()
        .map(|profile| {
            let initials = RESOLUTIONS.map(|cells| Run::new(profile, cells).initial());
            Case::new(profile.label(), END_TIME, initials.into())
        })
        .collect();
    for case in &cases {
        let named = cases.iter().filter(|other| other.label() == case.label()).count();
        assert_eq!(named, 1, "the label {} names one case, as its ERROR lines do", case.label());
        let cells: Vec<u32> =
            case.initials().iter().map(|initial| initial.cells().value()).collect();
        assert_eq!(cells, RESOLUTIONS, "{} runs at N = 32, 64 and 128", case.label());
    }
    cases
}

/// Every check of `crate::checks` that `properties` imply for Burgers' equation, on [`cases`].
///
/// They are the generic ones ([`select`]) and the checks of each boundary type
/// ([`boundary_checks`]). The checks against the exact solution are of a type of their own
/// ([`exact_checks`]).
#[must_use]
pub fn checks(properties: &Properties) -> Box<[Check]> {
    assert_eq!(properties.system, System::Burgers, "the properties are of Burgers' equation");
    let (generic, boundaries) = (select(properties), boundary_checks(properties));
    let all: Box<[Check]> = generic.iter().chain(boundaries.iter()).copied().collect();
    assert!(
        !properties.boundaries.contains(&Boundary::Periodic)
            || all.contains(&Check::TranslationInvariance),
        "periodic boundaries select translation invariance",
    );
    for (position, check) in all.iter().enumerate() {
        assert!(!all.iter().take(position).any(|earlier| earlier == check), "{check} runs once");
    }
    all
}

/// The Riemann solver of a Burgers row, which picks its measured order-2 ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiemannSolver {
    /// Local Lax–Friedrichs, with the speed max(|`u_L`|, |`u_R`|).
    Llf,
    /// HLLE, with the signal speeds min and max of the two states.
    Hlle,
    /// Godunov's exact flux.
    Exact,
}

/// A check of a Burgers scheme against the exact solution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BurgersCheck {
    /// The Riemann problems' averages are near their exact ones.
    MovedCorrectly,
    /// The shocks of problems 1 and 3 lie at their Rankine–Hugoniot positions.
    ShockPosition,
    /// The transonic rarefactions of problems 2 and 3 open.
    TransonicRarefaction,
    /// On the smooth profile, the error falls as fast as the formal order claims, up to δ.
    Order {
        /// The formal order the row claims.
        formal_order: u8,
        /// The scheme's family, which sets δ.
        method: Method,
    },
    /// On the smooth profile, the error is under the row's ceiling.
    ErrorCeiling {
        /// The formal order the row claims.
        formal_order: u8,
        /// The scheme's family.
        method: Method,
        /// The Riemann solver, which with the method picks an order-2 ceiling.
        solver: RiemannSolver,
    },
}

impl BurgersCheck {
    /// The name of the check in an `ERROR` line.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::MovedCorrectly => "moved-correctly",
            Self::ShockPosition => "shock-position",
            Self::TransonicRarefaction => "transonic-rarefaction",
            Self::Order { .. } => "order",
            Self::ErrorCeiling { .. } => "error-ceiling",
        };
        assert!(
            name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "a check's name is one greppable kebab-case word: {name}",
        );
        name
    }
}

impl fmt::Display for BurgersCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A failed check of a Burgers scheme: which check, and what it saw. Its `Display` is the one
/// `ERROR` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BurgersFailure {
    /// The check that failed.
    pub check: BurgersCheck,
    /// The run and the values that failed it, on one line.
    pub message: String,
}

impl fmt::Display for BurgersFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ERROR {}: {}", self.check, self.message)
    }
}

/// The checks against the exact solution that a Burgers row's `properties` and Riemann solver
/// select: all five, for every row (the plan's "Checks").
#[must_use]
pub fn exact_checks(properties: &Properties, solver: RiemannSolver) -> [BurgersCheck; 5] {
    let (formal_order, method) = (properties.formal_order, properties.method);
    assert_eq!(properties.system, System::Burgers, "the properties are of Burgers' equation");
    assert!(formal_order >= 1, "a consistent scheme is at least first order");
    [
        BurgersCheck::MovedCorrectly,
        BurgersCheck::ShockPosition,
        BurgersCheck::TransonicRarefaction,
        BurgersCheck::Order { formal_order, method },
        BurgersCheck::ErrorCeiling { formal_order, method, solver },
    ]
}

/// Runs every check of [`exact_checks`] on the scheme `S`, and returns the failures, at most one
/// per check, in the order they ran.
#[must_use]
pub fn check_burgers_exact<S: BurgersScheme>(
    properties: &Properties,
    solver: RiemannSolver,
) -> Box<[BurgersFailure]> {
    let checks = exact_checks(properties, solver);
    let failures: Box<[BurgersFailure]> =
        checks.iter().filter_map(|&check| run_exact_check::<S>(check).err()).collect();
    for failure in &failures {
        assert!(!failure.message.contains('\n'), "a failure is one line: {failure}");
    }
    assert!(failures.len() <= checks.len(), "at most one failure per check");
    failures
}

/// Runs one check against the exact solution on the scheme `S`, over every run it reads,
/// stopping at its first failure.
///
/// # Errors
///
/// The [`BurgersFailure`] of the first run that fails the check, or that leaves a value that is
/// not finite.
pub fn run_exact_check<S: BurgersScheme>(check: BurgersCheck) -> Result<(), BurgersFailure> {
    let outcome = match check {
        BurgersCheck::MovedCorrectly => each_riemann_run::<S>(&RiemannProblem::ALL, check),
        BurgersCheck::ShockPosition => {
            each_riemann_run::<S>(&[RiemannProblem::One, RiemannProblem::Three], check)
        }
        BurgersCheck::TransonicRarefaction => {
            each_riemann_run::<S>(&[RiemannProblem::Two, RiemannProblem::Three], check)
        }
        BurgersCheck::Order { formal_order, method } => order::<S>(formal_order, method, check),
        BurgersCheck::ErrorCeiling { formal_order, .. } => {
            for sign in [Sign::Positive, Sign::Negative] {
                for cells in smooth_resolutions(formal_order) {
                    let run = Run::new(Profile::Smooth(sign), cells);
                    let averages =
                        evolve::<S>(&run).map_err(|message| BurgersFailure { check, message })?;
                    error_ceiling_verdict(check, &run, &averages)?;
                }
            }
            Ok(())
        }
    };
    if let Err(failure) = &outcome {
        assert_eq!(failure.check, check, "a check fails as itself");
        assert!(!failure.message.contains('\n'), "a failure is one line: {failure}");
    }
    outcome
}

/// Runs `check` on `S` for each of `problems` at every resolution of [`RESOLUTIONS`].
fn each_riemann_run<S: BurgersScheme>(
    problems: &[RiemannProblem],
    check: BurgersCheck,
) -> Result<(), BurgersFailure> {
    assert!(!problems.is_empty(), "{check} runs at least one problem");
    assert!(problems.len() <= RiemannProblem::ALL.len(), "three problems at most");
    for &problem in problems {
        for cells in RESOLUTIONS {
            let run = Run::new(Profile::Riemann(problem), cells);
            let averages =
                evolve::<S>(&run).map_err(|message| BurgersFailure { check, message })?;
            riemann_verdict(check, &run, &averages)?;
        }
    }
    Ok(())
}

/// The verdict of a Riemann problem's check on `averages`, the averages of `run` at its end
/// time.
pub(crate) fn riemann_verdict(
    check: BurgersCheck,
    run: &Run,
    averages: &[f64],
) -> Result<(), BurgersFailure> {
    let riemann = matches!(
        check,
        BurgersCheck::MovedCorrectly
            | BurgersCheck::ShockPosition
            | BurgersCheck::TransonicRarefaction
    );
    assert!(riemann, "{check} is no check of a Riemann problem");
    let Profile::Riemann(problem) = run.profile() else {
        unreachable!("{check} reads Riemann problems, not {:?}", run.profile());
    };
    let exact = run.exact();
    assert_eq!(exact.len(), run.cells().to_usize(), "an exact average per cell");
    let outcome = finite_and_sized(averages, run.cells()).and_then(|()| match check {
        BurgersCheck::MovedCorrectly => moved_correctly(run, averages, &exact),
        BurgersCheck::ShockPosition => shock_position(problem, averages),
        BurgersCheck::TransonicRarefaction => transonic(problem, averages, &exact),
        BurgersCheck::Order { .. } | BurgersCheck::ErrorCeiling { .. } => {
            unreachable!("{check} reads the smooth profile")
        }
    });
    outcome.map_err(|message| BurgersFailure {
        check,
        message: format!("{}: {message}", run.describe()),
    })
}

/// `Err` naming the first average that is not finite, or a wrong count of averages.
fn finite_and_sized(averages: &[f64], cells: CellCount) -> Result<(), String> {
    assert!(cells.value() > 0, "a run has cells");
    assert!(cells.value().is_power_of_two(), "a run's N is a power of two");
    if averages.len() != cells.to_usize() {
        return Err(format!("{} averages, not {}", averages.len(), cells.value()));
    }
    let found = (0_u32..).zip(averages).find(|(_, average)| !average.is_finite());
    if let Some((cell, average)) = found {
        return Err(format!("the average of cell {cell} is {average}"));
    }
    Ok(())
}

/// The L1 distance Σ |ūᵢ − v̄ᵢ| Δx over the cells of `window`, of two sets of finite averages
/// on the same N cells, with a compensated sum.
pub(crate) fn l1_distance_over(left: &[f64], right: &[f64], window: Window) -> f64 {
    assert_eq!(left.len(), right.len(), "the averages must be on the same cells");
    let cells = CellCount::from_usize(left.len()).value();
    let Window { first, count } = window;
    assert!(first < cells, "a window starts at one of the {cells} cells, not {first}");
    assert!(count <= cells, "a window of {count} cells fits in {cells}");
    // #[gamma::skip(iter.take_to_skip, reason = "without take, cycle() never ends")]
    let terms = left
        .iter()
        .zip(right)
        .cycle()
        .skip(CellCount::new(first).to_usize())
        .take(CellCount::new(count).to_usize())
        .map(|(left_average, right_average)| (left_average - right_average).abs());
    let distance = sum_compensated(terms) / f64::from(cells);
    assert!(distance >= 0.0, "an L1 distance is never negative, got {distance}");
    distance
}

/// The L1 distance over all N cells.
fn l1_distance(left: &[f64], right: &[f64]) -> f64 {
    assert_eq!(left.len(), right.len(), "the averages must be on the same cells");
    let cells = CellCount::from_usize(left.len()).value();
    assert!(cells > 0, "an L1 distance needs at least one cell");
    l1_distance_over(left, right, Window { first: 0, count: cells })
}

/// Moved correctly: the distance to the exact averages is at most
/// [`BURGERS_MOVED_CORRECTLY_RATIO`] of the initial averages' distance to them.
fn moved_correctly(run: &Run, averages: &[f64], exact: &[f64]) -> Result<(), String> {
    let initial = run.initial();
    let distance = l1_distance(averages, exact);
    let initial_distance = l1_distance(initial.averages(), exact);
    assert!(initial_distance > 0.0, "the exact solution differs from the initial data");
    assert!(distance.is_finite(), "the distance of finite averages is finite");
    if distance <= BURGERS_MOVED_CORRECTLY_RATIO * initial_distance {
        Ok(())
    } else {
        Err(format!(
            "L1 distance {distance:.3e} to the exact solution, above \
             {BURGERS_MOVED_CORRECTLY_RATIO} of the initial distance {initial_distance:.3e}",
        ))
    }
}

/// The waves of `problem` at the end time.
fn waves_at_end(problem: RiemannProblem) -> Waves {
    let (left, right) = problem.states();
    let waves = Waves::new(States { left, right }, END_TIME);
    assert_eq!(waves.time.to_bits(), END_TIME.to_bits(), "the waves at the end time");
    assert_eq!(waves.waves.len(), 3, "three waves meet [0, 1)");
    waves
}

/// A window of whole cells on the periodic line: `count` cells from cell `first` on, wrapping
/// at N.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    /// The first cell, below N.
    pub(crate) first: u32,
    /// The number of cells, at most N.
    pub(crate) count: u32,
}

/// An interval [`start`, `end`) of the line.
#[derive(Clone, Copy, Debug)]
struct Interval {
    /// The left end.
    start: f64,
    /// The right end, above the left.
    end: f64,
}

/// The window of `interval` on N cells: both ends are cell edges in [−1, 2], and `end` is above
/// `start` by at most 1.
fn window(interval: Interval, cells: u32) -> Window {
    let Interval { start, end } = interval;
    assert!(start < end, "a window [{start}, {end}) is not empty");
    assert!(end - start <= 1.0, "a window [{start}, {end}) fits in a period");
    let scale = f64::from(cells);
    let whole = |position: f64| {
        let scaled = position * scale;
        let found = (-i64::from(cells)..=2 * i64::from(cells)).find(|&candidate| {
            f64::from(i32::try_from(candidate).expect("below 2³¹")).to_bits() == scaled.to_bits()
        });
        found.unwrap_or_else(|| panic!("x = {position} is a cell edge at N = {cells}"))
    };
    let (low, high) = (whole(start), whole(end));
    let first = u32::try_from(low.rem_euclid(i64::from(cells))).expect("below N");
    let count = u32::try_from(high - low).expect("a window holds at most N cells");
    Window { first, count }
}

/// The shock's wave of `problem`: the one from x = ½ for problems 1 and 3.
fn shock_wave(problem: RiemannProblem) -> (Waves, Wave) {
    let waves = waves_at_end(problem);
    let [_, shock, _] = waves.waves;
    assert!(shock.is_shock(), "problem {} has a shock at ½", problem.number());
    assert!(shock.left + shock.right > 0.0, "the shock at ½ moves right");
    (waves, shock)
}

/// The window round the shock of `problem` at the end time: from midway between the wave before
/// it and the shock to midway between the shock and the wave after it, in the constant states.
fn shock_window(problem: RiemannProblem) -> Interval {
    let (waves, shock) = shock_wave(problem);
    let [before, _, after] = waves.waves;
    let (position, _) = shock.ends(END_TIME);
    let start = before.ends(END_TIME).1.midpoint(position);
    let end = position.midpoint(after.ends(END_TIME).0);
    assert!(start < position, "the window starts before the shock");
    assert!(position < end, "the window ends after the shock");
    Interval { start, end }
}

/// The shock position: x̂ = (M + `u_L` `x_l` − `u_R` `x_r`)/(`u_L` − `u_R`), with M the mass of
/// `averages` in the shock's window [`x_l`, `x_r`], within [`BURGERS_SHOCK_POSITION_TOLERANCE`] Δx
/// of the Rankine–Hugoniot position.
fn shock_position(problem: RiemannProblem, averages: &[f64]) -> Result<(), String> {
    let (_, shock) = shock_wave(problem);
    let cells = CellCount::from_usize(averages.len()).value();
    let interval = shock_window(problem);
    let Interval { start, end } = interval;
    let Window { first, count } = window(interval, cells);
    assert!(count < cells, "the window holds only the shock's neighbourhood");
    assert!(shock.left > shock.right, "a shock is compressive");
    // #[gamma::skip(iter.take_to_skip, reason = "without take, cycle() never ends")]
    let mass = sum_compensated(
        averages
            .iter()
            .cycle()
            .skip(CellCount::new(first).to_usize())
            .take(CellCount::new(count).to_usize())
            .copied(),
    ) / f64::from(cells);
    let estimate = (mass + shock.left * start - shock.right * end) / (shock.left - shock.right);
    let (exact, _) = shock.ends(END_TIME);
    let spacing = 1.0 / f64::from(cells);
    let error = estimate - exact;
    if error.abs() <= BURGERS_SHOCK_POSITION_TOLERANCE * spacing {
        Ok(())
    } else {
        Err(format!(
            "the window [{start}, {end}) places the shock at {estimate:.5}, {:.3} cells from its \
             Rankine–Hugoniot position {exact}, more than {BURGERS_SHOCK_POSITION_TOLERANCE}",
            error / spacing,
        ))
    }
}

/// The transonic wave of `problem`: the one from x = ½ for problem 2, from x = 0 for problem 3.
pub(crate) fn transonic_wave(problem: RiemannProblem) -> Wave {
    let [from_zero, from_half, _] = waves_at_end(problem).waves;
    let wave = match problem {
        RiemannProblem::Two => from_half,
        RiemannProblem::Three => from_zero,
        RiemannProblem::One => unreachable!("problem 1 has no transonic rarefaction"),
    };
    assert!(wave.left < 0.0, "a transonic rarefaction starts below the sonic point");
    assert!(wave.right > 0.0, "a transonic rarefaction ends above the sonic point");
    wave
}

/// The transonic check: over the fan and [`TRANSONIC_MARGIN_CELLS`] either side, the distance to
/// the exact averages is at most [`BURGERS_TRANSONIC_RATIO`] of the unopened jump's.
fn transonic(problem: RiemannProblem, averages: &[f64], exact: &[f64]) -> Result<(), String> {
    let wave = transonic_wave(problem);
    let cells = CellCount::from_usize(averages.len()).value();
    let margin = f64::from(TRANSONIC_MARGIN_CELLS) / f64::from(cells);
    let (fan_start, fan_end) = wave.ends(END_TIME);
    let interval = Interval { start: fan_start - margin, end: fan_end + margin };
    let fan = window(interval, cells);
    assert!(fan.count < cells, "the fan's window is shorter than the period");
    // The jump held in place over the window: each cell, at its position in the window's own
    // period [start, start + 1), takes u_L left of the origin and u_R right of it, so that a cell
    // past the fan's head keeps u_R. Cells outside the window are not read.
    let jump: Box<[f64]> = (0..cells)
        .map(|cell| {
            // #[gamma::skip(literal.float_to_zero, reason = "it is compared only with cell edges")]
            let middle = (f64::from(cell) + 0.5) / f64::from(cells);
            // #[gamma::skip(relational.lt_to_le, relational.ge_to_gt, reason = "no tie occurs")]
            let position = if
            // #[gamma::skip(cond.always_false, reason = "no cell read lies there")]
            middle < interval.start {
                // #[gamma::skip(arith.add_to_mul, arith.add_to_sub, reason = "not read")]
                // #[gamma::skip(literal.float_negate, literal.float_to_zero, reason = "not read")]
                middle + 1.0
            } else if middle >= interval.start + 1.0 {
                middle - 1.0
            } else {
                middle
            };
            // #[gamma::skip(relational.lt_to_le, reason = "no middle is an edge")]
            if position < wave.origin { wave.left } else { wave.right }
        })
        .collect();
    let distance = l1_distance_over(averages, exact, fan);
    let jump_distance = l1_distance_over(&jump, exact, fan);
    assert!(jump_distance > 0.0, "the fan differs from the jump");
    if distance <= BURGERS_TRANSONIC_RATIO * jump_distance {
        Ok(())
    } else {
        Err(format!(
            "L1 distance {distance:.3e} over the fan and {TRANSONIC_MARGIN_CELLS} cells either \
             side, above {BURGERS_TRANSONIC_RATIO} of the unopened jump's {jump_distance:.3e}",
        ))
    }
}

/// The resolutions of the smooth runs of `formal_order`.
fn smooth_resolutions(formal_order: u8) -> [u32; 3] {
    assert!(formal_order >= 1, "a consistent scheme is at least first order");
    let resolutions = if formal_order == 2 { RESOLUTIONS_ORDER_TWO } else { RESOLUTIONS };
    assert!(resolutions.is_sorted(), "the resolutions increase");
    resolutions
}

/// The observed order on the smooth profile and its negation: on the finest pair,
/// `e_coarse` ≥ 2^(p − δ) `e_fine`, which says that the observed order is at least p − δ.
fn order<S: BurgersScheme>(
    formal_order: u8,
    method: Method,
    check: BurgersCheck,
) -> Result<(), BurgersFailure> {
    // An exhaustive match: a formal order and method with no ratio here have no check, and fail.
    let least_ratio = match (formal_order, method) {
        (1, Method::DonorCellForwardEuler) => ERROR_RATIO_FIRST_ORDER,
        (2, Method::Plm { limiter: Limiter::Minmod, .. }) => ERROR_RATIO_SECOND_ORDER_MINMOD,
        (2, Method::Plm { .. }) => ERROR_RATIO_SECOND_ORDER,
        (other, _) => {
            let message =
                format!("no observed-order reference for formal order {other} with {method}");
            return Err(BurgersFailure { check, message });
        }
    };
    assert!(least_ratio > 1.0, "an order above 0 means the error falls");
    assert!(matches!(check, BurgersCheck::Order { .. }), "the order check fails as itself");
    for sign in [Sign::Positive, Sign::Negative] {
        let errors = smooth_errors::<S>(sign, formal_order)
            .map_err(|message| BurgersFailure { check, message })?;
        let [.., (coarse_cells, coarse), (fine_cells, fine)] = errors;
        if coarse < least_ratio * fine {
            let message = format!(
                "{}: L1 errors {coarse:.3e} on {coarse_cells} cells and {fine:.3e} on \
                 {fine_cells}: their ratio is below 2^(p − δ) = {least_ratio}",
                Profile::Smooth(sign).label(),
            );
            return Err(BurgersFailure { check, message });
        }
    }
    Ok(())
}

/// The smooth profile's L1 errors against the exact averages at the resolutions of
/// `formal_order`, coarsest first.
pub(crate) fn smooth_errors<S: BurgersScheme>(
    sign: Sign,
    formal_order: u8,
) -> Result<[(u32, f64); 3], String> {
    let resolutions = smooth_resolutions(formal_order);
    // #[gamma::skip(literal.int_increment, literal.float_to_one, reason = "the loop sets all")]
    let mut errors = [(0, 0.0); 3];
    for (slot, cells) in errors.iter_mut().zip(resolutions) {
        let run = Run::new(Profile::Smooth(sign), cells);
        let averages = evolve::<S>(&run)?;
        let exact = run.exact();
        // #[gamma::skip(try.propagate_to_unwrap, reason = "evolve has checked both")]
        finite_and_sized(&averages, run.cells())
            .map_err(|message| format!("{}: {message}", run.describe()))?;
        *slot = (cells, l1_distance(&averages, &exact));
    }
    assert!(errors.iter().all(|&(cells, _)| cells > 0), "every resolution ran");
    assert!(errors.iter().all(|&(_, error)| error >= 0.0), "an L1 error is never negative");
    Ok(errors)
}

/// The error ceiling of a row on N cells: [`ERROR_CEILING_FACTOR`] times the derived leading
/// error for order 1, and the measured coefficient of Δx² for order 2, or none.
pub(crate) fn error_ceiling(
    formal_order: u8,
    method: Method,
    solver: RiemannSolver,
    cells: u32,
) -> Option<f64> {
    assert!(cells > 0, "the ceiling needs cells");
    let spacing = 1.0 / f64::from(cells);
    let ceiling = match (formal_order, method) {
        (1, Method::DonorCellForwardEuler) => {
            ERROR_CEILING_FACTOR * BURGERS_ORDER_ONE_ERROR_COEFFICIENT * spacing
        }
        (2, Method::Plm { limiter, integrator }) => {
            measured_coefficient(limiter, solver, integrator) * spacing * spacing
        }
        _ => return None,
    };
    assert!(ceiling > 0.0, "a ceiling is positive, got {ceiling}");
    Some(ceiling)
}

/// The measured order-2 ceiling of PLM with `limiter`, `solver` and `integrator`, as the
/// coefficient of Δx² (ADR-20261215-2128).
pub(crate) fn measured_coefficient(
    limiter: Limiter,
    solver: RiemannSolver,
    integrator: SspRungeKutta,
) -> f64 {
    use RiemannSolver::{Exact, Hlle, Llf};
    use SspRungeKutta::{Three, Two};
    let coefficient = match (limiter, solver, integrator) {
        (Limiter::Minmod, Llf, Two) => ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK2,
        (Limiter::Minmod, Llf, Three) => ERROR_CEILING_BURGERS_PLM_MINMOD_LLF_SSP_RK3,
        (Limiter::Minmod, Hlle, Two) => ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK2,
        (Limiter::Minmod, Hlle, Three) => ERROR_CEILING_BURGERS_PLM_MINMOD_HLLE_SSP_RK3,
        (Limiter::Minmod, Exact, Two) => ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK2,
        (Limiter::Minmod, Exact, Three) => ERROR_CEILING_BURGERS_PLM_MINMOD_EXACT_SSP_RK3,
        (Limiter::VanLeer, Llf, Two) => ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK2,
        (Limiter::VanLeer, Llf, Three) => ERROR_CEILING_BURGERS_PLM_VAN_LEER_LLF_SSP_RK3,
        (Limiter::VanLeer, Hlle, Two) => ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK2,
        (Limiter::VanLeer, Hlle, Three) => ERROR_CEILING_BURGERS_PLM_VAN_LEER_HLLE_SSP_RK3,
        (Limiter::VanLeer, Exact, Two) => ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK2,
        (Limiter::VanLeer, Exact, Three) => ERROR_CEILING_BURGERS_PLM_VAN_LEER_EXACT_SSP_RK3,
        (Limiter::MonotonizedCentral, Llf, Two) => ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK2,
        (Limiter::MonotonizedCentral, Llf, Three) => ERROR_CEILING_BURGERS_PLM_MC_LLF_SSP_RK3,
        (Limiter::MonotonizedCentral, Hlle, Two) => ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK2,
        (Limiter::MonotonizedCentral, Hlle, Three) => ERROR_CEILING_BURGERS_PLM_MC_HLLE_SSP_RK3,
        (Limiter::MonotonizedCentral, Exact, Two) => ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK2,
        (Limiter::MonotonizedCentral, Exact, Three) => ERROR_CEILING_BURGERS_PLM_MC_EXACT_SSP_RK3,
    };
    assert!(coefficient > 0.0, "a measured ceiling is positive");
    // #[gamma::skip(arith.mul_to_add, arith.mul_to_div, reason = "every ceiling is above both")]
    let fromm = ERROR_CEILING_FACTOR * BURGERS_FROMM_ERROR_COEFFICIENT_SSP_RK3;
    assert!(coefficient > fromm, "a limiter errs more than Fromm's unlimited slope");
    coefficient
}

/// The verdict of the error ceiling `check` on one smooth run's `averages` at its end time.
fn error_ceiling_verdict(
    check: BurgersCheck,
    run: &Run,
    averages: &[f64],
) -> Result<(), BurgersFailure> {
    let BurgersCheck::ErrorCeiling { formal_order, method, solver } = check else {
        unreachable!("the verdict of the error ceiling, not of {check}");
    };
    let fail = |message: String| BurgersFailure {
        check,
        message: format!("{}: {message}", run.describe()),
    };
    assert!(matches!(run.profile(), Profile::Smooth(_)), "the ceiling reads the smooth profile");
    let cells = run.cells().value();
    if !smooth_resolutions(formal_order).contains(&cells) {
        return Err(fail(format!("no ceiling of formal order {formal_order} at N = {cells}")));
    }
    let Some(ceiling) = error_ceiling(formal_order, method, solver, cells) else {
        return Err(fail(format!(
            "no error ceiling for formal order {formal_order} with {method}"
        )));
    };
    let exact = run.exact();
    finite_and_sized(averages, run.cells()).map_err(fail)?;
    let error = l1_distance(averages, &exact);
    assert!(ceiling < 1.0, "a ceiling is far below the profile's size");
    if error <= ceiling {
        Ok(())
    } else {
        Err(fail(format!("L1 error {error:.3e}, above the ceiling {ceiling:.3e}")))
    }
}

/// The transonic check on `averages`, the averages at the end time of `run`, one of the runs of
/// the transonic Riemann problems 2 and 3, under the threshold the check uses.
///
/// # Errors
///
/// A [`BurgersCheck::TransonicRarefaction`] failure if the fan has not opened.
///
/// # Panics
///
/// If `run` is not a run of problem 2 or 3.
pub fn transonic_rarefaction_on_averages(
    run: &Run,
    averages: &[f64],
) -> Result<(), BurgersFailure> {
    let transonic =
        matches!(run.profile(), Profile::Riemann(RiemannProblem::Two | RiemannProblem::Three));
    assert!(
        transonic,
        "the transonic check reads Riemann problems 2 and 3, not {:?}",
        run.profile()
    );
    let verdict = riemann_verdict(BurgersCheck::TransonicRarefaction, run, averages);
    if let Err(failure) = &verdict {
        assert_eq!(failure.check, BurgersCheck::TransonicRarefaction, "it fails as itself");
    }
    verdict
}

/// The error ceiling of the row with `properties` and `solver` on `averages`.
///
/// The averages are those at the end time of `run`, one of the smooth runs at a resolution of
/// the row's formal order, and the ceiling is the one the check uses.
///
/// # Errors
///
/// A [`BurgersCheck::ErrorCeiling`] failure if the error is above the ceiling, the row has no
/// ceiling, or the run's resolution is not one of its order's.
///
/// # Panics
///
/// If `run` is not a run of the smooth profile.
pub fn error_ceiling_on_averages(
    properties: &Properties,
    solver: RiemannSolver,
    run: &Run,
    averages: &[f64],
) -> Result<(), BurgersFailure> {
    let (formal_order, method) = (properties.formal_order, properties.method);
    assert_eq!(properties.system, System::Burgers, "the properties are of Burgers' equation");
    assert!(formal_order >= 1, "a consistent scheme is at least first order");
    let check = BurgersCheck::ErrorCeiling { formal_order, method, solver };
    let verdict = error_ceiling_verdict(check, run, averages);
    if let Err(failure) = &verdict {
        assert_eq!(failure.check, check, "the error ceiling fails as itself");
    }
    verdict
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod edge_tests;
