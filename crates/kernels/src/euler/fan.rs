//! Guermond and Popov's bounds on the Riemann fan of the Euler equations, guaranteed in `f64`.
//!
//! [`crate::euler`] states the bounds: the two-rarefaction pressure p̂, which is at least the
//! pressure p* between the two outer waves, and the speeds `u_L − c_L q_L` and `u_R + c_R q_R` with
//! `q_K = √(1 + (γ + 1)/(2γ) (p̂ − p_K)₊ / p_K)`. This module computes them so that the `f64` that
//! it returns is never inside the exact bound, and so never inside the fan.
//!
//! # The formula
//!
//! p̂ = (N / D)^(2γ/(γ − 1)) multiplies a rounding error of N / D by 2γ/(γ − 1), which has no
//! limit as γ → 1. Here p̂ is measured from the lower of the two pressures. Let A be the state of
//! the lower pressure and B the other, h = (γ − 1)/2, z = h/γ, and w = `u_L` − `u_R` the speed at
//! which the states close in. Dividing N and D by `p_A^(−z)` gives
//!
//! ```text
//! e = (p_A/p_B)^z − 1 = expm1(h ln(p_A/p_B) / γ), which is at most 0,
//! g = (N/D) p_A^(−z) − 1 = (h w − c_B e) / (c_A + c_B (1 + e)),
//! p̂/p_A − 1 = expm1(γ log1p(g) / h),
//! p̂/p_B − 1 = (p_A/p_B) (p̂/p_A) − 1.
//! ```
//!
//! Where the pressures are equal, the last line is the one above it, and its bound is taken for
//! both, so that neither side is preferred.
//!
//! For γ → 1, e and g shrink like h, and so do their errors, so the division by h leaves an error
//! of a few units in the last place of the terms of g/h. Where g ≤ 0, p̂ is at most both pressures
//! (or N ≤ 0, where the fan opens a vacuum), both outer waves are rarefactions, and q = 1.
//!
//! # The margin for rounding
//!
//! **The margin is one step per operation.** [`above`] and [`below`] move a rounded result to the
//! next `f64` away from the fan. There is no other margin.
//!
//! **Claim.** For every two states that `AdmissibleStates::is_admissible` accepts and every γ that
//! `EulerParameters::new` accepts, [`wave_bounds`] returns either `SignalSpeeds::UNBOUNDED`, at
//! which the run stops, or two finite speeds that hold every wave of the exact fan of those `f64`
//! states.
//!
//! **Proof.**
//!
//! 1. *A step covers an operation.* IEEE 754 rounds `+`, `−`, `×`, `/` and `√` to the `f64` r
//!    nearest the exact t, subnormal numbers included. So `below(r) < t < above(r)`, and at least
//!    half the gap between r and that neighbour is to spare. Where r overflows to ∞, `below` gives
//!    the largest `f64`, which is less than t, and `above` keeps ∞.
//! 2. *Two steps cover a function of `libm`.* See the assumption below.
//! 3. *Each operation is monotone in each operand,* with a direction that the signs fix, so an
//!    outer bound on the operands gives an outer bound on the exact result. The signs: h > 0, γ >
//!    0, the pressures, densities and sound speeds are positive, and e ≤ 0. So an upper bound on g
//!    needs upper bounds on w, on `c_B` in N and on −e, and lower bounds on `c_A`, on `c_B` in D
//!    and on 1 + e. `expm1`, `log1p`, `ln` and `√` increase. An upper bound on g gives one on
//!    `p̂/p_K` − 1, on `q_K`, and on the distance `c_K q_K` of the wave from `u_K`.
//! 4. *The parameters are exact.* γ − 1 is exact for γ in [1, 2] (Sterbenz), and so are its half h,
//!    which is at least 2⁻⁵³, and 2γ. Only γ + 1 rounds, and it is stepped up.
//! 5. *Limits of the range.* A ratio `p_A/p_B` whose lower bound is 0 takes e = −1, below every
//!    value of e. A lower bound on 1 + e or on c that falls below 0 is replaced by 0, which is
//!    still a lower bound. A denominator whose lower bound is not positive, a g that overflows, a
//!    logarithm above [`LOG_GROWTH_MAX`] or a sound speed whose upper bound overflows gives an
//!    infinite distance, and `SignalSpeeds::UNBOUNDED`. No operation gives a NaN: infinities are
//!    only added to finite numbers or to ∞, and only multiplied by positive ones.
//! 6. *p̂ ≥ p\*.* Guermond and Popov prove it for 1 < γ ≤ 5/3 (their lemma 4.3). The largest γ
//!    accepted, the `f64` nearest 5/3, is 7.4 · 10⁻¹⁷ above it. With r = `p*/p_K` − 1, the velocity
//!    change across a shock less that across a rarefaction to the same pressure is `c_K r³/γ · (β
//!    (5β − 4)/24 + 0.008 r + …)` at β = (γ + 1)/(2γ), and p̂ < p* needs it to be negative. At that
//!    γ the first term is −2.2 · 10⁻¹⁸, so it is negative only for r < 3 · 10⁻¹⁶, and then p̂ is
//!    less than p* by under 10⁻⁶⁰ of it. The half gap of step 1, in the last product `c_K q_K`
//!    alone, is more than 10⁻¹⁷ of the distance and covers it.
//!
//! **Where the run stops** (`SignalSpeeds::UNBOUNDED`), with the solver's message that names the
//! cell at the face:
//!
//! - where p̂ is more than about 10³⁰⁷ times the lower pressure, a ratio that no `f64` holds;
//! - where γp or γp/ρ of a state is within two steps of the largest `f64`, so that no finite `f64`
//!   is known to bound its sound speed;
//! - in some fans whose pressures are so far apart that (`p_A/p_B`)^z = 1 + e is no larger than the
//!   rounding error of 1 + e, a few 2⁻⁵³. The bounds on g are crude there. The limit depends on γ:
//!   between gases at rest the first such stops are at pressures 10⁷⁸ apart for γ = 5/3 and 10¹⁰⁹
//!   for 7/5, and further apart for a smaller γ;
//! - in some fans where γp or γp/ρ of a state is subnormal, whose rounding error is a large part of
//!   it.
//!
//! **The assumption about `libm`.** `log`, `log1p` and `expm1` are assumed to be off by at most one
//! unit in the last place, not to be correctly rounded. They are the pure-Rust `libm` 0.2.16's,
//! which ports FreeBSD's `e_log.c`, `s_log1p.c` and `s_expm1.c`; the headers of those files state
//! that "according to an error analysis, the error is always less than 1 ulp". The port of `log`
//! adds its last terms in another order than FreeBSD's file, so what is known of the one's largest
//! error does not carry over to the other. The largest errors found in `libm` itself are 0.848
//! units for `log`, 0.900 for `log1p` and 0.908 for `expm1`, at the arguments in
//! `tests::libm_is_within_one_unit`. The first is from random searches. The other two are at the
//! worst arguments known for Musl's `log1p` and for Musl's and FreeBSD's `expm1` (Gladman,
//! Innocente, Mather and Zimmermann, *Accuracy of Mathematical Functions in Single, Double, Double
//! Extended, and Quadruple Precision*, August 2025, table 3, which gives them as 0.900 and 0.909).
//! Two steps cover one unit also where the exact and the computed value lie on two sides of a
//! power of two. The assumption is not proven here, and a new version of `libm` needs a new look
//! at it.
//!
//! # The size of the margin
//!
//! A step is at most 2.2 · 10⁻¹⁶ of the value. Where both outer waves are rarefactions the
//! distance `c_K` is widened by at most 1 · 10⁻¹⁵ of itself. Behind a shock the logarithm
//! l = `ln(p̂/p_A)` carries a relative error of some ten steps, and an error δ of l is an error of
//! at most δ/2 of `q_K`, so the margin grows with l. It also grows where N cancels, in two gases of
//! very different pressure that separate fast, whose sound speeds and velocities round.
//!
//! Measured against a 100-digit exact solve, as a part of |u| plus the distance, it is 3 · 10⁻¹⁵
//! for Sod's problem. The largest that random and directed searches found, which are samples and
//! not limits: 8.4 · 10⁻¹³ for pressures up to 10¹² apart, 6.6 · 10⁻¹³ of them for γ above 1.05,
//! and some 10⁻⁵ for pressures 10⁵⁰ apart. For subnormal pressures, and near the ratios of the
//! pressures at which the run can stop, there is no useful limit: the bounds still hold, but can
//! be far too wide.

use crate::euler::{EulerParameters, EulerPrimitive};
use crate::math;
use crate::system::SignalSpeeds;

/// The largest `ln(p̂/p_A)`, with `p_A` the lower pressure, for which the bounds are computed: its
/// exponential, 8.2 · 10³⁰⁷, is finite, and so is the distance `c_K q_K` for every finite `c_K²`.
const LOG_GROWTH_MAX: f64 = 709.0;

/// The next `f64` above a rounded result: more than the exact one (module doc, step 1).
fn above(rounded: f64) -> f64 {
    // An infinite bound is legitimate, so this asks for a number, not for a finite one.
    debug_assert!(rounded.abs() <= f64::INFINITY, "a bound is a number, not a NaN");
    rounded.next_up()
}

/// The next `f64` below a rounded result: less than the exact one (module doc, step 1).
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

/// The state on one side of the face and bounds on its exact sound speed.
#[derive(Clone, Copy)]
struct Side {
    /// The normal velocity, exact.
    normal: f64,
    /// The density, exact.
    density: f64,
    /// The pressure, exact.
    pressure: f64,
    /// A lower bound on the sound speed, at least 0.
    sound_lower: f64,
    /// An upper bound on the sound speed, which may be ∞. It is at least the rounded sound speed
    /// that `Euler::signal_range` uses, whose operations are the same without the steps.
    sound_upper: f64,
}

impl Side {
    /// The side whose state is `state`, with c = √(γp/ρ) bounded.
    fn new(state: EulerPrimitive, parameters: EulerParameters) -> Self {
        let EulerPrimitive { density, velocity: [normal, _, _], pressure } = state;
        debug_assert!(density > 0.0, "the sound speed divides by a positive density");
        debug_assert!(pressure > 0.0, "an admissible pressure is positive");
        let stiffness = parameters.gamma() * pressure;
        let squared_lower = below(below(stiffness) / density);
        let root_lower = math::sqrt(math::max(squared_lower, 0.0));
        Self {
            normal,
            density,
            pressure,
            sound_lower: math::max(below(root_lower), 0.0),
            sound_upper: root_above(above(above(stiffness) / density)),
        }
    }

    /// An upper bound on the distance `c q` of the outer wave from the state's velocity, for an
    /// upper bound `excess` on p̂/p − 1, or 0 where p̂ ≤ p. It is ∞ where no `f64` bounds it.
    fn wave_distance(self, excess: f64, parameters: EulerParameters) -> f64 {
        debug_assert!(excess >= 0.0, "only the positive part of the excess counts");
        if excess > 0.0 {
            let slope = above(above(parameters.gamma() + 1.0) / (2.0 * parameters.gamma()));
            let factor = root_above(above(1.0 + above(slope * excess)));
            debug_assert!(factor >= 1.0, "no outer wave is slower than sound in its state");
            above(self.sound_upper * factor)
        } else {
            self.sound_upper
        }
    }
}

/// The two sides of a face, ordered by their pressures, and how fast they close in.
#[derive(Clone, Copy)]
struct Collision {
    /// The side of the lower pressure, A.
    low: Side,
    /// The side of the higher pressure, B.
    high: Side,
    /// An upper bound on w = `u_L` − `u_R`.
    closing: f64,
}

impl Collision {
    /// An upper bound on `p̂/p_A` − 1, 0 where it is not positive, or ∞ where no `f64` holds it.
    fn excess_low(self, parameters: EulerParameters) -> f64 {
        let Self { low, high, closing } = self;
        let gamma = parameters.gamma();
        let half = 0.5 * (gamma - 1.0);
        debug_assert!(half > 0.0, "the ratio of specific heats is above 1");
        let ratio = below(low.pressure / high.pressure);
        debug_assert!(ratio < 1.0, "the lower pressure comes first");
        let power_less_one = if ratio > 0.0 {
            let logarithm = below(below(math::log(ratio)));
            below(below(math::expm1(below(below(half * logarithm) / gamma))))
        } else {
            -1.0
        };
        let numerator = above(above(high.sound_upper * -power_less_one) + above(half * closing));
        let weight = math::max(below(1.0 + power_less_one), 0.0);
        let denominator = below(low.sound_lower + below(high.sound_lower * weight));
        if numerator <= 0.0 {
            return 0.0;
        }
        // An infinite growth stands for every one that these bounds cannot limit.
        let growth = if denominator > 0.0 { above(numerator / denominator) } else { f64::INFINITY };
        if !growth.is_finite() {
            return f64::INFINITY;
        }
        let logarithm = above(above(above(above(math::log1p(growth))) * gamma) / half);
        if logarithm > LOG_GROWTH_MAX {
            return f64::INFINITY;
        }
        above(above(math::expm1(logarithm)))
    }

    /// Upper bounds on `p̂/p_A` − 1 and `p̂/p_B` − 1, each 0 where it is not positive.
    fn excesses(self, parameters: EulerParameters) -> [f64; 2] {
        let excess_low = self.excess_low(parameters);
        debug_assert!(excess_low >= 0.0, "only the positive part of the excess counts");
        if excess_low > 0.0 && self.low.pressure < self.high.pressure {
            let ratio = above(self.low.pressure / self.high.pressure);
            debug_assert!(ratio > 0.0, "the pressures are positive");
            let excess_high = above(above(ratio * above(1.0 + excess_low)) - 1.0);
            [excess_low, if excess_high > 0.0 { excess_high } else { 0.0 }]
        } else {
            // Both are 0, or the pressures are equal and the two are one number, with one bound.
            [excess_low, excess_low]
        }
    }
}

/// Speeds that hold every wave of the exact fan between two admissible states, or
/// [`SignalSpeeds::UNBOUNDED`] (module doc, Claim).
///
/// Under (left, right, u) → (right, left, −u) they change places and signs bit for bit: the sides
/// are ordered by their pressures, and by their densities where those are equal, so that the
/// arithmetic does not depend on which one is the left one. Two states with the same pressure and
/// density have the same sound speed, and the same bound on p̂/p − 1 ([`Collision::excesses`]), so
/// that either order gives the same bits.
pub(super) fn wave_bounds(
    left: EulerPrimitive,
    right: EulerPrimitive,
    parameters: EulerParameters,
) -> SignalSpeeds {
    let (side_left, side_right) = (Side::new(left, parameters), Side::new(right, parameters));
    let closing = above(side_left.normal - side_right.normal);
    debug_assert!(closing.is_finite(), "admissible velocities have finite squares");
    let left_lower = if side_left.pressure < side_right.pressure {
        true
    } else if side_right.pressure < side_left.pressure {
        false
    } else {
        side_left.density <= side_right.density
    };
    let (excess_left, excess_right) = if left_lower {
        let [low, high] =
            Collision { low: side_left, high: side_right, closing }.excesses(parameters);
        (low, high)
    } else {
        let [low, high] =
            Collision { low: side_right, high: side_left, closing }.excesses(parameters);
        (high, low)
    };
    let lower = below(side_left.normal - side_left.wave_distance(excess_left, parameters));
    let upper = above(side_right.normal + side_right.wave_distance(excess_right, parameters));
    // `below` turns −∞ into itself and `above` keeps ∞, so an infinite distance stays infinite.
    if lower.is_finite() & upper.is_finite() {
        SignalSpeeds { lower, upper }
    } else {
        SignalSpeeds::UNBOUNDED
    }
}

#[cfg(test)]
mod tests {
    use super::{above, below, wave_bounds};
    use crate::euler::hllc::Hllc;
    use crate::euler::{Euler, EulerParameters, EulerPrimitive};
    use crate::math;
    use crate::riemann::{Hlle, LocalLaxFriedrichs, RiemannSolver};
    use crate::system::{Finite, SignalSpeeds, WaveSpeedBounds};

    /// Two states and the exact speeds of their fan.
    #[derive(Debug)]
    struct Row {
        /// The ratio γ.
        gamma: f64,
        /// The states (ρ, u, p) on the left and on the right.
        sides: [[f64; 3]; 2],
        /// The speeds of the outer waves of the exact solution, rounded away from the fan: the
        /// left one down and the right one up, to the innermost `f64` that a bound may
        /// equal.
        waves: [f64; 2],
        /// The exact bounds, with p̂ for p* and widened to the other state's range, rounded to
        /// nearest.
        bounds: [f64; 2],
        /// The most that a computed bound may lie outside the exact one, as a part of |u| and the
        /// distance of the bound from u.
        margin: f64,
    }

    /// Riemann problems solved in 100-digit decimal arithmetic outside the build, for γ and the
    /// states exactly as `f64` stores them.
    ///
    /// The star pressure is the root of `f_L(p) + f_R(p) = u_L − u_R`, the velocity changes across
    /// the two outer waves (Toro, § 4.2), by bisection in ln p and then Newton's method until a
    /// step is below 10⁻⁷⁵ of p. The waves move at `u ∓ c √((γ + 1)/(2γ) p*/p + (γ − 1)/(2γ))`
    /// where p* is above p, and else at u ∓ c. This module's formula is not used: p̂ enters, in the
    /// published form, only as the first upper end of the bisection and in `bounds`.
    ///
    /// In most rows the shocks are so weak that p* and p̂ agree to rounding. Then only the margin
    /// keeps the bound outside the wave. Rounded to nearest, the published formula gives bounds
    /// inside the fan by 82 units in the last place for the shock that nearly stands still, 302 at
    /// pressures of 1e150, 400 at γ = 1.01, 928 at 1.001, and 6 · 10¹⁰ at 1 + 10⁻¹².
    const ROWS: [Row; 14] = [
        // Sod.
        Row {
            gamma: 1.4,
            sides: [[1.0, 0.0, 1.0], [0.125, 0.0, 0.1]],
            waves: [-1.183_215_956_619_923_2, 1.752_155_732_030_178_2],
            bounds: [-1.183_215_956_619_923_2, 1.762_089_614_076_914],
            margin: 4.0e-15,
        },
        // Toro's test 3, whose upper bound is the left state's u + c.
        Row {
            gamma: 1.4,
            sides: [[1.0, 0.0, 1_000.0], [1.0, 0.0, 0.01]],
            waves: [-37.416_573_867_739_416, 23.517_536_966_903_236],
            bounds: [-37.416_573_867_739_416, 37.416_573_867_739_416],
            margin: 4.0e-15,
        },
        // Two rarefactions, whose heads are u − c and u + c.
        Row {
            gamma: 1.4,
            sides: [[1.75, -0.61, 1.3], [1.26, 0.42, 1.3]],
            waves: [-1.629_803_902_718_557_1, 1.621_850_425_154_663_3],
            bounds: [-1.629_803_902_718_557, 1.621_850_425_154_663],
            margin: 4.0e-15,
        },
        // A weak shock at the largest γ, 5/3.
        Row {
            gamma: EulerParameters::GAMMA_MAX,
            sides: [[1.8, 1.570_13, 2.3], [0.6, 1.57, 2.3]],
            waves: [0.110_773_217_835_368_16, 4.097_680_093_079_369_5],
            bounds: [-0.957_625_148_017_183_5, 4.097_680_093_079_369],
            margin: 4.0e-15,
        },
        // A shock that nearly stands still.
        Row {
            gamma: 1.4,
            sides: [[1.2, -1.93, 2.3], [2.3, -0.65, 0.7]],
            waves: [-3.568_088_316_707_415_3, 0.002_761_755_803_816_137_6],
            bounds: [-3.568_088_316_707_415_3, 0.002_761_755_803_816_162],
            margin: 4.0e-15,
        },
        // Pressures of 1e150.
        Row {
            gamma: 1.4,
            sides: [[1.0, -5.479_79e74, 1.0e150], [2.0, -5.48e74, 1.0e150]],
            waves: [-1.731_202_337_552_058_5e75, 2.886_652_456_412_398e74],
            bounds: [-1.731_202_337_552_058_3e75, 6.352_369_566_199_231e74],
            margin: 4.0e-15,
        },
        // Pressures 5e11 apart, in gases that separate fast.
        Row {
            gamma: 1.4,
            sides: [[0.7, -7.583_25, 3.0e-12], [1.2, -1.11, 1.5]],
            waves: [-7.583_252_456_379_22, 0.212_875_655_532_295_2],
            bounds: [-7.583_252_456_379_219, 0.212_875_655_532_295_18],
            margin: 4.0e-15,
        },
        // γ near 1, down to the smallest above 1.
        Row {
            gamma: 1.01,
            sides: [[1.0, -0.547_975, 1.0], [2.0, -0.548, 1.0]],
            waves: [-1.552_969_921_081_154_5, 0.162_638_723_754_523_4],
            bounds: [-1.552_969_921_081_154_5, 0.457_012_562_112_089],
            margin: 4.0e-15,
        },
        Row {
            gamma: 1.001,
            sides: [[2.8, -0.002_377_34, 1.4], [1.5, -0.002_4, 1.4]],
            waves: [-0.709_842_376_789_741_5, 0.964_181_253_416_303_5],
            bounds: [-0.968_974_708_269_705_6, 0.964_181_253_416_303_5],
            margin: 4.0e-15,
        },
        Row {
            gamma: 1.001,
            sides: [[1.4, -33.588_5, 1.9e-12], [1.7, 0.0, 2.5]],
            waves: [-33.588_501_165_690_15, 1.213_284_312_735_235],
            bounds: [-33.588_501_165_690_15, 1.213_284_312_735_235],
            margin: 4.0e-15,
        },
        Row {
            gamma: 1.000_000_000_001,
            sides: [[2.8, -0.002_377_33, 1.4], [1.5, -0.002_4, 1.4]],
            waves: [-0.709_488_901_462_654_9, 0.963_698_327_842_419_5],
            bounds: [-0.968_491_783_079_779, 0.963_698_327_842_419_5],
            margin: 4.0e-15,
        },
        Row {
            gamma: 1.0 + f64::EPSILON,
            sides: [[0.9, -0.365_974, 1.4], [2.0, -0.366, 1.4]],
            waves: [-1.613_200_909_557_803_3, 0.470_665_245_941_469_1],
            bounds: [-1.613_200_909_557_803_3, 0.881_245_128_924_647_2],
            margin: 4.0e-15,
        },
        // Streams that collide so fast that p̂/p is 5.7e304, near the largest that is bounded.
        Row {
            gamma: 1.001,
            sides: [[1.0, 840.0, 1.0], [1.0, -840.0, 1.0]],
            waves: [-0.421_191_069_443_034_14, 0.421_191_069_443_034_14],
            bounds: [-2.379_544_490_860_635e152, 2.379_544_490_860_635e152],
            margin: 8.0e-13,
        },
        // Subnormal pressures, whose γp has 14 and 13 bits.
        Row {
            gamma: 1.4,
            sides: [[1.0, 1.0e-160, 3.0e-320], [1.0, -1.0e-160, 2.0e-320]],
            waves: [-1.582_879_202_764_537_5e-160, 1.543_868_550_581_384_8e-160],
            bounds: [-2.673_310_738_658_995_3e-160, 3.049_378_745_417_076e-160],
            margin: 2.0e-5,
        },
    ];

    /// The state of density ρ, normal velocity u and pressure p, with no transverse velocity.
    fn state([density, normal, pressure]: [f64; 3]) -> EulerPrimitive {
        EulerPrimitive { density, velocity: [normal, 0.0, 0.0], pressure }
    }

    // Goal: the bounds hold the exact fan, with no tolerance (ADR-0036, point 2), and are no wider
    // than the margin says. Method: `ROWS`, and their mirror images, whose waves are the negated
    // ones.
    #[test]
    fn the_bounds_hold_the_exact_fan() {
        for row in ROWS {
            let parameters = EulerParameters::new(row.gamma);
            let [left, right] = row.sides;
            let mirrored = |[density, normal, pressure]: [f64; 3]| [density, -normal, pressure];
            let speeds = Euler::signal_speeds(state(left), state(right), &parameters);
            let image =
                Euler::signal_speeds(state(mirrored(right)), state(mirrored(left)), &parameters);
            let ([first, last], [exact_lower, exact_upper]) = (row.waves, row.bounds);
            assert!(speeds.lower <= first, "{row:?}: {} bounds the first wave", speeds.lower);
            assert!(speeds.upper >= last, "{row:?}: {} bounds the last wave", speeds.upper);
            assert!(image.lower <= -last, "{row:?}: {} bounds the image", image.lower);
            assert!(image.upper >= -first, "{row:?}: {} bounds the image", image.upper);
            let ([_, normal_left, _], [_, normal_right, _]) = (left, right);
            let scale_left = normal_left.abs() + (speeds.lower - normal_left).abs();
            let scale_right = normal_right.abs() + (speeds.upper - normal_right).abs();
            assert!(exact_lower - speeds.lower <= row.margin * scale_left, "{row:?}: lower");
            assert!(speeds.upper - exact_upper <= row.margin * scale_right, "{row:?}: upper");
        }
    }

    // Goal: `libm`'s functions are within one unit in the last place, as the proof assumes, where
    // their error is large: 0.848 of a unit for `log`, 0.900 for `log1p` and 0.908 for `expm1`. The
    // last two arguments are the worst in the paper that the module doc cites, for Musl's `log1p`
    // and for Musl's and FreeBSD's `expm1`, and the first is the worst that random searches found.
    // Method: the exact values, in 60-digit decimal arithmetic, lie between the two neighbouring
    // `f64`s given here.
    #[test]
    fn libm_is_within_one_unit() {
        let cases = [
            ("log", math::log(1.406_507_635_266_471_2), 0.341_109_777_490_786_9),
            ("log1p", math::log1p(-0.292_919_794_974_791_37), -0.346_611_175_354_084_03),
            ("expm1", math::expm1(0.346_676_940_103_486_1), 0.414_359_728_648_175_9),
        ];
        for (name, value, exact_below) in cases {
            let exact_above = f64::next_up(exact_below);
            assert!(value >= exact_below, "{name}: {value:e} is less than one unit below");
            assert!(value <= exact_above, "{name}: {value:e} is less than one unit above");
            assert!(below(below(value)) <= exact_below, "{name}: two steps down cover the error");
            assert!(above(above(value)) >= exact_above, "{name}: two steps up cover the error");
        }
    }

    // Goal: where the bounds are finite and the physical flux is too large for an `f64`, each
    // solver returns a flux that is not finite with a false flag, in every build, with no panic.
    // Method, by the case:
    // - ρ = 1, u = 1e105 and p = 1e210 on both sides, whose energy flux is 4e315, and its mirror
    //   image;
    // - that image on the right of a gas at rest, where only the right side's flux overflows;
    // - at γ = 1.01, a gas at rest whose energy overflows too: p = 1e307 gives E = 1e309;
    // - a gas of ρ = 1.2e308 and p = 1e300 that moves at 1.5 along the face, where the physical
    //   flux is finite, (0, p, 0, 0, 0), and only the transverse momentum of 1.8e308 overflows.
    #[test]
    fn a_flux_too_large_for_an_f64_clears_the_flag() {
        let (rightward, leftward) = ([1.0, 1.0e105, 1.0e210], [1.0, -1.0e105, 1.0e210]);
        let sheared =
            EulerPrimitive { density: 1.2e308, velocity: [0.0, 1.5, 0.0], pressure: 1.0e300 };
        let cases = [
            (1.4, [rightward; 2].map(state)),
            (1.4, [leftward; 2].map(state)),
            (1.4, [[1.0, 0.0, 1.0e200], leftward].map(state)),
            (1.01, [[1.0, 0.0, 1.0e307]; 2].map(state)),
            (1.4, [sheared; 2]),
        ];
        for (gamma, sides) in cases {
            let parameters = EulerParameters::new(gamma);
            let [left, right] = sides;
            let SignalSpeeds { lower, upper } = Euler::signal_speeds(left, right, &parameters);
            assert!(lower.is_finite() & upper.is_finite(), "{sides:?}: [{lower:e}, {upper:e}]");
            let faces = [
                <LocalLaxFriedrichs as RiemannSolver<Euler>>::flux(left, right, &parameters),
                <Hlle as RiemannSolver<Euler>>::flux(left, right, &parameters),
                Hllc::flux(left, right, &parameters),
            ];
            for (face, solver) in faces.into_iter().zip(["LLF", "HLLE", "HLLC"]) {
                assert!(!face.checks_pass, "{solver}, {sides:?}: the flag");
                assert!(!face.flux.is_finite(), "{solver}, {sides:?}: {:?}", face.flux);
            }
        }
    }

    // Goal: where p̂/`p_A` or the bound on a sound speed is too large for an `f64`, the bounds are
    // the unbounded ones, in every build, with no panic, and the solvers refuse the face by their
    // flags. Method: the issue's streams at ±1000 and γ = 1.001, whose ln(p̂/p) is 811; faster
    // ones, whose physical flux is too large for an `f64` too; a sound speed whose square is one
    // step below the largest `f64`; a γp that rounds to the largest `f64`, though its sound speed
    // is 1.3e4; pressures 1e620 apart, between which p̂ lies; and the smallest pressure and a
    // squared sound speed of 4e-324, whose lower bounds are 0. Just inside, at ±846, where
    // ln(p̂/p) is 706, the bounds are finite.
    #[test]
    fn a_pressure_too_large_for_an_f64_is_unbounded() {
        let tiny = 1.0 / 1024.0;
        let cases = [
            (1.001, [[1.0, 1000.0, 1.0], [1.0, -1000.0, 1.0]]),
            (1.001, [[1.0, 1.0e103, 1.0], [1.0, -1.0e103, 1.0]]),
            (1.4, [[1.0, 1.0e120, 1.0], [1.0, -1.0e120, 1.0]]),
            (1.5, [[tiny, 0.0, tiny * (f64::MAX / 1.5).next_down()], [1.0, 0.0, 1.0]]),
            (1.2, [[1.0e300, 0.0, 1.498_077_612_385_263_1e308]; 2]),
            (1.001, [[1.0, 0.0, 1.0e-320], [1.0, 0.0, 1.0e300]]),
            (1.4, [[1.0, 0.0, 5.0e-324]; 2]),
            (1.4, [[1.0e308, 0.0, 3.0e-16]; 2]),
        ];
        for (gamma, sides) in cases {
            let parameters = EulerParameters::new(gamma);
            let [left, right] = sides.map(state);
            let speeds = wave_bounds(left, right, parameters);
            assert!(speeds.is_unbounded(), "{left:?}, {right:?}: {speeds:?}");
            let llf = <LocalLaxFriedrichs as RiemannSolver<Euler>>::flux(left, right, &parameters);
            let hlle = <Hlle as RiemannSolver<Euler>>::flux(left, right, &parameters);
            assert!(!llf.checks_pass, "{left:?}, {right:?}: LLF's flag");
            assert!(!hlle.checks_pass, "{left:?}, {right:?}: HLLE's flag");
            let hllc = Hllc::flux(left, right, &parameters);
            assert!(!hllc.checks_pass, "{left:?}, {right:?}: HLLC's flag");
        }
        let (left, right) = (state([1.0, 846.0, 1.0]), state([1.0, -846.0, 1.0]));
        let SignalSpeeds { lower, upper } = wave_bounds(left, right, EulerParameters::new(1.001));
        assert!(lower.is_finite(), "the lower bound just inside is finite: {lower:e}");
        assert!(upper.is_finite(), "the upper bound just inside is finite: {upper:e}");
    }
}
