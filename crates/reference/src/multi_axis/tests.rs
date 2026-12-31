//! Self-tests of the checks of a box: the unsplit control of each system passes them all, and each
//! bad variant of it fails the check that exists to catch it.

use super::bitwise::is_returned_exactly;
use super::controls::{
    EulerBox, FillsTheFirstCell, IgnoresFrame, SkipsAnAxis, Sound, SourceAlongX,
    StepOfTheFirstAxis, WaterBox,
};
use super::{
    BoxCheck, BoxFailure, BoxScheme, Euler, Grid, ShallowWater, check_euler, check_shallow_water,
    checks, run_euler_check, run_shallow_water_check,
};
use crate::checks::Check;
use crate::combinations::{Row, TABLE};
use crate::contract::{Axis, Method, System};

/// The method of the controls.
const METHOD: Method = Method::DonorCellForwardEuler;

/// The row of the controls for `system`: donor cell with LLF, which is Rusanov's flux.
fn control_row(system: System) -> Row {
    let mut rows = TABLE.iter().filter(|row| {
        let donor_cell = row.properties.method == METHOD;
        let solver = row.combination.riemann_solver;
        row.properties.system == system && donor_cell && solver.ends_with("LLF")
    });
    let row = *rows.next().expect("each system has donor cell with LLF");
    assert!(rows.next().is_none(), "{system} has one such row");
    row
}

/// Asserts that `outcome` is a failure of `check`, in one `ERROR` line that contains `phrase`.
fn assert_fails(outcome: Result<(), BoxFailure>, check: BoxCheck, phrase: &str) {
    let failure = outcome.expect_err("the bad scheme fails");
    let line = failure.to_string();
    assert_eq!(failure.check, check, "the check that exists to catch it does: {line}");
    assert!(line.starts_with("ERROR multi-axis "), "the failure is an ERROR line: {line}");
    assert!(line.contains(phrase), "it says {phrase}: {line}");
    assert!(!line.contains('\n'), "in one line: {line}");
}

/// The outcome of `check` on the Euler control `S`.
fn euler<S: BoxScheme<System = Euler>>(check: BoxCheck) -> Result<(), BoxFailure> {
    run_euler_check::<S>(check, &control_row(System::Euler))
}

/// The outcome of `check` on the shallow water control `S`.
fn water<S: BoxScheme<System = ShallowWater>>(check: BoxCheck) -> Result<(), BoxFailure> {
    run_shallow_water_check::<S>(check, &control_row(System::ShallowWater))
}

// Goal: a correct unsplit scheme for Euler passes every check that its row selects, in 2D and in
// 3D, so no check refuses a correct solver. Method: donor cell with Rusanov's flux, written here
// from the equations, in a full report.
#[test]
fn the_unsplit_euler_control_passes_every_generic_check() {
    let failures = check_euler::<EulerBox<Sound>>(&control_row(System::Euler));
    assert!(failures.is_empty(), "the control passes: {failures:?}");
}

// Goal: the same for shallow water, over beds that vary along both axes, the lakes over a hill
// among them. Method: donor cell with Rusanov's flux, the hydrostatic step and the source.
#[test]
fn the_unsplit_shallow_water_control_passes_every_generic_check() {
    let row = control_row(System::ShallowWater);
    let failures = check_shallow_water::<WaterBox<Sound>>(&row);
    assert!(failures.is_empty(), "the control passes: {failures:?}");
}

// Goal: a scheme that never updates along one axis cannot pass, though it conserves and steps
// correctly. Method: leave out y; the embedding compares a problem along y with its run along x.
#[test]
fn a_scheme_that_skips_an_axis_fails_the_embedding() {
    let check = BoxCheck::Embedding;
    assert_fails(euler::<EulerBox<SkipsAnAxis>>(check), check, "4 × 32 × 1 cells");
    assert_fails(water::<WaterBox<SkipsAnAxis>>(check), check, "4 × 32 × 1 cells");
}

// Goal: a step that ignores the later axes fails where their cells are the smallest, and so does a
// wave-speed bound that does. Method: take both from x alone; the step rule fails on the grid whose
// cells are smallest along y, and the bound on data that moves faster along y than along x.
#[test]
fn a_step_from_the_first_axis_alone_fails_the_step_rule() {
    let rule = BoxCheck::Generic(Check::StepRule);
    assert_fails(euler::<EulerBox<StepOfTheFirstAxis>>(rule), rule, "32 × 64 × 1 cells");
    assert_fails(water::<WaterBox<StepOfTheFirstAxis>>(rule), rule, "32 × 64 × 1 cells");
    let bound = BoxCheck::Generic(Check::WaveSpeedBound);
    assert_fails(euler::<EulerBox<StepOfTheFirstAxis>>(bound), bound, "cells");
    assert_fails(water::<WaterBox<StepOfTheFirstAxis>>(bound), bound, "cells");
}

// Goal: a scheme that takes the x velocity as the normal one on every axis fails, though every
// state it makes is admissible. Method: turn a plane from (x, y) to (y, z).
#[test]
fn a_scheme_that_ignores_the_face_frame_fails_the_rotation_of_a_plane() {
    let check = BoxCheck::Generic(Check::Rotation);
    assert_fails(euler::<EulerBox<IgnoresFrame>>(check), check, "1 × 32 × 32 cells");
}

// Goal: a source that balances the bed's slope along x alone sets a lake over a hill in motion,
// which no lake over a bed that varies along x shows. Method: leave out the source along y.
#[test]
fn a_source_along_one_axis_fails_the_lake_over_a_hill() {
    let check = BoxCheck::Generic(Check::LakeAtRest { method: METHOD });
    assert_fails(water::<WaterBox<SourceAlongX>>(check), check, "after step 1 ");
}

// Goal: conservation, mirror symmetry and uniform flow in a box see a flaw in one cell, so none
// passes by reading too little. Method: grow the density or depth of the first cell by a share of
// 2⁻²⁰ each step, which is far above round-off and no mirror image of itself.
#[test]
fn a_scheme_that_fills_one_cell_fails_conservation_and_the_mirror() {
    let conservation = BoxCheck::Generic(Check::Conservation { method: METHOD });
    let mirror = BoxCheck::Generic(Check::MirrorSymmetry);
    for check in [conservation, mirror, BoxCheck::UniformFlow] {
        assert_fails(euler::<EulerBox<FillsTheFirstCell>>(check), check, "cells");
        assert_fails(water::<WaterBox<FillsTheFirstCell>>(check), check, "cells");
    }
}

// Goal: every row of the two systems selects the checks of a box: the generic ones, embedding and
// uniform flow, the rotation of a plane for Euler alone, and the lakes for shallow water alone.
// Method: go through the table.
#[test]
fn every_row_of_a_system_selects_the_checks_of_a_box() {
    let mut rows = 0_u32;
    for row in &TABLE {
        let (system, method) = (row.properties.system, row.properties.method);
        if !matches!(system, System::Euler | System::ShallowWater) {
            continue;
        }
        let selected = checks(&row.properties);
        let of_euler = system == System::Euler;
        let expected = [
            (BoxCheck::Generic(Check::Finite), true),
            (BoxCheck::Generic(Check::Admissible), true),
            (BoxCheck::Generic(Check::Conservation { method }), true),
            (BoxCheck::Generic(Check::StepRule), true),
            (BoxCheck::Generic(Check::Determinism), true),
            (BoxCheck::Generic(Check::MirrorSymmetry), true),
            (BoxCheck::Generic(Check::Rotation), of_euler),
            (BoxCheck::Generic(Check::WaveSpeedBound), true),
            (BoxCheck::Generic(Check::LakeAtRest { method }), !of_euler),
            (BoxCheck::Embedding, true),
            (BoxCheck::UniformFlow, true),
        ];
        let listed = expected.iter().filter(|(_, selects)| *selects).map(|(check, _)| *check);
        assert!(selected.iter().copied().eq(listed), "{}: {selected:?}", row.combination);
        rows += 1;
    }
    assert_eq!(rows, 35, "21 rows of Euler and 14 of shallow water");
}

// Goal: the averages of the uniform flows are ones that SSP-RK3 returns, and the test for that sees
// one that it does not. Method: go through multiples of 1/10 until the rounded weights move one.
#[test]
fn some_uniform_average_is_not_returned_exactly() {
    assert!(is_returned_exactly(1.0), "⅓ + ⅔ rounds to 1");
    assert!(is_returned_exactly(0.0), "0 stays 0");
    let moved = (1_u32..100).any(|tenths| !is_returned_exactly(f64::from(tenths) / 10.0));
    assert!(moved, "the weights ⅓ and ⅔ are rounded, so they move some average");
}

// Goal: the cells of a box are taken with x fastest, and a reflection reverses one axis alone, so
// that the checks compare the cells they mean to. Method: a box of 2 × 3 × 2 cells whose averages
// are 100k + 10j + i.
#[test]
fn a_reflection_reverses_one_axis() {
    let grid = Grid::new([2, 3, 2]);
    let value = |[low, middle, upper]: [u32; 3]| f64::from(100 * upper + 10 * middle + low);
    let averages: Vec<f64> = grid.positions().map(value).collect();
    assert_eq!(averages[..4], [0.0, 1.0, 10.0, 11.0], "x is the fastest, then y");
    let reversed = Axis::ALL.map(|axis| grid.reversed(&averages, axis));
    assert_eq!(reversed[0][..4], [1.0, 0.0, 11.0, 10.0], "along x");
    assert_eq!(reversed[1][..4], [20.0, 21.0, 10.0, 11.0], "along y");
    assert_eq!(reversed[2][..4], [100.0, 101.0, 110.0, 111.0], "along z");
}
