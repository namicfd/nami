//! `cargo xtask dylint`: runs the dylint lints, and never skips a crate after a lint changed.
//!
//! cargo decides whether to check a crate again from that crate's own inputs. The lint library
//! is not one of them. After a change in `lints/`, cargo therefore calls every unchanged crate
//! fresh, and the new lint never runs on it: locally, and in CI when `target/` comes from a
//! cache. The dylint driver does tell cargo to track the environment variable
//! `DYLINT_RUSTFLAGS`. This command puts a fingerprint of the lint library into that variable,
//! so that a changed library makes cargo check every crate again (ADR-0018).
//!
//! The members that [`SKIPPED`] names are left out by name: the lints' nightly cannot build
//! gpui, which `taskui` depends on, until the lints move to a nightly that can
//! (ADR-20261203-0900). Every other member is linted, under `apps/` or not. The root
//! toolchain still builds, tests and lints the skipped members with clippy.
//!
//! Outside CI the check of the workspace is incremental. The dylint driver compiles every
//! workspace crate itself, past any `rustc-wrapper` cache, so without incremental state each
//! change re-lints its crate from scratch: about 10 CPU seconds for an edit in `xtask`, and half
//! that with it. The option goes after `--`, so it reaches only the check of the workspace, not
//! the build of the lint library, which `cargo dylint` runs as a cargo command of its own and
//! which stays cacheable (sccache refuses incremental crates). The lints report the same
//! diagnostics either way: rustc replays the diagnostics of the parts it reuses, and the
//! library's fingerprint in `DYLINT_RUSTFLAGS` is a `--cfg`, which rustc tracks, so a changed
//! library starts the incremental state afresh. CI sets `CI`, and there the check stays as it
//! was: the gate's `target/` starts cold, so incremental state would only cost, and the
//! authority (ADR-0009) does not depend on incremental compilation.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, io};

/// Files of the lint library outside `lints/src` that decide what the lints do.
const LINT_FILES: [&str; 3] = ["lints/Cargo.toml", "lints/Cargo.lock", "lints/rust-toolchain.toml"];

/// Directory holding the lint sources.
const LINT_SOURCES: &str = "lints/src";

/// Upper bound on directories walked below `lints/src`.
const DIRECTORIES_MAX: u32 = 1_000;

/// Offset basis of the 64-bit FNV-1a hash.
pub(crate) const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;

/// Prime of the 64-bit FNV-1a hash.
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// The workspace members that the dylint lints skip, by package name, and only these
/// (ADR-20261203-0900). Each needs a crate that the lints' nightly cannot build.
pub const SKIPPED: [&str; 1] = ["taskui"];

/// The option of `cargo check` that makes the check of the workspace incremental. It overrides
/// a `build.incremental = false` in the user's cargo configuration.
pub const INCREMENTAL: [&str; 2] = ["--config", "build.incremental=true"];

/// The environment variable that CI services set, GitHub Actions among them.
const CI_VARIABLE: &str = "CI";

/// How the dylint driver checks the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// From scratch for every crate that changed: in CI.
    Fresh,
    /// With rustc's incremental state, through [`INCREMENTAL`]: everywhere else.
    Incremental,
}

/// The arguments of `cargo`: every lint on every workspace member and target, except the
/// members that [`SKIPPED`] names, checked as `check` says.
#[must_use]
pub fn arguments(check: Check) -> Vec<String> {
    let mut arguments: Vec<String> =
        ["dylint", "--all", "--", "--workspace"].map(str::to_owned).into();
    for member in SKIPPED {
        assert!(!member.is_empty() && !member.contains(['*', '?', '[']), "a name: {member}");
        arguments.extend(["--exclude".to_owned(), member.to_owned()]);
    }
    arguments.extend(["--all-targets", "--locked"].map(str::to_owned));
    if check == Check::Incremental {
        arguments.extend(INCREMENTAL.map(str::to_owned));
    }
    let separator = arguments.get(2).map(String::as_str);
    assert_eq!(separator, Some("--"), "what follows `--` goes to `cargo check`: {arguments:?}");
    arguments
}

/// How the workspace is checked, given the value of the `CI` variable: incrementally only where
/// CI does not set it.
#[must_use]
pub fn check(ci: Option<&OsStr>) -> Check {
    if ci.is_none() { Check::Incremental } else { Check::Fresh }
}

/// Runs `cargo dylint` over the workspace with the library's fingerprint in `DYLINT_RUSTFLAGS`.
pub fn run(root: &Path) -> ExitCode {
    let fingerprint = match fingerprint(root) {
        Ok(fingerprint) => fingerprint,
        Err(error) => {
            eprintln!("dylint: cannot read the lint library under lints/: {error}");
            return ExitCode::FAILURE;
        }
    };
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let outcome = Command::new(cargo)
        .args(arguments(check(env::var_os(CI_VARIABLE).as_deref())))
        .env("DYLINT_RUSTFLAGS", rustflags(env::var("DYLINT_RUSTFLAGS").ok(), fingerprint))
        .current_dir(root)
        .status();
    match outcome {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("dylint: cannot run `cargo dylint`: {error}; is cargo-dylint installed?");
            ExitCode::FAILURE
        }
    }
}

/// The value of `DYLINT_RUSTFLAGS`: what the caller had set, plus a `--cfg` that names the
/// library's fingerprint. No code reads that cfg; it only makes cargo notice the change.
#[must_use]
pub fn rustflags(existing: Option<String>, fingerprint: u64) -> String {
    let marker = format!("--cfg nami_lints_{fingerprint:016x}");
    match existing {
        Some(flags) if !flags.trim().is_empty() => format!("{} {marker}", flags.trim()),
        _ => marker,
    }
}

/// Hashes the path and the contents of every file that decides what the lints do.
///
/// # Errors
///
/// Returns an error if a file of the lint library cannot be read.
pub fn fingerprint(root: &Path) -> io::Result<u64> {
    let mut files: Vec<PathBuf> = LINT_FILES.iter().map(PathBuf::from).collect();
    files.extend(source_files(root)?);
    files.sort();
    assert!(files.len() > LINT_FILES.len(), "the lint library has at least one source file");
    let mut hash = FNV_OFFSET;
    for relative in &files {
        hash = fnv1a(hash, relative.to_string_lossy().as_bytes());
        hash = fnv1a(hash, &[0]);
        hash = fnv1a(hash, &fs::read(root.join(relative))?);
        hash = fnv1a(hash, &[0]);
    }
    Ok(hash)
}

/// Lists every file below `lints/src`, relative to `root`.
fn source_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut pending = vec![PathBuf::from(LINT_SOURCES)];
    let mut found = Vec::new();
    for _ in 0..DIRECTORIES_MAX {
        let Some(directory) = pending.pop() else {
            return Ok(found);
        };
        for entry in fs::read_dir(root.join(&directory))? {
            let relative = directory.join(entry?.file_name());
            if root.join(&relative).is_dir() {
                pending.push(relative);
            } else {
                found.push(relative);
            }
        }
    }
    panic!("lints/src holds more than {DIRECTORIES_MAX} directories");
}

/// Continues a 64-bit FNV-1a hash over `bytes`.
pub(crate) fn fnv1a(hash: u64, bytes: &[u8]) -> u64 {
    // FNV multiplies modulo 2^64 by definition, so wrapping is the intended arithmetic.
    bytes.iter().fold(hash, |state, &byte| (state ^ u64::from(byte)).wrapping_mul(FNV_PRIME))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use super::{
        Check, FNV_OFFSET, INCREMENTAL, SKIPPED, arguments, check, fingerprint, fnv1a, rustflags,
    };

    /// The members that cargo checks with `arguments`, out of `members`, which are (package
    /// name, directory) pairs: all of them under `--workspace`, less each `--exclude`d name.
    /// The directory plays no part, as in cargo, which excludes by package name. Any argument
    /// for cargo other than these, `--all-targets`, `--locked` and the [`INCREMENTAL`]
    /// configuration fails, so that no other way to select packages can slip past this model.
    fn linted<'member>(
        arguments: &[String],
        members: &[(&'member str, &str)],
    ) -> Vec<&'member str> {
        let cargo: Vec<&str> = arguments
            .iter()
            .map(String::as_str)
            .skip_while(|&argument| argument != "--")
            .skip(1)
            .collect();
        assert!(cargo.contains(&"--workspace"), "every member is selected: {cargo:?}");
        let mut excluded = Vec::new();
        let mut option = None;
        for &word in &cargo {
            match option.take() {
                Some("--exclude") => excluded.push(word),
                Some(_) => assert_eq!(word, INCREMENTAL[1], "the only configuration it sets"),
                None => match word {
                    "--exclude" | "--config" => option = Some(word),
                    "--workspace" | "--all-targets" | "--locked" => {}
                    other => panic!("an argument this model does not know: {other}"),
                },
            }
        }
        assert!(option.is_none(), "every option has its value: {cargo:?}");
        members.iter().map(|&(name, _)| name).filter(|name| !excluded.contains(name)).collect()
    }

    fn library(name: &str) -> PathBuf {
        let root = env::temp_dir().join(format!("nami-dylint-{name}-{}", process::id()));
        fs::create_dir_all(root.join("lints/src/nested")).unwrap();
        fs::write(root.join("lints/Cargo.toml"), "[package]\n").unwrap();
        fs::write(root.join("lints/Cargo.lock"), "version = 4\n").unwrap();
        fs::write(root.join("lints/rust-toolchain.toml"), "[toolchain]\n").unwrap();
        fs::write(root.join("lints/src/lib.rs"), "mod a;\n").unwrap();
        fs::write(root.join("lints/src/nested/a.rs"), "fn a() {}\n").unwrap();
        root
    }

    fn fingerprint_after(name: &str, change: impl FnOnce(&Path)) -> (u64, u64) {
        let root = library(name);
        let before = fingerprint(&root).unwrap();
        change(&root);
        let after = fingerprint(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        (before, after)
    }

    // Goal: the hash is FNV-1a. The expected values are the published test vectors for the
    // empty string, "a" and "foobar".
    #[test]
    fn fnv1a_matches_the_published_vectors() {
        assert_eq!(fnv1a(FNV_OFFSET, b""), 0xCBF2_9CE4_8422_2325);
        assert_eq!(fnv1a(FNV_OFFSET, b"a"), 0xAF63_DC4C_8601_EC8C);
        assert_eq!(fnv1a(FNV_OFFSET, b"foobar"), 0x8594_4171_F739_67E8);
    }

    // Goal: the fingerprint stays the same while nothing changes, so cargo keeps its cache.
    #[test]
    fn fingerprint_is_stable() {
        let (before, after) = fingerprint_after("stable", |_| ());
        assert_eq!(before, after);
    }

    // Goal: a change to a lint source, at any depth, changes the fingerprint.
    #[test]
    fn fingerprint_follows_the_sources() {
        let (before, after) = fingerprint_after("source", |root| {
            fs::write(root.join("lints/src/nested/a.rs"), "fn a() { }\n").unwrap();
        });
        assert_ne!(before, after);
    }

    // Goal: a new source file changes the fingerprint, even an empty one.
    #[test]
    fn fingerprint_follows_new_files() {
        let (before, after) = fingerprint_after("added", |root| {
            fs::write(root.join("lints/src/b.rs"), "").unwrap();
        });
        assert_ne!(before, after);
    }

    // Goal: a toolchain bump changes the fingerprint: the lints link against that compiler.
    #[test]
    fn fingerprint_follows_the_toolchain() {
        let (before, after) = fingerprint_after("toolchain", |root| {
            fs::write(root.join("lints/rust-toolchain.toml"), "[toolchain]\nchannel = \"x\"\n")
                .unwrap();
        });
        assert_ne!(before, after);
    }

    // Goal: moving text from one file to the next changes the fingerprint: file boundaries
    // are part of the hash.
    #[test]
    fn fingerprint_separates_files() {
        let (before, after) = fingerprint_after("boundary", |root| {
            fs::write(root.join("lints/Cargo.lock"), "version = 4\n[").unwrap();
            fs::write(root.join("lints/Cargo.toml"), "package]\n").unwrap();
        });
        assert_ne!(before, after);
    }

    // Goal: the lints skip `taskui`, by its name, and nothing else: in a workspace with
    // `taskui`, another member under `apps/` and one outside it, the other two are linted,
    // whether the check is incremental or not, and the command is pinned word for word
    // (ADR-20261203-0900).
    #[test]
    fn the_lints_skip_only_taskui() {
        let members =
            [("kernels", "crates/kernels"), ("taskui", "apps/taskui"), ("viewer", "apps/viewer")];
        for how in [Check::Fresh, Check::Incremental] {
            let command = arguments(how);
            assert_eq!(linted(&command, &members), ["kernels", "viewer"], "{command:?}");
        }
        assert_eq!(SKIPPED, ["taskui"], "only taskui is skipped");
        let expected = "dylint --all -- --workspace --exclude taskui --all-targets --locked";
        assert_eq!(arguments(Check::Fresh).join(" "), expected, "the command cargo runs in CI");
    }

    // Goal: outside CI, and only there, the check of the workspace is incremental: the option
    // follows `--`, so it reaches `cargo check` and not the build of the lint library, and the
    // command is otherwise the one CI runs.
    #[test]
    fn the_check_is_incremental_outside_ci() {
        assert_eq!(check(None), Check::Incremental, "no CI variable: a local run");
        assert_eq!(check(Some(OsStr::new("true"))), Check::Fresh, "GitHub Actions sets CI=true");
        assert_eq!(check(Some(OsStr::new(""))), Check::Fresh, "any CI value counts");
        assert_eq!(INCREMENTAL, ["--config", "build.incremental=true"]);
        let expected = "dylint --all -- --workspace --exclude taskui --all-targets --locked \
                        --config build.incremental=true";
        let command = arguments(Check::Incremental);
        assert_eq!(command.join(" "), expected, "the command cargo runs locally");
        let separator = command.iter().position(|argument| argument == "--");
        assert_eq!(separator, Some(2), "the option goes to `cargo check`, after `--`");
    }

    // Goal: the caller's own flags are kept, and the marker names the fingerprint in 16 hex
    // digits.
    #[test]
    fn rustflags_keep_what_the_caller_set() {
        assert_eq!(rustflags(None, 0xAB), "--cfg nami_lints_00000000000000ab");
        assert_eq!(rustflags(Some("  ".to_owned()), 1), "--cfg nami_lints_0000000000000001");
        assert_eq!(
            rustflags(Some("-Dwarnings ".to_owned()), u64::MAX),
            "-Dwarnings --cfg nami_lints_ffffffffffffffff"
        );
    }
}
