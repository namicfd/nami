//! `Solver::init` and the time loop: the phases of a step and the time step (ADR-0038).
//!
//! All allocation happens in [`Solver::init`] (ADR-0003). It reads the solver's keys
//! ([`SOLVER_KEYS`]) from the configuration and refuses, as an [`InitError`], every value that
//! the configuration's kinds allow but the run cannot use. It then allocates the pools from the
//! memory budget, takes one block that covers the unit cube, sets the problem's initial
//! conditions and checks them.
//!
//! **A step** ([`Solver::step`]) first runs the per-block backstop on the state it reads (see
//! below), then takes the CFL time step from it, and runs the integrator's table: per stage, over
//! every block, in the phases of ADR-0038, which numbers them:
//!
//! - phase 1, the ghost fill: face by face, each by its boundary condition. In builds with debug
//!   assertions every ghost cell is first set to NaN, so that one which the fills leave out stops
//!   the run at an assertion on the state;
//! - phase 2, the fluxes along each active direction: primitive variables, reconstruction, and the
//!   Riemann solver in the face frame at every face of the interior; and, for a combination with a
//!   source term, the source of each interior cell from the same face states;
//! - phase 4, the update: the combination of the 3S* registers (`kernels::integrator`), then the
//!   conservative update with the stage's β Δt;
//! - phase 5, the source term, if the combination has one: phase 2's source, times the factor by
//!   which phase 4 multiplied the flux differences. Each stage has its own source, from the state
//!   that its fluxes read.
//!
//! nami has no edge fields, positivity correction or refinement levels yet, so phases 3, 6 and 7
//! of ADR-0038 are empty. A combination without a source term
//! (`kernels::source::SourceTerm::PRESENT`) allocates nothing for one, and its phase 5 is empty.
//!
//! **What catches a value that is not finite.** The kernels assert, in release builds too, that
//! every row they write is finite: the reconstruction its face states, the register combination
//! S1 and S2, and the update the new state. The fluxes are asserted on both sides of the
//! boundary (ADR-0004): every Riemann solver folds into the flag that it returns at each face that
//! its flux is finite, and the update asserts, in every build, that the rows of fluxes it reads are
//! finite. A value that a step makes non-finite from finite data, such as a flux that overflows,
//! therefore stops the run with a panic in the first of those assertions that sees it; NaN is
//! always a bug (ADR-0005). The face loops assert the solvers' flags once per row, in every build
//! (ADR-20261215-1518). Their checks on the bounds are in them too, since a wrong wave-speed bound
//! gives a finite wrong flux, which the other checks pass. The message names the cell above the
//! first face whose flag is false, and says so where the cause is that a system has no finite
//! bounds, such as Euler where two streams collide too fast for an `f64`, or that the flux is not
//! finite. For shallow water the flag is false too at a step of the bed that reaches the water's
//! surface (`kernels::shallow_water::hydrostatic`), so such a run stops there. The update asserts
//! once per row the flag into which the coordinates fold their checks on each cell's areas, volume
//! and time step (ADR-20261211-1515). A source term's checks in each cell, that the source is
//! finite among them, are folded and asserted the same way as the solvers' flags, with a message
//! that names the first cell whose flag is false, and the update asserts in every build that the
//! rows of sources it reads are finite. The per-block backstop checks the state at the start of
//! each step: the initial conditions in init, the checkpoint that a restore sets, and before every
//! step's stages the state the step reads, which is the previous step's output or what a restart or
//! a test has set. It turns a value that is not finite into an [`InitError`] or a [`StepError`]
//! that names the block, before a kernel reads it. The state that a run ends with, after its last
//! step, is checked by no backstop: the kernels' assertions cover every value a step writes, so a
//! backstop after the stages would find no value that is not finite, and there is none.
//!
//! **What catches a state that is not admissible,** such as one of negative pressure
//! (`kernels::system::AdmissibleStates`). Nothing changes such a state to admit it. The per-block
//! backstop refuses one as it refuses a value that is not finite, with an error that names the
//! block, the cell and the variable: in the initial conditions, in a checkpoint, and in the state
//! that a step starts from. Within a step, each stage converts the cells that it reads, ghost cells
//! included, and the conversion loop folds each one's admissibility into a flag that it asserts
//! once per row, in every build (ADR-20261215-1518). So a state that a stage makes inadmissible
//! stops the run in the next stage, and one that the last stage makes is refused by the next step.
//! No check sees the state that a run ends with: it may be inadmissible, though it is finite.
//!
//! **The time step** is Δt = ν Δx / s, where s is the largest signal speed of any interior cell
//! along the active axis (`EquationSystem::signal_speed_max`), a maximum over blocks that does
//! not depend on their order. A step toward an end time is shortened so that it ends there
//! exactly, and no step is longer than ν Δx / s (the M0 plan, Discretisation).
//!
//! **Steps are counted in `u32`** ([`StepCount`], ADR-0002). Init refuses a run whose end time
//! needs more than [`STEPS_MAX`] steps of the initial time step, and a step past the limit is a
//! [`StepError`]: the counter never wraps.
//!
//! M0 runs 1D problems (the M0 plan, Problem): init refuses a mesh with more than one active
//! axis, and one whose active axis is none of the system's (`Variables::DIRECTIONS`), such as z
//! for shallow water. The domain is the unit cube, in one block, whose faces all have the boundary
//! condition of [`KEY_BOUNDARY`].

use core::any::type_name;
use core::error::Error;
use core::fmt;
use core::ops::Range;

use base::index::{CellCount, CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, Rows, RowsMut, VariableIndex};
use kernels::coordinates::CellPosition;
use kernels::integrator::{Stage, combine_registers};
use kernels::reconstruct::{FaceRow, Reconstruction as _};
use kernels::reduce::all_finite;
use kernels::riemann::RiemannSolver;
use kernels::source::{CellFaces, FaceSides, SourceTerm};
use kernels::system::{
    AdmissibleStates as _, Direction, EquationSystem, FaceFrame as _, Finite as _,
    InadmissibleVariable, WaveSpeedBounds as _,
};
use kernels::update::{FaceFluxes, SourceRow, Sweep, add_source_row, update_row};
use mesh::block::{AxisGeometry, Block, BlockLayout, Geometry, InteriorCells};
use mesh::ghost::{Face, OutflowFill, PeriodicFill};
use mesh::pool::{BlockIndex, MemoryBudget, Pool};
use ndf::write::PATH_BYTES_LIMIT;

use crate::config::{Config, Key, Kind};
use crate::problem::{
    BlockCoordinates as _, Boundary, Combination, ParametersOf, Problem, SystemOf, Variables,
};

/// The cells along x. 1 makes x inactive.
pub const KEY_CELLS_X: Key = Key {
    name: "mesh.cells_x",
    kind: Kind::Cells,
    meaning: "the cells along x (1: inactive)",
    defines_problem: false,
};

/// The cells along y. 1 makes y inactive.
pub const KEY_CELLS_Y: Key = Key {
    name: "mesh.cells_y",
    kind: Kind::Cells,
    meaning: "the cells along y (1: inactive)",
    defines_problem: false,
};

/// The cells along z. 1 makes z inactive.
pub const KEY_CELLS_Z: Key = Key {
    name: "mesh.cells_z",
    kind: Kind::Cells,
    meaning: "the cells along z (1: inactive)",
    defines_problem: false,
};

/// The boundary condition on every face of the domain: the name of a [`Boundary`] that the
/// problem's combination allows ([`Combination::BOUNDARIES`]).
pub const KEY_BOUNDARY: Key = Key {
    name: "mesh.boundary",
    kind: Kind::Text,
    meaning: "the boundary condition of the domain",
    defines_problem: true,
};

/// The Courant number ν of the time step ν Δx / s.
pub const KEY_COURANT: Key = Key {
    name: "time.courant",
    kind: Kind::Courant,
    meaning: "the Courant number",
    defines_problem: false,
};

/// The simulation time at which the run ends: positive.
pub const KEY_END: Key = Key {
    name: "time.end",
    kind: Kind::Float,
    meaning: "the time at which the run ends",
    defines_problem: false,
};

/// The bytes that the blocks' registers, fluxes and scratch space may take: positive.
pub const KEY_BUDGET: Key = Key {
    name: "memory.budget_bytes",
    kind: Kind::Integer,
    meaning: "the memory budget of the blocks, in bytes",
    defines_problem: false,
};

/// The run's directory, which its outputs are written to: not empty, and shorter than
/// [`RUN_DIRECTORY_BYTES_LIMIT`].
pub const KEY_RUN_DIRECTORY: Key = Key {
    name: "run.directory",
    kind: Kind::Text,
    meaning: "the run's directory, which its outputs are written to",
    defines_problem: false,
};

/// The keys that [`Solver::init`] reads. A problem's schema lists each of them.
pub const SOLVER_KEYS: [Key; 8] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
];

/// The most steps a run takes: a step count is a `u32` (ADR-0002).
pub const STEPS_MAX: u32 = u32::MAX;

/// The most bytes of an output's path below the run's directory ([`KEY_RUN_DIRECTORY`]).
///
/// The longest is `<name>/NNNNNN.ndf.partial/configuration.toml`, of which `crate::config` leaves
/// the output's name `OUTPUT_TABLE_NAME_BYTES_MAX` bytes.
pub const OUTPUT_NAME_BYTES_MAX: u32 = 63;

/// The bytes that the run's directory stays under.
///
/// With a separator and at most [`OUTPUT_NAME_BYTES_MAX`] bytes after it, every output's path
/// then stays under [`PATH_BYTES_LIMIT`], the bytes that `ndf::write` opens without allocating: a
/// directory of at most 319 bytes, a separator and 63 bytes make at most 383.
pub const RUN_DIRECTORY_BYTES_LIMIT: u32 = PATH_BYTES_LIMIT - 1 - OUTPUT_NAME_BYTES_MAX;

/// The bytes of one value of a block.
const VALUE_BYTES: u64 = 8;

/// The registers of the 3S* form, each a pool of blocks: S1, S2 and S3 (`kernels::integrator`).
const REGISTERS: u64 = 3;

/// The pools of face fluxes: one per active direction, and M0 has one.
const FLUX_POOLS: u64 = 1;

/// The pools of sources, for a combination that has a source term: one, since M0 has one active
/// direction.
const SOURCE_POOLS: u64 = 1;

/// The block-sized scratch arrays, shared by every block: the primitive variables and the left
/// and right face states.
const SCRATCH_ARRAYS: u64 = 3;

/// The most rows that the stencil of a reconstruction across rows may hold, 2 × the ghost width:
/// the length of the array on the stack that gathers them.
const STENCIL_ROWS_MAX: u32 = 8;

/// A number of time steps (ADR-0002).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StepCount(u32);

impl StepCount {
    /// Creates a count from its raw `u32` value.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the raw `u32` value.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

/// A run that [`Solver::init`] refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitError {
    /// What is wrong, for code that reacts to it.
    pub reason: InitReason,
    /// One line that names the key or the block, what is wrong and the fix.
    pub message: Box<str>,
}

/// What is wrong with a refused run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitReason {
    /// A configuration value that its kind allows but the run cannot use.
    Configuration,
    /// The initial conditions, or a checkpoint's state, hold a value that is not finite.
    NonFinite,
    /// The initial conditions, or a checkpoint's state, are finite, but the state of a cell is not
    /// admissible, such as one of negative pressure.
    Inadmissible,
}

/// A step that [`Solver::step`] could not take, or that went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepError {
    /// What is wrong, for code that reacts to it.
    pub reason: StepReason,
    /// One line that names the block or the limit, and what is wrong.
    pub message: Box<str>,
}

/// What went wrong in a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepReason {
    /// A block holds a value that is not finite: the per-block backstop.
    NonFinite,
    /// A block's values are finite, but the state of a cell is not admissible, such as one of
    /// negative pressure: the per-block backstop.
    Inadmissible,
    /// The run has taken [`STEPS_MAX`] steps.
    StepLimit,
    /// The time step is zero or not finite: the signal speed is zero, or too small or too large
    /// for the step to be a positive `f64`. Or the step is so short beside the time reached
    /// that the time plus the step rounds back to the time.
    TimeStep,
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(!self.message.is_empty(), "an init error has a message");
        assert!(!self.message.contains('\n'), "an init error's message is one line");
        f.write_str(&self.message)
    }
}

impl Error for InitError {}

impl fmt::Display for StepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(!self.message.is_empty(), "a step error has a message");
        assert!(!self.message.contains('\n'), "a step error's message is one line");
        f.write_str(&self.message)
    }
}

impl Error for StepError {}

/// A refused configuration value, with its message.
fn configuration_error(message: String) -> InitError {
    assert!(!message.is_empty(), "a configuration error has a message");
    assert!(!message.contains('\n'), "a configuration error's message is one line");
    InitError { reason: InitReason::Configuration, message: message.into_boxed_str() }
}

/// What the solver reads from the configuration, each value checked.
#[derive(Clone, Debug)]
struct Settings {
    /// The interior cells along each axis.
    interior: InteriorCells,
    /// The one active axis.
    direction: Direction,
    /// The boundary condition of each face of the block, in the order in which they are filled.
    boundaries: [(Face, Boundary); 6],
    /// The cell length along the active axis.
    spacing: f64,
    /// The Courant number ν, in (0, 1] and at most the combination's
    /// [`Combination::COURANT_MAX`].
    courant: f64,
    /// The end time, positive and finite.
    end: f64,
    /// The memory budget in bytes, positive.
    budget: u64,
    /// The run's directory, not empty and shorter than [`RUN_DIRECTORY_BYTES_LIMIT`].
    run_directory: Box<str>,
}

/// The block-sized scratch arrays that every block's flux phase reuses.
#[derive(Debug)]
struct Scratch {
    /// The primitive variables of every cell, ghost cells included.
    primitive: Box<[f64]>,
    /// The state on the low side of each face, at the position of the cell above the face.
    left: Box<[f64]>,
    /// The state on the high side of each face, at the position of the cell above the face.
    right: Box<[f64]>,
}

/// The face states of a block, in the scratch arrays: the left and right state of every face,
/// at the position of the cell above the face.
#[derive(Debug)]
struct FaceStates<'scratch> {
    /// The state on the low side of each face.
    left: RowsMut<'scratch, f64>,
    /// The state on the high side of each face.
    right: RowsMut<'scratch, f64>,
}

/// The pools that phase 2 of a stage writes, for phases 4 and 5 to apply.
#[derive(Debug)]
struct RatePools<'pools> {
    /// The face fluxes.
    fluxes: &'pools mut Pool,
    /// The source of each cell, for a combination that has a source term.
    sources: Option<&'pools mut Pool>,
}

/// The first cell of a block's interior that the backstop refuses, and why.
#[derive(Clone, Copy, Debug)]
struct Refused {
    /// The block.
    block: BlockIndex,
    /// The cell, counted from the block's first interior cell along x, y and z.
    cell: [u32; 3],
    /// What is wrong with it.
    fault: Fault,
}

/// Why the backstop refuses a cell.
#[derive(Clone, Copy, Debug)]
enum Fault {
    /// A variable of the block holds a value that is not finite.
    NonFinite {
        /// The variable.
        variable: VariableIndex,
        /// The value.
        value: f64,
    },
    /// The cell's values are finite, but its state is not admissible, because of this variable.
    Inadmissible(InadmissibleVariable),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { block, cell: [along_x, along_y, along_z], fault } = self;
        let place = format_args!("interior cell ({along_x}, {along_y}, {along_z})");
        match fault {
            Fault::NonFinite { variable, value } => {
                assert!(!value.is_finite(), "the backstop reports a value that is not finite");
                write!(
                    f,
                    "block {}: variable {} of {place} is {value}",
                    block.value(),
                    variable.value()
                )
            }
            Fault::Inadmissible(InadmissibleVariable { name, value }) => {
                assert!(
                    !name.is_empty(),
                    "the variable that makes a state inadmissible has a name"
                );
                write!(f, "block {}: the {name} of {place} is {value}", block.value())
            }
        }
    }
}

/// The error with which init or a restore refuses the state that `subject` describes, such as
/// "the initial conditions are", for what the backstop found in it.
fn state_error(subject: &str, refused: Refused) -> InitError {
    assert!(!subject.is_empty(), "the message says whose state is refused");
    let (reason, wanted) = match refused.fault {
        Fault::NonFinite { .. } => (InitReason::NonFinite, "finite"),
        Fault::Inadmissible(_) => (InitReason::Inadmissible, "admissible"),
    };
    let message = format!("{subject} not {wanted}: {refused}");
    assert!(!message.contains('\n'), "a refused state's message is one line");
    InitError { reason, message: message.into() }
}

/// A solver for the problem `P`: its pools, its scratch space, and the time it has reached.
pub struct Solver<P: Problem> {
    /// The problem.
    problem: P,
    /// The equation system's parameters, in the global frame.
    parameters: ParametersOf<P::Combination>,
    /// The checked configuration.
    settings: Settings,
    /// S1: the state of every block, and the stage value within a step.
    state: Pool,
    /// S2: the weighted sum of earlier stage values.
    accumulated: Pool,
    /// S3: the state at the start of the step.
    initial: Pool,
    /// The face fluxes along the active direction, of every block, at the position of the cell
    /// above each face.
    fluxes: Pool,
    /// The source of every interior cell of every block, in units of a flux difference. `None` for
    /// a combination without a source term.
    sources: Option<Pool>,
    /// The scratch arrays of the flux phase.
    scratch: Scratch,
    /// The ghost fill of a periodic face.
    periodic: PeriodicFill,
    /// The ghost fill of an outflow face.
    outflow: OutflowFill,
    /// The simulation time reached.
    time: f64,
    /// The steps taken.
    steps: StepCount,
    /// The largest signal speed that the last step's time step came from.
    signal_speed: f64,
}

impl<P: Problem> fmt::Debug for Solver<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(self.time >= 0.0, "a solver's time is not negative");
        f.debug_struct("Solver")
            .field("settings", &self.settings)
            .field("time", &self.time)
            .field("steps", &self.steps)
            .field("signal_speed", &self.signal_speed)
            .finish_non_exhaustive()
    }
}

impl<P: Problem> Solver<P> {
    /// Validates the configuration, allocates every pool, register and scratch array, sets the
    /// initial conditions and checks them (`docs/ARCHITECTURE.md`, § 4(c)).
    ///
    /// The configuration must have been read against a schema that lists [`SOLVER_KEYS`].
    ///
    /// # Errors
    ///
    /// An [`InitError`] that names the key, for a value that the run cannot use: a mesh with no
    /// active axis or more than one, an active axis that the system does not run along or that
    /// has fewer cells than the ghost width, a block too large to count in `u32`, a Courant number
    /// above the combination's [`Combination::COURANT_MAX`], an end time that is not positive
    /// or that needs more than [`STEPS_MAX`] steps, a budget below one block, a boundary that
    /// [`Combination::BOUNDARIES`] does not list, a run's directory that is empty or too long, or a
    /// time step that is not a positive finite number. The problem's own refusal of a parameter
    /// or setting, from [`Problem::parameters`], as it returned it. And one that names the
    /// block, the cell and the variable, for initial conditions that are not finite or not
    /// admissible.
    pub fn init(config: &Config, problem: P) -> Result<Self, InitError> {
        assert!(schema_holds_solver_keys(P::SCHEMA), "a problem's schema lists SOLVER_KEYS");
        let settings = settings_read::<P::Combination>(config)?;
        let ghosts = <P::Combination as Combination>::Reconstruction::GHOST_WIDTH;
        assert!(
            ghosts.value() <= STENCIL_ROWS_MAX.div_euclid(2),
            "the reconstruction's stencil across rows, 2 × {ghosts:?}, fits in STENCIL_ROWS_MAX",
        );
        let variables = SystemOf::<P::Combination>::COUNT;
        let layout = BlockLayout::new(settings.interior, ghosts, variables);
        let ([mut state, mut accumulated, mut initial, mut fluxes], mut sources) =
            pools_allocate::<P::Combination>(layout, settings.budget)?;
        let geometry = unit_cube(settings.interior);
        // #[gamma::skip(collection.reverse_array, reason = "each pool takes its own block")]
        let taken = [&mut state, &mut accumulated, &mut initial, &mut fluxes]
            .map(|pool| pool.take(geometry).expect("a pool from `pools_allocate` holds a block"));
        assert!(taken.iter().all(|index| index.value() == 0), "every pool takes slot 0");
        if let Some(pool) = &mut sources {
            let index = pool.take(geometry).expect("a pool from `pools_allocate` holds a block");
            assert_eq!(index.value(), 0, "the pool of sources takes slot 0 too");
        }

        let (parameters, problem_settings) = problem.parameters(config)?;
        for (_, mut block) in state.blocks_mut() {
            problem.initial_conditions(&parameters, &problem_settings, &mut block);
        }
        backstop::<P::Combination>(&state, &parameters)
            .map_err(|refused| state_error("the initial conditions are", refused))?;

        let values = layout.values().to_usize();
        let scratch = Scratch {
            primitive: vec![f64::NAN; values].into_boxed_slice(),
            left: vec![f64::NAN; values].into_boxed_slice(),
            right: vec![f64::NAN; values].into_boxed_slice(),
        };
        let solver = Self {
            problem,
            parameters,
            settings,
            state,
            accumulated,
            initial,
            fluxes,
            sources,
            scratch,
            periodic: PeriodicFill::new(layout),
            outflow: OutflowFill::new(layout),
            time: 0.0,
            steps: StepCount::new(0),
            signal_speed: 0.0,
        };
        solver.steps_check()?;
        assert_eq!(solver.steps, StepCount::new(0), "a new solver has taken no step");
        Ok(solver)
    }

    /// Refuses a run whose initial time step is not a positive finite number, or whose end time
    /// needs more than [`STEPS_MAX`] steps of it, so that the step counter cannot overflow.
    fn steps_check(&self) -> Result<(), InitError> {
        let Settings { courant, end, .. } = self.settings;
        let Some((speed, time_step)) = self.time_step_cfl() else {
            return Err(configuration_error(self.time_step_refusal()));
        };
        assert!(speed > 0.0, "a positive time step comes from a positive signal speed");
        let steps_needed = end / time_step;
        if steps_needed > f64::from(STEPS_MAX) {
            return Err(configuration_error(format!(
                "time.end = {end} needs about {steps_needed:e} steps of {time_step:e} at \
                 time.courant = {courant}, more than the {STEPS_MAX} steps a run may take; raise \
                 time.courant, or lower time.end or the cells"
            )));
        }
        // A tiny end time over a huge time step underflows to zero steps; the run then takes one
        // step of the end time's length, so that quotient is not checked from below.
        assert!(
            steps_needed.is_finite(),
            "a quotient of more than {STEPS_MAX} steps, infinity too, was refused above"
        );
        assert!(end > 0.0, "the settings hold a positive end time");
        Ok(())
    }

    /// Sets the state, the time and the steps of a checkpoint in place of the initial conditions,
    /// so that the next step is the one that the run which wrote the checkpoint took next
    /// (`crate::restart`). The solver must have taken no step. `blocks` holds the values of each
    /// of its blocks, in order, as `crate::output` reads them back: the interior cells of each
    /// variable in turn, x fastest. The ghost cells are not set: each stage fills them before it
    /// reads them. The caller has checked that the blocks have the solver's cells and variables.
    ///
    /// # Errors
    ///
    /// [`InitReason::Configuration`] when `time` is not before the end time, which leaves the
    /// run no step to take; [`InitReason::NonFinite`], naming the block, when an interior value
    /// is not finite; [`InitReason::Inadmissible`], naming the block, the cell and the variable,
    /// when the state of an interior cell is not admissible. The time and the steps then stay
    /// those of the initial conditions.
    pub fn restore(
        &mut self,
        time: f64,
        steps: StepCount,
        blocks: &[Box<[f64]>],
    ) -> Result<(), InitError> {
        assert_eq!(self.steps, StepCount::new(0), "a solver is restored before its first step");
        assert!(time.is_finite(), "a checkpoint's time is finite: {time}");
        assert!(time >= 0.0, "a checkpoint's time is not negative: {time}");
        let end = self.settings.end;
        if time >= end {
            return Err(configuration_error(format!(
                "the checkpoint is at time {time:e}, not before time.end = {end:e}, so the run has \
                 no step left; set a later end time with --set time.end=<time>"
            )));
        }
        let layout = self.state.layout();
        let extent = layout.shape().extents().row;
        let mut sources = blocks.iter();
        for (_, mut block) in self.state.blocks_mut() {
            let values = sources.next().expect("one block of values per block of the solver");
            let mut rows = values.chunks_exact(extent.interior.to_usize());
            for (variable, position) in interior_rows(layout) {
                let source = rows.next().expect("the values hold every interior row of the block");
                let row = block.state_mut().row_mut(variable, position);
                interior_of_mut(row, extent).copy_from_slice(source);
            }
            assert!(rows.next().is_none(), "every row of the values is restored");
            assert!(rows.remainder().is_empty(), "the values are whole rows");
        }
        assert!(sources.next().is_none(), "every block of values is restored");
        backstop::<P::Combination>(&self.state, &self.parameters)
            .map_err(|refused| state_error("the checkpoint's state is", refused))?;
        self.time = time;
        self.steps = steps;
        Ok(())
    }

    /// Advances to exactly `time`, at least the time reached, one step after another.
    ///
    /// # Errors
    ///
    /// The first step's [`StepError`], or [`StepReason::StepLimit`] when the run would take
    /// more than [`STEPS_MAX`] steps.
    pub fn advance_to(&mut self, time: f64) -> Result<(), StepError> {
        assert!(time.is_finite(), "a run advances to a finite time: {time}");
        assert!(time >= self.time, "a run never goes back in time: {time} < {}", self.time);
        // One pass more than the steps left: in it, either the time is reached, or the step
        // at STEPS_MAX steps returns the step limit's error.
        for _ in self.steps.value()..=STEPS_MAX {
            if self.time >= time {
                assert_eq!(self.time.to_bits(), time.to_bits(), "a run ends exactly at its time");
                return Ok(());
            }
            let time_before = self.time;
            let time_step = self.step(time)?;
            assert!(time_step > 0.0, "each step has a positive length");
            assert!(self.time > time_before, "each step moves the time forward from {time_before}");
        }
        unreachable!("the pass at {STEPS_MAX} steps reaches the time or returns the limit's error")
    }

    /// Takes one step toward `end`, later than the time reached, and returns its length: the
    /// CFL time step, or the time left to `end` if that is shorter, so that the run ends at
    /// `end` exactly.
    ///
    /// # Errors
    ///
    /// [`StepReason::NonFinite`], naming the block, if the state that the step reads holds a
    /// value that is not finite: state set from outside a step, such as a restart's. A value
    /// that the step itself makes non-finite is a bug and panics in the kernels' assertions
    /// (see the module documentation). [`StepReason::Inadmissible`], naming the block, the cell
    /// and the variable, if the state of a cell that the step reads is not admissible, such as one
    /// that the step before left with a negative pressure. [`StepReason::StepLimit`] if the run has
    /// taken [`STEPS_MAX`] steps; [`StepReason::TimeStep`] if the time step is not a positive
    /// finite number, or is too short to move the time. The state, the time and the steps then
    /// stay those before the step.
    pub fn step(&mut self, end: f64) -> Result<f64, StepError> {
        assert!(end.is_finite(), "a step goes toward a finite time: {end}");
        assert!(end > self.time, "a step goes toward a later time: {end} <= {}", self.time);
        if self.steps.value() == STEPS_MAX {
            return Err(self.step_limit_error());
        }
        self.backstop_step()?;
        let Some((speed, time_step_cfl)) = self.time_step_cfl() else {
            let message = format!("step {}: {}", self.steps.value(), self.time_step_refusal());
            return Err(StepError { reason: StepReason::TimeStep, message: message.into() });
        };
        let remaining = end - self.time;
        let reaches_end = remaining <= time_step_cfl;
        let (time_step, time_next) =
            if reaches_end { (remaining, end) } else { (time_step_cfl, self.time + time_step_cfl) };
        if time_next <= self.time {
            let message = format!(
                "step {} at time {:e}: the time step {time_step:e} is too short to move the \
                 time, which rounds back to itself; raise time.courant, or lower the cells",
                self.steps.value(),
                self.time,
            );
            return Err(StepError { reason: StepReason::TimeStep, message: message.into() });
        }
        assert!(time_step > 0.0, "a step moves time forward");
        assert!(time_step <= time_step_cfl, "no step is longer than the CFL step");

        self.registers_start();
        for stage in <P::Combination as Combination>::INTEGRATOR.stages() {
            self.stage(stage, time_step);
        }
        self.time = time_next;
        self.steps = StepCount::new(self.steps.value() + 1);
        self.signal_speed = speed;
        Ok(time_step)
    }

    /// The error for a run that has taken [`STEPS_MAX`] steps.
    fn step_limit_error(&self) -> StepError {
        assert_eq!(self.steps.value(), STEPS_MAX, "the limit is reached only at STEPS_MAX");
        assert!(self.time.is_finite(), "the time reached is finite");
        let message = format!(
            "the run has taken {STEPS_MAX} steps, the most a run may take, at time {:e}; raise \
             time.courant, or lower time.end or the cells",
            self.time,
        );
        StepError { reason: StepReason::StepLimit, message: message.into() }
    }

    /// Runs the per-block backstop on the state that the step reads, before its stages.
    fn backstop_step(&self) -> Result<(), StepError> {
        assert!(self.time.is_finite(), "the time reached is finite");
        backstop::<P::Combination>(&self.state, &self.parameters).map_err(|refused| {
            let (reason, rule) = match refused.fault {
                Fault::NonFinite { .. } => {
                    (StepReason::NonFinite, "NaN is always a bug (ADR-0005)")
                }
                Fault::Inadmissible(_) => (
                    StepReason::Inadmissible,
                    "the state is not admissible, and nothing changes it to admit it",
                ),
            };
            let message = format!(
                "step {} at time {:e}, before its stages: {refused}; {rule}",
                self.steps.value(),
                self.time,
            );
            StepError { reason, message: message.into() }
        })
    }

    /// Why the CFL time step ν Δx / s is not a positive finite number, naming what to change.
    fn time_step_refusal(&self) -> String {
        assert!(self.time_step_cfl().is_none(), "the CFL time step is not positive and finite");
        let Settings { courant, spacing, .. } = self.settings;
        time_step_refusal_of(CflFactors { speed: self.signal_speed_max_now(), courant, spacing })
    }

    /// The largest signal speed of the state along the active axis and the CFL time step
    /// ν Δx / s, or `None` if that is not a positive finite number.
    fn time_step_cfl(&self) -> Option<(f64, f64)> {
        let speed = self.signal_speed_max_now();
        let Settings { courant, spacing, .. } = self.settings;
        let time_step = courant * spacing / speed;
        assert!(courant > 0.0, "the Courant number is positive");
        assert!(spacing > 0.0, "the cell length is positive");
        // A positive finite step comes only from a positive speed: a zero speed gives an infinite
        // step, and `signal_speed_max_now` asserts that the speed is neither negative nor NaN.
        (time_step > 0.0 && time_step.is_finite()).then_some((speed, time_step))
    }

    /// The largest signal speed of any interior cell along the active axis, in the state now.
    fn signal_speed_max_now(&self) -> f64 {
        let frame = Frame::<P::Combination>::new(&self.parameters, self.settings.direction);
        let speed = signal_speed_max(&self.state, &frame);
        assert!(speed >= 0.0, "a signal speed is not negative: {speed}");
        speed
    }

    /// Sets S2 to zero and S3 to S1, in the interior of every block, as a step starts.
    fn registers_start(&mut self) {
        let layout = self.state.layout();
        assert_eq!(self.accumulated.layout(), layout, "S2 has the layout of S1");
        assert_eq!(self.initial.layout(), layout, "S3 has the layout of S1");
        let extent = layout.shape().extents().row;
        for (_, mut accumulated) in self.accumulated.blocks_mut() {
            for (variable, position) in interior_rows(layout) {
                let row = accumulated.state_mut().row_mut(variable, position);
                interior_of_mut(row, extent).fill(0.0);
            }
        }
        for ((_, current), (_, mut initial)) in self.state.blocks().zip(self.initial.blocks_mut()) {
            let rows = current.state();
            for (variable, position) in interior_rows(layout) {
                let source = interior_of(rows.row(variable, position), extent);
                let row = initial.state_mut().row_mut(variable, position);
                interior_of_mut(row, extent).copy_from_slice(source);
            }
        }
    }

    /// Runs one stage of the integrator with the step `time_step`: the phases of ADR-0038.
    fn stage(&mut self, stage: &Stage, time_step: f64) {
        assert!(stage.is_finite(), "a stage's coefficients are finite: {stage:?}");
        assert!(stage.beta > 0.0, "a stage adds a positive fraction of the step: {stage:?}");
        if cfg!(debug_assertions) {
            ghosts_invalidate(&mut self.state);
        }
        for (_, mut block) in self.state.blocks_mut() {
            for (face, boundary) in self.settings.boundaries {
                match boundary {
                    Boundary::Periodic => self.periodic.fill_face(&mut block, face),
                    Boundary::Outflow => self.outflow.fill_face(&mut block, face),
                }
            }
        }
        let frame = Frame::<P::Combination>::new(&self.parameters, self.settings.direction);
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        rates_compute(
            &self.state,
            RatePools { fluxes: &mut self.fluxes, sources: self.sources.as_mut() },
            &mut self.scratch,
            &frame,
        );
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        registers_combine(stage, &mut self.state, &mut self.accumulated, &self.initial);
        let (direction, stage_step) = (self.settings.direction, stage.beta * time_step);
        fluxes_apply::<P::Combination>(&mut self.state, &self.fluxes, direction, stage_step);
        if let Some(sources) = &self.sources {
            sources_apply::<P::Combination>(&mut self.state, sources, direction, stage_step);
        }
    }

    /// Returns the problem.
    #[must_use]
    pub const fn problem(&self) -> &P {
        &self.problem
    }

    /// Returns the simulation time reached.
    #[must_use]
    pub const fn time(&self) -> f64 {
        self.time
    }

    /// Returns the end time of the configuration.
    #[must_use]
    pub const fn end_time(&self) -> f64 {
        self.settings.end
    }

    /// Returns the steps taken.
    #[must_use]
    pub const fn steps(&self) -> StepCount {
        self.steps
    }

    /// Returns the largest signal speed that the last step's time step came from: zero before
    /// the first step.
    #[must_use]
    pub const fn signal_speed_max(&self) -> f64 {
        self.signal_speed
    }

    /// Returns the run's directory of the configuration, which its outputs are written to.
    #[must_use]
    pub fn run_directory(&self) -> &str {
        &self.settings.run_directory
    }

    /// Iterates over the blocks, for reading: their layout, geometry and state.
    pub fn blocks(&self) -> impl Iterator<Item = (BlockIndex, Block<'_>)> {
        self.state.blocks()
    }
}

/// Whether `schema` lists every key of [`SOLVER_KEYS`], each with its kind.
#[must_use]
pub fn schema_holds_solver_keys(schema: &[Key]) -> bool {
    assert!(!schema.is_empty(), "a schema has keys");
    SOLVER_KEYS.iter().all(|key| schema.contains(key))
}

/// Reads and checks the solver's keys.
fn settings_read<C: Combination>(config: &Config) -> Result<Settings, InitError> {
    let (interior, direction, cells) = mesh_read::<C>(config)?;
    let boundaries = boundaries_read::<C>(config)?;
    let courant = config.float(KEY_COURANT.name);
    let limit = const {
        assert!(
            C::COURANT_MAX > 0.0 && C::COURANT_MAX <= 1.0,
            "a combination's Courant limit lies in (0, 1], the values time.courant may take",
        );
        C::COURANT_MAX
    };
    if courant > limit {
        return Err(configuration_error(format!(
            "{key} = {courant} is above {limit}, the largest Courant number of the run's \
             combination of reconstruction, Riemann solver and integrator; set {key} to at most \
             {limit}",
            key = KEY_COURANT.name,
        )));
    }
    let end = config.float(KEY_END.name);
    if end <= 0.0 {
        return Err(configuration_error(format!(
            "time.end = {end} is not after the start at time 0; set a positive end time"
        )));
    }
    let budget_value = config.integer(KEY_BUDGET.name);
    let Some(budget) = u64::try_from(budget_value).ok().filter(|bytes| *bytes > 0) else {
        return Err(configuration_error(format!(
            "memory.budget_bytes = {budget_value} is not positive; set the bytes the blocks may \
             take"
        )));
    };
    let run_directory = run_directory_read(config)?;
    let spacing = 1.0 / f64::from(cells.value());
    assert!(courant > 0.0, "Config::parse checks that the Courant number is positive");
    assert!(courant <= 1.0, "Config::parse checks that the Courant number is at most 1");
    assert!(spacing > 0.0, "a cell of the unit cube has a positive length");
    Ok(Settings { interior, direction, boundaries, spacing, courant, end, budget, run_directory })
}

/// Reads the cells along each axis, and checks that exactly one axis is active, that the system
/// runs along it, that it holds at least the ghost width and that the block's values fit in
/// `u32`, so that a size the configuration's kind allows is refused here, not by an assertion in
/// `mesh` or in the system's face frame.
fn mesh_read<C: Combination>(
    config: &Config,
) -> Result<(InteriorCells, Direction, CellCount), InitError> {
    let keys = [KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z];
    let cells = keys.map(|key| config.cells(key.name));
    let [row, along_y, along_z] = cells;
    let interior = InteriorCells { row, along_y, along_z };
    let mut active =
        Direction::ALL.into_iter().zip(keys).zip(cells).filter(|(_, count)| count.value() > 1);
    let Some(((direction, key), count)) = active.next() else {
        return Err(configuration_error(
            "mesh.cells_x, mesh.cells_y and mesh.cells_z are all 1: a run needs one axis with \
             more than one cell"
                .to_owned(),
        ));
    };
    if let Some(((_, other), other_count)) = active.next() {
        return Err(configuration_error(format!(
            "{} = {} and {} = {} make two axes active, and M0 runs 1D problems; set every axis \
             but one to 1 cell",
            key.name,
            count.value(),
            other.name,
            other_count.value(),
        )));
    }
    direction_check::<SystemOf<C>>(direction, count)?;
    let ghosts = C::Reconstruction::GHOST_WIDTH;
    if count < ghosts {
        return Err(configuration_error(format!(
            "{} = {} is below the ghost width {} of the reconstruction; use at least {} cells",
            key.name,
            count.value(),
            ghosts.value(),
            ghosts.value(),
        )));
    }
    if !BlockLayout::fits(interior, ghosts, SystemOf::<C>::COUNT) {
        return Err(configuration_error(format!(
            "{} = {} is too large: a block's values, ghost cells included, must be at most \
             u32::MAX ({}); use fewer cells",
            key.name,
            count.value(),
            u32::MAX,
        )));
    }
    assert!(count.value() > 1, "the active axis has more than one cell");
    assert!(count >= ghosts, "the active axis holds the ghost width");
    let has_axis = SystemOf::<C>::DIRECTIONS.contains(&direction);
    assert!(has_axis, "the system has a face frame along the active axis");
    Ok((interior, direction, count))
}

/// The key of the cells along `direction`.
const fn key_of_cells(direction: Direction) -> Key {
    match direction {
        Direction::AlongX => KEY_CELLS_X,
        Direction::AlongY => KEY_CELLS_Y,
        Direction::AlongZ => KEY_CELLS_Z,
    }
}

/// Checks that the system `S` runs along `direction`, the active axis, which has `count` cells. A
/// refusal names the key, the system and the keys of the axes that it runs along.
fn direction_check<S: Variables>(direction: Direction, count: CellCount) -> Result<(), InitError> {
    const { assert!(!S::DIRECTIONS.is_empty(), "a system runs along an axis") };
    assert!(count.value() > 1, "the active axis has more than one cell");
    if S::DIRECTIONS.contains(&direction) {
        return Ok(());
    }
    let key = key_of_cells(direction).name;
    let allowed: Vec<&str> =
        S::DIRECTIONS.iter().map(|&allowed| key_of_cells(allowed).name).collect();
    assert!(!allowed.contains(&key), "the refusal does not send the user back to {key}");
    Err(configuration_error(format!(
        "{key} = {} makes an axis active that {} does not run along; set {key} to 1, and the \
         cells with {}",
        count.value(),
        type_name_last::<S>(),
        allowed.join(" or "),
    )))
}

/// The last segment of the path of the type `T`, which names it in a message. `T` has no type
/// parameters, whose paths would be cut too.
fn type_name_last<T>() -> &'static str {
    let path = type_name::<T>();
    assert!(!path.contains('<'), "the type has no type parameters: {path}");
    let last = path.rsplit("::").next().unwrap_or(path);
    assert!(!last.is_empty(), "a type has a name: {path}");
    last
}

/// Reads the boundary condition of the domain, which each face of the block takes, and checks
/// that the combination allows it. A refusal names the key, the combination and what it allows.
fn boundaries_read<C: Combination>(config: &Config) -> Result<[(Face, Boundary); 6], InitError> {
    const { assert!(!C::BOUNDARIES.is_empty(), "a combination allows a boundary condition") };
    let key = KEY_BOUNDARY.name;
    let name = config.text(key);
    let named = || Boundary::ALL.into_iter().filter(|boundary| boundary.name() == name);
    assert!(named().count() <= 1, "no two boundary conditions share a name: {name:?}");
    let known = named().next();
    if let Some(boundary) = known.filter(|boundary| C::BOUNDARIES.contains(boundary)) {
        return Ok(Face::ALL.map(|face| (face, boundary)));
    }
    let wrong = if known.is_some() {
        "is not a boundary condition that the run's combination allows"
    } else {
        "is not a boundary condition of nami"
    };
    let allowed: Vec<String> =
        C::BOUNDARIES.iter().map(|boundary| format!("{:?}", boundary.name())).collect();
    let combination = type_name_last::<C>();
    Err(configuration_error(format!(
        "{key} = {name:?} {wrong}; set it to one that {combination} allows: {}",
        allowed.join(" or "),
    )))
}

/// Reads the run's directory and checks that it is not empty and that every output's path in it
/// stays under the bytes that `ndf::write` opens without allocating.
fn run_directory_read(config: &Config) -> Result<Box<str>, InitError> {
    let directory = config.text(KEY_RUN_DIRECTORY.name);
    if directory.is_empty() {
        return Err(configuration_error(
            "run.directory is empty; name a directory, such as \".\"".to_owned(),
        ));
    }
    let length = u32::try_from(directory.len()).ok();
    let Some(bytes) = length.filter(|bytes| *bytes < RUN_DIRECTORY_BYTES_LIMIT) else {
        return Err(configuration_error(format!(
            "run.directory is {} bytes long; it must be shorter than \
             {RUN_DIRECTORY_BYTES_LIMIT} bytes, so that each output's path stays under \
             {PATH_BYTES_LIMIT} bytes; choose a shorter directory",
            directory.len(),
        )));
    };
    assert!(bytes > 0, "the directory is named");
    assert!(bytes < PATH_BYTES_LIMIT, "the directory leaves room in a path");
    Ok(directory.into())
}

/// Whether the combination `C` has a source term, which takes a pool and phase 5 of each stage.
const fn has_source<C: Combination>() -> bool {
    <C::Source as SourceTerm<SystemOf<C>>>::PRESENT
}

/// Allocates the pools of the 3S* registers and the face fluxes, and that of the sources if the
/// combination has a source term, each with an equal share of what the budget leaves after the
/// scratch arrays.
fn pools_allocate<C: Combination>(
    layout: BlockLayout,
    budget: u64,
) -> Result<([Pool; 4], Option<Pool>), InitError> {
    let block_bytes = u64::from(layout.values().value()) * VALUE_BYTES;
    let (pools, held) = if has_source::<C>() {
        (REGISTERS + FLUX_POOLS + SOURCE_POOLS, "registers, flux and source arrays")
    } else {
        (REGISTERS + FLUX_POOLS, "registers and flux arrays")
    };
    let needed = (pools + SCRATCH_ARRAYS) * block_bytes;
    if budget < needed {
        return Err(configuration_error(format!(
            "memory.budget_bytes = {budget} does not hold one block: its {pools} {held} and the \
             {SCRATCH_ARRAYS} scratch arrays of {block_bytes} bytes each need {needed} bytes; \
             raise it to at least {needed}"
        )));
    }
    let share = MemoryBudget { bytes: (budget - SCRATCH_ARRAYS * block_bytes).div_euclid(pools) };
    assert!(share.bytes >= block_bytes, "each pool's share holds a block");
    assert!(share.bytes.saturating_mul(pools) <= budget, "the pools fit the budget");
    let allocate = || {
        Pool::new(layout, share).map_err(|error| {
            configuration_error(format!("memory.budget_bytes = {budget}: {error}; lower it"))
        })
    };
    let mut allocated = [None, None, None, None];
    for slot in &mut allocated {
        *slot = Some(allocate()?);
    }
    let sources = has_source::<C>().then(allocate).transpose()?;
    Ok((allocated.map(|pool| pool.expect("the loop allocates every pool")), sources))
}

/// The geometry of one block that covers the unit cube with `interior` cells.
fn unit_cube(interior: InteriorCells) -> Geometry {
    let axis = |cells: CellCount| {
        assert!(cells.value() > 0, "an axis has a cell");
        AxisGeometry { origin: 0.0, spacing: 1.0 / f64::from(cells.value()) }
    };
    let geometry = Geometry {
        row: axis(interior.row),
        along_y: axis(interior.along_y),
        along_z: axis(interior.along_z),
    };
    // Each axis asserts a cell, so its origin is 0 and its spacing 1/N is finite and positive,
    // and `Pool::take`, `Block::new` and `BlockMut::new` assert the same of the geometry again.
    // #[gamma::skip(stmt.delete_call, reason = "an assertion that holds, as said above")]
    geometry.assert_admissible();
    geometry
}

/// The positions of an axis's interior cells.
fn interior_span(extent: AxisExtent) -> Range<u32> {
    let start = extent.ghosts.value();
    assert!(extent.interior.value() > 0, "an axis has an interior cell");
    start..start + extent.interior.value()
}

/// The positions of an axis's cells, ghost cells included.
fn cells_span(extent: AxisExtent) -> Range<u32> {
    let end = extent.interior.value() + 2 * extent.ghosts.value();
    assert!(end > 0, "an axis has a cell");
    0..end
}

/// The positions of an axis's faces, from the face below its first interior cell to the face
/// above its last, each at the position of the cell above it.
fn faces_span(extent: AxisExtent) -> Range<u32> {
    let start = extent.ghosts.value();
    assert!(start > 0, "an axis with faces has ghost cells");
    start..start + extent.interior.value() + 1
}

/// The positions of an axis's interior cells, as indices.
fn interior(extent: AxisExtent) -> impl Iterator<Item = CellIndex> {
    let span = interior_span(extent);
    assert!(!span.is_empty(), "an axis has interior cells");
    span.map(CellIndex::new)
}

/// The variables of a block of `layout`.
fn variables(layout: BlockLayout) -> impl Iterator<Item = VariableIndex> + Clone {
    assert!(layout.variables().value() > 0, "a block holds a variable");
    (0..layout.variables().value()).map(VariableIndex::new)
}

/// The positions of a set of rows along y and along z, named at the call site so that the two
/// cannot be swapped.
#[derive(Clone, Debug)]
struct RowSpans {
    /// The positions along y (j).
    along_y: Range<u32>,
    /// The positions along z (k).
    along_z: Range<u32>,
}

/// The rows at the positions of `spans`, k slowest.
fn rows_of(spans: RowSpans) -> impl Iterator<Item = RowPosition> {
    let RowSpans { along_y, along_z } = spans;
    assert!(!along_y.is_empty(), "the rows have a position along y");
    assert!(!along_z.is_empty(), "the rows have a position along z");
    along_z.flat_map(move |plane| {
        along_y.clone().map(move |column| RowPosition {
            along_y: CellIndex::new(column),
            along_z: CellIndex::new(plane),
        })
    })
}

/// The interior rows of a block with `extents`.
fn interior_positions(extents: Extents) -> impl Iterator<Item = RowPosition> {
    assert!(extents.row.interior.value() > 0, "a block has interior cells along x");
    rows_of(RowSpans {
        along_y: interior_span(extents.along_y),
        along_z: interior_span(extents.along_z),
    })
}

/// Every variable and every interior row of a block of `layout`.
fn interior_rows(layout: BlockLayout) -> impl Iterator<Item = (VariableIndex, RowPosition)> {
    let extents = layout.shape().extents();
    assert!(layout.values().value() > 0, "a block holds values");
    variables(layout)
        .flat_map(move |variable| interior_positions(extents).map(move |row| (variable, row)))
}

/// Every variable and every row of a block of `layout`, ghost rows included.
fn all_rows(layout: BlockLayout) -> impl Iterator<Item = (VariableIndex, RowPosition)> {
    let Extents { along_y, along_z, .. } = layout.shape().extents();
    assert!(layout.values().value() > 0, "a block holds values");
    let spans = RowSpans { along_y: cells_span(along_y), along_z: cells_span(along_z) };
    variables(layout)
        .flat_map(move |variable| rows_of(spans.clone()).map(move |row| (variable, row)))
}

/// The rows that hold the faces normal to `direction`, y or z, of the interior: the faces at
/// every interior row along the other axis.
fn face_rows(extents: Extents, direction: Direction) -> impl Iterator<Item = RowPosition> {
    assert_ne!(direction, Direction::AlongX, "faces between rows are normal to y or z");
    let (along_y, along_z) = match direction {
        Direction::AlongY => (faces_span(extents.along_y), interior_span(extents.along_z)),
        Direction::AlongZ => (interior_span(extents.along_y), faces_span(extents.along_z)),
        Direction::AlongX => panic!("the faces normal to x lie within the rows"),
    };
    rows_of(RowSpans { along_y, along_z })
}

/// The position of `position` along `direction`, y or z.
fn along_of(position: RowPosition, direction: Direction) -> u32 {
    assert_ne!(direction, Direction::AlongX, "a row has a position along y and z only");
    match direction {
        Direction::AlongY => position.along_y.value(),
        Direction::AlongZ => position.along_z.value(),
        Direction::AlongX => panic!("a row has no position along x"),
    }
}

/// The row at `along` along `direction`, y or z, and at the position of `position` along the
/// other axis.
fn row_at(position: RowPosition, direction: Direction, along: u32) -> RowPosition {
    let moved = match direction {
        Direction::AlongY => RowPosition { along_y: CellIndex::new(along), ..position },
        Direction::AlongZ => RowPosition { along_z: CellIndex::new(along), ..position },
        Direction::AlongX => panic!("a row has no position along x"),
    };
    assert_eq!(along_of(moved, direction), along, "the row lies at `along`");
    moved
}

/// The interior cells of a row.
fn interior_of(row: &[f64], extent: AxisExtent) -> &[f64] {
    let start = extent.ghosts.to_usize();
    let cells = row.get(start..start + extent.interior.to_usize());
    let interior = cells.expect("a row holds its interior cells");
    assert_eq!(CellCount::from_usize(interior.len()), extent.interior, "the interior's cells");
    interior
}

/// The interior cells of a row, for writing.
fn interior_of_mut(row: &mut [f64], extent: AxisExtent) -> &mut [f64] {
    let start = extent.ghosts.to_usize();
    let cells = row.get_mut(start..start + extent.interior.to_usize());
    let interior = cells.expect("a row holds its interior cells");
    assert_eq!(CellCount::from_usize(interior.len()), extent.interior, "the interior's cells");
    interior
}

/// The faces of a row's interior along x, from the face below its first interior cell to the
/// face above its last: one more than its interior cells.
fn faces_of(row: &[f64], extent: AxisExtent) -> &[f64] {
    assert!(extent.ghosts.value() > 0, "the face above the last cell is stored in a ghost cell");
    let start = extent.ghosts.to_usize();
    let found = row.get(start..=start + extent.interior.to_usize());
    found.expect("a row with ghost cells holds the faces of its interior")
}

/// The faces of a row's interior along x, for writing.
fn faces_of_mut(row: &mut [f64], extent: AxisExtent) -> &mut [f64] {
    assert!(extent.ghosts.value() > 0, "the face above the last cell is stored in a ghost cell");
    let start = extent.ghosts.to_usize();
    let found = row.get_mut(start..=start + extent.interior.to_usize());
    found.expect("a row with ghost cells holds the faces of its interior")
}

/// The value of `variable` in `cell`: a typed gather.
fn gather(rows: Rows<'_, f64>, variable: VariableIndex, cell: CellPosition) -> f64 {
    let row = CellSlice::new(rows.row(variable, cell.row));
    row[cell.along_x]
}

/// Writes `value` to `variable` in `cell`.
fn scatter(rows: &mut RowsMut<'_, f64>, variable: VariableIndex, cell: CellPosition, value: f64) {
    let mut row = CellSliceMut::new(rows.row_mut(variable, cell.row));
    row[cell.along_x] = value;
}

/// Sets every ghost cell of every block of `state` to NaN, in every variable, and no interior cell,
/// so that a ghost cell which the fills of a stage leave out does not keep the finite value of an
/// earlier stage (`TIGER_STYLE.md`, Ghost cells and buffer bleeds).
fn ghosts_invalidate(state: &mut Pool) {
    let layout = state.layout();
    let Extents { row: extent, along_y, along_z } = layout.shape().extents();
    assert!(state.taken().value() > 0, "a run has a block");
    let (interior_y, interior_z) = (interior_span(along_y), interior_span(along_z));
    for (_, mut block) in state.blocks_mut() {
        for (variable, position) in all_rows(layout) {
            let row = block.state_mut().row_mut(variable, position);
            let (low, rest) = row.split_at_mut(extent.ghosts.to_usize());
            let (cells, high) = rest.split_at_mut(extent.interior.to_usize());
            assert_eq!(low.len(), high.len(), "a row has as many ghost cells on each side");
            low.fill(f64::NAN);
            high.fill(f64::NAN);
            let is_interior = interior_y.contains(&position.along_y.value())
                && interior_z.contains(&position.along_z.value());
            if !is_interior {
                cells.fill(f64::NAN);
            }
        }
    }
}

/// The per-block backstop: the first cell of a block's interior that holds a value that is not
/// finite, or, in a block whose values are all finite, whose state is not admissible under
/// `parameters`, the system's in the global frame.
fn backstop<C: Combination>(state: &Pool, parameters: &ParametersOf<C>) -> Result<(), Refused> {
    assert!(state.taken().value() > 0, "a run has a block");
    assert!(state.taken() <= state.capacity(), "no more blocks are taken than fit");
    for (block, contents) in state.blocks() {
        let layout = contents.layout();
        let rows = contents.state();
        let found =
            non_finite(layout, rows).or_else(|| inadmissible::<C>(layout, rows, parameters));
        if let Some((CellPosition { row, along_x }, fault)) = found {
            let extents = layout.shape().extents();
            let cell = [
                along_x.value() - extents.row.ghosts.value(),
                row.along_y.value() - extents.along_y.ghosts.value(),
                row.along_z.value() - extents.along_z.ghosts.value(),
            ];
            let interior = [extents.row, extents.along_y, extents.along_z];
            let inside =
                cell.iter().zip(interior).all(|(offset, axis)| *offset < axis.interior.value());
            assert!(inside, "the refused cell {cell:?} lies in the interior");
            return Err(Refused { block, cell, fault });
        }
    }
    Ok(())
}

/// The first value of the interior of a block with `layout` and `rows` that is not finite, with its
/// cell: the variables in order, each one's cells in memory order.
fn non_finite(layout: BlockLayout, rows: Rows<'_, f64>) -> Option<(CellPosition, Fault)> {
    let extent = layout.shape().extents().row;
    assert_eq!(rows.shape(), layout.shape(), "the rows are the block's");
    let mut positions = interior_rows(layout);
    let (variable, row) = positions
        .find(|(variable, row)| !all_finite(interior_of(rows.row(*variable, *row), extent)))?;
    let cells = interior_of(rows.row(variable, row), extent);
    let (value, along_x) = cells
        .iter()
        .zip(interior(extent))
        .find(|(value, _)| !value.is_finite())
        .expect("a row that is not all finite holds a value that is not finite");
    Some((CellPosition { row, along_x }, Fault::NonFinite { variable, value: *value }))
}

/// The first cell, in memory order, of the interior of a block with `layout` and finite `rows`
/// whose state is not admissible under `parameters`, with the variable that makes it so.
fn inadmissible<C: Combination>(
    layout: BlockLayout,
    rows: Rows<'_, f64>,
    parameters: &ParametersOf<C>,
) -> Option<(CellPosition, Fault)> {
    let extents = layout.shape().extents();
    assert_eq!(rows.shape(), layout.shape(), "the rows are the block's");
    assert_eq!(layout.variables(), SystemOf::<C>::COUNT, "the block holds the system's variables");
    let mut cells = interior_positions(extents)
        .flat_map(|row| interior(extents.row).map(move |along_x| CellPosition { row, along_x }));
    cells.find_map(|cell| {
        let conserved = SystemOf::<C>::conserved_load(|index| gather(rows, index, cell));
        let found = SystemOf::<C>::inadmissible_variable(conserved, parameters)?;
        Some((cell, Fault::Inadmissible(found)))
    })
}

/// The equation system's parameters for the faces normal to one direction: in the global frame,
/// for the conversions of a cell's state, and in the face frame, for the Riemann solver and the
/// signal speed.
struct Frame<C: Combination> {
    /// The direction of the face normals.
    direction: Direction,
    /// The parameters in the global frame.
    global: ParametersOf<C>,
    /// The parameters in the frame of a face normal to `direction`.
    face: ParametersOf<C>,
}

impl<C: Combination> Frame<C> {
    /// The parameters `global` for the faces normal to `direction`.
    fn new(global: &ParametersOf<C>, direction: Direction) -> Self {
        let face = global.to_face_frame(direction);
        Self { direction, global: *global, face }
    }
}

/// The largest signal speed of any interior cell of `state` along the direction of `frame`.
fn signal_speed_max<C: Combination>(state: &Pool, frame: &Frame<C>) -> f64 {
    let mut speed_max = 0.0_f64;
    assert!(state.taken().value() > 0, "a run has a block");
    for (_, block) in state.blocks() {
        let extents = block.layout().shape().extents();
        let rows = block.state();
        let cells = interior_positions(extents).flat_map(|row| {
            interior(extents.row).map(move |along_x| CellPosition { row, along_x })
        });
        for cell in cells {
            let conserved = SystemOf::<C>::conserved_load(|index| gather(rows, index, cell));
            let primitive = SystemOf::<C>::primitive_from_conserved(conserved, &frame.global);
            let face = primitive.to_face_frame(frame.direction);
            let speed = SystemOf::<C>::signal_speed_max(face, &frame.face);
            assert!(speed >= 0.0, "a bound on the signal speed is not negative: {speed}");
            // #[gamma::skip(relational.gt_to_ge, reason = "a tie keeps a speed of equal value")]
            speed_max = if speed > speed_max { speed } else { speed_max };
        }
    }
    // The loop's assertion keeps out NaN and negative speeds; an infinite one is returned, so
    // that the time step's refusal names it.
    speed_max
}

/// Computes the face fluxes of every block along the direction of `frame` from the state, and the
/// source of every interior cell if the combination has one, into the pools of `rates`.
fn rates_compute<C: Combination>(
    state: &Pool,
    rates: RatePools<'_>,
    scratch: &mut Scratch,
    frame: &Frame<C>,
) {
    let layout = state.layout();
    let RatePools { fluxes, sources } = rates;
    assert_eq!(fluxes.layout(), layout, "the fluxes have the state's layout");
    assert_eq!(sources.is_some(), has_source::<C>(), "a pool for the source, if there is one");
    let mut source_blocks = sources.map(Pool::blocks_mut);
    let (shape, count) = (layout.shape(), layout.variables());
    let Scratch { primitive, left, right } = scratch;
    assert_eq!(
        CellCount::from_usize(primitive.len()),
        layout.values(),
        "the scratch holds a block"
    );
    for ((_, block), (_, mut flux_block)) in state.blocks().zip(fluxes.blocks_mut()) {
        let mut primitive_rows = RowsMut::new(shape, count, primitive);
        primitives_compute::<C>(block.state(), &mut primitive_rows, frame);
        let mut faces = FaceStates {
            left: RowsMut::new(shape, count, left),
            right: RowsMut::new(shape, count, right),
        };
        let cells = primitive_rows.as_rows();
        let flux_rows = flux_block.state_mut();
        if frame.direction == Direction::AlongX {
            fluxes_along_row::<C>(cells, &mut faces, flux_rows, frame);
        } else {
            fluxes_across_rows::<C>(cells, &mut faces, flux_rows, frame);
        }
        if let Some(blocks) = &mut source_blocks {
            let (_, mut source_block) = blocks.next().expect("a block of sources per block");
            sources_compute::<C>(&faces, source_block.state_mut(), frame);
        }
    }
}

/// The message of the assertion, once per row and in every build, that every cell of a row
/// converted to an admissible state, so that a negative pressure that a stage leaves stops a
/// release run too (ADR-20261215-1518).
#[derive(Clone, Copy, Debug)]
struct RowInadmissible {
    /// The direction of the sweep that the row was converted for.
    direction: Direction,
    /// The row whose cells were converted, a ghost row included.
    row: RowPosition,
}

impl fmt::Display for RowInadmissible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { direction, row } = self;
        write!(
            f,
            "a cell converted to a state that is not admissible in the {direction:?} sweep, row \
             {row:?}, such as one of negative density or pressure; a checked build \
             (`release-checked`) names the check",
        )
    }
}

/// Writes the primitive variables of every cell of `state`, ghost cells included, for the sweep of
/// `frame`, and asserts once per row, in every build, that each cell's state is admissible.
fn primitives_compute<C: Combination>(
    state: Rows<'_, f64>,
    primitive: &mut RowsMut<'_, f64>,
    frame: &Frame<C>,
) {
    let extents = state.shape().extents();
    assert_eq!(primitive.shape(), state.shape(), "the primitive variables have the state's shape");
    let spans =
        RowSpans { along_y: cells_span(extents.along_y), along_z: cells_span(extents.along_z) };
    for row in rows_of(spans) {
        let mut admissible = true;
        for along_x in cells_span(extents.row).map(CellIndex::new) {
            let cell = CellPosition { row, along_x };
            let conserved = SystemOf::<C>::conserved_load(|index| gather(state, index, cell));
            let converted = SystemOf::<C>::primitive_from_conserved(conserved, &frame.global);
            admissible &= SystemOf::<C>::is_admissible(converted, &frame.global);
            SystemOf::<C>::primitive_store(converted, |index, value| {
                // #[gamma::skip(call_result.default, reason = "the call stays; its result is ()")]
                scatter(primitive, index, cell, value);
            });
        }
        assert!(admissible, "{}", RowInadmissible { direction: frame.direction, row });
    }
    assert_eq!(primitive.as_rows().shape(), state.shape(), "the shapes stay the same");
}

/// The flux at the face at `cell` from its left and right states, written to `flux` at `cell`:
/// the Riemann solver in the frame of the face. Returns the solver's flag of its checks at the
/// face, which the caller folds over the row and asserts once (ADR-20261215-1518).
#[must_use = "the flag must be asserted for the row (ADR-20261215-1518)"]
fn face_flux<C: Combination>(
    faces: &FaceStates<'_>,
    flux: &mut RowsMut<'_, f64>,
    cell: CellPosition,
    frame: &Frame<C>,
) -> bool {
    let (left_rows, right_rows) = (faces.left.as_rows(), faces.right.as_rows());
    assert_eq!(left_rows.shape(), flux.shape(), "the face states have the fluxes' shape");
    assert_eq!(right_rows.shape(), flux.shape(), "the face states have the fluxes' shape");
    let left = SystemOf::<C>::primitive_load(|index| gather(left_rows, index, cell));
    let right = SystemOf::<C>::primitive_load(|index| gather(right_rows, index, cell));
    let normal = <C::Riemann as RiemannSolver<SystemOf<C>>>::flux(
        left.to_face_frame(frame.direction),
        right.to_face_frame(frame.direction),
        &frame.face,
    );
    SystemOf::<C>::conserved_store(normal.flux.to_global_frame(frame.direction), |index, value| {
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        scatter(flux, index, cell, value);
    });
    normal.checks_pass
}

/// The message of the assertion, once per row and in every build, that every face of a row
/// passed the Riemann solver's checks, so that a wrong wave-speed bound stops a release run too
/// (ADR-20261215-1518). The face loops fold the faces' flags with `&` and assert the result.
#[derive(Clone, Copy, Debug)]
struct RowChecksFailed {
    /// The direction of the sweep.
    direction: Direction,
    /// The row whose faces were computed.
    row: RowPosition,
    /// The first face of the row whose flag is false: the cell above the face, counted from the
    /// block's first interior cell along x, y and z. The last face of a sweep has the first ghost
    /// cell above it.
    above: [u32; 3],
    /// Why that face failed.
    cause: FaceFailure,
}

/// Why a face failed the Riemann solver's checks.
#[derive(Clone, Copy, Debug)]
enum FaceFailure {
    /// The fan has no finite bounds (`SignalSpeeds::UNBOUNDED`).
    Bounds,
    /// The fan has finite bounds, and the solver's flux is not finite.
    Flux,
    /// The bounds and the flux are finite, and another of the solver's checks failed.
    Check,
}

impl fmt::Display for RowChecksFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { direction, row, above, cause } = self;
        let [along_x, along_y, along_z] = above;
        write!(
            f,
            "a face failed the Riemann solver's checks in the {direction:?} sweep, row {row:?}, at \
             the low face of cell ({along_x}, {along_y}, {along_z}): ",
        )?;
        match cause {
            FaceFailure::Bounds => write!(
                f,
                "no finite f64 bounds are known for the waves between the states on its two \
                 sides: they collide too fast, their pressures are too far apart, or a pressure \
                 or a sound speed is too large or too small",
            ),
            FaceFailure::Flux => write!(
                f,
                "the flux between the states on its two sides is not finite: a state or a speed \
                 there is too large for the flux to fit in an f64",
            ),
            FaceFailure::Check => write!(
                f,
                "its bounds and its flux are finite, and another check failed, such as that of a \
                 wave-speed bound below a state's signal speed, which a checked build \
                 (`release-checked`) names, that of the states between the waves, which \
                 overflow, underflow or rounding can lose, or that of a step of the bed, which \
                 must stay below the water's surface",
            ),
        }
    }
}

/// Why the faces of `row` at the positions `span` along x failed the Riemann solver's checks: it
/// calls the solver again at each face, up to the first whose flag is false. It runs only when the
/// row's flag is false, after the solver has returned at each of these faces.
fn row_checks_failed<C: Combination>(
    faces: &FaceStates<'_>,
    row: RowPosition,
    span: Range<u32>,
    frame: &Frame<C>,
) -> RowChecksFailed {
    assert!(!span.is_empty(), "a row whose checks failed has faces");
    let (left_rows, right_rows) = (faces.left.as_rows(), faces.right.as_rows());
    let extents = left_rows.shape().extents();
    assert_eq!(right_rows.shape().extents(), extents, "the face states have one shape");
    let failed = span.map(CellIndex::new).find_map(|along_x| {
        let cell = CellPosition { row, along_x };
        let left = SystemOf::<C>::primitive_load(|index| gather(left_rows, index, cell))
            .to_face_frame(frame.direction);
        let right = SystemOf::<C>::primitive_load(|index| gather(right_rows, index, cell))
            .to_face_frame(frame.direction);
        let speeds = SystemOf::<C>::signal_speeds(left, right, &frame.face);
        let checked = <C::Riemann as RiemannSolver<SystemOf<C>>>::flux(left, right, &frame.face);
        if checked.checks_pass {
            return None;
        }
        let cause = match (speeds.is_unbounded(), checked.flux.is_finite()) {
            (true, _) => FaceFailure::Bounds,
            (false, false) => FaceFailure::Flux,
            (false, true) => FaceFailure::Check,
        };
        Some((from_first_interior(extents, cell), cause))
    });
    let (above, cause) = failed.expect("a row whose flag is false has a face whose flag is false");
    RowChecksFailed { direction: frame.direction, row, above, cause }
}

/// The position of `cell` in a block with `extents`, counted from the block's first interior cell
/// along x, y and z.
fn from_first_interior(extents: Extents, cell: CellPosition) -> [u32; 3] {
    let axes = [extents.row, extents.along_y, extents.along_z];
    let [ghosts_x, ghosts_y, ghosts_z] = axes.map(|axis| axis.ghosts.value());
    let position = [cell.along_x, cell.row.along_y, cell.row.along_z];
    let [along_x, along_y, along_z] = position.map(CellIndex::value);
    assert!(along_x >= ghosts_x, "the cell is not a ghost cell below the interior along x");
    assert!(along_y >= ghosts_y, "the cell is not a ghost cell below the interior along y");
    assert!(along_z >= ghosts_z, "the cell is not a ghost cell below the interior along z");
    [along_x - ghosts_x, along_y - ghosts_y, along_z - ghosts_z]
}

/// The fluxes at the faces along x of every interior row: the reconstruction within each row,
/// then the Riemann solver at each face.
fn fluxes_along_row<C: Combination>(
    cells: Rows<'_, f64>,
    faces: &mut FaceStates<'_>,
    flux: &mut RowsMut<'_, f64>,
    frame: &Frame<C>,
) {
    let extents = cells.shape().extents();
    let extent = extents.row;
    assert_eq!(frame.direction, Direction::AlongX, "the faces within a row are normal to x");
    assert!(extent.ghosts.value() > 0, "x is active, so it has ghost cells");
    assert_eq!(flux.shape(), cells.shape(), "the fluxes have the cells' shape");
    let count = SystemOf::<C>::COUNT.value();
    for row in interior_positions(extents) {
        for variable in (0..count).map(VariableIndex::new) {
            let values = cells.row(variable, row);
            let left = faces_of_mut(faces.left.row_mut(variable, row), extent);
            let right = faces_of_mut(faces.right.row_mut(variable, row), extent);
            let face_row = FaceRow { direction: frame.direction, variable, row };
            C::Reconstruction::faces_along_row(values, left, right, face_row);
        }
        let mut checks_pass = true;
        for along_x in faces_span(extent).map(CellIndex::new) {
            checks_pass &= face_flux::<C>(faces, flux, CellPosition { row, along_x }, frame);
        }
        assert!(checks_pass, "{}", row_checks_failed(faces, row, faces_span(extent), frame));
    }
}

/// The fluxes at the faces normal to y or z, the direction of `frame`, between the rows of the
/// interior and at its two ends: the reconstruction across the rows around each face, then the
/// Riemann solver at each interior cell along x.
fn fluxes_across_rows<C: Combination>(
    cells: Rows<'_, f64>,
    faces: &mut FaceStates<'_>,
    flux: &mut RowsMut<'_, f64>,
    frame: &Frame<C>,
) {
    let (extents, direction) = (cells.shape().extents(), frame.direction);
    let ghosts = C::Reconstruction::GHOST_WIDTH.value();
    let width = 2 * ghosts;
    assert_ne!(direction, Direction::AlongX, "faces across rows are normal to y or z");
    assert_eq!(flux.shape(), cells.shape(), "the fluxes have the cells' shape");
    let count = SystemOf::<C>::COUNT.value();
    for row in face_rows(extents, direction) {
        let along = along_of(row, direction);
        for variable in (0..count).map(VariableIndex::new) {
            // The length is `STENCIL_ROWS_MAX`, which an array length cannot name as a `u32`.
            let mut stencil = [cells.row(variable, row); 8];
            let slots = CellCount::from_usize(stencil.len());
            assert_eq!(slots.value(), STENCIL_ROWS_MAX, "the stencil holds STENCIL_ROWS_MAX rows");
            assert!(width <= slots.value(), "the stencil holds the reconstruction's rows");
            for (slot, offset) in stencil.iter_mut().zip(0..width) {
                *slot = cells.row(variable, row_at(row, direction, along - ghosts + offset));
            }
            let used = stencil.get(..CellCount::new(width).to_usize());
            let rows = used.expect("the stencil holds the reconstruction's rows");
            let left = faces.left.row_mut(variable, row);
            let right = faces.right.row_mut(variable, row);
            let face_row = FaceRow { direction, variable, row };
            C::Reconstruction::faces_across_rows(rows, left, right, face_row);
        }
        let mut checks_pass = true;
        for along_x in interior(extents.row) {
            checks_pass &= face_flux::<C>(faces, flux, CellPosition { row, along_x }, frame);
        }
        let span = interior_span(extents.row);
        assert!(checks_pass, "{}", row_checks_failed(faces, row, span, frame));
    }
}

/// The first cell of a row that failed the source term's checks.
#[derive(Clone, Copy, Debug)]
struct SourceChecksFailed {
    /// The direction of the sweep.
    direction: Direction,
    /// The row whose sources were computed.
    row: RowPosition,
    /// The first cell of the row whose flag is false, counted from the block's first interior cell
    /// along x, y and z.
    cell: [u32; 3],
    /// Whether the source of that cell is finite, so that another check failed.
    source_is_finite: bool,
}

impl fmt::Display for SourceChecksFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { direction, row, cell: [along_x, along_y, along_z], source_is_finite } = self;
        write!(
            f,
            "a cell failed the source term's checks in the {direction:?} sweep, row {row:?}, at \
             cell ({along_x}, {along_y}, {along_z}): ",
        )?;
        if *source_is_finite {
            write!(
                f,
                "its source is finite, and another check failed, such as that of a step of the \
                 bed, which must stay below the water's surface",
            )
        } else {
            write!(
                f,
                "its source is not finite: a state at its two faces, or the change between them, \
                 is too large for the source to fit in an f64",
            )
        }
    }
}

/// Why the cells of `row` failed the source term's checks: it calls the source term again in each
/// interior cell, up to the first whose flag is false. It runs only when the row's flag is false.
fn source_checks_failed<C: Combination>(
    faces: &FaceStates<'_>,
    row: RowPosition,
    frame: &Frame<C>,
) -> SourceChecksFailed {
    let extents = faces.left.shape().extents();
    assert_eq!(faces.right.shape().extents(), extents, "the face states have one shape");
    let failed = interior(extents.row).find_map(|along_x| {
        let cell = CellPosition { row, along_x };
        let around = cell_faces::<C>(faces, cell, frame);
        let found = <C::Source as SourceTerm<SystemOf<C>>>::source(around, &frame.face);
        let source_is_finite = found.source.is_finite();
        (!found.checks_pass).then(|| (from_first_interior(extents, cell), source_is_finite))
    });
    let (cell, source_is_finite) =
        failed.expect("a row whose flag is false has a cell whose flag is false");
    let [along_x, _, _] = cell;
    assert!(along_x < extents.row.interior.value(), "a source is that of an interior cell");
    SourceChecksFailed { direction: frame.direction, row, cell, source_is_finite }
}

/// The source of every interior cell of a block, from the states at the cell's two faces along the
/// direction of `frame`, which the flux loops left in `faces`. Asserts the source term's flag once
/// per row, in every build (ADR-20261215-1518).
fn sources_compute<C: Combination>(
    faces: &FaceStates<'_>,
    source: &mut RowsMut<'_, f64>,
    frame: &Frame<C>,
) {
    let extents = source.shape().extents();
    assert_eq!(faces.left.shape(), source.shape(), "the source has the face states' shape");
    assert_eq!(faces.right.shape(), source.shape(), "the source has the face states' shape");
    for row in interior_positions(extents) {
        let mut checks_pass = true;
        for along_x in interior(extents.row) {
            checks_pass &= cell_source::<C>(faces, source, CellPosition { row, along_x }, frame);
        }
        assert!(checks_pass, "{}", source_checks_failed(faces, row, frame));
    }
}

/// The source of `cell` from the states at its two faces, written to `source` at `cell`: the source
/// term in the frame of the faces. Returns the flag of its checks in the cell, which the caller
/// folds over the row and asserts once (ADR-20261215-1518).
#[must_use = "the flag must be asserted for the row (ADR-20261215-1518)"]
fn cell_source<C: Combination>(
    faces: &FaceStates<'_>,
    source: &mut RowsMut<'_, f64>,
    cell: CellPosition,
    frame: &Frame<C>,
) -> bool {
    assert_eq!(faces.left.shape(), source.shape(), "the face states have the source's shape");
    assert_eq!(faces.right.shape(), source.shape(), "the face states have the source's shape");
    let around = cell_faces::<C>(faces, cell, frame);
    let found = <C::Source as SourceTerm<SystemOf<C>>>::source(around, &frame.face);
    SystemOf::<C>::conserved_store(
        found.source.to_global_frame(frame.direction),
        |index, value| scatter(source, index, cell, value),
    );
    found.checks_pass
}

/// The states at the two faces of `cell` along the direction of `frame`, in the face frame.
fn cell_faces<C: Combination>(
    faces: &FaceStates<'_>,
    cell: CellPosition,
    frame: &Frame<C>,
) -> CellFaces<<SystemOf<C> as EquationSystem>::Primitive> {
    let (left_rows, right_rows) = (faces.left.as_rows(), faces.right.as_rows());
    let load = |rows, above| {
        SystemOf::<C>::primitive_load(|index| gather(rows, index, above))
            .to_face_frame(frame.direction)
    };
    // A face's states lie at the position of the cell above it.
    let sides = |above| FaceSides { left: load(left_rows, above), right: load(right_rows, above) };
    CellFaces { low: sides(cell), high: sides(cell.next(frame.direction)) }
}

/// Combines the 3S* registers for `stage` in the interior of every block.
fn registers_combine(stage: &Stage, state: &mut Pool, accumulated: &mut Pool, initial: &Pool) {
    let layout = state.layout();
    assert_eq!(accumulated.layout(), layout, "S2 has the layout of S1");
    assert_eq!(initial.layout(), layout, "S3 has the layout of S1");
    let extent = layout.shape().extents().row;
    let blocks = state.blocks_mut().zip(accumulated.blocks_mut()).zip(initial.blocks());
    for (((_, mut current), (_, mut sum)), (_, start)) in blocks {
        let start_rows = start.state();
        for (variable, position) in interior_rows(layout) {
            let current_row = current.state_mut().row_mut(variable, position);
            let sum_row = sum.state_mut().row_mut(variable, position);
            combine_registers(
                stage,
                interior_of_mut(current_row, extent),
                interior_of_mut(sum_row, extent),
                interior_of(start_rows.row(variable, position), extent),
            );
        }
    }
}

/// Applies the conservative update with the step `time_step` and the fluxes along `direction`
/// to the interior of every block.
fn fluxes_apply<C: Combination>(
    state: &mut Pool,
    fluxes: &Pool,
    direction: Direction,
    time_step: f64,
) {
    assert!(time_step > 0.0, "an update's time step is positive");
    assert_eq!(fluxes.layout(), state.layout(), "the fluxes have the state's layout");
    for ((_, mut block), (_, flux_block)) in state.blocks_mut().zip(fluxes.blocks()) {
        let coordinates = C::Coordinates::of_block(&block.geometry());
        let layout = block.layout();
        let extent = layout.shape().extents().row;
        let flux_rows = flux_block.state();
        let along_x = CellIndex::new(extent.ghosts.value());
        for (variable, position) in interior_rows(layout) {
            let sweep = Sweep { time_step, cell_first: CellPosition { row: position, along_x } };
            let face_fluxes = if direction == Direction::AlongX {
                FaceFluxes::along_row(faces_of(flux_rows.row(variable, position), extent))
            } else {
                let above = row_at(position, direction, along_of(position, direction) + 1);
                FaceFluxes::across_rows(
                    direction,
                    interior_of(flux_rows.row(variable, position), extent),
                    interior_of(flux_rows.row(variable, above), extent),
                )
            };
            let row = block.state_mut().row_mut(variable, position);
            update_row(&coordinates, sweep, face_fluxes, interior_of_mut(row, extent));
        }
    }
}

/// Adds the source of every interior cell, from phase 2 of the stage, with the step `time_step`
/// that [`fluxes_apply`] took along `direction`.
fn sources_apply<C: Combination>(
    state: &mut Pool,
    sources: &Pool,
    direction: Direction,
    time_step: f64,
) {
    assert!(time_step > 0.0, "a source's time step is positive");
    assert_eq!(sources.layout(), state.layout(), "the sources have the state's layout");
    assert_eq!(sources.taken(), state.taken(), "a block of sources per block of the state");
    for ((_, mut block), (_, source_block)) in state.blocks_mut().zip(sources.blocks()) {
        let coordinates = C::Coordinates::of_block(&block.geometry());
        let layout = block.layout();
        let extent = layout.shape().extents().row;
        let source_rows = source_block.state();
        let along_x = CellIndex::new(extent.ghosts.value());
        for (variable, position) in interior_rows(layout) {
            let sweep = Sweep { time_step, cell_first: CellPosition { row: position, along_x } };
            let values = interior_of(source_rows.row(variable, position), extent);
            let row = block.state_mut().row_mut(variable, position);
            let source = SourceRow::new(direction, values);
            add_source_row(&coordinates, sweep, source, interior_of_mut(row, extent));
        }
    }
}

/// The factors of the CFL time step ν Δx / s.
#[derive(Clone, Copy, Debug)]
struct CflFactors {
    /// The largest signal speed s.
    speed: f64,
    /// The Courant number ν, positive.
    courant: f64,
    /// The cell length Δx along the active axis, positive.
    spacing: f64,
}

/// Why the CFL time step of `factors` is not a positive finite number, naming what to change.
fn time_step_refusal_of(factors: CflFactors) -> String {
    let CflFactors { speed, courant, spacing } = factors;
    assert!(courant > 0.0, "the Courant number is positive");
    assert!(spacing > 0.0, "the spacing is positive");
    assert!(speed >= 0.0, "the largest signal speed is a number, not negative: {speed}");
    if speed <= 0.0 {
        return format!(
            "the largest signal speed is zero, so the time step ν Δx / s at time.courant = \
             {courant:e} is unbounded; give the problem a signal speed that is not zero"
        );
    }
    if speed.is_infinite() {
        return format!(
            "the largest signal speed is infinite, so the time step ν Δx / s is zero at \
             time.courant = {courant:e} and at any other; a value of the state or of the \
             parameters makes the signal speed overflow"
        );
    }
    let time_step = courant * spacing / speed;
    if time_step.is_infinite() {
        assert!(time_step > 0.0, "a time step of positive factors overflows upwards");
        format!(
            "the time step ν Δx / s = {courant:e} × {spacing:e} / {speed:e} overflows; the \
             largest signal speed is too small to step with"
        )
    } else {
        assert!(time_step.is_finite(), "a positive speed gives a time step that is a number");
        assert!(time_step <= 0.0, "a finite positive time step is not refused");
        format!(
            "the time step ν Δx / s = {courant:e} × {spacing:e} / {speed:e} rounds to zero; \
             raise time.courant above {courant:e}, up to 1"
        )
    }
}

#[cfg(test)]
mod tests {
    use core::marker::PhantomData;

    use base::index::{CellCount, CellIndex};
    use base::rows::{RowPosition, VariableCount, VariableIndex};
    use kernels::advection::{Advection, AdvectionParameters, Scalar};
    use kernels::coordinates::{Cartesian, CellPosition};
    use kernels::euler::{Euler, EulerConserved};
    use kernels::integrator::{FORWARD_EULER, SSP_RK2, Stage, Table};
    use kernels::limiter::{Differences, Limiter};
    use kernels::reconstruct::{DonorCell, FaceRow, Plm, Reconstruction};
    use kernels::riemann::{CheckedFlux, LocalLaxFriedrichs, RiemannSolver};
    use kernels::source::{CellFaces, CheckedSource, NoSource, SourceTerm};
    use kernels::system::{
        AdmissibleStates, Direction, EquationSystem, InadmissibleVariable, SignalSpeeds,
        WaveSpeedBounds,
    };
    use mesh::block::BlockMut;

    use super::{
        InitError, InitReason, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z,
        KEY_COURANT, KEY_END, KEY_RUN_DIRECTORY, RUN_DIRECTORY_BYTES_LIMIT, STEPS_MAX, Solver,
        StepCount, StepReason, all_rows, ghosts_invalidate, interior_of, interior_of_mut,
        interior_rows, scatter, schema_holds_solver_keys,
    };
    use crate::config::{Config, Input, Key, Kind};
    use crate::problem::{
        AdvectionDonorCellHlle, AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2,
        AdvectionPlmMcHlleSspRk3, AdvectionPlmMcLlfSspRk2, AdvectionPlmMcLlfSspRk3,
        AdvectionPlmMinmodHlleSspRk2, AdvectionPlmMinmodHlleSspRk3, AdvectionPlmMinmodLlfSspRk2,
        AdvectionPlmMinmodLlfSspRk3, AdvectionPlmVanLeerHlleSspRk2, AdvectionPlmVanLeerHlleSspRk3,
        AdvectionPlmVanLeerLlfSspRk2, AdvectionPlmVanLeerLlfSspRk3, Boundary, Combination, Problem,
        Variables,
    };

    /// The velocity along x.
    const KEY_VELOCITY_X: Key = Key {
        name: "advection.velocity_x",
        kind: Kind::Float,
        meaning: "the velocity along x",
        defines_problem: true,
    };

    /// The velocity along y.
    const KEY_VELOCITY_Y: Key = Key {
        name: "advection.velocity_y",
        kind: Kind::Float,
        meaning: "the velocity along y",
        defines_problem: true,
    };

    /// The velocity along z.
    const KEY_VELOCITY_Z: Key = Key {
        name: "advection.velocity_z",
        kind: Kind::Float,
        meaning: "the velocity along z",
        defines_problem: true,
    };

    /// The solver's keys and the velocity.
    const SCHEMA: [Key; 11] = [
        KEY_CELLS_X,
        KEY_CELLS_Y,
        KEY_CELLS_Z,
        KEY_BOUNDARY,
        KEY_COURANT,
        KEY_END,
        KEY_BUDGET,
        KEY_RUN_DIRECTORY,
        KEY_VELOCITY_X,
        KEY_VELOCITY_Y,
        KEY_VELOCITY_Z,
    ];

    /// Linear advection, or a test's system over its parameters, whose initial averages are given
    /// cell by cell along the active axis.
    #[derive(Debug)]
    struct Profile<C> {
        /// The initial average of each interior cell, in order along the active axis.
        averages: Box<[f64]>,
        /// The combination it runs with.
        combination: PhantomData<C>,
    }

    impl<C> Problem for Profile<C>
    where
        C: Combination<System: EquationSystem<Parameters = AdvectionParameters>>,
    {
        type Combination = C;
        type Settings = ();

        const NAME: &'static str = "profile";
        const SCHEMA: &'static [Key] = &SCHEMA;

        fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
            let keys = [KEY_VELOCITY_X, KEY_VELOCITY_Y, KEY_VELOCITY_Z];
            let velocity = keys.map(|key| config.float(key.name));
            assert!(velocity.iter().all(|component| component.is_finite()), "a finite velocity");
            Ok((AdvectionParameters { velocity }, ()))
        }

        fn initial_conditions(
            &self,
            _parameters: &AdvectionParameters,
            _settings: &(),
            block: &mut BlockMut<'_>,
        ) {
            let layout = block.layout();
            let extent = layout.shape().extents().row;
            let mut rows = self.averages.chunks_exact(extent.interior.to_usize());
            for (variable, position) in interior_rows(layout) {
                let averages = rows.next().expect("a row of averages per interior row");
                let row = block.state_mut().row_mut(variable, position);
                interior_of_mut(row, extent).copy_from_slice(averages);
            }
            assert!(rows.next().is_none(), "every row of averages is used");
            assert!(rows.remainder().is_empty(), "the averages fill whole rows");
        }
    }

    /// A reconstruction that asks for three ghost cells and is never run.
    #[derive(Debug)]
    struct WideStencil;

    impl Reconstruction for WideStencil {
        const GHOST_WIDTH: CellCount = CellCount::new(3);

        fn faces_along_row(_: &[f64], _: &mut [f64], _: &mut [f64], _: FaceRow) {
            panic!("no test runs this reconstruction's kernels");
        }

        fn faces_across_rows(_: &[&[f64]], _: &mut [f64], _: &mut [f64], _: FaceRow) {
            panic!("no test runs this reconstruction's kernels");
        }
    }

    /// M0's combination with [`WideStencil`] as its reconstruction.
    #[derive(Debug)]
    struct Wide;

    impl Combination for Wide {
        type Coordinates = Cartesian;
        type Reconstruction = WideStencil;
        type Riemann = LocalLaxFriedrichs;
        type Source = NoSource;
        type System = Advection;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: the stencil is never run.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = FORWARD_EULER;
    }

    /// SSP-RK2 (Heun) in the 3S* form: S2 ← S1 and u1 = S2 + Δt L(u0) in the first stage, then
    /// u ← ½ u1 + ½ S2 + ½ Δt L(u1). A table of the test's own: it copies u0 into S2 (δ = 1 in
    /// the first stage) and reads it back through γ2, where `kernels::integrator::SSP_RK2` reads
    /// u0 from S3 and leaves S2 unused, so that the driver's path through S2 is tested.
    const SSPRK2: Table = Table::new(
        "SSP-RK2",
        2,
        &[
            Stage {
                delta: 1.0,
                gamma_current: 0.0,
                gamma_accumulated: 1.0,
                gamma_initial: 0.0,
                beta: 1.0,
            },
            Stage {
                delta: 0.0,
                gamma_current: 0.5,
                gamma_accumulated: 0.5,
                gamma_initial: 0.0,
                beta: 0.5,
            },
        ],
    );

    /// M0's combination with [`SSPRK2`] as its integrator.
    #[derive(Debug)]
    struct Heun;

    impl Combination for Heun {
        type Coordinates = Cartesian;
        type Reconstruction = DonorCell;
        type Riemann = LocalLaxFriedrichs;
        type Source = NoSource;
        type System = Advection;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: SSP-RK2's SSP coefficient is 1, so it keeps forward Euler's limit.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = SSPRK2;
    }

    /// A 1D run: the active axis, its cells, the speed along it, the Courant number and the end
    /// time.
    #[derive(Clone, Copy, Debug)]
    struct Run {
        direction: Direction,
        cells: u32,
        speed: f64,
        courant: f64,
        end: f64,
    }

    impl Run {
        /// The configuration of the run, with a budget of 1 MiB and the directory `.`.
        fn text(&self) -> String {
            assert!(self.cells > 0, "a run has cells");
            let active = Direction::ALL.map(|axis| axis == self.direction);
            let [cells_x, cells_y, cells_z] =
                active.map(|is_active| if is_active { self.cells } else { 1 });
            let [speed_x, speed_y, speed_z] =
                active.map(|is_active| if is_active { self.speed } else { 0.0 });
            format!(
                "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
                 boundary = \"periodic\"\n\n[time]\ncourant = {:?}\nend = {:?}\n\n\
                 [memory]\nbudget_bytes = 1048576\n\n\
                 [run]\ndirectory = \".\"\n\n[advection]\nvelocity_x = {speed_x:?}\n\
                 velocity_y = {speed_y:?}\nvelocity_z = {speed_z:?}\n",
                self.courant, self.end,
            )
        }
    }

    /// Initialises `run` with the combination `C`, the initial `averages` and `overrides`.
    fn init_with<C>(
        run: Run,
        averages: &[f64],
        overrides: &[&str],
    ) -> Result<Solver<Profile<C>>, InitError>
    where
        C: Combination<System: EquationSystem<Parameters = AdvectionParameters>>,
    {
        let text = run.text();
        assert!(schema_holds_solver_keys(&SCHEMA), "the test schema lists the solver keys");
        let input = Input { file: "run.toml", text: &text, overrides };
        let config = Config::parse(input, &SCHEMA).expect("the test's configuration parses");
        let problem = Profile { averages: averages.into(), combination: PhantomData };
        Solver::init(&config, problem)
    }

    /// Initialises `run` with M0's combination and the initial `averages`.
    fn init(run: Run, averages: &[f64]) -> Solver<Profile<AdvectionDonorCellLlf>> {
        init_with(run, averages, &[]).expect("the run initialises")
    }

    /// The message with which init refuses `run` with `overrides`.
    fn refusal(run: Run, averages: &[f64], overrides: &[&str]) -> Box<str> {
        let refused = init_with::<AdvectionDonorCellLlf>(run, averages, overrides);
        let error = refused.expect_err("init refuses the run");
        assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
        error.message
    }

    /// `cells` finite averages that differ from cell to cell.
    fn varied(cells: u32) -> Vec<f64> {
        assert!(cells > 0, "a profile has cells");
        let averages: Vec<f64> =
            (0..cells).map(|cell| 1.0 + f64::from(cell) / f64::from(cells)).collect();
        assert!(averages.iter().all(|average| average.is_finite()), "the averages are finite");
        averages
    }

    /// The interior averages of every block, in memory order: along the active axis.
    fn averages<P: Problem>(solver: &Solver<P>) -> Vec<f64> {
        let mut values = Vec::new();
        for (_, block) in solver.blocks() {
            let layout = block.layout();
            let extent = layout.shape().extents().row;
            for (variable, position) in interior_rows(layout) {
                values
                    .extend_from_slice(interior_of(block.state().row(variable, position), extent));
            }
        }
        assert!(!values.is_empty(), "a run has interior cells");
        values
    }

    fn bits(values: &[f64]) -> Vec<u64> {
        let bits: Vec<u64> = values.iter().map(|value| value.to_bits()).collect();
        assert_eq!(bits.len(), values.len(), "one pattern per value");
        bits
    }

    // Goal: a constant state stays the same to the bit, along each axis and for both signs of
    // the speed: LLF of equal states is the physical flux, the flux differences are zero, and
    // forward Euler's register combination is exact. A step that loses a flux or a ghost cell
    // changes the state.
    #[test]
    fn a_constant_state_is_preserved_bitwise() {
        for direction in Direction::ALL {
            for speed in [0.7, -0.7] {
                let run = Run { direction, cells: 10, speed, courant: 0.45, end: 0.5 };
                let mut solver = init(run, &[0.3; 10]);
                solver.advance_to(0.5).expect("a constant state advances");
                assert!(solver.steps().value() > 1, "the run takes several steps");
                assert_eq!(bits(&averages(&solver)), bits(&[0.3; 10]), "{direction:?}, {speed}");
            }
        }
    }

    // Goal: every step that does not end the run is ν Δx / |a| to the bit, with Δx = 1/N, along
    // each axis and for both signs of a, and the signal speed it came from is |a|.
    #[test]
    fn the_time_step_is_the_cfl_limit() {
        let expected: f64 = 0.45 * (1.0 / 10.0) / 1.3;
        let cases = Direction::ALL.map(|direction| [(direction, 1.3), (direction, -1.3)]);
        for (direction, speed) in cases.into_iter().flatten() {
            let run = Run { direction, cells: 10, speed, courant: 0.45, end: 1.0 };
            let mut solver = init(run, &varied(10));
            assert_eq!(solver.signal_speed_max().to_bits(), 0.0_f64.to_bits(), "no step yet");
            for _ in 0..3 {
                let step = solver.step(1.0).expect("the step is taken");
                assert_eq!(step.to_bits(), expected.to_bits(), "{direction:?}, {speed}");
            }
            assert_eq!(solver.signal_speed_max().to_bits(), 1.3_f64.to_bits(), "|a|");
        }
    }

    // Goal: the run ends at the end time to the bit. With N = 32, ν = 0.45 and t = 0.3 the CFL
    // step does not divide the time (0.3 / (0.45/32) = 21.3), so 21 whole steps and one
    // shorter step end the run; `advance_to` takes the same steps and gives the same bits.
    #[test]
    fn the_last_step_ends_exactly_at_the_end_time() {
        let run =
            Run { direction: Direction::AlongX, cells: 32, speed: 1.0, courant: 0.45, end: 0.3 };
        let cfl: f64 = 0.45 * (1.0 / 32.0) / 1.0;
        let mut solver = init(run, &varied(32));
        let mut steps = Vec::new();
        for _ in 0..100 {
            if solver.time() >= 0.3 {
                break;
            }
            steps.push(solver.step(0.3).expect("the step is taken"));
        }
        assert_eq!(solver.time().to_bits(), 0.3_f64.to_bits(), "the run ends at 0.3 exactly");
        assert_eq!(steps.len(), 22, "21 whole steps and a shortened one");
        assert_eq!(solver.steps(), StepCount::new(22), "the solver counts the 22 steps");
        let (last, whole) = steps.split_last().expect("the run took steps");
        assert!(whole.iter().all(|step| step.to_bits() == cfl.to_bits()), "whole steps: {whole:?}");
        assert!(*last > 0.0, "the last step moves time forward: {last}");
        assert!(*last < cfl, "the last step is shortened: {last} against {cfl}");

        let mut again = init(run, &varied(32));
        again.advance_to(0.3).expect("the run advances");
        assert_eq!(again.steps(), StepCount::new(22), "`advance_to` takes the same steps");
        assert_eq!(bits(&averages(&again)), bits(&averages(&solver)), "and gives the same bits");
    }

    // Goal: a step that falls short of the end time is a whole CFL step that lands at the time
    // reached plus Δt. With N = 4, ν = 1 and a = 1/8, Δt = 0.25 / (1/8) = 2 exactly, so a run to
    // 8 takes four steps, to 2, 4, 6 and 8, each 2 long. At t = 4 the product t Δt is already 8,
    // so a step that took it for the sum would jump to the end time.
    #[test]
    fn a_whole_step_lands_at_the_time_reached_plus_the_time_step() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 0.125, courant: 1.0, end: 8.0 };
        let mut solver = init(run, &varied(4));
        for expected in [2.0_f64, 4.0, 6.0, 8.0] {
            let step = solver.step(8.0).expect("the step is taken");
            assert_eq!(step.to_bits(), 2.0_f64.to_bits(), "each step is the CFL step, 2");
            assert_eq!(solver.time().to_bits(), expected.to_bits(), "the step lands at {expected}");
        }
        assert_eq!(solver.steps(), StepCount::new(4), "the run to 8 takes four steps");
    }

    // Goal: an end time far below the CFL step is a run of one step, not a refusal or a panic.
    // With N = 4, ν = 1 and a = 1e-30, Δt = 0.25 / 1e-30 = 2.5e29, and time.end / Δt =
    // 1.0e-300 / 2.5e29 underflows to zero; the one step is time.end long.
    #[test]
    fn an_end_time_far_below_the_time_step_is_one_step() {
        let run = Run {
            direction: Direction::AlongX,
            cells: 4,
            speed: 1.0e-30,
            courant: 1.0,
            end: 1.0e-300,
        };
        let underflow: f64 = 1.0e-300 / (0.25 / 1.0e-30);
        assert_eq!(underflow.to_bits(), 0.0_f64.to_bits(), "the steps needed underflow to zero");
        let mut solver = init(run, &varied(4));
        let step = solver.step(1.0e-300).expect("the step is taken");
        assert_eq!(step.to_bits(), 1.0e-300_f64.to_bits(), "the one step is the end time");
        assert_eq!(solver.time().to_bits(), 1.0e-300_f64.to_bits(), "the run ends at time.end");
        assert_eq!(solver.steps(), StepCount::new(1), "in one step");
    }

    // Goal: one step is the upwind step, to the bit, along each axis and for both signs of a.
    // Method: N = 4, ν = 1/2, |a| = 1, so Δt = 1/8 and Δt/Δx = 1/2; small integers, so every
    // operation is exact. For a > 0, ū_i ← ū_i − ½ (ū_i − ū_{i−1}), periodic; for a < 0,
    // ū_i ← ū_i − ½ (ū_i − ū_{i+1}).
    #[test]
    fn one_step_matches_a_hand_computed_upwind_step() {
        let cases = [(1.0, [4.5, 1.5, 3.0, 6.0]), (-1.0, [1.5, 3.0, 6.0, 4.5])];
        for direction in Direction::ALL {
            for (speed, expected) in cases {
                let run = Run { direction, cells: 4, speed, courant: 0.5, end: 1.0 };
                let mut solver = init(run, &[1.0, 2.0, 4.0, 8.0]);
                let step = solver.step(1.0).expect("the step is taken");
                assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
                assert_eq!(bits(&averages(&solver)), bits(&expected), "{direction:?}, {speed}");
            }
        }
    }

    // Goal: the per-block backstop turns a value that is not finite into an error that names
    // the block, the variable and the cell, before any kernel reads it; and init refuses initial
    // conditions that are not finite, naming the block. Runs in `release` too.
    #[test]
    fn the_backstop_rejects_a_non_finite_block() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let run =
                Run { direction: Direction::AlongX, cells: 8, speed: 1.0, courant: 0.45, end: 1.0 };
            let mut solver = init(run, &varied(8));
            let first: f64 = solver.step(1.0).expect("a finite state steps");
            assert!(first > 0.0, "the first step moves time forward");
            {
                let (_, mut block) = solver.state.blocks_mut().next().expect("the run's block");
                let origin = CellIndex::new(0);
                let row = RowPosition { along_y: origin, along_z: origin };
                let cell = CellPosition { row, along_x: CellIndex::new(1 + 3) };
                scatter(block.state_mut(), VariableIndex::new(0), cell, bad);
            }
            let error = solver.step(1.0).expect_err("a block that is not finite fails the step");
            assert_eq!(error.reason, StepReason::NonFinite, "{}", error.message);
            let named = format!("block 0: variable 0 of interior cell (3, 0, 0) is {bad}");
            assert!(error.message.contains(&named), "{}", error.message);
            assert_eq!(solver.steps(), StepCount::new(1), "the failed step is not counted");
        }

        let run =
            Run { direction: Direction::AlongZ, cells: 4, speed: 1.0, courant: 0.45, end: 1.0 };
        let refused = init_with::<AdvectionDonorCellLlf>(run, &[0.0, 1.0, f64::NAN, 1.0], &[]);
        let error = refused.expect_err("init refuses initial conditions that are not finite");
        assert_eq!(error.reason, InitReason::NonFinite, "{}", error.message);
        assert!(error.message.contains("block 0: variable 0 of interior cell (0, 0, 2) is NaN"));
    }

    // Goal: a step of a two-stage table matches SSP-RK2 worked by hand, to the bit, along each
    // axis and for both signs of a: each stage fills the ghost cells again, takes its fluxes
    // from S1 before combining the registers, and updates with β Δt. Method: N = 4, ν = ½,
    // |a| = 1, so Δt/Δx = ½. For a > 0 the first stage gives the upwind step
    // u1 = [4.5, 1.5, 3, 6]; the second combines ½ u1 + ½ u0 = [2.75, 1.75, 3.5, 7] and subtracts
    // ¼ (u1_i − u1_{i−1}) = [−0.375, −0.75, 0.375, 0.75]. For a < 0, u1 = [1.5, 3, 6, 4.5],
    // ½ u1 + ½ u0 = [1.25, 2.5, 5, 6.25], and it subtracts ¼ (u1_i − u1_{i+1}). Every operation
    // is exact, and both results keep the total 15.
    #[test]
    fn a_two_stage_table_matches_a_hand_computed_heun_step() {
        let cases = [(1.0, [3.125, 2.5, 3.125, 6.25]), (-1.0, [1.625, 3.25, 4.625, 5.5])];
        for (direction, (speed, expected)) in
            Direction::ALL.into_iter().flat_map(|direction| cases.map(|case| (direction, case)))
        {
            let run = Run { direction, cells: 4, speed, courant: 0.5, end: 1.0 };
            let initialised = init_with::<Heun>(run, &[1.0, 2.0, 4.0, 8.0], &[]);
            let mut solver = initialised.expect("the run initialises");
            let step = solver.step(1.0).expect("the step is taken");
            assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
            assert_eq!(bits(&averages(&solver)), bits(&expected), "{direction:?}, {speed}");
        }
    }

    // Goal: a value that a step makes non-finite from finite data stops the run in every build,
    // with a message that names the cell: the face between two cells of `f64::MAX`, the low face of
    // the second, has the flux ½ (MAX + MAX) = ∞, which clears LLF's flag, so the row's assertion
    // stops the run before the update reads the flux. No clamp hides it. The time loop has no
    // backstop of its own after a step's stages, so the test pins, by its message, that this
    // assertion stays a release `assert!`.
    #[test]
    #[should_panic(
        expected = "at the low face of cell (1, 0, 0): the flux between the states on its two \
                    sides is not finite: a state or a speed there is too large for the flux to \
                    fit in an f64"
    )]
    fn a_value_that_overflows_in_a_step_stops_the_run() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let mut solver = init(run, &[f64::MAX, f64::MAX, 1.0, 1.0]);
        let result = solver.step(1.0);
        unreachable!("the step must panic, not return {result:?}");
    }

    /// One step at a = 2 along x of four cells, the third of which holds 1e308, with the
    /// combination `C`: the physical flux of that cell is 2 · 1e308, which is ∞ in `f64`.
    fn overflowing_step<C: Combination<System = Advection>>() -> Vec<f64> {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 2.0, courant: 0.5, end: 1.0 };
        let initialised = init_with::<C>(run, &[1.0, 1.0, 1.0e308, 1.0], &[]);
        let mut solver = initialised.expect("the averages are finite, so the run initialises");
        let step = solver.step(1.0).expect("the step is taken");
        assert!(step > 0.0, "the step moves the time forward");
        averages(&solver)
    }

    // Goal: a physical flux of advection that is too large for an `f64` stops the run in every
    // build at the row's assertion, which names the cell and this cause, and not at the face, which
    // does not know the cell. The first face that reads the third cell's flux is its low face.
    #[test]
    #[should_panic(
        expected = "in the AlongX sweep, row RowPosition { along_y: CellIndex(0), along_z: \
                    CellIndex(0) }, at the low face of cell (2, 0, 0): the flux between the states \
                    on its two sides is not finite: a state or a speed there is too large for the \
                    flux to fit in an f64"
    )]
    fn a_state_that_overflows_the_flux_names_the_cell_and_the_cause() {
        let averages = overflowing_step::<AdvectionDonorCellLlf>();
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the same with HLLE, which weights the third cell's flux by 0 at that face, since the
    // wave comes from the other side: 0 · ∞ is NaN.
    #[test]
    #[should_panic(
        expected = "at the low face of cell (2, 0, 0): the flux between the states on its two \
                    sides is not finite: a state or a speed there is too large for the flux to \
                    fit in an f64"
    )]
    fn a_state_that_overflows_hlles_flux_names_the_cell_and_the_cause() {
        let averages = overflowing_step::<AdvectionDonorCellHlle>();
        unreachable!("the step must panic, not give {averages:?}");
    }

    /// The largest left state at which [`FlagsLargeStates`] keeps LLF's flag.
    const FLAGGED_ABOVE: f64 = 5.0;

    /// LLF, with its flag of checks cleared at each face whose left state is above
    /// [`FLAGGED_ABOVE`]. It stands in for a wrong wave-speed bound at that face: a system with
    /// one would fail LLF's `debug_assert!`s at the face first, in the builds that tests run in,
    /// so the row's assertion would not be reached. The flux is LLF's, bit for bit.
    #[derive(Debug)]
    struct FlagsLargeStates;

    impl RiemannSolver<Advection> for FlagsLargeStates {
        fn flux(
            left: Scalar,
            right: Scalar,
            parameters: &AdvectionParameters,
        ) -> CheckedFlux<Scalar> {
            let face =
                <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(left, right, parameters);
            let small = left.value <= FLAGGED_ABOVE;
            CheckedFlux { flux: face.flux, checks_pass: face.checks_pass & small }
        }
    }

    /// M0's combination with [`FlagsLargeStates`] as its Riemann solver.
    #[derive(Debug)]
    struct Flagged;

    impl Combination for Flagged {
        type Coordinates = Cartesian;
        type Reconstruction = DonorCell;
        type Riemann = FlagsLargeStates;
        type Source = NoSource;
        type System = Advection;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: the flux is LLF's.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = FORWARD_EULER;
    }

    /// One step at a = 1 along `direction` of four cells whose third holds `third`, with
    /// [`Flagged`]. With donor cell the left state of the face after the third cell is `third`.
    fn flagged_step(direction: Direction, third: f64) -> Vec<f64> {
        let run = Run { direction, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let initialised = init_with::<Flagged>(run, &[1.0, 2.0, third, 1.0], &[]);
        let mut solver = initialised.expect("the run initialises");
        let step = solver.step(1.0).expect("the step is taken");
        assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
        averages(&solver)
    }

    // Goal: one face whose flag is false stops the run at the row's assertion, which runs in
    // every build (ADR-20261215-1518), in a sweep along the row. The flag of the face after
    // the third cell, whose state is 8, is false.
    #[test]
    #[should_panic(expected = "a face failed the Riemann solver's checks in the AlongX sweep")]
    fn a_face_that_fails_its_checks_stops_the_row_along_x() {
        let averages = flagged_step(Direction::AlongX, 8.0);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the same in a sweep across rows, where each row of faces between two rows of cells
    // is asserted on its own.
    #[test]
    #[should_panic(expected = "a face failed the Riemann solver's checks in the AlongZ sweep")]
    fn a_face_that_fails_its_checks_stops_the_row_across_rows() {
        let averages = flagged_step(Direction::AlongZ, 8.0);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the message names the cell above a face whose bounds and flux are finite too, and says
    // that another check failed. The face is the one after the third cell: the fourth's low face.
    #[test]
    #[should_panic(
        expected = "at the low face of cell (3, 0, 0): its bounds and its flux are finite, and \
                    another check failed"
    )]
    fn a_face_that_fails_its_checks_is_named_along_x() {
        let averages = flagged_step(Direction::AlongX, 8.0);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the same in a sweep across rows, along z, where the row gives the cell's place.
    #[test]
    #[should_panic(
        expected = "at the low face of cell (0, 0, 3): its bounds and its flux are finite, and \
                    another check failed"
    )]
    fn a_face_that_fails_its_checks_is_named_across_rows() {
        let averages = flagged_step(Direction::AlongZ, 8.0);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the positive space. When every face's flag holds, the row's assertion passes, and
    // the step gives LLF's bits: the flag is only read, so it changes no arithmetic.
    #[test]
    fn faces_that_pass_their_checks_step_as_llf_does() {
        for direction in Direction::ALL {
            let run = Run { direction, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
            let mut solver = init(run, &[1.0, 2.0, 4.0, 1.0]);
            let step = solver.step(1.0).expect("the step is taken");
            assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
            let flagged = flagged_step(direction, 4.0);
            assert_eq!(bits(&flagged), bits(&averages(&solver)), "{direction:?}");
        }
    }

    /// The largest value that [`Capped`] admits.
    const ADMITTED_MAX: f64 = 2.5;

    /// Linear advection that admits no state above [`ADMITTED_MAX`]. It stands in for a system with
    /// states that are not admissible, such as those of negative pressure: the Euler equations
    /// would fail the `debug_assert!`s of their conversion first, in the builds that tests run
    /// in, so the row's assertion would not be reached. Its own conversion checks nothing. Its
    /// signal speed for the time step is half of advection's, so that at ν = 1 a step moves the
    /// data by two cells, which upwind does not keep within the range of its averages. The
    /// bounds on the fan and the flux are advection's.
    #[derive(Debug)]
    struct Capped;

    impl EquationSystem for Capped {
        type Conserved = Scalar;
        type Parameters = AdvectionParameters;
        type Primitive = Scalar;

        fn primitive_from_conserved(conserved: Scalar, _: &AdvectionParameters) -> Scalar {
            conserved
        }

        fn conserved_from_primitive(primitive: Scalar, _: &AdvectionParameters) -> Scalar {
            primitive
        }

        fn flux_physical(primitive: Scalar, parameters: &AdvectionParameters) -> Scalar {
            Advection::flux_physical(primitive, parameters)
        }

        fn signal_speed_max(primitive: Scalar, parameters: &AdvectionParameters) -> f64 {
            0.5 * Advection::signal_speed_max(primitive, parameters)
        }
    }

    impl WaveSpeedBounds for Capped {
        fn signal_speeds(
            left: Scalar,
            right: Scalar,
            parameters: &AdvectionParameters,
        ) -> SignalSpeeds {
            Advection::signal_speeds(left, right, parameters)
        }

        fn signal_range(primitive: Scalar, parameters: &AdvectionParameters) -> SignalSpeeds {
            Advection::signal_range(primitive, parameters)
        }
    }

    impl AdmissibleStates for Capped {
        fn is_admissible(primitive: Scalar, _: &AdvectionParameters) -> bool {
            primitive.value <= ADMITTED_MAX
        }

        fn inadmissible_variable(
            conserved: Scalar,
            _: &AdvectionParameters,
        ) -> Option<InadmissibleVariable> {
            let refused = InadmissibleVariable { name: "u", value: conserved.value };
            (conserved.value > ADMITTED_MAX).then_some(refused)
        }
    }

    impl Variables for Capped {
        const COUNT: VariableCount = <Advection as Variables>::COUNT;
        const DIRECTIONS: &'static [Direction] = <Advection as Variables>::DIRECTIONS;

        fn conserved_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Scalar {
            Advection::conserved_load(value)
        }

        fn primitive_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Scalar {
            Advection::primitive_load(value)
        }

        fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, store: Write) {
            Advection::conserved_store(state, store);
        }

        fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, store: Write) {
            Advection::primitive_store(state, store);
        }
    }

    /// Donor cell, LLF and SSP-RK2 over [`Capped`].
    #[derive(Debug)]
    struct CappedHeun;

    impl Combination for CappedHeun {
        type Coordinates = Cartesian;
        type Reconstruction = DonorCell;
        type Riemann = LocalLaxFriedrichs;
        type Source = NoSource;
        type System = Capped;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// The largest that a combination may declare: the test's stage must leave the range of its
        /// averages.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = SSP_RK2;
    }

    /// The averages after one step along `direction` of the averages `low`, 2 `low`, `low` and
    /// `low` with [`CappedHeun`] at a = 1 and ν = 1. The step is Δx / ½, so a stage moves each
    /// average u of a cell whose upwind neighbour's is w to u − 2 (u − w) = 2w − u: the first stage
    /// takes the four averages to `low`, 0, 3 `low` and `low`.
    fn capped_step(direction: Direction, low: f64) -> Vec<f64> {
        let run = Run { direction, cells: 4, speed: 1.0, courant: 1.0, end: 1.0 };
        let initialised = init_with::<CappedHeun>(run, &[low, 2.0 * low, low, low], &[]);
        let mut solver = initialised.expect("the backstop accepts the initial averages");
        let step = solver.step(1.0).expect("the backstop accepts the state the step reads");
        assert_eq!(step.to_bits(), 0.5_f64.to_bits(), "Δt = ν Δx / ½ = ½");
        averages(&solver)
    }

    // Goal: a cell that a stage takes out of the admissible set stops the run in the next stage, at
    // the conversion loop's assertion of its row, which runs in every build (ADR-20261215-1518),
    // with a message that names the sweep and the row. A loop without that assertion takes the
    // step, since the system's own conversion checks nothing. Method: at `low` = 1 every
    // average that the step reads is at most 2, which the backstop accepts, and the first of
    // SSP-RK2's two stages takes the third cell to 3, above 2.5. The row along x is the block's
    // only one, at j = k = 0.
    #[test]
    #[should_panic(
        expected = "a cell converted to a state that is not admissible in the AlongX sweep, row \
                    RowPosition { along_y: CellIndex(0), along_z: CellIndex(0) }"
    )]
    fn a_cell_that_leaves_the_admissible_set_mid_step_stops_its_row() {
        let averages = capped_step(Direction::AlongX, 1.0);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the same in a sweep across rows, where the row named is the cell's own: the third along
    // z, at k = 3 behind donor cell's one ghost cell.
    #[test]
    #[should_panic(
        expected = "a cell converted to a state that is not admissible in the AlongZ sweep, row \
                    RowPosition { along_y: CellIndex(0), along_z: CellIndex(3) }"
    )]
    fn a_cell_that_leaves_the_admissible_set_mid_step_stops_its_row_across_rows() {
        let averages = capped_step(Direction::AlongZ, 1.0);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the positive space. At `low` = ½ the first stage takes the third cell to 1.5 only,
    // which is admissible, so the same step passes both stages' assertions. Method: its result,
    // worked by hand: the first stage gives ½, 0, 1.5 and ½, and the second averages the start,
    // ½, 1, ½ and ½, with 2w − u of that, ½, 1, −1.5 and 2.5.
    #[test]
    fn a_step_whose_stages_stay_admissible_passes_the_rows_assertions() {
        for direction in Direction::ALL {
            let stepped = capped_step(direction, 0.5);
            assert_eq!(bits(&stepped), bits(&[0.5, 1.0, -0.5, 1.5]), "{direction:?}");
        }
    }

    // Goal: the per-block backstop refuses a finite state that is not admissible, with its own
    // reason and an error that names the block, the cell and the variable: in the initial
    // conditions, in a checkpoint, and in the state that a step reads. Method: the value 3,
    // above what [`Capped`] admits, in the third cell.
    #[test]
    fn the_backstop_refuses_a_state_that_is_not_admissible() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let named = "block 0: the u of interior cell (2, 0, 0) is 3";
        let refused = init_with::<CappedHeun>(run, &[1.0, 2.0, 3.0, 1.0], &[]);
        let initial = refused.expect_err("init refuses the initial conditions");
        assert_eq!(initial.reason, InitReason::Inadmissible, "{}", initial.message);
        assert!(initial.message.contains("conditions are not admissible"), "{}", initial.message);
        assert!(initial.message.contains(named), "{}", initial.message);

        let initialise = || init_with::<CappedHeun>(run, &[1.0, 2.0, 1.0, 1.0], &[]);
        let mut restored = initialise().expect("the run initialises");
        let blocks: [Box<[f64]>; 1] = [[1.0, 2.0, 3.0, 1.0].into()];
        let restore = restored.restore(0.5, StepCount::new(3), &blocks);
        let checkpoint = restore.expect_err("the checkpoint is refused");
        assert_eq!(checkpoint.reason, InitReason::Inadmissible, "{}", checkpoint.message);
        assert!(checkpoint.message.contains(named), "{}", checkpoint.message);

        let mut solver = initialise().expect("the run initialises");
        {
            let (_, mut block) = solver.state.blocks_mut().next().expect("the run's block");
            let origin = CellIndex::new(0);
            let row = RowPosition { along_y: origin, along_z: origin };
            let cell = CellPosition { row, along_x: CellIndex::new(1 + 2) };
            scatter(block.state_mut(), VariableIndex::new(0), cell, 3.0);
        }
        let error = solver.step(1.0).expect_err("the step refuses the state it reads");
        assert_eq!(error.reason, StepReason::Inadmissible, "{}", error.message);
        assert!(error.message.contains(named), "{}", error.message);
        assert!(error.message.contains("the state is not admissible"), "{}", error.message);
        assert_eq!(solver.steps(), StepCount::new(0), "the failed step is not counted");
    }

    /// Linear advection whose fan has no finite bounds at a face whose left state is above
    /// [`FLAGGED_ABOVE`]. It stands in for Euler where two streams collide too fast for an `f64`.
    #[derive(Clone, Copy, Debug)]
    struct TooFast;

    impl EquationSystem for TooFast {
        type Conserved = Scalar;
        type Parameters = AdvectionParameters;
        type Primitive = Scalar;

        fn primitive_from_conserved(conserved: Scalar, parameters: &AdvectionParameters) -> Scalar {
            Advection::primitive_from_conserved(conserved, parameters)
        }

        fn conserved_from_primitive(primitive: Scalar, parameters: &AdvectionParameters) -> Scalar {
            Advection::conserved_from_primitive(primitive, parameters)
        }

        fn flux_physical(primitive: Scalar, parameters: &AdvectionParameters) -> Scalar {
            Advection::flux_physical(primitive, parameters)
        }

        fn signal_speed_max(primitive: Scalar, parameters: &AdvectionParameters) -> f64 {
            Advection::signal_speed_max(primitive, parameters)
        }
    }

    impl WaveSpeedBounds for TooFast {
        fn signal_speeds(
            left: Scalar,
            right: Scalar,
            parameters: &AdvectionParameters,
        ) -> SignalSpeeds {
            if left.value > FLAGGED_ABOVE {
                SignalSpeeds::UNBOUNDED
            } else {
                Advection::signal_speeds(left, right, parameters)
            }
        }

        fn signal_range(primitive: Scalar, parameters: &AdvectionParameters) -> SignalSpeeds {
            Advection::signal_range(primitive, parameters)
        }
    }

    impl AdmissibleStates for TooFast {
        fn is_admissible(primitive: Scalar, parameters: &AdvectionParameters) -> bool {
            Advection::is_admissible(primitive, parameters)
        }

        fn inadmissible_variable(
            conserved: Scalar,
            parameters: &AdvectionParameters,
        ) -> Option<InadmissibleVariable> {
            Advection::inadmissible_variable(conserved, parameters)
        }
    }

    impl Variables for TooFast {
        const COUNT: VariableCount = <Advection as Variables>::COUNT;
        const DIRECTIONS: &'static [Direction] = <Advection as Variables>::DIRECTIONS;

        fn conserved_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Scalar {
            Advection::conserved_load(value)
        }

        fn primitive_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Scalar {
            Advection::primitive_load(value)
        }

        fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, store: Write) {
            Advection::conserved_store(state, store);
        }

        fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, store: Write) {
            Advection::primitive_store(state, store);
        }
    }

    /// M0's combination with [`TooFast`] as its system.
    #[derive(Debug)]
    struct Unbounded;

    impl Combination for Unbounded {
        type Coordinates = Cartesian;
        type Reconstruction = DonorCell;
        type Riemann = LocalLaxFriedrichs;
        type Source = NoSource;
        type System = TooFast;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: the flux is LLF's.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = FORWARD_EULER;
    }

    /// One step along `direction` of the averages 1, 2, 8 and 1 with [`Unbounded`]: the fan at the
    /// face between the third and the fourth cell has no finite bounds.
    fn unbounded_step(direction: Direction) -> Vec<f64> {
        let run = Run { direction, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let initialised = init_with::<Unbounded>(run, &[1.0, 2.0, 8.0, 1.0], &[]);
        let mut solver = initialised.expect("the run initialises");
        let step = solver.step(1.0).expect("the step is taken");
        assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
        averages(&solver)
    }

    // Goal: a fan without finite bounds stops the run in every build with a message that names the
    // cell and the cause, not only the row, in a sweep along the row. The cell is the fourth, the
    // one above the face.
    #[test]
    #[should_panic(
        expected = "at the low face of cell (3, 0, 0): no finite f64 bounds are known for the \
                    waves between the states on its two sides: they collide too fast, their \
                    pressures are too far apart, or a pressure or a sound speed is too large \
                    or too small"
    )]
    fn an_unbounded_fan_names_the_cell_and_the_cause_along_x() {
        let averages = unbounded_step(Direction::AlongX);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the same in a sweep across rows, along z, where the row gives the cell's place.
    #[test]
    #[should_panic(
        expected = "at the low face of cell (0, 0, 3): no finite f64 bounds are known for the \
                    waves between the states on its two sides: they collide too fast, their \
                    pressures are too far apart, or a pressure or a sound speed is too large \
                    or too small"
    )]
    fn an_unbounded_fan_names_the_cell_and_the_cause_across_rows() {
        let averages = unbounded_step(Direction::AlongZ);
        unreachable!("the step must panic, not give {averages:?}");
    }

    /// A limiter outside Sweby's TVD region: three times the forward difference, whatever the
    /// backward one. It stands in for a wrong limiter, whose slopes PLM's row assertion stops in
    /// every build.
    #[derive(Debug)]
    struct Steep;

    impl Limiter for Steep {
        fn slope(differences: Differences) -> f64 {
            3.0 * differences.forward
        }
    }

    /// M0's combination with PLM and [`Steep`] as its reconstruction.
    #[derive(Debug)]
    struct SteepPlm;

    impl Combination for SteepPlm {
        type Coordinates = Cartesian;
        type Reconstruction = Plm<Steep>;
        type Riemann = LocalLaxFriedrichs;
        type Source = NoSource;
        type System = Advection;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: the step stops at PLM's row assertion.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = FORWARD_EULER;
    }

    /// One step at a = 1 along `direction` of the averages 1, 2, 3 and 4 with [`SteepPlm`]. With
    /// the periodic ghosts, the first face of the sweep reads the averages 3, 4, 1 and 2, where
    /// the cell below it, of average 4, has Δ⁻ = 1 and Δ⁺ = −3 and the slope −9, of the wrong
    /// sign.
    fn steep_step(direction: Direction) -> Vec<f64> {
        let run = Run { direction, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let initialised = init_with::<SteepPlm>(run, &[1.0, 2.0, 3.0, 4.0], &[]);
        let mut solver = initialised.expect("the run initialises");
        let step = solver.step(1.0).expect("the step is taken");
        assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
        averages(&solver)
    }

    // Goal: a PLM slope outside Sweby's TVD region stops the run at PLM's row assertion, in
    // every build (ADR-20261215-1518), with a message that names the sweep and the row, as the
    // Riemann solver's does, in a sweep along the row. The row along x is the block's only one,
    // at j = k = 0, since y and z are inactive and have no ghost cells.
    #[test]
    #[should_panic(
        expected = "TVD region, first at the averages Some([3.0, 4.0, 1.0, 2.0]) in the AlongX \
                    sweep, row RowPosition { along_y: CellIndex(0), along_z: CellIndex(0) } of \
                    VariableIndex(0)"
    )]
    fn a_plm_slope_outside_the_tvd_region_names_the_row_along_x() {
        let averages = steep_step(Direction::AlongX);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: the same in a sweep across rows, along z. The first row of faces is at k = 2, PLM's
    // ghost width: the face between the last ghost row and the first interior row.
    #[test]
    #[should_panic(
        expected = "TVD region, first at the averages Some([3.0, 4.0, 1.0, 2.0]) in the AlongZ \
                    sweep, row RowPosition { along_y: CellIndex(0), along_z: CellIndex(2) } of \
                    VariableIndex(0)"
    )]
    fn a_plm_slope_outside_the_tvd_region_names_the_row_across_rows() {
        let averages = steep_step(Direction::AlongZ);
        unreachable!("the step must panic, not give {averages:?}");
    }

    // Goal: a stage that leaves out the fill of one face stops at the assertion on the state. The
    // step before filled that face, so without the NaN its ghost cells hold finite values of an
    // earlier stage, and the run goes on. Method: the first step fills every face. In the second,
    // the entry of the low face across x is a copy of the high face's, which is filled twice.
    // Debug assertions only: only those builds set the ghost cells to NaN.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the advected scalar must be finite")]
    fn a_ghost_fill_left_out_stops_the_stage() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let mut solver = init(run, &[1.0, 2.0, 4.0, 8.0]);
        let first = solver.step(1.0).expect("the step that fills every face is taken");
        assert_eq!(first.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
        let [low, high, ..] = &mut solver.settings.boundaries;
        *low = *high;
        let result = solver.step(1.0);
        unreachable!("the step must panic, not return {result:?}");
    }

    // Goal: what a stage runs before its fills sets every ghost cell to NaN and leaves the interior
    // as it was, bit for bit, along each axis. Method: a step of PLM, with two ghosts on each side,
    // leaves every value of the block finite; after the call, the values not finite are as many
    // as the ghost cells, and the averages have the same bits.
    #[test]
    fn the_ghost_cells_alone_are_set_to_nan() {
        for direction in Direction::ALL {
            let run = Run { direction, cells: 5, speed: 1.0, courant: 0.5, end: 1.0 };
            let initialised = init_with::<AdvectionPlmMcLlfSspRk2>(run, &varied(5), &[]);
            let mut solver = initialised.expect("the run initialises");
            let step = solver.step(1.0).expect("the step is taken");
            assert!(step > 0.0, "the step fills every ghost cell");
            assert_eq!(
                non_finite_count(&solver),
                CellCount::new(0),
                "{direction:?}: a stage leaves no NaN"
            );
            let before = bits(&averages(&solver));
            ghosts_invalidate(&mut solver.state);
            assert_eq!(
                non_finite_count(&solver),
                CellCount::new(4),
                "{direction:?}: two ghosts a side"
            );
            assert_eq!(bits(&averages(&solver)), before, "{direction:?}: the interior is kept");
        }
    }

    /// How many values of every block are not finite, ghost cells included.
    fn non_finite_count<P: Problem>(solver: &Solver<P>) -> CellCount {
        let mut count = 0_usize;
        for (_, block) in solver.blocks() {
            for (variable, position) in all_rows(block.layout()) {
                let row = block.state().row(variable, position);
                count += row.iter().filter(|value| !value.is_finite()).count();
            }
        }
        CellCount::from_usize(count)
    }

    // Goal: the steps after init allocate nothing (ADR-0003).
    #[test]
    fn steps_after_init_do_not_allocate() {
        let run =
            Run { direction: Direction::AlongY, cells: 32, speed: -1.0, courant: 0.45, end: 0.3 };
        let mut solver = init(run, &varied(32));
        let advanced = alloc_guard::assert_no_allocations(|| solver.advance_to(0.3));
        advanced.expect("the run advances");
        assert!(solver.steps().value() > 20, "the run took its steps: {:?}", solver.steps());
    }

    // Goal: the same problem along x, y and z gives the same bits and the same steps, as the
    // face frame and Cartesian's update per direction promise (ADR-0037, ADR-0042). The run
    // moves the state, so a solver that left it alone would not pass.
    #[test]
    fn the_same_problem_along_each_axis_gives_the_same_bits() {
        let results = Direction::ALL.map(|direction| {
            let run = Run { direction, cells: 32, speed: -0.7, courant: 0.45, end: 0.3 };
            let mut solver = init(run, &varied(32));
            solver.advance_to(0.3).expect("the run advances");
            (bits(&averages(&solver)), solver.steps())
        });
        let [along_x, along_y, along_z] = results;
        assert_ne!(along_x.0, bits(&varied(32)), "the run changes the state");
        assert_eq!(along_x, along_y, "x and y");
        assert_eq!(along_x, along_z, "x and z");
    }

    // Goal: a run whose end time needs more steps than a `u32` counts is refused at init with
    // a message that names the Courant number and the limit, and a run that has taken the most
    // steps fails its next step instead of wrapping the counter.
    #[test]
    fn a_run_that_needs_more_steps_than_the_counter_holds_is_refused() {
        let run = Run {
            direction: Direction::AlongX,
            cells: 128,
            speed: 1.0,
            courant: 1.0e-10,
            end: 0.3,
        };
        let message = refusal(run, &varied(128), &[]);
        assert!(message.starts_with("time.end = 0.3 needs about 3.84e11 steps"), "{message}");
        assert!(message.contains("time.courant = 0.0000000001"), "{message}");
        assert!(message.contains(&format!("the {STEPS_MAX} steps a run may take")), "{message}");

        let short =
            Run { direction: Direction::AlongX, cells: 8, speed: 1.0, courant: 0.45, end: 1.0 };
        let mut solver = init(short, &varied(8));
        solver.steps = StepCount::new(STEPS_MAX);
        let past_step = solver.step(1.0).expect_err("no step past the limit");
        assert_eq!(past_step.reason, StepReason::StepLimit, "{}", past_step.message);
        let past_run = solver.advance_to(1.0).expect_err("no run past the limit");
        assert_eq!(past_run.reason, StepReason::StepLimit, "{}", past_run.message);
        assert_eq!(solver.steps(), StepCount::new(STEPS_MAX), "the counter does not wrap");
    }

    // Goal: a cell count whose block does not fit in `u32` is a configuration error that names
    // the key and the limit, not a panic in `mesh`, along each axis. One cell fewer fits in
    // `u32`, and the memory budget refuses it instead.
    #[test]
    fn a_mesh_too_large_for_u32_is_refused() {
        for (direction, key) in
            Direction::ALL.into_iter().zip([KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z])
        {
            let run = Run { direction, cells: 4, speed: 1.0, courant: 0.45, end: 0.3 };
            let above = format!("{}=4294967294", key.name);
            assert_eq!(
                &*refusal(run, &[], &[&above]),
                format!(
                    "{} = 4294967294 is too large: a block's values, ghost cells included, must \
                     be at most u32::MAX (4294967295); use fewer cells",
                    key.name
                ),
            );
            let at_limit = format!("{}=4294967293", key.name);
            let message = refusal(run, &[], &[&at_limit]);
            assert!(
                message.starts_with("memory.budget_bytes = 1048576 does not hold"),
                "{message}"
            );
        }
    }

    // Goal: a mesh with no active axis, or with two, is refused with a message that names the
    // keys.
    #[test]
    fn a_mesh_without_exactly_one_active_axis_is_refused() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.45, end: 0.3 };
        let none = refusal(run, &[], &["mesh.cells_x=1"]);
        assert!(
            none.starts_with("mesh.cells_x, mesh.cells_y and mesh.cells_z are all 1"),
            "{none}"
        );
        let two = refusal(run, &[], &["mesh.cells_z=4"]);
        assert!(two.starts_with("mesh.cells_x = 4 and mesh.cells_z = 4 make two axes"), "{two}");
    }

    // Goal: an active axis with fewer interior cells than the reconstruction's ghost width is a
    // configuration error, not an assertion in `mesh`.
    #[test]
    fn an_axis_shorter_than_the_ghost_width_is_refused() {
        let run =
            Run { direction: Direction::AlongY, cells: 2, speed: 1.0, courant: 0.45, end: 0.3 };
        let refused = init_with::<Wide>(run, &[1.0, 1.0], &[]);
        let error = refused.expect_err("two cells do not hold three ghost cells");
        assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
        assert_eq!(
            &*error.message,
            "mesh.cells_y = 2 is below the ghost width 3 of the reconstruction; use at least 3 \
             cells",
        );
    }

    /// Asserts that `C`'s [`Combination::COURANT_MAX`] is `limit`, that init accepts ν = `limit`
    /// and, below 1, that it refuses the next double above, the smallest value that the limit
    /// must refuse, with a message that names `time.courant` and the limit. Above 1 the
    /// configuration's kind refuses ν before init sees it.
    fn assert_courant_limit<C: Combination<System = Advection>>(limit: f64) {
        assert_eq!(C::COURANT_MAX.to_bits(), limit.to_bits(), "the combination's limit is {limit}");
        let run =
            Run { direction: Direction::AlongX, cells: 8, speed: 1.0, courant: limit, end: 1.0 };
        let averages = varied(8);
        let accepted = init_with::<C>(run, &averages, &[]);
        assert!(accepted.is_ok(), "ν = {limit} is accepted: {:?}", accepted.err());
        if limit < 1.0 {
            let above = limit.next_up();
            let refused = init_with::<C>(Run { courant: above, ..run }, &averages, &[]);
            let error = refused.expect_err("a Courant number above the limit is refused");
            assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
            let start = format!("time.courant = {above} is above {limit}, ");
            assert!(error.message.starts_with(&start), "{}", error.message);
            let end = format!("; set time.courant to at most {limit}");
            assert!(error.message.ends_with(&end), "{}", error.message);
        }
    }

    // Goal: init accepts each combination's limit and refuses a Courant number above it with a
    // message that names `time.courant` and the limit: ½ for every M0b PLM combination, which is
    // TVD for ν ≤ ½, and 1 for donor cell under forward Euler, which is monotone for ν ≤ 1 (the
    // M0b plan, Numerics). Above 1 the configuration's kind refuses ν before init sees it, so
    // donor cell's limit is only accepted here. Method: `assert_courant_limit` on every
    // combination of `crate::problem`, at ν = its limit and, for a limit below 1, the next
    // double above, and the full message once.
    #[test]
    fn a_courant_number_above_the_combinations_limit_is_refused() {
        assert_courant_limit::<AdvectionDonorCellLlf>(1.0);
        assert_courant_limit::<AdvectionDonorCellHlle>(1.0);
        assert_courant_limit::<AdvectionPlmMinmodLlfSspRk2>(0.5);
        assert_courant_limit::<AdvectionPlmMinmodLlfSspRk3>(0.5);
        assert_courant_limit::<AdvectionPlmMinmodHlleSspRk2>(0.5);
        assert_courant_limit::<AdvectionPlmMinmodHlleSspRk3>(0.5);
        assert_courant_limit::<AdvectionPlmVanLeerLlfSspRk2>(0.5);
        assert_courant_limit::<AdvectionPlmVanLeerLlfSspRk3>(0.5);
        assert_courant_limit::<AdvectionPlmVanLeerHlleSspRk2>(0.5);
        assert_courant_limit::<AdvectionPlmVanLeerHlleSspRk3>(0.5);
        assert_courant_limit::<AdvectionPlmMcLlfSspRk2>(0.5);
        assert_courant_limit::<AdvectionPlmMcLlfSspRk3>(0.5);
        assert_courant_limit::<AdvectionPlmMcHlleSspRk2>(0.5);
        assert_courant_limit::<AdvectionPlmMcHlleSspRk3>(0.5);

        let run =
            Run { direction: Direction::AlongX, cells: 8, speed: 1.0, courant: 0.6, end: 1.0 };
        let refused = init_with::<AdvectionPlmMcHlleSspRk3>(run, &varied(8), &[]);
        let error = refused.expect_err("PLM refuses ν = 0.6");
        assert_eq!(
            &*error.message,
            "time.courant = 0.6 is above 0.5, the largest Courant number of the run's \
             combination of reconstruction, Riemann solver and integrator; set time.courant to \
             at most 0.5",
        );
    }

    // Goal: values that the configuration's kinds allow but the run cannot use are refused,
    // each naming its key: an end time that is not positive, a budget that is not positive or
    // below one block, a run's directory that is empty or too long, a speed of zero along
    // the active axis, and a time step that rounds to zero or overflows. A directory one byte
    // shorter than the limit is accepted.
    #[test]
    fn configuration_values_the_run_cannot_use_are_refused() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.45, end: 0.3 };
        let averages = varied(4);
        let starts = [
            ("time.end=0.0", "time.end = 0 is not after the start"),
            ("memory.budget_bytes=-1", "memory.budget_bytes = -1 is not positive"),
            ("memory.budget_bytes=100", "memory.budget_bytes = 100 does not hold one block"),
            ("run.directory=\"\"", "run.directory is empty"),
            ("advection.velocity_x=0.0", "the largest signal speed is zero"),
            (
                "time.courant=5e-324",
                "the time step ν Δx / s = 5e-324 × 2.5e-1 / 1e0 rounds to zero",
            ),
            (
                "advection.velocity_x=1e-320",
                "the time step ν Δx / s = 4.5e-1 × 2.5e-1 / 1e-320 overflows",
            ),
        ];
        for (set, start) in starts {
            let message = refusal(run, &averages, &[set]);
            assert!(message.starts_with(start), "{set}: {message}");
        }
        let limit = RUN_DIRECTORY_BYTES_LIMIT;
        let long = format!("run.directory=\"{}\"", "d".repeat(CellCount::new(limit).to_usize()));
        let message = refusal(run, &averages, &[&long]);
        assert!(message.starts_with(&format!("run.directory is {limit} bytes long")), "{message}");
        let short = CellCount::new(limit - 1).to_usize();
        let accepted = format!("run.directory=\"{}\"", "d".repeat(short));
        let initialised = init_with::<AdvectionDonorCellLlf>(run, &averages, &[&accepted]);
        let solver = initialised.expect("a directory below the limit is accepted");
        assert_eq!(solver.run_directory().len(), short, "the directory is kept");
    }

    // Goal: an infinite largest signal speed is refused as infinite, not with advice to raise
    // time.courant, which no Courant number would help; no configuration of advection reaches it,
    // since its speed is a velocity that the configuration keeps finite.
    #[test]
    fn an_infinite_signal_speed_is_refused_as_infinite() {
        let factors = super::CflFactors { speed: f64::INFINITY, courant: 0.45, spacing: 0.25 };
        let message = super::time_step_refusal_of(factors);
        let start = "the largest signal speed is infinite, so the time step ν Δx / s is zero at \
                     time.courant = 4.5e-1 and at any other";
        assert!(message.starts_with(start), "{message}");
        assert!(!message.contains("raise time.courant"), "{message}");
    }

    // Goal: a time step that rounds to zero asks for a Courant number above the one refused,
    // not for that one again.
    #[test]
    fn a_time_step_that_rounds_to_zero_asks_for_a_larger_courant_number() {
        let factors = super::CflFactors { speed: 1.0, courant: 5.0e-324, spacing: 0.25 };
        let message = super::time_step_refusal_of(factors);
        assert!(message.ends_with("raise time.courant above 5e-324, up to 1"), "{message}");
        assert!(!message.contains("time.courant = "), "{message}");
    }

    // Goal: a negative largest signal speed is a programmer error, not a speed of zero.
    #[test]
    #[should_panic(expected = "the largest signal speed is a number, not negative: -1")]
    fn a_negative_signal_speed_is_a_programmer_error() {
        let factors = super::CflFactors { speed: -1.0, courant: 0.45, spacing: 0.25 };
        drop(super::time_step_refusal_of(factors));
    }

    // Goal: a largest signal speed that is NaN is a programmer error named as such.
    #[test]
    #[should_panic(expected = "the largest signal speed is a number, not negative: NaN")]
    fn a_signal_speed_that_is_nan_is_a_programmer_error() {
        let factors = super::CflFactors { speed: f64::NAN, courant: 0.45, spacing: 0.25 };
        drop(super::time_step_refusal_of(factors));
    }

    // Goal: the check on a problem's schema finds every solver key, and misses one that lacks.
    #[test]
    fn a_schema_must_list_the_solver_keys() {
        assert!(schema_holds_solver_keys(&SCHEMA), "the test schema lists them");
        let (_, without_cells_x) = SCHEMA.split_at(1);
        assert!(!schema_holds_solver_keys(without_cells_x), "mesh.cells_x is missing");
    }

    /// A problem that refuses its parameters, as one refuses a value its key's kind allows.
    #[derive(Debug)]
    struct Refusing;

    impl Problem for Refusing {
        type Combination = AdvectionDonorCellLlf;
        type Settings = ();

        const NAME: &'static str = "profile";
        const SCHEMA: &'static [Key] = &SCHEMA;

        fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
            let velocity = config.float(KEY_VELOCITY_X.name);
            assert!(velocity.is_finite(), "the configuration holds a finite velocity: {velocity}");
            let message = format!("advection.velocity_x = {velocity} is refused");
            Err(InitError { reason: InitReason::Configuration, message: message.into() })
        }

        fn initial_conditions(
            &self,
            _parameters: &AdvectionParameters,
            _settings: &(),
            _block: &mut BlockMut<'_>,
        ) {
            panic!("init stops at the refused parameters");
        }
    }

    // Goal: each error prints as its message alone, which the command line writes after
    // `ERROR`.
    #[test]
    fn errors_print_as_their_messages() {
        let init = super::configuration_error("time.end = 0 is not positive".to_owned());
        assert_eq!(init.to_string(), "time.end = 0 is not positive", "an init error");
        let message = "step 3 at time 1e0: the largest signal speed is zero";
        let step = super::StepError { reason: StepReason::TimeStep, message: message.into() };
        assert_eq!(step.to_string(), message, "a step error");
    }

    // Goal: a solver's debug form names the solver and its settings, time, steps and signal
    // speed. Method: one step of Δt = 1/8, at N = 4, ν = 1/2 and a = 1.
    #[test]
    fn a_solver_prints_its_time_and_steps_for_debugging() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let mut solver = init(run, &varied(4));
        let step = solver.step(1.0).expect("the step is taken");
        assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / a = 1/8");
        let text = format!("{solver:?}");
        assert!(text.starts_with("Solver { settings: Settings { "), "{text}");
        let end = ", time: 0.125, steps: StepCount(1), signal_speed: 1.0, .. }";
        assert!(text.ends_with(end), "{text}");
    }

    // Goal: a problem's refusal of its parameters is init's refusal, not a panic.
    #[test]
    fn a_problem_that_refuses_its_parameters_refuses_the_run() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let text = run.text();
        let input = Input { file: "run.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SCHEMA).expect("the test's configuration parses");
        let refused = Solver::init(&config, Refusing).expect_err("init refuses the run");
        let message = "advection.velocity_x = 1 is refused";
        let expected = InitError { reason: InitReason::Configuration, message: message.into() };
        assert_eq!(refused, expected, "the problem's error");
    }

    // Goal: a run whose end time is exactly STEPS_MAX steps of its time step is accepted at
    // init, and one that needs a step more is refused. Method: N = 4, ν = 1 and a = 1 give
    // Δt = 1/4, so the end times (2³² − 1)/4 and 2³²/4 need STEPS_MAX and STEPS_MAX + 1 steps,
    // both exactly.
    #[test]
    fn a_run_of_exactly_the_most_steps_is_accepted() {
        let most = f64::from(STEPS_MAX) / 4.0;
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 1.0, end: most };
        assert_eq!(most / 0.25, f64::from(STEPS_MAX), "the end time is STEPS_MAX steps");
        let solver = init_with::<AdvectionDonorCellLlf>(run, &varied(4), &[]);
        let taken = solver.expect("the run is taken");
        assert_eq!(taken.end_time().to_bits(), most.to_bits(), "with its end time");
        let more = Run { end: 1_073_741_824.0, ..run };
        let message = refusal(more, &varied(4), &[]);
        assert!(
            message.starts_with("time.end = 1073741824 needs about 4.294967296e9"),
            "{message}"
        );
    }

    // Goal: a checkpoint whose state is not finite is refused as not finite, and the time and
    // the steps stay those of the initial conditions.
    #[test]
    fn a_checkpoint_that_is_not_finite_is_refused() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let mut solver = init(run, &varied(4));
        let blocks: Vec<Box<[f64]>> =
            solver.blocks().map(|_| vec![f64::NAN; 4].into_boxed_slice()).collect();
        let refused = solver.restore(0.5, StepCount::new(7), &blocks).expect_err("refused");
        assert_eq!(refused.reason, InitReason::NonFinite, "{}", refused.message);
        assert!(refused.message.starts_with("the checkpoint's state is not finite: "), "{refused}");
        assert_eq!(solver.time().to_bits(), 0.0_f64.to_bits(), "the time stays 0");
        assert_eq!(solver.steps(), StepCount::new(0), "the steps stay 0");
    }

    // Goal: a run may take its last step, the one that brings its steps to STEPS_MAX, and only
    // the run past it fails. Method: the counter is set one below the limit; Δt = 1/8 at N = 4,
    // ν = 1/2 and a = 1.
    #[test]
    fn a_run_may_take_its_last_step() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let mut solver = init(run, &varied(4));
        solver.steps = StepCount::new(STEPS_MAX - 1);
        solver.advance_to(0.125).expect("the last step is taken");
        assert_eq!(solver.steps(), StepCount::new(STEPS_MAX), "the run took its last step");
        assert_eq!(solver.time().to_bits(), 0.125_f64.to_bits(), "to the time asked for");
        let past = solver.advance_to(0.25).expect_err("no run past the limit");
        assert_eq!(past.reason, StepReason::StepLimit, "{}", past.message);
    }

    // Goal: a step whose time left is exactly the CFL step ends at the end time, though the
    // time reached plus the step rounds to another number. Method: N = 4, ν = 0.8 and a = 1
    // give Δt = 0.2; from t = 0.044, the end 0.24400000000000002 is 0.2 away after rounding,
    // while 0.044 + 0.2 rounds to 0.244.
    #[test]
    fn a_step_of_exactly_the_time_left_ends_at_the_end_time() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.8, end: 1.0 };
        let mut solver = init(run, &varied(4));
        let (start, end) = (0.044_f64, 0.244_000_000_000_000_02_f64);
        assert_eq!((end - start).to_bits(), 0.2_f64.to_bits(), "the time left is Δt");
        assert_ne!((start + 0.2).to_bits(), end.to_bits(), "the time plus Δt is not the end");
        solver.time = start;
        let step = solver.step(end).expect("the step is taken");
        assert_eq!(step.to_bits(), 0.2_f64.to_bits(), "the step is Δt");
        assert_eq!(solver.time().to_bits(), end.to_bits(), "the step ends at the end time");
    }

    // Goal: a step too short to move the time, so that the time plus the step rounds back to
    // the time, is an error that leaves the state, the time and the steps alone, not a step
    // that a run repeats until STEPS_MAX. Method: Δt = 1/8, at N = 4, ν = 1/2 and a = 1, from
    // t = 1e20, whose neighbours are 16384 apart.
    #[test]
    fn a_step_too_short_to_move_the_time_is_refused() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let mut solver = init(run, &varied(4));
        solver.time = 1.0e20;
        let refused = solver.step(2.0e20).expect_err("the step is refused");
        assert_eq!(refused.reason, StepReason::TimeStep, "{}", refused.message);
        let message = "step 0 at time 1e20: the time step 1.25e-1 is too short to move the time, \
                       which rounds back to itself; raise time.courant, or lower the cells";
        assert_eq!(&*refused.message, message, "the error names the step and the time");
        assert_eq!(solver.time().to_bits(), 1.0e20_f64.to_bits(), "the time stays");
        assert_eq!(solver.steps(), StepCount::new(0), "the steps stay");
        assert_eq!(bits(&averages(&solver)), bits(&varied(4)), "the state stays");
    }

    /// A reconstruction whose stencil reaches two cells on each side of a face. Each face state
    /// leans on the cell beyond it: `ū_{i−1} + (ū_i − ū_{i−2})/4` on the left and
    /// `ū_i − (ū_{i+1} − ū_{i−1})/4` on the right, so that each of the four rows changes one
    /// of the two states.
    #[derive(Debug)]
    struct FourCells;

    impl Reconstruction for FourCells {
        const GHOST_WIDTH: CellCount = CellCount::new(2);

        fn faces_along_row(cells: &[f64], left: &mut [f64], right: &mut [f64], _: FaceRow) {
            assert_eq!(left.len() + 3, cells.len(), "one face state per interior face");
            assert_eq!(right.len(), left.len(), "as many right states as left states");
            let states = left.iter_mut().zip(right.iter_mut());
            for ((left_state, right_state), &[far_below, below, above, far_above]) in
                states.zip(cells.array_windows())
            {
                *left_state = below + (above - far_below) * 0.25;
                *right_state = above - (far_above - below) * 0.25;
            }
        }

        fn faces_across_rows(rows: &[&[f64]], left: &mut [f64], right: &mut [f64], _: FaceRow) {
            let &[far_below, below, above, far_above] = rows else {
                panic!("the stencil reads four rows, not {}", rows.len());
            };
            assert_eq!(left.len(), below.len(), "one left state per cell along x");
            assert_eq!(right.len(), below.len(), "one right state per cell along x");
            let states = left.iter_mut().zip(right.iter_mut());
            let cells = far_below.iter().zip(below).zip(above.iter().zip(far_above));
            for (
                (left_state, right_state),
                ((&cell_far_below, &cell_below), (&cell_above, &cell_far_above)),
            ) in states.zip(cells)
            {
                *left_state = cell_below + (cell_above - cell_far_below) * 0.25;
                *right_state = cell_above - (cell_far_above - cell_below) * 0.25;
            }
        }
    }

    /// M0's combination with [`FourCells`] as its reconstruction.
    #[derive(Debug)]
    struct FourCellsLlf;

    impl Combination for FourCellsLlf {
        type Coordinates = Cartesian;
        type Reconstruction = FourCells;
        type Riemann = LocalLaxFriedrichs;
        type Source = NoSource;
        type System = Advection;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: the test takes three steps and claims no stability.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = FORWARD_EULER;
    }

    // Goal: across rows, the stencil holds every row of a reconstruction that reads two rows on
    // each side of a face, in order: a run of [`FourCells`] along y or z gives the bits of the
    // same run along x, whose stencil is the row itself. Method: three steps at N = 16 and
    // ν = 0.45.
    #[test]
    fn a_wide_stencil_across_rows_gives_the_bits_along_a_row() {
        let results = Direction::ALL.map(|direction| {
            let run = Run { direction, cells: 16, speed: 0.7, courant: 0.45, end: 1.0 };
            let initialised = init_with::<FourCellsLlf>(run, &varied(16), &[]);
            let mut solver = initialised.expect("the run initialises");
            for _ in 0..3 {
                let step = solver.step(1.0).expect("the step is taken");
                assert!(step > 0.0, "the step moves the time forward");
            }
            bits(&averages(&solver))
        });
        let [along_x, along_y, along_z] = results;
        assert_ne!(along_x, bits(&varied(16)), "the steps change the state");
        assert_eq!(along_x, along_y, "x and y");
        assert_eq!(along_x, along_z, "x and z");
    }

    /// A source that weighs the four states at a cell's faces, each with a weight of its own, times
    /// the speed normal to the face.
    #[derive(Debug)]
    struct Weighted;

    impl SourceTerm<Advection> for Weighted {
        const PRESENT: bool = true;

        fn source(
            faces: CellFaces<Scalar>,
            parameters: &AdvectionParameters,
        ) -> CheckedSource<Scalar> {
            let CellFaces { low, high } = faces;
            let [speed_normal, _, _] = parameters.velocity;
            let own = 2.0 * low.right.value + 4.0 * high.left.value;
            let neighbours = low.left.value + 8.0 * high.right.value;
            let source = Scalar { value: speed_normal * (own + neighbours) };
            CheckedSource { source, checks_pass: true }
        }
    }

    /// [`FourCellsLlf`] with [`Weighted`] as its source.
    #[derive(Debug)]
    struct FourCellsWeighted;

    impl Combination for FourCellsWeighted {
        type Coordinates = Cartesian;
        type Reconstruction = FourCells;
        type Riemann = LocalLaxFriedrichs;
        type Source = Weighted;
        type System = Advection;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: the test takes one step and claims no stability.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = FORWARD_EULER;
    }

    // Goal: one step adds the source of each cell, from the states at its own two faces in the face
    // frame, with its sign and the factor Δt/Δx of the flux difference, along each axis. Method: by
    // hand, with N = 4, ν = ½ and a = 1, so Δt/Δx = ½, and the averages 1, 2, 4 and 8.
    // [`FourCells`] gives the faces below the cells the left states 7.25, −0.5, 2.75 and 5.5 and
    // the right states 2.5, 1.25, 2.5 and 8.75, all distinct within each cell. The upwind flux
    // is the left state, so the flux differences are −7.75, 3.25, 2.75 and 1.75. The weights 1, 2,
    // 4 and 8 on the low face's left and right and the high face's left and right states give the
    // sources 20.25, 33, 99.75 and 72. Each average gains half of source less flux difference.
    // Every operation is exact.
    #[test]
    fn a_step_adds_the_source_with_the_factor_of_the_flux_difference() {
        for direction in Direction::ALL {
            let run = Run { direction, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
            let initialised = init_with::<FourCellsWeighted>(run, &[1.0, 2.0, 4.0, 8.0], &[]);
            let mut solver = initialised.expect("the run initialises");
            let step = solver.step(1.0).expect("the step is taken");
            assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
            let expected = [15.0, 16.875, 52.5, 43.125];
            assert_eq!(bits(&averages(&solver)), bits(&expected), "{direction:?}");
        }
    }

    /// The decay S = −u, in units of a flux difference, from the cell's own two face states. Its
    /// flag fails in a cell whose own state is above [`FLAGGED_ABOVE`].
    #[derive(Debug)]
    struct Decay;

    impl SourceTerm<Advection> for Decay {
        const PRESENT: bool = true;

        fn source(faces: CellFaces<Scalar>, _: &AdvectionParameters) -> CheckedSource<Scalar> {
            let own = f64::midpoint(faces.low.right.value, faces.high.left.value);
            CheckedSource { source: Scalar { value: -own }, checks_pass: own <= FLAGGED_ABOVE }
        }
    }

    /// Donor cell, LLF and SSP-RK2 with [`Decay`] as its source.
    #[derive(Debug)]
    struct DecayHeun;

    impl Combination for DecayHeun {
        type Coordinates = Cartesian;
        type Reconstruction = DonorCell;
        type Riemann = LocalLaxFriedrichs;
        type Source = Decay;
        type System = Advection;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: SSP-RK2 keeps forward Euler's limit.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = SSP_RK2;
    }

    /// Initialises [`DecayHeun`] with four cells along `direction` at a = 1 and ν = ½, so that
    /// Δt/Δx = ½.
    fn decay_init(direction: Direction, averages: &[f64]) -> Solver<Profile<DecayHeun>> {
        let run = Run { direction, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        init_with::<DecayHeun>(run, averages, &[]).expect("the run initialises")
    }

    // Goal: each stage evaluates the source from the state that it reads. Method: a uniform state,
    // whose flux differences are zero, decays by S = −u with z = Δt/Δx = ½. A step of SSP-RK2 takes
    // u to (1 − z + z²/2) u = 0.625 u. With the source of the first stage in both stages it would
    // take u to (1 − z) u = 0.5 u.
    #[test]
    fn each_stage_takes_its_source_from_its_own_state() {
        for direction in Direction::ALL {
            let mut solver = decay_init(direction, &[1.0; 4]);
            let step = solver.step(1.0).expect("the step is taken");
            assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
            assert_eq!(bits(&averages(&solver)), bits(&[0.625; 4]), "{direction:?}");
        }
    }

    // Goal: a cell whose source term's checks fail stops the run at its row, in every build
    // (ADR-20261215-1518), with a message that names the sweep and the row. Method: the state 8 of
    // the third cell along z, at k = 3 behind donor cell's one ghost cell, is above what [`Decay`]
    // takes; the Riemann solver's checks pass.
    #[test]
    #[should_panic(
        expected = "a cell failed the source term's checks in the AlongZ sweep, row RowPosition { \
                    along_y: CellIndex(0), along_z: CellIndex(3) }"
    )]
    fn a_failed_source_check_stops_its_row() {
        let result = decay_init(Direction::AlongZ, &[1.0, 2.0, 8.0, 1.0]).step(1.0);
        unreachable!("the step must panic, not return {result:?}");
    }

    // Goal: the same in a sweep along the row, where a cell in the middle of the row fails and the
    // cells after it pass.
    #[test]
    #[should_panic(
        expected = "a cell failed the source term's checks in the AlongX sweep, row RowPosition { \
                    along_y: CellIndex(0), along_z: CellIndex(0) }"
    )]
    fn a_failed_source_check_stops_its_row_along_x() {
        let result = decay_init(Direction::AlongX, &[1.0, 2.0, 8.0, 1.0]).step(1.0);
        unreachable!("the step must panic, not return {result:?}");
    }

    // Goal: the message names the cell, and says that its source is finite where another check
    // failed. Method: the state 8 of the third cell along z is above what [`Decay`] takes, and its
    // source, −8, is finite.
    #[test]
    #[should_panic(
        expected = "at cell (0, 0, 2): its source is finite, and another check failed, such as \
                    that of a step of the bed"
    )]
    fn a_failed_source_check_names_its_cell() {
        let result = decay_init(Direction::AlongZ, &[1.0, 2.0, 8.0, 1.0]).step(1.0);
        unreachable!("the step must panic, not return {result:?}");
    }

    // Goal: a combination without a source term has no pool of sources, and its budget is that of
    // the four other pools; one with a source has the pool, and its budget holds one more. Method:
    // 4 cells and two ghost cells are 48 bytes, so four pools and three scratch arrays need
    // 336 bytes, and five pools 384. 528 bytes leave four pools 96 bytes each, two blocks, and five
    // pools 76, one block.
    #[test]
    fn a_combination_without_a_source_allocates_no_source_pool() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let (needed, shared) = (["memory.budget_bytes=336"], ["memory.budget_bytes=528"]);
        for (budget, blocks) in [(needed, 1), (shared, 2)] {
            let initialised = init_with::<AdvectionDonorCellLlf>(run, &varied(4), &budget);
            let without = initialised.expect("the budget holds the pools");
            assert!(without.sources.is_none(), "no pool of sources, {budget:?}");
            assert_eq!(without.state.capacity().value(), blocks, "{budget:?}");
        }
        for budget in [["memory.budget_bytes=384"], shared] {
            let initialised = init_with::<DecayHeun>(run, &varied(4), &budget);
            let with = initialised.expect("the budget holds the pools and the sources");
            let sources = with.sources.as_ref().expect("a pool of sources");
            assert_eq!(sources.taken().value(), 1, "a block of sources, {budget:?}");
            assert_eq!(sources.capacity().value(), 1, "{budget:?}");
            assert_eq!(with.state.capacity().value(), 1, "{budget:?}");
        }
        let refused = init_with::<DecayHeun>(run, &varied(4), &["memory.budget_bytes=383"]);
        let error = refused.expect_err("one byte fewer is refused");
        let expected = "memory.budget_bytes = 383 does not hold one block: its 5 registers, flux \
                        and source arrays and the 3 scratch arrays of 48 bytes each need 384 \
                        bytes; raise it to at least 384";
        assert_eq!(&*error.message, expected, "the message counts the pool of sources");
    }

    // Goal: the steps after init allocate nothing with a source term either (ADR-0003).
    #[test]
    fn steps_with_a_source_do_not_allocate() {
        let mut solver = decay_init(Direction::AlongY, &[1.0, 2.0, 3.0, 4.0]);
        let advanced = alloc_guard::assert_no_allocations(|| solver.advance_to(1.0));
        advanced.expect("the run advances");
        assert_eq!(solver.steps(), StepCount::new(8), "eight steps of 1/8");
    }

    /// Five variables, the state of the Euler equations, each carried by linear advection: a system
    /// whose state has a vector, over the parameters of the test's problem.
    #[derive(Debug)]
    struct Carried;

    impl EquationSystem for Carried {
        type Conserved = EulerConserved;
        type Parameters = AdvectionParameters;
        type Primitive = EulerConserved;

        fn primitive_from_conserved(
            conserved: EulerConserved,
            _: &AdvectionParameters,
        ) -> EulerConserved {
            conserved
        }

        fn conserved_from_primitive(
            primitive: EulerConserved,
            _: &AdvectionParameters,
        ) -> EulerConserved {
            primitive
        }

        fn flux_physical(
            primitive: EulerConserved,
            parameters: &AdvectionParameters,
        ) -> EulerConserved {
            let [speed_normal, _, _] = parameters.velocity;
            primitive * speed_normal
        }

        fn signal_speed_max(primitive: EulerConserved, parameters: &AdvectionParameters) -> f64 {
            Advection::signal_speed_max(Scalar { value: primitive.density }, parameters)
        }
    }

    impl WaveSpeedBounds for Carried {
        fn signal_speeds(
            left: EulerConserved,
            right: EulerConserved,
            parameters: &AdvectionParameters,
        ) -> SignalSpeeds {
            let [below, above] = [left, right].map(|state| Scalar { value: state.density });
            Advection::signal_speeds(below, above, parameters)
        }

        fn signal_range(
            primitive: EulerConserved,
            parameters: &AdvectionParameters,
        ) -> SignalSpeeds {
            Advection::signal_range(Scalar { value: primitive.density }, parameters)
        }
    }

    impl AdmissibleStates for Carried {
        fn is_admissible(_: EulerConserved, _: &AdvectionParameters) -> bool {
            true
        }

        fn inadmissible_variable(
            _: EulerConserved,
            _: &AdvectionParameters,
        ) -> Option<InadmissibleVariable> {
            None
        }
    }

    impl Variables for Carried {
        const COUNT: VariableCount = <Euler as Variables>::COUNT;
        const DIRECTIONS: &'static [Direction] = <Euler as Variables>::DIRECTIONS;

        fn conserved_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> EulerConserved {
            Euler::conserved_load(value)
        }

        fn primitive_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> EulerConserved {
            Euler::conserved_load(value)
        }

        fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: EulerConserved, store: Write) {
            Euler::conserved_store(state, store);
        }

        fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: EulerConserved, store: Write) {
            Euler::conserved_store(state, store);
        }
    }

    /// A source of [`Carried`] that adds twice the cell's own vector and, to its components in the
    /// face frame, 2, 4 and 6.
    #[derive(Debug)]
    struct Push;

    impl SourceTerm<Carried> for Push {
        const PRESENT: bool = true;

        fn source(
            faces: CellFaces<EulerConserved>,
            _: &AdvectionParameters,
        ) -> CheckedSource<EulerConserved> {
            let own = faces.low.right;
            let [normal, transverse_first, transverse_second] = own.momentum;
            let momentum =
                [2.0 * normal + 2.0, 2.0 * transverse_first + 4.0, 2.0 * transverse_second + 6.0];
            let source = EulerConserved { density: 0.0, momentum, energy: 8.0 };
            CheckedSource { source, checks_pass: true }
        }
    }

    /// Donor cell, LLF and forward Euler over [`Carried`] with [`Push`] as its source.
    #[derive(Debug)]
    struct CarriedPush;

    impl Combination for CarriedPush {
        type Coordinates = Cartesian;
        type Reconstruction = DonorCell;
        type Riemann = LocalLaxFriedrichs;
        type Source = Push;
        type System = Carried;

        const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
        /// M0's: donor cell under forward Euler.
        const COURANT_MAX: f64 = 1.0;
        const INTEGRATOR: Table = FORWARD_EULER;
    }

    // Goal: the source term sees its states in the face frame, and its source is turned back into
    // the global frame, variable by variable. Method: a uniform state, whose flux differences are
    // zero, of density 1, vector (10, 20, 30) and energy 5, with Δt/Δx = ½. Half of [`Push`]'s
    // source doubles the vector and adds 1 to its normal component, 2 to the first transverse one
    // and 3 to the second, which are x, y, z along x, y, z, x along y, and z, x, y along z. A
    // vector that is turned only one way doubles into the wrong components.
    #[test]
    fn the_source_is_computed_in_the_frame_of_the_faces() {
        let expected = [
            (Direction::AlongX, [21.0, 42.0, 63.0]),
            (Direction::AlongY, [23.0, 41.0, 62.0]),
            (Direction::AlongZ, [22.0, 43.0, 61.0]),
        ];
        let initial: Vec<f64> =
            [1.0, 10.0, 20.0, 30.0, 5.0].into_iter().flat_map(|value| [value; 4]).collect();
        for (direction, [along_x, along_y, along_z]) in expected {
            let run = Run { direction, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
            let initialised = init_with::<CarriedPush>(run, &initial, &[]);
            let mut solver = initialised.expect("the run initialises");
            let step = solver.step(1.0).expect("the step is taken");
            assert_eq!(step.to_bits(), 0.125_f64.to_bits(), "Δt = ν Δx / |a| = 1/8");
            let values: Vec<f64> = [1.0, along_x, along_y, along_z, 9.0]
                .into_iter()
                .flat_map(|value| [value; 4])
                .collect();
            assert_eq!(bits(&averages(&solver)), bits(&values), "{direction:?}");
        }
    }

    // Goal: the memory budget must hold one block in each pool and the scratch arrays. The bytes
    // that needs are accepted; one byte fewer is refused, with the count of each; 0 bytes are
    // refused as not positive, and 1 byte as too few; and a budget whose pools would hold more
    // blocks than a `u32` counts is refused. Each pool holds the whole blocks of its quarter of
    // what the scratch arrays leave. Method: 4 cells along x and a ghost cell on each
    // side are 6 values, 48 bytes; 4 pools and 3 scratch arrays need 7 × 48 = 336 bytes. Each
    // pool's share is what the scratch arrays leave, split four ways: 528 bytes give each pool
    // 96 bytes, two blocks, and 524 bytes 95, one block. 2⁴⁰ bytes give each pool more than 2³²
    // blocks.
    #[test]
    fn the_memory_budget_must_hold_one_block() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let averages = varied(4);
        let exact =
            init_with::<AdvectionDonorCellLlf>(run, &averages, &["memory.budget_bytes=336"]);
        let solver = exact.expect("the bytes needed are accepted");
        assert_eq!(solver.state.capacity().value(), 1, "the pool holds one block");
        for (budget, blocks) in [(524, 1), (528, 2)] {
            let set = format!("memory.budget_bytes={budget}");
            let initialised = init_with::<AdvectionDonorCellLlf>(run, &averages, &[&set]);
            let shared = initialised.expect("the budget holds a block");
            assert_eq!(shared.state.capacity().value(), blocks, "{budget} bytes");
        }
        let short = refusal(run, &averages, &["memory.budget_bytes=335"]);
        let expected = "memory.budget_bytes = 335 does not hold one block: its 4 registers and \
                        flux arrays and the 3 scratch arrays of 48 bytes each need 336 bytes; \
                        raise it to at least 336";
        assert_eq!(&*short, expected, "one byte fewer");
        let zero = refusal(run, &averages, &["memory.budget_bytes=0"]);
        let not_positive =
            "memory.budget_bytes = 0 is not positive; set the bytes the blocks may take";
        assert_eq!(&*zero, not_positive, "no bytes");
        let one = refusal(run, &averages, &["memory.budget_bytes=1"]);
        assert!(one.starts_with("memory.budget_bytes = 1 does not hold one block: "), "{one}");
        let huge = refusal(run, &averages, &["memory.budget_bytes=1099511627776"]);
        assert!(huge.starts_with("memory.budget_bytes = 1099511627776: "), "{huge}");
        assert!(huge.contains("more than a pool can count"), "{huge}");
        assert!(huge.ends_with("; lower it"), "{huge}");
    }

    // Goal: an active axis of exactly the ghost width is accepted. Method: [`WideStencil`]'s
    // ghost width is 3, and the run has 3 cells; no test runs its kernels.
    #[test]
    fn an_axis_of_exactly_the_ghost_width_is_accepted() {
        let run =
            Run { direction: Direction::AlongX, cells: 3, speed: 1.0, courant: 0.5, end: 1.0 };
        let initialised = init_with::<Wide>(run, &varied(3), &[]);
        let solver = initialised.expect("three cells hold the ghost width 3");
        assert_eq!(averages(&solver), varied(3), "the initial conditions are set");
    }

    // Goal: the block covers the unit cube from the origin: each axis starts at 0, and its cells
    // are 1/N long, so 1 along an axis of one cell.
    #[test]
    fn the_block_covers_the_unit_cube() {
        let run =
            Run { direction: Direction::AlongY, cells: 4, speed: 1.0, courant: 0.5, end: 1.0 };
        let solver = init(run, &varied(4));
        let (_, block) = solver.blocks().next().expect("the run's block");
        let geometry = block.geometry();
        let axes = [geometry.row, geometry.along_y, geometry.along_z];
        let origins = axes.map(|axis| axis.origin.to_bits());
        let spacings = axes.map(|axis| axis.spacing.to_bits());
        assert_eq!(origins, [0.0_f64.to_bits(); 3], "each axis starts at 0");
        assert_eq!(spacings, [1.0_f64, 0.25, 1.0].map(f64::to_bits), "the cells' lengths");
    }

    // Goal: M0's combination allows the periodic boundary condition only: any other name, one in
    // capitals included, is refused with the allowed value, and so is `outflow`, which nami has
    // but the combination does not allow.
    #[test]
    fn a_boundary_other_than_periodic_is_refused() {
        let run =
            Run { direction: Direction::AlongX, cells: 4, speed: 1.0, courant: 0.45, end: 0.3 };
        let unknown = "is not a boundary condition of nami";
        let disallowed = "is not a boundary condition that the run's combination allows";
        for (boundary, wrong) in [("outflow", disallowed), ("Periodic", unknown), ("", unknown)] {
            let message = refusal(run, &varied(4), &[&format!("mesh.boundary={boundary:?}")]);
            let expected = format!(
                "mesh.boundary = {boundary:?} {wrong}; set it to one that AdvectionDonorCellLlf \
                 allows: \"periodic\""
            );
            assert_eq!(&*message, expected.as_str(), "it names the allowed value");
        }
    }

    // Goal: the backstop counts a cell along y from the first interior cell, past the ghost
    // cells below it, as it does along x and z.
    #[test]
    fn the_backstop_counts_a_cell_along_y_from_the_interior() {
        let run =
            Run { direction: Direction::AlongY, cells: 4, speed: 1.0, courant: 0.45, end: 1.0 };
        let refused = init_with::<AdvectionDonorCellLlf>(run, &[0.0, 1.0, f64::NAN, 1.0], &[]);
        let error = refused.expect_err("init refuses initial conditions that are not finite");
        assert_eq!(error.reason, InitReason::NonFinite, "{}", error.message);
        let named = "block 0: variable 0 of interior cell (0, 2, 0) is NaN";
        assert!(error.message.contains(named), "{}", error.message);
    }
}
