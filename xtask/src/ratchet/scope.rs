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
//! `.github/CODEOWNERS` leaves exactly these paths without an owner (ADR-0022), and a test of
//! `pr.rs` holds the file equal to [`flipped_codeowners`] of its owned lines.

use std::path::Path;

use crate::pr;
use crate::pr::Pattern;

/// The rule paths, in CODEOWNERS form: `/file` or `/directory/`.
pub const RULE_PATHS: [&str; 15] = [
    "/docs/RULES.md",
    "/lints/src/",
    "/lints/ui/",
    "/xtask/fixtures/tidy/",
    "/xtask/fixtures/workspace/",
    "/xtask/src/tidy/docs.rs",
    "/xtask/src/tidy/lints.rs",
    "/xtask/src/tidy/manifest.rs",
    "/xtask/src/tidy/registry.rs",
    "/xtask/src/tidy/rules_doc.rs",
    "/xtask/src/tidy/rust_source.rs",
    "/xtask/src/tidy/style_guide.rs",
    "/xtask/src/tidy/text.rs",
    "/xtask/src/tidy/tokens.rs",
    "/xtask/src/tidy/workspace.rs",
];

/// Directories whose changes make the ratchet run its checks, even when no rule path changed:
/// a change to the core of the tooling can loosen a rule as well, and the owner who reviews it
/// gets the ratchet's findings.
const TOOLING_DIRECTORIES: [&str; 2] = ["xtask/", "lints/"];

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
        .map(|path| pr::parse_pattern(path).expect("rule paths are in CODEOWNERS form"))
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

/// The changed rule paths of the checkout at `root` that the ratchet mutates, in git's order.
///
/// They are the rule paths, as this build's [`RULE_PATHS`] name them, among the paths that
/// differ between the merge base of the base and head refs and the head, kept if the ratchet
/// mutates them ([`super::mutants::is_mutated`]). `options` are `[--base <ref>] [--head <ref>]`,
/// by default `origin/main` and `HEAD`. `cargo xtask ratchet rule-paths` prints them, so that
/// `mutants.yml` leaves out the mutants that the ratchet tests (ADR-20261203-2351); with the
/// ratchet's mutation testing off in CI, only the nightly tests those of `xtask`
/// (ADR-20261204-2002).
/// The ratchet runs the base's xtask, so `mutants.yml` runs the base's too, with `--head`
/// naming the pull request's commit.
///
/// # Errors
///
/// Returns what failed and how to fix it if the options are not understood, if git cannot
/// compare the two commits, or if a changed rule path holds a line break, which one path a line
/// cannot print.
pub fn changed_rule_paths(root: &Path, options: &[&str]) -> Result<Vec<String>, String> {
    assert!(root.is_absolute(), "the checkout is named by an absolute path");
    let (base, head) = refs_of(options)?;
    let changed = pr::changed_paths(root, base, head)?;
    let rules = mutated_rule_paths(&changed);
    if let Some(broken) = rules.iter().find(|path| path.contains(['\n', '\r'])) {
        return Err(format!(
            "the rule path {broken:?} holds a line break, which one path a line cannot print; \
             rename it"
        ));
    }
    Ok(rules)
}

/// The base and head refs from the options of `ratchet rule-paths`:
/// `[--base <ref>] [--head <ref>]`, by default `origin/main` and `HEAD`.
fn refs_of<'a>(options: &[&'a str]) -> Result<(&'a str, &'a str), String> {
    let (mut base, mut head) = (pr::BASE_DEFAULT, "HEAD");
    let mut rest = options.iter();
    for _ in 0..options.len() {
        let Some(option) = rest.next() else {
            break;
        };
        // A ref that starts with a dash would reach git as an option.
        let value =
            rest.next().copied().filter(|value| !value.is_empty() && !value.starts_with('-'));
        match (*option, value) {
            ("--base", Some(given)) => base = given,
            ("--head", Some(given)) => head = given,
            _ => {
                return Err(format!(
                    "cannot read the options `{}`; the options are `--base <ref>` and \
                     `--head <ref>`",
                    options.join(" ")
                ));
            }
        }
    }
    assert!(rest.next().is_none(), "the loop reads every option");
    Ok((base, head))
}

/// The rule paths among `changed` that the ratchet mutates, relative to the root with `/`
/// separators, in their order.
fn mutated_rule_paths(changed: &[String]) -> Vec<String> {
    assert!(changed.iter().all(|path| !path.starts_with('/')), "paths are relative to the root");
    let mutated = |path: &&String| is_rule_path(path) && super::mutants::is_mutated(path);
    changed.iter().filter(mutated).cloned().collect()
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
    use super::{
        RULE_PATHS, is_lint_tooling, is_rule_path, is_tooling, mutated_rule_paths, rule_patterns,
    };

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
        assert!(is_tooling("docs/RULES.md") && is_tooling("xtask/src/hook.rs"));
        assert!(is_tooling("lints/Cargo.lock"));
        assert!(!is_tooling("crates/kernels/src/lib.rs") && !is_tooling("docs/design/README.md"));
        assert!(is_lint_tooling("lints/ui/main.rs") && is_lint_tooling("xtask/src/dylint.rs"));
        assert!(!is_lint_tooling("xtask/src/tidy/registry.rs"));
    }

    // Goal: of a list of changed paths, exactly the rule paths that the ratchet mutates, Rust
    // sources below `xtask/src/` or `lints/src/`, are kept, in their order: not core sources,
    // and not rule paths without mutants there, such as a UI case, a fixture or `RULES.md`.
    #[test]
    fn the_mutated_rule_paths_are_kept_in_order() {
        let changed = [
            "xtask/src/tidy/tokens.rs",
            "xtask/src/ratchet.rs",
            "docs/RULES.md",
            "lints/src/lib.rs",
            "lints/ui/main.rs",
            ".github/workflows/mutants.yml",
            "xtask/fixtures/tidy/usize.fires.fixture",
            "xtask/fixtures/tidy/case.rs",
            "xtask/src/tidy/registry.rs",
        ]
        .map(str::to_owned);
        let expected =
            ["xtask/src/tidy/tokens.rs", "lints/src/lib.rs", "xtask/src/tidy/registry.rs"]
                .map(str::to_owned);
        assert_eq!(mutated_rule_paths(&changed), expected);
        assert_eq!(mutated_rule_paths(&[]), Vec::<String>::new());
        assert_eq!(mutated_rule_paths(&["xtask/src/pr.rs".to_owned()]), Vec::<String>::new());
    }
}
