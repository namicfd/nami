//! The tests of `crate::checks` itself, beside those of the checks: the names and the order of the
//! list, the cases it refuses, and what a report says, sorts and passes on. `super::tests` runs
//! the checks on whole schemes.

use core::fmt;

use base::index::CellCount;

use super::schemes::{LargeStep, NoOp, Sound, Upwind};
use super::{Case, Check, run_check, run_checks};
use crate::contract::{Axis, Initial, Method, Problem, Scheme, System};

/// The method of the M0 row, donor cell with forward Euler.
const METHOD: Method = Method::DonorCellForwardEuler;

/// The end time of the runs.
const END_TIME: f64 = 0.25;

/// A step of 1 on the left half, at each count of `resolutions`.
fn half_steps(resolutions: [u32; 2]) -> Box<[Initial]> {
    let initials: Box<[Initial]> = resolutions
        .into_iter()
        .map(|cells| {
            assert!(cells.is_multiple_of(2), "x = ½ is a cell edge");
            let averages = (0..cells).map(|cell| if 2 * cell < cells { 1.0 } else { 0.0 });
            Initial::new(averages.collect())
        })
        .collect();
    assert_eq!(initials.len(), 2, "one start per resolution");
    initials
}

/// The step case at N = 32 and 64.
fn cases() -> [Case; 1] {
    [Case::new("step", END_TIME, half_steps([32, 64]))]
}

// Goal: every check has the name that its `ERROR` line is searched by (ADR-0007, Rules for writing
// references). Method: compare each check's `Display`, which writes its name, with the name written
// out here.
#[test]
fn each_check_has_its_name() {
    let (method, formal_order) = (METHOD, 1);
    let named = [
        (Check::Finite, "finite-first"),
        (Check::Admissible, "admissible"),
        (Check::Conservation { method }, "conservation"),
        (Check::StepCount, "step-count"),
        (Check::StepRule, "step-rule"),
        (Check::Determinism, "determinism"),
        (Check::MirrorSymmetry, "mirror-symmetry"),
        (Check::Rotation, "rotation"),
        (Check::MaximumPrinciple { method }, "maximum-principle"),
        (Check::TotalVariation { method }, "total-variation"),
        (Check::WaveSpeedBound, "wave-speed-bound"),
        (Check::EntropyDecay { method }, "entropy-decay"),
        (Check::MovedCorrectly, "moved-correctly"),
        (Check::Order { formal_order, method }, "order"),
        (Check::ErrorCeiling { formal_order, method }, "error-ceiling"),
        (Check::Periodic, "periodic"),
        (Check::TranslationInvariance, "translation-invariance"),
    ];
    for (check, name) in named {
        assert_eq!(check.to_string(), name, "the name of {check:?}");
        assert_eq!(check.name(), name, "and what `name` gives for {check:?}");
    }
}

// Goal: a report lists the generic checks of a system in one order, finite first. Method: compare
// the list of each system with the list written out here.
#[test]
fn the_generic_checks_run_in_their_order() {
    let method = METHOD;
    let advection = [
        Check::Finite,
        Check::Conservation { method },
        Check::StepCount,
        Check::Determinism,
        Check::MirrorSymmetry,
        Check::Rotation,
        Check::MaximumPrinciple { method },
        Check::TotalVariation { method },
        Check::WaveSpeedBound,
    ];
    assert_eq!(&*Check::generic(System::Advection, method), advection, "advection's");
    let burgers = [
        Check::Finite,
        Check::Conservation { method },
        Check::StepRule,
        Check::Determinism,
        Check::MirrorSymmetry,
        Check::Rotation,
        Check::MaximumPrinciple { method },
        Check::TotalVariation { method },
        Check::WaveSpeedBound,
        Check::EntropyDecay { method },
    ];
    assert_eq!(&*Check::generic(System::Burgers, method), burgers, "Burgers'");
    let euler = [
        Check::Finite,
        Check::Admissible,
        Check::Conservation { method },
        Check::StepRule,
        Check::Determinism,
        Check::MirrorSymmetry,
        Check::Rotation,
        Check::WaveSpeedBound,
    ];
    assert_eq!(&*Check::generic(System::Euler, method), euler, "Euler's");
}

// Goal: a case whose second resolution is not finer than its first is refused (the run
// conditions of `Case::new`). Method: a case at N = 64 and then 32; the assertion fires.
#[test]
#[should_panic(expected = "the resolutions of step increase")]
fn a_case_whose_resolutions_fall_is_refused() {
    let case = Case::new("step", END_TIME, half_steps([64, 32]));
    assert!(case.initials().is_empty(), "unreachable: the case must be refused");
}

// Goal: a case gives back the label, the end time and the starts it was made of, so that every run
// ends at the time asked for. Method: read them back from the step case, the end time bit for bit.
#[test]
fn a_case_keeps_what_it_was_made_of() {
    let [case] = cases();
    assert_eq!(case.label(), "step", "the label");
    assert_eq!(case.end_time().to_bits(), END_TIME.to_bits(), "the end time");
    assert_eq!(case.initials(), &*half_steps([32, 64]), "the starts, coarsest first");
}

/// Upwind that reports a wave-speed bound of NaN, its averages finite.
#[derive(Debug)]
struct NanSpeed(Upwind<Sound>);

impl Scheme for NanSpeed {
    fn new(problem: &Problem<'_>) -> Self {
        let scheme = Upwind::new(problem);
        assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
        Self(scheme)
    }

    fn advance_to(&mut self, time: f64) {
        self.0.advance_to(time);
        assert!(self.0.steps() > 0, "a run to a later time takes a step");
    }

    fn cell_averages(&self) -> &[f64] {
        self.0.cell_averages()
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        self.0.cells_along(axis)
    }

    fn steps(&self) -> u32 {
        self.0.steps()
    }

    fn wave_speed_max(&self) -> f64 {
        f64::NAN
    }
}

// Goal: a wave-speed bound that is not finite fails finite first in the finite check and in
// conservation, which read a finished run back (invariants tier). Total variation is an exception:
// on an advection scheme it never reads the bound. Method: upwind that reports NaN as its bound and
// is sound otherwise; both checks report it as finite first, with the run, the check and the value
// in the line.
#[test]
fn a_wave_speed_bound_that_is_not_finite_fails_finite_first() {
    for check in [Check::Finite, Check::Conservation { method: METHOD }] {
        let failure = run_check::<NanSpeed>(check, &cases()).expect_err("NaN is not finite");
        assert_eq!(failure.check, Check::Finite, "{check} fails as finite first: {failure}");
        let line = failure.to_string();
        assert!(line.starts_with("ERROR finite-first: step, N = 32, a = 1, along x"), "{line}");
        let ending = format!(", in {check}: the wave-speed bound is NaN");
        assert!(line.ends_with(&ending), "the line ends with {ending}: {line}");
    }
}

// Goal: a report keeps its failures in the order the checks ran, writes one `ERROR` line for each,
// and lists the failed checks sorted. Method: the no-op scheme fails the wave-speed bound and the
// step count, run here in the reverse of the order of `Check`.
#[test]
fn a_report_keeps_the_run_order_and_sorts_the_failed_checks() {
    let checks = [Check::WaveSpeedBound, Check::StepCount];
    let report = run_checks::<Upwind<NoOp>>(&checks, &cases());
    let ran: Box<[Check]> = report.failures().iter().map(|failure| failure.check).collect();
    assert_eq!(&*ran, checks, "the failures are in the order the checks ran");
    let sorted = [Check::StepCount, Check::WaveSpeedBound];
    assert_eq!(&*report.failed_checks(), sorted, "the failed checks are sorted");
    let text = report.to_string();
    let lines: Box<[&str]> = text.lines().collect();
    assert_eq!(lines.len(), 2, "one line per failure:\n{text}");
    assert!(lines[0].starts_with("ERROR wave-speed-bound: step, N = 32"), "the first:\n{text}");
    assert!(lines[1].starts_with("ERROR step-count: step, N = 32"), "the second:\n{text}");
}

// Goal: a report with a failure does not pass, and the panic holds the failure's `ERROR` line.
// Method: the large-step scheme fails the step count; the assertion fires.
#[test]
#[should_panic(expected = "1 reference checks failed:\nERROR step-count: step, N = 32")]
fn a_report_with_a_failure_does_not_pass() {
    let report = run_checks::<Upwind<LargeStep>>(&[Check::StepCount], &cases());
    assert_eq!(report.failures().len(), 1, "the step count fails");
    report.assert_passed();
}

/// A text sink that takes nothing.
#[derive(Debug)]
struct Full;

impl fmt::Write for Full {
    fn write_str(&mut self, _text: &str) -> fmt::Result {
        Err(fmt::Error)
    }
}

// Goal: a report whose text cannot be written returns the writer's error, as `Display` asks, and
// does not panic. Method: write a report with a failure to a sink that takes nothing.
#[test]
fn a_report_passes_on_the_error_of_its_writer() {
    let report = run_checks::<Upwind<LargeStep>>(&[Check::StepCount], &cases());
    assert_eq!(report.failures().len(), 1, "the step count fails");
    let written = fmt::write(&mut Full, format_args!("{report}"));
    assert_eq!(written, Err(fmt::Error), "the writer's error comes back");
}
