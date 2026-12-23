//! The edges of the commands `run` and `restart`, driven in process through
//! `solver::cli::execute_compiled` with linear advection of a uniform state: refusals that a
//! command passes on, and a run with only one kind of output. Also a restart whose checkpoint has
//! the wrong number, through `Run::init_restart`, and the [`Sink`] of a file that cannot be
//! flushed.

use core::any::type_name;
use core::marker::PhantomData;
use core::ops::Deref;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use base::index::CellIndex;
use base::rows::{RowPosition, VariableIndex};
use kernels::advection::{Advection, AdvectionParameters};
use mesh::block::BlockMut;
use solver::build_fields::BuildFields;
use solver::cli::{
    Compiled, FileSystem, KEY_INTEGRATOR, KEY_OUTPUTS, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER,
    Offer, Outlets, Resume, Run, Sink, Status, execute_compiled,
};
use solver::config::{Config, Input, Key, Kind};
use solver::output::RESULTS_VERSION;
use solver::problem::{AdvectionDonorCellLlf, AdvectionPlmMcHlleSspRk2, Combination, Problem};
use solver::restart::{self, DifferentBuild, Running};
use solver::time_loop::{
    InitError, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT,
    KEY_END, KEY_RUN_DIRECTORY,
};

/// The value of every cell.
const KEY_LEVEL: Key = Key {
    name: "state.level",
    kind: Kind::Float,
    meaning: "the value of every cell",
    defines_problem: true,
};

/// The keys of the solver, of the command line and of the scheme, and the level.
const SCHEMA: [Key; 13] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_OUTPUTS,
    KEY_LEVEL,
    KEY_RECONSTRUCTION,
    KEY_RIEMANN_SOLVER,
    KEY_INTEGRATOR,
];

/// The cells along x of the test configurations.
const CELLS: u32 = 16;

/// The checkpoint output `restart`, every 0.25.
const CHECKPOINTS: &str = "[output.restart]\nkind = \"checkpoint\"\ntime_interval = 0.25\n";

/// The scalars output `log`, every step.
const SCALARS: &str = "[output.log]\nkind = \"scalars\"\nstep_interval = 1\n";

/// Linear advection along x, at speed 1, of the same value in every cell, with the combination
/// `C`.
#[derive(Debug)]
struct Uniform<C>(PhantomData<C>);

impl<C: Combination<System = Advection>> Problem for Uniform<C> {
    type Combination = C;
    type Settings = f64;

    const NAME: &'static str = "uniform";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(AdvectionParameters, f64), InitError> {
        let level = config.float(KEY_LEVEL.name);
        assert!(level > 0.0, "the test configurations set a positive level: {level}");
        Ok((AdvectionParameters { velocity: [1.0, 0.0, 0.0] }, level))
    }

    fn initial_conditions(
        &self,
        _parameters: &AdvectionParameters,
        settings: &f64,
        block: &mut BlockMut<'_>,
    ) {
        assert_eq!(block.layout().variables().value(), 1, "advection has one variable");
        let extents = block.layout().shape().extents();
        assert_eq!(extents.row.interior.value(), CELLS, "the configurations set {CELLS} cells");
        let ghosts = extents.row.ghosts.to_usize();
        let interior = ghosts..ghosts + extents.row.interior.to_usize();
        let position = RowPosition { along_y: CellIndex::new(0), along_z: CellIndex::new(0) };
        let row = block.state_mut().row_mut(VariableIndex::new(0), position);
        row.get_mut(interior).expect("the interior is in the row").fill(*settings);
    }
}

/// A binary that compiles M0's combination, and PLM with the MC limiter, HLLE and SSP-RK2.
#[derive(Debug)]
struct Both;

impl Compiled for Both {
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        offer.offer(Uniform::<AdvectionDonorCellLlf>(PhantomData));
        offer.offer(Uniform::<AdvectionPlmMcHlleSspRk2>(PhantomData));
    }
}

/// A binary that compiles only the second combination of [`Both`].
#[derive(Debug)]
struct PlmOnly;

impl Compiled for PlmOnly {
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        offer.offer(Uniform::<AdvectionPlmMcHlleSspRk2>(PhantomData));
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

impl Drop for Scratch {
    /// Removes the directory. A drop while a failing test unwinds cannot panic, so a removal that
    /// fails is reported on stderr, where the test's output shows it.
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove the scratch directory {}: {error}", self.0.display());
        }
    }
}

/// A fresh, empty [`Scratch`] directory for the test `test`.
fn scratch(test: &str) -> Scratch {
    assert!(!test.contains('/'), "a test's name is one path component: {test}");
    let directory = env::temp_dir().join(format!("nami-command-edges-{}-{test}", process::id()));
    if directory.exists() {
        fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
    }
    fs::create_dir_all(&directory).expect("the scratch directory can be created");
    assert!(directory.is_dir(), "the scratch directory exists: {}", directory.display());
    Scratch(directory)
}

/// Writes, in `directory`, a configuration of M0's combination that runs to time 1 in the run's
/// directory `directory/run`, with every cell at `level` and the tables `outputs`, and returns
/// its path.
fn configuration(directory: &Path, level: &str, outputs: &str) -> String {
    assert!(directory.is_absolute(), "a scratch directory: {}", directory.display());
    assert!(outputs.starts_with("[output."), "a run has an output: {outputs}");
    let text = format!(
        "[mesh]\ncells_x = {CELLS}\ncells_y = 1\ncells_z = 1\nboundary = \"periodic\"\n\n\
         [time]\ncourant = 0.5\nend = 1.0\n\n\
         [memory]\nbudget_bytes = 1048576\n\n\
         [run]\ndirectory = \"{}\"\n\n\
         [state]\nlevel = {level}\n\n\
         [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"LLF\"\n\
         integrator = \"forward Euler\"\n\n{outputs}",
        directory.join("run").display()
    );
    let file = directory.join("uniform.toml");
    fs::write(&file, text).expect("the configuration is written");
    file.to_str().expect("the path is UTF-8").to_owned()
}

/// Runs `arguments` in process with the combinations of `compiled`, and returns the status and
/// stderr.
fn command<C: Compiled>(compiled: C, arguments: &[&str]) -> (Status, String) {
    assert!(!arguments.is_empty(), "the arguments name a command");
    let (mut report, mut errors) = (Vec::new(), Vec::new());
    let outlets = Outlets { report: &mut report, errors: &mut errors, disk: FileSystem };
    let status = execute_compiled(compiled, arguments, outlets);
    assert_eq!(status == Status::Failure, report.is_empty(), "a success, and only one, reports");
    (status, String::from_utf8(errors).expect("stderr is UTF-8"))
}

/// Runs the configuration at `path` with [`Both`], which must succeed.
fn succeeds(path: &str) {
    assert!(Path::new(path).is_file(), "the path names a configuration: {path}");
    let (status, errors) = command(Both, &["run", path]);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the run succeeds");
}

/// The path of the checkpoint numbered `number` of the output `restart` of the run in
/// `directory`.
fn checkpoint_path(directory: &Path, number: u32) -> String {
    assert!(number <= 4, "the runs write checkpoints 0 to 4: {number}");
    let path = directory.join("run/restart").join(format!("{number:06}.ndf"));
    path.to_str().expect("the path is UTF-8").to_owned()
}

// Goal: a restart of a binary that chooses its combination passes on the refusal of a
// checkpoint that is not there, as one `ERROR` line that names it.
#[test]
fn a_restart_from_a_missing_checkpoint_is_refused() {
    let directory = scratch("missing");
    let path = checkpoint_path(&directory, 2);
    let (status, errors) = command(Both, &["restart", &path]);
    assert_eq!(status, Status::Failure, "there is no checkpoint");
    assert!(errors.starts_with(&format!("ERROR {path}")), "it names the checkpoint: {errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
}

// Goal: a restart from a checkpoint whose combination the binary does not compile is refused
// with the checkpoint's choice, what the binary compiles and the build to restart with, and
// writes nothing. Method: `Both` writes a checkpoint of M0's combination, and `PlmOnly`
// restarts from it.
#[test]
fn a_restart_of_a_combination_that_is_not_compiled_is_refused() {
    let directory = scratch("not-compiled");
    succeeds(&configuration(&directory, "1.0", CHECKPOINTS));
    let path = checkpoint_path(&directory, 2);
    let later = checkpoint_path(&directory, 3);
    fs::remove_dir_all(&later).expect("the next checkpoint is removed");
    let (status, errors) = command(PlmOnly, &["restart", &path]);
    assert_eq!(status, Status::Failure, "donor cell is not compiled");
    assert_eq!(
        errors,
        format!(
            "ERROR {path}: the checkpoint's scheme.reconstruction = \"donor cell\" is not \
             compiled, where this binary compiles \"PLM MC\"; restart with the build that wrote \
             the checkpoint\n"
        )
    );
    assert!(!Path::new(&later).exists(), "a refused restart writes nothing");
}

// Goal: a restart whose `--set` gives a reduction a setting that its kind refuses is refused with
// the key, what is wrong and the fix, and writes nothing. Method: a cast of `u` beside the
// checkpoints, whose restart asks for a variable that the state does not have.
#[test]
fn a_restart_with_a_refused_reduction_writes_nothing() {
    let directory = scratch("refused-cast");
    let cast = "[output.small]\nkind = \"cast\"\ntime_interval = 0.25\nvariables = \"u\"\n\
                precision = \"f32\"\n";
    succeeds(&configuration(&directory, "1.0", &format!("{CHECKPOINTS}\n{cast}")));
    let path = checkpoint_path(&directory, 2);
    let later = checkpoint_path(&directory, 3);
    fs::remove_dir_all(&later).expect("the next checkpoint is removed");
    let set = "output.small.variables=\"w\"";
    let (status, errors) = command(Both, &["restart", &path, "--set", set]);
    assert_eq!(status, Status::Failure, "the state has no variable w");
    assert_eq!(
        errors,
        format!(
            "ERROR {path}: output.small.variables = \"w\" lists `w`, which is not a variable of \
             the state; list one or more of `u`, separated by commas\n"
        )
    );
    assert!(!Path::new(&later).exists(), "a refused restart writes nothing");
}

// Goal: a run whose only output is one of scalars has no output time but its end, and runs to
// it. Method: 16 cells at speed 1 and ν = 0.5 take 32 steps of 1/32, one line each.
#[test]
fn a_run_with_scalars_alone_reaches_its_end() {
    let directory = scratch("scalars-alone");
    succeeds(&configuration(&directory, "1.0", SCALARS));
    let lines = fs::read_to_string(directory.join("run/log.jsonl")).expect("the lines read");
    assert_eq!(lines.lines().count(), 32, "a line after each step");
    let last = lines.lines().last().expect("there is a line");
    assert!(last.contains("\"step\":32,"), "the last step's: {last}");
}

// Goal: a step that no scalars output is due after computes no conservation total. Method: 16
// cells of 2e307 are finite, and their sum, 3.2e308, is not, which a total refuses as a bug: a
// run with checkpoints alone goes to its end.
#[test]
fn a_run_without_scalars_computes_no_total() {
    let directory = scratch("no-total");
    succeeds(&configuration(&directory, "2.0e307", CHECKPOINTS));
    assert!(Path::new(&checkpoint_path(&directory, 4)).is_dir(), "the end's checkpoint is written");
}

// Goal: a restart whose checkpoint is given a number after that of its output's next output is
// a programmer error. Method: checkpoint 2, at 0.5, given the number 4, where the restart's
// first output is number 3.
#[test]
#[should_panic(expected = "the restart's first output is not before the checkpoint's")]
fn a_restart_with_the_wrong_number_panics() {
    let directory = scratch("wrong-number");
    succeeds(&configuration(&directory, "1.0", CHECKPOINTS));
    let path = checkpoint_path(&directory, 2);
    let output = restart::read(Path::new(&path)).expect("the checkpoint reads");
    let build = BuildFields::current();
    let combination = type_name::<AdvectionDonorCellLlf>();
    let running = Running { results_version: RESULTS_VERSION, build: &build, combination };
    let checkpoint = restart::checked(Path::new(&path), output, running, DifferentBuild::Refused)
        .expect("this build wrote it");
    let text = &checkpoint.output.configuration;
    let config = Config::parse(Input { file: &path, text, overrides: &[] }, &SCHEMA)
        .expect("the recorded configuration parses");
    let resume = Resume { checkpoint: &checkpoint, number: 4, ended: false };
    let problem = Uniform::<AdvectionDonorCellLlf>(PhantomData);
    let run: Result<Run<_, _>, _> = Run::init_restart(&config, problem, resume, FileSystem);
    unreachable!("a wrong number must panic, not give a run: {}", run.is_ok());
}

// Goal: the `Sink` of a file passes on the operating system's refusal to flush it to the disk,
// and flushes a file that has one. Method: a pipe, which no disk holds, refuses the flush.
#[test]
fn a_file_that_cannot_be_flushed_says_so() {
    let directory = scratch("sync");
    let file = File::create(directory.join("kept")).expect("the file is created");
    Sink::sync_all(&file).expect("a file on the disk is flushed");
    let (_reader, writer) = io::pipe().expect("a pipe is made");
    let pipe = File::from(OwnedFd::from(writer));
    let refused = Sink::sync_all(&pipe);
    assert!(refused.is_err(), "a pipe is not flushed to a disk");
}
