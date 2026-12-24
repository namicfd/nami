//! Schemes that prove the checks: sound ones that pass, and bad ones that each break one thing.
//!
//! All are [`Upwind`], donor cell with the LLF flux and forward Euler, the M0 combination, with
//! one [`Defect`] chosen by a marker type. Upwind on its own is the sound scheme; with
//! [`Defect::Shift`] it steps at ν = 1, where a step moves every average one whole cell, and
//! shortens only its last step. Each other defect is a bug that one check exists to catch.
//!
//! [`Exact`] returns the exact cell averages of the profile it starts from, which only
//! `reference` knows; with a [`Perturbation`] it is the known-order scheme, whose error falls
//! by a chosen factor per resolution.

use core::marker::PhantomData;
use core::sync::atomic::{AtomicU32, Ordering};

use base::index::CellCount;

use crate::advection::{
    Profile, RESOLUTIONS, RESOLUTIONS_ORDER_TWO, SETUPS, exact_cell_averages, initial,
};
use crate::contract::{Axis, Problem, Scheme};
use crate::thresholds::{
    COURANT_NUMBER, SMOOTH_CURVATURE_L1_NORM, SMOOTH_THIRD_DERIVATIVE_L1_NORM,
};

/// The most steps a run may take: far above the at most 143 of the reference runs
/// (⌈20 t N / 9⌉ at t = 1/4, N = 256).
const STEP_LIMIT: u32 = 1 << 20;

/// The fraction of every average that [`Defect::Leaks`] loses per step: the leak that
/// `crate::thresholds::CONSERVATION_CONSTANT` says is over 10⁸ times its bound.
const LEAK: f64 = 1.0e-6;

/// The perturbation unit of [`Defect::Nondeterministic`] and [`Defect::Alternating`], 2⁻⁶⁰: far
/// below the conservation and overshoot bounds of a run, far above the smallest normal `f64`.
const PERTURBATION: f64 = f64::EPSILON / 256.0;

/// Counts the schemes made with [`Defect::Nondeterministic`], so that each starts differently.
static INSTANCES: AtomicU32 = AtomicU32::new(0);

/// 0 and 1 in turn, for the schemes made with [`Defect::Alternating`]. One test alone makes them,
/// so that no other test's come between.
static ALTERNATION: AtomicU32 = AtomicU32::new(0);

/// What is wrong with an [`Upwind`] scheme, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Defect {
    /// Nothing: upwind at the problem's Courant number.
    Sound,
    /// Upwind at ν = 1, exact on whole cells: each step copies every average one cell on.
    Shift,
    /// Takes no step and leaves the averages; reports no wave speed.
    NoOp,
    /// Steps its clock, counts its steps and reports the wave-speed bound |a|, but leaves the
    /// averages: every generic check passes it, so only the checks against the exact solution
    /// catch it.
    CountingNoOp,
    /// Writes a NaN into the first cell after each step.
    ProducesNan,
    /// Loses 10⁻⁶ of every average each step.
    Leaks,
    /// Computes the flux for a < 0 as `a u_R`, for a > 0 by the LLF formula: equal in exact
    /// arithmetic, rounded differently.
    MirrorAsymmetric,
    /// Along z, writes the update as ū − λ F₊ + λ F₋, elsewhere as ū − λ (F₊ − F₋).
    AxisDependent,
    /// Ignores the problem's axis and runs along x whatever it is: its runs along y and z are
    /// its run along x, so only the cells it reports along each axis betray it.
    IgnoresAxis,
    /// Runs along y whatever the problem's axis: its run along x is its run along y, so only the
    /// cells it reports along each axis betray it, on the run along x.
    AlwaysAlongY,
    /// Adds k · 2⁻⁶⁰ to the first average, k the number of such schemes made before.
    Nondeterministic,
    /// Adds 2⁻⁶⁰ to the first average of every second such scheme made.
    Alternating,
    /// Steps at twice the problem's Courant number, so it takes half the required steps.
    LargeStep,
    /// Steps at 8/9 of the problem's Courant number, ν = 0.4 for 0.45, so it takes about 9/8 of
    /// the steps the plan's ν Δx / |a| gives.
    ShortStep,
    /// Lax–Wendroff: the LLF flux with the dissipation a² Δt / Δx in place of |a|, second
    /// order and not monotone, so it overshoots at the pulse's jumps.
    NonMonotone,
    /// Reports the wave-speed bound |a| / 2.
    SpeedUnderestimated,
    /// Moves the averages with the speed a / 2 and otherwise steps correctly.
    HalfSpeed,
    /// Moves the averages with the speed −a and otherwise steps correctly.
    Reversed,
    /// Adds upwind's numerical diffusion a second time: the LLF dissipation |a| (2 − ν) in
    /// place of |a|, so that D = (Δx/2)(s − |a| ν) doubles to |a| Δx (1 − ν). Still monotone at
    /// ν = 0.45, since s Δt/Δx = 0.70 ≤ 1.
    DoubleDiffusion,
    /// Fills the ghosts by copying the edge cells (zero gradient), so that the faces at x = 0
    /// and x = 1 get two different fluxes.
    ZeroGradientWrap,
    /// Shares one flux at x = 0, but reads the upwind cell one too far: ū_{N−2} for a > 0, ū₁
    /// for a < 0. It conserves mass, since the flux still telescopes.
    OffByOneWrap,
    /// Counts two steps for each step it takes, as if it counted the stages of a two-stage
    /// integrator.
    CountsStages,
    /// Counts one step more in a run whose first average is above the one N/2 cells on, and
    /// otherwise is upwind: its averages do not depend on where the data lies on the periodic
    /// grid, but its count does.
    CountsByPosition,
}

/// Chooses the defect of an [`Upwind`] scheme at compile time, since [`Scheme::new`] takes
/// only the problem.
pub(crate) trait Flaw {
    /// The defect.
    const DEFECT: Defect;
}

/// Marks [`Defect::Sound`].
#[derive(Debug)]
pub(crate) struct Sound;

impl Flaw for Sound {
    const DEFECT: Defect = Defect::Sound;
}

/// Marks [`Defect::Shift`].
#[derive(Debug)]
pub(crate) struct Shift;

impl Flaw for Shift {
    const DEFECT: Defect = Defect::Shift;
}

/// Marks [`Defect::NoOp`].
#[derive(Debug)]
pub(crate) struct NoOp;

impl Flaw for NoOp {
    const DEFECT: Defect = Defect::NoOp;
}

/// Marks [`Defect::CountingNoOp`].
#[derive(Debug)]
pub(crate) struct CountingNoOp;

impl Flaw for CountingNoOp {
    const DEFECT: Defect = Defect::CountingNoOp;
}

/// Marks [`Defect::ProducesNan`].
#[derive(Debug)]
pub(crate) struct ProducesNan;

impl Flaw for ProducesNan {
    const DEFECT: Defect = Defect::ProducesNan;
}

/// Marks [`Defect::Leaks`].
#[derive(Debug)]
pub(crate) struct Leaks;

impl Flaw for Leaks {
    const DEFECT: Defect = Defect::Leaks;
}

/// Marks [`Defect::MirrorAsymmetric`].
#[derive(Debug)]
pub(crate) struct MirrorAsymmetric;

impl Flaw for MirrorAsymmetric {
    const DEFECT: Defect = Defect::MirrorAsymmetric;
}

/// Marks [`Defect::AxisDependent`].
#[derive(Debug)]
pub(crate) struct AxisDependent;

impl Flaw for AxisDependent {
    const DEFECT: Defect = Defect::AxisDependent;
}

/// Marks [`Defect::IgnoresAxis`].
#[derive(Debug)]
pub(crate) struct IgnoresAxis;

impl Flaw for IgnoresAxis {
    const DEFECT: Defect = Defect::IgnoresAxis;
}

/// Marks [`Defect::AlwaysAlongY`].
#[derive(Debug)]
pub(crate) struct AlwaysAlongY;

impl Flaw for AlwaysAlongY {
    const DEFECT: Defect = Defect::AlwaysAlongY;
}

/// Marks [`Defect::Nondeterministic`].
#[derive(Debug)]
pub(crate) struct Nondeterministic;

impl Flaw for Nondeterministic {
    const DEFECT: Defect = Defect::Nondeterministic;
}

/// Marks [`Defect::Alternating`].
#[derive(Debug)]
pub(crate) struct Alternating;

impl Flaw for Alternating {
    const DEFECT: Defect = Defect::Alternating;
}

/// Marks [`Defect::LargeStep`].
#[derive(Debug)]
pub(crate) struct LargeStep;

impl Flaw for LargeStep {
    const DEFECT: Defect = Defect::LargeStep;
}

/// Marks [`Defect::ShortStep`].
#[derive(Debug)]
pub(crate) struct ShortStep;

impl Flaw for ShortStep {
    const DEFECT: Defect = Defect::ShortStep;
}

/// Marks [`Defect::NonMonotone`].
#[derive(Debug)]
pub(crate) struct NonMonotone;

impl Flaw for NonMonotone {
    const DEFECT: Defect = Defect::NonMonotone;
}

/// Marks [`Defect::SpeedUnderestimated`].
#[derive(Debug)]
pub(crate) struct SpeedUnderestimated;

impl Flaw for SpeedUnderestimated {
    const DEFECT: Defect = Defect::SpeedUnderestimated;
}

/// Marks [`Defect::HalfSpeed`].
#[derive(Debug)]
pub(crate) struct HalfSpeed;

impl Flaw for HalfSpeed {
    const DEFECT: Defect = Defect::HalfSpeed;
}

/// Marks [`Defect::Reversed`].
#[derive(Debug)]
pub(crate) struct Reversed;

impl Flaw for Reversed {
    const DEFECT: Defect = Defect::Reversed;
}

/// Marks [`Defect::DoubleDiffusion`].
#[derive(Debug)]
pub(crate) struct DoubleDiffusion;

impl Flaw for DoubleDiffusion {
    const DEFECT: Defect = Defect::DoubleDiffusion;
}

/// Marks [`Defect::ZeroGradientWrap`].
#[derive(Debug)]
pub(crate) struct ZeroGradientWrap;

impl Flaw for ZeroGradientWrap {
    const DEFECT: Defect = Defect::ZeroGradientWrap;
}

/// Marks [`Defect::OffByOneWrap`].
#[derive(Debug)]
pub(crate) struct OffByOneWrap;

impl Flaw for OffByOneWrap {
    const DEFECT: Defect = Defect::OffByOneWrap;
}

/// Marks [`Defect::CountsStages`].
#[derive(Debug)]
pub(crate) struct CountsStages;

impl Flaw for CountsStages {
    const DEFECT: Defect = Defect::CountsStages;
}

/// Marks [`Defect::CountsByPosition`].
#[derive(Debug)]
pub(crate) struct CountsByPosition;

impl Flaw for CountsByPosition {
    const DEFECT: Defect = Defect::CountsByPosition;
}

/// Whether a step is a whole step or the shortened last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepLength {
    /// The full step ν Δx / |a|.
    Whole,
    /// Shorter, to end exactly at the requested time.
    Shortened,
}

/// Donor cell with the LLF flux and forward Euler on a periodic row, with one defect.
#[derive(Debug)]
pub(crate) struct Upwind<F: Flaw> {
    /// The cell averages, cell i at position i.
    averages: Box<[f64]>,
    /// The face fluxes of the current step: face i is the left face of cell i.
    fluxes: Box<[f64]>,
    /// The flux at the right face of the last cell, which is `fluxes[0]` unless the defect
    /// gives the faces at x = 0 and x = 1 different fluxes.
    flux_end: f64,
    /// The speed a.
    speed: f64,
    /// The Courant number the scheme steps at.
    courant: f64,
    /// The axis the scheme runs along: the problem's, but x for [`Defect::IgnoresAxis`] and y
    /// for [`Defect::AlwaysAlongY`].
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The wave-speed bound of the last step.
    wave_speed: f64,
    /// The defect.
    flaw: PhantomData<F>,
}

impl<F: Flaw> Scheme for Upwind<F> {
    fn new(problem: &Problem<'_>) -> Self {
        let mut averages: Box<[f64]> = problem.initial().averages().into();
        if F::DEFECT == Defect::Nondeterministic {
            let instance = INSTANCES.fetch_add(1, Ordering::Relaxed);
            averages[0] += f64::from(instance) * PERTURBATION;
        }
        if F::DEFECT == Defect::Alternating {
            let turn = ALTERNATION.fetch_xor(1, Ordering::Relaxed);
            averages[0] += f64::from(turn) * PERTURBATION;
        }
        let courant = if F::DEFECT == Defect::Shift {
            1.0
        } else if F::DEFECT == Defect::LargeStep {
            2.0 * problem.courant()
        } else if F::DEFECT == Defect::ShortStep {
            8.0 / 9.0 * problem.courant()
        } else {
            problem.courant()
        };
        assert!(courant <= 1.0, "upwind is stable for ν ≤ 1");
        let fluxes = vec![0.0; averages.len()].into_boxed_slice();
        assert_eq!(fluxes.len(), averages.len(), "a periodic row has one face per cell");
        let speed = problem.speed();
        let axis = if F::DEFECT == Defect::IgnoresAxis {
            Axis::AlongX
        } else if F::DEFECT == Defect::AlwaysAlongY {
            Axis::AlongY
        } else {
            problem.axis()
        };
        Self {
            averages,
            fluxes,
            flux_end: 0.0,
            speed,
            courant,
            axis,
            time: 0.0,
            steps: 0,
            wave_speed: 0.0,
            flaw: PhantomData,
        }
    }

    fn advance_to(&mut self, time: f64) {
        assert!(time >= self.time, "a scheme never goes back in time");
        if F::DEFECT == Defect::NoOp {
            return;
        }
        let cells = f64::from(u32::try_from(self.averages.len()).expect("cells fit in u32"));
        let step_whole = self.courant / (cells * self.speed.abs());
        for _ in 0..STEP_LIMIT {
            if self.time >= time {
                break;
            }
            let remaining = time - self.time;
            if remaining <= step_whole {
                self.step(remaining, StepLength::Shortened);
                self.time = time;
            } else {
                self.step(step_whole, StepLength::Whole);
                self.time += step_whole;
            }
        }
        assert_eq!(self.time.to_bits(), time.to_bits(), "the run ends exactly at the time");
    }

    fn cell_averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(&self.averages, self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn wave_speed_max(&self) -> f64 {
        self.wave_speed
    }
}

impl<F: Flaw> Upwind<F> {
    /// One forward-Euler step of length `step`.
    fn step(&mut self, step: f64, length: StepLength) {
        assert!(step > 0.0, "a step moves time forward");
        assert!(self.steps < STEP_LIMIT, "a run takes at most STEP_LIMIT steps");
        let first = self.steps == 0;
        self.steps += if F::DEFECT == Defect::CountsStages { 2 } else { 1 };
        if F::DEFECT == Defect::CountsByPosition && first {
            let half = self.averages.len().div_euclid(2);
            self.steps += u32::from(self.averages[0] > self.averages[half]);
        }
        self.wave_speed = if F::DEFECT == Defect::SpeedUnderestimated {
            self.speed.abs() / 2.0
        } else {
            self.speed.abs()
        };
        if F::DEFECT == Defect::CountingNoOp {
            return;
        }
        if F::DEFECT == Defect::Shift && length == StepLength::Whole {
            if self.speed > 0.0 {
                self.averages.rotate_right(1);
            } else {
                self.averages.rotate_left(1);
            }
            return;
        }
        let cells = self.averages.len();
        let ratio = step * f64::from(u32::try_from(cells).expect("cells fit in u32"));
        self.compute_fluxes(ratio);
        for cell in 0..cells {
            let flux_left = self.fluxes[cell];
            let flux_right = if cell + 1 == cells { self.flux_end } else { self.fluxes[cell + 1] };
            let average = self.averages[cell];
            self.averages[cell] = if F::DEFECT == Defect::AxisDependent && self.axis == Axis::AlongZ
            {
                average - ratio * flux_right + ratio * flux_left
            } else {
                average - ratio * (flux_right - flux_left)
            };
            if F::DEFECT == Defect::Leaks {
                self.averages[cell] *= 1.0 - LEAK;
            }
        }
        if F::DEFECT == Defect::ProducesNan {
            self.averages[0] = f64::NAN;
        }
    }

    /// The LLF flux `F = ½ (a u_L + a u_R) − ½ s (u_R − u_L)` at every face, with s = |a|, or
    /// as the defect changes it; `ratio` is Δt / Δx.
    fn compute_fluxes(&mut self, ratio: f64) {
        assert!(ratio > 0.0, "the step is positive");
        let cells = self.averages.len();
        let speed = if F::DEFECT == Defect::HalfSpeed {
            self.speed / 2.0
        } else if F::DEFECT == Defect::Reversed {
            -self.speed
        } else {
            self.speed
        };
        assert_eq!(self.fluxes.len(), cells, "a periodic row has one face per cell");
        let dissipation = if F::DEFECT == Defect::NonMonotone {
            speed * speed * ratio
        } else if F::DEFECT == Defect::DoubleDiffusion {
            speed.abs() * (2.0 - speed.abs() * ratio)
        } else {
            speed.abs()
        };
        let flux = |left: f64, right: f64| {
            if F::DEFECT == Defect::MirrorAsymmetric && speed < 0.0 {
                speed * right
            } else {
                f64::midpoint(speed * left, speed * right) - 0.5 * dissipation * (right - left)
            }
        };
        for face in 0..cells {
            let left = self.averages[(face + cells - 1).rem_euclid(cells)];
            let right = self.averages[face];
            self.fluxes[face] = flux(left, right);
        }
        assert!(self.averages.len() >= 3, "the wraps read three cells");
        let (first, last) = (self.averages[0], self.averages[cells - 1]);
        self.flux_end = self.fluxes[0];
        if F::DEFECT == Defect::ZeroGradientWrap {
            self.fluxes[0] = flux(first, first);
            self.flux_end = flux(last, last);
        }
        if F::DEFECT == Defect::OffByOneWrap {
            self.fluxes[0] = if speed > 0.0 {
                flux(self.averages[cells - 2], first)
            } else {
                flux(last, self.averages[1])
            };
            self.flux_end = self.fluxes[0];
        }
    }
}

/// The cells along `axis` of a row of `averages` that lies along `along`: one per average along
/// it, one along each other axis.
pub(crate) fn cells_along(averages: &[f64], along: Axis, axis: Axis) -> CellCount {
    let cells = CellCount::from_usize(averages.len());
    assert!(cells.value() > 0, "a row has at least one cell");
    if axis == along { cells } else { CellCount::new(1) }
}

/// The error the known-order scheme adds: none, or c q^k g at the k-th resolution of the runs
/// of its formal order (the plan's known-order scheme).
pub(crate) trait Perturbation {
    /// The factor q by which the error falls per resolution, or none for the exact scheme.
    const FACTOR: Option<f64>;
    /// The formal order whose resolutions and leading error term the perturbation follows.
    const FORMAL_ORDER: u8;
}

/// The exact scheme: no error at all.
#[derive(Debug)]
pub(crate) struct Unperturbed;

impl Perturbation for Unperturbed {
    const FACTOR: Option<f64> = None;
    const FORMAL_ORDER: u8 = 1;
}

/// An error that halves with Δx, as first order's does: q = ½.
#[derive(Debug)]
pub(crate) struct HalvingError;

impl Perturbation for HalvingError {
    const FACTOR: Option<f64> = Some(0.5);
    const FORMAL_ORDER: u8 = 1;
}

/// An error that falls by q = 0.6 per resolution, order log₂(5/3) ≈ 0.74, below 1 − δ.
#[derive(Debug)]
pub(crate) struct SlowError;

impl Perturbation for SlowError {
    const FACTOR: Option<f64> = Some(0.6);
    const FORMAL_ORDER: u8 = 1;
}

/// An error that quarters with Δx, as second order's does: q = ¼.
#[derive(Debug)]
pub(crate) struct QuarteringError;

impl Perturbation for QuarteringError {
    const FACTOR: Option<f64> = Some(0.25);
    const FORMAL_ORDER: u8 = 2;
}

/// An error that falls by q = 0.3 per resolution, order log₂(10/3) ≈ 1.74, below 2 − δ for
/// both shortfalls of order 2, 0.1 and 0.2.
#[derive(Debug)]
pub(crate) struct ThreeTenthsError;

impl Perturbation for ThreeTenthsError {
    const FACTOR: Option<f64> = Some(0.3);
    const FORMAL_ORDER: u8 = 2;
}

/// The exact solution as a scheme: it steps its clock like upwind, so that its step count is
/// right, and returns the exact cell averages of its profile, plus the perturbation `P`.
///
/// It recognises its profile by comparing the initial averages bitwise with those of every
/// setup of `crate::advection`, unmoved or moved by N/2 cells, so it runs only those.
#[derive(Debug)]
pub(crate) struct Exact<P: Perturbation> {
    /// The profile the run started from.
    profile: Profile,
    /// The cell averages at the time reached.
    averages: Box<[f64]>,
    /// The speed a.
    speed: f64,
    /// The Courant number of the clock's steps.
    courant: f64,
    /// The axis the problem lies along.
    axis: Axis,
    /// The time reached.
    time: f64,
    /// The steps taken.
    steps: u32,
    /// The perturbation.
    perturbation: PhantomData<P>,
}

/// The profile that `problem` starts from: one of the setups of `crate::advection`, unmoved or
/// moved by N/2 cells, recognised by comparing its initial averages bitwise.
pub(crate) fn recognise(problem: &Problem<'_>) -> Profile {
    let averages = problem.initial().averages();
    let cells = problem.cells().value();
    let rotations = [0, cells.div_euclid(2)];
    let candidates = SETUPS
        .iter()
        .flat_map(|setup| rotations.map(|rotation| Profile { shape: setup.shape, rotation }));
    let found = candidates.into_iter().find(|candidate| {
        let moved = initial(*candidate, cells);
        let bits = moved.averages().iter().map(|average| average.to_bits());
        bits.eq(averages.iter().map(|average| average.to_bits()))
    });
    let profile = found.expect("the scheme runs only the profiles of reference");
    assert!(profile.rotation < cells, "a recognised rotation lies below the cell count");
    profile
}

impl<P: Perturbation> Scheme for Exact<P> {
    fn new(problem: &Problem<'_>) -> Self {
        let averages: Box<[f64]> = problem.initial().averages().into();
        let profile = recognise(problem);
        assert!(problem.courant() <= 1.0, "the clock steps at ν ≤ 1");
        Self {
            profile,
            averages,
            speed: problem.speed(),
            courant: problem.courant(),
            axis: problem.axis(),
            time: 0.0,
            steps: 0,
            perturbation: PhantomData,
        }
    }

    fn advance_to(&mut self, time: f64) {
        assert!(time >= self.time, "a scheme never goes back in time");
        let cells = CellCount::from_usize(self.averages.len());
        let step_whole = self.courant / (f64::from(cells.value()) * self.speed.abs());
        for _ in 0..STEP_LIMIT {
            if self.time >= time {
                break;
            }
            self.steps += 1;
            let remaining = time - self.time;
            self.time = if remaining <= step_whole { time } else { self.time + step_whole };
        }
        assert_eq!(self.time.to_bits(), time.to_bits(), "the run ends exactly at the time");
        self.averages = exact_cell_averages(self.profile, cells, self.speed * time);
        if let Some(factor) = P::FACTOR {
            self.perturb(factor);
        }
    }

    fn cell_averages(&self) -> &[f64] {
        &self.averages
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(&self.averages, self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn wave_speed_max(&self) -> f64 {
        self.speed.abs()
    }
}

impl<P: Perturbation> Exact<P> {
    /// Adds c q^k g, with g = (−1)^i, so ‖g‖₁ = 1 and Σ g = 0, and k the index of N in the
    /// resolutions of the formal order's runs. At the coarsest of them, c is the leading error
    /// term: of upwind, t D ‖u₀″‖₁, for order 1, so that with q = ½ the error stays at 1/1.5 of
    /// the ceiling; of Fromm with SSP-RK3, t ‖u₀‴‖₁ Δx² / 12, for order 2, below every limiter's
    /// ceiling (`crate::thresholds::FROMM_ERROR_COEFFICIENT_SSP_RK3`).
    fn perturb(&mut self, factor: f64) {
        let cells = CellCount::from_usize(self.averages.len()).value();
        let (resolutions, mut size) = match P::FORMAL_ORDER {
            1 => {
                let coarsest = f64::from(RESOLUTIONS[0]);
                let diffusion = self.speed.abs() / coarsest * (1.0 - COURANT_NUMBER) / 2.0;
                (RESOLUTIONS, self.time * diffusion * SMOOTH_CURVATURE_L1_NORM)
            }
            2 => {
                let spacing = 1.0 / f64::from(RESOLUTIONS_ORDER_TWO[0]);
                let term = self.time * SMOOTH_THIRD_DERIVATIVE_L1_NORM / 12.0;
                (RESOLUTIONS_ORDER_TWO, term * self.speed.abs() * spacing * spacing)
            }
            other => unreachable!("no known-order scheme of order {other}"),
        };
        let position = resolutions.iter().position(|resolution| *resolution == cells);
        let level = position.expect("the known-order scheme runs at its order's resolutions");
        for _ in 0..level {
            size *= factor;
        }
        assert!(size > 0.0, "the perturbation is positive");
        for (cell, average) in self.averages.iter_mut().enumerate() {
            *average += if cell.is_multiple_of(2) { size } else { -size };
        }
    }
}
