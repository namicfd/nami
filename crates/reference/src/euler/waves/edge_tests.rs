//! The tests of `super` at its edges: a profile of no bump, and the order of the kinetic energy's
//! sum. `crate::euler::tests` holds the averages against the formulas, a quadrature and the totals.

use super::{GAMMA, Part, Polynomial, SmoothWave, Time, sum_compensated};
use crate::burgers::exact::Smooth;

// Goal: c + b · q is the constant c where b is 0, of degree 0, and has the degree of q else, so a
// product with a uniform variable adds no roundings (`Polynomial::shaped`). Method: q is linear,
// from 2 to 6, so its mean is 4; c = 3 with b = 0, ½ and −½.
#[test]
fn a_profile_of_no_bump_is_a_constant() {
    let linear = Polynomial::linear([2.0, 6.0]);
    for (bump, degree, mean) in [(0.0, 0, 3.0_f64), (-0.0, 0, 3.0), (0.5, 1, 5.0), (-0.5, 1, 1.0)] {
        let shaped = linear.shaped(Smooth { offset: 3.0, bump });
        assert_eq!(shaped.degree(), degree, "the degree with the bump {bump:?}");
        assert_eq!(shaped.mean().to_bits(), mean.to_bits(), "the mean with the bump {bump:?}");
    }
}

// Goal: E adds ρu², ρv² and ρw² in the order of the axes, so that the exact averages keep their
// bits (ADR-0005): the other order has the same value and rounds differently. Method: the shear
// wave at t = 0, where J = 1, on N = 64 cells. Each cell's E has the bits of p/(γ − 1) + ½ Σ ρuᵢ²
// with the means of the three squares in that order, and on at least one the reversed order gives
// others.
#[test]
fn the_kinetic_energy_adds_the_axes_in_order() {
    let count = 64_u32;
    let wave = SmoothWave::Shear;
    let mut told_apart = 0;
    for cell in 0..count {
        let [start, end] = [cell, cell + 1].map(|edge| f64::from(edge) / f64::from(count));
        let place = Polynomial::linear([start, end]);
        let product = place.times(&Polynomial::linear([1.0 - start, 1.0 - end]));
        let profile = product.times(&product).shaped(Smooth { offset: 0.0, bump: 16.0 });
        let primitives = wave.primitives(&profile);
        let squares = primitives
            .velocity
            .each_ref()
            .map(|own| primitives.density.times(own).times(own).mean());
        let energy = |sum: f64| (1.0 / (GAMMA - 1.0) + 0.5 * sum).to_bits();
        let [.., found] = wave.average(Part { start, end }, f64::from(count), Time(0.0));
        assert_eq!(found.to_bits(), energy(sum_compensated(squares)), "cell {cell} of {count}");
        let reversed = energy(sum_compensated(squares.into_iter().rev()));
        told_apart += u32::from(found.to_bits() != reversed);
    }
    assert!(told_apart > 0, "the order shows in the bits of a cell");
}
