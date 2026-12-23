//! Producers of exact and reference solutions: `accepts`, `times` and `averages`, built on
//! `reference`'s exact solutions (ADR-20261217-0004, point 3).
//!
//! A [`Producer`] is made from what a run's index says, by [`Producer::accepts`], which refuses
//! every definition that it does not cover and names the key or the limit. It then gives cell
//! averages on the run's own cells, at the times that it says it has.
//!
//! [`Advection`] is the only one so far. An index comes from outside the program, so `accepts`
//! and `averages` check each limit that `reference::advection::exact_cell_averages` asserts, and
//! refuse as an error what would reach an assertion there.

use anyhow::{Context as _, bail};
use base::index::CellCount;
use ndf::index::{Axis, Coordinates, Description, Mesh, ProblemSection};
use ndf::toml::{Value, echo};
use reference::advection::{Profile, Shape, exact_cell_averages};

/// The problem that [`Advection`] covers, and its equation system: the solver's advection
/// example gives both this name.
const ADVECTION: &str = "advection";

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

/// The fewest cells that `exact_cell_averages` takes.
const CELLS_FEWEST: u32 = 4;

/// The most cells that `exact_cell_averages` takes, 2²⁰.
const CELLS_MOST: u32 = 1 << 20;

/// The narrowest pulse that `exact_cell_averages` takes, 8ε.
const PULSE_NARROWEST: f64 = 8.0 * f64::EPSILON;

/// The axes, in the order of the mesh's arrays.
const AXES: [Axis; 3] = [Axis::AlongX, Axis::AlongY, Axis::AlongZ];

/// The times at which a producer has its solution.
#[derive(Clone, Debug, PartialEq)]
pub enum Times {
    /// Any time.
    Any,
    /// These times only.
    Listed(Box<[f64]>),
}

/// How near a producer's averages are to the solution's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Accuracy {
    /// They come from a closed formula for the averages: only rounding separates them. It may grow
    /// with the time, as that of the shift of [`Advection`] does.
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
        let problem = &definition.problem;
        for (key, held) in [("problem.name", &problem.name), ("problem.system", &problem.system)] {
            if **held != *ADVECTION {
                bail!(
                    "`{key}` is \"{}\", and the advection producer covers \"{ADVECTION}\" only",
                    echo(held)
                );
            }
        }
        let unknown = problem.parameters.iter().find(|held| !KEYS.contains(&&*held.name));
        if let Some(parameter) = unknown {
            bail!(
                "the advection producer does not cover the parameter `{}`: it covers `{}`",
                echo(&parameter.name),
                KEYS.join("`, `")
            );
        }
        let boundary = text(problem, KEY_BOUNDARY)?;
        if boundary != "periodic" {
            bail!(
                "`{KEY_BOUNDARY}` is \"{}\", and the advection producer covers \"periodic\" only",
                echo(boundary)
            );
        }
        let speed = float(problem, KEY_SPEED)?;
        if !speed.is_finite() {
            bail!("`{KEY_SPEED}` is {speed:e}, and the advection producer needs a finite speed");
        }
        let shape = shape(problem)?;
        let cells = active_cells(&definition.mesh)?;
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
        let shift = distance.rem_euclid(1.0);
        assert!((0.0..=1.0).contains(&shift), "a reduced shift is in [0, 1], got {shift}");
        let profile = Profile { shape: self.shape, rotation: 0 };
        let values = exact_cell_averages(profile, cells, shift);
        assert_eq!(values.len(), cells.to_usize(), "one average per cell");
        Ok(Averages { values, accuracy: Accuracy::Exact })
    }
}

/// The value of the parameter `key` of `problem`.
fn parameter<'problem>(
    problem: &'problem ProblemSection,
    key: &'static str,
) -> anyhow::Result<&'problem Value> {
    assert!(KEYS.contains(&key), "`{key}` is a parameter that the producer covers");
    let found = problem.parameters.iter().find(|held| &*held.name == key);
    let held = found.with_context(|| {
        format!("the advection producer needs the parameter `{key}`, and the index has none")
    })?;
    Ok(&held.value)
}

/// The float that the parameter `key` of `problem` holds.
fn float(problem: &ProblemSection, key: &'static str) -> anyhow::Result<f64> {
    match parameter(problem, key)? {
        Value::Float(value) => Ok(*value),
        Value::Text(_) | Value::Integer(_) | Value::Boolean(_) => {
            bail!("`{key}` is not a float, and the advection producer needs one")
        }
    }
}

/// The string that the parameter `key` of `problem` holds.
fn text<'problem>(
    problem: &'problem ProblemSection,
    key: &'static str,
) -> anyhow::Result<&'problem str> {
    match parameter(problem, key)? {
        Value::Text(value) => Ok(value),
        Value::Float(_) | Value::Integer(_) | Value::Boolean(_) => {
            bail!("`{key}` is not a string, and the advection producer needs one")
        }
    }
}

/// The initial profile that `problem` defines. The smooth profile needs the pulse's keys too, as in
/// the solver's example. Unlike the example, this then leaves their values unchecked.
fn shape(problem: &ProblemSection) -> anyhow::Result<Shape> {
    let start = float(problem, KEY_PULSE_START)?;
    let end = float(problem, KEY_PULSE_END)?;
    match text(problem, KEY_PROFILE)? {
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
    if !(-1.0..=1.0).contains(&end) || end <= start {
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

/// The cells along the one active axis of `mesh`, the one with more than one cell, after checking
/// that the domain along it is [0, 1). The solution is constant along the other axes, so their
/// bounds do not matter.
fn active_cells(mesh: &Mesh) -> anyhow::Result<CellCount> {
    // The exact averages are on a Cartesian mesh: another system would not compile here.
    let Coordinates::Cartesian = mesh.coordinates;
    if mesh.levels != 1 {
        bail!("`mesh.levels` is {}, and the advection producer covers 1 only", mesh.levels);
    }
    let bounds = mesh.lower.into_iter().zip(mesh.upper);
    let mut active =
        AXES.into_iter().zip(mesh.cells).zip(bounds).filter(|((_, cells), _)| *cells != 1);
    let (Some(((axis, cells), (lower, upper))), None) = (active.next(), active.next()) else {
        bail!(
            "`mesh.cells` is {:?} along x, y and z, and the advection producer needs more than \
             one cell along exactly one axis: a power of two from {CELLS_FEWEST} to {CELLS_MOST}",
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
    if !(CELLS_FEWEST..=CELLS_MOST).contains(&cells) || !cells.is_power_of_two() {
        bail!(
            "`mesh.cells.{name}` is {cells}, and the exact averages need a power of two from \
             {CELLS_FEWEST} to {CELLS_MOST}"
        );
    }
    assert!(cells > 1, "an active axis has more than one cell");
    Ok(CellCount::new(cells))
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
}
