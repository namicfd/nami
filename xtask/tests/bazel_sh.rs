//! `bazel/bazel.sh` writes the cache's directory and `NAMI_BAZEL_JOBS` into `.bazelrc.local`,
//! which `.bazelrc` imports into every Bazel run. Bazel splits a line of that file into words at
//! whitespace, ends it at a `#`, and reads `'` and `"` as quotes and `\` as an escape, so a value
//! with one of those, or with a newline, could add or change a flag of every run. The script
//! refuses such a cache, and a `NAMI_BAZEL_JOBS` that is not a positive whole number without a
//! leading zero, before it creates the cache or writes the file.
//!
//! This runs a copy of the script in a scratch git checkout. A `bazelisk` that is not the pinned
//! one comes first on its `PATH`, so a run that gets past the checks finds no bazelisk and stops.
#![cfg(unix)]

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, fs, process};

/// Names of cache directories, below the scratch directory, that the script must refuse: each
/// holds a character that splits or ends a line of `.bazelrc.local`, or a control character.
const REFUSED_CACHES: &[&str] = &[
    "a cache",
    "cache\n--test_env=X",
    "cache\t--test_env=X",
    "cache\r--test_env=X",
    "cache\x01",
    "cache#comment",
    "cache'quoted'",
    "cache\"quoted\"",
    "cache\\escaped",
];

/// Values of `NAMI_BAZEL_JOBS` that the script must refuse: none is a positive whole number
/// without a leading zero.
const REFUSED_JOBS: &[&str] =
    &["0", "08", "-1", "x", "8 --action_env=X", "8\n--test_env=X", " 8", "8\t"];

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
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("its mode is set");
        let status = Command::new("git")
            .args(["-c", "init.defaultBranch=main", "init", "-q"])
            .arg(scratch.checkout())
            .status()
            .expect("git starts");
        assert!(status.success(), "git init of the scratch checkout failed: {status}");
        scratch
    }

    fn checkout(&self) -> PathBuf {
        self.0.join("checkout")
    }

    /// Runs the copy of the script with `variables` and the caller's `PATH` behind the fake
    /// bazelisk's directory, and nothing else in its environment.
    fn run(&self, variables: &[(&str, &Path)]) -> Output {
        let caller = env::var_os("PATH").expect("the test runs with a PATH");
        let fake = self.0.join("path");
        let directories = [fake].into_iter().chain(env::split_paths(&caller));
        let path: OsString = env::join_paths(directories).expect("the PATH can be joined");
        let script = self.checkout().join("bazel/bazel.sh");
        assert!(script.is_file(), "the copy of the script exists");
        let output = Command::new("bash")
            .arg(&script)
            .arg("version")
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.0)
            .envs(variables.iter().copied())
            .current_dir(&self.0)
            .output()
            .expect("bash starts");
        assert!(output.stdout.is_empty(), "the script prints nothing to stdout here");
        output
    }

    /// Asserts that `output` is a refusal whose message starts with `message`, and that the
    /// script wrote no `.bazelrc.local` and created no `cache`.
    fn assert_refused(&self, output: &Output, message: &str, cache: &Path) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "refused with exit code 1: {stderr}");
        assert!(stderr.starts_with(message), "the refusal starts with {message:?}: {stderr}");
        assert!(stderr.contains("Set "), "the refusal says how to fix it: {stderr}");
        let local = self.checkout().join(".bazelrc.local");
        assert!(!local.exists(), "nothing is written to .bazelrc.local: {stderr}");
        assert!(!cache.exists(), "the cache {} is not created", cache.display());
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

// Goal: a cache directory with whitespace, a newline, a control character or one of # ' " \,
// set directly or reached through XDG_CACHE_HOME, is refused before anything is written.
#[test]
fn a_cache_that_would_split_its_rc_line_is_refused() {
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

// Goal: a NAMI_BAZEL_JOBS that is not a positive whole number without a leading zero, such as
// one with a flag after it, is refused before anything is written.
#[test]
fn jobs_that_are_not_a_positive_whole_number_are_refused() {
    let scratch = Scratch::new("jobs");
    let cache = scratch.0.join("cache");
    for jobs in REFUSED_JOBS {
        let variables = [("NAMI_BAZEL_CACHE", cache.as_path()), ("NAMI_BAZEL_JOBS", jobs.as_ref())];
        let output = scratch.run(&variables);
        scratch.assert_refused(&output, "bazel.sh: NAMI_BAZEL_JOBS is ", &cache);
    }
}

// Goal: a plain cache and jobs count pass the checks and reach .bazelrc.local as whole words,
// and an empty NAMI_BAZEL_JOBS means 8; the run then stops, as no pinned bazelisk is found.
#[test]
fn plain_values_are_written() {
    let scratch = Scratch::new("plain");
    let cache = scratch.0.join("cache-1.a_b+c@d");
    for (jobs, written) in [("16", "16"), ("", "8")] {
        let variables = [("NAMI_BAZEL_CACHE", cache.as_path()), ("NAMI_BAZEL_JOBS", jobs.as_ref())];
        let output = scratch.run(&variables);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("not the pinned bazelisk"), "the fake is skipped: {stderr}");
        assert!(!output.status.success(), "no pinned bazelisk is found: {stderr}");
        let local = fs::read_to_string(scratch.checkout().join(".bazelrc.local"))
            .unwrap_or_else(|error| panic!(".bazelrc.local is written: {error}: {stderr}"));
        let disk = format!("common --disk_cache={}/disk\n", cache.display());
        assert!(local.contains(&disk), "the cache is written: {local}");
        let line = format!("common --jobs={written}\n");
        assert!(local.contains(&line), "{line:?} is written: {local}");
        assert!(cache.join("disk").is_dir(), "the cache is created");
    }
}
