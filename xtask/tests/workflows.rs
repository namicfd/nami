//! What the CI workflows run, read from their files: a CI change comes with a test that reads
//! the workflow it changes. Also the configuration that `just deny` runs with, which CI runs.
//!
//! The workflows are read as lines, without a YAML parser, in the shapes they use: a job starts
//! at a key indented by two spaces under `jobs:`, and a step's command is a `run:` line or the
//! lines of its `run: |` block. A workflow in any other shape fails these tests.

use std::fs;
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
/// two spaces and ends in `:`, and runs to the next such line.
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

// Goal: the key of the cache that holds Mesa's packages ends in the names of the packages the
// step may install, in the step's order, so that a package added to the step misses every
// cache saved without it, instead of restoring a cache that lacks it. The job passes the names
// to the action `mesa-cache`, which ends its key with them.
#[test]
fn mesa_cache_key_names_every_package() {
    for job in test_jobs(&read(".github/workflows/ci.yml")) {
        assert_eq!(mesa_cache_key(&job), Ok(()), "job `{}`", job.key);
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
    for packages in ["mesa-vulkan-drivers", "libvulkan1", "libvulkan1-mesa-vulkan-drivers"] {
        assert!(job(packages).is_err(), "both names, in the step's order: {packages}");
    }
}

/// The step that restores the cache of Mesa's packages uses this action.
const MESA_CACHE: &str = "./.github/actions/mesa-cache";

/// Whether `job` uses [`MESA_CACHE`] once, and its one `packages:` line names the packages
/// that its lines add to `missing`, in their order, joined by `-`.
fn mesa_cache_key(job: &Job) -> Result<(), String> {
    let names: Vec<&str> = job
        .lines
        .iter()
        .filter_map(|line| line.split_once("missing+=(").and_then(|(_, rest)| rest.split_once(')')))
        .map(|(name, _)| name)
        .collect();
    assert!(!names.is_empty(), "job `{}` adds packages to `missing`", job.key);
    let uses = format!("uses: {MESA_CACHE}");
    let actions = job.lines.iter().filter(|line| line.trim_start_matches("- ") == uses).count();
    let given: Vec<&str> =
        job.lines.iter().filter_map(|line| line.strip_prefix("packages: ")).collect();
    let expected = names.join("-");
    if actions != 1 || given != [expected.as_str()] {
        return Err(format!(
            "job `{}`: one step `{uses}` with `packages: {expected}`: {given:?}",
            job.key
        ));
    }
    Ok(())
}

// Goal: a job that runs the workspace's tests is found in the shapes `runs_the_tests` matches:
// a `run:` line, a `- run:` line that opens the step, a line of a `run: |` block, and cargo
// with `--workspace`. A step's name runs nothing. Cargo's tests without `--workspace` are not
// counted (here the lints job's, which runs in `lints/`): a known limit, in `runs_the_tests`.
#[test]
fn test_jobs_are_found_in_every_shape() {
    let workflow = concat!(
        "name: x\njobs:\n",
        "  plain:\n    steps:\n      - name: t\n        run: just test\n",
        "  dash:\n    steps:\n      - run: just test-checked\n",
        "  block:\n    steps:\n      - name: t\n        run: |\n          just test\n",
        "  cargo:\n    steps:\n      - run: cargo nextest run --workspace --locked\n",
        "  lints:\n    steps:\n      - run: cargo test --locked\n",
        "  named:\n    steps:\n      - name: just test\n        run: echo\n",
    );
    let keys: Vec<String> = test_jobs(workflow).into_iter().map(|job| job.key).collect();
    assert_eq!(keys, ["plain", "dash", "block", "cargo"], "every shape, and nothing else");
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
             \x20     - name: m\n{install}        run: |\n{MESA}      - name: t\n\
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
        let outcome = job(head, install, test);
        let error = outcome.expect_err("rejected");
        assert!(error.contains(reason), "rejected for {reason:?}: {error}");
    }
}

/// Six lines of the step that installs Mesa's driver, the loader and a font, as `ci.yml` writes
/// its `run: |` block: the driver's check, its install, the loader's check, the finishing of
/// an install from the cache that dpkg left interrupted, the download of what is missing and
/// the install of what was downloaded. The font's check is not among them, nor are the step's
/// `missing=()`, `if` and `echo` lines, or the install from the cache, which ends in `; }; then`.
const MESA: &str = concat!(
    "          compgen -G '/usr/share/vulkan/icd.d/lvp_icd*.json' > /dev/null \\\n",
    "            || missing+=(mesa-vulkan-drivers)\n",
    "          /sbin/ldconfig -p | grep 'libvulkan\\.so\\.1 ' > /dev/null",
    " || missing+=(libvulkan1)\n",
    "              sudo dpkg --configure -a\n",
    "              sudo apt-get install -y -q --no-install-recommends --download-only",
    " \"${missing[@]}\"\n",
    "              sudo apt-get install -y -q --no-install-recommends \"${debs}\"/*.deb\n",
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
        .filter(|job| job.lines.iter().any(|line| runs_the_tests(line)))
        .collect()
}

/// Whether `job` finishes an interrupted dpkg, downloads Mesa's driver and the loader when they
/// are missing, and then installs the downloaded packages ([`INSTALL`]) before it runs the
/// workspace's tests, and has no `continue-on-error:` on any step and no `if:` at the job's level,
/// on a step before the tests, or on the test step itself. The error says what is wrong.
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
        at("sudo dpkg --configure -a"),
        at(r#"sudo apt-get install -y -q --no-install-recommends --download-only "${missing[@]}""#),
        // The install from the cache ends in `; }; then`, so a job's one line that is exactly
        // `INSTALL` is the install after the download.
        at(INSTALL),
        job.lines.iter().position(|line| runs_the_tests(line)),
    );
    let (Some(loader), Some(configure), Some(download), Some(install), Some(tests)) = found else {
        return Err(format!("job `{key}` finishes dpkg, downloads the packages, installs, tests"));
    };
    let ordered = driver < configure && loader < configure && configure < download;
    if !(ordered && download < install && install < tests) {
        return Err(format!(
            "job `{key}` checks for the driver and the loader, finishes dpkg, downloads, installs, \
             tests"
        ));
    }
    let next_step = job.lines.iter().skip(tests + 1).position(|line| line.starts_with("- "));
    let through = next_step.map_or(job.lines.len(), |offset| tests + 1 + offset);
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

/// True if `line`, a job's trimmed line, runs the workspace's tests in one of the shapes `ci.yml`
/// uses: `run: <command>`, `- run: <command>`, or a line of a `run: |` block, where the
/// command contains `just test` (`just test-checked` too), or cargo's `test` or `nextest run`
/// with `--workspace` on the same line. A step's `name:` runs nothing.
///
/// Known limit: other spellings are not matched, and a job that uses only them is not checked
/// at all: a command split over lines by a trailing `\`, `cargo +<toolchain> test`, `--all`,
/// and a plain `cargo test` at the root, which this line-by-line match cannot tell apart from
/// the lints job's `cargo test` in `lints/` without reading the step's `working-directory:`.
/// Such a job still fails when it runs taskui's renders on a runner without a Vulkan driver, so
/// a missing install shows as a red run; what goes unchecked for it is an `if:` or
/// `continue-on-error:` that hides its tests.
fn runs_the_tests(line: &str) -> bool {
    let step = line.strip_prefix("- ").unwrap_or(line);
    if step.starts_with("name:") {
        return false;
    }
    let command = step.strip_prefix("run:").map_or(step, str::trim_start);
    let cargo = command.contains("cargo test") || command.contains("cargo nextest run");
    command.contains("just test") || (cargo && command.contains("--workspace"))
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
