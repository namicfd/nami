//! Task claims as branches `task/<id>` on the remote (ADR-20261129-1827, amending ADR-0011).
//!
//! A task, or an issue as `issue-<n>`, is claimed while the remote has the branch `task/<id>`.
//! Claiming builds one empty commit, the claim commit, whose message names the task and its
//! holder, on the commit the claim stands on, and pushes it to `task/<id>` with a lease that
//! the branch must not exist yet. Git creates a ref only once, so when two agents claim one task
//! at once exactly one push wins; the other finds the branch taken. Deleting the branch
//! releases the task, and so does GitHub's automatic deletion of a merged PR's branch.
//!
//! What git push prints or returns never decides a claim: after every push the branch is read
//! back, and the claim is ours if and only if the remote's tip is our commit or descends from
//! it. Two sessions of the bot share one identity, and git times are whole seconds, so two
//! claim commits built on one parent in the same second would be the same commit. So every
//! claim commit carries a nonce, which makes "the remote holds our commit" mean "our push
//! landed".
//!
//! Listing the claims, with the types it returns, is `task_model`'s, which taskui shares
//! ([`task_model::claims`]); this module re-exports it and adds claiming and releasing, and the
//! git helpers that the rest of xtask uses.

use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::Path;
use std::process::{self, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

pub use task_model::claims::{Checkout, Claim, ClaimError, Claims, MAIN_REF, PREFIX, list};
use task_model::claims::{Refs, fetch, read_claim, subject};

/// Unique tokens this process has made, for commit nonces: part of each.
static TOKENS_MADE: AtomicU32 = AtomicU32::new(0);

/// The checkout at `root`, with the `git` on `PATH`, for [`list`] and the other git commands
/// of the claims.
#[must_use]
pub fn checkout(root: &Path) -> Checkout<'_> {
    Checkout { git: Path::new("git"), root }
}

/// The branch of task `task` on the remote.
#[must_use]
pub fn branch(task: &str) -> String {
    assert!(!task.is_empty(), "task ids are single path components");
    assert!(!task.contains('/'), "task ids are single path components");
    format!("refs/heads/{PREFIX}{task}")
}

/// The claim commit that [`claim`] builds: `holder`'s claim on `task`, on `parent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClaimCommit<'a> {
    /// The task or issue ID.
    pub task: &'a str,
    /// Who claims it: one paragraph, which the commit's message records.
    pub holder: &'a str,
    /// The commit the claim commit goes on.
    pub parent: &'a str,
    /// Set only for the `git commit-tree` that builds the claim commit: its author, committer
    /// and dates (`GIT_AUTHOR_*`, `GIT_COMMITTER_*`). The CLI passes none, so the commit takes
    /// them from the process; tests pin them to make two claims look alike.
    pub environment: &'a [(&'a str, &'a str)],
}

/// Claims `planned.task` for `planned.holder`: pushes a claim commit on `planned.parent` to the
/// branch `task/<task>`, which must not exist yet. Returns the claim commit.
///
/// # Errors
///
/// Fails if the task is already claimed, or if git fails.
pub fn claim(root: &Path, remote: &str, planned: &ClaimCommit<'_>) -> Result<String, ClaimError> {
    let ClaimCommit { task, holder, parent, environment: commit_environment } = *planned;
    assert!(!holder.trim().is_empty(), "a claim names its holder");
    assert!(!holder.contains("\n\n"), "the holder is one paragraph of the message");
    let reference = branch(task);
    let message = format!("{}\n\n{holder}\n\n{}\n", subject(task), nonce());
    let tree = format!("{parent}^{{tree}}");
    let arguments = ["commit-tree", &tree, "-p", parent, "-m", &message];
    let commit = git(root, &arguments, commit_environment, None)?.trim().to_owned();
    assert!(!commit.is_empty(), "commit-tree prints the new commit");
    // An empty lease: the push only creates the branch, and never moves one that exists.
    let lease = format!("--force-with-lease={reference}:");
    let refspec = format!("{commit}:{reference}");
    let stderr = push(root, &["push", "--porcelain", &lease, remote, &refspec])?;
    let read = read_back(root, remote, &reference, &stderr)?;
    let Some(tip) = read else {
        return Err(ClaimError::Git(format!(
            "git push {remote} {refspec} did not create the branch: {stderr}"
        )));
    };
    if tip == commit || is_ancestor(root, remote, &commit, &tip)? {
        return Ok(commit);
    }
    fetch(checkout(root), remote, Refs::Claims)?;
    Err(ClaimError::AlreadyClaimed(read_claim(checkout(root), task, &tip, None)?.holder))
}

/// Releases the claim on `task`: deletes its branch on the remote, and maybe the local one.
///
/// The branch `task/<task>` goes on the remote if it is still at the tip read just before. The
/// local branch of that name goes too when it is at that same
/// tip, the tip is the claim commit itself, and no worktree has it checked out: it holds no
/// work. Any other local branch is kept. Returns whether the local branch went too.
///
/// # Errors
///
/// Fails if the task is not claimed, or if git fails.
pub fn release(root: &Path, remote: &str, task: &str) -> Result<bool, ClaimError> {
    let reference = branch(task);
    let heads = git(root, &["ls-remote", remote, &reference], &[], None)?;
    let Some(tip) = exact_tip(&heads, &reference) else {
        return Err(ClaimError::NotClaimed);
    };
    let lease = format!("--force-with-lease={reference}:{tip}");
    let refspec = format!(":{reference}");
    let stderr = push(root, &["push", "--porcelain", &lease, remote, &refspec])?;
    if let Some(now) = read_back(root, remote, &reference, &stderr)? {
        return Err(ClaimError::Git(format!(
            "the branch `{reference}` is still on {remote}, at {now}: {stderr}"
        )));
    }
    let local = git(root, &["rev-parse", "--verify", "--quiet", &reference], &[], None);
    let tip_subject = git(root, &["log", "-1", "--format=%s", tip], &[], None);
    let untouched = tip_subject.is_ok_and(|text| text.trim() == subject(task));
    if !(untouched && local.is_ok_and(|local_tip| local_tip.trim() == tip)) {
        return Ok(false);
    }
    // `branch -D` refuses a branch that a worktree has checked out; then it stays.
    let deleted = git(root, &["branch", "--quiet", "-D", &format!("{PREFIX}{task}")], &[], None);
    Ok(deleted.is_ok())
}

/// Runs a git push and returns its stderr, whatever its exit code: what the remote holds
/// afterwards decides, never git's output.
fn push(root: &Path, arguments: &[&str]) -> Result<String, ClaimError> {
    assert_eq!(arguments.first(), Some(&"push"), "only pushes");
    let mut command = git_command(root, arguments, &[]);
    let _: &mut Command = command.stdin(Stdio::null());
    let output = run(command, None)
        .map_err(|error| ClaimError::Git(format!("cannot run git push: {error}")))?;
    Ok(String::from_utf8_lossy(&output.stderr).trim().to_owned())
}

/// The tip of `reference` on the remote after a push, or `None` if it does not exist. If it
/// cannot be read (no network, a dead remote), the error says that the push may have landed.
fn read_back(
    root: &Path,
    remote: &str,
    reference: &str,
    stderr: &str,
) -> Result<Option<String>, ClaimError> {
    let heads = git(root, &["ls-remote", remote, reference], &[], None).map_err(|error| {
        ClaimError::Git(format!(
            "the push may have landed, so the claim may be held, but `{reference}` cannot be \
             read back: {error}. Check with `cargo xtask task status`. git push said: {stderr}"
        ))
    })?;
    let tip = exact_tip(&heads, reference).map(str::to_owned);
    assert!(tip.as_deref().is_none_or(|commit| !commit.is_empty()), "a tip is a commit name");
    Ok(tip)
}

/// Whether `tip`, the remote's tip of a claim branch, is `commit` or descends from it. The
/// nonce makes `commit` unique, so if the branch holds it, it was our push.
fn is_ancestor(root: &Path, remote: &str, commit: &str, tip: &str) -> Result<bool, ClaimError> {
    assert!(!commit.is_empty(), "both commits are named");
    assert!(!tip.is_empty(), "both commits are named");
    if git(root, &["cat-file", "-e", &format!("{tip}^{{commit}}")], &[], None).is_err() {
        fetch(checkout(root), remote, Refs::Claims)?;
    }
    is_ancestor_here(root, commit, tip)
}

/// Whether `ancestor` is `commit` or one of its ancestors, in this checkout.
///
/// # Errors
///
/// Returns the git error if either commit cannot be read.
pub fn is_ancestor_here(root: &Path, ancestor: &str, commit: &str) -> Result<bool, ClaimError> {
    assert!(!ancestor.is_empty(), "both commits are named");
    assert!(!commit.is_empty(), "both commits are named");
    let mut command = git_command(root, &["merge-base", "--is-ancestor", ancestor, commit], &[]);
    let _: &mut Command = command.stdin(Stdio::null());
    let output = run(command, None)
        .map_err(|error| ClaimError::Git(format!("cannot run git merge-base: {error}")))?;
    // Exit 0: an ancestor; exit 1: not one; anything else: git failed.
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(ClaimError::Git(format!(
            "git merge-base --is-ancestor {ancestor} {commit}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}

/// The tip that `git ls-remote` printed for exactly `reference`. It matches patterns by their
/// tail, so `refs/heads/task/x` also lists a branch such as `refs/heads/a/refs/heads/task/x`.
fn exact_tip<'heads>(heads: &'heads str, reference: &str) -> Option<&'heads str> {
    assert!(reference.starts_with("refs/heads/"), "a full branch reference: {reference}");
    let tip = heads.lines().find_map(|line| {
        let (commit, name) = line.split_once('\t')?;
        (name == reference).then_some(commit)
    });
    assert!(tip.is_none_or(|commit| !commit.is_empty()), "a tip is a commit name");
    tip
}

/// A line that sets this commit apart from every other claim, even one built on the same
/// parent by the same identity in the same second.
fn nonce() -> String {
    let nonce = format!("Nonce: {}", unique_token());
    assert!(!nonce.contains('\n'), "the nonce is one line");
    nonce
}

/// A token no other call returns, in this process or another: the process, a per-process count
/// and a random value. Not the clock: whole seconds are what make commits collide, and clippy
/// bans reading it (ADR-0005); the random value already covers what a finer clock would.
fn unique_token() -> String {
    let count = TOKENS_MADE.fetch_add(1, Ordering::Relaxed);
    assert!(count < u32::MAX, "a process makes fewer than 2^32 tokens");
    // A fresh `RandomState` has keys from the operating system's random source.
    let random = RandomState::new().hash_one(count);
    let token = format!("{}-{count}-{random:016x}", process::id());
    let is_plain =
        token.chars().all(|character| character.is_ascii_alphanumeric() || character == '-');
    assert!(is_plain, "a token is safe in a commit message: {token}");
    token
}

/// The git command `git <arguments>` in `root`, with `environment` added.
pub(crate) fn git_command(
    root: &Path,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> Command {
    assert!(!arguments.is_empty(), "git runs a subcommand");
    let mut command = Command::new("git");
    let _: &mut Command = command.args(arguments).current_dir(root);
    let _: &mut Command = command.envs(environment.iter().copied());
    assert_eq!(command.get_envs().count(), environment.len(), "only the given variables");
    command
}

/// Runs git in `root` and returns its stdout, or its stderr as the error.
pub(crate) fn git(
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
fn run(mut command: Command, stdin: Option<&str>) -> io::Result<Output> {
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    if let Some(text) = stdin {
        let mut pipe = child.stdin.take().expect("stdin is piped");
        io::Write::write_all(&mut pipe, text.as_bytes())?;
    }
    child.wait_with_output()
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use super::{ClaimError, branch, git, nonce};

    // Goal: two claim commits of one task on one parent by one identity in one second differ,
    // so neither push can read as the other's. Method: build two in a fresh repository.
    #[test]
    fn claim_commits_are_unique() {
        let root = env::temp_dir().join(format!("nami-claim-unique-{}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("a stale temporary directory is removable");
        }
        fs::create_dir_all(&root).expect("temporary directory is writable");
        let _: String = git(&root, &["init", "--quiet"], &[], None).expect("git init works");
        let bot = [
            ("GIT_AUTHOR_NAME", "nami-agent[bot]"),
            ("GIT_AUTHOR_EMAIL", "bot@example.invalid"),
            ("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z"),
            ("GIT_COMMITTER_NAME", "nami-agent[bot]"),
            ("GIT_COMMITTER_EMAIL", "bot@example.invalid"),
            ("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z"),
        ];
        let tree = git(&root, &["mktree"], &[], Some("")).expect("an empty tree");
        let build = || {
            let message = format!("Claim t\n\nagent: bot\n\n{}\n", nonce());
            let arguments = ["commit-tree", tree.trim(), "-m", &message];
            git(&root, &arguments, &bot, None).expect("the commit builds")
        };
        assert_ne!(build(), build(), "two claims on one parent differ");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    // Goal: claim errors read as the CLI prints them, and a task's branch is `task/<id>`.
    #[test]
    fn errors_display_and_branches_are_named() {
        assert_eq!(
            ClaimError::AlreadyClaimed("agent: x".to_owned()).to_string(),
            "already claimed: agent: x"
        );
        assert_eq!(ClaimError::NotClaimed.to_string(), "not claimed");
        assert_eq!(ClaimError::Git("boom".to_owned()).to_string(), "git failed: boom");
        assert_eq!(branch("a-1"), "refs/heads/task/a-1");
    }
}
