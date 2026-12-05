//! Riemann solvers (ADR-0037).
//!
//! A Riemann solver gives the numerical flux at one face from the states on its two sides. It
//! works in the face frame (`crate::system`), so one implementation serves faces in every
//! direction, and it is called in a loop over a row (ADR-0043). Its checks run once per face, so
//! they are `debug_assert!`, backed by the per-block backstop (ADR-0004, ADR-0043).
//!
//! The local Lax-Friedrichs (LLF, or Rusanov) flux is implemented once, for every system with
//! wave-speed bounds (ADR-0037, point 2).

use crate::system::{EquationSystem, WaveSpeedBounds};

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
        debug_assert!(speeds.slowest <= speeds.fastest, "the fan's bounds must be ordered");
        let speed = speeds.slowest.abs().max(speeds.fastest.abs());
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
        (flux_left + flux_right) * 0.5 - (state_right - state_left) * (0.5 * speed)
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalLaxFriedrichs, RiemannSolver};
    use crate::advection::{Advection, AdvectionParameters, Scalar};
    use crate::system::{Direction, EquationSystem, FaceFrame, SignalSpeeds, WaveSpeedBounds};

    /// Linear advection whose bounds on the fan are whatever its parameters report, so that a
    /// test can hand LLF bounds that are wrong.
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
            Advection::signal_speed_max(primitive, &parameters.advection)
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

    /// The LLF flux of advection along x between `left` and `right`.
    fn llf(left: f64, right: f64, speed: f64) -> f64 {
        let parameters = along_x(speed);
        let flux = <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(
            Scalar { value: left },
            Scalar { value: right },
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
                let rightward = llf(left, right, speed);
                let leftward = llf(left, right, -speed);
                assert_eq!(rightward.to_bits(), (speed * left).to_bits(), "a > 0 takes the left");
                assert_eq!(leftward.to_bits(), (-speed * right).to_bits(), "a < 0 takes the right");
            }
        }
    }

    // Goal: mirror symmetry. Reflecting the problem swaps the states and reverses the speed, and
    // the flux must reverse with it bitwise: F(u_l, u_r; a) = −F(u_r, u_l; −a). The data round,
    // so the identity holds only if LLF treats both sides alike in every operation.
    #[test]
    fn llf_is_antisymmetric_under_mirroring() {
        let pairs = [(0.1, 0.7), (-1.3, 2.9), (1.0e-3, 1.0e3), (0.3, 0.3)];
        for (left, right) in pairs {
            for speed in [0.45, -1.1, 3.7] {
                let flux = llf(left, right, speed);
                let mirrored = llf(right, left, -speed);
                assert_eq!(flux.to_bits(), (-mirrored).to_bits(), "{left}, {right}, {speed}");
            }
        }
    }

    /// The LLF flux of [`Misreported`] at unit states, with velocity 2 along the normal and the
    /// fan's bounds reported as `speeds`.
    fn misreported_flux(speeds: SignalSpeeds) -> f64 {
        let parameters = MisreportedParameters { advection: along_x(2.0), speeds };
        let state = Scalar { value: 1.0 };
        <LocalLaxFriedrichs as RiemannSolver<Misreported>>::flux(state, state, &parameters).value
    }

    // Goal: bounds that understate the signal speed are rejected (checked builds). The system
    // moves at 2 but reports a fan within [−1, 1], so LLF's speed 1 is below the bound
    // `signal_speed_max` gives (TIGER_STYLE.md, Physical admissibility).
    #[test]
    #[should_panic(expected = "the LLF speed must bound the left state's signal speed")]
    fn a_speed_below_the_bound_is_rejected() {
        let flux = misreported_flux(SignalSpeeds { slowest: -1.0, fastest: 1.0 });
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the negative space of the same check. Bounds that reach the signal speed exactly,
    // or exceed it, pass.
    #[test]
    fn a_speed_at_or_above_the_bound_is_accepted() {
        let exact = misreported_flux(SignalSpeeds { slowest: 2.0, fastest: 2.0 });
        let wider = misreported_flux(SignalSpeeds { slowest: -3.0, fastest: 2.0 });
        assert_eq!(exact.to_bits(), 2.0_f64.to_bits(), "bounds equal to the speed");
        assert_eq!(wider.to_bits(), 2.0_f64.to_bits(), "bounds wider than the speed");
    }

    // Goal: bounds in the wrong order are rejected, as `SignalSpeeds` asks of a solver
    // (checked builds).
    #[test]
    #[should_panic(expected = "the fan's bounds must be ordered")]
    fn inverted_bounds_are_rejected() {
        let flux = misreported_flux(SignalSpeeds { slowest: 3.0, fastest: 2.0 });
        unreachable!("LLF must panic, not return {flux}");
    }
}
