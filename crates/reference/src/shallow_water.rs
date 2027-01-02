//! Exact cell averages of the Riemann problems and of the smooth solutions ([`smooth`]) of the
//! shallow water equations, and the checks against them (ADR-0007).
//!
//! The Riemann problems are those of `docs/exec-plans/active/m3-shallow-water/plan.md` (The
//! references), each a [`RiemannProblem`]: two states of water over the flat bed b = 0 on [0, 1],
//! with g = 9.8, parted at x₀, with outflow boundaries, run until its end time, before any wave
//! reaches a boundary. Each [`Run`] steps at the Courant number
//! `crate::thresholds::COURANT_NUMBER`.
//!
//! The exact averages are computed with arithmetic only (`exact`). Their anchor is Tables 10 to 12
//! of Toro, Müller and Siviglia (arXiv:2005.04898): the star states and the outer wave speeds of
//! five tests, four of which are problems here. The checks against the averages, each a
//! [`ShallowWaterCheck`] that fails with one `ERROR` line:
//!
//! - **moved correctly:** on every problem at N = 32, 64 and 128, the L1 distance to the exact
//!   averages, summed over the four variables, is at most
//!   `crate::thresholds::SHALLOW_WATER_MOVED_CORRECTLY_RATIO` of the initial averages' distance to
//!   them;
//! - **the shock position:** on the problems of [`ISOLATED_SHOCKS`], the integrals of h and hu over
//!   a window round the shock that moves right each place it within
//!   `crate::thresholds::SHALLOW_WATER_SHOCK_POSITION_TOLERANCE` cells of where the exact solution
//!   has it;
//! - **outflow,** for a row that declares outflow boundaries: the dam break and its mirror image
//!   run to t = ¼, past the times at which the rarefaction's head, at 0.160, and the shock, at
//!   0.166, leave the domain. The L1 distance to the exact solution on the whole line, read on [0,
//!   1], is at most `crate::thresholds::SHALLOW_WATER_OUTFLOW_RATIO` of the initial averages'
//!   distance to it. The shock leaves through the face at x = 1, and its mirror image through the
//!   one at x = 0, so each face has a shock to pass.
//!
//! The observed order and the error ceiling are checked on smooth solutions of their own
//! ([`smooth`]), two of them over a bed that is not flat. So the checks of a row against exact
//! solutions are those of [`exact_checks`], [`smooth::smooth_checks`] and [`smooth::bed_checks`],
//! and [`ShallowWaterCheck::TransverseMomentum`], which every row runs beside the last
//! (`crossflow`). The Riemann problems have no measured L1 ceiling and no rate bound
//! (the plan's open question 7).
//!
//! Moved correctly is also public on averages, [`moved_correctly_on_averages`], so that a test can
//! apply it to a program's own output of one of these runs.
//!
//! A scheme reaches the checks through shallow water's contract, [`ShallowWaterScheme`], which they
//! drive one step at a time as the generic checks do (`crate::checks`). The generic checks and the
//! boundary checks, which [`checks`] lists, run on [`cases`], but for the lake at rest, which has
//! lakes of its own. Rotation runs also on the steady flow over a bump of [`smooth`], without and
//! with a transverse velocity (`crossflow`), since the beds of the cases are flat.

pub(crate) mod bed;
pub(crate) mod crossflow;
pub(crate) mod exact;
pub mod smooth;
pub(crate) mod waves;

#[cfg(test)]
pub(crate) mod controls;
#[cfg(test)]
pub(crate) mod plm;

use core::fmt;

use base::index::CellCount;
use exact::{GRAVITY, Riemann, Solution, State, component, exact_cell_averages};
use smooth::SmoothWave;

use crate::checks::invariants::sum_compensated;
use crate::checks::shallow_water::SteppedShallowWater;
use crate::checks::{Case, Check, boundary_checks, run as run_to_end, select};
use crate::contract::{
    Axis, Boundary, Courant, Method, Properties, ShallowWaterInitial, ShallowWaterProblem,
    ShallowWaterScheme, ShallowWaterVariable, System, shallow_water_row,
};
use crate::thresholds::{
    COURANT_NUMBER, SHALLOW_WATER_MOVED_CORRECTLY_RATIO, SHALLOW_WATER_OUTFLOW_RATIO,
    SHALLOW_WATER_SHOCK_POSITION_TOLERANCE,
};

/// The resolutions of every run.
pub const RESOLUTIONS: [u32; 3] = [32, 64, 128];

/// The end time of the outflow check's runs.
pub(crate) const OUTFLOW_END_TIME: f64 = 0.25;

/// The problems whose shock that moves right is checked for its position.
///
/// The sheared dam break has the dam break's depth and normal velocity, so its shock is the same
/// one. The shocks that move left are not checked: that of the two shocks has a small jump of hu,
/// and the state behind the near-dry bore's is only 0.07 wide, so donor cell smears it. Moved
/// correctly covers both problems.
pub const ISOLATED_SHOCKS: [RiemannProblem; 2] =
    [RiemannProblem::DamBreak, RiemannProblem::TwoShocks];

/// One of the plan's Riemann problems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiemannProblem {
    /// Still water of two depths, 1 and 0.7: a rarefaction and a shock.
    DamBreak,
    /// Deep water released onto a depth of 0.001: a strong shock that moves left, and a rarefaction
    /// with a sonic point.
    NearDryBore,
    /// Fast water that runs into still water: two shocks.
    TwoShocks,
    /// Water that parts: two rarefactions that leave a shallow middle.
    TwoRarefactions,
    /// The dam break with transverse velocities that jump at the contact.
    ShearedDamBreak,
}

impl RiemannProblem {
    /// Every problem.
    pub const ALL: [Self; 5] = [
        Self::DamBreak,
        Self::NearDryBore,
        Self::TwoShocks,
        Self::TwoRarefactions,
        Self::ShearedDamBreak,
    ];

    /// The problem's name in an `ERROR` line.
    #[must_use]
    pub fn label(self) -> &'static str {
        let label = match self {
            Self::DamBreak => "dam break",
            Self::NearDryBore => "near-dry bore",
            Self::TwoShocks => "two shocks",
            Self::TwoRarefactions => "two rarefactions",
            Self::ShearedDamBreak => "sheared dam break",
        };
        assert!(!label.is_empty(), "a problem has a name");
        label
    }

    /// The time t at which every run of the problem ends.
    #[must_use]
    pub fn end_time(self) -> f64 {
        let time = match self {
            Self::DamBreak | Self::TwoShocks | Self::ShearedDamBreak => 0.1,
            Self::NearDryBore => 0.08,
            Self::TwoRarefactions => 0.05,
        };
        assert!(time > 0.0, "a run moves the data");
        time
    }

    /// The states on both sides and where they meet: (h, u), and v for the sheared dam break.
    pub(crate) fn riemann(self) -> Riemann {
        let water = |[depth, normal]: [f64; 2]| State { depth, velocity: [normal, 0.0] };
        let (states, origin) = match self {
            Self::DamBreak | Self::ShearedDamBreak => ([[1.0, 0.0], [0.7, 0.0]], 0.5),
            Self::NearDryBore => ([[0.001, 0.0], [1.0, 0.0]], 0.6),
            Self::TwoShocks => ([[1.0, 3.0], [0.5, 0.0]], 0.4),
            Self::TwoRarefactions => ([[1.0, -5.0], [1.0, 5.0]], 0.5),
        };
        let [mut left, mut right] = states.map(water);
        if self == Self::ShearedDamBreak {
            left.velocity = [0.0, 0.5];
            right.velocity = [0.0, -0.25];
        }
        assert_ne!(left, right, "the states differ");
        assert!((0.0..1.0).contains(&origin), "the jump lies in the domain");
        Riemann { left, right, origin }
    }

    /// The problem as the checks run it.
    pub(crate) fn flow(self) -> Flow {
        Flow { label: self.label(), riemann: self.riemann(), end_time: self.end_time() }
    }
}

/// A Riemann problem run to an end time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Flow {
    /// The problem's name in an `ERROR` line.
    label: &'static str,
    /// The states.
    pub(crate) riemann: Riemann,
    /// The end time.
    pub(crate) end_time: f64,
}

impl Flow {
    /// The runs of the outflow check: the dam break and its mirror image about x = ½, to
    /// [`OUTFLOW_END_TIME`].
    pub(crate) fn past_the_ends() -> [Self; 2] {
        let Riemann { left, right, origin } = RiemannProblem::DamBreak.riemann();
        assert_eq!(origin.to_bits(), 0.5_f64.to_bits(), "the dam stands on the mirror's axis");
        assert!(OUTFLOW_END_TIME > RiemannProblem::DamBreak.end_time(), "they outlast its run");
        let mirrored = Riemann { left: right.mirrored(), right: left.mirrored(), origin };
        let runs =
            [("dam break", Riemann { left, right, origin }), ("mirrored dam break", mirrored)];
        runs.map(|(label, riemann)| Self { label, riemann, end_time: OUTFLOW_END_TIME })
    }

    /// The initial averages on `cells` cells with the given boundaries.
    pub(crate) fn initial(&self, cells: CellCount, boundary: Boundary) -> ShallowWaterInitial {
        assert!(cells.value() >= 32, "the coarsest run has 32 cells");
        ShallowWaterInitial::new(GRAVITY, boundary, exact_cell_averages(self.riemann, cells, 0.0))
    }

    /// The exact averages at the end time.
    pub(crate) fn exact(&self, cells: CellCount) -> [Box<[f64]>; 4] {
        assert!(cells.value() >= 32, "the coarsest run has 32 cells");
        assert!(self.end_time > 0.0, "a run moves the data");
        exact_cell_averages(self.riemann, cells, self.end_time)
    }

    /// The run on `cells` cells in an `ERROR` line.
    fn describe(&self, cells: CellCount) -> String {
        assert!(self.end_time > 0.0, "a run moves the data");
        let line = format!("{}, N = {}, t = {}, along x", self.label, cells.value(), self.end_time);
        assert!(!line.contains('\n'), "a run is described on one line");
        line
    }

    /// The averages at the end time of a new scheme `S` with outflow boundaries, which the
    /// contract's driver steps one step at a time, as it does for the generic checks
    /// (`crate::checks`): the four variables one after another in the order of
    /// [`ShallowWaterVariable::ALL`].
    ///
    /// # Errors
    ///
    /// The message of the `ERROR` line if a step leaves a value that is not finite or a depth that
    /// is not positive.
    pub(crate) fn evolve<S: ShallowWaterScheme>(
        &self,
        cells: CellCount,
    ) -> Result<Box<[f64]>, String> {
        let initial = self.initial(cells, Boundary::Outflow);
        let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), &initial);
        let finished = run_to_end::<SteppedShallowWater<S>>(
            &problem,
            self.end_time,
            Check::Finite,
            self.label,
        )
        .map_err(|failure| failure.message)?;
        assert!(finished.steps > 0, "a run takes at least one step");
        assert_eq!(finished.averages.len(), 4 * cells.to_usize(), "a run keeps its cells");
        Ok(finished.averages)
    }

    /// The distances to the exact averages at the end time of `averages` and of the initial ones,
    /// in that order.
    pub(crate) fn distances(&self, cells: CellCount, averages: [&[f64]; 4]) -> [f64; 2] {
        let exact = self.exact(cells);
        let initial = self.initial(cells, Boundary::Outflow);
        let exact_rows = exact.each_ref().map(|row| &**row);
        let start =
            l1_distance(ShallowWaterVariable::ALL.map(|row| initial.averages(row)), exact_rows);
        let distance = l1_distance(averages, exact_rows);
        assert!(start > 0.0, "the exact solution differs from the initial data");
        assert!(distance.is_finite(), "the distance of finite averages is finite");
        [distance, start]
    }

    /// `Err` naming the distance, if that of `averages` to the exact ones is above `ratio` of the
    /// initial averages'.
    fn near_exact(
        &self,
        cells: CellCount,
        averages: [&[f64]; 4],
        ratio: f64,
    ) -> Result<(), String> {
        assert!(ratio > 0.0, "a scheme errs");
        assert!(ratio < 1.0, "a scheme that keeps its data fails");
        let [distance, start] = self.distances(cells, averages);
        if distance <= ratio * start {
            Ok(())
        } else {
            Err(format!(
                "L1 distance {distance:.3e} to the exact solution over h, hu, hv and b, above \
                 {ratio} of the initial distance {start:.3e}",
            ))
        }
    }
}

/// One run that the checks make: a Riemann problem on N cells of [0, 1], along x, with outflow
/// boundaries, from t = 0 to the problem's end time, at the Courant number
/// `crate::thresholds::COURANT_NUMBER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// The problem.
    problem: RiemannProblem,
    /// The cell count N, one of [`RESOLUTIONS`].
    cells: u32,
}

impl Run {
    /// A run of `problem` on `cells` cells, one of [`RESOLUTIONS`], on which the thresholds are
    /// derived.
    #[must_use]
    pub fn new(problem: RiemannProblem, cells: u32) -> Self {
        assert!(RESOLUTIONS.contains(&cells), "the checks run at N = 32, 64 or 128, not {cells}");
        assert!(problem.end_time() > 0.0, "a run moves the data");
        Self { problem, cells }
    }

    /// The problem.
    #[must_use]
    pub fn problem(self) -> RiemannProblem {
        self.problem
    }

    /// The number of cells N; Δx = 1/N.
    #[must_use]
    pub fn cells(self) -> CellCount {
        assert!(self.cells.is_power_of_two(), "N is a power of two");
        assert!(self.cells >= 32, "the coarsest run has 32 cells");
        CellCount::new(self.cells)
    }

    /// The end time.
    #[must_use]
    pub fn end_time(self) -> f64 {
        self.problem.end_time()
    }

    /// The initial cell averages, cell i over [i/N, (i + 1)/N), with g and the boundaries.
    #[must_use]
    pub fn initial(self) -> ShallowWaterInitial {
        self.problem.flow().initial(self.cells(), Boundary::Outflow)
    }
}

/// The cases of the generic and the boundary checks for shallow water ([`checks`]), each at N = 32,
/// 64 and 128.
///
/// They are every Riemann problem with outflow boundaries to its end time and, for translation
/// invariance, the sheared dam break with periodic ones, whose jump at x = 0 is the reversed
/// problem.
#[must_use]
pub fn cases() -> Box<[Case<ShallowWaterInitial>]> {
    let start = |label: &'static str, flow: Flow, boundary: Boundary| {
        let initials = RESOLUTIONS.map(|cells| flow.initial(CellCount::new(cells), boundary));
        Case::new(label, flow.end_time, initials.into())
    };
    let sheared = RiemannProblem::ShearedDamBreak.flow();
    let periodic = start("periodic dam break", sheared, Boundary::Periodic);
    let cases: Box<[Case<ShallowWaterInitial>]> = RiemannProblem::ALL
        .into_iter()
        .map(|problem| start(problem.label(), problem.flow(), Boundary::Outflow))
        .chain([periodic])
        .collect();
    assert_eq!(cases.len(), RiemannProblem::ALL.len() + 1, "one case is periodic");
    for case in &cases {
        let named = cases.iter().filter(|other| other.label() == case.label()).count();
        assert_eq!(named, 1, "the label {} names one case, as its ERROR lines do", case.label());
    }
    cases
}

/// Every check of `crate::checks` that `properties` imply for the shallow water equations: the
/// generic ones ([`select`]) on [`cases`], and those of each boundary type ([`boundary_checks`]).
///
/// The checks against the exact solution are of a type of their own ([`exact_checks`]).
#[must_use]
pub fn checks(properties: &Properties) -> Box<[Check]> {
    assert_eq!(properties.system, System::ShallowWater, "the properties are of shallow water");
    let (generic, boundaries) = (select(properties), boundary_checks(properties));
    let all: Box<[Check]> = generic.iter().chain(boundaries.iter()).copied().collect();
    for (position, check) in all.iter().enumerate() {
        assert!(!all.iter().take(position).any(|earlier| earlier == check), "{check} runs once");
    }
    all
}

/// The Riemann solver of a shallow water row, between the states of hydrostatic reconstruction,
/// which picks its error ceilings ([`smooth`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiemannSolver {
    /// Local Lax–Friedrichs, with the larger magnitude of the two bounds on the fan.
    Llf,
    /// HLLE, with the bounds on the fan.
    Hlle,
    /// HLLC: HLLE's fluxes of the depth and the normal momentum, and the transverse velocity from
    /// the side that the water comes from.
    Hllc,
}

/// A check of a shallow water scheme against the exact solution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShallowWaterCheck {
    /// The Riemann problems' averages are near their exact ones.
    MovedCorrectly,
    /// The shocks of [`ISOLATED_SHOCKS`] lie at their Rankine–Hugoniot positions.
    ShockPosition,
    /// The dam break and its mirror image are near the exact solution on the whole line once their
    /// shock and the head of their rarefaction have left through the outflow boundaries.
    Outflow,
    /// On a smooth solution, the error falls as fast as the formal order claims, up to δ.
    Order {
        /// The solution.
        wave: SmoothWave,
        /// The formal order the row claims.
        formal_order: u8,
        /// The scheme's family, which sets δ.
        method: Method,
    },
    /// On a smooth solution, the error is under the row's ceiling.
    ErrorCeiling {
        /// The solution.
        wave: SmoothWave,
        /// The formal order the row claims.
        formal_order: u8,
        /// The scheme's family.
        method: Method,
        /// The Riemann solver, which with the method picks the ceiling.
        solver: RiemannSolver,
    },
    /// On the steady flow over a bump with a uniform transverse velocity v, the error of hv is at
    /// most `crate::thresholds::ERROR_CEILING_FACTOR` times v times that of h (`crossflow`).
    TransverseMomentum,
}

impl ShallowWaterCheck {
    /// The name of the check in an `ERROR` line.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::MovedCorrectly => "moved-correctly",
            Self::ShockPosition => "shock-position",
            Self::Outflow => "outflow",
            Self::Order { .. } => "order",
            Self::ErrorCeiling { .. } => "error-ceiling",
            Self::TransverseMomentum => "transverse-momentum",
        };
        assert!(
            name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "a check's name is one greppable kebab-case word: {name}",
        );
        name
    }

    /// The smooth solution whose runs the check reads, if it reads any. The transverse momentum's
    /// has runs of its own (`crossflow`).
    fn wave(self) -> Option<SmoothWave> {
        match self {
            Self::Order { wave, .. } | Self::ErrorCeiling { wave, .. } => Some(wave),
            Self::MovedCorrectly
            | Self::ShockPosition
            | Self::Outflow
            | Self::TransverseMomentum => None,
        }
    }

    /// The problems whose runs, each a [`Run`], the check reads. Outflow has runs of its own
    /// ([`Flow::past_the_ends`]), and so have the checks on the smooth waves
    /// ([`smooth::SmoothRun`]) and the transverse momentum's (`crossflow`).
    fn problems(self) -> &'static [RiemannProblem] {
        let problems: &[RiemannProblem] = match self {
            Self::MovedCorrectly => &RiemannProblem::ALL,
            Self::ShockPosition => &ISOLATED_SHOCKS,
            Self::Outflow
            | Self::Order { .. }
            | Self::ErrorCeiling { .. }
            | Self::TransverseMomentum => {
                unreachable!("{self} reads runs of its own")
            }
        };
        assert!(!problems.is_empty(), "{self} runs at least one problem");
        problems
    }
}

impl fmt::Display for ShallowWaterCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A failed check of a shallow water scheme: which check, and what it saw. Its `Display` is the one
/// `ERROR` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShallowWaterFailure {
    /// The check that failed.
    pub check: ShallowWaterCheck,
    /// The run and the values that failed it, on one line.
    pub message: String,
}

impl fmt::Display for ShallowWaterFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ERROR {}: {}", self.check, self.message)
    }
}

/// The checks against the exact Riemann solutions that a shallow water row's `properties` select:
/// all three, for every row.
///
/// Those on the smooth solutions are [`smooth::smooth_checks`]'s and
/// [`smooth::bed_checks`]'s.
///
/// # Panics
///
/// If the row does not declare outflow boundaries, which the Riemann problems need: a row that
/// could not run them is refused rather than left without these checks.
#[must_use]
pub fn exact_checks(properties: &Properties) -> [ShallowWaterCheck; 3] {
    assert_eq!(properties.system, System::ShallowWater, "the properties are of shallow water");
    assert!(
        properties.boundaries.contains(&Boundary::Outflow),
        "ERROR properties: a shallow water row declares outflow boundaries, which its checks run \
         with",
    );
    [
        ShallowWaterCheck::MovedCorrectly,
        ShallowWaterCheck::ShockPosition,
        ShallowWaterCheck::Outflow,
    ]
}

/// Runs every check of [`exact_checks`] on the scheme `S`, and returns the failures, at most one
/// per check, in the order they ran.
#[must_use]
pub fn check_shallow_water_exact<S: ShallowWaterScheme>(
    properties: &Properties,
) -> Box<[ShallowWaterFailure]> {
    let checks = exact_checks(properties);
    let failures: Box<[ShallowWaterFailure]> =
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
/// The [`ShallowWaterFailure`] of the first run that fails the check, or that leaves a value that
/// is not finite or a depth that is not positive.
pub fn run_exact_check<S: ShallowWaterScheme>(
    check: ShallowWaterCheck,
) -> Result<(), ShallowWaterFailure> {
    assert!(RESOLUTIONS.is_sorted(), "the resolutions increase");
    match check {
        ShallowWaterCheck::MovedCorrectly | ShallowWaterCheck::ShockPosition => riemann::<S>(check),
        ShallowWaterCheck::Outflow => outflow::<S>(),
        ShallowWaterCheck::Order { .. } | ShallowWaterCheck::ErrorCeiling { .. } => {
            smooth::run_smooth_check::<S>(check, &mut None)
        }
        ShallowWaterCheck::TransverseMomentum => crossflow::transverse_momentum::<S>(),
    }
}

/// Runs `check` on the scheme `S` for each of its Riemann problems at every resolution, stopping at
/// the first failure.
fn riemann<S: ShallowWaterScheme>(check: ShallowWaterCheck) -> Result<(), ShallowWaterFailure> {
    let problems = check.problems();
    assert!(!problems.is_empty(), "{check} runs at least one problem");
    for problem in problems {
        for cells in RESOLUTIONS {
            let run = Run::new(*problem, cells);
            let averages = problem
                .flow()
                .evolve::<S>(run.cells())
                .map_err(|message| ShallowWaterFailure { check, message })?;
            let rows =
                ShallowWaterVariable::ALL.map(|variable| shallow_water_row(&averages, variable));
            verdict(check, run, rows)?;
        }
    }
    Ok(())
}

/// The verdict of `check` on `averages`, those of `run` at its end time, one row per variable in
/// the order of [`ShallowWaterVariable::ALL`].
pub(crate) fn verdict(
    check: ShallowWaterCheck,
    run: Run,
    averages: [&[f64]; 4],
) -> Result<(), ShallowWaterFailure> {
    let (flow, cells) = (run.problem.flow(), run.cells());
    assert!(check.problems().contains(&run.problem), "{check} does not read {run:?}");
    let outcome = finite_and_sized(averages, cells).and_then(|()| match check {
        ShallowWaterCheck::MovedCorrectly => {
            flow.near_exact(cells, averages, SHALLOW_WATER_MOVED_CORRECTLY_RATIO)
        }
        ShallowWaterCheck::ShockPosition => shock_position(run.problem, averages),
        ShallowWaterCheck::Outflow
        | ShallowWaterCheck::Order { .. }
        | ShallowWaterCheck::ErrorCeiling { .. }
        | ShallowWaterCheck::TransverseMomentum => {
            unreachable!("{check} reads runs of its own")
        }
    });
    if let Err(message) = &outcome {
        assert!(!message.contains('\n'), "a failure is one line: {message}");
    }
    outcome.map_err(|message| ShallowWaterFailure {
        check,
        message: format!("{}: {message}", flow.describe(cells)),
    })
}

/// Moved correctly on `averages`, those at the end time of `run`, under the threshold the check
/// uses.
///
/// They are the averages of the four variables in the order of [`ShallowWaterVariable::ALL`], N
/// each, for the problem along x.
///
/// # Errors
///
/// A [`ShallowWaterCheck::MovedCorrectly`] failure if the averages are too far from the exact ones,
/// are not finite or are not N per variable.
pub fn moved_correctly_on_averages(
    run: Run,
    averages: [&[f64]; 4],
) -> Result<(), ShallowWaterFailure> {
    let outcome = verdict(ShallowWaterCheck::MovedCorrectly, run, averages);
    if let Err(failure) = &outcome {
        assert_eq!(failure.check, ShallowWaterCheck::MovedCorrectly, "it fails as itself");
        assert!(!failure.message.is_empty(), "a failure says what it saw");
    }
    outcome
}

/// `Err` naming the first average that is not finite, or a wrong count of averages.
fn finite_and_sized(averages: [&[f64]; 4], cells: CellCount) -> Result<(), String> {
    assert!(cells.value() > 0, "a run has cells");
    assert!(cells.value().is_power_of_two(), "a run's N is a power of two");
    for (row, variable) in averages.into_iter().zip(ShallowWaterVariable::ALL) {
        if row.len() != cells.to_usize() {
            return Err(format!("{} averages of the {variable}, not {}", row.len(), cells.value()));
        }
        let found = (0_u32..).zip(row).find(|(_, average)| !average.is_finite());
        if let Some((cell, average)) = found {
            return Err(format!("the {variable} of cell {cell} is {average}"));
        }
    }
    Ok(())
}

/// The L1 distance Σ |ūᵢ − v̄ᵢ| Δx of two sets of finite averages on the same N cells, summed over
/// the four variables in the problem's units, with a compensated sum.
fn l1_distance(left: [&[f64]; 4], right: [&[f64]; 4]) -> f64 {
    let [depth, ..] = left;
    let cells = CellCount::from_usize(depth.len()).value();
    let same = left.iter().zip(&right).all(|(own, other)| own.len() == other.len());
    assert!(same, "the averages must be on the same cells");
    assert!(cells > 0, "an L1 distance needs at least one cell");
    let pairs = left.into_iter().flatten().zip(right.into_iter().flatten());
    let distance = sum_compensated(pairs.map(|(own, other)| (own - other).abs()));
    assert!(distance >= 0.0, "an L1 distance is never negative, got {distance}");
    distance / f64::from(cells)
}

/// A window of whole 32nds round a shock that moves right, and what the exact solution has in it.
#[derive(Clone, Copy, Debug)]
struct ShockWindow {
    /// The window's left edge in 32nds, in the star state.
    first: u32,
    /// Its right edge in 32nds, in the state ahead of the shock.
    last: u32,
    /// The shock's position.
    shock: f64,
    /// The star state behind the shock.
    behind: State,
    /// The state ahead of it.
    ahead: State,
}

impl ShockWindow {
    /// The window round the shock of `problem` that moves right, at its end time: from midway
    /// between the contact and the shock to midway between the shock and x = 1, each rounded to the
    /// nearest 32nd, which is a cell edge at every resolution.
    fn new(problem: RiemannProblem) -> Self {
        assert!(ISOLATED_SHOCKS.contains(&problem), "{problem:?} has no shock that is checked");
        let riemann = problem.riemann();
        let solution = Solution::new(riemann);
        let [_, _, contact, tail, shock] = solution.places(problem.end_time());
        assert_eq!(tail.to_bits(), shock.to_bits(), "the right wave of {problem:?} is a shock");
        // #[gamma::skip(literal.int_increment, literal.int_decrement, reason = "none is 0 or 32")]
        // #[gamma::skip(range.inclusive_to_exclusive, reason = "no edge is 32")]
        // #[gamma::skip(relational.ge_to_gt, reason = "no middle lies half way between two edges")]
        let nearest = |place: f64| {
            let found = (0_u32..=32).find(|edge| f64::from(*edge) + 0.5 >= 32.0 * place);
            found.unwrap_or_else(|| panic!("{place} lies in [0, 1]"))
        };
        let first = nearest(contact.midpoint(shock));
        let last = nearest(shock.midpoint(1.0));
        assert!(f64::from(first) > 32.0 * contact, "the window starts after the contact");
        assert!(f64::from(first) < 32.0 * shock, "and before the shock");
        assert!(32.0 * shock < f64::from(last), "it ends after the shock");
        let [_, behind] = solution.stars();
        Self { first, last, shock, behind, ahead: riemann.right }
    }
}

/// How far, in cells, the integrals of h and hu over the window round the shock of `problem` place
/// it from its exact position, to the right if positive.
///
/// With `U_b` and `U_a` the states behind and ahead of the shock, the exact integral over the
/// window [a, b] is `U_b` (`x_s` − a) + `U_a` (b − `x_s`), so one that is larger by D puts the
/// shock at `x_s` + D/(`U_b` − `U_a`).
pub(crate) fn shock_errors(problem: RiemannProblem, averages: [&[f64]; 4]) -> [f64; 2] {
    let ShockWindow { first, last, shock, behind, ahead } = ShockWindow::new(problem);
    let (from, until) = (f64::from(first) / 32.0, f64::from(last) / 32.0);
    let (behind_all, ahead_all) = (behind.conserved(), ahead.conserved());
    let [depth, along_x, ..] = averages;
    let judged = [(ShallowWaterVariable::Depth, depth), (ShallowWaterVariable::MomentumX, along_x)];
    judged.map(|(variable, row)| {
        let cells = CellCount::from_usize(row.len()).value();
        assert!(cells.is_multiple_of(32), "every 32nd is a cell edge at N = {cells}");
        let per_part = cells.div_euclid(32);
        let inside = row
            .iter()
            .skip(CellCount::new(first * per_part).to_usize())
            .take(CellCount::new((last - first) * per_part).to_usize());
        let integral = sum_compensated(inside.copied()) / f64::from(cells);
        let (state_behind, state_ahead) =
            (component(behind_all, variable), component(ahead_all, variable));
        let exact = state_behind * (shock - from) + state_ahead * (until - shock);
        assert!(state_behind > state_ahead, "a shock deepens and pushes the water");
        (integral - exact) / (state_behind - state_ahead) * f64::from(cells)
    })
}

/// The shock position: each of [`shock_errors`] is at most
/// [`SHALLOW_WATER_SHOCK_POSITION_TOLERANCE`].
fn shock_position(problem: RiemannProblem, averages: [&[f64]; 4]) -> Result<(), String> {
    let errors = shock_errors(problem, averages);
    assert!(errors.iter().all(|error| error.is_finite()), "finite averages place the shock");
    if errors.iter().all(|error| error.abs() <= SHALLOW_WATER_SHOCK_POSITION_TOLERANCE) {
        return Ok(());
    }
    let [depth, momentum] = errors;
    let ShockWindow { first, last, shock, .. } = ShockWindow::new(problem);
    let phrase = format!(
        "the window [{first}/32, {last}/32] places the shock {depth:.3} and {momentum:.3} cells \
         from {shock:.5} by its h and hu, more than {SHALLOW_WATER_SHOCK_POSITION_TOLERANCE}",
    );
    assert!(!phrase.contains('\n'), "a failure is one line");
    Err(phrase)
}

/// The outflow check of the scheme `S`: each run of [`Flow::past_the_ends`] at every resolution,
/// stopping at the first failure.
fn outflow<S: ShallowWaterScheme>() -> Result<(), ShallowWaterFailure> {
    for flow in Flow::past_the_ends() {
        let [first, .., last] = Solution::new(flow.riemann).places(flow.end_time);
        assert!(first < 0.0, "the left wave's head has left through x = 0, to {first}");
        assert!(last > 1.0, "the right wave's head has left through x = 1, to {last}");
        for cells in RESOLUTIONS.map(CellCount::new) {
            let averages = flow.evolve::<S>(cells).map_err(|message| ShallowWaterFailure {
                check: ShallowWaterCheck::Outflow,
                message,
            })?;
            outflow_verdict(&flow, cells, &averages)?;
        }
    }
    Ok(())
}

/// The outflow check's verdict on `averages`, those of `flow` on `cells` cells at its end time, the
/// four variables one after another.
pub(crate) fn outflow_verdict(
    flow: &Flow,
    cells: CellCount,
    averages: &[f64],
) -> Result<(), ShallowWaterFailure> {
    assert_eq!(averages.len(), 4 * cells.to_usize(), "every variable has N averages");
    assert!(flow.end_time > 0.0, "a run moves the data");
    let rows = ShallowWaterVariable::ALL.map(|variable| shallow_water_row(averages, variable));
    flow.near_exact(cells, rows, SHALLOW_WATER_OUTFLOW_RATIO).map_err(|message| {
        ShallowWaterFailure {
            check: ShallowWaterCheck::Outflow,
            message: format!("{}: {message}", flow.describe(cells)),
        }
    })
}

#[cfg(test)]
mod edge_tests;
#[cfg(test)]
mod tests;
