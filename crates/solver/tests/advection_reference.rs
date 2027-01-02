//! The solver's combinations against the advection reference suite (ADR-0007, ADR-0042).
//!
//! [`Adapter`] runs a combination of the solver as a `reference::contract::Scheme`: each run of a
//! check is a [`Solver`] of its own, set up from the check's problem through the configuration,
//! as a user's run would be. Each test below names its combinations and looks up each one's row
//! in `reference::combinations`, which declares what the combination claims; the checks follow
//! from that row, and this file declares nothing. A combination with no row fails with the lookup's
//! `ERROR` line. The name a test gives must be the name of the types it runs ([`name_of`]), so a
//! combination cannot run under another's row.
//!
//! The entries of `solver::problem::COMBINATIONS` are run against their rows by four test files,
//! split by the system whose type's name starts each entry's ([`RUNNERS`]): this file runs
//! linear advection's, `burgers_reference.rs` Burgers', `euler_reference.rs` those of the Euler
//! equations and `shallow_water_reference.rs` those of the shallow water equations.
//! [`combinations_listed`] lists every combination that a test here runs, and a test
//! fails unless each entry of `COMBINATIONS` starts with the name of exactly one system of
//! [`RUNNERS`], that list is the advection entries of `COMBINATIONS`, both ways, and each of its
//! lines has a row in `reference::combinations::TABLE` (ADR-0042, point 1). That test,
//! [`every_combination_of_the_solver_is_run_against_its_row`], also runs the checks of every
//! line itself, through one `match` arm per type name in [`run_against_its_row`], so a
//! combination is verified even if the test of its own is ignored; a line with no arm fails. A
//! row with no combination does not fail: a reference lands before the feature it tests, so a
//! row may wait for its combination. A test that runs a combination fails if the list does not
//! have it. [`every_m0b_combination_passes_the_checks_of_its_row`] names the thirteen
//! combinations of M0b from the plan's components and fails if one is missing.

use core::any;
use core::marker::PhantomData;

use base::index::{CellCount, CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use kernels::coordinates::Cartesian;
use kernels::integrator::{FORWARD_EULER, SSP_RK2, SSP_RK3};
use kernels::limiter::{Minmod, MonotonizedCentral, VanLeer};
use kernels::reconstruct::{DonorCell, Plm};
use kernels::riemann::{Hlle, LocalLaxFriedrichs};
use mesh::block::BlockMut;
use reference::advection::check_advection;
use reference::combinations::{self, Combination as CombinationName};
use reference::contract::{Axis, Problem as Run, Scheme};
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{
    AdvectionDonorCellHlle, AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2,
    AdvectionPlmMcHlleSspRk3, AdvectionPlmMcLlfSspRk2, AdvectionPlmMcLlfSspRk3,
    AdvectionPlmMinmodHlleSspRk2, AdvectionPlmMinmodHlleSspRk3, AdvectionPlmMinmodLlfSspRk2,
    AdvectionPlmMinmodLlfSspRk3, AdvectionPlmVanLeerHlleSspRk2, AdvectionPlmVanLeerHlleSspRk3,
    AdvectionPlmVanLeerLlfSspRk2, AdvectionPlmVanLeerLlfSspRk3, COMBINATIONS, Combination, Problem,
};
use solver::time_loop::{
    InitError, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT,
    KEY_END, KEY_RUN_DIRECTORY, SOLVER_KEYS, Solver,
};

/// The name of a component of a combination, as the table of combinations spells it.
trait Named {
    /// The component's name in `reference::combinations::Combination`.
    const NAME: &'static str;
}

impl Named for Advection {
    const NAME: &'static str = "advection";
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

impl Named for Cartesian {
    const NAME: &'static str = "Cartesian";
}

/// The boundaries of every run: the only ones that the combinations of this file allow
/// (`solver::problem::Combination::BOUNDARIES`).
const BOUNDARIES: &str = "periodic";

/// This file, as [`RUNNERS`] names it.
const THIS_FILE: &str = "tests/advection_reference.rs";

/// The test files that run the entries of `solver::problem::COMBINATIONS` against their rows,
/// each with the name of the system whose combinations it runs: the last segment of the path of
/// the system's type, with which each of its combinations' type names starts. A new system's
/// combinations need a test file of their own and a line here and in the other files' copies.
const RUNNERS: [(&str, &str); 4] = [
    ("Advection", THIS_FILE),
    ("Burgers", "tests/burgers_reference.rs"),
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
    C: Combination<System = Advection>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let name = CombinationName {
        system: Advection::NAME,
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

/// The end time in each run's configuration. The checks choose their own end times, all before
/// it, and pass them to [`Scheme::advance_to`]; init reads this one only to refuse a run that
/// needs too many steps.
const END_TIME: f64 = 1.0;

/// The memory budget of each run: 16 KiB, which holds one block of the finest resolution.
///
/// The finest block, N = 256 with PLM's two ghost cells on each side, is 260 values of 8 bytes,
/// and init needs 7 of them (the 4 register and flux pools and the 3 scratch arrays): 14 560
/// bytes. Init refuses a run whose block the budget does not hold, and says how far to raise it.
///
/// A budget far above that would be no safer: each pool gets a slot for every block its share
/// holds, and a budget of 1 MiB would give a run of N = 32 about 910 (PLM) to 960 (donor cell)
/// slots per pool, allocated at init and left free, since the run takes one block.
const BUDGET_BYTES: u32 = 1 << 14;

/// Linear advection whose initial averages along the active axis come from a check.
#[derive(Debug)]
struct Averages<C> {
    /// The initial average of each interior cell, in order along the active axis.
    averages: Box<[f64]>,
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System = Advection>> Problem for Averages<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "averages";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        let keys = [KEY_VELOCITY_X, KEY_VELOCITY_Y, KEY_VELOCITY_Z];
        let velocity = keys.map(|key| config.float(key.name));
        assert!(velocity.iter().all(|component| component.is_finite()), "a finite velocity");
        let moving = velocity.iter().filter(|component| **component != 0.0).count();
        assert_eq!(moving, 1, "the velocity lies along one axis: {velocity:?}");
        Ok((AdvectionParameters { velocity }, ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &AdvectionParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let layout = block.layout();
        assert_eq!(layout.variables().value(), 1, "advection has one variable");
        let extents = layout.shape().extents();
        let rows = block.state_mut();
        let mut averages = self.averages.iter();
        for (position, cell) in interior_cells(extents) {
            let mut row = CellSliceMut::new(rows.row_mut(ADVECTED, position));
            row[cell] = *averages.next().expect("an initial average per interior cell");
        }
        assert!(averages.next().is_none(), "every initial average is used");
    }
}

/// The one variable of linear advection: the scalar u.
const ADVECTED: VariableIndex = VariableIndex::new(0);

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

/// A combination of the solver, run as a reference `Scheme`.
struct Adapter<C: Combination<System = Advection>> {
    /// The solver of the run.
    solver: Solver<Averages<C>>,
    /// The cell averages along the axis when the solver last advanced, cell i at position i.
    averages: Box<[f64]>,
}

impl<C: Combination<System = Advection>> Adapter<C> {
    /// Copies the solver's interior averages into [`Adapter::averages`], in order along the
    /// axis. That is their memory order only in a 1D block, so there must be one.
    fn averages_read(&mut self) {
        assert_eq!(self.solver.blocks().count(), 1, "the run is one block, read in memory order");
        let mut targets = self.averages.iter_mut();
        for (_, block) in self.solver.blocks() {
            let extents = block.layout().shape().extents();
            let rows = block.state();
            for (position, cell) in interior_cells(extents) {
                let row = CellSlice::new(rows.row(ADVECTED, position));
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

/// The configuration of `run`: its cells and velocity along its axis, one cell and no velocity
/// along the others, and its Courant number.
fn configuration(run: &Run<'_>) -> String {
    let cells = run.cells().value();
    assert!(cells > 1, "a run has an active axis");
    let active = Axis::ALL.map(|axis| axis == run.axis());
    let [cells_x, cells_y, cells_z] = active.map(|is_active| if is_active { cells } else { 1 });
    let [speed_x, speed_y, speed_z] =
        active.map(|is_active| if is_active { run.speed() } else { 0.0 });
    format!(
        "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\
         boundary = \"periodic\"\n\n\
         [time]\ncourant = {:?}\nend = {END_TIME:?}\n\n[memory]\nbudget_bytes = {BUDGET_BYTES}\n\n\
         [run]\ndirectory = \".\"\n\n[advection]\nvelocity_x = {speed_x:?}\n\
         velocity_y = {speed_y:?}\nvelocity_z = {speed_z:?}\n",
        run.courant(),
    )
}

impl<C: Combination<System = Advection>> Scheme for Adapter<C> {
    fn new(problem: &Run<'_>) -> Self {
        let text = configuration(problem);
        let input = Input { file: "advection_reference.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SCHEMA).expect("the run's configuration parses");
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

    fn advance_to(&mut self, time: f64) {
        let (steps, start) = (self.solver.steps().value(), self.solver.time());
        self.solver.advance_to(time).expect("the run advances");
        self.averages_read();
        let stepped = self.solver.steps().value() > steps;
        let later = time.to_bits() != start.to_bits();
        assert!(stepped || !later, "an advance to a later time {time} takes a step");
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

    fn wave_speed_max(&self) -> f64 {
        self.solver.signal_speed_max()
    }
}

/// Runs every check that the row of `name` declares on the solver's combination `C`, and fails
/// with one `ERROR` line per failed check, or with the lookup's if `name` has no row.
fn passes_the_checks_of_its_row<C>(name: &CombinationName<'_>)
where
    C: Combination<System = Advection>,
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
    let properties = match combinations::lookup(name) {
        Ok(properties) => properties,
        Err(missing) => panic!("{missing}"),
    };
    check_advection::<Adapter<C>>(&properties).assert_passed();
}

// Goal: M0's combination (linear advection, donor cell, LLF, forward Euler, Cartesian, periodic)
// passes every check that its row in `reference::combinations` selects, run on the real `Solver`.
// Its row claims formal order 1 and a monotone scheme: donor cell with the LLF flux is upwind,
// whose modified equation has the O(Δx) leading term D u_xx with D = |a| Δx (1 − ν)/2 (LeVeque, FVM
// §8.6), and which is a convex combination of old averages for ν ≤ 1 (FVM §4.4). Method: look the
// name up, then run `check_advection` with the row's properties through `Adapter`, at N = 32, 64
// and 128 with a = ±1, ν = 0.45. The checks cover the tiers of ADR-0007: invariants tier (finite
// values, conservation, step count, maximum principle, wave-speed bound); symmetry tier (mirror,
// rotation to y and z, translation invariance) and determinism tier (rerun), bitwise;
// exact-solution tier (the square pulse moved correctly, and across x = 0 for the periodic check);
// and convergence tier (on the smooth profile, the observed order at least 1 − δ and the error
// under its ceiling).
#[test]
fn donor_cell_llf_forward_euler_passes_the_checks_of_its_row() {
    let name = CombinationName {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    };
    passes_the_checks_of_its_row::<AdvectionDonorCellLlf>(&name);
}

/// A combination that a test here runs: the name of its type, as
/// `solver::problem::COMBINATIONS` spells it, and its name in the table of combinations.
#[derive(Clone, Copy, Debug)]
struct Listed {
    /// The last segment of the type's path, such as `AdvectionDonorCellLlf`.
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
    C: Combination<System = Advection>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let running = name_of::<C>();
    assert_eq!(name, running, "the list names {name} but runs {running}");
    let type_name = type_name_of::<C>();
    let system = type_name_of::<Advection>();
    assert!(type_name.starts_with(system), "`{type_name}` starts with its system's `{system}`");
    Listed { type_name, name }
}

/// The name in the table of combinations of linear advection with `reconstruction`,
/// `riemann_solver` and `integrator`, in Cartesian coordinates with periodic boundaries. Each
/// component must be spelt as its type names it, so that a misspelt one fails here, in its own
/// slot, and not later as a combination that is not listed.
fn advection(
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
    let riemann_solvers = [<LocalLaxFriedrichs as Named>::NAME, <Hlle as Named>::NAME];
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
        system: Advection::NAME,
        reconstruction,
        riemann_solver,
        integrator,
        coordinates: <Cartesian as Named>::NAME,
        boundaries: BOUNDARIES,
    }
}

/// Every combination that a test here runs, one line per entry of
/// `solver::problem::COMBINATIONS`. A new line needs an arm in the `match` of
/// [`run_against_its_row`], which runs it.
fn combinations_listed() -> [Listed; 14] {
    let entries = [
        listed::<AdvectionDonorCellLlf>(advection("donor cell", "LLF", "forward Euler")),
        listed::<AdvectionDonorCellHlle>(advection("donor cell", "HLLE", "forward Euler")),
        listed::<AdvectionPlmMinmodLlfSspRk2>(advection("PLM minmod", "LLF", "SSP-RK2")),
        listed::<AdvectionPlmMinmodLlfSspRk3>(advection("PLM minmod", "LLF", "SSP-RK3")),
        listed::<AdvectionPlmMinmodHlleSspRk2>(advection("PLM minmod", "HLLE", "SSP-RK2")),
        listed::<AdvectionPlmMinmodHlleSspRk3>(advection("PLM minmod", "HLLE", "SSP-RK3")),
        listed::<AdvectionPlmVanLeerLlfSspRk2>(advection("PLM van Leer", "LLF", "SSP-RK2")),
        listed::<AdvectionPlmVanLeerLlfSspRk3>(advection("PLM van Leer", "LLF", "SSP-RK3")),
        listed::<AdvectionPlmVanLeerHlleSspRk2>(advection("PLM van Leer", "HLLE", "SSP-RK2")),
        listed::<AdvectionPlmVanLeerHlleSspRk3>(advection("PLM van Leer", "HLLE", "SSP-RK3")),
        listed::<AdvectionPlmMcLlfSspRk2>(advection("PLM MC", "LLF", "SSP-RK2")),
        listed::<AdvectionPlmMcLlfSspRk3>(advection("PLM MC", "LLF", "SSP-RK3")),
        listed::<AdvectionPlmMcHlleSspRk2>(advection("PLM MC", "HLLE", "SSP-RK2")),
        listed::<AdvectionPlmMcHlleSspRk3>(advection("PLM MC", "HLLE", "SSP-RK3")),
    ];
    for (index, entry) in entries.iter().enumerate() {
        let repeated =
            entries.iter().take(index).any(|earlier| earlier.type_name == entry.type_name);
        assert!(!repeated, "`{}` has one line in the list", entry.type_name);
    }
    entries
}

// Goal: every combination of the solver is run against its row by exactly one of the four reference
// test files, so that a new combination of the solver cannot go unverified (ADR-0042, point 1), and
// the checks that the rows select hold (invariants tier, symmetry tier, determinism tier,
// convergence tier and exact-solution tier): an entry that no file runs fails. Every advection
// combination of the solver is listed here, has a row in the table, and is run against it by this
// test, whatever attributes the other tests carry. A row may wait for its combination, since a
// reference lands first. Method: give each entry of `solver::problem::COMBINATIONS` its one test
// file of `RUNNERS`, by the system's name that starts it; find each of this file's entries once
// among the type names of `combinations_listed`, and each of those among the entries; look each
// listed name up in `reference::combinations`; and run the checks of each listed combination
// through the arm of its type's name in `run_against_its_row`, which fails a name that no arm has.
#[test]
fn every_combination_of_the_solver_is_run_against_its_row() {
    let system = type_name_of::<Advection>();
    assert!(RUNNERS.contains(&(system, THIS_FILE)), "this file runs {system}'s combinations");
    let entries = combinations_listed();
    for type_name in COMBINATIONS {
        let runner = runner_of(type_name);
        let found = entries.iter().filter(|entry| entry.type_name == type_name).count();
        if runner != THIS_FILE {
            assert_eq!(found, 0, "`{type_name}` is {runner}'s to run, so not listed here");
            continue;
        }
        assert_eq!(
            found, 1,
            "`solver::problem::COMBINATIONS` lists `{type_name}`: give it one line in \
             `combinations_listed` and an arm in the `match` of `run_against_its_row`"
        );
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
        run_against_its_row(entry);
    }
}

/// Runs the checks of `entry`'s row on the combination whose type `entry` names, through one
/// `match` arm per type name, and fails a name that no arm has. A new line of
/// [`combinations_listed`] needs an arm here.
fn run_against_its_row(entry: &Listed) {
    let Listed { type_name, name } = entry;
    assert!(COMBINATIONS.contains(type_name), "`{type_name}` is a combination of the solver");
    assert_eq!(name.system, Advection::NAME, "`{type_name}` runs linear advection");
    match *type_name {
        "AdvectionDonorCellLlf" => passes_the_checks_of_its_row::<AdvectionDonorCellLlf>(name),
        "AdvectionDonorCellHlle" => passes_the_checks_of_its_row::<AdvectionDonorCellHlle>(name),
        "AdvectionPlmMinmodLlfSspRk2" => {
            passes_the_checks_of_its_row::<AdvectionPlmMinmodLlfSspRk2>(name);
        }
        "AdvectionPlmMinmodLlfSspRk3" => {
            passes_the_checks_of_its_row::<AdvectionPlmMinmodLlfSspRk3>(name);
        }
        "AdvectionPlmMinmodHlleSspRk2" => {
            passes_the_checks_of_its_row::<AdvectionPlmMinmodHlleSspRk2>(name);
        }
        "AdvectionPlmMinmodHlleSspRk3" => {
            passes_the_checks_of_its_row::<AdvectionPlmMinmodHlleSspRk3>(name);
        }
        "AdvectionPlmVanLeerLlfSspRk2" => {
            passes_the_checks_of_its_row::<AdvectionPlmVanLeerLlfSspRk2>(name);
        }
        "AdvectionPlmVanLeerLlfSspRk3" => {
            passes_the_checks_of_its_row::<AdvectionPlmVanLeerLlfSspRk3>(name);
        }
        "AdvectionPlmVanLeerHlleSspRk2" => {
            passes_the_checks_of_its_row::<AdvectionPlmVanLeerHlleSspRk2>(name);
        }
        "AdvectionPlmVanLeerHlleSspRk3" => {
            passes_the_checks_of_its_row::<AdvectionPlmVanLeerHlleSspRk3>(name);
        }
        "AdvectionPlmMcLlfSspRk2" => passes_the_checks_of_its_row::<AdvectionPlmMcLlfSspRk2>(name),
        "AdvectionPlmMcLlfSspRk3" => passes_the_checks_of_its_row::<AdvectionPlmMcLlfSspRk3>(name),
        "AdvectionPlmMcHlleSspRk2" => {
            passes_the_checks_of_its_row::<AdvectionPlmMcHlleSspRk2>(name);
        }
        "AdvectionPlmMcHlleSspRk3" => {
            passes_the_checks_of_its_row::<AdvectionPlmMcHlleSspRk3>(name);
        }
        unmatched => panic!(
            "no arm of the `match` of `run_against_its_row` runs `{unmatched}`: add one that \
             calls `passes_the_checks_of_its_row::<{unmatched}>` (ADR-0042, point 1)"
        ),
    }
}

/// The reconstructions of M0b's PLM rows, spelt as in the table of combinations.
const PLM_RECONSTRUCTIONS: [&str; 3] = ["PLM minmod", "PLM van Leer", "PLM MC"];

/// The Riemann solvers of M0b's PLM rows.
const PLM_RIEMANN_SOLVERS: [&str; 2] = ["LLF", "HLLE"];

/// The integrators of M0b's PLM rows.
const PLM_INTEGRATORS: [&str; 2] = ["SSP-RK2", "SSP-RK3"];

/// The names of the thirteen combinations that M0b adds, as open question 2 of the M0b plan
/// (`docs/exec-plans/active/m0b-higher-order/plan.md`) decides them, option (b): donor cell with
/// HLLE under forward Euler, and every PLM reconstruction with each Riemann solver under each
/// SSP integrator.
fn m0b_names() -> Vec<CombinationName<'static>> {
    let mut names = vec![advection("donor cell", "HLLE", "forward Euler")];
    for reconstruction in PLM_RECONSTRUCTIONS {
        let pairs = PLM_RIEMANN_SOLVERS.into_iter().flat_map(|riemann_solver| {
            PLM_INTEGRATORS.map(|integrator| (riemann_solver, integrator))
        });
        for (riemann_solver, integrator) in pairs {
            names.push(advection(reconstruction, riemann_solver, integrator));
        }
    }
    assert_eq!(names.len(), 13, "one donor-cell combination and twelve PLM combinations");
    names
}

// Goal: every combination that M0b adds is a combination of the solver and passes every check that
// its row in `reference::combinations` selects, run on the real `Solver` (the M0b plan,
// `m0b-combinations`) (invariants tier, symmetry tier, determinism tier, convergence tier and
// exact-solution tier). Unlike `every_combination_of_the_solver_is_run_against_its_row`, which lets
// a row wait for its combination, this fails if one of M0b's is missing. Donor cell with HLLE
// claims M0's row: order 1, monotone and TVD, since HLLE is the upwind flux for linear advection.
// Each PLM row claims order 2 (δ = 0.2 for minmod, 0.1 for van Leer and MC, on N = 64, 128 and
// 256), TVD and not monotone, with the error ceiling of its limiter and integrator. Method: build
// the thirteen names from the plan's components, apart from `combinations_listed` and the table;
// find each once among the listed entries; and run the checks of its row through
// `run_against_its_row`, at ν = 0.45 and a = ±1, as M0's test does.
#[test]
fn every_m0b_combination_passes_the_checks_of_its_row() {
    let entries = combinations_listed();
    let names = m0b_names();
    for name in &names {
        let mut found = entries.iter().filter(|entry| entry.name == *name);
        let Some(entry) = found.next() else {
            panic!(
                "M0b's combination {name} is not listed: add its type to \
                 `solver::problem::COMBINATIONS`, a line to `combinations_listed` and an arm to \
                 `run_against_its_row`"
            );
        };
        assert!(found.next().is_none(), "{name} has one line in the list");
        run_against_its_row(entry);
    }
}
