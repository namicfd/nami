//! What every equation system must do, checked by the same code for each of them: the obligations
//! of the traits in `kernels::system` that ADR-20261225-0807 lists.
//!
//! A system joins by an implementation of [`Sampled`], which gives its parameters and states to
//! check, and a line in each of the two tests.
//!
//! **What this does not show.** These checks tie the functions of a system to each other. A mistake
//! that all of them share passes:
//!
//! - a physical flux or a conversion with a wrong term, such as a pressure without its factor ½.
//!   The unit tests of each system compare them with values computed by hand;
//! - a signal range that misses a characteristic speed, or bounds that hold the ranges of both
//!   states and not a shock between them. The unit tests of each system compare the bounds with
//!   exact fans, and the solver's reference tests run every combination;
//! - a face frame that puts a wrong component first, both ways. The unit tests compare it with
//!   permutations written out by hand.
//!
//! A conserved state of which only one variable is not finite is not tried either: a system that
//! forgets to check that variable passes. The unit tests of Euler and shallow water try some such
//! states, and a scalar has only one variable.
//!
//! The states are far from the limits of `f64`: no product here overflows or is subnormal. What a
//! system does there is for its own unit tests.

use kernels::advection::{Advection, AdvectionParameters, Scalar};
use kernels::burgers::{Burgers, BurgersParameters};
use kernels::euler::{Euler, EulerConserved, EulerParameters, EulerPrimitive};
use kernels::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
use kernels::shallow_water::{
    ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
};
use kernels::system::{
    AdmissibleStates, Direction, EquationSystem as _, FaceFrame, Finite as _, WaveSpeedBounds,
    Zero as _,
};

/// Normal and transverse velocities of the states: at rest, of both signs, and below and above the
/// celerity of each of [`ShallowWater`]'s states and the sound speeds of most of [`Euler`]'s. The
/// components of a vector are distinct where it moves, so that a permutation that moves one is
/// seen.
const VELOCITIES: [[f64; 3]; 5] =
    [[0.0, 0.0, 0.0], [0.1, -0.7, 1.3], [-0.9, 0.2, 0.6], [6.1, -1.1, 0.3], [-7.3, 2.9, -0.4]];

/// An equation system as the checks see it: what they need beyond the traits of `kernels::system`.
trait Sampled: WaveSpeedBounds + AdmissibleStates {
    /// The system's name, for the messages.
    const NAME: &'static str;

    /// The directions whose face frame the system has, as `solver::problem::Variables::DIRECTIONS`
    /// lists them, which `kernels` cannot name.
    const DIRECTIONS: &'static [Direction];

    /// The parameters to check with, in the global frame.
    fn parameters() -> Vec<Self::Parameters>;

    /// Admissible states to check, in the global frame.
    fn states() -> Vec<Self::Primitive>;

    /// A few of [`Sampled::states`], for the test that also runs where the pairs of all of them
    /// take too long. By default all of them: a system overrides it if it has many.
    fn few_states() -> Vec<Self::Primitive> {
        Self::states()
    }

    /// States that are not admissible: a value at or below 0 where the system needs a positive one,
    /// and values that are not finite.
    fn inadmissible_states() -> Vec<Self::Primitive>;

    /// The values of the variables of a conserved state or a flux.
    fn conserved_values(state: Self::Conserved) -> Vec<f64>;

    /// The values of the variables of a primitive state.
    fn primitive_values(state: Self::Primitive) -> Vec<f64>;

    /// The values of the parameters.
    fn parameter_values(parameters: Self::Parameters) -> Vec<f64>;

    /// How far each primitive variable of `state` may be from itself after the conversion to the
    /// conserved variables and back: a bound derived from the formulas that the system documents.
    fn round_trip_margins(state: Self::Primitive, parameters: &Self::Parameters) -> Vec<f64>;
}

/// A bound on the relative error of a result that `count` roundings made, for a small count.
///
/// Each operation rounds to nearest, so it multiplies the exact result by 1 + δ with |δ| at most
/// half of `f64::EPSILON`. To first order the errors add up. One rounding more than there are
/// covers the products of the δ, which are some 10⁻¹⁶ of the sum.
fn roundings(count: u32) -> f64 {
    assert!(count > 0, "an exact result needs no bound");
    f64::from(count + 1) * 0.5 * f64::EPSILON
}

impl Sampled for Advection {
    const DIRECTIONS: &'static [Direction] = &Direction::ALL;
    const NAME: &'static str = "advection";

    fn parameters() -> Vec<AdvectionParameters> {
        VELOCITIES.map(|velocity| AdvectionParameters { velocity }).to_vec()
    }

    fn states() -> Vec<Scalar> {
        [-2.5, -0.1, 0.0, 0.3, 7.7].map(|value| Scalar { value }).to_vec()
    }

    /// Every finite scalar is admissible.
    fn inadmissible_states() -> Vec<Scalar> {
        [f64::NAN, f64::INFINITY].map(|value| Scalar { value }).to_vec()
    }

    fn conserved_values(state: Scalar) -> Vec<f64> {
        vec![state.value]
    }

    fn primitive_values(state: Scalar) -> Vec<f64> {
        vec![state.value]
    }

    fn parameter_values(parameters: AdvectionParameters) -> Vec<f64> {
        parameters.velocity.to_vec()
    }

    /// The scalar is conserved and primitive at once, so nothing rounds.
    fn round_trip_margins(_state: Scalar, _parameters: &AdvectionParameters) -> Vec<f64> {
        vec![0.0]
    }
}

impl Sampled for Burgers {
    const DIRECTIONS: &'static [Direction] = &Direction::ALL;
    const NAME: &'static str = "Burgers";

    fn parameters() -> Vec<BurgersParameters> {
        vec![BurgersParameters]
    }

    fn states() -> Vec<Scalar> {
        Advection::states()
    }

    /// Every finite scalar is admissible.
    fn inadmissible_states() -> Vec<Scalar> {
        Advection::inadmissible_states()
    }

    fn conserved_values(state: Scalar) -> Vec<f64> {
        vec![state.value]
    }

    fn primitive_values(state: Scalar) -> Vec<f64> {
        vec![state.value]
    }

    fn parameter_values(_parameters: BurgersParameters) -> Vec<f64> {
        Vec::new()
    }

    /// The scalar is conserved and primitive at once, so nothing rounds.
    fn round_trip_margins(_state: Scalar, _parameters: &BurgersParameters) -> Vec<f64> {
        vec![0.0]
    }
}

impl Sampled for Euler {
    const DIRECTIONS: &'static [Direction] = &Direction::ALL;
    const NAME: &'static str = "Euler";

    fn parameters() -> Vec<EulerParameters> {
        [1.1, 1.4, EulerParameters::GAMMA_MAX].map(EulerParameters::new).to_vec()
    }

    fn states() -> Vec<EulerPrimitive> {
        let mut states = Vec::new();
        for density in [0.01, 0.7, 5.9] {
            for pressure in [0.03, 1.1, 46.3] {
                states.extend(VELOCITIES.map(|velocity| EulerPrimitive {
                    density,
                    velocity,
                    pressure,
                }));
            }
        }
        states
    }

    /// Each velocity once. The four that move have the least and the largest density and pressure
    /// in all combinations. Beside the state at rest, one is slower and one faster than sound in
    /// each direction. Between two of them are fans of two shocks, of two rarefactions and of one
    /// of each, and, but for γ = 1.1, one that opens a vacuum.
    fn few_states() -> Vec<EulerPrimitive> {
        let [rest, slow_right, slow_left, fast_right, fast_left] = VELOCITIES;
        [
            (0.7, rest, 1.1),
            (0.01, slow_right, 46.3),
            (5.9, slow_left, 46.3),
            (0.01, fast_right, 0.03),
            (5.9, fast_left, 0.03),
        ]
        .map(|(density, velocity, pressure)| EulerPrimitive { density, velocity, pressure })
        .to_vec()
    }

    fn inadmissible_states() -> Vec<EulerPrimitive> {
        [
            (0.0, 0.1, 1.1),
            (-0.7, 0.1, 1.1),
            (0.7, 0.1, 0.0),
            (0.7, 0.1, -1.1),
            (-0.7, 0.1, -1.1),
            (f64::NAN, 0.1, 1.1),
            (0.7, f64::INFINITY, 1.1),
            (0.7, 0.1, f64::NAN),
        ]
        .map(|(density, along_x, pressure)| EulerPrimitive {
            density,
            velocity: [along_x, -0.7, 1.3],
            pressure,
        })
        .to_vec()
    }

    fn conserved_values(state: EulerConserved) -> Vec<f64> {
        let [first, second, third] = state.momentum;
        vec![state.density, first, second, third, state.energy]
    }

    fn primitive_values(state: EulerPrimitive) -> Vec<f64> {
        let [first, second, third] = state.velocity;
        vec![state.density, first, second, third, state.pressure]
    }

    fn parameter_values(parameters: EulerParameters) -> Vec<f64> {
        vec![parameters.gamma()]
    }

    /// The density is copied. A velocity component is multiplied by ρ and divided by it: two
    /// roundings.
    ///
    /// The pressure comes from E = p/(γ − 1) + K and back as (γ − 1)(E − K′), where K = ½ρ|v|² and
    /// K′ is K of the velocity that went there and back. γ − 1 is exact for γ in [1, 2].
    ///
    /// - p/(γ − 1) carries 2 roundings into E: the quotient and the sum.
    /// - K carries 5 into E: a square, two sums and a product, and the sum in E.
    /// - K′ carries 8: those first four, and two of the velocity, which the square doubles.
    /// - The difference and the last product round the pressure twice more.
    ///
    /// So the error is at most 4 roundings of p and 13 of (γ − 1)K, less than 13 of (γ − 1)E.
    fn round_trip_margins(state: EulerPrimitive, parameters: &EulerParameters) -> Vec<f64> {
        let energy = Self::conserved_from_primitive(state, parameters).energy;
        let [first, second, third] = state.velocity.map(|value| roundings(2) * value.abs());
        vec![0.0, first, second, third, roundings(13) * (parameters.gamma() - 1.0) * energy]
    }
}

impl Sampled for ShallowWater {
    const DIRECTIONS: &'static [Direction] = &[Direction::AlongX, Direction::AlongY];
    const NAME: &'static str = "shallow water";

    fn parameters() -> Vec<ShallowWaterParameters> {
        [0.3, 9.8].map(ShallowWaterParameters::new).to_vec()
    }

    fn states() -> Vec<ShallowWaterPrimitive> {
        let mut states = Vec::new();
        for (depth, bed) in [(0.003, 0.7), (0.9, 0.0), (1.7, -0.3), (5.3, 0.1)] {
            states.extend(VELOCITIES.map(|[along_x, along_y, _]| ShallowWaterPrimitive {
                depth,
                velocity: [along_x, along_y],
                bed,
            }));
        }
        states
    }

    /// Each velocity once, and each depth with its bed. Beside the state at rest, one is slower and
    /// one faster than the celerity in each direction. Between two of them are fans of two
    /// shocks, of two rarefactions and of one of each, and one that opens a dry bed.
    fn few_states() -> Vec<ShallowWaterPrimitive> {
        let [rest, slow_right, slow_left, fast_right, fast_left] = VELOCITIES;
        [
            (0.9, rest, 0.0),
            (5.3, slow_right, 0.1),
            (5.3, slow_left, 0.1),
            (0.003, fast_right, 0.7),
            (1.7, fast_left, -0.3),
        ]
        .map(|(depth, [along_x, along_y, _], bed)| ShallowWaterPrimitive {
            depth,
            velocity: [along_x, along_y],
            bed,
        })
        .to_vec()
    }

    fn inadmissible_states() -> Vec<ShallowWaterPrimitive> {
        [
            (0.0, 0.1, 0.7),
            (-0.9, 0.1, 0.7),
            (f64::NAN, 0.1, 0.7),
            (0.9, f64::INFINITY, 0.7),
            (0.9, 0.1, f64::NAN),
        ]
        .map(|(depth, along_x, bed)| ShallowWaterPrimitive {
            depth,
            velocity: [along_x, -0.7],
            bed,
        })
        .to_vec()
    }

    fn conserved_values(state: ShallowWaterConserved) -> Vec<f64> {
        let [first, second] = state.momentum;
        vec![state.depth, first, second, state.bed]
    }

    fn primitive_values(state: ShallowWaterPrimitive) -> Vec<f64> {
        let [first, second] = state.velocity;
        vec![state.depth, first, second, state.bed]
    }

    fn parameter_values(parameters: ShallowWaterParameters) -> Vec<f64> {
        vec![parameters.gravity()]
    }

    /// The depth and the bed are copied. A velocity component is multiplied by h and divided by it:
    /// two roundings.
    fn round_trip_margins(
        state: ShallowWaterPrimitive,
        _parameters: &ShallowWaterParameters,
    ) -> Vec<f64> {
        let [first, second] = state.velocity.map(|value| roundings(2) * value.abs());
        vec![0.0, first, second, 0.0]
    }
}

/// The bits of `values`.
fn bits(values: &[f64]) -> Vec<u64> {
    values.iter().map(|value| value.to_bits()).collect()
}

/// The two values that a check compares, variable by variable, named at the call site.
struct Compared<'a> {
    /// The values that the system or the solver gave.
    found: &'a [f64],
    /// The values that they must be close to.
    expected: &'a [f64],
}

/// Asserts that each value found is within its margin of the one expected. A NaN fails.
fn assert_within(compared: &Compared<'_>, margins: &[f64], case: &str) {
    let Compared { found, expected } = compared;
    assert_eq!(found.len(), expected.len(), "{case}: as many variables");
    assert_eq!(found.len(), margins.len(), "{case}: a margin for each variable");
    for ((value, wanted), margin) in found.iter().zip(*expected).zip(margins) {
        let error = (value - wanted).abs();
        assert!(
            error <= *margin,
            "{case}: {value:e} is {error:e} from {wanted:e}, over {margin:e}"
        );
    }
}

/// The conversions undo each other up to rounding, and an admissible state is not refused on the
/// way. [`check_refusals`] has the states that are not admissible.
fn check_conversions<S: Sampled>(state: S::Primitive, parameters: &S::Parameters, case: &str) {
    assert!(S::is_admissible(state, parameters), "{case}: the state is admissible");
    let conserved = S::conserved_from_primitive(state, parameters);
    assert!(conserved.is_finite(), "{case}: the conserved state is finite");
    let refused = S::inadmissible_variable(conserved, parameters);
    assert!(refused.is_none(), "{case}: an admissible state is refused: {refused:?}");
    let back = S::primitive_from_conserved(conserved, parameters);
    assert!(S::is_admissible(back, parameters), "{case}: a state not refused is admissible");
    let margins = S::round_trip_margins(state, parameters);
    let (found, expected) = (S::primitive_values(back), S::primitive_values(state));
    assert_within(&Compared { found: &found, expected: &expected }, &margins, case);

    // NaN times any value is NaN, so no variable of this state is finite.
    let not_finite = S::inadmissible_variable(conserved * f64::NAN, parameters);
    assert!(not_finite.is_some(), "{case}: a state that is not finite is refused");
}

/// A state that is not admissible is refused, and a conserved state that is not refused converts to
/// an admissible one.
///
/// The conserved states are the differences of any two of the `states`. Where a system needs a
/// positive density or depth, a state less itself has 0 there and has to be refused. The other
/// differences have both signs, and some of [`Euler`]'s have a positive density and too little
/// energy for a positive pressure.
fn check_refusals<S: Sampled>(states: &[S::Primitive], parameters: &S::Parameters, case: &str) {
    for state in S::inadmissible_states() {
        let values = S::primitive_values(state);
        assert!(!S::is_admissible(state, parameters), "{case}: {values:?} is not admissible");
    }
    for &first in states {
        for &second in states {
            let subtracted = S::conserved_from_primitive(second, parameters);
            let conserved = S::conserved_from_primitive(first, parameters) - subtracted;
            if S::inadmissible_variable(conserved, parameters).is_none() {
                let primitive = S::primitive_from_conserved(conserved, parameters);
                let values = S::conserved_values(conserved);
                assert!(
                    S::is_admissible(primitive, parameters),
                    "{case}: {values:?} is not refused, so it converts to an admissible state"
                );
            }
        }
    }
}

/// The face frame only moves values, the way back undoes it bit for bit, both ways round, and the
/// conversions give the same bits in every frame.
///
/// Without the last a rotated problem would not keep its bits (ADR-0042, point 4): the solver
/// converts a cell's state in the global frame, and the Riemann solver converts the states of a
/// face in the face frame.
fn check_face_frame<S: Sampled>(state: S::Primitive, parameters: &S::Parameters, case: &str) {
    let conserved = S::conserved_from_primitive(state, parameters);
    let primitive = S::primitive_from_conserved(conserved, parameters);
    for &direction in S::DIRECTIONS {
        let along = format!("{case}, {direction:?}");
        assert_frame_undone(state, direction, S::primitive_values, &along);
        assert_frame_undone(conserved, direction, S::conserved_values, &along);
        assert_frame_undone(*parameters, direction, S::parameter_values, &along);

        let face = parameters.to_face_frame(direction);
        let conserved_found = S::conserved_from_primitive(state.to_face_frame(direction), &face);
        let conserved_moved = conserved.to_face_frame(direction);
        assert_eq!(
            bits(&S::conserved_values(conserved_found)),
            bits(&S::conserved_values(conserved_moved)),
            "{along}: the conserved state",
        );
        let primitive_found = S::primitive_from_conserved(conserved_moved, &face);
        assert_eq!(
            bits(&S::primitive_values(primitive_found)),
            bits(&S::primitive_values(primitive.to_face_frame(direction))),
            "{along}: the primitive state",
        );
    }
}

/// Asserts that the frame of `direction` only moves the values of `quantity`, and that the way back
/// undoes it bit for bit, both ways round.
fn assert_frame_undone<Q: FaceFrame>(
    quantity: Q,
    direction: Direction,
    values: impl Fn(Q) -> Vec<f64>,
    case: &str,
) {
    let original = bits(&values(quantity));
    let face = quantity.to_face_frame(direction);
    let global = quantity.to_global_frame(direction);
    assert_eq!(bits(&values(face.to_global_frame(direction))), original, "{case}: and back");
    assert_eq!(bits(&values(global.to_face_frame(direction))), original, "{case}: from the face");
    let sorted = |mut unsorted: Vec<u64>| {
        unsorted.sort_unstable();
        unsorted
    };
    assert_eq!(sorted(bits(&values(face))), sorted(original), "{case}: the values only move");
}

/// The signal range is ordered and lies within `signal_speed_max` of 0.
///
/// This needs no margin. A range such as [u − c, u + c] is rounded from the same u and c as the
/// bound |u| + c, and |u ± c| ≤ |u| + c stays true when both sides are rounded to nearest, which
/// is monotone.
fn check_signal_range<S: Sampled>(state: S::Primitive, parameters: &S::Parameters, case: &str) {
    let range = S::signal_range(state, parameters);
    let bound = S::signal_speed_max(state, parameters);
    assert!(bound.is_finite(), "{case}: the bound {bound} must be finite");
    assert!(range.lower <= range.upper, "{case}: {range:?} must be ordered");
    assert!(range.lower >= -bound, "{case}: {range:?} must be within {bound}");
    assert!(range.upper <= bound, "{case}: {range:?} must be within {bound}");
}

/// The flux of the generic solvers between equal states is the physical flux, and their checks
/// hold.
///
/// - LLF gives it bit for bit: ½(f + f) is f, and the jump of the states is 0.
/// - HLLE gives `f w_l + f w_r`, where `w_l + w_r` is 1 and neither weight is negative. Each
///   product carries the rounding of b⁺ − b⁻, of the quotient and of the product, and the sum adds
///   one: 4 roundings of f. Nothing cancels, since both products have the sign of f.
fn check_equal_states<S: Sampled>(state: S::Primitive, parameters: &S::Parameters, case: &str) {
    let physical = S::conserved_values(S::flux_physical(state, parameters));
    let llf = <LocalLaxFriedrichs as RiemannSolver<S>>::flux(state, state, parameters);
    assert!(llf.checks_pass, "{case}: LLF's checks hold");
    assert_eq!(bits(&S::conserved_values(llf.flux)), bits(&physical), "{case}: LLF is consistent");

    let hlle = <Hlle as RiemannSolver<S>>::flux(state, state, parameters);
    assert!(hlle.checks_pass, "{case}: HLLE's checks hold");
    let margins: Vec<f64> = physical.iter().map(|flux| roundings(4) * flux.abs()).collect();
    let found = S::conserved_values(hlle.flux);
    assert_within(&Compared { found: &found, expected: &physical }, &margins, case);
}

/// The bounds on the fan between any two of the `states` are finite, ordered, and hold the signal
/// range of both: that is what the flag of LLF and of HLLE says (`kernels::riemann`).
fn check_fans<S: Sampled>(states: &[S::Primitive], parameters: &S::Parameters, case: &str) {
    for &left in states {
        for &right in states {
            let sides = [S::primitive_values(left), S::primitive_values(right)];
            let speeds = S::signal_speeds(left, right, parameters);
            assert!(!speeds.is_unbounded(), "{case}: {sides:?} have finite bounds");
            let llf = <LocalLaxFriedrichs as RiemannSolver<S>>::flux(left, right, parameters);
            assert!(llf.checks_pass, "{case}: LLF's checks between {sides:?}");
            let hlle = <Hlle as RiemannSolver<S>>::flux(left, right, parameters);
            assert!(hlle.checks_pass, "{case}: HLLE's checks between {sides:?}");
        }
    }
}

/// Runs every check on every state and all parameters of the system `S`.
fn check_system<S: Sampled>() {
    check_system_on::<S>(&S::states());
}

/// Runs every check on the few states and all parameters of the system `S`.
fn check_system_on_few_states<S: Sampled>() {
    let all: Vec<_> =
        S::states().into_iter().map(|state| bits(&S::primitive_values(state))).collect();
    let few = S::few_states();
    for &state in &few {
        let values = S::primitive_values(state);
        assert!(all.contains(&bits(&values)), "{}: {values:?} is one of all the states", S::NAME);
    }
    check_system_on::<S>(&few);
}

/// Runs every check on each of the `states`, and on each pair of them, with all parameters of the
/// system `S`.
///
/// The checks of the flux and the signal speeds take the states and the parameters as those of an x
/// face, whose frame is the global one. [`check_face_frame`] ties the other frames to it.
fn check_system_on<S: Sampled>(states: &[S::Primitive]) {
    assert!(states.len() > 1, "{}: there are states to check", S::NAME);
    assert!(!S::inadmissible_states().is_empty(), "{}: there are states to refuse", S::NAME);
    assert!(!S::DIRECTIONS.is_empty(), "{}: there is a direction to check", S::NAME);
    assert!(!S::parameters().is_empty(), "{}: there are parameters to check", S::NAME);
    let zeros = S::conserved_values(S::Conserved::ZERO);
    assert_eq!(bits(&zeros), vec![0; zeros.len()], "{}: `ZERO` is zero", S::NAME);
    for parameters in S::parameters() {
        let with = format!("{} with {:?}", S::NAME, S::parameter_values(parameters));
        for &state in states {
            let case = format!("{with}, {:?}", S::primitive_values(state));
            check_conversions::<S>(state, &parameters, &case);
            check_face_frame::<S>(state, &parameters, &case);
            check_signal_range::<S>(state, &parameters, &case);
            check_equal_states::<S>(state, &parameters, &case);
        }
        check_refusals::<S>(states, &parameters, &with);
        check_fans::<S>(states, &parameters, &with);
    }
}

// Goal: every equation system does what the generic solvers and the time loop ask of it, whatever
// its equations (ADR-20261225-0807). Method: one set of generic checks on states at rest, slower
// and faster than their waves and of both signs, most of which round. Each margin is derived where
// it is used, and the module doc says what the checks cannot show.
#[test]
#[cfg_attr(
    miri,
    ignore = "takes 18 min per seed on GitHub's runner, of the job's 45 for four seeds: the test \
              on a few states runs the same checks"
)]
fn every_system_passes_the_checks_of_the_interface() {
    check_system::<Advection>();
    check_system::<Burgers>();
    check_system::<Euler>();
    check_system::<ShallowWater>();
}

// Goal: every check of the interface also runs where the test above is too slow to run.
// Method: the same checks and parameters on a few of the same states. All pairs of states are
// checked, so their number sets the time. The test asserts that they are among the states above.
#[test]
fn a_few_states_of_every_system_pass_the_checks_of_the_interface() {
    check_system_on_few_states::<Advection>();
    check_system_on_few_states::<Burgers>();
    check_system_on_few_states::<Euler>();
    check_system_on_few_states::<ShallowWater>();
}
