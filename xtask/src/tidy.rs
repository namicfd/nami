//! Tidy: style rules that clippy cannot express (ADR-0006).
//!
//! Each rule lives in exactly one tool, so tidy only checks what clippy and rustfmt do not. Every
//! rule has a row in [`registry`], and a firing and a passing example in `xtask/fixtures/tidy/`:
//!
//! - source rules are decided from one file ([`check_single_file`]): Rust sources, manifests, ADRs
//!   and the other documents, the GitHub workflows and composite actions, and the `justfile`;
//! - workspace rules need the whole tree ([`check`]): the `#[expect]` budget, the assertion density
//!   of each crate, and the documents generated from the registry.
//!
//! Most new guardrails are a ban: one row in [`registry::PATH_BANS`], [`registry::MACRO_BANS`]
//! or [`registry::NAME_BANS`] plus two fixtures.
//!
//! Every violation reads `path:line: error[<rule>]: what; fix (reference)`, so the message tells
//! the reader how to fix it.

use crate::adr;
use crate::adr::identifier::AdrId;
use crate::task::plan;

mod assertions;
pub mod cli;
pub(crate) mod docs;
mod executables;
#[cfg(test)]
mod fixtures;
pub(crate) mod lints;
pub(crate) mod manifest;
pub(crate) mod nesting;
pub mod registry;
mod rules_doc;
mod rust_source;
#[cfg(test)]
pub(crate) mod scratch;
mod text;
mod tokens;
pub(crate) mod unmutated;
mod use_tree;
mod workspace;

use std::path::{Path, PathBuf};
use std::{fmt, fs, io, process, slice};

pub use assertions::AssertionStats;
pub use manifest::app_crates;

/// Upper bound on directories visited, so the walk is bounded (`TIGER_STYLE.md`, Put a limit on
/// everything).
const DIRECTORIES_MAX: u32 = 100_000;

/// The repository's own data, skipped at the root. A `.git` below the root marks another
/// checkout, which `is_skipped` skips whole.
const GIT_DIRECTORY: &str = ".git";

/// Cargo's build output, skipped at the root. Elsewhere, such as `crates/<crate>/src/target/`, a
/// directory of this name is an ordinary module directory and is read (ADR-20261202-1021,
/// point 6).
const BUILD_DIRECTORY: &str = "target";

/// The lint library's own build output, which its pinned nightly writes beside it.
const LINTS_BUILD_DIRECTORY: &str = "lints/target";

/// The documents, skipped only at the root, where their own walk reads them. Elsewhere, such as
/// `crates/<crate>/src/docs/`, it is an ordinary module directory and is read.
const DOCUMENTS_DIRECTORY: &str = "docs";

/// Tidy's own fixtures hold deliberate violations, so the walk of the source rules skips them
/// ([`files_below`]). The tree rules read them ([`tree_files`]).
const FIXTURE_DIRECTORY: &str = "xtask/fixtures";

/// Skipped only at the workspace root: agent configuration and Claude Code's worktrees, which
/// are other checkouts. A copy of the tree may drop the worktrees' `.git` files, so
/// the nested-checkout rule alone does not catch them there.
const ROOT_AGENT_DIRECTORY: &str = ".claude";

/// Skipped only at the workspace root: Bazel's convenience links (`--symlink_prefix` in
/// `.bazelrc`), which point into its output base, outside the tree.
const BAZEL_LINK_DIRECTORY: &str = ".bazel";

/// Skipped by the tree walk at the root: Claude Code's worktrees, which are other checkouts. The
/// rest of `.claude/` is read there.
const WORKTREE_DIRECTORY: &str = ".claude/worktrees";

/// Skipped by the tree walk at the root: tools installed for this machine alone, which the root's
/// `.gitignore` names beside Bazel's machine-local settings.
const LOCAL_TOOLS_DIRECTORY: &str = "tools-local";

/// Skipped only at the root: what the examples' configurations write, which the root's `.gitignore`
/// names. A run holds a directory for each output time, so a long one could exceed
/// [`DIRECTORIES_MAX`].
const RUNS_DIRECTORY: &str = "runs";

/// Files that the tree walk skips at the root: the `.git` file of a worktree, and Bazel's
/// machine-local settings, which the root's `.gitignore` names.
const ROOT_LOCAL_FILES: [&str; 2] = [".git", ".bazelrc.local"];

/// A file that the tree walk skips wherever it is: macOS's folder settings, which the root's
/// `.gitignore` names.
const FOLDER_SETTINGS: &str = ".DS_Store";

/// The directories whose files `cross-ref` does not read ([`cross_ref_violations`]).
const CROSS_REF_EXEMPT: [&str; 3] = ["docs/research", "lints/ui", FIXTURE_DIRECTORY];

/// The directories of the ADRs, each with its own index.
///
/// They hold the policy ADRs, which the code owner approves, and the technical ADRs, which merge
/// like any change (ADR-0000, ADR-20261129-0742). File kinds are core: they decide which files
/// the rules check (ADR-0022).
pub const ADR_DIRECTORIES: [&str; 2] = ["docs/design", "docs/decisions"];

/// True if `directory`, relative to the root, is one of [`ADR_DIRECTORIES`].
#[must_use]
pub fn is_adr_directory(directory: &Path) -> bool {
    ADR_DIRECTORIES.iter().any(|adrs| directory == Path::new(adrs))
}

/// The directory that GitHub reads workflows from. It ignores the directories below it.
const WORKFLOW_DIRECTORY: &str = ".github/workflows";

/// True for a workflow file, relative to the root: a `.yml` or `.yaml` file directly in
/// [`WORKFLOW_DIRECTORY`].
fn is_workflow(relative: &Path) -> bool {
    assert!(relative.is_relative(), "the path is relative to the workspace root");
    let is_yaml =
        relative.extension().is_some_and(|extension| extension == "yml" || extension == "yaml");
    is_yaml && relative.parent() == Some(Path::new(WORKFLOW_DIRECTORY))
}

/// The directory that holds the repository's own composite actions, each in a directory of its
/// own at any depth below it.
const ACTION_DIRECTORY: &str = ".github/actions";

/// True for a composite action's metadata, relative to the root: a file named `action.yml` or
/// `action.yaml` anywhere below [`ACTION_DIRECTORY`], since a step may use an action at any
/// depth (`uses: ./.github/actions/<path>`).
fn is_composite_action(relative: &Path) -> bool {
    assert!(relative.is_relative(), "the path is relative to the workspace root");
    let is_metadata =
        relative.file_name().is_some_and(|name| name == "action.yml" || name == "action.yaml");
    is_metadata && relative.starts_with(ACTION_DIRECTORY)
}

/// The files directly inside the ADR directories that exist below `root`, as paths relative
/// to `root`, sorted by directory and then by name. The policy directory must exist.
///
/// # Errors
///
/// When a directory cannot be read, or the policy directory is missing.
pub(crate) fn adr_directory_entries(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for (position, directory) in ADR_DIRECTORIES.iter().enumerate() {
        if position == 0 || root.join(directory).is_dir() {
            paths.extend(entries_of(root, directory)?);
        }
    }
    assert!(
        paths.iter().all(|path| path.parent().is_some_and(is_adr_directory)),
        "every entry is directly inside an ADR directory"
    );
    Ok(paths)
}

/// The style guide, relative to the root.
pub const STYLE_GUIDE: &str = "docs/TIGER_STYLE.md";

/// What precedes the virtual path in the first line of a tidy fixture.
pub(crate) const FIXTURE_PATH_MARKER: &str = "path: ";

/// The one file allowed to use `usize` in signatures and fields (ADR-0002).
const INDEX_MODULE: &str = "crates/base/src/index.rs";

/// One rule violation at one place in the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Path relative to the workspace root.
    pub path: PathBuf,
    /// One-based line number, or 0 for a whole-file violation.
    pub line: u32,
    /// Rule identifier, as registered in [`registry`].
    pub rule: &'static str,
    /// What is wrong and how to fix it.
    pub message: String,
}

impl Violation {
    /// A violation of the registered `rule` at `line` of `path`; line 0 means the whole file.
    pub(crate) fn new(
        path: &Path,
        line: u32,
        rule: &'static str,
        message: impl Into<String>,
    ) -> Self {
        assert!(registry::is_registered(rule), "tidy rule `{rule}` is not in the registry");
        let text = message.into();
        assert!(!text.is_empty(), "a violation says what is wrong and how to fix it");
        Self { path: path.to_path_buf(), line, rule, message: text }
    }
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        write!(f, "{path}:{}: error[{}]: {}", self.line, self.rule, self.message)
    }
}

/// True for the name of an ADR file.
///
/// That is `YYYYMMDD-HHMM-<title>.md`, or `NNNN-<title>.md` for the ADRs written before IDs
/// were minutes (ADR-20261128-1856). Which names are allowed is the rule `adr-id`'s to say;
/// this decides only which files the ADR rules check.
#[must_use]
pub fn is_adr_file_name(name: &str) -> bool {
    let is_adr = AdrId::of_file_name(name).is_some();
    let is_markdown = Path::new(name).extension().is_some_and(|extension| extension == "md");
    assert!(!is_adr || is_markdown, "ADRs are Markdown");
    is_adr
}

/// Reads the virtual path from the first line of a tidy fixture.
///
/// The line is `// path: <path>`, `# path: <path>` or `<!-- path: <path> -->`. The path
/// decides which rules apply to the fixture. The fixture tests and the ratchet (ADR-0022) both
/// read it here.
#[must_use]
pub fn fixture_virtual_path(first_line: &str) -> Option<PathBuf> {
    let line = first_line.trim();
    let comment = ["//", "<!--", "#"].iter().find_map(|prefix| line.strip_prefix(prefix))?;
    let body = comment.strip_suffix("-->").unwrap_or(comment).trim();
    let path = body.strip_prefix(FIXTURE_PATH_MARKER)?.trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Where a source file lives, which decides the rules that apply to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// A nami crate under `crates/`, other than the two special cases below.
    Crate,
    /// `crates/kernels`, the numerical kernels.
    Kernels,
    /// The index module: the only place where `usize` may appear in signatures (ADR-0002).
    IndexModule,
    /// Tooling (`xtask/`) and anything else outside `crates/`.
    Tooling,
}

impl Scope {
    /// Classifies a path relative to the workspace root.
    #[must_use]
    pub fn of_path(relative: &Path) -> Self {
        if relative == Path::new(INDEX_MODULE) {
            Self::IndexModule
        } else if relative.starts_with("crates/kernels") {
            Self::Kernels
        } else if relative.starts_with("crates") {
            Self::Crate
        } else {
            Self::Tooling
        }
    }

    /// True for nami's own crates, where the full style applies.
    #[must_use]
    pub fn is_nami(self) -> bool {
        self != Self::Tooling
    }
}

/// The directories of the product: nami's crates and its apps. The repository's own tools, such
/// as `xtask` and `lints`, are held to a baseline only (ADR-20261223-0701).
const PRODUCT_DIRECTORIES: [&str; 2] = ["crates", "apps"];

/// True for a file of the product, `crates/` or `apps/`, which the rules on a loop's bound, a
/// test's goal, an assertion's shape and a file that no `mod` reaches read; the tools are not held
/// to them.
#[must_use]
pub fn is_product(relative: &Path) -> bool {
    assert!(relative.is_relative(), "the path must be relative to the workspace root");
    PRODUCT_DIRECTORIES.iter().any(|directory| relative.starts_with(directory))
}

/// True for a Markdown file whose title `markdown-title` checks: one below the root's `docs/`, or
/// at the root but `CLAUDE.md`, which only includes `AGENTS.md`.
fn is_document(relative: &Path) -> bool {
    assert!(relative.is_relative(), "the path must be relative to the workspace root");
    let is_markdown = relative.extension().is_some_and(|extension| extension == "md");
    let is_at_root = relative.parent() == Some(Path::new(""));
    let is_include = relative == Path::new("CLAUDE.md");
    is_markdown && !is_include && (is_at_root || relative.starts_with(DOCUMENTS_DIRECTORY))
}

/// The kinds of file that tidy has source rules for, decided from the path alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileKind {
    /// A `.rs` file anywhere.
    RustSource,
    /// `crates/<name>/Cargo.toml`.
    CrateManifest,
    /// Any other `Cargo.toml` below the root but the lints' and those below `bazel/`, such as
    /// `xtask/Cargo.toml` ([`manifest::is_package_manifest`]).
    PackageManifest,
    /// The root `Cargo.toml`.
    WorkspaceManifest,
    /// `config.toml` or `config` in a directory named `.cargo`, at any depth: cargo reads them
    /// from the directory it runs in and every parent.
    CargoConfig,
    /// `YYYYMMDD-HHMM-<title>.md` or `NNNN-<title>.md` in one of [`ADR_DIRECTORIES`].
    Adr,
    /// Any other `.md` file below the root's `docs/`, or at the root but `CLAUDE.md`, which only
    /// includes `AGENTS.md`.
    Document,
    /// `*.snap.new`: an insta snapshot that nobody reviewed.
    SnapshotDraft,
    /// A `.yml` or `.yaml` file directly in `.github/workflows/`.
    Workflow,
    /// An `action.yml` or `action.yaml` below `.github/actions/`.
    CompositeAction,
    /// The root `justfile`.
    Justfile,
    /// A package's Bazel build file: `BUILD.bazel` or `BUILD` outside the custom ones
    /// ([`manifest::is_package_build_file`]).
    BuildFile,
    /// Anything else, for which there is no source rule.
    Other,
}

impl FileKind {
    /// Classifies a path relative to the workspace root.
    fn of_path(relative: &Path) -> Self {
        let name = relative.file_name().map_or_default(|name| name.to_string_lossy());
        let directory = relative.parent().unwrap_or_else(|| Path::new(""));
        if workspace::is_snapshot_draft(relative) {
            Self::SnapshotDraft
        } else if relative.extension().is_some_and(|extension| extension == "rs") {
            Self::RustSource
        } else if name == "Cargo.toml" && directory.parent() == Some(Path::new("crates")) {
            Self::CrateManifest
        } else if relative == Path::new("Cargo.toml") {
            Self::WorkspaceManifest
        } else if manifest::is_package_manifest(relative) {
            Self::PackageManifest
        } else if directory.file_name().is_some_and(|parent| parent == ".cargo")
            && (name == "config.toml" || name == "config")
        {
            Self::CargoConfig
        } else if is_adr_directory(directory) && is_adr_file_name(&name) {
            Self::Adr
        } else if is_document(relative) {
            Self::Document
        } else if is_workflow(relative) {
            Self::Workflow
        } else if is_composite_action(relative) {
            Self::CompositeAction
        } else if relative == Path::new("justfile") {
            Self::Justfile
        } else if manifest::is_package_build_file(relative) {
            Self::BuildFile
        } else {
            Self::Other
        }
    }

    /// True if the rules for this kind look at the file's text.
    fn reads_text(self) -> bool {
        !matches!(self, Self::SnapshotDraft | Self::Other)
    }
}

/// What the source rules found in one file, with the counts that the workspace rules add up.
struct FileReport {
    /// The source rules' violations in the file.
    violations: Vec<Violation>,
    /// The file's assertion statistics, for the density rule.
    stats: AssertionStats,
    /// The suppressions in the file, `#[expect]` and cargo-gamma directives, each by its kind,
    /// for the budget.
    suppressions: Vec<workspace::Suppression>,
}

/// Checks the whole workspace and returns every violation, sorted by path and line.
///
/// # Errors
///
/// Returns an error if a directory or file cannot be read.
pub fn check(root: &Path) -> io::Result<Vec<Violation>> {
    check_tree(root, None)
}

/// Checks the tree at `root` as a foreign gate, which judges another revision's tree.
///
/// No workflow runs it (ADR-20261222-1448, point 3): it shows by hand whether a pull request
/// passes only because it weakened its own gate.
///
/// One thing differs from [`check`]: the `#[expect]` budget is read from `policy_root`, not from
/// the tree, and a file's `gamma` row may rise only by exactly the reasoned directives it gains
/// against the same file in `policy_root`, the base tree (`workspace::accepted_gamma_rises`).
/// # Errors
///
/// Returns an error if a directory or file cannot be read.
pub fn check_with_policy(root: &Path, policy_root: &Path) -> io::Result<Vec<Violation>> {
    assert!(policy_root.is_dir(), "tidy policy root must be a directory");
    check_tree(root, Some(policy_root))
}

/// A part of [`check`]; the parts' violations together are [`check`]'s.
///
/// A build system runs each part over only the files it reads: a document edit leaves the
/// sources' part alone, and a source edit the documents'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Every file the walk lists (`files_below`), which leaves out the documents under `docs/`,
    /// with the rules that add up over them: the `#[expect]` budget and each crate's assertion
    /// density.
    Sources,
    /// The Markdown files below `docs/`, the ADRs and the plans among them, the ADR indexes, and
    /// the documents generated from the registry.
    Documents,
    /// `adr-reference`: the ADRs that every walked file, document and agent file cites exist;
    /// the file-tree rules, `orphan-module` and `executable`, on every file of the tree
    /// (`tree_files`); and `cross-ref`, that what the sources and documents cite is in the tree.
    /// It reads every file, so any edit reruns it; it is cheaper than the sources.
    References,
}

impl Part {
    /// Every part, in the order [`check`] runs them.
    pub const ALL: [Self; 3] = [Self::Sources, Self::Documents, Self::References];

    /// The part that `cargo xtask tidy --part <name>` names: `sources`, `documents` or
    /// `references`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let part = match name {
            "sources" => Self::Sources,
            "documents" => Self::Documents,
            "references" => Self::References,
            _ => return None,
        };
        assert!(Self::ALL.contains(&part), "a parsed part is one of the parts");
        Some(part)
    }
}

/// Checks one part of the workspace at `root` and returns its violations, sorted by path and
/// line. Over [`Part::ALL`], the parts' violations are [`check`]'s.
///
/// # Errors
///
/// Returns an error if a directory or file that the part reads cannot be read.
pub fn check_part(root: &Path, part: Part) -> io::Result<Vec<Violation>> {
    check_parts(root, None, &[part])
}

/// Checks the tree at `root`, as [`check`] does without `policy_root` and as
/// [`check_with_policy`] does with it.
fn check_tree(root: &Path, policy_root: Option<&Path>) -> io::Result<Vec<Violation>> {
    check_parts(root, policy_root, &Part::ALL)
}

/// Checks `parts` of the tree at `root`; [`check_tree`] says what `policy_root` changes.
fn check_parts(
    root: &Path,
    policy_root: Option<&Path>,
    parts: &[Part],
) -> io::Result<Vec<Violation>> {
    assert!(root.is_dir(), "tidy root must be a directory");
    assert!(!parts.is_empty(), "tidy checks at least one part");
    let mut violations = Vec::new();
    for part in parts {
        match part {
            Part::Sources => violations.extend(check_sources(root, policy_root)?),
            Part::Documents => violations.extend(check_documents(root)?),
            Part::References => {
                violations.extend(adr::check_references(root)?);
                violations.extend(check_tree_files(root)?);
                violations.extend(cross_ref_violations(root)?);
            }
        }
    }
    violations.sort_by(|left, right| {
        (&left.path, left.line, left.rule).cmp(&(&right.path, right.line, right.rule))
    });
    Ok(violations)
}

/// [`Part::Sources`]: the source rules on every walked file, then the `#[expect]` budget and
/// its rows (`expect-listed`), read from `policy_root` if given, each crate's assertion density,
/// `MODULE.bazel.lock`'s digests, `crate-header` on the roots of the nami crates, and `tier-tag` on
/// the reference tests.
fn check_sources(root: &Path, policy_root: Option<&Path>) -> io::Result<Vec<Violation>> {
    let paths = files_below(root, Path::new(""))?;
    let mut tally = workspace::Tally::new();
    let mut violations = check_files(root, &paths, &mut tally)?;
    violations.extend(workspace::density_violations(&tally.stats_by_crate));
    let count = tally.suppression_count;
    if let Some(base) = policy_root {
        // A foreign gate accepts a `gamma` row's rise by exactly the reasoned directives that
        // its file gains against the base (ADR-20261217-1032).
        let rises = workspace::accepted_gamma_rises(root, base, &tally.listed)?;
        violations.extend(workspace::check_expect_budget_raised(base, count, &rises.accepted)?);
        let listed = workspace::check_expect_listed_raised(base, &tally.listed, &rises)?;
        violations.extend(listed);
    } else {
        violations.extend(workspace::check_expect_budget(root, count)?);
        violations.extend(workspace::check_expect_listed(root, &tally.listed)?);
    }
    violations.extend(workspace::check_bazel_lockfile(root)?);
    violations.extend(crate_header_violations(root, &paths)?);
    violations.extend(tier_tag_violations(root, &paths)?);
    Ok(violations)
}

/// `tier-tag` on each Rust source of `paths` below `root` that lies in `crates/reference` or in
/// `crates/solver/tests`.
fn tier_tag_violations(root: &Path, paths: &[PathBuf]) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    let is_source = |path: &&PathBuf| FileKind::of_path(path) == FileKind::RustSource;
    let directories = ["crates/reference", "crates/solver/tests"];
    let below = paths.iter().filter(|path| directories.iter().any(|start| path.starts_with(start)));
    for relative in below.filter(is_source) {
        let text = fs::read_to_string(root.join(relative))?;
        violations.extend(text::tier_tag(relative, &text));
    }
    Ok(violations)
}

/// `crate-header` on each file of `paths` below `root` that is a nami crate's root.
fn crate_header_violations(root: &Path, paths: &[PathBuf]) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    let is_root = |path: &&PathBuf| path.ends_with("src/lib.rs") || path.ends_with("src/main.rs");
    for relative in paths.iter().filter(|path| path.starts_with("crates")).filter(is_root) {
        let text = fs::read_to_string(root.join(relative))?;
        violations.extend(rust_source::crate_header(relative, &text));
    }
    assert!(violations.len() <= paths.len(), "one report per crate root at most");
    Ok(violations)
}

/// `cross-ref` on every Rust source and Markdown file of the tree at `root`, against what the same
/// tree holds, so that a foreign gate judges a pull request by its own files and rules.
///
/// Tidy's fixtures and the lints' UI cases hold made-up code, and `docs/research/` cites other
/// repositories: none of them is read (ADR-0033, point 10).
fn cross_ref_violations(root: &Path) -> io::Result<Vec<Violation>> {
    let files = tree_files(root)?;
    let citable = docs::Citable::of_tree(root, &files)?;
    let mut violations = Vec::new();
    let is_exempt =
        |path: &PathBuf| CROSS_REF_EXEMPT.iter().any(|directory| path.starts_with(directory));
    let is_read = |path: &PathBuf| {
        path.extension().is_some_and(|extension| extension == "rs" || extension == "md")
    };
    for relative in files.iter().filter(|path| is_read(path) && !is_exempt(path)) {
        let Ok(text) = String::from_utf8(fs::read(root.join(relative))?) else {
            let message = "the file is not UTF-8, so what it cites cannot be read; save it as \
                           UTF-8 (ADR-0033, point 10)";
            violations.push(Violation::new(relative, 0, "cross-ref", message.to_owned()));
            continue;
        };
        violations.extend(docs::check_cross_refs(relative, &text, &citable));
    }
    assert!(violations.iter().all(|violation| violation.path.is_relative()), "relative paths");
    Ok(violations)
}

/// [`Part::Documents`]: the source rules on the documents, and `document-suppression` on each,
/// then the rules on the plans, the ADR indexes and the generated documents.
fn check_documents(root: &Path) -> io::Result<Vec<Violation>> {
    let paths = document_files(root)?;
    let mut violations = Vec::new();
    for relative in &paths {
        let mut tally = workspace::Tally::new();
        let single = slice::from_ref(relative);
        violations.extend(check_files(root, single, &mut tally)?);
        assert!(tally.stats_by_crate.is_empty(), "documents lie in no crate");
        violations.extend(document_suppression(relative, tally.suppression_count));
    }
    violations.extend(plan::check(root)?);
    violations.extend(adr::check(root)?);
    violations.extend(rules_doc::check(root)?);
    Ok(violations)
}

/// `document-suppression`: the document at `relative`, such as an `.rs` file in an ADR
/// directory, holds `suppression_count` suppressions. Nothing compiles a document, so they
/// suppress nothing, and the `expect-budget` walk, which skips `docs/`, does not count them.
fn document_suppression(relative: &Path, suppression_count: u32) -> Option<Violation> {
    assert!(relative.is_relative(), "the path is relative to the root");
    if suppression_count == 0 {
        return None;
    }
    let message = format!(
        "{suppression_count} suppression(s), `#[expect]` or cargo-gamma directives, in a \
         document, which nothing compiles, so they suppress nothing and the budget does not \
         count them; delete them, or move the file into a crate (ADR-0006, ADR-20261204-1926)"
    );
    Some(Violation::new(relative, 0, "document-suppression", message))
}

/// Runs the source rules on each of `paths` below `root` and adds their counts to `tally`.
fn check_files(
    root: &Path,
    paths: &[PathBuf],
    tally: &mut workspace::Tally,
) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for relative in paths {
        let kind = FileKind::of_path(relative);
        let text = if kind == FileKind::Document {
            // Only the headings are read, so bytes that are not UTF-8 do not matter here.
            // `cross-ref` reports such a document, but for those in `docs/research/`.
            String::from_utf8_lossy(&fs::read(root.join(relative))?).into_owned()
        } else if kind.reads_text() {
            fs::read_to_string(root.join(relative))?
        } else {
            String::new()
        };
        let report = check_file(root, relative, &text)?;
        violations.extend(report.violations);
        tally.add(relative, &report.suppressions, report.stats);
    }
    Ok(violations)
}

/// Runs every source rule on one file: every rule that can be decided from that file alone.
///
/// `relative` is the file's path below `root` and decides which rules apply: a Rust source, a
/// crate or workspace manifest, a cargo configuration file, an ADR or other document, a workflow,
/// a composite action, the root `justfile` or a package's Bazel build file. Any other file
/// yields nothing.
/// `text` is the file's content, which need not be on disk yet.
/// Context that a rule needs, such as the ADR index, the names of the workspace crates or the
/// lint tables, is read from `root`.
///
/// # Errors
///
/// Returns an error if that context cannot be read.
pub fn check_single_file(root: &Path, relative: &Path, text: &str) -> io::Result<Vec<Violation>> {
    Ok(check_file(root, relative, text)?.violations)
}

/// Runs the source rules of the file's kind on one file, and counts what the workspace rules
/// add up; [`check_single_file`] says which rules apply.
fn check_file(root: &Path, relative: &Path, text: &str) -> io::Result<FileReport> {
    assert!(relative.is_relative(), "the path must be relative to the workspace root");
    let mut report = FileReport {
        violations: Vec::new(),
        stats: AssertionStats::zero(),
        suppressions: Vec::new(),
    };
    match FileKind::of_path(relative) {
        FileKind::RustSource => {
            (report.violations, report.stats) = check_rust_source(relative, text);
            let (gamma, suppressions) = workspace::rust_source_rules(relative, text);
            report.violations.extend(gamma);
            report.suppressions = suppressions;
        }
        FileKind::CrateManifest => {
            let crates = manifest::workspace_crates(root)?;
            let apps = app_crates(root)?;
            report.violations = manifest::check_manifest(relative, text, &crates, &apps);
            report.violations.extend(manifest::check_target_tables(relative, text));
            report.violations.extend(manifest::check_features(relative, text));
        }
        FileKind::PackageManifest => {
            report.violations = manifest::check_target_tables(relative, text);
            report.violations.extend(manifest::check_features(relative, text));
        }
        FileKind::WorkspaceManifest => {
            report.violations = manifest::check_workspace_manifest(relative, text);
        }
        FileKind::CargoConfig => {
            report.violations = manifest::check_cargo_config(relative, text);
        }
        FileKind::Adr => {
            report.violations = docs::check_adr(relative, text);
            let names = docs::adr_file_names(root)?;
            report.violations.extend(docs::check_adr_number(relative, text, &names));
            report.violations.extend(docs::check_markdown_title(relative, text));
        }
        FileKind::Document => {
            report.violations = docs::check_markdown_title(relative, text);
        }
        FileKind::SnapshotDraft => {
            report.violations.push(workspace::snapshot_draft_violation(relative));
        }
        FileKind::Workflow => {
            report.violations = text::check_workflow(relative, text);
            report.violations.extend(text::check_cargo_locked(relative, text));
        }
        FileKind::CompositeAction | FileKind::Justfile => {
            report.violations = text::check_cargo_locked(relative, text);
        }
        FileKind::BuildFile => {
            report.violations = manifest::check_build_file(relative, text);
        }
        FileKind::Other => {}
    }
    Ok(report)
}

/// Checks one Rust source file. Returns its violations and its assertion statistics.
#[must_use]
pub fn check_rust_source(relative: &Path, text: &str) -> (Vec<Violation>, AssertionStats) {
    let scope = Scope::of_path(relative);
    let mut violations = text::check(relative, text);
    let report = rust_source::check(relative, text, scope);
    violations.extend(report.violations);
    (violations, assertions::stats(text, scope))
}

/// The documents that have rules: every file of the ADR directories, and every Markdown file below
/// `docs/`, which the source walk skips. The directory must exist.
fn document_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = files_below(root, Path::new(DOCUMENTS_DIRECTORY))?;
    paths.retain(|relative| {
        is_document(relative) || relative.parent().is_some_and(is_adr_directory)
    });
    Ok(paths)
}

/// The entries directly inside `directory`, as paths relative to `root`, sorted.
pub(crate) fn entries_of(root: &Path, directory: &str) -> io::Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(root.join(directory))?
        .map(|entry| entry.map(|found| Path::new(directory).join(found.file_name())))
        .collect::<io::Result<_>>()?;
    paths.sort();
    assert!(
        paths.iter().all(|path| path.starts_with(directory)),
        "entries are below the directory"
    );
    Ok(paths)
}

/// Lists every file below the directory `start` of `root` as a path relative to `root`, in
/// sorted order. Skips the root's `.git/`, `target/`, `docs/`, `.claude/`, `.bazel/` (Bazel's
/// links) and `runs/`, `lints/target/`, tidy's fixtures (`xtask/fixtures/`), and every nested
/// checkout: a directory that holds a `.git` file or directory.
pub(crate) fn files_below(root: &Path, start: &Path) -> io::Result<Vec<PathBuf>> {
    walk(root, start, is_skipped)
}

/// Lists every file of the tree at `root` that the file-tree rules judge, as paths relative to
/// `root`, sorted: `docs/`, `.claude/` and tidy's fixtures included, which [`files_below`]
/// skips. The walk skips the root's `.git/`, every nested checkout, the root's `.git` file of a
/// worktree, and the paths that the root's `.gitignore` names: its `target/`, `lints/target/`,
/// `.bazel/`, `.bazelrc.local`, `.claude/worktrees/`, `tools-local/` and `runs/`, and
/// `.DS_Store` anywhere. Every file that git tracks is listed all the same ([`tracked_files`]), so
/// the skips only keep out what git does not track: a file that `git add -f` commits below them is
/// judged, and a tracked entry that tidy refuses to judge is an error.
///
/// # Errors
///
/// Returns an error if a directory cannot be read, if git cannot list the tracked files, or if
/// it tracks an entry that tidy refuses to judge, or cannot read ([`tracked_file`]): a name
/// that is not UTF-8, or a symbolic link that leads to no file.
pub(crate) fn tree_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = walk(root, Path::new(""), is_skipped_in_tree)?;
    files.retain(|file| !is_local_file(file));
    files.extend(tracked_files(root)?);
    files.sort();
    files.dedup();
    assert!(files.iter().all(|file| file.is_relative()), "paths are relative to the root");
    Ok(files)
}

/// Every file that git tracks in the checkout at `root`, wherever the tree walk would skip it
/// ([`tree_files`]), relative to `root`: each entry that [`tracked_file`] keeps. Where `root`
/// holds no `.git`, such as Bazel's copy of the checkout, there is no index to ask, and the
/// list is empty.
///
/// # Errors
///
/// Returns an error if git cannot list the tracked files, or for the first tracked entry that
/// tidy refuses to judge or cannot read ([`tracked_file`]).
fn tracked_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    if !root.join(GIT_DIRECTORY).exists() {
        return Ok(Vec::new());
    }
    let output =
        process::Command::new("git").arg("-C").arg(root).args(["ls-files", "-z"]).output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!(
            "git ls-files failed in {}: {error}",
            root.display()
        )));
    }
    let mut files = Vec::new();
    for name in output.stdout.split(|byte| *byte == 0).filter(|name| !name.is_empty()) {
        files.extend(tracked_file(root, name)?);
    }
    assert!(files.iter().all(|file| file.is_relative()), "git lists paths below the root");
    Ok(files)
}

/// The tracked entry `name`, as `git ls-files -z` spells it, as a file for the file-tree rules
/// to judge: a file, or a symbolic link to one, which the rules judge through the link, as they
/// do in the walk. `None` for an entry that is not in the tree: one deleted without `git rm` is
/// in no tree to judge, nor is one whose directory a file has replaced, and a submodule's entry
/// is a directory.
///
/// # Errors
///
/// Returns an error, naming the entry, for one that tidy refuses to judge:
///
/// - a name that is not UTF-8, which no rule can read;
/// - a symbolic link that dangles, which no rule can read;
/// - a symbolic link to a directory, wherever it is. The walk follows such a link outside the
///   skipped paths and judges what is below it, but below a skipped path nothing would, so tidy
///   refuses every one: whether the tree passes never depends on whether a skipped path holds the
///   link.
///
/// Also for any file system error other than a missing entry.
fn tracked_file(root: &Path, name: &[u8]) -> io::Result<Option<PathBuf>> {
    assert!(!name.is_empty(), "git names every entry it tracks");
    let Ok(text) = str::from_utf8(name) else {
        return Err(io::Error::other(format!(
            "git tracks `{}` in {}, a name that is not UTF-8, which tidy cannot judge; rename \
             it with `git mv`",
            name.escape_ascii(),
            root.display()
        )));
    };
    let file = PathBuf::from(text);
    assert!(file.is_relative(), "git lists paths below the root: {text}");
    let path = root.join(&file);
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if is_missing(&error) => return Ok(None),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "cannot read {}, which git tracks: {error}; make it readable, or remove it \
                     with `git rm`",
                    path.display()
                ),
            ));
        }
    };
    if metadata.is_dir() {
        return Ok(None);
    }
    if !path.is_file() {
        return Err(io::Error::other(format!(
            "git tracks {}, a symbolic link that leads to no file: it dangles, which no rule \
             can read, or it leads to a directory, which tidy refuses wherever the link is, so \
             that whether the tree passes never depends on whether a skipped path holds it; \
             point it at a file, or remove it with `git rm`",
            path.display()
        )));
    }
    Ok(Some(file))
}

/// True if `error` says that an entry is not on disk: it is gone, or a file has replaced a
/// directory above it.
fn is_missing(error: &io::Error) -> bool {
    let kind = error.kind();
    let is_missing = kind == io::ErrorKind::NotFound || kind == io::ErrorKind::NotADirectory;
    assert!(!is_missing || error.raw_os_error().is_some(), "the file system said so: {error}");
    is_missing
}

/// True if the tree walk skips the directory at `relative` below `root` ([`tree_files`]).
fn is_skipped_in_tree(root: &Path, relative: &Path) -> bool {
    assert!(relative.is_relative(), "the walk names directories relative to the root");
    let is_checkout = root.join(relative).join(GIT_DIRECTORY).exists();
    let excluded = [
        GIT_DIRECTORY,
        BUILD_DIRECTORY,
        LINTS_BUILD_DIRECTORY,
        WORKTREE_DIRECTORY,
        BAZEL_LINK_DIRECTORY,
        LOCAL_TOOLS_DIRECTORY,
        RUNS_DIRECTORY,
    ];
    let is_excluded = excluded.map(Path::new).contains(&relative);
    is_checkout || is_excluded
}

/// True for a file that the tree walk skips ([`tree_files`]).
fn is_local_file(relative: &Path) -> bool {
    let is_root_local = ROOT_LOCAL_FILES.map(Path::new).contains(&relative);
    let is_folder_settings = relative.file_name().is_some_and(|name| name == FOLDER_SETTINGS);
    is_root_local || is_folder_settings
}

/// Lists every file below the directory `start` of `root`, as paths relative to `root`, sorted,
/// without entering a directory for which `skips` holds.
fn walk(root: &Path, start: &Path, skips: fn(&Path, &Path) -> bool) -> io::Result<Vec<PathBuf>> {
    let mut pending = vec![root.join(start)];
    let mut found = Vec::new();
    for _ in 0..DIRECTORIES_MAX {
        let Some(directory) = pending.pop() else {
            found.sort();
            return Ok(found);
        };
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            let relative = path.strip_prefix(root).expect("walk stays below the root");
            if !path.is_dir() {
                found.push(relative.to_path_buf());
            } else if !skips(root, relative) {
                pending.push(path);
            } else {
                // A skipped directory: nothing below it is listed.
            }
        }
    }
    panic!(
        "tidy entered {DIRECTORIES_MAX} or more directories under {}, the one it started in \
         included",
        root.display()
    );
}

/// True if [`check`] reads the file at `relative` below `root`: a document with rules, or a
/// file below no skipped directory. The ratchet plants cases only where this holds.
#[must_use]
pub fn is_walked(root: &Path, relative: &Path) -> bool {
    let is_ruled = is_document(relative) || relative.parent().is_some_and(is_adr_directory);
    let mut directories = relative.ancestors().skip(1).filter(|path| !path.as_os_str().is_empty());
    is_ruled || !directories.any(|directory| is_skipped(root, directory))
}

/// True if the walk skips the directory at `relative` below `root`: another checkout, or one of
/// the excluded directories that ADR-20261202-1021 (point 6) names, the root's `.git/` and
/// `target/` and `lints/target/`, or the root's `docs/`, tidy's fixtures and the root's
/// `.claude/`, or the root's `.bazel/`, Bazel's links, or `runs/`, the examples' outputs
/// (ADR-20261204-1031 has both). Any other directory is read, whatever its name, such as a module
/// directory `src/target/` or an action's directory `docs/`.
fn is_skipped(root: &Path, relative: &Path) -> bool {
    assert!(relative.is_relative(), "the walk names directories relative to the root");
    // A nested `.git` (a directory, or the file a worktree has) marks another checkout.
    let is_checkout = root.join(relative).join(GIT_DIRECTORY).exists();
    let excluded = [
        GIT_DIRECTORY,
        BUILD_DIRECTORY,
        LINTS_BUILD_DIRECTORY,
        DOCUMENTS_DIRECTORY,
        FIXTURE_DIRECTORY,
        ROOT_AGENT_DIRECTORY,
        BAZEL_LINK_DIRECTORY,
        RUNS_DIRECTORY,
    ];
    let is_excluded = excluded.map(Path::new).contains(&relative);
    is_checkout || is_excluded
}

/// The file-tree rules on every file of [`tree_files`]: `orphan-module` in [`workspace`], and
/// `executable` here, which reads a file's mode, which a workspace case cannot set.
fn check_tree_files(root: &Path) -> io::Result<Vec<Violation>> {
    let files = tree_files(root)?;
    let mut violations = workspace::orphan_module_violations(root, &files)?;
    violations.extend(executable_violations(root, &files)?);
    assert!(violations.iter().all(|violation| violation.path.is_relative()), "relative paths");
    Ok(violations)
}

/// `executable`: only the files of [`executables::EXECUTABLES`] have an executable bit.
fn executable_violations(root: &Path, files: &[PathBuf]) -> io::Result<Vec<Violation>> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut violations = Vec::new();
    for file in files {
        let mode = fs::metadata(root.join(file))?.permissions().mode();
        let is_listed = executables::EXECUTABLES.map(Path::new).contains(&file.as_path());
        if mode & 0o111 != 0 && !is_listed {
            let message = format!(
                "the file has an executable bit (mode {:o}); remove it with `chmod -x`, or, for \
                 a script that is run directly, list it in `EXECUTABLES` in \
                 xtask/src/tidy/executables.rs (TIGER_STYLE.md, Tooling)",
                mode & 0o777
            );
            violations.push(Violation::new(file, 0, "executable", message));
        }
    }
    assert!(violations.len() <= files.len(), "one violation per file at most");
    Ok(violations)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::{Path, PathBuf};
    use std::{fs, process};

    use super::scratch::Scratch;
    use super::{
        FileKind, Scope, check, check_single_file, check_with_policy, is_product, registry,
        rules_doc,
    };

    // Goal: the repository itself is tidy. This is what makes tidy part of every dev test run. In a
    // mutation run it reads the unmutated checkout (`unmutated`), so that only a mutant of tidy's
    // code, never the instrumented text of the mutation tool's copy, can fail it.
    #[test]
    fn workspace_is_tidy() {
        let violations = check(&super::unmutated::tidied_root()).expect("workspace is readable");
        let report: Vec<String> = violations.iter().map(ToString::to_string).collect();
        assert_eq!(report.join("\n"), "", "tidy found violations");
    }

    /// The header of a nami crate's root, which `crate-header` asks for (ADR-0033, point 1).
    const CRATE_HEADER: &str = "#![warn(\n    clippy::print_stdout,\n    \
                                clippy::print_stderr,\n    clippy::std_instead_of_core,\n    \
                                clippy::std_instead_of_alloc\n)]\n\
                                #![doc(test(attr(deny(warnings))))]\n";

    /// A workspace in which every workspace rule fires, with files that the walk must skip or
    /// that the rules must spare.
    fn broken_workspace(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        // A row for a file that holds no suppression, which `expect-listed` reports.
        scratch.write("xtask/expect-budget.txt", "1\nxtask/src/gone.rs dead_code 1\n");
        scratch.write("docs/design/README.md", "# Policy\n");
        // Its title does not name its number, which `adr-number` reports.
        scratch.write("docs/design/0001-x.md", "# x\n\n- Status: Accepted\n");
        scratch.write("docs/design/notes.md", "# Not an ADR, and not the index\n");
        // A technical ADR that amends a policy ADR and has a status that no ADR on `main` has,
        // which `adr-status` and `adr-in-force` report, and a committed technical index that
        // lists it.
        let sections = "## Context\n## Decision\n## Enforcement\n## Consequences\n\
                        ## Alternatives considered\n## Evidence\n";
        let technical = format!(
            "# ADR-0035: y\n\n- Status: Proposed\n- Amends: ADR-0001\n- Summary: S.\n\n{sections}"
        );
        scratch.write("docs/decisions/0035-y.md", &technical);
        scratch.write("docs/decisions/README.md", "# Technical\n\n| [0035](0035-y.md) |\n");
        // A suppression in a document, which nothing compiles.
        scratch.write("docs/decisions/x.rs", "#![expect(dead_code, reason = \"ADR-0001\")]\n");
        scratch.write("docs/RULES.md", "# A committed copy of the rules document\n");
        // Built at run time, so that this file cites no missing ADR itself.
        // The last line cites a path that is not there, which `cross-ref` reports.
        scratch.write(
            "docs/notes.md",
            &format!("# Notes\n\nSee ADR-{}.\nSee `docs/gone.md`.\n", "0044"),
        );
        scratch.write("crates/demo/Cargo.toml", "[dependencies]\nserde = \"1\"\n");
        let long = format!("fn a() {{\n{}}}\n", "    let _x = 1;\n".repeat(9));
        scratch.write("crates/demo/src/lib.rs", &long);
        scratch.write("crates/demo/src/a.snap.new", "");
        // A reference test whose goal comment names no tier.
        scratch.write("crates/reference/Cargo.toml", "[package]\nname = \"reference\"\n");
        scratch.write("crates/reference/tests/a.rs", "// Goal: x.\n#[test]\nfn a() {}\n");
        scratch.write("Cargo.toml", "[workspace.dependencies]\nlibm = { package = \"serde\" }\n");
        // A digest that is not the manifest's: the lockfile is stale.
        let stale = format!("\"FILE:@@//Cargo.toml {}\",\n", "0".repeat(64));
        scratch.write("MODULE.bazel.lock", &stale);
        scratch.write("target/ignored/skipped.rs", "fn a() { loop {} }");
        scratch.write("xtask/fixtures/clippy/skipped.rs", "fn a() { loop {} }\n");
        // Only the root `.claude/` is skipped; one inside a crate is checked like any source.
        scratch.write("crates/demo/src/.claude/b.rs", "fn b() { loop {} }\n");
        scratch.write(".claude/agents/c.rs", "fn c() { loop {} }\n");
        // A nested checkout outside `.claude/`, so that the nested-`.git` rule itself is tested.
        scratch.write("other-checkout/.git", "gitdir: elsewhere\n");
        scratch.write("other-checkout/crates/old/src/lib.rs", "fn a() { loop {} }");
        write_broken_plans(&scratch);
        // The file-tree rule: an executable that is not listed.
        scratch.write("xtask/run.sh", "x\n");
        let executable = fs::Permissions::from_mode(0o755);
        fs::set_permissions(scratch.root().join("xtask/run.sh"), executable).unwrap();
        scratch
    }

    fn task_json(task_id: &str, depends_on: &str, owner_path: &str) -> String {
        format!(
            "{{\"id\": \"{task_id}\", \"title\": \"A task\", \"depends_on\": [{depends_on}], \
             \"owner_paths\": [\"{owner_path}\"], \"acceptance\": [\"a_test\"], \
             \"passes\": false}}"
        )
    }

    /// Plans that break the plan rules: a directory without its two files, a task list that is
    /// not JSON, a task without a section that depends on a task that does not exist, and a
    /// completed plan with an open task.
    fn write_broken_plans(scratch: &Scratch) {
        scratch
            .write("docs/exec-plans/active/empty/notes.md", "# Neither a plan nor a task list\n");
        scratch.write("docs/exec-plans/active/garbled/plan.md", "# A plan\n");
        scratch.write("docs/exec-plans/active/garbled/tasks.json", "{\n");
        let orphan = task_json("orphan", "\"missing\"", "crates/demo");
        scratch.write("docs/exec-plans/active/graph/plan.md", "# A plan without sections\n");
        scratch.write(
            "docs/exec-plans/active/graph/tasks.json",
            &format!("{{\"tasks\": [{orphan}]}}\n"),
        );
        let open = task_json("open", "", "crates/other");
        scratch.write("docs/exec-plans/completed/old/plan.md", "# Old\n\n### open\n");
        scratch.write(
            "docs/exec-plans/completed/old/tasks.json",
            &format!("{{\"tasks\": [{open}]}}\n"),
        );
    }

    /// Replaces the task with the missing dependency by two tasks that own the same path and
    /// may run at the same time. The owner-path rule runs only on a graph without other faults.
    fn write_overlapping_tasks(scratch: &Scratch) {
        let first = task_json("first", "", "crates/demo");
        let second = task_json("second", "", "crates/demo/src");
        scratch.write(
            "docs/exec-plans/active/graph/tasks.json",
            &format!("{{\"tasks\": [{first}, {second}]}}\n"),
        );
    }

    // Goal: a workspace with violations reports them, through every layer of the walk, sorted
    // by path; it skips build output and nested checkouts, the source rules skip tidy's
    // fixtures.
    #[test]
    fn check_reports_violations_in_a_fixture_workspace() {
        let scratch = broken_workspace("walk");
        let violations = check(scratch.root()).unwrap();
        let rules: Vec<&str> = violations.iter().map(|violation| violation.rule).collect();
        // `crates/demo` has no `[package]` table, so its `.rs` files lie in no package:
        // `orphan-module` reports each.
        assert_eq!(
            rules,
            ["runtime-dependency", "bazel-lockfile-fresh", "assertion-density"]
                .into_iter()
                .chain(["runtime-dependency", "orphan-module", "unbounded-loop"])
                .chain(["snapshot-draft", "crate-header", "orphan-module", "tier-tag", "rules-doc"])
                .chain(["adr-kind", "adr-status", "adr-in-force", "adr-index-doc"])
                .chain(["adr-id", "document-suppression", "adr-number"])
                .chain(["adr-section"; 6])
                .chain(["adr-status", "adr-summary", "adr-in-force", "adr-id"])
                .chain(["plan-files", "tasks-json", "plan-section", "task-graph", "plan-stage"])
                .chain(["adr-reference", "cross-ref", "expect-budget", "expect-listed"])
                .chain(["executable"])
                .collect::<Vec<_>>()
        );
        assert_eq!(violations[0].path, Path::new("Cargo.toml"));
        assert_eq!(violations[1].path, Path::new("MODULE.bazel.lock"));
        assert_eq!(violations[2].path, Path::new("crates/demo"));
        assert_eq!(violations[2].to_string().split(':').next(), Some("crates/demo"));
    }

    // Goal: a suppression in a document is reported once for the file, with its count, and the
    // walk goes on past it: the ratchet plants tidy's fixtures in the ADR directories too. The
    // same text in a source is no document's, and a document without one is not reported.
    #[test]
    fn a_suppression_in_a_document_is_reported() {
        let scratch = broken_workspace("document-suppression");
        let text = "#[expect(dead_code, reason = \"x\")]\n#[gamma::skip]\nfn a() {}\n";
        scratch.write("docs/design/y.rs", text);
        scratch.write("xtask/src/y.rs", text);
        let violations = check(scratch.root()).expect("the walk ends without a panic");
        let reported: Vec<(&Path, u32, &str)> = violations
            .iter()
            .filter(|violation| violation.rule == "document-suppression")
            .map(|violation| (violation.path.as_path(), violation.line, violation.message.as_str()))
            .collect();
        let paths: Vec<&Path> = reported.iter().map(|&(path, _, _)| path).collect();
        assert_eq!(paths, [Path::new("docs/decisions/x.rs"), Path::new("docs/design/y.rs")]);
        assert!(reported.iter().all(|&(_, line, _)| line == 0), "one report for the whole file");
        assert!(reported[1].2.starts_with("2 suppression(s)"), "counted: {}", reported[1].2);
        let none = super::document_suppression(Path::new("docs/design/z.rs"), 0);
        assert!(none.is_none(), "a document without a suppression");
    }

    // Goal: every workspace rule in the registry fires on the broken workspace, and no workspace
    // rule fires that the registry does not know. A new workspace rule must be added to
    // `broken_workspace`, or this test fails. The owner-path rule needs a second look: it runs
    // only once the task graph has no other fault.
    #[test]
    fn every_workspace_rule_fires_in_a_broken_workspace() {
        let scratch = broken_workspace("workspace-rules");
        let mut violations = check(scratch.root()).unwrap();
        assert!(!fired(&violations).contains("task-owner-paths"), "the graph fault comes first");
        write_overlapping_tasks(&scratch);
        let overlapping = check(scratch.root()).unwrap();
        assert!(!fired(&overlapping).contains("task-graph"), "the graph fault is gone");
        violations.extend(overlapping);
        let registered: BTreeSet<&str> =
            registry::rule_ids_of(registry::RuleKind::Workspace).collect();
        let fired: BTreeSet<&str> =
            fired(&violations).into_iter().filter(|rule| registered.contains(rule)).collect();
        assert_eq!(fired, registered, "workspace rules that fired, against those registered");
    }

    /// A tree on which every rule passes: a task in a plan, an ADR with a `README.md` of prose, and
    /// a budget of zero suppressions.
    fn clean_workspace(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        scratch.write("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
        scratch.write("crates/demo/Cargo.toml", "[package]\nname = \"demo\"\n");
        let root = format!("//! A crate without violations.\n{CRATE_HEADER}");
        scratch.write("crates/demo/src/lib.rs", &root);
        scratch.write("xtask/expect-budget.txt", "0\n");
        let adr_sections = "## Context\n## Decision\n## Enforcement\n## Consequences\n\
                            ## Alternatives considered\n## Evidence\n";
        let adr = format!("# ADR-0000: A decision\n\n- Summary: A rule.\n\n{adr_sections}");
        scratch.write("docs/design/0000-a-decision.md", &adr);
        scratch.write("docs/design/README.md", "# Policy\n\nRun `cargo xtask adr index`.\n");
        scratch.write("docs/exec-plans/active/all/plan.md", "# All\n\n### a-task\n");
        let task = task_json("a-task", "", "crates/demo");
        let tasks = format!("{{\"tasks\": [{task}]}}\n");
        scratch.write("docs/exec-plans/active/all/tasks.json", &tasks);
        scratch
    }

    fn fired(violations: &[super::Violation]) -> BTreeSet<&'static str> {
        violations.iter().map(|violation| violation.rule).collect()
    }

    // Goal: tidy's parts together are the whole check, and each reports only what it reads, so
    // that a build system may run each part over just those files. Method: violations in a
    // clean workspace's sources, documents and citations; the parts' violations, merged and
    // sorted, are the whole check's, and each part reports only its own kind.
    #[test]
    fn the_parts_together_are_the_whole_check() {
        use super::{Part, check_part};
        let tree = clean_workspace("parts-tree");
        tree.write("crates/demo/src/lib.rs", "mod cites;\nfn a() { loop {} }\n");
        tree.write(
            "crates/demo/Cargo.toml",
            "[package]\nname = \"demo\"\n[dependencies]\nserde = \"1\"\n",
        );
        tree.write("docs/design/0001-x.md", "# x\n\n- Status: Accepted\n");
        // Built at run time, so that this file cites no missing ADR itself.
        tree.write("crates/demo/src/cites.rs", &format!("//! See ADR-{}.\n", "9999"));
        let parts = Part::ALL.map(|part| check_part(tree.root(), part).unwrap());
        let [sources, documents, references] = &parts;
        assert!(parts.iter().all(|found| !found.is_empty()), "each part finds its violations");
        let in_docs = |violation: &super::Violation| violation.path.starts_with("docs");
        assert!(!sources.iter().any(in_docs), "the sources part reports no document");
        assert!(documents.iter().all(in_docs), "the documents part reports only documents");
        let cited = |violation: &super::Violation| violation.rule == "adr-reference";
        assert!(references.iter().all(cited), "the references part reports only citations");
        assert!(!sources.iter().chain(documents).any(cited), "citations are judged once");
        let mut merged = parts.concat();
        merged.sort_by(|left, right| {
            (&left.path, left.line, left.rule).cmp(&(&right.path, right.line, right.rule))
        });
        assert_eq!(merged, check(tree.root()).unwrap(), "the parts are the whole check");
        let names = ["sources", "documents", "references"];
        assert_eq!(Part::ALL.map(Some), names.map(Part::parse), "each part has its name");
        assert_eq!(Part::parse("all"), None, "only the parts are names");
    }

    // Goal: the walk checks the title of every document: at the root, directly in `docs/`, in an
    // ADR directory and deeper, one that is not UTF-8 too. `CLAUDE.md`, a template and a
    // crate's Markdown are not read. Method: the same text without a title at each path.
    #[test]
    fn every_document_has_its_title_checked() {
        let tree = clean_workspace("titles");
        let titled = |root: &Path| -> Vec<PathBuf> {
            let violations = check(root).unwrap();
            let found = violations.into_iter().filter(|found| found.rule == "markdown-title");
            found.map(|violation| violation.path).collect()
        };
        assert_eq!(titled(tree.root()), Vec::<PathBuf>::new(), "a clean tree");
        let spared = ["CLAUDE.md", ".github/pull_request_template.md", "crates/demo/README.md"];
        let read = [
            "README.md",
            "docs/a.md",
            "docs/decisions/0002-b.md",
            "docs/design/notes.md",
            "docs/research/deep/c.md",
        ];
        for path in spared.into_iter().chain(read) {
            tree.write(path, "No title.\n");
        }
        fs::write(tree.root().join("docs/research/latin.md"), b"caf\xE9\n").unwrap();
        let found = titled(tree.root());
        let expected = read.into_iter().chain(["docs/research/latin.md"]).map(PathBuf::from);
        assert_eq!(found, expected.collect::<Vec<_>>());
    }

    // Goal: a foreign gate still runs every other rule, the guards against a committed rules
    // document or ADR index included, and reads the `#[expect]` budget from the policy
    // directory, not from the tree it judges.
    #[test]
    fn foreign_gate_runs_the_other_rules_with_the_policy_budget() {
        let tree = clean_workspace("policy-tree");
        let policy = Scratch::new("policy-budget");
        policy.write("xtask/expect-budget.txt", "0\n");
        tree.write("xtask/expect-budget.txt", "7\n");
        let foreign = check_with_policy(tree.root(), policy.root()).unwrap();
        assert_eq!(foreign, Vec::new(), "the tree cannot raise its own budget");
        assert_eq!(fired(&check(tree.root()).unwrap()), BTreeSet::from(["expect-budget"]));
        policy.write("xtask/expect-budget.txt", "1\n");
        let over = check_with_policy(tree.root(), policy.root()).unwrap();
        assert_eq!(fired(&over), BTreeSet::from(["expect-budget"]), "the policy's budget counts");
        policy.write("xtask/expect-budget.txt", "0\n");
        tree.write("crates/demo/src/lib.rs", "fn a() { loop {} }\n");
        tree.write(
            "crates/demo/Cargo.toml",
            "[package]\nname = \"demo\"\n[dependencies]\nserde = \"1\"\n",
        );
        tree.write("docs/design/0001-x.md", "# x\n\n- Status: Accepted\n");
        tree.write(rules_doc::RULES_DOC, "# Rules of another revision\n");
        tree.write("docs/design/README.md", "# Policy\n\n| ADR | Title |\n");
        let broken = check_with_policy(tree.root(), policy.root()).unwrap();
        let expected = [
            "adr-in-force",
            "adr-index-doc",
            "adr-number",
            "adr-section",
            "adr-status",
            "adr-summary",
            "crate-header",
            "rules-doc",
            "runtime-dependency",
            "unbounded-loop",
        ];
        assert_eq!(fired(&broken), BTreeSet::from(expected), "source and tree rules still run");
    }

    /// A Rust source with `reasoned` cargo-gamma directives that give a reason, `bare` that
    /// give none, and the `expect`s of `lints`, one each.
    fn suppressing(reasoned: u32, lints: &[&str], bare: u32) -> String {
        let expects =
            lints.iter().map(|lint| format!("#![expect({lint}, reason = \"ADR-0006\")]\n"));
        let mut text = format!("//! Suppressions.\n{CRATE_HEADER}{}", expects.collect::<String>());
        for _ in 0..reasoned {
            text.push_str("// #[gamma::skip(reason = \"an equivalent mutant\")]\n");
        }
        for _ in 0..bare {
            text.push_str("// #[gamma::skip]\n");
        }
        text
    }

    // Goal: a foreign gate accepts a rise of a file's `gamma` row only by exactly the reasoned
    // directives that the file gains against the base (ADR-20261217-1032). Method: a base with
    // one reasoned directive in its row; heads that add two reasoned ones with their exact
    // rise, with a rise of one more, with one of the two unreasoned, and with an
    // `unsafe_code` or `clippy::` row raised by an `expect` beside an exact `gamma` rise.
    #[test]
    fn foreign_gate_accepts_a_gamma_rise_of_the_new_reasoned_directives() {
        let source = "crates/demo/src/lib.rs";
        let base = Scratch::new("gamma-rise-base");
        base.write("xtask/expect-budget.txt", &format!("1\n{source} gamma 1\n"));
        base.write(source, &suppressing(1, &[], 0));
        let tree = clean_workspace("gamma-rise-tree");
        let judge = |text: &str, budget: &str| {
            tree.write(source, text);
            tree.write("xtask/expect-budget.txt", budget);
            fired(&check_with_policy(tree.root(), base.root()).unwrap())
        };
        let exact = judge(&suppressing(3, &[], 0), &format!("3\n{source} gamma 3\n"));
        assert_eq!(exact, BTreeSet::new(), "a rise of the new reasoned directives passes");
        let own = check(tree.root()).unwrap();
        assert_eq!(own, Vec::new(), "the head's own gate agrees with its budget");
        let one_more = judge(&suppressing(3, &[], 0), &format!("4\n{source} gamma 4\n"));
        assert!(one_more.contains("expect-listed"), "a row one above the new directives fails");
        assert!(one_more.contains("expect-budget"), "and its total is not raised");
        let bare = judge(&suppressing(2, &[], 1), &format!("3\n{source} gamma 3\n"));
        assert!(bare.contains("expect-listed"), "a directive without a reason pays for none");
        assert!(bare.contains("expect-budget"), "nor raises the total");
        // The other row rises by 1, as much as the reasoned directives gained, so only the
        // kind refuses it.
        for lint in ["unsafe_code", "clippy::exit"] {
            let rows = format!("3\n{source} gamma 2\n{source} {lint} 1\n");
            let other = judge(&suppressing(2, &[lint], 0), &rows);
            assert!(other.contains("expect-listed"), "a new `{lint}` row needs a human");
            assert!(other.contains("expect-budget"), "and so does its part of the total");
        }
    }

    // Goal: the rise of a `gamma` row is counted from none where the base has no row, or no
    // such file, and per file as a net change, and a refused rise names the reasoned
    // directives gained (ADR-20261217-1032). Method: a base whose file holds no directive and
    // no row, and a base without the file: each accepts an exact rise and refuses a row one
    // too high, and the refusal names the gain; a head without a budget file is refused; a
    // reasoned directive swapped for another in the file gains none.
    #[test]
    fn foreign_gate_counts_a_gamma_rise_from_no_row_and_per_file() {
        let source = "crates/demo/src/lib.rs";
        let tree = clean_workspace("gamma-new-tree");
        let judge = |base: &Scratch, text: &str, budget: Option<&str>| {
            tree.write(source, text);
            let budget_path = tree.root().join("xtask/expect-budget.txt");
            match budget {
                Some(rows) => tree.write("xtask/expect-budget.txt", rows),
                None => fs::remove_file(&budget_path).unwrap(),
            }
            check_with_policy(tree.root(), base.root()).unwrap()
        };
        let no_row = Scratch::new("gamma-no-row-base");
        no_row.write("xtask/expect-budget.txt", "0\n");
        no_row.write(source, &suppressing(0, &[], 0));
        let no_file = Scratch::new("gamma-no-file-base");
        no_file.write("xtask/expect-budget.txt", "0\n");
        for base in [&no_row, &no_file] {
            let two = suppressing(2, &[], 0);
            let exact = judge(base, &two, Some(&format!("2\n{source} gamma 2\n")));
            assert_eq!(exact, Vec::new(), "a first row of the new reasoned directives passes");
            let high = judge(base, &two, Some(&format!("3\n{source} gamma 3\n")));
            let refused: Vec<&super::Violation> =
                high.iter().filter(|violation| violation.rule == "expect-listed").collect();
            assert!(!refused.is_empty(), "a first row one too high fails: {high:?}");
            let named = refused.iter().all(|violation| violation.message.contains(", 2 here,"));
            assert!(named, "and names the gain: {high:?}");
            let unlisted = judge(base, &two, None);
            assert!(fired(&unlisted).contains("expect-listed"), "a tree without rows lists none");
        }
        let one = Scratch::new("gamma-swap-base");
        one.write("xtask/expect-budget.txt", &format!("1\n{source} gamma 1\n"));
        one.write(source, &suppressing(1, &[], 0));
        let directive = "// #[gamma::skip(reason = \"another mutant\")]\n";
        let swapped = format!("//! Swapped.\n{CRATE_HEADER}{directive}");
        let swap = judge(&one, &swapped, Some(&format!("1\n{source} gamma 1\n")));
        assert_eq!(swap, Vec::new(), "a swapped directive needs no rise");
        let plus = format!("{swapped}// #[gamma::skip(reason = \"a third mutant\")]\n");
        let raised = judge(&one, &plus, Some(&format!("2\n{source} gamma 2\n")));
        assert_eq!(raised, Vec::new(), "beside a swap, one new directive pays for one");
        let bare = format!("{swapped}// #[gamma::skip]\n");
        let unpaid = judge(&one, &bare, Some(&format!("2\n{source} gamma 2\n")));
        assert!(fired(&unpaid).contains("expect-listed"), "the swap gains nothing more");
    }

    // Goal: the single-file entry point reports what the whole-tree check reports for that
    // file, and nothing for files without rules.
    #[test]
    fn single_file_check_matches_the_walk() {
        let scratch = broken_workspace("single-file");
        let rules = |relative: &str, text: &str| -> Vec<&'static str> {
            let violations = check_single_file(scratch.root(), Path::new(relative), text).unwrap();
            violations.iter().map(|violation| violation.rule).collect()
        };
        assert_eq!(rules("crates/demo/Cargo.toml", "[dependencies]\nserde = \"1\"\n").len(), 1);
        assert_eq!(rules("crates/demo/Cargo.toml", "[dependencies]\ndemo = \"1\"\n").len(), 0);
        assert_eq!(rules("crates/demo/src/lib.rs", "fn a() { loop {} }"), ["unbounded-loop"]);
        let accepted = rules("docs/design/0001-x.md", "# x\n\n- Status: Accepted\n");
        assert_eq!(accepted.len(), 8, "{accepted:?}");
        assert!(accepted.contains(&"adr-status"), "an old status is malformed: {accepted:?}");
        assert_eq!(rules("crates/demo/src/a.snap.new", ""), ["snapshot-draft"]);
        assert_eq!(
            rules("Cargo.toml", "[workspace.dependencies.libm]\npackage = \"a\"\n").len(),
            1
        );
        let action = ".github/actions/setup/action.yml";
        let step = "runs:\n  steps:\n    - shell: bash\n      run: cargo install just\n";
        assert_eq!(rules(action, step), ["cargo-locked"], "a composite action's step");
        assert_eq!(rules(action, &step.replace("install", "install --locked")), Vec::<&str>::new());
        assert_eq!(rules(".cargo/config.toml", "[patch.crates-io]\n"), ["cargo-config-override"]);
        assert_eq!(rules(".cargo/config.toml", "[alias]\n"), Vec::<&str>::new());
        assert_eq!(rules("docs/RULES.md", "# stale"), Vec::<&str>::new(), "a workspace rule");
        assert_eq!(rules("README.md", "# loop {}"), Vec::<&str>::new());
        assert_eq!(rules("README.md", "loop {}"), ["markdown-title"]);
        assert_eq!(rules("CLAUDE.md", "@AGENTS.md"), Vec::<&str>::new(), "an include");
    }

    // Goal: the single-file entry point reads the tree's apps and passes them to the manifest
    // check, so a nami crate's dev-dependency on an app under `apps/` is reported there; an app
    // manifest that names no package makes the check fail rather than pass.
    #[test]
    fn single_file_check_reports_a_dev_dependency_on_an_app() {
        let scratch = Scratch::new("single-file-app");
        scratch.write("crates/demo/Cargo.toml", "[package]\nname = \"demo\"\n");
        scratch.write("apps/taskui/Cargo.toml", "[package]\nname = \"taskui\"\n");
        let relative = Path::new("crates/demo/Cargo.toml");
        let manifest = "[dev-dependencies]\ntaskui = { path = \"../../apps/taskui\" }\n";
        let violations = check_single_file(scratch.root(), relative, manifest).unwrap();
        let found: Vec<(&str, u32)> =
            violations.iter().map(|violation| (violation.rule, violation.line)).collect();
        assert_eq!(found, [("runtime-dependency", 2)], "the app is reported: {violations:?}");
        assert!(violations[0].message.starts_with("dev-dependency `taskui` is an app"));
        scratch.write("apps/c/Cargo.toml", "[package]\nversion = \"1\"\n");
        let unnamed = check_single_file(scratch.root(), relative, manifest);
        assert!(unnamed.is_err(), "an app without a name fails the check: {unnamed:?}");
    }

    // Goal: a violation prints as `path:line: error[<rule>]: message`.
    #[test]
    fn violations_print_in_compiler_style() {
        let violation = super::Violation::new(Path::new("a.rs"), 3, "debt-marker", "what; fix");
        assert_eq!(violation.to_string(), "a.rs:3: error[debt-marker]: what; fix");
    }

    // Goal: a document that is not UTF-8, whose citations cannot be read, is reported and not
    // skipped. Method: one byte of Latin-1 in it, beside a document that is fine.
    #[test]
    fn cross_ref_reports_a_document_that_is_not_utf8() {
        let scratch = Scratch::new("cross-ref-latin");
        scratch.write("Cargo.toml", "[workspace]\n");
        scratch.write("docs/fine.md", "See `docs/latin.md`.\n");
        fs::write(scratch.root().join("docs/latin.md"), b"caf\xE9 `docs/gone.md`\n").unwrap();
        let violations = super::cross_ref_violations(scratch.root()).unwrap();
        let found: Vec<(&Path, &str)> =
            violations.iter().map(|violation| (violation.path.as_path(), violation.rule)).collect();
        assert_eq!(found, [(Path::new("docs/latin.md"), "cross-ref")], "only the Latin-1 file");
        assert!(violations[0].message.contains("not UTF-8"), "{}", violations[0].message);
    }

    // Goal: a suppression whose reason names no ADR and no issue is reported at its line, wherever
    // the attribute stands, and one without a reason too; an ADR's id or an issue's number in the
    // reason passes, and a method called `expect` is no suppression.
    #[test]
    fn expect_cites_record_rule_fires() {
        let lines = |text: &str| -> Vec<u32> {
            let root = crate::workspace_root();
            let found = check_single_file(&root, Path::new("xtask/src/a.rs"), text).unwrap();
            let cited = found.iter().filter(|violation| violation.rule == "expect-cites-record");
            cited.map(|violation| violation.line).collect()
        };
        let firing = [
            "\n#[expect(dead_code, reason = \"later\")]\nfn a() {}\n",
            "\n#![expect(dead_code, reason = \"ADR-NNNN\")]\n",
            "\n#[expect(dead_code, reason = \"# 12\")]\nfn a() {}\n",
            "\n#[expect(dead_code)]\nfn a() {}\n",
            "\n#[cfg_attr(unix, expect(dead_code, reason = \"later\"))]\nfn a() {}\n",
            "macro_rules! m { () => {\n#[expect(dead_code, reason = \"later\")] fn a() {} } }\n",
        ];
        for text in firing {
            assert_eq!(lines(text), [2], "{text}");
        }
        let passing = [
            "#[expect(dead_code, reason = \"it is needed (ADR-0014)\")]\nfn a() {}\n",
            "#[expect(dead_code, reason = \"it is needed (ADR-20261206-1451)\")]\nfn a() {}\n",
            "#[expect(dead_code, reason = \"until #77\")]\nfn a() {}\n",
            "fn a() { b().expect(\"later\"); }\n",
        ];
        for text in passing {
            assert_eq!(lines(text), [0; 0], "{text}");
        }
    }

    // Goal: a rule id that is not in the registry cannot be reported.
    #[test]
    #[should_panic(expected = "tidy rule `no-such-rule` is not in the registry")]
    fn unregistered_rules_cannot_be_reported() {
        let _violation = super::Violation::new(Path::new("a.rs"), 3, "no-such-rule", "what; fix");
    }

    // Goal: skipped directories are recognised from paths relative to the root.
    #[test]
    fn skipped_directories_are_recognised() {
        let root = crate::workspace_root();
        assert!(super::is_skipped(&root, Path::new("target")), "build output is skipped");
        assert!(super::is_skipped(&root, Path::new("xtask/fixtures")), "fixtures are skipped");
        assert!(!super::is_skipped(&root, Path::new("crates")), "sources are walked");
        assert!(!super::is_skipped(&root, Path::new("crates/fixtures")), "only tidy's fixtures");
        assert!(super::is_skipped(&root, Path::new(".claude")), "agent configuration is skipped");
        assert!(!super::is_skipped(&root, Path::new("crates/.claude")), "only at the root");
        assert!(super::is_skipped(&root, Path::new(".bazel")), "Bazel's links are skipped");
        assert!(!super::is_skipped(&root, Path::new("crates/.bazel")), "only at the root");
        assert!(super::is_skipped(&root, Path::new("docs")), "the documents have their own walk");
        assert!(super::is_skipped(&root, Path::new("lints/target")), "the lints' build output");
        assert!(super::is_skipped(&root, Path::new(".git")), "the root's git data");
        let modules = [
            "crates/base/src/docs",
            "crates/base/src/target",
            "crates/base/docs",
            "crates/base/target",
            "xtask/target",
        ];
        for module in modules {
            assert!(!super::is_skipped(&root, Path::new(module)), "{module} is read");
        }
    }

    // Goal: neither walk enters the root's `runs/`, where the examples' configurations write, and
    // both read a directory of that name elsewhere. Method: a source file in each, listed by both.
    #[test]
    fn the_runs_at_the_root_are_skipped() {
        let scratch = Scratch::new("runs-walk");
        scratch.write("runs/sod/restart/000000.ndf/a.rs", "\n");
        scratch.write("crates/a/src/runs/b.rs", "\n");
        let read = [Path::new("crates/a/src/runs/b.rs")];
        let source = super::files_below(scratch.root(), Path::new("")).unwrap();
        assert_eq!(source, read, "the source walk");
        assert_eq!(super::tree_files(scratch.root()).unwrap(), read, "the tree walk");
    }

    // Goal: paths map to the scopes whose rules apply to them.
    #[test]
    fn scopes_follow_the_crate_layout() {
        assert_eq!(Scope::of_path(Path::new("crates/base/src/index.rs")), Scope::IndexModule);
        assert_eq!(Scope::of_path(Path::new("crates/base/src/lib.rs")), Scope::Crate);
        assert_eq!(Scope::of_path(Path::new("crates/kernels/src/reduce.rs")), Scope::Kernels);
        assert_eq!(Scope::of_path(Path::new("xtask/src/tidy.rs")), Scope::Tooling);
        for product in ["crates/base/src/lib.rs", "apps/viewer/src/main.rs"] {
            assert!(is_product(Path::new(product)), "{product} is held to the full set");
        }
        for tool in ["xtask/src/tidy.rs", "task-model/src/lib.rs", "lints/src/lib.rs", "a.rs"] {
            assert!(!is_product(Path::new(tool)), "{tool} is held to the baseline");
        }
    }

    // Goal: the walk reads sources below no skipped directory, and the documents with rules,
    // and nothing else below the root's `docs/`, `.git/` and `target/`, `lints/target/`, tidy's
    // fixtures or the root `.claude/`; a directory of the same name elsewhere is read.
    #[test]
    fn walked_files_are_recognised() {
        let root = crate::workspace_root();
        let walked = |path: &str| super::is_walked(&root, Path::new(path));
        assert!(walked("crates/solver/src/r1.rs"));
        assert!(walked("xtask/src/r1.rs"));
        assert!(walked("r1.rs"));
        assert!(walked("docs/design/0099-x.md"));
        assert!(walked("docs/TIGER_STYLE.md"));
        assert!(walked("docs/decisions/0099-x.md"), "both ADR directories are documents");
        assert!(walked("docs/exec-plans/completed/a/plan.md"), "every Markdown file is a document");
        assert!(!walked("docs/exec-plans/completed/r1.rs"));
        assert!(!walked(".claude/agents/r1.rs"));
        assert!(!walked("lints/target/r1.rs"));
        assert!(!walked("xtask/fixtures/tidy/r1.rs"));
        assert!(!walked("target/debug/r1.rs"));
        assert!(!walked(".git/r1.rs"));
        assert!(walked("crates/a/.claude/r1.rs"), "only the root .claude is skipped");
        assert!(walked("crates/a/docs/r1.rs"), "only the root `docs` is skipped");
        assert!(walked("crates/base/src/target/r1.rs"), "a module directory `target` is code");
        assert!(walked("crates/base/target/r1.rs"), "only the named `target` directories");
        assert!(walked(".github/actions/docs/action.yml"), "an action's directory is any name");
        assert!(walked(".github/actions/a/target/action.yml"), "at any depth");
    }

    // Goal: the walk lists a composite action's metadata whatever its directories are called,
    // and a nested checkout below the actions directory is still skipped.
    #[test]
    fn walk_lists_actions_in_directories_of_any_name() {
        let scratch = Scratch::new("action-walk");
        for relative in [".github/actions/docs/action.yml", ".github/actions/a/target/action.yml"] {
            scratch.write(relative, "name: an action\n");
        }
        scratch.write(".github/actions/checkout/.git", "gitdir: elsewhere\n");
        scratch.write(".github/actions/checkout/action.yml", "");
        let listed = super::files_below(scratch.root(), Path::new("")).unwrap();
        let actions: Vec<&Path> = listed.iter().map(AsRef::as_ref).collect();
        assert_eq!(
            actions,
            [".github/actions/a/target/action.yml", ".github/actions/docs/action.yml"]
                .map(Path::new),
            "every action outside a nested checkout"
        );
    }

    // Goal: ADR files are recognised by their four-digit prefix.
    #[test]
    fn adr_file_names_are_recognised() {
        use super::is_adr_file_name;
        assert!(is_adr_file_name("0013-lint-table-refinements.md"));
        assert!(!is_adr_file_name("README.md"));
        assert!(!is_adr_file_name("13-x.md"));
        assert!(!is_adr_file_name("0013_x.md"), "the number must be followed by a dash");
        assert!(!is_adr_file_name("abcd-x.md"), "the prefix must be digits");
        assert!(!is_adr_file_name("0013-x.txt"), "ADRs are Markdown");
    }

    // Goal: paths map to the file kinds whose rules apply to them, and near misses do not.
    #[test]
    fn file_kinds_follow_the_layout() {
        let kind = |path: &str| FileKind::of_path(Path::new(path));
        assert_eq!(kind("crates/base/src/lib.rs"), FileKind::RustSource);
        assert_eq!(kind("build.rs"), FileKind::RustSource);
        assert_eq!(kind("crates/base/Cargo.toml"), FileKind::CrateManifest);
        assert_eq!(kind("Cargo.toml"), FileKind::WorkspaceManifest);
        assert_eq!(kind("xtask/Cargo.toml"), FileKind::PackageManifest);
        assert_eq!(kind("lints/Cargo.toml"), FileKind::Other, "the lints' `[lib]` is protected");
        assert_eq!(kind("apps/taskui/Cargo.toml"), FileKind::PackageManifest);
        assert_eq!(kind("crates/base/sub/Cargo.toml"), FileKind::PackageManifest);
        assert_eq!(kind(".cargo/config.toml"), FileKind::CargoConfig);
        assert_eq!(kind(".cargo/config"), FileKind::CargoConfig, "the older name");
        assert_eq!(kind("lints/.cargo/config.toml"), FileKind::CargoConfig, "cargo reads any");
        assert_eq!(kind(".cargo/mutants.toml"), FileKind::Other);
        assert_eq!(kind("config.toml"), FileKind::Other, "only in `.cargo`");
        assert_eq!(kind("a.cargo/config.toml"), FileKind::Other, "whole components");
        assert_eq!(kind("docs/design/0001-dependency-policy.md"), FileKind::Adr);
        assert_eq!(kind("docs/design/README.md"), FileKind::Document);
        assert_eq!(kind("docs/decisions/0035-scope-and-roadmap.md"), FileKind::Adr);
        assert_eq!(kind("docs/decisions/README.md"), FileKind::Document);
        assert_eq!(kind("docs/0001-dependency-policy.md"), FileKind::Document);
        assert_eq!(kind("docs/learnings/2026-11-25-a.md"), FileKind::Document, "at any depth");
        assert_eq!(kind("docs/TIGER_STYLE.md"), FileKind::Document);
        assert_eq!(kind("README.md"), FileKind::Document, "at the root");
        assert_eq!(kind("CLAUDE.md"), FileKind::Other, "it only includes `AGENTS.md`");
        assert_eq!(kind("bazel/README.md"), FileKind::Other, "neither in `docs/` nor at the root");
        assert_eq!(kind("docs/a.txt"), FileKind::Other, "not Markdown");
        assert_eq!(kind(".github/pull_request_template.md"), FileKind::Other, "a template");
        assert_eq!(kind("crates/a/tests/snapshots/a.snap.new"), FileKind::SnapshotDraft);
        assert_eq!(kind("crates/a/tests/snapshots/a.snap"), FileKind::Other);
        assert_eq!(kind(".github/workflows/ci.yml"), FileKind::Workflow);
        assert_eq!(kind(".github/actions/setup/action.yml"), FileKind::CompositeAction);
        assert_eq!(kind(".github/actions/setup/action.yaml"), FileKind::CompositeAction);
        assert_eq!(kind(".github/actions/a/b/action.yml"), FileKind::CompositeAction);
        assert_eq!(kind(".github/actions/setup/README.md"), FileKind::Other);
        assert_eq!(kind(".github/actions/setup/other.yml"), FileKind::Other, "not the metadata");
        assert_eq!(kind("action.yml"), FileKind::Other, "only the actions directory");
        assert_eq!(kind(".github/actions-old/action.yml"), FileKind::Other, "whole components");
        assert_eq!(kind(".github/workflows/ci.yaml"), FileKind::Workflow);
        assert_eq!(
            kind(".github/workflows/sub/ci.yml"),
            FileKind::Other,
            "GitHub reads no subdirectory"
        );
        assert_eq!(kind(".github/workflows/README.md"), FileKind::Other);
        assert_eq!(kind("justfile"), FileKind::Justfile);
        assert_eq!(kind("lints/justfile"), FileKind::Other, "only the root's recipes");
        assert!(FileKind::Workflow.reads_text(), "the workflow rule reads the triggers");
        assert!(FileKind::Justfile.reads_text(), "the cargo rule reads the recipes");
        assert!(FileKind::CompositeAction.reads_text(), "the cargo rule reads the steps");
        assert!(FileKind::RustSource.reads_text(), "source rules read the text");
        assert!(FileKind::CargoConfig.reads_text(), "the override rule reads the tables");
        assert!(!FileKind::SnapshotDraft.reads_text(), "a draft is reported by its name");
    }

    /// Gives the file at `path` in `scratch` every executable bit.
    fn make_executable(scratch: &Scratch, path: &str) {
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(scratch.root().join(path), mode).unwrap();
    }

    /// The `(path, rule)` pairs that the file-tree rules report on the tree at `root`.
    fn tree_findings(root: &Path) -> Vec<(String, &'static str)> {
        let violations = super::check_tree_files(root).unwrap();
        let findings: Vec<(String, &'static str)> = violations
            .iter()
            .map(|violation| (violation.path.display().to_string(), violation.rule))
            .collect();
        findings
    }

    /// The paths at which the file-tree rules report `rule` on the tree at `root`.
    fn tree_paths(root: &Path, rule: &str) -> Vec<String> {
        let findings = tree_findings(root);
        findings.into_iter().filter(|(_, found)| *found == rule).map(|(path, _)| path).collect()
    }

    // Goal: a file below a path that the walk skips, one that `.gitignore` names (machine-local
    // or build output) or a nested checkout, that git tracks all the same, as `git add -f` makes
    // it, is judged like any other file, a symbolic link to a file too; one that git does not
    // track is still skipped.
    #[test]
    fn tracked_files_are_judged() {
        let scratch = Scratch::new("tree-tracked-local");
        git(scratch.root(), &["init", "-q"]);
        let tracked =
            ["crates/a/.DS_Store", "tools-local/bin/tool", "target/a.bin", "lints/target/b.bin"];
        let untracked = [".bazelrc.local", ".DS_Store", "target/c.bin", ".bazel/d.bin"];
        for path in tracked.iter().chain(&untracked) {
            scratch.write(path, "x\n");
        }
        scratch.write(".bazel/e.bin", "x\n");
        symlink("a.bin", scratch.root().join("target/link.bin")).unwrap();
        for path in tracked.iter().chain(&untracked).chain(&[".bazel/e.bin"]) {
            make_executable(&scratch, path);
        }
        let mut add = vec!["add", "-f", "--", ".bazel/e.bin", "target/link.bin"];
        add.extend(tracked);
        git(scratch.root(), &add);
        scratch.write("docs/x/a.bin", "x\n");
        git(scratch.root(), &["add", "--", "docs/x/a.bin"]);
        scratch.write("docs/x/.git/HEAD", "x\n");
        scratch.write("docs/x/b.bin", "x\n");
        for path in ["docs/x/a.bin", "docs/x/b.bin"] {
            make_executable(&scratch, path);
        }
        let reported = tree_paths(scratch.root(), "executable");
        let expected = [
            ".bazel/e.bin",
            "crates/a/.DS_Store",
            "docs/x/a.bin",
            "lints/target/b.bin",
            "target/a.bin",
            "target/link.bin",
            "tools-local/bin/tool",
        ];
        assert_eq!(reported, expected, "the tracked local files, and not the untracked ones");
    }

    // Goal: a tracked symbolic link that leads to no file, one that dangles or one to a
    // directory, is an error that names it, below a path that the walk skips or not; a tracked
    // file deleted without `git rm`, or whose directory a file has replaced, is not, and is not
    // judged.
    #[test]
    fn tracked_links_to_no_file_fail() {
        let scratch = Scratch::new("tree-tracked-links");
        git(scratch.root(), &["init", "-q"]);
        scratch.write("target/deleted.bin", "x\n");
        scratch.write("target/replaced/c.bin", "x\n");
        scratch.write("docs/a/b.md", "x\n");
        git(scratch.root(), &["add", "-f", "--", "target/deleted.bin", "target/replaced/c.bin"]);
        fs::remove_file(scratch.root().join("target/deleted.bin")).unwrap();
        fs::remove_dir_all(scratch.root().join("target/replaced")).unwrap();
        scratch.write("target/replaced", "x\n");
        assert!(tree_findings(scratch.root()).is_empty(), "nothing to judge");
        let links = [
            ("target/gone.bin", "missing.bin"),
            ("target/docs", "../docs/a"),
            ("crates/docs", "../docs/a"),
        ];
        for (link, target) in links {
            fs::create_dir_all(scratch.root().join(link).parent().unwrap()).unwrap();
            symlink(target, scratch.root().join(link)).unwrap();
            git(scratch.root(), &["add", "-f", "--", link]);
            let error = super::check_tree_files(scratch.root()).unwrap_err().to_string();
            assert!(error.contains(&format!("{link}, a symbolic link")), "{error}");
            assert!(error.contains("leads to no file"), "{error}");
            git(scratch.root(), &["rm", "-q", "--cached", "--", link]);
            fs::remove_file(scratch.root().join(link)).unwrap();
        }
    }

    // Goal: a tracked name that is not UTF-8 is an error that spells its bytes, raised before
    // tidy reads the disk, so no such name is written; the names in UTF-8 are not errors.
    #[test]
    fn tracked_names_not_utf8_fail() {
        let scratch = Scratch::new("tree-tracked-names");
        scratch.write("target/a.bin", "x\n");
        let error = super::tracked_file(scratch.root(), b"target/\xffa.bin").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("`target/\\xffa.bin`"), "{message}");
        assert!(message.contains("not UTF-8"), "{message}");
        let kept = super::tracked_file(scratch.root(), b"target/a.bin").unwrap();
        assert_eq!(kept, Some(Path::new("target/a.bin").to_path_buf()), "a UTF-8 name is kept");
        let missing = super::tracked_file(scratch.root(), "target/é.bin".as_bytes()).unwrap();
        assert_eq!(missing, None, "a UTF-8 name that is not on disk is skipped");
    }

    /// Runs git with `arguments` in `root`, and asserts that it succeeds.
    fn git(root: &Path, arguments: &[&str]) {
        let status = process::Command::new("git").arg("-C").arg(root).args(arguments).status();
        assert!(status.unwrap().success(), "git {arguments:?} succeeds in {}", root.display());
    }

    // Goal: a file with any executable bit is reported, unless `EXECUTABLES` lists it.
    #[test]
    fn executable_rule_fires() {
        let scratch = Scratch::new("tree-executable");
        let modes = [("xtask/run.sh", 0o755), ("docs/a.md", 0o744), ("crates/a/b.rs", 0o641)];
        for (path, mode) in modes {
            scratch.write(path, "x\n");
            let permissions = fs::Permissions::from_mode(mode);
            fs::set_permissions(scratch.root().join(path), permissions).unwrap();
        }
        scratch.write("bazel/check.sh", "x\n");
        let listed = fs::Permissions::from_mode(0o755);
        fs::set_permissions(scratch.root().join("bazel/check.sh"), listed).unwrap();
        scratch.write("xtask/plain.sh", "x\n");
        let reported = tree_paths(scratch.root(), "executable");
        assert_eq!(reported, ["crates/a/b.rs", "docs/a.md", "xtask/run.sh"], "any bit counts");
    }
    // Goal: a `.rs` file below `crates/` or `apps/` that no `mod` reaches is reported, and so is
    // one outside every package (a workspace manifest without `[package]` is none); the crate
    // roots that Cargo finds and the files that `mod` reaches (gated, `mod.rs`, inside an
    // inline module, from a test root) are not. A `[package]` header with spaces and a comment,
    // or with a quoted key, opens a package. A file that only `#[path]` names is reported. No
    // file of a tool is.
    #[test]
    fn orphan_module_rule_fires() {
        let scratch = Scratch::new("tree-orphan-module");
        scratch.write("Cargo.toml", "[workspace]\nmembers = [\"crates/a\"]\n");
        scratch.write("crates/loose.rs", "fn a() {}\n");
        scratch.write("crates/a/Cargo.toml", "[\"package\"]\nname = \"a\"\n");
        let lib = "mod plain;\n#[cfg(test)]\nmod tests;\nmod nested { mod inner; }\n\
                   #[path = \"hidden.rs\"]\nmod renamed;\n";
        scratch.write("crates/a/src/lib.rs", lib);
        scratch.write("crates/a/src/plain.rs", "mod deeper;\n");
        scratch.write("crates/a/src/plain/deeper/mod.rs", "\n");
        scratch.write("crates/a/src/tests.rs", "\n");
        scratch.write("crates/a/src/nested/inner.rs", "\n");
        scratch.write("crates/a/src/hidden.rs", "\n");
        scratch.write("crates/a/src/forgotten.rs", "\n");
        scratch.write("crates/a/src/bin/tool.rs", "fn main() {}\n");
        scratch.write("crates/a/build.rs", "fn main() {}\n");
        scratch.write("crates/a/tests/check.rs", "mod common;\n");
        scratch.write("crates/a/tests/common/mod.rs", "\n");
        scratch.write("crates/a/tests/stray/helper.rs", "\n");
        scratch.write("apps/b/Cargo.toml", "[ package ] # the app\nname = \"b\"\n");
        scratch.write("apps/b/src/main.rs", "fn main() {}\n");
        scratch.write("apps/b/src/tests.rs", "\n");
        for tool in ["xtask", "xtask/agent-token", "task-model", "lints"] {
            scratch.write(&format!("{tool}/Cargo.toml"), "[package]\nname = \"tool\"\n");
            scratch.write(&format!("{tool}/src/forgotten.rs"), "\n");
        }
        scratch.write("bazel/dylint/driver.rs", "fn main() {}\n");
        let reported = tree_paths(scratch.root(), "orphan-module");
        let expected = [
            "apps/b/src/tests.rs",
            "crates/a/src/forgotten.rs",
            "crates/a/src/hidden.rs",
            "crates/a/tests/stray/helper.rs",
            "crates/loose.rs",
        ];
        assert_eq!(reported, expected, "the files no `mod` reaches, and the one in no package");
    }
}
