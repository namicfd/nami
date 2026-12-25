//! What the CI workflows run, read from their files: a CI change comes with a test that reads
//! the workflow it changes. Also the configuration that `//:deny_apps` runs with.
//!
//! The workflows are read as lines, without a YAML parser, in the shapes they use: a job starts
//! at a key indented by two spaces under `jobs:`, perhaps with a comment after it, the job's own
//! keys are indented by four, and a step's command is a `run:` line or the lines of its `run: |`
//! block. A workflow in any other shape fails these tests.
//!
//! Known limits: the readers follow the forms that `main`'s workflows use. A form that they do
//! not use stays a known limit, written down at its reader. Shapes that the readers cannot follow
//! fail them instead, where they can tell, such as a job's `steps` key in another form than a
//! `steps:` line ([`steps_of`]).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use xtask::determinism::HASHES_FILE;
use xtask::tidy::app_crates;

/// The text of the file at `relative` from the repository root.
fn read(relative: &str) -> String {
    let path = xtask::workspace_root().join(relative);
    assert!(path.is_file(), "{} exists", path.display());
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// One job of a workflow: its key under `jobs:` and its lines, trimmed, comments left out,
/// with the indentation each line had.
struct Job {
    key: String,
    lines: Vec<String>,
    indents: Vec<usize>,
}

impl Job {
    /// The value of the job's `key: value` line at the job's own level, such as `runs-on`.
    fn value(&self, key: &str) -> Option<&str> {
        let prefix = format!("{key}: ");
        self.lines.iter().find_map(|line| line.strip_prefix(prefix.as_str()))
    }

    /// The index of the first line that equals `line`, or fails.
    fn position(&self, line: &str) -> usize {
        let found = self.lines.iter().position(|candidate| candidate == line);
        found.unwrap_or_else(|| panic!("job `{}` has the line `{line}`", self.key))
    }
}

/// The jobs of `workflow`, in order. A job starts at a line under `jobs:` that is indented by
/// two spaces and ends in `:`, before any ` #` comment, and runs to the next such line. Any
/// other line at two spaces fails, as does a job whose first key is not at four.
fn jobs(workflow: &str) -> Vec<Job> {
    let (_, body) = workflow.split_once("\njobs:\n").expect("the workflow has `jobs:`");
    let mut found: Vec<Job> = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        assert!(indent >= 2, "every line under `jobs:` is indented: {line}");
        if indent == 2 {
            let uncommented =
                trimmed.split_once(" #").map_or(trimmed, |(before, _)| before.trim_end());
            let named = uncommented.strip_suffix(':');
            let key = named.unwrap_or_else(|| panic!("a job's key under `jobs:`: {line}"));
            found.push(Job { key: key.to_owned(), lines: Vec::new(), indents: Vec::new() });
            continue;
        }
        let job = found.last_mut().unwrap_or_else(|| panic!("a job before {line}"));
        let first = job.lines.is_empty();
        assert!(!first || indent == 4, "job `{}`'s keys are indented by four: {line}", job.key);
        job.lines.push(trimmed.to_owned());
        job.indents.push(indent);
    }
    assert!(!found.is_empty(), "the workflow has jobs");
    found
}

/// Fails if a line of `job` is one of the keys `names`, such as `continue-on-error`, in any
/// spelling [`key_of`] reads, which would let a step fail or be skipped while the job passes.
fn assert_unconditional(job: &Job, names: &[&str]) {
    assert!(!names.is_empty(), "job `{}`: some keys to look for", job.key);
    for line in &job.lines {
        let found = names.iter().find(|name| key_of(line, name).is_some());
        assert!(found.is_none(), "job `{}` has no `{line}`", job.key);
    }
}

/// The job of `workflow` whose `name:` is `name`, or fails.
fn job_named(workflow: &str, name: &str) -> Job {
    let all = jobs(workflow);
    let mut named = all.into_iter().filter(|job| job.value("name") == Some(name));
    let job = named.next().unwrap_or_else(|| panic!("a job named `{name}`"));
    assert!(named.next().is_none(), "one job named `{name}`");
    job
}

/// The condition under which the macOS gate saves the macOS Bazel cache, and checks its budget
/// first (ADR-20261205-1214, points 5 and 6; ADR-20261205-1817).
const SAVE_CONDITION: &str = "github.event_name == 'push' && github.ref == 'refs/heads/main' && \
                              env.NAMI_BAZEL_CACHE_HIT != 'true'";

/// The column of the key `name` in `line`, as `Job` keeps it, and its value, when the line is
/// that key after an optional `-` and any spaces: bare or quoted, with any spaces before its
/// colon.
///
/// Known limit: YAML spells a key in more ways than these, which `main`'s workflows do not use
/// and which are not read: an anchor or a tag before the key (`&a if:`, `!!str if:`), an explicit
/// key (`? if`), and a quoted key with an escape in it (`"i\x66":`).
fn key_of<'line>(line: &'line str, name: &str) -> Option<(usize, &'line str)> {
    assert!(!name.is_empty(), "a key has a name");
    assert!(!name.ends_with(':'), "a key's name, without its colon: {name}");
    let key = line.strip_prefix('-').map_or(line, str::trim_start);
    let spellings = [name.to_owned(), format!("\"{name}\""), format!("'{name}'")];
    let after = spellings.iter().find_map(|spelling| key.strip_prefix(spelling.as_str()))?;
    let value = after.trim_start().strip_prefix(':')?;
    Some((line.len() - key.len(), value.trim()))
}

/// The column of the `if` key in `line` and its value, in any spelling [`key_of`] reads.
fn if_key(line: &str) -> Option<(usize, &str)> {
    key_of(line, "if")
}

/// Whether `line` opens a list item written as a flow mapping (`- {...}`): a step, whose keys no
/// reader here reads, or another item, such as a matrix's `include:` entry.
fn flow_item(line: &str) -> bool {
    line.strip_prefix('-').is_some_and(|item| item.trim_start().starts_with('{'))
}

/// Every `if:` of `job`'s steps, with its line's index. The value is the text after the key,
/// unless that is a block's indicator (`>-`, `|`), and the lines below it that are deeper than
/// the key, which continue it, joined by spaces, which GitHub's expressions read the same as
/// the newlines of a `|` block. Fails on an `if:` of the job itself, at the job's level of
/// four, which skips every step at once, on an `if:` without a value, and on any list item
/// written as a flow mapping (`- {...}`), a step or not, whose keys it cannot read.
fn conditions(job: &Job) -> Result<Vec<(usize, String)>, String> {
    let mut found = Vec::new();
    for (index, (line, depth)) in job.lines.iter().zip(&job.indents).enumerate() {
        if flow_item(line) {
            return Err(format!("job `{}` writes a list item as a flow mapping: {line}", job.key));
        }
        let Some((column, value)) = if_key(line) else { continue };
        if *depth == 4 {
            return Err(format!("job `{}` has a condition of its own: {line}", job.key));
        }
        let block = value.starts_with('>') || value.starts_with('|');
        let first = if block { "" } else { value };
        let key_depth = depth + column;
        let after = job.lines.iter().zip(&job.indents).skip(index + 1);
        let deeper = after.take_while(|(_, under)| **under > key_depth);
        let mut parts: Vec<&str> = deeper.map(|(text, _)| text.as_str()).collect();
        parts.insert(0, first);
        let condition = parts.join(" ").trim().to_owned();
        if condition.is_empty() {
            return Err(format!("job `{}`: the `if:` at {index} has no value", job.key));
        }
        found.push((index, condition));
    }
    Ok(found)
}

/// Whether every step's `if:` of `job` is one of `allowed`, and the job has no `if:` of its
/// own, so that no step is skipped on another condition.
fn check_conditions(job: &Job, allowed: &[&str]) -> Result<(), String> {
    for (index, condition) in conditions(job)? {
        if !allowed.contains(&condition.as_str()) {
            let key = &job.key;
            return Err(format!("job `{key}` skips the step at {index} on: {condition}"));
        }
    }
    Ok(())
}

/// The lines of the step that holds the line at `index`: from the step's start, its `- ` line,
/// to the next `- ` line at the same indentation, or the job's end.
fn step_at(job: &Job, index: usize) -> &[String] {
    let range = step_range(job, index);
    assert!(range.contains(&index), "job `{}`: the step holds the line at {index}", job.key);
    job.lines.get(range).expect("the step is in the job")
}

/// The indices of the lines of the step that holds the line at `index`, as `step_at` finds them.
fn step_range(job: &Job, index: usize) -> Range<usize> {
    let lines = job.lines.get(..=index).expect("the line is in the job");
    let found_start = lines.iter().rposition(|line| line.starts_with("- "));
    let start = found_start.unwrap_or_else(|| panic!("job `{}` has a step at {index}", job.key));
    let indent = job.indents.get(start).expect("each line has its indentation");
    let mut after = job.lines.iter().zip(&job.indents).skip(index + 1);
    let next = after.position(|(line, depth)| depth == indent && line.starts_with("- "));
    let end = next.map_or(job.lines.len(), |offset| index + 1 + offset);
    assert!(start <= index, "job `{}`: the step starts at or before {index}", job.key);
    start..end
}

/// The condition of the step that holds the line at `index`, if it has one, as `conditions`
/// reads it, in any spelling it reads.
fn condition_at(job: &Job, index: usize) -> Option<String> {
    let step = step_range(job, index);
    let all = conditions(job).unwrap_or_else(|error| panic!("{error}"));
    let mut held = all.into_iter().filter(|(line, _)| step.contains(line));
    let found = held.next().map(|(_, condition)| condition);
    assert!(held.next().is_none(), "job `{}`: the step at {index} has one `if`", job.key);
    found
}

/// The workflow that holds the macOS job of every gpui app.
const GPUI_APPS: &str = ".github/workflows/gpui-apps.yml";

/// What the macOS job of one gpui app runs, where the apps differ.
struct MacosJob {
    /// The app: its package, its directory under `apps/` and its binary. The job is
    /// `<app> (macos)`.
    app: &'static str,
    /// The packages whose tests it runs, as Bazel patterns.
    tested: &'static str,
    /// The binary's arguments that render a state to `$png`.
    render: &'static str,
    /// The PNG's name in the runner's temporary directory.
    png: &'static str,
}

/// The macOS job of each gpui app, sorted by app.
const MACOS_JOBS: [MacosJob; 2] = [
    MacosJob {
        app: "taskui",
        tested: "//apps/taskui/...",
        render: r#""$png""#,
        png: "taskui-board.png",
    },
    MacosJob {
        app: "viewer",
        tested: "//apps/viewer/... //apps/viewer-core/...",
        render: r#"render "$png""#,
        png: "viewer-state.png",
    },
];

/// The path dependencies of the package in `directory`, relative to the repository root, read
/// from the lines of its manifest that hold `path = "<path>"`, in either quotes, spaced or not,
/// in any dependency table.
///
/// A dependency inherited with `workspace = true` is not followed: [`assert_no_inherited_path`]
/// checks that none has a path.
fn path_dependencies(directory: &str) -> Vec<String> {
    let manifest = read(&format!("{directory}/Cargo.toml"));
    let lines = manifest.lines().filter(|line| !line.trim_start().starts_with('#'));
    let unspaced: Vec<String> =
        lines.map(|line| line.replace(' ', "").replace('\'', "\"")).collect();
    let values = unspaced.iter().filter_map(|line| line.split_once("path=\"")?.1.split_once('"'));
    let resolved = values.map(|(value, _)| {
        let mut parts: Vec<&str> = directory.split('/').collect();
        for part in value.split('/') {
            if part == ".." {
                assert!(parts.pop().is_some(), "{directory}: `{value}` stays in the repository");
            } else {
                parts.push(part);
            }
        }
        parts.join("/")
    });
    resolved.collect()
}

/// Fails if the root manifest's `[workspace.dependencies]` holds a path, which a package could
/// inherit unseen by [`path_dependencies`].
fn assert_no_inherited_path() {
    let root = read("Cargo.toml");
    let table = "\n[workspace.dependencies";
    let (_, after) = root.split_once(table).expect("the root has `[workspace.dependencies]`");
    let (entries, rest) = after.split_once("\n[").expect("a table follows it");
    assert!(entries.starts_with("]\n"), "its entries are inline: [workspace.dependencies{entries}");
    assert!(!rest.contains("workspace.dependencies"), "its entries are in one table");
    let path = entries.lines().find(|line| !line.starts_with('#') && line.contains("path"));
    assert_eq!(path, None, "write a path dependency in each package's own manifest");
}

/// The directories of the packages that `app` builds from, its own first: its path
/// dependencies, and theirs.
fn built_from(app: &str) -> Vec<String> {
    let mut found = vec![format!("apps/{app}")];
    for next in 0..100 {
        let Some(directory) = found.get(next).cloned() else { return found };
        for dependency in path_dependencies(&directory) {
            if !found.contains(&dependency) {
                found.push(dependency);
            }
        }
    }
    panic!("`{app}` builds from fewer than 100 packages: {found:?}");
}

/// The patterns of the `paths:` list of `event` in `workflow`, one quoted pattern a line. Blank
/// lines and comments are skipped, and any other line in the list fails.
fn paths_of<'text>(workflow: &'text str, event: &str) -> Vec<&'text str> {
    let opener = format!("  {event}:");
    let text = workflow.lines().filter(|line| {
        let trimmed = line.trim_start();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    });
    let after = text.skip_while(|line| *line != opener).skip(1);
    let block = after.take_while(|line| line.starts_with("    "));
    let list = block.skip_while(|line| *line != "    paths:").skip(1);
    let items = list.take_while(|line| line.starts_with("     "));
    let unquoted = items.map(|line| {
        let inner = line.strip_prefix("      - '").and_then(|rest| rest.strip_suffix('\''));
        inner.unwrap_or_else(|| panic!("a pattern in single quotes: {line}"))
    });
    let patterns: Vec<&str> = unquoted.collect();
    assert!(!patterns.is_empty(), "`{event}` has `paths:`");
    patterns
}

/// Whether one of `patterns` is `<directory>/**`, for `directory` or a directory above it.
fn covers(patterns: &[&str], directory: &str) -> bool {
    assert!(!directory.is_empty(), "a package has a directory");
    let mut roots = patterns.iter().filter_map(|pattern| pattern.strip_suffix("/**"));
    roots.any(|root| Path::new(directory).starts_with(root))
}

// Goal: the macOS job of each gpui app builds and tests it as ADR-20261201-2115, point 5, says: on
// `macos-latest`, the tests that do not render, then the binary, which renders on the main
// thread, and a check that its PNG was written. The binary exits non-zero when the render is one
// colour. Bazel tests the app's targets and builds the binary. Each step comes after the one it
// needs, and no step may fail or be skipped while the job passes: neither the job nor a step has
// a condition. The job saves no Bazel cache, and on a fork's pull request restores no Bazel
// cache (ADR-20261205-1214, point 3).
#[test]
fn the_macos_job_runs_the_tests_and_the_binary() {
    let workflow = read(GPUI_APPS);
    for expected in &MACOS_JOBS {
        assert_tests_and_renders(&workflow, expected);
    }
}

/// Fails unless `workflow` holds the job that `expected` describes.
fn assert_tests_and_renders(workflow: &str, expected: &MacosJob) {
    let MacosJob { app, tested, render: arguments, png } = expected;
    let job = job_named(workflow, &format!("{app} (macos)"));
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
    assert_unconditional(&job, &["continue-on-error"]);
    assert_eq!(check_conditions(&job, &[]), Ok(()), "nothing is skipped");
    let prepare = job.position("- uses: ./.github/actions/bazel-macos");
    let tests = job.position(&format!("bazel/bazel.sh test --config=ci {tested}"));
    let build = job.position(&format!("bazel/bazel.sh build --config=ci //apps/{app}:{app}"));
    let render = job.position(&format!(".bazel/bin/apps/{app}/{app} {arguments}"));
    let written = job.position(r#"test -s "$png""#);
    let ordered = [prepare, tests, build, render, written];
    assert!(ordered.is_sorted(), "in order: {:?}", job.lines);
    let saves = job.lines.iter().find(|line| line.contains("actions/cache"));
    assert_eq!(saves, None, "only the macOS gate saves the macOS Bazel cache");
    let restore = job.lines.get(prepare + 1..prepare + 3).expect("the action's input");
    assert_eq!(
        restore,
        ["with:", "restore: ${{ github.event.pull_request.head.repo.fork != true }}"],
        "a fork's pull request restores no cache (ADR-20261205-1214, point 3)"
    );
    let output = job.lines.get(render - 2..render).expect("the render's block has a start");
    assert_eq!(
        output,
        ["run: |".to_owned(), format!(r#"png="${{RUNNER_TEMP}}/{png}""#)],
        "the binary writes into the runner's temporary directory, in a step of its own"
    );
}

// Goal: every app that depends on gpui has a macOS job that the test above checks, and a change
// to any package it builds from starts the workflow, on a pull request and on a push to `main`
// (ADR-20261217-0004, Enforcement, point 7). Method: the apps and the packages they build from are
// read from the manifests, so a new gpui app, or a new path dependency of one, fails this test
// until the workflow has it. A gpui app is one whose manifest names gpui outside a comment, in
// whatever form the dependency has. A `!` pattern could take a covered path out again, so none
// is allowed.
#[test]
fn the_macos_jobs_cover_every_gpui_app_and_what_it_builds_from() {
    let on_gpui = |app: &String| {
        let manifest = read(&format!("apps/{app}/Cargo.toml"));
        manifest.lines().any(|line| !line.trim_start().starts_with('#') && line.contains("gpui"))
    };
    let apps: Vec<String> = app_names().into_iter().filter(on_gpui).collect();
    assert_eq!(apps, MACOS_JOBS.map(|job| job.app), "each gpui app has its row in `MACOS_JOBS`");
    let workflow = read(GPUI_APPS);
    let paths = paths_of(&workflow, "pull_request");
    assert_eq!(paths, paths_of(&workflow, "push"), "both events have the same `paths`");
    let push = "\n  push:\n    branches: [main]\n    paths:\n";
    assert!(workflow.contains(push), "a push to `main` runs it, filtered by `paths` alone");
    let pull_request = "\n  pull_request:\n    types: [opened, synchronize, reopened, \
                        ready_for_review]\n    paths:\n";
    assert!(workflow.contains(pull_request), "every push to a pull request runs it");
    assert_no_inherited_path();
    assert!(!paths.iter().any(|path| path.starts_with('!')), "no path is left out: {paths:?}");
    assert!(paths.contains(&GPUI_APPS), "a change to the workflow runs it: {paths:?}");
    for app in &apps {
        let packages = built_from(app);
        assert!(packages.len() > 1, "`{app}` builds from other packages too: {packages:?}");
        for package in &packages {
            assert!(covers(&paths, package), "`{app}` builds from {package}, not in {paths:?}");
        }
    }
}

/// The macOS gate's steps that check, in order and to the letter: the product's tests and the
/// determinism hash in the `dev` profile, clippy on the apps with items that the Linux gate never
/// compiles, and the same tests and hash in the `release` profile (ADR-20261222-1807).
const MACOS_CHECKS: [[&str; 2]; 3] = [
    [
        "- name: The product's tests and the determinism hash, dev profile",
        "run: bazel/bazel.sh test --config=ci //crates/... //apps/... //:determinism",
    ],
    [
        "- name: Clippy on the apps with code that only macOS compiles",
        "run: bazel/bazel.sh build --config=ci --config=clippy //apps/taskui/... //apps/viewer/...",
    ],
    [
        "- name: The product's tests and the determinism hash, release profile",
        "run: bazel/bazel.sh test --config=ci --config=release //crates/... //apps/... \
         //:determinism",
    ],
];

/// The indices of the lines in `job`, the macOS gate, that run [`MACOS_CHECKS`]. Fails unless
/// each is a step whose only keys are its `name:` and its `run:`, in that order.
fn macos_checks(job: &Job) -> [usize; 3] {
    let lines = MACOS_CHECKS.map(|[name, run]| {
        let line = job.position(run);
        assert_eq!(step_at(job, line), [name, run], "only a name and the command");
        line
    });
    assert!(lines.is_sorted(), "`dev`, clippy, then `release`: {:?}", job.lines);
    lines
}

// Goal: the macOS gate runs the product's tests and the determinism hash on `macos-latest`, in the
// `dev` and the `release` profile, and clippy on the two apps with code that only macOS compiles,
// and nothing else of the gate ([`MACOS_CHECKS`]), after its setup. It is the one writer of the
// macOS Bazel cache: one save step, after the gate, only on a push to `main` and only when the
// image's cache was not restored (ADR-20261205-1214, points 5 and 6). Every run whose gate passes
// writes the cache's size after the gate (point 10); only a run that saves checks it against the
// budget of 5 GiB, under the save step's condition, and fails above it (ADR-20261205-1817). No step
// may fail, or be skipped on another condition, while the job passes: the job has no condition of
// its own, and its steps none but the save's, on the budget and save steps alone.
#[test]
fn the_macos_gate_runs_the_product_s_tests_and_only_main_pushes_save_its_cache() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
    assert_unconditional(&job, &["continue-on-error"]);
    assert_eq!(check_conditions(&job, &[SAVE_CONDITION]), Ok(()), "only a save is conditional");
    let prepare = job.position("- uses: ./.github/actions/bazel-macos");
    let [dev, _, release] = macos_checks(&job);
    assert!(prepare < dev, "the setup before the gate: {:?}", job.lines);
    let runs = job.lines.iter().filter(|line| line.contains("bazel/")).count();
    assert_eq!(runs, MACOS_CHECKS.len(), "no other command of Bazel's: {:?}", job.lines);
    let size = job.position("- name: The Bazel disk cache's size");
    assert!(release < size, "the size after the gate: {:?}", job.lines);
    let budget = job.position("- name: The Bazel disk cache to save is within its budget of 5 GiB");
    assert!(size < budget, "the budget after the size: {:?}", job.lines);
    let limit = job.position("budget=$((5 * 1024 * 1024))");
    let step = step_at(&job, budget);
    assert!(step.iter().any(|line| line == "budget=$((5 * 1024 * 1024))"), "its limit: {step:?}");
    let over = step.iter().position(|line| line == "if (( size > budget )); then");
    let fails = step.iter().position(|line| line == "exit 1");
    assert!(over.is_some(), "the step compares the size with the budget: {step:?}");
    assert!(over < fails, "and fails above it: {step:?}");
    assert!(budget < limit, "the budget's step holds its limit: {:?}", job.lines);
    let saves: Vec<usize> = (0..job.lines.len())
        .filter(|&index| job.lines.get(index).is_some_and(|line| line.contains("actions/cache")))
        .collect();
    let save = job.position("uses: actions/cache/save@v6");
    assert_eq!(saves, [save], "one cache step, the save: {:?}", job.lines);
    assert!(budget < save, "the save after the budget: {:?}", job.lines);
    let start = job.position("- name: Save the Bazel disk cache");
    let all = conditions(&job).unwrap_or_else(|error| panic!("{error}"));
    let saving: Vec<usize> = all.iter().map(|(index, _)| *index).collect();
    let only = [budget + 1, start + 1];
    assert_eq!(saving, only, "the budget and the save, and no other step: {:?}", job.lines);
}

// Goal: the check of a job's conditions accepts steps that hold an allowed condition, on the
// key's line, on the lines below it or as a block, and rejects a step's other condition in any of
// those forms, an allowed condition that deeper lines continue, after a `-` with more spaces,
// with a quoted key or a space before its colon, an `if:` without a value, a step written as a
// flow mapping, and any condition of the job's own: each would let a step, or the whole job, be
// skipped while the workflow passes. A step's own check (`condition_at`) reads its condition in
// each spelling that check accepts and fails on the rest, so that no step that must always run
// can hide one.
#[test]
fn a_condition_that_is_not_allowed_is_rejected() {
    const ALLOWED: &str = "github.event_name == 'push'";
    let shape = |head: &str, step: &str| {
        let workflow = format!(
            "on: push\njobs:\n  shape:\n    name: shape\n    runs-on: macos-latest\n{head}    \
             steps:\n{step}"
        );
        let mut all = jobs(&workflow);
        assert_eq!(all.len(), 1, "one job in {workflow}");
        all.remove(0)
    };
    let check = |head: &str, step: &str| check_conditions(&shape(head, step), &[ALLOWED]);
    let run = "        run: echo\n";
    let plain = "      - uses: actions/checkout@v7\n".to_owned();
    let accepted = [
        plain.clone(),
        format!("      - if: {ALLOWED}\n{run}"),
        format!("      - if: >-\n          {ALLOWED}\n{run}"),
        format!("      - name: a\n        if:\n          {ALLOWED}\n{run}"),
        format!("      - name: a\n        if: >-\n          {ALLOWED}\n{run}"),
    ];
    for step in &accepted {
        assert_eq!(check("", step), Ok(()), "accepted: {step:?}");
    }
    let own = [
        format!("    if: {ALLOWED}\n"),
        format!("    if:\n      {ALLOWED}\n"),
        format!("    if: >-\n      {ALLOWED}\n"),
    ];
    for head in &own {
        let rejected = check(head, &plain);
        assert!(rejected.is_err_and(|error| error.contains("of its own")), "rejected: {head:?}");
    }
    let other = [
        format!("      - if: false\n{run}"),
        format!("      -   if: false\n{run}"),
        format!("      - name: a\n        if:\n          false\n{run}"),
        format!("      - name: a\n        if: >-\n          false\n{run}"),
        format!("      - name: a\n        if:\n{run}"),
        format!("      - if: {ALLOWED}\n          && github.event_name == 'push'\n{run}"),
        format!("      - name: a\n        if: {ALLOWED}\n          || true\n{run}"),
        format!("      - name: a\n        if : false\n{run}"),
        format!("      - name: a\n        \"if\": false\n{run}"),
        format!("      - name: a\n        'if': false\n{run}"),
        "      - {if: false, run: echo}\n".to_owned(),
    ];
    for step in &other {
        assert!(check("", step).is_err(), "rejected: {step:?}");
    }
    let spelled = [
        format!("      -   if: {ALLOWED}\n{run}"),
        format!("      - name: a\n        \"if\": {ALLOWED}\n{run}"),
        format!("      - name: a\n        if : {ALLOWED}\n{run}"),
    ];
    for step in &spelled {
        let job = shape("", step);
        let last = job.lines.len() - 1;
        let found = condition_at(&job, last);
        assert_eq!(found.as_deref(), Some(ALLOWED), "a step's condition reads: {step:?}");
    }
}

// Goal: a dispatch of `post-merge` with `only: macos-gate` runs no nightly job, to test a
// branch's macOS gate, while the nightly's jobs, the canonical diffs and the mutants' shards (and
// the shards' matrix, which needs them), run only on the schedule or a dispatch of `all`, never
// on a push; Miri runs on every event (`post_merge_runs_miri_with_several_seeds`), and so does
// the determinism matrix on x86_64 (`determinism_job`). The input is a choice of those two,
// `all` by default (ADR-20261205-1920). The job list is pinned, so that a new job decides
// whether a dispatch of the macOS gate runs it.
#[test]
fn a_macos_gate_dispatch_runs_no_nightly_job() {
    let workflow = read(".github/workflows/post-merge.yml");
    let choice = "only:\n        description: >-";
    assert!(workflow.contains(choice), "the dispatch has the input `only`");
    let options = "type: choice\n        options: [all, macos-gate]\n        default: all\n";
    assert!(workflow.contains(options), "`only` chooses `all` or `macos-gate`, `all` by default");
    let all = jobs(&workflow);
    let keys: Vec<&str> = all.iter().map(|job| job.key.as_str()).collect();
    let pinned = [
        "macos",
        "miri",
        "determinism-x86-64",
        "ratchet-canonical",
        "mutants-full-shards",
        "mutants-full",
    ];
    assert_eq!(keys, pinned, "each job decides whether a dispatch of the macOS gate runs it");
    let wanted = [
        "if: >-",
        "github.event_name == 'schedule' ||",
        "(github.event_name == 'workflow_dispatch' && inputs.only != 'macos-gate')",
    ];
    for key in ["ratchet-canonical", "mutants-full-shards"] {
        let job = all.iter().find(|job| job.key == key).expect("the nightly job");
        let start = job.position("if: >-");
        let condition = job.lines.get(start..start + 3).expect("the job's condition");
        assert_eq!(condition, wanted, "job `{key}` runs only nightly or on a dispatch of `all`");
        assert_eq!(job.indents.get(start), Some(&4), "job `{key}`'s own condition");
    }
    let matrix = all.iter().find(|job| job.key == "mutants-full").expect("the shards' matrix");
    assert_eq!(matrix.value("needs"), Some("mutants-full-shards"), "it needs the shards' job");
    let own = at_job_level(matrix, "if");
    assert!(!own, "the matrix job runs only when the shards' job ran and passed");
}

// Goal: `ci` runs `test integrity` (ADR-0033, point 7) on every pull request and merge group,
// with the base's `xtask` on the pull request's tree. The base is the test merge's first
// parent, as `check-pr` takes it, never the event's possibly stale base commit. The step checks
// the base out in a worktree of its own and runs the command from there, with `--root` at the
// pull request's checkout and `--base` at the base; no step may fail or be skipped while the job
// passes. It never runs the pull request's own `xtask`: a base without the command fails the
// job.
#[test]
fn ci_gate_runs_test_integrity() {
    let job = job_named(&read(".github/workflows/ci.yml"), "test integrity");
    let on_both = "github.event_name == 'pull_request' || github.event_name == 'merge_group'";
    assert_eq!(job.value("if"), Some(on_both), "the job runs on both events");
    let conditions = job.lines.iter().filter(|line| if_key(line).is_some()).count();
    assert_eq!(conditions, 1, "only the job's own `if:`: {:?}", job.lines);
    assert_unconditional(&job, &["continue-on-error"]);
    let first_parent = job.position("base=\"$(git rev-parse HEAD^1)\"");
    let checkout = job.position("git worktree add --detach \"${RUNNER_TEMP}/base\" \"${base}\"");
    let enter = job.position("cd \"${RUNNER_TEMP}/base\"");
    let run = job.position(
        "cargo xtask test-integrity --root \"${GITHUB_WORKSPACE}\" --base \"${base}\" \\",
    );
    assert!(first_parent < checkout, "the base is found first: {:?}", job.lines);
    assert!(checkout < enter, "then checked out and entered: {:?}", job.lines);
    assert!(enter < run, "the command runs in the base's tree: {:?}", job.lines);
    let numbered = job.position("--pr \"${number}\"");
    assert_eq!(numbered, run + 1, "the command names the pull request: {:?}", job.lines);
    let entered = job.lines.iter().filter(|line| line.starts_with("cd ")).count();
    assert_eq!(entered, 1, "the job enters only the base's tree: {:?}", job.lines);
    let stale = job.lines.iter().any(|line| line.contains("pull_request.base.sha"));
    assert!(!stale, "the job names no stale base: {:?}", job.lines);
}

// Goal: `ratchet` leaves reviews pending only on a pull request (ADR-20261222-1448, point 1):
// the one line that names the option to the judge sits in a branch on the event's name, which
// `EVENT` holds, and that branch also asks whether the base knows the option. A merge group takes
// no branch, so the judge enforces the reviews there.
#[test]
fn the_ratchet_leaves_reviews_pending_only_on_a_pull_request() {
    let job = job_named(&read(".github/workflows/guardrails.yml"), "ratchet");
    let events = job.lines.iter().filter(|line| line.starts_with("EVENT")).count();
    assert_eq!(events, 1, "`EVENT` is set once: {:?}", job.lines);
    let event = job.position("EVENT: ${{ github.event_name }}");
    let start = job.position("pending=()");
    assert!(event < start, "the step sets it first: {:?}", job.lines);
    let branch = [
        "pending=()",
        "if [ \"${EVENT}\" = pull_request ] \\",
        "&& grep --quiet '\"--review-pending\"' xtask/src/ratchet/cli.rs; then",
        "pending=(--review-pending)",
        "fi",
    ];
    assert_eq!(job.lines.get(start..start + branch.len()).expect("the branch"), branch);
    let named = job.lines.iter().filter(|line| line.contains("--review-pending")).count();
    assert_eq!(named, 2, "only the branch names the option: {:?}", job.lines);
    let set = job.lines.iter().filter(|line| line.contains("pending=")).count();
    assert_eq!(set, 2, "nothing else sets it: {:?}", job.lines);
    let passed = job
        .position("--reviewer \"${REVIEWER}\" \"${pending[@]}\" --work \"${RUNNER_TEMP}/work\" \\");
    assert!(passed > start, "the judge gets it after the branch: {:?}", job.lines);
}

// Goal: `ci`'s gate runs the determinism hash: the canonical problem set runs twice with the
// same configuration, its seed, and a rerun with other bits, or bits that differ from the
// committed hashes, fails the gate (ADR-0005). It is the test `//:determinism`, which the gate's
// `bazel test //...` takes with it (`ci_gate_runs_check_full`): the root package declares it on
// the committed file, and nothing tags it out of the pattern. The job `results label` labels a
// pull request that changes the committed hashes `changes-results` (ADR-20261203-1937; which
// changes, `the_results_label_follows_the_existing_hash_lines_and_results_version`): its one
// condition is the job's own, every pull request from this repository, and it holds a token
// that may write to pull requests. So it has exactly two steps: `actions/checkout` of the test
// merge, two commits deep and with no `ref:` or `repository:`, and the label step, which has
// no condition in any spelling that `key_of` reads, uses no action, and runs no cargo and no
// Bazel. That step checks that the checkout is the test merge, then labels from a comparison
// with its first parent.
#[test]
fn ci_gate_reruns_the_determinism_hash() {
    assert_bazel_runs_the_determinism_hash();
    let workflow = read(".github/workflows/ci.yml");
    let label = job_named(&workflow, "results label");
    let from_here =
        "github.event_name == 'pull_request' && github.event.pull_request.head.repo.fork != true";
    assert_eq!(label.value("if"), Some(from_here), "every pull request from this repository");
    let keyed = label.lines.iter().zip(&label.indents).filter(|(line, _)| if_key(line).is_some());
    let depths: Vec<usize> = keyed.map(|(_, &depth)| depth).collect();
    let own = "only the job's own `if:`, in any spelling that `key_of` reads";
    assert_eq!(depths, [4], "{own}: {:?}", label.lines);
    assert_unconditional(&label, &["continue-on-error"]);
    let steps = steps_of(&label);
    let [checkout, step] = &steps[..] else { panic!("two steps: {:?}", label.lines) };
    let checkout_lines = label.lines.get(checkout.clone()).expect("the step is in the job");
    let plain = ["- uses: actions/checkout@v7", "with:", "fetch-depth: 2"];
    assert_eq!(checkout_lines, plain, "the checkout of the test merge, two commits deep");
    let step_lines = label.lines.get(step.clone()).expect("the step is in the job");
    let named = "- name: Label a pull request that changes the determinism hashes";
    assert_eq!(step_lines.first().map(String::as_str), Some(named), "the label step");
    let acts = step_lines.iter().any(|line| line.contains("uses:"));
    assert!(!acts, "the label step uses no action: {step_lines:?}");
    let write = label.position("pull-requests: write");
    assert_eq!(label.position("permissions:") + 2, write, "it may label: {:?}", label.lines);
    let merge = label.position(
        "if [[ \"$(git rev-parse --quiet --verify 'HEAD^2')\" != \"${PR_HEAD_SHA}\" ]]; then",
    );
    let _named = label.position(&format!("hashes={HASHES_FILE}"));
    let compared = label.position("if [[ -n \"${lost}\" ]]; then");
    let labelled = label
        .position("gh api --method POST \"repos/${REPOSITORY}/issues/${PR_NUMBER}/labels\" \\");
    assert_eq!(
        label.lines.get(labelled + 1).map(String::as_str),
        Some("-f \"labels[]=changes-results\"")
    );
    assert!(merge < compared, "the checkout is the test merge first: {:?}", label.lines);
    assert!(compared < labelled, "then the diff decides: {:?}", label.lines);
    assert!(step.contains(&merge), "the label step checks the merge");
    assert!(step.contains(&labelled), "the label step labels");
    let builds = label.lines.iter().any(|line| line.contains("cargo") || line.contains("bazel"));
    assert!(!builds, "the job runs no cargo and no Bazel: {:?}", label.lines);
}

/// The call in `bazel/checks.bzl` that makes the test `//:determinism`, to the letter: the program
/// checks, since no `--write` is among its arguments, a release build names its profile to it, and
/// its data holds the committed hashes.
const DETERMINISM_TEST: &str = r#"
    checkout_test(
        name = name,
        args = ["determinism", "--examples", examples_package] + select({
            "//bazel:optimised": ["--profile", "release"],
            "//conditions:default": [],
        }),
        data = ROOT_MARKERS + binaries + ["//{}:{}".format(examples_package, hashes)],
    )
"#;

/// Checks that `//:determinism` is a test of the root package on [`HASHES_FILE`], with no tag
/// that would take it out of `//...`, and that it runs [`DETERMINISM_TEST`], which compares the
/// hashes with that file.
fn assert_bazel_runs_the_determinism_hash() {
    let (package, file) = HASHES_FILE.rsplit_once('/').expect("the hashes lie in a package");
    let root = read("BUILD.bazel");
    let (_, declared) = root.split_once("\ndeterminism_hash(\n").expect("the root declares it");
    let (call, _) = declared.split_once("\n)\n").expect("the call ends");
    let lines: Vec<&str> = call.lines().map(str::trim).collect();
    for line in [
        "name = \"determinism\",".to_owned(),
        format!("examples_package = \"{package}\","),
        format!("hashes = \"{file}\","),
    ] {
        assert!(lines.contains(&line.as_str()), "`{line}` in the call: {call}");
    }
    let checks = read("bazel/checks.bzl");
    let (_, after) = checks.split_once("\ndef determinism_hash(").expect("the macro");
    let (body, _) = after.split_once("\ndef ").expect("a macro after it");
    assert!(body.contains(DETERMINISM_TEST), "the test, to the letter: {body}");
    assert_eq!(body.matches("checkout_test(").count(), 1, "and no other test: {body}");
    assert!(!body.contains("tags"), "no tag leaves it out of `//...`: {body}");
}

/// The step of `ci`'s gate that runs the whole gate, to the letter, comments left out: its name,
/// and a script that runs `bazel/check-full.sh --config=ci` under `env -i` with the cache
/// builder's environment (ADR-20261204-1907, point 6) and does nothing else. So no `exit 0`,
/// `if` wrapper, `if:`, `shell:` or `continue-on-error:` can keep the command from running while
/// the job passes, and the environment that the job passes to Bazel cannot drift.
const GATE_STEP: [&str; 8] = [
    "- name: bazel/check-full.sh --config=ci",
    "run: |",
    "env -i \\",
    "PATH=/home/runner/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \\",
    "HOME=\"${HOME}\" LANG=C.UTF-8 \\",
    "NAMI_BAZEL_CACHE=\"${NAMI_BAZEL_CACHE:-}\" NAMI_BAZEL_JOBS=\"${NAMI_BAZEL_JOBS:-}\" \\",
    "${CARGO_TARGET_DIR:+CARGO_TARGET_DIR=\"${CARGO_TARGET_DIR}\"} \\",
    "bazel/check-full.sh --config=ci",
];

/// `ci`'s gate, the required check: the job `gate`, which runs on every pull request and merge
/// group and on nothing else, whose one conditional step fetches bazelisk on GitHub's runners,
/// and in which no step may fail while the job passes. The workflow sets nothing for all its
/// jobs, such as another shell, but cargo's colour.
fn gate_job() -> Job {
    let workflow = read(".github/workflows/ci.yml");
    let (preamble, _) = workflow.split_once("\njobs:\n").expect("the workflow has `jobs:`");
    let own = |line: &&str| !line.starts_with([' ', '#']) && !line.is_empty();
    let keys: Vec<&str> = preamble.lines().filter(own).collect();
    let known = ["name: ci", "on:", "permissions:", "concurrency:", "env:"];
    assert_eq!(keys, known, "the workflow's own keys: no `defaults:` changes a step's shell");
    assert!(preamble.trim_end().ends_with("\nenv:\n  CARGO_TERM_COLOR: always"), "its one `env:`");
    let gate = job_named(&workflow, "gate");
    let both = "github.event_name == 'pull_request' || github.event_name == 'merge_group'";
    assert_eq!(gate.value("if"), Some(both), "every pull request and every merge group");
    let mut own_keys: Vec<&str> = Vec::new();
    for (line, indent) in gate.lines.iter().zip(&gate.indents) {
        if *indent == 4 {
            own_keys.push(line.split_once(':').map_or(line.as_str(), |(key, _)| key));
        }
    }
    let expected = ["name", "if", "runs-on", "timeout-minutes", "permissions", "steps"];
    assert_eq!(own_keys, expected, "the job's own keys, no `needs:` or `env:`");
    assert_unconditional(&gate, &["continue-on-error", "shell"]);
    let conditional = |line: &&String| if_key(line).is_some();
    let conditions: Vec<&String> = gate.lines.iter().filter(conditional).collect();
    let hosted = "if: runner.environment == 'github-hosted'";
    assert_eq!(conditions.get(1..), Some(&[&hosted.to_owned()][..]), "one conditional step");
    let bazelisk = gate.position(
        "- name: The pinned bazelisk and the runner's cores, on GitHub's \
                                  runners",
    );
    assert_eq!(gate.position(hosted), bazelisk + 1, "it fetches bazelisk: {:?}", gate.lines);
    gate
}

// Goal: `ci`'s required check `gate` runs the whole gate, `bazel/check-full.sh --config=ci`, on
// every pull request and merge group, in one step to the letter ([`GATE_STEP`]), and nothing can
// skip that step or hide its failure (ADR-20261222-2121). The script runs its three parts, each on
// a line to the letter: the check part on `//...`, with the format check, clippy, tidy, cargo
// deny, the determinism hash and every test and doctest; the dylint lints on `crates/` and
// `apps/` (ADR-20261223-0701); and all of the two in the release profile
// (ADR-20261222-1807). A part that fails makes the script fail.
#[test]
fn ci_gate_runs_check_full() {
    let gate = gate_job();
    let run = gate.position(GATE_STEP[0]);
    assert_eq!(step_at(&gate, run), GATE_STEP, "the gate's step, to the letter");
    let script = read("bazel/check-full.sh");
    let parts: Vec<&str> = script.lines().filter(|line| line.starts_with("run ")).collect();
    let expected = [
        "run check \"check and deny\" test //... //bazel:bare_metal --config=check \"$@\"",
        "run dylint \"dylint\" build --config=dylint \"$@\" -- \\",
        "run test-release \"test-release\" test //crates/... //apps/... --config=release \"$@\"",
    ];
    assert_eq!(parts, expected, "bazel/check-full.sh runs its three parts");
    let linted =
        "\n  //crates/... //apps/... -//apps/taskui/... -//apps/viewer/... //lints:clippy\n";
    assert!(
        script.contains(linted),
        "of the product, the dylint part leaves out only the apps with gpui"
    );
    let failing = "\nif [[ ${#failed[@]} -gt 0 ]]; then\n  echo \"check-full: failed: \
                   ${failed[*]}\" >&2\n  exit 1\nfi\n";
    assert!(script.contains(failing), "a failed part fails the script");
}

// Goal: `ci`'s gate checks after `bazel/check-full.sh` that a PR sets only its own task's
// `passes` (ADR-20261129-1827), with the xtask that Bazel built in the gate's configuration, on
// the base that the step `base` takes, for a pull request and for a merge group. The step runs in
// the environment of the gate's own step, and its token beside it, so that the acceptance tests
// that Bazel already ran in the gate count.
#[test]
fn ci_gate_checks_the_passes_with_bazel_s_xtask() {
    let gate = gate_job();
    let build = gate.position("bazel/bazel.sh build --config=check --config=ci //xtask:xtask");
    let copy = gate.position("cp .bazel/bin/xtask/xtask \"${RUNNER_TEMP}/xtask\"");
    let command = "\"${RUNNER_TEMP}/xtask\" task check-pr \"$BASE\" \"${entry[@]}\"";
    let check = gate.position(command);
    let ordered = [gate.position(GATE_STEP[0]), build, copy, check];
    assert!(ordered.is_sorted(), "in order: {:?}", gate.lines);
    let step = step_at(&gate, check);
    let held = |line: &str| step.iter().any(|candidate| candidate == line);
    assert!(held("BASE: ${{ steps.base.outputs.base }}"), "the step's base: {step:?}");
    assert!(
        held(
            "entry=(\"$HEAD_REF\" \"$PR_NUMBER\" --author \"$PR_AUTHOR\" --head-repo \
                  \"$PR_HEAD_REPO\""
        ),
        "a pull request's entry: {step:?}"
    );
    assert!(held("entry=(\"${HEAD_REF#refs/heads/}\" \"\")"), "a merge group's: {step:?}");
    let environment = GATE_STEP.get(2..7).expect("the gate's environment");
    for index in [build, check] {
        let start = index - environment.len();
        let lines = gate.lines.get(start..index).expect("the lines above the command");
        let plain: Vec<String> =
            lines.iter().map(|line| line.replace(" GH_TOKEN=\"${GH_TOKEN}\"", "")).collect();
        assert_eq!(plain, environment, "the gate's environment before line {index}");
    }
    assert_eq!(step.last().map(String::as_str), Some(command), "nothing follows the check");
}

// Goal: `ci`'s gate checks, after its own step, that a pull request or merge group which changes
// an existing hash line increments `RESULTS_VERSION` (ADR-20261217-0324, point 2), against the
// base that check-pr takes too: a pull request's test merge's first parent, once the step `base`
// has checked the merge and exits 1 on any other checkout, or the merge group's base, which it
// fetches. Any other event has no base and fails.
#[test]
fn ci_gate_checks_the_results_version_increment() {
    let gate = gate_job();
    let command =
        gate.position("run: '\"${RUNNER_TEMP}/xtask\" determinism --results-version \"${BASE}\"'");
    let step = step_at(&gate, command);
    let base_line = "BASE: ${{ steps.base.outputs.base }}";
    assert!(step.iter().any(|line| line == base_line), "the step's base: {step:?}");
    let base = gate.position("id: base");
    let ordered = [gate.position(GATE_STEP[0]), base, command];
    assert!(ordered.is_sorted(), "after the gate and the base: {:?}", gate.lines);
    let lines: Vec<&str> = step_at(&gate, base).iter().map(String::as_str).collect();
    let merge = "if [[ \"$(git rev-parse --quiet --verify 'HEAD^2')\" != \"${PR_HEAD_SHA}\" \
                 ]]; then";
    let wanted = [
        merge,
        "exit 1",
        "base=\"$(git rev-parse HEAD^1)\"",
        "base=\"${QUEUE_BASE}\"",
        "git fetch --quiet --no-tags --depth=1 origin \"$base\"",
        "echo \"error: a ${GITHUB_EVENT_NAME} event has no base\" >&2",
        "echo \"base=${base}\" >> \"$GITHUB_OUTPUT\"",
    ];
    let found: Vec<Option<usize>> =
        wanted.iter().map(|line| lines.iter().position(|held| held == line)).collect();
    assert!(found.iter().all(Option::is_some), "the step takes the base: {lines:?}");
    assert!(found.is_sorted(), "the merge is checked first: {lines:?}");
    let refused = found.first().copied().flatten().map(|merged| merged + 2);
    assert_eq!(found.get(1).copied().flatten(), refused, "a wrong merge exits");
}

/// The file that declares `RESULTS_VERSION`, which the `results label` job compares.
const RESULTS_VERSION_FILE: &str = "crates/solver/src/output.rs";

/// The script of the `results label` job's label step: the lines after its `run: |`.
fn label_script() -> String {
    let label = job_named(&read(".github/workflows/ci.yml"), "results label");
    let run = label.position("run: |");
    let step = step_range(&label, run);
    let lines = label.lines.get(run + 1..step.end).expect("the script is in the step");
    assert!(!lines.is_empty(), "the label step runs a script");
    lines.join("\n")
}

/// Runs `git` with `arguments` in `checkout`, as an author that needs no configuration, and
/// returns what it printed.
fn git_in(checkout: &Path, arguments: &[&str]) -> String {
    let mut git = process::Command::new("git");
    let identity = ["-c", "user.name=nami", "-c", "user.email=nami@example.invalid"];
    let _: &mut process::Command =
        git.args(identity).args(["-c", "commit.gpgsign=false"]).args(arguments);
    let _: &mut process::Command = git.current_dir(checkout);
    for variable in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE"] {
        let _: &mut process::Command = git.env_remove(variable);
    }
    let output = git.output().expect("git starts");
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout).expect("git prints UTF-8")
}

/// `main`'s determinism hashes in [`labels`]' checkout.
const MAIN_HASHES: &str = "# The hashes.\nalpha fnv1a64:1\nbeta fnv1a64:2\n";

/// `main`'s file that declares `RESULTS_VERSION` in [`labels`]' checkout.
const MAIN_OUTPUT: &str = "//! Output.\npub const RESULTS_VERSION: u32 = 1;\nfn a() {}\n";

/// Whether the label step, run as GitHub runs it on a test merge of `main` ([`MAIN_HASHES`] and
/// [`MAIN_OUTPUT`]) and a pull request that writes `text` to `file`, or removes `file` when
/// `text` is `None`, labels the pull request. A step that fails fails the test.
fn labels(file: &str, text: Option<&str>) -> bool {
    let (output, called) = run_label_step(file, text, None);
    assert!(output.status.success(), "the label step passes: {output:?}");
    let Some(posts) = called else { return false };
    let posted = "api --method POST repos/owner/nami/issues/7/labels -f labels[]=changes-results";
    assert_eq!(posts.trim(), posted, "the step adds the label, and only it");
    true
}

/// A fresh directory of one run of the label step, removed when the value is dropped.
struct Scratch(PathBuf);

impl Scratch {
    /// Makes the directory, below the platform's temporary directory.
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let number = MADE.fetch_add(1, Ordering::Relaxed);
        let directory = env::temp_dir().join(format!("nami-label-{}-{number}", process::id()));
        fs::create_dir(&directory).expect("a fresh scratch directory");
        Self(directory)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

/// The label step's output, run as [`labels`] runs it, and what it passed to `gh`, if it ran
/// `gh`. With `grep`, a `grep` with that script comes first on the step's `PATH`.
fn run_label_step(
    file: &str,
    text: Option<&str>,
    grep: Option<&str>,
) -> (process::Output, Option<String>) {
    let scratch = Scratch::new();
    let checkout = scratch.0.join("checkout");
    fs::create_dir_all(checkout.join("crates/solver/src")).expect("the checkout is made");
    let _init = git_in(&checkout, &["-c", "init.defaultBranch=main", "init", "-q"]);
    fs::write(checkout.join(HASHES_FILE), MAIN_HASHES).expect("the hashes are written");
    fs::write(checkout.join(RESULTS_VERSION_FILE), MAIN_OUTPUT).expect("the source is written");
    let _staged_main = git_in(&checkout, &["add", "-A"]);
    let _committed_main = git_in(&checkout, &["commit", "-q", "-m", "main"]);
    let _branch = git_in(&checkout, &["checkout", "-q", "-b", "change"]);
    match text {
        Some(changed) => fs::write(checkout.join(file), changed).expect("the change is written"),
        None => fs::remove_file(checkout.join(file)).expect("the file is removed"),
    }
    let _staged_change = git_in(&checkout, &["add", "-A"]);
    let _committed_change = git_in(&checkout, &["commit", "-q", "--allow-empty", "-m", "change"]);
    let head = git_in(&checkout, &["rev-parse", "HEAD"]);
    let _back_on_main = git_in(&checkout, &["checkout", "-q", "main"]);
    let _merge = git_in(&checkout, &["merge", "-q", "--no-ff", "-m", "merge", "change"]);
    let bin = scratch.0.join("bin");
    fs::create_dir_all(&bin).expect("the fake gh's directory is made");
    let marker = scratch.0.join("labelled");
    let fake = format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n", marker.display());
    fs::write(bin.join("gh"), fake).expect("the fake gh is written");
    if let Some(script) = grep {
        fs::write(bin.join("grep"), script).expect("the fake grep is written");
    }
    let chmod = process::Command::new("chmod")
        .arg("755")
        .args(
            fs::read_dir(&bin)
                .expect("the fakes' directory is read")
                .map(|entry| entry.expect("an entry of the fakes' directory").path()),
        )
        .status();
    assert!(chmod.expect("chmod starts").success(), "the fakes are made executable");
    let caller = env::var_os("PATH").expect("the test runs with a PATH");
    let path = env::join_paths([bin].into_iter().chain(env::split_paths(&caller)));
    // A step without `shell:`, as this one, runs as `bash -e {0}` on GitHub's Linux runners.
    let mut bash = process::Command::new("bash");
    let _: &mut process::Command = bash
        .args(["-e", "-c", &label_script()])
        .current_dir(&checkout)
        .env("PATH", path.expect("the PATH can be joined"))
        .env("PR_HEAD_SHA", head.trim())
        .env("PR_NUMBER", "7")
        .env("REPOSITORY", "owner/nami");
    let output = bash.output().expect("bash starts");
    (output, fs::read_to_string(&marker).ok())
}

// Goal: a grep in the label step that fails with an error (status 2), not only "no line
// matched" (status 1), fails the step, and nothing is labelled: an error never reads as
// unchanged hashes or as a changed `RESULTS_VERSION`. Each of its four greps is made to fail in
// turn: the one that keeps `main`'s hash lines, the one that finds the lost ones, and the two
// that read `RESULTS_VERSION`, `main`'s first and the merge's second (ADR-20261217-1026).
#[test]
fn a_grep_error_fails_the_results_label_step() {
    let caller = env::var_os("PATH").expect("the test runs with a PATH");
    let found = env::split_paths(&caller)
        .map(|directory| directory.join("grep"))
        .find(|path| path.is_file());
    let real = found.expect("grep is on the PATH");
    let version = "*'-F const RESULTS_VERSION'*)";
    // The shell code that fails each grep: the second reading of `RESULTS_VERSION` fails only
    // after the first, which leaves a mark beside the fake.
    let failing = [
        ("main's hash lines", "*'-v -e'*) exit 2;;".to_owned()),
        ("the lost lines", "*'-vxF'*) exit 2;;".to_owned()),
        ("main's RESULTS_VERSION", format!("{version} exit 2;;")),
        (
            "the merge's RESULTS_VERSION",
            format!("{version} [ -e \"$0.seen\" ] && exit 2; : > \"$0.seen\";;"),
        ),
    ];
    for (name, case) in failing {
        let script =
            format!("#!/bin/sh\ncase \"$*\" in {case} esac\nexec '{}' \"$@\"\n", real.display());
        let (output, called) = run_label_step(HASHES_FILE, Some(MAIN_HASHES), Some(&script));
        assert!(!output.status.success(), "a failing grep of {name} fails the step: {output:?}");
        assert_eq!(called, None, "nothing is labelled after the grep of {name} fails");
        // The grep's own error fails it, not the later check that `main` declares the version.
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("declares no RESULTS_VERSION"), "{name}: {stderr}");
    }
    let (output, called) = run_label_step(HASHES_FILE, Some(MAIN_HASHES), None);
    assert!(output.status.success(), "the real grep passes: {output:?}");
    assert_eq!(called, None, "and labels nothing for unchanged hashes");
}

// Goal: the label step of `results label`, run on a test merge as GitHub runs it, labels a pull
// request `changes-results` when it changes, removes or renames a hash line that `main`'s
// `crates/solver/determinism.txt` has, removes that file, or changes or removes the line that
// declares `RESULTS_VERSION`, or adds one; it does not label one that only adds a hash line,
// edits a comment, moves a line, or changes another line of `RESULTS_VERSION`'s file
// (ADR-20261217-1026).
#[test]
fn the_results_label_follows_the_existing_hash_lines_and_results_version() {
    let other = MAIN_OUTPUT.replace("fn a", "fn b");
    let bumped = MAIN_OUTPUT.replace("= 1;", "= 2;");
    let added = format!("{MAIN_OUTPUT}pub(crate) const RESULTS_VERSION_NEXT: u32 = 2;\n");
    let free = [
        ("nothing", HASHES_FILE, Some(MAIN_HASHES)),
        ("a new line", HASHES_FILE, Some("# The hashes.\nalpha fnv1a64:1\nbeta fnv1a64:2\nc x\n")),
        ("a comment", HASHES_FILE, Some("# Others.\nalpha fnv1a64:1\nbeta fnv1a64:2\n")),
        ("a moved line", HASHES_FILE, Some("# The hashes.\nbeta fnv1a64:2\nalpha fnv1a64:1\n")),
        ("another line", RESULTS_VERSION_FILE, Some(other.as_str())),
    ];
    for (name, file, text) in free {
        assert!(!labels(file, text), "{name} is not labelled");
    }
    let held = [
        ("a changed hash", HASHES_FILE, Some("# The hashes.\nalpha fnv1a64:9\nbeta fnv1a64:2\n")),
        ("a removed line", HASHES_FILE, Some("# The hashes.\nbeta fnv1a64:2\n")),
        (
            "a renamed problem",
            HASHES_FILE,
            Some("# The hashes.\nomega fnv1a64:1\nbeta fnv1a64:2\n"),
        ),
        ("a removed file", HASHES_FILE, None),
        ("a bumped version", RESULTS_VERSION_FILE, Some(bumped.as_str())),
        ("a removed version", RESULTS_VERSION_FILE, Some("fn a() {}\n")),
        ("an added version", RESULTS_VERSION_FILE, Some(added.as_str())),
        ("a removed source", RESULTS_VERSION_FILE, None),
    ];
    for (name, file, text) in held {
        assert!(labels(file, text), "{name} is labelled");
    }
}

// Goal: the macOS gate runs the determinism hash on `aarch64` with the product's tests, and
// compares the output bits with the hashes that the gate on Linux (`x86_64`) checked, so a
// difference between the platforms fails the job (ADR-0005).
#[test]
fn post_merge_compares_the_macos_hash() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
    let [dev, _, _] = macos_checks(&job);
    assert_eq!(condition_at(&job, dev), None, "the step has no condition");
    assert_bazel_runs_the_determinism_hash();
}

/// Fails unless the macOS gate runs the determinism hash with the `release` profile through
/// Bazel, in a step that nothing can skip.
fn assert_macos_runs_the_release_hash() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    let [_, _, release] = macos_checks(&job);
    assert_eq!(condition_at(&job, release), None, "the step has no condition");
}

/// The post-merge job `determinism (x86-64)`, the determinism matrix on `x86_64` (ADR-0005),
/// which has no condition of its own or on a step and no step that may fail while it passes,
/// and checks the commit out and installs the toolchain of rust-toolchain.toml before its
/// first hash.
fn determinism_job() -> Job {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "determinism (x86-64)");
    assert_unconditional(&job, &["continue-on-error", "if", "shell"]);
    let checkout = job.position("- uses: actions/checkout@v7");
    let install = job.position("run: rustup toolchain install");
    let hashes = job.lines.iter().position(|line| line.starts_with("run: cargo xtask determinism"));
    assert!(checkout < install, "the job checks out first: {:?}", job.lines);
    assert!(hashes.is_some_and(|first| install < first), "then the toolchain: {:?}", job.lines);
    job
}

/// Fails unless `job` runs `cargo xtask determinism` with `options` once, in a step of its own
/// whose only keys are its `name:`, the command, and `run:`, and returns the index of its
/// `run:` line.
fn assert_runs_the_hash_with(job: &Job, options: &str) -> usize {
    assert!(!options.is_empty(), "Bazel runs the plain hash (`//:determinism`)");
    let command = format!("cargo xtask determinism {options}");
    let run = format!("run: {command}");
    let found: Vec<usize> =
        (0..job.lines.len()).filter(|&index| job.lines.get(index) == Some(&run)).collect();
    let [line] = found[..] else { panic!("job `{}` runs `{command}` once: {found:?}", job.key) };
    let step = step_at(job, line);
    let named = format!("- name: {command}");
    assert_eq!(step, [named, run], "job `{}`: only a name and the command", job.key);
    line
}

// Goal: on x86_64 the matrix compares the gate's target CPU, `x86-64-v3`, which
// `.cargo/config.toml` sets for x86_64 Linux, with `x86-64`, which has no FMA, so that a
// multiply and an add fused into one fail the job (ADR-0005): `determinism (x86-64)` runs on
// GitHub's x86_64 Linux runner the hash with `--target-cpu x86-64`, in a step that nothing can
// skip.
#[test]
fn post_merge_compares_target_cpus() {
    let job = determinism_job();
    assert_eq!(job.value("runs-on"), Some("ubuntu-latest"), "the job runs on x86_64 Linux");
    let baseline = assert_runs_the_hash_with(&job, "--target-cpu x86-64");
    assert_eq!(condition_at(&job, baseline), None, "the step has no condition");
}

// Goal: the matrix compares the `release` profile with the gate's `dev` profile on both
// architectures (ADR-0005): `determinism (x86-64)` runs the hash with `--profile release`, and
// the macOS gate, on `aarch64`, Bazel's test of the hash with the same profile, each in a step
// that nothing can skip.
#[test]
fn post_merge_compares_profiles() {
    let job = determinism_job();
    let x86_64 = assert_runs_the_hash_with(&job, "--profile release");
    assert_eq!(condition_at(&job, x86_64), None, "the x86_64 step has no condition");
    assert_macos_runs_the_release_hash();
}

// Goal: the matrix compares aarch64 with the gate's x86_64, in both profiles (ADR-0005): the
// macOS gate runs on GitHub's arm64 runner, `macos-latest`, the hash with the `dev` profile, as
// the gate on Linux, and then with the `release` profile, in steps that nothing can skip, so that a
// difference between the two architectures fails the job. A Linux arm64 runner is not among the
// runners that `workflow_runners.rs` allows.
#[test]
fn post_merge_compares_aarch64() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "GitHub's arm64 macOS runner");
    let [dev, _, _] = macos_checks(&job);
    assert_eq!(condition_at(&job, dev), None, "the step with `dev` has no condition");
    assert_bazel_runs_the_determinism_hash();
    assert_macos_runs_the_release_hash();
}

// Goal: the matrix runs the smallest canonical problem under Miri, whose seed randomises the
// rounding of the float operations that have no guaranteed precision (ADR-0005): after the
// x86_64 job installs the dylint library's pinned nightly with Miri and the standard library's
// source, as the `miri` job does, it runs the hash with `--miri`, in a step that nothing can
// skip.
#[test]
fn post_merge_runs_the_smallest_problem_under_miri() {
    let job = determinism_job();
    let pinned =
        "nightly=\"$(sed -n 's/^channel = \"\\(.*\\)\"$/\\1/p' lints/rust-toolchain.toml)\"";
    let read_pin = job.position(pinned);
    let install = job.position(
        "rustup toolchain install \"${nightly}\" --profile minimal --component miri,rust-src",
    );
    let interpreted = assert_runs_the_hash_with(&job, "--miri");
    assert!(read_pin < install, "the pinned nightly is installed: {:?}", job.lines);
    assert!(install < interpreted, "before the run under Miri: {:?}", job.lines);
}

// Goal: the post-merge workflow runs Miri on the whole test suites of `base`, `kernels` and
// `alloc-guard`, on the dylint library's pinned nightly, once under each of several seeds,
// with no test filter and no `--skip` (ADR-20261202-1021, point 1). No step may fail or be
// skipped while the job passes.
#[test]
fn post_merge_runs_miri_with_several_seeds() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "miri");
    assert_unconditional(&job, &["continue-on-error", "if", "shell"]);
    let pinned =
        "nightly=\"$(sed -n 's/^channel = \"\\(.*\\)\"$/\\1/p' lints/rust-toolchain.toml)\"";
    let read_pin = job.position(pinned);
    let install =
        "rustup toolchain install \"${nightly}\" --profile minimal --component miri,rust-src";
    let installed = job.position(install);
    let seeds = job.position("for seed in 1 2 3 4; do");
    let command = job
        .position("MIRIFLAGS=\"-Zmiri-seed=${seed}\" cargo \"+${nightly}\" miri test --locked \\");
    assert!(read_pin < installed, "the pinned nightly is installed: {:?}", job.lines);
    assert!(installed < seeds, "before the seeds: {:?}", job.lines);
    assert_eq!(seeds + 1, command, "the command runs once under each seed: {:?}", job.lines);
    let rest = job.lines.get(command + 1..command + 3).expect("the command's last line, `done`");
    let crates = "-p base -p kernels -p alloc-guard --features libm/force-soft-floats";
    assert_eq!(rest, [crates, "done"], "the three crates' whole suites: {:?}", job.lines);
    let filtered = job.lines.iter().any(|line| line.contains("--skip") || line.contains(" -- "));
    assert!(!filtered, "no test filter and no `--skip`: {:?}", job.lines);
}

/// Checks the bare-metal build: `bazel/check-full.sh`'s `check` part names
/// `//bazel:bare_metal`, which builds `base` and `kernels` through a transition to the
/// platform `//bazel:x86_64-unknown-none`, whose operating system is none.
fn assert_bazel_builds_bare_metal() {
    let script = read("bazel/check-full.sh");
    let part = "run check \"check and deny\" test //... //bazel:bare_metal --config=check \"$@\"";
    assert!(script.lines().any(|line| line == part), "the gate builds //bazel:bare_metal");
    let package = read("bazel/BUILD.bazel");
    let libraries = "    libraries = [\"//crates/base\", \"//crates/kernels\"],";
    let declared =
        package.split_once("\nbare_metal(\n    name = \"bare_metal\",\n").map(|(_, rest)| rest);
    let first = declared.and_then(|rest| rest.lines().next());
    assert_eq!(first, Some(libraries), "//bazel:bare_metal builds `base` and `kernels`");
    let platform = "platform(\n    name = \"x86_64-unknown-none\",\n    constraint_values = \
                    [\"@platforms//cpu:x86_64\", \"@platforms//os:none\"],\n)";
    assert!(package.contains(platform), "the platform is x86_64 with no operating system");
    let rule = read("bazel/bare_metal.bzl");
    let transition =
        "\"//command_line_option:platforms\": [Label(\"//bazel:x86_64-unknown-none\")],";
    let lines = rule.lines().filter(|line| line.trim() == transition).count();
    assert_eq!(lines, 1, "bare_metal's transition sets that platform: {transition}");
    assert!(rule.contains("cfg = _bare_metal_transition,"), "`libraries` take the transition");
}

// Goal: `ci` builds `base` and `kernels` for `x86_64-unknown-none`, a target with no `std`
// (ADR-0003): `bazel/check-full.sh`, which the gate runs (`ci_gate_runs_check_full`), names
// //bazel:bare_metal, which builds the two crates for the target, in its `check` part
// ([`assert_bazel_builds_bare_metal`]; ADR-20261217-0827). rust-toolchain.toml does not list the
// target, so that no checkout's rustup downloads it.
#[test]
fn ci_gate_builds_the_no_std_crates_for_bare_metal() {
    assert_bazel_builds_bare_metal();
    let toolchain = read("rust-toolchain.toml");
    let listed = toolchain.lines().any(|line| line.trim_start().starts_with("targets"));
    assert!(!listed, "rust-toolchain.toml lists no target");
}

// Goal: every job of every workflow that tests mutants with cargo-gamma first installs
// Mesa's software Vulkan driver (lavapipe) and the loader when the runner lacks them: GitHub's
// runners have no GPU, and a shard whose mutants include taskui's runs its renders, in the
// baseline and for each mutant, which fail without a driver. The jobs are found by their command,
// in any shape (`mutation_jobs_are_found_in_every_shape`), and none of them may skip the install or
// the mutants (`a_skipped_mutation_step_is_rejected`), and none may fail while it passes, through
// a job-level `continue-on-error:`. Each job's own
// conditions are read, not those of the jobs it `needs:`: `mutants (full) shards` runs only on
// the schedule and by hand, and skips `mutants-full` with it, as it should.
#[test]
fn mutation_jobs_install_software_vulkan() {
    let directory = xtask::workspace_root().join(".github/workflows");
    let entries =
        fs::read_dir(&directory).unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    let mut files: Vec<String> = Vec::new();
    for entry in entries {
        let path = entry.expect("a directory entry").path();
        let extension = path.extension().and_then(|extension| extension.to_str());
        if matches!(extension, Some("yml" | "yaml")) {
            let name = path.file_name().expect("an entry has a name").to_string_lossy();
            files.push(name.into_owned());
        }
    }
    files.sort();
    assert!(files.contains(&"post-merge.yml".to_owned()), "the workflows: {files:?}");
    let mut found: Vec<String> = Vec::new();
    for file in &files {
        for job in mutation_jobs(&read(&format!(".github/workflows/{file}"))) {
            assert_eq!(mutant_check(&job), Ok(()), "{file}: job `{}`", job.key);
            let failing = at_job_level(&job, "continue-on-error");
            assert!(!failing, "{file}: job `{}` fails when it fails", job.key);
            found.push(format!("{file}: {}", job.key));
        }
    }
    assert_eq!(found, ["post-merge.yml: mutants-full"], "the jobs that test mutants");
}

// Goal: the key of the cache that holds Mesa's packages ends in the names of the packages the
// step may install, in the step's order, so that a package added to the step misses every
// cache saved without it, instead of restoring a cache that lacks it. The job passes the names
// to the action `mesa-cache`, which ends its key with them. The jobs with the step are those that
// test mutants.
#[test]
fn mesa_cache_key_names_every_package() {
    let installing = mutation_jobs(&read(".github/workflows/post-merge.yml"));
    let names: Vec<&str> = installing.iter().map(|job| job.key.as_str()).collect();
    assert_eq!(names, ["mutants-full"], "the jobs that install Mesa's driver");
    for job in &installing {
        assert_eq!(mesa_cache_key(job), Ok(()), "job `{}`", job.key);
    }
    let action = read(".github/actions/mesa-cache/action.yml");
    let key = "key: ${{ steps.image.outputs.key }}-${{ inputs.packages }}";
    let keys = action.lines().filter(|line| line.trim() == key).count();
    assert_eq!(keys, 1, "the action's cache key ends in the names it is given: `{key}`");
    let job = |packages: &str| {
        let workflow = format!(
            "name: x\njobs:\n  tests:\n    steps:\n      - uses: {MESA_CACHE}\n\
             \x20       with:\n          packages: {packages}\n      - run: |\n{MESA}\
             \x20     - run: cargo gamma run\n"
        );
        mesa_cache_key(&mutation_jobs(&workflow).remove(0))
    };
    assert_eq!(job("mesa-vulkan-drivers-libvulkan1"), Ok(()), "both names, in order");
    let late = format!(
        "name: x\njobs:\n  tests:\n    steps:\n      - run: |\n{MESA}      - uses: {MESA_CACHE}\n\
         \x20       with:\n          packages: mesa-vulkan-drivers-libvulkan1\n      \
         - run: cargo gamma run\n"
    );
    let after = mesa_cache_key(&mutation_jobs(&late).remove(0));
    assert!(after.is_err(), "a restore after the install is rejected: {after:?}");
    for packages in ["mesa-vulkan-drivers", "libvulkan1", "libvulkan1-mesa-vulkan-drivers"] {
        assert!(job(packages).is_err(), "both names, in the step's order: {packages}");
    }
}

/// The step that restores the cache of Mesa's packages uses this action.
const MESA_CACHE: &str = "./.github/actions/mesa-cache";

/// Whether `job` uses [`MESA_CACHE`] once, before the step's first check for a missing
/// package, so that the install finds what the cache restored, and its one `packages:` line
/// names the packages that its lines add to `missing`, in their order, joined by `-`.
fn mesa_cache_key(job: &Job) -> Result<(), String> {
    let names: Vec<&str> = job
        .lines
        .iter()
        .filter_map(|line| line.split_once("missing+=(").and_then(|(_, rest)| rest.split_once(')')))
        .map(|(name, _)| name)
        .collect();
    assert!(!names.is_empty(), "job `{}` adds packages to `missing`", job.key);
    let uses = format!("uses: {MESA_CACHE}");
    let restores = |line: &String| line.trim_start_matches("- ") == uses;
    let actions = job.lines.iter().filter(|line| restores(line)).count();
    let restore = job.lines.iter().position(restores);
    let check = job.lines.iter().position(|line| line.contains("missing+=("));
    let before = matches!((restore, check), (Some(restored), Some(first)) if restored < first);
    let given: Vec<&str> =
        job.lines.iter().filter_map(|line| line.strip_prefix("packages: ")).collect();
    let expected = names.join("-");
    if actions != 1 || !before || given != [expected.as_str()] {
        return Err(format!(
            "job `{}`: one step `{uses}` with `packages: {expected}`, before the checks: \
             {given:?}",
            job.key
        ));
    }
    Ok(())
}

// Goal: a job that tests mutants is found in the shapes `runs_mutants` matches: a `run:` line,
// a `- run:` line that opens the step, a line of a `run: |` block, `cargo +<toolchain> gamma
// run`, `cargo-gamma gamma run`, a run after a listing on the same line, a job whose key has a
// comment after it, a run (by `cargo` or by `cargo-gamma`) in a subshell, a substitution, a quoted
// `bash -c` or against a redirection, a cargo option with or without a value (`-q`, `-C xtask`,
// `--manifest-path`), `cargo` after an `@` or a path, cargo-gamma by its path, and a
// run after quoted text with a ` #` in it. A listing of the mutants (`cargo gamma list`, also in a
// `run: >-` block and in a substitution), the install of cargo-gamma, prose that names it, a step's
// name and a job that runs only the tests are not counted.
#[test]
fn mutation_jobs_are_found_in_every_shape() {
    let workflow = concat!(
        "name: x\njobs:\n",
        "  plain:\n    steps:\n      - name: m\n        run: cargo gamma run --in-diff pr.diff\n",
        "  dash:\n    steps:\n      - run: cargo gamma run --shard-count 2\n",
        "  block:\n    steps:\n      - name: m\n        run: |\n",
        "          cargo gamma run --shard-index \"$INDEX\" \\\n            --no-config\n",
        "  toolchain:\n    steps:\n      - run: cargo +nightly gamma run --shard-count 2\n",
        "  binary:\n    steps:\n      - run: timeout 600 cargo-gamma gamma run\n",
        "  both:\n    steps:\n      - run: cargo gamma list mutants > all && cargo gamma run\n",
        "  commented:  # a comment\n    steps:\n      - run: cargo gamma run\n",
        "  subshell:\n    steps:\n      - run: (cd xtask && cargo gamma run)\n",
        "  substituted:\n    steps:\n      - run: out=$(cargo gamma run --shard-count 2)\n",
        "  quoted:\n    steps:\n      - run: bash -c \"cargo gamma run --shard-count 2\"\n",
        "  redirected:\n    steps:\n      - run: cargo gamma run>log\n",
        "  option:\n    steps:\n      - run: cargo -q gamma run\n",
        "  directory:\n    steps:\n      - run: cargo -C xtask gamma run\n",
        "  manifest:\n    steps:\n      - run: cargo --manifest-path x/Cargo.toml gamma run\n",
        "  binaryquoted:\n    steps:\n      - run: bash -c \"cargo-gamma gamma run\"\n",
        "  binarysubshell:\n    steps:\n      - run: (cd xtask && cargo-gamma gamma run)\n",
        "  binarysubstituted:\n    steps:\n      - run: out=$(cargo-gamma gamma run)\n",
        "  binaryredirected:\n    steps:\n      - run: cargo-gamma gamma run>log\n",
        "  recipe:\n    steps:\n      - run: \"@cargo gamma run --shard-count 2\"\n",
        "  cargopath:\n    steps:\n      - run: ~/.cargo/bin/cargo gamma run --shard-count 2\n",
        "  binarypath:\n    steps:\n      - run: ~/.cargo/bin/cargo-gamma gamma run\n",
        "  hash:\n    steps:\n      - run: echo \"Shard # $INDEX\" && cargo gamma run\n",
        "  prose:\n    steps:\n      - run: echo \"cargo-gamma exited with 2\"\n",
        "  list:\n    steps:\n      - run: cargo gamma list mutants --json\n",
        "  quotedlist:\n    steps:\n      - run: out=$(cargo gamma list mutants)\n",
        "  folded:\n    steps:\n      - name: l\n        run: >-\n",
        "          cargo gamma list mutants --shard-count \"$SHARDS\"\n          > shard.list\n",
        "  install:\n    steps:\n      - run: cargo install --locked cargo-gamma@0.8.0\n",
        "  named:\n    steps:\n      - name: cargo gamma run\n        run: echo\n",
        "  tests:\n    steps:\n      - run: cargo test --locked\n",
    );
    let keys: Vec<String> = mutation_jobs(workflow).into_iter().map(|job| job.key).collect();
    let expected = [
        "plain",
        "dash",
        "block",
        "toolchain",
        "binary",
        "both",
        "commented",
        "subshell",
        "substituted",
        "quoted",
        "redirected",
        "option",
        "directory",
        "manifest",
        "binaryquoted",
        "binarysubshell",
        "binarysubstituted",
        "binaryredirected",
        "recipe",
        "cargopath",
        "binarypath",
        "hash",
    ];
    assert_eq!(keys, expected, "every shape, and nothing else");
}

// Goal: a run with no subcommand is found, since gamma runs mutants when it is given none
// (cargo-gamma 0.8.0, `docs/CMDLINE.md`, "Invoking the tool"), by `cargo` or by `cargo-gamma`,
// and a listing is not.
#[test]
fn a_run_without_a_subcommand_is_found() {
    let workflow = concat!(
        "name: x\njobs:\n",
        "  implied:\n    steps:\n      - run: cargo gamma --workspace --shard-count 2\n",
        "  list:\n    steps:\n      - run: cargo gamma list --workspace\n",
    );
    let keys: Vec<String> = mutation_jobs(workflow).into_iter().map(|job| job.key).collect();
    assert_eq!(keys, ["implied"], "the run, and not the listing");
    let binary =
        "name: x\njobs:\n  binary:\n    steps:\n      - run: cargo-gamma gamma --workspace\n";
    let binary_keys: Vec<String> = mutation_jobs(binary).into_iter().map(|job| job.key).collect();
    assert_eq!(binary_keys, ["binary"], "the run by `cargo-gamma`");
}

// Goal: a line at a job key's indentation that is no key fails the reading, rather than
// joining the job above it, where the checks would not see it as a job of its own.
#[test]
#[should_panic(expected = "a job's key under `jobs:`")]
fn a_line_at_a_jobs_indentation_that_is_no_key_fails() {
    let workflow = "name: x\njobs:\n  tests:\n    steps:\n      - run: echo\n  stray\n";
    assert!(jobs(workflow).is_empty(), "the reading fails before it returns");
}

// Goal: no composite action's manifest at any depth under `.github/actions/` runs cargo-gamma
// on a line of its own, so that such a run in CI is a line of a workflow's job, where
// `mutation_jobs_install_software_vulkan` finds it. A job that ran mutants through `uses:` of
// such an action would not be found: when one is added, this fails, and the check must learn to
// follow it. Known limits, in
// `runs_mutants`: a script that a line calls, and a program that runs a mutation tool itself,
// which no CI job runs.
#[test]
fn mutants_run_only_from_workflow_jobs() {
    let root = xtask::workspace_root();
    let mut files: Vec<String> = Vec::new();
    let mut pending = vec![root.join(".github/actions")];
    for _ in 0..1000 {
        let Some(directory) = pending.pop() else { break };
        let entries = fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        for entry in entries {
            let path = entry.expect("a directory entry").path();
            let name = path.file_name().expect("an entry has a name");
            let manifest = name == "action.yml" || name == "action.yaml";
            if path.is_dir() {
                pending.push(path);
            } else if manifest {
                let relative = path.strip_prefix(&root).expect("under the repository root");
                files.push(relative.to_string_lossy().into_owned());
            } else {
                // Any other file of an action, such as a script that a step calls, is not read:
                // a known limit, in `runs_mutants`.
            }
        }
    }
    assert!(pending.is_empty(), "the walk ends within 1000 directories: {pending:?}");
    assert!(!files.is_empty(), "the setup action is read: {files:?}");
    for file in &files {
        let text = read(file);
        let lines = text.lines().map(str::trim).filter(|line| !line.starts_with('#'));
        for line in lines {
            assert!(!runs_mutants(line), "{file} runs no mutants: {line}");
        }
    }
}

// Goal: the check accepts a job that installs the driver before it tests mutants, and rejects the
// same job with an `if:` at the job's level, on the install step or on the mutants step after its
// `run:`, or with `continue-on-error:` on any step: each would let the run be skipped or fail
// while the job passes. Both keys are rejected also after `-` and more than one space, quoted
// with either quote, and with a space before the colon. A step written as a flow mapping, whose
// keys the check does not read, is rejected too, but a matrix's `include:` entry written so is
// not.
#[test]
fn a_skipped_or_failing_step_is_rejected_in_every_spelling() {
    let job = |head: &str, install: &str, test: &str| {
        let workflow = one_job(head, install, "cargo gamma run", test);
        let mut found = mutation_jobs(&workflow);
        assert_eq!(found.len(), 1, "one mutation job in {workflow}");
        mutant_check(&found.remove(0))
    };
    assert_eq!(job("", "", ""), Ok(()), "a job that installs first and skips nothing passes");
    let matrix = "    strategy:\n      matrix:\n        include:\n          - {os: a}\n";
    assert_eq!(job(matrix, "", ""), Ok(()), "a job with a flow-mapping matrix entry passes");
    let skipped = [
        ("    if: false\n", "", "", "skips nothing"),
        ("", "        if: false\n", "", "skips nothing"),
        ("", "", "        if: false\n", "skips nothing"),
        ("", "", "        continue-on-error: true\n", "continue-on-error"),
        ("", "        continue-on-error: true\n", "", "continue-on-error"),
        ("    \"if\": false\n", "", "", "skips nothing"),
        ("    if : false\n", "", "", "skips nothing"),
        ("", "        'if': false\n", "", "skips nothing"),
        ("", "", "        \"if\": false\n", "skips nothing"),
        ("", "", "        'if': false\n", "skips nothing"),
        ("", "", "        if : false\n", "skips nothing"),
        ("", "", "      -   if: false\n          run: cargo gamma run\n", "skips nothing"),
        ("", "", "      - {if: false, run: cargo gamma run}\n", "flow mapping"),
        ("", "", "        \"continue-on-error\": true\n", "continue-on-error"),
        (
            "",
            "",
            "      -   continue-on-error: true\n          run: cargo gamma run\n",
            "continue-on-error",
        ),
    ];
    for (head, install, test, reason) in skipped {
        let Err(error) = job(head, install, test) else {
            panic!("rejected: job {head:?}, install step {install:?}, run {test:?}");
        };
        assert!(error.contains(reason), "rejected for {reason:?}: {error}");
    }
}

// Goal: the check rejects a mutation job that checks for the driver after dpkg's finish, checks for
// the loader after it, finishes dpkg after the download, downloads after the install, or runs
// its mutants before the install step, each with the error that names the order. Each case breaks
// one ordering and keeps the others.
#[test]
fn an_install_out_of_order_is_rejected() {
    let job = |steps: &[&str]| {
        let workflow = format!(
            "name: x\njobs:\n  tests:\n    runs-on: ubuntu-latest\n    steps:\n{}",
            steps.concat()
        );
        let mut found = mutation_jobs(&workflow);
        assert_eq!(found.len(), 1, "one mutation job in {workflow}");
        mutant_check(&found.remove(0))
    };
    let lines: Vec<&str> = MESA.split_inclusive('\n').collect();
    let [driver_check, driver_install, loader, configure, download, install] = lines.as_slice()
    else {
        panic!("`MESA` has six lines: {lines:?}");
    };
    let driver = format!("{driver_check}{driver_install}");
    let mesa = |parts: &[&str]| format!("      - name: m\n        run: |\n{}", parts.concat());
    let test = "      - name: t\n        run: cargo gamma run\n";
    let in_order = mesa(&[&driver, loader, configure, download, install]);
    assert_eq!(job(&[&in_order, test]), Ok(()), "a job that installs first passes");
    let late = [
        ("the driver's check", mesa(&[loader, configure, download, install, &driver])),
        ("the loader's check", mesa(&[&driver, configure, download, install, loader])),
        ("dpkg's finish", mesa(&[&driver, loader, download, configure, install])),
        ("the download", mesa(&[&driver, loader, configure, install, download])),
    ];
    let mut cases: Vec<(&str, [&str; 2])> =
        late.iter().map(|(name, step)| (*name, [step.as_str(), test])).collect();
    cases.push(("the tests", [test, in_order.as_str()]));
    for (name, steps) in cases {
        let Err(error) = job(&steps) else {
            panic!("rejected with {name} out of order: {}", steps.concat());
        };
        let order =
            "checks for the driver and the loader, finishes dpkg, downloads, installs, runs";
        assert!(error.contains(order), "rejected for {name} out of order: {error}");
    }
}
// Goal: the check accepts a job that installs the driver before it tests mutants, also with
// `continue-on-error:` at the job's level, which the caller judges ([`check_vulkan`]). It
// rejects the same job with an `if:` at the job's level, on the install step or on the mutants
// step, with `continue-on-error:` on a step, or with the install after the mutants step: each
// would let the mutants run without the driver, be skipped, or fail while the job passes.
#[test]
fn a_skipped_mutation_step_is_rejected() {
    let command = "cargo gamma run --shard-count \"$SHARDS\" --shard-index \"$INDEX\"";
    let check = |workflow: &str| {
        let mut found = mutation_jobs(workflow);
        assert_eq!(found.len(), 1, "one mutation job in {workflow}");
        mutant_check(&found.remove(0))
    };
    let job = |head: &str, install: &str, run: &str| check(&one_job(head, install, command, run));
    assert_eq!(job("", "", ""), Ok(()), "a job that installs first and skips nothing passes");
    let advisory = job("    continue-on-error: true\n", "", "");
    assert_eq!(advisory, Ok(()), "an advisory job passes");
    let skipped = [
        ("    if: false\n", "", "", "skips nothing"),
        ("", "        if: false\n", "", "skips nothing"),
        ("", "", "        if: false\n", "skips nothing"),
        ("", "        continue-on-error: true\n", "", "continue-on-error"),
        ("", "", "        continue-on-error: true\n", "continue-on-error"),
    ];
    for (head, install, run, reason) in skipped {
        let error = job(head, install, run).expect_err("rejected");
        assert!(error.contains(reason), "rejected for {reason:?}: {error}");
    }
    let late = format!(
        "name: x\njobs:\n  mutants:\n    steps:\n      - run: {command}\n      - name: m\n\
         \x20       run: |\n{MESA}"
    );
    let error = check(&late).expect_err("an install after the mutants is rejected");
    assert!(error.contains("installs, runs"), "rejected for its order: {error}");
    let again = "      - name: again\n        if: github.event_name == 'push'\n\
                 \x20       run: cargo gamma run --shard-count 2 --shard-index 1\n";
    let second = format!("{}{again}", one_job("", "", command, ""));
    let later = check(&second).expect_err("a later mutants step that may be skipped");
    assert!(later.contains("skips nothing"), "rejected for its `if:`: {later}");
}

// Goal: a step's `continue-on-error:` is rejected also where the steps are written at the
// indentation of `steps:`, so that `- continue-on-error: true` opens a step at the job's own
// indentation: a step there is not mistaken for a key of the job.
#[test]
fn a_failing_step_at_the_jobs_indentation_is_rejected() {
    let workflow = |command: &str| {
        format!(
            "name: x\njobs:\n  tests:\n    steps:\n    - continue-on-error: true\n      \
             name: m\n      run: |\n{MESA}    - name: t\n      run: {command}\n"
        )
    };
    let mutants = mutation_jobs(&workflow("cargo gamma run --shard-count 2"));
    let [job] = mutants.as_slice() else { panic!("one mutation job") };
    let error = mutant_check(job).expect_err("a failing step is rejected");
    assert!(error.contains("step `continue-on-error:`"), "rejected for its step: {error}");
}

/// A workflow with one job, `tests`, whose first step installs Mesa's driver and whose second
/// runs `command`. `head` goes at the job's level, `install` on the first step and `run` on
/// the second after its `run:`; a later step follows.
fn one_job(head: &str, install: &str, command: &str, run: &str) -> String {
    for lines in [head, install, run] {
        assert!(lines.is_empty() || lines.ends_with('\n'), "whole lines: {lines:?}");
    }
    let workflow = format!(
        "name: x\njobs:\n  tests:\n{head}    runs-on: ubuntu-latest\n    steps:\n\
         \x20     - name: m\n{install}        run: |\n{MESA}      - name: t\n\
         \x20       run: {command}\n{run}{LATER}"
    );
    workflow
}

/// Six lines of the step that installs Mesa's driver, the loader and a font, as every workflow
/// with the step writes its `run: |` block: the driver's check, its install, the loader's check,
/// the finishing of an install from the cache that dpkg left interrupted, the download of what
/// is missing and the install of what was downloaded. The font's check is not among them, nor
/// are the step's `missing=()`, `if` and `echo` lines, or the install from the cache, which ends
/// in `; }; then`.
const MESA: &str = concat!(
    "          compgen -G '/usr/share/vulkan/icd.d/lvp_icd*.json' > /dev/null \\\n",
    "            || missing+=(mesa-vulkan-drivers)\n",
    "          /sbin/ldconfig -p | grep 'libvulkan\\.so\\.1 ' > /dev/null",
    " || missing+=(libvulkan1)\n",
    "              sudo dpkg --configure -a\n",
    "              sudo apt-get install -y -q --no-install-recommends --download-only",
    " \"${missing[@]}\"\n",
    "                sudo apt-get install -y -q --no-install-recommends \"${debs}\"/*.deb\n",
);

/// The line that installs the downloaded packages from the cache's directory, after the
/// download. The install of what the cache restored is a different line, inside the condition
/// that falls back to the download, and is not pinned.
const INSTALL: &str = r#"sudo apt-get install -y -q --no-install-recommends "${debs}"/*.deb"#;

/// A later step that may be skipped: it comes after the tests.
const LATER: &str = "      - name: later\n        if: always()\n        run: echo\n";

/// The jobs of `workflow` that test mutants with cargo-gamma.
fn mutation_jobs(workflow: &str) -> Vec<Job> {
    jobs(workflow).into_iter().filter(|job| running(job, runs_mutants).contains(&true)).collect()
}

/// For each line of `job`, whether `runs` matches it.
fn running(job: &Job, runs: fn(&str) -> bool) -> Vec<bool> {
    job.lines.iter().map(|line| runs(line)).collect()
}

/// Whether `job`, a mutation job, passes [`check_vulkan`] for its lines that test mutants.
fn mutant_check(job: &Job) -> Result<(), String> {
    check_vulkan(job, &running(job, runs_mutants))
}

/// The steps of `job`, each as the range of its line indices. The steps are the items of the
/// job's `steps:` list: a step starts at a `- ` or bare `-` line indented as the first item, and
/// its lines run to the next line indented no deeper than that. The list ends at the first such
/// line that opens no item: a key of the job's, indented less or, for a list at the indentation
/// of `steps:`, as much. A job whose `steps` key is written in another form, such as `steps :`,
/// a quoted key or a flow list `steps: [..]`, fails, since its steps would go unread.
fn steps_of(job: &Job) -> Vec<Range<usize>> {
    let exact = |line: &str| uncommented(line).trim_end() == "steps:";
    let job_keys = job.lines.iter().zip(&job.indents).filter(|(line, indent)| {
        **indent == 4 && !line.starts_with('-') && key_of(line, "steps").is_some()
    });
    for (line, _) in job_keys {
        assert!(
            exact(line),
            "job `{}` writes its `steps` key as `{line}`, which the reader does not read: write \
             `steps:` on a line of its own, with the steps below it",
            job.key
        );
    }
    let Some(list) = job.lines.iter().position(|line| exact(line)) else {
        return Vec::new();
    };
    let lines = job.lines.iter().zip(&job.indents).enumerate().skip(list + 1);
    let mut steps: Vec<Range<usize>> = Vec::new();
    let mut item = None;
    for (index, (line, &indent)) in lines {
        let dash = *item.get_or_insert(indent);
        if indent > dash {
            let step = steps.last_mut().expect("a step's first line comes before its others");
            step.end = index + 1;
            continue;
        }
        if !line.starts_with("- ") && line != "-" {
            break;
        }
        steps.push(index..index + 1);
    }
    assert!(item.is_none() || !steps.is_empty(), "job `{}`: `steps:` lists a step", job.key);
    steps
}

/// `text` up to its comment: none if it starts with `#`, else the part before a ` #`.
fn uncommented(text: &str) -> &str {
    if text.trim_start().starts_with('#') {
        return "";
    }
    text.split_once(" #").map_or(text, |(before, _)| before)
}

/// Whether a line of `job` is one of the job's own keys and is the key `name`, such as `if`, in
/// any spelling [`key_of`] reads: it is indented by four spaces and does not open a step (`-`),
/// which a step written at the indentation of `steps:` does.
fn at_job_level(job: &Job, name: &str) -> bool {
    assert!(!name.ends_with(':'), "a key's name, without its colon: {name}");
    let own = |line: &str, indent: usize| indent == 4 && !line.starts_with('-');
    job.lines
        .iter()
        .zip(&job.indents)
        .any(|(line, &indent)| own(line, indent) && key_of(line, name).is_some())
}

/// Whether `job` finishes an interrupted dpkg, downloads Mesa's driver and the loader when they
/// are missing, and installs the downloaded packages ([`INSTALL`]) before its first line that
/// runs, as `running` marks each line, and has no `continue-on-error:` on any step and no `if:` at
/// the job's level, on a step before that line, on that line's step, or on any later step with a
/// line that runs, each key in any spelling [`key_of`] reads, and has no step written as a flow
/// mapping, whose keys are not read. The error says what is wrong.
///
/// A `continue-on-error:` at the job's level is left to the caller: no job that tests mutants
/// may have one (`mutation_jobs_install_software_vulkan`).
fn check_vulkan(job: &Job, running: &[bool]) -> Result<(), String> {
    let key = &job.key;
    assert_eq!(running.len(), job.lines.len(), "job `{key}`: one mark for each line");
    let steps = steps_of(job);
    let mut openings = steps.iter().map(|step| job.lines.get(step.start).expect("a step's line"));
    if let Some(line) = openings.find(|line| flow_item(line)) {
        return Err(format!("job `{key}` writes no step as a flow mapping: `{line}`"));
    }
    let line_of = |line: &str| job.lines.iter().position(|candidate| candidate == line);
    let check = line_of("compgen -G '/usr/share/vulkan/icd.d/lvp_icd*.json' > /dev/null \\");
    let driver = check.ok_or(format!("job `{key}` checks for Mesa's driver"))?;
    let installs = job.lines.get(driver + 1).map(String::as_str);
    if installs != Some("|| missing+=(mesa-vulkan-drivers)") {
        return Err(format!("job `{key}` installs Mesa's driver when it is missing"));
    }
    let found = (
        line_of(
            "/sbin/ldconfig -p | grep 'libvulkan\\.so\\.1 ' > /dev/null || missing+=(libvulkan1)",
        ),
        line_of("sudo dpkg --configure -a"),
        line_of(
            r#"sudo apt-get install -y -q --no-install-recommends --download-only "${missing[@]}""#,
        ),
        // The install from the cache ends in `; }; then`, so a job's one line that is exactly
        // `INSTALL` is the install after the download.
        line_of(INSTALL),
        running.iter().position(|&runs| runs),
    );
    let (Some(loader), Some(configure), Some(download), Some(install), Some(tests)) = found else {
        return Err(format!("job `{key}` finishes dpkg, downloads the packages, installs, runs"));
    };
    let ordered = driver < configure && loader < configure && configure < download;
    if !(ordered && download < install && install < tests) {
        return Err(format!(
            "job `{key}` checks for the driver and the loader, finishes dpkg, downloads, installs, \
             runs"
        ));
    }
    // A running line outside the steps, which no step holds, is checked up to the job's end.
    let holding = steps.iter().find(|step| step.contains(&tests));
    let through = holding.map_or(job.lines.len(), |step| step.end);
    assert!(tests < through, "the first running step ends after its running line");
    if let Some(line) = skipping_line(job, running, &steps, through) {
        return Err(format!("job `{key}` skips nothing up to its tests or that runs: `{line}`"));
    }
    let job_level = at_job_level(job, "if");
    let failing = job.lines.iter().zip(&job.indents).any(|(line, &indent)| {
        let step = indent != 4 || line.starts_with('-');
        step && key_of(line, "continue-on-error").is_some()
    });
    if job_level || failing {
        return Err(format!("job `{key}` has no job-level `if:` and no step `continue-on-error:`"));
    }
    Ok(())
}

/// The first `if:` line of `job`, in any spelling [`if_key`] reads, that could skip a run: one
/// before `through`, the end of the step with the first line that runs (as `running` marks each
/// line), or one in any later step with such a line. The steps are `steps`, as [`steps_of`]
/// reads them, so that a step is the same for every check.
fn skipping_line<'job>(
    job: &'job Job,
    running: &[bool],
    steps: &[Range<usize>],
    through: usize,
) -> Option<&'job str> {
    let total = job.lines.len();
    assert!(through <= total, "`through` is within the job's {total} lines");
    assert!(steps.iter().all(|step| step.end <= total), "the steps are the job's lines");
    let mut in_steps = vec![false; total];
    for step in steps {
        let marks = running.get(step.clone()).expect("a step's marks are the job's");
        let runs_here = marks.contains(&true);
        in_steps.get_mut(step.clone()).expect("the same lines").fill(runs_here);
    }
    job.lines.iter().zip(in_steps).enumerate().find_map(|(index, (line, in_running))| {
        let conditional = if_key(line).is_some();
        (conditional && (index < through || in_running)).then_some(line.as_str())
    })
}

/// True if `line`, a job's trimmed line, tests mutants with cargo-gamma: one of the commands
/// on its command ([`command`]), split at `&&`, `||`, `;` and `|`, runs cargo-gamma
/// ([`runs_mutants_once`]).
///
/// Known limits:
/// - A command split over lines by a trailing `\` is read line by line, so `cargo` and `gamma` on
///   lines of their own are not matched, and a `list` on a later line is not seen, so that command
///   counts as a run (its job must then install the driver although it needs none, which errs on
///   the strict side). A shell comment is read as part of the command.
/// - Only lines of a workflow's job are read, and of composite actions' manifests, which
///   `mutants_run_only_from_workflow_jobs` shows run no mutants. A script that a run line calls (in
///   a workflow or an action's directory) is not read, nor is a program that runs a mutation tool
///   itself, which no CI job runs: a check of the text can always be routed around through another
///   file (ADR-20261202-1638 makes such a route a note, not a gap).
fn runs_mutants(line: &str) -> bool {
    let Some(command) = command(line) else {
        return false;
    };
    command.split(['&', '|', ';']).any(runs_mutants_once)
}

/// True if `command`, one command, runs cargo-gamma on mutants. Its words are split at
/// whitespace and at quotes, brackets, `$` and redirections, so that a word in a subshell, a
/// substitution, a quoted `bash -c` or against a redirection is a word of its own. It runs
/// cargo-gamma when a word `cargo`, or `cargo-gamma` (which, called directly, takes the
/// subcommand `gamma` too, as cargo passes it), also after a path or an `@`, comes
/// before a word `gamma`, whatever options and values lie between, such as `+<toolchain>` or
/// `-C <dir>`, and the word after that `gamma` is not `list`: gamma runs mutants when it is
/// given no subcommand (cargo-gamma 0.8.0, `docs/CMDLINE.md`, "Invoking the tool"), and
/// `cargo gamma list` only lists them. Another subcommand, such as `merge`, counts as a run,
/// which errs on the strict side.
fn runs_mutants_once(command: &str) -> bool {
    let separators: &[char] = &['(', ')', '"', '\'', '`', '$', '<', '>', '{', '}'];
    let words: Vec<&str> = command
        .split(|letter: char| letter.is_whitespace() || separators.contains(&letter))
        .filter(|word| !word.is_empty())
        .collect();
    let program = words.iter().position(|word| {
        let file = word.rsplit('/').next().unwrap_or(word);
        let name = file.trim_start_matches(|letter: char| !letter.is_alphanumeric());
        name == "cargo" || name == "cargo-gamma"
    });
    let rest = program.and_then(|start| words.get(start + 1..)).unwrap_or_default();
    let gamma = rest.iter().position(|word| *word == "gamma");
    gamma.is_some_and(|index| rest.get(index + 1) != Some(&"list"))
}

/// What `line`, a job's trimmed line, is read as a command: the text after `run:` on a `run:`
/// or `- run:` line, and any other line as it is (the lines of a `run: |` or `run: >-` block,
/// but also keys such as `env:` or `uses:`, which errs on the strict side), or `None` for a
/// step's `name:`, which runs nothing.
fn command(line: &str) -> Option<&str> {
    let step = line.strip_prefix("- ").unwrap_or(line);
    if step.starts_with("name:") {
        return None;
    }
    Some(step.strip_prefix("run:").map_or(step, str::trim_start))
}

/// The package names of the apps, sorted: the `[package]` table's `name` of each
/// `apps/<dir>/Cargo.toml`. They are read by the function that tidy's `runtime-dependency`
/// reads them with, so `deny.toml` excludes the apps that tidy knows. An app in a hidden
/// directory fails it.
fn app_names() -> Vec<String> {
    let root = xtask::workspace_root();
    let names = app_crates(&root).unwrap_or_else(|error| panic!("the apps: {error}"));
    assert!(names.is_sorted(), "the apps are sorted: {names:?}");
    names
}

// Goal: the root `deny.toml` leaves out of its graph exactly the apps, by package name, and
// Bazel checks each of them with `apps/deny.toml`, on the graph of its own manifest: the test
// `deny_<app>`, which `//...` takes with it. So an app is never checked by neither: a new app
// either fails the root check, or is excluded there and fails this test until it has its own
// check (ADR-20261201-2115, point 3).
#[test]
fn deny_excludes_exactly_the_apps() {
    let deny = read("deny.toml");
    let (_, graph) = deny.split_once("\n[graph]\n").expect("deny.toml has a [graph] table");
    let table = graph.split("\n[").next().expect("the [graph] table's lines");
    let line = table.lines().find_map(|line| line.strip_prefix("exclude = ["));
    let list = line.and_then(|rest| rest.strip_suffix(']')).expect("one line `exclude = [..]`");
    let mut excluded: Vec<String> =
        list.split(',').map(|name| name.trim().trim_matches('"').to_owned()).collect();
    excluded.sort();
    let apps = app_names();
    assert!(apps.contains(&"taskui".to_owned()), "taskui is an app: {apps:?}");
    assert_eq!(excluded, apps, "deny.toml excludes exactly the apps");
    let root = read("BUILD.bazel");
    let modules = read("MODULE.bazel");
    for app in &apps {
        let target = format!(
            "\ndeny_test(\n    name = \"deny_{}\",\n    config = \"apps/deny.toml\",\n    \
             manifest = \"apps/{app}/Cargo.toml\",\n    \
             metadata = \"@crate_sources//:{app}.json\",\n)\n",
            app.replace('-', "_")
        );
        assert!(root.contains(&target), "BUILD.bazel checks `{app}` with apps/deny.toml: {target}");
        let entry = format!("\n        \"{app}\": [\"apps/{app}/Cargo.toml\"],\n");
        assert!(modules.contains(&entry), "MODULE.bazel computes the entry of `{app}`: {entry}");
    }
}

/// One step of a workflow or a composite action: its lines, trimmed, comments left out, with
/// the indentation each line had.
struct Step {
    lines: Vec<String>,
    indents: Vec<usize>,
}

impl Step {
    /// The value of the step's own `key:`, not one under `with:` or `env:`, with every line it
    /// continues on (each line deeper than the step's keys, up to the next that is not) joined
    /// by spaces, whether the value is plain or a block that opens with `>` or `|`.
    fn value(&self, key: &str) -> Option<String> {
        let prefix = format!("{key}:");
        let level = self.indents.first().expect("a step has a line") + 2;
        let rows = || self.lines.iter().zip(&self.indents).enumerate();
        let mut own = rows().filter(|(row, (_, indent))| *row == 0 || **indent == level);
        let (start, (line, _)) = own.find(|(_, (line, _))| {
            line.strip_prefix("- ").unwrap_or(line).starts_with(prefix.as_str())
        })?;
        let first = line.strip_prefix("- ").unwrap_or(line).strip_prefix(prefix.as_str())?.trim();
        let block = first.starts_with(['>', '|']);
        let continued = rows().skip(start + 1).take_while(|(_, (_, indent))| **indent > level);
        let mut joined: Vec<&str> = if block { Vec::new() } else { vec![first] };
        joined.extend(continued.map(|(_, (text, _))| text.as_str()));
        assert!(!joined.is_empty(), "the `{key}:` of a step has a value: {:?}", self.lines);
        Some(joined.join(" "))
    }

    /// The lines of the block `key: |` under the step's `with:`: the lines after it up to the
    /// next line no deeper than it.
    fn block(&self, key: &str) -> Vec<&str> {
        let opener = format!("{key}: |");
        let found = self.lines.iter().position(|line| *line == opener);
        let start = found.unwrap_or_else(|| panic!("the step has `{opener}`: {:?}", self.lines));
        let depth = self.indents.get(start).expect("the opener's indentation");
        let rows = self.lines.iter().zip(&self.indents).skip(start + 1);
        let block: Vec<&str> =
            rows.take_while(|(_, indent)| *indent > depth).map(|(line, _)| line.as_str()).collect();
        assert!(!block.is_empty(), "the block `{opener}` has lines");
        block
    }
}

/// The steps of `text`, a workflow or a composite action, in order. A `steps:` line opens a
/// list whose items, `- ` lines two spaces deeper, each start a step; a step runs to the next
/// item, and the list to the next line no deeper than `steps:`.
fn steps(text: &str) -> Vec<Step> {
    let mut found: Vec<Step> = Vec::new();
    let mut list: Option<usize> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if list.is_some_and(|open| indent <= open) {
            list = None;
        }
        if trimmed == "steps:" {
            list = Some(indent);
            continue;
        }
        let Some(open) = list else { continue };
        if indent == open + 2 && trimmed.starts_with("- ") {
            found.push(Step { lines: Vec::new(), indents: Vec::new() });
        }
        let step = found.last_mut().unwrap_or_else(|| panic!("a `- ` item opens a step: {line}"));
        step.lines.push(trimmed.to_owned());
        step.indents.push(indent);
    }
    found
}

/// The condition under which a step that saves a cache may run: on `main` only.
const ON_MAIN: &str = "github.ref == 'refs/heads/main'";

/// Checks that every step of `text` that saves a cache, `actions/cache` (which saves in its post
/// step) or `actions/cache/save`, runs only on `main`: its `if:` is a conjunction of terms,
/// without `||` or a negation, one of which is [`ON_MAIN`]. Returns how many steps save a
/// cache, or what is wrong with the first that is not checked so.
///
/// Known limits, none of them taken by a workflow today:
/// - only GitHub's own cache action is recognised, in any case; a step that saves a cache through
///   another action, a local action outside `.github/actions/<name>/`, or the cache service from a
///   script is not counted;
/// - the text is read line by line, not as YAML, so a `uses:` value spelled with an escape, such as
///   `"actions\/cache@v6"`, is not recognised;
/// - GitHub compares strings case-insensitively, so [`ON_MAIN`] also holds on a branch named
///   `Main`, and it holds in a job started by `workflow_run`, `pull_request_target` or
///   `issue_comment`, whose ref is the default branch.
fn check_cache_saves(text: &str) -> Result<usize, String> {
    let mut saves = 0;
    for step in steps(text) {
        let Some(uses) = step.value("uses").map(|value| value.to_lowercase()) else { continue };
        if !(uses.starts_with("actions/cache@") || uses.starts_with("actions/cache/save@")) {
            continue;
        }
        saves += 1;
        let condition = step.value("if").ok_or(format!("`{uses}` saves only on main: no `if:`"))?;
        let negated = condition.replace("!=", "").contains('!');
        let on_main = condition.split("&&").any(|term| term.trim() == ON_MAIN);
        if condition.contains("||") || negated || !on_main {
            return Err(format!("`{uses}` saves only on main: `if: {condition}`"));
        }
    }
    Ok(saves)
}

/// The manifests of the composite actions at any depth under `.github/actions/`, relative to
/// the repository root, sorted. Any other file of an action, such as a script that a step calls,
/// is not listed.
fn action_manifests() -> Vec<String> {
    let root = xtask::workspace_root();
    let mut manifests = Vec::new();
    let mut pending = vec![root.join(".github/actions")];
    for _ in 0..1000 {
        let Some(directory) = pending.pop() else { break };
        let entries = fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        for entry in entries {
            let path = entry.expect("a directory entry").path();
            let name = path.file_name().expect("an entry has a name");
            if path.is_dir() {
                pending.push(path);
            } else if name == "action.yml" || name == "action.yaml" {
                let relative = path.strip_prefix(&root).expect("under the repository root");
                manifests.push(relative.to_string_lossy().into_owned());
            } else {
                // Not a manifest: a script or another file of the action.
            }
        }
    }
    assert!(pending.is_empty(), "the walk ends within 1000 directories: {pending:?}");
    manifests.sort();
    manifests
}

/// The workflows and composite actions, relative to the repository root, sorted.
fn workflows_and_actions() -> Vec<String> {
    let root = xtask::workspace_root();
    let listed = |relative: &str| {
        let directory = root.join(relative);
        let entries = fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        let names = entries.map(|entry| entry.expect("a directory entry").file_name());
        names.map(|name| name.to_string_lossy().into_owned()).collect::<Vec<String>>()
    };
    let mut files: Vec<String> = Vec::new();
    for name in listed(".github/workflows") {
        let extension = Path::new(&name).extension();
        if extension.is_some_and(|found| found == "yml" || found == "yaml") {
            files.push(format!(".github/workflows/{name}"));
        }
    }
    files.extend(action_manifests());
    files.sort();
    assert!(files.contains(&".github/workflows/ci.yml".to_owned()), "found ci.yml: {files:?}");
    files
}

// Goal: only runs on `main` save caches; pull requests and the merge queue restore `main`'s and
// save none. A cache saved in a pull request's scope serves only that pull request; one per job
// and pull request would fill the repository's 10 GB. Over the limit, GitHub evicts the entries
// whose last use is oldest, and among many fresh pull request entries those are `main`'s, the
// only ones every run can restore. Every step of a workflow or a
// composite action that saves a cache is checked, and the setup action has two: its tools and its
// build output.
#[test]
fn only_main_saves_caches() {
    let mut saves = 0;
    for file in workflows_and_actions() {
        let text = read(&file);
        let found = check_cache_saves(&text).unwrap_or_else(|error| panic!("{file}: {error}"));
        // Whatever the shape: a step the reader of steps missed, in a list it cannot read or
        // behind a quoted `uses:`, still names the action on a line of its own.
        let named = text.lines().filter(|line| {
            let code = line.trim_start().to_lowercase();
            !code.starts_with('#')
                && (code.contains("actions/cache@") || code.contains("actions/cache/save@"))
        });
        assert_eq!(named.count(), found, "{file}: every step that saves a cache is read");
        if file == ".github/actions/setup/action.yml" {
            assert_eq!(found, 2, "the setup action saves the tools and the build output");
        }
        saves += found;
    }
    assert!(saves >= 2, "the steps that save caches are found: {saves}");
}

// Goal: `check_cache_saves` counts both actions that save, in a step's first line or a later
// one and in any case, reads an `if:` folded with `>-` or continued on deeper lines, and rejects
// a save with no `if:`, with `||` (on its first line or a later one), with a negation, or
// without the exact term on `main`. A step that only restores needs no `if:`.
#[test]
fn a_cache_saved_off_main_is_rejected() {
    let action = |head: &str, uses: &str| {
        check_cache_saves(&format!(
            "runs:\n  steps:\n    - name: s\n{head}      uses: {uses}\n      with:\n        \
             key: k\n    - uses: actions/cache/restore@v6\n"
        ))
    };
    let main = format!("      if: runner.environment == 'github-hosted' && {ON_MAIN}\n");
    assert_eq!(action(&main, "actions/cache/save@v6"), Ok(1), "a save on main passes");
    assert_eq!(action(&main, "actions/cache@v6"), Ok(1), "a cache on main passes");
    assert_eq!(
        action("", "Actions/Cache@v6"),
        Err("`actions/cache@v6` saves only on main: no `if:`".into()),
        "in any case"
    );
    let folded = format!("      if: >-\n        a == 'b' &&\n        {ON_MAIN}\n");
    assert_eq!(action(&folded, "actions/cache/save@v6"), Ok(1), "a folded `if:` passes");
    let first = check_cache_saves("jobs:\n  a:\n    steps:\n      - uses: actions/cache@v6\n");
    assert!(first.is_err_and(|error| error.contains("no `if:`")), "a first-line `- uses:`");
    let rejected = [
        String::new(),
        format!("      if: {ON_MAIN} || always()\n"),
        format!("      if: {ON_MAIN}\n        || always()\n"),
        format!("      if: {ON_MAIN} && !cancelled()\n"),
        "      if: github.ref != 'refs/heads/main'\n".to_owned(),
        "      if: github.ref == 'refs/heads/mainline'\n".to_owned(),
        format!("      if: ${{{{ {ON_MAIN} }}}}\n"),
    ];
    for head in &rejected {
        for uses in ["actions/cache@v6", "actions/cache/save@v6"] {
            let outcome = action(head, uses);
            assert!(outcome.is_err(), "rejected: `{uses}` with `{head}`: {outcome:?}");
        }
    }
}

// Goal: the setup action restores the tool binaries with `actions/cache/restore`, which saves
// nothing at the job's end, and saves them in the step straight after their install, under the
// key it restored and with the same paths. So a job that fails or runs out of time after the
// install still keeps the tools, which take 6 to 18 minutes to build on macOS.
#[test]
fn the_tools_are_saved_straight_after_their_install() {
    let action = steps(&read(".github/actions/setup/action.yml"));
    let named =
        |name: &str| action.iter().position(|step| step.value("name").as_deref() == Some(name));
    let install = named("Install pinned tools").expect("a step installs the tools");
    let restoring = action.iter().find(|step| step.value("id").as_deref() == Some("tools-cache"));
    let restore = restoring.expect("a step `tools-cache` restores the tools");
    assert_eq!(restore.value("uses").as_deref(), Some("actions/cache/restore@v6"), "restores");
    let install_step = action.get(install).expect("the install step");
    assert_eq!(
        install_step.value("if").as_deref(),
        Some("steps.tools-cache.outputs.cache-hit != 'true'"),
        "the tools are installed when the cache missed"
    );
    let save = action.get(install + 1).expect("a step after the install");
    let saving = save.value("uses");
    assert!(saving.is_some_and(|uses| uses.starts_with("actions/cache/save@")), "saves next");
    let key = "key: ${{ steps.tools-cache.outputs.cache-primary-key }}";
    assert!(save.lines.iter().any(|line| line == key), "saves under the key it restored");
    assert_eq!(save.block("path"), restore.block("path"), "saves the paths it restores");
}

// Goal: the setup action's two build-cache steps, the one that saves on `main` and the one that
// only restores elsewhere, read the same cache: the same paths, key and restore keys. A cache's
// version is a hash of its paths, so a path in one list and not the other would make every
// pull request miss `main`'s build cache.
#[test]
fn both_build_cache_steps_read_the_same_cache() {
    let action = steps(&read(".github/actions/setup/action.yml"));
    let uses = |prefix: &str| {
        let mut found = action
            .iter()
            .filter(|step| step.value("uses").is_some_and(|used| used.starts_with(prefix)));
        let step = found.next().unwrap_or_else(|| panic!("a step uses `{prefix}`"));
        assert!(found.next().is_none(), "one step uses `{prefix}`");
        step
    };
    let saving = uses("actions/cache@");
    let mut others =
        action.iter().filter(|step| step.value("id").as_deref() != Some("tools-cache"));
    let restore = others
        .rfind(|step| {
            step.value("uses").is_some_and(|used| used.starts_with("actions/cache/restore@"))
        })
        .expect("a step restores the build output");
    assert_eq!(saving.block("path"), restore.block("path"), "the same paths");
    assert_eq!(
        saving.block("restore-keys"),
        restore.block("restore-keys"),
        "the same restore keys"
    );
    let key = |step: &Step| step.lines.iter().find(|line| line.starts_with("key: ")).cloned();
    assert_eq!(key(saving), key(restore), "the same key");
    assert!(key(saving).is_some(), "the build cache has a key");
}

// Goal: CI's required gate runs rustdoc on every workspace package, private items included, with
// warnings denied (the strict-rust plan, task `rustdoc-gate`). Method: follow the gate from the
// job to the flags. The job `gate` runs `bazel/check-full.sh`, whose `check` part builds `//...`
// and which adds no tag filter of its own; `cargo_package`, which makes the targets of every
// package, documents each library and each binary through `_rustdoc`, whose target denies
// warnings; `.bazelrc` leaves the tag `rustdoc` out only of the nightly and release builds; and
// Cargo.toml turns the three rustdoc lints on.
#[test]
fn ci_gate_runs_rustdoc_with_warnings_denied() {
    let job = gate_job();
    let gate = "bazel/check-full.sh --config=ci";
    assert!(job.lines.iter().any(|line| line == gate), "the job runs {gate}: {:?}", job.lines);
    let script = read("bazel/check-full.sh");
    let part = "run check \"check and deny\" test //... //bazel:bare_metal --config=check \"$@\"";
    assert!(script.lines().any(|line| line == part), "the `check` part builds `//...`");
    let packages = read("bazel/cargo_package.bzl");
    let count = |line: &str| packages.lines().filter(|found| *found == line).count();
    let library = "        _rustdoc(name + \"_rustdoc\", \":\" + lib)";
    let binary = "        _rustdoc(name + \"_bin_rustdoc\", \":\" + name)";
    assert_eq!(count(library), 1, "each library is documented, directly under `if has_lib:`");
    assert_eq!(count(binary), 1, "each binary is documented, directly under `if has_bin:`");
    let rule = "    rust_doc(\n        name = name,\n        crate = crate,\n        \
                rustdoc_flags = [\"--document-private-items\", \"-Dwarnings\"],\n        \
                tags = [RUSTDOC],\n    )\n";
    assert!(packages.contains(rule), "private items included, warnings denied: {rule}");
    assert_eq!(count("RUSTDOC = \"rustdoc\""), 1, "the tag is no tag that Bazel skips");
    let settings = read(".bazelrc");
    let filters: Vec<&str> =
        settings.lines().filter(|line| line.contains("build_tag_filters")).collect();
    let expected =
        ["dylint", "release"].map(|config| format!("build:{config} --build_tag_filters=-rustdoc"));
    assert_eq!(filters, expected, "the default build, which the `check` part is, filters nothing");
    assert!(!script.contains("tag_filters"), "nor does the script");
    let manifest = read("Cargo.toml");
    let table = manifest.split_once("\n[workspace.lints.rustdoc]\n").map_or("", |(_, rest)| rest);
    let lints: Vec<&str> = table.lines().take_while(|line| !line.is_empty()).collect();
    let levels = ["missing_crate_level_docs", "unescaped_backticks", "private_doc_tests"]
        .map(|lint| format!("{lint} = \"warn\""));
    assert_eq!(lints, levels, "the rustdoc lints of the strict-rust plan");
}
