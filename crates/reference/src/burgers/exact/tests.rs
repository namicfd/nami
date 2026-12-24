//! The tests of `super`'s own functions at their edges: the profile's period and primitive, the
//! bisection's count of steps and its bracket, and a wave's states at its ends.
//! `crate::burgers`'s tests hold the averages to the published solutions.

use super::{FOOT_ITERATIONS, FOOT_WIDTH, Point, Smooth, States, Wave, Waves, foot, split_period};

/// The smooth profile of the runs, c = 1 and b = ½, with u₀ in [1, 3/2].
const PROFILE: Smooth = Smooth { offset: 1.0, bump: 0.5 };

/// The time of the runs' end, ¼.
const TIME: f64 = 0.25;

/// A point whose foot is known by hand: at ξ = ¼, 16 ξ² (1 − ξ)² = 16 · (3/16)² = 9/16, so
/// u₀ = 1 + 9/32 = 41/32 and x = ¼ + ¼ · 41/32 = 73/128, all exact in binary.
const KNOWN: Point = Point { position: 73.0 / 128.0, time: TIME };

/// The steps that [`KNOWN`]'s bracket needs: it starts t b = 2⁻³ wide and halves exactly each
/// step, since its ends stay multiples of 2⁻⁵⁰ below 1, so it is 2⁻⁵⁰ wide after 47.
const KNOWN_STEPS: u32 = 47;

// Goal: a position at a whole number belongs to the period that starts there. Method: ξ = −1, 0
// and 1 split into n = ξ and y = 0, and −¼, ¼ and 5/4 into their periods and parts, by hand.
#[test]
fn a_whole_position_starts_its_period() {
    let splits = [
        (-1.0, -1.0, 0.0),
        (-0.25, -1.0, 0.75),
        (0.0, 0.0, 0.0),
        (0.25, 0.0, 0.25),
        (1.0, 1.0, 0.0),
        (1.25, 1.0, 0.25),
    ];
    for (position, periods, within) in splits {
        let found: (f64, f64) = split_period(position);
        assert_eq!(found.0.to_bits(), f64::to_bits(periods), "the period of {position}");
        assert_eq!(found.1.to_bits(), f64::to_bits(within), "the part of {position}");
    }
}

// Goal: the antiderivative is the one with U₀(0) = 0, a constant that the averages, differences
// of it, cannot show. Method: U₀(0) = 0, U₀(1) = m and U₀(−1) = −m, with m = c + 8b/15 = 19/15,
// and U₀(½) = m/2 because the profile is even about ½, each within 4ε.
#[test]
fn the_antiderivative_starts_at_zero() {
    let mass = 19.0 / 15.0;
    let values = [(0.0, 0.0), (1.0, mass), (-1.0, -mass), (0.5, 0.5 * mass)];
    for (position, expected) in values {
        let value = PROFILE.antiderivative(position);
        let error = f64::abs(value - expected);
        assert!(error <= 4.0 * f64::EPSILON, "U₀({position}) = {value} is {expected}");
    }
}

// Goal: the bisection stops as soon as its bracket is `FOOT_WIDTH` wide, counts each step, and
// converges in a limit of just the steps it needs. Method: the known foot's bracket needs 47
// steps (`KNOWN_STEPS`), under the named limit and under a limit of 47.
#[test]
fn the_bisection_takes_just_the_steps_its_bracket_needs() {
    for limit in [FOOT_ITERATIONS, KNOWN_STEPS] {
        let found = foot(PROFILE, KNOWN, limit);
        assert_eq!(found.iterations, KNOWN_STEPS, "2⁻³ halves to 2⁻⁵⁰ in 47 steps");
        assert!((found.position - 0.25).abs() <= FOOT_WIDTH, "the foot is ¼: {found:?}");
    }
}

// Goal: the limit is a limit: one step fewer than the bracket needs fails. Method: 46 steps
// leave the known foot's bracket 2⁻⁴⁹ wide, twice `FOOT_WIDTH`.
#[test]
#[should_panic(expected = "converged within 46 iterations")]
fn the_bisection_fails_one_step_short() {
    let found = foot(PROFILE, KNOWN, KNOWN_STEPS - 1);
    assert!(found.iterations < KNOWN_STEPS, "the limit holds");
}

// Goal: a middle that lies on the characteristic becomes the bracket's upper end, so the bracket
// is (low, high]. Method: the known foot ¼ is 7/16 of the way along its first bracket,
// [25/128, 41/128], so the fourth middle is ¼ itself, where ξ + t u₀(ξ) = x exactly. As the upper
// end it stays while the lower end closes in to ¼ − 2⁻⁵⁰, and the foot is the middle of the two,
// ¼ − 2⁻⁵¹.
#[test]
fn a_middle_on_the_characteristic_is_the_upper_end() {
    let on_it = 0.25 + TIME * PROFILE.value(0.25);
    assert_eq!(on_it.to_bits(), KNOWN.position.to_bits(), "¼ is the foot, exactly");
    let found = foot(PROFILE, KNOWN, FOOT_ITERATIONS);
    assert_eq!(found.iterations, KNOWN_STEPS, "the bracket closes in to its end");
    let expected: f64 = 0.25 - 0.5 * FOOT_WIDTH;
    assert_eq!(found.position.to_bits(), expected.to_bits(), "{found:?} is {expected}");
}

// Goal: only `u_L` > `u_R` is a shock. Method: the three orders of two states.
#[test]
fn equal_states_are_no_shock() {
    let wave = |left: f64, right: f64| Wave { origin: 0.5, left, right };
    assert!(wave(2.0, 1.0).is_shock(), "2 above 1 is a shock");
    assert!(!wave(1.0, 2.0).is_shock(), "1 below 2 is a rarefaction");
    assert!(!wave(1.0, 1.0).is_shock(), "equal states are no shock");
}

// Goal: a shock has no value at its own position, where the solution jumps. Method: the shock
// from ½ between 2 and 1 is at ½ + 3/2 · ¼ = 7/8; just either side of it the value is a state.
#[test]
#[should_panic(expected = "a shock has no inside")]
fn a_shock_has_no_value_at_its_position() {
    let shock = Wave { origin: 0.5, left: 2.0, right: 1.0 };
    let before = shock.value(Point { position: 0.75, time: TIME });
    let after = shock.value(Point { position: 1.0, time: TIME });
    assert_eq!(before.to_bits(), 2.0_f64.to_bits(), "u_L left of the shock");
    assert_eq!(after.to_bits(), 1.0_f64.to_bits(), "u_R right of the shock");
    let inside = shock.value(Point { position: 0.875, time: TIME });
    assert!(inside.is_finite(), "not reached: the call above panics");
}

// Goal: the larger magnitude of the two states bounds the waves' reach, whichever side it is on.
// Method: at t = ¼ a state of magnitude 3 reaches ¾, past ½, and 1 only ¼; here it is `u_A`.
#[test]
#[should_panic(expected = "no wave passes ½ from its origin")]
fn a_fast_left_state_passes_half() {
    let waves = Waves::new(States { left: -3.0, right: 1.0 }, TIME);
    assert!(waves.waves.is_empty(), "not reached: the call above panics");
}

// Goal and method: as `a_fast_left_state_passes_half`, with the state of magnitude 3 as `u_B`.
#[test]
#[should_panic(expected = "no wave passes ½ from its origin")]
fn a_fast_right_state_passes_half() {
    let waves = Waves::new(States { left: 1.0, right: -3.0 }, TIME);
    assert!(waves.waves.is_empty(), "not reached: the call above panics");
}
