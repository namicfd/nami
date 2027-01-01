//! The HLLC flux for the shallow water equations: HLLE with the contact wave put back.
//!
//! The transverse velocity v jumps only at the middle one of the three waves of the shallow water
//! equations, the contact. [`Hlle`] has one state between its two outer waves, which smears that
//! jump even where the water does not move. This solver keeps HLLE's flux of the depth, `F_h`, of
//! the normal momentum and of the bed, bit for bit, and takes v from upwind:
//!
//! ```text
//! F_hv = F_h v_L where F_h ≥ 0, else F_h v_R.
//! ```
//!
//! **Why this restores the contact.** Let the outer waves of HLLE's fan have the speeds `S_L < 0 <
//! S_R`, the bounds on the fan of [`crate::shallow_water`], and let h* be the depth between them.
//! HLLE's flux of the depth satisfies the jump condition across both waves, K = L, R:
//!
//! ```text
//! F_h = h_K u_K + S_K (h* − h_K).
//! ```
//!
//! - Put a contact of speed `S* = F_h/h*` between the outer waves, with the transverse momentum h*
//!   `v_L` on its left and h* `v_R` on its right. The jump condition of hv across the outer wave K
//!   then gives the flux `h_K u_K v_K + S_K (h* v_K − h_K v_K) = F_h v_K` beside it.
//! - Across the contact that flux jumps by `F_h (v_R − v_L)`, which is `S*` times the jump of the
//!   transverse momentum, so the jump condition holds there too.
//! - The contact is inside the fan. The two conditions on `F_h` give `h* (S* − S_L) = h_L (u_L −
//!   S_L)` and `h* (S_R − S*) = h_R (S_R − u_R)`. Both are positive, since the bounds hold the
//!   range `[u − c, u + c]` of both states, and so is their sum, h* `(S_R − S_L)`.
//! - h* is positive, so `S*` has the sign of `F_h`, and the face lies left of the contact where
//!   `F_h` is positive and right of it where `F_h` is negative. No division is needed.
//!
//! Where the whole fan has passed the face, HLLE's flux is that of the upwind state. Its velocity
//! has the sign of `F_h`, so this flux is that of the upwind state too.
//!
//! **At `F_h` = 0** the flux of the transverse momentum is 0, whatever the two v are. So a jump in
//! v alone, in water at rest, stays as it is.
//!
//! **The bed.** As with HLLE, a jump of the bed at the face would get a flux.
//! [`Hydrostatic`](crate::shallow_water::hydrostatic::Hydrostatic) hands its inner solver the same
//! bed on both sides, which has none.
//!
//! **Mirror symmetry.** Under (left, right, u) → (right, left, −u) the fluxes of the depth and the
//! transverse momentum change sign, and that of the normal momentum stays, bit for bit, except that
//! a flux of zero may keep the sign of its zero.
//!
//! **The flag** is HLLE's, and that the flux of the transverse momentum is finite. HLLE's holds its
//! checks on the fan and that its own flux is finite, its transverse part included. That part can
//! be too large for an `f64` where this one is not, such as where only the downwind side's h u v
//! overflows. Then the flag is false too, and the solver returns HLLE's transverse flux, so that
//! the run's message gives the overflow as the cause.

use crate::riemann::{CheckedFlux, Hlle, RiemannSolver};
use crate::shallow_water::{
    ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
    debug_assert_admissible,
};

/// The HLLC flux for the shallow water equations (module doc).
#[derive(Clone, Copy, Debug)]
pub struct Hllc;

impl RiemannSolver<ShallowWater> for Hllc {
    fn flux(
        left: ShallowWaterPrimitive,
        right: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> CheckedFlux<ShallowWaterConserved> {
        debug_assert_admissible(left, *parameters);
        debug_assert_admissible(right, *parameters);
        let face = <Hlle as RiemannSolver<ShallowWater>>::flux(left, right, parameters);
        let mass = face.flux.depth;
        let ([_, transverse_left], [_, transverse_right]) = (left.velocity, right.velocity);
        // Selects between two values, not exits from the face loop (ADR-20261215-1518).
        let upwind = if mass >= 0.0 { transverse_left } else { transverse_right };
        let [normal, smeared] = face.flux.momentum;
        let transverse = if smeared.is_finite() { mass * upwind } else { smeared };
        let flux = ShallowWaterConserved { momentum: [normal, transverse], ..face.flux };
        CheckedFlux { flux, checks_pass: face.checks_pass & transverse.is_finite() }
    }
}

#[cfg(test)]
mod tests {
    use super::Hllc;
    use crate::riemann::{CheckedFlux, Hlle, LocalLaxFriedrichs, RiemannSolver};
    use crate::shallow_water::hydrostatic::Hydrostatic;
    use crate::shallow_water::{
        ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
        pressure,
    };
    use crate::system::{EquationSystem, Finite as _, WaveSpeedBounds};

    /// The gravity of the references, which is not exact in `f64`.
    const GRAVITY: f64 = 9.8;

    /// The two states at a face.
    type Face = [ShallowWaterPrimitive; 2];

    /// Faces as (h, u, v) on the left and on the right, whose fans hold the face and move water:
    /// two dam breaks, one of them into shallow water, a stream into still water, two streams that
    /// meet and two that part. The data round, and v differs.
    const SUBSONIC: [[[f64; 3]; 2]; 5] = [
        [[1.0, 0.0, 0.3], [0.7, 0.0, -1.1]],
        [[0.001, 0.0, -0.7], [1.0, 0.0, 0.2]],
        [[1.0, 3.0, 0.3], [0.5, 0.0, 0.9]],
        [[0.9, 0.8, -0.4], [1.1, -1.3, 0.6]],
        [[1.3, -0.6, 0.7], [0.9, 1.7, 0.1]],
    ];

    /// Faces as (h, u, v) whose whole fan has moved past them, to the right.
    const SUPERSONIC: [[[f64; 3]; 2]; 3] = [
        [[0.3, 2.9, 0.3], [0.7, 3.1, -1.1]],
        [[1.0, 100.0, -0.7], [0.5, 90.0, 0.2]],
        [[0.7, 4.3, 0.9], [0.7, 4.3, 0.9]],
    ];

    /// The states (h, u, v) at a face over a bed of height 0.7.
    fn face(sides: [[f64; 3]; 2]) -> Face {
        sides.map(|[depth, normal, transverse]| ShallowWaterPrimitive {
            depth,
            velocity: [normal, transverse],
            bed: 0.7,
        })
    }

    /// The states (h, u, v, b) at a face.
    fn face_over_bed(sides: [[f64; 4]; 2]) -> Face {
        sides.map(|[depth, normal, transverse, bed]| ShallowWaterPrimitive {
            depth,
            velocity: [normal, transverse],
            bed,
        })
    }

    /// The mirror image of a face: its sides change places, and their normal velocities signs.
    fn mirrored([left, right]: Face) -> Face {
        [right, left].map(|state| {
            let [normal, transverse] = state.velocity;
            ShallowWaterPrimitive { velocity: [-normal, transverse], ..state }
        })
    }

    /// The flux of the solver `R` at a face, with its flag.
    fn checked<R: RiemannSolver<ShallowWater>>(
        [left, right]: Face,
        gravity: f64,
    ) -> CheckedFlux<ShallowWaterConserved> {
        R::flux(left, right, &ShallowWaterParameters::new(gravity))
    }

    /// The flux of the solver `R` at a face, whose flag must be true, in variable order.
    fn flux<R: RiemannSolver<ShallowWater>>(sides: Face) -> [f64; 4] {
        let found = checked::<R>(sides, GRAVITY);
        assert!(found.checks_pass, "{sides:?}: the solver's checks");
        values(found.flux)
    }

    /// The physical flux of a state, in variable order.
    fn physical(state: ShallowWaterPrimitive) -> [f64; 4] {
        values(ShallowWater::flux_physical(state, &ShallowWaterParameters::new(GRAVITY)))
    }

    /// The values of a flux, in variable order.
    fn values(flux: ShallowWaterConserved) -> [f64; 4] {
        let [normal, transverse] = flux.momentum;
        [flux.depth, normal, transverse, flux.bed]
    }

    /// The bits of four values, with a zero of either sign as `+0.0`: −0 + 0 is +0, and every
    /// other value keeps its bits.
    fn bits(four: [f64; 4]) -> [u64; 4] {
        four.map(|value| (value + 0.0).to_bits())
    }

    /// The fluxes at a face of LLF, HLLE and HLLC, and of each inside the hydrostatic
    /// reconstruction, with their names.
    fn of_every_solver(
        sides: Face,
        gravity: f64,
    ) -> [(&'static str, CheckedFlux<ShallowWaterConserved>); 6] {
        [
            ("LLF", checked::<LocalLaxFriedrichs>(sides, gravity)),
            ("HLLE", checked::<Hlle>(sides, gravity)),
            ("HLLC", checked::<Hllc>(sides, gravity)),
            ("hydrostatic LLF", checked::<Hydrostatic<LocalLaxFriedrichs>>(sides, gravity)),
            ("hydrostatic HLLE", checked::<Hydrostatic<Hlle>>(sides, gravity)),
            ("hydrostatic HLLC", checked::<Hydrostatic<Hllc>>(sides, gravity)),
        ]
    }

    // Goal: where the bounds are finite and the physical flux of a side overflows as computed,
    // every solver that runs shallow water returns a flux that is not finite with a false flag, in
    // every build, with no panic, so that the row's assertion can name the cell. Method, as (h, u,
    // v) by the case, each with its mirror image:
    // - h = 1e160, whose h² overflows, on both sides, and beside a depth of 1e150, at g = 1e-160,
    //   so that c is at most 1. ½gh² itself would fit, at 5e159;
    // - h = 1 and u = v = 1.2e154, whose squares are finite, 1.44e308, with a depth of 2 on the
    //   other side, where h u² and h u v overflow;
    // - h = 1e200 and u = 1e120, whose h u overflows, and h² too;
    // - two supersonic streams of h = 1e3 and u = 1e152, where only h u v of the downwind side
    //   overflows, at v = 1.3e154. The upwind flux does not read it, so HLLC returns HLLE's.
    #[test]
    fn a_flux_too_large_for_an_f64_clears_the_flag() {
        let cases = [
            (1.0e-160, [[1.0e160, 0.0, 0.0]; 2]),
            (1.0e-160, [[1.0e150, 0.0, 0.0], [1.0e160, 0.0, 0.0]]),
            (1.0, [[1.0, 1.2e154, 1.2e154], [2.0, 1.2e154, 1.2e154]]),
            (1.0e-200, [[1.0e200, 1.0e120, 0.0]; 2]),
            (1.0, [[1.0e3, 1.0e152, 0.0], [1.0e3, 1.0e152, 1.3e154]]),
        ];
        let faces = cases.into_iter().flat_map(|(gravity, states)| {
            let direct = face(states);
            [(gravity, direct), (gravity, mirrored(direct))]
        });
        for (gravity, sides) in faces {
            let [left, right] = sides;
            let parameters = ShallowWaterParameters::new(gravity);
            let speeds = ShallowWater::signal_speeds(left, right, &parameters);
            assert!(!speeds.is_unbounded(), "{sides:?}: {speeds:?}");
            for (solver, found) in of_every_solver(sides, gravity) {
                assert!(!found.checks_pass, "{solver}, {sides:?}: the flag");
                assert!(!found.flux.is_finite(), "{solver}, {sides:?}: {:?}", found.flux);
            }
        }
    }

    // Goal: F(U, U) = f(U) up to rounding, and at rest bit for bit. Method: states whose fan holds
    // the face, moving either way. HLLE's two weights sum to 1 within ε, each term and their sum
    // round by ε/2 more, and the product with v by ε/2 in both fluxes: 3 ε. The test allows 4 ε.
    #[test]
    fn equal_states_give_the_physical_flux() {
        for normal in [0.7, -0.7, 0.1, -2.9] {
            let [state, same] = face([[1.3, normal, -1.1]; 2]);
            let exact = physical(state);
            for (value, expected) in flux::<Hllc>([state, same]).into_iter().zip(exact) {
                let error = (value - expected).abs();
                assert!(error <= 4.0 * f64::EPSILON * expected.abs(), "u = {normal}: {expected}");
            }
        }
        let [state, same] = face([[1.3, 0.0, -1.1]; 2]);
        assert_eq!(bits(flux::<Hllc>([state, same])), bits(physical(state)), "at rest");
    }

    // Goal: the fluxes of the depth, the normal momentum and the bed are HLLE's, bit for bit, and
    // both flags are true, on fans that hold the face and fans that have passed it, both ways
    // round.
    #[test]
    fn the_depth_and_normal_momentum_flux_is_hlles_bitwise() {
        let faces = SUBSONIC.into_iter().chain(SUPERSONIC).map(face);
        for sides in faces.flat_map(|sides| [sides, mirrored(sides)]) {
            let [depth, normal, _, bed] = flux::<Hllc>(sides).map(f64::to_bits);
            let [hlle_depth, hlle_normal, _, hlle_bed] = flux::<Hlle>(sides).map(f64::to_bits);
            assert_eq!([depth, normal, bed], [hlle_depth, hlle_normal, hlle_bed], "{sides:?}");
        }
    }

    // Goal: across a jump in v alone, in water at rest, nothing moves: the flux is (0, ½gh², 0, 0),
    // bit for bit up to the signs of the zeros, and HLLE's is not. The same holds inside the
    // hydrostatic reconstruction over a submerged step of the bed, with ½gh*², where the level
    // h + b is 1 on both sides and h* is ¾.
    #[test]
    fn a_transverse_jump_at_rest_has_no_flux() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        for depth in [0.3, 1.0, 460.894] {
            for [left, right] in [[0.3, -1.1], [-0.7, 0.2], [0.0, 5.0]] {
                let sides = face([[depth, 0.0, left], [depth, 0.0, right]]);
                let expected = [0.0, pressure(depth, parameters), 0.0, 0.0];
                assert_eq!(bits(flux::<Hllc>(sides)), bits(expected), "{sides:?}");
                let [_, _, smeared, _] = flux::<Hlle>(sides);
                assert!(smeared.abs() > 0.1 * depth, "{sides:?}: HLLE's flux of hv is {smeared}");
            }
        }
        let step = face_over_bed([[1.0, 0.0, 0.3, 0.0], [0.75, 0.0, -1.1, 0.25]]);
        let expected = [0.0, pressure(0.75, parameters), 0.0, 0.0];
        for sides in [step, mirrored(step)] {
            assert_eq!(bits(flux::<Hydrostatic<Hllc>>(sides)), bits(expected), "{sides:?}");
        }
    }

    // Goal: where the whole fan has passed the face, the flux is the physical flux of the side that
    // the water comes from, bit for bit, in both directions. The test asserts that the fan has
    // passed.
    #[test]
    fn a_supersonic_face_takes_the_upwind_flux() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        for sides in SUPERSONIC.map(face) {
            let [left, right] = sides;
            let speeds = ShallowWater::signal_speeds(left, right, &parameters);
            assert!(speeds.lower > 0.0, "{sides:?}: the fan moves right: {speeds:?}");
            assert_eq!(bits(flux::<Hllc>(sides)), bits(physical(left)), "{sides:?}: the left side");
            let image = mirrored(sides);
            let [_, upwind] = image;
            assert_eq!(bits(flux::<Hllc>(image)), bits(physical(upwind)), "{image:?}: the right");
        }
    }

    // Goal: reflecting the problem changes the signs of the fluxes of the depth and the transverse
    // momentum and keeps that of the normal momentum, bit for bit, also inside the hydrostatic
    // reconstruction over steps of the bed. Two equal streams that meet have no flux of the depth,
    // where the solver takes the left side's v: there the flux of hv is 0 both ways round.
    #[test]
    fn the_flux_is_mirror_symmetric_bitwise() {
        let assert_symmetric = |direct: [f64; 4], image: [f64; 4], sides: Face| {
            let [depth, normal, transverse, bed] = image;
            assert_eq!(bits(direct), bits([-depth, normal, -transverse, -bed]), "{sides:?}");
        };
        let meeting = [[0.9, 1.3, 0.3], [0.9, -1.3, -1.1]];
        for sides in SUBSONIC.into_iter().chain(SUPERSONIC).chain([meeting]).map(face) {
            assert_symmetric(flux::<Hllc>(sides), flux::<Hllc>(mirrored(sides)), sides);
        }
        let [depth, _, transverse, _] = flux::<Hllc>(face(meeting));
        assert_eq!([depth, transverse].map(f64::abs).map(f64::to_bits), [0; 2], "a meeting");
        let steps = [
            [[0.9, 0.3, -1.1, 0.1], [0.7, -0.2, 0.6, 0.4]],
            [[0.3, -2.1, 0.7, 0.6], [1.3, -1.7, 0.2, -0.3]],
        ];
        for sides in steps.map(face_over_bed) {
            let image = flux::<Hydrostatic<Hllc>>(mirrored(sides));
            assert_symmetric(flux::<Hydrostatic<Hllc>>(sides), image, sides);
        }
    }

    // Goal: the flux of the transverse momentum is that of the three-wave fan of the module doc,
    // where HLLE's is another one. Method: from the bounds S_L and S_R alone, without HLLE, the
    // integral of the depth over the fan gives h* = (h_R (S_R − u_R) + h_L (u_L − S_L))/(S_R −
    // S_L), the jump condition of the depth across the left wave S* = S_L + h_L (u_L − S_L)/h*,
    // and that of hv across the wave K on the face's side of S* the flux h_K u_K v_K + S_K (h*
    // − h_K) v_K. S* must be inside the fan. Each value takes a few roundings, of terms
    // about as large as the scale, so the test allows 16 ε of it.
    #[test]
    fn the_transverse_flux_is_that_beside_the_restored_contact() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        let faces = SUBSONIC.map(face);
        for sides in faces.into_iter().chain(faces.map(mirrored)) {
            let [left, right] = sides;
            let speeds = ShallowWater::signal_speeds(left, right, &parameters);
            assert!(speeds.lower < 0.0, "{sides:?}: the fan holds the face: {speeds:?}");
            assert!(speeds.upper > 0.0, "{sides:?}: the fan holds the face: {speeds:?}");
            let ([normal_left, _], [normal_right, _]) = (left.velocity, right.velocity);
            let swept_left = left.depth * (normal_left - speeds.lower);
            let swept_right = right.depth * (speeds.upper - normal_right);
            let star_depth = (swept_left + swept_right) / (speeds.upper - speeds.lower);
            let contact = speeds.lower + swept_left / star_depth;
            assert!(contact > speeds.lower, "{sides:?}: S* = {contact} in {speeds:?}");
            assert!(contact < speeds.upper, "{sides:?}: S* = {contact} in {speeds:?}");
            let (beside, speed) =
                if contact > 0.0 { (left, speeds.lower) } else { (right, speeds.upper) };
            let [normal, transverse] = beside.velocity;
            let mass = beside.depth * normal + speed * (star_depth - beside.depth);
            let [_, _, found, _] = flux::<Hllc>(sides);
            let scale = (speeds.upper - speeds.lower) * (star_depth + beside.depth);
            let tolerance = 16.0 * f64::EPSILON * scale * transverse.abs();
            let error = (found - mass * transverse).abs();
            assert!(error <= tolerance, "{sides:?}: {found} is off by {error:e}");
            let [_, _, smeared, _] = flux::<Hlle>(sides);
            assert!((smeared - found).abs() > 1.0e-3 * found.abs(), "{sides:?}: HLLE {smeared}");
        }
    }

    // Goal: inside the hydrostatic reconstruction, the flux is this solver's between the states
    // (h*_K, u_K, v_K, b*), bit for bit, with h* and b* by hand, for a step up and a step down, and
    // a step that reaches the surface clears the flag.
    #[test]
    fn the_hydrostatic_reconstruction_takes_it_as_its_inner_solver() {
        let cases = [
            (
                [[1.0, 0.5, 0.25, 0.0], [0.75, -0.5, 2.0, 0.5]],
                [[0.5, 0.5, 0.25, 0.5], [0.75, -0.5, 2.0, 0.5]],
            ),
            (
                [[0.625, 1.5, -1.0, 0.375], [2.0, 0.25, 0.5, -0.25]],
                [[0.625, 1.5, -1.0, 0.375], [1.375, 0.25, 0.5, 0.375]],
            ),
        ];
        for (step, raised) in cases {
            let found = flux::<Hydrostatic<Hllc>>(face_over_bed(step));
            let inner = flux::<Hllc>(face_over_bed(raised));
            assert_eq!(found.map(f64::to_bits), inner.map(f64::to_bits), "{step:?}");
        }
        let surfacing = face_over_bed([[0.5, 0.25, 1.0, 0.0], [0.5, 0.5, -1.0, 0.5]]);
        assert!(!checked::<Hydrostatic<Hllc>>(surfacing, GRAVITY).checks_pass, "h* = 0");
    }

    // Goal: a flux of the transverse momentum that is too large for an `f64` clears the flag in
    // every build, with no panic, although HLLE's flux is finite and its flag true. Method: water
    // at rest at the depths 1e105 and 1e104 with the same hv, 2e257, on both sides, so that
    // HLLE's flux of hv is 0 up to rounding. At g = 1 the depth's flux is about 1e157, and v is
    // 2e152 on the deep side, which it comes from.
    #[test]
    fn a_transverse_flux_too_large_for_an_f64_clears_the_flag() {
        let deep_left = face([[1.0e105, 0.0, 2.0e152], [1.0e104, 0.0, 2.0e153]]);
        for sides in [deep_left, mirrored(deep_left)] {
            let hlle = checked::<Hlle>(sides, 1.0);
            assert!(hlle.checks_pass, "{sides:?}: HLLE's flag");
            let found = checked::<Hllc>(sides, 1.0);
            let [_, transverse] = found.flux.momentum;
            assert!(transverse.is_infinite(), "{sides:?}: the flux of hv is {transverse:e}");
            assert!(!found.checks_pass, "{sides:?}: the flag");
        }
    }

    // Goal: where the system has no finite bounds on the fan, the solver passes on HLLE's false
    // flag, in every build and without a panic. Method: two streams that collide too fast.
    #[test]
    fn a_fan_with_no_finite_bounds_clears_the_flag() {
        let sides = face([[1.0e-10, 1.3e154, 0.3], [1.0e-10, -1.3e154, -1.1]]);
        let [left, right] = sides;
        let speeds = ShallowWater::signal_speeds(left, right, &ShallowWaterParameters::new(1.0));
        assert!(speeds.is_unbounded(), "{sides:?}: {speeds:?}");
        assert!(!checked::<Hllc>(sides, 1.0).checks_pass, "{sides:?}: the flag");
    }
}
