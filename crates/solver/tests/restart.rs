//! The command `restart`, driven in process through `solver::cli::execute` with a problem of
//! this file: linear advection of a step along x (ADR-0041, points 7 and 8); and through
//! `solver::cli::execute_compiled` with the step under a combination that the configuration
//! chooses.

use core::any::type_name;
use core::marker::PhantomData;
use core::ops::{Deref, Range};
use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use base::index::CellIndex;
use base::rows::{RowPosition, VariableCount, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters, Scalar};
use kernels::coordinates::Cartesian;
use kernels::integrator::{FORWARD_EULER, Table};
use kernels::reconstruct::{DonorCell, Reconstruction};
use kernels::riemann::LocalLaxFriedrichs;
use kernels::source::NoSource;
use kernels::system::{
    AdmissibleStates, Direction, EquationSystem, InadmissibleVariable, SignalSpeeds,
    WaveSpeedBounds,
};
use mesh::block::BlockMut;
use ndf::blocks::Key as BlockKey;
use solver::cli::{
    Compiled, FileSystem, KEY_INTEGRATOR, KEY_OUTPUTS, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER,
    Offer, Outlets, Status, VariableNames, execute, execute_compiled,
};
use solver::config::{Config, Key, Kind};
use solver::output::{self, Output};
use solver::problem::{
    AdvectionDonorCellLlf, AdvectionPlmMinmodHlleSspRk3, Boundary, Combination, Named, Problem,
    SystemOf, Variables,
};
use solver::time_loop::{
    InitError, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT,
    KEY_END, KEY_RUN_DIRECTORY,
};

/// The speed along x.
const KEY_SPEED: Key = Key {
    name: "advection.speed",
    kind: Kind::Speed,
    meaning: "the speed along x",
    defines_problem: true,
};

/// The keys of the solver, of the command line, and the speed.
const SCHEMA: [Key; 10] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_OUTPUTS,
    KEY_SPEED,
];

/// The cells along x of the test configuration.
const CELLS: u32 = 32;

/// The outputs of a run to the end time 0.5 every 0.1: at 0, 0.1, …, 0.5.
const OUTPUTS: u32 = 6;

/// Linear advection along x of a step: 1 in the lower half of the cells, 0 in the upper.
#[derive(Debug)]
struct Step;

impl Problem for Step {
    type Combination = AdvectionDonorCellLlf;
    type Settings = ();

    const NAME: &'static str = "step";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        let speed = config.float(KEY_SPEED.name);
        assert!(speed > 0.0, "the test configuration moves the step along +x: {speed}");
        Ok((AdvectionParameters { velocity: [speed, 0.0, 0.0] }, ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &AdvectionParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        assert_eq!(block.layout().variables().value(), 1, "advection has one variable");
        let extents = block.layout().shape().extents();
        let ghosts = extents.row.ghosts.to_usize();
        let interior = extents.row.interior.to_usize();
        let position = RowPosition { along_y: CellIndex::new(0), along_z: CellIndex::new(0) };
        let row = block.state_mut().row_mut(VariableIndex::new(0), position);
        assert!(extents.row.interior.value() > 1, "the step lies along x");
        let cells = row.get_mut(ghosts..ghosts + interior).expect("the interior is in the row");
        for (number, cell) in cells.iter_mut().enumerate() {
            *cell = if 2 * number < interior { 1.0 } else { 0.0 };
        }
    }
}

/// Linear advection whose signal speed is the fan's, |a·n|, for a state that is not zero, and
/// none for a state of zeros: the CFL time step of such a state is not a number to step with.
/// Everything else is [`Advection`]'s.
#[derive(Clone, Copy, Debug)]
struct Scaled;

impl EquationSystem for Scaled {
    type Conserved = Scalar;
    type Parameters = AdvectionParameters;
    type Primitive = Scalar;

    fn primitive_from_conserved(conserved: Scalar, parameters: &AdvectionParameters) -> Scalar {
        Advection::primitive_from_conserved(conserved, parameters)
    }

    fn conserved_from_primitive(primitive: Scalar, parameters: &AdvectionParameters) -> Scalar {
        Advection::conserved_from_primitive(primitive, parameters)
    }

    fn flux_physical(primitive: Scalar, parameters: &AdvectionParameters) -> Scalar {
        Advection::flux_physical(primitive, parameters)
    }

    fn signal_speed_max(primitive: Scalar, parameters: &AdvectionParameters) -> f64 {
        assert!(primitive.value.is_finite(), "a state is finite: {}", primitive.value);
        let fan = Advection::signal_speed_max(primitive, parameters);
        if primitive.value.abs() > 0.0 { fan } else { 0.0 }
    }
}

impl WaveSpeedBounds for Scaled {
    fn signal_speeds(
        left: Scalar,
        right: Scalar,
        parameters: &AdvectionParameters,
    ) -> SignalSpeeds {
        Advection::signal_speeds(left, right, parameters)
    }

    /// Advection's range, the point a·n, also for a state of zeros: the fan stays advection's,
    /// and it holds that range.
    fn signal_range(primitive: Scalar, parameters: &AdvectionParameters) -> SignalSpeeds {
        Advection::signal_range(primitive, parameters)
    }
}

impl AdmissibleStates for Scaled {
    fn is_admissible(primitive: Scalar, parameters: &AdvectionParameters) -> bool {
        Advection::is_admissible(primitive, parameters)
    }

    fn inadmissible_variable(
        conserved: Scalar,
        parameters: &AdvectionParameters,
    ) -> Option<InadmissibleVariable> {
        Advection::inadmissible_variable(conserved, parameters)
    }
}

impl Variables for Scaled {
    const COUNT: VariableCount = <Advection as Variables>::COUNT;
    const DIRECTIONS: &'static [Direction] = <Advection as Variables>::DIRECTIONS;

    fn conserved_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Scalar {
        Advection::conserved_load(value)
    }

    fn primitive_load<Read: FnMut(VariableIndex) -> f64>(value: Read) -> Scalar {
        Advection::primitive_load(value)
    }

    fn conserved_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, store: Write) {
        Advection::conserved_store(state, store);
    }

    fn primitive_store<Write: FnMut(VariableIndex, f64)>(state: Scalar, store: Write) {
        Advection::primitive_store(state, store);
    }
}

impl Named for Scaled {
    const NAME: &'static str = <Advection as Named>::NAME;
}

impl VariableNames for Scaled {
    const NAMES: &'static [&'static str] = <Advection as VariableNames>::NAMES;
}

/// [`AdvectionDonorCellLlf`] with [`Scaled`] for its system.
#[derive(Clone, Copy, Debug)]
struct ScaledDonorCellLlf;

impl Combination for ScaledDonorCellLlf {
    type Coordinates = Cartesian;
    type Reconstruction = DonorCell;
    type Riemann = LocalLaxFriedrichs;
    type Source = NoSource;
    type System = Scaled;

    const BOUNDARIES: &'static [Boundary] = &[Boundary::Periodic];
    /// M0's: donor cell, LLF and forward Euler, on a system whose flux is advection's.
    const COURANT_MAX: f64 = 1.0;
    const INTEGRATOR: Table = FORWARD_EULER;
}

/// [`Step`], with the system [`Scaled`].
#[derive(Debug)]
struct ScaledStep;

impl Problem for ScaledStep {
    type Combination = ScaledDonorCellLlf;
    type Settings = ();

    const NAME: &'static str = "step";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        Step.parameters(config)
    }

    fn initial_conditions(
        &self,
        parameters: &AdvectionParameters,
        settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        Step.initial_conditions(parameters, settings, block);
    }
}

/// A fresh, empty directory for one test, named after it and the process. Dropping it removes the
/// directory and all it holds, so a test that fails or panics leaves nothing behind either.
struct Scratch(PathBuf);

impl Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    /// Removes the directory, if the test did not already. A drop while a failing test unwinds
    /// cannot panic, so a removal that fails is reported on stderr, where the test's output
    /// shows it, and a directory that is already gone is no failure.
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
    let directory = env::temp_dir().join(format!("nami-restart-{}-{test}", process::id()));
    if directory.exists() {
        fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
    }
    fs::create_dir_all(&directory).expect("the scratch directory can be created");
    assert!(directory.is_dir(), "the scratch directory exists: {}", directory.display());
    Scratch(directory)
}

/// Writes, in `directory`, a configuration of [`Step`] that runs to 0.5 with the checkpoint output
/// `restart` every 0.1 and the scalars output `log` in the run's directory `outputs`, at ν = 0.45,
/// which makes the step count between outputs not a whole number, and returns its path.
fn configuration(directory: &Path, outputs: &Path) -> String {
    assert!(outputs.is_absolute(), "the outputs go to a scratch directory: {}", outputs.display());
    let text = format!(
        "[mesh]\ncells_x = {CELLS}\ncells_y = 1\ncells_z = 1\n\
         boundary = \"periodic\"\n\n\
         [time]\ncourant = 0.45\nend = 0.5\n\n\
         [memory]\nbudget_bytes = 1048576\n\n\
         [run]\ndirectory = \"{}\"\n\n\
         [output.restart]\nkind = \"checkpoint\"\ntime_interval = 0.1\n\n\
         [output.log]\nkind = \"scalars\"\nstep_interval = 3\n\n\
         [advection]\nspeed = 1.0\n",
        outputs.display()
    );
    let file = directory.join("step.toml");
    fs::write(&file, text).expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8").to_owned();
    assert!(path.ends_with("step.toml"), "the path names the file: {path}");
    path
}

/// Runs `arguments` in process with [`Step`], and returns the status, stdout and stderr.
fn command(arguments: &[&str]) -> (Status, String, String) {
    command_of(Step, arguments)
}

/// Runs `arguments` in process with `problem`, and returns the status, stdout and stderr.
fn command_of<P>(problem: P, arguments: &[&str]) -> (Status, String, String)
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
{
    let mut report = Vec::new();
    let mut errors = Vec::new();
    let status = execute(
        problem,
        arguments,
        Outlets { report: &mut report, errors: &mut errors, disk: FileSystem },
    );
    assert_eq!(
        status == Status::Failure,
        !errors.is_empty(),
        "a failure, and only one, writes an error"
    );
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the streams are UTF-8");
    assert!(errors.is_empty() || report.is_empty(), "a command that fails reports nothing");
    (status, text(report), text(errors))
}

/// Runs `arguments` in process, asserts that the command succeeds without an error, and
/// returns its report.
fn reported(arguments: &[&str]) -> String {
    let (status, report, errors) = command(arguments);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "{arguments:?} succeeds");
    assert_eq!(report.lines().count(), 1, "the report is one line: {report}");
    report
}

/// Runs `arguments` in process, and asserts that the command succeeds without an error.
fn succeeds(arguments: &[&str]) {
    let report = reported(arguments);
    assert!(report.ends_with('\n'), "the report is a line: {report}");
}

/// The path of the checkpoint numbered `number` of the run in `outputs`.
fn output_path(outputs: &Path, number: u32) -> PathBuf {
    let path = outputs.join("restart").join(format!("{number:06}.ndf"));
    assert!(path.starts_with(outputs), "the output lies in the directory");
    path
}

/// The checkpoint numbered `number` of the run in `outputs`, read back.
fn output_read(outputs: &Path, number: u32) -> Output {
    let path = output_path(outputs, number);
    let read = output::read(&path);
    read.unwrap_or_else(|error| panic!("{} reads back: {error}", path.display()))
}

/// The bits of every value of every block of `output`.
fn bits(output: &Output) -> Vec<u64> {
    let values = output.blocks.iter().flat_map(|block| block.iter());
    let bits: Vec<u64> = values.map(|value| value.to_bits()).collect();
    assert!(!bits.is_empty(), "an output holds values");
    bits
}

/// Asserts that the outputs numbered `numbers` hold the same data bits, time and step count in
/// `left` and in `right`.
fn outputs_match(left: &Path, right: &Path, numbers: Range<u32>) {
    assert!(!numbers.is_empty(), "outputs are compared");
    for number in numbers {
        let (ours, theirs) = (output_read(left, number), output_read(right, number));
        let place = format!("output {number}");
        assert_eq!(
            ours.index.moment.time.to_bits(),
            theirs.index.moment.time.to_bits(),
            "{place}: the time"
        );
        assert_eq!(ours.index.moment.steps, theirs.index.moment.steps, "{place}: the steps");
        assert_eq!(bits(&ours), bits(&theirs), "{place}: the data bit for bit");
    }
}

/// The files of the checkpoint at `path`, each with its name, sorted by name.
fn checkpoint_files(path: &Path) -> Vec<(String, Vec<u8>)> {
    let entries = fs::read_dir(path).expect("the checkpoint can be listed");
    let mut files: Vec<(String, Vec<u8>)> = entries
        .map(|entry| {
            let file = entry.expect("an entry");
            let name = file.file_name().to_string_lossy().into_owned();
            (name, fs::read(file.path()).expect("the checkpoint's file can be read"))
        })
        .collect();
    files.sort_unstable();
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["blocks", "configuration.toml", "data-000", "index.toml"], "its files");
    files
}

/// Writes `files`, a checkpoint's ([`checkpoint_files`]), to the directory at `path`.
fn checkpoint_put(path: &Path, files: &[(String, Vec<u8>)]) {
    assert!(!files.is_empty(), "a checkpoint has files");
    fs::create_dir_all(path).expect("the checkpoint's directory can be created");
    for (name, bytes) in files {
        fs::write(path.join(name), bytes).expect("the checkpoint's file can be written");
    }
}

/// Changes the first character of the value of the line `key = <value>` or `key = "<value>"` of
/// the index of the checkpoint at `path` to a digit.
fn index_edit(path: &Path, key: &str) {
    let file = path.join("index.toml");
    let mut bytes = fs::read(&file).expect("the index can be read");
    let prefix = format!("\n{key} = ");
    let found = bytes.windows(prefix.len()).position(|window| window == prefix.as_bytes());
    let mut start = found.expect("the index holds the key") + prefix.len();
    if bytes.get(start) == Some(&b'"') {
        start += 1;
    }
    let slot = bytes.get_mut(start).expect("the value is in the file");
    assert!(slot.is_ascii_graphic(), "the value starts with a character: {slot}");
    let old = *slot;
    *slot = if old == b'0' { b'1' } else { b'0' };
    assert_ne!(*slot, old, "the value of {key} changes");
    fs::write(&file, bytes).expect("the index can be written");
}

/// Replaces the first `from` in the text file at `path` with `into`.
fn text_replace(path: &Path, from: &str, into: &str) {
    assert_ne!(from, into, "the replacement changes the file");
    let text = fs::read_to_string(path).expect("the file can be read");
    assert!(text.contains(from), "{} holds {from}", path.display());
    fs::write(path, text.replacen(from, into, 1)).expect("the file can be written");
}

/// The diagnostics of the run in `outputs`: the lines of its scalars output.
fn diagnostics(outputs: &Path) -> String {
    let text = fs::read_to_string(outputs.join("log.jsonl"));
    let lines = text.expect("the diagnostics file is written");
    assert!(lines.ends_with('\n'), "the diagnostics end with a whole line");
    lines
}

/// The names in the run's directory `outputs` and in that of its checkpoints, each sorted.
fn listing(outputs: &Path) -> [Vec<String>; 2] {
    let names = [outputs.to_path_buf(), outputs.join("restart")].map(|directory| {
        let entries = fs::read_dir(directory).expect("the directory can be listed");
        let mut names: Vec<String> = entries
            .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_unstable();
        names
    });
    assert!(names.iter().all(|held| !held.is_empty()), "the run wrote outputs");
    names
}

// Goal: a run stopped at a checkpoint and restarted gives the same bits, times and step counts
// as one that does not stop (ADR-0041, point 8): stopped at its end time 0.2 and run on with
// `--set time.end=0.5`, and restarted from an output in the middle of an uninterrupted run into
// another directory. A restart that restarted from the initial conditions, from the wrong
// state, or with the wrong time or step count, or numbered its outputs anew, fails.
#[test]
fn an_interrupted_run_matches_an_uninterrupted_one_bitwise() {
    let directory = scratch("bitwise");
    let (whole, stopped, resumed) =
        (directory.join("whole"), directory.join("stopped"), directory.join("resumed"));
    let whole_path = configuration(&directory, &whole);
    succeeds(&["run", &whole_path]);
    let stopped_set = format!("run.directory=\"{}\"", stopped.display());
    succeeds(&["run", &whole_path, "--set", &stopped_set, "--set", "time.end=0.2"]);
    assert!(!output_path(&stopped, 3).exists(), "the stopped run ends at output 2");
    let checkpoint = output_path(&stopped, 2);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let report = reported(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    assert!(report.contains(": restarted at time 2e-1 after "), "{report}");
    assert!(report.contains("reached time 5e-1 in "), "{report}");
    outputs_match(&whole, &stopped, 0..OUTPUTS);
    assert!(!output_path(&stopped, OUTPUTS).exists(), "no output follows the end time's");
    let last = output_read(&stopped, OUTPUTS - 1);
    assert!(last.configuration.contains("end = 0.5\n"), "the restart's configuration");
    assert_eq!(
        &*last.index.description.build.different_build, "",
        "the same build differs in nothing"
    );
    assert_eq!(diagnostics(&stopped), diagnostics(&whole), "the uninterrupted run's diagnostics");

    let middle = output_path(&whole, 3);
    let resumed_set = format!("run.directory=\"{}\"", resumed.display());
    let middle_path = middle.to_str().expect("the path is UTF-8");
    succeeds(&["restart", middle_path, "--set", &resumed_set]);
    assert!(!output_path(&resumed, 3).exists(), "the restart writes only later outputs");
    outputs_match(&whole, &resumed, 4..OUTPUTS);
    let resumed_lines = diagnostics(&resumed);
    let first = resumed_lines.lines().next().expect("the restart writes diagnostics");
    let steps = output_read(&whole, 3).index.moment.steps;
    let next = (steps.div_euclid(3) + 1) * 3;
    assert!(first.contains(&format!("\"step\":{next},")), "the steps go on from {steps}: {first}");

    let again = directory.join("again");
    let again_set = format!("run.directory=\"{}\"", again.display());
    succeeds(&["run", &whole_path, "--set", &again_set]);
    let own = output_path(&again, 3);
    succeeds(&["restart", own.to_str().expect("the path is UTF-8")]);
    outputs_match(&whole, &again, 0..OUTPUTS);
    assert_eq!(
        diagnostics(&again),
        diagnostics(&whole),
        "the lines after the checkpoint's step are cut"
    );
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: with two checkpoint outputs whose times lie one float apart, every 0.1 and every 0.3, a
// restart from the time 0.3 of the second gives the uninterrupted run's bits, times, step counts
// and scalars: from the middle of a run, and from a run stopped there by `time.end`. The first
// output's number 3 is at `3 × 0.1`, one float after 0.3, and the uninterrupted run stops at both;
// a restart that took 0.3 for the end of a run between its outputs' times would skip number 3, and
// take one step fewer. Stopped at 0.3, the run wrote its own number 3 at 0.3, which the restart
// replaces; a restart from that number 3 would replace its own checkpoint, and is refused.
#[test]
fn a_restart_of_two_checkpoint_outputs_stops_at_each_ones_times() {
    let directory = scratch("two-outputs");
    let (whole, stopped, middle) =
        (directory.join("whole"), directory.join("stopped"), directory.join("middle"));
    let path = configuration(&directory, &whole);
    let section_after = "[output.log]\n";
    let both =
        format!("[output.coarse]\nkind = \"checkpoint\"\ntime_interval = 0.3\n\n{section_after}");
    text_replace(Path::new(&path), section_after, &both);
    succeeds(&["run", &path]);
    let coarse_path = |outputs: &Path| outputs.join("coarse").join("000001.ndf");
    let read = output::read(&coarse_path(&whole)).expect("the second output's checkpoint");
    let next = output_read(&whole, 3);
    let (time, time_next) = (read.index.moment.time, next.index.moment.time);
    assert_eq!(time.to_bits(), 0.3_f64.to_bits(), "the second output's time");
    assert_eq!(time_next.to_bits(), time.next_up().to_bits(), "one float later");
    assert_eq!(next.index.moment.steps, read.index.moment.steps + 1, "a step joins them");

    for (outputs, end) in [(&middle, "0.5"), (&stopped, "0.3")] {
        let directory_set = format!("run.directory=\"{}\"", outputs.display());
        let end_set = format!("time.end={end}");
        succeeds(&["run", &path, "--set", &directory_set, "--set", &end_set]);
        if end == "0.3" {
            let own = output_path(outputs, 3);
            let own_path = own.to_str().expect("the path is UTF-8");
            let (status, _, errors) = command(&["restart", own_path, "--set", "time.end=0.5"]);
            assert_eq!(status, Status::Failure, "number 3 would replace the checkpoint");
            assert!(errors.contains("would replace the checkpoint"), "{errors}");
        }
        let checkpoint = coarse_path(outputs);
        let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
        succeeds(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
        outputs_match(&whole, outputs, 0..OUTPUTS);
        assert_eq!(diagnostics(outputs), diagnostics(&whole), "stopped at {end}: the scalars");
        let ends = [&whole, outputs].map(|run| {
            output::read(&run.join("coarse").join("000002.ndf")).expect("the end time's checkpoint")
        });
        assert_eq!(bits(&ends[0]), bits(&ends[1]), "stopped at {end}: the second output's end");
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a restart that is refused for the file of one `scalars` output leaves the files of the
// others as they are, whichever of them comes first. Method: a run with two, and a restart from
// its middle, which would cut both, with a line that is not diagnostics in one of them.
#[test]
fn a_refused_scalars_file_leaves_the_others_uncut() {
    let directory = scratch("two-scalars");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    let section_after = "[advection]\n";
    let both = format!("[output.second]\nkind = \"scalars\"\nstep_interval = 1\n\n{section_after}");
    text_replace(Path::new(&path), section_after, &both);
    succeeds(&["run", &path]);
    let checkpoint = output_path(&outputs, 2);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let files = ["log.jsonl", "second.jsonl"].map(|name| outputs.join(name));
    let read = |file: &Path| fs::read_to_string(file).expect("the scalars can be read");
    let whole = files.each_ref().map(|file| read(file));
    for (damaged, other) in [(0, 1), (1, 0)] {
        let text = format!("not diagnostics\n{}", whole[damaged]);
        fs::write(&files[damaged], &text).expect("the file is damaged");
        let (status, _, errors) = command(&["restart", checkpoint_path]);
        assert_eq!(status, Status::Failure, "the damaged file is refused");
        assert!(errors.contains(&files[damaged].display().to_string()), "{errors}");
        assert_eq!(read(&files[other]), whole[other], "the other file is not cut");
        assert_eq!(read(&files[damaged]), text, "nor is the damaged one");
        fs::write(&files[damaged], &whole[damaged]).expect("the file is mended");
    }
    succeeds(&["restart", checkpoint_path]);
    assert_eq!(files.each_ref().map(|file| read(file)), whole, "both are the uninterrupted run's");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a restart into the directory of its own run, from a checkpoint in the middle of it,
// writes over the later outputs, and leaves that directory as the uninterrupted run left it, byte
// for byte: every file of every checkpoint, and the scalars. Method: the later checkpoints and the
// scalars after the checkpoint's step are damaged before the restart, so that one that left them
// as they were fails; no `.partial` or `.old` of a replaced checkpoint is left.
#[test]
fn a_restart_over_later_outputs_leaves_the_uninterrupted_runs_outputs_and_scalars() {
    let directory = scratch("over-later");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path]);
    let files = || -> Vec<Vec<(String, Vec<u8>)>> {
        (0..OUTPUTS).map(|number| checkpoint_files(&output_path(&outputs, number))).collect()
    };
    let (checkpoints, scalars, names) = (files(), diagnostics(&outputs), listing(&outputs));

    for number in 3..OUTPUTS {
        for (name, _) in checkpoint_files(&output_path(&outputs, number)) {
            fs::write(output_path(&outputs, number).join(name), "stale").expect("it is damaged");
        }
    }
    let steps = output_read(&outputs, 2).index.moment.steps;
    let own = |line: &&str| {
        let step = line.split([':', ',']).nth(1).expect("a line starts with its step");
        step.parse::<u64>().expect("the step is an integer") <= steps
    };
    let kept: Vec<&str> = scalars.lines().filter(own).collect();
    let stale = scalars.lines().nth(kept.len()).expect("the run goes on after the checkpoint");
    let doubled = format!("{}\n{stale}\n{stale}\n", kept.join("\n"));
    fs::write(outputs.join("log.jsonl"), &doubled).expect("the scalars are damaged");
    assert_ne!(doubled, scalars, "the scalars differ from the uninterrupted run's");

    let checkpoint = output_path(&outputs, 2);
    succeeds(&["restart", checkpoint.to_str().expect("the path is UTF-8")]);
    assert_eq!(listing(&outputs), names, "the same outputs, and nothing beside them");
    for ((number, before), after) in (0..OUTPUTS).zip(&checkpoints).zip(&files()) {
        assert_eq!(after, before, "checkpoint {number} is the uninterrupted run's");
    }
    assert_eq!(diagnostics(&outputs), scalars, "the scalars are the uninterrupted run's");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a checkpoint of another major version of the format is refused, with
// `--allow-different-build` too, as one `ERROR` line that names the index and the version, before
// anything is written.
#[test]
fn a_checkpoint_of_another_major_version_is_refused() {
    let directory = scratch("major");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let checkpoint = output_path(&outputs, 2);
    text_replace(&checkpoint.join("index.toml"), "\nmajor = 1\n", "\nmajor = 2\n");
    let (before, scalars) = (listing(&outputs), diagnostics(&outputs));
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    for options in [&[][..], &["--allow-different-build"][..]] {
        let arguments: Vec<&str> = ["restart", checkpoint_path, "--set", "time.end=0.5"]
            .iter()
            .chain(options)
            .copied()
            .collect();
        let (status, report, errors) = command(&arguments);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "{options:?}: refused");
        assert!(errors.starts_with(&format!("ERROR {checkpoint_path}")), "{errors}");
        assert!(errors.contains("version 2"), "{options:?}: it names the version: {errors}");
        assert_eq!(errors.lines().count(), 1, "{options:?}: one line: {errors}");
        assert_eq!(listing(&outputs), before, "{options:?}: no output is written");
        assert_eq!(diagnostics(&outputs), scalars, "{options:?}: nor any scalars");
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a run stopped by `time.end` one float before an output time, at 0.3 or 0.7 with an
// interval of 0.1, whose `3 × 0.1` is 0.30000000000000004 and `7 × 0.1` 0.7000000000000001,
// goes on from its own last output. The restart leaves the checkpoint as it is, writes from the
// output after it, and reaches each later output at the uninterrupted run's time and with its
// step count, and two restarts from it agree bit for bit. The values are not compared with the
// uninterrupted run's: that run never stops at 0.3, and the two differ by rounding. A restart
// into another directory whose end time is the output time one float later writes the end
// time's output there, under the checkpoint's own number, and stops.
#[test]
fn a_run_stopped_off_the_output_times_goes_on_from_its_own_output() {
    let directory = scratch("off-times");
    let whole = directory.join("whole");
    let path = configuration(&directory, &whole);
    succeeds(&["run", &path, "--set", "time.end=1.0"]);
    for (stop, number) in [("0.3", 3_u32), ("0.7", 7)] {
        let stopped = directory.join(format!("stopped-{stop}"));
        let again = directory.join(format!("again-{stop}"));
        let stopped_set = format!("run.directory=\"{}\"", stopped.display());
        let end_set = format!("time.end={stop}");
        succeeds(&["run", &path, "--set", &stopped_set, "--set", &end_set]);
        let checkpoint = output_path(&stopped, number);
        let written = checkpoint_files(&checkpoint);
        let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
        succeeds(&["restart", checkpoint_path, "--set", "time.end=1.0"]);
        let after = checkpoint_files(&checkpoint);
        assert_eq!(after, written, "{stop}: the checkpoint is left as it is");
        for later in number + 1..=10 {
            let (ours, theirs) = (output_read(&stopped, later), output_read(&whole, later));
            let (time, time_whole) =
                (ours.index.moment.time.to_bits(), theirs.index.moment.time.to_bits());
            assert_eq!(time, time_whole, "{stop}: output {later} is at the same time");
            assert_eq!(
                ours.index.moment.steps, theirs.index.moment.steps,
                "{stop}: output {later}'s steps"
            );
        }
        let again_set = format!("run.directory=\"{}\"", again.display());
        succeeds(&["restart", checkpoint_path, "--set", "time.end=1.0", "--set", &again_set]);
        assert!(!output_path(&again, number).exists(), "{stop}: the checkpoint is not written");
        outputs_match(&stopped, &again, number + 1..11);
        let next = output_read(&whole, number).index.moment.time;
        let stopped_at: f64 = stop.parse().expect("the stop is a time");
        assert_eq!(next.to_bits(), stopped_at.next_up().to_bits(), "{stop}: one float later");
        let edge = directory.join(format!("edge-{stop}"));
        let edge_set = format!("run.directory=\"{}\"", edge.display());
        let next_set = format!("time.end={next}");
        succeeds(&["restart", checkpoint_path, "--set", &next_set, "--set", &edge_set]);
        let reached = output_read(&edge, number).index.moment.time;
        assert_eq!(reached.to_bits(), next.to_bits(), "{stop}: the end one float later");
        assert!(!output_path(&edge, number + 1).exists(), "{stop}: the end time's output is last");
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a run stopped between output times, at 0.25 with an interval of 0.1, goes on to every
// later output time of the schedule, as the uninterrupted run does: its first output is 3, at
// `3 × 0.1`, and each output from 3 to 10 has the uninterrupted run's time and step count. Its
// checkpoint is output 3 too, at 0.25, so a restart into the run's own directory, which would
// replace it, is refused before anything is written and leaves the checkpoint's bytes as they
// were, and a restart from a copy of it there agrees bit for bit with one into another
// directory. From the stopped run's output 2, a state that the uninterrupted run passes
// through, the restart is bitwise that run's.
#[test]
fn a_run_stopped_between_output_times_stops_at_each_later_one() {
    let directory = scratch("between-times");
    let whole = directory.join("whole");
    let path = configuration(&directory, &whole);
    succeeds(&["run", &path, "--set", "time.end=1.0"]);
    let stopped = directory.join("stopped");
    let stopped_set = format!("run.directory=\"{}\"", stopped.display());
    succeeds(&["run", &path, "--set", &stopped_set, "--set", "time.end=0.25"]);
    let checkpoint = output_path(&stopped, 3);
    assert_eq!(output_read(&stopped, 3).index.moment.time.to_bits(), 0.25_f64.to_bits(), "at 0.25");
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let (before, diagnostics_before) = (listing(&stopped), diagnostics(&stopped));
    let written = checkpoint_files(&checkpoint);
    let (status, _, errors) = command(&["restart", checkpoint_path, "--set", "time.end=1.0"]);
    assert_eq!(status, Status::Failure, "a restart that would replace its checkpoint");
    assert!(errors.starts_with(&format!("ERROR {checkpoint_path}: ")), "{errors}");
    let refusal = "at the next output time 3.0000000000000004e-1 after the checkpoint's 2.5e-1, \
                   would replace the checkpoint; restart from a copy of it, which keeps the \
                   checkpoint's bits while the restart replaces that output";
    assert!(errors.contains(refusal), "{errors}");
    assert_eq!(listing(&stopped), before, "nothing is written");
    let after = checkpoint_files(&checkpoint);
    assert_eq!(after, written, "the checkpoint is left as it is");
    assert_eq!(diagnostics(&stopped), diagnostics_before, "the diagnostics stay as they were");
    let again = directory.join("again");
    let again_set = format!("run.directory=\"{}\"", again.display());
    succeeds(&["restart", checkpoint_path, "--set", "time.end=1.0", "--set", &again_set]);
    for number in 3..=10 {
        let (ours, theirs) = (output_read(&again, number), output_read(&whole, number));
        let (time, time_whole) =
            (ours.index.moment.time.to_bits(), theirs.index.moment.time.to_bits());
        assert_eq!(time, time_whole, "output {number} is at the uninterrupted run's time");
        assert_eq!(ours.index.moment.steps, theirs.index.moment.steps, "output {number}'s steps");
    }
    let copy = directory.join("copy.ndf");
    checkpoint_put(&copy, &written);
    succeeds(&["restart", copy.to_str().expect("the path is UTF-8"), "--set", "time.end=1.0"]);
    outputs_match(&again, &stopped, 3..11);
    let middle = output_path(&stopped, 2);
    let third = directory.join("third");
    let third_set = format!("run.directory=\"{}\"", third.display());
    let middle_path = middle.to_str().expect("the path is UTF-8");
    succeeds(&["restart", middle_path, "--set", "time.end=1.0", "--set", &third_set]);
    outputs_match(&whole, &third, 3..11);
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a restart whose first output's path cannot be resolved, because the output directory
// it is given is an existing file whose name holds a line break, is refused as one `ERROR`
// line that shows the line break escaped, and leaves the file as it is.
#[test]
fn a_path_with_a_line_break_is_refused_on_one_line() {
    let directory = scratch("line-break");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let file = directory.join("a\nb");
    fs::write(&file, "not a directory").expect("the file is written");
    let checkpoint = output_path(&outputs, 2);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let directory_set = format!("run.directory=\"{}\\nb\"", directory.join("a").display());
    let arguments = ["restart", checkpoint_path, "--set", "time.end=0.5", "--set", &directory_set];
    let (status, _, errors) = command(&arguments);
    assert_eq!(status, Status::Failure, "an output directory that is a file is refused");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    assert!(errors.starts_with("ERROR "), "{errors}");
    assert!(errors.contains("a\\nb/restart/000003.ndf: "), "the line break is escaped: {errors}");
    let kept = fs::read_to_string(&file).expect("the file can be read");
    assert_eq!(kept, "not a directory", "the file is left as it is");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a checkpoint whose own path holds a line break and a carriage return is refused, when
// its build differs, as one `ERROR` line that shows both escaped, as the command line shows a
// path; one there whose index is not text of an output is refused the same way.
#[test]
fn a_checkpoint_path_with_control_characters_is_shown_escaped() {
    let directory = scratch("control-characters");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let checkpoint = directory.join("a\n\rb.ndf");
    checkpoint_put(&checkpoint, &checkpoint_files(&output_path(&outputs, 2)));
    index_edit(&checkpoint, "rustc");
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let shown = format!("ERROR {}/a\\n\\rb.ndf", directory.display());
    let refused = |named: &str| {
        let (status, report, errors) =
            command(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "{named}: refused");
        assert!(errors.starts_with(&shown), "{named}: the path is escaped: {errors}");
        assert!(errors.contains(named), "{named}: the refusal says why: {errors}");
        assert_eq!(errors.lines().count(), 1, "{named}: one line: {errors}");
        assert!(!errors.contains('\r'), "{named}: no carriage return: {errors}");
    };
    refused(" rustc is \"");
    fs::write(checkpoint.join("index.toml"), "not an output").expect("the file is written");
    refused("index.toml");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

/// What [`damaged_index_refused`] puts in an index: in a string, a line break, as TOML escapes it,
/// and a text-direction override. A table's header has no escapes: there, the `\n` is a
/// backslash and an `n`.
const DAMAGE: &str = "a\\nb\u{202e}";

/// [`DAMAGE`] as an error shows it: with the string's line break and the override escaped, or with
/// the header's backslash as written.
const DAMAGE_SHOWN: &str = "a\\nb\\u{202e}";

/// Puts [`DAMAGE`] after the first `before` in the index of a checkpoint, and asserts that a
/// restart from it is refused as one `ERROR` line that names the checkpoint and holds `quoting`
/// with [`DAMAGE_SHOWN`] after it. `test` names the scratch directory.
fn damaged_index_refused(test: &str, before: &str, quoting: &str) {
    assert!(!before.is_empty(), "the damage has a place in the index");
    let directory = scratch(test);
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let checkpoint = output_path(&outputs, 2);
    text_replace(&checkpoint.join("index.toml"), before, &format!("{before}{DAMAGE}"));
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let (status, report, errors) = command(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    assert_eq!((status, report.as_str()), (Status::Failure, ""), "the restart is refused");
    assert!(errors.starts_with(&format!("ERROR {checkpoint_path}")), "{errors}");
    assert!(errors.contains(&format!("{quoting}{DAMAGE_SHOWN}")), "as an error shows it: {errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    assert!(!errors.contains('\u{202e}'), "no text-direction override: {errors}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: an output's kind that holds a line break and U+202E is refused with both escaped.
#[test]
fn a_damaged_output_kind_is_shown_escaped() {
    damaged_index_refused("damaged-kind", "\nkind = \"", "the output is of kind `");
}

// Goal: an output's name that holds a line break and U+202E, which no output of the checkpoint's
// configuration has, is refused with both escaped.
#[test]
fn a_damaged_output_name_is_shown_escaped() {
    let before = "[output]\nname = \"";
    damaged_index_refused("damaged-name", before, "has no checkpoint output `");
}

// Goal: a `rustc` that holds a line break and U+202E is refused with both escaped.
#[test]
fn a_damaged_rustc_is_shown_escaped() {
    damaged_index_refused("damaged-rustc", "\nrustc = \"", " rustc is \"");
}

// Goal: a `cargo_lock` that holds a line break and U+202E is refused with both escaped.
#[test]
fn a_damaged_cargo_lock_is_shown_escaped() {
    damaged_index_refused("damaged-cargo-lock", "\ncargo_lock = \"", " cargo_lock is \"");
}

// Goal: a `combination` that holds a line break and U+202E is refused with both escaped.
#[test]
fn a_damaged_combination_is_shown_escaped() {
    damaged_index_refused("damaged-combination", "\ncombination = \"", " combination is \"");
}

// Goal: a `different_build` that holds a line break and U+202E is refused with both escaped.
#[test]
fn a_damaged_different_build_is_shown_escaped() {
    let before = "\ndifferent_build = \"";
    damaged_index_refused("damaged-different-build", before, "different_build names `");
}

// Goal: a variable's name that holds a backslash and U+202E is refused with U+202E escaped. The
// parser refuses it, as no bare key, so no message about a variable can quote such a name.
#[test]
fn a_damaged_variable_name_is_shown_escaped() {
    damaged_index_refused("damaged-variable", "\n[variable.", "variable.");
}

// Goal: a checkpoint whose build differs in a field that affects bits (the results version,
// the rustc version, the Cargo.lock hash or the combination) is refused, as one `ERROR` line
// that names the field and the option, before anything is written; one that differs only in
// the commit or the target is restarted (ADR-0041, point 7).
#[test]
fn a_different_build_is_refused() {
    let directory = scratch("refused");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let checkpoint = output_path(&outputs, 2);
    let original = checkpoint_files(&checkpoint);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let before = listing(&outputs);
    let diagnostics_before = fs::read(outputs.join("log.jsonl")).expect("diagnostics");
    for key in ["results_version", "rustc", "cargo_lock", "combination"] {
        checkpoint_put(&checkpoint, &original);
        index_edit(&checkpoint, key);
        let (status, report, errors) =
            command(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "{key}: refused");
        assert!(errors.starts_with(&format!("ERROR {checkpoint_path}: ")), "{key}: {errors}");
        assert!(errors.contains(&format!(" {key} is \"")), "{key}: names the field: {errors}");
        assert!(errors.contains("--allow-different-build"), "{key}: names the option: {errors}");
        assert_eq!(errors.lines().count(), 1, "{key}: one line: {errors}");
        assert_eq!(listing(&outputs), before, "{key}: no output is written");
    }
    let unchanged = fs::read(outputs.join("log.jsonl")).expect("diagnostics");
    assert_eq!(unchanged, diagnostics_before, "a refused restart appends nothing");

    checkpoint_put(&checkpoint, &original);
    index_edit(&checkpoint, "commit");
    index_edit(&checkpoint, "target");
    succeeds(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    assert!(output_path(&outputs, OUTPUTS - 1).exists(), "the restart ran to the end");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: `--allow-different-build` restarts from a checkpoint of a different build, and every
// output of the restarted run names the field in its `different_build`, which a later restart
// by the same build keeps; the outputs before the restart name none.
#[test]
fn allow_different_build_is_recorded() {
    let directory = scratch("allowed");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let checkpoint = output_path(&outputs, 2);
    index_edit(&checkpoint, "rustc");
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let arguments =
        ["restart", checkpoint_path, "--allow-different-build", "--set", "time.end=0.3"];
    let report = reported(&arguments);
    assert!(report.ends_with("; the outputs record a different build in rustc\n"), "{report}");
    assert_eq!(
        &*output_read(&outputs, 3).index.description.build.different_build,
        "rustc",
        "recorded"
    );
    for number in 0..3 {
        let before = output_read(&outputs, number);
        assert_eq!(
            &*before.index.description.build.different_build, "",
            "output {number} names none"
        );
    }

    let later = output_path(&outputs, 3);
    let later_path = later.to_str().expect("the path is UTF-8");
    succeeds(&["restart", later_path, "--set", "time.end=0.5"]);
    for number in 4..OUTPUTS {
        let after = output_read(&outputs, number);
        assert_eq!(
            &*after.index.description.build.different_build, "rustc",
            "output {number} keeps it"
        );
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a restart that has nothing to run, from a checkpoint at the end time, and one whose
// `--set` changes what the run computes (the mesh, the Courant number, the speed, the output
// interval, whose output times shorten steps) are each
// refused as one `ERROR` line that names the checkpoint and the fix, and write no output, nor
// change the diagnostics. A file that is not an output is refused by the reader, and a
// diagnostics file with a line that is not one of diagnostics by the restart.
#[test]
fn a_checkpoint_that_the_configuration_does_not_fit_is_refused() {
    let directory = scratch("misfit");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let before = listing(&outputs);
    let checkpoint = output_path(&outputs, 2);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let diagnostics_before = diagnostics(&outputs);
    let cases: [(&[&str], &str); 6] = [
        (&[], "not before time.end = 2e-1"),
        (
            &["--set", "output.restart.time_interval=0.05"],
            "--set of output.restart.time_interval would",
        ),
        (&["--set", "time.end=0.5", "--set", "mesh.cells_x=16"], "--set of mesh.cells_x would"),
        (&["--set", "time.courant=0.5", "--set", "time.end=0.5"], "--set of time.courant would"),
        (
            &["--set", "advection.speed=2.0"],
            "set only time.end, memory.budget_bytes, run.directory or output.<name>.step_interval",
        ),
        (&["--set", "time.end=0.1"], "set a later end time with --set time.end=<time>"),
    ];
    for (overrides, problem) in cases {
        let arguments: Vec<&str> =
            ["restart", checkpoint_path].iter().chain(overrides).copied().collect();
        let (status, _, errors) = command(&arguments);
        assert_eq!(status, Status::Failure, "{overrides:?}: refused");
        assert!(errors.starts_with(&format!("ERROR {checkpoint_path}: ")), "{errors}");
        assert!(errors.contains(problem), "{overrides:?}: {errors}");
        assert_eq!(errors.lines().count(), 1, "one line: {errors}");
        assert_eq!(listing(&outputs), before, "{overrides:?}: no output is written");
    }
    assert_eq!(diagnostics(&outputs), diagnostics_before, "the diagnostics stay as they were");
    let (status, _, errors) = command(&["restart", &path]);
    assert_eq!(status, Status::Failure, "a configuration is not a checkpoint");
    assert!(errors.starts_with(&format!("ERROR {path}")), "it names the file: {errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    fs::write(outputs.join("log.jsonl"), "not a line\n").expect("the file is written");
    let (status_damaged, _, damaged) =
        command(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    assert_eq!(status_damaged, Status::Failure, "a damaged diagnostics file is refused");
    assert!(damaged.contains("line 1 is not a line of diagnostics"), "{damaged}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a step that fails ends the run with its error as one `ERROR` line and a failing
// status, not a panic. Under [`Scaled`], a checkpoint whose data are all zeros is finite, so
// the restart takes it, but it has no signal speed, so its first step has no time step.
#[test]
fn a_step_that_fails_ends_the_restart_with_its_error() {
    let directory = scratch("step-fails");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    let (ran, _, ran_errors) = command_of(ScaledStep, &["run", &path, "--set", "time.end=0.2"]);
    assert_eq!((ran, ran_errors.as_str()), (Status::Success, ""), "the run succeeds");
    let checkpoint = output_path(&outputs, 1);
    let records = checkpoint.join("data-000");
    let length = fs::read(&records).expect("the records can be read").len();
    assert!(length > 0, "the checkpoint holds values");
    fs::write(&records, vec![0_u8; length]).expect("the records can be written");

    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let arguments = ["restart", checkpoint_path, "--set", "time.end=0.3"];
    let (status, report, errors) = command_of(ScaledStep, &arguments);
    assert_eq!((status, report.as_str()), (Status::Failure, ""), "the restart fails: {errors}");
    let first = "ERROR step 8: the largest signal speed is zero";
    assert!(errors.starts_with(first), "the first step's error, at step 8: {errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a restart refuses, as one `ERROR` line that says why, before it writes an output or
// changes the diagnostics: a `--set` of a key that the schema does not hold, a memory budget
// that `Solver::init` refuses, a step interval of 0, a checkpoint whose recorded
// configuration does not parse, one whose recorded schedule is refused, and one whose blocks
// are not those its configuration makes. A restart of the same build reports no different
// build, and the outputs record the one block as starting at the domain's first cell.
#[test]
fn a_restart_refuses_each_part_that_does_not_hold() {
    let directory = scratch("parts");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let before = listing(&outputs);
    let diagnostics_before = diagnostics(&outputs);
    let checkpoint = output_path(&outputs, 2);
    let table = fs::read(checkpoint.join("blocks")).expect("the block table can be read");
    let first = BlockKey::new(0, [0; 3]).bits().to_le_bytes();
    assert_eq!(table.get(8..16), Some(&first[..]), "the block starts at the domain's start");
    assert_eq!(table.len(), 8 + 32, "it is the only one");
    let original = checkpoint_files(&checkpoint);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    // A `--set` that leaves the budget as the configuration has it, for the edited checkpoints.
    let kept = "memory.budget_bytes=1048576";
    let cases = [
        ("mesh.cells_q=4", None, "`mesh.cells_q` is not a key"),
        ("memory.budget_bytes=1", None, "memory.budget_bytes = 1 does not hold one block"),
        ("output.log.step_interval=0", None, "output.log.step_interval = 0 is outside 1 to"),
        (kept, Some(("[advection]", "[advectiox]")), "advectiox"),
        (kept, Some(("step_interval = 3", "step_interval = 0")), "is damaged"),
        (kept, Some(("cells_x = 32", "cells_x = 16")), "holds 1 block of 32×1×1 cells"),
    ];
    for (set, edit, problem) in cases {
        checkpoint_put(&checkpoint, &original);
        if let Some((from, into)) = edit {
            text_replace(&checkpoint.join("configuration.toml"), from, into);
        }
        let arguments = ["restart", checkpoint_path, "--set", "time.end=0.5", "--set", set];
        let (status, report, errors) = command(&arguments);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "{set}, {edit:?}: refused");
        assert!(errors.starts_with("ERROR "), "{set}, {edit:?}: {errors}");
        assert!(errors.contains(problem), "{set}, {edit:?}: {errors}");
        assert_eq!(errors.lines().count(), 1, "one line: {errors}");
        assert_eq!(listing(&outputs), before, "{set}, {edit:?}: no output is written");
    }
    assert_eq!(diagnostics(&outputs), diagnostics_before, "the diagnostics stay as they were");

    checkpoint_put(&checkpoint, &original);
    let report = reported(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    let end = format!("; outputs in {}\n", outputs.display());
    assert!(report.ends_with(&end), "no different build is reported: {report}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a restart refuses a diagnostics file that is not text, as one `ERROR` line that names
// the file and says why, and leaves the file as it was. Read as empty, it would be cut.
#[test]
fn a_diagnostics_file_that_is_not_text_is_refused() {
    let directory = scratch("reopen");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let file = outputs.join("log.jsonl");
    let named = format!("ERROR {}: ", file.display());
    let checkpoint = output_path(&outputs, 2);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let arguments = ["restart", checkpoint_path, "--set", "time.end=0.5"];
    let not_text = [0xFF, b'\n'];
    fs::write(&file, not_text).expect("the file is written");
    let (status, _, errors) = command(&arguments);
    assert_eq!(status, Status::Failure, "a file that is not UTF-8 is refused");
    assert!(errors.starts_with(&named), "{errors}");
    let fix = "valid UTF-8: check that the directory is readable and writable";
    assert!(errors.contains(fix), "{errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    assert_eq!(fs::read(&file).expect("the file can be read"), not_text, "the file stays");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

/// Sets the step count of the checkpoint at `path` to `steps`.
fn steps_set(path: &Path, steps: u32) {
    let before = output::read(path).expect("the checkpoint reads back").index.moment;
    assert_ne!(before.steps, u64::from(steps), "the step count changes");
    let [from, into] = [before.steps, u64::from(steps)].map(|count| format!("\nsteps = {count}\n"));
    text_replace(&path.join("index.toml"), &from, &into);
    let after = output::read(path).expect("the checkpoint reads back").index.moment;
    assert_eq!(after.steps, u64::from(steps), "the checkpoint has the new step count");
}

// Goal: a run that reaches u32::MAX steps, the most a run takes, stops with one `ERROR` line
// that names the time it could not reach, after writing the output that its last step reached.
// Restarted from the output at 0.2 with a step count as far below the limit as the steps from
// 0.2 to 0.3, it reaches the output at 0.3 on its last step and cannot go on to 0.4.
#[test]
fn a_run_stops_at_the_most_steps() {
    let directory = scratch("steps-max");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path]);
    let third = output_read(&outputs, 3).index.moment;
    let between = third.steps - output_read(&outputs, 2).index.moment.steps;
    let below = u32::try_from(between).expect("a few steps");
    let checkpoint = output_path(&outputs, 2);
    steps_set(&checkpoint, u32::MAX - below);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let (status, report, errors) = command(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    assert_eq!((status, report.as_str()), (Status::Failure, ""), "the run stops: {errors}");
    let stopped = format!("ERROR the run took {} steps, the most a run may take, ", u32::MAX);
    assert!(errors.starts_with(&stopped), "{errors}");
    assert!(errors.contains(" before time 4e-1; "), "the time it could not reach: {errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    let reached = output_read(&outputs, 3).index.moment;
    assert_eq!(reached.steps, u64::from(u32::MAX), "the output at 0.3 is at the last step");
    assert_eq!(reached.time.to_bits(), third.time.to_bits(), "the output at 0.3 is written");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a restart from the output at time 0 with `time.end` the least positive float, where
// output 0 folds into the end time, writes output 0 at the end time in one step, as a fresh run
// to that end time does, bit for bit; a restart that panicked or refused on a first output
// numbered 0 fails.
#[test]
fn a_restart_to_the_least_end_time_writes_output_0_at_it() {
    let directory = scratch("least-end");
    let (outputs, fresh, resumed) =
        (directory.join("outputs"), directory.join("fresh"), directory.join("resumed"));
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path]);
    let fresh_set = format!("run.directory=\"{}\"", fresh.display());
    succeeds(&["run", &path, "--set", &fresh_set, "--set", "time.end=5e-324"]);
    let checkpoint = output_path(&outputs, 0);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let resumed_set = format!("run.directory=\"{}\"", resumed.display());
    let arguments = ["restart", checkpoint_path, "--set", "time.end=5e-324", "--set", &resumed_set];
    let report = reported(&arguments);
    assert!(report.contains(": restarted at time 0e0 after 0 steps"), "{report}");
    assert!(report.contains("reached time 5e-324 in 1 steps"), "{report}");
    assert_eq!(
        output_read(&resumed, 0).index.moment.time.to_bits(),
        1,
        "output 0 is at the end time"
    );
    assert!(!output_path(&resumed, 1).exists(), "no output follows the end time's");
    outputs_match(&fresh, &resumed, 0..1);
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

/// The keys of [`SCHEMA`] and of the scheme, for [`StepWith`].
const COMPILED_SCHEMA: [Key; 13] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_OUTPUTS,
    KEY_SPEED,
    KEY_RECONSTRUCTION,
    KEY_RIEMANN_SOLVER,
    KEY_INTEGRATOR,
];

/// [`Step`] with the combination `C`, one of [`Steps`].
#[derive(Debug)]
struct StepWith<C>(PhantomData<C>);

impl<C: Combination<System = Advection>> Problem for StepWith<C> {
    type Combination = C;
    type Settings = ();

    const NAME: &'static str = "step";
    const SCHEMA: &'static [Key] = &COMPILED_SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        Step.parameters(config)
    }

    fn initial_conditions(
        &self,
        parameters: &AdvectionParameters,
        settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        let ghosts = block.layout().shape().extents().row.ghosts;
        let width = <C::Reconstruction as Reconstruction>::GHOST_WIDTH;
        assert_eq!(ghosts, width, "the block has the ghost cells of the chosen reconstruction");
        Step.initial_conditions(parameters, settings, block);
    }
}

/// The combinations of which the test configuration chooses one: M0's first, then PLM with the
/// minmod limiter, HLLE and SSP-RK3.
#[derive(Debug)]
struct Steps;

impl Compiled for Steps {
    const SCHEMA: &'static [Key] = &COMPILED_SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        offer.offer(StepWith::<AdvectionDonorCellLlf>(PhantomData));
        offer.offer(StepWith::<AdvectionPlmMinmodHlleSspRk3>(PhantomData));
    }
}

/// Runs `arguments` in process with the combinations of [`Steps`], and returns the status,
/// stdout and stderr.
fn command_compiled(arguments: &[&str]) -> (Status, String, String) {
    let mut report = Vec::new();
    let mut errors = Vec::new();
    let status = execute_compiled(
        Steps,
        arguments,
        Outlets { report: &mut report, errors: &mut errors, disk: FileSystem },
    );
    assert_eq!(status == Status::Failure, !errors.is_empty(), "a failure writes an error");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the streams are UTF-8");
    assert!(errors.is_empty() || report.is_empty(), "a command that fails reports nothing");
    (status, text(report), text(errors))
}

// Goal: a restart runs the combination that the `scheme` keys of its checkpoint's
// configuration chose, not the binary's first: from a checkpoint of PLM with the minmod
// limiter, HLLE and SSP-RK3, the restarted run gives the uninterrupted run's bits and
// diagnostics, and each output names that combination. A `--set` of a `scheme` key on restart
// would change the bits, and is refused before anything is written; the binary that compiles
// M0's combination alone refuses the checkpoint as one of another combination.
#[test]
fn a_restart_runs_the_checkpoints_combination() {
    let directory = scratch("combination");
    let (whole, stopped) = (directory.join("whole"), directory.join("stopped"));
    let path = configuration(&directory, &whole);
    let text = fs::read_to_string(&path).expect("the configuration is written");
    let scheme = "\n[scheme]\nreconstruction = \"PLM minmod\"\nriemann_solver = \"HLLE\"\n\
                  integrator = \"SSP-RK3\"\n";
    fs::write(&path, text + scheme).expect("the scheme is added");
    let succeeds_compiled = |arguments: &[&str]| {
        let (status, _, errors) = command_compiled(arguments);
        assert_eq!((status, errors.as_str()), (Status::Success, ""), "{arguments:?} succeeds");
    };
    succeeds_compiled(&["run", &path]);
    let stopped_set = format!("run.directory=\"{}\"", stopped.display());
    succeeds_compiled(&["run", &path, "--set", &stopped_set, "--set", "time.end=0.2"]);
    let checkpoint = output_path(&stopped, 2);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    // M0's reconstruction is compiled, and SSP-RK2 is not with PLM minmod and HLLE here: the
    // restart refuses both as a change of what it computes.
    for (key, value) in [("scheme.reconstruction", "donor cell"), ("scheme.integrator", "SSP-RK2")]
    {
        let set = format!("{key}=\"{value}\"");
        let arguments = ["restart", checkpoint_path, "--set", &set, "--set", "time.end=0.5"];
        let (status, report, errors) = command_compiled(&arguments);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "{set} is refused");
        let refusal = format!(
            "ERROR {checkpoint_path}: --set of {key} would change what the restart computes"
        );
        assert!(errors.starts_with(&refusal), "{set}: {errors}");
        assert_eq!(errors.lines().count(), 1, "{set}: one line: {errors}");
    }
    assert!(!output_path(&stopped, 3).exists(), "a refused restart writes nothing");

    succeeds_compiled(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    outputs_match(&whole, &stopped, 0..OUTPUTS);
    assert_eq!(diagnostics(&stopped), diagnostics(&whole), "the uninterrupted run's diagnostics");
    let combination = type_name::<AdvectionPlmMinmodHlleSspRk3>();
    for number in 0..OUTPUTS {
        let build = output_read(&stopped, number).index.description.build;
        assert_eq!(&*build.combination, combination, "output {number} names the combination");
    }
    let (status, _, errors) = command(&["restart", checkpoint_path]);
    assert_eq!(status, Status::Failure, "M0's binary refuses another combination's checkpoint");
    assert!(errors.contains(" combination is \""), "it names the field: {errors}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a checkpoint whose configuration lacks the `scheme` keys, as M0's binary and every
// build from before the keys wrote them, is refused by a binary that chooses its combination,
// with one `ERROR` line that says the checkpoint is from before the keys and to rerun the
// problem, not one that asks to add a key to the checkpoint; nothing is written.
#[test]
fn a_checkpoint_without_the_scheme_keys_is_refused_with_how_to_regenerate_it() {
    let directory = scratch("before-scheme");
    let outputs = directory.join("outputs");
    let path = configuration(&directory, &outputs);
    succeeds(&["run", &path, "--set", "time.end=0.2"]);
    let checkpoint = output_path(&outputs, 2);
    let checkpoint_path = checkpoint.to_str().expect("the path is UTF-8");
    let (status, report, errors) =
        command_compiled(&["restart", checkpoint_path, "--set", "time.end=0.5"]);
    assert_eq!((status, report.as_str()), (Status::Failure, ""), "the restart is refused");
    let refusal = format!(
        "ERROR {checkpoint_path}: the checkpoint was written by a build from before the \
         `scheme` keys chose the combination, so its configuration lacks them, and a restart \
         cannot add them; rerun the problem from its configuration file with the `scheme` keys \
         to regenerate the checkpoint\n"
    );
    assert_eq!(errors, refusal, "it says why and how to regenerate the checkpoint");
    assert!(!output_path(&outputs, 3).exists(), "a refused restart writes nothing");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}
