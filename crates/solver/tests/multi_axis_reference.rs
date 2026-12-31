//! The solver's combinations with several active axes against their reference suite (ADR-0007,
//! ADR-0042; the M4 plan, Several axes), and what init refuses of such a run: a second active axis
//! for the scalar laws, and a Courant number above the limit for the number of axes.
//!
//! [`Adapter`] runs a combination of the solver as a `reference::multi_axis::BoxScheme`: each run
//! of a check is a [`Solver`] of its own, set up from the check's problem through the
//! configuration, the constant of its system and its boundary included, as a user's run would be,
//! and driven one `Solver::step` at a time, so that the checks read its averages before each step.
//! Each combination runs under its row in `reference::combinations`, found by the names of the
//! types it runs ([`name_of`]), so a combination cannot run under another's row. The checks and
//! their Courant numbers follow from that row, and this file declares neither.
//!
//! [`every_euler_combination_passes_the_checks_of_its_row`] and
//! [`every_shallow_water_combination_passes_the_checks_of_its_row`] run every entry of
//! `solver::problem::COMBINATIONS` of their system: an entry with no arm in [`run_by_name`] fails.
//! The same combinations with one active axis are the matter of `euler_reference.rs` and
//! `shallow_water_reference.rs`, which run the scalar laws' too, with `advection_reference.rs` and
//! `burgers_reference.rs`.
//!
//! It misses: a run on more than one block, and the oblique wave in 3D, so no solution that varies
//! along three axes is compared with an exact one here.

use core::any;
use core::marker::PhantomData;
use std::{panic, thread};

use base::index::{CellCount, CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use kernels::burgers::{Burgers, BurgersParameters};
use kernels::coordinates::Cartesian;
use kernels::euler::hllc::Hllc;
use kernels::euler::{Euler, EulerParameters};
use kernels::limiter::{Minmod, MonotonizedCentral, VanLeer};
use kernels::reconstruct::{DonorCell, Plm};
use kernels::riemann::{Hlle, LocalLaxFriedrichs};
use kernels::shallow_water::hydrostatic::Hydrostatic;
use kernels::shallow_water::{ShallowWater, ShallowWaterParameters};
use kernels::system::Direction;
use mesh::block::BlockMut;
use reference::combinations::{self, Combination as CombinationName, Row, TABLE};
use reference::contract::{self, Axis};
use reference::multi_axis::exact::{check_euler_vortex, check_shallow_water_vortex, vortex_checks};
use reference::multi_axis::{
    self, BoxFailure, BoxProblem, BoxScheme, BoxSystem, check_euler, check_shallow_water,
};
use reference::{euler, shallow_water};
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{
    AdvectionDonorCellLlf, Boundary, BurgersDonorCellLlf, COMBINATIONS, Combination,
    EulerDonorCellHllc, EulerDonorCellHlle, EulerDonorCellLlf, EulerPlmMcHllcSspRk2,
    EulerPlmMcHllcSspRk3, EulerPlmMcHlleSspRk2, EulerPlmMcHlleSspRk3, EulerPlmMcLlfSspRk2,
    EulerPlmMcLlfSspRk3, EulerPlmMinmodHllcSspRk2, EulerPlmMinmodHllcSspRk3,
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
    InitError, InitReason, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z,
    KEY_COURANT, KEY_END, KEY_RUN_DIRECTORY, SOLVER_KEYS, Solver,
};

/// The name of a component of a combination, as the table of combinations spells it.
trait Named {
    /// The component's name in `reference::combinations::Combination`.
    const NAME: &'static str;
}

impl Named for Euler {
    const NAME: &'static str = "Euler";
}

impl Named for ShallowWater {
    const NAME: &'static str = "Shallow";
}

impl Named for DonorCell {
    const NAME: &'static str = "donor cell";
}

impl Named for Plm<Minmod> {
    const NAME: &'static str = "PLM minmod";
}

impl Named for Plm<VanLeer> {
    const NAME: &'static str = "PLM van Leer";
}

impl Named for Plm<MonotonizedCentral> {
    const NAME: &'static str = "PLM MC";
}

impl Named for LocalLaxFriedrichs {
    const NAME: &'static str = "LLF";
}

impl Named for Hlle {
    const NAME: &'static str = "HLLE";
}

impl Named for Hllc {
    const NAME: &'static str = "HLLC";
}

impl Named for Hydrostatic<LocalLaxFriedrichs> {
    const NAME: &'static str = "hydrostatic LLF";
}

impl Named for Hydrostatic<Hlle> {
    const NAME: &'static str = "hydrostatic HLLE";
}

impl Named for Cartesian {
    const NAME: &'static str = "Cartesian";
}

/// The boundaries of every row of this file, each of which every combination here allows
/// (`solver::problem::Combination::BOUNDARIES`). A run has the one that its check asks for.
const BOUNDARIES: &str = "periodic and outflow";

/// The name of the combination `C` in the table of combinations, from the types it runs.
fn name_of<C>() -> CombinationName<'static>
where
    C: Combination<System: Named, Reconstruction: Named, Riemann: Named, Coordinates: Named>,
{
    let name = CombinationName {
        system: <C::System as Named>::NAME,
        reconstruction: <C::Reconstruction as Named>::NAME,
        riemann_solver: <C::Riemann as Named>::NAME,
        integrator: C::INTEGRATOR.name(),
        coordinates: <C::Coordinates as Named>::NAME,
        boundaries: BOUNDARIES,
    };
    assert!(!name.integrator.is_empty(), "the integrator has a name");
    assert!(!name.reconstruction.is_empty(), "the reconstruction has a name");
    name
}

/// The one row of `name` in `reference::combinations::TABLE`, which fails with the lookup's `ERROR`
/// line if `name` has no row.
fn row_of(name: &CombinationName<'_>) -> &'static Row {
    if let Err(missing) = combinations::lookup(name) {
        panic!("{missing}");
    }
    let mut rows = TABLE.iter().filter(|row| row.combination == *name);
    let row = rows.next().expect("a combination that the lookup finds has a row");
    assert!(rows.next().is_none(), "{name} has one row");
    row
}

/// The ratio of specific heats γ.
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

/// The gravity g.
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

/// A system of the solver that the reference runs with several active axes.
trait Boxed: Variables + Named {
    /// The system in the reference's contract, whose variables are the solver's, in their order.
    type Reference: BoxSystem;

    /// Every key of a run's configuration: the solver's and the system's constant.
    const SCHEMA: &'static [Key];

    /// The system's constant in `problem`.
    fn constant(problem: &BoxProblem<Self::Reference>) -> f64;

    /// The section of a run's configuration that sets the system's constant.
    fn section(constant: f64) -> String;

    /// The system's parameters, read from the run's configuration.
    fn parameters_read(config: &Config) -> Self::Parameters;

    /// The failures of the scheme `S` on every check that `row` selects with several active axes:
    /// those of `reference::multi_axis` and those on the moving vortex.
    fn failures<S: BoxScheme<System = Self::Reference>>(row: &Row) -> Vec<BoxFailure>;
}

impl Boxed for Euler {
    type Reference = multi_axis::Euler;

    const SCHEMA: &'static [Key] = &SCHEMA_EULER;

    fn constant(problem: &BoxProblem<multi_axis::Euler>) -> f64 {
        let gamma = problem.gamma();
        assert!(EulerParameters::accepts(gamma), "a check's gas has a γ in (1, 5/3], not {gamma}");
        gamma
    }

    fn section(constant: f64) -> String {
        assert!(EulerParameters::accepts(constant), "a γ lies in (1, 5/3]: {constant}");
        format!("[euler]\ngamma = {constant:?}\n")
    }

    fn parameters_read(config: &Config) -> EulerParameters {
        let gamma = config.float(KEY_GAMMA.name);
        assert!(EulerParameters::accepts(gamma), "a γ lies in (1, 5/3]: {gamma}");
        EulerParameters::new(gamma)
    }

    fn failures<S: BoxScheme<System = multi_axis::Euler>>(row: &Row) -> Vec<BoxFailure> {
        let solvers = [
            (<LocalLaxFriedrichs as Named>::NAME, euler::RiemannSolver::Llf),
            (<Hlle as Named>::NAME, euler::RiemannSolver::Hlle),
            (<Hllc as Named>::NAME, euler::RiemannSolver::Hllc),
        ];
        let solver = solver_named(row.combination.riemann_solver, &solvers);
        let mut failures = Vec::from(check_euler::<S>(row));
        failures.extend(check_euler_vortex::<S>(row, solver));
        assert_eq!(row.properties.system, multi_axis::Euler::SYSTEM, "its own row");
        let checks =
            multi_axis::checks(&row.properties).len() + vortex_checks(&row.properties).len();
        assert!(failures.len() <= checks, "at most one failure per check");
        failures
    }
}

impl Boxed for ShallowWater {
    type Reference = multi_axis::ShallowWater;

    const SCHEMA: &'static [Key] = &SCHEMA_SHALLOW_WATER;

    fn constant(problem: &BoxProblem<multi_axis::ShallowWater>) -> f64 {
        let gravity = problem.gravity();
        let accepted = ShallowWaterParameters::accepts(gravity);
        assert!(accepted, "a check's gravity is positive and finite, not {gravity}");
        gravity
    }

    fn section(constant: f64) -> String {
        let accepted = ShallowWaterParameters::accepts(constant);
        assert!(accepted, "a gravity is positive and finite: {constant}");
        format!("[shallow]\ngravity = {constant:?}\n")
    }

    fn parameters_read(config: &Config) -> ShallowWaterParameters {
        let gravity = config.float(KEY_GRAVITY.name);
        assert!(ShallowWaterParameters::accepts(gravity), "g is positive and finite: {gravity}");
        ShallowWaterParameters::new(gravity)
    }

    fn failures<S: BoxScheme<System = multi_axis::ShallowWater>>(row: &Row) -> Vec<BoxFailure> {
        let solvers = [
            (<Hydrostatic<LocalLaxFriedrichs> as Named>::NAME, shallow_water::RiemannSolver::Llf),
            (<Hydrostatic<Hlle> as Named>::NAME, shallow_water::RiemannSolver::Hlle),
        ];
        let solver = solver_named(row.combination.riemann_solver, &solvers);
        let mut failures = Vec::from(check_shallow_water::<S>(row));
        failures.extend(check_shallow_water_vortex::<S>(row, solver));
        assert_eq!(row.properties.system, multi_axis::ShallowWater::SYSTEM, "its own row");
        let checks =
            multi_axis::checks(&row.properties).len() + vortex_checks(&row.properties).len();
        assert!(failures.len() <= checks, "at most one failure per check");
        failures
    }
}

/// The Riemann solver of `solvers` that the table of combinations names `name`, which picks the
/// error ceilings of a row.
fn solver_named<R: Copy>(name: &str, solvers: &[(&str, R)]) -> R {
    let mut found = solvers.iter().filter(|(named, _)| *named == name);
    let &(_, solver) = found.next().expect("a row's Riemann solver has ceilings of its own");
    assert!(found.next().is_none(), "`{name}` names one Riemann solver");
    solver
}

/// The end time in each run's configuration. The checks end their runs before it, and step toward
/// their end with [`BoxScheme::step_toward`]; init reads this one only to refuse a run that needs
/// too many steps.
const END_TIME: f64 = 1.0;

/// The memory budget of each run: 8 MiB, which holds one block of the finest resolution.
///
/// The finest block, 128 × 128 cells of the vortex with PLM's two ghost cells on each side, is 132²
/// values of 8 bytes for each variable. Init needs 8 of them for the five variables of Euler (3
/// registers, 2 pools of fluxes and 3 scratch arrays) and 10 for the four of the shallow water
/// equations, which have 2 pools of sources too: 5 575 680 bytes for each system. Init refuses a
/// run whose block the budget does not hold, and says how far to raise it.
const BUDGET_BYTES: u32 = 1 << 23;

/// A system whose initial averages in a box come from a test.
#[derive(Debug)]
struct Averages<C> {
    /// The initial averages of each interior cell, one variable after another, each with x
    /// fastest.
    averages: Box<[f64]>,
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System: Boxed>> Problem for Averages<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "averages";
    const SCHEMA: &'static [Key] = <C::System as Boxed>::SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(ParametersOf<C>, ()), InitError> {
        Ok((<C::System as Boxed>::parameters_read(config), ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &ParametersOf<C>,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let layout = block.layout();
        assert_eq!(layout.variables(), C::System::COUNT, "the block holds the system's variables");
        let extents = layout.shape().extents();
        let rows = block.state_mut();
        let mut averages = self.averages.iter();
        for variable in (0..layout.variables().value()).map(VariableIndex::new) {
            for (position, cell) in interior_cells(extents) {
                let mut row = CellSliceMut::new(rows.row_mut(variable, position));
                row[cell] = *averages.next().expect("an initial average per interior cell");
            }
        }
        assert!(averages.next().is_none(), "every initial average is used");
    }
}

/// The interior cells along an axis with `extent`, as positions within the block.
fn interior(extent: AxisExtent) -> impl Iterator<Item = CellIndex> + Clone {
    let start = extent.ghosts.value();
    let span = start..start + extent.interior.value();
    assert!(!span.is_empty(), "an axis has interior cells");
    span.map(CellIndex::new)
}

/// The interior cells of a block with `extents`, each as its row and its position along the row, in
/// memory order: z slowest, then y, then x, which is the order of a [`BoxProblem`]'s averages.
fn interior_cells(extents: Extents) -> impl Iterator<Item = (RowPosition, CellIndex)> {
    let (columns, cells) = (interior(extents.along_y), interior(extents.row));
    assert!(extents.along_z.interior.value() > 0, "a block has interior cells along z");
    interior(extents.along_z)
        .flat_map(move |along_z| {
            columns.clone().map(move |along_y| RowPosition { along_y, along_z })
        })
        .flat_map(move |position| cells.clone().map(move |cell| (position, cell)))
}

/// A combination of the solver, run as a reference `BoxScheme`.
struct Adapter<C: Combination<System: Boxed>> {
    /// The solver of the run.
    solver: Solver<Averages<C>>,
    /// The cell averages after the solver's last step, one variable after another, each with x
    /// fastest.
    averages: Box<[f64]>,
}

impl<C: Combination<System: Boxed>> Adapter<C> {
    /// Copies the interior averages of the solver's one block into [`Adapter::averages`].
    fn averages_read(&mut self) {
        assert_eq!(self.solver.blocks().count(), 1, "the run is one block, read in memory order");
        let (_, block) = self.solver.blocks().next().expect("the run has a block");
        let extents = block.layout().shape().extents();
        let rows = block.state();
        let mut targets = self.averages.iter_mut();
        for variable in (0..block.layout().variables().value()).map(VariableIndex::new) {
            for (position, cell) in interior_cells(extents) {
                let row = CellSlice::new(rows.row(variable, position));
                *targets.next().expect("a place per cell and variable") = row[cell];
            }
        }
        assert!(targets.next().is_none(), "every cell of every variable is read");
    }
}

/// The interior cells of a block with `extents` along `axis`.
fn cells_along(extents: Extents, axis: Axis) -> CellCount {
    let extent = match axis {
        Axis::AlongX => extents.row,
        Axis::AlongY => extents.along_y,
        Axis::AlongZ => extents.along_z,
    };
    assert!(extent.interior.value() > 0, "a block has interior cells along {axis}");
    extent.interior
}

/// The solver's name of `axis`.
fn direction_of(axis: Axis) -> Direction {
    match axis {
        Axis::AlongX => Direction::AlongX,
        Axis::AlongY => Direction::AlongY,
        Axis::AlongZ => Direction::AlongZ,
    }
}

/// What a run's configuration says.
#[derive(Clone, Copy, Debug)]
struct Setup {
    /// The cells along x, y and z.
    cells: [u32; 3],
    /// The Courant number ν.
    courant: f64,
    /// The constant of the system: γ for Euler and g for shallow water.
    constant: f64,
    /// The boundary at both ends of every axis.
    boundary: Boundary,
}

impl Setup {
    /// The configuration's text, with `section` as the system's own.
    fn text(&self, section: &str) -> String {
        let Self { cells, courant, boundary, .. } = self;
        assert!(cells.iter().any(|along| *along > 1), "a run has an active axis: {cells:?}");
        assert!(*courant > 0.0, "a run steps forward: ν = {courant}");
        let [cells_x, cells_y, cells_z] = cells;
        format!(
            "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
             boundary = {:?}\n\n\
             [time]\ncourant = {courant:?}\nend = {END_TIME:?}\n\n\
             [memory]\nbudget_bytes = {BUDGET_BYTES}\n\n[run]\ndirectory = \".\"\n\n{section}",
            boundary.name(),
        )
    }

    /// Initialises a solver of the combination `C` with the initial `averages`.
    fn init<C>(&self, averages: Box<[f64]>) -> Result<Solver<Averages<C>>, InitError>
    where
        C: Combination<System: Boxed>,
    {
        assert!(C::BOUNDARIES.contains(&self.boundary), "{:?} is allowed", self.boundary);
        assert!(!averages.is_empty(), "a run has cells");
        let text = self.text(&<C::System as Boxed>::section(self.constant));
        let input = Input { file: "multi_axis_reference.toml", text: &text, overrides: &[] };
        let schema = <C::System as Boxed>::SCHEMA;
        let config = Config::parse(input, schema).expect("the run's configuration parses");
        let read = config.float(KEY_COURANT.name);
        assert_eq!(read.to_bits(), self.courant.to_bits(), "ν reads back as it was written");
        Solver::init(&config, Averages { averages, combination: PhantomData })
    }
}

impl<C: Combination<System: Boxed>> BoxScheme for Adapter<C> {
    type System = <C::System as Boxed>::Reference;

    fn new(problem: &BoxProblem<Self::System>) -> Self {
        let variables = <Self::System as BoxSystem>::VARIABLES;
        let initial: Box<[f64]> =
            variables.iter().flat_map(|variable| problem.averages(*variable)).copied().collect();
        let setup = Setup {
            cells: Axis::ALL.map(|axis| problem.cells_along(axis).value()),
            courant: problem.courant(),
            constant: <C::System as Boxed>::constant(problem),
            boundary: match problem.boundary() {
                contract::Boundary::Periodic => Boundary::Periodic,
                contract::Boundary::Outflow => Boundary::Outflow,
            },
        };
        let solver = setup.init::<C>(initial.clone()).expect("the run initialises");
        let mut adapter = Self { solver, averages: vec![f64::NAN; initial.len()].into() };
        adapter.averages_read();
        let mut pairs = adapter.averages.iter().zip(&initial);
        let is_same = pairs.all(|(own, set)| own.to_bits() == set.to_bits());
        assert!(is_same, "init sets the initial averages of every variable");
        for axis in Axis::ALL {
            let (cells, asked) = (adapter.cells_along(axis), problem.cells_along(axis));
            assert_eq!(cells, asked, "the block has the problem's cells along {axis}");
        }
        adapter
    }

    fn step_toward(&mut self, time: f64) {
        let (steps, start) = (self.solver.steps().value(), self.solver.time());
        let time_step = self.solver.step(time).expect("the run steps");
        self.averages_read();
        assert!(time_step > 0.0, "a step toward {time} from {start} moves the time forward");
        let reached = self.solver.time();
        assert!(reached <= time, "a step toward {time} from {start} ends at {reached}, not past");
        assert_eq!(self.solver.steps().value(), steps + 1, "a step toward {time} is one step");
    }

    fn cell_averages(&self, variable: <Self::System as BoxSystem>::Variable) -> &[f64] {
        let variables = <Self::System as BoxSystem>::VARIABLES;
        assert!(self.averages.len().is_multiple_of(variables.len()), "each has every cell");
        let rows = self.averages.chunks_exact(self.averages.len().div_euclid(variables.len()));
        let mut found = variables.iter().zip(rows).filter(|(own, _)| **own == variable);
        let (_, row) = found.next().expect("every variable has a row");
        assert!(found.next().is_none(), "the {variable} has one row");
        row
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        let mut blocks = self.solver.blocks();
        let (_, block) = blocks.next().expect("the run has a block");
        assert!(blocks.next().is_none(), "the run is one block");
        cells_along(block.layout().shape().extents(), axis)
    }

    fn steps(&self) -> u32 {
        self.solver.steps().value()
    }

    fn time(&self) -> f64 {
        self.solver.time()
    }

    fn wave_speed_max(&self, axis: Axis) -> f64 {
        let speed = self.solver.signal_speed_max_along(direction_of(axis));
        assert!(speed > 0.0, "signals move along the active axis {axis}: {speed}");
        speed
    }
}

/// Runs every check with several active axes that the combination `C`'s row declares on it, after
/// checking that `C` declares the row's Courant limit, and fails with one `ERROR` line per failed
/// check.
fn holds_on_its_row<C>()
where
    C: Combination<System: Boxed, Reconstruction: Named, Riemann: Named, Coordinates: Named>,
{
    let name = name_of::<C>();
    let row = row_of(&name);
    assert_eq!(
        C::COURANT_MAX.to_bits(),
        row.courant_limit.to_bits(),
        "{name} declares COURANT_MAX = {}, but its row's limit is {}",
        C::COURANT_MAX,
        row.courant_limit,
    );
    let failures = <C::System as Boxed>::failures::<Adapter<C>>(row);
    for failure in &failures {
        eprintln!("{name}: {failure}");
    }
    assert!(failures.is_empty(), "{name}: {} reference checks failed", failures.len());
}

/// Fails unless init takes the Courant number of the combination `C`'s row for each number of
/// active axes that its system has above one, and refuses the next double above it with a message
/// that names the key, the limit and the axes.
fn courant_limits_hold<C>()
where
    C: Combination<System: Boxed, Reconstruction: Named, Riemann: Named, Coordinates: Named>,
{
    let name = name_of::<C>();
    let row = row_of(&name);
    let boxes = [
        ([4, 6, 1], "mesh.cells_x and mesh.cells_y"),
        ([4, 1, 6], "mesh.cells_x and mesh.cells_z"),
        ([1, 4, 6], "mesh.cells_y and mesh.cells_z"),
        ([4, 6, 8], "mesh.cells_x, mesh.cells_y and mesh.cells_z"),
    ];
    let mut held = 0_u32;
    for (cells, keys) in boxes {
        let [_, _, upper] = cells;
        if C::System::ACTIVE_AXES_MAX == 2 && upper > 1 {
            continue;
        }
        let axes = cells.iter().map(|along| u32::from(*along > 1)).sum();
        let limit = row.courant_limit_for(axes);
        assert!(limit < row.courant_limit, "{name}: {axes} axes share the row's limit");
        let setup = Setup { cells, courant: limit, constant: 1.5, boundary: Boundary::Periodic };
        let accepted = setup.init::<C>(at_rest::<C>(cells));
        assert!(accepted.is_ok(), "{name}, {cells:?}: ν = {limit}: {:?}", accepted.err());
        let above = limit.next_up();
        let refused = Setup { courant: above, ..setup }.init::<C>(at_rest::<C>(cells));
        let error = refused.expect_err("a Courant number above the limit is refused");
        assert_eq!(error.reason, InitReason::Configuration, "{name}: {}", error.message);
        let start = format!("time.courant = {above} is above {limit}, ");
        assert!(error.message.starts_with(&start), "{name}: {}", error.message);
        let end = format!(
            "{}, divided by the {axes} axes that {keys} make active; set time.courant to at most \
             {limit}",
            row.courant_limit,
        );
        assert!(error.message.ends_with(&end), "{name}: {}", error.message);
        held += 1;
    }
    let most = C::System::ACTIVE_AXES_MAX;
    assert_eq!(held, if most == 2 { 1 } else { 4 }, "{name}: every box of up to {most} axes");
}

/// The averages in a box of `cells` of a gas or of water at rest: 1 for the density or depth, 0 for
/// each momentum, and 1 for the energy or the bed, the last variable.
fn at_rest<C: Combination<System: Boxed>>(cells: [u32; 3]) -> Box<[f64]> {
    let [cells_x, cells_y, cells_z] = cells;
    let count = CellCount::new(cells_x * cells_y * cells_z).to_usize();
    let last = C::System::COUNT.value() - 1;
    assert!(count > 1, "the box has cells");
    assert!(last >= 3, "a system with a momentum along each axis has at least four variables");
    let value = |variable: u32| if variable == 0 || variable == last { 1.0 } else { 0.0 };
    (0..=last).flat_map(|variable| vec![value(variable); count]).collect()
}

/// What [`run`] does with a combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    /// [`holds_on_its_row`].
    Checks,
    /// [`courant_limits_hold`].
    CourantLimits,
}

/// Runs `task` on the combination `C`, which must be the type that `type_name` names, so that an
/// arm of [`run_by_name`] that runs another type than its name fails.
fn run<C>(type_name: &str, task: Task)
where
    C: Combination<System: Boxed, Reconstruction: Named, Riemann: Named, Coordinates: Named>,
{
    let path = any::type_name::<C>();
    assert!(!path.contains('<'), "a combination has no type parameters: {path}");
    let running = path.rsplit("::").next().expect("a type's path has a last segment");
    assert_eq!(running, type_name, "the arm for `{type_name}` runs `{running}`");
    match task {
        Task::Checks => holds_on_its_row::<C>(),
        Task::CourantLimits => courant_limits_hold::<C>(),
    }
}

/// Runs `task` on the combination whose type `type_name` names, through one `match` arm per entry
/// of `solver::problem::COMBINATIONS` of the Euler equations, and those of the shallow water
/// equations in [`run_shallow_water_by_name`].
fn run_by_name(type_name: &str, task: Task) {
    let listed = COMBINATIONS.iter().filter(|other| **other == type_name).count();
    assert_eq!(listed, 1, "`solver::problem::COMBINATIONS` lists `{type_name}` {listed} times");
    match type_name {
        "EulerDonorCellLlf" => run::<EulerDonorCellLlf>(type_name, task),
        "EulerDonorCellHlle" => run::<EulerDonorCellHlle>(type_name, task),
        "EulerDonorCellHllc" => run::<EulerDonorCellHllc>(type_name, task),
        "EulerPlmMinmodLlfSspRk2" => run::<EulerPlmMinmodLlfSspRk2>(type_name, task),
        "EulerPlmMinmodLlfSspRk3" => run::<EulerPlmMinmodLlfSspRk3>(type_name, task),
        "EulerPlmMinmodHlleSspRk2" => run::<EulerPlmMinmodHlleSspRk2>(type_name, task),
        "EulerPlmMinmodHlleSspRk3" => run::<EulerPlmMinmodHlleSspRk3>(type_name, task),
        "EulerPlmMinmodHllcSspRk2" => run::<EulerPlmMinmodHllcSspRk2>(type_name, task),
        "EulerPlmMinmodHllcSspRk3" => run::<EulerPlmMinmodHllcSspRk3>(type_name, task),
        "EulerPlmVanLeerLlfSspRk2" => run::<EulerPlmVanLeerLlfSspRk2>(type_name, task),
        "EulerPlmVanLeerLlfSspRk3" => run::<EulerPlmVanLeerLlfSspRk3>(type_name, task),
        "EulerPlmVanLeerHlleSspRk2" => run::<EulerPlmVanLeerHlleSspRk2>(type_name, task),
        "EulerPlmVanLeerHlleSspRk3" => run::<EulerPlmVanLeerHlleSspRk3>(type_name, task),
        "EulerPlmVanLeerHllcSspRk2" => run::<EulerPlmVanLeerHllcSspRk2>(type_name, task),
        "EulerPlmVanLeerHllcSspRk3" => run::<EulerPlmVanLeerHllcSspRk3>(type_name, task),
        "EulerPlmMcLlfSspRk2" => run::<EulerPlmMcLlfSspRk2>(type_name, task),
        "EulerPlmMcLlfSspRk3" => run::<EulerPlmMcLlfSspRk3>(type_name, task),
        "EulerPlmMcHlleSspRk2" => run::<EulerPlmMcHlleSspRk2>(type_name, task),
        "EulerPlmMcHlleSspRk3" => run::<EulerPlmMcHlleSspRk3>(type_name, task),
        "EulerPlmMcHllcSspRk2" => run::<EulerPlmMcHllcSspRk2>(type_name, task),
        "EulerPlmMcHllcSspRk3" => run::<EulerPlmMcHllcSspRk3>(type_name, task),
        other => run_shallow_water_by_name(other, task),
    }
}

/// Runs `task` as [`run_by_name`] does, on a combination of the shallow water equations. It fails a
/// name that no arm has.
fn run_shallow_water_by_name(type_name: &str, task: Task) {
    assert!(COMBINATIONS.contains(&type_name), "`{type_name}` is a combination of the solver");
    match type_name {
        "ShallowWaterDonorCellLlf" => run::<ShallowWaterDonorCellLlf>(type_name, task),
        "ShallowWaterDonorCellHlle" => run::<ShallowWaterDonorCellHlle>(type_name, task),
        "ShallowWaterPlmMinmodLlfSspRk2" => run::<ShallowWaterPlmMinmodLlfSspRk2>(type_name, task),
        "ShallowWaterPlmMinmodLlfSspRk3" => run::<ShallowWaterPlmMinmodLlfSspRk3>(type_name, task),
        "ShallowWaterPlmMinmodHlleSspRk2" => {
            run::<ShallowWaterPlmMinmodHlleSspRk2>(type_name, task);
        }
        "ShallowWaterPlmMinmodHlleSspRk3" => {
            run::<ShallowWaterPlmMinmodHlleSspRk3>(type_name, task);
        }
        "ShallowWaterPlmVanLeerLlfSspRk2" => {
            run::<ShallowWaterPlmVanLeerLlfSspRk2>(type_name, task);
        }
        "ShallowWaterPlmVanLeerLlfSspRk3" => {
            run::<ShallowWaterPlmVanLeerLlfSspRk3>(type_name, task);
        }
        "ShallowWaterPlmVanLeerHlleSspRk2" => {
            run::<ShallowWaterPlmVanLeerHlleSspRk2>(type_name, task);
        }
        "ShallowWaterPlmVanLeerHlleSspRk3" => {
            run::<ShallowWaterPlmVanLeerHlleSspRk3>(type_name, task);
        }
        "ShallowWaterPlmMcLlfSspRk2" => run::<ShallowWaterPlmMcLlfSspRk2>(type_name, task),
        "ShallowWaterPlmMcLlfSspRk3" => run::<ShallowWaterPlmMcLlfSspRk3>(type_name, task),
        "ShallowWaterPlmMcHlleSspRk2" => run::<ShallowWaterPlmMcHlleSspRk2>(type_name, task),
        "ShallowWaterPlmMcHlleSspRk3" => run::<ShallowWaterPlmMcHlleSspRk3>(type_name, task),
        unmatched => panic!(
            "no arm of `run_by_name` runs `{unmatched}` with several active axes: add one that \
             calls `run::<{unmatched}>` (ADR-0042, point 1)"
        ),
    }
}

/// The entries of `solver::problem::COMBINATIONS` of the system whose type's name is `system`, with
/// which their names start.
fn entries_of(system: &str) -> Vec<&'static str> {
    let entries: Vec<&'static str> =
        COMBINATIONS.iter().copied().filter(|name| name.starts_with(system)).collect();
    assert!(!entries.is_empty(), "{system} has combinations");
    assert!(entries.len() < COMBINATIONS.len(), "and other systems have theirs");
    entries
}

/// The combinations that each thread of [`run_each`] runs, one after another. The runs of one share
/// nothing with another's, and each is deterministic, so the threads change the suite's time and
/// none of its results.
const ENTRIES_PER_THREAD: usize = 3;

/// Runs the checks of every combination that `entries` names, [`ENTRIES_PER_THREAD`] to a thread,
/// all threads at once. A thread stops at the first of its combinations that fails; the others run
/// on. Then this fails with the panic of the first failed thread in the list's order, after each
/// combination that failed printed its own.
fn run_each(entries: &[&str]) {
    assert!(!entries.is_empty(), "there are combinations to run");
    thread::scope(|scope| {
        let running: Vec<_> = entries
            .chunks(ENTRIES_PER_THREAD)
            .map(|names| {
                scope.spawn(move || names.iter().for_each(|name| run_by_name(name, Task::Checks)))
            })
            .collect();
        let threads = entries.len().div_ceil(ENTRIES_PER_THREAD);
        assert_eq!(running.len(), threads, "a thread per {ENTRIES_PER_THREAD}");
        for thread in running {
            if let Err(failure) = thread.join() {
                panic::resume_unwind(failure);
            }
        }
    });
}

// Goal: every combination of the Euler equations passes, on the real `Solver` with two and with
// three active axes, every check that its row in `reference::combinations` selects for them: the
// generic checks in a box, embedding, rotation and uniform flow (`reference::multi_axis::checks`),
// and the observed order and the error ceiling on the moving vortex
// (`reference::multi_axis::exact::vortex_checks`). Method: `holds_on_its_row` on each
// entry of the solver's list, at the Courant numbers that the reference takes from the row.
#[test]
fn every_euler_combination_passes_the_checks_of_its_row() {
    run_each(&entries_of("Euler"));
}

// Goal: the same for the shallow water equations, with two active axes, the lake at rest over a
// hill among the checks and rotation not, as they have no third axis.
#[test]
fn every_shallow_water_combination_passes_the_checks_of_its_row() {
    run_each(&entries_of("ShallowWater"));
}

// Goal: for d active axes init takes the Courant limit of the row divided by d, for every
// combination of both systems, and refuses the next double above it by name
// (`Row::courant_limit_for`; the M4 plan, Several axes). Method: `courant_limits_hold` on each.
#[test]
fn a_courant_number_above_the_limit_for_the_axes_is_refused() {
    for type_name in entries_of("Euler").into_iter().chain(entries_of("ShallowWater")) {
        run_by_name(type_name, Task::CourantLimits);
    }
}

/// A scalar law on a mesh that init refuses, so that nothing asks for its averages.
struct Refused<C: Combination> {
    /// The parameters of the law.
    parameters: ParametersOf<C>,
}

impl<C: Combination> Problem for Refused<C>
where
    ParametersOf<C>: Copy,
{
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "refused";
    const SCHEMA: &'static [Key] = &SOLVER_KEYS;

    fn parameters(&self, _config: &Config) -> Result<(ParametersOf<C>, ()), InitError> {
        Ok((self.parameters, ()))
    }

    fn initial_conditions(&self, _: &ParametersOf<C>, (): &(), _: &mut BlockMut<'_>) {
        unreachable!("init refuses the mesh before it sets the averages");
    }
}

/// Fails unless init refuses each mesh of several active axes for the scalar law `S`, run by the
/// combination `C` with `parameters`, with a message that names the active axes' keys and the law.
fn several_axes_refused<C>(law: &str, parameters: ParametersOf<C>)
where
    C: Combination,
    ParametersOf<C>: Copy,
{
    let meshes = [
        ([4, 8, 1], "mesh.cells_x = 4 and mesh.cells_y = 8 make two axes active"),
        ([4, 1, 8], "mesh.cells_x = 4 and mesh.cells_z = 8 make two axes active"),
        ([1, 4, 8], "mesh.cells_y = 4 and mesh.cells_z = 8 make two axes active"),
        (
            [4, 8, 16],
            "mesh.cells_x = 4, mesh.cells_y = 8 and mesh.cells_z = 16 make three axes active",
        ),
    ];
    for (cells, active) in meshes {
        let setup = Setup { cells, courant: 0.25, constant: 1.0, boundary: Boundary::Periodic };
        let text = setup.text("");
        let input = Input { file: "multi_axis_reference.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SOLVER_KEYS).expect("the configuration parses");
        let refused = Solver::init(&config, Refused::<C> { parameters });
        let error = refused.expect_err("a scalar law runs along one axis at once");
        assert_eq!(error.reason, InitReason::Configuration, "{law}: {}", error.message);
        let expected = format!(
            "{active}, but {law} runs along at most 1 at once; set the cells along the others to 1"
        );
        assert_eq!(&*error.message, expected, "{law}, {cells:?}");
    }
}

// Goal: linear advection and Burgers' equation, which the reference does not run with several
// active axes, are refused on such a mesh, with a configuration error that names the keys. Method:
// every pair of axes and all three, for one combination of each law, since the number of axes
// belongs to the system and not to its schemes.
#[test]
fn a_second_active_axis_is_refused_for_the_scalar_laws() {
    assert_eq!(<Advection as Variables>::ACTIVE_AXES_MAX, 1, "advection runs along one axis");
    assert_eq!(<Burgers as Variables>::ACTIVE_AXES_MAX, 1, "and so does Burgers' equation");
    let velocity = AdvectionParameters { velocity: [1.0; 3] };
    several_axes_refused::<AdvectionDonorCellLlf>("Advection", velocity);
    several_axes_refused::<BurgersDonorCellLlf>("Burgers", BurgersParameters);
}
