//! `cargo xtask test-integrity --base <ref>`: tests change only with a human's consent
//! (ADR-0033, point 7; ADR-20261202-1021; ADR-20261202-2046).
//!
//! The check compares the tests of the head, the tree at `--root` (the workspace by default),
//! with those of the commit `--base`, which it reads through git, and fails if the head removes
//! a test or a file under a `tests/` directory, or an assertion that its package's tests no
//! longer hold as often, by content, under the same conditions or fewer (a moved one passes,
//! ADR-20261217-1031), adds or re-gates an `ignore` or `should_panic` on a test of the base (a
//! new test may carry either, ADR-20261205-1811), weakens a `should_panic`'s `expected`, gains
//! a `cfg` gate in test code other than on a new test itself (ADR-20261217-1031) or moves one
//! onto a test of the base, or changes a float literal in a test or a tolerance or threshold
//! constant ([`compare`]). A `changes-tests` label lifts these only if a
//! code owner added it last, by the trust rule of [`crate::issue::trust`]; with `--pr <number>`,
//! the check reads the pull request's labels from GitHub. In the repository's own tools
//! ([`TOOLS`]) these are notes, which the check prints and which fail nothing; in every other
//! path, a new directory's included, they need the label (ADR-20261222-1326). Independently of the
//! base and in the tools too, it reads the head for the forms no label lifts ([`forbidden`],
//! [`cargo`]): Miri outside the one allowed skip, `include!`, a `path` attribute, a Cargo path that
//! leaves the walked tree, and every symbolic link.
//!
//! CI runs the base branch's `xtask` on the pull request's tree, as `guardrails`' base gate does
//! for tidy (ADR-0020), so that a pull request cannot weaken the check and a test in one change.
//!
//! Known limits, left to review:
//! - a test that a macro generates is invisible to the model, since the check does not expand
//!   macros;
//! - the label, read when the check runs, lifts the test changes of every later push to the pull
//!   request until a code owner removes it;
//! - every `#[test]` in every walked file counts, whether or not a `mod` reaches its file, so
//!   removing `mod tests;` and keeping `tests.rs` turns its tests off unseen. Tidy's
//!   `orphan-module` rule closes this: every `.rs` file of a package is reached from a crate root,
//!   or is a root itself, but for the cases that a test compiles itself (`lints/ui/`,
//!   `xtask/fixtures/clippy/`);
//! - a float literal is compared by value, not by its place: a new factor beside a kept literal
//!   passes, and literals in the helpers that a test calls are not compared;
//! - an assertion is matched by its macro's name and its condition arguments, its message left out:
//!   the first argument of `assert!` and `debug_assert!`, the first two of `assert_eq!`,
//!   `assert_ne!` and their `debug_` forms, and of any other assertion macro every argument before
//!   the first lone string literal after the first argument, named ones such as `epsilon = ..`
//!   included. A `<` that the splitting at commas takes for an opener of generic arguments, such as
//!   after `as` or a punctuation mark, keeps the message in the match, and such a macro whose
//!   condition is itself a lone string literal, as in a hypothetical `assert_contains!(text,
//!   "needle")`, loses that condition from the match (ADR-20261217-1031);
//! - an assertion is matched by its tokens, not by what it checks or whether it runs: it may move
//!   to any test of its package that runs under the same conditions or fewer, such as into a branch
//!   that never runs, after an early `return`, into a closure that is never called or a nested `fn`
//!   item, or into a `#[test]` of a walked file that never runs as a test, such as one under
//!   `lints/ui/` or `examples/`; its test's other statements may change around it, and the
//!   assertions of the helpers that a test calls are not matched (ADR-20261217-1031);
//! - copies of one assertion that move between tests under different conditions may be reported
//!   though a match exists, since the match is greedy ([`compare`]); that fails towards the label;
//! - a finding's own path alone decides whether it is a note: a package under `crates/` or `apps/`
//!   whose manifest names a test target's `path` inside a tool has that test's changes noted only,
//!   which is left to the code owner's review of every manifest (ADR-20261222-1326);
//! - Cargo's `test = false`, `harness = false`, `autotests = false` and a test target's
//!   `required-features` switch tests off without a finding: they are left to the code owner's
//!   review of every manifest (ADR-20261202-1021, point 8).

pub(crate) mod cargo;
pub(crate) mod compare;
pub(crate) mod forbidden;
pub(crate) mod model;
pub(crate) mod walk;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write as _};
use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::str::FromStr as _;
use std::{fmt, fs};

use proc_macro2::{TokenStream, TokenTree};

use crate::issue::github::{GitHub, GitHubCli};
use crate::issue::trust::{self, Trust};
use crate::task::claims;
use crate::tidy::nesting;

/// The label that lifts the findings a code owner may accept.
pub const LABEL: &str = "changes-tests";

/// The directories of the repository's own tools, relative to the root (`agent-token` lies in
/// `xtask/`): a finding there that the label would lift is a note instead. Every other path needs
/// the label, `crates/`, `apps/` and any directory not listed here alike, so that a new one is
/// guarded until a policy ADR lists it (ADR-20261222-1326).
pub(crate) const TOOLS: [&str; 3] = ["lints", "task-model", "xtask"];

/// Upper bound on the rounds of one walk with a work list, over token sequences or attributes
/// (`TIGER_STYLE.md`, Put a limit on everything).
pub(crate) const GROUPS_MAX: u32 = 4_000_000;

/// Upper bound on the bytes of one Rust file of the base's tree.
const BLOB_BYTES_MAX: usize = 64 * 1024 * 1024;

/// Upper bound on the files of the base's tree.
const BASE_FILES_MAX: usize = 1_000_000;

/// Whether a finding can be lifted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lift {
    /// The `changes-tests` label, added by a code owner, lifts it.
    Label,
    /// Nothing lifts it.
    Never,
    /// It needs no lifting: a note on a tool's tests, which does not fail the check
    /// (ADR-20261222-1326).
    Note,
}

/// One finding: where, what, and whether the label lifts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The file, relative to the root.
    pub path: String,
    /// The line, from 1; 1 for a finding about a whole file.
    pub line: u32,
    /// What is wrong, and what rule says so.
    pub message: String,
    /// Whether the label lifts it.
    pub lift: Lift,
}

impl Finding {
    /// The finding `message` at `line` of `path`.
    pub(crate) fn new(path: &str, line: u32, message: String, lift: Lift) -> Self {
        assert!(!path.is_empty(), "a finding names a file");
        assert!(!message.is_empty(), "a finding says what is wrong");
        Self { path: path.to_owned(), line: line.max(1), message, lift }
    }

    /// This finding, as a note if the label would lift it and it stands in one of the [`TOOLS`]
    /// (ADR-20261222-1326). One that no label lifts stays as it is.
    fn noted_in_tools(mut self) -> Self {
        assert_ne!(self.lift, Lift::Note, "only this function makes a note");
        if self.lift == Lift::Label && is_in_tools(&self.path) {
            self.lift = Lift::Note;
        }
        self
    }
}

/// True if `path`, relative to the root, lies below one of the [`TOOLS`].
fn is_in_tools(path: &str) -> bool {
    assert!(!path.starts_with('/'), "a finding's path is relative to the root: {path}");
    path.split_once('/').is_some_and(|(directory, _)| TOOLS.contains(&directory))
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.path, self.line, self.message)
    }
}

/// Whether the pull request carries the label from a code owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// A code owner added it last, and it is on.
    ByOwner,
    /// It does not lift the check, for the reason given.
    Absent(String),
}

/// True if the check passes with `findings` and `label`: every finding is a note, or one the
/// label lifts while a code owner added it, or there is none.
#[must_use]
pub fn passes(findings: &[Finding], label: &Label) -> bool {
    let lifted = *label == Label::ByOwner;
    findings.iter().all(|finding| match finding.lift {
        Lift::Label => lifted,
        Lift::Never => false,
        Lift::Note => true,
    })
}

/// Every token sequence in `stream`: the stream itself and the content of every group inside it,
/// at any depth, walked with a work list and no recursion.
pub(crate) fn sequences(stream: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut pending = vec![stream];
    let mut found = Vec::new();
    for _ in 0..GROUPS_MAX {
        let Some(next) = pending.pop() else {
            assert!(!found.is_empty(), "the stream itself is a sequence");
            return found;
        };
        let sequence: Vec<TokenTree> = next.into_iter().collect();
        for tree in &sequence {
            if let TokenTree::Group(group) = tree {
                pending.push(group.stream());
            }
        }
        found.push(sequence);
    }
    panic!("{GROUPS_MAX} or more token sequences in one stream, the stream and its groups");
}

/// The findings for the head tree at `root` against the files of the base: `base_paths`, every
/// file's path, `base_rust`, every Rust file's path and text, and `base_manifests`, every
/// manifest's path and text.
///
/// Those in the [`TOOLS`] that the label would lift are notes (ADR-20261222-1326).
///
/// # Errors
///
/// When the head tree cannot be walked.
pub fn findings(
    root: &Path,
    base_paths: &[String],
    base_rust: &[(String, String)],
    base_manifests: &[(String, String)],
) -> Result<Vec<Finding>, String> {
    let tree =
        walk::walk(root).map_err(|error| format!("cannot walk {}: {error}", root.display()))?;
    let mut found = Vec::new();
    for link in &tree.links {
        found.push(Finding::new(
            link,
            1,
            "a symbolic link: the tree holds none, so that no path the check reads leads out of \
             it; no label lifts this (ADR-20261202-1021, point 6)"
                .to_owned(),
            Lift::Never,
        ));
    }
    for name in &tree.unreadable_names {
        let message = "a name that is not UTF-8, which no rule can read; rename it".to_owned();
        found.push(Finding::new(name, 1, message, Lift::Never));
    }
    let mut head_rust = Vec::new();
    let mut head_manifests = Vec::new();
    for path in tree.files.iter().filter(|path| walk::is_rust(path) || walk::is_cargo_file(path)) {
        let Ok(text) = fs::read_to_string(root.join(path)) else {
            let message = "the check cannot read this file as UTF-8 text".to_owned();
            found.push(Finding::new(path, 1, message, Lift::Never));
            continue;
        };
        if walk::is_rust(path) {
            found.extend(forbidden::rust_findings(path, &text));
            head_rust.push((path.clone(), text));
        } else {
            found.extend(cargo::cargo_findings(path, &text));
            if walk::is_manifest(path) {
                head_manifests.push((path.clone(), text));
            }
        }
    }
    let head_files: BTreeSet<&String> = tree.files.iter().collect();
    for removed in
        base_paths.iter().filter(|path| walk::is_under_tests(path) && !head_files.contains(path))
    {
        let message = "a file under a `tests/` directory is gone: removing one needs the \
                       `changes-tests` label (ADR-0033, point 7)";
        found.push(Finding::new(removed, 1, message.to_owned(), Lift::Label));
    }
    found.extend(unparsed(base_rust, &head_rust));
    let (packages, head_packages) =
        (compare::packages(base_manifests), compare::packages(&head_manifests));
    let (before, after) = (model::model(base_rust), model::model(&head_rust));
    found.extend(compare::compare(&before, &after, &packages, &head_packages));
    Ok(found.into_iter().map(Finding::noted_in_tools).collect())
}

/// A finding for each Rust file of `head` that lexes but that the check cannot parse, unless
/// the base holds it with the same text, and for each Rust file of `base` that the check cannot
/// parse and that the head changes or removes: the model leaves such a file out, so the check
/// cannot tell what changed in its tests, and when in doubt, a change counts
/// (ADR-20261202-1021, point 4). A head file that does not lex is already a finding that no
/// label lifts ([`forbidden`]). A file gets at most one finding.
fn unparsed(base: &[(String, String)], head: &[(String, String)]) -> Vec<Finding> {
    let based: BTreeSet<(&str, &str)> =
        base.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let headed: BTreeSet<(&str, &str)> =
        head.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let mut found = Vec::new();
    for (path, text) in head {
        if based.contains(&(path.as_str(), text.as_str())) || TokenStream::from_str(text).is_err() {
            continue;
        }
        if let Some((line, error)) = parse_error(text) {
            let message = format!("the check cannot parse this new or changed file ({error})");
            found.push(Finding::new(path, line, unparsed_message(&message), Lift::Label));
        }
    }
    for (path, text) in base {
        let flagged = found.iter().any(|finding| finding.path == *path);
        if headed.contains(&(path.as_str(), text.as_str())) || flagged {
            continue;
        }
        if let Some((line, error)) = parse_error(text) {
            let message = format!(
                "the check cannot parse the base's text of this changed or removed file, at its \
                 line {line} ({error})"
            );
            found.push(Finding::new(path, line, unparsed_message(&message), Lift::Label));
        }
    }
    let paths: BTreeSet<&str> = found.iter().map(|finding| finding.path.as_str()).collect();
    assert_eq!(paths.len(), found.len(), "at most one finding per file");
    found
}

/// The line at which the check's parse of `text` fails, and its error, or `None` if it parses.
fn parse_error(text: &str) -> Option<(u32, syn::Error)> {
    let error = nesting::parse_file(text).err()?;
    let line = u32::try_from(error.span().start().line).expect("a file has fewer than 2^32 lines");
    assert!(!error.to_string().is_empty(), "a refused parse says why");
    Some((line, error))
}

/// The message of a finding for a file that the check cannot parse, which `what` begins.
fn unparsed_message(what: &str) -> String {
    assert!(what.starts_with("the check cannot parse"), "`what` says what cannot be parsed");
    let message = format!(
        "{what}, so it cannot tell what changed in its tests; when in doubt, a change counts: it \
         needs the `changes-tests` label (ADR-20261202-1021, point 4)"
    );
    message
}

/// The files of the base: every file's path, and every Rust file's and manifest's path and
/// text.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BaseTree {
    /// Every file's path, relative to the root.
    pub paths: Vec<String>,
    /// Every Rust file's path and text.
    pub rust: Vec<(String, String)>,
    /// Every manifest's path and text.
    pub manifests: Vec<(String, String)>,
}

/// The files of the commit `base` in the repository at `root`.
///
/// # Errors
///
/// When git cannot list or show the commit's files.
pub fn base_files(root: &Path, base: &str) -> Result<BaseTree, String> {
    let listing = claims::git(root, &["ls-tree", "-r", "-z", "--full-tree", base], &[], None)
        .map_err(|error| format!("cannot list the files of `{base}`: {error}"))?;
    let mut paths = Vec::new();
    let mut blobs = Vec::new();
    let entries: Vec<&str> = listing.split('\0').filter(|entry| !entry.is_empty()).collect();
    if entries.len() > BASE_FILES_MAX {
        return Err(format!("`{base}` holds more than {BASE_FILES_MAX} files"));
    }
    for entry in entries {
        let Some((header, path)) = entry.split_once('\t') else {
            return Err(format!("git listed a line without a path: {entry}"));
        };
        let fields: Vec<&str> = header.split(' ').collect();
        if let [_, "blob", object] = fields.as_slice() {
            paths.push(path.to_owned());
            if walk::is_rust(path) || walk::is_manifest(path) {
                blobs.push((path.to_owned(), (*object).to_owned()));
            }
        }
    }
    let texts =
        blob_texts(root, &blobs.iter().map(|(_, object)| object.as_str()).collect::<Vec<_>>())?;
    let read: Vec<(String, String)> = blobs.into_iter().map(|(path, _)| path).zip(texts).collect();
    let (rust, manifests) = read.into_iter().partition(|(path, _)| walk::is_rust(path));
    Ok(BaseTree { paths, rust, manifests })
}

/// The texts of the git blobs `objects`, in order, read in one `git cat-file --batch`; a blob
/// that is not UTF-8 reads as empty, which `syn` parses to no tests.
///
/// It writes one id and reads its answer before the next: git answers while it reads, so ids
/// written ahead fill one pipe while its answers fill the other, and each side waits on the
/// other. Git flushes each answer, as `--buffer` is not given.
fn blob_texts(root: &Path, objects: &[&str]) -> Result<Vec<String>, String> {
    let mut command = claims::git_command(root, &["cat-file", "--batch"], &[]);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot run git cat-file: {error}"))?;
    let mut stdin = child.stdin.take().ok_or("git cat-file has no stdin")?;
    let mut answers = BufReader::new(child.stdout.take().ok_or("git cat-file has no stdout")?);
    let mut texts = Vec::with_capacity(objects.len());
    for object in objects {
        writeln!(stdin, "{object}")
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("cannot write to git: {error}"))?;
        texts.push(answer(&mut answers, object)?);
    }
    drop(stdin);
    let status = child.wait().map_err(|error| format!("git cat-file: {error}"))?;
    if !status.success() {
        return Err(format!("git cat-file failed: {status}"));
    }
    assert_eq!(texts.len(), objects.len(), "one text per blob");
    Ok(texts)
}

/// The text of `object`, read from `answers`, git cat-file's output: a header that ends in the
/// size, the blob, and a newline.
fn answer<Answers: BufRead>(answers: &mut Answers, object: &str) -> Result<String, String> {
    let mut header = String::new();
    let _: usize =
        answers.read_line(&mut header).map_err(|error| format!("cannot read git: {error}"))?;
    let size: usize = header
        .trim_end()
        .rsplit(' ')
        .next()
        .and_then(|size| size.parse().ok())
        .ok_or_else(|| format!("git cat-file answered `{}` for {object}", header.trim_end()))?;
    if size > BLOB_BYTES_MAX {
        return Err(format!("the base's {object} is larger than {BLOB_BYTES_MAX} bytes"));
    }
    let mut body = vec![0_u8; size + 1];
    answers.read_exact(&mut body).map_err(|_| "git cat-file cut a blob short".to_owned())?;
    if body.pop() != Some(b'\n') {
        return Err(format!("git cat-file did not end {object} with a newline"));
    }
    Ok(String::from_utf8(body).unwrap_or_default())
}

/// Whether the pull request `number` carries the label from a code owner, by the trust rule of
/// [`trust::label_added_by_owner`].
///
/// # Errors
///
/// When GitHub cannot be asked.
pub fn label_of<Client: GitHub>(
    github: &Client,
    number: u32,
    trust: &Trust,
) -> Result<Label, String> {
    let issue = github.issue(number)?;
    let events = github.label_events(number)?;
    Ok(match trust::label_added_by_owner(LABEL, &issue.labels, &events, trust) {
        Ok(()) => Label::ByOwner,
        Err(reason) => Label::Absent(reason),
    })
}

/// The findings among `findings` whose [`Finding::lift`] is `lift`.
fn with_lift(findings: &[Finding], lift: Lift) -> Vec<&Finding> {
    findings.iter().filter(|finding| finding.lift == lift).collect()
}

/// The lines that show the notes among `findings`, none if there is no note. Their messages are
/// those of the findings that need the label, so the first line says that these do not.
fn note_lines(findings: &[Finding]) -> Vec<String> {
    let notes = with_lift(findings, Lift::Note);
    if notes.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "test-integrity: {} note(s) on the repository's own tools ({}), which fail nothing and \
         need no `{LABEL}` label, whatever their text says (ADR-20261222-1326):",
        notes.len(),
        TOOLS.join(", ")
    )];
    lines.extend(notes.iter().map(ToString::to_string));
    assert_eq!(lines.len(), notes.len() + 1, "a line per note below the first");
    lines
}

/// The report of a check that passed against `base` with `findings`: those a code owner's label
/// lifts, if any, then the notes.
fn passed(findings: &[Finding], base: &str) -> String {
    let liftable = with_lift(findings, Lift::Label);
    let mut lines = Vec::new();
    if liftable.is_empty() {
        lines.push(format!("test-integrity: no finding against `{base}` that fails the check"));
    } else {
        lines.push(format!("test-integrity: a code owner's `{LABEL}` lifts these findings:"));
        lines.extend(liftable.iter().map(ToString::to_string));
    }
    lines.extend(note_lines(findings));
    assert!(with_lift(findings, Lift::Never).is_empty(), "such a finding fails the check");
    lines.join("\n")
}

/// The report of a failed check: the findings that no label lifts, then those the label lifts,
/// how to ask for the label, the notes, and the way out ([`crate::WAY_OUT`]) last.
#[must_use]
pub fn report(findings: &[Finding], label: &Label) -> String {
    let (liftable, never) = (with_lift(findings, Lift::Label), with_lift(findings, Lift::Never));
    let mut lines = Vec::new();
    if !never.is_empty() {
        lines.push(format!("test-integrity: {} finding(s) that no label lifts:", never.len()));
        lines.extend(never.iter().map(ToString::to_string));
    }
    if !liftable.is_empty() {
        lines.push(format!(
            "test-integrity: {} finding(s) that need the `{LABEL}` label:",
            liftable.len()
        ));
        lines.extend(liftable.iter().map(ToString::to_string));
        let state = match label {
            Label::ByOwner => format!("A code owner added `{LABEL}`, which lifts these."),
            Label::Absent(reason) => format!("The label does not lift them: {reason}."),
        };
        lines.push(state);
        lines.push(format!(
            "If the change to the tests is intended, say why in the pull request's description \
             and ask a code owner to add the label `{LABEL}`, then re-run this check."
        ));
    }
    lines.extend(note_lines(findings));
    lines.push(crate::WAY_OUT.to_owned());
    lines.join("\n")
}

/// `cargo xtask test-integrity --base <ref> [--root <dir>] [--pr <number>]`.
pub fn run(options: &[&str]) -> ExitCode {
    let usage = "usage: cargo xtask test-integrity --base <ref> [--root <dir>] [--pr <number>]";
    let mut base_option = None;
    let mut root_option = None;
    let mut number_option = None;
    for pair in options.chunks(2) {
        match pair {
            ["--base", value] => base_option = Some(*value),
            ["--root", value] => root_option = Some(Path::new(value).to_path_buf()),
            ["--pr", value] => match value.parse::<u32>() {
                Ok(number) => number_option = Some(number),
                Err(error) => {
                    eprintln!("test-integrity: `--pr {value}` is no pull request number: {error}");
                    return ExitCode::FAILURE;
                }
            },
            _ => {
                eprintln!("{usage}");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(base) = base_option else {
        eprintln!("test-integrity: `--base <ref>` names the commit to compare with\n{usage}");
        return ExitCode::FAILURE;
    };
    let root = root_option.unwrap_or_else(crate::workspace_root);
    match checked(&root, base, number_option) {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(report) => {
            eprintln!("{report}");
            ExitCode::FAILURE
        }
    }
}

/// Runs the check on the tree at `root` against `base`, reading the label of the pull request
/// `pull_request` if one is given. Returns what to print: what the label lifted and the notes, if
/// any, when it passes ([`passed`]), and the report as the error when it fails ([`report`]).
fn checked(root: &Path, base: &str, pull_request: Option<u32>) -> Result<String, String> {
    let way_out = |error: String| format!("test-integrity: {error}\n{}", crate::WAY_OUT);
    let tree = base_files(root, base).map_err(way_out)?;
    let found = findings(root, &tree.paths, &tree.rust, &tree.manifests).map_err(way_out)?;
    if found.is_empty() {
        return Ok(format!("test-integrity: no finding against `{base}`"));
    }
    let needs_label = found.iter().any(|finding| finding.lift == Lift::Label);
    let label = match pull_request {
        Some(number) if needs_label => {
            let object = format!("{base}:.github/CODEOWNERS");
            let owners = claims::git(root, &["show", &object], &[], None).map_err(|error| {
                way_out(format!("cannot read the code owners of `{base}`: {error}"))
            })?;
            let trust = Trust::from_codeowners(&owners);
            label_of(&GitHubCli::new(root), number, &trust).map_err(way_out)?
        }
        Some(_) => Label::Absent("no finding here is one it lifts".to_owned()),
        None => Label::Absent("no pull request was named with `--pr`".to_owned()),
    };
    if passes(&found, &label) {
        return Ok(passed(&found, base));
    }
    Err(report(&found, &label))
}
