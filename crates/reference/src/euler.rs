//! Exact cell averages of the Riemann problems of the Euler equations, and the checks against them
//! (ADR-0007).
//!
//! The problems are those of `docs/exec-plans/active/m2-euler/plan.md` (The references), each a
//! [`RiemannProblem`]: two states of a gas with γ = 7/5 on [0, 1], parted at x₀, with outflow
//! boundaries, run until its end time, before any wave reaches a boundary. They are Toro's five
//! tests, the Sod problem with a sonic point, and Sod's with transverse velocities. Each [`Run`]
//! steps at the Courant number `crate::thresholds::COURANT_NUMBER`.
//!
//! The exact averages are computed with arithmetic only ([`exact`], which is public so that the
//! viewer can evaluate them next to a run). Their anchor is Toro's Table 4.3, the star pressure and
//! velocity of tests 1 to 5. The checks against them, each an
//! [`EulerCheck`] that fails with one `ERROR` line:
//!
//! - **moved correctly:** on every problem at N = 32, 64 and 128, the L1 distance to the exact
//!   averages, summed over the five conserved variables, is at most
//!   `crate::thresholds::EULER_MOVED_CORRECTLY_RATIO` of the initial averages' distance to them;
//! - **the shock position:** on the problems whose shock is isolated ([`ISOLATED_SHOCKS`]), the
//!   integrals of ρ, ρu and E over a window round the shock each place it within
//!   `crate::thresholds::EULER_SHOCK_POSITION_TOLERANCE` cells of where the exact solution has it.
//!
//! - **outflow,** for a row that declares outflow boundaries: Sod's problem and its mirror image
//!   run to t = ½, past the times at which the shock, at 0.29, and the rarefaction's head, at 0.42,
//!   leave the domain. The L1 distance to the exact solution on the whole line, read on [0, 1], is
//!   at most `crate::thresholds::EULER_OUTFLOW_RATIO` of the initial averages' distance to it.
//!   Sod's shock leaves through the face at x = 1 and its mirror image's through the one at x = 0,
//!   so each face has a shock to pass.
//!
//! The observed order and the error ceiling are checked on smooth waves of their own ([`smooth`]).
//! So the checks of a row against exact solutions are those of [`exact_checks`] and of
//! [`smooth::smooth_checks`]. The Riemann problems have no measured L1 ceiling and no rate bound
//! (the plan's open question 6).
//!
//! Moved correctly is also public on averages, [`moved_correctly_on_averages`], so that a test can
//! apply it to a program's own output of one of these runs.
//!
//! A scheme reaches the checks through Euler's contract, [`EulerScheme`], which they drive one
//! step at a time as the generic checks do (`crate::checks`). The generic checks and the boundary
//! checks, which [`checks`] lists, run on [`cases`].

pub mod exact;
pub mod smooth;
pub(crate) mod waves;

#[cfg(test)]
pub(crate) mod controls;
#[cfg(test)]
pub(crate) mod plm;

use core::fmt;

use base::index::CellCount;
use exact::{GAMMA, Riemann, Solution, State, component, exact_cell_averages};
use smooth::SmoothWave;

use crate::checks::euler::SteppedEuler;
use crate::checks::invariants::sum_compensated;
use crate::checks::{Case, Check, boundary_checks, run as run_to_end, select};
use crate::contract::{
    Axis, Boundary, Courant, EulerInitial, EulerProblem, EulerScheme, EulerVariable, Method,
    Properties, System, euler_row,
};
use crate::thresholds::{
    COURANT_NUMBER, EULER_MOVED_CORRECTLY_RATIO, EULER_OUTFLOW_RATIO,
    EULER_SHOCK_POSITION_TOLERANCE,
};

/// The resolutions of every run.
pub const RESOLUTIONS: [u32; 3] = [32, 64, 128];

/// The end time of the outflow check's runs.
pub(crate) const OUTFLOW_END_TIME: f64 = 0.5;

/// The problems with an isolated shock: the only one, with a constant state at least 5 cells wide
/// at N = 32 between it and the contact.
///
/// At N = 32 the contact of test 3 lies 1.5 cells behind the shock and that of test 4 1.4 cells, so
/// no window parts them there, and test 5 has two shocks, the stronger 4 cells from the contact.
pub const ISOLATED_SHOCKS: [RiemannProblem; 3] =
    [RiemannProblem::ToroOne, RiemannProblem::SonicSod, RiemannProblem::ShearedSod];

/// One of the plan's Riemann problems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiemannProblem {
    /// Toro's test 1, Sod's problem: a rarefaction, a contact and a shock.
    ToroOne,
    /// Toro's test 2, the 123 problem: two strong rarefactions that leave a near vacuum.
    ToroTwo,
    /// Toro's test 3: a strong shock moving right with a contact close behind it.
    ToroThree,
    /// Toro's test 4: a strong shock moving left with a contact close behind it.
    ToroFour,
    /// Toro's test 5: the collision of tests 3's and 4's shocks, from its data as printed.
    ToroFive,
    /// Sod's problem with u = ¾ on the left: a sonic point inside the rarefaction.
    SonicSod,
    /// Sod's problem with transverse velocities that jump at the contact.
    ShearedSod,
}

impl RiemannProblem {
    /// Every problem.
    pub const ALL: [Self; 7] = [
        Self::ToroOne,
        Self::ToroTwo,
        Self::ToroThree,
        Self::ToroFour,
        Self::ToroFive,
        Self::SonicSod,
        Self::ShearedSod,
    ];

    /// The problem's name in an `ERROR` line.
    #[must_use]
    pub fn label(self) -> &'static str {
        let label = match self {
            Self::ToroOne => "Toro 1",
            Self::ToroTwo => "Toro 2",
            Self::ToroThree => "Toro 3",
            Self::ToroFour => "Toro 4",
            Self::ToroFive => "Toro 5",
            Self::SonicSod => "sonic Sod",
            Self::ShearedSod => "sheared Sod",
        };
        assert!(!label.is_empty(), "a problem has a name");
        label
    }

    /// The time t at which every run of the problem ends.
    #[must_use]
    pub fn end_time(self) -> f64 {
        let time = match self {
            Self::ToroOne | Self::ShearedSod => 0.25,
            Self::ToroTwo => 0.15,
            Self::ToroThree => 0.012,
            Self::ToroFour | Self::ToroFive => 0.035,
            Self::SonicSod => 0.2,
        };
        assert!(time > 0.0, "a run moves the data");
        time
    }

    /// The states on both sides and where they meet: (ρ, u, p), and v and w for sheared Sod.
    pub(crate) fn riemann(self) -> Riemann {
        let gas = |[density, normal, pressure]: [f64; 3]| State {
            density,
            velocity: [normal, 0.0, 0.0],
            pressure,
        };
        let sod = [[1.0, 0.0, 1.0], [0.125, 0.0, 0.1]];
        let states = match self {
            Self::ToroOne | Self::ShearedSod => sod,
            Self::ToroTwo => [[1.0, -2.0, 0.4], [1.0, 2.0, 0.4]],
            Self::ToroThree => [[1.0, 0.0, 1000.0], [1.0, 0.0, 0.01]],
            Self::ToroFour => [[1.0, 0.0, 0.01], [1.0, 0.0, 100.0]],
            Self::ToroFive => [[5.99924, 19.5975, 460.894], [5.99242, -6.19633, 46.0950]],
            Self::SonicSod => [[1.0, 0.75, 1.0], [0.125, 0.0, 0.1]],
        };
        let [mut left, mut right] = states.map(gas);
        if self == Self::ShearedSod {
            left.velocity = [0.0, 0.5, -0.25];
            right.velocity = [0.0, 0.25, 0.5];
        }
        assert_ne!(left, right, "the states differ");
        let origin = if self == Self::SonicSod { 0.3 } else { 0.5 };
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
    riemann: Riemann,
    /// The end time.
    end_time: f64,
}

impl Flow {
    /// The runs of the outflow check: Sod's problem and its mirror image about x = ½, to
    /// [`OUTFLOW_END_TIME`].
    pub(crate) fn past_the_ends() -> [Self; 2] {
        let Riemann { left, right, origin } = RiemannProblem::ToroOne.riemann();
        assert_eq!(origin.to_bits(), 0.5_f64.to_bits(), "Sod's jump lies on the mirror's axis");
        assert!(OUTFLOW_END_TIME > RiemannProblem::ToroOne.end_time(), "they outlast its run");
        let mirrored = Riemann { left: right.mirrored(), right: left.mirrored(), origin };
        let runs = [("Sod", Riemann { left, right, origin }), ("mirrored Sod", mirrored)];
        runs.map(|(label, riemann)| Self { label, riemann, end_time: OUTFLOW_END_TIME })
    }

    /// The initial averages on `cells` cells with the given boundaries.
    pub(crate) fn initial(&self, cells: CellCount, boundary: Boundary) -> EulerInitial {
        EulerInitial::new(GAMMA, boundary, exact_cell_averages(self.riemann, cells, 0.0))
    }

    /// The exact averages at the end time.
    pub(crate) fn exact(&self, cells: CellCount) -> [Box<[f64]>; 5] {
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
    /// (`crate::checks`): the five variables one after another in the order of
    /// [`EulerVariable::ALL`].
    ///
    /// # Errors
    ///
    /// The message of the `ERROR` line if a step leaves a value that is not finite or a state that
    /// is not admissible.
    pub(crate) fn evolve<S: EulerScheme>(&self, cells: CellCount) -> Result<Box<[f64]>, String> {
        let initial = self.initial(cells, Boundary::Outflow);
        let problem = EulerProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), &initial);
        let finished =
            run_to_end::<SteppedEuler<S>>(&problem, self.end_time, Check::Finite, self.label)
                .map_err(|failure| failure.message)?;
        assert!(finished.steps > 0, "a run takes at least one step");
        assert_eq!(finished.averages.len(), 5 * cells.to_usize(), "a run keeps its cells");
        Ok(finished.averages)
    }

    /// The distances to the exact averages at the end time of `averages` and of the initial ones,
    /// in that order.
    pub(crate) fn distances(&self, cells: CellCount, averages: [&[f64]; 5]) -> [f64; 2] {
        let exact = self.exact(cells);
        let initial = self.initial(cells, Boundary::Outflow);
        let exact_rows = exact.each_ref().map(|row| &**row);
        let start = l1_distance(EulerVariable::ALL.map(|row| initial.averages(row)), exact_rows);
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
        averages: [&[f64]; 5],
        ratio: f64,
    ) -> Result<(), String> {
        assert!(ratio > 0.0, "a scheme errs");
        assert!(ratio < 1.0, "a scheme that keeps its data fails");
        let [distance, start] = self.distances(cells, averages);
        if distance <= ratio * start {
            Ok(())
        } else {
            Err(format!(
                "L1 distance {distance:.3e} to the exact solution over ρ, ρu, ρv, ρw and E, above \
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

    /// The initial cell averages, cell i over [i/N, (i + 1)/N), with the gas and the boundaries.
    #[must_use]
    pub fn initial(self) -> EulerInitial {
        self.problem.flow().initial(self.cells(), Boundary::Outflow)
    }
}

/// The cases of the generic and the boundary checks for Euler ([`checks`]), each at N = 32, 64 and
/// 128.
///
/// They are every Riemann problem with outflow boundaries to its end time and, for translation
/// invariance, sheared Sod with periodic ones to t = ¼, whose jump at x = 0 is the reversed
/// problem.
#[must_use]
pub fn cases() -> Box<[Case<EulerInitial>]> {
    let start = |label: &'static str, flow: Flow, boundary: Boundary| {
        let initials = RESOLUTIONS.map(|cells| flow.initial(CellCount::new(cells), boundary));
        Case::new(label, flow.end_time, initials.into())
    };
    let periodic = start("periodic Sod", RiemannProblem::ShearedSod.flow(), Boundary::Periodic);
    let cases: Box<[Case<EulerInitial>]> = RiemannProblem::ALL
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

/// Every check of `crate::checks` that `properties` imply for the Euler equations: the generic
/// ones ([`select`]) on [`cases`], and those of each boundary type ([`boundary_checks`]).
///
/// The checks against the exact solution are of a type of their own ([`exact_checks`]).
#[must_use]
pub fn checks(properties: &Properties) -> Box<[Check]> {
    assert_eq!(properties.system, System::Euler, "the properties are of the Euler equations");
    let (generic, boundaries) = (select(properties), boundary_checks(properties));
    let all: Box<[Check]> = generic.iter().chain(boundaries.iter()).copied().collect();
    for (position, check) in all.iter().enumerate() {
        assert!(!all.iter().take(position).any(|earlier| earlier == check), "{check} runs once");
    }
    all
}

/// The Riemann solver of an Euler row, which picks its error ceilings ([`smooth`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiemannSolver {
    /// Local Lax–Friedrichs, with the larger magnitude of the two bounds on the fan.
    Llf,
    /// HLLE, with the bounds on the fan.
    Hlle,
    /// HLLC, which puts no dissipation but upwind's on a contact.
    Hllc,
}

/// A check of an Euler scheme against the exact solution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EulerCheck {
    /// The Riemann problems' averages are near their exact ones.
    MovedCorrectly,
    /// The isolated shocks lie at their Rankine–Hugoniot positions.
    ShockPosition,
    /// Sod's problem and its mirror image are near the exact solution on the whole line once their
    /// shock and the head of their rarefaction have left through the outflow boundaries.
    Outflow,
    /// On a smooth wave, the error falls as fast as the formal order claims, up to δ.
    Order {
        /// The wave.
        wave: SmoothWave,
        /// The formal order the row claims.
        formal_order: u8,
        /// The scheme's family, which sets δ.
        method: Method,
    },
    /// On a smooth wave, the error is under the row's ceiling.
    ErrorCeiling {
        /// The wave.
        wave: SmoothWave,
        /// The formal order the row claims.
        formal_order: u8,
        /// The scheme's family.
        method: Method,
        /// The Riemann solver, which with the method picks the ceiling.
        solver: RiemannSolver,
    },
}

impl EulerCheck {
    /// The name of the check in an `ERROR` line.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::MovedCorrectly => "moved-correctly",
            Self::ShockPosition => "shock-position",
            Self::Outflow => "outflow",
            Self::Order { .. } => "order",
            Self::ErrorCeiling { .. } => "error-ceiling",
        };
        assert!(
            name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "a check's name is one greppable kebab-case word: {name}",
        );
        name
    }

    /// The smooth wave whose runs the check reads, if it reads any.
    fn wave(self) -> Option<SmoothWave> {
        match self {
            Self::Order { wave, .. } | Self::ErrorCeiling { wave, .. } => Some(wave),
            Self::MovedCorrectly | Self::ShockPosition | Self::Outflow => None,
        }
    }

    /// The problems whose runs, each a [`Run`], the check reads. Outflow has runs of its own
    /// ([`Flow::past_the_ends`]), and so have the checks on the smooth waves
    /// ([`smooth::SmoothRun`]).
    fn problems(self) -> &'static [RiemannProblem] {
        let problems: &[RiemannProblem] = match self {
            Self::MovedCorrectly => &RiemannProblem::ALL,
            Self::ShockPosition => &ISOLATED_SHOCKS,
            Self::Outflow | Self::Order { .. } | Self::ErrorCeiling { .. } => {
                unreachable!("{self} reads runs of its own")
            }
        };
        assert!(!problems.is_empty(), "{self} runs at least one problem");
        problems
    }
}

impl fmt::Display for EulerCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A failed check of an Euler scheme: which check, and what it saw. Its `Display` is the one
/// `ERROR` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EulerFailure {
    /// The check that failed.
    pub check: EulerCheck,
    /// The run and the values that failed it, on one line.
    pub message: String,
}

impl fmt::Display for EulerFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ERROR {}: {}", self.check, self.message)
    }
}

/// The checks against the exact Riemann solutions that an Euler row's `properties` select: all
/// three, for every row. Those on the smooth waves are [`smooth::smooth_checks`]'s.
///
/// # Panics
///
/// If the row does not declare outflow boundaries, which the Riemann problems need: a row that
/// could not run them is refused rather than left without these checks.
#[must_use]
pub fn exact_checks(properties: &Properties) -> [EulerCheck; 3] {
    assert_eq!(properties.system, System::Euler, "the properties are of the Euler equations");
    assert!(
        properties.boundaries.contains(&Boundary::Outflow),
        "ERROR properties: an Euler row declares outflow boundaries, which its checks run with",
    );
    [EulerCheck::MovedCorrectly, EulerCheck::ShockPosition, EulerCheck::Outflow]
}

/// Runs every check of [`exact_checks`] on the scheme `S`, and returns the failures, at most one
/// per check, in the order they ran.
#[must_use]
pub fn check_euler_exact<S: EulerScheme>(properties: &Properties) -> Box<[EulerFailure]> {
    let checks = exact_checks(properties);
    let failures: Box<[EulerFailure]> =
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
/// The [`EulerFailure`] of the first run that fails the check, or that leaves a value that is not
/// finite or a state that is not admissible.
pub fn run_exact_check<S: EulerScheme>(check: EulerCheck) -> Result<(), EulerFailure> {
    assert!(RESOLUTIONS.is_sorted(), "the resolutions increase");
    match check {
        EulerCheck::MovedCorrectly | EulerCheck::ShockPosition => riemann::<S>(check),
        EulerCheck::Outflow => outflow::<S>(),
        EulerCheck::Order { .. } | EulerCheck::ErrorCeiling { .. } => {
            smooth::run_smooth_check::<S>(check, &mut None)
        }
    }
}

/// Runs `check` on the scheme `S` for each of its Riemann problems at every resolution, stopping at
/// the first failure.
fn riemann<S: EulerScheme>(check: EulerCheck) -> Result<(), EulerFailure> {
    let problems = check.problems();
    assert!(!problems.is_empty(), "{check} runs at least one problem");
    for problem in problems {
        for cells in RESOLUTIONS {
            let run = Run::new(*problem, cells);
            let averages = problem
                .flow()
                .evolve::<S>(run.cells())
                .map_err(|message| EulerFailure { check, message })?;
            let rows = EulerVariable::ALL.map(|variable| euler_row(&averages, variable));
            verdict(check, run, rows)?;
        }
    }
    Ok(())
}

/// The verdict of `check` on `averages`, those of `run` at its end time, one row per variable in
/// the order of [`EulerVariable::ALL`].
pub(crate) fn verdict(
    check: EulerCheck,
    run: Run,
    averages: [&[f64]; 5],
) -> Result<(), EulerFailure> {
    let (flow, cells) = (run.problem.flow(), run.cells());
    assert!(check.problems().contains(&run.problem), "{check} does not read {run:?}");
    let outcome = finite_and_sized(averages, cells).and_then(|()| match check {
        EulerCheck::MovedCorrectly => flow.near_exact(cells, averages, EULER_MOVED_CORRECTLY_RATIO),
        EulerCheck::ShockPosition => shock_position(run.problem, averages),
        EulerCheck::Outflow | EulerCheck::Order { .. } | EulerCheck::ErrorCeiling { .. } => {
            unreachable!("{check} reads runs of its own")
        }
    });
    if let Err(message) = &outcome {
        assert!(!message.contains('\n'), "a failure is one line: {message}");
    }
    outcome.map_err(|message| EulerFailure {
        check,
        message: format!("{}: {message}", flow.describe(cells)),
    })
}

/// Moved correctly on `averages`, those at the end time of `run`, under the threshold the check
/// uses.
///
/// They are the averages of the five conserved variables in the order of [`EulerVariable::ALL`], N
/// each, for the problem along x.
///
/// # Errors
///
/// An [`EulerCheck::MovedCorrectly`] failure if the averages are too far from the exact ones, are
/// not finite or are not N per variable.
pub fn moved_correctly_on_averages(run: Run, averages: [&[f64]; 5]) -> Result<(), EulerFailure> {
    let outcome = verdict(EulerCheck::MovedCorrectly, run, averages);
    if let Err(failure) = &outcome {
        assert_eq!(failure.check, EulerCheck::MovedCorrectly, "it fails as itself");
        assert!(!failure.message.is_empty(), "a failure says what it saw");
    }
    outcome
}

/// `Err` naming the first average that is not finite, or a wrong count of averages.
fn finite_and_sized(averages: [&[f64]; 5], cells: CellCount) -> Result<(), String> {
    assert!(cells.value() > 0, "a run has cells");
    assert!(cells.value().is_power_of_two(), "a run's N is a power of two");
    for (row, variable) in averages.into_iter().zip(EulerVariable::ALL) {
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
/// the five conserved variables, with a compensated sum. The variables are in the problem's units,
/// so on the strong problems the energy weighs the most.
fn l1_distance(left: [&[f64]; 5], right: [&[f64]; 5]) -> f64 {
    let [density, ..] = left;
    let cells = CellCount::from_usize(density.len()).value();
    let same = left.iter().zip(&right).all(|(own, other)| own.len() == other.len());
    assert!(same, "the averages must be on the same cells");
    assert!(cells > 0, "an L1 distance needs at least one cell");
    let pairs = left.into_iter().flatten().zip(right.into_iter().flatten());
    let distance = sum_compensated(pairs.map(|(own, other)| (own - other).abs()));
    assert!(distance >= 0.0, "an L1 distance is never negative, got {distance}");
    distance / f64::from(cells)
}

/// A window of whole 32nds round a shock, and what the exact solution has in it.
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
    /// The window round the isolated shock of `problem` at its end time: from midway between the
    /// contact and the shock to midway between the shock and x = 1, each rounded to the nearest
    /// 32nd, which is a cell edge at every resolution.
    fn new(problem: RiemannProblem) -> Self {
        assert!(ISOLATED_SHOCKS.contains(&problem), "{problem:?} has no isolated shock");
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

/// How far, in cells, the integrals of ρ, ρu and E over the window round the shock of `problem`
/// place it from its exact position, to the right if positive.
///
/// With `U_b` and `U_a` the states behind and ahead of the shock, the exact integral over the
/// window [a, b] is `U_b` (`x_s` − a) + `U_a` (b − `x_s`), so one that is larger by D puts the
/// shock at `x_s` + D/(`U_b` − `U_a`).
pub(crate) fn shock_errors(problem: RiemannProblem, averages: [&[f64]; 5]) -> [f64; 3] {
    let ShockWindow { first, last, shock, behind, ahead } = ShockWindow::new(problem);
    let (from, until) = (f64::from(first) / 32.0, f64::from(last) / 32.0);
    let (behind_all, ahead_all) = (behind.conserved(), ahead.conserved());
    let judged = [EulerVariable::Density, EulerVariable::MomentumX, EulerVariable::Energy];
    judged.map(|variable| {
        let found = averages.into_iter().zip(EulerVariable::ALL).find(|(_, own)| *own == variable);
        let Some((row, _)) = found else { unreachable!("every variable has a row") };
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
        assert!(state_behind > state_ahead, "a shock compresses, pushes and heats the gas");
        (integral - exact) / (state_behind - state_ahead) * f64::from(cells)
    })
}

/// The shock position: each of [`shock_errors`] is at most [`EULER_SHOCK_POSITION_TOLERANCE`].
fn shock_position(problem: RiemannProblem, averages: [&[f64]; 5]) -> Result<(), String> {
    let errors = shock_errors(problem, averages);
    assert!(errors.iter().all(|error| error.is_finite()), "finite averages place the shock");
    if errors.iter().all(|error| error.abs() <= EULER_SHOCK_POSITION_TOLERANCE) {
        return Ok(());
    }
    let [density, momentum, energy] = errors;
    let ShockWindow { first, last, shock, .. } = ShockWindow::new(problem);
    let phrase = format!(
        "the window [{first}/32, {last}/32] places the shock {density:.3}, {momentum:.3} and \
         {energy:.3} cells from {shock:.5} by its ρ, ρu and E, more than \
         {EULER_SHOCK_POSITION_TOLERANCE}",
    );
    assert!(!phrase.contains('\n'), "a failure is one line");
    Err(phrase)
}

/// The outflow check of the scheme `S`: each run of [`Flow::past_the_ends`] at every resolution,
/// stopping at the first failure.
fn outflow<S: EulerScheme>() -> Result<(), EulerFailure> {
    for flow in Flow::past_the_ends() {
        let [first, .., last] = Solution::new(flow.riemann).places(flow.end_time);
        assert!(first < 0.0, "the left wave's head has left through x = 0, to {first}");
        assert!(last > 1.0, "the right wave's head has left through x = 1, to {last}");
        for cells in RESOLUTIONS.map(CellCount::new) {
            let averages = flow
                .evolve::<S>(cells)
                .map_err(|message| EulerFailure { check: EulerCheck::Outflow, message })?;
            outflow_verdict(&flow, cells, &averages)?;
        }
    }
    Ok(())
}

/// The outflow check's verdict on `averages`, those of `flow` on `cells` cells at its end time, the
/// five variables one after another.
pub(crate) fn outflow_verdict(
    flow: &Flow,
    cells: CellCount,
    averages: &[f64],
) -> Result<(), EulerFailure> {
    assert_eq!(averages.len(), 5 * cells.to_usize(), "every variable has N averages");
    assert!(flow.end_time > 0.0, "a run moves the data");
    let rows = EulerVariable::ALL.map(|variable| euler_row(averages, variable));
    flow.near_exact(cells, rows, EULER_OUTFLOW_RATIO).map_err(|message| EulerFailure {
        check: EulerCheck::Outflow,
        message: format!("{}: {message}", flow.describe(cells)),
    })
}

#[cfg(test)]
mod edge_tests;
#[cfg(test)]
mod tests;
