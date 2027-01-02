//! What a run does where the source of a sloping bed is too large for an `f64`: it stops in every
//! build at the assertion on the row's sources, with a message that names the cell and the cause
//! (ADR-20261215-1518).

use core::marker::PhantomData;
use std::panic;

use base::index::{CellIndex, CellSliceMut};
use base::rows::{AxisExtent, RowPosition, VariableIndex};
use kernels::shallow_water::{ShallowWater, ShallowWaterParameters};
use mesh::block::BlockMut;
use solver::config::{Config, Input, Key};
use solver::problem::{
    Combination, Problem, ShallowWaterPlmMcHlleSspRk2, ShallowWaterPlmMcLlfSspRk2,
};
use solver::time_loop::{
    InitError, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT,
    KEY_END, KEY_RUN_DIRECTORY, Solver,
};

/// The solver's keys. The gravity is [`GRAVITY`].
const SCHEMA: [Key; 8] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
];

/// The gravity g. With 1, the pressure is ½h² and the centred term of the source is h times the
/// change of the level h + b in the cell.
const GRAVITY: f64 = 1.0;

/// The depth h of every cell. Its square, 1.69e308, fits in an `f64`.
const DEPTH: f64 = 1.3e154;

/// The bed of each cell over the depth. MC's slope is 0 in the first two cells and in the highest
/// one, and ±1.15 in the four others, the third cell first. The bed's steps at the faces are at
/// most 0.425, so every face is submerged.
const BED_OVER_DEPTH: [f64; 7] = [0.0, 0.0, 1.0, 2.3, 3.3, 2.3, 1.0];

/// Water at rest of depth [`DEPTH`] over the bed [`BED_OVER_DEPTH`].
#[derive(Debug)]
struct SteepBed<C> {
    /// The combination it runs with.
    combination: PhantomData<C>,
}

impl<C: Combination<System = ShallowWater>> Problem for SteepBed<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "steep-bed";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, _config: &Config) -> Result<(ShallowWaterParameters, ()), InitError> {
        assert!(ShallowWaterParameters::accepts(GRAVITY), "the gravity is admissible");
        Ok((ShallowWaterParameters::new(GRAVITY), ()))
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
        let positions = interior(extents.along_y).flat_map(|along_y| {
            interior(extents.row)
                .map(move |along_x| (RowPosition { along_y, along_z: CellIndex::new(0) }, along_x))
        });
        let rows = block.state_mut();
        let mut beds = BED_OVER_DEPTH.iter();
        for (position, cell) in positions {
            let bed = DEPTH * beds.next().expect("a bed per interior cell");
            // The variables of a cell: the depth, the momentum along x and y, and the bed.
            for (variable, value) in (0..).map(VariableIndex::new).zip([DEPTH, 0.0, 0.0, bed]) {
                CellSliceMut::new(rows.row_mut(variable, position))[cell] = value;
            }
        }
        assert!(beds.next().is_none(), "every bed is used");
    }
}

/// The interior cells along an axis with `extent`, as positions within the block.
fn interior(extent: AxisExtent) -> impl Iterator<Item = CellIndex> + Clone {
    let start = extent.ghosts.value();
    let span = start..start + extent.interior.value();
    assert!(!span.is_empty(), "an axis has interior cells");
    span.map(CellIndex::new)
}

/// The message of the panic at which the first step of the combination `C` stops, on a mesh of
/// `cells_x` by `cells_y` cells.
fn panic_message<C: Combination<System = ShallowWater>>([cells_x, cells_y]: [u32; 2]) -> String {
    assert_eq!(cells_x * cells_y, 7, "a bed of BED_OVER_DEPTH per cell");
    let end = 1.0e-77;
    let text = format!(
        "[mesh]\ncells_x = {cells_x}\ncells_y = {cells_y}\ncells_z = 1\n\
         boundary = \"periodic\"\n\n[time]\ncourant = 0.25\nend = {end:?}\n\n\
         [memory]\nbudget_bytes = 131072\n\n[run]\ndirectory = \".\"\n",
    );
    let input = Input { file: "bed_source_overflow.toml", text: &text, overrides: &[] };
    let config = Config::parse(input, &SCHEMA).expect("the run's configuration parses");
    let problem = SteepBed::<C> { combination: PhantomData };
    let mut solver = Solver::init(&config, problem).expect("the averages are admissible");
    let stopped = panic::catch_unwind(panic::AssertUnwindSafe(|| solver.step(end)));
    let payload = stopped.expect_err("the step stops at the row's assertion");
    let message = payload.downcast_ref::<String>().expect("the assertion formats its message");
    assert!(!message.is_empty(), "the assertion has a message");
    message.clone()
}

// Goal: a source of the bed that is too large for an `f64`, where the fluxes of every face are
// finite, stops the run in every build at the assertion on the row's sources, with a message that
// names the sweep, the cell and this cause, along x and y. Method: by hand, in the third cell the
// level changes by 1.15 h, so the centred term is 1.15 h² = 1.94e308, above the largest `f64`,
// 1.80e308. The pressures at the faces are at most ½h² = 8.45e307. The assertion on the fluxes
// runs before the one on the sources, so a message of the latter shows that every flux passed.
#[test]
fn a_source_too_large_for_an_f64_names_the_cell_and_the_cause() {
    assert!((DEPTH * DEPTH).is_finite(), "the pressures are finite");
    assert!((DEPTH * (1.15 * DEPTH)).is_infinite(), "the centred term is not");
    let sweeps = [([7, 1], "AlongX", "(2, 0, 0)"), ([1, 7], "AlongY", "(0, 2, 0)")];
    for (cells, sweep, cell) in sweeps {
        let messages = [
            ("LLF", panic_message::<ShallowWaterPlmMcLlfSspRk2>(cells)),
            ("HLLE", panic_message::<ShallowWaterPlmMcHlleSspRk2>(cells)),
        ];
        for (solver, message) in messages {
            let place = format!("a cell failed the source term's checks in the {sweep} sweep");
            assert!(message.contains(&place), "{solver}, the sweep: {message}");
            let cause = format!("at cell {cell}: its source is not finite");
            assert!(message.contains(&cause), "{solver}, {sweep}: {message}");
        }
    }
}
