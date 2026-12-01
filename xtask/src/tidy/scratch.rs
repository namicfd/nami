//! Test support: a scratch tree on disk that is removed when the test ends.

use std::path::{Path, PathBuf};
use std::{env, fs, process};

/// A directory under the system's temporary directory, deleted on drop.
pub(crate) struct Scratch {
    root: PathBuf,
}

impl Scratch {
    /// Creates an empty scratch tree. `name` must be unique among the tests of this crate,
    /// because tests may run as threads of one process.
    pub(crate) fn new(name: &str) -> Self {
        let root = env::temp_dir().join(format!("nami-tidy-{name}-{}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("a stale scratch tree can be removed");
        }
        fs::create_dir_all(&root).expect("the temporary directory is writable");
        Self { root }
    }

    /// The scratch tree's directory, `nami-tidy-<name>-<pid>` in the temporary directory, which
    /// a test passes where the code expects a checkout's root.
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
