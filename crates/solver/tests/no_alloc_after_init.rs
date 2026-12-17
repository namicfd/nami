//! Nothing allocates after `Solver::init` (ADR-0003): the time loop runs under
//! `alloc_guard::assert_no_allocations`, in a binary whose global allocator counts.
//!
//! [`steps_without_allocating`] takes the combination as a type parameter, so that a test for
//! another combination is one more call of it. The counts are per thread, and the test harness
//! runs each test on a thread of its own, so tests in parallel do not disturb each other.

use core::any;
use core::marker::PhantomData;

use alloc_guard::{CountingAllocator, assert_no_allocations};
use base::index::{CellIndex, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use mesh::block::BlockMut;
use reference::contract::Axis;
use solver::config::{Config, Input, Key, Kind};
use solver::problem::{
    AdvectionDonorCellHlle, AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2,
    AdvectionPlmMcHlleSspRk3, AdvectionPlmMcLlfSspRk2, AdvectionPlmMcLlfSspRk3,
    AdvectionPlmMinmodHlleSspRk2, AdvectionPlmMinmodHlleSspRk3, AdvectionPlmMinmodLlfSspRk2,
    AdvectionPlmMinmodLlfSspRk3, AdvectionPlmVanLeerHlleSspRk2, AdvectionPlmVanLeerHlleSspRk3,
    AdvectionPlmVanLeerLlfSspRk2, AdvectionPlmVanLeerLlfSspRk3, COMBINATIONS, Combination, Problem,
};
use solver::time_loop::{
    InitError, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT, KEY_END,
    KEY_OUTPUT_DIRECTORY, SOLVER_KEYS, Solver,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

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

/// The cells along the active axis.
const CELLS: u32 = 32;

/// The time the guarded run advances to, a quarter of a crossing at speed 1: about 18 steps of
/// ν Δx = 0.45 / 32.
const ADVANCE_TO: f64 = 0.25;

/// The steps the guarded run must take at least, so that it is a time loop and not one step.
const STEPS_MIN: u32 = 10;

/// Linear advection of a step along one axis: 1 in the lower half of its cells, 0 in the upper.
#[derive(Debug)]
struct StepProfile<C> {
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System = Advection>> Problem for StepProfile<C> {
    type Combination = C;
    type Settings = ();

    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        let keys = [KEY_VELOCITY_X, KEY_VELOCITY_Y, KEY_VELOCITY_Z];
        let velocity = keys.map(|key| config.float(key.name));
        let moving = velocity.iter().filter(|component| **component != 0.0).count();
        assert_eq!(moving, 1, "the velocity lies along one axis: {velocity:?}");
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
        assert_eq!(layout.variables().value(), 1, "advection has one variable");
        let extents = layout.shape().extents();
        let rows = block.state_mut();
        let mut written = 0_u32;
        for (position, cell, offset) in interior_cells(extents) {
            let mut row = CellSliceMut::new(rows.row_mut(ADVECTED, position));
            row[cell] = if offset < CELLS_LOWER { 1.0 } else { 0.0 };
            written += 1;
        }
        assert_eq!(written, CELLS, "every interior cell along the active axis is set");
    }
}

/// The cells of the lower half of the active axis, where the step is 1.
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

/// The one variable of linear advection: the scalar u.
const ADVECTED: VariableIndex = VariableIndex::new(0);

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

/// The configuration of a run with [`CELLS`] cells and speed 1 along `active`, one cell and no
/// velocity along the other axes.
fn configuration(active: Axis) -> Config {
    let is_active = Axis::ALL.map(|axis| axis == active);
    let [cells_x, cells_y, cells_z] = is_active.map(|is_on| if is_on { CELLS } else { 1 });
    let [speed_x, speed_y, speed_z] = is_active.map(|is_on| if is_on { 1.0_f64 } else { 0.0 });
    let text = format!(
        "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = {cells_z}\n\n\
         [time]\ncourant = 0.45\nend = 1.0\n\n[memory]\nbudget_bytes = 1048576\n\n\
         [output]\ndirectory = \".\"\n\n[advection]\nvelocity_x = {speed_x:?}\n\
         velocity_y = {speed_y:?}\nvelocity_z = {speed_z:?}\n",
    );
    let input = Input { file: "no_alloc_after_init.toml", text: &text, overrides: &[] };
    let config = Config::parse(input, &SCHEMA).expect("the test configuration parses");
    let cells_keys = [KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z];
    for (key, cells) in cells_keys.iter().zip([cells_x, cells_y, cells_z]) {
        let read = config.cells(key.name).value();
        assert_eq!(read, cells, "{} reads {read}, not the {cells} written", key.name);
    }
    let velocity_keys = [KEY_VELOCITY_X, KEY_VELOCITY_Y, KEY_VELOCITY_Z];
    for (key, speed) in velocity_keys.iter().zip([speed_x, speed_y, speed_z]) {
        let read = config.float(key.name);
        assert_eq!(read.to_bits(), speed.to_bits(), "{} reads {read}, not {speed}", key.name);
    }
    config
}

/// Initialises a solver of the combination `C` along each axis in turn, then advances it
/// through at least [`STEPS_MIN`] steps inside `assert_no_allocations`.
fn steps_without_allocating<C: Combination<System = Advection>>() {
    for active in Axis::ALL {
        let config = configuration(active);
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
fn steps_without_allocating_named<C: Combination<System = Advection>>(type_name: &str) {
    let running = type_name_of::<C>();
    assert_eq!(running, type_name, "the arm for `{type_name}` runs `{running}`");
    steps_without_allocating::<C>();
}

/// Runs [`steps_without_allocating`] on the combination whose type `type_name` names, through
/// one `match` arm per entry of `solver::problem::COMBINATIONS`, each through
/// [`steps_without_allocating_named`]. It fails a name that the list does not hold exactly once,
/// since an entry listed twice could stand in for a combination the list misses, a name that no
/// arm has, and an arm that runs another type than its name.
fn steps_without_allocating_by_name(type_name: &str) {
    let listed = COMBINATIONS.iter().filter(|other| **other == type_name).count();
    assert_eq!(listed, 1, "`solver::problem::COMBINATIONS` lists `{type_name}` {listed} times");
    match type_name {
        "AdvectionDonorCellLlf" => {
            steps_without_allocating_named::<AdvectionDonorCellLlf>(type_name);
        }
        "AdvectionDonorCellHlle" => {
            steps_without_allocating_named::<AdvectionDonorCellHlle>(type_name);
        }
        "AdvectionPlmMinmodLlfSspRk2" => {
            steps_without_allocating_named::<AdvectionPlmMinmodLlfSspRk2>(type_name);
        }
        "AdvectionPlmMinmodLlfSspRk3" => {
            steps_without_allocating_named::<AdvectionPlmMinmodLlfSspRk3>(type_name);
        }
        "AdvectionPlmMinmodHlleSspRk2" => {
            steps_without_allocating_named::<AdvectionPlmMinmodHlleSspRk2>(type_name);
        }
        "AdvectionPlmMinmodHlleSspRk3" => {
            steps_without_allocating_named::<AdvectionPlmMinmodHlleSspRk3>(type_name);
        }
        "AdvectionPlmVanLeerLlfSspRk2" => {
            steps_without_allocating_named::<AdvectionPlmVanLeerLlfSspRk2>(type_name);
        }
        "AdvectionPlmVanLeerLlfSspRk3" => {
            steps_without_allocating_named::<AdvectionPlmVanLeerLlfSspRk3>(type_name);
        }
        "AdvectionPlmVanLeerHlleSspRk2" => {
            steps_without_allocating_named::<AdvectionPlmVanLeerHlleSspRk2>(type_name);
        }
        "AdvectionPlmVanLeerHlleSspRk3" => {
            steps_without_allocating_named::<AdvectionPlmVanLeerHlleSspRk3>(type_name);
        }
        "AdvectionPlmMcLlfSspRk2" => {
            steps_without_allocating_named::<AdvectionPlmMcLlfSspRk2>(type_name);
        }
        "AdvectionPlmMcLlfSspRk3" => {
            steps_without_allocating_named::<AdvectionPlmMcLlfSspRk3>(type_name);
        }
        "AdvectionPlmMcHlleSspRk2" => {
            steps_without_allocating_named::<AdvectionPlmMcHlleSspRk2>(type_name);
        }
        "AdvectionPlmMcHlleSspRk3" => {
            steps_without_allocating_named::<AdvectionPlmMcHlleSspRk3>(type_name);
        }
        unmatched => panic!(
            "no arm of the `match` of `steps_without_allocating_by_name` runs `{unmatched}`: add \
             one that calls `steps_without_allocating_named::<{unmatched}>` (ADR-0003)"
        ),
    }
}

// Goal: every combination that `solver::problem::COMBINATIONS` lists, M0's and M0b's, runs its
// time loop without allocating, along x, y and z, once `Solver::init` has allocated everything
// (ADR-0003), so that PLM's wider ghost zone and the multi-stage integrators' registers all come
// from init. Method: for each entry, in the list's order, run the step profile of
// `time_loop_does_not_allocate` at ν = 0.45, within every combination's Courant limit, about 18
// steps inside `assert_no_allocations`; a new entry with no arm fails, and so do an entry
// listed twice, which could stand in for a combination the list misses, and an arm that runs
// another type than its name.
#[test]
fn every_combination_steps_without_allocating() {
    assert!(!COMBINATIONS.is_empty(), "the solver lists its combinations");
    for type_name in COMBINATIONS {
        steps_without_allocating_by_name(type_name);
    }
}
