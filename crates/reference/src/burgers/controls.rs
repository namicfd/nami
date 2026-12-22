//! The positive and negative controls of the Burgers checks, written in `reference`
//! independently of `kernels` (the plan's "Positive controls" and "Negative controls").
//!
//! Every control is a scheme of Burgers' contract, [`BurgersScheme`]: a [`Row`] in a
//! [`Stepping`], which steps with Δt = ν Δx / max |ūⁿ| of the averages at the start of each
//! step, the last step shortened to end exactly at the time asked for. The fluxes of
//! f(u) = ½ u², each a [`Flux`] marker:
//!
//! - [`Llf`], local Lax–Friedrichs: ½ (f(`u_L`) + f(`u_R`)) − ½ s (`u_R` − `u_L`), s = max(|`u_L`|,
//!   |`u_R`|);
//! - [`Hlle`]: (b⁺ f(`u_L`) − b⁻ f(`u_R`) + b⁺ b⁻ (`u_R` − `u_L`)) / (b⁺ − b⁻), with b⁻ = min(0,
//!   `u_L`, `u_R`) and b⁺ = max(0, `u_L`, `u_R`);
//! - [`Godunov`], the exact solver's flux: max(f(max(`u_L`, 0)), f(min(`u_R`, 0))), which is f of
//!   the upwind state across a shock or a one-sided rarefaction and 0 across a transonic one;
//! - [`Roe`] without an entropy fix: ½ (f(`u_L`) + f(`u_R`)) − ½ |ā| (`u_R` − `u_L`), ā = ½ (`u_L`
//!   + `u_R`), which keeps a transonic jump with ā = 0 in place;
//! - [`Squared`], twice the Godunov flux, the flux of u² rather than ½ u²;
//! - [`DoubleDissipation`]: LLF with s₀ = max(|`u_L`|, |`u_R`|) raised to s₀ (2 − λ s₀), λ = Δt/Δx,
//!   so that the dissipation β = ½ (s − λ u²) of the modified equation
//!   (`crate::thresholds::BURGERS_ORDER_ONE_ERROR_COEFFICIENT`) doubles.
//!
//! Each flux is written symmetric under (`u_L`, `u_R`) → (−`u_R`, −`u_L`), bit for bit, the mirror
//! image of Burgers' equation. The schemes: [`DonorCell`] with forward Euler, [`PlmBurgers`]
//! with a slope and an SSP Runge–Kutta integrator (the registers and stages of
//! `crate::checks::plm`), the [`NoOp`], which steps and keeps its averages, and the
//! [`NonConservative`] upwind update, uᵢ − λ uᵢ (uᵢ − uᵢ₋₁) where uᵢ ≥ 0 and
//! uᵢ − λ uᵢ (uᵢ₊₁ − uᵢ) where uᵢ < 0.

use core::marker::PhantomData;

use base::index::CellCount;

use super::RiemannSolver;
use crate::checks::plm::{Registers, Slope, Stages};
use crate::checks::schemes::cells_along;
use crate::contract::{Axis, BurgersProblem, BurgersScheme, largest_magnitude};

/// The flux f(u) = ½ u² of Burgers' equation.
fn burgers(value: f64) -> f64 {
    assert!(value.is_finite(), "a state {value} is finite");
    let flux = 0.5 * (value * value);
    assert!(flux >= 0.0, "½ u² is never negative");
    flux
}

/// The larger of two values, written without `f64::max`.
///
/// # Symmetric
///
/// The larger of two values does not depend on their order: swapping `first` and `second`
/// gives the same value (of 0 and −0, which compare equal, it gives one of the two).
fn larger(first: f64, second: f64) -> f64 {
    assert!(first.is_finite(), "a value {first} is finite");
    assert!(second.is_finite(), "a value {second} is finite");
    if first > second { first } else { second }
}

/// The smaller of two values, written without `f64::min`.
///
/// # Symmetric
///
/// The smaller of two values does not depend on their order: swapping `first` and `second`
/// gives the same value (of 0 and −0, which compare equal, it gives one of the two).
fn smaller(first: f64, second: f64) -> f64 {
    assert!(first.is_finite(), "a value {first} is finite");
    assert!(second.is_finite(), "a value {second} is finite");
    if first < second { first } else { second }
}

/// The two states at a face.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FaceStates {
    /// The state on the face's left.
    pub(crate) left: f64,
    /// The state on the face's right.
    pub(crate) right: f64,
}

/// A numerical flux of the two face states, chosen at compile time.
pub(crate) trait Flux {
    /// The flux at a face with the `states`, `ratio` = Δt/Δx.
    fn flux(ratio: f64, states: FaceStates) -> f64;
}

/// A flux that a Burgers row can declare, by its Riemann solver.
pub(crate) trait Solver: Flux {
    /// The Riemann solver.
    const SOLVER: RiemannSolver;
}

/// Marks local Lax–Friedrichs.
#[derive(Debug)]
pub(crate) struct Llf;

impl Flux for Llf {
    fn flux(ratio: f64, states: FaceStates) -> f64 {
        assert!(ratio > 0.0, "a step moves time forward");
        let FaceStates { left, right } = states;
        let speed = larger(left.abs(), right.abs());
        let flux = f64::midpoint(burgers(left), burgers(right)) - 0.5 * speed * (right - left);
        assert!(flux.is_finite(), "the LLF flux of finite states is finite");
        flux
    }
}

impl Solver for Llf {
    const SOLVER: RiemannSolver = RiemannSolver::Llf;
}

/// Marks HLLE with the signal speeds of the two states and 0.
#[derive(Debug)]
pub(crate) struct Hlle;

impl Flux for Hlle {
    fn flux(ratio: f64, states: FaceStates) -> f64 {
        assert!(ratio > 0.0, "a step moves time forward");
        let FaceStates { left, right } = states;
        let lower = smaller(0.0, smaller(left, right));
        let upper = larger(0.0, larger(left, right));
        let flux = if upper > lower {
            (upper * burgers(left) - lower * burgers(right) + upper * lower * (right - left))
                / (upper - lower)
        } else {
            f64::midpoint(burgers(left), burgers(right))
        };
        assert!(flux.is_finite(), "the HLLE flux of finite states is finite");
        flux
    }
}

impl Solver for Hlle {
    const SOLVER: RiemannSolver = RiemannSolver::Hlle;
}

/// Marks Godunov's flux, the exact solver's.
#[derive(Debug)]
pub(crate) struct Godunov;

impl Flux for Godunov {
    fn flux(ratio: f64, states: FaceStates) -> f64 {
        assert!(ratio > 0.0, "a step moves time forward");
        let FaceStates { left, right } = states;
        let flux = larger(burgers(larger(left, 0.0)), burgers(smaller(right, 0.0)));
        assert!(flux >= 0.0, "Godunov's flux for ½ u² is never negative");
        flux
    }
}

impl Solver for Godunov {
    const SOLVER: RiemannSolver = RiemannSolver::Exact;
}

/// Marks Roe's flux without an entropy fix.
#[derive(Debug)]
pub(crate) struct Roe;

impl Flux for Roe {
    fn flux(ratio: f64, states: FaceStates) -> f64 {
        assert!(ratio > 0.0, "a step moves time forward");
        let FaceStates { left, right } = states;
        let speed = f64::midpoint(left, right).abs();
        let flux = f64::midpoint(burgers(left), burgers(right)) - 0.5 * speed * (right - left);
        assert!(flux.is_finite(), "Roe's flux of finite states is finite");
        flux
    }
}

/// Marks the flux of u², twice Godunov's: a wrong flux.
#[derive(Debug)]
pub(crate) struct Squared;

impl Flux for Squared {
    fn flux(ratio: f64, states: FaceStates) -> f64 {
        assert!(ratio > 0.0, "a step moves time forward");
        let flux = 2.0 * Godunov::flux(ratio, states);
        assert!(flux >= 0.0, "the flux of u² is never negative");
        flux
    }
}

/// Marks LLF with twice the dissipation of its modified equation.
#[derive(Debug)]
pub(crate) struct DoubleDissipation;

impl Flux for DoubleDissipation {
    fn flux(ratio: f64, states: FaceStates) -> f64 {
        assert!(ratio > 0.0, "a step moves time forward");
        let FaceStates { left, right } = states;
        let speed = larger(left.abs(), right.abs());
        assert!(ratio * speed <= 1.0, "the step keeps λ s₀ ≤ ν < 1");
        let doubled = speed * (2.0 - ratio * speed);
        f64::midpoint(burgers(left), burgers(right)) - 0.5 * doubled * (right - left)
    }
}

/// A row of averages that steps one Δt at a time.
pub(crate) trait Row {
    /// The row set up from the initial `averages`.
    fn start(averages: &[f64]) -> Self;
    /// The cell averages, cell i at position i.
    fn averages(&self) -> &[f64];
    /// One step with `ratio` = Δt/Δx.
    fn step(&mut self, ratio: f64);
}

/// A [`Row`] as a scheme of Burgers' contract: each step is Δt = ν Δx / max |ūⁿ| of the averages
/// it starts from, the last shortened to end exactly at the time asked for.
#[derive(Debug)]
pub(crate) struct Stepping<R: Row> {
    /// The row.
    row: R,
    /// The Courant number ν.
    courant: f64,
    /// The axis the run lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The largest |ū| of the state the last step started from.
    wave_speed: f64,
}

impl<R: Row> BurgersScheme for Stepping<R> {
    fn new(problem: &BurgersProblem<'_>) -> Self {
        let row = R::start(problem.initial().averages());
        assert_eq!(row.averages().len(), problem.cells().to_usize(), "the row has the cells");
        assert!(
            problem.courant() < 1.0 / 3.0,
            "the controls run below ⅓, the least limit of a Burgers row",
        );
        let (courant, axis) = (problem.courant(), problem.axis());
        Self { row, courant, axis, time: 0.0, steps: 0, wave_speed: 0.0 }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        let fastest = largest_magnitude(self.row.averages());
        assert!(fastest > 0.0, "every run moves");
        let cells = f64::from(CellCount::from_usize(self.row.averages().len()).value());
        let whole = self.courant / (cells * fastest);
        let remaining = time - self.time;
        if remaining <= whole {
            self.row.step(remaining * cells);
            self.time = time;
        } else {
            self.row.step(whole * cells);
            self.time += whole;
        }
        self.steps += 1;
        self.wave_speed = fastest;
    }

    fn cell_averages(&self) -> &[f64] {
        self.row.averages()
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(self.row.averages(), self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn time(&self) -> f64 {
        assert!(self.time >= 0.0, "time runs forward from 0");
        self.time
    }

    fn wave_speed_max(&self) -> f64 {
        assert!(self.wave_speed >= 0.0, "a largest magnitude is not negative");
        self.wave_speed
    }
}

/// The averages of a donor-cell row with the flux `F` and forward Euler.
#[derive(Debug)]
pub(crate) struct DonorRow<F: Flux> {
    /// The cell averages, cell i at position i.
    averages: Box<[f64]>,
    /// The flux at the left face of each cell.
    fluxes: Box<[f64]>,
    /// The flux.
    flux: PhantomData<F>,
}

impl<F: Flux> Row for DonorRow<F> {
    fn start(averages: &[f64]) -> Self {
        let fluxes = vec![0.0; averages.len()].into_boxed_slice();
        assert_eq!(fluxes.len(), averages.len(), "one face per cell");
        Self { averages: averages.into(), fluxes, flux: PhantomData }
    }

    fn averages(&self) -> &[f64] {
        assert_eq!(self.averages.len(), self.fluxes.len(), "one face per cell");
        assert!(self.averages.len() >= 2, "a row reads a neighbour");
        &self.averages
    }

    fn step(&mut self, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let cells = self.averages.len();
        assert!(cells >= 2, "a row reads a neighbour");
        for face in 0..cells {
            let upstream = (face + cells - 1).rem_euclid(cells);
            let states = FaceStates { left: self.averages[upstream], right: self.averages[face] };
            self.fluxes[face] = F::flux(ratio, states);
        }
        for cell in 0..cells {
            let flux_right = self.fluxes[(cell + 1).rem_euclid(cells)];
            self.averages[cell] -= ratio * (flux_right - self.fluxes[cell]);
        }
    }
}

/// Donor cell with the flux `F` and forward Euler.
pub(crate) type DonorCell<F> = Stepping<DonorRow<F>>;

/// The registers of a PLM row with the slope `L`, the integrator `I` and the flux `F`.
#[derive(Debug)]
pub(crate) struct PlmRow<L: Slope, I: Stages, F: Flux> {
    /// The averages and the stage registers.
    registers: Registers,
    /// The slope, the integrator and the flux.
    choice: PhantomData<(L, I, F)>,
}

impl<L: Slope, I: Stages, F: Flux> Row for PlmRow<L, I, F> {
    fn start(averages: &[f64]) -> Self {
        let registers = Registers::new(averages.into());
        assert_eq!(registers.averages().len(), averages.len(), "the registers keep the cells");
        Self { registers, choice: PhantomData }
    }

    fn averages(&self) -> &[f64] {
        self.registers.averages()
    }

    fn step(&mut self, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let flux = |left: f64, right: f64| F::flux(ratio, FaceStates { left, right });
        self.registers.step::<L, I, _>(ratio, &flux);
        assert!(!self.registers.averages().is_empty(), "the row keeps its cells");
    }
}

/// PLM with the slope `L`, the integrator `I` and the flux `F`.
pub(crate) type PlmBurgers<L, I, F> = Stepping<PlmRow<L, I, F>>;

/// A row that never changes: the averages stay the initial ones.
#[derive(Debug)]
pub(crate) struct StillRow {
    /// The cell averages, cell i at position i.
    averages: Box<[f64]>,
}

impl Row for StillRow {
    fn start(averages: &[f64]) -> Self {
        assert!(!averages.is_empty(), "a row has cells");
        assert!(averages.iter().all(|average| average.is_finite()), "the initial data is finite");
        Self { averages: averages.into() }
    }

    fn averages(&self) -> &[f64] {
        &self.averages
    }

    fn step(&mut self, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert!(!self.averages.is_empty(), "the row keeps its cells");
    }
}

/// The scheme that does nothing: it takes the steps and keeps the initial averages.
pub(crate) type NoOp = Stepping<StillRow>;

/// The averages of the non-conservative upwind update.
#[derive(Debug)]
pub(crate) struct NonConservativeRow {
    /// The cell averages, cell i at position i.
    averages: Box<[f64]>,
    /// The averages at the start of the step.
    previous: Box<[f64]>,
}

impl Row for NonConservativeRow {
    fn start(averages: &[f64]) -> Self {
        let previous: Box<[f64]> = averages.into();
        assert_eq!(previous.len(), averages.len(), "two registers of one row");
        Self { averages: averages.into(), previous }
    }

    fn averages(&self) -> &[f64] {
        assert_eq!(self.averages.len(), self.previous.len(), "two registers of one row");
        assert!(self.averages.len() >= 3, "a row reads two neighbours");
        &self.averages
    }

    fn step(&mut self, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        self.previous.copy_from_slice(&self.averages);
        let cells = self.averages.len();
        assert!(cells >= 3, "a row reads two neighbours");
        for cell in 0..cells {
            let value = self.previous[cell];
            let behind = self.previous[(cell + cells - 1).rem_euclid(cells)];
            let ahead = self.previous[(cell + 1).rem_euclid(cells)];
            let difference = if value >= 0.0 { value - behind } else { ahead - value };
            self.averages[cell] = value - ratio * value * difference;
        }
    }
}

/// The upwind update of `u_t` + u `u_x` = 0 in its non-conservative form: a wrong shock speed.
pub(crate) type NonConservative = Stepping<NonConservativeRow>;
