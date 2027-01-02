//! Hydrostatic reconstruction for the shallow water equations, and the source of the bed that
//! balances it at rest.
//!
//! The scheme is that of Audusse, Bouchut, Bristeau, Klein and Perthame, *A fast and stable
//! well-balanced scheme with hydrostatic reconstruction for shallow water flows*, SIAM J. Sci.
//! Comput. 25, 2004.
//!
//! At a face with the states L and R, the bed is raised to the higher of its two sides, and each
//! side keeps the level of its surface:
//!
//! ```text
//! b* = max(b_L, b_R),    h*_K = h_K − (b* − b_K)    for K = L, R.
//! ```
//!
//! **The flux** of [`Hydrostatic`] is that of an inner solver, LLF, HLLE or HLLC, between the
//! states `(h*_L, u_L, v_L, b*)` and `(h*_R, u_R, v_R, b*)`. A face has one flux, which its two
//! cells share. The bed is the same on both sides, so it has no flux.
//!
//! **The source** of [`BedSource`] enters the momentum along the normal only. With `lo` and `hi`
//! the cell's own states at its low and high face, and h* those of its own side of the two faces:
//!
//! ```text
//! S = (½g h*²_hi − ½g h*²_lo) − ½g (h_hi + h_lo) ((h_hi + b_hi) − (h_lo + b_lo)).
//! ```
//!
//! It is the sum of that paper's interface terms (its equation 2.14) and its centred term of second
//! order, written with the level h + b of the surface. Over a flat bed h* = h, and S is 0 up to
//! rounding.
//!
//! **At rest** the level is the same everywhere, so the second term is 0. The two states at a face
//! are then equal, the flux is the pressure ½gh*², and S is the difference of the pressures at the
//! two faces: the flux difference. It is so bit for bit where the sums and differences of h and b
//! are exact in `f64`, since both take h* from one function, `reconstructed`, and the pressure from
//! another, `pressure` of [`crate::shallow_water`]. Elsewhere rounding can move the water.
//! `½g (h*²_hi − h*²_lo)` would round differently from the fluxes.
//!
//! **No depth is raised.** Where the bed's step reaches the surface of the water on its lower side,
//! that side has h* ≤ 0. The paper takes max(0, h*) there. That is a silent clamp, so here the
//! solver and the source clear their flags instead, in every build and without a panic, and the
//! run stops at the assertion of the row.
//!
//! **Time step.** h* ≤ h, so the reconstruction raises the |u| + c of neither side.
//!
//! **Mirror symmetry.** Under (left, right, u) → (right, left, −u) the flux has the symmetry of the
//! inner solver's, and the source changes sign, bit for bit but for the sign of a zero.

use core::marker::PhantomData;

use crate::math;
use crate::riemann::{CheckedFlux, RiemannSolver};
use crate::shallow_water::{
    ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
    debug_assert_admissible, pressure,
};
use crate::source::{CellFaces, CheckedSource, FaceSides, SourceTerm};
use crate::system::{Finite as _, Zero as _};

/// The state that the inner solver gets on both sides of a face where an h* is not positive: water
/// at rest of depth 1, whose gh is g, so that it is admissible for every gravity. Its flux is not
/// used.
const STILL: ShallowWaterPrimitive =
    ShallowWaterPrimitive { depth: 1.0, velocity: [0.0; 2], bed: 0.0 };

/// The states `(h*_K, u_K, v_K, b*)` on the two sides of a face (module doc).
///
/// A depth h* of 0 or less is returned as it is: the caller checks it.
fn reconstructed(sides: FaceSides<ShallowWaterPrimitive>) -> FaceSides<ShallowWaterPrimitive> {
    let FaceSides { left, right } = sides;
    let bed = math::max(left.bed, right.bed);
    let raised = |state: ShallowWaterPrimitive| ShallowWaterPrimitive {
        depth: state.depth - (bed - state.bed),
        bed,
        ..state
    };
    let raised_sides = FaceSides { left: raised(left), right: raised(right) };
    debug_assert!(raised_sides.left.depth <= left.depth, "h* is at most h on the left");
    debug_assert!(raised_sides.right.depth <= right.depth, "h* is at most h on the right");
    raised_sides
}

/// The flux of the solver `R` between the hydrostatically reconstructed states of a face (module
/// doc). `R` is LLF, HLLE or HLLC.
///
/// Its flag is that of `R` and `h*_L > 0` and `h*_R > 0`. Where one of the two depths is not
/// positive, `R` never sees the states of the face, and the flux is 0.
#[derive(Clone, Copy, Debug)]
pub struct Hydrostatic<R> {
    /// The inner solver, which has no value: its flux is a function of its type.
    inner: PhantomData<R>,
}

impl<R: RiemannSolver<ShallowWater>> RiemannSolver<ShallowWater> for Hydrostatic<R> {
    fn flux(
        left: ShallowWaterPrimitive,
        right: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> CheckedFlux<ShallowWaterConserved> {
        debug_assert_admissible(left, *parameters);
        debug_assert_admissible(right, *parameters);
        let raised = reconstructed(FaceSides { left, right });
        let submerged_left = raised.left.depth > 0.0;
        let submerged_right = raised.right.depth > 0.0;
        let submerged = submerged_left & submerged_right;
        // Selects between two values, not exits from the face loop (ADR-20261215-1518).
        let still = FaceSides { left: STILL, right: STILL };
        let seen = if submerged { raised } else { still };
        let face = R::flux(seen.left, seen.right, parameters);
        debug_assert!(face.flux.bed.abs() <= 0.0, "both sides have the bed b*: it has no flux");
        let flux = if submerged { face.flux } else { ShallowWaterConserved::ZERO };
        CheckedFlux { flux, checks_pass: face.checks_pass & submerged }
    }
}

/// The force of the bed on the water in a cell, which balances the fluxes of [`Hydrostatic`] at
/// rest (module doc).
///
/// Its flag is `h*_lo > 0` and `h*_hi > 0`, the depths of the cell's own side of its two faces, and
/// that the source is finite. Where one of the depths is not positive, the source is 0. The depths
/// of the neighbours' sides are not in the source, and the flag of [`Hydrostatic`] has them.
///
/// The centred term can be too large for an `f64` where the fluxes at both faces are finite. The
/// source is then returned as it is, with a false flag and no panic, so that the assertion of the
/// row can name the cell.
#[derive(Clone, Copy, Debug)]
pub struct BedSource;

impl SourceTerm<ShallowWater> for BedSource {
    const PRESENT: bool = true;

    fn source(
        faces: CellFaces<ShallowWaterPrimitive>,
        parameters: &ShallowWaterParameters,
    ) -> CheckedSource<ShallowWaterConserved> {
        // The cell is on the right of its low face and on the left of its high face.
        let (low, high) = (faces.low.right, faces.high.left);
        debug_assert_admissible(low, *parameters);
        debug_assert_admissible(high, *parameters);
        let depth_low = reconstructed(faces.low).right.depth;
        let depth_high = reconstructed(faces.high).left.depth;
        debug_assert!(depth_low <= low.depth, "h*_lo is of the cell's own side of its low face");
        debug_assert!(depth_high <= high.depth, "h*_hi is of the cell's own side of its high face");
        let submerged_low = depth_low > 0.0;
        let submerged_high = depth_high > 0.0;
        let submerged = submerged_low & submerged_high;
        let interface = pressure(depth_high, *parameters) - pressure(depth_low, *parameters);
        let level_change = (high.depth + high.bed) - (low.depth + low.bed);
        let centred = 0.5 * parameters.gravity * (high.depth + low.depth) * level_change;
        let normal = if submerged { interface - centred } else { 0.0 };
        let source =
            ShallowWaterConserved { momentum: [normal, 0.0], ..ShallowWaterConserved::ZERO };
        CheckedSource { source, checks_pass: submerged & source.is_finite() }
    }
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;

    use super::{BedSource, Hydrostatic, reconstructed};
    use crate::riemann::{CheckedFlux, Hlle, LocalLaxFriedrichs, RiemannSolver};
    use crate::shallow_water::{
        ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive,
    };
    use crate::source::{CellFaces, CheckedSource, FaceSides, SourceTerm};

    /// The gravity of the references, which is not exact in `f64`.
    const GRAVITY: f64 = 9.8;

    /// Faces as (h, u, v, b) on the left and on the right, with a step in the bed, submerged, up
    /// or down along the normal. The last two have data that round.
    const STEPS: [[[f64; 4]; 2]; 5] = [
        [[1.0, 0.5, 0.25, 0.0], [0.75, -0.5, 2.0, 0.5]],
        [[0.625, 1.5, -1.0, 0.375], [2.0, 0.25, 0.5, -0.25]],
        [[1.0, 6.0, 0.5, 0.25], [1.0, 5.0, -0.5, 0.0]],
        [[0.9, 0.3, -1.1, 0.1], [0.7, -0.2, 0.6, 0.4]],
        [[0.3, -2.1, 0.7, 0.6], [1.3, -1.7, 0.2, -0.3]],
    ];

    /// The state (h, u, v, b).
    fn state([depth, normal, transverse, bed]: [f64; 4]) -> ShallowWaterPrimitive {
        ShallowWaterPrimitive { depth, velocity: [normal, transverse], bed }
    }

    /// The two states (h, u, v, b) at a face.
    fn face([left, right]: [[f64; 4]; 2]) -> FaceSides<ShallowWaterPrimitive> {
        FaceSides { left: state(left), right: state(right) }
    }

    /// The mirror image of a face: its sides change places, and their normal velocities signs.
    fn mirrored(sides: FaceSides<ShallowWaterPrimitive>) -> FaceSides<ShallowWaterPrimitive> {
        let image = |state: ShallowWaterPrimitive| {
            let [normal, transverse] = state.velocity;
            ShallowWaterPrimitive { velocity: [-normal, transverse], ..state }
        };
        FaceSides { left: image(sides.right), right: image(sides.left) }
    }

    /// The flux of the solver `R` at a face.
    fn flux<R: RiemannSolver<ShallowWater>>(
        sides: FaceSides<ShallowWaterPrimitive>,
        gravity: f64,
    ) -> CheckedFlux<ShallowWaterConserved> {
        R::flux(sides.left, sides.right, &ShallowWaterParameters::new(gravity))
    }

    /// The fluxes of hydrostatic LLF and hydrostatic HLLE at a face.
    fn hydrostatic(
        sides: FaceSides<ShallowWaterPrimitive>,
        gravity: f64,
    ) -> [CheckedFlux<ShallowWaterConserved>; 2] {
        [
            flux::<Hydrostatic<LocalLaxFriedrichs>>(sides, gravity),
            flux::<Hydrostatic<Hlle>>(sides, gravity),
        ]
    }

    /// The fluxes of LLF and HLLE themselves at a face.
    fn inner(
        sides: FaceSides<ShallowWaterPrimitive>,
        gravity: f64,
    ) -> [CheckedFlux<ShallowWaterConserved>; 2] {
        [flux::<LocalLaxFriedrichs>(sides, gravity), flux::<Hlle>(sides, gravity)]
    }

    /// Whether the hydrostatic solvers' checks hold at the face `sides`. Asserts that both flags
    /// are those of the inner solvers between the states `raised`, and the fluxes too, bit for
    /// bit.
    ///
    /// The fluxes are compared only where the flag is true: elsewhere they have no meaning.
    fn checks_and_flux_are_the_inner_solvers(
        [sides, raised]: [FaceSides<ShallowWaterPrimitive>; 2],
    ) -> bool {
        let mut checks_pass = true;
        for (found, expected) in hydrostatic(sides, GRAVITY).into_iter().zip(inner(raised, GRAVITY))
        {
            assert_eq!(found.checks_pass, expected.checks_pass, "{sides:?}: the flag");
            if found.checks_pass {
                assert_eq!(bits(found.flux), bits(expected.flux), "{sides:?}: the flux");
            }
            checks_pass &= found.checks_pass;
        }
        checks_pass
    }

    /// The source of the bed in a cell.
    fn source(
        faces: CellFaces<ShallowWaterPrimitive>,
        gravity: f64,
    ) -> CheckedSource<ShallowWaterConserved> {
        BedSource::source(faces, &ShallowWaterParameters::new(gravity))
    }

    /// The bits of a flux or a source, in variable order.
    fn bits(conserved: ShallowWaterConserved) -> [u64; 4] {
        let [normal, transverse] = conserved.momentum;
        [conserved.depth, normal, transverse, conserved.bed].map(f64::to_bits)
    }

    // Goal: on a flat bed the reconstruction changes nothing: the flux and the flag are the inner
    // solver's, bit for bit, at a bed of any height. Method: data that round, in both orders, and
    // two streams that collide too fast for finite bounds on the fan, whose false flag the solver
    // passes on.
    #[test]
    fn on_a_flat_bed_the_flux_is_the_inner_solvers_bitwise() {
        let cases = [
            ([[1.0, 0.0, 0.5], [0.7, 0.0, -0.25]], true),
            ([[0.001, 0.0, 0.0], [1.0, 0.0, 0.0]], true),
            ([[1.0, 3.0, 0.3], [0.5, 0.1, -1.1]], true),
            ([[1.1, -5.0, 0.3], [0.9, 5.0, 0.3]], true),
            ([[1.0e-10, 1.3e154, 0.0], [1.0e-10, -1.3e154, 0.0]], false),
        ];
        for (states, checks_pass) in cases {
            let over_beds = [0.0, 0.7, -3.3].map(|bed| {
                face(states.map(|[depth, normal, transverse]| [depth, normal, transverse, bed]))
            });
            for sides in over_beds.into_iter().chain(over_beds.map(mirrored)) {
                let found = checks_and_flux_are_the_inner_solvers([sides, sides]);
                assert_eq!(found, checks_pass, "{sides:?}: the checks");
            }
        }
    }

    // Goal: over a step, the flux is the inner solver's between (h*_K, u_K, v_K, b*), bit for bit,
    // with h* and b* by hand, for a step up and a step down.
    #[test]
    fn over_a_step_the_flux_is_the_inner_solvers_between_the_reconstructed_states() {
        // The states at the face, and those that the inner solver sees.
        let cases = [
            (
                [[1.0, 0.5, 0.25, 0.0], [0.75, -0.5, 2.0, 0.5]],
                [[0.5, 0.5, 0.25, 0.5], [0.75, -0.5, 2.0, 0.5]],
            ),
            (
                [[0.625, 1.5, -1.0, 0.375], [2.0, 0.25, 0.5, -0.25]],
                [[0.625, 1.5, -1.0, 0.375], [1.375, 0.25, 0.5, 0.375]],
            ),
            (
                [[1.0, 6.0, 0.5, 0.25], [1.0, 5.0, -0.5, 0.0]],
                [[1.0, 6.0, 0.5, 0.25], [0.75, 5.0, -0.5, 0.25]],
            ),
        ];
        for (step, raised) in cases {
            let found = checks_and_flux_are_the_inner_solvers([face(step), face(raised)]);
            assert!(found, "{step:?}: the checks");
        }
    }

    // Goal: at rest over submerged steps, the difference of the fluxes at a cell's two faces is the
    // source of the cell, bit for bit, so that a lake stays at rest, although g = 9.8 is not exact.
    // Method: dyadic depths and beds with the level h + b = 1, given by the beds on the two sides
    // of the low face and of the high one, for two cells of one state and for one whose two face
    // states differ, as a linear reconstruction gives. The pressures at the faces must be rounded
    // before they are subtracted: the test asserts that ½g (h*²_hi − h*²_lo) is another number.
    #[test]
    fn at_rest_the_source_equals_the_flux_difference_bitwise() {
        // The beds on both sides of the low and the high face, and h* there by hand.
        let cells = [
            ([[0.25, 0.0], [0.0, 0.3125]], [0.75, 0.6875]),
            ([[0.3125, 0.0], [0.0, 0.25]], [0.6875, 0.75]),
            ([[0.25, 0.125], [0.3125, 0.0]], [0.75, 0.6875]),
        ];
        for (beds, [depth_low, depth_high]) in cells {
            let at_rest = |bed: f64| [1.0 - bed, 0.0, 0.0, bed];
            let [low, high] = beds.map(|sides| face(sides.map(at_rest)));
            let raised = [reconstructed(low).right.depth, reconstructed(high).left.depth];
            assert_eq!(raised.map(f64::to_bits), [depth_low, depth_high].map(f64::to_bits), "h*");
            let found = source(CellFaces { low, high }, GRAVITY);
            assert!(found.checks_pass, "{beds:?}: the source's checks");
            let fluxes = hydrostatic(low, GRAVITY).into_iter().zip(hydrostatic(high, GRAVITY));
            for (flux_low, flux_high) in fluxes {
                assert!(flux_low.checks_pass, "{beds:?}: the checks at the low face");
                assert!(flux_high.checks_pass, "{beds:?}: the checks at the high face");
                let difference = flux_high.flux - flux_low.flux;
                assert_eq!(bits(difference), bits(found.source), "{beds:?}");
            }
            let squares = depth_high * depth_high - depth_low * depth_low;
            let factored = 0.5 * GRAVITY * squares;
            let [normal, _] = found.source.momentum;
            assert_ne!(factored.to_bits(), normal.to_bits(), "{beds:?}: the order of rounding");
        }
    }

    // Goal: the source has the centred term with its sign, which is 0 at rest and which mirror
    // symmetry does not see, and it scales with g. The velocities do not enter. Method: by hand,
    // with g = 2, so that S = h*_hi² − h*_lo² − (h_hi + h_lo) (the change of h + b), and with g =
    // 8, which gives four times that. Every operation is exact.
    // - The neighbours' beds are higher: h_lo = 3 over b = ½ beside a bed of 1 gives h*_lo = 5/2,
    //   and h_hi = 2 over b = ¼ beside a bed of ¾ gives h*_hi = 3/2. The level goes from 7/2 to
    //   9/4. S = 9/4 − 25/4 + 5 · 5/4 = 9/4.
    // - The neighbours' beds are lower, so h* = h: h_lo = 1 over b = 0, and h_hi = 2 over b = ½.
    //   The level goes from 1 to 5/2. S = 4 − 1 − 3 · 3/2 = −3/2, which is −½g (h_hi + h_lo) (b_hi
    //   − b_lo).
    // - A flat bed, on which the depth goes from 1 to 2: S = 4 − 1 − 3 · 1 = 0.
    #[test]
    fn the_source_matches_hand_computed_values_where_the_level_differs() {
        let cells = [
            (
                [[2.0, 1.0, 5.0, 1.0], [3.0, -1.0, 4.0, 0.5]],
                [[2.0, 0.5, -3.0, 0.25], [4.0, 2.0, 1.0, 0.75]],
                2.25,
            ),
            (
                [[2.0, 1.0, 5.0, -1.0], [1.0, -1.0, 4.0, 0.0]],
                [[2.0, 0.5, -3.0, 0.5], [4.0, 2.0, 1.0, 0.0]],
                -1.5,
            ),
            (
                [[3.0, 1.0, 5.0, 0.5], [1.0, -1.0, 4.0, 0.5]],
                [[2.0, 0.5, -3.0, 0.5], [4.0, 2.0, 1.0, 0.5]],
                0.0,
            ),
        ];
        for (low, high, expected) in cells {
            let faces = CellFaces { low: face(low), high: face(high) };
            for (gravity, scale) in [(2.0, 1.0), (8.0, 4.0)] {
                let found = source(faces, gravity);
                assert!(found.checks_pass, "g = {gravity}, {faces:?}: the checks");
                let by_hand = [0.0, scale * expected, 0.0, 0.0].map(f64::to_bits);
                assert_eq!(bits(found.source), by_hand, "g = {gravity}, {faces:?}");
            }
        }
    }

    // Goal: the bed has no flux and no source, whatever its step and the velocities, so that it is
    // constant in time. A zero may have either sign.
    #[test]
    fn the_bed_has_no_flux() {
        let steps = STEPS.map(face);
        for sides in steps.into_iter().chain(steps.map(mirrored)) {
            for found in hydrostatic(sides, GRAVITY) {
                assert!(found.checks_pass, "{sides:?}: the checks");
                let bed = found.flux.bed.abs();
                assert_eq!(bed.to_bits(), 0.0_f64.to_bits(), "{sides:?}: the bed's flux");
                let [normal, _] = found.flux.momentum;
                assert!(normal > 0.0, "{sides:?}: the water has a flux: {normal}");
            }
            let bed = source(CellFaces { low: sides, high: sides }, GRAVITY).source.bed;
            assert_eq!(bed.to_bits(), 0.0_f64.to_bits(), "{sides:?}: the bed's source");
        }
    }

    // Goal: reflecting the problem changes the signs of the fluxes of the mass and the transverse
    // momentum, keeps the flux of the normal momentum, and changes the sign of the source, bit for
    // bit. Method: steps up and down, some with data that round, and cells between every two of
    // them, whose faces change places in the mirror image. No flux and no source compared is 0.
    #[test]
    fn the_flux_and_the_source_are_mirror_symmetric_bitwise() {
        for step in STEPS {
            let sides = face(step);
            let images = hydrostatic(mirrored(sides), GRAVITY);
            for (direct, image) in hydrostatic(sides, GRAVITY).into_iter().zip(images) {
                assert!(direct.checks_pass, "{step:?}: the checks");
                assert!(image.checks_pass, "{step:?}: the checks of the mirror image");
                let ([normal, transverse], [image_normal, image_transverse]) =
                    (direct.flux.momentum, image.flux.momentum);
                let found = [direct.flux.depth, normal, transverse].map(f64::to_bits);
                let expected = [-image.flux.depth, image_normal, -image_transverse];
                assert_eq!(found, expected.map(f64::to_bits), "{step:?}");
            }
        }
        for low in STEPS.map(face) {
            for high in STEPS.map(face) {
                let direct = source(CellFaces { low, high }, GRAVITY);
                let image = source(CellFaces { low: mirrored(high), high: mirrored(low) }, GRAVITY);
                assert!(direct.checks_pass, "{low:?}, {high:?}: the checks");
                assert!(image.checks_pass, "{low:?}, {high:?}: the checks of the mirror image");
                let ([normal, _], [image_normal, _]) =
                    (direct.source.momentum, image.source.momentum);
                assert!(normal.abs() > 0.0, "{low:?}, {high:?}: a source");
                assert_eq!(normal.to_bits(), (-image_normal).to_bits(), "{low:?}, {high:?}");
            }
        }
    }

    // Goal: where the bed's step reaches the surface of the water on its lower side, or rises above
    // it, on either side of a face, the flux and the source are 0 with a false flag, in every build
    // and without a panic. The source looks at the cell's own side only. Method: water of depth ½
    // over a bed of 0 beside a step of ½, where h* = 0, and beside higher ones, and beds so far
    // apart that h* overflows to −∞. A step just below the surface passes.
    #[test]
    fn a_bed_step_that_reaches_the_surface_clears_the_flag() {
        let zero = [0.0_f64; 4].map(f64::to_bits);
        let level = face([[0.5, 0.25, 1.0, 0.0], [0.5, 0.5, -1.0, 0.0]]);
        let step = |bed: f64| face([[0.5, 0.25, 1.0, 0.0], [0.5, 0.5, -1.0, bed]]);
        let deep = [[0.5, 0.25, 1.0, -f64::MAX], [0.5, 0.5, -1.0, f64::MAX]];
        let rising = [step(0.5), step(0.5_f64.next_up()), step(0.75), step(1.0e10), face(deep)];
        for sides in rising.into_iter().chain(rising.map(mirrored)) {
            for found in hydrostatic(sides, GRAVITY) {
                assert!(!found.checks_pass, "{sides:?}: the solver's flag");
                assert_eq!(bits(found.flux), zero, "{sides:?}: the flux");
            }
        }
        for high in rising {
            let low = mirrored(high);
            assert!(reconstructed(high).left.depth <= 0.0, "{high:?}: h* on the left");
            assert!(reconstructed(low).right.depth <= 0.0, "{low:?}: h* on the right");
            for faces in [CellFaces { low: level, high }, CellFaces { low, high: level }] {
                let found = source(faces, GRAVITY);
                assert!(!found.checks_pass, "{faces:?}: the source's flag");
                assert_eq!(bits(found.source), zero, "{faces:?}: the source");
            }
        }
        let (above, below) = (step(0.75), step(0.5_f64.next_down()));
        for sides in [below, mirrored(below)] {
            for found in hydrostatic(sides, GRAVITY) {
                assert!(found.checks_pass, "{sides:?}: a submerged step");
            }
        }
        let own_side_is_higher = CellFaces { low: above, high: mirrored(above) };
        assert!(source(own_side_is_higher, GRAVITY).checks_pass, "the neighbours' h* only");
    }

    // Goal: a source too large for an `f64` is returned with a false flag, in every build and
    // without a panic, where the fluxes at both faces of the cell are finite with flags that hold.
    // Method: water of depth 1 whose bed changes by `rise` within the cell and is level across each
    // face, so that the pressures are ½g and S = −g · rise. With g = 9.8 that is beyond the largest
    // `f64`, 1.80e308, for a change of 1e308, and within it for one of 1e307.
    #[test]
    fn a_source_too_large_for_an_f64_clears_the_flag() {
        let level = |bed: f64| face([[1.0, 0.0, 0.0, bed]; 2]);
        for (rise, fits) in [(1.0e308, false), (-1.0e308, false), (1.0e307, true), (-1.0e307, true)]
        {
            let (low, high) = (level(0.0), level(rise));
            for found in [low, high].into_iter().flat_map(|sides| hydrostatic(sides, GRAVITY)) {
                assert!(found.checks_pass, "{rise}: the solver's flag");
            }
            let found = source(CellFaces { low, high }, GRAVITY);
            assert_eq!(found.checks_pass, fits, "{rise}: the source's flag");
            let [normal, transverse] = found.source.momentum;
            assert_eq!(normal.is_finite(), fits, "{rise}: {normal}");
            assert!(normal * rise.signum() < 0.0, "{rise}: the bed pushes downhill: {normal}");
            assert_eq!(transverse.to_bits(), 0.0_f64.to_bits(), "{rise}: along the face");
        }
    }

    // Goal: the solver, and the source in the cell's own two states, stop a checked build at a
    // state that is not admissible, and not at an admissible one. Method: a transverse velocity of
    // 1e200, whose square is not finite, on one side at a time, where nothing else stops. The
    // source does not read that velocity. At the solver's face the bed's step is above the surface
    // of the water on the left, so the inner solver does not see the state, and admissible states
    // give a false flag without a panic.
    // The check is a per-cell `debug_assert!` (ADR-0004), so a build without debug assertions goes
    // on.
    #[test]
    fn a_state_that_is_not_admissible_stops_a_checked_build() {
        let checked = cfg!(debug_assertions);
        let fast = 1.0e200;
        let solver_stops = |left, right| {
            let sides = face([[0.5, 0.25, left, 0.0], [0.5, 0.5, right, 0.75]]);
            [
                catch_unwind(|| flux::<Hydrostatic<LocalLaxFriedrichs>>(sides, GRAVITY)).is_err(),
                catch_unwind(|| flux::<Hydrostatic<Hlle>>(sides, GRAVITY)).is_err(),
            ]
        };
        assert_eq!(solver_stops(1.0, 1.0), [false; 2], "admissible states at a face");
        assert_eq!(solver_stops(fast, 1.0), [checked; 2], "the state on the left");
        assert_eq!(solver_stops(1.0, fast), [checked; 2], "the state on the right");

        let source_stops = |low, high| {
            let neighbour = [1.0, 0.0, 0.0, 0.0];
            let faces = CellFaces {
                low: face([neighbour, [1.0, 0.0, low, 0.0]]),
                high: face([[1.0, 0.0, high, 0.0], neighbour]),
            };
            catch_unwind(|| source(faces, GRAVITY)).is_err()
        };
        assert!(!source_stops(1.0, 1.0), "admissible states in the cell");
        assert_eq!(source_stops(fast, 1.0), checked, "the cell's state at its low face");
        assert_eq!(source_stops(1.0, fast), checked, "the cell's state at its high face");
    }
}
