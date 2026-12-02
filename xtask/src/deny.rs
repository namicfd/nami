//! `cargo xtask deny`: cargo-deny's four checks (licenses, advisories, bans and sources) against
//! a freshly downloaded advisory database (ADR-0001).
//!
//! `cargo deny check` downloads the database itself on every run, so a transient network
//! failure fails the check. This command splits that step out: it runs `cargo deny fetch db`,
//! which downloads only the database, and retries it when the download fails (ADR-20261202-1842).
//! Then `cargo deny --offline check` runs the four checks against that database. When every
//! download fails, the command fails: it never checks against a stale database on disk.

use std::ffi::OsString;
use std::path::Path;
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

/// What to do after try `attempt` (one-based) of the download, which succeeded or failed with
/// `stderr`.
///
/// # Panics
///
/// Panics if `attempt` is not between 1 and `ATTEMPTS`.
#[must_use]
pub fn next_step(attempt: u32, succeeded: bool, stderr: &str) -> Step {
    assert!((1..=ATTEMPTS).contains(&attempt), "attempt {attempt} is within 1..={ATTEMPTS}");
    let step = if succeeded {
        Step::Check
    } else if !stderr.contains(DOWNLOAD_FAILED) {
        Step::Fail("`cargo deny fetch db` failed, and not in its download: not retried")
    } else if attempt == ATTEMPTS {
        Step::Fail("the RustSec advisory database was unreachable on every attempt")
    } else {
        Step::Retry(Duration::from_secs(BACKOFF_STEP_SECONDS * u64::from(attempt)))
    };
    assert!(
        succeeded == (step == Step::Check),
        "only a successful download leads to the checks: {step:?}"
    );
    step
}

/// Downloads the advisory database, then runs the four checks offline, in `root`.
pub fn run(root: &Path) -> ExitCode {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    assert!(root.join("deny.toml").is_file(), "{} holds deny.toml", root.display());
    if let Err(error) = fetch(&cargo, root) {
        eprintln!("deny: {error}; see cargo-deny's errors above. Nothing was checked.");
        return ExitCode::FAILURE;
    }
    let outcome = Command::new(&cargo)
        .args(["deny", "--locked", "--offline", "check"])
        .current_dir(root)
        .status();
    match outcome {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("deny: cannot run `cargo deny check`: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs `cargo deny fetch db` until it succeeds, `next_step` gives up, or `ATTEMPTS` runs fail.
fn fetch(cargo: &OsString, root: &Path) -> Result<(), String> {
    assert!(!cargo.is_empty(), "a cargo to run");
    assert!(root.is_dir(), "{} is a directory", root.display());
    for attempt in 1..=ATTEMPTS {
        let output = Command::new(cargo)
            .args(["deny", "--locked", "fetch", "db"])
            .current_dir(root)
            .stdout(Stdio::inherit())
            .output()
            .map_err(|error| {
                format!("cannot run `cargo deny fetch db`: {error}; is cargo-deny installed?")
            })?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprint!("{stderr}");
        match next_step(attempt, output.status.success(), &stderr) {
            Step::Check => return Ok(()),
            Step::Fail(reason) => return Err(format!("{reason} (attempt {attempt}/{ATTEMPTS})")),
            Step::Retry(wait) => {
                eprintln!("deny: download {attempt}/{ATTEMPTS} failed; retrying in {wait:?}");
                thread::sleep(wait);
            }
        }
    }
    // `next_step` fails the last attempt, so the loop always returns. Fail closed regardless.
    Err(format!("no download succeeded in {ATTEMPTS} attempts"))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{ATTEMPTS, DOWNLOAD_FAILED, Step, next_step};

    /// What cargo-deny 0.22.1 printed when the download could not connect.
    const REFUSED: &str = "[ERROR] failed to fetch database: failed to fetch advisory database \
                           https://github.com/RustSec/advisory-db with cli: failed to fetch \
                           latest changes";

    // Goal: a successful download goes on to the checks, whichever attempt it was.
    #[test]
    fn a_download_leads_to_the_checks() {
        for attempt in 1..=ATTEMPTS {
            assert_eq!(next_step(attempt, true, ""), Step::Check, "attempt {attempt}");
        }
        assert!(REFUSED.contains(DOWNLOAD_FAILED), "the sample is a download failure");
    }

    // Goal: a failed download waits 10 s, then 20 s, then gives up: three attempts in all,
    // and never the checks.
    #[test]
    fn a_failed_download_backs_off_then_fails() {
        assert_eq!(next_step(1, false, REFUSED), Step::Retry(Duration::from_secs(10)));
        assert_eq!(next_step(2, false, REFUSED), Step::Retry(Duration::from_secs(20)));
        assert!(matches!(next_step(ATTEMPTS, false, REFUSED), Step::Fail(_)), "the last one");
        assert_eq!(ATTEMPTS, 3, "ADR-20261202-1842 allows three attempts");
    }

    // Goal: a failure that is not the download, such as a bad deny.toml, fails at once.
    #[test]
    fn another_failure_is_not_retried() {
        let bad_config = "[ERROR] failed to deserialize config from 'deny.toml'";
        for attempt in 1..=ATTEMPTS {
            let step = next_step(attempt, false, bad_config);
            assert!(matches!(step, Step::Fail(_)), "attempt {attempt}: {step:?}");
        }
        assert!(matches!(next_step(1, false, ""), Step::Fail(_)), "no output at all");
    }

    // Goal: an attempt outside 1..=ATTEMPTS is a programmer error.
    #[test]
    #[should_panic(expected = "within 1..=3")]
    fn an_attempt_past_the_limit_panics() {
        let step = next_step(ATTEMPTS + 1, false, REFUSED);
        assert!(matches!(step, Step::Fail(_)), "unreachable: next_step panicked: {step:?}");
    }
}
