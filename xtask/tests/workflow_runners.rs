//! Which jobs may run on the maintainer's self-hosted `nami-home` runner (ADR-20261202-2031,
//! ADR-20261203-0937, ADR-20261204-1236, ADR-20261204-0829, ADR-20261204-1907,
//! ADR-20261205-0356, ADR-20261207-0230). Each job of
//! `.github/workflows/` names its runner on one `runs-on:` line. The jobs that a repository
//! variable may send home are listed here with their exact line, the event and fork guard
//! included, except for the Bazel job, whose event and fork guard is its `if:`
//! ([`BAZEL_RUNS_ON`]); every other job asks for one of GitHub's hosted runners by its label. A
//! job that moves to the home runner, or leaves it, changes this test and an ADR together.

use std::fs;
use std::panic::catch_unwind;
use std::path::Path;

/// The `runs-on:` line of the jobs that run the required checks: home for a pull request from
/// this repository while `NAMI_CHECKS_RUNNER` names the runner, and GitHub's `ubuntu-latest`
/// for every other event (a merge group, a push to `main`), for a fork's pull request, and when
/// the variable is unset. A push to `main` runs on GitHub so that it saves the caches that the
/// merge groups restore (ADR-20261204-1236, ADR-20261204-0829).
const CHECKS_RUNS_ON: &str = "${{ ((github.event_name != 'pull_request' \
                              || github.event.pull_request.head.repo.fork) && 'ubuntu-latest') \
                              || fromJSON(vars.NAMI_CHECKS_RUNNER || '\"ubuntu-latest\"') }}";

/// The `runs-on:` line of the nightly mutants shards: home while `NAMI_NIGHTLY_RUNNER` names
/// the runner, GitHub's `ubuntu-latest` otherwise.
const NIGHTLY_RUNS_ON: &str = "${{ fromJSON(vars.NAMI_NIGHTLY_RUNNER || '\"ubuntu-latest\"') }}";

/// The `runs-on:` line of the Bazel job: the runner that its own variable `NAMI_BAZEL_RUNNER`
/// names (ADR-20261204-1907). The job runs only while the variable is set, for a pull request
/// from this repository or a merge group (ADR-20261205-0356), and never for a fork's pull
/// request or a push: its `if:` says so, and `ci_gate_recipes` checks that `if:`
/// to the letter (`BAZEL_PATH_IF`), so the fork guard is there, not here. The fallback to
/// `ubuntu-latest` only keeps the expression valid while the variable is unset.
const BAZEL_RUNS_ON: &str = "${{ fromJSON(vars.NAMI_BAZEL_RUNNER || '\"ubuntu-latest\"') }}";

/// The jobs whose `runs-on:` is [`BAZEL_RUNS_ON`]: `gate (bazel)`.
const BAZEL_JOBS: [(&str, &str); 1] = [("ci.yml", "bazel")];

/// The `runs-on:` line of the ratchet's jobs: in a merge group, the runner that
/// `NAMI_BAZEL_RUNNER` names, as for `gate (bazel)`, or `ubuntu-latest` while it is unset; on
/// every other event, [`CHECKS_RUNS_ON`]'s choice (ADR-20261207-0230).
const RATCHET_RUNS_ON: &str = "${{ (github.event_name == 'merge_group' \
                               && fromJSON(vars.NAMI_BAZEL_RUNNER || '\"ubuntu-latest\"')) \
                               || ((github.event_name != 'pull_request' \
                               || github.event.pull_request.head.repo.fork) && 'ubuntu-latest') \
                               || fromJSON(vars.NAMI_CHECKS_RUNNER || '\"ubuntu-latest\"') }}";

/// The jobs whose `runs-on:` is [`RATCHET_RUNS_ON`]: `ratchet (head)` and `ratchet`.
const RATCHET_JOBS: [(&str, &str); 2] =
    [("guardrails.yml", "ratchet-head"), ("guardrails.yml", "ratchet")];

/// The jobs, as workflow file and job key, whose `runs-on:` is [`CHECKS_RUNS_ON`]: `gate
/// (checks)`, `gate (tests)`, `gate (release-checked tests)`, `lints (UI tests)` and `base gate`.
/// Not the aggregator `gate`, nor `ratchet (pull request head)`.
const CHECKS_JOBS: [(&str, &str); 5] = [
    ("ci.yml", "checks"),
    ("ci.yml", "tests"),
    ("ci.yml", "release-checked"),
    ("ci.yml", "lints"),
    ("guardrails.yml", "base-gate"),
];

/// The jobs whose `runs-on:` is [`NIGHTLY_RUNS_ON`]: `mutants (full) <workspace> <k>/<n>`.
const NIGHTLY_JOBS: [(&str, &str); 1] = [("post-merge.yml", "mutants-full")];

/// The labels of GitHub's hosted runners that every other job may ask for.
const GITHUB_HOSTED: [&str; 2] = ["ubuntu-latest", "macos-latest"];

/// A job of a workflow, and the values of its `runs-on:` lines.
struct Job {
    workflow: String,
    key: String,
    runs_on: Vec<String>,
}

/// The jobs of `workflow`, the text of the file `name`. A job's header is its key, two spaces
/// deep, then a colon, below the line `jobs:`; its `runs-on:` lines are four spaces deep. Lines
/// that are blank or comments are skipped, and anything else that is not indented ends the
/// jobs.
fn jobs(name: &str, workflow: &str) -> Vec<Job> {
    let (_, rest) =
        workflow.split_once("\njobs:\n").unwrap_or_else(|| panic!("{name} has a line `jobs:`"));
    let mut found: Vec<Job> = Vec::new();
    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        assert!(line.starts_with("  "), "{name}: the jobs end the file: {line}");
        if let Some(value) = line.strip_prefix("    runs-on:") {
            let job = found.last_mut().unwrap_or_else(|| panic!("{name}: a job above: {line}"));
            job.runs_on.push(value.trim().to_owned());
        } else if !line.starts_with("   ") {
            let header = line.trim().strip_suffix(':');
            let key = header.unwrap_or_else(|| panic!("{name}: a job's header `  <key>:`: {line}"));
            assert!(found.iter().all(|job| job.key != key), "{name}: job `{key}` once");
            found.push(Job { workflow: name.to_owned(), key: key.to_owned(), runs_on: Vec::new() });
        } else {
            // A line of the job above, deeper than its keys: a step, or a script.
        }
    }
    assert!(!found.is_empty(), "{name} has jobs");
    found
}

/// Every job of every workflow in `.github/workflows/`, in the order of the sorted file names.
fn all_jobs() -> Vec<Job> {
    let directory = xtask::workspace_root().join(".github/workflows");
    let entries =
        fs::read_dir(&directory).unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    let mut names: Vec<String> = Vec::new();
    for listed in entries {
        let entry = listed.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        let name = entry.file_name().into_string().expect("a workflow's name is UTF-8");
        let extension = Path::new(&name).extension().and_then(|text| text.to_str());
        let lowercase = extension.map(str::to_ascii_lowercase);
        if matches!(lowercase.as_deref(), Some("yml" | "yaml")) {
            names.push(name);
        }
    }
    names.sort();
    assert!(names.iter().any(|name| name == "ci.yml"), "ci.yml is among {names:?}");
    let mut found: Vec<Job> = Vec::new();
    for name in &names {
        let path = directory.join(name);
        let text =
            fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        found.extend(jobs(name, &text));
    }
    found
}

/// The `runs-on:` that `job` must have: [`CHECKS_RUNS_ON`] for [`CHECKS_JOBS`],
/// [`NIGHTLY_RUNS_ON`] for [`NIGHTLY_JOBS`], [`BAZEL_RUNS_ON`] for [`BAZEL_JOBS`],
/// [`RATCHET_RUNS_ON`] for [`RATCHET_JOBS`], and `None` for a job on GitHub's runners.
fn expected_runs_on(job: &Job) -> Option<&'static str> {
    let place = (job.workflow.as_str(), job.key.as_str());
    let checks = CHECKS_JOBS.contains(&place);
    let nightly = NIGHTLY_JOBS.contains(&place);
    let bazel = BAZEL_JOBS.contains(&place);
    let ratchet = RATCHET_JOBS.contains(&place);
    let lists = [checks, nightly, bazel, ratchet].iter().filter(|listed| **listed).count();
    assert!(lists <= 1, "{place:?} is listed once");
    if checks {
        Some(CHECKS_RUNS_ON)
    } else if nightly {
        Some(NIGHTLY_RUNS_ON)
    } else if bazel {
        Some(BAZEL_RUNS_ON)
    } else if ratchet {
        Some(RATCHET_RUNS_ON)
    } else {
        None
    }
}

// Goal: only the listed jobs can run on the home runner, each behind its own variable, and the
// checks' jobs keep the event and fork guard. Method: read every workflow's jobs and their
// `runs-on:` lines; each job has exactly one; a listed job's is the exact line listed for it, and
// every other job's is a label of GitHub's hosted runners, so `gate`, `ratchet (pull request head)`
// and the jobs of `queue.yml` and `review.yml`, which hold keys, cannot ask for the runner.
// Every listed job exists, so a renamed job fails too.
#[test]
fn only_the_listed_jobs_may_run_at_home() {
    let all = all_jobs();
    for job in &all {
        let place = format!("{} job `{}`", job.workflow, job.key);
        let [runs_on] = job.runs_on.as_slice() else {
            panic!("{place} has one `runs-on:` line: {:?}", job.runs_on);
        };
        match expected_runs_on(job) {
            Some(expected) => assert_eq!(
                runs_on, expected,
                "{place} asks for the home runner exactly as \
                 xtask/tests/workflow_runners.rs lists (ADR-20261203-0937)"
            ),
            None => assert!(
                GITHUB_HOSTED.contains(&runs_on.as_str()),
                "{place} runs on GitHub's hosted runners, one of {GITHUB_HOSTED:?}, unless \
                 xtask/tests/workflow_runners.rs and an ADR list it: {runs_on}"
            ),
        }
    }
    let listed = CHECKS_JOBS.iter().chain(NIGHTLY_JOBS.iter()).chain(BAZEL_JOBS.iter());
    for (workflow, key) in listed.chain(RATCHET_JOBS.iter()) {
        let found = all.iter().any(|job| job.workflow == *workflow && job.key == *key);
        assert!(found, "{workflow} has the listed job `{key}`");
    }
}

// Goal: the reader fails closed on shapes it does not know, and reads the shape it knows.
// Method: a job with two `runs-on:` lines is read as two values, which the test rejects; a
// `runs-on:` above every job, a job written twice, a header without a colon and text at the
// margin after `jobs:` each fail for the reason they name. A comment and a blank line are
// skipped, and the step lines deeper than four spaces are not read.
#[test]
fn reader_fails_closed() {
    let read = |lines: &str| {
        let text = format!("name: x\njobs:\n{lines}");
        catch_unwind(move || jobs("x.yml", &text).len())
    };
    let good = "  # A comment.\n\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: \
                echo runs-on: no\n  b:\n    runs-on: x\n";
    assert_eq!(read(good).ok(), Some(2), "two jobs");
    let twice = "name: x\njobs:\n  a:\n    runs-on: x\n    runs-on: y\n";
    let parsed = jobs("x.yml", twice);
    assert_eq!(parsed.len(), 1, "one job");
    assert_eq!(parsed.iter().map(|job| job.runs_on.len()).sum::<usize>(), 2, "two values");
    assert!(read("    runs-on: x\n").is_err(), "a runs-on above every job");
    assert!(read("  a:\n  a:\n").is_err(), "a job twice");
    assert!(read("  a\n").is_err(), "a header without a colon");
    assert!(read("  a:\nother: x\n").is_err(), "text at the margin");
}
