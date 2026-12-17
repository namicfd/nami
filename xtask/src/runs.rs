//! `cargo xtask runs latest`: the newest run of every check on one commit, and whether the
//! required checks passed there.
//!
//! GitHub's `statusCheckRollup` and `gh pr checks` mix a cancelled or older attempt with the
//! re-run that replaced it, so a reader who scans them for a failure can see red on a green
//! head, or green on a head whose newest run failed. This command asks for every check run on
//! the commit (`commits/<sha>/check-runs?filter=all`), keeps the newest of each name per app
//! (the highest ID: GitHub numbers check runs in the order it creates them, so a re-run's is
//! higher), and prints one line per check and an `overall:` line:
//!
//! ```text
//! head 0123456789abcdef0123456789abcdef01234567
//! gate                     completed   success    https://github.com/o/r/actions/runs/9/job/7
//! ratchet                  in_progress -          https://github.com/o/r/actions/runs/8/job/6
//! overall: pending (gate success; lints (UI tests) not reported; ratchet in_progress; ...)
//! ```
//!
//! The verdict reads only the required checks, [`REQUIRED`]: `green` when the newest run of each
//! completed with `success`, `neutral` or `skipped` (what the ruleset accepts); `red` when the
//! newest run of one completed with any other conclusion, `cancelled` included; otherwise
//! `pending`. It exits with success only for `green`. Commit statuses (the older status API) are
//! not read: no required check uses it.
//!
//! `--pr <n>` reads the pull request's head; with `--head <sha>` too, it fails unless the head
//! is still `<sha>`, so an approval never rests on an older head's runs.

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

/// Where the required checks of a commit stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The newest run of every required check passed.
    Green,
    /// No newest run of a required check failed, but one has not passed yet.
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

/// Reads one entry of GitHub's `check_runs` array.
///
/// # Errors
///
/// When a field that the report needs is missing or has the wrong type.
pub fn check_run_from_json(value: &Value) -> Result<CheckRun, String> {
    let identifier = match value.get("id") {
        Some(Value::Number(digits)) => digits.parse().ok().filter(|parsed: &u64| *parsed > 0),
        _ => None,
    };
    let conclusion = optional_string(value, "conclusion")?;
    let run = CheckRun {
        identifier: identifier.ok_or("a check run has no `id`")?,
        name: string_at(value, &["name"])?,
        app: string_at(value, &["app", "slug"])?,
        status: string_at(value, &["status"])?,
        conclusion: (!conclusion.is_empty()).then_some(conclusion),
        url: optional_string(value, "html_url")?,
    };
    if run.name.is_empty() {
        return Err("a check run has an empty `name`".to_owned());
    }
    assert!(run.identifier > 0, "a check run read has an ID");
    Ok(run)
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

/// The state of one required check among the newest runs: its conclusion, its status while it
/// runs, or `not reported`. Only GitHub Actions' run counts, as the ruleset names that source.
fn required_state(newest: &[CheckRun], name: &str) -> (Verdict, String) {
    assert!(REQUIRED.contains(&name), "only required checks decide the verdict");
    let found = newest.iter().find(|run| run.name == name && run.app == ACTIONS);
    let Some(run) = found else {
        return (Verdict::Pending, "not reported".to_owned());
    };
    assert!(
        run.conclusion.is_some() || run.status != "completed",
        "GitHub gives every completed run a conclusion"
    );
    match &run.conclusion {
        Some(conclusion) if PASSING.contains(&conclusion.as_str()) => {
            (Verdict::Green, conclusion.clone())
        }
        Some(conclusion) => (Verdict::Red, conclusion.clone()),
        None => (Verdict::Pending, run.status.clone()),
    }
}

/// The verdict over the required checks, and the `overall:` line that explains it.
#[must_use]
pub fn verdict(newest: &[CheckRun]) -> (Verdict, String) {
    let states: Vec<(Verdict, String)> =
        REQUIRED.iter().map(|name| required_state(newest, name)).collect();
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
    assert_eq!(states.len(), REQUIRED.len(), "one state per required check");
    (overall, line)
}

/// The whole report for `head`: one line per newest run, then the `overall:` line.
#[must_use]
pub fn report(head: &str, runs: &[CheckRun]) -> (Verdict, String) {
    assert!(is_sha(head), "the head is a full commit SHA");
    let newest = latest(runs);
    let mut lines = vec![format!("head {head}")];
    for run in &newest {
        let conclusion = run.conclusion.as_deref().unwrap_or("-");
        let app = if run.app == ACTIONS { String::new() } else { format!(" [{}]", run.app) };
        lines.push(format!(
            "{:<24} {:<11} {:<10} {}{app}",
            run.name, run.status, conclusion, run.url
        ));
    }
    let (overall, line) = verdict(&newest);
    lines.push(line);
    let text = lines.join("\n") + "\n";
    assert!(text.ends_with('\n'), "the report ends its last line");
    (overall, text)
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

/// The report that `arguments` ask for. `pull_head` gives a pull request's head SHA, and
/// `check_runs` a commit's check runs as `gh api --jq '.check_runs[]'` prints them.
///
/// # Errors
///
/// A usage message, a moved head, or what GitHub's answer lacked.
pub fn execute(
    arguments: &[&str],
    pull_head: &dyn Fn(u32) -> Result<String, String>,
    check_runs: &dyn Fn(&str) -> Result<String, String>,
) -> Result<(Verdict, String), String> {
    let request = parse_request(arguments)?;
    let current = request.pull.map(pull_head).transpose()?;
    let head = resolve_head(&request, current.as_deref())?;
    let runs: Result<Vec<CheckRun>, String> =
        parse_lines(&check_runs(&head)?)?.iter().map(check_run_from_json).collect();
    let (overall, text) = report(&head, &runs?);
    assert!(text.starts_with(&format!("head {head}\n")), "the report names the head it read");
    Ok((overall, text))
}

/// Runs `cargo xtask runs <arguments>` as `GH_TOKEN`: prints the report, and exits with success
/// only when the required checks are green.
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
    match execute(arguments, &pull_head, &check_runs) {
        Ok((overall, text)) => {
            print!("{text}");
            if overall == Verdict::Green { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Err(message) => {
            eprintln!("runs: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CheckRun, REQUIRED, Request, Verdict, check_run_from_json, execute, latest, parse_request,
        report, resolve_head, verdict,
    };
    use crate::issue::github::parse_lines;

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    /// `gh api --paginate commits/<sha>/check-runs?filter=all --jq '.check_runs[]'`, trimmed
    /// to the fields read: `gate` was cancelled by a newer push of the same head and re-run
    /// green, `lints (UI tests)` failed once and passed on its second attempt, `ratchet` failed
    /// after an older success, and `review` from another app is still running.
    const CHECK_RUNS: &str = concat!(
        r#"{"id": 101, "name": "gate", "status": "completed", "conclusion": "cancelled", "#,
        r#""started_at": "2026-12-17T08:00:00Z", "app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/1/job/101"}"#,
        "\n",
        r#"{"id": 205, "name": "gate", "status": "completed", "conclusion": "success", "#,
        r#""started_at": "2026-12-17T08:05:00Z", "app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://github.com/o/r/actions/runs/2/job/205"}"#,
        "\n",
        r#"{"id": 102, "name": "lints (UI tests)", "status": "completed", "#,
        r#""conclusion": "failure", "started_at": "2026-12-17T08:00:00Z", "#,
        r#""app": {"slug": "github-actions"}, "html_url": "https://x/102"}"#,
        "\n",
        r#"{"id": 300, "name": "lints (UI tests)", "status": "completed", "#,
        r#""conclusion": "success", "started_at": "2026-12-17T09:00:00Z", "#,
        r#""app": {"slug": "github-actions"}, "html_url": "https://x/300"}"#,
        "\n",
        r#"{"id": 103, "name": "ratchet", "status": "completed", "conclusion": "success", "#,
        r#""started_at": "2026-12-17T08:01:00Z", "app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://x/103"}"#,
        "\n",
        r#"{"id": 301, "name": "ratchet", "status": "completed", "conclusion": "failure", "#,
        r#""started_at": "2026-12-17T09:01:00Z", "app": {"slug": "github-actions"}, "#,
        r#""html_url": "https://x/301"}"#,
        "\n",
        r#"{"id": 400, "name": "review", "status": "in_progress", "conclusion": null, "#,
        r#""started_at": "2026-12-17T09:02:00Z", "app": {"slug": "nami-reviewer"}, "#,
        r#""html_url": null}"#,
        "\n",
    );

    fn runs() -> Vec<CheckRun> {
        let values = parse_lines(CHECK_RUNS).expect("the fixture is JSON lines");
        values.iter().map(|value| check_run_from_json(value).expect("a check run")).collect()
    }

    /// A run of `name`: completed with `conclusion`, or queued without one.
    fn run(identifier: u64, name: &str, conclusion: Option<&str>) -> CheckRun {
        CheckRun {
            identifier,
            name: name.to_owned(),
            app: "github-actions".to_owned(),
            status: if conclusion.is_some() { "completed" } else { "queued" }.to_owned(),
            conclusion: conclusion.map(str::to_owned),
            url: String::new(),
        }
    }

    /// Passing runs of every required check, with IDs from 1.
    fn all_passing() -> Vec<CheckRun> {
        let conclusions = ["success", "skipped", "success", "neutral", "success"];
        (1..)
            .zip(REQUIRED.iter().zip(conclusions))
            .map(|(identifier, (name, conclusion))| run(identifier, name, Some(conclusion)))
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
        let (overall, line) = verdict(&newest);
        assert_eq!(overall, Verdict::Red);
        assert_eq!(
            line,
            "overall: red (gate success; lints (UI tests) success; ratchet failure; \
             test integrity not reported; bare metal not reported)"
        );
    }

    // Goal: the order of the API's answer does not matter, and the higher ID wins also when
    // its run started first or is still queued.
    #[test]
    fn the_highest_id_is_the_newest_in_any_order() {
        let mut reversed = runs();
        reversed.reverse();
        assert_eq!(latest(&reversed), latest(&runs()));

        let queued = [run(9, "gate", None), run(8, "gate", Some("failure"))];
        let newest = latest(&queued);
        assert_eq!(newest[0].identifier, 9);
        assert!(verdict(&newest).1.starts_with("overall: pending (gate queued;"));
        assert_eq!(latest(&[queued[1].clone(), queued[0].clone()]), newest);
    }

    // Goal: green needs every required check's newest run to pass; a missing one is pending,
    // a cancelled or failed one is red, and skipped and neutral count as passing, as the
    // ruleset counts them. Checks outside REQUIRED never change the verdict.
    #[test]
    fn the_verdict_reads_only_the_required_checks() {
        let mut all = all_passing();
        all.push(run(20, "adr clashes", Some("failure")));
        let (overall, text) = report(HEAD, &all);
        assert_eq!(overall, Verdict::Green, "{text}");
        assert!(text.starts_with(&format!("head {HEAD}\nadr clashes ")), "{text}");
        assert!(text.ends_with(
            "overall: green (gate success; lints (UI tests) skipped; ratchet success; \
             test integrity neutral; bare metal success)\n"
        ));

        let missing = verdict(&latest(&all[..4]));
        assert_eq!(missing.0, Verdict::Pending);
        assert!(missing.1.ends_with("bare metal not reported)"), "{}", missing.1);

        let mut failed = all.clone();
        failed.push(run(21, "test integrity", Some("failure")));
        assert_eq!(verdict(&latest(&failed)).0, Verdict::Red);

        all.push(run(22, "ratchet", Some("cancelled")));
        assert_eq!(verdict(&latest(&all)).0, Verdict::Red);

        // Another app's check of the same name is listed, but never stands in for Actions'.
        let mut other_app = run(23, "ratchet", Some("success"));
        other_app.app = "someone".to_owned();
        all.push(other_app);
        assert_eq!(verdict(&latest(&all)).0, Verdict::Red);
        assert!(report(HEAD, &all).1.contains(" [someone]\n"), "the other app is named");
    }

    // Goal: a broken entry is an error that names the field, not a skipped run.
    #[test]
    fn broken_check_runs_are_errors() {
        let values = parse_lines(concat!(
            r#"{"name": "gate", "status": "completed", "app": {"slug": "a"}}"#,
            "\n",
            r#"{"id": 1, "status": "completed", "app": {"slug": "a"}}"#,
            "\n",
            r#"{"id": 1, "name": "gate", "status": "completed", "conclusion": 3, "#,
            r#""app": {"slug": "a"}}"#,
            "\n",
        ))
        .expect("JSON lines");
        let errors: Vec<String> =
            values.iter().map(|value| check_run_from_json(value).expect_err("broken")).collect();
        assert!(errors[0].contains("`id`"), "{}", errors[0]);
        assert!(errors[1].contains("`name`"), "{}", errors[1]);
        assert!(errors[2].contains("`conclusion`"), "{}", errors[2]);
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

    // Goal: the command reads the PR's head only for `--pr`, reads the check runs of the head
    // it resolved, and passes GitHub's errors on.
    #[test]
    fn execute_reads_the_resolved_head() {
        let no_pull = |_: u32| -> Result<String, String> { panic!("no PR was asked for") };
        let pull = |number: u32| -> Result<String, String> {
            assert_eq!(number, 12, "the PR asked for");
            Ok(HEAD.to_owned())
        };
        let fixture = |head: &str| -> Result<String, String> {
            assert_eq!(head, HEAD, "the runs of the resolved head");
            Ok(CHECK_RUNS.to_owned())
        };
        let (overall, text) =
            execute(&["latest", "--head", HEAD], &no_pull, &fixture).expect("a report");
        assert_eq!(overall, Verdict::Red);
        assert!(text.starts_with(&format!("head {HEAD}\ngate ")), "{text}");
        assert_eq!(execute(&["latest", "--pr", "12"], &pull, &fixture), Ok((overall, text)));

        let down = |_: &str| -> Result<String, String> { Err("GitHub is down".to_owned()) };
        assert_eq!(
            execute(&["latest", "--pr", "12"], &pull, &down),
            Err("GitHub is down".to_owned())
        );
        let broken = |_: &str| -> Result<String, String> { Ok("{\"id\": 1}\n".to_owned()) };
        assert!(execute(&["latest", "--head", HEAD], &no_pull, &broken).is_err());
    }
}
