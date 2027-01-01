//! The contracts a scheme implements, one per equation system, and the properties it declares
//! (ADR-0042, point 1).
//!
//! A scheme for linear advection implements [`Scheme`]. The checks set up each run as a
//! [`Problem`] and read back the cell averages, the cells along each axis, the step count and
//! the wave-speed bound. A scheme for Burgers' equation implements [`BurgersScheme`], set up
//! from a [`BurgersProblem`]: its speed is its state's, so its time step changes from step to
//! step, and the checks drive it one step at a time and read it between steps. A scheme for the
//! Euler equations implements [`EulerScheme`], set up from an [`EulerProblem`] and driven the same
//! way, and one for the shallow water equations over a bed [`ShallowWaterScheme`], set up from a
//! [`ShallowWaterProblem`]. What a combination claims is its [`Properties`], which the table of
//! combinations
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

/// A boundary type that a combination can declare, once a check of it exists for its system.
///
/// Until then `crate::checks::boundary_checks` refuses it, as it does [`Boundary::Outflow`] for
/// the scalar laws. Each type gets its own reference (ADR-0007, Rules for writing references): the
/// declared types and the system select the boundary checks through an exhaustive `match`
/// (`crate::checks::boundary_checks`). For Euler's and shallow water's outflow it selects none,
/// since that check compares with the exact Riemann solution and is one of
/// `crate::euler::exact_checks` or `crate::shallow_water::exact_checks`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    /// Periodic on [0, 1): the cell after the last is the first.
    Periodic,
    /// Outflow at both ends of [0, 1], by zero gradient: every ghost cell of a face copies the
    /// interior cell next to it, in every variable (FVM §7.2).
    Outflow,
}

impl Boundary {
    /// Fills the `ghosts` ghost cells at each end of `row`, one variable's cells along the axis
    /// with its ghost cells, from the interior cells between them.
    ///
    /// An outflow face's copy the interior cell next to it. A periodic one's are the interior
    /// cells next to the other face, in order.
    pub fn fill_ghosts(self, row: &mut [f64], ghosts: CellCount) {
        assert!(ghosts.value() > 0, "a face has at least one ghost cell");
        let wide = row.len() >= 3 * ghosts.to_usize();
        assert!(wide, "the interior is at least as wide as the ghosts of one face");
        let cells = row.len() - 2 * ghosts.to_usize();
        let (low, rest) = row.split_at_mut(ghosts.to_usize());
        let (interior, high) = rest.split_at_mut(cells);
        match self {
            Self::Periodic => {
                low.copy_from_slice(interior.split_at(cells - ghosts.to_usize()).1);
                high.copy_from_slice(interior.split_at(ghosts.to_usize()).0);
            }
            Self::Outflow => {
                let (Some(first), Some(last)) = (interior.first(), interior.last()) else {
                    unreachable!("the interior has at least one cell")
                };
                low.fill(*first);
                high.fill(*last);
            }
        }
    }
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
    /// The Euler equations of gas dynamics with the γ-law, through [`EulerScheme`].
    Euler,
    /// The shallow water equations over a bed of variable height, through [`ShallowWaterScheme`].
    ShallowWater,
}

impl System {
    /// The number of conserved variables.
    #[must_use]
    pub const fn variables(self) -> u32 {
        match self {
            Self::Advection | Self::Burgers => 1,
            Self::Euler => 5,
            Self::ShallowWater => 4,
        }
    }
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Advection => "advection",
            Self::Burgers => "Burgers",
            Self::Euler => "Euler",
            Self::ShallowWater => "Shallow",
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
/// flux that rounds most of LLF, HLLE and the exact solver, so the method still picks them. For
/// Euler only conservation has a margin, which bounds the largest flux of LLF, HLLE and HLLC. For
/// shallow water conservation has one, which bounds the largest flux of LLF, HLLE and HLLC, and so
/// has the lake at rest.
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
    /// data (the maximum principle). A property of scalar laws, like [`Self::monotone`]:
    /// `crate::checks::select` refuses both for a system of several variables.
    pub tvd: bool,
    /// Whether the scheme keeps a lake at rest, u = 0 and h + b uniform over any submerged bed,
    /// up to round-off (ADR-0042, point 1). A property of shallow water, the one system with a
    /// bed: `crate::checks::select` refuses it for every other.
    pub well_balanced: bool,
    /// The scheme's family, which picks its thresholds.
    pub method: Method,
    /// The boundary types the combination supports. They select the boundary checks
    /// (`crate::checks::boundary_checks`); the generic checks do not read them.
    pub boundaries: &'static [Boundary],
}

/// The start of a run of any system, as the checks that are written once read it.
pub trait InitialAverages {
    /// The number of cells N along the axis.
    fn cells(&self) -> CellCount;

    /// Every initial average: the N cells of each conserved variable, one variable after another
    /// in the system's order.
    fn values(&self) -> &[f64];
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

impl InitialAverages for Initial {
    fn cells(&self) -> CellCount {
        Self::cells(self)
    }

    fn values(&self) -> &[f64] {
        self.averages()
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

/// A conserved variable of the Euler equations, in the global frame: the momentum's components
/// are those along x, y and z, whatever the axis of the problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EulerVariable {
    /// The density ρ.
    Density,
    /// The momentum density along x.
    MomentumX,
    /// The momentum density along y.
    MomentumY,
    /// The momentum density along z.
    MomentumZ,
    /// The total energy density E = p/(γ − 1) + ½ρ|v|².
    Energy,
}

impl EulerVariable {
    /// The five variables, in the system's order.
    pub const ALL: [Self; 5] =
        [Self::Density, Self::MomentumX, Self::MomentumY, Self::MomentumZ, Self::Energy];

    /// The five variables in the face frame of `axis`: the density, the momentum normal to the
    /// faces, the two transverse ones in cyclic order (for y: z, then x), and the energy.
    ///
    /// It is the frame of ADR-0037, point 3, and what the rotation check rotates by.
    #[must_use]
    pub const fn in_frame(axis: Axis) -> [Self; 5] {
        let [normal, second, third] = match axis {
            Axis::AlongX => [Self::MomentumX, Self::MomentumY, Self::MomentumZ],
            Axis::AlongY => [Self::MomentumY, Self::MomentumZ, Self::MomentumX],
            Axis::AlongZ => [Self::MomentumZ, Self::MomentumX, Self::MomentumY],
        };
        [Self::Density, normal, second, third, Self::Energy]
    }
}

impl fmt::Display for EulerVariable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Density => "density",
            Self::MomentumX => "x momentum",
            Self::MomentumY => "y momentum",
            Self::MomentumZ => "z momentum",
            Self::Energy => "energy",
        };
        f.write_str(name)
    }
}

/// The pressure p = (γ − 1)(E − ½|m|²/ρ) of the γ-law, from a cell's conserved averages `cell`:
/// ρ, the three components of the momentum m in any order, and E. Not positive for a state that
/// is not admissible.
pub(crate) fn pressure(gamma: f64, cell: [f64; 5]) -> f64 {
    let [density, first, second, third, energy] = cell;
    assert!(gamma > 1.0, "the γ-law has γ = {gamma} above 1");
    assert!(density > 0.0, "a pressure is taken at a positive density, not {density}");
    let kinetic = 0.5 * (first * first + second * second + third * third) / density;
    (gamma - 1.0) * (energy - kinetic)
}

/// The start of a run of the Euler equations: the initial cell averages of the five conserved
/// variables, with the gas and the boundaries they are for.
///
/// Every average is finite, and every cell admissible: ρ > 0 and p > 0. Only `reference` makes
/// one.
#[derive(Clone, Debug, PartialEq)]
pub struct EulerInitial {
    /// The ratio of specific heats γ, in (1, 5/3].
    gamma: f64,
    /// The boundary at both ends of the axis.
    boundary: Boundary,
    /// The averages of the five variables, N each, in the order of [`EulerVariable::ALL`].
    averages: Box<[f64]>,
}

impl EulerInitial {
    /// Wraps the cell averages `rows` of the five variables in the order of
    /// [`EulerVariable::ALL`], asserting that γ lies in (1, 5/3], where the plan's bounds on the
    /// fan are proven (Guermond and Popov 2016), and that every cell is finite and admissible.
    pub(crate) fn new(gamma: f64, boundary: Boundary, rows: [Box<[f64]>; 5]) -> Self {
        assert!(gamma > 1.0, "the γ-law has γ = {gamma} above 1");
        assert!(gamma <= 5.0 / 3.0, "the fan bounds hold for γ up to 5/3, not {gamma}");
        let [density, first, second, third, energy] = &rows;
        let cells = density.len();
        assert!(cells > 0, "the initial data has at least one cell");
        assert!(rows.iter().all(|row| row.len() == cells), "every variable has the same cells");
        assert!(rows.iter().flatten().all(|average| average.is_finite()), "the data is finite");
        let momenta = first.iter().zip(second).zip(third);
        for ((mass, ((along, across), upward)), total) in density.iter().zip(momenta).zip(energy) {
            assert!(*mass > 0.0, "the initial density {mass} is positive");
            let start = pressure(gamma, [*mass, *along, *across, *upward, *total]);
            assert!(start > 0.0, "the initial pressure {start} is positive");
        }
        Self { gamma, boundary, averages: rows.into_iter().flatten().collect() }
    }

    /// The ratio of specific heats γ, in (1, 5/3].
    #[must_use]
    pub fn gamma(&self) -> f64 {
        assert!(self.gamma > 1.0, "γ is above 1");
        self.gamma
    }

    /// The boundary at both ends of the axis.
    #[must_use]
    pub fn boundary(&self) -> Boundary {
        self.boundary
    }

    /// The number of cells N along the axis.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        let variables = CellCount::new(System::Euler.variables()).to_usize();
        assert!(self.averages.len().is_multiple_of(variables), "each variable has N averages");
        let cells = CellCount::from_usize(self.averages.len().div_euclid(variables));
        assert!(cells.value() > 0, "the initial data has at least one cell");
        cells
    }

    /// The cell averages of `variable`, cell i at position i.
    #[must_use]
    pub fn averages(&self, variable: EulerVariable) -> &[f64] {
        let row = euler_row(&self.averages, variable);
        assert_eq!(CellCount::from_usize(row.len()), self.cells(), "one average per cell");
        row
    }

    /// The same gas and boundaries with each variable's cells taken from `row`.
    fn with_rows<R>(&self, row: R) -> Self
    where
        R: Fn(EulerVariable) -> Box<[f64]>,
    {
        let moved = Self::new(self.gamma, self.boundary, EulerVariable::ALL.map(row));
        assert_eq!(moved.cells(), self.cells(), "the cells are kept");
        moved
    }

    /// Data along x reflected about x = ½, with the x momentum negated: cell i takes the averages
    /// of cell N − 1 − i, a zero x momentum staying +0. (ρ, −u, v, w, p)(1 − x, t) solves the
    /// Euler equations if (ρ, u, v, w, p)(x, t) does.
    pub(crate) fn mirrored(&self) -> Self {
        let mirrored = self.with_rows(|variable| {
            let reversed = self.averages(variable).iter().rev();
            if variable == EulerVariable::MomentumX {
                reversed.map(|average| 0.0 - average).collect()
            } else {
                reversed.copied().collect()
            }
        });
        // #[gamma::skip(collection.reverse_array, reason = "the two assertions swap")]
        let ends = [self, &mirrored].map(|averages| {
            let density = averages.averages(EulerVariable::Density);
            (density.first().copied(), density.last().copied())
        });
        let [(first, last), (mirrored_first, mirrored_last)] = ends;
        assert_eq!(first, mirrored_last, "the first cell becomes the last");
        assert_eq!(last, mirrored_first, "the last cell becomes the first");
        mirrored
    }

    /// Data along x turned to lie along `axis`, by the cyclic permutation of the axes that takes x
    /// to it: the momentum along x becomes the one along `axis`, and the transverse ones follow.
    pub(crate) fn turned(&self, axis: Axis) -> Self {
        let turned = self.with_rows(|variable| {
            let mut frame = EulerVariable::in_frame(axis).into_iter().zip(EulerVariable::ALL);
            let source = frame.find(|(target, _)| *target == variable);
            let Some((_, along_x)) = source else {
                unreachable!("a face frame holds every variable")
            };
            self.averages(along_x).into()
        });
        let [_, normal, ..] = EulerVariable::in_frame(axis);
        let along_x = self.averages(EulerVariable::MomentumX);
        assert_eq!(turned.averages(normal), along_x, "the x momentum becomes the normal one");
        turned
    }

    /// The data moved along the axis by `rotation` whole cells of the periodic grid, fewer than
    /// N, as [`Initial::rotated`] moves each variable.
    pub(crate) fn rotated(&self, rotation: u32) -> Self {
        assert_eq!(self.boundary, Boundary::Periodic, "only periodic data moves round the grid");
        assert!(rotation < self.cells().value(), "a rotation is by fewer than N cells");
        self.with_rows(|variable| {
            Initial::new(self.averages(variable).into()).rotated(rotation).averages
        })
    }
}

impl InitialAverages for EulerInitial {
    fn cells(&self) -> CellCount {
        Self::cells(self)
    }

    fn values(&self) -> &[f64] {
        &self.averages
    }
}

/// The cells of `variable` in `averages`, the averages of the five variables one after another in
/// the order of [`EulerVariable::ALL`].
pub(crate) fn euler_row(averages: &[f64], variable: EulerVariable) -> &[f64] {
    row_among(averages, &EulerVariable::ALL, variable)
}

/// The cells of `variable` in `averages`, the averages of `variables` one after another.
pub(crate) fn row_among<'run, V: Copy + PartialEq>(
    averages: &'run [f64],
    variables: &[V],
    variable: V,
) -> &'run [f64] {
    assert!(averages.len() >= variables.len(), "every variable has at least one cell");
    assert!(averages.len().is_multiple_of(variables.len()), "every variable has the same cells");
    let rows = averages.chunks_exact(averages.len().div_euclid(variables.len()));
    let found = rows.zip(variables).find(|(_, named)| **named == variable);
    let Some((row, _)) = found else { unreachable!("every variable has a row") };
    row
}

/// One run of the Euler equations that a check sets up: a problem on [0, 1] along an axis, with
/// the gas and the boundaries of its initial data.
#[derive(Clone, Copy, Debug)]
pub struct EulerProblem<'initial> {
    /// The axis the problem varies along.
    axis: Axis,
    /// The Courant number ν: each step is ν Δx / max(|ū| + c) of the state it starts from, but
    /// for a shortened last step.
    courant: f64,
    /// The initial cell averages in the global frame, which also give the cell count N, with γ and
    /// the boundary.
    initial: &'initial EulerInitial,
}

impl<'initial> EulerProblem<'initial> {
    /// Sets up a run, asserting a Courant number in (0, 1].
    pub(crate) fn new(
        axis: Axis,
        Courant(courant): Courant,
        initial: &'initial EulerInitial,
    ) -> Self {
        assert!(courant > 0.0, "the Courant number {courant} is positive");
        assert!(courant <= 1.0, "the Courant number {courant} is at most 1");
        Self { axis, courant, initial }
    }

    /// The axis the problem varies along.
    #[must_use]
    pub fn axis(&self) -> Axis {
        self.axis
    }

    /// The Courant number ν, in (0, 1]: each step is ν Δx / max(|ū| + c) of the state it starts
    /// from, with ū the velocity along the axis, but for a shortened last step.
    #[must_use]
    pub fn courant(&self) -> f64 {
        assert!(self.courant > 0.0, "the Courant number is positive");
        self.courant
    }

    /// The ratio of specific heats γ, in (1, 5/3].
    #[must_use]
    pub fn gamma(&self) -> f64 {
        self.initial.gamma()
    }

    /// The boundary at both ends of the axis.
    #[must_use]
    pub fn boundary(&self) -> Boundary {
        self.initial.boundary()
    }

    /// The initial cell averages along the axis, in the global frame.
    #[must_use]
    pub fn initial(&self) -> &'initial EulerInitial {
        self.initial
    }

    /// The number of cells N along the axis; Δx = 1/N.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        self.initial.cells()
    }
}

/// What the checks need from a scheme for the Euler equations of gas dynamics in 1D.
///
/// With the γ-law, U = (ρ, ρv, E) and p = (γ − 1)(E − ½ρ|v|²); the signal speed of a state is
/// |u| + c, with u the velocity along the problem's axis and c = √(γp/ρ), so the time step
/// ν Δx / max(|ū| + c) changes from step to step. The checks drive the scheme one step at a time,
/// as they do a [`BurgersScheme`], and read the averages, the wave-speed bound, the steps and the
/// time after it. They judge each step by the averages read after the one before it, and the first
/// by the initial averages of the problem.
pub trait EulerScheme {
    /// Sets up the run `problem`, at time 0 with no step taken.
    fn new(problem: &EulerProblem<'_>) -> Self;

    /// Takes one step toward `time`, which is later than the current time: of length
    /// ν Δx / max(|ū| + c) of the current averages, or, if that reaches or passes `time`, the
    /// shortened step that ends exactly at `time`. The step rule holds every step to that length
    /// from both sides, up to round-off.
    fn step_toward(&mut self, time: f64);

    /// The current cell averages of `variable`, in the global frame: `cells` values, cell i at
    /// position i along the problem's axis.
    fn cell_averages(&self, variable: EulerVariable) -> &[f64];

    /// The number of cells along `axis` of the 3D data model that the scheme runs on, as
    /// [`Scheme::cells_along`] reports it: N along [`EulerProblem::axis`], 1 along the others,
    /// from the state the scheme runs on.
    fn cells_along(&self, axis: Axis) -> CellCount;

    /// The number of steps taken so far: one more after each [`EulerScheme::step_toward`].
    fn steps(&self) -> u32;

    /// The time reached: 0 before the first step, then the end of the last one.
    fn time(&self) -> f64;

    /// The largest signal speed the scheme used in its last step: its wave-speed bound, which
    /// must be at least max(|ū| + c) of the averages that step started from, up to round-off.
    fn wave_speed_max(&self) -> f64;
}

/// A variable of the shallow water equations' state, in the global frame: the momentum's
/// components are those along x and y, whatever the axis of the problem. z is the vertical.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShallowWaterVariable {
    /// The depth h of the water.
    Depth,
    /// The momentum hu along x, per unit of density.
    MomentumX,
    /// The momentum hv along y, per unit of density.
    MomentumY,
    /// The height b of the bed, constant in time.
    Bed,
}

impl ShallowWaterVariable {
    /// The four variables, in the system's order.
    pub const ALL: [Self; 4] = [Self::Depth, Self::MomentumX, Self::MomentumY, Self::Bed];

    /// The four variables in the face frame of `axis`: the depth, the momentum normal to the
    /// faces, the transverse one, and the bed.
    ///
    /// It is the cyclic frame of ADR-0037, point 3, without the component along z, which shallow
    /// water does not have.
    ///
    /// # Panics
    ///
    /// If `axis` is z, the vertical.
    #[must_use]
    pub const fn in_frame(axis: Axis) -> [Self; 4] {
        let [normal, transverse] = match axis {
            Axis::AlongX => [Self::MomentumX, Self::MomentumY],
            Axis::AlongY => [Self::MomentumY, Self::MomentumX],
            Axis::AlongZ => {
                panic!("z is the vertical of shallow water, so no face is normal to it")
            }
        };
        [Self::Depth, normal, transverse, Self::Bed]
    }
}

impl fmt::Display for ShallowWaterVariable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Depth => "depth",
            Self::MomentumX => "x momentum",
            Self::MomentumY => "y momentum",
            Self::Bed => "bed",
        };
        f.write_str(name)
    }
}

/// The start of a run of the shallow water equations: the initial cell averages of the depth, the
/// two momenta and the bed, with the gravity and the boundaries they are for.
///
/// Every average is finite and every depth positive. The bed may have any height, also at an
/// outflow boundary. Only `reference` makes one.
#[derive(Clone, Debug, PartialEq)]
pub struct ShallowWaterInitial {
    /// The gravitational acceleration g, positive.
    gravity: f64,
    /// The boundary at both ends of the axis.
    boundary: Boundary,
    /// The averages of the four variables, N each, in the order of [`ShallowWaterVariable::ALL`].
    averages: Box<[f64]>,
}

impl ShallowWaterInitial {
    /// Wraps the cell averages `rows` of the four variables in the order of
    /// [`ShallowWaterVariable::ALL`], asserting a positive finite `gravity` and that every cell is
    /// finite, with a positive depth.
    pub(crate) fn new(gravity: f64, boundary: Boundary, rows: [Box<[f64]>; 4]) -> Self {
        assert!(gravity > 0.0, "the gravity {gravity} is positive");
        assert!(gravity.is_finite(), "the gravity {gravity} is finite");
        let [depth, ..] = &rows;
        let cells = depth.len();
        assert!(cells > 0, "the initial data has at least one cell");
        assert!(rows.iter().all(|row| row.len() == cells), "every variable has the same cells");
        assert!(rows.iter().flatten().all(|average| average.is_finite()), "the data is finite");
        for height in depth {
            assert!(*height > 0.0, "the initial depth {height} is positive");
        }
        Self { gravity, boundary, averages: rows.into_iter().flatten().collect() }
    }

    /// The gravitational acceleration g, positive.
    #[must_use]
    pub fn gravity(&self) -> f64 {
        assert!(self.gravity > 0.0, "g is positive");
        assert!(self.gravity.is_finite(), "g is finite");
        self.gravity
    }

    /// The boundary at both ends of the axis.
    #[must_use]
    pub fn boundary(&self) -> Boundary {
        self.boundary
    }

    /// The number of cells N along the axis.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        let depth = self.averages(ShallowWaterVariable::Depth);
        let cells = CellCount::from_usize(depth.len());
        assert!(cells.value() > 0, "the initial data has at least one cell");
        cells
    }

    /// The cell averages of `variable`, cell i at position i.
    #[must_use]
    pub fn averages(&self, variable: ShallowWaterVariable) -> &[f64] {
        shallow_water_row(&self.averages, variable)
    }

    /// Whether the bed has the same height in every cell, so that it exerts no force along the
    /// axis.
    pub(crate) fn is_flat(&self) -> bool {
        let bed = self.averages(ShallowWaterVariable::Bed);
        // #[gamma::skip(iter.first_to_last, reason = "a row that all equals one end equals both")]
        let first = bed.first().expect("the bed has at least one cell");
        assert!(first.is_finite(), "the bed's height {first} is finite");
        assert_eq!(CellCount::from_usize(bed.len()), self.cells(), "one height per cell");
        bed.iter().all(|height| (height - first).abs() <= 0.0)
    }

    /// The same gravity and boundaries with each variable's cells taken from `row`.
    fn with_rows<R>(&self, row: R) -> Self
    where
        R: Fn(ShallowWaterVariable) -> Box<[f64]>,
    {
        let moved = Self::new(self.gravity, self.boundary, ShallowWaterVariable::ALL.map(row));
        assert_eq!(moved.cells(), self.cells(), "the cells are kept");
        moved
    }

    /// Data along x reflected about x = ½, the bed too, with the x momentum negated: cell i takes
    /// the averages of cell N − 1 − i, a zero x momentum staying +0. (h, −u, v, b)(1 − x, t)
    /// solves the shallow water equations if (h, u, v, b)(x, t) does.
    pub(crate) fn mirrored(&self) -> Self {
        let mirrored = self.with_rows(|variable| {
            let row = Initial::new(self.averages(variable).into());
            if variable == ShallowWaterVariable::MomentumX {
                row.mirrored_negated().averages
            } else {
                row.mirrored().averages
            }
        });
        // #[gamma::skip(collection.reverse_array, reason = "the two assertions swap")]
        let ends = [self, &mirrored].map(|averages| {
            let bed = averages.averages(ShallowWaterVariable::Bed);
            (bed.first().copied(), bed.last().copied())
        });
        let [(first, last), (mirrored_first, mirrored_last)] = ends;
        assert_eq!(first, mirrored_last, "the bed's first cell becomes the last");
        assert_eq!(last, mirrored_first, "the bed's last cell becomes the first");
        mirrored
    }

    /// Data along x turned to lie along `axis`, x or y: the momentum along x becomes the one
    /// along `axis`, and the transverse one follows.
    pub(crate) fn turned(&self, axis: Axis) -> Self {
        let frame = ShallowWaterVariable::in_frame(axis);
        let turned = self.with_rows(|variable| {
            let mut pairs = frame.into_iter().zip(ShallowWaterVariable::ALL);
            let Some((_, along_x)) = pairs.find(|(target, _)| *target == variable) else {
                unreachable!("a face frame holds every variable")
            };
            self.averages(along_x).into()
        });
        let [_, normal, ..] = frame;
        let along_x = self.averages(ShallowWaterVariable::MomentumX);
        assert_eq!(turned.averages(normal), along_x, "the x momentum becomes the normal one");
        turned
    }

    /// The data moved along the axis by `rotation` whole cells of the periodic grid, fewer than
    /// N, as [`Initial::rotated`] moves each variable.
    pub(crate) fn rotated(&self, rotation: u32) -> Self {
        assert_eq!(self.boundary, Boundary::Periodic, "only periodic data moves round the grid");
        assert!(rotation < self.cells().value(), "a rotation is by fewer than N cells");
        self.with_rows(|variable| {
            Initial::new(self.averages(variable).into()).rotated(rotation).averages
        })
    }
}

impl InitialAverages for ShallowWaterInitial {
    fn cells(&self) -> CellCount {
        Self::cells(self)
    }

    fn values(&self) -> &[f64] {
        &self.averages
    }
}

/// The cells of `variable` in `averages`, the averages of the four variables one after another in
/// the order of [`ShallowWaterVariable::ALL`].
pub(crate) fn shallow_water_row(averages: &[f64], variable: ShallowWaterVariable) -> &[f64] {
    row_among(averages, &ShallowWaterVariable::ALL, variable)
}

/// One run of the shallow water equations that a check sets up: a problem on [0, 1] along x or y,
/// with the gravity and the boundaries of its initial data.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterProblem<'initial> {
    /// The axis the problem varies along, x or y.
    axis: Axis,
    /// The Courant number ν: each step is ν Δx / max(|ū| + c) of the state it starts from, but
    /// for a shortened last step.
    courant: f64,
    /// The initial cell averages in the global frame, which also give the cell count N, with g and
    /// the boundary.
    initial: &'initial ShallowWaterInitial,
}

impl<'initial> ShallowWaterProblem<'initial> {
    /// Sets up a run, asserting a horizontal axis and a Courant number in (0, 1].
    pub(crate) fn new(
        axis: Axis,
        Courant(courant): Courant,
        initial: &'initial ShallowWaterInitial,
    ) -> Self {
        assert_ne!(axis, Axis::AlongZ, "z is the vertical, so shallow water runs along x or y");
        assert!(courant > 0.0, "the Courant number {courant} is positive");
        assert!(courant <= 1.0, "the Courant number {courant} is at most 1");
        Self { axis, courant, initial }
    }

    /// The axis the problem varies along, x or y.
    #[must_use]
    pub fn axis(&self) -> Axis {
        assert_ne!(self.axis, Axis::AlongZ, "z is the vertical");
        self.axis
    }

    /// The Courant number ν, in (0, 1]: each step is ν Δx / max(|ū| + c) of the state it starts
    /// from, with ū the velocity along the axis, but for a shortened last step.
    #[must_use]
    pub fn courant(&self) -> f64 {
        assert!(self.courant > 0.0, "the Courant number is positive");
        self.courant
    }

    /// The gravitational acceleration g, positive.
    #[must_use]
    pub fn gravity(&self) -> f64 {
        self.initial.gravity()
    }

    /// The boundary at both ends of the axis.
    #[must_use]
    pub fn boundary(&self) -> Boundary {
        self.initial.boundary()
    }

    /// The initial cell averages along the axis, in the global frame.
    #[must_use]
    pub fn initial(&self) -> &'initial ShallowWaterInitial {
        self.initial
    }

    /// The number of cells N along the axis; Δx = 1/N.
    #[must_use]
    pub fn cells(&self) -> CellCount {
        self.initial.cells()
    }
}

/// What the checks need from a scheme for the shallow water equations in 1D, over a bed b(x).
///
/// Along the axis, with u the velocity along it and v the transverse one, U = (h, hu, hv, b) obeys
/// ∂U/∂t + ∂F(U)/∂x = S with F = (hu, hu² + ½gh², huv, 0) and S = (0, −g h ∂b/∂x, 0, 0). The
/// signal speed of a state is |u| + c with c = √(gh), so the time step ν Δx / max(|ū| + c) changes
/// from step to step. The checks drive the scheme one step at a time, as they do an
/// [`EulerScheme`], and judge each step by the averages read after the one before it, and the
/// first by the initial averages of the problem.
pub trait ShallowWaterScheme {
    /// Sets up the run `problem`, at time 0 with no step taken.
    fn new(problem: &ShallowWaterProblem<'_>) -> Self;

    /// Takes one step toward `time`, which is later than the current time: of length
    /// ν Δx / max(|ū| + c) of the current averages, or, if that reaches or passes `time`, the
    /// shortened step that ends exactly at `time`. The step rule holds every step to that length
    /// from both sides, up to round-off.
    fn step_toward(&mut self, time: f64);

    /// The current cell averages of `variable`, in the global frame: `cells` values, cell i at
    /// position i along the problem's axis.
    fn cell_averages(&self, variable: ShallowWaterVariable) -> &[f64];

    /// The number of cells along `axis` of the 3D data model that the scheme runs on, as
    /// [`Scheme::cells_along`] reports it: N along [`ShallowWaterProblem::axis`], 1 along the
    /// others, z among them, from the state the scheme runs on.
    fn cells_along(&self, axis: Axis) -> CellCount;

    /// The number of steps taken so far: one more after each [`ShallowWaterScheme::step_toward`].
    fn steps(&self) -> u32;

    /// The time reached: 0 before the first step, then the end of the last one.
    fn time(&self) -> f64;

    /// The largest signal speed the scheme used in its last step: its wave-speed bound, which
    /// must be at least max(|ū| + c) of the averages that step started from, up to round-off.
    /// Before the first step it is finite, such as 0, since the checks also read it of a run that
    /// has taken none.
    fn wave_speed_max(&self) -> f64;
}

/// The largest magnitude max |ū| of `averages`, which are finite and not empty. A maximum is
/// exact, so a scheme that computes it from the same averages gets the same bits.
pub(crate) fn largest_magnitude(averages: &[f64]) -> f64 {
    assert!(!averages.is_empty(), "a maximum needs at least one average");
    let largest = averages.iter().fold(0.0, |largest: f64, average| {
        assert!(average.is_finite(), "the average {average} is finite");
        // #[gamma::skip(relational.gt_to_ge, reason = "a tie is between equal magnitudes")]
        if average.abs() > largest { average.abs() } else { largest }
    });
    assert!(largest >= 0.0, "a magnitude is not negative");
    largest
}

#[cfg(test)]
mod tests {
    use base::index::CellCount;

    use super::{
        Axis, Boundary, BurgersProblem, Courant, EulerInitial, EulerProblem, EulerVariable,
        Initial, Limiter, Method, Problem, ShallowWaterInitial, ShallowWaterProblem,
        ShallowWaterVariable, SspRungeKutta, System, largest_magnitude, pressure,
    };

    /// The five variables of three cells, each average another value: ρ, the momenta along x, y
    /// and z, and E, all exact, with p > 0 in each cell.
    fn euler_rows() -> [Box<[f64]>; 5] {
        [
            Box::new([1.0, 2.0, 4.0]),
            Box::new([0.5, 0.0, -1.0]),
            Box::new([0.25, 0.75, 1.25]),
            Box::new([-0.125, 0.375, 1.5]),
            Box::new([8.0, 16.0, 32.0]),
        ]
    }

    /// The bits of `averages`, for bitwise comparisons.
    fn bits(averages: &[f64]) -> Vec<u64> {
        averages.iter().map(|average| average.to_bits()).collect()
    }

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

    // Goal: every ghost cell of an outflow face copies the interior cell next to the face, in
    // every variable, and the interior stays (the M2 plan, Numerics: zero gradient, FVM §7.2).
    // Method: each variable of a three-cell row of distinct values, with one and with two ghost
    // cells per face that hold a sentinel, filled and compared bitwise.
    #[test]
    fn outflow_ghost_cells_copy_the_interior_cell_next_to_each_face() {
        let rows = euler_rows();
        assert_eq!(rows.len(), EulerVariable::ALL.len(), "every variable has a row");
        for row in rows {
            let [first, middle, last] = *row else { unreachable!("a row has three cells") };
            let mut single = [-9.0, first, middle, last, -9.0];
            Boundary::Outflow.fill_ghosts(&mut single, CellCount::new(1));
            assert_eq!(bits(&single), bits(&[first, first, middle, last, last]), "one ghost");
            let mut double = [-9.0, -9.0, first, middle, last, 7.0, -9.0, -9.0];
            Boundary::Outflow.fill_ghosts(&mut double, CellCount::new(2));
            let expected = [first, first, first, middle, last, 7.0, 7.0, 7.0];
            assert_eq!(bits(&double), bits(&expected), "two ghosts");
        }
    }

    // Goal: the ghost cells of a periodic row hold the cells at its other end, in order. Method:
    // four distinct cells with two ghosts per face, compared bitwise.
    #[test]
    fn periodic_ghost_cells_copy_the_other_end() {
        let mut row = [-9.0, -9.0, 1.0, 2.0, 3.0, 4.0, -9.0, -9.0];
        Boundary::Periodic.fill_ghosts(&mut row, CellCount::new(2));
        let expected = [3.0, 4.0, 1.0, 2.0, 3.0, 4.0, 1.0, 2.0];
        assert_eq!(bits(&row), bits(&expected), "the row wraps round");
    }

    // Goal: the runs that the symmetry checks compare start from the data they mean: the mirror
    // reverses every variable and negates the x momentum alone, a zero staying +0; a turn to y
    // moves the momentum along x to y, y's to z and z's to x; and a rotation moves every variable
    // by whole cells (the M2 plan, Checks; ADR-0042, point 4). Method: three cells of distinct
    // exact values, compared bitwise.
    #[test]
    fn euler_averages_mirror_turn_and_move() {
        let initial = EulerInitial::new(1.5, Boundary::Periodic, euler_rows());
        let row = |start: &EulerInitial, variable| bits(start.averages(variable));
        let mirrored = initial.mirrored();
        assert_eq!(row(&mirrored, EulerVariable::MomentumX), bits(&[1.0, 0.0, -0.5]), "−ρu");
        assert_eq!(row(&mirrored, EulerVariable::MomentumY), bits(&[1.25, 0.75, 0.25]), "ρv");
        assert_eq!(row(&mirrored, EulerVariable::Energy), bits(&[32.0, 16.0, 8.0]), "E");
        let turned = initial.turned(Axis::AlongY);
        let moves = [
            (EulerVariable::Density, EulerVariable::Density),
            (EulerVariable::MomentumX, EulerVariable::MomentumY),
            (EulerVariable::MomentumY, EulerVariable::MomentumZ),
            (EulerVariable::MomentumZ, EulerVariable::MomentumX),
            (EulerVariable::Energy, EulerVariable::Energy),
        ];
        for (source, target) in moves {
            assert_eq!(row(&turned, target), row(&initial, source), "{source} becomes {target}");
        }
        assert_eq!(initial.turned(Axis::AlongX), initial, "a turn to x changes nothing");
        let moved = initial.rotated(1);
        assert_eq!(row(&moved, EulerVariable::Density), bits(&[4.0, 1.0, 2.0]), "one cell on");
        let problem = EulerProblem::new(Axis::AlongZ, Courant(0.5), &initial);
        assert_eq!(problem.axis(), Axis::AlongZ, "the axis is kept");
        assert_eq!(problem.gamma().to_bits(), 1.5_f64.to_bits(), "γ is kept");
        assert_eq!(problem.boundary(), Boundary::Periodic, "the boundary is kept");
        assert_eq!(problem.cells().value(), 3, "the cell count comes from the initial data");
    }

    // Goal: initial data whose pressure is not positive is refused, so that a failure of
    // admissible states is the scheme's. Method: a cell whose energy is its kinetic energy; the
    // constructor's assertion must fire.
    #[test]
    #[should_panic(expected = "the initial pressure 0 is positive")]
    fn inadmissible_euler_averages_are_refused() {
        let rows = [1.0, 2.0, 0.0, 0.0, 2.0].map(|average| -> Box<[f64]> { Box::new([average]) });
        let _: EulerInitial = EulerInitial::new(1.5, Boundary::Outflow, rows);
    }

    // Goal: a γ above 5/3, for which the fan bounds are not proven, is refused (the M2 plan,
    // Numerics). Method: γ = 2; the constructor's assertion must fire.
    #[test]
    #[should_panic(expected = "the fan bounds hold for γ up to 5/3")]
    fn a_gamma_above_five_thirds_is_refused() {
        let _: EulerInitial = EulerInitial::new(2.0, Boundary::Periodic, euler_rows());
    }

    /// The four variables of three cells of water, each average another value: h, the momenta along
    /// x and y, and b, all exact, with h > 0 in each cell.
    fn shallow_water_rows() -> [Box<[f64]>; 4] {
        [
            Box::new([1.0, 2.0, 4.0]),
            Box::new([0.5, 0.0, -1.0]),
            Box::new([0.25, 0.75, 1.25]),
            Box::new([-0.125, 0.375, 1.5]),
        ]
    }

    // Goal: the runs that the symmetry checks compare start from the data they mean: the mirror
    // reverses every variable, the bed too, and negates the x momentum alone, a zero staying +0; a
    // turn to y swaps the two momenta; and a rotation moves every variable by whole cells (the M3
    // plan, Checks; ADR-0042, point 4). Method: three cells of distinct exact values, compared
    // bitwise, and the problem's own values read back.
    #[test]
    fn shallow_water_averages_mirror_turn_and_move() {
        let initial = ShallowWaterInitial::new(9.5, Boundary::Periodic, shallow_water_rows());
        let row = |start: &ShallowWaterInitial, variable| bits(start.averages(variable));
        let mirrored = initial.mirrored();
        assert_eq!(row(&mirrored, ShallowWaterVariable::Depth), bits(&[4.0, 2.0, 1.0]), "h");
        let negated = bits(&[1.0, 0.0, -0.5]);
        assert_eq!(row(&mirrored, ShallowWaterVariable::MomentumX), negated, "−hu");
        let transverse = bits(&[1.25, 0.75, 0.25]);
        assert_eq!(row(&mirrored, ShallowWaterVariable::MomentumY), transverse, "hv");
        assert_eq!(row(&mirrored, ShallowWaterVariable::Bed), bits(&[1.5, 0.375, -0.125]), "b");
        let turned = initial.turned(Axis::AlongY);
        let moves = [
            (ShallowWaterVariable::Depth, ShallowWaterVariable::Depth),
            (ShallowWaterVariable::MomentumX, ShallowWaterVariable::MomentumY),
            (ShallowWaterVariable::MomentumY, ShallowWaterVariable::MomentumX),
            (ShallowWaterVariable::Bed, ShallowWaterVariable::Bed),
        ];
        for (source, target) in moves {
            assert_eq!(row(&turned, target), row(&initial, source), "{source} becomes {target}");
        }
        assert_eq!(initial.turned(Axis::AlongX), initial, "a turn to x changes nothing");
        let moved = initial.rotated(1);
        assert_eq!(row(&moved, ShallowWaterVariable::Bed), bits(&[1.5, -0.125, 0.375]), "one on");
        let problem = ShallowWaterProblem::new(Axis::AlongY, Courant(0.5), &initial);
        assert_eq!(problem.axis(), Axis::AlongY, "the axis is kept");
        assert_eq!(problem.gravity().to_bits(), 9.5_f64.to_bits(), "g is kept");
        assert_eq!(problem.boundary(), Boundary::Periodic, "the boundary is kept");
        assert_eq!(problem.cells().value(), 3, "the cell count comes from the initial data");
    }

    // Goal: a bed that is not flat is found so, wherever it differs, and may stand at an outflow
    // boundary, as the wave on a slope needs (the M3 plan, Problems). Method: three cells with
    // outflow boundaries whose bed differs in the first, the middle or the last cell, and a flat
    // bed that is not at height 0.
    #[test]
    fn a_bed_that_differs_in_one_cell_is_not_flat() {
        let beds = [([0.5, 0.5, 0.5], true), ([0.0, 0.5, 0.5], false), ([0.5, 1.0, 0.5], false)];
        for (bed, flat) in beds.into_iter().chain([([0.5, 0.5, 0.25], false)]) {
            let [depth, normal, transverse, _] = shallow_water_rows();
            let rows = [depth, normal, transverse, Box::new(bed)];
            let initial = ShallowWaterInitial::new(9.5, Boundary::Outflow, rows);
            assert_eq!(initial.is_flat(), flat, "the bed {bed:?}");
        }
    }

    // Goal: initial data with a dry cell is refused, so that a failure of admissible states is the
    // scheme's. Method: a cell of depth 0; the constructor's assertion must fire.
    #[test]
    #[should_panic(expected = "the initial depth 0 is positive")]
    fn a_dry_cell_is_refused() {
        let rows = [0.0, 0.0, 0.0, 1.0].map(|average| -> Box<[f64]> { Box::new([average]) });
        let _: ShallowWaterInitial = ShallowWaterInitial::new(9.5, Boundary::Outflow, rows);
    }

    // Goal: each system, method and variable prints as the name that an `ERROR` line calls it by.
    // Method: compare each one's text with the name written out here.
    #[test]
    fn systems_methods_and_variables_print_as_their_names() {
        let systems = [System::Advection, System::Burgers, System::Euler, System::ShallowWater];
        let names = systems.map(|system| system.to_string());
        assert_eq!(names, ["advection", "Burgers", "Euler", "Shallow"], "the systems");
        let plm = |limiter, integrator| Method::Plm { limiter, integrator };
        let methods = [
            (Method::DonorCellForwardEuler, "donor cell with forward Euler"),
            (plm(Limiter::Minmod, SspRungeKutta::Two), "PLM minmod with SSP-RK2"),
            (plm(Limiter::VanLeer, SspRungeKutta::Three), "PLM van Leer with SSP-RK3"),
            (plm(Limiter::MonotonizedCentral, SspRungeKutta::Two), "PLM MC with SSP-RK2"),
        ];
        for (method, name) in methods {
            assert_eq!(method.to_string(), name, "the name of {method:?}");
        }
        let euler = EulerVariable::ALL.map(|variable| variable.to_string());
        let euler_names = ["density", "x momentum", "y momentum", "z momentum", "energy"];
        assert_eq!(euler, euler_names, "Euler's variables");
        let shallow_water = ShallowWaterVariable::ALL.map(|variable| variable.to_string());
        let water_names = ["depth", "x momentum", "y momentum", "bed"];
        assert_eq!(shallow_water, water_names, "shallow water's variables");
    }

    // Goal: a face's ghost cells can be as many as the interior cells, the narrowest row that
    // `fill_ghosts` takes. Method: two interior cells with two ghosts per face, both boundaries.
    #[test]
    fn a_row_as_wide_as_the_ghosts_of_one_face_is_filled() {
        let start = [-9.0, -9.0, 1.0, 2.0, -9.0, -9.0];
        let cases = [
            (Boundary::Periodic, [1.0, 2.0, 1.0, 2.0, 1.0, 2.0]),
            (Boundary::Outflow, [1.0, 1.0, 1.0, 2.0, 2.0, 2.0]),
        ];
        for (boundary, expected) in cases {
            let mut row = start;
            boundary.fill_ghosts(&mut row, CellCount::new(2));
            assert_eq!(bits(&row), bits(&expected), "{boundary:?}");
        }
    }

    // Goal: a row with fewer interior cells than ghosts per face is refused, also at an outflow
    // face, which could fill it. Method: one interior cell with two ghosts per face.
    #[test]
    #[should_panic(expected = "the interior is at least as wide as the ghosts of one face")]
    fn a_row_narrower_than_the_ghosts_of_one_face_is_refused() {
        let mut row = [-9.0, -9.0, 1.0, -9.0, -9.0];
        Boundary::Outflow.fill_ghosts(&mut row, CellCount::new(2));
    }

    // Goal: the pressure is (γ − 1)(E − ½|m|²/ρ). Method: a cell with three distinct momenta,
    // worked by hand and exact: |m|² = 9 + 25 + 49 = 83, ½ · 83/2 = 20.75, and with γ = 1.5 and
    // E = 30.75 the pressure is 0.5 · 10 = 5.
    #[test]
    fn the_pressure_is_that_of_the_gamma_law() {
        let start = pressure(1.5, [2.0, 3.0, 5.0, 7.0, 30.75]);
        assert_eq!(start.to_bits(), 5.0_f64.to_bits(), "p = {start}");
    }

    // Goal: initial data of negative pressure is refused, with the pressure of its own γ in the
    // message. Method: a cell whose energy is ½ below its kinetic energy of 1, at γ = 1.5.
    #[test]
    #[should_panic(expected = "the initial pressure -0.25 is positive")]
    fn a_negative_initial_pressure_is_refused_by_its_value() {
        let rows = [2.0, 2.0, 0.0, 0.0, 0.5].map(|average| -> Box<[f64]> { Box::new([average]) });
        let _: EulerInitial = EulerInitial::new(1.5, Boundary::Outflow, rows);
    }

    // Goal: the largest magnitude is that of the averages, also where all lie below 1 and where a
    // negative one is the largest. Method: exact values, compared bitwise.
    #[test]
    fn the_largest_magnitude_is_one_of_the_averages() {
        for (averages, largest) in [([0.25, -0.5, 0.125], 0.5), ([0.0, 0.0, 0.0], 0.0)] {
            let found = largest_magnitude(&averages);
            assert_eq!(found.to_bits(), f64::to_bits(largest), "max of {averages:?}: {found}");
        }
    }

    // Goal: a run along z is refused, since z is the vertical (the M3 plan, Axes). Method: set one
    // up; the constructor's assertion must fire.
    #[test]
    #[should_panic(expected = "shallow water runs along x or y")]
    fn a_shallow_water_problem_along_the_vertical_is_refused() {
        let initial = ShallowWaterInitial::new(9.5, Boundary::Periodic, shallow_water_rows());
        let _: ShallowWaterProblem<'_> =
            ShallowWaterProblem::new(Axis::AlongZ, Courant(0.5), &initial);
    }
}
