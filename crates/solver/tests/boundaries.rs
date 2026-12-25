//! The boundary condition of a run, `mesh.boundary`: init refuses one that the run's combination
//! does not allow, and a step fills the ghost cells of each face by its own
//! (`docs/exec-plans/active/m2-euler/plan.md`, `m2-boundaries`).

use core::marker::PhantomData;

use base::index::CellIndex;
use base::rows::{RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use kernels::coordinates::Cartesian;
use kernels::integrator::{FORWARD_EULER, Table};
use kernels::reconstruct::DonorCell;
use kernels::riemann::LocalLaxFriedrichs;
use kernels::source::NoSource;
use mesh::block::BlockMut;
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{AdvectionDonorCellLlf, Boundary, Combination, Problem};
use solver::time_loop::{
    InitError, InitReason, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z,
    KEY_COURANT, KEY_END, KEY_RUN_DIRECTORY, Solver,
};

/// The velocity along x, of either sign.
const KEY_VELOCITY: Key = Key {
    name: "advection.velocity",
    kind: Kind::Float,
    meaning: "the velocity along x",
    defines_problem: true,
};

/// The solver's keys and the velocity.
const SCHEMA: [Key; 9] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_VELOCITY,
];

/// The initial average of each cell: the two end cells differ, from each other and from the
/// cells next to them.
const AVERAGES: [f64; 4] = [1.0, 2.0, 3.0, 5.0];

/// [`AdvectionDonorCellLlf`], but for its boundaries: it allows every one of nami's.
#[derive(Clone, Copy, Debug)]
struct OpenDonorCellLlf;

impl Combination for OpenDonorCellLlf {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Advection;

    const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic, Boundary::Outflow];
    /// M0's: donor cell under forward Euler is monotone up to it.
    const COURANT_MAX: f64 = 1.0;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// Linear advection along x of [`AVERAGES`], under the combination `C`.
#[derive(Debug)]
struct Cells<C> {
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System = Advection>> Problem for Cells<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "cells";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        let velocity = config.float(KEY_VELOCITY.name);
        assert!(velocity.is_finite(), "a configuration's value is finite: {velocity}");
        Ok((AdvectionParameters { velocity: [velocity, 0.0, 0.0] }, ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &AdvectionParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let extent = block.layout().shape().extents().row;
        assert_eq!(extent.interior.to_usize(), AVERAGES.len(), "a cell per average");
        let first = extent.ghosts.to_usize();
        let row = block.state_mut().row_mut(VariableIndex::new(0), row_only());
        assert_eq!(row.len(), AVERAGES.len() + 2 * first, "ghost cells on both sides");
        let cells = row.get_mut(first..first + AVERAGES.len());
        cells.expect("the interior is in the row").copy_from_slice(&AVERAGES);
    }
}

/// The one row of a block that is active along x only.
const fn row_only() -> RowPosition {
    RowPosition { along_y: CellIndex::new(0), along_z: CellIndex::new(0) }
}

/// Initialises a run of [`Cells`] under `C` at `velocity`, with ν = ¼ and the boundary condition
/// named `boundary`.
fn init<C: Combination<System = Advection>>(
    velocity: f64,
    boundary: &str,
) -> Result<Solver<Cells<C>>, InitError> {
    assert!(velocity.abs() > 0.0, "the averages move: {velocity}");
    let text = format!(
        "[mesh]\ncells_x = {}\ncells_y = 1\ncells_z = 1\nboundary = {boundary:?}\n\n\
         [time]\ncourant = 0.25\nend = 1.0\n\n\
         [memory]\nbudget_bytes = 1048576\n\n\
         [run]\ndirectory = \".\"\n\n\
         [advection]\nvelocity = {velocity:?}\n",
        AVERAGES.len(),
    );
    let input = Input { file: "cells.toml", text: &text, overrides: &[] };
    let config = Config::parse(input, &SCHEMA).expect("the test's configuration parses");
    Solver::init(&config, Cells { combination: PhantomData })
}

/// The message with which init refuses the boundary condition named `boundary` under `C`.
fn refusal<C: Combination<System = Advection>>(boundary: &str) -> Box<str> {
    let error = init::<C>(1.0, boundary).expect_err("init refuses the boundary");
    assert_eq!(error.reason, InitReason::Configuration, "{}", error.message);
    assert!(!error.message.contains('\n'), "one line: {}", error.message);
    error.message
}

/// The averages after one step of ν = ¼ at `velocity`, ±1, with the boundary condition named
/// `boundary`.
fn stepped(velocity: f64, boundary: &str) -> [f64; 4] {
    assert_eq!(velocity.abs().to_bits(), 1.0_f64.to_bits(), "the step below is at |a| = 1");
    let mut solver = init::<OpenDonorCellLlf>(velocity, boundary).expect("the run initialises");
    let step = solver.step(1.0).expect("the step is taken");
    assert_eq!(step.to_bits(), 0.0625_f64.to_bits(), "Δt = ν Δx / |a| = 1/16");
    let (_, block) = solver.blocks().next().expect("the run's block");
    let first = block.layout().shape().extents().row.ghosts.to_usize();
    assert_eq!(first, 1, "donor cell reads one ghost cell");
    let row = block.state().row(VariableIndex::new(0), row_only());
    let cells = row.get(first..first + AVERAGES.len()).expect("the interior is in the row");
    cells.try_into().expect("an average per cell")
}

// Goal: a name that is no boundary condition of nami is refused, one in capitals and an empty one
// included, with the values that the run's combination allows, each of them.
#[test]
fn an_unknown_boundary_is_refused_with_the_allowed_values() {
    for boundary in ["reflecting", "Outflow", ""] {
        let expected = format!(
            "mesh.boundary = {boundary:?} is not a boundary condition of nami; set it to one that \
             OpenDonorCellLlf allows: \"periodic\" or \"outflow\""
        );
        assert_eq!(&*refusal::<OpenDonorCellLlf>(boundary), expected.as_str(), "{boundary:?}");
    }
}

// Goal: a boundary condition of nami that the run's combination does not list is refused, naming
// the key, the boundary, the combination and what it allows; the same one is accepted under a
// combination that lists it. Method: `outflow` under M0's combination, whose row lists the
// periodic boundary only, and under the test's own, which lists both.
#[test]
fn a_boundary_outside_the_combinations_row_is_refused() {
    let expected = "mesh.boundary = \"outflow\" is not a boundary condition that the run's \
                    combination allows; set it to one that AdvectionDonorCellLlf allows: \
                    \"periodic\"";
    assert_eq!(&*refusal::<AdvectionDonorCellLlf>("outflow"), expected, "outside the row");
    let allowed = init::<OpenDonorCellLlf>(1.0, "outflow");
    assert!(allowed.is_ok(), "a combination that lists it runs it: {:?}", allowed.err());
}

// Goal: each stage fills the ghost cells of each face by that face's boundary condition. Method:
// one step of donor cell, LLF and forward Euler at a = ±1 and ν = ¼ on the averages 1, 2, 3, 5.
// LLF is the upwind flux up to round-off, and here exactly, since every operation is on small
// dyadic numbers. So the cell next to the upwind face moves by ν = ¼ of the way to the ghost
// cell beyond it:
//
// - at a = +1 the low face is upwind, and the first cell, 1, has the ghost 1, itself, under outflow
//   and 5, the last cell, under the periodic condition: 1 + ¼ (1 − 1) = 1 and 1 + ¼ (5 − 1) = 2;
// - at a = −1 the high face is upwind, and the last cell, 5, has the ghost 5 under outflow and 1
//   under the periodic condition: 5 + ¼ (5 − 5) = 5 and 5 + ¼ (1 − 5) = 4.
//
// The cell next to the downwind face is not compared: its ghost cell does not reach its update.
#[test]
fn a_step_fills_each_faces_ghost_cells_by_its_boundary_at_either_speed_sign() {
    for (boundary, first, last) in [("outflow", 1.0_f64, 5.0_f64), ("periodic", 2.0, 4.0)] {
        let [low, ..] = stepped(1.0, boundary);
        assert_eq!(low.to_bits(), first.to_bits(), "{boundary}, the low face: {low}");
        let [.., high] = stepped(-1.0, boundary);
        assert_eq!(high.to_bits(), last.to_bits(), "{boundary}, the high face: {high}");
    }
}
