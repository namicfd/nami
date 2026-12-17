//! `cargo xtask task` commands end to end, against a real git checkout (ADR-0011), with
//! GitHub issues from a fake (ADR-0021).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, iter, process};

use xtask::issue;
use xtask::issue::Draft;
use xtask::issue::github::{Comment, Editor, Edits, GitHub, Issue, LabelEvent, Timestamp};
use xtask::queue::failure;
use xtask::queue::failure::{Failure, Vocabulary};
use xtask::task::acceptance::Acceptance;
use xtask::task::claims::{self, ClaimCommit};
use xtask::task::execute;
use xtask::task::passes::{self, PullHead, Pulls, Services};
use xtask::task::plan::Task;

/// A kind of request that fails alone.
#[derive(PartialEq, Eq)]
enum Partly {
    /// The lookup of a pull request's head.
    Heads,
    /// The listing of the open issues and pull requests.
    Listing,
    /// The reading of who edited an issue.
    Edits,
}

/// GitHub with fixed issues, label events, comments and merge-queue entries, or unreachable.
/// It records whose comments were asked for, the comments posted and the labels removed, and
/// logs each read of an issue's text or edits, by its method's name and the issue's number (0
/// for the listing). The repository has the kind labels and `needs-decision`, unless
/// `needs-decision` is gone.
#[derive(Default)]
struct Fake {
    issues: Vec<Issue>,
    events: Vec<(u32, LabelEvent)>,
    comments: Vec<(u32, Comment)>,
    /// Who edited the issues that anyone edited; nobody edited the others or their comments.
    edits: Vec<(u32, Edits)>,
    /// The issues whose edits cannot be read, while the others' can.
    unreadable_edits: Vec<u32>,
    queued: Vec<u32>,
    /// The pull requests whose head branch is in a fork.
    forks: Vec<u32>,
    /// The one kind of request that fails, if any, while the others work.
    partly_down: Option<Partly>,
    is_down: bool,
    is_label_gone: bool,
    asked: RefCell<Vec<u32>>,
    posted: RefCell<Vec<(u32, String)>>,
    removed: RefCell<Vec<(u32, String)>>,
    reads: RefCell<Vec<(&'static str, u32)>>,
}

impl Fake {
    /// Whether some issue's edits were read, and each such issue's texts were read, the last
    /// time before its first edits: the issue itself, or the listing where the issue was not
    /// read by itself, and its comments, if they were read at all. A caller that reads the edits
    /// first, or a text again after them, fails it. A listing after the edits of an issue read
    /// by itself, such as `claim`'s of the open pull requests, vouches for nothing here.
    fn reads_edits_after_texts(&self) -> bool {
        let reads = self.reads.borrow();
        let first = |kind: &str, number: u32| {
            reads.iter().position(|&(read, issue)| read == kind && issue == number)
        };
        let last = |kind: &str, number: u32| {
            reads.iter().rposition(|&(read, issue)| read == kind && issue == number)
        };
        let listing = reads.iter().rposition(|&(read, _)| read == "open_issues");
        let edited: BTreeSet<u32> =
            reads.iter().filter(|(read, _)| *read == "edits").map(|&(_, number)| number).collect();
        let after_texts = |number: u32| {
            let edits = first("edits", number).expect("its edits were read");
            let text = last("issue", number).or(listing);
            let comments = last("comments", number);
            text.is_some_and(|index| index < edits) && comments.is_none_or(|index| index < edits)
        };
        !edited.is_empty() && edited.into_iter().all(after_texts)
    }
}

impl GitHub for Fake {
    fn issue(&self, number: u32) -> Result<Issue, String> {
        self.reads.borrow_mut().push(("issue", number));
        let found = self.issues.iter().find(|issue| issue.number == number).cloned();
        found.filter(|_| !self.is_down).ok_or_else(|| format!("no issue #{number}"))
    }

    fn open_issues(&self) -> Result<Vec<Issue>, String> {
        self.reads.borrow_mut().push(("open_issues", 0));
        let open = self.issues.iter().filter(|issue| issue.is_open).cloned().collect();
        if self.is_down || self.partly_down == Some(Partly::Listing) {
            Err("GitHub is down".to_owned())
        } else {
            Ok(open)
        }
    }

    fn comments(&self, number: u32) -> Result<Vec<Comment>, String> {
        self.asked.borrow_mut().push(number);
        self.reads.borrow_mut().push(("comments", number));
        let comments = self.comments.iter().filter(|(comment_number, _)| *comment_number == number);
        Ok(comments.map(|(_, comment)| comment.clone()).collect())
    }

    fn label_events(&self, number: u32) -> Result<Vec<LabelEvent>, String> {
        let events = self.events.iter().filter(|(event_number, _)| *event_number == number);
        Ok(events.map(|(_, event)| event.clone()).collect())
    }

    fn edits(&self, read: &Issue, _comments: &[Comment]) -> Result<Edits, String> {
        let number = read.number;
        self.reads.borrow_mut().push(("edits", number));
        let is_unreadable = self.unreadable_edits.contains(&number);
        if self.is_down || self.partly_down == Some(Partly::Edits) || is_unreadable {
            return Err(format!("cannot read who edited #{number}"));
        }
        if let Some((_, edits)) =
            self.edits.iter().find(|(issue_number, _)| *issue_number == number)
        {
            return Ok(edits.clone());
        }
        let comments = self.comments.iter().filter(|(issue_number, _)| *issue_number == number);
        let listed = comments.map(|(_, comment)| (comment.identifier, None)).collect();
        Ok(Edits { title: None, body: None, comments: listed })
    }

    fn create(&self, _title: &str, _body: &str, _labels: &[&str]) -> Result<u32, String> {
        Err("the task commands never file issues".to_owned())
    }

    fn comment(&self, number: u32, body: &str) -> Result<Comment, String> {
        self.posted.borrow_mut().push((number, body.to_owned()));
        let time = Timestamp::parse("2026-11-26T09:00:00Z")?;
        let author = "nami-agent[bot]".to_owned();
        Ok(Comment {
            identifier: 99,
            author,
            body: body.to_owned(),
            created_at: time.clone(),
            updated_at: time,
        })
    }

    fn remove_label(&self, number: u32, label: &str) -> Result<(), String> {
        self.removed.borrow_mut().push((number, label.to_owned()));
        Ok(())
    }

    fn repository_labels(&self) -> Result<Vec<String>, String> {
        let names = ["bug", "docs", "guardrail-gap", "needs-decision"];
        let kept = names.iter().filter(|name| !self.is_label_gone || **name != "needs-decision");
        Ok(kept.map(|name| (*name).to_owned()).collect())
    }

    fn is_queued(&self, number: u32) -> Result<bool, String> {
        if self.is_down {
            Err("GitHub is down".to_owned())
        } else {
            Ok(self.queued.contains(&number))
        }
    }

    fn head_is_here(&self, number: u32) -> Result<bool, String> {
        if self.is_down || self.partly_down == Some(Partly::Heads) {
            Err(format!("cannot read #{number}'s head"))
        } else {
            Ok(!self.forks.contains(&number))
        }
    }
}

/// GitHub's pull requests and the test runner for a `check-pr` that never needs them: a change
/// that sets no `passes`, or one that no pull request is given for.
struct Unasked;

impl Pulls for Unasked {
    fn head(&self, number: u32) -> Result<PullHead, String> {
        Err(format!("no pull request #{number}"))
    }
}

impl Acceptance for Unasked {
    fn check(&self, _tasks: &[&Task]) -> Result<Vec<Result<(), String>>, String> {
        Err("no test runs for a change that sets no task's own passes".to_owned())
    }
}

fn check_pr(clone: &Path, arguments: &[&str]) -> Result<String, String> {
    let services = Services { pulls: &Unasked, tests: &Unasked };
    let mut all = vec!["check-pr"];
    all.extend(arguments);
    passes::execute(clone, services, &all)
}

/// What happened to a released task's local branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalBranch {
    /// It held work, or there was none, and it stays.
    Kept,
    /// It held no work and went with the remote one.
    Deleted,
}

/// What `release` prints for `task_id`, when the untouched local branch went too or not.
fn released(task_id: &str, local: LocalBranch) -> String {
    let also = match local {
        LocalBranch::Deleted => ", and the local one, which held no work",
        LocalBranch::Kept => "",
    };
    format!(
        "released {task_id}: deleted `task/{task_id}` on origin{also}, which closes an open \
         PR from it\n"
    )
}

fn issue(number: u32, author: &str, labels: &[&str]) -> Issue {
    Issue {
        number,
        title: format!("Issue {number}"),
        author: author.to_owned(),
        is_open: true,
        is_pull_request: false,
        labels: labels.iter().map(|label| (*label).to_owned()).collect(),
        body: String::new(),
    }
}

fn git(directory: &Path, arguments: &[&str]) -> String {
    let ran = Command::new("git").args(arguments).current_dir(directory).output();
    let output = ran.expect("git runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {arguments:?} failed: {stderr}");
    String::from_utf8(output.stdout).expect("git prints UTF-8")
}

/// Whether a task of the plan passes: its `passes` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    /// `passes` is false.
    Open,
    /// `passes` is true.
    Passing,
}

/// The plan: `a`, passing or not as `a_status` says, and `b`, which depends on `a` and does not
/// pass.
fn tasks_json(a_status: Status) -> String {
    let a_passes = a_status == Status::Passing;
    format!(
        r#"{{"tasks": [
  {{"id": "a", "title": "Task a", "depends_on": [], "owner_paths": ["src/a"],
    "acceptance": ["a::works"], "passes": {a_passes}}},
  {{"id": "b", "title": "Task b", "depends_on": ["a"], "owner_paths": ["src/b"],
    "acceptance": ["b::works"], "passes": false}}
]}}"#
    )
}

/// A bare remote and one clone holding a committed plan with tasks `a` and `b` (b needs a).
fn setup(name: &str) -> (PathBuf, PathBuf) {
    let root = env::temp_dir().join(format!("nami-task-{name}-{}", process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("a stale temporary directory is removable");
    }
    fs::create_dir_all(&root).expect("temporary directory is writable");
    let _: String = git(&root, &["init", "--quiet", "--bare", "remote.git"]);
    let _: String = git(&root, &["clone", "--quiet", "remote.git", "clone"]);
    let clone = root.join("clone");
    for (key, value) in [("user.name", "tester"), ("user.email", "t@example.invalid")] {
        let _: String = git(&clone, &["config", key, value]);
    }
    let _: String = git(&clone, &["config", "commit.gpgsign", "false"]);
    let plan = clone.join("docs/exec-plans/active/p");
    fs::create_dir_all(&plan).expect("plan directory is writable");
    fs::write(plan.join("plan.md"), "# Plan\n### a\n### b\n").expect("plan.md is written");
    fs::write(plan.join("tasks.json"), tasks_json(Status::Open)).expect("tasks.json is written");
    let _: String = git(&clone, &["add", "."]);
    let _: String = git(&clone, &["commit", "--quiet", "-m", "plan"]);
    assert!(clone.join(".git").exists(), "the clone is a git checkout");
    (root, clone)
}

fn run(clone: &Path, arguments: &[&str]) -> Result<String, String> {
    execute(clone, "origin", &Fake::default(), arguments)
}

/// Commits `.github/CODEOWNERS` naming `@owner` and pushes it as the remote's `main`.
fn push_code_owners(clone: &Path) {
    fs::create_dir_all(clone.join(".github")).expect("directory is writable");
    fs::write(clone.join(".github/CODEOWNERS"), "/x/ @owner\n").expect("file is written");
    let _: String = git(clone, &["add", "."]);
    let _: String = git(clone, &["commit", "--quiet", "-m", "code owners"]);
    let _: String = git(clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
}

// Goal: `issue show` and `issue file` take the code owners from the remote's `main`, not from
// the working tree, and report bad input. Method: a checkout whose staged CODEOWNERS names
// someone else than `main` does.
#[test]
fn issue_commands_trust_the_code_owners_on_main() {
    let (root, clone) = setup("issue-commands");
    let issues =
        vec![issue(3, "owner", &["bug"]), issue(5, "nami-agent[bot]", &["bug", "needs-decision"])];
    let added = LabelEvent {
        label: "needs-decision".to_owned(),
        actor: "nami-agent[bot]".to_owned(),
        added: true,
        created_at: Timestamp::parse("2026-11-26T08:00:00Z").expect("a time"),
    };
    let github = Fake { issues, events: vec![(5, added)], ..Fake::default() };
    let issue_command = |arguments: &[&str]| issue::execute(&clone, "origin", &github, arguments);
    let unknown = issue_command(&["show", "3"]).expect_err("no main yet");
    assert!(unknown.contains("on origin/main"), "{unknown}");
    push_code_owners(&clone);
    fs::write(clone.join(".github/CODEOWNERS"), "/x/ @other\n").expect("file is written");
    let _: String = git(&clone, &["add", "."]);

    let shown = issue_command(&["show", "#3"]).expect("owner is a code owner on main");
    assert!(shown.starts_with("#3 Issue 3\nstate: open\nlabels: bug\nauthor: owner\n"), "{shown}");
    assert!(issue_command(&["show", "x"]).expect_err("bad").contains("not an issue number"));
    assert!(issue_command(&["show", "4"]).expect_err("missing").contains("no issue #4"));

    let draft = root.join("finding.md");
    let finding =
        "# A finding\n\n- Found in: task a\n\n## What happened\n\nX.\n\n## Proposed fix\n\nY.\n";
    fs::write(&draft, finding).expect("draft is written");
    let path = draft.to_string_lossy().into_owned();
    let filed = issue_command(&["file", "--kind", "bug", &path]).expect_err("the fake refuses");
    assert!(filed.contains("never file issues"), "the draft reached GitHub: {filed}");
    fs::write(&draft, "# A finding\n").expect("draft is written");
    let broken = issue_command(&["file", "--kind", "bug", &path]).expect_err("incomplete");
    assert!(broken.contains("the finding needs"), "{broken}");
    let missing = issue_command(&["file", "--kind", "bug", "/no/such/file.md"]);
    assert!(missing.expect_err("missing").contains("cannot read `/no/such/file.md`"));
    assert!(
        issue_command(&["file", "--kind", "bug"]).expect_err("no file").contains("exactly one")
    );
    assert!(issue_command(&["list"]).expect_err("usage").starts_with("usage:"));

    let decision_file = root.join("decision.md");
    fs::write(&decision_file, "Agents may\nremove it.\n").expect("decision is written");
    let decision = decision_file.to_string_lossy().into_owned();
    let decide = |number: &str, author: &str| {
        let options = ["--by", author, "--date", "2026-11-26", "--source", "lead session"];
        issue_command(&[&["decide", number][..], &options, &[decision.as_str()]].concat())
    };
    let other = decide("5", "other").expect_err("`other` is a code owner only in the work tree");
    assert!(other.contains("`other` is not a code owner"), "{other}");
    let owners = decide("3", "owner").expect_err("an owner's issue");
    assert!(owners.contains("#3 was opened by `owner`, not by the bot"), "{owners}");
    assert!(github.posted.borrow().is_empty(), "a refusal posts nothing");
    assert_eq!(
        decide("#5", "@owner"),
        Ok("decided #5: posted the decision record and removed \
         `needs-decision`\n"
            .to_owned())
    );
    let record = "<!-- nami:decision -->\nDecision: Agents may remove it.\nDecided by: @owner, \
                  2026-11-26\nSource: lead session\n";
    assert_eq!(*github.posted.borrow(), [(5, record.to_owned())]);
    assert_eq!(*github.removed.borrow(), [(5, "needs-decision".to_owned())]);
    fs::remove_dir_all(&root).expect("cleanup");
}

/// The label history of issue `number` in which an owner removes the bot's `needs-decision`
/// and asks again, and the bot then removes the label, adds it and removes it at 08:10.
fn reask(number: u32) -> Vec<(u32, LabelEvent)> {
    let steps = [
        ("nami-agent[bot]", "2026-11-26T07:00:00Z"),
        ("owner", "2026-11-26T07:10:00Z"),
        ("owner", "2026-11-26T07:20:00Z"),
        ("nami-agent[bot]", "2026-11-26T07:30:00Z"),
        ("nami-agent[bot]", "2026-11-26T07:40:00Z"),
        ("nami-agent[bot]", "2026-11-26T08:10:00Z"),
    ];
    let event = |step: usize, (actor, time): (&str, &str)| LabelEvent {
        label: "needs-decision".to_owned(),
        actor: actor.to_owned(),
        added: step.is_multiple_of(2),
        created_at: Timestamp::parse(time).expect("a time"),
    };
    steps.into_iter().enumerate().map(|(step, entry)| (number, event(step, entry))).collect()
}

/// Issues for `issues_are_claimed_like_tasks`. Issue 3 is workable; issue 4 is an outsider's;
/// issue 5 waits for a decision; issue 6 is a pull request; issues 8 and 10 are decided, by an
/// owner and by the bot with a record; the bot removed the label of issue 7 before its record,
/// of issue 11 with a non-owner's, and with a valid one that of issue 12, which an owner
/// opened, and of issue 13, which an owner labelled. Issue 14's record is from the second of
/// the addition. Each label was added at 08:00 and removed at 08:10. Issue 15 has the
/// reviewer's history: an owner removed the bot's label and asked again, and the bot then
/// removed it, added it, recorded a decision and removed it.
fn claimable_issues() -> Fake {
    let pull = Issue { is_pull_request: true, ..issue(6, "nami-agent[bot]", &["bug"]) };
    let parse_time = |time: &str| Timestamp::parse(time).expect("a time");
    let event = |actor: &str, added: bool, time: &str| LabelEvent {
        label: "needs-decision".to_owned(),
        actor: actor.to_owned(),
        added,
        created_at: parse_time(time),
    };
    let round = |number: u32, adder: &str, remover: &str| {
        [
            (number, event(adder, true, "2026-11-26T08:00:00Z")),
            (number, event(remover, false, "2026-11-26T08:10:00Z")),
        ]
    };
    let bot = "nami-agent[bot]";
    Fake {
        issues: vec![
            issue(3, "nami-agent[bot]", &["bug"]),
            issue(4, "outsider", &["bug"]),
            issue(5, "nami-agent[bot]", &["docs", "needs-decision"]),
            pull,
            issue(7, "nami-agent[bot]", &["docs"]),
            issue(8, "owner", &["guardrail-gap"]),
            issue(10, "nami-agent[bot]", &["bug"]),
            issue(11, "nami-agent[bot]", &["bug"]),
            issue(12, "owner", &["bug"]),
            issue(13, bot, &["bug"]),
            issue(14, bot, &["bug"]),
            issue(15, bot, &["bug"]),
        ],
        events: [
            &round(7, bot, bot)[..],
            &round(8, "owner", "owner"),
            &round(10, bot, bot),
            &round(11, bot, bot),
            &round(12, bot, bot),
            &round(13, "owner", bot),
            &round(14, bot, bot),
            &reask(15),
        ]
        .concat(),
        comments: claimable_records(),
        ..Fake::default()
    }
}

/// The bot's decision records on the issues of [`claimable_issues`].
fn claimable_records() -> Vec<(u32, Comment)> {
    let parse_time = |time: &str| Timestamp::parse(time).expect("a time");
    let record = |decider: &str, time: &str| Comment {
        identifier: 1,
        author: "nami-agent[bot]".to_owned(),
        body: format!(
            "<!-- nami:decision -->\nDecision: Go.\nDecided by: @{decider}, 2026-11-26\n\
             Source: lead session\n"
        ),
        created_at: parse_time(time),
        updated_at: parse_time(time),
    };
    // Issue 7's record does not count: it was posted after the removal.
    let late = "2026-11-26T08:11:00Z";
    let time = "2026-11-26T08:10:00Z";
    vec![
        (7, record("owner", late)),
        (10, record("owner", time)),
        (11, record("outsider", time)),
        (12, record("owner", time)),
        (13, record("owner", time)),
        (14, record("owner", "2026-11-26T08:00:00Z")),
        (15, record("owner", time)),
    ]
}

// Goal: an issue is listed, claimed, shown and released like a task, but only if agents may
// work on it: an open issue by the bot or a code owner, with one kind label and no pending
// decision. When GitHub is down, `ready` fails and still names the plan tasks.
#[test]
fn issues_are_claimed_like_tasks() {
    let (root, clone) = setup("issues");
    push_code_owners(&clone);
    let mut github = claimable_issues();
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let both = "a\tTask a\nissue-3\tIssue 3\nissue-8\tIssue 8\nissue-10\tIssue 10\n";
    assert_eq!(task(&github, &["ready"]), Ok(both.to_owned()), "plan tasks, then issues");
    let asked = [7, 10, 11, 14];
    assert_eq!(*github.asked.borrow(), asked, "comments matter only for the bot's own labels");
    assert!(github.reads_edits_after_texts(), "`ready` reads the edits after the texts");

    for (task_id, reason) in [
        ("issue-4", "neither the bot nor a code owner"),
        ("issue-5", "waits for the maintainer's decision"),
        ("issue-6", "is a pull request"),
        ("issue-7", "removed by `nami-agent[bot]` without a decision record"),
        ("issue-11", "`@outsider`, who is not a code owner"),
        ("issue-12", "`owner` opened the issue, so only a code owner lifts `needs-decision`"),
        ("issue-13", "`owner` added `needs-decision` once, so only a code owner lifts it"),
        ("issue-14", "the bot's latest comment before it is not newer than the label"),
        ("issue-15", "`owner` removed `needs-decision` once, so only a code owner lifts it"),
        ("issue-9", "no issue #9"),
        ("issue-x", "is not an issue's ID"),
    ] {
        let error = task(&github, &["claim", task_id]).expect_err("not claimable");
        assert!(error.contains(reason), "{task_id}: {error}");
    }
    github.reads.borrow_mut().clear();
    let claimed = task(&github, &["claim", "issue-3"]).expect("a workable issue");
    assert!(github.reads_edits_after_texts(), "`claim` reads the edits after the issue");
    assert!(claimed.starts_with("claimed issue-3: "), "{claimed}");
    assert!(claimed.contains("Fixes #3"), "{claimed}");
    let again = task(&github, &["claim", "issue-3"]).expect_err("held");
    assert!(again.contains("is claimed by agent: "), "{again}");
    let held = "a\tTask a\nissue-8\tIssue 8\nissue-10\tIssue 10\n";
    assert_eq!(task(&github, &["ready"]), Ok(held.to_owned()), "a held issue is not ready");
    let holding = task(&github, &["status"]).expect("status works");
    assert!(holding.lines().any(|line| line.starts_with("issue-3 ") && line.contains(" claimed ")));

    github.issues[0].is_open = false;
    let closed = task(&github, &["status"]).expect("status works");
    assert!(closed.contains("done: the issue is closed"), "{closed}");
    github.is_down = true;
    let unknown = task(&github, &["status"]).expect("status works without GitHub");
    assert!(unknown.contains("its state is unknown: no issue #3"), "{unknown}");
    let partial = task(&github, &["ready"]).expect_err("an incomplete list fails");
    assert!(partial.contains("GitHub is down"), "{partial}");
    assert!(partial.ends_with("\na\tTask a\n"), "{partial}");
    assert_eq!(
        task(&github, &["release", "issue-3"]),
        Ok(released("issue-3", LocalBranch::Deleted))
    );

    let check = check_pr(&clone, &["HEAD", "task/issue-3"]);
    assert_eq!(check, Ok(String::new()), "an issue has no owner paths to warn about");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: `ready` and `claim` take an issue only while its author or a code owner changed its
// title and body last (ADR-0021): one that the CI app or an outsider edited, that the bot edited
// on an owner's issue, whose editor GitHub does not name, or whose title changed while it was
// read, is neither listed nor claimed, and the claim says why. When who edited an issue cannot be
// read, `ready` fails and leaves it out, and `claim` refuses it.
#[test]
fn issues_that_others_edited_are_not_taken() {
    let (root, clone) = setup("edited-issues");
    push_code_owners(&clone);
    let bot = "nami-agent[bot]";
    let edited_by = |login: &str| Some(Editor::Login(login.to_owned()));
    let edited = |title, body| Edits { title, body, comments: Vec::new() };
    let mut github = Fake {
        issues: [
            (3, bot),
            (4, bot),
            (5, "owner"),
            (6, bot),
            (7, "owner"),
            (8, bot),
            (9, bot),
            (10, bot),
        ]
        .iter()
        .map(|(number, author)| issue(*number, author, &["bug"]))
        .collect(),
        edits: vec![
            (3, edited(None, edited_by(bot))),
            (4, edited(edited_by("nami-ci[bot]"), None)),
            (5, edited(edited_by("owner"), edited_by("owner"))),
            (6, edited(None, edited_by("outsider"))),
            (7, edited(None, edited_by(bot))),
            (8, edited(edited_by(bot), Some(Editor::Unknown))),
            (10, edited(Some(Editor::Changed), None)),
        ],
        ..Fake::default()
    };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let listed = "a\tTask a\nissue-3\tIssue 3\nissue-5\tIssue 5\nissue-9\tIssue 9\n";
    assert_eq!(task(&github, &["ready"]), Ok(listed.to_owned()), "unedited, or by the author");
    for (task_id, reason) in [
        ("issue-4", "#4's title was last changed by `nami-ci[bot]`, who is neither its author"),
        ("issue-6", "#6's body was last changed by `outsider`"),
        ("issue-7", "by `nami-agent[bot]`, who is neither its author `owner` nor a code owner"),
        ("issue-8", "#8's body was last changed by an editor whom GitHub does not name"),
        ("issue-10", "#10's title changed while agents read it"),
    ] {
        let error = task(&github, &["claim", task_id]).expect_err("edited by another");
        let start = format!("cannot claim `{task_id}`: ");
        assert!(error.starts_with(&start), "{task_id}: {error}");
        assert!(error.contains(reason), "{task_id}: {error}");
        assert!(!error.contains(&format!("Issue {}", &task_id[6..])), "never the title: {error}");
    }

    github.partly_down = Some(Partly::Edits);
    let partial = task(&github, &["ready"]).expect_err("unknown edits leave the list incomplete");
    let start = "8 issue(s) left out because their state is unknown or cannot be checked";
    assert!(partial.starts_with(start), "{partial}");
    assert!(partial.ends_with("\na\tTask a\n"), "{partial}");
    let unknown = task(&github, &["claim", "issue-3"]).expect_err("unknown edits refuse it");
    assert_eq!(unknown, "cannot claim `issue-3`: cannot read who edited #3");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: an issue that an open PR by the bot or a code owner says it fixes is held, though no
// claim holds it, as on a `req/<slug>` branch (ADR-20261202-0629, point 5): `ready` leaves it
// out and `claim` says why, whatever closing word the PR uses. A stranger's PR, a closed PR,
// an issue, a closing word in a comment or another issue's number holds nothing; when the
// open PRs cannot be listed, both fail.
#[test]
fn an_issue_that_an_open_pull_request_fixes_is_held() {
    let (root, clone) = setup("fixing-pulls");
    push_code_owners(&clone);
    let pull = |number: u32, author: &str, body: &str| Issue {
        is_pull_request: true,
        body: body.to_owned(),
        ..issue(number, author, &[])
    };
    let mut github = Fake {
        issues: vec![issue(3, "nami-agent[bot]", &["bug"]), pull(40, "outsider", "Fixes #3\n")],
        ..Fake::default()
    };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let listed = "a\tTask a\nissue-3\tIssue 3\n".to_owned();
    let held = "a\tTask a\n".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok(listed.clone()), "a stranger's PR holds nothing");
    let claimed = task(&github, &["claim", "issue-3"]).expect("a stranger's PR holds nothing");
    assert!(claimed.starts_with("claimed issue-3: "), "{claimed}");
    assert_eq!(
        task(&github, &["release", "issue-3"]),
        Ok(released("issue-3", LocalBranch::Deleted))
    );

    let reason = "cannot claim `issue-3`: #40's description closes issue #3: the fix is in \
                  flight and #40's merge closes the issue, so take other work";
    for author in ["nami-agent[bot]", "Owner"] {
        github.issues[1].author = author.to_owned();
        assert_eq!(task(&github, &["ready"]), Ok(held.clone()), "{author}'s PR holds it");
        let refused = task(&github, &["claim", "issue-3"]).expect_err("held");
        assert_eq!(refused, reason, "{author}");
    }
    for (body, why) in [
        ("<!-- Fixes #3 -->\n", "a comment closes nothing"),
        ("Fixes #30\n", "another issue"),
        ("Refs #3\n", "no closing word"),
    ] {
        github.issues[1].body = body.to_owned();
        assert_eq!(task(&github, &["ready"]), Ok(listed.clone()), "{why}");
    }
    github.issues[1].body = "Part of the request.\n\nCloses #3\n".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok(held), "any closing word");
    let by_closes = task(&github, &["claim", "issue-3"]).expect_err("held by `Closes`");
    assert_eq!(by_closes, reason, "the reason quotes none of the description's words");
    github.issues[1].is_pull_request = false;
    assert_eq!(task(&github, &["ready"]), Ok(listed.clone()), "an issue fixes nothing");
    github.issues[1].is_pull_request = true;
    github.issues[1].is_open = false;
    assert_eq!(task(&github, &["ready"]), Ok(listed), "a closed PR is not listed as open");

    github.issues[1].is_open = true;
    github.partly_down = Some(Partly::Listing);
    let unknown = task(&github, &["ready"]).expect_err("the open PRs are unknown");
    let incomplete = "cannot list the issues, so this list is incomplete: GitHub is down";
    assert!(unknown.starts_with(incomplete), "{unknown}");
    assert!(unknown.ends_with("\na\tTask a\n"), "{unknown}");
    let refused = task(&github, &["claim", "issue-3"]).expect_err("the open PRs are unknown");
    let unlisted = "cannot claim `issue-3`: cannot list the open pull requests, so whether one \
                    fixes it is unknown: GitHub is down";
    assert_eq!(refused, unlisted, "never claimed while a fix may be in flight");
    fs::remove_dir_all(&root).expect("cleanup");
}

/// The bot's issue about failed run `run` of PR 45.
fn queue_failure(number: u32, run: u64) -> Issue {
    Issue {
        title: format!("PR #45 failed in the merge queue (run {run})"),
        ..issue(number, "nami-agent[bot]", &["bug"])
    }
}

/// PR 45, open, with the description `body`.
fn pull_45(body: &str) -> Issue {
    Issue { is_pull_request: true, body: body.to_owned(), ..issue(45, "nami-agent[bot]", &[]) }
}

// Goal: the bot's queue-failure issue waits while the PR it names is open and its description
// closes the issue: `ready` leaves it out, `claim` refuses and says why, and `status` shows a
// held claim as waiting (ADR-0021, point 6). A closing word in a comment does not count. A
// closed PR, or a number that is no PR, makes the issue a human's to close; a title by
// someone else than the bot is an ordinary issue.
#[test]
fn queue_failures_wait_for_their_fix() {
    let (root, clone) = setup("queue-failures");
    push_code_owners(&clone);
    let failure = queue_failure(3, 900);
    let listed = format!("a\tTask a\nissue-3\t{}\n", failure.title);
    let mut github =
        Fake { issues: vec![failure, pull_45("Summary.\n\nFixes #3\n")], ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let left_out = "a\tTask a\n".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok(left_out.clone()), "the fix is in flight");
    let refused = task(&github, &["claim", "issue-3"]).expect_err("it waits");
    assert!(refused.contains("#45 says `Fixes #3`: the fix is in flight"), "{refused}");

    github.issues[1].body = "Summary.\n<!-- Fixes #3 -->\n".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok(listed.clone()), "a comment closes nothing");
    github.queued = vec![45];
    assert_eq!(task(&github, &["ready"]), Ok(left_out.clone()), "never push to a queued PR");
    let queued = task(&github, &["claim", "issue-3"]).expect_err("#45 is queued");
    assert!(queued.contains("#45 is in the merge queue, and agents never push"), "{queued}");
    github.queued.clear();
    let claimed = task(&github, &["claim", "issue-3"]).expect("work for an agent");
    assert!(claimed.contains("fix it on #45's own branch"));
    assert!(claimed.contains("keep the claim"));
    github.issues[1].body = "**Fixes #3**".to_owned();
    let status = task(&github, &["status"]).expect("status works");
    assert!(status.contains("; #45 says `Fixes #3`: the fix is in flight"), "{status}");
    let popped = github.issues.pop().expect("the fix");
    let unknown = task(&github, &["status"]).expect("status works");
    assert!(unknown.contains("its fix's state is unknown: no issue #45"), "{unknown}");
    assert_eq!(
        task(&github, &["release", "issue-3"]),
        Ok(released("issue-3", LocalBranch::Deleted))
    );
    github.issues.push(popped);
    assert_eq!(task(&github, &["ready"]), Ok(left_out.clone()), "released, and still waiting");

    github.issues[1].is_open = false;
    assert_eq!(task(&github, &["ready"]), Ok(left_out.clone()), "a closed PR takes no fix");
    let closed = task(&github, &["claim", "issue-3"]).expect_err("a human's");
    assert!(closed.contains("#45 is closed or merged, but issue #3 is still open"), "{closed}");
    github.issues[1] = Issue { is_pull_request: false, is_open: true, ..github.issues[1].clone() };
    assert_eq!(task(&github, &["ready"]), Ok(left_out), "#45 is an issue, not a PR");
    let no_pull = task(&github, &["claim", "issue-3"]).expect_err("a human's");
    assert!(no_pull.contains("#45, which issue #3 names, is not a pull request"), "{no_pull}");
    github.issues[1].is_pull_request = true;
    github.issues[0].author = "owner".to_owned();
    let ordinary = task(&github, &["claim", "issue-3"]).expect_err("#45 still fixes it");
    assert!(ordinary.ends_with("#45's merge closes the issue, so take other work"), "{ordinary}");
    assert!(!ordinary.contains("ADR-0021, point 6"), "no queue failure's reason: {ordinary}");
    github.issues[1].body = "Summary.\n".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok(listed), "only the bot files queue failures");
    let plain = task(&github, &["claim", "issue-3"]).expect("an ordinary issue");
    assert!(plain.contains("work on the branch `task/issue-3`"), "{plain}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: when the open issues cannot be listed, `status` says that a claimed queue failure's
// fix is in an unknown state and why, and still shows a claimed ordinary issue as just claimed.
#[test]
fn status_without_the_open_issues_shows_queue_failures_as_unknown() {
    let (root, clone) = setup("queue-failures-unlisted");
    push_code_owners(&clone);
    let issues =
        vec![queue_failure(3, 900), issue(4, "nami-agent[bot]", &["bug"]), pull_45("Summary.\n")];
    let mut github = Fake { issues, ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    for task_id in ["issue-3", "issue-4"] {
        let claimed = task(&github, &["claim", task_id]).expect("work for an agent");
        assert!(claimed.starts_with(&format!("claimed {task_id}: ")), "{claimed}");
    }
    github.partly_down = Some(Partly::Listing);
    let status = task(&github, &["status"]).expect("status works without the listing");
    let line_of = |task_id: &str| {
        let prefix = format!("{task_id} ");
        let found = status.lines().find(|line| line.starts_with(&prefix));
        found.unwrap_or_else(|| panic!("{task_id} is listed: {status}")).to_owned()
    };
    let failure = line_of("issue-3");
    assert!(failure.contains(" claimed "), "{failure}");
    assert!(failure.ends_with("; its fix's state is unknown: GitHub is down"), "{failure}");
    let ordinary = line_of("issue-4");
    assert!(ordinary.contains(" claimed "), "{ordinary}");
    assert!(!ordinary.contains(';'), "{ordinary}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: without the repository's `needs-decision` label, renamed or deleted, nobody can tell
// which issues wait for a decision: `ready` lists no issue and says why, still naming the plan
// tasks, and `claim` refuses every issue.
#[test]
fn a_missing_decision_label_holds_every_issue() {
    let (root, clone) = setup("label-gone");
    push_code_owners(&clone);
    let github = Fake {
        issues: vec![issue(3, "nami-agent[bot]", &["bug"])],
        is_label_gone: true,
        ..Fake::default()
    };
    let task = |arguments: &[&str]| execute(&clone, "origin", &github, arguments);
    let ready = task(&["ready"]).expect_err("an incomplete list");
    assert!(ready.contains("has no `needs-decision` label: it was renamed or deleted"), "{ready}");
    assert!(ready.ends_with("\na\tTask a\n"), "the plan tasks are still named: {ready}");
    let claim = task(&["claim", "issue-3"]).expect_err("held");
    assert!(claim.contains("cannot claim `issue-3`: the repository has no"), "{claim}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a queue failure of a PR that the bot did not open is held whatever its labels say, so
// lifting `needs-decision` (point 7) never sends agents to push to a human's PR (point 6).
#[test]
fn a_humans_failed_pull_request_is_held_without_the_label() {
    let (root, clone) = setup("queue-failures-human");
    push_code_owners(&clone);
    let human = Issue { author: "owner".to_owned(), ..pull_45("Summary.\n") };
    let github = Fake { issues: vec![queue_failure(3, 900), human], ..Fake::default() };
    let task = |arguments: &[&str]| execute(&clone, "origin", &github, arguments);
    assert_eq!(task(&["ready"]), Ok("a\tTask a\n".to_owned()), "the issue is held");
    let refused = task(&["claim", "issue-3"]).expect_err("a human's PR");
    assert!(refused.contains("#45 was not opened by the bot, so agents never push"), "{refused}");
    let handover =
        "a human rebases it or moves its ADR, re-queues it and closes issue #3 (ADR-0021";
    assert!(refused.contains(handover), "{refused}");
    fs::remove_dir_all(&root).expect("cleanup");
}

/// A fixture whose `main` has the two queue workflows, `ci.yml` and `guardrails.yml`, and
/// whose `origin` stands for `https://github.com/namicfd/nami`, rewritten to the local remote,
/// so that the CI app's issues can be checked; and the vocabulary of that `main`.
fn ci_setup(name: &str) -> (PathBuf, PathBuf, Vocabulary) {
    let (root, clone) = setup(name);
    fs::create_dir_all(clone.join(".github/workflows")).expect("directory is writable");
    let workflow = "name: ci\njobs:\n  gate:\n    name: gate\n";
    fs::write(clone.join(".github/workflows/ci.yml"), workflow).expect("file is written");
    let guardrails = "name: guardrails\njobs:\n  ratchet:\n    name: ratchet\n";
    fs::write(clone.join(".github/workflows/guardrails.yml"), guardrails).expect("file is written");
    let github = "https://github.com/namicfd/nami";
    let local = root.join("remote.git");
    let rewrite = format!("url.{}.insteadOf", local.display());
    let _: String = git(&clone, &["config", "remote.origin.url", github]);
    let _: String = git(&clone, &["config", &rewrite, github]);
    push_code_owners(&clone);
    let vocabulary =
        Vocabulary::load(&clone, "origin/main").expect("main's queue workflows are readable");
    (root, clone, vocabulary)
}

/// The CI app's issue #`number` with the title and body that `queue failed` writes for run
/// `run` of PR 45 in `repository`.
fn ci_failure(vocabulary: &Vocabulary, number: u32, run: u64, repository: &str) -> Issue {
    ci_failure_naming(vocabulary, &CiIssue { number, run, repository }, &[])
}

/// The CI app's queue-failure issue #`number`, for run `run` of PR 45 in `repository`.
struct CiIssue<'a> {
    /// The issue's number.
    number: u32,
    /// The failed merge-queue run.
    run: u64,
    /// The repository's `owner/name`.
    repository: &'a str,
}

/// Like [`ci_failure`], for the issue `issue` that names the open issues `earlier` about PR
/// 45's failures in other merge groups, as `queue failed` writes it when it sees them.
fn ci_failure_naming(vocabulary: &Vocabulary, issue: &CiIssue<'_>, earlier: &[u32]) -> Issue {
    let CiIssue { number, run, repository } = *issue;
    let report = Failure {
        pull: 45,
        author: "nami-agent[bot]".to_owned(),
        group: BTreeSet::new(),
        repository: repository.to_owned(),
        run,
        jobs: Vec::new(),
        earlier: earlier.iter().copied().collect(),
    };
    let finding = failure::finding(&report, vocabulary);
    let draft = Draft::parse(&finding).expect("the finding parses");
    Issue { author: "nami-ci[bot]".to_owned(), body: draft.body, ..queue_failure(number, run) }
}

// Goal: a queue-failure issue that the CI app filed waits for its fix like the bot's, and is
// claimed for the PR's own branch; any other issue by the CI app, also one with the right
// title and a body that `queue failed` did not write, is neither listed nor claimable
// (ADR-0023). Its body is checked against the vocabulary of `main`'s `ci.yml` and
// `guardrails.yml`.
#[test]
fn the_ci_apps_queue_failures_wait_like_the_bots() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-ci");
    let failure = ci_failure(&vocabulary, 3, 900, "namicfd/nami");
    let listed = format!("a\tTask a\nissue-3\t{}\n", failure.title);
    let other = issue(5, "nami-ci[bot]", &["bug"]);
    let tampered = Issue { number: 6, body: failure.body.clone() + "More.\n", ..failure.clone() };
    let foreign = ci_failure(&vocabulary, 7, 901, "attacker/evil");
    let pulls = pull_45("Fixes #3");
    let issues = vec![failure, other, pulls, tampered, foreign];
    let mut github = Fake { issues, ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    assert_eq!(task(&github, &["ready"]), Ok("a\tTask a\n".to_owned()), "#3 waits, #5 is out");
    let refused = task(&github, &["claim", "issue-3"]).expect_err("it waits");
    assert!(refused.contains("#45 says `Fixes #3`: the fix is in flight"), "{refused}");
    for number in ["5", "6", "7"] {
        let untrusted = task(&github, &["claim", &format!("issue-{number}")])
            .expect_err("not what queue failed writes");
        assert!(untrusted.contains("`nami-ci[bot]`, whom agents trust only"), "{untrusted}");
    }
    github.issues[2].body = "Summary.".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok(listed), "no fix in flight: work for an agent");
    let claimed = task(&github, &["claim", "issue-3"]).expect("work for an agent");
    assert!(claimed.contains("fix it on #45's own branch"), "{claimed}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a queue-failure issue, by the CI app or the bot, is work for agents only if its PR
// was opened by the bot and has its branch in this repository; otherwise it is held with a
// reason a human can act on, whatever its labels say (ADR-0023).
#[test]
fn queue_failures_of_other_prs_are_held() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-scope");
    let by_ci = ci_failure(&vocabulary, 3, 900, "namicfd/nami");
    let by_bot = Issue { number: 4, ..queue_failure(4, 950) };
    let human = Issue { author: "owner".to_owned(), ..pull_45("Summary.") };
    let mut github = Fake { issues: vec![by_ci, by_bot, human], ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    assert_eq!(task(&github, &["ready"]), Ok("a\tTask a\n".to_owned()), "both are held");
    for task_id in ["issue-3", "issue-4"] {
        let held = task(&github, &["claim", task_id]).expect_err("a human's PR");
        assert!(held.contains("#45 was not opened by the bot, so agents never push"), "{held}");
        assert!(held.contains("a human rebases it or moves its ADR, re-queues it"), "{held}");
    }
    github.issues[2].author = "nami-agent[bot]".to_owned();
    github.forks = vec![45];
    assert_eq!(task(&github, &["ready"]), Ok("a\tTask a\n".to_owned()), "a fork's branch");
    let held = task(&github, &["claim", "issue-3"]).expect_err("a fork's PR");
    assert!(held.contains("#45's branch is not in this repository"), "{held}");
    github.forks.clear();
    let listed = task(&github, &["ready"]).expect("both are work");
    assert!(listed.contains("issue-3\t"), "{listed}");
    assert!(listed.contains("issue-4\t"), "{listed}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: when GitHub cannot say where a queue-failure PR's head is, the issue is never
// treated as work: `ready` leaves it out and fails, `claim` refuses, and `status` says that
// the state of a held claim is unknown.
#[test]
fn an_unknown_head_holds_the_issue() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-unknown-head");
    let issues = vec![ci_failure(&vocabulary, 3, 900, "namicfd/nami"), pull_45("Summary.")];
    let mut github = Fake { issues, ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let claimed = task(&github, &["claim", "issue-3"]).expect("work while the head is known");
    assert!(claimed.contains("fix it on #45's own branch"), "{claimed}");
    github.partly_down = Some(Partly::Heads);
    let status = task(&github, &["status"]).expect("status works");
    assert!(status.contains("its fix's state is unknown: cannot read #45's head"), "{status}");
    assert_eq!(
        task(&github, &["release", "issue-3"]),
        Ok(released("issue-3", LocalBranch::Deleted))
    );
    let ready = task(&github, &["ready"]).expect_err("an incomplete list fails");
    assert!(ready.starts_with("1 issue(s) left out"), "{ready}");
    let refused = task(&github, &["claim", "issue-3"]).expect_err("the head is unknown");
    assert!(refused.contains("cannot read #45's head"), "{refused}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: when the CI app's issues cannot be checked here, `ready` says so and fails instead
// of leaving them out silently; other issues are still listed.
#[test]
fn an_unchecked_ci_issue_makes_ready_fail() {
    let (root, clone) = setup("queue-failures-unchecked");
    push_code_owners(&clone);
    let ci_issue = Issue { author: "nami-ci[bot]".to_owned(), ..queue_failure(3, 900) };
    let github = Fake {
        issues: vec![ci_issue, issue(5, "nami-agent[bot]", &["bug"]), pull_45("Summary.")],
        ..Fake::default()
    };
    let ready = execute(&clone, "origin", &github, &["ready"]).expect_err("incomplete");
    assert!(ready.starts_with("1 issue(s) left out"), "{ready}");
    assert!(ready.ends_with("a\tTask a\nissue-5\tIssue 5\n"), "{ready}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: hostile bodies under a queue-failure title by the CI app make `task ready` and
// `claim` refuse or leave out the issue, and never panic.
#[test]
fn hostile_ci_bodies_never_panic() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-hostile");
    let real = ci_failure(&vocabulary, 3, 900, "namicfd/nami");
    let log = "([log](https://github.com/namicfd/nami/actions/runs/900/job/7))";
    let lines = [
        format!("- Job `a`b` failed {log}. Read the log for the error."),
        format!("- Job `gate` failed at `a`b` {log}. Read the log for the error."),
        format!("- Job `gate` failed {log}. Tidy rules reported: `@x`."),
    ];
    let mut issues: Vec<Issue> = lines
        .iter()
        .zip(10..)
        .map(|(line, number)| {
            let body = real.body.replace("## Proposed fix", &format!("{line}\n\n## Proposed fix"));
            Issue { number, body, ..real.clone() }
        })
        .collect();
    issues.push(Issue { number: 20, body: "`".repeat(5), ..real });
    issues.push(pull_45("Summary."));
    let github = Fake { issues, ..Fake::default() };
    let task = |arguments: &[&str]| execute(&clone, "origin", &github, arguments);
    assert_eq!(task(&["ready"]), Ok("a\tTask a\n".to_owned()), "every hostile issue is out");
    for number in [10, 11, 12, 20] {
        let refused = task(&["claim", &format!("issue-{number}")]).expect_err("untrusted");
        assert!(refused.contains("`nami-ci[bot]`, whom agents trust only"), "{refused}");
    }
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a second failed run of the same PR, in another merge group, is new work. Its issue,
// which names the first as `queue failed` writes it, is ready while the PR says `Fixes` only
// for the first one and its claim is kept, and waits too once the PR closes both (ADR-0021,
// point 6).
#[test]
fn a_second_queue_failure_is_ready_while_the_first_waits() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-chained");
    let named = ci_failure_naming(
        &vocabulary,
        &CiIssue { number: 4, run: 950, repository: "namicfd/nami" },
        &[3],
    );
    let first = queue_failure(3, 900);
    let second = Issue { author: "nami-agent[bot]".to_owned(), ..named };
    let second_line = format!("a\tTask a\nissue-4\t{}\n", second.title);
    let mut github = Fake { issues: vec![first, second, pull_45("Fixes #3")], ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    assert_eq!(task(&github, &["ready"]), Ok(second_line.clone()), "new work");
    assert!(task(&github, &["claim", "issue-3"]).expect_err("waits").contains("in flight"));
    let main = git(&clone, &["rev-parse", "HEAD"]).trim().to_owned();
    let first_claim = claims::claim(
        &clone,
        "origin",
        &ClaimCommit { task: "issue-3", holder: "first", parent: &main, environment: &[] },
    );
    let _: String = first_claim.expect("the first fixer keeps its claim");
    assert_eq!(task(&github, &["ready"]), Ok(second_line), "the first's claim holds nothing");
    let claimed = task(&github, &["claim", "issue-4"]).expect("the new failure");
    assert!(claimed.contains("add `Fixes #4` to #45's description"), "{claimed}");
    assert!(!claimed.contains("Open issue"), "#4 names every other issue: {claimed}");
    assert_eq!(
        task(&github, &["release", "issue-4"]),
        Ok(released("issue-4", LocalBranch::Deleted))
    );
    github.issues[2].body = "Fixes #3\nFixes #4".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok("a\tTask a\n".to_owned()), "both wait now");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: the CI app's issue of a later merge group, whose checked body names the earlier
// issue, is work while the earlier one is claimed. The earlier one, which does not name it,
// waits while it is claimed, and its claim does not call it the same merge group's. A claimed
// issue whose body was edited names nothing, so `status` still shows what holds it.
#[test]
fn a_ci_issue_that_names_a_sibling_is_a_later_merge_group() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-ci-named");
    let first = ci_failure(&vocabulary, 3, 900, "namicfd/nami");
    let later = CiIssue { number: 4, run: 950, repository: "namicfd/nami" };
    let second = ci_failure_naming(&vocabulary, &later, &[3]);
    let second_line = format!("issue-4\t{}\n", second.title);
    let mut github = Fake { issues: vec![first, second, pull_45("Summary.")], ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let claimed = task(&github, &["claim", "issue-3"]).expect("the earlier failure is work");
    assert!(claimed.contains("add `Fixes #3` to #45's description"), "{claimed}");
    assert!(!claimed.contains("Open issue"), "#4 names #3, so it is no sibling: {claimed}");
    let ready = task(&github, &["ready"]).expect("ready works");
    assert!(ready.ends_with(&second_line), "#4 names #3, so #3's claim holds nothing: {ready}");
    let main = git(&clone, &["rev-parse", "HEAD"]).trim().to_owned();
    let raced = claims::claim(
        &clone,
        "origin",
        &ClaimCommit { task: "issue-4", holder: "second", parent: &main, environment: &[] },
    );
    let _: String = raced.expect("the later failure's claim");
    // The earlier issue's body, edited to name the later one, is not what `queue failed` writes.
    let edited = ci_failure_naming(&vocabulary, &CiIssue { number: 3, ..later }, &[4]);
    github.issues[0].body = edited.body + "More.\n";
    let status = task(&github, &["status"]).expect("status works");
    let line = |task_id: &str| status.lines().find(|line| line.starts_with(task_id)).unwrap_or("");
    let held = "; issue #4 is claimed, and it records a failure of #45 that issue #3 does not";
    assert!(line("issue-3 ").contains(held), "{status}");
    assert!(!line("issue-4 ").contains(';'), "#4 names #3: {status}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: when both queue workflows failed for one merge group and each run filed before it saw
// the other's issue, two issues of one PR name neither each other. One session at a time
// works them: once one is claimed, `ready` leaves the other out and `claim` refuses it, naming
// the claimed issue, and `status` shows that; once the PR says `Fixes` for one, the other
// waits too. The first claim names the other issue, for its `Fixes` line.
#[test]
fn two_issues_of_one_merge_group_take_one_session() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-one-group");
    let ci_issue = ci_failure(&vocabulary, 3, 900, "namicfd/nami");
    let guardrails = ci_failure(&vocabulary, 4, 901, "namicfd/nami");
    let issues =
        vec![ci_issue, guardrails, pull_45("Summary."), issue(5, "nami-agent[bot]", &["bug"])];
    let mut github = Fake { issues, ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let both = task(&github, &["ready"]).expect("both are work while neither is claimed");
    assert!(both.contains("issue-3\t"), "{both}");
    assert!(both.contains("issue-4\t"), "{both}");
    let claimed = task(&github, &["claim", "issue-3"]).expect("work for one session");
    let note = "Open issue #4 records a failure of #45 too, which this issue does not name";
    assert!(claimed.contains(note), "{claimed}");
    assert!(claimed.contains("also add `Fixes #4`"), "{claimed}");
    let left = "a\tTask a\nissue-5\tIssue 5\n".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok(left.clone()), "#4 waits while #3 is claimed");
    let refused = task(&github, &["claim", "issue-4"]).expect_err("one session per PR");
    let reason = "cannot claim `issue-4`: issue #3 is claimed, and it records a failure of #45 \
                  that issue #4 does not name as another merge group's: one session at a time \
                  works #45's queue failures";
    assert!(refused.contains(reason), "{refused}");
    let other = task(&github, &["claim", "issue-5"]).expect("another PR's work is not held");
    assert!(other.contains("claimed issue-5"), "{other}");
    // A claim that raced past the check shows in `status` as held by the other.
    let main = git(&clone, &["rev-parse", "HEAD"]).trim().to_owned();
    let raced = claims::claim(
        &clone,
        "origin",
        &ClaimCommit { task: "issue-4", holder: "racer", parent: &main, environment: &[] },
    );
    let _: String = raced.expect("a claim made without `task claim`");
    let status = task(&github, &["status"]).expect("status works");
    let line = |task_id: &str| status.lines().find(|line| line.starts_with(task_id)).unwrap_or("");
    let held = "; issue #3 is claimed, and it records a failure of #45 that issue #4 does not";
    assert!(line("issue-4 ").contains(held), "{status}");
    assert!(line("issue-3 ").contains("; issue #4 is claimed"), "{status}");
    assert!(line("issue-5 ").starts_with("issue-5 "));
    assert!(!line("issue-5 ").contains(';'));
    assert_eq!(task(&github, &["release", "issue-4"]), Ok(released("issue-4", LocalBranch::Kept)));
    assert_eq!(
        task(&github, &["release", "issue-3"]),
        Ok(released("issue-3", LocalBranch::Deleted))
    );
    github.issues[2].body = "Fixes #3".to_owned();
    assert_eq!(task(&github, &["ready"]), Ok("a\tTask a\n".to_owned()), "#3's fix is in flight");
    let in_flight = task(&github, &["claim", "issue-4"]).expect_err("#3's fix may fix #4 too");
    assert!(
        in_flight.contains("#45 says `Fixes #3`, and it records a failure of #45"),
        "{in_flight}"
    );
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a queue-failure issue is believed as a sibling only while its author or a code owner
// changed its text last and it is still as listed (ADR-20261203-2138); a code owner's rename
// keeps its hold. When another's rename or edit, a change since the listing, or unreadable
// edits leave which PR it holds unknown, so are the holds of every queue-failure issue: `ready`
// leaves them out and fails, `claim` refuses them, and `status` says so, while the claimed
// sibling's hold is never lifted; other issues are listed as before.
#[test]
fn queue_failures_that_others_changed_make_the_holds_unknown() {
    let (root, clone, vocabulary) = ci_setup("queue-failures-edited");
    let ci_issue = ci_failure(&vocabulary, 3, 900, "namicfd/nami");
    let guardrails = ci_failure(&vocabulary, 4, 901, "namicfd/nami");
    let issues =
        vec![ci_issue, guardrails, pull_45("Summary."), issue(5, "nami-agent[bot]", &["bug"])];
    let mut github = Fake { issues, ..Fake::default() };
    let task = |fake: &Fake, arguments: &[&str]| execute(&clone, "origin", fake, arguments);
    let claimed = task(&github, &["claim", "issue-3"]).expect("work for one session");
    assert!(claimed.contains("Open issue #4 records a failure of #45 too"), "{claimed}");
    let left = "a\tTask a\nissue-5\tIssue 5\n";
    assert_eq!(task(&github, &["ready"]), Ok(left.to_owned()), "#4 waits while #3 is claimed");

    let edited_by = |login: &str| Some(Editor::Login(login.to_owned()));
    let edited = |title, body| vec![(3, Edits { title, body, comments: Vec::new() })];
    github.edits = edited(edited_by("owner"), None);
    assert_eq!(task(&github, &["ready"]), Ok(left.to_owned()), "an owner's rename holds");

    let cases = [
        (edited(edited_by("outsider"), None), "#3's title was last changed by `outsider`"),
        (edited(None, edited_by("outsider")), "#3's body was last changed by `outsider`"),
        (edited(None, Some(Editor::Changed)), "#3's body changed while agents read it"),
        (Vec::new(), "cannot read who edited #3"),
    ];
    for (edits, why) in cases {
        github.unreadable_edits = if edits.is_empty() { vec![3] } else { Vec::new() };
        github.edits = edits;
        let partial = task(&github, &["ready"]).expect_err("#4's holds are unknown");
        let start = "1 issue(s) left out because their state is unknown or cannot be checked";
        assert!(partial.starts_with(start), "{partial}");
        assert!(partial.ends_with(&format!("\n{left}")), "{partial}");
        let refused = task(&github, &["claim", "issue-4"]).expect_err("unknown holds");
        let reason = format!(
            "cannot claim `issue-4`: which PR queue-failure issue #3 holds is unknown: {why}"
        );
        assert!(refused.starts_with(&reason), "{refused}");
        let status = task(&github, &["status"]).expect("status works");
        let line = status.lines().find(|line| line.starts_with("issue-3 ")).unwrap_or("");
        assert!(line.contains("; its fix's state is unknown: which PR queue-failure"), "{status}");
    }
    assert_eq!(
        task(&github, &["release", "issue-3"]),
        Ok(released("issue-3", LocalBranch::Deleted))
    );
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a lookup that fails for one issue leaves out only that issue: `ready` fails, says how
// many it left out, and still lists the rest.
#[test]
fn a_failed_lookup_leaves_out_only_its_issue() {
    let (root, clone) = setup("ready-left-out");
    push_code_owners(&clone);
    // Issue 3 names PR 45, which GitHub does not have.
    let github = Fake {
        issues: vec![queue_failure(3, 900), issue(5, "nami-agent[bot]", &["bug"])],
        ..Fake::default()
    };
    let ready = execute(&clone, "origin", &github, &["ready"]).expect_err("incomplete");
    assert_eq!(
        ready,
        "1 issue(s) left out because their state is unknown or cannot be checked, so this list \
         is incomplete; the rest of the list:\na\tTask a\nissue-5\tIssue 5\n"
    );
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: validate, ready, status, claim and release agree with each other and with the
// dependency graph, a claim is the branch `task/<id>` with its claim commit, and a task whose
// unfinished dependency is claimed can be claimed on top of that branch, and only there.
// Method: walk two tasks through their life in a fixture checkout.
#[test]
fn commands_follow_a_task_through_its_life() {
    let (root, clone) = setup("life");
    let _: String = git(&clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    assert_eq!(run(&clone, &["validate"]), Ok("tasks are valid\n".to_owned()));
    assert_eq!(run(&clone, &["ready"]), Ok("a\tTask a\n".to_owned()), "b waits for a");
    let status = run(&clone, &["status"]).expect("status works");
    assert!(status.contains("ready"), "{status}");
    assert!(status.contains("blocked on a "), "{status}");
    assert!(!status.contains("can stack"), "nothing to stack on yet: {status}");

    let blocked = run(&clone, &["claim", "b"]).expect_err("a blocked task cannot be claimed");
    assert!(blocked.contains("blocked on a"), "{blocked}");
    assert!(blocked.contains("to stack"), "{blocked}");
    assert!(run(&clone, &["claim", "zz"]).expect_err("unknown").contains("no active task"));
    let claimed = run(&clone, &["claim", "a"]).expect("a is ready");
    assert!(claimed.starts_with("claimed a: `task/a` is at the claim commit "), "{claimed}");
    assert!(claimed.contains("git switch task/a"), "{claimed}");
    let remote_tip = git(&clone, &["ls-remote", "origin", "refs/heads/task/a"]);
    let local_tip = git(&clone, &["rev-parse", "task/a"]);
    assert!(remote_tip.starts_with(local_tip.trim()), "the local branch is the claim");
    let again = run(&clone, &["claim", "a"]).expect_err("a held task cannot be claimed");
    assert!(again.contains("claimed by agent: "), "{again}");
    assert_eq!(run(&clone, &["ready"]), Ok(String::new()), "nothing is ready while a is held");
    let holder = expected_agent();
    let held = run(&clone, &["status"]).expect("status works");
    assert!(held.contains(&format!("by agent: {holder}, session: ")), "{held}");
    assert!(held.contains("blocked on a; can stack on task/a"), "{held}");
    let off_branch = run(&clone, &["claim", "b"]).expect_err("HEAD is main, not a's branch");
    assert!(off_branch.contains("`HEAD` is not on its branch `task/a`"), "{off_branch}");

    // Task b stacks on a: only from a's pushed branch, never with unpushed work below it.
    let _: String = git(&clone, &["switch", "--quiet", "task/a"]);
    let _: String = git(&clone, &["commit", "--quiet", "--allow-empty", "-m", "work on a"]);
    let unpushed = run(&clone, &["claim", "b"]).expect_err("a's work is not pushed");
    assert!(unpushed.contains("1 commit(s) that are neither on"), "{unpushed}");
    let _: String = git(&clone, &["push", "--quiet", "origin", "task/a"]);
    let stacked = run(&clone, &["claim", "b"]).expect("b stacks on a's branch");
    assert!(stacked.starts_with("claimed b: "), "{stacked}");
    let parent = git(&clone, &["rev-parse", "task/b^"]);
    assert_eq!(parent, git(&clone, &["rev-parse", "task/a"]), "b's claim sits on a's tip");
    let _: String = git(&clone, &["switch", "--quiet", "--detach", "origin/main"]);
    assert_eq!(run(&clone, &["release", "b"]), Ok(released("b", LocalBranch::Deleted)));
    assert_eq!(run(&clone, &["release", "a"]), Ok(released("a", LocalBranch::Kept)));
    assert!(run(&clone, &["release", "a"]).expect_err("twice").contains("not claimed"));
    assert_eq!(run(&clone, &["ready"]), Ok("a\tTask a\n".to_owned()), "a is free again");
    let local = git(&clone, &["branch", "--list", "task/a", "task/b"]);
    assert!(local.contains("task/a"), "only untouched ones go");
    assert!(!local.contains("task/b"), "only untouched ones go");

    let _: String = git(&clone, &["commit", "--quiet", "--allow-empty", "-m", "stray"]);
    let stray = run(&clone, &["claim", "a"]).expect_err("HEAD carries other work");
    assert!(stray.contains("1 commit(s) that are neither on origin's `main`"), "{stray}");
    let _: String = git(&clone, &["switch", "--quiet", "--detach", "origin/main"]);
    let kept = run(&clone, &["claim", "a"]).expect_err("the local branch holds work");
    assert!(kept.contains("the local branch `task/a` exists"), "{kept}");
    assert!(run(&clone, &["bogus"]).expect_err("usage").starts_with("usage:"));
    for (command, bad) in [("release", ""), ("release", "a/b"), ("claim", "-a"), ("claim", "A")] {
        let error = run(&clone, &[command, bad]).expect_err("bad ids are input errors");
        assert!(error.contains("is not a task id"), "{command} {bad:?}: {error}");
    }
    // `ls-remote` matches by suffix: branches that only end in `task/<id>`, or nest below it,
    // are no claims.
    for nested in ["refs/heads/x/refs/heads/task/a", "refs/heads/task/a/b"] {
        let _: String = git(&clone, &["push", "--quiet", "origin", &format!("HEAD:{nested}")]);
    }
    assert_eq!(run(&clone, &["ready"]), Ok("a\tTask a\n".to_owned()), "a is still free");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a task stacks on a claimed dependency's branch that `main` has moved past, from a clean
// merge of `main` into that branch's tip, and never from a merge whose tree holds other work.
// Method: claim a, move main on, merge it into a's tip, and claim b there; then amend the merge
// with an extra file.
#[test]
fn a_claim_stacks_on_a_clean_merge_of_main_into_a_dependency() {
    let (root, clone) = setup("stack-merge");
    let _: String = git(&clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let _: String = run(&clone, &["claim", "a"]).expect("a is ready");
    fs::write(clone.join("main.txt"), "main moved on\n").expect("file is written");
    let _: String = git(&clone, &["add", "main.txt"]);
    let _: String = git(&clone, &["commit", "--quiet", "-m", "main moves on"]);
    let _: String = git(&clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let _: String = git(&clone, &["fetch", "--quiet", "origin"]);
    let _: String = git(&clone, &["switch", "--quiet", "task/a"]);
    let _: String = git(&clone, &["merge", "--quiet", "--no-edit", "origin/main"]);

    // The same merge with an extra file is other work, and its child is too.
    let _: String = git(&clone, &["switch", "--quiet", "--detach"]);
    fs::write(clone.join("extra.txt"), "other work\n").expect("file is written");
    let _: String = git(&clone, &["add", "extra.txt"]);
    let _: String = git(&clone, &["commit", "--quiet", "--amend", "--no-edit"]);
    let _: String = git(&clone, &["commit", "--quiet", "--allow-empty", "-m", "on top"]);
    let dirty = run(&clone, &["claim", "b"]).expect_err("the merge holds other work");
    assert!(dirty.contains("2 commit(s) that are neither on"), "{dirty}");

    let _: String = git(&clone, &["switch", "--quiet", "task/a"]);
    let merge = git(&clone, &["rev-parse", "HEAD"]);
    let _: String = git(&clone, &["switch", "--quiet", "--detach"]);
    let stacked = run(&clone, &["claim", "b"]).expect("b stacks on the clean merge");
    assert!(stacked.starts_with("claimed b: "), "{stacked}");
    assert_eq!(git(&clone, &["rev-parse", "task/b^"]), merge, "b's claim sits on the merge");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a merge of `main` into a dependency's tip that conflicts is no clean merge, whatever its
// resolution, so a claim does not stand on it. Method: change one file on a's pushed branch and
// on main, merge, resolve the conflict with a's side, and claim b there.
#[test]
fn a_claim_does_not_stack_on_a_conflicted_merge() {
    let (root, clone) = setup("stack-conflict");
    let _: String = git(&clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let _: String = run(&clone, &["claim", "a"]).expect("a is ready");
    fs::write(clone.join("shared.txt"), "main's side\n").expect("file is written");
    let _: String = git(&clone, &["add", "shared.txt"]);
    let _: String = git(&clone, &["commit", "--quiet", "-m", "main's side"]);
    let _: String = git(&clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let _: String = git(&clone, &["switch", "--quiet", "task/a"]);
    fs::write(clone.join("shared.txt"), "a's side\n").expect("file is written");
    let _: String = git(&clone, &["add", "shared.txt"]);
    let _: String = git(&clone, &["commit", "--quiet", "-m", "a's side"]);
    let _: String = git(&clone, &["push", "--quiet", "origin", "task/a"]);
    let _: String = git(&clone, &["fetch", "--quiet", "origin"]);

    let merged = Command::new("git")
        .args(["merge", "--quiet", "--no-edit", "origin/main"])
        .current_dir(&clone)
        .output()
        .expect("git runs");
    assert_eq!(merged.status.code(), Some(1), "the merge conflicts");
    let _: String = git(&clone, &["checkout", "--ours", "shared.txt"]);
    let _: String = git(&clone, &["add", "shared.txt"]);
    let _: String = git(&clone, &["commit", "--quiet", "--no-edit"]);
    let refused = run(&clone, &["claim", "b"]).expect_err("the merge conflicted");
    assert!(refused.contains("1 commit(s) that are neither on"), "{refused}");
    fs::remove_dir_all(&root).expect("cleanup");
}

/// The commits of a clone where `a` is claimed and `main` has moved on beside a's tip.
struct Diverged {
    /// The claimed tip of `a`, which `main` does not hold.
    tip: String,
    /// The remote's `main`.
    main: String,
    /// The parent of the remote's `main`, which is on `main` too.
    before: String,
    /// The tree of the clean merge of `tip` and `main`.
    merged: String,
}

/// Claims `a` in `clone`, moves the remote's `main` on with a new file, and reads the commits
/// and the clean merge's tree that the merge tests build on, leaving `HEAD` on `main`.
fn diverge(clone: &Path) -> Diverged {
    let _: String = git(clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let _: String = run(clone, &["claim", "a"]).expect("a is ready");
    fs::write(clone.join("main.txt"), "main moved on\n").expect("file is written");
    let _: String = git(clone, &["add", "main.txt"]);
    let _: String = git(clone, &["commit", "--quiet", "-m", "main moves on"]);
    let _: String = git(clone, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let _: String = git(clone, &["fetch", "--quiet", "origin"]);
    let read = |name: &str| git(clone, &["rev-parse", name]).trim().to_owned();
    let (tip, main, before) = (read("task/a"), read("origin/main"), read("origin/main^"));
    assert_ne!(tip, main, "main has moved on beside a's tip");
    let output = git(clone, &["merge-tree", "--write-tree", "--no-messages", &tip, &main]);
    let merged = output.lines().next().unwrap_or_default().trim().to_owned();
    assert_eq!(merged.len(), 40, "a clean merge-tree prints its tree: {output}");
    Diverged { tip, main, before, merged }
}

/// Writes a commit of `tree` on `parents` as written, which `git commit-tree` would not do for a
/// parent named twice, and returns it.
fn write_commit(root: &Path, clone: &Path, tree: &str, parents: &[&str]) -> String {
    assert!(parents.len() >= 2, "the merge tests write merges: {parents:?}");
    let person = "tester <t@example.invalid> 0 +0000";
    let header = iter::once(format!("tree {tree}"))
        .chain(parents.iter().map(|parent| format!("parent {parent}")))
        .chain([format!("author {person}"), format!("committer {person}")]);
    let object = header.chain(["\nhand-made merge\n".to_owned()]).collect::<Vec<_>>().join("\n");
    let file = root.join("commit-object");
    fs::write(&file, object).expect("file is written");
    let path = file.to_str().expect("the temporary path is UTF-8");
    let commit = git(clone, &["hash-object", "-t", "commit", "-w", path]).trim().to_owned();
    let written = git(clone, &["rev-parse", &format!("{commit}^@")]);
    assert_eq!(written.lines().count(), parents.len(), "every parent is written: {written}");
    commit
}

// Goal: an octopus merge is no clean merge, even when every parent is on a base and its tree is
// the clean merge of two of them (ADR-20261216-2125, Decision point 2). Method: write a merge of
// a's tip, `main` and `main`'s parent with the clean merge's tree, and claim b there.
#[test]
fn a_claim_does_not_stack_on_an_octopus_merge() {
    let (root, clone) = setup("stack-octopus");
    let diverged = diverge(&clone);
    let parents = [diverged.tip.as_str(), diverged.main.as_str(), diverged.before.as_str()];
    let octopus = write_commit(&root, &clone, &diverged.merged, &parents);
    let _: String = git(&clone, &["switch", "--quiet", "--detach", &octopus]);
    let refused = run(&clone, &["claim", "b"]).expect_err("an octopus merge is other work");
    assert!(refused.contains("has 1 commit(s) that are neither on"), "{refused}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a merge of one commit with itself is no clean merge, though git merges such a pair
// cleanly into that commit's tree (ADR-20261216-2125, Decision point 2). Method: write a merge
// whose two parents are both a's tip, with that tip's tree, and claim b there.
#[test]
fn a_claim_does_not_stack_on_a_merge_of_one_parent_twice() {
    let (root, clone) = setup("stack-same-parent");
    let diverged = diverge(&clone);
    let tree = git(&clone, &["rev-parse", &format!("{}^{{tree}}", diverged.tip)]);
    let parents = [diverged.tip.as_str(), diverged.tip.as_str()];
    let twice = write_commit(&root, &clone, tree.trim(), &parents);
    let _: String = git(&clone, &["switch", "--quiet", "--detach", &twice]);
    let refused = run(&clone, &["claim", "b"]).expect_err("the same parent twice is other work");
    assert!(refused.contains("has 1 commit(s) that are neither on"), "{refused}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a clean merge whose parent is a refused merge is other work too, so a refused merge
// cannot hide below an allowed one (ADR-20261216-2125, Decision point 2). Method: write an
// octopus merge as in the octopus test, merge `main` into it cleanly, and claim b there.
#[test]
fn a_claim_does_not_stack_on_a_clean_merge_of_a_refused_merge() {
    let (root, clone) = setup("stack-nested");
    let diverged = diverge(&clone);
    let parents = [diverged.tip.as_str(), diverged.main.as_str(), diverged.before.as_str()];
    let octopus = write_commit(&root, &clone, &diverged.merged, &parents);
    let outer_parents = [octopus.as_str(), diverged.main.as_str()];
    let output =
        git(&clone, &["merge-tree", "--write-tree", "--no-messages", &octopus, &diverged.main]);
    assert_eq!(output.lines().next().map(str::trim), Some(diverged.merged.as_str()), "{output}");
    let outer = write_commit(&root, &clone, &diverged.merged, &outer_parents);
    let _: String = git(&clone, &["switch", "--quiet", "--detach", &outer]);
    let refused = run(&clone, &["claim", "b"]).expect_err("the outer merge's parent is refused");
    assert!(refused.contains("has 2 commit(s) that are neither on"), "{refused}");
    fs::remove_dir_all(&root).expect("cleanup");
}

/// The agent a claim in a [`setup`] clone records: claims run in this process's environment, so
/// its `NAMI_AGENT_ID`, else git's author, which is `GIT_AUTHOR_NAME` in an agent session and the
/// clone's `user.name`, `tester`, in CI.
fn expected_agent() -> String {
    let agent = ["NAMI_AGENT_ID", "GIT_AUTHOR_NAME"]
        .into_iter()
        .filter_map(|variable| env::var(variable).ok())
        .map(|name| name.trim().to_owned())
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| "tester".to_owned());
    assert!(!agent.contains(char::is_control), "a claim refuses such a name");
    agent
}

// Goal: check-pr refuses a change that sets `passes` from a branch that is not the task's,
// and warns about files outside the task's owner paths on `task/<id>` branches. Method:
// commits on top of the fixture plan.
#[test]
fn check_pr_refuses_passes_set_outside_the_tasks_branch() {
    let (root, clone) = setup("check-pr");
    let base = git(&clone, &["rev-parse", "HEAD"]).trim().to_owned();
    let tasks = clone.join("docs/exec-plans/active/p/tasks.json");
    fs::write(&tasks, tasks_json(Status::Passing)).expect("tasks.json is written");
    let error = check_pr(&clone, &[&base]).expect_err("setting passes is rejected");
    assert!(error.contains("sets `passes` on `a`, but comes from ``"), "{error}");
    let check = run(&clone, &["check-pr", &base]).expect_err("not a command of execute");
    assert!(check.starts_with("usage: "), "{check}");

    let _: String = git(&clone, &["commit", "--quiet", "-am", "a's PR marks a as passing"]);
    let marked = git(&clone, &["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(check_pr(&clone, &[&marked]), Ok(String::new()), "unchanged passes are fine");

    fs::create_dir_all(clone.join("src/a")).expect("source directory is writable");
    fs::write(clone.join("src/a/lib.rs"), "").expect("owned file is written");
    fs::write(clone.join("outside.rs"), "").expect("outside file is written");
    // Widening its own owner paths does not help a task: the base definition counts, and the
    // edit to tasks.json is itself reported.
    fs::write(&tasks, tasks_json(Status::Passing).replace("\"src/a\"", "\"src\""))
        .expect("written");
    let _: String = git(&clone, &["add", "."]);
    let _: String = git(&clone, &["commit", "--quiet", "-m", "work on a"]);
    let output = check_pr(&clone, &[&marked, "task/a"]).expect("warnings do not fail");
    let expected = [
        concat!(
            "warning: `docs/exec-plans/active/p/tasks.json` ",
            "is outside the owner_paths of `a` (ADR-0011)"
        ),
        "warning: `outside.rs` is outside the owner_paths of `a` (ADR-0011)",
    ];
    assert_eq!(output.lines().collect::<Vec<_>>(), expected);
    assert_eq!(check_pr(&clone, &[&marked, "feature/x"]), Ok(String::new()), "not a task");

    fs::write(&tasks, "{").expect("tasks.json is written");
    let invalid = run(&clone, &["ready"]).expect_err("invalid plans block the commands");
    assert!(invalid.contains("invalid JSON"), "{invalid}");
    assert!(invalid.contains("1 problem(s)"), "{invalid}");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a PR's test merge is judged against its first parent, so a `passes` flip that `main`
// gained after the PR forked is not the PR's. Method: `main` flips `a` after `feature`
// forks, and the test merge is made the way GitHub makes it, with `main` as first parent. The
// fork point, which `pull_request.base.sha` can be, blames the PR; `HEAD^1` does not, and
// `ci.yml` passes the latter.
#[test]
fn check_pr_compares_a_test_merge_with_its_first_parent() {
    let (root, clone) = setup("check-pr-merge");
    let fork = git(&clone, &["rev-parse", "HEAD"]).trim().to_owned();
    let _: String = git(&clone, &["checkout", "--quiet", "-b", "feature"]);
    fs::write(clone.join("feature.rs"), "").expect("feature file is written");
    let _: String = git(&clone, &["add", "."]);
    let _: String = git(&clone, &["commit", "--quiet", "-m", "feature work"]);
    let _: String = git(&clone, &["checkout", "--quiet", "--detach", &fork]);
    let tasks = clone.join("docs/exec-plans/active/p/tasks.json");
    fs::write(&tasks, tasks_json(Status::Passing)).expect("tasks.json is written");
    let _: String = git(&clone, &["commit", "--quiet", "-am", "Set passes: a"]);
    let _: String = git(&clone, &["merge", "--quiet", "--no-ff", "--no-edit", "feature"]);
    let parent = git(&clone, &["rev-parse", "HEAD^1"]).trim().to_owned();
    assert_ne!(parent, fork, "main moved after the fork");

    let stale = check_pr(&clone, &[&fork, "feature"]).expect_err("the stale base blames the PR");
    assert!(stale.contains("sets `passes` on `a`, but comes from `feature`"), "{stale}");
    let own = check_pr(&clone, &[&parent, "feature"]);
    assert_eq!(own, Ok(String::new()), "against HEAD^1, main's own flip of `a` is not the PR's");

    // A flip that the PR makes itself is still caught against HEAD^1. The PR also writes the
    // `true` that `main` already holds for `a`: its merge changes nothing there, so, as in the
    // merge queue, which judges the squashed commit against its parent, only `b` is its flip.
    let _: String = git(&clone, &["checkout", "--quiet", "feature"]);
    let b_passes = tasks_json(Status::Passing)
        .replace(r#"["b::works"], "passes": false"#, r#"["b::works"], "passes": true"#);
    fs::write(&tasks, b_passes).expect("tasks.json is written");
    let _: String = git(&clone, &["commit", "--quiet", "-am", "feature sets passes on b"]);
    let _: String = git(&clone, &["checkout", "--quiet", "--detach", &parent]);
    let _: String = git(&clone, &["merge", "--quiet", "--no-ff", "--no-edit", "feature"]);
    let flip = check_pr(&clone, &[&parent, "feature"]).expect_err("the PR's own flip is refused");
    assert!(flip.contains("on `b`, but comes from `feature`"), "{flip}");
    assert!(!flip.contains("`a`"), "{flip}");

    let workflow = fs::read_to_string(xtask::workspace_root().join(".github/workflows/ci.yml"))
        .expect("ci.yml is readable");
    assert!(!workflow.contains("pull_request.base.sha"), "ci.yml names no stale base");
    assert!(workflow.contains("base=\"$(git rev-parse HEAD^1)\""), "a PR's base is HEAD^1");
    let is_merge_of_head = "\"$(git rev-parse --quiet --verify 'HEAD^2')\" != \"${PR_HEAD_SHA}\"";
    assert!(workflow.contains(is_merge_of_head), "a checkout that is no test merge fails closed");
    assert!(workflow.contains("has no base for check-pr"), "an unknown event fails closed");
    // The step runs on both paths of the gate (ADR-20261204-1907), in `gate (tests)` and in
    // `gate (bazel)`, each with its two calls.
    let calls = workflow.matches("cargo xtask task check-pr ").count();
    let on_base = workflow.matches("cargo xtask task check-pr \"$base\" ").count();
    assert_eq!(calls, 4, "both gate paths make two check-pr calls each: {calls}");
    assert_eq!(
        on_base, calls,
        "every check-pr call of both steps takes \"$base\": {on_base}/{calls}"
    );
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a dependency on a task in a completed plan counts as passing. Method: a completed plan
// holds the passing task `c`, and the active task `d` depends on it.
#[test]
fn completed_plans_unblock_their_dependants() {
    let (root, clone) = setup("completed");
    let done = clone.join("docs/exec-plans/completed/done");
    fs::create_dir_all(&done).expect("plan directory is writable");
    fs::write(done.join("plan.md"), "### c\n").expect("plan.md is written");
    let task = |task_id: &str, depends: &str, passes: bool| {
        format!(
            r#"{{"id": "{task_id}", "title": "Task {task_id}", "depends_on": [{depends}],
                "owner_paths": ["src/{task_id}"], "acceptance": ["{task_id}::works"],
                "passes": {passes}}}"#
        )
    };
    let completed = format!("{{\"tasks\": [{}]}}", task("c", "", true));
    fs::write(done.join("tasks.json"), completed).expect("tasks.json is written");
    let active = clone.join("docs/exec-plans/active/p");
    fs::write(active.join("plan.md"), "### d\n").expect("plan.md is written");
    let pending = format!("{{\"tasks\": [{}]}}", task("d", "\"c\"", false));
    fs::write(active.join("tasks.json"), pending).expect("tasks.json is written");
    assert_eq!(run(&clone, &["ready"]), Ok("d\tTask d\n".to_owned()), "c passes, so d is ready");
    let status = run(&clone, &["status"]).expect("status works");
    assert!(!status.contains("Task c"), "completed plans are not listed: {status}");
    fs::remove_dir_all(&root).expect("cleanup");
}
