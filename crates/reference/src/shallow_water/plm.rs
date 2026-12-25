//! The PLM controls of the shallow water checks, written in `reference` independently of `kernels`
//! (the M3 plan, `m3-reference-smooth`): the shallow water versions of `crate::checks::plm`, whose
//! slopes and stages they share.
//!
//! [`Plm`] reads h, u, v and b from the averages of each cell and its two neighbours, and
//! reconstructs each of the four at the cell's faces as q ± σ/2, with the slope σ of the marker `L`
//! from the differences to the neighbours. `super::controls` makes the step from the water at the
//! faces: hydrostatic reconstruction, the flux `F` and the bed's source. The integrator `I`
//! advances by SSP-RK2 or SSP-RK3, each stage a forward-Euler step in flux-difference form. A slope
//! is odd and symmetric bit for bit, so the mirror check holds bitwise.
//!
//! With the flux `HalfGravity` it is a sound scheme of water under half the gravity, which the
//! error ceilings of the simple wave exist to catch.

use core::marker::PhantomData;

use super::controls::{CellFaces, Flux, Rows, Stepping, Update, Water, advance};
use super::exact::State;
use crate::checks::plm::{Slope, Stages, shu_osher, slope};

/// The PLM update with the slope `L`, the integrator `I` and the flux `F`.
#[derive(Debug)]
pub(crate) struct Linear<L, I, F> {
    /// The slope, the integrator and the flux.
    choice: PhantomData<(L, I, F)>,
}

/// PLM on the primitive variables with the slope `L`, the integrator `I` and the flux `F`.
pub(crate) type Plm<L, I, F> = Stepping<Linear<L, I, F>>;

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

/// One forward-Euler step of `rows` with the slope `L`, the flux `F` and `ratio` = Δt / Δx.
fn euler<L: Slope, F: Flux>(rows: &mut Rows, ratio: f64) {
    rows.fill_ghosts();
    let averages: Box<[[f64; 4]]> = rows.water().iter().map(|water| primitives(*water)).collect();
    let cells: Box<[CellFaces]> = averages.windows(3).map(reconstructed::<L>).collect();
    assert_eq!(cells.len() + 2, averages.len(), "the outermost ghost cells have no slope");
    advance::<F>(rows, &cells, ratio);
}

impl<L: Slope, I: Stages, F: Flux> Update for Linear<L, I, F> {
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
