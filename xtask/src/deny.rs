//! `cargo xtask deny`: cargo-deny's four checks (licenses, advisories, bans and sources) against
//! a freshly downloaded advisory database (ADR-0001).
//!
//! `cargo deny check` downloads the database itself on every run, so a transient network
//! failure fails the check. This command splits that step out: it runs `cargo deny fetch db`,
//! which downloads only the database, and retries it when the download fails (ADR-20261202-1842).
//! Then `cargo deny --offline check` runs the four checks against that database. When every
//! download fails, the command fails: it never checks against a stale database on disk.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;
use std::{env, thread};

/// How many times the download is tried, the first try included (ADR-20261202-1842).
const ATTEMPTS: u32 = 3;

/// The wait after the first failed download. Each later wait grows by the same step: 10 s, 20 s.
const BACKOFF_STEP_SECONDS: u64 = 10;

/// What cargo-deny 0.22 prints when the download itself fails. Any other failure of
/// `cargo deny fetch db`, such as an unreadable `deny.toml`, is not retried.
const DOWNLOAD_FAILED: &str = "failed to fetch advisory database";

/// The arguments that download the advisory database, and only it. `--locked` keeps
/// `Cargo.lock` unchanged, as on every cargo command (ADR-0001).
const FETCH: [&str; 4] = ["deny", "--locked", "fetch", "db"];

/// The arguments that run the four checks against the database on disk, with no network.
const CHECK: [&str; 4] = ["deny", "--locked", "--offline", "check"];

/// What to do after one run of `cargo deny fetch db`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The database is on disk and fresh: run the checks.
    Check,
    /// The download failed: wait this long, then try again.
    Retry(Duration),
    /// Give up, with this reason. Nothing is checked.
    Fail(&'static str),
}

/// What to do after try `attempt` (one-based) of the download, which ended in `outcome`.
///
/// # Panics
///
/// Panics if `attempt` is not between 1 and `ATTEMPTS`.
#[must_use]
pub fn next_step(attempt: u32, outcome: &Outcome) -> Step {
    let Outcome { succeeded, stderr } = outcome;
    assert!((1..=ATTEMPTS).contains(&attempt), "attempt {attempt} is within 1..={ATTEMPTS}");
    if *succeeded {
        Step::Check
    } else if !stderr.contains(DOWNLOAD_FAILED) {
        Step::Fail("`cargo deny fetch db` failed, and not in its download: not retried")
    } else if attempt == ATTEMPTS {
        Step::Fail("the RustSec advisory database was unreachable on every attempt")
    } else {
        Step::Retry(Duration::from_secs(BACKOFF_STEP_SECONDS * u64::from(attempt)))
    }
}

/// How one cargo command ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Whether it exited with success.
    pub succeeded: bool,
    /// What it printed on stderr, which the runner has also passed on to this process's stderr.
    pub stderr: String,
}

/// Runs cargo commands: the real cargo, or a test's script of outcomes.
pub trait Runner {
    /// Runs cargo with `arguments`.
    ///
    /// # Errors
    ///
    /// Returns why cargo could not be started.
    fn run(&mut self, arguments: &[&str]) -> Result<Outcome, String>;
}

/// The real cargo, `program`, run in the workspace `root`.
#[derive(Debug)]
pub struct SystemCargo {
    /// The cargo to run: `$CARGO`, or `cargo` on the `PATH`.
    pub program: OsString,
    /// The directory the commands run in.
    pub root: PathBuf,
}

impl Runner for SystemCargo {
    fn run(&mut self, arguments: &[&str]) -> Result<Outcome, String> {
        assert!(!arguments.is_empty(), "a cargo command has a subcommand");
        assert!(self.root.is_dir(), "{} is a directory", self.root.display());
        let output = Command::new(&self.program)
            .args(arguments)
            .current_dir(&self.root)
            .stdout(Stdio::inherit())
            .output()
            .map_err(|error| format!("cannot run `cargo {}`: {error}", arguments.join(" ")))?;
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        eprint!("{stderr}");
        Ok(Outcome { succeeded: output.status.success(), stderr })
    }
}

/// The cargo that runs this command (`$CARGO`), or `cargo` on the `PATH`.
#[must_use]
pub fn cargo_program() -> OsString {
    let program = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    assert!(!program.is_empty(), "a cargo to run");
    program
}

/// Downloads the advisory database, then runs the four checks offline, with `program` in
/// `root`.
pub fn run(root: &Path, program: OsString) -> ExitCode {
    assert!(root.join("deny.toml").is_file(), "{} holds deny.toml", root.display());
    let mut cargo = SystemCargo { program, root: root.to_path_buf() };
    match deny(&mut cargo, &mut thread::sleep) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("deny: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Downloads the advisory database with `cargo`, calling `sleep` between tries, then runs the
/// four checks offline.
///
/// # Errors
///
/// Returns why the download or the checks failed, or why cargo could not be started.
pub fn deny<R: Runner, S: FnMut(Duration)>(cargo: &mut R, sleep: &mut S) -> Result<(), String> {
    fetch(cargo, sleep)?;
    let outcome = cargo.run(&CHECK)?;
    assert!(CHECK.contains(&"--offline"), "the checks never download");
    if outcome.succeeded {
        Ok(())
    } else {
        Err("the checks failed; see cargo-deny's report above".to_owned())
    }
}

/// Runs `cargo deny fetch db` until it succeeds, `next_step` gives up, or `ATTEMPTS` runs fail.
fn fetch<R: Runner, S: FnMut(Duration)>(cargo: &mut R, sleep: &mut S) -> Result<(), String> {
    assert!(FETCH.contains(&"--locked"), "the download keeps Cargo.lock unchanged");
    for attempt in 1..=ATTEMPTS {
        let outcome = cargo
            .run(&FETCH)
            .map_err(|error| format!("{error}; is cargo-deny installed? Nothing was checked."))?;
        match next_step(attempt, &outcome) {
            Step::Check => return Ok(()),
            Step::Fail(reason) => {
                return Err(format!(
                    "{reason} (attempt {attempt}/{ATTEMPTS}); see cargo-deny's errors above. \
                     Nothing was checked."
                ));
            }
            Step::Retry(wait) => {
                eprintln!("deny: download {attempt}/{ATTEMPTS} failed; retrying in {wait:?}");
                assert!(!wait.is_zero(), "a retry waits");
                sleep(wait);
            }
        }
    }
    // `next_step` fails the last attempt, so the loop always returns. Fail closed regardless.
    Err(format!("no download succeeded in {ATTEMPTS} attempts. Nothing was checked."))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::process::ExitCode;
    use std::time::Duration;

    use super::{
        ATTEMPTS, DOWNLOAD_FAILED, Outcome, Runner, Step, SystemCargo, cargo_program, deny,
        next_step, run,
    };
    use crate::tidy::scratch::Scratch;

    /// What cargo-deny 0.22.1 printed when the download could not connect.
    const REFUSED: &str = "[ERROR] failed to fetch database: failed to fetch advisory database \
                           https://github.com/RustSec/advisory-db with cli: failed to fetch \
                           latest changes";

    /// The hint that cargo-deny printed errors, which only a run of cargo-deny earns.
    const ERRORS_ABOVE: &str = "see cargo-deny's errors above";

    /// The download command, `--locked` included, as the runner receives it.
    const FETCH_LINE: &str = "cargo deny --locked fetch db";

    /// The check command, `--locked` and `--offline` included, as the runner receives it.
    const CHECK_LINE: &str = "cargo deny --locked --offline check";

    /// A runner that plays `outcomes` in order and records every command it is given.
    struct Scripted {
        outcomes: Vec<Result<Outcome, String>>,
        commands: Vec<String>,
    }

    impl Runner for Scripted {
        fn run(&mut self, arguments: &[&str]) -> Result<Outcome, String> {
            assert!(!self.outcomes.is_empty(), "no outcome left for `{}`", arguments.join(" "));
            self.commands.push(format!("cargo {}", arguments.join(" ")));
            self.outcomes.remove(0)
        }
    }

    /// What `deny` did with a scripted cargo: its result, the commands and the waits.
    struct Played {
        result: Result<(), String>,
        commands: Vec<String>,
        waits: Vec<Duration>,
    }

    /// Runs `deny` against `outcomes`, which must all be used.
    fn play(outcomes: Vec<Result<Outcome, String>>) -> Played {
        let mut cargo = Scripted { outcomes, commands: Vec::new() };
        let mut waits = Vec::new();
        let result = deny(&mut cargo, &mut |wait| waits.push(wait));
        assert!(cargo.outcomes.is_empty(), "unused outcomes: {:?}", cargo.outcomes);
        Played { result, commands: cargo.commands, waits }
    }

    /// The outcome of a cargo that succeeded and printed nothing on stderr.
    fn success() -> Outcome {
        Outcome { succeeded: true, stderr: String::new() }
    }

    /// The outcome of a cargo that failed and printed `stderr`.
    fn failure(stderr: &str) -> Outcome {
        Outcome { succeeded: false, stderr: stderr.to_owned() }
    }

    // Goal: a successful download goes on to the checks, whichever attempt it was.
    #[test]
    fn a_download_leads_to_the_checks() {
        for attempt in 1..=ATTEMPTS {
            assert_eq!(next_step(attempt, &success()), Step::Check, "attempt {attempt}");
        }
        assert!(REFUSED.contains(DOWNLOAD_FAILED), "the sample is a download failure");
    }

    // Goal: a failed download waits 10 s, then 20 s, then gives up: three attempts in all,
    // and never the checks.
    #[test]
    fn a_failed_download_backs_off_then_fails() {
        assert_eq!(next_step(1, &failure(REFUSED)), Step::Retry(Duration::from_secs(10)));
        assert_eq!(next_step(2, &failure(REFUSED)), Step::Retry(Duration::from_secs(20)));
        assert!(matches!(next_step(ATTEMPTS, &failure(REFUSED)), Step::Fail(_)), "the last one");
        assert_eq!(ATTEMPTS, 3, "ADR-20261202-1842 allows three attempts");
    }

    // Goal: a failure that is not the download, such as a bad deny.toml, fails at once.
    #[test]
    fn another_failure_is_not_retried() {
        let bad_config = "[ERROR] failed to deserialize config from 'deny.toml'";
        for attempt in 1..=ATTEMPTS {
            let step = next_step(attempt, &failure(bad_config));
            assert!(matches!(step, Step::Fail(_)), "attempt {attempt}: {step:?}");
        }
        assert!(matches!(next_step(1, &failure("")), Step::Fail(_)), "no output at all");
    }

    // Goal: an attempt outside 1..=ATTEMPTS is a programmer error.
    #[test]
    #[should_panic(expected = "within 1..=3")]
    fn an_attempt_past_the_limit_panics() {
        let step = next_step(ATTEMPTS + 1, &failure(REFUSED));
        assert!(matches!(step, Step::Fail(_)), "unreachable: next_step panicked: {step:?}");
    }

    // Goal: two failed downloads are retried after 10 s and 20 s, the third try succeeds, and
    // only then do the checks run, offline. The exact commands, `--locked` included, are pinned.
    #[test]
    fn the_checks_run_after_a_retried_download() {
        let refused = Ok(failure(REFUSED));
        let passed = Ok(success());
        let played = play(vec![refused.clone(), refused, passed.clone(), passed]);
        assert_eq!(played.result, Ok(()), "a late download still checks");
        assert_eq!(played.commands, [FETCH_LINE, FETCH_LINE, FETCH_LINE, CHECK_LINE]);
        let backoff = [Duration::from_secs(10), Duration::from_secs(20)];
        assert_eq!(played.waits, backoff, "a wait after each failed try");
    }

    // Goal: three failed downloads fail closed: no fourth try and no check, and the message
    // points to cargo-deny's errors.
    #[test]
    fn three_failed_downloads_check_nothing() {
        let played = play(vec![Ok(failure(REFUSED)); 3]);
        let error = played.result.expect_err("no database, no check");
        assert_eq!(played.commands, [FETCH_LINE; 3], "three tries, then nothing");
        assert_eq!(played.waits.len(), 2, "a wait between tries only");
        assert!(error.contains("(attempt 3/3)") && error.contains(ERRORS_ABOVE), "{error}");
    }

    // Goal: a cargo that cannot start is not retried, and the message does not point to
    // errors that cargo-deny never printed.
    #[test]
    fn a_cargo_that_cannot_start_fails_at_once() {
        let played = play(vec![Err("cannot run `cargo deny`: not found".to_owned())]);
        let error = played.result.expect_err("nothing ran");
        assert_eq!(played.commands, [FETCH_LINE], "one try");
        assert!(error.contains("is cargo-deny installed?"), "{error}");
        assert!(!error.contains(ERRORS_ABOVE), "cargo-deny printed nothing: {error}");
    }

    // Goal: a failure other than the download, and a failed check, end the command.
    #[test]
    fn other_failures_end_the_command() {
        let bad_config = play(vec![Ok(failure("[ERROR] failed to parse config"))]);
        let error = bad_config.result.expect_err("a bad config fails");
        assert_eq!(bad_config.commands, [FETCH_LINE], "not retried");
        assert!(error.contains(ERRORS_ABOVE) && bad_config.waits.is_empty(), "{error}");
        let failing = play(vec![Ok(success()), Ok(failure("error[banned]"))]);
        let checks = failing.result.expect_err("a failed check fails");
        assert_eq!(failing.commands, [FETCH_LINE, CHECK_LINE], "checked once");
        assert!(checks.contains("the checks failed"), "{checks}");
    }

    // Goal: the real runner reports success, failure and stderr, and a program that cannot
    // start is an error.
    #[test]
    fn the_system_runner_reports_what_ran() {
        let scratch = Scratch::new("deny-system-runner");
        let mut shell = SystemCargo { program: "sh".into(), root: scratch.root().to_path_buf() };
        let failed = shell.run(&["-c", "echo boom >&2; exit 3"]).expect("sh starts");
        assert_eq!(failed, failure("boom\n"), "a failure and its stderr");
        let passed = shell.run(&["-c", "true"]).expect("sh starts");
        assert_eq!(passed, success(), "a success");
        let missing = scratch.root().join("no-such-cargo").into_os_string();
        let mut absent = SystemCargo { program: missing, root: scratch.root().to_path_buf() };
        let error = absent.run(&["deny"]).expect_err("nothing to start");
        assert!(error.starts_with("cannot run `cargo deny`"), "{error}");
    }

    // Goal: `run` maps the outcome to the exit code, end to end with real programs: `true`
    // stands for a cargo whose download and checks pass, `false` for one whose download fails.
    #[test]
    fn run_exits_with_the_outcome() {
        let scratch = Scratch::new("deny-run");
        scratch.write("deny.toml", "");
        let passed = run(scratch.root(), OsString::from("true"));
        assert_eq!(passed, ExitCode::SUCCESS, "everything passed");
        let failed = run(scratch.root(), OsString::from("false"));
        assert_eq!(failed, ExitCode::FAILURE, "the download failed");
        assert!(!cargo_program().is_empty(), "a cargo to run");
    }
}
