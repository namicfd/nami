//! The PLM controls of the Euler checks, written in `reference` independently of `kernels` (the M2
//! plan, `m2-reference-smooth`): the Euler versions of `crate::checks::plm`, whose slopes and
//! stages they share.
//!
//! [`Plm`] reads ρ, u, v, w and p from the averages of each cell and its two neighbours, and
//! reconstructs each of the five at the cell's faces as q ± σ/2, with the slope σ of the marker `L`
//! from the differences to the neighbours. The flux `F` of `super::controls` takes the two face
//! states, and the integrator `I` advances by SSP-RK2 or SSP-RK3, each stage a forward-Euler step
//! in flux-difference form. A slope is odd and symmetric bit for bit, so the mirror check holds
//! bitwise.
//!
//! With the flux [`WrongGasLlf`] it is a sound scheme of another gas, one of γ = 5/3, which the
//! error ceilings of the simple wave exist to catch.

use core::marker::PhantomData;

use super::controls::{Face, Flux, Rows, Stepping, Update};
use super::exact::{State, larger};
use crate::checks::euler::square_root;
use crate::checks::plm::{Slope, Stages, shu_osher, slope};

/// The PLM update with the slope `L`, the integrator `I` and the flux `F`.
#[derive(Debug)]
pub(crate) struct Linear<L, I, F> {
    /// The slope, the integrator and the flux.
    choice: PhantomData<(L, I, F)>,
}

/// PLM on the primitive variables with the slope `L`, the integrator `I` and the flux `F`.
pub(crate) type Plm<L, I, F> = Stepping<Linear<L, I, F>>;

/// The states of a cell at its two faces.
#[derive(Clone, Copy, Debug)]
struct FaceStates {
    /// The state at the low face.
    low: State,
    /// The state at the high face.
    high: State,
}

/// The variables ρ, u, v, w and p of `state`.
fn primitives(state: State) -> [f64; 5] {
    let State { density, velocity: [normal, second, third], pressure } = state;
    [density, normal, second, third, pressure]
}

impl FaceStates {
    /// The face states of the middle one of three `cells`, each by its ρ, u, v, w and p, with the
    /// slope `L`.
    fn new<L: Slope>(cells: &[[f64; 5]]) -> Self {
        assert_eq!(cells.len(), 3, "a slope reads the cell and its two neighbours");
        let (before, own, after) = (&cells[0], &cells[1], &cells[2]);
        let (mut low, mut high) = (*own, *own);
        for part in 0..5 {
            let half = 0.5 * slope::<L>(own[part] - before[part], after[part] - own[part]);
            low[part] -= half;
            high[part] += half;
        }
        let at_face = |[density, normal, second, third, pressure]: [f64; 5]| {
            assert!(density > 0.0, "the density {density} at a face is positive");
            assert!(pressure > 0.0, "the pressure {pressure} at a face is positive");
            State { density, velocity: [normal, second, third], pressure }
        };
        Self { low: at_face(low), high: at_face(high) }
    }
}

/// One forward-Euler step of `rows` with the slope `L`, the flux `F` and `ratio` = Δt / Δx.
fn euler<L: Slope, F: Flux>(rows: &mut Rows, ratio: f64) {
    rows.fill_ghosts();
    let averages: Box<[[f64; 5]]> =
        rows.states(F::GAMMA).iter().map(|state| primitives(*state)).collect();
    let cells: Box<[FaceStates]> = averages.windows(3).map(FaceStates::new::<L>).collect();
    assert_eq!(cells.len() + 2, averages.len(), "the outermost ghost cells have no slope");
    let fluxes: Box<[[f64; 5]]> = cells
        .windows(2)
        .map(|pair| {
            assert_eq!(pair.len(), 2, "a face has two sides");
            F::flux_in_step(&Face { left: pair[0].high, right: pair[1].low }, ratio)
        })
        .collect();
    assert_eq!(fluxes.len() + 1, cells.len(), "each face between two cells has one flux");
    rows.update(&fluxes, ratio);
}

impl<L: Slope, I: Stages, F: Flux> Update for Linear<L, I, F> {
    const GAMMA: f64 = F::GAMMA;
    const GHOSTS: u32 = 2;

    fn step(rows: &mut Rows, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let stages = shu_osher(I::INTEGRATOR);
        assert!(stages.len() >= 2, "an integrator of order 2 has two stages or more");
        let start = rows.clone();
        for stage in stages {
            euler::<L, F>(rows, ratio);
            let Some(weights) = stage else { continue };
            for (row, initial) in rows.padded.iter_mut().zip(&start.padded) {
                weights.combine(row, initial);
            }
        }
    }
}

/// Marks the local Lax–Friedrichs flux of a gas of γ = 5/3, at the speed max(|u| + c) of the two
/// states.
///
/// A scheme with it takes the conserved averages of the problem's gas, of γ = 7/5, for those of
/// this one: the same internal energy gives 5/3 times the pressure, and a sound speed
/// (5/3)/√(7/5) ≈ 1.41 times the true one.
#[derive(Debug)]
pub(crate) struct WrongGasLlf;

impl WrongGasLlf {
    /// The conserved variables of `state`, its flux and its |u| + c.
    fn side(state: State) -> ([f64; 5], [f64; 5], f64) {
        let State { density, velocity: [normal, second, third], pressure } = state;
        assert!(density > 0.0, "the density {density} is positive");
        assert!(pressure > 0.0, "the pressure {pressure} is positive");
        let kinetic = 0.5 * density * (normal * normal + second * second + third * third);
        let energy = pressure / (Self::GAMMA - 1.0) + kinetic;
        let conserved = [density, density * normal, density * second, density * third, energy];
        let [mass, momentum, across, upward, carried] = conserved.map(|part| normal * part);
        let flux = [mass, momentum + pressure, across, upward, carried + normal * pressure];
        let speed = normal.abs() + square_root(Self::GAMMA * pressure / density);
        assert!(energy > kinetic, "a gas has an internal energy");
        (conserved, flux, speed)
    }
}

impl Flux for WrongGasLlf {
    const GAMMA: f64 = 5.0 / 3.0;

    fn flux(face: &Face) -> [f64; 5] {
        let (before, flux_left, speed_left) = Self::side(face.left);
        let (after, flux_right, speed_right) = Self::side(face.right);
        let speed = larger(speed_left, speed_right);
        assert!(speed > 0.0, "a gas has a sound speed");
        let flux = [0, 1, 2, 3, 4].map(|part| {
            let mean = f64::midpoint(flux_left[part], flux_right[part]);
            mean - 0.5 * speed * (after[part] - before[part])
        });
        assert!(flux.iter().all(|part| part.is_finite()), "the flux of a gas is finite");
        flux
    }
}
