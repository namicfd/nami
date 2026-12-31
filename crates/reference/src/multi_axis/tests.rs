//! Self-tests of the checks of a box: the unsplit control of each system passes them all, and each
//! bad variant of it fails the check that exists to catch it.

use core::array::from_fn;
use std::panic::resume_unwind;
use std::thread;

use base::index::CellCount;

use super::bitwise::is_returned_exactly;
use super::controls::{
    EulerBox, FillsTheFirstCell, IgnoresFrame, SkipsAnAxis, Sound as SoundBox, SourceAlongX,
    StepOfTheFirstAxis, WaterBox,
};
use super::exact::{
    END_TIME, Plane, RESOLUTIONS, WAVE_CELLS, check_euler_vortex, check_shallow_water_vortex,
    euler_ceiling, euler_vortex_ceiling_on_averages, euler_wave_moved_correctly, judged,
    scheme_errors, shallow_water_vortex_ceiling_on_averages, vortex_ceiling, vortex_errors,
    water_ceiling,
};
use super::oblique::{Oblique, profile, space_averages};
use super::plm::{
    Choice, Donor, Family, Fluid, GasChoice, GasControl, Plm, Reconstruction, Sound, Split,
    SplitInZx, Still, WaterChoice, WaterControl, WrongConstant, evolved,
};
use super::systems::Laws;
use super::vortex::{DRIFT, Whirl, averages as vortex_averages, rule, state_at};
use super::{
    BoxCheck, BoxFailure, BoxScheme, Euler, Grid, Setting, ShallowWater, check_euler,
    check_shallow_water, checks, courant_of, run_euler_check, run_shallow_water_check,
};
use crate::checks::Check;
use crate::checks::invariants::sum_compensated;
use crate::checks::plm::{Central, Minmod, Rk2, Rk3, Slope, VanLeer};
use crate::combinations::{Row, TABLE, rows_with};
use crate::contract::{
    Axis, Boundary, Courant, Limiter, Method, Properties, SspRungeKutta, System,
};
use crate::euler::exact::{GAMMA, larger};
use crate::euler::{RiemannSolver as GasSolver, controls as gas};
use crate::shallow_water::exact::GRAVITY;
use crate::shallow_water::{RiemannSolver as WaterSolver, controls as water};
use crate::thresholds::{
    ERROR_CEILINGS_EULER_PLM, ERROR_CEILINGS_SHALLOW_WATER_PLM, EulerCeilings,
    OBLIQUE_AVERAGE_ROUNDING, ShallowWaterCeilings, VORTEX_BALANCE_ROUNDING,
    VORTEX_QUADRATURE_SHARE,
};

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
    let failures = check_euler::<EulerBox<SoundBox>>(&control_row(System::Euler));
    assert!(failures.is_empty(), "the control passes: {failures:?}");
}

// Goal: the same for shallow water, over beds that vary along both axes, the lakes over a hill
// among them. Method: donor cell with Rusanov's flux, the hydrostatic step and the source.
#[test]
fn the_unsplit_shallow_water_control_passes_every_generic_check() {
    let row = control_row(System::ShallowWater);
    let failures = check_shallow_water::<WaterBox<SoundBox>>(&row);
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

// Goal: the test that uniform flow puts its averages to, whether SSP-RK3 returns them, sees one
// that it does not. Method: go through multiples of 1/10 until the rounded weights move one.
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

/// The row of `system` with `method` and the Riemann solver that its combination calls `solver`.
fn row_of(system: System, method: Method, solver: &str) -> &'static Row {
    let mut rows = rows_with(solver).iter().filter(|row| {
        let ours = row.properties.method == method && row.combination.riemann_solver == solver;
        row.properties.system == system && ours
    });
    let row = rows.next().expect("every control has its row");
    assert!(rows.next().is_none(), "{method} with {solver} has one row");
    assert_eq!(row.properties.method, method, "it is the method's");
    row
}

/// The method that the family `S` controls.
fn method_of<S: Family>() -> Method {
    let Some(Reconstruction { limiter, integrator }) = S::PLM else {
        return METHOD;
    };
    let method =
        Method::Plm { limiter: limiter.expect("the slope of a row has a limiter"), integrator };
    assert_ne!(method, METHOD, "PLM is not donor cell");
    method
}

/// The Euler row of the family `S` with the Riemann solver `solver`.
fn gas_row<S: Family>(solver: GasSolver) -> &'static Row {
    let name = match solver {
        GasSolver::Llf => "LLF",
        GasSolver::Hlle => "HLLE",
        GasSolver::Hllc => "HLLC",
    };
    let row = row_of(System::Euler, method_of::<S>(), name);
    assert_eq!(row.properties.system, System::Euler, "{} is an Euler row", row.combination);
    row
}

/// The shallow water row of the family `S` with the Riemann solver `solver`.
fn water_row<S: Family>(solver: WaterSolver) -> &'static Row {
    let name = match solver {
        WaterSolver::Llf => "hydrostatic LLF",
        WaterSolver::Hlle => "hydrostatic HLLE",
        WaterSolver::Hllc => "hydrostatic HLLC",
    };
    let (system, row) =
        (System::ShallowWater, row_of(System::ShallowWater, method_of::<S>(), name));
    assert_eq!(row.properties.system, system, "{} is a row of the water", row.combination);
    row
}

/// Asserts that one of `failures` is of `check`, in one `ERROR` line that contains `phrase`.
fn assert_among(failures: &[BoxFailure], check: BoxCheck, phrase: &str) {
    let found = failures.iter().find(|failure| failure.check == check);
    assert!(found.is_some(), "{check} fails, among {failures:?}");
    assert_fails(found.map_or(Ok(()), |failure| Err(failure.clone())), check, phrase);
}

/// The observed order of `row`, as a check of the vortex.
fn order_of(row: &Row) -> BoxCheck {
    let Properties { formal_order, method, .. } = row.properties;
    assert!(formal_order >= 1, "every row has an order");
    BoxCheck::Generic(Check::Order { formal_order, method })
}

/// The error ceiling of `row`, as a check of the vortex.
fn ceiling_of(row: &Row) -> BoxCheck {
    let Properties { formal_order, method, .. } = row.properties;
    assert!(formal_order >= 1, "every row has an order");
    BoxCheck::Generic(Check::ErrorCeiling { formal_order, method })
}

/// The rows of `averages` on N × N × 1 or N³ cells, one for each variable.
fn rows_of<const VARIABLES: usize>(averages: &[f64]) -> [&[f64]; VARIABLES] {
    let cells = averages.len().div_euclid(VARIABLES);
    assert_eq!(averages.len(), VARIABLES * cells, "each variable has every cell");
    let rows = from_fn(|place| &averages[place * cells..(place + 1) * cells]);
    assert!(rows.iter().all(|row| row.len() == cells), "a row has every cell");
    rows
}

/// The mean over [0, 1]² of `values` at two shares, by the rule of eight nodes on 8 parts of each.
fn mean<F, const VARIABLES: usize>(values: F) -> [f64; VARIABLES]
where
    F: Fn(f64, f64) -> [f64; VARIABLES],
{
    let (nodes, sampled) = (rule(8), &values);
    let samples: Box<[(f64, [f64; VARIABLES])]> = nodes
        .iter()
        .flat_map(|(first, weight)| {
            nodes.iter().map(move |(second, other)| (weight * other, sampled(*first, *second)))
        })
        .collect();
    assert_eq!(samples.len(), 64 * 64, "64 nodes along each direction");
    let mean = from_fn(|place| {
        sum_compensated(samples.iter().map(|(weight, sample)| weight * sample[place]))
    });
    assert!(mean.iter().all(|value| value.is_finite()), "the mean is finite");
    mean
}

/// The flux along `axis` of the vortex at `place` and `time`, in the global frame, as the control's
/// `choice` has it between two equal states.
fn vortex_flux<M, const VARIABLES: usize>(
    axis: Axis,
    place: [f64; 2],
    time: f64,
    choice: M::Flux,
) -> [f64; VARIABLES]
where
    M: Fluid<VARIABLES> + Whirl<VARIABLES>,
{
    let state = state_at::<M, VARIABLES>(place, time);
    let position = |variable: M::Variable| {
        let found = M::VARIABLES.iter().position(|held| *held == variable);
        found.expect("the system has the variable")
    };
    let frame: Box<[usize]> = M::in_frame(axis).iter().map(|held| position(*held)).collect();
    let primitives = M::primitives(from_fn(|part| state[frame[part]]), choice);
    let framed = M::passage([primitives, primitives], choice).flux;
    let mut flux = [0.0; VARIABLES];
    for (part, value) in frame.iter().zip(framed) {
        flux[*part] = value;
    }
    assert_eq!(frame.len(), VARIABLES, "a face frame holds every variable");
    assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
    flux
}

/// The largest residual of the balance laws with the flux `choice`, over the cell `cell` of 8 × 8
/// cells and the interval from t = 0 to ⅛, per volume of the cell.
fn residual<M, const VARIABLES: usize>(cell: [u32; 2], choice: M::Flux) -> f64
where
    M: Fluid<VARIABLES> + Whirl<VARIABLES>,
{
    let [low, middle] = cell.map(|place| f64::from(place) / 8.0);
    let state = |time: f64| {
        mean(|first, second| {
            state_at::<M, VARIABLES>([low + first / 8.0, middle + second / 8.0], time)
        })
    };
    let through = |axis: Axis, side: f64| {
        mean(|along, time| {
            let place = match axis {
                Axis::AlongX => [low + side, middle + along / 8.0],
                Axis::AlongY => [low + along / 8.0, middle + side],
                Axis::AlongZ => unreachable!("the vortex lies in the plane (x, y)"),
            };
            vortex_flux::<M, VARIABLES>(axis, place, time / 8.0, choice)
        })
    };
    let (before, after) = (state(0.0), state(0.125));
    let faces = [Axis::AlongX, Axis::AlongY].map(|axis| [through(axis, 0.125), through(axis, 0.0)]);
    let changed =
        before.iter().zip(&after).any(|(old, new)| (new - old).abs() > VORTEX_BALANCE_ROUNDING);
    assert!(changed, "the vortex moves through the cell");
    let largest = (0..VARIABLES)
        .map(|part| {
            let out: f64 = faces.iter().map(|[far, near]| far[part] - near[part]).sum();
            (after[part] - before[part] + out).abs()
        })
        .fold(0.0, larger);
    assert!(largest.is_finite(), "the residual is finite");
    largest
}

/// The cells of 8 × 8 that lie inside the vortex from t = 0 to ⅛. A cell does when its corners do
/// at both ends of the time, since the disc is convex and moves along a line.
fn cells_inside() -> Box<[[u32; 2]]> {
    let inside = |[low, middle]: [u32; 2]| {
        let corners = [[low, middle], [low + 1, middle], [low, middle + 1], [low + 1, middle + 1]];
        corners.into_iter().all(|corner| {
            let [along, across] = corner.map(|place| f64::from(place) / 8.0);
            [0.0, 0.125].into_iter().all(|time| {
                let offset = [along - 0.5 - DRIFT[0] * time, across - 0.5 - DRIFT[1] * time];
                offset[0] * offset[0] + offset[1] * offset[1] < 0.25
            })
        })
    };
    let cells: Box<[[u32; 2]]> = (0..8)
        .flat_map(|middle| (0..8).map(move |low| [low, middle]))
        .filter(|cell| inside(*cell))
        .collect();
    assert!(cells.len() >= 16, "the disc holds many cells, not {}", cells.len());
    assert!(cells.len() < 64, "and not the whole square");
    cells
}

// Goal: the vortices solve their equations, so a pressure or depth that does not balance the turn,
// or a centre that does not move with the flow, fails before any scheme runs on them. Another drift
// or ω that the whole vortex follows is another solution and passes here: the ceilings, compared
// bitwise, hold those. Method: over each cell of 8 × 8 inside the vortex and the whole run, the
// change of the averages balances the fluxes through the faces, by a rule of 64 nodes along each
// direction, up to the derived error of the quadrature. Across the circle r = R the solution is
// continuously differentiable, and outside it is uniform. A flux with the wrong γ or g does not
// balance.
#[test]
fn the_vortices_satisfy_the_balance_laws() {
    let cells = cells_inside();
    let (gas, water) = (GasChoice::Row(GasSolver::Hllc), WaterChoice::Row(WaterSolver::Hlle));
    for cell in &cells {
        let found = [residual::<Euler, 5>(*cell, gas), residual::<ShallowWater, 4>(*cell, water)];
        for residual in found {
            let holds = residual <= VORTEX_BALANCE_ROUNDING;
            assert!(holds, "cell {cell:?}: the laws are balanced, not by {residual:e}");
        }
    }
    let gases = cells.iter().map(|cell| residual::<Euler, 5>(*cell, GasChoice::WrongGamma));
    let waters =
        cells.iter().map(|cell| residual::<ShallowWater, 4>(*cell, WaterChoice::HalfGravity));
    for residual in [gases.fold(0.0, larger), waters.fold(0.0, larger)] {
        let told = residual > 1.0e9 * VORTEX_BALANCE_ROUNDING;
        assert!(told, "a wrong constant is not balanced, by {residual:e}");
    }
}

/// Asserts that doubling the quadrature's nodes changes the averages of the vortex of `M` by at
/// most [`VORTEX_QUADRATURE_SHARE`] of each of `errors`, given with its N.
fn quadrature_is_below<M: Whirl<VARIABLES>, const VARIABLES: usize>(errors: [(CellCount, f64); 3]) {
    for (cells, error) in errors {
        let count = cells.value();
        assert!(error > 0.0, "a control errs");
        for time in [0.0, END_TIME] {
            let own = vortex_averages::<M, VARIABLES>(cells, time, 1);
            let finer = vortex_averages::<M, VARIABLES>(cells, time, 2);
            assert_eq!(own.len(), finer.len(), "the averages are of the same cells");
            let distances = own.iter().zip(&finer).map(|(once, twice)| (once - twice).abs());
            let moved = sum_compensated(distances) / f64::from(count * count);
            let holds = moved <= VORTEX_QUADRATURE_SHARE * error;
            assert!(holds, "N = {count}, t = {time}: moved by {moved:e}, the error is {error:e}");
        }
    }
}

/// The errors on the vortex of the Euler control with the least ceiling: MC with HLLC and SSP-RK3.
fn least_errors_of_gas() -> [(CellCount, f64); 3] {
    let mut ceilings = ERROR_CEILINGS_EULER_PLM;
    ceilings.sort_by(|one, other| one.vortex.total_cmp(&other.vortex));
    let EulerCeilings { limiter, solver, integrator, .. } = ceilings[0];
    let found = (limiter, solver, integrator);
    let expected = (Limiter::MonotonizedCentral, GasSolver::Hllc, SspRungeKutta::Three);
    assert_eq!(found, expected, "the most accurate control");
    let row = gas_row::<Plm<Central, Rk3>>(solver);
    let recipe = <Sound<Plm<Central, Rk3>, gas::Hllc>>::RECIPE;
    assert_eq!(recipe.flux, GasChoice::Row(solver), "the row's control");
    vortex_errors::<Euler, 5, 3>(row, recipe, RESOLUTIONS)
}

/// The errors on the vortex of the shallow water control with the least ceiling: MC with HLLC and
/// SSP-RK3.
fn least_errors_of_water() -> [(CellCount, f64); 3] {
    let mut ceilings = ERROR_CEILINGS_SHALLOW_WATER_PLM;
    ceilings.sort_by(|one, other| one.vortex.total_cmp(&other.vortex));
    let ShallowWaterCeilings { limiter, solver, integrator, .. } = ceilings[0];
    let found = (limiter, solver, integrator);
    let expected = (Limiter::MonotonizedCentral, WaterSolver::Hllc, SspRungeKutta::Three);
    assert_eq!(found, expected, "the most accurate control");
    let row = water_row::<Plm<Central, Rk3>>(solver);
    let recipe = <Sound<Plm<Central, Rk3>, water::Hllc>>::RECIPE;
    assert_eq!(recipe.flux, WaterChoice::Row(solver), "the row's control");
    vortex_errors::<ShallowWater, 4, 3>(row, recipe, RESOLUTIONS)
}

// Goal: the quadrature of the vortex's averages does not enter any error, so its ceilings and
// orders judge the scheme. Method: in both systems, doubling the nodes moves the averages by less
// than a thousandth of the error, on each grid, of the control with the least ceiling. No control
// has a smaller error on any grid (`every_vortex_control_passes_every_check_of_its_properties` and
// `every_hydrostatic_hllc_control_passes_the_checks_on_the_vortex`).
#[test]
fn the_vortex_averages_converge_below_every_controls_error() {
    quadrature_is_below::<Euler, 5>(least_errors_of_gas());
    quadrature_is_below::<ShallowWater, 4>(least_errors_of_water());
}

/// Asserts that the control `S` of `row` passes every check of it on the vortex, and that
/// `ceiling`, if it has one, is what its errors give with the digits of `scale`. Returns its error
/// on each grid.
fn passes<S, const VARIABLES: usize>(row: &Row, ceiling: Option<f64>, scale: f64) -> [f64; 3]
where
    S: BoxScheme,
    S::System: Whirl<VARIABLES>,
{
    let name = row.combination;
    let errors = scheme_errors::<S, VARIABLES>(row)
        .unwrap_or_else(|failure| panic!("{name}: the runs end: {failure}"));
    let failures = judged::<S, VARIABLES>(row, ceiling, &errors);
    assert!(failures.is_empty(), "{name}: {failures:?}");
    assert_eq!(ceiling.is_some(), row.properties.formal_order == 2, "{name}: order 2 has one");
    if let Some(recorded) = ceiling {
        let measured = vortex_ceiling(&errors, scale);
        assert_eq!(recorded.to_bits(), measured.to_bits(), "{name}: {recorded}, not {measured}");
    }
    errors.map(|(_, error)| error)
}

/// Asserts and returns what [`passes`] does, for the Euler control of the family `S` with the flux
/// `F`.
fn gas_passes<S: Family, F: gas::Solver>() -> [f64; 3] {
    let row = gas_row::<S>(F::SOLVER);
    let ceiling = euler_ceiling(&row.properties, F::SOLVER);
    passes::<GasControl<Sound<S, F>>, 5>(row, ceiling, 100.0)
}

/// Asserts and returns what [`gas_passes`] does, for shallow water.
fn water_passes<S: Family, F: water::Solver>() -> [f64; 3] {
    let row = water_row::<S>(F::SOLVER);
    let ceiling = water_ceiling(&row.properties, F::SOLVER);
    passes::<WaterControl<Sound<S, F>>, 4>(row, ceiling, 1000.0)
}

/// The errors on the vortex of the controls of one family, on each grid.
struct Errors {
    /// Those of Euler with LLF, HLLE and HLLC.
    gas: [[f64; 3]; 3],
    /// Those of shallow water with LLF and HLLE.
    water: [[f64; 3]; 2],
}

/// Asserts that every control of the family `S`, with each flux that the table's rows of the system
/// have, passes every check of its row on the vortex, and returns their errors.
fn family_passes<S: Family>() -> Errors {
    Errors {
        gas: [
            gas_passes::<S, gas::Llf>(),
            gas_passes::<S, gas::Hlle>(),
            gas_passes::<S, gas::Hllc>(),
        ],
        water: [water_passes::<S, water::Llf>(), water_passes::<S, water::Hlle>()],
    }
}

/// Asserts that no control in `all` has a smaller error than `least` on any grid.
fn none_is_below<'errors>(least: &[f64; 3], all: impl Iterator<Item = &'errors [f64; 3]>) {
    assert!(least.is_sorted_by(|coarse, fine| coarse > fine), "the error falls");
    for errors in all {
        let above = errors.iter().zip(least).all(|(error, bound)| error >= bound);
        assert!(above, "the errors {errors:?} are not all at least {least:?}");
    }
}

// Goal: every check on the vortex that a row selects passes a correct scheme of it, so no order and
// no ceiling fails everything, and each ceiling is what ADR-20261215-2128 records. Method: the
// unsplit controls of every row of the table of the two systems, donor cell and PLM with each
// limiter and integrator, with each flux of those rows, against the vortex's checks of the row; and
// each ceiling against 1.5 times the control's largest error · N² over all three grids, rounded up,
// bitwise. The controls share nothing and each is deterministic, so a thread per family changes the
// test's time alone. And the control with the least ceiling of the table's, MC with SSP-RK3 and
// HLLC or HLLE, has the smallest error on every grid, as
// `the_vortex_averages_converge_below_every_controls_error` takes Euler's to have, and
// `every_hydrostatic_hllc_control_passes_the_checks_on_the_vortex` the water's.
#[test]
fn every_vortex_control_passes_every_check_of_its_properties() {
    let families = thread::scope(|scope| {
        let running = [
            scope.spawn(family_passes::<Donor>),
            scope.spawn(family_passes::<Plm<Minmod, Rk2>>),
            scope.spawn(family_passes::<Plm<Minmod, Rk3>>),
            scope.spawn(family_passes::<Plm<VanLeer, Rk2>>),
            scope.spawn(family_passes::<Plm<VanLeer, Rk3>>),
            scope.spawn(family_passes::<Plm<Central, Rk2>>),
            scope.spawn(family_passes::<Plm<Central, Rk3>>),
        ];
        running.map(|family| family.join().unwrap_or_else(|failure| resume_unwind(failure)))
    });
    let rows_of =
        |system: System| TABLE.iter().filter(|row| row.properties.system == system).count();
    let gases = || families.iter().flat_map(|family| &family.gas);
    let waters = || families.iter().flat_map(|family| &family.water);
    assert_eq!(rows_of(System::Euler), gases().count(), "every Euler row has its control");
    assert_eq!(rows_of(System::ShallowWater), waters().count(), "and every row of the water");
    let [.., most_accurate] = &families;
    none_is_below(&most_accurate.gas[2], gases());
    none_is_below(&most_accurate.water[1], waters());
}

// Goal: the same for the seven rows of hydrostatic HLLC, which the table does not list yet. Method:
// as `every_vortex_control_passes_every_check_of_its_properties`, with the unsplit controls of
// shallow water with HLLC. And MC with SSP-RK3 and HLLC, which has the least ceiling, has the
// smallest error on every grid: of these controls, and next to the same with HLLE, which that test
// holds to have the smallest of the table's.
#[test]
fn every_hydrostatic_hllc_control_passes_the_checks_on_the_vortex() {
    let (errors, of_the_table) = thread::scope(|scope| {
        let of_the_table = scope.spawn(water_passes::<Plm<Central, Rk3>, water::Hlle>);
        let running = [
            scope.spawn(water_passes::<Donor, water::Hllc>),
            scope.spawn(water_passes::<Plm<Minmod, Rk2>, water::Hllc>),
            scope.spawn(water_passes::<Plm<Minmod, Rk3>, water::Hllc>),
            scope.spawn(water_passes::<Plm<VanLeer, Rk2>, water::Hllc>),
            scope.spawn(water_passes::<Plm<VanLeer, Rk3>, water::Hllc>),
            scope.spawn(water_passes::<Plm<Central, Rk2>, water::Hllc>),
            scope.spawn(water_passes::<Plm<Central, Rk3>, water::Hllc>),
        ];
        let errors = running.map(|row| row.join().unwrap_or_else(|failure| resume_unwind(failure)));
        (errors, of_the_table.join().unwrap_or_else(|failure| resume_unwind(failure)))
    });
    assert_eq!(rows_with("hydrostatic HLLC").len(), errors.len(), "every row has its control");
    let [.., most_accurate] = &errors;
    none_is_below(most_accurate, errors.iter().chain([&of_the_table]));
}

/// PLM with the slope `L` and SSP-RK2.
type Second<L> = Plm<L, Rk2>;

/// Asserts that PLM with the slope `L`, LLF and the axes taken one after the other fails the
/// observed order of its row in both systems.
fn split_fails<L: Slope>() {
    assert!(L::LIMITER.is_some(), "the slope is a row's");
    let of_gas = gas_row::<Second<L>>(GasSolver::Llf);
    let gases =
        check_euler_vortex::<GasControl<Split<Sound<Second<L>, gas::Llf>>>>(of_gas, GasSolver::Llf);
    assert_among(&gases, order_of(of_gas), "ratio is below 2^(p − δ)");
    let of_water = water_row::<Second<L>>(WaterSolver::Llf);
    let waters = check_shallow_water_vortex::<WaterControl<Split<Sound<Second<L>, water::Llf>>>>(
        of_water,
        WaterSolver::Llf,
    );
    assert_among(&waters, order_of(of_water), "ratio is below 2^(p − δ)");
}

// Goal: a scheme that takes a full step along one axis after the other fails, though it passes
// conservation and the embedding, and one that does so in the plane (z, x) alone fails there.
// Method: minmod, van Leer and MC with SSP-RK2 and LLF, the integrator and the flux with which the
// split scheme's order is the nearest to the bound, in both systems (`super::exact` has the ratios
// of shallow water with HLLC, measured once, which are all lower); and donor cell, split in (z, x)
// only, whose error there is not that in (x, y).
#[test]
fn a_control_split_by_axis_fails_the_order() {
    split_fails::<Minmod>();
    split_fails::<VanLeer>();
    split_fails::<Central>();
    let row = gas_row::<Donor>(GasSolver::Llf);
    let failures =
        check_euler_vortex::<GasControl<SplitInZx<Sound<Donor, gas::Llf>>>>(row, GasSolver::Llf);
    assert_among(&failures, order_of(row), "32 × 1 × 32 cells: L1 error");
    assert_eq!(failures.len(), 1, "it has no ceiling to fail");
}

// Goal: a scheme of the wrong gas, or under the wrong gravity, fails the ceilings. Method: PLM MC
// with SSP-RK2 and LLF's flux of a gas of γ = 5/3, and with half the pressure of the water.
#[test]
fn a_wrong_gamma_or_gravity_fails_the_ceilings() {
    let of_gas = gas_row::<Second<Central>>(GasSolver::Llf);
    let gases = check_euler_vortex::<GasControl<WrongConstant<Sound<Second<Central>, gas::Llf>>>>(
        of_gas,
        GasSolver::Llf,
    );
    assert_among(&gases, ceiling_of(of_gas), "above the ceiling");
    let of_water = water_row::<Second<Central>>(WaterSolver::Llf);
    let waters = check_shallow_water_vortex::<
        WaterControl<WrongConstant<Sound<Second<Central>, water::Llf>>>,
    >(of_water, WaterSolver::Llf);
    assert_among(&waters, ceiling_of(of_water), "above the ceiling");
}

/// Asserts of Euler what `the_public_error_ceiling_passes_a_control_and_fails_the_initial_state`
/// shows, with PLM MC, HLLC and SSP-RK2.
fn public_ceiling_of_gas() {
    let (cells, solver) = (CellCount::new(32), GasSolver::Hllc);
    let row = gas_row::<Second<Central>>(solver);
    let judge = |averages: [&[f64]; 5]| {
        euler_vortex_ceiling_on_averages(&row.properties, solver, cells, averages)
    };
    let problem = Plane::Flat.problem::<Euler, 5>(row, cells);
    let recipe = <Sound<Second<Central>, gas::Hllc>>::RECIPE;
    let mut ended = evolved(&problem, recipe, END_TIME);
    assert_eq!(judge(rows_of(&ended)), Ok(()), "the control passes");
    let check = ceiling_of(row);
    assert_fails(judge(rows_of(&problem.averages)), check, "above the ceiling");
    assert_fails(judge([&[]; 5]), check, "0 averages");
    ended[0] = f64::NAN;
    assert_fails(judge(rows_of(&ended)), check, "of cell 0 is NaN");
    let first = gas_row::<Donor>(solver);
    let start = rows_of(&problem.averages);
    let none = euler_vortex_ceiling_on_averages(&first.properties, solver, cells, start);
    assert_fails(none, ceiling_of(first), "no measured error ceiling");
    let failures =
        check_euler_vortex::<GasControl<Still<Sound<Second<Central>, gas::Hllc>>>>(row, solver);
    assert_among(&failures, order_of(row), "ratio is below");
    assert_among(&failures, check, "above the ceiling");
}

/// Asserts of shallow water what [`public_ceiling_of_gas`] does of Euler, with PLM MC, HLLE and
/// SSP-RK2.
fn public_ceiling_of_water() {
    let (cells, solver) = (CellCount::new(32), WaterSolver::Hlle);
    let row = water_row::<Second<Central>>(solver);
    let judge = |averages: [&[f64]; 4]| {
        shallow_water_vortex_ceiling_on_averages(&row.properties, solver, cells, averages)
    };
    let problem = Plane::Flat.problem::<ShallowWater, 4>(row, cells);
    let recipe = <Sound<Second<Central>, water::Hlle>>::RECIPE;
    let ended = evolved(&problem, recipe, END_TIME);
    assert_eq!(judge(rows_of(&ended)), Ok(()), "the control passes");
    let check = ceiling_of(row);
    assert_fails(judge(rows_of(&problem.averages)), check, "above the ceiling");
    let failures = check_shallow_water_vortex::<
        WaterControl<Still<Sound<Second<Central>, water::Hlle>>>,
    >(row, solver);
    assert_among(&failures, order_of(row), "ratio is below");
    assert_among(&failures, check, "above the ceiling");
}

// Goal: the ceiling on a program's own averages passes a correct scheme and fails one that never
// changes them, and so do the checks of the row: order and ceiling. For Euler, values that are
// missing or not finite, and a row of order 1, fail too. Method: PLM MC on 32 × 32 cells in both
// systems, its initial averages, and a control that takes no axis.
#[test]
fn the_public_error_ceiling_passes_a_control_and_fails_the_initial_state() {
    public_ceiling_of_gas();
    public_ceiling_of_water();
}

// Goal: the check of the oblique wave in 3D on a program's own averages passes a correct scheme and
// fails one that never changes them, and values that are missing or not finite. Method: PLM van
// Leer with HLLE and SSP-RK2 on 32³ cells, and its initial averages.
#[test]
fn the_public_wave_check_passes_a_control_and_fails_the_initial_state() {
    let cells = CellCount::new(WAVE_CELLS);
    let Courant(courant) = courant_of(gas_row::<Second<VanLeer>>(GasSolver::Hlle), 3);
    let setting = Setting { constant: GAMMA, boundary: Boundary::Periodic, courant };
    let grid = Grid::new([WAVE_CELLS; 3]);
    let problem = Euler::problem(grid, setting, space_averages(cells, 0.0));
    let mut ended = evolved(&problem, <Sound<Second<VanLeer>, gas::Hlle>>::RECIPE, END_TIME);
    assert_eq!(euler_wave_moved_correctly(rows_of(&ended)), Ok(()), "the control passes");
    let check = BoxCheck::Generic(Check::MovedCorrectly);
    let still = euler_wave_moved_correctly(rows_of(&problem.averages));
    assert_fails(still, check, "of the initial averages'");
    assert_fails(euler_wave_moved_correctly([&[]; 5]), check, "0 averages");
    ended[0] = f64::INFINITY;
    assert_fails(euler_wave_moved_correctly(rows_of(&ended)), check, "of cell 0 is inf");
}

/// The mean of f(s), s = `corner` + (x₁ + … + `x_d`) h over the unit cube of the d = `axes` shares
/// xₐ, with h = 1/N for N = `cells`: the integral of f times the density of the sum, a polynomial
/// on each of its d unit intervals, where f is one too, as the kinks of f lie at whole multiples of
/// h.
fn spline_mean(corner: f64, cells: CellCount, axes: u32) -> f64 {
    let spacing = f64::from(cells.value()).recip();
    let density = |piece: u32, part: f64| match (axes, piece) {
        (2, 0) => part,
        (2, 1) => 1.0 - part,
        (3, 0) => 0.5 * part * part,
        (3, 1) => 0.5 + part * (1.0 - part),
        (3, 2) => 0.5 * (1.0 - part) * (1.0 - part),
        _ => unreachable!("a sum of {axes} shares has {axes} pieces, not {piece}"),
    };
    let nodes = rule(1);
    let terms = (0..axes).flat_map(|piece| {
        nodes.iter().map(move |(part, weight)| {
            let sum = corner + spacing * (f64::from(piece) + part);
            weight * density(piece, *part) * profile(sum)
        })
    });
    let mean = sum_compensated(terms);
    assert!(mean > 0.0, "f is positive but at the whole numbers");
    assert!(mean < 1.0, "and at most 1");
    mean
}

// Goal: the averages of the oblique waves are exact up to their derived rounding, at both ends of
// the runs, in the cells that a kink of f crosses too. Method: the averages of ρ, or of hu, against
// the integral of f over the sum of the coordinates, by a rule that is exact for its degree.
#[test]
fn the_oblique_averages_are_those_of_the_density_of_the_sum() {
    let holds = |found: f64, corner: f64, (count, axes): (u32, u32)| {
        let exact = spline_mean(corner, CellCount::new(count), axes);
        let cells = (0..axes).fold(1.0, |cells, _| cells * f64::from(count));
        let bound = OBLIQUE_AVERAGE_ROUNDING * cells * f64::EPSILON;
        assert!((found - exact).abs() <= bound, "{corner}: {found}, not {exact}, within {bound:e}");
    };
    for time in [0.0, END_TIME] {
        for count in [32, 128] {
            let cells = CellCount::new(count);
            let gas = <Euler as Oblique>::plane_averages(cells, time);
            let water = <ShallowWater as Oblique>::plane_averages(cells, time);
            let along = &water[Grid::new([count, count, 1]).cells().to_usize()..];
            let grid = Grid::new([count, count, 1]);
            for (([low, middle, _], density), momentum) in grid.positions().zip(&gas).zip(along) {
                let corner = f64::from(low + middle) / f64::from(count);
                holds((density - 1.0) * 8.0, corner - 1.5 * time, (count, 2));
                holds((momentum * GRAVITY - 0.5) * 8.0, corner - time, (count, 2));
            }
        }
        let grid = Grid::new([WAVE_CELLS; 3]);
        let space = space_averages(CellCount::new(WAVE_CELLS), time);
        for ([low, middle, upper], density) in grid.positions().zip(&space) {
            let corner = f64::from(low + middle + upper) / f64::from(WAVE_CELLS);
            holds((density - 1.0) * 8.0, corner - 2.0 * time, (WAVE_CELLS, 3));
        }
    }
}
