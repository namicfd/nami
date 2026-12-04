//! What the CI workflows run, read from their files: a CI change comes with a test that reads
//! the workflow it changes. Also the configuration that `just deny` runs with, which CI runs.
//!
//! The workflows are read as lines, without a YAML parser, in the shapes they use: a job starts
//! at a key indented by two spaces under `jobs:`, and a step's command is a `run:` line or the
//! lines of its `run: |` block. A workflow in any other shape fails these tests.

use std::fs;
use std::ops::Range;
use std::path::Path;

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
/// two spaces and ends in `:`, and runs to the next such line. A trailing comment is left out of
/// every line (`without_comment`), so `tests: # the tests` starts a job too.
fn jobs(workflow: &str) -> Vec<Job> {
    let (_, body) = workflow.split_once("\njobs:\n").expect("the workflow has `jobs:`");
    let mut found: Vec<Job> = Vec::new();
    for line in body.lines() {
        let trimmed = without_comment(line).trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        assert!(indent >= 2, "every line under `jobs:` is indented: {line}");
        if let Some(key) = trimmed.strip_suffix(':').filter(|_| indent == 2) {
            found.push(Job { key: key.to_owned(), lines: Vec::new(), indents: Vec::new() });
            continue;
        }
        let job = found.last_mut().unwrap_or_else(|| panic!("a job before {line}"));
        job.lines.push(trimmed.to_owned());
        job.indents.push(indent);
    }
    assert!(!found.is_empty(), "the workflow has jobs");
    found
}

/// `line` up to its comment: a `#` at the start or after a space or tab, outside quotes. That is
/// bash's rule, so a line of a `run: |` block loses only its comment, and YAML's on a key's line
/// whose value holds no quote or is quoted whole. Known limit: in a plain value with a quote
/// inside, such as `run: echo " #" && just test`, YAML ends the value at ` #` and this keeps the
/// rest, so the check may count a command that does not run, and asks its job for the install.
/// Backslash escapes are not read: a `#` after an escaped quote may end a line too early.
fn without_comment(line: &str) -> &str {
    let mut quote = None;
    let mut previous = ' ';
    for (at, character) in line.char_indices() {
        match (quote, character) {
            (None, '#') if previous == ' ' || previous == '\t' => {
                return line.get(..at).expect("a comment starts at a character");
            }
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if character == open => quote = None,
            _ => {}
        }
        previous = character;
    }
    line
}

/// Fails if a line of `job` starts with one of `keys`, such as `continue-on-error:`, which
/// would let a step fail or be skipped while the job passes.
fn assert_unconditional(job: &Job, keys: &[&str]) {
    for line in &job.lines {
        let step = line.strip_prefix("- ").unwrap_or(line);
        let found = keys.iter().find(|key| step.starts_with(*key));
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

// Goal: the macOS job builds and tests taskui as ADR-20261201-2115, point 5, says: on
// `macos-latest`, the tests that do not render through nextest (failing when it finds none),
// then the binary, which renders on the main thread, and a check that its PNG was written. The
// binary exits non-zero when the render is one colour. Each step comes after the one it needs,
// and none may fail or be skipped while the job passes.
#[test]
fn the_macos_job_runs_the_tests_and_the_binary() {
    let job = job_named(&read(".github/workflows/taskui.yml"), "taskui (macos)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
    assert_unconditional(&job, &["continue-on-error:", "if:"]);
    let tests = job.position("run: cargo nextest run --locked --no-tests=fail -p taskui");
    let build = job.position("run: cargo build --locked -p taskui");
    let render = job.position("target/debug/taskui \"$png\"");
    let written = job.position("test -s \"$png\"");
    assert!(tests < build && build < render && render < written, "in order: {:?}", job.lines);
    let output = job.lines.get(render - 2..render).expect("the render's block has a start");
    assert_eq!(
        output,
        ["run: |", "png=\"${RUNNER_TEMP}/taskui-board.png\""],
        "the binary writes into the runner's temporary directory, in a step of its own"
    );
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
        assert_eq!(check_vulkan(job), Ok(()), "job `{}`", job.key);
    }
}

// Goal: a job that runs the workspace's tests is found in the shapes `runs_the_tests` matches:
// a `run:` line, a `- run:` line that opens the step, a line of a `run: |` block. The root
// `Cargo.toml` is a virtual manifest with no `default-members`, so a plain `cargo test` in the
// root workspace runs every member's tests, taskui's renders among them: it counts with no
// `working-directory:`, with the root in any spelling (quoted, without spaces, in another
// letter case, with a trailing `/` or a trailing comment), in a member such as `apps/taskui`, in
// `lints/..`, and in an absolute path, which this cannot read (`in_root_workspace`). In `lints/`
// or below it, `lints/`'s own workspace, it is not counted, whether the directory is set before or
// after the `run:`, and the directory does not carry over to the next step. Cargo with
// `--workspace` counts in any directory, as `just`'s recipes do, which run at the root. A
// `working-directory:` line inside a `run: |` block is the script's text, not the step's key. A job
// key after the steps ends them, and a job key with a trailing comment starts a job. A step's name
// runs nothing, and nor does another cargo command.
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
        "  commented: # a comment\n    steps:\n      - run: cargo test --locked\n",
        "  lints:\n    steps:\n      - name: t\n        working-directory: lints\n",
        "        run: cargo test --locked\n",
        "  absolute:\n    steps:\n      - working-directory: /lints\n        run: cargo test\n",
        "  below:\n    steps:\n      - run: cargo nextest run --locked\n",
        "        working-directory: ${{ GitHub.Workspace }}/lints/ui\n",
        "  named:\n    steps:\n      - name: just test\n        run: echo\n",
        "  other:\n    steps:\n      - run: cargo build --workspace && cargo xtask test\n",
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
    ];
    assert_eq!(keys, expected, "every shape, and nothing else");
}

// Goal: a command that runs the workspace's tests is found in the spellings `runs_the_tests`
// matches: a recipe of the justfile that runs them (`just check`, and `check-full` after another
// recipe), in a quoted `run:` value or before a `;`, cargo's tests with a `+<toolchain>` in a
// subshell, cargo and `just` called by their paths, a ` #` inside quotes in a `run: |` block,
// which starts no comment there, and `--all` for `--workspace` in `lints/`. A recipe that runs
// no tests, `--all-targets` in `lints/`, and `just` as another command's argument are not
// counted.
#[test]
fn test_commands_are_found_in_every_spelling() {
    let workflow = concat!(
        "name: x\njobs:\n",
        "  check:\n    steps:\n      - run: just check\n",
        "  full:\n    steps:\n      - run: just fmt check-full\n",
        "  quoted:\n    steps:\n      - run: 'just check'\n",
        "  semicolon:\n    steps:\n      - run: just check;echo done\n",
        "  subshell:\n    steps:\n      - run: (cargo +nightly test)\n",
        "  hash:\n    steps:\n      - run: |\n          echo \" #\" && just check\n",
        "  paths:\n    steps:\n      - run: ~/.cargo/bin/cargo test --locked\n",
        "  recipe-path:\n    steps:\n      - run: /usr/bin/just check\n",
        "  all:\n    steps:\n      - run: cargo test --all\n        working-directory: lints\n",
        "  recipe:\n    steps:\n      - run: just clippy tidy\n",
        "  targets:\n    steps:\n      - run: cargo test --all-targets\n",
        "        working-directory: lints\n",
        "  argument:\n    steps:\n      - run: echo just; echo check\n",
    );
    let keys: Vec<String> = test_jobs(workflow).into_iter().map(|job| job.key).collect();
    let expected =
        ["check", "full", "quoted", "semicolon", "subshell", "hash", "paths", "recipe-path", "all"];
    assert_eq!(keys, expected, "every spelling, and nothing else");
}

// Goal: the recipes that run the workspace's tests are read from the justfile: `test` and
// `test-checked`, which run cargo's tests, and `check` and `check-full`, which depend on them.
#[test]
fn the_test_recipes_are_read_from_the_justfile() {
    let recipes = test_recipes(&read("justfile"));
    assert_eq!(recipes, ["check", "check-full", "test", "test-checked"], "the test recipes");
}

// Goal: a recipe's lines are read without just's `@` and `-` prefixes, and an alias of a test
// recipe is a test recipe, while a recipe and an alias that run no tests are not. A job that
// runs such a recipe or alias, or any recipe whose name starts with `test`, is selected.
#[test]
fn recipes_are_read_through_prefixes_and_aliases() {
    let justfile = concat!(
        "set shell := [\"bash\", \"-c\"]\n",
        "slow:\n    @cargo nextest run --workspace\n",
        "loose:\n    -cargo test\n",
        "fmt:\n    @cargo fmt\n",
        "alias s := slow\n",
        "alias f := fmt\n",
    );
    let recipes = test_recipes(justfile);
    assert_eq!(recipes, ["loose", "s", "slow"], "the recipes that run the tests");
    let tests = |command: &str| runs_the_tests(command, &recipes).is_some();
    assert!(tests("run: just s") && tests("run: just test-later"), "an alias, a `test` name");
    assert!(!tests("run: just f") && !tests("run: just fmt"), "nothing that runs no tests");
}

// Goal: the check accepts a job that installs the driver before its tests, and rejects the same
// job with an `if:` at the job's level, on the install step, or on the test step after its
// `run:`, or with `continue-on-error:` on any step: each would let the tests be skipped or
// fail while the job passes.
#[test]
fn a_skipped_or_failing_test_step_is_rejected() {
    let job = |head: &str, install: &str, test: &str| {
        let workflow = format!(
            "name: x\njobs:\n  tests:\n{head}    runs-on: ubuntu-latest\n    steps:\n\
             \x20     - name: m\n{install}        run: |\n{DRIVER}{LOADER}{INSTALL}\
             \x20     - name: t\n\
             \x20       run: just test\n{test}{LATER}"
        );
        let mut found = test_jobs(&workflow);
        assert_eq!(found.len(), 1, "one test job in {workflow}");
        check_vulkan(&found.remove(0))
    };
    assert_eq!(job("", "", ""), Ok(()), "a job that installs first and skips nothing passes");
    let skipped = [
        ("    if: false\n", "", "", "skips nothing"),
        ("", "        if: false\n", "", "skips nothing"),
        ("", "", "        if: false\n", "skips nothing"),
        ("", "", "        continue-on-error: true\n", "continue-on-error"),
        ("", "        continue-on-error: true\n", "", "continue-on-error"),
    ];
    for (head, install, test, reason) in skipped {
        let Err(error) = job(head, install, test) else {
            panic!("rejected: job {head:?}, install step {install:?}, test step {test:?}");
        };
        assert!(error.contains(reason), "rejected for {reason:?}: {error}");
    }
}

// Goal: the check rejects a job that checks for the driver after the install, checks for the
// loader after the install, or runs its tests before the install step, each with an error that
// names the order. Each case breaks one ordering and keeps the other two.
#[test]
fn an_install_out_of_order_is_rejected() {
    let job = |steps: &[&str]| {
        let workflow = format!(
            "name: x\njobs:\n  tests:\n    runs-on: ubuntu-latest\n    steps:\n{}",
            steps.concat()
        );
        let mut found = test_jobs(&workflow);
        assert_eq!(found.len(), 1, "one test job in {workflow}");
        check_vulkan(&found.remove(0))
    };
    let mesa = |lines: &[&str]| format!("      - name: m\n        run: |\n{}", lines.concat());
    let test = "      - name: t\n        run: just test\n";
    let in_order = mesa(&[DRIVER, LOADER, INSTALL]);
    assert_eq!(job(&[&in_order, test]), Ok(()), "a job that installs first passes");
    let driver_late = mesa(&[LOADER, INSTALL, DRIVER]);
    let loader_late = mesa(&[DRIVER, INSTALL, LOADER]);
    let cases = [
        ([driver_late.as_str(), test], "checks for Mesa's driver before it installs"),
        ([loader_late.as_str(), test], "checks for the loader before it installs"),
        ([test, in_order.as_str()], "installs before it tests"),
    ];
    for (steps, order) in cases {
        let Err(error) = job(&steps) else {
            panic!("rejected for {order:?}: {}", steps.concat());
        };
        assert!(error.contains(order), "rejected for {order:?}: {error}");
    }
}

/// The two lines of the step that installs Mesa's driver, the loader and a font, as `ci.yml`
/// writes its `run: |` block, that check for the driver and add it to the packages to install.
/// With `LOADER` and `INSTALL`, these are the lines of that step the check reads, in `ci.yml`'s
/// order. The font's check is not among them, nor are the step's `missing=()`, `if` and `echo`
/// lines.
const DRIVER: &str = concat!(
    "          compgen -G '/usr/share/vulkan/icd.d/lvp_icd*.json' > /dev/null \\\n",
    "            || missing+=(mesa-vulkan-drivers)\n",
);

/// The line of the same step that checks for the loader and adds it to the packages.
const LOADER: &str = concat!(
    "          /sbin/ldconfig -p | grep 'libvulkan\\.so\\.1 ' > /dev/null",
    " || missing+=(libvulkan1)\n",
);

/// The line of the same step that installs the packages.
const INSTALL: &str =
    "          sudo apt-get install -y -qq --no-install-recommends \"${missing[@]}\"\n";

/// A later step that may be skipped: it comes after the tests.
const LATER: &str = "      - name: later\n        if: always()\n        run: echo\n";

/// The jobs of `workflow` that run the workspace's tests.
fn test_jobs(workflow: &str) -> Vec<Job> {
    jobs(workflow).into_iter().filter(|job| first_tests(job).is_some()).collect()
}

/// The steps of `job`, each as the range of its line indices. The steps are the items of the
/// job's `steps:` list: a step starts at a `- ` line indented as the first item, and its lines
/// run to the next line indented no deeper than that. The list ends at a line indented less;
/// a key of the job's after the list, at the items' indentation, fails.
fn steps_of(job: &Job) -> Vec<Range<usize>> {
    let Some(list) = job.lines.iter().position(|line| line == "steps:") else {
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
        if indent < dash {
            break;
        }
        assert!(line.starts_with("- "), "job `{}`: a step starts with `- `: {line}", job.key);
        steps.push(index..index + 1);
    }
    steps
}

/// The index of the first line of `job` that runs the workspace's tests, and the end of its
/// step's lines, or `None` if no step runs them. Cargo without `--workspace` or `--all` runs the
/// tests of the workspace its step's `working-directory:` is in (`in_root_workspace`), such as
/// `lints/`'s own.
fn first_tests(job: &Job) -> Option<(usize, usize)> {
    let recipes = test_recipes(&read("justfile"));
    for step in steps_of(job) {
        let lines = job.lines.get(step.clone()).expect("a step's lines are the job's");
        let indents = job.indents.get(step.clone()).expect("a step's indents are the job's");
        let dash = *indents.first().expect("a step has a first line");
        let keys = lines.iter().zip(indents).filter(|(_, indent)| **indent <= dash + 2);
        let mut directory = keys.filter_map(|(line, _)| {
            line.strip_prefix("- ").unwrap_or(line).strip_prefix("working-directory:")
        });
        let in_root = directory.all(in_root_workspace);
        let tests = lines.iter().position(|line| match runs_the_tests(line, &recipes) {
            Some(Runner::Just | Runner::Workspace) => true,
            Some(Runner::Cargo) => in_root,
            None => false,
        });
        if let Some(offset) = tests {
            return Some((step.start + offset, step.end));
        }
    }
    None
}

/// Whether cargo run in `directory`, a step's `working-directory:` value, works on the root
/// workspace. The value loses its quotes, its spaces and a leading `${{ github.workspace }}` in
/// any letter case, and is read from the repository's root, `.` and `..` resolved by name. Its
/// directory is in the root workspace unless it or a directory above it below the root has a
/// `Cargo.toml` with a `[workspace]` table of its own, as `lints/` has. So `.`, `'./'`,
/// `apps/taskui` and `lints/..` are in the root workspace, and `lints/ui` is not. A directory
/// this cannot read in the repository, such as another expression or an absolute path, counts
/// as the root workspace's: the check then asks its job for the install too, which shows.
fn in_root_workspace(directory: &str) -> bool {
    const WORKSPACE: &str = "${{github.workspace}}";
    let unquoted = directory.trim().trim_matches(['"', '\'']);
    let compact: String = unquoted.chars().filter(|character| !character.is_whitespace()).collect();
    let head = compact.get(..WORKSPACE.len());
    let relative = if head.is_some_and(|prefix| prefix.eq_ignore_ascii_case(WORKSPACE)) {
        compact.get(WORKSPACE.len()..).expect("the rest after the workspace's path")
    } else if compact.starts_with(['$', '/']) {
        return true;
    } else {
        compact.as_str()
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.truncate(parts.len().saturating_sub(1));
            }
            name => parts.push(name),
        }
    }
    let mut path = xtask::workspace_root();
    for part in parts {
        path.push(part);
        // A directory without a manifest, or none at all, has no workspace of its own.
        let manifest = fs::read_to_string(path.join("Cargo.toml")).unwrap_or_default();
        if manifest.lines().any(|line| line.trim() == "[workspace]") {
            return false;
        }
    }
    true
}

/// Whether `job` installs Mesa's driver and the loader before it runs the workspace's tests,
/// and has no `continue-on-error:` on any step and no `if:` at the job's level, on a step
/// before the tests, or on the test step itself. The error says what is wrong.
fn check_vulkan(job: &Job) -> Result<(), String> {
    let key = &job.key;
    let at = |line: &str| job.lines.iter().position(|candidate| candidate == line);
    let check = at("compgen -G '/usr/share/vulkan/icd.d/lvp_icd*.json' > /dev/null \\");
    let driver = check.ok_or(format!("job `{key}` checks for Mesa's driver"))?;
    let installs = job.lines.get(driver + 1).map(String::as_str);
    if installs != Some("|| missing+=(mesa-vulkan-drivers)") {
        return Err(format!("job `{key}` installs Mesa's driver when it is missing"));
    }
    let found = (
        at("/sbin/ldconfig -p | grep 'libvulkan\\.so\\.1 ' > /dev/null || missing+=(libvulkan1)"),
        at(r#"sudo apt-get install -y -qq --no-install-recommends "${missing[@]}""#),
        first_tests(job),
    );
    let (Some(loader), Some(install), Some((tests, through))) = found else {
        return Err(format!("job `{key}` installs the loader and the packages, and tests"));
    };
    if driver > install {
        return Err(format!("job `{key}` checks for Mesa's driver before it installs"));
    }
    if loader > install {
        return Err(format!("job `{key}` checks for the loader before it installs"));
    }
    if install > tests {
        return Err(format!("job `{key}` installs before it tests"));
    }
    for (line, &indent) in job.lines.iter().zip(&job.indents).take(through) {
        let step_key = line.strip_prefix("- ").unwrap_or(line);
        if step_key.starts_with("if:") {
            return Err(format!("job `{key}` skips nothing up to its tests: `{line}`"));
        }
        assert!(indent >= 4, "a job's lines are indented under its key");
    }
    let job_level = job
        .lines
        .iter()
        .zip(&job.indents)
        .any(|(line, &indent)| indent == 4 && line.starts_with("if:"));
    let failing = job
        .lines
        .iter()
        .any(|line| line.strip_prefix("- ").unwrap_or(line).starts_with("continue-on-error:"));
    if job_level || failing {
        return Err(format!("job `{key}` has no job-level `if:` and no `continue-on-error:`"));
    }
    Ok(())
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
/// `ci.yml` uses: `run: <command>`, `- run: <command>`, or a line of a `run: |` block. The
/// command is cut into words at spaces, quotes and the shell's `;`, `&`, `|`, `(`, `)` and
/// backquote. It runs the tests through `just` followed by a recipe of `recipes`
/// (`test_recipes`) or one whose name starts with `test`, as the line match before the step
/// reading counted `just test` by its text, or through the words `cargo test` or `cargo nextest
/// run`, with an optional `+<toolchain>` after `cargo`; `cargo` and `just` may be called by a path
/// (`names`). The word `--all`, or the text `--workspace` anywhere in the command, makes cargo's
/// the workspace's tests wherever it runs. A step's `name:` runs nothing. The root `Cargo.toml` is
/// a virtual manifest with no `default-members`, so cargo's tests at the root are every member's,
/// with or without `--workspace`.
///
/// Known limit: other spellings are not matched, and a job that uses only them is not checked
/// at all, such as `cargo` split from `test` by a trailing `\`, a flag between `cargo` and
/// its subcommand (`cargo --locked test`), and cargo's aliases such as `cargo t`. Spellings
/// made to escape the match, such as a quoted piece of a word (`c"argo" test`) or an escape
/// (`\cargo test`), are not matched either, nor are backslash escapes read in
/// `without_comment`; and `..` is resolved by name in `in_root_workspace`, so a symbolic link
/// below `lints/` could make `lints/<link>/..`, which reads as `lints/`, another directory.
/// Such a job still fails when it runs taskui's renders on a runner without a Vulkan driver, so
/// a missing install shows as a red run; what goes unchecked for it is an `if:` or
/// `continue-on-error:` that hides its tests. Some commands are counted that run fewer tests or
/// none of the workspace's: cargo narrowed by `-p` or `--manifest-path`, `--workspace` in
/// `lints/`, cargo after a `cd` in the script, or under a `working-directory:` set by
/// `defaults:` instead of the step. The check then asks such a job for the install too, a
/// failure that shows and is fixed in the workflow.
fn runs_the_tests(line: &str, recipes: &[String]) -> Option<Runner> {
    let step = line.strip_prefix("- ").unwrap_or(line);
    if step.starts_with("name:") {
        return None;
    }
    let command = step.strip_prefix("run:").map_or(step, str::trim_start);
    let separator = |character: char| matches!(character, ';' | '&' | '|' | '(' | ')' | '`');
    let unquoted = command.replace(['"', '\''], " ");
    let segments: Vec<Vec<&str>> =
        unquoted.split(separator).map(|segment| segment.split_whitespace().collect()).collect();
    let just = segments.iter().any(|words| {
        let mut after = words.iter().skip_while(|word| !names(word, "just")).skip(1);
        after.any(|word| word.starts_with("test") || recipes.iter().any(|recipe| recipe == word))
    });
    if just {
        return Some(Runner::Just);
    }
    let cargo = segments.iter().any(|words| {
        let after = words.iter().skip_while(|word| !names(word, "cargo")).skip(1);
        let mut rest = after.skip_while(|word| word.starts_with('+'));
        let first = rest.next();
        first == Some(&"test") || (first == Some(&"nextest") && rest.next() == Some(&"run"))
    });
    if !cargo {
        return None;
    }
    let all = segments.iter().flatten().any(|word| *word == "--all");
    Some(if all || command.contains("--workspace") { Runner::Workspace } else { Runner::Cargo })
}

/// Whether `word` calls the program `program`, by its name or by a path that ends in it, as
/// `~/.cargo/bin/cargo` calls cargo.
fn names(word: &str, program: &str) -> bool {
    word.rsplit('/').next() == Some(program)
}

/// The recipes of `justfile`, the text of a justfile, that run the workspace's tests: those whose
/// lines run them (`runs_the_tests`, at the root), and those that depend on or run such a
/// recipe, as `check` depends on `test`. A recipe's header is a line at the left margin,
/// `<name> [arguments]: <dependencies>`, and its lines are the indented lines below it, read
/// without just's `@` (quiet) and `-` (ignore errors) prefixes. An alias, `alias <name> :=
/// <recipe>`, depends on its recipe. A setting such as `set shell := ...` reads as a recipe with
/// no lines, which runs nothing.
fn test_recipes(justfile: &str) -> Vec<String> {
    let mut recipes: Vec<(&str, Vec<&str>, Vec<&str>)> = Vec::new();
    for line in justfile.lines() {
        if line.starts_with([' ', '\t']) {
            let recipe = recipes.last_mut().expect("a recipe's lines come after its header");
            recipe.2.push(line.trim().trim_start_matches(['@', '-']));
            continue;
        }
        let header = without_comment(line).trim();
        if header.is_empty() {
            continue;
        }
        if let Some(alias) = header.strip_prefix("alias ") {
            let (name, target) = alias.split_once(":=").expect("an alias names its recipe");
            recipes.push((name.trim(), vec![target.trim()], Vec::new()));
            continue;
        }
        let (head, needs) = header.split_once(':').expect("a recipe's header has a `:`");
        let name = head.split_whitespace().next().expect("a recipe has a name");
        recipes.push((name, needs.split_whitespace().collect(), Vec::new()));
    }
    let mut found: Vec<String> = Vec::new();
    // Each round adds at least one recipe, or ends the search.
    for _ in 0..=recipes.len() {
        let runs = |(name, needs, lines): &&(&str, Vec<&str>, Vec<&str>)| {
            let known = |recipe: &str| found.iter().any(|done| done == recipe);
            let tests = |line: &&str| runs_the_tests(line, &found).is_some();
            !known(name) && (needs.iter().any(|need| known(need)) || lines.iter().any(tests))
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

/// The package names of the apps: the `name` of each `apps/<dir>/Cargo.toml`, sorted.
fn app_names() -> Vec<String> {
    let apps = xtask::workspace_root().join("apps");
    let mut names: Vec<String> = Vec::new();
    for entry in fs::read_dir(&apps).unwrap_or_else(|error| panic!("{}: {error}", apps.display())) {
        let directory = entry.expect("a directory entry").path();
        let manifest = directory.join("Cargo.toml");
        // The shell's `apps/*/Cargo.toml` in `just deny` skips hidden directories, so this does.
        let hidden =
            directory.file_name().is_some_and(|name| name.as_encoded_bytes().starts_with(b"."));
        if hidden || !manifest.is_file() {
            continue;
        }
        let text = fs::read_to_string(&manifest).expect("an app's manifest reads");
        let quoted = text.lines().find_map(|line| line.strip_prefix("name = \""));
        let name = quoted.and_then(|rest| rest.strip_suffix('"'));
        names.push(
            name.unwrap_or_else(|| panic!("{} names its package", manifest.display())).into(),
        );
    }
    names.sort();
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
             apps/deny.toml check; \\",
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
    for name in listed(".github/actions") {
        for file in ["action.yml", "action.yaml"] {
            let relative = format!(".github/actions/{name}/{file}");
            if root.join(&relative).is_file() {
                files.push(relative);
            }
        }
    }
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
            .filter(|step| step.value("uses").is_some_and(|it| it.starts_with(prefix)));
        let step = found.next().unwrap_or_else(|| panic!("a step uses `{prefix}`"));
        assert!(found.next().is_none(), "one step uses `{prefix}`");
        step
    };
    let saving = uses("actions/cache@");
    let mut others =
        action.iter().filter(|step| step.value("id").as_deref() != Some("tools-cache"));
    let restore = others
        .rfind(|step| step.value("uses").is_some_and(|it| it.starts_with("actions/cache/restore@")))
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
