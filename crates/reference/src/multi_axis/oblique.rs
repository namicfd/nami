//! The oblique waves, and their exact cell averages (the M4 plan, The references, Problems).
//!
//! Each is periodic on the unit square or cube, and moves unchanged, with f(s) = 16z² (1 − z)² and
//! z the fraction of s:
//!
//! - **in 3D,** for Euler: ρ = 1 + ⅛ f(x + y + z − 2t), at the velocity (1, ½, ½) and p = 1/γ;
//! - **in 2D,** for Euler: ρ = 1 + ⅛ f(x + y − 3t/2), at the velocity (1, ½) and p = 1/γ;
//! - **in 2D,** for shallow water: the velocity (½, ½) + ⅛ f(x + y − t) (1, −1), at h = 1/g over a
//!   flat bed at 0.
//!
//! Along the diagonal the first two are 1D's entropy wave and the third its shear wave. The
//! conserved variables are linear in f, so their averages follow from those of f.
//!
//! **The averages of f.** f = 8/15 + 16 B₄(z), with B₄ the Bernoulli polynomial. The periodic
//! function B₄(z) is d times the derivative of 4!/(4 + d)! B₍₄₊d₎(z), which is periodic too. So the
//! average over a cube with d axes and the edge h, whose lowest corner has the sum s of its
//! coordinates, is 8/15 plus the d-th difference Σₖ (−1)^(d − k) C(d, k) P(s + kh) over h^d, with
//! P = 16 · 4!/(4 + d)! B₍₄₊d₎: 8/15 B₆ in 2D and 8/105 B₇ in 3D. Each average is within
//! `crate::thresholds::OBLIQUE_AVERAGE_ROUNDING` · `N^d` ε of the exact one.

use base::index::CellCount;

#[cfg(test)]
use super::ShallowWater;
use super::systems::Laws;
use super::vortex::by_variable;
use super::{Euler, Grid};
use crate::checks::invariants::sum_compensated;
use crate::contract::Axis;
use crate::euler::exact::{GAMMA, State as Gas};
#[cfg(test)]
use crate::shallow_water::exact::{GRAVITY, State as Water};

/// The amplitude of each wave, that of ρ or of the velocity.
pub(crate) const AMPLITUDE: f64 = 0.125;

/// The velocity of the gas in 3D along x, y and z.
const VELOCITY_SPACE: [f64; 3] = [1.0, 0.5, 0.5];

/// The velocity of the gas in 2D.
#[cfg(test)]
const VELOCITY_PLANE: [f64; 3] = [1.0, 0.5, 0.0];

/// The mean velocity of the water along x and along y.
#[cfg(test)]
const VELOCITY_WATER: f64 = 0.5;

/// The fraction z of `sum`, in [0, 1), for a sum from −1 up to 4.
fn fraction(sum: f64) -> f64 {
    assert!(sum >= -1.0, "a cell's corner and the shift are within a period: {sum}");
    assert!(sum < 4.0, "the coordinates add up to less than 4: {sum}");
    let whole = (-1_i32..4).rev().map(f64::from).find(|whole| *whole <= sum);
    let fraction = sum - whole.expect("−1 is at most the sum");
    assert!((0.0..1.0).contains(&fraction), "a fraction lies in [0, 1)");
    fraction
}

/// f(s) = 16z² (1 − z)², z the fraction of s = `sum`.
#[cfg(test)]
pub(crate) fn profile(sum: f64) -> f64 {
    let place = fraction(sum);
    let product = place * (1.0 - place);
    let value = 16.0 * (product * product);
    assert!((0.0..=1.0).contains(&value), "0 ≤ f ≤ 1");
    value
}

/// The periodic function P whose derivative of the order of the number of `axes` is f − 8/15, two
/// or three, at s = `sum`.
fn antiderivative(sum: f64, axes: u32) -> f64 {
    let place = fraction(sum);
    let square = place * place;
    let value = match axes {
        2 => {
            // B₆ = z⁶ − 3z⁵ + 5/2 z⁴ − ½z² + 1/42.
            let inner = ((place - 3.0) * place + 2.5) * square - 0.5;
            8.0 / 15.0 * (inner * square + 1.0 / 42.0)
        }
        3 => {
            // B₇ = z⁷ − 7/2 z⁶ + 7/2 z⁵ − 7/6 z³ + 1/6 z.
            let inner = ((place - 3.5) * place + 3.5) * square - 7.0 / 6.0;
            8.0 / 105.0 * ((inner * square + 1.0 / 6.0) * place)
        }
        _ => unreachable!("an oblique wave varies along two or three axes, not {axes}"),
    };
    assert!(value.abs() <= 0.013, "P is small, not {value}");
    value
}

/// The averages of f(Σ x − `shift`) over the cells of `grid`, which has `cells` cells along each of
/// its active axes, two or three.
fn profile_averages(grid: Grid, cells: CellCount, shift: f64) -> Box<[f64]> {
    let count = cells.value();
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    assert!((0.0..=1.0).contains(&shift), "a wave moves right by at most a period, not {shift}");
    let active = grid.active();
    let same = active.iter().all(|axis| grid.along(*axis) == count);
    assert!(same, "the cells are cubes");
    let axes = CellCount::from_usize(active.len()).value();
    let (signs, scale): (&[f64], f64) = match axes {
        2 => (&[1.0, -2.0, 1.0], f64::from(count) * f64::from(count)),
        _ => (&[-1.0, 3.0, -3.0, 1.0], f64::from(count) * f64::from(count) * f64::from(count)),
    };
    let spacing = f64::from(count).recip();
    grid.positions()
        .map(|[low, middle, upper]| {
            let corner = low + middle + upper;
            let terms = (0_u32..).zip(signs).map(|(step, sign)| {
                sign * antiderivative(spacing * f64::from(corner + step) - shift, axes)
            });
            let average = 8.0 / 15.0 + scale * sum_compensated(terms);
            assert!((0.0..=1.0).contains(&average), "0 ≤ f ≤ 1, so not {average}");
            average
        })
        .collect()
}

/// The averages of the conserved variables of the gas that moves at `velocity` along the active
/// axes of `grid`, `cells` along each, at `time`.
fn gas_averages(grid: Grid, cells: CellCount, velocity: [f64; 3], time: f64) -> Box<[f64]> {
    let speed: f64 = velocity.iter().sum();
    assert!(speed >= 1.0, "the wave moves");
    let states: Box<[[f64; 5]]> = profile_averages(grid, cells, speed * time)
        .iter()
        .map(|profile| {
            let density = 1.0 + AMPLITUDE * profile;
            Gas { density, velocity, pressure: GAMMA.recip() }.conserved()
        })
        .collect();
    let averages = by_variable(&states);
    assert_eq!(Euler::inadmissible_cell(&averages, GAMMA), None, "the gas is admissible");
    averages
}

/// The averages of the oblique wave in 3D, on `cells` cells along each axis at `time`.
pub(crate) fn space_averages(cells: CellCount, time: f64) -> Box<[f64]> {
    assert!((0.0..=0.125).contains(&time), "the runs end at t = 1/8, not {time}");
    let grid = Grid::new(Axis::ALL.map(|_| cells.value()));
    let averages = gas_averages(grid, cells, VELOCITY_SPACE, time);
    assert_eq!(averages.len(), 5 * grid.cells().to_usize(), "five variables in each cell");
    averages
}

/// A system that has an oblique wave in the plane (x, y).
#[cfg(test)]
pub(crate) trait Oblique: Laws {
    /// The averages of the wave on `cells` cells along x and y at `time`.
    fn plane_averages(cells: CellCount, time: f64) -> Box<[f64]>;
}

#[cfg(test)]
impl Oblique for Euler {
    fn plane_averages(cells: CellCount, time: f64) -> Box<[f64]> {
        assert!((0.0..=0.125).contains(&time), "the runs end at t = 1/8, not {time}");
        let grid = Grid::new([cells.value(), cells.value(), 1]);
        let averages = gas_averages(grid, cells, VELOCITY_PLANE, time);
        assert_eq!(averages.len(), 5 * grid.cells().to_usize(), "five variables in each cell");
        averages
    }
}

#[cfg(test)]
impl Oblique for ShallowWater {
    fn plane_averages(cells: CellCount, time: f64) -> Box<[f64]> {
        assert!((0.0..=0.125).contains(&time), "the runs end at t = 1/8, not {time}");
        let grid = Grid::new([cells.value(), cells.value(), 1]);
        let states: Box<[[f64; 4]]> = profile_averages(grid, cells, 2.0 * VELOCITY_WATER * time)
            .iter()
            .map(|profile| {
                let sheared = AMPLITUDE * profile;
                let velocity = [VELOCITY_WATER + sheared, VELOCITY_WATER - sheared];
                Water { depth: GRAVITY.recip(), velocity }.conserved()
            })
            .collect();
        let averages = by_variable(&states);
        assert_eq!(averages.len(), 4 * grid.cells().to_usize(), "four variables in each cell");
        averages
    }
}
