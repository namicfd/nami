//! Library half of `cargo xtask`, so that checks also run as ordinary tests (ADR-0006).

use std::path::{Path, PathBuf};
use std::{env, fs};

pub mod adr;
pub mod deny;
pub mod determinism;
pub mod doctor;
pub mod dylint;
pub mod fmt;
pub mod hook;
pub mod issue;
pub mod pull_request;
pub mod queue;
pub mod ratchet;
pub mod review;
pub mod runs;
pub mod task;
pub mod test_integrity;
pub mod test_run;
pub mod tidy;
pub mod ui_clippy;

/// The JSON parser, which `task_model` holds so that taskui shares it without linking xtask.
pub use task_model::json;

/// The sentence that ends every gate failure (ADR-0033, point 8).
///
/// The stop hook, tidy's summary, `just check` and `cargo xtask test-integrity` end with it. It
/// is defined here once, and `cargo xtask way-out` prints it for the recipes whose failing
/// command does not print it itself. AGENTS.md, When a check fails, states it too.
pub const WAY_OUT: &str = "If the check, the test or the reference is wrong, do not work around \
                           it: stop, and file it with `cargo xtask issue file --kind bug`.";

/// The variable that names the checkout a cargo-gamma run copies from, as an absolute path.
///
/// A local cargo-gamma run that tests mutants of `xtask` sets it to the checkout's root. The
/// nightly's shards do not: they mutate only `crates/` and `apps/` (ADR-20261222-1311), whose
/// tests do not read it. A listing (`cargo gamma list`) runs no tests and does not need it. In
/// gamma's copy of the checkout, the tests over the workspace, tidy's and the crate graph's,
/// read that checkout, which holds no mutant ([`unmutated_root`]).
pub const UNMUTATED_ROOT: &str = "NAMI_UNMUTATED_ROOT";

/// Returns the workspace root: the nami checkout around the current directory.
///
/// The root is found at run time, never compiled in. A compile-time path such as
/// `env!("CARGO_MANIFEST_DIR")` names the tree the binary was first built in, and a caching
/// `rustc-wrapper` (sccache) hands that binary to every other worktree, which then checks the
/// wrong tree. `cargo xtask`, `cargo test` and nextest all run inside the checkout.
///
/// # Panics
///
/// Panics if the current directory is not inside a nami checkout.
#[must_use]
pub fn workspace_root() -> PathBuf {
    let current = env::current_dir().expect("the current directory is readable");
    let root = workspace_root_of(&current).unwrap_or_else(|| {
        panic!(
            "{} is not inside a nami checkout (none of its {ANCESTORS_MAX} nearest ancestors \
             holds Cargo.toml and xtask/Cargo.toml); run `cargo xtask` from within the checkout",
            current.display()
        )
    });
    let manifest_file = root.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_file).unwrap_or_else(|error| {
        panic!("cannot read the workspace manifest {}: {error}", manifest_file.display())
    });
    assert!(
        declares_workspace(&manifest),
        "{} must declare [workspace]: the root is the workspace, not a member crate",
        root.display()
    );
    root
}

/// Returns the checkout that the tests over the whole workspace read: the workspace root, or, in
/// cargo-gamma's copy of the checkout, the checkout that [`UNMUTATED_ROOT`] names
/// (`tidy::unmutated`).
///
/// gamma's copy does not show the workspace as it is. Every file with mutants holds all of them
/// behind a runtime switch, and the manifest of every package that it mutates depends on gamma's
/// runtime crate, `cargo-gamma-rt`. So a test that reads the workspace's text or its crate graph
/// reads the checkout instead, and only a mutant of the code that the test runs can fail it.
///
/// # Panics
///
/// As [`workspace_root`], and if the copy and the variable do not fit together.
#[must_use]
pub fn unmutated_root() -> PathBuf {
    let root = tidy::unmutated::tidied_root();
    assert_eq!(
        workspace_root_of(&root).as_deref(),
        Some(root.as_path()),
        "the tree that the tests read is a checkout's root"
    );
    root
}

/// True if the manifest text `manifest` has a line that is `[workspace]`. One leading byte order
/// mark is skipped, as cargo skips it, so that it does not hide a first line `[workspace]`.
fn declares_workspace(manifest: &str) -> bool {
    let text = manifest.strip_prefix('\u{feff}').unwrap_or(manifest);
    text.lines().any(|line| line.trim() == "[workspace]")
}

/// Upper bound on the directories climbed while looking for the workspace root.
const ANCESTORS_MAX: u32 = 64;

/// The nearest ancestor of `path`, itself included, that is a workspace root: it holds
/// `Cargo.toml` and `xtask/Cargo.toml`. A member crate's `Cargo.toml` alone does not count.
///
/// `None` if none of its `ANCESTORS_MAX` nearest ancestors is one. This is the one definition
/// of a nami checkout, for `cargo xtask` and for the hooks alike.
///
/// # Panics
///
/// Panics if `path` is relative.
#[must_use]
pub fn workspace_root_of(path: &Path) -> Option<PathBuf> {
    assert!(path.is_absolute(), "the search for the workspace root starts at an absolute path");
    let mut candidate = Some(path);
    for _ in 0..ANCESTORS_MAX {
        let directory = candidate?;
        if directory.join("Cargo.toml").is_file() && directory.join("xtask/Cargo.toml").is_file() {
            return Some(directory.to_path_buf());
        }
        candidate = directory.parent();
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use crate::tidy::scratch::Scratch;

    // Goal: AGENTS.md states the way-out sentence word for word, so that the agents read the
    // sentence that every gate failure ends with (ADR-0033, point 8).
    #[test]
    fn agents_md_states_the_way_out() {
        let text = fs::read_to_string(super::workspace_root().join("AGENTS.md"))
            .expect("AGENTS.md is readable");
        let words: Vec<&str> = text.split_whitespace().collect();
        let joined = words.join(" ");
        assert!(joined.contains(super::WAY_OUT), "AGENTS.md states: {}", super::WAY_OUT);
        assert!(super::WAY_OUT.ends_with('.'), "the way out is one sentence");
    }

    // Goal: the root search climbs from a member crate to the directory that holds both the
    // workspace manifest and xtask/, and finds nothing outside a checkout. The search looks at
    // the start and its ANCESTORS_MAX - 1 nearest ancestors: a root ANCESTORS_MAX - 1 levels up
    // is found, and one ANCESTORS_MAX levels up is not.
    #[test]
    fn workspace_root_is_found_from_any_directory_inside_it() {
        let scratch = Scratch::new("workspace-root-of");
        scratch.write("Cargo.toml", "[workspace]\n");
        scratch.write("xtask/Cargo.toml", "[package]\n");
        scratch.write("crates/solver/Cargo.toml", "[package]\n");
        scratch.write("crates/solver/src/lib.rs", "");
        let root = scratch.root().to_path_buf();
        let nested = root.join("crates/solver/src");
        assert_eq!(super::workspace_root_of(&nested), Some(root.clone()), "from a member");
        assert_eq!(super::workspace_root_of(&root), Some(root.clone()), "from the root");
        assert_eq!(super::workspace_root_of(Path::new("/")), None, "outside");
        assert_eq!(super::ANCESTORS_MAX, 64, "the search looks at most 64 directories up");
        let bound = usize::try_from(super::ANCESTORS_MAX).expect("the bound fits in usize");
        let levels = |count: usize| root.join(vec!["d"; count].join("/"));
        assert_eq!(super::workspace_root_of(&levels(bound)), None, "past the bound");
        let within = levels(bound - 1);
        assert_eq!(super::workspace_root_of(&within), Some(root.clone()), "at the bound");
    }

    // Goal: a root manifest whose first line is `[workspace]` after a byte order mark declares
    // the workspace, as cargo reads it. A mark anywhere else, or a second one, is not skipped,
    // so `[workspace]` right after it does not count, as cargo rejects such a manifest.
    #[test]
    fn workspace_is_declared_after_a_byte_order_mark() {
        use super::declares_workspace;
        assert!(declares_workspace("[workspace]\nmembers = []\n"), "without a mark");
        assert!(declares_workspace("\u{feff}[workspace]\nmembers = []\n"), "after one mark");
        assert!(declares_workspace("# root\n[workspace]\n"), "on a later line");
        assert!(!declares_workspace("\u{feff}\u{feff}[workspace]\n"), "after two marks");
        assert!(!declares_workspace("[package]\n\u{feff}[workspace]\n"), "a mark inside");
        assert!(!declares_workspace("\u{feff}[package]\nname = \"a\"\n"), "a member crate");
    }
}
