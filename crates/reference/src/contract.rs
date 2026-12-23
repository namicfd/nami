//! The contracts a scheme implements, one per equation system, and the properties it declares
//! (ADR-0042, point 1).
//!
//! A scheme for linear advection implements [`Scheme`]. The checks set up each run as a
//! [`Problem`] and read back the cell averages, the cells along each axis, the step count and
//! the wave-speed bound. A scheme for Burgers' equation implements [`BurgersScheme`], set up
//! from a [`BurgersProblem`]: its speed is its state's, so its time step changes from step to
//! step, and the checks drive it one step at a time and read it between steps. What a
//! combination claims is its [`Properties`], which the table of combinations
//! (`crate::combinations`) holds and the checks follow from (`crate::checks`); the implementer
//! does not pick them.
//!
//! The initial data reaches a scheme only as cell averages ([`Initial`]), without the profile they
//! came from. Neither `kernels` nor the library of `solver` depends on `reference`, so the code
//! under test cannot call its exact solutions, those that are public included.

use core::fmt;

use base::index::CellCount;

/// The axis of the 3D data model that a 1D problem lies along (ADR-0042, point 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// The problem varies along x, with one cell along y and z.
    AlongX,
    /// The problem varies along y, with one cell along z and x.
    AlongY,
    /// The problem varies along z, with one cell along x and y.
    AlongZ,
}

impl Axis {
    /// The three axes, in the order x, y, z.
    pub const ALL: [Self; 3] = [Self::AlongX, Self::AlongY, Self::AlongZ];
}

impl fmt::Display for Axis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let letter = match self {
            Self::AlongX => "x",
            Self::AlongY => "y",
            Self::AlongZ => "z",
        };
        f.write_str(letter)
    }
}

/// A boundary type that a combination can declare.
///
/// Each type is to get its own reference (ADR-0007, Rules for writing references). The generic
/// checks do not read the declared boundaries: the mapping from declared types to boundary
/// checks, an exhaustive `match` so that a new variant does not compile without its check, and
/// the periodic check come with `m0-reference-advection`
/// (`docs/exec-plans/active/m0-advection/plan.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    /// Periodic on [0, 1): the cell after the last is the first.
    Periodic,
}

/// The slope limiter of a PLM reconstruction (van Leer 1979; Sweby 1984).
///
/// σᵢ = L(Δ⁻, Δ⁺), with Δ⁻ = ūᵢ − ūᵢ₋₁ and Δ⁺ = ūᵢ₊₁ − ūᵢ. Each lies in Sweby's TVD region:
/// σ Δ⁻ ≥ 0, σ Δ⁺ ≥ 0 and |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Limiter {
    /// The argument of minmod(Δ⁻, Δ⁺) of smallest magnitude if both have the same sign, else 0.
    Minmod,
    /// 2 Δ⁻ Δ⁺ / (Δ⁻ + Δ⁺) where Δ⁻ Δ⁺ > 0, else 0.
    VanLeer,
    /// The monotonized central limiter minmod(2Δ⁻, 2Δ⁺, (Δ⁻ + Δ⁺)/2).
    MonotonizedCentral,
}

/// A strong-stability-preserving Runge–Kutta integrator (Shu and Osher 1988; Gottlieb and Shu
/// 1998), each with SSP coefficient 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SspRungeKutta {
    /// SSP-RK2, two stages: u⁽¹⁾ = u⁰ + Δt L(u⁰), u¹ = ½ u⁰ + ½ (u⁽¹⁾ + Δt L(u⁽¹⁾)).
    Two,
    /// SSP-RK3, three stages: u⁽¹⁾ = u⁰ + Δt L(u⁰), u⁽²⁾ = ¾ u⁰ + ¼ (u⁽¹⁾ + Δt L(u⁽¹⁾)),
    /// u¹ = ⅓ u⁰ + ⅔ (u⁽²⁾ + Δt L(u⁽²⁾)).
    Three,
}

impl SspRungeKutta {
    /// The number of stages, each a forward-Euler step of L in a convex combination.
    #[must_use]
    pub const fn stages(self) -> u8 {
        match self {
            Self::Two => 2,
            Self::Three => 3,
        }
    }
}

/// The equation system a combination solves, whose contract its scheme implements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum System {
    /// Linear advection ∂u/∂t + a ∂u/∂x = 0, through [`Scheme`].
    Advection,
    /// Inviscid Burgers' equation ∂u/∂t + ∂(½u²)/∂x = 0, through [`BurgersScheme`].
    Burgers,
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Advection => "advection",
            Self::Burgers => "Burgers",
        };
        f.write_str(name)
    }
}

/// The family of the scheme, from which the row's thresholds follow, with its system
/// (`crate::thresholds`).
///
/// They are the round-off margins of conservation, the maximum principle and the total
/// variation, the order shortfall δ and the error ceiling.
///
/// For linear advection the Riemann solver does not enter: LLF and HLLE are both the upwind
/// flux in exact arithmetic, and the margins count the roundings of either. For Burgers it
/// does, through each flux's own roundings, and the margins of each method count those of the
/// flux that rounds most of LLF, HLLE and the exact solver, so the method still picks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    /// Donor-cell reconstruction with forward Euler: upwind, one stage per step.
    DonorCellForwardEuler,
    /// PLM reconstruction with a limiter, advanced by an SSP Runge–Kutta integrator.
    Plm {
        /// The slope limiter.
        limiter: Limiter,
        /// The integrator.
        integrator: SspRungeKutta,
    },
}

impl Method {
    /// The stages per step: the evaluations of L, each followed by its update.
    #[must_use]
    pub const fn stages(self) -> u8 {
        let stages = match self {
            Self::DonorCellForwardEuler => 1,
            Self::Plm { integrator, .. } => integrator.stages(),
        };
        assert!(stages >= 1, "a method takes at least one stage per step");
        stages
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (reconstruction, integrator) = match self {
            Self::DonorCellForwardEuler => ("donor cell", "forward Euler"),
            Self::Plm { limiter, integrator } => (
                match limiter {
                    Limiter::Minmod => "PLM minmod",
                    Limiter::VanLeer => "PLM van Leer",
                    Limiter::MonotonizedCentral => "PLM MC",
                },
                match integrator {
                    SspRungeKutta::Two => "SSP-RK2",
                    SspRungeKutta::Three => "SSP-RK3",
                },
            ),
        };
        assert!(!integrator.is_empty(), "a method names its integrator");
        write!(f, "{reconstruction} with {integrator}")
    }
}

/// What a combination claims. The checks follow from the claims (ADR-0042, point 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Properties {
    /// The equation system, whose contract the scheme implements and whose checks the claims
    /// select.
    pub system: System,
    /// The formal order of accuracy p on smooth data, at least 1: the observed order on the
    /// finest pair must be at least p − δ (ADR-0007).
    pub formal_order: u8,
    /// Whether the scheme is monotone: each new average is a non-decreasing function of the
    /// old ones. A monotone scheme is TVD (Harten 1983), so it must claim [`Self::tvd`] too.
    /// For Burgers it also satisfies a discrete entropy inequality (Crandall and Majda 1980).
    pub monotone: bool,
    /// Whether the scheme is total-variation diminishing (ADR-0042, point 1): the total
    /// variation of the averages never grows, and no average leaves the range of the initial
    /// data (the maximum principle).
    pub tvd: bool,
    /// The scheme's family, which picks its thresholds.
    pub method: Method,
    /// The boundary types the combination supports. The boundary checks they select come with
    /// `m0-reference-advection`; the generic checks of `crate::checks` do not read them.
    pub boundaries: &'static [Boundary],
}

/// The initial cell averages of a run, `cells` values along the axis.
///
/// Only `reference` makes one, from a profile that it does not hand to the scheme.
#[derive(Clone, Debug, PartialEq)]
pub struct Initial {
    /// The average of cell i over [i Δx, (i + 1) Δx), Δx = 1/N, at position i. Finite.
    averages: Box<[f64]>,
}

impl Initial {
    /// Wraps the cell averages of a profile, asserting that each is finite.
    pub(crate) fn new(averages: Box<[f64]>) -> Self {
        assert!(!averages.is_empty(), "the initial data has at least one cell");
        for (position, average) in averages.iter().enumerate() {
            assert!(average.is_finite(), "the initial average {average} at {position} is finite");
        }
        Self { averages }
    }

    /// The initial data reflected about x = ½: cell i takes the average of cell N − 1 − i.
    pub(crate) fn mirrored(&self) -> Self {
        let reversed: Box<[f64]> = self.averages.iter().rev().copied().collect();
        Self::new(reversed)
    }

    /// The initial data reflected about x = ½ and negated, Burgers' mirror: cell i takes the
    /// average of cell N − 1 − i with its sign changed, a zero staying +0.
    pub(crate) fn mirrored_negated(&self) -> Self {
        let negated: Box<[f64]> = self.averages.iter().rev().map(|average| 0.0 - average).collect();
        assert_eq!(negated.len(), self.averages.len(), "the mirror keeps the cells");
        Self::new(negated)
    }

    /// The initial data moved along +x by `rotation` whole cells of the periodic grid, fewer
    /// than N: cell i takes the average of cell (i − `rotation`) mod N.
    pub(crate) fn rotated(&self, rotation: u32) -> Self {
        let cells = self.cells();
        let count = cells.value();
        assert!(rotation < count, "the rotation {rotation} must be below {count} cells");
        let split = cells.to_usize() - CellCount::new(rotation).to_usize();
        let averages = &self.averages;
        let moved: Box<[f64]> =
            averages.iter().skip(split).chain(averages.iter().take(split)).copied().collect();
        assert_eq!(moved.len(), averages.len(), "the rotation keeps the cells");
        Self::new(moved)
    }

    /// The largest magnitude max |ū| of the averages.
    pub(crate) fn largest(&self) -> f64 {
        let largest = largest_magnitude(&self.averages);
        assert!(largest.is_finite(), "the initial averages are finite");
        largest
    }

    /// The number of cells N along the axis.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        let cells = CellCount::from_usize(self.averages.len());
        assert!(cells.value() > 0, "the initial data has at least one cell");
        cells
    }

    /// The cell averages, cell i at position i.
    #[must_use]
    pub fn averages(&self) -> &[f64] {
        assert!(!self.averages.is_empty(), "the initial data has at least one cell");
        &self.averages
    }
}

/// One run that a check sets up: a periodic problem on [0, 1) along an axis.
#[derive(Clone, Copy, Debug)]
pub struct Problem<'initial> {
    /// The axis the problem varies along.
    axis: Axis,
    /// The advection speed a, either sign, not zero.
    speed: f64,
    /// The Courant number ν: the scheme's time step is ν Δx / |a|, but for a shortened last step.
    courant: f64,
    /// The initial cell averages, which also give the cell count N.
    initial: &'initial Initial,
}

/// A Courant number ν, passed to [`Problem::new`] as its own type, so that a caller cannot swap
/// it with the speed beside it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Courant(pub(crate) f64);

impl<'initial> Problem<'initial> {
    /// Sets up a run, asserting a non-zero finite speed and a Courant number in (0, 1].
    pub(crate) fn new(
        axis: Axis,
        speed: f64,
        Courant(courant): Courant,
        initial: &'initial Initial,
    ) -> Self {
        assert!(speed.is_finite(), "the speed {speed} is finite");
        assert!(speed.abs() > 0.0, "the speed is not zero");
        assert!(courant > 0.0, "the Courant number {courant} is positive");
        assert!(courant <= 1.0, "the Courant number {courant} is at most 1");
        Self { axis, speed, courant, initial }
    }

    /// The axis the problem varies along.
    #[must_use]
    pub fn axis(&self) -> Axis {
        self.axis
    }

    /// The advection speed a, either sign, not zero.
    #[must_use]
    pub fn speed(&self) -> f64 {
        assert!(self.speed.abs() > 0.0, "the speed is not zero");
        self.speed
    }

    /// The Courant number ν, in (0, 1]: the time step is ν Δx / |a|, but for a shortened last
    /// step.
    #[must_use]
    pub fn courant(&self) -> f64 {
        assert!(self.courant > 0.0, "the Courant number is positive");
        self.courant
    }

    /// The initial cell averages along the axis.
    #[must_use]
    pub fn initial(&self) -> &'initial Initial {
        self.initial
    }

    /// The number of cells N along the axis; Δx = 1/N.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        self.initial.cells()
    }
}

/// What the checks need from a scheme for a 1D conservation law.
///
/// The checks create a scheme per run with [`Scheme::new`], advance it, and read it back. They
/// never see its state between steps.
pub trait Scheme {
    /// Sets up the periodic run `problem`, at time 0 with no step taken.
    fn new(problem: &Problem<'_>) -> Self;

    /// Advances to exactly `time`, at least the current time, in steps of ν Δx / |a|, the last
    /// one shortened to end there (the plan's time step). The step count check holds a scheme
    /// to that count from both sides, so a step short enough to raise the count at one of the
    /// resolutions fails as one long enough to lower it does.
    fn advance_to(&mut self, time: f64);

    /// The current cell averages along the axis, `cells` values, cell i at position i.
    fn cell_averages(&self) -> &[f64];

    /// The number of cells along `axis` of the 3D data model that the scheme runs on: the
    /// problem's N along [`Problem::axis`] and 1 along the other two. The rotation check holds
    /// a scheme to this, so that one that ignores the axis and always runs along x fails it.
    ///
    /// The answer must come from the state the scheme runs on, such as its block's extents,
    /// never from the problem: a scheme that echoes [`Problem::axis`] passes whatever it runs
    /// along, which is the check's known limit.
    fn cells_along(&self, axis: Axis) -> CellCount;

    /// The number of time steps taken so far.
    fn steps(&self) -> u32;

    /// The largest signal speed the scheme used in its last step: its wave-speed bound, which
    /// must be at least the true largest wave speed |a|.
    fn wave_speed_max(&self) -> f64;
}

/// One run of Burgers' equation that a check sets up: a periodic problem on [0, 1) along an
/// axis, with no speed, since each state moves at its own.
#[derive(Clone, Copy, Debug)]
pub struct BurgersProblem<'initial> {
    /// The axis the problem varies along.
    axis: Axis,
    /// The Courant number ν: each step is ν Δx / max |ū| of the state it starts from, but for a
    /// shortened last step.
    courant: f64,
    /// The initial cell averages, which also give the cell count N. Not all zero.
    initial: &'initial Initial,
}

impl<'initial> BurgersProblem<'initial> {
    /// Sets up a run, asserting a Courant number in (0, 1] and initial data not at rest, whose
    /// time step ν Δx / max |ū| would be infinite.
    pub(crate) fn new(axis: Axis, Courant(courant): Courant, initial: &'initial Initial) -> Self {
        assert!(courant > 0.0, "the Courant number {courant} is positive");
        assert!(courant <= 1.0, "the Courant number {courant} is at most 1");
        assert!(initial.largest() > 0.0, "the initial data is not at rest");
        Self { axis, courant, initial }
    }

    /// The axis the problem varies along.
    #[must_use]
    pub fn axis(&self) -> Axis {
        self.axis
    }

    /// The Courant number ν, in (0, 1]: each step is ν Δx / max |ū| of the state it starts
    /// from, but for a shortened last step.
    #[must_use]
    pub fn courant(&self) -> f64 {
        assert!(self.courant > 0.0, "the Courant number is positive");
        self.courant
    }

    /// The initial cell averages along the axis.
    #[must_use]
    pub fn initial(&self) -> &'initial Initial {
        self.initial
    }

    /// The number of cells N along the axis; Δx = 1/N.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        self.initial.cells()
    }
}

/// What the checks need from a scheme for Burgers' equation, ∂u/∂t + ∂(½u²)/∂x = 0, in 1D.
///
/// The signal speed of a state is |u|, so the time step ν Δx / max |ū| changes from step to
/// step. The checks therefore drive the scheme one step at a time: they create it per run with
/// [`BurgersScheme::new`], call [`BurgersScheme::step_toward`] once per step, and read the
/// averages before each step and the wave-speed bound, the steps and the time after it.
pub trait BurgersScheme {
    /// Sets up the periodic run `problem`, at time 0 with no step taken.
    fn new(problem: &BurgersProblem<'_>) -> Self;

    /// Takes one step toward `time`, which is later than the current time: of length
    /// ν Δx / max |ū| of the current averages, or, if that reaches or passes `time`, the
    /// shortened step that ends exactly at `time`. The step rule holds every step to that length
    /// from both sides, up to round-off.
    fn step_toward(&mut self, time: f64);

    /// The current cell averages along the axis, `cells` values, cell i at position i.
    fn cell_averages(&self) -> &[f64];

    /// The number of cells along `axis` of the 3D data model that the scheme runs on, as
    /// [`Scheme::cells_along`] reports it: N along [`BurgersProblem::axis`], 1 along the others,
    /// from the state the scheme runs on.
    fn cells_along(&self, axis: Axis) -> CellCount;

    /// The number of steps taken so far: one more after each [`BurgersScheme::step_toward`].
    fn steps(&self) -> u32;

    /// The time reached: 0 before the first step, then the end of the last one.
    fn time(&self) -> f64;

    /// The largest signal speed the scheme used in its last step: its wave-speed bound, which
    /// must be at least max |ū| of the averages that step started from.
    fn wave_speed_max(&self) -> f64;
}

/// The largest magnitude max |ū| of `averages`, which are finite and not empty. A maximum is
/// exact, so a scheme that computes it from the same averages gets the same bits.
pub(crate) fn largest_magnitude(averages: &[f64]) -> f64 {
    assert!(!averages.is_empty(), "a maximum needs at least one average");
    let largest = averages.iter().fold(0.0, |largest: f64, average| {
        assert!(average.is_finite(), "the average {average} is finite");
        if average.abs() > largest { average.abs() } else { largest }
    });
    assert!(largest >= 0.0, "a magnitude is not negative");
    largest
}

#[cfg(test)]
mod tests {
    use super::{Axis, BurgersProblem, Courant, Initial, Problem};

    // Goal: the mirror reverses the cells and a problem reports what it was set up with, so the
    // checks hand a scheme the run they mean. Method: a three-cell profile, mirrored and wrapped
    // in a problem, compared bitwise; the values are exact sentinels.
    #[test]
    fn a_problem_reports_its_set_up() {
        let initial = Initial::new(Box::new([1.0, 2.0, 4.0]));
        let mirrored = initial.mirrored();
        assert_eq!(mirrored.averages(), [4.0, 2.0, 1.0], "the mirror reverses the cells");
        let problem = Problem::new(Axis::AlongY, -1.0, Courant(0.5), &initial);
        assert_eq!(problem.axis(), Axis::AlongY, "the axis is kept");
        assert_eq!(problem.speed().to_bits(), (-1.0_f64).to_bits(), "the speed is kept");
        assert_eq!(problem.courant().to_bits(), 0.5_f64.to_bits(), "the Courant number is kept");
        assert_eq!(problem.cells().value(), 3, "the cell count comes from the initial data");
    }

    // Goal: initial data with a NaN is refused, so no check starts from a non-finite state.
    // Method: wrap a NaN average; the constructor's assertion must fire.
    #[test]
    #[should_panic(expected = "is finite")]
    fn initial_averages_with_nan_are_refused() {
        let _: Initial = Initial::new(Box::new([0.0, f64::NAN]));
    }

    // Goal: a zero speed is refused, since Δt = ν Δx / |a| would divide by it. Method: set up a
    // problem with a = 0; the constructor's assertion must fire.
    #[test]
    #[should_panic(expected = "the speed is not zero")]
    fn a_zero_speed_is_refused() {
        let initial = Initial::new(Box::new([0.0, 1.0]));
        let _: Problem<'_> = Problem::new(Axis::AlongX, 0.0, Courant(0.5), &initial);
    }

    // Goal: each axis prints as its letter, which a reference's messages name it by.
    #[test]
    fn axes_print_as_their_letters() {
        let names = Axis::ALL.map(|axis| axis.to_string());
        assert_eq!(names, ["x", "y", "z"], "the axes' names");
    }

    // Goal: Burgers' mirror reverses and negates the cells, a zero staying +0, and a Burgers
    // problem reports what it was set up with, so the checks hand a scheme the run they mean
    // (the plan's Numerics: −u(1 − x, t) solves Burgers' equation if u does). Method: a
    // four-cell profile with a zero, mirrored and compared bitwise; exact sentinels.
    #[test]
    fn a_burgers_problem_reports_its_set_up_and_mirrors_with_negation() {
        let initial = Initial::new(Box::new([1.0, 0.0, -2.0, 4.0]));
        let mirrored = initial.mirrored_negated();
        let bits: Vec<u64> = mirrored.averages().iter().map(|average| average.to_bits()).collect();
        let expected = [-4.0_f64, 2.0, 0.0, -1.0].map(f64::to_bits);
        assert_eq!(bits, expected, "the mirror reverses and negates, and keeps +0");
        assert_eq!(initial.largest().to_bits(), 4.0_f64.to_bits(), "max |ū| is 4");
        let problem = BurgersProblem::new(Axis::AlongZ, Courant(0.5), &initial);
        assert_eq!(problem.axis(), Axis::AlongZ, "the axis is kept");
        assert_eq!(problem.courant().to_bits(), 0.5_f64.to_bits(), "the Courant number is kept");
        assert_eq!(problem.cells().value(), 4, "the cell count comes from the initial data");
    }

    // Goal: a Burgers problem at rest is refused, since its time step ν Δx / max |ū| would be
    // infinite (the plan's Numerics, Time step). Method: set one up from zeros; the
    // constructor's assertion must fire.
    #[test]
    #[should_panic(expected = "the initial data is not at rest")]
    fn a_burgers_problem_at_rest_is_refused() {
        let initial = Initial::new(Box::new([0.0, 0.0, 0.0]));
        let _: BurgersProblem<'_> = BurgersProblem::new(Axis::AlongX, Courant(0.5), &initial);
    }
}
