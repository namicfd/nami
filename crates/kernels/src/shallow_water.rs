//! The shallow water equations over a bed of variable height (ADR-0037).
//!
//! The system is ∂U/∂t + ∂F(U)/∂x = S along a face normal, with U = (h, hu, hv, b) and
//! F = (hu, hu² + ½gh², huv, 0). h is the depth of the water, u the normal and v the transverse
//! velocity, and b the height of the bed (Toro, Müller and Siviglia, *Bounds for wave speeds in the
//! Riemann problem*, 2020, arXiv:2005.04898, § 5, for the equations over a flat bed). The primitive
//! state is (h, u, v, b), and the gravity g is the one parameter.
//!
//! **The bed is a variable of the state** whose physical flux is zero, so that it is constant in
//! time. The force of the bed on the water, S = (0, −g h ∂b/∂x, 0, 0), is no part of the flux.
//! [`hydrostatic`] has it, as a source term that balances the fluxes of water at rest. Without that
//! module's solver and source, this one solves the equations over a flat bed only.
//!
//! **Axes.** The velocity has the components x and y, and z is the vertical. The face frame of an x
//! face is (u, v) and that of a y face (v, u): the cyclic order of ADR-0037 without the component
//! along z. There is no z face, and the face frame refuses one in every build.
//!
//! **Admissible states** have h > 0, finite variables, finite squares of the velocity's components,
//! and a positive, finite gh, the square of the wave celerity c = √(gh). Nothing here raises a
//! depth. The conversions and the bounds check their states with `debug_assert!`, and
//! [`AdmissibleStates::is_admissible`] is for the flag that a loop over a row asserts in every
//! build.
//!
//! # The bounds on the fan
//!
//! The depth h* between the two outer waves is the root of `φ(h) = f_L(h) + f_R(h) + u_R − u_L`,
//! where `f_K` is the change of the velocity across the wave into the state K (their equations 72
//! and 73):
//!
//! ```text
//! f_K(h) = 2 (√(g h) − √(g h_K))                  for h ≤ h_K, a rarefaction,
//! f_K(h) = (h − h_K) √(½ g (h + h_K) / (h h_K))   for h > h_K, a shock.
//! ```
//!
//! The outer waves move at `u_L − d_L` and `u_R + d_R`. The distance `d_K` is `c_K` for a
//! rarefaction, and `c_K √(½ y (y + 1))` with `y = h*/h_K` for a shock (their equations 70 and 71).
//! It grows with h*, so a depth ĥ ≥ h* in place of h* gives speeds that hold the fan. The bounds
//! take ĥ from a chord of φ, as the method `TMSb` of that paper does (their Theorem 5).
//!
//! **φ is increasing and concave.** It is enough to show it for one `f_K`.
//!
//! - The rarefaction's slope √(g/h) is positive and falls with h.
//! - With x = h/`h_K`, the shock's branch is √(½ g `h_K`) F(x), and F′ is positive and falls with
//!   x:
//!
//!   ```text
//!   F(x) = (x − 1) √((x + 1)/x),
//!   F′(x) = (2x² + x + 1) / (2 x^(3/2) (x + 1)^(1/2)) > 0,
//!   (ln F′)′ = (4x + 1)/(2x² + x + 1) − (4x + 3)/(2x (x + 1))
//!            = −(5x + 3) / (2x (x + 1) (2x² + x + 1)) < 0.
//!   ```
//!
//! - Both slopes are `√(g/h_K)` at `h_K`, since F′(1) = √2. So the slope does not jump at the join.
//!
//! **The two-rarefaction depth** `h_RR = (2c_L + 2c_R + u_L − u_R)₊² / (16g)`, with (x)₊ the
//! larger of x and 0, is the root of φ with the rarefaction's branch for both waves. It is at least
//! h* (their Lemma 3), since the shock's branch lies above the rarefaction's: with `y = √(h/h_K) ≥
//! 1`, that is (y + 1) √(y² + 1) ≥ 2√2 y, the product of y + 1 ≥ 2√y and √(y² + 1) ≥ √(2y). Where
//! the sum in the bracket is not positive, the fan opens a dry bed between two rarefactions.
//!
//! **The chord.** Let a be the smaller of `h_L` and `h_R`.
//!
//! - Where φ(a) ≥ 0, h* ≤ a: both waves are rarefactions, and `h_RR` is h*.
//! - Else `φ(a) < 0 ≤ φ(h_RR)`. A concave φ lies above its chord from a to `h_RR`, so the root of
//!   the chord, `ĥ = a + (h_RR − a) p/(p + q)` with `p = −φ(a)` and `q = φ(h_RR)`, is at least h*
//!   and at most `h_RR`.
//!
//! For nearly equal states p and q are as small as their rounding errors, and rounded to nearest
//! the quotient can be 0/0. So the chord is used only where p > 0 and q > 0 as computed, and
//! `ĥ = h_RR` elsewhere, which is a bound too. With the steps away from the fan (Rounding), the
//! computed q can be 0 or less where the exact q, which falls with the cube of p as p → 0, is as
//! small as the rounding error of the deeper side's c, or where gh is so small that the lower
//! bound on c is 0.
//!
//! **Why not `h_RR` everywhere.** At rest, the speed that `h_RR` gives for a shock into a state of
//! depth a grows without limit as a → 0. The chord's ĥ tends to `2√2 √(a h_K)`, with `h_K` the
//! deeper side, and its speed to `2c_K`, as the exact one does.
//!
//! **Widened.** LLF and HLLE check that the fan holds the range `[u − c, u + c]` of both states
//! (`crate::riemann`). The physical fan need not: the shock of a dam break can be slower than
//! `u_L + c_L` of the deep side. So the bounds are the smaller of the left wave's and `u_R − c_R`,
//! and the larger of the right wave's and `u_L + c_L`.
//!
//! # Rounding
//!
//! The bounds are guaranteed in `f64` (ADR-0036, point 2). **Claim:** for every two admissible
//! states and every g that [`ShallowWaterParameters::new`] accepts, `wave_bounds` returns either
//! [`SignalSpeeds::UNBOUNDED`], at which the run stops, or two finite speeds that hold every wave
//! of the exact fan of those `f64` states. **Proof.**
//!
//! 1. *One step covers one operation.* IEEE 754 rounds `+`, `−`, `×`, `/` and `√` to the nearest
//!    `f64`, subnormal numbers included, so the next `f64` above the rounded result is more than
//!    the exact one, and the next below is less. `above` and `below` take that step after every
//!    operation but the exact ones: doubling, where it cannot overflow, or gives the ∞ that is a
//!    true upper bound, and halving a ratio that is above 1. A result that overflows to ∞ has the
//!    largest `f64` below it, which is less than the exact one.
//! 2. *Each operation is monotone in each operand,* so outer bounds on the operands give an outer
//!    bound on the result. A lower bound on a square root's argument that is negative is replaced
//!    by 0, which is still a lower bound.
//! 3. *The chord holds for bounds on its parts.* The argument above needs only φ(a) < 0 and φ(H) ≥
//!    0 at the right end H, so an upper bound H on `h_RR` serves as that end, and it is an `f64`
//!    and exact. a + (H − a) p/(p + q) grows with p and falls with q > 0, so an upper bound on p
//!    and a lower bound on q = φ(H) give an upper bound on ĥ. Where the exact p is not positive but
//!    its bound is, h* ≤ a, and ĥ is more than a.
//! 4. *The ranges.* The bound on `c_K` is at least the rounded `c_K` of
//!    [`WaveSpeedBounds::signal_range`], and the distance is at least that bound, so each wave's
//!    bound holds its own state's range as computed. The smaller and the larger of two `f64`s are
//!    exact.
//!
//! *How far outside the exact chord's speeds the bounds lie* was sampled with a Python prototype of
//! the same operations, not with this code, against a 100-digit solve: some 56 000 random pairs
//! with normal h and gh, and g and h from 10⁻³⁰⁰ to 10³⁰⁰. There it was at most 5.2 · 10⁻¹⁵ of the
//! larger |u| + d of the two sides, which is a sample and not a limit. As a part of its own side's
//! |u| + d it can be far more, 5 · 10⁻¹⁰ in that sample: where a deep side recedes from a shallow
//! one so fast that p nearly cancels, p keeps the rounding error of the deep side's c. The unit
//! tests hold this code to 8 · 10⁻¹⁵ of its own side's |u| + d, on their few exact solutions with
//! normal h and gh. Where h or gh is subnormal, its rounding error can be a large part of it, and
//! the bounds can be far too wide.
//!
//! **Where the run stops** ([`SignalSpeeds::UNBOUNDED`]), with the solver's message that names the
//! cell: where gh rounds to the largest `f64`, where the bound on `g h_RR`, on `h_RR` or on a
//! distance `d_K` is too large for an `f64`, and where ĥ is more than about 10¹⁵⁴ times the depth
//! of a side.
//!
//! **Mirror symmetry.** Under (left, right, u) → (right, left, −u) the bounds change places and
//! signs bit for bit, except that a bound of zero may keep the sign of its zero: the two sides are
//! ordered by their depths, and sides of equal depth have the same c.

pub mod hllc;
pub mod hydrostatic;

use core::ops::{Add, Mul, Sub};

use crate::math;
use crate::system::{
    AdmissibleStates, Direction, EquationSystem, FaceFrame, Finite, InadmissibleVariable,
    SignalSpeeds, WaveSpeedBounds, Zero,
};

/// The shallow water equations, with the height of the bed as a variable whose physical flux is 0.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWater;

/// The parameters of the shallow water equations: the gravity g, positive and finite.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterParameters {
    /// The gravity g. Only [`ShallowWaterParameters::new`] sets it, so it is positive and finite.
    gravity: f64,
}

impl ShallowWaterParameters {
    /// The parameters for the gravity `gravity`.
    ///
    /// # Panics
    ///
    /// If `gravity` is not positive and finite. A caller that reads g from a user checks it first,
    /// with [`ShallowWaterParameters::accepts`].
    #[must_use]
    pub fn new(gravity: f64) -> Self {
        assert!(gravity > 0.0, "the gravity must be positive, got {gravity}");
        assert!(gravity.is_finite(), "the gravity must be finite, got {gravity}");
        Self { gravity }
    }

    /// True if `gravity` is positive and finite, so that [`ShallowWaterParameters::new`] takes it.
    #[must_use]
    pub fn accepts(gravity: f64) -> bool {
        gravity > 0.0 && gravity.is_finite()
    }

    /// The gravity g.
    #[must_use]
    pub fn gravity(self) -> f64 {
        self.gravity
    }
}

/// The conserved state of the shallow water equations. As a flux it holds the flux of each
/// variable.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterConserved {
    /// The depth h of the water.
    pub depth: f64,
    /// The depth times the velocity: `[x, y]` in the global frame, normal first in a face frame.
    pub momentum: [f64; 2],
    /// The height b of the bed.
    pub bed: f64,
}

/// The primitive state of the shallow water equations.
#[derive(Clone, Copy, Debug)]
pub struct ShallowWaterPrimitive {
    /// The depth h of the water.
    pub depth: f64,
    /// The velocity: `[x, y]` in the global frame, normal first in a face frame.
    pub velocity: [f64; 2],
    /// The height b of the bed.
    pub bed: f64,
}

/// Permutes a horizontal vector between the global frame `[x, y]` and the face frame
/// `[normal, transverse]`: a y face swaps the two components, so the permutation undoes itself.
fn permuted(vector: [f64; 2], direction: Direction) -> [f64; 2] {
    assert_ne!(
        direction,
        Direction::AlongZ,
        "shallow water has faces along x and y only: z is the vertical",
    );
    let [first, second] = vector;
    if direction == Direction::AlongY { [second, first] } else { [first, second] }
}

impl FaceFrame for ShallowWaterParameters {
    /// The gravity is a scalar, so the face frame leaves the parameters as they are.
    fn to_face_frame(self, _direction: Direction) -> Self {
        self
    }

    /// The gravity is a scalar, so the face frame leaves the parameters as they are.
    fn to_global_frame(self, _direction: Direction) -> Self {
        self
    }
}

impl FaceFrame for ShallowWaterConserved {
    /// # Panics
    ///
    /// If the direction is z.
    fn to_face_frame(self, direction: Direction) -> Self {
        Self { momentum: permuted(self.momentum, direction), ..self }
    }

    /// # Panics
    ///
    /// If the direction is z.
    fn to_global_frame(self, direction: Direction) -> Self {
        Self { momentum: permuted(self.momentum, direction), ..self }
    }
}

impl FaceFrame for ShallowWaterPrimitive {
    /// # Panics
    ///
    /// If the direction is z.
    fn to_face_frame(self, direction: Direction) -> Self {
        Self { velocity: permuted(self.velocity, direction), ..self }
    }

    /// # Panics
    ///
    /// If the direction is z.
    fn to_global_frame(self, direction: Direction) -> Self {
        Self { velocity: permuted(self.velocity, direction), ..self }
    }
}

impl Finite for ShallowWaterConserved {
    fn is_finite(&self) -> bool {
        self.depth.is_finite() & both_finite(self.momentum) & self.bed.is_finite()
    }
}

impl Zero for ShallowWaterConserved {
    const ZERO: Self = Self { depth: 0.0, momentum: [0.0; 2], bed: 0.0 };
}

impl Add for ShallowWaterConserved {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        let [normal, transverse] = self.momentum;
        let [rhs_normal, rhs_transverse] = rhs.momentum;
        Self {
            depth: self.depth + rhs.depth,
            momentum: [normal + rhs_normal, transverse + rhs_transverse],
            bed: self.bed + rhs.bed,
        }
    }
}

impl Sub for ShallowWaterConserved {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        let [normal, transverse] = self.momentum;
        let [rhs_normal, rhs_transverse] = rhs.momentum;
        Self {
            depth: self.depth - rhs.depth,
            momentum: [normal - rhs_normal, transverse - rhs_transverse],
            bed: self.bed - rhs.bed,
        }
    }
}

impl Mul<f64> for ShallowWaterConserved {
    type Output = Self;

    fn mul(self, rhs: f64) -> Self {
        Self {
            depth: self.depth * rhs,
            momentum: self.momentum.map(|component| component * rhs),
            bed: self.bed * rhs,
        }
    }
}

impl EquationSystem for ShallowWater {
    type Conserved = ShallowWaterConserved;
    type Parameters = ShallowWaterParameters;
    type Primitive = ShallowWaterPrimitive;

    /// The velocity is the momentum over h.
    fn primitive_from_conserved(
        conserved: ShallowWaterConserved,
        parameters: &ShallowWaterParameters,
    ) -> ShallowWaterPrimitive {
        debug_assert!(conserved.is_finite(), "the conserved shallow water state must be finite");
        debug_assert!(conserved.depth > 0.0, "the depth must be positive");
        let primitive = primitive_unchecked(conserved);
        // #[gamma::skip(call_result.default, reason = "the call gives (), whose default is ()")]
        debug_assert_admissible(primitive, *parameters);
        primitive
    }

    /// The momentum is h times the velocity.
    ///
    /// A momentum too large for an `f64` is returned as it is, not finite. Each solver that adds it
    /// to its flux folds that into its flag (`crate::riemann`, A flux that is not finite).
    fn conserved_from_primitive(
        primitive: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> ShallowWaterConserved {
        debug_assert_admissible(primitive, *parameters);
        let ShallowWaterPrimitive { depth, velocity, bed } = primitive;
        let momentum = velocity.map(|component| depth * component);
        ShallowWaterConserved { depth, momentum, bed }
    }

    /// F·n = (hu, hu² + ½gh², huv, 0). The bed has no flux, so that it is constant in time.
    ///
    /// It is not finite where it is too large for an `f64`, and, whatever g is, where h² is, from h
    /// of about 1.3e154, even if ½gh² would fit. The solvers fold that into their flag
    /// (`crate::riemann`, A flux that is not finite).
    fn flux_physical(
        primitive: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> ShallowWaterConserved {
        debug_assert_admissible(primitive, *parameters);
        let ShallowWaterPrimitive { depth, velocity: [normal, transverse], bed: _ } = primitive;
        let mass = depth * normal;
        let pressure = pressure(depth, *parameters);
        ShallowWaterConserved {
            depth: mass,
            momentum: [mass * normal + pressure, mass * transverse],
            bed: 0.0,
        }
    }

    /// The bound is |u| + c, the larger magnitude of the ends of the signal range, bit for bit.
    fn signal_speed_max(
        primitive: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> f64 {
        debug_assert_admissible(primitive, *parameters);
        let [normal, _] = primitive.velocity;
        normal.abs() + celerity(primitive, *parameters)
    }
}

impl WaveSpeedBounds for ShallowWater {
    /// The bounds from the chord of φ, rounded away from the fan and widened to hold both states'
    /// ranges, or [`SignalSpeeds::UNBOUNDED`] where no finite ones are known (module doc,
    /// Rounding).
    fn signal_speeds(
        left: ShallowWaterPrimitive,
        right: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> SignalSpeeds {
        // #[gamma::skip(call_result.default, reason = "the call gives (), whose default is ()")]
        debug_assert_admissible(left, *parameters);
        // #[gamma::skip(call_result.default, reason = "the call gives (), whose default is ()")]
        debug_assert_admissible(right, *parameters);
        let waves = wave_bounds(left, right, *parameters);
        if waves.is_unbounded() {
            return waves;
        }
        let range_left = Self::signal_range(left, parameters);
        let range_right = Self::signal_range(right, parameters);
        let lower = math::min(waves.lower, range_right.lower);
        let upper = math::max(waves.upper, range_left.upper);
        debug_assert!(lower <= range_left.lower, "the left wave's bound holds its state's range");
        debug_assert!(upper >= range_right.upper, "the right wave's bound holds its state's range");
        debug_assert!(lower <= upper, "the bounds hold both states' ranges, so they are ordered");
        SignalSpeeds { lower, upper }
    }

    /// The characteristic speeds of a state are u − c, u and u + c, and 0 for the bed.
    ///
    /// The range is `[u − c, u + c]`. The bed's 0 is no part of it, since the physical flux
    /// does not depend on the bed.
    fn signal_range(
        primitive: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> SignalSpeeds {
        debug_assert_admissible(primitive, *parameters);
        let [normal, _] = primitive.velocity;
        let celerity = celerity(primitive, *parameters);
        SignalSpeeds { lower: normal - celerity, upper: normal + celerity }
    }
}

impl AdmissibleStates for ShallowWater {
    /// Admissible means h > 0, finite variables, finite squares of the velocity's components, and a
    /// positive, finite gh (module doc). A velocity that is not finite has a square that is not
    /// finite.
    fn is_admissible(
        primitive: ShallowWaterPrimitive,
        parameters: &ShallowWaterParameters,
    ) -> bool {
        let ShallowWaterPrimitive { depth, velocity, bed } = primitive;
        let squared = celerity_squared(primitive, *parameters);
        // #[gamma::skip(relational.gt_to_ge, reason = "at h = 0, gh is 0 and refused")]
        let depth_positive = depth > 0.0;
        let squared_positive = squared > 0.0;
        let finite = depth.is_finite() & bed.is_finite() & squared.is_finite();
        let squares = velocity.map(|component| component * component);
        depth_positive & squared_positive & finite & both_finite(squares)
    }

    /// The first conserved variable that is not finite, else the depth if it is not positive, else
    /// the first velocity component whose square is not finite, else gh if it is not positive and
    /// finite.
    ///
    /// The velocity is the one that the conversion computes, so a state that is not refused
    /// converts to an admissible one, and no state makes this function panic.
    fn inadmissible_variable(
        conserved: ShallowWaterConserved,
        parameters: &ShallowWaterParameters,
    ) -> Option<InadmissibleVariable> {
        let ShallowWaterConserved { depth, momentum: [along_x, along_y], bed } = conserved;
        let variables =
            [("depth", depth), ("x momentum", along_x), ("y momentum", along_y), ("bed", bed)];
        let refuse = |(name, value)| InadmissibleVariable { name, value };
        let not_finite = variables.into_iter().find(|(_, value)| !value.is_finite());
        if not_finite.is_some() {
            return not_finite.map(refuse);
        }
        if depth <= 0.0 {
            return Some(refuse(("depth", depth)));
        }
        debug_assert!(depth > 0.0, "the velocity divides by a positive depth");
        let primitive = primitive_unchecked(conserved);
        let mut components = ["x velocity", "y velocity"].into_iter().zip(primitive.velocity);
        let too_fast = components.find(|(_, component)| !(component * component).is_finite());
        if too_fast.is_some() {
            return too_fast.map(refuse);
        }
        let squared = celerity_squared(primitive, *parameters);
        let squared_admissible = squared.is_finite() && squared > 0.0;
        if squared_admissible { None } else { Some(refuse(("squared wave celerity", squared))) }
    }
}

/// Asserts in checked builds that a primitive state is admissible. The message names the depth if
/// that is not positive.
fn debug_assert_admissible(primitive: ShallowWaterPrimitive, parameters: ShallowWaterParameters) {
    debug_assert!(primitive.depth > 0.0, "the depth must be positive");
    debug_assert!(
        ShallowWater::is_admissible(primitive, &parameters),
        "the primitive shallow water state must be admissible",
    );
}

/// True if both components of a vector are finite, without a branch.
fn both_finite(vector: [f64; 2]) -> bool {
    let [first, second] = vector.map(f64::is_finite);
    first & second
}

/// The primitive variables of a conserved state, with no check of the result, so that
/// [`AdmissibleStates::inadmissible_variable`] can look at a state that is not admissible.
fn primitive_unchecked(conserved: ShallowWaterConserved) -> ShallowWaterPrimitive {
    let ShallowWaterConserved { depth, momentum, bed } = conserved;
    ShallowWaterPrimitive { depth, velocity: momentum.map(|component| component / depth), bed }
}

/// The pressure ½gh² of water of depth `depth`, integrated over the depth.
///
/// The physical flux and the source term of [`hydrostatic`] both take it from here, so that their
/// pressures agree bit for bit. It checks nothing: the source term computes it for a depth that is
/// not positive too, and drops it.
fn pressure(depth: f64, parameters: ShallowWaterParameters) -> f64 {
    0.5 * parameters.gravity * (depth * depth)
}

/// The square gh of the wave celerity of a state. It checks nothing, so that the admissibility of
/// any state can be computed from it.
fn celerity_squared(primitive: ShallowWaterPrimitive, parameters: ShallowWaterParameters) -> f64 {
    parameters.gravity * primitive.depth
}

/// The wave celerity c = √(gh) of a state: the speed of its waves relative to the water.
fn celerity(primitive: ShallowWaterPrimitive, parameters: ShallowWaterParameters) -> f64 {
    debug_assert!(primitive.depth > 0.0, "the depth must be positive");
    let celerity = math::sqrt(celerity_squared(primitive, parameters));
    debug_assert!(celerity >= 0.0, "a wave celerity is not negative");
    celerity
}

/// The next `f64` above a rounded result: more than the exact one (module doc, Rounding).
fn above(rounded: f64) -> f64 {
    // An infinite bound is legitimate, so this asks for a number, not for a finite one.
    debug_assert!(rounded.abs() <= f64::INFINITY, "a bound is a number, not a NaN");
    rounded.next_up()
}

/// The next `f64` below a rounded result: less than the exact one (module doc, Rounding).
fn below(rounded: f64) -> f64 {
    // An infinite bound is legitimate, so this asks for a number, not for a finite one.
    debug_assert!(rounded.abs() <= f64::INFINITY, "a bound is a number, not a NaN");
    rounded.next_down()
}

/// An upper bound on the root of a number that is at most `radicand`, which may be ∞.
fn root_above(radicand: f64) -> f64 {
    debug_assert!(radicand >= 0.0, "a radicand is not negative");
    if radicand.is_finite() { above(math::sqrt(radicand)) } else { f64::INFINITY }
}

/// A lower bound, at least 0, on the root of a number that is at least 0 and at least `radicand`.
fn root_below(radicand: f64) -> f64 {
    debug_assert!(radicand < f64::INFINITY, "`below` gives a finite radicand");
    math::max(below(math::sqrt(math::max(radicand, 0.0))), 0.0)
}

/// The state on one side of the face and bounds on its exact wave celerity.
#[derive(Clone, Copy)]
struct Side {
    /// The normal velocity, exact.
    normal: f64,
    /// The depth `h_K`, exact.
    depth: f64,
    /// A lower bound on the wave celerity, at least 0.
    celerity_lower: f64,
    /// An upper bound on the wave celerity, which may be ∞. It is at least the rounded celerity
    /// that `ShallowWater::signal_range` uses, whose operations are the same without the steps.
    celerity_upper: f64,
}

impl Side {
    /// The side whose state is `state`, with c = √(gh) bounded.
    fn new(state: ShallowWaterPrimitive, parameters: ShallowWaterParameters) -> Self {
        let ShallowWaterPrimitive { depth, velocity: [normal, _], bed: _ } = state;
        debug_assert!(depth > 0.0, "an admissible depth is positive");
        let squared = celerity_squared(state, parameters);
        debug_assert!(squared > 0.0, "an admissible state has a positive squared celerity");
        Self {
            normal,
            depth,
            celerity_lower: root_below(below(squared)),
            celerity_upper: root_above(above(squared)),
        }
    }

    /// A lower bound on `f_K` at the finite depth `depth`: the change of the velocity across the
    /// wave between this state and one of that depth.
    fn velocity_change_below(self, depth: f64, parameters: ShallowWaterParameters) -> f64 {
        debug_assert!(depth.is_finite(), "the chord ends at a finite depth");
        debug_assert!(self.celerity_upper.is_finite(), "h_RR is finite only for finite celerities");
        if depth > self.depth {
            // f_K is c_K (x − 1) √(½ (1 + 1/x)) with x = h/h_K. No factor leaves the range of an
            // `f64` where c_K and x are in it, as g/h_K could.
            let growth = below(below(depth - self.depth) / self.depth);
            let factor = root_below(below(0.5 * below(1.0 + below(self.depth / depth))));
            below(below(self.celerity_lower * growth) * factor)
        } else {
            let celerity_lower = root_below(below(parameters.gravity * depth));
            2.0 * below(celerity_lower - self.celerity_upper)
        }
    }

    /// An upper bound on the distance d of the outer wave from the state's velocity, for an upper
    /// bound `star_depth` on h*. It is ∞ where no `f64` bounds it.
    fn wave_distance(self, star_depth: f64) -> f64 {
        debug_assert!(star_depth >= 0.0, "a depth is not negative");
        if star_depth > self.depth {
            let ratio = above(star_depth / self.depth);
            let factor = root_above(above(0.5 * ratio * above(ratio + 1.0)));
            debug_assert!(factor >= 1.0, "no shock is slower than the waves of its state");
            above(self.celerity_upper * factor)
        } else {
            self.celerity_upper
        }
    }
}

/// The two sides of a face, named at the call site.
#[derive(Clone, Copy)]
struct Sides {
    /// The side that the normal points away from.
    left: Side,
    /// The side that the normal points to.
    right: Side,
}

/// An upper bound ĥ on the depth between the two outer waves of the exact fan: the root of the
/// chord of φ, or `h_RR` where the chord is not used (module doc). It is 0 where the fan opens a
/// dry bed, and ∞ where no `f64` bounds the depth.
fn star_depth_above(sides: Sides, parameters: ShallowWaterParameters) -> f64 {
    let Sides { left, right } = sides;
    // #[gamma::skip(relational.lt_to_le, reason = "sides of equal depth have the same c")]
    let (low, high) = if right.depth < left.depth { (right, left) } else { (left, right) };
    let closing = above(left.normal - right.normal);
    debug_assert!(closing.is_finite(), "admissible velocities have finite squares");
    // p = −φ(a) = 2 (c_high − c_low) + u_L − u_R, since f of the lower side is 0 at its own depth.
    let deficit = above(2.0 * above(high.celerity_upper - low.celerity_lower) + closing);
    // A quarter of 2c_L + 2c_R + u_L − u_R, which is p + 4 c_low: its square over g is h_RR.
    let quarter = above(low.celerity_upper + above(0.25 * deficit));
    // #[gamma::skip(relational.le_to_lt, reason = "no sum here is −5e−324, which steps up to 0")]
    if quarter <= 0.0 {
        return 0.0;
    }
    let two_rarefaction = above(above(quarter * quarter) / parameters.gravity);
    // #[gamma::skip(relational.le_to_lt, reason = "no sum here is −5e−324, which steps up to 0")]
    if two_rarefaction >= f64::INFINITY || deficit <= 0.0 {
        return two_rarefaction;
    }
    debug_assert!(two_rarefaction > low.depth, "h_RR is above the lower depth where p > 0");
    let change_low = low.velocity_change_below(two_rarefaction, parameters);
    let change_high = high.velocity_change_below(two_rarefaction, parameters);
    let surplus = below(below(change_low + change_high) - closing);
    // #[gamma::skip(relational.le_to_lt, reason = "at q = 0 the chord gives `h_RR` too")]
    if surplus <= 0.0 {
        return two_rarefaction;
    }
    let share = above(deficit / below(deficit + surplus));
    let chord = above(low.depth + above(above(two_rarefaction - low.depth) * share));
    debug_assert!(chord > low.depth, "the chord's root is above the lower depth");
    // #[gamma::skip(relational.lt_to_le, reason = "at a tie both are the same")]
    if chord < two_rarefaction { chord } else { two_rarefaction }
}

/// Speeds that hold every wave of the exact fan between two admissible states, or
/// [`SignalSpeeds::UNBOUNDED`] (module doc, Rounding). They need not hold the range of the state on
/// the other side.
fn wave_bounds(
    left: ShallowWaterPrimitive,
    right: ShallowWaterPrimitive,
    parameters: ShallowWaterParameters,
) -> SignalSpeeds {
    let (side_left, side_right) = (Side::new(left, parameters), Side::new(right, parameters));
    let star_depth = star_depth_above(Sides { left: side_left, right: side_right }, parameters);
    debug_assert!(star_depth >= 0.0, "a depth is not negative");
    let lower = below(side_left.normal - side_left.wave_distance(star_depth));
    let upper = above(side_right.normal + side_right.wave_distance(star_depth));
    debug_assert!(lower < upper, "the left wave's bound is below the right wave's");
    // `below` keeps −∞ and `above` keeps ∞, so an infinite distance stays infinite.
    if lower.is_finite() & upper.is_finite() {
        SignalSpeeds { lower, upper }
    } else {
        SignalSpeeds::UNBOUNDED
    }
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;

    use super::{
        ShallowWater, ShallowWaterConserved, ShallowWaterParameters, ShallowWaterPrimitive, Side,
        Sides, star_depth_above, wave_bounds,
    };
    use crate::math;
    use crate::riemann::{CheckedFlux, Hlle, LocalLaxFriedrichs, RiemannSolver};
    use crate::system::{
        AdmissibleStates, Direction, EquationSystem, FaceFrame, Finite, SignalSpeeds,
        WaveSpeedBounds,
    };

    /// The gravity of the published tests.
    const GRAVITY: f64 = 9.8;

    /// The five tests of Toro, Müller and Siviglia, arXiv:2005.04898, table 10: (h, u) on the left
    /// and on the right, at g = 9.8.
    const PUBLISHED: [[[f64; 2]; 2]; 5] = [
        [[1.0, 0.0], [0.7, 0.0]],
        [[0.001, 0.0], [1.0, 0.0]],
        [[1.0, 3.0], [0.5, 0.0]],
        [[1.0, 100.0], [0.5, 0.0]],
        [[1.0, -5.0], [1.0, 5.0]],
    ];

    /// The state of depth h and normal velocity u over a flat bed, with no transverse velocity.
    fn state([depth, normal]: [f64; 2]) -> ShallowWaterPrimitive {
        ShallowWaterPrimitive { depth, velocity: [normal, 0.0], bed: 0.0 }
    }

    /// The mirror image of a state: its normal velocity negated.
    fn mirrored(state: ShallowWaterPrimitive) -> ShallowWaterPrimitive {
        let [normal, transverse] = state.velocity;
        ShallowWaterPrimitive { velocity: [-normal, transverse], ..state }
    }

    /// The bounds on the fan between two states given as (h, u).
    fn bounds([left, right]: [[f64; 2]; 2], gravity: f64) -> SignalSpeeds {
        let parameters = ShallowWaterParameters::new(gravity);
        ShallowWater::signal_speeds(state(left), state(right), &parameters)
    }

    /// The bound ĥ on the depth between the outer waves of two states given as (h, u).
    fn star_depth(states: [[f64; 2]; 2], gravity: f64) -> f64 {
        let parameters = ShallowWaterParameters::new(gravity);
        let [left, right] = states.map(|side| Side::new(state(side), parameters));
        star_depth_above(Sides { left, right }, parameters)
    }

    /// The bits of a primitive state, in variable order.
    fn primitive_bits(state: ShallowWaterPrimitive) -> [u64; 4] {
        let [along_x, along_y] = state.velocity;
        [state.depth, along_x, along_y, state.bed].map(f64::to_bits)
    }

    /// The values of a conserved state or a flux, in variable order.
    fn values(state: ShallowWaterConserved) -> [f64; 4] {
        let [along_x, along_y] = state.momentum;
        [state.depth, along_x, along_y, state.bed]
    }

    /// The bits of a conserved state or a flux, in variable order.
    fn conserved_bits(state: ShallowWaterConserved) -> [u64; 4] {
        values(state).map(f64::to_bits)
    }

    // Goal: the conversions undo each other bit for bit, both ways, on states whose conversions
    // are exact, and give (h, hu, hv, b) computed by hand, for a bed above and below 0.
    #[test]
    fn the_conversions_round_trip_on_dyadic_states() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        let cases = [
            ([2.0, 1.0, -3.0, 0.25], [2.0, 2.0, -6.0, 0.25]),
            ([0.5, -4.0, 1.5, -3.0], [0.5, -2.0, 0.75, -3.0]),
            ([1.5, 0.0, 0.0, 0.0], [1.5, 0.0, 0.0, 0.0]),
        ];
        for ([depth, along_x, along_y, bed], expected) in cases {
            let primitive = ShallowWaterPrimitive { depth, velocity: [along_x, along_y], bed };
            let conserved = ShallowWater::conserved_from_primitive(primitive, &parameters);
            assert_eq!(conserved_bits(conserved), expected.map(f64::to_bits), "{primitive:?}");
            let back = ShallowWater::primitive_from_conserved(conserved, &parameters);
            assert_eq!(primitive_bits(back), primitive_bits(primitive), "{primitive:?} and back");
            let again = ShallowWater::conserved_from_primitive(back, &parameters);
            assert_eq!(conserved_bits(again), conserved_bits(conserved), "{conserved:?} and back");
        }
    }

    // Goal: the flux along x and y is (hu, hu² + ½gh², huv, 0) with u the component along the
    // normal and v the other one, by hand, bit for bit, and the bed changes none of it. Method:
    // g = 2, h = 2 and the velocity (1, −3) give ½gh² = 4, and every product is exact.
    #[test]
    fn the_flux_matches_hand_computed_values_along_x_and_y() {
        let parameters = ShallowWaterParameters::new(2.0);
        let expected = [
            (Direction::AlongX, [2.0, 6.0, -6.0, 0.0], [6.0, -6.0]),
            (Direction::AlongY, [-6.0, 22.0, -6.0, 0.0], [-6.0, 22.0]),
        ];
        for (direction, flux, momentum) in expected {
            for bed in [0.0, 0.75, -8.0] {
                let global = ShallowWaterPrimitive { depth: 2.0, velocity: [1.0, -3.0], bed };
                let face = parameters.to_face_frame(direction);
                let computed = ShallowWater::flux_physical(global.to_face_frame(direction), &face);
                assert_eq!(conserved_bits(computed), flux.map(f64::to_bits), "{direction:?}");
                let back = computed.to_global_frame(direction).momentum;
                assert_eq!(back.map(f64::to_bits), momentum.map(f64::to_bits), "{direction:?}");
            }
        }
    }

    // Goal: the face frame puts the normal component first and the transverse one second, leaves
    // the scalars and the parameters, and the way back undoes it. Method: vectors with distinct
    // components, against permutations written out by hand.
    #[test]
    fn the_face_frame_permutes_the_vectors_and_leaves_the_scalars() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        let conserved = ShallowWaterConserved { depth: 7.0, momentum: [2.0, 3.0], bed: 11.0 };
        let primitive = ShallowWaterPrimitive { depth: 7.0, velocity: [2.0, 3.0], bed: 11.0 };
        for (direction, [normal, transverse]) in
            [(Direction::AlongX, [2.0, 3.0]), (Direction::AlongY, [3.0, 2.0])]
        {
            let expected = [7.0, normal, transverse, 11.0].map(f64::to_bits);
            let conserved_face = conserved.to_face_frame(direction);
            let primitive_face = primitive.to_face_frame(direction);
            assert_eq!(conserved_bits(conserved_face), expected, "{direction:?}: conserved");
            assert_eq!(primitive_bits(primitive_face), expected, "{direction:?}: primitive");
            let conserved_back = conserved_face.to_global_frame(direction);
            let primitive_back = primitive_face.to_global_frame(direction);
            assert_eq!(conserved_bits(conserved_back), conserved_bits(conserved), "{direction:?}");
            assert_eq!(primitive_bits(primitive_back), primitive_bits(primitive), "{direction:?}");
            let kept = [parameters.to_face_frame(direction), parameters.to_global_frame(direction)];
            assert_eq!(kept.map(|same| same.gravity().to_bits()), [GRAVITY.to_bits(); 2], "g");
        }
    }

    // Goal: a face normal to z, the vertical, is refused in every build, for both kinds of state
    // and both ways.
    #[test]
    fn a_face_along_z_is_refused() {
        let primitive = ShallowWaterPrimitive { depth: 1.0, velocity: [2.0, 3.0], bed: 0.0 };
        let conserved = ShallowWaterConserved { depth: 1.0, momentum: [2.0, 3.0], bed: 0.0 };
        let along_z = Direction::AlongZ;
        let refusals = [
            catch_unwind(|| primitive_bits(primitive.to_face_frame(along_z))),
            catch_unwind(|| primitive_bits(primitive.to_global_frame(along_z))),
            catch_unwind(|| conserved_bits(conserved.to_face_frame(along_z))),
            catch_unwind(|| conserved_bits(conserved.to_global_frame(along_z))),
        ];
        for refusal in refusals {
            let payload = refusal.expect_err("a face along z is refused");
            let message = payload.downcast_ref::<String>().expect("the assertion has a message");
            assert!(message.contains("z is the vertical"), "the message names the axis: {message}");
        }
    }

    // Goal: sums, differences and multiples of conserved states act on each variable alone, and a
    // state is finite only if every variable is. Method: distinct dyadic values, by hand.
    #[test]
    fn the_arithmetic_acts_on_each_variable() {
        let first = ShallowWaterConserved { depth: 1.0, momentum: [2.0, 3.0], bed: 5.0 };
        let second = ShallowWaterConserved { depth: 0.5, momentum: [-8.0, 16.0], bed: 32.0 };
        let sum = [1.5, -6.0, 19.0, 37.0].map(f64::to_bits);
        let difference = [0.5, 10.0, -13.0, -27.0].map(f64::to_bits);
        let multiple = [-2.0, -4.0, -6.0, -10.0].map(f64::to_bits);
        assert_eq!(conserved_bits(first + second), sum, "the sum");
        assert_eq!(conserved_bits(first - second), difference, "the difference");
        assert_eq!(conserved_bits(first * -2.0), multiple, "the multiple");
        assert!(first.is_finite(), "every variable is finite");
        let (nan, infinity) = (f64::NAN, f64::INFINITY);
        let wrong = [
            ShallowWaterConserved { depth: nan, ..first },
            ShallowWaterConserved { momentum: [infinity, 3.0], ..first },
            ShallowWaterConserved { momentum: [2.0, nan], ..first },
            ShallowWaterConserved { bed: -infinity, ..first },
        ];
        for state in wrong {
            assert!(!state.is_finite(), "{state:?} is not finite");
        }
    }

    // Goal: the range of a state is [u − c, u + c], and the bound on its signal speed |u| + c, bit
    // for bit, for a normal velocity of either sign, below and above c, whatever the transverse
    // velocity and the bed. Method: g = 8 and h = ½ give c = √4 = 2 by hand.
    #[test]
    fn the_signal_range_is_u_minus_c_to_u_plus_c() {
        let parameters = ShallowWaterParameters::new(8.0);
        let cases = [
            (0.0, -2.0, 2.0, 2.0),
            (0.5, -1.5, 2.5, 2.5),
            (-0.5, -2.5, 1.5, 2.5),
            (5.0, 3.0, 7.0, 7.0),
            (-5.0, -7.0, -3.0, 7.0),
        ];
        for (normal, lower, upper, magnitude) in cases {
            let state = ShallowWaterPrimitive { depth: 0.5, velocity: [normal, 9.0], bed: -3.0 };
            let range = ShallowWater::signal_range(state, &parameters);
            assert_eq!(range.lower.to_bits(), f64::to_bits(lower), "u − c at u = {normal}");
            assert_eq!(range.upper.to_bits(), f64::to_bits(upper), "u + c at u = {normal}");
            let bound = ShallowWater::signal_speed_max(state, &parameters);
            assert_eq!(bound.to_bits(), f64::to_bits(magnitude), "|u| + c at u = {normal}");
        }
    }

    // Goal: the bounds hold the outer waves of the five published tests, and before the widening
    // they are the published ones of the method TMSb. Method: `S_L` and `S_R` as tables 12 and 11
    // print them, in the column of the exact solution, to four decimals and some of them rounded
    // out of the fan, so each may be off by half a unit of the last decimal. The bounds are
    // compared with the column TMSb by the digits that it prints, for tests 1, 2 and 5 only: the
    // digits printed for tests 3 and 4 do not follow from the paper's Theorem 5.
    #[test]
    fn the_fan_bounds_hold_the_exact_wave_speeds_of_the_published_tests() {
        let outer = [
            (-3.1305, 3.0177),
            (-4.7130, 3.1305),
            (-0.5204, 4.3667),
            (56.6632, 60.5197),
            (-8.1305, 8.1305),
        ];
        let half_unit = 0.000_05;
        let parameters = ShallowWaterParameters::new(GRAVITY);
        for (test, (first, last)) in PUBLISHED.into_iter().zip(outer) {
            let waves = wave_bounds(state(test[0]), state(test[1]), parameters);
            for speeds in [waves, bounds(test, GRAVITY)] {
                assert!(speeds.lower <= first + half_unit, "{test:?}: {} at {first}", speeds.lower);
                assert!(speeds.upper >= last - half_unit, "{test:?}: {} at {last}", speeds.upper);
            }
        }
        let printed = [
            (PUBLISHED[0], "-3.1305", "3.0178"),
            (PUBLISHED[1], "-5.3080", "3.1305"),
            (PUBLISHED[4], "-8.1305", "8.1305"),
        ];
        for (test, lower, upper) in printed {
            let [left, right] = test.map(state);
            let waves = wave_bounds(left, right, parameters);
            assert_eq!(format!("{:.4}", waves.lower), lower, "{test:?}: lower");
            assert_eq!(format!("{:.4}", waves.upper), upper, "{test:?}: upper");
        }
    }

    /// Two states and the exact speeds of their fan.
    #[derive(Debug)]
    struct Row {
        /// The gravity g.
        gravity: f64,
        /// The states (h, u) on the left and on the right.
        sides: [[f64; 2]; 2],
        /// The speeds of the outer waves of the exact solution, rounded away from the fan: the
        /// left one down and the right one up, to the innermost `f64` that a bound may
        /// equal.
        waves: [f64; 2],
        /// The speeds that the exact chord gives, not widened, rounded to nearest.
        chord: [f64; 2],
        /// The most that a computed bound may lie outside the chord's, as a part of |u| and the
        /// distance of the bound from u.
        margin: f64,
    }

    /// Riemann problems solved in 100-digit decimal arithmetic outside the build, for g and the
    /// states exactly as `f64` stores them.
    ///
    /// The star depth is the root of φ, held between the root of a chord and that of a tangent
    /// until they agree to 40 digits. This module's arithmetic is not used.
    const ROWS: [Row; 12] = [
        // The dam break of the published tests, and its near-dry bore.
        Row {
            gravity: GRAVITY,
            sides: PUBLISHED[0],
            waves: [-3.130_495_168_499_706, 3.017_730_478_392_217],
            chord: [-3.130_495_168_499_705_5, 3.017_758_339_532_941],
            margin: 8.0e-15,
        },
        Row {
            gravity: GRAVITY,
            sides: PUBLISHED[1],
            waves: [-4.712_954_879_994_591, 3.130_495_168_499_706],
            chord: [-5.308_002_906_810_112, 3.130_495_168_499_705_5],
            margin: 8.0e-15,
        },
        // Two shocks, slow and fast.
        Row {
            gravity: GRAVITY,
            sides: PUBLISHED[2],
            waves: [-0.520_412_829_587_416_2, 4.366_667_835_558_829],
            chord: [-0.528_399_572_708_712_6, 4.377_615_201_706_081],
            margin: 8.0e-15,
        },
        Row {
            gravity: GRAVITY,
            sides: PUBLISHED[3],
            waves: [56.663_250_103_548_65, 60.519_720_068_698_4],
            chord: [55.881_280_046_115_95, 61.625_329_406_805_81],
            margin: 8.0e-15,
        },
        // Two shocks so weak that only the margin keeps the bounds outside them.
        Row {
            gravity: GRAVITY,
            sides: [[1.3, 0.700_01], [1.3, 0.7]],
            waves: [-2.869_307_409_516_044_2, 4.269_317_409_516_044],
            chord: [-2.869_307_409_516_044, 4.269_317_409_516_044],
            margin: 8.0e-15,
        },
        // A shock that nearly stands still.
        Row {
            gravity: GRAVITY,
            sides: [[1.2, -3.148], [0.4, -3.268]],
            waves: [-6.577_285_639_896_45, 0.001_117_861_474_288_196_5],
            chord: [-6.577_285_639_896_449, 0.004_147_187_394_667_211],
            margin: 8.0e-15,
        },
        // Depths 1.5e12 apart, in streams that separate.
        Row {
            gravity: GRAVITY,
            sides: [[1.0e-12, -5.0], [1.5, 0.3]],
            waves: [-7.361_651_034_847_719, 4.134_057_902_536_163_5],
            chord: [-7.368_077_447_834_614, 4.134_057_902_536_163],
            margin: 8.0e-15,
        },
        // Depths of 1e300, and a small gravity.
        Row {
            gravity: 1.0,
            sides: [[1.0e300, 3.0e149], [2.0e300, -1.0e149]],
            waves: [-1.213_534_744_129_023_8e150, 1.314_213_562_373_095_1e150],
            chord: [-1.214_260_618_776_087_6e150, 1.314_213_562_373_095_1e150],
            margin: 8.0e-15,
        },
        Row {
            gravity: 1.0e-6,
            sides: [[0.3, 0.0021], [0.8, -0.0004]],
            waves: [-9.018_260_006_645_566e-5, 0.001_111_353_521_189_552_7],
            chord: [-0.000_129_783_677_465_857_1, 0.001_136_026_384_073_136_4],
            margin: 8.0e-15,
        },
        // g/h_K above the largest `f64` and below the smallest, where gh is an ordinary number.
        Row {
            gravity: 1.0e200,
            sides: [[1.0e-150, 0.0], [1.0e-146, 0.0]],
            waves: [-1.697_526_734_522_512_5e27, 1.0e27],
            chord: [-1.887_172_508_633_165_8e27, 1.0e27],
            margin: 8.0e-15,
        },
        Row {
            gravity: 1.0e-244,
            sides: [[6.0e244, 3.0], [2.0e244, 1.0]],
            waves: [0.550_510_257_216_822, 4.298_576_005_996_025],
            chord: [0.550_510_257_216_822_1, 4.315_435_611_816_8],
            margin: 8.0e-15,
        },
        // Subnormal squared celerities, of 13 and 12 bits.
        Row {
            gravity: 1.0,
            sides: [[3.0e-320, 1.0e-160], [2.0e-320, -1.0e-160]],
            waves: [-1.253_818_062_642_184_7e-160, 1.562_095_728_291_827_8e-160],
            chord: [-1.257_322_163_913_386e-160, 1.566_315_436_195_926_3e-160],
            margin: 2.0e-2,
        },
    ];

    // Goal: the bounds are finite and hold the exact fan, with no tolerance (ADR-0036, point 2),
    // before and after the widening, and lie outside the exact chord's speeds by no more than the
    // margin says. Method: `ROWS`, and their mirror images, whose speeds are the negated ones.
    #[test]
    fn the_bounds_hold_the_exact_fan() {
        for row in ROWS {
            let parameters = ShallowWaterParameters::new(row.gravity);
            let [left, right] = row.sides.map(state);
            let images = [mirrored(right), mirrored(left)];
            let waves = wave_bounds(left, right, parameters);
            let image = wave_bounds(images[0], images[1], parameters);
            let widened = ShallowWater::signal_speeds(left, right, &parameters);
            for speeds in [waves, image, widened] {
                assert!(speeds.lower.is_finite(), "{row:?}: the lower bound is {}", speeds.lower);
                assert!(speeds.upper.is_finite(), "{row:?}: the upper bound is {}", speeds.upper);
            }
            let ([first, last], [chord_lower, chord_upper]) = (row.waves, row.chord);
            for speeds in [waves, widened] {
                assert!(speeds.lower <= first, "{row:?}: {} bounds the first wave", speeds.lower);
                assert!(speeds.upper >= last, "{row:?}: {} bounds the last wave", speeds.upper);
            }
            assert!(image.lower <= -last, "{row:?}: {} bounds the image", image.lower);
            assert!(image.upper >= -first, "{row:?}: {} bounds the image", image.upper);
            let ([_, normal_left], [_, normal_right]) = (row.sides[0], row.sides[1]);
            let scale_left = normal_left.abs() + (waves.lower - normal_left).abs();
            let scale_right = normal_right.abs() + (waves.upper - normal_right).abs();
            assert!(chord_lower - waves.lower <= row.margin * scale_left, "{row:?}: lower");
            assert!(waves.upper - chord_upper <= row.margin * scale_right, "{row:?}: upper");
        }
    }

    // Goal: for nearly equal states, where the chord's quotient is 0/0 in `f64`, the bound ĥ on the
    // depth between the waves is a finite number, between the smaller depth and h_RR up to
    // rounding. The bounds on the speeds alone would hide a NaN, since `ĥ > h` is then false.
    // Method: the quotient's denominator φ(h_RR) − φ(a), computed to nearest without a guard, is 0
    // for each pair, which the test asserts first. ĥ is computed with steps away from the fan, so
    // it may be a few units in the last place above h_RR to nearest: 3 for these pairs. The steps
    // make φ(h_RR) as computed positive here, so the chord is used; the next test is for the guard.
    #[test]
    fn nearly_equal_states_give_a_finite_star_depth() {
        let pairs = [
            [[1.0, 1.4667e-16], [1.0, 0.0]],
            [[1.0, 0.0], [1.0, 0.0]],
            [[1.0, 0.0], [1.0_f64.next_up(), 0.0]],
        ];
        for [left, right] in pairs {
            let ([depth_left, normal_left], [depth_right, normal_right]) = (left, right);
            let celerities = [depth_left, depth_right].map(|depth| math::sqrt(GRAVITY * depth));
            let jump = normal_right - normal_left;
            let sum = 2.0 * celerities[0] + 2.0 * celerities[1] - jump;
            let two_rarefaction = sum * sum / (16.0 * GRAVITY);
            // Both ends of the chord are at most the two depths, so φ has only rarefactions.
            let change = |depth: f64| {
                let celerity = math::sqrt(GRAVITY * depth);
                2.0 * (celerity - celerities[0]) + 2.0 * (celerity - celerities[1]) + jump
            };
            assert!(two_rarefaction <= math::min(depth_left, depth_right), "{left:?}, {right:?}");
            let denominator = change(two_rarefaction) - change(math::min(depth_left, depth_right));
            assert_eq!(denominator.to_bits(), 0.0_f64.to_bits(), "{left:?}, {right:?}: unguarded");
            for sides in [[left, right], [right, left].map(|[depth, normal]| [depth, -normal])] {
                let star = star_depth(sides, GRAVITY);
                assert!(star.is_finite(), "{sides:?}: ĥ = {star}");
                assert!(star >= math::min(depth_left, depth_right), "{sides:?}: ĥ = {star}");
                assert!(star <= two_rarefaction + 4.0 * f64::EPSILON, "{sides:?}: ĥ = {star}");
            }
        }
    }

    // Goal: where φ(h_RR) as computed is not positive, ĥ is h_RR, and the bounds hold the fan.
    // Without that guard the quotient has a denominator of 0 or less, and ĥ would be negative.
    // Method: gh is the smallest `f64`, whose root has the lower bound 0, so that the lower
    // bound on φ(h_RR) is −2e−140, and the streams collide far faster than c. h_RR is (½ ·
    // 1e−140)²/g = 5.06e42, and the exact waves, in 100-digit arithmetic, move at ∓1.572e−162.
    #[test]
    fn a_chord_whose_end_is_not_positive_is_not_used() {
        let gravity = f64::from_bits(1);
        let sides = [[1.0, 1.0e-140], [1.0, -1.0e-140]];
        let star = star_depth(sides, gravity);
        let two_rarefaction = 0.5e-140 * 0.5e-140 / gravity;
        assert!(star >= two_rarefaction, "ĥ = {star:e} is not below h_RR = {two_rarefaction:e}");
        assert!(star <= two_rarefaction * (1.0 + 1.0e-14), "ĥ = {star:e} is h_RR up to rounding");
        let [left, right] = sides.map(state);
        let waves = wave_bounds(left, right, ShallowWaterParameters::new(gravity));
        assert!(waves.lower <= -1.572e-162, "{} bounds the left wave", waves.lower);
        assert!(waves.upper >= 1.572e-162, "{} bounds the right wave", waves.upper);
    }

    // Goal: the bounds hold the signal range of both states, bit for bit, as LLF and HLLE check, on
    // the published tests both ways round, on equal states, and on streams that collide fast.
    // There, as in the published tests 3 and 4, the physical fan does not hold the ranges, and the
    // bounds are the opposite states' u_R − c_R and u_L + c_L.
    #[test]
    fn the_fan_bounds_hold_both_states_ranges() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        let equal = [[0.3, 0.7], [0.3, 0.7]];
        let collision = [[1.0, 30.0], [1.0, -30.0]];
        let reversed = PUBLISHED.map(|[left, right]| [right, left]);
        for sides in PUBLISHED.into_iter().chain(reversed).chain([equal, collision]) {
            let speeds = bounds(sides, GRAVITY);
            for side in sides {
                let range = ShallowWater::signal_range(state(side), &parameters);
                assert!(speeds.lower <= range.lower, "{sides:?}: {side:?}, lower");
                assert!(speeds.upper >= range.upper, "{sides:?}: {side:?}, upper");
            }
        }
        for sides in [PUBLISHED[2], PUBLISHED[3], collision] {
            let speeds = bounds(sides, GRAVITY);
            let range_left = ShallowWater::signal_range(state(sides[0]), &parameters);
            let range_right = ShallowWater::signal_range(state(sides[1]), &parameters);
            assert_eq!(speeds.lower.to_bits(), range_right.lower.to_bits(), "u_R − c_R");
            assert_eq!(speeds.upper.to_bits(), range_left.upper.to_bits(), "u_L + c_L");
        }
    }

    // Goal: for a dam break into ever shallower water, the bound on the shock tends to twice the
    // celerity c of the deep side from below, as the module doc states, and does not grow without
    // limit as the speed of the two-rarefaction depth does. Method: water at rest at depth 1
    // against depths from 1e-1 to 1e-12. The speed of h_RR is about c/√(32 a) at a depth a, by
    // √(½ y²) c √a with y = h_RR/a and h_RR → ¼, which is above 5 c at 1e-3.
    #[test]
    fn the_fan_bound_into_a_nearly_dry_state_stays_near_twice_the_celerity() {
        let celerity = math::sqrt(GRAVITY);
        let shallows = [1.0e-1, 1.0e-2, 1.0e-3, 1.0e-4, 1.0e-6, 1.0e-8, 1.0e-10, 1.0e-12];
        let mut previous = celerity;
        for shallow in shallows {
            let speeds = bounds([[shallow, 0.0], [1.0, 0.0]], GRAVITY);
            assert!(-speeds.lower > previous, "{shallow:e}: {} grows", speeds.lower);
            assert!(-speeds.lower < 2.0 * celerity, "{shallow:e}: {} is held", speeds.lower);
            previous = -speeds.lower;
        }
        assert!(previous > 1.999 * celerity, "{previous} is near twice the celerity");
        let sum = 2.0 * celerity + 2.0 * math::sqrt(GRAVITY * 1.0e-3);
        let ratio = sum * sum / (16.0 * GRAVITY) / 1.0e-3;
        let unlimited = math::sqrt(GRAVITY * 1.0e-3 * 0.5 * ratio * (ratio + 1.0));
        assert!(unlimited > 5.0 * celerity, "the speed of h_RR is far larger: {unlimited}");
    }

    // Goal: reflecting the problem swaps the states and negates u, and the bounds change places and
    // signs bit for bit. The data round, and none gives a bound of zero. Among them are depths in
    // either order, equal depths, and collisions so fast that the widened bounds are another
    // state's range; `wave_bounds` shows the bounds of the waves there.
    #[test]
    fn the_fan_bounds_are_mirror_symmetric_bitwise() {
        let others = [
            [[1.4, -0.4], [0.4, -0.6]],
            [[0.2, 0.8], [0.8, -0.2]],
            [[0.3, 0.7], [0.9, -0.4]],
            [[0.01, 0.1], [1000.0, 0.3]],
            [[0.7, 30.0], [0.7, -19.0]],
            [[0.7, -3.0], [0.7, 1.9]],
            [[0.1, 12.5], [2.8, -17.9]],
        ];
        for gravity in [0.3, 1.0, GRAVITY] {
            let parameters = ShallowWaterParameters::new(gravity);
            for sides in PUBLISHED.into_iter().chain(others) {
                let [left, right] = sides.map(state);
                let images = [mirrored(right), mirrored(left)];
                let case = format!("g = {gravity}: {sides:?}");
                assert_mirrored(
                    ShallowWater::signal_speeds(left, right, &parameters),
                    ShallowWater::signal_speeds(images[0], images[1], &parameters),
                    &format!("{case}, widened"),
                );
                assert_mirrored(
                    wave_bounds(left, right, parameters),
                    wave_bounds(images[0], images[1], parameters),
                    &format!("{case}, the waves"),
                );
            }
        }
    }

    /// Asserts that the bounds `image` are those of the mirror image of the fan of `direct`.
    ///
    /// # Symmetric
    ///
    /// The mirror image of the mirror image is the fan itself, so the two equations are the same
    /// pair with the arguments swapped: each says that one lower bound is minus the other upper
    /// one.
    fn assert_mirrored(direct: SignalSpeeds, image: SignalSpeeds, case: &str) {
        assert_eq!(direct.lower.to_bits(), (-image.upper).to_bits(), "{case}: lower");
        assert_eq!(direct.upper.to_bits(), (-image.lower).to_bits(), "{case}: upper");
    }

    /// The LLF and the HLLE flux between two states.
    fn llf_and_hlle(
        [left, right]: [ShallowWaterPrimitive; 2],
        gravity: f64,
    ) -> [CheckedFlux<ShallowWaterConserved>; 2] {
        let parameters = ShallowWaterParameters::new(gravity);
        let llf = <LocalLaxFriedrichs as RiemannSolver<ShallowWater>>::flux;
        let hlle = <Hlle as RiemannSolver<ShallowWater>>::flux;
        [llf(left, right, &parameters), hlle(left, right, &parameters)]
    }

    // Goal: LLF and HLLE take the system's bounds: their flags hold over a flat bed, whose flux is
    // 0, and the mirrored problem gives the mirrored flux bit for bit: the fluxes of the mass and
    // the transverse momentum change sign, and that of the normal momentum keeps it. The data are
    // the published ones but for test 5, whose mass flux is 0, where only the sign of the zero
    // differs.
    #[test]
    fn llf_and_hlle_are_mirror_symmetric_bitwise() {
        for sides in [PUBLISHED[0], PUBLISHED[1], PUBLISHED[2], PUBLISHED[3]] {
            let [state_left, state_right] = sides.map(state);
            let ([normal_left, _], [normal_right, _]) = (state_left.velocity, state_right.velocity);
            let left =
                ShallowWaterPrimitive { velocity: [normal_left, 0.3], bed: 0.7, ..state_left };
            let right =
                ShallowWaterPrimitive { velocity: [normal_right, -1.1], bed: 0.7, ..state_right };
            let direct = llf_and_hlle([left, right], GRAVITY);
            let image = llf_and_hlle([mirrored(right), mirrored(left)], GRAVITY);
            for (face, reflected) in direct.into_iter().zip(image) {
                assert!(face.checks_pass, "{sides:?}: the checks on the fan");
                assert!(reflected.checks_pass, "{sides:?}: the checks on the mirrored fan");
                let [mass, normal, transverse, bed] = values(face.flux);
                let [image_mass, image_normal, image_transverse, image_bed] =
                    values(reflected.flux);
                let expected = [-image_mass, image_normal, -image_transverse].map(f64::to_bits);
                assert_eq!([mass, normal, transverse].map(f64::to_bits), expected, "{sides:?}");
                let beds = [bed, image_bed].map(|flux| flux.abs().to_bits());
                assert_eq!(beds, [0.0_f64.to_bits(); 2], "{sides:?}: the bed");
            }
        }
    }

    // Goal: where no finite `f64`s are known to hold the fan, the bounds are the unbounded ones, in
    // every build, with no panic, and the solvers refuse the face by their flags. Method: a gh that
    // is the largest `f64`; streams that collide so fast that g h_RR, the ratio of ĥ to the depth,
    // or h_RR is too large; and depths 1e320 apart, whose ĥ is over 1e160 times the smaller one.
    // Just inside, at depths 1e300 apart and for the fast streams at depth 1, the bounds are
    // finite.
    #[test]
    fn a_fan_with_no_finite_bounds_is_unbounded() {
        let cases = [
            (1.0, [[f64::MAX, 0.0], [1.0, 0.0]]),
            (1.0, [[1.4e308, 1.3e154], [1.4e308, -1.3e154]]),
            (1.0, [[1.0e-10, 1.3e154], [1.0e-10, -1.3e154]]),
            (1.0e-10, [[1.0, 1.0e150], [1.0, -1.0e150]]),
            (1.0, [[1.0e-320, 0.0], [1.0, 0.0]]),
        ];
        for (gravity, sides) in cases {
            let [left, right] = sides.map(state);
            let speeds = wave_bounds(left, right, ShallowWaterParameters::new(gravity));
            assert!(speeds.is_unbounded(), "g = {gravity}, {sides:?}: {speeds:?}");
            for face in llf_and_hlle([left, right], gravity) {
                assert!(!face.checks_pass, "g = {gravity}, {sides:?}: the solver's flag");
            }
        }
        for sides in [[[1.0e-300, 0.0], [1.0, 0.0]], [[1.0, 1.3e154], [1.0, -1.3e154]]] {
            let SignalSpeeds { lower, upper } = bounds(sides, 1.0);
            assert!(lower.is_finite(), "{sides:?}: the lower bound is finite: {lower:e}");
            assert!(upper.is_finite(), "{sides:?}: the upper bound is finite: {upper:e}");
        }
    }

    // Goal: a state is admissible only with a positive depth and finite variables, as a primitive
    // state and as a conserved one, and the refusal of a conserved state names the variable and its
    // value.
    #[test]
    fn a_non_positive_depth_is_not_admissible() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        let (nan, infinity, tiny) = (f64::NAN, f64::INFINITY, f64::from_bits(1));
        for depth in [1.0, tiny, 1.0e300] {
            assert!(ShallowWater::is_admissible(state([depth, -3.0]), &parameters), "{depth:e}");
        }
        for depth in [0.0, -0.0, -tiny, -1.0, nan, infinity, -infinity] {
            assert!(!ShallowWater::is_admissible(state([depth, 0.0]), &parameters), "{depth:e}");
        }
        for wrong in [nan, infinity, -infinity] {
            let still = state([1.0, 0.0]);
            for velocity in [[wrong, 0.0], [0.0, wrong]] {
                let moving = ShallowWaterPrimitive { velocity, ..still };
                assert!(!ShallowWater::is_admissible(moving, &parameters), "{velocity:?}");
            }
            let bed = ShallowWaterPrimitive { bed: wrong, ..still };
            assert!(!ShallowWater::is_admissible(bed, &parameters), "the bed is {wrong}");
        }
        let refused = |[depth, along_x, along_y, bed]: [f64; 4]| {
            let state = ShallowWaterConserved { depth, momentum: [along_x, along_y], bed };
            ShallowWater::inadmissible_variable(state, &parameters)
        };
        assert!(refused([2.0, 2.0, -1.0, -5.0]).is_none(), "a bed below 0 is admissible");
        let cases = [
            ([0.0, 2.0, 1.0, 0.0], "depth", 0.0),
            ([-2.0, 2.0, 1.0, 0.0], "depth", -2.0),
            ([nan, 2.0, 1.0, 0.0], "depth", nan),
            ([2.0, infinity, 1.0, 0.0], "x momentum", infinity),
            ([2.0, 2.0, nan, 0.0], "y momentum", nan),
            ([2.0, 2.0, 1.0, -infinity], "bed", -infinity),
        ];
        for (state, name, value) in cases {
            let variable = refused(state).expect("the state is not admissible");
            assert_eq!(variable.name, name, "{state:?}: the variable");
            assert_eq!(variable.value.to_bits(), f64::to_bits(value), "{state:?}: its value");
        }
    }

    // Goal: a finite state whose squared velocity overflows, or whose gh overflows or underflows to
    // 0, is refused with the name of the variable, and is not admissible, instead of panicking in
    // `crate::math`. A state just inside is not refused, and it converts and has a finite signal
    // speed. Method: the square of 1e200 overflows, 1/1e−310 is an infinite velocity, and 1e10
    // times 1e300 and 1e−10 times 1e−320 leave the range.
    #[test]
    fn a_state_whose_squared_speeds_leave_the_range_is_refused_without_a_panic() {
        let infinity = f64::INFINITY;
        let cases = [
            (1.0, [1.0, 1.0e200, 0.0], "x velocity", 1.0e200),
            (1.0, [1.0, 0.0, -1.0e200], "y velocity", -1.0e200),
            (1.0, [1.0e-310, 0.0, 1.0], "y velocity", infinity),
            (1.0e10, [1.0e300, 0.0, 0.0], "squared wave celerity", infinity),
            (1.0e-10, [1.0e-320, 0.0, 0.0], "squared wave celerity", 0.0),
        ];
        for (gravity, [depth, along_x, along_y], name, value) in cases {
            let parameters = ShallowWaterParameters::new(gravity);
            let wrong = ShallowWaterConserved { depth, momentum: [along_x, along_y], bed: 0.0 };
            let refused = ShallowWater::inadmissible_variable(wrong, &parameters)
                .expect("a state whose squared speeds leave the range is refused");
            assert_eq!(refused.name, name, "{wrong:?}: the variable");
            assert_eq!(refused.value.to_bits(), f64::to_bits(value), "{wrong:?}: its value");
            let velocity = [along_x / depth, along_y / depth];
            let primitive = ShallowWaterPrimitive { depth, velocity, bed: 0.0 };
            assert!(!ShallowWater::is_admissible(primitive, &parameters), "{primitive:?}");
        }
        for (gravity, depth, along_x) in [(1.0, 1.0, 1.0e154), (1.0e8, 1.0e300, 0.0)] {
            let parameters = ShallowWaterParameters::new(gravity);
            let inside = ShallowWaterConserved { depth, momentum: [along_x, 0.0], bed: 0.0 };
            let refused = ShallowWater::inadmissible_variable(inside, &parameters);
            assert!(refused.is_none(), "{inside:?} is not refused: {refused:?}");
            let primitive = ShallowWater::primitive_from_conserved(inside, &parameters);
            let speed = ShallowWater::signal_speed_max(primitive, &parameters);
            assert!(speed.is_finite(), "{primitive:?}: {speed:e}");
        }
    }

    // Goal: the parameters take every positive, finite g, both ends of the range included, and
    // refuse 0, a negative g and one that is not finite; and `accepts` says the same.
    #[test]
    fn the_parameters_refuse_a_gravity_that_is_not_positive_and_finite() {
        for gravity in [f64::from_bits(1), 1.0, GRAVITY, f64::MAX] {
            assert!(ShallowWaterParameters::accepts(gravity), "{gravity:e} is accepted");
            let parameters = ShallowWaterParameters::new(gravity);
            assert_eq!(parameters.gravity().to_bits(), gravity.to_bits(), "g is kept as it is");
        }
        for gravity in [0.0, -0.0, -GRAVITY, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!ShallowWaterParameters::accepts(gravity), "{gravity} is not accepted");
            let refused = catch_unwind(|| ShallowWaterParameters::new(gravity));
            assert!(refused.is_err(), "{gravity} is refused");
        }
    }

    // Goal: both conversions, `flux_physical`, `signal_speed_max`, `signal_range` and
    // `signal_speeds` each stop a checked build at a state that is not admissible. Method: a
    // transverse velocity of 1e200, whose square is not finite, and which nothing else stops: the
    // depth and every conserved variable are ordinary numbers. `signal_speeds` reads the transverse
    // velocity nowhere but in its two checks where the fan has no finite bounds, as between depths
    // 1e320 apart. The same calls with admissible states return.
    // Debug assertions only: the check is a per-cell `debug_assert!` (ADR-0004).
    #[cfg(debug_assertions)]
    #[test]
    fn a_state_that_is_not_admissible_stops_a_checked_build() {
        let parameters = ShallowWaterParameters::new(1.0);
        let stops = |transverse| {
            let state = ShallowWaterPrimitive { velocity: [0.5, transverse], ..state([1.0, 0.0]) };
            let conserved =
                ShallowWaterConserved { depth: 1.0, momentum: [0.5, transverse], bed: 0.0 };
            [
                catch_unwind(|| _ = ShallowWater::primitive_from_conserved(conserved, &parameters))
                    .is_err(),
                catch_unwind(|| _ = ShallowWater::conserved_from_primitive(state, &parameters))
                    .is_err(),
                catch_unwind(|| _ = ShallowWater::flux_physical(state, &parameters)).is_err(),
                catch_unwind(|| _ = ShallowWater::signal_speed_max(state, &parameters)).is_err(),
                catch_unwind(|| _ = ShallowWater::signal_range(state, &parameters)).is_err(),
            ]
        };
        assert_eq!(stops(3.0), [false; 5], "an admissible state");
        assert_eq!(stops(1.0e200), [true; 5], "a transverse velocity of 1e200");

        let speeds = |transverse_left, transverse_right| {
            let (shallow, deep) = (state([1.0e-320, 0.0]), state([1.0, 0.0]));
            let left = ShallowWaterPrimitive { velocity: [0.0, transverse_left], ..shallow };
            let right = ShallowWaterPrimitive { velocity: [0.0, transverse_right], ..deep };
            catch_unwind(|| ShallowWater::signal_speeds(left, right, &parameters))
        };
        let admissible = speeds(0.0, 0.0).expect("admissible states do not stop the build");
        assert!(admissible.is_unbounded(), "the fan has no finite bounds: {admissible:?}");
        assert!(speeds(1.0e200, 0.0).is_err(), "the left state");
        assert!(speeds(0.0, 1.0e200).is_err(), "the right state");
    }

    // Goal: the refusal of a conserved state names its first variable that is not finite, in the
    // order depth, momentum along x and y, bed, with the value. Method: for each variable, a state
    // that is −∞ there, 1 before it and ∞ after it.
    #[test]
    fn the_first_variable_that_is_not_finite_is_named() {
        let parameters = ShallowWaterParameters::new(GRAVITY);
        let (one, infinity) = (1.0, f64::INFINITY);
        let cases = [
            ([-infinity, infinity, infinity, infinity], "depth"),
            ([one, -infinity, infinity, infinity], "x momentum"),
            ([one, one, -infinity, infinity], "y momentum"),
            ([one, one, one, -infinity], "bed"),
        ];
        for ([depth, along_x, along_y, bed], name) in cases {
            let state = ShallowWaterConserved { depth, momentum: [along_x, along_y], bed };
            let refused = ShallowWater::inadmissible_variable(state, &parameters)
                .expect("a state that is not finite is refused");
            assert_eq!(refused.name, name, "{state:?}: the variable");
            assert_eq!(refused.value.to_bits(), (-infinity).to_bits(), "{state:?}: its value");
        }
    }

    // Goal: at h = h_K the wave is a rarefaction, as the module doc's formulas have it. So its
    // distance is the bound on c_K itself, without a shock's factor, and the lower bound on
    // f_K(h_K) is no more than twice the lower bound on c_K minus the upper one.
    // Method: g = 4 and h = 1 give c = 2, which the two bounds enclose.
    #[test]
    fn a_wave_that_keeps_the_depth_is_a_rarefaction() {
        let parameters = ShallowWaterParameters::new(4.0);
        let side = Side::new(state([1.0, 0.0]), parameters);
        let (lower, upper) = (side.celerity_lower, side.celerity_upper);
        assert!(lower < 2.0, "{lower} is below c = 2");
        assert!(upper > 2.0, "{upper} is above c = 2");
        let distance = side.wave_distance(1.0);
        assert_eq!(distance.to_bits(), upper.to_bits(), "the distance {distance} is the bound");
        let change = side.velocity_change_below(1.0, parameters);
        assert!(change <= 2.0 * (lower - upper), "{change:e} at {lower} and {upper}");
    }

    // Goal: where the streams separate faster than 2c_L + 2c_R, the fan opens a dry bed, and ĥ is 0
    // exactly. Method: g = 1 and h = 1 give c = 1, so the sum 2c_L + 2c_R + u_L − u_R is 4 − 20.
    #[test]
    fn streams_that_open_a_dry_bed_have_a_star_depth_of_zero() {
        let star = star_depth([[1.0, -10.0], [1.0, 10.0]], 1.0);
        assert_eq!(star.to_bits(), 0.0_f64.to_bits(), "ĥ = {star:e}");
    }

    // Goal: where p = −φ(a) is 0, h* is the smaller depth a and so is h_RR, and ĥ is that depth up
    // to rounding. Method: g = 1 and the depths 1 and 1e4 give c = 1 and 100, and u_R − u_L = 2
    // (100 − 1) = 198 gives p = 0 and h_RR = (2 + 200 − 198)²/16 = 1. The rounding error of 100 is
    // far more than the exact φ(h_RR) = 0, so that the computed one is not positive.
    #[test]
    fn a_wave_that_vanishes_leaves_the_smaller_depth() {
        for sides in [[[1.0, 0.0], [1.0e4, 198.0]], [[1.0e4, -198.0], [1.0, 0.0]]] {
            let star = star_depth(sides, 1.0);
            assert!(star >= 1.0, "{sides:?}: ĥ = {star} is not below h* = 1");
            assert!(star <= 1.0 + 1.0e-12, "{sides:?}: ĥ = {star} is h_RR = 1 up to rounding");
        }
    }

    // Goal: ĥ is at most the bound on h_RR, also where the steps away from the fan take the chord's
    // root past it. Method: depths of 16 units of the smallest `f64`, where a step is a whole unit.
    // g = 2^1000 gives gh = 2^−70 and c = 2^−35, and a collision at u_L − u_R = 2c gives h_RR = (4c
    // + 2c)²/(16g) = 36 units. The division by g is the one operation whose step is not far below a
    // unit, so the bound on h_RR is 37. The chord's root takes three more such steps.
    #[test]
    fn the_star_depth_is_at_most_the_two_rarefaction_depth() {
        let gravity = f64::from_bits((1023 + 1000) << 52);
        let (depth, celerity) = (f64::from_bits(16), f64::from_bits((1023 - 35) << 52));
        let star = star_depth([[depth, celerity], [depth, -celerity]], gravity);
        assert!(star > depth, "ĥ = {star:e}: two shocks are deeper than their states");
        assert!(star <= f64::from_bits(37), "ĥ = {star:e} is at most 37 units");
    }
}
