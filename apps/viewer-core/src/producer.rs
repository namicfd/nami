//! Producers of exact and reference solutions: `accepts`, `times` and `averages`, built on
//! `reference`'s exact solutions (ADR-20261217-0004, point 3).
//!
//! A [`Producer`] is made from what a run's index says, by [`Producer::accepts`], which refuses
//! every definition that it does not cover and names the key or the limit. It then gives cell
//! averages on the run's own cells, at the times that it says it has.
//!
//! There are two so far: [`Advection`], and [`ShockTube`] for the Euler equations. An index comes
//! from outside the program, so `accepts` and `averages` check each limit that the function of
//! `reference` that they call asserts, `reference::advection::exact_cell_averages` or
//! `reference::euler::exact::exact_cell_averages`, and refuse as an error what would reach an
//! assertion there.

use anyhow::{Context as _, bail};
use base::index::CellCount;
use kernels::math;
use ndf::index::{Axis, Coordinates, Description, Mesh, ProblemSection};
use ndf::toml::{Value, echo};
use reference::advection::{Profile, Shape, exact_cell_averages};
use reference::euler::exact::{self, Riemann, Solution, State};

/// The problem that [`Advection`] covers, and its equation system: the solver's advection
/// example gives both this name.
pub const ADVECTION: &str = "advection";

/// The problem that [`ShockTube`] covers, and its equation system: the solver's Euler example
/// gives both this name.
pub const EULER: &str = "euler";

/// The one variable of the advection system.
const VARIABLE: &str = "u";

/// The key of the speed a along the active axis.
const KEY_SPEED: &str = "advection.speed";

/// The key of the initial profile, `smooth` or `pulse`.
const KEY_PROFILE: &str = "advection.profile";

/// The key of the pulse's lower end.
const KEY_PULSE_START: &str = "advection.pulse_start";

/// The key of the pulse's upper end.
const KEY_PULSE_END: &str = "advection.pulse_end";

/// The key of the boundary condition.
const KEY_BOUNDARY: &str = "mesh.boundary";

/// The parameters that [`Advection`] covers. It needs each of them.
const KEYS: [&str; 5] = [KEY_SPEED, KEY_PROFILE, KEY_PULSE_START, KEY_PULSE_END, KEY_BOUNDARY];

/// The fewest cells that advection's `exact_cell_averages` takes.
const CELLS_FEWEST: u32 = 4;

/// The fewest cells of a shock tube, whose active axis has more than one.
const SHOCK_TUBE_CELLS_FEWEST: u32 = 2;

/// The most cells that either `exact_cell_averages` takes, 2²⁰.
const CELLS_MOST: u32 = 1 << 20;

/// The narrowest pulse that `exact_cell_averages` takes, 8ε.
const PULSE_NARROWEST: f64 = 8.0 * f64::EPSILON;

/// The key of the ratio of specific heats γ.
const KEY_GAMMA: &str = "euler.gamma";

/// The key of the initial state, of which [`ShockTube`] covers `shock tube`.
const KEY_EULER_PROFILE: &str = "euler.profile";

/// The key of the place x₀ of the shock tube's jump.
const KEY_JUMP: &str = "euler.jump";

/// The keys of a state of the shock tube.
#[derive(Clone, Copy, Debug)]
struct StateKeys {
    /// That of the density ρ.
    density: &'static str,
    /// Those of the velocity: u along the active axis, then v and w along the next two in cyclic
    /// order.
    velocity: [&'static str; 3],
    /// That of the pressure p.
    pressure: &'static str,
}

/// The keys of the state left of the jump.
const LEFT: StateKeys = StateKeys {
    density: "euler.left_density",
    velocity: ["euler.left_u", "euler.left_v", "euler.left_w"],
    pressure: "euler.left_pressure",
};

/// The keys of the state right of the jump.
const RIGHT: StateKeys = StateKeys {
    density: "euler.right_density",
    velocity: ["euler.right_u", "euler.right_v", "euler.right_w"],
    pressure: "euler.right_pressure",
};

/// The parameters that [`ShockTube`] covers. It needs each of them but the last three, the
/// amplitudes of the example's profile `wave`, which play no part in a shock tube.
const SHOCK_TUBE_KEYS: [&str; 17] = [
    KEY_BOUNDARY,
    KEY_GAMMA,
    KEY_EULER_PROFILE,
    KEY_JUMP,
    LEFT.density,
    LEFT.velocity[0],
    LEFT.velocity[1],
    LEFT.velocity[2],
    LEFT.pressure,
    RIGHT.density,
    RIGHT.velocity[0],
    RIGHT.velocity[1],
    RIGHT.velocity[2],
    RIGHT.pressure,
    "euler.wave_density",
    "euler.wave_v",
    "euler.wave_w",
];

/// The ratio of specific heats of the gas that `reference::euler::exact` solves for.
const GAMMA: f64 = 1.4;

/// The largest density and pressure that [`ShockTube`] covers, 2³⁰; the least is its reciprocal.
///
/// This and the four limits below keep the solution inside what `reference::euler::exact` asserts,
/// with room to spare: Toro's five tests lie inside them. A seventh root there takes 2⁻⁴⁰ to 2⁴⁰,
/// and a square root 10⁻³⁰ to 10³⁰.
const STATE_LARGEST: f64 = 1_073_741_824.0;

/// The largest ratio of the two densities, and of the two pressures, that [`ShockTube`] covers,
/// 2¹⁷. That of the pressures in Toro's test 3 is 10⁵.
const RATIO_LARGEST: f64 = 131_072.0;

/// The largest velocity that [`ShockTube`] covers, in either direction, over the smaller of the two
/// sound speeds, 2¹⁰: far above it, `f64` cannot tell the speeds of the waves apart.
const SPEED_LARGEST: f64 = 1024.0;

/// The fastest that the two states may part, `u_R` − `u_L`, over the sum of their sound speeds.
/// From 5 on they leave a vacuum. Up to 35/8 the sound speeds next to the contact add up to an
/// eighth of theirs or more, so the pressure there is at least 2⁻²¹ of the lower of the two, and
/// 2⁻³⁸ of the higher: the seventh root of either ratio can be taken.
const PARTING_FASTEST: f64 = 4.375;

/// The shortest way that sound goes in either state until a time after t = 0 that [`ShockTube`]
/// answers at, in widths of the domain, 2⁻⁴⁰. The places of the waves are rounded to about 2⁻⁵³, so
/// near a way of that length they no longer tell the speeds inside a rarefaction. The limit keeps a
/// factor of about 2¹³ from there.
const SOUND_SHORTEST: f64 = 1.0 / 1_099_511_627_776.0;

/// The axes, in the order of the mesh's arrays.
const AXES: [Axis; 3] = [Axis::AlongX, Axis::AlongY, Axis::AlongZ];

/// The times at which a producer has its solution.
#[derive(Clone, Debug, PartialEq)]
pub enum Times {
    /// No list: any time may be asked for. [`Producer::averages`] still refuses one at which its
    /// solution does not hold, such as one after a wave of [`ShockTube`] has reached a boundary.
    Any,
    /// These times only.
    Listed(Box<[f64]>),
}

/// How near a producer's averages are to the solution's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Accuracy {
    /// They come from a closed formula for the averages, in which a root may be solved for until it
    /// no longer changes, as the star pressure of [`ShockTube`] is: only rounding separates them.
    /// It may grow with the time, as that of the shift of [`Advection`] does.
    Exact,
    /// They come from quadrature.
    Quadrature {
        /// The largest absolute error of an average.
        bound: f64,
    },
}

/// The answer of a producer: one variable's cell averages at one time.
#[derive(Clone, Debug, PartialEq)]
pub struct Averages {
    /// The averages, one per cell along the run's active axis, in the cells' order.
    pub values: Box<[f64]>,
    /// How near they are to the solution's own.
    pub accuracy: Accuracy,
}

/// An exact or reference solution of the problem that a run's index defines.
pub trait Producer: Sized {
    /// The producer for the run that `definition` describes, chosen by `[problem]`,
    /// `[problem.parameters]` and `[mesh]` together, never by the problem's name alone.
    ///
    /// # Errors
    ///
    /// When the producer does not cover the definition. The error names the key or the limit.
    fn accepts(definition: &Description) -> anyhow::Result<Self>;

    /// The times at which the producer has its solution.
    fn times(&self) -> Times;

    /// The cell averages, never point values, of `variable` at `time` on the run's `cells`
    /// along its active axis.
    ///
    /// # Errors
    ///
    /// When the producer has no such variable or time, or `cells` is not the run's count.
    fn averages(&self, variable: &str, cells: CellCount, time: f64) -> anyhow::Result<Averages>;
}

/// The exact solution of linear advection along one axis of [0, 1) with periodic boundaries:
/// u(x, t) = u₀(x − a t), from the smooth profile or the pulse of `reference::advection`.
///
/// Its shift a t is one `f64` product, off by up to half a unit in its last place, which is at
/// most 2⁻⁵³ of the distance moved. For a < 0, reducing it into [0, 1] rounds again, by up to 2⁻⁵⁴
/// of a period. So after k periods the averages are those of a profile up to about
/// (k + ½) · 2⁻⁵³ periods away from the exact one.
#[derive(Clone, Copy, Debug)]
pub struct Advection {
    /// The speed a along the active axis, finite.
    speed: f64,
    /// The initial profile, within the limits of `exact_cell_averages`.
    shape: Shape,
    /// The run's cells along its active axis, within the limits of `exact_cell_averages`.
    cells: CellCount,
}

impl Producer for Advection {
    fn accepts(definition: &Description) -> anyhow::Result<Self> {
        let problem = Problem::new(&definition.problem, ADVECTION, &KEYS)?;
        problem.refuse_other_text(KEY_BOUNDARY, "periodic")?;
        let speed = problem.float(KEY_SPEED)?;
        if !speed.is_finite() {
            bail!("`{KEY_SPEED}` is {speed:e}, and the advection producer needs a finite speed");
        }
        let shape = shape(problem)?;
        let (_, cells) = active_cells(&definition.mesh, ADVECTION, CELLS_FEWEST)?;
        assert!(cells.value().is_power_of_two(), "the mesh was checked");
        Ok(Self { speed, shape, cells })
    }

    fn times(&self) -> Times {
        Times::Any
    }

    fn averages(&self, variable: &str, cells: CellCount, time: f64) -> anyhow::Result<Averages> {
        if variable != VARIABLE {
            bail!(
                "the advection producer has no variable `{}`: it has `{VARIABLE}` only",
                echo(variable)
            );
        }
        if cells != self.cells {
            bail!(
                "the advection producer answers on the run's own {} cells, not on {}",
                self.cells.value(),
                cells.value()
            );
        }
        let distance = self.speed * time;
        if !distance.is_finite() {
            bail!(
                "the shift `{KEY_SPEED}` · t = {:e} · {time:e} is not finite: ask for a time at \
                 which it is",
                self.speed
            );
        }
        // In [0, 1], where the function takes every shift: a tiny negative distance rounds to 1.
        // #[gamma::skip(literal.float_negate, reason = "the sign of a divisor plays no part")]
        let shift = distance.rem_euclid(1.0);
        assert!((0.0..=1.0).contains(&shift), "a reduced shift is in [0, 1], got {shift}");
        let profile = Profile { shape: self.shape, rotation: 0 };
        let values = exact_cell_averages(profile, cells, shift);
        assert_eq!(values.len(), cells.to_usize(), "one average per cell");
        Ok(Averages { values, accuracy: Accuracy::Exact })
    }
}

/// The exact solution of a shock tube along one axis of [0, 1) with outflow boundaries, from
/// `reference::euler::exact`: a Riemann problem of the Euler equations of a gas with γ = 1.4.
///
/// The solution is that on the whole line, so it is the run's only until its first wave reaches a
/// boundary, and [`Producer::averages`] refuses a later time.
///
/// It is also not quite the run's where the jump lies inside the first or the last cell and the gas
/// flows in there faster than sound: the outflow boundary copies that cell's average of both
/// states, and not the state beyond the jump.
#[derive(Clone, Copy, Debug)]
pub struct ShockTube {
    /// The two states, in the frame of the active axis, and the place of the jump, within the
    /// limits that [`refuse_extremes`] checks.
    problem: Riemann,
    /// The active axis.
    axis: Axis,
    /// The run's cells along it, within the limits of `exact_cell_averages`.
    cells: CellCount,
    /// The smaller of the two states' sound speeds.
    sound: f64,
    /// The time at which the first wave reaches a boundary.
    arrival: f64,
    /// The speeds of the tail and the head of the wave on the right, equal for a shock.
    right_wave: [f64; 2],
}

impl Producer for ShockTube {
    fn accepts(definition: &Description) -> anyhow::Result<Self> {
        let problem = Problem::new(&definition.problem, EULER, &SHOCK_TUBE_KEYS)?;
        problem.refuse_other_text(KEY_EULER_PROFILE, "shock tube")?;
        problem.refuse_other_text(KEY_BOUNDARY, "outflow")?;
        let gamma = problem.float(KEY_GAMMA)?;
        if gamma.to_bits() != GAMMA.to_bits() {
            bail!("`{KEY_GAMMA}` is {gamma:?}, and the exact solution is of a gas with {GAMMA:?}");
        }
        let origin = problem.float(KEY_JUMP)?;
        if !origin.is_finite() || origin <= 0.0 || origin >= 1.0 {
            bail!("`{KEY_JUMP}` is {origin:?}, and the jump has to lie inside the domain [0, 1)");
        }
        let (left, right) = (problem.state(LEFT)?, problem.state(RIGHT)?);
        let sound = refuse_extremes(left, right)?;
        let (axis, cells) = active_cells(&definition.mesh, EULER, SHOCK_TUBE_CELLS_FEWEST)?;
        assert!(cells.value().is_power_of_two(), "the mesh was checked");
        let riemann = Riemann { left, right, origin };
        let [first, _, _, right_tail, last] = Solution::new(riemann).speeds();
        // A wave that moves away from a boundary never reaches it, as the first one does not in a
        // supersonic flow to the right.
        let to_lower = if first < 0.0 { origin / -first } else { f64::INFINITY };
        let to_upper = if last > 0.0 { (1.0 - origin) / last } else { f64::INFINITY };
        // #[gamma::skip(relational.lt_to_le, reason = "equal times are one arrival")]
        let arrival = if to_lower < to_upper { to_lower } else { to_upper };
        assert!(arrival.is_finite(), "the first wave moves left or the last one right");
        let right_wave = [right_tail, last];
        Ok(Self { problem: riemann, axis, cells, sound, arrival, right_wave })
    }

    fn times(&self) -> Times {
        Times::Any
    }

    fn averages(&self, variable: &str, cells: CellCount, time: f64) -> anyhow::Result<Averages> {
        // In the order of the function's rows, which are in the frame of the active axis: the
        // momentum along it, then those along the next two in cyclic order.
        let [normal, second, third] = match self.axis {
            Axis::AlongX => ["momentum_x", "momentum_y", "momentum_z"],
            Axis::AlongY => ["momentum_y", "momentum_z", "momentum_x"],
            Axis::AlongZ => ["momentum_z", "momentum_x", "momentum_y"],
        };
        let names = ["density", normal, second, third, "energy"];
        let Some(row) = names.iter().position(|name| *name == variable) else {
            bail!(
                "the {EULER} producer has no variable `{}`: it has the conserved ones, `density`, \
                 `momentum_x`, `momentum_y`, `momentum_z` and `energy`",
                echo(variable)
            );
        };
        if cells != self.cells {
            bail!(
                "the {EULER} producer answers on the run's own {} cells, not on {}",
                self.cells.value(),
                cells.value()
            );
        }
        if !(0.0..=self.arrival).contains(&time) {
            bail!(
                "a wave reaches a boundary at t = {:?}, and the exact solution, which is of the \
                 whole line, is the run's from 0 until then: ask for a time in that range, not \
                 {time:?}",
                self.arrival
            );
        }
        if time > 0.0 && time * self.sound < SOUND_SHORTEST {
            let shortest = SOUND_SHORTEST / self.sound;
            let other = if shortest < self.arrival {
                format!(", or for {shortest:e} on")
            } else {
                String::new()
            };
            bail!(
                "t = {time:e} is too short: the waves have to move well beyond the rounding of \
                 their places, so ask for t = 0{other}"
            );
        }
        self.refuse_sliver(time)?;
        let rows = exact::exact_cell_averages(self.problem, cells, time);
        let values = rows.into_iter().nth(row).expect("the function gives a row a variable");
        assert_eq!(values.len(), cells.to_usize(), "one average per cell");
        Ok(Averages { values, accuracy: Accuracy::Exact })
    }
}

impl ShockTube {
    /// Checks that at `time` the right rarefaction fills no piece of a cell whose two ends round to
    /// one place when they are mirrored about the jump. `reference::euler::exact` mirrors them so,
    /// by the same operations, and asserts that the mirrored piece is not empty.
    fn refuse_sliver(&self, time: f64) -> anyhow::Result<()> {
        assert!(time >= 0.0, "the time was checked, got {time}");
        let origin = self.problem.origin;
        let [tail, head] = self.right_wave.map(|speed| origin + time * speed);
        assert!(tail <= head, "the head of a wave runs ahead of its tail: {tail}, {head}");
        let mirrored = |place: f64| origin - (place - origin);
        let count = f64::from(self.cells.value());
        for cell in self.cells.indices() {
            let start = math::max(f64::from(cell.value()) / count, tail);
            let end = math::min(f64::from(cell.value() + 1) / count, head);
            if start < end && mirrored(end) >= mirrored(start) {
                bail!(
                    "at t = {time:?} the part of cell {} that a rarefaction fills, {:e} wide, is \
                     lost to rounding in the exact solution: another time may do",
                    cell.value(),
                    end - start
                );
            }
        }
        Ok(())
    }
}

/// Checks that the two states of a shock tube, whose densities and pressures are within
/// [`STATE_LARGEST`], are ones that `reference::euler::exact` solves for, and gives the smaller of
/// their sound speeds.
fn refuse_extremes(left: State, right: State) -> anyhow::Result<f64> {
    for (key, other_key, one, other) in [
        (LEFT.density, RIGHT.density, left.density, right.density),
        (LEFT.pressure, RIGHT.pressure, left.pressure, right.pressure),
    ] {
        let ratio = math::max(one / other, other / one);
        if ratio > RATIO_LARGEST {
            bail!(
                "`{key}`, {one:e}, and `{other_key}`, {other:e}, differ by the factor {ratio:e}, \
                 and the exact solution needs one of at most {RATIO_LARGEST}"
            );
        }
    }
    // #[gamma::skip(collection.reverse_array, reason = "their minimum and sum ignore the order")]
    let [sound_left, sound_right] =
        [left, right].map(|state| math::sqrt(GAMMA * state.pressure / state.density));
    let sound = math::min(sound_left, sound_right);
    assert!(sound > 0.0, "a gas with a pressure has a sound speed, got {sound}");
    let fastest = SPEED_LARGEST * sound;
    for (keys, state) in [(LEFT, left), (RIGHT, right)] {
        for (key, speed) in keys.velocity.into_iter().zip(state.velocity) {
            if !(-fastest..=fastest).contains(&speed) {
                bail!(
                    "`{key}` is {speed:e}, and the exact solution needs a velocity of at most \
                     {SPEED_LARGEST} times the smaller sound speed, {fastest:e}, in either \
                     direction"
                );
            }
        }
    }
    let ([normal_left, ..], [normal_right, ..]) = (left.velocity, right.velocity);
    let parting = normal_right - normal_left;
    let parting_fastest = PARTING_FASTEST * (sound_left + sound_right);
    if parting > parting_fastest {
        bail!(
            "`{}` is above `{}` by {parting:e}, which leaves a vacuum between the states, or \
             nearly one: the exact solution needs a difference of at most {parting_fastest:e}",
            RIGHT.velocity[0],
            LEFT.velocity[0]
        );
    }
    Ok(sound)
}

/// The `[problem]` of an index, as the producer of one problem reads it.
#[derive(Clone, Copy, Debug)]
struct Problem<'index> {
    /// The section.
    section: &'index ProblemSection,
    /// The problem that the producer covers, which names it in a message.
    producer: &'static str,
    /// The parameters that the producer covers.
    keys: &'static [&'static str],
}

impl<'index> Problem<'index> {
    /// The problem in `section`, after checking that its name and its equation system are
    /// `producer`, and that `keys` hold each of its parameters.
    fn new(
        section: &'index ProblemSection,
        producer: &'static str,
        keys: &'static [&'static str],
    ) -> anyhow::Result<Self> {
        for (key, held) in [("problem.name", &section.name), ("problem.system", &section.system)] {
            if **held != *producer {
                bail!(
                    "`{key}` is \"{}\", and the {producer} producer covers \"{producer}\" only",
                    echo(held)
                );
            }
        }
        let unknown = section.parameters.iter().find(|held| !keys.contains(&&*held.name));
        if let Some(parameter) = unknown {
            bail!(
                "the {producer} producer does not cover the parameter `{}`: it covers `{}`",
                echo(&parameter.name),
                keys.join("`, `")
            );
        }
        Ok(Self { section, producer, keys })
    }

    /// The value of the parameter `key`.
    fn parameter(self, key: &'static str) -> anyhow::Result<&'index Value> {
        assert!(self.keys.contains(&key), "`{key}` is a parameter that the producer covers");
        let found = self.section.parameters.iter().find(|held| &*held.name == key);
        let held = found.with_context(|| {
            format!(
                "the {} producer needs the parameter `{key}`, and the index has none",
                self.producer
            )
        })?;
        Ok(&held.value)
    }

    /// The float that the parameter `key` holds.
    fn float(self, key: &'static str) -> anyhow::Result<f64> {
        match self.parameter(key)? {
            Value::Float(value) => Ok(*value),
            Value::Text(_) | Value::Integer(_) | Value::Boolean(_) => {
                bail!("`{key}` is not a float, and the {} producer needs one", self.producer)
            }
        }
    }

    /// The string that the parameter `key` holds.
    fn text(self, key: &'static str) -> anyhow::Result<&'index str> {
        match self.parameter(key)? {
            Value::Text(value) => Ok(value),
            Value::Float(_) | Value::Integer(_) | Value::Boolean(_) => {
                bail!("`{key}` is not a string, and the {} producer needs one", self.producer)
            }
        }
    }

    /// Checks that the parameter `key` holds the string `covered`.
    fn refuse_other_text(self, key: &'static str, covered: &str) -> anyhow::Result<()> {
        let held = self.text(key)?;
        if held != covered {
            bail!(
                "`{key}` is \"{}\", and the {} producer covers \"{covered}\" only",
                echo(held),
                self.producer
            );
        }
        Ok(())
    }

    /// The state of a shock tube that the parameters `keys` hold, whose density and pressure lie
    /// within [`STATE_LARGEST`]. Its velocity is not checked.
    fn state(self, keys: StateKeys) -> anyhow::Result<State> {
        let within = |key: &'static str| {
            let value = self.float(key)?;
            let least = 1.0 / STATE_LARGEST;
            if !(least..=STATE_LARGEST).contains(&value) {
                bail!(
                    "`{key}` is {value:e}, and the exact solution needs it from {least:e} to \
                     {STATE_LARGEST:e}"
                );
            }
            Ok(value)
        };
        let [normal, second, third] = keys.velocity;
        let state = State {
            density: within(keys.density)?,
            velocity: [self.float(normal)?, self.float(second)?, self.float(third)?],
            pressure: within(keys.pressure)?,
        };
        assert!(state.density > 0.0, "the density was checked");
        assert!(state.pressure > 0.0, "the pressure was checked");
        Ok(state)
    }
}

/// The initial profile that `problem` defines. The smooth profile needs the pulse's keys too, as in
/// the solver's example. Unlike the example, this then leaves their values unchecked.
fn shape(problem: Problem<'_>) -> anyhow::Result<Shape> {
    let start = problem.float(KEY_PULSE_START)?;
    let end = problem.float(KEY_PULSE_END)?;
    match problem.text(KEY_PROFILE)? {
        "smooth" => return Ok(Shape::Smooth),
        "pulse" => {}
        other => bail!(
            "`{KEY_PROFILE}` is \"{}\", and the advection producer covers \"smooth\" and \
             \"pulse\" only",
            echo(other)
        ),
    }
    if !(-1.0..1.0).contains(&start) {
        bail!("`{KEY_PULSE_START}` is {start:e}, and the exact averages need it in [-1, 1)");
    }
    if !(..=1.0).contains(&end) || end <= start {
        bail!(
            "`{KEY_PULSE_END}` is {end:e}, and the exact averages need it above \
             `{KEY_PULSE_START}`, {start:e}, and at most 1"
        );
    }
    let width = end - start;
    if !(PULSE_NARROWEST..=1.0).contains(&width) {
        bail!(
            "the pulse from `{KEY_PULSE_START}`, {start:e}, to `{KEY_PULSE_END}`, {end:e}, is \
             {width:e} wide, and the exact averages need a width from {PULSE_NARROWEST:e} to 1"
        );
    }
    assert!(start < end, "a pulse with a width ends after it starts");
    Ok(Shape::Pulse { start, end })
}

/// The one active axis of `mesh`, the one with more than one cell, and its cells, after checking
/// for `producer` that they are a power of two from `fewest` to [`CELLS_MOST`], and that the domain
/// along the axis is [0, 1). The solution is constant along the other axes, so their bounds do not
/// matter.
fn active_cells(mesh: &Mesh, producer: &str, fewest: u32) -> anyhow::Result<(Axis, CellCount)> {
    // The exact averages are on a Cartesian mesh: another system would not compile here.
    let Coordinates::Cartesian = mesh.coordinates;
    if mesh.levels != 1 {
        bail!("`mesh.levels` is {}, and the {producer} producer covers 1 only", mesh.levels);
    }
    let bounds = mesh.lower.into_iter().zip(mesh.upper);
    let mut active =
        AXES.into_iter().zip(mesh.cells).zip(bounds).filter(|((_, cells), _)| *cells != 1);
    let (Some(((axis, cells), (lower, upper))), None) = (active.next(), active.next()) else {
        bail!(
            "`mesh.cells` is {:?} along x, y and z, and the {producer} producer needs more than \
             one cell along exactly one axis: a power of two from {fewest} to {CELLS_MOST}",
            mesh.cells
        );
    };
    let name = axis.name();
    if lower != 0.0 {
        bail!("`mesh.lower.{name}` is {lower:e}, and the exact averages need the domain [0, 1)");
    }
    if upper.to_bits() != 1.0_f64.to_bits() {
        bail!("`mesh.upper.{name}` is {upper:e}, and the exact averages need the domain [0, 1)");
    }
    // A statement of its own, so that the skip covers this limit alone.
    // #[gamma::skip(expr.increment, reason = "one more than the most is no power of two")]
    let few_enough = (..=CELLS_MOST).contains(&cells);
    if cells < fewest || !few_enough || !cells.is_power_of_two() {
        bail!(
            "`mesh.cells.{name}` is {cells}, and the exact averages need a power of two from \
             {fewest} to {CELLS_MOST}"
        );
    }
    assert!(cells > 1, "an active axis has more than one cell");
    Ok((axis, CellCount::new(cells)))
}

#[cfg(test)]
mod tests {
    use ndf::index::Parameter;
    use ndf::write::Values;

    use super::*;
    use crate::run::support::{Written, description};

    /// The definition of a run of the pulse [0.3, 0.45) with speed 1 on 32 cells along x: its
    /// problem, parameters and mesh are as the solver's advection example records them.
    fn pulse_run() -> Description {
        let mut defined = description(&Written::new(Values::F64(&[0.0; 32])));
        let parameter = |name: &str, value| Parameter { name: name.into(), value };
        defined.problem.parameters = Box::new([
            parameter("mesh.boundary", Value::Text("periodic".into())),
            parameter("advection.speed", Value::Float(1.0)),
            parameter("advection.profile", Value::Text("pulse".into())),
            parameter("advection.pulse_start", Value::Float(0.3)),
            parameter("advection.pulse_end", Value::Float(0.45)),
        ]);
        assert_eq!(&*defined.problem.name, "advection", "the example's name");
        assert_eq!(defined.mesh.cells, [32, 1, 1], "one active axis");
        defined
    }

    /// `defined` with the parameter `name` set to `value`.
    fn with(mut defined: Description, name: &str, value: Value) -> Description {
        let mut parameters = defined.problem.parameters.iter_mut();
        let held = parameters.find(|held| &*held.name == name);
        held.expect("the definition has the parameter").value = value;
        defined
    }

    /// `defined` with the pulse from `start` to `end`.
    fn with_pulse(defined: Description, (start, end): (f64, f64)) -> Description {
        let started = with(defined, "advection.pulse_start", Value::Float(start));
        with(started, "advection.pulse_end", Value::Float(end))
    }

    /// The message with which the advection producer refuses `defined`.
    fn refusal(defined: &Description) -> String {
        let error = Advection::accepts(defined).expect_err("the definition is refused");
        let message = error.to_string();
        assert!(!message.contains('\n'), "a refusal is one line: {message}");
        message
    }

    /// The bits of the averages of `defined` at `time`, after checking that they are exact.
    fn averages_bits(defined: &Description, time: f64) -> Box<[u64]> {
        let producer = Advection::accepts(defined).expect("the definition is covered");
        let cells = CellCount::new(defined.mesh.cells[0]);
        let averages = producer.averages("u", cells, time).expect("any time has averages");
        assert_eq!(averages.accuracy, Accuracy::Exact);
        assert_eq!(averages.values.len(), cells.to_usize(), "one average per cell");
        averages.values.iter().map(|average| average.to_bits()).collect()
    }

    /// The bits of `reference`'s averages of `shape` on 32 cells at `shift`.
    fn reference_bits(shape: Shape, shift: f64) -> Box<[u64]> {
        let profile = Profile { shape, rotation: 0 };
        let averages = exact_cell_averages(profile, CellCount::new(32), shift);
        assert_eq!(averages.len(), 32, "one average per cell");
        assert!(averages.iter().any(|&average| average > 0.0), "the profile is not empty");
        averages.iter().map(|average| average.to_bits()).collect()
    }

    /// The pulse of [`pulse_run`].
    const PULSE: Shape = Shape::Pulse { start: 0.3, end: 0.45 };

    // Goal: the definition that the solver's example records is accepted, with either profile and
    // along any axis, and answers at any time; `averages` refuses another variable, a cell count
    // that is not the run's, and a time whose shift is not finite.
    #[test]
    fn advection_accepts_a_definition_it_covers() {
        let producer = Advection::accepts(&pulse_run()).expect("the pulse is covered");
        assert_eq!(producer.times(), Times::Any);
        let smooth = with(pulse_run(), "advection.profile", Value::Text("smooth".into()));
        let smooth_producer = Advection::accepts(&smooth).expect("the smooth profile is covered");
        assert!(matches!(smooth_producer.shape, Shape::Smooth), "the profile that the key names");
        let mut along_z = pulse_run();
        along_z.mesh.cells = [1, 1, 32];
        along_z.mesh.upper = [0.5, 0.25, 1.0];
        let producer_z = Advection::accepts(&along_z).expect("a run along z is covered");
        assert_eq!(producer_z.cells.value(), 32, "the cells along z");
        let cells = CellCount::new(32);
        let refused = [
            (producer.averages("density", cells, 0.0), "`density`"),
            (producer.averages("u", CellCount::new(64), 0.0), "own 32 cells, not on 64"),
            (producer.averages("u", cells, f64::INFINITY), "not finite"),
            (producer.averages("u", cells, f64::NAN), "not finite"),
        ];
        for (answer, part) in refused {
            let message = answer.expect_err("the request is refused").to_string();
            assert!(message.contains(part), "the message says {part}: {message}");
        }
    }

    // Goal: a parameter that the producer does not cover is refused by name, though the others
    // are as it needs them.
    #[test]
    fn an_unknown_parameter_is_refused_by_name() {
        let mut defined = pulse_run();
        let source = Parameter { name: "advection.source".into(), value: Value::Float(0.0) };
        let mut parameters = defined.problem.parameters.into_vec();
        parameters.push(source);
        defined.problem.parameters = parameters.into_boxed_slice();
        let message = refusal(&defined);
        assert!(message.contains("parameter `advection.source`"), "the name: {message}");
    }

    // Goal: a value that the producer cannot reproduce, or of the wrong type, is refused, and the
    // message names its key.
    #[test]
    fn an_unknown_parameter_value_is_refused() {
        let refused = [
            ("advection.profile", Value::Text("gaussian".into()), "\"gaussian\""),
            ("advection.profile", Value::Integer(1), "not a string"),
            ("mesh.boundary", Value::Text("outflow".into()), "\"outflow\""),
            ("advection.speed", Value::Float(f64::INFINITY), "finite"),
            ("advection.speed", Value::Integer(1), "not a float"),
        ];
        for (key, value, part) in refused {
            let message = refusal(&with(pulse_run(), key, value));
            assert!(message.contains(&format!("`{key}`")), "the message names {key}: {message}");
            assert!(message.contains(part), "the message says {part}: {message}");
        }
    }

    // Goal: a domain other than [0, 1) along the active axis is refused by the bound's key, and
    // so is a refined mesh.
    #[test]
    fn a_domain_other_than_the_unit_interval_is_refused() {
        for (lower, upper, key) in [
            (-1.0, 1.0, "`mesh.lower.x` is "),
            (0.5, 1.0, "`mesh.lower.x` is "),
            (0.0, 2.0, "`mesh.upper.x` is "),
            (0.0, 1.0 - f64::EPSILON, "`mesh.upper.x` is "),
            (0.0, f64::INFINITY, "`mesh.upper.x` is "),
        ] {
            let mut defined = pulse_run();
            defined.mesh.lower[0] = lower;
            defined.mesh.upper[0] = upper;
            let message = refusal(&defined);
            assert!(message.starts_with(key), "the message starts with {key}: {message}");
            assert!(message.contains("[0, 1)"), "the message names the domain: {message}");
        }
        let mut refined = pulse_run();
        refined.mesh.levels = 2;
        let message = refusal(&refined);
        assert!(message.contains("`mesh.levels` is 2"), "the message names the levels: {message}");
    }

    // Goal: a cell count that is not a power of two from 4 to 2²⁰ is refused, and so is a mesh
    // without exactly one active axis; each message names the limits. Both limits themselves are
    // accepted.
    #[test]
    fn a_cell_count_outside_the_limits_is_refused_naming_the_limit() {
        let on_mesh = |cells: [u32; 3]| {
            let mut defined = pulse_run();
            defined.mesh.cells = cells;
            defined
        };
        let counts = [0, 2, 3, 48, (1 << 20) + 1, 1 << 21, u32::MAX];
        let along_x = counts.map(|count| ([count, 1, 1], "`mesh.cells.x` is "));
        let not_one_axis = [[1, 1, 1], [32, 32, 1], [32, 0, 1]];
        let others = not_one_axis.map(|cells| (cells, "`mesh.cells` is "));
        for (cells, key) in along_x.into_iter().chain(others) {
            let message = refusal(&on_mesh(cells));
            assert!(message.starts_with(key), "the message starts with {key}: {message}");
            let limits = "a power of two from 4 to 1048576";
            assert!(message.contains(limits), "the message names the limits: {message}");
        }
        for count in [4, 1 << 20] {
            let producer =
                Advection::accepts(&on_mesh([count, 1, 1])).expect("a limit is accepted");
            assert_eq!(producer.cells.value(), count);
        }
    }

    // Goal: pulse bounds that `reference` would assert on are refused, each by the check of its
    // own limit: the message starts with the key or, for the width, names both keys. The bounds
    // at the limits are accepted, and their averages reach no assertion, also at shifts next to a
    // period's ends and to a cell's edge.
    #[test]
    fn pulse_bounds_outside_the_limits_are_refused_by_name() {
        let narrowest = 8.0 * f64::EPSILON;
        let start_refused = "`advection.pulse_start` is ";
        let end_refused = "`advection.pulse_end` is ";
        let width_refused = "the pulse from `advection.pulse_start`, ";
        for (start, end, refused) in [
            (-1.5, -0.75, start_refused),
            (-1.5, 0.0, start_refused),
            (1.0, 1.0, start_refused),
            (f64::NEG_INFINITY, 0.5, start_refused),
            (0.5, 0.5, end_refused),
            (0.5, 0.25, end_refused),
            (0.5, 1.5, end_refused),
            (0.5, f64::INFINITY, end_refused),
            (-0.5, 0.75, width_refused),
            (0.5, 0.5 + 0.5 * narrowest, width_refused),
        ] {
            let message = refusal(&with_pulse(pulse_run(), (start, end)));
            assert!(message.starts_with(refused), "[{start}, {end}) is refused by: {message}");
            let end_named = message.contains("`advection.pulse_end`");
            assert_eq!(end_named, refused != start_refused, "the end's key: {message}");
        }
        let times = [0.0, 1.0e-300, 0.5, 0.03125 - f64::EPSILON, 1.0 - f64::EPSILON, 1.0];
        for bounds in [(-1.0, 0.0), (0.0, 1.0), (-1.0, narrowest - 1.0), (0.5, 0.5 + narrowest)] {
            let defined = with_pulse(pulse_run(), bounds);
            for time in times.into_iter().chain(times.map(|time| -time)) {
                assert_eq!(averages_bits(&defined, time).len(), 32, "at {time}");
            }
        }
    }

    // Goal: the problem's name selects nothing alone: with that name, a definition that lacks any
    // parameter is refused, naming one it lacks. Nor do the parameters select it without the name
    // and the system.
    #[test]
    fn the_problems_name_alone_selects_nothing() {
        let mut named = pulse_run();
        named.problem.parameters = Box::new([]);
        assert!(refusal(&named).contains("needs the parameter `"), "a name alone is refused");
        for key in KEYS {
            let mut defined = pulse_run();
            let kept = defined.problem.parameters.into_iter().filter(|held| &*held.name != key);
            defined.problem.parameters = kept.collect();
            let message = refusal(&defined);
            assert!(message.contains(&format!("needs the parameter `{key}`")), "{message}");
        }
        let mut other_name = pulse_run();
        other_name.problem.name = "step".into();
        assert!(refusal(&other_name).contains("`problem.name` is \"step\""), "the name");
        let mut other_system = pulse_run();
        other_system.problem.system = "burgers".into();
        assert!(refusal(&other_system).contains("`problem.system` is \"burgers\""), "the system");
    }

    // Goal: within the first period, the averages of both profiles equal `reference`'s at the
    // shift a t bit for bit.
    #[test]
    fn advection_averages_equal_references_bitwise() {
        let smooth = with(pulse_run(), "advection.profile", Value::Text("smooth".into()));
        for time in [0.0, 0.1, 0.3, 0.96875] {
            assert_eq!(averages_bits(&pulse_run(), time), reference_bits(PULSE, time), "{time}");
            let expected = reference_bits(Shape::Smooth, time);
            assert_eq!(averages_bits(&smooth, time), expected, "the smooth profile at {time}");
        }
    }

    // Goal: a shift past one period, which `reference` would assert on, is reduced into [0, 1].
    // Method: 0.75 · 3.125 = 2.34375 is exact in binary, and so is its rest, 0.34375, which is 11
    // cells of 32. A negative shift too small to change 1 is reduced to exactly 1, a whole period.
    #[test]
    fn a_shift_past_one_period_is_reduced_before_the_call() {
        let run = with(pulse_run(), "advection.speed", Value::Float(0.75));
        assert_eq!(averages_bits(&run, 3.125), reference_bits(PULSE, 0.34375));
        let backwards = with(pulse_run(), "advection.speed", Value::Float(-1.0));
        let whole_period = averages_bits(&backwards, 1.0e-20);
        assert_eq!(whole_period, reference_bits(PULSE, 1.0), "a shift of exactly 1");
        assert_eq!(whole_period, reference_bits(PULSE, 0.0), "a whole period moves nothing");
    }

    // Goal: with a < 0 the profile moves towards smaller x, by `reference`'s averages at the
    // negative shift, bit for bit.
    // Method: the shift −85/256 is 10.625 cells of 32, not whole. It and 1 − 85/256 are exact in
    // binary, so reducing the shift changes no bit. The run past one period adds two to it.
    #[test]
    fn a_negative_speed_matches_references_averages() {
        let run = with(pulse_run(), "advection.speed", Value::Float(-1.0));
        let distance = 85.0 / 256.0;
        let expected = reference_bits(PULSE, -distance);
        assert_ne!(expected, reference_bits(PULSE, distance), "the sign matters");
        assert_eq!(averages_bits(&run, distance), expected);
        assert_eq!(averages_bits(&run, 2.0 + distance), expected, "two periods later");
    }

    /// The definition of a run of Sod's shock tube on 32 cells along x: its problem, parameters
    /// and mesh are as the solver's Euler example records them.
    fn sod_run() -> Description {
        let mut defined = description(&Written::new(Values::F64(&[0.0; 32])));
        defined.problem.name = EULER.into();
        defined.problem.system = EULER.into();
        let texts = [(KEY_BOUNDARY, "outflow"), (KEY_EULER_PROFILE, "shock tube")]
            .map(|(name, value)| (name, Value::Text(value.into())));
        let states = [(LEFT, 1.0, 1.0), (RIGHT, 0.125, 0.1)].into_iter().flat_map(
            |(keys, density, pressure)| {
                let velocity = keys.velocity.map(|key| (key, 0.0));
                velocity.into_iter().chain([(keys.density, density), (keys.pressure, pressure)])
            },
        );
        let wave = [("euler.wave_density", 0.5), ("euler.wave_v", 0.0), ("euler.wave_w", 0.0)];
        let floats = states
            .chain([(KEY_GAMMA, 1.4), (KEY_JUMP, 0.5)])
            .chain(wave)
            .map(|(name, value)| (name, Value::Float(value)));
        defined.problem.parameters = texts
            .into_iter()
            .chain(floats)
            .map(|(name, value)| Parameter { name: name.into(), value })
            .collect();
        assert_eq!(defined.problem.parameters.len(), SHOCK_TUBE_KEYS.len(), "each key once");
        defined
    }

    /// Float parameters by their keys.
    type Changes<'test> = &'test [(&'test str, f64)];

    /// `defined` with the float parameters `values`.
    fn with_floats(defined: Description, values: Changes<'_>) -> Description {
        values
            .iter()
            .fold(defined, |changed, &(name, value)| with(changed, name, Value::Float(value)))
    }

    /// The message with which the shock tube's producer refuses `defined`.
    fn euler_refusal(defined: &Description) -> String {
        let error = ShockTube::accepts(defined).expect_err("the definition is refused");
        let message = error.to_string();
        assert!(!message.contains('\n'), "a refusal is one line: {message}");
        message
    }

    /// The averages of `variable` on the 32 cells of `producer`'s run at `time`.
    fn euler_averages(producer: &ShockTube, variable: &str, time: f64) -> Box<[f64]> {
        let answer = producer.averages(variable, CellCount::new(32), time);
        let averages = answer.expect("the producer has the variable at the time");
        assert_eq!(averages.accuracy, Accuracy::Exact);
        averages.values
    }

    // Goal: the definition that the solver's example records is accepted, and its averages are the
    // solution's (exact-solution tier). Method: Sod's problem at t = 1/4, whose left state fills
    // cell 0 and right state cell 31; behind the shock, cell 26 has the density, the velocity and
    // the pressure of Toro's Table 4.3, to its digits: 0.26557, 0.92745 and 0.30313.
    #[test]
    fn sods_shock_tube_has_toros_star_state() {
        let producer = ShockTube::accepts(&sod_run()).expect("Sod's problem is covered");
        assert_eq!(producer.times(), Times::Any);
        let averages = |variable: &str| euler_averages(&producer, variable, 0.25);
        let density = averages("density");
        assert_eq!(density.len(), 32, "one average per cell");
        let [mass, momentum, energy] =
            ["density", "momentum_x", "energy"].map(|variable| averages(variable)[26]);
        assert_eq!([density[0], density[31]].map(f64::to_bits), [1.0, 0.125].map(f64::to_bits));
        let speed = momentum / mass;
        let pressure = 0.4 * (energy - 0.5 * momentum * speed);
        assert_eq!(format!("{mass:.5}"), "0.26557", "ρ behind the shock");
        assert_eq!(format!("{speed:.5}"), "0.92745", "u*");
        assert_eq!(format!("{pressure:.5}"), "0.30313", "p*");
    }

    // Goal: along each axis, the variables are those of the grid: u is the velocity along the
    // active axis, and v and w along the next two in cyclic order, as the solver's example has it.
    // Method: at t = 0, by hand, the momenta of the left state with ρ = 1 and u, v, w = 1/4, 2, 3
    // along x, y and z; and at a later time each variable's averages equal `reference`'s row bit
    // for bit.
    #[test]
    fn a_shock_tube_along_each_axis_has_the_grids_momenta() {
        let left = [("euler.left_u", 0.25), ("euler.left_v", 2.0), ("euler.left_w", 3.0)];
        let along_x = with_floats(sod_run(), &left);
        let riemann = ShockTube::accepts(&along_x).expect("it is covered").problem;
        assert_eq!(riemann.left.velocity.map(f64::to_bits), [0.25, 2.0, 3.0].map(f64::to_bits));
        let rows = exact::exact_cell_averages(riemann, CellCount::new(32), 0.125);
        let bits =
            |values: &[f64]| -> Vec<u64> { values.iter().map(|one| one.to_bits()).collect() };
        let momenta = ["momentum_x", "momentum_y", "momentum_z"];
        for (cells, by_hand, order) in [
            ([32, 1, 1], [0.25_f64, 2.0, 3.0], [1, 2, 3]),
            ([1, 32, 1], [3.0, 0.25, 2.0], [3, 1, 2]),
            ([1, 1, 32], [2.0, 3.0, 0.25], [2, 3, 1]),
        ] {
            let mut turned = along_x.clone();
            turned.mesh.cells = cells;
            let producer = ShockTube::accepts(&turned).expect("each axis is covered");
            let start = momenta.map(|name| euler_averages(&producer, name, 0.0)[0]);
            assert_eq!(
                start.map(f64::to_bits),
                by_hand.map(f64::to_bits),
                "the momenta on {cells:?}"
            );
            let named = momenta.into_iter().zip(order).chain([("density", 0), ("energy", 4)]);
            for (name, row) in named {
                let found = euler_averages(&producer, name, 0.125);
                assert_eq!(bits(&found), bits(&rows[row]), "{name} on {cells:?}");
            }
        }
    }

    // Goal: what the exact solution is not of is refused by its key: another gas, however near,
    // another profile, periodic boundaries, a jump on the domain's ends, and a value of the wrong
    // type or not a number. The jump next to each end is accepted.
    #[test]
    fn a_shock_tube_that_the_solution_is_not_of_is_refused() {
        for (key, value, part) in [
            (KEY_GAMMA, Value::Float(1.4_f64.next_up()), "of a gas with 1.4"),
            (KEY_GAMMA, Value::Float(1.4_f64.next_down()), "of a gas with 1.4"),
            (KEY_GAMMA, Value::Float(5.0 / 3.0), "of a gas with 1.4"),
            (KEY_GAMMA, Value::Integer(1), "not a float"),
            (KEY_EULER_PROFILE, Value::Text("wave".into()), "\"shock tube\" only"),
            (KEY_EULER_PROFILE, Value::Text("shu-osher".into()), "\"shock tube\" only"),
            (KEY_BOUNDARY, Value::Text("periodic".into()), "\"outflow\" only"),
            (KEY_JUMP, Value::Float(0.0), "inside the domain"),
            (KEY_JUMP, Value::Float(1.0), "inside the domain"),
            (KEY_JUMP, Value::Float(f64::NAN), "inside the domain"),
        ] {
            let message = euler_refusal(&with(sod_run(), key, value));
            assert!(message.starts_with(&format!("`{key}` is ")), "it names {key}: {message}");
            assert!(message.contains(part), "the message says {part}: {message}");
        }
        for jump in [f64::MIN_POSITIVE, 1.0_f64.next_down()] {
            let inside = ShockTube::accepts(&with_floats(sod_run(), &[(KEY_JUMP, jump)]));
            assert!(inside.is_ok(), "a jump at {jump:e} is inside: {inside:?}");
        }
    }

    // Goal: the problem's name and system select the producer only with every parameter that it
    // needs, and it covers no other.
    #[test]
    fn a_shock_tube_needs_its_parameters_and_takes_no_other() {
        let needed = SHOCK_TUBE_KEYS.iter().filter(|key| !key.starts_with("euler.wave_"));
        for key in needed {
            let mut defined = sod_run();
            let kept = defined.problem.parameters.into_iter().filter(|held| &*held.name != *key);
            defined.problem.parameters = kept.collect();
            let message = euler_refusal(&defined);
            assert!(message.contains(&format!("needs the parameter `{key}`")), "{message}");
        }
        let mut more = sod_run();
        more.problem.parameters[0].name = "euler.source".into();
        assert!(euler_refusal(&more).contains("the parameter `euler.source`"), "another key");
        let mut other_name = sod_run();
        other_name.problem.name = "blast".into();
        assert!(euler_refusal(&other_name).contains("`problem.name` is \"blast\""), "the name");
    }

    // Goal: a cell count that is not a power of two from 2 to 2²⁰ is refused, naming the limits,
    // and both limits are accepted; so is a domain other than [0, 1) refused.
    #[test]
    fn a_shock_tube_on_a_mesh_outside_the_limits_is_refused() {
        let on_cells = |count: u32| {
            let mut defined = sod_run();
            defined.mesh.cells = [count, 1, 1];
            defined
        };
        for count in [1, 3, 48, 100, (1 << 20) + 1, 1 << 21] {
            let message = euler_refusal(&on_cells(count));
            assert!(message.contains("a power of two from 2 to 1048576"), "{count}: {message}");
        }
        for count in [2, 1 << 20] {
            let producer = ShockTube::accepts(&on_cells(count)).expect("a limit is accepted");
            assert_eq!(producer.cells.value(), count);
        }
        let mut wide = sod_run();
        wide.mesh.upper[0] = 2.0;
        assert!(euler_refusal(&wide).starts_with("`mesh.upper.x` is 2e0"), "the domain");
    }

    // Goal: the averages are refused from the time on at which a wave has passed a boundary, on
    // either side, and before t = 0; the message gives the last time. Method: Sod's shock, whose
    // published speed is 1.7522, reaches x = 1 at t = 0.28536; in the mirrored problem it reaches
    // x = 0 then. A request at that time is answered, and one step of `f64` later it is refused.
    #[test]
    fn a_time_after_a_wave_has_reached_a_boundary_is_refused() {
        let mirrored = with_floats(
            sod_run(),
            &[
                (LEFT.density, 0.125),
                (LEFT.pressure, 0.1),
                (RIGHT.density, 1.0),
                (RIGHT.pressure, 1.0),
            ],
        );
        let cells = CellCount::new(32);
        for defined in [sod_run(), mirrored] {
            let producer = ShockTube::accepts(&defined).expect("it is covered");
            let arrival = producer.arrival;
            assert_eq!(format!("{arrival:.4}"), "0.2854", "0.5 / 1.7522");
            assert!(producer.averages("density", cells, arrival).is_ok(), "the last time");
            for time in [arrival.next_up(), 0.5, f64::INFINITY, f64::NAN, -1.0e-300] {
                let refused = producer.averages("density", cells, time);
                let message = refused.expect_err("the time is refused").to_string();
                let part = format!("a wave reaches a boundary at t = {arrival:?}");
                assert!(message.contains(&part), "{time}: {message}");
            }
        }
    }

    // Goal: the jump lies where `euler.jump` puts it, in the solution and in the time of the first
    // arrival, and a wave that moves away from a boundary never reaches it. Method: Sod's problem,
    // whose shock moves at 1.7522 and the head of whose rarefaction at -1.1832 (-√1.4), with the
    // jump at 3/4, where the shock arrives first, at 0.25 / 1.7522, and at 1/4, where the head
    // does, at 0.25 / 1.1832; at t = 0 the cells next to the jump hold the two states. Then a
    // uniform flow of ρ = 1.4, p = 1 and u = ±2, whose sound speed is 1 and whose outer waves
    // move at 1 and 3, both the way of the flow: none reaches the boundary that the flow comes
    // from, 0.2 from the jump, and the faster one is the first at the other, at 0.8 / 3.
    #[test]
    fn a_jump_off_the_middle_moves_the_solution_and_the_arrival() {
        for (jump, first_right, expected) in [(0.75, 24, "0.1427"), (0.25, 8, "0.2113")] {
            let defined = with_floats(sod_run(), &[(KEY_JUMP, jump)]);
            let producer = ShockTube::accepts(&defined).expect("it is covered");
            assert_eq!(format!("{:.4}", producer.arrival), expected, "from {jump}");
            let density = euler_averages(&producer, "density", 0.0);
            let left = density.iter().take_while(|&&average| average > 0.5).count();
            assert_eq!(left, first_right, "the cells left of {jump} hold the left state");
        }
        for (speed, jump) in [(2.0, 0.2), (-2.0, 0.8)] {
            let states = [LEFT, RIGHT]
                .map(|keys| [(keys.density, 1.4), (keys.pressure, 1.0), (keys.velocity[0], speed)]);
            let mut defined = with_floats(sod_run(), &[(KEY_JUMP, jump)]);
            for state in &states {
                defined = with_floats(defined, state);
            }
            let producer = ShockTube::accepts(&defined).expect("it is covered");
            assert_eq!(format!("{:.4}", producer.arrival), "0.2667", "u = {speed}");
        }
    }

    // Goal: `averages` refuses a variable that the producer lacks, a cell count that is not the
    // run's, and a time above 0 that is below the shortest one, at that limit:
    // in Sod's problem the smaller sound speed is √(1.4 · 0.1 / 0.125) = 1.0583.
    #[test]
    fn a_shock_tubes_averages_refuse_what_they_lack() {
        let producer = ShockTube::accepts(&sod_run()).expect("Sod's problem is covered");
        assert_eq!(format!("{:.4}", producer.sound), "1.0583", "the smaller sound speed");
        let cells = CellCount::new(32);
        // The first time whose way at that speed is 2⁻⁴⁰ or more, near the quotient's rounding.
        let mut shortest = (SOUND_SHORTEST / producer.sound).next_down().next_down();
        for _ in 0..4 {
            if shortest * producer.sound < SOUND_SHORTEST {
                shortest = shortest.next_up();
            }
        }
        for time in [0.0, shortest] {
            assert!(producer.averages("density", cells, time).is_ok(), "{time:e} is answered");
        }
        for (answer, part) in [
            (producer.averages("pressure", cells, 0.0), "no variable `pressure`"),
            (producer.averages("density", CellCount::new(64), 0.0), "own 32 cells, not on 64"),
            (producer.averages("density", cells, shortest.next_down()), "too short"),
            (producer.averages("density", cells, f64::MIN_POSITIVE), "too short"),
        ] {
            let message = answer.expect_err("the request is refused").to_string();
            assert!(message.contains(part), "the message says {part}: {message}");
        }
        // From a jump this near to a boundary, a wave arrives before the shortest time.
        let near = with_floats(sod_run(), &[(KEY_JUMP, 1.0e-20)]);
        let beside = ShockTube::accepts(&near).expect("the jump is inside the domain");
        let refused = beside.averages("density", cells, beside.arrival);
        let message = refused.expect_err("the time is too short").to_string();
        assert!(message.ends_with("so ask for t = 0"), "no other time is offered: {message}");
    }

    /// Sod's run with two equal states of ρ = 1.4 and p = 1, whose sound speed is 1.
    fn even_run() -> Description {
        let gas = [LEFT, RIGHT].map(|keys| [(keys.density, 1.4), (keys.pressure, 1.0)]);
        with_floats(sod_run(), gas.as_flattened())
    }

    // Goal: a density or a pressure outside the producer's range, and two that differ by too large
    // a factor, are refused by their keys one step of `f64` outside the limit, and accepted at it.
    #[test]
    fn densities_and_pressures_outside_the_limits_are_refused_by_name() {
        let (largest, least) = (STATE_LARGEST, 1.0 / STATE_LARGEST);
        let both = |keys: [&'static str; 2], values: [f64; 2]| {
            let [left, right] = keys;
            with_floats(even_run(), &[(left, values[0]), (right, values[1])])
        };
        for keys in [[LEFT.density, RIGHT.density], [LEFT.pressure, RIGHT.pressure]] {
            let [left, right] = keys;
            let one = format!("`{left}` is ");
            let two = format!("`{left}`, 1.31072");
            for (inside, outside, refused) in [
                ([largest; 2], [largest.next_up(); 2], &one),
                ([least; 2], [least.next_down(); 2], &one),
                ([RATIO_LARGEST, 1.0], [RATIO_LARGEST.next_up(), 1.0], &two),
            ] {
                let accepted = ShockTube::accepts(&both(keys, inside));
                assert!(accepted.is_ok(), "{left} at {inside:?} is at the limit: {accepted:?}");
                let message = euler_refusal(&both(keys, outside));
                assert!(message.starts_with(refused.as_str()), "{left} at {outside:?}: {message}");
                let named = message.contains(&format!("`{right}`"));
                assert_eq!(named, refused == &two, "the other key: {message}");
            }
        }
    }

    // Goal: a velocity far above the sound speed, and states that part so fast that they leave
    // nearly a vacuum, are refused by their keys just outside the limit, and accepted at it; and so
    // is a value refused that is no density, pressure or velocity. Method: in the even run the
    // sound speed is 1, so the limits are 1024 for a velocity and 35/8 · 2 = 8.75 for the parting.
    #[test]
    fn velocities_outside_the_limits_are_refused_by_name() {
        let even = even_run();
        let parting = |speed: f64| [(LEFT.velocity[0], -4.375), (RIGHT.velocity[0], speed)];
        let cases: [(Changes<'_>, Changes<'_>, &str); 3] = [
            (
                &[(LEFT.velocity[0], 1024.0)],
                &[(LEFT.velocity[0], 1024.0_f64.next_up())],
                "`euler.left_u` is ",
            ),
            (
                &[(RIGHT.velocity[2], -1024.0)],
                &[(RIGHT.velocity[2], (-1024.0_f64).next_down())],
                "`euler.right_w` is ",
            ),
            (&parting(4.375), &parting(4.375 + 1.0e-14), "`euler.right_u` is above `euler.left_u`"),
        ];
        for (inside, outside, refused) in cases {
            let accepted = ShockTube::accepts(&with_floats(even.clone(), inside));
            assert!(accepted.is_ok(), "{inside:?} is at the limit: {accepted:?}");
            let message = euler_refusal(&with_floats(even.clone(), outside));
            assert!(message.starts_with(refused), "{outside:?} is refused by: {message}");
        }
        for (key, value) in [
            (LEFT.density, 0.0),
            (LEFT.density, -1.0),
            (RIGHT.density, f64::NAN),
            (RIGHT.pressure, f64::INFINITY),
            (RIGHT.velocity[1], f64::NAN),
        ] {
            let message = euler_refusal(&with_floats(even.clone(), &[(key, value)]));
            assert!(message.starts_with(&format!("`{key}` is ")), "{value}: {message}");
        }
    }

    // Goal: no states, jump and time that the producer accepts reach an assertion in `reference`.
    // Method: the corners of the limits, and points between them: the ratios of the densities and
    // of the pressures; the scale of each, whose opposite ends give the fastest and the slowest
    // sound; the velocities, the transverse ones at their limit and the normal ones up to the
    // fastest parting and collision; the jump next to either end; and the times 0, the shortest,
    // the middle and the last.
    #[test]
    fn no_accepted_shock_tube_reaches_an_assertion() {
        let ratios = [1.0 / RATIO_LARGEST, 1.0, RATIO_LARGEST];
        // The larger value is the scale, and the smaller one is not below the least at any scale.
        let scales = [STATE_LARGEST, 1.0, RATIO_LARGEST / STATE_LARGEST];
        let pairs: Vec<(f64, f64)> = ratios
            .into_iter()
            .flat_map(|ratio| {
                scales.map(|scale| {
                    (scale * math::min(1.0, ratio), scale * math::min(1.0, 1.0 / ratio))
                })
            })
            .chain([(1.0 / STATE_LARGEST, 1.0 / STATE_LARGEST)])
            .collect();
        let mut answered = 0_u32;
        for densities in &pairs {
            for pressures in &pairs {
                let values = [
                    (LEFT.density, densities.0),
                    (RIGHT.density, densities.1),
                    (LEFT.pressure, pressures.0),
                    (RIGHT.pressure, pressures.1),
                ];
                answered += answers_at_the_speeds_limits(&with_floats(sod_run(), &values));
            }
        }
        // 100 pairs of gases, 9 pairs of velocities and 3 jumps, each at t = 0 at least.
        assert!(answered >= 100 * 9 * 3, "only {answered} requests were answered");
    }

    // Goal: a rarefaction that reaches into a cell by no more than rounding is refused, where
    // `reference` would assert, and the times round it are answered. Method: the even run with
    // u = -5 and -3, whose right rarefaction has its head at the speed -3 + 1 = -2, on 8 cells: at
    // t = 1/16 the head lies on the edge 3/8, and a few steps of `f64` before, just inside cell 3.
    #[test]
    fn a_sliver_of_a_rarefaction_in_a_cell_is_refused() {
        let speeds = [(LEFT.velocity[0], -5.0), (RIGHT.velocity[0], -3.0)];
        let mut defined = with_floats(even_run(), &speeds);
        defined.mesh.cells = [8, 1, 1];
        let producer = ShockTube::accepts(&defined).expect("it is covered");
        let cells = CellCount::new(8);
        let step = 0.0625 - 0.0625_f64.next_down();
        let mut refused = 0;
        for time in (-512..512).map(|steps| 0.0625 + f64::from(steps) * step) {
            if let Err(error) = producer.averages("density", cells, time) {
                let message = error.to_string();
                assert!(message.contains("the part of cell 3 that a rarefaction"), "{message}");
                assert!(time < 0.0625, "the head has passed the edge at {time:?}");
                refused += 1;
            }
        }
        assert!(refused > 0, "a time before 1/16 leaves a sliver");
        assert!(refused < 64, "only the nearest times are refused, not {refused}");
    }

    // Goal: where a right rarefaction starts less than the rounding of a mirrored place before a
    // cell's edge, the time is refused, and the message names that cell and the width. Method: the
    // even run with u = -5 and -3: the contact moves at -4, so the gas behind the right wave has
    // the sound speed 1 - 1/5 and the wave's tail moves at -4 + 4/5 = -3.2. On 8 cells it is at the
    // edge 1/4 at t = 5/64, and its head then at 1/2 - 2 · 5/64, inside cell 2. Just below 1/4 the
    // tail is a multiple of 2⁻⁵⁴, as 1/2 minus a double above 1/4 is. Mirrored about 1/2 it lies
    // above 3/4, where doubles are 2⁻⁵³ apart, so that only a width of 2⁻⁵⁴ is lost.
    #[test]
    fn a_sliver_at_the_tail_of_a_rarefaction_is_refused() {
        let speeds = [(LEFT.velocity[0], -5.0), (RIGHT.velocity[0], -3.0)];
        let mut defined = with_floats(even_run(), &speeds);
        defined.mesh.cells = [8, 1, 1];
        let producer = ShockTube::accepts(&defined).expect("it is covered");
        let edge = 0.078_125_f64;
        let step = edge.next_up() - edge;
        let refusals: Vec<String> = (-512..512)
            .map(|steps| producer.refuse_sliver(edge + f64::from(steps) * step))
            .filter_map(|checked| checked.err().map(|error| error.to_string()))
            .collect();
        assert!(!refusals.is_empty(), "a time near 5/64 leaves a sliver");
        let width = f64::EPSILON / 4.0;
        let part = format!("the part of cell 1 that a rarefaction fills, {width:e} wide");
        for message in refusals {
            assert!(message.contains(&part), "the message says {part}: {message}");
        }
    }

    // Goal: with the jump at 1/2, a part of a rarefaction right of it keeps its width when it is
    // mirrored, however narrow it is, so none of these times is refused. With another jump such a
    // part can be lost to rounding too. Method: the even run with u = -1 and 1, whose right head
    // moves at 1 + 1 = 2 and is at the edge 3/4 of 8 cells at t = 1/8. At the times from there
    // on, the part of cell 6 grows from nothing through a width of one double, and its mirrored
    // place, just below 1/4, is exact.
    #[test]
    fn a_sliver_right_of_the_jump_is_answered() {
        let speeds = [(LEFT.velocity[0], -1.0), (RIGHT.velocity[0], 1.0)];
        let mut defined = with_floats(even_run(), &speeds);
        defined.mesh.cells = [8, 1, 1];
        let producer = ShockTube::accepts(&defined).expect("it is covered");
        let step = 0.125_f64.next_up() - 0.125;
        for time in (0..64).map(|steps| 0.125 + f64::from(steps) * step) {
            let answer = producer.averages("density", CellCount::new(8), time);
            assert!(answer.is_ok(), "t = {time:?} is answered: {answer:?}");
        }
    }

    // Goal: a wave that stands never reaches a boundary. Method: the even run with u = -2 and -1:
    // the head of the right rarefaction moves at -1 + 1 = 0, and that of the left one at
    // -2 - 1 = -3, so the first arrival is at x = 0 at t = 0.5 / 3.
    #[test]
    fn a_standing_wave_never_arrives() {
        let speeds = [(LEFT.velocity[0], -2.0), (RIGHT.velocity[0], -1.0)];
        let producer = ShockTube::accepts(&with_floats(even_run(), &speeds)).expect("covered");
        let [_, head] = producer.right_wave;
        assert_eq!(head.abs().to_bits(), 0.0_f64.to_bits(), "the head stands");
        assert_eq!(format!("{:.4}", producer.arrival), "0.1667", "0.5 / 3");
    }

    // Goal: the refusal of a time that is too short offers the shortest one, if there are times
    // from it until the first arrival. Method: in Sod's problem it is 2⁻⁴⁰ over the sound speed
    // √1.12 = 1.0583, which is 8.5939e-13. In the even run with u = 0 and 1/2 the sound speed is 1,
    // so the shortest time is 2⁻⁴⁰, and with the jump at 2⁻⁴⁰ the left head, whose speed is -1,
    // arrives at that very time, so no range of times is left to offer.
    #[test]
    fn a_too_short_time_is_refused_with_the_shortest() {
        let refused = |defined: &Description| {
            let producer = ShockTube::accepts(defined).expect("it is covered");
            let answer = producer.averages("density", CellCount::new(32), 0.5 * SOUND_SHORTEST);
            answer.expect_err("the time is too short").to_string()
        };
        let offered = refused(&sod_run());
        assert!(offered.contains("so ask for t = 0, or for 8.5939"), "{offered}");
        assert!(offered.ends_with("e-13 on"), "{offered}");
        let changes = [(RIGHT.velocity[0], 0.5), (KEY_JUMP, SOUND_SHORTEST)];
        let message = refused(&with_floats(even_run(), &changes));
        assert!(message.ends_with("so ask for t = 0"), "no range is offered: {message}");
    }

    // Goal: of several things that are wrong, the first is named: the name before the system, the
    // densities before the pressures, and the left state before the right. The right value may be
    // the larger one.
    #[test]
    fn the_first_of_several_errors_is_named() {
        let mut other = pulse_run();
        other.problem.name = "step".into();
        other.problem.system = "burgers".into();
        assert!(refusal(&other).starts_with("`problem.name` is \"step\""), "the name is first");
        let beyond = RATIO_LARGEST.next_up();
        let ratios = [(RIGHT.density, beyond), (RIGHT.pressure, beyond)];
        let equal = [LEFT, RIGHT].map(|keys| [(keys.density, 1.0), (keys.pressure, 1.0)]);
        let gas = with_floats(sod_run(), equal.as_flattened());
        let densities = euler_refusal(&with_floats(gas.clone(), &ratios));
        assert!(densities.starts_with("`euler.left_density`, 1e0, and"), "{densities}");
        let pressures = euler_refusal(&with_floats(gas, &ratios[1..]));
        assert!(pressures.starts_with("`euler.left_pressure`, 1e0, and"), "{pressures}");
        let fast = [(LEFT.velocity[0], 2048.0), (RIGHT.velocity[0], 2048.0)];
        let velocities = euler_refusal(&with_floats(even_run(), &fast));
        assert!(velocities.starts_with("`euler.left_u` is "), "{velocities}");
    }

    // Goal: the fewest cells are a limit of their own, beside the power of two. Method: a fewest
    // that is one more than a power of two refuses that power, and accepts the next.
    #[test]
    fn the_fewest_cells_are_a_limit_of_their_own() {
        let mut mesh = pulse_run().mesh;
        mesh.cells = [4, 1, 1];
        let message = active_cells(&mesh, "test", 5).expect_err("4 is below 5").to_string();
        assert!(message.contains("`mesh.cells.x` is 4"), "{message}");
        mesh.cells = [8, 1, 1];
        let (axis, cells) = active_cells(&mesh, "test", 5).expect("8 is at least 5");
        assert_eq!((axis, cells.value()), (Axis::AlongX, 8), "the axis and its cells");
    }

    /// Asks for the averages of `states` with velocities up to their limits, for a jump in the
    /// middle and next to either end, at each time of the test above. Returns how many were
    /// answered.
    fn answers_at_the_speeds_limits(states: &Description) -> u32 {
        let still = ShockTube::accepts(states).expect("the states are within the limits");
        let sounds = [still.problem.left, still.problem.right]
            .map(|state| math::sqrt(GAMMA * state.pressure / state.density));
        let fastest = SPEED_LARGEST * still.sound;
        // Half of the fastest parting on each side, a little less for the rounding of the sum.
        let widest = 0.5 * PARTING_FASTEST * (sounds[0] + sounds[1]) * (1.0 - 1.0e-15);
        let parting = math::min(widest, fastest);
        let near = 2.0 * parting - fastest;
        let mut answered = 0;
        for (left, right) in [
            (0.0, 0.0),
            (-parting, parting),
            (-fastest, near - 1.0e-9 * fastest),
            (fastest, -fastest),
            (fastest, fastest),
            (-fastest, -fastest),
            (still.sound, still.sound),
            (fastest, 0.0),
            (0.0, -fastest),
        ] {
            for jump in [f64::MIN_POSITIVE, 0.3, 1.0_f64.next_down()] {
                let values = [
                    (LEFT.velocity[0], left),
                    (LEFT.velocity[1], fastest),
                    (LEFT.velocity[2], -fastest),
                    (RIGHT.velocity[0], right),
                    (RIGHT.velocity[1], -fastest),
                    (RIGHT.velocity[2], fastest),
                    (KEY_JUMP, jump),
                ];
                let mut defined = with_floats(states.clone(), &values);
                defined.mesh.cells = [8, 1, 1];
                let producer = ShockTube::accepts(&defined).expect("the speeds are within limits");
                answered += answers_between_the_times_limits(&producer);
            }
        }
        answered
    }

    /// Asks `producer`, of a run on 8 cells, for its averages at t = 0, near the shortest time, and
    /// at the middle and the last, and checks that a time between its limits has an answer and any
    /// other is refused. Returns how many were answered.
    fn answers_between_the_times_limits(producer: &ShockTube) -> u32 {
        let shortest = SOUND_SHORTEST / producer.sound * (1.0 + 1.0e-15);
        let last = producer.arrival;
        let mut answered = 0;
        for time in [0.0, shortest, 3.0 * shortest, 0.5 * last, last] {
            let inside = time <= last && (time == 0.0 || time >= shortest);
            let answer = producer.averages("energy", CellCount::new(8), time);
            assert_eq!(answer.is_ok(), inside, "{producer:?} at {time:e}: {answer:?}");
            answered += u32::from(answer.is_ok());
        }
        answered
    }
}
