//! Nothing allocates after `Solver::init` (ADR-0003): the time loop runs under
//! `alloc_guard::assert_no_allocations`, in a binary whose global allocator counts.
//!
//! [`steps_without_allocating`] takes the combination as a type parameter, so that a test for
//! another combination is one more call of it; [`GuardedSystem`] gives each equation system's
//! part of the run. The counts are per thread, and the test harness runs each test on a thread of
//! its own, so tests in parallel do not disturb each other.
//!
//! [`steps_on_several_axes_do_not_allocate`] steps blocks of two and three active axes.
//!
//! It misses: more than one block; `Solver::restore`,
//! output and diagnostics; the error paths of a step, which format their message and so allocate;
//! frees, which the guard does not check; and allocations on any thread but the caller's.

use core::any;
use core::marker::PhantomData;

use alloc_guard::{CountingAllocator, assert_no_allocations};
use base::index::{CellIndex, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition};
use kernels::advection::{Advection, AdvectionParameters, Scalar};
use kernels::burgers::{Burgers, BurgersParameters};
use kernels::euler::{Euler, EulerConserved, EulerParameters, EulerPrimitive};
use kernels::shallow_water::{
    ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
};
use kernels::system::EquationSystem;
use mesh::block::BlockMut;
use reference::contract::Axis;
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{
    AdvectionDonorCellHlle, AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2,
    AdvectionPlmMcHlleSspRk3, AdvectionPlmMcLlfSspRk2, AdvectionPlmMcLlfSspRk3,
    AdvectionPlmMinmodHlleSspRk2, AdvectionPlmMinmodHlleSspRk3, AdvectionPlmMinmodLlfSspRk2,
    AdvectionPlmMinmodLlfSspRk3, AdvectionPlmVanLeerHlleSspRk2, AdvectionPlmVanLeerHlleSspRk3,
    AdvectionPlmVanLeerLlfSspRk2, AdvectionPlmVanLeerLlfSspRk3, Boundary, BurgersDonorCellExact,
    BurgersDonorCellHlle, BurgersDonorCellLlf, BurgersPlmMcExactSspRk2, BurgersPlmMcExactSspRk3,
    BurgersPlmMcHlleSspRk2, BurgersPlmMcHlleSspRk3, BurgersPlmMcLlfSspRk2, BurgersPlmMcLlfSspRk3,
    BurgersPlmMinmodExactSspRk2, BurgersPlmMinmodExactSspRk3, BurgersPlmMinmodHlleSspRk2,
    BurgersPlmMinmodHlleSspRk3, BurgersPlmMinmodLlfSspRk2, BurgersPlmMinmodLlfSspRk3,
    BurgersPlmVanLeerExactSspRk2, BurgersPlmVanLeerExactSspRk3, BurgersPlmVanLeerHlleSspRk2,
    BurgersPlmVanLeerHlleSspRk3, BurgersPlmVanLeerLlfSspRk2, BurgersPlmVanLeerLlfSspRk3,
    COMBINATIONS, Combination, EulerDonorCellHllc, EulerDonorCellHlle, EulerDonorCellLlf,
    EulerPlmMcHllcSspRk2, EulerPlmMcHllcSspRk3, EulerPlmMcHlleSspRk2, EulerPlmMcHlleSspRk3,
    EulerPlmMcLlfSspRk2, EulerPlmMcLlfSspRk3, EulerPlmMinmodHllcSspRk2, EulerPlmMinmodHllcSspRk3,
    EulerPlmMinmodHlleSspRk2, EulerPlmMinmodHlleSspRk3, EulerPlmMinmodLlfSspRk2,
    EulerPlmMinmodLlfSspRk3, EulerPlmVanLeerHllcSspRk2, EulerPlmVanLeerHllcSspRk3,
    EulerPlmVanLeerHlleSspRk2, EulerPlmVanLeerHlleSspRk3, EulerPlmVanLeerLlfSspRk2,
    EulerPlmVanLeerLlfSspRk3, ParametersOf, Problem, ShallowWaterDonorCellHlle,
    ShallowWaterDonorCellLlf, ShallowWaterPlmMcHlleSspRk2, ShallowWaterPlmMcHlleSspRk3,
    ShallowWaterPlmMcLlfSspRk2, ShallowWaterPlmMcLlfSspRk3, ShallowWaterPlmMinmodHlleSspRk2,
    ShallowWaterPlmMinmodHlleSspRk3, ShallowWaterPlmMinmodLlfSspRk2,
    ShallowWaterPlmMinmodLlfSspRk3, ShallowWaterPlmVanLeerHlleSspRk2,
    ShallowWaterPlmVanLeerHlleSspRk3, ShallowWaterPlmVanLeerLlfSspRk2,
    ShallowWaterPlmVanLeerLlfSspRk3, Variables,
};
use solver::time_loop::{
    InitError, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT,
    KEY_END, KEY_RUN_DIRECTORY, SOLVER_KEYS, Solver,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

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

const _: () = assert!(SCHEMA.len() == SOLVER_KEYS.len() + 3, "the schema adds the velocity");

/// The ratio of specific heats γ of the Euler equations.
const KEY_GAMMA: Key = Key {
    name: "euler.gamma",
    kind: Kind::Float,
    meaning: "the ratio of specific heats",
    defines_problem: true,
};

/// The solver's keys and γ.
const SCHEMA_EULER: [Key; 9] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_GAMMA,
];

const _: () = assert!(SCHEMA_EULER.len() == SOLVER_KEYS.len() + 1, "the schema adds γ");

/// The gravity g of the shallow water equations.
const KEY_GRAVITY: Key = Key {
    name: "shallow.gravity",
    kind: Kind::Float,
    meaning: "the gravity",
    defines_problem: true,
};

/// The solver's keys and g.
const SCHEMA_SHALLOW_WATER: [Key; 9] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_GRAVITY,
];

const _: () = assert!(SCHEMA_SHALLOW_WATER.len() == SOLVER_KEYS.len() + 1, "the schema adds g");

/// The cells along the active axis.
const CELLS: u32 = 32;

/// The time the guarded run advances to, a quarter of a crossing at speed 1: about 18 steps of
/// ν Δx = 0.45 / 32 for linear advection, and about 27 of 0.3 / 32 for Burgers' equation, whose
/// largest speed starts at 1 and stays close to it. The Euler equations' largest speed starts at
/// 1.18, the sound speed on the dense side of Sod's jump, so they take at least as many steps as
/// advection does while it stays above 1. The shallow water equations' largest speed starts at
/// 3.13, the wave celerity on the deep side of the dam, so they take more.
const ADVANCE_TO: f64 = 0.25;

/// The steps the guarded run must take at least, so that it is a time loop and not one step.
const STEPS_MIN: u32 = 10;

/// The half of the active axis that a cell lies in, on one side of the initial jump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Half {
    /// The lower half of the cells.
    Lower,
    /// The upper half of the cells.
    Upper,
}

/// An equation system whose combinations the guarded run steps: its part of the configuration,
/// the parameters it reads from it, and its initial data.
trait GuardedSystem: EquationSystem + Variables {
    /// The axes that the guarded runs lie along: every one that the system has.
    const AXES: &'static [Axis];

    /// Every key of the run's configuration: the solver's keys and the system's own.
    const SCHEMA: &'static [Key];

    /// The Courant number of the run, within the Courant limit of every combination of the
    /// system.
    const COURANT: f64;

    /// The system's own section of the configuration of a run along `active`, if it has keys.
    fn section(active: Axis) -> String;

    /// Asserts that `config` reads back the values that [`GuardedSystem::section`] wrote for a
    /// run along `active`.
    fn section_holds(config: &Config, active: Axis);

    /// The system's parameters, read from the run's configuration.
    fn parameters_read(config: &Config) -> Self::Parameters;

    /// The initial average of each cell of `half`.
    fn initial(half: Half, parameters: &Self::Parameters) -> Self::Conserved;
}

/// The initial scalar of linear advection and of Burgers' equation: 1 in the lower half, 0 in the
/// upper.
fn scalar_of(half: Half) -> Scalar {
    Scalar { value: if half == Half::Lower { 1.0 } else { 0.0 } }
}

impl GuardedSystem for Advection {
    const AXES: &'static [Axis] = &Axis::ALL;
    const COURANT: f64 = 0.45;
    const SCHEMA: &'static [Key] = &SCHEMA;

    /// The velocity: speed 1 along `active`, none along the other axes.
    fn section(active: Axis) -> String {
        let is_active = Axis::ALL.map(|axis| axis == active);
        let [speed_x, speed_y, speed_z] = is_active.map(|is_on| if is_on { 1.0_f64 } else { 0.0 });
        let moving = is_active.iter().filter(|is_on| **is_on).count();
        assert_eq!(moving, 1, "speed 1 along one axis, {active}");
        format!(
            "[advection]\nvelocity_x = {speed_x:?}\nvelocity_y = {speed_y:?}\n\
             velocity_z = {speed_z:?}\n",
        )
    }

    /// Each velocity key reads the speed written for its axis: 1 along `active`, 0 along the
    /// others.
    fn section_holds(config: &Config, active: Axis) {
        let velocity_keys = [KEY_VELOCITY_X, KEY_VELOCITY_Y, KEY_VELOCITY_Z];
        for (key, axis) in velocity_keys.iter().zip(Axis::ALL) {
            let speed = if axis == active { 1.0_f64 } else { 0.0 };
            let read = config.float(key.name);
            assert_eq!(read.to_bits(), speed.to_bits(), "{} reads {read}, not {speed}", key.name);
        }
    }

    /// The velocity, which must lie along one axis with speed 1; `section_holds` checks, as the
    /// configuration is built, that each key reads what [`GuardedSystem::section`] wrote.
    fn parameters_read(config: &Config) -> AdvectionParameters {
        let keys = [KEY_VELOCITY_X, KEY_VELOCITY_Y, KEY_VELOCITY_Z];
        let velocity = keys.map(|key| config.float(key.name));
        let moving = velocity.iter().filter(|component| **component != 0.0).count();
        assert_eq!(moving, 1, "the velocity lies along one axis: {velocity:?}");
        assert!(velocity.iter().all(|component| component.is_finite()), "a finite velocity");
        let speed = velocity.iter().sum::<f64>();
        assert_eq!(speed.to_bits(), 1.0_f64.to_bits(), "the velocity reads speed 1: {velocity:?}");
        AdvectionParameters { velocity }
    }

    fn initial(half: Half, _parameters: &AdvectionParameters) -> Scalar {
        scalar_of(half)
    }
}

impl GuardedSystem for Burgers {
    const AXES: &'static [Axis] = &Axis::ALL;
    /// 0.3, below ⅓, the least Courant limit of a Burgers combination (LLF's).
    const COURANT: f64 = 0.3;
    /// Burgers' equation has no key of its own.
    const SCHEMA: &'static [Key] = &SOLVER_KEYS;

    /// None: Burgers' equation has no key.
    fn section(_active: Axis) -> String {
        String::new()
    }

    /// Nothing to read back: the schema is the solver's keys alone, and the section is empty.
    fn section_holds(_config: &Config, active: Axis) {
        assert_eq!(Self::SCHEMA.len(), SOLVER_KEYS.len(), "Burgers' equation has no key");
        assert!(Self::section(active).is_empty(), "Burgers' equation writes no section");
    }

    /// None: Burgers' equation has no parameter.
    fn parameters_read(config: &Config) -> BurgersParameters {
        let courant = config.float(KEY_COURANT.name);
        assert_eq!(courant.to_bits(), Self::COURANT.to_bits(), "the run's Courant number");
        BurgersParameters
    }

    fn initial(half: Half, _parameters: &BurgersParameters) -> Scalar {
        scalar_of(half)
    }
}

/// The γ of the guarded runs of the Euler equations: a diatomic gas.
const GAMMA: f64 = 1.4;

impl GuardedSystem for Euler {
    const AXES: &'static [Axis] = &Axis::ALL;
    /// 0.45, below ½, the least Courant limit of a combination of the Euler equations (PLM's).
    const COURANT: f64 = 0.45;
    const SCHEMA: &'static [Key] = &SCHEMA_EULER;

    /// γ, whatever the axis.
    fn section(_active: Axis) -> String {
        format!("[euler]\ngamma = {GAMMA:?}\n")
    }

    fn section_holds(config: &Config, active: Axis) {
        let read = config.float(KEY_GAMMA.name);
        assert_eq!(read.to_bits(), GAMMA.to_bits(), "axis {active}: γ reads {read}, not {GAMMA}");
        assert!(EulerParameters::accepts(read), "the system takes γ = {read}");
    }

    fn parameters_read(config: &Config) -> EulerParameters {
        EulerParameters::new(config.float(KEY_GAMMA.name))
    }

    /// Sod's two states at rest: density and pressure 1 in the lower half, 0.125 and 0.1 in the
    /// upper.
    fn initial(half: Half, parameters: &EulerParameters) -> EulerConserved {
        let (density, pressure) = if half == Half::Lower { (1.0, 1.0) } else { (0.125, 0.1) };
        let primitive = EulerPrimitive { density, velocity: [0.0; 3], pressure };
        let conserved = Self::conserved_from_primitive(primitive, parameters);
        assert_eq!(conserved.density.to_bits(), density.to_bits(), "the density is kept");
        assert!(conserved.energy > pressure, "at rest E = p/(γ − 1), above p as γ < 2");
        conserved
    }
}

/// The gravity of the guarded runs of the shallow water equations.
const GRAVITY: f64 = 9.8;

impl GuardedSystem for ShallowWater {
    /// x and y: z is the vertical.
    const AXES: &'static [Axis] = &[Axis::AlongX, Axis::AlongY];
    /// 0.45, below ½, the least Courant limit of a combination of the shallow water equations
    /// (PLM's).
    const COURANT: f64 = 0.45;
    const SCHEMA: &'static [Key] = &SCHEMA_SHALLOW_WATER;

    /// g, whatever the axis.
    fn section(_active: Axis) -> String {
        assert!(ShallowWaterParameters::accepts(GRAVITY), "the system takes g = {GRAVITY}");
        format!("[shallow]\ngravity = {GRAVITY:?}\n")
    }

    fn section_holds(config: &Config, active: Axis) {
        let read = config.float(KEY_GRAVITY.name);
        assert_eq!(read.to_bits(), GRAVITY.to_bits(), "axis {active}: g reads {read}");
        assert!(ShallowWaterParameters::accepts(read), "the system takes g = {read}");
    }

    fn parameters_read(config: &Config) -> ShallowWaterParameters {
        let courant = config.float(KEY_COURANT.name);
        assert_eq!(courant.to_bits(), Self::COURANT.to_bits(), "the run's Courant number");
        ShallowWaterParameters::new(config.float(KEY_GRAVITY.name))
    }

    /// A dam break over a step of the bed: water at rest of depth 1 over the bed 0 in the lower
    /// half, and of depth ½ over the bed ¼ in the upper, so that the source of the bed is not 0.
    fn initial(half: Half, parameters: &ShallowWaterParameters) -> ShallowWaterConserved {
        let (depth, bed) = if half == Half::Lower { (1.0, 0.0) } else { (0.5, 0.25) };
        let primitive = ShallowWaterPrimitive { depth, velocity: [0.0; 2], bed };
        let conserved = Self::conserved_from_primitive(primitive, parameters);
        assert_eq!(conserved.depth.to_bits(), depth.to_bits(), "the depth is kept");
        assert!(depth + bed > 0.25, "the water covers the step");
        conserved
    }
}

/// A step along one axis, advected or moving as its system moves it: 1 in the lower
/// half of its cells, 0 in the upper, for a scalar, Sod's states for the Euler equations, and a dam
/// break over a step of the bed for the shallow water equations. Under Burgers' equation its
/// largest speed starts at 1 and stays close to it.
#[derive(Debug)]
struct StepProfile<C> {
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination> Problem for StepProfile<C>
where
    C::System: GuardedSystem,
{
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "step";
    const SCHEMA: &'static [Key] = <C::System as GuardedSystem>::SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(ParametersOf<C>, ()), InitError> {
        let keys = [KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z];
        let cells = keys.map(|key| config.cells(key.name).value());
        assert!(cells.contains(&CELLS), "the run has {CELLS} cells along one axis: {cells:?}");
        Ok((<C::System as GuardedSystem>::parameters_read(config), ()))
    }

    fn initial_conditions(
        &self,
        parameters: &ParametersOf<C>,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let layout = block.layout();
        assert_eq!(layout.variables(), C::System::COUNT, "the block holds the system's variables");
        let extents = layout.shape().extents();
        let rows = block.state_mut();
        let mut written = 0_u32;
        for (position, cell, offset) in interior_cells(extents) {
            let half = if offset < CELLS_LOWER { Half::Lower } else { Half::Upper };
            let average = <C::System as GuardedSystem>::initial(half, parameters);
            C::System::conserved_store(average, |variable, value| {
                let mut row = CellSliceMut::new(rows.row_mut(variable, position));
                row[cell] = value;
            });
            written += 1;
        }
        assert_eq!(written, CELLS, "every interior cell along the active axis is set");
    }
}

/// The cells of the lower half of the active axis.
const CELLS_LOWER: u32 = 16;

const _: () = assert!(CELLS_LOWER * 2 == CELLS, "the step lies at the middle of the axis");

/// The interior cells of a 1D block with `extents`, each as its row, its position along the
/// row, and its offset from the first interior cell along the active axis.
fn interior_cells(extents: Extents) -> impl Iterator<Item = (RowPosition, CellIndex, u32)> {
    let (columns, cells) = (interior(extents.along_y), interior(extents.row));
    let axes = [extents.row, extents.along_y, extents.along_z];
    let active = axes.iter().filter(|extent| extent.interior.value() > 1).count();
    assert_eq!(active, 1, "the block is 1D");
    interior(extents.along_z)
        .flat_map(move |along_z| {
            columns.clone().map(move |along_y| RowPosition { along_y, along_z })
        })
        .flat_map(move |position| cells.clone().map(move |cell| (position, cell)))
        .map(move |(position, cell)| {
            // The two inactive axes have one cell each, at offset 0, so the sum of the offsets
            // is the offset along the active axis.
            let offset = offset_of(extents.row, cell)
                + offset_of(extents.along_y, position.along_y)
                + offset_of(extents.along_z, position.along_z);
            (position, cell, offset)
        })
}

/// The interior cells along an axis with `extent`, as positions within the block.
fn interior(extent: AxisExtent) -> impl Iterator<Item = CellIndex> + Clone {
    let start = extent.ghosts.value();
    let span = start..start + extent.interior.value();
    assert!(!span.is_empty(), "an axis has interior cells");
    span.map(CellIndex::new)
}

/// The offset of the interior cell at `cell` from the first interior cell of an axis with
/// `extent`.
fn offset_of(extent: AxisExtent, cell: CellIndex) -> u32 {
    let start = extent.ghosts.value();
    assert!(cell.value() >= start, "an interior cell lies past the ghost cells");
    assert!(cell.value() - start < extent.interior.value(), "an interior cell lies in the axis");
    cell.value() - start
}

/// The configuration of a run of the system `S` with [`CELLS`] cells along `active` and one
/// along the other axes, at `S`'s Courant number, with `boundary` at every face and `S`'s own
/// section.
fn configuration<S: GuardedSystem>(active: Axis, boundary: Boundary) -> Config {
    let is_active = Axis::ALL.map(|axis| axis == active);
    let [cells_x, cells_y, cells_z] = is_active.map(|is_on| if is_on { CELLS } else { 1 });
    let text = format!(
        "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
         boundary = {:?}\n\n\
         [time]\ncourant = {:?}\nend = 1.0\n\n[memory]\nbudget_bytes = 1048576\n\n\
         [run]\ndirectory = \".\"\n\n{}",
        boundary.name(),
        S::COURANT,
        S::section(active),
    );
    let input = Input { file: "no_alloc_after_init.toml", text: &text, overrides: &[] };
    let config = Config::parse(input, S::SCHEMA).expect("the test configuration parses");
    let cells_keys = [KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z];
    for (key, cells) in cells_keys.iter().zip([cells_x, cells_y, cells_z]) {
        let read = config.cells(key.name).value();
        assert_eq!(read, cells, "{} reads {read}, not the {cells} written", key.name);
    }
    S::section_holds(&config, active);
    config
}

/// Initialises a solver of the combination `C` along each axis of its system in turn, with each
/// of the boundaries that `C` allows, then advances it through at least [`STEPS_MIN`] steps inside
/// `assert_no_allocations`.
fn steps_without_allocating<C: Combination>()
where
    C::System: GuardedSystem,
{
    assert!(!C::BOUNDARIES.is_empty(), "a combination allows a boundary");
    let axes = <C::System as GuardedSystem>::AXES;
    assert!(!axes.is_empty(), "a system has an axis");
    let directions = <C::System as Variables>::DIRECTIONS.len();
    assert_eq!(axes.len(), directions, "the guarded runs lie along every axis of the system");
    let runs = axes
        .iter()
        .flat_map(|active| C::BOUNDARIES.iter().map(move |boundary| (*active, *boundary)));
    for (active, boundary) in runs {
        let config = configuration::<C::System>(active, boundary);
        let problem = StepProfile::<C> { combination: PhantomData };
        let mut solver = Solver::init(&config, problem).expect("the test run initialises");
        assert_eq!(solver.steps().value(), 0, "a new solver has taken no step");
        assert_no_allocations(|| solver.advance_to(ADVANCE_TO)).expect("the run advances");
        let steps = solver.steps().value();
        assert!(steps >= STEPS_MIN, "axis {active}: the run takes {steps} < {STEPS_MIN} steps");
        assert_eq!(solver.time().to_bits(), ADVANCE_TO.to_bits(), "the run reaches its time");
    }
}

// Goal: M0's combination (advection, donor cell, LLF, forward Euler) runs its time loop without
// allocating, along x, y and z, once `Solver::init` has allocated everything (ADR-0003).
// Method: init a solver of a step profile, then advance it about 18 steps inside
// `assert_no_allocations`, which also fails if the counting allocator is not installed.
#[test]
fn time_loop_does_not_allocate() {
    steps_without_allocating::<AdvectionDonorCellLlf>();
}

/// The last segment of the path of the type `C`, as `solver::problem::COMBINATIONS` spells it.
fn type_name_of<C>() -> &'static str {
    let path = any::type_name::<C>();
    assert!(!path.contains('<'), "a combination has no type parameters: {path}");
    let last = path.rsplit("::").next().expect("a type's path has a last segment");
    assert!(!last.is_empty(), "the type {path} has a name");
    last
}

/// Runs [`steps_without_allocating`] on `C`, which must be the type that `type_name` names, so
/// that an arm of [`steps_without_allocating_by_name`] that runs another type than its name
/// fails instead of running one combination twice and another never.
fn guarded<C: Combination>(type_name: &str)
where
    C::System: GuardedSystem,
{
    let running = type_name_of::<C>();
    assert_eq!(running, type_name, "the arm for `{type_name}` runs `{running}`");
    let courant = <C::System as GuardedSystem>::COURANT;
    assert!(courant <= C::COURANT_MAX, "`{type_name}`: the run's ν = {courant} keeps its limit");
    steps_without_allocating::<C>();
}

/// Runs [`steps_without_allocating`] on the combination whose type `type_name` names, through
/// one `match` arm per entry of `solver::problem::COMBINATIONS`, each through [`guarded`], those of
/// the Euler equations in [`euler_steps_without_allocating_by_name`] and those of the shallow water
/// equations in [`shallow_water_steps_without_allocating_by_name`]. It fails a name that the list
/// does not hold exactly once, since an entry listed twice could stand in for a combination the
/// list misses, a name that no arm has, and an arm that runs another type than its name.
fn steps_without_allocating_by_name(type_name: &str) {
    let listed = COMBINATIONS.iter().filter(|other| **other == type_name).count();
    assert_eq!(listed, 1, "`solver::problem::COMBINATIONS` lists `{type_name}` {listed} times");
    match type_name {
        "AdvectionDonorCellLlf" => guarded::<AdvectionDonorCellLlf>(type_name),
        "AdvectionDonorCellHlle" => guarded::<AdvectionDonorCellHlle>(type_name),
        "AdvectionPlmMinmodLlfSspRk2" => guarded::<AdvectionPlmMinmodLlfSspRk2>(type_name),
        "AdvectionPlmMinmodLlfSspRk3" => guarded::<AdvectionPlmMinmodLlfSspRk3>(type_name),
        "AdvectionPlmMinmodHlleSspRk2" => guarded::<AdvectionPlmMinmodHlleSspRk2>(type_name),
        "AdvectionPlmMinmodHlleSspRk3" => guarded::<AdvectionPlmMinmodHlleSspRk3>(type_name),
        "AdvectionPlmVanLeerLlfSspRk2" => guarded::<AdvectionPlmVanLeerLlfSspRk2>(type_name),
        "AdvectionPlmVanLeerLlfSspRk3" => guarded::<AdvectionPlmVanLeerLlfSspRk3>(type_name),
        "AdvectionPlmVanLeerHlleSspRk2" => guarded::<AdvectionPlmVanLeerHlleSspRk2>(type_name),
        "AdvectionPlmVanLeerHlleSspRk3" => guarded::<AdvectionPlmVanLeerHlleSspRk3>(type_name),
        "AdvectionPlmMcLlfSspRk2" => guarded::<AdvectionPlmMcLlfSspRk2>(type_name),
        "AdvectionPlmMcLlfSspRk3" => guarded::<AdvectionPlmMcLlfSspRk3>(type_name),
        "AdvectionPlmMcHlleSspRk2" => guarded::<AdvectionPlmMcHlleSspRk2>(type_name),
        "AdvectionPlmMcHlleSspRk3" => guarded::<AdvectionPlmMcHlleSspRk3>(type_name),
        "BurgersDonorCellLlf" => guarded::<BurgersDonorCellLlf>(type_name),
        "BurgersDonorCellHlle" => guarded::<BurgersDonorCellHlle>(type_name),
        "BurgersDonorCellExact" => guarded::<BurgersDonorCellExact>(type_name),
        "BurgersPlmMinmodLlfSspRk2" => guarded::<BurgersPlmMinmodLlfSspRk2>(type_name),
        "BurgersPlmMinmodLlfSspRk3" => guarded::<BurgersPlmMinmodLlfSspRk3>(type_name),
        "BurgersPlmMinmodHlleSspRk2" => guarded::<BurgersPlmMinmodHlleSspRk2>(type_name),
        "BurgersPlmMinmodHlleSspRk3" => guarded::<BurgersPlmMinmodHlleSspRk3>(type_name),
        "BurgersPlmMinmodExactSspRk2" => guarded::<BurgersPlmMinmodExactSspRk2>(type_name),
        "BurgersPlmMinmodExactSspRk3" => guarded::<BurgersPlmMinmodExactSspRk3>(type_name),
        "BurgersPlmVanLeerLlfSspRk2" => guarded::<BurgersPlmVanLeerLlfSspRk2>(type_name),
        "BurgersPlmVanLeerLlfSspRk3" => guarded::<BurgersPlmVanLeerLlfSspRk3>(type_name),
        "BurgersPlmVanLeerHlleSspRk2" => guarded::<BurgersPlmVanLeerHlleSspRk2>(type_name),
        "BurgersPlmVanLeerHlleSspRk3" => guarded::<BurgersPlmVanLeerHlleSspRk3>(type_name),
        "BurgersPlmVanLeerExactSspRk2" => guarded::<BurgersPlmVanLeerExactSspRk2>(type_name),
        "BurgersPlmVanLeerExactSspRk3" => guarded::<BurgersPlmVanLeerExactSspRk3>(type_name),
        "BurgersPlmMcLlfSspRk2" => guarded::<BurgersPlmMcLlfSspRk2>(type_name),
        "BurgersPlmMcLlfSspRk3" => guarded::<BurgersPlmMcLlfSspRk3>(type_name),
        "BurgersPlmMcHlleSspRk2" => guarded::<BurgersPlmMcHlleSspRk2>(type_name),
        "BurgersPlmMcHlleSspRk3" => guarded::<BurgersPlmMcHlleSspRk3>(type_name),
        "BurgersPlmMcExactSspRk2" => guarded::<BurgersPlmMcExactSspRk2>(type_name),
        "BurgersPlmMcExactSspRk3" => guarded::<BurgersPlmMcExactSspRk3>(type_name),
        euler if euler.starts_with("Euler") => euler_steps_without_allocating_by_name(euler),
        shallow if shallow.starts_with("ShallowWater") => {
            shallow_water_steps_without_allocating_by_name(shallow);
        }
        unmatched => panic!(
            "no arm of the `match` of `steps_without_allocating_by_name` runs `{unmatched}`: add \
             one that calls `guarded::<{unmatched}>` (ADR-0003)"
        ),
    }
}

/// Runs [`steps_without_allocating`] on the combination of the Euler equations whose type
/// `type_name` names, for [`steps_without_allocating_by_name`], through one `match` arm per
/// combination.
fn euler_steps_without_allocating_by_name(type_name: &str) {
    assert!(type_name.starts_with("Euler"), "`{type_name}` is of the Euler equations");
    match type_name {
        "EulerDonorCellLlf" => guarded::<EulerDonorCellLlf>(type_name),
        "EulerDonorCellHlle" => guarded::<EulerDonorCellHlle>(type_name),
        "EulerDonorCellHllc" => guarded::<EulerDonorCellHllc>(type_name),
        "EulerPlmMinmodLlfSspRk2" => guarded::<EulerPlmMinmodLlfSspRk2>(type_name),
        "EulerPlmMinmodLlfSspRk3" => guarded::<EulerPlmMinmodLlfSspRk3>(type_name),
        "EulerPlmMinmodHlleSspRk2" => guarded::<EulerPlmMinmodHlleSspRk2>(type_name),
        "EulerPlmMinmodHlleSspRk3" => guarded::<EulerPlmMinmodHlleSspRk3>(type_name),
        "EulerPlmMinmodHllcSspRk2" => guarded::<EulerPlmMinmodHllcSspRk2>(type_name),
        "EulerPlmMinmodHllcSspRk3" => guarded::<EulerPlmMinmodHllcSspRk3>(type_name),
        "EulerPlmVanLeerLlfSspRk2" => guarded::<EulerPlmVanLeerLlfSspRk2>(type_name),
        "EulerPlmVanLeerLlfSspRk3" => guarded::<EulerPlmVanLeerLlfSspRk3>(type_name),
        "EulerPlmVanLeerHlleSspRk2" => guarded::<EulerPlmVanLeerHlleSspRk2>(type_name),
        "EulerPlmVanLeerHlleSspRk3" => guarded::<EulerPlmVanLeerHlleSspRk3>(type_name),
        "EulerPlmVanLeerHllcSspRk2" => guarded::<EulerPlmVanLeerHllcSspRk2>(type_name),
        "EulerPlmVanLeerHllcSspRk3" => guarded::<EulerPlmVanLeerHllcSspRk3>(type_name),
        "EulerPlmMcLlfSspRk2" => guarded::<EulerPlmMcLlfSspRk2>(type_name),
        "EulerPlmMcLlfSspRk3" => guarded::<EulerPlmMcLlfSspRk3>(type_name),
        "EulerPlmMcHlleSspRk2" => guarded::<EulerPlmMcHlleSspRk2>(type_name),
        "EulerPlmMcHlleSspRk3" => guarded::<EulerPlmMcHlleSspRk3>(type_name),
        "EulerPlmMcHllcSspRk2" => guarded::<EulerPlmMcHllcSspRk2>(type_name),
        "EulerPlmMcHllcSspRk3" => guarded::<EulerPlmMcHllcSspRk3>(type_name),
        unmatched => panic!(
            "no arm of the `match` of `euler_steps_without_allocating_by_name` runs \
             `{unmatched}`: add one that calls `guarded::<{unmatched}>` (ADR-0003)"
        ),
    }
}

/// Runs [`steps_without_allocating`] on the combination of the shallow water equations whose type
/// `type_name` names, for [`steps_without_allocating_by_name`], through one `match` arm per
/// combination.
fn shallow_water_steps_without_allocating_by_name(type_name: &str) {
    assert!(type_name.starts_with("ShallowWater"), "`{type_name}` is of shallow water");
    match type_name {
        "ShallowWaterDonorCellLlf" => guarded::<ShallowWaterDonorCellLlf>(type_name),
        "ShallowWaterDonorCellHlle" => guarded::<ShallowWaterDonorCellHlle>(type_name),
        "ShallowWaterPlmMinmodLlfSspRk2" => guarded::<ShallowWaterPlmMinmodLlfSspRk2>(type_name),
        "ShallowWaterPlmMinmodLlfSspRk3" => guarded::<ShallowWaterPlmMinmodLlfSspRk3>(type_name),
        "ShallowWaterPlmMinmodHlleSspRk2" => guarded::<ShallowWaterPlmMinmodHlleSspRk2>(type_name),
        "ShallowWaterPlmMinmodHlleSspRk3" => guarded::<ShallowWaterPlmMinmodHlleSspRk3>(type_name),
        "ShallowWaterPlmVanLeerLlfSspRk2" => guarded::<ShallowWaterPlmVanLeerLlfSspRk2>(type_name),
        "ShallowWaterPlmVanLeerLlfSspRk3" => guarded::<ShallowWaterPlmVanLeerLlfSspRk3>(type_name),
        "ShallowWaterPlmVanLeerHlleSspRk2" => {
            guarded::<ShallowWaterPlmVanLeerHlleSspRk2>(type_name);
        }
        "ShallowWaterPlmVanLeerHlleSspRk3" => {
            guarded::<ShallowWaterPlmVanLeerHlleSspRk3>(type_name);
        }
        "ShallowWaterPlmMcLlfSspRk2" => guarded::<ShallowWaterPlmMcLlfSspRk2>(type_name),
        "ShallowWaterPlmMcLlfSspRk3" => guarded::<ShallowWaterPlmMcLlfSspRk3>(type_name),
        "ShallowWaterPlmMcHlleSspRk2" => guarded::<ShallowWaterPlmMcHlleSspRk2>(type_name),
        "ShallowWaterPlmMcHlleSspRk3" => guarded::<ShallowWaterPlmMcHlleSspRk3>(type_name),
        unmatched => panic!(
            "no arm of the `match` of `shallow_water_steps_without_allocating_by_name` runs \
             `{unmatched}`: add one that calls `guarded::<{unmatched}>` (ADR-0003)"
        ),
    }
}

// Goal: every combination that `solver::problem::COMBINATIONS` lists, M0's to M3's, runs
// its time loop without allocating, along every axis of its system, once `Solver::init` has
// allocated everything (ADR-0003), so that PLM's wider ghost zone and the multi-stage integrators'
// registers all come from init. Method: for each entry, in the list's order, run the step
// profile of `time_loop_does_not_allocate` within every combination's Courant limit, at
// ν = 0.45 for advection, the Euler and the shallow water equations and 0.3 for Burgers' equation,
// about 18 steps or more inside `assert_no_allocations`; a new entry with no arm fails, and so do
// an entry listed twice, which could stand in for a combination the list misses, and an arm that
// runs another type than its name.
#[test]
fn every_combination_steps_without_allocating() {
    assert!(!COMBINATIONS.is_empty(), "the solver lists its combinations");
    for type_name in COMBINATIONS {
        steps_without_allocating_by_name(type_name);
    }
}

/// The type names of the twenty-one combinations that M1 adds for Burgers' equation (the M1
/// plan, decision 1): [`type_names`] with LLF, HLLE and the exact Riemann solver.
fn burgers_type_names() -> Vec<String> {
    type_names("Burgers", &["Llf", "Hlle", "Exact"])
}

/// The type names of the seven combinations of `system` with each of `solvers`, built from
/// their components: donor cell under forward Euler, and PLM with each limiter under SSP-RK2 or
/// SSP-RK3.
fn type_names(system: &str, solvers: &[&str]) -> Vec<String> {
    let mut names: Vec<String> =
        solvers.iter().map(|solver| format!("{system}DonorCell{solver}")).collect();
    for limiter in ["Minmod", "VanLeer", "Mc"] {
        for solver in solvers {
            for integrator in ["SspRk2", "SspRk3"] {
                names.push(format!("{system}Plm{limiter}{solver}{integrator}"));
            }
        }
    }
    assert_eq!(names.len(), 7 * solvers.len(), "one donor-cell and six PLM combinations each");
    for (position, name) in names.iter().enumerate() {
        assert!(!names.iter().take(position).any(|earlier| earlier == name), "{name} is once");
    }
    names
}

// Goal: every combination that M1 adds for Burgers' equation runs its time loop without
// allocating, along x, y and z, once `Solver::init` has allocated everything (ADR-0003), and
// none is missing from `solver::problem::COMBINATIONS`. The guarded run computes Burgers' time
// step from max |ū| in every step, which here starts at 1 and stays close to it. Method: build
// the twenty-one type names from the plan's components, apart from COMBINATIONS, find each once
// there, and run each by name: a step of 1 and 0, a shock and a rarefaction, at ν = 0.3, below
// LLF's limit of ⅓, the least of them, about 27 steps inside `assert_no_allocations`.
#[test]
fn every_burgers_combination_steps_without_allocating() {
    let names = burgers_type_names();
    for name in &names {
        assert!(COMBINATIONS.contains(&name.as_str()), "M1's `{name}` is an entry of COMBINATIONS");
        steps_without_allocating_by_name(name);
    }
    let listed = COMBINATIONS.iter().filter(|entry| entry.starts_with("Burgers")).count();
    assert_eq!(listed, names.len(), "COMBINATIONS lists M1's Burgers combinations and no other");
}

// Goal: every combination that M2 adds for the Euler equations runs its time loop without
// allocating, along x, y and z, with periodic and with outflow boundaries, once `Solver::init` has
// allocated everything (ADR-0003), and none is missing from `solver::problem::COMBINATIONS`: the
// pools and the scratch rows are sized for five variables at init. Method: build the twenty-one
// type names from the plan's components, apart from COMBINATIONS, find each there, and run each by
// name: Sod's states, whose waves the runs follow for a quarter of a time unit, at ν = 0.45, below
// PLM's limit of ½, the least of them, inside `assert_no_allocations`.
#[test]
fn every_euler_combination_steps_without_allocating() {
    let names = type_names("Euler", &["Llf", "Hlle", "Hllc"]);
    for name in &names {
        assert!(COMBINATIONS.contains(&name.as_str()), "M2's `{name}` is an entry of COMBINATIONS");
        steps_without_allocating_by_name(name);
    }
    let listed = COMBINATIONS.iter().filter(|entry| entry.starts_with("Euler")).count();
    assert_eq!(listed, names.len(), "COMBINATIONS lists M2's Euler combinations and no other");
}

// Goal: every combination that M3 adds for the shallow water equations runs its time loop without
// allocating, along x and y, with periodic and with outflow boundaries, once `Solver::init` has
// allocated everything (ADR-0003), the pool of the sources included, and none is missing from
// `solver::problem::COMBINATIONS`. Method: build the fourteen type names from the plan's
// components, apart from COMBINATIONS, find each there, and run each by name: a dam break over a
// step of the bed, at ν = 0.45, below PLM's limit of ½, the least of them, inside
// `assert_no_allocations`.
#[test]
fn every_shallow_water_combination_steps_without_allocating() {
    let names = type_names("ShallowWater", &["Llf", "Hlle"]);
    assert_eq!(names.len(), 14, "two donor-cell combinations and twelve PLM combinations");
    for name in &names {
        assert!(COMBINATIONS.contains(&name.as_str()), "M3's `{name}` is an entry of COMBINATIONS");
        steps_without_allocating_by_name(name);
    }
    let listed = COMBINATIONS.iter().filter(|entry| entry.starts_with("ShallowWater")).count();
    assert_eq!(listed, names.len(), "COMBINATIONS lists M3's combinations and no other");
}

/// The states of [`StepProfile`]'s two halves in a box of several active axes: the lower half's in
/// the cells that lie in the lower half of every active axis, and the upper's in the others, so
/// that the state varies along each.
#[derive(Debug)]
struct Corner<C> {
    /// The combination it runs with.
    combination: PhantomData<C>,
}

/// A system whose constant a run in a box sets itself, without a key.
trait Constant: GuardedSystem {
    /// The system's parameters.
    fn parameters() -> Self::Parameters;
}

impl Constant for Euler {
    fn parameters() -> EulerParameters {
        assert!(EulerParameters::accepts(GAMMA), "the system takes γ = {GAMMA}");
        EulerParameters::new(GAMMA)
    }
}

impl Constant for ShallowWater {
    fn parameters() -> ShallowWaterParameters {
        assert!(ShallowWaterParameters::accepts(GRAVITY), "the system takes g = {GRAVITY}");
        ShallowWaterParameters::new(GRAVITY)
    }
}

impl<C: Combination<System: Constant>> Problem for Corner<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "corner";
    const SCHEMA: &'static [Key] = &SOLVER_KEYS;

    fn parameters(&self, _config: &Config) -> Result<(ParametersOf<C>, ()), InitError> {
        Ok((<C::System as Constant>::parameters(), ()))
    }

    fn initial_conditions(
        &self,
        parameters: &ParametersOf<C>,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let layout = block.layout();
        assert_eq!(layout.variables(), C::System::COUNT, "the block holds the variables");
        let extents = layout.shape().extents();
        let is_lower = |extent: AxisExtent, cell: CellIndex| {
            extent.interior.value() == 1 || 2 * offset_of(extent, cell) < extent.interior.value()
        };
        let columns = interior(extents.along_z).flat_map(|along_z| {
            interior(extents.along_y).map(move |along_y| RowPosition { along_y, along_z })
        });
        let cells = columns
            .flat_map(|position| interior(extents.row).map(move |along_x| (position, along_x)));
        let rows = block.state_mut();
        let mut lower = 0_u32;
        for (position, cell) in cells {
            let is_corner = is_lower(extents.row, cell)
                && is_lower(extents.along_y, position.along_y)
                && is_lower(extents.along_z, position.along_z);
            let half = if is_corner { Half::Lower } else { Half::Upper };
            let average = <C::System as GuardedSystem>::initial(half, parameters);
            C::System::conserved_store(average, |variable, value| {
                let mut row = CellSliceMut::new(rows.row_mut(variable, position));
                row[cell] = value;
            });
            lower += u32::from(is_corner);
        }
        assert!(lower > 0, "the corner has cells");
    }
}

/// Advances a solver of the combination `C` on a block of `cells` along x, y and z, with each
/// boundary that `C` allows, through at least [`STEPS_MIN`] steps inside `assert_no_allocations`.
fn box_steps_without_allocating<C: Combination<System: Constant>>(cells: [u32; 3]) {
    let [cells_x, cells_y, cells_z] = cells;
    let active = cells.iter().filter(|along| **along > 1).count();
    assert!(active > 1, "the block has several active axes: {cells:?}");
    for boundary in C::BOUNDARIES {
        // ν = 0.15 is below ½ / 3, PLM's limit on three axes.
        let text = format!(
            "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
             boundary = {:?}\n\n[time]\ncourant = 0.15\nend = 1.0\n\n\
             [memory]\nbudget_bytes = 4194304\n\n[run]\ndirectory = \".\"\n",
            boundary.name(),
        );
        let input = Input { file: "no_alloc_after_init.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SOLVER_KEYS).expect("the test configuration parses");
        let problem = Corner::<C> { combination: PhantomData };
        let mut solver = Solver::init(&config, problem).expect("the test run initialises");
        assert_no_allocations(|| solver.advance_to(ADVANCE_TO)).expect("the run advances");
        let steps = solver.steps().value();
        assert!(steps >= STEPS_MIN, "{cells:?}: the run takes {steps} < {STEPS_MIN} steps");
        assert_eq!(solver.time().to_bits(), ADVANCE_TO.to_bits(), "the run reaches its time");
    }
}

// Goal: the time loop allocates nothing on a block of two or three active axes either, where it
// walks a pool of fluxes for each axis, and for the shallow water equations one of sources
// (ADR-0003). Method: donor cell and the PLM combination of the most stages of each system, on
// every pair of its axes, and Euler on all three, with periodic and with outflow boundaries. The
// tests above step every other combination along one axis; the phases take the axes the same way
// for each.
#[test]
fn steps_on_several_axes_do_not_allocate() {
    for cells in [[16, 12, 1], [16, 1, 12], [1, 16, 12], [16, 12, 8]] {
        box_steps_without_allocating::<EulerDonorCellHllc>(cells);
        box_steps_without_allocating::<EulerPlmMcHllcSspRk3>(cells);
    }
    box_steps_without_allocating::<ShallowWaterDonorCellHlle>([16, 12, 1]);
    box_steps_without_allocating::<ShallowWaterPlmMcHlleSspRk3>([16, 12, 1]);
}
