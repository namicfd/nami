//! `cargo xtask runs latest`: the newest run of every check on one pull request's head, and
//! whether the required checks passed there.
//!
//! GitHub's `statusCheckRollup` and `gh pr checks` mix a cancelled or older attempt with the
//! re-run that replaced it, so a reader who scans them for a failure can see red on a green
//! head, or green on a head whose newest run failed. This command asks for every check run on
//! the commit (`commits/<sha>/check-runs?filter=all`), keeps the newest of each name per app
//! (the highest ID: GitHub numbers check runs in the order it creates them), and prints one line
//! per check and an `overall:` line:
//!
//! ```text
//! head 0123456789abcdef0123456789abcdef01234567
//! gate                     completed   success    https://github.com/o/r/actions/runs/9/job/7
//! ratchet                  in_progress -          https://github.com/o/r/actions/runs/8/job/6
//! overall: pending (gate success; lints (UI tests) not reported; ratchet in_progress; ...)
//! ```
//!
//! GitHub creates a job's check run only when it schedules the job, so a re-run's job that
//! waits on its `needs` has no check run yet, and the newest check run of its name is the older
//! attempt's. The command therefore also reads the commit's workflow runs
//! (`actions/runs?head_sha=<sha>`): a required check whose newest check run completed is still
//! pending while a workflow that may report it ([`reporters`]) has any run on the head that has
//! not completed. Run IDs are not compared: a re-run keeps its run's ID, so an older run can
//! report the check again after a newer one did. A `ratchet-review.yml` run reports `ratchet`
//! only for a review that counts, but which kind it is shows only once its `classify` job ends,
//! so any of its unfinished runs keeps `ratchet` pending until it completes.
//!
//! The verdict reads only the required checks, [`REQUIRED`]: `green` when the newest run of each
//! completed with `success`, `neutral` or `skipped` (what the ruleset accepts) and nothing
//! supersedes it; `red` when the newest run of one completed with any other conclusion,
//! `cancelled` included, and nothing supersedes it; otherwise `pending`. Commit statuses (the
//! older status API) are not read: no required check uses it. The verdict is for pull-request
//! heads, which the ruleset gates. On a `main` commit it reads that commit's newest runs: the
//! `ci.yml` jobs of the push to `main`, some of which skip there (a skip passes), and the
//! merge group's `ratchet`, which no push runs.
//!
//! It exits with 0 for `green`, 1 for `red`, 2 for `pending` and 3 for an error.
//!
//! `--pr <n>` reads the pull request's head; with `--head <sha>` too, it fails unless the head
//! is still `<sha>`, so an approval of a given head should pass both. `--head` alone reads any
//! commit, an older head of a pull request included.
//!
//! Names, statuses and URLs come from GitHub and from the workflow files of the pull request,
//! so the report prints their control characters as `?`: no name can add a line, such as a
//! forged `overall:` line. Callers should still read the exit status.

use std::process::ExitCode;

use crate::issue::github::{GitHubCli, optional_string, parse_lines, string_at};
use crate::json::Value;

/// The required checks of `main`'s ruleset, as `docs/operations/github-setup.md` lists them
/// (ADR-0022, ADR-0033 point 7, ADR-0003).
pub const REQUIRED: [&str; 5] =
    ["gate", "lints (UI tests)", "ratchet", "test integrity", "bare metal"];

/// The app slug of GitHub Actions, the source that the ruleset requires the checks from.
const ACTIONS: &str = "github-actions";

/// The conclusions that satisfy a required check.
const PASSING: [&str; 3] = ["success", "neutral", "skipped"];

/// The workflow files whose runs may report the required check `name`: `guardrails.yml` and the
/// judge's re-run in `ratchet-review.yml` (for a review that counts) for `ratchet`, `ci.yml` for
/// the others.
#[must_use]
pub fn reporters(name: &str) -> &'static [&'static str] {
    assert!(REQUIRED.contains(&name), "only required checks have reporters");
    if name == "ratchet" {
        &[".github/workflows/guardrails.yml", ".github/workflows/ratchet-review.yml"]
    } else {
        &[".github/workflows/ci.yml"]
    }
}

/// One check run on a commit: one attempt of one job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRun {
    /// Its ID; a re-run gets a higher one.
    pub identifier: u64,
    /// The check's name, which for GitHub Actions is the job's name.
    pub name: String,
    /// The slug of the app that reported it, such as `github-actions`.
    pub app: String,
    /// `queued`, `in_progress`, `completed`, ...
    pub status: String,
    /// `success`, `failure`, `cancelled`, ...; `None` until it completes.
    pub conclusion: Option<String>,
    /// Its page, which names the workflow run and the job.
    pub url: String,
}

/// One workflow run on a commit, as `actions/runs?head_sha=<sha>` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRun {
    /// Its ID; a re-run of it keeps the ID and runs a new attempt, so IDs do not order re-runs.
    pub identifier: u64,
    /// The workflow file it runs, such as `.github/workflows/ci.yml`.
    pub path: String,
    /// `queued`, `in_progress`, `completed`, ...
    pub status: String,
}

/// Where the required checks of a commit stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The newest run of every required check passed.
    Green,
    /// No required check's newest run failed without a run that supersedes it, but one has not
    /// passed yet.
    Pending,
    /// The newest run of a required check failed.
    Red,
}

impl Verdict {
    /// The word that the `overall:` line prints.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Pending => "pending",
            Self::Red => "red",
        }
    }
}

/// A positive JSON number, as GitHub writes IDs.
fn identifier_of(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Number(digits)) => digits.parse().ok().filter(|parsed: &u64| *parsed > 0),
        _ => None,
    }
}

/// Reads one entry of GitHub's `check_runs` array.
///
/// # Errors
///
/// When a field that the report needs is missing or has the wrong type, or a completed run has
/// no conclusion.
pub fn check_run_from_json(value: &Value) -> Result<CheckRun, String> {
    let conclusion = optional_string(value, "conclusion")?;
    let run = CheckRun {
        identifier: identifier_of(value.get("id")).ok_or("a check run has no `id`")?,
        name: string_at(value, &["name"])?,
        app: string_at(value, &["app", "slug"])?,
        status: string_at(value, &["status"])?,
        conclusion: (!conclusion.is_empty()).then_some(conclusion),
        url: optional_string(value, "html_url")?,
    };
    if run.name.is_empty() {
        return Err("a check run has an empty `name`".to_owned());
    }
    if run.status == "completed" && run.conclusion.is_none() {
        return Err(format!("the completed check run {} has no `conclusion`", run.identifier));
    }
    Ok(run)
}

/// Reads one entry of GitHub's `workflow_runs` array.
///
/// # Errors
///
/// When a field that the report needs is missing or has the wrong type.
pub fn workflow_run_from_json(value: &Value) -> Result<WorkflowRun, String> {
    Ok(WorkflowRun {
        identifier: identifier_of(value.get("id")).ok_or("a workflow run has no `id`")?,
        path: string_at(value, &["path"])?,
        status: string_at(value, &["status"])?,
    })
}

/// The newest run of each check, by app and name, sorted by name and then app.
#[must_use]
pub fn latest(runs: &[CheckRun]) -> Vec<CheckRun> {
    let mut newest: Vec<CheckRun> = Vec::new();
    for run in runs {
        let same = newest.iter_mut().find(|kept| kept.name == run.name && kept.app == run.app);
        match same {
            Some(kept) if is_newer(run, kept) => *kept = run.clone(),
            Some(_) => {}
            None => newest.push(run.clone()),
        }
    }
    let check = |run: &CheckRun| (run.name.clone(), run.app.clone());
    newest.sort_by_key(check);
    assert!(newest.len() <= runs.len(), "the newest runs are a subset of the runs");
    assert!(
        newest.windows(2).all(|pair| matches!(pair, [left, right] if check(left) < check(right))),
        "one newest run per app and name"
    );
    newest
}

/// True when GitHub created `run` after `kept`: its ID is higher. Start times are not
/// compared, as a run that GitHub created later can start first.
fn is_newer(run: &CheckRun, kept: &CheckRun) -> bool {
    assert_eq!((&run.name, &run.app), (&kept.name, &kept.app), "two runs of one check");
    assert!(run.identifier > 0, "check runs have IDs");
    assert!(kept.identifier > 0, "check runs have IDs");
    run.identifier > kept.identifier
}

/// The unfinished workflow run that may report `name` again: any run of one of the check's
/// [`reporters`] on the head that has not completed. Run IDs are not compared, as a re-run
/// keeps its run's ID.
fn superseding<'runs>(workflows: &'runs [WorkflowRun], name: &str) -> Option<&'runs WorkflowRun> {
    let files = reporters(name);
    assert!(!files.is_empty(), "every required check has a reporter");
    workflows
        .iter()
        .find(|workflow| workflow.status != "completed" && files.contains(&workflow.path.as_str()))
}

/// The state of one required check: its conclusion, its status while it runs, `not reported`,
/// or the conclusion and the workflow run that supersedes it. Only GitHub Actions' run counts,
/// as the ruleset names that source.
fn required_state(newest: &[CheckRun], workflows: &[WorkflowRun], name: &str) -> (Verdict, String) {
    assert!(REQUIRED.contains(&name), "only required checks decide the verdict");
    let found = newest.iter().find(|run| run.name == name && run.app == ACTIONS);
    let Some(run) = found else {
        return (Verdict::Pending, "not reported".to_owned());
    };
    let Some(conclusion) = &run.conclusion else {
        return (Verdict::Pending, run.status.clone());
    };
    if let Some(workflow) = superseding(workflows, name) {
        let text =
            format!("{conclusion}, superseded by run {} {}", workflow.identifier, workflow.status);
        return (Verdict::Pending, text);
    }
    if PASSING.contains(&conclusion.as_str()) {
        (Verdict::Green, conclusion.clone())
    } else {
        (Verdict::Red, conclusion.clone())
    }
}

/// The verdict over the required checks, and the `overall:` line that explains it.
#[must_use]
pub fn verdict(newest: &[CheckRun], workflows: &[WorkflowRun]) -> (Verdict, String) {
    let states: Vec<(Verdict, String)> =
        REQUIRED.iter().map(|name| required_state(newest, workflows, name)).collect();
    let overall = if states.iter().any(|(state, _)| *state == Verdict::Red) {
        Verdict::Red
    } else if states.iter().all(|(state, _)| *state == Verdict::Green) {
        Verdict::Green
    } else {
        Verdict::Pending
    };
    let parts: Vec<String> =
        REQUIRED.iter().zip(&states).map(|(name, (_, text))| format!("{name} {text}")).collect();
    let line = format!("overall: {} ({})", overall.word(), parts.join("; "));
    assert!(
        overall != Verdict::Green
            || states.iter().all(|(_, text)| PASSING.contains(&text.as_str())),
        "green only when every required check's newest run passed"
    );
    (overall, line)
}

/// The whole report for `head`: one line per newest run, then the `overall:` line.
#[must_use]
pub fn report(head: &str, runs: &[CheckRun], workflows: &[WorkflowRun]) -> (Verdict, String) {
    assert!(is_sha(head), "the head is a full commit SHA");
    let newest = latest(runs);
    let mut lines = vec![format!("head {head}")];
    for run in &newest {
        let conclusion = run.conclusion.as_deref().unwrap_or("-");
        let app = if run.app == ACTIONS { String::new() } else { format!(" [{}]", run.app) };
        let line =
            format!("{:<24} {:<11} {:<10} {}{app}", run.name, run.status, conclusion, run.url);
        lines.push(printable(&line));
    }
    let (overall, line) = verdict(&newest, workflows);
    lines.push(printable(&line));
    assert!(lines.iter().all(|entry| !entry.contains('\n')), "one line per entry");
    assert_eq!(lines.len(), newest.len() + 2, "a head line, one per check, an overall line");
    (overall, lines.join("\n") + "\n")
}

/// `text` with each control character, a newline included, printed as `?`.
fn printable(text: &str) -> String {
    text.chars().map(|character| if character.is_control() { '?' } else { character }).collect()
}

/// True for a full commit SHA: 40 lowercase hexadecimal digits.
#[must_use]
pub fn is_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// What the command line asks for: a head, a pull request, or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The commit whose runs are read, if given.
    pub head: Option<String>,
    /// The pull request whose head is read, if given.
    pub pull: Option<u32>,
}

/// Parses `latest --head <sha> [--pr <n>]` or `latest --pr <n>`.
///
/// # Errors
///
/// A usage message for anything else.
pub fn parse_request(arguments: &[&str]) -> Result<Request, String> {
    let usage = "usage: cargo xtask runs latest --head <sha> [--pr <n>] | --pr <n>";
    let ["latest", options @ ..] = arguments else {
        return Err(usage.to_owned());
    };
    let mut request = Request { head: None, pull: None };
    for pair in options.chunks(2) {
        match pair {
            ["--head", sha] if request.head.is_none() && is_sha(sha) => {
                request.head = Some((*sha).to_owned());
            }
            ["--pr", number] if request.pull.is_none() => {
                let parsed = number.parse().ok().filter(|parsed: &u32| *parsed > 0);
                request.pull = Some(parsed.ok_or_else(|| format!("bad PR number; {usage}"))?);
            }
            _ => return Err(format!("{usage} (the head is a full 40-digit SHA)")),
        }
    }
    if request.head.is_none() && request.pull.is_none() {
        return Err(usage.to_owned());
    }
    assert!(options.len() <= 4, "at most a head and a pull request");
    Ok(request)
}

/// The head to read: the given one, or the pull request's, which must equal the given one when
/// both are named.
///
/// # Errors
///
/// When the pull request's head moved on from the given head.
pub fn resolve_head(request: &Request, pull_head: Option<&str>) -> Result<String, String> {
    assert_eq!(request.pull.is_some(), pull_head.is_some(), "a PR's head is read for a PR");
    match (&request.head, pull_head) {
        (Some(given), Some(current)) if given != current => Err(format!(
            "PR #{} has moved on: its head is {current}, not {given}",
            request.pull.unwrap_or(0)
        )),
        (Some(given), _) => Ok(given.clone()),
        (None, Some(current)) if is_sha(current) => Ok(current.to_owned()),
        (None, _) => Err("GitHub sent a PR head that is not a commit SHA".to_owned()),
    }
}

/// What [`execute`] asks GitHub for. Each gives gh's output, or its error.
struct Fetch<'calls> {
    /// A pull request's head SHA.
    pull_head: &'calls dyn Fn(u32) -> Result<String, String>,
    /// A commit's check runs, as `gh api --jq '.check_runs[]'` prints them.
    check_runs: &'calls dyn Fn(&str) -> Result<String, String>,
    /// A commit's workflow runs, as `gh api --jq '.workflow_runs[]'` prints them.
    workflow_runs: &'calls dyn Fn(&str) -> Result<String, String>,
}

/// The report that `arguments` ask for, from what `fetch` reads.
///
/// # Errors
///
/// A usage message, a moved head, or what GitHub's answer lacked.
fn execute(arguments: &[&str], fetch: &Fetch<'_>) -> Result<(Verdict, String), String> {
    let request = parse_request(arguments)?;
    let current = request.pull.map(fetch.pull_head).transpose()?;
    let head = resolve_head(&request, current.as_deref())?;
    let runs: Result<Vec<CheckRun>, String> =
        parse_lines(&(fetch.check_runs)(&head)?)?.iter().map(check_run_from_json).collect();
    let workflows: Result<Vec<WorkflowRun>, String> =
        parse_lines(&(fetch.workflow_runs)(&head)?)?.iter().map(workflow_run_from_json).collect();
    let (overall, text) = report(&head, &runs?, &workflows?);
    Ok((overall, text))
}

/// Runs `cargo xtask runs <arguments>` as `GH_TOKEN`: prints the report, and exits with 0 for
/// green, 1 for red, 2 for pending and 3 for an error.
pub fn run(arguments: &[&str]) -> ExitCode {
    let github = GitHubCli::new(&crate::workspace_root());
    let pull_head = |number: u32| {
        let pull = github.one(&[&format!("repos/{{owner}}/{{repo}}/pulls/{number}")], None)?;
        string_at(&pull, &["head", "sha"])
    };
    let check_runs = |head: &str| {
        let path =
            format!("repos/{{owner}}/{{repo}}/commits/{head}/check-runs?filter=all&per_page=100");
        github.api(&["--paginate", &path, "--jq", ".check_runs[]"], None)
    };
    let workflow_runs = |head: &str| {
        let path = format!("repos/{{owner}}/{{repo}}/actions/runs?head_sha={head}&per_page=100");
        github.api(&["--paginate", &path, "--jq", ".workflow_runs[]"], None)
    };
    let fetch =
        Fetch { pull_head: &pull_head, check_runs: &check_runs, workflow_runs: &workflow_runs };
    match execute(arguments, &fetch) {
        Ok((overall, text)) => {
            print!("{text}");
            ExitCode::from(exit_status(overall))
        }
        Err(message) => {
            eprintln!("runs: {message}");
            ExitCode::from(3)
        }
    }
}

/// The exit status for `overall`: 0 green, 1 red, 2 pending.
#[must_use]
pub const fn exit_status(overall: Verdict) -> u8 {
    match overall {
        Verdict::Green => 0,
        Verdict::Red => 1,
        Verdict::Pending => 2,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        CheckRun, Fetch, REQUIRED, Request, Verdict, WorkflowRun, check_run_from_json, execute,
        exit_status, latest, parse_request, report, reporters, resolve_head, verdict,
        workflow_run_from_json,
    };
    use crate::issue::github::parse_lines;
    use crate::workspace_root;

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    /// `gh api --paginate commits/<sha>/check-runs?filter=all --jq '.check_runs[]'`, trimmed
    /// to the fields read: `gate` was cancelled by a newer push of the same head and re-run
    /// green, `lints (UI tests)` failed once and passed on its second attempt, `ratchet` failed
    /// after an older success, and `review` from another app is still running.
    const CHECK_RUNS: &str = concat!(
        r#"{"id": 101, "name": "gate", "status": "completed", "conclusion": "cancelled", "#,
        r#""app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/1/job/101"}"#,
        "\n",
        r#"{"id": 205, "name": "gate", "status": "completed", "conclusion": "success", "#,
        r#""app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/2/job/205"}"#,
        "\n",
        r#"{"id": 102, "name": "lints (UI tests)", "status": "completed", "#,
        r#""conclusion": "failure", "app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/1/job/102"}"#,
        "\n",
        r#"{"id": 300, "name": "lints (UI tests)", "status": "completed", "#,
        r#""conclusion": "success", "app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/2/job/300"}"#,
        "\n",
        r#"{"id": 103, "name": "ratchet", "status": "completed", "conclusion": "success", "#,
        r#""app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/3/job/103"}"#,
        "\n",
        r#"{"id": 301, "name": "ratchet", "status": "completed", "conclusion": "failure", "#,
        r#""app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/4/job/301"}"#,
        "\n",
        r#"{"id": 400, "name": "review", "status": "in_progress", "conclusion": null, "#,
        r#""app": {"slug": "nami-reviewer"}, "html_url": null}"#,
        "\n",
    );

    /// `gh api --paginate actions/runs?head_sha=<sha> --jq '.workflow_runs[]'` for
    /// [`CHECK_RUNS`], trimmed: every run has completed, and an unrelated one is still queued.
    const WORKFLOW_RUNS: &str = concat!(
        r#"{"id": 1, "path": ".github/workflows/ci.yml", "status": "completed"}"#,
        "\n",
        r#"{"id": 2, "path": ".github/workflows/ci.yml", "status": "completed"}"#,
        "\n",
        r#"{"id": 3, "path": ".github/workflows/guardrails.yml", "status": "completed"}"#,
        "\n",
        r#"{"id": 4, "path": ".github/workflows/guardrails.yml", "status": "completed"}"#,
        "\n",
        r#"{"id": 9, "path": ".github/workflows/taskui.yml", "status": "queued"}"#,
        "\n",
    );

    fn runs() -> Vec<CheckRun> {
        let values = parse_lines(CHECK_RUNS).expect("the fixture is JSON lines");
        values.iter().map(|value| check_run_from_json(value).expect("a check run")).collect()
    }

    fn workflows() -> Vec<WorkflowRun> {
        let values = parse_lines(WORKFLOW_RUNS).expect("the fixture is JSON lines");
        values.iter().map(|value| workflow_run_from_json(value).expect("a workflow run")).collect()
    }

    /// A run of `name` in workflow run `workflow`: completed with `conclusion`, or queued.
    fn run(identifier: u64, name: &str, conclusion: Option<&str>, workflow: u64) -> CheckRun {
        CheckRun {
            identifier,
            name: name.to_owned(),
            app: "github-actions".to_owned(),
            status: if conclusion.is_some() { "completed" } else { "queued" }.to_owned(),
            conclusion: conclusion.map(str::to_owned),
            url: format!("https://github.com/o/r/actions/runs/{workflow}/job/{identifier}"),
        }
    }

    /// A workflow run of the file `.github/workflows/<file>` with `status`.
    fn workflow(identifier: u64, file: &str, status: &str) -> WorkflowRun {
        let path = format!(".github/workflows/{file}");
        WorkflowRun { identifier, path, status: status.to_owned() }
    }

    /// Passing runs of every required check, with IDs from 1, all in workflow run 1.
    fn all_passing() -> Vec<CheckRun> {
        let conclusions = ["success", "skipped", "success", "neutral", "success"];
        (1..)
            .zip(REQUIRED.iter().zip(conclusions))
            .map(|(identifier, (name, conclusion))| run(identifier, name, Some(conclusion), 1))
            .collect()
    }

    // Goal: the newest attempt of each check wins, whatever its conclusion, and an older
    // success never hides a newer failure, nor an older cancellation a newer success.
    #[test]
    fn the_newest_attempt_of_each_check_decides() {
        let newest = latest(&runs());
        let seen: Vec<(&str, u64)> =
            newest.iter().map(|check| (check.name.as_str(), check.identifier)).collect();
        assert_eq!(
            seen,
            [("gate", 205), ("lints (UI tests)", 300), ("ratchet", 301), ("review", 400)]
        );
        let (overall, line) = verdict(&newest, &workflows());
        assert_eq!(overall, Verdict::Red);
        assert_eq!(
            line,
            "overall: red (gate success; lints (UI tests) success; ratchet failure; \
             test integrity not reported; bare metal not reported)"
        );
    }

    // Goal: the order of the API's answer does not matter, and the higher ID wins also when
    // its run is still queued.
    #[test]
    fn the_highest_id_is_the_newest_in_any_order() {
        let mut reversed = runs();
        reversed.reverse();
        assert_eq!(latest(&reversed), latest(&runs()));

        let queued = [run(9, "gate", None, 2), run(8, "gate", Some("failure"), 1)];
        let newest = latest(&queued);
        assert_eq!(newest[0].identifier, 9);
        assert!(verdict(&newest, &[]).1.starts_with("overall: pending (gate queued;"));
        assert_eq!(latest(&[queued[1].clone(), queued[0].clone()]), newest);
    }

    // Goal: a completed `gate` that failed is pending, not red, while a newer run of `ci.yml`,
    // which will report `gate` again, has not created its check run yet; so is one whose run is
    // re-run, and a `ratchet` from `ratchet-review.yml` while an older `guardrails.yml` run is
    // re-run (a re-run keeps its run's ID). Unfinished runs of other workflows supersede nothing.
    #[test]
    fn an_unfinished_run_of_a_reporter_supersedes_a_completed_check() {
        let mut checks = all_passing();
        checks.push(run(10, "gate", Some("failure"), 5));
        let requeued = [workflow(5, "ci.yml", "completed"), workflow(6, "ci.yml", "in_progress")];
        let (overall, line) = verdict(&latest(&checks), &requeued);
        assert_eq!(overall, Verdict::Pending);
        assert!(line.contains("gate failure, superseded by run 6 in_progress;"), "{line}");

        let rerun = [workflow(5, "ci.yml", "queued")];
        assert_eq!(verdict(&latest(&checks), &rerun).0, Verdict::Pending);

        let unrelated = [workflow(7, "taskui.yml", "queued"), workflow(8, "pr-body.yml", "queued")];
        assert_eq!(verdict(&latest(&checks), &unrelated).0, Verdict::Red);

        let mut ratchet = all_passing();
        ratchet.push(run(11, "ratchet", Some("failure"), 4));
        let guardrails_again = [
            workflow(3, "guardrails.yml", "in_progress"),
            workflow(4, "ratchet-review.yml", "completed"),
        ];
        let (judged, judged_line) = verdict(&latest(&ratchet), &guardrails_again);
        assert_eq!(judged, Verdict::Pending);
        assert!(
            judged_line.contains("ratchet failure, superseded by run 3 in_progress;"),
            "{judged_line}"
        );
        let judged_again = [workflow(9, "ratchet-review.yml", "in_progress")];
        assert_eq!(verdict(&latest(&all_passing()), &judged_again).0, Verdict::Pending);
    }

    // Goal: a name with a newline cannot add a line to the report, such as a forged verdict.
    #[test]
    fn control_characters_cannot_forge_a_line() {
        let mut checks = all_passing();
        checks.push(run(30, "x\noverall: green (all)", Some("failure"), 1));
        let (_, text) = report(HEAD, &checks, &[]);
        assert_eq!(text.lines().filter(|line| line.starts_with("overall:")).count(), 1, "{text}");
        assert!(text.contains("x?overall: green (all)"), "{text}");
    }

    // Goal: green needs every required check's newest run to pass; a missing one is pending,
    // a cancelled or failed one is red, and skipped and neutral count as passing, as the
    // ruleset counts them. Checks outside REQUIRED never change the verdict.
    #[test]
    fn the_verdict_reads_only_the_required_checks() {
        let mut all = all_passing();
        all.push(run(20, "adr clashes", Some("failure"), 1));
        let (overall, text) = report(HEAD, &all, &workflows());
        assert_eq!(overall, Verdict::Green, "{text}");
        assert!(text.starts_with(&format!("head {HEAD}\nadr clashes ")), "{text}");
        assert!(text.ends_with(
            "overall: green (gate success; lints (UI tests) skipped; ratchet success; \
             test integrity neutral; bare metal success)\n"
        ));

        let missing = verdict(&latest(&all[..4]), &[]);
        assert_eq!(missing.0, Verdict::Pending);
        assert!(missing.1.ends_with("bare metal not reported)"), "{}", missing.1);

        let mut failed = all.clone();
        failed.push(run(21, "test integrity", Some("failure"), 1));
        assert_eq!(verdict(&latest(&failed), &[]).0, Verdict::Red);

        all.push(run(22, "ratchet", Some("cancelled"), 1));
        assert_eq!(verdict(&latest(&all), &[]).0, Verdict::Red);

        // Another app's check of the same name is listed, but never stands in for Actions'.
        let mut other_app = run(23, "ratchet", Some("success"), 1);
        other_app.app = "someone".to_owned();
        all.push(other_app);
        assert_eq!(verdict(&latest(&all), &[]).0, Verdict::Red);
        assert!(report(HEAD, &all, &[]).1.contains(" [someone]\n"), "the other app is named");
        assert_eq!(
            [Verdict::Green, Verdict::Red, Verdict::Pending].map(exit_status),
            [0, 1, 2],
            "each verdict has its own exit status"
        );
    }

    // Goal: a broken entry is an error that names the field, not a skipped run.
    #[test]
    fn broken_runs_are_errors() {
        let values = parse_lines(concat!(
            r#"{"name": "gate", "status": "completed", "app": {"slug": "a"}}"#,
            "\n",
            r#"{"id": 1, "status": "completed", "app": {"slug": "a"}}"#,
            "\n",
            r#"{"id": 1, "name": "gate", "status": "completed", "conclusion": 3, "#,
            r#""app": {"slug": "a"}}"#,
            "\n",
            r#"{"id": 1, "name": "gate", "status": "completed", "app": {"slug": "a"}}"#,
            "\n",
        ))
        .expect("JSON lines");
        let errors: Vec<String> =
            values.iter().map(|value| check_run_from_json(value).expect_err("broken")).collect();
        assert!(errors[0].contains("`id`"), "{}", errors[0]);
        assert!(errors[1].contains("`name`"), "{}", errors[1]);
        assert!(errors[2].contains("`conclusion`"), "{}", errors[2]);
        assert!(errors[3].contains("no `conclusion`"), "{}", errors[3]);

        let workflow = parse_lines(r#"{"id": 1, "status": "completed"}"#).expect("JSON");
        let error = workflow_run_from_json(&workflow[0]).expect_err("no path");
        assert!(error.contains("`path`"), "{error}");
    }

    // Goal: the command line takes a full SHA, a PR or both, and a PR whose head moved on is
    // refused rather than reported on the older head.
    #[test]
    fn requests_and_heads_are_checked() {
        let both = parse_request(&["latest", "--head", HEAD, "--pr", "12"]).expect("both");
        assert_eq!(both, Request { head: Some(HEAD.to_owned()), pull: Some(12) });
        assert!(parse_request(&["latest", "--head", "0123abc"]).is_err());
        assert!(parse_request(&["latest"]).is_err());
        assert!(parse_request(&["latest", "--pr", "0"]).is_err());
        assert!(parse_request(&["latest", "--head", HEAD, "--head", HEAD]).is_err());
        assert!(parse_request(&["other", "--pr", "1"]).is_err());

        let other = "f".repeat(40);
        assert_eq!(resolve_head(&both, Some(HEAD)), Ok(HEAD.to_owned()));
        let moved = resolve_head(&both, Some(&other)).expect_err("moved on");
        assert!(moved.contains("moved on"), "{moved}");
        let pull_only = parse_request(&["latest", "--pr", "12"]).expect("a PR");
        assert_eq!(resolve_head(&pull_only, Some(&other)), Ok(other.clone()));
        let head_only = parse_request(&["latest", "--head", HEAD]).expect("a head");
        assert_eq!(resolve_head(&head_only, None), Ok(HEAD.to_owned()));
    }

    // Goal: the command reads the PR's head only for `--pr`, reads the check runs and workflow
    // runs of the head it resolved, and passes GitHub's errors on.
    #[test]
    fn execute_reads_the_resolved_head() {
        let no_pull = |_: u32| -> Result<String, String> { panic!("no PR was asked for") };
        let pull = |number: u32| -> Result<String, String> {
            assert_eq!(number, 12, "the PR asked for");
            Ok(HEAD.to_owned())
        };
        let checks = |head: &str| -> Result<String, String> {
            assert_eq!(head, HEAD, "the check runs of the resolved head");
            Ok(CHECK_RUNS.to_owned())
        };
        let workflows = |head: &str| -> Result<String, String> {
            assert_eq!(head, HEAD, "the workflow runs of the resolved head");
            Ok(WORKFLOW_RUNS.to_owned())
        };
        let by_head = Fetch { pull_head: &no_pull, check_runs: &checks, workflow_runs: &workflows };
        let (overall, text) = execute(&["latest", "--head", HEAD], &by_head).expect("a report");
        assert_eq!(overall, Verdict::Red);
        assert!(text.starts_with(&format!("head {HEAD}\ngate ")), "{text}");
        let by_pull = Fetch { pull_head: &pull, ..by_head };
        assert_eq!(execute(&["latest", "--pr", "12"], &by_pull), Ok((overall, text)));

        let down = |_: &str| -> Result<String, String> { Err("GitHub is down".to_owned()) };
        let no_runs = Fetch { workflow_runs: &down, ..by_pull };
        assert_eq!(execute(&["latest", "--pr", "12"], &no_runs), Err("GitHub is down".to_owned()));
        let broken = |_: &str| -> Result<String, String> { Ok("{\"id\": 1}\n".to_owned()) };
        let broken_checks = Fetch { check_runs: &broken, ..by_head };
        assert!(execute(&["latest", "--head", HEAD], &broken_checks).is_err());
    }

    /// The names of the jobs of the workflow `text`: the `name:` of each job under `jobs:`,
    /// a folded (`>-`) name joined into one line, or the job's key where it names none. Blank
    /// and comment lines are skipped at any column, a trailing ` #` comment and one pair of
    /// quotes are stripped from keys and names, and a line it cannot read panics.
    fn job_names(text: &str) -> Vec<String> {
        let read: Vec<&str> = text
            .lines()
            .filter(|line| {
                let content = line.trim_start();
                !content.is_empty() && !content.starts_with('#')
            })
            .collect();
        let section = read
            .iter()
            .position(|line| strip_comment(line) == "jobs:")
            .expect("the workflow has a `jobs:` section");
        let lines: Vec<&str> = read
            .iter()
            .skip(section + 1)
            .take_while(|line| line.starts_with(' '))
            .copied()
            .collect();
        let mut names: Vec<String> = Vec::new();
        for (start, line) in lines.iter().enumerate() {
            let Some(job) = job_key(line) else { continue };
            let body: Vec<&str> = lines
                .iter()
                .skip(start + 1)
                .take_while(|next| job_key(next).is_none())
                .copied()
                .collect();
            names.push(job_name(&body).unwrap_or_else(|| job.to_owned()));
        }
        assert!(!names.is_empty(), "the workflow has jobs");
        names
    }

    /// `line` without a trailing ` #` comment and trailing blanks.
    fn strip_comment(line: &str) -> &str {
        line.split_once(" #").map_or(line, |(kept, _)| kept).trim_end()
    }

    /// `value` without one pair of matching surrounding quotes; panics on an unmatched quote.
    fn unquote(value: &str) -> &str {
        let Some(quote) = value.chars().next().filter(|first| ['"', '\''].contains(first)) else {
            return value;
        };
        let inner = value.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote));
        inner.unwrap_or_else(|| panic!("the quoted value `{value}` is not one the test reads"))
    }

    /// The job that `line` starts, if it is a job's key under `jobs:`: a line indented by
    /// two spaces. Such a line that is not a key the test can read panics.
    fn job_key(line: &str) -> Option<&str> {
        let rest = line.strip_prefix("  ")?;
        if rest.starts_with(' ') {
            return None;
        }
        let stripped = strip_comment(rest).strip_suffix(':');
        let key = stripped.unwrap_or_else(|| panic!("`{line}` under `jobs:` is not a job's key"));
        assert!(!key.is_empty(), "a job's key is not empty: `{line}`");
        Some(unquote(key))
    }

    /// The `name:` among a job's `body` lines, a folded (`>-`) one joined into one line.
    fn job_name(body: &[&str]) -> Option<String> {
        let start = body.iter().position(|line| line.starts_with("    name:"))?;
        let value = strip_comment(body.get(start)?).trim_start_matches("    name:").trim_start();
        if value != ">-" {
            assert!(!value.is_empty(), "a job's `name:` holds its value on its line");
            assert!(!value.starts_with(['>', '|']), "the block name `{value}` is not one it reads");
            return Some(unquote(value).to_owned());
        }
        let folded: Vec<&str> = body
            .iter()
            .skip(start + 1)
            .take_while(|line| line.starts_with("      "))
            .map(|line| line.trim())
            .collect();
        assert!(!folded.is_empty(), "a folded name has a line");
        Some(folded.join(" "))
    }

    // Goal: `REQUIRED` is the ruleset's list of required checks, as the setup runbook writes it.
    #[test]
    fn required_checks_are_the_runbooks() {
        let path = workspace_root().join("docs/operations/github-setup.md");
        let runbook = fs::read_to_string(&path).expect("the setup runbook is readable");
        let row = runbook
            .lines()
            .find_map(|line| line.strip_prefix("| Required status checks | "))
            .expect("the runbook has a `Required status checks` row");
        let listed = row.split_once(';').expect("the row lists the checks before a `;`").0;
        let checks: Vec<&str> = listed.split(", ").map(|check| check.trim_matches('`')).collect();
        assert_eq!(checks, REQUIRED, "REQUIRED copies the runbook's row");
    }

    /// Whether the job name `name` is `check`, or an expression that holds `'check'` as one of
    /// the names it can evaluate to. It does not parse the expression, so it would also accept
    /// `'check'` quoted only as an operand of a comparison, such as `x == 'check' && 'other'`:
    /// close enough for the workflows it reads, none of which does that.
    fn names_check(name: &str, check: &str) -> bool {
        assert!(!check.is_empty(), "a check has a name");
        name == check || (name.starts_with("${{") && name.contains(&format!("'{check}'")))
    }

    // Goal: each workflow that `reporters` names for a required check defines a job of that
    // name, plainly or as an expression that can evaluate to it (ratchet-review.yml's).
    #[test]
    fn reporters_define_a_job_of_the_check() {
        let root = workspace_root();
        for check in REQUIRED {
            let files = reporters(check);
            assert!(!files.is_empty(), "{check} has a reporter");
            for file in files {
                let text = fs::read_to_string(root.join(file)).expect("a reporter exists");
                let names = job_names(&text);
                let defines = names.iter().any(|name| names_check(name, check));
                assert!(defines, "{file} defines no job named {check}: {names:?}");
            }
        }
    }

    // Goal: `job_names` reads plain, folded, quoted, commented and missing names, keys with a
    // trailing comment, comments at any column, and stops at the next section.
    #[test]
    fn job_names_reads_each_form() {
        let text = concat!(
            "name: w\njobs: # the jobs\n  plain:\n    name: gate\n    steps: []\n",
            "  # a comment\n  folded:\n    name: >-\n      ${{ a && 'ratchet'\n",
            "      || 'b' }}\n    runs-on: x\n  bare:\n    runs-on: x\n",
            "# --- a section ---\n\n  double:\n    name: \"bare metal\"\n",
            "  single: # the key's comment\n    name: 'test integrity' # a note\n",
            "  commented:\n    name: lints (UI tests) # a note\n",
            "  'quoted-key':\n    runs-on: x\non: push\n",
            "  late:\n    name: no\n",
        );
        let names = job_names(text);
        let expected = [
            "gate",
            "${{ a && 'ratchet' || 'b' }}",
            "bare",
            "bare metal",
            "test integrity",
            "lints (UI tests)",
            "quoted-key",
        ];
        assert_eq!(names, expected, "{names:?}");
    }

    // Goal: no workflow that `reporters` leaves out defines a job named after a required check,
    // so a job moved to another workflow, or a new one, fails here until `reporters` lists it.
    #[test]
    fn only_the_reporters_define_a_job_of_a_required_check() {
        let directory = workspace_root().join(".github/workflows");
        let mut files: Vec<String> = fs::read_dir(&directory)
            .expect("the workflows are readable")
            .map(|entry| entry.expect("a workflow entry").file_name().to_string_lossy().into())
            .collect();
        files.sort();
        assert!(files.len() >= 3, "the workflows are found: {files:?}");
        for file in files {
            let text = fs::read_to_string(directory.join(&file)).expect("a workflow is readable");
            let path = format!(".github/workflows/{file}");
            let names = job_names(&text);
            let reported: Vec<&str> = REQUIRED
                .into_iter()
                .filter(|check| names.iter().any(|name| names_check(name, check)))
                .collect();
            let unlisted: Vec<&&str> = reported
                .iter()
                .filter(|check| !reporters(check).contains(&path.as_str()))
                .collect();
            assert!(unlisted.is_empty(), "{path} reports {unlisted:?}, which `reporters` omits");
        }
    }
}
