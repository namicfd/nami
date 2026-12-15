//! Riemann solvers (ADR-0037).
//!
//! A Riemann solver gives the numerical flux at one face from the states on its two sides. It
//! works in the face frame (`crate::system`), so one implementation serves faces in every
//! direction, and it is called in a loop over a row (ADR-0043). Its checks run once per face, so
//! they are `debug_assert!` (ADR-0004, ADR-0043). A solver asserts that its flux is finite, and
//! the update asserts it again, in every build, on the rows of fluxes it reads
//! (`crate::update`): the pair that ADR-0004 asks for across the boundary. In release builds,
//! where the solver's checks are off, the update's check still stops a flux that is not
//! finite.
//!
//! The local Lax-Friedrichs (LLF, or Rusanov) flux is implemented once, for every system with
//! wave-speed bounds (ADR-0037, point 2).

use crate::math;
use crate::system::{EquationSystem, Finite, WaveSpeedBounds};

/// The numerical flux at a face for the equation system `E`.
pub trait RiemannSolver<E: EquationSystem> {
    /// The numerical flux along the face normal between the primitive states `left` and
    /// `right`. The states and parameters are in the face frame, `left` on the side the normal
    /// points away from.
    fn flux(left: E::Primitive, right: E::Primitive, parameters: &E::Parameters) -> E::Conserved;
}

/// The local Lax-Friedrichs flux.
///
/// It is `F = ½ (f(U_l) + f(U_r)) − ½ s (U_r − U_l)`, where f is the physical flux along the
/// face normal and s bounds the speed of every wave of the Riemann fan in magnitude
/// (*Finite Volume Methods for Hyperbolic Problems*, 2002, § 12.5).
///
/// s is the larger magnitude of the system's two bounds on the fan. The flux is consistent,
/// F(U, U) = f(U), and for linear advection, where s = |a·n|, it equals the upwind flux up to
/// round-off.
#[derive(Clone, Copy, Debug)]
pub struct LocalLaxFriedrichs;

impl<E: WaveSpeedBounds> RiemannSolver<E> for LocalLaxFriedrichs {
    fn flux(left: E::Primitive, right: E::Primitive, parameters: &E::Parameters) -> E::Conserved {
        let speeds = E::signal_speeds(left, right, parameters);
        debug_assert!(speeds.lower.is_finite(), "the fan's lower bound must be finite");
        debug_assert!(speeds.upper.is_finite(), "the fan's upper bound must be finite");
        debug_assert!(speeds.lower <= speeds.upper, "the fan's bounds must be ordered");
        let speed = math::max(speeds.lower.abs(), speeds.upper.abs());
        debug_assert!(
            speed >= E::signal_speed_max(left, parameters),
            "the LLF speed must bound the left state's signal speed",
        );
        debug_assert!(
            speed >= E::signal_speed_max(right, parameters),
            "the LLF speed must bound the right state's signal speed",
        );

        let flux_left = E::flux_physical(left, parameters);
        let flux_right = E::flux_physical(right, parameters);
        let state_left = E::conserved_from_primitive(left, parameters);
        let state_right = E::conserved_from_primitive(right, parameters);
        let flux = (flux_left + flux_right) * 0.5 - (state_right - state_left) * (0.5 * speed);
        debug_assert!(
            flux.is_finite(),
            "the LLF flux must be finite; NaN is always a bug (ADR-0005)"
        );
        flux
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalLaxFriedrichs, RiemannSolver};
    use crate::advection::{Advection, AdvectionParameters, Scalar};
    use crate::system::{Direction, EquationSystem, FaceFrame, SignalSpeeds, WaveSpeedBounds};

    /// Linear advection whose bounds on the fan are whatever its parameters report, so that a
    /// test can hand LLF bounds that are wrong. Its bound on a state's signal speed,
    /// |a·n| |u|, grows with the state, so that a test can make only one side's bound fail.
    #[derive(Clone, Copy, Debug)]
    struct Misreported;

    /// The parameters of [`Misreported`]: the velocity, and the bounds it reports.
    #[derive(Clone, Copy, Debug)]
    struct MisreportedParameters {
        /// The true advection parameters.
        advection: AdvectionParameters,
        /// The bounds that `signal_speeds` reports, whatever the velocity.
        speeds: SignalSpeeds,
    }

    impl FaceFrame for MisreportedParameters {
        fn to_face_frame(self, direction: Direction) -> Self {
            Self { advection: self.advection.to_face_frame(direction), speeds: self.speeds }
        }

        fn to_global_frame(self, direction: Direction) -> Self {
            Self { advection: self.advection.to_global_frame(direction), speeds: self.speeds }
        }
    }

    impl EquationSystem for Misreported {
        type Conserved = Scalar;
        type Parameters = MisreportedParameters;
        type Primitive = Scalar;

        fn primitive_from_conserved(
            conserved: Scalar,
            parameters: &MisreportedParameters,
        ) -> Scalar {
            Advection::primitive_from_conserved(conserved, &parameters.advection)
        }

        fn conserved_from_primitive(
            primitive: Scalar,
            parameters: &MisreportedParameters,
        ) -> Scalar {
            Advection::conserved_from_primitive(primitive, &parameters.advection)
        }

        fn flux_physical(primitive: Scalar, parameters: &MisreportedParameters) -> Scalar {
            Advection::flux_physical(primitive, &parameters.advection)
        }

        fn signal_speed_max(primitive: Scalar, parameters: &MisreportedParameters) -> f64 {
            Advection::signal_speed_max(primitive, &parameters.advection) * primitive.value.abs()
        }
    }

    impl WaveSpeedBounds for Misreported {
        fn signal_speeds(
            _left: Scalar,
            _right: Scalar,
            parameters: &MisreportedParameters,
        ) -> SignalSpeeds {
            parameters.speeds
        }
    }

    /// Advection along x at `speed`.
    fn along_x(speed: f64) -> AdvectionParameters {
        AdvectionParameters { velocity: [speed, 0.0, 0.0] }
    }

    /// The states on either side of a face, named at the call site.
    #[derive(Clone, Copy)]
    struct Face {
        /// The state on the left of the face.
        left: f64,
        /// The state on the right of the face.
        right: f64,
    }

    /// The LLF flux of advection along x between the states on either side of `face`.
    fn llf(face: Face, speed: f64) -> f64 {
        let parameters = along_x(speed);
        let flux = <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(
            Scalar { value: face.left },
            Scalar { value: face.right },
            &parameters,
        );
        flux.value
    }

    // Goal: consistency. With equal states on both sides, LLF gives the physical flux bitwise,
    // in every direction and for both signs of the speed: the dissipation term is exactly zero
    // and the average of two equal fluxes is exact.
    #[test]
    fn llf_is_consistent_with_the_physical_flux() {
        let velocity = [0.3, -1.7, 2.9];
        for direction in Direction::ALL {
            let parameters = AdvectionParameters { velocity }.to_face_frame(direction);
            for value in [0.1, -2.5, 1.0e10] {
                let state = Scalar { value };
                let flux = <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(
                    state,
                    state,
                    &parameters,
                );
                let physical = Advection::flux_physical(state, &parameters);
                assert_eq!(
                    flux.value.to_bits(),
                    physical.value.to_bits(),
                    "{direction:?}, {value}"
                );
            }
        }
    }

    // Goal: for linear advection LLF is the upwind flux, a·n times the state on the side the
    // wave comes from (the M0 plan, Discretisation). The data are dyadic fractions, so every
    // operation is exact, the round-off is zero, and the comparison is bitwise.
    #[test]
    fn llf_for_advection_is_upwind_to_round_off() {
        let pairs = [(0.375, 1.25), (-3.0, 5.5), (2.0, 2.0), (0.0, -0.625)];
        for (left, right) in pairs {
            for speed in [0.75, 2.0] {
                let rightward = llf(Face { left, right }, speed);
                let leftward = llf(Face { left, right }, -speed);
                assert_eq!(rightward.to_bits(), (speed * left).to_bits(), "a > 0 takes the left");
                assert_eq!(leftward.to_bits(), (-speed * right).to_bits(), "a < 0 takes the right");
            }
        }
    }

    // Goal: mirror symmetry. Reflecting the problem swaps the states and reverses the speed, and
    // the flux must reverse with it bitwise: F(u_l, u_r; a) = −F(u_r, u_l; −a). The data round,
    // so the identity holds only if LLF treats both sides alike in every operation. A flux of
    // exactly zero would be the one exception, +0 against −0, and no case here gives one.
    #[test]
    fn llf_is_antisymmetric_under_mirroring() {
        let pairs = [(0.1, 0.7), (-1.3, 2.9), (1.0e-3, 1.0e3), (0.3, 0.3)];
        for (left, right) in pairs {
            for speed in [0.45, -1.1, 3.7] {
                let flux = llf(Face { left, right }, speed);
                let mirrored = llf(Face { left: right, right: left }, -speed);
                assert_eq!(flux.to_bits(), (-mirrored).to_bits(), "{left}, {right}, {speed}");
            }
        }
    }

    /// The LLF flux of [`Misreported`] between the states on either side of `face`, with velocity
    /// `speed` along the normal and the fan's bounds reported as `speeds`.
    fn misreported_flux(face: Face, speed: f64, speeds: SignalSpeeds) -> f64 {
        let parameters = MisreportedParameters { advection: along_x(speed), speeds };
        let flux = <LocalLaxFriedrichs as RiemannSolver<Misreported>>::flux(
            Scalar { value: face.left },
            Scalar { value: face.right },
            &parameters,
        );
        flux.value
    }

    // Goal: s is the larger magnitude of the two bounds, whichever of them it is, on one-sided
    // fans and on fans that straddle zero. In each case below LLF uses s = 5. The data are
    // dyadic, so the expected fluxes are exact: ½ (2 + 4) − ½ · 5 · (2 − 1) = 0.5 for a = 2,
    // and ½ (−2 − 4) − ½ · 5 · (2 − 1) = −5.5 for a = −2.
    #[test]
    fn llf_speed_is_the_larger_magnitude_of_the_bounds() {
        let fans = [
            (SignalSpeeds { lower: 2.0, upper: 5.0 }, 2.0, 0.5),
            (SignalSpeeds { lower: -2.0, upper: 5.0 }, 2.0, 0.5),
            (SignalSpeeds { lower: -5.0, upper: -2.0 }, -2.0, -5.5),
            (SignalSpeeds { lower: -5.0, upper: 2.0 }, -2.0, -5.5),
        ];
        for (speeds, speed, expected) in fans {
            let flux = misreported_flux(Face { left: 1.0, right: 2.0 }, speed, speeds);
            assert_eq!(flux.to_bits(), f64::to_bits(expected), "{speeds:?}");
        }
    }

    // Goal: bounds that understate the signal speed are rejected (checked builds). With states 3
    // and 1 at speed 2, `signal_speed_max` gives the bounds 6 and 2, so LLF's speed 4 bounds the
    // right state and not the left one (TIGER_STYLE.md, Physical admissibility).
    #[test]
    #[should_panic(expected = "the LLF speed must bound the left state's signal speed")]
    fn a_speed_below_the_bound_is_rejected() {
        let flux = misreported_flux(
            Face { left: 3.0, right: 1.0 },
            2.0,
            SignalSpeeds { lower: -4.0, upper: 4.0 },
        );
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the same check on the right state (checked builds). With states 1 and 3 at speed 2,
    // the bounds are 2 and 6, so LLF's speed 4 bounds the left state and not the right one.
    #[test]
    #[should_panic(expected = "the LLF speed must bound the right state's signal speed")]
    fn a_speed_below_the_right_bound_is_rejected() {
        let flux = misreported_flux(
            Face { left: 1.0, right: 3.0 },
            2.0,
            SignalSpeeds { lower: -4.0, upper: 4.0 },
        );
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the positive space of the same check. Bounds that reach the signal speed exactly,
    // or exceed it, pass, and LLF gives the physical flux of the equal states.
    #[test]
    fn a_speed_at_or_above_the_bound_is_accepted() {
        let exact = misreported_flux(
            Face { left: 1.0, right: 1.0 },
            2.0,
            SignalSpeeds { lower: 2.0, upper: 2.0 },
        );
        let wider = misreported_flux(
            Face { left: 1.0, right: 1.0 },
            2.0,
            SignalSpeeds { lower: -3.0, upper: 2.0 },
        );
        assert_eq!(exact.to_bits(), 2.0_f64.to_bits(), "bounds equal to the speed");
        assert_eq!(wider.to_bits(), 2.0_f64.to_bits(), "bounds wider than the speed");
    }

    // Goal: bounds in the wrong order are rejected, as `SignalSpeeds` asks of a solver
    // (checked builds).
    #[test]
    #[should_panic(expected = "the fan's bounds must be ordered")]
    fn inverted_bounds_are_rejected() {
        let flux = misreported_flux(
            Face { left: 1.0, right: 1.0 },
            2.0,
            SignalSpeeds { lower: 3.0, upper: 2.0 },
        );
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: an infinite bound is rejected at the face (checked builds). It would pass both
    // checks against the states' bounds, and LLF would then return NaN or an infinite flux.
    #[test]
    #[should_panic(expected = "the fan's upper bound must be finite")]
    fn an_infinite_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: -2.0, upper: f64::INFINITY };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: a NaN bound is rejected at the face with a message that names it (checked builds).
    // Without the check the ordering check would still fire, but with a message about the
    // order. A build without debug checks still panics, in `math::max`, whose assertion that its
    // arguments are finite always runs.
    #[test]
    #[should_panic(expected = "the fan's lower bound must be finite")]
    fn a_nan_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: f64::NAN, upper: 3.0 };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the lower bound's check rejects an infinite bound too, not only NaN (checked
    // builds). An infinite lower bound passes the ordering check and both checks against the
    // states' bounds, so a check that rejects only NaN would let LLF return NaN or an infinite
    // flux.
    #[test]
    #[should_panic(expected = "the fan's lower bound must be finite")]
    fn an_infinite_lower_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: f64::NEG_INFINITY, upper: 3.0 };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the upper bound's check rejects NaN too, not only infinity (checked builds). With a
    // check that rejects only infinity, a NaN upper bound would fail the ordering check instead,
    // with a message about the order.
    #[test]
    #[should_panic(expected = "the fan's upper bound must be finite")]
    fn a_nan_upper_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: -2.0, upper: f64::NAN };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: a flux that overflows from finite states is rejected where it is produced, the
    // solver's side of the pair with the update's check on the fluxes it reads (checked builds).
    // Both states are `f64::MAX` at speed 1, so each physical flux is finite and their sum is ∞.
    #[test]
    #[should_panic(expected = "the LLF flux must be finite")]
    fn an_overflowing_flux_is_rejected() {
        let flux = llf(Face { left: f64::MAX, right: f64::MAX }, 1.0);
        unreachable!("LLF must panic, not return {flux}");
    }
}
