//! The commands `run` and `restart` when a write fails, driven in process through
//! `solver::cli::execute` on a [`Faulty`] disk, and the command line of a problem binary through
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
use solver::cli::{
    DIAGNOSTICS_NAME, Disk, FileSystem, KEY_DIAGNOSTICS_INTERVAL, KEY_OUTPUT_INTERVAL, Outlets,
    Status, command_line, execute,
};
use solver::config::{Config, Key, Kind};
use solver::output::{self, Sink};
use solver::problem::{AdvectionDonorCellLlf, Problem};
use solver::time_loop::{
    InitError, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT, KEY_END,
    KEY_OUTPUT_DIRECTORY,
};

/// The speed along x.
const KEY_SPEED: Key =
    Key { name: "advection.speed", kind: Kind::Speed, meaning: "the speed along x" };

/// The keys of the solver, of the command line, and the speed.
const SCHEMA: [Key; 10] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_OUTPUT_DIRECTORY,
    KEY_OUTPUT_INTERVAL,
    KEY_DIAGNOSTICS_INTERVAL,
    KEY_SPEED,
];

/// The cells along x of the test configuration.
const CELLS: u32 = 16;

/// The outputs of a run to the end time 1 every 0.25: at 0, 0.25, 0.5, 0.75 and 1.
const OUTPUTS: u32 = 5;

/// What the error of a write that a [`Faulty`] disk refuses says.
const REFUSAL: &str = "refused by the test";

/// Linear advection along x of a step: 1 in the lower half of the cells, 0 in the upper.
#[derive(Debug)]
struct Step;

impl Problem for Step {
    type Combination = AdvectionDonorCellLlf;
    type Settings = ();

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

/// What a [`Faulty`] disk refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// A write to an output at its end: a piece of the header, which is written at the end of
    /// the file before the file is sized for the blocks.
    OutputHeader,
    /// Sizing an output for its blocks.
    OutputLength,
    /// A write to an output inside its length: a write of a block.
    OutputBlock,
    /// The flush of an output to the disk.
    OutputSync,
    /// A write to the diagnostics file.
    DiagnosticsWrite,
    /// The flush of what is written to the diagnostics file.
    DiagnosticsFlush,
    /// Opening the diagnostics file for a restart.
    DiagnosticsOpen,
    /// Cutting the diagnostics file of a restart to the lines it keeps.
    DiagnosticsLength,
    /// Seeking to the end of the diagnostics file of a restart.
    DiagnosticsSeek,
}

/// The faults in an output; the others are in the diagnostics file.
const OUTPUT_FAULTS: [Fault; 4] =
    [Fault::OutputHeader, Fault::OutputLength, Fault::OutputBlock, Fault::OutputSync];

impl Fault {
    /// Whether the fault is in the diagnostics file, not in an output.
    fn in_diagnostics(self) -> bool {
        !OUTPUT_FAULTS.contains(&self)
    }
}

/// A disk that writes to the file system, but refuses its one [`Fault`].
#[derive(Debug)]
struct Faulty(Fault);

/// A file on a [`Faulty`] disk: the file, and the fault, if it is in this kind of file.
#[derive(Debug)]
struct FaultyFile {
    /// The file on the file system.
    file: File,
    /// The fault that this file shows.
    fault: Option<Fault>,
}

impl Faulty {
    /// `file`, opened at `path`, as a file of this disk: it shows the fault if the fault is in
    /// the kind of file that `path` names.
    fn file(&self, path: &Path, file: File) -> FaultyFile {
        assert!(path.is_absolute(), "a run writes into its scratch directory: {}", path.display());
        let diagnostics = path.ends_with(DIAGNOSTICS_NAME);
        assert!(
            diagnostics || path.extension().is_some_and(|extension| extension == "nami"),
            "a run writes outputs and its diagnostics only: {}",
            path.display()
        );
        let fault = (diagnostics == self.0.in_diagnostics()).then_some(self.0);
        FaultyFile { file, fault }
    }
}

impl Disk for Faulty {
    type File = FaultyFile;

    fn create(&mut self, path: &Path) -> io::Result<FaultyFile> {
        Ok(self.file(path, File::create(path)?))
    }

    fn open(&mut self, path: &Path) -> io::Result<FaultyFile> {
        let shown = path.display();
        assert!(path.ends_with(DIAGNOSTICS_NAME), "a restart opens its diagnostics only: {shown}");
        if self.0 == Fault::DiagnosticsOpen {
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
        if self.fault == Some(fault) { Err(refused(fault)) } else { Ok(()) }
    }
}

impl Sink for FaultyFile {
    fn write_all_at(&self, bytes: &[u8], position: u64) -> io::Result<()> {
        let output = !self.fault.is_some_and(Fault::in_diagnostics);
        assert!(output, "only an output is written at a position");
        if position < self.file.metadata()?.len() {
            self.check(Fault::OutputBlock)?;
        } else {
            self.check(Fault::OutputHeader)?;
        }
        Sink::write_all_at(&self.file, bytes, position)
    }

    fn set_len(&self, length: u64) -> io::Result<()> {
        self.check(Fault::DiagnosticsLength)?;
        self.check(Fault::OutputLength)?;
        Sink::set_len(&self.file, length)
    }

    fn sync_all(&self) -> io::Result<()> {
        self.check(Fault::OutputSync)?;
        Sink::sync_all(&self.file)
    }
}

impl Write for FaultyFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.check(Fault::DiagnosticsWrite)?;
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.check(Fault::DiagnosticsFlush)?;
        self.file.flush()
    }
}

impl Seek for FaultyFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.check(Fault::DiagnosticsSeek)?;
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

/// Writes, in `directory`, a configuration of [`Step`] that runs to 1 with [`OUTPUTS`] outputs
/// into `directory/outputs`, in 322 steps with a line of diagnostics after each, and returns
/// its path.
fn configuration(directory: &Path) -> String {
    assert!(directory.is_absolute(), "a scratch directory: {}", directory.display());
    let text = format!(
        "[mesh]\ncells_x = {CELLS}\ncells_y = 1\ncells_z = 1\n\n\
         [time]\ncourant = 0.05\nend = 1.0\n\n\
         [memory]\nbudget_bytes = 1048576\n\n\
         [output]\ndirectory = \"{}\"\ntime_interval = 0.25\n\n\
         [diagnostics]\nstep_interval = 1\n\n\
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

/// Runs `arguments` in process on a disk that refuses `fault`, asserts that the command fails
/// with one `ERROR` line that names the refusal and `file`, and returns which of the run's
/// outputs exist.
fn refused_with(arguments: &[&str], fault: Fault, outputs: &Path, file: &str) -> Vec<bool> {
    let (status, errors) = command(arguments, Faulty(fault));
    assert_eq!(status, Status::Failure, "{fault:?} fails the command");
    assert!(errors.starts_with("ERROR "), "{fault:?}: {errors}");
    assert_eq!(errors.lines().count(), 1, "{fault:?}: one line: {errors}");
    assert!(errors.contains(&format!("{REFUSAL}: {fault:?}")), "{fault:?}: {errors}");
    assert!(errors.contains(&format!("/{file}: ")), "{fault:?} names {file}: {errors}");
    let written = |number: u32| outputs.join(format!("output-{number:05}.nami")).exists();
    (0..OUTPUTS).map(written).collect()
}

// Goal: a run whose output's header or block cannot be written, whose output cannot be sized,
// or whose output cannot be flushed to the disk stops at that output with one `ERROR` line
// that names its file, and writes no later output.
#[test]
fn a_refused_output_stops_the_run() {
    let directory = scratch("output");
    let path = configuration(&directory);
    let outputs = directory.join("outputs");
    for fault in OUTPUT_FAULTS {
        let written = refused_with(&["run", &path], fault, &outputs, "output-00000.nami");
        assert_eq!(written, [true, false, false, false, false], "{fault:?}: the first only");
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
    let written =
        refused_with(&["run", &path], Fault::DiagnosticsWrite, &outputs, DIAGNOSTICS_NAME);
    // A line follows each of the 322 steps, and the outputs at 0.25 and 0.5 follow lines 81
    // and 162. The first 81 lines fit in the 8 KiB buffer, which spills when line 82 is
    // written.
    assert_eq!(written, [true, true, false, false, false], "the run stops before 0.5");
}

// Goal: a run whose diagnostics cannot be flushed at its end fails with one `ERROR` line that
// names the diagnostics file, after it wrote every output.
#[test]
fn a_refused_flush_of_the_diagnostics_fails_the_run() {
    let directory = scratch("diagnostics-flush");
    let path = configuration(&directory);
    let outputs = directory.join("outputs");
    let written =
        refused_with(&["run", &path], Fault::DiagnosticsFlush, &outputs, DIAGNOSTICS_NAME);
    assert_eq!(written, [true; 5], "every output is written before the end's flush");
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
    let checkpoint_path = outputs.join("output-00002.nami");
    let checkpoint = checkpoint_path.to_str().expect("the path is UTF-8");
    let diagnostics = fs::read(outputs.join(DIAGNOSTICS_NAME)).expect("the diagnostics read");
    fs::remove_file(outputs.join("output-00003.nami")).expect("the checkpoint's next is removed");
    for fault in [Fault::DiagnosticsOpen, Fault::DiagnosticsLength, Fault::DiagnosticsSeek] {
        let arguments = ["restart", checkpoint];
        let written = refused_with(&arguments, fault, &outputs, DIAGNOSTICS_NAME);
        assert_eq!(written, [true, true, true, false, true], "{fault:?}: no output is written");
        assert!(output::read(&checkpoint_path).is_ok(), "{fault:?}: the checkpoint reads");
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
