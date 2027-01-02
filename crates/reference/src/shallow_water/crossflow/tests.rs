//! The tests of `super`: the verdict at its bound, a sound control, and the controls whose
//! transverse momentum is wrong over a bed that is not flat, each against every check of a
//! donor-cell row. `crate::shallow_water::tests` holds the flow's averages to a quadrature, and
//! runs the check on the sound control of every row.

use base::index::CellCount;

use super::{Distances, LABEL, TRANSVERSE, distances, verdict};
use crate::checks::hydrostatic::{
    Flaw, HydrostaticRusanov, KeepsTransverse, KeepsTransverseAlongY, Sound, SourceAcrossAlongY,
    StillAcross,
};
use crate::checks::run_shallow_water_checks;
use crate::contract::{Boundary, Method, Properties, System};
use crate::shallow_water::smooth::{
    RESOLUTIONS, check_shallow_water_bed, check_shallow_water_smooth,
};
use crate::shallow_water::{RiemannSolver, cases, check_shallow_water_exact, checks};

/// The properties of a donor-cell shallow water row.
const DONOR_CELL: Properties = Properties {
    system: System::ShallowWater,
    formal_order: 1,
    monotone: false,
    tvd: false,
    well_balanced: true,
    method: Method::DonorCellForwardEuler,
    boundaries: &[Boundary::Periodic, Boundary::Outflow],
};

/// The `ERROR` lines of every check of a donor-cell row with LLF that the control with the flaw `F`
/// fails.
fn lines_of<F: Flaw>() -> Box<[String]> {
    let solver = RiemannSolver::Llf;
    let generic = checks(&DONOR_CELL);
    assert!(!generic.is_empty(), "a row selects generic checks");
    let report = run_shallow_water_checks::<HydrostaticRusanov<F>>(&generic, &cases());
    let exact = check_shallow_water_exact::<HydrostaticRusanov<F>>(&DONOR_CELL);
    let smooth = check_shallow_water_smooth::<HydrostaticRusanov<F>>(&DONOR_CELL, solver);
    let over_a_bed = check_shallow_water_bed::<HydrostaticRusanov<F>>(&DONOR_CELL, solver);
    let anchored = exact.iter().chain(&smooth).chain(&over_a_bed).map(ToString::to_string);
    let lines: Box<[String]> =
        report.failures().iter().map(ToString::to_string).chain(anchored).collect();
    assert!(lines.iter().all(|line| line.starts_with("ERROR ")), "one line each: {lines:?}");
    lines
}

/// Asserts that the control with the flaw `F` fails one check of a donor-cell row, with a line that
/// starts with `start`.
fn fails_alone<F: Flaw>(start: &str) {
    assert!(start.starts_with("ERROR "), "a line names its check: {start}");
    let lines = lines_of::<F>();
    let [line] = &*lines else { panic!("one check fails it, not {}: {lines:#?}", lines.len()) };
    assert!(line.starts_with(start), "the line names the check and the run: {line}");
}

// Goal: hv may be ½ of v times the error of h from v h, and no more. Method: distances that are
// exact, 1 of h with ¼ of hv, and with the next number above; and none at all, which a scheme that
// changes nothing has.
#[test]
fn the_momentum_across_may_reach_its_bound() {
    assert_eq!(TRANSVERSE.to_bits(), 0.5_f64.to_bits(), "v");
    assert_eq!(verdict(64, Distances { depth: 1.0, transverse: 0.25 }), Ok(()), "at the bound");
    assert_eq!(verdict(64, Distances { depth: 0.0, transverse: 0.0 }), Ok(()), "no error");
    let above = Distances { depth: 1.0, transverse: 0.25_f64.next_up() };
    let message = verdict(64, above).expect_err("above the bound");
    assert!(message.starts_with("crossflow over a bump, N = 64, t = 0.25, along x"), "{message}");
    assert!(message.contains("above 2.500e-1"), "it says the bound: {message}");
}

// Goal: a sound scheme keeps the transverse velocity uniform, as the module's doc derives. Method:
// the control without a flaw. Its hv is ½ of its h bit for bit, since a product with ½ is exact,
// while its h errs. It passes every check of a donor-cell row, which the controls below fail.
#[test]
fn a_sound_scheme_keeps_the_transverse_velocity_uniform() {
    for count in RESOLUTIONS {
        let Distances { depth, transverse } =
            distances::<HydrostaticRusanov<Sound>>(CellCount::new(count))
                .expect("the control runs to the end");
        assert!(depth > 0.0, "N = {count}: donor cell smears the flow");
        assert_eq!(transverse.to_bits(), 0.0_f64.to_bits(), "N = {count}: hv is v h");
    }
    assert!(lines_of::<Sound>().is_empty(), "the sound control passes every check");
}

/// Asserts that the control with the flaw `F` fails the transverse momentum alone, and that at
/// every N its hv is at least `least` times v times its error of h from v h.
fn fails_across_alone<F: Flaw>(least: f64) {
    assert!(least > 0.5, "the check allows half of v times the error of h, not {least}");
    fails_alone::<F>(&format!("ERROR transverse-momentum: {LABEL}, N = 64"));
    for count in RESOLUTIONS {
        let Distances { depth, transverse } =
            distances::<HydrostaticRusanov<F>>(CellCount::new(count))
                .expect("the control runs to the end");
        let share = transverse / (TRANSVERSE * depth);
        assert!(share >= least, "N = {count}: {share} of v times the error of h");
    }
}

// Goal: a transverse momentum that gains the bed's source times v along y alone is caught. Method:
// that control against every check of a donor-cell row. Rotation alone fails it, and on the
// crossflow: the steady flow before it has v = 0, and the published cases a flat bed.
#[test]
fn a_source_across_the_bed_along_y_fails_rotation_on_the_crossflow() {
    fails_alone::<SourceAcrossAlongY>(&format!("ERROR rotation: {LABEL}, N = 64, along y"));
}

// Goal: a hydrostatic reconstruction that lowers h at a face and keeps hv is caught, although it is
// the same along x and y and converges at order 1. Method: that control against every check of a
// donor-cell row. The transverse momentum alone fails it: at every N its hv is more than 3 times v
// times its error of h from v h, where the check allows half of that error.
#[test]
fn a_reconstruction_that_keeps_the_transverse_momentum_fails_the_crossflow_alone() {
    fails_across_alone::<KeepsTransverse>(3.0);
}

// Goal: a scheme that leaves hv as it is where the bed is not flat is caught, although hv then has
// no error at all on this steady flow. Method: that control against every check of a donor-cell
// row. The transverse momentum alone fails it: h moves and hv does not, so hv is as far from v h
// as v times the error of h, where the check allows half of that.
#[test]
fn a_transverse_momentum_that_stands_still_over_the_bed_fails_the_crossflow_alone() {
    fails_across_alone::<StillAcross>(0.999);
}

// Goal: the same reconstruction along y alone is caught too. Method: that control against every
// check of a donor-cell row. The transverse momentum is checked along x, where it is sound, so
// rotation alone fails it, on the crossflow.
#[test]
fn a_reconstruction_that_keeps_it_along_y_alone_fails_rotation_on_the_crossflow() {
    fails_alone::<KeepsTransverseAlongY>(&format!("ERROR rotation: {LABEL}, N = 64, along y"));
}
