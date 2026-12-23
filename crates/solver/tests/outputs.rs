//! The reductions of a run, driven in process through `solver::cli::execute`: the output kind
//! `cast`, and a kind that a problem of this file adds with `Problem::own_outputs`
//! (ADR-20261222-2149).
//!
//! The problem is linear advection whose initial averages are values that the test gives, one per
//! cell, so that a test chooses the bits that a cast meets. The outputs are read back with
//! `ndf::read`.

use core::ops::Deref;
use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use base::index::CellIndex;
use base::rows::{RowPosition, VariableIndex};
use kernels::advection::AdvectionParameters;
use mesh::block::BlockMut;
use ndf::blocks::BlockNumber;
use ndf::index::{Parameter, ValueType, Variable, VariableNumber};
use ndf::read::{Output as Opened, Stored};
use ndf::toml::Value;
use solver::cli::{FileSystem, KEY_OUTPUTS, Outlets, Status, execute, key_outputs};
use solver::config::{Config, Declaration, Key, Kind, OutputKey, OutputValue};
use solver::output::{FieldOutput, Fields, Request, Slot, ValuesMut};
use solver::problem::{AdvectionDonorCellLlf, OwnOutputs, Problem};
use solver::time_loop::{
    InitError, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT,
    KEY_END, KEY_RUN_DIRECTORY,
};

/// The advection speed along x.
const KEY_SPEED: Key = Key {
    name: "advection.speed",
    kind: Kind::Speed,
    meaning: "the advection speed",
    defines_problem: true,
};

/// The keys of [`Cells`], with nami's own output kinds.
const SCHEMA: [Key; 10] = schema(KEY_OUTPUTS);

/// The keys of [`WithExcess`], which adds the output kind `excess`.
const SCHEMA_WITH_EXCESS: [Key; 10] = schema(key_outputs(&[EXCESS]));

/// The keys of the solver and the speed, with `outputs` as the outputs' key.
const fn schema(outputs: Key) -> [Key; 10] {
    assert!(matches!(outputs.kind, Kind::Output(_)), "the key is the outputs'");
    [
        KEY_CELLS_X,
        KEY_CELLS_Y,
        KEY_CELLS_Z,
        KEY_BOUNDARY,
        KEY_COURANT,
        KEY_END,
        KEY_BUDGET,
        KEY_RUN_DIRECTORY,
        outputs,
        KEY_SPEED,
    ]
}

/// The cells along x of the test configurations.
const CELLS: u32 = 8;

/// The initial averages of a block, one per cell along x.
type Averages = [f64; 8];

/// Linear advection along x, from the averages that it holds.
#[derive(Clone, Copy, Debug)]
struct Cells(Averages);

/// [`Cells`], with the output kind `excess` beside nami's.
#[derive(Clone, Copy, Debug)]
struct WithExcess(Cells);

/// Reads the speed of a problem of this file from `config`.
fn speed_read(config: &Config) -> AdvectionParameters {
    let speed = config.float(KEY_SPEED.name);
    assert!(speed > 0.0, "the test configurations advect along +x: {speed}");
    AdvectionParameters { velocity: [speed, 0.0, 0.0] }
}

impl Problem for Cells {
    type Combination = AdvectionDonorCellLlf;
    type Settings = ();

    const NAME: &'static str = "cells";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        Ok((speed_read(config), ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &AdvectionParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let extents = block.layout().shape().extents();
        assert_eq!(extents.row.interior.value(), CELLS, "the configurations set {CELLS} cells");
        assert_eq!(block.layout().variables().value(), 1, "advection has one variable");
        let ghosts = extents.row.ghosts.to_usize();
        let interior = ghosts..ghosts + extents.row.interior.to_usize();
        let position = RowPosition { along_y: CellIndex::new(0), along_z: CellIndex::new(0) };
        let row = block.state_mut().row_mut(VariableIndex::new(0), position);
        let cells = row.get_mut(interior).expect("the row holds its interior cells");
        cells.copy_from_slice(&self.0);
    }
}

impl Problem for WithExcess {
    type Combination = AdvectionDonorCellLlf;
    type Settings = ();

    const NAME: &'static str = "with_excess";
    const SCHEMA: &'static [Key] = &SCHEMA_WITH_EXCESS;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        self.0.parameters(config)
    }

    fn initial_conditions(
        &self,
        parameters: &AdvectionParameters,
        settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let Self(cells) = self;
        assert!(cells.0.iter().all(|average| average.is_finite()), "the test's averages");
        cells.initial_conditions(parameters, settings, block);
    }

    fn own_outputs<Taker: OwnOutputs>(taker: Taker) -> Taker::Taken {
        taker.take::<Excess>()
    }
}

/// The output kind `excess`: how far u lies above a background, u − b, and the flux of that, in
/// `f64`, a derived field that needs a parameter of the problem.
const EXCESS: Declaration = Declaration {
    name: "excess",
    keys: &[OutputKey {
        name: "background",
        value: OutputValue::Float,
        meaning: "the background b that the excess is above",
    }],
};

/// One output of kind [`EXCESS`].
#[derive(Clone, Copy, Debug)]
struct Excess {
    /// The background b.
    background: f64,
    /// The advection speed a.
    speed: f64,
}

impl FieldOutput for Excess {
    /// Reads the background, which must not be negative, and the problem's speed.
    fn init(request: Request<'_>) -> Result<(Self, Fields), String> {
        let Request { output, config, state, .. } = request;
        assert_eq!(request.kind.name(), EXCESS.name, "the one kind that the type writes");
        let &Value::Float(background) = request.reduction().setting("background") else {
            panic!("the kind declares a float");
        };
        if background < 0.0 {
            return Err(format!(
                "output.{output}.background = {background} is negative; set it to 0 or more"
            ));
        }
        assert_eq!(state.mesh.block_cells, [CELLS, 1, 1], "the state is the problem's");
        let [u] = &*state.variables else { panic!("advection has one variable") };
        let named = |name: &str| Variable { name: name.into(), ..u.clone() };
        let fields = Fields {
            parameters: Box::new([Parameter {
                name: "background".into(),
                value: Value::Float(background),
            }]),
            variables: Box::new([named("excess"), named("excess_flux")]),
        };
        Ok((Self { background, speed: config.float(KEY_SPEED.name) }, fields))
    }

    /// Gathers u, and derives the excess or its flux from it in place.
    fn fill<Gather>(&mut self, slot: Slot<'_>, gather: &Gather) -> Result<(), String>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
    {
        let Slot { block, variable, values } = slot;
        let ValuesMut::F64(cells) = values else { panic!("the kind declares f64 alone") };
        assert!(variable.value() < 2, "the kind declares two variables");
        assert_eq!(cells.len(), 8, "a value per cell to fill");
        let factor = if variable.value() == 0 { 1.0 } else { self.speed };
        gather(block, VariableNumber::new(0), cells);
        for cell in cells {
            *cell = factor * (*cell - self.background);
        }
        Ok(())
    }
}

/// A fresh, empty directory for one test, named after it and the process. Dropping it removes the
/// directory and all it holds.
struct Scratch(PathBuf);

impl Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    /// Removes the directory. A drop while a failing test unwinds cannot panic, so a removal that
    /// fails is reported on stderr.
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("cannot remove the scratch directory {}: {error}", self.0.display());
        }
    }
}

/// A fresh, empty [`Scratch`] directory for the test `test`.
fn scratch(test: &str) -> Scratch {
    assert!(!test.contains('/'), "a test's name is one path component: {test}");
    let directory = env::temp_dir().join(format!("nami-outputs-{}-{test}", process::id()));
    if directory.exists() {
        fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
    }
    fs::create_dir_all(&directory).expect("the scratch directory can be created");
    assert!(directory.is_dir(), "the scratch directory exists: {}", directory.display());
    Scratch(directory)
}

/// Writes, in `directory`, a configuration of [`CELLS`] cells along x to the time 0.25 at ν = 0.5,
/// whose run has the directory `directory/run`, with a checkpoint output `restart` every 0.125 and
/// the tables `more`, and returns its path.
fn configuration(directory: &Path, more: &str) -> String {
    assert!(more.starts_with("[output."), "more outputs follow: {more}");
    let text = format!(
        "[mesh]\ncells_x = {CELLS}\ncells_y = 1\ncells_z = 1\nboundary = \"periodic\"\n\n\
         [time]\ncourant = 0.5\nend = 0.25\n\n[memory]\nbudget_bytes = 1048576\n\n\
         [run]\ndirectory = \"{}\"\n\n[advection]\nspeed = 0.5\n\n\
         [output.restart]\nkind = \"checkpoint\"\ntime_interval = 0.125\n\n{more}",
        directory.join("run").display()
    );
    let file = directory.join("cells.toml");
    fs::write(&file, text).expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8").to_owned();
    assert!(path.ends_with("cells.toml"), "the path names the file: {path}");
    path
}

/// Runs `arguments` with `problem` in process: its one line of errors, or an empty text when it
/// succeeds.
fn command<P>(problem: P, arguments: &[&str]) -> String
where
    P: Problem<Combination = AdvectionDonorCellLlf>,
{
    assert!(arguments.len() >= 2, "a command and a file: {arguments:?}");
    let (mut report, mut errors) = (Vec::new(), Vec::new());
    let outlets = Outlets { report: &mut report, errors: &mut errors, disk: FileSystem };
    let status = execute(problem, arguments, outlets);
    let shown = String::from_utf8(errors).expect("the errors are UTF-8");
    assert_eq!(status == Status::Success, shown.is_empty(), "only a failure is reported: {shown}");
    assert!(shown.lines().count() <= 1, "an error is one line: {shown}");
    shown
}

/// The output time `number` of the output `name` of the run in `directory/run`, read back.
fn opened(directory: &Path, name: &str, number: u32) -> Opened {
    let path = directory.join("run").join(name).join(format!("{number:06}.ndf"));
    assert!(path.is_dir(), "the output time is written: {}", path.display());
    let read = Opened::open(&path);
    let output = read.unwrap_or_else(|error| panic!("{} reads back: {error}", path.display()));
    assert_eq!(&*output.index.description.output.name, name, "the index names its output");
    output
}

/// The bits of the variable numbered `variable` of the one block of `output`, stored in `f64`.
fn doubles(output: &Opened, variable: u32) -> Vec<u64> {
    assert_eq!(output.index.table.count, 1, "the run has one block");
    let stored = output.values(BlockNumber::new(0), VariableNumber::new(variable));
    let Ok(Stored::F64(values)) = stored else { panic!("the variable is stored in f64") };
    assert_eq!(values.len(), 8, "one value per cell");
    values.iter().map(|value| value.to_bits()).collect()
}

/// The bits of the first variable of the one block of `output`, stored in `f32`.
fn singles(output: &Opened) -> Vec<u32> {
    assert_eq!(output.index.description.variables.len(), 1, "the cast writes one variable");
    let stored = output.values(BlockNumber::new(0), VariableNumber::new(0));
    let Ok(Stored::F32(values)) = stored else { panic!("the variable is stored in f32") };
    assert_eq!(values.len(), 8, "one value per cell");
    values.iter().map(|value| value.to_bits()).collect()
}

/// Averages of which none but the first is an `f32`.
const FRACTIONS: Averages = [0.5, 0.1, 0.2, 0.3, 0.7, 1.0 / 3.0, 1.1, -0.9];

/// The table of a cast of `u` to `precision`, at every time of the checkpoints.
fn cast(precision: &str) -> String {
    assert!(precision.starts_with('f'), "a precision is a float type: {precision}");
    assert_eq!(precision.len(), 3, "`f32` or `f64`: {precision}");
    format!(
        "[output.small]\nkind = \"cast\"\ntime_interval = 0.125\nvariables = \"u\"\n\
         precision = \"{precision}\"\n"
    )
}

// Goal: a cast to `f32` writes the variable that it lists in `f32`, at its own output times, each
// value the `f32` nearest to the checkpoint's: at most half the gap between `f32`s away, which the
// test measures against the neighbours of the stored value. The index records the kind and the
// precision, and a record is as long as its variables, 4 bytes a value. Advection has one
// variable: that a cast leaves out those that it does not list, and keeps its list's order, is
// what `writing_a_cast_after_init_does_not_allocate` in `solver::cast` tests, on a state of three.
#[test]
fn a_cast_to_f32_writes_the_chosen_variables_in_f32() {
    let directory = scratch("f32");
    let path = configuration(&directory, &cast("f32"));
    assert_eq!(command(Cells(FRACTIONS), &["check", &path]), "", "the configuration is valid");
    assert_eq!(command(Cells(FRACTIONS), &["run", &path]), "", "the run succeeds");
    for (number, time) in [(0, 0.0_f64), (1, 0.125), (2, 0.25)] {
        let small = opened(&directory, "small", number);
        let held = &small.index.description;
        assert_eq!(small.index.moment.time.to_bits(), time.to_bits(), "{number}: its time");
        assert_eq!(&*held.output.kind, "cast", "{number}: its kind");
        let precision = Parameter { name: "precision".into(), value: Value::Text("f32".into()) };
        assert_eq!(*held.output.parameters, [precision], "{number}: its precision");
        let listed: Vec<_> =
            held.variables.iter().map(|variable| (&*variable.name, variable.value_type)).collect();
        assert_eq!(listed, [("u", ValueType::F32)], "{number}: the chosen variable");
        assert_eq!(held.record_length(), 32, "{number}: 8 values of 4 bytes");
        let whole = doubles(&opened(&directory, "restart", number), 0);
        for (single_bits, double_bits) in singles(&small).into_iter().zip(whole) {
            let (single, double) = (f32::from_bits(single_bits), f64::from_bits(double_bits));
            let distance = (f64::from(single) - double).abs();
            for neighbour in [single.next_down(), single.next_up()] {
                let other = (f64::from(neighbour) - double).abs();
                assert!(distance <= other, "{number}: {single:e} is nearest to {double:e}");
            }
        }
    }
    let past = directory.join("run/small/000003.ndf");
    assert!(!past.exists(), "no output follows the end time's");
}

// Goal: a value beyond `f32`'s range ends the run with one error that names the variable, the
// cell and the fix, and writes no output time of the cast, and not an infinity; the checkpoint
// of the same time is written, and the fix holds: the cast to `f64` of the same state succeeds.
// The largest `f32` itself is within the range. A variable that the state lacks is refused before
// the run writes anything.
#[test]
fn a_cast_of_a_value_beyond_f32_fails_naming_the_variable() {
    let directory = scratch("beyond");
    let path = configuration(&directory, &cast("f32"));
    let unknown =
        command(Cells(FRACTIONS), &["run", &path, "--set", "output.small.variables=\"v\""]);
    assert!(unknown.contains("output.small.variables = \"v\" lists `v`"), "{unknown}");
    assert!(unknown.contains("list one or more of `u`"), "it names the fix: {unknown}");
    assert!(!directory.join("run").exists(), "nothing is written");

    let mut averages = [0.0; 8];
    averages[5] = -1.0e39;
    let refused = command(Cells(averages), &["run", &path]);
    let named = "the variable `u` is -1e39 at cell (5, 0, 0) of block 0, beyond the largest f32";
    assert!(refused.contains(named), "it names the variable and the cell: {refused}");
    assert!(refused.contains("set output.small.precision = \"f64\""), "and the fix: {refused}");
    assert!(!directory.join("run/small/000000.ndf").exists(), "the output time is not written");
    let written = doubles(&opened(&directory, "restart", 0), 0);
    assert_eq!(written, averages.map(f64::to_bits), "the checkpoint of that time is written");
    let precision = ["run", &path, "--set", "output.small.precision=\"f64\""];
    assert_eq!(command(Cells(averages), &precision), "", "the fix that the error names holds");

    averages[5] = f64::from(f32::MAX);
    assert_eq!(command(Cells(averages), &["run", &path]), "", "the largest f32 is within range");
    let largest = singles(&opened(&directory, "small", 0));
    assert_eq!(largest[5], f32::MAX.to_bits(), "and stored as it is");
}

// Goal: near zero a cast to `f32` rounds as IEEE 754 does, with no flush and no floor of its own: a
// value of magnitude at most 2^-150, half the smallest subnormal, becomes a zero of its sign, one
// just above it the smallest subnormal, and larger subnormals stay subnormal. Method: the values
// are multiples and fractions of the smallest subnormal, 2^-149, and the float above its half.
// `f32` holds the whole multiples up to 2^-126 exactly, so the expected bits of a value are the
// nearest whole multiple, and the sign.
#[test]
fn a_cast_to_f32_rounds_a_value_at_most_2_pow_minus_150_to_zero_and_keeps_subnormals() {
    let smallest = f64::from(f32::from_bits(1));
    let half = smallest / 2.0;
    let averages: Averages = [
        half,
        -half,
        half.next_up(),
        smallest,
        -5.0 * smallest,
        5.25 * smallest,
        f64::from(f32::MIN_POSITIVE) - smallest,
        half / 4.0,
    ];
    let directory = scratch("subnormal");
    let path = configuration(&directory, &cast("f32"));
    // The first step of such values is the solver's to take, and not this test's: the output at
    // time 0 is written before it.
    assert_eq!(command(Cells(averages), &["run", &path]), "", "the run succeeds");
    let sign = 0x8000_0000;
    let expected = [0, sign, 1, 1, sign | 5, 5, 0x007F_FFFF, 0];
    assert_eq!(singles(&opened(&directory, "small", 0)), expected, "the bits at time 0");
}

// Goal: a cast to `f64` stores the bits of the checkpoint of the same time, at every output time.
#[test]
fn a_cast_to_f64_is_bitwise_the_checkpoints_values() {
    let directory = scratch("f64");
    let path = configuration(&directory, &cast("f64"));
    let mut averages = FRACTIONS;
    averages[1] = -0.0;
    averages[2] = 1.0e300;
    averages[3] = 5.0e-324;
    assert_eq!(command(Cells(averages), &["run", &path]), "", "the run succeeds");
    for number in 0..3 {
        let small = opened(&directory, "small", number);
        let whole = opened(&directory, "restart", number);
        assert_eq!(small.index.moment, whole.index.moment, "{number}: the same time and steps");
        assert_eq!(doubles(&small, 0), doubles(&whole, 0), "{number}: the same bits");
        let held = small.index.description.variables.first().expect("one variable");
        assert_eq!(held.value_type, ValueType::F64, "{number}: the type");
    }
    let first = doubles(&opened(&directory, "small", 0), 0);
    assert_eq!(first, averages.map(f64::to_bits), "the initial averages, bit for bit");
}

// Goal: a problem's own output kind is configured, written and read beside nami's: the kind checks
// the value of its key, its variables are the kind's, derived from the state and a parameter of
// the problem, and the checkpoints and the casts of the same run hold the bits of a run without
// it. A problem that does not add the kind refuses it, with the kinds it has.
#[test]
fn a_problems_own_output_kind_is_written_beside_the_built_in_ones() {
    let directory = scratch("own");
    let own = "\n[output.above]\nkind = \"excess\"\ntime_interval = 0.25\nbackground = 0.25\n";
    let path = configuration(&directory, &(cast("f32") + own));
    let problem = WithExcess(Cells(FRACTIONS));
    let refused = command(Cells(FRACTIONS), &["run", &path]);
    let kinds = "set it to \"checkpoint\", \"cast\" or \"scalars\"";
    assert!(refused.contains(kinds), "without the kind: {refused}");
    let unknown = command(problem, &["check", &path, "--set", "output.above.kind=\"excesses\""]);
    let all = "set it to \"checkpoint\", \"cast\", \"scalars\" or \"excess\"";
    assert!(unknown.contains(all), "its kinds: {unknown}");
    let negative = command(problem, &["check", &path, "--set", "output.above.background=-1.0"]);
    assert!(negative.contains("output.above.background = -1 is negative"), "{negative}");

    assert_eq!(command(problem, &["check", &path]), "", "the configuration is valid");
    assert_eq!(command(problem, &["run", &path]), "", "the run succeeds");
    for (number, checkpoint) in [(0, 0), (1, 2)] {
        let above = opened(&directory, "above", number);
        let held = &above.index.description;
        assert_eq!(&*held.output.kind, "excess", "{number}: the problem's kind");
        let background = Parameter { name: "background".into(), value: Value::Float(0.25) };
        assert_eq!(*held.output.parameters, [background], "{number}: its own key");
        let names: Vec<_> = held.variables.iter().map(|variable| &*variable.name).collect();
        assert_eq!(names, ["excess", "excess_flux"], "{number}: its own variables");
        let state = doubles(&opened(&directory, "restart", checkpoint), 0);
        let excess = state.iter().map(|&bits| f64::from_bits(bits) - 0.25);
        let flux: Vec<u64> = excess.clone().map(|value| (0.5 * value).to_bits()).collect();
        assert_eq!(doubles(&above, 0), excess.map(f64::to_bits).collect::<Vec<_>>(), "{number}");
        assert_eq!(doubles(&above, 1), flux, "{number}: the flux of the excess, a = 1/2");
    }
    let whole = doubles(&opened(&directory, "restart", 0), 0);
    assert_eq!(whole, FRACTIONS.map(f64::to_bits), "the checkpoint is the state");
    let without = scratch("own-without");
    let bare = configuration(&without, &cast("f32"));
    assert_eq!(command(Cells(FRACTIONS), &["run", &bare]), "", "the run without the kind");
    for number in 0..3 {
        let state = [&directory, &without].map(|run| doubles(&opened(run, "restart", number), 0));
        assert_eq!(state[0], state[1], "{number}: the checkpoint is as without the kind");
        let small = [&directory, &without].map(|run| singles(&opened(run, "small", number)));
        assert_eq!(small[0], small[1], "{number}: the cast is as without the kind");
    }
}

// Goal: a restart goes on with a cast from the checkpoint's time under the number that the
// uninterrupted run gives it, with its bits, and may change the cast's own keys, which change what
// is written and not what is computed; a change of its interval, which decides the steps, is
// refused.
#[test]
fn a_restart_goes_on_with_a_cast_and_may_change_its_precision() {
    let directory = scratch("restart");
    let path = configuration(&directory, &cast("f32"));
    assert_eq!(command(Cells(FRACTIONS), &["run", &path]), "", "the run succeeds");
    let before = singles(&opened(&directory, "small", 2));
    let state = doubles(&opened(&directory, "restart", 2), 0);
    let checkpoint = directory.join("run/restart/000001.ndf");
    let from = checkpoint.to_str().expect("the path is UTF-8");
    fs::remove_dir_all(directory.join("run/small/000002.ndf")).expect("the last cast is removed");
    assert_eq!(command(Cells(FRACTIONS), &["restart", from]), "", "the restart succeeds");
    assert_eq!(singles(&opened(&directory, "small", 2)), before, "the uninterrupted run's cast");

    let interval = "output.small.time_interval=0.0625";
    let refused = command(Cells(FRACTIONS), &["restart", from, "--set", interval]);
    assert!(refused.contains("--set of output.small.time_interval would change"), "{refused}");

    let precision = ["restart", from, "--set", "output.small.precision=\"f64\""];
    assert_eq!(command(Cells(FRACTIONS), &precision), "", "the precision may change");
    let changed = opened(&directory, "small", 2);
    assert_eq!(doubles(&changed, 0), state, "the cast is now the state in f64");
    let after = doubles(&opened(&directory, "restart", 2), 0);
    assert_eq!(after, state, "and the state is the uninterrupted run's");
}

// Goal: a cast has output times and numbers of its own, apart from the checkpoints', and a restart
// goes on with them: from the checkpoint at 0.125, the uninterrupted run's next cast is number 3
// and its next checkpoint number 2, so numbers that were mixed up would show. Method: a cast every
// 0.06 beside the checkpoint every 0.125, which share only the times 0 and 0.25, the end; the
// outputs after the checkpoint are removed before the restart, which must write them again with the
// same numbers, times, steps and bits.
#[test]
fn a_cast_keeps_its_own_times_and_numbers_through_a_restart() {
    let directory = scratch("own-times");
    let more = cast("f32").replacen("time_interval = 0.125", "time_interval = 0.06", 1);
    assert!(more.contains("time_interval = 0.06\n"), "the cast has its own interval: {more}");
    let path = configuration(&directory, &more);
    assert_eq!(command(Cells(FRACTIONS), &["run", &path]), "", "the run succeeds");
    let casts = || {
        [0, 1, 2, 3, 4, 5].map(|number| {
            let small = opened(&directory, "small", number);
            (small.index.moment, singles(&small))
        })
    };
    let checkpoints = || {
        [0, 1, 2].map(|number| {
            let whole = opened(&directory, "restart", number);
            (whole.index.moment, doubles(&whole, 0))
        })
    };
    let (casts_before, checkpoints_before) = (casts(), checkpoints());
    let cast_times = casts_before.each_ref().map(|(moment, _)| moment.time.to_bits());
    let expected = [0.0_f64, 0.06, 0.12, 0.18, 0.24, 0.25].map(f64::to_bits);
    assert_eq!(cast_times, expected, "every multiple of 0.06, and the end time");
    let checkpoint_times = checkpoints_before.each_ref().map(|(moment, _)| moment.time.to_bits());
    assert_eq!(checkpoint_times, [0.0_f64, 0.125, 0.25].map(f64::to_bits), "its own multiples");

    let run = directory.join("run");
    for later in ["small/000003.ndf", "small/000004.ndf", "small/000005.ndf", "restart/000002.ndf"]
    {
        fs::remove_dir_all(run.join(later)).expect("a later output is removed");
    }
    let checkpoint = run.join("restart/000001.ndf");
    let from = checkpoint.to_str().expect("the path is UTF-8");
    assert_eq!(command(Cells(FRACTIONS), &["restart", from]), "", "the restart succeeds");
    assert_eq!(casts(), casts_before, "the uninterrupted run's casts");
    assert_eq!(checkpoints(), checkpoints_before, "and its checkpoints");
    for past in ["small/000006.ndf", "restart/000003.ndf"] {
        assert!(!run.join(past).exists(), "no output follows the end time's: {past}");
    }
}
