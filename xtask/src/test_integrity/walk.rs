//! The files that `test-integrity` reads, found by a walk of its own (ADR-20261202-1021, point 6).
//!
//! The walk lists every file below the root, in any directory, `docs` and `tests/target`
//! included, except under the four [`EXCLUDED`] directories, which it anchors at the root as the
//! ratchet's walk does (`xtask/src/ratchet/tree.rs`). Tidy's walk skips every directory named
//! `target` or `docs` at any depth, while Cargo compiles `tests/docs/main.rs`, so this one cannot
//! reuse it. It never follows a symbolic link: it lists each one, at the excluded names too,
//! which it tests for a link before it skips them, so that a link there is reported, not
//! skipped.
//!
//! The walk reads the tree as it is on disk, not git's index: in CI that is the pull request's
//! checkout. A local run in a checkout that holds other checkouts, such as Claude Code's
//! `.claude/worktrees/`, reads those too.

use std::path::Path;
use std::{fs, io};

/// The directories below the root that the walk does not enter: build output, git's own data,
/// and Bazel's convenience links (`--symlink_prefix` in `.bazelrc`; ADR-20261204-1031, which
/// amends ADR-20261202-1021, point 6). They hold no source; a symbolic link at one is listed all
/// the same, and a Cargo path into one is a finding.
pub(crate) const EXCLUDED: [&str; 4] = ["target", "lints/target", ".git", ".bazel"];

/// Upper bound on the directories one walk enters (`TIGER_STYLE.md`, Put a limit on
/// everything).
const DIRECTORIES_MAX: u32 = 100_000;

/// What the walk found below the root, each path relative to it with `/` between components,
/// sorted.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Tree {
    /// Every regular file.
    pub files: Vec<String>,
    /// Every symbolic link, which the walk never follows.
    pub links: Vec<String>,
    /// Every name that is not valid UTF-8, shown lossily: no rule can read such a path.
    pub unreadable_names: Vec<String>,
}

/// Walks the tree at `root`, as the module doc says.
///
/// # Errors
///
/// When a directory cannot be read, or the walk enters [`DIRECTORIES_MAX`] or more directories:
/// the root and those below it, except the [`EXCLUDED`] ones, what lies under them, and links.
pub(crate) fn walk(root: &Path) -> io::Result<Tree> {
    assert!(root.is_dir(), "the walk starts at a directory: {}", root.display());
    let mut tree = Tree::default();
    let mut pending: Vec<String> = vec![String::new()];
    for _ in 0..DIRECTORIES_MAX {
        let Some(directory) = pending.pop() else {
            tree.files.sort();
            tree.links.sort();
            tree.unreadable_names.sort();
            assert!(tree.files.iter().all(|file| !file.is_empty()), "every file has a name");
            return Ok(tree);
        };
        let mut entries = fs::read_dir(root.join(&directory))?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name();
            let Some(text) = name.to_str() else {
                tree.unreadable_names.push(joined(&directory, &name.to_string_lossy()));
                continue;
            };
            let key = joined(&directory, text);
            let kind = entry.file_type()?;
            let is_excluded = EXCLUDED.contains(&key.as_str());
            // A special file, such as a FIFO, is listed as a file: when in doubt, it counts.
            match (kind.is_symlink(), is_excluded, kind.is_dir()) {
                (true, _, _) => tree.links.push(key),
                (false, true, _) => {}
                (false, false, true) => pending.push(key),
                (false, false, false) => tree.files.push(key),
            }
        }
    }
    Err(io::Error::other(format!(
        "the walk enters {DIRECTORIES_MAX} or more directories, the root included and the \
         excluded ones and links left out"
    )))
}

/// The path of `name` in `directory`, both relative to the root, with `/` between them.
fn joined(directory: &str, name: &str) -> String {
    assert!(!name.is_empty(), "a directory entry has a name");
    if directory.is_empty() { name.to_owned() } else { format!("{directory}/{name}") }
}

/// The last component of `path`.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// True for a Rust source file, which the check reads as tokens.
pub(crate) fn is_rust(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|extension| extension == "rs")
}

/// True for a Cargo manifest, `Cargo.toml` in any directory.
pub(crate) fn is_manifest(path: &str) -> bool {
    file_name(path) == "Cargo.toml"
}

/// True for a Cargo file the check reads: a manifest, or a `.cargo/config.toml` or legacy
/// `.cargo/config` in any directory.
pub(crate) fn is_cargo_file(path: &str) -> bool {
    let mut components = path.rsplit('/');
    let name = components.next().unwrap_or(path);
    let is_config =
        components.next() == Some(".cargo") && ["config", "config.toml"].contains(&name);
    is_manifest(path) || is_config
}

/// True for a file below a directory named `tests`, at any depth: removing one needs the label.
pub(crate) fn is_under_tests(path: &str) -> bool {
    let mut directories = path.split('/').rev().skip(1);
    directories.any(|directory| directory == "tests")
}

/// The path that `relative`, a path written in the file at `from`, names, both relative to the
/// root: `None` if it is absolute or leaves the root. `..` and `.` are resolved by their text,
/// as Cargo resolves a manifest's paths.
pub(crate) fn resolved(from: &str, relative: &str) -> Option<String> {
    if relative.starts_with('/') || relative.starts_with('\\') || relative.contains(':') {
        return None;
    }
    let mut components: Vec<&str> = from.split('/').collect();
    let _: Option<&str> = components.pop();
    for part in relative.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                let _: &str = components.pop()?;
            }
            name => components.push(name),
        }
    }
    let path = components.join("/");
    assert!(!path.starts_with('/'), "a resolved path stays relative");
    Some(path)
}

/// True if `path`, relative to the root, is one of the [`EXCLUDED`] directories or lies below
/// one.
pub(crate) fn is_excluded(path: &str) -> bool {
    EXCLUDED.iter().any(|excluded| {
        path == *excluded || path.strip_prefix(excluded).is_some_and(|rest| rest.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::{is_cargo_file, is_excluded, is_under_tests, resolved, walk};
    use crate::tidy::scratch::Scratch;

    // Goal: the walk lists the files below the root in every directory but the four excluded
    // ones at the root, `docs` and a nested `target` included, and lists every symbolic link,
    // also one at an excluded name, without following it.
    #[test]
    fn walk_lists_files_and_links() {
        let scratch = Scratch::new("test-integrity-walk");
        for file in ["a.rs", "docs/b.rs", "x/target/c.rs", "target/d.rs", "lints/target/e.rs"] {
            scratch.write(file, "");
        }
        scratch.write(".git/HEAD", "");
        scratch.write(".bazel/f.rs", "");
        symlink("/elsewhere", scratch.root().join(".bazel/bin")).expect("a link can be made");
        symlink("a.rs", scratch.root().join("link")).expect("a link can be made");
        symlink("x", scratch.root().join("lints/target2")).expect("a link can be made");
        let tree = walk(scratch.root()).expect("the scratch tree is readable");
        assert_eq!(tree.files, ["a.rs", "docs/b.rs", "x/target/c.rs"]);
        assert_eq!(tree.links, ["link", "lints/target2"]);
        let rooted = Scratch::new("test-integrity-walk-root-link");
        rooted.write("x/a.rs", "");
        symlink("x", rooted.root().join("target")).expect("a link can be made");
        let linked = walk(rooted.root()).expect("the scratch tree is readable");
        assert_eq!(linked.links, ["target"], "a link at an excluded name is listed");
    }

    // Goal: the path helpers name Cargo's files, the files under `tests/`, the excluded
    // directories, and resolve a manifest's paths by their text.
    #[test]
    fn path_helpers_hold() {
        assert!(is_cargo_file("Cargo.toml"), "a manifest");
        assert!(is_cargo_file("a/.cargo/config"), "a legacy Cargo config");
        assert!(!is_cargo_file("a/config.toml"), "a config outside `.cargo/` is not one");
        assert!(is_under_tests("crates/a/tests/x.rs"), "under tests");
        assert!(!is_under_tests("crates/a/src/tests.rs"), "a file named tests is not");
        assert!(is_excluded("target/x"), "below an excluded directory");
        assert!(is_excluded(".git"), "an excluded directory itself");
        assert!(!is_excluded("targets/x"), "only the excluded name");
        assert!(!is_excluded("x/target"), "only at the root");
        assert_eq!(resolved("apps/a/Cargo.toml", "../../xtask").as_deref(), Some("xtask"));
        assert_eq!(resolved("Cargo.toml", "lints").as_deref(), Some("lints"));
        assert_eq!(resolved("a/Cargo.toml", "../../x"), None, "leaves the root");
        assert_eq!(resolved("Cargo.toml", "/x"), None, "absolute");
    }
}
