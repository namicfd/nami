//! The commands `run` and `check`, driven in process through `solver::cli::execute` with the
//! problems of this file: linear advection of a step along x, and of one along y or z; and
//! through `solver::cli::execute_compiled` with the step under combinations that the
//! configuration chooses. `execute` and `solver::cli::command_line` refuse a problem run alone
//! whose schema lists the keys that choose a combination.

use core::any::type_name;
use core::marker::PhantomData;
use core::ops::Deref;
use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use base::index::CellIndex;
use base::rows::{AxisExtent, RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use kernels::reconstruct::Reconstruction;
use mesh::block::BlockMut;
use ndf::toml::Value;
use solver::cli::{
    Compiled, FileSystem, KEY_INTEGRATOR, KEY_OUTPUTS, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER,
    Offer, Outlets, Run, Status, command_line, execute, execute_compiled,
};
use solver::config::{Config, Input, Key, Kind};
use solver::output::{self, Output};
use solver::problem::{
    AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2, AdvectionPlmMcHlleSspRk3, Combination, Problem,
};
use solver::time_loop::{
    InitError, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT,
    KEY_END, KEY_RUN_DIRECTORY,
};

/// The advection speed: along x for [`Step`], along every axis for [`Transverse`].
const KEY_SPEED: Key = Key {
    name: "advection.speed",
    kind: Kind::Speed,
    meaning: "the advection speed",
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

/// The cells along x of the test configurations, and along y or z for [`Transverse`].
const CELLS: u32 = 16;

/// How far a conservation total of a step, of [`Step`] or [`Transverse`], may be from its mass,
/// 1/2: about 90 ulps of 1/2.
/// The update conserves the mass in exact arithmetic; rounding in each step, and the
/// one rounding of the exact sum of the averages, move it by a few ulps.
const MASS_TOLERANCE: f64 = 1.0e-14;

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
        assert!(speed > 0.0, "the test configurations move the step along +x: {speed}");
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
        assert_eq!(extents.row.interior.value(), CELLS, "the configurations set {CELLS} cells");
        let cells = row.get_mut(ghosts..ghosts + interior).expect("the interior is in the row");
        for (number, cell) in cells.iter_mut().enumerate() {
            *cell = if 2 * number < interior { 1.0 } else { 0.0 };
        }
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
    let directory = env::temp_dir().join(format!("nami-commands-{}-{test}", process::id()));
    if directory.exists() {
        fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
    }
    fs::create_dir_all(&directory).expect("the scratch directory can be created");
    assert!(directory.is_dir(), "the scratch directory exists: {}", directory.display());
    let entries = fs::read_dir(&directory).expect("the scratch directory can be listed");
    assert_eq!(entries.count(), 0, "the scratch directory starts empty");
    Scratch(directory)
}

/// The values that the test configurations vary, as their text.
#[derive(Clone, Copy, Debug)]
struct Values<'text> {
    /// The Courant number.
    courant: &'text str,
    /// The time interval of the checkpoints.
    interval: &'text str,
}

/// A configuration of the problems of this file, with [`CELLS`] cells along x, whose run has the
/// directory `outputs`, with the Courant number of `values`, the checkpoint output `restart` with
/// its interval, and the scalars output `log` every second step.
fn configuration(outputs: &Path, values: Values<'_>) -> String {
    let Values { courant, interval } = values;
    assert!(!courant.is_empty(), "the configuration has a Courant number");
    assert!(outputs.is_absolute(), "the outputs go to a scratch directory: {}", outputs.display());
    format!(
        "[mesh]\ncells_x = {CELLS}\ncells_y = 1\ncells_z = 1\n\
         boundary = \"periodic\"\n\n\
         [time]\ncourant = {courant}\nend = 1.0\n\n\
         [memory]\nbudget_bytes = 1048576\n\n\
         [run]\ndirectory = \"{}\"\n\n\
         [output.restart]\nkind = \"checkpoint\"\ntime_interval = {interval}\n\n\
         [output.log]\nkind = \"scalars\"\nstep_interval = 2\n\n\
         [advection]\nspeed = 1.0\n",
        outputs.display()
    )
}

/// Runs `arguments` in process, and returns the status, stdout and stderr.
fn command(arguments: &[&str]) -> (Status, String, String) {
    let mut report = Vec::new();
    let mut errors = Vec::new();
    let status = execute(
        Step,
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

/// The path of the checkpoint numbered `number` of the output `name` of the run in `outputs`.
fn checkpoint_path(outputs: &Path, name: &str, number: u32) -> PathBuf {
    assert!(!name.is_empty(), "an output has a name");
    let path = outputs.join(name).join(format!("{number:06}.ndf"));
    assert!(path.starts_with(outputs), "the checkpoint lies in the run's directory");
    path
}

/// The checkpoint numbered `number` of the output `restart` of the run in `outputs`, read back.
fn checkpoint_read(outputs: &Path, number: u32) -> Output {
    let path = checkpoint_path(outputs, "restart", number);
    let read = output::read(&path);
    read.unwrap_or_else(|error| panic!("{} reads back: {error}", path.display()))
}

/// The names in `directory`, sorted.
fn listing(directory: &Path) -> Vec<String> {
    let entries = fs::read_dir(directory).expect("the directory can be listed");
    let mut names: Vec<String> = entries
        .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_unstable();
    assert!(!names.is_empty(), "the directory holds the run's files");
    names
}

/// The value of `key` in a line of diagnostics, as its text.
fn field<'line>(line: &'line str, key: &str) -> &'line str {
    let start = line.find(&format!("\"{key}\":")).expect("the line holds the key") + key.len() + 3;
    let rest = line.get(start..).expect("the value follows the key");
    let value = rest.split([',', '}']).next().expect("the value ends at a comma or a brace");
    assert!(!value.is_empty(), "the key {key} has a value in {line}");
    value
}

// Goal: `run` reads the configuration and its `--set`, writes an output at time 0, at each
// multiple of the output interval and at the end time, each with the time, the steps, the
// combination and the resolved configuration in it, and writes a line of diagnostics
// every second step and after the last, whose conservation total stays the step's mass, 1/2.
#[test]
fn run_writes_outputs_and_diagnostics() {
    let directory = scratch("run");
    let outputs = directory.join("outputs");
    let file = directory.join("step.toml");
    fs::write(&file, configuration(&outputs, Values { courant: "0.5", interval: "0.1" }))
        .expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8");
    let (status, report, errors) = command(&["run", path, "--set", "time.end=0.25"]);
    assert_eq!(errors, "", "nothing goes to stderr");
    assert_eq!(status, Status::Success, "the run succeeds");
    assert!(report.starts_with(&format!("{path}: reached time 2.5e-1 in ")), "{report}");
    assert_eq!(report.lines().count(), 1, "the report is one line: {report}");

    let times = [0.0, 0.1, 0.2, 0.25_f64];
    let mut steps_before = None;
    for (number, time) in (0_u32..).zip(&times) {
        let read = checkpoint_read(&outputs, number);
        let moment = read.index.moment;
        assert_eq!(moment.time.to_bits(), time.to_bits(), "output {number} is at {time}");
        assert!(steps_before.is_none_or(|before| moment.steps > before), "steps increase");
        steps_before = Some(moment.steps);
        let combination = &read.index.description.build.combination;
        assert!(combination.contains("AdvectionDonorCellLlf"), "{combination}");
        assert!(read.configuration.contains("end = 0.25\n"), "{}", read.configuration);
    }
    assert!(!checkpoint_path(&outputs, "restart", 4).exists(), "no output follows the end time's");
    let steps_end = steps_before.expect("an output was read");
    assert!(report.ends_with(&format!(" {steps_end} steps; outputs in {}\n", outputs.display())));

    let diagnostics =
        fs::read_to_string(outputs.join("log.jsonl")).expect("the diagnostics file is written");
    let lines: Vec<&str> = diagnostics.lines().collect();
    let expected = steps_end.div_ceil(2);
    assert_eq!(u64::try_from(lines.len()).ok(), Some(expected), "{diagnostics}");
    for (line, step) in lines.iter().zip((2..).step_by(2)) {
        let written: u64 = field(line, "step").parse().expect("the step is an integer");
        assert_eq!(written, step.min(steps_end), "{line}");
        let total: f64 = field(line, "u").parse().expect("the total is a float");
        assert!((total - 0.5).abs() < MASS_TOLERANCE, "the mass of the step stays 1/2: {line}");
    }
    let last = lines.last().expect("a line of diagnostics is written");
    assert_eq!(field(last, "time"), "2.5e-1", "the last line is at the end time: {last}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: an output holds the state that the run reached, the interior cells alone. With
// ν = 1/2 and a = 1, one step of 1/32 moves the step of 1s on the lower half of the 16 cells:
// upwind gives u_i − (u_i − u_{i−1}) / 2, so cells 0 and 8, after the jumps across the wrap
// and in the middle, become 1/2, and the rest keep their value. Every value is exact in binary,
// so the comparison is bitwise; the output at time 0 holds the initial step.
#[test]
fn run_outputs_hold_one_upwind_step() {
    let directory = scratch("one-step");
    let outputs = directory.join("outputs");
    let file = directory.join("step.toml");
    let values = Values { courant: "0.5", interval: "0.03125" };
    fs::write(&file, configuration(&outputs, values)).expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8");
    let (status, _, errors) = command(&["run", path, "--set", "time.end=0.03125"]);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the run succeeds");

    let half = usize::try_from(CELLS.div_euclid(2)).expect("a u32 fits in usize");
    let initial: Vec<f64> = (0..2 * half).map(|cell| if cell < half { 1.0 } else { 0.0 }).collect();
    let mut stepped = initial.clone();
    for cell in [0, half] {
        *stepped.get_mut(cell).expect("the cell is in the row") = 0.5;
    }
    for (number, expected) in [(0, &initial), (1, &stepped)] {
        let written = checkpoint_read(&outputs, number);
        assert_eq!(written.index.moment.steps, u64::from(number), "{number} steps before it");
        assert_eq!(written.blocks.len(), 1, "one block");
        let block = written.blocks.first().expect("one block of values");
        let bits = |cells: &[f64]| cells.iter().map(|value| value.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(block), bits(expected), "output {number}: the interior, and no ghosts");
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: an output that cannot be written ends the run with one `ERROR` line that names it,
// and a failing status, not a panic. A file in the place of the directory that the second output
// is written in lets the run write the first one and step, then fail to create the second.
#[test]
fn run_reports_an_output_it_cannot_write() {
    let directory = scratch("write-fails");
    let outputs = directory.join("outputs");
    let blocked = outputs.join("restart/000001.ndf.partial");
    fs::create_dir_all(outputs.join("restart")).expect("the output's directory is created");
    fs::write(&blocked, "").expect("a file takes the second output's place");
    let file = directory.join("step.toml");
    fs::write(&file, configuration(&outputs, Values { courant: "0.5", interval: "0.1" }))
        .expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8");
    let (status, report, errors) = command(&["run", path, "--set", "time.end=0.25"]);
    assert_eq!((status, report.as_str()), (Status::Failure, ""), "the run fails: {errors}");
    assert!(errors.starts_with("ERROR "), "an error line: {errors}");
    assert!(errors.contains(&blocked.display().to_string()), "it names the output: {errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    assert_eq!(checkpoint_read(&outputs, 0).index.moment.steps, 0, "the first output is written");
    assert!(!checkpoint_path(&outputs, "restart", 2).exists(), "the run stops at the failure");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: `check` refuses a value that only `Solver::init` refuses, a mesh with two active axes
// (the parser takes any cell counts from 1), and one that only the command line reads, an
// output interval of 0 or below, each with one `ERROR` line that names the file, the key and
// why, and it writes nothing: no report, and no output directory.
#[test]
fn check_reports_a_bad_config_without_running() {
    let directory = scratch("check-bad");
    let outputs = directory.join("outputs");
    let file = directory.join("bad.toml");
    let path = file.to_str().expect("the path is UTF-8");
    let cases: [(&str, &[&str], &str, &str); 3] = [
        ("0.25", &["--set", "mesh.cells_y=4"], "mesh.cells_y", "make two axes active"),
        ("0.0", &[], "output.restart.time_interval", "is not positive"),
        ("-0.25", &[], "output.restart.time_interval", "is not positive"),
    ];
    for (interval, overrides, key, reason) in cases {
        fs::write(&file, configuration(&outputs, Values { courant: "0.5", interval }))
            .expect("the configuration is written");
        let arguments: Vec<&str> = ["check", path].iter().chain(overrides).copied().collect();
        let (status, report, errors) = command(&arguments);
        assert_eq!(status, Status::Failure, "check refuses {key}");
        assert_eq!(report, "", "check reports nothing on stdout for {key}");
        assert!(errors.starts_with(&format!("ERROR {path}: ")), "it names the file: {errors}");
        assert!(errors.contains(key), "it names the key: {errors}");
        assert!(errors.contains(reason), "it says why: {errors}");
        assert_eq!(errors.lines().count(), 1, "one line: {errors}");
        assert!(!outputs.exists(), "check creates no output directory");
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a line break in the user's text stays out of the line it is echoed in: a command, a
// configuration's path and an output directory with a line break each give one line, an
// `ERROR` line with a failing status for the first two, and the report of a run for the third,
// with the break escaped as `\n`.
#[test]
fn a_line_break_in_user_text_stays_on_one_line() {
    let directory = scratch("line-break");
    let (status_command, _, errors_command) = command(&["ru\nn", "a.toml"]);
    assert_eq!(status_command, Status::Failure, "an unknown command fails");
    assert!(errors_command.starts_with("ERROR unknown command `ru\\nn`"), "{errors_command}");
    assert_eq!(errors_command.lines().count(), 1, "one line: {errors_command}");

    let missing = directory.join("missing\n.toml");
    let missing_path = missing.to_str().expect("the path is UTF-8");
    let (status_missing, _, errors_missing) = command(&["check", missing_path]);
    assert_eq!(status_missing, Status::Failure, "a missing file fails");
    let escaped = missing_path.replace('\n', "\\n");
    assert!(errors_missing.starts_with(&format!("ERROR {escaped}: ")), "{errors_missing}");
    assert_eq!(errors_missing.lines().count(), 1, "one line: {errors_missing}");

    let file = directory.join("step.toml");
    let outputs = directory.join("outputs");
    let values = Values { courant: "0.5", interval: "0.03125" };
    fs::write(&file, configuration(&outputs, values)).expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8");
    let broken = format!("run.directory=\"{}/out\\nx\"", directory.display());
    let arguments = ["run", path, "--set", "time.end=0.03125", "--set", &broken];
    let (status, report, errors) = command(&arguments);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the run succeeds");
    assert_eq!(report.lines().count(), 1, "the report is one line: {report}");
    assert!(report.ends_with("/out\\nx\n"), "the directory is escaped: {report}");
    assert_eq!(
        checkpoint_read(&directory.join("out\nx"), 1).blocks.len(),
        1,
        "outputs are written"
    );
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: `run` refuses a configuration that its parser refuses, one that only `Solver::init`
// refuses, and an output interval that only the command line refuses, each before it creates
// the output directory, with one `ERROR` line that names the `--set` or the file and says why.
#[test]
fn run_reports_a_bad_config_without_running() {
    let directory = scratch("run-bad");
    let outputs = directory.join("outputs");
    let file = directory.join("bad.toml");
    let path = file.to_str().expect("the path is UTF-8");
    let cases: [(&str, &[&str], &str, &str); 3] = [
        ("0.25", &["--set", "mesh.cells_q=4"], "--set mesh.cells_q=4", "not a key"),
        ("0.25", &["--set", "mesh.cells_y=4"], path, "make two axes active"),
        ("0.0", &[], path, "output.restart.time_interval = 0 is not positive"),
    ];
    for (interval, overrides, named, reason) in cases {
        fs::write(&file, configuration(&outputs, Values { courant: "0.5", interval }))
            .expect("the configuration is written");
        let arguments: Vec<&str> = ["run", path].iter().chain(overrides).copied().collect();
        let (status, report, errors) = command(&arguments);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "run refuses: {reason}");
        assert!(errors.starts_with(&format!("ERROR {named}: ")), "it names {named}: {errors}");
        assert!(errors.contains(reason), "it says why: {errors}");
        assert_eq!(errors.lines().count(), 1, "one line: {errors}");
        assert!(!outputs.exists(), "run creates no output directory before it runs");
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: an output directory that cannot be created, because a file has its name, and a
// diagnostics file that cannot be created, because a directory has its name, each end the
// run before its first step with one `ERROR` line that names the path and says what to check.
#[test]
fn run_reports_a_directory_or_diagnostics_it_cannot_create() {
    let directory = scratch("create-fails");
    let file = directory.join("step.toml");
    let path = file.to_str().expect("the path is UTF-8");
    let as_file = directory.join("taken");
    fs::write(&as_file, "").expect("a file takes the output directory's name");
    let with_directory = directory.join("outputs");
    let diagnostics = with_directory.join("log.jsonl");
    fs::create_dir_all(&diagnostics).expect("a directory takes the diagnostics' name");
    let cases = [
        (&as_file, as_file.clone(), "check that the directory can be created"),
        (&with_directory, diagnostics.clone(), "check that the directory is writable"),
    ];
    for (outputs, named, fix) in cases {
        let values = Values { courant: "0.5", interval: "0.1" };
        fs::write(&file, configuration(outputs, values)).expect("the configuration is written");
        let (status, report, errors) = command(&["run", path]);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "the run fails: {errors}");
        let start = format!("ERROR {}: ", named.display());
        assert!(errors.starts_with(&start), "it names {}: {errors}", named.display());
        assert!(errors.contains(fix), "it says what to check: {errors}");
        assert_eq!(errors.lines().count(), 1, "one line: {errors}");
        assert!(!outputs.join("restart").exists(), "no output is written");
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: `check` of a valid configuration reports it valid on stdout and creates nothing, and
// a missing configuration file is one `ERROR` line that names it.
#[test]
fn check_accepts_a_valid_config_and_writes_nothing() {
    let directory = scratch("check-good");
    let outputs = directory.join("outputs");
    let file = directory.join("good.toml");
    fs::write(&file, configuration(&outputs, Values { courant: "0.5", interval: "0.25" }))
        .expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8");
    let (status, report, errors) = command(&["check", path]);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the configuration is valid");
    assert_eq!(report, format!("{path}: valid\n"), "check says so");
    assert!(!outputs.exists(), "check creates no output directory");

    let missing = directory.join("missing.toml");
    let missing_path = missing.to_str().expect("the path is UTF-8");
    let (status_missing, _, errors_missing) = command(&["run", missing_path]);
    assert_eq!(status_missing, Status::Failure, "a missing file fails");
    assert!(errors_missing.starts_with(&format!("ERROR {missing_path}: ")), "{errors_missing}");
    assert_eq!(errors_missing.lines().count(), 1, "one line: {errors_missing}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

/// Linear advection along every axis of a step along the active axis, y or z: 1 in the lower
/// half of its cells, 0 in the upper, so that it runs along whichever of them the configuration
/// makes active.
#[derive(Debug)]
struct Transverse;

impl Problem for Transverse {
    type Combination = AdvectionDonorCellLlf;
    type Settings = ();

    const NAME: &'static str = "step";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, ()), InitError> {
        let speed = config.float(KEY_SPEED.name);
        assert!(speed > 0.0, "the test configurations move the step forward: {speed}");
        assert!(speed.is_finite(), "the configuration's speed is finite: {speed}");
        Ok((AdvectionParameters { velocity: [speed; 3] }, ()))
    }

    fn initial_conditions(
        &self,
        _parameters: &AdvectionParameters,
        _settings: &(),
        block: &mut BlockMut<'_>,
    ) {
        assert_eq!(block.layout().variables().value(), 1, "advection has one variable");
        let extents = block.layout().shape().extents();
        assert_eq!(extents.row.interior.value(), 1, "the configurations run along y or z");
        let along_y_active = extents.along_y.interior.value() > 1;
        let active = if along_y_active { extents.along_y } else { extents.along_z };
        let (ghosts, interior) = (active.ghosts.value(), active.interior.value());
        let lower = |cell: u32| cell >= ghosts && 2 * (cell - ghosts) < interior;
        let value_at = |cell_y: u32, cell_z: u32| {
            let cell = if along_y_active { cell_y } else { cell_z };
            if lower(cell) { 1.0 } else { 0.0 }
        };
        let span = |axis: AxisExtent| 0..axis.interior.value() + 2 * axis.ghosts.value();
        let state = block.state_mut();
        for cell_z in span(extents.along_z) {
            for cell_y in span(extents.along_y) {
                let (along_y, along_z) = (CellIndex::new(cell_y), CellIndex::new(cell_z));
                let position = RowPosition { along_y, along_z };
                state.row_mut(VariableIndex::new(0), position).fill(value_at(cell_y, cell_z));
            }
        }
    }
}

// Goal: a run along y and one along z, the other axes of one cell each, move the step: the end
// time's output differs from the initial one, and every line of diagnostics has the step's
// mass, 1/2, for its total, which only the interior cells along y or z sum to.
#[test]
fn a_run_along_y_or_z_moves_the_step_and_keeps_its_mass() {
    let directory = scratch("axes");
    let outputs = directory.join("outputs");
    let file = directory.join("transverse.toml");
    fs::write(&file, configuration(&outputs, Values { courant: "0.5", interval: "0.1" }))
        .expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8");
    let values = |number: u32| -> Vec<u64> {
        let blocks = checkpoint_read(&outputs, number).blocks;
        blocks.iter().flat_map(|block| block.iter()).map(|value| value.to_bits()).collect()
    };
    for active in [format!("mesh.cells_y={CELLS}"), format!("mesh.cells_z={CELLS}")] {
        let arguments =
            ["run", path, "--set", "mesh.cells_x=1", "--set", &active, "--set", "time.end=0.25"];
        let (mut report, mut errors) = (Vec::new(), Vec::new());
        let status = execute(
            Transverse,
            &arguments,
            Outlets { report: &mut report, errors: &mut errors, disk: FileSystem },
        );
        let shown = String::from_utf8_lossy(&errors);
        assert_eq!((status, shown.as_ref()), (Status::Success, ""), "{active}: the run succeeds");
        assert_ne!(values(0), values(3), "{active}: the step moved by the end time");
        let diagnostics =
            fs::read_to_string(outputs.join("log.jsonl")).expect("the diagnostics file is written");
        assert!(diagnostics.lines().count() > 1, "{active}: lines are written: {diagnostics}");
        for line in diagnostics.lines() {
            let total: f64 = field(line, "u").parse().expect("the total is a float");
            assert!((total - 0.5).abs() < MASS_TOLERANCE, "{active}: the mass stays 1/2: {line}");
        }
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a `Run` formats as its type, the solver and the checkpoint outputs by name, and leaves the
// rest out.
#[test]
fn a_run_formats_its_solver_and_checkpoints() {
    let directory = scratch("debug");
    let outputs = directory.join("outputs");
    let text = configuration(&outputs, Values { courant: "0.5", interval: "0.1" });
    let input = Input { file: "step.toml", text: &text, overrides: &[] };
    let config = Config::parse(input, &SCHEMA).expect("the configuration parses");
    let run = Run::init(&config, Step, FileSystem).expect("the run is set up");
    let shown = format!("{run:?}");
    assert!(shown.starts_with("Run { solver: "), "{shown}");
    assert!(shown.contains(", checkpoints: [CheckpointOutput { "), "{shown}");
    assert!(shown.ends_with(", .. }"), "the other fields are left out: {shown}");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a run stops at its end time: after its last step it writes a line of diagnostics, off
// the diagnostics interval too, and it writes no output after the end time's, so a directory in
// the place of the next output is left alone.
#[test]
fn a_run_stops_at_its_end_time() {
    let directory = scratch("end");
    let outputs = directory.join("outputs");
    let file = directory.join("step.toml");
    fs::write(&file, configuration(&outputs, Values { courant: "0.5", interval: "0.1" }))
        .expect("the configuration is written");
    let next = checkpoint_path(&outputs, "restart", 4);
    fs::create_dir_all(&next).expect("a directory takes the next output's name");
    let path = file.to_str().expect("the path is UTF-8");
    let arguments =
        ["run", path, "--set", "time.end=0.25", "--set", "output.log.step_interval=1000"];
    let (status, report, errors) = command(&arguments);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the run succeeds");
    let end = checkpoint_read(&outputs, 3).index.moment;
    assert_eq!(end.time.to_bits(), 0.25_f64.to_bits(), "output 3 is the end time's");
    let steps = end.steps;
    assert!(steps < 1000, "the run ends before the diagnostics interval: {steps} steps");
    assert!(report.contains(&format!(" in {steps} steps;")), "{report}");

    let diagnostics =
        fs::read_to_string(outputs.join("log.jsonl")).expect("the diagnostics file is written");
    let lines: Vec<&str> = diagnostics.lines().collect();
    assert_eq!(lines.len(), 1, "only the last step has a line: {diagnostics}");
    let last = lines.first().expect("a line of diagnostics is written");
    assert_eq!(field(last, "step"), steps.to_string(), "the line is the last step's: {last}");
    assert_eq!(field(last, "time"), "2.5e-1", "the line is at the end time: {last}");
    let left = fs::read_dir(&next).expect("the directory is still there");
    assert_eq!(left.count(), 0, "the directory in the next output's place is left alone");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

/// Writes, in `directory`, the test configuration with a checkpoint every 0.1 at ν = 0.5, followed
/// by the tables `more`, whose run has the directory `directory/outputs`, and returns its path.
fn configuration_file(directory: &Path, more: &str) -> String {
    assert!(more.is_empty() || more.starts_with("\n["), "more tables follow the configuration's");
    let values = Values { courant: "0.5", interval: "0.1" };
    let file = directory.join("step.toml");
    fs::write(&file, configuration(&directory.join("outputs"), values) + more)
        .expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8").to_owned();
    assert!(path.ends_with("step.toml"), "the path names the file: {path}");
    path
}

// Goal: a run writes each output time of each checkpoint output as the directory
// `<run>/<name>/NNNNNN.ndf`, its number counted from 0 for each output, with the four files of the
// format in it and nothing beside it; `configuration.toml` holds the resolved configuration, which
// parses to the run's. A counter that the two outputs shared would leave gaps.
#[test]
fn run_writes_a_checkpoint_directory_per_output_time() {
    let directory = scratch("directories");
    let outputs = directory.join("outputs");
    let rare = "\n[output.rare]\nkind = \"checkpoint\"\ntime_interval = 0.2\n";
    let path = configuration_file(&directory, rare);
    let (status, _, errors) = command(&["run", &path, "--set", "time.end=0.25"]);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the run succeeds");
    assert_eq!(listing(&outputs), ["log.jsonl", "rare", "restart"], "each output by its name");
    let text = fs::read_to_string(&path).expect("the configuration reads");
    let input = Input { file: &path, text: &text, overrides: &["time.end=0.25"] };
    let resolved = Config::parse(input, &SCHEMA).expect("the configuration parses").to_toml();
    let cases = [("restart", &[0.0, 0.1, 0.2, 0.25_f64][..]), ("rare", &[0.0, 0.2, 0.25][..])];
    for (name, times) in cases {
        let numbers = (0_u32..).zip(times);
        let expected: Vec<String> =
            numbers.clone().map(|(number, _)| format!("{number:06}.ndf")).collect();
        assert_eq!(listing(&outputs.join(name)), expected, "{name}: one directory per time");
        for (number, time) in numbers {
            let place = checkpoint_path(&outputs, name, number);
            let files = ["blocks", "configuration.toml", "data-000", "index.toml"];
            assert_eq!(listing(&place), files, "{name} {number}: the format's files");
            let read = output::read(&place).expect("the checkpoint reads back");
            assert_eq!(read.index.moment.time.to_bits(), time.to_bits(), "{name} {number}");
            assert_eq!(&*read.index.description.output.name, name, "{number} names its output");
            assert_eq!(*read.configuration, *resolved, "{name} {number}: the configuration");
        }
    }
}

// Goal: the index records the problem's name and system, and as the problem's parameters exactly
// the configuration's keys that its schema marks as defining the problem, with their values: the
// speed and the boundary, and none of the mesh's, the time's, the memory's or the outputs'.
#[test]
fn the_index_records_the_problem_name_and_exactly_the_marked_keys() {
    let directory = scratch("index");
    let path = configuration_file(&directory, "");
    let arguments = ["run", &path, "--set", "time.end=0.1", "--set", "advection.speed=0.75"];
    let (status, _, errors) = command(&arguments);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the run succeeds");
    let read = checkpoint_read(&directory.join("outputs"), 1);
    let problem = &read.index.description.problem;
    assert_eq!((&*problem.name, &*problem.system), ("step", "advection"), "{problem:?}");
    let mut held: Vec<(&str, &Value)> =
        problem.parameters.iter().map(|held| (&*held.name, &held.value)).collect();
    held.sort_unstable_by_key(|&(name, _)| name);
    let expected = [
        ("advection.speed", &Value::Float(0.75)),
        ("mesh.boundary", &Value::Text("periodic".into())),
    ];
    assert_eq!(held, expected, "the marked keys, and no other");
    let mut marked: Vec<&str> =
        SCHEMA.iter().filter(|key| key.defines_problem).map(|key| key.name).collect();
    marked.sort_unstable();
    assert_eq!(marked, expected.map(|(name, _)| name), "the schema marks them");
}

// Goal: `run` and `check` refuse a boundary condition other than the periodic one, with one
// `ERROR` line that names the file, the key and the allowed value, before anything is written.
#[test]
fn init_refuses_a_boundary_other_than_periodic() {
    let directory = scratch("boundary");
    let path = configuration_file(&directory, "");
    for name in ["run", "check"] {
        let (status, report, errors) =
            command(&[name, &path, "--set", "mesh.boundary=\"outflow\""]);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "{name} refuses it");
        let expected = format!(
            "ERROR {path}: mesh.boundary = \"outflow\" is not a boundary condition that the run's \
             combination allows; set it to one that AdvectionDonorCellLlf allows: \"periodic\"\n"
        );
        assert_eq!(errors, expected, "{name} names the key and the allowed value");
        assert!(!directory.join("outputs").exists(), "{name} writes nothing");
    }
}

// Goal: init accepts a run whose last checkpoint has the number 999999, the largest of six
// digits: with an interval of 1, the end time 999999 is that output's. It takes no step here.
#[test]
fn init_accepts_a_run_whose_last_number_is_999999() {
    let directory = scratch("largest-number");
    let path = configuration_file(&directory, "");
    let overrides = ["time.end=999999.0", "output.restart.time_interval=1.0"];
    let text = fs::read_to_string(&path).expect("the configuration reads");
    let input = Input { file: &path, text: &text, overrides: &overrides };
    let config = Config::parse(input, &SCHEMA).expect("the configuration parses");
    let made = Run::init(&config, Step, FileSystem);
    assert!(made.is_ok(), "init accepts the run: {:?}", made.err());
    let [end, interval] = overrides;
    let (status, report, errors) = command(&["check", &path, "--set", end, "--set", interval]);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "check accepts it too");
    assert_eq!(report, format!("{path}: valid\n"), "and says so");
}

// Goal: init refuses a run whose checkpoints would be numbered past 999999, by one output, with
// one `ERROR` line that names the interval to raise, before anything is written.
#[test]
fn init_refuses_a_run_whose_counter_would_pass_999999() {
    let directory = scratch("past-the-largest");
    let path = configuration_file(&directory, "");
    let sets = ["--set", "time.end=1000000.0", "--set", "output.restart.time_interval=1.0"];
    for name in ["run", "check"] {
        let arguments: Vec<&str> = [name, &path].into_iter().chain(sets).collect();
        let (status, report, errors) = command(&arguments);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "{name} refuses it");
        assert!(errors.starts_with(&format!("ERROR {path}: ")), "{errors}");
        assert!(errors.contains("numbered past 999999"), "it says why: {errors}");
        assert!(errors.ends_with("raise output.restart.time_interval\n"), "and the fix: {errors}");
        assert_eq!(errors.lines().count(), 1, "one line: {errors}");
        assert!(!directory.join("outputs").exists(), "{name} writes nothing");
    }
}

// Goal: each scalars output writes `<run>/<name>.jsonl`, with a line after every step that its
// own interval divides and after the last step, and none after another.
#[test]
fn run_writes_scalars_lines_every_n_steps() {
    let directory = scratch("scalars");
    let outputs = directory.join("outputs");
    let more = "\n[output.fifth]\nkind = \"scalars\"\nstep_interval = 5\n";
    let path = configuration_file(&directory, more);
    let (status, _, errors) = command(&["run", &path, "--set", "time.end=0.25"]);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the run succeeds");
    let last = checkpoint_read(&outputs, 3).index.moment.steps;
    assert!(last > 5, "the run takes more than five steps: {last}");
    for (name, interval) in [("log", 2_u64), ("fifth", 5)] {
        let text = fs::read_to_string(outputs.join(format!("{name}.jsonl")));
        let written: Vec<u64> = text
            .expect("the scalars are written")
            .lines()
            .map(|line| field(line, "step").parse().expect("the step is an integer"))
            .collect();
        let expected: Vec<u64> =
            (1..=last).filter(|step| step.is_multiple_of(interval) || *step == last).collect();
        assert_eq!(written, expected, "{name}: a line every {interval} steps, and the last");
    }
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

/// The combinations of which the test configurations choose one: M0's, and PLM with the MC
/// limiter and HLLE under SSP-RK3 or SSP-RK2.
#[derive(Debug)]
struct Steps;

impl Compiled for Steps {
    const SCHEMA: &'static [Key] = &COMPILED_SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        offer.offer(StepWith::<AdvectionDonorCellLlf>(PhantomData));
        offer.offer(StepWith::<AdvectionPlmMcHlleSspRk3>(PhantomData));
        offer.offer(StepWith::<AdvectionPlmMcHlleSspRk2>(PhantomData));
    }
}

/// The `scheme` table that chooses `components`: the reconstruction, the Riemann solver and
/// the integrator.
fn scheme_table(components: [&str; 3]) -> String {
    let [reconstruction, riemann_solver, integrator] = components;
    assert!(!reconstruction.is_empty(), "the reconstruction is named");
    format!(
        "\n[scheme]\nreconstruction = \"{reconstruction}\"\nriemann_solver = \
         \"{riemann_solver}\"\nintegrator = \"{integrator}\"\n"
    )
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

/// The bits of every value of the output numbered `number` in `outputs`, and the combination
/// that its index names.
fn output_bits(outputs: &Path, number: u32) -> (Vec<u64>, Box<str>) {
    let written = checkpoint_read(outputs, number);
    let values = written.blocks.iter().flat_map(|block| block.iter());
    let bits: Vec<u64> = values.map(|value| value.to_bits()).collect();
    assert!(!bits.is_empty(), "an output holds values");
    (bits, written.index.description.build.combination)
}

// Goal: `run` runs the combination that the configuration's `scheme` keys choose, also when a
// `--set` chooses one of them: each output's index names that combination, M0's choice gives
// the bits of the problem that compiles M0's combination alone, and each PLM choice gives bits
// of its own. Method: run the same step with three choices, one of them by a `--set`, and with
// `Step`, and compare the outputs, at ν = 0.45, under PLM's limit of ½.
#[test]
fn run_selects_the_combination_from_the_configuration() {
    let directory = scratch("select");
    let values = Values { courant: "0.45", interval: "0.25" };
    let run = |name: &str, scheme: &str, overrides: &[&str], compiled: bool| {
        let outputs = directory.join(name);
        let file = directory.join(format!("{name}.toml"));
        fs::write(&file, configuration(&outputs, values) + scheme).expect("it is written");
        let path = file.to_str().expect("the path is UTF-8");
        let mut arguments = vec!["run", path];
        arguments.extend_from_slice(overrides);
        let (status, _, errors) =
            if compiled { command_compiled(&arguments) } else { command(&arguments) };
        assert_eq!((status, errors.as_str()), (Status::Success, ""), "{name} runs");
        outputs
    };
    let upwind = run("upwind", &scheme_table(["donor cell", "LLF", "forward Euler"]), &[], true);
    let alone = run("alone", "", &[], false);
    let rk3 = run("rk3", &scheme_table(["PLM MC", "HLLE", "SSP-RK3"]), &[], true);
    let set = ["--set", "scheme.integrator=\"SSP-RK2\""];
    let rk2 = run("rk2", &scheme_table(["PLM MC", "HLLE", "SSP-RK3"]), &set, true);
    let runs = [
        (&upwind, type_name::<AdvectionDonorCellLlf>()),
        (&alone, type_name::<AdvectionDonorCellLlf>()),
        (&rk3, type_name::<AdvectionPlmMcHlleSspRk3>()),
        (&rk2, type_name::<AdvectionPlmMcHlleSspRk2>()),
    ];
    for number in 0..=4 {
        let [m0_bits, alone_bits, rk3_bits, rk2_bits] = runs.map(|(outputs, combination)| {
            let (bits, named) = output_bits(outputs, number);
            assert_eq!(&*named, combination, "output {number} names the combination it ran");
            bits
        });
        assert_eq!(m0_bits, alone_bits, "output {number}: M0's choice runs M0's combination");
        if number > 0 {
            assert_ne!(rk3_bits, m0_bits, "output {number}: PLM runs, not donor cell");
            assert_ne!(rk2_bits, m0_bits, "output {number}: PLM runs under SSP-RK2 too");
            assert_ne!(rk2_bits, rk3_bits, "output {number}: the `--set` chose SSP-RK2");
        }
    }
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: a choice of the `scheme` keys that the binary does not compile is a configuration error
// of `run` and `check` alike, one `ERROR` line that names the first key whose value no compiled
// combination has with the keys before it, and the values that key may take there; nothing is
// run or written. The keys have no default: without them, the configuration names the first
// one as missing.
#[test]
fn a_combination_that_is_not_compiled_is_refused_with_the_allowed_values() {
    let directory = scratch("not-compiled");
    let outputs = directory.join("outputs");
    let values = Values { courant: "0.45", interval: "0.25" };
    let file = directory.join("refused.toml");
    let path = file.to_str().expect("the path is UTF-8");
    let cases = [
        (
            ["PLM minmod", "HLLE", "SSP-RK3"],
            "scheme.reconstruction = \"PLM minmod\" is not compiled; set it to \"donor cell\" \
             or \"PLM MC\"",
        ),
        (
            ["donor cell", "HLLE", "forward Euler"],
            "scheme.riemann_solver = \"HLLE\" is not compiled with scheme.reconstruction = \
             \"donor cell\"; set it to \"LLF\"",
        ),
        (
            ["PLM MC", "HLLE", "forward Euler"],
            "scheme.integrator = \"forward Euler\" is not compiled with scheme.reconstruction = \
             \"PLM MC\" and scheme.riemann_solver = \"HLLE\"; set it to \"SSP-RK3\" or \
             \"SSP-RK2\"",
        ),
    ];
    for (components, message) in cases {
        let text = configuration(&outputs, values) + &scheme_table(components);
        fs::write(&file, text).expect("the configuration is written");
        for name in ["run", "check"] {
            let (status, report, errors) = command_compiled(&[name, path]);
            assert_eq!((status, report.as_str()), (Status::Failure, ""), "{name} {components:?}");
            assert_eq!(errors, format!("ERROR {path}: {message}\n"), "{name} {components:?}");
        }
        assert!(!outputs.exists(), "{components:?}: nothing is written");
    }
    fs::write(&file, configuration(&outputs, values)).expect("the configuration is written");
    let (status, _, errors) = command_compiled(&["run", path]);
    assert_eq!(status, Status::Failure, "a configuration without the scheme is refused");
    assert!(errors.contains("`scheme.reconstruction` (the reconstruction"), "{errors}");
    assert!(errors.contains("is missing"), "the key has no default: {errors}");
    assert!(!outputs.exists(), "nothing is written");
    fs::remove_dir_all(&directory).expect("the scratch directory is removed");
}

// Goal: `execute` refuses, as a programmer error, a problem run alone whose schema lists the
// `scheme` keys, before it reads anything: it would run the problem's own combination whatever
// the keys choose, and an output would name a choice that did not run.
#[test]
#[should_panic(
    expected = "a binary whose configuration chooses its combination calls cli::main_compiled"
)]
fn execute_refuses_a_problem_alone_that_lists_the_scheme_keys() {
    let mut report = Vec::new();
    let mut errors = Vec::new();
    let outlets = Outlets { report: &mut report, errors: &mut errors, disk: FileSystem };
    let problem = StepWith::<AdvectionDonorCellLlf>(PhantomData);
    let status = execute(problem, &["check", "never-read.toml"], outlets);
    assert_eq!(status, Status::Success, "not reached: the schema is refused before the file");
}

// Goal: `command_line`, which `cli::main` runs, refuses such a problem too, before it reads its
// arguments.
#[test]
#[should_panic(
    expected = "a binary whose configuration chooses its combination calls cli::main_compiled"
)]
fn command_line_refuses_a_problem_alone_that_lists_the_scheme_keys() {
    let mut report = Vec::new();
    let mut errors = Vec::new();
    let outlets = Outlets { report: &mut report, errors: &mut errors, disk: FileSystem };
    let problem = StepWith::<AdvectionDonorCellLlf>(PhantomData);
    let raw = ["step", "check", "never-read.toml"].into_iter().map(Into::into);
    let status = command_line(problem, raw, outlets);
    assert_eq!(status, Status::Success, "not reached: the schema is refused before the file");
}
