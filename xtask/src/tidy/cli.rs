//! Command-line entry points beyond plain `cargo xtask tidy`.
//!
//! - `cargo xtask tidy --file <path>` checks one file in the checkout around it.
//! - `cargo xtask tidy --part <sources|documents|references>` checks one part of the checkout
//!   around the current directory ([`Part`]); Bazel runs each part as a test over its files.
//! - `cargo xtask tidy --root <dir> [--policy <dir>]` checks another tree with this binary.
//! - `cargo xtask rules` prints the rules document, which is not committed (ADR-20261201-1517).
//!
//! This is process glue: it validates the arguments, calls the library and maps the result to
//! an exit code. Everything it calls is tested on its own.

use std::path::Path;
use std::process::ExitCode;
use std::{fs, io};

use super::{Part, Violation, check, check_part, check_with_policy, rules_doc};
use crate::hook;

/// Checks the tree at `root` with this binary's rules and prints the violations.
///
/// With `policy`, tidy acts as a foreign gate: see [`check_with_policy`].
pub fn tidy(root: &str, policy: Option<&str>) -> ExitCode {
    for directory in [Some(root), policy].into_iter().flatten() {
        if !Path::new(directory).is_dir() {
            eprintln!("tidy: `{directory}` is not a directory");
            return ExitCode::FAILURE;
        }
    }
    let result = match policy {
        Some(directory) => check_with_policy(Path::new(root), Path::new(directory)),
        None => check(Path::new(root)),
    };
    report(result)
}

/// Checks the part named `name` (`sources`, `documents` or `references`) of the checkout
/// around the current directory, and prints its violations. Over every part, this is plain
/// `cargo xtask tidy`.
pub fn tidy_part(name: &str) -> ExitCode {
    let Some(part) = Part::parse(name) else {
        eprintln!("tidy --part: `{name}` is not a part: sources, documents or references");
        return ExitCode::FAILURE;
    };
    assert!(Part::ALL.contains(&part), "the part is one of tidy's parts");
    report(check_part(&crate::workspace_root(), part))
}

/// Exit code of `tidy --file` for a file that breaks a rule. Any other failure exits 1, so that
/// the post-edit hook can tell "the file breaks a rule" from "the check did not run".
pub const EXIT_VIOLATIONS: u8 = 2;

/// Checks one file, named by an absolute path, with every tidy rule that needs only that file.
///
/// The rules are those of the nami checkout around the file. This is the check the post-edit
/// hook runs in another worktree, so that the worktree's own rules apply.
pub fn tidy_file(argument: &str) -> ExitCode {
    let file = Path::new(argument);
    if !file.is_absolute() {
        eprintln!("tidy --file: `{}` is not an absolute path", file.display());
        return ExitCode::FAILURE;
    }
    let Some(root) = hook::checkout_around(file) else {
        eprintln!("tidy --file: {} is not in a nami checkout", file.display());
        return ExitCode::FAILURE;
    };
    let relative = file.strip_prefix(&root).expect("the checkout is found above the file");
    let result =
        fs::read_to_string(file).and_then(|text| super::check_single_file(&root, relative, &text));
    match result {
        Ok(violations) if violations.is_empty() => ExitCode::SUCCESS,
        Ok(violations) => {
            for violation in &violations {
                eprintln!("{violation}");
            }
            ExitCode::from(EXIT_VIOLATIONS)
        }
        Err(error) => {
            eprintln!("tidy --file: cannot check {}: {error}", file.display());
            ExitCode::FAILURE
        }
    }
}

/// The message of `cargo xtask rules --write`, which writes nothing.
pub const RULES_WRITE_REFUSAL: &str = "rules: the rules document is no longer written to a file, \
     because a committed copy made every two open rule pull requests invalidate each other in \
     the merge queue; `cargo xtask rules` prints it (ADR-20261201-1517)";

/// Refuses `cargo xtask rules --write`: the rules document is printed, never written to a file
/// (ADR-20261201-1517).
pub fn refuse_rules_write() -> ExitCode {
    assert!(RULES_WRITE_REFUSAL.contains("`cargo xtask rules`"), "the message names the command");
    eprintln!("{RULES_WRITE_REFUSAL}");
    ExitCode::FAILURE
}

/// Prints the rules document as the registry generates it for the workspace at `root`. It is
/// not committed (ADR-20261201-1517).
pub fn rules(root: &Path) -> ExitCode {
    match rules_doc::render(root) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("rules: cannot read the workspace: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Prints a whole-tree check's violations and their count, or why it could not run, and fails
/// unless the tree is clean.
fn report(result: io::Result<Vec<Violation>>) -> ExitCode {
    match result {
        Ok(violations) if violations.is_empty() => ExitCode::SUCCESS,
        Ok(violations) => {
            for violation in &violations {
                eprintln!("{violation}");
            }
            eprintln!("{}", failure_summary(violations.len()));
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("tidy: cannot read the tree: {error}");
            eprintln!("{}", crate::WAY_OUT);
            ExitCode::FAILURE
        }
    }
}

/// The summary that ends a run with `count` violations: their number, then the sentence that
/// ends every gate failure (ADR-0033, point 8).
#[must_use]
pub fn failure_summary(count: usize) -> String {
    assert!(count > 0, "a failure has a violation");
    let summary = format!("tidy: {count} violation(s)\n{}", crate::WAY_OUT);
    assert!(summary.ends_with(crate::WAY_OUT), "the way out comes last");
    summary
}

#[cfg(test)]
mod tests {
    use std::process::ExitCode;

    use super::{failure_summary, rules, tidy};
    use crate::tidy::scratch::Scratch;
    use crate::tidy::{rules_doc, unmutated};

    /// `ExitCode` has no equality, so compare what it prints.
    ///
    /// # Symmetric
    ///
    /// It compares the two codes for equality, which does not depend on their order.
    fn exits_with(code: ExitCode, expected: ExitCode) -> bool {
        format!("{code:?}") == format!("{expected:?}")
    }

    // Goal: `tidy --file` passes a clean file, exits `EXIT_VIOLATIONS` only for a file that
    // breaks a rule, and 1 for anything it cannot check, so that the hook can tell them apart.
    #[test]
    fn tidy_file_tells_violations_from_failures() {
        use super::{EXIT_VIOLATIONS, tidy_file};
        let scratch = Scratch::new("cli-file");
        scratch.write("Cargo.toml", "[workspace]\n");
        scratch.write("xtask/Cargo.toml", "[package]\n");
        scratch.write("notes.md", "# Notes\n");
        scratch.write("a.snap.new", "draft\n");
        let file = |name: &str| scratch.root().join(name).display().to_string();
        assert!(exits_with(tidy_file(&file("notes.md")), ExitCode::SUCCESS), "a clean file");
        let violations = ExitCode::from(EXIT_VIOLATIONS);
        assert!(
            exits_with(tidy_file(&file("a.snap.new")), violations),
            "a file that breaks a rule"
        );
        assert!(exits_with(tidy_file("notes.md"), ExitCode::FAILURE), "a relative path");
        assert!(
            exits_with(tidy_file(&file("missing.md")), ExitCode::FAILURE),
            "a file that is missing"
        );
        assert!(exits_with(tidy_file("/notes.md"), ExitCode::FAILURE), "a file outside a checkout");
    }

    // Goal: the exit code says whether the tree is tidy. A tree with violations, a tree that
    // cannot be read and a directory that does not exist are failures, not crashes. A mutation
    // run reads the unmutated checkout (`unmutated`), as `workspace_is_tidy` does.
    #[test]
    fn tidy_exit_code_follows_the_result() {
        let workspace = unmutated::tidied_root();
        let root = workspace.to_str().expect("the workspace path is UTF-8");
        assert!(exits_with(tidy(root, None), ExitCode::SUCCESS), "this workspace is tidy");
        assert!(
            exits_with(tidy(root, Some(root)), ExitCode::SUCCESS),
            "and tidy under its own policy"
        );
        assert!(exits_with(tidy("/no/such/directory", None), ExitCode::FAILURE), "a missing root");
        assert!(
            exits_with(tidy(root, Some("/no/such/directory")), ExitCode::FAILURE),
            "a missing policy"
        );
        let scratch = Scratch::new("cli-tidy");
        let tree = scratch.root().to_str().expect("the scratch path is UTF-8");
        assert!(
            exits_with(tidy(tree, Some(root)), ExitCode::FAILURE),
            "a tree that cannot be read"
        );
        scratch.write("docs/design/README.md", "");
        assert!(exits_with(tidy(tree, Some(root)), ExitCode::FAILURE), "the budget does not match");
        assert!(
            !exits_with(ExitCode::SUCCESS, ExitCode::FAILURE),
            "the comparison tells them apart"
        );
    }

    // Goal: `rules` prints without touching the tree, `rules --write` is refused, and a tree
    // without a style guide is a failure.
    #[test]
    fn rules_prints_the_document() {
        let scratch = Scratch::new("cli-rules");
        assert!(exits_with(rules(scratch.root()), ExitCode::FAILURE), "no style guide to count");
        scratch.write("docs/TIGER_STYLE.md", "## Rules\n\n- A rule. `[review]`\n");
        assert!(exits_with(rules(scratch.root()), ExitCode::SUCCESS));
        let document = scratch.root().join(rules_doc::RULES_DOC);
        assert!(!document.exists(), "printing writes nothing");
        assert!(exits_with(super::refuse_rules_write(), ExitCode::FAILURE), "`--write` is refused");
        assert!(!document.exists(), "and writes nothing");
        let workspace = crate::workspace_root();
        assert!(
            exits_with(rules(&workspace), ExitCode::SUCCESS),
            "this workspace has a style guide"
        );
    }

    // Goal: tidy's summary of a failed run ends with the sentence that ends every gate failure,
    // after the number of violations (ADR-0033, point 8).
    #[test]
    fn failure_summary_names_the_way_out() {
        let summary = failure_summary(3);
        assert!(summary.starts_with("tidy: 3 violation(s)\n"), "the count first: {summary}");
        assert!(summary.ends_with(crate::WAY_OUT), "the way out last: {summary}");
    }
}
