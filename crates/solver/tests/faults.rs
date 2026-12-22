//! The commands `run` and `restart` when a write fails, driven in process through
//! `solver::cli::execute`: the scalars on a [`Faulty`] disk, and the checkpoints over files that
//! lie in their place; and the command line of a problem binary through
//! `solver::cli::command_line`, with a problem of this file: linear advection of a step along x.

use core::ops::Deref;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

use base::index::CellIndex;
use base::rows::{RowPosition, VariableIndex};
use kernels::advection::AdvectionParameters;
use mesh::block::BlockMut;
use solver::cli::{Disk, FileSystem, KEY_OUTPUTS, Outlets, Sink, Status, command_line, execute};
use solver::config::{Config, Key, Kind};
use solver::output;
use solver::problem::{AdvectionDonorCellLlf, Problem};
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
const CELLS: u32 = 16;

/// The outputs of a run to the end time 1 every 0.25: at 0, 0.25, 0.5, 0.75 and 1.
const OUTPUTS: u32 = 5;

/// The name of the diagnostics file: the scalars output `log`'s.
const DIAGNOSTICS_NAME: &str = "log.jsonl";

/// What the error of a write that a [`Faulty`] disk refuses says.
const REFUSAL: &str = "refused by the test";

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
        assert_eq!(extents.row.interior.value(), CELLS, "the configuration sets {CELLS} cells");
        let cells = row.get_mut(ghosts..ghosts + interior).expect("the interior is in the row");
        for (number, cell) in cells.iter_mut().enumerate() {
            *cell = if 2 * number < interior { 1.0 } else { 0.0 };
        }
    }
}

/// What a [`Faulty`] disk refuses of the diagnostics file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// A write to the diagnostics file.
    Write,
    /// The flush of what is written to the diagnostics file.
    Flush,
    /// The flush of the diagnostics file to the disk.
    Sync,
    /// Opening the diagnostics file for a restart.
    Open,
    /// Cutting the diagnostics file of a restart to the lines it keeps.
    Length,
    /// Seeking to the end of the diagnostics file of a restart.
    Seek,
}

/// A disk that writes to the file system, but refuses its one [`Fault`].
#[derive(Debug)]
struct Faulty(Fault);

/// The diagnostics file on a [`Faulty`] disk.
#[derive(Debug)]
struct FaultyFile {
    /// The file on the file system.
    file: File,
    /// The fault that the file shows.
    fault: Fault,
}

impl Faulty {
    /// `file`, opened at `path`, as a file of this disk.
    fn file(&self, path: &Path, file: File) -> FaultyFile {
        let shown = path.display();
        assert!(path.is_absolute(), "a run writes into its scratch directory: {shown}");
        assert!(path.ends_with(DIAGNOSTICS_NAME), "a disk holds the diagnostics only: {shown}");
        FaultyFile { file, fault: self.0 }
    }
}

impl Disk for Faulty {
    type File = FaultyFile;

    fn create(&mut self, path: &Path) -> io::Result<FaultyFile> {
        Ok(self.file(path, File::create(path)?))
    }

    fn open(&mut self, path: &Path) -> io::Result<FaultyFile> {
        if self.0 == Fault::Open {
            return Err(refused(self.0));
        }
        let file = OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
        Ok(self.file(path, file))
    }
}

/// The error of `fault`.
fn refused(fault: Fault) -> io::Error {
    io::Error::other(format!("{REFUSAL}: {fault:?}"))
}

impl FaultyFile {
    /// The error of `fault` if this file shows it.
    fn check(&self, fault: Fault) -> io::Result<()> {
        if self.fault == fault { Err(refused(fault)) } else { Ok(()) }
    }
}

impl Sink for FaultyFile {
    fn set_len(&self, length: u64) -> io::Result<()> {
        self.check(Fault::Length)?;
        Sink::set_len(&self.file, length)
    }

    fn sync_all(&self) -> io::Result<()> {
        self.check(Fault::Sync)?;
        Sink::sync_all(&self.file)
    }
}

impl Write for FaultyFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.check(Fault::Write)?;
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.check(Fault::Flush)?;
        self.file.flush()
    }
}

impl Seek for FaultyFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.check(Fault::Seek)?;
        self.file.seek(pos)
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
    let directory = env::temp_dir().join(format!("nami-faults-{}-{test}", process::id()));
    if directory.exists() {
        fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
    }
    fs::create_dir_all(&directory).expect("the scratch directory can be created");
    assert!(directory.is_dir(), "the scratch directory exists: {}", directory.display());
    let entries = fs::read_dir(&directory).expect("the scratch directory can be listed");
    assert_eq!(entries.count(), 0, "the scratch directory starts empty");
    Scratch(directory)
}

/// Writes, in `directory`, a configuration of [`Step`] that runs to 1 in the run's directory
/// `directory/outputs`, with [`OUTPUTS`] checkpoints, in 322 steps with a line of diagnostics
/// after each, and returns its path.
fn configuration(directory: &Path) -> String {
    assert!(directory.is_absolute(), "a scratch directory: {}", directory.display());
    let text = format!(
        "[mesh]\ncells_x = {CELLS}\ncells_y = 1\ncells_z = 1\n\
         boundary = \"periodic\"\n\n\
         [time]\ncourant = 0.05\nend = 1.0\n\n\
         [memory]\nbudget_bytes = 1048576\n\n\
         [run]\ndirectory = \"{}\"\n\n\
         [output.restart]\nkind = \"checkpoint\"\ntime_interval = 0.25\n\n\
         [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\n\
         [advection]\nspeed = 1.0\n",
        directory.join("outputs").display()
    );
    let file = directory.join("step.toml");
    fs::write(&file, text).expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8").to_owned();
    assert!(path.ends_with("step.toml"), "the path names the file: {path}");
    path
}

/// Runs `arguments` in process on `disk`, and returns the status and stderr.
fn command<Store: Disk>(arguments: &[&str], disk: Store) -> (Status, String) {
    assert!(!arguments.is_empty(), "the arguments name a command");
    let mut report = Vec::new();
    let mut errors = Vec::new();
    let outlets = Outlets { report: &mut report, errors: &mut errors, disk };
    let status = execute(Step, arguments, outlets);
    assert_eq!(status == Status::Failure, !errors.is_empty(), "a failure writes an error");
    assert!(errors.is_empty() || report.is_empty(), "a command that fails reports nothing");
    (status, String::from_utf8(errors).expect("stderr is UTF-8"))
}

/// The path of the checkpoint numbered `number` of the run in `outputs`.
fn checkpoint_path(outputs: &Path, number: u32) -> PathBuf {
    assert!(number < OUTPUTS, "the run writes {OUTPUTS} checkpoints: {number}");
    outputs.join("restart").join(format!("{number:06}.ndf"))
}

/// Which of the run's checkpoints exist in `outputs`.
fn written(outputs: &Path) -> Vec<bool> {
    assert!(outputs.is_dir(), "the run's directory exists: {}", outputs.display());
    (0..OUTPUTS)
        .map(|number| checkpoint_path(outputs, number).join("index.toml").exists())
        .collect()
}

/// Runs `arguments` in process on a disk that refuses `fault`, asserts that the command fails
/// with one `ERROR` line that names the refusal and the diagnostics file, and returns which of
/// the run's checkpoints exist.
fn refused_with(arguments: &[&str], fault: Fault, outputs: &Path) -> Vec<bool> {
    let (status, errors) = command(arguments, Faulty(fault));
    assert_eq!(status, Status::Failure, "{fault:?} fails the command");
    assert!(errors.starts_with("ERROR "), "{fault:?}: {errors}");
    assert_eq!(errors.lines().count(), 1, "{fault:?}: one line: {errors}");
    assert!(errors.contains(&format!("{REFUSAL}: {fault:?}")), "{fault:?}: {errors}");
    assert!(errors.contains(&format!("/{DIAGNOSTICS_NAME}: ")), "{fault:?} names it: {errors}");
    written(outputs)
}

// Goal: a run whose checkpoint cannot be written stops at that checkpoint with one `ERROR` line
// that names what is in its way, leaves that as it is, and writes no later checkpoint. Method: a
// file lies where the output's directory goes, where the second checkpoint is written before it
// is renamed, or inside that directory, as nothing that the writer left there.
#[test]
fn a_refused_output_stops_the_run() {
    let directory = scratch("output");
    let path = configuration(&directory);
    let outputs = directory.join("outputs");
    let cases = [
        ("restart", [false; 5]),
        ("restart/000001.ndf.partial", [true, false, false, false, false]),
        ("restart/000001.ndf.partial/notes.txt", [true, false, false, false, false]),
    ];
    for (blocked, expected) in cases {
        let file = outputs.join(blocked);
        let parent = file.parent().expect("the file lies in a directory");
        fs::create_dir_all(parent).expect("the directory is created");
        fs::write(&file, "kept").expect("a file lies in the way");
        let (status, errors) = command(&["run", &path], FileSystem);
        assert_eq!(status, Status::Failure, "{blocked} fails the run");
        assert!(errors.starts_with(&format!("ERROR {}", file.display())), "{blocked}: {errors}");
        assert_eq!(errors.lines().count(), 1, "{blocked}: one line: {errors}");
        assert_eq!(written(&outputs), expected, "{blocked}: no checkpoint from there on");
        let kept = fs::read_to_string(&file).expect("the file can be read");
        assert_eq!(kept, "kept", "{blocked}: the file is left as it is");
        fs::remove_dir_all(&outputs).expect("the outputs are removed");
    }
}

// Goal: a run whose diagnostics cannot be written stops once the lines fill the diagnostics'
// buffer, which then spills, with one `ERROR` line that names the diagnostics file, and writes
// no later output.
#[test]
fn a_refused_line_of_diagnostics_stops_the_run() {
    let directory = scratch("diagnostics-write");
    let path = configuration(&directory);
    let outputs = directory.join("outputs");
    let held = refused_with(&["run", &path], Fault::Write, &outputs);
    // A line follows each of the 322 steps, and the outputs at 0.25 and 0.5 follow lines 81
    // and 162. The first 81 lines fit in the 8 KiB buffer, which spills when line 82 is
    // written.
    assert_eq!(held, [true, true, false, false, false], "the run stops before 0.5");
}

// Goal: a run whose diagnostics cannot be flushed at its end, from the buffer or to the disk,
// fails with one `ERROR` line that names the diagnostics file, after it wrote every output.
#[test]
fn a_refused_flush_of_the_diagnostics_fails_the_run() {
    let directory = scratch("diagnostics-flush");
    let path = configuration(&directory);
    let outputs = directory.join("outputs");
    for fault in [Fault::Flush, Fault::Sync] {
        let held = refused_with(&["run", &path], fault, &outputs);
        assert_eq!(held, [true; 5], "{fault:?}: every output is written before the end's flush");
        fs::remove_dir_all(&outputs).expect("the outputs are removed");
    }
}

// Goal: a restart whose diagnostics file cannot be opened, cut to the lines it keeps or sought
// to their end fails with one `ERROR` line that names the diagnostics file, and writes no output.
#[test]
fn a_refused_diagnostics_file_fails_the_restart() {
    let directory = scratch("restart");
    let path = configuration(&directory);
    let outputs = directory.join("outputs");
    let (status, errors) = command(&["run", &path], FileSystem);
    assert_eq!((status, errors.as_str()), (Status::Success, ""), "the first run succeeds");
    let checkpoint = checkpoint_path(&outputs, 2);
    let checkpoint_text = checkpoint.to_str().expect("the path is UTF-8");
    let diagnostics = fs::read(outputs.join(DIAGNOSTICS_NAME)).expect("the diagnostics read");
    fs::remove_dir_all(checkpoint_path(&outputs, 3)).expect("the checkpoint's next is removed");
    for fault in [Fault::Open, Fault::Length, Fault::Seek] {
        let held = refused_with(&["restart", checkpoint_text], fault, &outputs);
        assert_eq!(held, [true, true, true, false, true], "{fault:?}: no output is written");
        assert!(output::read(&checkpoint).is_ok(), "{fault:?}: the checkpoint reads");
    }
    let kept = fs::read(outputs.join(DIAGNOSTICS_NAME)).expect("the diagnostics read");
    assert!(kept.len() < diagnostics.len(), "the cut before the seek kept the earlier lines");
    assert!(diagnostics.starts_with(&kept), "and only those");
}

// Goal: a problem binary's command line holds the program's name first, which the command
// leaves out, and a command line with an argument that is not UTF-8, beside others or alone,
// is refused with one `ERROR` line.
#[test]
fn a_command_line_starts_with_the_program_s_name() {
    let directory = scratch("command-line");
    let path = configuration(&directory);
    let line = |arguments: Vec<OsString>| {
        let (mut report, mut errors) = (Vec::new(), Vec::new());
        let outlets = Outlets { report: &mut report, errors: &mut errors, disk: FileSystem };
        let status = command_line(Step, arguments.into_iter(), outlets);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the streams are UTF-8");
        (status, text(report), text(errors))
    };
    let program = OsString::from("step");
    let check = vec![program.clone(), OsString::from("check"), OsString::from(&path)];
    let checked = line(check);
    assert_eq!((checked.0, checked.2.as_str()), (Status::Success, ""), "the check succeeds");
    assert_eq!(checked.1, format!("{path}: valid\n"), "and reports the configuration valid");
    let garbled = OsString::from_vec(vec![b'a', 0xFF]);
    let mixed = vec![program.clone(), OsString::from("check"), garbled.clone()];
    for arguments in [mixed, vec![program, garbled]] {
        let (status, report, errors) = line(arguments);
        assert_eq!((status, report.as_str()), (Status::Failure, ""), "it fails without a report");
        assert!(errors.starts_with("ERROR an argument is not UTF-8; usage: "), "{errors}");
        assert_eq!(errors.lines().count(), 1, "one line: {errors}");
    }
}
