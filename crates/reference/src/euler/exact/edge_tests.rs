//! The tests of `super` at its edges: ties, the iterations of a root and of the star pressure,
//! waves of no strength, slivers of a fan, and states that open a vacuum or nearly do.
//! `crate::euler::tests` holds the solution against Toro's table, a quadrature and the totals.

use super::{
    Contact, GAMMA, Part, Piece, Riemann, Side, Solution, State, Wave, larger,
    rarefaction_pressure, seventh_root_within, smaller, star_pressure,
};

/// A gas with the density, the normal velocity and the pressure given, in that order.
fn gas([density, normal, pressure]: [f64; 3]) -> State {
    State { density, velocity: [normal, 0.0, 0.0], pressure }
}

/// A gas with ρ = γ, whose sound speed is √p, with the normal velocity and the pressure given, in
/// that order.
fn simple([normal, pressure]: [f64; 2]) -> State {
    gas([GAMMA, normal, pressure])
}

// Goal: of two equal values the larger and the smaller are the first, which shows only in the sign
// of a zero (`super::larger`, Symmetric). Method: 0 and −0 in both orders.
#[test]
fn a_tie_is_won_by_the_first_value() {
    for (first, second) in [(0.0_f64, -0.0_f64), (-0.0, 0.0)] {
        let (most, least) = (larger(first, second), smaller(first, second));
        assert_eq!(most.to_bits(), first.to_bits(), "the larger of {first:?} and {second:?}");
        assert_eq!(least.to_bits(), first.to_bits(), "the smaller of {first:?} and {second:?}");
    }
}

// Goal: a root takes one iteration where the first iterate is the root. Method: the seventh root of
// 1, whose first iterate is (6 + 1)/7 = 1.
#[test]
fn the_seventh_root_of_one_takes_one_iteration() {
    let root = seventh_root_within(1.0, 1);
    assert_eq!(root.to_bits(), 1.0_f64.to_bits(), "the seventh root of 1 is {root}");
}

// Goal: a root takes no more iterations than it may. Method: that of 1, which needs one, in none.
#[test]
#[should_panic(expected = "the seventh root of 1 converges within 0 iterations")]
fn a_seventh_root_without_iterations_is_refused() {
    let root = seventh_root_within(1.0, 0);
    assert!(root > 0.0, "unreachable: the iteration must be refused");
}

// Goal: the iteration ends at the first iterate that does not fall, so a larger limit changes
// nothing (`super::seventh_root`). Method: the seventh roots of k/128, which take at most 20
// iterations, are the same bits within 20, 39 and 40: iterations that went on would rise by a
// rounding and fall back.
#[test]
fn more_iterations_than_it_needs_leave_a_seventh_root_as_it_is() {
    for part in 1_u32..=128 {
        let value = f64::from(part) / 128.0;
        let [first, odd, even] = [20, 39, 40].map(|most| seventh_root_within(value, most));
        assert_eq!(odd.to_bits(), first.to_bits(), "of {value} within 39 iterations");
        assert_eq!(even.to_bits(), first.to_bits(), "of {value} within 40 iterations");
    }
}

// Goal: p̂ is ((c_L + c_R − (u_R − u_L)/5) / (c_L p_L^(−1/7) + c_R p_R^(−1/7)))⁷, and 0 where the
// states part too fast for it. Method: p_L = 1 with c_L = 1 and p_R = 2⁷ with c_R = 4, so that the
// weight is 1 + 4/2 = 3: for u_R − u_L = 10 the quotient is (5 − 2)/3 = 1, for −5 it is 6/3 = 2 and
// p̂ = 2⁷, and the mirrored states give the same. At 25 nothing remains, and at 30 less.
#[test]
fn the_pressure_between_two_rarefactions_is_the_closed_form() {
    let between = |opening: f64| {
        let left = simple([0.5 * -opening, 1.0]);
        let right = gas([11.2, 0.5 * opening, 128.0]);
        let pressure = rarefaction_pressure(left, right);
        let mirrored = rarefaction_pressure(right.mirrored(), left.mirrored());
        assert_eq!(pressure.to_bits(), mirrored.to_bits(), "the mirrored states, at {opening}");
        pressure
    };
    for (opening, expected) in [(10.0, 1.0), (-5.0, 128.0)] {
        let pressure = between(opening);
        let error = (pressure / expected - 1.0).abs();
        // Seven times the rounding of a quotient of a few operations.
        assert!(error <= 64.0 * f64::EPSILON, "{pressure} at {opening} is off by {error:e}");
    }
    for opening in [25.0, 30.0] {
        let pressure = between(opening);
        assert_eq!(pressure.to_bits(), 0.0_f64.to_bits(), "a vacuum at {opening}, not {pressure}");
    }
}

// Goal: states that part exactly as fast as a vacuum needs leave 0 between them, without a root of
// their pressures, which may lie outside a root's range. Method: ρ = γ and p = 2⁴², above the
// range, so that c = 2²¹ on both sides, and u = ∓5c: c_L + c_R − 10c/5 = 0.
#[test]
fn a_vacuum_that_just_opens_takes_no_root() {
    let (pressure, sound) = (4_398_046_511_104.0, 2_097_152.0);
    let (left, right) = (simple([-5.0 * sound, pressure]), simple([5.0 * sound, pressure]));
    assert_eq!(left.sound().to_bits(), sound.to_bits(), "c = 2²¹");
    let between = rarefaction_pressure(left, right);
    assert_eq!(between.to_bits(), 0.0_f64.to_bits(), "a vacuum, not {between}");
}

// Goal: between two equal pressures a wave is a rarefaction of no strength: the velocity does not
// change, and its slope is 1/(ρc). Method: ρ = γ and p = 9, so that c = 3; the shock's formula
// rounds the same slope, √(5/(7ρp)), to other bits.
#[test]
fn a_jump_to_the_pressure_ahead_is_that_of_a_rarefaction() {
    let state = simple([0.0, 9.0]);
    assert_eq!(state.sound().to_bits(), 3.0_f64.to_bits(), "c = √9");
    let jump = Side::new(state).jump(9.0);
    assert_eq!(jump.change.to_bits(), 0.0_f64.to_bits(), "no change, not {}", jump.change);
    let slope = 1.0 / (GAMMA * 3.0);
    assert_eq!(jump.slope.to_bits(), slope.to_bits(), "1/(ρc) = {slope}, not {}", jump.slope);
}

// Goal: a wave to the pressure ahead is a rarefaction of no strength, whose tail moves at u* − c,
// whatever rounding u* holds. Method: ρ = γ, p = 1 and u = 1, so c = 1 and the head stands still;
// u* = 1 + ε puts the tail at ε, where a shock's would be the head's.
#[test]
fn a_wave_of_no_strength_has_the_tail_of_a_rarefaction() {
    let normal = 1.0 + f64::EPSILON;
    let Wave { head, tail, star } =
        Side::new(simple([1.0, 1.0])).wave(Contact { pressure: 1.0, normal });
    assert_eq!(head.to_bits(), 0.0_f64.to_bits(), "u − c = 0, not {head}");
    assert_eq!(tail.to_bits(), f64::EPSILON.to_bits(), "u* − c = ε, not {tail}");
    assert_eq!(star, simple([normal, 1.0]), "the gas behind is that ahead, at u*");
}

// Goal: between two equal states the star pressure is theirs, bit for bit, and the first iteration
// finds it: the residual is 0 at the smaller pressure, which is then the guess, and not the closed
// form, which rounds. Method: ρ = γ and p = 3 and 1/10, where the closed form lies above p, within
// one iteration.
#[test]
fn equal_states_have_their_own_pressure_between_them() {
    for pressure in [3.0, 0.1] {
        let state = simple([0.25, pressure]);
        assert!(rarefaction_pressure(state, state) > pressure, "the closed form rounds up");
        let star = star_pressure(state, state, 1);
        assert_eq!(star.pressure.to_bits(), pressure.to_bits(), "p* = {}", star.pressure);
        assert_eq!(star.iterations, 0, "no step was taken before it converged");
    }
}

// Goal: the star pressure takes no more iterations than it may. Method: two equal states, which
// need one, within none.
#[test]
#[should_panic(expected = "converges within 0 iterations")]
fn a_star_pressure_without_iterations_is_refused() {
    let state = simple([0.0, 1.0]);
    let star = star_pressure(state, state, 0);
    assert!(star.pressure > 0.0, "unreachable: the iteration must be refused");
}

// Goal: however slowly the states part, the guess is p* but for rounding, and never the smaller
// pressure, which lies above it. Method: ρ = γ and p = 1 on both sides, parting at 1/2: by symmetry
// u* = 0, so 5 (1 − s) = 1/4, s = 0.95 and p* = 0.95⁷ = 0.698 337 296 093 75.
#[test]
fn states_that_part_slowly_have_a_pressure_below_theirs() {
    let star = star_pressure(simple([-0.25, 1.0]), simple([0.25, 1.0]), 32);
    let error = (star.pressure / 0.698_337_296_093_75 - 1.0).abs();
    assert!(error <= 64.0 * f64::EPSILON, "p* = {}, off by {error:e}", star.pressure);
}

/// The solution between a light, hot gas at rest and a dense, cold one that moves away from it, for
/// which Newton's method converges slowly.
fn slow(left: State, right: State) -> Solution {
    assert!(left.sound() > 1.0e9 * right.sound(), "the left gas is the hotter");
    Solution::new(Riemann { left, right, origin: 0.5 })
}

// Goal: the star pressure of a solution may take all its 32 iterations, as
// `super::exact_cell_averages` says. Method: states whose iteration converges in the 32nd, after 31
// steps, and not within 31; the solution is found.
#[test]
fn a_solution_may_take_all_its_iterations() {
    let (left, right) = (gas([6.85e-6, 0.0, 4.13e6]), gas([5.03e4, 4.28e5, 8.11e-6]));
    let star = star_pressure(left, right, 64);
    assert_eq!(star.iterations, 31, "the steps before the iteration that finds it converged");
    let [found, _] = slow(left, right).stars();
    assert_eq!(found.pressure.to_bits(), star.pressure.to_bits(), "the same star pressure");
}

// Goal: a solution that needs more than 32 iterations is refused. Method: states that need 33.
#[test]
#[should_panic(expected = "converges within 32 iterations")]
fn a_solution_that_needs_one_iteration_more_is_refused() {
    let (left, right) = (gas([6.92e-6, 0.0, 3.93e6]), gas([4.89e4, 4.15e5, 8.0e-6]));
    assert_eq!(star_pressure(left, right, 64).iterations, 32, "the steps it needs");
    let [found, _] = slow(left, right).stars();
    assert!(found.pressure > 0.0, "unreachable: the solution must be refused");
}

// Goal: the means over a piece of a fan are taken from its start to its end, so that the exact
// averages keep their bits (ADR-0005): the other order has the same value and rounds differently.
// Method: pieces of 1/64 in the left rarefaction of Sod's problem at t = ¼, from 0.204 to 0.482.
// Each has the bits of the means between the depths at its start and its end, and on at least one
// the reversed depths give others.
#[test]
fn the_means_over_a_piece_of_a_fan_run_from_its_start() {
    let (left, right) = (gas([1.0, 0.0, 1.0]), gas([0.125, 0.0, 0.1]));
    let solution = Solution::new(Riemann { left, right, origin: 0.5 });
    let ([side, _], [wave, _]) = (solution.sides, solution.waves);
    let bits = |means: [f64; 5]| means.map(f64::to_bits);
    let mut told_apart = 0;
    for cell in 16_u32..30 {
        let (start, end) = (f64::from(cell) / 64.0, f64::from(cell + 1) / 64.0);
        let [first, last] = [start, end].map(|place| side.depth(wave, (place - 0.5) / 0.25));
        let found = bits(solution.fan_mean(side, wave, Piece { start, end, time: 0.25 }));
        assert_eq!(found, bits(side.fan_mean([first, last])), "the piece from {start} to {end}");
        told_apart += u32::from(found != bits(side.fan_mean([last, first])));
    }
    assert!(told_apart > 0, "the order shows in the bits of a piece");
}

// Goal: the mean over a piece of the right rarefaction whose two ends round to one place, when they
// are reflected about the jump, is the solution at that place. Method: ρ = γ and p = 1, so c = 1,
// with u = −5 and −3: u* = −4 and s* = 1 − 1/5, so the fan runs from the speed −4 + 0.8 = −3.2 to
// −3 + 1 = −2. Near t = 1/16 its head is at the cell edge 3/8, where the solution is the right
// state; near t = 5/64 its tail is at 1/4, where it is the star state ρ = 1.4 · 0.8⁵ and
// p = 0.8⁷. Each conserved variable is that state's, by hand.
#[test]
fn a_sliver_of_the_right_fan_has_the_solution_at_its_place() {
    let (left, right) = (simple([-5.0, 1.0]), simple([-3.0, 1.0]));
    let solution = Solution::new(Riemann { left, right, origin: 0.5 });
    let [_, _, _, tail_speed, head_speed] = solution.speeds();
    assert!((tail_speed + 3.2).abs() <= 64.0 * f64::EPSILON, "the tail moves at {tail_speed}");
    assert!((head_speed + 2.0).abs() <= 64.0 * f64::EPSILON, "the head moves at {head_speed}");
    let reflected = |place: f64| 0.5 - (place - 0.5);
    let ahead = [1.4, -4.2, 0.0, 0.0, 8.8];
    let behind = [0.458_752, -1.835_008, 0.0, 0.0, 4.194_304];
    for (moment, edge, expected) in [(0.0625_f64, 0.375, ahead), (0.078_125, 0.25, behind)] {
        // The spacing of `f64` below the moment, the finer one at 1/16.
        let step = moment - moment.next_down();
        let mut slivers = 0;
        for time in (-512..512).map(|steps| moment + f64::from(steps) * step) {
            let [_, _, _, tail, head] = solution.places(time);
            // The part of the fan in the cell above 3/8, or in the one below 1/4.
            let (start, end) = if edge > 0.3 { (edge, head) } else { (tail, edge) };
            if start >= end || reflected(start) > reflected(end) {
                continue;
            }
            let found = solution.mean(Part::RightFan, Piece { start, end, time });
            for (value, by_hand) in found.into_iter().zip(expected) {
                let error = (value - by_hand).abs();
                // The rounding of the places over t, and of a product of seven factors.
                let allowed = 64.0 * f64::EPSILON * by_hand.abs();
                assert!(error <= allowed, "{value} at t = {time:?} is {by_hand}, off by {error:e}");
            }
            slivers += 1;
        }
        assert!(slivers > 0, "a time near {moment} leaves a piece that reflects to one place");
    }
}
