//! The two contracts as the shared checks drive them (ADR-0042, point 1: one contract per
//! equation system).
//!
//! Every generic check that both systems select but the wave-speed bound is written once, over
//! [`Contract`]: finite first, conservation, determinism, mirror symmetry, rotation, the maximum
//! principle and the total variation; so is translation invariance, the periodic boundary's check
//! that both systems select (`super::boundary_checks`). The wave-speed bound is written for each
//! system (`super::invariants`, `super::burgers`), since Burgers' is checked in every step. A
//! contract says how a check sets up the runs of an initial resolution, what the mirror image and
//! a translation of a problem are, and how a scheme is run to a time and read back:
//!
//! - [`Advected`] wraps a [`Scheme`] for linear advection, which advances to a time in one call;
//! - [`Stepped`] wraps a [`BurgersScheme`], which the check steps one step at a time, reading the
//!   state each step starts from. The Burgers checks that look at every step, the step rule, the
//!   wave-speed bound and entropy decay, read its [`Stride`]s (`super::burgers`). Its step count is
//!   the check's own count of the steps it drove, which the step rule holds the scheme's to, so the
//!   margins that grow with the steps do not trust the scheme's count.

use base::index::CellCount;

use super::invariants::sum_compensated;
use super::symmetry::Comparison;
use super::{Check, Failure, SPEEDS, describe};
use crate::contract::{
    Axis, BurgersProblem, BurgersScheme, Courant, Initial, Problem, Scheme, System,
    largest_magnitude,
};
use crate::thresholds::{BURGERS_COURANT_NUMBER, COURANT_NUMBER};

/// The most steps a Burgers run may take: far above the ⌈t N max |ū⁰| / ν⌉ steps that a run
/// takes while max |ū| does not grow, such as 214 at t = 1/4, N = 128, max |ū⁰| = 2 and
/// ν = 3/10 (`crate::thresholds::BURGERS_COURANT_NUMBER`).
pub(crate) const STEP_LIMIT: u32 = 1 << 20;

/// A system's contract as the shared checks drive it: the runs a check sets up, and a scheme
/// in one of them.
pub(crate) trait Contract: Sized {
    /// The system whose contract this is.
    const SYSTEM: System;

    /// How a mirrored run's averages map onto the forward run's.
    const MIRROR: Comparison;

    /// A run that a check sets up, borrowing its initial averages.
    type Problem<'initial>: Copy;

    /// The runs along x from `initial`, at the Courant number of the system's reference runs:
    /// [`COURANT_NUMBER`] for advection and [`BURGERS_COURANT_NUMBER`] for Burgers.
    fn problems(initial: &Initial) -> Box<[Self::Problem<'_>]>;

    /// The initial averages of the mirror image of `initial` about x = ½.
    fn mirror_initial(initial: &Initial) -> Initial;

    /// The mirror image of `problem`, whose initial averages `mirrored` are the mirror image of
    /// its own ([`Contract::mirror_initial`]).
    fn mirror<'mirrored>(
        problem: &Self::Problem<'_>,
        mirrored: &'mirrored Initial,
    ) -> Self::Problem<'mirrored>;

    /// `problem` along `axis`, the rest kept.
    fn along<'initial>(problem: &Self::Problem<'initial>, axis: Axis) -> Self::Problem<'initial>;

    /// `problem` from the initial averages `moved`, its own moved by whole cells
    /// ([`Initial::rotated`]), the rest kept.
    fn translated<'moved>(
        problem: &Self::Problem<'_>,
        moved: &'moved Initial,
    ) -> Self::Problem<'moved>;

    /// The initial averages of `problem`.
    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial Initial;

    /// The axis `problem` varies along.
    fn axis(problem: &Self::Problem<'_>) -> Axis;

    /// The run in an `ERROR` line.
    fn describe(problem: &Self::Problem<'_>, label: &str) -> String;

    /// A new scheme set up from `problem`, at time 0 with no step taken.
    fn start(problem: &Self::Problem<'_>) -> Self;

    /// Advances the scheme to `time`, at least the time it reached.
    ///
    /// A Burgers run ([`Stepped`]) may stop short of `time` without a failure: at a step that
    /// does not advance its time, or after [`STEP_LIMIT`] steps. Only the step rule reports that
    /// the run stopped short, and every Burgers selection includes it (`super::select`). The
    /// other checks judge the state the run stopped at.
    ///
    /// # Errors
    ///
    /// A [`Check::Finite`] failure, naming `check` and the run `context`, if an average, or for
    /// Burgers the time or the wave-speed bound of a step, is not finite.
    fn advance_to(&mut self, time: f64, check: Check, context: &str) -> Result<(), Failure>;

    /// The current cell averages, cell i at position i.
    fn averages(&self) -> &[f64];

    /// The cells along `axis` that the scheme reports.
    fn cells_along(&self, axis: Axis) -> CellCount;

    /// The steps taken so far, as the margins count them.
    fn steps(&self) -> u32;

    /// The wave-speed bound of the last step.
    fn wave_speed(&self) -> f64;

    /// The scale of the conservation check, with the factor Δx dropped
    /// (`crate::thresholds::CONSERVATION_CONSTANT`,
    /// `crate::thresholds::CONSERVATION_CONSTANT_BURGERS`).
    fn mass_scale(&self) -> f64;
}

/// The first average of `averages` that is not finite, with its position, as a phrase for an
/// `ERROR` line.
fn non_finite_average(averages: &[f64]) -> Option<String> {
    assert!(!averages.is_empty(), "a run has at least one cell");
    let found = averages.iter().enumerate().find(|(_, average)| !average.is_finite());
    let phrase =
        found.map(|(position, average)| format!("the average of cell {position} is {average}"));
    assert!(phrase.as_ref().is_none_or(|text| !text.is_empty()), "a phrase says what it saw");
    phrase
}

/// A scheme for linear advection in a run, with the scale of its conservation check.
#[derive(Debug)]
pub(crate) struct Advected<S> {
    /// The scheme.
    scheme: S,
    /// Σ |ū⁰|, the conservation check's scale with Δx dropped.
    scale: f64,
}

impl<S: Scheme> Contract for Advected<S> {
    type Problem<'initial> = Problem<'initial>;

    const MIRROR: Comparison = Comparison::Reflected;
    const SYSTEM: System = System::Advection;

    fn problems(initial: &Initial) -> Box<[Problem<'_>]> {
        assert_eq!(SPEEDS[0].to_bits(), (-SPEEDS[1]).to_bits(), "the speeds are ±|a|");
        let problems: Box<[Problem<'_>]> = SPEEDS
            .iter()
            .map(|speed| Problem::new(Axis::AlongX, *speed, Courant(COURANT_NUMBER), initial))
            .collect();
        assert_eq!(problems.len(), SPEEDS.len(), "one run per sign of the speed");
        problems
    }

    fn mirror_initial(initial: &Initial) -> Initial {
        initial.mirrored()
    }

    fn mirror<'mirrored>(
        problem: &Problem<'_>,
        mirrored: &'mirrored Initial,
    ) -> Problem<'mirrored> {
        assert_eq!(mirrored.cells(), problem.cells(), "the mirror keeps the cells");
        let mirror =
            Problem::new(problem.axis(), -problem.speed(), Courant(problem.courant()), mirrored);
        assert_eq!(mirror.speed().to_bits(), (-problem.speed()).to_bits(), "the speed reverses");
        mirror
    }

    fn along<'initial>(problem: &Self::Problem<'initial>, axis: Axis) -> Self::Problem<'initial> {
        let along =
            Problem::new(axis, problem.speed(), Courant(problem.courant()), problem.initial());
        assert_eq!(along.axis(), axis, "the run lies along the axis asked for");
        along
    }

    fn translated<'moved>(problem: &Problem<'_>, moved: &'moved Initial) -> Problem<'moved> {
        assert_eq!(moved.cells(), problem.cells(), "the translation keeps the cells");
        let largest = (moved.largest(), problem.initial().largest());
        assert_eq!(largest.0.to_bits(), largest.1.to_bits(), "the translation keeps max |ū|");
        Problem::new(problem.axis(), problem.speed(), Courant(problem.courant()), moved)
    }

    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial Initial {
        problem.initial()
    }

    fn axis(problem: &Problem<'_>) -> Axis {
        problem.axis()
    }

    fn describe(problem: &Problem<'_>, label: &str) -> String {
        describe(problem, label)
    }

    fn start(problem: &Problem<'_>) -> Self {
        let scheme = S::new(problem);
        assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
        let scale =
            sum_compensated(problem.initial().averages().iter().map(|average| average.abs()));
        assert!(scale >= 0.0, "a sum of magnitudes is not negative");
        Self { scheme, scale }
    }

    fn advance_to(&mut self, time: f64, check: Check, context: &str) -> Result<(), Failure> {
        assert!(time.is_finite(), "a run advances to a finite time");
        assert!(!context.is_empty(), "a failure names its run");
        self.scheme.advance_to(time);
        match non_finite_average(self.scheme.cell_averages()) {
            None => Ok(()),
            Some(phrase) => Err(Failure {
                check: Check::Finite,
                message: format!("{context}, in {check} at t = {time}: {phrase}"),
            }),
        }
    }

    fn averages(&self) -> &[f64] {
        self.scheme.cell_averages()
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        self.scheme.cells_along(axis)
    }

    fn steps(&self) -> u32 {
        self.scheme.steps()
    }

    fn wave_speed(&self) -> f64 {
        self.scheme.wave_speed_max()
    }

    fn mass_scale(&self) -> f64 {
        assert!(self.scale >= 0.0, "a sum of magnitudes is not negative");
        self.scale
    }
}

/// One step that a check drove a Burgers scheme through, as the Burgers checks read it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stride {
    /// The largest |ū| of the averages the step started from: the true largest wave speed.
    pub(crate) speed: f64,
    /// The full step that the reference computes for that state, ν / (N max |ū|) = ν Δx / max |ū|,
    /// infinite for a state at rest.
    pub(crate) full: f64,
    /// The scheme's time before the step.
    pub(crate) start: f64,
    /// The scheme's time after it.
    pub(crate) end: f64,
    /// The wave-speed bound the scheme reports for the step.
    pub(crate) bound: f64,
    /// The steps the scheme reports after it.
    pub(crate) steps: u32,
    /// The steps the check has driven, this one included.
    pub(crate) driven: u32,
}

/// A scheme for Burgers' equation in a run, which the check steps one step at a time.
#[derive(Debug)]
pub(crate) struct Stepped<S> {
    /// The scheme.
    scheme: S,
    /// The cells N, a power of two (`super::Case`), so N max |ū| is exact.
    cells: CellCount,
    /// The Courant number ν.
    courant: f64,
    /// The steps the check has driven: the calls of [`BurgersScheme::step_toward`].
    driven: u32,
    /// The largest max |ū| of the states the run has passed through, the initial one included.
    largest: f64,
}

impl<S: BurgersScheme> Stepped<S> {
    /// Drives one step toward `time`, later than the scheme's time, and reads it back.
    ///
    /// # Errors
    ///
    /// A [`Check::Finite`] failure, naming `check` and the run `context`, if an average, the
    /// time or the wave-speed bound after the step is not finite.
    pub(crate) fn step(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Stride, Failure> {
        assert!(self.driven < STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
        let start = self.scheme.time();
        assert!(start < time, "a step is driven only toward a later time, {start} < {time}");
        let speed = largest_magnitude(self.scheme.cell_averages());
        let full = self.courant / (f64::from(self.cells.value()) * speed);
        self.scheme.step_toward(time);
        self.driven += 1;
        let (end, bound) = (self.scheme.time(), self.scheme.wave_speed_max());
        let averages = self.scheme.cell_averages();
        assert_eq!(CellCount::from_usize(averages.len()), self.cells, "a run keeps its cells");
        let driven = self.driven;
        let non_finite = non_finite_average(averages)
            .or_else(|| (!end.is_finite()).then(|| format!("the time is {end}")))
            .or_else(|| (!bound.is_finite()).then(|| format!("the wave-speed bound is {bound}")));
        if let Some(phrase) = non_finite {
            return Err(Failure {
                check: Check::Finite,
                message: format!("{context}, in {check} after step {driven}: {phrase}"),
            });
        }
        let reached = largest_magnitude(averages);
        if reached > self.largest {
            self.largest = reached;
        }
        Ok(Stride { speed, full, start, end, bound, steps: self.scheme.steps(), driven })
    }

    /// The scheme's time, finite: [`Stepped::step`] fails a time that is not.
    pub(crate) fn time(&self) -> f64 {
        let time = self.scheme.time();
        assert!(time.is_finite(), "a run's time is finite, as each step checks");
        time
    }
}

impl<S: BurgersScheme> Contract for Stepped<S> {
    type Problem<'initial> = BurgersProblem<'initial>;

    const MIRROR: Comparison = Comparison::ReflectedNegated;
    const SYSTEM: System = System::Burgers;

    fn problems(initial: &Initial) -> Box<[BurgersProblem<'_>]> {
        let problem = BurgersProblem::new(Axis::AlongX, Courant(BURGERS_COURANT_NUMBER), initial);
        assert_eq!(problem.cells(), initial.cells(), "the run keeps the cells");
        Box::new([problem])
    }

    fn mirror_initial(initial: &Initial) -> Initial {
        initial.mirrored_negated()
    }

    fn mirror<'mirrored>(
        problem: &BurgersProblem<'_>,
        mirrored: &'mirrored Initial,
    ) -> BurgersProblem<'mirrored> {
        assert_eq!(mirrored.cells(), problem.cells(), "the mirror keeps the cells");
        let largest = (mirrored.largest(), problem.initial().largest());
        assert_eq!(largest.0.to_bits(), largest.1.to_bits(), "the negated mirror keeps max |ū|");
        BurgersProblem::new(problem.axis(), Courant(problem.courant()), mirrored)
    }

    fn along<'initial>(problem: &Self::Problem<'initial>, axis: Axis) -> Self::Problem<'initial> {
        let along = BurgersProblem::new(axis, Courant(problem.courant()), problem.initial());
        assert_eq!(along.axis(), axis, "the run lies along the axis asked for");
        along
    }

    fn translated<'moved>(
        problem: &BurgersProblem<'_>,
        moved: &'moved Initial,
    ) -> BurgersProblem<'moved> {
        assert_eq!(moved.cells(), problem.cells(), "the translation keeps the cells");
        let largest = (moved.largest(), problem.initial().largest());
        assert_eq!(largest.0.to_bits(), largest.1.to_bits(), "the translation keeps max |ū|");
        BurgersProblem::new(problem.axis(), Courant(problem.courant()), moved)
    }

    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial Initial {
        problem.initial()
    }

    fn axis(problem: &BurgersProblem<'_>) -> Axis {
        problem.axis()
    }

    fn describe(problem: &BurgersProblem<'_>, label: &str) -> String {
        assert!(!label.is_empty(), "a case has a name");
        let cells = problem.cells().value();
        assert!(cells >= super::CELLS_COARSEST, "a check runs at N ≥ 32");
        format!("{label}, N = {cells}, along {}", problem.axis())
    }

    fn start(problem: &BurgersProblem<'_>) -> Self {
        let scheme = S::new(problem);
        assert_eq!(scheme.steps(), 0, "a new scheme has taken no step");
        assert_eq!(scheme.time().to_bits(), 0.0_f64.to_bits(), "a new scheme is at time 0");
        let largest = problem.initial().largest();
        Self { scheme, cells: problem.cells(), courant: problem.courant(), driven: 0, largest }
    }

    fn advance_to(&mut self, time: f64, check: Check, context: &str) -> Result<(), Failure> {
        assert!(time.is_finite(), "a run advances to a finite time");
        assert!(!context.is_empty(), "a failure names its run");
        // A scheme already past `time` is left there: the step rule fails a step past the end.
        for _ in 0..STEP_LIMIT {
            if self.time() >= time || self.driven >= STEP_LIMIT {
                break;
            }
            let stride = self.step(time, check, context)?;
            if stride.end <= stride.start {
                // A time that stands still would never reach the end: the step rule fails it.
                break;
            }
        }
        Ok(())
    }

    fn averages(&self) -> &[f64] {
        self.scheme.cell_averages()
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        self.scheme.cells_along(axis)
    }

    fn steps(&self) -> u32 {
        self.driven
    }

    fn wave_speed(&self) -> f64 {
        self.scheme.wave_speed_max()
    }

    fn mass_scale(&self) -> f64 {
        assert!(self.largest > 0.0, "a Burgers run starts from a state not at rest");
        f64::from(self.cells.value()) * self.largest
    }
}
