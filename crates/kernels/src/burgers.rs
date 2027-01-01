//! Inviscid Burgers' equation as an equation system, and its exact Riemann solver (ADR-0037).
//!
//! The system is ∂u/∂t + ∂(½u²)/∂x = 0 for one scalar u (*Finite Volume Methods for Hyperbolic
//! Problems*, 2002, ch. 11; Toro, *Riemann Solvers and Numerical Methods for Fluid Dynamics*,
//! ch. 2). In the 3D data model the flux along every face normal is ½u², so the system is
//! ∂u/∂t + ∇·(½u² (1, 1, 1)) = 0. It has no parameter: its parameters are an empty struct, and
//! the face frame leaves the state as it is, so that a problem along y or z gives the bits of the
//! same problem along x (ADR-0042, point 4). The state is advection's [`Scalar`]: u is both the
//! conserved and the primitive variable, and as a flux the scalar holds ½u².
//!
//! The characteristic speed is u. The fan of the Riemann problem between the states `u_L` and
//! `u_R` lies in `[min(u_L, u_R), max(u_L, u_R)]`: a shock moves at `s = ½(u_L + u_R)`, between
//! the two, and a rarefaction fills `[u_L, u_R]` (FVM ch. 11). Those are the bounds that LLF and
//! HLLE get from [`WaveSpeedBounds::signal_speeds`]: exact for a rarefaction, and wider than the
//! one speed s of a shock. A state's signed range of signal speeds is the point u.
//!
//! [`ExactBurgers`] is Godunov's flux, from the exact solution of the Riemann problem on the face
//! (FVM ch. 12). It is per system, like HLLC (ADR-0037, point 2).

use crate::advection::Scalar;
use crate::math;
use crate::riemann::{CheckedFlux, RiemannSolver};
use crate::system::{
    AdmissibleStates, Direction, EquationSystem, FaceFrame, Finite, InadmissibleVariable,
    SignalSpeeds, WaveSpeedBounds,
};

/// Inviscid Burgers' equation for one scalar, with the flux ½u² along every face normal.
#[derive(Clone, Copy, Debug)]
pub struct Burgers;

/// The parameters of Burgers' equation: there are none, so a configuration has no key for a
/// parameter of the equation.
#[derive(Clone, Copy, Debug)]
pub struct BurgersParameters;

impl FaceFrame for BurgersParameters {
    /// There is no parameter, so the face frame leaves the parameters as they are.
    fn to_face_frame(self, _direction: Direction) -> Self {
        self
    }

    /// There is no parameter, so the face frame leaves the parameters as they are.
    fn to_global_frame(self, _direction: Direction) -> Self {
        self
    }
}

impl EquationSystem for Burgers {
    type Conserved = Scalar;
    type Parameters = BurgersParameters;
    type Primitive = Scalar;

    /// The scalar is its own primitive variable.
    fn primitive_from_conserved(conserved: Scalar, _parameters: &BurgersParameters) -> Scalar {
        debug_assert!(conserved.value.is_finite(), "the Burgers state must be finite");
        conserved
    }

    /// The scalar is its own conserved variable.
    fn conserved_from_primitive(primitive: Scalar, _parameters: &BurgersParameters) -> Scalar {
        debug_assert!(primitive.value.is_finite(), "the Burgers state must be finite");
        primitive
    }

    /// F·n = ½u², whatever the normal.
    ///
    /// The square is its one rounding: halving is exact unless the half is subnormal. f(−u) is
    /// f(u) bit for bit, since (−u)(−u) is u u exactly, and f(u) is +0 or positive, never −0.
    ///
    /// It is ∞ where u² is too large for an `f64`, from |u| of about 1.3e154. The solvers fold that
    /// into their flag (`crate::riemann`, A flux that is not finite).
    fn flux_physical(primitive: Scalar, _parameters: &BurgersParameters) -> Scalar {
        debug_assert!(primitive.value.is_finite(), "the Burgers state must be finite");
        Scalar { value: 0.5 * (primitive.value * primitive.value) }
    }

    /// The magnitude |u| of the characteristic speed u.
    fn signal_speed_max(primitive: Scalar, _parameters: &BurgersParameters) -> f64 {
        debug_assert!(primitive.value.is_finite(), "the Burgers state must be finite");
        primitive.value.abs()
    }
}

impl WaveSpeedBounds for Burgers {
    /// The smaller and the larger of the two states: every wave of the fan moves at a speed
    /// between them. The bounds are exact for a rarefaction, and wider than the one speed of a
    /// shock, `½(u_L + u_R)`. They hold each state's range, the point u, and their larger
    /// magnitude is the larger |u|, so LLF's and HLLE's checks on the fan pass.
    fn signal_speeds(left: Scalar, right: Scalar, _parameters: &BurgersParameters) -> SignalSpeeds {
        debug_assert!(left.value.is_finite(), "the left state must be finite");
        debug_assert!(right.value.is_finite(), "the right state must be finite");
        let lower = math::min(left.value, right.value);
        let upper = math::max(left.value, right.value);
        SignalSpeeds { lower, upper }
    }

    /// The one characteristic speed of a state is u, so its range is the point u.
    fn signal_range(primitive: Scalar, _parameters: &BurgersParameters) -> SignalSpeeds {
        debug_assert!(primitive.value.is_finite(), "the Burgers state must be finite");
        let speed = primitive.value;
        SignalSpeeds { lower: speed, upper: speed }
    }
}

impl AdmissibleStates for Burgers {
    /// Every finite state is admissible: u has no sign or range to keep.
    fn is_admissible(primitive: Scalar, _parameters: &BurgersParameters) -> bool {
        primitive.is_finite()
    }

    /// The variable refused is u, if it is not finite.
    fn inadmissible_variable(
        conserved: Scalar,
        _parameters: &BurgersParameters,
    ) -> Option<InadmissibleVariable> {
        let refused = InadmissibleVariable { name: "u", value: conserved.value };
        (!conserved.is_finite()).then_some(refused)
    }
}

/// The exact Riemann solver of Burgers' equation: Godunov's flux, the physical flux of the exact
/// solution of the Riemann problem on the face, x/t = 0 (FVM ch. 12).
///
/// It is F = f(u*), where u* is the exact solution on the face:
///
/// - at a rarefaction, `u_L ≤ u_R`, which fills `[u_L, u_R]`: `u_L` if `u_L ≥ 0`, where the whole
///   fan moves right; `u_R` if `u_R ≤ 0`, where it moves left; and the sonic state 0 if `u_L < 0 <
///   u_R`, the transonic rarefaction, whose flux is 0;
/// - at a shock, `u_L > u_R`, which moves at `s = ½(u_L + u_R)`: `u_L` if s > 0, and `u_R` if s ≤
///   0. At s = 0 the shock stays on the face, and `f(u_L)` is `f(u_R)` bit for bit, since `u_R =
///   −u_L`.
///
/// That is the smallest f over `[u_L, u_R]` at a rarefaction and the largest over `[u_R, u_L]`
/// at a shock: Godunov's flux for a convex flux. Only the sign of s matters, which the sum
/// `u_L + u_R` has whether it rounds or not, so the solver compares the sum with 0. F is f of
/// one of `u_L`, `u_R` and 0, with no rounding but f's own.
///
/// It is written so that the mirrored problem, `(u_L, u_R) → (−u_R, −u_L)`, gives the same flux
/// bit for bit: mirroring keeps a rarefaction a rarefaction and a shock a shock, swaps the cases
/// `u_L ≥ 0` and `u_R ≤ 0`, and negates s, so each case takes f of the negated state, which has
/// the same bits. Where two cases meet, `u_L = u_R = 0` or s = 0, both give the same bits. It is
/// consistent, F(u, u) = f(u), since u* is then u.
///
/// # The checks
///
/// The solver uses no bounds on the fan, so it has no fan to check. It checks Godunov's
/// inequalities instead: at a rarefaction F is at most `f(u_L)` and `f(u_R)`, and at a shock at
/// least both. They are `debug_assert!`s per face, and are folded without a branch, with the
/// check that both states are finite, into the flag it returns, [`CheckedFlux::checks_pass`],
/// which the loop over the row asserts once per row, in every build (ADR-20261215-1518).
///
/// The inequalities catch every wrong choice at a shock, whose flux is the larger of the two,
/// and a rarefaction's flux taken from the side whose flux is the larger. They cannot see a
/// rarefaction's flux at or below both sides' fluxes, such as 0 where the rarefaction is not
/// transonic, or the smaller of `f(u_L)` and `f(u_R)` where it is. The M1 plan leaves those to
/// the unit tests, which take every case, and to the reference checks that it runs on every
/// Burgers combination: the smooth problem's error ceiling and the transonic check.
///
/// The flag also holds that the flux is finite, in every build and with no `debug_assert!`
/// (`crate::riemann`, A flux that is not finite). Where the physical flux of either side is too
/// large for an `f64`, the solver returns the sum of the two, which is ∞, with a false flag, and
/// the run stops there, as with LLF and HLLE. Godunov's flux itself can be finite there, such as ½
/// at a rarefaction from u = 1 to u = 1e200.
#[derive(Clone, Copy, Debug)]
pub struct ExactBurgers;

impl RiemannSolver<Burgers> for ExactBurgers {
    fn flux(left: Scalar, right: Scalar, parameters: &BurgersParameters) -> CheckedFlux<Scalar> {
        let sides = Sides {
            left: left.value,
            right: right.value,
            flux_left: Burgers::flux_physical(left, parameters).value,
            flux_right: Burgers::flux_physical(right, parameters).value,
        };
        let face = exact_flagged(sides, *parameters);
        // #[gamma::skip(stmt.delete_call, reason = "the exact flux always passes the check")]
        // #[gamma::skip(call.replace_with_default, reason = "the exact flux always passes it")]
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        debug_assert_godunov(sides, face.flux.value);
        // A select between two values, not an exit from the face loop (ADR-20261215-1518).
        let sides_finite = sides.flux_left.is_finite() & sides.flux_right.is_finite();
        let overflowed = Scalar { value: sides.flux_left + sides.flux_right };
        let flux = if sides_finite { face.flux } else { overflowed };
        CheckedFlux { flux, checks_pass: face.checks_pass & flux.is_finite() }
    }
}

/// Godunov's flux between the `sides`, and the flag of [`godunov_checks`].
/// [`ExactBurgers::flux`] returns both where the physical fluxes of both `sides` are finite, and
/// folds into the flag that its flux is finite.
///
/// It has no `debug_assert!` on Godunov's inequalities, so that a test can see the flag false:
/// `flux` asserts them per face, in checked builds, on what this returns. It reads the states
/// of the `sides` and leaves their fluxes to the flag.
fn exact_flagged(sides: Sides, parameters: BurgersParameters) -> CheckedFlux<Scalar> {
    let state = Scalar { value: state_on_the_face(sides) };
    let flux = Burgers::flux_physical(state, &parameters);
    debug_assert!(flux.value >= 0.0, "the exact flux is ½u* u*, so it is not negative");
    CheckedFlux { flux, checks_pass: godunov_checks(sides, flux.value) }
}

/// The exact solution u* of the Riemann problem between the states of the `sides` on the face,
/// x/t = 0, whose flux is Godunov's: [`ExactBurgers`] lists the cases.
///
/// u* is one of the two states or 0, the sonic state of a transonic rarefaction, which lies
/// between them when both are finite. The choice between the cases is a select between values,
/// not an exit from the face loop.
fn state_on_the_face(sides: Sides) -> f64 {
    let Sides { left, right, .. } = sides;
    let finite = left.is_finite() & right.is_finite();
    // #[gamma::skip(relational.lt_to_le, reason = "equal states give the same flux on both sides")]
    let shock = right < left;
    // #[gamma::skip(relational.gt_to_ge, reason = "at s = 0 both sides have the same flux")]
    let shock_moves_right = left + right > 0.0;
    // #[gamma::skip(relational.ge_to_gt, relational.le_to_lt, reason = "a zero state has flux +0")]
    let state = if shock {
        if shock_moves_right { left } else { right }
    } else if left >= 0.0 {
        left
    } else if right <= 0.0 {
        right
    } else {
        0.0
    };
    debug_assert!(
        !finite || state >= math::min(left, right),
        "the state on the face is at least the smaller state",
    );
    debug_assert!(
        !finite || state <= math::max(left, right),
        "the state on the face is at most the larger state",
    );
    state
}

/// The states on the two sides of a face and their physical fluxes, which Godunov's
/// inequalities compare the exact flux with.
#[derive(Clone, Copy, Debug)]
struct Sides {
    /// The state `u_L`, on the side the normal points away from.
    left: f64,
    /// The state `u_R`, on the side the normal points to.
    right: f64,
    /// The physical flux `f(u_L)`.
    flux_left: f64,
    /// The physical flux `f(u_R)`.
    flux_right: f64,
}

/// Asserts Godunov's inequalities for the flux `flux` between the `sides`, per face in checked
/// builds: at a rarefaction, `u_L ≤ u_R`, it is at most both sides' physical fluxes, and at a
/// shock at least both. [`godunov_checks`] folds the same comparisons into the flag.
///
/// They hold for a flux that is ∞ too, and a flux that is NaN fails them. They compare with each
/// side on its own, since `math::min` and `math::max` would stop the run at an infinite flux.
fn debug_assert_godunov(sides: Sides, flux: f64) {
    let rarefaction = sides.left <= sides.right;
    debug_assert!(
        !rarefaction || (flux <= sides.flux_left && flux <= sides.flux_right),
        "at a rarefaction the exact flux must be at most both sides' physical fluxes",
    );
    debug_assert!(
        rarefaction || (flux >= sides.flux_left && flux >= sides.flux_right),
        "at a shock the exact flux must be at least both sides' physical fluxes",
    );
}

/// Godunov's inequalities for the flux `flux` between the `sides`, as one flag without a branch
/// (ADR-20261215-1518): at a rarefaction, `u_L ≤ u_R`, the flux is at most both sides' physical
/// fluxes, and at a shock, `u_L > u_R`, at least both; and both states are finite.
///
/// A state that is not finite makes the flag false, and so does a flux that is NaN. In a build
/// without debug checks that matters: Godunov's flux at such a state can be finite, as
/// `state_on_the_face` can pick the other state or 0. [`ExactBurgers::flux`] returns one that is
/// not finite in its place, since the physical flux of that side is not finite. So the row's
/// assertion of the flag stops the run, naming the cell, and the update's check that the fluxes are
/// finite would stop it after that. Reconstruction also asserts that the face states are finite, in
/// every build (`crate::reconstruct`).
fn godunov_checks(sides: Sides, flux: f64) -> bool {
    let rarefaction = sides.left <= sides.right;
    let shock = sides.left > sides.right;
    let finite = sides.left.is_finite() & sides.right.is_finite();
    debug_assert!(
        !finite || sides.flux_left >= 0.0,
        "the left side's physical flux is ½u², so it is not negative",
    );
    debug_assert!(
        !finite || sides.flux_right >= 0.0,
        "the right side's physical flux is ½u², so it is not negative",
    );
    let below_left = flux <= sides.flux_left;
    let below_right = flux <= sides.flux_right;
    let above_left = flux >= sides.flux_left;
    let above_right = flux >= sides.flux_right;
    let rarefaction_holds = rarefaction & below_left & below_right;
    let shock_holds = shock & above_left & above_right;
    let inequalities_hold = rarefaction_holds | shock_holds;
    finite & inequalities_hold
}

#[cfg(test)]
mod tests {
    use super::{Burgers, BurgersParameters, ExactBurgers, Sides, exact_flagged, godunov_checks};
    use crate::advection::Scalar;
    use crate::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
    use crate::system::{AdmissibleStates, Direction, EquationSystem, FaceFrame, WaveSpeedBounds};

    /// The physical flux ½u² of the state `value`.
    fn physical(value: f64) -> f64 {
        Burgers::flux_physical(Scalar { value }, &BurgersParameters).value
    }

    /// The states on either side of a face, named at the call site.
    #[derive(Clone, Copy, Debug)]
    struct Face {
        /// The state on the left of the face.
        left: f64,
        /// The state on the right of the face.
        right: f64,
    }

    /// The exact flux between the states of `face`, whose flag must be true.
    fn exact(face: Face) -> f64 {
        let checked = <ExactBurgers as RiemannSolver<Burgers>>::flux(
            Scalar { value: face.left },
            Scalar { value: face.right },
            &BurgersParameters,
        );
        assert!(checked.checks_pass, "{face:?}: the exact flux meets Godunov's inequalities");
        checked.flux.value
    }

    /// The sides of `face`, with the physical fluxes of its states.
    fn sides(face: Face) -> Sides {
        let Face { left, right } = face;
        Sides { left, right, flux_left: physical(left), flux_right: physical(right) }
    }

    // Goal: the flux along every face normal is ½u², with the same bits in every direction:
    // the face frame leaves the state and the empty parameters as they are. The squares and
    // halves are dyadic, so exact, −0 gives +0, and the last case checks one that rounds
    // against the plain expression.
    #[test]
    fn flux_is_half_the_square_along_every_normal() {
        let cases = [
            (3.0, 4.5),
            (-3.0, 4.5),
            (-0.75, 0.281_25),
            (1.5, 1.125),
            (0.0, 0.0),
            (-0.0, 0.0),
            (0.1, 0.5 * (0.1_f64 * 0.1)),
        ];
        for direction in Direction::ALL {
            let parameters = BurgersParameters.to_face_frame(direction);
            for (value, expected) in cases {
                let state = Scalar { value }.to_face_frame(direction);
                let flux = Burgers::flux_physical(state, &parameters);
                assert_eq!(flux.value.to_bits(), f64::to_bits(expected), "{direction:?}, {value}");
            }
        }
    }

    // Goal: the bounds on the fan are the smaller and the larger of the two states, whichever
    // side each is on, on fans of one sign and on fans that straddle 0; a state's signed range
    // is the point u, and its bound on the signal speed is |u|, bit for bit.
    #[test]
    fn the_fan_bounds_are_the_smaller_and_the_larger_state() {
        let fans = [
            (-1.0, 2.5, -1.0, 2.5),
            (2.5, -1.0, -1.0, 2.5),
            (0.5, 1.5, 0.5, 1.5),
            (-0.25, -3.0, -3.0, -0.25),
            (0.7, 0.7, 0.7, 0.7),
        ];
        for (left, right, lower, upper) in fans {
            let (left_state, right_state) = (Scalar { value: left }, Scalar { value: right });
            let speeds = Burgers::signal_speeds(left_state, right_state, &BurgersParameters);
            assert_eq!(speeds.lower.to_bits(), f64::to_bits(lower), "lower, {left}, {right}");
            assert_eq!(speeds.upper.to_bits(), f64::to_bits(upper), "upper, {left}, {right}");
        }
        for (value, magnitude) in [(-2.5, 2.5), (0.0, 0.0), (0.7, 0.7)] {
            let state = Scalar { value };
            let range = Burgers::signal_range(state, &BurgersParameters);
            assert_eq!(range.lower.to_bits(), value.to_bits(), "the range's lower end, {value}");
            assert_eq!(range.upper.to_bits(), value.to_bits(), "the range's upper end, {value}");
            let bound = Burgers::signal_speed_max(state, &BurgersParameters);
            assert_eq!(bound.to_bits(), f64::to_bits(magnitude), "|u|, {value}");
        }
    }

    // Goal: the exact flux takes each case of Godunov's flux (`ExactBurgers`): shocks moving
    // right, left and not at all, with states of one sign and of both, shocks into and from
    // rest, and rarefactions on either side of the face, from and to rest among them. Wherever
    // the case allows, the other side's flux differs from the expected one, so a flux from the
    // wrong side fails. The data are dyadic, so the expected fluxes are exact. The last four
    // cases round, and are compared with the physical flux of the side that the case takes.
    // The transonic rarefaction has its own test.
    #[test]
    fn the_exact_flux_matches_each_godunov_case() {
        let cases = [
            (2.0, 1.0, 2.0, "a shock moving right, s = 1.5"),
            (2.0, -1.0, 2.0, "a shock moving right with states of both signs, s = 0.5"),
            (-0.5, -3.0, 4.5, "a shock moving left, s = −1.75"),
            (0.5, -1.5, 1.125, "a shock moving left with states of both signs, s = −0.5"),
            (1.5, -1.5, 1.125, "a shock that stays on the face, s = 0"),
            (1.0, 0.0, 0.5, "a shock into rest, s = 0.5"),
            (0.0, -1.0, 0.5, "a shock from rest, s = −0.5"),
            (0.5, 2.0, 0.125, "a rarefaction moving right"),
            (-3.0, -0.5, 0.125, "a rarefaction moving left"),
            (0.0, 1.5, 0.0, "a rarefaction from rest, moving right"),
            (-1.5, 0.0, 0.0, "a rarefaction to rest, moving left"),
        ];
        for (left, right, expected, case) in cases {
            assert_eq!(exact(Face { left, right }).to_bits(), f64::to_bits(expected), "{case}");
        }
        let rounded = [
            (0.7, 0.1, 0.7, "a shock moving right"),
            (-0.1, -0.7, -0.7, "a shock moving left"),
            (0.1, 0.7, 0.1, "a rarefaction moving right"),
            (-0.7, -0.1, -0.1, "a rarefaction moving left"),
        ];
        for (left, right, side, case) in rounded {
            assert_eq!(
                exact(Face { left, right }).to_bits(),
                physical(side).to_bits(),
                "{case}, rounded"
            );
        }
    }

    // Goal: at a transonic rarefaction, `u_L < 0 < u_R`, the state on the face is the sonic
    // state 0, and the exact flux is +0, bit for bit, though both sides' physical fluxes are
    // positive: on the symmetric fan of the M1 plan's Riemann problem 2, on fans that are not
    // symmetric, and on data that round.
    #[test]
    fn the_exact_flux_is_zero_at_a_transonic_rarefaction() {
        let fans = [(-1.0, 1.0), (-1.0, 2.0), (-2.0, 0.5), (-0.3, 0.7), (-1.0e-3, 1.0e3)];
        for (left, right) in fans {
            assert!(physical(left) > 0.0, "{left}: the left side's flux is positive");
            assert!(physical(right) > 0.0, "{right}: the right side's flux is positive");
            assert_eq!(exact(Face { left, right }).to_bits(), 0.0_f64.to_bits(), "{left}, {right}");
        }
    }

    // Goal: consistency, F(u, u) = f(u), and mirror symmetry, F(u_L, u_R) = F(−u_R, −u_L), both
    // bit for bit: on data that round, on shocks and rarefactions of one sign and of both, on
    // the shock that stays on the face, where two cases meet, and on zeros of both signs.
    #[test]
    fn the_exact_flux_is_consistent_and_mirror_symmetric_bitwise() {
        for value in [-2.5, -0.7, -0.0, 0.0, 0.1, 1.0, 3.0, 1.0e100] {
            let consistent = exact(Face { left: value, right: value }).to_bits();
            assert_eq!(consistent, physical(value).to_bits(), "F({value}, {value})");
        }
        let pairs = [
            (0.1, 0.7),
            (0.7, 0.1),
            (-0.3, 0.2),
            (0.3, -0.2),
            (2.0, -1.0),
            (1.0, -1.0),
            (-1.3, -2.9),
            (1.0e-3, -1.0e3),
            (0.0, -0.0),
            (-0.0, 0.0),
        ];
        for (left, right) in pairs {
            let mirrored = exact(Face { left: -right, right: -left }).to_bits();
            assert_eq!(exact(Face { left, right }).to_bits(), mirrored, "{left}, {right}");
        }
    }

    // Goal: M0's LLF and M0b's HLLE, generic over the system, open the transonic rarefaction
    // of Burgers with the hand-computed flux −½ at u_L = −1, u_R = 1 (the M1 plan, Numerics):
    // LLF is ½(½ + ½) − ½ · 1 · 2, and HLLE, with b⁺ = 1 and b⁻ = −1, is (½ + ½ − 2)/2. At rest,
    // u_L = u_R = 0, HLLE's fan does not move, b⁺ = b⁻ = 0, and it gives ½(f(0) + f(0)) = +0.
    // Burgers' bounds pass both solvers' checks on the fan. The data are dyadic, so the
    // comparisons are bitwise.
    #[test]
    fn llf_and_hlle_match_hand_computed_transonic_values() {
        let (left, right) = (Scalar { value: -1.0 }, Scalar { value: 1.0 });
        let parameters = BurgersParameters;
        let llf = <LocalLaxFriedrichs as RiemannSolver<Burgers>>::flux(left, right, &parameters);
        let hlle = <Hlle as RiemannSolver<Burgers>>::flux(left, right, &parameters);
        assert!(llf.checks_pass, "LLF's checks on Burgers' fan");
        assert!(hlle.checks_pass, "HLLE's checks on Burgers' fan");
        assert_eq!(llf.flux.value.to_bits(), (-0.5_f64).to_bits(), "LLF at the transonic face");
        assert_eq!(hlle.flux.value.to_bits(), (-0.5_f64).to_bits(), "HLLE at the transonic face");
        let rest = Scalar { value: 0.0 };
        let still = <Hlle as RiemannSolver<Burgers>>::flux(rest, rest, &parameters);
        assert!(still.checks_pass, "HLLE's checks on Burgers at rest");
        assert_eq!(still.flux.value.to_bits(), 0.0_f64.to_bits(), "HLLE at rest");
    }

    // Goal: the flag that the row asserts in every build (ADR-20261215-1518) is false for a
    // flux from the wrong side: at a shock, the smaller side's physical flux, on shocks moving
    // either way; at a rarefaction, the larger side's, on fans moving either way and on the
    // transonic fan. It is true for the exact flux of the same faces. States that are not
    // finite are in `a_state_that_is_not_finite_trips_the_row_backstop`.
    #[test]
    fn a_flux_from_the_wrong_side_trips_the_row_backstop() {
        let wrong = [
            (2.0, 1.0, 0.5, "a shock moving right, with the right state's flux"),
            (0.5, -1.5, 0.125, "a shock moving left, with the left state's flux"),
            (0.5, 2.0, 2.0, "a rarefaction moving right, with the right state's flux"),
            (-3.0, -0.5, 4.5, "a rarefaction moving left, with the left state's flux"),
            (-1.0, 2.0, 2.0, "a transonic rarefaction, with the right state's flux"),
        ];
        for (left, right, flux, case) in wrong {
            let face = sides(Face { left, right });
            assert!(!godunov_checks(face, flux), "the flag must be false: {case}");
            assert!(
                godunov_checks(face, exact(Face { left, right })),
                "the flag must be true: {case}"
            );
        }
    }

    /// The sides of `face` as a build without debug checks computes them, where the physical
    /// flux of a state that is not finite does not stop: ½u² as `Burgers::flux_physical` has it.
    fn unchecked_sides(face: Face) -> Sides {
        let Face { left, right } = face;
        let (flux_left, flux_right) = (0.5 * (left * left), 0.5 * (right * right));
        Sides { left, right, flux_left, flux_right }
    }

    // Goal: the flag that the row asserts in every build (ADR-20261215-1518) is false for a
    // state that is NaN or infinite, on either side, though Godunov's flux is finite there, as
    // the state on the face is the other state or 0. Flux and flag come from `exact_flagged`, as in
    // a build without debug checks: a checked build stops such a state first, in the physical flux.
    // `ExactBurgers::flux` returns a flux that is not finite in place of that one. Where the
    // physical fluxes of both sides are finite, it returns the flux and the flag of `exact_flagged`
    // bit for bit.
    #[test]
    fn a_state_that_is_not_finite_trips_the_row_backstop() {
        let (nan, infinity) = (f64::NAN, f64::INFINITY);
        let wrong = [
            (Face { left: nan, right: 1.0 }, "a NaN on the left"),
            (Face { left: 1.0, right: nan }, "a NaN on the right"),
            (Face { left: -infinity, right: -1.0 }, "an infinite state on the left"),
            (Face { left: 1.0, right: infinity }, "an infinite state on the right"),
            (Face { left: -infinity, right: infinity }, "infinite states on both sides"),
        ];
        for (face, case) in wrong {
            let flagged = exact_flagged(unchecked_sides(face), BurgersParameters);
            assert!(flagged.flux.value.is_finite(), "{case}: the flux is finite");
            assert!(!flagged.checks_pass, "the flag must be false: {case}");
        }
        for face in [Face { left: 2.0, right: -1.0 }, Face { left: -0.3, right: 0.7 }] {
            let flagged = exact_flagged(sides(face), BurgersParameters);
            let returned = <ExactBurgers as RiemannSolver<Burgers>>::flux(
                Scalar { value: face.left },
                Scalar { value: face.right },
                &BurgersParameters,
            );
            assert!(flagged.checks_pass, "{face:?}: the flag must be true");
            assert_eq!(returned.checks_pass, flagged.checks_pass, "{face:?}: the flag");
            let (flux, expected) = (returned.flux.value, flagged.flux.value);
            assert_eq!(flux.to_bits(), expected.to_bits(), "{face:?}: the flux");
        }
    }

    // Goal: the per-face check at a rarefaction names it (checked builds), with the wrong flux
    // of the rarefaction moving right above.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "at a rarefaction the exact flux must be at most both sides'")]
    fn a_rarefaction_flux_above_a_side_is_rejected() {
        super::debug_assert_godunov(sides(Face { left: 0.5, right: 2.0 }), 2.0);
        unreachable!("the check must panic on the flux 2 of the rarefaction from 0.5 to 2");
    }

    // Goal: the per-face check at a shock names it (checked builds), with the wrong flux of the
    // shock moving right above.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "at a shock the exact flux must be at least both sides'")]
    fn a_shock_flux_below_a_side_is_rejected() {
        super::debug_assert_godunov(sides(Face { left: 2.0, right: 1.0 }), 0.5);
        unreachable!("the check must panic on the flux 0.5 of the shock from 2 to 1");
    }

    // Goal: a NaN state fails in the exact flux, not three kernels later (checked builds).
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "the Burgers state must be finite")]
    fn a_nan_state_is_rejected_by_the_exact_flux() {
        let flux = exact(Face { left: 1.0, right: f64::NAN });
        unreachable!("the exact flux must panic, not return {flux}");
    }

    // Goal: a flux that overflows from a finite state is rejected by the flag of each solver that
    // runs Burgers, in every build and with no panic at the face, so that the row's assertion can
    // name the cell, as `a_flux_too_large_for_an_f64_names_the_cell_and_the_cause` of the solver's
    // Burgers tests shows. Method: the square of 1e200 is ∞ in `f64`. By the case:
    // - both sides overflow, in equal states, a shock that stays on the face, a rarefaction and a
    //   transonic one;
    // - one side does: at a shock, whose flux is that side's, and at rarefactions, where Godunov's
    //   flux is the other side's or 0;
    // - the states ±1e308, whose difference overflows too, which makes the weight of HLLE's jump
    //   NaN.
    // Each pair is tried with its mirror image.
    #[test]
    fn an_overflowing_flux_is_rejected() {
        let physical = Burgers::flux_physical(Scalar { value: 1.0e200 }, &BurgersParameters);
        assert!(physical.value.is_infinite(), "the physical flux: {physical:?}");
        let pairs = [
            (1.0e200, 1.0e200),
            (1.0e200, -1.0e200),
            (1.0e200, 1.0e201),
            (-1.0e200, 1.0e200),
            (1.0e200, 1.0),
            (1.0, 1.0e200),
            (-1.0, 1.0e200),
            (-1.0e308, 1.0e308),
        ];
        let mirrored = pairs.map(|(left, right)| (-right, -left));
        let parameters = BurgersParameters;
        for (left, right) in pairs.into_iter().chain(mirrored) {
            let (below, above) = (Scalar { value: left }, Scalar { value: right });
            let faces = [
                <LocalLaxFriedrichs as RiemannSolver<Burgers>>::flux(below, above, &parameters),
                <Hlle as RiemannSolver<Burgers>>::flux(below, above, &parameters),
                <ExactBurgers as RiemannSolver<Burgers>>::flux(below, above, &parameters),
            ];
            for (face, solver) in faces.into_iter().zip(["LLF", "HLLE", "exact"]) {
                assert!(!face.checks_pass, "{solver}, {left:e}, {right:e}: {face:?}");
                assert!(!face.flux.value.is_finite(), "{solver}, {left:e}, {right:e}: {face:?}");
            }
        }
    }

    // Goal: the scalar is its own primitive and conserved variable, and the face frame leaves
    // it as it is, bit for bit, in every direction.
    #[test]
    fn scalar_converts_and_permutes_to_itself() {
        let state = Scalar { value: -0.7 };
        let primitive = Burgers::primitive_from_conserved(state, &BurgersParameters);
        let conserved = Burgers::conserved_from_primitive(state, &BurgersParameters);
        assert_eq!(primitive.value.to_bits(), state.value.to_bits(), "to primitive");
        assert_eq!(conserved.value.to_bits(), state.value.to_bits(), "to conserved");
        for direction in Direction::ALL {
            let face = state.to_face_frame(direction);
            let global = state.to_global_frame(direction);
            assert_eq!(face.value.to_bits(), state.value.to_bits(), "to face, {direction:?}");
            assert_eq!(global.value.to_bits(), state.value.to_bits(), "to global, {direction:?}");
        }
    }

    // Goal: equal states are a rarefaction, not a shock, so a flux above their physical flux,
    // which a shock would allow, breaks consistency, F(u, u) = f(u), and makes the flag false.
    // The physical flux itself makes it true.
    #[test]
    fn a_flux_above_that_of_equal_states_trips_the_row_backstop() {
        for value in [-3.0, 0.0, 1.0] {
            let equal = sides(Face { left: value, right: value });
            assert!(godunov_checks(equal, physical(value)), "{value}: the flag must be true");
            assert!(!godunov_checks(equal, physical(value) + 1.0), "{value}: it must be false");
        }
    }

    // Goal: as `a_flux_above_that_of_equal_states_trips_the_row_backstop`, for the per-face
    // check (checked builds), which names the rarefaction.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "at a rarefaction the exact flux must be at most both sides'")]
    fn a_flux_above_that_of_equal_states_is_rejected() {
        super::debug_assert_godunov(sides(Face { left: 1.0, right: 1.0 }), 2.0);
        unreachable!("the check must panic on the flux 2 between two states of 1");
    }

    // Goal: every finite state is admissible, whatever its sign or size, as a primitive and as a
    // conserved state, and a state that is not finite is not: the refusal names u and its value.
    #[test]
    fn every_finite_state_is_admissible() {
        let parameters = BurgersParameters;
        for value in
            [0.0, -0.0, 1.5, -1.5, f64::MIN_POSITIVE, f64::from_bits(1), f64::MAX, f64::MIN]
        {
            let state = Scalar { value };
            assert!(Burgers::is_admissible(state, &parameters), "{value:e} is admissible");
            let refused = Burgers::inadmissible_variable(state, &parameters);
            assert!(refused.is_none(), "{value:e} is not refused: {refused:?}");
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let state = Scalar { value };
            assert!(!Burgers::is_admissible(state, &parameters), "{value} is not admissible");
            let refused = Burgers::inadmissible_variable(state, &parameters)
                .expect("a state that is not finite is refused");
            assert_eq!(refused.name, "u", "the variable that is not finite");
            assert_eq!(refused.value.to_bits(), value.to_bits(), "its value");
        }
    }
}
