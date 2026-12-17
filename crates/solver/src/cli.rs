//! The command line of a problem binary: `run <config>`, `check <config>` and
//! `restart <checkpoint>`, each with `--set key=value` overrides (ADR-0041, point 2).
//!
//! A problem crate is a binary whose `main` calls [`main`] with its problem, or
//! [`main_compiled`] with the combinations it compiles ([`Compiled`]) (ADR-0037):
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
//! - `restart <checkpoint>` goes on from an output of an earlier run (`crate::restart`). It reads
//!   the configuration from the output's header, with the `--set`s over it, which may change only
//!   the keys of [`RESTART_KEYS`]: `--set time.end=<time>` runs a run that was stopped at its end
//!   time on to a later one, and `--set output.directory=<directory>` writes somewhere else. It
//!   refuses a checkpoint whose build differs in a field that affects bits, unless given
//!   `--allow-different-build`, which cannot override another format version. It writes each output
//!   of the schedule from the one that `Intervals::output_after` gives for the checkpoint's time,
//!   under the number a run from time 0 gives it, and refuses a restart whose first output would
//!   replace the checkpoint's file. In the diagnostics file of its output directory it keeps the
//!   lines of the steps before the checkpoint's, and that step's own line only when the step falls
//!   on the diagnostics interval, cuts the rest, and appends its own
//!   (`crate::restart::diagnostics_kept`). The file is then the uninterrupted run's when the
//!   checkpoint is a state that run passes through, and the restart writes into the directory of
//!   the run that wrote it with that run's `diagnostics.step_interval`; `diagnostics_kept` names
//!   the cases where it is not.
//!
//! An output holds each block with its ghost cells (`crate::output`). The solver fills them only
//! within a step, from the state before its update, so each output fills the ghost cells of its
//! own copy of a block from the interior it writes, periodically, as M0's boundaries are.
//!
//! `--set key=value`, before or after the configuration's path, overrides one value, or
//! supplies one the file lacks (`crate::config`). A problem's schema lists the keys of the solver
//! (`crate::time_loop::SOLVER_KEYS`) and of the command line ([`CLI_KEYS`]), and its own.
//!
//! **The combination** (ADR-0035, point 2). A binary that compiles several combinations runs the
//! one that its configuration chooses at init with [`SCHEME_KEYS`]: `scheme.reconstruction`,
//! `scheme.riemann_solver` and `scheme.integrator`, each spelt as
//! `reference::combinations::TABLE` spells its component (`crate::problem::Named`), with no
//! default. A choice that the binary does not compile is a configuration error. It names the first
//! of those keys whose value no compiled combination has together with the values of the keys
//! before it, and lists the values that key may take there: `scheme.integrator = "SSP-RK2"` is
//! not compiled with `scheme.reconstruction = "donor cell"` and `scheme.riemann_solver = "LLF"`,
//! where it may only be `"forward Euler"`. `restart` chooses by the checkpoint's configuration,
//! whose `scheme` keys a `--set` cannot change, so it runs the checkpoint's combination. A
//! checkpoint whose configuration lacks them, from a build before the keys, is refused with an
//! error that says so and to rerun the problem. A binary of one problem ([`main`]) runs that
//! problem's combination and reads none of those keys, so its schema lists none of them: one
//! that does is a programmer error, which an assertion stops.
//!
//! An error stops the command, which writes it to stderr as one line that starts with `ERROR`
//! (`crate::diagnostics`) and exits with a failure. [`execute`] runs a command in process, with
//! its own streams, and [`command_line`] a whole command line, for tests. Both write their files
//! through a [`Disk`]: the [`FileSystem`] in a problem binary, and in a test a stand-in that
//! refuses a write, so that the test sees the command report it.
//!
//! **Allocation.** [`Run::init`] and [`Run::init_restart`] allocate everything the run needs: the
//! solver, the output writer, a path buffer of [`PATH_BYTES`] for the files' paths, the
//! diagnostics' buffers, and the scratch arrays that an output and a line of totals are gathered
//! in. [`Run::complete`] then allocates nothing unless it fails (ADR-0003). Each file name is at
//! most [`OUTPUT_NAME_BYTES_MAX`] bytes, so that every path fits the buffer and stays under the
//! `crate::output::PATH_BYTES_LIMIT` bytes that `crate::output` opens without allocating.

use core::any::type_name;
use core::fmt::{self, Write as _};
use core::ops::Range;
use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::ExitCode;

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, RowPosition, VariableIndex};
use kernels::advection::Advection;
use mesh::block::{Block, BlockMut};
use mesh::ghost::PeriodicFill;

use crate::build_fields::BuildFields;
use crate::config::{Config, ConfigError, Input, Key, Kind, Reason, echo};
use crate::diagnostics::{ErrorWriter, StepRecord, StepWriter, conservation_total};
use crate::output::{
    self, BlockNumber, Moment, Output, OutputError, Provenance, RESULTS_VERSION, Sink, Writer,
};
use crate::problem::{Problem, Scheme, Selectable, SystemOf, Variables};
use crate::restart::{self, Checkpoint, DifferentBuild, RestartError, Running};
use crate::time_loop::{
    InitError, KEY_BUDGET, KEY_END, KEY_OUTPUT_DIRECTORY, OUTPUT_DIRECTORY_BYTES_LIMIT,
    OUTPUT_NAME_BYTES_MAX, SOLVER_KEYS, STEPS_MAX, Solver, StepCount, StepError, all_rows,
    schema_holds_solver_keys,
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

/// The reconstruction of the combination that the configuration chooses.
pub const KEY_RECONSTRUCTION: Key = Key {
    name: "scheme.reconstruction",
    kind: Kind::Text,
    meaning: "the reconstruction, such as \"PLM MC\"",
};

/// The Riemann solver of the combination that the configuration chooses.
pub const KEY_RIEMANN_SOLVER: Key = Key {
    name: "scheme.riemann_solver",
    kind: Kind::Text,
    meaning: "the Riemann solver, such as \"HLLE\"",
};

/// The time integrator of the combination that the configuration chooses.
pub const KEY_INTEGRATOR: Key = Key {
    name: "scheme.integrator",
    kind: Kind::Text,
    meaning: "the time integrator, such as \"SSP-RK3\"",
};

/// The keys with which the configuration of a binary that compiles several combinations
/// chooses one ([`Compiled`]), in the order of the components of a [`Scheme`]. Its schema lists
/// each of them.
///
/// The schema of a problem run alone ([`main`]) lists none of them.
pub const SCHEME_KEYS: [Key; 3] = [KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER, KEY_INTEGRATOR];

/// What the assertion says of a problem run alone whose schema lists a key named as one of
/// [`SCHEME_KEYS`]: the problem runs its own combination, whatever that key would choose.
const ALONE_WITH_SCHEME_KEYS: &str = "a problem run alone lists no key named as one of \
    SCHEME_KEYS, which it would not read: a binary whose configuration chooses its combination \
    calls cli::main_compiled";

/// A component of a [`Scheme`], which one key of [`SCHEME_KEYS`] chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The reconstruction, which [`KEY_RECONSTRUCTION`] chooses.
    Reconstruction,
    /// The Riemann solver, which [`KEY_RIEMANN_SOLVER`] chooses.
    RiemannSolver,
    /// The time integrator, which [`KEY_INTEGRATOR`] chooses.
    Integrator,
}

impl Part {
    /// Every component, in the order of [`SCHEME_KEYS`].
    const ALL: [Self; 3] = [Self::Reconstruction, Self::RiemannSolver, Self::Integrator];

    /// The key that chooses the component.
    fn key(self) -> Key {
        let key = match self {
            Self::Reconstruction => KEY_RECONSTRUCTION,
            Self::RiemannSolver => KEY_RIEMANN_SOLVER,
            Self::Integrator => KEY_INTEGRATOR,
        };
        assert!(key.name.starts_with("scheme."), "a scheme's key lies in the scheme table");
        assert_eq!(key.kind, Kind::Text, "a scheme's key names its component as text");
        key
    }

    /// The component's name in `scheme`.
    fn component_of(self, scheme: Scheme<'static>) -> &'static str {
        let component = match self {
            Self::Reconstruction => scheme.reconstruction,
            Self::RiemannSolver => scheme.riemann_solver,
            Self::Integrator => scheme.integrator,
        };
        assert!(!component.is_empty(), "a compiled scheme names each component: {scheme}");
        component
    }
}

/// The keys that a `--set` on restart may change: those that cannot change the bits the run
/// computes, so that a restart gives the bits of the run it goes on from (ADR-0041, point 8).
///
/// `output.time_interval` is not one of them: a run shortens a step to reach each output time,
/// so the outputs' times decide the steps.
pub const RESTART_KEYS: [Key; 4] =
    [KEY_END, KEY_BUDGET, KEY_OUTPUT_DIRECTORY, KEY_DIAGNOSTICS_INTERVAL];

/// The file in the output directory that the diagnostics are written to.
pub const DIAGNOSTICS_NAME: &str = "diagnostics.jsonl";

/// The start of every output's file name, before its number.
pub const OUTPUT_PREFIX: &str = "output-";

/// The end of every output's file name, after its number.
pub const OUTPUT_SUFFIX: &str = ".nami";

/// The longest file name of an output: the one with the largest number.
pub const OUTPUT_NAME_LONGEST: &str = "output-4294967295.nami";

/// The bytes of the buffer that holds a file's path, 383.
///
/// That is the longest directory that init accepts, one byte under
/// [`OUTPUT_DIRECTORY_BYTES_LIMIT`], a separator and a name of at most
/// [`OUTPUT_NAME_BYTES_MAX`] bytes.
pub const PATH_BYTES: u32 = OUTPUT_DIRECTORY_BYTES_LIMIT + OUTPUT_NAME_BYTES_MAX;
const _: () = assert!(
    PATH_BYTES < output::PATH_BYTES_LIMIT,
    "the longest path stays under the bytes that an output opens without allocating"
);

/// The bound on the numbers of a run's outputs, counted from 0: the loop over the outputs ends
/// below it. A run refuses an output interval that fits more than `OUTPUTS_MAX - 2` times in
/// the end time, which leaves a number for the end time's output and one for rounding in the
/// output times.
const OUTPUTS_MAX: u32 = u32::MAX;

/// What the usage error says, after what was wrong.
const USAGE: &str = "usage: run <config> [--set key=value]... or check <config> [--set \
                     key=value]... or restart <checkpoint> [--set key=value]... \
                     [--allow-different-build]";

/// The option of `restart` that accepts a checkpoint of a different build.
const ALLOW_DIFFERENT_BUILD: &str = "--allow-different-build";

/// The names that diagnostics give an equation system's variables, in variable order.
pub trait VariableNames: Variables {
    /// One name per variable: lowercase ASCII letters, digits and underscores.
    const NAMES: &'static [&'static str];
}

impl VariableNames for Advection {
    const NAMES: &'static [&'static str] = &["u"];
}

/// The combinations that a problem binary compiles, of which its configuration chooses one at
/// init with [`SCHEME_KEYS`] (ADR-0035, point 2; ADR-0037, point 1). The binary's `main` calls
/// [`main_compiled`].
pub trait Compiled {
    /// Every key of the configuration: the solver's, the command line's, [`SCHEME_KEYS`] and
    /// the problem's own. Each problem that [`Compiled::offer_each`] hands over has this schema.
    const SCHEMA: &'static [Key];

    /// Hands `offer` the problem of each compiled combination, each combination once, in the
    /// same order every time.
    fn offer_each<O: Offer>(&self, offer: &mut O);
}

/// What [`Compiled::offer_each`] hands the problem of each compiled combination to: the command
/// line, which lists the compiled schemes, then runs the problem whose scheme the configuration
/// chooses.
pub trait Offer {
    /// Takes `problem`, the problem of one compiled combination.
    fn offer<P>(&mut self, problem: P)
    where
        P: Problem,
        P::Combination: Selectable,
        SystemOf<P::Combination>: VariableNames;
}

/// What a command runs: one problem ([`execute`]), or the compiled combination that the
/// configuration chooses ([`execute_compiled`]).
trait Runs {
    /// Every key of the configuration.
    const SCHEMA: &'static [Key];

    /// Runs `run` or `check` with the configuration, or `restart` from the checkpoint, that
    /// `parsed` names, on `disk`, and returns the report.
    fn command<Store: Disk>(
        self,
        parsed: &Arguments<'_>,
        disk: Store,
    ) -> Result<String, CommandError>;
}

/// One problem, whose type names its combination.
#[derive(Debug)]
struct Single<P>(P);

/// The combinations of a problem binary, of which the configuration chooses one.
#[derive(Debug)]
struct Chosen<C>(C);

/// What a command starts from, read before its combination is chosen.
#[derive(Debug)]
enum Task {
    /// `run` or `check`: the configuration, with the `--set`s.
    Configured(Config),
    /// `restart`: the checkpoint's output, whose build is not compared yet.
    Restarted(Output),
}

/// The [`Offer`] that counts the compiled combinations.
#[derive(Debug)]
struct Counted(u32);

/// The [`Offer`] that lists the schemes of the compiled combinations, in the binary's order.
#[derive(Debug)]
struct Schemes {
    /// The binary's schema, which the problem of each combination has.
    schema: &'static [Key],
    /// One slot per compiled combination, filled in the order of the offers, each scheme once.
    slots: Box<[Option<Scheme<'static>>]>,
}

/// The [`Offer`] that runs the command with the problem of the combination whose scheme the
/// configuration chooses.
struct Runner<'parsed, 'text, Store> {
    /// The chosen scheme, one of the compiled ones.
    scheme: Scheme<'static>,
    /// The command line.
    parsed: &'parsed Arguments<'text>,
    /// What the command starts from and the disk it writes to, until the chosen problem takes
    /// them.
    pending: Option<(Task, Store)>,
    /// The command's report or its error, once the chosen problem has run.
    report: Option<Result<String, CommandError>>,
}

/// A choice of [`SCHEME_KEYS`] that the binary does not compile: the first key whose value no
/// compiled scheme has together with the values of the keys before it.
#[derive(Debug)]
struct Uncompiled<'config> {
    /// The key.
    key: Key,
    /// Its value in the configuration.
    value: &'config str,
    /// The keys before it with their values, as `scheme.reconstruction = "donor cell"`, joined
    /// by ` and `: empty for the first key.
    with: String,
    /// The values that the compiled schemes give the key together with those keys, each once,
    /// in the binary's order, as alternatives: `"LLF" or "HLLE"`.
    allowed: String,
}

impl<P> Runs for Single<P>
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
{
    const SCHEMA: &'static [Key] = P::SCHEMA;

    fn command<Store: Disk>(
        self,
        parsed: &Arguments<'_>,
        disk: Store,
    ) -> Result<String, CommandError> {
        let Self(problem) = self;
        assert!(schema_holds_solver_keys(P::SCHEMA), "a problem's schema lists SOLVER_KEYS");
        assert!(schema_lacks_scheme_keys(P::SCHEMA), "{ALONE_WITH_SCHEME_KEYS}");
        assert!(!parsed.file.is_empty(), "the arguments name a file");
        match parsed.command {
            Command::Run | Command::Check => {
                let config = config_read(parsed, P::SCHEMA)?;
                configured(problem, parsed, &config, disk)
            }
            Command::Restart => restarted(problem, parsed, checkpoint_read(parsed)?, disk),
        }
    }
}

impl<C: Compiled> Runs for Chosen<C> {
    const SCHEMA: &'static [Key] = C::SCHEMA;

    fn command<Store: Disk>(
        self,
        parsed: &Arguments<'_>,
        disk: Store,
    ) -> Result<String, CommandError> {
        let Self(compiled) = self;
        assert!(schema_holds_scheme_keys(C::SCHEMA), "the binary's schema lists SCHEME_KEYS");
        let schemes = schemes_listed(&compiled);
        let file = parsed.file;
        let (task, scheme) = match parsed.command {
            Command::Run | Command::Check => {
                let config = config_read(parsed, C::SCHEMA)?;
                let scheme = scheme_chosen(&config, &schemes)
                    .map_err(|uncompiled| refused_in(file, &uncompiled.to_run()))?;
                (Task::Configured(config), scheme)
            }
            Command::Restart => {
                let output = checkpoint_read(parsed)?;
                let input = Input { file, text: &output.header.configuration, overrides: &[] };
                let recorded = Config::parse(input, C::SCHEMA)
                    .map_err(|error| recorded_refused(input, C::SCHEMA, &schemes, error))?;
                let scheme = scheme_chosen(&recorded, &schemes)
                    .map_err(|uncompiled| refused_in(file, &uncompiled.to_restart()))?;
                (Task::Restarted(output), scheme)
            }
        };
        let mut runner = Runner { scheme, parsed, pending: Some((task, disk)), report: None };
        compiled.offer_each(&mut runner);
        assert!(runner.pending.is_none(), "the chosen problem took what the command starts from");
        runner.report.expect("the chosen scheme is one that the binary compiles")
    }
}

/// The schemes of the combinations that `compiled` compiles, in its order, each once.
fn schemes_listed<C: Compiled>(compiled: &C) -> Box<[Scheme<'static>]> {
    let mut counted = Counted(0);
    compiled.offer_each(&mut counted);
    assert!(counted.0 > 0, "a binary compiles a combination");
    let slots = usize::try_from(counted.0).expect("a u32 fits in usize");
    let mut schemes = Schemes { schema: C::SCHEMA, slots: vec![None; slots].into_boxed_slice() };
    compiled.offer_each(&mut schemes);
    let listed: Box<[Scheme<'static>]> = schemes
        .slots
        .iter()
        .map(|slot| slot.expect("offer_each offers the same combinations every time"))
        .collect();
    assert_eq!(listed.len(), slots, "one scheme per compiled combination");
    listed
}

/// What a restart says of a checkpoint whose recorded configuration lacks the `scheme` keys:
/// a build from before they chose the combination wrote it, and a restart cannot add them.
const BEFORE_SCHEME_KEYS: &str = "the checkpoint was written by a build from before the \
    `scheme` keys chose the combination, so its configuration lacks them, and a restart \
    cannot add them; rerun the problem from its configuration file with the `scheme` keys to \
    regenerate the checkpoint";

/// The error of a restart whose checkpoint's recorded configuration `schema` refuses with
/// `error`: [`BEFORE_SCHEME_KEYS`] when the `scheme` keys alone are missing, which a `--set`
/// of each to a compiled scheme's component shows, and otherwise `error`, which then names
/// what is wrong with the recorded configuration. The parse's own error for a missing key
/// would ask to add it to the checkpoint, which a restart cannot take.
fn recorded_refused(
    input: Input<'_>,
    schema: &'static [Key],
    schemes: &[Scheme<'static>],
    error: ConfigError,
) -> CommandError {
    assert!(schema_holds_scheme_keys(schema), "the binary chooses by the scheme keys");
    assert!(input.overrides.is_empty(), "the recorded configuration is read without a --set");
    let scheme = *schemes.first().expect("a binary compiles a combination");
    let supplied = Part::ALL.map(|part| {
        let key = part.key();
        format!("{}={:?}", key.name, part.component_of(scheme))
    });
    let overrides = supplied.each_ref().map(String::as_str);
    let completed = Input { overrides: &overrides, ..input };
    if error.reason != Reason::Missing || Config::parse(completed, schema).is_err() {
        return error.into();
    }
    refused_in(input.file, BEFORE_SCHEME_KEYS)
}

impl Offer for Counted {
    fn offer<P>(&mut self, _problem: P)
    where
        P: Problem,
        P::Combination: Selectable,
        SystemOf<P::Combination>: VariableNames,
    {
        let scheme = <P::Combination as Selectable>::SCHEME;
        assert!(schema_holds_solver_keys(P::SCHEMA), "the problem of {scheme} lists SOLVER_KEYS");
        assert!(schema_holds_scheme_keys(P::SCHEMA), "the problem of {scheme} lists SCHEME_KEYS");
        self.0 = self.0.checked_add(1).expect("a binary compiles fewer than u32::MAX combinations");
    }
}

impl Offer for Schemes {
    fn offer<P>(&mut self, _problem: P)
    where
        P: Problem,
        P::Combination: Selectable,
        SystemOf<P::Combination>: VariableNames,
    {
        let scheme = <P::Combination as Selectable>::SCHEME;
        assert_eq!(P::SCHEMA, self.schema, "the problem of {scheme} has the binary's schema");
        assert!(!self.slots.contains(&Some(scheme)), "a binary compiles {scheme} once");
        let slot = self.slots.iter_mut().find(|slot| slot.is_none());
        *slot.expect("offer_each offers the same combinations every time") = Some(scheme);
    }
}

impl<Store: Disk> Offer for Runner<'_, '_, Store> {
    fn offer<P>(&mut self, problem: P)
    where
        P: Problem,
        P::Combination: Selectable,
        SystemOf<P::Combination>: VariableNames,
    {
        if <P::Combination as Selectable>::SCHEME != self.scheme {
            return;
        }
        assert!(self.report.is_none(), "one problem has the chosen scheme");
        let (task, disk) = self.pending.take().expect("the scheme's problem is offered once");
        let report = match task {
            Task::Configured(config) => configured(problem, self.parsed, &config, disk),
            Task::Restarted(output) => restarted(problem, self.parsed, output, disk),
        };
        if let Ok(line) = &report {
            assert!(!line.is_empty(), "the chosen problem's command reports");
            assert!(!line.contains('\n'), "the chosen problem's report is one line");
        }
        self.report = Some(report);
    }
}

impl Uncompiled<'_> {
    /// The key and its value, and the keys before it with theirs.
    fn what(&self) -> String {
        assert!(!self.allowed.is_empty(), "a compiled scheme gives the key a value");
        assert!(SCHEME_KEYS.contains(&self.key), "a key of the scheme is not compiled");
        let with =
            if self.with.is_empty() { String::new() } else { format!(" with {}", self.with) };
        format!("{} = {:?} is not compiled{with}", self.key.name, self.value)
    }

    /// What `run` and `check` say: what is not compiled, and the values to set the key to.
    fn to_run(&self) -> String {
        let what = self.what();
        assert!(!what.contains('\n'), "the choice is shown on one line");
        assert!(!self.allowed.contains('\n'), "the compiled values are shown on one line");
        format!("{what}; set it to {}", self.allowed)
    }

    /// What `restart` says, whose `--set` cannot change the key: what of the checkpoint's
    /// configuration is not compiled, the values that are, and the build to restart with.
    fn to_restart(&self) -> String {
        let what = self.what();
        assert!(!what.contains('\n'), "the choice is shown on one line");
        assert!(!self.allowed.contains('\n'), "the compiled values are shown on one line");
        format!(
            "the checkpoint's {what}, where this binary compiles {}; restart with the build \
             that wrote the checkpoint",
            self.allowed
        )
    }
}

/// The compiled scheme of `schemes` that the [`SCHEME_KEYS`] of `config` choose.
///
/// # Errors
///
/// The first key whose value no scheme of `schemes` has together with the values of the keys
/// before it, with the values that it may take there.
fn scheme_chosen<'config>(
    config: &'config Config,
    schemes: &[Scheme<'static>],
) -> Result<Scheme<'static>, Uncompiled<'config>> {
    assert!(!schemes.is_empty(), "a binary compiles a combination");
    let mut fitting: Vec<Scheme<'static>> = schemes.to_vec();
    let mut chosen: Vec<String> = Vec::new();
    for part in Part::ALL {
        let key = part.key();
        let value = config.text(key.name);
        let mut allowed: Vec<&str> = Vec::new();
        for scheme in &fitting {
            let component = part.component_of(*scheme);
            if !allowed.contains(&component) {
                allowed.push(component);
            }
        }
        if !allowed.contains(&value) {
            let with = chosen.join(" and ");
            return Err(Uncompiled { key, value, with, allowed: alternatives(&allowed) });
        }
        fitting.retain(|scheme| part.component_of(*scheme) == value);
        chosen.push(format!("{} = {value:?}", key.name));
    }
    assert_eq!(chosen.len(), Part::ALL.len(), "every key chose its component");
    assert_eq!(fitting.len(), 1, "a binary compiles each scheme once");
    let scheme = *fitting.first().expect("one scheme fits");
    let named = |part: Part| part.component_of(scheme) == config.text(part.key().name);
    assert!(Part::ALL.into_iter().all(named), "{scheme} has the configuration's components");
    Ok(scheme)
}

/// `values`, each quoted, as alternatives: `"a"`, `"a" or "b"`, `"a", "b" or "c"`.
fn alternatives(values: &[&str]) -> String {
    assert!(!values.is_empty(), "there is at least one alternative");
    let quoted: Vec<String> = values.iter().map(|value| format!("{value:?}")).collect();
    let (last, rest) = quoted.split_last().expect("there is at least one alternative");
    let text =
        if rest.is_empty() { last.clone() } else { format!("{} or {last}", rest.join(", ")) };
    assert!(!text.contains('\n'), "the alternatives are shown on one line");
    text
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
    /// A restart's checkpoint was written by a build that differs in a field that affects bits,
    /// and `--allow-different-build` was not given (`crate::restart`).
    Build,
}

/// The command that the command line asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    /// Run to the end time.
    Run,
    /// Validate without running.
    Check,
    /// Go on from a checkpoint to the end time.
    Restart,
}

/// The command line, read.
#[derive(Debug)]
struct Arguments<'text> {
    /// The command.
    command: Command,
    /// The configuration file's path, or the checkpoint's for a restart.
    file: &'text str,
    /// The `key=value` text of each `--set`, in order.
    overrides: Box<[&'text str]>,
    /// Whether a restart accepts a checkpoint of a different build: only a restart may.
    allow_different_build: bool,
}

/// The time a run has reached and the time it ends at.
#[derive(Clone, Copy, Debug)]
struct Times {
    /// The simulation time reached: finite and not negative.
    reached: f64,
    /// The end time: positive and finite.
    end: f64,
}

/// How a run starts: what its first output is, whether its diagnostics replace a file, and
/// the build that its outputs record as different.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start<'build> {
    /// From the initial conditions: the first output is at time 0, and the diagnostics file is
    /// replaced.
    Fresh,
    /// From a checkpoint: the first output is the one numbered `first`, the first of the
    /// schedule after the checkpoint's time (`Intervals::output_after`), and the diagnostics
    /// file keeps the lines of the steps before its step, and that step's own line only when
    /// the step falls on the diagnostics interval (`crate::restart::diagnostics_kept`).
    Restart {
        /// The number of the restart's first output.
        first: u32,
        /// The fields in which the checkpoint's build differs from this one, which the outputs
        /// record (`crate::output::Header::different_build`).
        different_build: &'build str,
    },
}

/// The checkpoint that a restart goes on from, and its number among its run's outputs.
#[derive(Clone, Copy, Debug)]
pub struct Resume<'checkpoint> {
    /// The checkpoint, opened.
    pub checkpoint: &'checkpoint Checkpoint,
    /// The checkpoint's own number among its run's outputs (`checkpoint_number`).
    pub number: u32,
}

/// What a command writes to: its report, its error and its files.
#[derive(Debug)]
pub struct Outlets<Report, Errors, Store> {
    /// Where the report goes: stdout in a problem binary.
    pub report: Report,
    /// Where an error goes, as one `ERROR` line: stderr in a problem binary.
    pub errors: Errors,
    /// Where the outputs and the diagnostics file go.
    pub disk: Store,
}

/// The intervals of a run's outputs and diagnostics, checked.
#[derive(Clone, Copy, Debug)]
struct Intervals {
    /// The simulation time between outputs: positive and finite.
    output_time_interval: f64,
    /// The steps between lines of diagnostics: positive.
    diagnostics_step_interval: u32,
}

/// Where a run's files go: the [`FileSystem`], or in a test a stand-in that refuses a write.
pub trait Disk {
    /// A file of the run, open to write.
    type File: Sink + Write + Seek;

    /// Creates the file at `path`, replacing any file there.
    ///
    /// # Errors
    ///
    /// The operating system's, when it refuses to create the file.
    fn create(&mut self, path: &Path) -> io::Result<Self::File>;

    /// Opens the file at `path` to write, and creates it if it is missing, keeping what it
    /// holds.
    ///
    /// # Errors
    ///
    /// The operating system's, when it refuses to open or create the file.
    fn open(&mut self, path: &Path) -> io::Result<Self::File>;
}

/// The file system, which a problem binary's runs write to.
#[derive(Clone, Copy, Debug)]
pub struct FileSystem;

impl Disk for FileSystem {
    type File = File;

    fn create(&mut self, path: &Path) -> io::Result<File> {
        File::create(path)
    }

    fn open(&mut self, path: &Path) -> io::Result<File> {
        OpenOptions::new().write(true).create(true).truncate(false).open(path)
    }
}

/// A run, initialised: the solver and everything that writes its outputs and diagnostics to
/// its disk.
pub struct Run<P: Problem, Store: Disk = FileSystem>
where
    SystemOf<P::Combination>: VariableNames,
{
    /// The solver.
    solver: Solver<P>,
    /// Where the outputs and the diagnostics file are written.
    disk: Store,
    /// The intervals of the outputs and diagnostics.
    intervals: Intervals,
    /// The writer of every output.
    writer: Writer,
    /// The path of the file being opened, with room for [`PATH_BYTES`] bytes.
    path: String,
    /// The writer of the diagnostics file.
    diagnostics: StepWriter<BufWriter<Store::File>>,
    /// One block's values, ghost cells included, gathered for an output.
    values: Box<[f64]>,
    /// Fills the ghost cells of a gathered block periodically from its interior, so that an
    /// output holds the ghost cells of the state it records, before the first step too.
    fill: PeriodicFill,
    /// One variable's interior cells of one block, gathered for its conservation total.
    cells: Box<[f64]>,
    /// The conservation total of each variable, for a line of diagnostics.
    totals: Box<[f64]>,
    /// The number of the first output to write: 0, or after a restart the first output after
    /// the checkpoint's time.
    output_first: u32,
}

impl<P: Problem, Store: Disk> fmt::Debug for Run<P, Store>
where
    SystemOf<P::Combination>: VariableNames,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The buffer holds exactly PATH_BYTES (`Run::assemble`), so one byte less passes too.
        // #[gamma::skip(expr.decrement, reason = "the buffer is PATH_BYTES long")]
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

/// Runs the command that the process's arguments ask for, with stdout and stderr, on the
/// [`FileSystem`], and returns its exit status: what a problem binary's `main` returns.
pub fn main<P: Problem>(problem: P) -> ExitCode
where
    SystemOf<P::Combination>: VariableNames,
{
    let outlets =
        Outlets { report: io::stdout().lock(), errors: io::stderr().lock(), disk: FileSystem };
    command_line(problem, env::args_os(), outlets).into()
}

/// Does what [`main`] does, with the combination of `compiled` that the configuration chooses.
///
/// It returns what the `main` of a problem binary that compiles several combinations returns.
pub fn main_compiled<C: Compiled>(compiled: C) -> ExitCode {
    let outlets =
        Outlets { report: io::stdout().lock(), errors: io::stderr().lock(), disk: FileSystem };
    command_line_of(Chosen(compiled), env::args_os(), outlets).into()
}

/// Runs the command that the command line `raw` asks for, the program's name first, as
/// [`execute`] does, and returns how it ended.
///
/// A command line with an argument that is not UTF-8 fails with an `ERROR` line.
pub fn command_line<P, Raw, Report, Errors, Store>(
    problem: P,
    raw: Raw,
    outlets: Outlets<Report, Errors, Store>,
) -> Status
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Raw: Iterator<Item = OsString>,
    Report: Write,
    Errors: Write,
    Store: Disk,
{
    assert!(schema_holds_solver_keys(P::SCHEMA), "a problem's schema lists SOLVER_KEYS");
    assert!(schema_holds_cli_keys(P::SCHEMA), "a problem's schema lists CLI_KEYS");
    assert!(schema_lacks_scheme_keys(P::SCHEMA), "{ALONE_WITH_SCHEME_KEYS}");
    command_line_of(Single(problem), raw, outlets)
}

/// Runs the command that the command line `raw` asks for, the program's name first, with
/// `runs`, as [`execute_of`] does, and returns how it ended.
fn command_line_of<R, Raw, Report, Errors, Store>(
    runs: R,
    raw: Raw,
    outlets: Outlets<Report, Errors, Store>,
) -> Status
where
    R: Runs,
    Raw: Iterator<Item = OsString>,
    Report: Write,
    Errors: Write,
    Store: Disk,
{
    // `execute_of` checks the schema too, but a command line that is not UTF-8 never reaches it.
    assert!(schema_holds_solver_keys(R::SCHEMA), "a problem's schema lists SOLVER_KEYS");
    assert!(schema_holds_cli_keys(R::SCHEMA), "a problem's schema lists CLI_KEYS");
    let arguments = arguments_after_program(raw);
    let read: Option<Vec<&str>> = arguments.iter().map(|argument| argument.to_str()).collect();
    if let Some(texts) = read {
        execute_of(runs, &texts, outlets)
    } else {
        not_utf8(outlets.errors)
    }
}

/// The arguments of the command line `raw`, without the program's name that comes first.
fn arguments_after_program(raw: impl Iterator<Item = OsString>) -> Vec<OsString> {
    raw.skip(1).collect()
}

/// Reports, in `errors`, a command line that is not UTF-8, and returns the failure.
fn not_utf8<Errors: Write>(errors: Errors) -> Status {
    let mut error_writer = ErrorWriter::new(errors);
    // Stderr is where a failure to write is reported, so a failure to write there has nowhere
    // to go.
    drop(error_writer.write_error(format_args!("an argument is not UTF-8; {USAGE}")));
    Status::Failure
}

/// Runs the command that `arguments` ask for, without the program's name, and returns how it
/// ended. Its report, its error, as one `ERROR` line, and its files go to `outlets`.
pub fn execute<P, Report, Errors, Store>(
    problem: P,
    arguments: &[&str],
    outlets: Outlets<Report, Errors, Store>,
) -> Status
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Report: Write,
    Errors: Write,
    Store: Disk,
{
    assert!(schema_holds_solver_keys(P::SCHEMA), "a problem's schema lists SOLVER_KEYS");
    assert!(schema_holds_cli_keys(P::SCHEMA), "a problem's schema lists CLI_KEYS");
    assert!(schema_lacks_scheme_keys(P::SCHEMA), "{ALONE_WITH_SCHEME_KEYS}");
    execute_of(Single(problem), arguments, outlets)
}

/// Does what [`execute`] does, with the combination of `compiled` that the configuration chooses.
///
/// For `restart`, the configuration of the checkpoint chooses, so the restart runs the
/// checkpoint's combination.
pub fn execute_compiled<C, Report, Errors, Store>(
    compiled: C,
    arguments: &[&str],
    outlets: Outlets<Report, Errors, Store>,
) -> Status
where
    C: Compiled,
    Report: Write,
    Errors: Write,
    Store: Disk,
{
    assert!(schema_holds_scheme_keys(C::SCHEMA), "the binary's schema lists SCHEME_KEYS");
    assert!(schema_holds_cli_keys(C::SCHEMA), "the binary's schema lists CLI_KEYS");
    execute_of(Chosen(compiled), arguments, outlets)
}

/// Runs the command that `arguments` ask for with `runs`, and returns how it ended. Its
/// report, its error, as one `ERROR` line, and its files go to `outlets`.
fn execute_of<R, Report, Errors, Store>(
    runs: R,
    arguments: &[&str],
    outlets: Outlets<Report, Errors, Store>,
) -> Status
where
    R: Runs,
    Report: Write,
    Errors: Write,
    Store: Disk,
{
    assert!(schema_holds_solver_keys(R::SCHEMA), "a problem's schema lists SOLVER_KEYS");
    assert!(schema_holds_cli_keys(R::SCHEMA), "a problem's schema lists CLI_KEYS");
    let Outlets { report, errors, disk } = outlets;
    let mut error_writer = ErrorWriter::new(errors);
    match command_run(runs, arguments, report, disk) {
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
    // The keys are constants that share no name, so `any` finds what `all` does:
    // #[gamma::skip(iter.all_to_any, reason = "the constant keys share no name")]
    let distinct =
        CLI_KEYS.iter().all(|key| SOLVER_KEYS.iter().all(|solver| solver.name != key.name));
    assert!(distinct, "the command line reads keys of its own, not the solver's");
    CLI_KEYS.iter().all(|key| schema.contains(key))
}

/// Whether `schema` lists every key of [`SCHEME_KEYS`], each with its kind.
#[must_use]
pub fn schema_holds_scheme_keys(schema: &[Key]) -> bool {
    assert!(!schema.is_empty(), "a schema has keys");
    let keys = Part::ALL.map(Part::key);
    assert_eq!(keys, SCHEME_KEYS, "the parts of a scheme follow its keys");
    SCHEME_KEYS.iter().all(|key| schema.contains(key))
}

/// Whether `schema` lists no key named as one of [`SCHEME_KEYS`], whatever its kind: the schema
/// of a problem run alone, which runs its own combination and reads none of those keys.
#[must_use]
fn schema_lacks_scheme_keys(schema: &[Key]) -> bool {
    assert!(!schema.is_empty(), "a schema has keys");
    assert!(
        SCHEME_KEYS
            .iter()
            .all(|key| SOLVER_KEYS.iter().chain(&CLI_KEYS).all(|other| other.name != key.name)),
        "no scheme key shares a solver or command-line key's name, which a problem run alone lists"
    );
    let scheme_named = |key: &Key| SCHEME_KEYS.iter().any(|scheme| scheme.name == key.name);
    !schema.iter().any(scheme_named)
}

/// Reads the arguments, runs the command with `runs` on `disk`, and writes its report.
fn command_run<R, Report, Store>(
    runs: R,
    arguments: &[&str],
    mut report: Report,
    disk: Store,
) -> Result<(), CommandError>
where
    R: Runs,
    Report: Write,
    Store: Disk,
{
    let parsed = arguments_parse(arguments)?;
    let line = runs.command(&parsed, disk)?;
    assert!(!line.is_empty(), "every command reports");
    assert!(!line.contains('\n'), "the report is one line");
    writeln!(report, "{line}").map_err(|error| {
        CommandError::new(CommandReason::Write, format!("stdout: {error}: check the stream"))
    })
}

/// The error of `file` that the solver or the command line refused with `message`: the
/// message, after the file's path.
fn refused_in(file: &str, message: &str) -> CommandError {
    assert!(!file.is_empty(), "the arguments name the file");
    CommandError::new(CommandReason::Configuration, format!("{}: {message}", echo(file)))
}

/// `error`, with the path of `file` before its message when it is a refused configuration,
/// whose message the solver or the command line wrote without a path.
fn named_in(file: &str, error: CommandError) -> CommandError {
    assert!(!error.message.is_empty(), "a command error has a message");
    match error.reason {
        CommandReason::Configuration => refused_in(file, &error.message),
        CommandReason::Usage
        | CommandReason::Read
        | CommandReason::Step
        | CommandReason::Write
        | CommandReason::Build => error,
    }
}

/// Reads the configuration file that `parsed` names, with its `--set`s, for `schema`.
fn config_read(parsed: &Arguments<'_>, schema: &'static [Key]) -> Result<Config, CommandError> {
    assert_ne!(parsed.command, Command::Restart, "a restart reads a checkpoint");
    assert!(!parsed.allow_different_build, "only a restart allows a different build");
    let text = fs::read_to_string(parsed.file).map_err(|error| {
        let message = format!(
            "{}: {error}: check that the path names a configuration file that you may read",
            echo(parsed.file)
        );
        CommandError::new(CommandReason::Read, message)
    })?;
    let input = Input { file: parsed.file, text: &text, overrides: &parsed.overrides };
    Ok(Config::parse(input, schema)?)
}

/// Runs `run`, on `disk`, or `check` with `config`, the configuration that `parsed` names, and
/// returns the report.
fn configured<P, Store>(
    problem: P,
    parsed: &Arguments<'_>,
    config: &Config,
    disk: Store,
) -> Result<String, CommandError>
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Store: Disk,
{
    assert_ne!(parsed.command, Command::Restart, "a restart reads a checkpoint");
    assert!(!parsed.allow_different_build, "only a restart allows a different build");
    if parsed.command == Command::Check {
        let solver = Solver::init(config, problem)
            .map_err(|error| refused_in(parsed.file, &error.message))?;
        assert_eq!(solver.steps().value(), 0, "a check takes no step");
        let Intervals { .. } = intervals_read(config, solver.end_time())
            .map_err(|message| refused_in(parsed.file, &message))?;
        return Ok(format!("{}: valid", echo(parsed.file)));
    }
    let run = Run::init(config, problem, disk).map_err(|error| named_in(parsed.file, error))?;
    let directory = Box::<str>::from(run.solver.output_directory());
    let (time, steps) = run.complete()?;
    Ok(format!(
        "{}: reached time {time:e} in {steps} steps; outputs in {}",
        echo(parsed.file),
        echo(&directory)
    ))
}

/// Compares the build of `output`, the checkpoint that `parsed` names, with the running one,
/// reads its configuration with the `--set`s, and runs on from it to the end time
/// (`crate::restart`), on `disk`, and returns the report.
fn restarted<P, Store>(
    problem: P,
    parsed: &Arguments<'_>,
    output: Output,
    disk: Store,
) -> Result<String, CommandError>
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Store: Disk,
{
    assert_eq!(parsed.command, Command::Restart, "a restart reads a checkpoint");
    let file = parsed.file;
    let checkpoint = checkpoint_checked::<P>(parsed, output)?;
    let header = &checkpoint.output.header;
    let recorded_input = Input { file, text: &header.configuration, overrides: &[] };
    let recorded = Config::parse(recorded_input, P::SCHEMA)?;
    let number = checkpoint_number(&recorded, header.time, file)?;
    let input = Input { overrides: &parsed.overrides, ..recorded_input };
    let config = Config::parse(input, P::SCHEMA)?;
    if let Some(key) = key_changed(P::SCHEMA, &recorded, &config) {
        let allowed: Vec<&str> = RESTART_KEYS.iter().map(|allowed_key| allowed_key.name).collect();
        let message = format!(
            "--set of {key} would change what the restart computes, which gives the bits of \
             the run it goes on from (ADR-0041, point 8); on restart, set only {}, or start a \
             new run",
            allowed.join(", ")
        );
        return Err(refused_in(file, &message));
    }
    let start = (header.time, checkpoint.steps.value());
    let resume = Resume { checkpoint: &checkpoint, number };
    let run =
        Run::init_restart(&config, problem, resume, disk).map_err(|error| named_in(file, error))?;
    let directory = Box::<str>::from(run.solver.output_directory());
    let (time, steps) = run.complete()?;
    let allowed = if checkpoint.different_build.is_empty() {
        String::new()
    } else {
        format!("; the outputs record a different build in {}", checkpoint.different_build)
    };
    Ok(format!(
        "{}: restarted at time {:e} after {} steps, reached time {time:e} in {steps} steps; \
         outputs in {}{allowed}",
        echo(parsed.file),
        start.0,
        start.1,
        echo(&directory)
    ))
}

/// Reads the checkpoint that `parsed` names, whose build [`checkpoint_checked`] compares.
fn checkpoint_read(parsed: &Arguments<'_>) -> Result<Output, CommandError> {
    assert_eq!(parsed.command, Command::Restart, "a restart reads a checkpoint");
    assert!(!parsed.file.is_empty(), "the arguments name the checkpoint");
    restart::read(Path::new(parsed.file)).map_err(restart_refused)
}

/// The checkpoint `output`, which `parsed` names, with its build compared with the running one,
/// whose combination is that of `P`.
fn checkpoint_checked<P: Problem>(
    parsed: &Arguments<'_>,
    output: Output,
) -> Result<Checkpoint, CommandError> {
    assert_eq!(parsed.command, Command::Restart, "a restart reads a checkpoint");
    assert!(!parsed.file.is_empty(), "the arguments name the checkpoint");
    let build = BuildFields::current();
    let running = Running {
        results_version: RESULTS_VERSION,
        build: &build,
        combination: type_name::<P::Combination>(),
    };
    let different_build = if parsed.allow_different_build {
        DifferentBuild::Allowed
    } else {
        DifferentBuild::Refused
    };
    restart::checked(Path::new(parsed.file), output, running, different_build)
        .map_err(restart_refused)
}

/// The command's error for a checkpoint that `crate::restart` refused.
fn restart_refused(error: RestartError) -> CommandError {
    assert!(!error.message.is_empty(), "a restart error has a message");
    assert!(!error.message.contains('\n'), "a restart error is one line");
    let reason = match error.reason {
        restart::Reason::Read => CommandReason::Read,
        restart::Reason::Build => CommandReason::Build,
    };
    CommandError::new(reason, error.message.into_string())
}

/// The number of the checkpoint `file` at `time` among the outputs of the run that wrote it,
/// whose configuration was `recorded`: the output whose time is `time`, bit for bit. That run
/// computed its outputs' times from the same configuration, so the same computation finds it.
///
/// # Errors
///
/// [`CommandReason::Read`] when the recorded end time is not positive or its intervals are
/// refused, or when the time is past the recorded end time or is not the time of one of the
/// run's outputs: no run writes such a file.
fn checkpoint_number(recorded: &Config, time: f64, file: &str) -> Result<u32, CommandError> {
    assert!(time >= 0.0, "the reader refuses a negative time: {time}");
    assert!(!file.is_empty(), "the arguments name the checkpoint");
    let damaged = |problem: &str| {
        let message = format!("{}: {problem}; the file is damaged, write it again", echo(file));
        CommandError::new(CommandReason::Read, message)
    };
    let end = recorded.float(KEY_END.name);
    if end <= 0.0 {
        return Err(damaged(&format!("its time.end = {end:e} is not positive")));
    }
    if time > end {
        return Err(damaged(&format!(
            "the checkpoint's time {time:e} is past its time.end = {end:e}"
        )));
    }
    let intervals = intervals_read(recorded, end).map_err(|problem| damaged(&problem))?;
    let number = intervals.output_first_where(end, |output| output >= time);
    let found = intervals.output_time(number, end);
    if found.to_bits() != time.to_bits() {
        return Err(damaged(&format!(
            "the checkpoint's time {time:e} is not the time of an output of its run, whose \
             next output is at {found:e}"
        )));
    }
    Ok(number)
}

/// The first key of `schema` outside [`RESTART_KEYS`] whose value differs between `recorded`,
/// the checkpoint's configuration, and `config`, the restart's.
fn key_changed(schema: &'static [Key], recorded: &Config, config: &Config) -> Option<&'static str> {
    assert!(schema_holds_solver_keys(schema), "a problem's schema lists SOLVER_KEYS");
    let changed = schema.iter().filter(|key| !RESTART_KEYS.contains(key)).find(|key| {
        let name = key.name;
        match key.kind {
            Kind::Text => recorded.text(name) != config.text(name),
            Kind::Integer => recorded.integer(name) != config.integer(name),
            Kind::Float | Kind::Courant | Kind::Speed => {
                recorded.float(name).to_bits() != config.float(name).to_bits()
            }
            Kind::Boolean => recorded.boolean(name) != config.boolean(name),
            Kind::Cells => recorded.cells(name) != config.cells(name),
        }
    });
    assert!(changed.is_none() || recorded != config, "a changed key changes the configuration");
    changed.map(|key| key.name)
}

/// Reads the command, the configuration's path and the `--set`s.
fn arguments_parse<'text>(arguments: &[&'text str]) -> Result<Arguments<'text>, CommandError> {
    let usage =
        |problem: &str| CommandError::new(CommandReason::Usage, format!("{problem}; {USAGE}"));
    let Some((&command_text, rest)) = arguments.split_first() else {
        return Err(usage("no command"));
    };
    let (command, noun) = match command_text {
        "run" => (Command::Run, "configuration"),
        "check" => (Command::Check, "configuration"),
        "restart" => (Command::Restart, "checkpoint"),
        other => return Err(usage(&format!("unknown command `{}`", echo(other)))),
    };
    let mut path = None;
    let mut overrides = Vec::new();
    let mut allow_different_build = false;
    let mut remaining = rest.iter();
    // A `--set` reads two arguments, so the passes can outlast them; a pass after the last
    // argument breaks, and so would one more:
    // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "it breaks first")]
    let passes = 0..rest.len();
    for _ in passes {
        let Some(&argument) = remaining.next() else {
            // Every later pass finds no argument either, so going on changes nothing:
            // #[gamma::skip(loop.break_to_continue, reason = "no argument is left")]
            break;
        };
        match argument {
            "--set" => {
                let Some(&assignment) = remaining.next() else {
                    return Err(usage("`--set` needs a `key=value` after it"));
                };
                overrides.push(assignment);
            }
            ALLOW_DIFFERENT_BUILD if command == Command::Restart => {
                if allow_different_build {
                    return Err(usage(&format!("`{ALLOW_DIFFERENT_BUILD}` is given twice")));
                }
                allow_different_build = true;
            }
            option if option.starts_with('-') => {
                return Err(usage(&format!(
                    "unknown option `{}` for {command_text}",
                    echo(option)
                )));
            }
            file => {
                if let Some(first) = path.replace(file) {
                    let problem =
                        format!("a second {noun} `{}` after `{}`", echo(file), echo(first));
                    return Err(usage(&problem));
                }
            }
        }
    }
    assert!(remaining.next().is_none(), "every argument is read");
    let Some(file) = path.filter(|text| !text.is_empty()) else {
        let missing = if command == Command::Restart { "checkpoint" } else { "configuration file" };
        return Err(usage(&format!("no {missing}")));
    };
    assert_eq!(
        arguments.len(),
        2 + 2 * overrides.len() + usize::from(allow_different_build),
        "every argument is the command, the file, a `--set` with its value or the option"
    );
    Ok(Arguments { command, file, overrides: overrides.into_boxed_slice(), allow_different_build })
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
    // #[gamma::skip(call_result.default, reason = "path_set returns nothing")]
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

    /// The number of the first output that a run from the time reached stops at, in a run that
    /// ends later: the first output of this schedule more than one float later than that time,
    /// or the end time's.
    ///
    /// An output one float later is the one the time reached stands for, as
    /// `output_time` folds an output one float below the end time into the end time's: a run
    /// stopped by `time.end = 0.3` with an interval of 0.1 stops one float before
    /// `3 × 0.1 = 0.30000000000000004`, and its restart goes on to 0.4, never joined to its
    /// output 3 by a step of an ulp. A normal interval `I` is the decimal interval rounded, with
    /// a relative error of at most 2⁻⁵³, so the exact product `n·I` lies within `E·2⁻⁵³` of the
    /// end time `E` of `n` decimal intervals that a person types, `|n·I − E| ≤ E·2⁻⁵³`. That is
    /// less than one float at `E`, so `n × I` rounded and the end time as typed are at most one
    /// float apart, as `output_time`'s fold assumes: 0.3 and 0.7 lie one float before `3 × 0.1`
    /// and `7 × 0.1`. A subnormal interval has a larger relative error, and no such bound. A run
    /// stopped between output times, at 0.25, goes on to output 3 at `3 × 0.1`, as the run that
    /// never stopped does.
    fn output_after(self, times: Times) -> u32 {
        let Times { reached: time, end } = times;
        assert!(time < end, "a time before the end time has an output after it: {time}");
        assert!(time >= 0.0, "the time is not negative: {time}");
        let beyond = time.next_up();
        let number = self.output_first_where(end, |output| output > beyond || output >= end);
        assert!(self.output_time(number, end) > time, "the output found is later than the time");
        number
    }

    /// The smallest output number whose time `holds` of, in a run that ends at `end`. `holds`
    /// must hold of the end time, and of every time after one it holds of.
    ///
    /// The output times grow with the number, and the largest number's time is the end time, so
    /// a binary search over the numbers finds it in 32 halvings.
    fn output_first_where<Holds: Fn(f64) -> bool>(self, end: f64, holds: Holds) -> u32 {
        // `u32::MAX` is past the end time's number too, and 32 halvings still narrow its range:
        // #[gamma::skip(arith.sub_to_div, literal.int_decrement, reason = "u32::MAX works too")]
        let (mut low, mut high) = (0_u32, OUTPUTS_MAX - 1);
        let time_of = |number: u32| self.output_time(number, end);
        // A later number's time is the end time too:
        // #[gamma::skip(expr.increment, reason = "a later number's time is the end time too")]
        let last = time_of(high);
        assert_eq!(last.to_bits(), end.to_bits(), "init leaves the end time's output below");
        assert!(holds(last), "the condition holds of the end time");
        // A pass once `low` meets `high` keeps them, as `holds` holds of `high`'s time:
        // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "it keeps them")]
        let halvings = 0..u32::BITS;
        for _ in halvings {
            // Once `low` meets `high`, a pass keeps them, so the break only saves passes:
            // #[gamma::skip(cond.always_false, reason = "a pass keeps low and high")]
            // #[gamma::skip(loop.break_to_continue, loop.delete_break, reason = "the same")]
            if low == high {
                break;
            }
            let middle = low + (high - low).div_euclid(2);
            if holds(time_of(middle)) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        assert_eq!(low, high, "the search ends within 32 halvings");
        assert!(
            low == 0 || !holds(time_of(low - 1)),
            "the condition does not hold of the output before"
        );
        low
    }
}

/// The positions of an axis's interior cells.
fn interior_span(extent: AxisExtent) -> Range<u32> {
    assert!(extent.interior.value() > 0, "an axis has an interior cell");
    let inactive = extent.interior.value() == 1;
    assert!(!inactive || extent.ghosts.value() == 0, "an inactive axis has no ghost cells");
    assert!(
        extent.ghosts.value() <= extent.interior.value(),
        "the solver refuses an axis with fewer interior cells than ghost cells"
    );
    let start = extent.ghosts.value();
    start..start + extent.interior.value()
}

/// Copies the values of `variable` of the interior cells of `block` into `cells`, in the
/// block's order, x fastest.
fn interior_gather(block: &Block<'_>, variable: VariableIndex, cells: &mut [f64]) {
    let extents = block.layout().shape().extents();
    // Only the product of the counts is read, which their order does not change:
    // #[gamma::skip(collection.reverse_array, reason = "only their product is read")]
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
/// order `[var][k][j][i]` (`base::rows`), the order in which `Solver::restore` reads them back.
fn block_gather(block: &Block<'_>, values: &mut [f64]) {
    let layout = block.layout();
    assert_eq!(CellCount::from_usize(values.len()), layout.values(), "the values fit the block");
    let mut rows = values.chunks_exact_mut(layout.shape().row_length().to_usize());
    for (variable, position) in all_rows(layout) {
        let row = block.state().row(variable, position);
        rows.next().expect("the values hold every row").copy_from_slice(row);
    }
    assert!(rows.next().is_none(), "every row is gathered");
}

impl<P: Problem, Store: Disk> Run<P, Store>
where
    SystemOf<P::Combination>: VariableNames,
{
    /// Initialises the solver, checks the intervals, creates the output directory and, on
    /// `disk`, the diagnostics file, and allocates everything that writing the outputs and
    /// diagnostics needs. The outputs are written to `disk` too.
    ///
    /// # Errors
    ///
    /// [`CommandReason::Configuration`] for a value that the solver or the command line refuses,
    /// [`CommandReason::Write`] when the output directory or the diagnostics file cannot be
    /// created.
    pub fn init(config: &Config, problem: P, disk: Store) -> Result<Self, CommandError> {
        let solver = Solver::init(config, problem).map_err(configuration_refused)?;
        assert_eq!(solver.steps().value(), 0, "a new solver has taken no step");
        Self::assemble(config, solver, Start::Fresh, disk)
    }

    /// Initialises the solver as [`Run::init`] does, then sets its state, time and steps from
    /// the checkpoint of `resume` (`crate::restart`), so that the run goes on where the
    /// checkpoint's run was. The outputs record the checkpoint's `different_build` and are those of
    /// the schedule after the checkpoint (`restart_first`), and the diagnostics file keeps the
    /// lines of the steps before the checkpoint's, and that step's own line only when the step
    /// falls on the diagnostics interval (`crate::restart::diagnostics_kept`).
    ///
    /// # Errors
    ///
    /// As [`Run::init`], and [`CommandReason::Configuration`] when the checkpoint's blocks are not
    /// those of the configuration, when its time is not before the end time, or when its state
    /// is not finite, or when its first output would replace the checkpoint's file.
    /// [`CommandReason::Read`] when the diagnostics file holds a line that is not one of
    /// diagnostics, or when the checkpoint's path cannot be resolved; [`CommandReason::Write`]
    /// when the first output's path cannot be resolved for another reason than its absence.
    ///
    /// # Panics
    ///
    /// When the number of `resume` cannot be the checkpoint's own: when it is not below
    /// `u32::MAX`, or the restart's first output is neither that number nor the one after it
    /// (`restart_first`).
    pub fn init_restart(
        config: &Config,
        problem: P,
        resume: Resume<'_>,
        disk: Store,
    ) -> Result<Self, CommandError> {
        let Resume { checkpoint, number } = resume;
        assert!(number < OUTPUTS_MAX, "a run numbers its outputs below {OUTPUTS_MAX}: {number}");
        let mut solver = Solver::init(config, problem).map_err(configuration_refused)?;
        let header = &checkpoint.output.header;
        let layouts = layouts_of(&solver);
        if *header.blocks != *layouts {
            let message = format!(
                "the checkpoint holds the blocks {}, and its configuration makes {}; restart from \
                 an output of this problem",
                blocks_text(&header.blocks),
                blocks_text(&layouts)
            );
            return Err(CommandError::new(CommandReason::Configuration, message));
        }
        let blocks = &checkpoint.output.blocks;
        solver.restore(header.time, checkpoint.steps, blocks).map_err(configuration_refused)?;
        let first = restart_first(config, &solver, checkpoint, number)?;
        let start = Start::Restart { first, different_build: &checkpoint.different_build };
        Self::assemble(config, solver, start, disk)
    }

    /// Checks the intervals, creates the output directory and opens the diagnostics file on
    /// `disk` for `solver`, and allocates everything that writing the outputs and diagnostics
    /// needs. The outputs of a restart record its different build.
    fn assemble(
        config: &Config,
        solver: Solver<P>,
        start: Start<'_>,
        mut disk: Store,
    ) -> Result<Self, CommandError> {
        let configuration =
            |message: String| CommandError::new(CommandReason::Configuration, message);
        let intervals = intervals_read(config, solver.end_time()).map_err(configuration)?;
        let (output_first, different_build) = match start {
            Start::Fresh => (0, ""),
            Start::Restart { first, different_build } => (first, different_build),
        };
        let directory = solver.output_directory();
        fs::create_dir_all(directory).map_err(|error| {
            let message =
                format!("{}: {error}: check that the directory can be created", echo(directory));
            CommandError::new(CommandReason::Write, message)
        })?;
        let layouts = layouts_of(&solver);
        let (_, block) = solver.blocks().next().expect("a solver holds a block");
        let layout = block.layout();
        let combination = type_name::<P::Combination>();
        let toml = config.to_toml();
        let build = BuildFields::current();
        let provenance = Provenance { build: &build, combination, different_build };
        let writer = Writer::new(provenance, &toml, &layouts);
        // A path is at most 342 bytes (`restart_first`), and `Run`'s `Debug` checks for at
        // least PATH_BYTES, so one byte more room changes nothing.
        // #[gamma::skip(expr.increment, reason = "a path stays under 343 bytes")]
        let mut path = String::with_capacity(usize::try_from(PATH_BYTES).expect("a u32 fits"));
        // #[gamma::skip(call_result.default, reason = "path_set returns nothing")]
        path_set(&mut path, directory, format_args!("{DIAGNOSTICS_NAME}"));
        let file = match start {
            Start::Fresh => diagnostics_create(&mut disk, &path)?,
            Start::Restart { .. } => {
                let interval = intervals.diagnostics_step_interval;
                diagnostics_reopen(&mut disk, &path, solver.steps(), interval)?
            }
        };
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
            disk,
            intervals,
            writer,
            path,
            output_first,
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
        // `first` is only asserted on, and the next output's time passes both checks too.
        // #[gamma::skip(expr.increment, reason = "a later first output passes the checks")]
        let first = self.intervals.output_time(self.output_first, end);
        assert!(first >= self.solver.time(), "the first output is not before the time reached");
        assert!(
            self.output_first == 0 || first > self.solver.time(),
            "a restart's first output is after the checkpoint's"
        );
        for number in self.output_first..OUTPUTS_MAX {
            // A restart starts before the end time, and the run returns at its output.
            assert!(self.solver.time() < end, "no output follows the end time's: {number}");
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
            let time_before = self.solver.time();
            let time_step = self.solver.step(target)?;
            assert!(
                self.solver.time() > time_before,
                "each step moves the time forward from {time_before}"
            );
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
        // #[gamma::skip(call_result.default, reason = "output_path_set returns nothing")]
        output_path_set(&mut self.path, self.solver.output_directory(), number);
        let moment =
            Moment { time: self.solver.time(), steps: u64::from(self.solver.steps().value()) };
        let disk = &mut self.disk;
        let open = |path: &Path| disk.create(path);
        let file = self.writer.create_with(Path::new(&self.path), moment, open)?;
        let mut written = 0_u32;
        // #[gamma::skip(expr.decrement, reason = "M0 runs one block, far below u32::MAX - 1")]
        let block_numbers = 0..u32::MAX;
        for (block_number, (_, block)) in block_numbers.zip(self.solver.blocks()) {
            // #[gamma::skip(call_result.default, reason = "block_gather returns nothing")]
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
        // #[gamma::skip(expr.decrement, reason = "far fewer variables than u32::MAX")]
        let variable_numbers = 0..u32::MAX;
        for (variable, total) in variable_numbers.map(VariableIndex::new).zip(&mut self.totals) {
            // #[gamma::skip(call_result.default, reason = "interior_gather returns nothing")]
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

/// Creates the diagnostics file at `path` on `disk` for a run from the initial conditions,
/// replacing any file there.
fn diagnostics_create<Store: Disk>(
    disk: &mut Store,
    path: &str,
) -> Result<Store::File, CommandError> {
    assert!(path.ends_with(DIAGNOSTICS_NAME), "the path names the diagnostics file: {path}");
    // A path is at most 342 bytes (`restart_first`), far from either side of the limit.
    // #[gamma::skip(expr.decrement, expr.increment, reason = "a path stays under 343 bytes")]
    let limit = usize::try_from(PATH_BYTES).expect("a u32 fits in usize");
    assert!(path.len() <= limit, "the path fits the run's path buffer: {path}");
    disk.create(Path::new(path)).map_err(|error| {
        let message = format!("{}: {error}: check that the directory is writable", echo(path));
        CommandError::new(CommandReason::Write, message)
    })
}

/// Opens the diagnostics file at `path` on `disk` for a restart from a checkpoint after `steps`
/// steps, with a line every `interval` steps: it keeps the lines of the steps before the
/// checkpoint's, and that step's own line only when the step falls on `interval`
/// (`crate::restart::diagnostics_kept`), cuts the rest, and writes after them.
fn diagnostics_reopen<Store: Disk>(
    disk: &mut Store,
    path: &str,
    steps: StepCount,
    interval: u32,
) -> Result<Store::File, CommandError> {
    assert!(interval > 0, "the diagnostics interval is positive");
    let refused = |error: io::Error| {
        let message =
            format!("{}: {error}: check that the directory is readable and writable", echo(path));
        CommandError::new(CommandReason::Write, message)
    };
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(refused(error)),
    };
    let kept = restart::diagnostics_kept(&text, steps, interval).map_err(|problem| {
        let message = format!(
            "{}: {}; move the file away, or restart with --set output.directory=<another \
             directory>",
            echo(path),
            echo(&problem)
        );
        CommandError::new(CommandReason::Read, message)
    })?;
    let length = u64::try_from(kept.len()).expect("a file's length fits in u64");
    let mut file = disk.open(Path::new(path)).map_err(refused)?;
    file.set_len(length).map_err(refused)?;
    let end = file.seek(SeekFrom::End(0)).map_err(refused)?;
    assert_eq!(end, length, "the restart writes after the lines it keeps");
    Ok(file)
}

/// The number of a restart's first output, for `solver` restored to `checkpoint`, which is
/// numbered `number` among its run's outputs: `Intervals::output_after` of the checkpoint's time
/// and the end time of `config`, whose doc states the rule in floats. It is `number` or the one
/// after it, as asserted. It refuses the restart as one that would replace its checkpoint
/// exactly when that output's path resolves to the checkpoint's file: a run stopped at 0.25 with an
/// interval of 0.1 writes its checkpoint as output 3, and its restart with `--set time.end=1.0`
/// into the same directory would write output 3 at `3 × 0.1`.
///
/// # Errors
///
/// [`CommandReason::Configuration`] for intervals that the command line refuses, and when the
/// first output would replace the checkpoint's file, as a restart from a run stopped between
/// output times into that run's own directory would. [`CommandReason::Read`] when the
/// checkpoint's path cannot be resolved, and [`CommandReason::Write`] when the first output's
/// path cannot be resolved for another reason than its absence.
fn restart_first<P: Problem>(
    config: &Config,
    solver: &Solver<P>,
    checkpoint: &Checkpoint,
    number: u32,
) -> Result<u32, CommandError> {
    let (time, end) = (solver.time(), solver.end_time());
    let restored = checkpoint.output.header.time.to_bits();
    assert_eq!(time.to_bits(), restored, "the solver is restored to the checkpoint's time");
    let configuration = |message: String| CommandError::new(CommandReason::Configuration, message);
    let intervals = intervals_read(config, end).map_err(configuration)?;
    let first = intervals.output_after(Times { reached: time, end });
    assert!(first >= number, "the restart's first output is not before the checkpoint's");
    assert!(first - number <= 1, "the restart's first output is at most the checkpoint's next");
    // A path is at most 342 bytes: a directory under 320, a separator and a name of at most 22
    // bytes, `output-4294967295.nami`. One byte more or less room changes nothing.
    // #[gamma::skip(expr.decrement, expr.increment, reason = "a path stays under 343 bytes")]
    let mut path = String::with_capacity(usize::try_from(PATH_BYTES).expect("a u32 fits"));
    // #[gamma::skip(call_result.default, reason = "output_path_set returns nothing")]
    output_path_set(&mut path, solver.output_directory(), first);
    if same_file(&checkpoint.path, &path)? {
        let next = intervals.output_time(first, end);
        return Err(configuration(format!(
            "the restart's first output {}, at the next output time {next:e} after the \
             checkpoint's {time:e}, would replace the checkpoint; restart from a copy of it, \
             which keeps the checkpoint's bits while the restart replaces that file, or with \
             --set output.directory=<another directory>",
            echo(&path)
        )));
    }
    Ok(first)
}

/// Whether `output`, a file that a restart writes, is the file `checkpoint`: an output that is
/// not written yet is none.
fn same_file(checkpoint: &Path, output: &str) -> Result<bool, CommandError> {
    assert!(!checkpoint.as_os_str().is_empty(), "the arguments name the checkpoint");
    assert!(output.ends_with(OUTPUT_SUFFIX), "an output's name has its suffix: {output}");
    let read = fs::canonicalize(checkpoint).map_err(|error| {
        let shown = echo(&checkpoint.to_string_lossy());
        let message = format!("{shown}: {error}: check that it can be read");
        CommandError::new(CommandReason::Read, message)
    })?;
    match fs::canonicalize(output) {
        Ok(written) => Ok(written == read),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => {
            let message = format!(
                "{}: {error}: check that the output directory is a directory that you may search",
                echo(output)
            );
            Err(CommandError::new(CommandReason::Write, message))
        }
    }
}

/// The error for a run that [`Solver::init`] or [`Solver::restore`] refused, whose message does
/// not name the file yet.
fn configuration_refused(error: InitError) -> CommandError {
    assert!(!error.message.is_empty(), "an init error has a message");
    CommandError::new(CommandReason::Configuration, error.message.into_string())
}

/// The layout of each block of `solver`, as its outputs record it.
fn layouts_of<P: Problem>(solver: &Solver<P>) -> Box<[output::BlockLayout]> {
    let layouts: Box<[output::BlockLayout]> = solver
        .blocks()
        .map(|(_, block)| output::BlockLayout {
            // M0's one block covers the domain, so its first interior cell is the domain's.
            first: [CellIndex::new(0); 3],
            extents: block.layout().shape().extents(),
            variables: block.layout().variables(),
        })
        .collect();
    // Several blocks need ADR-0039's exact accumulator to add their conservation totals, and
    // each its own place in the domain.
    assert_eq!(layouts.len(), 1, "M0 runs one block");
    assert!(layouts.iter().all(|layout| layout.values().value() > 0), "a block holds values");
    layouts
}

/// `blocks` as a refusal names them: each block's interior cells along x, y and z, its
/// variables, and its first cell in the domain.
fn blocks_text(blocks: &[output::BlockLayout]) -> String {
    assert!(!blocks.is_empty(), "a run has a block");
    let texts: Vec<String> = blocks
        .iter()
        .map(|block| {
            let extents = block.extents;
            let [x_cells, y_cells, z_cells] =
                [extents.row, extents.along_y, extents.along_z].map(|axis| axis.interior.value());
            let [x_first, y_first, z_first] = block.first.map(CellIndex::value);
            let variables = block.variables.value();
            format!(
                "{x_cells}×{y_cells}×{z_cells} cells of {variables} variables from \
                 ({x_first}, {y_first}, {z_first})"
            )
        })
        .collect();
    let text = texts.join(", ");
    assert!(!text.contains('\n'), "the blocks' text is one line");
    text
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use base::index::{CellCount, CellIndex};
    use base::rows::{AxisExtent, Extents, VariableCount};

    use super::{
        Command, CommandReason, DIAGNOSTICS_NAME, Intervals, KEY_DIAGNOSTICS_INTERVAL,
        KEY_OUTPUT_INTERVAL, OUTPUT_NAME_LONGEST, OUTPUTS_MAX, PATH_BYTES, Part, SCHEME_KEYS,
        Times, alternatives, arguments_after_program, arguments_parse, blocks_text,
        checkpoint_number, interior_span, intervals_read, key_changed, output_path_set, path_set,
        same_file, schema_holds_cli_keys, schema_holds_scheme_keys, schema_lacks_scheme_keys,
        scheme_chosen,
    };
    use crate::config::{Config, Input, Key, Kind};
    use crate::output::BlockLayout;
    use crate::problem::Scheme;
    use crate::time_loop::{
        KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT, KEY_END,
        KEY_OUTPUT_DIRECTORY, OUTPUT_DIRECTORY_BYTES_LIMIT, OUTPUT_NAME_BYTES_MAX,
    };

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
        assert!(!checked.allow_different_build, "only a restart allows a different build");
    }

    // Goal: a restart is a checkpoint, any `--set key=value`, and `--allow-different-build`
    // at most once, in any order.
    #[test]
    fn a_restart_is_a_checkpoint_overrides_and_the_option() {
        let arguments =
            ["restart", "--allow-different-build", "out/output-00002.nami", "--set", "time.end=1"];
        let parsed = arguments_parse(&arguments).expect("the arguments are well formed");
        assert_eq!(parsed.command, Command::Restart, "the command");
        assert_eq!(parsed.file, "out/output-00002.nami", "the checkpoint");
        assert_eq!(&*parsed.overrides, ["time.end=1"], "the overrides");
        assert!(parsed.allow_different_build, "the option is read");
        let plain = arguments_parse(&["restart", "c.nami"]).expect("a restart is well formed");
        assert!(!plain.allow_different_build, "without the option, a different build is refused");
    }

    // Goal: every malformed command line is a usage error that says what is wrong and shows
    // the usage.
    #[test]
    fn malformed_arguments_are_usage_errors() {
        let cases: [(&[&str], &str); 12] = [
            (&[], "no command"),
            (&["check", "a.toml", "b.toml"], "a second configuration `b.toml`"),
            (&["resume", "a.toml"], "unknown command `resume`"),
            (&["run"], "no configuration file"),
            (&["run", ""], "no configuration file"),
            (&["run", "a.toml", "b.toml"], "a second configuration `b.toml`"),
            (&["check", "a.toml", "--set"], "`--set` needs a `key=value` after it"),
            (&["check", "--verbose", "a.toml"], "unknown option `--verbose`"),
            (&["restart"], "no checkpoint"),
            (&["restart", "a.nami", "b.nami"], "a second checkpoint `b.nami`"),
            (
                &["run", "a.toml", "--allow-different-build"],
                "unknown option `--allow-different-build` for run",
            ),
            (
                &["restart", "a.nami", "--allow-different-build", "--allow-different-build"],
                "`--allow-different-build` is given twice",
            ),
        ];
        for (arguments, problem) in cases {
            let error = arguments_parse(arguments).expect_err("the arguments are malformed");
            assert_eq!(error.reason, CommandReason::Usage, "{arguments:?}");
            assert!(error.message.starts_with(problem), "{arguments:?}: {}", error.message);
            assert!(error.message.contains("usage: run <config>"), "{}", error.message);
        }
    }

    // Goal: `output_after` gives the first output more than one float later than the time
    // reached, or the end time's, with the output times as `output_time` folds them. With an
    // interval of 0.1 and an end time of 0.55: output 1 after time 0, output 3 after 0.2 and
    // 0.25, output 4 after 0.3, one float before `3 × 0.1`, and after one float past it, and
    // output 6, the end time's, after 0.5 and just below the end time. With the end time one
    // float after the time reached, the end time's output: output 3 after 0.3, and output 4
    // after one float past `3 × 0.1`.
    #[test]
    fn a_restart_writes_first_the_output_after_the_checkpoint() {
        let intervals = Intervals { output_time_interval: 0.1, diagnostics_step_interval: 1 };
        let end = 0.55;
        let after = |reached: f64| intervals.output_after(Times { reached, end });
        assert_eq!(after(0.0), 1, "after the initial output");
        assert_eq!(after(0.2), 3, "after the output at 0.2");
        assert_eq!(after(0.25), 3, "between outputs, the next");
        let third = intervals.output_time(3, end);
        assert_eq!(third.to_bits(), 0.3_f64.next_up().to_bits(), "output 3 is one float later");
        assert_eq!(after(0.3), 4, "one float before output 3, the output after it");
        assert_eq!(after(0.5), 6, "after the last multiple, the end");
        assert_eq!(intervals.output_time(6, end).to_bits(), end.to_bits(), "output 6 is the end");
        assert_eq!(after(end.next_down()), 6, "just below the end time, the end time's output");
        assert_eq!(after(third.next_up()), 4, "one float after output 3, the output after it");
        let tight = Times { reached: 0.3, end: third };
        assert_eq!(intervals.output_after(tight), 3, "an end one float later: its output");
        let past = third.next_up();
        let tight_past = Times { reached: past, end: past.next_up() };
        assert_eq!(intervals.output_after(tight_past), 4, "output 3 is before the time reached");
    }

    /// The keys of the solver and of the command line.
    const SCHEMA: [Key; 9] = [
        KEY_CELLS_X,
        KEY_CELLS_Y,
        KEY_CELLS_Z,
        KEY_COURANT,
        KEY_END,
        KEY_BUDGET,
        KEY_OUTPUT_DIRECTORY,
        KEY_OUTPUT_INTERVAL,
        KEY_DIAGNOSTICS_INTERVAL,
    ];

    // Goal: a checkpoint's number is that of the output of its run at its time, the end time's
    // output included, and a time past the recorded end time or between its run's output times
    // is a damaged file, a `Read` error that names the file and says why.
    #[test]
    fn a_checkpoint_is_numbered_by_its_time_among_its_runs_outputs() {
        let text = "[mesh]\ncells_x = 32\ncells_y = 1\ncells_z = 1\n\n\
                    [time]\ncourant = 0.45\nend = 0.25\n\n\
                    [memory]\nbudget_bytes = 1048576\n\n\
                    [output]\ndirectory = \"out\"\ntime_interval = 0.1\n\n\
                    [diagnostics]\nstep_interval = 3\n";
        let input = Input { file: "c.nami", text, overrides: &[] };
        let recorded = Config::parse(input, &SCHEMA).expect("the configuration is valid");
        let number = |time: f64| checkpoint_number(&recorded, time, "c.nami");
        assert_eq!(number(0.0), Ok(0), "the initial output");
        assert_eq!(number(0.2), Ok(2), "an output in the middle");
        assert_eq!(number(0.25), Ok(3), "the end time's output takes the next number");
        let cases = [
            (0.5, "the checkpoint's time 5e-1 is past its time.end = 2.5e-1"),
            (
                0.15,
                "the checkpoint's time 1.5e-1 is not the time of an output of its run, whose \
                    next output is at 2e-1",
            ),
        ];
        for (time, problem) in cases {
            let error = number(time).expect_err("the time is not one of an output");
            assert_eq!(error.reason, CommandReason::Read, "{time}: a damaged file");
            let expected = format!("c.nami: {problem}; the file is damaged, write it again");
            assert_eq!(&*error.message, expected, "{time}: the message");
        }
    }

    /// The text of a configuration of [`SCHEMA`] whose end time, output interval and
    /// diagnostics interval are the TOML values `end`, `output` and `diagnostics`.
    fn config_text(end: &str, output: &str, diagnostics: &str) -> String {
        assert!(!end.is_empty(), "the end time is written");
        assert!(!output.is_empty(), "the output interval is written");
        let text = format!(
            "[mesh]\ncells_x = 32\ncells_y = 1\ncells_z = 1\n\n[time]\ncourant = 0.45\n\
             end = {end}\n\n[memory]\nbudget_bytes = 1048576\n\n[output]\ndirectory = \"out\"\n\
             time_interval = {output}\n\n[diagnostics]\nstep_interval = {diagnostics}\n"
        );
        text
    }

    /// The configuration of [`config_text`], parsed.
    fn config_with(end: &str, output: &str, diagnostics: &str) -> Config {
        let text = config_text(end, output, diagnostics);
        let input = Input { file: "c.nami", text: &text, overrides: &[] };
        Config::parse(input, &SCHEMA).expect("the configuration parses")
    }

    // Goal: a schema holds the command line's keys only when it lists both, each with its kind.
    #[test]
    fn a_schema_holds_the_cli_keys_only_with_both_and_their_kinds() {
        assert!(schema_holds_cli_keys(&SCHEMA), "the test schema lists both");
        for missing in [KEY_OUTPUT_INTERVAL, KEY_DIAGNOSTICS_INTERVAL] {
            let without: Vec<Key> = SCHEMA.into_iter().filter(|key| *key != missing).collect();
            assert!(!schema_holds_cli_keys(&without), "{} is missing", missing.name);
        }
        let retyped = SCHEMA.map(|key| {
            if key == KEY_OUTPUT_INTERVAL { Key { kind: Kind::Integer, ..key } } else { key }
        });
        assert!(!schema_holds_cli_keys(&retyped), "the output interval is an integer");
    }

    // Goal: a recorded end time that is not positive, or a recorded output interval that is
    // refused, is a damaged checkpoint, a `Read` error that names the file and says why.
    #[test]
    fn a_checkpoint_with_a_refused_schedule_is_damaged() {
        let cases = [
            (config_with("0.0", "0.1", "1"), "its time.end = 0e0 is not positive"),
            (
                config_with("0.25", "0.0", "1"),
                "output.time_interval = 0 is not positive; set the simulation time between \
                 outputs, above 0",
            ),
        ];
        for (recorded, problem) in cases {
            let error = checkpoint_number(&recorded, 0.0, "c.nami").expect_err("it is damaged");
            assert_eq!(error.reason, CommandReason::Read, "{problem}: a damaged file");
            let expected = format!("c.nami: {problem}; the file is damaged, write it again");
            assert_eq!(&*error.message, expected, "the message");
        }
    }

    // Goal: the output interval may fit at most `OUTPUTS_MAX - 2` times in the end time, and
    // the diagnostics interval is from 1 to `u32::MAX`; a refusal names the key and the fix.
    #[test]
    fn intervals_are_read_up_to_their_bounds() {
        let most = f64::from(OUTPUTS_MAX - 2);
        let read = |output: &str, diagnostics: &str, end: f64| {
            intervals_read(&config_with("1.0", output, diagnostics), end)
        };
        let fitting = read("2.0", "1", 2.0 * most).expect("the most intervals fit");
        assert_eq!(fitting.output_time_interval.to_bits(), 2.0_f64.to_bits(), "the output's");
        assert_eq!(fitting.diagnostics_step_interval, 1, "the least diagnostics interval");
        let widest = read("2.0", "4294967295", 1.0).expect("the widest diagnostics interval");
        assert_eq!(widest.diagnostics_step_interval, u32::MAX, "the diagnostics interval");
        let over = 2.0 * (most + 1.0);
        let too_many = format!(
            "output.time_interval = 2 fits about {:e} times in time.end = {over}, more than the \
             4294967293 output intervals a run may have; raise output.time_interval",
            most + 1.0
        );
        assert_eq!(read("2.0", "1", over).map(|_| ()), Err(too_many), "one interval too many");
        for steps in ["0", "-1", "4294967296"] {
            let refusal = format!(
                "diagnostics.step_interval = {steps} is outside 1 to 4294967295; set the steps \
                 between lines of diagnostics"
            );
            assert_eq!(read("2.0", steps, 1.0).map(|_| ()), Err(refusal), "{steps}");
        }
    }

    /// The keys of [`SCHEMA`], and one key outside [`super::RESTART_KEYS`] of each kind that
    /// no other key has.
    const EXTENDED: [Key; 12] = [
        KEY_CELLS_X,
        KEY_CELLS_Y,
        KEY_CELLS_Z,
        KEY_COURANT,
        KEY_END,
        KEY_BUDGET,
        KEY_OUTPUT_DIRECTORY,
        KEY_OUTPUT_INTERVAL,
        KEY_DIAGNOSTICS_INTERVAL,
        Key { name: "extra.name", kind: Kind::Text, meaning: "a name" },
        Key { name: "extra.count", kind: Kind::Integer, meaning: "a count" },
        Key { name: "extra.on", kind: Kind::Boolean, meaning: "a switch" },
    ];

    // Goal: a restart's `--set` of a key outside `RESTART_KEYS`, of any kind, is the key that
    // changed, and a configuration that changes none, or only those keys, has none.
    #[test]
    fn a_changed_key_of_each_kind_is_found() {
        let text =
            config_text("0.25", "0.1", "3") + "\n[extra]\nname = \"a\"\ncount = 2\non = true\n";
        let parse = |overrides: &[&str]| {
            let input = Input { file: "c.nami", text: &text, overrides };
            Config::parse(input, &EXTENDED).expect("the configuration parses")
        };
        let recorded = parse(&[]);
        assert_eq!(key_changed(&EXTENDED, &recorded, &parse(&[])), None, "nothing changed");
        let restart_keys = ["time.end=0.5", "diagnostics.step_interval=4"];
        assert_eq!(key_changed(&EXTENDED, &recorded, &parse(&restart_keys)), None, "allowed");
        let cases = [
            ("extra.name=\"b\"", "extra.name"),
            ("extra.count=3", "extra.count"),
            ("extra.on=false", "extra.on"),
            ("time.courant=0.5", "time.courant"),
            ("mesh.cells_x=16", "mesh.cells_x"),
        ];
        for (set, key) in cases {
            assert_eq!(key_changed(&EXTENDED, &recorded, &parse(&[set])), Some(key), "{set}");
        }
    }

    // Goal: a file name of `OUTPUT_NAME_BYTES_MAX` bytes fits after the directory.
    #[test]
    fn a_name_of_the_most_bytes_fits() {
        let mut path = String::with_capacity(usize::try_from(PATH_BYTES).expect("a u32 fits"));
        let name = "n".repeat(usize::try_from(OUTPUT_NAME_BYTES_MAX).expect("a u32 fits"));
        path_set(&mut path, "out", format_args!("{name}"));
        assert_eq!(path, format!("out/{name}"), "the directory, a separator and the name");
    }

    // Goal: a file name longer than `OUTPUT_NAME_BYTES_MAX` bytes is a bug of the caller.
    #[test]
    #[should_panic(expected = "a file name is at most OUTPUT_NAME_BYTES_MAX")]
    fn a_longer_name_is_a_bug() {
        let mut path = String::with_capacity(usize::try_from(PATH_BYTES).expect("a u32 fits"));
        let name = "n".repeat(usize::try_from(OUTPUT_NAME_BYTES_MAX + 1).expect("a u32 fits"));
        path_set(&mut path, "out", format_args!("{name}"));
        assert!(path.is_empty(), "not reached: the assertion in path_set fires first");
    }

    // Goal: the search finds the first output in the largest schedule that it accepts, whose
    // end time's number is `OUTPUTS_MAX - 1` and which takes every halving, and an output whose
    // multiple rounds to just below the end time counts as the end time's.
    #[test]
    fn the_first_output_is_found_in_the_largest_schedule() {
        let units = Intervals { output_time_interval: 1.0, diagnostics_step_interval: 1 };
        let last = f64::from(OUTPUTS_MAX - 1);
        let at_least = |time: f64| units.output_first_where(last, |output| output >= time);
        assert_eq!(at_least(3_000_000_000.0), 3_000_000_000, "a time in the middle");
        assert_eq!(at_least(last), OUTPUTS_MAX - 1, "the end time, at the largest number");
        assert_eq!(at_least(0.0), 0, "the initial output");
        let (end, interval) = (0.11_f64, 0.011_f64);
        let elevenths = Intervals { output_time_interval: interval, diagnostics_step_interval: 1 };
        let at_end = elevenths.output_first_where(end, |output| output >= end);
        assert_eq!(at_end, 10, "10 × 0.011 rounds to the float below 0.11, the end time's");
    }

    /// An axis of `interior` cells with `ghosts` ghost cells on each side.
    fn axis(interior: u32, ghosts: CellCount) -> AxisExtent {
        assert!(interior > 0, "an axis has a cell");
        let extent = AxisExtent { interior: CellCount::new(interior), ghosts };
        assert!(ghosts.value() <= interior, "an axis has no more ghost cells than cells");
        extent
    }

    // Goal: the interior of an axis follows its ghost cells, for an axis of two cells with as
    // many ghosts and for an inactive axis of one cell without any.
    #[test]
    fn the_interior_follows_the_ghost_cells() {
        assert_eq!(interior_span(axis(2, CellCount::new(2))), 2..4, "two cells after two ghosts");
        assert_eq!(interior_span(axis(1, CellCount::new(0))), 0..1, "an inactive axis");
    }

    // Goal: an inactive axis, of one cell, with ghost cells is a bug of the solver.
    #[test]
    #[should_panic(expected = "an inactive axis has no ghost cells")]
    fn an_inactive_axis_with_ghosts_is_a_bug() {
        let span = interior_span(axis(1, CellCount::new(1)));
        assert_eq!(span, 1..2, "not reached: the assertion in interior_span fires first");
    }

    // Goal: a refusal names each block by its interior cells along x, y and z, its variables
    // and its first cell, the blocks separated by commas.
    #[test]
    fn blocks_are_named_by_their_cells_and_place() {
        let block = |x_cells: u32, first: [u32; 3]| BlockLayout {
            first: first.map(CellIndex::new),
            extents: Extents {
                row: axis(x_cells, CellCount::new(2)),
                along_y: axis(3, CellCount::new(2)),
                along_z: axis(1, CellCount::new(0)),
            },
            variables: VariableCount::new(2),
        };
        let text = blocks_text(&[block(8, [0, 0, 0]), block(4, [8, 1, 2])]);
        let expected = "8×3×1 cells of 2 variables from (0, 0, 0), \
                        4×3×1 cells of 2 variables from (8, 1, 2)";
        assert_eq!(text, expected);
    }

    // Goal: a checkpoint whose path cannot be resolved is refused as a read error that shows
    // the path, its line break escaped, and says how to fix it.
    #[test]
    fn a_checkpoint_that_cannot_be_resolved_is_refused() {
        let missing = Path::new("/nami-missing\ndirectory/output-00001.nami");
        let refused = same_file(missing, "/nami-missing/output-00002.nami");
        let error = refused.expect_err("a missing checkpoint is refused");
        assert_eq!(error.reason, CommandReason::Read, "{}", error.message);
        let shown = "/nami-missing\\ndirectory/output-00001.nami: ";
        assert!(error.message.starts_with(shown), "{}", error.message);
        assert!(error.message.ends_with(": check that it can be read"), "{}", error.message);
    }

    // Goal: a problem binary's command line is the process's arguments after the program's name.
    #[test]
    fn the_program_s_name_is_left_out() {
        let raw = ["advection", "run", "a.toml"].map(OsString::from);
        let arguments = arguments_after_program(raw.into_iter());
        assert_eq!(arguments, ["run", "a.toml"].map(OsString::from), "the name is dropped");
        assert!(arguments_after_program([].into_iter()).is_empty(), "nothing stays nothing");
    }

    /// The scheme of `components`: its reconstruction, Riemann solver and integrator.
    fn scheme(components: [&'static str; 3]) -> Scheme<'static> {
        let [reconstruction, riemann_solver, integrator] = components;
        assert!(!reconstruction.is_empty(), "a scheme names its reconstruction");
        Scheme { reconstruction, riemann_solver, integrator }
    }

    /// A configuration of [`SCHEME_KEYS`] alone that chooses `components`.
    fn scheme_config(components: [&str; 3]) -> Config {
        let [reconstruction, riemann_solver, integrator] = components;
        let text = format!(
            "[scheme]\nreconstruction = {reconstruction:?}\nriemann_solver = \
             {riemann_solver:?}\nintegrator = {integrator:?}\n"
        );
        let input = Input { file: "c.toml", text: &text, overrides: &[] };
        Config::parse(input, &SCHEME_KEYS).expect("the scheme parses")
    }

    // Goal: a configuration chooses the compiled scheme whose components it names, and a choice
    // that is not compiled names the first key whose value no compiled scheme has together with
    // the keys before it, with those keys and the values it may take there, in the binary's
    // order, each once, on one line. Method: four compiled schemes, and a choice that fails at
    // each key, with one allowed value and with two.
    #[test]
    fn a_choice_names_the_first_key_that_is_not_compiled_and_its_values() {
        let compiled = [
            scheme(["donor cell", "LLF", "forward Euler"]),
            scheme(["donor cell", "HLLE", "forward Euler"]),
            scheme(["PLM MC", "LLF", "SSP-RK2"]),
            scheme(["PLM MC", "LLF", "SSP-RK3"]),
        ];
        let named = scheme_config(["donor cell", "HLLE", "forward Euler"]);
        let chosen = scheme_chosen(&named, &compiled);
        assert_eq!(chosen.ok(), compiled.get(1).copied(), "the scheme that is named");
        let cases = [
            (
                ["WENO5", "LLF", "forward Euler"],
                "scheme.reconstruction = \"WENO5\" is not compiled; set it to \"donor cell\" or \
                 \"PLM MC\"",
            ),
            (
                ["PLM MC", "HLLE", "SSP-RK2"],
                "scheme.riemann_solver = \"HLLE\" is not compiled with scheme.reconstruction = \
                 \"PLM MC\"; set it to \"LLF\"",
            ),
            (
                ["donor cell", "LLF", "SSP-RK2"],
                "scheme.integrator = \"SSP-RK2\" is not compiled with scheme.reconstruction = \
                 \"donor cell\" and scheme.riemann_solver = \"LLF\"; set it to \"forward Euler\"",
            ),
            (
                ["PLM MC", "LLF", "forward Euler"],
                "scheme.integrator = \"forward Euler\" is not compiled with \
                 scheme.reconstruction = \"PLM MC\" and scheme.riemann_solver = \"LLF\"; set it \
                 to \"SSP-RK2\" or \"SSP-RK3\"",
            ),
            (
                ["plm mc", "LLF", "SSP-RK2"],
                "scheme.reconstruction = \"plm mc\" is not compiled; set it to \"donor cell\" or \
                 \"PLM MC\"",
            ),
        ];
        for (components, message) in cases {
            let config = scheme_config(components);
            let refused = scheme_chosen(&config, &compiled).expect_err("not compiled");
            assert_eq!(refused.to_run(), message, "{components:?}");
        }
        let config = scheme_config(["donor\ncell", "LLF", "forward Euler"]);
        let shown = scheme_chosen(&config, &compiled).expect_err("not compiled").to_restart();
        assert!(!shown.contains('\n'), "the value is shown on one line: {shown}");
        assert_eq!(
            shown,
            "the checkpoint's scheme.reconstruction = \"donor\\ncell\" is not compiled, where \
             this binary compiles \"donor cell\" or \"PLM MC\"; restart with the build that \
             wrote the checkpoint",
        );
        assert_eq!(alternatives(&["a", "b", "c"]), "\"a\", \"b\" or \"c\"", "three alternatives");
    }

    // Goal: a schema holds the scheme's keys only when it lists all three, each with its kind,
    // and the parts of a scheme follow the keys in their order.
    #[test]
    fn a_schema_holds_the_scheme_keys_only_with_all_three() {
        assert!(schema_holds_scheme_keys(&SCHEME_KEYS), "the keys themselves");
        for missing in SCHEME_KEYS {
            let without: Vec<Key> = SCHEME_KEYS.into_iter().filter(|key| *key != missing).collect();
            assert!(!schema_holds_scheme_keys(&without), "{} is missing", missing.name);
        }
        let mut retyped = SCHEME_KEYS;
        retyped.last_mut().expect("the integrator's key").kind = Kind::Integer;
        assert!(!schema_holds_scheme_keys(&retyped), "a key of another kind is another key");
        let parts = Part::ALL.map(|part| part.component_of(scheme(["a", "b", "c"])));
        assert_eq!(parts, ["a", "b", "c"], "the parts follow the scheme's fields");
    }

    // Goal: the schema of a problem run alone lacks the scheme's keys only when it lists none of
    // them: each one, beside other keys or of another kind, is one too many.
    #[test]
    fn a_schema_lacks_the_scheme_keys_only_without_each_name() {
        let alone = [KEY_OUTPUT_INTERVAL, KEY_DIAGNOSTICS_INTERVAL];
        assert!(schema_lacks_scheme_keys(&alone), "the command line's keys alone");
        assert!(!schema_lacks_scheme_keys(&SCHEME_KEYS), "the keys themselves");
        for listed in SCHEME_KEYS {
            let beside = [KEY_OUTPUT_INTERVAL, listed, KEY_DIAGNOSTICS_INTERVAL];
            assert!(!schema_lacks_scheme_keys(&beside), "{} is listed", listed.name);
            let retyped = Key { kind: Kind::Integer, ..listed };
            assert!(!schema_lacks_scheme_keys(&[retyped]), "{} retyped", listed.name);
        }
    }
}
