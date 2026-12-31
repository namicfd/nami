//! The moving vortex of the Euler and of the shallow water equations, and its cell averages (the M4
//! plan, The references, Problems).
//!
//! It is periodic on the unit square. With r the distance to its centre, R = ½ and B = 1 − r²/R²
//! inside r < R, else 0, the flow turns about the centre at `v_θ` = ω r B³, ω = 4, and:
//!
//! - Euler: ρ = 1 + ½B³ and p = 1 − ½R²ω² (B⁷/7 + B¹⁰/20), with γ = 7/5;
//! - shallow water: gh = 1 − ½R²ω² B⁷/7, over a flat bed at 0.
//!
//! The whole moves with the velocity (1, ½) from the centre of the square. It is exact: r dr =
//! −½R² dB, so dp/dr = ρ `v_θ`²/r and g dh/dr = `v_θ`²/r, and a uniform velocity only moves a
//! solution. Every variable is a polynomial of the place inside r < R, and twice continuously
//! differentiable everywhere.
//!
//! No formula is known for the cell averages. [`averages`] takes them by the Gauss–Legendre rule of
//! `crate::shallow_water::waves::NODES`, eight nodes along each axis of a cell. The highest degree
//! along one axis is 20, that of p, where the rule is exact up to 15, and the circle r = R cuts
//! some cells, so the averages have the rule's error beside their rounding. It is far below any
//! scheme's (`crate::thresholds::VORTEX_QUADRATURE_SHARE`).

use base::index::CellCount;

use super::systems::Laws;
use super::{Euler, Grid, ShallowWater};
use crate::euler::exact::{GAMMA, State as Gas};
use crate::shallow_water::exact::{GRAVITY, State as Water};
use crate::shallow_water::waves::NODES;

/// The angular velocity ω of the vortex at its centre.
const TURN: f64 = 4.0;

/// The uniform velocity along x and y that the vortex moves with.
pub(crate) const DRIFT: [f64; 2] = [1.0, 0.5];

/// ½R²ω², which scales the fall of the pressure towards the centre.
const FALL: f64 = 0.125 * TURN * TURN;

/// A system that has a moving vortex, with `VARIABLES` conserved variables.
pub(crate) trait Whirl<const VARIABLES: usize>: Laws {
    /// The system's constant, γ or g, of the vortex.
    const CONSTANT: f64;

    /// The conserved variables where B is `bump`, in the order of
    /// [`BoxSystem::VARIABLES`](super::BoxSystem::VARIABLES), of a flow with the `velocity` along
    /// x and y.
    fn conserved(bump: f64, velocity: [f64; 2]) -> [f64; VARIABLES];
}

impl Whirl<5> for Euler {
    const CONSTANT: f64 = GAMMA;

    fn conserved(bump: f64, [along, across]: [f64; 2]) -> [f64; 5] {
        let cube = bump * bump * bump;
        let seventh = cube * cube * bump;
        let pressure = 1.0 - FALL * (seventh / 7.0 + seventh * cube / 20.0);
        let density = 1.0 + 0.5 * cube;
        assert!(density >= 1.0, "the vortex is denser than the gas around it");
        assert!(pressure > 0.6, "its least pressure is 1 − 2 (1/7 + 1/20)");
        Gas { density, velocity: [along, across, 0.0], pressure }.conserved()
    }
}

impl Whirl<4> for ShallowWater {
    const CONSTANT: f64 = GRAVITY;

    fn conserved(bump: f64, velocity: [f64; 2]) -> [f64; 4] {
        let cube = bump * bump * bump;
        let depth = (1.0 - FALL * (cube * cube * bump) / 7.0) / GRAVITY;
        assert!(depth * GRAVITY > 0.7, "the least gh is 1 − 2/7");
        assert!(depth * GRAVITY <= 1.0, "the water is shallower than the water around it");
        Water { depth, velocity }.conserved()
    }
}

/// `offset`, in (−3/2, 3/2), less the period nearest to it: the same offset in [−½, ½].
fn wrapped(offset: f64) -> f64 {
    assert!(offset.abs() < 1.5, "a place lies within a period and a half of the centre");
    let nearest = if offset > 0.5 {
        offset - 1.0
    } else if offset < -0.5 {
        offset + 1.0
    } else {
        offset
    };
    assert!(nearest.abs() <= 0.5, "the nearest image is within half a period");
    nearest
}

/// The conserved variables of the vortex at `place` in the unit square and at `time`.
pub(crate) fn state_at<E: Whirl<VARIABLES>, const VARIABLES: usize>(
    place: [f64; 2],
    time: f64,
) -> [f64; VARIABLES] {
    let [along, across] = place;
    let [drift_x, drift_y] = DRIFT;
    let offset_x = wrapped(along - (0.5 + drift_x * time));
    let offset_y = wrapped(across - (0.5 + drift_y * time));
    let square = offset_x * offset_x + offset_y * offset_y;
    let bump = if square < 0.25 { 1.0 - 4.0 * square } else { 0.0 };
    let turn = TURN * (bump * bump * bump);
    assert!(bump >= 0.0, "B is not negative");
    assert!(bump <= 1.0, "and largest at the centre");
    E::conserved(bump, [drift_x - turn * offset_y, drift_y + turn * offset_x])
}

/// The places and weights of the rule of [`NODES`] on each of `parts` equal parts of [0, 1], which
/// average a function over it.
pub(crate) fn rule(parts: u32) -> Box<[(f64, f64)]> {
    assert!(parts >= 1, "the interval has a part");
    let share = f64::from(parts).recip();
    let nodes = NODES.into_iter().flat_map(|(node, half)| [(-node, half), (node, half)]);
    let rule: Box<[(f64, f64)]> = (0..parts)
        .flat_map(|part| {
            nodes.clone().map(move |(node, half)| {
                (share * (f64::from(part) + f64::midpoint(1.0, node)), share * half)
            })
        })
        .collect();
    assert_eq!(CellCount::from_usize(rule.len()).value(), 8 * parts, "eight on a part");
    assert!(rule.iter().all(|(place, _)| (0.0..1.0).contains(place)), "every node lies in it");
    rule
}

/// The averages of the conserved variables over the cells of `cells` × `cells` × 1 at `time`, one
/// variable after another, each with x fastest, by [`rule`] on `parts` parts of each axis of a
/// cell.
pub(crate) fn averages<E: Whirl<VARIABLES>, const VARIABLES: usize>(
    cells: CellCount,
    time: f64,
    parts: u32,
) -> Box<[f64]> {
    let count = cells.value();
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    assert!((0.0..=0.125).contains(&time), "the runs end at t = 1/8, not {time}");
    let nodes = rule(parts);
    let spacing = f64::from(count).recip();
    let states: Box<[[f64; VARIABLES]]> = Grid::new([count, count, 1])
        .positions()
        .map(|[low, middle, _]| {
            let along = nodes.iter().map(|(node, weight)| (f64::from(low) + node, *weight));
            let across = nodes.iter().map(|(node, weight)| (f64::from(middle) + node, *weight));
            let pairs = across.flat_map(|(upper, share)| {
                along.clone().map(move |(lower, weight)| ([lower, upper], weight * share))
            });
            let mut total = [0.0; VARIABLES];
            for (place, weight) in pairs {
                let state = state_at::<E, VARIABLES>(place.map(|part| spacing * part), time);
                total.iter_mut().zip(state).for_each(|(sum, value)| *sum += weight * value);
            }
            total
        })
        .collect();
    assert_eq!(E::VARIABLES.len(), VARIABLES, "a state has the system's variables");
    by_variable(&states)
}

/// The conserved variables of `states`, one variable after another.
pub(super) fn by_variable<const VARIABLES: usize>(states: &[[f64; VARIABLES]]) -> Box<[f64]> {
    assert!(!states.is_empty(), "a box has cells");
    let averages: Box<[f64]> = (0..VARIABLES)
        .flat_map(|part| {
            states.iter().map(move |state| *state.get(part).expect("a state has each variable"))
        })
        .collect();
    assert_eq!(averages.len(), VARIABLES * states.len(), "each variable has every cell");
    averages
}
