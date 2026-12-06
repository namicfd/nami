//! The command line of a problem binary: `run <config>` and `check <config>`, each with
//! `--set key=value` overrides (ADR-0041, point 2).
//!
//! A problem crate is a binary whose `main` calls [`main`] with its problem (ADR-0037):
//!
//! - `check <config>` reads the configuration and initialises the solver, which validates every
//!   value and allocates the run, then reports the configuration valid on stdout. It takes no step
//!   and writes no file.
//! - `run <config>` does the same, creates the output directory, and runs to the end time. It
//!   writes an output at time 0, at every multiple of `output.time_interval` before the end time,
//!   and at the end time, each named `output-<number>.nami` with the number counted from 0 in at
//!   least five digits ([`OUTPUT_PREFIX`]). The steps are shortened to reach each of those times
//!   exactly. It writes one line to `diagnostics.jsonl` ([`DIAGNOSTICS_NAME`]) every
//!   `diagnostics.step_interval` steps, and after the last step. A file of an earlier run in the
//!   directory is replaced when this run writes the same name, and left as it is when it does not:
//!   a shorter run leaves the earlier run's later outputs, so give each run a directory of its own.
//!
//! An output holds each block with its ghost cells (`crate::output`). The solver fills them only
//! within a step, from the state before its update, so each output fills the ghost cells of its
//! own copy of a block from the interior it writes, periodically, as M0's boundaries are.
//!
//! `--set key=value`, before or after the configuration's path, overrides one value, or
//! supplies one the file lacks (`crate::config`). A problem's schema lists the keys of the solver
//! (`crate::time_loop::SOLVER_KEYS`) and of the command line ([`CLI_KEYS`]), and its own.
//!
//! An error stops the command, which writes it to stderr as one line that starts with `ERROR`
//! (`crate::diagnostics`) and exits with a failure. [`execute`] runs a command in process, with
//! its own streams, for tests.
//!
//! **Allocation.** [`Run::init`] allocates everything the run needs: the solver, the output
//! writer, a path buffer of [`PATH_BYTES`] for the files' paths, the diagnostics' buffers, and
//! the scratch arrays that an output and a line of totals are gathered in. [`Run::complete`]
//! then allocates nothing unless it fails (ADR-0003). Each file name is at most
//! [`OUTPUT_NAME_BYTES_MAX`] bytes, so that every path fits the buffer and stays under the 384
//! bytes that `crate::output` opens without allocating.

use core::any::type_name;
use core::fmt::{self, Write as _};
use core::ops::Range;
use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, RowPosition, VariableIndex};
use kernels::advection::Advection;
use mesh::block::{Block, BlockMut};
use mesh::ghost::PeriodicFill;

use crate::build_fields::BuildFields;
use crate::config::{Config, ConfigError, Input, Key, Kind};
use crate::diagnostics::{ErrorWriter, StepRecord, StepWriter, conservation_total};
use crate::output::{self, BlockNumber, OutputError, Writer};
use crate::problem::{Problem, SystemOf, Variables};
use crate::time_loop::{
    InitError, OUTPUT_DIRECTORY_BYTES_LIMIT, OUTPUT_NAME_BYTES_MAX, SOLVER_KEYS, STEPS_MAX, Solver,
    StepError, schema_holds_solver_keys,
};

/// The simulation time between outputs: positive.
pub const KEY_OUTPUT_INTERVAL: Key = Key {
    name: "output.time_interval",
    kind: Kind::Float,
    meaning: "the simulation time between outputs",
};

/// The steps between lines of diagnostics: from 1 to `u32::MAX`.
pub const KEY_DIAGNOSTICS_INTERVAL: Key = Key {
    name: "diagnostics.step_interval",
    kind: Kind::Integer,
    meaning: "the steps between lines of diagnostics",
};

/// The keys that the command line reads. A problem's schema lists each of them.
pub const CLI_KEYS: [Key; 2] = [KEY_OUTPUT_INTERVAL, KEY_DIAGNOSTICS_INTERVAL];

/// The file in the output directory that the diagnostics are written to.
pub const DIAGNOSTICS_NAME: &str = "diagnostics.jsonl";

/// The start of every output's file name, before its number.
pub const OUTPUT_PREFIX: &str = "output-";

/// The end of every output's file name, after its number.
pub const OUTPUT_SUFFIX: &str = ".nami";

/// The longest file name of an output: the one with the largest number.
pub const OUTPUT_NAME_LONGEST: &str = "output-4294967295.nami";

/// The bytes of the buffer that holds a file's path: the longest directory that init accepts, a
/// separator and the longest name.
pub const PATH_BYTES: u32 = OUTPUT_DIRECTORY_BYTES_LIMIT + OUTPUT_NAME_BYTES_MAX;

/// The bound on the numbers of a run's outputs, counted from 0: the loop over the outputs ends
/// below it. A run refuses an output interval that fits more than `OUTPUTS_MAX - 2` times in
/// the end time, which leaves a number for the end time's output and one for rounding in the
/// output times.
const OUTPUTS_MAX: u32 = u32::MAX;

/// What the usage error says, after what was wrong.
const USAGE: &str =
    "usage: run <config> [--set key=value]... or check <config> [--set key=value]...";

/// The names that diagnostics give an equation system's variables, in variable order.
pub trait VariableNames: Variables {
    /// One name per variable: lowercase ASCII letters, digits and underscores.
    const NAMES: &'static [&'static str];
}

impl VariableNames for Advection {
    const NAMES: &'static [&'static str] = &["u"];
}

/// How a command ended: the process's exit status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The command did what it was asked.
    Success,
    /// The command wrote an `ERROR` line and stopped.
    Failure,
}

/// A command that failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandError {
    /// What went wrong, for code that reacts to it.
    pub reason: CommandReason,
    /// One line: what went wrong and the fix.
    pub message: Box<str>,
}

/// What went wrong in a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandReason {
    /// The command line is not `run` or `check`, a configuration and `--set`s.
    Usage,
    /// The configuration file could not be read.
    Read,
    /// The configuration is refused: by its parser, by the solver or by the command line.
    Configuration,
    /// A step went wrong.
    Step,
    /// An output, the diagnostics file or the output directory could not be written.
    Write,
}

/// The command that the command line asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    /// Run to the end time.
    Run,
    /// Validate without running.
    Check,
}

/// The command line, read.
#[derive(Debug)]
struct Arguments<'text> {
    /// The command.
    command: Command,
    /// The configuration file's path.
    file: &'text str,
    /// The `key=value` text of each `--set`, in order.
    overrides: Box<[&'text str]>,
}

/// The intervals of a run's outputs and diagnostics, checked.
#[derive(Clone, Copy, Debug)]
struct Intervals {
    /// The simulation time between outputs: positive and finite.
    output_time_interval: f64,
    /// The steps between lines of diagnostics: positive.
    diagnostics_step_interval: u32,
}

/// A run, initialised: the solver and everything that writes its outputs and diagnostics.
pub struct Run<P: Problem>
where
    SystemOf<P::Combination>: VariableNames,
{
    /// The solver.
    solver: Solver<P>,
    /// The intervals of the outputs and diagnostics.
    intervals: Intervals,
    /// The writer of every output.
    writer: Writer,
    /// The path of the file being opened, with room for [`PATH_BYTES`] bytes.
    path: String,
    /// The writer of the diagnostics file.
    diagnostics: StepWriter<BufWriter<File>>,
    /// One block's values, ghost cells included, gathered for an output.
    values: Box<[f64]>,
    /// Fills the ghost cells of a gathered block periodically from its interior, so that an
    /// output holds the ghost cells of the state it records, before the first step too.
    fill: PeriodicFill,
    /// One variable's interior cells of one block, gathered for its conservation total.
    cells: Box<[f64]>,
    /// The conservation total of each variable, for a line of diagnostics.
    totals: Box<[f64]>,
}

impl<P: Problem> fmt::Debug for Run<P>
where
    SystemOf<P::Combination>: VariableNames,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let capacity = usize::try_from(PATH_BYTES).expect("a u32 fits in usize");
        assert!(self.path.capacity() >= capacity, "the path buffer holds the longest path");
        f.debug_struct("Run")
            .field("solver", &self.solver)
            .field("intervals", &self.intervals)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl From<Status> for ExitCode {
    fn from(status: Status) -> Self {
        match status {
            Status::Success => Self::SUCCESS,
            Status::Failure => Self::FAILURE,
        }
    }
}

impl CommandError {
    /// An error for `reason` with the one-line `message`.
    fn new(reason: CommandReason, message: String) -> Self {
        assert!(!message.is_empty(), "a command error has a message");
        assert!(!message.contains('\n'), "a command error's message is one line");
        Self { reason, message: message.into_boxed_str() }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(!self.message.is_empty(), "a command error has a message");
        assert!(!self.message.contains('\n'), "a command error's message is one line");
        f.write_str(&self.message)
    }
}

impl Error for CommandError {}

impl From<ConfigError> for CommandError {
    /// The parser's error, whose message names the file already.
    fn from(error: ConfigError) -> Self {
        assert!(!error.message.is_empty(), "a configuration error has a message");
        Self::new(CommandReason::Configuration, error.message.into_string())
    }
}

impl From<StepError> for CommandError {
    fn from(error: StepError) -> Self {
        assert!(!error.message.is_empty(), "a step error has a message");
        Self::new(CommandReason::Step, error.message.into_string())
    }
}

impl From<OutputError> for CommandError {
    /// The output's error, whose message names its path already.
    fn from(error: OutputError) -> Self {
        assert!(!error.message.is_empty(), "an output error has a message");
        Self::new(CommandReason::Write, error.message.into_string())
    }
}

/// Runs the command that the process's arguments ask for, with stdout and stderr, and returns
/// its exit status: what a problem binary's `main` returns.
pub fn main<P: Problem>(problem: P) -> ExitCode
where
    SystemOf<P::Combination>: VariableNames,
{
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let read: Option<Vec<&str>> = arguments.iter().map(|argument| argument.to_str()).collect();
    read.map_or_else(not_utf8, |texts| {
        execute(problem, &texts, io::stdout().lock(), io::stderr().lock()).into()
    })
}

/// Reports, on stderr, a command line that is not UTF-8, and returns the failure.
fn not_utf8() -> ExitCode {
    let mut errors = ErrorWriter::new(io::stderr().lock());
    // Stderr is where a failure to write is reported, so a failure to write there has nowhere
    // to go.
    drop(errors.write_error(format_args!("an argument is not UTF-8; {USAGE}")));
    ExitCode::FAILURE
}

/// Runs the command that `arguments` ask for, without the program's name, and returns how it
/// ended. A report goes to `report`, and an error to `errors` as one `ERROR` line.
pub fn execute<P, Report, Errors>(
    problem: P,
    arguments: &[&str],
    report: Report,
    errors: Errors,
) -> Status
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Report: Write,
    Errors: Write,
{
    assert!(schema_holds_solver_keys(P::SCHEMA), "a problem's schema lists SOLVER_KEYS");
    assert!(schema_holds_cli_keys(P::SCHEMA), "a problem's schema lists CLI_KEYS");
    let mut error_writer = ErrorWriter::new(errors);
    match command_run(problem, arguments, report) {
        Ok(()) => Status::Success,
        Err(error) => {
            // The `ERROR` line is the report of last resort: a failure to write it has nowhere
            // to go.
            drop(error_writer.write_error(format_args!("{error}")));
            Status::Failure
        }
    }
}

/// Whether `schema` lists every key of [`CLI_KEYS`], each with its kind.
#[must_use]
pub fn schema_holds_cli_keys(schema: &[Key]) -> bool {
    assert!(!schema.is_empty(), "a schema has keys");
    let distinct =
        CLI_KEYS.iter().all(|key| SOLVER_KEYS.iter().all(|solver| solver.name != key.name));
    assert!(distinct, "the command line reads keys of its own, not the solver's");
    CLI_KEYS.iter().all(|key| schema.contains(key))
}

/// Reads the arguments and the configuration, and runs the command.
fn command_run<P, Report>(
    problem: P,
    arguments: &[&str],
    mut report: Report,
) -> Result<(), CommandError>
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Report: Write,
{
    let parsed = arguments_parse(arguments)?;
    let text = fs::read_to_string(parsed.file).map_err(|error| {
        let message = format!(
            "{}: {error}: check that the path names a configuration file that you may read",
            echo(parsed.file)
        );
        CommandError::new(CommandReason::Read, message)
    })?;
    let input = Input { file: parsed.file, text: &text, overrides: &parsed.overrides };
    let config = Config::parse(input, P::SCHEMA)?;
    let refused = |message: &str| {
        CommandError::new(CommandReason::Configuration, format!("{}: {message}", echo(parsed.file)))
    };
    let line = match parsed.command {
        Command::Check => {
            let solver = Solver::init(&config, problem).map_err(|error| refused(&error.message))?;
            assert_eq!(solver.steps().value(), 0, "a check takes no step");
            let Intervals { .. } =
                intervals_read(&config, solver.end_time()).map_err(|message| refused(&message))?;
            format!("{}: valid", echo(parsed.file))
        }
        Command::Run => {
            let run = Run::init(&config, problem).map_err(|error| match error.reason {
                CommandReason::Configuration => refused(&error.message),
                CommandReason::Usage
                | CommandReason::Read
                | CommandReason::Step
                | CommandReason::Write => error,
            })?;
            let directory = Box::<str>::from(run.solver.output_directory());
            let (time, steps) = run.complete()?;
            format!(
                "{}: reached time {time:e} in {steps} steps; outputs in {}",
                echo(parsed.file),
                echo(&directory)
            )
        }
    };
    assert!(!line.contains('\n'), "the report is one line");
    writeln!(report, "{line}").map_err(|error| {
        CommandError::new(CommandReason::Write, format!("stdout: {error}: check the stream"))
    })
}

/// Reads the command, the configuration's path and the `--set`s.
fn arguments_parse<'text>(arguments: &[&'text str]) -> Result<Arguments<'text>, CommandError> {
    let usage =
        |problem: &str| CommandError::new(CommandReason::Usage, format!("{problem}; {USAGE}"));
    let Some((&command_text, rest)) = arguments.split_first() else {
        return Err(usage("no command"));
    };
    let command = match command_text {
        "run" => Command::Run,
        "check" => Command::Check,
        other => return Err(usage(&format!("unknown command `{}`", echo(other)))),
    };
    let mut path = None;
    let mut overrides = Vec::new();
    let mut remaining = rest.iter();
    for _ in 0..rest.len() {
        let Some(&argument) = remaining.next() else {
            break;
        };
        match argument {
            "--set" => {
                let Some(&assignment) = remaining.next() else {
                    return Err(usage("`--set` needs a `key=value` after it"));
                };
                overrides.push(assignment);
            }
            option if option.starts_with('-') => {
                return Err(usage(&format!("unknown option `{}`", echo(option))));
            }
            configuration => {
                if let Some(first) = path.replace(configuration) {
                    let problem = format!(
                        "a second configuration `{}` after `{}`",
                        echo(configuration),
                        echo(first)
                    );
                    return Err(usage(&problem));
                }
            }
        }
    }
    assert!(remaining.next().is_none(), "every argument is read");
    let Some(file) = path.filter(|text| !text.is_empty()) else {
        return Err(usage("no configuration file"));
    };
    assert_eq!(
        arguments.len(),
        2 + 2 * overrides.len(),
        "every argument is the command, the configuration or a `--set` with its value"
    );
    Ok(Arguments { command, file, overrides: overrides.into_boxed_slice() })
}

/// Reads and checks the intervals of the outputs and the diagnostics, for a run that ends at
/// `end`. A refusal is a message that names the key, the allowed range and the fix.
fn intervals_read(config: &Config, end: f64) -> Result<Intervals, String> {
    assert!(end > 0.0, "the solver checked that the end time is positive: {end}");
    assert!(end.is_finite(), "the solver checked that the end time is finite: {end}");
    let output = config.float(KEY_OUTPUT_INTERVAL.name);
    let name = KEY_OUTPUT_INTERVAL.name;
    if output <= 0.0 {
        return Err(format!(
            "{name} = {output} is not positive; set the simulation time between outputs, above 0"
        ));
    }
    let intervals = end / output;
    let intervals_max = OUTPUTS_MAX - 2;
    if intervals > f64::from(intervals_max) {
        return Err(format!(
            "{name} = {output} fits about {intervals:e} times in time.end = {end}, more than the \
             {intervals_max} output intervals a run may have; raise {name}"
        ));
    }
    let steps = config.integer(KEY_DIAGNOSTICS_INTERVAL.name);
    let Some(diagnostics) = u32::try_from(steps).ok().filter(|&interval| interval > 0) else {
        return Err(format!(
            "{} = {steps} is outside 1 to {}; set the steps between lines of diagnostics",
            KEY_DIAGNOSTICS_INTERVAL.name,
            u32::MAX,
        ));
    };
    assert!(output.is_finite(), "a float of the configuration is finite");
    Ok(Intervals { output_time_interval: output, diagnostics_step_interval: diagnostics })
}

/// Writes `directory`, a separator and the file name that `name` formats into `path`, which
/// does not grow: the name is at most [`OUTPUT_NAME_BYTES_MAX`] bytes.
fn path_set(path: &mut String, directory: &str, name: fmt::Arguments<'_>) {
    let capacity = path.capacity();
    let limit = usize::try_from(OUTPUT_DIRECTORY_BYTES_LIMIT).expect("a u32 fits in usize");
    assert!(directory.len() < limit, "the solver checked the directory's length: {directory}");
    path.clear();
    path.push_str(directory);
    path.push('/');
    let start = path.len();
    path.write_fmt(name).expect("writing to a String cannot fail");
    let length = u32::try_from(path.len() - start).expect("a name's length fits in u32");
    assert!(
        length <= OUTPUT_NAME_BYTES_MAX,
        "a file name is at most OUTPUT_NAME_BYTES_MAX: {path}"
    );
    assert_eq!(path.capacity(), capacity, "the path buffer does not grow after init");
}

/// Writes the path of the output numbered `number` in `directory` into `path`: its name is
/// [`OUTPUT_PREFIX`], the number in at least five digits, and [`OUTPUT_SUFFIX`].
fn output_path_set(path: &mut String, directory: &str, number: u32) {
    path_set(path, directory, format_args!("{OUTPUT_PREFIX}{number:05}{OUTPUT_SUFFIX}"));
    assert!(path.ends_with(OUTPUT_SUFFIX), "an output's name ends with its suffix: {path}");
    assert!(path.len() > directory.len() + OUTPUT_PREFIX.len(), "the name follows the directory");
}

impl Intervals {
    /// The time of the output numbered `number`, in a run that ends at `end`: `number` output
    /// intervals, or the end time when that is not earlier than the float just below the end
    /// time. The output before the end time is then always more than one float earlier, and
    /// never joined to it by a step of an ulp.
    fn output_time(self, number: u32, end: f64) -> f64 {
        assert!(
            self.output_time_interval > 0.0,
            "the output interval is positive: {}",
            self.output_time_interval
        );
        assert!(end > 0.0, "the end time is positive: {end}");
        let time = f64::from(number) * self.output_time_interval;
        if time.next_up() >= end { end } else { time }
    }
}

/// The positions of an axis's interior cells.
fn interior_span(extent: AxisExtent) -> Range<u32> {
    assert!(extent.interior.value() > 0, "an axis has an interior cell");
    let inactive = extent.interior.value() == 1;
    assert!(!inactive || extent.ghosts.value() == 0, "an inactive axis has no ghost cells");
    assert!(
        extent.ghosts.value() <= extent.interior.value(),
        "the periodic fill copies the ghost cells from the interior, which holds as many"
    );
    let start = extent.ghosts.value();
    start..start + extent.interior.value()
}

/// The positions of every cell of an axis, ghost cells included.
fn cells_span(extent: AxisExtent) -> Range<u32> {
    let end = extent.interior.value() + 2 * extent.ghosts.value();
    assert!(end > 0, "an axis has a cell");
    assert!(end >= 3 * extent.ghosts.value(), "an axis holds at least as many cells as ghosts");
    0..end
}

/// Copies the values of `variable` of the interior cells of `block` into `cells`, in the
/// block's order, x fastest.
fn interior_gather(block: &Block<'_>, variable: VariableIndex, cells: &mut [f64]) {
    let extents = block.layout().shape().extents();
    let interior_cells =
        [extents.row, extents.along_y, extents.along_z].map(|axis| axis.interior.value());
    let count = interior_cells.iter().product::<u32>();
    assert_eq!(CellCount::from_usize(cells.len()).value(), count, "the cells fit the interior");
    let row_span = interior_span(extents.row);
    let mut chunks = cells.chunks_exact_mut(extents.row.interior.to_usize());
    for along_z in interior_span(extents.along_z).map(CellIndex::new) {
        for along_y in interior_span(extents.along_y).map(CellIndex::new) {
            let row = block.state().row(variable, RowPosition { along_y, along_z });
            let interior =
                CellIndex::new(row_span.start).to_usize()..CellIndex::new(row_span.end).to_usize();
            let chunk = chunks.next().expect("the cells hold every interior row");
            chunk.copy_from_slice(row.get(interior).expect("the interior lies within the row"));
        }
    }
    assert!(chunks.next().is_none(), "every interior row is gathered");
    assert!(chunks.into_remainder().is_empty(), "the cells hold whole rows");
}

/// Copies every value of `block`, ghost cells included, into `values`, in the block's storage
/// order `[var][k][j][i]` (`base::rows`).
fn block_gather(block: &Block<'_>, values: &mut [f64]) {
    let layout = block.layout();
    let extents = layout.shape().extents();
    assert_eq!(CellCount::from_usize(values.len()), layout.values(), "the values fit the block");
    let mut rows = values.chunks_exact_mut(layout.shape().row_length().to_usize());
    for variable in (0..layout.variables().value()).map(VariableIndex::new) {
        for along_z in cells_span(extents.along_z).map(CellIndex::new) {
            for along_y in cells_span(extents.along_y).map(CellIndex::new) {
                let row = block.state().row(variable, RowPosition { along_y, along_z });
                rows.next().expect("the values hold every row").copy_from_slice(row);
            }
        }
    }
    assert!(rows.next().is_none(), "every row is gathered");
}

impl<P: Problem> Run<P>
where
    SystemOf<P::Combination>: VariableNames,
{
    /// Initialises the solver, checks the intervals, creates the output directory and the
    /// diagnostics file, and allocates everything that writing the outputs and diagnostics
    /// needs.
    ///
    /// # Errors
    ///
    /// [`CommandReason::Configuration`] for a value that the solver or the command line refuses,
    /// [`CommandReason::Write`] when the output directory or the diagnostics file cannot be
    /// created.
    pub fn init(config: &Config, problem: P) -> Result<Self, CommandError> {
        let configuration =
            |message: String| CommandError::new(CommandReason::Configuration, message);
        let solver = Solver::init(config, problem)
            .map_err(|error: InitError| configuration(error.message.into_string()))?;
        let intervals = intervals_read(config, solver.end_time()).map_err(configuration)?;
        let directory = solver.output_directory();
        fs::create_dir_all(directory).map_err(|error| {
            let message =
                format!("{}: {error}: check that the directory can be created", echo(directory));
            CommandError::new(CommandReason::Write, message)
        })?;

        let layouts: Vec<_> = solver
            .blocks()
            .map(|(_, block)| output::BlockLayout {
                extents: block.layout().shape().extents(),
                variables: block.layout().variables(),
            })
            .collect();
        // Several blocks need ADR-0039's exact accumulator to add their conservation totals.
        assert_eq!(layouts.len(), 1, "M0 runs one block");
        let (_, block) = solver.blocks().next().expect("a solver holds a block");
        let layout = block.layout();
        let writer = Writer::new(
            &BuildFields::current(),
            type_name::<P::Combination>(),
            &config.to_toml(),
            &layouts,
        );
        let mut path = String::with_capacity(usize::try_from(PATH_BYTES).expect("a u32 fits"));
        path_set(&mut path, directory, format_args!("{DIAGNOSTICS_NAME}"));
        let file = File::create(&path).map_err(|error| {
            let message = format!("{}: {error}: check that the directory is writable", echo(&path));
            CommandError::new(CommandReason::Write, message)
        })?;
        let names = <SystemOf<P::Combination> as VariableNames>::NAMES;
        let variables = <SystemOf<P::Combination> as Variables>::COUNT;
        assert_eq!(
            CellCount::from_usize(names.len()).value(),
            variables.value(),
            "one name per variable"
        );
        let extents = layout.shape().extents();
        let interior = extents.row.interior.value()
            * extents.along_y.interior.value()
            * extents.along_z.interior.value();
        let run = Self {
            values: vec![f64::NAN; layout.values().to_usize()].into_boxed_slice(),
            cells: vec![f64::NAN; CellCount::new(interior).to_usize()].into_boxed_slice(),
            totals: vec![f64::NAN; names.len()].into_boxed_slice(),
            diagnostics: StepWriter::new(BufWriter::new(file), names, &[]),
            fill: PeriodicFill::new(layout),
            solver,
            intervals,
            writer,
            path,
        };
        assert!(run.values.len() >= run.cells.len(), "a block holds its interior");
        Ok(run)
    }

    /// Runs to the end time, writing the outputs and the diagnostics, and returns the time and
    /// the steps reached. It allocates nothing unless it fails.
    ///
    /// # Errors
    ///
    /// [`CommandReason::Step`] for a step that went wrong or a run past [`STEPS_MAX`] steps,
    /// [`CommandReason::Write`] when an output or the diagnostics cannot be written.
    pub fn complete(mut self) -> Result<(f64, u32), CommandError> {
        let end = self.solver.end_time();
        assert_eq!(self.solver.steps().value(), 0, "a run completes from its initial state");
        for number in 0..OUTPUTS_MAX {
            let target = self.intervals.output_time(number, end);
            self.advance_to(target)?;
            self.output_write(number)?;
            if target >= end {
                assert_eq!(self.solver.time().to_bits(), end.to_bits(), "the run ends at time.end");
                let reached = (self.solver.time(), self.solver.steps().value());
                assert!(reached.1 > 0, "a run to a positive end time takes a step");
                self.diagnostics_finish()?;
                return Ok(reached);
            }
        }
        panic!("init leaves an output number below {OUTPUTS_MAX} for time.end");
    }

    /// Steps to exactly `target`, writing the diagnostics every interval and after the step that
    /// reaches the end time.
    fn advance_to(&mut self, target: f64) -> Result<(), CommandError> {
        assert!(target >= self.solver.time(), "a run never goes back in time: {target}");
        let end = self.solver.end_time();
        for _ in self.solver.steps().value()..STEPS_MAX {
            if self.solver.time() >= target {
                return Ok(());
            }
            let time_step = self.solver.step(target)?;
            assert!(self.solver.time() <= target, "a step never passes the time it goes toward");
            let steps = self.solver.steps().value();
            if steps.is_multiple_of(self.intervals.diagnostics_step_interval)
                || self.solver.time() >= end
            {
                self.diagnostics_write(time_step)?;
            }
        }
        if self.solver.time() >= target {
            return Ok(());
        }
        let message = format!(
            "the run took {STEPS_MAX} steps, the most a run may take, before time {target:e}; \
             raise time.courant, or lower time.end or the cells"
        );
        Err(CommandError::new(CommandReason::Step, message))
    }

    /// Writes the output numbered `number`, of the state reached.
    fn output_write(&mut self, number: u32) -> Result<(), CommandError> {
        output_path_set(&mut self.path, self.solver.output_directory(), number);
        let steps = u64::from(self.solver.steps().value());
        let file = self.writer.create(Path::new(&self.path), self.solver.time(), steps)?;
        let mut written = 0_u32;
        for (block_number, (_, block)) in (0..u32::MAX).zip(self.solver.blocks()) {
            block_gather(&block, &mut self.values);
            // M0's boundaries are periodic, the only kind `Solver::init` sets up.
            let mut gathered = BlockMut::new(block.layout(), block.geometry(), &mut self.values);
            self.fill.fill(&mut gathered);
            file.write_block(BlockNumber::new(block_number), &self.values)?;
            written += 1;
        }
        assert_eq!(written, 1, "M0 runs one block, as init checked");
        file.finish()?;
        Ok(())
    }

    /// Writes the diagnostics line of the step just taken, of length `time_step`.
    fn diagnostics_write(&mut self, time_step: f64) -> Result<(), CommandError> {
        let mut blocks = self.solver.blocks();
        let (_, block) = blocks.next().expect("a solver holds a block");
        // Several blocks need ADR-0039's exact accumulator to add their totals.
        assert!(blocks.next().is_none(), "M0 runs one block");
        let geometry = block.geometry();
        let volume = geometry.row.spacing * geometry.along_y.spacing * geometry.along_z.spacing;
        assert!(volume > 0.0, "the cell volume is positive, not underflowed: {volume}");
        for (variable, total) in (0..u32::MAX).map(VariableIndex::new).zip(&mut self.totals) {
            interior_gather(&block, variable, &mut self.cells);
            *total = conservation_total(&self.cells, volume);
        }
        let record = StepRecord {
            step: u64::from(self.solver.steps().value()),
            time: self.solver.time(),
            time_step,
            totals: &self.totals,
            activations: &[],
        };
        assert!(record.step > 0, "diagnostics follow a step");
        let directory = self.solver.output_directory();
        self.diagnostics.write_step(&record).map_err(|error| diagnostics_error(directory, &error))
    }

    /// Flushes the diagnostics file to the disk.
    fn diagnostics_finish(self) -> Result<(), CommandError> {
        let Self { solver, diagnostics, .. } = self;
        let refused = |error: io::Error| diagnostics_error(solver.output_directory(), &error);
        let end = (solver.time().to_bits(), solver.end_time().to_bits());
        assert_eq!(end.0, end.1, "the diagnostics are finished at the end time");
        let mut sink = diagnostics.into_sink();
        sink.flush().map_err(refused)?;
        sink.get_ref().sync_all().map_err(refused)
    }
}

/// The error for the diagnostics file in `directory`, which `error` refused.
fn diagnostics_error(directory: &str, error: &io::Error) -> CommandError {
    assert!(!directory.is_empty(), "the solver checked that the directory is named");
    let message = format!(
        "{}/{DIAGNOSTICS_NAME}: {error}: check that the directory exists, is writable \
         and has space",
        echo(directory)
    );
    CommandError::new(CommandReason::Write, message)
}

/// The user's `text` as a message quotes it: control characters escaped, so that the message
/// stays one line, and everything else as written. Arguments, paths and the output directory
/// are the user's, and may hold a line break.
fn echo(text: &str) -> String {
    let mut echoed = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() {
            echoed.extend(character.escape_debug());
        } else {
            echoed.push(character);
        }
    }
    assert!(!echoed.contains('\n'), "an echo holds no line break");
    assert!(echoed.len() >= text.len(), "escaping never shortens the text");
    echoed
}

#[cfg(test)]
mod tests {
    use super::{
        Command, CommandReason, DIAGNOSTICS_NAME, Intervals, OUTPUT_NAME_LONGEST, PATH_BYTES,
        arguments_parse, output_path_set,
    };
    use crate::time_loop::{OUTPUT_DIRECTORY_BYTES_LIMIT, OUTPUT_NAME_BYTES_MAX};

    // Goal: the longest file name a run writes, the output numbered `u32::MAX`, is at most
    // `OUTPUT_NAME_BYTES_MAX` bytes, and with the longest directory that init accepts its path
    // fits the path buffer without growing it, below the 384 bytes `crate::output` opens.
    #[test]
    fn the_longest_file_name_fits_beside_the_longest_directory() {
        let bytes = |count: u32| usize::try_from(count).expect("a u32 fits in usize");
        let directory = "d".repeat(bytes(OUTPUT_DIRECTORY_BYTES_LIMIT - 1));
        let mut path = String::with_capacity(bytes(PATH_BYTES));

        output_path_set(&mut path, &directory, u32::MAX);
        let name = path.strip_prefix(&format!("{directory}/")).expect("the directory comes first");
        assert_eq!(name, OUTPUT_NAME_LONGEST, "the largest number gives the longest name");
        assert!(name.len() <= bytes(OUTPUT_NAME_BYTES_MAX), "{name} is too long");
        assert!(DIAGNOSTICS_NAME.len() <= name.len(), "the diagnostics' name is shorter");
        assert!(path.len() < 384, "the path is shorter than output's limit: {}", path.len());
        assert_eq!(path.capacity(), bytes(PATH_BYTES), "the buffer did not grow");
    }

    // Goal: an output's number has at least five digits, so that a directory's listing sorts
    // the outputs of a short run in order.
    #[test]
    fn output_names_have_five_digits_at_least() {
        let mut path = String::with_capacity(64);
        output_path_set(&mut path, "out", 7);
        assert_eq!(path, "out/output-00007.nami", "the number is padded to five digits");
    }

    // Goal: the outputs are at whole multiples of the interval and at the end time, and a
    // multiple that rounds to the float just below the end time is the end time's output, so
    // that no step of an ulp joins two outputs. With end 0.11 and interval 0.011, 10 × 0.011
    // is 0.10999999999999999, the float below 0.11.
    #[test]
    fn output_times_are_multiples_of_the_interval_and_the_end() {
        let (end, interval) = (0.11_f64, 0.011_f64);
        let tenth = 10.0 * interval;
        assert_eq!(tenth.next_up().to_bits(), end.to_bits(), "the example rounds to just below");
        let intervals = Intervals { output_time_interval: interval, diagnostics_step_interval: 1 };
        let times = [0, 1, 9, 10].map(|number| intervals.output_time(number, end).to_bits());
        let expected = [0.0, interval, 9.0 * interval, end].map(f64::to_bits);
        assert_eq!(times, expected, "the tenth output is the end time's");
        let quarters = Intervals { output_time_interval: 0.25, diagnostics_step_interval: 1 };
        let at_end = quarters.output_time(4, 1.0);
        assert_eq!(at_end.to_bits(), 1.0_f64.to_bits(), "a multiple at the end is the end");
        assert_eq!(quarters.output_time(5, 1.0).to_bits(), 1.0_f64.to_bits(), "none past the end");
    }

    // Goal: the command line is a command, one configuration and any `--set key=value`, before
    // or after the configuration, in order.
    #[test]
    fn arguments_are_a_command_a_configuration_and_overrides() {
        let arguments = ["run", "--set", "time.end=2.0", "run.toml", "--set", "time.courant=0.5"];
        let parsed = arguments_parse(&arguments).expect("the arguments are well formed");
        assert_eq!(parsed.command, Command::Run, "the command");
        assert_eq!(parsed.file, "run.toml", "the configuration");
        assert_eq!(&*parsed.overrides, ["time.end=2.0", "time.courant=0.5"], "the overrides");
        let checked = arguments_parse(&["check", "run.toml"]).expect("a check is well formed");
        assert_eq!(checked.command, Command::Check, "the command");
        assert!(checked.overrides.is_empty(), "no override");
    }

    // Goal: every malformed command line is a usage error that says what is wrong and shows
    // the usage.
    #[test]
    fn malformed_arguments_are_usage_errors() {
        let cases: [(&[&str], &str); 7] = [
            (&[], "no command"),
            (&["restart", "a.toml"], "unknown command `restart`"),
            (&["run"], "no configuration file"),
            (&["run", ""], "no configuration file"),
            (&["run", "a.toml", "b.toml"], "a second configuration `b.toml`"),
            (&["check", "a.toml", "--set"], "`--set` needs a `key=value` after it"),
            (&["check", "--verbose", "a.toml"], "unknown option `--verbose`"),
        ];
        for (arguments, problem) in cases {
            let error = arguments_parse(arguments).expect_err("the arguments are malformed");
            assert_eq!(error.reason, CommandReason::Usage, "{arguments:?}");
            assert!(error.message.starts_with(problem), "{arguments:?}: {}", error.message);
            assert!(error.message.contains("usage: run <config>"), "{}", error.message);
        }
    }
}
