//! `cargo xtask deny`: cargo-deny's bans, licenses and sources checks, offline (ADR-0001).
//!
//! These three enforce ADR-0001's allow-list and need no advisory database, so the command runs
//! them with `--offline` and downloads nothing. The advisories check is dropped
//! (ADR-20261204-1031): vulnerability alerts come from GitHub's Dependabot alerts on
//! `Cargo.lock`, which gate nothing.

use std::env;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, ExitCode};

/// The checks that run: every one of cargo-deny's checks but `advisories`.
pub const CHECKS: [&str; 3] = ["bans", "licenses", "sources"];

/// The arguments that run [`CHECKS`] with no network. `--locked` keeps `Cargo.lock` unchanged, as
/// on every cargo command (ADR-0001).
#[must_use]
pub fn arguments() -> Vec<&'static str> {
    let mut arguments = vec!["deny", "--locked", "--offline", "check"];
    arguments.extend(CHECKS);
    assert!(arguments.contains(&"--offline"), "the checks never download");
    assert!(!arguments.contains(&"advisories"), "the advisories check is dropped");
    arguments
}

/// The cargo that runs this command (`$CARGO`), or `cargo` on the `PATH`.
#[must_use]
pub fn cargo_program() -> OsString {
    let program = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    assert!(!program.is_empty(), "a cargo to run");
    program
}

/// Runs [`CHECKS`] offline with `program` in the workspace `root`.
pub fn run(root: &Path, program: &OsStr) -> ExitCode {
    assert!(root.join("deny.toml").is_file(), "{} holds deny.toml", root.display());
    let status = Command::new(program).args(arguments()).current_dir(root).status();
    match status {
        Ok(finished) if finished.success() => ExitCode::SUCCESS,
        Ok(_) => {
            eprintln!("deny: the checks failed; see cargo-deny's report above");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("deny: cannot run `cargo deny`: {error}; is cargo-deny installed?");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::process::ExitCode;

    use super::{CHECKS, arguments, run};
    use crate::tidy::scratch::Scratch;

    // Goal: the command runs exactly bans, licenses and sources, offline and locked, and never
    // the advisories check, which would need a database.
    #[test]
    fn the_checks_are_offline_and_leave_out_advisories() {
        assert_eq!(
            arguments(),
            ["deny", "--locked", "--offline", "check", "bans", "licenses", "sources"]
        );
        assert_eq!(CHECKS.len(), 3, "every check of cargo-deny 0.22 but advisories");
    }

    // Goal: a cargo that cannot be started, and one that fails, both fail the command.
    #[test]
    fn failures_fail_the_command() {
        let scratch = Scratch::new("deny-failures");
        scratch.write("deny.toml", "");
        let missing = run(scratch.root(), OsStr::new("/nonexistent/cargo"));
        assert_eq!(format!("{missing:?}"), format!("{:?}", ExitCode::FAILURE));
        let failing = run(scratch.root(), OsStr::new("false"));
        assert_eq!(format!("{failing:?}"), format!("{:?}", ExitCode::FAILURE));
        let passing = run(scratch.root(), OsStr::new("true"));
        assert_eq!(format!("{passing:?}"), format!("{:?}", ExitCode::SUCCESS));
    }
}
