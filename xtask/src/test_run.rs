//! `cargo xtask test`: the workspace's tests with nextest, then its doctests, which nextest
//! skips, with `TMPDIR` a symbolic link to a fresh directory ([`Scratch`]).
//!
//! On macOS, `TMPDIR` lies below `/var`, a link to `/private/var`, so a test that compares a path
//! below `TMPDIR` with the same path resolved, such as a shell's `$PWD`, fails there only. With
//! the link it fails on every platform. `just test` runs this, and its recipe prints the way-out
//! sentence when it fails (ADR-0033, point 8). It is a subcommand, not a shell recipe, because
//! project scripts are Rust (`TIGER_STYLE.md`, Tooling): the directory's cleanup is a `Drop`.

use std::ffi::OsStr;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, io, process};

use crate::deny::cargo_program;

/// How many names [`Scratch::new`] tries below its parent before it gives up.
const NAME_ATTEMPTS_MAX: u32 = 1_000;

/// Upper bound on the directories [`make_writable`] visits, so its walk is bounded.
const DIRECTORIES_MAX: u32 = 1_000_000;

/// A fresh directory that holds `real/` and the symbolic link `tmp` to it, removed when the
/// value is dropped, read-only directories in it included.
#[derive(Debug)]
pub struct Scratch {
    /// The fresh directory.
    root: PathBuf,
}

impl Scratch {
    /// Makes the fresh directory below `parent`, with `real/` and the link `tmp` to it.
    ///
    /// # Errors
    ///
    /// A `parent` that is not absolute, any error of making the directory, `real/` or the link,
    /// or every name being taken.
    pub fn new(parent: &Path) -> io::Result<Self> {
        if !parent.is_absolute() {
            let message = format!("{} is not an absolute path", parent.display());
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        }
        let process = process::id();
        for attempt in 0..NAME_ATTEMPTS_MAX {
            let root = parent.join(format!("nami-test-{process}-{attempt}"));
            match fs::create_dir(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
            // From here the guard removes the directory, also when the rest fails.
            let scratch = Self { root };
            fs::create_dir(scratch.root.join("real"))?;
            symlink(scratch.root.join("real"), scratch.link())?;
            assert!(scratch.link().is_dir(), "the link leads to a directory");
            return Ok(scratch);
        }
        let message = format!("{NAME_ATTEMPTS_MAX} names below {} are taken", parent.display());
        Err(io::Error::new(io::ErrorKind::AlreadyExists, message))
    }

    /// The fresh directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The symbolic link to `real/`, which [`run`] sets as `TMPDIR`.
    #[must_use]
    pub fn link(&self) -> PathBuf {
        self.root.join("tmp")
    }
}

impl Drop for Scratch {
    /// Gives the owner every permission on each directory in the scratch directory, so that a
    /// test's read-only or unreadable directory cannot stop the removal, then removes it, also
    /// when that walk failed. Each failure is reported, not raised: a directory left below the
    /// platform's temporary directory harms no result.
    fn drop(&mut self) {
        let writable = make_writable(&self.root);
        let removed = fs::remove_dir_all(&self.root);
        for error in [writable.err(), removed.err()].into_iter().flatten() {
            eprintln!("warning: cannot remove {}: {error}", self.root.display());
        }
    }
}

/// Gives the owner read, write and search permission on `root` and every directory below it,
/// through a work list (no recursion, ADR-0006). Links are not followed.
fn make_writable(root: &Path) -> io::Result<()> {
    assert!(fs::symlink_metadata(root)?.is_dir(), "{} is a directory", root.display());
    let mut pending = vec![root.to_path_buf()];
    for _ in 0..DIRECTORIES_MAX {
        let Some(directory) = pending.pop() else {
            return Ok(());
        };
        let mut permissions = fs::symlink_metadata(&directory)?.permissions();
        permissions.set_mode(permissions.mode() | 0o700);
        fs::set_permissions(&directory, permissions)?;
        for listed in fs::read_dir(&directory)? {
            let entry = listed?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    assert!(pending.is_empty(), "more than {DIRECTORIES_MAX} directories below the scratch");
    Ok(())
}

/// Runs `cargo xtask test`: nextest, then the doctests, in the workspace, with `TMPDIR` the link
/// of a fresh [`Scratch`] below the platform's temporary directory. The doctests' output shows
/// only when they fail.
pub fn run(arguments: &[&str]) -> ExitCode {
    if !arguments.is_empty() {
        eprintln!("usage: cargo xtask test");
        return ExitCode::FAILURE;
    }
    let root = crate::workspace_root();
    let scratch = match Scratch::new(&env::temp_dir()) {
        Ok(scratch) => scratch,
        Err(error) => {
            eprintln!("error[test]: cannot make the scratch directory for TMPDIR: {error}");
            return ExitCode::FAILURE;
        }
    };
    let cargo = cargo_program();
    let [mut nextest, mut doctests] = test_commands(&cargo, &root, &scratch);
    match nextest.status() {
        Ok(status) if status.success() => {}
        Ok(_) => return ExitCode::FAILURE,
        Err(error) => return cannot_run(&cargo, &error),
    }
    match doctests.output() {
        Ok(output) if output.status.success() => ExitCode::SUCCESS,
        Ok(output) => {
            eprint!("{}", String::from_utf8_lossy(&output.stdout));
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            ExitCode::FAILURE
        }
        Err(error) => cannot_run(&cargo, &error),
    }
}

/// The two commands that [`run`] runs, in order: nextest, then the doctests, each with `cargo`,
/// in the workspace `root`, with `TMPDIR` set to the link of `scratch`.
#[must_use]
pub fn test_commands(cargo: &OsStr, root: &Path, scratch: &Scratch) -> [Command; 2] {
    let link = scratch.link();
    assert!(root.is_absolute(), "{} is absolute", root.display());
    assert!(link.is_absolute(), "{} is absolute", link.display());
    let nextest = ["nextest", "run", "--workspace", "--locked", "--no-tests=pass"];
    let doctests = ["test", "--workspace", "--doc", "--locked", "--quiet"];
    [&nextest[..], &doctests[..]].map(|words| {
        let mut command = Command::new(cargo);
        let _: &mut Command = command.args(words).current_dir(root).env("TMPDIR", &link);
        command
    })
}

/// Reports that `cargo` could not start, and fails.
fn cannot_run(cargo: &OsStr, error: &io::Error) -> ExitCode {
    eprintln!("error[test]: cannot run {}: {error}", cargo.display());
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::{env, fs, io, process};

    use super::{Scratch, test_commands};

    /// A parent directory of the test's own, below the platform's temporary directory, so that
    /// tests in parallel never share one.
    fn parent(name: &str) -> PathBuf {
        let parent = env::temp_dir().join(format!("{name}-{}", process::id()));
        fs::create_dir_all(&parent).expect("the temporary directory is writable");
        parent
    }

    // Goal: the scratch directory holds `real/` and the link `tmp` to it, which resolves to
    // another path; dropping it removes it, a file in a directory of mode 000 included.
    #[test]
    fn scratch_links_to_real_and_goes_when_dropped() {
        let parent = parent("scratch-links");
        let scratch = Scratch::new(&parent).expect("the scratch directory is made");
        let root = scratch.root().to_path_buf();
        let link = scratch.link();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink(), "TMPDIR is a symbolic link");
        let resolved = fs::canonicalize(&link).unwrap();
        assert_eq!(resolved, fs::canonicalize(root.join("real")).unwrap(), "it leads to real/");
        assert_eq!(fs::read_link(&link).unwrap(), root.join("real"), "the link's own target");
        let kept = link.join("kept");
        fs::create_dir(&kept).unwrap();
        fs::write(kept.join("file"), "x").unwrap();
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o000)).unwrap();
        drop(scratch);
        assert!(!root.exists(), "{} is gone once dropped", root.display());
        fs::remove_dir(&parent).expect("and nothing else is left in the parent");
    }

    // Goal: each scratch directory is fresh: a second one below the same parent takes another
    // name, a parent that does not exist is an error, not a panic, and so is a relative
    // parent, an `InvalidInput` error.
    #[test]
    fn scratch_directories_are_fresh() {
        let parent = parent("scratch-fresh");
        let first = Scratch::new(&parent).expect("the first is made");
        let second = Scratch::new(&parent).expect("the second is made");
        assert_ne!(first.root(), second.root(), "each takes its own name");
        drop((first, second));
        fs::remove_dir(&parent).expect("both are gone");
        let missing = Scratch::new(Path::new("/nonexistent-nami-parent"));
        assert!(missing.is_err(), "a missing parent is an error");
        let relative = Scratch::new(Path::new("relative")).map(|scratch| scratch.root().to_owned());
        let kind = relative.map_err(|error| error.kind());
        assert_eq!(kind, Err(io::ErrorKind::InvalidInput), "a relative parent is an error");
    }

    // Goal: the commands that `run` runs are nextest, then the doctests, with cargo, in the
    // workspace, and with TMPDIR set to the link of the scratch directory they are given, not its
    // root. `run` gives them its scratch directory, so it cannot pass another path.
    #[test]
    fn the_tests_run_with_tmpdir_set_to_the_link() {
        let parent = parent("scratch-commands");
        let scratch = Scratch::new(&parent).expect("the scratch directory is made");
        let (root, link) = (Path::new("/the/workspace"), scratch.link());
        let commands = test_commands(OsStr::new("the-cargo"), root, &scratch);
        let words = |command: &Command| -> Vec<String> {
            command.get_args().map(|word| word.to_string_lossy().into_owned()).collect()
        };
        let [nextest, doctests] = &commands;
        assert_eq!(
            words(nextest),
            ["nextest", "run", "--workspace", "--locked", "--no-tests=pass"]
        );
        assert_eq!(words(doctests), ["test", "--workspace", "--doc", "--locked", "--quiet"]);
        for command in &commands {
            assert_eq!(command.get_program(), "the-cargo", "cargo runs it");
            assert_eq!(command.get_current_dir(), Some(root), "in the workspace");
            let tmpdir = command.get_envs().find(|&(name, _)| name == "TMPDIR");
            assert_eq!(tmpdir, Some((OsStr::new("TMPDIR"), Some(link.as_os_str()))), "the link");
        }
        drop(scratch);
        fs::remove_dir(&parent).expect("the scratch directory is gone");
    }
}
