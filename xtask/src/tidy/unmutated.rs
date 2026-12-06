//! Test support: the tree that the tests over the whole workspace read, tidy's and the crate
//! graph's (`xtask/tests/crate_graph.rs`, through [`crate::unmutated_root`]).
//!
//! cargo-gamma (0.8.0) tests mutants in one copy of the checkout, its scratch workspace at
//! `<cache>/cargo-gamma/<16 hex digits>/workspace`, where every file with mutants is rewritten
//! into a schema that holds all of them behind a runtime switch. A test that runs tidy over the
//! copy reads that instrumented text, which tidy refuses, so the test fails before any mutant
//! runs: gamma's baseline fails. So, in such a copy, those tests read the checkout that gamma
//! copied, which [`UNMUTATED_ROOT`] names: the mutant is still in the tidy code that the test
//! runs, and only the tree it reads is the unmutated one (ADR-20261204-1926, point 9). So a
//! mutant counts as caught only when a test notices its behaviour, never because of the text a
//! tool wrote into the tree. The same holds for the copy's crate graph: gamma makes every package
//! that it mutates depend on its runtime crate, `cargo-gamma-rt`, which the crate graph's test
//! refuses in `kernels` and `reference`.
//!
//! The switch holds only in a gamma copy. Anywhere else the tests read the workspace on disk,
//! and a set [`UNMUTATED_ROOT`] fails them, so that the variable can never point a normal test
//! run at another, clean tree. A gamma copy without the variable fails them too: gamma sets no
//! variable in the tests' environment that names the checkout.
//!
//! Known limits, none of them reachable from CI, where the variable is always the root of the
//! checkout that the nightly run copies from (all of it, or only `lints/` in the shards of the
//! lint library, whose tests do not read the variable) and no run passes `--cache-dir`:
//! - a copy is told by its path only, so a checkout at `.../cargo-gamma/<hex>/workspace` with the
//!   variable set reads the tree it names;
//! - any checkout's root is accepted, so a local run that names another worktree, or a symlink to
//!   the copy, reads that tree;
//! - `--cache-dir` moves the copy elsewhere, where it is no copy by its path: with the variable set
//!   the tests fail, and without it they read the instrumented tree and fail.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::UNMUTATED_ROOT;

/// The name of gamma's scratch workspace, the copy of the checkout.
const COPY_NAME: &str = "workspace";

/// The name of gamma's cache directory, two levels above the copy.
const CACHE_NAME: &str = "cargo-gamma";

/// The number of lowercase hexadecimal digits that name the campaign between them.
const CAMPAIGN_DIGITS: usize = 16;

/// The tree that the tests over the workspace read, tidy's and the crate graph's: the workspace on
/// disk, or, in a cargo-gamma copy, the checkout that [`UNMUTATED_ROOT`] names.
///
/// # Panics
///
/// If [`tree_to_read`] refuses the combination of the workspace and the variable.
pub(crate) fn tidied_root() -> PathBuf {
    let workspace = crate::workspace_root();
    let unmutated = env::var_os(UNMUTATED_ROOT);
    let root = tree_to_read(&workspace, unmutated.as_deref()).unwrap_or_else(|error| {
        panic!("the tests over the workspace cannot choose the tree to read: {error}");
    });
    assert!(root.is_absolute(), "the tree to read is an absolute path: {}", root.display());
    root
}

/// Whether `workspace` is the copy that cargo-gamma made to test mutants in:
/// `.../cargo-gamma/<16 lowercase hex digits>/workspace`.
fn is_mutants_copy(workspace: &Path) -> bool {
    assert!(workspace.is_absolute(), "the workspace is an absolute path");
    let campaign = workspace.parent();
    let cache = campaign.and_then(Path::parent);
    let hex = |text: &str| {
        text.len() == CAMPAIGN_DIGITS
            && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    name(Some(workspace)) == Some(COPY_NAME)
        && name(campaign).is_some_and(hex)
        && name(cache) == Some(CACHE_NAME)
}

/// The last component of `path` as text, if there is a path and its last component is UTF-8.
fn name(path: Option<&Path>) -> Option<&str> {
    path.and_then(Path::file_name).and_then(OsStr::to_str)
}

/// The tree to read, given the workspace that the tests run in and the value of
/// [`UNMUTATED_ROOT`]: the workspace itself outside a cargo-gamma copy, and the named checkout
/// inside one. Refused: the variable set outside a copy, a copy without it, and a value that is
/// relative, the copy itself, or not the root of a checkout.
pub(crate) fn tree_to_read(workspace: &Path, unmutated: Option<&OsStr>) -> Result<PathBuf, String> {
    assert!(workspace.is_absolute(), "the workspace is an absolute path: {}", workspace.display());
    let copy = is_mutants_copy(workspace);
    let shown = workspace.display();
    let Some(value) = unmutated else {
        return if copy {
            Err(format!(
                "{shown} is a cargo-gamma copy, and {UNMUTATED_ROOT} is not set; set it to the \
                 absolute path of the checkout that cargo-gamma copies, as in \
                 `{UNMUTATED_ROOT}=\"$PWD\" cargo gamma run ...` run at its root"
            ))
        } else {
            Ok(workspace.to_path_buf())
        };
    };
    let root = Path::new(value);
    if !copy {
        return Err(format!(
            "{UNMUTATED_ROOT} is set to {}, but {shown} is not a cargo-gamma copy; the \
             variable is only for mutation runs, so unset it",
            root.display()
        ));
    }
    if !root.is_absolute() || root == workspace {
        return Err(format!(
            "{UNMUTATED_ROOT} is {}, which is not an absolute path other than the copy {shown}",
            root.display()
        ));
    }
    if crate::workspace_root_of(root).as_deref() != Some(root) {
        return Err(format!(
            "{UNMUTATED_ROOT} is {}, which is not a checkout's root",
            root.display()
        ));
    }
    Ok(root.to_path_buf())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::Path;

    use super::tree_to_read;
    use crate::UNMUTATED_ROOT;
    use crate::tidy::scratch::Scratch;

    // Goal: the switch holds only in a cargo-gamma copy that names the unmutated checkout.
    // Outside a copy the tests read the workspace as it is, and the variable cannot change
    // that; inside one they read the named checkout, and nothing else is accepted.
    #[test]
    fn only_a_mutants_copy_reads_the_unmutated_checkout() {
        let scratch = Scratch::new("unmutated");
        let checkout = scratch.root().join("checkout");
        let copy_name = "cargo-gamma/16e2e14ea32533a6/workspace";
        let copy = scratch.root().join(copy_name);
        for root in ["checkout", copy_name] {
            scratch.write(&format!("{root}/Cargo.toml"), "[workspace]\n");
            scratch.write(&format!("{root}/xtask/Cargo.toml"), "[package]\n");
        }
        let unmutated = Some(checkout.as_os_str());
        assert_eq!(tree_to_read(&checkout, None), Ok(checkout.clone()), "a normal test run");
        assert_eq!(tree_to_read(&copy, unmutated), Ok(checkout.clone()), "a mutation run");
        let refused = |workspace: &Path, value: Option<&OsStr>, expected: &str| {
            let error = tree_to_read(workspace, value).expect_err(expected);
            assert!(error.contains(UNMUTATED_ROOT), "the error names the variable: {error}");
        };
        refused(&checkout, unmutated, "the variable outside a copy");
        refused(&checkout, Some(copy.as_os_str()), "the variable outside a copy, named the copy");
        refused(&copy, None, "a copy without the variable");
        refused(&copy, Some(OsStr::new("checkout")), "a relative path");
        refused(&copy, Some(copy.as_os_str()), "the copy itself");
        refused(&copy, Some(scratch.root().as_os_str()), "a directory that is not a checkout");
        let nested = checkout.join("xtask");
        refused(&copy, Some(nested.as_os_str()), "a directory inside the checkout");
        // Only the path that gamma gives its copy counts, with all three of its names.
        for path in [
            "cargo-gamma/16e2e14ea32533a6/copy",
            "cargo-gamma/16e2e14ea32533a/workspace",
            "cargo-gamma/16E2E14EA32533A6/workspace",
            "cargo-gamma/16e2e14ea32533g6/workspace",
            "cache/16e2e14ea32533a6/workspace",
            "cargo-mutants-checkout-Ab12Cd.tmp",
        ] {
            let other = scratch.root().join(path);
            assert_eq!(tree_to_read(&other, None), Ok(other.clone()), "{path} is no copy");
        }
    }
}
