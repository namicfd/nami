//! Test support: the tree that tidy's tests over the whole workspace read.
//!
//! cargo-mutants (27.1.0) tests each mutant in a copy of the checkout, in a temporary directory
//! named `cargo-mutants-<name>-<random>.tmp`, and marks the mutated line with the comment
//! `/* ~ changed by cargo-mutants ~ */`. That comment can push the line past the length limit.
//! A test that runs tidy over the copy then fails although nothing noticed the mutant's
//! behaviour, and the mutant counts as caught. So, in such a copy, those tests read the
//! checkout that cargo-mutants copied, which [`UNMUTATED_ROOT`] names: the mutant is still in
//! the tidy code that the test runs, and only the tree it reads is the unmutated one.
//!
//! The switch holds only in a cargo-mutants copy. Anywhere else the tests read the workspace on
//! disk, and a set [`UNMUTATED_ROOT`] fails them, so that the variable can never point a normal
//! test run at another, clean tree. A cargo-mutants copy without the variable fails them too:
//! cargo-mutants 27.1.0 sets no variable of its own in the tests' environment that would say
//! where the checkout is, and reading the copy would count marker-only catches again.
//!
//! Known limits, none of them reachable from CI, where the variable is always the root of the
//! checkout that the run copies from (all of it, or only `lints/` in the ratchet's run for the
//! lint library, whose tests do not read the variable) and no run uses `--in-place`:
//! - a copy is told by its directory name only, so a checkout named `cargo-mutants-*.tmp` with the
//!   variable set reads the tree it names;
//! - any checkout's root is accepted, so a local run that names another worktree, or a symlink to
//!   the copy, reads that tree;
//! - `cargo mutants --in-place` mutates the checkout itself, which is no copy: with the variable
//!   set the tests fail, and without it they read the marked tree as before.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::UNMUTATED_ROOT;

/// The start of the name of the temporary directory that cargo-mutants copies the tree to
/// (`BuildDir::copy_from` in cargo-mutants 27.1.0).
const COPY_PREFIX: &str = "cargo-mutants-";

/// The end of that name (`copy_tree` in cargo-mutants 27.1.0).
const COPY_SUFFIX: &str = ".tmp";

/// The tree that tidy's tests over the workspace read: the workspace on disk, or, in a
/// cargo-mutants copy, the checkout that [`UNMUTATED_ROOT`] names.
///
/// # Panics
///
/// If [`tree_to_read`] refuses the combination of the workspace and the variable.
pub(crate) fn tidied_root() -> PathBuf {
    let workspace = crate::workspace_root();
    let unmutated = env::var_os(UNMUTATED_ROOT);
    let root = tree_to_read(&workspace, unmutated.as_deref()).unwrap_or_else(|error| {
        panic!("tidy's tests cannot choose the tree to read: {error}");
    });
    assert!(root.is_absolute(), "the tree to read is an absolute path: {}", root.display());
    root
}

/// Whether `workspace` is a copy that cargo-mutants made to test mutants in.
fn is_mutants_copy(workspace: &Path) -> bool {
    assert!(workspace.is_absolute(), "the workspace is an absolute path");
    let name = workspace.file_name().and_then(OsStr::to_str);
    name.is_some_and(|text| text.starts_with(COPY_PREFIX) && text.ends_with(COPY_SUFFIX))
}

/// The tree to read, given the workspace that the tests run in and the value of
/// [`UNMUTATED_ROOT`]: the workspace itself outside a cargo-mutants copy, and the named checkout
/// inside one. Refused: the variable set outside a copy, a copy without it, and a value that is
/// relative, the copy itself, or not the root of a checkout.
pub(crate) fn tree_to_read(workspace: &Path, unmutated: Option<&OsStr>) -> Result<PathBuf, String> {
    assert!(workspace.is_absolute(), "the workspace is an absolute path: {}", workspace.display());
    let copy = is_mutants_copy(workspace);
    let shown = workspace.display();
    let Some(value) = unmutated else {
        return if copy {
            Err(format!(
                "{shown} is a cargo-mutants copy, and {UNMUTATED_ROOT} is not set; set it to the \
                 absolute path of the checkout that cargo-mutants copies, as in \
                 `{UNMUTATED_ROOT}=\"$PWD\" cargo mutants ...` run at its root"
            ))
        } else {
            Ok(workspace.to_path_buf())
        };
    };
    let root = Path::new(value);
    if !copy {
        return Err(format!(
            "{UNMUTATED_ROOT} is set to {}, but {shown} is not a cargo-mutants copy; the \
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

    // Goal: the switch holds only in a cargo-mutants copy that names the unmutated checkout.
    // Outside a copy the tests read the workspace as it is, and the variable cannot change
    // that; inside one they read the named checkout, and nothing else is accepted.
    #[test]
    fn only_a_mutants_copy_reads_the_unmutated_checkout() {
        let scratch = Scratch::new("unmutated");
        let checkout = scratch.root().join("checkout");
        let copy = scratch.root().join("cargo-mutants-checkout-Ab12Cd.tmp");
        for root in [&checkout, &copy] {
            scratch.write(&format!("{}/Cargo.toml", name(root)), "[workspace]\n");
            scratch.write(&format!("{}/xtask/Cargo.toml", name(root)), "[package]\n");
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
        // Only the name that cargo-mutants gives its copies counts, with both of its ends.
        for name in ["cargo-mutants-checkout", "checkout.tmp", "a-cargo-mutants-b.tmp"] {
            let other = scratch.root().join(name);
            assert_eq!(tree_to_read(&other, None), Ok(other.clone()), "{name} is no copy");
        }
    }

    /// The last component of `root`, which the scratch tree writes below.
    fn name(root: &Path) -> &str {
        let name = root.file_name().and_then(OsStr::to_str);
        name.expect("a scratch directory has a UTF-8 name")
    }
}
