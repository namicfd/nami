//! The stop gate, the session-start hook, `protected`, and the command-line dispatch of `adr`
//! and `fmt`, run against real git checkouts.
//!
//! Each test builds a throwaway checkout that is a workspace root to the hooks and to `xtask`
//! alike: it has a `Cargo.toml` that declares `[workspace]` and an `xtask/Cargo.toml`, and git
//! ignores its `target/`.
#![cfg(unix)]

use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::{env, fs, iter, process, slice};

use xtask::hook::{Gate, base_trees, gate_decision, gate_state, tree_fingerprint};
use xtask::issue::github::{Comment, Edits, GitHub, Issue, LabelEvent};
use xtask::pull_request::{Description, body_problems, changed_protected};

/// A stand-in for `just`: it records its arguments and the toolchain overrides it inherits, and
/// fails while `violation.txt` exists.
const FAKE_JUST: &str = r#"#!/bin/sh
mkdir -p target
echo "$*" >> target/just-calls
echo "$RUSTUP_TOOLCHAIN|$RUSTUP_TOOLCHAIN_SOURCE" >> target/just-environment
if [ -e violation.txt ]; then
    echo "error: violation.txt must not exist"
    exit 1
fi
"#;

/// A stand-in for `cargo`: it records where it runs, the toolchain overrides it inherits and its
/// arguments, then runs the xtask under test, as `cargo xtask` would. While `broken-xtask`
/// exists it fails like an xtask that does not build; while `missing-toolchain` exists, like
/// rustup without the pinned toolchain; while `old-xtask` exists, like an xtask from before
/// `tidy --file`. While `worktree-flags-everything` or `worktree-passes-everything` exists, it
/// stands for a worktree whose own rules disagree with the project's: every file breaks a rule,
/// or none does.
const FAKE_CARGO: &str = r#"#!/bin/sh
mkdir -p target
echo "$PWD|$RUSTUP_TOOLCHAIN|$RUSTUP_TOOLCHAIN_SOURCE|$*" >> target/cargo-calls
if [ -e broken-xtask ]; then
    echo "error: could not compile xtask" >&2
    exit 101
fi
if [ -e missing-toolchain ]; then
    echo "error: toolchain 'pinned' is not installed" >&2
    exit 1
fi
if [ -e old-xtask ]; then
    echo "usage: cargo xtask tidy [--root <dir> [--policy <dir>]] | rules [--write]" >&2
    exit 1
fi
if [ -e worktree-flags-everything ]; then
    echo "$4:0: error[worktree-only]: a rule that only this worktree has" >&2
    exit 2
fi
if [ -e worktree-passes-everything ]; then
    exit 0
fi
shift
exec "$NAMI_TEST_XTASK" "$@"
"#;

/// A stand-in for `rustfmt`: it records where it runs, the toolchain overrides it inherits and
/// its arguments, and "formats" stdin by putting a line in front that names the toolchain it ran
/// with: a `+<toolchain>` first argument, as rustup ranks it first, else `RUSTUP_TOOLCHAIN`, else
/// the placeholder text `the pinned toolchain`. The edit hook always passes `+<nightly>`, so the
/// tests see only the first. If `rustfmt-fails` exists, it removes it and fails once, like a run
/// that did not finish.
const FAKE_RUSTFMT: &str = r#"#!/bin/sh
mkdir -p target
echo "$PWD|$RUSTUP_TOOLCHAIN|$RUSTUP_TOOLCHAIN_SOURCE|$*" >> target/rustfmt-calls
case "$1" in
    +*) toolchain="${1#+}" ;;
    *) toolchain="${RUSTUP_TOOLCHAIN:-the pinned toolchain}" ;;
esac
if [ -e rustfmt-fails ]; then
    rm rustfmt-fails
    echo "error: rustfmt with $toolchain did not finish" >&2
    exit 1
fi
echo "// Formatted by $toolchain."
cat
"#;

/// The nightly that every scratch checkout pins in `lints/rust-toolchain.toml`, and that the edit
/// hook therefore formats with.
const SCRATCH_NIGHTLY: &str = "nightly-2000-01-01";

/// Runs git in `directory` with a fixed identity and without the user's hooks or signing.
fn git_output(directory: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=nami-test", "-c", "user.email=nami-test@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
        .args(arguments)
        .current_dir(directory)
        .output()
        .expect("git starts");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {arguments:?} failed: {stderr}");
    String::from_utf8(output.stdout).expect("git prints UTF-8").trim().to_owned()
}

fn git(directory: &Path, arguments: &[&str]) {
    let _stdout = git_output(directory, arguments);
}

/// Whether a stop payload says that an earlier stop hook already blocked: its
/// `stop_hook_active`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopHook {
    /// `stop_hook_active` is false.
    Inactive,
    /// `stop_hook_active` is true.
    Active,
}

/// What one run of the built `xtask` did: its exit code and its stderr.
struct Ran {
    code: Option<i32>,
    stderr: String,
}

/// A throwaway directory with a checkout on `main` and a fake `just`. Removed on drop.
struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let directory = env::temp_dir().join(format!("nami-{name}-{}", process::id()));
        if directory.exists() {
            fs::remove_dir_all(&directory).expect("a stale scratch directory is removable");
        }
        let scratch = Self { directory };
        scratch.write(".gitignore", "/target/\n");
        scratch.write("rust-toolchain.toml", "[toolchain]\n");
        let nightly = format!("[toolchain]\nchannel = \"{SCRATCH_NIGHTLY}\"\n");
        scratch.write("lints/rust-toolchain.toml", &nightly);
        scratch.write("Cargo.toml", "[workspace]\n");
        scratch.write("xtask/Cargo.toml", "[package]\n");
        scratch.git(&["init", "--quiet", "--initial-branch=main"]);
        scratch.commit("base");
        fs::create_dir_all(scratch.directory.join("bin"))
            .expect("the scratch directory is writable");
        let tools = [("just", FAKE_JUST), ("cargo", FAKE_CARGO), ("rustfmt", FAKE_RUSTFMT)];
        for (tool_name, script) in tools {
            let tool = scratch.directory.join("bin").join(tool_name);
            fs::write(&tool, script).expect("the scratch directory is writable");
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).expect("it is ours");
        }
        scratch
    }

    /// A second worktree of the checkout, on a new branch `name` that starts at `HEAD`.
    fn worktree(&self, name: &str) -> PathBuf {
        let path = self.directory.join(name);
        let path_text = path.to_str().expect("the path is UTF-8");
        self.git(&["worktree", "add", "--quiet", "-b", name, path_text]);
        fs::canonicalize(path).expect("the worktree exists")
    }

    /// A second worktree of the checkout with a detached `HEAD` at `HEAD`, as `review-pr` checks
    /// out a fork's pull request.
    fn detached_worktree(&self, name: &str) -> PathBuf {
        let path = self.directory.join(name);
        let path_text = path.to_str().expect("the path is UTF-8");
        self.git(&["worktree", "add", "--quiet", "--detach", path_text, "HEAD"]);
        fs::canonicalize(path).expect("the worktree exists")
    }

    fn root(&self) -> PathBuf {
        self.directory.join("checkout")
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.root().join(path);
        let parent = file.parent().expect("a file has a parent");
        fs::create_dir_all(parent).expect("the scratch directory is writable");
        fs::write(&file, text).expect("the scratch directory is writable");
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root().join(path)).unwrap_or_default()
    }

    fn git(&self, arguments: &[&str]) {
        git(&self.root(), arguments);
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", message]);
    }

    fn head_tree(&self) -> String {
        git_output(&self.root(), &["rev-parse", "HEAD^{tree}"])
    }

    /// Records `HEAD` as `origin/main`, as a fetch does once CI checked `HEAD` and it merged.
    fn fetch_head_as_main(&self) {
        self.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    }

    /// Runs `xtask hook <event>` in the checkout, as `.claude/settings.json` does in the project
    /// directory, with `payload` on stdin and the fake `just` and `cargo` first on `PATH`.
    fn hook(&self, event: &str, payload: &str, environment: &[(&str, &Path)]) -> Output {
        // Read at run time, not with `env!`: under sccache a compile-time path can name the
        // binary of another worktree.
        let xtask = env::var_os("CARGO_BIN_EXE_xtask")
            .expect("cargo and nextest set CARGO_BIN_EXE_xtask when they run a test");
        let mut child = Command::new(&xtask)
            .args(["hook", event])
            .current_dir(self.root())
            .env("PATH", self.path())
            .env("NAMI_TEST_XTASK", &xtask)
            .env_remove("CLAUDE_PROJECT_DIR")
            .envs(environment.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("xtask starts");
        let mut stdin = child.stdin.take().expect("stdin is piped");
        stdin.write_all(payload.as_bytes()).expect("xtask reads its payload");
        drop(stdin);
        child.wait_with_output().expect("xtask finishes")
    }

    /// The `PATH` with the fake `just` and `cargo` first.
    fn path(&self) -> String {
        let path = env::var("PATH").expect("PATH is set");
        format!("{}:{path}", self.directory.join("bin").display())
    }

    /// Stops the agent of the session `session_id`, if any, in the checkout, with the payload's
    /// `stop_hook_active` as `stop_hook` says.
    fn stop(&self, session_id: Option<&str>, stop_hook: StopHook) -> Ran {
        let session = session_id.map_or_default(|known| format!(r#""session_id":"{known}","#));
        let root = self.root();
        let stop_hook_active = stop_hook == StopHook::Active;
        let payload = format!(
            r#"{{{session}"cwd":"{}","stop_hook_active":{stop_hook_active}}}"#,
            root.display()
        );
        let output = self.hook("stop", &payload, &[]);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        Ran { code: output.status.code(), stderr }
    }

    /// How often the gate ran: the fake `just` writes one line per call.
    fn gate_runs(&self) -> usize {
        self.read("target/just-calls").lines().count()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.directory) {
            eprintln!("cannot remove {}: {error}", self.directory.display());
        }
    }
}

// Goal: the fingerprint names the working state, whether it is committed or not. Method: in a
// real checkout, compare it with the tree of `HEAD` when clean, after ignored and untracked
// files appear, and after a commit, when it must equal the value from before the commit.
#[test]
fn fingerprint_names_the_working_state() {
    let scratch = Scratch::new("fingerprint");
    let root = scratch.root();
    let clean = tree_fingerprint(&root).expect("git names a clean state");
    assert_eq!(clean, scratch.head_tree(), "a clean checkout is the tree of HEAD");
    scratch.write("target/debug/build.log", "ignored\n");
    assert_eq!(tree_fingerprint(&root), Some(clean.clone()), "ignored files do not count");

    scratch.write("src/new.rs", "fn new() {}\n");
    let stored = tree_fingerprint(&root).expect("git names a changed state");
    assert_ne!(stored, clean, "an untracked file changes the state");
    let status = git_output(&root, &["status", "--porcelain"]);
    assert_eq!(status, "?? src/", "the checkout's own index is untouched");

    scratch.commit("add new.rs");
    assert_eq!(tree_fingerprint(&root), Some(stored.clone()), "a commit keeps the state");
    assert_eq!(stored, scratch.head_tree(), "and the state is now the tree of HEAD");

    scratch.write("xtask/Cargo.toml", "changed\n");
    let modified = tree_fingerprint(&root).expect("git names a modified state");
    assert_ne!(modified, stored, "a modified tracked file changes the state");
    fs::remove_file(root.join("xtask/Cargo.toml")).unwrap();
    let deleted = tree_fingerprint(&root).expect("git names a state with a deletion");
    assert_ne!(deleted, modified, "a deleted tracked file changes the state");
    assert_ne!(deleted, stored, "and it is not the committed state either");

    let leftovers = fs::read_dir(root.join("target/stop-gate")).unwrap().count();
    assert_eq!(leftovers, 0, "the scratch index is removed after use");
    assert_eq!(tree_fingerprint(&scratch.directory), None, "outside a repository: no state");
}

// Goal: the run-or-skip decision on real states. Method: walk a checkout through the workflow:
// the unchanged base is skipped; committed work runs the gate, which is the case the old hook
// missed; the same state is skipped once it has passed; new work runs the gate again.
#[test]
fn committed_work_runs_the_gate_until_it_passes() {
    let scratch = Scratch::new("decision");
    let root = scratch.root();
    let decide = |passed: Option<&str>| {
        gate_decision(tree_fingerprint(&root).as_deref(), &base_trees(&root), passed)
    };
    assert_eq!(base_trees(&root), Vec::<String>::new(), "`main` is not its own base");
    assert_eq!(decide(None), Gate::Run, "so work on `main` is checked");

    scratch.fetch_head_as_main();
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    let start = scratch.head_tree();
    assert_eq!(base_trees(&root), [start.clone(), start], "both bases are where `work` started");
    assert_eq!(decide(None), Gate::Skip, "nothing changed since `main`");

    scratch.write("src/new.rs", "fn new() {}\n");
    scratch.commit("work");
    assert_eq!(git_output(&root, &["status", "--porcelain"]), "", "the work is committed");
    assert!(!base_trees(&root).contains(&scratch.head_tree()), "the base stays behind");
    assert_eq!(decide(None), Gate::Run, "committed work is checked");

    let passed = tree_fingerprint(&root);
    assert_eq!(decide(passed.as_deref()), Gate::Skip, "a passing state is not checked again");
    scratch.write("src/more.rs", "fn more() {}\n");
    assert_eq!(decide(passed.as_deref()), Gate::Run, "new work is checked");
}

// Goal: without a local `main` the base is `origin/main`, and on `main` it is `origin/main`
// too, so that commits made directly on `main` are checked. Method: a clone of a checkout
// whose `HEAD` is a work branch has only `origin/main` at first.
#[test]
fn base_falls_back_to_origin_main() {
    let scratch = Scratch::new("base");
    let main_tree = scratch.head_tree();
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    scratch.write("src/new.rs", "fn new() {}\n");
    scratch.commit("work");
    let clone = scratch.directory.join("clone");
    scratch.git(&["clone", "--quiet", ".", clone.to_str().expect("the path is UTF-8")]);
    let branches = git_output(&clone, &["branch", "--format=%(refname:short)"]);
    assert_eq!(branches, "work", "the clone has no local `main`");
    assert_eq!(base_trees(&clone), slice::from_ref(&main_tree), "the base is `origin/main`");

    git(&clone, &["switch", "--quiet", "main"]);
    assert_eq!(base_trees(&clone), slice::from_ref(&main_tree), "on `main` too");
    fs::write(clone.join("direct.rs"), "fn direct() {}\n").unwrap();
    git(&clone, &["add", "--all"]);
    git(&clone, &["commit", "--quiet", "--message", "directly on main"]);
    assert_eq!(base_trees(&clone), [main_tree], "a commit on `main` does not move the base");
    let fingerprint = tree_fingerprint(&clone);
    let decision = gate_decision(fingerprint.as_deref(), &base_trees(&clone), None);
    assert_eq!(decision, Gate::Run, "so a commit on `main` is checked");
}

// Goal: a commit on local `main` that `origin/main` lacks is no base, since CI never saw it, so
// a branch switched from it runs the gate; once `origin/main` contains it, it is a base. Without
// `origin/main`, local `main` gives no base either. Method: commit on `main` in a checkout whose
// `origin/main` stays at the first commit, then switch to a new branch.
#[test]
fn a_commit_only_on_local_main_is_no_base() {
    let scratch = Scratch::new("local-main");
    let root = scratch.root();
    let decide = || gate_decision(tree_fingerprint(&root).as_deref(), &base_trees(&root), None);
    scratch.git(&["switch", "--quiet", "--create", "unfetched"]);
    assert_eq!(base_trees(&root), Vec::<String>::new(), "no `origin/main`, no base");
    assert_eq!(decide(), Gate::Run, "so even the unchanged start is checked");

    scratch.git(&["switch", "--quiet", "main"]);
    scratch.fetch_head_as_main();
    let checked = scratch.head_tree();
    scratch.write("crates/base/src/x.rs", "fn x() {}\n");
    scratch.commit("only on local main");
    let unchecked = scratch.head_tree();
    scratch.git(&["switch", "--quiet", "--create", "fix"]);
    assert_eq!(tree_fingerprint(&root), Some(unchecked.clone()), "the state is the new commit");
    assert_eq!(base_trees(&root), [checked], "only the merge base with `origin/main` counts");
    assert_eq!(decide(), Gate::Run, "so the commit made on `main` is checked");

    scratch.fetch_head_as_main();
    assert_eq!(base_trees(&root), [unchecked.clone(), unchecked], "both bases, once fetched");
    assert_eq!(decide(), Gate::Skip, "a commit that `origin/main` holds is known good");
}

// Goal: a worktree that changed nothing since `origin/main` may stop without the gate while
// local `main` lags behind `origin/main`, and work on top of it still runs the gate. Method: a
// clone whose `origin/main` moves on with a fetch while its local `main` stays behind, with
// `work` started from `origin/main`.
#[test]
fn an_unchanged_worktree_is_skipped_while_main_lags() {
    let scratch = Scratch::new("lagging");
    let old_tree = scratch.head_tree();
    let clone = scratch.directory.join("clone");
    scratch.git(&["clone", "--quiet", ".", clone.to_str().expect("the path is UTF-8")]);
    scratch.write("src/moved.rs", "fn moved() {}\n");
    scratch.commit("main moves on");
    let new_tree = scratch.head_tree();
    git(&clone, &["fetch", "--quiet", "origin"]);
    git(&clone, &["switch", "--quiet", "--create", "work", "origin/main"]);
    let bases = base_trees(&clone);
    assert_eq!(bases, [old_tree, new_tree.clone()], "both bases, local `main` first");
    assert_eq!(tree_fingerprint(&clone), Some(new_tree), "nothing changed since `origin/main`");
    let decide = || gate_decision(tree_fingerprint(&clone).as_deref(), &base_trees(&clone), None);
    assert_eq!(decide(), Gate::Skip, "so the stop is not gated");
    fs::write(clone.join("work.rs"), "fn work() {}\n").unwrap();
    assert_eq!(decide(), Gate::Run, "new work is checked");
}

// Goal: the stop hook is a real gate, end to end. Method: pipe Stop payloads into the xtask
// binary, in a checkout whose fake `just` fails while `violation.txt` exists. The unchanged base
// may stop. A committed violation blocks three times, whatever `stop_hook_active` says; the
// fourth stop gives up with exit code 1; then the count starts again.
#[test]
fn stop_blocks_a_committed_violation_then_gives_up() {
    let scratch = Scratch::new("stop-blocks");
    scratch.fetch_head_as_main();
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    assert_eq!(
        scratch.stop(Some("s1"), StopHook::Inactive).code,
        Some(0),
        "the unchanged base may stop"
    );
    assert_eq!(scratch.gate_runs(), 0, "and the gate does not run for it");

    scratch.write("violation.txt", "x\n");
    scratch.commit("violation");
    for attempt in 1..=3 {
        let stop_hook = if attempt > 1 { StopHook::Active } else { StopHook::Inactive };
        let Ran { code, stderr } = scratch.stop(Some("s1"), stop_hook);
        assert_eq!(code, Some(2), "a failing gate blocks: {stderr}");
        assert!(stderr.contains(&format!("blocked stop {attempt} of 3")), "{stderr}");
        assert!(stderr.contains("violation.txt must not exist"), "the gate's output: {stderr}");
    }
    let other = scratch.stop(Some("s2"), StopHook::Inactive);
    assert_eq!(other.code, Some(2), "another session is blocked too: {}", other.stderr);
    assert!(other.stderr.contains("blocked stop 1 of 3"), "and counts for itself");

    let counter = scratch.root().join("target/stop-gate/attempts-s1");
    assert_eq!(fs::read_to_string(&counter).unwrap(), "3", "three failures are on record");
    let fourth = scratch.stop(Some("s1"), StopHook::Active);
    assert_eq!(fourth.code, Some(1), "the fourth failure gives up: {}", fourth.stderr);
    assert!(fourth.stderr.starts_with("STOP GATE STILL FAILING"), "{}", fourth.stderr);
    assert!(fourth.stderr.contains("The work is NOT done, and CI will reject it."), "loud");
    assert!(fourth.stderr.contains("violation.txt must not exist"), "the gate's output");
    assert!(!counter.exists(), "giving up clears the counter");

    assert_eq!(scratch.gate_runs(), 5, "every one of these stops ran the gate");
    assert_eq!(scratch.read("target/just-calls").lines().next(), Some("check dylint"));
    let fifth = scratch.stop(Some("s1"), StopHook::Active);
    assert_eq!(fifth.code, Some(2), "the next failure blocks again: {}", fifth.stderr);
    assert!(fifth.stderr.contains("blocked stop 1 of 3"), "and the count starts again");
}

// Goal: a passing state is recorded and not checked again, and a pass clears the session's
// counter. Method: fail once with an uncommitted violation, fix and commit, then stop three
// times: the first runs the gate, the second does not, the third runs it for new work.
#[test]
fn stop_does_not_recheck_a_passing_state() {
    let scratch = Scratch::new("stop-passes");
    let root = scratch.root();
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    scratch.write("violation.txt", "x\n");
    assert_eq!(scratch.stop(Some("s1"), StopHook::Inactive).code, Some(2), "a violation blocks");
    assert!(root.join("target/stop-gate/attempts-s1").exists(), "the failure is on record");

    fs::remove_file(root.join("violation.txt")).unwrap();
    scratch.write("src/new.rs", "fn new() {}\n");
    scratch.commit("work");
    let fixed = scratch.stop(Some("s1"), StopHook::Active);
    assert_eq!((fixed.code, fixed.stderr.as_str()), (Some(0), ""), "the fixed state passes");
    assert_eq!(scratch.gate_runs(), 2, "after the gate ran for it");
    assert!(!root.join("target/stop-gate/attempts-s1").exists(), "a pass clears the counter");
    assert_eq!(Some(scratch.read("target/stop-gate/passed")), tree_fingerprint(&root));

    assert_eq!(
        scratch.stop(Some("s1"), StopHook::Inactive).code,
        Some(0),
        "the same state may stop"
    );
    assert_eq!(scratch.stop(Some("s2"), StopHook::Inactive).code, Some(0), "in any session");
    assert_eq!(scratch.gate_runs(), 2, "and it is not checked again");
    assert_eq!(git_output(&root, &["status", "--porcelain"]), "", "the gate's state is ignored");

    scratch.write("src/more.rs", "fn more() {}\n");
    assert_eq!(scratch.stop(Some("s1"), StopHook::Inactive).code, Some(0), "new work passes");
    assert_eq!(scratch.gate_runs(), 3, "but only after the gate ran for it");
}

// Goal: without a session id there is no counter, and `stop_hook_active` is the fallback: the
// first failing stop blocks, the second gives up. Outside a nami checkout the hook does nothing.
#[test]
fn stop_without_a_session_follows_stop_hook_active() {
    let scratch = Scratch::new("stop-no-session");
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    scratch.write("violation.txt", "x\n");
    let first = scratch.stop(None, StopHook::Inactive);
    assert_eq!(first.code, Some(2), "the first failure blocks: {}", first.stderr);
    assert!(first.stderr.contains("blocked stop 3 of 3"), "and says it is the last block");
    let fallback = "(Not run with Bazel: the checkout has no `MODULE.bazel`.)";
    assert!(first.stderr.contains(fallback), "and why Bazel did not run: {}", first.stderr);
    let second = scratch.stop(None, StopHook::Active);
    assert_eq!(second.code, Some(1), "the second failure gives up: {}", second.stderr);
    assert!(second.stderr.starts_with("STOP GATE STILL FAILING"), "{}", second.stderr);
    let state: Vec<_> = fs::read_dir(scratch.root().join("target/stop-gate")).unwrap().collect();
    assert!(state.is_empty(), "no counter and no pass are stored: {state:?}");

    let outside = scratch.hook("stop", r#"{"session_id":"s1","cwd":"/"}"#, &[]);
    let outside_stderr = String::from_utf8_lossy(&outside.stderr);
    assert_eq!(outside.status.code(), Some(0), "not a nami checkout: {outside_stderr}");
    let note = "hook stop: no nami checkout was found around the session's directory, so this \
                stop was not gated\n";
    assert_eq!(outside_stderr, note, "the stop says that it was not gated");
    assert_eq!(scratch.gate_runs(), 2, "and the gate does not run for it");
}

// Goal: the session-start hook exports the session's ID, and puts cargo's tools on the
// session's `PATH` once, and only if they are missing; doctor findings go to stdout and do not
// fail the hook. Method: run the binary with a scratch env file. The scratch checkout pins no
// tools, so the doctor has findings.
#[test]
fn session_start_extends_path_and_reports_findings() {
    let scratch = Scratch::new("session-start");
    fs::remove_file(scratch.root().join("lints/rust-toolchain.toml")).expect("it pins a nightly");
    let env_file = scratch.directory.join("env");
    let home = env::var("HOME").expect("HOME is set");
    let payload = format!(r#"{{"session_id":"s1","cwd":"{}"}}"#, scratch.root().display());
    let start = |session_path: &str| {
        let environment = [
            ("CLAUDE_ENV_FILE", env_file.as_path()),
            ("NAMI_SESSION_PATH", Path::new(session_path)),
        ];
        scratch.hook("session-start", &payload, &environment)
    };

    let output = start(&format!("/usr/bin:{home}/.cargo/bin:/bin"));
    assert_eq!(output.status.code(), Some(0), "findings do not fail the hook");
    let session = "export NAMI_SESSION_ID=s1\n";
    let only_session = fs::read_to_string(&env_file).unwrap();
    assert_eq!(only_session, session, "a `PATH` that lists cargo's tools is left alone");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let findings: Vec<&str> = stdout.lines().collect();
    assert_eq!(findings.len(), 2, "no pinned tools and no pinned nightly: {stdout}");
    let no_tools = "error[doctor]: cannot read the pinned tools from .github/actions/setup/";
    assert!(findings[0].starts_with(no_tools), "{stdout}");
    let no_nightly = "error[doctor]: lints/rust-toolchain.toml names no toolchain; ";
    assert!(findings[1].starts_with(no_nightly), "{stdout}");

    let export = format!("{session}export PATH=\"$HOME/.cargo/bin:$PATH\"\n");
    assert_eq!(start("/usr/bin:/bin").status.code(), Some(0), "the hook succeeds");
    assert_eq!(fs::read_to_string(&env_file).unwrap(), export, "the export is appended");
    assert_eq!(start("/usr/bin:/bin").status.code(), Some(0), "the hook succeeds again");
    assert_eq!(fs::read_to_string(&env_file).unwrap(), export, "but only once");
}

// Goal: `cargo xtask task claim` refuses to claim under Claude Code without a session ID, or
// with `-`, before it does anything else, and lets a claim with one through. Method: run the
// binary in a scratch workspace with an ID that is not a task ID, so that a claim that gets past
// the session check stops at the ID check, with no git and no network.
#[test]
fn claim_under_claude_code_needs_a_session_id() {
    let scratch = Scratch::new("claim-session");
    let xtask = env::var_os("CARGO_BIN_EXE_xtask")
        .expect("cargo and nextest set CARGO_BIN_EXE_xtask when they run a test");
    let claim = |session: Option<&str>| {
        let mut command = Command::new(&xtask);
        let _: &mut Command =
            command.args(["task", "claim", "Not-A-Task"]).current_dir(scratch.root());
        let _: &mut Command = command.env("CLAUDECODE", "1").env_remove("NAMI_SESSION_ID");
        let _: Option<&mut Command> =
            session.map(|session_id| command.env("NAMI_SESSION_ID", session_id));
        let output = command.output().expect("xtask runs");
        assert_eq!(output.status.code(), Some(1), "the claim fails either way");
        String::from_utf8(output.stderr).expect("xtask prints UTF-8")
    };
    for missing in [None, Some("")] {
        let refused = claim(missing);
        let why = "task: cannot claim: this runs under Claude Code (CLAUDECODE is set), but \
                   NAMI_SESSION_ID is not";
        assert!(refused.starts_with(why), "{refused}");
    }
    let dash = claim(Some("-"));
    assert!(dash.starts_with("task: cannot claim: NAMI_SESSION_ID must be"), "{dash}");
    let through = claim(Some("s1"));
    assert!(through.starts_with("task: `Not-A-Task` is not a task id"), "{through}");
}

// Goal: a claim made under Claude Code records the session that `NAMI_SESSION_ID` names, read
// from the environment of `cargo xtask task claim` itself. Method: run the binary in a scratch
// workspace with a one-task plan and a bare remote, then read the claim commit on `task/a`.
#[test]
fn a_claim_under_claude_code_records_its_session() {
    let scratch = claim_scratch("claim-records-session");
    scratch.git(&["config", "user.name", "nami-test"]);
    let message = claim_a(&scratch, Some("bot"), "nami-test");
    assert!(message.starts_with("Claim a\n\nagent: bot\nsession: s1\n\n"), "{message}");
}

// Goal: without `NAMI_AGENT_ID`, a claim names git's author, which agent sessions set through
// `GIT_AUTHOR_NAME` alone, with no `user.name`. Method: as above, with no `user.name` in any
// git configuration the binary reads, and a committer of another name.
#[test]
fn a_claim_names_the_author_from_the_environment() {
    let scratch = claim_scratch("claim-names-author");
    let message = claim_a(&scratch, None, "x");
    assert!(message.starts_with("Claim a\n\nagent: x\nsession: s1\n\n"), "{message}");
}

/// A scratch workspace with a one-task plan, task `a`, pushed to `main` of a bare remote
/// `origin`, and no `user.name` in its git configuration.
fn claim_scratch(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("docs/exec-plans/active/p/plan.md", "# Plan\n### a\n");
    let tasks = r#"{"tasks": [{"id": "a", "title": "Task a", "depends_on": [],
  "owner_paths": ["src/a"], "acceptance": ["a::works"], "passes": false}]}"#;
    scratch.write("docs/exec-plans/active/p/tasks.json", tasks);
    scratch.commit("plan");
    let remote_path = scratch.directory.join("remote.git");
    let remote = remote_path.to_str().expect("the path is UTF-8");
    git(&scratch.directory, &["init", "--quiet", "--bare", remote]);
    scratch.git(&["config", "commit.gpgsign", "false"]);
    scratch.git(&["remote", "add", "origin", remote]);
    scratch.git(&["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    scratch
}

/// Claims task `a` of a [`claim_scratch`] workspace with the built binary, under Claude Code
/// with session `s1`, and returns the claim commit's message. The binary runs with
/// `NAMI_AGENT_ID` set to `agent` or else unset, `GIT_AUTHOR_NAME` set to `author`, a committer
/// `nami-test`, and none of the user's git configuration.
fn claim_a(scratch: &Scratch, agent: Option<&str>, author: &str) -> String {
    assert!(!author.is_empty(), "git refuses an empty author name");
    let xtask = env::var_os("CARGO_BIN_EXE_xtask")
        .expect("cargo and nextest set CARGO_BIN_EXE_xtask when they run a test");
    let mut command = Command::new(&xtask);
    let _: &mut Command = command
        .args(["task", "claim", "a"])
        .current_dir(scratch.root())
        .env_remove("NAMI_TASK_REMOTE")
        .env_remove("NAMI_AGENT_ID")
        .envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")])
        .envs([("CLAUDECODE", "1"), ("NAMI_SESSION_ID", "s1")])
        .envs([("GIT_AUTHOR_NAME", author), ("GIT_COMMITTER_NAME", "nami-test")])
        .envs([("GIT_AUTHOR_EMAIL", "t@example.invalid")])
        .envs([("GIT_COMMITTER_EMAIL", "t@example.invalid")]);
    let _: Option<&mut Command> = agent.map(|name| command.env("NAMI_AGENT_ID", name));
    let output = command.output().expect("xtask runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "the claim succeeds: {stderr}");
    git_output(&scratch.root(), &["log", "-1", "--format=%B", "task/a"])
}

/// The calls the fake `cargo` recorded in `checkout`:
/// `<directory>|<toolchain>|<toolchain source>|<arguments>`.
fn cargo_calls(checkout: &Path) -> Vec<String> {
    let calls = fs::read_to_string(checkout.join("target/cargo-calls")).unwrap_or_default();
    calls.lines().map(str::to_owned).collect()
}

/// The lines a file in `checkout` holds, or none if it does not exist.
fn lines_of(checkout: &Path, file: &str) -> Vec<String> {
    let text = fs::read_to_string(checkout.join(file)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// A second worktree of `scratch` on the branch `work`, with new work in `src/` and a planted
/// `violation.txt`, and the Stop payload of a session whose `cwd` is in it.
fn worktree_with_violation(scratch: &Scratch) -> (PathBuf, String) {
    let worktree = scratch.worktree("work");
    fs::create_dir_all(worktree.join("src")).expect("the worktree is writable");
    fs::write(worktree.join("src/new.rs"), "fn new() {}\n").expect("the worktree is writable");
    fs::write(worktree.join("violation.txt"), "x\n").expect("the worktree is writable");
    let payload = format!(r#"{{"session_id":"s1","cwd":"{}"}}"#, worktree.join("src").display());
    (worktree, payload)
}

/// The `PostToolUse` payload of an edit of `file`, made from the project directory.
fn edit_payload(project: &Path, file: &Path) -> String {
    format!(
        r#"{{"cwd":"{}","tool_input":{{"file_path":"{}"}}}}"#,
        project.display(),
        file.display()
    )
}

// Goal: a subagent in its own worktree is gated in that worktree, with the toolchain it pins and
// state of its own, by the project's hook alone: the hook command runs in the project
// directory, and the worktree's code runs only as the gate. Method: Stop payloads whose `cwd`
// is in a second worktree, with a fake `just` that records where and how it ran.
#[test]
fn stop_gates_the_worktree_in_the_payload() {
    let scratch = Scratch::new("stop-worktree");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    let (worktree, payload) = worktree_with_violation(&scratch);
    let toolchain = [
        ("RUSTUP_TOOLCHAIN", Path::new("the-project-toolchain")),
        ("RUSTUP_TOOLCHAIN_SOURCE", Path::new("env")),
    ];
    for attempt in 1..=3 {
        let blocked = scratch.hook("stop", &payload, &toolchain);
        let stderr = String::from_utf8_lossy(&blocked.stderr);
        assert_eq!(blocked.status.code(), Some(2), "the worktree's violation blocks: {stderr}");
        assert!(stderr.contains(&format!("blocked stop {attempt} of 3")), "{stderr}");
        assert!(stderr.contains("violation.txt must not exist"), "{stderr}");
        assert!(gate_state(&worktree).join("attempts-s1").exists(), "the count is the worktree's");
    }
    let gave_up = scratch.hook("stop", &payload, &toolchain);
    let stderr = String::from_utf8_lossy(&gave_up.stderr);
    assert_eq!(gave_up.status.code(), Some(1), "the fourth stop gives up: {stderr}");
    assert!(stderr.starts_with("STOP GATE STILL FAILING"), "{stderr}");
    assert!(!gate_state(&worktree).join("attempts-s1").exists(), "giving up clears the count");
    assert_eq!(lines_of(&worktree, "target/just-calls"), vec!["check dylint"; 4], "every stop");
    assert_eq!(lines_of(&worktree, "target/just-environment"), vec!["|"; 4], "its own toolchain");
    assert_eq!(cargo_calls(&worktree), Vec::<String>::new(), "no other code of the worktree ran");
    assert!(!project.join("target/just-calls").exists(), "the project was not gated");

    fs::remove_file(worktree.join("violation.txt")).unwrap();
    assert_eq!(scratch.hook("stop", &payload, &[]).status.code(), Some(0), "fixed");
    let passed = fs::read_to_string(gate_state(&worktree).join("passed")).unwrap();
    assert_eq!(Some(passed.clone()), tree_fingerprint(&worktree), "the worktree's pass");
    assert!(!gate_state(&project).join("passed").exists(), "the project has passed nothing");

    let in_project = format!(r#"{{"session_id":"s1","cwd":"{}"}}"#, project.display());
    scratch.write("violation.txt", "x\n");
    assert_eq!(scratch.hook("stop", &in_project, &[]).status.code(), Some(2), "the project");
    assert_eq!(scratch.gate_runs(), 1, "is gated in itself");
    let kept = fs::read_to_string(gate_state(&worktree).join("passed")).unwrap();
    assert_eq!(kept, passed, "and the worktree's pass is untouched");
}

// Goal: a gate that cannot start is a failed gate: it blocks within the limit and then gives up
// loudly, and is never a pass. Method: the fake `just` loses its execute permission.
#[test]
fn a_gate_that_cannot_start_is_a_failed_gate() {
    let scratch = Scratch::new("stop-no-just");
    let (worktree, payload) = worktree_with_violation(&scratch);
    fs::remove_file(worktree.join("violation.txt")).unwrap();
    let just = scratch.directory.join("bin/just");
    fs::set_permissions(&just, fs::Permissions::from_mode(0o644)).expect("it is ours");
    // No other `just` may be found further down `PATH`.
    let system_path = env::var_os("PATH").expect("PATH is set");
    let others = env::split_paths(&system_path).filter(|entry| !entry.join("just").exists());
    let entries = iter::once(scratch.directory.join("bin")).chain(others);
    let path = PathBuf::from(env::join_paths(entries).expect("the entries join"));
    let without_just = [("PATH", path.as_path())];
    for attempt in 1..=3 {
        let blocked = scratch.hook("stop", &payload, &without_just);
        let stderr = String::from_utf8_lossy(&blocked.stderr);
        assert_eq!(blocked.status.code(), Some(2), "a gate that cannot start blocks: {stderr}");
        assert!(stderr.contains("`just check dylint` cannot start: "), "{stderr}");
        assert!(stderr.contains(&format!("blocked stop {attempt} of 3")), "{stderr}");
    }
    let gave_up = scratch.hook("stop", &payload, &without_just);
    assert_eq!(gave_up.status.code(), Some(1), "then it gives up, loudly");
    assert!(String::from_utf8_lossy(&gave_up.stderr).starts_with("STOP GATE STILL FAILING"));
    assert!(!gate_state(&worktree).join("passed").exists(), "and nothing passed");
}

// Goal: a checkout with a Bazel build but no pinned bazelisk fails the stop, with a message that
// names the fix, and never falls back to `just` (ADR-20261205-1211). Method: a scratch checkout
// with `MODULE.bazel`, and a `PATH` without any bazelisk.
#[test]
fn a_bazel_build_without_bazelisk_fails_the_stop() {
    let scratch = Scratch::new("stop-no-bazelisk");
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    scratch.write("MODULE.bazel", "module(name = \"nami\")\n");
    let system_path = env::var_os("PATH").expect("PATH is set");
    let others = env::split_paths(&system_path).filter(|entry| !entry.join("bazelisk").exists());
    let entries = iter::once(scratch.directory.join("bin")).chain(others);
    let path = PathBuf::from(env::join_paths(entries).expect("the entries join"));
    let payload = format!(r#"{{"session_id":"s1","cwd":"{}"}}"#, scratch.root().display());
    let blocked = scratch.hook("stop", &payload, &[("PATH", path.as_path())]);
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert_eq!(blocked.status.code(), Some(2), "the stop is blocked: {stderr}");
    assert!(stderr.contains("Install the pinned bazelisk at `~/.cargo/bin/bazelisk`"), "{stderr}");
    assert!(!scratch.root().join("target/just-calls").exists(), "and `just` never ran");
}

// Goal: an edit in another worktree of the project's repository is checked by that worktree's
// own `cargo xtask tidy --file`, with the toolchain it pins, whatever the `cwd` says; session
// start reports on the `cwd`'s worktree. Method: PostToolUse and SessionStart payloads; the fake
// `cargo` records the check and runs the xtask under test for it.
#[test]
fn edits_in_a_worktree_use_its_own_check() {
    let scratch = Scratch::new("edit-worktree");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    let worktree = scratch.worktree("work");
    let draft = worktree.join("tests/snapshots/a.snap.new");
    fs::create_dir_all(draft.parent().expect("a file has a parent")).unwrap();
    fs::write(&draft, "draft\n").unwrap();
    let toolchain = [
        ("RUSTUP_TOOLCHAIN", Path::new("the-project-toolchain")),
        ("RUSTUP_TOOLCHAIN_SOURCE", Path::new("env")),
    ];
    let edited = scratch.hook("post-edit", &edit_payload(&project, &draft), &toolchain);
    let stderr = String::from_utf8_lossy(&edited.stderr);
    assert_eq!(edited.status.code(), Some(2), "the draft is a violation: {stderr}");
    assert!(stderr.contains("tests/snapshots/a.snap.new:0: error[snapshot-draft]"), "{stderr}");
    assert!(!stderr.contains("could not run"), "the worktree's check ran: {stderr}");
    let checked = format!("{}|||xtask tidy --file {}", worktree.display(), draft.display());
    assert_eq!(cargo_calls(&worktree), [checked], "by the worktree's xtask and toolchain");

    let notes = worktree.join("notes.md");
    fs::write(&notes, "notes\n").unwrap();
    let clean = scratch.hook("post-edit", &edit_payload(&project, &notes), &[]);
    let clean_stderr = String::from_utf8_lossy(&clean.stderr);
    assert_eq!((clean.status.code(), clean_stderr.as_ref()), (Some(0), ""), "a clean file passes");
    assert_eq!(cargo_calls(&worktree).len(), 2, "after the worktree checked it");

    let start = format!(r#"{{"session_id":"s1","cwd":"{}"}}"#, worktree.display());
    let started = scratch.hook("session-start", &start, &[]);
    assert_eq!(started.status.code(), Some(0), "findings do not fail the hook");
    let stdout = String::from_utf8_lossy(&started.stdout);
    assert!(stdout.contains("error[doctor]: "), "the worktree's findings are shown: {stdout}");
    assert_eq!(cargo_calls(&project), Vec::<String>::new(), "the project never ran cargo");
}

// Goal: the worktree's own verdict decides for its own files, both ways: a violation that only
// the worktree's rules see blocks the edit, and a file that only the project's rules would flag
// passes. Method: the fake `cargo` stands for a worktree whose rules disagree with the
// project's, on a clean file and on an unreviewed snapshot that the project's rules flag.
#[test]
fn the_worktree_verdict_wins_for_its_own_files() {
    let scratch = Scratch::new("edit-verdict");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    let worktree = scratch.worktree("work");
    let notes = worktree.join("notes.md");
    fs::write(&notes, "notes\n").unwrap();
    let draft = worktree.join("a.snap.new");
    fs::write(&draft, "draft\n").unwrap();

    fs::write(worktree.join("worktree-flags-everything"), "").unwrap();
    let flagged = scratch.hook("post-edit", &edit_payload(&project, &notes), &[]);
    let flagged_stderr = String::from_utf8_lossy(&flagged.stderr);
    assert_eq!(flagged.status.code(), Some(2), "the worktree's rule blocks: {flagged_stderr}");
    let expected = format!("{}:0: error[worktree-only]", notes.display());
    assert!(flagged_stderr.contains(&expected), "its message is shown: {flagged_stderr}");
    assert!(!flagged_stderr.contains("could not run"), "the check ran: {flagged_stderr}");
    fs::remove_file(worktree.join("worktree-flags-everything")).unwrap();

    fs::write(worktree.join("worktree-passes-everything"), "").unwrap();
    let passed = scratch.hook("post-edit", &edit_payload(&project, &draft), &[]);
    let passed_stderr = String::from_utf8_lossy(&passed.stderr);
    let outcome = (passed.status.code(), passed_stderr.as_ref());
    assert_eq!(outcome, (Some(0), ""), "the worktree's rules pass it, so it passes");
    fs::remove_file(worktree.join("worktree-passes-everything")).unwrap();
    assert_eq!(cargo_calls(&worktree).len(), 2, "both verdicts came from the worktree");
}

// Goal: a directory inside the project that merely looks like a checkout, untracked with its
// own `Cargo.toml` and `xtask/Cargo.toml`, is not run as a worktree: git names the project as
// its toplevel. Its files are checked by the project's rules, and none of its code runs.
#[test]
fn a_nami_looking_directory_inside_the_project_is_not_a_worktree() {
    let scratch = Scratch::new("inner");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    scratch.write("vendor/inner/Cargo.toml", "[workspace]\n");
    scratch.write("vendor/inner/xtask/Cargo.toml", "[package]\n");
    scratch.write("vendor/inner/a.snap.new", "draft\n");
    let inner = project.join("vendor/inner");
    let edited = scratch.hook("post-edit", &edit_payload(&project, &inner.join("a.snap.new")), &[]);
    let stderr = String::from_utf8_lossy(&edited.stderr);
    assert_eq!(edited.status.code(), Some(2), "the file is checked: {stderr}");
    assert!(stderr.contains("a.snap.new:0: error[snapshot-draft]"), "by the project: {stderr}");
    assert!(!stderr.contains("could not run"), "no worktree check was tried: {stderr}");
    assert_eq!(cargo_calls(&inner), Vec::<String>::new(), "none of its code ran");
}

// Goal: an edited Rust file in a worktree is formatted by the rustfmt of the nightly that
// worktree pins in `lints/rust-toolchain.toml`, with this process's toolchain override removed;
// if that bounded run cannot run, an unbounded one with this process's environment formats the
// file and says so, with the same nightly. Method: a fake `rustfmt` that puts a line in front
// naming the toolchain it ran with, and fails once when `rustfmt-fails` exists.
#[test]
fn rust_files_in_a_worktree_are_formatted_by_its_toolchain() {
    let scratch = Scratch::new("edit-rustfmt");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    let worktree = scratch.worktree("work");
    let source = worktree.join("src/lib.rs");
    fs::create_dir_all(worktree.join("src")).unwrap();
    fs::write(&source, "fn a() {}\n").unwrap();
    let toolchain = [
        ("RUSTUP_TOOLCHAIN", Path::new("the-project-toolchain")),
        ("RUSTUP_TOOLCHAIN_SOURCE", Path::new("env")),
    ];
    let edited = scratch.hook("post-edit", &edit_payload(&project, &source), &toolchain);
    let stderr = String::from_utf8_lossy(&edited.stderr);
    assert_eq!(edited.status.code(), Some(0), "the formatted file is clean: {stderr}");
    let formatted = fs::read_to_string(&source).unwrap();
    let by_nightly = format!("// Formatted by {SCRATCH_NIGHTLY}.\n");
    assert_eq!(formatted, format!("{by_nightly}fn a() {{}}\n"), "with the pinned nightly");
    let arguments = format!("+{SCRATCH_NIGHTLY} --edition 2024 --emit stdout");
    let pinned = format!("{}|||{arguments}", worktree.display());
    let calls = lines_of(&worktree, "target/rustfmt-calls");
    assert_eq!(calls, slice::from_ref(&pinned), "with the overrides removed");

    fs::write(worktree.join("rustfmt-fails"), "").unwrap();
    fs::write(&source, "fn b() {}\n").unwrap();
    let fell_back = scratch.hook("post-edit", &edit_payload(&project, &source), &toolchain);
    let fell_back_stderr = String::from_utf8_lossy(&fell_back.stderr);
    let code = fell_back.status.code();
    assert_eq!(code, Some(0), "the fallback formats it: {fell_back_stderr}");
    let note = format!("note: the bounded rustfmt in {} did not run (exit 1: ", worktree.display());
    assert!(fell_back_stderr.contains(&note), "and says so: {fell_back_stderr}");
    let reformatted = fs::read_to_string(&source).unwrap();
    let expected = format!("{by_nightly}fn b() {{}}\n");
    assert_eq!(reformatted, expected, "by the fallback, with the same nightly");
    let fallback = format!("{}|the-project-toolchain|env|{arguments}", worktree.display());
    let all_calls = lines_of(&worktree, "target/rustfmt-calls");
    assert_eq!(all_calls, [pinned.clone(), pinned, fallback], "the worktree's first, then its own");
}

// Goal: a worktree check that cannot run, because the toolchain it pins is missing, its xtask
// does not build or is too old to know `--file`, falls back to the project's rules and says so:
// the file is checked either way, and only a real violation blocks.
#[test]
fn a_worktree_check_that_cannot_run_falls_back_to_the_project() {
    let scratch = Scratch::new("edit-fallback");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    let worktree = scratch.worktree("work");
    let draft = worktree.join("a.snap.new");
    fs::write(&draft, "draft\n").unwrap();
    let notes = worktree.join("notes.md");
    fs::write(&notes, "notes\n").unwrap();
    let cases = [
        ("missing-toolchain", "exited 1: error: toolchain 'pinned' is not installed"),
        ("broken-xtask", "exited 101: error: could not compile xtask"),
        ("old-xtask", "exited 1: usage: cargo xtask tidy [--root <dir>"),
    ];
    for (marker, reason) in cases {
        fs::write(worktree.join(marker), "").unwrap();
        let edited = scratch.hook("post-edit", &edit_payload(&project, &draft), &[]);
        let stderr = String::from_utf8_lossy(&edited.stderr);
        assert_eq!(edited.status.code(), Some(2), "{marker}: the draft still blocks: {stderr}");
        assert!(stderr.contains(reason), "{marker}: why it could not run: {stderr}");
        assert!(stderr.contains("checked with the rules of the project instead"), "{stderr}");
        assert!(stderr.contains("a.snap.new:0: error[snapshot-draft]"), "{marker}: {stderr}");
        let clean = scratch.hook("post-edit", &edit_payload(&project, &notes), &[]);
        let clean_stderr = String::from_utf8_lossy(&clean.stderr);
        assert_eq!(clean.status.code(), Some(0), "{marker}: a clean file passes: {clean_stderr}");
        assert!(clean_stderr.contains("could not run"), "{marker}: and says how it was checked");
        fs::remove_file(worktree.join(marker)).unwrap();
    }
    assert_eq!(cargo_calls(&worktree).len(), 6, "the worktree's check was tried every time");
}

// Goal: a worktree of the project's own repository with a detached `HEAD`, as `review-pr`
// checks out a fork's pull request, runs none of its own code after an edit: it shares the
// repository, but its `HEAD` is not a local branch, so the project's rules check its files.
#[test]
fn a_detached_worktree_gets_the_project_rules() {
    let scratch = Scratch::new("edit-detached");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    let detached = scratch.detached_worktree("review");
    let draft = detached.join("a.snap.new");
    fs::write(&draft, "draft\n").unwrap();
    let source = detached.join("src/lib.rs");
    fs::create_dir_all(detached.join("src")).unwrap();
    fs::write(&source, "fn a() {}\n").unwrap();
    let toolchain = [("RUSTUP_TOOLCHAIN", Path::new("the-project-toolchain"))];
    let edited = scratch.hook("post-edit", &edit_payload(&project, &draft), &toolchain);
    let stderr = String::from_utf8_lossy(&edited.stderr);
    assert_eq!(edited.status.code(), Some(2), "the draft is checked: {stderr}");
    assert!(stderr.contains("a.snap.new:0: error[snapshot-draft]"), "by the project: {stderr}");
    assert!(!stderr.contains("could not run"), "no worktree check was tried: {stderr}");
    let formatted = scratch.hook("post-edit", &edit_payload(&project, &source), &toolchain);
    assert_eq!(formatted.status.code(), Some(0), "the Rust file is formatted and clean");
    let text = fs::read_to_string(&source).unwrap();
    let expected = format!("// Formatted by {SCRATCH_NIGHTLY}.\nfn a() {{}}\n");
    assert_eq!(text, expected, "by the project, with the pinned nightly");
    assert_eq!(cargo_calls(&detached), Vec::<String>::new(), "none of its code ran");
}

// Goal: an edit in the project checkout itself runs no worktree check: this process's rules
// and toolchain are the project's own. Method: a Rust file and an unreviewed snapshot edited in
// the project, with the fake `rustfmt` and `cargo` recording any call.
#[test]
fn an_edit_in_the_project_runs_no_worktree_check() {
    let scratch = Scratch::new("edit-project");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    scratch.write("a.snap.new", "draft\n");
    scratch.write("src/lib.rs", "fn a() {}\n");
    let toolchain = [
        ("RUSTUP_TOOLCHAIN", Path::new("the-project-toolchain")),
        ("RUSTUP_TOOLCHAIN_SOURCE", Path::new("env")),
    ];
    let draft = project.join("a.snap.new");
    let edited = scratch.hook("post-edit", &edit_payload(&project, &draft), &toolchain);
    let stderr = String::from_utf8_lossy(&edited.stderr);
    assert_eq!(edited.status.code(), Some(2), "the draft is checked: {stderr}");
    assert!(stderr.contains("a.snap.new:0: error[snapshot-draft]"), "{stderr}");
    let source = project.join("src/lib.rs");
    let formatted = scratch.hook("post-edit", &edit_payload(&project, &source), &toolchain);
    assert_eq!(formatted.status.code(), Some(0), "the Rust file is formatted and clean");
    let calls = lines_of(&project, "target/rustfmt-calls");
    let arguments = format!("+{SCRATCH_NIGHTLY} --edition 2024 --emit stdout");
    let own = format!("{}|the-project-toolchain|env|{arguments}", project.display());
    assert_eq!(calls, [own], "by this process's rustfmt, with its environment kept");
    assert_eq!(cargo_calls(&project), Vec::<String>::new(), "and no `cargo xtask tidy --file`");
}

// Goal: only a worktree of the project's own repository whose `HEAD` is a local branch runs
// its own checks after an edit. Another clone is checked with the project's rules, as is a
// worktree whose repository git cannot name; neither is ever skipped. (A fork's pull request
// checked out for review shares this repository and is told apart by its detached `HEAD`: see
// `a_detached_worktree_gets_the_project_rules`.) Method: a clone, and a fake `git` that always
// fails, first on `PATH`.
#[test]
fn a_foreign_or_unnamed_checkout_gets_the_project_rules() {
    let scratch = Scratch::new("foreign");
    let project = fs::canonicalize(scratch.root()).expect("the checkout exists");
    let clone_path = scratch.directory.join("clone");
    scratch.git(&["clone", "--quiet", ".", clone_path.to_str().expect("the path is UTF-8")]);
    let clone = fs::canonicalize(&clone_path).expect("the clone exists");
    let draft = clone.join("a.snap.new");
    fs::write(&draft, "draft\n").unwrap();
    let edited = scratch.hook("post-edit", &edit_payload(&project, &draft), &[]);
    let stderr = String::from_utf8_lossy(&edited.stderr);
    assert_eq!(edited.status.code(), Some(2), "the clone's file is checked: {stderr}");
    assert!(stderr.contains("a.snap.new:0: error[snapshot-draft]"), "{stderr}");
    assert!(!stderr.contains("could not run"), "by the project, as intended: {stderr}");
    assert_eq!(cargo_calls(&clone), Vec::<String>::new(), "the clone's xtask never ran");
    git(&clone, &["switch", "--quiet", "--create", "work"]);
    fs::write(clone.join("violation.txt"), "x\n").unwrap();
    let in_clone = format!(r#"{{"session_id":"s1","cwd":"{}"}}"#, clone.display());
    assert_eq!(scratch.hook("stop", &in_clone, &[]).status.code(), Some(2), "and gated");

    let (worktree, payload) = worktree_with_violation(&scratch);
    let no_git = scratch.directory.join("no-git");
    fs::create_dir_all(&no_git).unwrap();
    fs::write(no_git.join("git"), "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(no_git.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = PathBuf::from(format!("{}:{}", no_git.display(), scratch.path()));
    let without_git = [("PATH", path.as_path())];
    let worktree_draft = worktree.join("a.snap.new");
    fs::write(&worktree_draft, "draft\n").unwrap();
    let edit = edit_payload(&project, &worktree_draft);
    let unnamed = scratch.hook("post-edit", &edit, &without_git);
    let unnamed_stderr = String::from_utf8_lossy(&unnamed.stderr);
    assert_eq!(unnamed.status.code(), Some(2), "without git, still checked: {unnamed_stderr}");
    assert!(unnamed_stderr.contains("a.snap.new:0: error[snapshot-draft]"), "{unnamed_stderr}");
    assert_eq!(cargo_calls(&worktree), Vec::<String>::new(), "as a foreign tree");
    let stopped = scratch.hook("stop", &payload, &without_git);
    let stop_stderr = String::from_utf8_lossy(&stopped.stderr);
    assert_eq!(stopped.status.code(), Some(2), "without git, the stop is gated: {stop_stderr}");
    assert!(stop_stderr.contains("violation.txt must not exist"), "{stop_stderr}");
}

/// A checkout whose branch `work` changes protected and unprotected files and moves a file out
/// of a protected directory, while `main` moves on with a protected change of its own.
fn scratch_with_protected_changes(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write(".github/CODEOWNERS", "/xtask/ @owner\n**/Cargo.toml @owner\n");
    scratch.write("xtask/old.rs", "fn old() {}\n");
    scratch.commit("codeowners");
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    scratch.write("xtask/hook.rs", "fn hook() {}\n");
    scratch.write("src/lib.rs", "fn lib() {}\n");
    scratch.write("crates/a/Cargo.toml", "[package]\n");
    scratch.git(&["mv", "xtask/old.rs", "src/old.rs"]);
    scratch.commit("work");
    scratch.git(&["switch", "--quiet", "main"]);
    scratch.write("xtask/main-only.rs", "fn main_only() {}\n");
    scratch.commit("main moves on");
    scratch.git(&["switch", "--quiet", "work"]);
    scratch
}

// Goal: `protected` compares `HEAD` with the merge base and applies CODEOWNERS; a base, an
// option or a CODEOWNERS file that it cannot use is an error, never an empty list.
#[test]
fn protected_changes_are_found_since_the_merge_base() {
    let scratch = scratch_with_protected_changes("protected");
    let root = scratch.root();
    let expected = ["crates/a/Cargo.toml", "xtask/hook.rs", "xtask/old.rs"];
    let on_main = ["--base", "main"];
    assert_eq!(changed_protected(&root, &on_main), Ok(expected.map(str::to_owned).to_vec()));
    let on_head = changed_protected(&root, &["--base", "HEAD"]);
    assert_eq!(on_head, Ok(Vec::new()), "nothing differs from itself");

    let no_default = changed_protected(&root, &[]).expect_err("there is no origin/main here");
    assert!(no_default.contains("origin/main...HEAD` failed"), "the default: {no_default}");
    assert!(no_default.contains("; fetch the base"), "the error says how to fix it");
    let no_base = changed_protected(&root, &["--base", "no-such-ref"]).expect_err("no such ref");
    assert!(no_base.contains("no-such-ref...HEAD` failed"), "{no_base}");
    let option = changed_protected(&root, &["--base", "--output=x"]).expect_err("not a ref");
    assert!(option.starts_with("cannot read the options `--base --output=x`"), "{option}");
    assert!(!root.join("x").exists(), "and git never saw it as an option");

    scratch.write(".github/CODEOWNERS", "*.rs @owner\n");
    let unsupported = changed_protected(&root, &on_main).expect_err("an unsupported form");
    assert!(unsupported.contains("unsupported pattern `*.rs`"), "{unsupported}");
    fs::remove_file(root.join(".github/CODEOWNERS")).unwrap();
    let unreadable = changed_protected(&root, &on_main).expect_err("CODEOWNERS must exist");
    assert!(unreadable.starts_with("cannot read .github/CODEOWNERS"), "{unreadable}");
}

/// A scratch workspace whose branch `work`, checked out, changes rule paths and core files and
/// moves a rule path away, while `main` moves on with a rule-path change of its own.
fn scratch_with_rule_path_changes(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("xtask/src/tidy/text.rs", "fn text() {}\n");
    scratch.commit("workspace");
    scratch.git(&["switch", "--quiet", "--create", "work"]);
    scratch.write("xtask/src/tidy/tokens.rs", "fn tokens() {}\n");
    scratch.write("xtask/src/ratchet.rs", "fn core() {}\n");
    scratch.write("xtask/fixtures/tidy/a.fires.fixture", "x\n");
    scratch.git(&["mv", "xtask/src/tidy/text.rs", "xtask/src/tidy/moved.rs"]);
    scratch.commit("work");
    scratch.git(&["switch", "--quiet", "main"]);
    scratch.write("lints/src/lib.rs", "fn lints() {}\n");
    scratch.commit("main moves on");
    scratch.git(&["switch", "--quiet", "work"]);
    scratch
}

/// Runs `xtask ratchet rule-paths` with `options` in `root`: its exit code, stdout and stderr.
fn rule_paths_in(root: &Path, options: &[&str]) -> (Option<i32>, String, String) {
    let xtask = env::var_os("CARGO_BIN_EXE_xtask")
        .expect("cargo and nextest set CARGO_BIN_EXE_xtask when they run a test");
    assert!(root.is_dir(), "the checkout exists");
    let output = Command::new(&xtask)
        .args(["ratchet", "rule-paths"])
        .args(options)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .expect("xtask runs");
    let stdout = String::from_utf8(output.stdout).expect("xtask prints UTF-8");
    let stderr = String::from_utf8(output.stderr).expect("xtask prints UTF-8");
    (output.status.code(), stdout, stderr)
}

// Goal: `ratchet rule-paths` prints the rule paths among the changes since the merge base that
// the ratchet mutates, one a line, and nothing else, not a changed fixture; a moved rule path
// at its old path; from `HEAD` or the ref `--head` names. A ref or an option it cannot use is an
// error with exit code 1, never an empty list.
// Method: run the binary in a scratch workspace with rule-path changes on both branches.
#[test]
fn rule_paths_are_the_changed_rule_paths_since_the_merge_base() {
    let scratch = scratch_with_rule_path_changes("rule-paths");
    let root = scratch.root();
    let rule_paths = |options: &[&str]| rule_paths_in(&root, options);
    let expected = "xtask/src/tidy/text.rs\nxtask/src/tidy/tokens.rs\n";
    let found = (Some(0), expected.to_owned(), String::new());
    assert_eq!(rule_paths(&["--base", "main"]), found);
    scratch.git(&["switch", "--quiet", "main"]);
    assert_eq!(rule_paths(&["--head", "work", "--base", "main"]), found, "`--head` names it");
    let main_only = (Some(0), "lints/src/lib.rs\n".to_owned(), String::new());
    assert_eq!(rule_paths(&["--base", "work"]), main_only, "the head is `HEAD` by default");
    scratch.git(&["switch", "--quiet", "work"]);
    let none = (Some(0), String::new(), String::new());
    assert_eq!(rule_paths(&["--base", "HEAD"]), none, "nothing differs from itself");

    let failures = [
        (vec![], "`git diff --name-only origin/main...HEAD` failed"),
        (vec!["--base", "no-such-ref"], "`git diff --name-only no-such-ref...HEAD` failed"),
        (vec!["--base", "main", "--head", "nope"], "`git diff --name-only main...nope` failed"),
        (vec!["--base", "--output=x"], "cannot read the options `--base --output=x`"),
        (vec!["--head", "-x"], "cannot read the options `--head -x`"),
        (vec!["--base"], "cannot read the options `--base`"),
        (vec!["--tip", "main"], "cannot read the options `--tip main`"),
    ];
    for (options, why) in failures {
        let (code, stdout, stderr) = rule_paths(&options);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{options:?}: {stderr}");
        let prefix = format!("error[ratchet rule-paths]: {why}");
        assert!(stderr.starts_with(&prefix), "{options:?}: {stderr}");
    }
    assert!(!root.join("x").exists(), "git never saw `--output=x` as an option");
}

// Goal: a changed rule path with a line break, which one path a line would print as two, is an
// error with exit code 1 and nothing printed. Method: commit such a lint module on `work`.
#[test]
fn a_rule_path_with_a_line_break_is_an_error() {
    let scratch = scratch_with_rule_path_changes("rule-paths-line-break");
    scratch.write("lints/src/two\nlines.rs", "fn two() {}\n");
    scratch.commit("a rule path with a line break");
    let (code, stdout, stderr) = rule_paths_in(&scratch.root(), &["--base", "main"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "never a list that splits a path");
    assert!(
        stderr.ends_with("holds a line break, which one path a line cannot print; rename it\n")
    );
}

/// GitHub with the issues 12 by the bot and 13 by an outsider.
struct Issues;

impl GitHub for Issues {
    fn issue(&self, number: u32) -> Result<Issue, String> {
        let author = match number {
            12 => "nami-agent[bot]",
            13 => "outsider",
            _ => return Err(format!("no issue #{number}")),
        };
        Ok(Issue {
            number,
            title: "A gap".to_owned(),
            author: author.to_owned(),
            is_open: true,
            is_pull_request: false,
            labels: vec!["guardrail-gap".to_owned()],
            body: String::new(),
        })
    }

    fn open_issues(&self) -> Result<Vec<Issue>, String> {
        Err("not used".to_owned())
    }

    fn comments(&self, _number: u32) -> Result<Vec<Comment>, String> {
        Err("not used".to_owned())
    }

    fn label_events(&self, _number: u32) -> Result<Vec<LabelEvent>, String> {
        Err("not used".to_owned())
    }

    fn edits(&self, _read: &Issue, _comments: &[Comment]) -> Result<Edits, String> {
        Err("not used".to_owned())
    }

    fn create(&self, _title: &str, _body: &str, _labels: &[&str]) -> Result<u32, String> {
        Err("not used".to_owned())
    }

    fn comment(&self, _number: u32, _body: &str) -> Result<Comment, String> {
        Err("not used".to_owned())
    }

    fn remove_label(&self, _number: u32, _label: &str) -> Result<(), String> {
        Err("not used".to_owned())
    }

    fn repository_labels(&self) -> Result<Vec<String>, String> {
        Err("not used".to_owned())
    }

    fn is_queued(&self, _number: u32) -> Result<bool, String> {
        Err("not used".to_owned())
    }

    fn head_is_here(&self, _number: u32) -> Result<bool, String> {
        Err("not used".to_owned())
    }
}

// Goal: `pr-body` checks a description against the real changes, the code owners on the base
// and the issues on GitHub, and a check that cannot run reports a problem instead of passing.
#[test]
fn pr_body_is_checked_against_the_checkout() {
    let scratch = scratch_with_protected_changes("pr-body");
    let root = scratch.root();
    let on_main = ["--base", "main"];
    let check = |options: &[&str], body: Option<&str>, branch: &str| {
        body_problems(&root, options, &Description { body, branch }, &Issues)
    };
    let body = "## Protected files\n- xtask/: hooks\n- crates/a/Cargo.toml: a crate\n\n\
                ## Follow-up issues\n- #12\n";
    assert_eq!(check(&on_main, Some(body), "work"), Vec::<String>::new(), "complete");
    let outsider = check(&on_main, Some(&body.replace("#12", "#13, #14")), "work");
    assert_eq!(outsider.len(), 2, "{outsider:?}");
    assert!(outsider[0].contains("#13, listed"));
    assert!(outsider[0].contains("neither the bot"));
    assert!(outsider[1].contains("#14, listed"));
    assert!(outsider[1].contains("no issue #14"));
    let unclosed = check(&on_main, Some(body), "task/issue-12");
    assert_eq!(unclosed.len(), 1, "{unclosed:?}");
    assert!(unclosed[0].contains("add the line `Fixes #12`"), "{unclosed:?}");
    let closed = format!("Fixes #12.\n\n{body}");
    assert_eq!(check(&on_main, Some(&closed), "task/issue-12"), Vec::<String>::new());

    let follow_ups_only = Some("## Follow-up issues\nNone\n");
    let unlisted = check(&on_main, follow_ups_only, "work");
    assert_eq!(unlisted.len(), 1, "protected paths changed: {unlisted:?}");
    assert!(unlisted[0].contains("the section `## Protected files` is missing"), "{unlisted:?}");
    let on_head = check(&["--base", "HEAD"], follow_ups_only, "work");
    assert_eq!(on_head, Vec::<String>::new(), "no protected change, nothing to list");

    let unset = check(&on_main, None, "work");
    assert_eq!(unset.len(), 1, "{unset:?}");
    assert!(unset[0].starts_with("error[pr-body]: the environment variable PR_BODY is not set; "));
    let no_base = check(&[], Some(body), "work");
    assert_eq!(no_base.len(), 1, "{no_base:?}");
    assert!(no_base[0].starts_with("error[pr-body]: `git diff --name-only origin/main...HEAD`"));
    let options = check(&["--bass", "main"], Some(body), "work");
    assert_eq!(options.len(), 1, "{options:?}");
    assert!(options[0].starts_with("error[pr-body]: cannot read the options `--bass main`; "));

    // The code owners come from the base, not from the PR's tree.
    scratch.git(&["switch", "--quiet", "main"]);
    scratch.git(&["rm", "--quiet", ".github/CODEOWNERS"]);
    scratch.commit("no code owners on main");
    scratch.git(&["switch", "--quiet", "work"]);
    let no_owners = check(&on_main, Some(body), "work");
    assert_eq!(no_owners.len(), 1, "{no_owners:?}");
    assert!(no_owners[0].contains("cannot read .github/CODEOWNERS on main"), "{no_owners:?}");
    let none = check(&on_main, follow_ups_only, "work");
    assert!(none.iter().all(|problem| !problem.contains("CODEOWNERS on")), "{none:?}");
}

/// Runs the built `xtask` with `arguments` in `root`, with `environment` added and nothing on
/// stdin.
fn run_xtask(root: &Path, arguments: &[&str], environment: &[(&str, &Path)]) -> Ran {
    let xtask = env::var_os("CARGO_BIN_EXE_xtask")
        .expect("cargo and nextest set CARGO_BIN_EXE_xtask when they run a test");
    assert!(!arguments.is_empty(), "xtask runs a command");
    let output = Command::new(&xtask)
        .args(arguments)
        .current_dir(root)
        .envs(environment.iter().copied())
        .stdin(Stdio::null())
        .output()
        .expect("xtask runs");
    let stderr = String::from_utf8(output.stderr).expect("xtask prints UTF-8");
    Ran { code: output.status.code(), stderr }
}

/// The names of the files in `directory`, sorted.
fn file_names(directory: &Path) -> Vec<String> {
    let entries = fs::read_dir(directory).expect("the directory is readable");
    let mut names: Vec<String> = entries
        .map(|entry| entry.expect("the entry is readable").file_name().to_string_lossy().into())
        .collect();
    names.sort();
    names
}

// Goal: `adr new` writes a policy ADR into `docs/design/` and a technical one into
// `docs/decisions/`, the kind picked by the flag alone; a new ADR without a known kind and
// `adr index --write` are refused with exit code 1, never a panic, and their own reason comes
// first. The two `adr new` refusals then end with the usage line; `adr index --write` prints
// none. Method: run the binary in a scratch workspace whose ADR directories hold only their
// `README.md`, then check each refusal's exit code, the start of its stderr, whether that holds
// the usage line, and that no ADR was written.
#[test]
fn adr_new_writes_the_kind_its_flag_names() {
    let scratch = Scratch::new("adr-dispatch");
    let root = scratch.root();
    scratch.write("docs/design/README.md", "# Policy\n");
    scratch.write("docs/decisions/README.md", "# Technical\n");
    let kinds =
        [("--policy", "rules-a", "docs/design"), ("--technical", "data-b", "docs/decisions")];
    for (flag, slug, directory) in kinds {
        let ran = run_xtask(&root, &["adr", "new", flag, slug], &[]);
        assert_eq!(ran.code, Some(0), "adr new {flag} succeeds: {}", ran.stderr);
        let names = file_names(&root.join(directory));
        assert_eq!(names.len(), 2, "{directory} gets one ADR beside its README: {names:?}");
        assert_eq!(names[1], "README.md", "{names:?}");
        assert!(names[0].ends_with(&format!("-{slug}.md")), "the ADR {slug}: {names:?}");
    }
    let new_kind = "adr: say which kind of ADR: `--policy`";
    let refusals = [
        (&["adr", "new", "--strategic", "a-slug"][..], new_kind, true),
        (&["adr", "new", "a-slug"][..], new_kind, true),
        (&["adr", "index", "--write"][..], "adr: the ADR index is no longer written", false),
    ];
    for (arguments, reason, with_usage) in refusals {
        let ran = run_xtask(&root, arguments, &[]);
        assert_eq!(ran.code, Some(1), "{arguments:?} is refused: {}", ran.stderr);
        assert!(ran.stderr.starts_with(reason), "{arguments:?}: {}", ran.stderr);
        let usage = ran.stderr.trim_end().ends_with("new --technical <slug> | index");
        assert_eq!(usage, with_usage, "{arguments:?} and the usage line: {}", ran.stderr);
    }
    assert_eq!(file_names(&root.join("docs/design")).len(), 2, "a refusal writes nothing");
    assert_eq!(file_names(&root.join("docs/decisions")).len(), 2, "a refusal writes nothing");
}

/// A stand-in for `cargo` and `rustfmt` under `cargo xtask fmt`: it records its name, the last
/// component of the directory it runs in, and its arguments in the file that `NAMI_TEST_CALLS`
/// names, and fails if `NAMI_TEST_FAILING` is its name.
const FAKE_FORMATTER: &str = r#"#!/bin/sh
echo "${0##*/}|${PWD##*/}|$*" >> "$NAMI_TEST_CALLS"
if [ "${0##*/}" = "$NAMI_TEST_FAILING" ]; then
    exit 1
fi
"#;

// Goal: `cargo xtask fmt` and `fmt --check` run every formatter with the pinned nightly, pass
// `--check` only when asked, and exit 0 only if every formatter does; any other argument is
// refused before a formatter runs. Method: run the binary in a scratch workspace with the fake
// formatter as both `cargo` and `rustfmt`, first on `PATH`. Run it three times per mode: with
// none failing (`NAMI_TEST_FAILING=none`), with the two `cargo` runs failing (`cargo`), and
// with the `rustfmt` run failing (`rustfmt`). Each time, compare the exit code, and the calls
// recorded, in order: `cargo fmt --all` in the root, `cargo fmt` in `lints/`, then `rustfmt`
// on the UI cases in `lints/`.
#[test]
fn fmt_exits_as_its_formatters_do() {
    let scratch = Scratch::new("fmt-dispatch");
    let root = scratch.root();
    scratch.write("lints/ui/main.rs", "fn main() {}\n");
    let formatters = scratch.directory.join("formatters");
    fs::create_dir_all(&formatters).expect("the scratch directory is writable");
    for tool_name in ["cargo", "rustfmt"] {
        let tool = formatters.join(tool_name);
        fs::write(&tool, FAKE_FORMATTER).expect("the scratch directory is writable");
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).expect("it is ours");
    }
    let system_path = env::var_os("PATH").expect("PATH is set");
    let entries = iter::once(formatters).chain(env::split_paths(&system_path));
    let path = env::join_paths(entries).expect("the scratch path holds no separator");
    let calls = scratch.directory.join("formatter-calls");
    let fmt = |arguments: &[&str], failing: &str| -> (Ran, Vec<String>) {
        if calls.exists() {
            fs::remove_file(&calls).expect("the scratch directory is writable");
        }
        let environment = [
            ("PATH", Path::new(&path)),
            ("NAMI_TEST_CALLS", calls.as_path()),
            ("NAMI_TEST_FAILING", Path::new(failing)),
        ];
        let command: Vec<&str> = iter::once("fmt").chain(arguments.iter().copied()).collect();
        let ran = run_xtask(&root, &command, &environment);
        let recorded = match fs::read_to_string(&calls) {
            Ok(recorded) => recorded,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("cannot read the formatter calls: {error}"),
        };
        (ran, recorded.lines().map(str::to_owned).collect())
    };
    let nightly = format!("+{SCRATCH_NIGHTLY}");
    let expected = |check: &str| {
        vec![
            format!("cargo|checkout|{nightly} fmt --all{check}"),
            format!("cargo|lints|{nightly} fmt{check}"),
            format!("rustfmt|lints|{nightly} --edition 2024{check} ui/main.rs"),
        ]
    };
    for (arguments, check) in [(&[][..], ""), (&["--check"][..], " --check")] {
        let (passed, passed_calls) = fmt(arguments, "none");
        assert_eq!(passed.code, Some(0), "fmt {arguments:?} passes: {}", passed.stderr);
        assert_eq!(passed_calls, expected(check), "fmt {arguments:?} runs every formatter");
        for failing in ["cargo", "rustfmt"] {
            let (failed, failed_calls) = fmt(arguments, failing);
            assert_eq!(failed.code, Some(1), "fmt {arguments:?} fails with {failing}");
            assert!(failed.stderr.contains("fmt: a formatter run failed"), "{}", failed.stderr);
            assert_eq!(failed_calls, expected(check), "a failed run does not stop the others");
        }
    }
    let (refused, refused_calls) = fmt(&["--write"], "none");
    assert_eq!(refused.code, Some(1), "an unknown argument is refused: {}", refused.stderr);
    assert!(refused.stderr.starts_with("usage: cargo xtask fmt [--check]"), "{}", refused.stderr);
    assert_eq!(refused_calls, Vec::<String>::new(), "and no formatter runs");
}
