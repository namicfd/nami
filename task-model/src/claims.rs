//! Task claims as branches `task/<id>` on the remote (ADR-20261129-1827, amending ADR-0011):
//! listing them.
//!
//! A task, or an issue as `issue-<n>`, is claimed while the remote has the branch `task/<id>`.
//! Claiming builds one empty commit, the claim commit, whose message names the task and its
//! holder, on the commit the claim stands on; `cargo xtask task claim` builds and pushes it
//! (`xtask/src/task/claims.rs`). Here the claims are read back: [`list`] reads every claim
//! branch on the remote, with its holder and time from its claim commit.
//!
//! It runs git, so its tests are xtask's (`xtask/tests/task_claims.rs`), which get the pinned
//! git under Bazel; this package's own tests run with an empty `PATH`.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::{fmt, io};

/// The prefix of a claim branch: `task/<id>`.
pub const PREFIX: &str = "task/";

/// Where the remote's claim branches are fetched, as `refs/nami/tasks/<id>`.
const LOCAL_PREFIX: &str = "refs/nami/tasks/";

/// Where the remote's `main` is fetched.
pub const MAIN_REF: &str = "refs/nami/main";

/// How many commits below a branch's tip the claim commit is looked for.
const SEARCH_DEPTH: u32 = 1000;

/// The subject of the claim commit of `task`.
#[must_use]
pub fn subject(task: &str) -> String {
    assert!(!task.is_empty(), "a claim names its task");
    format!("Claim {task}")
}

/// One claimed task: a branch `task/<id>` on the remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// The claimed task, or issue as `issue-<n>`.
    pub task: String,
    /// Who holds it, from the claim commit's message; a note when the branch has none.
    pub holder: String,
    /// When it was claimed: the claim commit's committer time, in strict ISO 8601. Without a
    /// claim commit, the tip's.
    pub claimed_at: String,
    /// The same time as git describes it relative to now ("2 hours ago"), for people.
    pub age: String,
    /// The branch's tip on the remote.
    pub tip: String,
}

/// Why a claim or release did not happen, or the claims could not be listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimError {
    /// Someone else holds the task.
    AlreadyClaimed(String),
    /// Releasing a task that nobody holds.
    NotClaimed,
    /// A git command failed.
    Git(String),
}

impl fmt::Display for ClaimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyClaimed(holder) => write!(f, "already claimed: {holder}"),
            Self::NotClaimed => write!(f, "not claimed"),
            Self::Git(message) => write!(f, "git failed: {message}"),
        }
    }
}

/// The remote's claims and its `main`, as one `git ls-remote` saw them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claims {
    /// One claim per branch `task/<id>`, sorted by task.
    pub claims: Vec<Claim>,
    /// The tip of the remote's `main`, fetched into [`MAIN_REF`]; `None` if it has none.
    pub main: Option<String>,
}

/// The `(task, tip)` of each claim branch, and the tip of `main`, as `git ls-remote` lists them.
type Heads = (Vec<(String, String)>, Option<String>);

/// The task IDs and tips of the remote's claim branches, and the tip of its `main`, from one
/// `git ls-remote`. Branches below `task/` whose name is no single path component are left
/// out: no claim makes them.
fn remote_heads(root: &Path, remote: &str) -> Result<Heads, ClaimError> {
    let pattern = format!("refs/heads/{PREFIX}*");
    let heads = git(root, &["ls-remote", remote, &pattern, "refs/heads/main"], &[], None)?;
    let mut tips = Vec::new();
    let mut main = None;
    for line in heads.lines() {
        let Some((tip, reference)) = line.split_once('\t') else {
            continue;
        };
        if reference == "refs/heads/main" {
            main = Some(tip.to_owned());
        }
        let named =
            reference.strip_prefix("refs/heads/").and_then(|rest| rest.strip_prefix(PREFIX));
        if let Some(task) = named.filter(|name| !name.is_empty() && !name.contains('/')) {
            tips.push((task.to_owned(), tip.to_owned()));
        }
    }
    assert!(tips.len() <= heads.lines().count(), "at most one tip per listed branch");
    Ok((tips, main))
}

/// Fetches the remote's claim branches, and its `main` into [`MAIN_REF`] when `refs` is
/// [`Refs::ClaimsAndMain`], so that their commits can be read here.
///
/// # Errors
///
/// Returns the git error if the remote cannot be reached.
pub fn fetch(root: &Path, remote: &str, refs: Refs) -> Result<(), ClaimError> {
    let tasks = format!("+refs/heads/{PREFIX}*:{LOCAL_PREFIX}*");
    let main = format!("+refs/heads/main:{MAIN_REF}");
    let mut arguments = vec!["fetch", "--quiet", "--no-tags", "--prune", remote, &tasks];
    if refs == Refs::ClaimsAndMain {
        arguments.push(&main);
    }
    let _: String = git(root, &arguments, &[], None)?;
    assert!(arguments.len() >= 6, "the claim branches are always fetched");
    Ok(())
}

/// Every claim on the remote: one per claim branch, with its holder and time from the claim
/// commit, and the remote's `main`. Fetches them first.
///
/// # Errors
///
/// Returns the git error if the remote cannot be reached or a commit cannot be read.
pub fn list(root: &Path, remote: &str) -> Result<Claims, ClaimError> {
    let (tips, main) = remote_heads(root, remote)?;
    fetch(root, remote, if main.is_some() { Refs::ClaimsAndMain } else { Refs::Claims })?;
    let mut claims = Vec::with_capacity(tips.len());
    for (task, tip) in tips {
        claims.push(read_claim(root, &task, &tip, main.as_deref())?);
    }
    claims.sort_by(|left, right| left.task.cmp(&right.task));
    let sorted =
        claims.windows(2).all(|pair| matches!(pair, [left, right] if left.task < right.task));
    assert!(sorted, "one claim per task");
    Ok(Claims { claims, main })
}

/// The claim that the branch of `task` at `tip` records: the oldest commit below `tip`, and not
/// on `main` when it is known, whose subject is `Claim <task>`; or the tip itself when there is
/// none.
///
/// # Errors
///
/// Returns the git error if a commit cannot be read.
pub fn read_claim(
    root: &Path,
    task: &str,
    tip: &str,
    main: Option<&str>,
) -> Result<Claim, ClaimError> {
    let depth = format!("--max-count={SEARCH_DEPTH}");
    let mut owned = vec!["log".to_owned(), depth, "--format=%x1e%cI%x1f%cr%x1f%B".to_owned()];
    owned.push(tip.to_owned());
    owned.extend(main.map(|main_tip| format!("^{main_tip}")));
    let arguments: Vec<&str> = owned.iter().map(String::as_str).collect();
    let log = git(root, &arguments, &[], None)?;
    let wanted = subject(task);
    let found = log.split('\x1e').filter(|record| !record.is_empty()).rev().find_map(|record| {
        let mut fields = record.splitn(3, '\x1f');
        let (time, age, message) = (fields.next()?, fields.next()?, fields.next()?);
        let mut paragraphs = message.split("\n\n");
        (paragraphs.next()?.trim() == wanted).then(|| {
            let holder = paragraphs.next().unwrap_or_default().trim().to_owned();
            (time.to_owned(), age.to_owned(), holder)
        })
    });
    let (claimed_at, age, holder) = if let Some(record) = found {
        record
    } else {
        let line = git(root, &["log", "-1", "--format=%cI%x1f%cr", tip], &[], None)?;
        let (time, age) = line.trim().split_once('\x1f').unwrap_or((line.trim(), ""));
        let note = "unknown: the branch has no claim commit".to_owned();
        (time.to_owned(), age.to_owned(), note)
    };
    assert!(!claimed_at.is_empty(), "every commit has a committer time");
    Ok(Claim { task: task.to_owned(), holder, claimed_at, age, tip: tip.to_owned() })
}

/// The claim branches that [`fetch`] fetches, with or without the remote's `main`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refs {
    /// Only the claim branches.
    Claims,
    /// The claim branches and the remote's `main`.
    ClaimsAndMain,
}

/// The git command `git <arguments>` in `root`, with `environment` added.
#[must_use]
pub fn git_command(root: &Path, arguments: &[&str], environment: &[(&str, &str)]) -> Command {
    assert!(!arguments.is_empty(), "git runs a subcommand");
    let mut command = Command::new("git");
    let _: &mut Command = command.args(arguments).current_dir(root);
    let _: &mut Command = command.envs(environment.iter().copied());
    assert_eq!(command.get_envs().count(), environment.len(), "only the given variables");
    command
}

/// Runs git in `root` and returns its stdout, or its stderr as the error.
///
/// # Errors
///
/// Returns [`ClaimError::Git`] if git cannot run, fails, or prints invalid UTF-8.
pub fn git(
    root: &Path,
    arguments: &[&str],
    environment: &[(&str, &str)],
    stdin: Option<&str>,
) -> Result<String, ClaimError> {
    let mut command = git_command(root, arguments, environment);
    let _: &mut Command =
        command.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let output = run(command, stdin).map_err(|error| ClaimError::Git(error.to_string()))?;
    if output.status.success() {
        return String::from_utf8(output.stdout)
            .map_err(|_| ClaimError::Git("git printed invalid UTF-8".to_owned()));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(ClaimError::Git(format!("git {}: {}", arguments.join(" "), stderr.trim())))
}

/// Runs `command` with its output captured, writing `stdin` to it first if given.
///
/// # Errors
///
/// Returns the error if the command cannot start, or `stdin` cannot be written to it.
///
/// # Panics
///
/// Panics if `stdin` is given but the command's stdin is not piped.
pub fn run(mut command: Command, stdin: Option<&str>) -> io::Result<Output> {
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    if let Some(text) = stdin {
        let mut pipe = child.stdin.take().expect("stdin is piped");
        io::Write::write_all(&mut pipe, text.as_bytes())?;
    }
    child.wait_with_output()
}

#[cfg(test)]
mod tests {
    use super::{ClaimError, subject};

    // Goal: claim errors read as the CLI prints them, and a claim commit's subject names its
    // task.
    #[test]
    fn errors_display_and_subjects_name_the_task() {
        assert_eq!(
            ClaimError::AlreadyClaimed("agent: x".to_owned()).to_string(),
            "already claimed: agent: x"
        );
        assert_eq!(ClaimError::NotClaimed.to_string(), "not claimed");
        assert_eq!(ClaimError::Git("boom".to_owned()).to_string(), "git failed: boom");
        assert_eq!(subject("a-1"), "Claim a-1");
    }
}
