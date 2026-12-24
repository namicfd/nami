//! A task's acceptance tests, run by exact name (ADR-0011).
//!
//! An acceptance name is `<crate>::<path>`, where `<crate>` is the package name with `-`
//! written `_`:
//!
//! - in a library, binary or proc-macro target: `<crate>::<module path>::<test>`, such as
//!   `xtask::tidy::fixtures::every_source_rule_fires_on_its_fixture`;
//! - in an integration test: `<crate>::<target>::<module path>::<test>`, such as
//!   `xtask::task_commands::check_pr_rejects_passes_set_outside_ci`.
//!
//! **The root workspace's tests run through Bazel,** in the gate's configuration, so that they
//! run under the gate's limits, and a test that the gate has just run is not run again: Bazel
//! has its result (ADR-20261222-2121). Each Bazel target that may hold a name runs whole, and must
//! pass; then its log must say that the test of exactly that name ran and passed.
//!
//! **The tests of `lints/`,** which is its own workspace on a pinned nightly, have no Bazel form
//! yet, so cargo runs them, as CI's `lints (UI tests)` does.
//!
//! A name that matches no test, or only ignored tests, fails: zero tests run is never a pass.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{fs, io};

use crate::task::plan::Task;

/// The script that runs Bazel, from the root.
pub const BAZEL: &str = "bazel/bazel.sh";

/// Where Bazel leaves each test's log, from the root (`--symlink_prefix` in `.bazelrc`).
pub const LOGS: &str = ".bazel/testlogs";

/// The query for the workspace's tests, without the compiled tests that run only through their
/// wrapper (`bazel/cargo_package.bzl`, `RUN_BY_WRAPPER`).
pub const TESTS_QUERY: &str = "tests(//...) except attr(tags, run_by_wrapper, //...)";

/// The workspace whose tests cargo runs, from the root.
const LINTS: &str = "lints";

/// The crate of [`LINTS`], as acceptance names spell it.
const LINTS_CRATE: &str = "nami_lints";

/// Environment variables that a build or a test must not inherit: what `cargo xtask` gets from
/// cargo and rustup, which would make a nested cargo build with the root's toolchain in
/// `lints/`; a Bazel other than the pinned one; and CI's token, which check-pr reads GitHub with
/// and no build needs.
const WITHHELD: [&str; 6] = ["RUSTUP_TOOLCHAIN", "RUSTC", "RUSTDOC", "CARGO", "BAZEL", "GH_TOKEN"];

/// Which configuration of Bazel runs the tests: the gate's, so that its results count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// CI's gate, `bazel/check-full.sh --config=ci`.
    Full,
    /// An agent's, `bazel/check.sh`.
    Local,
}

impl Gate {
    /// The flags of the gate's run of `//...`.
    #[must_use]
    pub fn flags(self) -> &'static [&'static str] {
        match self {
            Self::Full => &["--config=check", "--config=ci"],
            Self::Local => &["--config=check"],
        }
    }
}

/// What a log says of one test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reported {
    /// It ran and passed.
    Passed,
    /// It is `#[ignore]`d and did not run.
    Ignored,
    /// The log does not name it as passed or ignored.
    Missing,
}

/// The Bazel tests among `labels` that may hold the test `name`, each with the test's path in it.
///
/// The names are `cargo_package`'s: `<package>_unit_test` and `<package>_bin_unit_test` hold a
/// package's unit tests and `<file>_test` those of `tests/<file>.rs`; xtask's own targets leave
/// out the package and the `_test`, and split its unit tests by what they read, as
/// `unit_test_<part>` (`xtask/BUILD.bazel`).
#[must_use]
pub fn candidates<'text>(name: &'text str, labels: &[&'text str]) -> Vec<(&'text str, &'text str)> {
    let Some((crate_name, path)) = name.split_once("::") else { return Vec::new() };
    let mut found = Vec::new();
    for label in labels {
        let Some((directory, target)) =
            label.strip_prefix("//").and_then(|text| text.split_once(':'))
        else {
            continue;
        };
        let package = directory.rsplit('/').next().unwrap_or(directory);
        if package.replace('-', "_") != crate_name {
            continue;
        }
        let own = target.strip_prefix(package).and_then(|rest| rest.strip_prefix('_'));
        let kind = own.unwrap_or(target);
        if ["unit_test", "bin_unit_test"].contains(&kind) || kind.starts_with("unit_test_") {
            found.push((*label, path));
        }
        if let Some((file, inner)) = path.split_once("::")
            && (target == file || target.strip_suffix("_test") == Some(file))
        {
            found.push((*label, inner));
        }
    }
    assert!(found.len() <= 2 * labels.len(), "each label counts once per kind of target");
    found
}

/// What `log`, the output of one or more libtest runs or of `bazel/xtask_test.sh`, says of the
/// test `path`.
#[must_use]
pub fn reported(log: &str, path: &str) -> Reported {
    assert!(!path.is_empty(), "a test has a name");
    let mut state = Reported::Missing;
    for line in log.lines() {
        let named = line.strip_prefix("test ").and_then(|rest| rest.strip_prefix(path));
        let Some(rest) = named else { continue };
        let outcome = rest.strip_prefix(" - should panic").unwrap_or(rest);
        if outcome == " ... ok" {
            return Reported::Passed;
        }
        if outcome.starts_with(" ... ignored") {
            state = Reported::Ignored;
        }
    }
    state
}

/// The error for the acceptance name `name`, which no log reports as passed: `state` says whether
/// one reports it as ignored.
fn not_run(name: &str, state: Reported) -> String {
    assert_ne!(state, Reported::Passed, "`{name}` passed");
    let why = match state {
        Reported::Ignored => "the test of that name is `#[ignore]`d",
        Reported::Passed | Reported::Missing => "no test that ran has that name",
    };
    format!(
        "`{name}` names no test that ran: {why} (`<crate>::<module path>::<test>`, or \
         `<crate>::<test target>::...` for a file under tests/)"
    )
}

/// True for the characters of a Rust path, so that a name is no option of the test program.
fn is_plain(path: &str) -> bool {
    let character = |byte: u8| byte.is_ascii_alphanumeric() || b"_:".contains(&byte);
    !path.is_empty() && path.bytes().all(character)
}

/// What setting `passes` needs from a test runner.
pub trait Acceptance {
    /// For each task, in order: `Ok(())` if every one of its acceptance tests ran and passed,
    /// or why not.
    ///
    /// # Errors
    ///
    /// When the tests cannot be listed at all.
    fn check(&self, tasks: &[&Task]) -> Result<Vec<Result<(), String>>, String>;
}

/// [`Acceptance`] through Bazel, and through cargo in `lints/`, in the checkout at `root`.
#[derive(Debug, Clone)]
pub struct Runner {
    /// The checkout whose tests run.
    root: PathBuf,
    /// The gate whose configuration the tests run in.
    gate: Gate,
}

impl Runner {
    /// Runs the tests of the checkout at `root` as `gate` does.
    #[must_use]
    pub fn new(root: &Path, gate: Gate) -> Self {
        Self { root: root.to_path_buf(), gate }
    }

    /// A run of `program` in `directory`, without the variables of [`WITHHELD`]. Its errors go to
    /// this process's.
    fn command(program: impl AsRef<OsStr>, directory: &Path) -> Command {
        let mut command = Command::new(program);
        let _: &mut Command = command.current_dir(directory).stderr(Stdio::inherit());
        for variable in WITHHELD {
            let _: &mut Command = command.env_remove(variable);
        }
        command
    }

    /// The labels of the workspace's Bazel tests, one a line.
    fn labels(&self) -> Result<String, String> {
        let mut query = Self::command(self.root.join(BAZEL), &self.root);
        let output = query
            .args(["query", "--noshow_progress", TESTS_QUERY])
            .output()
            .map_err(|error| format!("cannot run {BAZEL}: {error}"))?;
        if !output.status.success() {
            return Err(format!("`{BAZEL} query` failed; its output is above"));
        }
        String::from_utf8(output.stdout).map_err(|_| "Bazel printed invalid UTF-8".to_owned())
    }

    /// Runs the acceptance tests `names` of `task` through Bazel: every target that may hold one,
    /// then a look for each name in their logs.
    fn run_bazel(&self, task: &Task, names: &[&str], labels: &[&str]) -> Result<(), String> {
        assert!(!names.is_empty(), "a run is of some test");
        let mut targets: Vec<&str> = Vec::new();
        for name in names {
            let holding = candidates(name, labels);
            if holding.is_empty() {
                return Err(not_run(name, Reported::Missing));
            }
            targets.extend(holding.iter().map(|(label, _)| *label));
        }
        targets.sort_unstable();
        targets.dedup();
        let mut test = Self::command(self.root.join(BAZEL), &self.root);
        let status = test
            .arg("test")
            .args(self.gate.flags())
            .args(&targets)
            .stdout(Stdio::from(io::stderr()))
            .status()
            .map_err(|error| format!("cannot run {BAZEL}: {error}"))?;
        if !status.success() {
            return Err(format!(
                "the acceptance tests of `{}` failed in {}; Bazel's output is above",
                task.identifier,
                targets.join(" ")
            ));
        }
        for name in names {
            let state = self.logged(name, labels)?;
            if state != Reported::Passed {
                return Err(not_run(name, state));
            }
        }
        Ok(())
    }

    /// What the logs of the targets among `labels` that may hold the test `name` say of it: that
    /// it passed if one says so, else that it is ignored if one says so.
    fn logged(&self, name: &str, labels: &[&str]) -> Result<Reported, String> {
        let mut state = Reported::Missing;
        for (label, path) in candidates(name, labels) {
            let told = reported(&self.log(label)?, path);
            if told == Reported::Passed {
                return Ok(told);
            }
            if told == Reported::Ignored {
                state = told;
            }
        }
        assert_ne!(state, Reported::Passed, "a pass returns at once");
        Ok(state)
    }

    /// The log that Bazel left of the test `label`, which passed.
    fn log(&self, label: &str) -> Result<String, String> {
        let path = label.trim_start_matches('/').replace(':', "/");
        assert!(!path.starts_with('/'), "a path below the logs: {path}");
        let file = self.root.join(LOGS).join(path).join("test.log");
        let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Runs the acceptance tests `names` of `task`, all of them in the library of `lints/`,
    /// through cargo, each by its exact name.
    fn run_lints(&self, task: &Task, names: &[&str]) -> Result<(), String> {
        let mut paths = Vec::new();
        for name in names {
            let path = name.split_once("::").map(|(_, path)| path).filter(|path| is_plain(path));
            paths.push(path.ok_or_else(|| format!("`{name}` is not the path of a test"))?);
        }
        let mut test = Self::command("cargo", &self.root.join(LINTS));
        let output = test
            .args(["test", "--locked", "--lib", "--", "--exact"])
            .args(&paths)
            .output()
            .map_err(|error| format!("cannot run cargo in {LINTS}/: {error}"))?;
        let log = String::from_utf8_lossy(&output.stdout);
        eprint!("{log}");
        if !output.status.success() {
            return Err(format!(
                "the acceptance tests of `{}` failed in {LINTS}/; cargo's output is above",
                task.identifier
            ));
        }
        for (name, path) in names.iter().zip(&paths) {
            let state = reported(&log, path);
            if state != Reported::Passed {
                return Err(not_run(name, state));
            }
        }
        Ok(())
    }

    /// Runs `task`'s acceptance tests: each name must name a test, and every test must pass.
    fn run(&self, task: &Task, labels: &[&str]) -> Result<(), String> {
        let in_lints = |name: &&str| name.split("::").next() == Some(LINTS_CRATE);
        let names = task.acceptance.iter().map(String::as_str);
        let (lints, bazel): (Vec<&str>, Vec<&str>) = names.partition(in_lints);
        assert_eq!(lints.len() + bazel.len(), task.acceptance.len(), "each name runs once");
        if !bazel.is_empty() {
            self.run_bazel(task, &bazel, labels)?;
        }
        if !lints.is_empty() {
            self.run_lints(task, &lints)?;
        }
        Ok(())
    }
}

impl Acceptance for Runner {
    fn check(&self, tasks: &[&Task]) -> Result<Vec<Result<(), String>>, String> {
        if tasks.is_empty() {
            return Ok(Vec::new());
        }
        let listed = self.labels()?;
        let labels: Vec<&str> = listed.lines().collect();
        let verdicts: Vec<Result<(), String>> =
            tasks.iter().map(|task| self.run(task, &labels)).collect();
        Ok(verdicts)
    }
}

#[cfg(test)]
mod tests {
    use super::{Gate, Reported, candidates, is_plain, not_run, reported};

    /// Labels in the forms that `cargo_package` and `xtask/BUILD.bazel` give their tests.
    const LABELS: [&str; 10] = [
        "//:tidy_sources",
        "//apps/viewer-core:scene_test",
        "//apps/viewer-core:viewer-core_bin_unit_test",
        "//apps/viewer-core:viewer-core_doc_test",
        "//apps/viewer-core:viewer-core_unit_test",
        "//crates/solver:restart_test",
        "//crates/solver:solver_unit_test",
        "//xtask:task_commands",
        "//xtask:unit_test",
        "//xtask:unit_test_tree",
    ];

    // Goal: a name's candidates are its package's unit tests, where its path is all after the
    // crate, and the integration test that its second part names, where it is the rest; never a
    // doc test, another package's test, or a target whose name only starts alike.
    #[test]
    fn a_name_finds_the_targets_that_may_hold_it() {
        let restart = candidates("solver::restart::resumes", &LABELS);
        let unit = ("//crates/solver:solver_unit_test", "restart::resumes");
        assert_eq!(restart, [("//crates/solver:restart_test", "resumes"), unit]);
        let scene = candidates("viewer_core::scene::draws", &LABELS);
        let of_core = [
            ("//apps/viewer-core:scene_test", "draws"),
            ("//apps/viewer-core:viewer-core_bin_unit_test", "scene::draws"),
            ("//apps/viewer-core:viewer-core_unit_test", "scene::draws"),
        ];
        assert_eq!(scene, of_core, "`-` is written `_`");
        let xtask = candidates("xtask::task_commands::a::b", &LABELS);
        let of_xtask = [
            ("//xtask:task_commands", "a::b"),
            ("//xtask:unit_test", "task_commands::a::b"),
            ("//xtask:unit_test_tree", "task_commands::a::b"),
        ];
        assert_eq!(xtask, of_xtask, "xtask's own target names");
        let short = candidates("solver::restart", &LABELS);
        assert_eq!(short, [("//crates/solver:solver_unit_test", "restart")], "a unit test");
        for none in ["gone::a::b", "solver", "solve::restart::resumes", "tidy_sources::a"] {
            assert_eq!(candidates(none, &LABELS), [], "{none}");
        }
    }

    // Goal: only a line that says that the test of exactly this name passed counts: not a longer,
    // shorter or failed one, and an ignored one is told apart from a missing one.
    #[test]
    fn a_log_reports_a_test_by_its_exact_name() {
        let log = "running 5 tests\ntest a::good ... ok\ntest a::loud - should panic ... ok\n\
                   test a::slow ... ignored, takes minutes\ntest a::bad ... FAILED\n\
                   test b::a::inner ... ok\n\ntest result: ok. 3 passed; 0 failed\n";
        assert_eq!(reported(log, "a::good"), Reported::Passed);
        assert_eq!(reported(log, "a::loud"), Reported::Passed, "libtest marks `should_panic`");
        assert_eq!(reported(log, "a::slow"), Reported::Ignored);
        for missing in ["a::bad", "a::goo", "a::good::x", "a", "a::inner", "result:"] {
            assert_eq!(reported(log, missing), Reported::Missing, "{missing}");
        }
        assert!(not_run("x::a::slow", Reported::Ignored).contains("`#[ignore]`d"), "says why");
        let missing = not_run("x::a::gone", Reported::Missing);
        assert!(missing.contains("`x::a::gone` names no test that ran"), "{missing}");
    }

    // Goal: the tests run in the configuration of the gate, whose results Bazel then has, and
    // only CI refuses a stale `MODULE.bazel.lock`.
    #[test]
    fn the_flags_are_the_gate_s() {
        assert_eq!(Gate::Full.flags(), ["--config=check", "--config=ci"]);
        assert_eq!(Gate::Local.flags(), ["--config=check"]);
    }

    // Goal: a name that cargo's test program could read as an option is no test's path.
    #[test]
    fn only_paths_reach_the_test_program() {
        assert!(is_plain("recursion::case_1"), "a path");
        for odd in ["", "--ignored", "a b", "a|b", "a/b"] {
            assert!(!is_plain(odd), "{odd:?}");
        }
    }
}
