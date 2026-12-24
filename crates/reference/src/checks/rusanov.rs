//! Rusanov's scheme for the Euler equations, the positive control of the Euler checks, and bad
//! variants that each break one thing (the M2 plan, `m2-reference-contract`, Controls, and
//! `m2-reference-riemann`).
//!
//! [`Rusanov`] is donor cell with forward Euler and the flux
//! ½ (F(`U_L`) + F(`U_R`)) − ½ s (`U_R` − `U_L`) at the speed s = max(|`u_L`| + `c_L`,
//! |`u_R`| + `c_R`) of each face, written here from the equations (Rusanov 1961; FVM §12.5),
//! independently of `kernels`. Each step is ν Δx / max(|ū| + c) of the state it starts from, the
//! last shortened to end exactly at the time asked for. For ν ≤ 1 the new average is a convex
//! combination of the old one and of states U ± F(U)/s, each of which is admissible when s is at
//! least |u| + c, so ρ and p stay positive.
//!
//! It works in the face frame: the rows are the density, the normal and the two transverse
//! momenta, and the energy. Each formula is written so that negating the normal velocity and
//! swapping the sides of a face negates every flux but the normal momentum's, bit for bit, as the
//! mirror check needs. One [`Defect`], chosen by a marker type, makes it a bad scheme that one
//! check exists to catch.

use core::marker::PhantomData;

use base::index::CellCount;

use super::euler::square_root;
use super::schemes::cells_along;
use crate::contract::{
    Axis, Boundary, EulerProblem, EulerScheme, EulerVariable, largest_magnitude,
};

/// What is wrong with a [`Rusanov`] scheme, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Defect {
    /// Nothing: Rusanov's scheme at the problem's Courant number.
    Sound,
    /// Takes the flux (`U_L` − `U_R`)(½ s + (`u_L` + `u_R`)/8) in place of Rusanov's. Swapping
    /// the states negates it, so its run of the reflected data is its run reflected, bit for bit:
    /// it reflects without negating the normal velocity, which Euler's mirror check must fail. It
    /// is conservative but not consistent (F(U, U) = 0). Its update is a convex combination of
    /// neighbouring averages, as the factor lies in [¼ s, ¾ s], so every state stays admissible.
    ReflectsWithoutNegating,
    /// Takes the momentum along x as the normal one along every axis.
    IgnoresFrame,
    /// Reports the wave-speed bound max |ū|, without the sound speed, and steps correctly.
    SpeedWithoutSound,
    /// Steps at twice the problem's Courant number, ν = 0.9 for 0.45, still stable.
    LargeStep,
    /// Updates ρ, u, v, w and p in the quasi-linear form of the equations in those variables
    /// ([`primitive_change`]), not in flux-difference form.
    PrimitiveUpdate,
    /// Negates the energy of the first cell after each step, so that its pressure is negative.
    NegativePressure,
    /// Writes a NaN into the density of the first cell after each step.
    ProducesNan,
    /// Takes the gas for one of γ = 5/3, whatever the problem's. It reads the same averages as a
    /// 5/3 gas and gives that gas's flux and step, so it is a sound scheme of another gas.
    WrongGas,
    /// Counts its steps and moves its clock, and leaves the averages as they are.
    KeepsAverages,
}

/// Chooses the defect of a [`Rusanov`] scheme at compile time, since [`EulerScheme::new`] takes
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

/// Marks [`Defect::ReflectsWithoutNegating`].
#[derive(Debug)]
pub(crate) struct ReflectsWithoutNegating;

impl Flaw for ReflectsWithoutNegating {
    const DEFECT: Defect = Defect::ReflectsWithoutNegating;
}

/// Marks [`Defect::IgnoresFrame`].
#[derive(Debug)]
pub(crate) struct IgnoresFrame;

impl Flaw for IgnoresFrame {
    const DEFECT: Defect = Defect::IgnoresFrame;
}

/// Marks [`Defect::SpeedWithoutSound`].
#[derive(Debug)]
pub(crate) struct SpeedWithoutSound;

impl Flaw for SpeedWithoutSound {
    const DEFECT: Defect = Defect::SpeedWithoutSound;
}

/// Marks [`Defect::LargeStep`].
#[derive(Debug)]
pub(crate) struct LargeStep;

impl Flaw for LargeStep {
    const DEFECT: Defect = Defect::LargeStep;
}

/// Marks [`Defect::PrimitiveUpdate`].
#[derive(Debug)]
pub(crate) struct PrimitiveUpdate;

impl Flaw for PrimitiveUpdate {
    const DEFECT: Defect = Defect::PrimitiveUpdate;
}

/// Marks [`Defect::NegativePressure`].
#[derive(Debug)]
pub(crate) struct NegativePressure;

impl Flaw for NegativePressure {
    const DEFECT: Defect = Defect::NegativePressure;
}

/// Marks [`Defect::ProducesNan`].
#[derive(Debug)]
pub(crate) struct ProducesNan;

impl Flaw for ProducesNan {
    const DEFECT: Defect = Defect::ProducesNan;
}

/// Marks [`Defect::WrongGas`].
#[derive(Debug)]
pub(crate) struct WrongGas;

impl Flaw for WrongGas {
    const DEFECT: Defect = Defect::WrongGas;
}

/// Marks [`Defect::KeepsAverages`].
#[derive(Debug)]
pub(crate) struct KeepsAverages;

impl Flaw for KeepsAverages {
    const DEFECT: Defect = Defect::KeepsAverages;
}

/// One cell's state in the face frame.
#[derive(Clone, Copy, Debug)]
struct State {
    /// The averages ρ, ρu, ρv, ρw and E, with u the normal velocity.
    conserved: [f64; 5],
    /// The variables ρ, u, v, w and p.
    primitive: [f64; 5],
    /// The sound speed c = √(γp/ρ).
    sound: f64,
}

impl State {
    /// The state of the averages `conserved`, asserting ρ > 0 and p > 0.
    fn new(conserved: [f64; 5], gamma: f64) -> Self {
        let [density, normal, along, across, energy] = conserved;
        assert!(density > 0.0, "the scheme steps from positive densities, not {density}");
        let (u, second, third) = (normal / density, along / density, across / density);
        let internal = energy - 0.5 * density * (u * u + second * second + third * third);
        let pressure = (gamma - 1.0) * internal;
        assert!(pressure > 0.0, "the scheme steps from positive pressures, not {pressure}");
        let sound = square_root(gamma * pressure / density);
        Self { conserved, primitive: [density, u, second, third, pressure], sound }
    }

    /// The signal speed |u| + c.
    fn speed(&self) -> f64 {
        let [_, u, ..] = self.primitive;
        let speed = u.abs() + self.sound;
        assert!(speed > 0.0, "an admissible state has a sound speed");
        speed
    }

    /// The physical flux u U + p (0, 1, 0, 0, u).
    fn flux(&self) -> [f64; 5] {
        let [_, u, _, _, pressure] = self.primitive;
        assert!(pressure > 0.0, "a state has a positive pressure, not {pressure}");
        let mut flux = self.conserved.map(|average| u * average);
        flux[1] += pressure;
        flux[4] += u * pressure;
        assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
        flux
    }
}

/// Rusanov's scheme for the Euler equations, with the defect `F`.
#[derive(Debug)]
pub(crate) struct Rusanov<F> {
    /// The averages of the five variables in the face frame, with one ghost cell at each end.
    padded: [Box<[f64]>; 5],
    /// The variable that each row holds.
    frame: [EulerVariable; 5],
    /// The boundary at both ends.
    boundary: Boundary,
    /// The ratio of specific heats γ.
    gamma: f64,
    /// The Courant number the scheme steps at.
    courant: f64,
    /// The axis the row lies along.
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

impl<F: Flaw> EulerScheme for Rusanov<F> {
    fn new(problem: &EulerProblem<'_>) -> Self {
        let turned = F::DEFECT != Defect::IgnoresFrame;
        let frame = EulerVariable::in_frame(if turned { problem.axis() } else { Axis::AlongX });
        let padded = frame.map(|variable| {
            let mut row = vec![0.0; problem.cells().to_usize() + 2];
            let interior = 1..=problem.cells().to_usize();
            row[interior].copy_from_slice(problem.initial().averages(variable));
            row.into_boxed_slice()
        });
        let factor = if F::DEFECT == Defect::LargeStep { 2.0 } else { 1.0 };
        let courant = factor * problem.courant();
        assert!(courant <= 1.0, "Rusanov's scheme is stable for ν ≤ 1");
        assert!(problem.cells().value() >= 3, "a row reads three cells per update");
        Self {
            padded,
            frame,
            boundary: problem.boundary(),
            gamma: if F::DEFECT == Defect::WrongGas { 5.0 / 3.0 } else { problem.gamma() },
            courant,
            axis: problem.axis(),
            time: 0.0,
            steps: 0,
            wave_speed: 0.0,
            flaw: PhantomData,
        }
    }

    fn step_toward(&mut self, time: f64) {
        assert!(time > self.time, "a step is taken toward a later time");
        for row in &mut self.padded {
            self.boundary.fill_ghosts(row, CellCount::new(1));
        }
        let states: Box<[State]> = (0..self.padded[0].len())
            .map(|cell| State::new(self.padded.each_ref().map(|row| row[cell]), self.gamma))
            .collect();
        let speeds: Box<[f64]> = states.iter().map(State::speed).collect();
        let speed = largest_magnitude(&speeds);
        assert!(speed > 0.0, "a gas has a sound speed, so its step is finite");
        let cells = f64::from(u32::try_from(states.len() - 2).expect("cells fit in u32"));
        let full = self.courant / (cells * speed);
        let remaining = time - self.time;
        let last = remaining <= full;
        let step = if last { remaining } else { full };
        if F::DEFECT == Defect::PrimitiveUpdate {
            self.update_primitive(&states, step * cells);
        } else {
            self.update(&states, step * cells);
        }
        self.time = if last { time } else { self.time + step };
        self.steps += 1;
        self.wave_speed = if F::DEFECT == Defect::SpeedWithoutSound {
            let normal: Box<[f64]> = states.iter().map(|state| state.primitive[1]).collect();
            largest_magnitude(&normal)
        } else {
            speed
        };
        match F::DEFECT {
            Defect::NegativePressure => self.padded[4][1] = -self.padded[4][1],
            Defect::ProducesNan => self.padded[0][1] = f64::NAN,
            Defect::Sound
            | Defect::ReflectsWithoutNegating
            | Defect::IgnoresFrame
            | Defect::SpeedWithoutSound
            | Defect::LargeStep
            | Defect::PrimitiveUpdate
            | Defect::WrongGas
            | Defect::KeepsAverages => {}
        }
    }

    fn cell_averages(&self, variable: EulerVariable) -> &[f64] {
        let found = self.frame.iter().zip(&self.padded).find(|(held, _)| **held == variable);
        let (_, row) = found.expect("the frame holds every variable");
        assert!(row.len() >= 5, "a row holds three cells and two ghosts");
        assert_eq!(row.len(), self.padded[0].len(), "every variable has the same cells");
        &row[1..row.len() - 1]
    }

    fn cells_along(&self, axis: Axis) -> CellCount {
        cells_along(self.cell_averages(EulerVariable::Density), self.axis, axis)
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn time(&self) -> f64 {
        self.time
    }

    fn wave_speed_max(&self) -> f64 {
        self.wave_speed
    }
}

impl<F: Flaw> Rusanov<F> {
    /// One forward-Euler step in flux-difference form from `states`, the ghost cells included,
    /// with `ratio` = Δt / Δx, or none for [`Defect::KeepsAverages`].
    fn update(&mut self, states: &[State], ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        if F::DEFECT == Defect::KeepsAverages {
            return;
        }
        let fluxes: Box<[[f64; 5]]> = states
            .windows(2)
            .map(|pair| {
                assert_eq!(pair.len(), 2, "a face has two sides");
                let face = Face { left: pair[0], right: pair[1] };
                if F::DEFECT == Defect::ReflectsWithoutNegating {
                    face.antisymmetric_flux()
                } else {
                    face.rusanov_flux()
                }
            })
            .collect();
        assert_eq!(fluxes.len(), states.len() - 1, "each interior face has one flux");
        for (variable, row) in self.padded.iter_mut().enumerate() {
            for cell in 1..states.len() - 1 {
                row[cell] -= ratio * (fluxes[cell][variable] - fluxes[cell - 1][variable]);
            }
        }
    }

    /// One forward-Euler step of the primitive variables ([`Defect::PrimitiveUpdate`]).
    fn update_primitive(&mut self, states: &[State], ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        assert_eq!(states.len(), self.padded[0].len(), "every cell has a state");
        for cell in 1..states.len() - 1 {
            let change = primitive_change(&states[cell - 1..=cell + 1], self.gamma);
            let mut after = states[cell].primitive;
            for (value, rate) in after.iter_mut().zip(change) {
                *value += ratio * rate;
            }
            let [density, u, second, third, pressure] = after;
            let kinetic = 0.5 * density * (u * u + second * second + third * third);
            let energy = pressure / (self.gamma - 1.0) + kinetic;
            let conserved = [density, density * u, density * second, density * third, energy];
            for (row, average) in self.padded.iter_mut().zip(conserved) {
                row[cell] = average;
            }
        }
    }
}

/// The two states beside a face.
#[derive(Clone, Copy, Debug)]
struct Face {
    /// The state on the left.
    left: State,
    /// The state on the right.
    right: State,
}

impl Face {
    /// The larger |u| + c of the two states.
    fn speed(&self) -> f64 {
        let speed = largest_magnitude(&[self.left.speed(), self.right.speed()]);
        assert!(speed > 0.0, "an admissible state has a sound speed");
        speed
    }

    /// Rusanov's flux, ½ (F(`U_L`) + F(`U_R`)) − ½ s (`U_R` − `U_L`).
    fn rusanov_flux(&self) -> [f64; 5] {
        let half_speed = 0.5 * self.speed();
        assert!(half_speed > 0.0, "the flux dissipates");
        let (before, after) = (self.left.flux(), self.right.flux());
        let flux = [0, 1, 2, 3, 4].map(|part| {
            let jump = self.right.conserved[part] - self.left.conserved[part];
            f64::midpoint(before[part], after[part]) - half_speed * jump
        });
        assert!(flux.iter().all(|part| part.is_finite()), "the flux is finite");
        flux
    }

    /// The flux of [`Defect::ReflectsWithoutNegating`], (`U_L` − `U_R`)(½ s + (`u_L` + `u_R`)/8).
    fn antisymmetric_flux(&self) -> [f64; 5] {
        let half_speed = 0.5 * self.speed();
        let factor = half_speed + 0.125 * (self.left.primitive[1] + self.right.primitive[1]);
        assert!(factor > 0.0, "|u| < s, so the factor is at least ¼ s");
        assert!(factor < 2.0 * half_speed, "and at most ¾ s, so the update is convex");
        [0, 1, 2, 3, 4]
            .map(|part| (self.left.conserved[part] - self.right.conserved[part]) * factor)
    }
}

/// Δx times the rate of change of ρ, u, v, w and p at the middle of the three cells `states`, from
///
/// - ∂ρ/∂t = −(u ∂ρ/∂x + ρ ∂u/∂x),
/// - ∂u/∂t = −(u ∂u/∂x + (1/ρ) ∂p/∂x), ∂v/∂t = −u ∂v/∂x, ∂w/∂t = −u ∂w/∂x,
/// - ∂p/∂t = −(u ∂p/∂x + γp ∂u/∂x),
///
/// with central differences and the diffusion ½ s (W₊ − 2W + W₋) at the cell's own |u| + c.
fn primitive_change(states: &[State], gamma: f64) -> [f64; 5] {
    assert_eq!(states.len(), 3, "a change reads the cell and its two neighbours");
    let (before, own, after) = (states[0].primitive, states[1].primitive, states[2].primitive);
    let slope = [0, 1, 2, 3, 4].map(|part| 0.5 * (after[part] - before[part]));
    let [density, u, _, _, pressure] = own;
    let [_, slope_normal, _, _, slope_pressure] = slope;
    let mut change = slope.map(|part| -u * part);
    change[0] -= density * slope_normal;
    change[1] -= slope_pressure / density;
    change[4] -= gamma * pressure * slope_normal;
    let half_speed = 0.5 * states[1].speed();
    for part in 0..5 {
        change[part] += half_speed * (after[part] - 2.0 * own[part] + before[part]);
    }
    assert!(change.iter().all(|part| part.is_finite()), "the change is finite");
    change
}
