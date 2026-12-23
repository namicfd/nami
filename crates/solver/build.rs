//! Gathers the build fields of a checkpoint's index at compile time (ADR-0041, point 6), with `std`
//! only.
//!
//! It gives the library, through `cargo:rustc-env`:
//!
//! - `NAMI_BUILD_RUSTC`: the first line of `rustc -vV`, for the compiler in `RUSTC`;
//! - `NAMI_BUILD_CARGO_LOCK`: an FNV-1a 64 hash of `Cargo.lock`;
//! - `NAMI_BUILD_TARGET`: the target triple, from `TARGET`, which cargo and `rules_rust` set;
//! - `NAMI_BUILT_BY`: `cargo` or `bazel`;
//! - under cargo, `NAMI_BUILD_COMMIT` and `NAMI_BUILD_DIRTY` (`true` or `false`), from git: dirty
//!   when a tracked file differs from the commit, or an untracked file is not ignored.
//!
//! Under Bazel (`NAMI_BUILD_SYSTEM=bazel`), the script runs in a sandbox without the checkout's
//! git. It reads the lockfile at `NAMI_CARGO_LOCK`, and `bazel/cargo_package.bzl` gives the
//! library the commit and the dirty flag itself, so the script must not set them too. A cargo
//! build cannot take that branch: cargo sets `CARGO_MANIFEST_PATH` for a build script and
//! `rules_rust` does not, so `NAMI_BUILD_SYSTEM=bazel` under cargo fails the build. Under cargo,
//! the lockfile is always the workspace's `Cargo.lock`, and the commit and the dirty flag always
//! come from git. Any failure fails the build: an output never records a field that was not
//! measured.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// FNV-1a 64's offset basis.
const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;

/// FNV-1a 64's prime.
const FNV_PRIME: u64 = 0x0100_0000_01B3;

/// How the build is run: the build system sets `NAMI_BUILD_SYSTEM` to `bazel`, and cargo leaves
/// it unset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuildSystem {
    /// Cargo, in a git checkout.
    Cargo,
    /// Bazel, in a sandbox without git.
    Bazel,
}

fn main() {
    println!("cargo:rerun-if-env-changed=NAMI_BUILD_SYSTEM");
    let system = match env::var("NAMI_BUILD_SYSTEM") {
        Ok(value) if value == "bazel" => BuildSystem::Bazel,
        Err(env::VarError::NotPresent) => BuildSystem::Cargo,
        other => panic!("NAMI_BUILD_SYSTEM must be `bazel` or unset, not {other:?}"),
    };
    let under_cargo = env::var_os("CARGO_MANIFEST_PATH").is_some();
    assert_eq!(
        system == BuildSystem::Cargo,
        under_cargo,
        "NAMI_BUILD_SYSTEM=bazel is set by Bazel only: cargo sets CARGO_MANIFEST_PATH for a build \
         script, so unset NAMI_BUILD_SYSTEM for a cargo build"
    );
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let shown = manifest.display();
    assert!(manifest.is_dir(), "CARGO_MANIFEST_DIR is the package's directory: {shown}");
    let lockfile = match system {
        BuildSystem::Cargo => manifest.join("../../Cargo.lock"),
        BuildSystem::Bazel => {
            let named = env::var_os("NAMI_CARGO_LOCK");
            PathBuf::from(named.expect("under Bazel, NAMI_CARGO_LOCK names the lockfile"))
        }
    };
    emit("NAMI_BUILD_RUSTC", &rustc_version());
    emit("NAMI_BUILD_CARGO_LOCK", &lockfile_hash(&lockfile));
    let target = env::var("TARGET").expect("cargo and rules_rust set TARGET for a build script");
    emit("NAMI_BUILD_TARGET", &target);
    match system {
        BuildSystem::Cargo => {
            emit("NAMI_BUILT_BY", "cargo");
            let (commit, dirty) = git_state(&manifest);
            emit("NAMI_BUILD_COMMIT", &commit);
            emit("NAMI_BUILD_DIRTY", if dirty { "true" } else { "false" });
        }
        BuildSystem::Bazel => emit("NAMI_BUILT_BY", "bazel"),
    }
}

/// Gives the library the compile-time variable `name`, asserting that `value` is one line that
/// an index can quote.
fn emit(name: &str, value: &str) {
    assert!(!value.is_empty(), "{name} must not be empty");
    let quotable = value.chars().all(|c| c != '"' && c != '\\' && !c.is_control());
    assert!(quotable, "{name} must be one line without quotes or backslashes: {value:?}");
    println!("cargo:rustc-env={name}={value}");
}

/// The first line of `$RUSTC -vV`, such as `rustc 1.100.0 (… 2026-…)`.
fn rustc_version() -> String {
    let rustc = env::var_os("RUSTC").expect("cargo and rules_rust set RUSTC for a build script");
    let output = Command::new(&rustc).arg("-vV").output().expect("`rustc -vV` runs");
    assert!(output.status.success(), "`rustc -vV` failed: {}", output.status);
    let text = String::from_utf8(output.stdout).expect("`rustc -vV` writes UTF-8");
    let line = text.lines().next().expect("`rustc -vV` writes a line").to_owned();
    assert!(line.starts_with("rustc "), "`rustc -vV` starts with `rustc `: {line:?}");
    line
}

/// `fnv1a64:` and the FNV-1a 64 hash of the lockfile at `path`, in 16 hexadecimal digits.
fn lockfile_hash(path: &Path) -> String {
    println!("cargo:rerun-if-changed={}", path.display());
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    assert!(!bytes.is_empty(), "{} must not be empty", path.display());
    // The published FNV-1a 64 test vector for `a`, which a wrong constant would fail.
    assert_eq!(fnv1a64(b"a"), 0xAF63_DC4C_8601_EC8C, "FNV-1a 64 hashes `a` as published");
    format!("fnv1a64:{:016x}", fnv1a64(&bytes))
}

/// The FNV-1a 64 hash of `bytes`.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(FNV_OFFSET, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME))
}

/// The checkout's commit, and whether the working tree differs from it: a tracked file that is
/// changed, or an untracked file that git does not ignore. The script runs again when the commit
/// or any tracked file changes, so the flag stays current for every change to a tracked file.
fn git_state(manifest: &Path) -> (String, bool) {
    let top = PathBuf::from(git(manifest, &["rev-parse", "--show-toplevel"]));
    let commit = git(&top, &["rev-parse", "HEAD"]);
    let hexadecimal = commit.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
    assert_eq!(commit.len(), 40, "HEAD is a 40-digit hash: {commit:?}");
    assert!(hexadecimal, "HEAD is in lower-case hexadecimal: {commit:?}");
    // A user's `status.showUntrackedFiles=no` would hide the untracked files, so the option is
    // named, as in `bazel/workspace_status.sh`.
    let status = git(&top, &["status", "--porcelain", "--untracked-files=normal"]);
    let git_directory = PathBuf::from(git(&top, &["rev-parse", "--absolute-git-dir"]));
    let shared = git(&top, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let common = PathBuf::from(shared);
    let refs = [git_directory.join("HEAD"), common.join("refs/heads"), common.join("packed-refs")];
    // A path that does not exist makes cargo run the script on every build, and a missing
    // `packed-refs` only means that every ref is a file under `refs/heads`.
    for watched in refs.iter().filter(|watched| watched.exists()) {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
    let tracked = git(&top, &["ls-files", "-z", "--full-name"]);
    let mut count = 0_u32;
    for file in tracked.split('\0').filter(|file| !file.is_empty()) {
        println!("cargo:rerun-if-changed={}", top.join(file).display());
        count += 1;
    }
    assert!(count > 0, "a checkout tracks files");
    (commit, !status.is_empty())
}

/// The output of `git <arguments>` run in `directory`, which must succeed, without the line
/// break or blanks at its end.
fn git(directory: &Path, arguments: &[&str]) -> String {
    assert!(!arguments.is_empty(), "a git command has arguments");
    // `status` would otherwise refresh `.git/index`, which can collide with a commit that
    // holds `index.lock` at the same time.
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(directory)
        .args(arguments)
        .output()
        .unwrap_or_else(|error| panic!("`git {}` could not run: {error}", arguments.join(" ")));
    assert!(
        output.status.success(),
        "`git {}` failed: a cargo build records the commit, so it needs a git checkout: {}",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let text = String::from_utf8(output.stdout).expect("git writes UTF-8 here");
    text.trim_end().to_owned()
}
