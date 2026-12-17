//! `bazel/bazel.sh` writes the cache's directory and `NAMI_BAZEL_JOBS` into `.bazelrc.local`,
//! which `.bazelrc` imports into every Bazel run. Bazel reads that file as bytes: it splits a line
//! into words at a space, tab, CR or LF, ends it at a `#`, and reads `'` and `"` as quotes and `\`
//! as an escape, so a value with one of those could add or change a flag of every run. The script
//! refuses a cache or a `NAMI_BAZEL_JOBS` that holds one, or an ASCII control character, in
//! every locale, before it creates the cache or writes the file. Any other value reaches the
//! file as one word: a UTF-8 character, a space outside ASCII among them, and Bazel's own forms
//! of a jobs count, such as `HOST_CPUS*.5`, which Bazel checks itself.
//!
//! This runs a copy of the script in a scratch git checkout, with the caller's environment but
//! [`SCRIPT_VARIABLES`], which the test sets, and [`GIT_VARIABLES`]. A `bazelisk` that is not the
//! pinned one comes first on its `PATH`, so a run that gets past the checks finds no bazelisk and
//! stops.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::{env, fs, process};

use rustix::process::{Pid, Signal, kill_process};

/// Names of cache directories, below the scratch directory, that the script must refuse: each
/// holds ASCII whitespace or a control character, or one of `#`, `'`, `"` and `\`, which would
/// split, end or change a word of its line in `.bazelrc.local`.
const REFUSED_CACHES: &[&str] = &[
    "a cache",
    "cache\n--test_env=X",
    "cache\t--test_env=X",
    "cache\r--test_env=X",
    "cache\x01",
    "cache\x7f",
    "cache#comment",
    "cache'quoted'",
    "cache\"quoted\"",
    "cache\\escaped",
];

/// Values of `NAMI_BAZEL_JOBS` that the script must refuse, for the same bytes.
const REFUSED_JOBS: &[&str] = &[
    "8 --action_env=X",
    "8\n--test_env=X",
    " 8",
    "8\t",
    "8\r",
    "8\x01",
    "8#comment",
    "HOST_CPUS*'.5'",
    "8\\",
];

/// The variables that choose the script's cache, jobs count, sandbox check and locale, which a
/// run takes only from the test.
const SCRIPT_VARIABLES: &[&str] = &[
    "NAMI_BAZEL_CACHE",
    "NAMI_BAZEL_JOBS",
    "XDG_CACHE_HOME",
    "NAMI_AGENT_SANDBOX",
    "LC_ALL",
    "LC_CTYPE",
    "LANG",
];

/// The variables that git reads to find the checkout and the main checkout, which neither the
/// setup's `git init` nor a run takes from the caller.
const GIT_VARIABLES: &[&str] = &["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"];

/// What both refusals say after the value.
const REFUSAL: &str = "holds ASCII whitespace or control characters, or one of # ' \" \\,\n\
                       which would split, end or change a word of its line in .bazelrc.local.\n";

/// A scratch directory with a git checkout that holds a copy of `bazel/bazel.sh`, removed on
/// drop, also when a step panics first.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = env::temp_dir().join(format!("nami-bazel-sh-{name}-{}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("a stale scratch directory is removable");
        }
        let scratch = Self(root);
        let bazel = scratch.checkout().join("bazel");
        fs::create_dir_all(&bazel).expect("the temporary directory is writable");
        let script = xtask::workspace_root().join("bazel/bazel.sh");
        assert!(script.is_file(), "{} exists", script.display());
        let _bytes: u64 = fs::copy(&script, bazel.join("bazel.sh")).expect("the script is copied");
        let fake = scratch.0.join("path/bazelisk");
        fs::create_dir_all(scratch.0.join("path")).expect("the temporary directory is writable");
        fs::write(&fake, "#!/bin/sh\nexit 0\n").expect("the fake bazelisk is written");
        // The script finds it only when it is executable: `command -v` and `-x` look for that.
        let chmod = Command::new("chmod").arg("755").arg(&fake).status().expect("chmod starts");
        assert!(chmod.success(), "the fake bazelisk is made executable: {chmod}");
        let mut git = Command::new("git");
        let _: &mut Command =
            git.args(["-c", "init.defaultBranch=main", "init", "-q"]).arg(scratch.checkout());
        // Not the caller's repository, as from a git hook: the runs remove these too.
        for variable in GIT_VARIABLES {
            let _: &mut Command = git.env_remove(variable);
        }
        let status = git.status().expect("git starts");
        assert!(status.success(), "git init of the scratch checkout failed: {status}");
        scratch
    }

    fn checkout(&self) -> PathBuf {
        self.0.join("checkout")
    }

    /// Runs the copy of the script with the caller's environment, but `variables` in place of
    /// [`SCRIPT_VARIABLES`], without [`GIT_VARIABLES`], with `HOME` in the scratch directory, and
    /// with the caller's `PATH` behind the fake bazelisk's directory.
    fn run(&self, variables: &[(&str, &Path)]) -> Output {
        self.run_in(&self.checkout(), variables)
    }

    /// Runs the copy of the script in `checkout` as [`Scratch::run`] runs the scratch
    /// checkout's.
    fn run_in(&self, checkout: &Path, variables: &[(&str, &Path)]) -> Output {
        let caller = env::var_os("PATH").expect("the test runs with a PATH");
        let fake = self.0.join("path");
        let directories = [fake].into_iter().chain(env::split_paths(&caller));
        let path: OsString = env::join_paths(directories).expect("the PATH can be joined");
        let script = checkout.join("bazel/bazel.sh");
        assert!(script.is_file(), "the copy of the script exists");
        let mut command = Command::new("bash");
        let _: &mut Command = command.arg(&script).arg("version").current_dir(&self.0);
        for name in SCRIPT_VARIABLES.iter().chain(GIT_VARIABLES) {
            let _: &mut Command = command.env_remove(name);
        }
        let _: &mut Command =
            command.env("PATH", path).env("HOME", &self.0).envs(variables.iter().copied());
        let output = command.output().expect("bash starts");
        assert!(output.stdout.is_empty(), "the script prints nothing to stdout here");
        output
    }

    /// Asserts that `output` is a refusal that starts with `message` and says [`REFUSAL`], and
    /// that the script wrote no `.bazelrc.local` and created no `cache`.
    fn assert_refused(&self, output: &Output, message: &str, cache: &Path) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "refused with exit code 1: {stderr}");
        assert!(stderr.starts_with(message), "the refusal starts with {message:?}: {stderr}");
        assert!(stderr.contains(REFUSAL), "the refusal says why: {stderr}");
        assert!(stderr.contains("\nSet "), "the refusal says how to fix it: {stderr}");
        let local = self.checkout().join(".bazelrc.local");
        assert!(!local.exists(), "nothing is written to .bazelrc.local: {stderr}");
        assert!(!cache.exists(), "the cache {} is not created", cache.display());
    }

    /// Asserts that the run passed the checks and wrote `cache` and `jobs` into
    /// `.bazelrc.local`, each as a whole word, and then found no pinned bazelisk.
    fn assert_written(&self, output: &Output, cache: &Path, jobs: &str) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("not the pinned bazelisk"), "the fake is skipped: {stderr}");
        assert!(!output.status.success(), "no pinned bazelisk is found: {stderr}");
        let local = fs::read_to_string(self.checkout().join(".bazelrc.local"))
            .unwrap_or_else(|error| panic!(".bazelrc.local is written: {error}: {stderr}"));
        let disk = format!("common --disk_cache={}/disk\n", cache.display());
        assert!(local.contains(&disk), "the cache is written: {local}");
        for flag in ["--jobs=", "--local_resources=cpu=", "--local_test_jobs="] {
            let line = format!("common {flag}{jobs}\n");
            assert!(local.contains(&line), "{line:?} is written: {local}");
        }
        assert!(cache.join("disk").is_dir(), "the cache is created");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Removal is best effort: a failed removal must not hide the test's own failure, so it
        // is reported, not raised.
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove the scratch directory {}: {error}", self.0.display());
        }
    }
}

// Goal: a cache directory with ASCII whitespace or a control character, or one of # ' " \, set
// directly or reached through XDG_CACHE_HOME, is refused before anything is written.
#[test]
fn a_cache_that_would_change_its_rc_line_is_refused() {
    let scratch = Scratch::new("cache");
    let jobs = Path::new("4");
    for name in REFUSED_CACHES {
        let cache = scratch.0.join(name);
        let output = scratch.run(&[("NAMI_BAZEL_CACHE", &cache), ("NAMI_BAZEL_JOBS", jobs)]);
        scratch.assert_refused(&output, "bazel.sh: the cache ", &cache);
    }
    let base = scratch.0.join("an xdg cache");
    let output = scratch.run(&[("XDG_CACHE_HOME", &base), ("NAMI_BAZEL_JOBS", jobs)]);
    scratch.assert_refused(&output, "bazel.sh: the cache ", &base.join("nami-bazel"));
}

// Goal: a worktree below the main checkout's .claude/worktrees/, run without NAMI_BAZEL_CACHE
// and XDG_CACHE_HOME, keeps its caches in $HOME/.cache/nami-bazel like any checkout, and
// creates no cache in the main checkout's .claude/worktrees/bazel-cache.
#[test]
fn a_worktree_defaults_to_the_home_cache() {
    let scratch = Scratch::new("worktree");
    let checkout = scratch.checkout();
    let worktree = worktree(&scratch);
    let output = scratch.run_in(&worktree, &[("NAMI_BAZEL_JOBS", Path::new("4"))]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not the pinned bazelisk"), "the checks pass: {stderr}");
    let local = fs::read_to_string(worktree.join(".bazelrc.local"))
        .unwrap_or_else(|error| panic!(".bazelrc.local is written: {error}: {stderr}"));
    let cache = scratch.0.join(".cache/nami-bazel");
    let disk = format!("common --disk_cache={}/disk\n", cache.display());
    assert!(local.contains(&disk), "the home cache is written: {local}");
    assert!(cache.join("disk").is_dir(), "the home cache is created");
    let shared = checkout.join(".claude/worktrees/bazel-cache");
    assert!(!shared.exists(), "no cache is created in {}", shared.display());
}

// Goal: from a worktree, a NAMI_BAZEL_CACHE in the main checkout's .claude/worktrees/bazel-cache,
// once the one cache allowed inside a checkout, is refused like any cache in the main checkout,
// and one inside the worktree itself is refused too, before anything is written.
#[test]
fn a_cache_inside_a_checkout_is_refused_from_a_worktree() {
    let scratch = Scratch::new("inside");
    let checkout = scratch.checkout();
    let worktree = worktree(&scratch);
    // The script compares the cache with the checkouts' resolved paths as text, and the scratch
    // directory may lie behind a symbolic link, as in Bazel's test sandbox.
    let real = |path: &Path| fs::canonicalize(path).expect("the scratch checkouts resolve");
    let shared = real(&checkout).join(".claude/worktrees/bazel-cache");
    let own = real(&worktree).join("cache");
    for (cache, reason) in [(&shared, "inside the main checkout "), (&own, "inside this checkout.")]
    {
        let variables =
            [("NAMI_BAZEL_CACHE", cache.as_path()), ("NAMI_BAZEL_JOBS", Path::new("4"))];
        let output = scratch.run_in(&worktree, &variables);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "refused with exit code 1: {stderr}");
        let message = format!("bazel.sh: the cache {} is {reason}", cache.display());
        assert!(stderr.starts_with(&message), "the refusal starts with {message:?}: {stderr}");
        assert!(stderr.contains("\nSet NAMI_BAZEL_CACHE "), "it says how to fix it: {stderr}");
        let local = worktree.join(".bazelrc.local");
        assert!(!local.exists(), "nothing is written to .bazelrc.local: {stderr}");
        assert!(!cache.exists(), "the cache {} is not created", cache.display());
    }
}

/// Makes a worktree of the scratch checkout at `.claude/worktrees/one`, below the main checkout,
/// with its own copy of the script, and returns its path.
fn worktree(scratch: &Scratch) -> PathBuf {
    let checkout = scratch.checkout();
    let worktree = checkout.join(".claude/worktrees/one");
    let tree = worktree.to_str().expect("the scratch path is UTF-8");
    // No signing and no hooks: the caller's git configuration must not reach the scratch commit.
    let config = [
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=/dev/null",
    ];
    let commit = ["commit", "-q", "--allow-empty", "-m", "base"];
    let add = ["worktree", "add", "-q", "--detach", tree];
    for args in [[&config[..], &commit[..]].concat(), add.to_vec()] {
        let mut git = Command::new("git");
        let _: &mut Command = git.arg("-C").arg(&checkout).args(&args);
        for variable in GIT_VARIABLES {
            let _: &mut Command = git.env_remove(variable);
        }
        let status = git.status().expect("git starts");
        assert!(status.success(), "git {args:?} in the scratch checkout failed: {status}");
    }
    fs::create_dir_all(worktree.join("bazel")).expect("the worktree is writable");
    let script = checkout.join("bazel/bazel.sh");
    let _bytes: u64 = fs::copy(&script, worktree.join("bazel/bazel.sh")).expect("it is copied");
    assert!(worktree.join(".git").is_file(), "the worktree has a .git file");
    worktree
}

// Goal: a NAMI_BAZEL_JOBS with the same bytes, such as one with a flag after it, is refused
// before anything is written.
#[test]
fn jobs_that_would_change_their_rc_lines_are_refused() {
    let scratch = Scratch::new("jobs");
    let cache = scratch.0.join("cache");
    for jobs in REFUSED_JOBS {
        let variables = [("NAMI_BAZEL_CACHE", cache.as_path()), ("NAMI_BAZEL_JOBS", jobs.as_ref())];
        let output = scratch.run(&variables);
        scratch.assert_refused(&output, "bazel.sh: NAMI_BAZEL_JOBS is ", &cache);
    }
}

// Goal: a plain cache and a jobs count, a whole number or Bazel's own HOST_CPUS*.5, pass the
// checks and reach .bazelrc.local as whole words, and an empty NAMI_BAZEL_JOBS means 8.
#[test]
fn plain_values_are_written() {
    let scratch = Scratch::new("plain");
    let cache = scratch.0.join("cache-1.a_b+c@d");
    for (jobs, written) in [("16", "16"), ("HOST_CPUS*.5", "HOST_CPUS*.5"), ("", "8")] {
        let variables = [("NAMI_BAZEL_CACHE", cache.as_path()), ("NAMI_BAZEL_JOBS", jobs.as_ref())];
        let output = scratch.run(&variables);
        scratch.assert_written(&output, &cache, written);
    }
}

// Goal: in a UTF-8 locale, a cache whose name holds a space outside ASCII, U+3000, which Bazel
// reads as part of the word, passes the checks and is written.
#[test]
fn a_space_outside_ascii_is_written_in_a_utf8_locale() {
    let scratch = Scratch::new("utf8");
    let space = char::from_u32(0x3000).expect("U+3000 is a char");
    let cache = scratch.0.join(format!("cache{space}one"));
    let locale = Path::new("C.UTF-8");
    let jobs = Path::new("4");
    let output =
        scratch.run(&[("NAMI_BAZEL_CACHE", &cache), ("NAMI_BAZEL_JOBS", jobs), ("LC_ALL", locale)]);
    scratch.assert_written(&output, &cache, "4");
}

// Goal: a process that the script starts and that outlives it, as the Bazel server does, holds
// no descriptor of the caller's above 2, so a lock that `flock <lock> bazel/check.sh` gave the
// script is free once the script has exited. The script's `sha256sum` here is a fake that leaves
// a sleeper behind with its standard streams on /dev/null, like a daemon.
#[test]
fn a_process_left_running_holds_no_lock_of_the_caller() {
    let scratch = Scratch::new("flock");
    let pid_file = scratch.0.join("sleeper.pid");
    let fake = scratch.0.join("path/sha256sum");
    let body = format!(
        "#!/bin/sh\nsleep 30 < /dev/null > /dev/null 2>&1 &\necho $! > '{}'\necho 0\n",
        pid_file.display()
    );
    fs::write(&fake, body).expect("the fake sha256sum is written");
    let chmod = Command::new("chmod").arg("755").arg(&fake).status().expect("chmod starts");
    assert!(chmod.success(), "the fake sha256sum is made executable: {chmod}");
    let lock = scratch.0.join("heavy.lock");
    let cache = scratch.0.join("cache");
    let variables = [("NAMI_BAZEL_CACHE", cache.as_path()), ("NAMI_BAZEL_JOBS", Path::new("4"))];
    let mut sleeper = Sleeper { pid_file, killed: false };
    let output = run_holding_lock(&scratch, &lock, &variables);
    let free = File::open(&lock).expect("the lock file exists").try_lock();
    let killed = sleeper.kill();
    assert!(killed.is_ok(), "the sleeper was still running: {killed:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not the pinned bazelisk"), "the checks pass: {stderr}");
    assert!(free.is_ok(), "the lock is free once the script has exited: {free:?}: {stderr}");
}

/// The sleeper that the fake `sha256sum` leaves behind, by the file it writes its pid to. Unless
/// the test has killed it, it is killed on drop, so that a failed assertion does not leave it
/// running.
struct Sleeper {
    pid_file: PathBuf,
    killed: bool,
}

impl Sleeper {
    /// Sends the sleeper SIGTERM, which fails when it is no longer running or never started.
    fn kill(&mut self) -> Result<(), String> {
        self.killed = true;
        let text = fs::read_to_string(&self.pid_file)
            .map_err(|error| format!("the fake sha256sum left no pid: {error}"))?;
        let number: i32 =
            text.trim().parse().map_err(|error| format!("the pid {text:?}: {error}"))?;
        let pid =
            Pid::from_raw(number).ok_or_else(|| format!("the pid {number} is not positive"))?;
        kill_process(pid, Signal::TERM).map_err(|error| format!("kill {number}: {error}"))
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        // Best effort, as for the scratch directory: a failed kill must not hide the test's own
        // failure, so it is reported, not raised.
        if !self.killed
            && let Err(error) = self.kill()
        {
            eprintln!("cannot kill the sleeper: {error}");
        }
    }
}

/// Runs the scratch checkout's copy of the script as [`Scratch::run`] does, but as `flock <lock>`
/// runs its command: with the lock held on descriptor 3, which the script inherits. The test
/// takes the lock itself, as no `flock` program is pinned, and hands it over as the standard
/// input of a bash that moves it to descriptor 3, so that no other test's process inherits it.
/// The test's own descriptor of the lock is closed before this returns.
fn run_holding_lock(scratch: &Scratch, lock: &Path, variables: &[(&str, &Path)]) -> Output {
    let caller = env::var_os("PATH").expect("the test runs with a PATH");
    let directories = [scratch.0.join("path")].into_iter().chain(env::split_paths(&caller));
    let path: OsString = env::join_paths(directories).expect("the PATH can be joined");
    let script = scratch.checkout().join("bazel/bazel.sh");
    assert!(script.is_file(), "the copy of the script exists");
    let held = File::create(lock).expect("the lock file is created");
    held.lock().expect("the lock is taken");
    let mut command = Command::new("bash");
    let _: &mut Command = command
        .args(["-c", "exec 3<&0 < /dev/null && exec bash \"$0\" version"])
        .arg(&script)
        .stdin(Stdio::from(held.try_clone().expect("the lock's descriptor is duplicated")))
        .current_dir(&scratch.0);
    for name in SCRIPT_VARIABLES.iter().chain(GIT_VARIABLES) {
        let _: &mut Command = command.env_remove(name);
    }
    let _: &mut Command =
        command.env("PATH", path).env("HOME", &scratch.0).envs(variables.iter().copied());
    let output = command.output().expect("bash starts");
    drop(command);
    drop(held);
    assert!(output.stdout.is_empty(), "the script prints nothing to stdout here");
    output
}
