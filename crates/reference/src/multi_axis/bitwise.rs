//! The checks of several axes, all bitwise: embedding, the rotation of a plane, and uniform flow
//! (the M4 plan, Checks; ADR-0042, point 4).
//!
//! Each runs a problem twice, or once for uniform flow, and compares the averages with what the
//! other run implies cell by cell: a line laid along an axis of a box, a plane repeated along the
//! third axis, a plane turned, or the initial averages. The steps of both runs must agree too, and
//! the scheme must report the cells of each box.

use super::cases::{Start, Suite};
use super::stepped::SteppedBox;
use super::systems::Laws;
use super::{BoxCheck, BoxFailure, BoxProblem, BoxScheme, BoxSystem, Grid, TRANSVERSE_CELLS, part};
use crate::checks::contracts::Contract;
use crate::checks::symmetry::{Relation, compare};
use crate::checks::{Check, Run, run};
use crate::contract::Axis;

/// The share of an axis of the problem that a transverse one's cells are at most: its cells are at
/// least 8 times as wide, so it sets no step while no speed along it is 8 times that along the
/// problem.
const TRANSVERSE_SHARE: u32 = 8;

/// The run of `problem` from `start` to its end, whose scheme must report the cells of the box.
fn finished<S>(
    start: &Start<S::System>,
    problem: &BoxProblem<S::System>,
    check: BoxCheck,
) -> Result<Run, BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    assert!(start.end_time > 0.0, "a run ends after time 0");
    let ended = run::<SteppedBox<S>>(&problem, start.end_time, Check::Finite, start.label)?;
    for (axis, cells) in Axis::ALL.into_iter().zip(ended.cells) {
        let along = problem.grid.along(axis);
        if cells.value() != along {
            let context = SteppedBox::<S>::describe(&problem, start.label);
            let found = cells.value();
            let message = format!("{context}: the scheme reports {found} cells along {axis}");
            return Err(BoxFailure { check, message });
        }
    }
    assert_eq!(ended.averages.len(), problem.averages.len(), "a run keeps its cells");
    Ok(ended)
}

/// What a run must end with.
struct Expected<'run> {
    /// The averages.
    averages: &'run [f64],
    /// The steps.
    steps: u32,
    /// The run they come from, in an `ERROR` line.
    source: &'run str,
}

/// The run of `problem` from `start` ends with the averages of `expected`, bit for bit, after as
/// many steps.
fn agrees<S>(
    start: &Start<S::System>,
    problem: &BoxProblem<S::System>,
    expected: &Expected<'_>,
    check: BoxCheck,
) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    let ended = finished::<S>(start, problem, check)?;
    let Expected { averages, steps, source } = *expected;
    assert_eq!(averages.len(), ended.averages.len(), "both runs have the same cells");
    assert!(!source.is_empty(), "the other run has a name");
    let context = SteppedBox::<S>::describe(&problem, start.label);
    let fail = |phrase: String| {
        let message = format!("{context}: differs from {source}, {phrase}");
        BoxFailure { check, message }
    };
    compare::<SteppedBox<S>>(&ended, averages, Relation::Same).map_err(fail)?;
    if ended.steps == steps {
        Ok(())
    } else {
        Err(fail(format!("{} steps against {steps}", ended.steps)))
    }
}

/// The averages of `line`, N cells along x, laid along `axis` of `grid`, with the same averages at
/// each cell across it.
fn laid<E: Laws>(line: &[f64], axis: Axis, grid: Grid) -> Box<[f64]> {
    let single = Grid::new([grid.along(axis), 1, 1]);
    let turned = E::turned(line, axis);
    assert_eq!(turned.len(), line.len(), "a turn keeps the cells");
    let laid = single.gathered(&turned, grid, |position| [part(position, axis), 0, 0]);
    assert_eq!(laid.len(), E::VARIABLES.len() * grid.cells().to_usize(), "every cell is laid");
    laid
}

/// The box with `cells` along `axis` and [`TRANSVERSE_CELLS`] along each other of the first
/// `dimensions` axes.
fn box_around(cells: u32, axis: Axis, dimensions: &[Axis]) -> Grid {
    assert!(cells >= TRANSVERSE_SHARE * TRANSVERSE_CELLS, "the transverse cells are 8 times wider");
    assert!(dimensions.contains(&axis), "the problem lies along an axis of the box");
    Grid::new(Axis::ALL.map(|along| {
        if along == axis {
            cells
        } else if dimensions.contains(&along) {
            TRANSVERSE_CELLS
        } else {
            1
        }
    }))
}

/// Every 1D problem in a box, along each of its axes, has the bits and the steps of the 1D run
/// along x at the same ν; and so has a plane in a box of three axes, of the run in the plane.
///
/// The check needs no fixed time step: the transverse axes never set it, as their cells are at
/// least 8 times as wide, and both runs must take the same steps.
pub(super) fn embedding<S>(suite: &Suite<S::System>) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    let check = BoxCheck::Embedding;
    assert!(!suite.lines.is_empty(), "the embedding runs at least one 1D problem");
    for dimensions in suite.boxes() {
        let courant = suite.courant(dimensions);
        for start in &suite.lines {
            let line = S::System::stepped_at(&start.problem, courant);
            let single = finished::<S>(start, &line, check)?;
            assert_eq!(*line.grid.active(), [Axis::AlongX], "a line lies along x");
            let source = format!("the 1D run of {} cells along x", line.grid.cells().value());
            for axis in dimensions {
                let grid = box_around(line.grid.along(Axis::AlongX), *axis, dimensions);
                let laid_out = S::System::problem(
                    grid,
                    line.setting,
                    laid::<S::System>(&line.averages, *axis, grid),
                );
                let averages = laid::<S::System>(&single.averages, *axis, grid);
                let expected =
                    Expected { averages: &averages, steps: single.steps, source: &source };
                agrees::<S>(start, &laid_out, &expected, check)?;
            }
        }
    }
    planes_in_space::<S>(suite)
}

/// The planes of `suite`, repeated along z in a box, against their own runs ([`embedding`]).
fn planes_in_space<S>(suite: &Suite<S::System>) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    let check = BoxCheck::Embedding;
    for start in &suite.planes {
        let plane = S::System::stepped_at(&start.problem, suite.courant(&Axis::ALL));
        let Grid([along_x, along_y, along_z]) = plane.grid;
        assert_eq!(along_z, 1, "a plane lies along x and y");
        let least = if along_x < along_y { along_x } else { along_y };
        assert!(least >= TRANSVERSE_SHARE * TRANSVERSE_CELLS, "z's cells are 8 times wider");
        let grid = Grid::new([along_x, along_y, TRANSVERSE_CELLS]);
        let repeated =
            |flat: &[f64]| plane.grid.gathered(flat, grid, |[low, middle, _]| [low, middle, 0]);
        let single = finished::<S>(start, &plane, check)?;
        let averages = repeated(&single.averages);
        let expected =
            Expected { averages: &averages, steps: single.steps, source: "the 2D run in (x, y)" };
        agrees::<S>(
            start,
            &S::System::problem(grid, plane.setting, repeated(&plane.averages)),
            &expected,
            check,
        )?;
    }
    Ok(())
}

/// Every plane of `suite` has the same bits and steps in (y, z) as in (x, y). The cyclic
/// permutation of the axes takes x to y, y to z and z to x, the momenta with them, and keeps the
/// order in which the update adds the two axes. It also keeps the order of the cells.
pub(super) fn rotation<S>(suite: &Suite<S::System>) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    let check = BoxCheck::Generic(Check::Rotation);
    assert!(!suite.planes.is_empty(), "the rotation runs at least one plane");
    for start in &suite.planes {
        let plane =
            S::System::stepped_at(&start.problem, suite.courant(&[Axis::AlongX, Axis::AlongY]));
        let Grid([along_x, along_y, along_z]) = plane.grid;
        assert_eq!(along_z, 1, "a plane lies along x and y");
        assert_eq!(S::System::AXES.len(), 3, "a plane turns to a third axis");
        let single = finished::<S>(start, &plane, check)?;
        let turned = |flat: &[f64]| S::System::turned(flat, Axis::AlongY);
        let averages = turned(&single.averages);
        let expected =
            Expected { averages: &averages, steps: single.steps, source: "the run in (x, y)" };
        let upright = S::System::problem(
            Grid::new([1, along_x, along_y]),
            plane.setting,
            turned(&plane.averages),
        );
        agrees::<S>(start, &upright, &expected, check)?;
    }
    Ok(())
}

/// Uniform flow along every axis stays bitwise as it is, in every cell and variable.
///
/// Every flux difference is exactly 0, as is every source over a flat bed, so only the integrator's
/// combination of registers that hold the same average could move one. Forward Euler and SSP-RK2
/// return each exactly, but SSP-RK3's weights ⅓ and ⅔ are rounded, so it moves some averages by an
/// ulp. The check uses averages that it returns exactly, and asserts that first.
pub(super) fn uniform_flow<S>(suite: &Suite<S::System>) -> Result<(), BoxFailure>
where
    S: BoxScheme,
    S::System: Laws,
{
    let check = BoxCheck::UniformFlow;
    let start = &suite.uniform;
    let initial = &start.problem.averages;
    let returned = initial.iter().all(|average| is_returned_exactly(*average));
    assert!(returned, "SSP-RK3 combines equal registers of each average to it");
    let ended = finished::<S>(start, &start.problem, check)?;
    assert!(ended.steps >= 2, "a run of one step combines no later state");
    compare::<SteppedBox<S>>(&ended, initial, Relation::Same).map_err(|phrase| {
        let context = SteppedBox::<S>::describe(&&start.problem, start.label);
        BoxFailure { check, message: format!("{context}: does not stay as it is, {phrase}") }
    })
}

/// Whether each combination of SSP-RK2 and of SSP-RK3, ½ u + ½ u, ¾ u + ¼ u and ⅓ u + ⅔ u, returns
/// `average` bit for bit.
pub(super) fn is_returned_exactly(average: f64) -> bool {
    assert!(average.is_finite(), "the average {average} is finite");
    let combinations: [(f64, f64); 3] = [(0.5, 0.5), (0.75, 0.25), (1.0 / 3.0, 2.0 / 3.0)];
    let whole = combinations.iter().all(|(initial, stage)| (initial + stage - 1.0).abs() <= 0.0);
    assert!(whole, "the weights of each combination add up to 1");
    combinations.into_iter().all(|(initial, stage)| {
        (initial * average + stage * average).to_bits() == average.to_bits()
    })
}
