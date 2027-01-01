//! The tests of `super` at its edges: a scheme whose second run of a pair alone is wrong, the
//! verdicts on rows written out here, and cases that a check refuses. `crate::checks::tests` runs
//! the checks on whole schemes.

use core::marker::PhantomData;
use core::sync::atomic::{AtomicU32, Ordering};

use base::index::CellCount;

use super::{Comparison, Mirror, compare_row, translation_verdict};
use crate::checks::rusanov::{self, Rusanov};
use crate::checks::schemes::{ProducesNan, Sound, Upwind, ZeroGradientWrap};
use crate::checks::{Case, Check, Failure, run_check, run_euler_check};
use crate::contract::{Axis, Boundary, EulerInitial, Initial, Problem, Scheme};

/// The end time of the runs, a few steps at N = 32.
const END_TIME: f64 = 0.0625;

/// A step of 1 on the left half, at N = 32 and 64.
fn cases() -> [Case; 1] {
    let initials: Box<[Initial]> = [32_u32, 64]
        .into_iter()
        .map(|cells| {
            let averages = (0..cells).map(|cell| if 2 * cell < cells { 1.0 } else { 0.0 });
            Initial::new(averages.collect())
        })
        .collect();
    assert_eq!(initials.len(), 2, "one start per resolution");
    [Case::new("step", END_TIME, initials)]
}

/// Picks the runs that an [`Altered`] scheme gets wrong, by the problem that it is set up from.
trait Choice {
    /// Whether the run of `problem` is a wrong one.
    fn picks(problem: &Problem<'_>) -> bool;
}

/// Picks every second scheme made: the second run of each pair of determinism.
#[derive(Debug)]
struct Second;

/// 0 and 1 in turn, for [`Second`]. One test alone makes such schemes, so that no other test's come
/// between.
static TURN: AtomicU32 = AtomicU32::new(0);

impl Choice for Second {
    fn picks(_problem: &Problem<'_>) -> bool {
        TURN.fetch_xor(1, Ordering::Relaxed) == 1
    }
}

/// Picks the runs of negative speed: the mirror image of the first run of a case.
#[derive(Debug)]
struct Leftward;

impl Choice for Leftward {
    fn picks(problem: &Problem<'_>) -> bool {
        problem.speed() < 0.0
    }
}

/// Picks the runs along y.
#[derive(Debug)]
struct AlongY;

impl Choice for AlongY {
    fn picks(problem: &Problem<'_>) -> bool {
        problem.axis() == Axis::AlongY
    }
}

/// Picks the runs from the data of [`cases`] moved by half a period, whose first cell holds 0.
#[derive(Debug)]
struct Moved;

impl Choice for Moved {
    fn picks(problem: &Problem<'_>) -> bool {
        problem.initial().averages().first().is_some_and(|average| *average < 0.5)
    }
}

/// What an [`Altered`] scheme gets wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alteration {
    /// Its averages are NaN.
    Averages,
    /// It counts one step too many.
    Count,
    /// Its wave-speed bound is twice |a|.
    Bound,
}

/// Chooses the alteration at compile time, since [`Scheme::new`] takes only the problem.
trait Altering {
    /// The alteration.
    const ALTERATION: Alteration;
}

/// Marks [`Alteration::Averages`].
#[derive(Debug)]
struct Averages;

impl Altering for Averages {
    const ALTERATION: Alteration = Alteration::Averages;
}

/// Marks [`Alteration::Count`].
#[derive(Debug)]
struct Count;

impl Altering for Count {
    const ALTERATION: Alteration = Alteration::Count;
}

/// Marks [`Alteration::Bound`].
#[derive(Debug)]
struct Bound;

impl Altering for Bound {
    const ALTERATION: Alteration = Alteration::Bound;
}

/// Upwind that reports the alteration `A` after the runs that `C` picks, and is sound in every
/// other.
#[derive(Debug)]
struct Altered<C, A> {
    /// The sound scheme.
    scheme: Upwind<Sound>,
    /// The averages it reports.
    averages: Box<[f64]>,
    /// Whether `C` picked this run.
    picked: bool,
    /// The choice and the alteration.
    kinds: PhantomData<(C, A)>,
}

impl<C: Choice, A: Altering> Altered<C, A> {
    /// Whether this run reports `alteration`: a picked one, once it has taken a step.
    fn reports(&self, alteration: Alteration) -> bool {
        self.picked && self.scheme.steps() > 0 && A::ALTERATION == alteration
    }
}

impl<C: Choice, A: Altering> Scheme for Altered<C, A> {
    fn new(problem: &Problem<'_>) -> Self {
        let scheme = Upwind::new(problem);
        assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
        let averages = scheme.cell_averages().into();
        Self { scheme, averages, picked: C::picks(problem), kinds: PhantomData }
    }

    fn advance_to(&mut self, time: f64) {
        self.scheme.advance_to(time);
        assert!(self.scheme.steps() > 0, "a run to a later time takes a step");
        self.averages = self.scheme.cell_averages().into();
        if self.reports(Alteration::Averages) {
            self.averages.fill(f64::NAN);
        }
    }

    fn cell_averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        self.scheme.cells_along(axis)
    }

    fn steps(&self) -> u32 {
        self.scheme.steps() + u32::from(self.reports(Alteration::Count))
    }

    fn wave_speed_max(&self) -> f64 {
        let bound = self.scheme.wave_speed_max();
        if self.reports(Alteration::Bound) { 2.0 * bound } else { bound }
    }
}

/// The failure of `check` on the scheme `S` from [`cases`].
fn failure_of<S: Scheme>(check: Check) -> Failure {
    let failure = run_check::<S>(check, &cases()).expect_err("the wrong run fails the check");
    assert!(!failure.message.is_empty(), "a failure says what it saw");
    failure
}

/// Asserts that a NaN in the runs that `C` picks fails `check` as finite first, in the run that
/// `picked` names, and that a step too many there fails it as itself, in the run that `judged`
/// names.
fn assert_second_run_is_judged<C: Choice>(check: Check, picked: &str, judged: &str) {
    assert!(!picked.is_empty(), "a failure names its run");
    assert!(!judged.is_empty(), "a failure names its run");
    let nan = failure_of::<Altered<C, Averages>>(check);
    assert_eq!(nan.check, Check::Finite, "{check}: a NaN fails finite first: {nan}");
    let start = format!("{picked}, in {check} at t = 0.0625: ");
    assert!(nan.message.starts_with(&start), "the line starts with {start}: {nan}");
    let count = failure_of::<Altered<C, Count>>(check);
    assert_eq!(count.check, check, "a step too many fails {check} as itself: {count}");
    // Each step is 0.45/32, so a run to 1/16 takes ⌈2/0.45⌉ = 5.
    assert_eq!(count.message, format!("{judged}: 6 steps against 5"), "{check} compares the steps");
}

// Goal: determinism judges the second of its two runs as it does the first: a value that is not
// finite, a step more and another wave-speed bound each fail it, as an `ERROR` line and not as a
// panic (symmetry and determinism tier). Method: upwind whose every second scheme is altered. One
// test makes them all, since they take turns.
#[test]
fn a_wrong_second_run_fails_determinism() {
    let run = "step, N = 32, a = 1, along x";
    assert_second_run_is_judged::<Second>(Check::Determinism, run, run);
    let bound = failure_of::<Altered<Second, Bound>>(Check::Determinism);
    assert_eq!(bound.check, Check::Determinism, "another bound fails determinism: {bound}");
    let expected = format!("{run}: the wave-speed bounds of two runs differ, 1e0 and 2e0");
    assert_eq!(bound.message, expected, "the line holds both bounds");
}

// Goal: mirror symmetry judges the mirrored run (symmetry and determinism tier). Method: upwind
// that is altered at negative speeds alone, so that the run of a = 1 is sound and its mirror image
// is not.
#[test]
fn a_wrong_mirrored_run_fails_mirror_symmetry() {
    let (picked, judged) = ("step, N = 32, a = -1, along x", "step, N = 32, a = 1, along x");
    assert_second_run_is_judged::<Leftward>(Check::MirrorSymmetry, picked, judged);
}

// Goal: rotation judges the turned run (symmetry and determinism tier). Method: upwind that is
// altered along y alone.
#[test]
fn a_wrong_turned_run_fails_rotation() {
    let run = "step, N = 32, a = 1, along y";
    assert_second_run_is_judged::<AlongY>(Check::Rotation, run, run);
}

// Goal: translation invariance judges the run from the moved data (symmetry and determinism tier).
// Method: upwind that is altered where the first cell starts at 0, as it does once the step has
// moved by half a period.
#[test]
fn a_wrong_moved_run_fails_translation_invariance() {
    let run = "step, N = 32, a = 1, along x";
    assert_second_run_is_judged::<Moved>(Check::TranslationInvariance, run, run);
}

// Goal: each bitwise check reports a first run that is not finite as finite first, not as a panic
// (symmetry and determinism tier). Method: upwind that writes a NaN in every run.
#[test]
fn a_first_run_that_is_not_finite_fails_every_bitwise_check() {
    for check in
        [Check::Determinism, Check::MirrorSymmetry, Check::Rotation, Check::TranslationInvariance]
    {
        let failure = failure_of::<Upwind<ProducesNan>>(check);
        assert_eq!(failure.check, Check::Finite, "{check} fails as finite first: {failure}");
    }
}

// Goal: translation invariance moves the data by half a period (its doc comment), so that the jump
// of a case at x = 0 moves as far from the wrap as it can. Method: the line of a wrong wrap at N =
// 32 says 16 cells.
#[test]
fn translation_invariance_moves_by_half_a_period() {
    let failure = failure_of::<Upwind<ZeroGradientWrap>>(Check::TranslationInvariance);
    assert_eq!(failure.check, Check::TranslationInvariance, "the wrap fails it: {failure}");
    let start = "step, N = 32, a = 1, along x: rotated by 16 cells, cell ";
    assert!(failure.message.starts_with(start), "the line starts with {start}: {failure}");
}

// Goal: translation invariance without a periodic case is refused, rather than passed without a
// run. Method: one Euler case of a gas at rest between outflow boundaries.
#[test]
#[should_panic(expected = "translation invariance needs a periodic case")]
fn translation_invariance_without_a_periodic_case_is_refused() {
    let initials: Box<[EulerInitial]> = [32_u32, 64]
        .into_iter()
        .map(|cells| {
            let row = |average: f64| (0..cells).map(|_cell| average).collect::<Box<[f64]>>();
            EulerInitial::new(1.5, Boundary::Outflow, [1.0, 0.0, 0.0, 0.0, 1.0].map(row))
        })
        .collect();
    let case = [Case::new("rest", END_TIME, initials)];
    let outcome = run_euler_check::<Rusanov<rusanov::Sound>>(Check::TranslationInvariance, &case);
    assert!(outcome.is_err(), "unreachable: the cases must be refused");
}

// Goal: the verdict of translation invariance names the first cell that differs, in the order of
// the moved run, with both values, and refuses a run of another length. Method: four distinct
// averages moved by one cell, by none and by three, then with the last cell wrong, with two cells
// wrong, and with one left out.
#[test]
fn the_translation_verdict_names_the_cell_that_differs() {
    let result = [1.0, 2.0, 3.0, 4.0];
    assert_eq!(translation_verdict(&result, &[4.0, 1.0, 2.0, 3.0], 1), Ok(()), "moved by one");
    assert_eq!(translation_verdict(&result, &result, 0), Ok(()), "not moved");
    assert_eq!(translation_verdict(&result, &[2.0, 3.0, 4.0, 1.0], 3), Ok(()), "moved by three");
    let last = translation_verdict(&result, &[4.0, 1.0, 2.0, 5.0], 1);
    let phrase_last = "rotated by 1 cells, cell 3 is 5e0, not 3e0";
    assert_eq!(last, Err(phrase_last.to_owned()), "the last cell is compared too");
    let differs = translation_verdict(&result, &[4.0, 1.0, 5.0, 6.0], 1);
    let phrase = "rotated by 1 cells, cell 2 is 5e0, not 2e0";
    assert_eq!(differs, Err(phrase.to_owned()), "cell 2 is the first");
    let short = translation_verdict(&result, &[4.0, 1.0, 2.0], 1);
    assert_eq!(short, Err("3 averages after the rotation, not 4".to_owned()), "a cell is missing");
}

// Goal: a rotation by all the cells, which moves nothing, is refused (`translation_verdict`).
// Method: four averages rotated by four; the assertion fires.
#[test]
#[should_panic(expected = "the rotation 4 must be below 4 cells")]
fn a_rotation_by_every_cell_is_refused() {
    let result = [1.0, 2.0, 3.0, 4.0];
    let verdict = translation_verdict(&result, &result, 4);
    assert!(verdict.is_err(), "unreachable: the rotation must be refused");
}

// Goal: a mirror image negates the momentum along its own axis alone (`Mirror::NegatedAlong`).
// Method: the y momentum and a kept variable, mirrored along each axis.
#[test]
fn a_mirror_image_negates_the_momentum_along_its_axis_alone() {
    for axis in Axis::ALL {
        let momentum = Mirror::NegatedAlong(Axis::AlongY).about(axis);
        let negated = matches!(momentum, Comparison::Negated);
        assert_eq!(negated, axis == Axis::AlongY, "the y momentum mirrored along {axis}");
        let kept = Mirror::Kept.about(axis);
        assert!(matches!(kept, Comparison::Same), "a kept variable mirrored along {axis}");
    }
}

// Goal: a row compares bit for bit, and a negated one up to the sign of a zero alone
// (`Comparison::Negated`). Method: rows with zeros of both signs, and one that differs in a cell.
#[test]
fn a_negated_row_compares_up_to_the_sign_of_zero() {
    let row = [1.5, 0.0, -0.0, -2.0];
    for zeros in [[0.0, 0.0], [-0.0, -0.0], [0.0, -0.0]] {
        let other = [-1.5, zeros[0], zeros[1], 2.0];
        let verdict = compare_row(&row, &other, Comparison::Negated);
        assert_eq!(verdict, Ok(()), "the zeros {zeros:?} match");
    }
    assert_eq!(compare_row(&row, &row, Comparison::Same), Ok(()), "a row is itself");
    let signed = compare_row(&row, &[1.5, 0.0, 0.0, -2.0], Comparison::Same);
    let phrase = "cell 2 is -0e0 against 0e0 (Same)";
    assert_eq!(signed, Err(phrase.to_owned()), "the sign of a zero counts in the same run");
    let differs = compare_row(&row, &[-1.5, 0.0, 0.0, 3.0], Comparison::Negated);
    let negated = "cell 3 is -2e0 against -3e0 (Negated)";
    assert_eq!(differs, Err(negated.to_owned()), "another value differs");
}
