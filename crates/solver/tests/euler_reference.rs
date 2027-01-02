//! The solver's combinations for the Euler equations against their reference suite (ADR-0007,
//! ADR-0042), the refusal of a state with a negative pressure, and the stop at a flux too large for
//! an `f64`.
//!
//! [`Adapter`] runs a combination of the solver as a `reference::contract::EulerScheme`: each run
//! of a check is a [`Solver`] of its own, set up from the check's problem through the
//! configuration, its γ and its boundary included, as a user's run would be, and driven one
//! `Solver::step` at a time, so that the checks read its averages before each step. Each
//! combination runs under its row in `reference::combinations`, which declares what the combination
//! claims, the boundaries it runs with and the Courant number up to which it claims it; the checks
//! follow from that row, and this file declares nothing. A combination with no row fails with the
//! lookup's `ERROR` line. The name a line of [`combinations_listed`] gives must be the name of the
//! types it runs ([`name_of`]), so a combination cannot run under another's row.
//!
//! The entries of `solver::problem::COMBINATIONS` are run against their rows by four test files,
//! split by the system whose type's name starts each entry's ([`RUNNERS`]):
//! `advection_reference.rs` runs linear advection's, `burgers_reference.rs` Burgers', this file
//! those of the Euler equations, and `shallow_water_reference.rs` those of the shallow water
//! equations. [`every_entry_of_combinations_is_run_against_its_row`] fails
//! unless each entry of `COMBINATIONS` starts with the name of exactly one system of [`RUNNERS`],
//! the list holds each Euler entry once and no other type, and each of its lines has a row in
//! `reference::combinations::TABLE` (ADR-0042, point 1). A row with no combination does not
//! fail: a reference lands before the feature it tests.
//! [`every_euler_combination_passes_the_checks_of_its_row`] names M2's twenty-one combinations
//! from the plan's components, fails if one is missing or if the list holds another, and runs
//! the checks of every line through one `match` arm per type name in [`run_against_its_row`], so
//! a line with no arm fails. As `burgers_reference.rs` does, it runs each line once,
//! [`LINES_PER_THREAD`] lines to a thread, all threads at once, to keep the suite short.

use core::any;
use core::marker::PhantomData;
use std::{panic, thread};

use base::index::{CellCount, CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::coordinates::Cartesian;
use kernels::euler::hllc::Hllc;
use kernels::euler::{Euler, EulerConserved, EulerParameters, EulerPrimitive};
use kernels::integrator::{FORWARD_EULER, SSP_RK2, SSP_RK3, Table};
use kernels::limiter::{Minmod, MonotonizedCentral, VanLeer};
use kernels::reconstruct::{DonorCell, Plm};
use kernels::riemann::{self, CheckedFlux, Hlle, LocalLaxFriedrichs};
use kernels::source::NoSource;
use mesh::block::BlockMut;
use reference::checks::run_euler_checks;
use reference::combinations::{self, Combination as CombinationName, TABLE};
use reference::contract::{self, Axis, EulerProblem, EulerScheme, EulerVariable};
use reference::euler::smooth::check_euler_smooth;
use reference::euler::{self, RiemannSolver, check_euler_exact};
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{
    Boundary, COMBINATIONS, Combination, EulerDonorCellHllc, EulerDonorCellHlle, EulerDonorCellLlf,
    EulerPlmMcHllcSspRk2, EulerPlmMcHllcSspRk3, EulerPlmMcHlleSspRk2, EulerPlmMcHlleSspRk3,
    EulerPlmMcLlfSspRk2, EulerPlmMcLlfSspRk3, EulerPlmMinmodHllcSspRk2, EulerPlmMinmodHllcSspRk3,
    EulerPlmMinmodHlleSspRk2, EulerPlmMinmodHlleSspRk3, EulerPlmMinmodLlfSspRk2,
    EulerPlmMinmodLlfSspRk3, EulerPlmVanLeerHllcSspRk2, EulerPlmVanLeerHllcSspRk3,
    EulerPlmVanLeerHlleSspRk2, EulerPlmVanLeerHlleSspRk3, EulerPlmVanLeerLlfSspRk2,
    EulerPlmVanLeerLlfSspRk3, Problem,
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

impl Named for Euler {
    const NAME: &'static str = "Euler";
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

impl Named for Cartesian {
    const NAME: &'static str = "Cartesian";
}

/// The boundaries of every row of this file, each of which every combination here allows
/// (`solver::problem::Combination::BOUNDARIES`). A run has the one that its check asks for.
const BOUNDARIES: &str = "periodic and outflow";

/// This file, as [`RUNNERS`] names it.
const THIS_FILE: &str = "tests/euler_reference.rs";

/// The test files that run the entries of `solver::problem::COMBINATIONS` against their rows,
/// each with the name of the system whose combinations it runs: the last segment of the path of
/// the system's type, with which each of its combinations' type names starts. A new system's
/// combinations need a test file of their own and a line here and in the other files' copies.
const RUNNERS: [(&str, &str); 4] = [
    ("Advection", "tests/advection_reference.rs"),
    ("Burgers", "tests/burgers_reference.rs"),
    ("Euler", THIS_FILE),
    ("ShallowWater", "tests/shallow_water_reference.rs"),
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
    C: Combination<System = Euler>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let name = CombinationName {
        system: Euler::NAME,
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

/// The ratio of specific heats γ.
const KEY_GAMMA: Key = Key {
    name: "euler.gamma",
    kind: Kind::Float,
    meaning: "the ratio of specific heats",
    defines_problem: true,
};

/// The solver's keys and γ.
const SCHEMA: [Key; 9] = [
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

/// The end time in each run's configuration. The checks end their runs at t = ½ at the latest,
/// before it, and step toward it with [`EulerScheme::step_toward`]; init reads this one only to
/// refuse a run that needs too many steps.
const END_TIME: f64 = 1.0;

/// The memory budget of each run: 128 KiB, which holds one block of the finest resolution.
///
/// The finest block, N = 256 with PLM's two ghost cells on each side, is 260 values of 8 bytes for
/// each of the five variables, and init needs 7 of them (the 4 register and flux pools and the 3
/// scratch arrays): 72 800 bytes. Init refuses a run whose block the budget does not hold, and says
/// how far to raise it. A budget far above that would be no safer: each pool would get slots that
/// init allocates and the run leaves free, since it takes one block.
const BUDGET_BYTES: u32 = 1 << 17;

/// Cell averages of the five variables along the active axis, those of a variable one after
/// another, in the order of [`EulerVariable::ALL`], which is the solver's.
type Rows = [Box<[f64]>; 5];

/// The Euler equations whose initial averages along the active axis come from a test.
#[derive(Debug)]
struct Averages<C> {
    /// The initial averages of each interior cell, in order along the active axis.
    averages: Rows,
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System = Euler>> Problem for Averages<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "averages";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(EulerParameters, ()), InitError> {
        let gamma = config.float(KEY_GAMMA.name);
        assert!(EulerParameters::accepts(gamma), "a test's gas has a γ in (1, 5/3], not {gamma}");
        Ok((EulerParameters::new(gamma), ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &EulerParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let layout = block.layout();
        assert_eq!(layout.variables().value(), 5, "the Euler equations have five variables");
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

/// A combination of the solver, run as a reference `EulerScheme`.
struct Adapter<C: Combination<System = Euler>> {
    /// The solver of the run.
    solver: Solver<Averages<C>>,
    /// The cell averages along the axis after the solver's last step, cell i at position i.
    averages: Rows,
}

impl<C: Combination<System = Euler>> Adapter<C> {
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
    /// The ratio of specific heats γ.
    gamma: f64,
    /// The boundary at both ends of the axis.
    boundary: Boundary,
}

impl Setup {
    /// The setup of a check's `problem`.
    fn of_problem(problem: &EulerProblem<'_>) -> Self {
        let boundary = match problem.boundary() {
            contract::Boundary::Periodic => Boundary::Periodic,
            contract::Boundary::Outflow => Boundary::Outflow,
        };
        assert!(problem.cells().value() > 1, "a run has an active axis");
        Self {
            axis: problem.axis(),
            cells: problem.cells(),
            courant: problem.courant(),
            gamma: problem.gamma(),
            boundary,
        }
    }

    /// Initialises a solver of the combination `C` with the initial `averages`.
    fn init<C>(&self, averages: Rows) -> Result<Solver<Averages<C>>, InitError>
    where
        C: Combination<System = Euler>,
    {
        let Self { axis, cells, courant, gamma, boundary } = *self;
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
             [euler]\ngamma = {gamma:?}\n",
            boundary.name(),
        );
        let input = Input { file: "euler_reference.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SCHEMA).expect("the run's configuration parses");
        Solver::init(&config, Averages { averages, combination: PhantomData })
    }
}

impl<C: Combination<System = Euler>> EulerScheme for Adapter<C> {
    fn new(problem: &EulerProblem<'_>) -> Self {
        let initial = EulerVariable::ALL.map(|variable| problem.initial().averages(variable));
        let averages = initial.map(Box::from);
        let solver = Setup::of_problem(problem).init(averages).expect("the run initialises");
        let mut adapter = Self { solver, averages: initial.map(Box::from) };
        adapter.averages_read();
        for ((variable, read), set) in EulerVariable::ALL.iter().zip(&adapter.averages).zip(initial)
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

    fn cell_averages(&self, variable: EulerVariable) -> &[f64] {
        let mut rows = EulerVariable::ALL.into_iter().zip(&self.averages);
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
        let row = CellCount::from_usize(self.cell_averages(EulerVariable::Density).len());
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
    row.courant_limit
}

/// The Riemann solver that the table of combinations names `name`, which picks the error ceilings
/// of a row of the Euler equations.
fn riemann_solver_of(name: &str) -> RiemannSolver {
    let solvers = [
        (<LocalLaxFriedrichs as Named>::NAME, RiemannSolver::Llf),
        (<Hlle as Named>::NAME, RiemannSolver::Hlle),
        (<Hllc as Named>::NAME, RiemannSolver::Hllc),
    ];
    let mut found = solvers.iter().filter(|(named, _)| *named == name);
    let &(_, solver) = found.next().expect("an Euler row's Riemann solver is LLF, HLLE or HLLC");
    assert!(found.next().is_none(), "`{name}` names one Riemann solver");
    solver
}

/// Runs every check that the row of `name` declares on the solver's combination `C`, after
/// checking that `C` declares the row's Courant limit, and fails with one `ERROR` line per
/// failed check, or with the lookup's if `name` has no row. The checks are the row's generic and
/// boundary checks (`reference::euler::checks`), on `reference::euler::cases()`; its checks against
/// the exact Riemann solutions, outflow among them (`reference::euler::check_euler_exact`); and
/// those on the smooth waves (`reference::euler::smooth::check_euler_smooth`).
fn holds_on_its_row<C>(name: &CombinationName<'_>)
where
    C: Combination<System = Euler>,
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
    let checks = euler::checks(&properties);
    assert!(!checks.is_empty(), "{name}: its row selects generic and boundary checks");
    let report = run_euler_checks::<Adapter<C>>(&checks, &euler::cases());
    let exact = check_euler_exact::<Adapter<C>>(&properties);
    let solver = riemann_solver_of(name.riemann_solver);
    let smooth = check_euler_smooth::<Adapter<C>>(&properties, solver);
    let generic = report.failures().iter().map(ToString::to_string);
    let anchored = exact.iter().chain(&smooth).map(ToString::to_string);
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
    /// The last segment of the type's path, such as `EulerDonorCellHllc`.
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
    C: Combination<System = Euler>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let running = name_of::<C>();
    assert_eq!(name, running, "the list names {name} but runs {running}");
    let type_name = type_name_of::<C>();
    let system = type_name_of::<Euler>();
    assert!(type_name.starts_with(system), "`{type_name}` starts with its system's `{system}`");
    Listed { type_name, name }
}

/// The name in the table of combinations of the Euler equations with `reconstruction`,
/// `riemann_solver` and `integrator`, in Cartesian coordinates with periodic or outflow boundaries.
/// Each component must be spelt as its type names it, so that a misspelt one fails here, in its own
/// slot, and not later as a combination that is not listed.
fn euler(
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
        [<LocalLaxFriedrichs as Named>::NAME, <Hlle as Named>::NAME, <Hllc as Named>::NAME];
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
        system: Euler::NAME,
        reconstruction,
        riemann_solver,
        integrator,
        coordinates: <Cartesian as Named>::NAME,
        boundaries: BOUNDARIES,
    }
}

/// Every combination that a test here runs, one line per Euler entry of
/// `solver::problem::COMBINATIONS`. A new line needs an arm in the `match` of
/// [`run_against_its_row`], which runs it.
fn combinations_listed() -> [Listed; 21] {
    let entries = [
        listed::<EulerDonorCellLlf>(euler("donor cell", "LLF", "forward Euler")),
        listed::<EulerDonorCellHlle>(euler("donor cell", "HLLE", "forward Euler")),
        listed::<EulerDonorCellHllc>(euler("donor cell", "HLLC", "forward Euler")),
        listed::<EulerPlmMinmodLlfSspRk2>(euler("PLM minmod", "LLF", "SSP-RK2")),
        listed::<EulerPlmMinmodLlfSspRk3>(euler("PLM minmod", "LLF", "SSP-RK3")),
        listed::<EulerPlmMinmodHlleSspRk2>(euler("PLM minmod", "HLLE", "SSP-RK2")),
        listed::<EulerPlmMinmodHlleSspRk3>(euler("PLM minmod", "HLLE", "SSP-RK3")),
        listed::<EulerPlmMinmodHllcSspRk2>(euler("PLM minmod", "HLLC", "SSP-RK2")),
        listed::<EulerPlmMinmodHllcSspRk3>(euler("PLM minmod", "HLLC", "SSP-RK3")),
        listed::<EulerPlmVanLeerLlfSspRk2>(euler("PLM van Leer", "LLF", "SSP-RK2")),
        listed::<EulerPlmVanLeerLlfSspRk3>(euler("PLM van Leer", "LLF", "SSP-RK3")),
        listed::<EulerPlmVanLeerHlleSspRk2>(euler("PLM van Leer", "HLLE", "SSP-RK2")),
        listed::<EulerPlmVanLeerHlleSspRk3>(euler("PLM van Leer", "HLLE", "SSP-RK3")),
        listed::<EulerPlmVanLeerHllcSspRk2>(euler("PLM van Leer", "HLLC", "SSP-RK2")),
        listed::<EulerPlmVanLeerHllcSspRk3>(euler("PLM van Leer", "HLLC", "SSP-RK3")),
        listed::<EulerPlmMcLlfSspRk2>(euler("PLM MC", "LLF", "SSP-RK2")),
        listed::<EulerPlmMcLlfSspRk3>(euler("PLM MC", "LLF", "SSP-RK3")),
        listed::<EulerPlmMcHlleSspRk2>(euler("PLM MC", "HLLE", "SSP-RK2")),
        listed::<EulerPlmMcHlleSspRk3>(euler("PLM MC", "HLLE", "SSP-RK3")),
        listed::<EulerPlmMcHllcSspRk2>(euler("PLM MC", "HLLC", "SSP-RK2")),
        listed::<EulerPlmMcHllcSspRk3>(euler("PLM MC", "HLLC", "SSP-RK3")),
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
// `every_euler_combination_passes_the_checks_of_its_row` runs every line against its row, so this
// test does not run them again. A row may wait for its combination, since a reference lands first.
// Method: give each entry its one test file of `RUNNERS`, by the system's name that starts it; find
// each of this file's entries once among the type names of `combinations_listed`, and the others'
// never; find each listed type among the entries; and look each listed name up in
// `reference::combinations`.
#[test]
fn every_entry_of_combinations_is_run_against_its_row() {
    let system = type_name_of::<Euler>();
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
    assert_eq!(name.system, Euler::NAME, "`{type_name}` runs the Euler equations");
    match *type_name {
        "EulerDonorCellLlf" => holds_on_its_row::<EulerDonorCellLlf>(name),
        "EulerDonorCellHlle" => holds_on_its_row::<EulerDonorCellHlle>(name),
        "EulerDonorCellHllc" => holds_on_its_row::<EulerDonorCellHllc>(name),
        "EulerPlmMinmodLlfSspRk2" => holds_on_its_row::<EulerPlmMinmodLlfSspRk2>(name),
        "EulerPlmMinmodLlfSspRk3" => holds_on_its_row::<EulerPlmMinmodLlfSspRk3>(name),
        "EulerPlmMinmodHlleSspRk2" => holds_on_its_row::<EulerPlmMinmodHlleSspRk2>(name),
        "EulerPlmMinmodHlleSspRk3" => holds_on_its_row::<EulerPlmMinmodHlleSspRk3>(name),
        "EulerPlmMinmodHllcSspRk2" => holds_on_its_row::<EulerPlmMinmodHllcSspRk2>(name),
        "EulerPlmMinmodHllcSspRk3" => holds_on_its_row::<EulerPlmMinmodHllcSspRk3>(name),
        "EulerPlmVanLeerLlfSspRk2" => holds_on_its_row::<EulerPlmVanLeerLlfSspRk2>(name),
        "EulerPlmVanLeerLlfSspRk3" => holds_on_its_row::<EulerPlmVanLeerLlfSspRk3>(name),
        "EulerPlmVanLeerHlleSspRk2" => holds_on_its_row::<EulerPlmVanLeerHlleSspRk2>(name),
        "EulerPlmVanLeerHlleSspRk3" => holds_on_its_row::<EulerPlmVanLeerHlleSspRk3>(name),
        "EulerPlmVanLeerHllcSspRk2" => holds_on_its_row::<EulerPlmVanLeerHllcSspRk2>(name),
        "EulerPlmVanLeerHllcSspRk3" => holds_on_its_row::<EulerPlmVanLeerHllcSspRk3>(name),
        "EulerPlmMcLlfSspRk2" => holds_on_its_row::<EulerPlmMcLlfSspRk2>(name),
        "EulerPlmMcLlfSspRk3" => holds_on_its_row::<EulerPlmMcLlfSspRk3>(name),
        "EulerPlmMcHlleSspRk2" => holds_on_its_row::<EulerPlmMcHlleSspRk2>(name),
        "EulerPlmMcHlleSspRk3" => holds_on_its_row::<EulerPlmMcHlleSspRk3>(name),
        "EulerPlmMcHllcSspRk2" => holds_on_its_row::<EulerPlmMcHllcSspRk2>(name),
        "EulerPlmMcHllcSspRk3" => holds_on_its_row::<EulerPlmMcHllcSspRk3>(name),
        unmatched => panic!(
            "no arm of the `match` of `run_against_its_row` runs `{unmatched}`: add one that \
             calls `holds_on_its_row::<{unmatched}>` (ADR-0042, point 1)"
        ),
    }
}

/// The reconstructions of M2's PLM rows, spelt as in the table of combinations.
const PLM_RECONSTRUCTIONS: [&str; 3] = ["PLM minmod", "PLM van Leer", "PLM MC"];

/// The Riemann solvers of M2's rows: M0b's two and HLLC.
const RIEMANN_SOLVERS: [&str; 3] = ["LLF", "HLLE", "HLLC"];

/// The integrators of M2's PLM rows.
const PLM_INTEGRATORS: [&str; 2] = ["SSP-RK2", "SSP-RK3"];

/// The names of the twenty-one combinations that M2 adds for the Euler equations, as the M2 plan
/// decides them (`docs/exec-plans/active/m2-euler/plan.md`, `m2-reference-rows`): donor cell under
/// forward Euler, and every PLM reconstruction under each SSP integrator, each with LLF, HLLE and
/// HLLC.
fn m2_names() -> Vec<CombinationName<'static>> {
    let mut names: Vec<CombinationName<'static>> = RIEMANN_SOLVERS
        .into_iter()
        .map(|riemann_solver| euler("donor cell", riemann_solver, "forward Euler"))
        .collect();
    for reconstruction in PLM_RECONSTRUCTIONS {
        let pairs = RIEMANN_SOLVERS.into_iter().flat_map(|riemann_solver| {
            PLM_INTEGRATORS.map(|integrator| (riemann_solver, integrator))
        });
        for (riemann_solver, integrator) in pairs {
            names.push(euler(reconstruction, riemann_solver, integrator));
        }
    }
    assert_eq!(names.len(), 21, "three donor-cell combinations and eighteen PLM combinations");
    for (position, name) in names.iter().enumerate() {
        assert!(!names.iter().take(position).any(|earlier| earlier == name), "{name} is once");
    }
    names
}

// Goal: every combination that M2 adds for the Euler equations is a combination of the solver,
// declares the Courant limit of its row, and passes every check that its row in
// `reference::combinations` selects, run on the real `Solver` (the M2 plan, `m2-combinations`)
// (invariants tier, symmetry tier, determinism tier, convergence tier and exact-solution tier).
// Unlike `every_entry_of_combinations_is_run_against_its_row`, which lets a row wait for its
// combination, this fails if one of M2's is missing. No row claims monotone or TVD, which are
// properties of scalar laws; every row has both boundaries, so its translation invariance runs on
// periodic data and its outflow check on Sod's problem and its mirror image; and every row runs the
// checks against the exact solutions: moved correctly, the shock position, and the order and the
// error ceilings on the smooth waves. This is the test that runs the lines of
// `combinations_listed`, which `every_entry_of_combinations_is_run_against_its_row` counts on.
// Method: build the twenty-one names from the plan's components, apart from `combinations_listed`
// and the table; find each once among the listed lines, which hold no other; and run the checks of
// every line's row through `run_against_its_row`, `LINES_PER_THREAD` lines to a thread, at the
// ν = 0.45 of `reference::thresholds::COURANT_NUMBER`, below every row's limit.
#[test]
fn every_euler_combination_passes_the_checks_of_its_row() {
    let entries = combinations_listed();
    let names = m2_names();
    for name in &names {
        let mut found = entries.iter().filter(|entry| entry.name == *name);
        assert!(
            found.next().is_some(),
            "M2's combination {name} is not listed: add its type to \
             `solver::problem::COMBINATIONS`, a line to `combinations_listed` and an arm to \
             `run_against_its_row`"
        );
        assert!(found.next().is_none(), "{name} has one line in the list");
    }
    assert_eq!(names.len(), entries.len(), "every listed combination is one of M2's");
    run_each_against_its_row(&entries);
}

/// The lines of [`combinations_listed`] that each thread of [`run_each_against_its_row`] runs,
/// one after another: three, so seven threads. A line's runs share nothing with another line's,
/// and each is deterministic, so the threads change the suite's time and none of its results.
const LINES_PER_THREAD: usize = 3;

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

/// The density above which [`Draining`] takes energy out of the gas.
const DRAINED_ABOVE: f64 = 1.5;

/// The energy flux that [`Draining`] adds at a face whose left state is denser than that.
const DRAIN: f64 = 16.0;

/// HLLE, with [`DRAIN`] added to the energy flux at each face whose left state is denser than
/// [`DRAINED_ABOVE`]. It stands in for a scheme whose step leaves a negative pressure. The flag is
/// HLLE's, of the flux without the drain.
#[derive(Debug)]
struct Draining;

impl riemann::RiemannSolver<Euler> for Draining {
    fn flux(
        left: EulerPrimitive,
        right: EulerPrimitive,
        parameters: &EulerParameters,
    ) -> CheckedFlux<EulerConserved> {
        let CheckedFlux { flux, checks_pass } =
            <Hlle as riemann::RiemannSolver<Euler>>::flux(left, right, parameters);
        let drain = if left.density > DRAINED_ABOVE { DRAIN } else { 0.0 };
        assert!(drain >= 0.0, "energy leaves the dense cell");
        assert!(flux.energy.is_finite(), "HLLE's energy flux is finite");
        CheckedFlux { flux: EulerConserved { energy: flux.energy + drain, ..flux }, checks_pass }
    }
}

/// Donor cell, [`Draining`] and forward Euler over the Euler equations.
#[derive(Debug)]
struct DonorCellDraining;

impl Combination for DonorCellDraining {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = Draining;
    type Source = NoSource;
    type System = Euler;

    const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
    /// That of donor cell under forward Euler.
    const COURANT_MAX: f64 = 1.0;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// The setup of the runs of [`gas_at_rest`]: four cells along x at ν = ¼, periodic, with γ = 7/5.
const AT_REST: Setup = Setup {
    axis: Axis::AlongX,
    cells: CellCount::new(4),
    courant: 0.25,
    gamma: 1.4,
    boundary: Boundary::Periodic,
};

/// Four cells of a gas at rest, of density 1 but 2 in the third cell, whose energy is `energy`
/// there and 2.5 elsewhere, which is a pressure of 1.
fn gas_at_rest(energy: f64) -> Rows {
    assert!(energy.is_finite(), "the state is finite: {energy}");
    let still = || Box::from([0.0; 4]);
    let density: Box<[f64]> = Box::from([1.0, 1.0, 2.0, 1.0]);
    assert_eq!(density.len(), AT_REST.cells.to_usize(), "an average per cell");
    [density, still(), still(), still(), Box::from([2.5, 2.5, energy, 2.5])]
}

// Goal: a state with a negative pressure at the start of a step is refused with an error that names
// its block, cell and variable, and the solver stays as it was: nothing raises the pressure (no
// tier: a refusal, not a result of the scheme). Method: a gas at rest whose third cell is twice as
// dense as the others, under HLLE with an energy flux of 16 added at that cell's upper face. The
// backstop accepts the first step's state. That step has Δt/Δx = ν/c with c = √1.4 the largest
// sound speed, about 0.21, so it takes about 3.4 out of the third cell's energy of 2.5, and leaves
// the other cells' pressures positive: the forward-Euler step has one stage, so no stage converts
// what it leaves. The second step reads it.
#[test]
fn a_negative_pressure_is_refused_naming_its_cell() {
    let initialised = AT_REST.init::<DonorCellDraining>(gas_at_rest(2.5));
    let mut solver = initialised.expect("the gas at rest is admissible");
    let first = solver.step(END_TIME).expect("the first step reads an admissible state");
    assert!(first > 0.0, "the first step moves the time forward");
    let (steps, time) = (solver.steps(), solver.time());
    let error = solver.step(END_TIME).expect_err("the second step refuses the state it reads");
    assert_eq!(error.reason, StepReason::Inadmissible, "{}", error.message);
    let named = "block 0: the pressure of interior cell (2, 0, 0) is -";
    assert!(error.message.contains(named), "{}", error.message);
    assert_eq!(solver.steps(), steps, "the refused step is not counted");
    assert_eq!(solver.time().to_bits(), time.to_bits(), "the refused step moves no time");
}

/// The message of the panic at which the first step along `axis` of the combination `C` stops.
///
/// Four periodic cells of density 1e290 at γ = 7/5 hold a gas at rest of pressure 1e294, but for
/// the third, which has the pressure 1e304 and moves at −1e7 along the axis, 0.85 of its sound
/// speed. The density is that large so that the speeds, and with them the steps to [`END_TIME`],
/// stay within what init accepts.
fn overflow_message<C: Combination<System = Euler>>(axis: Axis) -> String {
    let (at_rest, moving) = (1.0e294 / 0.4, 1.0e304 / 0.4 + 0.5 * 1.0e304);
    let enthalpy: f64 = moving + 1.0e304;
    assert!(enthalpy.is_finite(), "the third cell's E + p is finite: {enthalpy:e}");
    assert!((1.0e7 * enthalpy).is_infinite(), "its energy flux is not: {enthalpy:e} · 1e7");
    let momentum = |along: Axis| {
        let third = if along == axis { -1.0e297 } else { 0.0 };
        Box::from([0.0, 0.0, third, 0.0])
    };
    let [along_x, along_y, along_z] = Axis::ALL.map(momentum);
    let energy = Box::from([at_rest, at_rest, moving, at_rest]);
    let averages: Rows = [Box::from([1.0e290; 4]), along_x, along_y, along_z, energy];
    let initialised = Setup { axis, ..AT_REST }.init::<C>(averages);
    let mut solver = initialised.expect("the averages are admissible");
    let stopped = panic::catch_unwind(panic::AssertUnwindSafe(|| solver.step(END_TIME)));
    let payload = stopped.expect_err("the step stops at the row's assertion");
    let message = payload.downcast_ref::<String>().expect("the assertion formats its message");
    assert!(!message.is_empty(), "the assertion has a message");
    message.clone()
}

// Goal: an admissible state with finite bounds on its waves, whose physical flux is too large for
// an `f64`, stops the run in every build at the row's assertion, with a message that names the cell
// and this cause, for LLF, HLLE and HLLC along each axis (no tier: a stop, not a result of the
// scheme). Method: the third cell's energy flux is u (E + p) = −1e7 · 4e304, which overflows, and
// every other cell's flux is finite. So the first face that overflows is the third cell's low face.
// - LLF and HLLE read the fluxes of both sides, so theirs overflows there.
// - HLLC reads that of the side that holds the face, which is the third cell's. With 0 for the
//   velocity on the left, S* = (p_R − p_L − m_R u_R) / (m_L − m_R), where p_R is above p_L, u_R is
//   negative and the masses swept are negative on the left and positive on the right. So the
//   numerator is positive, the denominator negative, and S* < 0.
#[test]
fn a_flux_too_large_for_an_f64_names_the_cell_and_the_cause() {
    let sweeps = [
        (Axis::AlongX, "in the AlongX sweep", "at the low face of cell (2, 0, 0)"),
        (Axis::AlongY, "in the AlongY sweep", "at the low face of cell (0, 2, 0)"),
        (Axis::AlongZ, "in the AlongZ sweep", "at the low face of cell (0, 0, 2)"),
    ];
    for (axis, sweep, cell) in sweeps {
        let messages = [
            ("LLF", overflow_message::<EulerDonorCellLlf>(axis)),
            ("HLLE", overflow_message::<EulerDonorCellHlle>(axis)),
            ("HLLC", overflow_message::<EulerDonorCellHllc>(axis)),
        ];
        for (solver, message) in messages {
            assert!(message.contains(sweep), "{solver}, the sweep: {message}");
            let cause = "the flux between the states on its two sides is not finite: a state or a \
                         speed there is too large for the flux to fit in an f64";
            assert!(message.contains(&format!("{cell}: {cause}")), "{solver}: {message}");
        }
    }
}

// Goal: init refuses initial conditions with a negative pressure, naming the block, the cell and
// the variable, before a kernel converts them (no tier: a refusal, not a result of the scheme).
// Method: the gas at rest with an energy of −2.5 in its third cell, so its pressure is
// 0.4 · −2.5 = −1, up to round-off, under a combination of the solver.
#[test]
fn initial_conditions_with_a_negative_pressure_are_refused_naming_the_cell() {
    let refused = AT_REST.init::<EulerDonorCellHllc>(gas_at_rest(-2.5));
    let error = refused.expect_err("init refuses the state");
    assert_eq!(error.reason, InitReason::Inadmissible, "{}", error.message);
    let named = "the initial conditions are not admissible: block 0: the pressure of interior \
                 cell (2, 0, 0) is -";
    assert!(error.message.starts_with(named), "{}", error.message);
}
