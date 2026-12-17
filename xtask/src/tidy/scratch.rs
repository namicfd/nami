//! Test support: a scratch tree on disk that is removed when the test ends.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

/// The scratch trees made so far in this process, which numbers the next one.
static TREES_MADE: AtomicU32 = AtomicU32::new(0);

/// A directory under the system's temporary directory, deleted on drop.
pub(crate) struct Scratch {
    root: PathBuf,
}

impl Scratch {
    /// Creates an empty scratch tree, `name` saying what it is for. Two trees never share a
    /// directory, even with one name: libtest, which cargo-gamma runs the tests under, runs them
    /// as threads of one process, and a helper that several tests call makes the same name in
    /// each of them.
    pub(crate) fn new(name: &str) -> Self {
        assert!(!name.is_empty(), "a scratch tree's name says what it is for");
        let count = TREES_MADE.fetch_add(1, Ordering::Relaxed);
        assert!(count < u32::MAX, "a process makes fewer than 2^32 scratch trees");
        let root = env::temp_dir().join(format!("nami-tidy-{name}-{}-{count}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("a stale scratch tree can be removed");
        }
        fs::create_dir_all(&root).expect("the temporary directory is writable");
        assert!(root.is_dir(), "the scratch tree is made: {}", root.display());
        Self { root }
    }

    /// The scratch tree's directory, `nami-tidy-<name>-<pid>-<count>` in the temporary
    /// directory, which a test passes where the code expects a checkout's root.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Writes `text` to `relative`, creating the directories above it.
    pub(crate) fn write(&self, relative: &str, text: &str) {
        let path = self.root.join(relative);
        let parent = path.parent().expect("a file inside the scratch tree has a parent");
        fs::create_dir_all(parent).expect("the scratch tree is writable");
        fs::write(&path, text).expect("the scratch tree is writable");
    }

    /// Writes the program `text` to `relative`, executable, and returns its path. A child `sh`
    /// writes it, so that this process never holds the file open for writing: under libtest,
    /// which runs the tests as threads of one process, a thread that forks while this process
    /// holds it open hands the descriptor to its child until that child's `exec`, and running
    /// the program meanwhile fails with "Text file busy".
    /// The text goes to `sh` as one argument, which Linux caps at 128 KiB.
    pub(crate) fn write_program(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.root.join(relative);
        let parent = path.parent().expect("a file inside the scratch tree has a parent");
        fs::create_dir_all(parent).expect("the scratch tree is writable");
        let status = process::Command::new("/bin/sh")
            .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh", text])
            .arg(&path)
            .status()
            .expect("sh runs, given a text under 128 KiB, Linux's cap on one argument");
        assert!(status.success(), "sh writes the program {}: {status}", path.display());
        assert!(path.is_file(), "the program is written: {}", path.display());
        // By path: this opens no descriptor.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("it is ours");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Best effort: a leftover directory in the temporary directory is harmless, so a failed
        // removal is reported, not raised.
        if let Err(error) = fs::remove_dir_all(&self.root) {
            eprintln!("tidy: cannot remove the scratch tree {}: {error}", self.root.display());
        }
    }
}
