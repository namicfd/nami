//! The exact cell averages of inviscid Burgers' equation, ∂u/∂t + ∂(½u²)/∂x = 0, on [0, 1)
//! with periodic boundaries (the plan's "The references", Problems).
//!
//! Both kinds of profile are averaged with arithmetic only, with neither `libm` nor
//! `kernels::math`, as `crate::thresholds` requires:
//!
//! - **smooth,** u₀(y) = c + b · 16 y² (1 − y)² extended with period 1, before it breaks. Along a
//!   characteristic x = ξ + t u₀(ξ) and u = u₀(ξ), so with dx = (1 + t u₀′(ξ)) dξ the integral of u
//!   over a cell is [U₀(ξ) + ½ t u₀(ξ)²] between the feet of its edges, where U₀ is the
//!   antiderivative of the periodic extension, U₀(ξ + 1) = U₀(ξ) + m with m = c + 8b/15 the mass of
//!   a period. Every term is a polynomial. The feet solve ξ + t u₀(ξ) = x, whose left side
//!   increases in ξ before the profile breaks, by bisection with a named iteration limit
//!   ([`FOOT_ITERATIONS`]) and an assertion that it converged;
//! - **Riemann,** `u_A` on [0, ½) and `u_B` on [½, 1), until its two waves meet: one at x = ½
//!   between `u_A` and `u_B`, one at x = 0 between `u_B` and `u_A`. A wave whose left state is
//!   above its right one is a shock at the Rankine–Hugoniot speed ½(`u_L` + `u_R`) (FVM §11.8), and
//!   else a centred rarefaction u = (x − x₀)/t between x₀ + `u_L` t and x₀ + `u_R` t (FVM §11.10).
//!   Between the waves the states are constant, so every cell's integral is a sum of rectangles and
//!   of trapezoids of the fan, each the length times the value at its midpoint.
//!
//! Each average is within `crate::thresholds::BURGERS_EXACT_AVERAGE_ROUNDING` · N · ε of the
//! exact one.

use base::index::CellCount;

use crate::checks::invariants::sum_compensated;

/// The most bisection steps of a foot (AGENTS.md, non-negotiable 1): the bracket starts t |b|
/// wide, 2⁻³ on the runs (t = ¼, |b| = ½) and at most 2⁻² for every profile the tests average
/// (|b| ≤ ¾), and halves per step, so it reaches [`FOOT_WIDTH`] = 2⁻⁵⁰ within 47 steps on the
/// runs and 48 in all; 64 leaves room.
pub(crate) const FOOT_ITERATIONS: u32 = 64;

/// The width of the bracket at which a foot has converged: 2⁻⁵⁰, four ulps of a foot of
/// magnitude 1 to 2 and more for smaller ones, which bisection reaches since halving an
/// interval wider than two ulps narrows it.
pub(crate) const FOOT_WIDTH: f64 = 4.0 * f64::EPSILON;

/// The most cells an exact average is computed for, so that N is exact and a cell's edges are
/// whole multiples of 1/N.
const CELLS_LIMIT: u32 = 1 << 20;

/// A smooth profile u₀(y) = `offset` + `bump` · 16 y² (1 − y)², extended with period 1.
///
/// Its range is [`offset`, `offset` + `bump`] for a positive bump, and the reverse for a
/// negative one; it has no sonic point if the range excludes 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Smooth {
    /// The value c at the wrap, y = 0.
    pub(crate) offset: f64,
    /// The height b of the bump at y = ½ above the offset, either sign.
    pub(crate) bump: f64,
}

/// A point (x, t) of space-time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Point {
    /// The position x.
    pub(crate) position: f64,
    /// The time t, not negative.
    pub(crate) time: f64,
}

/// The two states of a Riemann problem: `u_A` on [0, ½) and `u_B` on [½, 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct States {
    /// The state `u_A` on [0, ½).
    pub(crate) left: f64,
    /// The state `u_B` on [½, 1).
    pub(crate) right: f64,
}

/// The shape of an initial profile, private to `reference`: a scheme receives only cell
/// averages, so it cannot evaluate the exact solution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shape {
    /// A smooth profile, exact before it breaks.
    Smooth(Smooth),
    /// The two states `u_A` on [0, ½) and `u_B` on [½, 1), exact before their waves meet.
    Riemann(States),
}

impl Smooth {
    /// The least and the largest value of the profile, in that order.
    pub(crate) fn range(self) -> (f64, f64) {
        assert!(self.offset.is_finite(), "the offset {} is finite", self.offset);
        assert!(self.bump.is_finite(), "the bump {} is finite", self.bump);
        let top = self.offset + self.bump;
        // #[gamma::skip(relational.ge_to_gt, reason = "a zero bump gives equal ends")]
        if self.bump >= 0.0 { (self.offset, top) } else { (top, self.offset) }
    }

    /// The mass m = c + 8b/15 of one period, ∫₀¹ u₀ dy.
    pub(crate) fn mass(self) -> f64 {
        let mass = self.offset + 8.0 * self.bump / 15.0;
        assert!(mass.is_finite(), "the mass of a finite profile is finite");
        let (least, largest) = self.range();
        assert!((least..=largest).contains(&mass), "the mass lies in the profile's range");
        mass
    }

    /// The value u₀(ξ) of the profile, for ξ in [−1, 2).
    pub(crate) fn value(self, position: f64) -> f64 {
        let (_, within) = split_period(position);
        let product = within * (1.0 - within);
        let value = self.offset + self.bump * (16.0 * product * product);
        assert!(value.is_finite(), "u₀({position}) is finite");
        let (least, largest) = self.range();
        assert!((least..=largest).contains(&value), "u₀({position}) lies in the range");
        value
    }

    /// The antiderivative U₀(ξ) of the periodic extension, with U₀(0) = 0, for ξ in [−1, 2):
    /// n m + c y + b (8/15) y³ (10 − 15 y + 6 y²) for ξ = n + y.
    pub(crate) fn antiderivative(self, position: f64) -> f64 {
        let (periods, within) = split_period(position);
        let cubed = within * within * within;
        let bump_integral = 8.0 / 15.0 * cubed * ((6.0 * within - 15.0) * within + 10.0);
        let value = periods * self.mass() + self.offset * within + self.bump * bump_integral;
        assert!(value.is_finite(), "U₀({position}) is finite");
        value
    }
}

/// Splits ξ in [−1, 2) into its period n in {−1, 0, 1} and the part y = ξ − n in [0, 1].
///
/// y is exact for ξ in [0, 1); otherwise it rounds once, and may round to 1 for ξ just below 0,
/// where u₀ and U₀ − n m are continuous, so the rounding moves them by at most one ulp of y
/// times their slope.
fn split_period(position: f64) -> (f64, f64) {
    assert!((-1.0..2.0).contains(&position), "the foot {position} lies in [−1, 2)");
    let periods = if position < 0.0 {
        -1.0
    } else if position < 1.0 {
        0.0
    } else {
        1.0
    };
    let within = position - periods;
    assert!((0.0..=1.0).contains(&within), "the part {within} of {position} lies in [0, 1]");
    (periods, within)
}

/// A foot of a characteristic, as bisection found it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Foot {
    /// The foot ξ, within [`FOOT_WIDTH`] of where the computed ξ + t u₀(ξ) − x changes sign.
    pub(crate) position: f64,
    /// The bisection steps it took, at most the limit it was given.
    pub(crate) iterations: u32,
}

/// The foot ξ of the characteristic through x at time t: ξ + t u₀(ξ) = x, by bisection in at
/// most `limit` steps.
///
/// The left side increases in ξ while 1 + t u₀′ > 0, before the profile breaks, and the root
/// lies in [x − t max u₀, x − t min u₀]. At t = 0 the bracket is the point x, so the foot is x
/// exactly.
///
/// # Panics
///
/// If the bracket is still wider than [`FOOT_WIDTH`] after `limit` steps.
pub(crate) fn foot(profile: Smooth, point: Point, limit: u32) -> Foot {
    let Point { position: edge, time } = point;
    assert!(time >= 0.0, "the time {time} is not negative");
    assert!((0.0..=1.0).contains(&edge), "the cell edge {edge} lies in [0, 1]");
    let (least, largest) = profile.range();
    let mut low = edge - time * largest;
    let mut high = edge - time * least;
    let mut iterations = 0_u32;
    for _ in 0..limit {
        if high - low <= FOOT_WIDTH {
            // #[gamma::skip(loop.break_to_continue, reason = "the bracket stays narrow enough")]
            break;
        }
        let middle = low.midpoint(high);
        if middle + time * profile.value(middle) < edge {
            low = middle;
        } else {
            high = middle;
        }
        iterations += 1;
    }
    assert!(
        high - low <= FOOT_WIDTH,
        "the foot of x = {edge} at t = {time} converged within {limit} iterations: its bracket \
         is [{low}, {high}]",
    );
    Foot { position: low.midpoint(high), iterations }
}

/// The exact cell averages of `shape` at time t on `cells` cells, cell i over [i/N, (i + 1)/N).
///
/// N is a power of two, at least 4. A smooth profile must not have broken by t, nor the waves
/// of a Riemann problem met.
pub(crate) fn exact_cell_averages(shape: Shape, cells: CellCount, time: f64) -> Box<[f64]> {
    let count = cells.value();
    assert!(count >= 4, "the rounding bound needs at least 4 cells, got {count}");
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    assert!(count <= CELLS_LIMIT, "at most {CELLS_LIMIT} cells, got {count}");
    assert!(time.is_finite(), "the time {time} is finite");
    assert!(time >= 0.0, "the time {time} is not negative");
    let averages = match shape {
        Shape::Smooth(profile) => smooth_averages(profile, count, time),
        Shape::Riemann(states) => riemann_averages(Waves::new(states, time), count),
    };
    assert_eq!(averages.len(), cells.to_usize(), "one average per cell");
    assert!(averages.iter().all(|average| average.is_finite()), "every average is finite");
    averages
}

/// The smooth profile's averages: N [W(`ξ_b`) − W(`ξ_a`)] between the feet of each cell's edges,
/// with W = U₀ + ½ t u₀².
fn smooth_averages(profile: Smooth, count: u32, time: f64) -> Box<[f64]> {
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    let cells = f64::from(count);
    let primitive: Box<[f64]> = (0..=count)
        .map(|edge| {
            let point = Point { position: f64::from(edge) / cells, time };
            // #[gamma::skip(expr.increment, expr.decrement, reason = "48 steps are enough")]
            let found = foot(profile, point, FOOT_ITERATIONS);
            assert!(found.iterations <= FOOT_ITERATIONS, "the bisection kept to its limit");
            let position = found.position;
            let value = profile.value(position);
            profile.antiderivative(position) + 0.5 * time * (value * value)
        })
        .collect();
    let averages: Box<[f64]> = primitive
        .windows(2)
        .map(|pair| {
            let &[left, right] = pair else {
                unreachable!("a window of two holds two edges");
            };
            cells * (right - left)
        })
        .collect();
    assert_eq!(primitive.len(), averages.len() + 1, "one more edge than cells");
    averages
}

/// One wave of a Riemann problem: its origin and its two states.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wave {
    /// Where the wave starts, x₀.
    pub(crate) origin: f64,
    /// The state on its left, `u_L`.
    pub(crate) left: f64,
    /// The state on its right, `u_R`.
    pub(crate) right: f64,
}

impl Wave {
    /// Whether the wave is a shock, `u_L` > `u_R`, rather than a rarefaction.
    pub(crate) fn is_shock(self) -> bool {
        assert!(self.left.is_finite(), "the left state {} is finite", self.left);
        assert!(self.right.is_finite(), "the right state {} is finite", self.right);
        self.left > self.right
    }

    /// The left and right ends of the wave at time t: both x₀ + ½(`u_L` + `u_R`) t for a shock
    /// (FVM §11.8), x₀ + `u_L` t and x₀ + `u_R` t for a rarefaction (FVM §11.10).
    pub(crate) fn ends(self, time: f64) -> (f64, f64) {
        assert!(time >= 0.0, "the time {time} is not negative");
        let ends = if self.is_shock() {
            let position = self.origin + self.left.midpoint(self.right) * time;
            (position, position)
        } else {
            (self.origin + self.left * time, self.origin + self.right * time)
        };
        assert!(ends.0 <= ends.1, "a wave's left end is not right of its right end");
        ends
    }

    /// The solution at x near the wave at time t: `u_L` left of it, `u_R` right of it, and
    /// (x − x₀)/t inside a rarefaction.
    fn value(self, point: Point) -> f64 {
        let Point { position, time } = point;
        let (start, end) = self.ends(time);
        let value = if position < start {
            self.left
        } else if position > end {
            self.right
        } else if self.is_shock() {
            unreachable!("a shock has no inside: {position} lies at it")
        } else {
            (position - self.origin) / time
        };
        assert!(value.is_finite(), "the solution at {position} is finite");
        value
    }
}

/// The three waves that meet [0, 1) at time t: from x = 0, from x = ½ and from x = 1, the last
/// the periodic copy of the first.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Waves {
    /// The waves from x = 0, ½ and 1, in that order.
    pub(crate) waves: [Wave; 3],
    /// The time t.
    pub(crate) time: f64,
}

impl Waves {
    /// The waves of the Riemann problem with `u_A` = `left` and `u_B` = `right` at time t, which
    /// must be before they meet and before any passes x = ±½ from its origin.
    pub(crate) fn new(states: States, time: f64) -> Self {
        let States { left, right } = states;
        let waves = [
            Wave { origin: 0.0, left: right, right: left },
            Wave { origin: 0.5, left, right },
            Wave { origin: 1.0, left: right, right: left },
        ];
        // #[gamma::skip(relational.gt_to_ge, reason = "a tie is between equal values")]
        let reach = if left.abs() > right.abs() { left.abs() } else { right.abs() };
        assert!(reach * time <= 0.5, "no wave passes ½ from its origin by t = {time}");
        for pair in waves.windows(2) {
            let &[before, after] = pair else {
                unreachable!("a window of two holds two waves");
            };
            let (_, before_end) = before.ends(time);
            let (after_start, _) = after.ends(time);
            assert!(before_end < after_start, "the waves have not met by t = {time}");
        }
        Self { waves, time }
    }

    /// The solution at x in [0, 1]: each wave governs from the middle of the constant state
    /// before it to the middle of the one after it.
    pub(crate) fn value(self, position: f64) -> f64 {
        assert!((0.0..=1.0).contains(&position), "x = {position} lies in [0, 1]");
        let [first, middle, last] = self.waves;
        let gap =
            |before: Wave, after: Wave| before.ends(self.time).1.midpoint(after.ends(self.time).0);
        // #[gamma::skip(relational.lt_to_le, reason = "both waves hold the state there")]
        let wave = if position < gap(first, middle) {
            first
        } else if position < gap(middle, last) {
            middle
        } else {
            last
        };
        wave.value(Point { position, time: self.time })
    }
}

/// The Riemann problem's averages: each cell split at the ends of the waves inside it, each
/// piece's integral its length times the value at its midpoint, which is exact for the
/// constants and the linear fans.
fn riemann_averages(waves: Waves, count: u32) -> Box<[f64]> {
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    let cells = f64::from(count);
    let ends: Vec<f64> = waves
        .waves
        .iter()
        .flat_map(|wave| {
            let (start, end) = wave.ends(waves.time);
            // #[gamma::skip(collection.reverse_array, reason = "the points are sorted below")]
            [start, end]
        })
        .collect();
    let averages: Box<[f64]> = (0..count)
        .map(|cell| {
            let (start, end) = (f64::from(cell) / cells, f64::from(cell + 1) / cells);
            let mut points: Vec<f64> =
                ends.iter().copied().filter(|&point| start < point && point < end).collect();
            // #[gamma::skip(iter.remove_sort, reason = "waves that have not met end in order")]
            points.sort_by(f64::total_cmp);
            // A shock's two ends coincide: one split point, so that no piece is empty.
            points.dedup_by(|later, earlier| later.to_bits() == earlier.to_bits());
            points.insert(0, start);
            points.push(end);
            let integral = sum_compensated(points.windows(2).map(|pair| {
                let &[low, high] = pair else {
                    unreachable!("a window of two holds two points");
                };
                (high - low) * waves.value(low.midpoint(high))
            }));
            cells * integral
        })
        .collect();
    assert_eq!(averages.len(), CellCount::new(count).to_usize(), "one average per cell");
    averages
}

#[cfg(test)]
mod tests;
