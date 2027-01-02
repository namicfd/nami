//! The solver's combinations for the shallow water equations against their reference suite
//! (ADR-0007, ADR-0042), and what init and a step refuse of the system: a depth that is not
//! positive, a step of the bed that reaches the water's surface, a flux that overflows an `f64` as
//! computed, and an active z axis.
//!
//! [`Adapter`] runs a combination of the solver as a `reference::contract::ShallowWaterScheme`:
//! each run of a check is a [`Solver`] of its own, set up from the check's problem through the
//! configuration, its gravity and its boundary included, as a user's run would be, and driven one
//! `Solver::step` at a time, so that the checks read its averages before each step. Each
//! combination runs under its row in `reference::combinations`, which declares what the combination
//! claims, the boundaries it runs with and the Courant number up to which it claims it; the checks
//! follow from that row, and this file declares nothing. A combination with no row fails with the
//! lookup's `ERROR` line. The name a line of [`combinations_listed`] gives must be the name of the
//! types it runs ([`name_of`]), so a combination cannot run under another's row.
//!
//! The entries of `solver::problem::COMBINATIONS` are run against their rows by four test files,
//! split by the system whose type's name starts each entry's ([`RUNNERS`]):
//! `advection_reference.rs` runs linear advection's, `burgers_reference.rs` Burgers',
//! `euler_reference.rs` those of the Euler equations, and this file those of the shallow water
//! equations. [`every_entry_of_combinations_is_run_against_its_row`] fails unless each entry of
//! `COMBINATIONS` starts with the name of exactly one system of [`RUNNERS`], the list holds each
//! shallow water entry once and no other type, and each of its lines has a row in
//! `reference::combinations::TABLE` (ADR-0042, point 1). A row with no combination does not
//! fail: a reference lands before the feature it tests.
//! [`every_shallow_water_combination_passes_the_checks_of_its_row`] names M3's fourteen
//! combinations from the plan's components, fails if one is missing or if the list holds another,
//! and runs the checks of every line through one `match` arm per type name in
//! [`run_against_its_row`], so a line with no arm fails. As `euler_reference.rs` does, it runs each
//! line once, [`LINES_PER_THREAD`] lines to a thread, all threads at once, to keep the suite short.

use core::any;
use core::marker::PhantomData;
use std::{panic, thread};

use base::index::{CellCount, CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::coordinates::Cartesian;
use kernels::integrator::{FORWARD_EULER, SSP_RK2, SSP_RK3};
use kernels::limiter::{Minmod, MonotonizedCentral, VanLeer};
use kernels::reconstruct::{DonorCell, Plm};
use kernels::riemann::{Hlle, LocalLaxFriedrichs};
use kernels::shallow_water::hydrostatic::Hydrostatic;
use kernels::shallow_water::{ShallowWater, ShallowWaterParameters};
use mesh::block::BlockMut;
use reference::checks::run_shallow_water_checks;
use reference::combinations::{self, Combination as CombinationName, TABLE};
use reference::contract::{
    self, Axis, ShallowWaterProblem, ShallowWaterScheme, ShallowWaterVariable,
};
use reference::shallow_water::smooth::{check_shallow_water_bed, check_shallow_water_smooth};
use reference::shallow_water::{self, RiemannSolver, check_shallow_water_exact};
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{
    Boundary, COMBINATIONS, Combination, Problem, ShallowWaterDonorCellHlle,
    ShallowWaterDonorCellLlf, ShallowWaterPlmMcHlleSspRk2, ShallowWaterPlmMcHlleSspRk3,
    ShallowWaterPlmMcLlfSspRk2, ShallowWaterPlmMcLlfSspRk3, ShallowWaterPlmMinmodHlleSspRk2,
    ShallowWaterPlmMinmodHlleSspRk3, ShallowWaterPlmMinmodLlfSspRk2,
    ShallowWaterPlmMinmodLlfSspRk3, ShallowWaterPlmVanLeerHlleSspRk2,
    ShallowWaterPlmVanLeerHlleSspRk3, ShallowWaterPlmVanLeerLlfSspRk2,
    ShallowWaterPlmVanLeerLlfSspRk3,
};
use solver::time_loop::{
    InitError, InitReason, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z,
    KEY_COURANT, KEY_END, KEY_RUN_DIRECTORY, Solver, StepReason,
};

/// The name of a component of a combination, as the table of combinations spells it.
trait Named {
    /// The component's name in `reference::combinations::Combination`.
    const NAME: &'static str;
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

/// This file, as [`RUNNERS`] names it.
const THIS_FILE: &str = "tests/shallow_water_reference.rs";

/// The test files that run the entries of `solver::problem::COMBINATIONS` against their rows,
/// each with the name of the system whose combinations it runs: the last segment of the path of
/// the system's type, with which each of its combinations' type names starts. A new system's
/// combinations need a test file of their own and a line here and in the other files' copies.
const RUNNERS: [(&str, &str); 4] = [
    ("Advection", "tests/advection_reference.rs"),
    ("Burgers", "tests/burgers_reference.rs"),
    ("Euler", "tests/euler_reference.rs"),
    ("ShallowWater", THIS_FILE),
];

/// The test file of [`RUNNERS`] that runs the entry `type_name` of
/// `solver::problem::COMBINATIONS`: the one whose system's name starts it. It fails an entry
/// that no file runs, or more than one.
fn runner_of(type_name: &str) -> &'static str {
    let mut runners = RUNNERS.iter().filter(|(system, _)| type_name.starts_with(system));
    let Some(&(system, runner)) = runners.next() else {
        panic!(
            "`{type_name}` starts with the name of no system of `RUNNERS`, so no test file runs \
             it against its row: start it with its system's name, and give a new system a test \
             file and a line in `RUNNERS` (ADR-0042, point 1)"
        );
    };
    assert!(runners.next().is_none(), "`{type_name}` is run by one test file");
    assert!(type_name.len() > system.len(), "`{type_name}` names its components after {system}");
    runner
}

/// The name of the combination `C` in the table of combinations, from the types it runs.
fn name_of<C>() -> CombinationName<'static>
where
    C: Combination<System = ShallowWater>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let name = CombinationName {
        system: ShallowWater::NAME,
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

/// The gravity g.
const KEY_GRAVITY: Key = Key {
    name: "shallow.gravity",
    kind: Kind::Float,
    meaning: "the gravity",
    defines_problem: true,
};

/// The solver's keys and g.
const SCHEMA: [Key; 9] = [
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

/// The end time in each run's configuration. The checks end their runs at t = ¼ at the latest,
/// before it, and step toward it with [`ShallowWaterScheme::step_toward`]; init reads this one only
/// to refuse a run that needs too many steps.
const END_TIME: f64 = 1.0;

/// The memory budget of each run: 128 KiB, which holds one block of the finest resolution.
///
/// The finest block, N = 256 with PLM's two ghost cells on each side, is 260 values of 8 bytes for
/// each of the four variables, and init needs 8 of them (the 5 pools of registers, fluxes and
/// sources and the 3 scratch arrays): 66 560 bytes. Init refuses a run whose block the budget does
/// not hold, and says how far to raise it. A budget far above that would be no safer: each pool
/// would get slots that init allocates and the run leaves free, since it takes one block.
const BUDGET_BYTES: u32 = 1 << 17;

/// Cell averages of the four variables along the active axis, those of a variable one after
/// another, in the order of [`ShallowWaterVariable::ALL`], which is the solver's.
type Rows = [Box<[f64]>; 4];

/// The shallow water equations whose initial averages along the active axis come from a test.
#[derive(Debug)]
struct Averages<C> {
    /// The initial averages of each interior cell, in order along the active axis.
    averages: Rows,
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System = ShallowWater>> Problem for Averages<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "averages";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(ShallowWaterParameters, ()), InitError> {
        let gravity = config.float(KEY_GRAVITY.name);
        let accepted = ShallowWaterParameters::accepts(gravity);
        assert!(accepted, "a test's gravity is positive and finite, not {gravity}");
        let parameters = ShallowWaterParameters::new(gravity);
        assert_eq!(parameters.gravity().to_bits(), gravity.to_bits(), "g is kept");
        Ok((parameters, ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &ShallowWaterParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let layout = block.layout();
        assert_eq!(layout.variables().value(), 4, "shallow water has four variables");
        let extents = layout.shape().extents();
        let rows = block.state_mut();
        for (variable, row_averages) in (0..).map(VariableIndex::new).zip(&self.averages) {
            let mut averages = row_averages.iter();
            for (position, cell) in interior_cells(extents) {
                let mut row = CellSliceMut::new(rows.row_mut(variable, position));
                row[cell] = *averages.next().expect("an initial average per interior cell");
            }
            assert!(averages.next().is_none(), "every initial average is used");
        }
    }
}

/// The interior cells along an axis with `extent`, as positions within the block.
fn interior(extent: AxisExtent) -> impl Iterator<Item = CellIndex> + Clone {
    let start = extent.ghosts.value();
    let span = start..start + extent.interior.value();
    assert!(!span.is_empty(), "an axis has interior cells");
    span.map(CellIndex::new)
}

/// The interior cells of a block with `extents`, each as its row and its position along the
/// row, in memory order: z slowest, then y, then x. A 1D block's cells come in order along its
/// axis.
fn interior_cells(extents: Extents) -> impl Iterator<Item = (RowPosition, CellIndex)> {
    let (columns, cells) = (interior(extents.along_y), interior(extents.row));
    assert!(extents.along_z.interior.value() > 0, "a block has interior cells along z");
    let axes = [extents.row, extents.along_y, extents.along_z];
    let active = axes.iter().filter(|extent| extent.interior.value() > 1).count();
    assert_eq!(active, 1, "the block is 1D, so memory order is the order along its axis");
    interior(extents.along_z)
        .flat_map(move |along_z| {
            columns.clone().map(move |along_y| RowPosition { along_y, along_z })
        })
        .flat_map(move |position| cells.clone().map(move |cell| (position, cell)))
}

/// A combination of the solver, run as a reference `ShallowWaterScheme`.
struct Adapter<C: Combination<System = ShallowWater>> {
    /// The solver of the run.
    solver: Solver<Averages<C>>,
    /// The cell averages along the axis after the solver's last step, cell i at position i.
    averages: Rows,
}

impl<C: Combination<System = ShallowWater>> Adapter<C> {
    /// Copies the solver's interior averages into [`Adapter::averages`], in order along the
    /// axis. That is their memory order only in a 1D block, so there must be one.
    fn averages_read(&mut self) {
        assert_eq!(self.solver.blocks().count(), 1, "the run is one block, read in memory order");
        let (_, block) = self.solver.blocks().next().expect("the run has a block");
        let extents = block.layout().shape().extents();
        let rows = block.state();
        for (variable, averages) in (0..).map(VariableIndex::new).zip(&mut self.averages) {
            let mut targets = averages.iter_mut();
            for (position, cell) in interior_cells(extents) {
                let row = CellSlice::new(rows.row(variable, position));
                *targets.next().expect("a place per cell along the axis") = row[cell];
            }
            assert!(targets.next().is_none(), "every cell along the axis is read");
        }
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

/// What a run's configuration says.
#[derive(Clone, Copy, Debug)]
struct Setup {
    /// The active axis.
    axis: Axis,
    /// The cells along it.
    cells: CellCount,
    /// The Courant number ν.
    courant: f64,
    /// The gravity g.
    gravity: f64,
    /// The boundary at both ends of the axis.
    boundary: Boundary,
}

impl Setup {
    /// The setup of a check's `problem`.
    fn of_problem(problem: &ShallowWaterProblem<'_>) -> Self {
        let boundary = match problem.boundary() {
            contract::Boundary::Periodic => Boundary::Periodic,
            contract::Boundary::Outflow => Boundary::Outflow,
        };
        assert!(problem.cells().value() > 1, "a run has an active axis");
        assert_ne!(problem.axis(), Axis::AlongZ, "no check runs shallow water along z");
        Self {
            axis: problem.axis(),
            cells: problem.cells(),
            courant: problem.courant(),
            gravity: problem.gravity(),
            boundary,
        }
    }

    /// Initialises a solver of the combination `C` with the initial `averages`.
    fn init<C>(&self, averages: Rows) -> Result<Solver<Averages<C>>, InitError>
    where
        C: Combination<System = ShallowWater>,
    {
        let Self { axis, cells, courant, gravity, boundary } = *self;
        assert!(C::BOUNDARIES.contains(&boundary), "the combination allows {boundary:?}");
        assert!(courant <= C::COURANT_MAX, "a run's ν = {courant} keeps within the limit");
        let active = Axis::ALL.map(|other| other == axis);
        let [cells_x, cells_y, cells_z] =
            active.map(|is_active| if is_active { cells.value() } else { 1 });
        let text = format!(
            "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
             boundary = {:?}\n\n\
             [time]\ncourant = {courant:?}\nend = {END_TIME:?}\n\n\
             [memory]\nbudget_bytes = {BUDGET_BYTES}\n\n[run]\ndirectory = \".\"\n\n\
             [shallow]\ngravity = {gravity:?}\n",
            boundary.name(),
        );
        let input = Input { file: "shallow_water_reference.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SCHEMA).expect("the run's configuration parses");
        Solver::init(&config, Averages { averages, combination: PhantomData })
    }
}

impl<C: Combination<System = ShallowWater>> ShallowWaterScheme for Adapter<C> {
    fn new(problem: &ShallowWaterProblem<'_>) -> Self {
        let initial =
            ShallowWaterVariable::ALL.map(|variable| problem.initial().averages(variable));
        let averages = initial.map(Box::from);
        let solver = Setup::of_problem(problem).init(averages).expect("the run initialises");
        let mut adapter = Self { solver, averages: initial.map(Box::from) };
        adapter.averages_read();
        for ((variable, read), set) in
            ShallowWaterVariable::ALL.iter().zip(&adapter.averages).zip(initial)
        {
            let same = read.iter().zip(set).all(|(own, other)| own.to_bits() == other.to_bits());
            assert!(same, "init sets the initial averages of the {variable}");
        }
        for (_, block) in adapter.solver.blocks() {
            let cells = cells_along(block.layout().shape().extents(), problem.axis());
            assert_eq!(cells, problem.cells(), "the block's cells lie along {}", problem.axis());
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

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        let mut rows = ShallowWaterVariable::ALL.into_iter().zip(&self.averages);
        let (_, row) = rows.find(|(own, _)| *own == variable).expect("every variable has a row");
        assert!(!row.is_empty(), "a run has cells");
        let same = self.averages.iter().all(|other| other.len() == row.len());
        assert!(same, "every variable has the same cells");
        row
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        let mut blocks = self.solver.blocks();
        let (_, block) = blocks.next().expect("the run has a block");
        assert!(blocks.next().is_none(), "the run is one block");
        let cells = cells_along(block.layout().shape().extents(), axis);
        let row = CellCount::from_usize(self.cell_averages(ShallowWaterVariable::Depth).len());
        assert!(cells == row || cells.value() == 1, "a 1D run has {row:?} or 1 cell along {axis}");
        cells
    }

    fn steps(&self) -> u32 {
        self.solver.steps().value()
    }

    fn time(&self) -> f64 {
        self.solver.time()
    }

    fn wave_speed_max(&self) -> f64 {
        self.solver.signal_speed_max()
    }
}

/// The Courant limit of the one row of `name` in `reference::combinations::TABLE`, which fails
/// with the lookup's `ERROR` line if `name` has no row.
fn courant_limit_of(name: &CombinationName<'_>) -> f64 {
    if let Err(missing) = combinations::lookup(name) {
        panic!("{missing}");
    }
    let mut rows = TABLE.iter().filter(|row| row.combination == *name);
    let row = rows.next().expect("a combination that the lookup finds has a row");
    assert!(rows.next().is_none(), "{name} has one row");
    assert!(row.courant_limit > 0.0, "{name}: its row's Courant limit is positive");
    assert!(row.courant_limit <= 1.0, "{name}: its row's Courant limit is at most 1");
    row.courant_limit
}

/// The inner Riemann solver of the one that the table of combinations names `name`, which picks the
/// error ceilings of a row of the shallow water equations.
fn riemann_solver_of(name: &str) -> RiemannSolver {
    let solvers = [
        (<Hydrostatic<LocalLaxFriedrichs> as Named>::NAME, RiemannSolver::Llf),
        (<Hydrostatic<Hlle> as Named>::NAME, RiemannSolver::Hlle),
    ];
    let mut found = solvers.iter().filter(|(named, _)| *named == name);
    let &(_, solver) = found.next().expect("a shallow water row's solver is a hydrostatic one");
    assert!(found.next().is_none(), "`{name}` names one Riemann solver");
    assert!(name.starts_with("hydrostatic "), "`{name}` balances the source of the bed");
    solver
}

/// The averages after eight steps along `axis` of the combination `C`: water with a level surface
/// over a bump, on 16 periodic cells, that moves along the axis and, half as fast, across it.
fn stepped_over_a_bump<C>(axis: Axis) -> Rows
where
    C: Combination<System = ShallowWater>,
{
    assert_ne!(axis, Axis::AlongZ, "shallow water has no z axis");
    let bed: Box<[f64]> = (0..16_u32)
        .map(|cell| {
            let from_crest = (f64::from(cell) - 7.5) / 8.0;
            0.25 * (1.0 - from_crest * from_crest)
        })
        .collect();
    let depth: Box<[f64]> = bed.iter().map(|bottom| 1.0 - bottom).collect();
    let momentum = |velocity: f64| depth.iter().map(|height| velocity * height).collect();
    let (normal, transverse) = (momentum(0.5), momentum(0.25));
    let [along_x, along_y] =
        if axis == Axis::AlongX { [normal, transverse] } else { [transverse, normal] };
    let initial: Rows = [depth, along_x, along_y, bed];
    let setup = Setup { axis, cells: CellCount::new(16), courant: 0.45, ..STILL };
    let solver = setup.init::<C>(initial.clone()).expect("every depth is positive");
    let mut adapter = Adapter { solver, averages: initial };
    for _ in 0..8_u32 {
        adapter.step_toward(END_TIME);
    }
    assert!(adapter.time() < END_TIME, "no step is cut short by the end time");
    adapter.averages
}

/// Fails unless the combination `C` gives the same bits along y as along x over a bed that is not
/// flat, with the two momenta exchanged. The reference's solutions over such a bed all run along
/// x, and its rotation check has a flat one, so neither sees a source that is wrong along y alone.
fn same_over_a_bump_along_y<C>()
where
    C: Combination<System = ShallowWater>,
{
    let type_name = type_name_of::<C>();
    let [depth, along_x, along_y, bed] = stepped_over_a_bump::<C>(Axis::AlongX);
    let turned = stepped_over_a_bump::<C>(Axis::AlongY);
    let expected: Rows = [depth, along_y, along_x, bed];
    for ((variable, own), other) in ShallowWaterVariable::ALL.iter().zip(&turned).zip(&expected) {
        assert_eq!(own.len(), other.len(), "both runs have the same cells");
        let same = own.iter().zip(other).all(|(left, right)| left.to_bits() == right.to_bits());
        assert!(
            same,
            "{type_name}: over a bump, the {variable} along y is not that of the run along x: \
             {own:?}, not {other:?}"
        );
    }
}

/// Runs every check that the row of `name` declares on the solver's combination `C`, after
/// checking that `C` declares the row's Courant limit, and fails with one `ERROR` line per
/// failed check, or with the lookup's if `name` has no row. The checks are the row's generic and
/// boundary checks (`reference::shallow_water::checks`), on `reference::shallow_water::cases()`
/// and, for the lake at rest, on lakes of its own; its checks against the exact Riemann solutions,
/// outflow among them (`check_shallow_water_exact`); those on the smooth waves over a flat bed
/// (`check_shallow_water_smooth`); and those on the steady flow over a bump and the wave on a slope
/// (`check_shallow_water_bed`). Those over a bed that is not flat run along x, so before them
/// [`same_over_a_bump_along_y`] holds the runs along y to those along x.
fn holds_on_its_row<C>(name: &CombinationName<'_>)
where
    C: Combination<System = ShallowWater>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let running = name_of::<C>();
    assert_eq!(*name, running, "the test names {name} but runs {running}");
    let type_name = type_name_of::<C>();
    let limit = courant_limit_of(name);
    assert_eq!(
        C::COURANT_MAX.to_bits(),
        limit.to_bits(),
        "`{type_name}` declares COURANT_MAX = {}, but its row's limit is {limit}",
        C::COURANT_MAX,
    );
    let properties = match combinations::lookup(name) {
        Ok(properties) => properties,
        Err(missing) => panic!("{missing}"),
    };
    assert_eq!(properties.boundaries.len(), 2, "{name}: its row claims both boundaries");
    assert!(properties.well_balanced, "{name}: its row claims to keep a lake at rest");
    same_over_a_bump_along_y::<C>();
    let checks = shallow_water::checks(&properties);
    assert!(!checks.is_empty(), "{name}: its row selects generic and boundary checks");
    let report = run_shallow_water_checks::<Adapter<C>>(&checks, &shallow_water::cases());
    let exact = check_shallow_water_exact::<Adapter<C>>(&properties);
    let solver = riemann_solver_of(name.riemann_solver);
    let smooth = check_shallow_water_smooth::<Adapter<C>>(&properties, solver);
    let over_a_bed = check_shallow_water_bed::<Adapter<C>>(&properties, solver);
    let generic = report.failures().iter().map(ToString::to_string);
    let anchored = exact.iter().chain(&smooth).chain(&over_a_bed).map(ToString::to_string);
    let lines: Vec<String> = generic.chain(anchored).collect();
    for line in &lines {
        eprintln!("{line}");
    }
    assert!(lines.is_empty(), "{name}: {} reference checks failed", lines.len());
}

/// A combination that a test here runs: the name of its type, as
/// `solver::problem::COMBINATIONS` spells it, and its name in the table of combinations.
#[derive(Clone, Copy, Debug)]
struct Listed {
    /// The last segment of the type's path, such as `ShallowWaterDonorCellHlle`.
    type_name: &'static str,
    /// The combination's name in `reference::combinations::TABLE`.
    name: CombinationName<'static>,
}

/// The last segment of the path of the type `C`, as `solver::problem::COMBINATIONS` spells it.
fn type_name_of<C>() -> &'static str {
    let path = any::type_name::<C>();
    assert!(!path.contains('<'), "a combination has no type parameters: {path}");
    let last = path.rsplit("::").next().expect("a type's path has a last segment");
    assert!(!last.is_empty(), "the type {path} has a name");
    last
}

/// The combination `C` under `name`, which must be the name of the types it runs, and whose
/// type's name must start with its system's, as [`RUNNERS`] has it.
fn listed<C>(name: CombinationName<'static>) -> Listed
where
    C: Combination<System = ShallowWater>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let running = name_of::<C>();
    assert_eq!(name, running, "the list names {name} but runs {running}");
    let type_name = type_name_of::<C>();
    let system = type_name_of::<ShallowWater>();
    assert!(type_name.starts_with(system), "`{type_name}` starts with its system's `{system}`");
    Listed { type_name, name }
}

/// Hydrostatic reconstruction over LLF, as the table of combinations spells it.
const LLF: &str = "hydrostatic LLF";

/// Hydrostatic reconstruction over HLLE, as the table of combinations spells it.
const HLLE: &str = "hydrostatic HLLE";

/// The name in the table of combinations of the shallow water equations with `reconstruction`,
/// `riemann_solver` and `integrator`, in Cartesian coordinates with periodic or outflow boundaries.
/// Each component must be spelt as its type names it, so that a misspelt one fails here, in its own
/// slot, and not later as a combination that is not listed.
fn shallow(
    reconstruction: &'static str,
    riemann_solver: &'static str,
    integrator: &'static str,
) -> CombinationName<'static> {
    let reconstructions = [
        <DonorCell as Named>::NAME,
        <Plm<Minmod> as Named>::NAME,
        <Plm<VanLeer> as Named>::NAME,
        <Plm<MonotonizedCentral> as Named>::NAME,
    ];
    assert!(
        reconstructions.contains(&reconstruction),
        "`{reconstruction}` names no reconstruction: spell it as its `impl Named` does"
    );
    let riemann_solvers =
        [<Hydrostatic<LocalLaxFriedrichs> as Named>::NAME, <Hydrostatic<Hlle> as Named>::NAME];
    assert!(
        riemann_solvers.contains(&riemann_solver),
        "`{riemann_solver}` names no Riemann solver: spell it as its `impl Named` does"
    );
    let integrators = [FORWARD_EULER, SSP_RK2, SSP_RK3].map(|table| table.name());
    assert!(
        integrators.contains(&integrator),
        "`{integrator}` names no integrator: spell it as `kernels::integrator::Table::name` does"
    );
    CombinationName {
        system: ShallowWater::NAME,
        reconstruction,
        riemann_solver,
        integrator,
        coordinates: <Cartesian as Named>::NAME,
        boundaries: BOUNDARIES,
    }
}

/// Every combination that a test here runs, one line per shallow water entry of
/// `solver::problem::COMBINATIONS`. A new line needs an arm in the `match` of
/// [`run_against_its_row`], which runs it.
fn combinations_listed() -> [Listed; 14] {
    let entries = [
        listed::<ShallowWaterDonorCellLlf>(shallow("donor cell", LLF, "forward Euler")),
        listed::<ShallowWaterDonorCellHlle>(shallow("donor cell", HLLE, "forward Euler")),
        listed::<ShallowWaterPlmMinmodLlfSspRk2>(shallow("PLM minmod", LLF, "SSP-RK2")),
        listed::<ShallowWaterPlmMinmodLlfSspRk3>(shallow("PLM minmod", LLF, "SSP-RK3")),
        listed::<ShallowWaterPlmMinmodHlleSspRk2>(shallow("PLM minmod", HLLE, "SSP-RK2")),
        listed::<ShallowWaterPlmMinmodHlleSspRk3>(shallow("PLM minmod", HLLE, "SSP-RK3")),
        listed::<ShallowWaterPlmVanLeerLlfSspRk2>(shallow("PLM van Leer", LLF, "SSP-RK2")),
        listed::<ShallowWaterPlmVanLeerLlfSspRk3>(shallow("PLM van Leer", LLF, "SSP-RK3")),
        listed::<ShallowWaterPlmVanLeerHlleSspRk2>(shallow("PLM van Leer", HLLE, "SSP-RK2")),
        listed::<ShallowWaterPlmVanLeerHlleSspRk3>(shallow("PLM van Leer", HLLE, "SSP-RK3")),
        listed::<ShallowWaterPlmMcLlfSspRk2>(shallow("PLM MC", LLF, "SSP-RK2")),
        listed::<ShallowWaterPlmMcLlfSspRk3>(shallow("PLM MC", LLF, "SSP-RK3")),
        listed::<ShallowWaterPlmMcHlleSspRk2>(shallow("PLM MC", HLLE, "SSP-RK2")),
        listed::<ShallowWaterPlmMcHlleSspRk3>(shallow("PLM MC", HLLE, "SSP-RK3")),
    ];
    for (index, entry) in entries.iter().enumerate() {
        let repeated =
            entries.iter().take(index).any(|earlier| earlier.type_name == entry.type_name);
        assert!(!repeated, "`{}` has one line in the list", entry.type_name);
    }
    entries
}

// Goal: every entry of `solver::problem::COMBINATIONS` is run against its row by exactly one of the
// four reference test files, so that a new combination of the solver cannot go unverified
// (ADR-0042, point 1) (no tier: it checks the lists, not a result of the scheme): an entry that no
// file runs fails, and so do one that two run and a listed type that is not an entry. This file's
// entries are the lines of `combinations_listed`, each with a row in the table, and
// `every_shallow_water_combination_passes_the_checks_of_its_row` runs every line against its row,
// so this test does not run them again. A row may wait for its combination, since a reference lands
// first. Method: give each entry its one test file of `RUNNERS`, by the system's name that starts
// it; find each of this file's entries once among the type names of `combinations_listed`, and the
// others' never; find each listed type among the entries; and look each listed name up in
// `reference::combinations`.
#[test]
fn every_entry_of_combinations_is_run_against_its_row() {
    let system = type_name_of::<ShallowWater>();
    assert!(RUNNERS.contains(&(system, THIS_FILE)), "this file runs {system}'s combinations");
    let entries = combinations_listed();
    for type_name in COMBINATIONS {
        let runner = runner_of(type_name);
        let found = entries.iter().filter(|entry| entry.type_name == type_name).count();
        if runner == THIS_FILE {
            assert_eq!(
                found, 1,
                "`solver::problem::COMBINATIONS` lists `{type_name}`: give it one line in \
                 `combinations_listed` and an arm in the `match` of `run_against_its_row`"
            );
        } else {
            assert_eq!(found, 0, "`{type_name}` is {runner}'s to run, so not listed here");
        }
    }
    for entry in &entries {
        let type_name = entry.type_name;
        let is_solvers = COMBINATIONS.contains(&type_name);
        assert!(
            is_solvers,
            "`{type_name}` is listed, but `solver::problem::COMBINATIONS` does not list it"
        );
        if let Err(missing) = combinations::lookup(&entry.name) {
            panic!("{missing}");
        }
    }
}

/// Runs the checks of `entry`'s row on the combination whose type `entry` names, through one
/// `match` arm per type name, and fails a name that no arm has. A new line of
/// [`combinations_listed`] needs an arm here.
fn run_against_its_row(entry: &Listed) {
    let Listed { type_name, name } = entry;
    assert!(COMBINATIONS.contains(type_name), "`{type_name}` is a combination of the solver");
    assert_eq!(name.system, ShallowWater::NAME, "`{type_name}` runs the shallow water equations");
    match *type_name {
        "ShallowWaterDonorCellLlf" => holds_on_its_row::<ShallowWaterDonorCellLlf>(name),
        "ShallowWaterDonorCellHlle" => holds_on_its_row::<ShallowWaterDonorCellHlle>(name),
        "ShallowWaterPlmMinmodLlfSspRk2" => {
            holds_on_its_row::<ShallowWaterPlmMinmodLlfSspRk2>(name);
        }
        "ShallowWaterPlmMinmodLlfSspRk3" => {
            holds_on_its_row::<ShallowWaterPlmMinmodLlfSspRk3>(name);
        }
        "ShallowWaterPlmMinmodHlleSspRk2" => {
            holds_on_its_row::<ShallowWaterPlmMinmodHlleSspRk2>(name);
        }
        "ShallowWaterPlmMinmodHlleSspRk3" => {
            holds_on_its_row::<ShallowWaterPlmMinmodHlleSspRk3>(name);
        }
        "ShallowWaterPlmVanLeerLlfSspRk2" => {
            holds_on_its_row::<ShallowWaterPlmVanLeerLlfSspRk2>(name);
        }
        "ShallowWaterPlmVanLeerLlfSspRk3" => {
            holds_on_its_row::<ShallowWaterPlmVanLeerLlfSspRk3>(name);
        }
        "ShallowWaterPlmVanLeerHlleSspRk2" => {
            holds_on_its_row::<ShallowWaterPlmVanLeerHlleSspRk2>(name);
        }
        "ShallowWaterPlmVanLeerHlleSspRk3" => {
            holds_on_its_row::<ShallowWaterPlmVanLeerHlleSspRk3>(name);
        }
        "ShallowWaterPlmMcLlfSspRk2" => holds_on_its_row::<ShallowWaterPlmMcLlfSspRk2>(name),
        "ShallowWaterPlmMcLlfSspRk3" => holds_on_its_row::<ShallowWaterPlmMcLlfSspRk3>(name),
        "ShallowWaterPlmMcHlleSspRk2" => holds_on_its_row::<ShallowWaterPlmMcHlleSspRk2>(name),
        "ShallowWaterPlmMcHlleSspRk3" => holds_on_its_row::<ShallowWaterPlmMcHlleSspRk3>(name),
        unmatched => panic!(
            "no arm of the `match` of `run_against_its_row` runs `{unmatched}`: add one that \
             calls `holds_on_its_row::<{unmatched}>` (ADR-0042, point 1)"
        ),
    }
}

/// The reconstructions of M3's PLM rows, spelt as in the table of combinations.
const PLM_RECONSTRUCTIONS: [&str; 3] = ["PLM minmod", "PLM van Leer", "PLM MC"];

/// The Riemann solvers of M3's rows: hydrostatic reconstruction over M0b's two.
const RIEMANN_SOLVERS: [&str; 2] = [LLF, HLLE];

/// The integrators of M3's PLM rows.
const PLM_INTEGRATORS: [&str; 2] = ["SSP-RK2", "SSP-RK3"];

/// The names of the fourteen combinations that M3 adds for the shallow water equations, as the M3
/// plan decides them (`docs/exec-plans/active/m3-shallow-water/plan.md`, `m3-reference-rows`):
/// donor cell under forward Euler, and every PLM reconstruction under each SSP integrator, each
/// with hydrostatic LLF and hydrostatic HLLE.
fn m3_names() -> Vec<CombinationName<'static>> {
    let mut names: Vec<CombinationName<'static>> = RIEMANN_SOLVERS
        .into_iter()
        .map(|riemann_solver| shallow("donor cell", riemann_solver, "forward Euler"))
        .collect();
    for reconstruction in PLM_RECONSTRUCTIONS {
        let pairs = RIEMANN_SOLVERS.into_iter().flat_map(|riemann_solver| {
            PLM_INTEGRATORS.map(|integrator| (riemann_solver, integrator))
        });
        for (riemann_solver, integrator) in pairs {
            names.push(shallow(reconstruction, riemann_solver, integrator));
        }
    }
    assert_eq!(names.len(), 14, "two donor-cell combinations and twelve PLM combinations");
    for (position, name) in names.iter().enumerate() {
        assert!(!names.iter().take(position).any(|earlier| earlier == name), "{name} is once");
    }
    names
}

// Goal: every combination that M3 adds for the shallow water equations is a combination of the
// solver, declares the Courant limit of its row, and passes every check that its row in
// `reference::combinations` selects, run on the real `Solver` (the M3 plan, `m3-combinations`)
// (invariants tier, symmetry tier, determinism tier, convergence tier and exact-solution tier).
// Unlike `every_entry_of_combinations_is_run_against_its_row`, which lets a row wait for its
// combination, this fails if one of M3's is missing. No row claims monotone or TVD, which are
// properties of scalar laws; every row is well balanced, so it runs the lakes at rest; every row
// has both boundaries, so its translation invariance runs on periodic data and its outflow check on
// the dam break and its mirror image; and every row runs the checks against the exact solutions:
// moved correctly, the shock position, and the order on the smooth waves over a flat bed, the
// steady flow over a bump and the wave on a slope. PLM's rows have an error ceiling on each of
// those too, and donor cell's on the shear wave alone. The solutions over a bed that is not flat
// run along x, so each line is also run over a bump along y, where it must give the bits of the
// same run along x (`same_over_a_bump_along_y`). This is the test that runs the lines of
// `combinations_listed`, which `every_entry_of_combinations_is_run_against_its_row` counts on.
// Method: build the fourteen names from the plan's components, apart from `combinations_listed` and
// the table; find each once among the listed lines, which hold no other; and run the checks of
// every line's row through `run_against_its_row`, `LINES_PER_THREAD` lines to a thread, at the
// ν = 0.45 of `reference::thresholds::COURANT_NUMBER`, below every row's limit.
#[test]
fn every_shallow_water_combination_passes_the_checks_of_its_row() {
    let entries = combinations_listed();
    let names = m3_names();
    for name in &names {
        let mut found = entries.iter().filter(|entry| entry.name == *name);
        assert!(
            found.next().is_some(),
            "M3's combination {name} is not listed: add its type to \
             `solver::problem::COMBINATIONS`, a line to `combinations_listed` and an arm to \
             `run_against_its_row`"
        );
        assert!(found.next().is_none(), "{name} has one line in the list");
    }
    assert_eq!(names.len(), entries.len(), "every listed combination is one of M3's");
    run_each_against_its_row(&entries);
}

/// The lines of [`combinations_listed`] that each thread of [`run_each_against_its_row`] runs,
/// one after another: two, so seven threads. A line's runs share nothing with another line's,
/// and each is deterministic, so the threads change the suite's time and none of its results.
const LINES_PER_THREAD: usize = 2;

/// Runs every line of `entries` against its row through [`run_against_its_row`],
/// [`LINES_PER_THREAD`] lines to a thread, all threads at once. A thread stops at the first of
/// its lines that fails; the others run on. Then this fails with the panic of the first failed
/// thread in the list's order, after each failed line printed its own.
fn run_each_against_its_row(entries: &[Listed]) {
    assert!(!entries.is_empty(), "there are lines to run");
    thread::scope(|scope| {
        let running: Vec<_> = entries
            .chunks(LINES_PER_THREAD)
            .map(|lines| scope.spawn(move || run_one_after_another(lines)))
            .collect();
        let threads = entries.len().div_ceil(LINES_PER_THREAD);
        assert_eq!(running.len(), threads, "a thread per {LINES_PER_THREAD} lines or fewer");
        for thread in running {
            if let Err(failure) = thread.join() {
                panic::resume_unwind(failure);
            }
        }
    });
}

/// Runs each of `lines` against its row through [`run_against_its_row`], in order, on the
/// calling thread: the work of one thread of [`run_each_against_its_row`].
fn run_one_after_another(lines: &[Listed]) {
    assert!(!lines.is_empty(), "a thread has a line to run");
    assert!(lines.len() <= LINES_PER_THREAD, "a thread runs {LINES_PER_THREAD} lines at most");
    for line in lines {
        run_against_its_row(line);
    }
}

/// The gravity of the references.
const GRAVITY: f64 = 9.8;

/// The setup of the runs of [`still_water`]: four cells along x at ν = ½, periodic, with g = 9.8.
const STILL: Setup = Setup {
    axis: Axis::AlongX,
    cells: CellCount::new(4),
    courant: 0.5,
    gravity: GRAVITY,
    boundary: Boundary::Periodic,
};

/// Four cells of water at rest with the given depths and heights of the bed.
fn still_water(depth: [f64; 4], bed: [f64; 4]) -> Rows {
    assert!(depth.iter().chain(&bed).all(|value| value.is_finite()), "the state is finite");
    assert_eq!(depth.len(), STILL.cells.to_usize(), "an average per cell");
    let still = || Box::from([0.0; 4]);
    [Box::from(depth), still(), still(), Box::from(bed)]
}

/// The one step at ν = 1 that empties a cell: water of depth 1 in the third cell between cells of
/// depth 0.001, under donor cell, hydrostatic LLF and forward Euler.
fn emptied(axis: Axis) -> Solver<Averages<ShallowWaterDonorCellLlf>> {
    let setup = Setup { axis, courant: 1.0, ..STILL };
    let column = still_water([0.001, 0.001, 1.0, 0.001], [0.0; 4]);
    let mut solver =
        setup.init::<ShallowWaterDonorCellLlf>(column).expect("every initial depth is positive");
    let step = solver.step(END_TIME).expect("the first step reads positive depths");
    assert!(step > 0.0, "the first step moves the time forward");
    assert_eq!(solver.steps().value(), 1, "one step is taken");
    assert_eq!(solver.time().to_bits(), step.to_bits(), "it starts at time 0");
    solver
}

// Goal: a depth that is not positive is refused with an error that names its block, cell and
// variable, and nothing raises the depth: in the initial conditions, 0 and a negative one, and at
// the start of a step, along x and y, which leaves the solver as it was (no tier: a refusal, not a
// result of the scheme). Method: still water with that depth in its third cell; and a column of
// water of depth 1 between cells of depth 0.001 at ν = 1. At each of its two faces the bound on the
// fan, about 5.3, is 1.7 times the largest c, from which the step is taken, so LLF takes about 1.7
// out of the column's depth of 1. The step has one stage, so no stage converts what it leaves, and
// the second step reads it.
#[test]
fn a_depth_that_is_not_positive_is_refused_naming_its_cell() {
    for (depth, shown) in [(0.0, "0"), (-0.5, "-0.5")] {
        let refused = STILL
            .init::<ShallowWaterPlmMcHlleSspRk3>(still_water([1.0, 1.0, depth, 1.0], [0.0; 4]));
        let error = refused.expect_err("init refuses the state");
        assert_eq!(error.reason, InitReason::Inadmissible, "{}", error.message);
        let named = format!(
            "the initial conditions are not admissible: block 0: the depth of interior cell \
             (2, 0, 0) is {shown}"
        );
        assert!(error.message.starts_with(&named), "{}", error.message);
    }
    for (axis, cell) in [(Axis::AlongX, "(2, 0, 0)"), (Axis::AlongY, "(0, 2, 0)")] {
        let mut solver = emptied(axis);
        let time = solver.time();
        let error = solver.step(END_TIME).expect_err("the second step refuses the state it reads");
        assert_eq!(error.reason, StepReason::Inadmissible, "{}", error.message);
        let named = format!("block 0: the depth of interior cell {cell} is -");
        assert!(error.message.contains(&named), "{}", error.message);
        assert_eq!(solver.steps().value(), 1, "the refused step is not counted");
        assert_eq!(solver.time().to_bits(), time.to_bits(), "the refused step moves no time");
    }
}

/// One step along `axis` of still water of depth ½ over a flat bed, but for the third cell, whose
/// bed is `raised` higher.
fn step_over_a_raised_bed(axis: Axis, raised: f64) -> Solver<Averages<ShallowWaterDonorCellHlle>> {
    assert!(raised > 0.0, "the third cell's bed rises, by {raised}");
    let water = still_water([0.5; 4], [0.0, 0.0, raised, 0.0]);
    let setup = Setup { axis, ..STILL };
    let initialised = setup.init::<ShallowWaterDonorCellHlle>(water);
    let mut solver = initialised.expect("every depth is positive, so init accepts the state");
    let step = solver.step(END_TIME).expect("the step is taken");
    assert!(step > 0.0, "the step moves the time forward");
    solver
}

// Goal: a step of the bed that rises above the water's surface stops the run, in every build, at
// the row's assertion of the Riemann solver's flag: no maximum with 0 dries the face silently (the
// M3 plan, Numerics) (no tier: a stop, not a result of the scheme). Method: water of depth ½ next
// to a bed that is 0.75 higher, so that h* is −¼ on the lower side of the third cell's low face.
// The message is matched from the sweep to the cause, so that an unrelated panic does not pass: the
// face's bounds and flux are finite, so it is another check that failed.
#[test]
#[should_panic(
    expected = "a face failed the Riemann solver's checks in the AlongX sweep, row RowPosition { \
                along_y: CellIndex(0), along_z: CellIndex(0) }, at the low face of cell (2, 0, 0): \
                its bounds and its flux are finite, and another check failed"
)]
fn a_bed_step_that_reaches_the_surface_stops_the_run() {
    let solver = step_over_a_raised_bed(Axis::AlongX, 0.75);
    unreachable!("the step must panic, not reach {solver:?}");
}

// Goal: the same where the bed rises exactly to the surface, h* = 0, whose root would pass, and in
// a sweep along y, where the row of faces below the third cell gives the cell's place: it is at
// j = 3, behind donor cell's one ghost row (no tier: a stop, not a result of the scheme).
#[test]
#[should_panic(
    expected = "a face failed the Riemann solver's checks in the AlongY sweep, row RowPosition { \
                along_y: CellIndex(3), along_z: CellIndex(0) }, at the low face of cell (0, 2, 0): \
                its bounds and its flux are finite, and another check failed"
)]
fn a_bed_step_that_just_reaches_the_surface_stops_the_run_along_y() {
    let solver = step_over_a_raised_bed(Axis::AlongY, 0.5);
    unreachable!("the step must panic, not reach {solver:?}");
}

// Goal: the positive space of the two tests above: a bed step that stays under the surface runs (no
// tier: a stop that must not come, not a result of the scheme).
#[test]
fn a_bed_step_under_the_surface_runs() {
    for axis in [Axis::AlongX, Axis::AlongY] {
        let solver = step_over_a_raised_bed(axis, 0.375);
        assert_eq!(solver.steps().value(), 1, "the step is taken along {axis}");
        assert!(solver.time() > 0.0, "the step moves the time along {axis}");
    }
}

// Goal: init refuses an active z axis for shallow water, whose z is the vertical, as a
// configuration error that names the key, the system and the keys that may be active, before the
// system's face frame panics on it. x and y are accepted (no tier: a refusal, not a result of the
// scheme). Method: still water along each axis.
#[test]
fn an_active_z_axis_is_refused_naming_its_key() {
    let water = || still_water([1.0; 4], [0.0; 4]);
    let along = |axis| Setup { axis, ..STILL }.init::<ShallowWaterDonorCellLlf>(water());
    let error = along(Axis::AlongZ).expect_err("init refuses z");
    assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
    assert_eq!(
        &*error.message,
        "mesh.cells_z = 4 makes an axis active that ShallowWater does not run along; set \
         mesh.cells_z to 1, and the cells with mesh.cells_x or mesh.cells_y",
    );
    for axis in [Axis::AlongX, Axis::AlongY] {
        let solver = along(axis).expect("init accepts x and y");
        assert_eq!(solver.steps().value(), 0, "a run along {axis} starts");
    }
}

/// The message of the panic at which the first step along `axis` of the combination `C` stops.
///
/// Four periodic cells of water at rest have the depth 1e150, but for the third, which has the
/// depth 1e160. The gravity is 1e-160, so that the celerity √(gh) is at most 1.
fn overflow_message<C: Combination<System = ShallowWater>>(axis: Axis) -> String {
    let (shallow, deep): (f64, f64) = (1.0e150, 1.0e160);
    assert!((shallow * shallow).is_finite(), "the flux ½gh² of the other cells is finite");
    assert!((deep * deep).is_infinite(), "the third cell's ½gh² is not, as computed");
    let water = still_water([shallow, shallow, deep, shallow], [0.0; 4]);
    let setup = Setup { axis, gravity: 1.0e-160, ..STILL };
    let mut solver = setup.init::<C>(water).expect("the averages are admissible");
    let stopped = panic::catch_unwind(panic::AssertUnwindSafe(|| solver.step(END_TIME)));
    let payload = stopped.expect_err("the step stops at the row's assertion");
    let message = payload.downcast_ref::<String>().expect("the assertion formats its message");
    assert!(!message.is_empty(), "the assertion has a message");
    message.clone()
}

// Goal: an admissible state with finite bounds on its waves, whose physical flux overflows an `f64`
// as computed, stops the run in every build at the row's assertion, with a message that names the
// cell and that the flux is not finite, for hydrostatic LLF and HLLE along x and y (no tier: a
// stop, not a result of the scheme). Method: the square of the third cell's depth overflows, though
// ½gh² itself would fit, at 5e159. The first face that reads it is its low face.
#[test]
fn a_flux_too_large_for_an_f64_names_the_cell_and_the_cause() {
    let sweeps = [
        (Axis::AlongX, "in the AlongX sweep", "at the low face of cell (2, 0, 0)"),
        (Axis::AlongY, "in the AlongY sweep", "at the low face of cell (0, 2, 0)"),
    ];
    for (axis, sweep, cell) in sweeps {
        let messages = [
            ("LLF", overflow_message::<ShallowWaterDonorCellLlf>(axis)),
            ("HLLE", overflow_message::<ShallowWaterDonorCellHlle>(axis)),
        ];
        for (solver, message) in messages {
            assert!(message.contains(sweep), "{solver}, the sweep: {message}");
            let cause = "the flux between the states on its two sides is not finite: a state or a \
                         speed there is too large for the flux to fit in an f64";
            assert!(message.contains(&format!("{cell}: {cause}")), "{solver}: {message}");
        }
    }
}
