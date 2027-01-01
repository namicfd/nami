//! Linear advection as an equation system (ADR-0037).
//!
//! The system is ∂u/∂t + a·∇u = 0 for one scalar u and a constant velocity a (the M0 plan,
//! `docs/exec-plans/active/m0-advection/plan.md`, Problem). The scalar is both the conserved and
//! the primitive variable. The velocity is a parameter, and it is the only vector, so it is what
//! the face frame permutes. Along a face normal n the flux is F·n = (a·n) u, and the one wave of
//! the Riemann fan moves at a·n (*Finite Volume Methods for Hyperbolic Problems*, 2002,
//! § 2.1 and § 4.10).

use core::ops::{Add, Mul, Sub};

use crate::system::{
    AdmissibleStates, Direction, EquationSystem, FaceFrame, Finite, InadmissibleVariable,
    SignalSpeeds, WaveSpeedBounds, Zero,
};

/// Linear advection of one scalar at a constant velocity.
#[derive(Clone, Copy, Debug)]
pub struct Advection;

/// The state of linear advection: the scalar u, conserved and primitive at once. As a flux it
/// holds (a·n) u.
#[derive(Clone, Copy, Debug)]
pub struct Scalar {
    /// The value of u, or of its flux.
    pub value: f64,
}

/// The parameters of linear advection: the velocity a, in the global frame or a face frame.
#[derive(Clone, Copy, Debug)]
pub struct AdvectionParameters {
    /// The components of a, `[x, y, z]` in the global frame, normal first in a face frame.
    pub velocity: [f64; 3],
}

impl AdvectionParameters {
    /// The component of the velocity along the face normal, for parameters in the face frame.
    #[must_use]
    pub fn velocity_normal(&self) -> f64 {
        let [normal, _, _] = self.velocity;
        debug_assert!(normal.is_finite(), "the advection velocity must be finite");
        normal
    }
}

impl FaceFrame for Scalar {
    /// A scalar has no vector component, so the face frame leaves it as it is.
    fn to_face_frame(self, _direction: Direction) -> Self {
        self
    }

    /// A scalar has no vector component, so the face frame leaves it as it is.
    fn to_global_frame(self, _direction: Direction) -> Self {
        self
    }
}

impl FaceFrame for AdvectionParameters {
    fn to_face_frame(self, direction: Direction) -> Self {
        Self { velocity: direction.to_face_frame(self.velocity) }
    }

    fn to_global_frame(self, direction: Direction) -> Self {
        Self { velocity: direction.to_global_frame(self.velocity) }
    }
}

impl Finite for Scalar {
    fn is_finite(&self) -> bool {
        self.value.is_finite()
    }
}

impl Zero for Scalar {
    const ZERO: Self = Self { value: 0.0 };
}

impl Add for Scalar {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self { value: self.value + rhs.value }
    }
}

impl Sub for Scalar {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self { value: self.value - rhs.value }
    }
}

impl Mul<f64> for Scalar {
    type Output = Self;

    fn mul(self, rhs: f64) -> Self {
        Self { value: self.value * rhs }
    }
}

impl EquationSystem for Advection {
    type Conserved = Scalar;
    type Parameters = AdvectionParameters;
    type Primitive = Scalar;

    /// The scalar is its own primitive variable.
    fn primitive_from_conserved(conserved: Scalar, parameters: &AdvectionParameters) -> Scalar {
        debug_assert!(conserved.value.is_finite(), "the advected scalar must be finite");
        debug_assert!(
            parameters.velocity.iter().all(|component| component.is_finite()),
            "the advection velocity must be finite",
        );
        conserved
    }

    /// The scalar is its own conserved variable.
    fn conserved_from_primitive(primitive: Scalar, parameters: &AdvectionParameters) -> Scalar {
        debug_assert!(primitive.value.is_finite(), "the advected scalar must be finite");
        debug_assert!(
            parameters.velocity.iter().all(|component| component.is_finite()),
            "the advection velocity must be finite",
        );
        primitive
    }

    /// F·n = (a·n) u.
    ///
    /// It is not finite where it is too large for an `f64`. The solvers fold that into their flag
    /// (`crate::riemann`, A flux that is not finite).
    fn flux_physical(primitive: Scalar, parameters: &AdvectionParameters) -> Scalar {
        debug_assert!(primitive.value.is_finite(), "the advected scalar must be finite");
        Scalar { value: parameters.velocity_normal() * primitive.value }
    }

    /// The magnitude |a·n| of the speed of the one wave, whatever the state.
    fn signal_speed_max(primitive: Scalar, parameters: &AdvectionParameters) -> f64 {
        debug_assert!(primitive.value.is_finite(), "the advected scalar must be finite");
        parameters.velocity_normal().abs()
    }
}

impl WaveSpeedBounds for Advection {
    /// The fan is one wave at a·n, so a·n bounds it from both sides, and the bounds are exact.
    fn signal_speeds(
        left: Scalar,
        right: Scalar,
        parameters: &AdvectionParameters,
    ) -> SignalSpeeds {
        debug_assert!(left.value.is_finite(), "the left state must be finite");
        debug_assert!(right.value.is_finite(), "the right state must be finite");
        let speed = parameters.velocity_normal();
        SignalSpeeds { lower: speed, upper: speed }
    }

    /// The one wave moves at a·n, whatever the state, so the range is the point a·n.
    fn signal_range(primitive: Scalar, parameters: &AdvectionParameters) -> SignalSpeeds {
        debug_assert!(primitive.value.is_finite(), "the advected scalar must be finite");
        let speed = parameters.velocity_normal();
        SignalSpeeds { lower: speed, upper: speed }
    }
}

impl AdmissibleStates for Advection {
    /// Every finite state is admissible: u has no sign or range to keep.
    fn is_admissible(primitive: Scalar, _parameters: &AdvectionParameters) -> bool {
        primitive.is_finite()
    }

    /// The variable refused is u, if it is not finite.
    fn inadmissible_variable(
        conserved: Scalar,
        _parameters: &AdvectionParameters,
    ) -> Option<InadmissibleVariable> {
        let refused = InadmissibleVariable { name: "u", value: conserved.value };
        (!conserved.is_finite()).then_some(refused)
    }
}

#[cfg(test)]
mod tests {
    use super::{Advection, AdvectionParameters, Scalar};
    use crate::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
    use crate::system::{AdmissibleStates, Direction, EquationSystem, FaceFrame, WaveSpeedBounds};

    /// A velocity with distinct, exactly representable components of both signs.
    const VELOCITY: [f64; 3] = [0.5, -2.0, 4.0];

    /// The global velocity in the frame of a face normal to `direction`.
    fn face_parameters(direction: Direction) -> AdvectionParameters {
        AdvectionParameters { velocity: VELOCITY }.to_face_frame(direction)
    }

    // Goal: the flux along the face normal is (a·n) u, with the normal component that the face
    // frame put first, so each direction picks its own component of a. The products are exact,
    // and the last case checks one that rounds against the plain product.
    #[test]
    fn flux_is_normal_speed_times_state() {
        let state = Scalar { value: 3.0 };
        let fluxes = Direction::ALL.map(|direction| {
            Advection::flux_physical(state, &face_parameters(direction)).value.to_bits()
        });
        assert_eq!(fluxes, [1.5_f64, -6.0, 12.0].map(f64::to_bits), "x, y and z faces");

        let parameters = AdvectionParameters { velocity: [0.1, 7.0, -7.0] };
        let flux = Advection::flux_physical(Scalar { value: 0.3 }, &parameters);
        assert_eq!(flux.value.to_bits(), (0.1_f64 * 0.3).to_bits(), "a rounded product");
    }

    // Goal: the bound on the signal speed is |a·n| for either sign of a·n, and the fan's bounds
    // are a·n on both sides, whatever the states: linear advection has one wave.
    #[test]
    fn wave_speed_bound_is_the_normal_speed_magnitude() {
        let left = Scalar { value: -1.0 };
        let right = Scalar { value: 5.0 };
        for (direction, speed) in Direction::ALL.into_iter().zip(VELOCITY) {
            let parameters = face_parameters(direction);
            let bound = Advection::signal_speed_max(right, &parameters);
            assert_eq!(bound.to_bits(), speed.abs().to_bits(), "|a·n|, {direction:?}");
            let speeds = Advection::signal_speeds(left, right, &parameters);
            assert_eq!(speeds.lower.to_bits(), speed.to_bits(), "lower, {direction:?}");
            assert_eq!(speeds.upper.to_bits(), speed.to_bits(), "upper, {direction:?}");
        }
    }

    // Goal: the signed range of a state's signal speeds is the point a·n, for either sign of a·n
    // and whatever the state, bit for bit: linear advection has one wave.
    #[test]
    fn the_signal_range_of_a_state_is_its_normal_speed() {
        for (direction, speed) in Direction::ALL.into_iter().zip(VELOCITY) {
            let parameters = face_parameters(direction);
            for value in [-1.0, 0.0, 5.0] {
                let range = Advection::signal_range(Scalar { value }, &parameters);
                assert_eq!(range.lower.to_bits(), speed.to_bits(), "lower, {direction:?}, {value}");
                assert_eq!(range.upper.to_bits(), speed.to_bits(), "upper, {direction:?}, {value}");
            }
        }
    }

    // Goal: a NaN state fails in its signal range (checked builds).
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the advected scalar must be finite")]
    fn nan_state_is_rejected_by_the_signal_range() {
        let parameters = face_parameters(Direction::AlongZ);
        let range = Advection::signal_range(Scalar { value: f64::NAN }, &parameters);
        unreachable!("the range must panic, not return {range:?}");
    }

    // Goal: the scalar is its own primitive and conserved variable, and the face frame leaves it
    // unchanged, bitwise.
    #[test]
    fn scalar_converts_and_permutes_to_itself() {
        let state = Scalar { value: -0.7 };
        let parameters = face_parameters(Direction::AlongY);
        let primitive = Advection::primitive_from_conserved(state, &parameters);
        let conserved = Advection::conserved_from_primitive(state, &parameters);
        assert_eq!(primitive.value.to_bits(), state.value.to_bits(), "to primitive");
        assert_eq!(conserved.value.to_bits(), state.value.to_bits(), "to conserved");
        for direction in Direction::ALL {
            let face = state.to_face_frame(direction);
            let global = state.to_global_frame(direction);
            assert_eq!(face.value.to_bits(), state.value.to_bits(), "to face, {direction:?}");
            assert_eq!(global.value.to_bits(), state.value.to_bits(), "to global, {direction:?}");
        }
    }

    // Goal: the arithmetic that a generic Riemann solver uses acts on the value, as on an `f64`.
    #[test]
    fn scalar_arithmetic_acts_on_the_value() {
        let left = Scalar { value: 1.25 };
        let right = Scalar { value: 0.5 };
        assert_eq!((left + right).value.to_bits(), 1.75_f64.to_bits(), "sum");
        assert_eq!((left - right).value.to_bits(), 0.75_f64.to_bits(), "difference");
        assert_eq!((left * 0.1).value.to_bits(), (1.25_f64 * 0.1).to_bits(), "scaling");
    }

    // Goal: a NaN state fails in the flux, not three kernels later (checked builds).
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the advected scalar must be finite")]
    fn nan_state_is_rejected_by_the_flux() {
        let flux = Advection::flux_physical(
            Scalar { value: f64::NAN },
            &face_parameters(Direction::AlongX),
        );
        unreachable!("the flux must panic, not return {flux:?}");
    }

    // Goal: a flux that overflows from finite inputs is rejected by the flag of both solvers that
    // run advection, in every build and with no panic at the face, so that the row's assertion can
    // name the cell, as `a_velocity_that_overflows_the_flux_names_the_cell_and_the_cause` of the
    // solver's time loop shows. Method: the product of 1e300 and 1e300 is ∞ in `f64`, on both sides
    // of the face and on one side only, whichever side the wave comes from.
    #[test]
    fn overflowing_flux_is_rejected() {
        let (huge, one) = (Scalar { value: 1.0e300 }, Scalar { value: 1.0 });
        let pairs = [(huge, huge), (huge, one), (one, huge)];
        let cases = [1.0e300, -1.0e300].into_iter().flat_map(|speed| {
            let parameters = AdvectionParameters { velocity: [speed, 0.0, 0.0] };
            pairs.map(|(left, right)| (parameters, left, right))
        });
        for (parameters, left, right) in cases {
            let physical = Advection::flux_physical(huge, &parameters);
            assert!(physical.value.is_infinite(), "{parameters:?}: {physical:?}");
            let llf =
                <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(left, right, &parameters);
            let hlle = <Hlle as RiemannSolver<Advection>>::flux(left, right, &parameters);
            for (face, solver) in [(llf, "LLF"), (hlle, "HLLE")] {
                assert!(!face.checks_pass, "{solver}, {parameters:?}, {left:?}, {right:?}");
                assert!(!face.flux.value.is_finite(), "{solver}, {left:?}, {right:?}: {face:?}");
            }
        }
    }

    // Goal: a NaN in a transverse component of the velocity fails in the conversion to
    // primitive variables, which sees every component, not only the normal one (checked builds).
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the advection velocity must be finite")]
    fn nan_transverse_velocity_is_rejected_by_the_conversion_to_primitive() {
        let parameters = AdvectionParameters { velocity: [1.0, f64::NAN, 1.0] };
        let primitive = Advection::primitive_from_conserved(Scalar { value: 1.0 }, &parameters);
        unreachable!("the conversion must panic, not return {primitive:?}");
    }

    // Goal: a NaN in a transverse component of the velocity fails in the conversion to
    // conserved variables, which sees every component, not only the normal one (checked builds).
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the advection velocity must be finite")]
    fn nan_transverse_velocity_is_rejected_by_the_conversion_to_conserved() {
        let parameters = AdvectionParameters { velocity: [1.0, 1.0, f64::NAN] };
        let conserved = Advection::conserved_from_primitive(Scalar { value: 1.0 }, &parameters);
        unreachable!("the conversion must panic, not return {conserved:?}");
    }

    // Goal: a NaN velocity fails in the bound on the signal speed (checked builds).
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the advection velocity must be finite")]
    fn nan_velocity_is_rejected_by_the_speed_bound() {
        let parameters = AdvectionParameters { velocity: [f64::NAN, 1.0, 1.0] };
        let bound = Advection::signal_speed_max(Scalar { value: 1.0 }, &parameters);
        unreachable!("the bound must panic, not return {bound}");
    }

    // Goal: every finite state is admissible, whatever its sign or size, as a primitive and as a
    // conserved state, and a state that is not finite is not: the refusal names u and its value.
    #[test]
    fn every_finite_state_is_admissible() {
        let parameters = face_parameters(Direction::AlongX);
        for value in
            [0.0, -0.0, 1.5, -1.5, f64::MIN_POSITIVE, f64::from_bits(1), f64::MAX, f64::MIN]
        {
            let state = Scalar { value };
            assert!(Advection::is_admissible(state, &parameters), "{value:e} is admissible");
            let refused = Advection::inadmissible_variable(state, &parameters);
            assert!(refused.is_none(), "{value:e} is not refused: {refused:?}");
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let state = Scalar { value };
            assert!(!Advection::is_admissible(state, &parameters), "{value} is not admissible");
            let refused = Advection::inadmissible_variable(state, &parameters)
                .expect("a state that is not finite is refused");
            assert_eq!(refused.name, "u", "the variable that is not finite");
            assert_eq!(refused.value.to_bits(), value.to_bits(), "its value");
        }
    }
}
