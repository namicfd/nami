//! The rule registry: every tidy rule, in one place.
//!
//! A rule exists once it has a row here. `super::Violation::new` refuses an id that is not
//! registered, and the fixture tests refuse a registered rule that has no firing and no passing
//! example (`xtask/fixtures/tidy/`). So a rule cannot be added without a description, and it
//! cannot go silent without a test failing.
//!
//! There are four tables of rules:
//!
//! - [`RULES`]: rules written as code somewhere in `tidy`;
//! - [`PATH_BANS`], [`MACRO_BANS`] and [`NAME_BANS`]: declarative bans. A new ban is one row plus
//!   two fixtures, with no other code.
//!
//! [`PLANNED`] lists the mechanisms that the documents promise and nobody has built. The style
//! guide tags a rule `[planned:<id>]` instead of claiming a check that does not exist, and each
//! entry has a task, so the backlog is visible. Review holds that; no check does.
//!
//! The tables are plain Rust constants, so that adding a rule needs no parser and the compiler
//! checks the rows. `cargo xtask rules` prints the rules document from them.

use std::path::Path;

use super::Scope;

/// How much of the tree a rule needs to see before it can decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleKind {
    /// Decided from one file, plus fixed context read from the root (such as the ADR index).
    /// The edit hook runs these rules on the file that was just edited.
    Source,
    /// Needs the whole tree: counts and comparisons across files.
    Workspace,
}

/// A row of [`RULES`]: a rule's ID, what it requires, its reach and where its reason is
/// written, from which `cargo xtask rules` prints its entry in the rules document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Identifier printed as `error[<id>]`, and the stem of the rule's fixture files.
    pub identifier: &'static str,
    /// How much of the tree the rule needs.
    pub kind: RuleKind,
    /// One line that says what the rule requires.
    pub summary: &'static str,
    /// What the rule sees and what it misses: its exact reach, its exemptions and its known
    /// gaps, or empty if the summary says it all. This text lives here and in the rules document,
    /// not in `docs/TIGER_STYLE.md`, which states only the rule, its reason and its tag, so that
    /// tightening a rule changes only the rule paths (ADR-0022).
    pub detail: &'static str,
    /// Where the reason is written down: an ADR, a `TIGER_STYLE.md` section or a document.
    pub reference: &'static str,
}

/// Every tidy rule that is written as code. Keep the rows sorted by id. The rows are plain
/// literals, so that the ratchet can read them from a pull request's source without running
/// it (ADR-0022).
pub const RULES: &[Rule] = &[
    Rule {
        identifier: "adr-changed",
        kind: RuleKind::Source,
        summary: "A line that records an edit in place of an ADR is `- Changed: YYYY-MM-DD, \
                  #<pull request>, ruled by <who>: <what changed>`, in its header.",
        detail: "Reads every list item whose key is `Changed`, in any case, at any indentation, \
                 with any bullet, and with or without emphasis, and one with a date after \
                 `Changed` where the colon is missing. Before a colon and a date, it also reads \
                 the key without a bullet, and the keys `Change` and `Changes`. The date must \
                 exist. Not checked: that an edited ADR has its line, which needs the text on \
                 `main` and is left to review, and that the number and the name in the line are \
                 true.",
        reference: "ADR-20261222-1352",
    },
    Rule {
        identifier: "adr-id",
        kind: RuleKind::Workspace,
        summary: "Every file in `docs/design/` and `docs/decisions/` but their indexes is named \
                  `YYYYMMDD-HHMM-<slug>.md`, after a UTC minute, or carries the number of an \
                  ADR written before IDs were minutes.",
        detail: "The minute must exist in the calendar, from 2026 on. The legacy numbers are \
                 0000 to 0043 without the gaps 0016 and 0024 to 0031. The slug is lower-case \
                 words joined by single dashes.",
        reference: "ADR-20261128-1856",
    },
    Rule {
        identifier: "adr-in-force",
        kind: RuleKind::Workspace,
        summary: "An ADR on `main` is in force: its only status line, if any, is `- Status: \
                  Superseded by ADR-<id>`, once, in its header.",
        detail: "Reads every status line, in the header or below it, in any case and any form \
                 of list item: indented, nested up to four bullets deep (`- - Status:`), with \
                 the bullet `-`, `*` or `+`, and with emphasis or spacing around the key \
                 (`- **Status:**`, `- Status :`). It reports any other status, a second \
                 status line, one below the header, a successor in another form, and a \
                 successor without an ID. Lines in fenced code count too. \
                 Not read: a status named in prose, a line without a bullet (`Status:`, \
                 `**Status:**`), an ordered item (`1. Status:`), a `## Status` heading, a key \
                 in backticks, a table row, a blockquoted item (`> - Status:`), a task-list item \
                 (`- [ ] Status:`), doubled emphasis (`- ** **Status:**`), and an item nested \
                 deeper than four bullets.",
        reference: "ADR-20261129-1613",
    },
    Rule {
        identifier: "adr-index-doc",
        kind: RuleKind::Workspace,
        summary: "`docs/design/README.md` and `docs/decisions/README.md` hold no table: the ADR \
                  index is not committed, and `cargo xtask adr index` prints it.",
        detail: "Reports the first line of each that starts with a pipe, indented or not, or \
                 that is a delimiter row, as a table without outer pipes has. A list of ADRs \
                 written as anything but a table is not seen.",
        reference: "ADR-20261201-1517",
    },
    Rule {
        identifier: "adr-kind",
        kind: RuleKind::Workspace,
        summary: "No technical ADR, in `docs/decisions/`, amends or supersedes a policy ADR, in \
                  `docs/design/`.",
        detail: "A technical ADR amends a policy ADR when its `- Amends` line names it outside \
                 parentheses, and supersedes one when the policy ADR's status is `Superseded by` \
                 it. Whether an ADR's content is policy is not checked here: the AI review \
                 checks the classification.",
        reference: "ADR-20261129-0742",
    },
    Rule {
        identifier: "adr-number",
        kind: RuleKind::Source,
        summary: "No two ADR files share an ID, and an ADR's title repeats the ID of its file \
                  name.",
        detail: "A same-minute clash between two branches shows here once one is on the other's \
                 base, in the merge queue at the latest.",
        reference: "ADR-0000",
    },
    Rule {
        identifier: "adr-reference",
        kind: RuleKind::Workspace,
        summary: "Every `ADR-` followed by a digit names an ADR in `docs/design/` or \
                  `docs/decisions/`.",
        detail: "Reads every UTF-8 file that tidy walks, below `docs/` and in the root \
                 `.claude/` without its worktrees. Tidy's fixtures are not read, nor scratch \
                 files that quote old text: `*.diff`, `*.patch`, `*.orig`, `*.rej` (such as \
                 CI's `pr.diff`) and cargo-mutants' `mutants.out/`. `ADR-NNNN` and other \
                 placeholders without a digit are no reference.",
        reference: "ADR-20261128-1856",
    },
    Rule {
        identifier: "adr-section",
        kind: RuleKind::Source,
        summary: "Every ADR has the six required sections.",
        detail: "",
        reference: "ADR-0000",
    },
    Rule {
        identifier: "adr-status",
        kind: RuleKind::Source,
        summary: "An ADR's status line, if it has one, is well formed.",
        detail: "An ADR needs none. A well-formed line starts, at the start of the line, with \
                 `- Status: Superseded by ADR-`; any other status (`Proposed`, `Accepted`, \
                 `Deprecated`), and a status line in any other form (indented, nested, the \
                 bullet `*` or `+`, emphasis, another case or spacing), is malformed. The \
                 workspace rule `adr-in-force` also checks that the line is single, in the \
                 header, and names an ADR.",
        reference: "ADR-0000",
    },
    Rule {
        identifier: "adr-summary",
        kind: RuleKind::Workspace,
        summary: "Every ADR has a `- Summary:` line in its header: the one line its index row \
                  shows.",
        detail: "The placeholder summary that `cargo xtask adr new` writes is rejected too, so \
                 an unedited template cannot merge.",
        reference: "ADR-20261128-1856",
    },
    Rule {
        identifier: "assertion-density",
        kind: RuleKind::Workspace,
        summary: "Each nami crate averages at least two assertions per non-trivial function.",
        detail: "",
        reference: "ADR-0004",
    },
    Rule {
        identifier: "assertion-shape",
        kind: RuleKind::Source,
        summary: "In `crates/` and `apps/`, no `assert!` or `debug_assert!` has a condition \
                  `a == b`, `a != b` or `a && b`: write `assert_eq!`, `assert_ne!` or one \
                  assertion per condition, or their `debug_` forms.",
        detail: "Clippy's `manual_assert_eq` is silent when the assertion has a message, which \
                 every nami assertion has. Parses the condition of every `assert!` and \
                 `debug_assert!`, whatever its path, and reads the operator at its top, so \
                 `assert!(!(a && b))` and a disjunction of comparisons are not reported. A \
                 comparison with a float literal on either side, such as `assert!(x == 0.0)` or \
                 `assert!(x != -1.0)`, is not reported: it is left to `clippy::float_cmp`, which \
                 allows 0.0 and infinities as sentinels. The rule sees no types, so it does \
                 report `==` or `!=` between two float values that are not literals, and its \
                 message says to compare floats within a named tolerance, because `float_cmp` \
                 does not look inside `assert_eq!`. Exempt: const contexts (constants, statics, \
                 `const fn` bodies and `const` blocks), where `assert_eq!` cannot run, and \
                 `lints/ui/`, whose files are compiler test input. It also reads an assertion \
                 inside another macro's tokens, such as a `macro_rules!` body or a closure in \
                 another `assert!`'s condition, where a metavariable `$a` reads as `a` and a \
                 repetition with a separator, at any depth, reads as written out twice: \
                 `assert!($($c)&&+)` is a conjunction, but not when a logical or joins it to the \
                 rest of the condition, and `assert!($x == [$($e),*])` an equality. Not read: a \
                 condition that does not parse as an expression, such as a repetition whose \
                 operator an `=` joins, `$($c)*==1`, a condition bound to a name first, as in \
                 `let both = a && b; assert!(both)`, and an assertion inside a macro's tokens \
                 spelt as a raw identifier, `r#assert!`.",
        reference: "TIGER_STYLE.md, Assertions",
    },
    Rule {
        identifier: "async",
        kind: RuleKind::Source,
        summary: "No `async` functions or blocks: functions run to completion.",
        detail: "",
        reference: "TIGER_STYLE.md, Control flow",
    },
    Rule {
        identifier: "async-closure",
        kind: RuleKind::Source,
        summary: "No `async` closures: functions run to completion.",
        detail: "The `async` rule's closure half: it reports every closure marked `async`, \
                 `move` or not, in test code too. Separate from `async` so that adding it \
                 changed no existing rule code (ADR-0022). Like `async`, it does not see code \
                 inside a macro call, whose arguments `syn` does not parse.",
        reference: "TIGER_STYLE.md, Control flow",
    },
    Rule {
        identifier: "bazel-lockfile-fresh",
        kind: RuleKind::Workspace,
        summary: "Every workspace file that `MODULE.bazel.lock` records by SHA-256, each \
                  `Cargo.toml` and `Cargo.lock` that crate_universe reads, still has that \
                  SHA-256.",
        detail: "Reads each line of the root's `MODULE.bazel.lock` that holds an entry \
                 `\"FILE:@@//<path> <sha256>\"`, and reports one whose path is not plain and \
                 relative, whose file cannot be read, or whose file's SHA-256 differs. A stale \
                 lockfile fails every Bazel run with `--config=ci` (`--lockfile_mode=error`), \
                 and this rule names the file that went stale. A \
                 tree without `MODULE.bazel` and its lockfile passes; `MODULE.bazel` without a \
                 lockfile is reported. The entries are found by their text, every one on every \
                 line, not by parsing the JSON, so a lockfile that holds no entry in this \
                 form is reported as a whole, at line 0: a new form fails rather than leaving \
                 nothing checked. The lockfile's other inputs, such as `MODULE.bazel` itself, \
                 are Bazel's to check.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "build-file-form",
        kind: RuleKind::Source,
        summary: "A package's Bazel build file is a `load` of `cargo_package` and one call of \
                  it, with no argument that can switch a test off.",
        detail: "Reads every file named `BUILD.bazel` or `BUILD` that the source walk reads, \
                 except the custom ones: the root `BUILD.bazel`, everything below \
                 `bazel/`, `lints/BUILD.bazel` and `xtask/BUILD.bazel` (`CUSTOM_BUILD_FILES`), \
                 which review reads (ADR-20261222-1353). The file is tokenized, \
                 comments and a docstring dropped, and must be exactly \
                 `load(\"//bazel:cargo_package.bzl\", \"cargo_package\")` and \
                 `cargo_package(...)` with `name` as a string and `workspace_deps`, \
                 `workspace_dev_deps`, `data` and `test_data` as lists of strings: no \
                 `run_tests`, `test_env` or `test_tags`, no other rule or macro, no \
                 expression. A string with a backslash is reported, since tidy does not \
                 decode escapes. Not seen: `.bazelignore`, `.bazelrc` and the `bazel/` macros, \
                 which are left to review.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "cargo-config-override",
        kind: RuleKind::Source,
        summary: "No cargo configuration file has a `[patch]` or `[source]` table or a \
                  top-level `paths` or `include` key: no dependency is swapped for other source \
                  code under its own name.",
        detail: "Reads every file named `config.toml` or `config` in a directory named `.cargo` \
                 that the source walk reads, at any depth, since cargo reads them from the \
                 directory it runs in and every parent; the walk skips `target/`, `docs/`, \
                 `xtask/fixtures/`, the root `.claude/` and nested checkouts. Reports `patch`, \
                 `source`, `paths` and `include` as the first segment of a header or of a \
                 root-table key, dotted or inline, and any top-level key with an escape, which \
                 tidy does not decode. The files are read line by line, like the manifests, \
                 and a line that starts with a byte order mark is reported. Not read: \
                 `--config` arguments, `CARGO_*` environment \
                 variables and the cargo configuration outside the checkout. `cargo deny` \
                 rejects a git override but not a path override.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "cargo-feature",
        kind: RuleKind::Source,
        summary: "No package manifest but the lints' and those below `bazel/` declares a \
                  feature: no `[features]` table and no `optional` dependency, since no gate \
                  builds any feature.",
        detail: "Reads the manifests that `cargo-target-table` reads. Reports a header or a \
                 root-table key whose first segment is `features`, and a key named `optional` \
                 at any depth, in a header, a dotted key or an inline table, a multi-line one \
                 included, since an optional dependency is a feature too. No gate builds \
                 any feature, since `cargo_package` passes rustc none, so the dylint lints, \
                 clippy and the tests would never see the code behind one. The rule has no \
                 exception: a crate that needs a feature, such as `fabric` with `infiniband`, \
                 which CI and the tests build without (ADR-0040, point 4), needs this rule \
                 changed first, and the code owner decides: an exception narrows the rule, a \
                 loosening that needs a policy ADR (ADR-0022, point 8). Also reported: a \
                 dependency named `optional`, and a comment that reads like `a, optional = 1` on \
                 a line inside a multi-line array or inline table, where a comment is read as \
                 keys. Not seen: a key spelled with an escape, and a key on a line that starts \
                 inside a multi-line string, after the string's end (`\"\"\", optional = true \
                 }`): such a line is read as text.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "cargo-locked",
        kind: RuleKind::Source,
        summary: "Every cargo command in a workflow in `.github/workflows/`, in a composite action \
                  in `.github/actions/` and in the `justfile` passes `--locked`, and every \
                  `cargo mutants` or `cargo gamma` run passes `--cargo-arg=--locked`, so that \
                  no build in CI rewrites `Cargo.lock`.",
        detail: "Reads every `.yml` or `.yaml` file directly in `.github/workflows/`, every \
                 `action.yml` or `action.yaml` below `.github/actions/` (the walk enters an \
                 action's directories whatever their names), and the root file named \
                 `justfile` (not `Justfile` or `.justfile`), as words, without a shell or YAML \
                 parser. A command is the words after a word `cargo`, \
                 alone or after `(` or `@`, outside quotes, up to a pipe, an or-list, `&&`, \
                 `--` (the program's arguments follow it), or a word that ends in `)` or `;`, \
                 on one line or on lines that a trailing `\\` joins. Comments, from the first \
                 ` #` on, and every line that starts with a YAML key other than `run`, are \
                 skipped. Exempt: \
                 `cargo xtask`, whose alias in `.cargo/config.toml` passes `--locked` (the rule \
                 does not read the alias, and the alias locks only xtask's own build, not the \
                 cargo commands xtask runs: #270), `cargo mutants --list`, which builds \
                 nothing, and `cargo gamma list` (`list` the first word after `gamma` that is \
                 no option), which refuses `--locked` and has no `--cargo-arg`, so no form of \
                 it could pass (ADR-20261204-1926, point 12). It misses a command inside \
                 quotes, as in \
                 `\"$(cargo ..)\"` or `bash -c 'cargo ..'`, after a backtick or a `;` with no \
                 space, after a ` #` inside quotes, a YAML-quoted value such as \
                 `run: \"cargo ..\"`, an operator \
                 glued to a word, as in `cargo build&&x --locked`, a shell line in a literal \
                 `run` block that starts like a YAML key, such as `foo:cargo test`, a local \
                 action outside `.github/actions/`, such as a root `action.yml`, and an action \
                 inside a nested checkout below `.github/actions/`, which the walk skips. It \
                 reports a command that builds nothing and takes no `--locked`, such as \
                 `cargo fmt`, the first line of a command that a YAML folded block (`>-`) \
                 continues on the next, even when `--locked` is there, and a word `cargo` on a \
                 continuation line of a block scalar under another key, such as a multi-line \
                 `description`, which it reads as shell. `cargo mutants` hands `--cargo-arg` to \
                 its build and test runs (cargo-mutants 27.1.0, `cargo_argv` in \
                 `src/cargo.rs`). `cargo gamma run` turns it into `--offline` for its builds \
                 and test runs, since it changes its scratch copy's lockfile itself \
                 (cargo-gamma-lib 0.8.0, `adjust_lock_flags` in `src/exec/cargo_options.rs`), \
                 and its discovery's `cargo metadata` in the checkout runs without it, so \
                 `post-merge.yml` runs `cargo fetch --locked` before each shard.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "cargo-target-table",
        kind: RuleKind::Source,
        summary: "No package manifest but the lints' and those below `bazel/` has a Cargo \
                  target table (`[lib]`, `[[bin]]`, `[[test]]`, `[[bench]]` or `[[example]]`) \
                  or a `[package]` key `build` or `auto*`, which `cargo_package` does not read.",
        detail: "Reads every `Cargo.toml` that the source walk reads below the root, except \
                 `lints/Cargo.toml`, whose `[lib]` sets dylint's `cdylib` crate type and which \
                 `.github/CODEOWNERS` protects instead, and those below `bazel/`; the path \
                 decides, so this covers every manifest that `cargo_package` builds. Reports a \
                 header whose first key is one of the five tables, a key of the root table \
                 that starts with one (`lib.path = ...`, `test = [...]`), a `[package]` key \
                 `build`, `autolib`, `autobins`, `autotests`, `autobenches` or \
                 `autoexamples`, in that table, as `package.build` or in `package = { ... }`, \
                 and a line that starts with a byte order mark, which cargo skips at the start \
                 of a file. The macro builds the targets and the `build.rs` that Cargo finds \
                 by its default layout, so a table or key would make Bazel build other code \
                 than cargo. Not seen: a key spelled with an escape, which tidy does not decode.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "combination-listed",
        kind: RuleKind::Source,
        summary: "Every `impl Combination for T` in the `src` of a crate under `crates/`, \
                  outside test code, is in `crates/solver/src/problem.rs`, whose \
                  `COMBINATIONS` names `T`, so that the reference test of its system \
                  (`crates/solver/tests/<system>_reference.rs`) checks every combination of \
                  the solver against `reference::combinations::TABLE`.",
        detail: "Reads the `impl` blocks of the files under `crates/<crate>/src` at any depth, \
                 but those of a `#[cfg(test)]` module written in the same file or with a \
                 `#[cfg(test)]` of their own; a test module in a file of its own \
                 (`#[cfg(test)] mod tests;`) holds no such attribute, so its file is read and an \
                 `impl` there is reported. It takes as one of `Combination` an `impl` whose \
                 trait path ends in `Combination`, however it is written \
                 (`problem::Combination`). It reads \
                 `COMBINATIONS` as the string literals of the array, or of the reference to an \
                 array, of a top-level constant of that name in `problem.rs` without a \
                 `#[cfg(test)]`, and compares each with the last segment of the `impl`'s type; \
                 a type that is no path is never named, and a generic type is read by its name \
                 alone (`Foo` for `Foo<T>`), which the reference test then refuses. A trait \
                 renamed by `use .. as`, an `impl` that a macro generates and one outside \
                 `crates/`, such as in `apps/`, are not seen. The other direction, an entry of \
                 `COMBINATIONS` with no type or no row, is left to the reference tests, \
                 `crates/solver/tests/<system>_reference.rs`, which fail it.",
        reference: "ADR-0042, point 1",
    },
    Rule {
        identifier: "comment-history",
        kind: RuleKind::Source,
        summary: "No Rust comment names an issue or pull request number (`#<n>`): comments \
                  describe the code as it is.",
        detail: "It reads every `//`, `///` and `//!` comment, not block comments, and matches \
                 each block of one kind on consecutive lines as one text. Code is not read: in \
                 a doc comment, the lines between two ``` lines (a block with an odd number of \
                 them has no fence), and in any comment each code span, which opens at a run of \
                 backticks and closes at the next run of the same length in its paragraph; a \
                 backtick that nothing closes is plain text, so a number after it is reported. \
                 `lints/ui/` is exempt, because its files are compiler test input, and so is a \
                 fixture's virtual-path line. Not reported, and left to review: history \
                 without `#<n>`, such as \"used to\", \"PR 51\" or \"round 14\" of a review, and \
                 a number inside a span that a stray backtick opens and a later one closes, or \
                 that a backslash-escaped backtick opens. Reported though it may be meant as \
                 code: a number in an indented code block or a ~~~ fence.",
        reference: "TIGER_STYLE.md, Comments, docs and commits",
    },
    Rule {
        identifier: "compile-time-path",
        kind: RuleKind::Source,
        summary: "No Rust file compiles in a path of the tree that built it: no `env!` or \
                  `option_env!` of `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_PATH`, \
                  `CARGO_TARGET_TMPDIR` or `CARGO_BIN_EXE_*`, nor of `OUT_DIR` but as data that \
                  `include_str!` or `include_bytes!` reads, and no `include_str!` or \
                  `include_bytes!` of an absolute path. No `include!` at all, whose file the \
                  rules may not read (ADR-20261202-1021, point 6).",
        detail: "Reads the tokens of every Rust file tidy walks, test code included, at any \
                 depth of macro arguments, so `concat!(env!(\"CARGO_MANIFEST_DIR\"), ..)` is \
                 found. It reads a raw macro name (`r#env!`) as the plain one, reports every \
                 `include!` whatever its argument, and otherwise looks at the first argument \
                 when that is a string literal, raw strings included. The walk skips the \
                 root's `.git/`, `target/`, `docs/`, `.claude/`, `.bazel/` and `runs/`, \
                 `lints/target/`, tidy's fixtures (`xtask/fixtures/`), and every nested \
                 checkout, a directory that \
                 holds a `.git` file or directory; any other directory is read, such as a \
                 `docs/` or `target/` module directory. Allowed: variables that hold no path, \
                 such as `CARGO_PKG_NAME`, and `env!(\"OUT_DIR\")` or `option_env!` of it as \
                 an argument of `include_str!` or `include_bytes!`, directly or inside a \
                 `concat!` there, since a build script writes those files for the build that \
                 reads them; anywhere else, `OUT_DIR` is reported, even in an `include!`. Not \
                 seen: a variable name or an absolute path that another macro builds \
                 (`env!(concat!(..))`, `include_str!(concat!(\"/\", ..))`), a Windows path, \
                 `#[path = \"..\"]` on a module, which ADR-20261202-1021 also forbids, \
                 relative or absolute, doc-test code, and any macro whose name is not one of \
                 these five, such as one that wraps `env!`. A user macro named `env` or \
                 `include_str` is read as the built-in.",
        reference: "TIGER_STYLE.md, Tooling",
    },
    Rule {
        identifier: "crate-header",
        kind: RuleKind::Workspace,
        summary: "The root of every crate under `crates/` starts, after its doc comment, with the \
                  inner attributes fixed for its kind: `no_std` outside tests for `base` and \
                  `kernels`, then the lints that only nami crates have, then \
                  `#![doc(test(attr(deny(warnings))))]`.",
        detail: "Reads `crates/<crate>/src/lib.rs` and `main.rs`, and compares the first inner \
                 attributes that are no doc text with the fixed ones, spaces and line breaks \
                 aside, in their order; other attributes may follow. The nami-only lints are \
                 `print_stdout`, `print_stderr`, `std_instead_of_core` and \
                 `std_instead_of_alloc`, which Cargo.toml's lint table cannot set for some crates \
                 alone. The last attribute, which the strict-rust plan adds to those of \
                 ADR-0033, makes a doctest that compiles with a warning fail. \
                 `extern crate alloc` in `base` or `kernels` is the ban `alloc-free-crate`'s to \
                 report. A root that does not parse is reported by `parse` instead.",
        reference: "ADR-0033, point 1",
    },
    Rule {
        identifier: "cross-ref",
        kind: RuleKind::Workspace,
        summary: "Every repository path, section of `docs/TIGER_STYLE.md`, tidy rule and `cargo \
                  xtask` command that a Rust comment, a message or a Markdown file cites exists.",
        detail: "Reads the line comments and doc comments of Rust sources, their string literals \
                 outside attributes, test modules and `tests` directories, and every Markdown \
                 file, but nothing below `docs/research/`, `lints/ui/` or `xtask/fixtures/`. A \
                 citation may wrap within a paragraph or a comment block. A path is a code span \
                 without spaces, with a `/`, whose first part is a file or directory at the root, \
                 read up to a placeholder such as `*` or `<id>`, without a line number or an \
                 anchor; in Markdown also the target of a link. It is in the tree, or below an \
                 `owner_paths` entry of a task that does not pass yet, for a file below `docs/`, \
                 or below a row of `ABSENT_PATHS` in `xtask/src/tidy/docs.rs`, each with its \
                 reason: for any file, paths that a tool makes or an example uses, files of other \
                 repositories, and two files that rules of tidy name although the tree has \
                 neither, the retired `docs/RULES.md` and `xtask/agent-token.sh`; \
                 for files below `docs/` also other paths that are planned or gone, or that a \
                 record names. A section is what follows the \
                 guide's name and a comma or a possessive, in quotes or not, if it starts with a \
                 capital letter: a heading or the bold lead of a paragraph. A rule is the code \
                 span after the words tidy rule, in any case, each code span of the list after the \
                 plural, or the id in the brackets of an error outside string literals, where a \
                 check of the ratchet, an xtask command and a rustc error count too. A file below \
                 `docs/` may also cite a rule that is planned, after the words tidy rule: an \
                 acceptance test of a task that does not pass yet is called `<rule>_rule_fires`, \
                 with `_` for `-`. A command is the word \
                 after `cargo xtask`, wherever it stands. ADR ids are `adr-reference`'s. Not \
                 seen: a rule or a section named in other words, block comments, a path in a \
                 longer code span or outside one, a path \
                 relative to another directory, a file name alone, an item after `::`, a link's \
                 anchor and a link by reference. A file that is not UTF-8 is a finding.",
        reference: "ADR-0033, point 10",
    },
    Rule {
        identifier: "debt-marker",
        kind: RuleKind::Source,
        summary: "No unfinished-work markers in Rust sources; unfinished work is a task.",
        detail: "",
        reference: "TIGER_STYLE.md, Zero technical debt",
    },
    Rule {
        identifier: "default",
        kind: RuleKind::Source,
        summary: "No `Default` derives or impls in nami crates: every field is spelled out.",
        detail: "",
        reference: "TIGER_STYLE.md, External events and control flow",
    },
    Rule {
        identifier: "dependency-override",
        kind: RuleKind::Source,
        summary: "The workspace manifest has no `[patch]` or `[replace]`: no dependency is swapped \
                  for other source code under its own name.",
        detail: "`cargo deny` rejects a git override but not a path override.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "document-suppression",
        kind: RuleKind::Workspace,
        summary: "No document holds a suppression, an `expect(...)` lint suppression or a \
                  cargo-gamma directive.",
        detail: "The documents are the files directly in `docs/design/` and `docs/decisions/`, \
                 and every `.md` file below `docs/`, at any depth. A `.rs` file among them is \
                 counted as `expect-budget` counts a source. Nothing compiles a document, so a \
                 suppression in one suppresses nothing, and `expect-budget`, whose walk skips \
                 `docs/`, does not count it. One violation per document, for the whole \
                 file. Its code is core, in `xtask/src/tidy.rs`, beside the walk over the \
                 documents.",
        reference: "ADR-0006, ADR-20261204-1926",
    },
    Rule {
        identifier: "executable",
        kind: RuleKind::Workspace,
        summary: "Only the scripts that are run directly, which `EXECUTABLES` in \
                  `xtask/src/tidy/executables.rs` lists, have an executable bit.",
        detail: "Reads the mode of every file of the tree walk: every file below the root, \
                 `docs/`, `.claude/` and tidy's fixtures included, but the root's `.git/` \
                 or `.git` file and, unless git tracks the file, nested checkouts and the paths \
                 that the root's `.gitignore` names: `target/`, \
                 `lints/target/`, `.bazel/`, `.claude/worktrees/`, `tools-local/`, `runs/` \
                 and `.bazelrc.local` at the root, and `.DS_Store` anywhere. Any of the three \
                 executable bits counts. Its code is core, in `xtask/src/tidy.rs`, since a \
                 workspace case sets no mode.",
        reference: "TIGER_STYLE.md, Tooling",
    },
    Rule {
        identifier: "expect-budget",
        kind: RuleKind::Workspace,
        summary: "The number of suppressions, `expect(...)` lint suppressions and cargo-gamma \
                  directives, equals the first line of `xtask/expect-budget.txt`.",
        detail: "Counted on tokens, so that `cfg_attr` and macro bodies are included. A \
                 cargo-gamma directive is a path that starts with `gamma`, or `::gamma`, in an \
                 attribute, at any depth, or an attribute of a `//` comment that cargo-gamma \
                 0.8.0 reads as one (ADR-20261204-1926): after code on its line or not, and \
                 with its text stripped as cargo-gamma strips it, of every leading `/`, then \
                 `*`, then `!`, and every trailing `/`, then `*`, it starts with `#[`, then \
                 `gamma::`, `gamma(` or `gamma]` after any spaces. So a `////` comment, as an \
                 editor comments a directive out, and a `//*` comment count. A directive \
                 comment that holds no such attribute, or does not lex, counts once. This \
                 counts every directive that cargo-gamma reads, and a few paths it ignores, \
                 such as `#[cfg(gamma)]` and `gamma::value(..)`. Not read: doc comments, `///` \
                 and `//!`, and block comments, which cargo-gamma does not read either. A \
                 foreign gate (`--policy`) reads the total from the policy directory, raised \
                 by the `gamma` rises that `expect-listed` accepts there.",
        reference: "ADR-0006, ADR-20261204-1926, ADR-20261217-1032",
    },
    Rule {
        identifier: "expect-cites-record",
        kind: RuleKind::Source,
        summary: "The `reason` of every `#[expect]` cites an ADR or an issue (`#<n>`).",
        detail: "Reads the `expect(...)`s that `expect-budget` counts, `cfg_attr` and macro bodies \
                 included, and asks each for `reason = ` and a string that holds `ADR-` or `#` \
                 before a digit; one without a reason cites nothing. `adr-reference` checks that \
                 the ADR exists. Whether an issue exists, or the record allows the suppression, \
                 is left to review. A cargo-gamma directive needs a reason (`gamma-reason`) but \
                 no record.",
        reference: "ADR-0033, point 9",
    },
    Rule {
        identifier: "expect-listed",
        kind: RuleKind::Workspace,
        summary: "Each file's suppressions of each kind equal a row of \
                  `xtask/expect-budget.txt`, `<path> <kind> <count>`, below its total.",
        detail: "Counts what `expect-budget` counts, by file and kind. An `expect(..)`'s kind \
                 is the lints it names, written without spaces and joined by `,`, such as \
                 `clippy::min_ident_chars` or `dead_code,unused`, or `expect` if it names \
                 none; a cargo-gamma directive's is `gamma`. A suppression that no row lists \
                 is reported at its own file and line. On the budget file, at the row's line: \
                 a count above or below its row, a row whose file and kind hold none, a line \
                 that is no row, and a row that repeats another, of which the first is read. \
                 So a suppression that takes the place \
                 of another, in another file or of another lint, keeps the total but fails \
                 here. Two of one file and kind are one row, so a swap between two places of \
                 the same lint in the same file is not seen. A foreign gate (`--policy`) reads \
                 the rows from the policy directory, the base, and accepts a `gamma` row above \
                 the base's, or a new one, only if its rise equals the reasoned directives that \
                 the file holds beyond those of the same file in the base, and the tree's own \
                 row is at its count; a refusal names that gain.",
        reference: "ADR-0006, ADR-20261204-1926, ADR-20261217-1032",
    },
    Rule {
        identifier: "gamma-reason",
        kind: RuleKind::Source,
        summary: "Each cargo-gamma directive carries a reason, `reason = \"...\"`.",
        detail: "Reads the directives that `expect-budget` counts, in attributes and in `//` \
                 comments, and asks the arguments of each for `reason = ` and a string at \
                 their top level, plain or raw, that holds more than spaces. A directive \
                 without arguments has none, and so has a directive comment that holds no \
                 attribute or does not lex.",
        reference: "ADR-20261204-1926",
    },
    Rule {
        identifier: "gamma-variable",
        kind: RuleKind::Source,
        summary: "No Rust source names cargo-gamma's environment variables for the live \
                  mutant and the mutants it reaches, `ACTIVE_VAR` and `REACH_VAR` of \
                  cargo-gamma-rt, which `GAMMA_VARIABLES` in `xtask/src/tidy/workspace.rs` \
                  spells.",
        detail: "Reads every string literal and identifier, at any depth and in macro bodies, \
                 and reports one that contains either name. A test that read them could tell \
                 each mutant from the baseline and fail on every one, so that each looks \
                 killed. Not read: comments, doc comments included, whose text is an \
                 attribute `#[doc = \"..\"]`, so a document may name them, and the value of \
                 `GAMMA_VARIABLES` in `xtask/src/tidy/workspace.rs`, which spells the names \
                 for this rule; the rest of that file is read. Not seen, and only written on \
                 purpose: a name built at run time from parts, with `concat!` or `format!`, \
                 a name spelled with an escape, such as `\\x5f` for `_`, and a filter over \
                 `env::vars()` by a prefix. Not read either: a doctest, whose code is the text \
                 of a doc comment.",
        reference: "ADR-20261204-1926",
    },
    Rule {
        identifier: "glossary",
        kind: RuleKind::Source,
        summary: "`docs/glossary.md` has one entry per term, each with a definition, in \
                  alphabetical order.",
        detail: "An entry is a line `## <term>`, and its definition is the text down to the next \
                 one. Terms are compared in lower case, character by character, and a glossary \
                 without an entry is reported. That the file exists is `cross-ref`'s to check, \
                 since the style guide cites it. Not seen: one term in two forms, such as a \
                 singular and a plural, and a term under a heading of another level. A line \
                 `## ...` in a code block counts as an entry. Not checked: that a definition \
                 is right, and that the code and the documents use a word in its one meaning, \
                 which is left to review.",
        reference: "TIGER_STYLE.md, Naming",
    },
    Rule {
        identifier: "kernel-indirection",
        kind: RuleKind::Source,
        summary: "No `dyn` trait objects and no function pointers outside `xtask`.",
        detail: "Every Rust file that tidy walks is covered, except below `xtask/` (build \
                 tooling) and `lints/ui/` (the lints' test programs), and `#[cfg(test)]` \
                 modules. Macro tokens count too: a `dyn`, an `fn` followed by `(`, and an `fn` \
                 followed by a `$` metavariable that is neither a function item's name nor a \
                 matcher's fragment. A row of the exception table `INDIRECTION_EXCEPTIONS` \
                 excuses the top-level functions of one name in one file whose `#[cfg]` \
                 predicates it lists, and each listed variant must hold an indirection; any \
                 other count is reported (ADR-20261217-0625). The id still \
                 says `kernel`, because the required `ratchet` check names rules by id \
                 (ADR-0022).",
        reference: "ADR-20261204-1111",
    },
    Rule {
        identifier: "kernel-shape",
        kind: RuleKind::Source,
        summary: "In `crates/kernels` outside tests, functions follow the template of \
                  `crates/kernels/src/update.rs`: a public function with a loop takes no \
                  `self` and asserts on each argument before its first loop, and a function \
                  with a float output (`&mut [f64]`, `&mut [f64; N]` or such arrays nested) \
                  asserts `all_finite` on it after its last loop.",
        detail: "Public means any visibility written out, so a method of a trait or of an `impl \
                 Trait for` block, which has none, gets only the backstop check. A loop is a \
                 `for`, `while` or `loop`, a method or path call of `for_each` or `try_for_each`, \
                 or a method or path call of a slice's mutable iteration (`iter_mut`, \
                 `chunks_mut`, `chunks_exact_mut`, `rchunks_mut`, `rchunks_exact_mut`, and \
                 `into_iter`, which on `&mut [f64]` yields each item mutably), which writes every \
                 item whatever adaptor consumes it, anywhere in a top-level statement of the body, \
                 closures and other macros' tokens included; an iteration that only reads, such as \
                 `fold` or `sum` over `iter`, and a loop-free write such as `fill` or \
                 `copy_from_slice`, is not one, so a public function without a loop may take \
                 `self` and needs no argument assertions. An argument is asserted when an \
                 `assert!`, `assert_eq!` or `assert_ne!` in a statement before the first loop \
                 names it in its condition, the tokens before its first top-level comma (its \
                 second for the two-operand forms), and not after a single `.` or after `::`: a \
                 field, a method, a path's later segment such as `Self::dt` or a format argument \
                 of the same name does not count, a range's bound after `..` does, and a name that \
                 the condition binds itself, as a closure's parameter or in a `let`, `match` arm \
                 or `matches!` pattern, and every name in a `match` arm's guard or after a block \
                 in an arm's body up to the next `=>`, bound there or not, counts nowhere in it; \
                 the `debug_` forms are not credited. A float output is a mutable reference to a \
                 slice or an array of `f64`, nested, read through the type aliases that the file \
                 declares outside function bodies and test modules, eight slices, arrays and \
                 aliases deep at most. An alias is found by its path from the module that names \
                 it, as Rust does, through child modules, `self::`, `super::` and the file's own \
                 `use` items, named, renamed or glob, of the alias or of a module on its path, \
                 with `crate::` read as the file's root, and a generic alias's type parameters \
                 stand for the types that the path gives; a path declared twice, as under two \
                 `cfg`s, is reported, so that no output depends on the order of the declarations. \
                 Its backstop is one of those assertions that calls `all_finite` with the output's \
                 name in its arguments, in a statement after the last loop, or anywhere in a body \
                 without a loop. Known limits: a helper that asserts on the caller's behalf is not \
                 credited; an assertion inside another macro's arguments, and a function that a \
                 `macro_rules!` body defines, are not seen; an iteration that writes the output \
                 another way, such as a closure that writes `field[CellIndex]` over a range of \
                 indices, is no loop; a type alias declared in another file is not resolved, \
                 because the rule reads one file, and it does not know the file's place in the \
                 crate, so outside a crate's root file a `crate::` path is read from the file's \
                 root, which can name another alias of the same name; a type parameter's default \
                 is not read; a parameter bound by a pattern other than a plain name, such as \
                 `(dt, dx): (f64, f64)`, is not checked; a path that `use` items lead to is \
                 followed only while it is no longer than the path written or than a name in the \
                 file's deepest module, so a path through a re-export that comes back to an alias \
                 that way is not resolved. The search expands at most 256 paths, each once, the \
                 path written included; a search that needs more fails tidy with a panic. Only \
                 `crates/kernels` is read, because the template is that of its kernels (ADR-0033 \
                 names `crates/kernels/src/update.rs`).",
        reference: "TIGER_STYLE.md, Numerical code",
    },
    Rule {
        identifier: "magic-tolerance",
        kind: RuleKind::Source,
        summary: "In nami crates outside tests, a float literal in (0, 1e-6] appears only in the \
                  initialiser of a `const` item that has a doc comment.",
        detail: "",
        reference: "TIGER_STYLE.md, Floating point",
    },
    Rule {
        identifier: "markdown-title",
        kind: RuleKind::Source,
        summary: "A Markdown document has exactly one H1, on its first line.",
        detail: "Reads the `.md` files below `docs/` and at the root but `CLAUDE.md`, which only \
                 includes `AGENTS.md`. A file that starts with YAML frontmatter is exempt. The \
                 title is `# <title>`, without indentation. A further H1 is seen as `# <heading>`, \
                 indented up to three spaces, or as a line underlined with `=`. Lines in fenced \
                 code blocks are not read. A line `# ...` in an HTML comment counts as an H1, and \
                 so does a line of `=` right after a list item or a block quote. A first line \
                 `<!-- path: .. -->`, as a fixture has, may precede the title. Not seen: an HTML \
                 `<h1>`, a heading on a list item's first line or in a block quote, and a code \
                 fence that opens on a list item's first line, whose closing fence then counts \
                 as an opening one.",
        reference: "ADR-0033",
    },
    Rule {
        identifier: "orphan-module",
        kind: RuleKind::Workspace,
        summary: "Every `.rs` file below `crates/` and `apps/` lies in a Cargo package and is a \
                  crate root that Cargo finds, or is reached from one through `mod` items.",
        detail: "A package is a directory of the tree walk whose `Cargo.toml` has a `[package]` \
                 table, read as the manifest rules read a header (spaces, quotes, a trailing \
                 comment); the walk is `executable`'s. The roots are `build.rs`, `src/lib.rs`, \
                 `src/main.rs`, and the `.rs` files and `*/main.rs` of `src/bin/`, `tests/`, \
                 `benches/` and `examples/`. Every `mod name;` is followed, gated by `cfg` or \
                 not, to `name.rs` or `name/mod.rs` in the directory its file owns, through \
                 inline modules too. A crate root and a `mod.rs` own their directory, any other \
                 `a.rs` owns `a/`. Not followed: `#[path]`, which ADR-20261202-1021 forbids, so \
                 the file it names is reported; a `mod` inside a function or written by a \
                 macro; a root that a manifest names with `path`. The tools' files are not read \
                 (ADR-20261223-0701).",
        reference: "ADR-20261202-1021",
    },
    Rule {
        identifier: "parse",
        kind: RuleKind::Source,
        summary: "Every Rust source file parses.",
        detail: "",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "plan-files",
        kind: RuleKind::Workspace,
        summary: "Every plan directory under `docs/exec-plans/` holds both `plan.md` and \
                  `tasks.json`.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "plan-section",
        kind: RuleKind::Workspace,
        summary: "Every task has a `### <id>` section in its plan's `plan.md`.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "plan-stage",
        kind: RuleKind::Workspace,
        summary: "A plan under `completed/` has no unfinished task.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "review-ratchet",
        kind: RuleKind::Source,
        summary: "The style guide has at most as many `[review]` tags as the rule allows.",
        detail: "Counts `[review]`, in backticks, in `docs/TIGER_STYLE.md` from its first `## ` \
                 heading on, as the section on the rules left to review does. The number allowed \
                 is `limit` in `review_ratchet` in `xtask/src/tidy/docs.rs`. The firing fixture \
                 holds one tag more, which a test checks, so the ratchet reports a raise as a \
                 loosening. A pull request that gives a reviewed rule a mechanism lowers the \
                 limit, and removes as many tags from that fixture. Not seen: a limit above the \
                 count, a rule without any tag, and a `[review]` tag that replaces another.",
        reference: "ADR-0033",
    },
    Rule {
        identifier: "rules-doc",
        kind: RuleKind::Workspace,
        summary: "Nothing is committed at `docs/RULES.md`: `cargo xtask rules` prints the rules \
                  document.",
        detail: "Sees a file, a directory or a link at that path. A copy committed under \
                 another name is not seen.",
        reference: "ADR-20261201-1517",
    },
    Rule {
        identifier: "runtime-dependency",
        kind: RuleKind::Source,
        summary: "Runtime and build dependencies of nami crates are `libm` and workspace crates \
                  only, and none is renamed with `package = \"...\"`; no dev-dependency is a \
                  tooling crate or an app.",
        detail: "A tooling crate is one of cargo-deny's allow-list other than `libm`, or one of \
                 xtask's own packages; a test keeps the table in step with `deny.toml`. An app \
                 is the package of a directory under `apps/` that holds a `Cargo.toml`, which \
                 no nami crate depends on (ADR-20261201-2115, point 1): `deny.toml`'s check \
                 excludes the apps, so an app's own dependencies would reach a nami crate under \
                 only `apps/deny.toml`. Other dev-dependencies are left to `deny.toml`'s \
                 allow-list. A dependency table written as a \
                 dotted key, `dependencies.serde = \"1\"`, is read like one under its own \
                 header. A whole dependency table written as an inline table, \
                 `dependencies = { .. }`, alone or inside a larger inline table at any depth, \
                 is reported: tidy does not read it. Known limits: an escaped quote in a basic \
                 string key, `\"a\\\"b\"`, ends the string early, so the line is misread or not \
                 read at all, and a multi-line string written on \
                 one line inside an inline table, `\"\"\"..\"\"\"`, that holds a lone quote is \
                 misread, with the keys after it.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "snapshot-draft",
        kind: RuleKind::Source,
        summary: "No unreviewed insta snapshots (`*.snap.new`).",
        detail: "",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "target-cfg",
        kind: RuleKind::Source,
        summary: "Under `crates/`, no platform condition (`target_*`, `unix`, `windows`) in a \
                  `cfg` attribute, a `cfg_attr`, `cfg!` or `cfg_select!`, outside \
                  `crates/kernels/src/math.rs`; `crates/solver/src/build_fields.rs` may write \
                  `target_feature` in a `cfg!` entry of its `FEATURES` table.",
        detail: "Results must not depend on the platform (ADR-0005), so \
                 `crates/kernels/src/math.rs` is the one place where platform differences may be \
                 handled. It covers `crates/` and leaves `apps/`, `xtask/` and `lints/` alone, \
                 since a tool's output is not a nami result. `crates/solver/src/build_fields.rs` \
                 may write `target_feature` in a `cfg!(..)` that is an entry of its `FEATURES` \
                 table, a `(\"name\", cfg!(..))` element of the array `[..]` that initialises the \
                 `const FEATURES` at the top level of the file, because that table records the \
                 build's target features: the only use of the recorded values selects the names \
                 that `cpu_flags` in a checkpoint's index lists, which writes metadata and changes \
                 no result. \
                 Any other platform name there is reported, and so is a `cfg!` anywhere else, such \
                 as in another array or a `vec!`, in `if cfg!(target_feature = \"fma\")` or in a \
                 call's argument. A const generic parameter named `FEATURES`, with attributes or \
                 without, is not the table. Not seen there: a branch on a value that the table \
                 recorded. The rule matches tokens, so a construct built to imitate the `FEATURES` \
                 table may pass; such a construct is evasion, which review covers \
                 (ADR-20261202-1638), not this rule. The `crates/` scope and this exemption depart \
                 from ADR-0033, point 10, which names `kernels::math` alone; ADR-20261206-0045 \
                 amends it. A name that starts with `target_`, or is `unix` or `windows`, is \
                 reported anywhere inside the parentheses of a `cfg(..)` or `cfg_attr(..)` that \
                 starts a token sequence or follows a comma, as in an attribute, of a `cfg!(..)`, \
                 and in the condition of each arm of a `cfg_select!`, macro bodies included. A \
                 function named \
                 `cfg` called with an argument named so is a false positive. Not seen: a \
                 manifest's `[target.'cfg(..)']` tables, a build script's `CARGO_CFG_TARGET_*` \
                 variables, branches at run time on `std::env::consts` or \
                 `is_*_feature_detected!`, a function compiled with `#[target_feature(enable = \
                 ..)]`, calls into `core::arch` or `std::arch`, and the code in doc \
                 comments.",
        reference: "ADR-20261206-0045",
    },
    Rule {
        identifier: "task-graph",
        kind: RuleKind::Workspace,
        summary: "Task ids are unique, every dependency exists, no task passes before its \
                  dependencies, and the dependencies form no cycle.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "task-owner-paths",
        kind: RuleKind::Workspace,
        summary: "Two unfinished tasks that can run at the same time own no common path.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "tasks-json",
        kind: RuleKind::Workspace,
        summary: "Every `tasks.json` is valid JSON with one `tasks` array, and every task has \
                  exactly the six fields of the schema.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "test-goal",
        kind: RuleKind::Source,
        summary: "In `crates/` and `apps/`, every test starts with a comment that states its \
                  goal.",
        detail: "",
        reference: "TIGER_STYLE.md, Comments, docs and commits",
    },
    Rule {
        identifier: "tier-tag",
        kind: RuleKind::Workspace,
        summary: "Every test below a `tests/` directory of `crates/reference`, and every test of a \
                  `crates/solver/tests/*_reference.rs`, names its reference tier in its goal \
                  comment.",
        detail: "The tier is one of `invariants tier`, `symmetry tier`, `determinism tier`, \
                 `convergence tier`, `exact-solution tier` and `regression tier`, anywhere in the \
                 run of `//` lines above the test's attributes, across a line break too. In the \
                 solver's files, a test that compares no result of a scheme with a reference says \
                 `no tier` instead, with the reason. A test without a goal comment is reported by \
                 `test-goal` alone. Not seen: a test marked by anything but a line `#[test]`, and \
                 a test elsewhere, such as in `crates/reference/src/`, where most tests are of \
                 the checks and the solutions themselves. Not checked: that the tier, or \
                 `no tier`, is right.",
        reference: "ADR-0007",
    },
    Rule {
        identifier: "unbounded-loop",
        kind: RuleKind::Source,
        summary: "In `crates/` and `apps/`, no `loop`, no `while`, and no `for` over a range \
                  without an end or an endless `core::iter` source: every loop has a fixed \
                  upper bound.",
        detail: "Every `loop` and `while` is reported. A `for` is reported when its iterable, \
                 under parentheses, references and any adaptor, starts from a range without an \
                 end (`start..`), from `cycle()` (also as `Iterator::cycle`), or from `repeat`, \
                 `repeat_with`, `from_fn` or `successors` called by a bare name or through a path \
                 that ends in `iter::`, and no `take` follows that source. A `zip` is endless only \
                 if both sides are, a `chain` if either side is. A bare `from_fn` imported from \
                 elsewhere, such as `core::array::from_fn`, is reported too: call it by a \
                 qualified path. An iterable that takes 256 steps or more to walk, counting each \
                 expression and each combine, is reported. Not \
                 seen, and for review: any other iterator that never ends, such as a custom one, \
                 one held in a variable, or one returned by a function.",
        reference: "TIGER_STYLE.md, Put a limit on everything",
    },
    Rule {
        identifier: "unbounded-parse",
        kind: RuleKind::Source,
        summary: "`xtask` parses a whole file only through the functions of \
                  `tidy::nesting`, which bound how deep the file nests before `syn` reads it \
                  by recursion.",
        detail: "Reports, in files under `xtask/` outside test code, the paths `syn::parse_file`, \
                 and `syn::parse_str`, `syn::parse2` or `syn::parse` unless their first generic \
                 argument names a type other than `File`: with `::<syn::File>`, or with the type \
                 left to inference, without a generic argument, with `::<_>` or with a \
                 `macro_rules!` fragment such as `::<$t>`, each may parse a whole file. Also \
                 reports a path that ends in `File::parse`, as in \
                 `Parser::parse_str(syn::File::parse, text)`, a qualified path \
                 `<syn::File>::parse` or `<syn::File as Parse>::parse`, and a method \
                 `parse::<syn::File>()`, the type ending in `File` or a fragment. Also reports an \
                 untyped parse, a method `parse` without a turbofish or with `::<_>`, or \
                 `Parse::parse` or `<_ as Parse>::parse`, where `File` may be its type: in the \
                 value of a `let` whose type mentions `File`, as in `let file: syn::File = \
                 input.parse()?;`, or in the body of a function or closure whose return type \
                 mentions `File`, outside the closures, items and `let`s annotated with a whole \
                 type, no `_` in it, inside, and in a macro's arguments there, where every untyped \
                 `.parse` is read, closures and `let`s included. Reads a macro's arguments too: \
                 the paths that start at `syn`, or at a `File` that no `::` precedes, and its \
                 methods, qualified paths, `let`s and functions. Also reports a `use` of \
                 `syn::parse_file`, `syn::parse_str` or `syn::parse2`, alone, in a group or \
                 renamed, and of `syn::*`, and a rename of `syn::File`, by `use syn::File as ..` \
                 or by a `type` alias of a type that mentions `File`, as `syn::Result<syn::File>` \
                 does. In a type that mentions `File`, of a `let`, a return type or an alias, a \
                 `File` that `std` qualifies, as in `std::fs::File`, is not `syn`'s. Only \
                 `tidy/nesting.rs`, the bound itself, may: the ratchet's spanned parse and tidy's \
                 reading of a macro's tokens go through its functions. Not seen, and for review: a \
                 parse through `syn` under another name, an untyped parse whose type comes from \
                 elsewhere, such as a struct's field, a function's argument or a later assignment, \
                 `let file: syn::File; file = input.parse()?;`, a closure with a return type in a \
                 macro's arguments, a `type` alias or a `use … as` rename in a macro's arguments, \
                 the method written as a path, as in `ParseBuffer::parse(input)`, a renamed \
                 `Parse`, `syn::parse::Parser` with a parser other than `File::parse` that reads a \
                 file, such as a closure, or an import from a group inside a group, as in `use \
                 syn::{{parse_file}};`.",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "unsafe",
        kind: RuleKind::Source,
        summary: "`unsafe` appears only in `crates/alloc-guard`.",
        detail: "",
        reference: "ADR-0014",
    },
    Rule {
        identifier: "usize",
        kind: RuleKind::Source,
        summary: "In nami crates, `usize` appears in function signatures, fields, public constants \
                  and statics, and type aliases only in `base::index`.",
        detail: "Trait impls and const generics are exempt.",
        reference: "ADR-0002",
    },
    Rule {
        identifier: "vec-field",
        kind: RuleKind::Source,
        summary: "No `Vec` anywhere inside a field type in nami crates: fixed-size storage is \
                  `Box<[T]>`.",
        detail: "",
        reference: "ADR-0003",
    },
    Rule {
        identifier: "workflow-key-job",
        kind: RuleKind::Source,
        summary: "A job in `.github/workflows/` that names a secret other than `GITHUB_TOKEN` \
                  holds an app's key, and keeps it from a PR's code: it names an \
                  `environment:`, runs only on `workflow_run`, `schedule` or a `push` to \
                  `main`, reads no PR head, names its one secret in one step's `env:`, sets \
                  `NAMI_AGENT_PERMISSIONS` unless that secret is the review model's \
                  `CLAUDE_CODE_OAUTH_TOKEN`, and restores no cache. With the CI app's key, the \
                  step that mints the token runs one allowed `cargo xtask` command, and \
                  besides it only the mint, `rm`, `echo`, `export` of the token and a `trap` \
                  that deletes the key's file.",
        detail: "Reads `.yml` and `.yaml` files directly in `.github/workflows/` by \
                 indentation, without a YAML parser: the top-level keys, the jobs under \
                 `jobs:`, each job's keys, the `- ` items of its `steps:` and each step's keys. \
                 Blank lines and comments are skipped: a comment starts at a `#` after white \
                 space outside a quoted scalar (where a backslash or a doubled `'` escapes a \
                 quote), and a literal or folded block scalar (as under `run:` or `if: >-`) is \
                 read whole, `#` lines included. One pair of quotes comes off a key or value. \
                 A secret is `secrets.<NAME>`, in any case; `secrets` as an operand in an \
                 expression, such as `toJSON(secrets)` or `secrets[..]`, or the key \
                 `secrets:` at the start of a line, such as `secrets: inherit`, is reported as \
                 unreadable, and a secret outside every job and outside `on:` (where \
                 `workflow_call` declares its secrets) is reported. A job that names a secret \
                 is reported when: it has no `environment:` key; the workflow has a trigger \
                 other than `workflow_run`, `schedule` and a `push:` whose `branches:` is only \
                 `main` (with `paths:` or `paths-ignore:` at most; so `workflow_dispatch` and \
                 `workflow_call` are such triggers), and the job's `if:` lacks a top-level \
                 `&&` term `github.event_name == 'workflow_run'` or `.. == 'schedule'`, or \
                 has a top-level or-operator; no line of the job sets \
                 `NAMI_AGENT_PERMISSIONS:`, `\"NAMI_AGENT_PERMISSIONS\":` or \
                 `NAMI_AGENT_PERMISSIONS=`, unless every secret it names is \
                 `CLAUDE_CODE_OAUTH_TOKEN`, in any case (ADR-20261205-0519); a line reads, in \
                 any case and with an index read as a field (white space inside a `[` that a \
                 `]` closes on the line dropped, `['name']`, `[''name'']` and `[\"name\"]` \
                 read as `.name`) and white space around a `.` in a `${{ }}` expression \
                 dropped (so `github .event` is `github.event`), \
                 `github.event.pull_request.head`, `github.head_ref`, \
                 `$GITHUB_HEAD_REF`, the whole `github` context in a `${{ }}` expression \
                 outside a quoted literal, where each `'` opens or closes one (so `''` is an \
                 empty literal or a quote inside one), as in `toJSON(github)` or a computed \
                 index, the \
                 whole `github.event` or \
                 `$GITHUB_EVENT_PATH`, the whole `github.event.workflow_run` or any of its \
                 fields but `conclusion`, `event`, `id`, `name`, `path`, `run_attempt`, \
                 `run_number`, `status` and `workflow_id`, a `pull/<number>` ref, or \
                 `gh pr checkout`; a secret is named other than in a step's `env:`, in a second \
                 step, or beside a second secret, or is the agents' key (`NAMI_AGENT*`); \
                 `steps:` or a step is a flow collection; a step `uses:` \
                 `./.github/actions/setup` or an action whose name contains `cache`, in any \
                 case, or has a `cache:` key other than `cache: false`; an `actions/checkout` \
                 step has a `ref:` or `repository:` key, in any case. A job that names \
                 `NAMI_CI_PRIVATE_KEY` must have a step whose `run:` names `agent-token`, in \
                 any spelling (`target/debug/agent-token`, `cargo run -p agent-token`), other \
                 than a lone `cargo build`, and each such step sets `NAMI_AGENT_APP: ci` and \
                 `NAMI_AGENT_PERMISSIONS` in \
                 its block `env:`; runs exactly one cargo command, a `cargo xtask` command that \
                 with those permissions is on the allow-list (`queue failed` with issues write, \
                 ADR-20261205-1116), named once among the step's words, and with `xtask` as \
                 the second word of every `cargo` program, also inside `$(..)` and \
                 backticks, whose `cargo xtask` commands are the allowed one alone, so that a \
                 `cargo xtask` in an `echo`'s words or in another cargo program's arguments \
                 does not make that program allowed; runs no program \
                 but the mint (`target/debug/agent-token`, \
                 or `xtask/agent-token.sh`, a path that no file has, ADR-20261206-1451 point 5), \
                 `rm`, `export`, `trap` and `echo`, and no word `gh`, \
                 `curl` or `wget` after a separator or `/`; has no redirect; has no backtick, \
                 not even in a quote or a comment (write `$(..)`); has a `trap` only \
                 as `trap 'rm -f <file>' <SIGNALS>`, with no `$(`, backtick or separator in \
                 the action; exports only the variable that the mint is assigned to; and \
                 leaves no quote or `${..}` open at its end; and has no `'` inside a `${..}` \
                 within double quotes, also where those open inside another `${..}` (a `$(..)` \
                 starts unquoted). A \
                 `trap` or `export` is checked at every command start, with its first word \
                 read without quotes and backslashes (so `\"trap\"` is a `trap`): the whole \
                 script is cut at a line break, `;`, a pipe, `&`, `(`, `)`, `$(` and backticks \
                 outside quotes, and at `$(` inside double quotes; \
                 the `${` and `}` of an expansion cut nothing, and a `(` inside one opens \
                 nothing; a backslash \
                 outside single quotes escapes the next character (inside an ANSI-C `$'..'` \
                 too), and with a line break after it both are dropped; a `#` starts a \
                 comment up to the line break only at the start of a line or after white \
                 space, `;`, a pipe, `&`, `(` or a subshell's `)` that is neither quoted nor \
                 escaped, or after a \
                 line continuation where it could at the backslash (as in bash, `$(a)#`, \
                 `\\ #` and `${x:-a #}` are words), and leading assignments are \
                 skipped. A \
                 program is the first word of a shell command: at the start of a line that \
                 no `\\` joins to the one above, \
                 after a separator (glued to a word or not) or after assignments, and inside \
                 `$(..)` and backticks; \
                 separators inside quotes count too. Not seen: whether the environment is \
                 named after the app (rule 1); whether the job's `if:` also checks the \
                 triggering workflow's path (rule 4); whether the key's step does nothing else \
                 and a last step deletes the key's file (rule 3); a setup action that caches \
                 by default without a `cache:` input; a local action or script that restores \
                 a cache or checks out a PR; and the reviewer app's commands, which no \
                 allow-list narrows; and a whole-`github` read in an `if:` written without \
                 `${{ }}`, which yields only a boolean. Known limits: a word after a leading \
                 `$( )`, as in `$(echo) cargo run`, is read as an argument, not a program. A \
                 first word built from an expansion, as in `$a trap ..` or `${x:- export X}`, \
                 is not read as a `trap` or `export`, though as no allowed program it is \
                 still reported. A contrived nesting of quotes and expansions that hides a \
                 `trap` or `export` from the token step's reader is an accepted limit; a miss \
                 in a form that a workflow author would plausibly write is not \
                 (ADR-20261217-0752, point 3). A \
                 `''` \
                 inside a single-quoted YAML scalar is read as two quotes, so \
                 `'${{ x == ''github'' }}'` is reported, though `github` there is text.",
        reference: "ADR-0023",
    },
];

/// Which files a ban applies to, before its `allowed` list is consulted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BanScope {
    /// Every Rust source file that tidy walks, tooling included.
    Everywhere,
    /// Only nami's own crates under `crates/`.
    NamiCrates,
}

impl BanScope {
    /// True if a ban with this scope applies to a file in `scope`.
    #[must_use]
    pub fn includes(self, scope: Scope) -> bool {
        self == Self::Everywhere || scope.is_nami()
    }
}

/// A ban on every path that starts with one segment: `libm::sqrt(x)`, `use libm::sqrt;`, a type
/// `libm::Foo`. It also applies inside macro invocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathBan {
    /// Rule identifier, as for [`Rule::identifier`].
    pub identifier: &'static str,
    /// The banned leading path segment.
    pub segment: &'static str,
    /// Files or directories, relative to the root, where the path is allowed.
    pub allowed: &'static [&'static str],
    /// Which files the ban applies to.
    pub scope: BanScope,
    /// The violation message: what is wrong, how to fix it, and where the reason is.
    pub message: &'static str,
}

/// A ban on invoking macros by name. It also applies inside other macro invocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacroBan {
    /// Rule identifier, as for [`Rule::identifier`].
    pub identifier: &'static str,
    /// The banned macro names, without the `!`.
    pub names: &'static [&'static str],
    /// Files or directories, relative to the root, where the macros are allowed.
    pub allowed: &'static [&'static str],
    /// Which files the ban applies to.
    pub scope: BanScope,
    /// The violation message: what is wrong, how to fix it, and where the reason is.
    pub message: &'static str,
}

/// Banned leading path segments. Keep the rows sorted by id.
pub const PATH_BANS: &[PathBan] = &[
    // Known limits of `alloc-free-crate`, which checks only the leading segment of a path:
    // - it misses `extern crate alloc;` written out by a macro, whose tokens hold `alloc` with no
    //   `::` after it, and the raw identifier `r#alloc`; both need a deliberate act;
    // - it flags `alloc::Layout` after `use core::alloc;`, though that path is into `core`:
    //   stricter than the rule, so write `core::alloc::Layout` in full instead.
    PathBan {
        identifier: "alloc-free-crate",
        segment: "alloc",
        allowed: &["crates/alloc-guard", "crates/mesh", "crates/reference", "crates/solver"],
        scope: BanScope::NamiCrates,
        message: "`alloc` in a crate under `crates/` that is not in this ban's `allowed`. In \
                  `kernels` or `base`, which are `no_std` without `alloc` so that the kernels \
                  never allocate, take a slice or a fixed-size array from the caller, and \
                  allocate in `Solver::init`. In a `std` crate that may allocate, such as `ndf`, \
                  write the `std::` path instead: such a crate, a new one too, may stay out of \
                  `allowed` (ADR-0003, point 1; the crate doc of `base`)",
    },
    PathBan {
        identifier: "direct-libm",
        segment: "libm",
        allowed: &["crates/kernels/src/math.rs"],
        scope: BanScope::Everywhere,
        message: "direct use of `libm`; call a wrapper in `kernels::math`, or add one there: the \
                  wrapper asserts the domain, so an invalid argument fails loudly (ADR-0005)",
    },
];

/// Banned macros. Keep the rows sorted by id.
pub const MACRO_BANS: &[MacroBan] = &[
    MacroBan {
        identifier: "debug-assert-placement",
        names: &["debug_assert", "debug_assert_eq", "debug_assert_ne"],
        allowed: &["crates/kernels"],
        scope: BanScope::Everywhere,
        message: "`debug_assert!` outside `kernels`; use `assert!`. `debug_assert!` is only for \
                  per-cell checks inside hot loops in `kernels` (ADR-0004)",
    },
    MacroBan {
        identifier: "declarative-macro",
        names: &["macro_rules"],
        allowed: &[],
        scope: BanScope::NamiCrates,
        message: "`macro_rules!` in a nami crate; write a function, a generic or a trait \
                  instead: a declarative macro hides control flow and data flow from the reader \
                  and from tidy (ADR-0033)",
    },
];

/// A ban on an identifier anywhere in a path or a type: `Rc` in `Rc::new`, `std::rc::Rc<T>`
/// and `use std::rc::Rc;`. It also applies inside macro invocations, to every identifier there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameBan {
    /// Rule identifier, as for [`Rule::identifier`].
    pub identifier: &'static str,
    /// The banned identifiers.
    pub names: &'static [&'static str],
    /// Files or directories, relative to the root, where the identifiers are allowed.
    pub allowed: &'static [&'static str],
    /// Which files the ban applies to.
    pub scope: BanScope,
    /// The violation message: what is wrong, how to fix it, and where the reason is.
    pub message: &'static str,
}

/// Banned identifiers. Keep the rows sorted by id.
pub const NAME_BANS: &[NameBan] = &[
    NameBan {
        identifier: "shared-state-cell",
        names: &["Cell"],
        allowed: &["crates/alloc-guard"],
        scope: BanScope::NamiCrates,
        message: "`Cell` in a nami crate; give the value one owner and pass `&mut` to the code \
                  that changes it: shared mutable state hides data flow from the reader \
                  (ADR-0033)",
    },
    NameBan {
        identifier: "shared-state-type",
        names: &["Arc", "LazyLock", "Mutex", "OnceLock", "Rc", "RefCell", "RwLock"],
        allowed: &[],
        scope: BanScope::NamiCrates,
        message: "`Rc`, `Arc`, `RefCell`, `Mutex`, `RwLock`, `OnceLock` or `LazyLock` in a nami \
                  crate; give the value one owner and pass `&` or `&mut`: shared ownership and \
                  shared mutable state hide data flow from the reader (ADR-0033)",
    },
];

/// A mechanism that the documents promise and nobody has built yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Planned {
    /// Identifier used in `[planned:<id>]` tags and as the id of the task that will build it.
    pub identifier: &'static str,
    /// The intended mechanism: `tidy`, `dylint`, `test`, `ci`, `codeowners` or `docs`.
    pub mechanism: &'static str,
    /// One line that says what the mechanism will check.
    pub description: &'static str,
    /// Where the promise is written down: an ADR or a `TIGER_STYLE.md` section.
    pub reference: &'static str,
}

/// One row of [`PLANNED`], with its fields in order, so that the table reads as rows.
const fn planned(
    identifier: &'static str,
    mechanism: &'static str,
    description: &'static str,
    reference: &'static str,
) -> Planned {
    Planned { identifier, mechanism, description, reference }
}

/// Mechanisms that are promised but not built. Keep the rows sorted by id. When one is built,
/// delete its row, retag the style guide and move its task to `docs/exec-plans/completed/`.
pub const PLANNED: &[Planned] = &[
    planned(
        "floor-activation-count",
        "test",
        "A floor or limiter that is part of a scheme counts its activations, and a reference \
         test fails on an unexpected count.",
        "TIGER_STYLE.md, Physical admissibility",
    ),
    planned(
        "test-tolerance",
        "tidy",
        "A float literal used as a tolerance in a test appears only in \
         `crates/reference/src/thresholds.rs`.",
        "ADR-0042",
    ),
];

/// True if `relative` is one of the `allowed` files or lies inside one of the directories.
#[must_use]
pub fn is_allowed(allowed: &[&str], relative: &Path) -> bool {
    allowed.iter().any(|prefix| relative.starts_with(prefix))
}

/// True if `rule_id` is a planned mechanism.
#[must_use]
pub fn is_planned(rule_id: &str) -> bool {
    PLANNED.iter().any(|planned| planned.identifier == rule_id)
}

/// True if some table in this registry defines `rule_id` as a tidy rule.
#[must_use]
pub fn is_registered(rule_id: &str) -> bool {
    rule_ids().any(|registered| registered == rule_id)
}

/// The id of every tidy rule, from every table.
pub fn rule_ids() -> impl Iterator<Item = &'static str> {
    RULES.iter().map(|rule| rule.identifier).chain(ban_ids())
}

/// The ids of the rules of one kind. Bans are source rules.
pub fn rule_ids_of(kind: RuleKind) -> impl Iterator<Item = &'static str> {
    let coded = RULES.iter().filter(move |rule| rule.kind == kind).map(|rule| rule.identifier);
    coded.chain(ban_ids().filter(move |_| kind == RuleKind::Source))
}

/// The id of every ban: path bans, then macro bans, then name bans.
fn ban_ids() -> impl Iterator<Item = &'static str> {
    let paths = PATH_BANS.iter().map(|ban| ban.identifier);
    let macros = MACRO_BANS.iter().map(|ban| ban.identifier);
    paths.chain(macros).chain(NAME_BANS.iter().map(|ban| ban.identifier))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        BanScope, MACRO_BANS, NAME_BANS, PATH_BANS, PLANNED, RULES, RuleKind, is_allowed,
        is_planned, is_registered, rule_ids, rule_ids_of,
    };
    use crate::tidy::Scope;

    fn is_sorted_and_unique(ids: &[&str]) -> bool {
        ids.is_sorted_by(|left, right| left < right)
    }

    fn is_dashed(rule_id: &str) -> bool {
        !rule_id.is_empty()
            && rule_id.chars().all(|character| character.is_ascii_lowercase() || character == '-')
    }

    // Goal: ids are unique across the tables and sorted within each, so that a rule has one row
    // and each table reads like an index.
    #[test]
    fn rule_ids_are_sorted_and_unique() {
        let coded: Vec<&str> = RULES.iter().map(|rule| rule.identifier).collect();
        assert!(is_sorted_and_unique(&coded), "RULES must be sorted by id, without duplicates");
        let paths: Vec<&str> = PATH_BANS.iter().map(|ban| ban.identifier).collect();
        assert!(is_sorted_and_unique(&paths), "PATH_BANS must be sorted by id");
        let macros: Vec<&str> = MACRO_BANS.iter().map(|ban| ban.identifier).collect();
        assert!(is_sorted_and_unique(&macros), "MACRO_BANS must be sorted by id");
        let names: Vec<&str> = NAME_BANS.iter().map(|ban| ban.identifier).collect();
        assert!(is_sorted_and_unique(&names), "NAME_BANS must be sorted by id");
        let mut all: Vec<&str> = rule_ids().collect();
        assert_eq!(all.len(), coded.len() + paths.len() + macros.len() + names.len());
        all.sort_unstable();
        assert!(is_sorted_and_unique(&all), "a rule id appears in two tables");
        assert!(!is_sorted_and_unique(&["b", "a"]), "unsorted ids are detected");
        assert!(!is_sorted_and_unique(&["a", "a"]), "duplicate ids are detected");
    }

    // Goal: every row is complete: a lowercase dashed id, a summary sentence, a detail that is
    // empty or sentences, and a reference.
    #[test]
    fn rule_rows_are_complete() {
        for rule in RULES {
            assert!(
                is_dashed(rule.identifier),
                "id `{}` must be lowercase-dashed",
                rule.identifier
            );
            assert!(
                rule.summary.ends_with('.'),
                "summary of `{}` must be a sentence",
                rule.identifier
            );
            let detail_is_prose = rule.detail.is_empty() || rule.detail.ends_with('.');
            assert!(detail_is_prose, "detail of `{}` must be empty or sentences", rule.identifier);
            let cites = ["ADR-", "TIGER_STYLE.md, ", "docs/"]
                .iter()
                .any(|prefix| rule.reference.starts_with(prefix));
            assert!(
                cites,
                "reference of `{}` must be an ADR, a section or a document",
                rule.identifier
            );
        }
        assert!(is_dashed("line-length"));
        assert!(!is_dashed("Line_Length"));
        assert!(!is_dashed(""));
    }

    // Goal: every ban row is complete: its message says what to do and cites its reason, and it
    // names something to ban and somewhere it is allowed.
    #[test]
    fn ban_rows_are_complete() {
        for ban in PATH_BANS {
            assert!(is_dashed(ban.identifier), "id `{}` must be lowercase-dashed", ban.identifier);
            assert!(!ban.segment.is_empty(), "`{}` must ban a segment", ban.identifier);
            assert!(
                ban.message.contains("; "),
                "message of `{}` must name the fix",
                ban.identifier
            );
            assert!(
                ban.message.ends_with(')'),
                "message of `{}` must cite its reason",
                ban.identifier
            );
        }
        for ban in MACRO_BANS {
            assert!(is_dashed(ban.identifier), "id `{}` must be lowercase-dashed", ban.identifier);
            assert!(!ban.names.is_empty(), "`{}` must ban a macro", ban.identifier);
            assert!(
                ban.message.contains("; "),
                "message of `{}` must name the fix",
                ban.identifier
            );
            assert!(
                ban.message.ends_with(')'),
                "message of `{}` must cite its reason",
                ban.identifier
            );
        }
        for ban in NAME_BANS {
            let rule_id = ban.identifier;
            assert!(is_dashed(rule_id), "id `{rule_id}` must be lowercase-dashed");
            assert!(!ban.names.is_empty(), "`{rule_id}` must ban a name");
            assert!(ban.message.contains("; "), "message of `{rule_id}` must name the fix");
            assert!(ban.message.ends_with(')'), "message of `{rule_id}` must cite its reason");
        }
    }

    // Goal: planned mechanisms are sorted, complete, and distinct from the rules that exist: a
    // mechanism is either planned or built, never both.
    #[test]
    fn planned_rows_are_complete() {
        let ids: Vec<&str> = PLANNED.iter().map(|planned| planned.identifier).collect();
        assert!(is_sorted_and_unique(&ids), "PLANNED must be sorted by id, without duplicates");
        for planned in PLANNED {
            assert!(
                is_dashed(planned.identifier),
                "id `{}` must be lowercase-dashed",
                planned.identifier
            );
            assert!(
                !is_registered(planned.identifier),
                "`{}` is both planned and built",
                planned.identifier
            );
            assert!(is_planned(planned.identifier), "`{}` is found by its id", planned.identifier);
            assert!(
                is_dashed(planned.mechanism),
                "mechanism of `{}` is one word",
                planned.identifier
            );
            assert!(
                planned.description.ends_with('.'),
                "`{}` needs a sentence",
                planned.identifier
            );
            let cites = ["ADR-", "TIGER_STYLE.md, "]
                .iter()
                .any(|prefix| planned.reference.starts_with(prefix));
            assert!(cites, "reference of `{}` must be an ADR or a section", planned.identifier);
        }
        assert!(!is_planned("debt-marker"), "a built rule is not planned");
        assert!(!is_planned(""), "the empty id is not planned");
    }

    // Goal: the style guide names, in at least one tag each, the listed tidy rules and lint of the
    // strict-rust plan, since no other check compares these tags with the tooling
    // (ADR-20261223-0701). Each must also exist: a change that removes one fails here, and takes
    // both its name off this list and its tags out of the guide.
    #[test]
    fn strict_rust_rules_are_tagged() {
        let root = crate::workspace_root();
        let guide = std::fs::read_to_string(root.join(crate::tidy::STYLE_GUIDE))
            .expect("the style guide is readable");
        // The guide's rules start at its first section; the text before it explains the tags.
        let (_, sections) = guide.split_once("\n## ").expect("the style guide has sections");
        for rule_id in [
            "assertion-shape",
            "comment-history",
            "crate-header",
            "kernel-shape",
            "markdown-title",
            "target-cfg",
        ] {
            assert!(is_registered(rule_id), "`{rule_id}` is a tidy rule");
            let tag = format!("`[tidy:{rule_id}]`");
            assert!(sections.contains(&tag), "docs/TIGER_STYLE.md tags a rule with {tag}");
        }
        let lint = "nami_same_type_params";
        let declared = crate::tidy::lints::declared(&root).expect("the lints are readable");
        assert!(declared.iter().any(|found| found.name == lint), "`{lint}` is a dylint lint");
        let tag = format!("`[dylint:{lint}]`");
        assert!(sections.contains(&tag), "docs/TIGER_STYLE.md tags a rule with {tag}");
    }

    // Goal: lookups see exactly the registered ids, and bans count as source rules.
    #[test]
    fn lookups_follow_the_tables() {
        assert!(is_registered("debt-marker"), "a coded rule is found");
        assert!(is_registered("direct-libm"), "a path ban is found");
        assert!(is_registered("debug-assert-placement"), "a macro ban is found");
        assert!(!is_registered("no-such-rule"), "an unknown id is rejected");
        assert!(!is_registered(""), "the empty id is rejected");
        let source: Vec<&str> = rule_ids_of(RuleKind::Source).collect();
        let workspace: Vec<&str> = rule_ids_of(RuleKind::Workspace).collect();
        assert_eq!(source.len() + workspace.len(), rule_ids().count());
        assert!(workspace.contains(&"expect-budget"));
        assert!(!source.contains(&"expect-budget"));
        assert!(source.contains(&"direct-libm"));
        assert!(!workspace.contains(&"direct-libm"));
        assert!(source.contains(&"debug-assert-placement"), "macro bans are source rules");
    }

    // Goal: a ban's scope and its allowed list decide where it applies: files and whole
    // directories match by path component, not by text prefix.
    #[test]
    fn ban_scopes_and_allowed_paths() {
        assert!(BanScope::Everywhere.includes(Scope::Tooling), "everywhere includes tooling");
        assert!(BanScope::Everywhere.includes(Scope::Kernels), "everywhere includes crates");
        assert!(BanScope::NamiCrates.includes(Scope::Crate), "nami crates are included");
        assert!(!BanScope::NamiCrates.includes(Scope::Tooling), "tooling is not a nami crate");
        let allowed = ["crates/kernels", "crates/base/src/index.rs"];
        assert!(is_allowed(&allowed, Path::new("crates/kernels/src/math.rs")), "inside");
        assert!(is_allowed(&allowed, Path::new("crates/base/src/index.rs")), "the file itself");
        assert!(!is_allowed(&allowed, Path::new("crates/kernels-extra/src/lib.rs")), "a sibling");
        assert!(!is_allowed(&allowed, Path::new("crates/base/src/lib.rs")), "another file");
        assert!(!is_allowed(&[], Path::new("crates/kernels/src/math.rs")), "nothing is allowed");
    }
}
