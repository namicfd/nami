//! Claude Code hooks (ADR-0019, `.claude/settings.json`).
//!
//! Hooks are defence in depth: they give agents fast feedback, while the server-side gates stay
//! authoritative (ADR-0009). Each hook reads the event JSON on stdin. Exit code 2 sends stderr
//! back to the agent; any other failure is reported to the human as a hook error.
//!
//! - `post-edit`: formats an edited Rust file with the rustfmt of the pinned nightly, as `just fmt`
//!   does ([`crate::fmt`]), and runs on the edited file every tidy rule that needs only that file:
//!   Rust sources, manifests, ADRs and the style guide.
//! - `stop`: runs the gate, `bazel/check.sh` or else `just check dylint`, before an agent or
//!   subagent may finish, unless the working state is the unchanged base or has already passed.
//! - `session-start`: exports the session's ID as `NAMI_SESSION_ID`, which a claim records, puts
//!   `$HOME/.cargo/bin` on the session's `PATH`, and reports tools whose version is not the pinned
//!   one.
//! - `pre-bash`: refuses a Bash command that holds a heredoc ([`heredoc`]) and tells the agent to
//!   write the text with the Write tool and pass the file. It needs no checkout. A payload it
//!   cannot read is refused only if it holds `<<`, so that a broken payload never blocks every
//!   command. Like the other hooks, it lets the command run when xtask cannot build or the hook
//!   times out: failing closed would also block the commands that repair xtask.
//!   `.claude/settings.json` builds it in its own target directory, `target/pre-bash-hook`: in the
//!   shared one, every Bash command would wait for cargo's build lock while a build runs in the
//!   project checkout.
//!
//! # Which checkout, and whose rules
//!
//! A subagent may work in its own git worktree, while Claude Code starts every hook command in
//! the session's project directory, so this process runs the project's xtask. The hook takes the
//! checkout from the payload instead: the workspace root around the edited file, or around the
//! `cwd` at stop and session start, as `cargo xtask` finds it ([`crate::workspace_root_of`]).
//! Finding it needs no git.
//!
//! This process owns the hook: the payload, the checkout, the stop gate's state, its limit and
//! the exit code. The checkout's own code runs only as a check, a plain command with a deadline
//! whose process group is killed when the deadline passes:
//!
//! - At stop, the gate is the checkout's `bazel/check.sh`, which runs `just check dylint`'s checks
//!   with Bazel, or `just check dylint` where the checkout has no Bazel build (`MODULE.bazel`) at
//!   all ([`GateRun`]). A checkout with a Bazel build but no bazelisk with the pinned sha256 fails
//!   the gate, with a message that says how to install it; it never falls back to `just`
//!   (ADR-20261205-1211). Either gate runs the checkout's own code, wherever it came from. A gate
//!   that fails, cannot start or runs out of time is a failed gate, never a pass.
//! - After an edit in another worktree of this repository, the file is formatted by the rustfmt of
//!   the nightly that worktree pins and checked by its `cargo xtask tidy --file`, so that new rules
//!   on a branch apply to it. Such a worktree is one whose git toplevel is the checkout, whose git
//!   common directory is this repository's, and whose `HEAD` is a local branch: a detached `HEAD`,
//!   such as a fork's pull request checked out for review, is not. If its formatting or check
//!   cannot run, for example because the toolchain it pins is missing or its xtask is too old to
//!   know `--file`, this process formats or checks the file itself and says so. Any other checkout,
//!   and any that git cannot name, is formatted and checked by this process: an edit builds no code
//!   that is not on a local branch of this repository.
//!
//! # The stop gate
//!
//! The working state is named by a fingerprint: the git tree of everything that is tracked, or
//! untracked and not ignored. Committing does not change it, so a commit cannot hide work from
//! the gate. The gate is skipped only for a state that is known to be good: the merge base with
//! `main` or with `origin/main`, or the state of the last passing run. A failing gate blocks the
//! stop [`STOP_BLOCKS_MAX`] times in a row per session; after that it lets the agent go and
//! tells the human. The state is kept in `target/stop-gate/` of the checkout, which git ignores, so
//! each worktree has its own.
//!
//! The fingerprint is taken before the gate runs, and a pass is recorded under it. A file that
//! changes while the gate runs, for example by a background process, may not have been seen by
//! the gate, yet the recorded pass names the state from before. Any later change makes a new
//! fingerprint and runs the gate again; only a state that returns exactly to the recorded one
//! is skipped. CI checks every pushed state regardless (ADR-0009).
//!
//! With Bazel, a state that is neither skipped nor recorded still costs little when its checks
//! already passed: Bazel caches each test and build step by its inputs, so a `bazel test` that
//! the agent ran by hand, or an earlier gate on any state with the same inputs, counts without a
//! ledger of its own (ADR-20261204-1031).

use std::ffi::OsStr;
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::str::Chars;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use std::{env, fs, path, process, thread};

#[cfg(unix)]
use rustix::process::{Pid, Signal, kill_process_group as kill_group};

use crate::fmt::{EDITION, pinned_nightly, toolchain_argument};
use crate::tidy::cli::EXIT_VIOLATIONS;
use crate::{doctor, json, tidy};

pub mod heredoc;

/// Exit code that makes Claude Code show stderr to the agent.
const EXIT_FEEDBACK: u8 = 2;

/// Seconds that the worktree's own formatting and check of an edited file may take together,
/// each run's reap after a kill included (hook timeout: 120). What one run leaves, the next
/// gets. A first build of its xtask can take longer; then this process checks the file itself.
const EDIT_BUDGET_SECONDS_MAX: u32 = 80;

/// Seconds that each hook keeps, beyond the budget of its checks, for its own work: the fallback
/// check in this process after an edit, recording the outcome at stop.
#[cfg(test)]
const OWN_WORK_SECONDS_MIN: u32 = 30;

/// Seconds the stop gate may take, its reap after a kill included (hook timeout: 600). A cold
/// `just` gate took 114 seconds. A cold Bazel gate, a full build with no cache, is not measured
/// and need not fit: this budget ends the gate whatever it takes, a gate that runs out fails,
/// and the hook's timeout lies above it. Bazel keeps each action it finished in its caches, so
/// the gate that runs at the next stop starts from them.
const GATE_SECONDS_MAX: u32 = 480;

/// Seconds a killed check may take to end before the hook stops waiting for it.
const REAP_SECONDS_MAX: u32 = 5;

/// Milliseconds between two polls of a check for its end.
const POLL_INTERVAL_MILLISECONDS: u32 = 20;

/// Upper bound on characters read from one JSON string value.
const JSON_STRING_CHARACTERS_MAX: u32 = 65_536;

/// Lines of failing gate output passed back to the agent.
const FEEDBACK_LINES_MAX: usize = 60;

/// Failed stops in a row that the gate blocks per session. The next one gives up, so that a
/// check the agent cannot fix does not trap it. CI still runs every check.
pub const STOP_BLOCKS_MAX: u32 = 3;

/// The `just` recipes of the stop gate: the fast gate and the dylint lints (ADR-0006).
const GATE_RECIPES: [&str; 2] = ["check", "dylint"];

/// The checkout's Bazel stop gate: the same checks as [`GATE_RECIPES`], cached by Bazel.
const BAZEL_GATE: &str = "bazel/check.sh";

/// The file that makes a checkout a Bazel workspace.
const BAZEL_MODULE: &str = "MODULE.bazel";

/// Where `bazel/bazel.sh` looks for bazelisk after `PATH`, below the checkout. The path is
/// gitignored, so no diff shows what is there: only [`BAZELISK_SHA256`] makes it count.
const LOCAL_BAZELISK: &str = "tools-local/bazelisk";

/// The sha256 of the one bazelisk the Bazel gate runs: v1.31.0 for linux-amd64, the same pin
/// as `bazel/bazel.sh`'s. Another platform has no pin, so there a checkout with a Bazel build
/// fails the gate. A pin that drifts from the script's fails closed: the hook or the script
/// refuses.
const BAZELISK_SHA256: &str = "37c6c243a5a0d2cb6a16a74012c108c47ae9eb5c0455251881e66e7f393a4ce1";

/// Where the stop gate keeps its state, below the checkout root.
const GATE_STATE_DIRECTORY: &str = "target/stop-gate";

/// The file in the state directory that holds the fingerprint of the last passing run.
const GATE_PASSED_FILE: &str = "passed";

/// Branches that mark where the work may have started. The merge base with each one that is not
/// checked out, and that git gives a merge base with, counts if [`CHECKED_BRANCH`] contains it
/// ([`base_trees`]). Full ref names, so that a local branch named `origin/main` cannot stand in
/// for the remote one.
const BASE_BRANCHES: [&str; 2] = ["refs/heads/main", CHECKED_BRANCH];

/// `main` as GitHub holds it, as of the last fetch: the commits that reached GitHub's `main`,
/// through the merge queue or the maintainer's admin bypass. A base counts only if this branch
/// contains it ([`base_trees`]).
const CHECKED_BRANCH: &str = "refs/remotes/origin/main";

/// Upper bound on the characters of a session id that go into a file name or an env file.
pub const SESSION_ID_CHARACTERS_MAX: usize = 128;

/// The variable that holds the session's ID in every command after session start, and that a
/// claim commit records (`cargo xtask task claim`).
pub const SESSION_ID_VARIABLE: &str = "NAMI_SESSION_ID";

/// The line that puts cargo's tools on `PATH`. The shell expands it when it reads the file.
const CARGO_BIN_EXPORT: &str = r#"export PATH="$HOME/.cargo/bin:$PATH""#;

/// The variable Claude Code sets to the directory where the session started.
const PROJECT_VARIABLE: &str = "CLAUDE_PROJECT_DIR";

/// Variables that rustup sets for the process it runs. Removed for a command in a checkout, so
/// that the toolchain that checkout pins applies, not the one this process runs with.
pub const TOOLCHAIN_VARIABLES: [&str; 2] = ["RUSTUP_TOOLCHAIN", "RUSTUP_TOOLCHAIN_SOURCE"];

/// A Claude Code hook event that `cargo xtask hook` handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// `PostToolUse` for `Edit`, `Write` and `MultiEdit`.
    PostEdit,
    /// `Stop` and `SubagentStop`: gates an agent's or subagent's finish on the gate ([`GateRun`]).
    Stop,
    /// `SessionStart`: sets up the session's environment and reports wrong tool versions.
    SessionStart,
    /// `PreToolUse` for `Bash`: refuses a command that holds a heredoc.
    PreBash,
}

impl Event {
    /// The event named `name` on the command line, if it is one.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let event = match name {
            "post-edit" => Self::PostEdit,
            "stop" => Self::Stop,
            "session-start" => Self::SessionStart,
            "pre-bash" => Self::PreBash,
            _ => return None,
        };
        assert_eq!(event.name(), name, "the name round-trips");
        Some(event)
    }

    /// The name of the event on the command line.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::PostEdit => "post-edit",
            Self::Stop => "stop",
            Self::SessionStart => "session-start",
            Self::PreBash => "pre-bash",
        }
    }
}

/// Runs the hook named `event_name`, reading its JSON payload from stdin, on the checkout the
/// payload is about (see [`hook_root`]).
// #[gamma::skip(reason = "process glue (stdin, env, exit codes); everything it calls is tested")]
pub fn run(event_name: &str) -> ExitCode {
    let Some(event) = Event::parse(event_name) else {
        eprintln!(
            "hook: unknown event `{event_name}`; expected post-edit, stop, session-start or \
             pre-bash"
        );
        return ExitCode::FAILURE;
    };
    let mut payload = String::new();
    if let Err(error) = io::stdin().read_to_string(&mut payload) {
        eprintln!("hook {}: cannot read stdin: {error}", event.name());
        return ExitCode::FAILURE;
    }
    let project = env::var_os(PROJECT_VARIABLE).filter(|project| !project.is_empty());
    let hook_checkout = hook_root(event, &payload, project.as_deref().map(Path::new));
    match event {
        Event::PostEdit => {
            hook_checkout.map_or(ExitCode::SUCCESS, |root| post_edit(&root, &payload))
        }
        Event::Stop => {
            if let Some(root) = hook_checkout {
                stop(&root, &payload)
            } else {
                // Not a failure: a session may stop anywhere. But the human should know.
                eprintln!(
                    "hook stop: no nami checkout was found around the session's directory, so \
                     this stop was not gated"
                );
                ExitCode::SUCCESS
            }
        }
        Event::SessionStart => session_start(hook_checkout.as_deref(), &payload),
        Event::PreBash => pre_bash(&payload),
    }
}

/// The checkout that a hook payload is about (see [`checkout_around`]):
///
/// - after an edit, the one that holds the edited file;
/// - at stop and session start, the one around the payload's `cwd`, or, if the payload has no
///   `cwd`, around `project` (`CLAUDE_PROJECT_DIR`), or else around the current directory.
///
/// `None` if that is not in a nami checkout, if an edit names no file, or before a Bash command,
/// whose check needs no checkout.
#[must_use]
pub fn hook_root(event: Event, payload: &str, project: Option<&Path>) -> Option<PathBuf> {
    let start = match event {
        Event::PostEdit => PathBuf::from(json_string_field(payload, "file_path")?),
        Event::Stop | Event::SessionStart => json_string_field(payload, "cwd")
            .map(PathBuf::from)
            .or_else(|| project.map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from(".")),
        Event::PreBash => return None,
    };
    let root = checkout_around(&start)?;
    assert!(root.is_absolute(), "the checkout is named by an absolute path");
    Some(root)
}

/// True if `root` is another worktree of the repository that this process runs in, on a local
/// branch, so that its own checks may run: git names `root` as its own toplevel, the same common
/// directory for both, and a branch for its `HEAD`. A checkout that git cannot name, a
/// nami-looking directory inside another checkout, a detached `HEAD` (such as a fork's pull
/// request that `git worktree add --detach` checked out for review, which shares this common
/// directory) and this process's own checkout are not.
fn is_other_worktree(root: &Path) -> bool {
    let around = env::current_dir().ok().and_then(|directory| checkout_around(&directory));
    let Some(current) = around else {
        return false;
    };
    let canonical = |path: &Path| fs::canonicalize(path).ok();
    if canonical(&current).is_none() || canonical(&current) == canonical(root) {
        return false;
    }
    let toplevel = git(root, None, &["rev-parse", "--show-toplevel"]);
    if toplevel.and_then(|directory| canonical(Path::new(&directory))) != canonical(root) {
        return false;
    }
    if git(root, None, &["symbolic-ref", "--quiet", "HEAD"]).is_none() {
        return false;
    }
    let common = |checkout: &Path| {
        let arguments = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        git(checkout, None, &arguments).and_then(|directory| canonical(Path::new(&directory)))
    };
    let current_common = common(&current);
    current_common.is_some() && current_common == common(root)
}

/// What a check printed, stream by stream.
#[derive(Debug, PartialEq, Eq)]
struct Printed {
    /// Everything the check wrote to stdout.
    stdout: String,
    /// Everything the check wrote to stderr.
    stderr: String,
}

impl Printed {
    /// Both streams, stdout first.
    fn both(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

/// What became of a check that ran in a checkout.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// It exited with this code and printed this.
    Exited(i32, Printed),
    /// It could not start, was killed at its deadline, or ended by a signal.
    CouldNotRun(String),
}

/// Runs `command` in its own process group, with stdin from `input` (or nothing), stdout and
/// stderr in files next to `log`, and waits for it until its deadline in `budget`, in polls of
/// [`POLL_INTERVAL_MILLISECONDS`]. The deadline counts polls, not wall-clock time (ADR-0005).
fn run_bounded(
    command: &mut Command,
    input: Option<&Path>,
    log: &Path,
    budget: &mut Budget,
) -> Outcome {
    assert!(log.is_absolute(), "the logs of a run are named by an absolute path");
    assert!(input.is_none_or(Path::is_absolute), "the input of a run is an absolute path");
    if budget.deadline() == 0 {
        return Outcome::CouldNotRun("was not started: its time budget is spent".to_owned());
    }
    let (out_log, err_log) = (log.with_extension("out"), log.with_extension("err"));
    let stdin = match input.map(fs::File::open).transpose() {
        Ok(file) => file.map_or_else(Stdio::null, Stdio::from),
        Err(error) => return Outcome::CouldNotRun(format!("cannot read its input: {error}")),
    };
    let files = fs::File::create(&out_log).and_then(|out| Ok((out, fs::File::create(&err_log)?)));
    let (stdout, stderr) = match files {
        Ok(created) => created,
        Err(error) => {
            return Outcome::CouldNotRun(format!("cannot create {}: {error}", log.display()));
        }
    };
    let redirected = command.stdin(stdin).stdout(stdout).stderr(stderr);
    let spawned = in_own_process_group(redirected).spawn();
    let waited = spawned.map(|mut child| wait_until(&mut child, budget));
    let read = |file: &Path| match fs::read(file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => format!("(cannot read the output in {}: {error})", file.display()),
    };
    let printed = Printed { stdout: read(&out_log), stderr: read(&err_log) };
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    discard(Some(&out_log));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    discard(Some(&err_log));
    match waited {
        Err(error) => Outcome::CouldNotRun(format!("cannot start: {error}")),
        Ok(Ok(status)) => match status.code() {
            Some(code) => Outcome::Exited(code, printed),
            None => Outcome::CouldNotRun(format!("ended by {status}\n{}", printed.both())),
        },
        Ok(Err(error)) => Outcome::CouldNotRun(format!("{error}\n{}", printed.both())),
    }
}

/// Polls of [`POLL_INTERVAL_MILLISECONDS`] in `seconds`.
fn polls_in(seconds: u32) -> u32 {
    let polls = (seconds * 1000).div_euclid(POLL_INTERVAL_MILLISECONDS);
    assert!(polls > 0, "a deadline gets at least one poll");
    polls
}

/// Polls that a run, or a series of runs that share it, may still take, each run's reap after a
/// kill included. A run's deadline is what is left minus one reap, so a series of runs can never
/// take more polls than its budget.
///
/// A budget counts polls, not wall-clock time (ADR-0005). Each poll sleeps
/// [`POLL_INTERVAL_MILLISECONDS`], and the sleeps' overrun, the time `try_wait` takes, the git
/// calls around the runs and the fallback check all come out of the headroom that the hook keeps
/// below Claude Code's timeout: 40 seconds after an edit, 120 at stop.
#[derive(Debug)]
struct Budget {
    /// Polls that the runs may still take; [`Budget::spend`] takes one per poll.
    polls_left: u32,
}

impl Budget {
    /// A budget of as many polls of [`POLL_INTERVAL_MILLISECONDS`] as fit in `seconds`.
    fn of_seconds(seconds: u32) -> Self {
        Self { polls_left: polls_in(seconds) }
    }

    /// The polls a run may wait before it is killed: what is left minus one reap, or none.
    fn deadline(&self) -> u32 {
        self.polls_left.saturating_sub(polls_in(REAP_SECONDS_MAX))
    }

    /// Takes one poll from the budget.
    fn spend(&mut self) {
        assert!(self.polls_left > 0, "a run never polls beyond its budget");
        self.polls_left -= 1;
    }
}

/// Waits for `child` until its deadline in `budget`, then kills it and its process group and
/// waits at most one reap for it to end. Every poll is taken from `budget`.
fn wait_until(child: &mut Child, budget: &mut Budget) -> Result<ExitStatus, String> {
    let interval = Duration::from_millis(u64::from(POLL_INTERVAL_MILLISECONDS));
    let deadline = budget.deadline();
    assert!(deadline > 0, "a run is started only with a deadline left in its budget");
    let polls_before = budget.polls_left;
    let result = wait_within(child, budget, deadline, interval);
    assert!(budget.polls_left < polls_before, "every wait takes at least one poll");
    result
}

/// [`wait_until`] without its checks: polls `child` up to `deadline` times, then kills it.
fn wait_within(
    child: &mut Child,
    budget: &mut Budget,
    deadline: u32,
    interval: Duration,
) -> Result<ExitStatus, String> {
    for _ in 0..deadline {
        budget.spend();
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => thread::sleep(interval),
            Err(error) => {
                // A child that cannot be waited for is not left running.
                // On Unix the `Ok(())` arm is unreachable, so gamma's mutants of its text cannot
                // be killed: `try_wait` on our own child fails only once another waiter has
                // reaped it, and then the kill fails too, with ESRCH on the reaped PID.
                let killed = match kill_process_group(child) {
                    // #[gamma::skip(literal.str_to_empty, reason = "the arm is unreachable")]
                    // #[gamma::skip(literal.str_to_xyzzy, reason = "the arm is unreachable")]
                    Ok(()) => "its process group was killed".to_owned(),
                    Err(kill_error) => kill_error,
                };
                return Err(format!("cannot be waited for: {error}; {killed}"));
            }
        }
    }
    if let Ok(Some(status)) = child.try_wait() {
        return Ok(status);
    }
    let group = kill_process_group(child);
    // The reap is bounded too, so that a child the kill did not reach cannot hang the hook.
    let mut reaped = Err("it did not end after the kill".to_owned());
    for _ in 0..polls_in(
        // Through `wait_until` the budget holds one reap's polls when the reap starts, so the
        // `min` caps a larger bound. A smaller one differs only for a child that outlives the
        // kill for 4 seconds, so the `- 1` mutant is untestable, not equivalent: a test that
        // kills it needs a child that hangs through SIGKILL.
        // #[gamma::skip(expr.increment, expr.decrement, reason = "-1 untestable: its test hangs")]
        REAP_SECONDS_MAX,
    )
    .min(budget.polls_left)
    {
        budget.spend();
        match child.try_wait() {
            Ok(Some(status)) => {
                reaped = Ok(status);
                break;
            }
            Ok(None) => thread::sleep(interval),
            Err(error) => {
                reaped = Err(format!("cannot be waited for: {error}"));
                break;
            }
        }
    }
    let killed = match (reaped, group) {
        (Ok(status), Ok(())) => status.to_string(),
        (Ok(status), Err(error)) => format!("{status}; {error}"),
        (Err(error), _) => error,
    };
    let seconds = (deadline * POLL_INTERVAL_MILLISECONDS).div_euclid(1000);
    Err(format!("did not finish within {seconds} seconds and was killed ({killed})"))
}

/// Starts the child in a process group of its own, so that a kill reaches its children too.
pub(crate) fn in_own_process_group(command: &mut Command) -> &mut Command {
    #[cfg(unix)]
    let grouped = CommandExt::process_group(command, 0);
    #[cfg(not(unix))]
    let grouped = command;
    grouped
}

/// Kills `child`, and on Unix every process in its group: cargo's build or the gate's `just`.
/// The child itself is killed in any case. Returns what went wrong with the group, if anything.
pub(crate) fn kill_process_group(child: &mut Child) -> Result<(), String> {
    #[cfg(unix)]
    let group = kill_group(Pid::from_child(child), Signal::KILL)
        .map_err(|error| format!("cannot kill the process group -{}: {error}", child.id()));
    #[cfg(not(unix))]
    let group = Ok(());
    // The child is not reaped yet, so it can always be signalled, even after the group kill.
    child.kill().map_err(|error| format!("cannot kill the process {}: {error}", child.id()))?;
    group
}

/// The output logs named so far in this process, which numbers the next one.
static LOGS_NAMED: AtomicU32 = AtomicU32::new(0);

/// A file in the gate's state directory of `root` for one run's output, named for this process
/// and this call: concurrent hooks are processes of their own, and tests under libtest, which
/// cargo-gamma runs them under, are threads of one process.
fn output_log(root: &Path, purpose: &str) -> PathBuf {
    assert!(!purpose.is_empty(), "a log's name says what it is for");
    let state = gate_state(root);
    if let Err(error) = fs::create_dir_all(&state) {
        eprintln!("hook: cannot create {}: {error}", state.display());
    }
    let count = LOGS_NAMED.fetch_add(1, Ordering::Relaxed);
    assert!(count < u32::MAX, "a process names fewer than 2^32 logs");
    state.join(format!("{purpose}-{}-{count}.log", process::id()))
}

/// Handles `PostToolUse` for an edit in the checkout at `root`.
///
/// In another worktree, its own code formats and checks the file first, within one budget.
// #[gamma::skip(reason = "process glue (stdin, env, exit codes); everything it calls is tested")]
fn post_edit(root: &Path, payload: &str) -> ExitCode {
    // One budget for all of the worktree's own work, so that the fallback in `check_edit`
    // always has time before the hook's timeout.
    let work = is_other_worktree(root).then(|| WorktreeWork {
        budget: Budget::of_seconds(EDIT_BUDGET_SECONDS_MAX),
        rustfmt: "rustfmt",
        cargo: "cargo",
    });
    check_edit(root, payload, work)
}

/// The work that a worktree's own code does after an edit in it: the programs it runs, found on
/// `PATH`, and the one budget that they share.
struct WorktreeWork<'a> {
    /// The polls that all of the worktree's runs share.
    budget: Budget,
    /// The rustfmt that formats the edited file with the worktree's pinned nightly: `rustfmt` on
    /// `PATH`, or a stand-in in tests.
    rustfmt: &'a str,
    /// The cargo that runs the worktree's `cargo xtask tidy --file`: `cargo` on `PATH`, or a
    /// stand-in in tests.
    cargo: &'a str,
}

/// Formats and checks the file that a `PostToolUse` payload names, in the checkout at `root`:
/// with `work`, by that worktree's own rustfmt and rules first, else by this process.
fn check_edit(root: &Path, payload: &str, mut work: Option<WorktreeWork<'_>>) -> ExitCode {
    let Some(named) = json_string_field(payload, "file_path").map(PathBuf::from) else {
        return ExitCode::SUCCESS;
    };
    // A deleted file, a directory or a binary file has nothing to check.
    let Ok(original) = fs::read_to_string(&named) else {
        return ExitCode::SUCCESS;
    };
    let Ok(file) = path::absolute(&named) else {
        return ExitCode::SUCCESS;
    };
    let Ok(relative) = file.strip_prefix(root) else {
        eprintln!("hook post-edit: {} is not in {}", file.display(), root.display());
        return ExitCode::FAILURE;
    };
    let is_rust = file.extension().is_some_and(|extension| extension == "rs");
    let text = if is_rust {
        match format_in_place(root, &file, &original, work.as_mut()) {
            Ok(formatted) => formatted,
            Err(exit) => return exit,
        }
    } else {
        original
    };
    if let Some(worktree) = work.as_mut() {
        match own_file_check(root, &file, worktree) {
            Ok(exit) => return exit,
            Err(reason) => eprintln!(
                "hook post-edit: the check of {} could not run ({reason}); checked with the \
                 rules of the project instead, not those of that worktree",
                root.display()
            ),
        }
    }
    let violations = match tidy::check_single_file(root, relative, &text) {
        Ok(violations) => violations,
        Err(error) => {
            eprintln!("hook post-edit: cannot check {}: {error}", file.display());
            return ExitCode::FAILURE;
        }
    };
    if violations.is_empty() {
        return ExitCode::SUCCESS;
    }
    for violation in &violations {
        eprintln!("{violation}");
    }
    ExitCode::from(EXIT_FEEDBACK)
}

/// Checks `file` with the rules of the worktree at `root`: `cargo xtask tidy --file` in it,
/// with the toolchain it pins. Returns the exit code to stop with if the check ran: it passed,
/// or it found violations, which go to the agent. Otherwise returns why it could not run.
fn own_file_check(
    root: &Path,
    file: &Path,
    work: &mut WorktreeWork<'_>,
) -> Result<ExitCode, String> {
    assert!(file.is_absolute(), "the worktree's check is given an absolute path");
    let mut cargo = Command::new(work.cargo);
    let command = cargo
        .args(["xtask", "tidy", "--file"])
        .arg(file)
        .current_dir(root)
        .env_remove(TOOLCHAIN_VARIABLES[0])
        .env_remove(TOOLCHAIN_VARIABLES[1]);
    let log = output_log(root, "edit-check");
    let violations = i32::from(EXIT_VIOLATIONS);
    match run_bounded(command, None, &log, &mut work.budget) {
        Outcome::Exited(0, _) => Ok(ExitCode::SUCCESS),
        Outcome::Exited(code, printed) if code == violations => {
            eprint!("{}", printed.both());
            Ok(ExitCode::from(EXIT_FEEDBACK))
        }
        Outcome::Exited(code, printed) => {
            let output = tail(&printed.both(), 10);
            Err(format!("`cargo xtask tidy --file` exited {code}: {output}"))
        }
        Outcome::CouldNotRun(reason) => Err(format!("`cargo xtask tidy --file` {reason}")),
    }
}

/// Formats a Rust file with the rustfmt of the nightly that `root` pins, and writes it back if
/// the text changed. With `checkout_work`, that work's rustfmt formats it within the work's
/// budget, or, if that cannot run, an unbounded run does. Returns the formatted text, or the exit
/// code to stop with: feedback if rustfmt cannot format it, failure if the file cannot be written.
fn format_in_place(
    root: &Path,
    file: &Path,
    original: &str,
    checkout_work: Option<&mut WorktreeWork<'_>>,
) -> Result<String, ExitCode> {
    let formatted = match checkout_work {
        Some(work) => match format_with_checkout_toolchain(root, original, work) {
            Err(error) => format_source(root, original).inspect(|_| {
                let first = error.lines().next().unwrap_or_default();
                eprintln!("note: the bounded rustfmt in {} did not run ({first})", root.display());
            }),
            formatted => formatted,
        },
        None => format_source(root, original),
    };
    let text = match formatted {
        Ok(source) => source,
        Err(error) => {
            eprintln!(
                "rustfmt cannot format {}; fix the syntax error or the line it cannot fit, or, if \
                 the pinned nightly is missing, run `cargo xtask doctor`:",
                file.display()
            );
            eprintln!("{error}");
            return Err(ExitCode::from(EXIT_FEEDBACK));
        }
    };
    if text != original && fs::write(file, &text).is_err() {
        eprintln!("cannot write the formatted {}", file.display());
        return Err(ExitCode::FAILURE);
    }
    Ok(text)
}

/// The stop gate for the checkout at `root`. Its state lives in that checkout, so each worktree
/// has its own last pass and its own counters, and only this process writes it.
fn stop(root: &Path, payload: &str) -> ExitCode {
    let state = gate_state(root);
    let attempts = json_string_field(payload, "session_id")
        .map(|session_id| sanitise_session_id(&session_id))
        .filter(|session_id| !session_id.is_empty())
        .map(|session_id| state.join(format!("attempts-{session_id}")));
    let tree = tree_fingerprint(root);
    let recorded = fs::read_to_string(state.join(GATE_PASSED_FILE)).ok();
    let passed = recorded.as_deref().map(str::trim);
    if gate_decision(tree.as_deref(), &base_trees(root), passed) == Gate::Skip {
        discard(attempts.as_deref());
        return ExitCode::SUCCESS;
    }
    let (gate, outcome) =
        match GateRun::choose(root, env::var_os("PATH").as_deref(), BAZELISK_SHA256) {
            Ok(gate) => {
                let outcome = run_gate(root, &gate);
                (gate, outcome)
            }
            // A Bazel build without the pinned bazelisk fails the Bazel gate, without running it.
            Err(missing) => (GateRun::Bazel, Err(missing)),
        };
    let output = match outcome {
        Ok(()) => {
            if let Some(fingerprint) = tree
                && let Err(error) = fs::write(state.join(GATE_PASSED_FILE), fingerprint)
            {
                eprintln!("hook stop: cannot record the passing state: {error}");
            }
            discard(attempts.as_deref());
            return ExitCode::SUCCESS;
        }
        Err(output) => output,
    };
    let stop_hook = if json_bool_field(payload, "stop_hook_active") == Some(true) {
        StopHook::Active
    } else {
        StopHook::Inactive
    };
    let output_tail = tail(&output, FEEDBACK_LINES_MAX);
    stop_failed(attempts.as_deref(), stop_hook, &gate, &output_tail)
}

/// How the stop gate runs in a checkout.
#[derive(Debug, PartialEq, Eq)]
enum GateRun {
    /// The checkout's [`BAZEL_GATE`], with Bazel's cache.
    Bazel,
    /// `just check dylint`, because the checkout has no Bazel build at all.
    Just,
}

/// Whether `file` is a file that can be run, as `bazel/bazel.sh` needs bazelisk to be: a
/// bazelisk without the execute bit does not count.
fn is_executable(file: &Path) -> bool {
    assert!(file.file_name().is_some(), "{} names a file", file.display());
    let metadata = fs::metadata(file);
    #[cfg(unix)]
    let runnable =
        metadata.is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0);
    #[cfg(not(unix))]
    let runnable = metadata.is_ok_and(|found| found.is_file());
    runnable
}

/// The sha256 of `file` in hex, from `sha256sum` or else `shasum -a 256`; `None` when neither
/// runs. The hash is only compared with a pin, so a missing tool fails closed.
fn sha256_of(file: &Path) -> Option<String> {
    assert!(file.file_name().is_some(), "{} names a file", file.display());
    let tools: [(&str, &[&str]); 2] = [("sha256sum", &[]), ("shasum", &["-a", "256"])];
    for (program, arguments) in tools {
        let run = Command::new(program).args(arguments).arg(file).output();
        if let Ok(output) = run
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            return text.split_whitespace().next().map(str::to_owned);
        }
    }
    None
}

impl GateRun {
    /// Chooses `just` when the checkout at `root` has no Bazel build ([`BAZEL_MODULE`]), and
    /// Bazel when it has one and the bazelisk that `bazel/bazel.sh` may run has the sha256
    /// `pinned`: the first on `path` (the `PATH` the gate inherits) or the one in
    /// [`LOCAL_BAZELISK`]. The script checks the same pin before it runs bazelisk.
    ///
    /// # Errors
    ///
    /// A Bazel build without the pinned bazelisk: what is missing and how to install it. The
    /// gate fails then; it never falls back to `just` (ADR-20261205-1211).
    fn choose(root: &Path, path: Option<&OsStr>, pinned: &str) -> Result<Self, String> {
        assert_eq!(pinned.len(), 64, "a sha256 is 64 hex digits");
        if !root.join(BAZEL_MODULE).is_file() {
            return Ok(Self::Just);
        }
        let on_path = path.and_then(|directories| {
            let mut candidates = env::split_paths(directories).map(|item| item.join("bazelisk"));
            candidates.find(|file| is_executable(file))
        });
        let local = Some(root.join(LOCAL_BAZELISK)).filter(|file| is_executable(file));
        let found: Vec<PathBuf> = on_path.into_iter().chain(local).collect();
        if found.iter().any(|file| sha256_of(file).as_deref() == Some(pinned)) {
            return Ok(Self::Bazel);
        }
        let problem = if found.is_empty() { "is" } else { "with the pinned sha256 is" };
        Err(format!(
            "The checkout has a Bazel build (`{BAZEL_MODULE}`), so the stop gate is \
             `{BAZEL_GATE}`, and no bazelisk {problem} on `PATH` or in `{LOCAL_BAZELISK}`. \
             Install the pinned bazelisk at `~/.cargo/bin/bazelisk` and make it executable: \
             v1.31.0, `bazelisk-linux-amd64` from github.com/bazelbuild/bazelisk/releases, sha256 \
             {pinned} (the pin in `bazel/bazel.sh`; no other platform is pinned yet). See \
             `bazel/README.md`, Setup."
        ))
    }

    /// The gate as its messages name it.
    fn name(&self) -> &'static str {
        match self {
            Self::Bazel => "`bazel/check.sh` (Bazel's `just check dylint`)",
            Self::Just => "`just check dylint`",
        }
    }

    /// The line that says why the gate ran `just`, if it did. A failed gate prints it, so that
    /// the agent knows that Bazel's cache was not used.
    fn fallback_note(&self) -> Option<&'static str> {
        match self {
            Self::Bazel => None,
            Self::Just => Some("(Not run with Bazel: the checkout has no `MODULE.bazel`.)"),
        }
    }
}

/// Runs the gate `gate` in `root` with the toolchain it pins, within [`GATE_SECONDS_MAX`].
/// Returns the output of a gate that did not pass: one that failed, could not start, or ran
/// out of time. Each of them is a failed gate.
fn run_gate(root: &Path, gate: &GateRun) -> Result<(), String> {
    let (program, arguments): (PathBuf, &[&str]) = match gate {
        GateRun::Bazel => (root.join(BAZEL_GATE), &[]),
        GateRun::Just => (PathBuf::from("just"), &GATE_RECIPES),
    };
    let mut gate_command = Command::new(program);
    // `bazel/check.sh` runs `$BAZEL` when it is set: an inherited one would skip the bazelisk
    // pin that `bazel/bazel.sh` checks.
    let command = gate_command
        .args(arguments)
        .current_dir(root)
        .env_remove(TOOLCHAIN_VARIABLES[0])
        .env_remove(TOOLCHAIN_VARIABLES[1])
        .env_remove("BAZEL");
    let mut budget = Budget::of_seconds(GATE_SECONDS_MAX);
    match run_bounded(command, None, &output_log(root, "gate"), &mut budget) {
        Outcome::Exited(0, _) => Ok(()),
        Outcome::Exited(_, printed) => Err(printed.both()),
        Outcome::CouldNotRun(reason) => Err(format!("{} {reason}", gate.name())),
    }
}
/// Reports a failed gate: blocks the stop, or gives up once the session has been blocked
/// [`STOP_BLOCKS_MAX`] times in a row. `attempts` is the session's counter file, if the payload
/// names a session.
fn stop_failed(
    attempts: Option<&Path>,
    stop_hook: StopHook,
    gate_run: &GateRun,
    output_tail: &str,
) -> ExitCode {
    let gate = gate_run.name();
    let note = gate_run.fallback_note();
    let mut decision = failure_decision(attempts.map(failures_stored), stop_hook);
    if let (Failure::Block { attempt }, Some(file)) = (decision, attempts)
        && let Err(error) = fs::write(file, attempt.to_string())
    {
        // A counter that cannot be stored would block for ever; Claude Code's flag still ends it.
        eprintln!("hook stop: cannot write {}: {error}", file.display());
        decision = failure_decision(None, stop_hook);
    }
    if matches!(decision, Failure::GiveUp) {
        discard(attempts);
    }
    eprintln!("{}", failure_message(decision, gate, note, output_tail));
    match decision {
        Failure::Block { .. } => ExitCode::from(EXIT_FEEDBACK),
        Failure::GiveUp => ExitCode::FAILURE,
    }
}

/// What the stop hook says when the gate `gate` fails with `decision`: the gate's last output
/// `output_tail`, after the fallback note `note` if any, and the sentence that ends every gate
/// failure (ADR-0033, point 8) last.
fn failure_message(decision: Failure, gate: &str, note: Option<&str>, output_tail: &str) -> String {
    let mut lines = Vec::new();
    match decision {
        Failure::Block { attempt } => lines.push(format!(
            "{gate} fails, so the work is not done yet. This is blocked stop {attempt} of \
             {STOP_BLOCKS_MAX}. Fix these and try again:"
        )),
        Failure::GiveUp => lines.push(format!("STOP GATE STILL FAILING: {gate} does not pass.")),
    }
    lines.extend(note.map(str::to_owned));
    if matches!(decision, Failure::GiveUp) {
        lines.push("The work is NOT done, and CI will reject it.".to_owned());
        lines.push(
            "This hook has stopped blocking only so that the agent is not trapped.".to_owned(),
        );
        lines.push("The last output of the gate:".to_owned());
    }
    lines.push(output_tail.to_owned());
    lines.push(crate::WAY_OUT.to_owned());
    let message = lines.join("\n");
    assert!(message.ends_with(crate::WAY_OUT), "the way out comes last");
    message
}

/// Handles `PreToolUse` for `Bash`: exit code 2 with the refusal on stderr if the command holds
/// a heredoc, which blocks it and shows the agent why; success otherwise.
fn pre_bash(payload: &str) -> ExitCode {
    match bash_refusal(payload) {
        Ok(()) => ExitCode::SUCCESS,
        Err(refusal) => {
            assert!(refusal.contains("Write tool"), "the refusal names the way out: {refusal}");
            eprintln!("{refusal}");
            ExitCode::from(EXIT_FEEDBACK)
        }
    }
}

/// Characters of the command, from its heredoc operator on, that a refusal quotes.
const QUOTED_CHARACTERS_MAX: usize = 40;

/// What a refusal tells the agent to do instead when the command holds a heredoc, or when the
/// hook cannot read the command and its payload holds `<<`.
const WRITE_INSTEAD: &str = "A heredoc that ends early makes bash run the rest of its text as \
     commands (AGENTS.md, Workflow). Write the text to a file with the Write tool, then pass the \
     file: `git commit -F <file>`, `gh pr create --body-file <file>`, `gh api -F \
     body=@<file>`, `cmd < <file>`. Here-strings (`<<<`) and a `<<` inside quotes or `$((..))` \
     are allowed; if this `<<` is not a heredoc, quote it.";

/// Checks the Bash command in a `PreToolUse` `payload` for a heredoc ([`heredoc::operator`]).
///
/// A command nested too deep to check is refused too. A payload that is not JSON or holds no
/// command is refused only if its raw text holds `<<` (JSON leaves `<` unescaped), and passes
/// otherwise, so that a payload the hook cannot read never blocks every command.
///
/// # Errors
///
/// Returns the message for the agent when the command is refused.
pub fn bash_refusal(payload: &str) -> Result<(), String> {
    let event = json::parse(payload).ok();
    let input = event.as_ref().and_then(|parsed| parsed.get("tool_input")?.get("command"));
    let Some(command) = input.and_then(json::Value::as_str) else {
        if payload.contains("<<") {
            return Err(format!(
                "hook pre-bash: the hook cannot read the command in its payload, which holds \
                 `<<`, so it was not run. {WRITE_INSTEAD}"
            ));
        }
        return Ok(());
    };
    match heredoc::operator(command) {
        None => Ok(()),
        Some(heredoc::Finding::Heredoc(offset)) => {
            let operator = command.get(offset..).expect("the operator is at a character boundary");
            let line = operator.lines().next().unwrap_or_default();
            let quoted: String = line.chars().take(QUOTED_CHARACTERS_MAX).collect();
            assert!(quoted.starts_with('<'), "the quote starts at the operator: {quoted:?}");
            Err(format!(
                "hook pre-bash: this command holds a heredoc (`{quoted}`), so it was not run. \
                 {WRITE_INSTEAD}"
            ))
        }
        Some(heredoc::Finding::TooDeep(_)) => Err(format!(
            "hook pre-bash: this command nests subshells, substitutions, quotes or arithmetic \
             more than {} levels deep, too deep to check for a heredoc, so it was not run. \
             Flatten the nesting, or write the commands to a script file with the Write tool \
             and run it.",
            heredoc::DEPTH_MAX
        )),
    }
}

/// Handles `SessionStart`: exports the session ID and cargo's bin directory, then runs the doctor.
///
/// `root` is the checkout the session starts in, if any; the doctor's findings only inform.
fn session_start(root: Option<&Path>, payload: &str) -> ExitCode {
    // Claude Code applies the env file to the session's later shell commands.
    let configured = env::var_os("CLAUDE_ENV_FILE").filter(|file| !file.is_empty());
    let env_file = configured.map(PathBuf::from);
    let exported = export_session_id(env_file.as_deref(), payload)
        .and_then(|note| export_cargo_bin(env_file.as_deref()).map(|()| note));
    let status = match exported {
        Ok(outcome) => {
            // Claude Code adds stdout to the agent's context: the agent learns why its claims
            // will be refused.
            if let Some(note) = outcome {
                println!("{note}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("hook session-start: cannot extend the file CLAUDE_ENV_FILE names: {error}");
            ExitCode::FAILURE
        }
    };
    if let Some(checkout) = root {
        // A finding informs; it never fails the hook.
        for finding in doctor::findings(checkout) {
            println!("{finding}");
        }
    }
    status
}

/// Appends `export NAMI_SESSION_ID=<id>` ([`SESSION_ID_VARIABLE`]) to `env_file`, the file that
/// `CLAUDE_ENV_FILE` names, with the `session_id` of the session-start `payload`, so that every
/// later command of the session sees it and a claim commit records it (`cargo xtask task
/// claim`). The line goes in unless it is the last export of the variable there already; the
/// last one wins, as after a resume or `/clear` with a new ID.
///
/// Returns a note for the agent when it exports nothing: without an env file, or without a
/// session ID that is safe in a shell line ([`is_safe_session_id`]). An unsafe ID is never
/// written, nor echoed.
fn export_session_id(env_file: Option<&Path>, payload: &str) -> io::Result<Option<String>> {
    let unexported = |why: &str| {
        Some(format!(
            "hook session-start: {why}, so {SESSION_ID_VARIABLE} is not exported, and `cargo \
             xtask task claim` refuses to claim from this session"
        ))
    };
    let Some(path) = env_file else {
        return Ok(unexported("CLAUDE_ENV_FILE is not set"));
    };
    let session_id = json_string_field(payload, "session_id").unwrap_or_default();
    if !is_safe_session_id(&session_id) {
        return Ok(unexported(&format!(
            "the payload's session_id is missing, or is not 1 to {SESSION_ID_CHARACTERS_MAX} \
             letters, digits, `_` and `-`"
        )));
    }
    let shell_special = ['\n', '\'', '"', '$', ';', ' ', '`', '\\'];
    assert!(!session_id.contains(shell_special), "the ID needs no shell quoting");
    let line = format!("export {SESSION_ID_VARIABLE}={session_id}");
    let existing = read_env_file(path)?;
    if let Some(addition) = session_addition(&existing, &line) {
        append(path, &addition)?;
    }
    Ok(None)
}

/// The text that makes `line`, an export of [`SESSION_ID_VARIABLE`], the last such export in an
/// env file that holds `existing`, or `None` if it is already: an earlier ID's line wins again
/// only by coming last (IDs A, B, A).
fn session_addition(existing: &str, line: &str) -> Option<String> {
    let prefix = format!("export {SESSION_ID_VARIABLE}=");
    assert!(line.starts_with(&prefix), "the line exports the session ID");
    let mut exports =
        existing.lines().map(str::trim).filter(|present| present.starts_with(&prefix));
    if exports.next_back() == Some(line) {
        return None;
    }
    Some(own_line(existing, line))
}

/// True if `session_id` is 1 to [`SESSION_ID_CHARACTERS_MAX`] characters of `[A-Za-z0-9_-]`:
/// safe in a file name, a shell line and a commit message without quoting.
#[must_use]
pub fn is_safe_session_id(session_id: &str) -> bool {
    let length = session_id.chars().count();
    (1..=SESSION_ID_CHARACTERS_MAX).contains(&length)
        && session_id.chars().all(is_safe_session_character)
}

/// True for the characters [`is_safe_session_id`] allows.
fn is_safe_session_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '-'
}

/// Appends [`CARGO_BIN_EXPORT`] to `env_file`, unless the session's `PATH` already lists the
/// directory, so that `just` and `cargo` are found in the session's later shell commands.
///
/// The session's `PATH` comes from `NAMI_SESSION_PATH`, which the hook command sets. This
/// process's own `PATH` cannot tell: the hook command and the rustup proxy both extend it.
fn export_cargo_bin(env_file: Option<&Path>) -> io::Result<()> {
    let (Some(path), Ok(home)) = (env_file, env::var("HOME")) else {
        return Ok(());
    };
    let session_path = env::var("NAMI_SESSION_PATH").ok();
    if path_lists_cargo_bin(session_path.as_deref(), &home) {
        return Ok(());
    }
    append_once(path, CARGO_BIN_EXPORT)
}

/// Appends `line` to `env_file` on a line of its own, unless the file has it already.
fn append_once(env_file: &Path, line: &str) -> io::Result<()> {
    assert!(!line.is_empty(), "one line is appended");
    assert!(!line.contains('\n'), "one line is appended");
    let existing = read_env_file(env_file)?;
    match env_file_addition(&existing, line) {
        Some(addition) => append(env_file, &addition),
        None => Ok(()),
    }
}

/// What `env_file` holds: nothing if it does not exist yet.
///
/// # Errors
///
/// Fails if the file exists but cannot be read as text, rather than appending to it blindly.
fn read_env_file(env_file: &Path) -> io::Result<String> {
    match fs::read_to_string(env_file) {
        Ok(existing) => Ok(existing),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

/// Appends `addition`, whole lines, to `env_file`.
fn append(env_file: &Path, addition: &str) -> io::Result<()> {
    assert!(addition.ends_with('\n'), "the file ends with a whole line");
    fs::OpenOptions::new().create(true).append(true).open(env_file)?.write_all(addition.as_bytes())
}

/// True if `session_path`, a `PATH` value, lists `<home>/.cargo/bin`. An unknown `PATH` does
/// not: a second entry is harmless, a missing one makes `just check` fail.
fn path_lists_cargo_bin(session_path: Option<&str>, home: &str) -> bool {
    let cargo_bin = Path::new(home).join(".cargo/bin");
    session_path.is_some_and(|path| env::split_paths(path).any(|entry| entry == cargo_bin))
}

/// The text that adds `line` to an env file that holds `existing`, or `None` if it is there.
fn env_file_addition(existing: &str, line: &str) -> Option<String> {
    if existing.lines().any(|present| present.trim() == line) {
        return None;
    }
    Some(own_line(existing, line))
}

/// `line` as text to append to `existing` so that it stands on a line of its own.
fn own_line(existing: &str, line: &str) -> String {
    assert!(!line.contains('\n'), "one line");
    let separator = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
    format!("{separator}{line}\n")
}

/// What the stop hook does with the gate for one working state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// The state is known to be good: let the agent stop without running anything.
    Skip,
    /// The state is new or unknown: run the gate.
    Run,
}

/// Decides whether the gate runs for the working state `fingerprint`.
///
/// `bases` are the trees of the merge bases with `main` and `origin/main` ([`base_trees`]), and
/// `passed` the fingerprint of the last passing run. The gate is skipped only if the state
/// equals one of them. A state that git cannot name runs the gate.
#[must_use]
pub fn gate_decision(fingerprint: Option<&str>, bases: &[String], passed: Option<&str>) -> Gate {
    assert!(bases.len() <= BASE_BRANCHES.len(), "at most one base per base branch");
    let Some(current) = fingerprint else {
        return Gate::Run;
    };
    let is_base = bases.iter().any(|base| base == current);
    if is_base || passed == Some(current) { Gate::Skip } else { Gate::Run }
}

/// Whether an earlier stop hook already blocked this stop, as the payload's `stop_hook_active`
/// says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopHook {
    /// No stop hook blocked yet: `stop_hook_active` is false or absent.
    Inactive,
    /// A stop hook already blocked: `stop_hook_active` is true.
    Active,
}

/// What the stop hook does when the gate fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    /// Block the stop and send the output to the agent.
    Block {
        /// Which failure in a row this is, counting from 1, or [`STOP_BLOCKS_MAX`] when no count
        /// is kept for this stop (no session id, or a counter that cannot be written), so that
        /// this block is the last.
        attempt: u32,
    },
    /// Let the agent stop, and tell the human that the work is not done.
    GiveUp,
}

/// Decides between blocking and giving up after a failed gate.
///
/// `failures_before` counts this session's earlier failed stops in a row. It is `None` if there
/// is no counter, because the payload has no session id. Then `stop_hook`, which says whether
/// an earlier stop hook already blocked, is the only memory: block once, then give up.
fn failure_decision(failures_before: Option<u32>, stop_hook: StopHook) -> Failure {
    match failures_before {
        Some(failures) if failures < STOP_BLOCKS_MAX => Failure::Block { attempt: failures + 1 },
        None if stop_hook == StopHook::Inactive => Failure::Block { attempt: STOP_BLOCKS_MAX },
        Some(_) | None => Failure::GiveUp,
    }
}

/// The number in a session's counter file. A missing or unreadable file counts as no failures.
fn failures_stored(attempts: &Path) -> u32 {
    fs::read_to_string(attempts).ok().and_then(|count| count.trim().parse().ok()).unwrap_or(0)
}

/// Makes a session id safe as part of a file name: every character outside `[A-Za-z0-9_-]`
/// becomes `_`.
fn sanitise_session_id(session_id: &str) -> String {
    let sanitise =
        |character: char| if is_safe_session_character(character) { character } else { '_' };
    session_id.chars().take(SESSION_ID_CHARACTERS_MAX).map(sanitise).collect()
}

/// The last `lines_max` lines of `text`.
fn tail(text: &str, lines_max: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let skipped = lines.len().saturating_sub(lines_max);
    lines.iter().skip(skipped).copied().collect::<Vec<&str>>().join("\n")
}

/// Removes a state file, if there is one.
fn discard(file: Option<&Path>) {
    if let Some(path) = file
        && let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("hook stop: cannot remove {}: {error}", path.display());
    }
}

/// The fingerprint of the working state of the checkout at `root`: the id of the git tree that
/// holds every file that is tracked, or untracked and not ignored. `None` if git cannot build it.
///
/// The tree is built in a scratch index below `target/stop-gate/`, so the checkout's own index
/// and its files are untouched. Each process has its own scratch index, because concurrent stop
/// hooks in one checkout must not mix their states.
#[must_use]
pub fn tree_fingerprint(root: &Path) -> Option<String> {
    let state = path::absolute(gate_state(root)).ok()?;
    fs::create_dir_all(&state).ok()?;
    let index = state.join(format!("index-{}", process::id()));
    let lock = state.join(format!("index-{}.lock", process::id()));
    // A killed process with the same id may have left its lock behind.
    discard(Some(&lock));
    let steps: [&[&str]; 2] = [&["read-tree", "HEAD"], &["add", "--all"]];
    let is_built = steps.iter().all(|step| git(root, Some(&index), step).is_some());
    let tree = if is_built { git(root, Some(&index), &["write-tree"]) } else { None };
    discard(Some(&index));
    tree.filter(|written| is_object_id(written))
}

/// The trees of the commits where the work in the checkout at `root` may have started: the
/// merge base of `HEAD` with each of `main` and `origin/main` that gives one and that
/// `origin/main` contains, in that order.
///
/// Each of them counts, not only the first: local `main` often lags `origin/main`, and a
/// worktree made from `origin/main` that changed nothing has the tree of its merge base with
/// `origin/main`, not with `main`. The merge base with `origin/main` is a commit that `main`
/// passed in CI. The one with local `main` counts only when `origin/main` contains it too, since
/// local `main` can hold a commit that CI never saw, made there before the agent switched
/// branch. Without `origin/main`, no base counts.
#[must_use]
pub fn base_trees(root: &Path) -> Vec<String> {
    let branch = git(root, None, &["symbolic-ref", "--quiet", "HEAD"]);
    let is_full = branch.as_deref().is_none_or(|name| name.starts_with("refs/"));
    assert!(is_full, "git names the checked-out branch by its full ref name");
    let trees: Vec<String> = base_candidates(branch.as_deref())
        .filter_map(|base| {
            let commit = git(root, None, &["merge-base", "HEAD", base])?;
            let checked = ["merge-base", "--is-ancestor", &commit, CHECKED_BRANCH];
            let _contained = git(root, None, &checked)?;
            let revision = format!("{commit}^{{tree}}");
            git(root, None, &["rev-parse", "--verify", "--quiet", &revision])
                .filter(|tree| is_object_id(tree))
        })
        .collect();
    assert!(trees.iter().all(|tree| is_object_id(tree)), "every base is a git object id");
    trees
}

/// The branches to take the merge base with, given the full ref name of the branch that is
/// checked out. A branch is never its own base: on `main`, every commit would count as the
/// unchanged start.
fn base_candidates(branch: Option<&str>) -> impl Iterator<Item = &'static str> {
    BASE_BRANCHES.into_iter().filter(move |base| Some(*base) != branch)
}

/// True for a full git object id: 40 hexadecimal digits, or 64 in a SHA-256 repository.
pub(crate) fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.chars().all(|character| character.is_ascii_hexdigit())
}

/// Runs git in `root` and returns its trimmed output, or `None` if it cannot run or fails.
/// With `index`, git uses that index file instead of the checkout's own.
fn git(root: &Path, index: Option<&Path>, arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(root)
        .envs(index.map(|file| ("GIT_INDEX_FILE", file)))
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_owned())
}

/// Formats one file's source through stdin, so that rustfmt does not follow `mod` declarations
/// into sibling files, which may not exist yet. Runs in `root` to pick up `rustfmt.toml`, with
/// the rustfmt of the nightly that `root` pins ([`crate::fmt::pinned_nightly`]), picked by a
/// `+<nightly>` argument, which outranks any toolchain override in this process's environment.
fn format_source(root: &Path, source: &str) -> Result<String, String> {
    let nightly = pinned_nightly(root)?;
    let mut child = Command::new("rustfmt")
        .arg(toolchain_argument(&nightly))
        .args(["--edition", EDITION, "--emit", "stdout"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run rustfmt: {error}"))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    stdin.write_all(source.as_bytes()).map_err(|error| error.to_string())?;
    drop(stdin);
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    if output.status.success() {
        String::from_utf8(output.stdout).map_err(|error| error.to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// Formats one file's source like [`format_source`], with the work's rustfmt program, as a
/// bounded check: within what is left of the work's budget, its process group killed at the
/// deadline. Returns what went wrong if it did not format the source, so that the caller can fall
/// back to [`format_source`].
fn format_with_checkout_toolchain(
    root: &Path,
    source: &str,
    work: &mut WorktreeWork<'_>,
) -> Result<String, String> {
    let nightly = pinned_nightly(root)?;
    let input = output_log(root, "format-input");
    let written = fs::write(&input, source);
    written.map_err(|error| format!("cannot write {}: {error}", input.display()))?;
    let mut rustfmt = Command::new(work.rustfmt);
    let command = rustfmt
        .arg(toolchain_argument(&nightly))
        .args(["--edition", EDITION, "--emit", "stdout"])
        .current_dir(root)
        .env_remove(TOOLCHAIN_VARIABLES[0])
        .env_remove(TOOLCHAIN_VARIABLES[1]);
    let log = output_log(root, "format");
    let outcome = run_bounded(command, Some(&input), &log, &mut work.budget);
    discard(Some(&input));
    match outcome {
        Outcome::Exited(0, printed) => Ok(printed.stdout),
        Outcome::Exited(code, printed) => Err(format!("exit {code}: {}", printed.stderr)),
        Outcome::CouldNotRun(reason) => Err(reason),
    }
}

/// The directory where the stop gate keeps its state for the checkout at `root`.
#[must_use]
pub fn gate_state(root: &Path) -> PathBuf {
    root.join(GATE_STATE_DIRECTORY)
}

/// The nami checkout or worktree that holds `start`.
///
/// That is the workspace root around it, as `cargo xtask` finds it: [`crate::workspace_root_of`]
/// is the one definition of a checkout. `start` may be relative, a file, or not exist yet. Needs
/// no git, so a checkout is found even where git cannot run, and a git repository nested in a
/// checkout belongs to the checkout around it.
#[must_use]
pub fn checkout_around(start: &Path) -> Option<PathBuf> {
    let absolute = path::absolute(start).ok()?;
    crate::workspace_root_of(&absolute)
}

/// Returns the first string value stored under `key`, decoding JSON escapes.
///
/// Claude Code's payloads are flat enough that the first occurrence is the one we want
/// (`tool_input.file_path`, `cwd`). Returns `None` for anything unexpected.
#[must_use]
pub fn json_string_field(json: &str, key: &str) -> Option<String> {
    let value = json_value_after_key(json, key)?;
    let mut characters = value.strip_prefix('"')?.chars();
    let mut decoded = String::new();
    for _ in 0..JSON_STRING_CHARACTERS_MAX {
        match characters.next()? {
            '"' => return Some(decoded),
            '\\' => decoded.push(json_escape(&mut characters)?),
            character => decoded.push(character),
        }
    }
    None
}

/// Returns the boolean stored under `key`.
#[must_use]
pub fn json_bool_field(json: &str, key: &str) -> Option<bool> {
    let value = json_value_after_key(json, key)?;
    if value.starts_with("true") {
        Some(true)
    } else if value.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

/// The rest of `json` after the first `"key":`, from the start of its value.
fn json_value_after_key<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let quoted = format!("\"{key}\"");
    let start = json.find(&quoted)? + quoted.len();
    let rest = json.get(start..)?.trim_start().strip_prefix(':')?;
    Some(rest.trim_start())
}

/// Decodes the escape after a backslash in a JSON string, consuming it from `characters`.
///
/// A `\u` escape's four hex digits must name a `char` on their own: a surrogate gives `None`.
fn json_escape(characters: &mut Chars<'_>) -> Option<char> {
    let decoded = match characters.next()? {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'b' => '\u{8}',
        'f' => '\u{c}',
        'u' => {
            let hex: String = characters.by_ref().take(4).collect();
            // `from_str_radix` also takes a leading `+`, which JSON does not.
            if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
        }
        other => other,
    };
    Some(decoded)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{Child, Command, ExitCode, Stdio};
    use std::{env, fs, io, process, slice};

    use super::{
        BAZEL_MODULE, BAZELISK_SHA256, EXIT_FEEDBACK, Failure, Gate, GateRun,
        JSON_STRING_CHARACTERS_MAX, LOCAL_BAZELISK, STOP_BLOCKS_MAX, StopHook, failure_decision,
        failure_message, format_in_place, gate_decision, json_bool_field, json_string_field,
        sha256_of,
    };
    use crate::json;
    use crate::json::Value;
    use crate::tidy::scratch::Scratch;

    /// `ExitCode` has no equality, so compare what it prints.
    ///
    /// # Symmetric
    ///
    /// It compares the two codes for equality, which does not depend on their order.
    fn exits_with(code: ExitCode, expected: ExitCode) -> bool {
        format!("{code:?}") == format!("{expected:?}")
    }

    const UNFORMATTED: &str = "fn a( )->u32{1}\n";
    const FORMATTED: &str = "fn a() -> u32 {\n    1\n}\n";

    /// The worktree's own work after an edit, as the hook does it.
    fn edit_work() -> super::WorktreeWork<'static> {
        let budget = super::Budget::of_seconds(super::EDIT_BUDGET_SECONDS_MAX);
        super::WorktreeWork { budget, rustfmt: "rustfmt", cargo: "cargo" }
    }

    // Goal: an unformatted Rust file is rewritten in its formatted form, and the formatted text
    // is what the tidy rules then see.
    #[test]
    fn format_in_place_rewrites_an_unformatted_file() {
        let scratch = Scratch::new("hook-format-rewrite");
        scratch.write("lib.rs", UNFORMATTED);
        let file = scratch.root().join("lib.rs");
        let text = format_in_place(&crate::workspace_root(), &file, UNFORMATTED, None);
        assert_eq!(text.ok().as_deref(), Some(FORMATTED), "the formatted text is returned");
        let on_disk = fs::read_to_string(&file).unwrap();
        assert_eq!(on_disk, FORMATTED, "the file is rewritten");
    }

    // Goal: a file that is already formatted is not written at all, so the hook never touches a
    // file it has no reason to change. A path that cannot be written proves it: a write fails.
    #[test]
    fn format_in_place_leaves_a_formatted_file_alone() {
        let scratch = Scratch::new("hook-format-alone");
        let unwritable = scratch.root();
        let text = format_in_place(
            &crate::workspace_root(),
            unwritable,
            FORMATTED,
            Some(&mut edit_work()),
        );
        assert_eq!(text.ok().as_deref(), Some(FORMATTED), "nothing to write, nothing fails");
    }

    // Goal: a syntax error is feedback for the agent (exit 2), and a file that cannot be written
    // is a failure of the hook itself (exit 1). Neither is silently passed.
    #[test]
    fn format_in_place_reports_syntax_errors_and_write_failures() {
        let scratch = Scratch::new("hook-format-errors");
        let root = crate::workspace_root();
        scratch.write("broken.rs", "fn a( {\n");
        let broken = format_in_place(
            &root,
            &scratch.root().join("broken.rs"),
            "fn a( {\n",
            Some(&mut edit_work()),
        )
        .expect_err("a syntax error cannot be formatted");
        assert!(exits_with(broken, ExitCode::from(EXIT_FEEDBACK)), "feedback, got {broken:?}");
        let unwritable = format_in_place(&root, scratch.root(), UNFORMATTED, None)
            .expect_err("a directory cannot be written as a file");
        assert!(exits_with(unwritable, ExitCode::FAILURE), "a failure, got {unwritable:?}");
    }

    // Goal: the edit hook formats with the rustfmt of the nightly that the checkout pins and with
    // the repository's `rustfmt.toml`, both in this process and in a worktree's bounded run, so
    // that an edited file comes out as `just fmt` writes it. Method: two imports from one module,
    // which only the nightly's `imports_granularity` merges. The stable rustfmt that
    // `rust-toolchain.toml` pins passes them as they are, so the test tells the two apart.
    #[test]
    fn edit_hook_formats_with_the_pinned_nightly() {
        let workspace = crate::workspace_root();
        let scratch = Scratch::new("hook-pinned-nightly");
        for copied in ["rust-toolchain.toml", "rustfmt.toml", "lints/rust-toolchain.toml"] {
            scratch.write(copied, &fs::read_to_string(workspace.join(copied)).unwrap());
        }
        scratch.write("Cargo.toml", "[workspace]\n");
        scratch.write("xtask/Cargo.toml", "[package]\n");
        let root = scratch.root();
        let apart = "//! A file.\n\nuse std::fs::read;\nuse std::fs::write;\n";
        let merged = "//! A file.\n\nuse std::fs::{read, write};\n";
        scratch.write("stable.rs", apart);
        let stable = Command::new("rustfmt")
            .args(["--edition", "2024", "--check", "stable.rs"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(stable.status.success(), "the stable rustfmt keeps them apart: {stable:?}");
        for (name, work) in [("own.rs", None), ("worktree.rs", Some(edit_work()))] {
            scratch.write(name, apart);
            let file = root.join(name);
            let payload = format!(r#"{{"tool_input":{{"file_path":"{}"}}}}"#, file.display());
            let exit = super::check_edit(root, &payload, work);
            assert!(
                exits_with(exit, ExitCode::SUCCESS),
                "{name}: formatted and clean, got {exit:?}"
            );
            let formatted = fs::read_to_string(&file).unwrap();
            assert_eq!(formatted, merged, "{name}: the pinned nightly merged the imports");
        }
    }

    // Goal: the file path is extracted from a PostToolUse payload, and a string field decodes
    // every escape that JSON has; a `\u` escape that is not four hex digits or names a
    // surrogate, and an escape cut off by the end of the payload, give no field.
    #[test]
    fn string_fields_are_extracted() {
        let payload = concat!(
            r#"{"tool_name":"Edit","tool_input":"#,
            r#"{"file_path":"/a/b \"c\"\\d.rs","old_string":"x"}}"#
        );
        assert_eq!(json_string_field(payload, "file_path").as_deref(), Some("/a/b \"c\"\\d.rs"));
        assert_eq!(json_string_field(r#"{"cwd": "/w/é"}"#, "cwd").as_deref(), Some("/w/é"));
        assert_eq!(json_string_field(payload, "missing"), None);
        // In two pieces, so that the `\u` escape stays an escape in every tool that edits this.
        let escapes = concat!(r#"{"k":"a\nb\tc\rd\be\ff\"#, r#"u00e9g\/h"}"#);
        let decoded = "a\nb\tc\rd\u{8}e\u{c}f\u{e9}g/h";
        assert_eq!(json_string_field(escapes, "k").as_deref(), Some(decoded));
        assert_eq!(json_string_field(r#"{"k":"a\u00zz"}"#, "k"), None, "not hex");
        assert_eq!(json_string_field(r#"{"k":"a\u+041"}"#, "k"), None, "a sign is no hex digit");
        assert_eq!(json_string_field(r#"{"k":"a\ud800"}"#, "k"), None, "a surrogate");
        assert_eq!(json_string_field(r#"{"k":"a\"#, "k"), None, "cut off after the backslash");
        assert_eq!(json_string_field(r#"{"k":"a\u"#, "k"), None, "cut off after the `u`");
    }

    // Goal: a string value is read when its characters and its closing quote fit in
    // `JSON_STRING_CHARACTERS_MAX`, and a longer one gives no field, not a part of it.
    #[test]
    fn string_fields_are_read_up_to_their_bound() {
        let longest = usize::try_from(JSON_STRING_CHARACTERS_MAX - 1).expect("a u32 fits");
        let field = |length: usize| format!(r#"{{"k":"{}"}}"#, "a".repeat(length));
        let read = json_string_field(&field(longest), "k");
        assert_eq!(read.map(|value| value.len()), Some(longest), "the longest is read whole");
        assert_eq!(json_string_field(&field(longest + 1), "k"), None, "a longer one is not read");
    }

    // Goal: the stop-hook loop guard is read correctly, including whitespace around the colon.
    #[test]
    fn bool_fields_are_extracted() {
        assert_eq!(
            json_bool_field(r#"{"stop_hook_active" : true}"#, "stop_hook_active"),
            Some(true)
        );
        assert_eq!(
            json_bool_field(r#"{"stop_hook_active":false}"#, "stop_hook_active"),
            Some(false)
        );
        assert_eq!(json_bool_field(r#"{"stop_hook_active":"x"}"#, "stop_hook_active"), None);
    }

    // Goal: the checkout is found from any file or directory inside it, even one that does not
    // exist yet, without git, and a git repository nested in it belongs to it; nothing is found
    // outside a checkout. A checkout is what `cargo xtask` takes for one: a directory with only
    // `rust-toolchain.toml` and `xtask/`, but no manifests, is not. Each event takes
    // it from its own field, and only a payload without `cwd` falls back to the project
    // directory.
    #[test]
    fn checkout_is_found_from_the_payload() {
        use super::{Event, checkout_around, hook_root};
        let scratch = Scratch::new("hook-checkout");
        scratch.write("Cargo.toml", "[workspace]\n");
        scratch.write("xtask/Cargo.toml", "[package]\n");
        scratch.write("crates/base/src/lib.rs", "\n");
        scratch.write("target/tmp/nested/.git/HEAD", "ref: refs/heads/main\n");
        scratch.write("vendor/old/rust-toolchain.toml", "[toolchain]\n");
        scratch.write("vendor/old/xtask/README", "tooling\n");
        let root = scratch.root().to_path_buf();
        let file = root.join("crates/base/src/lib.rs");
        assert_eq!(checkout_around(&file), Some(root.clone()));
        let old = root.join("vendor/old/src/lib.rs");
        assert_eq!(checkout_around(&old), Some(root.clone()), "the old markers do not count");
        assert_eq!(checkout_around(&old), crate::workspace_root_of(&old), "one definition");
        assert_eq!(checkout_around(&root.join("crates/base/src/new/new.rs")), Some(root.clone()));
        let nested = root.join("target/tmp/nested/src/lib.rs");
        assert_eq!(checkout_around(&nested), Some(root.clone()), "a nested repository");
        assert_eq!(checkout_around(Path::new("/")), None);

        let elsewhere = Some(Path::new("/"));
        let cwd = format!(r#"{{"session_id":"s","cwd":"{}"}}"#, file.display());
        assert_eq!(hook_root(Event::Stop, &cwd, elsewhere), Some(root.clone()), "the cwd wins");
        assert_eq!(hook_root(Event::SessionStart, &cwd, None), Some(root.clone()));
        assert_eq!(hook_root(Event::Stop, r#"{"cwd":"/"}"#, Some(&root)), None, "no fallback");
        assert_eq!(hook_root(Event::Stop, "{}", Some(&root)), Some(root.clone()), "fallback");
        assert_eq!(hook_root(Event::Stop, "{}", elsewhere), None, "the fallback is not nami");

        let edit = format!(r#"{{"cwd":"/","tool_input":{{"file_path":"{}"}}}}"#, file.display());
        assert_eq!(hook_root(Event::PostEdit, &edit, None), Some(root), "the file, not the cwd");
        assert_eq!(hook_root(Event::PostEdit, r#"{"cwd":"/"}"#, None), None, "no file");
    }

    /// `sh`'s built-in `read` of a pipe that the test holds open: it cannot end until it is
    /// killed.
    fn blocked_read(shell: &mut Command) -> Child {
        shell.args(["-c", "read line"]).stdin(Stdio::piped()).spawn().unwrap()
    }

    /// A budget whose deadline is `polls`, with one reap on top.
    fn budget_with_deadline(polls: u32) -> super::Budget {
        super::Budget { polls_left: polls + super::polls_in(super::REAP_SECONDS_MAX) }
    }

    // Goal: a check that outlives its deadline is killed with its whole process group, and one
    // that ends in time is waited for. Method: event-driven, no clock: two shells in one group
    // block on pipes the test holds open, so only a kill can end them, and the test reaps both.
    #[test]
    fn checks_are_killed_with_their_group_at_the_deadline() {
        use super::{in_own_process_group, wait_until};
        let mut leader = blocked_read(in_own_process_group(&mut Command::new("sh")));
        let group = i32::try_from(leader.id()).unwrap();
        let mut shell = Command::new("sh");
        let member_command = CommandExt::process_group(&mut shell, group);
        let mut member = blocked_read(member_command);
        let mut budget = budget_with_deadline(50);
        let error = wait_until(&mut leader, &mut budget).expect_err("only a kill ends the leader");
        assert!(error.starts_with("did not finish within 1 seconds and was killed"), "{error}");
        assert!(error.ends_with("(signal: 9 (SIGKILL))"), "by SIGKILL, group and all: {error}");
        assert_eq!(budget.deadline(), 0, "the deadline is spent");
        assert!(budget.polls_left > 0, "the reap stops at the first status: {budget:?}");
        let reap = super::polls_in(super::REAP_SECONDS_MAX);
        assert!(budget.polls_left < reap, "the reap takes its polls from the budget: {budget:?}");
        let member_status = member.wait().unwrap();
        let signal = ExitStatusExt::signal(&member_status);
        assert_eq!(signal, Some(9), "the group kill reached the member: {member_status}");
        let mut quick = Command::new("true").spawn().unwrap();
        let mut ample = super::Budget::of_seconds(super::GATE_SECONDS_MAX);
        let status = wait_until(&mut quick, &mut ample).expect("`true` ends by itself");
        assert!(status.success(), "its status is kept: {status}");
    }

    // Goal: a run waits its deadline in polls, exactly, a child that ended by then is not
    // killed, the reap polls while the budget has polls left, a kill with none left to reap the
    // child says so, and the message's seconds count the deadline's polls. Method: no clock: a
    // child that has already ended answers the first poll, and a blocked one gets no polls
    // beyond its budget, polled with no sleep between.
    #[test]
    fn the_deadline_is_counted_in_polls() {
        use std::time::Duration;

        use super::{Budget, in_own_process_group, wait_within};
        let milliseconds = u64::from(super::POLL_INTERVAL_MILLISECONDS);
        let interval = Duration::from_millis(milliseconds);
        let mut ended = Command::new("true").spawn().expect("`true` starts");
        let status = ended.wait().expect("`true` ends");
        for (deadline, polls) in [(0, 0), (1, 1), (3, 1)] {
            let mut budget = Budget { polls_left: 3 };
            let waited = wait_within(&mut ended, &mut budget, deadline, interval);
            assert_eq!(waited, Ok(status), "an ended child is not killed: deadline {deadline}");
            assert_eq!(budget.polls_left, 3 - polls, "the polls of deadline {deadline}");
        }
        // The seconds in the message count the deadline's polls of 20 ms, whatever the interval:
        // 999 polls are 19.98 seconds, which the message rounds down to 19.
        let mut leader = blocked_read(in_own_process_group(&mut Command::new("sh")));
        let mut budget = Budget { polls_left: 999 };
        let waited = wait_within(&mut leader, &mut budget, 999, Duration::ZERO);
        let error = waited.expect_err("only a kill ends the child");
        assert!(error.starts_with("did not finish within 19 seconds and was killed"), "{error}");
        assert!(error.ends_with("(it did not end after the kill)"), "no reap is left: {error}");
        assert_eq!(budget.polls_left, 0, "the deadline took the whole budget");
        let killed = leader.wait().expect("the killed child is reaped");
        assert_eq!(ExitStatusExt::signal(&killed), Some(9), "it was killed: {killed}");
        let mut other = blocked_read(in_own_process_group(&mut Command::new("sh")));
        let mut one_reap = Budget { polls_left: 3 };
        let reaped = wait_within(&mut other, &mut one_reap, 2, Duration::ZERO);
        assert!(reaped.is_err(), "only a kill ends the child: {reaped:?}");
        assert_eq!(one_reap.polls_left, 0, "the reap took the one poll left: {one_reap:?}");
        let ended_by = other.wait().expect("the killed child is reaped");
        assert_eq!(ExitStatusExt::signal(&ended_by), Some(9), "it was killed: {ended_by}");
    }

    // Goal: a child that another waiter has reaped is reported as one that cannot be waited
    // for, and the reap stops at that error. Method: no clock: the test reaps `true` itself and
    // gives the run no deadline, so every poll fails at once. The kill then signals a reaped
    // PID, which only a wrap-around of the PIDs within the test could give to another process.
    #[test]
    fn a_child_reaped_elsewhere_cannot_be_waited_for() {
        use std::time::Duration;

        use rustix::process::{Pid, WaitOptions, waitpid};

        use super::{Budget, wait_within};
        let mut child = Command::new("true").spawn().expect("`true` starts");
        let reaped = waitpid(Some(Pid::from_child(&child)), WaitOptions::empty());
        assert!(matches!(reaped, Ok(Some(_))), "the test reaps the child: {reaped:?}");
        let mut budget = Budget { polls_left: 3 };
        let waited = wait_within(&mut child, &mut budget, 0, Duration::ZERO);
        let error = waited.expect_err("the child has no status left to give");
        assert!(error.contains("was killed (cannot be waited for: "), "{error}");
        assert_eq!(budget.polls_left, 2, "the reap stops at the first error: {budget:?}");
    }

    // Goal: a child that leads no process group of its own is still killed, and the failed
    // group kill is reported, not passed over.
    #[test]
    fn a_failed_group_kill_is_reported_and_the_child_still_dies() {
        let mut child = blocked_read(&mut Command::new("sh"));
        let error = super::kill_process_group(&mut child).expect_err("it leads no group");
        assert!(error.starts_with("cannot kill the process group -"), "{error}");
        let status = child.wait().unwrap();
        assert!(!status.success(), "the child was killed: {status}");
    }

    // Goal: a bounded run reads its input from a file, keeps its logs beside `log`, reports the
    // exit code with stdout and stderr apart, and a check that cannot start, is ended by a
    // signal or outlives its deadline, or whose logs cannot be created, as one that could not
    // run, never as an exit code. Method: no case depends on the clock.
    // A case that ends by itself gets the gate's whole budget; the one that must be killed
    // stops itself with the shell's built-in `kill -STOP $$`, so it cannot end by itself.
    #[test]
    fn bounded_runs_tell_an_exit_from_a_check_that_could_not_run() {
        use super::{Budget, GATE_SECONDS_MAX, Outcome, Printed, run_bounded};
        let scratch = Scratch::new("hook-bounded");
        let log = scratch.root().join("run.log");
        let shell = |script: &str, input: Option<&Path>, budget: &mut Budget| {
            let mut shell_command = Command::new("sh");
            let command = shell_command.args(["-c", script]).current_dir(scratch.root());
            run_bounded(command, input, &log, budget)
        };
        let ample = || Budget::of_seconds(GATE_SECONDS_MAX);
        let exited = shell("echo out; echo err >&2; exit 7", None, &mut ample());
        let printed = Printed { stdout: "out\n".to_owned(), stderr: "err\n".to_owned() };
        assert_eq!(exited, Outcome::Exited(7, printed), "both streams, apart");
        assert!(!log.with_extension("out").exists(), "the logs are removed after the run");
        assert!(!log.with_extension("err").exists(), "both of them");
        scratch.write("input.txt", "from the file\n");
        let input = scratch.root().join("input.txt");
        // Copies stdin to stdout, line by line, with the shell's built-ins alone. `IFS=` keeps
        // each line's blanks; a last line without a newline is dropped, and the input has none.
        let copy = r#"while IFS= read -r line; do printf '%s\n' "$line"; done"#;
        let piped = shell(copy, Some(&input), &mut ample());
        let Outcome::Exited(0, read) = piped else {
            panic!("the copy of the input fails: {piped:?}")
        };
        assert_eq!(read.stdout, "from the file\n", "stdin comes from the input file");
        let beside = shell("test -f run.out && test -f run.err", None, &mut ample());
        assert!(matches!(beside, Outcome::Exited(0, _)), "the logs sit by `log`: {beside:?}");
        let unpiped = shell(copy, None, &mut ample());
        let Outcome::Exited(0, empty) = unpiped else {
            panic!("the copy of nothing fails: {unpiped:?}")
        };
        assert_eq!(empty.stdout, "", "and without one, stdin is empty");
        let mut nonexistent = Command::new("/nonexistent");
        let missing = run_bounded(&mut nonexistent, None, &log, &mut ample());
        let Outcome::CouldNotRun(unstarted) = missing else { panic!("it ran: {missing:?}") };
        assert!(unstarted.starts_with("cannot start: "), "{unstarted}");
        let signalled = shell("echo before; kill -TERM $$", None, &mut ample());
        let Outcome::CouldNotRun(ended) = signalled else { panic!("it exited: {signalled:?}") };
        assert!(ended.starts_with("ended by signal: 15"), "{ended}");
        assert!(ended.ends_with("before\n"), "with its output: {ended}");
        let blocked = shell("kill -STOP $$", None, &mut budget_with_deadline(5));
        let Outcome::CouldNotRun(killed) = blocked else { panic!("it ended: {blocked:?}") };
        assert!(killed.starts_with("did not finish within 0 seconds and was killed"), "{killed}");
        fs::create_dir(log.with_extension("err")).expect("a directory where stderr would go");
        let uncreated = run_bounded(&mut Command::new("true"), None, &log, &mut ample());
        let Outcome::CouldNotRun(unlogged) = uncreated else { panic!("it ran: {uncreated:?}") };
        assert!(unlogged.starts_with("cannot create "), "no log for stderr: {unlogged}");
    }

    // Goal: a Bazel gate that cannot start says which gate it was. Method: a scratch root has
    // no `bazel/check.sh`, so the gate's program cannot start, and the error starts with the
    // gate's name.
    #[test]
    fn a_bazel_gate_that_cannot_start_names_itself() {
        let scratch = Scratch::new("hook-bazel-gate");
        let gate = super::run_gate(scratch.root(), &GateRun::Bazel);
        let error = gate.expect_err("the scratch root has no `bazel/check.sh`");
        let named = "`bazel/check.sh` (Bazel's `just check dylint`) cannot start: ";
        assert!(error.starts_with(named), "{error}");
    }

    // Goal: git output that is not UTF-8 is no answer, not a panic. Method: git accepts a
    // branch name with a byte that is not UTF-8, and `symbolic-ref` prints it as it is. The
    // test's own git runs with a cleared environment, a scratch `HOME` and no system config,
    // so it writes only in the scratch repository; `super::git` inherits the environment, so
    // the test first checks that it reads that repository too.
    #[test]
    fn git_output_that_is_not_utf8_is_no_answer() {
        use std::os::unix::ffi::OsStrExt;
        let scratch = Scratch::new("hook-git-bytes");
        let root = scratch.root();
        let git = |arguments: &[&OsStr]| {
            let mut command = Command::new("git");
            let _cleared = command.env_clear().current_dir(root).args(arguments);
            let _path = command.env("PATH", env::var_os("PATH").unwrap_or_default());
            let _home = command.env("HOME", root).env("GIT_CONFIG_NOSYSTEM", "1");
            assert!(command.status().expect("git starts").success(), "git {arguments:?} fails");
        };
        let head = |branch: &[u8]| {
            git(&[OsStr::new("symbolic-ref"), OsStr::new("HEAD"), OsStr::from_bytes(branch)]);
            super::git(root, None, &["symbolic-ref", "--quiet", "HEAD"])
        };
        git(&[OsStr::new("init"), OsStr::new("--quiet")]);
        let own = fs::canonicalize(root).expect("the scratch root exists").join(".git");
        let read = super::git(root, None, &["rev-parse", "--absolute-git-dir"]);
        let read_dir = read.as_deref().map(Path::new);
        assert_eq!(read_dir, Some(own.as_path()), "`git` reads the scratch repository");
        let named = head(b"refs/heads/a");
        assert_eq!(named.as_deref(), Some("refs/heads/a"), "a UTF-8 name is read");
        assert_eq!(head(b"refs/heads/\xff"), None, "a name that is not UTF-8 is not");
        let absent = root.join("absent");
        assert_eq!(super::git(&absent, None, &["status"]), None, "git cannot start there");
    }

    // Goal: after an edit, the worktree's formatting and its check share one budget: a rustfmt
    // that uses all of it up leaves none for the check, which is not started, and this process
    // still formats and checks the file. Method: event-driven, no clock. The worktree's rustfmt
    // stops itself with the shell's built-in `kill -STOP $$`, so only its deadline ends it; its
    // cargo would leave a marker if it ran.
    #[test]
    fn the_worktree_edit_work_shares_one_budget() {
        use super::{WorktreeWork, check_edit};
        let scratch = Scratch::new("hook-shared-budget");
        let workspace = crate::workspace_root();
        for copied in ["rust-toolchain.toml", "lints/rust-toolchain.toml"] {
            scratch.write(copied, &fs::read_to_string(workspace.join(copied)).unwrap());
        }
        scratch.write("Cargo.toml", "[workspace]\n");
        scratch.write("xtask/Cargo.toml", "[package]\n");
        // Unformatted, and with a debt marker that tidy reports. The marker is put together
        // here so that this file does not carry it.
        let debt = ["TO", "DO"].concat();
        scratch.write("src/lib.rs", &format!("fn a( ) {{}} // {debt} later\n"));
        let root = scratch.root();
        let marker = root.join("cargo-ran");
        scratch.write("bin/rustfmt", "#!/bin/sh\nkill -STOP $$\n");
        scratch.write("bin/cargo", &format!("#!/bin/sh\ntouch {}\n", marker.display()));
        for tool in ["bin/rustfmt", "bin/cargo"] {
            let executable = PermissionsExt::from_mode(0o755);
            fs::set_permissions(root.join(tool), executable).unwrap();
        }
        let rustfmt = root.join("bin/rustfmt").display().to_string();
        let cargo = root.join("bin/cargo").display().to_string();
        let work =
            WorktreeWork { budget: budget_with_deadline(5), rustfmt: &rustfmt, cargo: &cargo };
        let file = root.join("src/lib.rs");
        let payload = format!(r#"{{"tool_input":{{"file_path":"{}"}}}}"#, file.display());
        let exit = check_edit(root, &payload, Some(work));
        let feedback = ExitCode::from(EXIT_FEEDBACK);
        assert!(
            exits_with(exit, feedback),
            "this process checked the file and found the marker: {exit:?}"
        );
        assert!(!marker.exists(), "the worktree's check was not started: the budget was spent");
        let formatted = fs::read_to_string(&file).unwrap();
        let expected = format!("fn a() {{}} // {debt} later\n");
        assert_eq!(formatted, expected, "and this process's rustfmt rewrote it");
    }

    // Goal: runs that share a budget never take longer than it, reaps included: what one run
    // spends, the next cannot, and a spent budget starts nothing. Method: two runs that only a
    // kill can end share a small budget; the second, and a third, are not started.
    #[test]
    fn runs_share_one_budget_and_a_spent_one_starts_nothing() {
        use super::{Outcome, run_bounded};
        let scratch = Scratch::new("hook-budget");
        let log = scratch.root().join("run.log");
        let mut budget = budget_with_deadline(5);
        let total = budget.polls_left;
        let mut run = |script: &str| {
            let mut shell_command = Command::new("sh");
            let command = shell_command.args(["-c", script]).current_dir(scratch.root());
            run_bounded(command, None, &log, &mut budget)
        };
        let first = run("kill -STOP $$");
        let Outcome::CouldNotRun(killed) = first else { panic!("it ended: {first:?}") };
        assert!(killed.starts_with("did not finish within 0 seconds"), "{killed}");
        for _ in 0..2 {
            let next = run("touch started; kill -STOP $$");
            let Outcome::CouldNotRun(refused) = next else { panic!("it ran: {next:?}") };
            assert_eq!(refused, "was not started: its time budget is spent", "nothing is left");
        }
        assert!(!scratch.root().join("started").exists(), "a spent budget starts nothing");
        assert!(budget.polls_left < total, "the first run spent its share: {budget:?}");
        assert_eq!(budget.deadline(), 0, "and left no deadline for another");
    }

    // Goal: the worst case of each hook, every run's deadline and reap within its budget plus
    // the time the hook keeps for its own work, ends before Claude Code's timeout for that hook
    // in `.claude/settings.json`: after an edit, the fallback check still runs.
    #[test]
    fn budgets_are_within_the_hook_timeouts() {
        use super::{EDIT_BUDGET_SECONDS_MAX, GATE_SECONDS_MAX, OWN_WORK_SECONDS_MIN};
        let source = fs::read_to_string(crate::workspace_root().join(".claude/settings.json"))
            .expect("the settings are readable");
        let settings = json::parse(&source).expect("the settings are JSON");
        let timeout = |event: &str| -> u32 {
            let event_hooks = settings.get("hooks").and_then(|hooks| hooks.get(event));
            let hook = event_hooks.and_then(|entries| entries.as_array()?.first()?.get("hooks"));
            let timeout = hook.and_then(|hooks| hooks.as_array()?.first()?.get("timeout"));
            let Some(Value::Number(seconds)) = timeout else {
                panic!("the {event} hook has no timeout: {timeout:?}");
            };
            seconds.parse().expect("the timeout is a whole number of seconds")
        };
        let worst = |budget| super::Budget::of_seconds(budget).polls_left;
        let seconds = |polls: u32| (polls * super::POLL_INTERVAL_MILLISECONDS).div_euclid(1000);
        assert_eq!(super::polls_in(1), 50, "one second is 50 polls of 20 ms");
        assert_eq!(seconds(worst(EDIT_BUDGET_SECONDS_MAX)), 80, "the edit budget is 80 s");
        assert_eq!(seconds(worst(GATE_SECONDS_MAX)), 480, "the gate budget is 480 s");
        let edit = seconds(worst(EDIT_BUDGET_SECONDS_MAX)) + OWN_WORK_SECONDS_MIN;
        assert!(edit <= timeout("PostToolUse"), "{edit} s exceed the edit hook's timeout");
        for event in ["Stop", "SubagentStop"] {
            let stop = seconds(worst(GATE_SECONDS_MAX)) + OWN_WORK_SECONDS_MIN;
            assert!(stop <= timeout(event), "{stop} s exceed the {event} hook's timeout");
        }
        assert_eq!((timeout("PostToolUse"), timeout("Stop")), (120, 600), "the timeouts read");
    }

    // Goal: under the settings' environment, git reads `rerere.enabled` as false in a checkout
    // whose `.git/rr-cache` exists, where it would otherwise turn rerere on, so no session
    // replays a resolution that another recorded. Git also rejects a `GIT_CONFIG_COUNT`
    // that names a key the settings do not set.
    #[test]
    fn the_settings_turn_rerere_off() {
        let source = fs::read_to_string(crate::workspace_root().join(".claude/settings.json"))
            .expect("the settings are readable");
        let settings = json::parse(&source).expect("the settings are JSON");
        let variables = settings.get("env").and_then(Value::as_object).expect("an env object");
        let scratch = Scratch::new("hook-rerere");
        let git = |arguments: &[&str]| {
            let mut command = Command::new("git");
            let _cleared = command.env_clear().current_dir(scratch.root()).args(arguments);
            let _path = command.env("PATH", env::var_os("PATH").unwrap_or_default());
            let _home = command.env("HOME", scratch.root()).env("GIT_CONFIG_NOSYSTEM", "1");
            for (name, value) in variables {
                let text = value.as_str().expect("every env value is a string");
                let _set = command.env(name, text);
            }
            command.output().expect("git runs")
        };
        let init = git(&["init", "--quiet"]);
        assert!(init.status.success(), "git init: {}", String::from_utf8_lossy(&init.stderr));
        fs::create_dir(scratch.root().join(".git/rr-cache")).expect("the cache can be made");
        let read = git(&["config", "--get", "rerere.enabled"]);
        let error = String::from_utf8_lossy(&read.stderr);
        assert!(read.status.success(), "git reads the settings' config: {error}");
        assert_eq!(String::from_utf8_lossy(&read.stdout), "false\n", "rerere is off");
    }

    // Goal: every event name round-trips, and anything else is not an event.
    #[test]
    fn events_are_parsed() {
        use super::Event;
        for event in [Event::PostEdit, Event::Stop, Event::SessionStart, Event::PreBash] {
            assert_eq!(Event::parse(event.name()), Some(event));
        }
        assert_eq!(Event::parse("subagent-stop"), None);
        assert_eq!(Event::parse(""), None);
    }

    // Goal: malformed or unterminated strings yield None instead of a partial value.
    #[test]
    fn malformed_strings_are_rejected() {
        assert_eq!(json_string_field(r#"{"file_path":"/a/b"#, "file_path"), None);
        assert_eq!(json_string_field(r#"{"file_path":42}"#, "file_path"), None);
    }

    // Goal: the gate is skipped only for a state that equals a base or the last pass. Method:
    // every combination of known and unknown inputs, including a state git cannot name, with
    // the state as the first or the second of two bases.
    #[test]
    fn gate_runs_unless_the_state_is_known_good() {
        let (state, other) = (Some("a1"), Some("b2"));
        let [own, foreign] = ["a1", "b2"].map(String::from);
        let (base, elsewhere) = (slice::from_ref(&own), slice::from_ref(&foreign));
        assert_eq!(gate_decision(state, base, None), Gate::Skip, "the unchanged base");
        assert_eq!(gate_decision(state, &[], state), Gate::Skip, "the last passing state");
        assert_eq!(gate_decision(state, elsewhere, state), Gate::Skip, "passed, off the base");
        assert_eq!(gate_decision(state, base, other), Gate::Skip, "back at the base");
        let leading = [own.clone(), foreign.clone()];
        assert_eq!(gate_decision(state, &leading, None), Gate::Skip, "the first of two bases");
        let lagging = [foreign.clone(), own.clone()];
        assert_eq!(gate_decision(state, &lagging, None), Gate::Skip, "the second of two bases");
        let neither = [foreign.clone(), foreign.clone()];
        assert_eq!(gate_decision(state, &neither, None), Gate::Run, "neither of two bases");
        assert_eq!(gate_decision(state, elsewhere, other), Gate::Run, "a new state");
        assert_eq!(gate_decision(state, &[], None), Gate::Run, "nothing to compare with");
        assert_eq!(gate_decision(state, elsewhere, None), Gate::Run, "changed, never passed");
        assert_eq!(gate_decision(None, &[], None), Gate::Run, "no fingerprint");
        assert_eq!(gate_decision(None, base, state), Gate::Run, "no fingerprint, known others");
    }

    // Goal: a checkout with no Bazel build runs `just`; one with a Bazel build runs Bazel only
    // where an executable bazelisk on PATH or in tools-local/ has the pinned sha256, and
    // otherwise fails, with a message that names what is missing and the fix: the pinned
    // version, the sha256 and where to install it. It never falls back to `just`. Method: a
    // stand-in bazelisk, judged once against the real pin, which it cannot match, and once
    // against a pin of its own bytes.
    #[test]
    fn the_gate_runs_with_bazel_only_where_it_can() {
        let scratch = Scratch::new("hook-gate-run");
        let root = scratch.root();
        let bin = root.join("bin");
        let path = Some(bin.as_os_str());
        let fails = |directories: Option<&OsStr>, pinned: &str, missing: &str| {
            let chosen = GateRun::choose(root, directories, pinned);
            let why = chosen.expect_err("a Bazel build without the pinned bazelisk fails");
            assert!(why.contains(missing), "{why} names {missing}");
            for fix in ["v1.31.0", pinned, "~/.cargo/bin/bazelisk", "bazel/README.md"] {
                assert!(why.contains(fix), "{why} names the fix: {fix}");
            }
        };
        assert_eq!(GateRun::choose(root, path, BAZELISK_SHA256), Ok(GateRun::Just), "no build");
        scratch.write(BAZEL_MODULE, "module(name = \"nami\")\n");
        fails(path, BAZELISK_SHA256, "no bazelisk is on `PATH`");
        fails(None, BAZELISK_SHA256, "no bazelisk is on `PATH`");
        scratch.write("bin/bazelisk", "#!/bin/sh\n");
        fails(path, BAZELISK_SHA256, "no bazelisk is on `PATH`");
        fs::set_permissions(bin.join("bazelisk"), PermissionsExt::from_mode(0o755)).unwrap();
        let own = sha256_of(&bin.join("bazelisk")).expect("sha256sum or shasum runs");
        assert_ne!(own, BAZELISK_SHA256, "the stand-in is not bazelisk");
        fails(path, BAZELISK_SHA256, "with the pinned sha256");
        assert_eq!(GateRun::choose(root, path, &own), Ok(GateRun::Bazel), "pinned on PATH");
        scratch.write(LOCAL_BAZELISK, "#!/bin/sh\n");
        fails(None, &own, "no bazelisk is on `PATH`");
        fs::set_permissions(root.join(LOCAL_BAZELISK), PermissionsExt::from_mode(0o755)).unwrap();
        fails(None, BAZELISK_SHA256, "with the pinned sha256");
        let local = GateRun::choose(root, None, &own);
        assert_eq!(local, Ok(GateRun::Bazel), "tools-local/ counts too");
    }

    // Goal: the hash is the file's sha256 in lower-case hex, as the pins are written.
    #[test]
    fn sha256_of_hashes_the_file() {
        let scratch = Scratch::new("hook-sha256");
        scratch.write("empty", "");
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(sha256_of(&scratch.root().join("empty")).as_deref(), Some(empty));
        assert_eq!(sha256_of(&scratch.root().join("missing")), None, "no file, no hash");
    }

    // Goal: a session is blocked exactly STOP_BLOCKS_MAX times in a row, whatever
    // `stop_hook_active` says, and the hook gives up on the next failure.
    #[test]
    fn failures_block_then_give_up() {
        for stop_hook in [StopHook::Inactive, StopHook::Active] {
            for failures in 0..STOP_BLOCKS_MAX {
                assert_eq!(
                    failure_decision(Some(failures), stop_hook),
                    Failure::Block { attempt: failures + 1 }
                );
            }
            assert_eq!(failure_decision(Some(STOP_BLOCKS_MAX), stop_hook), Failure::GiveUp);
            assert_eq!(failure_decision(Some(u32::MAX), stop_hook), Failure::GiveUp);
        }
        assert_eq!(STOP_BLOCKS_MAX, 3, "the documented number of blocked stops");
    }

    // Goal: without a session id there is no counter, so `stop_hook_active` decides: the first
    // failure blocks and says it is the last block, the second gives up.
    #[test]
    fn failures_without_a_session_follow_the_flag() {
        assert_eq!(
            failure_decision(None, StopHook::Inactive),
            Failure::Block { attempt: STOP_BLOCKS_MAX }
        );
        assert_eq!(failure_decision(None, StopHook::Active), Failure::GiveUp);
    }

    // Goal: a stored count is read back, anything unreadable counts as no failures, and discard
    // removes the file. Method: observe first and assert after the clean-up, so that a failure
    // leaves no directory behind.
    #[test]
    fn stored_failures_are_read() {
        let directory = env::temp_dir().join(format!("nami-attempts-{}", process::id()));
        fs::create_dir_all(&directory).unwrap();
        let file = directory.join("attempts-s");
        let missing = super::failures_stored(&file);
        fs::write(&file, "2\n").unwrap();
        let stored = super::failures_stored(&file);
        fs::write(&file, "many").unwrap();
        let not_a_number = super::failures_stored(&file);
        super::discard(Some(&file));
        let is_discarded = !file.exists();
        super::discard(Some(&file));
        super::discard(None);
        fs::remove_dir_all(&directory).unwrap();
        assert_eq!((missing, stored, not_a_number), (0, 2, 0), "no file, a count, not a number");
        assert!(is_discarded, "discard removes the file");
    }

    // Goal: a session id becomes a safe file name: only `[A-Za-z0-9_-]`, bounded in length, and
    // a normal id is unchanged.
    #[test]
    fn session_ids_are_sanitised() {
        let uuid = "064968f0-a0a4-4f49-97d5-ecf023fde24d";
        assert_eq!(super::sanitise_session_id(uuid), uuid);
        assert_eq!(super::sanitise_session_id("aZ09_-"), "aZ09_-");
        assert_eq!(super::sanitise_session_id("../a b\\c.é"), "___a_b_c__");
        assert_eq!(super::sanitise_session_id(""), "");
        assert_eq!(super::sanitise_session_id(&"x".repeat(500)).len(), 128);
    }

    // Goal: only full hexadecimal object ids count as fingerprints.
    #[test]
    fn object_ids_are_recognised() {
        assert!(super::is_object_id(&"0aF9".repeat(10)), "SHA-1");
        assert!(super::is_object_id(&"0aF9".repeat(16)), "SHA-256");
        assert!(!super::is_object_id(&"0aF9".repeat(9)), "too short");
        assert!(!super::is_object_id(&"0aF9".repeat(11)), "between the two lengths");
        assert!(!super::is_object_id(&"0aG9".repeat(10)), "not hexadecimal");
        assert!(!super::is_object_id(""), "empty");
    }

    // Goal: the base is `main`, then `origin/main`, but never the branch that is checked out.
    #[test]
    fn base_candidates_exclude_the_current_branch() {
        let candidates = |branch| super::base_candidates(branch).collect::<Vec<&str>>();
        let (main, origin) = ("refs/heads/main", "refs/remotes/origin/main");
        assert_eq!(candidates(None), [main, origin]);
        assert_eq!(candidates(Some("refs/heads/work")), [main, origin]);
        assert_eq!(candidates(Some(main)), [origin]);
        assert_eq!(candidates(Some("refs/heads/origin/main")), [main, origin], "a local name");
    }

    // Goal: the tail keeps the last lines, and all of them if there are few.
    #[test]
    fn tail_keeps_the_last_lines() {
        assert_eq!(super::tail("a\nb\nc\n", 2), "b\nc");
        assert_eq!(super::tail("a\nb\nc\n", 3), "a\nb\nc");
        assert_eq!(super::tail("a\nb", 9), "a\nb");
        assert_eq!(super::tail("", 9), "");
    }

    // Goal: `$HOME/.cargo/bin` is found on a `PATH` only as a whole entry; an unknown `PATH`
    // does not list it.
    #[test]
    fn cargo_bin_is_found_on_path() {
        let lists = |path| super::path_lists_cargo_bin(path, "/home/u");
        assert!(lists(Some("/usr/bin:/home/u/.cargo/bin:/bin")), "in the middle");
        assert!(lists(Some("/home/u/.cargo/bin/")), "with a trailing slash");
        assert!(!lists(Some("/usr/bin:/bin")), "absent");
        assert!(!lists(Some("/home/u/.cargo/bin2:/home/other/.cargo/bin")), "other directories");
        assert!(!lists(Some("")), "empty");
        assert!(!lists(None), "unknown");
    }

    // Goal: the export line is added once, on a line of its own.
    #[test]
    fn export_line_is_added_once() {
        let export = super::CARGO_BIN_EXPORT;
        assert_eq!(export, "export PATH=\"$HOME/.cargo/bin:$PATH\"");
        let addition = |existing: &str| super::env_file_addition(existing, export);
        assert_eq!(addition(""), Some(format!("{export}\n")));
        assert_eq!(addition("export A=1\n"), Some(format!("{export}\n")));
        assert_eq!(addition("export A=1"), Some(format!("\n{export}\n")));
        assert_eq!(addition(&format!("export A=1\n{export}\n")), None);
        assert_eq!(addition(&format!("  {export}")), None);
    }

    // Goal: the session-start hook appends `export NAMI_SESSION_ID=<id>` to the env file once
    // per ID, a later ID after the earlier one; without an env file, or with a missing or unsafe
    // ID, it writes nothing and says so. Method: call it with a scratch env file.
    #[test]
    fn session_start_exports_the_session_id() {
        let scratch = Scratch::new("hook-session-id");
        let env_file = scratch.root().join("env");
        let export = |payload: &str| {
            super::export_session_id(Some(&env_file), payload).expect("the env file is writable")
        };
        let contents = || fs::read_to_string(&env_file).expect("the env file exists");

        scratch.write("env", "export A=1");
        assert_eq!(export(r#"{"session_id":"s-1_A","cwd":"/"}"#), None, "exported");
        assert_eq!(contents(), "export A=1\nexport NAMI_SESSION_ID=s-1_A\n");
        assert_eq!(export(r#"{"session_id":"s-1_A"}"#), None, "the same ID again");
        assert_eq!(contents(), "export A=1\nexport NAMI_SESSION_ID=s-1_A\n", "goes in once");
        assert_eq!(export(r#"{"session_id":"s2"}"#), None, "a new ID");
        let both = "export A=1\nexport NAMI_SESSION_ID=s-1_A\nexport NAMI_SESSION_ID=s2\n";
        assert_eq!(contents(), both, "comes last, so it wins");
        assert_eq!(export(r#"{"session_id":"s-1_A"}"#), None, "the first ID once more");
        let again = format!("{both}export NAMI_SESSION_ID=s-1_A\n");
        assert_eq!(contents(), again, "comes last again, so it wins again");
        assert_eq!(export(r#"{"session_id":"s-1_A"}"#), None, "and stays last");
        assert_eq!(contents(), again, "without another line");

        let too_long = format!(r#"{{"session_id":"{}"}}"#, "a".repeat(129));
        for payload in [
            r#"{"cwd":"/"}"#,
            r#"{"session_id":""}"#,
            r#"{"session_id":"a b"}"#,
            r#"{"session_id":"a;touch x"}"#,
            r#"{"session_id":"$(touch x)"}"#,
            r#"{"session_id":"a\nexport B=2"}"#,
            &too_long,
        ] {
            let note = export(payload).expect("an unsafe ID is reported");
            assert!(note.contains("the payload's session_id is missing"), "{payload}: {note}");
            assert!(note.contains("refuses to claim"), "{note}");
            assert!(!note.contains("touch"), "the ID is not echoed: {note}");
        }
        assert_eq!(contents(), again, "nothing unsafe is written");

        let unset = super::export_session_id(None, r#"{"session_id":"s3"}"#)
            .expect("no file")
            .expect("the hook says why it exports nothing");
        assert!(unset.starts_with("hook session-start: CLAUDE_ENV_FILE is not set"), "{unset}");
        assert!(unset.contains("NAMI_SESSION_ID is not exported"), "{unset}");
        let unreadable = super::export_session_id(Some(scratch.root()), r#"{"session_id":"s4"}"#);
        assert!(unreadable.is_err(), "an env file that cannot be read is an error, not empty");
    }

    // Goal: a session ID is safe only as 1 to 128 characters of `[A-Za-z0-9_-]`.
    #[test]
    fn safe_session_ids_are_told_apart() {
        assert!(super::is_safe_session_id("11138fd0-0bc9-4b59-9456-029e50f6aa55"));
        assert!(super::is_safe_session_id(&"a".repeat(128)), "at the limit");
        assert!(!super::is_safe_session_id(&"a".repeat(129)), "over the limit");
        for unsafe_id in ["", "a b", "a\n", "a'", "a\"", "a$", "a/b", "ä"] {
            assert!(!super::is_safe_session_id(unsafe_id), "{unsafe_id:?}");
        }
    }

    // Goal: only an env file that does not exist yet reads as empty. One that cannot be read for
    // another reason, such as a directory in its place, is an error of that kind. The session
    // start test cannot tell: appending to a directory fails too, so an empty read passes there.
    // Method: read a missing path, a scratch file and the scratch directory, and check each
    // result.
    #[test]
    fn only_a_missing_env_file_reads_as_empty() {
        let scratch = Scratch::new("hook-read-env-file");
        let missing = super::read_env_file(&scratch.root().join("missing"));
        assert_eq!(missing.expect("a missing file reads as empty"), "");
        scratch.write("env", "export A=1\n");
        let existing = super::read_env_file(&scratch.root().join("env"));
        assert_eq!(existing.expect("a file reads"), "export A=1\n");
        let directory = super::read_env_file(scratch.root());
        let error = directory.expect_err("a directory is no env file");
        assert_eq!(error.kind(), io::ErrorKind::IsADirectory, "the directory's own error");
    }

    // Goal: a blocked stop and a stop the hook gives up on both end with the sentence that ends
    // every gate failure, after the gate's output (ADR-0033, point 8).
    #[test]
    fn stop_hook_block_names_the_way_out() {
        let block = failure_message(Failure::Block { attempt: 1 }, "`just check`", None, "error");
        assert!(block.ends_with(crate::WAY_OUT), "a block ends with the way out: {block}");
        assert!(block.contains("error\n"), "the gate's output comes before it: {block}");
        let note = Some("Bazel is missing.");
        let given_up = failure_message(Failure::GiveUp, "`just check`", note, "error");
        assert!(given_up.ends_with(crate::WAY_OUT), "so does giving up: {given_up}");
        assert!(given_up.contains("Bazel is missing."), "with the note: {given_up}");
    }
}
