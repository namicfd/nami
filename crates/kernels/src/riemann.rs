//! Riemann solvers (ADR-0037).
//!
//! A Riemann solver gives the numerical flux at one face from the states on its two sides. It
//! works in the face frame (`crate::system`), so one implementation serves faces in every
//! direction, and it is called in a loop over a row (ADR-0043). Its checks run once per face, so
//! they are `debug_assert!` (ADR-0004, ADR-0043), and its checks on the fan are also folded
//! without a branch into the flag it returns with the flux, [`CheckedFlux::checks_pass`]. The
//! loop over the row asserts the flags once per row, in every build (ADR-20261215-1518). That the
//! flux of a solver is finite is an operating condition, so it is in the flag alone,
//! without a `debug_assert!` (A flux that is not finite, below). The update asserts it again, in
//! every build, on the rows of fluxes it reads (`crate::update`): the pair that ADR-0004 asks for
//! across the boundary. In release builds, where the solver's `debug_assert!`s are off, the row's
//! assertion of the flags and the update's check of the fluxes still stop the run.
//!
//! The local Lax-Friedrichs (LLF, or Rusanov) flux and the HLLE flux are each implemented once,
//! for every system with wave-speed bounds (ADR-0037, point 2).
//!
//! # The checks on the fan
//!
//! Both solvers check the system's bounds on the fan against each side's state in two ways.
//! The larger magnitude of the bounds, max(|lower|, |upper|), is at least each side's
//! `signal_speed_max`, which ties the fan to the speed that sets the time step. And the bounds
//! hold each side's signed `signal_range`, which must be ordered: `lower` is at most, and
//! `upper` at least, each side's. LLF uses only the magnitude, but HLLE uses each signed bound, and
//! the first check cannot see a bound that is too narrow on one side only: a fan of [−3, 5]
//! reported as [−1, 5] passes it, though HLLE would then use b⁻ = −1 and add too little
//! dissipation. The second check trips on it.
//!
//! Where a system has no finite bounds ([`SignalSpeeds::UNBOUNDED`]), such as Euler where two
//! streams collide too fast for an `f64`, there is no flux. The solver returns a false flag
//! without a panic of its own, in every build, so that the assertion of the row, which knows the
//! cell, names it and the cause. The flag is folded without a branch, as every check is
//! (ADR-20261215-1518): `bounded_or_still` selects finite bounds to compute with, and the flux
//! that comes of them means nothing. A checked build returns `CheckedFlux::REFUSED` first, since
//! the solver's `debug_assert!`s on the fan would stop the run without naming the cell.
//!
//! # A flux that is not finite
//!
//! Finite bounds do not make the flux finite: Euler's energy flux u (E + p) overflows at ρ = 1 and
//! a speed near that of sound from a pressure of about 1e205, far below where its bounds do. The
//! solver then returns a flux that is not finite with a false flag, in every build, so that the
//! row's assertion names the cell and the cause, as for a fan without bounds. A `debug_assert!` at
//! the face would stop the run before that. So no solver has one that its flux is finite, and no
//! system has one that the results of `flux_physical` and `conserved_from_primitive` are.

use crate::math;
use crate::system::{EquationSystem, Finite, SignalSpeeds, WaveSpeedBounds, Zero};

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

/// The flux at one face and whether the solver's checks held there.
///
/// The flag is computed without a branch, so the loop over a row's faces can still vectorise.
/// The caller folds the flags of a row's faces with `&` and asserts the result once per row, in
/// every build (ADR-20261215-1518).
#[derive(Clone, Copy, Debug)]
#[must_use = "the flag must be asserted for the row (ADR-20261215-1518)"]
pub struct CheckedFlux<Conserved> {
    /// The numerical flux along the face normal. It may be not finite where the flag is false.
    pub flux: Conserved,
    /// True when the solver's checks held at the face. For LLF and HLLE: both bounds finite and
    /// ordered, the larger magnitude of the bounds at least each side's `signal_speed_max`, each
    /// side's `signal_range` ordered and held, and the flux finite.
    pub checks_pass: bool,
}

impl<Conserved: Zero> CheckedFlux<Conserved> {
    /// The answer of a checked build at a face whose fan has no finite bounds
    /// ([`SignalSpeeds::UNBOUNDED`]): a false flag, and zero in the place of the flux that does not
    /// exist. The run stops at the flag before the update reads the flux.
    pub(crate) const REFUSED: Self = Self { flux: Conserved::ZERO, checks_pass: false };
}

/// The bounds `speeds` on a fan and true, or, where they are [`SignalSpeeds::UNBOUNDED`], those of
/// a fan that stands still and false.
///
/// The caller folds the second value into its flag with `&`. It is a select between two values,
/// not an exit from the face loop, and the bounds are finite, so that `math::max` and `math::min`
/// do not stop the run before the flag does.
pub(crate) fn bounded_or_still(speeds: SignalSpeeds) -> (SignalSpeeds, bool) {
    let bounded = !speeds.is_unbounded();
    let still = SignalSpeeds { lower: 0.0, upper: 0.0 };
    (if bounded { speeds } else { still }, bounded)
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
        let (speeds, bounded) = bounded_or_still(E::signal_speeds(left, right, parameters));
        // #[gamma::skip(logical.and_remove_left, reason = "gamma runs a checked build")]
        if cfg!(debug_assertions) && !bounded {
            return CheckedFlux::REFUSED;
        }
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
        debug_assert_ranges_held::<E>(speeds, Sides { left, right }, parameters);
        let face = flux_flagged::<E>(speeds, speed, Sides { left, right }, parameters);
        // #[gamma::skip(struct_field.omit, reason = "`bounded` is true in a checked build")]
        CheckedFlux { checks_pass: face.checks_pass & bounded, ..face }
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
/// that the bounds `speeds` are finite and ordered, that `speed` bounds the signal speed of
/// both states, and that both states' signal ranges are ordered and the bounds hold them
/// ([`fan_checks`]), and that the flux is finite.
///
/// It has no `debug_assert!` on the fan, so that a test can see the flag false; `flux` asserts
/// those checks first, per face, in checked builds. The flag uses `&` on `bool`s, not `&&`, so
/// it has no branch (ADR-20261215-1518).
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
    let fan_held = fan_checks::<E>(speeds, speed, sides, parameters);
    CheckedFlux { flux, checks_pass: fan_held & flux.is_finite() }
}

/// Asserts per face, in checked builds, that the `signal_range` of the state on each of the
/// `sides` is ordered, and that the bounds `speeds` on the fan hold it: `lower` at most, and
/// `upper` at least, each side's. LLF and HLLE call it after their checks of the magnitude
/// against `signal_speed_max`, and [`fan_checks`] folds the same comparisons into their flag.
fn debug_assert_ranges_held<E: WaveSpeedBounds>(
    speeds: SignalSpeeds,
    sides: Sides<E::Primitive>,
    parameters: &E::Parameters,
) {
    debug_assert!(
        E::signal_range(sides.left, parameters).lower
            <= E::signal_range(sides.left, parameters).upper,
        "the left state's signal range must be ordered",
    );
    debug_assert!(
        E::signal_range(sides.right, parameters).lower
            <= E::signal_range(sides.right, parameters).upper,
        "the right state's signal range must be ordered",
    );
    debug_assert!(
        speeds.lower <= E::signal_range(sides.left, parameters).lower,
        "the fan's lower bound must be at or below the left state's range",
    );
    debug_assert!(
        speeds.lower <= E::signal_range(sides.right, parameters).lower,
        "the fan's lower bound must be at or below the right state's range",
    );
    debug_assert!(
        speeds.upper >= E::signal_range(sides.left, parameters).upper,
        "the fan's upper bound must be at or above the left state's range",
    );
    debug_assert!(
        speeds.upper >= E::signal_range(sides.right, parameters).upper,
        "the fan's upper bound must be at or above the right state's range",
    );
}

/// The checks on the fan that LLF and HLLE fold into their flag, without a branch
/// (ADR-20261215-1518): the bounds `speeds` are finite and ordered, `speed`, the larger
/// magnitude of the bounds, is at least the signal speed of the state on each of the `sides`,
/// and the signed `signal_range` of each of those states is ordered and the bounds hold it.
///
/// Bounds that hold an ordered range are ordered themselves, so `ordered` adds nothing to the
/// other terms and no test can trip it alone. It stays so that the flag folds each of the
/// solvers' `debug_assert!`s on the fan (ADR-20261215-1518).
fn fan_checks<E: WaveSpeedBounds>(
    speeds: SignalSpeeds,
    speed: f64,
    sides: Sides<E::Primitive>,
    parameters: &E::Parameters,
) -> bool {
    debug_assert!(speed.is_finite(), "the speed checked is finite: `math::max` asserts it");
    debug_assert!(speed >= 0.0, "the speed checked is a magnitude, so it is not negative");
    let finite = speeds.lower.is_finite() & speeds.upper.is_finite();
    let ordered = speeds.lower <= speeds.upper;
    let bounds_left = speed >= E::signal_speed_max(sides.left, parameters);
    let bounds_right = speed >= E::signal_speed_max(sides.right, parameters);
    let range_left = E::signal_range(sides.left, parameters);
    let range_right = E::signal_range(sides.right, parameters);
    let ordered_left = range_left.lower <= range_left.upper;
    let ordered_right = range_right.lower <= range_right.upper;
    let lower_left = speeds.lower <= range_left.lower;
    let lower_right = speeds.lower <= range_right.lower;
    let upper_left = speeds.upper >= range_left.upper;
    let upper_right = speeds.upper >= range_right.upper;
    let held = lower_left & lower_right & upper_left & upper_right;
    finite & ordered & bounds_left & bounds_right & ordered_left & ordered_right & held
}

/// The HLLE flux (Einfeldt 1988; Toro, *Riemann Solvers and Numerical Methods for Fluid
/// Dynamics*, § 10.3).
///
/// With b⁺ = max(upper, 0) and b⁻ = min(lower, 0), where upper and lower are the system's
/// bounds on the fan, it is
/// `F = (b⁺ f(U_l) − b⁻ f(U_r) + b⁺ b⁻ (U_r − U_l)) / (b⁺ − b⁻)`, where f is the physical flux
/// along the face normal. It is computed as `f(U_l) w_l + f(U_r) w_r + (U_r − U_l) w_j`, with
/// the weights `w_l = b⁺ / (b⁺ − b⁻)`, `w_r = −b⁻ / (b⁺ − b⁻)` and `w_j = b⁺ b⁻ / (b⁺ − b⁻)`,
/// since a conserved state can be scaled but not divided.
///
/// b⁺ ≥ 0 ≥ b⁻, so b⁺ − b⁻ is 0 only when both are 0, a fan that does not move, such as
/// Burgers at rest. The flux is then `½ (f(U_l) + f(U_r))`, the weights ½, ½ and 0, not 0/0.
///
/// The flux is consistent, F(U, U) = f(U) up to round-off, and antisymmetric under mirroring
/// bit for bit, except that a flux of zero may keep the sign of its zero: mirroring maps b⁺ to
/// −b⁻ and b⁻ to −b⁺, so it swaps `w_l` and `w_r` and keeps `w_j`. For linear advection,
/// where both bounds are a·n, and a·n ≠ 0, one of `w_l` and `w_r` is 1, the other and `w_j`
/// are 0, and the flux is the upwind flux exactly. At a·n = 0 the fan does not move.
///
/// `w_j` is computed as `−(w_l w_r) (b⁺ − b⁻)`, which equals b⁺ b⁻ / (b⁺ − b⁻). While
/// b⁺ − b⁻ is finite it cannot overflow where b⁺ b⁻ would: `w_l w_r` is at most ¼. Finite
/// bounds whose difference overflows, such as ±1e308, still make `w_j` NaN, and the flux with
/// it, which clears the solver's flag.
#[derive(Clone, Copy, Debug)]
pub struct Hlle;

impl<E: WaveSpeedBounds> RiemannSolver<E> for Hlle {
    fn flux(
        left: E::Primitive,
        right: E::Primitive,
        parameters: &E::Parameters,
    ) -> CheckedFlux<E::Conserved> {
        let (speeds, bounded) = bounded_or_still(E::signal_speeds(left, right, parameters));
        // #[gamma::skip(logical.and_remove_left, reason = "gamma runs a checked build")]
        if cfg!(debug_assertions) && !bounded {
            return CheckedFlux::REFUSED;
        }
        debug_assert!(speeds.lower.is_finite(), "the fan's lower bound must be finite");
        debug_assert!(speeds.upper.is_finite(), "the fan's upper bound must be finite");
        debug_assert!(speeds.lower <= speeds.upper, "the fan's bounds must be ordered");
        let speed = math::max(speeds.lower.abs(), speeds.upper.abs());
        debug_assert!(
            speed >= E::signal_speed_max(left, parameters),
            "the HLLE bounds must bound the left state's signal speed",
        );
        debug_assert!(
            speed >= E::signal_speed_max(right, parameters),
            "the HLLE bounds must bound the right state's signal speed",
        );
        debug_assert_ranges_held::<E>(speeds, Sides { left, right }, parameters);
        let face = hlle_flagged::<E>(speeds, Sides { left, right }, parameters);
        // #[gamma::skip(struct_field.omit, reason = "`bounded` is true in a checked build")]
        CheckedFlux { checks_pass: face.checks_pass & bounded, ..face }
    }
}

/// The HLLE flux between the states on both `sides` for the bounds `speeds`, and the flag that
/// [`Hlle::flux`] returns with it: [`fan_checks`], and that the flux is finite.
///
/// It has no `debug_assert!` on the fan, so that a test can see the flag false; `flux` asserts
/// those checks first, per face, in checked builds. A bound that is not finite stops it in every
/// build, in `math::max` or `math::min`. The choice of the weights for a fan that does not move
/// is a select between two values, not an exit from the face loop.
fn hlle_flagged<E: WaveSpeedBounds>(
    speeds: SignalSpeeds,
    sides: Sides<E::Primitive>,
    parameters: &E::Parameters,
) -> CheckedFlux<E::Conserved> {
    let upper = math::max(speeds.upper, 0.0);
    let lower = math::min(speeds.lower, 0.0);
    let width = upper - lower;
    let moving = width > 0.0;
    let weight_left = if moving { upper / width } else { 0.5 };
    let weight_right = if moving { -lower / width } else { 0.5 };
    debug_assert!(
        (0.0..=1.0).contains(&weight_left) & (0.0..=1.0).contains(&weight_right),
        "the weights of the sides are in [0, 1]: b⁺ and −b⁻ are each at most b⁺ − b⁻",
    );
    let weight_jump = -(weight_left * weight_right) * width;
    debug_assert!(
        weight_jump <= 0.0 || width.is_infinite(),
        "the jump's weight is b⁺ b⁻ / (b⁺ − b⁻) ≤ 0, unless b⁺ − b⁻ overflows and makes it NaN",
    );
    let Sides { left, right } = sides;
    let flux_left = E::flux_physical(left, parameters);
    let flux_right = E::flux_physical(right, parameters);
    let state_left = E::conserved_from_primitive(left, parameters);
    let state_right = E::conserved_from_primitive(right, parameters);
    let flux = (flux_left * weight_left + flux_right * weight_right)
        + (state_right - state_left) * weight_jump;
    let speed = math::max(speeds.lower.abs(), speeds.upper.abs());
    let fan_held = fan_checks::<E>(speeds, speed, sides, parameters);
    CheckedFlux { flux, checks_pass: fan_held & flux.is_finite() }
}

#[cfg(test)]
mod tests {
    use super::{
        CheckedFlux, Hlle, LocalLaxFriedrichs, RiemannSolver, Sides, bounded_or_still,
        flux_flagged, hlle_flagged,
    };
    use crate::advection::{Advection, AdvectionParameters, Scalar};
    use crate::math;
    use crate::system::{Direction, EquationSystem, FaceFrame, SignalSpeeds, WaveSpeedBounds};

    /// Linear advection whose bounds on the fan are whatever its parameters report, so that a
    /// test can hand LLF bounds that are wrong. A state's signal speed is (a·n) u, as if the
    /// wave's speed scaled with the state: its range is that point, and its bound |a·n| |u|.
    /// The bound grows with |u|, and the range has the sign of (a·n) u, so that a test can make
    /// only one side's bound fail, or only one end of one side's range. Its parameters can set
    /// the bound above the range, so that a fan can hold both ranges and still fail the bound,
    /// and spread the range, the wrong way round to make it inverted.
    #[derive(Clone, Copy, Debug)]
    struct Misreported;

    /// The parameters of [`Misreported`]: the velocity, the bounds it reports, and where its
    /// bound and its range on a state's signal speeds sit around the speed (a·n) u.
    #[derive(Clone, Copy, Debug)]
    struct MisreportedParameters {
        /// The true advection parameters.
        advection: AdvectionParameters,
        /// The bounds that `signal_speeds` reports, whatever the velocity.
        speeds: SignalSpeeds,
        /// What `signal_speed_max` adds to |a·n| |u|: 0 or more.
        slack: f64,
        /// How far the ends of `signal_range` are from (a·n) u per unit of |u|: the range is
        /// [(a·n) u − spread |u|, (a·n) u + spread |u|]. At 0 it is the point (a·n) u, and a
        /// spread below 0 inverts it for every state but 0.
        spread: f64,
    }

    impl FaceFrame for MisreportedParameters {
        fn to_face_frame(self, direction: Direction) -> Self {
            Self { advection: self.advection.to_face_frame(direction), ..self }
        }

        fn to_global_frame(self, direction: Direction) -> Self {
            Self { advection: self.advection.to_global_frame(direction), ..self }
        }
    }

    /// The parameters of [`Misreported`] for advection along x at `speed`, reporting the bounds
    /// `speeds`, with the bound and the range on the speed (a·n) u: no slack and no spread.
    fn misreported(speed: f64, speeds: SignalSpeeds) -> MisreportedParameters {
        MisreportedParameters { advection: along_x(speed), speeds, slack: 0.0, spread: 0.0 }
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
            let speed = Advection::signal_speed_max(primitive, &parameters.advection);
            speed * primitive.value.abs() + parameters.slack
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

        fn signal_range(primitive: Scalar, parameters: &MisreportedParameters) -> SignalSpeeds {
            let speed = parameters.advection.velocity_normal() * primitive.value;
            let spread = parameters.spread * primitive.value.abs();
            SignalSpeeds { lower: speed - spread, upper: speed + spread }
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
        let parameters = misreported(speed, speeds);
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
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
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
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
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
    /// bounds. For [`SignalSpeeds::UNBOUNDED`] it returns a false flag in every build. For any
    /// other bound that is not finite it returns nothing: in a checked build its `debug_assert!`
    /// on the bound stops it, and in a build without debug assertions `math::max` does.
    fn checks_pass(face: Face, speeds: SignalSpeeds, speed: f64) -> bool {
        llf_flag_with(face, &misreported(2.0, speeds), speed)
    }

    /// The flag of `flux_flagged` for [`Misreported`] with `parameters`, whose bounds it uses,
    /// between the states of `face`, at the speed `speed`.
    fn llf_flag_with(face: Face, parameters: &MisreportedParameters, speed: f64) -> bool {
        let sides =
            Sides { left: Scalar { value: face.left }, right: Scalar { value: face.right } };
        flux_flagged::<Misreported>(parameters.speeds, speed, sides, parameters).checks_pass
    }

    // Goal: the flag that the row asserts in every build (ADR-20261215-1518) is false for each
    // wrong bound that the `debug_assert!`s above reject: a speed below the left or the right
    // state's signal speed, bounds in the wrong order, and a bound that is not finite. It comes
    // from `flux_flagged`, which LLF calls after its `debug_assert!`s, since those fire first in
    // a checked build. For the speed below a state's signal speed, the states 3 and 1 have the
    // signal speeds 6 and 2, which the fan [−6, 6] holds, and the speed passed is 4, below the
    // fan's own 6, so that only the speed falls short of the left or the right state's.
    // Inverted bounds also miss the state's range, the point 2, as any miss an ordered range
    // (`fan_checks`). The speed passed with a bound that is not finite is any finite one, as
    // `math::max` would refuse to compute it. Bounds that miss one side's signal range are in
    // `a_fan_narrower_than_one_sides_range_trips_the_row_backstop`.
    #[test]
    fn the_flag_is_false_for_each_wrong_bound() {
        let symmetric = SignalSpeeds { lower: -6.0, upper: 6.0 };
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

    // Goal: as `the_flag_is_false_for_each_wrong_bound`, for a speed just below a state's signal
    // speed: a shortfall of one unit in the last place makes the flag false. Method: the states 3
    // and 1 on either side, whose signal speeds are 6 and 2, at the largest speed below 6; the
    // speed 6 passes.
    #[test]
    fn a_speed_just_below_a_states_bound_trips_the_row_backstop() {
        let symmetric = SignalSpeeds { lower: -6.0, upper: 6.0 };
        let below = 6.0_f64.next_down();
        for (left, right) in [(3.0, 1.0), (1.0, 3.0)] {
            let face = Face { left, right };
            assert!(!checks_pass(face, symmetric, below), "{left}, {right}: {below} is below 6");
            assert!(checks_pass(face, symmetric, 6.0), "{left}, {right}: 6 reaches 6");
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
        let parameters = misreported(2.0, wider);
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
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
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
    // Without debug assertions the check is off (ADR-0004), and `math::max`'s assertion that
    // its arguments are finite, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "the fan's upper bound must be finite"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "max's second argument must be finite")
    )]
    fn an_infinite_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: -2.0, upper: f64::INFINITY };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: a fan without finite bounds is refused by the flag of LLF and of HLLE, in every build,
    // and not by a panic at the face, which could not name the cell. At the speed 0 the fan that
    // stands in for it passes every other check, so that only the refusal itself clears the flag.
    #[test]
    fn an_unbounded_fan_is_refused_by_the_flag() {
        let (left, right) = (Scalar { value: 1.0 }, Scalar { value: 3.0 });
        for speed in [2.0, 0.0] {
            let parameters = misreported(speed, SignalSpeeds::UNBOUNDED);
            let llf =
                <LocalLaxFriedrichs as RiemannSolver<Misreported>>::flux(left, right, &parameters);
            let hlle = <Hlle as RiemannSolver<Misreported>>::flux(left, right, &parameters);
            assert!(!llf.checks_pass, "LLF's flag at the speed {speed}");
            assert!(!hlle.checks_pass, "HLLE's flag at the speed {speed}");
        }
    }

    // Goal: a NaN bound is rejected at the face with a message that names it (checked builds).
    // Without the check the ordering check would still fire, but with a message about the
    // order. A build without debug checks still panics, in `math::max`, whose assertion that its
    // arguments are finite always runs; the check itself is off there (ADR-0004).
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "the fan's lower bound must be finite"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "max's first argument must be finite")
    )]
    fn a_nan_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: f64::NAN, upper: 3.0 };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the lower bound's check rejects an infinite bound too, not only NaN (checked
    // builds). An infinite lower bound passes the ordering check and both checks against the
    // states' bounds, so a check that rejects only NaN would let LLF return NaN or an infinite
    // flux.
    // Without debug assertions the check is off (ADR-0004), and `math::max`'s assertion that
    // its arguments are finite, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "the fan's lower bound must be finite"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "max's first argument must be finite")
    )]
    fn an_infinite_lower_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: f64::NEG_INFINITY, upper: 3.0 };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the upper bound's check rejects NaN too, not only infinity (checked builds). With a
    // check that rejects only infinity, a NaN upper bound would fail the ordering check instead,
    // with a message about the order.
    // Without debug assertions the check is off (ADR-0004), and `math::max`'s assertion that
    // its arguments are finite, which always runs, fires instead.
    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "the fan's upper bound must be finite"))]
    #[cfg_attr(
        not(debug_assertions),
        should_panic(expected = "max's second argument must be finite")
    )]
    fn a_nan_upper_bound_is_rejected() {
        let speeds = SignalSpeeds { lower: -2.0, upper: f64::NAN };
        let flux = misreported_flux(Face { left: 1.0, right: 1.0 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: a flux that overflows from finite states clears the flag where it is produced, in every
    // build, the solver's side of the pair with the update's check on the fluxes it reads, and the
    // solver returns it as it is. The physical fluxes are finite, ±`f64::MAX` at speed 1.
    // - LLF: two states of `f64::MAX`, whose fluxes add up to ∞.
    // - HLLE: `f64::MAX` and its negative, whose jump of −∞ times the weight 0 is NaN.
    #[test]
    fn an_overflowing_flux_clears_the_flag() {
        let (largest, lowest) = (Scalar { value: f64::MAX }, Scalar { value: f64::MIN });
        let parameters = along_x(1.0);
        let llf =
            <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(largest, largest, &parameters);
        assert!(!llf.checks_pass, "LLF's flag on an infinite flux");
        assert!(llf.flux.value.is_infinite(), "LLF's flux: {}", llf.flux.value);
        let hlle = <Hlle as RiemannSolver<Advection>>::flux(largest, lowest, &parameters);
        assert!(!hlle.checks_pass, "HLLE's flag on a flux that is NaN");
        assert!(!hlle.flux.value.is_finite(), "HLLE's flux: {}", hlle.flux.value);
    }

    /// The HLLE flux of advection along x at `speed` between the states of `face`.
    fn hlle(face: Face, speed: f64) -> f64 {
        let flux = <Hlle as RiemannSolver<Advection>>::flux(
            Scalar { value: face.left },
            Scalar { value: face.right },
            &along_x(speed),
        );
        assert!(flux.checks_pass, "advection's exact bounds pass HLLE's checks");
        flux.flux.value
    }

    /// The HLLE flux and flag of [`Misreported`] between the states of `face`, with velocity
    /// `speed` along the normal and the fan's bounds reported as `speeds`.
    fn misreported_hlle(face: Face, speed: f64, speeds: SignalSpeeds) -> CheckedFlux<Scalar> {
        let parameters = misreported(speed, speeds);
        <Hlle as RiemannSolver<Misreported>>::flux(
            Scalar { value: face.left },
            Scalar { value: face.right },
            &parameters,
        )
    }

    /// What `hlle_flagged`, which has no `debug_assert!` on the fan, returns for the same data as
    /// [`misreported_hlle`]: `Hlle::flux` returns it as it is when its `debug_assert!`s pass.
    fn misreported_hlle_flagged(
        face: Face,
        speed: f64,
        speeds: SignalSpeeds,
    ) -> CheckedFlux<Scalar> {
        hlle_flagged_with(face, &misreported(speed, speeds))
    }

    /// What `hlle_flagged` returns for [`Misreported`] with `parameters`, whose bounds it uses,
    /// between the states of `face`.
    fn hlle_flagged_with(face: Face, parameters: &MisreportedParameters) -> CheckedFlux<Scalar> {
        let sides =
            Sides { left: Scalar { value: face.left }, right: Scalar { value: face.right } };
        hlle_flagged::<Misreported>(parameters.speeds, sides, parameters)
    }

    // Goal: consistency. With equal states on both sides, HLLE gives the physical flux bitwise:
    // for advection in every direction and for both signs of the speed, where one weight is 1
    // and the other 0, and for the distinct bounds [−1, 3] of `Misreported`, where the weights
    // ¾ and ¼ and the products below are dyadic and so exact. The jump's term is a zero there.
    #[test]
    fn hlle_is_consistent_with_the_physical_flux() {
        let velocity = [0.3, -1.7, 2.9];
        for direction in Direction::ALL {
            let parameters = AdvectionParameters { velocity }.to_face_frame(direction);
            for value in [0.1, -2.5, 1.0e10] {
                let state = Scalar { value };
                let flux = <Hlle as RiemannSolver<Advection>>::flux(state, state, &parameters);
                let physical = Advection::flux_physical(state, &parameters);
                assert!(flux.checks_pass, "{direction:?}, {value}: advection's exact bounds");
                assert_eq!(
                    flux.flux.value.to_bits(),
                    physical.value.to_bits(),
                    "{direction:?}, {value}"
                );
            }
        }
        let distinct = SignalSpeeds { lower: -1.0, upper: 3.0 };
        for (value, speed) in [(2.0, 0.5), (1.5, 0.5), (-3.0, -0.75)] {
            let face = misreported_hlle(Face { left: value, right: value }, speed, distinct);
            assert!(face.checks_pass, "{value}, {speed}: the bounds reach the signal speed");
            let physical = (speed * value).to_bits();
            assert_eq!(face.flux.value.to_bits(), physical, "{value}, {speed}: [−1, 3]");
        }
    }

    // Goal: for linear advection HLLE is the upwind flux, a·n times the state on the side the
    // wave comes from. Its weights are then exactly 1 and 0, so the identity is bitwise even
    // on data that round, such as the last pair.
    #[test]
    fn hlle_for_advection_is_upwind_to_round_off() {
        let pairs = [(0.375, 1.25), (-3.0, 5.5), (2.0, 2.0), (0.0, -0.625), (0.1, 0.7)];
        for (left, right) in pairs {
            for speed in [0.75, 2.0, 0.45] {
                let rightward = hlle(Face { left, right }, speed);
                let leftward = hlle(Face { left, right }, -speed);
                assert_eq!(rightward.to_bits(), (speed * left).to_bits(), "a > 0 takes the left");
                assert_eq!(leftward.to_bits(), (-speed * right).to_bits(), "a < 0 takes the right");
            }
        }
    }

    // Goal: mirror symmetry, bit for bit: F(u_l, u_r; a, [l, u]) = −F(u_r, u_l; −a, [−u, −l]).
    // Mirroring swaps the weights w_l and w_r and keeps w_j and the width of the fan, so every
    // term changes sign exactly. The data round, and the bounds of `Misreported` are distinct,
    // one-sided or straddling zero, so the b⁺ b⁻ term is exercised. A flux of exactly zero would
    // be the one exception, +0 against −0, and no case here gives one.
    #[test]
    fn hlle_is_antisymmetric_under_mirroring() {
        let pairs = [(0.1, 0.7), (-0.3, 0.2), (0.3, 0.3), (-0.65, -0.15)];
        for (left, right) in pairs {
            for speed in [0.45, -1.1] {
                let flux = hlle(Face { left, right }, speed);
                let mirrored = hlle(Face { left: right, right: left }, -speed);
                assert_eq!(flux.to_bits(), (-mirrored).to_bits(), "{left}, {right}, {speed}");
                assert_hlle_mirrors(Face { left, right }, speed);
            }
        }
    }

    /// Asserts that HLLE on [`Misreported`] between the states of `face`, at velocity `speed`,
    /// is minus its flux on the mirrored problem, bit for bit, for each of a few fans that hold
    /// both states' signal speeds, (a·n) u: from the slower speed less one margin to the faster
    /// plus another. Each fan is distinct, and it straddles zero or is one-sided as the speeds
    /// and the margins make it: a margin of 0 below positive speeds, or above negative ones,
    /// gives a one-sided fan.
    fn assert_hlle_mirrors(face: Face, speed: f64) {
        let (first, second) = (speed * face.left, speed * face.right);
        let (slower, faster) = (math::min(first, second), math::max(first, second));
        let margins = [(0.7, 1.3), (2.9, 0.45), (0.0, 0.8), (0.3, 0.0)];
        let mirror = Face { left: face.right, right: face.left };
        for (below, above) in margins {
            let (lower, upper) = (slower - below, faster + above);
            let speeds = SignalSpeeds { lower, upper };
            let reflected = SignalSpeeds { lower: -upper, upper: -lower };
            let direct = misreported_hlle(face, speed, speeds);
            let image = misreported_hlle(mirror, -speed, reflected);
            assert!(direct.checks_pass & image.checks_pass, "{speeds:?}: the bounds hold");
            let (flux, mirrored) = (direct.flux.value, image.flux.value);
            assert_eq!(flux.to_bits(), (-mirrored).to_bits(), "{speed}, {speeds:?}");
        }
    }

    // Goal: the formula, by hand, on distinct bounds, where the b⁺ b⁻ term is not zero, and on
    // one-sided fans, where HLLE takes one side's physical flux. States 0.5 and 1: at a = 2 the
    // physical fluxes are 1 and 2, and so are the states' signal speeds; at a = −2 they are −1
    // and −2. Each fan holds both signal speeds. The data are dyadic, so the expected fluxes are
    // exact:
    // - [−1, 3], a = 2: (3 · 1 + 1 · 2 − 3 · 0.5) / 4 = 0.875;
    // - [−3, 1], a = −2: (1 · (−1) − 3 · 2 − 3 · 0.5) / 4 = −2.125;
    // - [1, 5], a = 2: b⁻ = 0, so F = f(U_l) = 1;
    // - [−5, −1], a = −2: b⁺ = 0, so F = f(U_r) = −2.
    #[test]
    fn hlle_matches_hand_computed_values_for_distinct_bounds() {
        let face = Face { left: 0.5, right: 1.0 };
        let cases = [
            (SignalSpeeds { lower: -1.0, upper: 3.0 }, 2.0, 0.875),
            (SignalSpeeds { lower: -3.0, upper: 1.0 }, -2.0, -2.125),
            (SignalSpeeds { lower: 1.0, upper: 5.0 }, 2.0, 1.0),
            (SignalSpeeds { lower: -5.0, upper: -1.0 }, -2.0, -2.0),
        ];
        for (speeds, speed, expected) in cases {
            let flux = misreported_hlle(face, speed, speeds);
            assert!(flux.checks_pass, "{speeds:?}: the bounds reach both signal speeds");
            assert_eq!(flux.flux.value.to_bits(), f64::to_bits(expected), "{speeds:?}");
        }
    }

    // Goal: the flag that the row asserts in every build (ADR-20261215-1518) is false for each
    // wrong bound that HLLE's `debug_assert!`s reject: bounds whose larger magnitude is below
    // the left or the right state's signal speed, and bounds in the wrong order. It comes from
    // `hlle_flagged`, since in a checked build the `debug_assert!`s fire first. The wrong bounds
    // hold both states' ranges, all but the inverted ones, which miss them as any miss an
    // ordered range (`fan_checks`), and a slack of 1 sets the states' bounds above their
    // ranges, so that only the magnitude falls short: the states 3 and 1 have the speeds 6 and 2,
    // which the fan [−6, 6] holds, and the bounds 7 and 3, which its magnitude 6 reaches only
    // on the right. For right bounds the flag is true, and there `Hlle::flux` returns
    // `hlle_flagged`'s flux and flag bit for bit. For `SignalSpeeds::UNBOUNDED` HLLE's
    // flag is false in every build. Any other bound that is not finite stops HLLE: in a checked
    // build in its `debug_assert!` on the bound, and in a build without debug assertions in
    // `math::max`. Bounds that miss one side's signal range are in
    // `a_fan_narrower_than_one_sides_range_trips_the_row_backstop`.
    #[test]
    fn understated_hlle_bounds_trip_the_row_backstop() {
        let symmetric = SignalSpeeds { lower: -6.0, upper: 6.0 };
        let level = Face { left: 1.0, right: 1.0 };
        let wrong = [
            (Face { left: 3.0, right: 1.0 }, symmetric, "below the left state's bound"),
            (Face { left: 1.0, right: 3.0 }, symmetric, "below the right state's bound"),
            (level, SignalSpeeds { lower: 3.0, upper: 2.0 }, "bounds in the wrong order"),
            (level, SignalSpeeds { lower: -2.0, upper: 2.0 }, "both magnitudes too small"),
        ];
        for (face, speeds, case) in wrong {
            let parameters = MisreportedParameters { slack: 1.0, ..misreported(2.0, speeds) };
            let flagged = hlle_flagged_with(face, &parameters);
            assert!(!flagged.checks_pass, "the flag must be false: {case}");
        }
        let right = [
            (Face { left: 0.5, right: 1.0 }, SignalSpeeds { lower: -1.0, upper: 3.0 }),
            (Face { left: -3.0, right: 0.5 }, SignalSpeeds { lower: -6.0, upper: 1.0 }),
            (level, SignalSpeeds { lower: 2.0, upper: 2.0 }),
        ];
        for (face, speeds) in right {
            let flagged = misreported_hlle_flagged(face, 2.0, speeds);
            let returned = misreported_hlle(face, 2.0, speeds);
            assert!(flagged.checks_pass, "{speeds:?}: the flag must be true");
            assert_eq!(returned.checks_pass, flagged.checks_pass, "{speeds:?}: HLLE's flag");
            let (flux, expected) = (returned.flux.value, flagged.flux.value);
            assert_eq!(flux.to_bits(), expected.to_bits(), "{speeds:?}: HLLE's flux");
        }
    }

    // Goal: the per-face check on the left state names it (checked builds), on the states of
    // the first wrong case above without the slack: their bounds are 6 and 2, and the fan
    // [−4, 4] reaches only the right one. The check fires before those on the ranges.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the HLLE bounds must bound the left state's signal speed")]
    fn understated_hlle_bounds_on_the_left_are_rejected() {
        let speeds = SignalSpeeds { lower: -4.0, upper: 4.0 };
        let flux = misreported_hlle(Face { left: 3.0, right: 1.0 }, 2.0, speeds);
        unreachable!("HLLE must panic, not return {}", flux.flux.value);
    }

    // Goal: the same check on the right state (checked builds).
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the HLLE bounds must bound the right state's signal speed")]
    fn understated_hlle_bounds_on_the_right_are_rejected() {
        let speeds = SignalSpeeds { lower: -4.0, upper: 4.0 };
        let flux = misreported_hlle(Face { left: 1.0, right: 3.0 }, 2.0, speeds);
        unreachable!("HLLE must panic, not return {}", flux.flux.value);
    }

    /// Faces at velocity 2 whose states' signal speeds, (a·n) u, have opposite signs, each with
    /// a fan whose larger magnitude, 5, reaches both states' `signal_speed_max`, but which misses
    /// one end of one side's range, as the case names. The fans that hold both ranges exactly
    /// are [−3, 5] for the first two and [−5, 3] for the last two.
    const NARROW: [(Face, SignalSpeeds, &str); 4] = [
        (Face { left: -1.5, right: 2.5 }, SignalSpeeds { lower: -1.0, upper: 5.0 }, "lower, left"),
        (Face { left: 2.5, right: -1.5 }, SignalSpeeds { lower: -1.0, upper: 5.0 }, "lower, right"),
        (Face { left: 1.5, right: -2.5 }, SignalSpeeds { lower: -5.0, upper: 1.0 }, "upper, left"),
        (Face { left: -2.5, right: 1.5 }, SignalSpeeds { lower: -5.0, upper: 1.0 }, "upper, right"),
    ];

    // Goal: the flag that the row asserts in every build (ADR-20261215-1518) is false for a fan
    // that misses one end of one side's signal range, though its larger magnitude reaches both
    // sides' `signal_speed_max`: the case that a check of the magnitude alone cannot see, such
    // as the fan [−3, 5] reported as [−1, 5]. Each of the four comparisons trips alone, in the
    // cases of `NARROW`, for LLF's `flux_flagged` and for HLLE's `hlle_flagged`, which the
    // solvers call after their `debug_assert!`s.
    #[test]
    fn a_fan_narrower_than_one_sides_range_trips_the_row_backstop() {
        for (face, speeds, case) in NARROW {
            let parameters = misreported(2.0, speeds);
            let speed = math::max(speeds.lower.abs(), speeds.upper.abs());
            for value in [face.left, face.right] {
                let maximum = Misreported::signal_speed_max(Scalar { value }, &parameters);
                assert!(speed >= maximum, "{case}: the magnitude {speed} reaches {maximum}");
            }
            assert!(!checks_pass(face, speeds, speed), "LLF's flag must be false: {case}");
            let flagged = misreported_hlle_flagged(face, 2.0, speeds);
            assert!(!flagged.checks_pass, "HLLE's flag must be false: {case}");
        }
    }

    // Goal: the positive space of the range checks. Fans that reach each end of both sides'
    // ranges exactly pass them, at velocity 2: on the faces of `NARROW` with the fans that
    // hold both ranges, and on a face whose speeds 1 and 2 have one sign, with the one-sided
    // fan [1, 2]; so does advection's exact fan in every direction. Through
    // `LocalLaxFriedrichs::flux` and `Hlle::flux`, whose `debug_assert!`s hold, the flag is
    // true.
    #[test]
    fn exact_bounds_pass_the_signed_range_checks() {
        let straddling = SignalSpeeds { lower: -3.0, upper: 5.0 };
        let reversed = SignalSpeeds { lower: -5.0, upper: 3.0 };
        let exact = [
            (Face { left: -1.5, right: 2.5 }, straddling),
            (Face { left: 2.5, right: -1.5 }, straddling),
            (Face { left: 1.5, right: -2.5 }, reversed),
            (Face { left: -2.5, right: 1.5 }, reversed),
            (Face { left: 0.5, right: 1.0 }, SignalSpeeds { lower: 1.0, upper: 2.0 }),
        ];
        for (face, speeds) in exact {
            let parameters = misreported(2.0, speeds);
            let (left, right) = (Scalar { value: face.left }, Scalar { value: face.right });
            let llf =
                <LocalLaxFriedrichs as RiemannSolver<Misreported>>::flux(left, right, &parameters);
            let hlle = <Hlle as RiemannSolver<Misreported>>::flux(left, right, &parameters);
            assert!(llf.checks_pass, "{speeds:?}: LLF's flag must be true");
            assert!(hlle.checks_pass, "{speeds:?}: HLLE's flag must be true");
        }
        let (left, right) = (Scalar { value: -0.4 }, Scalar { value: 1.2 });
        for direction in Direction::ALL {
            let global = AdvectionParameters { velocity: [0.3, -1.7, 2.9] };
            let parameters = global.to_face_frame(direction);
            let llf =
                <LocalLaxFriedrichs as RiemannSolver<Advection>>::flux(left, right, &parameters);
            let hlle = <Hlle as RiemannSolver<Advection>>::flux(left, right, &parameters);
            assert!(llf.checks_pass, "{direction:?}: LLF's flag on advection's exact fan");
            assert!(hlle.checks_pass, "{direction:?}: HLLE's flag on advection's exact fan");
        }
    }

    // Goal: the per-face check of the fan's lower bound against the left state's range names it
    // (checked builds), with the data of the first case of `NARROW`, through LLF.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the fan's lower bound must be at or below the left state's range")]
    fn a_lower_bound_above_the_left_range_is_rejected() {
        let speeds = SignalSpeeds { lower: -1.0, upper: 5.0 };
        let flux = misreported_flux(Face { left: -1.5, right: 2.5 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the same check against the right state's range (checked builds), with the data of
    // the second case of `NARROW`, through HLLE.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the fan's lower bound must be at or below the right state's range")]
    fn a_lower_bound_above_the_right_range_is_rejected() {
        let speeds = SignalSpeeds { lower: -1.0, upper: 5.0 };
        let flux = misreported_hlle(Face { left: 2.5, right: -1.5 }, 2.0, speeds);
        unreachable!("HLLE must panic, not return {}", flux.flux.value);
    }

    /// The fan of the inverted-range cases: at velocity 2 it holds the range [3, 1] of the state
    /// 1, which a spread of −1 inverts, and the point 0 of the state 0, at or below each lower
    /// end and at or above each upper end. Its magnitude 3 is above their bounds 2 and 0.
    const AROUND_INVERTED: SignalSpeeds = SignalSpeeds { lower: 0.0, upper: 3.0 };

    // Goal: the flag that the row asserts in every build (ADR-20261215-1518) is false when one
    // side's signal range is inverted, though the fan holds both ranges and its magnitude
    // reaches both bounds, for LLF's `flux_flagged`, at the fan's magnitude 3, and for HLLE's
    // `hlle_flagged`. A spread of −1 inverts the range of the state 1 and leaves the state 0's
    // a point, so each side's check trips alone. Without the spread the same data pass.
    #[test]
    fn an_inverted_signal_range_trips_the_row_backstop() {
        let ordered = misreported(2.0, AROUND_INVERTED);
        let inverted = MisreportedParameters { spread: -1.0, ..ordered };
        let faces =
            [(Face { left: 1.0, right: 0.0 }, "left"), (Face { left: 0.0, right: 1.0 }, "right")];
        for (face, case) in faces {
            assert!(!llf_flag_with(face, &inverted, 3.0), "{case}: LLF's flag must be false");
            let flagged = hlle_flagged_with(face, &inverted);
            assert!(!flagged.checks_pass, "{case}: HLLE's flag must be false");
            assert!(llf_flag_with(face, &ordered, 3.0), "{case}: LLF's flag without the spread");
            let honest = hlle_flagged_with(face, &ordered);
            assert!(honest.checks_pass, "{case}: HLLE's flag without the spread");
        }
    }

    // Goal: the per-face check that the left state's range is ordered names it (checked
    // builds), with the data of the left case above, through LLF.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the left state's signal range must be ordered")]
    fn an_inverted_left_range_is_rejected() {
        let parameters =
            MisreportedParameters { spread: -1.0, ..misreported(2.0, AROUND_INVERTED) };
        let (left, right) = (Scalar { value: 1.0 }, Scalar { value: 0.0 });
        let flux =
            <LocalLaxFriedrichs as RiemannSolver<Misreported>>::flux(left, right, &parameters);
        unreachable!("LLF must panic, not return {}", flux.flux.value);
    }

    // Goal: the same check on the right state's range (checked builds), with the data of the
    // right case above, through HLLE.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the right state's signal range must be ordered")]
    fn an_inverted_right_range_is_rejected() {
        let parameters =
            MisreportedParameters { spread: -1.0, ..misreported(2.0, AROUND_INVERTED) };
        let (left, right) = (Scalar { value: 0.0 }, Scalar { value: 1.0 });
        let flux = <Hlle as RiemannSolver<Misreported>>::flux(left, right, &parameters);
        unreachable!("HLLE must panic, not return {}", flux.flux.value);
    }

    // Goal: the per-face check of the fan's upper bound against the left state's range names it
    // (checked builds), with the data of the third case of `NARROW`, through HLLE.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the fan's upper bound must be at or above the left state's range")]
    fn an_upper_bound_below_the_left_range_is_rejected() {
        let speeds = SignalSpeeds { lower: -5.0, upper: 1.0 };
        let flux = misreported_hlle(Face { left: 1.5, right: -2.5 }, 2.0, speeds);
        unreachable!("HLLE must panic, not return {}", flux.flux.value);
    }

    // Goal: the same check against the right state's range (checked builds), with the data of
    // the last case of `NARROW`, through LLF.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the fan's upper bound must be at or above the right state's range")]
    fn an_upper_bound_below_the_right_range_is_rejected() {
        let speeds = SignalSpeeds { lower: -5.0, upper: 1.0 };
        let flux = misreported_flux(Face { left: -2.5, right: 1.5 }, 2.0, speeds);
        unreachable!("LLF must panic, not return {flux}");
    }

    // Goal: the degenerate fan b⁺ = b⁻ = 0 gives ½ (f(U_l) + f(U_r)), not 0/0. Through
    // `Hlle::flux`, advection at rest gives 0 with its exact bounds. A fan of [0, 0] with a
    // nonzero physical flux understates `Misreported`'s signal speed, so `hlle_flagged` shows
    // the flux, with its flag false: states 1 and 3 at a = 2 give ½ (2 + 6) = 4, also when the
    // lower bound is −0, and the mirrored problem gives −4 bit for bit.
    #[test]
    fn hlle_with_a_stationary_fan_averages_the_physical_fluxes() {
        assert_eq!(hlle(Face { left: 0.3, right: 0.7 }, 0.0).to_bits(), 0, "advection at rest");
        let face = Face { left: 1.0, right: 3.0 };
        let mirror = Face { left: 3.0, right: 1.0 };
        for lower in [0.0, -0.0] {
            let speeds = SignalSpeeds { lower, upper: 0.0 };
            let flux = misreported_hlle_flagged(face, 2.0, speeds);
            assert!(!flux.checks_pass, "[{lower}, 0] understates the signal speeds");
            assert_eq!(flux.flux.value.to_bits(), 4.0_f64.to_bits(), "[{lower}, 0]");
            let reflected = SignalSpeeds { lower: -0.0, upper: -lower };
            let image = misreported_hlle_flagged(mirror, -2.0, reflected);
            assert_eq!(image.flux.value.to_bits(), (-4.0_f64).to_bits(), "the mirror image");
        }
    }

    // Goal: the jump's weight does not overflow where b⁺ b⁻ would, as long as b⁺ − b⁻ is finite.
    // For the bounds ±1e200,
    // b⁺ b⁻ is −∞ in `f64`, and b⁺ b⁻ / (b⁺ − b⁻) would make the flux NaN. HLLE computes the
    // weight as −(w_l w_r)(b⁺ − b⁻) = −¼ · 2e200, which is finite, and with equal states 1 at
    // a = 1 the flux is the physical flux 1, bit for bit.
    #[test]
    fn hlle_with_huge_bounds_stays_finite() {
        let speeds = SignalSpeeds { lower: -1.0e200, upper: 1.0e200 };
        assert!((speeds.lower * speeds.upper).is_infinite(), "b⁺ b⁻ overflows");
        let face = misreported_hlle(Face { left: 1.0, right: 1.0 }, 1.0, speeds);
        assert!(face.checks_pass, "the bounds exceed the signal speeds");
        assert_eq!(face.flux.value.to_bits(), 1.0_f64.to_bits(), "the physical flux");
    }

    // Goal: a fan without finite bounds is replaced by one that stands still, [0, 0], with a false
    // flag, and finite bounds are kept bit for bit, with a true one. In a checked build the solvers
    // return before they use the replacement, so the test calls `bounded_or_still` itself.
    #[test]
    fn a_fan_without_bounds_is_replaced_by_one_that_stands_still() {
        let (still, still_bounded) = bounded_or_still(SignalSpeeds::UNBOUNDED);
        assert!(!still_bounded, "the flag of the unbounded fan");
        assert_eq!([still.lower, still.upper].map(f64::to_bits), [0; 2], "{still:?} stands still");
        let (kept, kept_bounded) = bounded_or_still(SignalSpeeds { lower: -3.0, upper: 5.0 });
        assert!(kept_bounded, "the flag of finite bounds");
        let expected = [-3.0, 5.0].map(f64::to_bits);
        assert_eq!([kept.lower, kept.upper].map(f64::to_bits), expected, "{kept:?} is kept");
    }
}
