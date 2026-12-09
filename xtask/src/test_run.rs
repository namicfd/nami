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
    /// Any error of making the directory, `real/` or the link, or every name being taken.
    pub fn new(parent: &Path) -> io::Result<Self> {
        assert!(parent.is_absolute(), "{} is absolute", parent.display());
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
    /// Makes every directory in the scratch directory writable, so that a test's read-only
    /// directory cannot stop the removal, then removes it. A failure is reported, not raised:
    /// a directory left below the platform's temporary directory harms no result.
    fn drop(&mut self) {
        let removed = make_writable(&self.root).and_then(|()| fs::remove_dir_all(&self.root));
        if let Err(error) = removed {
            eprintln!("warning: cannot remove {}: {error}", self.root.display());
        }
    }
}

/// Gives the owner write permission on `root` and every directory below it, through a work
/// list (no recursion, ADR-0006). Links are not followed.
fn make_writable(root: &Path) -> io::Result<()> {
    assert!(fs::symlink_metadata(root)?.is_dir(), "{} is a directory", root.display());
    let mut pending = vec![root.to_path_buf()];
    for _ in 0..DIRECTORIES_MAX {
        let Some(directory) = pending.pop() else {
            return Ok(());
        };
        let mut permissions = fs::symlink_metadata(&directory)?.permissions();
        permissions.set_mode(permissions.mode() | 0o200);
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
    let nextest = ["nextest", "run", "--workspace", "--locked", "--no-tests=pass"];
    let doctests = ["test", "--workspace", "--doc", "--locked", "--quiet"];
    let command = |words: &[&str]| {
        let mut command = Command::new(&cargo);
        let _: &mut Command = command.args(words).current_dir(&root).env("TMPDIR", scratch.link());
        command
    };
    match command(&nextest).status() {
        Ok(status) if status.success() => {}
        Ok(_) => return ExitCode::FAILURE,
        Err(error) => return cannot_run(&cargo, &error),
    }
    match command(&doctests).output() {
        Ok(output) if output.status.success() => ExitCode::SUCCESS,
        Ok(output) => {
            eprint!("{}", String::from_utf8_lossy(&output.stdout));
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            ExitCode::FAILURE
        }
        Err(error) => cannot_run(&cargo, &error),
    }
}

/// Reports that `cargo` could not start, and fails.
fn cannot_run(cargo: &OsStr, error: &io::Error) -> ExitCode {
    eprintln!("error[test]: cannot run {}: {error}", cargo.display());
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use super::Scratch;

    /// A parent directory of the test's own, below the platform's temporary directory, so that
    /// tests in parallel never share one.
    fn parent(name: &str) -> PathBuf {
        let parent = env::temp_dir().join(format!("{name}-{}", process::id()));
        fs::create_dir_all(&parent).expect("the temporary directory is writable");
        parent
    }

    // Goal: the scratch directory holds `real/` and the link `tmp` to it, which resolves to
    // another path; dropping it removes it, a file in a read-only directory included.
    #[test]
    fn scratch_links_to_real_and_goes_when_dropped() {
        let parent = parent("scratch-links");
        let scratch = Scratch::new(&parent).expect("the scratch directory is made");
        let root = scratch.root().to_path_buf();
        let link = scratch.link();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink(), "TMPDIR is a symbolic link");
        let resolved = fs::canonicalize(&link).unwrap();
        assert_eq!(resolved, fs::canonicalize(root.join("real")).unwrap(), "it leads to real/");
        assert_ne!(resolved, link, "it resolves to another path");
        let kept = link.join("kept");
        fs::create_dir(&kept).unwrap();
        fs::write(kept.join("file"), "x").unwrap();
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o555)).unwrap();
        drop(scratch);
        assert!(!root.exists(), "{} is gone once dropped", root.display());
        fs::remove_dir(&parent).expect("and nothing else is left in the parent");
    }

    // Goal: each scratch directory is fresh: a second one below the same parent takes another
    // name, and a parent that does not exist is an error, not a panic.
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
    }
}
