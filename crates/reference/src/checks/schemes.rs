//! Schemes that prove the checks: sound ones that pass, and bad ones that each break one thing.
//!
//! All are [`Upwind`], donor cell with the LLF flux and forward Euler, the M0 combination, with
//! one [`Defect`] chosen by a marker type. Upwind on its own is the sound scheme; with
//! [`Defect::Shift`] it steps at ν = 1, where a step moves every average one whole cell, and
//! shortens only its last step. Each other defect is a bug that one check exists to catch.

use core::marker::PhantomData;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::contract::{Axis, Problem, Scheme};

/// The most steps a run may take: far above the at most 86 of the reference runs
/// (⌈20 t N / 9⌉ at t = 0.3, N = 128).
const STEP_LIMIT: u32 = 1 << 20;

/// The fraction of every average that [`Defect::Leaks`] loses per step: the leak that
/// `crate::thresholds::CONSERVATION_CONSTANT` says is over 10⁸ times its bound.
const LEAK: f64 = 1.0e-6;

/// The perturbation unit of [`Defect::Nondeterministic`], 2⁻⁶⁰: far below the conservation and
/// overshoot bounds of a run, far above the smallest normal `f64`.
const PERTURBATION: f64 = f64::EPSILON / 256.0;

/// Counts the schemes made with [`Defect::Nondeterministic`], so that each starts differently.
static INSTANCES: AtomicU32 = AtomicU32::new(0);

/// What is wrong with an [`Upwind`] scheme, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Defect {
    /// Nothing: upwind at the problem's Courant number.
    Sound,
    /// Upwind at ν = 1, exact on whole cells: each step copies every average one cell on.
    Shift,
    /// Takes no step and leaves the averages; reports no wave speed.
    NoOp,
    /// Writes a NaN into the first cell after each step.
    ProducesNan,
    /// Loses 10⁻⁶ of every average each step.
    Leaks,
    /// Computes the flux for a < 0 as `a u_R`, for a > 0 by the LLF formula: equal in exact
    /// arithmetic, rounded differently.
    MirrorAsymmetric,
    /// Along z, writes the update as ū − λ F₊ + λ F₋, elsewhere as ū − λ (F₊ − F₋).
    AxisDependent,
    /// Adds k · 2⁻⁶⁰ to the first average, k the number of such schemes made before.
    Nondeterministic,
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
    /// Counts two steps for each step it takes, as if it counted the stages of a two-stage
    /// integrator.
    CountsStages,
}

/// Chooses the defect of an [`Upwind`] scheme at compile time, since [`Scheme::new`] takes
/// only the problem.
pub(crate) trait Flaw {
    /// The defect.
    const DEFECT: Defect;
}

/// Declares a marker type for each defect.
macro_rules! flaws {
    ($($marker:ident => $defect:ident,)*) => {
        $(
            #[doc = concat!("Marks [`Defect::", stringify!($defect), "`].")]
            #[derive(Debug)]
            pub(crate) struct $marker;
            impl Flaw for $marker {
                const DEFECT: Defect = Defect::$defect;
            }
        )*
    };
}

flaws! {
    Sound => Sound,
    Shift => Shift,
    NoOp => NoOp,
    ProducesNan => ProducesNan,
    Leaks => Leaks,
    MirrorAsymmetric => MirrorAsymmetric,
    AxisDependent => AxisDependent,
    Nondeterministic => Nondeterministic,
    LargeStep => LargeStep,
    ShortStep => ShortStep,
    NonMonotone => NonMonotone,
    SpeedUnderestimated => SpeedUnderestimated,
    CountsStages => CountsStages,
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
    /// The speed a.
    speed: f64,
    /// The Courant number the scheme steps at.
    courant: f64,
    /// The axis the problem lies along.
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
        let (speed, axis) = (problem.speed(), problem.axis());
        Self {
            averages,
            fluxes,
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
        self.steps += if F::DEFECT == Defect::CountsStages { 2 } else { 1 };
        self.wave_speed = if F::DEFECT == Defect::SpeedUnderestimated {
            self.speed.abs() / 2.0
        } else {
            self.speed.abs()
        };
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
            let (flux_left, flux_right) =
                (self.fluxes[cell], self.fluxes[(cell + 1).rem_euclid(cells)]);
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
        let speed = self.speed;
        assert_eq!(self.fluxes.len(), cells, "a periodic row has one face per cell");
        let dissipation =
            if F::DEFECT == Defect::NonMonotone { speed * speed * ratio } else { speed.abs() };
        for face in 0..cells {
            let left = self.averages[(face + cells - 1).rem_euclid(cells)];
            let right = self.averages[face];
            self.fluxes[face] = if F::DEFECT == Defect::MirrorAsymmetric && speed < 0.0 {
                speed * right
            } else {
                f64::midpoint(speed * left, speed * right) - 0.5 * dissipation * (right - left)
            };
        }
    }
}
