//! What the CI workflows run, read from their files: a CI change comes with a test that reads
//! the workflow it changes. Also the configuration that `just deny` runs with, which CI runs.
//!
//! The workflows are read as lines, without a YAML parser, in the shapes they use: a job starts
//! at a key indented by two spaces under `jobs:`, perhaps with a comment after it, the job's own
//! keys are indented by four, and a step's command is a `run:` line or the lines of its `run: |`
//! block. A workflow in any other shape fails these tests.
//!
//! Known limits: the readers follow the forms that `main`'s workflows and justfile use. A form
//! that they do not use stays a known limit, written down here or at its reader, with its fix
//! filed as an issue, as AGENTS.md's "Be pragmatic" allows for a short, known gap in a safeguard:
//! `main`'s files use none of these shapes but one, a variable that stands for a program other
//! than cargo or just (below), and their test recipes and test commands are one-liners, so a change
//! that brings one in shows whole in its diff. A false positive is fixed. Shapes that the
//! readers cannot follow fail them instead, where they can tell: a job's `steps` key in another
//! form than a `steps:` line ([`steps_of`]), cargo's tests in another workspace's step after a
//! `cd`, `-C`, `--manifest-path` or an expression ([`assert_stays_in_workspace`]), a command
//! whose program is wholly an expression, itself or after a launcher such as `sudo`
//! ([`assert_no_hidden_program`]), a just recipe or cargo's subcommand written as an expression
//! or a shell variable, such as `cargo $FLAGS test` ([`assert_readable`]), a step's command
//! that runs the tests with an expression among its words, such as
//! `cargo test ${{ matrix.flags }}`, in any workspace's step ([`assert_no_expression_argument`]),
//! a step's command, an action's command input or a script's line that runs the tests with a
//! shell variable among its words, such as `cargo test $FLAGS` ([`assert_no_variable_argument`]),
//! or on a line that a `\` continues ([`assert_not_continued`]), an expression in an action's
//! command input ([`assert_no_expression_input`]), a script that a step or a script calls and
//! the reader cannot read in the repository ([`read_script`]), and a composite action of this
//! repository that runs the tests or whose steps fail any of these checks, which its steps get as
//! a workflow's do ([`check_action`]). A script that a step calls by a name ending in `.sh` or
//! `.bash`, in a workflow or in a composite action of this repository, such as
//! `run: ./scripts/test.sh`, is read, with the scripts that it calls in turn up to
//! [`SCRIPT_DEPTH`] levels, and the step runs the tests when one of them does
//! ([`script_runs_tests`]); a script past the last level fails. Among the shapes that a test job
//! is not checked through:
//! - a program partly written as an expression whose file name, without it, does not start with
//!   `cargo` or `just`, such as `car${{ matrix.rest }}`, is read as one word, so its value is not
//!   seen; an expression that stands for a just recipe or cargo's subcommand fails the reader
//!   ([`runs_the_tests`]), and so does any word of a step's command or of an action's command input
//!   whose file name is partly one and, without it, starts with `cargo` or `just`
//!   ([`assert_no_partial_program`]), but not such a word in an input that the reader does not take
//!   as one that carries a command (see the next item);
//! - an action from another repository that runs the tests is neither counted nor failed
//!   ([`test_lines`]) when it names no `test` or `nextest` in an input that carries a command, or
//!   when it names them without a command the reader reads (such as `nextest run`) in an input that
//!   the reader does not take as one that carries a command: under a key that is not one of
//!   [`COMMAND_INPUTS`], such as `extra-args:` or a quoted `"command":`, in a flow mapping (`with:
//!   { command: test }`), or in a `- ` list item at its key's own column, which reads as an input
//!   under a key of its own. A command the reader reads, such as `cargo test`, counts under any
//!   input;
//! - an expression that stands for the program after a launcher that is not one of [`LAUNCHERS`],
//!   such as `nix-shell --run ${{ matrix.command }}`, is read as an argument, so its value is not
//!   seen;
//! - a shell variable that stands for the program, as in `$CARGO test` or `sudo "$COMMAND"`, is
//!   read as the word of its name, so its value is not seen, and the command runs the tests only
//!   when that name is the program's, as `$cargo test` does, which then fails
//!   ([`assert_no_variable_argument`]); `main` runs programs through a variable that are neither
//!   cargo nor just, a built binary in `taskui.yml` (`"${TASKUI_BINARY}"`) and bazel in
//!   `bazel/check-full.sh` (`"$bazel" "$@"`), and failing the shape would fail them;
//! - a script that a step or a script calls by another name than one ending in `.sh` or `.bash`,
//!   such as `python3 tools/test.py` or `bash scripts/test`, or through a variable that stands for
//!   its whole name, such as `"$SCRIPT"`, is not read, so the tests it runs are not counted
//!   ([`script_runs_tests`]); a variable before a path, as in `$ROOT/test.sh`, fails as a missing
//!   file ([`read_script`]), unless, in a script, it is a default (`${BAZEL:-bazel/bazel.sh}`) or
//!   the script's own directory (`$(dirname "$0")`), which are read there;
//! - a `cd` in a script is not followed: a script that it calls after one is still read from the
//!   step's directory, so it fails as missing there, or the reader reads another file of its name;
//! - a shell variable that stands for cargo's subcommand or a just recipe inside a command
//!   substitution, as in `x=$(cargo "$SUB" test)`, is neither counted nor failed, though `cargo
//!   "$SUB" test` fails: [`without_variables`] makes the whole `$(..)` one word, and the reading
//!   split at each `$` sees `SUB` as a plain word ([`runs_the_tests`]); a backtick substitution, as
//!   in ``cargo test `cat flags` ``, holds no `$`, so its value is not seen either;
//! - a YAML folded block (`run: >` or `run: >-`) joins its lines without a `\`, but the reader
//!   reads them one by one, so the words on the lines after a test command, such as `--no-run`, are
//!   not seen ([`assert_not_continued`] reads only a trailing `\`).

use std::ops::Range;
use std::path::Path;
use std::{env, fs, io, mem, panic, process};

use xtask::determinism::HASHES_FILE;
use xtask::test_run::Scratch;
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

/// The two conditions of the switch between cargo and Bazel (ADR-20261205-1214, point 1): a
/// step of a job that has both paths runs on one of them, or on both without a condition.
const CARGO_PATH: &str = "vars.NAMI_BAZEL_RUNNER == ''";
const BAZEL_PATH: &str = "vars.NAMI_BAZEL_RUNNER != ''";

/// The condition under which the macOS gate saves the macOS Bazel cache, and checks its budget
/// first (ADR-20261205-1214, points 5 and 6; ADR-20261205-1817).
const SAVE_CONDITION: &str = "vars.NAMI_BAZEL_RUNNER != '' && github.event_name == 'push' && \
                              github.ref == 'refs/heads/main' && \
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

/// Whether every step's `if:` of `job` is one of the switch's two conditions or one of
/// `others`, and the job has no `if:` of its own, so that no step is skipped on both paths or
/// on some other condition.
fn check_only_the_switch(job: &Job, others: &[&str]) -> Result<(), String> {
    for (index, condition) in conditions(job)? {
        let switch = condition == CARGO_PATH || condition == BAZEL_PATH;
        if !switch && !others.contains(&condition.as_str()) {
            let key = &job.key;
            return Err(format!("job `{key}` skips the step at {index} on: {condition}"));
        }
    }
    Ok(())
}

/// Fails unless `check_only_the_switch` accepts `job`, and `job` has a condition.
fn assert_only_the_switch(job: &Job, others: &[&str]) {
    let all = conditions(job).unwrap_or_else(|error| panic!("{error}"));
    assert!(!all.is_empty(), "job `{}` has the switch's conditions", job.key);
    let checked = check_only_the_switch(job, others);
    assert_eq!(checked, Ok(()), "job `{}` has only the switch's conditions", job.key);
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

/// The condition of the step that holds the line at `index`, or fails.
fn condition_of(job: &Job, index: usize) -> String {
    let found = condition_at(job, index);
    found.unwrap_or_else(|| panic!("job `{}`: the step at {index} has a condition", job.key))
}

// Goal: the macOS job builds and tests taskui as ADR-20261201-2115, point 5, says: on
// `macos-latest`, the tests that do not render, then the binary, which renders on the main
// thread, and a check that its PNG was written. The binary exits non-zero when the render is one
// colour. While `NAMI_BAZEL_RUNNER` is unset the tests run through nextest (failing when it
// finds none) and cargo builds the binary; while it is set, Bazel tests the app's targets and
// builds the binary (ADR-20261205-1214, point 2). Each step comes after the one it needs, each
// path's steps hold that path's condition, the render runs on both, and no step may fail or be
// skipped on another condition while the job passes: the job has no condition of its own, and
// its steps none but the switch's. The job saves no Bazel cache, and on a
// fork's pull request restores no Bazel cache (ADR-20261205-1214, point 3).
#[test]
fn the_macos_job_runs_the_tests_and_the_binary() {
    let job = job_named(&read(".github/workflows/taskui.yml"), "taskui (macos)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
    assert_unconditional(&job, &["continue-on-error"]);
    assert_only_the_switch(&job, &[]);
    let tests = job.position("run: cargo nextest run --locked --no-tests=fail -p taskui");
    let build = job.position("cargo build --locked -p taskui");
    let cargo_binary = job.position(r#"echo "TASKUI_BINARY=target/debug/taskui" >> "$GITHUB_ENV""#);
    let bazel_tests = job.position("bazel/bazel.sh test --config=ci //apps/taskui/...");
    let bazel_build = job.position("bazel/bazel.sh build --config=ci //apps/taskui:taskui");
    let bazel_binary =
        job.position(r#"echo "TASKUI_BINARY=.bazel/bin/apps/taskui/taskui" >> "$GITHUB_ENV""#);
    let render = job.position(r#""${TASKUI_BINARY}" "$png""#);
    let written = job.position(r#"test -s "$png""#);
    assert_eq!(condition_at(&job, render), None, "the render runs on both paths");
    assert!(tests < build, "cargo, in order: {:?}", job.lines);
    assert!(build < cargo_binary, "cargo, in order: {:?}", job.lines);
    assert!(bazel_tests < bazel_build, "Bazel, in order: {:?}", job.lines);
    assert!(bazel_build < bazel_binary, "Bazel, in order: {:?}", job.lines);
    assert!(cargo_binary < render, "the render after cargo's path: {:?}", job.lines);
    assert!(bazel_binary < render, "the render after Bazel's path: {:?}", job.lines);
    assert!(render < written, "in order: {:?}", job.lines);
    for index in [tests, build, cargo_binary] {
        assert_eq!(
            condition_of(&job, index),
            CARGO_PATH,
            "cargo's step at {index}: {:?}",
            job.lines
        );
    }
    for index in [bazel_tests, bazel_build, bazel_binary] {
        assert_eq!(
            condition_of(&job, index),
            BAZEL_PATH,
            "Bazel's step at {index}: {:?}",
            job.lines
        );
    }
    let saves = job.lines.iter().find(|line| line.contains("actions/cache"));
    assert_eq!(saves, None, "only the macOS gate saves the macOS Bazel cache");
    let prepare = job.position("uses: ./.github/actions/bazel-macos");
    assert_eq!(condition_of(&job, prepare), BAZEL_PATH, "Bazel's setup: {:?}", job.lines);
    let restore = job.lines.get(prepare + 1..prepare + 3).expect("the action's input");
    assert_eq!(
        restore,
        ["with:", "restore: ${{ github.event.pull_request.head.repo.fork != true }}"],
        "a fork's pull request restores no cache (ADR-20261205-1214, point 3)"
    );
    let output = job.lines.get(render - 2..render).expect("the render's block has a start");
    assert_eq!(
        output,
        ["run: |", r#"png="${RUNNER_TEMP}/taskui-board.png""#],
        "the binary writes into the runner's temporary directory, in a step of its own"
    );
}

// Goal: the macOS gate runs the whole gate on `macos-latest` on one path of the switch:
// `just check-full` while `NAMI_BAZEL_RUNNER` is unset, `bazel/check-full.sh --config=ci` while
// it is set (ADR-20261205-1214, point 2), each after its own setup on its own path. It is the
// one writer of the macOS Bazel cache: one save step, after the gate, on the Bazel path, only on
// a push to `main` and only when the image's cache was not restored (points 5 and 6). Every
// Bazel run whose gate passes writes the cache's size after the gate (point 10); only a run
// that saves checks it against the budget of 5 GiB, under the save step's condition, and fails
// above it (ADR-20261205-1817). The cargo path saves no build cache, and no step may fail, or be
// skipped on another condition, while the job passes: the job has no condition of its own, and
// its steps none but the switch's, and the save's on the budget and save steps alone.
#[test]
fn the_macos_gate_runs_one_path_and_only_main_pushes_save_its_cache() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
    assert_unconditional(&job, &["continue-on-error"]);
    assert_only_the_switch(&job, &[SAVE_CONDITION]);
    let cargo = job.position("run: just --timestamp check-full");
    let bazel = job.position("run: bazel/check-full.sh --config=ci");
    assert_eq!(condition_of(&job, cargo), CARGO_PATH, "cargo's gate: {:?}", job.lines);
    assert_eq!(condition_of(&job, bazel), BAZEL_PATH, "Bazel's gate: {:?}", job.lines);
    let setup = job.position("uses: ./.github/actions/setup");
    let no_save = job.lines.get(setup + 1..setup + 3);
    assert_eq!(no_save, Some(["with:", "save-build: 'false'"].map(String::from).as_slice()));
    assert_eq!(condition_of(&job, setup), CARGO_PATH, "cargo's setup: {:?}", job.lines);
    assert!(setup < cargo, "cargo's setup before its gate: {:?}", job.lines);
    let prepare = job.position("uses: ./.github/actions/bazel-macos");
    assert_eq!(condition_of(&job, prepare), BAZEL_PATH, "Bazel's setup: {:?}", job.lines);
    assert!(prepare < bazel, "Bazel's setup before its gate: {:?}", job.lines);
    let size = job.position("- name: The Bazel disk cache's size");
    assert_eq!(condition_of(&job, size), BAZEL_PATH, "the Bazel path: {:?}", job.lines);
    assert!(bazel < size, "the size after the gate: {:?}", job.lines);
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
    let condition = job.lines.get(start + 1..save).expect("the save's condition").join(" ");
    let wanted = format!("if: >- {SAVE_CONDITION}");
    assert_eq!(condition, wanted, "only a push to `main` saves, on a miss, on the Bazel path");
    let checked = job.lines.get(budget + 1..budget + 4).expect("the budget's condition").join(" ");
    assert_eq!(checked, wanted, "only a run that saves checks the budget (ADR-20261205-1817)");
    let all = conditions(&job).unwrap_or_else(|error| panic!("{error}"));
    let on_save = all.iter().filter(|(_, held)| held == SAVE_CONDITION);
    let saving: Vec<usize> = on_save.map(|(index, _)| *index).collect();
    let only = [budget + 1, start + 1];
    assert_eq!(saving, only, "no other step is skipped but on a save: {:?}", job.lines);
}

// Goal: the check of a job's conditions accepts steps that hold the switch's conditions, on the
// key's line, on the lines below it or as a block, and rejects a step's other condition in any of
// those forms, a switch's condition that deeper lines continue, after a `-` with more spaces,
// with a quoted key or a space before its colon, an `if:` without a value, a step written as a
// flow mapping, and any condition of the job's own: each would let a step, or the whole job, be
// skipped while the workflow passes. A step's own check (`condition_at`) reads its condition in
// each spelling that check accepts and fails on the rest, so that no step that must run on both
// paths can hide one.
#[test]
fn a_condition_other_than_the_switch_is_rejected() {
    let shape = |head: &str, step: &str| {
        let workflow = format!(
            "on: push\njobs:\n  shape:\n    name: shape\n    runs-on: macos-latest\n{head}    \
             steps:\n{step}"
        );
        let mut all = jobs(&workflow);
        assert_eq!(all.len(), 1, "one job in {workflow}");
        all.remove(0)
    };
    let check = |head: &str, step: &str| check_only_the_switch(&shape(head, step), &[]);
    let run = "        run: echo\n";
    let plain = "      - uses: actions/checkout@v7\n".to_owned();
    let accepted = [
        plain.clone(),
        format!("      - if: {BAZEL_PATH}\n{run}"),
        format!("      - if: >-\n          {BAZEL_PATH}\n{run}"),
        format!("      - name: a\n        if:\n          {CARGO_PATH}\n{run}"),
        format!("      - name: a\n        if: >-\n          {CARGO_PATH}\n{run}"),
    ];
    for step in &accepted {
        assert_eq!(check("", step), Ok(()), "accepted: {step:?}");
    }
    let own = [
        format!("    if: {CARGO_PATH}\n"),
        format!("    if:\n      {CARGO_PATH}\n"),
        format!("    if: >-\n      {CARGO_PATH}\n"),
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
        format!("      - if: {BAZEL_PATH}\n          && github.event_name == 'push'\n{run}"),
        format!("      - name: a\n        if: {CARGO_PATH}\n          || true\n{run}"),
        format!("      - name: a\n        if : false\n{run}"),
        format!("      - name: a\n        \"if\": false\n{run}"),
        format!("      - name: a\n        'if': false\n{run}"),
        "      - {if: false, run: echo}\n".to_owned(),
    ];
    for step in &other {
        assert!(check("", step).is_err(), "rejected: {step:?}");
    }
    let spelled = [
        format!("      -   if: {CARGO_PATH}\n{run}"),
        format!("      - name: a\n        \"if\": {CARGO_PATH}\n{run}"),
        format!("      - name: a\n        if : {CARGO_PATH}\n{run}"),
    ];
    for step in &spelled {
        let job = shape("", step);
        let last = job.lines.len() - 1;
        let found = condition_at(&job, last);
        assert_eq!(found.as_deref(), Some(CARGO_PATH), "a step's condition reads: {step:?}");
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

/// The step that runs the determinism hash (ADR-0005), in `ci`'s gate and the macOS gate.
const DETERMINISM: &str = "run: cargo xtask determinism";

/// Fails unless `job` runs the determinism hash in a step of its own whose only keys are its
/// `name:` and `run:`, so that no condition, shell or environment skips or changes it, and
/// returns the index of its `run:` line.
fn assert_runs_the_determinism_hash(job: &Job) -> usize {
    assert_unconditional(job, &["continue-on-error"]);
    let found: Vec<usize> = (0..job.lines.len())
        .filter(|&index| job.lines.get(index).is_some_and(|line| line == DETERMINISM))
        .collect();
    let [run] = found[..] else { panic!("job `{}` runs the hash once: {found:?}", job.key) };
    let step = step_at(job, run);
    let named = "- name: cargo xtask determinism";
    assert_eq!(step, [named, DETERMINISM], "job `{}`: only a name and the command", job.key);
    run
}

// Goal: `ci`'s gate runs the determinism hash on both of its paths, `gate (tests)` after the
// tests and `gate (bazel)`, in a step that nothing can skip: the canonical problem set runs
// twice with the same configuration, its seed, and a rerun with other bits, or bits that differ
// from the committed hashes, fails the gate (ADR-0005). The job `results label` labels a pull
// request that changes the committed hashes `changes-results` (ADR-20261203-1937; which
// changes, `the_results_label_follows_the_existing_hash_lines_and_results_version`): its one
// condition is the job's own, every pull request from this repository, and it holds a token
// that may write to pull requests. So it has exactly two steps: `actions/checkout` of the test
// merge, two commits deep and with no `ref:` or `repository:`, and the label step, which has
// no condition in any spelling that `key_of` reads, uses no action, and runs no cargo or
// `just`. That step checks that the checkout is the test merge, then labels from a comparison
// with its first parent.
#[test]
fn ci_gate_reruns_the_determinism_hash() {
    let workflow = read(".github/workflows/ci.yml");
    let tests = job_named(&workflow, "gate (tests)");
    let hashed = assert_runs_the_determinism_hash(&tests);
    assert!(tests.position("run: just test") < hashed, "after the tests: {:?}", tests.lines);
    let bazel = job_named(&workflow, "gate (bazel)");
    let bazel_hashed = assert_runs_the_determinism_hash(&bazel);
    assert!(bazel.position("bazel/check-full.sh --config=ci") < bazel_hashed, "after Bazel");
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
    let builds = label.lines.iter().any(|line| line.contains("cargo") || line.contains("just "));
    assert!(!builds, "the job runs no cargo and no `just`: {:?}", label.lines);
}

// Goal: `ci`'s gate checks on both of its paths, after the determinism hash, that a pull
// request or merge group which changes an existing hash line increments `RESULTS_VERSION`
// (ADR-20261217-0324, point 2), against the base that check-pr takes: a pull request's test
// merge's first parent, once the step has checked the merge and exits 1 on any other
// checkout, or the merge group's base, which it fetches. Its one condition skips only a push
// to `main`, which has no base and whose commit the merge queue checked.
#[test]
fn ci_gate_checks_the_results_version_increment() {
    let workflow = read(".github/workflows/ci.yml");
    for name in ["gate (tests)", "gate (bazel)"] {
        let job = job_named(&workflow, name);
        let command = job.position("cargo xtask determinism --results-version \"$base\"");
        assert!(job.position(DETERMINISM) < command, "job `{name}`: after the hash");
        let step = step_at(&job, command);
        let lines: Vec<&str> = step.iter().map(String::as_str).collect();
        let condition = lines.iter().filter(|line| if_key(line).is_some());
        let conditions: Vec<&&str> = condition.collect();
        assert_eq!(conditions, [&"if: github.event_name != 'push'"], "job `{name}`: {lines:?}");
        let merge = "if [[ \"$(git rev-parse --quiet --verify 'HEAD^2')\" != \"${PR_HEAD_SHA}\" \
                     ]]; then";
        let fetch = "git fetch --quiet --no-tags --depth=1 origin \"$base\"";
        let pull = "base=\"$(git rev-parse HEAD^1)\"";
        let ordered = [merge, "exit 1", pull, "base=\"${QUEUE_BASE}\"", fetch];
        let found: Vec<Option<usize>> =
            ordered.iter().map(|line| lines.iter().position(|held| held == line)).collect();
        assert!(found.iter().all(Option::is_some), "job `{name}` takes the base: {lines:?}");
        assert!(found.is_sorted(), "job `{name}`: the merge is checked first: {lines:?}");
        let refused = found.first().copied().flatten().map(|merged| merged + 2);
        assert_eq!(found.get(1).copied().flatten(), refused, "job `{name}`: a wrong merge exits");
        let continues = lines.iter().any(|line| key_of(line, "continue-on-error").is_some());
        assert!(!continues, "job `{name}`: a failure fails the gate");
    }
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

/// The label step's output, run as [`labels`] runs it, and what it passed to `gh`, if it ran
/// `gh`. With `grep`, a `grep` with that script comes first on the step's `PATH`.
fn run_label_step(
    file: &str,
    text: Option<&str>,
    grep: Option<&str>,
) -> (process::Output, Option<String>) {
    let scratch = Scratch::new(&env::temp_dir()).expect("a scratch directory");
    let checkout = scratch.root().join("checkout");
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
    let bin = scratch.root().join("bin");
    fs::create_dir_all(&bin).expect("the fake gh's directory is made");
    let marker = scratch.root().join("labelled");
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

// Goal: the macOS gate runs the determinism hash, after the gate on either path, in a step
// that nothing can skip: on macOS (`aarch64`) it compares the output bits with the hashes that
// the gate on Linux (`x86_64`) checked, so a difference between the platforms fails the job
// (ADR-0005).
#[test]
fn post_merge_compares_the_macos_hash() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
    let hashed = assert_runs_the_determinism_hash(&job);
    assert_eq!(condition_at(&job, hashed), None, "the hash runs on both paths");
    let cargo = job.position("run: just --timestamp check-full");
    let bazel = job.position("run: bazel/check-full.sh --config=ci");
    assert!(cargo < hashed, "after cargo's gate: {:?}", job.lines);
    assert!(bazel < hashed, "after Bazel's gate: {:?}", job.lines);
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
    assert!(!options.is_empty(), "the plain command has `assert_runs_the_determinism_hash`");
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
// architectures (ADR-0005): `determinism (x86-64)` and the macOS gate, on `aarch64`, each run
// the hash with `--profile release`, in a step that nothing can skip; the macOS gate after its
// hash without options, which compares `dev` on the two architectures first.
#[test]
fn post_merge_compares_profiles() {
    let job = determinism_job();
    let x86_64 = assert_runs_the_hash_with(&job, "--profile release");
    assert_eq!(condition_at(&job, x86_64), None, "the x86_64 step has no condition");
    let macos = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    let plain = assert_runs_the_determinism_hash(&macos);
    let release = assert_runs_the_hash_with(&macos, "--profile release");
    assert_eq!(condition_at(&macos, release), None, "the release hash runs on both paths");
    assert!(plain < release, "after the `dev` hash: {:?}", macos.lines);
}

// Goal: the matrix compares aarch64 with the gate's x86_64, in both profiles (ADR-0005): the
// macOS gate runs on GitHub's arm64 runner, `macos-latest`, the hash without options, as the
// gate runs it, and then with `--profile release`, both after the gate on either path of the
// switch and in steps that nothing can skip, so that a difference between the two
// architectures fails the job. A Linux arm64 runner is not among the runners that
// `workflow_runners.rs` allows.
#[test]
fn post_merge_compares_aarch64() {
    let job = job_named(&read(".github/workflows/post-merge.yml"), "gate (macOS arm64)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "GitHub's arm64 macOS runner");
    let plain = assert_runs_the_determinism_hash(&job);
    let release = assert_runs_the_hash_with(&job, "--profile release");
    let cargo = job.position("run: just --timestamp check-full");
    let bazel = job.position("run: bazel/check-full.sh --config=ci");
    for hashed in [plain, release] {
        assert_eq!(condition_at(&job, hashed), None, "on both paths: {:?}", job.lines);
        assert!(cargo < hashed, "after cargo's gate: {:?}", job.lines);
        assert!(bazel < hashed, "after Bazel's gate: {:?}", job.lines);
    }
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

/// Checks the Bazel form of `bare metal`: `bazel/check-full.sh`'s `check` part names
/// `//bazel:bare_metal`, which builds `base` and `kernels` through a transition to the
/// platform `//bazel:x86_64-unknown-none`, whose operating system is none.
fn assert_bazel_builds_bare_metal() {
    let script = read("bazel/check-full.sh");
    let part = "run check \"check and deny\" test //... //bazel:bare_metal --config=check \"$@\"";
    assert!(script.lines().any(|line| line == part), "the Bazel path builds //bazel:bare_metal");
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
// (ADR-0003). On the gate's cargo path the job `bare metal` runs the commands that `just
// bare-metal` runs: add the target, then build. rust-toolchain.toml does not list the target,
// so that no other checkout downloads it. On the Bazel path the job has the cargo path's `if:`,
// so it is skipped when `gate (bazel)` runs, and on a push to `main`, which runs neither while
// `NAMI_BAZEL_RUNNER` is set, and `bazel/check-full.sh` names
// //bazel:bare_metal, which builds the two crates for the target, in its `check` part
// ([`assert_bazel_builds_bare_metal`]; ADR-20261205-1214, point 1). No step may fail or be
// skipped while the job runs.
#[test]
fn ci_gate_builds_the_no_std_crates_for_bare_metal() {
    let add = "rustup target add x86_64-unknown-none";
    let build = "cargo build --locked -p base -p kernels --target x86_64-unknown-none";
    let workflow = read(".github/workflows/ci.yml");
    let job = job_named(&workflow, "bare metal");
    assert_unconditional(&job, &["continue-on-error", "shell"]);
    let conditions: Vec<&usize> = job
        .lines
        .iter()
        .zip(&job.indents)
        .filter_map(|(line, indent)| if_key(line).map(|_| indent))
        .collect();
    assert_eq!(conditions, [&4], "the job's own `if:`, and none on a step: {:?}", job.lines);
    // `ci_gate_recipes` pins `gate (checks)`'s `if:` to the cargo path's.
    let checks = job_named(&workflow, "gate (checks)");
    assert!(checks.value("if").is_some(), "`gate (checks)` has the cargo path's `if:`");
    assert_eq!(job.value("if"), checks.value("if"), "the cargo path's `if:`, as `gate (checks)`");
    assert_bazel_builds_bare_metal();
    let added = job.position(add);
    let built = job.position(&format!("run: {build}"));
    assert!(added < built, "the target is added before the build: {:?}", job.lines);
    let justfile = read("justfile");
    let body = justfile.split_once("\nbare-metal:\n").map_or("", |(_, after)| after);
    let recipe: Vec<&str> = body.lines().take(2).map(str::trim).collect();
    assert_eq!(recipe, [add, build], "`just bare-metal` runs the same commands");
    let toolchain = read("rust-toolchain.toml");
    let listed = toolchain.lines().any(|line| line.trim_start().starts_with("targets"));
    assert!(!listed, "rust-toolchain.toml lists no target");
}

// Goal: every recipe of `just check` but tidy, which prints the sentence itself, gives each
// step of each command its own `|| cargo xtask way-out`, so that `just check` names the way out
// (ADR-0033, point 8). Each step is judged on its own ([`unnamed_steps`]), so a later step's
// way-out does not hide an earlier step without one.
#[test]
fn check_recipes_name_the_way_out() {
    let justfile = read("justfile");
    let check = justfile.lines().find(|line| line.starts_with("check:")).expect("a `check` recipe");
    let recipes: Vec<&str> = check.trim_start_matches("check:").split_whitespace().collect();
    assert!(recipes.contains(&"tidy"), "`check` runs tidy: {check}");
    for recipe in recipes.into_iter().filter(|recipe| *recipe != "tidy") {
        let commands = recipe_commands(&justfile, recipe);
        assert!(!commands.is_empty(), "`{recipe}` runs a command");
        for command in &commands {
            let unnamed = unnamed_steps(command);
            let message = "has no `|| cargo xtask way-out` of its own";
            assert!(unnamed.is_empty(), "`{recipe}`: each of {unnamed:?} {message}: {command}");
        }
    }
}

// Goal: a step is judged on its own. A step without its own `|| <way-out>` is found even when
// a later step has one, as in a setup before the tests run, though the command as a whole holds
// the way-out. The check is stricter than bash: a step counts as named only when
// `|| <way-out>` follows it directly, even where a later `||` would catch its failure. A step
// followed by `|| <way-out>`, a group whose steps each are, and the way-out's own handler pass;
// operators inside quotes, `$( )`, `${ }` and a group do not split a step. A comment holds no
// way-out, and a list that does not read, such as one whose quotes or groups do not close, is
// reported whole. The handlers have a test of their own.
#[test]
fn each_step_of_a_command_names_the_way_out() {
    let way_out = "cargo xtask way-out";
    let hidden = "@scratch=\"$(mktemp -d)\" && trap 'rm -rf \"$scratch\"' EXIT && \
                  export TMPDIR=\"$scratch\" && \
                  { cargo nextest run || cargo xtask way-out; }";
    assert!(hidden.contains(way_out), "the command as a whole holds the way-out");
    let steps = ["scratch=\"$(mktemp -d)\"", "trap 'rm -rf \"$scratch\"' EXIT"];
    let mut expected: Vec<&str> = steps.to_vec();
    expected.push("export TMPDIR=\"$scratch\"");
    assert_eq!(unnamed_steps(hidden), expected, "each step before the way-out is found");
    let named = [
        "cargo xtask fmt --check || cargo xtask way-out",
        "@out=$(cargo test --doc 2>&1) || \
         { echo \"$out\" || cargo xtask way-out; cargo xtask way-out; }",
        "@scratch=\"$(mktemp -d)\" || cargo xtask way-out && \
         { cargo nextest run || cargo xtask way-out; } && \
         { out=$(cargo test 2>&1) || \
         { echo \"$out\" || cargo xtask way-out; cargo xtask way-out; }; }",
        "echo 'a && b; c' \"d || e\" || cargo xtask way-out",
        "export TMPDIR=\"${scratch}/tmp\" || cargo xtask way-out",
        "echo ${x:-a;b} || cargo xtask way-out",
    ];
    for command in named {
        assert_eq!(unnamed_steps(command), Vec::<&str>::new(), "every step is named: {command}");
    }
    assert_eq!(unnamed_steps("cargo test; cargo xtask way-out"), ["cargo test"], "a `;` list");
    let group = "{ cargo a || cargo xtask way-out; cargo b; } && cargo c || cargo xtask way-out";
    let message = "a step with no `||` of its own, though the last `||` catches it";
    assert_eq!(unnamed_steps(group), ["cargo b"], "{message}");
    let caught = "cargo a && cargo b || cargo xtask way-out";
    assert_eq!(unnamed_steps(caught), ["cargo a"], "{message}");
    assert_eq!(unnamed_steps("@"), [""], "an empty command names nothing");
    let comments = [
        ("cargo test # || cargo xtask way-out", "cargo test"),
        ("cargo test || true # cargo xtask way-out", "cargo test"),
        ("cargo test;# || cargo xtask way-out", "cargo test"),
    ];
    for (command, step) in comments {
        assert_eq!(unnamed_steps(command), [step], "a comment holds no way-out: {command}");
    }
    let hash = "echo a#b '#' \"#\" $# || cargo xtask way-out";
    assert_eq!(unnamed_steps(hash), Vec::<&str>::new(), "a `#` inside a word or quotes");
    let escaped = "echo \\' ; false; echo a\\;b \\' || cargo xtask way-out";
    assert_eq!(unnamed_steps(escaped), ["echo \\'", "false"], "escapes outside quotes");
    let quoted =
        ["echo `a || b; c` || cargo xtask way-out", "echo $'it\\'s; x' || cargo xtask way-out"];
    for command in quoted {
        assert_eq!(unnamed_steps(command), Vec::<&str>::new(), "backquotes, `$'..'`: {command}");
    }
    let dollar = "echo \\${x;false;x} || cargo xtask way-out";
    assert_eq!(unnamed_steps(dollar), ["echo \\${x", "false"], "an escaped `$` opens nothing");
    let word = "echo a\\ #b; false; true || cargo xtask way-out";
    assert_eq!(unnamed_steps(word), ["echo a\\ #b", "false"], "a `#` after an escaped space");
    let unread = ["echo \"$(echo a\" || cargo xtask way-out", "echo ) || cargo xtask way-out"];
    for command in unread {
        assert_eq!(unnamed_steps(command), [command], "a list that does not read: {command}");
    }
}

// Goal: a handler runs the way-out only as its own last step. One that only mentions it, or runs
// it before another step, leaves the step before it unnamed. A handler group that ends with it is
// judged as any group: each of its other steps needs a way-out of its own. After `;`, `bash -e`
// ends the recipe at a failing step; after `&&`, the `&&` skips the way-out and the group fails
// without it.
#[test]
fn a_handler_runs_the_way_out_as_its_last_step() {
    let echoed = "cargo test || echo see cargo xtask way-out";
    assert_eq!(unnamed_steps(echoed), ["cargo test"], "a handler that only mentions it");
    let skipped = "cargo test || { cat log && cargo xtask way-out; }";
    assert_eq!(unnamed_steps(skipped), ["cat log"], "a handler step whose failure skips it");
    let listed = "cargo test || { cat log; cargo xtask way-out; }";
    assert_eq!(unnamed_steps(listed), ["cat log"], "a handler step that `bash -e` stops at");
    let early = "cargo test || { cargo xtask way-out; cat log; }";
    assert_eq!(unnamed_steps(early), ["cargo test"], "a handler that runs it before a step");
    let named = "cargo test || { echo log || cargo xtask way-out; cargo xtask way-out; }";
    assert_eq!(unnamed_steps(named), Vec::<&str>::new(), "a handler step with its own way-out");
}

// Goal: a group or subshell is judged inside, also when `|| <way-out>` follows it: bash ignores
// `-e` in a compound command left of `||`, so a passing last step hides a failing earlier one.
// So is a list in a compound inside a step, at any depth: a group with a redirect, a subshell in
// a pipeline, a `$( )`, a group in a `$( )`, a `$( )` in double quotes, in a `${ }` or in
// arithmetic. A compound of one step, arithmetic, `(( .. ))` and `$(( .. ))`, and brackets in
// arithmetic or a `${ }` other than a `$( )`, are not lists. An
// empty command is one unnamed step, and a recipe goes on past an empty line, as just reads it.
#[test]
fn a_group_is_judged_inside_and_a_recipe_past_an_empty_line() {
    let group = "{ cargo a; cargo b; } || cargo xtask way-out";
    assert_eq!(unnamed_steps(group), ["cargo a", "cargo b"], "a group before the way-out");
    let subshell = "( cargo a; cargo b ) || cargo xtask way-out";
    assert_eq!(unnamed_steps(subshell), ["cargo a", "cargo b"], "a subshell before it");
    let named = "{ cargo a || cargo xtask way-out; } || cargo xtask way-out";
    assert_eq!(unnamed_steps(named), Vec::<&str>::new(), "a group whose steps are named");
    let inside = [
        "{ cargo a; cargo b; } > log || cargo xtask way-out",
        "echo x | ( cargo a; cargo b ) || cargo xtask way-out",
        "out=$(cargo a; cargo b) || cargo xtask way-out",
        "out=$( { cargo a; cargo b; } 2>&1 ) || cargo xtask way-out",
        "echo x | ( ( cargo a; cargo b ) ) || cargo xtask way-out",
        "echo \"$(cargo a; cargo b)\" || cargo xtask way-out",
        "echo ${x:-$(cargo a; cargo b)} || cargo xtask way-out",
        "echo $(( $(cargo a; cargo b) + 1 )) || cargo xtask way-out",
        "echo $(( ( $(cargo a; cargo b) ) )) || cargo xtask way-out",
    ];
    for command in inside {
        assert_eq!(unnamed_steps(command), ["cargo a", "cargo b"], "a list inside: {command}");
    }
    let plain = [
        "(( i++ )) || cargo xtask way-out",
        "(( a && b )) || cargo xtask way-out",
        "echo $(( a || b )) || cargo xtask way-out",
        "echo \"$(( a || b ))\" || cargo xtask way-out",
        "(( (a && b) + 1 )) || cargo xtask way-out",
        "echo $(( (a || b) )) || cargo xtask way-out",
        "echo ${x:-(a; b)} || cargo xtask way-out",
        "(cargo a) | (cargo b) || cargo xtask way-out",
    ];
    for command in plain {
        assert_eq!(unnamed_steps(command), Vec::<&str>::new(), "no list inside: {command}");
    }
    let nested = "cmd \"$(x \"a || cargo xtask way-out || b\"; cargo b)\" || cargo xtask way-out";
    let message = "double quotes inside a quoted `$( )` are its own";
    assert_eq!(
        unnamed_steps(nested),
        ["x \"a || cargo xtask way-out || b\"", "cargo b"],
        "{message}"
    );
    assert_eq!(unnamed_steps(""), [""], "an empty command names nothing");
    let justfile =
        "r:\n    cargo a || cargo xtask way-out\n\n    cargo b\n   \n# next\nn:\n    c\n";
    let commands = ["cargo a || cargo xtask way-out", "cargo b"];
    assert_eq!(recipe_commands(justfile, "r"), commands, "a command after an empty line");
}

/// The steps of the shell command `command` that have no `|| cargo xtask way-out` of their
/// own, in order. The command is a list of steps joined by `&&`, `||` and `;`, read outside
/// quotes, `$( )`, `${ }`, `( )` and `{ }` groups ([`shell_steps`]). A step is named only when `||`
/// and a handler that runs the way-out follow it directly, which is stricter than bash: in
/// `a && b || <way-out>`, `a` is reported though the `||` catches its failure. A `{ ..; }` group
/// or `( .. )` subshell is judged step by step, also when it is named, unless it is a handler
/// that does not run the way-out: bash ignores `-e` inside a compound command left of `||`, so
/// in `{ a; b; } || <way-out>` a passing `b` hides a failing `a`. So is a list of more than one
/// step in a compound inside a step, at any depth ([`inner_lists`]), as in a group with a
/// redirect, a subshell in a pipeline or a `$( )`, which bash runs without `-e`. A handler runs the
/// way-out when it is `cargo xtask way-out` or a group whose last step is that ([`runs_way_out`]).
/// The step after a `||` is a handler. A handler group that runs the way-out is judged step by
/// step, as any group: after `;`, `bash -e` ends the recipe at a failing step, and after `&&`, the
/// `&&` skips the way-out. So in `{ cat log; <way-out>; }` and `{ cat log && <way-out>; }`, `cat
/// log` is reported. Any other handler is not judged: the step before it is judged instead. Groups
/// are judged through a work list (no recursion, ADR-0006). A step that is the way-out itself is
/// named. An empty command or group, and a list that does not read, is one unnamed step, as it
/// names nothing. A leading `@` or `-`, just's prefixes, is dropped.
///
/// Known limit: a handler after the way-out's `||` is not judged, so in
/// `cargo test || cargo xtask way-out || true`, the `|| true` makes the recipe pass after the
/// sentence.
fn unnamed_steps(command: &str) -> Vec<&str> {
    const WAY_OUT: &str = "cargo xtask way-out";
    let mut pending = vec![command.trim().trim_start_matches(['@', '-'])];
    let mut unnamed = Vec::new();
    // Each list pushed is the body of a bracket of its own, after the first; one more pop
    // finds the work list empty.
    for _ in 0..command.len() + 2 {
        let Some(list) = pending.pop() else {
            return unnamed;
        };
        let Some(steps) = shell_steps(list) else {
            unnamed.push(list);
            continue;
        };
        if steps.is_empty() {
            unnamed.push(list);
        }
        for (index, &(step, operator)) in steps.iter().enumerate() {
            if step == WAY_OUT {
                continue;
            }
            let next = steps.get(index + 1).map_or("", |&(handler, _)| handler);
            let is_named = operator == "||" && runs_way_out(next);
            let previous = index.checked_sub(1).and_then(|before| steps.get(before));
            let is_handler = previous.is_some_and(|&(_, before)| before == "||");
            let is_judged = !is_handler || runs_way_out(step);
            let group = group_body(step);
            if group.is_none() && !is_handler {
                pending.extend(inner_lists(step));
            }
            match group {
                Some(body) if is_judged => pending.push(body),
                None if !is_handler && !is_named => unnamed.push(step),
                _ => {}
            }
        }
    }
    panic!("a command of {} bytes has at most as many groups", command.len());
}

/// The operator that `byte` and the byte `after` it start: `&&`, `||` or `;`.
fn operator_at(byte: u8, after: Option<&u8>) -> Option<&'static str> {
    match (byte, after) {
        (b'&', Some(b'&')) => Some("&&"),
        (b'|', Some(b'|')) => Some("||"),
        (b';', _) => Some(";"),
        _ => None,
    }
}

/// True if the handler `handler` ends by running `cargo xtask way-out` as a step of its own: it
/// is that command, or a group ([`group_body`]) whose last top-level step is that command. The
/// caller, [`unnamed_steps`], judges the group's other steps. A handler that only mentions it,
/// such as `echo cargo xtask way-out`, or runs it before another step, does not.
fn runs_way_out(handler: &str) -> bool {
    const WAY_OUT: &str = "cargo xtask way-out";
    let steps = group_body(handler).and_then(shell_steps).unwrap_or_default();
    let last_in_group = steps.last().is_some_and(|&(step, _)| step == WAY_OUT);
    handler == WAY_OUT || last_in_group
}

/// The list inside the `{ ..; }` group or `( .. )` subshell `step`, trimmed, without its last
/// `;`; `None` if the step is not one whole group, whose bracket closes at its end. `(( .. ))`
/// is arithmetic, not a subshell: [`bracket`] records no body for it.
fn group_body(step: &str) -> Option<&str> {
    let (_, compounds) = shell_scan(step)?;
    let whole = compounds.first().filter(|body| body.end + 1 == step.len())?;
    let opener = step.get(..whole.start)?;
    if !matches!(opener, "{" | "(") {
        return None;
    }
    Some(step.get(whole.clone())?.trim().trim_end_matches(';').trim())
}

/// The bodies of the compounds inside the step `step` (groups, subshells, `$( )`) that hold more
/// than one step, trimmed, without their last `;`, at any depth: the one step of a body is read
/// for compounds in turn, as in `$( { a; b; } 2>&1 )`. Bash ignores `-e` in a compound that
/// stands left of `||`, and runs a `$( )` without it, so a passing last step there hides a
/// failing earlier one. A body of more than one step is not read further: [`unnamed_steps`]
/// judges its steps, and their compounds, itself.
fn inner_lists(step: &str) -> Vec<&str> {
    let mut scanning = vec![step];
    let mut lists = Vec::new();
    // Each step pushed is the one step of a body inside the step before it, after the first; one
    // more pop finds the work list empty.
    for _ in 0..step.len() + 2 {
        let Some(scanned) = scanning.pop() else {
            return lists;
        };
        let compounds = shell_scan(scanned).map_or_default(|(_, compounds)| compounds);
        for body in compounds.into_iter().filter_map(|range| scanned.get(range)) {
            let list = body.trim().trim_end_matches(';').trim();
            match shell_steps(list).as_deref() {
                Some(&[(only, _)]) => {
                    assert!(only.len() < scanned.len(), "a body is shorter than its step");
                    scanning.push(only);
                }
                Some([_, _, ..]) => lists.push(list),
                _ => {}
            }
        }
    }
    panic!("a step of {} bytes has at most as many compounds", step.len());
}

/// The commands of the justfile recipe `name`: its indented lines, each continued line joined.
/// An empty line does not end the recipe, as just reads past it, and is no command.
fn recipe_commands(justfile: &str, name: &str) -> Vec<String> {
    let header = format!("{name}:");
    let body = justfile
        .lines()
        .skip_while(|line| !line.starts_with(header.as_str()))
        .skip(1)
        .take_while(|line| line.trim().is_empty() || line.starts_with(' '));
    let mut commands = Vec::new();
    let mut current = String::new();
    for line in body {
        let trimmed = line.trim();
        if trimmed.is_empty() && current.is_empty() {
            continue;
        }
        if let Some(head) = trimmed.strip_suffix('\\') {
            current.push_str(head);
            continue;
        }
        current.push_str(trimmed);
        commands.push(mem::take(&mut current));
    }
    assert!(current.is_empty(), "`{name}` ends with a whole command");
    commands
}

/// The top-level steps of the shell list `list`, each trimmed, with the operator after it:
/// `&&`, `||`, `;`, or nothing for the last. Operators inside single or double quotes, `$( )`,
/// `( )`, `${ }` and a `{ ..; }` group do not split; a `{` opens a group only as a word of its
/// own, and a `}` closes one only after a space or `;`. A pipe `|` stays inside its step. An
/// unquoted `#` that starts a word starts a comment, which ends the list. `None` if the list
/// does not read: a quote or group that does not close, or a `)` that closes nothing.
///
/// A backslash outside single quotes escapes the next character, so `\;` and `\'` neither
/// split nor quote, and a `#` after an escaped character starts no comment. Backquotes quote,
/// and in ANSI-C quoting, `$'..'`, a backslash escapes, as in bash. An escaped `$` opens no
/// `$'..'` or `${ }`. A `$( )` or `${ }` inside double quotes reads as a list of its own, with
/// quotes of its own, as in `"$(grep "a && b" f)"`, and the double quotes go on after it. Known
/// limit: a backquote substitution is not tracked. Outside double quotes it reads as a quote,
/// and inside them as plain text, so double quotes nested in it there end the outer ones. A
/// list in it is not judged.
fn shell_steps(list: &str) -> Option<Vec<(&str, &'static str)>> {
    shell_scan(list).map(|(steps, _)| steps)
}

/// The steps of a list, each with the operator after it, and the byte ranges of the bodies of
/// its top-level compounds ([`shell_scan`]).
type Scan<'a> = (Vec<(&'a str, &'static str)>, Vec<Range<usize>>);

/// The steps of `list`, as [`shell_steps`] reads them, and the byte ranges of the bodies of its
/// outermost `{ ..; }` groups, `( .. )` subshells and `$( )` substitutions, in order, also
/// those inside double quotes, a `${ }` or arithmetic ([`bracket`]).
fn shell_scan(list: &str) -> Option<Scan<'_>> {
    let bytes = list.as_bytes();
    let (mut steps, mut compounds, mut start, mut skip_to) = (Vec::new(), Vec::new(), 0, 0);
    // Each open bracket, `$` for `${`, and the index just after it.
    let mut open: Vec<(u8, usize)> = Vec::new();
    // For each `$( )` or `${ }` open inside double quotes, the number of brackets open outside
    // it: when that many are open again, it has closed, and the double quotes go on.
    let mut quoted: Vec<usize> = Vec::new();
    // `quote` is the open quote's byte, or 0 for `$'..'`, inside which a backslash escapes;
    // `escaped` is the index just after the last escaped byte.
    let (mut quote, mut end, mut escaped): (Option<u8>, usize, Option<usize>) =
        (None, list.len(), None);
    for (index, &byte) in bytes.iter().enumerate() {
        // An escaped byte counts as no `$`, space or operator before the next one: 0.
        let byte_before = index.checked_sub(1).and_then(|previous| bytes.get(previous)).copied();
        let before = byte_before.map(|c| if escaped == Some(index) { 0 } else { c });
        let after = bytes.get(index + 1);
        // An escaped byte, the one after a backslash, is skipped.
        if index < skip_to || escaped == Some(index + 1) {
            continue;
        }
        match (quote, byte) {
            (None | Some(b'"' | b'`' | 0), b'\\') => escaped = Some(index + 2),
            // A substitution in double quotes reads as a list of its own, quotes and all.
            (Some(b'"'), b'(' | b'{') if before == Some(b'$') => {
                quoted.push(open.len());
                quote = None;
                let around = (before, after.copied());
                assert!(bracket(&mut open, &mut compounds, (index, byte), around), "it opens");
            }
            (Some(0), b'\'') => quote = None,
            (Some(closing), _) if byte == closing => quote = None,
            (None, b'\'') if before == Some(b'$') => quote = Some(0),
            (None, b'\'' | b'"' | b'`') => quote = Some(byte),
            (None, b'#') if before.is_none_or(|c| b" \t;&|()".contains(&c)) => {
                end = index;
                break;
            }
            (None, b'(' | b')' | b'{' | b'}') => {
                let around = (before, after.copied());
                if !bracket(&mut open, &mut compounds, (index, byte), around) {
                    return None;
                }
                if quoted.pop_if(|&mut depth| depth == open.len()).is_some() {
                    quote = Some(b'"');
                }
            }
            (None, _)
                if open.is_empty()
                    && let Some(operator) = operator_at(byte, after) =>
            {
                steps.push((list[start..index].trim(), operator));
                (start, skip_to) = (index + operator.len(), index + operator.len());
            }
            _ => {}
        }
    }
    if quote.is_some() || !open.is_empty() {
        return None;
    }
    assert!(start <= end, "a comment starts after the last operator: {list}");
    let last = list[start..end].trim();
    if !last.is_empty() {
        steps.push((last, ""));
    }
    Some((steps, compounds))
}

/// Applies the bracket `byte` at `index`, with the bytes `around` it, before and after, to the
/// open brackets `open`. Inside arithmetic or a `${ }`, only `$(` and `${` open a bracket as
/// outside; any other `(` opens grouping, which `)` closes, and `{` is a plain byte. Elsewhere,
/// the `(` of `((` opens arithmetic, `(( .. ))` or `$(( .. ))`, and the second one grouping
/// inside it, so that `))` closes both; any other `(` opens a
/// subshell or a `$( )`; `{` opens a `${ }` after `$`, or a group as a word of its own; `)`
/// closes a `(`; `}` closes a `${`, or a group after a space or `;`; any other bracket is a
/// plain byte. A bracket that closes a group, subshell or `$( )` with no
/// other one open around it records its body's range in `compounds`, also inside a `${ }` or
/// arithmetic. False if a `)` closes nothing.
fn bracket(
    open: &mut Vec<(u8, usize)>,
    compounds: &mut Vec<Range<usize>>,
    (index, byte): (usize, u8),
    (before, after): (Option<u8>, Option<u8>),
) -> bool {
    let top = open.last().map(|&(kind, _)| kind);
    // Inside arithmetic or a `${ }`, a bracket is grouping or text, and only `$(` opens a list.
    let in_expression = matches!(top, Some(b'a' | b'$' | b'g'));
    let closed = match byte {
        b'(' | b'{' if in_expression && before != Some(b'$') => {
            if byte == b'(' {
                open.push((b'g', index + 1));
            }
            None
        }
        b'(' if after == Some(b'(') => {
            open.push((b'a', index + 2));
            None
        }
        b'(' => {
            open.push((b'(', index + 1));
            None
        }
        b'{' if before == Some(b'$') => {
            open.push((b'$', index + 1));
            None
        }
        b'{' if before.is_none_or(|c| c == b' ') && after == Some(b' ') => {
            open.push((b'{', index + 1));
            None
        }
        b')' if matches!(top, Some(b'(' | b'a' | b'g')) => open.pop(),
        b')' => return false,
        b'}' if top == Some(b'$') || (top == Some(b'{') && matches!(before, Some(b' ' | b';'))) => {
            open.pop()
        }
        _ => None,
    };
    // A list stands in a group, subshell or `$( )` with no other one open around it; a `${ }`,
    // arithmetic or grouping around it does not count, and holds no list itself.
    if let Some((kind, body)) = closed
        && matches!(kind, b'(' | b'{')
        && open.iter().all(|&(around, _)| matches!(around, b'$' | b'a' | b'g'))
    {
        compounds.push(body..index);
    }
    assert!(compounds.last().is_none_or(|body| body.end <= index), "compounds come in order");
    true
}

// Goal: every job of `ci` that runs the workspace's tests, taskui's renders among them, first
// installs Mesa's software Vulkan driver (lavapipe) and the loader when the runner lacks them:
// GitHub's runners have no GPU, and the renders fail without a driver. The jobs are found by
// their command, in any shape (`test_jobs_are_found_in_every_shape`), and none of them may skip
// its tests or fail a step while passing (`a_skipped_or_failing_test_step_is_rejected`).
#[test]
fn ci_installs_software_vulkan() {
    let testing = test_jobs(&read(".github/workflows/ci.yml"));
    let keys: Vec<&str> = testing.iter().map(|job| job.key.as_str()).collect();
    assert_eq!(keys, ["tests", "release-checked"], "the jobs that run the workspace's tests");
    for job in &testing {
        assert_eq!(check_test_job(job), Ok(()), "job `{}`", job.key);
    }
}

// Goal: every job of every workflow that tests mutants with cargo-gamma first installs
// Mesa's software Vulkan driver and the loader when the runner lacks them, as the test jobs do
// (`ci_installs_software_vulkan`): a shard whose mutants include taskui's runs its renders,
// in the baseline and for each mutant. The jobs are found by their command, in any shape
// (`mutation_jobs_are_found_in_every_shape`), and none of them may skip the install or the
// mutants (`a_skipped_mutation_step_is_rejected`), and none may fail while it passes, through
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
// to the action `mesa-cache`, which ends its key with them. Every job with the step is read:
// `ci`'s test jobs and the jobs that test mutants.
#[test]
fn mesa_cache_key_names_every_package() {
    let mut installing = test_jobs(&read(".github/workflows/ci.yml"));
    installing.extend(mutation_jobs(&read(".github/workflows/post-merge.yml")));
    let names: Vec<&str> = installing.iter().map(|job| job.key.as_str()).collect();
    let all = ["tests", "release-checked", "mutants-full"];
    assert_eq!(names, all, "the jobs that install Mesa's driver");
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
             \x20     - run: just test\n"
        );
        mesa_cache_key(&test_jobs(&workflow).remove(0))
    };
    assert_eq!(job("mesa-vulkan-drivers-libvulkan1"), Ok(()), "both names, in order");
    let late = format!(
        "name: x\njobs:\n  tests:\n    steps:\n      - run: |\n{MESA}      - uses: {MESA_CACHE}\n\
         \x20       with:\n          packages: mesa-vulkan-drivers-libvulkan1\n      \
         - run: just test\n"
    );
    let after = mesa_cache_key(&test_jobs(&late).remove(0));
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

// Goal: a job that runs the workspace's tests is found in the shapes `runs_the_tests` matches:
// a `run:` line, a `- run:` line that opens the step, a line of a `run: |` block. The root
// `Cargo.toml` is a virtual manifest with no `default-members`, so a plain `cargo test` in the
// root workspace runs every member's tests, taskui's renders among them: it counts with no
// `working-directory:`, with the root in any spelling (quoted, without spaces, in another
// letter case, with a trailing `/` or a trailing comment), in a member such as `apps/taskui`, in
// `lints/..`, and in an absolute path, which this cannot read (`in_root_workspace`). In `lints/`
// or below it, `lints/`'s own workspace, it is not counted, also with a trailing comment, whether
// the directory is set before or after the `run:`, and the directory does not carry over to the
// next step. Cargo with `--workspace` counts in any directory, as `just`'s recipes do, which run at
// the root. A `working-directory:` line inside a `run: |` block is the script's text, not the
// step's key. A job key after the steps ends them, also where the steps are written at the
// indentation of `steps:`, a job key with a trailing comment starts a job, and a `steps:` with one
// lists the steps. A step's name runs nothing, and nor does another cargo command, such as a
// build or another xtask subcommand; `cargo xtask test` runs the tests.
#[test]
fn test_jobs_are_found_in_every_shape() {
    let workflow = concat!(
        "name: x\njobs:\n",
        "  plain:\n    steps:\n      - name: t\n        run: just test\n",
        "  dash:\n    steps:\n      - run: just test-checked\n        working-directory: lints\n",
        "  block:\n    steps:\n      - name: t\n        run: |\n          just test\n",
        "  cargo:\n    steps:\n      - run: cargo nextest run --workspace --locked\n",
        "        working-directory: ${{ github.workspace }}\n",
        "  workspace:\n    steps:\n      - name: t\n        working-directory: \"./\"\n",
        "        run: cargo test --workspace --locked\n",
        "  compact:\n    steps:\n      - working-directory: '${{GitHub.Workspace}}/'\n",
        "        run: cargo test --locked\n",
        "  root:\n    steps:\n      - run: cargo test --locked\n    timeout-minutes: 5\n",
        "  toolchain:\n    steps:\n      - working-directory: . # the root\n",
        "        run: cargo +nightly nextest run --locked\n",
        "  member:\n    steps:\n      - working-directory: apps/taskui\n",
        "        run: cargo test --locked\n",
        "  members:\n    steps:\n      - working-directory: apps/taskui\n",
        "        run: cargo nextest run --workspace --locked\n",
        "  up:\n    steps:\n      - working-directory: lints/..\n        run: cargo test\n",
        "  next:\n    steps:\n      - working-directory: lints\n        run: echo\n",
        "      - name: t\n        run: cargo test --locked\n",
        "  script:\n    steps:\n      - run: |\n          working-directory: lints\n",
        "          cargo test --locked\n",
        "  after:\n    steps:\n      - run: cargo test --workspace --locked\n",
        "        working-directory: ${{ github.workspace }}/lints\n",
        "  commented: # a comment\n    steps: # the steps\n      - run: cargo test --locked\n",
        "  flat:\n    steps:\n    - run: echo\n    timeout-minutes: 5\n",
        "    env:\n      X: cargo test\n",
        "  lints:\n    steps:\n      - name: t\n        working-directory: lints # its own\n",
        "        run: cargo test --locked\n",
        "  absolute:\n    steps:\n      - working-directory: /lints\n        run: cargo test\n",
        "  below:\n    steps:\n      - run: cargo nextest run --locked\n",
        "        working-directory: ${{ GitHub.Workspace }}/lints/ui\n",
        "  named:\n    steps:\n      - name: just test\n        run: echo\n",
        "  other:\n    steps:\n      - run: cargo build --workspace && cargo xtask test\n",
        "  build:\n    steps:\n      - run: cargo build --workspace && cargo xtask tidy\n",
    );
    let keys: Vec<String> = test_jobs(workflow).into_iter().map(|job| job.key).collect();
    let expected = [
        "plain",
        "dash",
        "block",
        "cargo",
        "workspace",
        "compact",
        "root",
        "toolchain",
        "member",
        "members",
        "up",
        "next",
        "script",
        "after",
        "commented",
        "absolute",
        "other",
    ];
    assert_eq!(keys, expected, "every shape, and nothing else");
}

// Goal: a command that runs the workspace's tests is found in the spellings `runs_the_tests`
// matches: a recipe of the justfile that runs them (`just check`, and `check-full` after another
// recipe), in a quoted `run:` value or before a `;`, cargo's tests with a `+<toolchain>` in a
// subshell or against a redirection, cargo and `just` called by their paths or after a backslash,
// cargo after a word that names cargo's path, `--all` for `--workspace` in `lints/`, and cargo's
// own options before its subcommand, with or without a value. A recipe that runs no tests,
// `--all-targets` in `lints/`, a recipe's name in another command than `just`'s, and an
// option's value that reads as a subcommand (`cargo -C test build`) are not counted.
#[test]
fn test_commands_are_found_in_every_spelling() {
    let workflow = concat!(
        "name: x\njobs:\n",
        "  check:\n    steps:\n      - run: just check\n",
        "  full:\n    steps:\n      - run: just fmt check-full\n",
        "  quoted:\n    steps:\n      - run: 'just check'\n",
        "  semicolon:\n    steps:\n      - run: just check;echo done\n",
        "  subshell:\n    steps:\n      - run: (cargo +nightly test)\n",
        "  redirected:\n    steps:\n      - run: cargo nextest run>log\n",
        "  escaped:\n    steps:\n      - run: \\just check\n",
        "  paths:\n    steps:\n      - run: ~/.cargo/bin/cargo test --locked\n",
        "  recipe-path:\n    steps:\n      - run: /usr/bin/just check\n",
        "  variable:\n    steps:\n      - run: CARGO=~/.cargo/bin/cargo cargo test\n",
        "  all:\n    steps:\n      - run: cargo test --all\n        working-directory: lints\n",
        "  recipe:\n    steps:\n      - run: just clippy tidy\n",
        "  targets:\n    steps:\n      - run: cargo test --all-targets\n",
        "        working-directory: lints\n",
        "  argument:\n    steps:\n      - run: echo just; echo check\n",
        "  options:\n    steps:\n      - run: cargo -q --locked test\n",
        "  directory:\n    steps:\n      - run: cargo -C crates/base test\n",
        "  config:\n    steps:\n      - run: cargo --config net.retry=2 nextest run\n",
        "  xtask:\n    steps:\n      - run: cargo -q xtask test\n",
        "  value:\n    steps:\n      - run: cargo -C test build\n",
    );
    let keys: Vec<String> = test_jobs(workflow).into_iter().map(|job| job.key).collect();
    let expected = [
        "check",
        "full",
        "quoted",
        "semicolon",
        "subshell",
        "redirected",
        "escaped",
        "paths",
        "recipe-path",
        "variable",
        "all",
        "options",
        "directory",
        "config",
        "xtask",
    ];
    assert_eq!(keys, expected, "every spelling, and nothing else");
}

// Goal: the recipes that run the workspace's tests are read from the justfile: `test`,
// `test-checked` and `test-release`, which run cargo's tests, and `check` and `check-full`,
// which depend on them.
#[test]
fn the_test_recipes_are_read_from_the_justfile() {
    let recipes = test_recipes(&read("justfile"));
    let expected = ["check", "check-full", "test", "test-checked", "test-release"];
    assert_eq!(recipes, expected, "the test recipes");
}

// Goal: a recipe whose line calls cargo after just's `@` or `-` prefix runs the tests, and so
// does a recipe that depends on a test recipe in parentheses, with arguments or none, with or
// without spaces inside the parentheses, or right after such a group, and an alias of a test
// recipe. A recipe that names a test recipe only as an argument of another dependency, in a
// nested group or inside a quoted, single-quoted or backquoted string with a `)` (an escaped `"`
// included), a recipe and an alias that run no tests are not test recipes. An attribute line, a
// `set` line and a variable, exported or not, with any white space after `export`, whose value
// is a test recipe's name, are no recipe.
// A job that runs a test recipe or alias, or any recipe whose name starts with `test`, is
// selected.
#[test]
fn recipes_are_read_through_prefixes_and_aliases() {
    let justfile = concat!(
        "set shell := [\"bash\", \"-c\"]\n",
        "set export\n",
        "export TOOL := slow\n",
        "export  WIDE := slow\n",
        "export\tTABBED := slow\n",
        "flags := loose\n",
        "[private]\n",
        "[group: 'checks']\n",
        "slow:\n    @cargo nextest run --workspace\n",
        "loose:\n    -cargo test\n",
        "fmt:\n    @cargo fmt\n",
        "alias s := slow\n",
        "alias f := fmt\n",
        "check: (fmt \"--check\") slow\n",
        "bench: (loose \"--locked\")\n",
        "quick: (loose)\n",
        "lint: (fmt x slow)\n",
        "spaced: ( loose \"--locked\" )\n",
        "tight: (fmt)loose\n",
        "nest: (fmt (slow))\n",
        "quoted: (fmt \"a) b \\\" ) slow\" 'e\\' 'c) slow' `d) slow`)\n",
    );
    let recipes = test_recipes(justfile);
    let expected = ["bench", "check", "loose", "quick", "s", "slow", "spaced", "tight"];
    assert_eq!(recipes, expected, "the recipes that run the tests");
    let tests = |command: &str| runs_the_tests(command, &recipes).is_some();
    assert!(tests("run: just s"), "an alias, a `test` name");
    assert!(tests("run: just test-later"), "an alias, a `test` name");
    assert!(tests("run: just bench"), "a recipe that depends on a test recipe with arguments");
    assert!(!tests("run: just f"), "nothing that runs no tests");
    assert!(!tests("run: just fmt"), "nothing that runs no tests");
}

// Goal: a justfile that brings in recipes from another file, by `import` or `mod`, with or
// without `?`, fails the reader with a message that says so, since a test recipe there would
// go unseen.
#[test]
fn a_justfile_that_imports_recipes_fails_the_reader() {
    let failure = |line: &str| {
        let justfile = format!("{line}\ntest:\n    cargo test\n");
        let failed = panic::catch_unwind(|| test_recipes(&justfile));
        let message = failed.expect_err("the reader fails");
        message.downcast_ref::<String>().cloned().unwrap_or_default()
    };
    for line in ["import 'ci.just'", "import? 'ci.just'", "mod tools", "mod? tools"] {
        let text = failure(line);
        assert!(text.contains(&format!("`{line}` brings in recipes from another file")), "{text}");
    }
}

// Goal: a command whose just recipe or cargo subcommand is a GitHub expression fails the reader,
// while an expression among a command's arguments, at the start of a line or in a key's value
// is read as a word; `cargo-nextest` called directly runs the tests, and naming it does not.
#[test]
fn expressions_and_direct_nextest_are_read() {
    let recipes = vec!["check".to_owned()];
    let message = |line: &str| {
        let Err(error) = panic::catch_unwind(|| runs_the_tests(line, &recipes)) else {
            panic!("the reader fails on `{line}`");
        };
        error.downcast_ref::<String>().cloned().unwrap_or_default()
    };
    let hidden = [
        "run: just ${{ matrix.recipe }}",
        "run: just --quiet check-${{ matrix.kind }}",
        "run: cargo ${{ matrix.command }} --locked",
        "cargo build && cargo +nightly ${{ inputs.run }}",
    ];
    for line in hidden {
        assert!(message(line).contains("through an expression"), "{line}");
    }
    let tests = |line: &str| runs_the_tests(line, &recipes).is_some();
    assert!(tests("run: cargo test --target ${{ matrix.target }}"), "an argument");
    assert!(tests("run: just check ${{ matrix.flags }}"), "a recipe's argument");
    assert!(!tests("if: ${{ a || b }}"), "an expression in a key's value");
    assert!(!tests("${{ runner.temp }}/gamma.out/run.log"), "a block scalar's line");
    assert!(!tests("key: cargo-${{ runner.os }}"), "a value that starts with `cargo`");
    assert!(!tests("target/cargo-${{ runner.os }}/log"), "a path in a block scalar");
    assert!(tests("run: cargo-nextest nextest run --workspace"), "as cargo passes it");
    assert!(tests("run: ~/.cargo/bin/cargo-nextest run"), "by its path");
    assert!(!tests("tools: cargo-nextest"), "named, not run");
    assert!(!tests("run: cargo-nextest nextest list"), "a listing");
}

// Goal: in a step's command, its `run:` line or block, and in an action's command input, any
// word whose file name is partly written as an expression and, without it, starts with `cargo`
// or `just` fails the reader, wherever it stands: after `&&`, `;` or `|` without spaces, after a
// launcher, its options and their values, by a path, with a leading `-` or `@`, or as an
// argument; the same word in a key that runs nothing, such as a cache's `key:` or an `env:`
// value, passes.
#[test]
fn partial_programs_fail_in_commands() {
    let partial = [
        "run: cargo-${{ matrix.tool }} run",
        "run: @just${{ matrix.flavour }} test",
        "run: /usr/local/bin/cargo-${{ matrix.tool }} run",
        "run: ${{ env.CARGO_HOME }}/bin/cargo-${{ matrix.tool }} run",
        "run: env RUST_BACKTRACE=1 cargo-${{ matrix.tool }} run",
        "run: timeout 30m sudo -E cargo-${{ matrix.tool }} run",
        "run: -cargo-${{ matrix.tool }} nextest run",
        "run: sudo -u runner cargo-${{ matrix.tool }} nextest run",
        "run: timeout -s KILL 30m cargo-${{ matrix.tool }} run",
        "run: nohup cargo-${{ matrix.tool }} run",
        "run: echo cargo-${{ matrix.tool }}",
        "run: cargo fmt&&cargo-${{ matrix.tool }} run",
        "run: cargo fmt;cargo-${{ matrix.tool }} run",
        "run: cargo fmt|cargo-${{ matrix.tool }} run",
    ];
    for line in partial {
        let Err(error) = panic::catch_unwind(|| assert_no_partial_program(line)) else {
            panic!("the reader fails on `{line}`");
        };
        let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(text.contains("partly through an expression"), "{text}");
    }
    let job = |step: &str| format!("name: x\njobs:\n  a:\n    steps:\n{step}");
    let block =
        job("      - run: |\n          echo start\n          cargo-${{ matrix.tool }} run\n");
    let input =
        job("      - uses: o/a@v1\n        with:\n          args: just-${{ matrix.v }} test\n");
    for workflow in [block, input] {
        let Err(error) = panic::catch_unwind(|| test_jobs(&workflow)) else {
            panic!("the reader fails on `{workflow}`");
        };
        let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(text.contains("partly through an expression"), "{text}");
    }
    let keys = job(concat!(
        "      - uses: actions/cache@v4\n        with:\n          key: cargo-${{ runner.os }}\n",
        "      - run: cargo build\n        env:\n          TOOL: cargo-${{ matrix.tool }}\n",
    ));
    assert!(test_jobs(&keys).is_empty(), "keys that run nothing");
}

// Goal: in a step that uses an action, an input that runs cargo's tests counts as a test run,
// and an input that carries a command, or a line of its block scalar, that names `test` or
// `nextest` without a command the reader reads fails it; the step's own keys (`uses:`, `id:`,
// `if:`, `env:`) and inputs that carry no command (`path:`, `tool:`, `tools:`, `cache:`) pass.
#[test]
fn action_inputs_are_read() {
    let step = |inputs: &str| {
        format!("name: x\njobs:\n  a:\n    steps:\n      - uses: o/a@v1\n        with:\n{inputs}")
    };
    let counted = test_jobs(&step("          args: cargo test --locked\n"));
    assert_eq!(counted.len(), 1, "an input that runs cargo's tests");
    let script = "          script: |\n            echo start\n            nextest run\n";
    for inputs in ["          command: test\n", "          args: nextest run\n", script] {
        let workflow = step(inputs);
        let Err(error) = panic::catch_unwind(|| test_jobs(&workflow)) else {
            panic!("the reader fails on `{inputs}`");
        };
        let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(text.contains("a command input of the action that a step uses"), "{text}");
    }
    let plain = step("          cache: gate-tests\n          tools: cargo-nextest # tests\n");
    assert!(test_jobs(&plain).is_empty(), "no input that names a test run");
    let keys = concat!(
        "name: x\njobs:\n  a:\n    steps:\n      - uses: ./.github/actions/test\n",
        "        id: test\n        if: ${{ needs.test.result == 'success' }}\n",
        "        with:\n          path: target/nextest/ci/junit.xml\n          tool: nextest\n",
        "        env:\n          command: test\n",
    );
    assert!(test_jobs(keys).is_empty(), "the step's keys and inputs that carry no command");
}

/// The message that `test_jobs` fails with on `workflow`, or fails itself if it passes.
fn test_jobs_failure(workflow: &str) -> String {
    let Err(error) = panic::catch_unwind(|| test_jobs(workflow)) else {
        panic!("the reader fails on `{workflow}`");
    };
    let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(!text.is_empty(), "the reader's failure has a message: {workflow}");
    text
}

// Goal: a step's shell line that starts with `- `, inside its `run: |` block, does not end the
// step: an `if:` after the block, on the step that runs the tests, is rejected.
#[test]
fn a_dash_line_of_a_block_stays_in_its_step() {
    let run = "          just test\n          - an item, not a step\n        if: false\n";
    let workflow = one_job("", "", "|", run);
    let mut found = test_jobs(&workflow);
    assert_eq!(found.len(), 1, "one test job in {workflow}");
    let error = check_test_job(&found.remove(0)).expect_err("the step's `if:` is read");
    assert!(error.contains("skips nothing"), "rejected for its `if:`: {error}");
}

// Goal: a job's `steps` key in another form than a `steps:` line, `steps :`, quoted or a flow
// list, fails the reader, which would read no step of it; a step opened by a bare `-` line is
// read.
#[test]
fn steps_in_another_form_fail_the_reader() {
    let job = |steps: &str| format!("name: x\njobs:\n  a:\n{steps}");
    let forms = [
        "    steps :\n      - run: cargo test\n",
        "    \"steps\":\n      - run: cargo test\n",
        "    steps: [{run: cargo test}]\n",
    ];
    for steps in forms {
        let text = test_jobs_failure(&job(steps));
        assert!(text.contains("writes its `steps` key as"), "{text}");
    }
    let bare = test_jobs(&job("    steps:\n      -\n        run: cargo test\n"));
    assert_eq!(bare.len(), 1, "a step opened by a bare `-`");
}

// Goal: in a step whose `working-directory:` is another workspace, `lints`, cargo's tests fail
// the reader after a `cd` or `pushd` anywhere in the step's command, with `-C` or
// `--manifest-path` in either spelling, or with an expression among their words: each could
// run the root workspace's tests. The same commands in a step of the root workspace count,
// except the one with an expression, which fails there too (`assert_no_expression_argument`).
#[test]
fn cargo_leaving_another_workspace_fails_the_reader() {
    let step = |run: &str, directory: &str| {
        format!("name: x\njobs:\n  a:\n    steps:\n      - working-directory: {directory}\n{run}")
    };
    let leaving = [
        ("        run: cd .. && cargo test\n", "changes the directory"),
        ("        run: |\n          cd ..\n          cargo test\n", "changes the directory"),
        ("        run: pushd ..; cargo nextest run\n", "changes the directory"),
        ("        run: cargo -Z unstable-options -C .. test\n", "with `-C`"),
        ("        run: cargo test --manifest-path ../Cargo.toml\n", "with `-C`"),
        ("        run: cargo test --manifest-path=../Cargo.toml\n", "with `-C`"),
        ("        run: cargo test ${{ matrix.flags }}\n", "with `-C`"),
    ];
    for (run, reason) in leaving {
        let text = test_jobs_failure(&step(run, "lints"));
        assert!(text.contains("another workspace than the root's"), "{text}");
        assert!(text.contains(reason), "{reason}: {text}");
    }
    for (run, _) in leaving.iter().filter(|(run, _)| !run.contains("${{")) {
        assert_eq!(test_jobs(&step(run, ".")).len(), 1, "counted at the root: {run}");
    }
    let expression = test_jobs_failure(&step("        run: cargo test ${{ matrix.flags }}\n", "."));
    assert!(expression.contains("among its words"), "fails at the root too: {expression}");
}

// Goal: a step's command whose program is wholly an expression, alone, quoted, after an
// assignment, after `&&` or on a line of a `run: |` block, fails the reader, and so does any
// expression in an action's command input; an expression that is part of a path, an argument,
// or in an input that carries no command, passes.
#[test]
fn hidden_programs_fail_the_reader() {
    let job = |step: &str| format!("name: x\njobs:\n  a:\n    steps:\n{step}");
    let hidden = [
        "      - run: ${{ matrix.command }}\n",
        "      - run: X=1 \"${{ inputs.tool }}\" run\n",
        "      - run: echo start && ${{ matrix.command }} --locked\n",
        "      - run: |\n          echo start\n          ${{ matrix.command }}\n",
    ];
    for step in hidden {
        let text = test_jobs_failure(&job(step));
        assert!(text.contains("runs a program written wholly as an expression"), "{text}");
    }
    let inputs = [
        "      - uses: o/a@v1\n        with:\n          args: ${{ matrix.args }}\n",
        "      - uses: o/a@v1\n        with:\n          script: |\n            ${{ inputs.s }}\n",
    ];
    for step in inputs {
        let text = test_jobs_failure(&job(step));
        assert!(text.contains("a command input of the action that a step uses"), "{text}");
    }
    let read = concat!(
        "      - run: ${{ runner.temp }}/bin/tool --target ${{ matrix.target }}\n",
        "      - run: echo ${{ matrix.command }}\n",
        "      - uses: o/a@v1\n        with:\n          path: ${{ runner.temp }}/log\n",
    );
    assert!(test_jobs(&job(read)).is_empty(), "expressions that hide no program");
}

// Goal: a `working-directory:` with an expression after its first part counts as the root
// workspace's, as one that starts with an expression does, and a manifest that cannot be read
// for another reason than its absence fails the reader.
#[test]
fn working_directories_with_expressions_or_unreadable_manifests() {
    assert!(in_root_workspace("lints/${{ matrix.dir }}"), "an expression after `lints/`");
    assert!(in_root_workspace("${{ github.workspace }}/lints/${{ matrix.dir }}"), "the same");
    assert!(!in_root_workspace("lints/ui"), "below `lints/`, which has a workspace");
    let failed = panic::catch_unwind(|| in_root_workspace("Cargo.toml"));
    let error = failed.expect_err("a manifest below a file cannot be read");
    let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(text.contains("Cargo.toml/Cargo.toml"), "the error names the manifest: {text}");
}

// Goal: a recipe whose name starts with `test` is a test recipe even when its lines only call a
// script, so a recipe that depends on it is one too.
#[test]
fn a_test_recipe_that_calls_a_script_is_read() {
    let justfile = "test:\n    ./scripts/test.sh\ncheck: test\nfmt:\n    cargo fmt\n";
    assert_eq!(test_recipes(justfile), ["check", "test"], "the test recipes");
}

// Goal: a step's command that runs the tests, through cargo, cargo-nextest, just or a script it
// calls, fails the reader when it holds an expression among its words, in a step of the root
// workspace, on a `run:` line or a line of a `run: |` block; an expression in a command that runs
// no tests, or on another line of the block, passes.
#[test]
fn an_expression_in_a_test_command_fails_the_reader() {
    let job = |step: &str| format!("name: x\njobs:\n  a:\n    steps:\n{step}");
    let failing = [
        "      - run: cargo test ${{ matrix.flags }}\n",
        "      - run: cargo nextest run --workspace --profile ${{ matrix.profile }}\n",
        "      - run: just test ${{ matrix.args }}\n",
        "      - run: cargo-nextest nextest run ${{ matrix.filter }}\n",
        "      - working-directory: .\n        run: cargo test -p${{ matrix.crate }}\n",
        "      - run: |\n          echo start\n          cargo test --workspace ${{ inputs.x }}\n",
        "      - run: cargo test --workspace && echo ${{ github.sha }}\n",
    ];
    for step in failing {
        let text = test_jobs_failure(&job(step));
        assert!(text.contains("runs the tests with an expression"), "{step}: {text}");
    }
    let passing = concat!(
        "      - run: cargo build --target ${{ matrix.target }}\n",
        "      - run: |\n          echo ${{ github.sha }}\n          cargo test --workspace\n",
    );
    assert_eq!(test_jobs(&job(passing)).len(), 1, "the block's test line holds no expression");
}

// Goal: a command whose program is a launcher, by its name or its path, fails the reader when a
// word after it is wholly an expression, after options, values or another launcher; a word
// partly an expression after a launcher, or wholly one after a program that is no launcher,
// passes.
#[test]
fn a_launcher_before_an_expression_fails_the_reader() {
    let hidden = [
        "run: sudo ${{ matrix.command }}",
        "run: sudo -E ${{ matrix.command }} --locked",
        "run: /usr/bin/sudo ${{ matrix.command }}",
        "run: timeout 30m ${{ inputs.tool }}",
        "run: env X=1 nice -n 19 ${{ inputs.tool }} run",
        "run: echo start; bash -c \"${{ inputs.script }}\"",
        "run: X=1 xargs ${{ inputs.tool }} < list",
        "run: eval ${{ matrix.command }}",
        "run: xvfb-run -a ${{ matrix.command }}",
    ];
    for line in hidden {
        let Err(error) = panic::catch_unwind(|| assert_no_hidden_program(line)) else {
            panic!("the reader fails on `{line}`");
        };
        let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(text.contains("after a launcher such as `sudo`"), "{line}: {text}");
    }
    let read = [
        "run: sudo ${{ runner.temp }}/bin/tool",
        "run: echo ${{ matrix.command }}",
        "run: env X=${{ matrix.x }} cargo build",
    ];
    for line in read {
        assert_no_hidden_program(line);
    }
}

// Goal: a script that a step's command calls by a name ending in `.sh` or `.bash`, by a path
// from the repository's root or from the step's `working-directory:`, is read: the step runs the
// tests when a line of the script does, outside a comment, through cargo or a test recipe.
#[test]
fn a_script_that_a_step_calls_is_read() {
    let temporary = env::temp_dir();
    let scratch = Scratch::new(&temporary).expect("a scratch directory");
    let root = scratch.root();
    let write = |relative: &str, text: &str| {
        let path = root.join(relative);
        let parent = path.parent().expect("a script's directory");
        fs::create_dir_all(parent).expect("the script's directory is made");
        fs::write(&path, text).expect("the script is written");
    };
    write("scripts/test.sh", "#!/bin/sh\nset -eu\ncargo test --workspace\n");
    write("scripts/recipe.bash", "#!/bin/bash\n  just test\n");
    write("scripts/comment.sh", "#!/bin/sh\n# cargo test\necho start # cargo test\n");
    write("scripts/build.sh", "#!/bin/sh\ncargo build\n");
    let recipes = vec!["test".to_owned()];
    let runs =
        |line: &str, directory: Option<&str>| script_runs_tests(line, directory, root, &recipes);
    assert!(runs("run: ./scripts/test.sh", None), "by a path from the root");
    assert!(runs("run: bash scripts/recipe.bash --quiet", None), "after bash, a test recipe");
    assert!(runs("run: echo start && scripts/test.sh", None), "after `&&`");
    assert!(runs("run: ../test.sh", Some(" scripts/inner # a comment")), "from the directory");
    assert!(runs("run: ./test.sh", Some(" \"scripts\"")), "from a quoted directory");
    assert!(!runs("run: scripts/comment.sh", None), "only in comments");
    assert!(!runs("run: scripts/build.sh", None), "no test run");
    assert!(!runs("run: cargo test", None), "no script");
}

// Goal: a script that a step calls fails the reader when it cannot be read in the repository: an
// absolute path, a path with an expression, a shell variable or a `~`, a path that leaves the
// repository, a file that is missing, or any script under a `working-directory:` that is not a
// plain relative path. In a workflow, a step that calls a script of the repository that runs no
// tests passes, also from another directory, and is no test job.
#[test]
fn a_script_out_of_reach_fails_the_reader() {
    let job = |step: &str| format!("name: x\njobs:\n  a:\n    steps:\n{step}");
    let unreadable = [
        "      - run: /opt/scripts/test.sh\n",
        "      - run: ${{ github.workspace }}/scripts/test.sh\n",
        "      - run: \"$GITHUB_WORKSPACE/scripts/test.sh\"\n",
        "      - run: ~/test.sh\n",
        "      - run: ../outside/test.sh\n",
        "      - run: bazel/no-such-script.sh --config=ci\n",
        "      - run: |\n          echo start\n          sh bazel/missing.bash\n",
        "      - working-directory: ${{ runner.temp }}/base\n        run: ./test.sh\n",
        "      - working-directory: /tmp\n        run: ./test.sh\n",
    ];
    for step in unreadable {
        let text = test_jobs_failure(&job(step));
        assert!(text.contains("which the reader cannot read in the repository"), "{step}: {text}");
    }
    let missing = test_jobs_failure(&job("      - run: bazel/no-such-script.sh\n"));
    assert!(missing.contains("bazel/no-such-script.sh: "), "the read's error: {missing}");
    let read = concat!(
        "      - run: bazel/check-full.sh --config=ci\n",
        "      - working-directory: lints\n        run: ../bazel/bazel.sh build //...\n",
    );
    assert!(test_jobs(&job(read)).is_empty(), "the scripts are read and run no tests");
}

// Goal: a step's command or an action's command input that runs the tests, through cargo,
// cargo's `t` or just, fails the reader when it holds a shell variable among its words, on a
// `run:` line or a line of a `run: |` block, also after a toolchain option such as
// `"+${nightly}"`, or when a variable whose name is the program's, as `$cargo`, runs them; a
// shell variable in a command that runs no tests, as in main's
// `cargo "+${nightly}" miri test`, or on another line of the block, passes, and `cargo t` runs
// the tests, also in an action's command input.
#[test]
fn a_shell_variable_in_a_test_command_fails_the_reader() {
    let job = |step: &str| format!("name: x\njobs:\n  a:\n    steps:\n{step}");
    let failing = [
        "      - run: cargo test $FLAGS\n",
        "      - run: cargo nextest run --workspace \"$@\"\n",
        "      - run: just test ${ARGS}\n",
        "      - run: cargo t --workspace -p$CRATE\n",
        "      - run: cargo \"+${nightly}\" test --workspace\n",
        "      - run: cargo +$TOOLCHAIN test --workspace\n",
        "      - run: $cargo test --workspace\n",
        "      - run: sudo \"${cargo}\" t\n",
        "      - run: |\n          echo start\n          cargo test --workspace > \"$LOG\"\n",
        "      - uses: o/a@v1\n        with:\n          command: cargo test $FLAGS\n",
    ];
    for step in failing {
        let text = test_jobs_failure(&job(step));
        assert!(text.contains("runs the tests with a shell variable"), "{step}: {text}");
    }
    let passing = concat!(
        "      - run: cargo build --target $TARGET\n",
        "      - run: cargo \"+${nightly}\" miri test --locked\n",
        "      - run: |\n          echo \"$GITHUB_SHA\"\n          cargo t --workspace\n",
    );
    assert_eq!(test_jobs(&job(passing)).len(), 1, "the block's test line holds no variable");
    let input = "      - uses: o/a@v1\n        with:\n          command: cargo t -- test\n";
    assert_eq!(test_jobs(&job(input)).len(), 1, "an input that runs `cargo t` is counted");
}

// Goal: a shell variable, a special parameter such as `$@` or `$?`, or a command substitution
// that stands for cargo's subcommand, for the one after `nextest` or `xtask`, or for a just
// recipe fails the reader, which cannot see whether
// it runs the tests; a command that runs the tests on a line that a `\` continues fails too, in a
// block or a script that a step calls; and a step that calls a script that runs the tests fails
// when it passes the script a shell variable.
#[test]
fn hidden_subcommands_and_continued_lines_fail_the_reader() {
    let job = |step: &str| format!("name: x\njobs:\n  a:\n    steps:\n{step}");
    let hidden = [
        "cargo $FLAGS test",
        "cargo $COMMAND --workspace",
        "cargo nextest $SUB",
        "cargo xtask $SUB",
        "cargo \"$@\"",
        "cargo $(cat flags) test",
        "cargo +$(cat toolchain) $(cat command)",
    ];
    for run in hidden {
        let text = test_jobs_failure(&job(&format!("      - run: {run}\n")));
        assert!(text.contains("names its just recipe or cargo's subcommand"), "{run}: {text}");
    }
    for run in ["just $RECIPE", "just \"$1\"", "just \"$?\""] {
        let recipe = test_jobs_failure(&job(&format!("      - run: {run}\n")));
        assert!(recipe.contains("names its just recipe or cargo's subcommand"), "{run}: {recipe}");
    }
    let continued = "      - run: |\n          cargo test --workspace \\\n            $FLAGS\n";
    let block = test_jobs_failure(&job(continued));
    assert!(block.contains("on a line that a `\\` continues"), "a continued line: {block}");
    let temporary = env::temp_dir();
    let scratch = Scratch::new(&temporary).expect("a scratch directory");
    let root = scratch.root();
    let scripts = root.join("scripts");
    fs::create_dir_all(&scripts).expect("the scripts' directory is made");
    fs::write(scripts.join("test.sh"), "#!/bin/sh\ncargo test --workspace\n")
        .expect("a script that runs the tests is written");
    fs::write(scripts.join("long.sh"), "#!/bin/sh\ncargo test --workspace \\\n  -p base\n")
        .expect("a script with a continued line is written");
    let fails = |step: &str| {
        let workflow = job(step);
        let all = jobs(&workflow);
        let Err(error) =
            panic::catch_unwind(|| all.iter().all(|one| test_lines(one, root).contains(&true)))
        else {
            panic!("the reader fails on `{step}`");
        };
        error.downcast_ref::<String>().cloned().unwrap_or_default()
    };
    let long = fails("      - run: scripts/long.sh\n");
    assert!(long.contains("script `scripts/long.sh`"), "the script is named: {long}");
    assert!(long.contains("on a line that a `\\` continues"), "in a script: {long}");
    let with_variable = fails("      - run: scripts/test.sh $FLAGS\n");
    assert!(with_variable.contains("job `a`"), "the step's job is named: {with_variable}");
    let named = with_variable.contains("runs the tests with a shell variable");
    assert!(named, "a script's: {with_variable}");
}

// Goal: the scripts that a script calls are read in turn, up to `SCRIPT_DEPTH` levels: by a path
// from the step's directory, from the calling script's own directory (each of
// `SCRIPT_DIRECTORIES`) or as a variable's default, which fails on a step's line; a script that
// calls itself is read once; a script past the last level fails, and so do a missing script that a
// script calls and a script's test line that holds a shell variable.
#[test]
fn scripts_that_scripts_call_are_read() {
    let temporary = env::temp_dir();
    let scratch = Scratch::new(&temporary).expect("a scratch directory");
    let root = scratch.root();
    let write = |relative: &str, text: &str| {
        let path = root.join(relative);
        let parent = path.parent().expect("a script's directory");
        fs::create_dir_all(parent).expect("the script's directory is made");
        fs::write(&path, text).expect("the script is written");
    };
    write("scripts/test.sh", "#!/bin/sh\ncargo test --workspace\n");
    write("scripts/build.sh", "#!/bin/sh\ncargo build\n");
    write("scripts/outer.sh", "#!/bin/sh\nset -eu\nscripts/test.sh\n");
    write("scripts/inner/test.bash", "#!/bin/bash\n  just test\n");
    let source = "#!/bin/bash\nrun=\"${RUN:-$(dirname \"${BASH_SOURCE[0]}\")/test.sh}\"\n";
    write("scripts/default.sh", source);
    write("scripts/hop.sh", "#!/bin/sh\n./build.sh\n./test.sh\n");
    write("scripts/loop.sh", "#!/bin/sh\nscripts/loop.sh\nscripts/build.sh\n");
    write("scripts/flags.sh", "#!/bin/sh\ncargo test --workspace $FLAGS\n");
    write("scripts/calls-flags.sh", "#!/bin/sh\nscripts/flags.sh\n");
    write("scripts/calls-missing.sh", "#!/bin/sh\nscripts/missing.sh\n");
    for level in 1..=5 {
        let next = format!("scripts/level{}.sh", level + 1);
        let call = if level == 5 { "cargo test".to_owned() } else { next };
        write(&format!("scripts/level{level}.sh"), &format!("#!/bin/sh\n{call}\n"));
    }
    let recipes = vec!["test".to_owned()];
    let runs =
        |line: &str, directory: Option<&str>| script_runs_tests(line, directory, root, &recipes);
    for spelling in SCRIPT_DIRECTORIES {
        write("scripts/inner/own.sh", &format!("#!/bin/sh\n\"{spelling}/test.bash\"\n"));
        assert!(runs("run: scripts/inner/own.sh", None), "from its own directory: {spelling}");
    }
    assert!(runs("run: scripts/outer.sh", None), "a script that a script calls");
    assert!(runs("run: scripts/default.sh", None), "a variable's default");
    assert!(runs("run: ./hop.sh", Some("scripts")), "from the step's directory");
    assert!(runs("run: scripts/level2.sh", None), "the last level");
    assert!(!runs("run: scripts/loop.sh", None), "a script that calls itself, read once");
    let fails = |line: &str| {
        let Err(error) = panic::catch_unwind(|| runs(line, None)) else {
            panic!("the reader fails on `{line}`");
        };
        error.downcast_ref::<String>().cloned().unwrap_or_default()
    };
    let deep = fails("run: scripts/level1.sh");
    assert!(deep.contains("more than 4 levels of scripts"), "past the last level: {deep}");
    assert!(deep.contains("scripts/level5.sh"), "the script past the last level is named: {deep}");
    let step = fails("run: ${RUN:-scripts/test.sh}");
    assert!(step.contains("cannot read in the repository"), "a default on a step: {step}");
    let missing = fails("run: scripts/calls-missing.sh");
    assert!(missing.contains("cannot read in the repository"), "a missing script: {missing}");
    assert!(missing.contains("scripts/calls-missing.sh: "), "its caller is named: {missing}");
    let variable = fails("run: scripts/calls-flags.sh");
    assert!(variable.contains("script `scripts/flags.sh`"), "the script is named: {variable}");
    assert!(variable.contains("with a shell variable"), "a variable in a test line: {variable}");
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

/// Fails if `text`, the manifest of the composite action `name`, runs the workspace's tests on
/// a line of its own, in a form [`runs_the_tests`] reads, or if its steps fail any check that
/// [`test_lines`] makes of a workflow's steps, such as a program partly or wholly written as an
/// expression or an action's command input that names a test run the reader cannot read. The
/// manifest is read as a job is ([`jobs`]): its lines trimmed, those that are empty or only a
/// comment left out, with the indentation each line had; its steps are its `steps:` list. A
/// `steps` key in another form, such as `steps :` or `steps: [..]`, fails at any indentation,
/// since [`steps_of`] looks for it only at a job's.
fn check_action(name: &str, text: &str, recipes: &[String]) {
    let kept = text.lines().filter(|line| !line.trim().is_empty());
    let (lines, indents): (Vec<String>, Vec<usize>) = kept
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| (line.trim().to_owned(), line.len() - line.trim_start().len()))
        .unzip();
    for line in &lines {
        let runs = runs_the_tests(line, recipes).is_some();
        assert!(!runs, "{name} runs no tests: {line}");
        // An action's `steps` key is indented less than a job's, which [`steps_of`] reads.
        let other_form =
            key_of(line, "steps").is_some() && uncommented(line).trim_end() != "steps:";
        assert!(
            !other_form,
            "{name} writes its `steps` key as `{line}`, which the reader does not read: write \
             `steps:` on a line of its own, with the steps below it"
        );
    }
    let action = Job { key: name.to_owned(), lines, indents };
    let marks = test_lines(&action, &xtask::workspace_root());
    assert!(!marks.contains(&true), "{name} runs no tests, on a line or in a script it calls");
}

// Goal: no composite action's manifest at any depth under `.github/actions/` runs the
// workspace's tests on a line of its own, in a form `runs_the_tests` reads, or has a step that
// fails a check `test_lines` makes of a workflow's steps (`check_action`), so that every test
// run in CI is a line of a workflow's job, where `ci_installs_software_vulkan` checks it: a job
// that ran the tests through `uses:` of such an action would go unchecked. When one is added,
// this fails, and `test_lines` must learn to follow it. A script that a step calls is read
// (`script_runs_tests`).
#[test]
fn tests_run_only_from_workflow_jobs() {
    let recipes = test_recipes(&read("justfile"));
    let manifests = action_manifests();
    assert!(!manifests.is_empty(), "the actions' manifests are read");
    for manifest in &manifests {
        check_action(manifest, &read(manifest), &recipes);
    }
}

// Goal: a composite action's step fails the same checks as a workflow's step: a program partly
// or wholly written as an expression, an input of another action that carries a command and
// names a test run the reader does not read, an expression in such an input, and a `steps` key
// in another form than a `steps:` line; an action whose steps run no tests passes.
#[test]
fn composite_action_steps_are_checked_as_workflow_steps() {
    let recipes = test_recipes(&read("justfile"));
    let action = |step: &str| format!("name: a\nruns:\n  using: composite\n  steps:\n{step}");
    let failing = [
        ("    - run: cargo-${{ inputs.tool }} nextest run\n", "partly through an expression"),
        ("    - run: ${{ inputs.command }}\n", "wholly as an expression"),
        ("    - uses: o/a@v1\n      with:\n        command: nextest run\n", "names `test`"),
        ("    - uses: o/a@v1\n      with:\n        args: ${{ inputs.extra }}\n", "holds an"),
    ];
    let flow = "name: a\nruns:\n  using: composite\n  steps: [{run: echo}]\n";
    let Err(flow_error) = panic::catch_unwind(|| check_action("a", flow, &recipes)) else {
        panic!("the check fails on a flow list of steps");
    };
    let refusal = flow_error.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(refusal.contains("writes its `steps` key as"), "{refusal}");
    for (step, reason) in failing {
        let text = action(step);
        let Err(error) = panic::catch_unwind(|| check_action("a", &text, &recipes)) else {
            panic!("the check fails on `{step}`");
        };
        let message = error.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(message.contains(reason), "{reason}: {message}");
    }
    check_action("a", &action("    - run: echo done\n      shell: bash\n"), &recipes);
}

// Goal: a recipe's header is cut at its first `:` outside quoted strings, so a parameter's
// quoted default that holds `:` or `:=`, in double, single or back quotes or with an escaped
// `"`, leaves the recipe's name and dependencies whole, and so does a `:=` in a dependency's
// argument; a recipe named `set` is a recipe.
#[test]
fn recipe_headers_with_colons_in_strings_are_read() {
    let justfile = concat!(
        "gate arg=\":=\":\n    cargo test\n",
        "link url=\"a:b\" flag=':=': gate\n",
        "tick mark=`echo :=` quote=\"\\\":=\": gate\n",
        "lint mode=\"a:=b\":\n    cargo clippy\n",
        "check: (lint \"a:=b\")\n",
        "verify: (gate \"a:=b\")\n",
        "set target: gate\n",
    );
    let recipes = test_recipes(justfile);
    let expected = ["gate", "link", "set", "tick", "verify"];
    assert_eq!(recipes, expected, "the recipes whose headers hold quoted `:` and `:=`");
}

// Goal: a job that tests mutants is found in the shapes `runs_mutants` matches: a `run:` line,
// a `- run:` line that opens the step, a line of a `run: |` block, `cargo +<toolchain> gamma
// run`, `cargo-gamma gamma run`, a run after a listing on the same line, a job whose key has a
// comment after it, a run (by `cargo` or by `cargo-gamma`) in a subshell, a substitution, a quoted
// `bash -c` or against a redirection, a cargo option with or without a value (`-q`, `-C xtask`,
// `--manifest-path`), `cargo` after a just recipe's `@` or a path, cargo-gamma by its path, and a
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
        "  tests:\n    steps:\n      - run: just test\n",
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

// Goal: no composite action's manifest at any depth under `.github/actions/` and no recipe of
// the justfile runs cargo-gamma on a line of its own, so that such a run in CI is a line of a
// workflow's job, where `mutation_jobs_install_software_vulkan` finds it. A job that ran
// mutants through `uses:` of such an action or through a `just` recipe would not be found: when
// one is added, this fails, and the check must learn to follow it. Known limits, in
// `runs_mutants`: a script that a line calls, and a program that runs a mutation tool itself,
// which no CI job runs.
#[test]
fn mutants_run_only_from_workflow_jobs() {
    let root = xtask::workspace_root();
    let mut files = vec!["justfile".to_owned()];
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
    assert!(files.len() > 1, "the setup action is read: {files:?}");
    for file in &files {
        let text = read(file);
        let lines = text.lines().map(str::trim).filter(|line| !line.starts_with('#'));
        for line in lines {
            assert!(!runs_mutants(line), "{file} runs no mutants: {line}");
        }
    }
}

// Goal: the check accepts a job that installs the driver before its tests, with or without the
// cargo path's `if:` (ADR-20261204-1907), and rejects the same job with another `if:` at the
// job's level, the cargo path's `if:` on a step, an `if:` on the install step or on the test
// step after its `run:`, or with `continue-on-error:` on any step or on the job: each would
// let the tests be skipped or fail while the job passes. Both keys are rejected also after `-`
// and more than one space, quoted with either quote, and with a space before the colon. A step
// written as a flow mapping, whose keys the check does not read, is rejected too, but a matrix's
// `include:` entry written so is not.
#[test]
fn a_skipped_or_failing_test_step_is_rejected() {
    let job = |head: &str, install: &str, test: &str| {
        let workflow = one_job(head, install, "just test", test);
        let mut found = test_jobs(&workflow);
        assert_eq!(found.len(), 1, "one test job in {workflow}");
        check_test_job(&found.remove(0))
    };
    assert_eq!(job("", "", ""), Ok(()), "a job that installs first and skips nothing passes");
    let matrix = "    strategy:\n      matrix:\n        include:\n          - {os: a}\n";
    assert_eq!(job(matrix, "", ""), Ok(()), "a job with a flow-mapping matrix entry passes");
    let cargo_path = format!("    {CARGO_PATH_IF}\n");
    assert_eq!(job(&cargo_path, "", ""), Ok(()), "a job on the cargo path passes");
    let fork_only = cargo_path.replace("vars.NAMI_BAZEL_RUNNER == '' || ", "");
    let step_cargo_path = format!("        {CARGO_PATH_IF}\n");
    let skipped = [
        ("    if: false\n", "", "", "skips nothing"),
        (fork_only.as_str(), "", "", "skips nothing"),
        ("", step_cargo_path.as_str(), "", "skips nothing"),
        ("", "        if: false\n", "", "skips nothing"),
        ("", "", "        if: false\n", "skips nothing"),
        ("", "", "        continue-on-error: true\n", "continue-on-error"),
        ("", "        continue-on-error: true\n", "", "continue-on-error"),
        ("    continue-on-error: true\n", "", "", "continue-on-error"),
        ("    \"if\": false\n", "", "", "skips nothing"),
        ("    if : false\n", "", "", "skips nothing"),
        ("", "        'if': false\n", "", "skips nothing"),
        ("", "", "        \"if\": false\n", "skips nothing"),
        ("", "", "        'if': false\n", "skips nothing"),
        ("", "", "        if : false\n", "skips nothing"),
        ("", "", "      -   if: false\n          run: just test\n", "skips nothing"),
        ("", "", "      - {if: false, run: just test}\n", "flow mapping"),
        ("", "", "        \"continue-on-error\": true\n", "continue-on-error"),
        ("    'continue-on-error' : true\n", "", "", "continue-on-error"),
        (
            "",
            "",
            "      -   continue-on-error: true\n          run: just test\n",
            "continue-on-error",
        ),
    ];
    for (head, install, test, reason) in skipped {
        let Err(error) = job(head, install, test) else {
            panic!("rejected: job {head:?}, install step {install:?}, test step {test:?}");
        };
        assert!(error.contains(reason), "rejected for {reason:?}: {error}");
    }
}

// Goal: the check rejects a test job that checks for the driver after dpkg's finish, checks for
// the loader after it, finishes dpkg after the download, downloads after the install, or runs
// its tests before the install step, each with the error that names the order. Each case breaks
// one ordering and keeps the others.
#[test]
fn an_install_out_of_order_is_rejected() {
    let job = |steps: &[&str]| {
        let workflow = format!(
            "name: x\njobs:\n  tests:\n    runs-on: ubuntu-latest\n    steps:\n{}",
            steps.concat()
        );
        let mut found = test_jobs(&workflow);
        assert_eq!(found.len(), 1, "one test job in {workflow}");
        check_test_job(&found.remove(0))
    };
    let lines: Vec<&str> = MESA.split_inclusive('\n').collect();
    let [driver_check, driver_install, loader, configure, download, install] = lines.as_slice()
    else {
        panic!("`MESA` has six lines: {lines:?}");
    };
    let driver = format!("{driver_check}{driver_install}");
    let mesa = |parts: &[&str]| format!("      - name: m\n        run: |\n{}", parts.concat());
    let test = "      - name: t\n        run: just test\n";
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
    let tests = test_jobs(&workflow("just test"));
    assert_eq!(tests.len(), 1, "one test job");
    let mutants = mutation_jobs(&workflow("cargo gamma run --shard-count 2"));
    assert_eq!(mutants.len(), 1, "one mutation job");
    let outcomes = [check_test_job(&tests[0]), mutant_check(&mutants[0])];
    for outcome in outcomes {
        let error = outcome.expect_err("a failing step is rejected");
        assert!(error.contains("step `continue-on-error:`"), "rejected for its step: {error}");
    }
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

/// The jobs of `workflow` that run the workspace's tests.
fn test_jobs(workflow: &str) -> Vec<Job> {
    jobs(workflow)
        .into_iter()
        .filter(|job| test_lines(job, &xtask::workspace_root()).contains(&true))
        .collect()
}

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

/// For each line of `job`, whether it runs the workspace's tests. Only lines of the job's steps
/// run them. Cargo without `--workspace` or `--all` runs the tests of the workspace its step's
/// `working-directory:` is in (`in_root_workspace`), such as `lints/`'s own. A step that uses
/// an action has its inputs read as commands too, so `args: cargo test` counts; an input that
/// carries a command ([`action_inputs`], [`COMMAND_INPUTS`]) and names `test` or `nextest` but
/// runs no command that [`runs_the_tests`] reads, such as `command: test`, fails, since the
/// action may run the tests where the reader cannot see. A line of the step's command
/// ([`run_lines`]) or of such an input fails too when a word names cargo or just partly through
/// an expression ([`assert_no_partial_program`]), or when a command's program is wholly one
/// ([`assert_no_hidden_program`]) or such an input holds one ([`assert_no_expression_input`]).
/// A line of the step's command also runs the tests when a script that it calls runs them
/// ([`script_runs_tests`]), read below `root`, and a line of it that runs the tests fails when
/// it holds an expression ([`assert_no_expression_argument`]); a line of it or of such an input
/// that runs the tests fails when it holds a shell variable ([`assert_no_variable_argument`]) or
/// a `\` continues it ([`assert_not_continued`]). Cargo's tests in a step of another workspace
/// fail when the step's commands change the directory or the command could name another workspace
/// ([`assert_stays_in_workspace`]).
fn test_lines(job: &Job, root: &Path) -> Vec<bool> {
    let recipes = test_recipes(&read("justfile"));
    let mut lines = vec![false; job.lines.len()];
    for step in steps_of(job) {
        let text = job.lines.get(step.clone()).expect("a step's lines are the job's");
        let indents = job.indents.get(step.clone()).expect("a step's indents are the job's");
        let directory = working_directory(&job.key, text, indents);
        let in_root = directory.is_none_or(in_root_workspace);
        let inputs = action_inputs(text, indents);
        let carrying = inputs
            .iter()
            .map(|input| input.as_ref().is_some_and(|key| COMMAND_INPUTS.contains(&key.as_str())));
        let runs = run_lines(text, indents);
        let commands: Vec<(bool, bool)> = carrying.zip(runs).collect();
        let marks = lines.get_mut(step).expect("the same lines");
        let mut commanding = text.iter().zip(&commands);
        let moving = commanding
            .find(|(line, (carries, run))| (*carries || *run) && changes_directory(line))
            .map(|(line, _)| line.as_str());
        for ((mark, line), &(carries, run)) in marks.iter_mut().zip(text).zip(&commands) {
            let read = runs_the_tests(line, &recipes);
            let script = run && script_runs_tests(line, directory, root, &recipes);
            let runner = read.or(script.then_some(Runner::Workspace));
            if run || carries {
                assert_no_partial_program(line);
            }
            if run {
                assert_no_hidden_program(line);
            }
            if carries {
                assert_no_expression_input(line);
            }
            if matches!(runner, Some(Runner::Cargo)) && !in_root {
                assert_stays_in_workspace(&job.key, line, moving);
            }
            if (run || carries) && runner.is_some() {
                assert_no_variable_argument(&format!("job `{}`", job.key), line);
                assert_not_continued(&format!("job `{}`", job.key), line);
            }
            if run && runner.is_some() {
                assert_no_expression_argument(&job.key, line);
            }
            let unread = carries && runner.is_none() && names_tests(line);
            assert!(
                !unread,
                "job `{}`: `{line}`, a command input of the action that a step uses, names \
                 `test` or `nextest` but runs no test command that the reader reads, so the \
                 action may run the tests unseen: run them in a `run:` step, or teach \
                 `test_lines` to read the action",
                job.key
            );
            *mark = match runner {
                Some(Runner::Just | Runner::Workspace) => true,
                Some(Runner::Cargo) => in_root,
                None => false,
            };
        }
    }
    lines
}

/// The value of the `working-directory:` key of a step of job `key`, `text` with its `indents`,
/// if it has one: a line at the step's own keys, below its `-` or after it. A step with two
/// fails.
fn working_directory<'step>(
    key: &str,
    text: &'step [String],
    indents: &[usize],
) -> Option<&'step str> {
    let dash = *indents.first().expect("a step has a first line");
    let keys = text.iter().zip(indents).filter(|(_, indent)| **indent <= dash + 2);
    let mut values = keys.filter_map(|(line, _)| {
        line.strip_prefix("- ").unwrap_or(line).strip_prefix("working-directory:")
    });
    let value = values.next();
    assert!(values.next().is_none(), "job `{key}`: a step has one `working-directory:`");
    value
}

/// The inputs of an action that carry a command, by key: a line of such an input that names
/// `test` or `nextest` must run the tests in a form the reader reads ([`test_lines`]). Other
/// inputs, such as an install's `tool:` or an upload's `path:`, name no run.
const COMMAND_INPUTS: [&str; 7] =
    ["args", "arguments", "cmd", "command", "commands", "run", "script"];

/// For each line of a step, `text` with its `indents`, whether it is the step's command: its
/// `run:` line, or a line below it indented deeper than the key `run`, of its block scalar.
fn run_lines(text: &[String], indents: &[usize]) -> Vec<bool> {
    let mut run: Option<usize> = None;
    let mut marks = Vec::new();
    for (line, &indent) in text.iter().zip(indents) {
        let inside = run.is_some_and(|key| indent > key);
        if !inside {
            let item = line.strip_prefix("- ");
            let key = if item.is_some() { indent + 2 } else { indent };
            run = item.unwrap_or(line).starts_with("run:").then_some(key);
        }
        marks.push(inside || run.is_some());
    }
    assert_eq!(marks.len(), text.len(), "a mark for each line");
    marks
}

/// For each line of a step, `text` with its `indents`, the key of the action's input that it
/// belongs to, or `None`: a step that uses an action (`uses:`) has its inputs below its `with:`
/// key, indented deeper, each a `key: value` line with the lines of its block scalar below it.
fn action_inputs(text: &[String], indents: &[usize]) -> Vec<Option<String>> {
    fn bare(line: &str) -> &str {
        uncommented(line.strip_prefix("- ").unwrap_or(line)).trim_end()
    }
    let uses_action = text.iter().any(|line| bare(line).starts_with("uses:"));
    let mut with: Option<usize> = None;
    let mut input: Option<(usize, String)> = None;
    let mut keys = Vec::new();
    for (line, &indent) in text.iter().zip(indents) {
        if with.is_some_and(|outer| indent <= outer) {
            with = None;
            input = None;
        }
        if with.is_some() && input.as_ref().is_none_or(|(inner, _)| indent <= *inner) {
            let key = bare(line).split_once(':').map_or(bare(line), |(key, _)| key);
            input = Some((indent, key.trim().to_owned()));
        }
        keys.push(input.as_ref().map(|(_, key)| key.clone()));
        if uses_action && bare(line) == "with:" {
            with = Some(indent);
        }
    }
    assert_eq!(keys.len(), text.len(), "a key or none for each line");
    keys
}

/// True if `line`, a job's trimmed line read as a command ([`command`]), holds the word `test`
/// or `nextest` outside its comment, words being split at characters other than letters,
/// digits, `-` and `_`: `command: test` does, `cache: gate-tests` and `tools: cargo-nextest`
/// do not.
fn names_tests(line: &str) -> bool {
    let text = command(line).map_or("", uncommented);
    let mut words = text.split(|letter: char| !letter.is_alphanumeric() && !"-_".contains(letter));
    let named = words.any(|word| matches!(word, "test" | "nextest"));
    assert!(!named || !text.is_empty(), "a word comes from the command's text");
    named
}

/// `text` up to its comment: none if it starts with `#`, else the part before a ` #`.
fn uncommented(text: &str) -> &str {
    if text.trim_start().starts_with('#') {
        return "";
    }
    text.split_once(" #").map_or(text, |(before, _)| before)
}

/// Whether cargo run in `directory`, a step's `working-directory:` value, works on the root
/// workspace. The value loses its comment, its quotes, its spaces and a leading
/// `${{ github.workspace }}` in any letter case, and is read from the repository's root, `.` and
/// `..` resolved by name. Its directory is in the root workspace unless it or a directory above
/// it below the root has a `Cargo.toml` with a `[workspace]` table of its own, as `lints/` has.
/// So `.`, `'./'`, `apps/taskui` and `lints/..` are in the root workspace, and `lints/ui` is
/// not. A directory this cannot read in the repository, such as one with an expression anywhere
/// (`lints/${{ matrix.dir }}`) or an absolute path, counts as the root workspace's: the check
/// then asks its job for the install too, which shows. A manifest that is missing is none, and
/// any other error reading one, such as `Cargo.toml/` as a part, fails. Known limit: `..` is
/// resolved by name, so a symbolic link below `lints/` could make `lints/<link>/..`, which reads as
/// `lints/`, another directory.
fn in_root_workspace(directory: &str) -> bool {
    const WORKSPACE: &str = "${{github.workspace}}";
    let unquoted = uncommented(directory).trim().trim_matches(['"', '\'']);
    let compact: String = unquoted.chars().filter(|character| !character.is_whitespace()).collect();
    let head = compact.get(..WORKSPACE.len());
    let relative = if head.is_some_and(|prefix| prefix.eq_ignore_ascii_case(WORKSPACE)) {
        compact.get(WORKSPACE.len()..).expect("the rest after the workspace's path")
    } else if compact.starts_with(['$', '/']) {
        return true;
    } else {
        compact.as_str()
    };
    // An expression further on, as in `lints/${{ matrix.dir }}`, could name any directory.
    if relative.contains(['$', '{']) {
        return true;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => parts.truncate(parts.len().saturating_sub(1)),
            name => parts.push(name),
        }
    }
    let mut path = xtask::workspace_root();
    for part in parts {
        path.push(part);
        // A directory without a manifest, or none at all, has no workspace of its own; any
        // other error, such as a part that is a file, fails.
        let file = path.join("Cargo.toml");
        let manifest = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("{}: {error}", file.display()),
        };
        if manifest.lines().any(|line| line.trim() == "[workspace]") {
            return false;
        }
    }
    true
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

/// The one `if:` that a test job may have at the job's level: the cargo path's, which runs it
/// unless `NAMI_BAZEL_RUNNER` switches the run to the Bazel path or, on a push to `main`, to
/// neither (ADR-20261204-1907, ADR-20261205-0356). It is
/// `if: ` and then `ci_gate_recipes`'s `CARGO_PATH_IF`, which test checks that `gate` then
/// requires the Bazel path to pass instead.
const CARGO_PATH_IF: &str = "if: ${{ vars.NAMI_BAZEL_RUNNER == '' \
                             || (github.event_name != 'pull_request' \
                             && github.event_name != 'merge_group' \
                             && github.event_name != 'push') \
                             || github.event.pull_request.head.repo.fork == true }}";

/// Whether `job`, a test job, passes [`check_vulkan`] and also has no `continue-on-error:` at
/// the job's level, which would let its tests fail while the job passes. A job-level
/// [`CARGO_PATH_IF`] line is left out before the check; any other `if:` still fails it.
fn check_test_job(job: &Job) -> Result<(), String> {
    let switch = |line: &String, indent: usize| indent == 4 && line == CARGO_PATH_IF;
    let (lines, indents): (Vec<String>, Vec<usize>) = job
        .lines
        .iter()
        .zip(&job.indents)
        .filter(|(line, indent)| !switch(line, **indent))
        .map(|(line, indent)| (line.clone(), *indent))
        .unzip();
    let unswitched = Job { key: job.key.clone(), lines, indents };
    check_vulkan(&unswitched, &test_lines(&unswitched, &xtask::workspace_root()))?;
    if at_job_level(&unswitched, "continue-on-error") {
        return Err(format!("job `{}` has no job-level `continue-on-error:`", job.key));
    }
    Ok(())
}

/// Whether `job` finishes an interrupted dpkg, downloads Mesa's driver and the loader when they
/// are missing, and installs the downloaded packages ([`INSTALL`]) before its first line that
/// runs, as `running` marks each line, and has no `continue-on-error:` on any step and no `if:` at
/// the job's level, on a step before that line, on that line's step, or on any later step with a
/// line that runs, each key in any spelling [`key_of`] reads, and has no step written as a flow
/// mapping, whose keys are not read. The error says what is wrong.
///
/// A `continue-on-error:` at the job's level is left to the caller: no job that tests mutants
/// may have one (`mutation_jobs_install_software_vulkan`), and no test job
/// ([`check_test_job`]).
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

/// What runs a step's tests: a recipe of the root justfile, which runs at the root wherever the
/// step is; cargo with `--workspace` or `--all`; or cargo without them, which runs the tests of
/// the workspace that the step's directory is in.
enum Runner {
    Just,
    Workspace,
    Cargo,
}

/// What runs the tests on `line`, a job's trimmed line, if it runs them in one of the shapes
/// `ci.yml` uses: `run: <command>`, `- run: <command>`, or a line of a `run: |` block
/// ([`command`]). The command is split into commands at `&`, `|` and `;`, and each into words
/// at whitespace, quotes, brackets, braces, backquotes, `$` and redirections. A command runs the
/// tests through `just` followed by a recipe of `recipes` ([`test_recipes`]) or by any word that
/// starts with `test`, or through `cargo` followed by `test`, `nextest run` or `xtask test`,
/// with cargo's own options between them, such as `+<toolchain>`, `-q` or `-C <dir>`, or through
/// `cargo-nextest` called directly, followed by `run` or by `nextest run`. A GitHub expression,
/// `${{ .. }}`, is one word ([`without_expressions`]), and so is a shell variable or a command
/// substitution ([`without_variables`]); a command whose just recipe or cargo subcommand is one
/// fails the reader, since its value cannot be read ([`assert_readable`]). The command is also
/// read with each `$` as a split between words, so that `$cargo test`, a variable whose name is
/// the program's, counts as a test run, which [`assert_no_variable_argument`] then fails. A
/// program partly written as one, such as `cargo-${{ matrix.tool }}`, is failed by
/// [`test_lines`] instead, which knows which lines are commands ([`assert_no_partial_program`]).
/// An expression as a line's first word is not checked: a block scalar of an action's input,
/// such as `${{ runner.temp }}/gamma.out/run.log`, starts so, and is no command. `just` and `cargo`
/// may be called by a path or with a prefix such as a recipe's `@` ([`calls`]). `cargo xtask test`
/// runs the root workspace's tests wherever it runs, and so does cargo's with the word `--all`, or
/// the text `--workspace` anywhere in the line's command. A step's `name:` runs
/// nothing. The root `Cargo.toml` is a virtual manifest with no `default-members`, so cargo's
/// tests at the root are every member's, with or without `--workspace`.
///
/// Known limit: other spellings are not matched, and a job that uses only them is not checked
/// at all, such as `cargo` split from `test` by a trailing `\`, an alias of `test` that a
/// `.cargo/config.toml` sets (cargo's own `cargo t` is read), and a word split on purpose by a
/// quote (`c"argo" test`); the module's doc names more. Such a job still fails when it runs
/// taskui's renders on a runner without a Vulkan driver, so a missing install shows as a red run;
/// what goes unchecked for it is an `if:` or `continue-on-error:` that hides its tests. Some
/// commands are counted that run fewer tests or none of the workspace's: cargo narrowed by `-p`,
/// `--manifest-path` or `-C <dir>` (nightly's), `--workspace` in `lints/`, cargo after a `cd`
/// in the script (`--manifest-path`, `-C` and `cd` in a step of the root workspace: in
/// another's, [`assert_stays_in_workspace`] fails them), under a `working-directory:` set by
/// `defaults:` instead of the step, or in a shell comment. The check
/// then asks such a job for the install too, a failure that shows and is fixed in the workflow.
fn runs_the_tests(line: &str, recipes: &[String]) -> Option<Runner> {
    let written = without_expressions(command(line)?);
    let marked = without_variables(&written);
    assert!(written.contains('$') || marked == written, "only a `$` changes the reading");
    assert_readable(line, &command_words(&written));
    assert_readable(line, &command_words(&marked));
    test_runner(&marked, recipes).or_else(|| test_runner(&written, recipes))
}

/// How `command`, a line's command after [`without_expressions`] and perhaps
/// [`without_variables`], runs the tests with `recipes`, if it does ([`runs_the_tests`]).
fn test_runner(command: &str, recipes: &[String]) -> Option<Runner> {
    let commands = command_words(command);
    assert!(recipes.iter().all(|recipe| !recipe.is_empty()), "each test recipe has a name");
    let after = called_after;
    let subcommand = |called: &Vec<String>| cargo_subcommand(called);
    let just = commands.iter().any(|words| {
        let recipe = |word: &String| word.starts_with("test") || recipes.contains(word);
        after(words, "just").iter().flatten().any(recipe)
    });
    if just {
        return Some(Runner::Just);
    }
    let calls_with = |runs: fn(&[String]) -> bool| {
        commands
            .iter()
            .any(|words| after(words, "cargo").iter().any(|called| runs(&subcommand(called))))
    };
    let xtask = calls_with(
        |words| matches!(words, [first, second] if first == "xtask" && second == "test"),
    );
    let cargo = calls_with(|words| match words {
        // `t` is cargo's own alias of `test`.
        [first, ..] if first == "test" || first == "t" => true,
        [first, second] => first == "nextest" && second == "run",
        _ => false,
    });
    // `cargo-nextest` called directly takes `nextest` first, as cargo passes it.
    let nextest = commands.iter().any(|words| {
        after(words, "cargo-nextest").iter().any(|called| {
            let mut rest = called.iter().skip_while(|word| word.as_str() == "nextest");
            rest.next().is_some_and(|word| word == "run")
        })
    });
    if !cargo && !xtask && !nextest {
        return None;
    }
    let all = commands.iter().flatten().any(|word| word == "--all");
    let workspace = xtask || all || command.contains("--workspace");
    Some(if workspace { Runner::Workspace } else { Runner::Cargo })
}

/// The words after each word of `words`, a command's, that calls `program` ([`calls`]): one list
/// for each such word.
fn called_after(words: &[String], program: &str) -> Vec<Vec<String>> {
    let calling = words.iter().enumerate().filter(|(_, word)| calls(word, program));
    let lists: Vec<Vec<String>> = calling
        .map(|(position, _)| words.get(position + 1..).unwrap_or_default().to_vec())
        .collect();
    assert!(lists.len() <= words.len(), "a list for each word at most");
    lists
}

/// The first two words of cargo's subcommand and its arguments in `called`, the words after
/// `cargo`: cargo's own options before the subcommand are skipped, with the values of those that
/// take one.
fn cargo_subcommand(called: &[String]) -> Vec<String> {
    const VALUED: [&str; 5] = ["-C", "-Z", "--color", "--config", "--explain"];
    let mut rest = called;
    for _ in 0..called.len() {
        rest = match rest {
            [option, _, tail @ ..] if VALUED.contains(&option.as_str()) => tail,
            [option, tail @ ..] if option.starts_with(['-', '+']) => tail,
            _ => break,
        };
    }
    assert!(rest.len() <= called.len(), "the subcommand is among the words");
    rest.iter().take(2).cloned().collect()
}

/// Fails if one of `commands`, the words of `line`'s commands after [`without_expressions`]
/// and [`without_variables`], has its just recipe or cargo's subcommand written as an
/// expression or a shell variable, as in `just $RECIPE`, `cargo $FLAGS test` or
/// `cargo nextest $SUB`: the reader cannot see their values. Cargo's subcommand is its first
/// word, or its second after `nextest` or `xtask`. A toolchain option such as
/// `"+${nightly}"` stays an option ([`cargo_subcommand`]).
fn assert_readable(line: &str, commands: &[Vec<String>]) {
    let hidden = |word: Option<&String>| {
        word.is_some_and(|text| text.contains(EXPRESSION) || text.contains(VARIABLE))
    };
    let hides_subcommand = |words: &[String]| {
        let first = words.first();
        let nested = first.is_some_and(|word| word == "nextest" || word == "xtask");
        hidden(first) || (nested && hidden(words.get(1)))
    };
    let unread = commands.iter().find(|words| {
        let recipe = called_after(words, "just")
            .iter()
            .any(|called| hidden(called.iter().find(|word| !word.starts_with('-'))));
        let cargo = called_after(words, "cargo")
            .iter()
            .any(|called| hides_subcommand(&cargo_subcommand(called)));
        recipe || cargo
    });
    assert!(
        unread.is_none(),
        "`{line}` names its just recipe or cargo's subcommand through an expression, \
         `${{{{ .. }}}}`, or a shell variable, `$..`, whose value the reader cannot see: write \
         the command out, or teach `runs_the_tests` to read the values"
    );
}

/// Fails if `line`, a step's command or a line of an action's command input ([`test_lines`]),
/// has a word partly written as a GitHub expression whose file name, without the expression,
/// starts with `cargo` or `just`, as `cargo-${{ matrix.tool }}`: the reader cannot see which
/// program it names. The file name is the word's last path component without its leading
/// characters other than letters and digits, such as `-` or `@`, so
/// `/usr/local/bin/cargo-${{ matrix.tool }}` fails too. The line is cut into words as
/// [`runs_the_tests`] cuts it ([`command_words`]), so `cargo fmt&&cargo-${{ matrix.tool }}`
/// fails as well. Every word of the line is read, not only the program's, so that no launcher
/// or option has to be told apart from it: an argument such as `echo cargo-${{ matrix.tool }}`
/// fails as well, which errs on the strict side.
fn assert_no_partial_program(line: &str) {
    let written = without_expressions(command(line).unwrap_or_default());
    let commands = command_words(&written);
    let partial = commands.iter().flatten().find(|word| {
        let file = word.rsplit('/').next().unwrap_or(word);
        let bare = file.replace(EXPRESSION, "");
        let name = bare.trim_start_matches(|letter: char| !letter.is_alphanumeric());
        file.contains(EXPRESSION) && (name.starts_with("cargo") || name.starts_with("just"))
    });
    assert!(
        partial.is_none(),
        "`{line}` names cargo or just partly through an expression, `${{{{ .. }}}}`, whose \
         value the reader cannot see: write the program's name out"
    );
}

/// Fails if `line`, a line of an action's command input ([`test_lines`]), holds a GitHub
/// expression, as in `args: ${{ matrix.args }}`: the reader cannot see its value, which could be
/// a test run.
fn assert_no_expression_input(line: &str) {
    let written = without_expressions(command(line).unwrap_or_default());
    assert!(
        !written.contains(EXPRESSION),
        "`{line}`, a command input of the action that a step uses, holds an expression, \
         `${{{{ .. }}}}`, whose value the reader cannot see, so the action may run the tests \
         unseen: write the input out, or run the command in a `run:` step"
    );
}

/// Fails if `line`, a step's command ([`test_lines`]), runs a program written wholly as GitHub
/// expressions, as in `run: ${{ matrix.command }}` or `X=1 "${{ inputs.tool }}" run`: the reader
/// cannot see which program it is, so it may run the tests unseen. A command's program is its
/// first word that is no assignment (`NAME=value`), and it is wholly expressions when its file
/// name, its last path component, holds one and no letter or digit besides. A command whose
/// program is one of [`LAUNCHERS`], such as `sudo`, fails when any word after it is wholly
/// expressions, as in `sudo ${{ matrix.command }}` or `timeout 30m ${{ inputs.tool }}`: the
/// reader does not tell a launcher's options and their values from the program it runs, so an
/// argument such as `sudo apt-get install ${{ inputs.package }}` fails as well, which errs on the
/// strict side. `${{ runner.temp }}/bin/tool` passes, and so does an expression after a program
/// that is no launcher, such as `echo ${{ matrix.command }}`.
fn assert_no_hidden_program(line: &str) {
    let assignment = |word: &String| {
        word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|letter| letter.is_alphanumeric() || letter == '_')
        })
    };
    let wholly = |word: &String| {
        let file = word.rsplit('/').next().unwrap_or(word);
        let rest = file.replace(EXPRESSION, "");
        file.contains(EXPRESSION) && !rest.contains(char::is_alphanumeric)
    };
    let written = without_expressions(command(line).unwrap_or_default());
    let commands = command_words(&written);
    let hidden = commands.iter().find(|words| {
        let mut rest = words.iter().skip_while(|word| assignment(word));
        let program = rest.next();
        let launches =
            program.is_some_and(|word| LAUNCHERS.iter().any(|launcher| calls(word, launcher)));
        program.is_some_and(wholly) || (launches && rest.any(wholly))
    });
    assert!(
        LAUNCHERS.is_sorted_by(|first, second| first < second),
        "LAUNCHERS is sorted, without repeats"
    );
    assert!(
        hidden.is_none(),
        "`{line}` runs a program written wholly as an expression, `${{{{ .. }}}}`, itself or \
         after a launcher such as `sudo`, whose value the reader cannot see, so it may run the \
         tests unseen: write the program's name out"
    );
}

/// The programs that run another program named among their words ([`assert_no_hidden_program`]).
/// Sorted, without repeats.
const LAUNCHERS: [&str; 24] = [
    "bash", "busybox", "chrt", "command", "doas", "env", "eval", "exec", "flock", "ionice", "nice",
    "nohup", "script", "setsid", "sh", "stdbuf", "strace", "sudo", "taskset", "time", "timeout",
    "unbuffer", "xargs", "xvfb-run",
];

/// Fails if `line`, a step's command that runs the tests ([`test_lines`]), holds a GitHub
/// expression among its words, as in `cargo test ${{ matrix.flags }}` or `just test ${{
/// matrix.args }}`: the reader cannot see its value, which could narrow the run, as `-p base`
/// does, or keep the tests from running, as `--no-run` does. The whole line is read, so an
/// expression in another of its commands fails too, which errs on the strict side.
fn assert_no_expression_argument(key: &str, line: &str) {
    let text = command(line);
    assert!(text.is_some(), "job `{key}`: `{line}` is a command");
    let written = without_expressions(text.unwrap_or_default());
    assert!(
        !written.contains(EXPRESSION),
        "job `{key}`: `{line}` runs the tests with an expression, `${{{{ .. }}}}`, among its \
         words, whose value the reader cannot see, so it may narrow the run or keep the tests \
         from running unseen: write the arguments out, or teach `runs_the_tests` to read the \
         expression's values"
    );
}

/// Fails if `line`, a step's command, a line of an action's command input or a script's line
/// that runs the tests ([`test_lines`], [`script_runs_tests`]) in `place`, such as job `a` or
/// script `test.sh`, holds a shell variable, a `$`, as in `cargo test $FLAGS` or
/// `cargo test "$@"`: the reader cannot see its value, which could narrow the run or keep the
/// tests from running, as an expression's could ([`assert_no_expression_argument`]). The whole line
/// is read, so a `$` in another of its commands, or in a quoted argument, fails too, which errs on
/// the strict side.
fn assert_no_variable_argument(place: &str, line: &str) {
    let text = command(line);
    assert!(text.is_some(), "{place}: `{line}` is a command");
    let written = without_expressions(text.unwrap_or_default());
    assert!(
        !written.contains('$'),
        "{place}: `{line}` runs the tests with a shell variable, `$..`, among its words, whose \
         value the reader cannot see, so it may narrow the run or keep the tests from running \
         unseen: write the arguments out, or teach `runs_the_tests` to read the variable's value"
    );
}

/// Fails if `line`, a line that runs the tests as [`assert_no_variable_argument`] reads it, in
/// `place`, ends in a `\`, before any comment: the reader reads each line on its own, so the
/// words on the lines that continue it, such as `$FLAGS` or `--no-run`, would go unseen.
fn assert_not_continued(place: &str, line: &str) {
    let text = command(line).map_or("", uncommented);
    assert!(!place.is_empty(), "a place names the job or the script of `{line}`");
    assert!(
        !text.trim_end().ends_with('\\'),
        "{place}: `{line}` runs the tests on a line that a `\\` continues, so the reader, which \
         reads each line on its own, cannot see the words on the next: write the command on one \
         line"
    );
}

/// The endings of the file names that [`script_runs_tests`] reads as scripts.
const SCRIPT_ENDINGS: [&str; 2] = [".sh", ".bash"];

/// How many levels of scripts [`script_runs_tests`] reads: the scripts that a step calls are the
/// first level, the scripts that those call the second, and so on. A script that a script of
/// the last level calls, and that is not read already, fails the reader.
const SCRIPT_DEPTH: usize = 4;

/// The spellings of a script's own directory that [`script_calls`] reads in a script.
const SCRIPT_DIRECTORIES: [&str; 4] = [
    "$(dirname \"$0\")",
    "$(dirname \"${0}\")",
    "$(dirname \"$BASH_SOURCE\")",
    "$(dirname \"${BASH_SOURCE[0]}\")",
];

/// The word that stands for a script's own directory, one of [`SCRIPT_DIRECTORIES`], in a
/// script's line that [`script_calls`] rewrote. No script writes it.
const SCRIPT_DIRECTORY: &str = "@script-directory@";

/// A script that a line calls ([`script_calls`]): the line, the directory that the script is
/// read from, if not the root, and the word that names it.
struct ScriptCall {
    caller: String,
    base: Option<String>,
    word: String,
}

/// The scripts that `line`, a step's command or a script's line, calls, with `line` as their
/// caller: each word of its commands ([`command_words`]) whose name ends in one of
/// [`SCRIPT_ENDINGS`], read from `step`, the step's directory, as the shell runs a script from
/// there. In a script, whose directory is `own`, a word loses a leading `NAME:-`, the default of
/// a shell variable `NAME` as in `${BAZEL:-bazel/bazel.sh}`, and each of [`SCRIPT_DIRECTORIES`]
/// followed by a `/` is read as that directory, and the script after it from there; without the
/// `/`, the word keeps [`SCRIPT_DIRECTORY`] and fails to read ([`read_script`]). Outside a
/// script neither is read: `${BAZEL:-bazel/bazel.sh}` comes as the word `BAZEL:-bazel/bazel.sh`,
/// which fails as a missing file, and `"$(dirname "$0")/x.sh"` as the word `/x.sh`, which fails
/// as an absolute path.
fn script_calls(line: &str, own: Option<&str>, step: Option<&str>) -> Vec<ScriptCall> {
    let mut written = without_expressions(command(line).unwrap_or_default());
    for spelling in SCRIPT_DIRECTORIES.iter().filter(|_| own.is_some()) {
        written = written.replace(spelling, SCRIPT_DIRECTORY);
    }
    let commands = command_words(&written);
    let named = |word: &&String| SCRIPT_ENDINGS.iter().any(|ending| word.ends_with(ending));
    let variable = |name: &str| {
        !name.is_empty() && name.chars().all(|letter| letter.is_alphanumeric() || letter == '_')
    };
    let calls: Vec<ScriptCall> = commands
        .iter()
        .flatten()
        .filter(named)
        .map(|word| {
            let defaulted =
                word.split_once(":-").filter(|(name, _)| own.is_some() && variable(name));
            let path = defaulted.map_or(word.as_str(), |(_, value)| value);
            let here = path.strip_prefix(SCRIPT_DIRECTORY).and_then(|rest| rest.strip_prefix('/'));
            let (from, called) = match (own, here) {
                (Some(directory), Some(rest)) => (Some(directory), rest),
                _ => (step, path),
            };
            let base = from.map(str::to_owned);
            ScriptCall { caller: line.to_owned(), base, word: called.to_owned() }
        })
        .collect();
    let relative = own.is_none_or(|directory| !directory.starts_with('/'));
    assert!(relative, "a calling script's directory is relative to the root: {line}");
    calls
}

/// Whether `text`, the script at `path` from the root, runs the tests on a line of its own,
/// outside a comment, in a form [`runs_the_tests`] reads with `recipes`, and the scripts that
/// its lines call, from `step`, the step's directory, or its own ([`script_calls`]). A line that
/// runs the tests fails when it holds a shell variable ([`assert_no_variable_argument`]) or a
/// `\` continues it ([`assert_not_continued`]).
fn read_calls(
    path: &str,
    text: &str,
    step: Option<&str>,
    recipes: &[String],
) -> (bool, Vec<ScriptCall>) {
    assert!(!path.is_empty(), "a script has a path");
    assert!(!path.starts_with('/'), "a script's path is relative to the root: {path}");
    let own = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    let mut runs = false;
    let mut calls = Vec::new();
    for script_line in text.lines().map(|line| uncommented(line.trim())) {
        if runs_the_tests(script_line, recipes).is_some() {
            assert_no_variable_argument(&format!("script `{path}`"), script_line);
            assert_not_continued(&format!("script `{path}`"), script_line);
            runs = true;
        }
        let caller = format!("{path}: {script_line}");
        let called = script_calls(script_line, Some(own), step).into_iter();
        calls.extend(called.map(|call| ScriptCall { caller: caller.clone(), ..call }));
    }
    (runs, calls)
}

/// Whether `line`, a line of a step's command ([`run_lines`]), calls a script that runs the
/// workspace's tests ([`read_calls`]), itself or through the scripts that it calls, up to
/// [`SCRIPT_DEPTH`] levels. A script is a word of the line's commands whose name ends in one of
/// [`SCRIPT_ENDINGS`], such as `bazel/check-full.sh` ([`script_calls`]). It is read from `root`,
/// the repository's, below `directory`, the step's `working-directory:` value if it has one
/// ([`read_script`]): a script that a script calls is read from there too, as the shell runs it
/// from the step's directory, unless it is named from the calling script's own directory, as in
/// `"$(dirname "$0")/bazel.sh"`. A `cd` in a script is not followed: a script named after it
/// is still read from the step's directory, so it fails as missing there, or the reader reads
/// another file of its name (the module's doc). A script is read once, however many scripts call
/// it, and a script that cannot be read so fails. Every such word of a line is read, not only a
/// program's, so a script named as another command's argument or in a trailing shell comment, as
/// in `shellcheck scripts/test.sh` or `cargo build # see build.sh`, is read too, and fails when
/// it is missing, which errs on the strict side. A script by another name, such as
/// `python3 tools/test.py`, is not read: a known limit (the module's doc).
fn script_runs_tests(line: &str, directory: Option<&str>, root: &Path, recipes: &[String]) -> bool {
    assert!(root.is_absolute(), "the repository's root is absolute: {}", root.display());
    assert!(!recipes.is_empty(), "the justfile's test recipes are given");
    let mut level = script_calls(line, None, directory);
    let mut read_paths: Vec<String> = Vec::new();
    let mut runs = false;
    for _ in 0..SCRIPT_DEPTH {
        let mut next = Vec::new();
        for call in &level {
            let (path, text) = read_script(&call.caller, call.base.as_deref(), root, &call.word);
            if !read_paths.contains(&path) {
                let (running, calls) = read_calls(&path, &text, directory, recipes);
                runs |= running;
                next.extend(calls);
                read_paths.push(path);
            }
        }
        level = next;
    }
    let deeper = level.iter().find(|call| {
        let (path, _) = read_script(&call.caller, call.base.as_deref(), root, &call.word);
        !read_paths.contains(&path)
    });
    assert!(
        deeper.is_none(),
        "`{}` calls the script `{}`, more than {SCRIPT_DEPTH} levels of scripts below the step, \
         past what the reader follows, so the tests it runs would go unseen: call fewer levels \
         of scripts, or raise `SCRIPT_DEPTH`",
        deeper.map_or("", |call| call.caller.as_str()),
        deeper.map_or("", |call| call.word.as_str()),
    );
    runs
}

/// The path from `root`, its parts joined by `/`, and the text of the script `word` that `line`
/// calls ([`script_runs_tests`]), read below `root` from `directory`, the step's
/// `working-directory:` value without its comment and quotes or a calling script's own
/// directory, or from `root` when there is none, with `.` and `..` resolved by name. Fails
/// when the script cannot be read there: when `word` or the directory is an absolute path or
/// holds an expression or a `~`, when the directory holds a shell variable, when the path leaves
/// the repository, or when it names no file of the repository that can be read; the message
/// gives the reason, such as the read's error, so a script that is there but unreadable shows as
/// such. A shell variable in `word` is not seen as one: [`command_words`] splits at `$`, so
/// `$ROOT/test.sh` comes as `ROOT/test.sh` and fails as a missing file. Under Bazel, a file is
/// there only if the test's target lists it among its data.
fn read_script(line: &str, directory: Option<&str>, root: &Path, word: &str) -> (String, String) {
    let base = directory.map_or("", |value| uncommented(value).trim().trim_matches(['"', '\'']));
    let plain = |path: &str| !path.starts_with('/') && !path.contains(['$', '{', '}', '@', '~']);
    let mut inside = plain(base) && plain(word);
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(word.split('/')) {
        match part {
            "" | "." => {}
            ".." => inside &= parts.pop().is_some(),
            name => parts.push(name),
        }
    }
    assert!(!word.is_empty(), "`{line}` names a script");
    let path = parts.iter().fold(root.to_path_buf(), |path, part| path.join(part));
    let outcome = if inside {
        fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))
    } else {
        Err("not a plain relative path that stays in the repository".to_owned())
    };
    let text = outcome.unwrap_or_else(|reason| {
        panic!(
            "`{line}` calls the script `{word}`, which the reader cannot read in the repository \
             ({reason}; from the step's `working-directory:` if it has one), so the tests it \
             runs would go unseen: call it by a plain relative path to a file of the repository, \
             and under Bazel list it in the data of the `workflows` test (xtask/BUILD.bazel)"
        )
    });
    (parts.join("/"), text)
}

/// Whether `line`, a step's command or a line of an action's command input, changes the
/// directory of the commands after it: a word of its commands calls `cd` or `pushd`
/// ([`calls`]), wherever it stands, which errs on the strict side.
fn changes_directory(line: &str) -> bool {
    let written = without_expressions(command(line).unwrap_or_default());
    let words = command_words(&written);
    let changes = words.iter().flatten().any(|word| calls(word, "cd") || calls(word, "pushd"));
    let named = written.contains("cd") || written.contains("pushd");
    assert!(!changes || named, "a directory change is written in `{line}`");
    changes
}

/// Fails if `line`, a line of job `key` whose cargo runs the tests of the workspace of its
/// step's `working-directory:`, another workspace than the root's ([`test_lines`]), could run
/// another workspace's tests instead: when `moving`, a command line of its step, changes the
/// directory ([`changes_directory`]), or when a word of the line starts with `-C` or
/// `--manifest-path`, or is partly a GitHub expression, whose value could be either. The reader
/// resolves none of them, so a step in `lints` that runs `cargo test --manifest-path
/// ../Cargo.toml`, which runs the root workspace's tests, would count as running only `lints`' own.
fn assert_stays_in_workspace(key: &str, line: &str, moving: Option<&str>) {
    let written = without_expressions(command(line).unwrap_or_default());
    let commands = command_words(&written);
    let elsewhere = commands.iter().flatten().any(|word| {
        word.starts_with("-C") || word.starts_with("--manifest-path") || word.contains(EXPRESSION)
    });
    assert!(
        moving.is_none(),
        "job `{key}`: `{line}` runs cargo's tests in a step whose `working-directory:` is \
         another workspace than the root's, after `{}` changes the directory, so the reader \
         cannot tell which workspace's tests it runs: run them in a step without a `cd`, or \
         teach `test_lines` to resolve the directory",
        moving.unwrap_or_default()
    );
    assert!(
        !elsewhere,
        "job `{key}`: `{line}` runs cargo's tests in a step whose `working-directory:` is \
         another workspace than the root's, with `-C`, `--manifest-path` or an expression, so \
         the reader cannot tell which workspace's tests it runs: write the command without \
         them, or teach `test_lines` to resolve the directory"
    );
}

/// The words of each command of `command`, a line's command after [`without_expressions`]: it
/// is cut into commands at `&`, `|` and `;`, and each command into words at white space and
/// [`SEPARATORS`]. [`runs_the_tests`] and [`assert_no_partial_program`] both read words so.
fn command_words(command: &str) -> Vec<Vec<String>> {
    let split = |part: &str| -> Vec<String> {
        let words =
            part.split(|letter: char| letter.is_whitespace() || SEPARATORS.contains(&letter));
        words.filter(|word| !word.is_empty()).map(str::to_owned).collect()
    };
    let commands: Vec<Vec<String>> = command.split(['&', '|', ';']).map(split).collect();
    assert!(!commands.is_empty(), "a command's text holds one command at least");
    assert!(commands.iter().flatten().all(|word| !word.is_empty()), "no word is empty");
    commands
}

/// The characters other than white space that split a command into words.
const SEPARATORS: [char; 10] = ['(', ')', '"', '\'', '`', '$', '<', '>', '{', '}'];

/// The word that stands for a GitHub expression, `${{ .. }}`, in a command that
/// [`without_expressions`] rewrote. No command writes it.
const EXPRESSION: &str = "@expression@";

/// `command` with each GitHub expression, `${{ .. }}`, replaced by [`EXPRESSION`], so that the
/// words of a command show where an expression stands. An expression that is not closed runs to
/// the end of the command.
fn without_expressions(command: &str) -> String {
    let mut rest = command;
    let mut written = String::new();
    for _ in 0..=command.len() {
        let Some(start) = rest.find("${{") else {
            break;
        };
        written.push_str(rest.get(..start).expect("the text before the expression"));
        written.push_str(EXPRESSION);
        let inside = rest.get(start + 3..).expect("the text after `${{`");
        rest = inside.find("}}").map_or("", |end| inside.get(end + 2..).unwrap_or_default());
    }
    written.push_str(rest);
    assert!(!written.contains("${{"), "every expression is replaced");
    written
}

/// The word that stands for a shell variable, `$NAME`, `${..}` or one of the shell's special
/// parameters such as `$@` or `$1`, or for a command substitution, `$(..)`, in a command that
/// [`without_variables`] rewrote. No command writes it.
const VARIABLE: &str = "@variable@";

/// `command`, after [`without_expressions`], with each shell variable and command substitution
/// replaced by [`VARIABLE`], so that [`runs_the_tests`] sees where one stands, as in
/// `cargo $FLAGS test` or `cargo $(cat flags) test`, and reads `+${nightly}` as one word, an
/// option. A `${` or `$(` runs to the first `}` or `)` after it, or to the end of the command
/// when there is none, so a nested `$(a $(b))` leaves its last `)`, which splits words. A `$`
/// before anything else, such as a space, stays as it is.
fn without_variables(command: &str) -> String {
    let variable_length = |after: &str| -> usize {
        let mut letters = after.chars();
        match letters.next() {
            Some('{') => Some(after.find('}').map_or(after.len(), |end| end + 1)),
            Some('(') => Some(after.find(')').map_or(after.len(), |end| end + 1)),
            Some(letter) if "@*#?!$-".contains(letter) || letter.is_ascii_digit() => Some(1),
            _ => after.find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_'),
        }
        .unwrap_or(after.len())
    };
    let mut rest = command;
    let mut written = String::new();
    for _ in 0..=command.len() {
        let Some(start) = rest.find('$') else {
            break;
        };
        written.push_str(rest.get(..start).expect("the text before the `$`"));
        let after = rest.get(start + 1..).expect("the text after the `$`");
        let taken = variable_length(after);
        written.push_str(if taken == 0 { "$" } else { VARIABLE });
        rest = after.get(taken..).expect("the text after the variable");
    }
    written.push_str(rest);
    assert!(!written.contains("${"), "every `${{ .. }}` is replaced");
    written
}

/// Whether `word` calls `program`: its last path component, without leading characters that
/// are no letter or digit, such as a just recipe's `@` or `-` or a backslash, is `program`. So
/// `~/.cargo/bin/cargo`, `@cargo` and `\just` call cargo and just.
fn calls(word: &str, program: &str) -> bool {
    let file = word.rsplit('/').next().unwrap_or(word);
    file.trim_start_matches(|letter: char| !letter.is_alphanumeric()) == program
}

/// The names of the recipes that `text`, the part of a recipe's header after its `:`, depends
/// on. A dependency is a word, or a group in parentheses whose first word is the recipe and whose
/// other words are its arguments, as in `check: (test "--locked") tidy`, which depends on `test`
/// and `tidy`. The words come from [`tokens`], so a group is read with or without spaces around
/// its parentheses, and an argument may hold parentheses of its own or a quoted `)`.
fn dependencies(text: &str) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    let mut depth: u32 = 0;
    let mut head = false;
    for token in tokens(text) {
        match token {
            "(" => {
                head = depth == 0;
                depth = depth.checked_add(1).expect("a header's groups nest less than 2^32 deep");
            }
            ")" => {
                depth = depth.checked_sub(1).expect("a `)` closes a group that a `(` opened");
            }
            word => {
                if depth == 0 || head {
                    names.push(word);
                }
                head = false;
            }
        }
    }
    assert_eq!(depth, 0, "every group of the header {text:?} is closed");
    names
}

/// The tokens of `text`, a justfile line's text: each `(` and `)`, and each run of other
/// characters between whitespace and parentheses. A string in `"`, `'` or backquotes is part of
/// its token with any whitespace and parentheses in it; in `"`, `\` escapes the next character.
fn tokens(text: &str) -> Vec<&str> {
    let mut tokens: Vec<&str> = Vec::new();
    let mut start: Option<usize> = None;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, letter) in text.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else {
                escaped = letter == '\\' && open == '"';
                quote = quote.filter(|_| letter != open);
            }
        } else if letter.is_whitespace() || letter == '(' || letter == ')' {
            if let Some(from) = start.take() {
                tokens.push(text.get(from..index).expect("a token ends at a character"));
            }
            if !letter.is_whitespace() {
                tokens.push(text.get(index..=index).expect("a parenthesis is one byte"));
            }
        } else {
            start = start.or(Some(index));
            quote = matches!(letter, '"' | '\'' | '`').then_some(letter);
        }
    }
    if let Some(from) = start {
        tokens.push(text.get(from..).expect("a token starts at a character"));
    }
    assert!(quote.is_none(), "every string of {text:?} is closed");
    tokens
}

/// The name and dependencies of the recipe that the justfile line `header`, at the left margin,
/// uncommented and trimmed, starts, or `None` for a line that starts none: an attribute, a
/// setting or a variable ([`test_recipes`]). An alias depends on its recipe. An `import` or
/// `mod` line fails.
fn recipe_header(header: &str) -> Option<(&str, Vec<&str>)> {
    let keyword = header.split_whitespace().next().unwrap_or_default();
    if keyword == "alias" {
        let alias = header.get(keyword.len()..).expect("the rest after `alias`");
        let (name, target) = alias.split_once(":=").expect("an alias names its recipe");
        return Some((name.trim(), vec![target.trim()]));
    }
    let brings_recipes = matches!(keyword, "import" | "import?" | "mod" | "mod?");
    assert!(
        !brings_recipes,
        "the justfile's `{header}` brings in recipes from another file, but only the root \
         justfile's own recipes are read for the tests they run: teach `test_recipes` to read \
         that file too"
    );
    if header.starts_with('[') {
        return None;
    }
    let Some(colon) = header_colon(header) else {
        assert_eq!(keyword, "set", "the justfile's `{header}` is a setting or has a `:`");
        return None;
    };
    let (head, rest) = header.split_at(colon);
    let needs = rest.strip_prefix(':').expect("the header's `:` starts the rest");
    // A variable, `export` or not, or a setting with a value: its first `:` opens `:=`.
    if needs.starts_with('=') {
        return None;
    }
    let name = head.split_whitespace().next().expect("a recipe has a name");
    Some((name, dependencies(needs)))
}

/// The position of the first `:` of a justfile's `header` that is outside a quoted or
/// backquoted string, which ends a recipe's name and parameters or opens a variable's `:=`: a
/// parameter's quoted default, as in `gate arg=":=":`, holds no such `:`. A `\` in a
/// double-quoted string escapes the character after it.
fn header_colon(header: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (position, letter) in header.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match quote {
            Some('"') if letter == '\\' => escaped = true,
            Some(open) if letter == open => quote = None,
            None if matches!(letter, '"' | '\'' | '`') => quote = Some(letter),
            None if letter == ':' => return Some(position),
            Some(_) | None => {}
        }
    }
    assert!(!escaped || quote.is_some(), "an escape is read only inside a string");
    None
}

/// The recipes of `justfile`, the text of a justfile, that run the workspace's tests: those
/// whose lines run them ([`runs_the_tests`], at the root), those whose name starts with `test`,
/// as [`runs_the_tests`] takes any such recipe to run them, even one that only calls a script
/// (`test: ./scripts/test.sh`), and those that depend on or run such a recipe, as `check`
/// depends on `test`. A recipe's header is a line at the left margin,
/// `<name> [parameters]: <dependencies>` ([`dependencies`]), cut at its first `:` outside quoted
/// strings ([`header_colon`]), so that a parameter's quoted default may hold `:` or `:=`, as in
/// `gate arg=":=":`; its lines are the indented lines below it. An alias,
/// `alias <name> := <recipe>`, depends on its recipe. An attribute line, `[..]`, a setting, such
/// as `set export` or `set shell := [..]`, and a variable, `<name> := <value>` with or without
/// `export` before it, are no recipe, and are skipped. An `import` or `mod` line, which brings in
/// recipes from another file, fails: only the root justfile's own recipes are read.
fn test_recipes(justfile: &str) -> Vec<String> {
    let mut recipes: Vec<(&str, Vec<&str>, Vec<&str>)> = Vec::new();
    for line in justfile.lines() {
        if line.starts_with([' ', '\t']) {
            let recipe = recipes.last_mut().expect("a recipe's lines come after its header");
            recipe.2.push(line.trim());
            continue;
        }
        let header = uncommented(line).trim();
        if header.is_empty() {
            continue;
        }
        if let Some(recipe) = recipe_header(header) {
            recipes.push((recipe.0, recipe.1, Vec::new()));
        }
    }
    let mut found: Vec<String> = Vec::new();
    // Each round adds at least one recipe, or ends the search.
    for _ in 0..=recipes.len() {
        let runs = |(name, needs, lines): &&(&str, Vec<&str>, Vec<&str>)| {
            let known = |recipe: &str| found.iter().any(|done| done == recipe);
            let tests = |line: &&str| runs_the_tests(line, &found).is_some();
            let runs = needs.iter().any(|need| known(need)) || lines.iter().any(tests);
            !known(name) && (name.starts_with("test") || runs)
        };
        let new: Vec<String> =
            recipes.iter().filter(runs).map(|recipe| recipe.0.to_owned()).collect();
        if new.is_empty() {
            break;
        }
        found.extend(new);
    }
    assert!(!found.is_empty(), "the justfile has a recipe that runs the tests");
    found.sort();
    found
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
/// - Only lines of a workflow's job are read, and of composite actions' manifests and the justfile,
///   which `mutants_run_only_from_workflow_jobs` shows run no mutants. A script that a run line
///   calls (in a workflow, an action's directory or a recipe) is not read, nor is a program that
///   runs a mutation tool itself, which no CI job runs: a check of the text can always be routed
///   around through another file (ADR-20261202-1638 makes such a route a note, not a gap).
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
/// subcommand `gamma` too, as cargo passes it), also after a path or a just recipe's `@`, comes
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
/// directory, which the shell's `apps/*/Cargo.toml` in `just deny` skips, fails it.
fn app_names() -> Vec<String> {
    let root = xtask::workspace_root();
    let names = app_crates(&root).unwrap_or_else(|error| panic!("the apps: {error}"));
    assert!(names.is_sorted(), "the apps are sorted: {names:?}");
    names
}

// Goal: the root `deny.toml` leaves out of its graph exactly the apps, by package name, and
// `just deny` checks every app under `apps/` with `apps/deny.toml`. So an app is never checked
// by neither: a new app either fails the root check, or is excluded there and checked by the
// apps' check (ADR-20261201-2115, point 3).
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
    let justfile = read("justfile");
    let recipe = justfile.split("\ndeny:\n").nth(1).expect("a `deny` recipe");
    let body: Vec<&str> = recipe.lines().take_while(|text| text.starts_with(' ')).collect();
    assert_eq!(
        body.get(2..).expect("the apps' check follows the fetch and the root check"),
        [
            "    for manifest in apps/*/Cargo.toml; do \\",
            "      cargo deny --locked --offline --manifest-path \"$manifest\" --config \
             apps/deny.toml check \\",
            "        bans licenses sources; \\",
            "    done",
        ],
        "`just deny` checks every app with apps/deny.toml"
    );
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

/// Fails unless the recipe `doc` runs rustdoc on the workspace, private items included, with
/// warnings denied, and again on its binaries, since cargo leaves out one that is named like its
/// package's library, and both `just check` and the job `gate (checks)` run it.
fn assert_just_runs_rustdoc() {
    let justfile = read("justfile");
    let commands = ["--workspace", "--workspace --bins"].map(|targets| {
        format!(
            "RUSTDOCFLAGS=\"-D warnings\" cargo doc {targets} --no-deps --document-private-items \
             --locked --quiet || cargo xtask way-out"
        )
    });
    assert_eq!(recipe_commands(&justfile, "doc"), commands, "`just doc`");
    let check = justfile.lines().find_map(|line| line.strip_prefix("check:")).unwrap_or_default();
    assert!(check.split_whitespace().any(|recipe| recipe == "doc"), "`just check` runs doc");
    let job = job_named(&read(".github/workflows/ci.yml"), "gate (checks)");
    let run = job.lines.iter().find_map(|line| line.strip_prefix("run: just ")).unwrap_or_default();
    assert!(run.split_whitespace().any(|recipe| recipe == "doc"), "`gate (checks)` runs doc");
}

// Goal: CI's required gate runs rustdoc on every workspace package, private items included, with
// warnings denied (the strict-rust plan, task `rustdoc-gate`), on either of its paths. Method:
// follow each path from the job to the flags. On the cargo path, `gate (checks)` runs `just doc`,
// a recipe of `just check` too, which runs `cargo doc`. On the Bazel path, the Bazel gate job runs
// `bazel/check-full.sh`, whose `check` part builds `//...` and which adds no tag filter of its own;
// `cargo_package`, which makes the targets of every package, documents each library and each binary
// through `_rustdoc`, whose target denies warnings; `.bazelrc` leaves the tag `rustdoc` out only of
// the nightly and release builds; and Cargo.toml turns the three rustdoc lints on.
#[test]
fn ci_gate_runs_rustdoc_with_warnings_denied() {
    assert_just_runs_rustdoc();
    let job = job_named(&read(".github/workflows/ci.yml"), "gate (bazel)");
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
