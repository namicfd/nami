//! The exact solution of the Riemann problem of the shallow water equations over a flat bed, and
//! its cell averages (the M3 plan, "The exact solver").
//!
//! Gravity is [`GRAVITY`] and the bed lies at b = 0. Everything here is arithmetic, with neither
//! `libm` nor `kernels::math`, as `crate::thresholds` requires.
//!
//! - **The star state.** Between the two outer waves lies one depth h* and one normal velocity u*.
//!   h* is the root of φ(h) = `f_L`(h) + `f_R`(h) + `u_R` − `u_L`, with `f_K`(h) = 2 (√(gh) −
//!   `c_K`) for a rarefaction, h ≤ `h_K`, and (h − `h_K`) √(½g (h + `h_K`)/(h `h_K`)) for a shock.
//!   φ rises and is concave, so Newton's iterates from a guess at or below h* rise to it, and the
//!   iteration has converged when one no longer rises. The guess is min(`h_L`, `h_R`) where φ is
//!   not positive there. Elsewhere both waves are rarefactions and the guess is their closed form
//!   ([`rarefaction_depth`]), the root itself but for rounding. Then u* = ½ (`u_L` + `u_R`) + ½
//!   (`f_R`(h*) − `f_L`(h*)).
//! - **The solution** at the speed ξ = (x − x₀)/t is a function of ξ alone: the left state, the
//!   left wave, the star depth with the left v, the contact at u*, across which only v jumps, and
//!   their mirror images on the right. Each side is solved in its own frame ([`Side`]), the right
//!   one reflected, so that one set of formulas, that of a wave moving left, serves both and the
//!   mirrored problem has the mirrored solution, bit for bit.
//! - **Inside a rarefaction** u + 2c keeps its value and ξ = u − c, so c = (`u_K` + 2 `c_K` − ξ)/3
//!   and u = ξ + c are linear in x, and h = c²/g. Each conserved variable is a product of linear
//!   functions of x, whose mean over a piece of a cell has a closed form ([`mean_of_product`]).
//!
//! Each cell's average is the sum over the parts of the solution that meet it of the share of the
//! cell times the part's mean, within `crate::thresholds::SHALLOW_WATER_EXACT_AVERAGE_ROUNDING` of
//! the exact one.

use base::index::CellCount;

use crate::checks::euler::square_root;
use crate::checks::lake::LAKE_GRAVITY;
use crate::contract::ShallowWaterVariable;
use crate::euler::exact::{Piece, larger, mean_of_product, smaller};

/// The gravitational acceleration g of every problem here, that of the lakes and of the anchor's
/// table.
pub(crate) const GRAVITY: f64 = LAKE_GRAVITY;

/// The most iterations of Newton's method for the star depth. The plan's problems and the anchor's
/// tests, whose depths differ by up to 10³, take at most 6 (`super::tests`).
pub(crate) const STAR_ITERATIONS_MAX: u32 = 32;

/// The most cells an exact average is computed for, so that N is exact and a cell's edges are
/// whole multiples of 1/N.
const CELLS_LIMIT: u32 = 1 << 20;

/// A state of the water in the frame of a face, over the bed b = 0: the primitive variables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct State {
    /// The depth h.
    pub(crate) depth: f64,
    /// The velocity: the normal component u, then the transverse v.
    pub(crate) velocity: [f64; 2],
}

impl State {
    /// The conserved variables h, hu and hv, and the bed's height b = 0.
    pub(crate) fn conserved(self) -> [f64; 4] {
        let Self { depth, velocity: [normal, transverse] } = self;
        assert!(depth > 0.0, "the depth {depth} is positive");
        assert!(normal.is_finite(), "the normal velocity {normal} is finite");
        [depth, depth * normal, depth * transverse, 0.0]
    }

    /// The celerity c = √(gh).
    pub(crate) fn celerity(self) -> f64 {
        let celerity = square_root(GRAVITY * self.depth);
        assert!(celerity > 0.0, "an admissible state has a celerity");
        celerity
    }

    /// The state reflected about a face: the normal velocity negated.
    pub(crate) fn mirrored(self) -> Self {
        let Self { depth, velocity: [normal, transverse] } = self;
        assert!(normal.is_finite(), "the normal velocity {normal} is finite");
        Self { depth, velocity: [-normal, transverse] }
    }
}

/// What the controls and the self-tests need of a state.
#[cfg(test)]
impl State {
    /// The pressure ½gh².
    pub(crate) fn pressure(self) -> f64 {
        let pressure = 0.5 * GRAVITY * self.depth * self.depth;
        assert!(pressure > 0.0, "water has a positive pressure");
        pressure
    }

    /// The physical flux along the normal, (hu, hu² + ½gh², huv, 0).
    pub(crate) fn flux(self) -> [f64; 4] {
        let Self { depth, velocity: [normal, transverse] } = self;
        let mass = depth * normal;
        let flux = [mass, mass * normal + self.pressure(), mass * transverse, 0.0];
        assert!(flux.iter().all(|part| part.is_finite()), "the flux of a state is finite");
        flux
    }
}

/// The two states of a Riemann problem and where they meet at t = 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Riemann {
    /// The state left of x₀.
    pub(crate) left: State,
    /// The state right of x₀.
    pub(crate) right: State,
    /// The place x₀ of the jump.
    pub(crate) origin: f64,
}

/// The depth between two rarefactions that part the states, `h_RR` = (2`c_L` + 2`c_R` + `u_L` −
/// `u_R`)²/(16g), or 0 where they open a dry bed. It is the same bits for the mirrored states.
pub(crate) fn rarefaction_depth(left: State, right: State) -> f64 {
    let ([normal_left, _], [normal_right, _]) = (left.velocity, right.velocity);
    let remaining = 2.0 * (left.celerity() + right.celerity()) - (normal_right - normal_left);
    assert!(remaining.is_finite(), "the velocities are finite");
    // #[gamma::skip(relational.le_to_lt, reason = "0 squared is 0 too")]
    if remaining <= 0.0 {
        return 0.0;
    }
    let depth = remaining * remaining / (16.0 * GRAVITY);
    assert!(depth >= 0.0, "a depth is not negative, got {depth}");
    depth
}

/// The change of velocity across a wave to the depth h, `f_K`(h), and its slope.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Jump {
    /// The change `f_K`(h).
    pub(crate) change: f64,
    /// Its derivative in h, positive.
    pub(crate) slope: f64,
}

/// One side of a Riemann problem in its own frame, in which its wave moves left into the state: the
/// left side as it is, the right side reflected.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    /// The state ahead of the wave.
    state: State,
    /// Its celerity.
    celerity: f64,
}

impl Side {
    /// The side of `state`, in its own frame.
    pub(crate) fn new(state: State) -> Self {
        assert!(state.depth > 0.0, "the depth {} is positive", state.depth);
        assert!(state.depth.is_finite(), "the depth {} is finite", state.depth);
        Self { state, celerity: state.celerity() }
    }

    /// The change of velocity across the wave to the depth `behind`.
    pub(crate) fn jump(self, behind: f64) -> Jump {
        let ahead = self.state.depth;
        assert!(behind > 0.0, "the depth behind a wave, {behind}, is positive");
        let jump = if behind > ahead {
            let excess = behind - ahead;
            let root = square_root(0.5 * GRAVITY * (behind + ahead) / (behind * ahead));
            let fall = excess * ahead / (2.0 * behind * (behind + ahead));
            Jump { change: excess * root, slope: root * (1.0 - fall) }
        } else {
            let celerity = square_root(GRAVITY * behind);
            Jump { change: 2.0 * (celerity - self.celerity), slope: GRAVITY / celerity }
        };
        assert!(jump.slope > 0.0, "the change of velocity rises with the depth");
        jump
    }

    /// The wave between the state and the star state `star`, in the side's frame.
    fn wave(self, star: State) -> Wave {
        let State { depth, velocity: [own, _] } = self.state;
        let [normal, _] = star.velocity;
        let ratio = star.depth / depth;
        let (head, tail) = if ratio > 1.0 {
            // The shock's speed, from the jumps of mass and momentum across it.
            let speed = own - self.celerity * square_root(0.5 * ratio * (ratio + 1.0));
            (speed, speed)
        } else {
            (own - self.celerity, normal - star.celerity())
        };
        // A wave of no strength has its head and its tail within round-off of each other.
        let wave = Wave { head: smaller(head, tail), tail, star };
        assert!(wave.head.is_finite(), "the wave moves at a finite speed");
        assert!(wave.tail < normal, "the wave runs ahead of the contact");
        wave
    }

    /// The celerity at the speed `speed` inside the side's rarefaction, (u + 2c − ξ)/3.
    fn celerity_at(self, speed: f64) -> f64 {
        let [own, _] = self.state.velocity;
        assert!(speed.is_finite(), "a speed inside a fan is finite");
        let celerity = (own + 2.0 * self.celerity - speed) / 3.0;
        assert!(celerity > 0.0, "a fan ends before the dry bed, at c = {celerity}");
        celerity
    }

    /// The means of the conserved variables over a piece of the side's rarefaction between the
    /// speeds `ends`, in closed form.
    fn fan_mean(self, ends: [f64; 2]) -> [f64; 4] {
        let [_, transverse] = self.state.velocity;
        let [start, end] = ends;
        assert!(start < end, "a piece of a fan is not empty");
        let celerity = ends.map(|speed| self.celerity_at(speed));
        let normal = ends.map(|speed| speed + self.celerity_at(speed));
        let mass = mean_of_product(&[celerity, celerity]) / GRAVITY;
        let momentum = mean_of_product(&[celerity, celerity, normal]) / GRAVITY;
        assert!(mass > 0.0, "a fan has water");
        [mass, momentum, mass * transverse, 0.0]
    }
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

/// The star depth, and the iterations that found it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StarDepth {
    /// The depth h* between the two waves.
    pub(crate) depth: f64,
    /// Newton's iterations, at most the limit given.
    pub(crate) iterations: u32,
}

/// The star depth between `left` and `right` in at most `iterations_max` iterations, asserting
/// that they converge and that the states open no dry bed.
pub(crate) fn star_depth(left: State, right: State, iterations_max: u32) -> StarDepth {
    // #[gamma::skip(collection.reverse_array, reason = "the two sides are only added")]
    let sides = [Side::new(left), Side::new(right.mirrored())];
    let ([normal_left, _], [normal_right, _]) = (left.velocity, right.velocity);
    let step_from = |guess: f64| {
        let [from_left, from_right] = sides.map(|side| side.jump(guess));
        let residual = from_left.change + from_right.change + (normal_right - normal_left);
        (residual, residual / (from_left.slope + from_right.slope))
    };
    let least = smaller(left.depth, right.depth);
    let (residual, _) = step_from(least);
    let mut depth = if residual > 0.0 { rarefaction_depth(left, right) } else { least };
    assert!(depth > 0.0, "the states open no dry bed");
    let mut found = None;
    for iterations in 0..iterations_max {
        let (_, step) = step_from(depth);
        let next = depth - step;
        if next <= depth {
            found = Some(StarDepth { depth, iterations });
            break;
        }
        depth = next;
    }
    assert!(
        found.is_some(),
        "the star depth of {left:?} and {right:?} converges within {iterations_max} iterations"
    );
    let Some(star) = found else { unreachable!("the assertion above holds") };
    let StarDepth { depth: root, iterations } = star;
    assert!(root.is_finite(), "the star depth after {iterations} iterations is finite, not {root}");
    star
}

/// The exact solution of a Riemann problem.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Solution {
    /// The two sides in their own frames, the right one reflected.
    sides: [Side; 2],
    /// Their waves, in the same frames.
    waves: [Wave; 2],
    /// The speed u* of the contact.
    contact: f64,
    /// The place x₀ where the waves start.
    origin: f64,
}

/// A part of a Riemann solution.
#[derive(Clone, Copy, Debug)]
enum Part {
    /// A constant state.
    Uniform(State),
    /// Inside the rarefaction of the left side, empty for a shock.
    LeftFan(Side),
    /// Inside that of the right side, which is reflected.
    RightFan(Side),
}

impl Solution {
    /// Solves `problem`.
    pub(crate) fn new(problem: Riemann) -> Self {
        let Riemann { left, right, origin } = problem;
        assert!(origin.is_finite(), "the jump lies at a finite place");
        // #[gamma::skip(expr.increment, expr.decrement, reason = "32 iterations are enough")]
        let StarDepth { depth, .. } = star_depth(left, right, STAR_ITERATIONS_MAX);
        let sides = [Side::new(left), Side::new(right.mirrored())];
        let [change_left, change_right] = sides.map(|side| side.jump(depth).change);
        let ([normal_left, across_left], [normal_right, across_right]) =
            (left.velocity, right.velocity);
        let contact = f64::midpoint(normal_left, normal_right) + 0.5 * (change_right - change_left);
        assert!(contact.is_finite(), "the contact moves at a finite speed");
        let [side_left, side_right] = sides;
        let waves = [
            side_left.wave(State { depth, velocity: [contact, across_left] }),
            side_right.wave(State { depth, velocity: [-contact, across_right] }),
        ];
        Self { sides, waves, contact, origin }
    }

    /// The left and right star states.
    pub(crate) fn stars(&self) -> [State; 2] {
        let [left, right] = self.waves.map(|wave| wave.star);
        assert_eq!(left.depth.to_bits(), right.depth.to_bits(), "h does not jump there");
        [left, right.mirrored()]
    }

    /// The speeds of the parts' edges, from left to right: the left wave's head and tail, the
    /// contact, and the right wave's tail and head. A shock's head and tail are equal.
    pub(crate) fn speeds(&self) -> [f64; 5] {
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

    /// The parts of the solution, from left to right, one more than the edges of
    /// [`Self::speeds`].
    fn parts(&self) -> [Part; 6] {
        let ([left, right], [star_left, star_right]) = (self.sides, self.stars());
        assert!(left.celerity > 0.0, "an admissible state has a celerity");
        assert!(right.celerity > 0.0, "an admissible state has a celerity");
        [
            Part::Uniform(left.state),
            Part::LeftFan(left),
            Part::Uniform(star_left),
            Part::Uniform(star_right),
            Part::RightFan(right),
            Part::Uniform(right.state.mirrored()),
        ]
    }

    /// The means of the conserved variables over `piece`, which lies in the part `part`.
    fn mean(&self, part: Part, piece: Piece) -> [f64; 4] {
        let Piece { start, end, time } = piece;
        assert!(start < end, "a mean is taken over a piece that is not empty");
        let speed = |place: f64| {
            assert!(time > 0.0, "a fan opens after t = 0");
            (place - self.origin) / time
        };
        let mean = match part {
            Part::Uniform(state) => state.conserved(),
            Part::LeftFan(side) => side.fan_mean([speed(start), speed(end)]),
            Part::RightFan(side) => {
                let [mass, normal, transverse, bed] = side.fan_mean([-speed(end), -speed(start)]);
                [mass, -normal, transverse, bed]
            }
        };
        assert!(mean.iter().all(|value| value.is_finite()), "a mean is finite");
        mean
    }

    /// The averages of the conserved variables over `cell`: the sum over the parts of the solution
    /// of the share of the cell that lies in each times the part's mean there. A cell inside a
    /// constant part has its state exactly.
    pub(crate) fn average(&self, cell: Piece) -> [f64; 4] {
        let [first, second, third, fourth, last] = self.places(cell.time);
        let edges = [f64::NEG_INFINITY, first, second, third, fourth, last, f64::INFINITY];
        assert!(cell.start < cell.end, "a cell is not empty");
        let mut average = [0.0; 4];
        let mut covered = 0.0;
        for (part, bounds) in self.parts().into_iter().zip(edges.windows(2)) {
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
    /// The state inside the side's rarefaction at the speed `speed`.
    fn fan_state(self, speed: f64) -> State {
        let [_, transverse] = self.state.velocity;
        let celerity = self.celerity_at(speed);
        assert!(celerity > 0.0, "a fan's celerity is positive");
        State { depth: celerity * celerity / GRAVITY, velocity: [speed + celerity, transverse] }
    }

    /// The state at the speed 0 where the side runs out into a dry bed, or none if the bed is dry
    /// there: the water's front moves at u + 2c, and the rarefaction's head at u − c.
    fn state_beside_a_dry_bed(self) -> Option<State> {
        let [own, _] = self.state.velocity;
        let (head, front) = (own - self.celerity, own + 2.0 * self.celerity);
        assert!(head < front, "the head runs ahead of the front");
        if front <= 0.0 {
            None
        } else if head >= 0.0 {
            Some(self.state)
        } else {
            Some(self.fan_state(0.0))
        }
    }
}

/// The solution sampled at a speed, for Godunov's flux and the self-tests.
#[cfg(test)]
impl Solution {
    /// The solution at the speed ξ = (x − x₀)/t. On the contact it is the right star state.
    pub(crate) fn sample(&self, speed: f64) -> State {
        assert!(speed.is_finite(), "the solution is sampled at a finite speed");
        let ([left, right], [wave_left, wave_right]) = (self.sides, self.waves);
        let on_left = speed < self.contact;
        let (side, wave, own) =
            if on_left { (left, wave_left, speed) } else { (right, wave_right, -speed) };
        let state = if own <= wave.head {
            side.state
        } else if own < wave.tail {
            side.fan_state(own)
        } else {
            wave.star
        };
        assert!(state.depth > 0.0, "the solution is admissible");
        if on_left { state } else { state.mirrored() }
    }
}

/// The physical flux of the exact solution between `left` and `right` at ξ = 0, Godunov's.
///
/// Two states that part faster than their rarefactions can follow, `u_R` − `u_L` ≥ 2 (`c_L` +
/// `c_R`), leave a dry bed between them and have no star state. Each side then runs out in a
/// rarefaction to its front at u + 2c, and nothing flows through a face that lies on the dry bed.
#[cfg(test)]
pub(crate) fn exact_flux(left: State, right: State) -> [f64; 4] {
    if rarefaction_depth(left, right) > 0.0 {
        return Solution::new(Riemann { left, right, origin: 0.0 }).sample(0.0).flux();
    }
    let sides = [left, right.mirrored()].map(|state| Side::new(state).state_beside_a_dry_bed());
    let [from_left, from_right] = sides;
    assert!(from_left.is_none() || from_right.is_none(), "the dry bed parts the two sides");
    let wet = from_left.or_else(|| from_right.map(State::mirrored));
    let flux = wet.map_or([0.0; 4], State::flux);
    assert!(flux.iter().all(|part| part.is_finite()), "the exact flux is finite");
    flux
}

/// The exact cell averages of `problem` at `time` on `cells` cells of [0, 1), cell i over [i/N,
/// (i + 1)/N): the four variables in the order of [`ShallowWaterVariable::ALL`], for a problem
/// along x over the bed b = 0. The solution is that on the whole line, whatever has left [0, 1).
///
/// N is a power of two.
pub(crate) fn exact_cell_averages(
    problem: Riemann,
    cells: CellCount,
    time: f64,
) -> [Box<[f64]>; 4] {
    let count = cells.value();
    assert!(time >= 0.0, "the time {time} is not negative");
    assert!(count.is_power_of_two(), "the cell edges must be exact: N = {count}");
    assert!(count <= CELLS_LIMIT, "at most {CELLS_LIMIT} cells, got {count}");
    let (solution, scale) = (Solution::new(problem), f64::from(count));
    let averages: Box<[[f64; 4]]> = (0..count)
        .map(|cell| {
            let (start, end) = (f64::from(cell) / scale, f64::from(cell + 1) / scale);
            solution.average(Piece { start, end, time })
        })
        .collect();
    let rows = ShallowWaterVariable::ALL.map(|variable| -> Box<[f64]> {
        averages.iter().map(|average| component(*average, variable)).collect()
    });
    assert!(rows.iter().all(|row| row.len() == cells.to_usize()), "one average per cell");
    rows
}

/// The entry of `variable` in `values`, one per variable in the order of
/// [`ShallowWaterVariable::ALL`].
pub(crate) fn component(values: [f64; 4], variable: ShallowWaterVariable) -> f64 {
    let [depth, along_x, along_y, bed] = values;
    assert!(depth.is_finite(), "the depth {depth} is finite");
    assert!(bed.is_finite(), "the bed {bed} is finite");
    match variable {
        ShallowWaterVariable::Depth => depth,
        ShallowWaterVariable::MomentumX => along_x,
        ShallowWaterVariable::MomentumY => along_y,
        ShallowWaterVariable::Bed => bed,
    }
}

#[cfg(test)]
mod edge_tests;
