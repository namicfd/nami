//! The forms in Rust source that no label lifts (ADR-20261202-1021, points 2 and 6).
//!
//! Each `.rs` file is read as tokens, test code included, so that a macro invocation, a nested
//! `cfg_attr` or an unusual delimiter hides nothing:
//! - the identifier `miri`, raw or not, inside an attribute or a macro invocation, except in the
//!   one allowed skip, `#[cfg_attr(miri, ignore = "reason")]` with exactly that one attribute and a
//!   non-empty reason, directly on a test;
//! - in `crates/`, every other token that contains `miri` in any case, string literals and doc
//!   comments included, so that the plain way to read Miri's environment at run time fails; only
//!   the allowed attribute is exempt. Plain comments are not tokens and are not read;
//! - `include!`, and a `path` attribute, raw or not, bare or inside a `cfg_attr` at any depth.
//!
//! The allowed skip is found on the file's syntax tree, so in a file that the check cannot parse,
//! such as one nested too deep, no skip is exempt, and each finding on `miri` says why.
//!
//! Detecting Miri at run time without such a token is a known limit, left to review
//! (ADR-20261202-1021, point 7).

use std::str::FromStr;

use proc_macro2::{Delimiter, LineColumn, Span, TokenStream, TokenTree};
use syn::visit::{self, Visit};

use super::model::{Source, bracket_contents, is_allowed_skip, is_test};
use super::{Finding, GROUPS_MAX, Lift};
use crate::tidy::nesting;

/// Where the identifier `miri` may stand: the reason the check gives for every other place.
const MIRI_RULE: &str = "the only place `miri` may stand is the one allowed Miri skip, \
                         `#[cfg_attr(miri, ignore = \"reason\")]` directly on a test; no other \
                         predicate may name Miri, and no label lifts this (ADR-20261202-1021, \
                         point 2)";

/// The findings in the Rust source file `path`, relative to the root, whose text is `text`.
pub(crate) fn rust_findings(path: &str, text: &str) -> Vec<Finding> {
    let tokens = match TokenStream::from_str(text) {
        Ok(tokens) => tokens,
        Err(error) => {
            let line = u32::try_from(error.span().start().line).unwrap_or(u32::MAX);
            let message = format!(
                "the check cannot read this file's tokens ({error}), so it cannot vouch that no \
                 form ADR-20261202-1021 forbids is in it; make it lex as Rust"
            );
            return vec![Finding::new(path, line, message, Lift::Never)];
        }
    };
    let source = Source::new(text);
    let (exempt, unparsed) = match nesting::parse_file(text) {
        Ok(file) => (allowed_skips(&source, &file), None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let in_crates = path.starts_with("crates/");
    let scan = Scan { path, in_crates, exempt: &exempt, unparsed: unparsed.as_deref() };
    let found = scan.findings(tokens);
    assert!(found.iter().all(|finding| finding.lift == Lift::Never), "no label lifts these");
    found
}

/// The start and end of every allowed Miri skip in `file`: the attribute
/// `#[cfg_attr(miri, ignore = "reason")]` on a test.
fn allowed_skips(source: &Source<'_>, file: &syn::File) -> Vec<(LineColumn, LineColumn)> {
    let mut finder = SkipFinder { source, found: Vec::new() };
    finder.visit_file(file);
    assert!(finder.found.iter().all(|(start, end)| start <= end), "a span runs forward");
    finder.found
}

/// Collects the spans of the allowed Miri skips, through `syn::visit` under the tooling
/// exception that `tidy::rust_source` states.
struct SkipFinder<'source> {
    /// The file's text.
    source: &'source Source<'source>,
    /// The spans found so far.
    found: Vec<(LineColumn, LineColumn)>,
}

impl<'ast> Visit<'ast> for SkipFinder<'_> {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        if is_test(&bracket_contents(self.source, &node.attrs)) {
            for attribute in node.attrs.iter().filter(|attribute| is_allowed_skip(attribute)) {
                let start = attribute.pound_token.span.start();
                let end = attribute.bracket_token.span.close().end();
                self.found.push((start, end));
            }
        }
        visit::visit_item_fn(self, node);
    }
}

/// One file's scan: its path, whether it lies in `crates/`, and the spans that are exempt.
struct Scan<'scan> {
    /// The file's path, relative to the root.
    path: &'scan str,
    /// True in `crates/`, where every token that names Miri is a finding.
    in_crates: bool,
    /// The spans of the allowed Miri skips.
    exempt: &'scan [(LineColumn, LineColumn)],
    /// Why the check cannot parse the file, if it cannot, which leaves no skip exempt.
    unparsed: Option<&'scan str>,
}

/// Where a token sequence stands.
#[derive(Clone, Copy)]
struct Place {
    /// Inside an attribute's brackets, at any depth.
    in_attribute: bool,
    /// Inside a macro invocation's or definition's group, at any depth.
    in_macro: bool,
}

impl Scan<'_> {
    /// The findings in `tokens`, walked with a work list and no recursion.
    fn findings(&self, tokens: TokenStream) -> Vec<Finding> {
        let mut found = Vec::new();
        let top = Place { in_attribute: false, in_macro: false };
        let mut pending: Vec<(Vec<TokenTree>, Place)> = vec![(tokens.into_iter().collect(), top)];
        for _ in 0..GROUPS_MAX {
            let Some((sequence, place)) = pending.pop() else {
                found.sort_by_key(|finding: &Finding| finding.line);
                return found;
            };
            found.extend(self.sequence_findings(&sequence, place));
            pending.extend(groups(&sequence, place));
        }
        panic!("{GROUPS_MAX} or more token sequences in {}, the file and its groups", self.path);
    }

    /// The findings among the tokens of `sequence`, which stands at `place`, its groups left out.
    fn sequence_findings(&self, sequence: &[TokenTree], place: Place) -> Vec<Finding> {
        let mut found = Vec::new();
        for (index, tree) in sequence.iter().enumerate() {
            match tree {
                TokenTree::Ident(_) => found.extend(self.ident_finding(sequence, index, place)),
                TokenTree::Literal(literal) => {
                    found.extend(self.named_miri(&literal.to_string(), literal.span()));
                }
                TokenTree::Group(_) | TokenTree::Punct(_) => {}
            }
        }
        assert!(found.len() <= sequence.len(), "at most one finding per token");
        found
    }

    /// The finding for the identifier at `index` in `sequence`, which stands at `place`, if any.
    fn ident_finding(&self, sequence: &[TokenTree], index: usize, place: Place) -> Option<Finding> {
        let Some(TokenTree::Ident(ident)) = sequence.get(index) else {
            panic!("the token at {index} is an identifier");
        };
        let text = ident.to_string();
        let name = text.strip_prefix("r#").unwrap_or(&text);
        let span = ident.span();
        let line = line_of(span);
        let then = |character| {
            sequence.get(index + 1).is_some_and(|tree| super::model::is_punct(tree, character))
        };
        if name == "include" && then('!') {
            let message = "`include!` compiles in another file, which this check may not read; \
                           no label lifts this (ADR-20261202-1021, point 6)";
            return Some(Finding::new(self.path, line, message.to_owned(), Lift::Never));
        }
        if name == "path" && place.in_attribute && (index == 0 || then('=')) {
            let message = "a `path` attribute points a module at a file that this check may not \
                           read; no label lifts this (ADR-20261202-1021, point 6)";
            return Some(Finding::new(self.path, line, message.to_owned(), Lift::Never));
        }
        if name == "miri" && (place.in_attribute || place.in_macro) && !self.is_exempt(span) {
            return Some(Finding::new(self.path, line, self.miri_rule(), Lift::Never));
        }
        self.named_miri(name, span)
    }

    /// The finding for a token in `crates/` whose text `text` names Miri in any case, if any.
    fn named_miri(&self, text: &str, span: Span) -> Option<Finding> {
        if !self.in_crates || !text.to_lowercase().contains("miri") || self.is_exempt(span) {
            return None;
        }
        let message = format!(
            "a token in `crates/` names Miri; {}. In `crates/` that holds for string literals \
             and doc comments too, so that nothing reads Miri's environment at run time",
            self.miri_rule()
        );
        Some(Finding::new(self.path, line_of(span), message, Lift::Never))
    }

    /// Where the identifier `miri` may stand, and, in a file that the check cannot parse, that
    /// the allowed skip is exempt only in one that it can.
    fn miri_rule(&self) -> String {
        let Some(error) = self.unparsed else {
            return MIRI_RULE.to_owned();
        };
        assert!(self.exempt.is_empty(), "a file that does not parse has no skip found in it");
        format!(
            "{MIRI_RULE}; the allowed skip is exempt only in a file that the check can parse, and \
             it cannot parse this one ({error})"
        )
    }

    /// True if `span` lies inside an allowed Miri skip.
    fn is_exempt(&self, span: Span) -> bool {
        let start = span.start();
        self.exempt.iter().any(|(from, until)| *from <= start && start <= *until)
    }
}

/// The token sequences inside the groups of `sequence`, which stands at `place`, each with the
/// place where it stands.
fn groups(sequence: &[TokenTree], place: Place) -> Vec<(Vec<TokenTree>, Place)> {
    let mut found = Vec::new();
    for (index, tree) in sequence.iter().enumerate() {
        if let TokenTree::Group(group) = tree {
            let inside = inner(place, sequence, index, group.delimiter());
            found.push((group.stream().into_iter().collect(), inside));
        }
    }
    assert!(found.len() <= sequence.len(), "at most one group per token");
    found
}

/// Where the content of the group at `index` in `sequence`, delimited by `delimiter`, stands,
/// when the sequence stands at `place`.
fn inner(place: Place, sequence: &[TokenTree], index: usize, delimiter: Delimiter) -> Place {
    let before = |back: usize| index.checked_sub(back).and_then(|offset| sequence.get(offset));
    let stands_after =
        |back, character| before(back).is_some_and(|tree| super::model::is_punct(tree, character));
    let is_attribute = delimiter == Delimiter::Bracket
        && (stands_after(1, '#') || (stands_after(1, '!') && stands_after(2, '#')));
    let named = matches!(before(1), Some(TokenTree::Ident(_)));
    let is_macro = stands_after(1, '!') || (named && stands_after(2, '!'));
    Place { in_attribute: place.in_attribute || is_attribute, in_macro: place.in_macro || is_macro }
}

/// The line of `span`, from 1.
fn line_of(span: Span) -> u32 {
    let line = u32::try_from(span.start().line).expect("a file has fewer than 2^32 lines");
    assert!(line > 0, "lines count from 1");
    line
}

#[cfg(test)]
mod tests {
    use super::rust_findings;

    /// The lines of the findings in `text`, read as the file at `path`.
    fn lines_at(path: &str, text: &str) -> Vec<u32> {
        rust_findings(path, text).iter().map(|finding| finding.line).collect()
    }

    // Goal: `miri` inside an attribute or a macro, raw or not, `include!` and a `path`
    // attribute at any depth are found, and the one allowed skip on a test is not.
    #[test]
    fn forbidden_forms_are_found() {
        let allowed = "#[test]\n#[cfg_attr(miri, ignore = \"too slow\")]\nfn a() {}\n";
        assert_eq!(lines_at("xtask/src/a.rs", allowed), [0_u32; 0], "the allowed skip");
        let helper = "#[cfg_attr(miri, ignore = \"too slow\")]\nfn a() {}\n";
        assert_eq!(lines_at("xtask/src/a.rs", helper), [1], "not on a test");
        let empty = "#[test]\n#[cfg_attr(miri, ignore = \"\")]\nfn a() {}\n";
        assert_eq!(lines_at("xtask/src/a.rs", empty), [2], "an empty reason");
        assert_eq!(lines_at("xtask/src/a.rs", "#[cfg(r#miri)]\nfn a() {}\n"), [1], "raw");
        assert_eq!(lines_at("xtask/src/a.rs", "fn a() { m!(x, miri); }\n"), [1], "in a macro");
        assert_eq!(lines_at("xtask/src/a.rs", "fn miri() {}\n"), [0_u32; 0], "plain code");
        assert_eq!(lines_at("xtask/src/a.rs", "include!(\"x.rs\");\n"), [1], "include");
        assert_eq!(lines_at("xtask/src/a.rs", "#[path = \"x.rs\"]\nmod a;\n"), [1], "path");
        let nested = "#[cfg_attr(test, cfg_attr(all(), r#path = \"x.txt\"))]\nmod a;\n";
        assert_eq!(lines_at("xtask/src/a.rs", nested), [1], "a nested path");
        let named = "/// Not under Miri.\nfn a() { let _ = \"MIRI_SYSROOT\"; }\n";
        assert_eq!(lines_at("crates/a/src/a.rs", named), [1, 2], "every token in `crates/`");
        assert_eq!(lines_at("xtask/src/a.rs", named), [0_u32; 0], "only in `crates/`");
        assert_eq!(lines_at("xtask/src/a.rs", "\"unclosed\n"), [1], "a file that does not lex");
    }
}
