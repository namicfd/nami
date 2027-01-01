//! The contracts as the shared checks drive them (ADR-0042, point 1: one contract per equation
//! system).
//!
//! Every generic check that several systems select is written once. Finite first, conservation,
//! determinism, mirror symmetry, rotation, the maximum principle and the total variation are
//! written over [`Contract`], and so is translation invariance, the periodic boundary's check that
//! every system selects (`super::boundary_checks`). Rotation and translation invariance also need
//! [`OneAxis`], a problem that varies along one axis. The step rule and the wave-speed bound of the
//! systems whose speed is their state's are written over [`Stepwise`] (`super::steps`), and
//! advection has its own (`super::invariants`). A contract says what the conserved variables are,
//! how a check sets up the runs of an initial resolution, what the mirror image, a turn to
//! another axis and a translation of a problem are, and how a scheme is run to a time and read
//! back:
//!
//! - [`Advected`] wraps a [`Scheme`] for linear advection, which advances to a time in one call;
//! - [`Stepped`] wraps a [`BurgersScheme`], which the check steps one step at a time, reading the
//!   state each step starts from. The checks that look at every step, the step rule, the wave-speed
//!   bound and entropy decay, read its [`Stride`]s. Its step count is the check's own count of the
//!   steps it drove, which the step rule holds the scheme's to, so the margins that grow with the
//!   steps do not trust the scheme's count;
//! - `super::euler::SteppedEuler` wraps an `EulerScheme`, and
//!   `super::shallow_water::SteppedShallowWater` a `ShallowWaterScheme`, stepped the same way;
//! - `crate::multi_axis` wraps a scheme for either system with several active axes, stepped the
//!   same way too.

use base::index::CellCount;

use super::invariants::{conservation_per_step, sum_compensated};
use super::steps::{Course, STEP_LIMIT, Stepwise, Stride, drive_through};
use super::symmetry::Mirror;
use super::{Check, Failure, SPEEDS, describe};
use crate::contract::{
    Axis, Boundary, BurgersProblem, BurgersScheme, Courant, Initial, InitialAverages, Method,
    Problem, Scheme, System, largest_magnitude,
};
use crate::thresholds::{BURGERS_COURANT_NUMBER, COURANT_NUMBER};

/// One conserved variable of a system, as the shared checks read it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Variable {
    /// Its name in an `ERROR` line of a system of several variables.
    pub(crate) name: &'static str,
    /// What becomes of it in the mirror image of a run.
    pub(crate) mirror: Mirror,
}

/// What the conservation check holds the total Σ Ū of one variable to, with the factor Δx dropped.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Total {
    /// The scale of the round-off (`crate::thresholds::CONSERVATION_CONSTANT`,
    /// `crate::thresholds::CONSERVATION_CONSTANT_BURGERS`,
    /// `crate::thresholds::CONSERVATION_CONSTANT_EULER`,
    /// `crate::thresholds::CONSERVATION_CONSTANT_SHALLOW_WATER`).
    pub(crate) scale: f64,
    /// What has flowed in through the faces at the ends of the axis: 0 on a periodic run. None
    /// where the total changes by an amount that the check does not know, so that it holds the
    /// total to nothing: shallow water's normal momentum over a bed that is not flat, which exerts
    /// a force, and all its totals on an outflow run over such a bed, whose state at the
    /// boundaries may not be constant.
    pub(crate) inflow: Option<f64>,
}

/// What a check reads back of a scheme after a step, before it judges any of it finite.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reading<'run> {
    /// The averages, as [`Contract::averages`] lists them.
    pub(crate) averages: &'run [f64],
    /// The time that the step ended at.
    pub(crate) end: f64,
    /// The wave-speed bound of the step.
    pub(crate) bound: f64,
}

/// A system's contract as the shared checks drive it: the runs a check sets up, and a scheme
/// in one of them.
pub(crate) trait Contract: Sized {
    /// The system whose contract this is.
    const SYSTEM: System;

    /// The conserved variables, in the order in which the averages list them.
    const VARIABLES: &'static [Variable];

    /// The start of a run.
    type Initial: InitialAverages + 'static;

    /// A run that a check sets up, borrowing its initial averages.
    type Problem<'initial>: Copy;

    /// The own runs of a case from `initial`.
    ///
    /// In 1D they lie along x, at the Courant number of the system's reference runs:
    /// [`COURANT_NUMBER`] for advection, Euler and shallow water and [`BURGERS_COURANT_NUMBER`] for
    /// Burgers. In a box (`crate::multi_axis`) there is one, along the axes that its cells give and
    /// at the Courant number that it brings.
    fn problems(initial: &Self::Initial) -> Box<[Self::Problem<'_>]>;

    /// The axes that `problem` has a mirror image along: the one that it varies along, which is
    /// x for the runs of a problem that varies along one ([`Contract::problems`]).
    fn active_axes(_problem: &Self::Problem<'_>) -> Box<[Axis]> {
        Box::new([Axis::AlongX])
    }

    /// The initial averages of the mirror image of `initial` along `axis`, one of
    /// [`Contract::active_axes`], about the middle of the domain.
    fn mirror_initial(initial: &Self::Initial, axis: Axis) -> Self::Initial;

    /// The `averages` of the run of the mirror image of `problem` along `axis`, with their cells
    /// put back in the order of its own, and no sign changed ([`Variable::mirror`]): each
    /// variable's cells reversed, for a problem that varies along one axis.
    fn reflected(_problem: &Self::Problem<'_>, averages: &[f64], axis: Axis) -> Box<[f64]> {
        reversed_rows(averages, Self::SYSTEM, axis)
    }

    /// The mirror image of `problem`, whose initial averages `mirrored` are the mirror image of
    /// its own ([`Contract::mirror_initial`]).
    fn mirror<'mirrored>(
        problem: &Self::Problem<'_>,
        mirrored: &'mirrored Self::Initial,
    ) -> Self::Problem<'mirrored>;

    /// The boundary at both ends of the axis of `problem`.
    fn boundary(problem: &Self::Problem<'_>) -> Boundary;

    /// The initial averages of `problem`.
    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial Self::Initial;

    /// The run in an `ERROR` line.
    fn describe(problem: &Self::Problem<'_>, label: &str) -> String;

    /// A new scheme set up from `problem`, at time 0 with no step taken.
    fn start(problem: &Self::Problem<'_>) -> Self;

    /// Advances the scheme to `time`, at least the time it reached, and returns the steps that the
    /// check drove it through ([`Stepwise::step`]), in order: none for a scheme that advances in
    /// one call.
    ///
    /// A run that the check steps ([`Stepwise`]) may stop short of `time` without a failure: at a
    /// step that does not advance its time, or after [`STEP_LIMIT`] steps. The step rule
    /// reports that the run stopped short, and every selection for such a system includes it
    /// (`super::select`), as the lake at rest does for its own runs. The other checks judge the
    /// state the run stopped at.
    ///
    /// # Errors
    ///
    /// A [`Check::Finite`] failure, naming `check` and the run `context`, if an average, or for a
    /// stepped system the time or the wave-speed bound of a step, is not finite; for Euler and
    /// shallow water, a [`Check::Admissible`] one if a cell is not admissible.
    fn advance_to(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure>;

    /// Advances the scheme toward `time` for as long as what flows through the ends of the axis
    /// is known ([`Contract::totals`]): to `time` itself on a periodic run, where nothing does.
    ///
    /// # Errors
    ///
    /// As [`Contract::advance_to`].
    fn advance_accounted(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        self.advance_to(time, check, context)
    }

    /// The current cell averages: the N cells of each of [`Contract::VARIABLES`], one variable
    /// after another, cell i of each at position i.
    fn averages(&self) -> &[f64];

    /// The cells along `axis` that the scheme reports.
    fn cells_along(&self, axis: Axis) -> CellCount;

    /// The steps taken so far, as the margins count them.
    fn steps(&self) -> u32;

    /// The wave-speed bound of the last step.
    fn wave_speed(&self) -> f64;

    /// The conservation constant of one step of `method`, in the units of [`Total::scale`].
    fn conservation_per_step(method: Method) -> f64 {
        conservation_per_step(Self::SYSTEM, method)
    }

    /// What the conservation check holds the total of each of [`Contract::VARIABLES`] to.
    fn totals(&self) -> Box<[Total]>;

    /// The first value of `reading` that is not finite, an average, the time or the wave-speed
    /// bound, as a phrase for an `ERROR` line.
    fn non_finite(reading: &Reading<'_>) -> Option<String> {
        let Reading { averages, end, bound } = *reading;
        assert!(!averages.is_empty(), "a run has at least one cell");
        rows::<Self>(averages)
            .find_map(|(variable, row)| {
                non_finite_average(row).map(|phrase| named::<Self>(variable, &phrase))
            })
            .or_else(|| (!end.is_finite()).then(|| format!("the time is {end}")))
            .or_else(|| (!bound.is_finite()).then(|| format!("the wave-speed bound is {bound}")))
    }
}

/// The contract of a problem that varies along one axis, with one cell along each other: what
/// rotation and translation invariance need of it beside [`Contract`].
pub(crate) trait OneAxis: Contract {
    /// The axes that the rotation check turns a problem along x to: every other axis that the
    /// system can run along.
    const TURNS: &'static [Axis] = &[Axis::AlongY, Axis::AlongZ];

    /// `initial`, data along x, turned to lie along `axis`.
    fn turn_initial(initial: &Self::Initial, axis: Axis) -> Self::Initial;

    /// `problem` along `axis`, whose initial averages `turned` are its own turned to that axis
    /// ([`OneAxis::turn_initial`]), the rest kept.
    fn along<'turned>(
        problem: &Self::Problem<'_>,
        turned: &'turned Self::Initial,
        axis: Axis,
    ) -> Self::Problem<'turned>;

    /// The averages of a run along `axis`, turned back to lie along x.
    fn turned_back(averages: &[f64], axis: Axis) -> Box<[f64]>;

    /// `problem` from the initial averages `moved`, its own moved by whole cells
    /// ([`OneAxis::rotated`]), the rest kept.
    fn translated<'moved>(
        problem: &Self::Problem<'_>,
        moved: &'moved Self::Initial,
    ) -> Self::Problem<'moved>;

    /// `initial` moved along the axis by `rotation` whole cells of the periodic grid.
    fn rotated(initial: &Self::Initial, rotation: u32) -> Self::Initial;

    /// The axis `problem` varies along.
    fn axis(problem: &Self::Problem<'_>) -> Axis;
}

/// The cells of each variable of the contract `C` in `averages`, which lists them one variable
/// after another.
pub(crate) fn rows<C: Contract>(
    averages: &[f64],
) -> impl Iterator<Item = (&'static Variable, &[f64])> {
    let variables = C::VARIABLES.len();
    assert!(averages.len() >= variables, "every variable has at least one cell");
    assert!(averages.len().is_multiple_of(variables), "every variable has the same cells");
    C::VARIABLES.iter().zip(averages.chunks_exact(averages.len().div_euclid(variables)))
}

/// `averages`, the variables of `system` one after another, with the cells of each reversed: the
/// mirror image along `axis` of data that varies along x.
fn reversed_rows(averages: &[f64], system: System, axis: Axis) -> Box<[f64]> {
    assert_eq!(axis, Axis::AlongX, "data along x is mirrored along it");
    let variables = CellCount::new(system.variables()).to_usize();
    assert!(averages.len().is_multiple_of(variables), "every variable has the same cells");
    let rows = averages.chunks_exact(averages.len().div_euclid(variables));
    let back: Box<[f64]> = rows.flat_map(|row| row.iter().rev()).copied().collect();
    assert_eq!(back.len(), averages.len(), "the reflection keeps the cells");
    back
}

/// `phrase` of an `ERROR` line, after the name of `variable` if the contract `C` has several.
pub(crate) fn named<C: Contract>(variable: &Variable, phrase: &str) -> String {
    assert!(!phrase.is_empty(), "a phrase says what it saw");
    assert!(!variable.name.is_empty(), "a variable has a name");
    // #[gamma::skip(literal.int_increment, reason = "no system has two variables")]
    if C::VARIABLES.len() > 1 {
        format!("in {}, {phrase}", variable.name)
    } else {
        phrase.to_owned()
    }
}

/// The number of cells at each end of the axis, the lesser of the two, that hold the same averages
/// as the end cell, bit for bit, in every one of the variables of `system` that `averages` lists:
/// the far states.
pub(super) fn far_cells_of(averages: &[f64], system: System) -> u32 {
    let variables = CellCount::new(system.variables()).to_usize();
    assert!(averages.len() >= variables, "a run has at least one cell");
    assert!(averages.len().is_multiple_of(variables), "every variable has the same cells");
    let far = averages
        .chunks_exact(averages.len().div_euclid(variables))
        .map(|row| {
            let same = |own: &f64, end: Option<&f64>| {
                end.is_some_and(|average| own.to_bits() == average.to_bits())
            };
            let low = row.iter().take_while(|average| same(average, row.first())).count();
            let high = row.iter().rev().take_while(|average| same(average, row.last())).count();
            // #[gamma::skip(relational.lt_to_le, reason = "a tie is between equal counts")]
            CellCount::from_usize(if low < high { low } else { high }).value()
        })
        .min()
        .expect("a system has at least one variable");
    assert!(far >= 1, "the end cell holds its own averages");
    far
}

/// The cells that data can cross in one step of `method`: per stage one for donor cell, whose face
/// flux reads the cell on each side, and two for PLM, whose slopes read one cell more.
pub(super) fn reach_per_step(method: Method) -> u32 {
    let reach = match method {
        Method::DonorCellForwardEuler => 1,
        Method::Plm { .. } => 2,
    };
    let crossed = reach * u32::from(method.stages());
    assert!(crossed >= 1, "a step reads the neighbouring cells");
    assert!(crossed <= 6, "two cells in each of at most three stages");
    crossed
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
    type Initial = Initial;
    type Problem<'initial> = Problem<'initial>;

    const SYSTEM: System = System::Advection;
    const VARIABLES: &'static [Variable] = &[Variable { name: "ū", mirror: Mirror::Kept }];

    fn problems(initial: &Initial) -> Box<[Problem<'_>]> {
        assert_eq!(SPEEDS[0].to_bits(), (-SPEEDS[1]).to_bits(), "the speeds are ±|a|");
        let problems: Box<[Problem<'_>]> = SPEEDS
            .iter()
            .map(|speed| Problem::new(Axis::AlongX, *speed, Courant(COURANT_NUMBER), initial))
            .collect();
        assert_eq!(problems.len(), SPEEDS.len(), "one run per sign of the speed");
        problems
    }

    fn mirror_initial(initial: &Initial, axis: Axis) -> Initial {
        assert_eq!(axis, Axis::AlongX, "data along x is mirrored along it");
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

    fn boundary(_problem: &Problem<'_>) -> Boundary {
        Boundary::Periodic
    }

    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial Initial {
        problem.initial()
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

    fn advance_to(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        assert!(time.is_finite(), "a run advances to a finite time");
        assert!(!context.is_empty(), "a failure names its run");
        self.scheme.advance_to(time);
        match non_finite_average(self.scheme.cell_averages()) {
            None => Ok(Box::new([])),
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

    fn totals(&self) -> Box<[Total]> {
        assert!(self.scale >= 0.0, "a sum of magnitudes is not negative");
        Box::new([Total { scale: self.scale, inflow: Some(0.0) }])
    }
}

impl<S: Scheme> OneAxis for Advected<S> {
    fn turn_initial(initial: &Initial, _axis: Axis) -> Initial {
        initial.clone()
    }

    fn along<'turned>(
        problem: &Problem<'_>,
        turned: &'turned Initial,
        axis: Axis,
    ) -> Problem<'turned> {
        assert_eq!(turned.cells(), problem.cells(), "the turn keeps the cells");
        let along = Problem::new(axis, problem.speed(), Courant(problem.courant()), turned);
        assert_eq!(along.axis(), axis, "the run lies along the axis asked for");
        along
    }

    fn turned_back(averages: &[f64], _axis: Axis) -> Box<[f64]> {
        averages.into()
    }

    fn translated<'moved>(problem: &Problem<'_>, moved: &'moved Initial) -> Problem<'moved> {
        assert_eq!(moved.cells(), problem.cells(), "the translation keeps the cells");
        let largest = (moved.largest(), problem.initial().largest());
        assert_eq!(largest.0.to_bits(), largest.1.to_bits(), "the translation keeps max |ū|");
        Problem::new(problem.axis(), problem.speed(), Courant(problem.courant()), moved)
    }

    fn rotated(initial: &Initial, rotation: u32) -> Initial {
        initial.rotated(rotation)
    }

    fn axis(problem: &Problem<'_>) -> Axis {
        problem.axis()
    }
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

impl<S: BurgersScheme> Stepwise for Stepped<S> {
    const SPEED: &'static str = "max |ū|";

    fn step(&mut self, time: f64, check: Check, context: &str) -> Result<Stride, Failure> {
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
        if let Some(phrase) = Self::non_finite(&Reading { averages, end, bound }) {
            return Err(Failure {
                check: Check::Finite,
                message: format!("{context}, in {check} after step {driven}: {phrase}"),
            });
        }
        let reached = largest_magnitude(averages);
        // #[gamma::skip(relational.gt_to_ge, reason = "a tie is between equal magnitudes")]
        if reached > self.largest {
            self.largest = reached;
        }
        let steps = self.scheme.steps();
        // The largest magnitude is exact, so the speed and the step leave no slack.
        let (speed_slack, full_slack) = (0.0, 0.0);
        Ok(Stride { speed, speed_slack, full, full_slack, start, end, bound, steps, driven })
    }

    fn time(&self) -> f64 {
        let time = self.scheme.time();
        assert!(time.is_finite(), "a run's time is finite, as each step checks");
        time
    }
}

impl<S: BurgersScheme> Contract for Stepped<S> {
    type Initial = Initial;
    type Problem<'initial> = BurgersProblem<'initial>;

    const SYSTEM: System = System::Burgers;
    const VARIABLES: &'static [Variable] =
        &[Variable { name: "ū", mirror: Mirror::NegatedAlong(Axis::AlongX) }];

    fn problems(initial: &Initial) -> Box<[BurgersProblem<'_>]> {
        let problem = BurgersProblem::new(Axis::AlongX, Courant(BURGERS_COURANT_NUMBER), initial);
        assert_eq!(problem.cells(), initial.cells(), "the run keeps the cells");
        Box::new([problem])
    }

    fn mirror_initial(initial: &Initial, axis: Axis) -> Initial {
        assert_eq!(axis, Axis::AlongX, "data along x is mirrored along it");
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

    fn boundary(_problem: &BurgersProblem<'_>) -> Boundary {
        Boundary::Periodic
    }

    fn initial<'initial>(problem: &Self::Problem<'initial>) -> &'initial Initial {
        problem.initial()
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

    fn advance_to(
        &mut self,
        time: f64,
        check: Check,
        context: &str,
    ) -> Result<Box<[Stride]>, Failure> {
        drive_through(self, Course { time, steps_most: STEP_LIMIT, check, context })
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

    fn totals(&self) -> Box<[Total]> {
        assert!(self.largest > 0.0, "a Burgers run starts from a state not at rest");
        let scale = f64::from(self.cells.value()) * self.largest;
        Box::new([Total { scale, inflow: Some(0.0) }])
    }
}

impl<S: BurgersScheme> OneAxis for Stepped<S> {
    fn turn_initial(initial: &Initial, _axis: Axis) -> Initial {
        initial.clone()
    }

    fn along<'turned>(
        problem: &BurgersProblem<'_>,
        turned: &'turned Initial,
        axis: Axis,
    ) -> BurgersProblem<'turned> {
        assert_eq!(turned.cells(), problem.cells(), "the turn keeps the cells");
        let along = BurgersProblem::new(axis, Courant(problem.courant()), turned);
        assert_eq!(along.axis(), axis, "the run lies along the axis asked for");
        along
    }

    fn turned_back(averages: &[f64], _axis: Axis) -> Box<[f64]> {
        averages.into()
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

    fn rotated(initial: &Initial, rotation: u32) -> Initial {
        initial.rotated(rotation)
    }

    fn axis(problem: &BurgersProblem<'_>) -> Axis {
        problem.axis()
    }
}

#[cfg(test)]
mod edge_tests;
