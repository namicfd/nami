//! What `check-pr` asks of a change to `passes`.
//!
//! The rules are ADR-20261129-1827's: a pull request sets only its own task's `passes`, from
//! `false` to `true`, and only when that task's acceptance tests pass in this run. No change sets
//! it back to `false`.
//!
//! - **Its own task.** The task is the one its branch names, `task/<id>`, in this repository. On
//!   `pull_request` events CI passes the PR's head from the event; in the merge queue the branch
//!   names the PR, and GitHub is asked for its head.
//! - **It must.** A PR from `task/<id>` sets that task's `passes`, unless it passes already: the
//!   merge deletes the branch, which is the claim, so a task left false would be ready again
//!   although its PR merged (ADR-20261201-2013). An issue's branch sets none.
//! - **Its tests.** The task's acceptance tests, by the names the base gives them, run on the
//!   change, each by its exact name ([`super::acceptance`]). The test code is the change's own:
//!   review guards a weakened test, not this check.
//! - **Never back.** A task that passes at the base passes after the change too. The maintainer
//!   reopens a task in a PR merged with the admin bypass.
//!
//! In the merge queue each entry is judged on its own squashed commit ([`own_base`]), so a flip
//! ahead of it in the group is not taken for its own.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use super::acceptance::Acceptance;
use super::claims::{self, git};
use super::plan::Task;
use crate::hook::is_object_id;
use crate::issue::{ID_PREFIX, canonical_number};

/// The line that marks a task as not passing yet, as the plans write it.
const NOT_PASSING: &str = "\"passes\": false";

/// The same line once the task passes.
const PASSING: &str = "\"passes\": true";

/// The prefix of the branches that the merge queue tests.
const QUEUE_PREFIX: &str = "gh-readonly-queue/";

/// A pull request's head branch and author, as GitHub or the event that started CI has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullHead {
    /// The head branch; `<owner>:<branch>` when it lives in another repository.
    pub branch: String,
    /// The login of whoever opened it.
    pub author: String,
}

impl PullHead {
    /// The head of a PR from `branch` in the repository `head_repository`, opened by `author`,
    /// against `repository`. A head elsewhere, or in a deleted repository (empty), is written
    /// `<owner>:<branch>`, so it is never this repository's branch.
    #[must_use]
    pub fn from_event(branch: &str, head_repository: &str, repository: &str, author: &str) -> Self {
        assert!(!repository.is_empty(), "the event names this repository");
        let qualified = if head_repository == repository {
            branch.to_owned()
        } else {
            let owner = head_repository.split('/').next().filter(|owner| !owner.is_empty());
            format!("{}:{branch}", owner.unwrap_or("(unknown)"))
        };
        Self { branch: qualified, author: author.to_owned() }
    }
}

/// What `check-pr` needs from GitHub: the head of a pull request in the merge queue.
pub trait Pulls {
    /// The head branch and author of pull request `number`.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or does not have it.
    fn head(&self, number: u32) -> Result<PullHead, String>;
}

/// What `check-pr` and `test` need from outside the checkout.
#[derive(Clone, Copy)]
pub struct Services<'services> {
    /// GitHub's pull requests.
    pub pulls: &'services dyn Pulls,
    /// Runs tasks' acceptance tests, for `task test` and for each task whose `passes` a change
    /// sets.
    pub tests: &'services dyn Acceptance,
}

/// Both services are trait objects without `Debug`, so only the type is named.
impl fmt::Debug for Services<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Services").finish_non_exhaustive()
    }
}

/// The change that `check-pr` checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change<'change> {
    /// The revision it is compared with, as CI gives it; in the merge queue, the group's base,
    /// from which [`own_base`] finds the entry's own.
    pub base: &'change str,
    /// Its branch: a PR's head branch, a merge-queue branch, or empty.
    pub branch: &'change str,
    /// Its pull request, if CI knows it; in the merge queue, the branch names it.
    pub pull: Option<u32>,
    /// The PR's head as the `pull_request` event has it, so that no change needs GitHub
    /// outside the merge queue.
    pub head: Option<&'change PullHead>,
}

/// The usage line that the argument errors of `test` and `check-pr` end with.
const USAGE: &str = "usage: cargo xtask task test <id> | check-pr <base> [<branch> [<pull \
                     request> [--author <login> --head-repo <owner/name> --repo <owner/name>]]]";

/// Runs `test` or `check-pr` against the checkout at `root`.
///
/// # Errors
///
/// Returns the reason the command failed, or why a change may not set `passes`.
pub fn execute(root: &Path, services: Services<'_>, arguments: &[&str]) -> Result<String, String> {
    let change = |base, branch, pull| Change { base, branch, pull, head: None };
    match arguments {
        ["test", task_id] => test(root, services.tests, task_id),
        ["check-pr", base] => check_pr(root, &change(base, "", None), services),
        ["check-pr", base, branch] => check_pr(root, &change(base, branch, None), services),
        ["check-pr", base, branch, pull] => {
            let number = pull_number(pull)?;
            check_pr(root, &change(base, branch, number), services)
        }
        [
            "check-pr",
            base,
            branch,
            pull,
            "--author",
            author,
            "--head-repo",
            head_repository,
            "--repo",
            repository,
        ] => {
            let number = pull_number(pull)?.ok_or("the event's PR needs its number")?;
            if repository.is_empty() || author.is_empty() || branch.is_empty() {
                return Err("the event names no repository, author or branch".to_owned());
            }
            let head = PullHead::from_event(branch, head_repository, repository, author);
            let known = Change { head: Some(&head), ..change(base, branch, Some(number)) };
            check_pr(root, &known, services)
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// A pull request number from the command line, written as GitHub writes it; empty means
/// none, as CI passes it in the merge queue.
fn pull_number(text: &str) -> Result<Option<u32>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let parsed = text.parse::<u32>().ok().filter(|value| value.to_string() == text);
    let number = parsed.filter(|value| *value > 0);
    number.map(Some).ok_or_else(|| format!("`{text}` is not a pull request number"))
}

/// `test <id>`: runs task `task_id`'s acceptance tests as `check-pr` does, so that its PR knows
/// before it sets `passes`. The names come from this checkout's plans; `check-pr` takes them
/// from the base, so a PR that edits its own list is judged on `main`'s.
fn test(root: &Path, tests: &dyn Acceptance, task_id: &str) -> Result<String, String> {
    let tasks = super::valid_tasks(root)?;
    let found = tasks.iter().find(|task| task.identifier == task_id);
    let task = found.ok_or_else(|| format!("no task `{task_id}` in the plans"))?;
    let verdicts = tests.check(&[task])?;
    assert_eq!(verdicts.len(), 1, "one verdict per task");
    let verdict = verdicts.into_iter().next().expect("one verdict per task");
    verdict.map_err(|reason| format!("`{task_id}` does not pass: {reason}"))?;
    Ok(format!(
        "`{task_id}` passes: its acceptance tests ran and passed; its PR may set its `passes`\n"
    ))
}

/// The task that `branch` belongs to: `<id>` for `task/<id>`, unless that names an issue.
#[must_use]
pub fn task_of_branch(branch: &str) -> Option<&str> {
    let task_id = branch.strip_prefix(claims::PREFIX)?;
    let is_task = super::plan::is_valid_id(task_id) && !task_id.starts_with(ID_PREFIX);
    is_task.then_some(task_id)
}

/// What a merge-queue branch says: the base branch, the PR, and the commit it was built on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    /// The branch the PR merges into, such as `main`.
    pub base: String,
    /// The PR that the entry is for.
    pub pull: u32,
    /// The group's base commit: the tested tree is this commit plus the group's PRs.
    pub base_sha: String,
}

/// The base branch, PR and base commit of a merge-queue branch
/// `gh-readonly-queue/<base>/pr-<n>-<sha>`, or `None` for any other branch.
#[must_use]
pub fn queue_entry(branch: &str) -> Option<QueueEntry> {
    let rest = branch.strip_prefix(QUEUE_PREFIX)?;
    let (base, entry) = rest.rsplit_once('/')?;
    let (number, sha) = entry.strip_prefix("pr-")?.split_once('-')?;
    let is_sha = sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit());
    let pull = canonical_number(number).filter(|_| is_sha && !base.is_empty())?;
    Some(QueueEntry { base: base.to_owned(), pull, base_sha: sha.to_owned() })
}

/// The PR that a squashed commit came from: the `(#<n>)` that ends its first line.
#[must_use]
pub fn pull_of_message(message: &str) -> Option<u32> {
    let subject = message.lines().next()?.trim_end();
    let (_, tail) = subject.strip_suffix(')')?.rsplit_once("(#")?;
    canonical_number(tail)
}

/// The commit that `check-pr` compares the change with.
///
/// In the merge queue, `base` is the group's base, and the branch also holds the PRs ahead of
/// this one; then the change is this PR's own squashed commit, `HEAD`, whose subject ends in
/// `(#<pull>)`, and the base is its parent. Everywhere else it is `base`.
///
/// # Errors
///
/// When git cannot read `HEAD` or its parent.
pub fn own_base(root: &Path, base: &str, branch: &str) -> Result<String, String> {
    assert!(!base.is_empty(), "a base is a revision: {base}");
    assert!(!base.starts_with('-'), "a base is a revision: {base}");
    let Some(entry) = queue_entry(branch) else {
        return Ok(base.to_owned());
    };
    let run = |arguments: &[&str]| {
        git(root, arguments, &[], None).map_err(|error| format!("cannot read HEAD: {error}"))
    };
    let subject = run(&["log", "-1", "--format=%s", "HEAD"])?;
    if pull_of_message(&subject) != Some(entry.pull) {
        return Ok(base.to_owned());
    }
    let parent = run(&["rev-parse", "--verify", "HEAD^1"])?.trim().to_owned();
    assert!(is_object_id(&parent), "rev-parse --verify names one commit: {parent}");
    Ok(parent)
}

/// Tasks that pass at the head but did not pass at the base, or did not exist there.
#[must_use]
pub fn flips(base: &[Task], head: &[Task]) -> Vec<String> {
    let base_passing: BTreeSet<&str> =
        base.iter().filter(|task| task.passes).map(|task| task.identifier.as_str()).collect();
    let flipped: Vec<String> = head
        .iter()
        .filter(|task| task.passes && !base_passing.contains(task.identifier.as_str()))
        .map(|task| task.identifier.clone())
        .collect();
    assert!(flipped.len() <= head.len(), "at most every task flips");
    flipped
}

/// Advisory `warning:` lines about plan changes that move the base of a later flip.
///
/// There is one per dependency edge that the change drops between two tasks that both remain,
/// where the dependency does not pass at the base, and one per unfinished task whose
/// acceptance names change. A later flip is judged on the new plan; re-planning makes such
/// changes on purpose, so they are not refused (ADR-20261129-1827, known gaps).
#[must_use]
pub fn plan_warnings(base: &[Task], head: &[Task]) -> Vec<String> {
    let at_head: BTreeMap<&str, &Task> =
        head.iter().map(|task| (task.identifier.as_str(), task)).collect();
    let base_passing: BTreeSet<&str> =
        base.iter().filter(|task| task.passes).map(|task| task.identifier.as_str()).collect();
    let mut lines = Vec::new();
    for task in base {
        let Some(now) = at_head.get(task.identifier.as_str()) else {
            continue;
        };
        let dropped = task.depends_on.iter().filter(|dependency| {
            let task_id = dependency.as_str();
            at_head.contains_key(task_id)
                && !base_passing.contains(task_id)
                && !now.depends_on.contains(dependency)
        });
        lines.extend(dropped.map(|dependency| {
            format!(
                "warning: `{}` no longer depends on `{dependency}`, which does not pass; a later \
                 PR may set `{}`'s `passes` before it (ADR-20261129-1827, known gaps)\n",
                task.identifier, task.identifier
            )
        }));
        if !task.passes && now.acceptance != task.acceptance {
            lines.push(format!(
                "warning: the acceptance names of `{}` change; a later PR that sets its \
                 `passes` runs the new ones (ADR-20261129-1827, known gaps)\n",
                task.identifier
            ));
        }
    }
    assert!(lines.iter().all(|line| line.ends_with('\n')), "one line per plan change");
    lines
}

/// Tasks that pass at the base and do not pass at the head.
///
/// They are set back to false, or gone from the plans, which a removal or a rename is. Moving
/// a plan from `active/` to `completed/` keeps its tasks, so it reopens nothing.
#[must_use]
pub fn reopened(base: &[Task], head: &[Task]) -> Vec<String> {
    let head_passing: BTreeSet<&str> =
        head.iter().filter(|task| task.passes).map(|task| task.identifier.as_str()).collect();
    let found: Vec<String> = base
        .iter()
        .filter(|task| task.passes && !head_passing.contains(task.identifier.as_str()))
        .map(|task| task.identifier.clone())
        .collect();
    assert!(
        found.iter().all(|task_id| !head_passing.contains(task_id.as_str())),
        "none passes at the head"
    );
    found
}

/// Checks that `head` differs from `base`, two versions of the file `path`, only in lines
/// `"passes": false` that became `"passes": true`.
///
/// # Errors
///
/// Names the first line that changes anything else.
pub fn only_passes_set(path: &str, base: &str, head: &str) -> Result<(), String> {
    let base_lines: Vec<&str> = base.split_inclusive('\n').collect();
    let head_lines: Vec<&str> = head.split_inclusive('\n').collect();
    if base_lines.len() != head_lines.len() {
        return Err(format!("`{path}` adds or removes lines; only `passes` values may change"));
    }
    for (number, (old, new)) in base_lines.iter().zip(&head_lines).enumerate() {
        let is_flip = old.trim().trim_end_matches(',') == NOT_PASSING
            && *new == old.replacen(NOT_PASSING, PASSING, 1);
        if old != new && !is_flip {
            return Err(format!(
                "`{path}` line {} changes more than a `passes` value from false to true",
                number + 1
            ));
        }
    }
    Ok(())
}

/// The branch whose task may set `passes` in `change`: the event's head, the merge-queue
/// entry's head from GitHub, the given PR's head from GitHub, or else the branch given.
fn head_branch(change: &Change<'_>, pulls: &dyn Pulls) -> Result<String, String> {
    if let Some(head) = change.head {
        return Ok(head.branch.clone());
    }
    let queued = queue_entry(change.branch).map(|entry| entry.pull);
    match change.pull.or(queued) {
        Some(number) => {
            let head = pulls.head(number);
            head.map(|found| found.branch)
                .map_err(|error| format!("cannot read pull request #{number}: {error}"))
        }
        None => Ok(change.branch.to_owned()),
    }
}

/// CI: fail unless the change only flips its own task's `passes`, with that task's tests passing.
///
/// That is, fail if it sets `passes` back to `false` anywhere, or sets it to `true` on any task
/// but its own branch's, or on its own without that task's tests passing in this run. Fail too
/// if it comes from `task/<id>` and leaves that task's `passes` false ([`left_unset`]). On a
/// branch `task/<id>`, also list the files outside the task's `owner_paths` (advisory). The
/// task's definition comes from the base, so a branch cannot widen its own `owner_paths` or swap
/// its own test names; the test code is the change's own (ADR-20261129-1827, known gaps).
///
/// # Errors
///
/// Returns every problem found, after the advisory lines.
pub fn check_pr(
    root: &Path,
    change: &Change<'_>,
    services: Services<'_>,
) -> Result<String, String> {
    let (head_tasks, _) =
        super::plan::load(root).map_err(|error| format!("cannot read the plans: {error}"))?;
    let base = own_base(root, change.base, change.branch)?;
    let base_tasks = super::tasks_at(root, &base)?;
    let flipped = flips(&base_tasks, &head_tasks);
    let mut problems: Vec<String> = reopened(&base_tasks, &head_tasks)
        .iter()
        .map(|task_id| {
            format!(
                "`{task_id}` passes at the base and not after this change, which sets it back to \
                 false, removes it or renames it; no PR does that, and the maintainer reopens or \
                 removes a done task with the admin bypass"
            )
        })
        .collect();
    let mut output = super::owner_path_warnings(root, change.branch, &base, &base_tasks)?;
    output.push_str(&plan_warnings(&base_tasks, &head_tasks).concat());
    match head_branch(change, services.pulls) {
        Ok(branch) if flipped.is_empty() => problems.extend(left_unset(&branch, &base_tasks)),
        Ok(branch) => {
            problems.extend(flip_problems(&branch, (&base_tasks, &head_tasks), &flipped, services));
        }
        Err(error) => problems.push(error),
    }
    if problems.is_empty() {
        let passed: Vec<String> = flipped
            .iter()
            .map(|task_id| {
                format!(
                    "`{task_id}` sets its own `passes`: its acceptance tests passed in this run\n"
                )
            })
            .collect();
        assert!(passed.len() <= 1, "a change sets at most its own task's passes");
        return Ok(output + &passed.concat());
    }
    let errors: Vec<String> = problems.iter().map(|problem| format!("error: {problem}")).collect();
    Err(format!(
        "{output}{}\na PR may change only its own task's `passes`, from false to true, with its \
         acceptance tests passing, and a PR from `task/<id>` must (ADR-20261129-1827, \
         ADR-20261201-2013)",
        errors.join("\n")
    ))
}

/// Why a change from `branch` that sets no `passes` may not merge.
///
/// It may not when it comes from `task/<id>` and `<id>` does not pass at the base, so the merge
/// would end its claim with the task undone (ADR-20261201-2013). An issue's branch, any other
/// branch, and a task that is not at the base or already passes there give `None`.
#[must_use]
pub fn left_unset(branch: &str, base_tasks: &[Task]) -> Option<String> {
    let task_id = task_of_branch(branch)?;
    assert_eq!(branch.strip_prefix(claims::PREFIX), Some(task_id), "a task's branch is task/<id>");
    assert!(!task_id.starts_with(ID_PREFIX), "an issue's branch sets no passes");
    let task = base_tasks.iter().find(|task| task.identifier == task_id)?;
    if task.passes {
        return None;
    }
    Some(format!(
        "this PR from `{branch}` leaves `passes` of `{task_id}` false, and the merge deletes the \
         branch, so `{task_id}` would be ready again although its PR merged; set it to true in \
         this PR once `cargo xtask task test {task_id}` passes, or, to stop unfinished, run \
         `cargo xtask task release {task_id}` and record why in a PR from a `plan/<name>` branch"
    ))
}

/// Why the change from `branch` may not set `passes` on the tasks `flipped`.
///
/// The tasks at the base and at the head are given. Empty means it may: exactly one task
/// flips, its branch is `task/<id>` in this repository, it exists at the base, every
/// dependency the base gives it passes at the head (so dropping one from `depends_on` in the
/// same change does not help), and the tests that the base names as its acceptance tests run
/// and pass now. They run only when the rest holds, and a name that matches no test fails.
#[must_use]
pub fn flip_problems(
    branch: &str,
    (base_tasks, head_tasks): (&[Task], &[Task]),
    flipped: &[String],
    services: Services<'_>,
) -> Vec<String> {
    assert!(!flipped.is_empty(), "only a change that sets passes is asked about");
    let own = task_of_branch(branch);
    let mut problems: Vec<String> = flipped
        .iter()
        .filter(|task_id| Some(task_id.as_str()) != own)
        .map(|task_id| {
            format!(
                "this change sets `passes` on `{task_id}`, but comes from `{branch}`; only a PR \
                 from `{}{task_id}` in this repository may",
                claims::PREFIX
            )
        })
        .collect();
    let Some(task_id) = own.filter(|task_id| flipped.iter().any(|flip| flip == task_id)) else {
        return problems;
    };
    let Some(task) = base_tasks.iter().find(|task| task.identifier == task_id) else {
        problems
            .push(format!("`{task_id}` is new in this change; a task starts with `passes` false"));
        return problems;
    };
    let head_passing: BTreeSet<&str> = head_tasks
        .iter()
        .filter(|other| other.passes)
        .map(|other| other.identifier.as_str())
        .collect();
    problems.extend(
        task.depends_on
            .iter()
            .filter(|dependency| !head_passing.contains(dependency.as_str()))
            .map(|dependency| {
                format!(
                    "`{task_id}` depends on `{dependency}` at the base, which does not pass after \
                     this change; a task passes only after its dependencies"
                )
            }),
    );
    if !problems.is_empty() {
        return problems;
    }
    match services.tests.check(&[task]) {
        Ok(verdicts) => {
            // One verdict per task asked about: with none, the flip would pass unchecked.
            assert_eq!(verdicts.len(), 1, "one verdict for the one flipped task");
            let failed = verdicts.into_iter().filter_map(Result::err);
            problems.extend(failed.map(|reason| format!("`{task_id}` does not pass: {reason}")));
        }
        Err(error) => problems.push(format!("cannot run the acceptance tests: {error}")),
    }
    problems
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        QueueEntry, Services, flips, only_passes_set, pull_of_message, queue_entry, reopened,
        task_of_branch,
    };
    use crate::task::acceptance::{Gate, Runner};
    use crate::task::plan::Task;
    use crate::task::pulls::{GhProcess, GitHubPulls};

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    /// Task `task_id`, which does not pass yet.
    fn task(task_id: &str) -> Task {
        Task {
            identifier: task_id.to_owned(),
            title: task_id.to_uppercase(),
            depends_on: Vec::new(),
            owner_paths: vec![format!("crates/{task_id}")],
            acceptance: vec![format!("{task_id}::works")],
            passes: false,
            file: PathBuf::from("docs/exec-plans/active/p/tasks.json"),
            active: true,
        }
    }

    /// Task `task_id`, which passes.
    fn passing(task_id: &str) -> Task {
        Task { passes: true, ..task(task_id) }
    }

    // Goal: a merge-queue branch names its base, PR and base commit; any other branch, or a
    // malformed one, names nothing.
    #[test]
    fn queue_branches_name_their_pull_request() {
        let entry = |base: &str, pull, base_sha: &str| QueueEntry {
            base: base.to_owned(),
            pull,
            base_sha: base_sha.to_owned(),
        };
        assert_eq!(
            queue_entry(&format!("gh-readonly-queue/main/pr-51-{SHA}")),
            Some(entry("main", 51, SHA))
        );
        let nested = format!("gh-readonly-queue/release/1.x/pr-7-{SHA}");
        assert_eq!(queue_entry(&nested), Some(entry("release/1.x", 7, SHA)));
        // Refs in the form GitHub gives them: the trailing SHA is the group's base commit, never
        // the PR head. The first group sits on a commit of `main`, and the second, queued behind
        // it, on the first group's commit. The parser only splits the ref, so these cases cannot
        // tell a base from a head. What does is the check in `.github/workflows/guardrails.yml`
        // that the ref ends in `merge_group.base_sha`; no code reads `QueueEntry::base_sha`.
        let main_base_sha = "3706935606fcb8052da5d8c59450d166e62b5194";
        let group_ahead_sha = "200bf9ef7b7055db037ca0e77dbee2578bebeec7";
        assert_eq!(
            queue_entry(&format!("gh-readonly-queue/main/pr-55-{main_base_sha}")),
            Some(entry("main", 55, main_base_sha))
        );
        assert_eq!(
            queue_entry(&format!("gh-readonly-queue/main/pr-85-{group_ahead_sha}")),
            Some(entry("main", 85, group_ahead_sha))
        );
        for bad in [
            format!("task/pr-51-{SHA}"),
            format!("gh-readonly-queue/pr-51-{SHA}"),
            format!("gh-readonly-queue//pr-51-{SHA}"),
            format!("gh-readonly-queue/main/51-{SHA}"),
            format!("gh-readonly-queue/main/pr-051-{SHA}"),
            format!("gh-readonly-queue/main/pr--{SHA}"),
            "gh-readonly-queue/main/pr-51-abc".to_owned(),
            format!("gh-readonly-queue/main/pr-51-{}", SHA.replace('a', "g")),
            "gh-readonly-queue/main/pr-51".to_owned(),
        ] {
            assert_eq!(queue_entry(&bad), None, "{bad}");
        }
    }

    // Goal: a squashed commit names its PR by the `(#n)` that ends its first line; a number in
    // the body or in the middle of the subject does not count.
    #[test]
    fn squashed_commits_name_their_pull_request() {
        assert_eq!(pull_of_message("Tidy rule (#34)"), Some(34));
        assert_eq!(pull_of_message("Fix (#12) and more (#34)  \n\nbody (#9)"), Some(34));
        assert_eq!(pull_of_message("No number\n\n(#9)"), None);
        assert_eq!(pull_of_message("Mentions (#12) early"), None);
        assert_eq!(pull_of_message("Zero (#0)"), None);
        assert_eq!(pull_of_message("Not a number (#x)"), None);
        assert_eq!(pull_of_message(""), None);
    }

    // Goal: a flip is a task that passes now and did not pass, or did not exist, at the base;
    // a reopening is one that passed at the base and is still there, not passing.
    #[test]
    fn flips_and_reopenings_are_told_apart() {
        let base = [passing("a"), task("b"), passing("c"), passing("gone")];
        let head = [passing("a"), passing("b"), task("c"), passing("new")];
        assert_eq!(flips(&base, &head), ["b", "new"]);
        assert_eq!(reopened(&base, &head), ["c", "gone"], "a removed task is reopened too");
        assert_eq!(flips(&base, &base), Vec::<String>::new());
    }

    // Goal: only `"passes": false` lines that became `true` count as a flip-only change.
    #[test]
    fn only_passes_changes_are_accepted() {
        let base = "  {\n    \"id\": \"a\",\n    \"passes\": false\n  }\n";
        let flipped = base.replace("false", "true");
        assert_eq!(only_passes_set("t", base, &flipped), Ok(()));
        let back = only_passes_set("t", &flipped, base);
        assert!(back.is_err_and(|error| error.contains("line 3")), "true to false is refused");
        let other = base.replace("\"a\"", "\"b\"");
        assert!(only_passes_set("t", base, &other).is_err(), "another field changed");
        assert!(only_passes_set("t", base, "").is_err(), "lines removed");
    }

    // Goal: the hand-written `Debug` names the type and marks both services, which have no
    // `Debug`, as left out.
    #[test]
    fn services_debug_names_the_type() {
        let root = Path::new("checkout");
        let cli = GhProcess::new(root);
        let pulls = GitHubPulls::new(&cli);
        let tests = Runner::new(root, Gate::Local);
        let services = Services { pulls: &pulls, tests: &tests };
        assert_eq!(format!("{services:?}"), "Services { .. }");
        assert_eq!(format!("{services:#?}"), "Services { .. }", "with no field, `#` adds no lines");
    }

    // Goal: `task/<id>` names its task; issues, other branches and forks name none.
    #[test]
    fn branches_name_their_task() {
        assert_eq!(task_of_branch("task/a-1"), Some("a-1"));
        for branch in ["task/issue-7", "task/", "task/A", "policy/x", "owner:task/a", "a"] {
            assert_eq!(task_of_branch(branch), None, "{branch}");
        }
    }
}
