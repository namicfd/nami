//! Runs with several active axes, in a box: the contract for the Euler and for the shallow water
//! equations, and the generic checks on it.
//!
//! They are those of the M4 plan, Several axes and Checks (ADR-0042, points 1 and 4). A scheme
//! implements [`BoxScheme`] for its system, [`Euler`] or [`ShallowWater`], and the checks
//! set up each run from a [`BoxProblem`]: the cells along x, y and z of the unit box, of which an
//! axis with one cell is inactive, and the initial averages with x fastest. They drive the scheme
//! one step at a time, as they do in 1D. The checks follow from the properties of the row
//! ([`checks`]), and a run with d active axes steps at the share
//! [`MULTI_AXIS_COURANT_SHARE`] of the row's Courant limit for d axes
//! ([`Row::courant_limit_for`]). A run of fewer axes that a box is compared with takes the box's ν.
//!
//! **The checks that 1D has too** are the same code, run over a box (`crate::checks`): finite
//! first, admissible states, conservation, the step rule, the wave-speed bound, determinism, mirror
//! symmetry along each active axis, and the lake at rest, over a hill. They run on periodic data
//! that varies along every active axis, in 2D for both systems and in 3D for Euler, on two grids
//! each, of which one has its smallest cells along x and the other along another axis.
//!
//! **The checks of several axes** compare runs bit for bit (`bitwise`):
//!
//! - **embedding:** a 1D problem in a box with [`TRANSVERSE_CELLS`] cells along each transverse
//!   axis has the bits and the steps of the 1D run at the same ν, whichever axis it lies along, in
//!   2D and for Euler in 3D. Each is compared with the one 1D run along x, so the check also holds
//!   every rotation of a 1D problem to the same bits. A scheme that skips y or z fails it along
//!   that axis, and one that skips x along the others. For Euler a 2D problem in 3D is held alike
//!   to the 2D run;
//! - **rotation:** for Euler, a 2D problem in the plane (x, y) has the same bits in the plane (y,
//!   z). In (z, x) it does not, since the update adds the differences in the order x, y, z. Shallow
//!   water has no third axis, and so no such check;
//! - **uniform flow** stays as it is.
//!
//! **The checks against exact solutions** are those of [`exact`]: on the moving vortex the observed
//! order, for every row, and the error ceiling, for a row of order 2; and the oblique wave in 3D
//! moved correctly. None of
//! the checks above compares a run with an exact solution that changes in time, so a scheme that
//! never changes its averages passes them all, and those of [`exact`] fail it.
//!
//! Known limits: conservation is held on periodic runs only, as what flows in through the faces of
//! a box is not accounted for; and the lake at rest runs on at most 32 × 64 cells, since the
//! round-off of a correct scheme over a hill builds up faster on finer grids, for which no bound is
//! derived ([`SHALLOW_WATER_LAKE_ROUNDING`]).

mod bitwise;
mod cases;
#[cfg(test)]
mod controls;
pub mod exact;
#[cfg(test)]
mod lake_tests;
pub(crate) mod oblique;
#[cfg(test)]
pub(crate) mod plm;
mod stepped;
mod systems;
#[cfg(test)]
mod tests;
pub(crate) mod vortex;

use core::fmt;
use core::marker::PhantomData;

use base::index::CellCount;

use self::cases::Suite;
use self::stepped::SteppedBox;
use self::systems::Laws;
use crate::checks::{
    Check, Failure, Shared, invariants, lake, select, shallow_water, steps, symmetry,
};
use crate::combinations::Row;
use crate::contract::{
    Axis, Boundary, Courant, EulerVariable, InitialAverages, Properties, ShallowWaterVariable,
    System, row_among,
};
use crate::thresholds::MULTI_AXIS_COURANT_SHARE;
#[cfg(doc)]
use crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING;

/// The cells along each transverse axis of a box that holds a problem of fewer axes.
///
/// The problem's own have at least 8 times as many, so a transverse axis sets no time step unless
/// signals move 8 times as fast along it.
pub const TRANSVERSE_CELLS: u32 = 4;

/// An equation system that runs with several active axes: [`Euler`] or [`ShallowWater`].
pub trait BoxSystem: Copy + fmt::Debug + 'static {
    /// A variable of the state, in the global frame.
    type Variable: Copy + fmt::Debug + fmt::Display + PartialEq + 'static;

    /// The system, as a row of the table of combinations names it.
    const SYSTEM: System;

    /// The variables, in the system's order.
    const VARIABLES: &'static [Self::Variable];

    /// The axes that the system can run along, in the order x, y, z.
    const AXES: &'static [Axis];
}

/// The Euler equations of gas dynamics with the γ-law, in up to three dimensions.
#[derive(Clone, Copy, Debug)]
pub struct Euler;

impl BoxSystem for Euler {
    type Variable = EulerVariable;

    const AXES: &'static [Axis] = &Axis::ALL;
    const SYSTEM: System = System::Euler;
    const VARIABLES: &'static [EulerVariable] = &EulerVariable::ALL;
}

/// The shallow water equations over a bed, in up to two dimensions: z is their vertical.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWater;

impl BoxSystem for ShallowWater {
    type Variable = ShallowWaterVariable;

    const AXES: &'static [Axis] = &[Axis::AlongX, Axis::AlongY];
    const SYSTEM: System = System::ShallowWater;
    const VARIABLES: &'static [ShallowWaterVariable] = &ShallowWaterVariable::ALL;
}

/// The cells of a box along x, y and z, at least one along each. x is the fastest in every row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Grid([u32; 3]);

impl Grid {
    /// A box with `cells` along x, y and z.
    fn new(cells: [u32; 3]) -> Self {
        assert!(cells.iter().all(|along| *along >= 1), "a box has a cell along each axis");
        assert!(cells.iter().any(|along| *along > 1), "a box has an active axis");
        Self(cells)
    }

    /// The cells along `axis`.
    fn along(self, axis: Axis) -> u32 {
        let cells = part(self.0, axis);
        assert!(cells >= 1, "a box has a cell along {axis}");
        assert!(cells <= self.cells().value(), "an axis has at most all of the cells");
        cells
    }

    /// The number of cells.
    fn cells(self) -> CellCount {
        let Self([along_x, along_y, along_z]) = self;
        let count = along_x * along_y * along_z;
        assert!(count > 1, "a box has an active axis");
        assert!(count >= along_x, "a box holds its rows");
        CellCount::new(count)
    }

    /// The active axes: those with more than one cell, in the order x, y, z.
    fn active(self) -> Box<[Axis]> {
        let active: Box<[Axis]> =
            Axis::ALL.into_iter().filter(|axis| self.along(*axis) > 1).collect();
        assert!(!active.is_empty(), "a box has an active axis");
        assert!(active.len() <= 3, "a box has three axes");
        active
    }

    /// The position (i, j, k) of every cell, in the order of a row.
    fn positions(self) -> impl Iterator<Item = [u32; 3]> {
        let Self([along_x, along_y, along_z]) = self;
        assert!(self.cells().value() > 1, "a box has an active axis");
        (0..along_z).flat_map(move |upper| {
            (0..along_y).flat_map(move |middle| (0..along_x).map(move |low| [low, middle, upper]))
        })
    }

    /// The row's position of the cell (i, j, k).
    fn offset(self, [low, middle, upper]: [u32; 3]) -> CellCount {
        let Self([along_x, along_y, along_z]) = self;
        assert!(low < along_x, "the cell lies in the box along x");
        assert!(middle < along_y, "the cell lies in the box along y");
        assert!(upper < along_z, "the cell lies in the box along z");
        CellCount::new(low + along_x * (middle + along_y * upper))
    }

    /// The averages on the box `target` whose cell (i, j, k) is the cell `source(i, j, k)` of this
    /// box, for each of the variables that `averages` lists on this box, one after another.
    fn gathered<F>(self, averages: &[f64], target: Self, source: F) -> Box<[f64]>
    where
        F: Fn([u32; 3]) -> [u32; 3],
    {
        let cells = self.cells().to_usize();
        assert!(averages.len().is_multiple_of(cells), "every variable has the box's cells");
        let sources: Box<[CellCount]> =
            target.positions().map(|position| self.offset(source(position))).collect();
        let gathered: Box<[f64]> = averages
            .chunks_exact(cells)
            .flat_map(|row| {
                sources
                    .iter()
                    .map(|from| *row.get(from.to_usize()).expect("the source lies in the box"))
            })
            .collect();
        assert_eq!(sources.len(), target.cells().to_usize(), "every cell has its source");
        gathered
    }

    /// `averages` with the order of the cells along `axis` reversed.
    fn reversed(self, averages: &[f64], axis: Axis) -> Box<[f64]> {
        let last = self.along(axis) - 1;
        let reversed = self.gathered(averages, self, |position| {
            with_part(position, axis, last - part(position, axis))
        });
        assert_eq!(reversed.len(), averages.len(), "a reflection keeps the cells");
        assert!(last >= 1, "a box is reflected along an active axis");
        reversed
    }
}

impl fmt::Display for Grid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self([along_x, along_y, along_z]) = self;
        write!(f, "{along_x} × {along_y} × {along_z}")
    }
}

/// The component of `triple` along `axis`.
fn part([along_x, along_y, along_z]: [u32; 3], axis: Axis) -> u32 {
    match axis {
        Axis::AlongX => along_x,
        Axis::AlongY => along_y,
        Axis::AlongZ => along_z,
    }
}

/// `triple` with its component along `axis` replaced by `value`.
fn with_part([along_x, along_y, along_z]: [u32; 3], axis: Axis, value: u32) -> [u32; 3] {
    match axis {
        Axis::AlongX => [value, along_y, along_z],
        Axis::AlongY => [along_x, value, along_z],
        Axis::AlongZ => [along_x, along_y, value],
    }
}

/// What a run has beside its cells and its averages.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Setting {
    /// The constant of the system: γ for Euler and g for shallow water.
    constant: f64,
    /// The boundary at both ends of every axis.
    boundary: Boundary,
    /// The Courant number ν.
    courant: f64,
}

/// One run that a check sets up: a problem on the unit box, with Δx = 1/N along each axis of N
/// cells.
///
/// An axis with one cell is inactive: nothing varies along it, and it takes no part in the step.
/// Every average is finite, and every cell admissible. Only `reference` makes one.
#[derive(Clone, Debug)]
pub struct BoxProblem<E> {
    /// The cells along each axis.
    grid: Grid,
    /// The system's constant, the boundary and the Courant number.
    setting: Setting,
    /// The averages of the system's variables, one variable after another, each with x fastest.
    averages: Box<[f64]>,
    /// The system.
    system: PhantomData<E>,
}

impl<E: BoxSystem> BoxProblem<E> {
    /// The number of cells N along `axis`; Δx = 1/N. An axis with one is inactive.
    #[must_use]
    pub fn cells_along(&self, axis: Axis) -> CellCount {
        CellCount::new(self.grid.along(axis))
    }

    /// The Courant number ν, in (0, 1]: each step is the least over the active axes a of
    /// ν Δxₐ / max(|ūₐ| + c) of the state it starts from, but for a shortened last step.
    #[must_use]
    pub fn courant(&self) -> f64 {
        assert!(self.setting.courant > 0.0, "the Courant number is positive");
        assert!(self.setting.courant <= 1.0, "and at most 1");
        self.setting.courant
    }

    /// The boundary at both ends of every axis.
    #[must_use]
    pub fn boundary(&self) -> Boundary {
        self.setting.boundary
    }

    /// The initial cell averages of `variable`, in the global frame, with x fastest: cell (i, j, k)
    /// at position i + Nx (j + Ny k).
    #[must_use]
    pub fn averages(&self, variable: E::Variable) -> &[f64] {
        let row = row_among(&self.averages, E::VARIABLES, variable);
        assert_eq!(CellCount::from_usize(row.len()), self.grid.cells(), "one average per cell");
        assert_eq!(self.averages.len(), E::VARIABLES.len() * row.len(), "of each variable");
        row
    }
}

impl BoxProblem<Euler> {
    /// The ratio of specific heats γ, in (1, 5/3].
    #[must_use]
    pub fn gamma(&self) -> f64 {
        assert!(self.setting.constant > 1.0, "γ is above 1");
        assert!(self.setting.constant <= 5.0 / 3.0, "and at most that of a monatomic gas");
        self.setting.constant
    }
}

impl BoxProblem<ShallowWater> {
    /// The gravitational acceleration g, positive.
    #[must_use]
    pub fn gravity(&self) -> f64 {
        assert!(self.setting.constant > 0.0, "g is positive");
        assert!(self.setting.constant.is_finite(), "and finite");
        self.setting.constant
    }
}

impl<E> InitialAverages for BoxProblem<E> {
    /// The number of cells of the box.
    fn cells(&self) -> CellCount {
        self.grid.cells()
    }

    fn values(&self) -> &[f64] {
        &self.averages
    }
}

/// What the checks need from a scheme with several active axes.
///
/// The scheme is unsplit: in each stage it takes the fluxes along every active axis from the same
/// stage state (the M4 plan, Several axes). The signal speed of a state along the axis a is
/// |uₐ| + c, with uₐ the velocity along it. The checks drive the scheme one step at a time, and
/// judge each step by the averages read after the one before it, and the first by the initial
/// averages of the problem.
pub trait BoxScheme {
    /// The system that the scheme solves.
    type System: BoxSystem;

    /// Sets up the run `problem`, at time 0 with no step taken.
    fn new(problem: &BoxProblem<Self::System>) -> Self;

    /// Takes one step toward `time`, which is later than the current time: of the least length
    /// ν Δxₐ / max(|ūₐ| + c) of the current averages over the active axes a, or, if that reaches
    /// or passes `time`, the shortened step that ends exactly at `time`. The step rule holds every
    /// step to that length from both sides, up to round-off.
    fn step_toward(&mut self, time: f64);

    /// The current cell averages of `variable`, in the global frame and in the order of
    /// [`BoxProblem::averages`].
    fn cell_averages(&self, variable: <Self::System as BoxSystem>::Variable) -> &[f64];

    /// The number of cells along `axis` that the scheme runs on, from the state it runs on, such as
    /// its block's extents, never from the problem.
    fn cells_along(&self, axis: Axis) -> CellCount;

    /// The number of steps taken so far: one more after each [`BoxScheme::step_toward`].
    fn steps(&self) -> u32;

    /// The time reached: 0 before the first step, then the end of the last one.
    fn time(&self) -> f64;

    /// The largest signal speed along `axis`, one of the active axes, that the scheme used in its
    /// last step: its wave-speed bound, which must be at least max(|ūₐ| + c) of the averages that
    /// step started from, up to round-off.
    fn wave_speed_max(&self, axis: Axis) -> f64;
}

/// A check of a scheme with several active axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoxCheck {
    /// A generic check that 1D has too, on runs in a box. [`Check::Rotation`] is that of a 2D
    /// problem from the plane (x, y) to (y, z), and [`Check::LakeAtRest`] that of the lakes
    /// over a hill.
    Generic(Check),
    /// A problem of fewer axes, embedded in a box, has the bits and the steps of its own run.
    Embedding,
    /// Uniform flow stays bitwise as it is.
    UniformFlow,
}

impl BoxCheck {
    /// The name of the check in an `ERROR` line.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::Generic(check) => check.name(),
            Self::Embedding => "embedding",
            Self::UniformFlow => "uniform-flow",
        };
        assert!(
            name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "a check's name is one greppable kebab-case word: {name}",
        );
        name
    }
}

impl fmt::Display for BoxCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A failed check of a scheme with several active axes: which check, and what it saw. Its `Display`
/// is the one `ERROR` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoxFailure {
    /// The check that failed. A value that is not finite fails [`Check::Finite`] whichever check
    /// ran, and a state that is not admissible [`Check::Admissible`].
    pub check: BoxCheck,
    /// The run and the values that failed it, on one line.
    pub message: String,
}

impl fmt::Display for BoxFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ERROR multi-axis {}: {}", self.check, self.message)
    }
}

impl From<Failure> for BoxFailure {
    fn from(Failure { check, message }: Failure) -> Self {
        assert!(!message.contains('\n'), "a failure is one line: {message}");
        assert!(!message.is_empty(), "a failure says what it saw");
        Self { check: BoxCheck::Generic(check), message }
    }
}

/// The checks with several active axes that `properties`, of Euler or of shallow water, select.
///
/// They are the generic ones ([`select`]), without rotation for shallow water, which has no third
/// axis to turn a plane to, and then embedding and uniform flow, which every row passes.
///
/// # Panics
///
/// If the row does not declare both boundaries, which the checks' runs need, or is of a scalar law.
#[must_use]
pub fn checks(properties: &Properties) -> Box<[BoxCheck]> {
    let system = properties.system;
    let several = matches!(system, System::Euler | System::ShallowWater);
    assert!(several, "ERROR properties: {system} has no contract with several active axes");
    for boundary in [Boundary::Periodic, Boundary::Outflow] {
        let declared = properties.boundaries.contains(&boundary);
        assert!(declared, "ERROR properties: the checks run with {boundary:?} boundaries too");
    }
    let turns = system == System::Euler;
    select(properties)
        .into_iter()
        .filter(|check| turns || *check != Check::Rotation)
        .map(BoxCheck::Generic)
        .chain([BoxCheck::Embedding, BoxCheck::UniformFlow])
        .collect()
}

/// Runs every check of [`checks`] that the Euler row `row` selects on the scheme `S`, and returns
/// the failures, at most one per check, in the order they ran.
#[must_use]
pub fn check_euler<S: BoxScheme<System = Euler>>(row: &Row) -> Box<[BoxFailure]> {
    failures::<S>(row, &Suite::euler(row))
}

/// Runs every check of [`checks`] that the shallow water row `row` selects on the scheme `S`, and
/// returns the failures, at most one per check, in the order they ran.
#[must_use]
pub fn check_shallow_water<S: BoxScheme<System = ShallowWater>>(row: &Row) -> Box<[BoxFailure]> {
    failures::<S>(row, &Suite::shallow_water(row))
}

/// Runs `check`, one of those that the Euler row `row` selects, on the scheme `S`, stopping at its
/// first failure.
///
/// # Errors
///
/// The [`BoxFailure`] of the first run that fails the check, or that leaves a value that is not
/// finite or a state that is not admissible.
pub fn run_euler_check<S: BoxScheme<System = Euler>>(
    check: BoxCheck,
    row: &Row,
) -> Result<(), BoxFailure> {
    let suite = Suite::euler(row);
    assert!(!suite.planes.is_empty(), "a gas has planes to turn");
    assert!(suite.lakes.is_empty(), "and no bed");
    alone::<S>(check, row, &suite)
}

/// Runs `check`, one of those that the shallow water row `row` selects, on the scheme `S`, stopping
/// at its first failure.
///
/// # Errors
///
/// As [`run_euler_check`].
pub fn run_shallow_water_check<S: BoxScheme<System = ShallowWater>>(
    check: BoxCheck,
    row: &Row,
) -> Result<(), BoxFailure> {
    let suite = Suite::shallow_water(row);
    assert!(suite.planes.is_empty(), "water has no third axis to turn a plane to");
    assert!(!suite.lakes.is_empty(), "and lakes over a hill");
    alone::<S>(check, row, &suite)
}

/// The failures of every check that `row` selects, on the runs of `suite`.
fn failures<S>(row: &Row, suite: &Suite<S::System>) -> Box<[BoxFailure]>
where
    S: BoxScheme,
    S::System: Laws,
{
    let selected = checks(&row.properties);
    assert_eq!(selected.first(), Some(&BoxCheck::Generic(Check::Finite)), "finite first");
    let mut shared = Shared::new(&suite.cases, 1);
    let found: Box<[BoxFailure]> = selected
        .iter()
        .filter_map(|check| run_check::<S>(*check, suite, &mut shared).err())
        .collect();
    assert!(found.len() <= selected.len(), "at most one failure per check");
    found
}

/// `check` alone, on the runs of `suite`, asserting that `row` selects it.
fn alone<S>(check: BoxCheck, row: &Row, suite: &Suite<S::System>) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    assert!(checks(&row.properties).contains(&check), "{}: selects {check}", row.combination);
    run_check::<S>(check, suite, &mut Shared::new(&suite.cases, 1))
}

/// Runs `check` on the runs of `suite`, with those that the report's checks share.
fn run_check<S>(
    check: BoxCheck,
    suite: &Suite<S::System>,
    shared: &mut Shared,
) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    let cases = &suite.cases;
    assert!(!cases.is_empty(), "{check} runs on at least one case");
    let generic = match check {
        BoxCheck::Embedding => return bitwise::embedding::<S>(suite),
        BoxCheck::UniformFlow => return bitwise::uniform_flow::<S>(suite),
        BoxCheck::Generic(generic) => generic,
    };
    let outcome = match generic {
        Check::Rotation => return bitwise::rotation::<S>(suite),
        Check::Finite | Check::Admissible => {
            invariants::reaches_the_end::<SteppedBox<S>>(cases, generic, shared)
        }
        Check::Conservation { method } => {
            invariants::conservation::<SteppedBox<S>>(cases, method, shared).and_then(|()| {
                if S::System::SYSTEM == System::ShallowWater {
                    shallow_water::bed_kept::<SteppedBox<S>>(cases, method, shared)
                } else {
                    Ok(())
                }
            })
        }
        Check::StepRule => steps::step_rule::<SteppedBox<S>>(cases, shared),
        Check::WaveSpeedBound => steps::wave_speed_bound::<SteppedBox<S>>(cases, shared),
        Check::Determinism => symmetry::determinism::<SteppedBox<S>>(cases, shared),
        Check::MirrorSymmetry => symmetry::mirror_symmetry::<SteppedBox<S>>(cases, shared),
        Check::LakeAtRest { method } => suite.lakes.iter().try_for_each(|(lake, case)| {
            case.initials().iter().try_for_each(|start| {
                lake::stays_at_rest::<SteppedBox<S>>(lake, case, start, method)
            })
        }),
        Check::StepCount
        | Check::MaximumPrinciple { .. }
        | Check::TotalVariation { .. }
        | Check::EntropyDecay { .. }
        | Check::MovedCorrectly
        | Check::Order { .. }
        | Check::ErrorCeiling { .. }
        | Check::Periodic
        | Check::TranslationInvariance => {
            unreachable!("{generic} is not a check of a run with several active axes")
        }
    };
    outcome.map_err(BoxFailure::from)
}

/// The Courant number of the runs of `row` with `axes_active` active axes.
fn courant_of(row: &Row, axes_active: u32) -> Courant {
    let limit = row.courant_limit_for(axes_active);
    let courant = MULTI_AXIS_COURANT_SHARE * limit;
    assert!(courant < limit, "the runs step below the limit");
    assert!(courant > 0.0, "and forward");
    Courant(courant)
}
