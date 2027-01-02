//! The exact solution of the Riemann problem of the Euler equations, and its cell averages
//! (the M2 plan, "The exact Riemann solver").
//!
//! The gas has γ = 7/5 (`GAMMA`) and no other: then (γ − 1)/(2γ) = 1/7, 2/(γ − 1) = 5 and
//! 2γ/(γ − 1) = 7, so every power in the solution is a seventh root or a product, and everything
//! here is arithmetic, with neither `libm` nor `kernels::math`, as `crate::thresholds` requires.
//!
//! - **The star state** (Toro, Chapter 4). p* is the root of f(p) = `f_L`(p) + `f_R`(p) + `u_R` −
//!   `u_L`, with `f_K`(p) = (p − `p_K`) √(`A_K`/(p + `B_K`)) for a shock, p > `p_K`, and 5 `c_K`
//!   ((p/`p_K`)^(1/7) − 1) for a rarefaction; `A_K` = 5/(6 `ρ_K`), `B_K` = `p_K`/6. f rises and is
//!   concave, so Newton's iterates from a guess at or below p* rise to it, and the iteration has
//!   converged when one no longer rises. The guess is min(`p_L`, `p_R`) where f is not positive
//!   there. Elsewhere both waves are rarefactions and the guess is their closed form
//!   (`rarefaction_pressure`), the root itself but for rounding. Then u* = ½ (`u_L` + `u_R`) + ½
//!   (`f_R`(p*) − `f_L`(p*)).
//! - **The solution** at the speed ξ = (x − x₀)/t is a function of ξ alone: the left state, the
//!   left wave, the left star state, the contact at u*, and their mirror images on the right. Each
//!   side is solved in its own frame (`Side`), the right one reflected, so that one set of
//!   formulas, that of a wave moving left, serves both and the mirrored problem has the mirrored
//!   solution, bit for bit.
//! - **Inside a rarefaction** c falls linearly in ξ. With s = c/`c_K`, ρ = `ρ_K` s⁵, p = `p_K` s⁷
//!   and u = `u_K` + 5 `c_K` (1 − s), so each conserved variable is a sum of products of linear
//!   functions of x, whose mean over a piece of a cell has a closed form (`mean_of_product`).
//!
//! Each cell's average is the sum over the parts of the solution that meet it of the share of the
//! cell times the part's mean, within `crate::thresholds::EULER_EXACT_AVERAGE_ROUNDING` of the
//! exact one.

use base::index::CellCount;

use crate::checks::euler::square_root;
use crate::checks::invariants::sum_compensated;
use crate::contract::EulerVariable;
#[cfg(test)]
use crate::contract::pressure;

/// The ratio of specific heats γ of every problem here, 7/5.
pub(crate) const GAMMA: f64 = 1.4;

/// The least value that [`seventh_root`] takes, 2⁻⁴⁰.
pub(crate) const SEVENTH_ROOT_ARGUMENT_MIN: f64 = 1.0 / SEVENTH_ROOT_ARGUMENT_MAX;

/// The largest value that [`seventh_root`] takes, 2⁴⁰.
pub(crate) const SEVENTH_ROOT_ARGUMENT_MAX: f64 = 1_099_511_627_776.0;

/// The most iterations of [`seventh_root`]. For a value x ≤ 1 the iterate starts below 1 and falls
/// by at most a factor 6/7 per step until it is near the root, so about ln(x^(−1/7)) / ln(7/6)
/// times, and then doubles its correct digits, 6 times at most: at most 32 for x from 2⁻⁴⁰, and
/// a value above 1 is taken by its reciprocal.
pub(crate) const SEVENTH_ROOT_ITERATIONS_MAX: u32 = 40;

/// The most iterations of Newton's method for the star pressure. The plan's problems, whose
/// pressures differ by up to 10⁵, take at most 12 (`super::tests`).
pub(crate) const NEWTON_ITERATIONS_MAX: u32 = 32;

/// The most cells an exact average is computed for, so that N is exact and a cell's edges are
/// whole multiples of 1/N.
const CELLS_LIMIT: u32 = 1 << 20;

/// The larger of two values, finite or not, but no NaN.
///
/// # Symmetric
///
/// The larger of two values does not depend on their order, except for the sign of a zero.
pub(crate) fn larger(left: f64, right: f64) -> f64 {
    assert!(left.partial_cmp(&right).is_some(), "{left} and {right} are numbers");
    if right > left { right } else { left }
}

/// The smaller of two values.
///
/// # Symmetric
///
/// The smaller of two values does not depend on their order, except for the sign of a zero.
pub(crate) fn smaller(left: f64, right: f64) -> f64 {
    -larger(-left, -right)
}

/// The seventh power of `value`.
pub(crate) fn seventh_power(value: f64) -> f64 {
    let cube = value * value * value;
    let power = cube * cube * value;
    assert!(power.is_finite(), "the seventh power of {value} is finite");
    power
}

/// The seventh root of `value`, between [`SEVENTH_ROOT_ARGUMENT_MIN`] and
/// [`SEVENTH_ROOT_ARGUMENT_MAX`], by Newton's method, with arithmetic only (`crate::thresholds`).
///
/// For x ≤ 1 the iterates y ← (6y + x/y⁶)/7 fall from (6 + x)/7 ≥ x^(1/7) to the root, so the
/// iteration has converged when one no longer falls. For x > 1 the root is the reciprocal of that
/// of 1/x. The root of 1 is exact.
pub(crate) fn seventh_root(value: f64) -> f64 {
    assert!(value >= SEVENTH_ROOT_ARGUMENT_MIN, "{value:e} is below the values a root is taken of");
    assert!(value <= SEVENTH_ROOT_ARGUMENT_MAX, "{value:e} is above the values a root is taken of");
    seventh_root_within(
        value,
        // #[gamma::skip(expr.increment, expr.decrement, reason = "32 iterations are enough")]
        SEVENTH_ROOT_ITERATIONS_MAX,
    )
}

/// [`seventh_root`] in at most `iterations_max` iterations, asserting that they converge.
pub(crate) fn seventh_root_within(value: f64, iterations_max: u32) -> f64 {
    assert!(value.is_finite(), "a root is taken of a finite value, not {value}");
    assert!(value > 0.0, "a root is taken of a positive value, not {value}");
    // #[gamma::skip(relational.gt_to_ge, reason = "1 is its own reciprocal")]
    let radicand = if value > 1.0 { value.recip() } else { value };
    let mut root = (6.0 + radicand) / 7.0;
    let mut converged = false;
    for _ in 0..iterations_max {
        let cube = root * root * root;
        let next = (6.0 * root + radicand / (cube * cube)) / 7.0;
        if next >= root {
            converged = true;
            // #[gamma::skip(loop.break_to_continue, reason = "the root stays as it is")]
            break;
        }
        root = next;
    }
    assert!(converged, "the seventh root of {value} converges within {iterations_max} iterations");
    assert!(root > 0.0, "the root of a positive value is positive, not {root}");
    // #[gamma::skip(relational.gt_to_ge, reason = "1 is its own reciprocal")]
    if value > 1.0 { root.recip() } else { root }
}

/// A state of the gas in the frame of a face: the primitive variables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    /// The density ρ, positive.
    pub density: f64,
    /// The velocity: the normal component u, then the transverse v and w.
    pub velocity: [f64; 3],
    /// The pressure p, positive.
    pub pressure: f64,
}

impl State {
    /// The conserved variables ρ, ρu, ρv, ρw and E = p/(γ − 1) + ½ρ|v|².
    pub(crate) fn conserved(self) -> [f64; 5] {
        let Self { density, velocity: [normal, second, third], pressure } = self;
        assert!(density > 0.0, "the density {density} is positive");
        assert!(pressure > 0.0, "the pressure {pressure} is positive");
        let kinetic = 0.5 * density * (normal * normal + second * second + third * third);
        let energy = pressure / (GAMMA - 1.0) + kinetic;
        [density, density * normal, density * second, density * third, energy]
    }

    /// The sound speed c = √(γp/ρ).
    pub(crate) fn sound(self) -> f64 {
        let sound = square_root(GAMMA * self.pressure / self.density);
        assert!(sound > 0.0, "an admissible state has a sound speed");
        sound
    }

    /// The state reflected about a face: the normal velocity negated.
    pub(crate) fn mirrored(self) -> Self {
        let Self { density, velocity: [normal, second, third], pressure } = self;
        assert!(normal.is_finite(), "the normal velocity {normal} is finite");
        Self { density, velocity: [-normal, second, third], pressure }
    }
}

/// What the controls and the self-tests need of a state.
#[cfg(test)]
impl State {
    /// The state of the conserved variables ρ, ρu, ρv, ρw and E of a gas of the ratio of specific
    /// heats `gamma`, asserting it admissible.
    pub(crate) fn of_gas(conserved: [f64; 5], gamma: f64) -> Self {
        let [density, normal, second, third, _] = conserved;
        let state = Self {
            density,
            velocity: [normal / density, second / density, third / density],
            pressure: pressure(gamma, conserved),
        };
        assert!(state.density > 0.0, "the density {density} is positive");
        assert!(state.pressure > 0.0, "the pressure {} is positive", state.pressure);
        state
    }

    /// The physical flux along the normal, u U + p (0, 1, 0, 0, u).
    pub(crate) fn flux(self) -> [f64; 5] {
        self.flux_of(self.conserved())
    }

    /// [`Self::flux`] with the state's `conserved` variables, for a caller that has them.
    pub(crate) fn flux_of(self, conserved: [f64; 5]) -> [f64; 5] {
        let Self { velocity: [normal, ..], pressure, .. } = self;
        let [density, momentum, second, third, energy] = conserved;
        let flux = [
            normal * density,
            normal * momentum + pressure,
            normal * second,
            normal * third,
            normal * energy + normal * pressure,
        ];
        assert!(flux.iter().all(|part| part.is_finite()), "the flux of a state is finite");
        flux
    }
}

/// The two states of a Riemann problem and where they meet at t = 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Riemann {
    /// The state left of x₀.
    pub left: State,
    /// The state right of x₀.
    pub right: State,
    /// The place x₀ of the jump.
    pub origin: f64,
}

/// The pressure between two rarefactions that part the states, p̂ = ((`c_L` + `c_R` − (`u_R` −
/// `u_L`)/5) / (`c_L` `p_L`^(−1/7) + `c_R` `p_R`^(−1/7)))⁷ (Toro, Chapter 4), or 0 where they open
/// a vacuum. It is at least p* whatever the waves are (Guermond and Popov 2016, Lemma 4.3), and the
/// same bits for the mirrored states.
pub(crate) fn rarefaction_pressure(left: State, right: State) -> f64 {
    rarefaction_pressure_of(left, right, [left.sound(), right.sound()])
}

/// [`rarefaction_pressure`] with the `sounds` of the two states, for a caller that has them.
pub(crate) fn rarefaction_pressure_of(left: State, right: State, sounds: [f64; 2]) -> f64 {
    let [sound_left, sound_right] = sounds;
    let ([normal_left, ..], [normal_right, ..]) = (left.velocity, right.velocity);
    let remaining = sound_left + sound_right - 0.2 * (normal_right - normal_left);
    if remaining <= 0.0 {
        return 0.0;
    }
    let weight =
        sound_left / seventh_root(left.pressure) + sound_right / seventh_root(right.pressure);
    assert!(weight > 0.0, "the sound speeds are positive");
    let guess = seventh_power(remaining / weight);
    assert!(guess >= 0.0, "a pressure is not negative, got {guess}");
    guess
}

/// The change of velocity across a wave to the pressure p, `f_K`(p), and its slope.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Jump {
    /// The change `f_K`(p).
    pub(crate) change: f64,
    /// Its derivative in p, positive.
    pub(crate) slope: f64,
}

/// One side of a Riemann problem in its own frame, in which its wave moves left into the state: the
/// left side as it is, the right side reflected.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    /// The state ahead of the wave.
    state: State,
    /// Its sound speed.
    sound: f64,
}

impl Side {
    /// The side of `state`, in its own frame.
    pub(crate) fn new(state: State) -> Self {
        assert!(state.density > 0.0, "the density {} is positive", state.density);
        assert!(state.pressure > 0.0, "the pressure {} is positive", state.pressure);
        Self { state, sound: state.sound() }
    }

    /// The change of velocity across the wave to the pressure `behind`.
    pub(crate) fn jump(self, behind: f64) -> Jump {
        let State { density, pressure: ahead, .. } = self.state;
        assert!(behind > 0.0, "the pressure behind a wave, {behind}, is positive");
        let jump = if behind > ahead {
            let total = behind + ahead / 6.0;
            let root = square_root(5.0 / (6.0 * density) / total);
            let excess = behind - ahead;
            Jump { change: excess * root, slope: root * (1.0 - excess / (2.0 * total)) }
        } else {
            let depth = seventh_root(behind / ahead);
            let cube = depth * depth * depth;
            let slope = 1.0 / (density * self.sound * (cube * cube));
            Jump { change: 5.0 * self.sound * (depth - 1.0), slope }
        };
        assert!(jump.slope > 0.0, "the change of velocity rises with the pressure");
        jump
    }

    /// The wave between the state and the star state, whose contact is `contact`.
    fn wave(self, contact: Contact) -> Wave {
        let Contact { pressure: behind, normal } = contact;
        let State { density, velocity: [own, second, third], pressure: ahead } = self.state;
        let ratio = behind / ahead;
        let (head, tail, ratio_density) = if ratio > 1.0 {
            // The shock's speed (Toro, Chapter 3), with 1 + (6/7)(x − 1) = (6x + 1)/7.
            let speed = own - self.sound * square_root((6.0 * ratio + 1.0) / 7.0);
            (speed, speed, (6.0 * ratio + 1.0) / (ratio + 6.0))
        } else {
            let depth = seventh_root(ratio);
            let square = depth * depth;
            (own - self.sound, normal - self.sound * depth, square * square * depth)
        };
        let star = State {
            density: density * ratio_density,
            velocity: [normal, second, third],
            pressure: behind,
        };
        assert!(star.density > 0.0, "the gas behind a wave has a density, {}", star.density);
        // A wave of no strength has its head and its tail within round-off of each other.
        let wave = Wave { head: smaller(head, tail), tail, star };
        assert!(wave.tail < normal, "the wave runs ahead of the contact");
        wave
    }

    /// The sound speed at the speed `speed` inside the rarefaction `wave`, over that of the state:
    /// s = 1 − (ξ − `ξ_head`)/(6 `c_K`).
    fn depth(self, wave: Wave, speed: f64) -> f64 {
        assert!(speed.is_finite(), "a speed inside a fan is finite");
        let depth = 1.0 - (speed - wave.head) / (6.0 * self.sound);
        assert!(depth > 0.0, "a fan ends before the vacuum, at s = {depth}");
        depth
    }

    /// The normal velocity inside a rarefaction at the depth `depth`, `u_K` + 5 `c_K` (1 − s).
    fn normal_at(self, depth: f64) -> f64 {
        let [own, ..] = self.state.velocity;
        assert!(depth > 0.0, "a fan's sound speed is positive");
        let normal = own + 5.0 * self.sound * (1.0 - depth);
        assert!(normal.is_finite(), "the velocity inside a fan is finite");
        normal
    }

    /// The means of the conserved variables over a piece of a rarefaction between the depths of
    /// `ends`, in closed form.
    fn fan_mean(self, ends: [f64; 2]) -> [f64; 5] {
        let State { density, velocity: [_, second, third], pressure } = self.state;
        assert!(ends.iter().all(|depth| *depth > 0.0), "a fan's sound speed is positive");
        let normal = ends.map(|depth| self.normal_at(depth));
        let mass = density * mean_of_product(&[ends; 5]);
        let momentum = density * mean_of_product(&[ends, ends, ends, ends, ends, normal]);
        let square = density * mean_of_product(&[ends, ends, ends, ends, ends, normal, normal]);
        let transverse = mass * (second * second + third * third);
        let internal = pressure * mean_of_product(&[ends; 7]) / (GAMMA - 1.0);
        let energy = internal + f64::midpoint(square, transverse);
        assert!(energy > 0.0, "a gas has a positive energy");
        [mass, momentum, mass * second, mass * third, energy]
    }
}

/// The mean over a piece of the product of at most seven linear functions, each given by its values
/// at the piece's two ends.
///
/// The product of degree n is held by its Bernstein coefficients, whose mean is its mean. A factor
/// with the end values a and b takes the coefficients `b_j` of degree n − 1 to (1 − j/n) `b_j` a +
/// (j/n) `b_{j−1}` b, a sum of products of end values: no term cancels another unless a factor
/// changes sign.
pub(crate) fn mean_of_product(factors: &[[f64; 2]]) -> f64 {
    let mut coefficients = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    assert!(factors.len() < coefficients.len(), "at most seven factors");
    assert!(!factors.is_empty(), "a product has a factor");
    let mut count = 1.0;
    for ([start, end], degree) in factors.iter().zip(1_u32..) {
        // #[gamma::skip(literal.float_to_one, reason = "its first share is 0")]
        let mut before = 0.0;
        for (coefficient, place) in coefficients.iter_mut().zip(0_u32..) {
            let share = f64::from(place) / f64::from(degree);
            let own = *coefficient;
            *coefficient = (1.0 - share) * own * start + share * before * end;
            before = own;
        }
        count += 1.0;
    }
    sum_compensated(coefficients.iter().copied()) / count
}

/// What the two star states share, in a side's own frame.
#[derive(Clone, Copy, Debug)]
struct Contact {
    /// The star pressure p*.
    pressure: f64,
    /// The normal velocity u*, that of the contact.
    normal: f64,
}

/// A side's wave and the state behind it, in the side's own frame.
#[derive(Clone, Copy, Debug)]
struct Wave {
    /// The speed of its head: of the shock, or of the rarefaction's first characteristic.
    head: f64,
    /// The speed of its tail: the shock's again, or the rarefaction's last characteristic.
    tail: f64,
    /// The star state between the wave and the contact.
    star: State,
}

/// The star pressure, and the iterations that found it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StarPressure {
    /// The pressure p* between the two waves.
    pub(crate) pressure: f64,
    /// Newton's iterations, at most the limit given.
    pub(crate) iterations: u32,
}

/// The star pressure between `left` and `right` in at most `iterations_max` iterations, asserting
/// that they converge and that the states open no vacuum.
pub(crate) fn star_pressure(left: State, right: State, iterations_max: u32) -> StarPressure {
    // #[gamma::skip(collection.reverse_array, reason = "the two sides are only added")]
    let sides = [Side::new(left), Side::new(right.mirrored())];
    let ([normal_left, ..], [normal_right, ..]) = (left.velocity, right.velocity);
    let step_from = |guess: f64| {
        let [from_left, from_right] = sides.map(|side| side.jump(guess));
        let residual = from_left.change + from_right.change + (normal_right - normal_left);
        (residual, residual / (from_left.slope + from_right.slope))
    };
    let least = smaller(left.pressure, right.pressure);
    let (residual, _) = step_from(least);
    let mut pressure = if residual > 0.0 { rarefaction_pressure(left, right) } else { least };
    assert!(pressure > 0.0, "the states open no vacuum");
    let mut found = None;
    for iterations in 0..iterations_max {
        let (_, step) = step_from(pressure);
        let next = pressure - step;
        if next <= pressure {
            found = Some(StarPressure { pressure, iterations });
            break;
        }
        pressure = next;
    }
    assert!(
        found.is_some(),
        "the star pressure of {left:?} and {right:?} converges within {iterations_max} iterations"
    );
    let Some(star) = found else { unreachable!("the assertion above holds") };
    let StarPressure { pressure: root, iterations } = star;
    assert!(
        root.is_finite(),
        "the star pressure after {iterations} iterations is finite, not {root}"
    );
    star
}

/// The exact solution of a Riemann problem.
///
/// It is public for its [`Solution::speeds`], which say until when the averages of
/// [`exact_cell_averages`] are those of a run on [0, 1): until its first wave reaches an end.
#[derive(Clone, Copy, Debug)]
pub struct Solution {
    /// The two sides in their own frames, the right one reflected.
    sides: [Side; 2],
    /// Their waves, in the same frames.
    waves: [Wave; 2],
    /// The speed u* of the contact.
    contact: f64,
    /// The place x₀ where the waves start.
    origin: f64,
}

/// A part of a Riemann solution, from left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The undisturbed left state.
    Left,
    /// Inside the left rarefaction, empty for a shock.
    LeftFan,
    /// The left star state.
    LeftStar,
    /// The right star state.
    RightStar,
    /// Inside the right rarefaction, empty for a shock.
    RightFan,
    /// The undisturbed right state.
    Right,
}

impl Part {
    /// The parts, from left to right.
    const ALL: [Self; 6] =
        [Self::Left, Self::LeftFan, Self::LeftStar, Self::RightStar, Self::RightFan, Self::Right];
}

/// An interval of the line at a time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Piece {
    /// The left end.
    pub(crate) start: f64,
    /// The right end.
    pub(crate) end: f64,
    /// The time t.
    pub(crate) time: f64,
}

impl Solution {
    /// Solves `problem`.
    ///
    /// # Panics
    ///
    /// The solver asserts what [`exact_cell_averages`] lists of the states and the jump.
    #[must_use]
    pub fn new(problem: Riemann) -> Self {
        let Riemann { left, right, origin } = problem;
        assert!(origin.is_finite(), "the jump lies at a finite place");
        let star = star_pressure(left, right, NEWTON_ITERATIONS_MAX);
        let sides = [Side::new(left), Side::new(right.mirrored())];
        let [change_left, change_right] = sides.map(|side| side.jump(star.pressure).change);
        let ([normal_left, ..], [normal_right, ..]) = (left.velocity, right.velocity);
        let contact = f64::midpoint(normal_left, normal_right) + 0.5 * (change_right - change_left);
        assert!(contact.is_finite(), "the contact moves at a finite speed");
        let [side_left, side_right] = sides;
        let pressure = star.pressure;
        let waves = [
            side_left.wave(Contact { pressure, normal: contact }),
            side_right.wave(Contact { pressure, normal: -contact }),
        ];
        Self { sides, waves, contact, origin }
    }

    /// The left and right star states.
    pub(crate) fn stars(&self) -> [State; 2] {
        let [left, right] = self.waves.map(|wave| wave.star);
        assert_eq!(left.pressure.to_bits(), right.pressure.to_bits(), "p does not jump there");
        [left, right.mirrored()]
    }

    /// The speeds of the parts' edges, from left to right: the left wave's head and tail, the
    /// contact, and the right wave's tail and head. A shock's head and tail are equal.
    #[must_use]
    pub fn speeds(&self) -> [f64; 5] {
        let [left, right] = self.waves;
        let speeds = [left.head, left.tail, self.contact, -right.tail, -right.head];
        assert!(speeds.is_sorted(), "the waves do not cross: {speeds:?}");
        speeds
    }

    /// The places of those edges at `time`.
    pub(crate) fn places(&self, time: f64) -> [f64; 5] {
        assert!(time >= 0.0, "the time {time} is not negative");
        let places = self.speeds().map(|speed| self.origin + time * speed);
        assert!(places.iter().all(|place| place.is_finite()), "the waves are at finite places");
        places
    }

    /// The means of the conserved variables over `piece`, which lies in the fan of the side
    /// `side`, whose wave is `wave`, in the side's own frame.
    fn fan_mean(&self, side: Side, wave: Wave, piece: Piece) -> [f64; 5] {
        let Piece { start, end, time } = piece;
        assert!(time > 0.0, "a fan opens after t = 0");
        // `Self::mean` asserts that the piece is not empty. Reflected about x₀, the two ends of a
        // narrow one can round to one place, and the mean is then the fan's formula at the speed
        // of that place.
        assert!(start <= end, "a piece of a fan does not end before it starts");
        side.fan_mean([start, end].map(|place| side.depth(wave, (place - self.origin) / time)))
    }

    /// The means of the conserved variables over `piece`, which lies in the part `part`.
    fn mean(&self, part: Part, piece: Piece) -> [f64; 5] {
        let ([left, right], [wave_left, wave_right]) = (self.sides, self.waves);
        let [star_left, star_right] = self.stars();
        assert!(piece.start < piece.end, "a mean is taken over a piece that is not empty");
        let mean = match part {
            Part::Left => left.state.conserved(),
            Part::LeftFan => self.fan_mean(left, wave_left, piece),
            Part::LeftStar => star_left.conserved(),
            Part::RightStar => star_right.conserved(),
            Part::RightFan => {
                // Reflected about x₀, in the frame of the right side.
                let reflected = |place: f64| self.origin - (place - self.origin);
                let own = Piece {
                    start: reflected(piece.end),
                    end: reflected(piece.start),
                    time: piece.time,
                };
                let [mass, normal, second, third, energy] = self.fan_mean(right, wave_right, own);
                [mass, -normal, second, third, energy]
            }
            Part::Right => right.state.mirrored().conserved(),
        };
        assert!(mean.iter().all(|part_mean| part_mean.is_finite()), "a mean is finite");
        mean
    }

    /// The averages of the conserved variables over `cell`: the sum over the parts of the solution
    /// of the share of the cell that lies in each times the part's mean there. A cell inside a
    /// constant part has its state exactly.
    pub(crate) fn average(&self, cell: Piece) -> [f64; 5] {
        let [first, second, third, fourth, last] = self.places(cell.time);
        let edges = [f64::NEG_INFINITY, first, second, third, fourth, last, f64::INFINITY];
        assert!(cell.start < cell.end, "a cell is not empty");
        let mut average = [0.0; 5];
        let mut covered = 0.0;
        for (part, bounds) in Part::ALL.into_iter().zip(edges.windows(2)) {
            let &[low, high] = bounds else { unreachable!("a window of two holds two edges") };
            let piece = Piece {
                start: larger(cell.start, low),
                end: smaller(cell.end, high),
                time: cell.time,
            };
            if piece.start < piece.end {
                let share = (piece.end - piece.start) / (cell.end - cell.start);
                average
                    .iter_mut()
                    .zip(self.mean(part, piece))
                    .for_each(|(total, mean)| *total += share * mean);
                covered += share;
            }
        }
        assert!(covered > 0.75, "the parts cover the cell, not {covered} of it");
        assert!(covered < 1.25, "the parts do not overlap: they cover {covered} of the cell");
        average
    }
}

/// The solution inside a rarefaction, sampled, for the controls and the self-tests.
#[cfg(test)]
impl Side {
    /// The state inside a rarefaction at the depth `depth`.
    fn fan_state(self, depth: f64) -> State {
        let State { density, velocity: [_, second, third], pressure } = self.state;
        assert!(depth > 0.0, "a fan's sound speed is positive");
        let square = depth * depth;
        State {
            density: density * (square * square * depth),
            velocity: [self.normal_at(depth), second, third],
            pressure: pressure * seventh_power(depth),
        }
    }
}

/// The solution sampled at a speed, for Godunov's flux and the self-tests.
#[cfg(test)]
impl Solution {
    /// The solution at the speed ξ = (x − x₀)/t (Toro, Chapter 4). On the contact it is the right
    /// star state.
    pub(crate) fn sample(&self, speed: f64) -> State {
        assert!(speed.is_finite(), "the solution is sampled at a finite speed");
        let ([left, right], [wave_left, wave_right]) = (self.sides, self.waves);
        let on_left = speed < self.contact;
        let (side, wave, own) =
            if on_left { (left, wave_left, speed) } else { (right, wave_right, -speed) };
        let state = if own <= wave.head {
            side.state
        } else if own < wave.tail {
            side.fan_state(side.depth(wave, own))
        } else {
            wave.star
        };
        assert!(state.pressure > 0.0, "the solution is admissible");
        if on_left { state } else { state.mirrored() }
    }
}

/// The exact cell averages of `problem` at `time` on `cells` cells of [0, 1).
///
/// Cell i is [i/N, (i + 1)/N), with N the value of `cells`. The rows are the five conserved
/// variables in the order of [`EulerVariable::ALL`], for a problem along x. The solution is that on
/// the whole line, whatever has left [0, 1).
///
/// It is public so that the viewer can evaluate it next to a run (ADR-20261217-0004, point 3).
///
/// # Panics
///
/// The function asserts each of these limits, so a caller whose input comes from outside the
/// program checks them first:
///
/// - `cells` is a power of two, at most 2²⁰;
/// - `time` is not negative, and every wave is at a finite place then;
/// - the jump's place is finite, and so are the averages;
/// - each density and pressure is positive, and the states open no vacuum;
/// - every root that the solution takes is of a value in its range, 2⁻⁴⁰ to 2⁴⁰ for a seventh root,
///   of a pressure or of the ratio of two, and 10⁻³⁰ to 10³⁰ for a square root, such as that of
///   γp/ρ; and Newton's method finds the star pressure within 32 iterations;
/// - the waves part from each other in `f64`, which velocities far above the sound speed can break;
/// - after t = 0, no place in a fan has a speed (x − x₀)/t at or beyond that of the vacuum, which a
///   time so short that sound has moved by no more than about ten times the rounding of the waves'
///   places can break, the longest ones where the star state is near the vacuum. Such a time may
///   also get an answer: the mean over a piece of a fan is then at a speed that may lie outside the
///   fan, and the piece is about as narrow as that rounding.
#[must_use]
pub fn exact_cell_averages(problem: Riemann, cells: CellCount, time: f64) -> [Box<[f64]>; 5] {
    let count = cells.value();
    assert!(time >= 0.0, "the time {time} is not negative");
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    assert!(count <= CELLS_LIMIT, "at most {CELLS_LIMIT} cells, got {count}");
    let (solution, scale) = (Solution::new(problem), f64::from(count));
    let averages: Box<[[f64; 5]]> = (0..count)
        .map(|cell| {
            let (start, end) = (f64::from(cell) / scale, f64::from(cell + 1) / scale);
            solution.average(Piece { start, end, time })
        })
        .collect();
    let rows = EulerVariable::ALL.map(|variable| -> Box<[f64]> {
        averages.iter().map(|average| component(*average, variable)).collect()
    });
    assert!(rows.iter().all(|row| row.len() == cells.to_usize()), "one average per cell");
    rows
}

/// The entry of `variable` in `values`, one per variable in the order of [`EulerVariable::ALL`].
pub(crate) fn component(values: [f64; 5], variable: EulerVariable) -> f64 {
    let [density, along_x, along_y, along_z, energy] = values;
    assert!(density.is_finite(), "the density {density} is finite");
    assert!(energy.is_finite(), "the energy {energy} is finite");
    match variable {
        EulerVariable::Density => density,
        EulerVariable::MomentumX => along_x,
        EulerVariable::MomentumY => along_y,
        EulerVariable::MomentumZ => along_z,
        EulerVariable::Energy => energy,
    }
}

#[cfg(test)]
mod edge_tests;
