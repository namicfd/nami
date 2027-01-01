//! The bound of a lake at rest with several active axes, which grows with their number. The tests
//! beside `crate::checks::lake` hold the bound in 1D, and `super::tests` runs whole schemes.

use base::index::CellCount;

use super::stepped::SteppedBox;
use super::systems::Laws;
use super::{BoxProblem, BoxScheme, Grid, Setting, ShallowWater};
use crate::checks::lake::{LAKE_END_TIME, LAKE_GRAVITY, Lake, LakeBed, stays_at_rest};
use crate::checks::{Case, Failure};
use crate::contract::{
    Axis, Boundary, InitialAverages, Method, ShallowWaterVariable, shallow_water_row,
};

/// A scheme whose water rises in the first cell by `SPACINGS` · ε in its one step, and stays as it
/// is elsewhere.
#[derive(Debug)]
struct Rises<const SPACINGS: u32> {
    /// The averages of the four variables, in the order of [`ShallowWaterVariable::ALL`].
    averages: Box<[f64]>,
    /// The cells along each axis.
    grid: Grid,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
}

impl<const SPACINGS: u32> BoxScheme for Rises<SPACINGS> {
    type System = ShallowWater;

    fn new(problem: &BoxProblem<ShallowWater>) -> Self {
        assert!(SPACINGS > 0, "the water rises");
        assert_eq!(problem.grid.active().len(), 2, "the run has two active axes");
        Self { averages: problem.values().into(), grid: problem.grid, time: 0.0, steps: 0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert_eq!(self.steps, 0, "the scheme takes one step");
        assert!(time > self.time, "a step is taken toward a later time");
        let depth = self.averages.first_mut().expect("a run has at least one cell");
        *depth += f64::from(SPACINGS) * f64::EPSILON;
        self.time = time;
        self.steps += 1;
    }

    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        shallow_water_row(&self.averages, variable)
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        CellCount::new(self.grid.along(axis))
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn time(&self) -> f64 {
        self.time
    }

    fn wave_speed_max(&self, _axis: Axis) -> f64 {
        4.0
    }
}

/// What the check says of still water of depth 1 over a flat bed at 0 on 32 × 2 cells, when it
/// rises by `SPACINGS` · ε in the one step of a method of one stage.
fn risen<const SPACINGS: u32>() -> Result<(), Failure> {
    let setting = Setting { constant: LAKE_GRAVITY, boundary: Boundary::Periodic, courant: 0.45 };
    let still = |along_y: u32| {
        let grid = Grid::new([32, along_y, 1]);
        let cells = grid.cells().to_usize();
        ShallowWater::problem(
            grid,
            setting,
            [vec![1.0; cells], vec![0.0; 3 * cells]].concat().into(),
        )
    };
    let lake = Lake { label: "flat lake", bed: LakeBed::Step, level: 1.0 };
    let case = Case::new(lake.label, LAKE_END_TIME, [2, 4].map(still).into());
    let start = case.initials().first().expect("a case has initial data");
    assert_eq!(start.cells().value(), 64, "the coarsest grid");
    let method = Method::DonorCellForwardEuler;
    assert_eq!(method.stages(), 1, "donor cell with forward Euler has one stage");
    stays_at_rest::<SteppedBox<Rises<SPACINGS>>>(&lake, &case, start, method)
}

// Goal: with two active axes a lake may be twice as far from rest as in 1D
// (`crate::thresholds::SHALLOW_WATER_LAKE_ROUNDING`), and no further. Method: water 1 deep that
// rises by 2 · 6ε in the first step keeps the bound exactly, and ε more breaks it.
#[test]
fn a_lake_with_two_axes_may_reach_twice_the_bound() {
    assert_eq!(risen::<12>(), Ok(()), "at the bound");
    let failure = risen::<13>().expect_err("the lake is past the bound");
    let (largest, allowed) = (13.0 * f64::EPSILON, 12.0 * f64::EPSILON);
    let line = format!("{largest:e} of the level 1, above {allowed:e} for donor cell");
    assert!(failure.message.contains("after step 1 h + b − η₀ of cell 0 is "), "{failure}");
    assert!(failure.message.contains(&line), "{failure}");
}
