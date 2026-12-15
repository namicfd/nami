//! The solver's combinations against the advection reference suite (ADR-0007, ADR-0042).
//!
//! [`Adapter`] runs a combination of the solver as a `reference::contract::Scheme`: each run of a
//! check is a [`Solver`] of its own, set up from the check's problem through the configuration,
//! as a user's run would be. Each test below names one combination and looks up its row in
//! `reference::combinations`, which declares what the combination claims; the checks follow from
//! that row, and this file declares nothing. A combination with no row fails with the lookup's
//! `ERROR` line. The name a test gives must be the name of the types it runs ([`name_of`]), so a
//! combination cannot run under another's row.
//!
//! [`combinations_listed`] lists every combination that a test here runs, and a test fails
//! unless that list is `solver::problem::COMBINATIONS`, both ways, each of its lines has a row
//! in `reference::combinations::TABLE`, and a line of this file starts with
//! `passes_the_checks_of_its_row::<T>(` for each entry `T`, after its indentation
//! (ADR-0042, point 1). That reads text, not code: a line of a `/* .. */` comment or of a string
//! that starts so passes too. A row with no combination does not fail: a reference lands before the
//! feature it tests, so a row may wait for its combination. A test that runs a combination fails
//! if the list does not have it.

use core::any;
use core::marker::PhantomData;

use base::index::{CellCount, CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use kernels::coordinates::Cartesian;
use kernels::reconstruct::DonorCell;
use kernels::riemann::LocalLaxFriedrichs;
use mesh::block::BlockMut;
use reference::advection::check_advection;
use reference::combinations::{self, Combination as CombinationName};
use reference::contract::{Axis, Problem as Run, Scheme};
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{AdvectionDonorCellLlf, COMBINATIONS, Combination, Problem};
use solver::time_loop::{
    InitError, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT, KEY_END,
    KEY_OUTPUT_DIRECTORY, SOLVER_KEYS, Solver,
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

impl Named for LocalLaxFriedrichs {
    const NAME: &'static str = "LLF";
}

impl Named for Cartesian {
    const NAME: &'static str = "Cartesian";
}

/// The boundaries of every run: the solver fills ghost cells periodically and has no other
/// boundary condition (`solver::time_loop`).
const BOUNDARIES: &str = "periodic";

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
const KEY_VELOCITY_X: Key =
    Key { name: "advection.velocity_x", kind: Kind::Float, meaning: "the velocity along x" };

/// The velocity along y.
const KEY_VELOCITY_Y: Key =
    Key { name: "advection.velocity_y", kind: Kind::Float, meaning: "the velocity along y" };

/// The velocity along z.
const KEY_VELOCITY_Z: Key =
    Key { name: "advection.velocity_z", kind: Kind::Float, meaning: "the velocity along z" };

/// The solver's keys and the velocity.
const SCHEMA: [Key; 10] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_OUTPUT_DIRECTORY,
    KEY_VELOCITY_X,
    KEY_VELOCITY_Y,
    KEY_VELOCITY_Z,
];

const _: () = assert!(SCHEMA.len() == SOLVER_KEYS.len() + 3, "the schema adds the velocity");

/// The end time in each run's configuration. The checks choose their own end times, all before
/// it, and pass them to [`Scheme::advance_to`]; init reads this one only to refuse a run that
/// needs too many steps.
const END_TIME: f64 = 1.0;

/// The memory budget of each run: 1 MiB, far more than one block of the finest resolution.
const BUDGET_BYTES: u32 = 1 << 20;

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
        "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\n\
         [time]\ncourant = {:?}\nend = {END_TIME:?}\n\n[memory]\nbudget_bytes = {BUDGET_BYTES}\n\n\
         [output]\ndirectory = \".\"\n\n[advection]\nvelocity_x = {speed_x:?}\n\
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

// Goal: M0's combination (linear advection, donor cell, LLF, forward Euler, Cartesian,
// periodic) passes every check that its row in `reference::combinations` selects, run on the
// real `Solver`. Its row claims formal order 1 and a monotone scheme: donor cell with the LLF
// flux is upwind, whose modified equation has the O(Δx) leading term D u_xx with
// D = |a| Δx (1 − ν)/2 (LeVeque, FVM §8.6), and which is a convex combination of old averages
// for ν ≤ 1 (FVM §4.4). Method: look the name up, then run `check_advection` with the row's
// properties through `Adapter`, at N = 32, 64 and 128 with a = ±1, ν = 0.45. The checks cover
// the tiers of ADR-0007: invariants (finite values, conservation, step count, maximum
// principle, wave-speed bound); symmetry and determinism (rerun, mirror, rotation to y and z,
// translation invariance), bitwise; exact solutions (the square pulse moved correctly, and
// across x = 0 for the periodic check); and convergence order (on the smooth profile, the
// observed order at least 1 − δ and the error under its ceiling).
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

/// The combination `C` under `name`, which must be the name of the types it runs.
fn listed<C>(name: CombinationName<'static>) -> Listed
where
    C: Combination<System = Advection>,
    C::Reconstruction: Named,
    C::Riemann: Named,
    C::Coordinates: Named,
{
    let running = name_of::<C>();
    assert_eq!(name, running, "the list names {name} but runs {running}");
    Listed { type_name: type_name_of::<C>(), name }
}

/// Every combination that a test here runs, one line per entry of
/// `solver::problem::COMBINATIONS`. A new line needs a test of its own that runs it, as
/// [`donor_cell_llf_forward_euler_passes_the_checks_of_its_row`] does.
fn combinations_listed() -> [Listed; 1] {
    let donor_cell_llf = CombinationName {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    };
    let entries = [listed::<AdvectionDonorCellLlf>(donor_cell_llf)];
    for (index, entry) in entries.iter().enumerate() {
        let repeated =
            entries.iter().take(index).any(|earlier| earlier.type_name == entry.type_name);
        assert!(!repeated, "`{}` has one line in the list", entry.type_name);
    }
    entries
}

// Goal: every combination of the solver is listed here, has a row in the table, and is run
// against it, so that a new combination of the solver cannot go unverified (ADR-0042, point 1).
// A row may wait for its combination, since a reference lands first. Method: find each entry
// of `solver::problem::COMBINATIONS` once among the type names of `combinations_listed`, and
// each of those among the entries; look each listed name up in `reference::combinations`; and
// find, for each entry `T`, a line of this file's own text that starts with
// `passes_the_checks_of_its_row::<T>(` after its indentation, which a `//` comment cannot.
#[test]
fn every_combination_of_the_solver_is_run_against_its_row() {
    let entries = combinations_listed();
    let source = include_str!("advection_reference.rs");
    for type_name in COMBINATIONS {
        let found = entries.iter().filter(|entry| entry.type_name == type_name).count();
        assert_eq!(
            found, 1,
            "`solver::problem::COMBINATIONS` lists `{type_name}`: give it one line in \
             `combinations_listed` and a test that runs it, as \
             `donor_cell_llf_forward_euler_passes_the_checks_of_its_row` does"
        );
        let call = format!("passes_the_checks_of_its_row::<{type_name}>(");
        let is_run = source.lines().any(|line| line.trim_start().starts_with(&call));
        assert!(
            is_run,
            "no test here runs `{type_name}`: give it a test whose line starts with `{call}`, as \
             `donor_cell_llf_forward_euler_passes_the_checks_of_its_row` does (ADR-0042, point 1)"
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
    }
}
