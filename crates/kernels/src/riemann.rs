//! Riemann solvers (ADR-0037).
//!
//! A Riemann solver gives the numerical flux at one face from the states on its two sides. It
//! works in the face frame (`crate::system`), so one implementation serves faces in every
//! direction, and it is called in a loop over a row (ADR-0043). Its checks run once per face, so
//! they are `debug_assert!` (ADR-0004, ADR-0043), and its checks on the fan are also folded
//! without a branch into the flag it returns with the flux, [`CheckedFlux::checks_pass`]. The
//! loop over the row asserts the flags once per row, in every build (ADR-20261215-1518). A
//! solver asserts that its flux is finite, and the update asserts it again, in every build, on
//! the rows of fluxes it reads (`crate::update`): the pair that ADR-0004 asks for across the
//! boundary. In release builds, where the solver's `debug_assert!`s are off, the row's assertion
//! of the flags and the update's check of the fluxes still stop the run.
//!
//! The local Lax-Friedrichs (LLF, or Rusanov) flux is implemented once, for every system with
//! wave-speed bounds (ADR-0037, point 2).

use crate::math;
use crate::system::{EquationSystem, Finite, SignalSpeeds, WaveSpeedBounds};

/// The numerical flux at a face for the equation system `E`.
pub trait RiemannSolver<E: EquationSystem> {
    /// The numerical flux along the face normal between the primitive states `left` and
    /// `right`, with the flag of the solver's checks at the face. The states and parameters are
    /// in the face frame, `left` on the side the normal points away from.
    fn flux(
        left: E::Primitive,
        right: E::Primitive,
        parameters: &E::Parameters,
    ) -> CheckedFlux<E::Conserved>;
}

/// The flux at one face and whether the solver's checks on the Riemann fan held there.
///
/// The flag is computed without a branch, so the loop over a row's faces can still vectorise.
/// The caller folds the flags of a row's faces with `&` and asserts the result once per row, in
/// every build (ADR-20261215-1518).
#[derive(Clone, Copy, Debug)]
#[must_use = "the flag must be asserted for the row (ADR-20261215-1518)"]
pub struct CheckedFlux<Conserved> {
    /// The numerical flux along the face normal.
    pub flux: Conserved,
    /// True when the solver's checks on the Riemann fan held at the face. For LLF: both bounds
    /// finite and ordered, and the LLF speed at least each side's `signal_speed_max`. The
    /// flux's own finiteness is not in it: the update asserts that once per row
    /// (`crate::update`).
    pub checks_pass: bool,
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
    fn flux(
        left: E::Primitive,
        right: E::Primitive,
        parameters: &E::Parameters,
    ) -> CheckedFlux<E::Conserved> {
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
        let face = flux_flagged::<E>(speeds, speed, Sides { left, right }, parameters);
        debug_assert!(
            face.flux.is_finite(),
            "the LLF flux must be finite; NaN is always a bug (ADR-0005)"
        );
        face
    }
}

/// The states on the two sides of a face, named at the call site.
#[derive(Clone, Copy)]
struct Sides<P> {
    /// The state on the side the normal points away from.
    left: P,
    /// The state on the side the normal points to.
    right: P,
}

/// The LLF flux at the speed `speed` between the states on both `sides`, and the flag that
/// [`LocalLaxFriedrichs::flux`] returns with it: the checks of its `debug_assert!`s on the fan,
/// that the bounds `speeds` are finite and ordered and that `speed` bounds the signal speed of
/// both states.
///
/// It has no `debug_assert!` on the fan, so that a test can see the flag false; `flux` asserts
/// those checks first, per face, in checked builds. The flag uses `&` on `bool`s, not `&&`, so
/// it has no branch (ADR-20261215-1518). The flux's own finiteness is not in it: the update
/// asserts that once per row (`crate::update`).
fn flux_flagged<E: WaveSpeedBounds>(
    speeds: SignalSpeeds,
    speed: f64,
    sides: Sides<E::Primitive>,
    parameters: &E::Parameters,
) -> CheckedFlux<E::Conserved> {
    debug_assert!(speed.is_finite(), "the LLF speed is finite: `math::max` asserts its arguments");
    debug_assert!(speed >= 0.0, "the LLF speed is a magnitude, so it is not negative");
    let Sides { left, right } = sides;
    let flux_left = E::flux_physical(left, parameters);
    let flux_right = E::flux_physical(right, parameters);
    let state_left = E::conserved_from_primitive(left, parameters);
    let state_right = E::conserved_from_primitive(right, parameters);
    let flux = (flux_left + flux_right) * 0.5 - (state_right - state_left) * (0.5 * speed);
    let finite = speeds.lower.is_finite() & speeds.upper.is_finite();
    let ordered = speeds.lower <= speeds.upper;
    let bounds_left = speed >= E::signal_speed_max(left, parameters);
    let bounds_right = speed >= E::signal_speed_max(right, parameters);
    CheckedFlux { flux, checks_pass: finite & ordered & bounds_left & bounds_right }
}

#[cfg(test)]
mod tests {
    use super::{LocalLaxFriedrichs, RiemannSolver, Sides, flux_flagged};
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
        assert!(flux.checks_pass, "advection's exact bounds pass LLF's checks");
        flux.flux.value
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
                    flux.flux.value.to_bits(),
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
        flux.flux.value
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

    /// The flag of `flux_flagged` for [`Misreported`] at velocity 2 along x, between the states
    /// of `face`, with the bounds `speeds` and the speed `speed`. `LocalLaxFriedrichs::flux`
    /// returns that result as it is when `speed` is its own, the larger magnitude of finite
    /// bounds. For a bound that is not finite it returns nothing: in a checked build its
    /// `debug_assert!` on the bound stops it first, and in every build `math::max` does.
    fn checks_pass(face: Face, speeds: SignalSpeeds, speed: f64) -> bool {
        let parameters = MisreportedParameters { advection: along_x(2.0), speeds };
        let sides =
            Sides { left: Scalar { value: face.left }, right: Scalar { value: face.right } };
        flux_flagged::<Misreported>(speeds, speed, sides, &parameters).checks_pass
    }

    // Goal: the flag that the row asserts in every build (ADR-20261215-1518) is false for each
    // wrong bound that the `debug_assert!`s above reject, with the same data: a speed below the
    // left or the right state's signal speed, bounds in the wrong order, and a bound that is
    // not finite. It comes from `flux_flagged`, which LLF calls after its `debug_assert!`s,
    // since those fire first in a checked build. The speed passed with a bound that is not
    // finite is any finite one, as `math::max` would refuse to compute it.
    #[test]
    fn the_flag_is_false_for_each_wrong_bound() {
        let symmetric = SignalSpeeds { lower: -4.0, upper: 4.0 };
        let level = Face { left: 1.0, right: 1.0 };
        let cases = [
            (Face { left: 3.0, right: 1.0 }, symmetric, 4.0, "below the left state's bound"),
            (Face { left: 1.0, right: 3.0 }, symmetric, 4.0, "below the right state's bound"),
            (level, SignalSpeeds { lower: 3.0, upper: 2.0 }, 3.0, "bounds in the wrong order"),
            (level, SignalSpeeds { lower: -2.0, upper: f64::INFINITY }, 2.0, "an infinite upper"),
            (level, SignalSpeeds { lower: f64::NEG_INFINITY, upper: 3.0 }, 3.0, "infinite lower"),
            (level, SignalSpeeds { lower: f64::NAN, upper: 3.0 }, 3.0, "a NaN lower bound"),
            (level, SignalSpeeds { lower: -2.0, upper: f64::NAN }, 2.0, "a NaN upper bound"),
        ];
        for (face, speeds, speed, case) in cases {
            assert!(!checks_pass(face, speeds, speed), "the flag must be false: {case}");
        }
    }

    // Goal: the positive space of the flag. Bounds that reach both states' signal speeds
    // exactly, or exceed them, give true, and so does LLF's own flag on advection's exact
    // bounds and on the wider bounds of `a_speed_at_or_above_the_bound_is_accepted`. There LLF
    // returns the flux and the flag of `flux_flagged` at its speed, 3, bit for bit.
    #[test]
    fn the_flag_is_true_for_right_bounds() {
        let level = Face { left: 1.0, right: 1.0 };
        assert!(checks_pass(level, SignalSpeeds { lower: 2.0, upper: 2.0 }, 2.0), "exact");
        let wider = SignalSpeeds { lower: -3.0, upper: 2.0 };
        assert!(checks_pass(level, wider, 3.0), "wider than the speed");
        let both = Face { left: 3.0, right: -2.0 };
        assert!(checks_pass(both, SignalSpeeds { lower: -6.0, upper: 6.0 }, 6.0), "the larger");
        let parameters = MisreportedParameters { advection: along_x(2.0), speeds: wider };
        let state = Scalar { value: 1.0 };
        let face =
            <LocalLaxFriedrichs as RiemannSolver<Misreported>>::flux(state, state, &parameters);
        assert!(face.checks_pass, "LLF's flag on bounds wider than the speed");
        let sides = Sides { left: state, right: state };
        let flagged = flux_flagged::<Misreported>(wider, 3.0, sides, &parameters);
        assert_eq!(face.flux.value.to_bits(), flagged.flux.value.to_bits(), "LLF's flux");
        assert_eq!(face.checks_pass, flagged.checks_pass, "LLF's flag is `flux_flagged`'s");
        let exact =
            <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(state, state, &along_x(-2.0));
        assert!(exact.checks_pass, "LLF's flag on advection's exact bounds");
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
