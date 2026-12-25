//! The positive controls of the second-order checks: PLM with SSP Runge–Kutta, written in
//! `reference` independently of `kernels` (the plan's "Positive controls").
//!
//! [`Plm`] reconstructs face states ūᵢ ± σᵢ/2 from the slope σᵢ = L(Δ⁻, Δ⁺), with Δ⁻ = ūᵢ − ūᵢ₋₁
//! and Δ⁺ = ūᵢ₊₁ − ūᵢ, takes the LLF flux of the two face states, which for linear advection is
//! the upwind flux, and advances by SSP-RK2 or SSP-RK3 in their Shu–Osher forms (Shu and Osher,
//! J. Comput. Phys. 77, 1988; Gottlieb and Shu, Math. Comp. 67, 1998), each stage a forward-Euler
//! step in flux-difference form. The slope is chosen by a [`Slope`] marker: the three limiters of
//! `crate::contract::Limiter`, or Fromm's unlimited central slope (Δ⁻ + Δ⁺)/2, which is not TVD.
//! Each slope is written symmetric in Δ⁻ and Δ⁺ and odd under negation, bit for bit, so that the
//! mirror check holds bitwise.
//!
//! [`Registers`] holds a row's averages and stages for any flux of the two face states: [`Plm`]
//! gives it the LLF flux of a u, and the Burgers controls of `crate::burgers` their own fluxes. The
//! Euler controls of `crate::euler` couple five rows, and the shallow water ones of
//! `crate::shallow_water` four; both share [`slope`] and [`shu_osher`].
//!
//! [`Doubled`] wraps a scheme and doubles its error against the exact solution: the control
//! whose error ceiling must fail.

use core::marker::PhantomData;

use base::index::CellCount;

use super::schemes::{cells_along, recognise};
use crate::advection::{Profile, exact_cell_averages};
use crate::contract::{Axis, Limiter, Method, Problem, Scheme, SspRungeKutta};

/// The most steps a run may take: far above the at most 143 of the reference runs
/// (⌈20 t N / 9⌉ at t = 1/4, N = 256).
const STEP_LIMIT: u32 = 1 << 20;

/// The slope of a cell from its two differences Δ⁻ and Δ⁺, chosen at compile time.
pub(crate) trait Slope {
    /// The limiter, or none for Fromm's unlimited central slope.
    const LIMITER: Option<Limiter>;
}

/// Marks the minmod limiter.
#[derive(Debug)]
pub(crate) struct Minmod;

impl Slope for Minmod {
    const LIMITER: Option<Limiter> = Some(Limiter::Minmod);
}

/// Marks the van Leer limiter.
#[derive(Debug)]
pub(crate) struct VanLeer;

impl Slope for VanLeer {
    const LIMITER: Option<Limiter> = Some(Limiter::VanLeer);
}

/// Marks the monotonized central limiter.
#[derive(Debug)]
pub(crate) struct Central;

impl Slope for Central {
    const LIMITER: Option<Limiter> = Some(Limiter::MonotonizedCentral);
}

/// Marks Fromm's unlimited central slope (Δ⁻ + Δ⁺)/2: second order, not TVD.
#[derive(Debug)]
pub(crate) struct Fromm;

impl Slope for Fromm {
    const LIMITER: Option<Limiter> = None;
}

/// The integrator, chosen at compile time.
pub(crate) trait Stages {
    /// The SSP Runge–Kutta method.
    const INTEGRATOR: SspRungeKutta;
}

/// Marks SSP-RK2.
#[derive(Debug)]
pub(crate) struct Rk2;

impl Stages for Rk2 {
    const INTEGRATOR: SspRungeKutta = SspRungeKutta::Two;
}

/// Marks SSP-RK3.
#[derive(Debug)]
pub(crate) struct Rk3;

impl Stages for Rk3 {
    const INTEGRATOR: SspRungeKutta = SspRungeKutta::Three;
}

/// The method of a control with a limiter, as a row would declare it.
pub(crate) fn method_of<L: Slope, I: Stages>() -> Method {
    let limiter = L::LIMITER.expect("Fromm's slope is no method a row can declare");
    let method = Method::Plm { limiter, integrator: I::INTEGRATOR };
    assert_eq!(method.stages(), I::INTEGRATOR.stages(), "the method has the integrator's stages");
    method
}

/// The argument of smallest magnitude if all have the same sign, else 0: minmod.
fn minmod(values: &[f64]) -> f64 {
    assert!(!values.is_empty(), "minmod takes at least one argument");
    let positive = values.iter().all(|value| *value > 0.0);
    let negative = values.iter().all(|value| *value < 0.0);
    let mut chosen = 0.0;
    if positive || negative {
        chosen = values[0];
        for value in values {
            if value.abs() < chosen.abs() {
                chosen = *value;
            }
        }
    }
    assert!(
        values.iter().all(|value| chosen.abs() <= value.abs()),
        "minmod is at most each argument in magnitude"
    );
    chosen
}

/// The slope σ = L(Δ⁻, Δ⁺) of the marker `L`, from the differences `behind` = Δ⁻ and
/// `ahead` = Δ⁺.
///
/// # Symmetric
///
/// Every slope is symmetric in Δ⁻ and Δ⁺, bit for bit, as the mirror check needs, so swapping
/// `behind` and `ahead` gives the same result (`the_slopes_are_symmetric_odd_and_limited`).
pub(crate) fn slope<L: Slope>(behind: f64, ahead: f64) -> f64 {
    assert!(behind.is_finite(), "the difference behind, {behind}, is finite");
    assert!(ahead.is_finite(), "the difference ahead, {ahead}, is finite");
    let sigma = match L::LIMITER {
        Some(Limiter::Minmod) => minmod(&[behind, ahead]),
        Some(Limiter::MonotonizedCentral) => {
            minmod(&[2.0 * behind, 2.0 * ahead, f64::midpoint(behind, ahead)])
        }
        Some(Limiter::VanLeer) => {
            let same_sign = (behind > 0.0 && ahead > 0.0) || (behind < 0.0 && ahead < 0.0);
            if same_sign { 2.0 * (behind * ahead) / (behind + ahead) } else { 0.0 }
        }
        None => f64::midpoint(behind, ahead),
    };
    assert!(sigma.is_finite(), "the slope of finite differences is finite");
    sigma
}

/// The weights of a Shu–Osher stage: of u⁰, and of the Euler step of the last stage.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Weights {
    /// The weight of u⁰.
    initial: f64,
    /// The weight of the Euler step.
    stage: f64,
}

impl Weights {
    /// Replaces the `averages` u by the weight of u⁰ times `initial` plus that of the Euler step
    /// times u.
    pub(crate) fn combine(self, averages: &mut [f64], initial: &[f64]) {
        let Self { initial: weight_initial, stage: weight_stage } = self;
        assert!(weight_initial > 0.0, "an SSP stage weighs u⁰ positively");
        assert!(weight_stage > 0.0, "an SSP stage weighs its Euler step positively");
        assert_eq!(averages.len(), initial.len(), "u⁰ has a value per cell");
        for (average, start) in averages.iter_mut().zip(initial) {
            *average = weight_initial * start + weight_stage * *average;
        }
    }
}

/// The stages of SSP-RK2: u⁽¹⁾ = u⁰ + Δt L(u⁰), and u¹ = ½ u⁰ + ½ (u⁽¹⁾ + Δt L(u⁽¹⁾)).
const STAGES_TWO: [Option<Weights>; 2] = [None, Some(Weights { initial: 0.5, stage: 0.5 })];

/// The stages of SSP-RK3: u⁽¹⁾ as in SSP-RK2, u⁽²⁾ = ¾ u⁰ + ¼ (u⁽¹⁾ + Δt L(u⁽¹⁾)) and
/// u¹ = ⅓ u⁰ + ⅔ (u⁽²⁾ + Δt L(u⁽²⁾)).
const STAGES_THREE: [Option<Weights>; 3] = [
    None,
    Some(Weights { initial: 0.75, stage: 0.25 }),
    Some(Weights { initial: 1.0 / 3.0, stage: 2.0 / 3.0 }),
];

/// The stages of `integrator` in Shu–Osher form, in order: each is a forward-Euler step, whose
/// result is then combined with u⁰ by the weights, if it has any.
pub(crate) fn shu_osher(integrator: SspRungeKutta) -> &'static [Option<Weights>] {
    let stages: &[Option<Weights>] = match integrator {
        SspRungeKutta::Two => &STAGES_TWO,
        SspRungeKutta::Three => &STAGES_THREE,
    };
    assert_eq!(stages.len(), usize::from(integrator.stages()), "one entry per stage");
    stages
}

/// The registers of a PLM row on a periodic line, and its stages: the slope `L`, the integrator
/// `I`, and any flux of the two face states, so that the advection control and the Burgers
/// controls of `crate::burgers` share them.
#[derive(Debug)]
pub(crate) struct Registers {
    /// The cell averages, cell i at position i.
    averages: Box<[f64]>,
    /// The averages at the start of the step, u⁰.
    initial: Box<[f64]>,
    /// The slope of each cell in the current stage.
    slopes: Box<[f64]>,
    /// The flux at the left face of each cell in the current stage.
    fluxes: Box<[f64]>,
}

impl Registers {
    /// The registers of a row that starts from `averages`.
    pub(crate) fn new(averages: Box<[f64]>) -> Self {
        assert!(averages.len() >= 3, "a PLM row reads two neighbours");
        assert!(averages.iter().all(|average| average.is_finite()), "the averages are finite");
        let zeros = || vec![0.0; averages.len()].into_boxed_slice();
        Self { initial: zeros(), slopes: zeros(), fluxes: zeros(), averages }
    }

    /// The cell averages, cell i at position i.
    pub(crate) fn averages(&self) -> &[f64] {
        assert_eq!(self.averages.len(), self.fluxes.len(), "one face per cell");
        &self.averages
    }

    /// One step with `ratio` = Δt/Δx: the stages of the integrator `I` in Shu–Osher form, each
    /// a forward-Euler step with the slope `L` and the flux `flux(left, right)` of the face
    /// states.
    pub(crate) fn step<L: Slope, I: Stages, F: Fn(f64, f64) -> f64>(
        &mut self,
        ratio: f64,
        flux: &F,
    ) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert_eq!(self.initial.len(), self.averages.len(), "u⁰ has a value per cell");
        self.initial.copy_from_slice(&self.averages);
        for stage in shu_osher(I::INTEGRATOR) {
            self.euler::<L, F>(ratio, flux);
            if let Some(weights) = stage {
                weights.combine(&mut self.averages, &self.initial);
            }
        }
    }

    /// One forward-Euler step u ← u − (Δt/Δx)(F(i + ½) − F(i − ½)), `ratio` = Δt/Δx.
    fn euler<L: Slope, F: Fn(f64, f64) -> f64>(&mut self, ratio: f64, flux: &F) {
        assert!(ratio > 0.0, "the step is positive");
        let cells = self.averages.len();
        assert_eq!(self.fluxes.len(), cells, "a periodic row has one face per cell");
        for cell in 0..cells {
            let behind = self.averages[cell] - self.averages[(cell + cells - 1).rem_euclid(cells)];
            let ahead = self.averages[(cell + 1).rem_euclid(cells)] - self.averages[cell];
            self.slopes[cell] = slope::<L>(behind, ahead);
        }
        for face in 0..cells {
            let upstream = (face + cells - 1).rem_euclid(cells);
            let left = self.averages[upstream] + 0.5 * self.slopes[upstream];
            let right = self.averages[face] - 0.5 * self.slopes[face];
            self.fluxes[face] = flux(left, right);
        }
        for cell in 0..cells {
            let flux_right = self.fluxes[(cell + 1).rem_euclid(cells)];
            self.averages[cell] -= ratio * (flux_right - self.fluxes[cell]);
        }
    }
}

/// PLM with the slope `L` and the integrator `I`, the LLF flux, on a periodic row.
#[derive(Debug)]
pub(crate) struct Plm<L: Slope, I: Stages> {
    /// The averages and the stage registers.
    registers: Registers,
    /// The speed a.
    speed: f64,
    /// The Courant number ν.
    courant: f64,
    /// The axis the problem lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The slope and the integrator.
    choice: PhantomData<(L, I)>,
}

impl<L: Slope, I: Stages> Scheme for Plm<L, I> {
    fn new(problem: &Problem<'_>) -> Self {
        let registers = Registers::new(problem.initial().averages().into());
        assert!(problem.courant() <= 0.5, "PLM with SSP Runge–Kutta is TVD for ν ≤ ½");
        Self {
            registers,
            speed: problem.speed(),
            courant: problem.courant(),
            axis: problem.axis(),
            time: 0.0,
            steps: 0,
            choice: PhantomData,
        }
    }

    fn advance_to(&mut self, time: f64) {
        assert!(time >= self.time, "a scheme never goes back in time");
        let cells = f64::from(CellCount::from_usize(self.registers.averages().len()).value());
        let step_whole = self.courant / (cells * self.speed.abs());
        for _ in 0..STEP_LIMIT {
            if self.time >= time {
                break;
            }
            let remaining = time - self.time;
            if remaining <= step_whole {
                self.step(remaining);
                self.time = time;
            } else {
                self.step(step_whole);
                self.time += step_whole;
            }
        }
        assert_eq!(self.time.to_bits(), time.to_bits(), "the run ends exactly at the time");
    }

    fn cell_averages(&self) -> &[f64] {
        self.registers.averages()
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(self.registers.averages(), self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn wave_speed_max(&self) -> f64 {
        self.speed.abs()
    }
}

impl<L: Slope, I: Stages> Plm<L, I> {
    /// One step of length `step`, with the LLF flux of a u, which for a > 0 is the upwind flux.
    fn step(&mut self, step: f64) {
        assert!(step > 0.0, "a step moves time forward");
        assert!(self.steps < STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
        self.steps += 1;
        let ratio =
            step * f64::from(CellCount::from_usize(self.registers.averages().len()).value());
        let (speed, dissipation) = (self.speed, self.speed.abs());
        let flux = |left: f64, right: f64| {
            f64::midpoint(speed * left, speed * right) - 0.5 * dissipation * (right - left)
        };
        self.registers.step::<L, I, _>(ratio, &flux);
    }
}

/// The scheme `S` with its error against the exact solution doubled: it reports the exact
/// average plus twice the difference of `S`'s average from it, and otherwise what `S` reports.
#[derive(Debug)]
pub(crate) struct Doubled<S: Scheme> {
    /// The scheme whose error is doubled.
    inner: S,
    /// The profile the run started from.
    profile: Profile,
    /// The speed a.
    speed: f64,
    /// The averages with the doubled error.
    averages: Box<[f64]>,
}

impl<S: Scheme> Scheme for Doubled<S> {
    fn new(problem: &Problem<'_>) -> Self {
        let inner = S::new(problem);
        let averages: Box<[f64]> = problem.initial().averages().into();
        assert_eq!(inner.cell_averages().len(), averages.len(), "the inner scheme keeps the cells");
        Self { inner, profile: recognise(problem), speed: problem.speed(), averages }
    }

    fn advance_to(&mut self, time: f64) {
        assert!(time >= 0.0, "a run never goes back before time 0");
        self.inner.advance_to(time);
        let cells = CellCount::from_usize(self.averages.len());
        let exact = exact_cell_averages(self.profile, cells, self.speed * time);
        let averages = self.inner.cell_averages();
        assert_eq!(averages.len(), exact.len(), "the inner scheme keeps the cells");
        for ((doubled, average), truth) in self.averages.iter_mut().zip(averages).zip(&exact) {
            *doubled = truth + 2.0 * (average - truth);
        }
    }

    fn cell_averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        self.inner.cells_along(axis)
    }

    fn steps(&self) -> u32 {
        self.inner.steps()
    }

    fn wave_speed_max(&self) -> f64 {
        self.inner.wave_speed_max()
    }
}

#[cfg(test)]
mod tests {
    use super::{Central, Fromm, Minmod, VanLeer, slope};

    // Goal: each slope is symmetric in Δ⁻ and Δ⁺ and odd under negation, bit for bit, as the
    // mirror check needs, and the limiters lie in Sweby's region. Method: pairs of differences of
    // both signs and of mixed signs, with the exact values that the formulas give.
    #[test]
    fn the_slopes_are_symmetric_odd_and_limited() {
        let pairs = [(1.0, 3.0), (3.0, 1.0), (-1.0, -3.0), (1.0, -3.0), (0.0, 2.0), (0.75, 0.25)];
        for (behind, ahead) in pairs {
            let slopes = [
                slope::<Minmod>(behind, ahead),
                slope::<VanLeer>(behind, ahead),
                slope::<Central>(behind, ahead),
                slope::<Fromm>(behind, ahead),
            ];
            let swapped = [
                slope::<Minmod>(ahead, behind),
                slope::<VanLeer>(ahead, behind),
                slope::<Central>(ahead, behind),
                slope::<Fromm>(ahead, behind),
            ];
            let negated = [
                slope::<Minmod>(-behind, -ahead),
                slope::<VanLeer>(-behind, -ahead),
                slope::<Central>(-behind, -ahead),
                slope::<Fromm>(-behind, -ahead),
            ];
            for ((sigma, swap), negation) in slopes.iter().zip(swapped).zip(negated) {
                assert_eq!(sigma.to_bits(), swap.to_bits(), "symmetric at ({behind}, {ahead})");
                // Adding zero maps −0 to +0 and leaves every other value alone: a zero slope's
                // sign does not reach a face state.
                let odd = (0.0 - sigma).to_bits() == (0.0 + negation).to_bits();
                assert!(odd, "odd at ({behind}, {ahead})");
            }
            let smaller = if behind.abs() < ahead.abs() { behind.abs() } else { ahead.abs() };
            let bound = 2.0 * smaller;
            for sigma in &slopes[..3] {
                assert!(sigma * behind >= 0.0, "σ has the sign of Δ⁻ at ({behind}, {ahead})");
                assert!(sigma * ahead >= 0.0, "σ has the sign of Δ⁺ at ({behind}, {ahead})");
                assert!(sigma.abs() <= bound, "|σ| ≤ 2 min(|Δ⁻|, |Δ⁺|) at ({behind}, {ahead})");
            }
        }
        assert_eq!(slope::<Minmod>(1.0, 3.0).to_bits(), 1.0_f64.to_bits(), "minmod(1, 3) = 1");
        assert_eq!(slope::<VanLeer>(1.0, 3.0).to_bits(), 1.5_f64.to_bits(), "6/4 = 3/2");
        assert_eq!(slope::<Central>(1.0, 3.0).to_bits(), 2.0_f64.to_bits(), "min(2, 6, 2) = 2");
        assert_eq!(slope::<Fromm>(1.0, -3.0).to_bits(), (-1.0_f64).to_bits(), "(1 − 3)/2 = −1");
    }
}
