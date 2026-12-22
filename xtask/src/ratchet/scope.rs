//! Which paths the ratchet vouches for: the rule paths (ADR-0022).
//!
//! A rule path holds code or data that decides *what a rule reports on given input*: the tidy
//! rule tables and the modules that implement source rules, the dylint lints, their fixtures and
//! UI cases, the generated `docs/RULES.md`, and the workspace rules of `workspace.rs` and
//! `rules_doc.rs` with their workspace cases (ADR-20261204-0428). Everything that decides *which
//! files are checked, how results become exit codes, or how CI and hooks run* is the trusted
//! core, and so is the code of the workspace rules that have no cases: assertion density's
//! threshold and counting (`assertions.rs`), the ADR rules and the plan rules.
//!
//! `.github/CODEOWNERS` has a line without an owner for exactly these paths (ADR-0022), and a
//! test of `pull_request.rs` holds the file equal to [`flipped_codeowners`] of its owned lines.
//! Most of the trusted core has no owner either, since no line names it (ADR-20261222-1353); it
//! is still no rule path, so nothing here vouches for a change to it.

use crate::pull_request;
use crate::pull_request::Pattern;

/// The rule paths, in CODEOWNERS form: `/file` or `/directory/`.
pub const RULE_PATHS: [&str; 16] = [
    "/docs/RULES.md",
    "/lints/src/",
    "/lints/ui/",
    "/xtask/fixtures/tidy/",
    "/xtask/fixtures/workspace/",
    "/xtask/src/tidy/docs.rs",
    "/xtask/src/tidy/lints.rs",
    "/xtask/src/tidy/manifest.rs",
    "/xtask/src/tidy/naming.rs",
    "/xtask/src/tidy/registry.rs",
    "/xtask/src/tidy/rules_doc.rs",
    "/xtask/src/tidy/rust_source.rs",
    "/xtask/src/tidy/style_guide.rs",
    "/xtask/src/tidy/text.rs",
    "/xtask/src/tidy/tokens.rs",
    "/xtask/src/tidy/workspace.rs",
];

/// Directories whose changes make the ratchet run its checks, even when no rule path changed:
/// a change to the core of the tooling can loosen a rule as well, and whoever reviews it gets
/// the ratchet's findings. `task-model/` holds the plan loader and the JSON parser that
/// xtask's checks use (ADR-20261207-0532).
const TOOLING_DIRECTORIES: [&str; 3] = ["xtask/", "task-model/", "lints/"];

/// Changes below this directory, or to the dylint wrapper, make the ratchet run the lint checks.
const LINT_DIRECTORY: &str = "lints/";

/// The xtask module that runs dylint over the workspace.
const DYLINT_WRAPPER: &str = "xtask/src/dylint.rs";

/// The CODEOWNERS that the policy flip of ADR-0022 gives.
///
/// It is `today`'s file with a line without an owner for each rule path appended, so that on
/// GitHub, where the last matching line wins, the rule paths lose their owner and every other path
/// keeps it. The "after ADR-0022" verdict is computed with it, and the flipped file in the policy
/// PR must equal it.
#[must_use]
pub fn flipped_codeowners(today: &str) -> String {
    let mut flipped = today.trim_end().to_owned();
    flipped.push_str("\n\n# Rule paths: they merge on the ratchet's proof (ADR-0022).\n");
    for path in RULE_PATHS {
        flipped.push_str(path);
        flipped.push('\n');
    }
    assert!(flipped.starts_with(today.trim_end()), "the flip only appends");
    flipped
}

/// The rule paths parsed as CODEOWNERS patterns, each once, which changed paths and CODEOWNERS
/// lines are matched against.
#[must_use]
pub fn rule_patterns() -> Vec<Pattern> {
    let patterns: Vec<Pattern> = RULE_PATHS
        .iter()
        .map(|path| pull_request::parse_pattern(path).expect("rule paths are in CODEOWNERS form"))
        .collect();
    assert!(
        patterns
            .iter()
            .all(|pattern| patterns.iter().filter(|other| *other == pattern).count() == 1),
        "no rule path is listed twice"
    );
    patterns
}

/// True if `path`, relative to the root with `/` separators, is a rule path.
#[must_use]
pub fn is_rule_path(path: &str) -> bool {
    assert!(!path.starts_with('/'), "paths are relative to the root");
    rule_patterns().iter().any(|pattern| pattern.matches(path))
}

/// True if a change to `path` can change what tidy or dylint reports.
#[must_use]
pub fn is_tooling(path: &str) -> bool {
    is_rule_path(path) || TOOLING_DIRECTORIES.iter().any(|directory| path.starts_with(directory))
}

/// True if a change to `path` can change what the dylint lints report.
#[must_use]
pub fn is_lint_tooling(path: &str) -> bool {
    path.starts_with(LINT_DIRECTORY) || path == DYLINT_WRAPPER
}

#[cfg(test)]
mod tests {
    use super::{RULE_PATHS, is_lint_tooling, is_rule_path, is_tooling, rule_patterns};

    // Goal: the rule paths are what decides what a rule reports, the workspace rules with cases
    // among them; the walk, the command line, the fixture harness, the workspace rules without
    // cases, the ratchet and the lint library's manifests are not.
    #[test]
    fn rule_paths_are_the_rule_definitions() {
        let rules = [
            "docs/RULES.md",
            "lints/src/lib.rs",
            "lints/src/float_reduction.rs",
            "lints/ui/main.rs",
            "lints/ui/main.stderr",
            "xtask/fixtures/tidy/usize.fires.fixture",
            "xtask/fixtures/workspace/rules-doc/committed.fires.fixture",
            "xtask/src/tidy/registry.rs",
            "xtask/src/tidy/rules_doc.rs",
            "xtask/src/tidy/rust_source.rs",
            "xtask/src/tidy/tokens.rs",
            "xtask/src/tidy/workspace.rs",
        ];
        for path in rules {
            assert!(is_rule_path(path), "{path} is a rule path");
        }
        let core = [
            "xtask/src/tidy.rs",
            "xtask/src/tidy/cli.rs",
            "xtask/src/tidy/fixtures.rs",
            "xtask/src/tidy/assertions.rs",
            "xtask/src/task/plan.rs",
            "xtask/src/ratchet.rs",
            "xtask/src/ratchet/workspace_cases.rs",
            "xtask/src/dylint.rs",
            "xtask/expect-budget.txt",
            "lints/Cargo.toml",
            "lints/rust-toolchain.toml",
            "docs/TIGER_STYLE.md",
            ".github/CODEOWNERS",
            "xtask/fixtures/other.fixture",
        ];
        for path in core {
            assert!(!is_rule_path(path), "{path} is trusted core");
        }
        assert!(RULE_PATHS.is_sorted(), "keep the rule paths sorted");
        assert_eq!(rule_patterns().len(), RULE_PATHS.len());
    }

    // Goal: the checks run for any change to the tooling, and the lint checks for a change to
    // the lint library or the wrapper that runs it, and for nothing else.
    #[test]
    fn tooling_changes_select_the_checks() {
        assert!(is_tooling("docs/RULES.md"));
        assert!(is_tooling("xtask/src/hook.rs"));
        assert!(is_tooling("lints/Cargo.lock"));
        assert!(is_tooling("task-model/src/json.rs"));
        assert!(!is_tooling("crates/kernels/src/lib.rs"));
        assert!(!is_tooling("apps/taskui/src/board.rs"));
        assert!(!is_tooling("docs/design/README.md"));
        assert!(is_lint_tooling("lints/ui/main.rs"));
        assert!(is_lint_tooling("xtask/src/dylint.rs"));
        assert!(!is_lint_tooling("xtask/src/tidy/registry.rs"));
    }
}
