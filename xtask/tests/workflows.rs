//! What the CI workflows run, read from their files: a CI change comes with a test that reads
//! the workflow it changes.
//!
//! The workflows are read as lines, without a YAML parser, in the shapes they use: a job starts
//! at a key indented by two spaces under `jobs:`, and a step's command is a `run:` line or the
//! lines of its `run: |` block. A workflow in any other shape fails these tests.

use std::fs;

/// The text of the file at `relative` from the repository root.
fn read(relative: &str) -> String {
    let path = xtask::workspace_root().join(relative);
    assert!(path.is_file(), "{} exists", path.display());
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// One job of a workflow: its key under `jobs:` and its lines, trimmed, comments left out.
struct Job {
    key: String,
    lines: Vec<String>,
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
            found.push(Job { key: key.to_owned(), lines: Vec::new() });
            continue;
        }
        let job = found.last_mut().unwrap_or_else(|| panic!("a job before {line}"));
        job.lines.push(trimmed.to_owned());
    }
    assert!(!found.is_empty(), "the workflow has jobs");
    found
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
// binary exits non-zero when the render is one colour. Each step comes after the one it needs.
#[test]
fn the_macos_job_runs_the_tests_and_the_binary() {
    let job = job_named(&read(".github/workflows/taskui.yml"), "taskui (macos)");
    assert_eq!(job.value("runs-on"), Some("macos-latest"), "the job runs on macOS");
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
// GitHub's runners have no GPU, and the renders fail without a driver.
#[test]
fn ci_installs_software_vulkan() {
    let workflow = read(".github/workflows/ci.yml");
    let testing: Vec<Job> = jobs(&workflow)
        .into_iter()
        .filter(|job| {
            job.lines
                .iter()
                .any(|line| line == "run: just test" || line == "run: just test-checked")
        })
        .collect();
    let keys: Vec<&str> = testing.iter().map(|job| job.key.as_str()).collect();
    assert_eq!(keys, ["tests", "release-checked"], "the jobs that run the workspace's tests");
    for job in &testing {
        let check = "compgen -G '/usr/share/vulkan/icd.d/lvp_icd*.json' > /dev/null \\";
        let driver = job.position(check);
        assert_eq!(
            job.lines.get(driver + 1).map(String::as_str),
            Some("|| missing+=(mesa-vulkan-drivers)"),
            "job `{}` installs Mesa's driver when its manifest is missing",
            job.key
        );
        let loader =
            "ldconfig -p | grep 'libvulkan\\.so\\.1 ' > /dev/null || missing+=(libvulkan1)";
        let install = r#"sudo apt-get install -y -qq --no-install-recommends "${missing[@]}""#;
        let found = job.lines.iter().position(|line| line.starts_with("run: just test"));
        let tests = found.expect("the job runs the tests");
        assert!(job.position(loader) < tests, "job `{}` installs the loader first", job.key);
        assert!(job.position(install) < tests, "job `{}` installs before testing", job.key);
        assert!(driver < job.position(install), "job `{}` checks, then installs", job.key);
    }
}
