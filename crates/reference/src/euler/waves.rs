//! The exact cell averages of the smooth waves of the Euler equations (the M2 plan, The
//! references, Problems).
//!
//! On each wave every primitive variable is a polynomial of φ(ξ) = 16 y² (1 − y)², y the part of ξ
//! in its period, and keeps its value along the characteristic x = ξ + t s(ξ) at the speed
//! s = 1 + b φ. The entropy wave and the shear wave have b = 0. The simple wave has
//! c₀ = 1 + a φ with a = 1/16 and s = u₀ + c₀ = 6 c₀ − 5, so b = 6a = ⅜ (Toro, Chapter 3; FVM
//! §13.8).
//!
//! So with J = 1 + t b φ′(ξ) and dx = J dξ, the integral of a conserved variable U over a cell is
//! that of U J between the feet of the cell's edges, a polynomial in ξ on each period, of degree 31
//! at most. The feet solve ξ + t s(ξ) = x, which is the equation of a smooth Burgers profile with
//! the offset 1 and the bump b, so `crate::burgers` finds them, by bisection with a named iteration
//! limit and an assertion that it converged. For b = 0 they are x − t, in no steps.
//!
//! A polynomial on a piece of a cell is held by its Bernstein coefficients there ([`Polynomial`]),
//! whose mean is its mean. The products that make U J have terms of one sign, but for the factor
//! 1 − 2y of φ′, so nothing large cancels, and everything is arithmetic, as `crate::thresholds`
//! requires. Each average is within `crate::thresholds::EULER_SMOOTH_AVERAGE_ROUNDING` · N · ε of
//! the exact one.

use base::index::CellCount;

use super::exact::{GAMMA, component, larger, smaller};
use super::smooth::SmoothWave;
use crate::burgers::exact::{FOOT_ITERATIONS, Point, Smooth, foot};
use crate::checks::invariants::sum_compensated;
use crate::contract::EulerVariable;

/// The bump a of the simple wave's sound speed, c₀ = 1 + a φ.
pub(crate) const SOUND_BUMP: f64 = 0.0625;

/// The bump of the entropy wave's and the shear wave's density, ρ₀ = 1 + ½ φ.
pub(crate) const DENSITY_BUMP: f64 = 0.5;

/// The bumps of the shear wave's transverse velocities, v₀ = ¼ φ and w₀ = −⅛ φ.
pub(crate) const SHEAR_BUMPS: [f64; 2] = [0.25, -0.125];

/// The most cells an exact average is computed for, so that N is exact and a cell's edges are
/// whole multiples of 1/N.
const CELLS_LIMIT: u32 = 1 << 20;

/// A polynomial of degree n on a piece of the line, by its Bernstein coefficients there, `b_j`
/// scaled by the binomial C(n, j). In this form a product's coefficients are the convolution of
/// its factors'.
#[derive(Clone, Debug)]
struct Polynomial {
    /// The scaled coefficients C(n, j) `b_j`, for j from 0 to n.
    scaled: Box<[f64]>,
}

/// The binomials C(n, j) for j from 0 to n, each exact: n is far below the 57 at which one would
/// need more than 53 bits.
fn binomials(degree: u32) -> Box<[f64]> {
    assert!(degree <= 40, "the binomials of degree {degree} are exact");
    let mut binomial = 1.0;
    let row: Box<[f64]> = (0..=degree)
        .map(|place| {
            let own = binomial;
            binomial = binomial * f64::from(degree - place) / f64::from(place + 1);
            own
        })
        .collect();
    assert_eq!(row.last(), Some(&1.0), "C(n, n) = 1");
    row
}

impl Polynomial {
    /// The constant `value`.
    fn constant(value: f64) -> Self {
        assert!(value.is_finite(), "a coefficient is finite");
        Self { scaled: Box::new([value]) }
    }

    /// The linear function with the values `ends` at the ends of the piece.
    fn linear(ends: [f64; 2]) -> Self {
        assert!(ends.iter().all(|value| value.is_finite()), "a coefficient is finite");
        Self { scaled: Box::new(ends) }
    }

    /// The degree n.
    fn degree(&self) -> u32 {
        let coefficients = CellCount::from_usize(self.scaled.len()).value();
        assert!(coefficients >= 1, "a polynomial has a coefficient");
        coefficients - 1
    }

    /// The product with `other`.
    fn times(&self, other: &Self) -> Self {
        assert!(self.degree() + other.degree() <= 40, "within the exact binomials");
        let mut scaled = vec![0.0; self.scaled.len() + other.scaled.len() - 1];
        for (shift, own) in self.scaled.iter().enumerate() {
            for (total, factor) in scaled.iter_mut().skip(shift).zip(&other.scaled) {
                *total += own * factor;
            }
        }
        let product = Self { scaled: scaled.into() };
        assert_eq!(product.degree(), self.degree() + other.degree(), "the degrees add");
        product
    }

    /// The composition of c + b · with this polynomial, c and b the `shape`'s offset and bump; a
    /// constant if b = 0.
    fn shaped(&self, shape: Smooth) -> Self {
        let Smooth { offset, bump } = shape;
        assert!(offset.is_finite(), "the offset {offset} is finite");
        assert!(bump.is_finite(), "the bump {bump} is finite");
        if bump.abs() > 0.0 {
            let ones = binomials(self.degree());
            let scaled = ones.iter().zip(&self.scaled).map(|(one, own)| offset * one + bump * own);
            Self { scaled: scaled.collect() }
        } else {
            Self::constant(offset)
        }
    }

    /// The mean over the piece: the mean of the Bernstein coefficients.
    fn mean(&self) -> f64 {
        let degree = self.degree();
        let ones = binomials(degree);
        let sum = sum_compensated(self.scaled.iter().zip(&ones).map(|(own, one)| own / one));
        assert!(sum.is_finite(), "the mean of finite coefficients is finite");
        sum / f64::from(degree + 1)
    }
}

/// The primitive variables ρ, u, v, w and p on a piece.
#[derive(Clone, Debug)]
struct Primitives {
    /// The density ρ.
    density: Polynomial,
    /// The velocity u, v and w.
    velocity: [Polynomial; 3],
    /// The pressure p.
    pressure: Polynomial,
}

impl SmoothWave {
    /// The bump b of the characteristics' speed s = 1 + b φ.
    fn speed_bump(self) -> f64 {
        let bump = match self {
            Self::Entropy | Self::Shear => 0.0,
            Self::Simple => 6.0 * SOUND_BUMP,
        };
        assert!(bump <= 0.75, "within the profiles whose feet Burgers' bisection finds");
        bump
    }

    /// The speed s = 1 + b φ of the characteristics, as the Burgers profile whose feet are the
    /// wave's.
    pub(crate) fn speed(self) -> Smooth {
        let speed = Smooth { offset: 1.0, bump: self.speed_bump() };
        let (least, _) = speed.range();
        assert!(least >= 1.0, "every characteristic moves right");
        speed
    }

    /// The primitive variables on a piece on which φ is `profile`.
    fn primitives(self, profile: &Polynomial) -> Primitives {
        // The polynomial c + b φ.
        let shaped = |offset: f64, bump: f64| profile.shaped(Smooth { offset, bump });
        let [second, third] = SHEAR_BUMPS;
        let still = Polynomial::constant(0.0);
        let primitives = match self {
            Self::Entropy => Primitives {
                density: shaped(1.0, DENSITY_BUMP),
                velocity: [shaped(1.0, 0.0), still.clone(), still],
                pressure: shaped(1.0, 0.0),
            },
            Self::Shear => Primitives {
                density: shaped(1.0, DENSITY_BUMP),
                velocity: [shaped(1.0, 0.0), shaped(0.0, second), shaped(0.0, third)],
                pressure: shaped(1.0, 0.0),
            },
            Self::Simple => {
                let sound = shaped(1.0, SOUND_BUMP);
                let square = sound.times(&sound);
                let density = square.times(&square).times(&sound);
                Primitives {
                    pressure: density
                        .times(&square)
                        .shaped(Smooth { offset: 0.0, bump: GAMMA.recip() }),
                    velocity: [shaped(0.0, 5.0 * SOUND_BUMP), still.clone(), still],
                    density,
                }
            }
        };
        assert!(primitives.density.mean() > 0.0, "the density is positive");
        assert!(primitives.pressure.mean() > 0.0, "the pressure is positive");
        primitives
    }

    /// The means of the conserved variables times J over the part [`start`, `end`] of a period, at
    /// `time`.
    fn means(self, part: Part, time: f64) -> [f64; 5] {
        let Part { start, end } = part;
        assert!(start >= 0.0, "a part starts in its period, not at {start}");
        assert!(end <= 1.0, "and ends in it, not at {end}");
        let place = Polynomial::linear([start, end]);
        let beyond = Polynomial::linear([1.0 - start, 1.0 - end]);
        let slope = Polynomial::linear([1.0 - 2.0 * start, 1.0 - 2.0 * end]);
        // Here φ = 16 (y (1 − y))² and φ′ = 32 y (1 − y)(1 − 2y).
        let product = place.times(&beyond);
        let profile = product.times(&product).shaped(Smooth { offset: 0.0, bump: 16.0 });
        let stretch = 32.0 * (time * self.speed_bump());
        let jacobian = product.times(&slope).shaped(Smooth { offset: 1.0, bump: stretch });
        let Primitives { density, velocity, pressure } = self.primitives(&profile);
        let mass = density.times(&jacobian);
        let momenta = velocity.each_ref().map(|part_velocity| mass.times(part_velocity));
        let [first, second, third] = &momenta;
        let [along, across, upward] = &velocity;
        let motion = sum_compensated(
            [first.times(along), second.times(across), third.times(upward)].iter().map(|square| {
                let mean = square.mean();
                assert!(mean >= 0.0, "a kinetic energy is not negative");
                mean
            }),
        );
        let internal = pressure.times(&jacobian).mean() / (GAMMA - 1.0);
        let energy = internal + 0.5 * motion;
        assert!(energy > 0.0, "a gas has a positive energy");
        [mass.mean(), first.mean(), second.mean(), third.mean(), energy]
    }

    /// The averages of the conserved variables over the `cell` whose edges' characteristics start
    /// at the feet `start` and `end`, on `cells` cells at `time`: N times the integral of U J over
    /// each period's part of [`start`, `end`].
    fn average(self, cell: Part, cells: f64, Time(time): Time) -> [f64; 5] {
        let Part { start, end } = cell;
        assert!(start < end, "the feet [{start}, {end}] keep the order of the edges");
        assert!(cells >= 1.0, "a grid has cells");
        let mut average = [0.0; 5];
        // #[gamma::skip(collection.reverse_array, reason = "at most two periods add a part")]
        let periods = [-1.0, 0.0, 1.0];
        for period in periods {
            let (from, until) = (larger(start, period), smaller(end, period + 1.0));
            // #[gamma::skip(relational.ge_to_gt, reason = "an empty part adds 0")]
            if from >= until {
                continue;
            }
            let share = cells * (until - from);
            let means = self.means(Part { start: from - period, end: until - period }, time);
            for (total, mean) in average.iter_mut().zip(means) {
                *total += share * mean;
            }
        }
        let [density, .., energy] = average;
        assert!(density > 0.0, "a gas has a density, not {density}");
        assert!(energy > 0.0, "a gas has an energy, not {energy}");
        average
    }
}

/// An interval of ξ, or of its part y in a period.
#[derive(Clone, Copy, Debug)]
struct Part {
    /// The left end.
    start: f64,
    /// The right end.
    end: f64,
}

/// The time t, a type of its own so that it cannot be swapped with N.
#[derive(Clone, Copy, Debug)]
struct Time(f64);

/// The exact cell averages of `wave` at `time` on `cells` cells, cell i over [i/N, (i + 1)/N): the
/// five conserved variables in the order of [`EulerVariable::ALL`], for a problem along x.
///
/// N is a power of two, from 4 to [`CELLS_LIMIT`], and `time` lies in [0, ¼], for which the
/// rounding is bounded and before the simple wave breaks.
pub(crate) fn exact_smooth_averages(
    wave: SmoothWave,
    cells: CellCount,
    time: f64,
) -> [Box<[f64]>; 5] {
    let count = cells.value();
    assert!((0.0..=0.25).contains(&time), "the averages' rounding is bounded up to t = 1/4");
    assert!(count >= 4, "the rounding bound needs at least 4 cells, got {count}");
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    assert!(count <= CELLS_LIMIT, "at most {CELLS_LIMIT} cells, got {count}");
    let (speed, scale) = (wave.speed(), f64::from(count));
    let feet: Box<[f64]> = (0..=count)
        .map(|edge| {
            let point = Point { position: f64::from(edge) / scale, time };
            foot(speed, point, FOOT_ITERATIONS).position
        })
        .collect();
    let averages: Box<[[f64; 5]]> = feet
        .windows(2)
        .map(|pair| {
            let &[start, end] = pair else { unreachable!("a window of two holds two feet") };
            wave.average(Part { start, end }, scale, Time(time))
        })
        .collect();
    assert_eq!(averages.len(), cells.to_usize(), "one average per cell");
    EulerVariable::ALL
        .map(|variable| averages.iter().map(|average| component(*average, variable)).collect())
}

#[cfg(test)]
mod edge_tests;
