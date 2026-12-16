//! `cargo xtask task`: plans, ready tasks and claims, and issues claimed like tasks.
//!
//! It follows ADR-0011 for tasks and ADR-0021 for issues, as ADR-20261129-1827 amends both: a
//! claim is the branch `task/<id>`, and a task's own PR sets its `passes`.
//!
//! - `status`: every active task with its state, then every claimed issue.
//! - `ready`: what can start now and nobody holds, one `id<TAB>title` per line: the plan tasks in
//!   plan order, then the issues that agents may work on, oldest first, as `issue-<number>`.
//! - `claim <id>`: take a task or an issue by pushing its branch `task/<id>`, with a claim commit
//!   on `HEAD`. A task whose unfinished dependencies are claimed may be claimed on top of their
//!   branches (a stack); otherwise `HEAD` must be on `main`.
//! - `release <id>`: give it back by deleting the branch on the remote.
//! - `validate`: the plan checks that `cargo xtask tidy` also runs.
//! - `test <id>`: run a task's acceptance tests as `check-pr` does.
//! - `check-pr <base> [<branch> [<pull request>]]`: CI's check that a change sets only its own
//!   task's `passes`, from false to true, with its tests passing, and that a branch `task/<id>`
//!   sets it, plus advisory lines on such a branch ([`passes`]).
//!
//! The remote is `origin`, or `$NAMI_TASK_REMOTE`. A claim records `$NAMI_AGENT_ID` (default:
//! git's author name as `git var GIT_AUTHOR_IDENT` resolves it: `$GIT_AUTHOR_NAME`, then git's
//! configuration) and `$NAMI_SESSION_ID`, which the
//! session-start hook exports. Under Claude Code (`$CLAUDECODE` set), `claim` refuses to run
//! without a session ID. Issues come from GitHub through `gh` (`crate::issue`).

use std::{env, iter};

use crate::hook::{SESSION_ID_CHARACTERS_MAX, SESSION_ID_VARIABLE};
use crate::{hook, pull_request};

pub mod acceptance;
pub mod claims;
pub mod passes;
pub mod plan;
pub mod pulls;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

use acceptance::Nextest;
use claims::{Claim, ClaimCommit};
use passes::Services;
use plan::{Stage, Task};
pub use task_model::{State, states};

use crate::issue::github::{GitHub, GitHubCli, Issue};
use crate::issue::{self, trust};
use crate::queue;

/// The usage line that the argument errors of `cargo xtask task` end with.
const USAGE: &str = "usage: cargo xtask task status | ready | claim <id> | release <id> | \
                     validate | test <id> | check-pr <base> [<branch> [<pull request>]]";

/// Runs one `cargo xtask task` command in this checkout: prints its output, or its error.
// #[gamma::skip(reason = "process glue (stdin, env, exit codes); everything it calls is tested")]
pub fn run(arguments: &[&str]) -> ExitCode {
    let root = crate::workspace_root();
    let remote = env::var("NAMI_TASK_REMOTE").unwrap_or_else(|_| "origin".to_owned());
    let github = GitHubCli::new(&root);
    let result = match arguments.first() {
        // Only here, at the process's edge: `execute` does not read `CLAUDECODE`, so the
        // tests behave alike under Claude Code and in CI.
        Some(&"claim") => claim_session(session_variable().as_deref(), harness())
            .and_then(|_| execute(&root, &remote, &github, arguments)),
        Some(&("test" | "check-pr")) => {
            let process = pulls::GhProcess::new(&root);
            let pulls = pulls::GitHubPulls::new(&process);
            let tests = Nextest::new(&root);
            passes::execute(&root, Services { pulls: &pulls, tests: &tests }, arguments)
        }
        _ => execute(&root, &remote, &github, arguments),
    };
    match result {
        Ok(output) => {
            print!("{output}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("task: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Runs one command, and returns what it prints on success or the error to report.
///
/// It acts on the checkout at `root`, the claims on `remote` and the issues on `github`.
/// `test` and `check-pr` are [`passes::execute`]'s.
///
/// # Errors
///
/// Returns the reason the command failed: invalid plans, a task or issue that cannot be
/// claimed, or a git or GitHub failure.
pub fn execute(
    root: &Path,
    remote: &str,
    github: &dyn GitHub,
    arguments: &[&str],
) -> Result<String, String> {
    if let ["claim" | "release", task_id] = arguments {
        check_task_id(task_id)?;
    }
    match arguments {
        ["status"] => status(root, remote, github),
        ["ready"] => ready(root, remote, github),
        ["claim", task_id] => claim(root, remote, github, task_id),
        ["release", task_id] => claims::release(root, remote, task_id)
            .map(|local_too| {
                let branch = format!("{}{task_id}", claims::PREFIX);
                let local = if local_too { ", and the local one, which held no work" } else { "" };
                format!(
                    "released {task_id}: deleted `{branch}` on {remote}{local}, which closes an \
                     open PR from it\n"
                )
            })
            .map_err(|error| format!("cannot release `{task_id}`: {error}")),
        ["validate"] => valid_tasks(root).map(|_| "tasks are valid\n".to_owned()),
        _ => Err(USAGE.to_owned()),
    }
}

/// A task ID given on the command line is user input: reject what cannot be an ID.
fn check_task_id(task_id: &str) -> Result<(), String> {
    if !plan::is_valid_id(task_id) {
        return Err(format!("`{task_id}` is not a task id (lowercase letters, digits and dashes)"));
    }
    issue::number_of_id(task_id).map(|_| ())
}

/// Loads the tasks and fails if any plan is invalid.
fn valid_tasks(root: &Path) -> Result<Vec<Task>, String> {
    let (tasks, violations) =
        plan::load(root).map_err(|error| format!("cannot read the plans: {error}"))?;
    if violations.is_empty() {
        return Ok(tasks);
    }
    let report: Vec<String> = violations.iter().map(ToString::to_string).collect();
    Err(format!("{}\n{} problem(s) in the plans; fix them first", report.join("\n"), report.len()))
}

/// Every active task with its state, every claim (every branch `task/<id>` on the remote), and
/// the tip of the remote's `main`, if it has one.
type Snapshot = (Vec<(Task, State)>, Vec<Claim>, Option<String>);

/// The current [`Snapshot`]. States are computed over all plans, so a dependency on a task in
/// a completed plan counts as passing.
fn snapshot(root: &Path, remote: &str) -> Result<Snapshot, String> {
    let tasks = valid_tasks(root)?;
    let found = claims::list(claims::checkout(root), remote).map_err(|error| error.to_string())?;
    let all_states = states(&tasks, &found.claims);
    let active: Vec<(Task, State)> =
        tasks.into_iter().zip(all_states).filter(|(task, _)| task.active).collect();
    Ok((active, found.claims, found.main))
}

/// `status`: every active task with its state, then every claimed issue with its state.
fn status(root: &Path, remote: &str, github: &dyn GitHub) -> Result<String, String> {
    let (tasks, current, _) = snapshot(root, remote)?;
    let mut lines = Vec::with_capacity(tasks.len());
    let is_claimed = |task_id: &String| current.iter().any(|claim| claim.task == *task_id);
    for (task, state) in tasks {
        let description = match state {
            State::Done => "done".to_owned(),
            State::Claimed(claim) => claimed(&claim),
            State::Ready => "ready".to_owned(),
            State::Blocked(waiting) if waiting.iter().all(is_claimed) => {
                let branches: Vec<String> =
                    waiting.iter().map(|task_id| format!("{}{task_id}", claims::PREFIX)).collect();
                format!("blocked on {}; can stack on {}", waiting.join(", "), branches.join(", "))
            }
            State::Blocked(waiting) => format!("blocked on {}", waiting.join(", ")),
        };
        lines.push(format!("{:<32} {:<10} {}\n", task.identifier, description, task.title));
    }
    let repository = issue::github::repository_of(root, remote);
    let is_issue = |claim: &Claim| matches!(issue::number_of_id(&claim.task), Ok(Some(_)));
    // What a queue-failure claim waits for depends on the PR's other queue-failure issues.
    let siblings = if current.iter().any(is_issue) {
        trust::load(root, &format!("{remote}/main")).and_then(|trust| {
            github.open_issues().and_then(|open| queue_failures(github, &open, &trust, &current))
        })
    } else {
        Ok(Vec::new())
    };
    for claim in &current {
        let Ok(Some(number)) = issue::number_of_id(&claim.task) else {
            continue;
        };
        // Titles are not printed: whether an issue is trusted is `issue show`'s business.
        let description = match (github.issue(number), siblings.as_deref()) {
            (Ok(found), _) if !found.is_open => "done: the issue is closed".to_owned(),
            (Ok(found), Err(error)) if queue_failure_pull(&found).is_some() => {
                format!("{}; its fix's state is unknown: {error}", claimed(claim))
            }
            (Ok(found), read) => {
                let others = read.unwrap_or(&[]);
                match queue_failure_hold(github, &found, repository.as_deref(), others) {
                    Ok(Some(reason)) => format!("{}; {reason}", claimed(claim)),
                    Ok(None) => claimed(claim),
                    Err(error) => {
                        format!("{}; its fix's state is unknown: {error}", claimed(claim))
                    }
                }
            }
            (Err(error), _) => format!("{}; its state is unknown: {error}", claimed(claim)),
        };
        lines.push(format!("{:<32} {description}\n", claim.task));
    }
    Ok(lines.concat())
}

/// How `status` describes a claim: its age, when it was made and who holds it.
fn claimed(claim: &Claim) -> String {
    let holder = claim.holder.replace('\n', ", ");
    format!("claimed {} ({}) by {holder}", claim.age, claim.claimed_at)
}

/// `ready`: the tasks that can start now and nobody holds, then the issues agents may work on.
fn ready(root: &Path, remote: &str, github: &dyn GitHub) -> Result<String, String> {
    let (tasks, current, _) = snapshot(root, remote)?;
    let ready_lines: Vec<String> = tasks
        .iter()
        .filter(|(_, state)| *state == State::Ready)
        .map(|(task, _)| format!("{}\t{}\n", task.identifier, task.title))
        .collect();
    let ready = ready_lines.concat();
    match ready_issues(root, remote, github, &current) {
        Ok((issues, left_out)) if left_out.is_empty() => Ok(ready + &issues),
        Ok((issues, left_out)) => Err(format!(
            "{} issue(s) left out because their state is unknown or cannot be checked, so this \
             list is incomplete; the rest of the list:\n{ready}{issues}",
            left_out.len()
        )),
        Err(error) => Err(format!(
            "cannot list the issues, so this list is incomplete: {error}\nthe plan tasks that \
             are ready:\n{ready}"
        )),
    }
}

/// The issues that agents may work on and nobody holds, oldest first, as `ready` lines: no
/// claim holds them, and no open PR by the bot or a code owner closes them
/// ([`fixing_pull_hold`]). Also
/// the numbers of the issues left out because their state is unknown (a lookup failed) or
/// cannot be checked (a CI app's issue without the scope to check it). Each of those is named
/// on stderr; one failed lookup leaves out only its own issue.
fn ready_issues(
    root: &Path,
    remote: &str,
    github: &dyn GitHub,
    current: &[Claim],
) -> Result<(String, Vec<u32>), String> {
    let open = github.open_issues()?;
    let candidates: Vec<_> = open.iter().filter(|found| !found.is_pull_request).collect();
    if candidates.is_empty() {
        return Ok((String::new(), Vec::new()));
    }
    let trust = trust::load(root, &format!("{remote}/main"))?;
    trust::decision_label_exists(&github.repository_labels()?)?;
    let repository = issue::github::repository_of(root, remote);
    let held: BTreeSet<&str> = current.iter().map(|claim| claim.task.as_str()).collect();
    let siblings = queue_failures(github, &open, &trust, current);
    let mut lines = Vec::new();
    let mut left_out = Vec::new();
    for found in candidates {
        let task_id = issue::id_of(found.number);
        // An issue by the CI app that cannot be checked here is left out loudly, not silently:
        // it may be work, and the reason says what to fix.
        let unchecked = (found.author == trust::CI_LOGIN).then(|| trust.ci_unavailable());
        if let Some(Some(reason)) = unchecked.filter(|_| !held.contains(task_id.as_str())) {
            eprintln!(
                "task: {task_id} is left out of the list: the CI app's issues cannot be checked \
                 here: {reason}"
            );
            left_out.push(found.number);
            continue;
        }
        // The cheap checks first: label events and edits cost a request each per issue, and
        // comments one more when the bot removed `needs-decision` last.
        let fixing = fixing_pull_hold(found, &open, &trust, repository.as_deref());
        if held.contains(task_id.as_str())
            || trust::unworkable(found, &[], &[], &trust).is_some()
            || fixing.is_some()
        {
            continue;
        }
        let holds = Holds { repository: repository.as_deref(), siblings: siblings.as_deref() };
        match is_workable(github, found, &trust, &holds) {
            Ok(true) => lines.push(format!("{task_id}\t{}\n", found.title)),
            Ok(false) => {}
            Err(error) => {
                eprintln!("task: {task_id} is left out of the list: {error}");
                left_out.push(found.number);
            }
        }
    }
    assert!(lines.len() + left_out.len() <= open.len(), "each open issue is listed at most once");
    Ok((lines.concat(), left_out))
}

/// What a queue-failure issue may wait for: the repository's `owner/name`, if known, which
/// qualified `Fixes` lines name, and the open queue-failure issues.
struct Holds<'a> {
    /// This repository's `owner/name`, if known.
    repository: Option<&'a str>,
    /// The open queue-failure issues that agents trust, or why they are unknown.
    siblings: Result<&'a [Sibling], &'a String>,
}

/// True if agents may work on `found` now: only its author or a code owner changed its text
/// last, its label history allows it, and it is no queue-failure issue that waits (ADR-0021,
/// point 6), given `holds`. An issue that others changed is named on stderr, so that someone
/// sees it and its author or a code owner can edit it back.
///
/// # Errors
///
/// When GitHub cannot be asked, or `found` is a queue-failure issue and its siblings are
/// unknown.
fn is_workable(
    github: &dyn GitHub,
    found: &Issue,
    trust: &trust::Trust,
    holds: &Holds<'_>,
) -> Result<bool, String> {
    let (events, comments, edits) = issue::history(github, found, trust)?;
    if let Some(reason) = trust::edited(found, &edits, trust) {
        eprintln!("task: {} is left out of the list: {reason}", issue::id_of(found.number));
        return Ok(false);
    }
    if trust::unworkable(found, &events, &comments, trust).is_some() {
        return Ok(false);
    }
    let siblings = match holds.siblings {
        Ok(siblings) => siblings,
        Err(error) if queue_failure_pull(found).is_some() => return Err(error.clone()),
        Err(_) => &[],
    };
    Ok(queue_failure_hold(github, found, holds.repository, siblings)?.is_none())
}

/// `claim <id>`: takes task or issue `task_id` by pushing its claim branch, on top of its claimed
/// dependencies if it has any.
fn claim(root: &Path, remote: &str, github: &dyn GitHub, task_id: &str) -> Result<String, String> {
    if let Some(number) = issue::number_of_id(task_id)? {
        return claim_issue(root, remote, github, number);
    }
    let (tasks, current, main) = snapshot(root, remote)?;
    let (task, state) = tasks
        .into_iter()
        .find(|(task, _)| task.identifier == task_id)
        .ok_or_else(|| format!("no active task `{task_id}`"))?;
    let waiting = match state {
        State::Ready => Vec::new(),
        State::Done => return Err(format!("`{task_id}` is already done")),
        State::Claimed(claim) => return Err(format!("`{task_id}` is claimed by {}", claim.holder)),
        State::Blocked(waiting) => waiting,
    };
    let head = head_commit(root)?;
    let tip_of = |dependency: &str| current.iter().find(|claim| claim.task == dependency);
    let ancestor = |tip: &str| claims::is_ancestor_here(root, tip, &head);
    for dependency in &waiting {
        let on_its_branch = match tip_of(dependency) {
            Some(claim) => ancestor(&claim.tip).map_err(|error| error.to_string())?,
            None => false,
        };
        if !on_its_branch {
            return Err(format!(
                "`{task_id}` is blocked on {}: `{dependency}` does not pass, and `HEAD` is not on \
                 its branch `{}{dependency}`; to stack `{task_id}` on it, claim from a checkout of \
                 that branch",
                waiting.join(", "),
                claims::PREFIX
            ));
        }
    }
    let stacked: Vec<&str> = task
        .depends_on
        .iter()
        .filter_map(|dependency| tip_of(dependency))
        .map(|claim| claim.tip.as_str())
        .collect();
    let placement = Placement { head: &head, bases: &bases(remote, main.as_deref(), &stacked)? };
    take(root, remote, task_id, &placement)
}

/// The commit that `HEAD` names.
fn head_commit(root: &Path) -> Result<String, String> {
    let output = claims::git(root, &["rev-parse", "--verify", "HEAD^{commit}"], &[], None);
    let head = output.map_err(|error| format!("cannot read HEAD: {error}"))?.trim().to_owned();
    assert!(!head.is_empty(), "rev-parse --verify names a commit");
    Ok(head)
}

/// The commits a claim may stand on: the remote's `main`, `main`, and the tips of the task's
/// claimed dependencies, `stacked`.
fn bases<'tips>(
    remote: &str,
    main: Option<&'tips str>,
    stacked: &[&'tips str],
) -> Result<Vec<&'tips str>, String> {
    let main_tip = main.ok_or_else(|| format!("{remote} has no `main` to claim on"))?;
    let all: Vec<&str> = iter::once(main_tip).chain(stacked.iter().copied()).collect();
    assert_eq!(all.len(), stacked.len() + 1, "main and every stacked branch");
    Ok(all)
}

/// Where a claim commit goes: on `head`, every commit of which must be on one of `bases`
/// ([`bases`]) or be a clean merge of such commits ([`other_work`]), so that a claim never
/// publishes other work.
struct Placement<'a> {
    /// The commit the claim commit goes on.
    head: &'a str,
    /// The commits that hold every commit of `head` but its clean merges of them.
    bases: &'a [&'a str],
}

/// How many commits of `placement`'s head are other work that a claim would publish: commits on
/// none of its bases, except a merge whose parents are all on a base or such merges themselves,
/// and whose tree is the clean merge of its two parents. Such a merge, as of `main` into a
/// claimed dependency's tip, holds only what its bases hold (ADR-20261216-2125).
fn other_work(root: &Path, placement: &Placement<'_>) -> Result<usize, String> {
    let Placement { head, bases } = *placement;
    assert!(!bases.is_empty(), "a claim stands on main at least");
    let git = |arguments: &[&str]| claims::git(root, arguments, &[], None);
    let mut range = vec!["rev-list", "--reverse", "--topo-order", "--parents", head];
    let excluded: Vec<String> = bases.iter().map(|commit| format!("^{commit}")).collect();
    range.extend(excluded.iter().map(String::as_str));
    let listed = git(&range).map_err(|error| error.to_string())?;
    // Parents come before their children, so each merge's parents are judged before it.
    let commits: Vec<Vec<&str>> =
        listed.lines().map(|line| line.split_whitespace().collect()).collect();
    let mut rejected: Vec<&str> = Vec::new();
    for line in &commits {
        let (commit, parents) = line.split_first().ok_or("rev-list printed an empty line")?;
        assert!(is_full_sha(commit), "rev-list --parents prints full SHAs: {commit}");
        // A parent is on a base, or listed earlier and so judged: only a rejected one is other
        // work.
        let parents_allowed = parents.iter().all(|parent| !rejected.contains(parent));
        let allowed = match parents {
            [first, second] => parents_allowed && clean_merge(root, commit, first, second)?,
            _ => false,
        };
        if !allowed {
            rejected.push(commit);
        }
    }
    Ok(rejected.len())
}

/// Whether `commit`'s tree is the merge of `first` and `second` that git makes without conflicts.
/// A merge with the same parent twice is none.
///
/// # Errors
///
/// When git cannot start, or fails otherwise than with a conflict.
fn clean_merge(root: &Path, commit: &str, first: &str, second: &str) -> Result<bool, String> {
    assert!(is_full_sha(first), "the first parent is a full SHA, never an option: {first}");
    assert!(is_full_sha(second), "the second parent is a full SHA, never an option: {second}");
    if first == second {
        return Ok(false);
    }
    let git = |arguments: &[&str]| claims::git(root, arguments, &[], None);
    let tree = git(&["rev-parse", "--verify", &format!("{commit}^{{tree}}")])
        .map_err(|error| error.to_string())?;
    let arguments = ["merge-tree", "--write-tree", "--no-messages", first, second];
    let output = claims::git_command(root, &arguments, &[])
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    match output.status.code() {
        Some(0) => {}
        // Exit 1 is a merge that conflicts: no clean merge.
        Some(1) => return Ok(false),
        _ => {
            return Err(format!(
                "git {} failed: {}",
                arguments.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    let merged = String::from_utf8_lossy(&output.stdout);
    let merged_tree = merged.lines().next().unwrap_or_default().trim();
    assert!(is_full_sha(merged_tree), "a clean merge-tree prints its tree: {merged}");
    Ok(merged_tree == tree.trim())
}

/// Whether `text` is a full SHA-1 object name, as git prints it.
fn is_full_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Claims `task_id` with a claim commit at `placement`, and points the local branch `task/<id>` at
/// it.
fn take(
    root: &Path,
    remote: &str,
    task_id: &str,
    placement: &Placement<'_>,
) -> Result<String, String> {
    let Placement { head, bases } = *placement;
    assert!(!bases.is_empty(), "a claim stands on main at least");
    let git = |arguments: &[&str]| claims::git(root, arguments, &[], None);
    let extra = other_work(root, placement)?;
    if extra != 0 {
        return Err(format!(
            "cannot claim `{task_id}`: `HEAD` has {extra} commit(s) that are neither on \
             {remote}'s `main` nor on a claimed dependency's branch, nor a clean merge of such \
             commits, and a claim would publish them; claim from a checkout of `main`, or of the \
             branch you stack on, or of a clean merge of the two"
        ));
    }
    let local = format!("refs/heads/{}{task_id}", claims::PREFIX);
    let current = git(&["symbolic-ref", "--quiet", "HEAD"]).unwrap_or_default();
    let on_it = current.trim() == local;
    if !on_it && git(&["rev-parse", "--verify", "--quiet", &local]).is_ok() {
        return Err(format!(
            "cannot claim `{task_id}`: the local branch `{}{task_id}` exists; claim from it, or \
             delete it",
            claims::PREFIX
        ));
    }
    let holder = holder(root)?;
    let commit = claims::claim(
        root,
        remote,
        &ClaimCommit { task: task_id, holder: &holder, parent: head, environment: &[] },
    )
    .map_err(|error| format!("cannot claim `{task_id}`: {error}"))?;
    // The claim commit has `head`'s tree, so moving the branch changes no file.
    let moved = git(&["update-ref", "-m", "claim", &local, &commit, if on_it { head } else { "" }]);
    let _: String =
        moved.map_err(|error| format!("claimed `{task_id}`, but cannot set `{local}`: {error}"))?;
    let next = if on_it {
        String::new()
    } else {
        format!(
            "; work on it with `git switch {0}{task_id}`, or `git worktree add <dir> {0}{task_id}`",
            claims::PREFIX
        )
    };
    Ok(format!(
        "claimed {task_id}: `{}{task_id}` is at the claim commit {commit}{next}\n",
        claims::PREFIX
    ))
}

/// Claims issue `number` if agents may work on it (ADR-0021).
fn claim_issue(
    root: &Path,
    remote: &str,
    github: &dyn GitHub,
    number: u32,
) -> Result<String, String> {
    let task_id = issue::id_of(number);
    let (_, current, main) = snapshot(root, remote)?;
    if let Some(claim) = current.iter().find(|claim| claim.task == task_id) {
        return Err(format!("`{task_id}` is claimed by {}", claim.holder));
    }
    let found = github.issue(number)?;
    let trust = trust::load(root, &format!("{remote}/main"))?;
    trust::decision_label_exists(&github.repository_labels()?)
        .map_err(|why| format!("cannot claim `{task_id}`: {why}"))?;
    // Its author first: a pull request or an outsider's issue costs no more requests.
    if let Some(reason) = trust::refused(&found, &trust) {
        return Err(format!("cannot claim `{task_id}`: {reason}"));
    }
    let (events, comments, edits) = issue::history(github, &found, &trust)
        .map_err(|error| format!("cannot claim `{task_id}`: {error}"))?;
    let edited = trust::edited(&found, &edits, &trust);
    if let Some(reason) = edited.or_else(|| trust::unworkable(&found, &events, &comments, &trust)) {
        return Err(format!("cannot claim `{task_id}`: {reason}"));
    }
    let repository = issue::github::repository_of(root, remote);
    let open = github.open_issues().map_err(|error| {
        format!(
            "cannot claim `{task_id}`: cannot list the open pull requests, so whether one fixes it \
             is unknown: {error}"
        )
    })?;
    // Only a queue-failure issue weighs its siblings: no other pays for their edits.
    let siblings = if queue_failure_pull(&found).is_some() {
        queue_failures(github, &open, &trust, &current)
            .map_err(|error| format!("cannot claim `{task_id}`: {error}"))?
    } else {
        Vec::new()
    };
    if let Some(reason) = queue_failure_hold(github, &found, repository.as_deref(), &siblings)? {
        return Err(format!("cannot claim `{task_id}`: {reason}"));
    }
    if let Some(reason) = fixing_pull_hold(&found, &open, &trust, repository.as_deref()) {
        return Err(format!("cannot claim `{task_id}`: {reason}"));
    }
    let head = head_commit(root)?;
    let placement = Placement { head: &head, bases: &bases(remote, main.as_deref(), &[])? };
    let claimed = take(root, remote, &task_id, &placement)?;
    let work = match queue_failure_pull(&found) {
        Some(pull) => format!(
            "fix it on #{pull}'s own branch, add `Fixes #{number}` to #{pull}'s description, \
             re-queue #{pull}, and keep the claim: #{pull}'s merge closes the issue, and then \
             `cargo xtask task release {task_id}` deletes the claim's branch (ADR-0021, point 6){}",
            same_group_note(number, &unnamed_siblings(&found, pull, &siblings), pull)
        ),
        None => format!(
            "work on the branch `{}{task_id}`, and write `Fixes #{number}` in the PR description",
            claims::PREFIX
        ),
    };
    Ok(format!("{claimed}read it with `cargo xtask issue show {number}`, {work}\n"))
}

/// Why agents may not take issue `found` now, or `None`: the description of an open pull
/// request in `open` closes it (`Fixes #<n>`, `Closes #<n>` or another form that
/// [`crate::pull_request::closes`] reads), so its fix is in flight, claimed or not. Work the
/// maintainer requests directly fixes issues unclaimed, on a `req/<slug>` branch
/// (ADR-20261202-0629, point 5). The reason quotes none of the description's words, so it is the
/// same whichever closing word or form the description uses.
///
/// Only the descriptions of pull requests that the bot or a code owner opened are checked:
/// anyone can open one on a public repository (ADR-0021), so a stranger's never holds an issue.
/// `open` is [`GitHub::open_issues`], which lists the open pull requests with their
/// descriptions, so this costs no request; when that listing fails, `ready` and `claim` fail.
/// `repository` is this repository's `owner/name`, as [`crate::pull_request::closes`] takes it.
fn fixing_pull_hold(
    found: &Issue,
    open: &[Issue],
    trust: &trust::Trust,
    repository: Option<&str>,
) -> Option<String> {
    assert!(!found.is_pull_request, "only an issue is held for a fix");
    let number = found.number;
    let pull = open
        .iter()
        .filter(|other| other.is_pull_request && trust.is_trusted(&other.author))
        .find(|other| pull_request::closes(&other.body, number, repository))?;
    assert!(pull.is_open, "#{} is in the listing of open issues, so it is open", pull.number);
    assert_ne!(pull.number, number, "an issue is no pull request, so it never fixes itself");
    let fix = pull.number;
    Some(format!(
        "#{fix}'s description closes issue #{number}: the fix is in flight and #{fix}'s merge \
         closes the issue, so take other work"
    ))
}

/// The PR that `found` reports as failed in the merge queue, if the bot or the CI app filed it
/// with the title that `cargo xtask queue failed` gives (ADR-0021, point 6; ADR-0023).
fn queue_failure_pull(found: &Issue) -> Option<u32> {
    let entry = queue::failure::entry_of_title(&found.title);
    let by_filer = [trust::BOT_LOGIN, trust::CI_LOGIN].contains(&found.author.as_str());
    entry.map(|(pull, _)| pull).filter(|_| by_filer)
}

/// Why agents may not work on the queue-failure issue `found` now, or `None` if they may or it
/// is no queue-failure issue (ADR-0021, point 6):
///
/// - the bot did not open the PR: agents never push to a human's PR, so a human rebases it. This
///   holds whatever the labels say, so lifting `needs-decision` never releases it;
/// - the PR it names is open and its description closes the issue: the fix is in flight, and the
///   PR's merge closes the issue;
/// - the PR is closed or merged while the issue is open, or the number is no PR: nobody can push a
///   fix there, and a human closes the issue;
/// - the PR's branch is not in this repository, or cannot be looked up: agents check out and push
///   only the bot's own branches here, whatever the issue's labels say (ADR-0023), and a human
///   handles it;
/// - another queue-failure issue of the PR, which `found` does not name as a failure of another
///   merge group, is claimed, or the PR's description closes it: one session at a time works the
///   PR's queue failures (see [`sibling_hold`]);
/// - the PR is in the merge queue: a push would take it out again. If it fails there, the new run
///   gets its own issue.
///
/// `repository` is this repository's `owner/name`, for `Fixes <owner>/<name>#<n>`, and
/// `siblings` the open queue-failure issues that agents trust. Only whether the description
/// closes an issue is read, never its text.
fn queue_failure_hold(
    github: &dyn GitHub,
    found: &Issue,
    repository: Option<&str>,
    siblings: &[Sibling],
) -> Result<Option<String>, String> {
    let Some(pull) = queue_failure_pull(found) else {
        return Ok(None);
    };
    let number = found.number;
    let fix = github.issue(pull)?;
    let reason = if !fix.is_pull_request {
        format!("#{pull}, which issue #{number} names, is not a pull request; a human closes it")
    } else if fix.author != trust::BOT_LOGIN {
        // Held whatever the labels say: `needs-decision` is not what keeps agents off it.
        format!(
            "#{pull} was not opened by the bot, so agents never push to it; a human rebases it \
             or moves its ADR, re-queues it and closes issue #{number}"
        )
    } else if !fix.is_open {
        format!("#{pull} is closed or merged, but issue #{number} is still open; a human closes it")
    } else if !github.head_is_here(pull)? {
        format!(
            "#{pull}'s branch is not in this repository (a fork's, or deleted), so agents do not \
             check it out or push to it; a human handles #{pull} and closes issue #{number}"
        )
    } else if pull_request::closes(&fix.body, number, repository) {
        format!(
            "#{pull} says `Fixes #{number}`: the fix is in flight and #{pull}'s merge closes the \
             issue, so take other work"
        )
    } else if let Some(reason) = sibling_hold(found, &fix, siblings, repository) {
        reason
    } else if github.is_queued(pull)? {
        format!(
            "#{pull} is in the merge queue, and agents never push to a queued PR; take other \
             work, and if #{pull} fails again, CI files a new issue"
        )
    } else {
        return Ok(None);
    };
    Ok(Some(format!("{reason} (ADR-0021, point 6)")))
}

/// An open queue-failure issue that agents trust, as [`queue_failure_hold`] weighs it against
/// the other queue-failure issues of its PR.
struct Sibling {
    /// The issue's number, which another queue-failure issue may name and a fix may close with
    /// `Fixes #<number>`.
    number: u32,
    /// The PR whose failure it records.
    pull: u32,
    /// True while someone holds its claim.
    is_claimed: bool,
    /// The issues its body names as its PR's failures in other merge groups, read only from a
    /// body that agents trust.
    named: BTreeSet<u32>,
}

/// The open issues in `open` that are queue failures and that agents trust, each with whether
/// `claims` hold it and the issues it names.
///
/// The PR comes from the title and the names from the body, so an issue counts only while its
/// author or a code owner changed its title and body last, and they are still as `open` lists
/// them, as `github` says when asked after (ADR-20261203-2138). That costs one request per
/// trusted queue-failure issue.
///
/// # Errors
///
/// When one of them was changed by others, or who edited it cannot be read: which PR it holds,
/// and whether it is claimed for that PR, is then unknown, so the holds of every queue-failure
/// issue are too. Leaving it out instead would lift its hold while a session may hold its
/// claim, and let a second session push to the same PR.
fn queue_failures(
    github: &dyn GitHub,
    open: &[Issue],
    trust: &trust::Trust,
    claims: &[Claim],
) -> Result<Vec<Sibling>, String> {
    let held: BTreeSet<&str> = claims.iter().map(|claim| claim.task.as_str()).collect();
    let mut siblings = Vec::new();
    for found in open.iter().filter(|found| found.is_open && trust::refused(found, trust).is_none())
    {
        let Some(pull) = queue_failure_pull(found) else {
            continue;
        };
        let unknown = |why: String| {
            format!("which PR queue-failure issue #{} holds is unknown: {why}", found.number)
        };
        let edits = github.edits(found, &[]).map_err(&unknown)?;
        if let Some(reason) = trust::edited(found, &edits, trust) {
            return Err(unknown(reason));
        }
        let is_claimed = held.contains(issue::id_of(found.number).as_str());
        let named = queue::shape::other_failures_named(&found.body);
        siblings.push(Sibling { number: found.number, pull, is_claimed, named });
    }
    assert!(
        siblings.iter().all(|sibling| open.iter().any(|found| {
            let entry = queue::failure::entry_of_title(&found.title);
            found.number == sibling.number
                && entry.is_some_and(|(pull, run)| {
                    pull == sibling.pull && queue::failure::title(pull, run) == found.title
                })
        })),
        "each sibling is an open issue whose title is the one `queue failed` gives its PR"
    );
    Ok(siblings)
}

/// The other queue-failure issues of PR `pull` in `siblings` that `found` does not name as
/// failures of another merge group. `queue failed` names every open one it sees (ADR-0021,
/// point 6), and files nothing when one is about the same merge group, so an issue it does
/// not name is either of the same merge group, filed beside this one when both queue
/// workflows failed and neither run saw the other's issue, or of a later merge group, and
/// then it names this one ([`same_group_note`]).
///
/// What `found` names is read from its entry in `siblings`, whose body agents trust: a
/// `found` that is not there, such as one whose body was edited, names nothing.
fn unnamed_siblings<'s>(found: &Issue, pull: u32, siblings: &'s [Sibling]) -> Vec<&'s Sibling> {
    assert_eq!(queue_failure_pull(found), Some(pull), "issue #{} records #{pull}", found.number);
    let mine = siblings.iter().find(|other| other.number == found.number);
    let named = mine.map(|sibling| &sibling.named);
    let unnamed: Vec<&Sibling> = siblings
        .iter()
        .filter(|other| other.pull == pull && other.number != found.number)
        .filter(|other| named.is_none_or(|numbers| !numbers.contains(&other.number)))
        .collect();
    assert!(
        mine.is_none() || unnamed.len() < siblings.len(),
        "issue #{} is never its own sibling",
        found.number
    );
    unnamed
}

/// Why `found`, a queue-failure issue of a PR whose description is `fix`'s, waits for another
/// queue-failure issue in `siblings` that it does not name, or `None`: that issue is claimed,
/// or `fix` closes it. It records the same merge group or a later one ([`unnamed_siblings`]):
/// one session at a time works them, and its push may fix both, so two sessions would push to
/// one branch.
fn sibling_hold(
    found: &Issue,
    fix: &Issue,
    siblings: &[Sibling],
    repository: Option<&str>,
) -> Option<String> {
    let pull = queue_failure_pull(found).expect("a queue-failure issue names its PR");
    assert!(fix.is_pull_request, "#{pull}, which the issue names, is a pull request");
    let number = found.number;
    let unnamed = unnamed_siblings(found, pull, siblings);
    let worked = unnamed.iter().find_map(|other| {
        let other_number = other.number;
        if other.is_claimed {
            Some(format!("issue #{other_number} is claimed"))
        } else {
            pull_request::closes(&fix.body, other_number, repository)
                .then(|| format!("#{pull} says `Fixes #{other_number}`"))
        }
    })?;
    Some(format!(
        "{worked}, and it records a failure of #{pull} that issue #{number} does not name as \
         another merge group's: one session at a time works #{pull}'s queue failures, and its \
         push may fix both, so take other work"
    ))
}

/// What the claim of queue-failure issue #`number` of PR `pull` adds about the issues
/// `unnamed`, which it does not name ([`unnamed_siblings`]): the ones that do not name #`number`
/// either, and so record the same merge group's failure, or nothing if there are none. One
/// that names #`number` records a later merge group, which this claim's fix need not fix.
fn same_group_note(number: u32, unnamed: &[&Sibling], pull: u32) -> String {
    let same: Vec<u32> = unnamed
        .iter()
        .filter(|other| !other.named.contains(&number))
        .map(|other| other.number)
        .collect();
    assert!(!same.contains(&number), "issue #{number} is not its own sibling");
    let distinct: BTreeSet<&u32> = same.iter().collect();
    assert_eq!(distinct.len(), same.len(), "the note names each issue once: {same:?}");
    if same.is_empty() {
        return String::new();
    }
    let numbers: Vec<String> = same.iter().map(|other| format!("#{other}")).collect();
    let fixes: Vec<String> = same.iter().map(|other| format!("`Fixes #{other}`")).collect();
    format!(
        ". Open issue {} records a failure of #{pull} too, which this issue does not name and \
         which does not name this issue, so most likely of the same merge group: if your push \
         fixes it too, also add {} to #{pull}'s description",
        numbers.join(", "),
        fixes.join(", ")
    )
}

/// Who holds a claim and from which session, for the claim commit's message.
///
/// # Errors
///
/// Fails as [`holder_of`] does.
fn holder(root: &Path) -> Result<String, String> {
    let agent = env::var("NAMI_AGENT_ID").ok();
    // Agent sessions name git's author only through `GIT_AUTHOR_NAME`, with no `user.name`;
    // `git var` resolves the author as the claim commit does. It fails without an identity,
    // which leaves no author.
    let ident = claims::git(root, &["var", "GIT_AUTHOR_IDENT"], &[], None).ok();
    let author = ident.as_deref().and_then(ident_name);
    // `run` has already refused a claim under Claude Code without a session.
    holder_of(agent.as_deref(), author, session_variable().as_deref())
}

/// The name in `ident`, an identity line as `git var GIT_AUTHOR_IDENT` prints it:
/// `<name> <<email>> <time> <zone>`. None if the line has no `<email>`: git strips `<`, `>`
/// and line breaks from a name and an email, so the first `<` opens the email and the first
/// `>` closes it.
fn ident_name(ident: &str) -> Option<&str> {
    let (name, rest) = ident.split_once('<')?;
    let (email, _when) = rest.split_once('>')?;
    assert!(!name.contains(['>', '\n']), "git strips `>` and line breaks from a name");
    assert!(!email.contains('\n'), "git strips line breaks from an email");
    Some(name.trim())
}

/// The holder paragraph of a claim commit, `agent: <agent>` and `session: <session>` on a line
/// each. The agent is `agent` (`NAMI_AGENT_ID`), else `author` (git's author name as
/// `git var GIT_AUTHOR_IDENT` resolves it: `GIT_AUTHOR_NAME`, then git's configuration), else
/// `unknown`; the session is `session` (`NAMI_SESSION_ID`) as [`claim_session`] takes it.
///
/// # Errors
///
/// Fails if the agent's name holds a control character, such as a line break, or if
/// `session` is set but not a session ID.
fn holder_of(
    agent: Option<&str>,
    author: Option<&str>,
    session: Option<&str>,
) -> Result<String, String> {
    let name = [agent, author]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|given| !given.is_empty())
        .unwrap_or("unknown");
    if name.contains(char::is_control) {
        return Err("cannot claim: the agent's name (NAMI_AGENT_ID, or else git's author name) \
                    holds a control character, such as a line break"
            .to_owned());
    }
    let recorded = claim_session(session, Harness::Elsewhere)?;
    let text = format!("agent: {name}\nsession: {recorded}");
    assert!(!text.contains("\n\n"), "the holder is one paragraph of the claim commit");
    assert!(text.ends_with(&format!("\nsession: {recorded}")), "the session is the last line");
    Ok(text)
}

/// The value of `NAMI_SESSION_ID`, which the session-start hook exports.
fn session_variable() -> Option<String> {
    env::var(SESSION_ID_VARIABLE).ok()
}

/// What runs this process: Claude Code, or anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Harness {
    /// Claude Code, which sets `CLAUDECODE` for its commands.
    ClaudeCode,
    /// Anything else: a terminal, CI, another agent.
    Elsewhere,
}

/// The session a claim records: `session`, the value of `NAMI_SESSION_ID`, or `-` without one.
/// Under Claude Code (`harness`), where the session-start hook exports the variable
/// (ADR-0019), a claim without it is refused rather than recorded as `-`.
///
/// # Errors
///
/// Fails if `session` is set but not a session ID: unsafe ([`crate::hook::is_safe_session_id`]),
/// or without a letter or digit, as `-` is; or, under Claude Code, if it is unset or empty.
fn claim_session(session: Option<&str>, harness: Harness) -> Result<String, String> {
    let variable = SESSION_ID_VARIABLE;
    let is_id = |session_id: &str| {
        hook::is_safe_session_id(session_id)
            && session_id.chars().any(|character| character.is_ascii_alphanumeric())
    };
    match session.filter(|given| !given.is_empty()) {
        Some(session_id) if is_id(session_id) => Ok(session_id.to_owned()),
        Some(_) => Err(format!(
            "cannot claim: {variable} must be 1 to {SESSION_ID_CHARACTERS_MAX} letters, digits, \
             `_` and `-`, with a letter or digit among them"
        )),
        None if harness == Harness::ClaudeCode => Err(format!(
            "cannot claim: this runs under Claude Code (CLAUDECODE is set), but {variable} is \
             not, so the claim could not name its session; the session-start hook (`cargo \
             xtask hook session-start`) exports it into each new session, so start a new \
             session (or `/clear`) and claim from there; never make an ID up. If that \
             session's start says CLAUDE_ENV_FILE is not set, a new session will not help: \
             ask the human"
        )),
        None => Ok("-".to_owned()),
    }
}

/// Claude Code if it runs this process: it sets `CLAUDECODE` for its commands.
fn harness() -> Harness {
    let is_set = env::var_os("CLAUDECODE").is_some_and(|value| !value.is_empty());
    if is_set { Harness::ClaudeCode } else { Harness::Elsewhere }
}

/// Advisory, on a branch `task/<id>`: one `warning:` line per file the change from `base` to
/// `HEAD` touches outside the task's `owner_paths`, as `base_tasks` define them. An issue has
/// no owner paths: its PR is one small change (ADR-0021). The task's `tasks.json` counts as
/// inside when its only change is a `passes` set to true, which `check-pr` judges itself.
fn owner_path_warnings(
    root: &Path,
    branch: &str,
    base: &str,
    base_tasks: &[Task],
) -> Result<String, String> {
    let Some(task_id) = passes::task_of_branch(branch) else {
        return Ok(String::new());
    };
    let git = |arguments: &[&str]| {
        claims::git(root, arguments, &[], None).map_err(|error| error.to_string())
    };
    let changed = git(&["diff", "--name-only", base, "HEAD"])?;
    let own_path = base_tasks.iter().find(|task| task.identifier == task_id).map(|task| &task.file);
    let own_file = own_path.map(|file| file.to_string_lossy().into_owned());
    let only_its_flip = |file: &str| {
        let at_base = git(&["show", &format!("{base}:{file}")]);
        let at_head = git(&["show", &format!("HEAD:{file}")]);
        match (at_base, at_head) {
            (Ok(before), Ok(after)) => passes::only_passes_set(file, &before, &after).is_ok(),
            _ => false,
        }
    };
    let kept: Vec<&str> = changed
        .lines()
        .filter(|file| own_file.as_deref() != Some(*file) || !only_its_flip(file))
        .collect();
    let warnings = outside_owner_paths(base_tasks, task_id, &kept);
    let lines: Vec<String> =
        warnings.iter().map(|warning| format!("warning: {warning}\n")).collect();
    assert_eq!(lines.len(), warnings.len(), "one line per warning");
    Ok(lines.concat())
}

/// Every task in the plans at commit `base`.
fn tasks_at(root: &Path, base: &str) -> Result<Vec<Task>, String> {
    let files = claims::git(
        root,
        &["ls-tree", "-r", "--name-only", base, "--", plan::PLANS_DIRECTORY],
        &[],
        None,
    )
    .map_err(|error| error.to_string())?;
    let mut tasks = Vec::new();
    for (file, stage) in
        files.lines().filter_map(|file| plan_stage(file).map(|stage| (file, stage)))
    {
        let text = claims::git(root, &["show", &format!("{base}:{file}")], &[], None)
            .map_err(|error| error.to_string())?;
        tasks.extend(plan::parse_tasks(Path::new(file), &text, stage).0);
    }
    Ok(tasks)
}

/// The stage of the plan file `file`: `None` if it is not a plan's `tasks.json`.
///
/// For `docs/exec-plans/active/<plan>/tasks.json` it is `Some(Stage::Active)`; for
/// `docs/exec-plans/completed/<plan>/tasks.json`, `Some(Stage::Completed)`. These are the files
/// that [`plan::load`] reads, so a stray `tasks.json` elsewhere at the base can never make a flip
/// look as if it already passed.
#[must_use]
pub fn plan_stage(file: &str) -> Option<Stage> {
    let relative = file.strip_prefix(plan::PLANS_DIRECTORY)?.strip_prefix('/')?;
    let (directory, rest) = relative.split_once('/')?;
    let name = rest.strip_suffix("/tasks.json")?;
    let stage = match directory {
        "active" => Stage::Active,
        "completed" => Stage::Completed,
        _ => return None,
    };
    let is_plan = !name.is_empty() && !name.contains('/');
    is_plan.then_some(stage)
}

/// Advisory: changed files that lie outside task `task_id`'s owner paths, as defined in `tasks`.
///
/// The task's `plan.md` is exempt, so that a task may record notes there; its `tasks.json` is
/// not, so that a change to the task's own definition is always reported (the caller leaves
/// out a change that only sets its `passes`).
#[must_use]
pub fn outside_owner_paths(tasks: &[Task], task_id: &str, changed: &[&str]) -> Vec<String> {
    let Some(task) = tasks.iter().find(|task| task.identifier == task_id) else {
        return vec![format!(
            "the branch names task `{task_id}`, which does not exist at the base"
        )];
    };
    let plan_file = task.file.with_file_name("plan.md").to_string_lossy().into_owned();
    let outside: Vec<String> = changed
        .iter()
        .filter(|file| !task.owner_paths.iter().any(|owned| plan::overlaps(file, owned)))
        .filter(|file| **file != plan_file)
        .map(|file| format!("`{file}` is outside the owner_paths of `{task_id}` (ADR-0011)"))
        .collect();
    assert!(outside.len() <= changed.len(), "at most every changed file is outside");
    outside
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        Harness, Stage, claim_session, claims, holder_of, ident_name, outside_owner_paths,
        plan_stage,
    };
    use crate::task::claims::ClaimCommit;
    use crate::task::plan::Task;
    use crate::tidy::scratch::Scratch;

    /// Task `task_id`, which does not pass yet.
    fn task(task_id: &str, depends_on: &[&str]) -> Task {
        Task {
            identifier: task_id.to_owned(),
            title: task_id.to_uppercase(),
            depends_on: depends_on.iter().map(|&dependency| dependency.to_owned()).collect(),
            owner_paths: vec![format!("crates/{task_id}")],
            acceptance: vec![format!("{task_id}::works")],
            passes: false,
            file: PathBuf::from("docs/exec-plans/active/p/tasks.json"),
            active: true,
        }
    }

    // Goal: files outside the task's owner paths are listed, except the plan's own file; an
    // unknown task is reported.
    #[test]
    fn owner_path_warnings() {
        let tasks = [task("a", &[])];
        let changed = [
            "crates/a/src/lib.rs",
            "crates/b/src/lib.rs",
            "docs/exec-plans/active/p/plan.md",
            "docs/exec-plans/active/p/tasks.json",
        ];
        let warnings = outside_owner_paths(&tasks, "a", &changed);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].contains("crates/b/src/lib.rs"), "the outside file is named");
        assert!(warnings[1].contains("tasks.json"), "editing the task list is always reported");
        assert!(
            outside_owner_paths(&tasks, "zz", &changed)[0].contains("does not exist"),
            "unknown task"
        );
    }

    // Goal: a claim commit records the session it is given, and `-` only without one; a
    // session or agent that would break the commit's holder paragraph is refused, not a panic.
    // Method: claim in a scratch remote with the holder that `holder_of` builds from a session,
    // and read the claim back with `claims::list`. A test here cannot set `NAMI_SESSION_ID`
    // (no `unsafe`, and tests share the process), so `holder`'s read of it is covered by
    // `a_claim_under_claude_code_records_its_session` in `tests/checkout.rs`, which runs the
    // binary.
    #[test]
    fn a_claim_records_the_session_id() {
        let scratch = Scratch::new("task-claim-session");
        // CI's runners have no git identity: every commit, the claim's too, gets this one.
        let identity = [
            ("GIT_AUTHOR_NAME", "a"),
            ("GIT_AUTHOR_EMAIL", "a@example.invalid"),
            ("GIT_COMMITTER_NAME", "a"),
            ("GIT_COMMITTER_EMAIL", "a@example.invalid"),
        ];
        let git = |relative: &str, arguments: &[&str]| {
            let directory = scratch.root().join(relative);
            claims::git(&directory, arguments, &identity, None)
                .expect("git works")
                .trim()
                .to_owned()
        };
        let _: String = git(".", &["init", "--quiet", "--bare", "remote.git"]);
        let _: String = git(".", &["clone", "--quiet", "remote.git", "clone"]);
        let _: String = git("clone", &["commit", "--quiet", "--allow-empty", "-m", "main"]);
        let _: String = git("clone", &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
        let head = git("clone", &["rev-parse", "HEAD"]);
        let clone = scratch.root().join("clone");

        let session = "11138fd0-0bc9-4b59-9456-029e50f6aa55";
        let holder = holder_of(Some("bot"), Some("user"), Some(session)).expect("a session ID");
        let _: String = claims::claim(
            &clone,
            "origin",
            &ClaimCommit { task: "t", holder: &holder, parent: &head, environment: &identity },
        )
        .expect("t is free");
        let listed =
            claims::list(claims::checkout(&clone), "origin").expect("the claims can be read");
        let recorded: Vec<&str> = listed.claims.iter().map(|claim| claim.holder.as_str()).collect();
        assert_eq!(recorded, [format!("agent: bot\nsession: {session}")], "the claim records it");

        let fallback = holder_of(Some(" "), Some("user\n"), None);
        assert_eq!(fallback, Ok("agent: user\nsession: -".to_owned()), "outside Claude Code");
        assert_eq!(holder_of(None, None, Some("")), Ok("agent: unknown\nsession: -".to_owned()));
        for unsafe_id in ["-", "--", "a b", "a\n\nagent: other", "$(x)", &"a".repeat(129)] {
            let refused = holder_of(Some("bot"), None, Some(unsafe_id)).expect_err("refused");
            assert!(refused.contains("NAMI_SESSION_ID must be 1 to 128"), "{unsafe_id}: {refused}");
        }
        let broken_agent = holder_of(Some("a\nsession: other"), None, Some(session));
        let refused = broken_agent.expect_err("an agent name on two lines is refused");
        assert!(refused.contains("holds a control character"), "{refused}");
    }

    // Goal: under Claude Code, a claim without `NAMI_SESSION_ID`, unset or empty, is refused
    // with how to get one, rather than recorded as `session: -`.
    #[test]
    fn claiming_under_claude_code_needs_a_session_id() {
        for missing in [None, Some("")] {
            let refused = claim_session(missing, Harness::ClaudeCode)
                .expect_err("no session under Claude Code");
            assert!(refused.starts_with("cannot claim: this runs under Claude Code"), "{refused}");
            assert!(refused.contains("NAMI_SESSION_ID is not"), "{refused}");
            assert!(refused.contains("start a new session"), "says how: {refused}");
            assert!(refused.contains("never make an ID up"), "{refused}");
        }
        let in_claude_code = |session| claim_session(session, Harness::ClaudeCode);
        assert!(in_claude_code(Some("-")).is_err(), "`-` names no session");
        assert_eq!(in_claude_code(Some("s1")), Ok("s1".to_owned()), "with one it claims");
        let elsewhere = claim_session(None, Harness::Elsewhere);
        assert_eq!(elsewhere, Ok("-".to_owned()), "outside Claude Code");
    }

    // Goal: the holder's fallback name is the name in git's author identity line, as
    // `git var GIT_AUTHOR_IDENT` prints it, spaces and brackets in the name included; a line
    // without a whole `<email>` names no one.
    #[test]
    fn the_author_name_comes_from_the_ident_line() {
        let bot = "nami-agent[bot] <1+nami-agent[bot]@users.noreply.github.com> 1796246337 +0200";
        assert_eq!(ident_name(bot), Some("nami-agent[bot]"), "an app's name");
        assert_eq!(ident_name("A B <a@b> 0 +0000\n"), Some("A B"), "a name with a space");
        assert_eq!(ident_name("x <x@example.invalid> 0 +0000"), Some("x"));
        assert_eq!(ident_name("no email"), None, "a line without `<` names no one");
        assert_eq!(ident_name("x <x@example.invalid"), None, "an email that is not closed");
    }

    // Goal: only the plan files that `plan::load` reads count at the base, each with its stage;
    // a stray tasks.json elsewhere under docs/exec-plans counts as no plan.
    #[test]
    fn only_plan_files_have_a_stage() {
        assert_eq!(plan_stage("docs/exec-plans/active/p/tasks.json"), Some(Stage::Active));
        assert_eq!(plan_stage("docs/exec-plans/completed/p/tasks.json"), Some(Stage::Completed));
        for stray in [
            "docs/exec-plans/tasks.json",
            "docs/exec-plans/stray/tasks.json",
            "docs/exec-plans/active/tasks.json",
            "docs/exec-plans/active/p/q/tasks.json",
            "docs/exec-plans/active/p/tasks.json.bak",
            "other/active/p/tasks.json",
        ] {
            assert_eq!(plan_stage(stray), None, "{stray}");
        }
    }
}
