//! Which paths the ratchet vouches for: the rule paths (ADR-0022), and the added-only paths
//! of the tooling's tests and fixtures (ADR-20261129-1054).
//!
//! A rule path holds code or data that decides *what a rule reports on given input*: the tidy
//! rule tables and the modules that implement source rules, the dylint lints, their fixtures and
//! UI cases, and the generated `docs/RULES.md`. Everything that decides *which files are
//! checked, how results become exit codes, or how CI and hooks run* is the trusted core, and so
//! is the code of the workspace rules, which the corpus does not cover.
//!
//! `.github/CODEOWNERS` leaves exactly the added-only paths and the rule paths without an
//! owner, and a test of `pr.rs` checks that the file parses to the same lines as
//! [`flipped_codeowners`] of its owned lines.

use crate::pr::Pattern;

/// The rule paths, in CODEOWNERS form: `/file` or `/directory/`.
pub const RULE_PATHS: [&str; 12] = [
    "/docs/RULES.md",
    "/lints/src/",
    "/lints/ui/",
    "/xtask/fixtures/tidy/",
    "/xtask/src/tidy/docs.rs",
    "/xtask/src/tidy/lints.rs",
    "/xtask/src/tidy/manifest.rs",
    "/xtask/src/tidy/registry.rs",
    "/xtask/src/tidy/rust_source.rs",
    "/xtask/src/tidy/style_guide.rs",
    "/xtask/src/tidy/text.rs",
    "/xtask/src/tidy/tokens.rs",
];

/// The directories of tooling tests and fixtures, in CODEOWNERS form, where a new file needs no
/// code owner (ADR-20261129-1054). `.github/CODEOWNERS` leaves them without an owner, and the
/// ratchet holds every change to a file that the base already has, or a deletion, until a code
/// owner approves the head commit. A rule path below them, such as `xtask/fixtures/tidy/`,
/// stays the ratchet's to prove (ADR-0022).
pub const ADDED_ONLY_PATHS: [&str; 2] = ["/xtask/fixtures/", "/xtask/tests/"];

/// Directories whose changes make the ratchet run its checks, even when no rule path changed:
/// a change to the core of the tooling can loosen a rule as well, and the owner who reviews it
/// gets the ratchet's findings.
const TOOLING_DIRECTORIES: [&str; 2] = ["xtask/", "lints/"];

/// Changes below this directory, or to the dylint wrapper, make the ratchet run the lint checks.
const LINT_DIRECTORY: &str = "lints/";

/// The xtask module that runs dylint over the workspace.
const DYLINT_WRAPPER: &str = "xtask/src/dylint.rs";

/// The CODEOWNERS that the policy flips of ADR-0022 and ADR-20261129-1054 give: `today`'s file
/// with a line without an owner for each added-only path and then each rule path appended, so
/// that on GitHub, where the last matching line wins, those paths lose their owner and every
/// other path keeps it. The "after ADR-0022" verdict is computed with it, and the real file
/// must parse to the same lines.
#[must_use]
pub fn flipped_codeowners(today: &str) -> String {
    let mut flipped = today.trim_end().to_owned();
    flipped.push_str("\n\n# Added-only paths: a new file needs no owner (ADR-20261129-1054).\n");
    for path in ADDED_ONLY_PATHS {
        flipped.push_str(path);
        flipped.push('\n');
    }
    flipped.push_str("\n# Rule paths: they merge on the ratchet's proof (ADR-0022).\n");
    for path in RULE_PATHS {
        flipped.push_str(path);
        flipped.push('\n');
    }
    assert!(flipped.starts_with(today.trim_end()), "the flip only appends");
    flipped
}

/// The rule paths as patterns.
#[must_use]
pub fn rule_patterns() -> Vec<Pattern> {
    let patterns: Vec<Pattern> = RULE_PATHS
        .iter()
        .map(|path| crate::pr::parse_pattern(path).expect("rule paths are in CODEOWNERS form"))
        .collect();
    assert!(
        patterns
            .iter()
            .all(|pattern| patterns.iter().filter(|other| *other == pattern).count() == 1),
        "no rule path is listed twice"
    );
    patterns
}

/// The added-only paths as patterns.
#[must_use]
pub fn added_only_patterns() -> Vec<Pattern> {
    let patterns: Vec<Pattern> = ADDED_ONLY_PATHS
        .iter()
        .map(|path| {
            crate::pr::parse_pattern(path).expect("added-only paths are in CODEOWNERS form")
        })
        .collect();
    assert!(
        rule_patterns().iter().all(|rule| !patterns.contains(rule)),
        "no added-only path is also a rule path"
    );
    patterns
}

/// True if `path`, relative to the root with `/` separators, is a rule path.
#[must_use]
pub fn is_rule_path(path: &str) -> bool {
    assert!(!path.starts_with('/'), "paths are relative to the root");
    rule_patterns().iter().any(|pattern| pattern.matches(path))
}

/// True if `path` lies below an added-only path and is no rule path: a new file there needs no
/// owner, and a change to an existing one needs a code owner's approval of the head.
#[must_use]
pub fn is_added_only(path: &str) -> bool {
    assert!(!path.starts_with('/'), "paths are relative to the root");
    !is_rule_path(path) && added_only_patterns().iter().any(|pattern| pattern.matches(path))
}

/// The names, in lower case, of the files that tell a tool how to build or check the code
/// beside them: cargo's manifest, lockfile and `config.toml`, a build script, rustup's
/// toolchain file, rustfmt's, clippy's and cargo-deny's configuration, and just's justfile.
const CONFIGURATION_FILES: [&str; 14] = [
    ".clippy.toml",
    ".deny.toml",
    ".justfile",
    ".rustfmt.toml",
    "build.rs",
    "cargo.lock",
    "cargo.toml",
    "clippy.toml",
    "config.toml",
    "deny.toml",
    "justfile",
    "rust-toolchain",
    "rust-toolchain.toml",
    "rustfmt.toml",
];

/// The path components, in lower case, that make a file configuration wherever they appear:
/// cargo's and nextest's configuration directories, and agent instructions, which Claude Code
/// reads in the directory an agent works in and which are protected at the root.
const CONFIGURATION_PARTS: [&str; 6] =
    [".cargo", ".claude", ".config", "agents.md", "claude.local.md", "claude.md"];

/// True for a file that configures how the code beside it is built, checked or worked on: its
/// name is in [`CONFIGURATION_FILES`], or a component of its path in [`CONFIGURATION_PARTS`].
/// Names are compared in lower case, as a case-insensitive file system and just read them.
/// Below an added-only path such a file waits for a code owner's approval of the head even
/// when it is new: it can switch a check off for the tests beside it, or tell the next agent
/// to (review of #120).
#[must_use]
pub fn configures_tools(path: &str) -> bool {
    assert!(!path.starts_with('/'), "paths are relative to the root");
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or_default();
    CONFIGURATION_FILES.contains(&name)
        || lower.split('/').any(|part| CONFIGURATION_PARTS.contains(&part))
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
        ADDED_ONLY_PATHS, RULE_PATHS, is_added_only, is_lint_tooling, is_rule_path, is_tooling,
        rule_patterns,
    };

    // Goal: the tooling's tests and fixtures are added-only, except the tidy fixtures, which
    // are rule paths, and nothing else is: not the tooling's code, its inline tests, nor the
    // tests of the nami crates.
    #[test]
    fn added_only_paths_are_the_tooling_tests_and_fixtures() {
        for path in [
            "xtask/tests/ratchet.rs",
            "xtask/tests/support/mod.rs",
            "xtask/fixtures/clippy/float_cmp.rs",
            "xtask/fixtures/ratchet/xtask/src/tidy/registry.rs.frozen",
        ] {
            assert!(is_added_only(path), "{path} is added-only");
        }
        for path in [
            "xtask/fixtures/tidy/usize.fires.fixture",
            "xtask/src/ratchet.rs",
            "xtask/Cargo.toml",
            "xtask/testsuite.rs",
            "crates/alloc-guard/tests/counting.rs",
            "lints/ui/main.rs",
        ] {
            assert!(!is_added_only(path), "{path} is not added-only");
        }
        assert!(ADDED_ONLY_PATHS.is_sorted(), "keep the added-only paths sorted");
    }

    // Goal: review of #120: manifests, build files and tool configuration are recognised by
    // name, wherever they sit, and test sources and fixtures are not.
    #[test]
    fn tool_configuration_is_recognised_by_name() {
        for path in [
            "xtask/tests/rustfmt.toml",
            "xtask/tests/.rustfmt.toml",
            "xtask/fixtures/clippy/clippy.toml",
            "xtask/fixtures/deny.toml",
            "xtask/tests/.deny.toml",
            "xtask/tests/sub/Cargo.toml",
            "xtask/tests/build.rs",
            "xtask/fixtures/.cargo/anything",
            "xtask/tests/.config/nextest.toml",
            "xtask/tests/CLAUDE.md",
            "xtask/tests/claude.md",
            "xtask/tests/sub/CARGO.TOML",
            "xtask/tests/Rust-Toolchain.toml",
            "xtask/tests/CLAUDE.local.md",
            "xtask/tests/justfile",
            "xtask/fixtures/Justfile",
            "xtask/fixtures/clippy/AGENTS.md",
            "xtask/tests/.claude/settings.json",
        ] {
            assert!(super::configures_tools(path), "{path} configures a tool");
        }
        for path in ["xtask/tests/ratchet.rs", "xtask/fixtures/clippy/float_cmp.rs"] {
            assert!(!super::configures_tools(path), "{path} configures nothing");
        }
        assert!(super::CONFIGURATION_FILES.is_sorted(), "keep the names sorted");
        assert!(super::CONFIGURATION_PARTS.is_sorted(), "keep the names sorted");
        let lower = super::CONFIGURATION_FILES.iter().chain(&super::CONFIGURATION_PARTS);
        assert!(lower.clone().all(|name| name.to_ascii_lowercase() == **name), "lower case");
    }

    // Goal: the rule paths are what decides what a rule reports; the walk, the command line,
    // the fixture harness, the workspace rules and the lint library's manifests are not.
    #[test]
    fn rule_paths_are_the_rule_definitions() {
        let rules = [
            "docs/RULES.md",
            "lints/src/lib.rs",
            "lints/src/float_reduction.rs",
            "lints/ui/main.rs",
            "lints/ui/main.stderr",
            "xtask/fixtures/tidy/usize.fires.fixture",
            "xtask/src/tidy/registry.rs",
            "xtask/src/tidy/rust_source.rs",
            "xtask/src/tidy/tokens.rs",
        ];
        for path in rules {
            assert!(is_rule_path(path), "{path} is a rule path");
        }
        let core = [
            "xtask/src/tidy.rs",
            "xtask/src/tidy/cli.rs",
            "xtask/src/tidy/fixtures.rs",
            "xtask/src/tidy/workspace.rs",
            "xtask/src/tidy/rules_doc.rs",
            "xtask/src/ratchet.rs",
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
}
