//! Task claims as branches `task/<id>` on the remote (ADR-20261129-1827, amending ADR-0011):
//! listing them.
//!
//! A task, or an issue as `issue-<n>`, is claimed while the remote has the branch `task/<id>`.
//! Claiming builds one empty commit, the claim commit, whose message names the task and its
//! holder, on the commit the claim stands on; `cargo xtask task claim` builds and pushes it
//! (`xtask/src/task/claims.rs`). Here the claims are read back: [`list`] reads every claim
//! branch on the remote, with its holder and time from its claim commit.
//!
//! Each git command's arguments, and the reading of what it prints, are functions of their own
//! that run no program. What runs git takes the git program in a [`Checkout`]: xtask passes
//! the `git` on `PATH`, and is tested with it (`xtask/tests/task_claims.rs`), which gets the
//! pinned git under Bazel; this package's own tests, which run with an empty `PATH`, pass a
//! stand-in for git by its path (`tests/claims_git.rs`).

use std::fmt;
use std::path::Path;
use std::process::{Command, Stdio};

/// The prefix of a claim branch: `task/<id>`.
pub const PREFIX: &str = "task/";

/// Where the remote's claim branches are fetched, as `refs/nami/tasks/<id>`.
const LOCAL_PREFIX: &str = "refs/nami/tasks/";

/// Where the remote's `main` is fetched.
pub const MAIN_REF: &str = "refs/nami/main";

/// How many commits below a branch's tip the claim commit is looked for.
const SEARCH_DEPTH: u32 = 1000;

/// A checkout, and the git program that runs there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkout<'path> {
    /// The git program: a name that `PATH` finds, such as `git`, or a path.
    pub git: &'path Path,
    /// The checkout's root, where git runs.
    pub root: &'path Path,
}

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

/// The `git ls-remote` that lists the claim branches of `remote` and its `main`.
fn heads_arguments(remote: &str) -> Vec<String> {
    vec![
        "ls-remote".to_owned(),
        remote.to_owned(),
        format!("refs/heads/{PREFIX}*"),
        "refs/heads/main".to_owned(),
    ]
}

/// The task IDs and tips of the claim branches, and the tip of `main`, in what `git ls-remote`
/// printed. Branches below `task/` whose name is no single path component are left out: no
/// claim makes them.
fn heads_listed(listing: &str) -> Heads {
    let mut tips = Vec::new();
    let mut main = None;
    for line in listing.lines() {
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
    assert!(tips.len() <= listing.lines().count(), "at most one tip per listed branch");
    (tips, main)
}

/// The task IDs and tips of the remote's claim branches, and the tip of its `main`, from one
/// `git ls-remote`.
fn remote_heads(checkout: Checkout<'_>, remote: &str) -> Result<Heads, ClaimError> {
    let arguments = heads_arguments(remote);
    let listing = git(checkout, &arguments)?;
    Ok(heads_listed(&listing))
}

/// The `git fetch` of the remote's claim branches, and of its `main` into [`MAIN_REF`] when
/// `refs` is [`Refs::ClaimsAndMain`]. It fetches no tags, which a claim never needs.
fn fetch_arguments(remote: &str, refs: Refs) -> Vec<String> {
    let mut arguments: Vec<String> = ["fetch", "--quiet", "--no-tags", "--prune", remote]
        .into_iter()
        .map(str::to_owned)
        .collect();
    arguments.push(format!("+refs/heads/{PREFIX}*:{LOCAL_PREFIX}*"));
    if refs == Refs::ClaimsAndMain {
        arguments.push(format!("+refs/heads/main:{MAIN_REF}"));
    }
    assert!(arguments.len() >= 6, "the claim branches are always fetched");
    arguments
}

/// Fetches the remote's claim branches, and its `main` into [`MAIN_REF`] when `refs` is
/// [`Refs::ClaimsAndMain`], so that their commits can be read here.
///
/// # Errors
///
/// Returns the git error if the remote cannot be reached.
pub fn fetch(checkout: Checkout<'_>, remote: &str, refs: Refs) -> Result<(), ClaimError> {
    let arguments = fetch_arguments(remote, refs);
    let _: String = git(checkout, &arguments)?;
    Ok(())
}

/// What [`list`] fetches: `main` too when the remote has one.
fn refs_for(main: Option<&str>) -> Refs {
    if main.is_some() { Refs::ClaimsAndMain } else { Refs::Claims }
}

/// `claims` sorted by task. A task has one branch, so no two claims share a task.
fn by_task(mut claims: Vec<Claim>) -> Vec<Claim> {
    claims.sort_by(|left, right| left.task.cmp(&right.task));
    let sorted =
        claims.windows(2).all(|pair| matches!(pair, [left, right] if left.task < right.task));
    assert!(sorted, "one claim per task");
    claims
}

/// Every claim on the remote: one per claim branch, with its holder and time from the claim
/// commit, and the remote's `main`. Fetches them first.
///
/// # Errors
///
/// Returns the git error if the remote cannot be reached or a commit cannot be read.
pub fn list(checkout: Checkout<'_>, remote: &str) -> Result<Claims, ClaimError> {
    let (tips, main) = remote_heads(checkout, remote)?;
    fetch(checkout, remote, refs_for(main.as_deref()))?;
    let mut claims = Vec::with_capacity(tips.len());
    for (task, tip) in tips {
        claims.push(read_claim(checkout, &task, &tip, main.as_deref())?);
    }
    Ok(Claims { claims: by_task(claims), main })
}

/// The `git log` of the commits below `tip`, and not on `main` when it is known, each as a
/// record that [`claim_in_log`] reads.
fn log_arguments(tip: &str, main: Option<&str>) -> Vec<String> {
    assert!(!tip.is_empty(), "a branch has a tip");
    let depth = format!("--max-count={SEARCH_DEPTH}");
    let mut arguments = vec!["log".to_owned(), depth, "--format=%x1e%cI%x1f%cr%x1f%B".to_owned()];
    arguments.push(tip.to_owned());
    arguments.extend(main.map(|main_tip| format!("^{main_tip}")));
    assert!(arguments.len() >= 4, "the log names its tip");
    arguments
}

/// The `(time, age, holder)` of the oldest claim commit of `task` in `log`, as
/// [`log_arguments`] prints it: a commit whose subject is `Claim <task>`, whose holder is the
/// message's second paragraph.
fn claim_in_log(log: &str, task: &str) -> Option<(String, String, String)> {
    let wanted = subject(task);
    // The text before the first record holds no field, so it is passed over like any record
    // that has none.
    let found = log.split('\x1e').rev().find_map(|record| {
        let (time, fields) = record.split_once('\x1f')?;
        let (age, message) = fields.split_once('\x1f')?;
        let (title, body) = message.split_once("\n\n").unwrap_or((message, ""));
        (title.trim() == wanted).then(|| {
            let holder = body.split_once("\n\n").map_or(body, |(holder, _)| holder);
            (time.to_owned(), age.to_owned(), holder.trim().to_owned())
        })
    });
    assert!(found.as_ref().is_none_or(|(time, ..)| !time.is_empty()), "a record has a time");
    found
}

/// The `git log` of the time and age of `tip` alone, which [`unclaimed`] reads.
fn tip_arguments(tip: &str) -> Vec<String> {
    assert!(!tip.is_empty(), "a branch has a tip");
    ["log", "-1", "--format=%cI%x1f%cr", tip].map(str::to_owned).to_vec()
}

/// The `(time, age, holder)` of a branch without a claim commit, from what [`tip_arguments`]
/// printed: its tip's time and age, and a note for the holder.
fn unclaimed(line: &str) -> (String, String, String) {
    let (time, age) = line.trim().split_once('\x1f').unwrap_or((line.trim(), ""));
    let note = "unknown: the branch has no claim commit".to_owned();
    (time.to_owned(), age.to_owned(), note)
}

/// The claim that the branch of `task` at `tip` records: the oldest commit below `tip`, and not
/// on `main` when it is known, whose subject is `Claim <task>`; or the tip itself when there is
/// none.
///
/// # Errors
///
/// Returns the git error if a commit cannot be read.
pub fn read_claim(
    checkout: Checkout<'_>,
    task: &str,
    tip: &str,
    main: Option<&str>,
) -> Result<Claim, ClaimError> {
    let log = git(checkout, &log_arguments(tip, main))?;
    let (claimed_at, age, holder) = if let Some(record) = claim_in_log(&log, task) {
        record
    } else {
        unclaimed(&git(checkout, &tip_arguments(tip))?)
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

/// What git printed, which must be UTF-8.
fn utf8(stdout: Vec<u8>) -> Result<String, ClaimError> {
    String::from_utf8(stdout).map_err(|_| ClaimError::Git("git printed invalid UTF-8".to_owned()))
}

/// Runs `checkout`'s git with `arguments` in its root, with no input, and returns its stdout, or
/// its stderr as the error.
fn git(checkout: Checkout<'_>, arguments: &[String]) -> Result<String, ClaimError> {
    assert!(!arguments.is_empty(), "git runs a subcommand");
    let output = Command::new(checkout.git)
        .args(arguments)
        .current_dir(checkout.root)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| ClaimError::Git(error.to_string()))?;
    if output.status.success() {
        return utf8(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(ClaimError::Git(format!("git {}: {}", arguments.join(" "), stderr.trim())))
}
#[cfg(test)]
mod tests {
    use super::{
        Claim, ClaimError, Refs, by_task, claim_in_log, fetch_arguments, heads_arguments,
        heads_listed, log_arguments, refs_for, subject, tip_arguments, unclaimed, utf8,
    };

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

    // Goal: each git command is spelled out in full: the listing, the fetch with and without
    // `main`, which fetches no tags, and the two logs. An empty remote is passed to git as it
    // is, rather than panicking here: `git ls-remote` refuses it, so `list` fails.
    #[test]
    fn git_commands_are_spelled_out() {
        let heads = ["ls-remote", "origin", "refs/heads/task/*", "refs/heads/main"];
        assert_eq!(heads_arguments("origin"), heads);
        let unnamed = heads_arguments("");
        assert_eq!(unnamed.get(1).map(String::as_str), Some(""), "the listing names it as is");
        let unfetched = fetch_arguments("", Refs::Claims);
        assert_eq!(unfetched.get(4).map(String::as_str), Some(""), "and so does the fetch");
        let claims = ["fetch", "--quiet", "--no-tags", "--prune", "origin"];
        let mut fetched = claims.to_vec();
        fetched.push("+refs/heads/task/*:refs/nami/tasks/*");
        assert_eq!(fetch_arguments("origin", Refs::Claims), fetched);
        fetched.push("+refs/heads/main:refs/nami/main");
        assert_eq!(fetch_arguments("origin", Refs::ClaimsAndMain), fetched);
        let mut log = vec!["log", "--max-count=1000", "--format=%x1e%cI%x1f%cr%x1f%B", "tip"];
        assert_eq!(log_arguments("tip", None), log, "without `main`");
        log.push("^m");
        assert_eq!(log_arguments("tip", Some("m")), log, "not on `main`");
        assert_eq!(tip_arguments("tip"), ["log", "-1", "--format=%cI%x1f%cr", "tip"]);
        assert_eq!(refs_for(Some("m")), Refs::ClaimsAndMain, "`main` is fetched");
        assert_eq!(refs_for(None), Refs::Claims, "there is no `main` to fetch");
    }

    // Goal: the listing reads each claim branch's task and tip, and `main`'s tip; it passes
    // over a line without a tab, nested and empty names, and other branches.
    #[test]
    fn listed_heads_read_claims_and_main() {
        let listing = "a\trefs/heads/main\nb\trefs/heads/task/t1\nnot a line\n\
            c\trefs/heads/task/a/b\nd\trefs/heads/task/\ne\trefs/heads/other\n\
            f\trefs/heads/task/t2\n";
        let (tips, main) = heads_listed(listing);
        let expected = [("t1".to_owned(), "b".to_owned()), ("t2".to_owned(), "f".to_owned())];
        assert_eq!(tips, expected, "the claim branches, in the listing's order");
        assert_eq!(main, Some("a".to_owned()), "the tip of `main`");
        let (only, without) = heads_listed("b\trefs/heads/task/t1\n");
        assert_eq!(only.len(), 1, "one claim branch");
        assert_eq!(without, None, "a remote without `main`");
    }

    fn claim(task: &str) -> Claim {
        let (holder, age, tip) = (String::new(), String::new(), String::new());
        Claim { task: task.to_owned(), holder, claimed_at: "1".to_owned(), age, tip }
    }

    fn tasks(claims: Vec<Claim>) -> Vec<String> {
        claims.into_iter().map(|listed| listed.task).collect()
    }

    // Goal: claims come out sorted by task, none and one included.
    #[test]
    fn claims_sort_by_task() {
        assert_eq!(tasks(by_task(vec![claim("b"), claim("c"), claim("a")])), ["a", "b", "c"]);
        assert_eq!(tasks(by_task(vec![claim("a")])), ["a"], "one claim");
        assert!(by_task(Vec::new()).is_empty(), "no claim");
    }

    // Goal: two claims of one task are a bug, which the sort's check catches.
    #[test]
    #[should_panic(expected = "one claim per task")]
    fn two_claims_of_one_task_are_a_bug() {
        let _: Vec<Claim> = by_task(vec![claim("a"), claim("a")]);
    }

    // Goal: the oldest claim commit of the task gives its time, age and holder, the message's
    // second paragraph; later claim commits, another task's, and records without fields are
    // passed over.
    #[test]
    fn the_oldest_claim_commit_names_the_holder() {
        let record = |time: &str, message: &str| format!("\x1e{time}\x1f{time} ago\x1f{message}\n");
        let log = [
            record("4", "Claim t1\n\nagent: later"),
            record("3", "work\n\nClaim t1"),
            record("2", "Claim t1\n\nagent: one\nsession: s\n\nCo-Authored-By: a"),
            record("1", "Claim t2\n\nagent: two"),
        ]
        .concat();
        let holder = "agent: one\nsession: s".to_owned();
        assert_eq!(claim_in_log(&log, "t1"), Some(("2".to_owned(), "2 ago".to_owned(), holder)));
        let bare = Some(("1".to_owned(), "1 ago".to_owned(), String::new()));
        assert_eq!(claim_in_log(&record("1", "Claim t1"), "t1"), bare, "no holder");
        assert_eq!(claim_in_log("\x1eno fields\n", "t1"), None, "a record without fields");
        assert_eq!(claim_in_log("\x1e1\x1fone field\n", "t1"), None, "a record with one");
        assert_eq!(claim_in_log("", "t1"), None, "an empty log");
    }

    // Goal: a branch without a claim commit reads its tip's time and age, with a note for the
    // holder; a line without an age keeps its time.
    #[test]
    fn a_branch_without_a_claim_commit_has_a_note() {
        let note = "unknown: the branch has no claim commit".to_owned();
        let aged = ("1".to_owned(), "1 ago".to_owned(), note.clone());
        assert_eq!(unclaimed(" 1\x1f1 ago\n"), aged, "time and age");
        assert_eq!(unclaimed("1\n"), ("1".to_owned(), String::new(), note), "no age");
    }

    // Goal: git's output reads as UTF-8, or fails with a message that says so.
    #[test]
    fn git_output_must_be_utf8() {
        assert_eq!(utf8(b"ok".to_vec()), Ok("ok".to_owned()));
        let invalid = ClaimError::Git("git printed invalid UTF-8".to_owned());
        assert_eq!(utf8(vec![0xFF]), Err(invalid), "a byte that is no UTF-8");
    }
}
