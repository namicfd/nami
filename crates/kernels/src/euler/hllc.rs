//! The HLLC flux for the Euler equations (Toro, Spruce and Speares 1994; Toro, *Riemann Solvers and
//! Numerical Methods for Fluid Dynamics*, chapter 10; Batten et al. 1997).
//!
//! HLLC puts the contact back into HLLE's fan. Two outer waves of speeds `S_L` and `S_R`, the
//! bounds on the fan of [`crate::euler`], and a contact of speed `S*` between them separate four
//! states: the left state, a star state on each side of the contact, and the right state. For the
//! side K = L, R, with u the normal velocity:
//!
//! - `m_K = ρ_K (S_K − u_K)` is the mass that the outer wave sweeps up, negative on the left;
//! - `S* = (p_R − p_L + m_L u_L − m_R u_R) / (m_L − m_R)`;
//! - the star state is `ρ*_K (1, S*, v_K, w_K, E_K/ρ_K + (S* − u_K)(S* + p_K/m_K))`, with `ρ*_K =
//!   ρ_K (S_K − u_K)/(S_K − S*)`: the transverse velocities jump only at the contact;
//! - the flux of the star state is `F_K + S_K (U*_K − U_K)`.
//!
//! The flux at the face is that of the state that holds the face: `F_L` where `S_L ≥ 0`, `F_R`
//! where `S_R ≤ 0`, and between them the left star flux where `S* > 0` and the right one where
//! `S* < 0`. **At `S* = 0`** the two star fluxes are equal in exact arithmetic but round
//! differently, and the flux is their average, so that no side is preferred.
//!
//! **Contacts.** On an isolated contact or shear `S*` is u and the star states are the face
//! states, so the flux is the exact one where the wave stands still and the upwind one where it
//! moves. That is exact arithmetic: here it holds up to rounding. It holds bit for bit where the
//! whole fan has passed the face, and on data whose star states come out equal to the face states,
//! such as a stationary contact between densities that are powers of two.
//!
//! **Mirror symmetry.** Under (left, right, u) → (right, left, −u) the fluxes of the mass, the
//! transverse momentum and the energy change sign, and that of the normal momentum stays, bit for
//! bit, except that a flux of zero may keep the sign of its zero.
//!
//! # The checks
//!
//! The solver folds five checks into its flag (`crate::riemann`): both face states are
//! admissible, `S_L ≤ S* ≤ S_R`, both star densities are positive and finite, `m_L − m_R` is
//! finite, and the flux is finite. The fourth is there because `S*` divides by that difference:
//! where it overflows, `S*` rounds to 0, which can lie inside the fan and give a wrong, finite
//! flux. In exact arithmetic the first three hold for every two admissible states, with `S*`
//! strictly inside the fan. The bounds hold both states' ranges, so `u_L − S_L ≥ c_L`, `S_R − u_R ≥
//! c_R` and `u_R − S_L ≥ c_R`. With `ρc² = γp` that gives
//! `S* − S_L = (p_L − p_R + ρ_L (u_L − S_L)² + ρ_R (S_R − u_R)(u_R − S_L)) / (m_R − m_L)
//! ≥ ((1 + γ) p_L + (γ − 1) p_R) / (m_R − m_L) > 0`, and the mirror image gives `S_R − S* > 0`.
//!
//! So a false flag means a wrong bound, a state that is not admissible, a flux too large for an
//! `f64`, or a fan that rounding or overflow loses, such as one whose sound speeds are about 1e−16
//! of the velocity, or one whose star density or `m_L − m_R` is too large for an `f64`. It is false
//! too where Euler has no finite bounds on the fan ([`SignalSpeeds::UNBOUNDED`]), as LLF's and
//! HLLE's are (`crate::riemann`).

use crate::euler::{Euler, EulerConserved, EulerParameters, EulerPrimitive};
use crate::riemann::{CheckedFlux, RiemannSolver, bounded_or_still};
use crate::system::{AdmissibleStates, EquationSystem, Finite, SignalSpeeds, WaveSpeedBounds};

/// The HLLC flux for the Euler equations (module doc).
#[derive(Clone, Copy, Debug)]
pub struct Hllc;

impl RiemannSolver<Euler> for Hllc {
    fn flux(
        left: EulerPrimitive,
        right: EulerPrimitive,
        parameters: &EulerParameters,
    ) -> CheckedFlux<EulerConserved> {
        debug_assert!(
            Euler::is_admissible(left, parameters),
            "the left face state must be admissible",
        );
        debug_assert!(
            Euler::is_admissible(right, parameters),
            "the right face state must be admissible",
        );
        let (speeds, bounded) = bounded_or_still(Euler::signal_speeds(left, right, parameters));
        // #[gamma::skip(logical.and_remove_left, reason = "gamma runs a checked build")]
        if cfg!(debug_assertions) && !bounded {
            return CheckedFlux::REFUSED;
        }
        let fan = Fan::new(speeds, Sides { left, right });
        let flux = fan.flux(*parameters);
        // A checked build leaves what is not finite to the row's assertion, which names the cell
        // (`crate::riemann`, A flux that is not finite). The fan can overflow where the flux does
        // not, such as in the star density on the side that does not hold the face.
        // #[gamma::skip(logical.and_remove_left, reason = "gamma runs a checked build")]
        if cfg!(debug_assertions) && !(flux.is_finite() & fan.is_representable()) {
            return CheckedFlux { flux, checks_pass: false };
        }
        debug_assert!(fan.left.speed <= fan.contact, "the contact must not be left of the fan");
        debug_assert!(fan.contact <= fan.right.speed, "the contact must not be right of the fan");
        debug_assert!(
            is_density(fan.left.star_density(fan.contact)),
            "the left star density must be positive and finite",
        );
        debug_assert!(
            is_density(fan.right.star_density(fan.contact)),
            "the right star density must be positive and finite",
        );
        // #[gamma::skip(bitwise.and_to_or, reason = "a checked build has stopped at a false one")]
        let checks_pass = fan.checks_pass(*parameters) & bounded & flux.is_finite();
        CheckedFlux { flux, checks_pass }
    }
}

/// The states on the two sides of a face, named at the call site.
#[derive(Clone, Copy, Debug)]
struct Sides {
    /// The state on the side the normal points away from.
    left: EulerPrimitive,
    /// The state on the side the normal points to.
    right: EulerPrimitive,
}

/// The three waves of HLLC's fan and the face states outside it.
///
/// [`Fan::new`] and [`Fan::checks_pass`] have no `debug_assert!` on the solver's checks, so that a
/// test can see the flag false; [`Hllc::flux`] asserts them per face in checked builds, where the
/// flux is finite and the fan [representable](Fan::is_representable), before it computes the flag.
/// The exception is a normal velocity that is not finite, which a checked build stops wherever it
/// is read.
#[derive(Clone, Copy)]
struct Fan {
    /// The outer wave into the left state.
    left: OuterWave,
    /// The outer wave into the right state.
    right: OuterWave,
    /// The speed `S*` of the contact.
    contact: f64,
    /// The denominator `m_L − m_R` of `S*`: minus the mass that both outer waves sweep up.
    mass_difference: f64,
}

impl Fan {
    /// The fan between the states on both `sides` whose outer waves have the speeds `speeds`.
    ///
    /// Euler's bounds are finite here in every build: [`bounded_or_still`] replaces the unbounded
    /// ones, and `math::min` and `math::max` assert that the arguments of the others are finite.
    fn new(speeds: SignalSpeeds, sides: Sides) -> Self {
        debug_assert!(speeds.lower.is_finite(), "the fan's lower bound must be finite");
        debug_assert!(speeds.upper.is_finite(), "the fan's upper bound must be finite");
        debug_assert!(speeds.lower <= speeds.upper, "the fan's bounds must be ordered");
        let Sides { left, right } = sides;
        let wave_left = OuterWave { ahead: left, speed: speeds.lower };
        let wave_right = OuterWave { ahead: right, speed: speeds.upper };
        let (mass_left, mass_right) = (wave_left.mass_swept(), wave_right.mass_swept());
        // Each difference changes sign bit for bit under mirroring, or keeps its bits.
        let pressure_jump = right.pressure - left.pressure;
        let momentum_swept =
            mass_left * left.velocity_normal() - mass_right * right.velocity_normal();
        let mass_difference = mass_left - mass_right;
        let contact = (pressure_jump + momentum_swept) / mass_difference;
        Self { left: wave_left, right: wave_right, contact, mass_difference }
    }

    /// The solver's checks, without a branch (ADR-20261215-1518): both face states are admissible,
    /// the contact is inside the fan, both star densities are positive and finite, and the
    /// denominator of the contact's speed is finite.
    fn checks_pass(self, parameters: EulerParameters) -> bool {
        let Self { left, right, contact, mass_difference } = self;
        debug_assert!(left.speed.is_finite(), "`Fan::new` takes a finite lower bound");
        debug_assert!(right.speed.is_finite(), "`Fan::new` takes a finite upper bound");
        let admissible_left = Euler::is_admissible(left.ahead, &parameters);
        let admissible_right = Euler::is_admissible(right.ahead, &parameters);
        // #[gamma::skip(relational.le_to_lt, reason = "at a tie the star density is not finite")]
        let held_left = left.speed <= contact;
        // #[gamma::skip(relational.le_to_lt, reason = "at a tie the star density is not finite")]
        let held_right = contact <= right.speed;
        let density_left = is_density(left.star_density(contact));
        let density_right = is_density(right.star_density(contact));
        let held = held_left & held_right & mass_difference.is_finite();
        admissible_left & admissible_right & held & density_left & density_right
    }

    /// True if no part of the fan is too large or too small for an `f64`: the speed of the contact,
    /// its denominator and both star densities are finite, and no star density is 0. Where it is
    /// false, so is [`Fan::checks_pass`].
    fn is_representable(self) -> bool {
        let Self { left, right, contact, mass_difference } = self;
        let density_left = left.star_density(contact);
        let density_right = right.star_density(contact);
        let densities_finite = density_left.is_finite() & density_right.is_finite();
        let densities_nonzero = (density_left.abs() > 0.0) & (density_right.abs() > 0.0);
        contact.is_finite() & mass_difference.is_finite() & densities_finite & densities_nonzero
    }

    /// The flux of the state that holds the face, and at a contact that stands still the average
    /// of the two star fluxes, which mirroring swaps (module doc). It means nothing where
    /// [`Fan::checks_pass`] is false, and [`Hllc::flux`] folds that into its flag.
    fn flux(self, parameters: EulerParameters) -> EulerConserved {
        let Self { left, right, contact, .. } = self;
        debug_assert!(left.speed.is_finite(), "`Fan::new` takes a finite lower bound");
        debug_assert!(right.speed.is_finite(), "`Fan::new` takes a finite upper bound");
        if left.speed >= 0.0 {
            Euler::flux_physical(left.ahead, &parameters)
        } else if right.speed <= 0.0 {
            Euler::flux_physical(right.ahead, &parameters)
        } else if contact > 0.0 {
            left.star_flux(contact, parameters)
        } else if contact < 0.0 {
            right.star_flux(contact, parameters)
        } else {
            (left.star_flux(contact, parameters) + right.star_flux(contact, parameters)) * 0.5
        }
    }
}

/// An outer wave of the fan and the face state it moves into.
#[derive(Clone, Copy)]
struct OuterWave {
    /// The face state, `U_K`.
    ahead: EulerPrimitive,
    /// The speed of the wave, `S_K`.
    speed: f64,
}

impl OuterWave {
    /// The mass `m_K = ρ_K (S_K − u_K)` that the wave sweeps up per unit time and area: negative
    /// for the left wave, which moves left relative to its state, and positive for the right one.
    fn mass_swept(self) -> f64 {
        self.ahead.density * (self.speed - self.ahead.velocity_normal())
    }

    /// The density `ρ*_K = ρ_K (S_K − u_K)/(S_K − S*)` between the wave and the contact.
    ///
    /// The ratio comes first, so that it is exactly 1 where S* is `u_K`.
    fn star_density(self, contact: f64) -> f64 {
        let compression = (self.speed - self.ahead.velocity_normal()) / (self.speed - contact);
        self.ahead.density * compression
    }

    /// The flux `F_K + S_K (U*_K − U_K)` between the wave and the contact.
    fn star_flux(self, contact: f64, parameters: EulerParameters) -> EulerConserved {
        let EulerPrimitive { density, velocity, pressure } = self.ahead;
        debug_assert!(density > 0.0, "the energy per mass divides by a positive density");
        let [normal, transverse_first, transverse_second] = velocity;
        let state = Euler::conserved_from_primitive(self.ahead, &parameters);
        let star_density = self.star_density(contact);
        let work = (contact - normal) * (contact + pressure / self.mass_swept());
        let star = EulerConserved {
            density: star_density,
            momentum: [contact, transverse_first, transverse_second]
                .map(|component| star_density * component),
            energy: star_density * (state.energy / density + work),
        };
        Euler::flux_physical(self.ahead, &parameters) + (star - state) * self.speed
    }
}

/// True if `value` can be a density: positive and finite. It has no branch.
fn is_density(value: f64) -> bool {
    let positive = value > 0.0;
    positive & value.is_finite()
}

#[cfg(test)]
mod tests {
    use super::{Fan, Hllc, Sides};
    use crate::euler::{Euler, EulerConserved, EulerParameters, EulerPrimitive};
    use crate::math;
    use crate::riemann::RiemannSolver;
    use crate::system::{EquationSystem, SignalSpeeds, WaveSpeedBounds};

    /// The ratio γ of a diatomic gas, with which the states below round.
    const DIATOMIC: f64 = 7.0 / 5.0;

    /// The ratios γ that the tests of rounding data run at.
    const GAMMAS: [f64; 3] = [1.1, DIATOMIC, EulerParameters::GAMMA_MAX];

    /// The data of Toro's tests 1 to 5 (*Riemann Solvers and Numerical Methods for Fluid
    /// Dynamics*, table 4.1): (ρ, u, p) on the left and on the right.
    const TORO: [[[f64; 3]; 2]; 5] = [
        [[1.0, 0.0, 1.0], [0.125, 0.0, 0.1]],
        [[1.0, -2.0, 0.4], [1.0, 2.0, 0.4]],
        [[1.0, 0.0, 1000.0], [1.0, 0.0, 0.01]],
        [[1.0, 0.0, 0.01], [1.0, 0.0, 100.0]],
        [[5.999_24, 19.5975, 460.894], [5.992_42, -6.196_33, 46.0950]],
    ];

    /// The state of density ρ, velocity (u, v, w) and pressure p.
    fn state(density: f64, velocity: [f64; 3], pressure: f64) -> EulerPrimitive {
        EulerPrimitive { density, velocity, pressure }
    }

    /// The HLLC flux between the states on both `sides`, whose flag must be true.
    fn hllc(sides: Sides, gamma: f64) -> EulerConserved {
        let face = Hllc::flux(sides.left, sides.right, &EulerParameters::new(gamma));
        assert!(face.checks_pass, "{sides:?}: HLLC's checks");
        face.flux
    }

    /// The values of a flux, in variable order.
    fn values(flux: EulerConserved) -> [f64; 5] {
        let [normal, first, second] = flux.momentum;
        [flux.density, normal, first, second, flux.energy]
    }

    /// The bits of five values, with a zero of either sign as `+0.0`: −0 + 0 is +0, and every
    /// other value keeps its bits.
    fn bits(five: [f64; 5]) -> [u64; 5] {
        five.map(|value| (value + 0.0).to_bits())
    }

    // Goal: the flux is that of the state that holds the face, in each of the four cases and at a
    // contact that stands still, by hand, bit for bit. Method: γ = 3/2, so that E = 2p + ½ρ|v|²,
    // and data on which every operation is exact:
    // - left: ρ = 1, transverse velocity (2, −4) and p = 6; right: ρ = ½, (−2, 6) and p = 3/2;
    // - the same normal velocity u on both sides, and the outer waves at u ∓ 3.
    //
    // Then m_L = −3 and m_R = 3/2, so S* = u + 1, both star densities are 3/4, and the pressure
    // between the outer waves is p* = p_L + m_L (S* − u) = 3. The star flux is
    // ρ* S* (1, S*, v, w) + (0, p*, 0, 0) and S* (E* + p*) for the energy.
    // - u = 4, the fan [1, 7]: F_L, with E = 12 + 18 = 30.
    // - u = 0, S* = 1: E_L = 22 and E*_L = ¾ (22 + 1 · (1 − 2)) = 63/4.
    // - u = −1, S* = 0: (0, p*, 0, 0, 0).
    // - u = −5/2, S* = −3/2: E_R = 233/16 and E*_R = ¾ (233/8 + 1 · (−3/2 + 1)) = 687/32.
    // - u = −4, the fan [−7, −1]: F_R, with E = 3 + 14 = 17.
    #[test]
    fn the_flux_takes_each_of_the_four_cases() {
        let parameters = EulerParameters::new(1.5);
        let cases = [
            (4.0, [4.0, 22.0, 8.0, -16.0, 144.0]),
            (0.0, [0.75, 3.75, 1.5, -3.0, 18.75]),
            (-1.0, [0.0, 3.0, 0.0, 0.0, 0.0]),
            (-2.5, [-1.125, 4.6875, 2.25, -6.75, -36.703_125]),
            (-4.0, [-2.0, 9.5, 4.0, -12.0, -74.0]),
        ];
        for (normal, expected) in cases {
            let left = state(1.0, [normal, 2.0, -4.0], 6.0);
            let right = state(0.5, [normal, -2.0, 6.0], 1.5);
            let speeds = SignalSpeeds { lower: normal - 3.0, upper: normal + 3.0 };
            let fan = Fan::new(speeds, Sides { left, right });
            let contact = fan.contact + 0.0;
            assert_eq!(contact.to_bits(), f64::to_bits(normal + 1.0), "S* at u = {normal}");
            assert!(fan.checks_pass(parameters), "the checks at u = {normal}");
            assert_eq!(bits(values(fan.flux(parameters))), bits(expected), "u = {normal}");
        }
    }

    // Goal: the solver takes the system's bounds as its outer waves, bit for bit. Method: the flux
    // is that of the fan at the bounds, bit for bit, in each case.
    // - By hand: γ = 3/2; left ρ = 1, u = 0, p = 6 and c = 3, right ρ = 4, u = 3/2, p = 6 and c =
    //   3/2. The states move apart, p̂ is below both pressures, and the bounds are the ends of the
    //   states' ranges, −3 and 3, each a few units in the last place further out (`euler::fan`).
    //   For −3 and 3, m_L = −3 and m_R = 6, so S* = 1, ρ*_L = 3/4, p* = 3 and E*_L = ¾ (12 + 1 · (1
    //   − 2)) = 33/4, and the flux is (ρ*, ρ* + p*, 0, 0, E* + p*). The margin of the bounds moves
    //   it by less than 10⁻¹⁴ of itself.
    // - At a shock, where a bound lies outside the states' ranges: Toro's test 1, Sod's, whose
    //   shock moves right, with the upper bound 1.762 where the ranges end at 1.183, and its mirror
    //   image, whose shock moves left. The flux is that of the fan at the bounds, and not that of
    //   the fan at the ends of the ranges, which the first case cannot tell apart. The tests of
    //   `crate::euler` compare Sod's bounds themselves with published values.
    #[test]
    fn the_outer_waves_move_at_the_fan_bounds() {
        let left = state(1.0, [0.0; 3], 6.0);
        let right = state(4.0, [1.5, 0.0, 0.0], 6.0);
        let apart = Sides { left, right };
        let star = values(hllc(apart, 1.5));
        for (value, exact) in star.into_iter().zip([0.75, 3.75, 0.0, 0.0, 11.25]) {
            assert!((value - exact).abs() <= 1.0e-14 * exact, "the left star flux: {star:?}");
        }
        let by_hand = EulerParameters::new(1.5);
        let fan = Fan::new(Euler::signal_speeds(left, right, &by_hand), apart);
        assert_eq!(bits(star), bits(values(fan.flux(by_hand))), "the fan at the bounds");
        let parameters = EulerParameters::new(DIATOMIC);
        let sod = sheared(TORO[0]);
        for sides in [sod, mirrored(sod)] {
            let bounds = Euler::signal_speeds(sides.left, sides.right, &parameters);
            let range_left = Euler::signal_range(sides.left, &parameters);
            let range_right = Euler::signal_range(sides.right, &parameters);
            let ranges = SignalSpeeds {
                lower: math::min(range_left.lower, range_right.lower),
                upper: math::max(range_left.upper, range_right.upper),
            };
            let flux_at = |speeds| bits(values(Fan::new(speeds, sides).flux(parameters)));
            let shocked = bits(values(hllc(sides, DIATOMIC)));
            assert_eq!(shocked, flux_at(bounds), "{sides:?}: the fan at the bounds");
            assert_ne!(shocked, flux_at(ranges), "{sides:?}: the fan at the ends of the ranges");
        }
    }

    // Goal: across a contact and a shear that stand still, nothing moves but the pressure: the flux
    // is (0, p, 0, 0, 0), bit for bit, up to the signs of the zeros. Method: u = 0 and the same p
    // give S* = ±0, so that the star densities are the face densities; those are powers of two, so
    // that ρ (E/ρ) is E and the star states are the face states bit for bit. The pressures and the
    // transverse velocities round.
    #[test]
    fn a_stationary_contact_and_shear_get_the_exact_flux() {
        let densities = [[1.0, 0.125], [0.25, 1024.0], [2.0, 2.0]];
        let cases = densities.map(|pair| [0.1, 1.0, 460.894].map(|pressure| (pair, pressure)));
        for ([density_left, density_right], pressure) in cases.into_iter().flatten() {
            let left = state(density_left, [0.0, 0.3, -0.7], pressure);
            let right = state(density_right, [0.0, -1.1, 0.2], pressure);
            for gamma in GAMMAS {
                let flux = hllc(Sides { left, right }, gamma);
                let expected = [0.0, pressure, 0.0, 0.0, 0.0];
                assert_eq!(bits(values(flux)), bits(expected), "{left:?}, {right:?}, {gamma}");
            }
        }
    }

    /// The mirror image of the states on both sides: their places swapped, and their normal
    /// velocities negated.
    fn mirrored(sides: Sides) -> Sides {
        let reflect = |original: EulerPrimitive| {
            let [normal, first, second] = original.velocity;
            EulerPrimitive { velocity: [-normal, first, second], ..original }
        };
        Sides { left: reflect(sides.right), right: reflect(sides.left) }
    }

    /// Asserts that the mirrored problem gives the mirrored flux, bit for bit: the fluxes of the
    /// mass, the transverse momentum and the energy change sign, and that of the normal momentum
    /// keeps it.
    fn assert_mirror_symmetric(sides: Sides, gamma: f64) {
        let direct = hllc(sides, gamma);
        let image = values(hllc(mirrored(sides), gamma));
        let [mass, normal, first, second, energy] = image;
        let expected = [-mass, normal, -first, -second, -energy];
        assert_eq!(bits(values(direct)), bits(expected), "{sides:?}, γ = {gamma}");
    }

    /// The states of a Riemann problem given as (ρ, u, p) on each side, with transverse velocities
    /// that differ.
    fn sheared([left, right]: [[f64; 3]; 2]) -> Sides {
        let side = |[density, normal, pressure]: [f64; 3], [first, second]: [f64; 2]| {
            state(density, [normal, first, second], pressure)
        };
        Sides { left: side(left, [0.3, -0.7]), right: side(right, [-1.1, 0.2]) }
    }

    // Goal: F(U, U) = f(U), and the mirrored problem gives the mirrored flux, bit for bit.
    // Method:
    // - Equal states: where ρ is a power of two, and u is 0 or |u| a power of two, S* is u and the
    //   star states are the face states bit for bit, although the bounds and the energy round.
    //   Faster than sound the flux is f(U) whatever the state.
    // - Mirror: Toro's tests with transverse velocities that differ, and a face that the whole fan
    //   has passed. Toro's test 2 is symmetric, so there S* = 0.
    #[test]
    fn the_flux_is_consistent_and_mirror_symmetric_bitwise() {
        let equal = [
            state(1.0, [0.5, 0.3, -0.7], 1.1),
            state(0.25, [-1.0, 0.1, 0.9], 0.3),
            state(4.0, [0.0, -0.6, 0.2], 0.7),
            state(0.3, [2.9, 0.3, -0.7], 0.1),
            state(0.3, [-2.9, 0.3, -0.7], 0.1),
        ];
        let passed = [[0.3, 2.9, 0.1], [0.7, 3.1, 0.2]];
        for gamma in GAMMAS {
            for both in equal {
                let sides = Sides { left: both, right: both };
                let flux = hllc(sides, gamma);
                let physical = Euler::flux_physical(both, &EulerParameters::new(gamma));
                assert_eq!(bits(values(flux)), bits(values(physical)), "{both:?}, γ = {gamma}");
                assert_mirror_symmetric(sides, gamma);
            }
            for problem in TORO.into_iter().chain([passed]) {
                assert_mirror_symmetric(sheared(problem), gamma);
            }
        }
    }

    // Goal: at S* = 0 the flux prefers no side: it is the average of the two star fluxes, bit for
    // bit. Method: Toro's test 2 with the pressure 1.3 for 0.4, whose symmetry gives S* = 0. The
    // two star fluxes differ in their bits there, which the test checks, so that taking either
    // one alone fails. At the pressure 0.4 they round alike for γ = 7/5.
    #[test]
    fn a_contact_that_stands_still_averages_the_star_fluxes() {
        let sides = sheared([[1.0, -2.0, 1.3], [1.0, 2.0, 1.3]]);
        for gamma in GAMMAS {
            let parameters = EulerParameters::new(gamma);
            let speeds = Euler::signal_speeds(sides.left, sides.right, &parameters);
            let fan = Fan::new(speeds, sides);
            assert_eq!((fan.contact + 0.0).to_bits(), 0, "S* is 0 at γ = {gamma}");
            let star_left = fan.left.star_flux(fan.contact, parameters);
            let star_right = fan.right.star_flux(fan.contact, parameters);
            assert_ne!(
                bits(values(star_left)),
                bits(values(star_right)),
                "γ = {gamma}: they round"
            );
            let average = (star_left + star_right) * 0.5;
            let flux = hllc(sides, gamma);
            assert_eq!(bits(values(flux)), bits(values(average)), "γ = {gamma}: the average");
        }
    }

    /// The pressures on the two sides of a face, named at the call site.
    #[derive(Clone, Copy, Debug)]
    struct Pressures {
        /// The pressure on the left of the face.
        left: f64,
        /// The pressure on the right of the face.
        right: f64,
    }

    /// The flag for a gas of density 1 at rest on both sides, of the given `pressures`, with the
    /// outer waves at `speeds`; and that of the mirrored problem, which must agree.
    fn flag_at_rest(pressures: Pressures, speeds: SignalSpeeds) -> bool {
        let parameters = EulerParameters::new(1.5);
        let gas = |pressure| state(1.0, [0.0; 3], pressure);
        let sides = Sides { left: gas(pressures.left), right: gas(pressures.right) };
        let mirrored_speeds = SignalSpeeds { lower: -speeds.upper, upper: -speeds.lower };
        let passes = Fan::new(speeds, sides).checks_pass(parameters);
        let image = Fan::new(mirrored_speeds, mirrored(sides)).checks_pass(parameters);
        assert_eq!(passes, image, "{pressures:?}, {speeds:?} and its mirror image");
        passes
    }

    // Goal: the flag is false for a contact outside the fan, and for a star density that is not
    // positive and finite. Method: with ρ = 1 and u = 0 on both sides, S* = (p_L − p_R)/(S_R − S_L)
    // and ρ*_K = S_K/(S_K − S*), and the outer waves are chosen wrong. Each is checked with its
    // mirror image, so that both ends of the fan and both star densities are tested.
    // - Pressures 5 and 1: S* = 1 in the fan [−2, 2], with ρ* = 2/3 and 2. In [−1, 1] S* is 2.
    // - Pressures 1 and 1 with the fan [1, 2]: S* = 0 lies outside, and both ρ* are 1.
    // - Pressures 7 and 1 with the fan [1, 4]: S* = 2 lies inside, ρ*_L is −1 and ρ*_R is 2.
    // - Pressures 4 and 1 with the fan [1, 4]: S* = 1 is at the end, and ρ*_L is infinite.
    #[test]
    fn a_contact_speed_outside_the_fan_clears_the_flag() {
        let five_to_one = Pressures { left: 5.0, right: 1.0 };
        let wide = SignalSpeeds { lower: -2.0, upper: 2.0 };
        assert!(flag_at_rest(five_to_one, wide), "a contact inside the fan");
        let narrow = SignalSpeeds { lower: -1.0, upper: 1.0 };
        assert!(!flag_at_rest(five_to_one, narrow), "a fan too narrow for its contact");
        let equal = Pressures { left: 1.0, right: 1.0 };
        let beside = SignalSpeeds { lower: 1.0, upper: 2.0 };
        assert!(!flag_at_rest(equal, beside), "a contact outside, the densities 1");
        let shifted = SignalSpeeds { lower: 1.0, upper: 4.0 };
        let seven_to_one = Pressures { left: 7.0, right: 1.0 };
        assert!(!flag_at_rest(seven_to_one, shifted), "a contact inside, a density of −1");
        let four_to_one = Pressures { left: 4.0, right: 1.0 };
        assert!(!flag_at_rest(four_to_one, shifted), "a contact at the end, no finite density");
    }

    // Goal: a star density too large for an `f64` clears the flag in every build, with no panic,
    // also where the flux is finite because the other side holds the face. Method: two gases at
    // rest of density 1.5e308 at γ = 7/5, with a pressure of 1e304 on the left and 1e300 on the
    // right. The contact moves right, so the face holds the left star state. The shock
    // compresses the right gas by about 1.56, to a density of 2.3e308. In the mirror image it
    // is the left one.
    #[test]
    fn a_star_density_too_large_for_an_f64_clears_the_flag() {
        let parameters = EulerParameters::new(DIATOMIC);
        let pushing = state(1.5e308, [0.0; 3], 1.0e304);
        let pushed = state(1.5e308, [0.0; 3], 1.0e300);
        for (left, right) in [(pushing, pushed), (pushed, pushing)] {
            let speeds = Euler::signal_speeds(left, right, &parameters);
            assert!(speeds.lower.is_finite() & speeds.upper.is_finite(), "the bounds: {speeds:?}");
            let face = Hllc::flux(left, right, &parameters);
            assert!(values(face.flux).into_iter().all(f64::is_finite), "{:?}", face.flux);
            assert!(!face.checks_pass, "{left:?}, {right:?}: the flag");
        }
    }

    // Goal: a denominator m_L − m_R of S* that is too large for an `f64` clears the flag in every
    // build, with no panic, although S* and the flux are finite. Method, by the case:
    // - two gases at rest of density 1.7e308 and nearly equal pressures, at γ = 5/3. Each outer
    //   wave sweeps up 1.06e308, so S* comes out as 0, inside the fan, where it should be 4.7e−3;
    // - two gases that move left, where that 0 lies right of the fan.
    #[test]
    fn a_swept_mass_too_large_for_an_f64_clears_the_flag() {
        let at_rest = |pressure| state(1.7e308, [0.0; 3], pressure);
        let dense = state(
            1.489_851_761_277_244_7e308,
            [-0.511_083_635_716_518_3, -0.208_056_506_723_302, -0.081_712_617_697_451_02],
            7.224_922_320_607_582e305,
        );
        let light = state(
            4.787_471_549_297_542e307,
            [-1.061_634_044_249_545_8, -1.148_712_168_727_524_8, -0.095_232_492_814_953_27],
            1.084_023_211_038_039_4e307,
        );
        let cases = [
            (EulerParameters::GAMMA_MAX, at_rest(4.0e307), at_rest(3.9e307)),
            (1.366_976_342_709_180_8, dense, light),
        ];
        for (gamma, left, right) in cases {
            let parameters = EulerParameters::new(gamma);
            let fan =
                Fan::new(Euler::signal_speeds(left, right, &parameters), Sides { left, right });
            assert!(fan.mass_difference.is_infinite(), "{left:?}, {right:?}: m_L − m_R");
            assert!(fan.contact.abs() <= 0.0, "{left:?}, {right:?}: S* = {}", fan.contact);
            let face = Hllc::flux(left, right, &parameters);
            assert!(values(face.flux).into_iter().all(f64::is_finite), "{:?}", face.flux);
            assert!(!face.checks_pass, "{left:?}, {right:?}: the flag");
        }
    }

    // Goal: a star density too small for an `f64` clears the flag in every build, with no panic.
    // Method: a thin gas on the left of a dense one that moves away from it 10⁵² times as fast. The
    // left star state fills the gap between the thin gas and the contact, which moves with the
    // dense one, so its density is about 3 · 10⁻⁵³ of the thin gas's 2.7e−284, and rounds to 0.
    #[test]
    fn a_star_density_too_small_for_an_f64_clears_the_flag() {
        let parameters = EulerParameters::new(1.602_914_433_092_451_4);
        let thin = state(
            2.660_203_602_888_044e-284,
            [6.955_808_606_284_326e37, -4.442_487_619_143_533e36, 2.019_084_858_353_459_7e36],
            3.232_998_377_965_521_4e-209,
        );
        let dense = state(
            3.684_954_729_592_815e68,
            [1.827_795_872_086_367e90, -3.523_059_310_573_252e89, 4.938_394_107_863_504e89],
            6.396_645_991_575_936e247,
        );
        let speeds = Euler::signal_speeds(thin, dense, &parameters);
        let fan = Fan::new(speeds, Sides { left: thin, right: dense });
        let density = fan.left.star_density(fan.contact);
        assert!(density.abs() <= 0.0, "the left star density: {density:e}");
        assert!(!Hllc::flux(thin, dense, &parameters).checks_pass, "the flag");
    }

    // Goal: a face state that is not admissible clears the flag, on either side. Method: outer
    // waves at ∓4 round a gas at rest, of density 1 and pressure 1 but for one variable of one
    // side. The wrong pressures and transverse velocities, of which 1e200 is finite but has a
    // square that is not, leave S* inside the fan and the star densities positive, which the
    // test checks, so that only the check of the states sees them.
    //
    // The checks are called directly. In a checked build the `debug_assert!`s of `Hllc::flux` on
    // its face states stop such a state before it returns a flag.
    #[test]
    fn a_face_state_that_is_not_admissible_clears_the_flag() {
        let parameters = EulerParameters::new(1.5);
        let speeds = SignalSpeeds { lower: -4.0, upper: 4.0 };
        let good = state(1.0, [0.0; 3], 1.0);
        let admissible = Fan::new(speeds, Sides { left: good, right: good });
        assert!(admissible.checks_pass(parameters), "admissible states");
        let on_either_side =
            |wrong| [Sides { left: wrong, right: good }, Sides { left: good, right: wrong }];
        let unseen_by_the_fan = [
            state(1.0, [0.0; 3], 0.0),
            state(1.0, [0.0; 3], -1.0),
            state(1.0, [0.0, f64::NAN, 0.0], 1.0),
            state(1.0, [0.0, 0.0, f64::INFINITY], 1.0),
            state(1.0, [0.0, 1.0e200, 0.0], 1.0),
        ];
        for sides in unseen_by_the_fan.into_iter().flat_map(on_either_side) {
            let fan = Fan::new(speeds, sides);
            assert!(fan.contact.abs() < 4.0, "{sides:?}: S* is inside the fan");
            assert!(fan.left.star_density(fan.contact) > 0.0, "{sides:?}: the left star density");
            assert!(fan.right.star_density(fan.contact) > 0.0, "{sides:?}: the right one");
            assert!(!fan.checks_pass(parameters), "{sides:?}");
        }
        let seen_by_the_fan = [
            state(0.0, [0.0; 3], 1.0),
            state(-0.5, [0.0; 3], 1.0),
            state(f64::NAN, [0.0; 3], 1.0),
            state(1.0, [0.0; 3], f64::NAN),
        ];
        for sides in seen_by_the_fan.into_iter().flat_map(on_either_side) {
            assert!(!Fan::new(speeds, sides).checks_pass(parameters), "{sides:?}");
        }
    }

    // Goal: a face whose fan has no finite bounds gets no flux in a checked build, but zero in its
    // place (`CheckedFlux::REFUSED`). Method: two streams of density 1 and pressure 1 that collide
    // at ±1000 at γ = 1.001, whose p̂ is too large for an `f64`. The fluxes of either state, and of
    // a fan that stands still, are not zero.
    #[cfg(debug_assertions)]
    #[test]
    fn a_fan_without_bounds_gets_no_flux_in_a_checked_build() {
        let parameters = EulerParameters::new(1.001);
        let stream = |normal| state(1.0, [normal, 0.0, 0.0], 1.0);
        let (left, right) = (stream(1000.0), stream(-1000.0));
        assert!(Euler::signal_speeds(left, right, &parameters).is_unbounded(), "the bounds");
        let face = Hllc::flux(left, right, &parameters);
        assert!(!face.checks_pass, "the flag");
        assert_eq!(bits(values(face.flux)), [0; 5], "no flux: {:?}", face.flux);
    }

    // Goal: a star density of 0 clears the flag, and the fan is not representable. Method: a gas of
    // density 1 at rest, with the pressures 5 on the left and 1 on the right and the outer waves at
    // 0 and 4. The left wave sweeps up no mass, so that S* = (1 − 5)/(0 − 4) = 1, inside the fan,
    // ρ*_L = 0 and ρ*_R = 4/3. In the mirror image ρ*_R is 0.
    #[test]
    fn a_star_density_of_zero_clears_the_flag() {
        let pressures = Pressures { left: 5.0, right: 1.0 };
        let speeds = SignalSpeeds { lower: 0.0, upper: 4.0 };
        assert!(!flag_at_rest(pressures, speeds), "the flag");
        let gas = |pressure| state(1.0, [0.0; 3], pressure);
        let sides = Sides { left: gas(pressures.left), right: gas(pressures.right) };
        let image = SignalSpeeds { lower: -4.0, upper: 0.0 };
        for fan in [Fan::new(speeds, sides), Fan::new(image, mirrored(sides))] {
            assert_eq!(fan.contact.abs().to_bits(), f64::to_bits(1.0), "S* = {}", fan.contact);
            assert!(!fan.is_representable(), "a star density of 0 is not representable");
        }
    }

    /// 2 to the power of a normal number's `exponent`, from 0 to 1023.
    fn power_of_two(exponent: u64) -> f64 {
        assert!(exponent <= 1023, "2 to the power of {exponent} is too large for an `f64`");
        f64::from_bits((1023 + exponent) << 52)
    }

    // Goal: where an outer wave stands still at the face, the flux is that of the state it moves
    // into, `F_L` at `S_L = 0` and `F_R` at `S_R = 0`, and does not use the star state. In exact
    // arithmetic the star flux is the same there, so the star energy is made too large for an
    // `f64`. Method: γ = 3/2, by hand, S* and the fluxes exact, with the outer waves at 0 and 2⁴¹:
    // - left: ρ = 2⁹⁰⁰, u = 2⁴⁰, faster than sound, and p = 2⁹⁷⁸; so m_L = −2⁹⁴⁰, E = 2⁹⁸⁰, and F_L
    //   is ρu = 2⁹⁴⁰, ρu² + p = 5/4 · 2⁹⁸⁰ and u (E + p) = 5/4 · 2¹⁰²⁰;
    // - right: ρ = 2⁹⁰⁰, u = 0 and p = 2⁹⁷⁸ + 2⁹⁸⁰ − 3 · 2⁹³⁵; so m_R = 2⁹⁴¹ and S* = 2⁻⁵;
    // - then ρ*_L = 2⁹⁰⁰ · 2⁴⁵ = 2⁹⁴⁵ is finite, but E*_L is about 5/4 · 2¹⁰²⁵.
    #[test]
    fn an_outer_wave_that_stands_still_leaves_the_flux_of_its_state() {
        let parameters = EulerParameters::new(1.5);
        let (density, normal) = (power_of_two(900), power_of_two(40));
        let pressure = power_of_two(978);
        let pushed = pressure + (power_of_two(980) - 3.0 * power_of_two(935));
        let sides = Sides {
            left: state(density, [normal, 0.0, 0.0], pressure),
            right: state(density, [0.0; 3], pushed),
        };
        let fan = Fan::new(SignalSpeeds { lower: 0.0, upper: power_of_two(41) }, sides);
        assert_eq!(fan.contact.to_bits(), f64::to_bits(1.0 / 32.0), "S* = {}", fan.contact);
        assert!(fan.checks_pass(parameters), "the checks");
        let (mass, momentum) = (power_of_two(940), 1.25 * power_of_two(980));
        let energy = 1.25 * power_of_two(1020);
        let flux_left = bits(values(fan.flux(parameters)));
        assert_eq!(flux_left, bits([mass, momentum, 0.0, 0.0, energy]), "the flux at S_L = 0");
        let speeds = SignalSpeeds { lower: -power_of_two(41), upper: 0.0 };
        let image = Fan::new(speeds, mirrored(sides));
        assert!(image.checks_pass(parameters), "the checks of the mirror image");
        let flux_right = bits(values(image.flux(parameters)));
        assert_eq!(flux_right, bits([-mass, momentum, 0.0, 0.0, -energy]), "the flux at S_R = 0");
    }
}
