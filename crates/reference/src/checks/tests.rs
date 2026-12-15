//! The self-tests of the generic checks: each bad scheme fails the check that targets it, and
//! upwind passes every check, so a check that does nothing or always fails is caught. The shift
//! scheme, upwind at ν = 1, passes every check but the step count, whose limit it breaks.
//!
//! Each scheme's test runs the M0 row's selection ([`select`]) on the square pulse on
//! [0.3, 0.45), advanced by t = 0.3 at N = 32, 64 and 128, with both signs of a, and asserts the
//! exact set of checks that fail. The other tests check the selection, the `ERROR` line, the run
//! conditions, and that every boundary type has a check of its own; the boundary checks
//! themselves are proved in `crate::advection`.

use super::schemes::{
    AlwaysAlongY, AxisDependent, CountsStages, Flaw, IgnoresAxis, LargeStep, Leaks,
    MirrorAsymmetric, NoOp, NonMonotone, Nondeterministic, ProducesNan, Shift, ShortStep, Sound,
    SpeedUnderestimated, Upwind,
};
use super::{Case, Check, Report, boundary_checks, run_check, run_checks, select};
use crate::combinations::TABLE;
use crate::contract::{Boundary, Initial, Properties};

/// The ends of the unit square pulse, as in the plan's moved-correctly check: by
/// [`END_TIME`] it moves twice its width.
const PULSE: (f64, f64) = (0.3, 0.45);

/// The end time of the pulse runs.
const END_TIME: f64 = 0.3;

/// The cell averages of the unit square pulse on [`PULSE`] at `cells` cells: the overlap of
/// each cell with the pulse, divided by Δx.
fn pulse(cells: u32) -> Initial {
    let count = f64::from(cells);
    let (start, end) = PULSE;
    assert!(cells > 0, "the pulse needs at least one cell");
    let averages: Box<[f64]> = (0..cells)
        .map(|cell| {
            let left = f64::from(cell) / count;
            let right = f64::from(cell + 1) / count;
            let low = if start > left { start } else { left };
            let high = if end < right { end } else { right };
            let overlap = high - low;
            if overlap > 0.0 { overlap * count } else { 0.0 }
        })
        .collect();
    assert!(averages.iter().all(|average| *average >= 0.0), "the pulse is not negative");
    Initial::new(averages)
}

/// The pulse case at N = 32, 64 and 128.
fn cases() -> [Case; 1] {
    let initials: Box<[Initial]> = [32, 64, 128].into_iter().map(pulse).collect();
    [Case::new("pulse", END_TIME, initials)]
}

/// Runs the checks that the M0 row selects on upwind with defect `F`.
fn report<F: Flaw>() -> Report {
    let properties = TABLE[0].properties;
    run_checks::<Upwind<F>>(&select(&properties), &cases())
}

/// Asserts that exactly `expected` failed, printing the `ERROR` lines if not.
fn assert_failed(report: &Report, expected: &[Check]) {
    for failure in report.failures() {
        eprintln!("{failure}");
    }
    assert_eq!(&*report.failed_checks(), expected, "the checks that fail");
}

// Goal: the positive control, upwind in its LLF form at ν = 0.45, the M0 scheme itself, passes
// every check that its row selects, so none fails a correct scheme (all tiers of ADR-0007 that
// the generic checks cover). Method: run the M0 selection on the pulse and assert no failure.
#[test]
fn upwind_passes_every_generic_check() {
    let passed = report::<Sound>();
    assert_failed(&passed, &[]);
    passed.assert_passed();
}

// Goal: the shift scheme, upwind at ν = 1, which moves the pulse by whole cells exactly and
// shortens only its last step, passes mirror symmetry, rotation, determinism, conservation and
// the maximum principle, the positive control the plan names for them. Method: run each of
// those checks, and finite first and the wave-speed bound, alone; with ν = 1 it takes fewer
// steps than ν = 0.45 allows, so step count, which it is not a control for, is all it fails.
#[test]
fn the_shift_scheme_passes_its_checks() {
    let cases = cases();
    let controlled = [
        Check::Finite,
        Check::Conservation,
        Check::Determinism,
        Check::MirrorSymmetry,
        Check::Rotation,
        Check::MaximumPrinciple,
        Check::WaveSpeedBound,
    ];
    for check in controlled {
        let outcome = run_check::<Upwind<Shift>>(check, &cases);
        assert!(outcome.is_ok(), "the shift scheme passes {check}: {outcome:?}");
    }
    assert_failed(&report::<Shift>(), &[Check::StepCount]);
}

// Goal: a scheme that does nothing fails (ADR-0007: a no-op solver must fail). Method: the
// no-op takes no step and reports no wave speed, so it fails the step count and the
// wave-speed bound. A no-op that counted its steps and reported |a| would pass every generic
// check; four checks that compare with the exact solution catch it: moved correctly, the
// observed order, the error ceiling and the periodic check (`crate::advection` tests it).
#[test]
fn a_no_op_scheme_fails() {
    assert_failed(&report::<NoOp>(), &[Check::StepCount, Check::WaveSpeedBound]);
}

// Goal: a NaN fails finite first, in every check, so no comparison passes on it (invariants
// tier). Method: upwind that writes a NaN after each step; every check reports it as finite
// first.
#[test]
fn a_scheme_that_produces_nan_fails() {
    let failed = report::<ProducesNan>();
    assert_eq!(failed.failures().len(), select(&TABLE[0].properties).len(), "every check fails");
    assert_failed(&failed, &[Check::Finite]);
}

// Goal: a scheme that loses mass fails conservation (invariants tier). Method: upwind that
// loses 10⁻⁶ of every average per step, far above C_mass ε scale per step.
#[test]
fn a_non_conservative_scheme_fails() {
    assert_failed(&report::<Leaks>(), &[Check::Conservation]);
}

// Goal: a scheme that rounds differently for a < 0 than for a > 0 fails mirror symmetry,
// bitwise (symmetry tier). Method: upwind whose flux for a < 0 is a u_R, equal to the LLF
// formula in exact arithmetic but rounded differently.
#[test]
fn a_mirror_asymmetric_scheme_fails() {
    assert_failed(&report::<MirrorAsymmetric>(), &[Check::MirrorSymmetry]);
}

// Goal: a scheme that rounds differently along z fails rotation, bitwise (symmetry tier,
// ADR-0042 point 4). Method: upwind that writes its update as ū − λ F₊ + λ F₋ along z.
#[test]
fn an_axis_dependent_scheme_fails() {
    assert_failed(&report::<AxisDependent>(), &[Check::Rotation]);
}

// Goal: a scheme that ignores the problem's axis and always runs along x fails rotation, though
// its runs along y and z are bitwise its run along x (ADR-0042 point 4). Method: upwind that
// runs and reports its cells along x whatever the axis; rotation must fail on the cells it
// reports along y, and no other check may fail.
#[test]
fn a_scheme_that_ignores_the_axis_fails_rotation() {
    let failed = report::<IgnoresAxis>();
    assert_failed(&failed, &[Check::Rotation]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("does not run along y"), "rotation names the axis: {message}");
}

// Goal: rotation also checks the run along x, which the runs along y and z are compared with,
// so a scheme that runs along another axis when asked for x fails (ADR-0042 point 4). Method:
// upwind that runs and reports its cells along y whatever the axis; rotation must fail on the
// run along x, and no other check may fail.
#[test]
fn a_scheme_that_runs_along_y_for_x_fails_rotation() {
    let failed = report::<AlwaysAlongY>();
    assert_failed(&failed, &[Check::Rotation]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("does not run along x"), "rotation names the axis: {message}");
}

// Goal: a scheme whose result depends on the run fails determinism (determinism tier). Method:
// upwind that perturbs its first average by a different multiple of 2⁻⁶⁰ in each instance.
// Every bitwise check compares two instances, so mirror symmetry and rotation fail as well.
#[test]
fn a_nondeterministic_scheme_fails() {
    let expected = [Check::Determinism, Check::MirrorSymmetry, Check::Rotation];
    assert_failed(&report::<Nondeterministic>(), &expected);
}

// Goal: a scheme that steps past the CFL limit of the configured ν fails the step count
// (invariants tier). Method: upwind at 2ν = 0.9, still stable, which takes about half the
// steps that ν = 0.45 requires.
#[test]
fn a_large_step_scheme_fails_the_step_count() {
    assert_failed(&report::<LargeStep>(), &[Check::StepCount]);
}

// Goal: a scheme that reports more steps than it takes fails the step count, so an overcount
// cannot widen the conservation and overshoot bounds, which grow with the count (invariants
// tier). Method: upwind that counts two steps for each, as if it counted the stages of a
// two-stage integrator.
#[test]
fn an_overcounting_scheme_fails_the_step_count() {
    assert_failed(&report::<CountsStages>(), &[Check::StepCount]);
}

// Goal: a scheme whose step is shorter than the plan's ν Δx / |a| by enough to raise the count
// fails the step count's upper bound (invariants tier). Method: upwind at ν = 0.4 for the
// problem's 0.45, which takes 24 steps at N = 32 where the bounds allow 22.
#[test]
fn a_short_step_scheme_fails_the_step_count() {
    assert_failed(&report::<ShortStep>(), &[Check::StepCount]);
}

// Goal: a scheme that overshoots fails the maximum principle (invariants tier, TVD / maximum
// principle). Method: Lax–Wendroff, conservative and symmetric but not monotone, which
// oscillates at the pulse's jumps far beyond the round-off margin.
#[test]
fn a_non_monotone_scheme_fails_the_maximum_principle() {
    assert_failed(&report::<NonMonotone>(), &[Check::MaximumPrinciple]);
}

// Goal: a wave-speed bound below the true speed fails (invariants tier, CFL ≥ true maximum
// eigenvalue). Method: upwind that reports |a| / 2 and otherwise steps correctly.
#[test]
fn an_underestimated_speed_fails_the_wave_speed_bound() {
    assert_failed(&report::<SpeedUnderestimated>(), &[Check::WaveSpeedBound]);
}

// Goal: the properties, not the implementer, choose the checks: monotone adds the maximum
// principle and the rest always run. Method: select for the M0 row and for the same row
// declared not monotone, and compare the sets.
#[test]
fn properties_choose_the_checks() {
    let monotone = TABLE[0].properties;
    assert!(monotone.monotone, "the M0 row is monotone");
    assert_eq!(&*select(&monotone), Check::GENERIC, "a monotone scheme gets every generic check");
    let oscillating = Properties { monotone: false, ..monotone };
    let expected: Box<[Check]> =
        Check::GENERIC.into_iter().filter(|check| *check != Check::MaximumPrinciple).collect();
    assert_eq!(select(&oscillating), expected, "without monotone, no maximum principle");
    let second_order = Properties { formal_order: 2, monotone: false, ..monotone };
    assert_eq!(select(&second_order), expected, "the order adds no generic check");
}

// Goal: a monotone claim of second order is refused, since no monotone scheme exceeds first
// order (Harten, Hyman and Lax 1976). Method: select for such properties; the assertion fires.
#[test]
#[should_panic(expected = "a monotone scheme is at most first order")]
fn a_monotone_second_order_claim_is_refused() {
    let claim = Properties { formal_order: 2, monotone: true, boundaries: &[Boundary::Periodic] };
    let selected = select(&claim);
    assert!(selected.is_empty(), "unreachable: the claim must be refused");
}

// Goal: a failure is one greppable line that starts with `ERROR` and names its check (ADR-0007,
// Rules for writing references). Method: format the step-count failure of the large-step
// scheme.
#[test]
fn a_failure_is_one_error_line() {
    let failure = run_check::<Upwind<LargeStep>>(Check::StepCount, &cases())
        .expect_err("the large-step scheme fails the step count");
    let line = failure.to_string();
    assert!(line.starts_with("ERROR step-count: pulse, N = 32"), "the line: {line}");
    assert!(!line.contains('\n'), "the failure is one line: {line}");
}

// Goal: a case coarser than the run conditions allow is refused (the plan's run conditions: no
// resolution coarser than N = 32). Method: a case at N = 16 and 32; the assertion fires.
#[test]
#[should_panic(expected = "coarser than 32")]
fn a_case_coarser_than_32_cells_is_refused() {
    let initials: Box<[Initial]> = [16, 32].into_iter().map(pulse).collect();
    let case = Case::new("pulse", END_TIME, initials);
    assert!(case.initials().is_empty(), "unreachable: the case must be refused");
}

// Goal: each boundary type this test lists, declared alone, selects a check of its own
// (ADR-0007: each boundary type gets its own reference). The guarantee for every variant is not
// this test but the exhaustive `match` of `boundary_checks`, which fails to compile on a new
// variant until it selects checks. Method: the test lists the variants by hand and asserts that
// each selects at least one check (`boundary_checks` itself asserts that none is generic); its
// own `match` only reminds whoever adds a variant to list it.
#[test]
fn each_declared_boundary_has_a_check() {
    let every = [Boundary::Periodic];
    for boundary in every {
        let declared: &'static [Boundary] = match boundary {
            Boundary::Periodic => &[Boundary::Periodic],
        };
        let properties = Properties { boundaries: declared, ..TABLE[0].properties };
        let selected = boundary_checks(&properties);
        assert!(!selected.is_empty(), "{boundary:?} selects a check of its own");
    }
}
