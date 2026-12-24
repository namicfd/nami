//! Setting `passes` end to end (ADR-20261129-1827): `check-pr` and `test`, against real git
//! checkouts, with GitHub's pull requests and the test runner from fakes, and the real runner
//! with a stand-in for Bazel.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, process};

use xtask::task::acceptance::{Acceptance, BAZEL, Gate, LOGS, Runner, TESTS_QUERY};
use xtask::task::passes::{self, PullHead, Pulls, Services};
use xtask::task::plan::Task;

/// GitHub's pull requests: fixed heads, and a log of the PRs asked about.
#[derive(Default)]
struct FakePulls {
    heads: BTreeMap<u32, PullHead>,
    asked: RefCell<Vec<u32>>,
}

impl Pulls for FakePulls {
    fn head(&self, number: u32) -> Result<PullHead, String> {
        self.asked.borrow_mut().push(number);
        self.heads.get(&number).cloned().ok_or_else(|| format!("no pull request #{number}"))
    }
}

/// A test runner with a fixed verdict per task, which logs each task it ran with its
/// acceptance names. A `short` runner drops the last verdict, as a broken runner might.
#[derive(Default)]
struct FakeTests {
    failing: Vec<String>,
    short: bool,
    ran: RefCell<Vec<String>>,
}

impl Acceptance for FakeTests {
    fn check(&self, tasks: &[&Task]) -> Result<Vec<Result<(), String>>, String> {
        let checked = tasks.iter().map(|task| {
            self.ran.borrow_mut().push(format!(
                "{}={}",
                task.identifier,
                task.acceptance.join(",")
            ));
            if self.failing.contains(&task.identifier) {
                Err("a test failed".to_owned())
            } else {
                Ok(())
            }
        });
        let mut verdicts: Vec<Result<(), String>> = checked.collect();
        if self.short {
            let _: Option<Result<(), String>> = verdicts.pop();
        }
        Ok(verdicts)
    }
}

fn git(directory: &Path, arguments: &[&str]) -> String {
    let ran = Command::new("git").args(arguments).current_dir(directory).output();
    let output = ran.expect("git runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {arguments:?} failed: {stderr}");
    String::from_utf8(output.stdout).expect("git prints UTF-8").trim().to_owned()
}

const TASKS: &str = "docs/exec-plans/active/p/tasks.json";

/// Whether a task of the plan passes: its `passes` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    /// `passes` is false.
    Open,
    /// `passes` is true.
    Passing,
}

/// The plan, one field per line as the plans write it: `a`, and `b`, which depends on `a`.
fn tasks_json(a_status: Status, b_status: Status) -> String {
    let task = |task_id: &str, depends: &str, status: Status| {
        let passes = status == Status::Passing;
        format!(
            "    {{\n      \"id\": \"{task_id}\",\n      \"title\": \"Task {task_id}\",\n      \
             \"depends_on\": [{depends}],\n      \"owner_paths\": [\"src/{task_id}\"],\n      \
             \"acceptance\": [\"{task_id}::works\"],\n      \"passes\": {passes}\n    }}"
        )
    };
    format!(
        "{{\n  \"tasks\": [\n{},\n{}\n  ]\n}}\n",
        task("a", "", a_status),
        task("b", "\"a\"", b_status)
    )
}

/// A clone holding the committed plan, with `a` passing or not, as `a_status` says. Returns the
/// scratch directory, the clone and the plan's commit.
fn setup(name: &str, a_status: Status) -> (PathBuf, PathBuf, String) {
    let root = env::temp_dir().join(format!("nami-passes-{name}-{}", process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("a stale temporary directory is removable");
    }
    let clone = root.join("clone");
    fs::create_dir_all(clone.join("docs/exec-plans/active/p")).expect("writable");
    let _: String = git(&clone, &["init", "--quiet"]);
    for (key, value) in [("user.name", "tester"), ("user.email", "t@example.invalid")] {
        let _: String = git(&clone, &["config", key, value]);
    }
    let _: String = git(&clone, &["config", "commit.gpgsign", "false"]);
    let plan = "docs/exec-plans/active/p/plan.md";
    fs::write(clone.join(plan), "# Plan\n### a\n### b\n").expect("plan.md is written");
    fs::write(clone.join(TASKS), tasks_json(a_status, Status::Open)).expect("written");
    let base = commit(&clone, "plan");
    (root, clone, base)
}

/// Deletes a test's temporary directory when dropped, also while a test panics on purpose.
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        // A failure to delete scratch space changes no result, so it is reported, not raised:
        // a panic while unwinding would abort the test binary.
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot delete {}: {error}", self.0.display());
        }
    }
}

fn commit(clone: &Path, message: &str) -> String {
    let _: String = git(clone, &["add", "--all"]);
    let _: String = git(clone, &["commit", "--quiet", "--allow-empty", "-m", message]);
    git(clone, &["rev-parse", "HEAD"])
}

/// Task `a`'s work and its flip, in one commit, as its PR has them.
fn finish_a(clone: &Path, message: &str) -> String {
    fs::create_dir_all(clone.join("src/a")).expect("writable");
    fs::write(clone.join("src/a/lib.rs"), "// a\n").expect("written");
    fs::write(clone.join(TASKS), tasks_json(Status::Passing, Status::Open)).expect("written");
    commit(clone, message)
}

fn head(branch: &str) -> PullHead {
    PullHead { branch: branch.to_owned(), author: "nami-agent[bot]".to_owned() }
}

fn check(clone: &Path, pulls: &FakePulls, tests: &FakeTests, arguments: &[&str]) -> String {
    match passes::execute(clone, Services { pulls, tests }, arguments) {
        Ok(output) => format!("ok: {output}"),
        Err(error) => format!("error: {error}"),
    }
}

// Goal: a PR sets `passes` only on its own task, the one its branch `task/<id>` names, and
// only when the tests that the base names for that task pass in this run. Every other branch,
// another task's, an issue's, a new task and failing tests are refused, and no test runs unless
// the rest holds. The flip in the task's own tasks.json is no owner-path warning.
#[test]
fn check_pr_lets_a_task_set_only_its_own_passes() {
    let (root, clone, base) = setup("own", Status::Open);
    let _cleanup = Cleanup(root);
    let _: String = finish_a(&clone, "Do a");
    let offline = FakePulls::default();
    let tests = FakeTests::default();
    let accepted = check(&clone, &offline, &tests, &["check-pr", &base, "task/a"]);
    assert_eq!(
        accepted,
        "ok: `a` sets its own `passes`: its acceptance tests passed in this run\n"
    );
    assert_eq!(*tests.ran.borrow(), ["a=a::works"], "a's tests ran in this run");

    let rejected = |runner: &FakeTests, branch: &str, reason: &str| {
        let output = check(&clone, &offline, runner, &["check-pr", &base, branch]);
        assert!(output.starts_with("error: "), "{reason}: {output}");
        assert!(output.contains(reason), "{reason}: {output}");
        assert!(output.contains("only its own task's `passes`"), "{output}");
    };
    for branch in ["task/b", "feature/a", "task/issue-3", "task/"] {
        rejected(&tests, branch, &format!("comes from `{branch}`; only a PR from `task/a`"));
    }
    let failing = FakeTests { failing: vec!["a".to_owned()], ..FakeTests::default() };
    rejected(&failing, "task/a", "`a` does not pass: a test failed");

    fs::write(clone.join(TASKS), tasks_json(Status::Passing, Status::Passing)).expect("written");
    let _: String = commit(&clone, "Do a and b");
    rejected(&tests, "task/a", "sets `passes` on `b`, but comes from `task/a`");
    let weakened = tasks_json(Status::Passing, Status::Open).replace("a::works", "a::nothing");
    fs::write(clone.join(TASKS), weakened).expect("written");
    let _: String = commit(&clone, "Do a with weaker tests");
    let own = check(&clone, &offline, &tests, &["check-pr", &base, "task/a"]);
    assert!(own.starts_with("ok: "), "{own}");
    assert_eq!(tests.ran.borrow().last().map(String::as_str), Some("a=a::works"), "base's tests");
    assert!(own.contains("warning: `docs/exec-plans/active/p/tasks.json` is outside"), "{own}");
    assert!(own.contains("warning: the acceptance names of `a` change"), "{own}");
    assert!(offline.asked.borrow().is_empty(), "nothing asks GitHub outside the queue");
}

// Goal: requested work on `req/<slug>` (ADR-20261202-0629) needs no task: a change that sets
// no `passes`, here to a file that no task's `owner_paths` cover, is accepted with no warning
// and runs no test; it sets no task's `passes` either, since only a task's own branch may.
#[test]
fn check_pr_accepts_requested_work_but_no_flip_from_it() {
    let (root, clone, base) = setup("requested", Status::Open);
    let _cleanup = Cleanup(root);
    fs::create_dir_all(clone.join("src/x")).expect("writable");
    fs::write(clone.join("src/x/lib.rs"), "// x\n").expect("written");
    let _: String = commit(&clone, "Requested change");
    let tests = FakeTests::default();
    let requested = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "req/x"]);
    assert_eq!(requested, "ok: ", "no warning, no refusal");
    assert!(tests.ran.borrow().is_empty(), "nothing ran");
    let _: String = finish_a(&clone, "Do a from a requested branch");
    let flip = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "req/a"]);
    assert!(flip.starts_with("error: "), "{flip}");
    assert!(flip.contains("comes from `req/a`"), "{flip}");
    assert!(tests.ran.borrow().is_empty(), "nothing ran");
}

// Goal: a task that passes is never set back to false, from any branch, its own included; a
// new task that already passes is refused too.
#[test]
fn check_pr_never_sets_passes_back_or_starts_a_task_done() {
    let (root, clone, base) = setup("back", Status::Passing);
    let _cleanup = Cleanup(root);
    fs::write(clone.join(TASKS), tasks_json(Status::Open, Status::Open)).expect("written");
    let _: String = commit(&clone, "Reopen a");
    let tests = FakeTests::default();
    for branch in ["task/a", "feature"] {
        let output = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, branch]);
        assert!(output.contains("error: `a` passes at the base and not after"), "{output}");
    }
    let task_c = ",\n    {\n      \"id\": \"c\",\n      \"title\": \"Task c\",\n      \
                  \"depends_on\": [],\n      \"owner_paths\": [\"src/c\"],\n      \
                  \"acceptance\": [\"c::works\"],\n      \"passes\": true\n    }\n  ]";
    let text = tasks_json(Status::Passing, Status::Open).replace("\n  ]", task_c);
    fs::write(clone.join(TASKS), text).expect("written");
    let _: String = commit(&clone, "Add c, done");
    let new = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "task/c"]);
    assert!(new.contains("error: `c` is new in this change"), "{new}");
    assert!(tests.ran.borrow().is_empty(), "nothing ran");
}

// Goal: removing or renaming a task that passes is a reopening too, refused from any branch;
// moving its plan from `active/` to `completed/` keeps the task, and passes.
#[test]
fn check_pr_refuses_removing_or_renaming_a_done_task_but_not_completing_its_plan() {
    let (root, clone, _) = setup("removed", Status::Passing);
    let _cleanup = Cleanup(root);
    fs::write(clone.join(TASKS), tasks_json(Status::Passing, Status::Passing)).expect("written");
    let base = commit(&clone, "b is done too");
    let tests = FakeTests::default();
    let refused = |reason: &str| {
        let output = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "feature"]);
        assert!(
            output.contains("error: `a` passes at the base and not after"),
            "{reason}: {output}"
        );
    };
    let only_b = "{\"tasks\": [{\"id\": \"b\", \"title\": \"Task b\", \"depends_on\": [], \
                  \"owner_paths\": [\"src/b\"], \"acceptance\": [\"b::works\"], \
                  \"passes\": true}]}\n";
    fs::write(clone.join(TASKS), only_b).expect("written");
    let _: String = commit(&clone, "Remove a");
    refused("removed");
    let renamed = tasks_json(Status::Passing, Status::Passing)
        .replacen("true", "false", 1)
        .replace("\"a\"", "\"a2\"");
    fs::write(clone.join(TASKS), renamed).expect("written");
    let _: String = commit(&clone, "Rename a to a2");
    refused("renamed");

    fs::write(clone.join(TASKS), tasks_json(Status::Passing, Status::Passing)).expect("written");
    let _: String = commit(&clone, "Undo");
    fs::create_dir_all(clone.join("docs/exec-plans/completed")).expect("writable");
    let _: String = git(&clone, &["mv", "docs/exec-plans/active/p", "docs/exec-plans/completed/p"]);
    let _: String = commit(&clone, "Complete plan p");
    let moved = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "feature"]);
    assert_eq!(moved, "ok: ", "completing a plan keeps its tasks");
    assert!(tests.ran.borrow().is_empty(), "nothing ran");
}

// Goal: a task's PR cannot pass before the dependencies that the base gives it, not even by
// dropping them from its own `depends_on`; no test runs then.
#[test]
fn check_pr_keeps_the_bases_dependencies() {
    let (root, clone, base) = setup("dependencies", Status::Open);
    let _cleanup = Cleanup(root);
    let dropped = tasks_json(Status::Open, Status::Passing).replace("[\"a\"]", "[]");
    fs::write(clone.join(TASKS), dropped).expect("written");
    let _: String = commit(&clone, "Do b without a");
    let tests = FakeTests::default();
    let output = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "task/b"]);
    assert!(
        output.contains("error: `b` depends on `a` at the base, which does not pass"),
        "{output}"
    );
    assert!(tests.ran.borrow().is_empty(), "nothing ran");
}

// Goal: a plan change that drops a dependency on a task that does not pass is not refused,
// since re-planning does that on purpose, but `check-pr` warns about it; and the next PR's
// flip is judged on the new plan, as ADR-20261129-1827's known gap says.
#[test]
fn check_pr_warns_when_a_plan_change_drops_an_open_dependency() {
    let (root, clone, base) = setup("dropped", Status::Open);
    let _cleanup = Cleanup(root);
    let dropped = tasks_json(Status::Open, Status::Open).replace("[\"a\"]", "[]");
    fs::write(clone.join(TASKS), &dropped).expect("written");
    let replanned = commit(&clone, "Re-plan: b no longer needs a");
    let tests = FakeTests::default();
    let plan = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "plan/x"]);
    let warning = "ok: warning: `b` no longer depends on `a`, which does not pass";
    assert!(plan.starts_with(warning), "{plan}");
    fs::write(
        clone.join(TASKS),
        tasks_json(Status::Open, Status::Passing).replace("[\"a\"]", "[]"),
    )
    .expect("written");
    let _: String = commit(&clone, "Do b");
    let flip = check(&clone, &FakePulls::default(), &tests, &["check-pr", &replanned, "task/b"]);
    assert!(flip.starts_with("ok: `b` sets its own"), "judged on the new plan: {flip}");
}

// Goal: a stray tasks.json at the base, outside `active/<plan>/` and `completed/<plan>/`, that
// marks the task as passing does not make its real flip look done: its tests still run.
#[test]
fn check_pr_ignores_a_stray_tasks_file_at_the_base() {
    let (root, clone, _) = setup("stray", Status::Open);
    let _cleanup = Cleanup(root);
    fs::create_dir_all(clone.join("docs/exec-plans/stray")).expect("writable");
    fs::write(
        clone.join("docs/exec-plans/stray/tasks.json"),
        tasks_json(Status::Passing, Status::Open),
    )
    .expect("written");
    let base = commit(&clone, "A stray plan file");
    let _: String = finish_a(&clone, "Do a");
    let tests = FakeTests::default();
    let failing = FakeTests { failing: vec!["a".to_owned()], ..FakeTests::default() };
    let own = check(&clone, &FakePulls::default(), &tests, &["check-pr", &base, "task/a"]);
    assert!(own.starts_with("ok: `a` sets its own"), "{own}");
    assert_eq!(*tests.ran.borrow(), ["a=a::works"], "a's tests ran despite the stray file");
    let refused = check(&clone, &FakePulls::default(), &failing, &["check-pr", &base, "task/a"]);
    assert!(refused.contains("`a` does not pass"), "{refused}");
}

// Goal: a runner that returns no verdict for the flipped task never lets the flip through:
// `check-pr` panics on it instead.
#[test]
#[should_panic(expected = "one verdict for the one flipped task")]
fn check_pr_panics_on_too_few_verdicts() {
    let (root, clone, base) = setup("short", Status::Open);
    let _cleanup = Cleanup(root);
    let _: String = finish_a(&clone, "Do a");
    let short = FakeTests { short: true, ..FakeTests::default() };
    let output = check(&clone, &FakePulls::default(), &short, &["check-pr", &base, "task/a"]);
    assert!(output.is_empty(), "check-pr returned instead of panicking: {output}");
}

// Goal: in the merge queue, the PR comes from the queue branch's name, GitHub gives its head,
// and each entry is judged on its own squashed commit: a's flip passes behind another PR, a PR
// behind it is not taken for one that sets `passes`, and a task's PR behind it that leaves its
// own `passes` false is refused.
#[test]
fn check_pr_judges_each_queue_entry_on_its_own_commit() {
    let (root, clone, group_base) = setup("queue", Status::Open);
    let _cleanup = Cleanup(root);
    fs::write(clone.join("other.txt"), "x").expect("written");
    let _: String = commit(&clone, "Another PR (#6)");
    let _: String = finish_a(&clone, "Do a (#7)");
    let tests = FakeTests::default();
    let listed = [(6, head("feature")), (7, head("task/a")), (8, head("docs/x"))];
    let heads = listed.into_iter().chain([(10, head("task/b"))]);
    let github = FakePulls { heads: heads.collect(), ..FakePulls::default() };
    let queue = |pull: u32| format!("gh-readonly-queue/main/pr-{pull}-{group_base}");
    let own = check(&clone, &github, &tests, &["check-pr", &group_base, &queue(7), ""]);
    assert!(own.starts_with("ok: `a` sets its own"), "{own}");
    let wrong = check(&clone, &github, &tests, &["check-pr", &group_base, &queue(6), ""]);
    assert!(wrong.contains("comes from `feature`"), "no own commit, so the group: {wrong}");
    let unknown = check(&clone, &github, &tests, &["check-pr", &group_base, &queue(9), ""]);
    assert!(unknown.contains("cannot read pull request #9"), "{unknown}");

    fs::write(clone.join("later.txt"), "y").expect("written");
    let _: String = commit(&clone, "A later PR (#8)");
    github.asked.borrow_mut().clear();
    let later = check(&clone, &github, &tests, &["check-pr", &group_base, &queue(8), ""]);
    assert_eq!(later, "ok: ", "the flip ahead of #8 is not #8's");
    assert_eq!(*github.asked.borrow(), [8], "an entry that sets no passes names its branch too");
    // `HEAD` is the later PR's own commit, not a's, so a's entry is judged from the group base,
    // which sees the flip; `HEAD^1`, a's own commit, would see none.
    let behind = check(&clone, &github, &tests, &["check-pr", &group_base, &queue(7), ""]);
    assert!(behind.starts_with("ok: `a` sets its own"), "judged from the group: {behind}");

    fs::create_dir_all(clone.join("src/b")).expect("writable");
    fs::write(clone.join("src/b/lib.rs"), "// b\n").expect("written");
    let _: String = commit(&clone, "Part of b (#10)");
    let unset = check(&clone, &github, &tests, &["check-pr", &group_base, &queue(10), ""]);
    let refusal = "error: error: this PR from `task/b` leaves `passes` of `b` false";
    assert!(unset.starts_with(refusal), "a's flip ahead of #10 is not b's: {unset}");
    let _: String = commit(&clone, "A PR that GitHub cannot name (#11)");
    let lost = check(&clone, &github, &tests, &["check-pr", &group_base, &queue(11), ""]);
    assert!(lost.contains("cannot read pull request #11"), "sets no passes, still fails: {lost}");
    let error = check(&clone, &github, &tests, &["check-pr", &group_base, "task/a", "x"]);
    assert!(error.contains("`x` is not a pull request number"), "{error}");
}

// Goal: a queue entry whose own commit cannot be read is an error, never the group base:
// `HEAD` missing, and a `HEAD` that names the entry but has no parent.
#[test]
fn own_base_fails_when_head_or_its_parent_is_unreadable() {
    let root = env::temp_dir().join(format!("nami-passes-unreadable-{}", process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("a stale temporary directory is removable");
    }
    let _cleanup = Cleanup(root.clone());
    fs::create_dir_all(&root).expect("writable");
    let _: String = git(&root, &["init", "--quiet"]);
    for (key, value) in [("user.name", "tester"), ("user.email", "t@example.invalid")] {
        let _: String = git(&root, &["config", key, value]);
    }
    let _: String = git(&root, &["config", "commit.gpgsign", "false"]);
    let group_base = "0".repeat(40);
    let queue = format!("gh-readonly-queue/main/pr-7-{group_base}");
    let unborn = passes::own_base(&root, &group_base, &queue);
    let no_head = unborn.expect_err("no commit, so no HEAD");
    assert!(no_head.starts_with("cannot read HEAD: git failed: git log"), "{no_head}");
    let _: String = commit(&root, "Do a (#7)");
    let orphan = passes::own_base(&root, &group_base, &queue);
    let no_parent = orphan.expect_err("a root commit has no parent");
    assert!(no_parent.starts_with("cannot read HEAD: git failed: git rev-parse"), "{no_parent}");
}

// Goal: on `pull_request` events the head comes from the event, so nothing asks GitHub: the
// task's own branch in this repository may set its `passes`, a fork's branch of that name may
// not, and an event without its fields is refused.
#[test]
fn check_pr_takes_the_head_from_the_event() {
    let (root, clone, base) = setup("event", Status::Open);
    let _cleanup = Cleanup(root);
    let _: String = finish_a(&clone, "Do a");
    let offline = FakePulls::default();
    let tests = FakeTests::default();
    let event = |branch: &str, author: &str, head_repository: &str, pull: &str| {
        let arguments = [
            "check-pr",
            &base,
            branch,
            pull,
            "--author",
            author,
            "--head-repo",
            head_repository,
            "--repo",
            "o/n",
        ];
        check(&clone, &offline, &tests, &arguments)
    };
    let own = event("task/a", "nami-agent[bot]", "o/n", "12");
    assert!(own.starts_with("ok: `a` sets its own"), "{own}");
    let fork = event("task/a", "someone", "x/n", "12");
    assert!(fork.contains("comes from `x:task/a`"), "{fork}");
    let deleted = event("task/a", "someone", "", "12");
    assert!(deleted.contains("comes from `(unknown):task/a`"), "{deleted}");
    let empty = event("task/a", "", "o/n", "12");
    assert!(empty.contains("names no repository, author or branch"), "{empty}");
    let unnumbered = event("task/a", "a", "o/n", "");
    assert!(unnumbered.contains("the event's PR needs its number"), "{unnumbered}");
    assert!(offline.asked.borrow().is_empty(), "the event is enough");
}

// Goal: a PR from `task/<id>` that leaves its task's `passes` false is refused, from the event
// as from the branch name, because the merge deletes the branch and the task would be ready
// again; the refusal names the way out, a release. An issue's branch, a plan change, any other
// branch, a fork's `task/<id>`, a task that already passes and a task that is not in the base's
// plans set no `passes` and pass.
#[test]
fn check_pr_refuses_a_task_pr_that_leaves_its_passes_unset() {
    let (root, clone, base) = setup("unset", Status::Passing);
    let _cleanup = Cleanup(root);
    fs::create_dir_all(clone.join("src/b")).expect("writable");
    fs::write(clone.join("src/b/lib.rs"), "// b\n").expect("written");
    let _: String = commit(&clone, "Part of b");
    let offline = FakePulls::default();
    let tests = FakeTests::default();
    let refusal = "error: error: this PR from `task/b` leaves `passes` of `b` false";
    let own = check(&clone, &offline, &tests, &["check-pr", &base, "task/b"]);
    assert!(own.starts_with(refusal), "{own}");
    assert!(own.contains("ready again"), "{own}");
    assert!(own.contains("`cargo xtask task release b`"), "{own}");
    let event = |head_repository: &str| {
        let event_arguments = ["check-pr", &base, "task/b", "12", "--author", "a"];
        let arguments = [&event_arguments[..], &["--head-repo", head_repository, "--repo", "o/n"]];
        check(&clone, &offline, &tests, &arguments.concat())
    };
    assert!(event("o/n").starts_with(refusal), "the event's branch is the task's");
    assert_eq!(event("x/n"), "ok: ", "a fork's `task/b` is not the task's branch");
    for branch in ["task/issue-3", "plan/p", "feature", "task/a", "task/c", ""] {
        let other = check(&clone, &offline, &tests, &["check-pr", &base, branch]);
        let only_warnings = other.lines().skip(1).all(|line| line.starts_with("warning: "));
        assert!(other.starts_with("ok: "), "{branch} need not set passes: {other}");
        assert!(only_warnings, "{branch} need not set passes: {other}");
    }
    assert!(tests.ran.borrow().is_empty(), "no flip, so no acceptance test runs");
    assert!(offline.asked.borrow().is_empty(), "nothing asks GitHub outside the queue");
}

// Goal: `test <id>` runs one task's acceptance tests and says whether its PR may set
// `passes`; an unknown task is an error.
#[test]
fn test_runs_one_tasks_acceptance_tests() {
    let (root, clone, _) = setup("test", Status::Open);
    let _cleanup = Cleanup(root);
    let tests = FakeTests::default();
    let passing = check(&clone, &FakePulls::default(), &tests, &["test", "a"]);
    assert!(passing.starts_with("ok: `a` passes"), "{passing}");
    let failing = FakeTests { failing: vec!["b".to_owned()], ..FakeTests::default() };
    let output = check(&clone, &FakePulls::default(), &failing, &["test", "b"]);
    assert_eq!(output, "error: `b` does not pass: a test failed");
    let unknown = check(&clone, &FakePulls::default(), &tests, &["test", "zz"]);
    assert!(unknown.contains("no task `zz`"), "{unknown}");
}

/// The stand-in for `bazel/bazel.sh`: it answers the query for the tests with three targets of
/// a made-up package, `fixture`, and its test run writes the log of each target it is given, and
/// fails when one of them is `red_test`. It appends each command line to `calls`, and fails when
/// a variable that no build may inherit reaches it.
const FAKE_BAZEL: &str = r#"#!/bin/sh
set -eu
if [ -n "${GH_TOKEN:-}${BAZEL:-}${RUSTUP_TOOLCHAIN:-}" ]; then
  echo "a withheld variable reached Bazel" >&2
  exit 1
fi
echo "$*" >> calls
if [ "$1" = query ]; then
  echo //crates/fixture:fixture_unit_test
  echo //crates/fixture:outer_test
  echo //crates/fixture:red_test
  exit 0
fi
code=0
for label in "$@"; do
  case "$label" in
    *:fixture_unit_test) text="test tests::good ... ok
test tests::skipped ... ignored, slow" ;;
    *:outer_test) text="test outer_good ... ok" ;;
    *:red_test) text="test fine ... ok
test bad ... FAILED"; code=3 ;;
    *) continue ;;
  esac
  log=".bazel/testlogs/crates/fixture/${label##*:}"
  mkdir -p "$log"
  echo "$text" > "$log/test.log"
done
exit "$code"
"#;

/// A checkout with only [`FAKE_BAZEL`], below `root`.
fn fake_checkout(root: &Path) -> PathBuf {
    let checkout = root.join("checkout");
    let script = checkout.join(BAZEL);
    fs::create_dir_all(script.parent().expect("a directory")).expect("writable");
    assert!(FAKE_BAZEL.contains(LOGS), "the stand-in writes the logs where the runner reads");
    fs::write(&script, FAKE_BAZEL).expect("written");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");
    checkout
}

fn task(task_id: &str, acceptance: &[&str]) -> Task {
    Task {
        identifier: task_id.to_owned(),
        title: task_id.to_owned(),
        depends_on: Vec::new(),
        owner_paths: Vec::new(),
        acceptance: acceptance.iter().map(|&name| name.to_owned()).collect(),
        passes: false,
        file: PathBuf::from(TASKS),
        active: true,
    }
}

// Goal: the real runner passes a task only when every name it lists names a test that ran and
// passed, in a library or an integration test; a failing, missing, ignored or partial name
// fails, and so does a name of no target, which runs nothing. It runs each target that may hold
// a name in the gate's configuration, and a target that fails fails the task, whichever of its
// tests failed. Method: a stand-in for Bazel, which logs how it is called.
#[test]
fn only_names_that_ran_and_passed_pass() {
    let root = env::temp_dir().join(format!("nami-passes-runner-{}", process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("a stale temporary directory is removable");
    }
    let checkout = fake_checkout(&root);
    let _cleanup = Cleanup(root);
    let tasks = [
        task("both", &["fixture::tests::good", "fixture::outer::outer_good"]),
        task("failing", &["fixture::tests::good", "fixture::red::bad"]),
        task("beside", &["fixture::red::fine"]),
        task("missing", &["fixture::tests::gone"]),
        task("ignored", &["fixture::tests::skipped"]),
        task("partial", &["fixture::tests"]),
        task("nowhere", &["fixture::tests::good", "gone::tests::good"]),
    ];
    let chosen: Vec<&Task> = tasks.iter().collect();
    let runner = Runner::new(&checkout, Gate::Full);
    let verdicts = runner.check(&chosen).expect("the stand-in lists the tests");
    assert_eq!(verdicts.len(), tasks.len(), "one verdict per task");
    assert_eq!(verdicts[0], Ok(()), "both tests passed");
    for (failed, name) in verdicts[1..3].iter().zip(["failing", "beside"]) {
        let error = failed.as_ref().expect_err("its target fails");
        assert!(error.contains(&format!("acceptance tests of `{name}` failed")), "{error}");
        assert!(error.contains("//crates/fixture:red_test"), "names the target: {error}");
    }
    for verdict in &verdicts[3..] {
        let error = verdict.as_ref().expect_err("no such test runs");
        assert!(error.contains("names no test that ran"), "{error}");
    }
    let calls = fs::read_to_string(checkout.join("calls")).expect("the stand-in was called");
    let lines: Vec<&str> = calls.lines().collect();
    assert_eq!(lines[0], format!("query --noshow_progress {TESTS_QUERY}"), "one query");
    let both = "test --config=check --config=ci //crates/fixture:fixture_unit_test \
                //crates/fixture:outer_test";
    assert_eq!(lines[1], both, "the gate's configuration and both targets");
    assert_eq!(lines.len(), 7, "a run for each task but `nowhere`: {lines:?}");
    assert_eq!(runner.check(&[]), Ok(Vec::new()), "nothing to run");
}
