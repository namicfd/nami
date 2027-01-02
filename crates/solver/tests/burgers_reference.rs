//! The solver's Burgers combinations against the Burgers reference suite (ADR-0007, ADR-0042), and
//! the stop at a flux too large for an `f64`.
//!
//! [`Adapter`] runs a combination of the solver as a `reference::contract::BurgersScheme`: each
//! run of a check is a [`Solver`] of its own, set up from the check's problem through the
//! configuration, as a user's run would be, and driven one `Solver::step` at a time, so that the
//! checks read its averages before each step. Each test below names its combinations and looks
//! up each one's row in `reference::combinations`, which declares what the combination claims
//! and the Courant number up to which it claims it; the checks follow from that row, and this
//! file declares nothing. A combination with no row fails with the lookup's `ERROR` line. The
//! name a test gives must be the name of the types it runs ([`name_of`]), so a combination cannot
//! run under another's row.
//!
//! The entries of `solver::problem::COMBINATIONS` are run against their rows by four test files,
//! split by the system whose type's name starts each entry's ([`RUNNERS`]):
//! `advection_reference.rs` runs linear advection's, this file Burgers', `euler_reference.rs` those
//! of the Euler equations, and `shallow_water_reference.rs` those of the shallow water
//! equations.
//! [`combinations_listed`] lists every combination that a test here runs, and
//! [`every_entry_of_combinations_is_run_against_its_row`] fails unless each entry of
//! `COMBINATIONS` starts with the name of exactly one system of [`RUNNERS`], the list holds each
//! Burgers entry once and no other type, and each of its lines has a row in
//! `reference::combinations::TABLE` (ADR-0042, point 1). A row with no combination does not
//! fail: a reference lands before the feature it tests.
//! [`every_burgers_combination_passes_the_checks_of_its_row`] names M1's twenty-one combinations
//! from the plan's components, fails if one is missing or if the list holds another, and runs
//! the checks of every line through one `match` arm per type name in [`run_against_its_row`], so
//! a line with no arm fails.
//!
//! Unlike `advection_reference.rs`, whose listing test runs its lines too, this file runs each
//! line once, [`LINES_PER_THREAD`] lines to a thread, all threads at once, to keep the suite short.

use core::any;
use core::marker::PhantomData;
use std::{panic, thread};

use base::index::{CellCount, CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::burgers::{Burgers, BurgersParameters, ExactBurgers};
use kernels::coordinates::Cartesian;
use kernels::integrator::{FORWARD_EULER, SSP_RK2, SSP_RK3};
use kernels::limiter::{Minmod, MonotonizedCentral, VanLeer};
use kernels::reconstruct::{DonorCell, Plm};
use kernels::riemann::{Hlle, LocalLaxFriedrichs};
use mesh::block::BlockMut;
use reference::burgers::{self, RiemannSolver, check_burgers_exact};
use reference::checks::run_burgers_checks;
use reference::combinations::{self, Combination as CombinationName, TABLE};
use reference::contract::{Axis, BurgersProblem, BurgersScheme};
use solver::config::{Config, Input, Key};
use solver::problem::{
    BurgersDonorCellExact, BurgersDonorCellHlle, BurgersDonorCellLlf, BurgersPlmMcExactSspRk2,
    BurgersPlmMcExactSspRk3, BurgersPlmMcHlleSspRk2, BurgersPlmMcHlleSspRk3, BurgersPlmMcLlfSspRk2,
    BurgersPlmMcLlfSspRk3, BurgersPlmMinmodExactSspRk2, BurgersPlmMinmodExactSspRk3,
    BurgersPlmMinmodHlleSspRk2, BurgersPlmMinmodHlleSspRk3, BurgersPlmMinmodLlfSspRk2,
    BurgersPlmMinmodLlfSspRk3, BurgersPlmVanLeerExactSspRk2, BurgersPlmVanLeerExactSspRk3,
    BurgersPlmVanLeerHlleSspRk2, BurgersPlmVanLeerHlleSspRk3, BurgersPlmVanLeerLlfSspRk2,
    BurgersPlmVanLeerLlfSspRk3, COMBINATIONS, Combination, Problem,
};
use solver::time_loop::{InitError, SOLVER_KEYS, Solver};

/// The name of a component of a combination, as the table of combinations spells it.
trait Named {
    /// The component's name in `reference::combinations::Combination`.
    const NAME: &'static str;
}

impl Named for Burgers {
    const NAME: &'static str = "Burgers";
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

impl Named for ExactBurgers {
    const NAME: &'static str = "exact";
}

impl Named for Cartesian {
    const NAME: &'static str = "Cartesian";
}

/// The boundaries of every run: the only ones that the combinations of this file allow
/// (`solver::problem::Combination::BOUNDARIES`).
const BOUNDARIES: &str = "periodic";

/// This file, as [`RUNNERS`] names it.
const THIS_FILE: &str = "tests/burgers_reference.rs";

/// The test files that run the entries of `solver::problem::COMBINATIONS` against their rows,
/// each with the name of the system whose combinations it runs: the last segment of the path of
/// the system's type, with which each of its combinations' type names starts. A new system's
/// combinations need a test file of their own and a line here and in the other files' copies.
const RUNNERS: [(&str, &str); 4] = [
    ("Advection", "tests/advection_reference.rs"),
    ("Burgers", THIS_FILE),
    ("Euler", "tests/euler_reference.rs"),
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
    C: Combination<System = Burgers>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let name = CombinationName {
        system: Burgers::NAME,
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

/// The end time in each run's configuration. The checks end their runs at t = ¼, before it,
/// and step toward it with [`BurgersScheme::step_toward`]; init reads this one only to refuse a
/// run that needs too many steps.
const END_TIME: f64 = 1.0;

/// The memory budget of each run: 16 KiB, which holds one block of the finest resolution.
///
/// The finest block, N = 256 with PLM's two ghost cells on each side, is 260 values of 8 bytes,
/// and init needs 7 of them (the 4 register and flux pools and the 3 scratch arrays): 14 560
/// bytes. Init refuses a run whose block the budget does not hold, and says how far to raise it.
/// A budget far above that would be no safer: each pool would get slots that init allocates and
/// the run leaves free, since it takes one block (`advection_reference.rs`, whose runs share the
/// finest resolution).
const BUDGET_BYTES: u32 = 1 << 14;

/// Burgers' equation whose initial averages along the active axis come from a check.
#[derive(Debug)]
struct Averages<C> {
    /// The initial average of each interior cell, in order along the active axis.
    averages: Box<[f64]>,
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System = Burgers>> Problem for Averages<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "averages";
    /// Burgers' equation has no parameter, so the configuration has only the solver's keys.
    const SCHEMA: &'static [Key] = &SOLVER_KEYS;

    fn parameters(&self, _config: &Config) -> Result<(BurgersParameters, ()), InitError> {
        assert!(!self.averages.is_empty(), "a run has initial averages");
        let moving = self.averages.iter().any(|average| *average != 0.0);
        assert!(moving, "a check's run is not at rest, so it has a finite time step");
        Ok((BurgersParameters, ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &BurgersParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let layout = block.layout();
        assert_eq!(layout.variables().value(), 1, "Burgers' equation has one variable");
        let extents = layout.shape().extents();
        let rows = block.state_mut();
        let mut averages = self.averages.iter();
        for (position, cell) in interior_cells(extents) {
            let mut row = CellSliceMut::new(rows.row_mut(SCALAR, position));
            row[cell] = *averages.next().expect("an initial average per interior cell");
        }
        assert!(averages.next().is_none(), "every initial average is used");
    }
}

/// The one variable of Burgers' equation: the scalar u.
const SCALAR: VariableIndex = VariableIndex::new(0);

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

/// A combination of the solver, run as a reference `BurgersScheme`.
struct Adapter<C: Combination<System = Burgers>> {
    /// The solver of the run.
    solver: Solver<Averages<C>>,
    /// The cell averages along the axis after the solver's last step, cell i at position i.
    averages: Box<[f64]>,
}

impl<C: Combination<System = Burgers>> Adapter<C> {
    /// Copies the solver's interior averages into [`Adapter::averages`], in order along the
    /// axis. That is their memory order only in a 1D block, so there must be one.
    fn averages_read(&mut self) {
        assert_eq!(self.solver.blocks().count(), 1, "the run is one block, read in memory order");
        let mut targets = self.averages.iter_mut();
        for (_, block) in self.solver.blocks() {
            let extents = block.layout().shape().extents();
            let rows = block.state();
            for (position, cell) in interior_cells(extents) {
                let row = CellSlice::new(rows.row(SCALAR, position));
                *targets.next().expect("a place per cell along the axis") = row[cell];
            }
        }
        assert!(targets.next().is_none(), "every cell along the axis is read");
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

/// The configuration of `problem`: its cells along its axis, one cell along the others, and its
/// Courant number. Burgers' equation has no key of its own.
fn configuration(problem: &BurgersProblem<'_>) -> String {
    let cells = problem.cells().value();
    assert!(cells > 1, "a run has an active axis");
    let active = Axis::ALL.map(|axis| axis == problem.axis());
    let [cells_x, cells_y, cells_z] = active.map(|is_active| if is_active { cells } else { 1 });
    assert_eq!(cells_x * cells_y * cells_z, cells, "a 1D run has {cells} cells in all");
    format!(
        "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
         boundary = \"periodic\"\n\n\
         [time]\ncourant = {:?}\nend = {END_TIME:?}\n\n[memory]\nbudget_bytes = {BUDGET_BYTES}\n\n\
         [run]\ndirectory = \".\"\n",
        problem.courant(),
    )
}

impl<C: Combination<System = Burgers>> BurgersScheme for Adapter<C> {
    fn new(problem: &BurgersProblem<'_>) -> Self {
        let courant = problem.courant();
        assert!(courant <= C::COURANT_MAX, "a check's ν = {courant} keeps within the limit");
        let text = configuration(problem);
        let input = Input { file: "burgers_reference.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SOLVER_KEYS).expect("the run's configuration parses");
        let initial = problem.initial().averages();
        let averages = Averages { averages: initial.into(), combination: PhantomData };
        let solver = Solver::init(&config, averages).expect("the run initialises");
        let mut adapter = Self { solver, averages: initial.into() };
        adapter.averages_read();
        for (cell, (read, set)) in adapter.averages.iter().zip(initial).enumerate() {
            assert_eq!(
                read.to_bits(),
                set.to_bits(),
                "init sets the initial average of cell {cell}"
            );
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

    fn cell_averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        let mut blocks = self.solver.blocks();
        let (_, block) = blocks.next().expect("the run has a block");
        assert!(blocks.next().is_none(), "the run is one block");
        let cells = cells_along(block.layout().shape().extents(), axis);
        let row = CellCount::from_usize(self.averages.len());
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

/// The Riemann solver that the table of combinations names `name`, which picks a Burgers row's
/// measured order-2 ceiling.
fn riemann_solver_of(name: &str) -> RiemannSolver {
    let solvers = [
        (<LocalLaxFriedrichs as Named>::NAME, RiemannSolver::Llf),
        (<Hlle as Named>::NAME, RiemannSolver::Hlle),
        (<ExactBurgers as Named>::NAME, RiemannSolver::Exact),
    ];
    let mut found = solvers.iter().filter(|(named, _)| *named == name);
    let &(_, solver) = found.next().expect("a Burgers row's Riemann solver is LLF, HLLE or exact");
    assert!(found.next().is_none(), "`{name}` names one Riemann solver");
    solver
}

/// Runs every check that the row of `name` declares on the solver's combination `C`, after
/// checking that `C` declares the row's Courant limit, and fails with one `ERROR` line per
/// failed check, or with the lookup's if `name` has no row. The checks are the row's generic and
/// boundary checks (`reference::burgers::checks`), on `reference::burgers::cases()`, and its
/// checks against the exact solution (`reference::burgers::check_burgers_exact`).
fn holds_on_its_row<C>(name: &CombinationName<'_>)
where
    C: Combination<System = Burgers>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let running = name_of::<C>();
    assert_eq!(*name, running, "the test names {name} but runs {running}");
    let type_name = type_name_of::<C>();
    let is_listed = combinations_listed()
        .iter()
        .any(|entry| entry.type_name == type_name && entry.name == *name);
    assert!(is_listed, "`{type_name}` runs as {name}, but `combinations_listed` does not list it");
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
    let checks = burgers::checks(&properties);
    assert!(!checks.is_empty(), "{name}: its row selects generic and boundary checks");
    let report = run_burgers_checks::<Adapter<C>>(&checks, &burgers::cases());
    let solver = riemann_solver_of(name.riemann_solver);
    let exact = check_burgers_exact::<Adapter<C>>(&properties, solver);
    let generic = report.failures().iter().map(ToString::to_string);
    let lines: Vec<String> = generic.chain(exact.iter().map(ToString::to_string)).collect();
    for line in &lines {
        eprintln!("{line}");
    }
    assert!(lines.is_empty(), "{name}: {} reference checks failed", lines.len());
}

/// A combination that a test here runs: the name of its type, as
/// `solver::problem::COMBINATIONS` spells it, and its name in the table of combinations.
#[derive(Clone, Copy, Debug)]
struct Listed {
    /// The last segment of the type's path, such as `BurgersDonorCellExact`.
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
    C: Combination<System = Burgers>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let running = name_of::<C>();
    assert_eq!(name, running, "the list names {name} but runs {running}");
    let type_name = type_name_of::<C>();
    let system = type_name_of::<Burgers>();
    assert!(type_name.starts_with(system), "`{type_name}` starts with its system's `{system}`");
    Listed { type_name, name }
}

/// The name in the table of combinations of Burgers' equation with `reconstruction`,
/// `riemann_solver` and `integrator`, in Cartesian coordinates with periodic boundaries. Each
/// component must be spelt as its type names it, so that a misspelt one fails here, in its own
/// slot, and not later as a combination that is not listed.
fn burgers(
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
        [<LocalLaxFriedrichs as Named>::NAME, <Hlle as Named>::NAME, <ExactBurgers as Named>::NAME];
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
        system: Burgers::NAME,
        reconstruction,
        riemann_solver,
        integrator,
        coordinates: <Cartesian as Named>::NAME,
        boundaries: BOUNDARIES,
    }
}

/// Every combination that a test here runs, one line per Burgers entry of
/// `solver::problem::COMBINATIONS`. A new line needs an arm in the `match` of
/// [`run_against_its_row`], which runs it.
fn combinations_listed() -> [Listed; 21] {
    let entries = [
        listed::<BurgersDonorCellLlf>(burgers("donor cell", "LLF", "forward Euler")),
        listed::<BurgersDonorCellHlle>(burgers("donor cell", "HLLE", "forward Euler")),
        listed::<BurgersDonorCellExact>(burgers("donor cell", "exact", "forward Euler")),
        listed::<BurgersPlmMinmodLlfSspRk2>(burgers("PLM minmod", "LLF", "SSP-RK2")),
        listed::<BurgersPlmMinmodLlfSspRk3>(burgers("PLM minmod", "LLF", "SSP-RK3")),
        listed::<BurgersPlmMinmodHlleSspRk2>(burgers("PLM minmod", "HLLE", "SSP-RK2")),
        listed::<BurgersPlmMinmodHlleSspRk3>(burgers("PLM minmod", "HLLE", "SSP-RK3")),
        listed::<BurgersPlmMinmodExactSspRk2>(burgers("PLM minmod", "exact", "SSP-RK2")),
        listed::<BurgersPlmMinmodExactSspRk3>(burgers("PLM minmod", "exact", "SSP-RK3")),
        listed::<BurgersPlmVanLeerLlfSspRk2>(burgers("PLM van Leer", "LLF", "SSP-RK2")),
        listed::<BurgersPlmVanLeerLlfSspRk3>(burgers("PLM van Leer", "LLF", "SSP-RK3")),
        listed::<BurgersPlmVanLeerHlleSspRk2>(burgers("PLM van Leer", "HLLE", "SSP-RK2")),
        listed::<BurgersPlmVanLeerHlleSspRk3>(burgers("PLM van Leer", "HLLE", "SSP-RK3")),
        listed::<BurgersPlmVanLeerExactSspRk2>(burgers("PLM van Leer", "exact", "SSP-RK2")),
        listed::<BurgersPlmVanLeerExactSspRk3>(burgers("PLM van Leer", "exact", "SSP-RK3")),
        listed::<BurgersPlmMcLlfSspRk2>(burgers("PLM MC", "LLF", "SSP-RK2")),
        listed::<BurgersPlmMcLlfSspRk3>(burgers("PLM MC", "LLF", "SSP-RK3")),
        listed::<BurgersPlmMcHlleSspRk2>(burgers("PLM MC", "HLLE", "SSP-RK2")),
        listed::<BurgersPlmMcHlleSspRk3>(burgers("PLM MC", "HLLE", "SSP-RK3")),
        listed::<BurgersPlmMcExactSspRk2>(burgers("PLM MC", "exact", "SSP-RK2")),
        listed::<BurgersPlmMcExactSspRk3>(burgers("PLM MC", "exact", "SSP-RK3")),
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
// `every_burgers_combination_passes_the_checks_of_its_row` runs every line against its row, so this
// test does not run them again (module doc). A row may wait for its combination, since a reference
// lands first. Method: give each entry its one test file of `RUNNERS`, by the system's name that
// starts it; find each of this file's entries once among the type names of `combinations_listed`,
// and the others' never; find each listed type among the entries; and look each listed name up in
// `reference::combinations`.
#[test]
fn every_entry_of_combinations_is_run_against_its_row() {
    let system = type_name_of::<Burgers>();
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
    assert_eq!(name.system, Burgers::NAME, "`{type_name}` runs Burgers' equation");
    match *type_name {
        "BurgersDonorCellLlf" => holds_on_its_row::<BurgersDonorCellLlf>(name),
        "BurgersDonorCellHlle" => holds_on_its_row::<BurgersDonorCellHlle>(name),
        "BurgersDonorCellExact" => holds_on_its_row::<BurgersDonorCellExact>(name),
        "BurgersPlmMinmodLlfSspRk2" => holds_on_its_row::<BurgersPlmMinmodLlfSspRk2>(name),
        "BurgersPlmMinmodLlfSspRk3" => holds_on_its_row::<BurgersPlmMinmodLlfSspRk3>(name),
        "BurgersPlmMinmodHlleSspRk2" => holds_on_its_row::<BurgersPlmMinmodHlleSspRk2>(name),
        "BurgersPlmMinmodHlleSspRk3" => holds_on_its_row::<BurgersPlmMinmodHlleSspRk3>(name),
        "BurgersPlmMinmodExactSspRk2" => holds_on_its_row::<BurgersPlmMinmodExactSspRk2>(name),
        "BurgersPlmMinmodExactSspRk3" => holds_on_its_row::<BurgersPlmMinmodExactSspRk3>(name),
        "BurgersPlmVanLeerLlfSspRk2" => holds_on_its_row::<BurgersPlmVanLeerLlfSspRk2>(name),
        "BurgersPlmVanLeerLlfSspRk3" => holds_on_its_row::<BurgersPlmVanLeerLlfSspRk3>(name),
        "BurgersPlmVanLeerHlleSspRk2" => holds_on_its_row::<BurgersPlmVanLeerHlleSspRk2>(name),
        "BurgersPlmVanLeerHlleSspRk3" => holds_on_its_row::<BurgersPlmVanLeerHlleSspRk3>(name),
        "BurgersPlmVanLeerExactSspRk2" => holds_on_its_row::<BurgersPlmVanLeerExactSspRk2>(name),
        "BurgersPlmVanLeerExactSspRk3" => holds_on_its_row::<BurgersPlmVanLeerExactSspRk3>(name),
        "BurgersPlmMcLlfSspRk2" => holds_on_its_row::<BurgersPlmMcLlfSspRk2>(name),
        "BurgersPlmMcLlfSspRk3" => holds_on_its_row::<BurgersPlmMcLlfSspRk3>(name),
        "BurgersPlmMcHlleSspRk2" => holds_on_its_row::<BurgersPlmMcHlleSspRk2>(name),
        "BurgersPlmMcHlleSspRk3" => holds_on_its_row::<BurgersPlmMcHlleSspRk3>(name),
        "BurgersPlmMcExactSspRk2" => holds_on_its_row::<BurgersPlmMcExactSspRk2>(name),
        "BurgersPlmMcExactSspRk3" => holds_on_its_row::<BurgersPlmMcExactSspRk3>(name),
        unmatched => panic!(
            "no arm of the `match` of `run_against_its_row` runs `{unmatched}`: add one that \
             calls `holds_on_its_row::<{unmatched}>` (ADR-0042, point 1)"
        ),
    }
}

/// The reconstructions of M1's PLM rows, spelt as in the table of combinations.
const PLM_RECONSTRUCTIONS: [&str; 3] = ["PLM minmod", "PLM van Leer", "PLM MC"];

/// The Riemann solvers of M1's rows: M0b's two and the exact solver.
const RIEMANN_SOLVERS: [&str; 3] = ["LLF", "HLLE", "exact"];

/// The integrators of M1's PLM rows.
const PLM_INTEGRATORS: [&str; 2] = ["SSP-RK2", "SSP-RK3"];

/// The names of the twenty-one combinations that M1 adds for Burgers' equation, as decision 1
/// of the M1 plan (`docs/exec-plans/active/m1-burgers/plan.md`) decides them: donor cell under
/// forward Euler, and every PLM reconstruction under each SSP integrator, each with LLF, HLLE
/// and the exact Riemann solver.
fn m1_names() -> Vec<CombinationName<'static>> {
    let mut names: Vec<CombinationName<'static>> = RIEMANN_SOLVERS
        .into_iter()
        .map(|riemann_solver| burgers("donor cell", riemann_solver, "forward Euler"))
        .collect();
    for reconstruction in PLM_RECONSTRUCTIONS {
        let pairs = RIEMANN_SOLVERS.into_iter().flat_map(|riemann_solver| {
            PLM_INTEGRATORS.map(|integrator| (riemann_solver, integrator))
        });
        for (riemann_solver, integrator) in pairs {
            names.push(burgers(reconstruction, riemann_solver, integrator));
        }
    }
    assert_eq!(names.len(), 21, "three donor-cell combinations and eighteen PLM combinations");
    for (position, name) in names.iter().enumerate() {
        assert!(!names.iter().take(position).any(|earlier| earlier == name), "{name} is once");
    }
    names
}

// Goal: every combination that M1 adds for Burgers' equation is a combination of the solver,
// declares the Courant limit of its row, and passes every check that its row in
// `reference::combinations` selects, run on the real `Solver` (the M1 plan, `m1-combinations`)
// (invariants tier, symmetry tier, determinism tier, convergence tier and exact-solution tier).
// Unlike `every_entry_of_combinations_is_run_against_its_row`, which lets a row wait for its
// combination, this fails if one of M1's is missing. Each donor-cell row claims order 1, monotone
// and TVD, so the entropy check runs too; each PLM row claims order 2 and TVD, not monotone; every
// row is periodic, so its translation invariance runs, on the negated smooth data too; and every
// row runs the checks against the exact solution: moved correctly, the shock position, the
// transonic rarefaction, and the order and error ceiling on the smooth profile. This is the test
// that runs the lines of `combinations_listed`, which
// `every_entry_of_combinations_is_run_against_its_row` counts on. Method: build the twenty-one
// names from the plan's components, apart from `combinations_listed` and the table; find each once
// among the listed lines, which hold no other; and run the checks of every line's row through
// `run_against_its_row`, `LINES_PER_THREAD` lines to a thread, at the Burgers runs' ν = 3/10 of
// `reference::thresholds::BURGERS_COURANT_NUMBER`, below every row's limit.
#[test]
fn every_burgers_combination_passes_the_checks_of_its_row() {
    let entries = combinations_listed();
    let names = m1_names();
    for name in &names {
        let mut found = entries.iter().filter(|entry| entry.name == *name);
        assert!(
            found.next().is_some(),
            "M1's combination {name} is not listed: add its type to \
             `solver::problem::COMBINATIONS`, a line to `combinations_listed` and an arm to \
             `run_against_its_row`"
        );
        assert!(found.next().is_none(), "{name} has one line in the list");
    }
    assert_eq!(names.len(), entries.len(), "every listed combination is one of M1's");
    run_each_against_its_row(&entries);
}

/// The lines of [`combinations_listed`] that each thread of [`run_each_against_its_row`] runs,
/// one after another: three, so seven threads. A line's runs share nothing with another line's,
/// and each is deterministic, so the threads change the suite's time and none of its results.
/// The lines' work is uneven, and seven threads on the 5 vCPUs of a self-hosted CI runner
/// (`docs/operations/self-hosted-runners.md`) let the system share the cores among them.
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

/// The message of the panic at which the first step along `axis` of the combination `C` stops.
///
/// Four periodic cells hold 1, but for the third, which holds 1e200. The run ends at 1e-200, so
/// that its steps, of about 6e-202, are few enough for init.
fn overflow_message<C: Combination<System = Burgers>>(axis: Axis) -> String {
    let huge: f64 = 1.0e200;
    assert!((0.5 * (huge * huge)).is_infinite(), "the third cell's flux ½u² overflows");
    let [cells_x, cells_y, cells_z] = Axis::ALL.map(|other| if other == axis { 4 } else { 1 });
    let end = 1.0e-200;
    let text = format!(
        "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
         boundary = \"periodic\"\n\n[time]\ncourant = 0.25\nend = {end:?}\n\n\
         [memory]\nbudget_bytes = {BUDGET_BYTES}\n\n[run]\ndirectory = \".\"\n",
    );
    let input = Input { file: "burgers_reference.toml", text: &text, overrides: &[] };
    let config = Config::parse(input, &SOLVER_KEYS).expect("the run's configuration parses");
    let averages = Box::from([1.0, 1.0, huge, 1.0]);
    let problem = Averages::<C> { averages, combination: PhantomData };
    let mut solver = Solver::init(&config, problem).expect("the averages are finite");
    let stopped = panic::catch_unwind(panic::AssertUnwindSafe(|| solver.step(end)));
    let payload = stopped.expect_err("the step stops at the row's assertion");
    let message = payload.downcast_ref::<String>().expect("the assertion formats its message");
    assert!(!message.is_empty(), "the assertion has a message");
    message.clone()
}

// Goal: a state whose physical flux is too large for an `f64` stops the run in every build at the
// row's assertion, with a message that names the cell and this cause, for LLF, HLLE and the exact
// solver along each axis (no tier: a stop, not a result of the scheme). Method: the third cell
// holds 1e200, whose square overflows. The first face that reads it is its low face, a rarefaction
// from 1 to 1e200, where Godunov's flux is ½: the exact solver stops there too, since it reads the
// fluxes of both sides.
#[test]
fn a_flux_too_large_for_an_f64_names_the_cell_and_the_cause() {
    let sweeps = [
        (Axis::AlongX, "in the AlongX sweep", "at the low face of cell (2, 0, 0)"),
        (Axis::AlongY, "in the AlongY sweep", "at the low face of cell (0, 2, 0)"),
        (Axis::AlongZ, "in the AlongZ sweep", "at the low face of cell (0, 0, 2)"),
    ];
    for (axis, sweep, cell) in sweeps {
        let messages = [
            ("LLF", overflow_message::<BurgersDonorCellLlf>(axis)),
            ("HLLE", overflow_message::<BurgersDonorCellHlle>(axis)),
            ("exact", overflow_message::<BurgersDonorCellExact>(axis)),
        ];
        for (solver, message) in messages {
            assert!(message.contains(sweep), "{solver}, the sweep: {message}");
            let cause = "the flux between the states on its two sides is not finite: a state or a \
                         speed there is too large for the flux to fit in an f64";
            assert!(message.contains(&format!("{cell}: {cause}")), "{solver}: {message}");
        }
    }
}
