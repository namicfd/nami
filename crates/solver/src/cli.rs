//! The command line of a problem binary: `run <config>`, `check <config>` and
//! `restart <checkpoint>`, each with `--set key=value` overrides (ADR-0041, point 2).
//!
//! A problem crate is a binary whose `main` calls [`main`] with its problem, or
//! [`main_compiled`] with the combinations it compiles ([`Compiled`]) (ADR-0037):
//!
//! - `check <config>` reads the configuration and initialises the solver, which validates every
//!   value and allocates the run, then reports the configuration valid on stdout. It takes no step
//!   and writes no file.
//! - `run <config>` does the same, creates the run's directory `run.directory`, and runs to the end
//!   time, writing the outputs of the configuration's tables `[output.<name>]` (`crate::config`).
//!   One of kind `checkpoint` writes the full state at time 0, at every multiple of its
//!   `time_interval` before the end time, and at the end time, each as the directory
//!   `<run>/<name>/NNNNNN.ndf` (`crate::output`), its number counted from 0 for each output. The
//!   steps are shortened to reach each of those times exactly. A reduction, of kind `cast`
//!   (`crate::cast`) or of a kind that the problem adds (`Problem::own_outputs`), does the same
//!   with what it takes from the state; at a time of both, the checkpoints are written first, so
//!   that a reduction that refuses a value loses no checkpoint. One of kind `scalars` writes one
//!   line to `<run>/<name>.jsonl` (`crate::diagnostics`) every `step_interval` steps, and after the
//!   last step. Six digits hold numbers up to 999999: a `time_interval` that would need a larger
//!   one is refused at init. An output of an earlier run in the directory is replaced when this run
//!   writes the same name, and left as it is when it does not: a shorter run leaves the earlier
//!   run's later outputs, so give each run a directory of its own.
//! - `restart <checkpoint>` goes on from a checkpoint of an earlier run (`crate::restart`). It
//!   reads the configuration from the checkpoint's `configuration.toml`, with the `--set`s over it,
//!   which may change only the keys of [`RESTART_KEYS`], the step intervals of the `scalars`
//!   outputs and the keys that a reduction's kind declares: `--set time.end=<time>` runs a run that
//!   was stopped at its end time on to a later one, `--set run.directory=<directory>` writes
//!   somewhere else, and `--set output.<name>.precision="f64"` runs on a run that a cast stopped.
//!   It refuses a checkpoint whose build differs in a field that affects bits, unless given
//!   `--allow-different-build`, which cannot override another major version of the format. It
//!   writes each checkpoint output and each reduction on from the output time that
//!   `Schedule::output_after` gives for the checkpoint's time, under the number a run from time 0
//!   gives it, and refuses a restart whose first output would replace the checkpoint. In the file
//!   of each `scalars` output in its run's directory it keeps the lines of the steps before the
//!   checkpoint's, and that step's own line only when the step falls on the output's interval, cuts
//!   the rest, and appends its own (`crate::restart::diagnostics_kept`). The file is then the
//!   uninterrupted run's when the checkpoint is a state that run passes through, and the restart
//!   writes into the directory of the run that wrote it with that run's `step_interval`;
//!   `diagnostics_kept` names the cases where it is not.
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
//! its own streams, and [`command_line`] a whole command line, for tests. Both write the files of
//! the `scalars` outputs through a [`Disk`]: the [`FileSystem`] in a problem binary, and in a test
//! a stand-in that refuses a write, so that the test sees the command report it. The checkpoints
//! go to the file system through `ndf::write`.
//!
//! **Allocation.** [`Run::init`] and [`Run::init_restart`] allocate everything the run needs: the
//! solver, the writer and the buffers of each output, and the scratch arrays that a line of totals
//! is gathered in. [`Run::complete`] then allocates nothing unless it fails (ADR-0003). The run's
//! directory and an output's name are short enough that every path stays under the bytes that the
//! standard library opens without allocating (`crate::time_loop::RUN_DIRECTORY_BYTES_LIMIT`).

use core::any::type_name;
use core::error::Error;
use core::fmt;
use core::mem::discriminant;
use core::ops::Range;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::ExitCode;

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, RowPosition, VariableIndex};
use kernels::advection::Advection;
use kernels::burgers::Burgers;
use kernels::euler::Euler;
use kernels::exact_sum::ExactSum;
use kernels::shallow_water::ShallowWater;
use mesh::block::Block;
use ndf::blocks::{BlockNumber, Key as BlockKey};
use ndf::error::Error as NdfError;
use ndf::index::{Mesh, Moment, ProblemSection, Variable, VariableNumber};
use ndf::names::{DirectoryName, EXTENSION, NUMBER_MAX, SCALARS_EXTENSION};

use crate::build_fields::BuildFields;
use crate::config::{
    Config, ConfigError, Declaration, Input, KIND_SCALARS, Key, Kind, OUTPUT_PATTERN, OutputKind,
    OutputTable, Reason, Reduction, STEP_INTERVAL, TIME_INTERVAL, alternatives, echo,
};
use crate::diagnostics::{ErrorWriter, StepRecord, StepWriter, block_add, conservation_total};
use crate::output::{
    self, Contents, FieldOutput, FieldWriter, Initialised, Output, Provenance, RESULTS_VERSION,
    Request, StateLayout, WriteError,
};
use crate::problem::{Named, OwnOutputs, Problem, Scheme, Selectable, SystemOf, Variables};
use crate::reduction::{AnyReduction, NoOwn};
use crate::restart::{self, Checkpoint, DifferentBuild, RestartError, Running};
use crate::time_loop::{
    InitError, KEY_BUDGET, KEY_END, KEY_RUN_DIRECTORY, SOLVER_KEYS, STEPS_MAX, Solver, StepCount,
    StepError, schema_holds_solver_keys,
};

/// The run's outputs: every table `[output.<name>]`, each with its kind and its interval.
///
/// A `time_interval` is positive, and large enough that its outputs' numbers have six digits; the
/// `step_interval` of `scalars` is from 1 to `u32::MAX`.
pub const KEY_OUTPUTS: Key = key_outputs(&[]);

/// The key [`KEY_OUTPUTS`] of a problem that adds the output kinds `own` to nami's: what its
/// schema lists in place of that key (`Problem::own_outputs`).
#[must_use]
pub const fn key_outputs(own: &'static [Declaration]) -> Key {
    let (kind, meaning) = (Kind::Output(own), "the run's outputs");
    Key { name: OUTPUT_PATTERN, kind, meaning, defines_problem: false }
}

/// The keys that the command line reads. A problem's schema lists each of them, the outputs' with
/// the problem's own kinds ([`key_outputs`]).
pub const CLI_KEYS: [Key; 1] = [KEY_OUTPUTS];

/// The reconstruction of the combination that the configuration chooses.
pub const KEY_RECONSTRUCTION: Key = Key {
    name: "scheme.reconstruction",
    kind: Kind::Text,
    meaning: "the reconstruction, such as \"PLM MC\"",
    defines_problem: false,
};

/// The Riemann solver of the combination that the configuration chooses.
pub const KEY_RIEMANN_SOLVER: Key = Key {
    name: "scheme.riemann_solver",
    kind: Kind::Text,
    meaning: "the Riemann solver, such as \"HLLE\"",
    defines_problem: false,
};

/// The time integrator of the combination that the configuration chooses.
pub const KEY_INTEGRATOR: Key = Key {
    name: "scheme.integrator",
    kind: Kind::Text,
    meaning: "the time integrator, such as \"SSP-RK3\"",
    defines_problem: false,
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

/// The keys that a `--set` on restart may change, besides an output's `step_interval` and the
/// keys that a reduction's kind declares.
///
/// They cannot change the bits the run computes, so that a restart gives the bits of the run it
/// goes on from (ADR-0041, point 8).
pub const RESTART_KEYS: [Key; 3] = [KEY_END, KEY_BUDGET, KEY_RUN_DIRECTORY];

/// The keys of the outputs that a `--set` on restart may change: the interval of a `scalars`
/// output, and every key that a reduction's kind declares, such as a cast's `precision`, which
/// changes what is written and not what is computed.
///
/// A `time_interval` is not one: a run shortens a step to reach each output time, so those times
/// decide the steps.
const RESTART_OUTPUT_KEYS: &str = "output.<name>.step_interval, or a key of a reduction besides \
                                   its kind and time_interval, such as output.<name>.precision";

/// The blocks of a run: M0's one, which covers the domain.
const BLOCKS: u32 = 1;

/// What the usage error says, after what was wrong.
const USAGE: &str = "usage: run <config> [--set key=value]... or check <config> [--set \
                     key=value]... or restart <checkpoint> [--set key=value]... \
                     [--allow-different-build]";

/// The option of `restart` that accepts a checkpoint of a different build.
const ALLOW_DIFFERENT_BUILD: &str = "--allow-different-build";

/// The names that the outputs give an equation system ([`Named`]) and its variables, in variable
/// order.
pub trait VariableNames: Variables + Named {
    /// One name per variable: lowercase ASCII letters, digits and underscores.
    const NAMES: &'static [&'static str];
}

impl VariableNames for Advection {
    const NAMES: &'static [&'static str] = &["u"];
}

impl VariableNames for Burgers {
    const NAMES: &'static [&'static str] = &["u"];
}

impl VariableNames for Euler {
    const NAMES: &'static [&'static str] =
        &["density", "momentum_x", "momentum_y", "momentum_z", "energy"];
}

impl VariableNames for ShallowWater {
    /// The depth, the momenta along x and y, and the height of the bed.
    const NAMES: &'static [&'static str] = &["h", "hu", "hv", "b"];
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
    /// `restart`: the checkpoint, whose build is not compared yet.
    Restarted(Box<Output>),
}

/// The [`OwnOutputs`] that runs the command with a problem and its own output kinds.
struct Started<'parsed, 'text, P, Store> {
    /// The problem.
    problem: P,
    /// The command line.
    parsed: &'parsed Arguments<'text>,
    /// What the command starts from.
    task: Task,
    /// The disk that it writes to.
    disk: Store,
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
    /// The key's name.
    key: &'static str,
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
        let task = match parsed.command {
            Command::Run | Command::Check => Task::Configured(config_read(parsed, P::SCHEMA)?),
            Command::Restart => Task::Restarted(Box::new(checkpoint_read(parsed)?)),
        };
        P::own_outputs(Started { problem, parsed, task, disk })
    }
}

impl<P, Store> OwnOutputs for Started<'_, '_, P, Store>
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Store: Disk,
{
    type Taken = Result<String, CommandError>;

    fn take<Own: FieldOutput>(self) -> Self::Taken {
        let Self { problem, parsed, task, disk } = self;
        assert!(!parsed.file.is_empty(), "the arguments name a file");
        let report = match task {
            Task::Configured(config) => configured::<P, Store, Own>(problem, parsed, &config, disk),
            Task::Restarted(output) => restarted::<P, Store, Own>(problem, parsed, *output, disk),
        };
        if let Ok(line) = &report {
            assert!(!line.is_empty(), "the command reports");
        }
        report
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
                let input = Input { file, text: &output.configuration, overrides: &[] };
                let recorded = Config::parse(input, C::SCHEMA)
                    .map_err(|error| recorded_refused(input, C::SCHEMA, &schemes, error))?;
                let scheme = scheme_chosen(&recorded, &schemes)
                    .map_err(|uncompiled| refused_in(file, &uncompiled.to_restart()))?;
                (Task::Restarted(Box::new(output)), scheme)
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
    // Any compiled scheme does, as its components are text, which the keys take:
    // #[gamma::skip(iter.first_to_last, reason = "every scheme's components parse")]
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
        let report = P::own_outputs(Started { problem, parsed: self.parsed, task, disk });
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
        let listed = SCHEME_KEYS.iter().any(|key| key.name == self.key);
        assert!(listed, "a key of the scheme is not compiled");
        let with =
            if self.with.is_empty() { String::new() } else { format!(" with {}", self.with) };
        format!("{} = {:?} is not compiled{with}", self.key, self.value)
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
            let choices = alternatives(&allowed);
            return Err(Uncompiled { key: key.name, value, with, allowed: choices });
        }
        fitting.retain(|scheme| part.component_of(*scheme) == value);
        chosen.push(format!("{} = {value:?}", key.name));
    }
    assert_eq!(chosen.len(), Part::ALL.len(), "every key chose its component");
    assert_eq!(fitting.len(), 1, "a binary compiles each scheme once");
    // #[gamma::skip(iter.first_to_last, reason = "one scheme is left, as asserted")]
    let scheme = *fitting.first().expect("one scheme fits");
    let named = |part: Part| part.component_of(scheme) == config.text(part.key().name);
    assert!(Part::ALL.into_iter().all(named), "{scheme} has the configuration's components");
    Ok(scheme)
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
    /// An output or the run's directory could not be written.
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

/// The time that a restart goes on from and the time it ends at.
#[derive(Clone, Copy, Debug)]
struct Times {
    /// The checkpoint's time: finite and not negative.
    reached: f64,
    /// The end time of the restarted run: positive and finite.
    end: f64,
    /// Whether the run that wrote the checkpoint ended there, at a time that is no multiple of
    /// an output's interval ([`ended_between`]).
    ended: bool,
}

/// How a run's outputs start.
#[derive(Debug)]
struct Start<'start, Own> {
    /// The outputs that the configuration asks for.
    outputs: &'start Outputs,
    /// The checkpoint outputs and the reductions, initialised by their kinds.
    fields: FieldOutputs<Own>,
    /// The number of the first output time of each output of [`Outputs::timed`], in its order: 0
    /// from the initial conditions, and after a restart the first after the checkpoint's time
    /// (`restart_firsts`).
    firsts: &'start [u32],
    /// The fields in which a restart's checkpoint, or one before it, differs from this build,
    /// which the outputs record (`Provenance::different_build`).
    different_build: &'start str,
}

/// The checkpoint that a restart goes on from, and its place in its run.
#[derive(Clone, Copy, Debug)]
pub struct Resume<'checkpoint> {
    /// The checkpoint, opened.
    pub checkpoint: &'checkpoint Checkpoint,
    /// The checkpoint's own number among its output's output times (`checkpoint_number`).
    pub number: u32,
    /// Whether the run that wrote the checkpoint ended there, at a time that is no multiple of
    /// an output's time interval, bit for bit (`ended_between`).
    pub ended: bool,
}

/// What a command writes to: its report, its error and its files.
#[derive(Debug)]
pub struct Outlets<Report, Errors, Store> {
    /// Where the report goes: stdout in a problem binary.
    pub report: Report,
    /// Where an error goes, as one `ERROR` line: stderr in a problem binary.
    pub errors: Errors,
    /// Where the files of the `scalars` outputs go.
    pub disk: Store,
}

/// The output times of a checkpoint output or a reduction, checked.
#[derive(Clone, Copy, Debug)]
struct Schedule {
    /// The simulation time between outputs: positive and finite.
    time_interval: f64,
}

/// A checkpoint output of the configuration, checked.
#[derive(Clone, Debug)]
struct CheckpointTable {
    /// The output's name.
    name: Box<str>,
    /// Its output times.
    schedule: Schedule,
}

/// A reduction of the configuration, its output times checked.
#[derive(Clone, Debug)]
struct ReductionTable {
    /// The output's name.
    name: Box<str>,
    /// Its output times.
    schedule: Schedule,
}

/// The outputs of a run that write fields of the state, initialised by their kinds, each kind in
/// the order of [`Outputs`].
#[derive(Debug)]
struct FieldOutputs<Own> {
    /// The checkpoint outputs.
    checkpoints: Box<[Initialised<output::Checkpoint>]>,
    /// The reductions.
    reductions: Box<[Initialised<AnyReduction<Own>>]>,
}

/// A `scalars` output of the configuration, checked.
#[derive(Clone, Debug)]
struct ScalarsTable {
    /// The output's name.
    name: Box<str>,
    /// The steps between lines: positive.
    step_interval: u32,
}

/// The outputs of a run, checked, each kind sorted by name.
#[derive(Clone, Debug)]
struct Outputs {
    /// The checkpoint outputs.
    checkpoints: Box<[CheckpointTable]>,
    /// The reductions.
    reductions: Box<[ReductionTable]>,
    /// The `scalars` outputs.
    scalars: Box<[ScalarsTable]>,
}

/// What the file of a `scalars` output is cut and flushed through: a [`File`], or a stand-in that
/// a test makes refuse.
pub trait Sink {
    /// Makes the sink `length` bytes long.
    ///
    /// # Errors
    ///
    /// The operating system's, when it refuses the length.
    fn set_len(&self, length: u64) -> io::Result<()>;

    /// Flushes everything written to the disk.
    ///
    /// # Errors
    ///
    /// The operating system's, when it cannot flush.
    fn sync_all(&self) -> io::Result<()>;
}

impl Sink for File {
    fn set_len(&self, length: u64) -> io::Result<()> {
        Self::set_len(self, length)
    }

    fn sync_all(&self) -> io::Result<()> {
        Self::sync_all(self)
    }
}

/// Where the files of a run's `scalars` outputs go: the [`FileSystem`], or in a test a stand-in
/// that refuses a write.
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

/// Where a run is among the output times of one output.
#[derive(Clone, Copy, Debug)]
struct Timer {
    /// The output times.
    schedule: Schedule,
    /// The number of the next output time to write.
    next: u32,
}

/// A checkpoint output of a run, with everything that writing it needs.
#[derive(Debug)]
struct CheckpointOutput {
    /// Its output times.
    timer: Timer,
    /// The writer of every output time.
    writer: FieldWriter<output::Checkpoint>,
}

/// A reduction of a run, with everything that writing it needs.
#[derive(Debug)]
struct ReductionOutput<Own> {
    /// Its output times.
    timer: Timer,
    /// The writer of every output time.
    writer: FieldWriter<AnyReduction<Own>>,
}

/// A `scalars` output of a run, with everything that writing it needs.
struct ScalarsOutput<Out: Write> {
    /// The steps between lines.
    step_interval: u32,
    /// The file's path, which an error names.
    path: Box<str>,
    /// The writer of the file.
    writer: StepWriter<BufWriter<Out>>,
}

/// A run, initialised: the solver and everything that writes its outputs, those of the problem's
/// own kinds, `Own`, included.
pub struct Run<P: Problem, Store: Disk = FileSystem, Own = NoOwn>
where
    SystemOf<P::Combination>: VariableNames,
{
    /// The solver.
    solver: Solver<P>,
    /// The checkpoint outputs.
    checkpoints: Box<[CheckpointOutput]>,
    /// The reductions.
    reductions: Box<[ReductionOutput<Own>]>,
    /// The `scalars` outputs.
    scalars: Box<[ScalarsOutput<Store::File>]>,
    /// One variable's interior cells of one block, gathered for its conservation total.
    cells: Box<[f64]>,
    /// The conservation total of each variable, for a line of the `scalars` outputs.
    totals: Box<[f64]>,
}

impl<P: Problem, Store: Disk, Own> fmt::Debug for Run<P, Store, Own>
where
    SystemOf<P::Combination>: VariableNames,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(!self.cells.is_empty(), "a block has interior cells");
        assert!(!self.totals.is_empty(), "an equation system has a variable");
        f.debug_struct("Run")
            .field("solver", &self.solver)
            .field("checkpoints", &self.checkpoints)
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

impl From<NdfError> for CommandError {
    /// The output's error, whose message names its path already.
    fn from(error: NdfError) -> Self {
        assert!(!error.message.is_empty(), "an output error has a message");
        Self::new(CommandReason::Write, error.message.into_string())
    }
}

impl From<WriteError> for CommandError {
    /// The output's error: the container's, or its kind's refusal of a value, which names the
    /// output.
    fn from(error: WriteError) -> Self {
        match error {
            WriteError::Container(container) => container.into(),
            WriteError::Refused(refusal) => {
                assert!(!refusal.is_empty(), "a refusal says what is wrong");
                assert!(!refusal.contains('\n'), "a refusal is one line: {refusal}");
                Self::new(CommandReason::Write, refusal.into_string())
            }
        }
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

/// Whether `schema` lists every key of [`CLI_KEYS`], each with its kind: the outputs' with any
/// kinds of the problem's own.
#[must_use]
pub fn schema_holds_cli_keys(schema: &[Key]) -> bool {
    assert!(!schema.is_empty(), "a schema has keys");
    // The keys are constants that share no name, so `any` finds what `all` does:
    // #[gamma::skip(iter.all_to_any, reason = "the constant keys share no name")]
    let distinct =
        CLI_KEYS.iter().all(|key| SOLVER_KEYS.iter().all(|solver| solver.name != key.name));
    assert!(distinct, "the command line reads keys of its own, not the solver's");
    // #[gamma::skip(iter.all_to_any, reason = "CLI_KEYS holds one key")]
    CLI_KEYS.iter().all(|key| {
        let alike = |listed: &Key| discriminant(&listed.kind) == discriminant(&key.kind);
        schema.iter().any(|listed| listed.name == key.name && alike(listed))
    })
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
fn configured<P, Store, Own>(
    problem: P,
    parsed: &Arguments<'_>,
    config: &Config,
    disk: Store,
) -> Result<String, CommandError>
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Store: Disk,
    Own: FieldOutput,
{
    assert_ne!(parsed.command, Command::Restart, "a restart reads a checkpoint");
    assert!(!parsed.allow_different_build, "only a restart allows a different build");
    if parsed.command == Command::Check {
        let solver = Solver::init(config, problem)
            .map_err(|error| refused_in(parsed.file, &error.message))?;
        assert_eq!(solver.steps().value(), 0, "a check takes no step");
        let outputs = outputs_read(config, solver.end_time())
            .map_err(|message| refused_in(parsed.file, &message))?;
        let fields: FieldOutputs<Own> = fields_initialise(config, &outputs, &solver)
            .map_err(|message| refused_in(parsed.file, &message))?;
        let count = fields.checkpoints.len() + fields.reductions.len() + outputs.scalars.len();
        assert_eq!(count, config.outputs().len(), "a check reads every output");
        return Ok(format!("{}: valid", echo(parsed.file)));
    }
    let run = Run::<P, Store, Own>::init_with(config, problem, disk)
        .map_err(|error| named_in(parsed.file, error))?;
    let directory = Box::<str>::from(run.solver.run_directory());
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
fn restarted<P, Store, Own>(
    problem: P,
    parsed: &Arguments<'_>,
    output: Output,
    disk: Store,
) -> Result<String, CommandError>
where
    P: Problem,
    SystemOf<P::Combination>: VariableNames,
    Store: Disk,
    Own: FieldOutput,
{
    assert_eq!(parsed.command, Command::Restart, "a restart reads a checkpoint");
    let file = parsed.file;
    let checkpoint = checkpoint_checked::<P>(parsed, output)?;
    let recorded_input = Input { file, text: &checkpoint.output.configuration, overrides: &[] };
    let recorded = Config::parse(recorded_input, P::SCHEMA)?;
    let index = &checkpoint.output.index;
    let time_start = index.moment.time;
    let number = checkpoint_number(&recorded, &index.description.output.name, time_start, file)?;
    let ended = ended_between(&recorded, time_start);
    let input = Input { overrides: &parsed.overrides, ..recorded_input };
    let config = Config::parse(input, P::SCHEMA)?;
    if let Some(key) = key_changed(P::SCHEMA, &recorded, &config) {
        let allowed: Vec<&str> = RESTART_KEYS.iter().map(|allowed_key| allowed_key.name).collect();
        let message = format!(
            "--set of {key} would change what the restart computes, which gives the bits of \
             the run it goes on from (ADR-0041, point 8); on restart, set only {} or \
             {RESTART_OUTPUT_KEYS}, or start a new run",
            allowed.join(", ")
        );
        return Err(refused_in(file, &message));
    }
    let steps_start = checkpoint.steps.value();
    let resume = Resume { checkpoint: &checkpoint, number, ended };
    let run = Run::<P, Store, Own>::init_restart(&config, problem, resume, disk)
        .map_err(|error| named_in(file, error))?;
    let directory = Box::<str>::from(run.solver.run_directory());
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
        time_start,
        steps_start,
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

/// The number of the checkpoint `file` at `time` among the output times of the output `name` of the
/// run that wrote it, whose configuration was `recorded`: the one whose time is `time`, bit for
/// bit. That run computed its outputs' times from the same configuration, so the same computation
/// finds it.
///
/// # Errors
///
/// [`CommandReason::Read`] when the recorded end time is not positive or its outputs are refused,
/// when `name` is not one of its checkpoint outputs, or when the time is past the recorded end
/// time or is not the time of one of the output's: no run writes such a checkpoint.
fn checkpoint_number(
    recorded: &Config,
    name: &str,
    time: f64,
    file: &str,
) -> Result<u32, CommandError> {
    assert!(time >= 0.0, "the reader refuses a negative time: {time}");
    assert!(!file.is_empty(), "the arguments name the checkpoint");
    let damaged = |problem: &str| {
        let shown = echo(file);
        let message = format!("{shown}: {problem}; the checkpoint is damaged, write it again");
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
    let outputs = outputs_read(recorded, end).map_err(|problem| damaged(&problem))?;
    let Some(table) = outputs.checkpoints.iter().find(|table| &*table.name == name) else {
        let shown = echo(name);
        return Err(damaged(&format!("its configuration has no checkpoint output `{shown}`")));
    };
    let number = table.schedule.output_first_where(end, |output| output >= time);
    let found = table.schedule.output_time(number, end);
    if found.to_bits() != time.to_bits() {
        return Err(damaged(&format!(
            "the checkpoint's time {time:e} is not the time of an output of its run, whose \
             next output is at {found:e}"
        )));
    }
    Ok(number)
}

/// Whether the run of `recorded` that wrote a checkpoint at `time` ended there, between the times
/// of its checkpoint outputs and reductions: `time` is its end time, and no output number times an
/// output's interval is `time`, bit for bit. A run that goes on stops at each such product, so an
/// end at one is a time that it passes through, like a time before the end.
fn ended_between(recorded: &Config, time: f64) -> bool {
    assert!(time >= 0.0, "the reader refuses a negative time: {time}");
    if time.to_bits() != recorded.float(KEY_END.name).to_bits() {
        return false;
    }
    assert!(time > 0.0, "the checkpoint's end time is positive, as checked: {time}");
    !recorded.outputs().iter().any(|table| match table.kind {
        OutputKind::Checkpoint { time_interval }
        | OutputKind::Reduction(Reduction { time_interval, .. }) => {
            Schedule { time_interval }.reaches(time)
        }
        OutputKind::Scalars { .. } => false,
    })
}

/// The first key of `schema` outside [`RESTART_KEYS`] whose value differs between `recorded`,
/// the checkpoint's configuration, and `config`, the restart's, or the first setting of an output
/// that does, but for [`RESTART_OUTPUT_KEYS`].
fn key_changed(schema: &'static [Key], recorded: &Config, config: &Config) -> Option<String> {
    assert!(schema_holds_solver_keys(schema), "a problem's schema lists SOLVER_KEYS");
    let changed = schema.iter().filter(|key| !RESTART_KEYS.contains(key)).find_map(|key| {
        let name = key.name;
        let differs = match key.kind {
            Kind::Text => recorded.text(name) != config.text(name),
            Kind::Integer => recorded.integer(name) != config.integer(name),
            Kind::Float | Kind::Courant | Kind::Speed => {
                recorded.float(name).to_bits() != config.float(name).to_bits()
            }
            Kind::Boolean => recorded.boolean(name) != config.boolean(name),
            Kind::Cells => recorded.cells(name) != config.cells(name),
            Kind::Output(_) => return output_changed(recorded.outputs(), config.outputs()),
        };
        differs.then(|| name.to_owned())
    });
    assert!(changed.is_none() || recorded != config, "a changed key changes the configuration");
    changed
}

/// The first setting in which the outputs `config` of a restart differ from the checkpoint's,
/// `recorded`, but for the interval of a `scalars` output and the keys that a reduction's kind
/// declares: a new output, or another kind or `time_interval`.
fn output_changed(recorded: &[OutputTable], config: &[OutputTable]) -> Option<String> {
    let changed = config.iter().find_map(|OutputTable { name, kind }| {
        let Some(before) = recorded.iter().find(|table| table.name == *name) else {
            return Some(format!("output.{name}"));
        };
        if before.kind.name() != kind.name() {
            return Some(format!("output.{name}.kind"));
        }
        match (&before.kind, kind) {
            (
                OutputKind::Checkpoint { time_interval: earlier },
                OutputKind::Checkpoint { time_interval: later },
            )
            | (
                OutputKind::Reduction(Reduction { time_interval: earlier, .. }),
                OutputKind::Reduction(Reduction { time_interval: later, .. }),
            ) => (earlier.to_bits() != later.to_bits())
                .then(|| format!("output.{name}.{TIME_INTERVAL}")),
            _ => None,
        }
    });
    assert!(config.len() >= recorded.len(), "a `--set` removes no output");
    assert!(changed.is_some() || config.len() == recorded.len(), "a new output is a change");
    changed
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

/// Reads and checks the outputs of `config`, for a run that ends at `end`. A refusal is a message
/// that names the key, the allowed range and the fix.
fn outputs_read(config: &Config, end: f64) -> Result<Outputs, String> {
    assert!(end > 0.0, "the solver checked that the end time is positive: {end}");
    assert!(end.is_finite(), "the solver checked that the end time is finite: {end}");
    let mut checkpoints = Vec::new();
    let mut reductions = Vec::new();
    let mut scalars = Vec::new();
    for OutputTable { name, kind } in config.outputs() {
        let schedule_of = |time_interval: f64| {
            let key = format!("output.{name}.{TIME_INTERVAL}");
            schedule_checked(&key, Schedule { time_interval }, end)
        };
        match *kind {
            OutputKind::Checkpoint { time_interval } => {
                let schedule = schedule_of(time_interval)?;
                checkpoints.push(CheckpointTable { name: name.clone(), schedule });
            }
            OutputKind::Reduction(Reduction { time_interval, .. }) => {
                let schedule = schedule_of(time_interval)?;
                reductions.push(ReductionTable { name: name.clone(), schedule });
            }
            OutputKind::Scalars { step_interval } => {
                let key = format!("output.{name}.{STEP_INTERVAL}");
                let interval = step_interval_read(&key, step_interval)?;
                scalars.push(ScalarsTable { name: name.clone(), step_interval: interval });
            }
        }
    }
    let read = checkpoints.len() + reductions.len() + scalars.len();
    assert_eq!(read, config.outputs().len(), "every output is read");
    Ok(Outputs {
        checkpoints: checkpoints.into(),
        reductions: reductions.into(),
        scalars: scalars.into(),
    })
}

impl Outputs {
    /// The name and the output times of each output that has some: the checkpoint outputs, then
    /// the reductions.
    fn timed(&self) -> impl Iterator<Item = (&str, Schedule)> {
        let checkpoints = self.checkpoints.iter().map(|table| (&*table.name, table.schedule));
        let reductions = self.reductions.iter().map(|table| (&*table.name, table.schedule));
        checkpoints.chain(reductions)
    }
}

/// The checkpoint outputs and the reductions of `outputs`, which were read from `config`, each
/// initialised by its kind for the state of `solver`. A refusal is a message that names the key,
/// what is wrong and the fix.
fn fields_initialise<P: Problem, Own: FieldOutput>(
    config: &Config,
    outputs: &Outputs,
    solver: &Solver<P>,
) -> Result<FieldOutputs<Own>, String>
where
    SystemOf<P::Combination>: VariableNames,
{
    let state = state_layout(solver);
    let request = |name: &'_ str| {
        let mut tables = config.outputs().iter();
        let table = tables.find(|table| &*table.name == name);
        let OutputTable { name: output, kind } = table.expect("the output was read from config");
        assert_ne!(kind.name(), KIND_SCALARS, "a `scalars` output writes no field");
        Request { output, kind, config, state: &state }
    };
    let checkpoints: Result<Box<[_]>, String> =
        outputs.checkpoints.iter().map(|table| output::initialise(request(&table.name))).collect();
    let reductions: Result<Box<[_]>, String> =
        outputs.reductions.iter().map(|table| output::initialise(request(&table.name))).collect();
    // `output::Checkpoint::init` always succeeds, so the checkpoints hold no error:
    let fields = FieldOutputs {
        // #[gamma::skip(try.propagate_to_unwrap, reason = "a checkpoint's init refuses nothing")]
        checkpoints: checkpoints?,
        reductions: reductions?,
    };
    let count = fields.checkpoints.len() + fields.reductions.len();
    assert_eq!(count, outputs.timed().count(), "every output that writes fields is initialised");
    Ok(fields)
}

/// The state of `solver` as the outputs see it.
fn state_layout<P: Problem>(solver: &Solver<P>) -> StateLayout
where
    SystemOf<P::Combination>: VariableNames,
{
    let names = <SystemOf<P::Combination> as VariableNames>::NAMES;
    let count = CellCount::from_usize(names.len()).value();
    let variables = <SystemOf<P::Combination> as Variables>::COUNT;
    assert_eq!(count, variables.value(), "one name per variable");
    let mesh = output::unit_mesh(cells_of(solver));
    assert_eq!(mesh.cells, mesh.block_cells, "M0's one block covers the domain");
    StateLayout { mesh, variables: output::variables(names) }
}

impl Timer {
    /// The number of the output time that is due at `moment`, in a run that ends at `end`, if one
    /// is: the next one, which the timer then leaves behind.
    fn due(&mut self, moment: Moment, end: f64) -> Option<u32> {
        let time = moment.time;
        let number = self.next;
        let next = self.schedule.output_time(number, end);
        assert!(next >= time, "the run stops at each output's time: {next}");
        if next > time {
            return None;
        }
        self.next += 1;
        assert!(number <= NUMBER_MAX, "init leaves the end time a number: {number}");
        Some(number)
    }
}

/// An upper bound on the passes of the loop in [`Run::complete`] before its last one, for a run
/// with `outputs` checkpoint outputs and reductions: each of these passes writes an output numbered
/// below [`NUMBER_MAX`].
fn passes_max(outputs: u64) -> u64 {
    outputs * u64::from(NUMBER_MAX)
}

/// Checks `schedule`, whose interval is the value of `key`, for a run that ends at `end`: the
/// interval is positive, and the end time's output has a number of six digits.
fn schedule_checked(key: &str, schedule: Schedule, end: f64) -> Result<Schedule, String> {
    let Schedule { time_interval } = schedule;
    assert!(time_interval.is_finite(), "a float of the configuration is finite");
    if time_interval <= 0.0 {
        return Err(format!(
            "{key} = {time_interval} is not positive; set the simulation time between outputs, \
             above 0"
        ));
    }
    if schedule.output_time(NUMBER_MAX, end) < end {
        return Err(format!(
            "{key} = {time_interval} fits about {:e} times in time.end = {end}, so the outputs \
             would be numbered past {NUMBER_MAX}, the largest number of six digits; raise {key}",
            end / time_interval,
        ));
    }
    assert!(end > 0.0, "the solver checked that the end time is positive: {end}");
    Ok(schedule)
}

/// Checks `steps`, the value of `key`, the step interval of a `scalars` output.
fn step_interval_read(key: &str, steps: i64) -> Result<u32, String> {
    assert!(key.ends_with(STEP_INTERVAL), "the key is a step interval's: {key}");
    let Some(interval) = u32::try_from(steps).ok().filter(|&interval| interval > 0) else {
        return Err(format!(
            "{key} = {steps} is outside 1 to {}; set the steps between lines of the output",
            u32::MAX,
        ));
    };
    assert!(interval > 0, "the interval is positive");
    Ok(interval)
}

impl Schedule {
    /// The time of the output numbered `number`, in a run that ends at `end`: `number` output
    /// intervals, or the end time when that is not earlier than the float just below the end
    /// time. The output before the end time is then always more than one float earlier, and
    /// never joined to it by a step of an ulp.
    fn output_time(self, number: u32, end: f64) -> f64 {
        let interval = self.time_interval;
        assert!(interval > 0.0, "the output interval is positive: {interval}");
        assert!(end > 0.0, "the end time is positive: {end}");
        let time = f64::from(number) * interval;
        if time.next_up() >= end { end } else { time }
    }

    /// Whether an output number times the interval is `end`, the end time of a run that this
    /// schedule was checked for, bit for bit.
    fn reaches(self, end: f64) -> bool {
        let last = self.output_first_where(end, |output| output >= end);
        let found = self.output_time(last, end);
        assert_eq!(found.to_bits(), end.to_bits(), "output {last} is at the end time");
        (f64::from(last) * self.time_interval).to_bits() == end.to_bits()
    }

    /// The number of the first output that a restart from the time reached writes, in a run that
    /// ends later.
    ///
    /// From a time that the run that went on stops at, it is the first output of this schedule
    /// later than that time, as that run writes next. That is a time in the middle of a run, or
    /// the end of a run at a multiple of an output's time interval. From another end
    /// ([`ended_between`]), it is the first output more than one float later, or the end time's.
    ///
    /// An output one float after such an end is the one that the end stands for, as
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
    ///
    /// From a time that the run that went on stops at, no output is folded: the outputs of another
    /// schedule may lie one float after it, and that run stops at each of them.
    fn output_after(self, times: Times) -> u32 {
        let Times { reached: time, end, ended } = times;
        assert!(time < end, "a time before the end time has an output after it: {time}");
        assert!(time >= 0.0, "the time is not negative: {time}");
        let beyond = if ended { time.next_up() } else { time };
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
        let (mut low, mut high) = (0_u32, NUMBER_MAX);
        let time_of = |number: u32| self.output_time(number, end);
        let last = time_of(high);
        assert_eq!(last.to_bits(), end.to_bits(), "init refuses a schedule past the last number");
        assert!(holds(last), "the condition holds of the end time");
        // A pass once `low` meets `high` keeps them, as `holds` holds of `high`'s time:
        // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "it keeps them")]
        // The numbers up to `NUMBER_MAX` need 20 halvings, so one pass fewer than 32 is enough:
        // #[gamma::skip(literal.int_increment, expr.decrement, reason = "20 passes are enough")]
        let halvings = 0..u32::BITS;
        for _ in halvings {
            // Once `low` meets `high`, a pass keeps them, so the break only saves passes:
            // #[gamma::skip(cond.always_false, reason = "a pass keeps low and high")]
            // #[gamma::skip(loop.break_to_continue, loop.delete_break, reason = "the same")]
            if low == high {
                break;
            }
            // A split at a third finds the same number, in 32 passes at most:
            // #[gamma::skip(literal.int_increment, reason = "thirds end within 32 passes too")]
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

/// The volume of a cell of `solver`, which all cells of all its blocks share.
fn cell_volume<P: Problem>(solver: &Solver<P>) -> f64 {
    let mut volumes = solver.blocks().map(|(_, block)| {
        let geometry = block.geometry();
        geometry.row.spacing * geometry.along_y.spacing * geometry.along_z.spacing
    });
    let volume = volumes.next().expect("a solver holds a block");
    assert!(volume > 0.0, "the cell volume is positive, not underflowed: {volume}");
    for other in volumes {
        assert_eq!(other.to_bits(), volume.to_bits(), "the cells of all blocks have one volume");
    }
    volume
}

/// Copies the interior cells of `variable` of `block` of `solver` into `cells`, in the order in
/// which an output stores them and `Solver::restore` reads them back.
fn state_gather<P: Problem>(
    solver: &Solver<P>,
    block: BlockNumber,
    variable: VariableNumber,
    cells: &mut [f64],
) {
    let position = usize::try_from(block.value()).expect("a u32 fits in usize");
    let (_, contents) = solver.blocks().nth(position).expect("the block is one of the solver's");
    assert!(variable.value() < contents.layout().variables().value(), "one of its variables");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    interior_gather(&contents, VariableIndex::new(variable.value()), cells);
    assert!(!cells.is_empty(), "a block has interior cells");
}

impl<P: Problem, Store: Disk> Run<P, Store>
where
    SystemOf<P::Combination>: VariableNames,
{
    /// Does what [`Run::init_with`] does, for a problem that adds no output kind.
    ///
    /// # Errors
    ///
    /// As [`Run::init_with`].
    pub fn init(config: &Config, problem: P, disk: Store) -> Result<Self, CommandError> {
        Self::init_with(config, problem, disk)
    }
}

impl<P: Problem, Store: Disk, Own: FieldOutput> Run<P, Store, Own>
where
    SystemOf<P::Combination>: VariableNames,
{
    /// Initialises the solver, checks the outputs, creates the run's directory and, on `disk`,
    /// the files of the `scalars` outputs, and allocates everything that writing the outputs
    /// needs.
    ///
    /// # Errors
    ///
    /// [`CommandReason::Configuration`] for a value that the solver, the command line or an
    /// output's kind refuses, [`CommandReason::Write`] when the run's directory or a file cannot be
    /// created.
    pub fn init_with(config: &Config, problem: P, mut disk: Store) -> Result<Self, CommandError> {
        let solver = Solver::init(config, problem).map_err(configuration_refused)?;
        assert_eq!(solver.steps().value(), 0, "a new solver has taken no step");
        let outputs = outputs_read(config, solver.end_time()).map_err(configuration_error)?;
        let fields = fields_initialise(config, &outputs, &solver).map_err(configuration_error)?;
        let firsts = vec![0; outputs.timed().count()];
        let start = Start { outputs: &outputs, fields, firsts: &firsts, different_build: "" };
        let create = |paths: &[Box<str>]| {
            assert_eq!(paths.len(), outputs.scalars.len(), "a path per `scalars` output");
            paths.iter().map(|path| scalars_create(&mut disk, path)).collect()
        };
        Self::assemble(config, solver, start, create)
    }

    /// Initialises the solver as [`Run::init`] does, then sets its state, time and steps from
    /// the checkpoint of `resume` (`crate::restart`), so that the run goes on where the
    /// checkpoint's run was. The outputs record the checkpoint's `different_build`, the
    /// checkpoint outputs and the reductions go on after the checkpoint (`restart_firsts`), and the
    /// files of the
    /// `scalars` outputs keep the lines of the steps before the checkpoint's, and that step's own
    /// line only when the step falls on the output's interval (`crate::restart::diagnostics_kept`).
    ///
    /// # Errors
    ///
    /// As [`Run::init`], and [`CommandReason::Configuration`] when the checkpoint's blocks are not
    /// those of the configuration, when its time is not before the end time, or when its state
    /// is not finite, or when a first output would replace the checkpoint.
    /// [`CommandReason::Read`] when a `scalars` file holds a line that is not one of
    /// diagnostics, or when the checkpoint's path cannot be resolved; [`CommandReason::Write`]
    /// when a first output's path cannot be resolved for another reason than its absence.
    ///
    /// # Panics
    ///
    /// When the number of `resume` cannot be the checkpoint's own: when the restart's first output
    /// time of its output is neither that number nor the one after it (`restart_firsts`).
    pub fn init_restart(
        config: &Config,
        problem: P,
        resume: Resume<'_>,
        mut disk: Store,
    ) -> Result<Self, CommandError> {
        let Resume { checkpoint, number, .. } = resume;
        assert!(number <= NUMBER_MAX, "an output time's number has six digits: {number}");
        let mut solver = Solver::init(config, problem).map_err(configuration_refused)?;
        let held = &checkpoint.output.index;
        let StateLayout { mesh, variables } = state_layout(&solver);
        let shape = (&held.description.mesh, &held.description.variables, held.table.count);
        if shape != (&mesh, &variables, BLOCKS) {
            let message = format!(
                "the checkpoint holds {}, and its configuration makes {}; restart from an output \
                 of this problem",
                blocks_text(shape.0, shape.1, shape.2),
                blocks_text(&mesh, &variables, BLOCKS)
            );
            return Err(configuration_error(message));
        }
        let blocks = &checkpoint.output.blocks;
        let time = held.moment.time;
        solver.restore(time, checkpoint.steps, blocks).map_err(configuration_refused)?;
        let outputs = outputs_read(config, solver.end_time()).map_err(configuration_error)?;
        let fields = fields_initialise(config, &outputs, &solver).map_err(configuration_error)?;
        let firsts = restart_firsts(&outputs, &solver, resume)?;
        let start = Start {
            outputs: &outputs,
            fields,
            firsts: &firsts,
            different_build: &checkpoint.different_build,
        };
        let steps = solver.steps();
        let reopen = |paths: &[Box<str>]| scalars_reopen(&mut disk, &outputs.scalars, paths, steps);
        Self::assemble(config, solver, start, reopen)
    }

    /// Creates the run's directory, opens the files of the `scalars` outputs of `start` with
    /// `open`, which is given their paths, in the outputs' order, and allocates everything that
    /// writing the outputs of `solver` needs.
    fn assemble<Open>(
        config: &Config,
        solver: Solver<P>,
        start: Start<'_, Own>,
        open: Open,
    ) -> Result<Self, CommandError>
    where
        Open: FnOnce(&[Box<str>]) -> Result<Vec<Store::File>, CommandError>,
    {
        let directory = solver.run_directory();
        fs::create_dir_all(directory).map_err(|error| {
            let message =
                format!("{}: {error}: check that the directory can be created", echo(directory));
            CommandError::new(CommandReason::Write, message)
        })?;
        let names = <SystemOf<P::Combination> as VariableNames>::NAMES;
        let tables = &start.outputs.scalars;
        assert!(!names.is_empty(), "an equation system has a variable");
        let (checkpoints, reductions) = writers_make(config, &solver, start);
        let path_of = |table: &ScalarsTable| {
            format!("{directory}/{}{SCALARS_EXTENSION}", table.name).into_boxed_str()
        };
        let paths: Vec<Box<str>> = tables.iter().map(path_of).collect();
        let files = open(&paths)?;
        assert_eq!(files.len(), tables.len(), "a file per `scalars` output");
        let opened = tables.iter().zip(paths).zip(files);
        let outputs = opened.map(|((table, path), file)| {
            let writer = StepWriter::new(BufWriter::new(file), names, &[]);
            ScalarsOutput { step_interval: table.step_interval, path, writer }
        });
        let scalars: Box<[ScalarsOutput<Store::File>]> = outputs.collect();
        let interior = CellCount::new(cells_of(&solver).iter().product::<u32>());
        Ok(Self {
            solver,
            checkpoints,
            reductions,
            scalars,
            cells: vec![f64::NAN; interior.to_usize()].into_boxed_slice(),
            totals: vec![f64::NAN; names.len()].into_boxed_slice(),
        })
    }

    /// Runs to the end time, writing the outputs, and returns the time and the steps reached. It
    /// allocates nothing unless it fails.
    ///
    /// # Errors
    ///
    /// [`CommandReason::Step`] for a step that went wrong or a run past [`STEPS_MAX`] steps,
    /// [`CommandReason::Write`] when an output cannot be written.
    pub fn complete(mut self) -> Result<(f64, u32), CommandError> {
        let end = self.solver.end_time();
        assert!(self.solver.time() < end, "a run starts before its end time");
        // Each pass but the last writes a checkpoint or a reduction before the end time, whose
        // number is below NUMBER_MAX, as init checked. The last pass returns, so a larger bound
        // changes nothing:
        // #[gamma::skip(expr.increment, reason = "a larger bound is never reached")]
        let outputs = u64::try_from(self.timers().count()).expect("a count fits in u64");
        // #[gamma::skip(expr.increment, reason = "a larger bound is never reached")]
        let passes = 0..=passes_max(outputs);
        for _ in passes {
            let target = self.target();
            self.advance_to(target)?;
            self.fields_write()?;
            if target >= end {
                assert_eq!(self.solver.time().to_bits(), end.to_bits(), "the run ends at time.end");
                let reached = (self.solver.time(), self.solver.steps().value());
                assert!(reached.1 > 0, "a run to a positive end time takes a step");
                self.scalars_finish()?;
                return Ok(reached);
            }
        }
        panic!("init leaves each output a number for time.end");
    }

    /// The timer of each checkpoint output and reduction.
    fn timers(&self) -> impl Iterator<Item = Timer> {
        let checkpoints = self.checkpoints.iter().map(|output| output.timer);
        checkpoints.chain(self.reductions.iter().map(|output| output.timer))
    }

    /// The time that the run stops at next: the first time of the checkpoint outputs' and the
    /// reductions' next ones, or the end time without either. The times of two outputs are not
    /// folded into one: with intervals of 0.1 and 0.3 the run stops at 0.3 and, a step of one
    /// float later, at `3 × 0.1 = 0.30000000000000004`.
    fn target(&self) -> f64 {
        let end = self.solver.end_time();
        let mut target = end;
        for Timer { schedule, next } in self.timers() {
            let time = schedule.output_time(next, end);
            assert!(time >= self.solver.time(), "no output lies behind the time reached");
            // #[gamma::skip(relational.lt_to_le, reason = "a tie keeps a time of equal value")]
            target = if time < target { time } else { target };
        }
        assert!(target <= end, "a run stops at its end time at the latest");
        target
    }

    /// Steps to exactly `target`, writing the lines of the `scalars` outputs that are due.
    fn advance_to(&mut self, target: f64) -> Result<(), CommandError> {
        assert!(target >= self.solver.time(), "a run never goes back in time: {target}");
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
            self.scalars_write(time_step)?;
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

    /// Writes the state reached to each checkpoint output, and then each reduction, whose next
    /// time it is.
    fn fields_write(&mut self) -> Result<(), CommandError> {
        let Self { solver, checkpoints, reductions, .. } = self;
        let (time, end) = (solver.time(), solver.end_time());
        let moment = Moment { time, steps: u64::from(solver.steps().value()) };
        assert!(time <= end, "a run stops at its end time at the latest: {time}");
        assert_eq!(moment.steps == 0, time <= 0.0, "a step takes time: {moment:?}");
        let gather = |block: BlockNumber, variable: VariableNumber, cells: &mut [f64]| {
            // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
            state_gather(solver, block, variable, cells);
        };
        for CheckpointOutput { timer, writer } in checkpoints {
            if let Some(number) = timer.due(moment, end) {
                writer.write(number, moment, gather)?;
            }
        }
        for ReductionOutput { timer, writer } in reductions {
            if let Some(number) = timer.due(moment, end) {
                writer.write(number, moment, gather)?;
            }
        }
        Ok(())
    }

    /// Writes the line of the step just taken, of length `time_step`, to each `scalars` output
    /// that is due: every `step_interval` steps, and after the step that reaches the end time.
    fn scalars_write(&mut self, time_step: f64) -> Result<(), CommandError> {
        let Self { solver, scalars, cells, totals, .. } = self;
        let steps = solver.steps().value();
        let ended = solver.time() >= solver.end_time();
        let due = |interval: u32| ended || steps.is_multiple_of(interval);
        if !scalars.iter().any(|output| due(output.step_interval)) {
            return Ok(());
        }
        let volume = cell_volume(solver);
        // #[gamma::skip(expr.decrement, reason = "far fewer variables than u32::MAX")]
        let variable_numbers = 0..u32::MAX;
        for (variable, total) in variable_numbers.map(VariableIndex::new).zip(&mut *totals) {
            let mut sum = ExactSum::zero();
            for (_, block) in solver.blocks() {
                // #[gamma::skip(call_result.default, reason = "interior_gather returns nothing")]
                interior_gather(&block, variable, cells);
                block_add(&mut sum, cells);
            }
            *total = conservation_total(&sum, volume);
        }
        let record = StepRecord {
            step: u64::from(steps),
            time: solver.time(),
            time_step,
            totals,
            activations: &[],
        };
        assert!(record.step > 0, "diagnostics follow a step");
        for output in scalars.iter_mut().filter(|output| due(output.step_interval)) {
            let written = output.writer.write_step(&record);
            written.map_err(|error| scalars_error(&output.path, &error))?;
        }
        Ok(())
    }

    /// Flushes the files of the `scalars` outputs to the disk.
    fn scalars_finish(self) -> Result<(), CommandError> {
        let Self { solver, scalars, .. } = self;
        let end = (solver.time().to_bits(), solver.end_time().to_bits());
        assert_eq!(end.0, end.1, "the outputs are finished at the end time");
        for ScalarsOutput { path, writer, .. } in scalars {
            let refused = |error: io::Error| scalars_error(&path, &error);
            let mut sink = writer.into_sink();
            sink.flush().map_err(refused)?;
            sink.get_ref().sync_all().map_err(refused)?;
        }
        Ok(())
    }
}

/// The checkpoint outputs and the reductions of `start`, each with its writer for the blocks of
/// `solver`, and each starting at its first number.
fn writers_make<P: Problem, Own: FieldOutput>(
    config: &Config,
    solver: &Solver<P>,
    start: Start<'_, Own>,
) -> (Box<[CheckpointOutput]>, Box<[ReductionOutput<Own>]>)
where
    SystemOf<P::Combination>: VariableNames,
{
    let Start { outputs, fields, firsts, different_build } = start;
    let FieldOutputs { checkpoints, reductions } = fields;
    assert_eq!(firsts.len(), outputs.timed().count(), "a first number per output with times");
    assert_eq!(checkpoints.len(), outputs.checkpoints.len(), "each checkpoint output is ready");
    assert_eq!(reductions.len(), outputs.reductions.len(), "each reduction is ready");
    let build = BuildFields::current();
    let provenance =
        Provenance { build: &build, combination: type_name::<P::Combination>(), different_build };
    let configuration = config.to_toml();
    let run = RunText { configuration: &configuration, provenance };
    let mut timed = outputs.timed().zip(firsts);
    let checkpoint_of = |(initialised, ((name, schedule), &next))| CheckpointOutput {
        timer: Timer { schedule, next },
        writer: writer_make(config, solver, run, (name, initialised)),
    };
    let checkpoints_made = checkpoints.into_iter().zip(timed.by_ref()).map(checkpoint_of).collect();
    let reduction_of = |(initialised, ((name, schedule), &next))| ReductionOutput {
        timer: Timer { schedule, next },
        writer: writer_make(config, solver, run, (name, initialised)),
    };
    (checkpoints_made, reductions.into_iter().zip(timed).map(reduction_of).collect())
}

/// What every output of fields records of the run.
#[derive(Clone, Copy, Debug)]
struct RunText<'text> {
    /// The resolved configuration, as `Config::to_toml` writes it.
    configuration: &'text str,
    /// How the run was made.
    provenance: Provenance<'text>,
}

/// The writer of the output `output`, which its kind initialised, for the blocks of `solver`.
fn writer_make<P: Problem, Field: FieldOutput>(
    config: &Config,
    solver: &Solver<P>,
    run: RunText<'_>,
    (output, initialised): (&str, Initialised<Field>),
) -> FieldWriter<Field>
where
    SystemOf<P::Combination>: VariableNames,
{
    // M0's one block covers the domain.
    let keys = [BlockKey::new(0, [0; 3])];
    assert_eq!(u32::try_from(keys.len()), Ok(BLOCKS), "one key per block");
    assert!(!output.is_empty(), "an output has a name, which is its directory's");
    let contents = Contents {
        output,
        initialised,
        problem: ProblemSection {
            name: P::NAME.into(),
            system: <SystemOf<P::Combination> as Named>::NAME.into(),
            parameters: config.problem_parameters(),
        },
        mesh: output::unit_mesh(cells_of(solver)),
        provenance: run.provenance,
    };
    let directory = Path::new(solver.run_directory()).join(output);
    FieldWriter::new(&directory, contents, &keys, run.configuration)
}

/// The error for the file of a `scalars` output at `path`, which `error` refused.
fn scalars_error(path: &str, error: &io::Error) -> CommandError {
    assert!(path.ends_with(SCALARS_EXTENSION), "the path names a scalars file: {path}");
    let message = format!(
        "{}: {error}: check that the directory exists, is writable and has space",
        echo(path)
    );
    CommandError::new(CommandReason::Write, message)
}

/// Creates the file of a `scalars` output at `path` on `disk` for a run from the initial
/// conditions, replacing any file there.
fn scalars_create<Store: Disk>(disk: &mut Store, path: &str) -> Result<Store::File, CommandError> {
    assert!(path.ends_with(SCALARS_EXTENSION), "the path names a scalars file: {path}");
    disk.create(Path::new(path)).map_err(|error| {
        let message = format!("{}: {error}: check that the directory is writable", echo(path));
        CommandError::new(CommandReason::Write, message)
    })
}

/// Opens the files of the `scalars` outputs `tables` at `paths` on `disk` for a restart from a
/// checkpoint after `steps` steps: each keeps the lines that [`scalars_kept`] counts, the rest is
/// cut, and the restart writes after them. Every file is checked and opened before one is cut, so
/// that a restart refused for a file that it cannot read or open, or whose lines are not
/// diagnostics, cuts none. A file that is missing is created, also when a later one is refused
/// at its opening.
fn scalars_reopen<Store: Disk>(
    disk: &mut Store,
    tables: &[ScalarsTable],
    paths: &[Box<str>],
    steps: StepCount,
) -> Result<Vec<Store::File>, CommandError> {
    assert_eq!(tables.len(), paths.len(), "a path per `scalars` output");
    let mut lengths = Vec::with_capacity(paths.len());
    for (table, path) in tables.iter().zip(paths) {
        lengths.push(scalars_kept(path, steps, table.step_interval)?);
    }
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let opened = disk.open(Path::new(&**path));
        files.push(opened.map_err(|error| reopening_refused(path, &error))?);
    }
    for ((file, length), path) in files.iter_mut().zip(lengths).zip(paths) {
        let refused = |error: io::Error| reopening_refused(path, &error);
        file.set_len(length).map_err(refused)?;
        let end = file.seek(SeekFrom::End(0)).map_err(refused)?;
        assert_eq!(end, length, "the restart writes after the lines it keeps");
    }
    Ok(files)
}

/// The bytes that a restart from a checkpoint after `steps` steps keeps of the file of a `scalars`
/// output at `path`, with a line every `interval` steps: the lines of the steps before the
/// checkpoint's, and that step's own line only when the step falls on `interval`
/// (`crate::restart::diagnostics_kept`). A file that is not there has none.
fn scalars_kept(path: &str, steps: StepCount, interval: u32) -> Result<u64, CommandError> {
    assert!(interval > 0, "a step interval is positive");
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(reopening_refused(path, &error)),
    };
    let kept = restart::diagnostics_kept(&text, steps, interval).map_err(|problem| {
        let message = format!(
            "{}: {}; move the file away, or restart with --set run.directory=<another directory>",
            echo(path),
            echo(&problem)
        );
        CommandError::new(CommandReason::Read, message)
    })?;
    assert!(text.starts_with(kept), "the lines kept are the start of the file");
    Ok(u64::try_from(kept.len()).expect("a file's length fits in u64"))
}

/// The error for the file of a `scalars` output at `path` that a restart could not read, open or
/// cut, as `error` says.
fn reopening_refused(path: &str, error: &io::Error) -> CommandError {
    assert!(path.ends_with(SCALARS_EXTENSION), "the path names a scalars file: {path}");
    let message =
        format!("{}: {error}: check that the directory is readable and writable", echo(path));
    CommandError::new(CommandReason::Write, message)
}

/// The number of the first output time that a restart writes of each checkpoint output and
/// reduction of `outputs`, in the order of [`Outputs::timed`], for `solver` restored to the
/// checkpoint of `resume`: `Schedule::output_after` of the checkpoint's time and the run's end
/// time, whose doc states the rule in floats. For the checkpoint's own output it is the
/// checkpoint's number or the one after it, as asserted.
///
/// It refuses the restart as one that would replace its checkpoint exactly when the path of one of
/// those output times resolves to the checkpoint's: a run stopped at 0.25 with an interval of 0.1
/// writes its checkpoint as number 3, and its restart with `--set time.end=1.0` into the same
/// directory would write number 3 at `3 × 0.1`. So would a restart from that output's number 3 of
/// a run stopped at 0.3 beside another checkpoint output every 0.3; one from the other output's
/// number 1 goes on in that directory.
///
/// # Errors
///
/// [`CommandReason::Configuration`] when a first output would replace the checkpoint, as a
/// restart from a run stopped between that output's times into that run's own directory would.
/// [`CommandReason::Read`] when the checkpoint's path cannot be resolved, and
/// [`CommandReason::Write`] when a first output's path cannot be resolved for another reason than
/// its absence.
fn restart_firsts<P: Problem>(
    outputs: &Outputs,
    solver: &Solver<P>,
    resume: Resume<'_>,
) -> Result<Box<[u32]>, CommandError> {
    let Resume { checkpoint, number, ended } = resume;
    let (time, end) = (solver.time(), solver.end_time());
    let index = &checkpoint.output.index;
    let restored = index.moment.time.to_bits();
    assert_eq!(time.to_bits(), restored, "the solver is restored to the checkpoint's time");
    let mut firsts = Vec::with_capacity(outputs.timed().count());
    for (name, schedule) in outputs.timed() {
        let first = schedule.output_after(Times { reached: time, end, ended });
        if name == &*index.description.output.name {
            assert!(first >= number, "the restart's first output is not before the checkpoint's");
            assert!(first - number <= 1, "it is at most the checkpoint's next");
        }
        let directory = DirectoryName { number: first, suffix: "" };
        let path = format!("{}/{name}/{directory}", solver.run_directory());
        if same_output(&checkpoint.path, &path)? {
            let next = schedule.output_time(first, end);
            return Err(configuration_error(format!(
                "the restart's first output {}, at the next output time {next:e} after the \
                 checkpoint's {time:e}, would replace the checkpoint; restart from a copy of it, \
                 which keeps the checkpoint's bits while the restart replaces that output, or \
                 with --set run.directory=<another directory>",
                echo(&path)
            )));
        }
        firsts.push(first);
    }
    Ok(firsts.into_boxed_slice())
}

/// Whether `output`, an output time that a restart writes, is the directory `checkpoint`: an
/// output that is not written yet is none.
fn same_output(checkpoint: &Path, output: &str) -> Result<bool, CommandError> {
    assert!(!checkpoint.as_os_str().is_empty(), "the arguments name the checkpoint");
    assert!(output.ends_with(EXTENSION), "an output time's name has its extension: {output}");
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
                "{}: {error}: check that the run's directory is a directory that you may search",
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
    configuration_error(error.message.into_string())
}

/// The error for a configuration that the command line refuses with `message`, which does not
/// name the file yet.
fn configuration_error(message: String) -> CommandError {
    CommandError::new(CommandReason::Configuration, message)
}

/// The interior cells of the block of `solver` along x, y and z.
fn cells_of<P: Problem>(solver: &Solver<P>) -> [u32; 3] {
    let mut blocks = solver.blocks();
    let (_, block) = blocks.next().expect("a solver holds a block");
    // Several blocks need a key each, and ADR-0039's exact accumulator for their totals.
    assert!(blocks.next().is_none(), "M0 runs one block");
    let extents = block.layout().shape().extents();
    let cells = [extents.row, extents.along_y, extents.along_z].map(|axis| axis.interior.value());
    assert!(cells.iter().all(|&count| count > 0), "a block has cells along each axis");
    cells
}

/// The `count` blocks of `mesh` with `variables` as a refusal names them.
fn blocks_text(mesh: &Mesh, variables: &[Variable], count: u32) -> String {
    assert!(count > 0, "an output holds a block");
    let cells_text = |cells: [u32; 3]| {
        let [along_x, along_y, along_z] = cells;
        format!("{along_x}×{along_y}×{along_z}")
    };
    let names: Vec<String> =
        variables.iter().map(|variable| format!("`{}`", variable.name)).collect();
    let text = format!(
        "{count} block{} of {} cells in a mesh of {} with the variables {}",
        if count == 1 { "" } else { "s" },
        cells_text(mesh.block_cells),
        cells_text(mesh.cells),
        names.join(", ")
    );
    assert!(!text.contains('\n'), "the blocks' text is one line");
    text
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use base::index::CellCount;
    use base::rows::AxisExtent;
    use ndf::names::NUMBER_MAX;

    use super::{
        BEFORE_SCHEME_KEYS, CheckpointTable, Command, CommandReason, KEY_OUTPUTS, Part,
        SCHEME_KEYS, Schedule, Times, Uncompiled, arguments_after_program, arguments_parse,
        blocks_text, checkpoint_number, ended_between, interior_span, key_changed, outputs_read,
        passes_max, recorded_refused, same_output, schedule_checked, schema_holds_cli_keys,
        schema_holds_scheme_keys, schema_lacks_scheme_keys, scheme_chosen,
    };
    use crate::config::{Config, Input, Key, Kind};
    use crate::output;
    use crate::problem::Scheme;
    use crate::time_loop::{
        KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z, KEY_COURANT, KEY_END,
        KEY_RUN_DIRECTORY,
    };

    // Goal: the outputs are at whole multiples of the interval and at the end time, and a
    // multiple that rounds to the float just below the end time is the end time's output, so
    // that no step of an ulp joins two outputs. With end 0.11 and interval 0.011, 10 × 0.011
    // is 0.10999999999999999, the float below 0.11.
    #[test]
    fn output_times_are_multiples_of_the_interval_and_the_end() {
        let (end, interval) = (0.11_f64, 0.011_f64);
        let tenth = 10.0 * interval;
        assert_eq!(tenth.next_up().to_bits(), end.to_bits(), "the example rounds to just below");
        let schedule = Schedule { time_interval: interval };
        let times = [0, 1, 9, 10].map(|number| schedule.output_time(number, end).to_bits());
        let expected = [0.0, interval, 9.0 * interval, end].map(f64::to_bits);
        assert_eq!(times, expected, "the tenth output is the end time's");
        let quarters = Schedule { time_interval: 0.25 };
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
            ["restart", "--allow-different-build", "out/restart/000002.ndf", "--set", "time.end=1"];
        let parsed = arguments_parse(&arguments).expect("the arguments are well formed");
        assert_eq!(parsed.command, Command::Restart, "the command");
        assert_eq!(parsed.file, "out/restart/000002.ndf", "the checkpoint");
        assert_eq!(&*parsed.overrides, ["time.end=1"], "the overrides");
        assert!(parsed.allow_different_build, "the option is read");
        let plain = arguments_parse(&["restart", "c.ndf"]).expect("a restart is well formed");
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
            (&["restart", "a.ndf", "b.ndf"], "a second checkpoint `b.ndf`"),
            (
                &["run", "a.toml", "--allow-different-build"],
                "unknown option `--allow-different-build` for run",
            ),
            (
                &["restart", "a.ndf", "--allow-different-build", "--allow-different-build"],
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

    // Goal: `output_after` gives the first output more than one float later than the end that a
    // run reached, or the end time's, with the output times as `output_time` folds them. With an
    // interval of 0.1 and an end time of 0.55: output 1 after time 0, output 3 after 0.2 and
    // 0.25, output 4 after 0.3, one float before `3 × 0.1`, and after one float past it, and
    // output 6, the end time's, after 0.5 and just below the end time. With the end time one
    // float after the time reached, the end time's output: output 3 after 0.3, and output 4
    // after one float past `3 × 0.1`.
    #[test]
    fn a_restart_writes_first_the_output_after_the_checkpoint() {
        let schedule = Schedule { time_interval: 0.1 };
        let end = 0.55;
        let after = |reached: f64| schedule.output_after(Times { reached, end, ended: true });
        assert_eq!(after(0.0), 1, "after the initial output");
        assert_eq!(after(0.2), 3, "after the output at 0.2");
        assert_eq!(after(0.25), 3, "between outputs, the next");
        let third = schedule.output_time(3, end);
        assert_eq!(third.to_bits(), 0.3_f64.next_up().to_bits(), "output 3 is one float later");
        assert_eq!(after(0.3), 4, "one float before output 3, the output after it");
        assert_eq!(after(0.5), 6, "after the last multiple, the end");
        assert_eq!(schedule.output_time(6, end).to_bits(), end.to_bits(), "output 6 is the end");
        assert_eq!(after(end.next_down()), 6, "just below the end time, the end time's output");
        assert_eq!(after(third.next_up()), 4, "one float after output 3, the output after it");
        let tight = Times { reached: 0.3, end: third, ended: true };
        assert_eq!(schedule.output_after(tight), 3, "an end one float later: its output");
        let past = third.next_up();
        let tight_past = Times { reached: past, end: past.next_up(), ended: true };
        assert_eq!(schedule.output_after(tight_past), 4, "output 3 is before the time reached");
    }

    // Goal: from the middle of a run, a restart stops at an output one float after the
    // checkpoint, as the run that went on did: it is another schedule's. Method: a checkpoint at
    // 0.3, of an output every 0.3, beside an output every 0.1, whose output 3 is at 0.3's next
    // float.
    #[test]
    fn a_restart_in_the_middle_of_a_run_skips_no_output() {
        let schedule = Schedule { time_interval: 0.1 };
        let times = Times { reached: 0.3, end: 1.0, ended: false };
        assert_eq!(schedule.output_after(times), 3, "the run stopped at `3 × 0.1` next");
        let own = Schedule { time_interval: 0.3 };
        assert_eq!(own.output_after(times), 2, "the checkpoint's own output goes on after it");
    }

    /// The keys of the solver and of the command line.
    const SCHEMA: [Key; 9] = [
        KEY_CELLS_X,
        KEY_CELLS_Y,
        KEY_CELLS_Z,
        KEY_BOUNDARY,
        KEY_COURANT,
        KEY_END,
        KEY_BUDGET,
        KEY_RUN_DIRECTORY,
        KEY_OUTPUTS,
    ];

    // Goal: a checkpoint's number is that of the output time of its own output at its time, the
    // end time's included, and a time past the recorded end time or between its output's times,
    // or an output that the configuration does not list, is a damaged checkpoint, a `Read` error
    // that names it and says why.
    #[test]
    fn a_checkpoint_is_numbered_by_its_time_among_its_runs_outputs() {
        let text = config_text("0.25", "0.1", "3")
            + "\n[output.coarse]\nkind = \"checkpoint\"\ntime_interval = 0.2\n";
        let input = Input { file: "c.ndf", text: &text, overrides: &[] };
        let recorded = Config::parse(input, &SCHEMA).expect("the configuration is valid");
        let number = |name: &str, time: f64| checkpoint_number(&recorded, name, time, "c.ndf");
        assert_eq!(number("restart", 0.0), Ok(0), "the initial output");
        assert_eq!(number("restart", 0.2), Ok(2), "an output in the middle");
        assert_eq!(number("restart", 0.25), Ok(3), "the end time's takes the next number");
        assert_eq!(number("coarse", 0.2), Ok(1), "another output has a counter of its own");
        let cases = [
            ("restart", 0.5, "the checkpoint's time 5e-1 is past its time.end = 2.5e-1"),
            (
                "restart",
                0.15,
                "the checkpoint's time 1.5e-1 is not the time of an output of its run, whose \
                 next output is at 2e-1",
            ),
            ("log", 0.2, "its configuration has no checkpoint output `log`"),
        ];
        for (name, time, problem) in cases {
            let error = number(name, time).expect_err("the time is not one of the output");
            assert_eq!(error.reason, CommandReason::Read, "{time}: a damaged checkpoint");
            let expected = format!("c.ndf: {problem}; the checkpoint is damaged, write it again");
            assert_eq!(&*error.message, expected, "{time}: the message");
        }
    }

    /// The text of a configuration of [`SCHEMA`] whose end time, checkpoint interval and
    /// `scalars` interval are the TOML values `end`, `time` and `steps`.
    fn config_text(end: &str, time: &str, steps: &str) -> String {
        assert!(!end.is_empty(), "the end time is written");
        assert!(!time.is_empty(), "the checkpoint interval is written");
        format!(
            "[mesh]\ncells_x = 32\ncells_y = 1\ncells_z = 1\nboundary = \"periodic\"\n\n\
             [time]\ncourant = 0.45\nend = {end}\n\n[memory]\nbudget_bytes = 1048576\n\n\
             [run]\ndirectory = \"out\"\n\n[output.restart]\nkind = \"checkpoint\"\n\
             time_interval = {time}\n\n[output.log]\nkind = \"scalars\"\nstep_interval = {steps}\n"
        )
    }

    /// The configuration of [`config_text`], parsed.
    fn config_with(end: &str, time: &str, steps: &str) -> Config {
        let text = config_text(end, time, steps);
        let input = Input { file: "c.ndf", text: &text, overrides: &[] };
        Config::parse(input, &SCHEMA).expect("the configuration parses")
    }

    // Goal: a schema holds the command line's key only when it lists it with its kind.
    #[test]
    fn a_schema_holds_the_cli_keys_only_with_their_kinds() {
        assert!(schema_holds_cli_keys(&SCHEMA), "the test schema lists the outputs");
        let without: Vec<Key> = SCHEMA.into_iter().filter(|key| *key != KEY_OUTPUTS).collect();
        assert!(!schema_holds_cli_keys(&without), "the outputs are missing");
        let retyped = SCHEMA
            .map(|key| if key == KEY_OUTPUTS { Key { kind: Kind::Integer, ..key } } else { key });
        assert!(!schema_holds_cli_keys(&retyped), "the outputs are an integer");
    }

    // Goal: a recorded end time that is not positive, or a recorded output interval that is
    // refused, is a damaged checkpoint, a `Read` error that names it and says why.
    #[test]
    fn a_checkpoint_with_a_refused_schedule_is_damaged() {
        let cases = [
            (config_with("0.0", "0.1", "1"), "its time.end = 0e0 is not positive"),
            (
                config_with("0.25", "0.0", "1"),
                "output.restart.time_interval = 0 is not positive; set the simulation time \
                 between outputs, above 0",
            ),
        ];
        for (recorded, problem) in cases {
            let refused = checkpoint_number(&recorded, "restart", 0.0, "c.ndf");
            let error = refused.expect_err("it is damaged");
            assert_eq!(error.reason, CommandReason::Read, "{problem}: a damaged checkpoint");
            let expected = format!("c.ndf: {problem}; the checkpoint is damaged, write it again");
            assert_eq!(&*error.message, expected, "the message");
        }
    }

    // Goal: a checkpoint interval may fit as often in the end time as gives the end time's output
    // the number 999999, and a step interval is from 1 to `u32::MAX`; a refusal names the key and
    // the fix.
    #[test]
    fn intervals_are_read_up_to_their_bounds() {
        let most = f64::from(NUMBER_MAX);
        let read = |time: &str, steps: &str, end: f64| {
            outputs_read(&config_with("1.0", time, steps), end).map(|outputs| {
                let CheckpointTable { name, schedule } =
                    outputs.checkpoints.first().expect("one checkpoint output");
                assert_eq!(&**name, "restart", "the output's name");
                let scalars = outputs.scalars.first().expect("one scalars output");
                assert_eq!(&*scalars.name, "log", "the output's name");
                (schedule.time_interval.to_bits(), scalars.step_interval)
            })
        };
        let two = 2.0_f64.to_bits();
        assert_eq!(read("2.0", "1", 2.0 * most), Ok((two, 1)), "the last number is 999999");
        assert_eq!(read("2.0", "4294967295", 1.0), Ok((two, u32::MAX)), "the widest interval");
        let over = 2.0 * (most + 1.0);
        let too_many = "output.restart.time_interval = 2 fits about 1e6 times in time.end = \
                        2000000, so the outputs would be numbered past 999999, the largest number \
                        of six digits; raise output.restart.time_interval";
        assert_eq!(read("2.0", "1", over), Err(too_many.to_owned()), "one interval too many");
        for steps in ["0", "-1", "4294967296"] {
            let refusal = format!(
                "output.log.step_interval = {steps} is outside 1 to 4294967295; set the steps \
                 between lines of the output"
            );
            assert_eq!(read("2.0", steps, 1.0), Err(refusal), "{steps}");
        }
    }

    /// The keys of [`SCHEMA`], and one key outside [`super::RESTART_KEYS`] of each kind that
    /// no other key has.
    const EXTENDED: [Key; 12] = [
        KEY_CELLS_X,
        KEY_CELLS_Y,
        KEY_CELLS_Z,
        KEY_BOUNDARY,
        KEY_COURANT,
        KEY_END,
        KEY_BUDGET,
        KEY_RUN_DIRECTORY,
        KEY_OUTPUTS,
        Key { name: "extra.name", kind: Kind::Text, meaning: "a name", defines_problem: true },
        Key { name: "extra.count", kind: Kind::Integer, meaning: "a count", defines_problem: true },
        Key { name: "extra.on", kind: Kind::Boolean, meaning: "a switch", defines_problem: true },
    ];

    // Goal: a restart's `--set` of a key outside `RESTART_KEYS`, of any kind, of a checkpoint
    // output's interval or of a new output is the key that changed, and a configuration that
    // changes none, or only those keys and a `scalars` output's interval, has none.
    #[test]
    fn a_changed_key_of_each_kind_is_found() {
        let text =
            config_text("0.25", "0.1", "3") + "\n[extra]\nname = \"a\"\ncount = 2\non = true\n";
        let changed = |overrides: &[&str]| {
            let parse = |sets: &[&str]| {
                let input = Input { file: "c.ndf", text: &text, overrides: sets };
                Config::parse(input, &EXTENDED).expect("the configuration parses")
            };
            key_changed(&EXTENDED, &parse(&[]), &parse(overrides))
        };
        assert_eq!(changed(&[]), None, "nothing changed");
        let restart_keys =
            ["time.end=0.5", "run.directory=\"other\"", "output.log.step_interval=4"];
        assert_eq!(changed(&restart_keys), None, "allowed");
        let cases = [
            ("extra.name=\"b\"", "extra.name"),
            ("extra.count=3", "extra.count"),
            ("extra.on=false", "extra.on"),
            ("time.courant=0.5", "time.courant"),
            ("mesh.cells_x=16", "mesh.cells_x"),
            ("output.restart.time_interval=0.2", "output.restart.time_interval"),
        ];
        for (set, key) in cases {
            assert_eq!(changed(&[set]).as_deref(), Some(key), "{set}");
        }
        let added = ["output.more.kind=\"scalars\"", "output.more.step_interval=1"];
        assert_eq!(changed(&added).as_deref(), Some("output.more"), "a new output");
    }

    // Goal: a restart may change the keys that a reduction's kind declares, and not its kind or
    // its interval, which decides the steps; and a reduction's output times count, as a
    // checkpoint's do, when an end time is one that a longer run stops at. Method: a cast every
    // 0.05 beside the checkpoint every 0.1, with an end at 0.25, which only the cast's times reach.
    #[test]
    fn a_reduction_has_output_times_and_keys_of_its_own() {
        let cast = "\n[output.small]\nkind = \"cast\"\ntime_interval = 0.05\nvariables = \"u\"\n\
                    precision = \"f32\"\n";
        let without = config_text("0.25", "0.1", "3");
        let parse = |text: &str, overrides: &[&str]| {
            let input = Input { file: "c.ndf", text, overrides };
            Config::parse(input, &SCHEMA).expect("the configuration parses")
        };
        let text = without.clone() + cast;
        let changed = |set: &str| key_changed(&SCHEMA, &parse(&text, &[]), &parse(&text, &[set]));
        assert_eq!(changed("output.small.precision=\"f64\""), None, "the kind's own key");
        let interval = changed("output.small.time_interval=0.1");
        assert_eq!(interval.as_deref(), Some("output.small.time_interval"), "the interval");
        let other = text.replacen("kind = \"cast\"\n", "kind = \"checkpoint\"\n", 1);
        let bare = other.replacen("variables = \"u\"\nprecision = \"f32\"\n", "", 1);
        let retyped = key_changed(&SCHEMA, &parse(&text, &[]), &parse(&bare, &[]));
        assert_eq!(retyped.as_deref(), Some("output.small.kind"), "another kind");

        assert!(ended_between(&parse(&without, &[]), 0.25), "0.25 is no multiple of 0.1");
        assert!(!ended_between(&parse(&text, &[]), 0.25), "0.25 is the cast's output 5");
        let numbered = checkpoint_number(&parse(&text, &[]), "small", 0.25, "c.ndf");
        let error = numbered.expect_err("a cast is no checkpoint");
        assert!(error.message.contains("no checkpoint output `small`"), "{}", error.message);
    }

    // Goal: the bound of a run's loop grows by the 999999 numbers below `NUMBER_MAX` with each
    // output. Only a run with two or more outputs and more than about a million stops would tell
    // this bound from the sum of the two numbers, which is too slow for a test.
    #[test]
    fn the_pass_bound_is_a_multiple_of_the_outputs() {
        let bounds = [0, 1, 2, 3].map(passes_max);
        assert_eq!(bounds, [0, 999_999, 1_999_998, 2_999_997], "999999 passes for each output");
    }

    // Goal: the search finds the first output in the largest schedule that init accepts, whose
    // end time's number is 999999, and an output whose multiple rounds to just below the end
    // time counts as the end time's.
    #[test]
    fn the_first_output_is_found_in_the_largest_schedule() {
        let units = Schedule { time_interval: 1.0 };
        let last = f64::from(NUMBER_MAX);
        let at_least = |time: f64| units.output_first_where(last, |output| output >= time);
        assert_eq!(at_least(700_000.0), 700_000, "a time in the middle");
        assert_eq!(at_least(last), NUMBER_MAX, "the end time, at the largest number");
        assert_eq!(at_least(0.0), 0, "the initial output");
        let (end, interval) = (0.11_f64, 0.011_f64);
        let elevenths = Schedule { time_interval: interval };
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

    // Goal: a refusal names the blocks by their count and their cells, the mesh's cells and the
    // variables.
    #[test]
    fn blocks_are_named_by_their_cells_and_variables() {
        let mut mesh = output::unit_mesh([8, 3, 1]);
        let one = blocks_text(&mesh, &output::variables(&["u"]), 1);
        assert_eq!(one, "1 block of 8×3×1 cells in a mesh of 8×3×1 with the variables `u`");
        mesh.cells = [16, 3, 1];
        let two = blocks_text(&mesh, &output::variables(&["u", "v"]), 2);
        assert_eq!(two, "2 blocks of 8×3×1 cells in a mesh of 16×3×1 with the variables `u`, `v`");
    }

    // Goal: a checkpoint whose path cannot be resolved is refused as a read error that shows
    // the path, its line break escaped, and says how to fix it.
    #[test]
    fn a_checkpoint_that_cannot_be_resolved_is_refused() {
        let missing = Path::new("/nami-missing\ndirectory/000001.ndf");
        let refused = same_output(missing, "/nami-missing/000002.ndf");
        let error = refused.expect_err("a missing checkpoint is refused");
        assert_eq!(error.reason, CommandReason::Read, "{}", error.message);
        let shown = "/nami-missing\\ndirectory/000001.ndf: ";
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
        assert!(schema_lacks_scheme_keys(&[KEY_OUTPUTS]), "the command line's key alone");
        assert!(!schema_lacks_scheme_keys(&SCHEME_KEYS), "the keys themselves");
        for listed in SCHEME_KEYS {
            let beside = [KEY_END, listed, KEY_OUTPUTS];
            assert!(!schema_lacks_scheme_keys(&beside), "{} is listed", listed.name);
            let retyped = Key { kind: Kind::Integer, ..listed };
            assert!(!schema_lacks_scheme_keys(&[retyped]), "{} retyped", listed.name);
        }
    }

    // Goal: a schema holds the command line's key only under its name: another key of its kind
    // is not it.
    #[test]
    fn a_schema_holds_the_cli_keys_only_with_their_names() {
        let renamed = SCHEMA
            .map(|key| if key == KEY_OUTPUTS { Key { name: "output.other", ..key } } else { key });
        assert!(!schema_holds_cli_keys(&renamed), "the outputs have another name");
    }

    // Goal: a recorded configuration that a restart refuses is said to be from before the
    // `scheme` keys only when nothing but those keys is missing: when another key is missing
    // too, or a `scheme` key has a value of the wrong type, the parser's own error stands.
    #[test]
    fn a_recorded_configuration_is_from_before_the_keys_only_without_them_alone() {
        const RECORDED: &[Key] = &[KEY_END, SCHEME_KEYS[0], SCHEME_KEYS[1], SCHEME_KEYS[2]];
        let compiled = [scheme(["donor cell", "LLF", "forward Euler"])];
        let refusal = |text: &str| {
            let input = Input { file: "c.ndf", text, overrides: &[] };
            let error = Config::parse(input, RECORDED).expect_err("the text is refused");
            let parsed = error.message.clone();
            let refused = recorded_refused(input, RECORDED, &compiled, error);
            assert_eq!(refused.reason, CommandReason::Configuration, "{text}");
            (parsed, refused.message)
        };
        let (_, before) = refusal("[time]\nend = 1.0\n");
        assert_eq!(*before, *format!("c.ndf: {BEFORE_SCHEME_KEYS}"), "only the keys are missing");
        let others = [
            ("[time]\n", "c.ndf:1: `time.end` "),
            (
                "[time]\nend = 1.0\n[scheme]\nreconstruction = 5\nriemann_solver = \"LLF\"\n\
                 integrator = \"forward Euler\"\n",
                "c.ndf:4: `scheme.reconstruction` is an integer, but must be a string: ",
            ),
        ];
        for (text, start) in others {
            let (parsed, message) = refusal(text);
            assert_eq!(message, parsed, "the parser's error stands");
            assert!(message.starts_with(start), "{message}");
        }
    }

    // Goal: a choice that is not compiled names a key of the scheme: another key is a
    // programmer error.
    #[test]
    #[should_panic(expected = "a key of the scheme is not compiled")]
    fn an_uncompiled_choice_of_another_key_panics() {
        let (with, allowed) = (String::new(), "\"1.0\"".to_owned());
        let other = Uncompiled { key: KEY_END.name, value: "2.0", with, allowed };
        let shown = other.to_run();
        unreachable!("another key must panic, not give {shown}");
    }

    // Goal: the time interval of a reduction is refused as a checkpoint's is, with the key, the
    // value and the fix.
    #[test]
    fn a_reduction_with_a_refused_interval_is_refused() {
        let text = config_text("1.0", "0.5", "1")
            + "\n[output.small]\nkind = \"cast\"\ntime_interval = 0.0\nvariables = \"u\"\n\
               precision = \"f32\"\n";
        let input = Input { file: "c.ndf", text: &text, overrides: &[] };
        let config = Config::parse(input, &SCHEMA).expect("the configuration parses");
        let refused = outputs_read(&config, 1.0).expect_err("the interval is not positive");
        assert_eq!(
            refused,
            "output.small.time_interval = 0 is not positive; set the simulation time between \
             outputs, above 0"
        );
    }

    // Goal: at the bound of the output numbers, a schedule whose output 999999 lies one float
    // before the end time is accepted, as that output is the end time's; and an interval that
    // fits 999999 times reaches the end time, where one that ends one float before does not.
    #[test]
    fn the_largest_schedule_ends_at_the_end_time() {
        let most = f64::from(NUMBER_MAX);
        let tenths = Schedule { time_interval: 0.1 };
        let end = (most * 0.1).next_up();
        let checked = schedule_checked("output.restart.time_interval", tenths, end);
        let interval = checked.map(|schedule| schedule.time_interval.to_bits());
        assert_eq!(interval, Ok(0.1_f64.to_bits()), "output 999999 is folded into the end's");
        assert!(!tenths.reaches(end), "999999 × 0.1 is one float before the end time");
        assert!(Schedule { time_interval: 1.0 }.reaches(most), "999999 × 1 is the end time");
    }
}
