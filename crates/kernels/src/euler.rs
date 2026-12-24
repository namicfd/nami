//! The Euler equations of gas dynamics with the γ-law equation of state (ADR-0037).
//!
//! The system is ∂U/∂t + ∂F(U)/∂x = 0 along a face normal, with U = (ρ, ρu, ρv, ρw, E) and
//! F = (ρu, ρu² + p, ρuv, ρuw, u(E + p)), where u is the normal velocity and v, w the transverse
//! ones (Toro, *Riemann Solvers and Numerical Methods for Fluid Dynamics*, § 3.1). The primitive
//! state is (ρ, u, v, w, p), and the γ-law gives E = p/(γ − 1) + ½ρ|v|², with |v|² the sum of the
//! three squared velocity components. γ is the one parameter. The face frame permutes the velocity
//! and the momentum, and leaves ρ, p and E as they are.
//!
//! **Admissible states** have ρ > 0 and p > 0, both finite, finite squares of the velocity's
//! components, and a positive, finite square of the sound speed. A larger speed would stop in the
//! assertions of `crate::math`, and a sound speed that rounds to 0 leaves p̂ (below) undefined.
//! Nothing here raises a density or a pressure. The conversions and the bounds check their states
//! with `debug_assert!`, and [`AdmissibleStates::is_admissible`] is for the flag that a loop over a
//! row asserts in every build.
//!
//! **Any permutation of the velocity gives the same bits:** |v|² sums the squares smallest first
//! (ADR-0042, point 4).
//!
//! # The bounds on the fan
//!
//! They are Guermond and Popov's (*Fast estimation from above of the maximum wave speed in the
//! Riemann problem for the Euler equations*, J. Comput. Phys. 321, 2016, 908). With
//! z = (γ − 1)/(2γ) and the sound speed c = √(γp/ρ):
//!
//! - the two-rarefaction pressure p̂ (their equation 4.3) is `(N / D)^(1/z)`, with `N = c_L + c_R −
//!   ½(γ − 1)(u_R − u_L)` and `D = c_L p_L^(−z) + c_R p_R^(−z)`, and 0 where N is not positive,
//!   where the fan opens a vacuum;
//! - the bounds are `λ⁻ = u_L − c_L q_L` and `λ⁺ = u_R + c_R q_R`, where q for a state of pressure
//!   p is `√(1 + (γ + 1)/(2γ) (p̂ − p)₊ / p)`.
//!
//! With the pressure p* between the two outer waves in place of p̂, they are the speeds of those
//! waves (their equations 3.7 and 3.8), and they widen as the pressure grows. For 1 < γ ≤ 5/3, p̂
//! is at least p* (their lemma 4.3), so they bound every wave of the fan. For a larger γ that is
//! false (their remark 4.2), so [`EulerParameters`] refuses one. Common estimates are not such
//! bounds: Davis's and Einfeldt's miss a shock on some data (Toro, Müller and Siviglia, *Bounds
//! for wave speeds in the Riemann problem*, 2020, tables 5 and 6).
//!
//! **Widened.** LLF and HLLE check that the fan holds the range `[u − c, u + c]` of both states
//! (`crate::riemann`). The physical fan need not: where two streams collide fast, `u_R − c_R` lies
//! left of the left shock. So the bounds are `min(λ⁻, u_R − c_R)` and `max(λ⁺, u_L + c_L)`.
//!
//! **Rounding.** The bounds on the waves are proven in exact arithmetic, and hold here only up to
//! rounding: a computed bound can lie inside the speed of a shock. No check sees that: LLF and HLLE
//! compare the fan with the states' own ranges only. At γ = 7/5 and pressures of order 1 the
//! largest shortfall measured against an exact solve is about ten units in the last place, at a
//! weak shock, where p̂ − p* is small. Three things amplify it:
//!
//! - γ near 1: the power 1/z = 2γ/(γ − 1) multiplies the relative error of N / D, there at stronger
//!   shocks too. At γ = 1 + 1e−12 the shortfall can be more than 1e−4 of the speed, and at the
//!   smallest γ above 1 more than a tenth;
//! - N small beside `c_L + c_R`: N is then a small difference of large terms, as where two gases
//!   separate fast and one pressure is far below the other. At γ = 7/5 and a ratio of 1e12 between
//!   the pressures, the shortfall can be more than a hundred units in the last place;
//! - a pressure far from 1: the rounding of the exponents counts in proportion to `|ln p|`. With γ
//!   = 7/5 and pressures of about 1e150, the shortfall can again be more than a hundred units.
//!
//! That the bounds hold both states' ranges is exact: `min` and `max` return one of their
//! arguments, and for a bound's own state the root of a number that is at least 1 rounds to at
//! least 1, so that `c_L q_L` rounds to at least `c_L`.
//!
//! **Overflow.** Where two streams collide fast at a γ near 1, p̂ can be too large for an `f64`,
//! such as at γ = 1.001 for u = ±1000 at ρ = p = 1. Then `math::pow` stops the run, in every build.
//!
//! **Mirror symmetry.** Under (left, right, u) → (right, left, −u) the bounds change places and
//! signs bit for bit, except that a bound of zero may keep the sign of its zero.

use core::ops::{Add, Mul, Sub};

use crate::math;
use crate::math::Power;
use crate::system::{
    AdmissibleStates, Direction, EquationSystem, FaceFrame, Finite, InadmissibleVariable,
    SignalSpeeds, WaveSpeedBounds,
};

/// The Euler equations of gas dynamics with the γ-law equation of state.
#[derive(Clone, Copy, Debug)]
pub struct Euler;

/// The parameters of the Euler equations: the ratio of specific heats γ of the γ-law.
///
/// It is in (1, 5/3], the range for which the bounds on the fan are proven in exact arithmetic.
/// Rounding can break them, and very near 1 by much (module doc, Rounding).
#[derive(Clone, Copy, Debug)]
pub struct EulerParameters {
    /// The ratio γ. Only [`EulerParameters::new`] sets it, so it is in the range.
    gamma: f64,
}

impl EulerParameters {
    /// The largest γ that the parameters accept: the `f64` nearest 5/3, a monatomic gas.
    pub const GAMMA_MAX: f64 = 5.0 / 3.0;

    /// The parameters for the ratio of specific heats `gamma`.
    ///
    /// # Panics
    ///
    /// If `gamma` is not in (1, 5/3]. A caller that reads γ from a user checks it first, with
    /// [`EulerParameters::accepts`].
    #[must_use]
    pub fn new(gamma: f64) -> Self {
        assert!(gamma > 1.0, "gamma must be above 1, got {gamma}");
        assert!(gamma <= Self::GAMMA_MAX, "gamma must be at most 5/3, got {gamma}");
        Self { gamma }
    }

    /// True if `gamma` is in (1, 5/3], so that [`EulerParameters::new`] takes it.
    #[must_use]
    pub fn accepts(gamma: f64) -> bool {
        gamma > 1.0 && gamma <= Self::GAMMA_MAX
    }

    /// The ratio of specific heats γ.
    #[must_use]
    pub fn gamma(self) -> f64 {
        self.gamma
    }
}

/// The conserved state of the Euler equations. As a flux it holds the flux of each variable.
#[derive(Clone, Copy, Debug)]
pub struct EulerConserved {
    /// The mass density ρ.
    pub density: f64,
    /// The momentum density ρ times the velocity: `[x, y, z]` in the global frame, normal first
    /// in a face frame.
    pub momentum: [f64; 3],
    /// The total energy density E, internal and kinetic.
    pub energy: f64,
}

/// The primitive state of the Euler equations.
#[derive(Clone, Copy, Debug)]
pub struct EulerPrimitive {
    /// The mass density ρ.
    pub density: f64,
    /// The velocity: `[x, y, z]` in the global frame, normal first in a face frame.
    pub velocity: [f64; 3],
    /// The pressure p.
    pub pressure: f64,
}

impl EulerPrimitive {
    /// The velocity along the face normal, for a state in the face frame.
    fn velocity_normal(&self) -> f64 {
        let [normal, _, _] = self.velocity;
        debug_assert!(normal.is_finite(), "the normal velocity must be finite");
        normal
    }
}

impl FaceFrame for EulerParameters {
    /// The ratio γ is a scalar, so the face frame leaves the parameters as they are.
    fn to_face_frame(self, _direction: Direction) -> Self {
        self
    }

    /// The ratio γ is a scalar, so the face frame leaves the parameters as they are.
    fn to_global_frame(self, _direction: Direction) -> Self {
        self
    }
}

impl FaceFrame for EulerConserved {
    fn to_face_frame(self, direction: Direction) -> Self {
        Self { momentum: direction.to_face_frame(self.momentum), ..self }
    }

    fn to_global_frame(self, direction: Direction) -> Self {
        Self { momentum: direction.to_global_frame(self.momentum), ..self }
    }
}

impl FaceFrame for EulerPrimitive {
    fn to_face_frame(self, direction: Direction) -> Self {
        Self { velocity: direction.to_face_frame(self.velocity), ..self }
    }

    fn to_global_frame(self, direction: Direction) -> Self {
        Self { velocity: direction.to_global_frame(self.velocity), ..self }
    }
}

impl Finite for EulerConserved {
    fn is_finite(&self) -> bool {
        self.density.is_finite() & all_finite(self.momentum) & self.energy.is_finite()
    }
}

impl Add for EulerConserved {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        let [normal, first, second] = self.momentum;
        let [rhs_normal, rhs_first, rhs_second] = rhs.momentum;
        Self {
            density: self.density + rhs.density,
            momentum: [normal + rhs_normal, first + rhs_first, second + rhs_second],
            energy: self.energy + rhs.energy,
        }
    }
}

impl Sub for EulerConserved {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        let [normal, first, second] = self.momentum;
        let [rhs_normal, rhs_first, rhs_second] = rhs.momentum;
        Self {
            density: self.density - rhs.density,
            momentum: [normal - rhs_normal, first - rhs_first, second - rhs_second],
            energy: self.energy - rhs.energy,
        }
    }
}

impl Mul<f64> for EulerConserved {
    type Output = Self;

    fn mul(self, rhs: f64) -> Self {
        Self {
            density: self.density * rhs,
            momentum: self.momentum.map(|component| component * rhs),
            energy: self.energy * rhs,
        }
    }
}

impl EquationSystem for Euler {
    type Conserved = EulerConserved;
    type Parameters = EulerParameters;
    type Primitive = EulerPrimitive;

    /// The velocity is the momentum over ρ, and p = (γ − 1)(E − ½ρ|v|²).
    fn primitive_from_conserved(
        conserved: EulerConserved,
        parameters: &EulerParameters,
    ) -> EulerPrimitive {
        debug_assert!(conserved.is_finite(), "the conserved Euler state must be finite");
        debug_assert!(conserved.density > 0.0, "the density must be positive");
        let primitive = primitive_unchecked(conserved, *parameters);
        debug_assert!(primitive.pressure > 0.0, "the pressure must be positive");
        debug_assert!(
            Self::is_admissible(primitive, parameters),
            "the primitive Euler state must be admissible",
        );
        primitive
    }

    /// The momentum is ρ times the velocity, and E = p/(γ − 1) + ½ρ|v|².
    fn conserved_from_primitive(
        primitive: EulerPrimitive,
        parameters: &EulerParameters,
    ) -> EulerConserved {
        debug_assert_admissible(primitive, *parameters);
        let EulerPrimitive { density, velocity, pressure } = primitive;
        // The division is by a positive number, since γ > 1.
        let internal = pressure / (parameters.gamma - 1.0);
        let conserved = EulerConserved {
            density,
            momentum: velocity.map(|component| density * component),
            energy: internal + 0.5 * density * speed_squared(velocity),
        };
        debug_assert!(conserved.is_finite(), "the conserved Euler state must be finite");
        conserved
    }

    /// F·n = (ρu, ρu² + p, ρuv, ρuw, u(E + p)).
    fn flux_physical(primitive: EulerPrimitive, parameters: &EulerParameters) -> EulerConserved {
        let EulerPrimitive { density, velocity, pressure } = primitive;
        let [normal, transverse_first, transverse_second] = velocity;
        let energy = Self::conserved_from_primitive(primitive, parameters).energy;
        let mass = density * normal;
        let flux = EulerConserved {
            density: mass,
            momentum: [mass * normal + pressure, mass * transverse_first, mass * transverse_second],
            energy: normal * (energy + pressure),
        };
        debug_assert!(flux.is_finite(), "the Euler flux must be finite");
        flux
    }

    /// The bound is |u| + c, the larger magnitude of the ends of the signal range, bit for bit.
    fn signal_speed_max(primitive: EulerPrimitive, parameters: &EulerParameters) -> f64 {
        debug_assert_admissible(primitive, *parameters);
        primitive.velocity_normal().abs() + sound_speed(primitive, *parameters)
    }
}

impl WaveSpeedBounds for Euler {
    /// Guermond and Popov's bounds on the fan, widened to hold both states' ranges (module doc).
    fn signal_speeds(
        left: EulerPrimitive,
        right: EulerPrimitive,
        parameters: &EulerParameters,
    ) -> SignalSpeeds {
        debug_assert_admissible(left, *parameters);
        debug_assert_admissible(right, *parameters);
        let sound_left = sound_speed(left, *parameters);
        let sound_right = sound_speed(right, *parameters);
        let sides = Sides { left, right, sound_left, sound_right };
        let pressure = pressure_two_rarefactions(sides, *parameters);
        let (normal_left, normal_right) = (left.velocity_normal(), right.velocity_normal());
        let factor_left = shock_factor(left, pressure, *parameters);
        let factor_right = shock_factor(right, pressure, *parameters);
        let fan_lower = normal_left - sound_left * factor_left;
        let fan_upper = normal_right + sound_right * factor_right;
        let lower = math::min(fan_lower, normal_right - sound_right);
        let upper = math::max(fan_upper, normal_left + sound_left);
        debug_assert!(lower <= upper, "the bounds hold both states' ranges, so they are ordered");
        SignalSpeeds { lower, upper }
    }

    /// The characteristic speeds of a state are u − c, u and u + c, so its range is
    /// `[u − c, u + c]`.
    fn signal_range(primitive: EulerPrimitive, parameters: &EulerParameters) -> SignalSpeeds {
        debug_assert_admissible(primitive, *parameters);
        let normal = primitive.velocity_normal();
        let sound = sound_speed(primitive, *parameters);
        SignalSpeeds { lower: normal - sound, upper: normal + sound }
    }
}

impl AdmissibleStates for Euler {
    /// Admissible means ρ > 0 and p > 0, both finite, finite squares of the velocity's components,
    /// and a positive, finite square of the sound speed (module doc). A velocity that is not finite
    /// has a square that is not finite.
    fn is_admissible(primitive: EulerPrimitive, parameters: &EulerParameters) -> bool {
        let EulerPrimitive { density, velocity, pressure } = primitive;
        let sound_squared = sound_speed_squared(primitive, *parameters);
        let density_positive = density > 0.0;
        let pressure_positive = pressure > 0.0;
        let sound_positive = sound_squared > 0.0;
        let positive = density_positive & pressure_positive & sound_positive;
        let finite = density.is_finite() & pressure.is_finite() & sound_squared.is_finite();
        positive & finite & all_finite(squares(velocity))
    }

    /// The first conserved variable that is not finite, else the density if it is not positive,
    /// else the first velocity component whose square is not finite, else the pressure if it is
    /// not positive and finite, else the squared sound speed if it is not.
    ///
    /// The velocity and the pressure are those that the conversion computes, so a state that is
    /// not refused converts to an admissible one, and no state makes this function panic.
    fn inadmissible_variable(
        conserved: EulerConserved,
        parameters: &EulerParameters,
    ) -> Option<InadmissibleVariable> {
        let EulerConserved { density, momentum, energy } = conserved;
        let [along_x, along_y, along_z] = momentum;
        let variables = [
            ("density", density),
            ("x momentum", along_x),
            ("y momentum", along_y),
            ("z momentum", along_z),
            ("energy", energy),
        ];
        let refuse = |(name, value)| InadmissibleVariable { name, value };
        let not_finite = variables.into_iter().find(|(_, value)| !value.is_finite());
        if not_finite.is_some() {
            return not_finite.map(refuse);
        }
        if density <= 0.0 {
            return Some(refuse(("density", density)));
        }
        debug_assert!(density > 0.0, "the velocity divides by a positive density");
        let velocity = momentum.map(|component| component / density);
        let mut components = ["x velocity", "y velocity", "z velocity"].into_iter().zip(velocity);
        let too_fast = components.find(|(_, component)| !(component * component).is_finite());
        if too_fast.is_some() {
            return too_fast.map(refuse);
        }
        let primitive = primitive_unchecked(conserved, *parameters);
        let sound_squared = sound_speed_squared(primitive, *parameters);
        let derived = [("pressure", primitive.pressure), ("squared sound speed", sound_squared)];
        let refused = derived.into_iter().find(|(_, value)| !(value.is_finite() && *value > 0.0));
        refused.map(refuse)
    }
}

/// The states on the two sides of a face and their sound speeds.
#[derive(Clone, Copy)]
struct Sides {
    /// The state on the side the normal points away from.
    left: EulerPrimitive,
    /// The state on the side the normal points to.
    right: EulerPrimitive,
    /// The sound speed of the left state.
    sound_left: f64,
    /// The sound speed of the right state.
    sound_right: f64,
}

/// Asserts in checked builds that a primitive state is admissible, naming the variable.
fn debug_assert_admissible(primitive: EulerPrimitive, parameters: EulerParameters) {
    debug_assert!(primitive.density > 0.0, "the density must be positive");
    debug_assert!(primitive.pressure > 0.0, "the pressure must be positive");
    debug_assert!(
        Euler::is_admissible(primitive, &parameters),
        "the primitive Euler state must be admissible",
    );
}

/// True if the three components of a vector are finite, without a branch.
fn all_finite(vector: [f64; 3]) -> bool {
    let [first, second, third] = vector.map(f64::is_finite);
    first & second & third
}

/// The primitive variables of a conserved state, with no check of the result, so that
/// [`AdmissibleStates::inadmissible_variable`] can look at a state that is not admissible.
fn primitive_unchecked(conserved: EulerConserved, parameters: EulerParameters) -> EulerPrimitive {
    let EulerConserved { density, momentum, energy } = conserved;
    let velocity = momentum.map(|component| component / density);
    let kinetic = 0.5 * density * speed_squared(velocity);
    EulerPrimitive { density, velocity, pressure: (parameters.gamma - 1.0) * (energy - kinetic) }
}

/// The squares of the three components of a velocity.
fn squares(velocity: [f64; 3]) -> [f64; 3] {
    velocity.map(|component| component * component)
}

/// The square |v|² of the speed: the sum of the three squared components, smallest first, so that
/// every permutation of the velocity gives the same bits (ADR-0042, point 4).
fn speed_squared(velocity: [f64; 3]) -> f64 {
    let [first, second, third] = squares(velocity);
    let (lower, upper) = (math::min(first, second), math::max(first, second));
    let smallest = math::min(lower, third);
    let middle = math::max(lower, math::min(upper, third));
    let largest = math::max(upper, third);
    debug_assert!(smallest <= middle, "the squares are summed smallest first");
    debug_assert!(middle <= largest, "the squares are summed largest last");
    (smallest + middle) + largest
}

/// The square γp/ρ of the sound speed of a state. It checks nothing, so that the admissibility of
/// any state can be computed from it.
fn sound_speed_squared(primitive: EulerPrimitive, parameters: EulerParameters) -> f64 {
    parameters.gamma * primitive.pressure / primitive.density
}

/// The sound speed c = √(γp/ρ) of a state.
fn sound_speed(primitive: EulerPrimitive, parameters: EulerParameters) -> f64 {
    debug_assert!(primitive.density > 0.0, "the sound speed divides by a positive density");
    let sound = math::sqrt(sound_speed_squared(primitive, parameters));
    debug_assert!(sound >= 0.0, "a sound speed is not negative");
    sound
}

/// The two-rarefaction pressure p̂ of the Riemann problem between the `sides`, at least the star
/// pressure for γ in (1, 5/3], and 0 where the fan opens a vacuum (module doc).
fn pressure_two_rarefactions(sides: Sides, parameters: EulerParameters) -> f64 {
    let Sides { left, right, sound_left, sound_right } = sides;
    let gamma = parameters.gamma;
    let exponent = (gamma - 1.0) / (2.0 * gamma);
    let velocity_jump = right.velocity_normal() - left.velocity_normal();
    let numerator = (sound_left + sound_right) - 0.5 * (gamma - 1.0) * velocity_jump;
    let weight_left = sound_left * math::pow(Power { base: left.pressure, exponent: -exponent });
    let weight_right = sound_right * math::pow(Power { base: right.pressure, exponent: -exponent });
    let denominator = weight_left + weight_right;
    debug_assert!(denominator > 0.0, "the weights of the two-rarefaction pressure are positive");
    let ratio = numerator / denominator;
    let pressure = if ratio > 0.0 {
        math::pow(Power { base: ratio, exponent: 2.0 * gamma / (gamma - 1.0) })
    } else {
        0.0
    };
    debug_assert!(pressure >= 0.0, "the two-rarefaction pressure is not negative");
    pressure
}

/// The factor √(1 + (γ + 1)/(2γ) (p̂ − p)₊ / p): how much faster than sound the outer wave into
/// the state `ahead`, of pressure p, can move when the pressure behind it is at most
/// `pressure_behind`, p̂. It is 1 for a rarefaction, whose head moves at the sound speed.
fn shock_factor(ahead: EulerPrimitive, pressure_behind: f64, parameters: EulerParameters) -> f64 {
    let gamma = parameters.gamma;
    debug_assert!(ahead.pressure > 0.0, "the factor divides by a positive pressure");
    let excess = math::max(pressure_behind - ahead.pressure, 0.0);
    let factor = math::sqrt(1.0 + (gamma + 1.0) * excess / (2.0 * gamma * ahead.pressure));
    debug_assert!(factor >= 1.0, "no outer wave is slower than sound relative to its state");
    factor
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;

    use super::{
        Euler, EulerConserved, EulerParameters, EulerPrimitive, Sides, pressure_two_rarefactions,
        sound_speed,
    };
    use crate::math;
    use crate::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
    use crate::system::{
        AdmissibleStates, Direction, EquationSystem, FaceFrame, SignalSpeeds, WaveSpeedBounds,
    };

    /// The ratio γ of Toro's tests, that of a diatomic gas.
    const DIATOMIC: f64 = 7.0 / 5.0;

    /// The data of Toro's tests 1 to 5 (*Riemann Solvers and Numerical Methods for Fluid
    /// Dynamics*, table 4.1): (ρ, u, p) on the left and on the right. Test 1 is Sod's.
    const TORO: [[[f64; 3]; 2]; 5] = [
        [[1.0, 0.0, 1.0], [0.125, 0.0, 0.1]],
        [[1.0, -2.0, 0.4], [1.0, 2.0, 0.4]],
        [[1.0, 0.0, 1000.0], [1.0, 0.0, 0.01]],
        [[1.0, 0.0, 0.01], [1.0, 0.0, 100.0]],
        [[5.999_24, 19.5975, 460.894], [5.992_42, -6.196_33, 46.0950]],
    ];

    /// The state of density ρ, normal velocity u and pressure p, with no transverse velocity.
    fn normal_state([density, normal, pressure]: [f64; 3]) -> EulerPrimitive {
        EulerPrimitive { density, velocity: [normal, 0.0, 0.0], pressure }
    }

    /// The bounds on the fan between two states given as (ρ, u, p).
    fn bounds([left, right]: [[f64; 3]; 2], gamma: f64) -> SignalSpeeds {
        let parameters = EulerParameters::new(gamma);
        Euler::signal_speeds(normal_state(left), normal_state(right), &parameters)
    }

    /// The bits of a primitive state, in variable order.
    fn primitive_bits(state: EulerPrimitive) -> [u64; 5] {
        let [along_x, along_y, along_z] = state.velocity;
        [state.density, along_x, along_y, along_z, state.pressure].map(f64::to_bits)
    }

    /// The values of a conserved state or a flux, in variable order.
    fn values(state: EulerConserved) -> [f64; 5] {
        let [along_x, along_y, along_z] = state.momentum;
        [state.density, along_x, along_y, along_z, state.energy]
    }

    /// The bits of a conserved state or a flux, in variable order.
    fn conserved_bits(state: EulerConserved) -> [u64; 5] {
        values(state).map(f64::to_bits)
    }

    // Goal: the conversions undo each other bit for bit, both ways, on states whose conversions
    // are exact, and give the conserved state computed by hand: with γ = 3/2, E = 2p + ½ρ|v|².
    // Method: ρ = 2, v = (1, −3, ½), p = 3 give |v|² = 41/4 and E = 6 + 41/4 = 65/4; ρ = ½,
    // v = (−4, 0, 2), p = ¼ give |v|² = 20 and E = ½ + 5; ρ = 3/2, v = 0, p = 1 give E = 2.
    #[test]
    fn the_conversions_round_trip_on_dyadic_states() {
        let parameters = EulerParameters::new(1.5);
        let cases = [
            ((2.0, [1.0, -3.0, 0.5], 3.0), [2.0, 2.0, -6.0, 1.0, 16.25]),
            ((0.5, [-4.0, 0.0, 2.0], 0.25), [0.5, -2.0, 0.0, 1.0, 5.5]),
            ((1.5, [0.0, 0.0, 0.0], 1.0), [1.5, 0.0, 0.0, 0.0, 2.0]),
        ];
        for ((density, velocity, pressure), expected) in cases {
            let primitive = EulerPrimitive { density, velocity, pressure };
            let conserved = Euler::conserved_from_primitive(primitive, &parameters);
            assert_eq!(conserved_bits(conserved), expected.map(f64::to_bits), "{primitive:?}");
            let back = Euler::primitive_from_conserved(conserved, &parameters);
            assert_eq!(primitive_bits(back), primitive_bits(primitive), "{primitive:?} and back");
            let again = Euler::conserved_from_primitive(back, &parameters);
            assert_eq!(conserved_bits(again), conserved_bits(conserved), "{conserved:?} and back");
        }
    }

    // Goal: |v|² is summed in an order that no permutation of the velocity changes, so the energy
    // of a primitive state and the pressure of a conserved one keep their bits. Method: all six
    // permutations of three components for which the sum of the squares in the order they come
    // gives other bits of the energy or the pressure for some permutation, which the test checks,
    // so that such a sum fails.
    #[test]
    fn the_kinetic_energy_is_the_same_for_every_permutation_of_the_velocity() {
        let parameters = EulerParameters::new(DIATOMIC);
        for [first, second, third] in [[0.1, 0.6, 1.1], [0.1, -0.9, 1.7], [1.2, 0.1, -1.6]] {
            let permutations = [
                [first, second, third],
                [first, third, second],
                [second, first, third],
                [second, third, first],
                [third, first, second],
                [third, second, first],
            ];
            let energies = permutations.map(|velocity| {
                let primitive = EulerPrimitive { density: 0.7, velocity, pressure: 0.3 };
                Euler::conserved_from_primitive(primitive, &parameters).energy.to_bits()
            });
            let pressures = permutations.map(|momentum| {
                let conserved = EulerConserved { density: 0.7, momentum, energy: 5.0 };
                Euler::primitive_from_conserved(conserved, &parameters).pressure.to_bits()
            });
            let unordered = permutations.map(|[one, two, three]| {
                let sum: f64 = one * one + two * two + three * three;
                (0.3 / (DIATOMIC - 1.0) + 0.5 * 0.7 * sum).to_bits()
            });
            let case = format!("{first}, {second}, {third}");
            assert_eq!(energies, [energies[0]; 6], "{case}: the energy");
            assert_eq!(pressures, [pressures[0]; 6], "{case}: the pressure");
            assert_ne!(unordered, [unordered[0]; 6], "{case}: the order must matter");
        }
    }

    // Goal: the flux along every face normal is (ρu, ρu² + p, ρuv, ρuw, u(E + p)) with u the
    // component along that normal and v, w the transverse ones in cyclic order, by hand, bit for
    // bit. Method: γ = 3/2 and the state ρ = 2, velocity (1, −3, ½), p = 3 in the global frame,
    // whose E is 65/4 (the round trip's first case), so E + p = 77/4 and every product is exact.
    #[test]
    fn the_flux_matches_hand_computed_values_along_every_normal() {
        let parameters = EulerParameters::new(1.5);
        let state = EulerPrimitive { density: 2.0, velocity: [1.0, -3.0, 0.5], pressure: 3.0 };
        let expected = [
            [2.0, 5.0, -6.0, 1.0, 19.25],
            [-6.0, 21.0, -3.0, -6.0, -57.75],
            [1.0, 3.5, 1.0, -3.0, 9.625],
        ];
        for (direction, flux) in Direction::ALL.into_iter().zip(expected) {
            let face = parameters.to_face_frame(direction);
            let computed = Euler::flux_physical(state.to_face_frame(direction), &face);
            assert_eq!(conserved_bits(computed), flux.map(f64::to_bits), "{direction:?}");
        }
        // In the global frame the y face's flux of the momentum is ρ(−3)(1, −3, ½) + (0, p, 0).
        let along_y = Euler::flux_physical(state.to_face_frame(Direction::AlongY), &parameters);
        let global = along_y.to_global_frame(Direction::AlongY);
        let momentum = global.momentum.map(f64::to_bits);
        assert_eq!(momentum, [-6.0_f64, 21.0, -3.0].map(f64::to_bits), "back in the global frame");
    }

    // Goal: the face frame permutes the momentum and the velocity, normal first and the transverse
    // components in cyclic order, and leaves the scalars and the parameters; the way back undoes
    // it. Method: vectors with distinct components, against permutations written out by hand.
    #[test]
    fn the_face_frame_permutes_the_vectors_and_leaves_the_scalars() {
        let permuted = [[2.0, 3.0, 5.0], [3.0, 5.0, 2.0], [5.0, 2.0, 3.0]];
        let vector = [2.0, 3.0, 5.0];
        let conserved = EulerConserved { density: 7.0, momentum: vector, energy: 11.0 };
        let primitive = EulerPrimitive { density: 7.0, velocity: vector, pressure: 11.0 };
        let parameters = EulerParameters::new(1.5);
        for (direction, [normal, first, second]) in Direction::ALL.into_iter().zip(permuted) {
            let expected = [7.0, normal, first, second, 11.0].map(f64::to_bits);
            let conserved_face = conserved.to_face_frame(direction);
            let primitive_face = primitive.to_face_frame(direction);
            assert_eq!(conserved_bits(conserved_face), expected, "{direction:?}: conserved");
            assert_eq!(primitive_bits(primitive_face), expected, "{direction:?}: primitive");
            let conserved_back = conserved_face.to_global_frame(direction);
            let primitive_back = primitive_face.to_global_frame(direction);
            assert_eq!(conserved_bits(conserved_back), conserved_bits(conserved), "{direction:?}");
            assert_eq!(primitive_bits(primitive_back), primitive_bits(primitive), "{direction:?}");
            let gammas =
                [parameters.to_face_frame(direction), parameters.to_global_frame(direction)];
            assert_eq!(gammas.map(|kept| kept.gamma().to_bits()), [1.5_f64.to_bits(); 2], "γ");
        }
    }

    // Goal: the range of a state is [u − c, u + c], and the bound on its signal speed |u| + c, bit
    // for bit, for a normal velocity of either sign, below and above the sound speed, whatever the
    // transverse velocity. Method: γ = 3/2, ρ = 3/2 and p = 4 give c = √4 = 2 by hand.
    #[test]
    fn the_signal_range_is_u_minus_c_to_u_plus_c() {
        let parameters = EulerParameters::new(1.5);
        let cases = [
            (0.0, -2.0, 2.0, 2.0),
            (0.5, -1.5, 2.5, 2.5),
            (-0.5, -2.5, 1.5, 2.5),
            (5.0, 3.0, 7.0, 7.0),
            (-5.0, -7.0, -3.0, 7.0),
        ];
        for (normal, lower, upper, magnitude) in cases {
            let state =
                EulerPrimitive { density: 1.5, velocity: [normal, 9.0, -11.0], pressure: 4.0 };
            let range = Euler::signal_range(state, &parameters);
            assert_eq!(range.lower.to_bits(), f64::to_bits(lower), "u − c at u = {normal}");
            assert_eq!(range.upper.to_bits(), f64::to_bits(upper), "u + c at u = {normal}");
            let bound = Euler::signal_speed_max(state, &parameters);
            assert_eq!(bound.to_bits(), f64::to_bits(magnitude), "|u| + c at u = {normal}");
        }
    }

    // Goal: the bounds hold the outer waves of Toro's five tests. Method: the waves' speeds by
    // hand from the star pressures p* that Toro prints (table 4.3): 0.30313, 0.00189, 460.894,
    // 46.0950 and 1691.64. The outer wave into a state K, on the left with − and on the right with
    // +, moves at u_K ∓ c_K if it is a rarefaction, p* ≤ p_K, and otherwise at
    // u_K ∓ c_K √((γ + 1)/(2γ) p*/p_K + (γ − 1)/(2γ)). Each speed below is rounded to five decimals
    // toward the inside of the fan.
    #[test]
    fn the_fan_bounds_hold_the_wave_speeds_of_toros_tests() {
        let outer = [
            (-1.183_21, 1.752_15),
            (-2.748_33, 2.748_33),
            (-37.416_57, 23.517_53),
            (-7.437_47, 11.832_15),
            (0.789_64, 12.250_74),
        ];
        for (test, (first, last)) in TORO.into_iter().zip(outer) {
            let speeds = bounds(test, DIATOMIC);
            assert!(speeds.lower <= first, "{test:?}: {} bounds {first}", speeds.lower);
            assert!(speeds.upper >= last, "{test:?}: {} bounds {last}", speeds.upper);
        }
    }

    // Goal: p̂ and the bounds are the published ones. Method: compare the digits that the papers
    // print. For Toro's test 4, Guermond and Popov print p̂ = 82.98306927558072 (§ 5.1, case 1,
    // the first upper bound on p*), which is compared to ten decimals. For Sod, Toro, Müller and
    // Siviglia print the bounds −1.1832 and 1.7621 (tables 5 and 6, test 2, column GP), beside the
    // shock's speed 1.7522, which Davis's and Einfeldt's estimates miss.
    //
    // Their larger bounds are not compared: they print 33.5742 and 716.2437 for tests 3 and 6, and
    // the formula gives 33.574257 and 716.243478 in 60-digit arithmetic.
    #[test]
    fn the_fan_bounds_match_the_published_digits() {
        let parameters = EulerParameters::new(DIATOMIC);
        let [left, right] = TORO[3].map(normal_state);
        let sound_left = sound_speed(left, parameters);
        let sound_right = sound_speed(right, parameters);
        let sides = Sides { left, right, sound_left, sound_right };
        let pressure = pressure_two_rarefactions(sides, parameters);
        assert_eq!(format!("{pressure:.10}"), "82.9830692756", "p̂ of Toro's test 4");
        let sod = bounds(TORO[0], DIATOMIC);
        assert_eq!(format!("{:.4}", sod.lower), "-1.1832", "Sod's lower bound");
        assert_eq!(format!("{:.4}", sod.upper), "1.7621", "Sod's upper bound");
    }

    // Goal: the formula of the bounds, by hand, bit for bit, where neither bound is widened, and
    // where the fan opens a vacuum. Method: γ = 3/2, so that 1/z = 6, and p = 1 on both sides, so
    // that p^(−z) = 1; ρ_L = 3/2 and ρ_R = 3/8 give c_L = 1 and c_R = 2.
    // - u = ±18: p̂ = ((3 + ¼ · 36)/3)⁶ = 4⁶ = 4096, and the factor is √(1 + 5/6 · 4095) = √3413.5,
    //   so the bounds are 18 − √3413.5 and −18 + 2√3413.5.
    // - u = ∓6: the numerator 3 − ¼ · 12 is 0, where the vacuum starts, and at u = ∓7 it is
    //   negative. p̂ is 0, and the bounds are the heads of the rarefactions, u_L − 1 and u_R + 2.
    #[test]
    fn the_fan_bounds_match_hand_computed_values() {
        let root = math::sqrt(3413.5);
        let cases = [(18.0, 18.0 - root, -18.0 + 2.0 * root), (-6.0, -7.0, 8.0), (-7.0, -8.0, 9.0)];
        for (normal, lower, upper) in cases {
            let speeds = bounds([[1.5, normal, 1.0], [0.375, -normal, 1.0]], 1.5);
            assert_eq!(speeds.lower.to_bits(), f64::to_bits(lower), "lower, u_L = {normal}");
            assert_eq!(speeds.upper.to_bits(), f64::to_bits(upper), "upper, u_L = {normal}");
        }
    }

    // Goal: the bounds hold the signal range of both states, bit for bit, as LLF and HLLE check,
    // on Toro's tests both ways round, on equal states, where p̂ is p up to rounding, and on
    // streams that collide fast. There, as in Toro's test 5, the physical fan does not hold the
    // ranges, and the bounds are the opposite states' u_R − c_R and u_L + c_L.
    #[test]
    fn the_fan_bounds_hold_both_states_ranges() {
        let parameters = EulerParameters::new(DIATOMIC);
        let equal = [[0.3, 0.7, 1.1], [0.3, 0.7, 1.1]];
        let collision = [[1.0, 3.0, 1.0], [1.0, -3.0, 1.0]];
        let reversed = TORO.map(|[left, right]| [right, left]);
        let all = TORO.into_iter().chain(reversed).chain([equal, collision]);
        for [left, right] in all {
            let speeds = bounds([left, right], DIATOMIC);
            for state in [left, right] {
                let range = Euler::signal_range(normal_state(state), &parameters);
                assert!(speeds.lower <= range.lower, "{left:?}, {right:?}: {state:?}, lower");
                assert!(speeds.upper >= range.upper, "{left:?}, {right:?}: {state:?}, upper");
            }
        }
        for [left, right] in [TORO[4], collision] {
            let speeds = bounds([left, right], DIATOMIC);
            let range_left = Euler::signal_range(normal_state(left), &parameters);
            let range_right = Euler::signal_range(normal_state(right), &parameters);
            assert_eq!(speeds.lower.to_bits(), range_right.lower.to_bits(), "u_R − c_R");
            assert_eq!(speeds.upper.to_bits(), range_left.upper.to_bits(), "u_L + c_L");
        }
    }

    /// The mirror image of a state: its normal velocity negated.
    fn mirrored(state: EulerPrimitive) -> EulerPrimitive {
        let [normal, first, second] = state.velocity;
        EulerPrimitive { velocity: [-normal, first, second], ..state }
    }

    // Goal: reflecting the problem swaps the states and negates u, and the bounds change places
    // and signs bit for bit. The data round, and none gives a bound of zero. The code's sum
    // `(c_L + c_R) − ½(γ − 1)(u_R − u_L)` is symmetric, and `c_L + (c_R − ½(γ − 1)(u_R − u_L))` is
    // not: at γ = 7/5 each of the first two pairs of `others` fails with it.
    #[test]
    fn the_fan_bounds_are_mirror_symmetric_bitwise() {
        let others = [
            [[1.4, -0.4, 1.5], [0.4, -0.6, 0.2]],
            [[0.2, 0.8, 1.2], [0.8, -0.2, 0.3]],
            [[0.3, 0.7, 1.1], [0.9, -0.4, 0.2]],
            [[1.3, 0.1, 0.6], [1.1, 0.3, 0.7]],
            [[0.01, 0.0, 0.01], [1000.0, 0.0, 1000.0]],
        ];
        for gamma in [1.1, DIATOMIC, EulerParameters::GAMMA_MAX] {
            let parameters = EulerParameters::new(gamma);
            for [left, right] in TORO.into_iter().chain(others) {
                let (left_state, right_state) = (normal_state(left), normal_state(right));
                let direct = Euler::signal_speeds(left_state, right_state, &parameters);
                let image =
                    Euler::signal_speeds(mirrored(right_state), mirrored(left_state), &parameters);
                let case = format!("γ = {gamma}: {left:?}, {right:?}");
                assert_eq!(direct.lower.to_bits(), (-image.upper).to_bits(), "{case}, lower");
                assert_eq!(direct.upper.to_bits(), (-image.lower).to_bits(), "{case}, upper");
            }
        }
    }

    // Goal: a state is admissible only with a positive density and a positive pressure, and
    // finite, as a primitive state and as a conserved one, and the refusal of a conserved state
    // names the variable and its value. Method: γ = 3/2 and dyadic states, so that the pressure
    // ½(E − ½ρ|v|²) is exact: at ρ = 2 and momentum (2, 0, 0) the kinetic energy is 1.
    #[test]
    fn a_non_positive_density_or_pressure_is_not_admissible() {
        let parameters = EulerParameters::new(1.5);
        let (nan, infinity, tiny) = (f64::NAN, f64::INFINITY, f64::from_bits(1));
        for state in [[1.0, -3.0, 1.0], [tiny, 0.0, tiny], [f64::MAX, 0.0, 1.0]] {
            assert!(Euler::is_admissible(normal_state(state), &parameters), "{state:?}");
        }
        for wrong in [0.0, -0.0, -tiny, -1.0, nan, infinity, -infinity] {
            for state in [[wrong, 0.0, 1.0], [1.0, 0.0, wrong], [wrong, 0.0, wrong]] {
                assert!(!Euler::is_admissible(normal_state(state), &parameters), "{state:?}");
            }
        }
        for velocity in [[nan, 0.0, 0.0], [0.0, infinity, 0.0], [0.0, 0.0, nan]] {
            let state = EulerPrimitive { density: 1.0, velocity, pressure: 1.0 };
            assert!(!Euler::is_admissible(state, &parameters), "{velocity:?}");
        }
        let refused = |[density, normal, energy]: [f64; 3]| {
            let momentum = [normal, 0.0, 0.0];
            let state = EulerConserved { density, momentum, energy };
            Euler::inadmissible_variable(state, &parameters)
        };
        assert!(refused([2.0, 2.0, 1.5]).is_none(), "the pressure ¼ is admissible");
        let cases = [
            ([2.0, 2.0, 1.0], "pressure", 0.0),
            ([2.0, 2.0, 0.5], "pressure", -0.25),
            ([0.0, 2.0, 1.0], "density", 0.0),
            ([-2.0, 2.0, 1.0], "density", -2.0),
            ([nan, 2.0, 1.0], "density", nan),
            ([2.0, infinity, 1.0], "x momentum", infinity),
            ([2.0, 2.0, nan], "energy", nan),
        ];
        for (state, name, value) in cases {
            let variable = refused(state).expect("the state is not admissible");
            assert_eq!(variable.name, name, "{state:?}: the variable");
            assert_eq!(variable.value.to_bits(), f64::to_bits(value), "{state:?}: its value");
        }
    }

    // Goal: a finite state whose squared speeds overflow, or whose squared sound speed underflows
    // to 0, is refused with the name of the variable, and is not admissible, instead of panicking
    // in `crate::math`. A state just inside is not refused, and it converts and has a finite signal
    // speed. Method: γ = 3/2. The square of 1e200 overflows, 1/1e−310 is an infinite velocity,
    // three squares of 1.2e154 are each finite and their sum is not, so p is −∞, and E = 2 at the
    // smallest density gives p = 1 and an infinite γp/ρ. At ρ = 1e10 and E = 2e−320, p is 1e−320
    // and γp/ρ is below the smallest `f64`.
    #[test]
    fn a_state_whose_squared_speeds_leave_the_range_is_refused_without_a_panic() {
        let parameters = EulerParameters::new(1.5);
        let (infinity, tiny) = (f64::INFINITY, f64::from_bits(1));
        let cases = [
            (1.0, [1.0e200, 0.0, 0.0], 1.0, "x velocity", 1.0e200),
            (1.0, [0.0, -1.0e200, 0.0], 1.0, "y velocity", -1.0e200),
            (1.0e-310, [0.0, 0.0, 1.0], 1.0, "z velocity", infinity),
            (1.0, [1.2e154, 1.2e154, 1.2e154], 1.0, "pressure", -infinity),
            (tiny, [0.0, 0.0, 0.0], 2.0, "squared sound speed", infinity),
            (1.0e10, [0.0, 0.0, 0.0], 2.0e-320, "squared sound speed", 0.0),
        ];
        for (density, momentum, energy, name, value) in cases {
            let state = EulerConserved { density, momentum, energy };
            let refused = Euler::inadmissible_variable(state, &parameters)
                .expect("a state whose squared speeds leave the range is refused");
            assert_eq!(refused.name, name, "{state:?}: the variable");
            assert_eq!(refused.value.to_bits(), f64::to_bits(value), "{state:?}: its value");
        }
        let wrong_states =
            [[1.0, 1.0e200, 1.0], [1.0, -1.0e200, 1.0], [tiny, 0.0, 1.0], [1.0e10, 0.0, 1.0e-320]];
        for wrong in wrong_states {
            assert!(!Euler::is_admissible(normal_state(wrong), &parameters), "{wrong:?}");
        }
        for (density, normal, energy) in [(1.0, 1.0e154, 1.0e308), (1.0e-300, 0.0, 1.0e7)] {
            let state = EulerConserved { density, momentum: [normal, 0.0, 0.0], energy };
            let refused = Euler::inadmissible_variable(state, &parameters);
            assert!(refused.is_none(), "{state:?} is not refused: {refused:?}");
            let primitive = Euler::primitive_from_conserved(state, &parameters);
            assert!(Euler::is_admissible(primitive, &parameters), "{primitive:?}");
            assert!(Euler::signal_speed_max(primitive, &parameters).is_finite(), "{primitive:?}");
        }
    }

    // Goal: the parameters take every γ in (1, 5/3], both ends of the range as `f64` has it
    // included, and refuse the nearest γ outside each end, a γ far outside, and one that is not
    // finite; and `accepts` says the same.
    #[test]
    fn the_parameters_refuse_a_gamma_outside_one_to_five_thirds() {
        for gamma in [1.0_f64.next_up(), 1.1, DIATOMIC, 5.0 / 3.0] {
            assert!(EulerParameters::accepts(gamma), "{gamma} is accepted");
            let parameters = EulerParameters::new(gamma);
            assert_eq!(parameters.gamma().to_bits(), gamma.to_bits(), "γ is kept as it is");
        }
        let above = (5.0_f64 / 3.0).next_up();
        for gamma in [1.0, above, 2.0, 0.0, -DIATOMIC, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!EulerParameters::accepts(gamma), "{gamma} is not accepted");
            let refused = catch_unwind(|| EulerParameters::new(gamma));
            assert!(refused.is_err(), "{gamma} is refused");
        }
    }

    /// The LLF and the HLLE flux between two states, whose flags must be true.
    fn llf_and_hlle([left, right]: [EulerPrimitive; 2], gamma: f64) -> [EulerConserved; 2] {
        let parameters = EulerParameters::new(gamma);
        let llf = <LocalLaxFriedrichs as RiemannSolver<Euler>>::flux(left, right, &parameters);
        let hlle = <Hlle as RiemannSolver<Euler>>::flux(left, right, &parameters);
        assert!(llf.checks_pass, "{left:?}, {right:?}: LLF's checks on the fan");
        assert!(hlle.checks_pass, "{left:?}, {right:?}: HLLE's checks on the fan");
        [llf.flux, hlle.flux]
    }

    // Goal: M0's LLF and M0b's HLLE on Sod's states give the fluxes computed by hand, bit for bit.
    // Method: both gases are at rest, so f = (0, p, 0, 0, 0) and U = (ρ, 0, 0, 0, p/(γ − 1)). With
    // the bounds b⁻ = −c_L and b⁺ = c_R √(1 + (γ + 1)/(2γ) (p̂ − p_R)/p_R), which is 1.7620896…:
    // - LLF: ½ b⁺ (ρ_L − ρ_R), ½ (p_L + p_R) and ½ b⁺ (E_L − E_R) for mass, momentum and energy;
    // - HLLE: b⁺ b⁻ (ρ_R − ρ_L)/(b⁺ − b⁻), (b⁺ p_L − b⁻ p_R)/(b⁺ − b⁻) and b⁺ b⁻ (E_R − E_L)/(b⁺ −
    //   b⁻).
    //
    // The values below are these formulas in 60-digit decimal arithmetic, for γ and p_R as `f64`
    // stores 7/5 and 1/10, rounded once to the nearest `f64`.
    #[test]
    fn llf_and_hlle_match_hand_computed_values_on_sod() {
        let [llf, hlle] = llf_and_hlle(TORO[0].map(normal_state), DIATOMIC);
        let llf_by_hand = [0.770_914_206_158_649_9, 0.55, 0.0, 0.0, 1.982_350_815_836_528_6];
        assert_eq!(conserved_bits(llf), llf_by_hand.map(f64::to_bits), "LLF");
        let hlle_by_hand =
            [0.619_397_864_172_094, 0.638_443_504_282_652_5, 0.0, 0.0, 1.592_737_365_013_956_2];
        assert_eq!(conserved_bits(hlle), hlle_by_hand.map(f64::to_bits), "HLLE");
    }

    // Goal: LLF and HLLE on the mirrored problem give the mirrored flux bit for bit: the fluxes of
    // the mass, the transverse momentum and the energy change sign, and that of the normal momentum
    // keeps it. The data are Toro's but for test 2, whose mass flux is 0, where only the sign of
    // the zero differs. The transverse velocities differ on the two sides, so no other flux is 0.
    #[test]
    fn llf_and_hlle_are_mirror_symmetric_bitwise() {
        for test in [TORO[0], TORO[2], TORO[3], TORO[4]] {
            let [state_left, state_right] = test.map(normal_state);
            let [normal_left, _, _] = state_left.velocity;
            let [normal_right, _, _] = state_right.velocity;
            let left = EulerPrimitive { velocity: [normal_left, 0.3, -0.7], ..state_left };
            let right = EulerPrimitive { velocity: [normal_right, -1.1, 0.2], ..state_right };
            let direct = llf_and_hlle([left, right], DIATOMIC);
            let image = llf_and_hlle([mirrored(right), mirrored(left)], DIATOMIC);
            for (flux, reflected) in direct.into_iter().zip(image) {
                let [mass, normal, first, second, energy] = values(reflected);
                let expected = [-mass, normal, -first, -second, -energy].map(f64::to_bits);
                assert_eq!(conserved_bits(flux), expected, "{test:?}");
            }
        }
    }
}
