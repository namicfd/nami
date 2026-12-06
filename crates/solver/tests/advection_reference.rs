//! The solver's combinations against the advection reference suite (ADR-0007, ADR-0042).
//!
//! [`Adapter`] runs a combination of the solver as a `reference::contract::Scheme`: each run of a
//! check is a [`Solver`] of its own, set up from the check's problem through the configuration,
//! as a user's run would be. Each test below names one combination and looks up its row in
//! `reference::combinations`, which declares what the combination claims; the checks follow from
//! that row, and this file declares nothing. A combination with no row fails with the lookup's
//! `ERROR` line.

use core::marker::PhantomData;

use base::index::{CellIndex, CellSlice, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use mesh::block::BlockMut;
use reference::advection::check_advection;
use reference::combinations::{self, Combination as Row};
use reference::contract::{Axis, Problem as Run, Scheme};
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{AdvectionDonorCellLlf, Combination, Problem};
use solver::time_loop::{
    InitError, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT, KEY_END,
    KEY_OUTPUT_DIRECTORY, SOLVER_KEYS, Solver, schema_holds_solver_keys,
};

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

    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<AdvectionParameters, InitError> {
        let keys = [KEY_VELOCITY_X, KEY_VELOCITY_Y, KEY_VELOCITY_Z];
        let velocity = keys.map(|key| config.float(key.name));
        assert!(velocity.iter().all(|component| component.is_finite()), "a finite velocity");
        assert!(!self.averages.is_empty(), "a run has cells");
        Ok(AdvectionParameters { velocity })
    }

    fn initial_conditions(&self, _parameters: &AdvectionParameters, block: &mut BlockMut<'_>) {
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
    /// axis.
    fn averages_read(&mut self) {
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

/// The configuration of `run`: its cells and velocity along its axis, one cell and no velocity
/// along the others, and its Courant number.
fn configuration(run: &Run<'_>) -> String {
    let cells = run.cells().value();
    assert!(cells > 1, "a run has an active axis");
    let active = [Axis::AlongX, Axis::AlongY, Axis::AlongZ].map(|axis| axis == run.axis());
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
        assert!(schema_holds_solver_keys(&SCHEMA), "the schema lists the solver keys");
        let text = configuration(problem);
        let input = Input { file: "advection_reference.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, &SCHEMA).expect("the run's configuration parses");
        let initial = problem.initial().averages();
        let averages = Averages { averages: initial.into(), combination: PhantomData };
        let solver = Solver::init(&config, averages).expect("the run initialises");
        let mut adapter = Self { solver, averages: initial.into() };
        adapter.averages_read();
        assert_eq!(adapter.averages.as_ref(), initial, "init sets the initial averages");
        adapter
    }

    fn advance_to(&mut self, time: f64) {
        assert!(time >= self.solver.time(), "a run never goes back in time");
        self.solver.advance_to(time).expect("the run advances");
        self.averages_read();
        assert_eq!(self.solver.time().to_bits(), time.to_bits(), "the run reaches the time");
    }

    fn cell_averages(&self) -> &[f64] {
        &self.averages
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
fn passes_the_checks_of_its_row<C: Combination<System = Advection>>(name: &Row<'_>) {
    assert_eq!(C::INTEGRATOR.name(), name.integrator, "the name gives the integrator it runs");
    let properties = match combinations::lookup(name) {
        Ok(properties) => properties,
        Err(missing) => panic!("{missing}"),
    };
    check_advection::<Adapter<C>>(&properties).assert_passed();
}

/// M0's combination: linear advection, donor cell, LLF, forward Euler, Cartesian, periodic.
#[test]
fn donor_cell_llf_forward_euler_passes_the_checks_of_its_row() {
    let name = Row {
        system: "advection",
        reconstruction: "donor cell",
        riemann_solver: "LLF",
        integrator: "forward Euler",
        coordinates: "Cartesian",
        boundaries: "periodic",
    };
    passes_the_checks_of_its_row::<AdvectionDonorCellLlf>(&name);
}
