//! Rules about the workspace as a whole: the `#[expect]` budget, assertion density, snapshots.
//! The module paths of a crate's files, which `callbacks-last-imported` reads its aliases by,
//! come from here too ([`crate_modules`]).
//!
//! The counting that the budget adds up lives here too, with its own token walk, not with the
//! token rules. This file is a rule path (ADR-20261204-0428): each of its rules has cases the
//! ratchet runs, workspace cases in `xtask/fixtures/workspace/` for the budget and the density,
//! and tidy fixtures for snapshot drafts. The density's threshold and counting stay in the core
//! (`assertions.rs`).
//!
//! Known limits of `gamma-variable`: it reads the names of cargo-gamma's variables as they are
//! written, in a string literal or an identifier. So these pass it: a name built at run time
//! from parts, with `concat!` or `format!`; a name spelled with an escape, such as
//! `"GAMMA\x5fACTIVE"`; and a filter over `env::vars()` by a prefix such as `GAMMA_`. Only a
//! deliberate act writes any of them, which review sees (ADR-20261202-1638). A doctest passes
//! it too, whatever it names: its code is the text of a doc comment, which the rule does not
//! read.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, btree_map};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::{fs, io, mem};

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};

use super::{AssertionStats, Violation};
use crate::ratchet::digest::sha256_hex;
use crate::ratchet::tree::is_plain_relative;

/// File holding the maximum number of suppressions, `#[expect]` attributes and cargo-gamma
/// directives (ADR-20261204-1926). Only humans raise it (ADR-0006).
pub(crate) const EXPECT_BUDGET_FILE: &str = "xtask/expect-budget.txt";

/// The attribute argument that suppresses a lint: `expect(lint, reason = "...")`.
const EXPECT: &str = "expect";

/// Upper bound on the rounds of [`sequences`], so the walk is bounded: one round per token
/// sequence (the stream and each group in it) and one that finds none left.
const TOKEN_GROUPS_MAX: u32 = 4_000_000;

/// One suppression of a file: its line and its kind ([`expect_kind`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Suppression {
    /// The 1-based line of its `expect`, or of its cargo-gamma directive.
    pub line: u32,
    /// Its kind, as the budget's rows name it.
    pub kind: String,
}

/// The suppressions in one file, `source`, each with its line and kind ([`expect_kind`]). One
/// is every `expect(...)` inside an attribute, inner or outer, at any depth. That includes
/// `#[cfg_attr(.., expect(..))]` and attributes inside macro bodies. Another is every
/// cargo-gamma directive, `directives`, the [`gamma_directives`] of `source`, of the kind
/// `gamma`, which ADR-20261204-1926 counts in the same budget. A file that does not lex counts
/// no `expect`; the `parse` rule reports it.
#[must_use]
pub(crate) fn suppressions(source: &Lexed<'_>, directives: &[GammaDirective]) -> Vec<Suppression> {
    let written_gammas = source.text.matches(GAMMA).count();
    assert!(directives.len() <= written_gammas, "the directives are those of the source");
    let mut found: Vec<Suppression> = directives
        .iter()
        .map(|directive| Suppression { line: directive.line, kind: GAMMA.to_owned() })
        .collect();
    for sequence in &source.sequences {
        for attribute in attributes(sequence) {
            found.extend(expect_kinds(attribute.stream()));
        }
    }
    let expects = found.len() - directives.len();
    let written = source.text.matches(EXPECT).count();
    assert!(expects <= written, "{expects} `expect`s counted, {written} written in the text");
    assert!(found.iter().all(|suppression| suppression.line > 0), "lines count from 1");
    found
}

/// One Rust source with its token sequences ([`sequences`]), lexed once for every rule here
/// that reads its tokens. `tidy --root` lexes every Rust file of the tree, and the ratchet runs
/// it once for each planting of a firing fixture, so each extra lexing costs minutes there.
pub(crate) struct Lexed<'text> {
    /// The source.
    text: &'text str,
    /// Every token sequence of the source, the top level first; none if the source does not
    /// lex, which the `parse` rule reports.
    sequences: Vec<Vec<TokenTree>>,
}

impl<'text> Lexed<'text> {
    /// Lexes `text`, once.
    #[must_use]
    pub(crate) fn lex(text: &'text str) -> Self {
        let sequences = text.parse::<TokenStream>().map_or_else(|_| Vec::new(), sequences);
        // A group takes at least two bytes of the text: its delimiters, or the `///`, `//!`,
        // `/**` or `/*!` of a doc comment, which the lexer turns into `#[doc = ..]`, or
        // `#![doc = ..]` for an inner one.
        assert!(sequences.len() <= text.len() + 1, "a sequence per group, and the top level");
        Self { text, sequences }
    }

    /// The tokens at the top level of the source, outside every group; none if it does not lex.
    fn top_level(&self) -> &[TokenTree] {
        let top = self.sequences.first().map_or(&[][..], Vec::as_slice);
        // A token takes at least one byte of the text, but for those the lexer makes up for a
        // doc comment: at most three, `#`, `!` and the brackets, for at least three bytes.
        assert!(top.len() <= self.text.len(), "the text has a byte for each top-level token");
        top
    }
}

/// The workspace rules' reports on the Rust source `text` at `path`, `gamma-reason`,
/// `gamma-variable` and `expect-cites-record`, and its suppressions for the budget
/// ([`suppressions`]), from one lexing of `text` and one search for its directives.
pub(crate) fn rust_source_rules(path: &Path, text: &str) -> (Vec<Violation>, Vec<Suppression>) {
    assert!(path.is_relative(), "the path is relative to the workspace root");
    let source = Lexed::lex(text);
    let directives = gamma_directives(&source);
    let mut violations = gamma_reason_violations(path, &source, &directives);
    violations.extend(gamma_variable_violations(path, &source));
    violations.extend(expect_record_violations(path, &source));
    let suppressions = suppressions(&source, &directives);
    assert!(violations.iter().all(|violation| violation.path == path), "reports on this file");
    (violations, suppressions)
}

/// The first segment of the path of cargo-gamma's directives.
const GAMMA: &str = "gamma";

/// The name of the argument that gives a directive's reason: `reason = "..."`.
const REASON: &str = "reason";

/// The rule that asks every cargo-gamma directive for a reason.
const GAMMA_REASON: &str = "gamma-reason";

/// One cargo-gamma directive (ADR-20261204-1926): the line it is on, and whether it gives a
/// reason, `reason = "..."`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GammaDirective {
    /// The 1-based line of the directive's `gamma`, or of the comment that holds it.
    pub line: u32,
    /// True if its arguments hold `reason = ` and a string.
    pub has_reason: bool,
}

/// Every cargo-gamma directive of one file, `source`, in the order of the text. One is each
/// path that starts with `gamma` in an attribute, at any depth, such as `#[gamma::skip(..)]` or
/// `#[cfg_attr(test, gamma::skip(..))]`. Another is each such attribute in a `//` comment that
/// cargo-gamma reads ([`super::text::gamma_comments`]): a directive comment that holds none, or
/// does not lex, counts once, with no reason.
#[must_use]
pub(crate) fn gamma_directives(source: &Lexed<'_>) -> Vec<GammaDirective> {
    let text = source.text;
    let mut found = Vec::new();
    // Each directive spells `gamma` in the text, in its attribute or its comment, as the
    // assertion below checks; so a text without it holds none, and its comments need not be
    // scanned, which is the costly part of this search.
    let written = text.matches(GAMMA).count();
    if written == 0 {
        return found;
    }
    for sequence in &source.sequences {
        for attribute in attributes(sequence) {
            found.extend(gamma_paths(attribute.stream(), None));
        }
    }
    for (line, comment) in super::text::gamma_comments(text) {
        let mut in_comment = Vec::new();
        if let Ok(stream) = comment.parse::<TokenStream>() {
            let sequence: Vec<TokenTree> = stream.into_iter().collect();
            for attribute in attributes(&sequence) {
                in_comment.extend(gamma_paths(attribute.stream(), Some(line)));
            }
        }
        if in_comment.is_empty() {
            in_comment.push(GammaDirective { line, has_reason: false });
        }
        found.extend(in_comment);
    }
    found.sort_by_key(|directive| directive.line);
    assert!(found.len() <= written, "each directive has its own `gamma`, {written} in the text");
    found
}

/// The cargo-gamma directives in the tokens of one attribute, at any depth: each `gamma` that
/// starts a path ([`starts_path`]) and that a `:`, as in `::`, its arguments, a `,` or nothing
/// follows. Each is on `line` if one is given, else on the line of its `gamma`.
///
/// This finds every directive that cargo-gamma 0.8.0 reads, and a few that it ignores, such as
/// `#[cfg(gamma)]`, `gamma::value(..)` and a `cfg_attr` predicate `gamma::skip`: these count in
/// the budget too, and `gamma-reason` asks them for a reason, which is stricter, not a gap.
fn gamma_paths(attribute: TokenStream, line: Option<u32>) -> Vec<GammaDirective> {
    let mut found = Vec::new();
    for sequence in sequences(attribute) {
        for (index, tree) in sequence.iter().enumerate() {
            let TokenTree::Ident(ident) = tree else {
                continue;
            };
            let after = sequence.get(index + 1);
            let is_path = after.is_none_or(|next| {
                is_punct(next, ':') || is_punct(next, ',') || is_parenthesised(next)
            });
            if ident != GAMMA || !starts_path(&sequence, index) || !is_path {
                continue;
            }
            let located = u32::try_from(ident.span().start().line).expect("fewer than 2^32 lines");
            assert!(located >= 1, "spans carry their lines, counted from 1");
            let arguments = sequence
                .get(index + 1..)
                .unwrap_or_default()
                .iter()
                .find(|later| is_parenthesised(later) || is_punct(later, ','));
            let has_reason = arguments.is_some_and(gives_reason);
            found.push(GammaDirective { line: line.unwrap_or(located), has_reason });
        }
    }
    found
}

/// True if the tree at `index` of `sequence` starts a path: it comes first or after a `,`, or
/// after a leading `::` that does, as in `#[::gamma::skip(..)]`, which cargo-gamma reads too.
fn starts_path(sequence: &[TokenTree], index: usize) -> bool {
    let back =
        |offset: usize| index.checked_sub(offset).and_then(|position| sequence.get(position));
    let opens = |tree: Option<&TokenTree>| tree.is_none_or(|previous| is_punct(previous, ','));
    let is_colon = |tree: Option<&TokenTree>| tree.is_some_and(|previous| is_punct(previous, ':'));
    let after_colons = is_colon(back(1)) && is_colon(back(2));
    opens(back(1)) || after_colons && opens(back(3))
}

/// True if `tree` is a group in parentheses.
fn is_parenthesised(tree: &TokenTree) -> bool {
    matches!(tree, TokenTree::Group(group) if group.delimiter() == Delimiter::Parenthesis)
}

/// True if `arguments`, a directive's group in parentheses, holds `reason = ` and a string at
/// its top level, plain or raw, that holds more than spaces. Any other tree, such as the `,`
/// after a directive without arguments, holds none.
fn gives_reason(arguments: &TokenTree) -> bool {
    let TokenTree::Group(group) = arguments else {
        return false;
    };
    let trees: Vec<TokenTree> = group.stream().into_iter().collect();
    trees.windows(3).any(|window| {
        let [TokenTree::Ident(name), equals, TokenTree::Literal(literal)] = window else {
            return false;
        };
        let value = literal.to_string();
        let is_string = value.starts_with('"') || value.starts_with('r');
        let content = value.trim_start_matches('r').trim_matches('#').trim_matches('"');
        name == REASON && is_punct(equals, '=') && is_string && !content.trim().is_empty()
    })
}

/// `gamma-reason`: each cargo-gamma directive of the Rust source `source` at `path`,
/// `directives` ([`gamma_directives`]), gives a reason, `reason = "..."` (ADR-20261204-1926),
/// as each `#[expect]` does.
pub(crate) fn gamma_reason_violations(
    path: &Path,
    source: &Lexed<'_>,
    directives: &[GammaDirective],
) -> Vec<Violation> {
    let message = "a cargo-gamma directive without `reason = \"...\"`; say why the mutants it \
                   skips need no test, as an `#[expect]` says why its lint does not apply \
                   (ADR-20261204-1926)";
    let unreasoned = directives.iter().filter(|directive| !directive.has_reason);
    let violations: Vec<Violation> = unreasoned
        .map(|directive| Violation::new(path, directive.line, GAMMA_REASON, message))
        .collect();
    let lines = source.text.lines().count();
    let on_a_line = |violation: &Violation| {
        usize::try_from(violation.line).is_ok_and(|line| (1..=lines).contains(&line))
    };
    assert!(violations.iter().all(on_a_line), "each report is on a line of the text");
    violations
}

/// The bracket groups of the attributes in one sequence: `#[...]` and `#![...]`.
fn attributes(sequence: &[TokenTree]) -> Vec<&Group> {
    let mut found = Vec::new();
    let mut after_hash = false;
    for tree in sequence {
        let is_bang = after_hash && is_punct(tree, '!');
        if let TokenTree::Group(group) = tree
            && after_hash
            && group.delimiter() == Delimiter::Bracket
        {
            found.push(group);
        }
        after_hash = is_punct(tree, '#') || is_bang;
    }
    found
}

/// Each `expect(...)` in the tokens of one attribute, at any depth, with its line and kind.
fn expect_kinds(attribute: TokenStream) -> Vec<Suppression> {
    let mut kinds = Vec::new();
    for sequence in sequences(attribute) {
        for pair in sequence.windows(2) {
            if let [TokenTree::Ident(ident), TokenTree::Group(group)] = pair
                && ident == EXPECT
                && group.delimiter() == Delimiter::Parenthesis
            {
                let line = u32::try_from(ident.span().start().line).expect("a line fits a u32");
                kinds.push(Suppression { line, kind: expect_kind(group.stream()) });
            }
        }
    }
    kinds
}

/// `expect-cites-record`: the `reason` of each `expect(...)` in an attribute of `source`, the Rust
/// source at `path`, at any depth, macro bodies included, names the record that allows it: an ADR
/// or an issue, `#<n>` (ADR-0033, point 9). That the ADR exists is `adr-reference`'s to check.
fn expect_record_violations(path: &Path, source: &Lexed<'_>) -> Vec<Violation> {
    let mut violations = Vec::new();
    let message = "the reason of this `expect` cites no record; name the ADR (`ADR-<id>`) or the \
                   issue (`#<n>`) that allows the suppression, or fix the code instead \
                   (ADR-0033, point 9)";
    let attributes = source.sequences.iter().flat_map(|sequence| attributes(sequence));
    for inner in attributes.flat_map(|attribute| sequences(attribute.stream())) {
        for pair in inner.windows(2) {
            let [TokenTree::Ident(ident), TokenTree::Group(group)] = pair else {
                continue;
            };
            let is_expect = ident == EXPECT && group.delimiter() == Delimiter::Parenthesis;
            if is_expect && !cites_record(group.stream()) {
                let line = u32::try_from(ident.span().start().line).expect("a line fits a u32");
                violations.push(Violation::new(path, line, "expect-cites-record", message));
            }
        }
    }
    violations.sort_by_key(|violation| violation.line);
    violations.dedup();
    assert!(violations.iter().all(|violation| violation.line > 0), "lines count from 1");
    violations
}

/// True if `arguments`, those of one `expect(..)`, hold `reason = ".."` with an ADR's id or an
/// issue's number: `ADR-` or `#` before a digit.
fn cites_record(arguments: TokenStream) -> bool {
    let trees: Vec<TokenTree> = arguments.into_iter().collect();
    trees.windows(3).any(|window| {
        let [TokenTree::Ident(name), equals, TokenTree::Literal(literal)] = window else {
            return false;
        };
        let value = literal.to_string();
        let has_record = ["ADR-", "#"].iter().any(|start| {
            value
                .split(start)
                .skip(1)
                .any(|rest| rest.starts_with(|next: char| next.is_ascii_digit()))
        });
        name == REASON && is_punct(equals, '=') && has_record
    })
}

/// The kind of one `expect(..)` with `arguments`, as the budget's rows name it: the lints it
/// names, each written without spaces, joined by `,`, such as `clippy::min_ident_chars` or
/// `dead_code,unused`; `expect` if it names none. Its `reason = ".."` is no lint.
fn expect_kind(arguments: TokenStream) -> String {
    let mut lints = Vec::new();
    let mut current = String::new();
    for tree in arguments {
        if is_punct(&tree, ',') {
            lints.push(mem::take(&mut current));
        } else {
            current.push_str(&tree.to_string());
        }
    }
    lints.push(current);
    let named: Vec<String> =
        lints.into_iter().filter(|lint| !lint.is_empty() && !lint.starts_with("reason=")).collect();
    let kind = if named.is_empty() { EXPECT.to_owned() } else { named.join(",") };
    assert!(!kind.contains(char::is_whitespace), "a kind is one field of a row: {kind}");
    kind
}

/// Every token sequence in `stream`: the stream itself and the content of every group inside
/// it, at any depth, with an explicit work list (no recursion, ADR-0006).
fn sequences(stream: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut pending = vec![stream];
    let mut found = Vec::new();
    for _ in 0..TOKEN_GROUPS_MAX {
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
    panic!("{TOKEN_GROUPS_MAX} or more token sequences in one stream, the stream and its groups");
}

/// True if `tree` is the punctuation `character`.
fn is_punct(tree: &TokenTree, character: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == character)
}

/// Counts that only mean something once every file has been seen.
pub(crate) struct Tally {
    /// Suppressions in the whole tree: `#[expect]` attributes and cargo-gamma directives.
    pub suppression_count: u32,
    /// The lines of the same suppressions, by file and kind ([`suppressions`]), for
    /// `expect-listed`.
    pub listed: BTreeMap<(PathBuf, String), Vec<u32>>,
    /// Assertion statistics per nami crate, keyed by `crates/<name>`.
    pub stats_by_crate: BTreeMap<PathBuf, AssertionStats>,
}

impl Tally {
    /// The tally before the walk adds its first file: no `#[expect]` and no crate's statistics.
    pub(crate) fn new() -> Self {
        Self { suppression_count: 0, listed: BTreeMap::new(), stats_by_crate: BTreeMap::new() }
    }

    /// Adds the counts of one Rust source file: its `suppressions`, by kind, and its `stats`.
    pub(crate) fn add(
        &mut self,
        relative: &Path,
        suppressions: &[Suppression],
        stats: AssertionStats,
    ) {
        let count = u32::try_from(suppressions.len()).expect("a file has fewer than 2^32");
        self.suppression_count += count;
        for suppression in suppressions {
            let key = (relative.to_path_buf(), suppression.kind.clone());
            self.listed.entry(key).or_default().push(suppression.line);
        }
        if let Some(crate_root) = crate_root(relative) {
            self.stats_by_crate.entry(crate_root).or_insert_with(AssertionStats::zero).add(stats);
        }
    }
}

/// Returns `crates/<name>` for files inside a nami crate.
pub(crate) fn crate_root(relative: &Path) -> Option<PathBuf> {
    let mut components = relative.components();
    let first = components.next()?;
    let second = components.next()?;
    (first.as_os_str() == "crates").then(|| Path::new(&first).join(second))
}

/// True for an insta snapshot that has not been reviewed.
pub(crate) fn is_snapshot_draft(relative: &Path) -> bool {
    relative.to_string_lossy().ends_with(".snap.new")
}

/// The `snapshot-draft` violation for `relative`, a `.snap.new` file, on line 0: the whole file.
pub(crate) fn snapshot_draft_violation(relative: &Path) -> Violation {
    assert!(is_snapshot_draft(relative), "only snapshot drafts are reported as such");
    let message = "unreviewed insta snapshot; review it with `cargo insta review` or delete it, \
                   never accept snapshots blindly (ADR-0006)";
    Violation::new(relative, 0, "snapshot-draft", message)
}

/// The environment variables through which cargo-gamma tells a test process which mutant is
/// live and which it reaches (`ACTIVE_VAR` and `REACH_VAR` of cargo-gamma-rt 0.8.0).
const GAMMA_VARIABLES: [&str; 2] = ["GAMMA_ACTIVE", "GAMMA_REACH"];

/// The file whose definition of [`GAMMA_VARIABLES`] may spell them: this one.
const GAMMA_VARIABLES_HOME: &str = "xtask/src/tidy/workspace.rs";

/// The name of the constant that spells cargo-gamma's variables.
const GAMMA_VARIABLES_NAME: &str = "GAMMA_VARIABLES";

/// `gamma-variable`: no Rust source names cargo-gamma's environment variables, in a string
/// literal or an identifier, at any depth, macro bodies included (ADR-20261204-1926). A test
/// that read them could tell each mutant from the baseline and fail on every mutant, so that
/// each looks killed with nothing tested. Comments are not read, so a document may still name
/// them. The one exception is the definition of [`GAMMA_VARIABLES`] in
/// [`GAMMA_VARIABLES_HOME`] ([`gamma_variables_definition`]): this file's tests build their
/// texts from that constant. A file that does not lex yields nothing; the `parse` rule
/// reports it.
pub(crate) fn gamma_variable_violations(path: &Path, source: &Lexed<'_>) -> Vec<Violation> {
    let mut violations = Vec::new();
    let definition = gamma_variables_definition(path, source.top_level());
    let doc_texts = doc_texts(&source.sequences);
    let message = "a Rust source names one of cargo-gamma's variables for the live mutant, \
                   `ACTIVE_VAR` and `REACH_VAR` of cargo-gamma-rt; a test that reads them can \
                   fail every mutant without testing anything, so test the behaviour instead \
                   (ADR-20261204-1926)";
    for sequence in &source.sequences {
        for tree in sequence {
            let (spelled, span) = match tree {
                TokenTree::Ident(ident) => (ident.to_string(), ident.span()),
                TokenTree::Literal(literal) => (literal.to_string(), literal.span()),
                TokenTree::Group(_) | TokenTree::Punct(_) => continue,
            };
            // Only a token that names a variable is located: looking up a span is the costly part.
            if !GAMMA_VARIABLES.iter().any(|variable| spelled.contains(variable)) {
                continue;
            }
            let start = (span.start().line, span.start().column);
            if definition.contains(&start) || doc_texts.contains(&start) {
                continue;
            }
            let line = u32::try_from(start.0).expect("fewer than 2^32 lines");
            violations.push(Violation::new(path, line, "gamma-variable", message));
        }
    }
    violations.sort_by_key(|violation| violation.line);
    let lines = source.text.lines().count();
    let on_a_line = |violation: &Violation| {
        usize::try_from(violation.line).is_ok_and(|line| (1..=lines).contains(&line))
    };
    assert!(violations.iter().all(on_a_line), "each report is on a line of the text");
    violations
}

/// The positions, line and column, of the texts of the doc comments in `sequences`, every
/// token sequence of a file. The lexer turns a doc comment into the attribute `#[doc = "..."]`
/// or `#![doc = "..."]`: its text is the literal that makes up the attribute with `doc` and `=`
/// and nothing else. So doc comments are not read, as other comments are not, and neither is
/// such an attribute written out; a `doc = ".."` anywhere else, such as in a `let`, is read.
/// A set, in which each token that names a variable is looked up.
fn doc_texts(sequences: &[Vec<TokenTree>]) -> BTreeSet<(usize, usize)> {
    let mut found = Vec::new();
    for sequence in sequences {
        for attribute in attributes(sequence) {
            let trees: Vec<TokenTree> = attribute.stream().into_iter().collect();
            if let [TokenTree::Ident(name), equals, TokenTree::Literal(text)] = trees.as_slice()
                && name == "doc"
                && is_punct(equals, '=')
            {
                found.push((text.span().start().line, text.span().start().column));
            }
        }
    }
    let distinct: BTreeSet<(usize, usize)> = found.iter().copied().collect();
    assert_eq!(distinct.len(), found.len(), "each doc text is found once");
    distinct
}

/// The positions, line and column, of the literals inside the value of the top-level item
/// `const GAMMA_VARIABLES: .. = [..];` of `top`, the top level of a file, if `path` is
/// [`GAMMA_VARIABLES_HOME`]: the one place that may spell cargo-gamma's variables. Any other
/// file has none, even one that defines a constant of that name.
fn gamma_variables_definition(path: &Path, top: &[TokenTree]) -> Vec<(usize, usize)> {
    if path != Path::new(GAMMA_VARIABLES_HOME) {
        return Vec::new();
    }
    let Some(start) = top.windows(2).position(|pair| {
        matches!(pair, [TokenTree::Ident(keyword), TokenTree::Ident(name)]
            if keyword == "const" && name == GAMMA_VARIABLES_NAME)
    }) else {
        return Vec::new();
    };
    let item = top.get(start..).unwrap_or_default();
    let value = item.iter().skip_while(|tree| !is_punct(tree, '=')).nth(1);
    let Some(TokenTree::Group(group)) = value else {
        return Vec::new();
    };
    let positions: Vec<(usize, usize)> = group
        .stream()
        .into_iter()
        .filter_map(|tree| match tree {
            TokenTree::Literal(literal) => Some(literal.span().start()),
            TokenTree::Group(_) | TokenTree::Ident(_) | TokenTree::Punct(_) => None,
        })
        .map(|location| (location.line, location.column))
        .collect();
    assert!(positions.len() <= GAMMA_VARIABLES.len(), "the constant holds the variables");
    positions
}

/// The count of suppressions, `#[expect]` and cargo-gamma directives, must equal the budget,
/// the first line of the budget file: higher needs a human, lower ratchets down. The rows below
/// it are `expect-listed`'s ([`check_expect_listed`]).
/// The budget is read from `policy_root`, which is the tree itself unless tidy checks a tree
/// against another revision's policy.
pub(crate) fn check_expect_budget(
    policy_root: &Path,
    suppression_count: u32,
) -> io::Result<Vec<Violation>> {
    check_expect_budget_raised(policy_root, suppression_count, &BTreeMap::new())
}

/// [`check_expect_budget`] with the budget raised by the sum of the rises in `accepted`, the
/// rises that a foreign gate accepts ([`accepted_gamma_rises`]).
pub(crate) fn check_expect_budget_raised(
    policy_root: &Path,
    suppression_count: u32,
    accepted: &BTreeMap<(PathBuf, String), u32>,
) -> io::Result<Vec<Violation>> {
    let raised: u32 = accepted.values().sum();
    assert!(raised <= suppression_count, "a rise is accepted only for suppressions it counts");
    let path = Path::new(EXPECT_BUDGET_FILE);
    let text = fs::read_to_string(policy_root.join(path))?;
    let total = text.lines().next().unwrap_or_default();
    let Ok(written) = total.trim().parse::<u32>() else {
        let message = "the budget file must contain a single non-negative integer on its \
                       first line, the total";
        return Ok(vec![Violation::new(path, 1, "expect-budget", message)]);
    };
    let budget = written.checked_add(raised).expect("a budget below 2^32 suppressions");
    let message = match suppression_count.cmp(&budget) {
        Ordering::Greater => format!(
            "{suppression_count} suppressions, `#[expect]` and cargo-gamma directives, but the \
             budget is {budget}; fix the code instead of suppressing the lint or the mutants. \
             Only a human may raise the budget (ADR-0006, ADR-20261204-1926)"
        ),
        Ordering::Less => format!(
            "only {suppression_count} suppressions, `#[expect]` and cargo-gamma directives, \
             remain; lower the budget to match"
        ),
        Ordering::Equal => return Ok(Vec::new()),
    };
    Ok(vec![Violation::new(path, 1, "expect-budget", message)])
}

/// The rule that names each suppression in a row of the budget file.
const EXPECT_LISTED: &str = "expect-listed";

/// `expect-listed`: each file's suppressions of each kind, `listed` by [`Tally`] with their
/// lines, equal a row of the budget file below its first line, `<path> <kind> <count>`, such
/// as `xtask/src/main.rs clippy::exit 1`. A suppression that no row lists is reported at its
/// own file and line, and a count above its row, which needs a human as the total does, on the
/// row; fewer ratchet the row down. So a suppression cannot take the place of another
/// elsewhere, which keeps the total. Each row is read from `policy_root`, as
/// [`check_expect_budget`] reads the total.
pub(crate) fn check_expect_listed(
    policy_root: &Path,
    listed: &BTreeMap<(PathBuf, String), Vec<u32>>,
) -> io::Result<Vec<Violation>> {
    let none = GammaRises { accepted: BTreeMap::new(), gained: BTreeMap::new() };
    check_expect_listed_raised(policy_root, listed, &none)
}

/// [`check_expect_listed`] with each row of `rises.accepted` raised by its rise, the rises
/// that a foreign gate accepts ([`accepted_gamma_rises`]); a file without a row gets one of its
/// rise. A refused `gamma` rise that `rises.gained` holds is reported with the reasoned
/// directives its file gained.
pub(crate) fn check_expect_listed_raised(
    policy_root: &Path,
    listed: &BTreeMap<(PathBuf, String), Vec<u32>>,
    rises: &GammaRises,
) -> io::Result<Vec<Violation>> {
    let accepted = &rises.accepted;
    assert!(
        accepted.keys().all(|key| listed.contains_key(key)),
        "a rise is accepted only for suppressions the tree holds"
    );
    let path = Path::new(EXPECT_BUDGET_FILE);
    let text = fs::read_to_string(policy_root.join(path))?;
    let (rows, mut violations) = budget_rows(&text);
    for (key, lines) in listed {
        let (file, kind) = key;
        let shown = file.display();
        let count = u32::try_from(lines.len()).expect("a file has fewer than 2^32 suppressions");
        let raised = accepted.get(key).copied().unwrap_or(0);
        let refused = rises.gained.get(key).map_or_else(String::new, |gained| {
            format!(
                "; this gate accepts a `gamma` rise only if it equals the reasoned directives the \
                 file gains against the base, {gained} here, and the tree's own row is at its \
                 count (ADR-20261217-1032)"
            )
        });
        // A file without a row whose rise is accepted is read as a row of none, raised.
        let fallback = (raised > 0).then_some(BudgetRow { line: 1, allowed: 0 });
        let Some(BudgetRow { line, allowed: row_allows }) = rows.get(key).copied().or(fallback)
        else {
            let message = format!(
                "a `{kind}` suppression that no row of {EXPECT_BUDGET_FILE} lists; fix the code \
                 instead. Only a human may add the row `{shown} {kind} {count}` (ADR-0006, \
                 ADR-20261204-1926){refused}"
            );
            for &found in lines {
                violations.push(Violation::new(file, found, EXPECT_LISTED, message.clone()));
            }
            continue;
        };
        let allowed = row_allows.checked_add(raised).expect("a row below 2^32 suppressions");
        let message = match count.cmp(&allowed) {
            Ordering::Greater => format!(
                "{count} `{kind}` suppressions in {shown}, but its row allows {allowed}; fix the \
                 code instead. Only a human may raise the row (ADR-0006){refused}"
            ),
            Ordering::Less => format!(
                "only {count} `{kind}` suppression(s) in {shown} remain; lower its row from \
                 {allowed} to match"
            ),
            Ordering::Equal => continue,
        };
        violations.push(Violation::new(path, line, EXPECT_LISTED, message));
    }
    for (key, row) in &rows {
        if !listed.contains_key(key) {
            let (file, kind) = key;
            let message =
                format!("no `{kind}` suppression in {} remains; delete its row", file.display());
            violations.push(Violation::new(path, row.line, EXPECT_LISTED, message));
        }
    }
    Ok(violations)
}

/// What a foreign gate makes of the `gamma` rows that rise (ADR-20261217-1032), by file and
/// kind: the rises it accepts, for [`check_expect_budget_raised`] and
/// [`check_expect_listed_raised`], and, for every rising `gamma` row, the reasoned directives
/// its file gained, which `expect-listed` names when it refuses the rise.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GammaRises {
    /// The accepted rise of each row, above 0.
    pub accepted: BTreeMap<(PathBuf, String), u32>,
    /// The reasoned directives that each rising row's file gained against the base.
    pub gained: BTreeMap<(PathBuf, String), u32>,
}

/// The rises of the `gamma` rows that a foreign gate accepts (ADR-20261217-1032). `root` is
/// the tree that the gate judges, `listed` its suppressions ([`Tally`]), and `policy_root` the
/// base tree, whose budget file the gate reads. A file's rise is its `gamma` directives in
/// `root` beyond its row in the base's budget file, or all of them if the base has no such
/// row, and it is accepted only if:
///
/// - it equals the reasoned directives ([`GammaDirective::has_reason`]) that the file holds in
///   `root` beyond those it holds in `policy_root`, none if the file is new, so a directive without
///   a reason never pays for one; and
/// - the budget file of `root` has the file's `gamma` row at its count in `root`.
///
/// Any other rise, and every rise of another kind, such as `unsafe_code` or a `clippy::` lint,
/// is accepted nowhere, so the budget's rules report it as before.
///
/// # Errors
///
/// Returns an error if the base's budget file, the tree's or a source cannot be read; a
/// missing budget file in `root`, which accepts no rise, or a missing source in `policy_root`,
/// holds nothing.
pub(crate) fn accepted_gamma_rises(
    root: &Path,
    policy_root: &Path,
    listed: &BTreeMap<(PathBuf, String), Vec<u32>>,
) -> io::Result<GammaRises> {
    let base_rows = budget_rows(&fs::read_to_string(policy_root.join(EXPECT_BUDGET_FILE))?).0;
    let head_rows = match fs::read_to_string(root.join(EXPECT_BUDGET_FILE)) {
        Ok(text) => budget_rows(&text).0,
        Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
        Err(error) => return Err(error),
    };
    let mut rises = GammaRises { accepted: BTreeMap::new(), gained: BTreeMap::new() };
    for (key, lines) in listed {
        let (file, kind) = key;
        let count = u32::try_from(lines.len()).expect("a file has fewer than 2^32 suppressions");
        let allowed = base_rows.get(key).map_or(0, |row| row.allowed);
        let rise = count.saturating_sub(allowed);
        if kind != GAMMA || rise == 0 {
            continue;
        }
        let is_listed = head_rows.get(key).is_some_and(|row| row.allowed == count);
        let reasoned = reasoned_gammas(root, file)?;
        assert!(reasoned <= count, "the reasoned directives are some of those listed");
        let gained = reasoned.saturating_sub(reasoned_gammas(policy_root, file)?);
        let earlier_gain = rises.gained.insert(key.clone(), gained);
        assert!(earlier_gain.is_none(), "the keys of `listed` are unique");
        if is_listed && gained == rise {
            let earlier_rise = rises.accepted.insert(key.clone(), rise);
            assert!(earlier_rise.is_none(), "the keys of `listed` are unique");
        }
    }
    assert!(
        rises.accepted.iter().all(|((_, kind), rise)| kind == GAMMA && *rise > 0),
        "only `gamma` rows rise, each by at least one"
    );
    Ok(rises)
}

/// The reasoned cargo-gamma directives of the Rust source `file` below `tree`
/// ([`gamma_directives`]); 0 if the file does not exist there.
fn reasoned_gammas(tree: &Path, file: &Path) -> io::Result<u32> {
    assert!(file.is_relative(), "the source is relative to the tree");
    let text = match fs::read_to_string(tree.join(file)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let directives = gamma_directives(&Lexed::lex(&text));
    let reasoned = directives.iter().filter(|directive| directive.has_reason).count();
    Ok(u32::try_from(reasoned).expect("a file has fewer than 2^32 directives"))
}

/// One row of the budget file below its first line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BudgetRow {
    /// The row's 1-based line in the file.
    line: u32,
    /// The suppressions of its file and kind that it allows, at least 1.
    allowed: u32,
}

/// The rows of the budget file `text` below its first line, by file and kind, and a violation
/// for each line that is no row or repeats one; of a repeated row, the first is read.
fn budget_rows(text: &str) -> (BTreeMap<(PathBuf, String), BudgetRow>, Vec<Violation>) {
    let path = Path::new(EXPECT_BUDGET_FILE);
    let mut rows = BTreeMap::new();
    let mut violations = Vec::new();
    for (index, row) in text.lines().enumerate().skip(1) {
        let line = u32::try_from(index + 1).expect("the budget file has fewer than 2^32 lines");
        let mut fields = row.split_whitespace();
        let parsed = match (fields.next(), fields.next(), fields.next(), fields.next()) {
            (Some(file), Some(kind), Some(count), None) => count
                .parse::<u32>()
                .ok()
                .filter(|allowed| *allowed > 0)
                .map(|allowed| ((PathBuf::from(file), kind.to_owned()), allowed)),
            _ => None,
        };
        let message = match parsed {
            None => {
                "a row of the budget file reads `<path> <kind> <count>`, with a count of at \
                     least 1, such as `xtask/src/main.rs clippy::exit 1`"
            }
            Some((key, allowed)) => match rows.entry(key) {
                btree_map::Entry::Vacant(vacant) => {
                    let inserted = vacant.insert(BudgetRow { line, allowed });
                    assert_eq!(inserted.line, line, "a new row is read from its own line");
                    continue;
                }
                btree_map::Entry::Occupied(_) => {
                    "this row repeats an earlier row's path and kind, which is the one read; \
                     merge them"
                }
            },
        };
        violations.push(Violation::new(path, line, EXPECT_LISTED, message));
    }
    (rows, violations)
}

/// Bazel's module lockfile, relative to the root (ADR-20261204-1031).
const BAZEL_LOCKFILE: &str = "MODULE.bazel.lock";

/// The start of a lockfile entry that records a workspace file's SHA-256, as `rules_rust`'s
/// `crate_universe` writes it for every manifest and `Cargo.lock` it reads:
/// `"FILE:@@//<path> <sha256>"`.
const BAZEL_LOCKFILE_ENTRY: &str = "\"FILE:@@//";

/// `bazel-lockfile-fresh`: every workspace file that `MODULE.bazel.lock` records by SHA-256
/// still has that SHA-256 (ADR-20261204-1031). An edit to a `Cargo.toml` or `Cargo.lock`,
/// even a comment, leaves the lockfile stale, and `--lockfile_mode=error` (`--config=ci`)
/// then fails every Bazel run; this catches it without Bazel, on the cargo path too. A tree
/// without `MODULE.bazel` and its lockfile passes; one with `MODULE.bazel` and no lockfile
/// fails. The entries are found by their text, every one on every line, not by parsing the
/// JSON: a lockfile that holds none in this form is reported too, so that a new form, after a
/// `rules_rust` or Bazel bump, fails here instead of leaving nothing checked.
pub(crate) fn check_bazel_lockfile(root: &Path) -> io::Result<Vec<Violation>> {
    let lockfile = Path::new(BAZEL_LOCKFILE);
    let fix = "run `bazel/bazel.sh build --nobuild //...` and commit `MODULE.bazel.lock` (not \
               `bazel mod deps`, which adds entries the build never uses)";
    let text = match fs::read_to_string(root.join(lockfile)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if !root.join("MODULE.bazel").try_exists()? {
                return Ok(Vec::new());
            }
            let message = format!("`MODULE.bazel` has no lockfile; {fix}");
            return Ok(vec![Violation::new(lockfile, 0, "bazel-lockfile-fresh", message)]);
        }
        Err(error) => return Err(error),
    };
    let mut violations = Vec::new();
    let mut entries: u32 = 0;
    for (line_index, line) in text.lines().enumerate() {
        let line_number = u32::try_from(line_index + 1).expect("fewer than 2^32 lines");
        for (start, _) in line.match_indices(BAZEL_LOCKFILE_ENTRY) {
            entries += 1;
            let rest = &line[start + BAZEL_LOCKFILE_ENTRY.len()..];
            let entry = rest.split('"').next().expect("split yields at least one part");
            if let Some(problem) = lockfile_entry_problem(root, entry) {
                let message = format!("{problem}; {fix}");
                let rule = "bazel-lockfile-fresh";
                violations.push(Violation::new(lockfile, line_number, rule, message));
            }
        }
    }
    if entries == 0 {
        let message = format!(
            "no line holds an entry `{BAZEL_LOCKFILE_ENTRY}<path> <sha256>\"`, so no digest is \
             checked; if `rules_rust` now writes its entries in another form, teach this rule \
             that form"
        );
        violations.push(Violation::new(lockfile, 0, "bazel-lockfile-fresh", message));
    }
    Ok(violations)
}

/// What is wrong with one lockfile entry, `<path> <sha256>` below `root`, if anything: a path
/// that is not plain and relative, a file that cannot be read, or one whose SHA-256 differs.
fn lockfile_entry_problem(root: &Path, entry: &str) -> Option<String> {
    let Some((path, digest)) = entry.rsplit_once(' ') else {
        return Some(format!("the entry `{entry}` is not `<plain relative path> <sha256>`"));
    };
    if !is_plain_relative(Path::new(path)) {
        return Some(format!("the entry `{entry}` is not `<plain relative path> <sha256>`"));
    }
    match fs::read(root.join(path)) {
        Ok(bytes) if sha256_hex(&bytes) == digest => None,
        Ok(_) => Some(format!("`{path}` changed since the lockfile recorded its SHA-256")),
        Err(error) => {
            Some(format!("`{path}`, which the lockfile records, cannot be read: {error}"))
        }
    }
}

/// Assertion density: at least two assertions per non-trivial function, per crate (ADR-0004).
pub(crate) fn density_violations(
    stats_by_crate: &BTreeMap<PathBuf, AssertionStats>,
) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (crate_root, stats) in stats_by_crate {
        if !stats.meets_density() {
            let message = format!(
                "{} assertions across {} non-trivial functions; the minimum is 2 per function on \
                 average. Assert arguments, results and invariants (ADR-0004)",
                stats.assertions, stats.functions
            );
            violations.push(Violation::new(crate_root, 0, "assertion-density", message));
        }
    }
    violations
}

/// The extensions of the files that the tree may hold (`file-kind`).
const FILE_EXTENSIONS: [&str; 13] = [
    "bazel", "bzl", "fixture", "frozen", "json", "lock", "md", "rs", "sh", "stderr", "toml", "txt",
    "yml",
];

/// The names of the files without such an extension that the tree may hold (`file-kind`).
/// `.git-blame-ignore-revs` is not one: a revision it lists hides a change from `git blame`
/// (ADR-20261202-0710).
const FILE_NAMES: [&str; 9] = [
    ".bazelignore",
    ".bazeliskrc",
    ".bazelrc",
    ".bazelversion",
    ".gitignore",
    ".gitkeep",
    "CODEOWNERS",
    "LICENSE",
    "justfile",
];

/// Files of another kind that the tree holds on purpose: Bazel's workspace status files
/// (`file-kind`).
const FILE_KIND_EXCEPTIONS: [&str; 2] =
    ["bazel/build_info_stamped.env", "bazel/build_info_unstamped.env"];

/// How a file of [`BINARY_FILES`] is named.
#[derive(Clone, Copy)]
enum BinaryName {
    /// Any name with this extension.
    Extension(&'static str),
    /// This name, exactly.
    Exact(&'static str),
    /// This prefix, then exactly three ASCII digits.
    Numbered(&'static str),
}

/// A kind of binary file that the tree may hold: the directory it is under (at any depth),
/// where a `*` stands for any one directory, how it is named, and the bytes it starts with.
struct BinaryFile {
    /// The directory, relative to the root, without a final slash.
    directory: &'static str,
    /// How the file is named.
    name: BinaryName,
    /// The bytes the file starts with; empty for a kind that has none.
    signature: &'static [u8],
}

/// The binary files that the tree holds on purpose, which `file-kind` allows and `text-bytes`
/// spares, and nothing else: the branding's PNGs; the apps' golden PNGs, which the apps' golden
/// tests (taskui's, and the viewer's `profile-view`) compare the rendered views with; and the
/// `blocks` and `data-NNN` files of the `.ndf`
/// fixtures, which `crates/ndf/tests/fixture.rs` reads (ADR-20261217-0003, points 3 and 5).
/// A data file is raw values, so it has no signature to check.
const BINARY_FILES: [BinaryFile; 4] = [
    BinaryFile {
        directory: "docs/branding",
        name: BinaryName::Extension("png"),
        signature: &PNG_SIGNATURE,
    },
    BinaryFile {
        directory: "apps/*/tests/golden",
        name: BinaryName::Extension("png"),
        signature: &PNG_SIGNATURE,
    },
    BinaryFile {
        directory: "crates/ndf/tests/fixtures",
        name: BinaryName::Exact("blocks"),
        signature: b"NDFBLOCK",
    },
    BinaryFile {
        directory: "crates/ndf/tests/fixtures",
        name: BinaryName::Numbered("data-"),
        signature: b"",
    },
];

/// The signature that `file` must start with to be a binary file of [`BINARY_FILES`], if its
/// path and name are one's; only its bytes make it one ([`is_binary_file`]).
fn binary_signature(file: &Path) -> Option<&'static [u8]> {
    let name = file.file_name()?.to_str()?;
    let kind = BINARY_FILES.iter().find(|kind| {
        let named = match kind.name {
            BinaryName::Extension(extension) => {
                file.extension().is_some_and(|known| known == extension)
            }
            BinaryName::Exact(exact) => name == exact,
            BinaryName::Numbered(prefix) => name.strip_prefix(prefix).is_some_and(|number| {
                number.len() == 3 && number.bytes().all(|byte| byte.is_ascii_digit())
            }),
        };
        named && is_under(file, kind.directory)
    })?;
    let is_numbered = matches!(kind.name, BinaryName::Numbered(_));
    assert_eq!(
        kind.signature.is_empty(),
        is_numbered,
        "only a numbered kind, raw values, has no signature: {}",
        kind.directory
    );
    Some(kind.signature)
}

/// True if `file`, a relative path of plain names, lies below `directory`, at any depth, where
/// a `*` in `directory` stands for any one directory.
fn is_under(file: &Path, directory: &str) -> bool {
    assert!(!directory.is_empty(), "a directory is named");
    assert!(!directory.ends_with('/'), "a directory without a final slash: {directory}");
    if !is_plain_relative(file) {
        return false;
    }
    let mut parts = file.iter();
    for wanted in directory.split('/') {
        if !parts.next().is_some_and(|name| wanted == "*" || name == wanted) {
            return false;
        }
    }
    parts.next().is_some()
}

/// True if `file`, holding `bytes`, is a binary file of [`BINARY_FILES`]: named as one, and
/// starting with its signature.
fn is_binary_file(file: &Path, bytes: &[u8]) -> bool {
    let is_binary = binary_signature(file).is_some_and(|signature| bytes.starts_with(signature));
    assert!(!is_binary || is_plain_relative(file), "a binary file is a plain relative path");
    is_binary
}

/// `file-kind`: every file of `files` has an extension of [`FILE_EXTENSIONS`], a name of
/// [`FILE_NAMES`], is one of [`FILE_KIND_EXCEPTIONS`], is a binary file of [`BINARY_FILES`]
/// that starts with its signature, or is a snapshot of [`FIXTURE_SNAPSHOTS`].
///
/// # Errors
///
/// Returns an error if a file named like a binary file of [`BINARY_FILES`] cannot be read.
pub(crate) fn file_kind_violations(root: &Path, files: &[PathBuf]) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for file in files {
        let has_extension = file
            .extension()
            .is_some_and(|extension| FILE_EXTENSIONS.iter().any(|known| extension == *known));
        let has_name =
            file.file_name().is_some_and(|name| FILE_NAMES.iter().any(|known| name == *known));
        let is_exception = FILE_KIND_EXCEPTIONS.map(Path::new).contains(&file.as_path());
        let (snapshots, snapshot_kind) = FIXTURE_SNAPSHOTS;
        let is_snapshot = file.starts_with(snapshots)
            && file.extension().is_some_and(|extension| extension == snapshot_kind);
        let is_binary_name = binary_signature(file).is_some();
        let is_binary = is_binary_name && is_binary_file(file, &fs::read(root.join(file))?);
        if !has_extension && !has_name && !is_exception && !is_binary && !is_snapshot {
            let message = if is_binary_name {
                UNSIGNED_BINARY_MESSAGE
            } else {
                "a file of a kind the repository does not hold; keep it out, or, for a kind that \
                 belongs, add its extension or name to `FILE_EXTENSIONS` or `FILE_NAMES` in \
                 xtask/src/tidy/workspace.rs (TIGER_STYLE.md, Tooling)"
            };
            violations.push(Violation::new(file, 0, "file-kind", message));
        }
    }
    assert!(violations.len() <= files.len(), "one violation per file at most");
    Ok(violations)
}

/// What `file-kind` says of a file named as a binary file of [`BINARY_FILES`] that does not
/// start with its kind's signature.
const UNSIGNED_BINARY_MESSAGE: &str = "named as a binary file of `BINARY_FILES` in \
     xtask/src/tidy/workspace.rs, but it does not start with that kind's signature; write the \
     file in its format, or keep it out (TIGER_STYLE.md, Tooling)";

/// The first bytes of every PNG file (ISO/IEC 15948, 5.2).
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

/// The planted cases of `text-bytes` in tidy's fixtures, which hold the bytes it reports.
const TEXT_BYTES_CASES: [&str; 2] = [
    "xtask/fixtures/workspace/text-bytes/tab.fires.fixture",
    "xtask/fixtures/workspace/text-bytes/trailing.fires.fixture",
];

/// The directory of tidy's snapshots and their kind, which `file-kind` allows there alone.
const FIXTURE_SNAPSHOTS: (&str, &str) = ("xtask/fixtures/tidy", "snapshot");

/// `text-bytes`: no line of a file holds a tab or a carriage return or ends in whitespace, and a
/// file that is not empty ends in a newline. Every file is text, read as bytes, so that a byte
/// that is not UTF-8 hides nothing; whitespace is an ASCII whitespace byte, or a character that
/// Unicode calls whitespace where the line is UTF-8. Spared: a binary file of [`BINARY_FILES`]
/// that starts with its signature, and the planted cases of [`TEXT_BYTES_CASES`].
///
/// # Errors
///
/// Returns an error if a file cannot be read.
pub(crate) fn text_bytes_violations(root: &Path, files: &[PathBuf]) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for file in
        files.iter().filter(|file| !TEXT_BYTES_CASES.map(Path::new).contains(&file.as_path()))
    {
        let bytes = fs::read(root.join(file))?;
        if is_binary_file(file, &bytes) {
            continue;
        }
        for (index, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
            let ends_in_space = line.last().is_some_and(u8::is_ascii_whitespace)
                || String::from_utf8_lossy(line).ends_with(char::is_whitespace);
            let problem = if line.contains(&b'\t') {
                "a tab; indent with spaces"
            } else if line.contains(&b'\r') {
                "a carriage return; end lines with `\\n` alone"
            } else if ends_in_space {
                "trailing whitespace; remove it"
            } else {
                continue;
            };
            let line_number = u32::try_from(index + 1).expect("fewer than 2^32 lines");
            let message = format!("{problem} (TIGER_STYLE.md, Tooling)");
            violations.push(Violation::new(file, line_number, "text-bytes", message));
        }
        if bytes.last().is_some_and(|last| *last != b'\n') {
            let message = "no newline at the end of the file; add one (TIGER_STYLE.md, Tooling)";
            violations.push(Violation::new(file, 0, "text-bytes", message));
        }
    }
    assert!(violations.iter().all(|violation| violation.rule == "text-bytes"), "one rule");
    Ok(violations)
}

/// The directories of Rust files that no crate compiles as a module, which `orphan-module`
/// spares: the lint library's UI cases, which their test compiles one by one, and the clippy
/// fixtures, which their test compiles as the modules of a crate of its own.
const ORPHAN_FIXTURES: [&str; 2] = ["lints/ui", "xtask/fixtures/clippy"];

/// The Rust files outside every package that Bazel compiles, not Cargo, which `orphan-module`
/// spares: the dylint driver and the symbols file of its build script's output.
const BAZEL_SOURCES: [&str; 2] =
    ["bazel/dylint/driver.rs", "bazel/dylint/out_dir/extra_symbols.rs"];

/// The crate roots that Cargo finds in a package without a manifest entry, relative to the
/// package: `*` stands for one file or directory name.
const CRATE_ROOTS: [&str; 11] = [
    "build.rs",
    "src/lib.rs",
    "src/main.rs",
    "src/bin/*.rs",
    "src/bin/*/main.rs",
    "tests/*.rs",
    "tests/*/main.rs",
    "benches/*.rs",
    "benches/*/main.rs",
    "examples/*.rs",
    "examples/*/main.rs",
];

/// Upper bound on the module files that the walk from the crate roots visits.
const MODULE_FILES_MAX: u32 = 100_000;

/// `orphan-module`: every `.rs` file in `files` lies in a Cargo package and is a crate root that
/// Cargo finds ([`CRATE_ROOTS`]), or is reached from one through `mod name;` items, or lies in
/// [`ORPHAN_FIXTURES`], or is one of [`BAZEL_SOURCES`]. Rust ignores any other file without a
/// word, so its tests never run. A package is a directory whose `Cargo.toml` has a `[package]`
/// table ([`is_package_header`]). `#[path]` is not followed, since ADR-20261202-1021 forbids it,
/// so the file it names is reported.
///
/// # Errors
///
/// Returns an error if a manifest or a module file cannot be read.
pub(crate) fn orphan_module_violations(
    root: &Path,
    files: &[PathBuf],
) -> io::Result<Vec<Violation>> {
    let packages = packages(root, files)?;
    let package_of = |file: &Path| package_of(file, &packages);
    let sources: Vec<(&PathBuf, Option<PathBuf>)> = files
        .iter()
        .filter(|file| file.extension().is_some_and(|extension| extension == "rs"))
        .filter(|file| !ORPHAN_FIXTURES.iter().any(|fixture| file.starts_with(fixture)))
        .filter(|file| !BAZEL_SOURCES.map(Path::new).contains(&file.as_path()))
        .map(|file| (file, package_of(file)))
        .collect();
    let roots: Vec<PathBuf> = sources
        .iter()
        .filter_map(|(file, owner)| owner.as_ref().map(|package| (file, package)))
        .filter(|(file, package)| is_crate_root(file, package))
        .map(|(file, _)| (*file).clone())
        .collect();
    let reached = reached_modules(root, roots, files)?;
    let mut violations = Vec::new();
    for (file, package) in &sources {
        let message = if package.is_none() {
            "no package holds this file, so Cargo never compiles it and its tests never run; \
             move it into a crate, or delete it (ADR-0033, point 10)"
        } else if reached.contains(*file) {
            continue;
        } else {
            "no `mod` item reaches this file, so Rust never compiles it and its tests never run; \
             declare it with `mod`, or delete it (ADR-0033, point 10)"
        };
        violations.push(Violation::new(file, 0, "orphan-module", message));
    }
    assert!(violations.len() <= sources.len(), "one violation per source at most");
    Ok(violations)
}

/// True if the manifest line `line` opens the `[package]` table, read as `manifest`'s rules read
/// a header: whatever its spaces, quotes and a trailing comment, `[ "package" ] # the crate`.
fn is_package_header(line: &str) -> bool {
    let header = line.trim_start();
    header.starts_with('[')
        && !header.starts_with("[[")
        && super::manifest::header_segments(header) == ["package"]
}

/// True if `file` is a crate root that Cargo finds in `package` ([`CRATE_ROOTS`]).
fn is_crate_root(file: &Path, package: &Path) -> bool {
    let Ok(inside) = file.strip_prefix(package) else {
        return false;
    };
    let parts: Vec<&OsStr> = inside.iter().collect();
    CRATE_ROOTS.iter().any(|pattern| {
        let pattern_parts: Vec<&str> = pattern.split('/').collect();
        pattern_parts.len() == parts.len()
            && pattern_parts.iter().zip(&parts).all(|(expected, part)| match *expected {
                "*" => true,
                "*.rs" => Path::new(part).extension().is_some_and(|extension| extension == "rs"),
                name => *part == name,
            })
    })
}

/// Every module file that a `mod name;` chain from `roots` reaches, the roots included, among
/// `files`. A crate root and a `mod.rs` own their directory; any other file `a.rs` owns `a/`.
/// An inline `mod a { .. }` adds `a/` to the directory of the `mod` items inside it.
fn reached_modules(
    root: &Path,
    roots: Vec<PathBuf>,
    files: &[PathBuf],
) -> io::Result<BTreeSet<PathBuf>> {
    let owns_directory: BTreeSet<PathBuf> = roots.iter().cloned().collect();
    let mut reached = BTreeSet::new();
    let mut pending = roots;
    for _ in 0..MODULE_FILES_MAX {
        let Some(file) = pending.pop() else {
            return Ok(reached);
        };
        if !reached.insert(file.clone()) {
            continue;
        }
        let parent = file.parent().unwrap_or_else(|| Path::new("")).to_path_buf();
        let is_mod_file = file.file_name().is_some_and(|name| name == "mod.rs");
        let directory = if owns_directory.contains(&file) || is_mod_file {
            parent
        } else {
            parent.join(file.file_stem().unwrap_or_default())
        };
        let text = fs::read_to_string(root.join(&file))?;
        for (name, module_directory) in declared_modules(&text, &directory) {
            let candidates = [
                module_directory.join(format!("{name}.rs")),
                module_directory.join(&name).join("mod.rs"),
            ];
            pending.extend(candidates.into_iter().filter(|candidate| files.contains(candidate)));
        }
    }
    panic!(
        "the crate roots reach {MODULE_FILES_MAX} or more module files, a file counted once for \
         each root or `mod` item that leads to it"
    );
}

/// The `mod name;` items of a file whose modules live in `directory`, at any depth of inline
/// modules, each with the directory its file lies in. A `mod` with `#[path]` is left out, and so
/// is every item of a file that does not parse, which the `parse` rule reports.
fn declared_modules(text: &str, directory: &Path) -> Vec<(String, PathBuf)> {
    let Ok(file) = super::nesting::parse_file(text) else {
        return Vec::new();
    };
    let mut declared = Vec::new();
    let mut pending: Vec<(Vec<syn::Item>, PathBuf)> = vec![(file.items, directory.to_path_buf())];
    for _ in 0..MODULE_FILES_MAX {
        let Some((items, inside)) = pending.pop() else {
            return declared;
        };
        for item in items {
            let syn::Item::Mod(module) = item else {
                continue;
            };
            let name = module.ident.to_string().trim_start_matches("r#").to_owned();
            let has_path = module.attrs.iter().any(|attribute| attribute.path().is_ident("path"));
            match module.content {
                Some((_, inner)) => pending.push((inner, inside.join(&name))),
                None if !has_path => declared.push((name, inside.clone())),
                None => {}
            }
        }
    }
    panic!("a file holds {MODULE_FILES_MAX} or more item lists, its own and one per inline module");
}

/// The packages among `files`: the directories whose `Cargo.toml` has a `[package]` table
/// ([`is_package_header`]).
///
/// # Errors
///
/// Returns an error if a manifest cannot be read.
fn packages(root: &Path, files: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut packages = Vec::new();
    for manifest in
        files.iter().filter(|file| file.file_name().is_some_and(|name| name == "Cargo.toml"))
    {
        let text = fs::read_to_string(root.join(manifest))?;
        if text.lines().any(is_package_header) {
            packages.push(manifest.parent().expect("a manifest lies in a directory").to_path_buf());
        }
    }
    Ok(packages)
}

/// The package that holds `file`, the nearest of `packages` above it.
fn package_of(file: &Path, packages: &[PathBuf]) -> Option<PathBuf> {
    assert!(file.is_relative(), "the path is relative to the root");
    file.ancestors()
        .skip(1)
        .find(|directory| packages.iter().any(|package| package == directory))
        .map(Path::to_path_buf)
}

/// The crate root and the module path from it of each `.rs` file of `files` that the `mod`
/// chains from the crate roots ([`CRATE_ROOTS`]) reach exactly once, for
/// `callbacks-last-imported`, which reads the aliases of a crate by their path. Unlike
/// `orphan-module`'s walk, only a `mod` item whose attributes are all doc comments is followed,
/// inline or not, since under another `cfg` a gated one may be gone, and `#[path]` would move
/// it. A file that two roots reach, or that one reaches twice, is left out.
///
/// # Errors
///
/// Returns an error if a manifest or a module file cannot be read.
pub(crate) fn crate_modules(
    root: &Path,
    files: &[PathBuf],
) -> io::Result<BTreeMap<PathBuf, (PathBuf, Vec<String>)>> {
    let packages = packages(root, files)?;
    let listed: BTreeSet<&PathBuf> = files.iter().collect();
    let is_root = |file: &&PathBuf| {
        file.extension().is_some_and(|extension| extension == "rs")
            && package_of(file, &packages).is_some_and(|package| is_crate_root(file, &package))
    };
    let mut pending: Vec<(PathBuf, PathBuf, Vec<String>)> =
        files.iter().filter(is_root).map(|file| (file.clone(), file.clone(), Vec::new())).collect();
    let mut reached: BTreeMap<PathBuf, Vec<(PathBuf, Vec<String>)>> = BTreeMap::new();
    for _ in 0..MODULE_FILES_MAX {
        let Some((file, crate_root, module)) = pending.pop() else {
            let once = reached.into_iter().filter_map(|(file, mut visits)| {
                let only = visits.pop().filter(|_| visits.is_empty())?;
                Some((file, only))
            });
            return Ok(once.collect());
        };
        let parent = file.parent().unwrap_or_else(|| Path::new("")).to_path_buf();
        let owns_directory =
            file == crate_root || file.file_name().is_some_and(|name| name == "mod.rs");
        let directory =
            if owns_directory { parent } else { parent.join(file.file_stem().unwrap_or_default()) };
        let text = fs::read_to_string(root.join(&file))?;
        for (inner, module_directory) in documented_modules(&text, &directory) {
            let named = inner.last().expect("a module has a name");
            let name = named.trim_start_matches("r#");
            let candidates = [
                module_directory.join(format!("{name}.rs")),
                module_directory.join(name).join("mod.rs"),
            ];
            let mut present = candidates.into_iter().filter(|candidate| listed.contains(candidate));
            if let (Some(found), None) = (present.next(), present.next()) {
                let path = [module.as_slice(), &inner].concat();
                pending.push((found, crate_root.clone(), path));
            }
        }
        reached.entry(file).or_default().push((crate_root, module));
    }
    panic!(
        "callbacks-last-imported: the crate roots reach {MODULE_FILES_MAX} or more module \
         files, a file counted once for each root or `mod` item that leads to it"
    );
}

/// The `mod name;` items of a file whose modules live in `directory`, at any depth of inline
/// modules, each with its module path inside the file and the directory its file lies in. Only
/// a `mod` item whose attributes are all doc comments is read, inline or not; a file that does
/// not parse, which the `parse` rule reports, has none.
fn documented_modules(text: &str, directory: &Path) -> Vec<(Vec<String>, PathBuf)> {
    let Ok(file) = super::nesting::parse_file(text) else {
        return Vec::new();
    };
    let mut declared = Vec::new();
    let mut pending: Vec<(Vec<syn::Item>, PathBuf, Vec<String>)> =
        vec![(file.items, directory.to_path_buf(), Vec::new())];
    for _ in 0..MODULE_FILES_MAX {
        let Some((items, inside, path)) = pending.pop() else {
            return declared;
        };
        for item in items {
            let syn::Item::Mod(module) = item else {
                continue;
            };
            if !module.attrs.iter().all(|attribute| attribute.path().is_ident("doc")) {
                continue;
            }
            let name = module.ident.to_string().trim_start_matches("r#").to_owned();
            let inner = [path.as_slice(), &[module.ident.to_string()]].concat();
            match module.content {
                Some((_, nested)) => pending.push((nested, inside.join(&name), inner)),
                None => declared.push((inner, inside.clone())),
            }
        }
    }
    panic!(
        "callbacks-last-imported: a file holds {MODULE_FILES_MAX} or more item lists, its own and \
         one per inline module"
    );
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{
        GammaDirective, Lexed, Suppression, Tally, check_expect_budget, check_expect_listed,
        crate_root, density_violations, is_snapshot_draft,
    };
    use crate::tidy::AssertionStats;
    use crate::tidy::scratch::Scratch;

    /// The suppressions in the Rust source `text`, lexed once as tidy lexes a file.
    fn suppressions(text: &str) -> Vec<Suppression> {
        let source = Lexed::lex(text);
        super::suppressions(&source, &super::gamma_directives(&source))
    }

    /// The number of suppressions in `text`.
    fn suppression_count(text: &str) -> usize {
        suppressions(text).len()
    }

    /// The cargo-gamma directives of the Rust source `text`.
    fn gamma_directives(text: &str) -> Vec<GammaDirective> {
        super::gamma_directives(&Lexed::lex(text))
    }

    // Goal: suppressions are counted as tokens: plain, inner, inside `cfg_attr`, several in one
    // attribute, and inside a macro body.
    #[test]
    fn expect_attributes_are_counted_on_tokens() {
        assert_eq!(suppression_count("#[expect(dead_code, reason = \"x\")]\nfn a() {}"), 1);
        assert_eq!(suppression_count("#![expect(dead_code, reason = \"x\")]"), 1);
        assert_eq!(
            suppression_count("# [ expect ( dead_code ) ]\nfn a() {}"),
            1,
            "spacing is free"
        );
        let hidden = "#[cfg_attr(all(), expect(clippy::indexing_slicing, reason = \"x\"))]";
        assert_eq!(suppression_count(hidden), 1, "cfg_attr does not hide a suppression");
        let two = "#[cfg_attr(test, expect(a, reason = \"x\"), expect(b, reason = \"y\"))]";
        assert_eq!(suppression_count(two), 2, "each suppression counts");
        let in_macro = "macro_rules! m { () => { #[expect(dead_code)] fn a() {} }; }";
        assert_eq!(suppression_count(in_macro), 1, "macro bodies are counted");
        let deep = "mod tests { impl A { fn b() { { #[cfg_attr(all(), cfg_attr(all(), \
                    expect(dead_code)))] let _c = 1; } } } }";
        assert_eq!(suppression_count(deep), 1, "any depth");
    }

    // Goal: only suppressions count: the method `expect`, text in strings and comments, other
    // attributes and a file that does not lex all count as zero.
    #[test]
    fn expect_count_ignores_everything_else() {
        assert_eq!(suppression_count("fn a() { b().expect(\"reason\"); }"), 0, "a method call");
        assert_eq!(suppression_count("const A: &str = \"#[expect(dead_code)]\";"), 0, "a string");
        assert_eq!(suppression_count("/// #[expect(dead_code)]\nfn a() {}"), 0, "a doc comment");
        assert_eq!(suppression_count("// #[expect(dead_code)]\nfn a() {}"), 0, "a comment");
        assert_eq!(
            suppression_count("#[should_panic(expected = \"x\")]\nfn a() {}"),
            0,
            "expected"
        );
        assert_eq!(suppression_count("#[derive(Debug)]\nstruct A;"), 0, "another attribute");
        assert_eq!(suppression_count("#[expect]\nfn a() {}"), 0, "no parenthesised lint");
        assert_eq!(
            suppression_count("fn a() { expect(1); }"),
            0,
            "a function outside an attribute"
        );
        assert_eq!(suppression_count("fn a() { m![expect(1)]; }"), 0, "a macro's brackets");
        let after_attribute = "#[derive(Debug)] static A: [u8; expect(3)] = [0; 3];";
        assert_eq!(suppression_count(after_attribute), 0, "brackets later in the same sequence");
        assert_eq!(suppression_count("fn a( {"), 0, "a file that does not lex");
    }

    // Goal: every cargo-gamma directive is found, with its line and whether it gives a reason:
    // an attribute, one inside `cfg_attr`, the comment forms `gamma::`, `gamma(` and `gamma]`,
    // with spaces after `#[`, after code, two in one comment, and a comment that does not lex.
    #[test]
    fn gamma_directives_are_found_in_attributes_and_comments() {
        let found = |text: &str| -> Vec<(u32, bool)> {
            let directives = gamma_directives(text);
            directives.iter().map(|directive| (directive.line, directive.has_reason)).collect()
        };
        assert_eq!(found("#[gamma::skip(reason = \"x\")]\nfn a() {}"), [(1, true)], "attribute");
        let hidden = "\n#[cfg_attr(test, inline, gamma::skip(arith))]\nfn a() {}";
        assert_eq!(found(hidden), [(2, false)], "cfg_attr does not hide a directive");
        let raw = "#[gamma::skip(all, reason = r\"x\")]\nfn a() {}";
        assert_eq!(found(raw), [(1, true)], "a raw string is a reason");
        let comments = "// #[gamma::skip(reason = \"x\")]\nfn a() {\n    // #[gamma(x = 2)]\n}\n\
                        // #[  gamma::expect(killed)]\n// #[gamma]\nfn b() {}";
        assert_eq!(found(comments), [(1, true), (3, false), (5, false), (6, false)], "comments");
        let trailing = "fn a() -> u32 { 1 } // #[gamma::skip(reason = \"x\")]";
        assert_eq!(found(trailing), [(1, true)], "a comment after code");
        let two = "// #[gamma::skip(a, reason = \"x\")] #[gamma::skip(b)]\nfn a() {}";
        assert_eq!(found(two), [(1, true), (1, false)], "each attribute of a comment");
        let commented = "//// #[gamma::skip(arith)]\nfn a() {}\n//* #[gamma::skip(arith)]\n\
                         fn b() {}\n//! #[gamma::skip(arith)] //\n//!/ #[gamma::skip(arith)]";
        assert_eq!(found(commented), [(1, false), (3, false)], "`////` and `//*`, not `//!`");
        let rooted =
            "#[::gamma::skip(arith)]\nfn a() {}\n#[cfg_attr(test, ::gamma::skip)]\nfn b() {}";
        assert_eq!(found(rooted), [(1, false), (3, false)], "a leading `::`");
        assert_eq!(found("// #[gamma::skip(\"]\nfn a() {}"), [(1, false)], "a comment that fails");
        assert_eq!(suppression_count(two), 2, "each directive counts in the budget");
    }

    // Goal: what is not a directive is not found: a doc or block comment, prose that mentions
    // one, a string, another attribute's `gamma` argument, a path that only ends in `gamma`, and
    // `reason` that is no string or sits below the directive's top level.
    #[test]
    fn gamma_directives_ignore_everything_else() {
        let none = [
            "/// #[gamma::skip(reason = \"x\")]\nfn a() {}",
            "/* #[gamma::skip(reason = \"x\")] */\nfn a() {}",
            "// See #[gamma::skip] above.\nfn a() {}",
            "// #[gammas::skip]\nfn a() {}",
            "const A: &str = \"// #[gamma::skip(reason = \\\"x\\\")]\";",
            "#[doc(alias = \"gamma\")]\nfn a() {}",
            "#[crate::gamma::skip]\nfn a() {}",
            "#[cfg(feature = \"x\")]\nfn gamma() {}",
        ];
        for text in none {
            assert_eq!(gamma_directives(text), [], "no directive in {text}");
        }
        for path_inside in ["#[crate::gamma::skip]\nfn a() {}", "#[a::b(::gamma::skip)]\nfn a() {}"]
        {
            let found = gamma_directives(path_inside);
            assert_eq!(found.len(), usize::from(path_inside.contains("a::b")), "{path_inside}");
        }
        let no_string = gamma_directives("#[gamma::skip(reason = 1)]\nfn a() {}");
        assert_eq!(no_string.len(), 1, "a directive whose reason is no string");
        assert!(!no_string[0].has_reason, "a reason is a string");
        let nested = gamma_directives("#[gamma::skip(all(reason = \"x\"))]\nfn a() {}");
        assert!(!nested[0].has_reason, "the reason sits at the top level of the arguments");
        for empty in ["\"\"", "\"  \"", "r\"\"", "r#\"\"#"] {
            let text = format!("// #[gamma::skip(arith, reason = {empty})]\nfn a() {{}}");
            assert!(!gamma_directives(&text)[0].has_reason, "an empty reason: {empty}");
        }
        let raw = gamma_directives("// #[gamma::skip(reason = r#\"x\"#)]\nfn a() {}");
        assert!(raw[0].has_reason, "a raw string with hashes is a reason");
    }

    // Goal: `gamma-reason` reports each directive without a reason on its line, and nothing
    // else.
    #[test]
    fn gamma_reason_reports_each_directive_without_one() {
        let text = "// #[gamma::skip(reason = \"x\")]\nfn a() {}\n// #[gamma::skip(arith)]\n\
                    fn b() {}\n#[cfg_attr(test, gamma::skip)]\nfn c() {}";
        let (violations, _) = super::rust_source_rules(Path::new("crates/demo/src/lib.rs"), text);
        let lines: Vec<u32> = violations.iter().map(|violation| violation.line).collect();
        assert_eq!(lines, [3, 5], "the two directives without a reason");
        assert!(violations.iter().all(|violation| violation.rule == "gamma-reason"), "the rule");
    }

    // Goal: `gamma-variable` reports cargo-gamma's variables in a string, an identifier, a
    // macro body and a `let doc = ..`, each on its line, but not in a comment, a doc comment or
    // a `#[doc = ..]`, nor in the definition of
    // `GAMMA_VARIABLES` in this file, while the rest of this file is read. The texts are built
    // from that constant, which is the one place that spells the names.
    #[test]
    fn gamma_variables_are_reported_outside_comments() {
        let [active, reach] = super::GAMMA_VARIABLES;
        let text = format!(
            "// {active} in a comment.\nfn a() {{ let _x = env::var(\"{active}\"); }}\n\
             const {reach}_NAME: u8 = 0;\nfn b() {{ m!(\"x {reach}\"); }}\n/// {active} in a doc.\n\
             //! {reach} in an inner doc.\n#[doc = \"{active}\"]\nfn c() {{}}\n\
             fn d() {{ let doc = \"{active}\"; }}"
        );
        let path = Path::new("xtask/tests/example.rs");
        let lines = |file: &Path, source: &str| -> Vec<u32> {
            let violations = super::gamma_variable_violations(file, &Lexed::lex(source));
            violations.iter().map(|violation| violation.line).collect()
        };
        let expected = [2, 3, 4, 9];
        assert_eq!(lines(path, &text), expected, "a string, an identifier, a macro, a `let doc`");
        let home = Path::new("xtask/src/tidy/workspace.rs");
        assert_eq!(lines(home, &text), expected, "the rest of the home is read");
        let definition = format!("const GAMMA_VARIABLES: [&str; 2] = [\"{active}\", \"{reach}\"];");
        assert_eq!(lines(home, &definition), Vec::<u32>::new(), "the definition in the home");
        assert_eq!(lines(path, &definition), [1, 1], "a definition anywhere else");
    }

    // Goal: unreviewed insta snapshots are recognised by their extension.
    #[test]
    fn snapshot_drafts_are_recognised() {
        assert!(is_snapshot_draft(Path::new("tests/snapshots/a.snap.new")));
        assert!(!is_snapshot_draft(Path::new("tests/snapshots/a.snap")));
    }

    // Goal: crate roots are recognised from paths alone.
    #[test]
    fn crate_roots_are_recognised() {
        let lib = Path::new("crates/base/src/lib.rs");
        assert_eq!(crate_root(lib).as_deref(), Some(Path::new("crates/base")));
        assert_eq!(crate_root(Path::new("xtask/src/tidy.rs")), None);
        assert_eq!(crate_root(Path::new("crates")), None, "the directory itself is no crate");
    }

    // Goal: the tally sums per crate, ignores tooling for density and counts every `#[expect]`.
    #[test]
    fn tally_sums_per_crate() {
        let mut tally = Tally::new();
        let stats = AssertionStats { functions: 1, assertions: 1 };
        let found_at = |line: u32, kind: &str| Suppression { line, kind: kind.to_owned() };
        tally.add(Path::new("crates/a/src/lib.rs"), &[found_at(1, "dead_code")], stats);
        tally.add(Path::new("crates/a/src/b.rs"), &[], stats);
        let main = [found_at(2, "dead_code"), found_at(5, "gamma"), found_at(7, "gamma")];
        tally.add(Path::new("xtask/src/main.rs"), &main, stats);
        assert_eq!(tally.suppression_count, 4);
        assert_eq!(tally.listed.len(), 3, "by file and kind");
        let gamma = (Path::new("xtask/src/main.rs").to_path_buf(), "gamma".to_owned());
        assert_eq!(tally.listed.get(&gamma), Some(&vec![5, 7]), "with their lines");
        let expected = AssertionStats { functions: 2, assertions: 2 };
        assert_eq!(tally.stats_by_crate.get(Path::new("crates/a")), Some(&expected));
        assert_eq!(tally.stats_by_crate.len(), 1, "tooling has no density requirement");
        let violations = density_violations(&tally.stats_by_crate);
        assert_eq!(violations.len(), 1, "one assertion per function is too few");
        assert_eq!(violations[0].path, Path::new("crates/a"));
    }

    // Goal: the count must equal the budget exactly: one above and one below both fail, and a
    // budget file that is not a number is itself a violation, and a missing one is an error,
    // not a panic.
    #[test]
    fn expect_budget_is_an_exact_match() {
        let scratch = Scratch::new("expect-budget");
        scratch.write(super::EXPECT_BUDGET_FILE, "1\n");
        let rules = |count: u32| -> Vec<&'static str> {
            let violations = check_expect_budget(scratch.root(), count).unwrap();
            violations.iter().map(|violation| violation.rule).collect()
        };
        assert_eq!(rules(1), Vec::<&str>::new(), "the count equals the budget");
        assert_eq!(rules(2), ["expect-budget"], "one more needs a human");
        assert_eq!(rules(0), ["expect-budget"], "one fewer ratchets the budget down");
        scratch.write(super::EXPECT_BUDGET_FILE, "many\n");
        assert_eq!(rules(1), ["expect-budget"], "the budget must be a number");
        scratch.write(super::EXPECT_BUDGET_FILE, "1\nxtask/src/main.rs dead_code 1\n");
        assert_eq!(rules(1), Vec::<&str>::new(), "the total is the first line, rows follow");
        let error = check_expect_budget(Scratch::new("no-budget").root(), 0).unwrap_err();
        let kind = error.kind();
        assert_eq!(kind, super::io::ErrorKind::NotFound, "a missing budget is an error");
    }

    // Goal: an `expect`'s kind is the lints it names, without spaces and without its reason,
    // and a cargo-gamma directive's is `gamma`.
    #[test]
    fn suppressions_are_named_by_kind() {
        let kinds = |text: &str| -> Vec<String> {
            suppressions(text).into_iter().map(|suppression| suppression.kind).collect()
        };
        let lint = "#[expect(clippy :: min_ident_chars, reason = \"x\")]\nfn a() {}";
        assert_eq!(kinds(lint), ["clippy::min_ident_chars"], "a path, without spaces");
        assert_eq!(kinds("#[expect(dead_code, unused)]"), ["dead_code,unused"], "two lints");
        assert_eq!(kinds("#[expect(reason = \"x\")]"), ["expect"], "no lint");
        let gamma = "// #[gamma::skip(reason = \"x\")]\n#[expect(dead_code)]\nfn a() {}";
        assert_eq!(kinds(gamma), ["gamma", "dead_code"], "directives first, then expects");
        let lines: Vec<u32> = suppressions(gamma).iter().map(|found| found.line).collect();
        assert_eq!(lines, [1, 2], "each with its line");
    }

    // Goal: every file's suppressions of each kind equal its row: a swapped suppression, one
    // that moves to another file or lint and keeps the total, is reported at its own file and
    // line, and on the row it left; a count above or below its row, a line that is no row,
    // and a repeated row are reported on the budget file's lines, and of a repeated row the
    // first is read.
    #[test]
    fn each_suppression_is_listed() {
        let scratch = Scratch::new("expect-listed");
        let budget_file = super::EXPECT_BUDGET_FILE;
        let reported = |budget: &str, found: &[(&str, &str, &[u32])]| -> Vec<String> {
            scratch.write(budget_file, budget);
            let listed = found
                .iter()
                .map(|(file, kind, lines)| {
                    ((PathBuf::from(file), (*kind).to_owned()), lines.to_vec())
                })
                .collect();
            let violations = check_expect_listed(scratch.root(), &listed).unwrap();
            assert!(violations.iter().all(|violation| violation.rule == "expect-listed"));
            violations
                .iter()
                .map(|violation| format!("{}:{}", violation.path.display(), violation.line))
                .collect()
        };
        let row = |line: u32| format!("{budget_file}:{line}");
        let budget = "2\ncrates/a/src/lib.rs dead_code 1\nxtask/src/main.rs gamma 1\n";
        let gamma: (&str, &str, &[u32]) = ("xtask/src/main.rs", "gamma", &[4]);
        let exact = [("crates/a/src/lib.rs", "dead_code", &[3][..]), gamma];
        assert_eq!(reported(budget, &exact), Vec::<String>::new(), "every row matches");
        let moved = [("crates/a/src/b.rs", "dead_code", &[7][..]), gamma];
        assert_eq!(reported(budget, &moved), ["crates/a/src/b.rs:7".to_owned(), row(2)], "moved");
        let swapped = [("crates/a/src/lib.rs", "unused", &[3, 9][..]), gamma];
        let at_both = ["crates/a/src/lib.rs:3".to_owned(), "crates/a/src/lib.rs:9".to_owned()];
        assert_eq!(reported(budget, &swapped), [&at_both[..], &[row(2)]].concat(), "swapped");
        let more = [("crates/a/src/lib.rs", "dead_code", &[3, 9][..]), gamma];
        assert_eq!(reported(budget, &more), [row(2)], "more than the row");
        let fewer = "2\ncrates/a/src/lib.rs dead_code 2\nxtask/src/main.rs gamma 1\n";
        assert_eq!(reported(fewer, &exact), [row(2)], "fewer than the row");
        let broken = "2\ncrates/a/src/lib.rs dead_code 1\nxtask/src/main.rs gamma\n\n";
        assert_eq!(reported(broken, &exact[..1]), [row(3), row(4)], "no count, an empty line");
        let zero = "2\ncrates/a/src/lib.rs dead_code 0\n";
        assert_eq!(reported(zero, &[]), [row(2)], "a count of zero is no row");
        let repeated = "2\ncrates/a/src/lib.rs dead_code 1\ncrates/a/src/lib.rs dead_code 2\n";
        assert_eq!(reported(repeated, &exact[..1]), [row(3)], "the first copy is read");
    }

    // Goal: the lockfile's recorded digests must match the files: no lockfile and a current
    // one pass; an edited, a missing and an outside file, and an entry without a digest, fail,
    // each on its own line, also a second entry on a line; a lockfile with no entry in the form
    // read, and `MODULE.bazel` without a lockfile, fail as a whole.
    // Method: digests of `a\n` from `sha256sum`.
    #[test]
    fn bazel_lockfile_digests_match_the_files() {
        let scratch = Scratch::new("bazel-lockfile");
        let lines = |root: &Path| -> Vec<u32> {
            let violations = super::check_bazel_lockfile(root).unwrap();
            assert!(violations.iter().all(|violation| violation.rule == "bazel-lockfile-fresh"));
            violations.iter().map(|violation| violation.line).collect()
        };
        assert_eq!(lines(scratch.root()), Vec::<u32>::new(), "no lockfile, nothing to check");
        let digest = "87428fc522803d31065e7bce3cf03fe475096631e5e07bbd7a0fde60c4cf25c7";
        let lockfile = format!(
            "{{\n  \"FILE:@@//Cargo.toml {digest}\",\n  \"FILE:@@//crates/a/Cargo.toml \
             {digest}\",\n}}\n"
        );
        scratch.write(super::BAZEL_LOCKFILE, &lockfile);
        scratch.write("Cargo.toml", "a\n");
        scratch.write("crates/a/Cargo.toml", "a\n");
        assert_eq!(lines(scratch.root()), Vec::<u32>::new(), "every digest matches");
        scratch.write("crates/a/Cargo.toml", "a # a comment counts\n");
        assert_eq!(lines(scratch.root()), [3], "an edited manifest");
        let broken = format!(
            "\"FILE:@@//missing.toml {digest}\",\n\"FILE:@@//../Cargo.toml {digest}\",\n\
             \"FILE:@@//Cargo.toml\",\n"
        );
        scratch.write(super::BAZEL_LOCKFILE, &broken);
        assert_eq!(lines(scratch.root()), [1, 2, 3], "missing, outside, no digest");
        scratch
            .write(super::BAZEL_LOCKFILE, &format!("{{\n  \"@@//Cargo.toml\": \"{digest}\"\n}}\n"));
        assert_eq!(lines(scratch.root()), [0], "entries in another form check nothing");
        let two = format!(
            "\"FILE:@@//gone.toml {digest}\", \"FILE:@@//Cargo.toml {digest}\", \
             \"FILE:@@//lost.toml {digest}\"\n"
        );
        scratch.write(super::BAZEL_LOCKFILE, &two);
        let message = "every entry on a line is read, and a good one passes";
        assert_eq!(lines(scratch.root()), [1, 1], "{message}");
        let bare = Scratch::new("bazel-lockfile-missing");
        bare.write("MODULE.bazel", "module(name = \"a\")\n");
        assert_eq!(lines(bare.root()), [0], "MODULE.bazel without its lockfile");
    }

    /// Bytes that are not text, among them a tab and no final newline, which `text-bytes`
    /// reports in a file that it reads as text.
    const BINARY_TAIL: &[u8] = b"\x00\t\r\n\xff\x01";

    /// Writes `signature` then [`BINARY_TAIL`] to each of `files` in `scratch`, and returns the
    /// files as tidy's tree walk gives them.
    fn write_binaries(scratch: &Scratch, files: &[&str], signature: &[u8]) -> Vec<PathBuf> {
        let bytes = [signature, BINARY_TAIL].concat();
        for file in files {
            let path = scratch.root().join(file);
            fs::create_dir_all(path.parent().expect("a file has a parent")).unwrap();
            fs::write(&path, &bytes).unwrap();
        }
        files.iter().map(PathBuf::from).collect()
    }

    /// The files of `files` that `file-kind` reports, and those that `text-bytes` reports.
    fn refused(root: &Path, files: &[PathBuf]) -> (BTreeSet<PathBuf>, BTreeSet<PathBuf>) {
        let kind = super::file_kind_violations(root, files).unwrap();
        let bytes = super::text_bytes_violations(root, files).unwrap();
        let paths = |violations: Vec<super::Violation>| -> BTreeSet<PathBuf> {
            violations.into_iter().map(|violation| violation.path).collect()
        };
        (paths(kind), paths(bytes))
    }

    // Goal: under `crates/ndf/tests/fixtures/`, at any depth, a `blocks` file that starts with
    // `NDFBLOCK` and a `data-` file numbered with three digits pass `file-kind` and
    // `text-bytes`, whatever bytes follow.
    #[test]
    fn an_ndf_fixtures_blocks_and_record_files_are_allowed() {
        let scratch = Scratch::new("ndf-fixture-binaries");
        let mut files = write_binaries(
            &scratch,
            &["crates/ndf/tests/fixtures/blocks", "crates/ndf/tests/fixtures/one.ndf/blocks"],
            b"NDFBLOCK",
        );
        let records = [
            "crates/ndf/tests/fixtures/data-000",
            "crates/ndf/tests/fixtures/one.ndf/data-000",
            "crates/ndf/tests/fixtures/one.ndf/data-917",
        ];
        files.extend(write_binaries(&scratch, &records, b""));
        let (kind, bytes) = refused(scratch.root(), &files);
        assert!(kind.is_empty(), "file-kind allows the fixture's files: {kind:?}");
        assert!(bytes.is_empty(), "text-bytes spares the fixture's files: {bytes:?}");
    }

    // Goal: a `.png` under an app's `tests/golden/`, at any depth, that starts with the PNG
    // signature passes `file-kind` and `text-bytes`, and the branding's PNGs still do.
    #[test]
    fn a_golden_png_of_an_app_is_allowed() {
        let scratch = Scratch::new("golden-pngs");
        let pngs = [
            "apps/viewer/tests/golden/profile.png",
            "apps/taskui/tests/golden/board/dark.png",
            "docs/branding/logo.png",
        ];
        let files = write_binaries(&scratch, &pngs, &super::PNG_SIGNATURE);
        let (kind, bytes) = refused(scratch.root(), &files);
        assert!(kind.is_empty(), "file-kind allows the golden PNGs: {kind:?}");
        assert!(bytes.is_empty(), "text-bytes spares the golden PNGs: {bytes:?}");
    }

    // Goal: the allowed names in another directory (a `*` matches one directory, not two, and
    // an allowed directory counts from the root only), names near them, and the allowed files
    // without their signature are all refused by `file-kind` and by `text-bytes`; `file-kind`
    // names `BINARY_FILES` for those without their signature alone.
    #[test]
    fn the_same_names_elsewhere_or_without_their_signature_are_refused() {
        let scratch = Scratch::new("binaries-refused");
        let ndf_elsewhere = [
            "crates/ndf/tests/blocks",
            "crates/ndf/fixtures/blocks",
            "crates/solver/tests/fixtures/blocks",
            "vendor/crates/ndf/tests/fixtures/blocks",
            "blocks",
        ];
        let mut files = write_binaries(&scratch, &ndf_elsewhere, b"NDFBLOCK");
        let records_misnamed = [
            "crates/ndf/tests/data-000",
            "crates/solver/tests/fixtures/data-000",
            "vendor/crates/ndf/tests/fixtures/data-000",
            "crates/ndf/tests/fixtures/data-00",
            "crates/ndf/tests/fixtures/data-0000",
            "crates/ndf/tests/fixtures/data-0a0",
            "crates/ndf/tests/fixtures/data-000.bin",
            "crates/ndf/tests/fixtures/block",
        ];
        files.extend(write_binaries(&scratch, &records_misnamed, b""));
        let png_elsewhere = [
            "apps/viewer/golden/profile.png",
            "apps/tests/golden/profile.png",
            "apps/viewer/extra/tests/golden/profile.png",
            "vendor/apps/viewer/tests/golden/profile.png",
            "vendor/docs/branding/logo.png",
            "apps/viewer/tests/profile.png",
            "crates/ndf/tests/fixtures/profile.png",
            "docs/profile.png",
        ];
        files.extend(write_binaries(&scratch, &png_elsewhere, &super::PNG_SIGNATURE));
        let unsigned = [
            "crates/ndf/tests/fixtures/one.ndf/blocks",
            "apps/viewer/tests/golden/profile.png",
            "docs/branding/logo.png",
        ];
        files.extend(write_binaries(&scratch, &unsigned, b"NDFBLOC"));
        let all: BTreeSet<PathBuf> = files.iter().cloned().collect();
        let (kind, bytes) = refused(scratch.root(), &files);
        assert_eq!(kind, all, "file-kind refuses each of them");
        assert_eq!(bytes, all, "text-bytes reads each of them as text");
        let unsigned_paths: BTreeSet<PathBuf> = unsigned.iter().map(PathBuf::from).collect();
        for violation in super::file_kind_violations(scratch.root(), &files).unwrap() {
            let names_table = violation.message == super::UNSIGNED_BINARY_MESSAGE;
            let path = violation.path.display();
            assert_eq!(
                names_table,
                unsigned_paths.contains(&violation.path),
                "its message: {path}"
            );
        }
    }
}
