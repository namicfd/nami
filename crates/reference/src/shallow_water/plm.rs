//! The PLM controls of the shallow water checks, written in `reference` independently of `kernels`
//! (the M3 plan, `m3-reference-smooth` and `m3-reference-bed`): the shallow water versions of
//! `crate::checks::plm`, whose slopes and stages they share.
//!
//! [`Plm`] reads h, u, v and b from the averages of each cell and its two neighbours, and
//! reconstructs each of the four at the cell's faces as q ± σ/2, with the slope σ of the marker `L`
//! from the differences to the neighbours. `super::controls` makes the step from the water at the
//! faces: hydrostatic reconstruction, the flux `F` and the bed's force `S`. The integrator `I`
//! advances by SSP-RK2 or SSP-RK3, each stage a forward-Euler step in flux-difference form. A slope
//! is odd and symmetric bit for bit, so the mirror check holds bitwise.
//!
//! With the flux `HalfGravity` it is a sound scheme of water under half the gravity, which the
//! error ceilings of the simple wave exist to catch. With the force `NoForce` or `FirstStageForce`
//! it is one that the observed order over a bed exists to catch.

use core::marker::PhantomData;

use super::controls::{BedForce, CellFaces, Flux, Force, Rows, Stepping, Update, Water, advance};
use super::exact::State;
use crate::checks::plm::{Slope, Stages, shu_osher, slope};

/// The PLM update with the slope `L`, the integrator `I`, the flux `F` and the force `S`.
#[derive(Debug)]
pub(crate) struct Linear<L, I, F, S = BedForce> {
    /// The slope, the integrator, the flux and the force.
    choice: PhantomData<(L, I, F, S)>,
}

/// PLM on the primitive variables with the slope `L`, the integrator `I`, the flux `F` and the
/// force `S`.
pub(crate) type Plm<L, I, F, S = BedForce> = Stepping<Linear<L, I, F, S>>;

/// The variables h, u, v and b of `water`.
fn primitives(water: Water) -> [f64; 4] {
    let Water { state: State { depth, velocity: [normal, transverse] }, bed } = water;
    [depth, normal, transverse, bed]
}

/// The water at the faces of the middle one of three `cells`, each by its h, u, v and b, with the
/// slope `L`.
fn reconstructed<L: Slope>(cells: &[[f64; 4]]) -> CellFaces {
    assert_eq!(cells.len(), 3, "a slope reads the cell and its two neighbours");
    let (before, own, after) = (&cells[0], &cells[1], &cells[2]);
    let (mut low, mut high) = (*own, *own);
    for part in 0..4 {
        let half = 0.5 * slope::<L>(own[part] - before[part], after[part] - own[part]);
        low[part] -= half;
        high[part] += half;
    }
    let at_face = |[depth, normal, transverse, bed]: [f64; 4]| {
        assert!(depth > 0.0, "the depth {depth} at a face is positive");
        Water { state: State { depth, velocity: [normal, transverse] }, bed }
    };
    CellFaces { low: at_face(low), high: at_face(high) }
}

/// One forward-Euler step of `rows` with the slope `L`, the flux `F`, the force `S` and `ratio` =
/// Δt / Δx, `first` being the forces of the step's first stage ([`advance`]).
fn euler<L: Slope, F: Flux, S: Force>(rows: &mut Rows, ratio: f64, first: &mut Option<Box<[f64]>>) {
    rows.fill_ghosts();
    let averages: Box<[[f64; 4]]> = rows.water().iter().map(|water| primitives(*water)).collect();
    let cells: Box<[CellFaces]> = averages.windows(3).map(reconstructed::<L>).collect();
    assert_eq!(cells.len() + 2, averages.len(), "the outermost ghost cells have no slope");
    advance::<F, S>(rows, &cells, ratio, first);
}

impl<L: Slope, I: Stages, F: Flux, S: Force> Update for Linear<L, I, F, S> {
    const GHOSTS: u32 = 2;

    fn step(rows: &mut Rows, ratio: f64) {
        assert!(ratio > 0.0, "a step moves time forward");
        let stages = shu_osher(I::INTEGRATOR);
        assert!(stages.len() >= 2, "an integrator of order 2 has two stages or more");
        let start = rows.clone();
        let mut first = None;
        for stage in stages {
            euler::<L, F, S>(rows, ratio, &mut first);
            let Some(weights) = stage else { continue };
            for (row, initial) in rows.padded.iter_mut().zip(&start.padded) {
                weights.combine(row, initial);
            }
        }
    }
}
