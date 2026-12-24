//! The self-tests of the generic checks: each bad scheme fails the check that targets it, and
//! upwind passes every check, so a check that does nothing or always fails is caught. The shift
//! scheme, upwind at ν = 1, passes every check but the step count, whose limit it breaks.
//!
//! Each scheme's test runs the M0 row's selection ([`select`]) on the square pulse on
//! [0.3, 0.45), advanced by t = 0.3 at N = 32, 64 and 128, with both signs of a, and asserts the
//! exact set of checks that fail. The other tests check the selection, the `ERROR` line, the run
//! conditions, and that every boundary type has a check of its own or is refused; advection's
//! boundary checks themselves are proved in `crate::advection`, and Burgers' below.
//!
//! The Burgers tests do the same for Burgers' contract: Godunov's method (`super::godunov`)
//! passes every check that a monotone donor-cell row selects, and each of its bad variants fails
//! the check that targets it, on a smooth profile and three Riemann problems, advanced to t = ¼
//! at N = 32, 64 and 128. These checks compare a scheme's runs with each other and with the
//! data, so a Burgers scheme that keeps its averages where they are passes them too, and
//! Godunov's passing them is no evidence that it moves the solution correctly. The checks
//! against the exact solution that show that come with `m1-reference-exact`. The wrong wraps run
//! on `crate::burgers::cases` itself, the cases a Burgers row's checks run on.
//!
//! The Euler tests do the same for Euler's contract: Rusanov's scheme (`super::rusanov`) passes
//! every check that a donor-cell row selects, and each of its bad variants fails the check that
//! targets it, on a smooth profile and three Riemann problems, periodic and with outflow
//! boundaries, at N = 32, 64 and 128. As for Burgers, that is no evidence that a scheme moves the
//! solution correctly.
//!
//! The shallow water tests do the same for shallow water's contract, with Rusanov's scheme with
//! hydrostatic reconstruction (`super::hydrostatic`), on smooth water over a hill, Riemann problems
//! over a flat bed and water on a slope, and on the lakes of `super::lake`.

use super::contracts::Stepped;
use super::euler::SteppedEuler;
use super::godunov::{self, Godunov};
use super::hydrostatic::{self, HydrostaticRusanov};
use super::plm::{Central, Fromm, Plm, Rk3};
use super::rusanov::{self, Rusanov};
use super::schemes::{
    Alternating, AlwaysAlongY, AxisDependent, CountsStages, Flaw, IgnoresAxis, LargeStep, Leaks,
    MirrorAsymmetric, NoOp, NonMonotone, Nondeterministic, ProducesNan, Shift, ShortStep, Sound,
    SpeedUnderestimated, Upwind,
};
use super::shallow_water::SteppedShallowWater;
use super::{
    Case, Check, Report, boundary_checks, run, run_burgers_check, run_burgers_checks, run_check,
    run_checks, run_euler_check, run_euler_checks, run_shallow_water_check,
    run_shallow_water_checks, select,
};
use crate::advection::{Profile, Shape, initial};
use crate::burgers;
use crate::combinations::TABLE;
use crate::contract::{
    Axis, Boundary, BurgersProblem, Courant, EulerInitial, EulerProblem, EulerVariable, Initial,
    Limiter, Method, Properties, ShallowWaterInitial, ShallowWaterProblem, ShallowWaterVariable,
    SspRungeKutta, System, euler_row, shallow_water_row,
};
use crate::thresholds::COURANT_NUMBER;

/// The method of the M0 row, donor cell with forward Euler.
const M0_METHOD: Method = Method::DonorCellForwardEuler;

/// Conservation, with the M0 row's round-off.
const CONSERVATION: Check = Check::Conservation { method: M0_METHOD };

/// The maximum principle, with the M0 row's round-off.
const RANGE_CHECK: Check = Check::MaximumPrinciple { method: M0_METHOD };

/// The total-variation check, with the M0 row's round-off.
const VARIATION_CHECK: Check = Check::TotalVariation { method: M0_METHOD };

/// PLM with MC and SSP-RK3, a TVD method of order 2.
const PLM_MC_SSP_RK3: Method =
    Method::Plm { limiter: Limiter::MonotonizedCentral, integrator: SspRungeKutta::Three };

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

/// Asserts that exactly `expected` failed, naming the `ERROR` lines if not.
fn assert_failed(report: &Report, expected: &[Check]) {
    assert_eq!(&*report.failed_checks(), expected, "the checks that fail:\n{report}");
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
        CONSERVATION,
        Check::Determinism,
        Check::MirrorSymmetry,
        Check::Rotation,
        RANGE_CHECK,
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
    assert_failed(&report::<Leaks>(), &[CONSERVATION]);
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

// Goal: determinism compares two runs made one after the other, not one with a run that the report
// shares, which other runs separate from it (determinism tier). Method: upwind that perturbs its
// first average in every second instance. The finite check first makes one instance for each of the
// six runs, three resolutions with two speeds, so instances an even count apart would agree.
#[test]
fn a_scheme_that_alternates_fails_determinism() {
    let checks = [Check::Finite, Check::Determinism];
    let failed = run_checks::<Upwind<Alternating>>(&checks, &cases());
    assert_failed(&failed, &[Check::Determinism]);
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
// principle). Method: Lax–Wendroff, conservative and symmetric but neither monotone nor TVD,
// which oscillates at the pulse's jumps far beyond the round-off margin, so the total variation
// fails too.
#[test]
fn a_non_monotone_scheme_fails_the_maximum_principle() {
    assert_failed(&report::<NonMonotone>(), &[RANGE_CHECK, VARIATION_CHECK]);
}

// Goal: the round-off margins of a PLM method still fail the schemes that break their checks,
// so a PLM margin wired far too wide is caught (invariants tier). Method: run conservation on
// the leaking scheme, and the maximum principle and the total-variation check on Lax–Wendroff,
// each with PLM MC and SSP-RK3, whose margins are the widest of the PLM methods.
#[test]
fn the_plm_margins_fail_the_flawed_schemes() {
    let method = PLM_MC_SSP_RK3;
    let leaking = run_check::<Upwind<Leaks>>(Check::Conservation { method }, &cases());
    assert!(leaking.is_err(), "the leaking scheme fails conservation with {method}");
    for check in [Check::MaximumPrinciple { method }, Check::TotalVariation { method }] {
        let failure = run_check::<Upwind<NonMonotone>>(check, &cases()).expect_err("overshoots");
        assert_eq!(failure.check, check, "Lax–Wendroff fails {check} itself: {failure}");
    }
}

// Goal: a wave-speed bound below the true speed fails (invariants tier, CFL ≥ true maximum
// eigenvalue). Method: upwind that reports |a| / 2 and otherwise steps correctly.
#[test]
fn an_underestimated_speed_fails_the_wave_speed_bound() {
    assert_failed(&report::<SpeedUnderestimated>(), &[Check::WaveSpeedBound]);
}

// Goal: the properties, not the implementer, choose the checks: TVD adds the maximum principle
// and the total-variation check, and the rest always run. Method: select for the M0 row, which
// is monotone and TVD, and for the same row declared neither, and compare the sets.
#[test]
fn properties_choose_the_checks() {
    let monotone = TABLE[0].properties;
    assert!(monotone.monotone, "the M0 row is monotone");
    assert!(monotone.tvd, "the M0 row is TVD");
    let generic = Check::generic(System::Advection, monotone.method);
    assert_eq!(select(&monotone), generic, "a TVD scheme gets every generic check");
    let oscillating = Properties { monotone: false, tvd: false, ..monotone };
    let expected: Box<[Check]> = generic
        .into_iter()
        .filter(|check| *check != RANGE_CHECK && *check != VARIATION_CHECK)
        .collect();
    assert_eq!(select(&oscillating), expected, "without TVD, neither of its two checks");
    let second_order = Properties { formal_order: 2, monotone: false, tvd: false, ..monotone };
    assert_eq!(select(&second_order), expected, "the order adds no generic check");
}

// Goal: a TVD claim selects both checks that TVD implies, the maximum principle and the total
// variation, with the round-off of the row's method, for a monotone first-order row and for a
// second-order row that is TVD and not monotone. Method: select for the M0 row and for a PLM
// row with MC and SSP-RK3.
#[test]
fn a_tvd_claim_selects_the_total_variation_check_and_the_maximum_principle() {
    let monotone = TABLE[0].properties;
    let tvd = Properties {
        formal_order: 2,
        monotone: false,
        tvd: true,
        method: PLM_MC_SSP_RK3,
        ..monotone
    };
    for (properties, method) in [(monotone, M0_METHOD), (tvd, PLM_MC_SSP_RK3)] {
        let selected = select(&properties);
        for check in [Check::MaximumPrinciple { method }, Check::TotalVariation { method }] {
            assert!(selected.contains(&check), "a TVD claim selects {check} for {method}");
        }
        assert_eq!(
            selected,
            Check::generic(System::Advection, method),
            "and every other generic check"
        );
    }
}

// Goal: a monotone claim of second order is refused, since no monotone scheme exceeds first
// order (Harten, Hyman and Lax 1976). Method: select for such properties; the assertion fires.
#[test]
#[should_panic(expected = "a monotone scheme is at most first order")]
fn a_monotone_second_order_claim_is_refused() {
    let claim = Properties {
        system: System::Advection,
        formal_order: 2,
        monotone: true,
        tvd: true,
        well_balanced: false,
        method: PLM_MC_SSP_RK3,
        boundaries: &[Boundary::Periodic],
    };
    let selected = select(&claim);
    assert!(selected.is_empty(), "unreachable: the claim must be refused");
}

// Goal: a monotone claim without TVD is refused, since a monotone scheme is TVD (Harten 1983),
// so the claim would skip the checks that monotone implies. Method: the M0 row with tvd
// false; the assertion fires.
#[test]
#[should_panic(expected = "a monotone scheme is TVD")]
fn a_monotone_claim_without_tvd_is_refused() {
    let claim = Properties { tvd: false, ..TABLE[0].properties };
    assert!(claim.monotone, "the claim is monotone");
    let selected = select(&claim);
    assert!(selected.is_empty(), "unreachable: the claim must be refused");
}

// Goal: the total-variation check fails a scheme that is second order and conservative but not
// TVD (invariants tier, TVD). Method: Fromm, PLM with the unlimited central slope (Δ⁻ + Δ⁺)/2, with
// SSP-RK3, whose oscillations at the pulse's jumps raise its total variation far above round-off;
// the control with MC passes.
#[test]
fn an_unlimited_central_slope_scheme_fails_the_total_variation_check() {
    let check = Check::TotalVariation { method: PLM_MC_SSP_RK3 };
    let failure = run_check::<Plm<Fromm, Rk3>>(check, &cases()).expect_err("Fromm is not TVD");
    assert_eq!(failure.check, check, "Fromm fails the check itself: {failure}");
    assert!(failure.to_string().contains("total variation"), "the line says so: {failure}");
    assert_eq!(run_check::<Plm<Central, Rk3>>(check, &cases()), Ok(()), "MC is TVD");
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
// variant until an arm says what checks it. Outflow is not listed: a scalar law refuses it, and
// Euler's check of it is not a `Check` (`crate::euler::exact_checks`). Method: the test lists the
// variants by hand and asserts that each selects at least one check (`boundary_checks` itself
// asserts that none is generic); its own `match` only reminds whoever adds a variant to list it.
#[test]
fn each_declared_boundary_has_a_check() {
    let every = [Boundary::Periodic];
    for boundary in every {
        let declared: &'static [Boundary] = match boundary {
            Boundary::Periodic => &[Boundary::Periodic],
            // Euler's own check, which `crate::euler::exact_checks` selects and `crate::euler`
            // tests; the scalar laws refuse it (`a_declared_outflow_boundary_is_refused`).
            Boundary::Outflow => &[Boundary::Outflow],
        };
        let properties = Properties { boundaries: declared, ..TABLE[0].properties };
        let selected = boundary_checks(&properties);
        assert!(!selected.is_empty(), "{boundary:?} selects a check of its own");
    }
}

/// The end time of the Burgers runs: before the smooth profile breaks, at t = 0.65.
const BURGERS_END_TIME: f64 = 0.25;

/// The resolutions of the Burgers runs.
const BURGERS_RESOLUTIONS: [u32; 3] = [32, 64, 128];

/// The properties of a donor-cell Burgers row whose flux is monotone, such as Godunov's: first
/// order, monotone and TVD.
const MONOTONE_BURGERS: Properties = Properties {
    system: System::Burgers,
    formal_order: 1,
    monotone: true,
    tvd: true,
    well_balanced: false,
    method: M0_METHOD,
    boundaries: &[Boundary::Periodic],
};

/// The smooth Burgers data 1 + ½ u₀, with u₀ = 16 x² (1 − x)² the advection runs' smooth
/// profile, at `cells` cells: in [1, 3/2], it steepens where u₀′ < 0 and breaks first at
/// t = −1 / min(½ u₀′) = 3√3/8 ≈ 0.65, after the runs end.
fn burgers_smooth(cells: u32) -> Initial {
    let smooth = initial(Profile { shape: Shape::Smooth, rotation: 0 }, cells);
    let averages: Box<[f64]> =
        smooth.averages().iter().map(|average| 1.0 + 0.5 * average).collect();
    assert!(averages.iter().all(|average| *average >= 1.0), "the smooth data is at least 1");
    Initial::new(averages)
}

/// The Riemann data `left` on [0, ½) and `right` on [½, 1), at `cells` cells, an even number, so
/// that ½ is a cell edge. On the periodic row the jump at x = 0 is the reversed problem.
fn riemann(cells: u32, (left, right): (f64, f64)) -> Initial {
    assert!(cells.is_multiple_of(2), "x = ½ is a cell edge");
    let averages: Box<[f64]> =
        (0..cells).map(|cell| if 2 * cell < cells { left } else { right }).collect();
    assert_eq!(averages.len(), usize::try_from(cells).expect("cells fit"), "one average per cell");
    Initial::new(averages)
}

/// The Burgers cases: the smooth profile, and the Riemann problems 2 | 1 (a shock moving right
/// at 3/2, a rarefaction at the wrap), −1 | 1 (a transonic rarefaction, a standing shock at the
/// wrap) and 2 | −1 (a shock moving right at ½, a transonic rarefaction at the wrap).
fn burgers_cases() -> [Case; 4] {
    let smooth: Box<[Initial]> = BURGERS_RESOLUTIONS.into_iter().map(burgers_smooth).collect();
    let jumps = |states: (f64, f64)| -> Box<[Initial]> {
        BURGERS_RESOLUTIONS.into_iter().map(|cells| riemann(cells, states)).collect()
    };
    let cases = [
        Case::new("smooth", BURGERS_END_TIME, smooth),
        Case::new("riemann 2 | 1", BURGERS_END_TIME, jumps((2.0, 1.0))),
        Case::new("riemann -1 | 1", BURGERS_END_TIME, jumps((-1.0, 1.0))),
        Case::new("riemann 2 | -1", BURGERS_END_TIME, jumps((2.0, -1.0))),
    ];
    for (position, case) in cases.iter().enumerate() {
        let named = cases.iter().take(position).any(|earlier| earlier.label() == case.label());
        assert!(!named, "the label {} names one case, as its ERROR lines do", case.label());
        assert_eq!(case.initials().len(), BURGERS_RESOLUTIONS.len(), "every resolution runs");
    }
    cases
}

/// Runs the checks that a monotone donor-cell Burgers row selects on Godunov's method with
/// defect `F`.
fn burgers_report<F: godunov::Flaw>() -> Report {
    run_burgers_checks::<Godunov<F>>(&select(&MONOTONE_BURGERS), &burgers_cases())
}

// Goal: the positive control, Godunov's method for Burgers at ν = 3/10, written independently of
// `kernels`, passes every generic check that a monotone donor-cell row selects, the entropy
// decay and the step rule included, so none fails a correct scheme (the M1 plan's Controls).
// Method: run the selection on the smooth profile and the three Riemann problems.
#[test]
fn godunov_burgers_passes_every_generic_check_of_its_properties() {
    let selected = select(&MONOTONE_BURGERS);
    assert_eq!(selected, Check::generic(System::Burgers, M0_METHOD), "every generic check");
    let passed = burgers_report::<godunov::Sound>();
    assert_failed(&passed, &[]);
    passed.assert_passed();
}

// Goal: a scheme that reflects without negating fails Burgers' mirror check, which negates as
// well as reflects (symmetry tier; the M1 plan, Controls). Method: the scheme with the
// antisymmetric flux (u_L − u_R)(8 + (u_L + u_R))/16 runs the Riemann data 2 | −1 reflected to
// −1 | 2 to its forward run reflected, bit for bit, so a check that only reflected would pass it;
// it fails mirror symmetry and nothing else. And Godunov's run from the reflected data is not its
// forward run reflected, since −u(1 − x, t), not u(1 − x, t), solves Burgers' equation, so a
// check that only reflected would fail the correct scheme.
#[test]
fn a_burgers_mirror_without_negation_fails() {
    let reflects = reflects_bitwise::<godunov::ReflectsWithoutNegating>();
    assert!(reflects, "the antisymmetric flux's run of reflected data is its run reflected");
    let failed = burgers_report::<godunov::ReflectsWithoutNegating>();
    assert_failed(&failed, &[Check::MirrorSymmetry]);
    let godunov = reflects_bitwise::<godunov::Sound>();
    assert!(!godunov, "a reflection without negation is not a Burgers run's mirror image");
}

// Goal: Burgers' mirror check is bitwise, so a rounding asymmetry between the signs of ū fails
// it (symmetry tier; the M1 plan, Numerics). Method: Godunov's method written ū − λ F₊ + λ F₋
// where ū < 0, and ū − λ (F₊ − F₋) elsewhere, fails mirror symmetry and nothing else.
#[test]
fn a_burgers_mirror_asymmetric_rounding_fails() {
    assert_failed(&burgers_report::<godunov::SignDependent>(), &[Check::MirrorSymmetry]);
}

/// Whether the run of Godunov's method with defect `F` from the Riemann data 2 | −1 at N = 32
/// reflected, not negated, to −1 | 2 is its forward run reflected, bit for bit. The smooth data
/// would not do: its averages at N = 32 are their own mirror image, bit for bit.
fn reflects_bitwise<F: godunov::Flaw>() -> bool {
    let forward_initial = riemann(32, (2.0, -1.0));
    let reflected_initial = forward_initial.mirrored();
    let differ = (forward_initial.averages().iter().zip(reflected_initial.averages()))
        .any(|(average, mirror)| average.to_bits() != mirror.to_bits());
    assert!(differ, "the reflected data differ from the forward data");
    let courant = Courant(COURANT_NUMBER);
    let check = Check::MirrorSymmetry;
    let runs = [&forward_initial, &reflected_initial].map(|start| {
        let problem = BurgersProblem::new(Axis::AlongX, courant, start);
        run::<Stepped<Godunov<F>>>(&problem, BURGERS_END_TIME, check, "riemann 2 | -1")
            .expect("the runs from the Riemann data are finite")
    });
    let [forward, reflected] = runs;
    assert_eq!(forward.averages.len(), reflected.averages.len(), "both runs keep the cells");
    forward
        .averages
        .iter()
        .zip(reflected.averages.iter().rev())
        .all(|(average, mirror)| average.to_bits() == mirror.to_bits())
}

// Goal: a wave-speed bound below the largest |ū| of the state a step starts from fails the bound
// (invariants tier, CFL ≥ true maximum eigenvalue). Method: Godunov's method reporting
// max |ū| / 2, and otherwise stepping correctly, fails the wave-speed bound and nothing else.
#[test]
fn a_burgers_wave_speed_below_the_largest_average_fails_the_bound() {
    let failed = burgers_report::<godunov::SpeedUnderestimated>();
    assert_failed(&failed, &[Check::WaveSpeedBound]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("in step 1 "), "the first step fails: {message}");
}

// Goal: a step longer than ν Δx / max |ū| of the state it starts from fails the step rule
// (the M1 plan, Checks). Method: Godunov's method at 2ν = 3/5, still monotone, fails the step
// rule and nothing else.
#[test]
fn a_burgers_step_longer_than_the_cfl_limit_fails_the_step_rule() {
    let failed = burgers_report::<godunov::LargeStep>();
    assert_failed(&failed, &[Check::StepRule]);
    let line = failed.failures()[0].to_string();
    assert!(line.starts_with("ERROR step-rule: smooth, N = 32"), "the line: {line}");
}

// Goal: a step shorter than the rule fails the step rule from below, so that a short step
// cannot raise the step count, and with it the margins that grow with the count. Method:
// Godunov's method at 8/9 ν fails the step rule and nothing else.
#[test]
fn a_burgers_step_shorter_than_the_rule_fails_the_step_rule() {
    assert_failed(&burgers_report::<godunov::ShortStep>(), &[Check::StepRule]);
}

// Goal: the step rule follows the state: a step computed from the initial max |ū⁰| rather than
// from the state it starts from fails, where that maximum changes. Method: Godunov's method
// stepping from max |ū⁰| fails the step rule and nothing else; its smooth runs, whose largest
// average falls as the scheme diffuses, fail it.
#[test]
fn a_burgers_step_from_a_stale_speed_fails_the_step_rule() {
    let failed = burgers_report::<godunov::StaleSpeed>();
    assert_failed(&failed, &[Check::StepRule]);
    let message = &failed.failures()[0].message;
    assert!(message.starts_with("smooth"), "the smooth profile's maximum changes: {message}");
}

// Goal: a Burgers scheme that counts more steps than it takes fails the step rule, though the
// margins count the steps the check drove (the contract's steps). Method: Godunov's method
// counting two steps for each fails the step rule and nothing else.
#[test]
fn a_burgers_scheme_that_counts_twice_fails_the_step_rule() {
    let failed = burgers_report::<godunov::CountsTwice>();
    assert_failed(&failed, &[Check::StepRule]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("counts 2 steps after step 1"), "the count: {message}");
}

// Goal: an anti-diffusive scheme fails entropy decay (invariants tier; the M1 plan, Checks).
// Method: LLF with its speed negated, whose flux adds ½ s (u_R − u_L), with the face's speed
// s = max(|u_L|, |u_R|), where LLF subtracts it, raises Σ ū² in its first step by
// λ Σ s (Δū)² + (λ/6) Σ (Δū)³ + λ² Σ (ΔF)², with λ = ν / max |ū|, Δū a face's jump and ΔF a
// cell's flux difference: at least ⅔ λ Σ s (Δū)², since |Δū| ≤ 2s, far above the round-off
// margin. The entropy check alone fails it there, as itself.
#[test]
fn an_anti_diffusive_burgers_scheme_fails_entropy_decay() {
    let check = Check::EntropyDecay { method: M0_METHOD };
    let failure = run_burgers_check::<Godunov<godunov::AntiDiffusive>>(check, &burgers_cases())
        .expect_err("anti-diffusion raises the entropy");
    assert_eq!(failure.check, check, "it fails entropy decay itself: {failure}");
    assert!(failure.message.contains("after step 1 "), "in its first step: {failure}");
    let passed = run_burgers_check::<Godunov<godunov::Sound>>(check, &burgers_cases());
    assert_eq!(passed, Ok(()), "Godunov's method decays the entropy");
}

// Goal: entropy decay holds each step to the entropy before it, not only the run to the initial
// entropy (the M1 plan, Checks). Method: Godunov's method with the anti-diffusive flux in its
// last step only raises Σ ū² in that step far above round-off, but less than the steps before
// it lowered it. Where both bounds fail, the failure names the bound over the run, so a failure
// that names the entropy before the step shows that the bound over the run held and only the
// bound per step fails it. On the smooth data at N = 32, the first run.
#[test]
fn a_late_entropy_rise_fails_entropy_decay_in_its_step() {
    let check = Check::EntropyDecay { method: M0_METHOD };
    let failure = run_burgers_check::<Godunov<godunov::LateAntiDiffusive>>(check, &burgers_cases())
        .expect_err("the last step raises the entropy");
    assert_eq!(failure.check, check, "it fails entropy decay itself: {failure}");
    assert!(failure.message.starts_with("smooth, N = 32"), "on the first run: {failure}");
    assert!(failure.message.contains("the entropy before the step"), "per step: {failure}");
}

// Goal: a non-conservative update fails conservation (invariants tier; FVM §12.9). Method: the
// quasi-linear upwind update ūᵢ − λ ūᵢ (ūᵢ − ūᵢ₋₁), which changes the mass of positive smooth data
// by −(λ/2) Σ (Δū)² per step; the conservation check alone fails it, as itself, on the first
// case.
#[test]
fn a_non_conservative_burgers_update_fails_conservation() {
    let check = Check::Conservation { method: M0_METHOD };
    let failure = run_burgers_check::<Godunov<godunov::NonConservative>>(check, &burgers_cases())
        .expect_err("the quasi-linear form does not conserve");
    assert_eq!(failure.check, check, "it fails conservation itself: {failure}");
    assert!(failure.message.starts_with("smooth, N = 32"), "on the first run: {failure}");
}

// Goal: a monotone Burgers claim selects entropy decay, and a claim that is TVD but not
// monotone does not, since Crandall and Majda's theorem covers monotone schemes only; Burgers'
// steps are held to the step rule, not advection's step count, and advection selects neither.
// Method: select for the monotone donor-cell row, for a PLM row with MC and SSP-RK3, and for
// the M0 advection row, and compare the sets.
#[test]
fn a_monotone_burgers_claim_selects_entropy_decay() {
    let entropy = Check::EntropyDecay { method: M0_METHOD };
    let monotone = select(&MONOTONE_BURGERS);
    assert!(monotone.contains(&entropy), "a monotone Burgers claim selects entropy decay");
    assert!(monotone.contains(&Check::StepRule), "and the step rule");
    assert!(!monotone.contains(&Check::StepCount), "not advection's step count");
    let plm =
        Properties { formal_order: 2, monotone: false, method: PLM_MC_SSP_RK3, ..MONOTONE_BURGERS };
    let tvd = select(&plm);
    let expected: Box<[Check]> = Check::generic(System::Burgers, PLM_MC_SSP_RK3)
        .into_iter()
        .filter(|check| !matches!(check, Check::EntropyDecay { .. }))
        .collect();
    assert_eq!(tvd, expected, "a TVD claim that is not monotone gets the rest");
    let advection = select(&TABLE[0].properties);
    assert!(advection.contains(&Check::StepCount), "advection keeps its step count");
    let burgers_only =
        |check: &Check| matches!(check, Check::StepRule | Check::EntropyDecay { .. });
    assert!(!advection.iter().any(burgers_only), "and selects no check of Burgers' own");
}

/// The properties of the table's Burgers row of donor cell with the exact solver: Godunov's
/// method, whose control is [`Godunov`].
fn godunov_row_properties() -> Properties {
    let mut rows = TABLE.iter().filter(|row| {
        let (properties, combination) = (row.properties, row.combination);
        let godunov = properties.method == M0_METHOD && combination.riemann_solver == "exact";
        properties.system == System::Burgers && godunov
    });
    let row = rows.next().expect("the table has the Burgers row of Godunov's method");
    assert!(rows.next().is_none(), "Godunov's method has one Burgers row");
    row.properties
}

// Goal: a periodic Burgers row selects boundary checks of Burgers' own, and Godunov's method
// passes them, so the row's full list, its generic and its boundary checks, runs on a Burgers
// scheme without reaching a check of linear advection. Method: select the boundary
// checks of the table's Burgers row of Godunov's method, translation invariance alone, and run
// them on the Godunov control; then run the row's full list, as `crate::burgers::checks` lists
// it, on the same control.
#[test]
fn a_periodic_burgers_row_selects_translation_invariance_which_godunov_passes() {
    let properties = godunov_row_properties();
    assert_eq!(properties.boundaries, [Boundary::Periodic], "the row's boundaries are periodic");
    let boundary = boundary_checks(&properties);
    assert_eq!(&*boundary, [Check::TranslationInvariance], "Burgers' periodic boundary check");
    let passed = run_burgers_checks::<Godunov<godunov::Sound>>(&boundary, &burgers_cases());
    assert_failed(&passed, &[]);
    let all = burgers::checks(&properties);
    let listed: Box<[Check]> = select(&properties).iter().chain(&*boundary).copied().collect();
    assert_eq!(all, listed, "the full list is the generic checks, then the boundary checks");
    let full = run_burgers_checks::<Godunov<godunov::Sound>>(&all, &burgers_cases());
    assert_failed(&full, &[]);
}

/// The failure of translation invariance on Godunov's method with the wrong wrap `F`, on
/// `cases`, asserting that it fails as itself and that the wrap keeps conservation.
fn wrap_failure<F: godunov::Flaw>(cases: &[Case]) -> String {
    let check = Check::TranslationInvariance;
    let failure = run_burgers_check::<Godunov<F>>(check, cases)
        .expect_err("the wrong wrap breaks the translation");
    assert_eq!(failure.check, check, "it fails translation invariance itself: {failure}");
    let conservation = Check::Conservation { method: M0_METHOD };
    let kept = run_burgers_check::<Godunov<F>>(conservation, cases);
    assert_eq!(kept, Ok(()), "the wrong wrap still telescopes, so it conserves");
    failure.message
}

/// The label of the negated smooth case of `crate::burgers::cases`.
const NEGATED_SMOOTH: &str = "negated smooth";

// Goal: a wrong wrap that keeps the mass and reads either state of the face at x = 0 one cell
// too far fails Burgers' translation invariance, the periodic boundary's check (ADR-0007: each
// boundary type gets its own reference), on the cases that a Burgers row's checks run on. The
// exact flux depends on the left state only where u > 0 and on the right one only where u < 0,
// so the cases must make the flux at x = 0 depend on each of its states in turn. Method: on
// `crate::burgers::cases` itself, Godunov's method whose shared flux at x = 0 reads ū_{N−2} for
// ū_{N−1} fails on the first case, the smooth data; the one that reads ū₁ for ū₀ fails on the
// negated smooth data, and passes on every other case, so only that case catches it, and a list
// of cases without it fails this test. Both keep conservation, which therefore cannot catch them.
#[test]
fn an_off_by_one_burgers_wrap_fails_translation_invariance() {
    let cases = burgers::cases();
    let left = wrap_failure::<godunov::OffByOneLeftWrap>(&cases);
    assert!(left.starts_with("smooth, N = 32"), "the left state, on the first run: {left}");
    let right = wrap_failure::<godunov::OffByOneRightWrap>(&cases);
    let negated = format!("{NEGATED_SMOOTH}, N = 32");
    assert!(right.starts_with(&negated), "the right state, on the negated data: {right}");
    let others: Box<[Case]> =
        cases.iter().filter(|case| case.label() != NEGATED_SMOOTH).cloned().collect();
    assert_eq!(others.len(), cases.len() - 1, "one case is the negated smooth data");
    let missed = run_burgers_check::<Godunov<godunov::OffByOneRightWrap>>(
        Check::TranslationInvariance,
        &others,
    );
    let why = "without the negated data, no flux at x = 0 depends on its right state";
    assert_eq!(missed, Ok(()), "{why}");
}

/// The properties of a donor-cell Euler row on a periodic grid, such as Rusanov's.
const DONOR_CELL_EULER: Properties = Properties {
    system: System::Euler,
    formal_order: 1,
    monotone: false,
    tvd: false,
    well_balanced: false,
    method: M0_METHOD,
    boundaries: &[Boundary::Periodic],
};

/// The γ of the Euler runs.
const GAMMA: f64 = 1.4;

/// The primitive variables ρ, u, v, w and p of one cell, along x.
type Primitive = [f64; 5];

/// Sod's left and right states, sheared: with transverse velocities whose squares sum to less
/// than the square of the largest |u| + c, as the conservation margin assumes.
const SHEARED_SOD: [Primitive; 2] = [[1.0, 0.0, 0.5, -0.25, 1.0], [0.125, 0.0, 0.25, 0.5, 0.1]];

/// Toro's test 2, two rarefactions that leave a near vacuum, sheared alike.
const SHEARED_123: [Primitive; 2] = [[1.0, -2.0, 0.5, -0.25, 0.4], [1.0, 2.0, 0.25, 0.5, 0.4]];

/// Euler data with the primitive variables `cells`, one per cell.
fn euler_initial(boundary: Boundary, cells: &[Primitive]) -> EulerInitial {
    let conserve = |[density, u, second, third, pressure]: &Primitive| -> [f64; 5] {
        let kinetic = 0.5 * density * (u * u + second * second + third * third);
        let energy = pressure / (GAMMA - 1.0) + kinetic;
        [*density, density * u, density * second, density * third, energy]
    };
    let conserved: Box<[[f64; 5]]> = cells.iter().map(conserve).collect();
    let rows = [0, 1, 2, 3, 4].map(|row| conserved.iter().map(|cell| cell[row]).collect());
    let initial = EulerInitial::new(GAMMA, boundary, rows);
    assert_eq!(initial.cells().to_usize(), cells.len(), "one average per cell");
    initial
}

/// The smooth Euler data at `cells` cells, periodic: with b the advection runs' smooth profile,
/// 0 ≤ b ≤ 1, a density, a pressure and each velocity that vary with it.
fn euler_smooth(cells: u32) -> EulerInitial {
    let smooth = initial(Profile { shape: Shape::Smooth, rotation: 0 }, cells);
    let states: Box<[Primitive]> = smooth
        .averages()
        .iter()
        .map(|bump| {
            let velocity = [0.25 + 0.5 * bump, 0.5 - 0.25 * bump, 0.25 * bump - 0.5];
            let [u, second, third] = velocity;
            [1.0 + 0.5 * bump, u, second, third, 1.0 + 0.25 * bump]
        })
        .collect();
    assert!(states.iter().all(|[density, ..]| *density >= 1.0), "the density is at least 1");
    euler_initial(Boundary::Periodic, &states)
}

/// The Riemann data `states`, the first on [0, ½) and the second on [½, 1), at `cells` cells.
fn euler_riemann(cells: u32, boundary: Boundary, [left, right]: [Primitive; 2]) -> EulerInitial {
    assert!(cells.is_multiple_of(2), "x = ½ is a cell edge");
    let states: Box<[Primitive]> =
        (0..cells).map(|cell| if 2 * cell < cells { left } else { right }).collect();
    euler_initial(boundary, &states)
}

/// The periodic Euler cases: the smooth profile and sheared Sod, whose jump at x = 0 is the
/// reversed problem.
fn euler_periodic_cases() -> [Case<EulerInitial>; 2] {
    let smooth: Box<[EulerInitial]> = BURGERS_RESOLUTIONS.into_iter().map(euler_smooth).collect();
    let cases = [
        Case::new("smooth", BURGERS_END_TIME, smooth),
        Case::new("periodic sod", BURGERS_END_TIME, jumps(Boundary::Periodic, SHEARED_SOD)),
    ];
    assert_ne!(cases[0].label(), cases[1].label(), "a label names one case");
    cases
}

/// The Riemann data `states` at every resolution.
fn jumps(boundary: Boundary, states: [Primitive; 2]) -> Box<[EulerInitial]> {
    let initials: Box<[EulerInitial]> = BURGERS_RESOLUTIONS
        .into_iter()
        .map(|cells| euler_riemann(cells, boundary, states))
        .collect();
    assert_eq!(initials.len(), BURGERS_RESOLUTIONS.len(), "every resolution runs");
    initials
}

/// The Euler cases with outflow boundaries: sheared Sod to t = ¼ and the 123 problem to t = 0.15,
/// the plan's end times.
fn euler_outflow_cases() -> [Case<EulerInitial>; 2] {
    let cases = [
        Case::new("sod", 0.25, jumps(Boundary::Outflow, SHEARED_SOD)),
        Case::new("123", 0.15, jumps(Boundary::Outflow, SHEARED_123)),
    ];
    assert_ne!(cases[0].label(), cases[1].label(), "a label names one case");
    cases
}

/// Every Euler case, the periodic ones first.
fn euler_cases() -> Box<[Case<EulerInitial>]> {
    let cases: Box<[Case<EulerInitial>]> =
        euler_periodic_cases().into_iter().chain(euler_outflow_cases()).collect();
    assert_eq!(cases.len(), 4, "two periodic cases and two outflow ones");
    cases
}

/// Runs the checks that a donor-cell Euler row selects on Rusanov's scheme with defect `F`.
fn euler_report<F: rusanov::Flaw>(cases: &[Case<EulerInitial>]) -> Report {
    run_euler_checks::<Rusanov<F>>(&select(&DONOR_CELL_EULER), cases)
}

// Goal: the positive control, donor cell with Rusanov's flux and forward Euler at ν = 9/20,
// written independently of `kernels`, passes every generic check that a donor-cell Euler row
// selects, and the periodic boundary's check, so none fails a correct scheme (the M2 plan's
// Controls). Method: run the selection on the smooth profile, sheared Sod, periodic and with
// outflow, and the sheared 123 problem.
#[test]
fn rusanov_euler_passes_every_generic_check_of_its_properties() {
    let selected = select(&DONOR_CELL_EULER);
    assert_eq!(selected, Check::generic(System::Euler, M0_METHOD), "every generic check");
    assert!(selected.contains(&Check::Admissible), "admissible states among them");
    let passed = euler_report::<rusanov::Sound>(&euler_cases());
    assert_failed(&passed, &[]);
    let boundary = boundary_checks(&DONOR_CELL_EULER);
    assert_eq!(&*boundary, [Check::TranslationInvariance], "the periodic boundary's check");
    let moved = run_euler_checks::<Rusanov<rusanov::Sound>>(&boundary, &euler_cases());
    assert_failed(&moved, &[]);
}

// Goal: a scheme that reflects without negating the normal velocity fails Euler's mirror check,
// which reverses the cells and negates that velocity (symmetry tier; the M2 plan, Controls).
// Method: the scheme with an antisymmetric flux runs sheared Sod's states, set moving and
// reversed, their velocity kept, to its forward run reversed, bit for bit, so a check that only
// reversed would pass it; it fails mirror symmetry and nothing else on the periodic cases. And
// Rusanov's run from the reversed data is not its forward run reversed, so a check that only
// reversed would fail the correct scheme.
#[test]
fn an_euler_mirror_without_negating_the_normal_velocity_fails() {
    let reflects = euler_reflects_bitwise::<rusanov::ReflectsWithoutNegating>();
    assert!(reflects, "the antisymmetric flux's run of reversed data is its run reversed");
    let failed = euler_report::<rusanov::ReflectsWithoutNegating>(&euler_periodic_cases());
    assert_failed(&failed, &[Check::MirrorSymmetry]);
    let rusanov = euler_reflects_bitwise::<rusanov::Sound>();
    assert!(!rusanov, "a reversal without negation is not an Euler run's mirror image");
}

/// Whether the run of Rusanov's scheme with defect `F` from sheared Sod's states with u = ¼ and
/// −½, at N = 32 on the periodic grid and reversed, no velocity negated, is its forward run
/// reversed, bit for bit.
fn euler_reflects_bitwise<F: rusanov::Flaw>() -> bool {
    let [mut left, mut right] = SHEARED_SOD;
    (left[1], right[1]) = (0.25, -0.5);
    let starts =
        [[left, right], [right, left]].map(|states| euler_riemann(32, Boundary::Periodic, states));
    assert_ne!(starts[0], starts[1], "the reversed data differ from the forward data");
    let [forward, reversed] = starts.map(|start| {
        let problem = EulerProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), &start);
        run::<SteppedEuler<Rusanov<F>>>(&problem, 0.25, Check::MirrorSymmetry, "moving sod")
            .expect("the runs from the Riemann data are finite and admissible")
    });
    EulerVariable::ALL.into_iter().all(|variable| {
        let (own, other) =
            (euler_row(&forward.averages, variable), euler_row(&reversed.averages, variable));
        own.iter().zip(other.iter().rev()).all(|(one, two)| one.to_bits() == two.to_bits())
    })
}

// Goal: a scheme that takes the x velocity as the normal one along every axis fails rotation
// (symmetry tier; ADR-0042, point 4). Method: Rusanov's scheme that keeps the frame of x fails
// rotation and nothing else, on the sheared cases, whose three velocities differ.
#[test]
fn a_scheme_that_ignores_the_face_frame_fails_the_rotation_check() {
    let failed = euler_report::<rusanov::IgnoresFrame>(&euler_cases());
    assert_failed(&failed, &[Check::Rotation]);
}

// Goal: a wave-speed bound that leaves out the sound speed fails the bound (invariants tier, CFL
// ≥ true maximum eigenvalue). Method: Rusanov's scheme reporting max |ū|, and otherwise stepping
// correctly, fails the wave-speed bound and nothing else, in its first step.
#[test]
fn an_euler_wave_speed_without_the_sound_speed_fails_the_bound() {
    let failed = euler_report::<rusanov::SpeedWithoutSound>(&euler_cases());
    assert_failed(&failed, &[Check::WaveSpeedBound]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("in step 1 "), "the first step fails: {message}");
}

// Goal: a step longer than ν Δx / max(|ū| + c) of the state it starts from fails the step rule
// (the M2 plan, Checks). Method: Rusanov's scheme at 2ν = 9/10, still stable, fails the step rule
// and nothing else.
#[test]
fn an_euler_step_longer_than_the_cfl_limit_fails_the_step_rule() {
    let failed = euler_report::<rusanov::LargeStep>(&euler_cases());
    assert_failed(&failed, &[Check::StepRule]);
    let line = failed.failures()[0].to_string();
    assert!(line.starts_with("ERROR step-rule: smooth, N = 32"), "the line: {line}");
}

// Goal: an update of the primitive variables, not in flux-difference form, fails conservation
// (invariants tier; FVM §12.9). Method: the quasi-linear update of ρ, u, v, w and p, which changes
// the totals by terms of second order in the data's differences per step; run alone, the
// conservation check fails it as itself, on the first case. Other checks may fail it too: its
// diffusion is not rounded alike on both sides of a cell, so its mirror differs in the last digit.
#[test]
fn an_update_of_the_primitive_variables_fails_conservation() {
    let failure =
        run_euler_check::<Rusanov<rusanov::PrimitiveUpdate>>(CONSERVATION, &euler_cases())
            .expect_err("the quasi-linear form does not conserve");
    assert_eq!(failure.check, CONSERVATION, "it fails conservation itself: {failure}");
    assert!(failure.message.starts_with("smooth, N = 32"), "on the first run: {failure}");
}

// Goal: a scheme that drives a pressure negative fails admissible states, whichever check runs
// it, so that no check compares an unphysical state (invariants tier, positivity). Method:
// Rusanov's scheme that negates the first cell's energy after each step fails every check of the
// selection as admissible, in its first step.
#[test]
fn a_negative_pressure_fails_admissibility() {
    let failed = euler_report::<rusanov::NegativePressure>(&euler_cases());
    assert_failed(&failed, &[Check::Admissible]);
    let selected = select(&DONOR_CELL_EULER);
    assert_eq!(failed.failures().len(), selected.len(), "every check of the selection fails");
    let line = failed.failures()[0].to_string();
    assert!(line.starts_with("ERROR admissible: smooth, N = 32"), "the line: {line}");
    assert!(line.contains("after step 1: the pressure of cell 0 is -"), "the cell: {line}");
}

// Goal: an Euler run that produces a NaN fails finite first, whichever check runs it, before the
// state is judged admissible. Method: Rusanov's scheme that writes a NaN fails every check of the
// selection as finite first, naming the variable.
#[test]
fn an_euler_nan_fails_finite_first() {
    let failed = euler_report::<rusanov::ProducesNan>(&euler_cases());
    assert_failed(&failed, &[Check::Finite]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("in ρ, "), "the variable: {message}");
}

// Goal: on an outflow run the totals are held to what the far states' fluxes bring in, not only
// to each other, so that a flux that telescopes but is not consistent fails conservation. Method:
// the antisymmetric flux, 0 between equal states, passes conservation on the periodic cases and
// fails it on the outflow ones, as itself.
#[test]
fn an_inconsistent_euler_flux_fails_conservation_on_an_outflow_run() {
    type Antisymmetric = Rusanov<rusanov::ReflectsWithoutNegating>;
    let periodic = run_euler_check::<Antisymmetric>(CONSERVATION, &euler_periodic_cases());
    assert_eq!(periodic, Ok(()), "the flux telescopes round the grid");
    let failure = run_euler_check::<Antisymmetric>(CONSERVATION, &euler_outflow_cases())
        .expect_err("nothing flows in where the momentum flux p should");
    assert_eq!(failure.check, CONSERVATION, "it fails conservation itself: {failure}");
    assert!(failure.message.contains("inflow"), "the line names the inflow: {failure}");
}

// Goal: a system of several variables that claims to be TVD is refused, with an `ERROR` line, not
// left without the check it claims (the M2 plan, Checks). Method: the donor-cell Euler row
// with tvd true; the assertion fires.
#[test]
#[should_panic(expected = "ERROR properties: Euler has 5 variables")]
fn a_system_of_several_variables_claiming_tvd_is_refused() {
    let selected = select(&Properties { tvd: true, ..DONOR_CELL_EULER });
    assert!(selected.is_empty(), "unreachable: the claim must be refused");
}

// Goal: a system of several variables that claims to be monotone is refused alike. Method: the
// donor-cell Euler row with monotone true and tvd false; the assertion fires.
#[test]
#[should_panic(expected = "ERROR properties: Euler has 5 variables")]
fn a_system_of_several_variables_claiming_monotone_is_refused() {
    let selected = select(&Properties { monotone: true, ..DONOR_CELL_EULER });
    assert!(selected.is_empty(), "unreachable: the claim must be refused");
}

// Goal: a combination cannot declare an outflow boundary where no check of it exists, so none
// goes unchecked (ADR-0007: each boundary type gets its own reference). Method: the donor-cell
// Burgers row with an outflow boundary; the selection panics.
#[test]
#[should_panic(expected = "no check of an outflow boundary for Burgers")]
fn a_declared_outflow_boundary_is_refused() {
    let declared = Properties { boundaries: &[Boundary::Outflow], ..MONOTONE_BURGERS };
    let selected = boundary_checks(&declared);
    assert!(selected.is_empty(), "unreachable: the boundary must be refused");
}

/// The properties of a donor-cell shallow water row on a periodic grid that keeps a lake at rest.
const DONOR_CELL_SHALLOW: Properties = Properties {
    system: System::ShallowWater,
    formal_order: 1,
    monotone: false,
    tvd: false,
    well_balanced: true,
    method: M0_METHOD,
    boundaries: &[Boundary::Periodic],
};

/// The lake at rest, with the donor cell's round-off.
const LAKE: Check = Check::LakeAtRest { method: M0_METHOD };

/// The g of the shallow water runs, that of the M3 plan's problems.
const GRAVITY: f64 = 9.8;

/// The variables h, u, v and b of one cell, along x.
type Water = [f64; 4];

/// A dam break, h = 1 | ½, over a flat bed that is not at 0, sheared and set moving.
const SHEARED_DAM_BREAK: [Water; 2] = [[1.0, 0.25, 0.5, 0.25], [0.5, 0.0, -0.25, 0.25]];

/// Two shocks, h = 1 and u = 3 running into h = ½ and u = 0, sheared, over a flat bed.
const TWO_SHOCKS: [Water; 2] = [[1.0, 3.0, 0.25, 0.0], [0.5, 0.0, 0.5, 0.0]];

/// Shallow water data with the variables `cells`, one per cell.
fn shallow_initial(boundary: Boundary, cells: &[Water]) -> ShallowWaterInitial {
    let conserved: Box<[Water]> = cells
        .iter()
        .map(|[depth, u, across, bed]| [*depth, depth * u, depth * across, *bed])
        .collect();
    let rows = [0, 1, 2, 3].map(|row| conserved.iter().map(|cell| cell[row]).collect());
    let initial = ShallowWaterInitial::new(GRAVITY, boundary, rows);
    assert_eq!(initial.cells().to_usize(), cells.len(), "one average per cell");
    initial
}

/// The smooth shallow water data at `cells` cells, periodic: with p the advection runs' smooth
/// profile, 0 ≤ p ≤ 1, a depth and both velocities that vary with it, over the bed p/4 moved by a
/// quarter of the grid, which is not symmetric about x = ½.
fn shallow_smooth(cells: u32) -> ShallowWaterInitial {
    let profile = |rotation: u32| initial(Profile { shape: Shape::Smooth, rotation }, cells);
    let (smooth, moved) = (profile(0), profile(cells.div_euclid(4)));
    let water: Box<[Water]> = smooth
        .averages()
        .iter()
        .zip(moved.averages())
        .map(|(bump, hill)| [1.0 + 0.25 * bump, 0.25 + 0.5 * bump, 0.5 - 0.25 * bump, 0.25 * hill])
        .collect();
    assert!(water.iter().all(|[_, u, ..]| *u >= 0.25), "the water moves everywhere");
    let initial = shallow_initial(Boundary::Periodic, &water);
    let bed = initial.averages(ShallowWaterVariable::Bed);
    assert!(!bed.iter().eq(bed.iter().rev()), "the bed is not its own mirror image");
    initial
}

/// Water of one depth and velocity down a uniform slope, at `cells` cells with outflow boundaries.
fn shallow_slope(cells: u32) -> ShallowWaterInitial {
    let count = f64::from(cells);
    let water: Box<[Water]> =
        (0..cells).map(|cell| [1.0, 0.5, 0.25, 0.25 * (1.0 - f64::from(cell) / count)]).collect();
    let initial = shallow_initial(Boundary::Outflow, &water);
    assert!(!initial.is_flat(), "a slope is not flat");
    initial
}

/// The Riemann data `states`, the first on [0, ½) and the second on [½, 1), at every resolution.
fn shallow_jumps(boundary: Boundary, [left, right]: [Water; 2]) -> Box<[ShallowWaterInitial]> {
    let jump = |cells: u32| -> ShallowWaterInitial {
        assert!(cells.is_multiple_of(2), "x = ½ is a cell edge");
        let water: Box<[Water]> =
            (0..cells).map(|cell| if 2 * cell < cells { left } else { right }).collect();
        shallow_initial(boundary, &water)
    };
    BURGERS_RESOLUTIONS.into_iter().map(jump).collect()
}

/// The periodic shallow water cases: the smooth data over a hill, and the dam break over a flat
/// bed, whose jump at x = 0 is the reversed problem.
fn shallow_periodic_cases() -> [Case<ShallowWaterInitial>; 2] {
    let smooth: Box<[ShallowWaterInitial]> =
        BURGERS_RESOLUTIONS.into_iter().map(shallow_smooth).collect();
    let dam = shallow_jumps(Boundary::Periodic, SHEARED_DAM_BREAK);
    let cases = [
        Case::new("smooth", BURGERS_END_TIME, smooth),
        Case::new("periodic dam break", BURGERS_END_TIME, dam),
    ];
    assert_ne!(cases[0].label(), cases[1].label(), "a label names one case");
    cases
}

/// The shallow water cases with outflow boundaries over a flat bed.
fn shallow_outflow_cases() -> [Case<ShallowWaterInitial>; 2] {
    let jumps = |states: [Water; 2]| shallow_jumps(Boundary::Outflow, states);
    let cases = [
        Case::new("dam break", BURGERS_END_TIME, jumps(SHEARED_DAM_BREAK)),
        Case::new("two shocks", BURGERS_END_TIME, jumps(TWO_SHOCKS)),
    ];
    assert_ne!(cases[0].label(), cases[1].label(), "a label names one case");
    cases
}

/// Every shallow water case: the periodic ones, those with outflow and the slope.
fn shallow_cases() -> Box<[Case<ShallowWaterInitial>]> {
    let slope: Box<[ShallowWaterInitial]> =
        BURGERS_RESOLUTIONS.into_iter().map(shallow_slope).collect();
    let cases: Box<[Case<ShallowWaterInitial>]> = shallow_periodic_cases()
        .into_iter()
        .chain(shallow_outflow_cases())
        .chain([Case::new("slope", BURGERS_END_TIME, slope)])
        .collect();
    assert_eq!(cases.len(), 5, "two periodic cases, two outflow ones and the slope");
    cases
}

/// Runs the checks that a donor-cell shallow water row selects on Rusanov's scheme with
/// hydrostatic reconstruction and defect `F`.
fn shallow_report<F: hydrostatic::Flaw>(cases: &[Case<ShallowWaterInitial>]) -> Report {
    run_shallow_water_checks::<HydrostaticRusanov<F>>(&select(&DONOR_CELL_SHALLOW), cases)
}

// Goal: the positive control, donor cell with Rusanov's flux, hydrostatic reconstruction, the
// source and forward Euler at ν = 9/20, written independently of `kernels`, passes every generic
// check that a well-balanced donor-cell row selects, the lake at rest among them, and the periodic
// boundary's check, so none fails a correct scheme (the M3 plan, `m3-reference-contract`). Method:
// run the selection on smooth water over a hill, a dam break, periodic and with outflow, two shocks
// and water on a slope.
#[test]
fn hydrostatic_rusanov_passes_every_generic_check_of_its_properties() {
    type Control = HydrostaticRusanov<hydrostatic::Sound>;
    let selected = select(&DONOR_CELL_SHALLOW);
    assert_eq!(selected, Check::generic(System::ShallowWater, M0_METHOD), "every generic check");
    assert!(selected.contains(&Check::Admissible), "admissible states among them");
    assert!(selected.contains(&LAKE), "and the lake at rest");
    let passed = shallow_report::<hydrostatic::Sound>(&shallow_cases());
    assert_failed(&passed, &[]);
    let boundary = boundary_checks(&DONOR_CELL_SHALLOW);
    assert_eq!(&*boundary, [Check::TranslationInvariance], "the periodic boundary's check");
    let moved = run_shallow_water_checks::<Control>(&boundary, &shallow_cases());
    assert_failed(&moved, &[]);
}

// Goal: a scheme that leaves the bed's source out fails the lake at rest (invariants tier,
// well-balanced; ADR-0042, point 1). Method: the control without the source, which is otherwise a
// conservative and symmetric scheme, fails the lake and nothing else, in the first step.
#[test]
fn a_scheme_without_the_bed_source_fails_the_lake_at_rest() {
    let failed = shallow_report::<hydrostatic::NoSource>(&shallow_cases());
    assert_failed(&failed, &[LAKE]);
    let line = failed.failures()[0].to_string();
    assert!(line.starts_with("ERROR lake-at-rest: lake over a bump, N = 32"), "the line: {line}");
    assert!(line.contains("after step 1 "), "the first step: {line}");
}

// Goal: a consistent scheme that is not well balanced fails the lake at rest, which is what the
// check is for. Method: Rusanov's scheme without the reconstruction and with the centred source −g
// h̄ Δb, whose error at rest is one of truncation, fails the lake and nothing else.
#[test]
fn a_centred_bed_source_fails_the_lake_at_rest() {
    let failed = shallow_report::<hydrostatic::CentredSource>(&shallow_cases());
    assert_failed(&failed, &[LAKE]);
    let line = failed.failures()[0].to_string();
    assert!(line.contains("after step 1 "), "the first step: {line}");
}

// Goal: a scheme that takes the x velocity as the normal one along y fails rotation (symmetry tier;
// ADR-0042, point 4). Method: the control that keeps the frame of x fails rotation and nothing
// else, on cases whose two velocities differ.
#[test]
fn a_shallow_water_scheme_that_ignores_the_face_frame_fails_the_rotation_check() {
    let failed = shallow_report::<hydrostatic::IgnoresFrame>(&shallow_cases());
    assert_failed(&failed, &[Check::Rotation]);
    let line = failed.failures()[0].to_string();
    assert!(!line.contains("along z"), "z is the vertical: {line}");
}

/// A way to reflect shallow water data about x = ½, the first the right one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reflection {
    /// The cells reversed and hu negated.
    Mirrored,
    /// The cells reversed, hu not negated.
    VelocityKept,
    /// The cells of h, hu and hv reversed and hu negated, the bed left where it is.
    BedKept,
}

/// `initial` reflected as `reflection` says.
fn shallow_reflected(initial: &ShallowWaterInitial, reflection: Reflection) -> ShallowWaterInitial {
    let sign = if reflection == Reflection::VelocityKept { 1.0 } else { -1.0 };
    let rows = ShallowWaterVariable::ALL.map(|variable| -> Box<[f64]> {
        let row = initial.averages(variable);
        if variable == ShallowWaterVariable::MomentumX {
            row.iter().rev().map(|own| sign * own).collect()
        } else if variable == ShallowWaterVariable::Bed && reflection == Reflection::BedKept {
            row.into()
        } else {
            row.iter().rev().copied().collect()
        }
    });
    let reflected = ShallowWaterInitial::new(initial.gravity(), initial.boundary(), rows);
    assert_ne!(&reflected, initial, "the reflected data differ from the forward data");
    reflected
}

/// Whether the run of the scheme with defect `F` from the smooth data at N = 32, reflected as
/// `reflection` says, is its forward run reflected alike, bit for bit but for the sign of a zero,
/// in h, hu and hv. The bed is not compared.
fn shallow_reflects_bitwise<F: hydrostatic::Flaw>(reflection: Reflection) -> bool {
    let start = shallow_smooth(32);
    let ended = |from: &ShallowWaterInitial| {
        let problem = ShallowWaterProblem::new(Axis::AlongX, Courant(COURANT_NUMBER), from);
        let check = Check::MirrorSymmetry;
        run::<SteppedShallowWater<HydrostaticRusanov<F>>>(&problem, 0.25, check, "moving water")
            .expect("the runs are finite and admissible")
    };
    let (forward, reversed) = (ended(&start), ended(&shallow_reflected(&start, reflection)));
    let sign = if reflection == Reflection::VelocityKept { 1.0 } else { -1.0 };
    let signs = [
        (ShallowWaterVariable::Depth, 1.0),
        (ShallowWaterVariable::MomentumX, sign),
        (ShallowWaterVariable::MomentumY, 1.0),
    ];
    signs.into_iter().all(|(variable, factor)| {
        let own = shallow_water_row(&forward.averages, variable);
        let other = shallow_water_row(&reversed.averages, variable);
        own.iter().zip(other.iter().rev()).all(|(one, two)| (one - factor * two).abs() <= 0.0)
    })
}

// Goal: a scheme that reflects without negating the normal velocity fails the mirror check, which
// negates it (symmetry tier; the M3 plan, Checks). Method: the scheme with an antisymmetric flux
// and no source runs the smooth data reversed, the velocity kept, to its forward run reversed, bit
// for bit, so a check that did not negate would pass it. It fails the mirror check, and the lake,
// whose depths it evens out. The control's run from the same data is not its forward run reversed,
// but it is with the velocity negated.
#[test]
fn a_shallow_water_mirror_without_negating_the_velocity_fails() {
    type Unnegating = hydrostatic::ReflectsWithoutNegating;
    let reflects = shallow_reflects_bitwise::<Unnegating>(Reflection::VelocityKept);
    assert!(reflects, "the antisymmetric flux's run of reversed data is its run reversed");
    let failed = shallow_report::<Unnegating>(&shallow_periodic_cases());
    assert_failed(&failed, &[Check::MirrorSymmetry, LAKE]);
    let sound = shallow_reflects_bitwise::<hydrostatic::Sound>(Reflection::VelocityKept);
    assert!(!sound, "a reversal without negation is not the control's mirror image");
    let negated = shallow_reflects_bitwise::<hydrostatic::Sound>(Reflection::Mirrored);
    assert!(negated, "with the velocity negated it is");
}

// Goal: a scheme that reflects only if the bed stays where it is fails the mirror check, which
// reflects the bed with the water (symmetry tier; the M3 plan, Checks). Method: the scheme that
// reads the bed of the left half in both halves runs the smooth data, reflected but for the bed, to
// its forward run reflected, bit for bit, so a check that left the bed alone would pass it. It
// fails the mirror check, and the lake over beds that are not symmetric. The control's run from the
// same data is not its forward run reflected.
#[test]
fn a_shallow_water_mirror_without_reflecting_the_bed_fails() {
    let reflects = shallow_reflects_bitwise::<hydrostatic::SymmetricBed>(Reflection::BedKept);
    assert!(reflects, "the run over the bed left alone is the forward run reflected");
    let failed = shallow_report::<hydrostatic::SymmetricBed>(&shallow_periodic_cases());
    assert_failed(&failed, &[Check::MirrorSymmetry, LAKE]);
    let sound = shallow_reflects_bitwise::<hydrostatic::Sound>(Reflection::BedKept);
    assert!(!sound, "a reflection without the bed is not the control's mirror image");
}

// Goal: a wave-speed bound that leaves out the celerity √(gh) fails the bound (invariants tier, CFL
// ≥ true maximum eigenvalue). Method: the control reporting max |ū|, and otherwise stepping
// correctly, fails the wave-speed bound and nothing else, in its first step.
#[test]
fn a_shallow_water_bound_without_the_wave_celerity_fails_the_bound() {
    let failed = shallow_report::<hydrostatic::SpeedWithoutCelerity>(&shallow_cases());
    assert_failed(&failed, &[Check::WaveSpeedBound]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("in step 1 "), "the first step fails: {message}");
}

// Goal: a step longer than ν Δx / max(|ū| + √(gh̄)) of the state it starts from fails the step rule
// (the M3 plan, Checks). Method: the control at 2ν = 9/10, still stable, fails the step rule and
// nothing else.
#[test]
fn a_shallow_water_step_longer_than_the_cfl_limit_fails_the_step_rule() {
    let failed = shallow_report::<hydrostatic::LargeStep>(&shallow_cases());
    assert_failed(&failed, &[Check::StepRule]);
    let line = failed.failures()[0].to_string();
    assert!(line.starts_with("ERROR step-rule: smooth, N = 32"), "the line: {line}");
}

// Goal: a scheme that stops before the end time is reported, also by the lake at rest, which would
// otherwise pass a lake that it saw for a part of its run. Method: the control whose clock and
// water stand still from its sixth step on fails the step rule and the lake, whose line says where
// the run stops.
#[test]
fn a_shallow_water_scheme_that_stalls_fails_the_step_rule_and_the_lake() {
    let failed = shallow_report::<hydrostatic::Stalls>(&shallow_cases());
    assert_failed(&failed, &[Check::StepRule, LAKE]);
    let line = failed.failures()[1].to_string();
    assert!(line.starts_with("ERROR lake-at-rest: lake over a bump, N = 32"), "the line: {line}");
    assert!(line.contains("the run stops at t = "), "where it stops: {line}");
}

// Goal: an update of h and u in place of h and hu, which gives a wrong shock, fails conservation of
// momentum (invariants tier; FVM §12.9). Method: the control with Rusanov's flux for ½u² + gh; run
// alone, the conservation check fails it as itself, in the momentum along x, on the dam break: over
// the hill of the smooth case that total is not held.
#[test]
fn an_update_of_the_velocity_fails_conservation_of_momentum() {
    type Velocity = HydrostaticRusanov<hydrostatic::VelocityUpdate>;
    let failure = run_shallow_water_check::<Velocity>(CONSERVATION, &shallow_periodic_cases())
        .expect_err("the velocity's form does not conserve hu");
    assert_eq!(failure.check, CONSERVATION, "it fails conservation itself: {failure}");
    let message = &failure.message;
    assert!(message.starts_with("periodic dam break, N = 32"), "over the flat bed: {failure}");
    assert!(message.contains("hu along x"), "in the normal momentum: {failure}");
}

// Goal: a scheme that moves the bed fails conservation, also when it keeps the bed's total, which
// the comparison of totals passes. Method: the control that gives the bed Rusanov's diffusion fails
// in a cell of the bed on the smooth case; over the flat beds it moves nothing and passes.
#[test]
fn a_shallow_water_scheme_that_moves_the_bed_fails_conservation() {
    type Moving = HydrostaticRusanov<hydrostatic::DiffusesBed>;
    let failure = run_shallow_water_check::<Moving>(CONSERVATION, &shallow_periodic_cases())
        .expect_err("the bed moves");
    assert_eq!(failure.check, CONSERVATION, "it fails conservation itself: {failure}");
    assert!(failure.message.starts_with("smooth, N = 32"), "over the hill: {failure}");
    assert!(failure.message.contains("the bed of cell "), "in one cell: {failure}");
    let flat = run_shallow_water_check::<Moving>(CONSERVATION, &shallow_outflow_cases());
    assert_eq!(flat, Ok(()), "a flat bed has nothing to diffuse");
}

// Goal: a scheme that drives a depth negative fails admissible states, whichever check runs it, so
// that no check takes the root of a negative gh (invariants tier, positivity). Method: the control
// that negates the first cell's depth after each step fails every check of the selection as
// admissible, in its first step.
#[test]
fn a_negative_depth_fails_admissibility() {
    let failed = shallow_report::<hydrostatic::NegativeDepth>(&shallow_cases());
    assert_failed(&failed, &[Check::Admissible]);
    let selected = select(&DONOR_CELL_SHALLOW);
    assert_eq!(failed.failures().len(), selected.len(), "every check of the selection fails");
    let line = failed.failures()[0].to_string();
    assert!(line.starts_with("ERROR admissible: smooth, N = 32"), "the line: {line}");
    assert!(line.contains("after step 1: the depth of cell 0 is -"), "the cell: {line}");
}

// Goal: a shallow water run that produces a NaN fails finite first, whichever check runs it, before
// the state is judged admissible. Method: the control that writes a NaN fails every check of the
// selection as finite first, naming the variable.
#[test]
fn a_shallow_water_nan_fails_finite_first() {
    let failed = shallow_report::<hydrostatic::ProducesNan>(&shallow_cases());
    assert_failed(&failed, &[Check::Finite]);
    let message = &failed.failures()[0].message;
    assert!(message.contains("in h, "), "the variable: {message}");
}

// Goal: on an outflow run over a flat bed the totals are held to what the far states' fluxes bring
// in, as Euler's are. Method: the antisymmetric flux, 0 between equal states, passes conservation
// on the periodic cases and fails it on the outflow ones.
#[test]
fn an_inconsistent_shallow_water_flux_fails_conservation_on_an_outflow_run() {
    type Antisymmetric = HydrostaticRusanov<hydrostatic::ReflectsWithoutNegating>;
    let periodic =
        run_shallow_water_check::<Antisymmetric>(CONSERVATION, &shallow_periodic_cases());
    assert_eq!(periodic, Ok(()), "the flux telescopes round the grid");
    let failure = run_shallow_water_check::<Antisymmetric>(CONSERVATION, &shallow_outflow_cases())
        .expect_err("nothing flows in where hu should");
    assert_eq!(failure.check, CONSERVATION, "it fails conservation itself: {failure}");
    assert!(failure.message.contains("inflow"), "the line names the inflow: {failure}");
}

// Goal: conservation is never passed on runs none of whose totals it can account for. Method: the
// control on the slope alone; the assertion fires.
#[test]
#[should_panic(expected = "conservation needs a case whose totals it can account for")]
fn conservation_on_a_slope_alone_is_refused() {
    type Control = HydrostaticRusanov<hydrostatic::Sound>;
    let slope: Box<[ShallowWaterInitial]> =
        BURGERS_RESOLUTIONS.into_iter().map(shallow_slope).collect();
    let cases = [Case::new("slope", BURGERS_END_TIME, slope)];
    let judged = run_shallow_water_check::<Control>(CONSERVATION, &cases);
    assert_eq!(judged, Ok(()), "unreachable: the case must be refused");
}

// Goal: the claim to be well balanced selects the lake's check and nothing else does, so that a row
// without the claim is not failed for it. Method: the same row with and without the claim.
#[test]
fn a_well_balanced_claim_selects_the_lake_at_rest() {
    let claimed = select(&DONOR_CELL_SHALLOW);
    let unclaimed = select(&Properties { well_balanced: false, ..DONOR_CELL_SHALLOW });
    assert!(!unclaimed.contains(&LAKE), "no claim, no check");
    let others: Box<[Check]> = claimed.iter().copied().filter(|check| *check != LAKE).collect();
    assert_eq!(unclaimed, others, "the lake is all that the claim adds");
}

// Goal: a row of a system without a bed that claims to be well balanced is refused, with an `ERROR`
// line, not left without the check it claims. Method: the donor-cell Euler row with well_balanced
// true; the assertion fires.
#[test]
#[should_panic(expected = "ERROR properties: Euler has no bed")]
fn a_system_without_a_bed_claiming_well_balanced_is_refused() {
    let selected = select(&Properties { well_balanced: true, ..DONOR_CELL_EULER });
    assert!(selected.is_empty(), "unreachable: the claim must be refused");
}

// Goal: a shallow water row cannot declare an outflow boundary while no check of it exists. Method:
// the donor-cell row with an outflow boundary; the selection panics.
#[test]
#[should_panic(expected = "no check of an outflow boundary for Shallow")]
fn a_declared_shallow_water_outflow_boundary_is_refused() {
    let declared = Properties { boundaries: &[Boundary::Outflow], ..DONOR_CELL_SHALLOW };
    let selected = boundary_checks(&declared);
    assert!(selected.is_empty(), "unreachable: the boundary must be refused");
}
