//! `cargo xtask` checks the checkout it runs in, not the one it was compiled in.
//!
//! A caching `rustc-wrapper` such as sccache can hand one worktree the xtask binary built in
//! another. A root compiled in with `env!("CARGO_MANIFEST_DIR")` then names the other tree.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::{env, fs, process};

/// The source file, relative to the root, that gets the planted violation.
const PLANTED_FILE: &str = "crates/solver/src/lib.rs";

/// The files a synthetic workspace needs for tidy to reach its source rules, with their text,
/// and a committed `docs/RULES.md`, which no real checkout holds (ADR-20261201-1517). Tidy
/// reports that and other faults of the skeleton as violations; the test only looks for the
/// planted one and the committed document.
const SKELETON: [(&str, &str); 6] = [
    ("Cargo.toml", "[workspace]\nmembers = [\"crates/solver\"]\n"),
    ("xtask/Cargo.toml", "[package]\nname = \"xtask\"\n"),
    ("xtask/expect-budget.txt", "0\n"),
    ("docs/TIGER_STYLE.md", "# TigerStyle\n"),
    ("docs/RULES.md", "A committed copy of the rules document.\n"),
    ("crates/solver/Cargo.toml", "[package]\nname = \"solver\"\n"),
];

/// A synthetic workspace under the temporary directory, removed on drop, also when a setup
/// step panics first. Built from scratch, so it never depends on stray files in a checkout.
struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str, source: &str) -> Self {
        let root = env::temp_dir().join(format!("nami-root-{name}-{}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("a stale workspace is removable");
        }
        let workspace = Self(root);
        fs::create_dir_all(workspace.0.join("docs/design")).expect("temp is writable");
        for (relative, text) in SKELETON.iter().chain([(PLANTED_FILE, source)].iter()) {
            let file = workspace.0.join(relative);
            fs::create_dir_all(file.parent().expect("a file has a parent")).expect("writable");
            fs::write(&file, text).expect("temp is writable");
        }
        workspace
    }

    /// Runs the built `xtask tidy` from `relative` inside the workspace. Returns its stderr.
    fn tidy_from(&self, relative: &str) -> String {
        let output = self.run_from(relative, &["tidy"]);
        String::from_utf8(output.stderr).expect("tidy reports in UTF-8")
    }

    /// Runs the built `xtask` with `arguments` from `relative` inside the workspace.
    fn run_from(&self, relative: &str, arguments: &[&str]) -> Output {
        assert!(!arguments.is_empty(), "xtask needs a command");
        let binary = env::var_os("CARGO_BIN_EXE_xtask")
            .expect("cargo and nextest set CARGO_BIN_EXE_xtask when they run a test");
        let directory = self.0.join(relative);
        assert!(directory.is_dir(), "xtask starts in a directory of the workspace");
        Command::new(binary).args(arguments).current_dir(directory).output().expect("xtask starts")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Removal is best effort: a failed removal must not hide the test's own failure, so it
        // is reported, not raised.
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove the scratch workspace {}: {error}", self.0.display());
        }
    }
}

/// True if one line of `stderr` reports a debt marker in the planted file.
fn reports_planted_marker(stderr: &str) -> bool {
    let prefix = format!("{PLANTED_FILE}:");
    stderr.lines().any(|line| line.starts_with(&prefix) && line.contains("debt-marker"))
}

// Goal: a root manifest that starts with a byte order mark, which cargo accepts, is still the
// workspace root: `xtask tidy` runs and checks the workspace instead of panicking. Method: the
// control workspace, with the mark before its first line `[workspace]`. Tidy reports the
// skeleton's committed `docs/RULES.md`, which shows that it got past reading the root.
#[test]
fn a_byte_order_mark_does_not_hide_the_workspace() {
    let marked = Workspace::new("mark", "//! Solver.\n");
    let manifest = marked.0.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).expect("the skeleton has a manifest");
    assert!(text.starts_with("[workspace]\n"), "the mark goes before `[workspace]`");
    fs::write(&manifest, format!("\u{feff}{text}")).expect("temp is writable");
    let stderr = marked.tidy_from("crates/solver");
    assert!(!stderr.contains("must declare [workspace]"), "no panic: {stderr}");
    assert!(
        stderr.lines().any(|line| line.starts_with("docs/RULES.md:0: error[rules-doc]")),
        "tidy checks the workspace: {stderr}"
    );
}

// Goal: `xtask tidy`, started inside a workspace, checks that workspace. Method: build two
// synthetic workspaces in the temp dir, one with a debt marker planted in a member crate and a
// control without it, and run the built binary from the member crate of each. Only the first
// may report the marker. A root compiled into the binary would check the checkout the binary
// was built in instead, which lacks the marker, so the first run would not report it.
#[test]
fn tidy_checks_the_workspace_around_the_current_directory() {
    let marker = concat!("TO", "DO");
    let planted = Workspace::new("planted", &format!("//! Solver.\n// {marker}: planted\n"));
    let control = Workspace::new("control", "//! Solver.\n");

    let planted_stderr = planted.tidy_from("crates/solver");
    assert!(
        reports_planted_marker(&planted_stderr),
        "tidy must report the planted marker: {planted_stderr}"
    );
    let control_stderr = control.tidy_from("crates/solver");
    assert!(
        !reports_planted_marker(&control_stderr),
        "the control has no marker: {control_stderr}"
    );
    // The control relies on the skeleton's committed docs/RULES.md: only a synthetic tree
    // holds one, so this line proves tidy checked the control, not the checkout it was built
    // in, and got past reading the workspace.
    assert!(
        control_stderr.lines().any(|line| line.starts_with("docs/RULES.md:0: error[rules-doc]")),
        "tidy must report the control's committed docs/RULES.md: {control_stderr}"
    );
}

// Goal: `xtask tidy --part` reports the violations of its part and fails on them, and refuses a
// name that is not a part. Method: the planted workspace's debt marker is in a source file, so
// `--part sources` must report it and exit non-zero; `--part bogus` must exit non-zero and name
// the parts. A `tidy --part` that checked nothing, or exited 0, would pass a broken tree.
#[test]
fn tidy_part_reports_and_fails_on_its_violations() {
    let marker = concat!("TO", "DO");
    let planted = Workspace::new("part", &format!("//! Solver.\n// {marker}: planted\n"));

    let sources = planted.run_from("crates/solver", &["tidy", "--part", "sources"]);
    let report = String::from_utf8(sources.stderr).expect("tidy reports in UTF-8");
    assert!(reports_planted_marker(&report), "--part sources reports the marker: {report}");
    assert!(!sources.status.success(), "--part sources fails on the marker: {report}");

    let bogus = planted.run_from("crates/solver", &["tidy", "--part", "bogus"]);
    let refusal = String::from_utf8(bogus.stderr).expect("tidy reports in UTF-8");
    assert!(!bogus.status.success(), "an unknown part fails: {refusal}");
    assert!(refusal.contains("sources, documents or references"), "names the parts: {refusal}");
}
