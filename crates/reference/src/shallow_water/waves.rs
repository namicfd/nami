//! The exact cell averages of the smooth waves of the shallow water equations over a flat bed (the
//! M3 plan, The references, Problems), from which `super::bed` makes those of the wave on a slope.
//!
//! On each wave every primitive variable is a function of φ(ξ) = 16 y² (1 − y)², y the part of ξ in
//! its period, and keeps its value along the characteristic x = ξ + t s(ξ) at the speed
//! s = c + b φ. The shear wave has s = u = ½. The simple wave has c₀ = 1 + a φ with a = ⅛ and
//! s = u₀ + c₀ = 3 c₀ − 2, so s = 1 + 3a φ.
//!
//! So with J = 1 + t b φ′(ξ) and dx = J dξ, the integral of a conserved variable U over a cell is
//! that of U J between the feet of the cell's edges, a polynomial in ξ on each period, of degree 15
//! at most: hu = 2 c₀² (c₀ − 1)/g has the degree 12, and J the degree 3. The Gauss–Legendre rule on
//! eight nodes ([`NODES`]) integrates such a polynomial exactly, so the averages are exact but for
//! rounding, with arithmetic only, as `crate::thresholds` requires. The feet solve ξ + t s(ξ) = x,
//! which is the equation of a smooth Burgers profile with the offset c and the bump b, so
//! `crate::burgers` finds them, by bisection with a named iteration limit and an assertion that it
//! converged. For b = 0 they are x − t s, in no steps.
//!
//! Each average is within `crate::thresholds::SHALLOW_WATER_SMOOTH_AVERAGE_ROUNDING` · N · ε of the
//! exact one.

use base::index::CellCount;

use super::bed::{slope_averages, steady_averages};
use super::exact::{GRAVITY, State, component};
use super::smooth::SmoothWave;
use crate::burgers::exact::{FOOT_ITERATIONS, Point, Smooth, foot};
use crate::contract::ShallowWaterVariable;
use crate::euler::exact::{larger, smaller};

/// The bump a of the simple wave's celerity, c₀ = 1 + a φ.
pub(crate) const CELERITY_BUMP: f64 = 0.125;

/// The normal velocity u of the shear wave.
pub(crate) const SHEAR_VELOCITY: f64 = 0.5;

/// The most cells an exact average is computed for, so that N is exact and a cell's edges are
/// whole multiples of 1/N.
const CELLS_LIMIT: u32 = 1 << 20;

/// The Gauss–Legendre rule on eight nodes: for each pair ±x of nodes in [−1, 1], x and the share of
/// each of the two in the mean, half its weight.
///
/// The nodes are the roots of the Legendre polynomial P₈ and a share is 1/((1 − x²) P₈′(x)²), each
/// correctly rounded from a 60-digit evaluation. `super::tests` holds the rule to the means of the
/// powers up to x¹⁵, which determine it.
pub(crate) const NODES: [(f64, f64); 4] = [
    (0.183_434_642_495_649_8, 0.181_341_891_689_181),
    (0.525_532_409_916_329, 0.156_853_322_938_943_63),
    (0.796_666_477_413_626_7, 0.111_190_517_226_687_24),
    (0.960_289_856_497_536_3, 0.050_614_268_145_188_13),
];

/// An interval of ξ, or of its part y in a period.
#[derive(Clone, Copy, Debug)]
pub(super) struct Part {
    /// The left end.
    pub(super) start: f64,
    /// The right end.
    pub(super) end: f64,
}

/// The means of the four `values` of a place over `part`, by the rule of [`NODES`].
pub(super) fn mean_over<V: Fn(f64) -> [f64; 4]>(part: Part, values: V) -> [f64; 4] {
    let Part { start, end } = part;
    assert!(start < end, "the part [{start}, {end}] has a length");
    let mut means = [0.0; 4];
    let nodes = NODES.into_iter().flat_map(|(node, share)| [(-node, share), (node, share)]);
    for (node, share) in nodes {
        let place = start + (end - start) * f64::midpoint(1.0, node);
        for (total, value) in means.iter_mut().zip(values(place)) {
            *total += share * value;
        }
    }
    assert!(means.iter().all(|mean| mean.is_finite()), "finite values have a mean");
    means
}

/// The time t, a type of its own so that it cannot be swapped with N.
#[derive(Clone, Copy, Debug)]
struct Time(f64);

impl SmoothWave {
    /// The speed s = c + b φ of the characteristics, as the Burgers profile whose feet are the
    /// wave's.
    pub(crate) fn speed(self) -> Smooth {
        let speed = match self {
            Self::Shear => Smooth { offset: SHEAR_VELOCITY, bump: 0.0 },
            Self::Simple => Smooth { offset: 1.0, bump: 3.0 * CELERITY_BUMP },
            Self::Steady | Self::Slope => unreachable!("{self:?} is not a wave over a flat bed"),
        };
        let (least, _) = speed.range();
        assert!(least > 0.0, "every characteristic moves right");
        assert!(speed.bump <= 0.75, "within the profiles whose feet Burgers' bisection finds");
        speed
    }

    /// The state where φ is `profile`.
    fn state(self, profile: f64) -> State {
        assert!((0.0..=1.0).contains(&profile), "φ = {profile} lies in [0, 1]");
        let state = match self {
            Self::Shear => State { depth: GRAVITY.recip(), velocity: [SHEAR_VELOCITY, profile] },
            Self::Simple => {
                let celerity = 1.0 + CELERITY_BUMP * profile;
                let depth = celerity * celerity / GRAVITY;
                State { depth, velocity: [2.0 * CELERITY_BUMP * profile, 0.0] }
            }
            Self::Steady | Self::Slope => unreachable!("{self:?} is not a wave over a flat bed"),
        };
        assert!(state.depth > 0.0, "the waves have water");
        state
    }

    /// The means of the conserved variables times J over the part [`start`, `end`] of a period, at
    /// `time`, by the rule of [`NODES`].
    fn means(self, part: Part, Time(time): Time) -> [f64; 4] {
        let Part { start, end } = part;
        assert!(start >= 0.0, "a part starts in its period, not at {start}");
        assert!(end <= 1.0, "and ends in it, not at {end}");
        // Here φ = 16 (y (1 − y))² and φ′ = 32 y (1 − y)(1 − 2y).
        let stretch = 32.0 * (time * self.speed().bump);
        mean_over(part, |place| {
            let product = place * (1.0 - place);
            let jacobian = 1.0 + stretch * (product * (1.0 - 2.0 * place));
            assert!(jacobian > 0.7, "the wave has not broken: J = {jacobian}");
            self.state(16.0 * (product * product)).conserved().map(|value| value * jacobian)
        })
    }

    /// The averages of the conserved variables over the `cell` whose edges' characteristics start
    /// at the feet `start` and `end`, on `cells` cells at `time`: N times the integral of U J over
    /// each period's part of [`start`, `end`].
    fn average(self, cell: Part, cells: f64, time: Time) -> [f64; 4] {
        let Part { start, end } = cell;
        assert!(start < end, "the feet [{start}, {end}] keep the order of the edges");
        assert!(cells >= 1.0, "a grid has cells");
        let mut average = [0.0; 4];
        // #[gamma::skip(collection.reverse_array, reason = "at most two periods add a part")]
        let periods = [-1.0, 0.0, 1.0];
        for period in periods {
            let (from, until) = (larger(start, period), smaller(end, period + 1.0));
            if from >= until {
                continue;
            }
            let share = cells * (until - from);
            let means = self.means(Part { start: from - period, end: until - period }, time);
            for (total, mean) in average.iter_mut().zip(means) {
                *total += share * mean;
            }
        }
        let [depth, ..] = average;
        assert!(depth > 0.0, "the waves have water, not a depth of {depth}");
        average
    }
}

/// The exact cell averages of `wave` at `time` on `cells` cells, cell i over [i/N, (i + 1)/N): the
/// four variables in the order of [`ShallowWaterVariable::ALL`], for a problem along x.
///
/// N is a power of two, from 4 to [`CELLS_LIMIT`], and `time` lies in [0, ¼], for which the
/// rounding is bounded and before the simple wave breaks. `super::bed` asks more of both for its
/// two solutions.
pub(crate) fn exact_smooth_averages(
    wave: SmoothWave,
    cells: CellCount,
    time: f64,
) -> [Box<[f64]>; 4] {
    let count = cells.value();
    assert!((0.0..=0.25).contains(&time), "the averages' rounding is bounded up to t = 1/4");
    assert!(count >= 4, "the rounding bound needs at least 4 cells, got {count}");
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    assert!(count <= CELLS_LIMIT, "at most {CELLS_LIMIT} cells, got {count}");
    let averages = match wave {
        SmoothWave::Shear | SmoothWave::Simple => flat_averages(wave, count, time),
        SmoothWave::Steady => steady_averages(cells),
        SmoothWave::Slope => slope_averages(cells, time),
    };
    assert_eq!(averages.len(), cells.to_usize(), "one average per cell");
    ShallowWaterVariable::ALL
        .map(|variable| averages.iter().map(|average| component(*average, variable)).collect())
}

/// The averages of `wave`, one over a flat bed, on `count` cells at `time`.
pub(super) fn flat_averages(wave: SmoothWave, count: u32, time: f64) -> Box<[[f64; 4]]> {
    assert!(count > 0, "a grid has cells");
    assert!(time >= 0.0, "the wave is known from t = 0 on, not at {time}");
    let (speed, scale) = (wave.speed(), f64::from(count));
    let feet: Box<[f64]> = (0..=count)
        .map(|edge| {
            let point = Point { position: f64::from(edge) / scale, time };
            foot(speed, point, FOOT_ITERATIONS).position
        })
        .collect();
    assert!(feet.is_sorted(), "the feet keep the order of the edges");
    feet.windows(2)
        .map(|pair| {
            let &[start, end] = pair else { unreachable!("a window of two holds two feet") };
            wave.average(Part { start, end }, scale, Time(time))
        })
        .collect()
}

#[cfg(test)]
mod edge_tests;
