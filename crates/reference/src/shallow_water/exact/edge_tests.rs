//! The tests of `super` at its edges: states that open a dry bed or nearly do, waves of no
//! strength, the iterations of the star depth, and averages before anything has moved.
//! `crate::shallow_water::tests` holds the solution against the published tables, a quadrature and
//! the totals.

use base::index::CellCount;

use super::{
    GRAVITY, Riemann, Side, State, Wave, exact_cell_averages, rarefaction_depth, star_depth,
};
use crate::checks::euler::square_root;
use crate::thresholds::SHALLOW_WATER_EXACT_AVERAGE_ROUNDING;

/// Water with the celerity and the normal velocity given, in that order: h = c²/g.
fn water([celerity, normal]: [f64; 2]) -> State {
    let state = State { depth: celerity * celerity / GRAVITY, velocity: [normal, 0.0] };
    assert!(normal.abs() < 8.0, "the tests here have slow water");
    assert_eq!(state.celerity().to_bits(), celerity.to_bits(), "c = {celerity}, with no rounding");
    state
}

// Goal: the depth between two rarefactions is r²/(16g), with r = 2c_L + 2c_R + u_L − u_R, and 0
// where r is not positive (`super::rarefaction_depth`). Method: c_L = 1 and c_R = 2, so that r is
// 6 less the speed at which the states part: 4, 8, ½, 0 and −1. Then r²/16 has no rounding, and the
// depth is the quotient of it and g, bit for bit. The mirrored states give the same.
#[test]
fn the_depth_between_two_rarefactions_is_the_closed_form() {
    for (parting, sixteenth) in [(2.0, 1.0), (-2.0, 4.0), (5.5, 1.0 / 64.0), (6.0, 0.0), (7.0, 0.0)]
    {
        let (left, right) = (water([1.0, -0.5 * parting]), water([2.0, 0.5 * parting]));
        let depth = rarefaction_depth(left, right);
        let expected: f64 = sixteenth / GRAVITY;
        assert_eq!(depth.to_bits(), expected.to_bits(), "{depth} is {expected}, at {parting}");
        let mirrored = rarefaction_depth(right.mirrored(), left.mirrored());
        assert_eq!(mirrored.to_bits(), expected.to_bits(), "the mirrored states, at {parting}");
    }
}

// Goal: to the depth ahead a wave is a rarefaction of no strength: the velocity does not change,
// and its slope is g/c (`Side::jump`). Method: three depths; on at least one the shock's formula,
// √(½g (h + h)/(h h)), rounds the same slope to other bits.
#[test]
fn a_jump_to_the_depth_ahead_is_that_of_a_rarefaction() {
    let mut told_apart = 0;
    for depth in [1.0, 0.7, 0.3] {
        let state = State { depth, velocity: [0.0, 0.0] };
        let jump = Side::new(state).jump(depth);
        assert_eq!(jump.change.to_bits(), 0.0_f64.to_bits(), "no change, not {}", jump.change);
        let slope = GRAVITY / state.celerity();
        assert_eq!(jump.slope.to_bits(), slope.to_bits(), "g/c = {slope}, not {}", jump.slope);
        let shock = square_root(0.5 * GRAVITY * (depth + depth) / (depth * depth));
        told_apart += u32::from(shock.to_bits() != slope.to_bits());
    }
    assert!(told_apart > 0, "the two formulas differ in the bits of a slope");
}

// Goal: a wave to the depth ahead is a rarefaction of no strength, whose tail moves at u* − c,
// whatever rounding u* holds (`Side::wave`). Method: c = 1 and u = 1, so that the head stands
// still; u* = 1 + ε puts the tail at ε, where a shock's would be the head's.
#[test]
fn a_wave_of_no_strength_has_the_tail_of_a_rarefaction() {
    let (ahead, behind) = (water([1.0, 1.0]), water([1.0, 1.0 + f64::EPSILON]));
    let Wave { head, tail, star } = Side::new(ahead).wave(behind);
    assert_eq!(head.to_bits(), 0.0_f64.to_bits(), "u − c = 0, not {head}");
    assert_eq!(tail.to_bits(), f64::EPSILON.to_bits(), "u* − c = ε, not {tail}");
    assert_eq!(star, behind, "the water behind it");
}

// Goal: between two equal states the star depth is theirs, bit for bit, and the first iteration
// finds it: the residual is 0 at the smaller depth, which is then the guess, and not the closed
// form, which rounds. Method: four depths, within one iteration; on at least one the closed form
// has other bits.
#[test]
fn equal_states_have_their_own_depth_between_them() {
    let mut told_apart = 0;
    for depth in [1.0, 0.7, 0.3, 0.1] {
        let state = State { depth, velocity: [0.25, 0.0] };
        let star = star_depth(state, state, 1);
        assert_eq!(star.depth.to_bits(), depth.to_bits(), "h* = {}, not {depth}", star.depth);
        assert_eq!(star.iterations, 0, "no step was taken before it converged");
        told_apart += u32::from(rarefaction_depth(state, state).to_bits() != depth.to_bits());
    }
    assert!(told_apart > 0, "the closed form rounds on at least one depth");
}

// Goal: the star depth takes no more iterations than it may. Method: two equal states, which need
// one, within none.
#[test]
#[should_panic(expected = "converges within 0 iterations")]
fn a_star_depth_without_iterations_is_refused() {
    let state = water([1.0, 0.0]);
    let star = star_depth(state, state, 0);
    assert!(star.depth > 0.0, "unreachable: the iteration must be refused");
}

// Goal: however slowly two states of equal depth part, the guess is h* but for rounding, and never
// their own depth, which lies above it. Method: c = 1 on both sides, parting at ½: by symmetry
// u* = 0, so 2 (1 − c*) = ¼, c* = ⅞ and h* = 49/(64g), within the rounding bound of a state.
#[test]
fn states_that_part_slowly_have_a_depth_below_theirs() {
    let star = star_depth(water([1.0, -0.25]), water([1.0, 0.25]), 32);
    assert!(star.depth < GRAVITY.recip(), "h* = {} lies below 1/g, the depth ahead", star.depth);
    let expected = 49.0 / (64.0 * GRAVITY);
    let error = (star.depth - expected).abs();
    let allowed = SHALLOW_WATER_EXACT_AVERAGE_ROUNDING * f64::EPSILON * GRAVITY.recip();
    assert!(error <= allowed, "h* = {} is {expected}, off by {error:e}", star.depth);
}

// Goal: cell i's average is that over [i/N, (i + 1)/N) and over no more. Method: at t = 0 nothing
// has moved, so with the jump at ½ the first two of four cells hold the left state and the others
// the right one, bit for bit.
#[test]
fn a_cell_ends_where_the_next_one_starts() {
    let left = State { depth: 1.0, velocity: [0.5, 0.25] };
    let right = State { depth: 0.5, velocity: [-0.25, 2.0] };
    let averages =
        exact_cell_averages(Riemann { left, right, origin: 0.5 }, CellCount::new(4), 0.0);
    let expected = [
        [1.0, 1.0, 0.5, 0.5],
        [0.5, 0.5, -0.125, -0.125],
        [0.25, 0.25, 1.0, 1.0],
        [0.0, 0.0, 0.0, 0.0],
    ];
    for (found, row) in averages.iter().zip(expected) {
        assert_eq!(**found, row, "h, hu, hv and b of the four cells");
    }
}
