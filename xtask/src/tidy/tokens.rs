//! Rules decided on tokens, where the syntax tree does not look.
//!
//! `syn` keeps the arguments of a macro invocation and the inside of an attribute as raw tokens,
//! so a syntax rule sees neither `assert!(libm::sqrt(x) > 0.0)` nor
//! `#[cfg_attr(all(), expect(..))]`. The rules here read those tokens directly. `kernel-shape`,
//! which `rust_source` checks, keeps its readers here: of a macro's tokens, and of an output's
//! type through the file's type aliases, by path. `callbacks-last` reads a parameter's type
//! through the aliases that the same collector finds, test modules included, by its own walk.
//!
//! Token trees nest. Every walk over tokens here uses an explicit work list with a bound and no
//! recursion, because the no-recursion lint also checks `xtask` (ADR-0006). The walks over a
//! whole syntax tree, the `assertion-shape` rule's search for `assert!` and `debug_assert!`
//! invocations and the searches for a file's type aliases and `use` items, go through
//! `syn::visit` under the tooling exception that `rust_source` states: the depth is bounded by
//! the nesting of one file, and the recursion happens inside `syn`. That rule then reads each
//! condition's tokens. `kernel-shape`'s reading of an output's type, and `callbacks-last`'s of a
//! parameter's, step through a type's parts and aliases in bounded loops.
//!
//! The naming rules read macros' tokens here too, and [`Dictation`] gives the parameter names
//! that a trait outside the tree dictates to an `impl` block. [`arrow_arms`] splits a
//! `macro_rules!` definition, or a call such as `select!(a => { .. })`, into its arms, and
//! [`without_metavariables`] rewrites an arm's body as plain Rust, for the rules to parse.
//! [`passed_names`] gives the names that a call of a `macro_rules!` macro passes to the
//! macro's body to declare: it matches the call's tokens against each arm's matcher, in order,
//! and returns the identifiers that the first matching arm binds to a `$name` that its body
//! declares a name with (`fn $name`, `let $name`, `struct $name`, a field `$name: T`, a
//! parameter `$name: T`, a variant, `for $name in`).
//!
//! [`passed_names`] reads tokens flat: a group is its opening delimiter, its tokens and a
//! closing marker, so that every walk is a loop over a slice, without recursion.
//!
//! Known limits of [`passed_names`]: a macro defined in another file, or after the call, or
//! called through a path (`self::m!`), is not read; nor is an arm whose matcher nests a
//! repetition in a repetition, after which no later arm is tried. A fragment other than
//! `ident`, `tt`, `lifetime`, `literal`, `vis` and `block` is read up to the token that the
//! matcher's next literal names, never the `>` of `->`, or to its group's end if a group or another
//! fragment comes next, so a call that matches the arm only otherwise reads nothing. A `ty`, `path`
//! or `pat` reads past that token inside `<` .. `>`, but an `expr` does not: one that holds it in a
//! turbofish or a closure's parameters, such as `|a, b| a + b` before a literal `,`, ends
//! early, and its call reads nothing. A repetition takes every repeat that matches and gives
//! none back, so a repeat of literal tokens before the same literal, `$(a)* a`, matches no
//! call. A fragment binds a name
//! only when it holds one identifier alone, so `mut tmp` for a `$name:pat` binds none. A body
//! declares a name with `$name` only at the sites that [`site_at`] lists; any other, such as a
//! closure parameter, a `match` binding, a larger pattern, a type or lifetime generic
//! parameter or a `use` rename, is not read.
//!
//! `host-program` reads the string literals of a file, and a script among them by its command
//! words ([`host_programs`]). Known limits: it reads Rust only, so a checked-in shell file that
//! a test runs is not read; and it reads only the first command of each script line, so a
//! command after `&&`, `||`, `;` or `|`, in `$(..)` or backquotes, after `if`, `while`, `until` or
//! `!`, or run by `xargs` or `find -exec` is not read, nor a script handed to a shell through a
//! variable or a function.

use std::collections::{BTreeMap, BTreeSet, btree_map};
use std::mem;
use std::ops::RangeInclusive;
use std::path::Path;

use proc_macro2::{
    Delimiter, Group, Ident, Literal, Spacing, Span, TokenStream, TokenTree, token_stream,
};
use syn::parse::{ParseStream, Parser};
use syn::visit::{self, Visit};
use syn::{BinOp, Expr, Lit, UnOp};

use super::Violation;

/// Upper bound on the rounds of these walks, so that each ends. In [`sequences`], one round
/// reads the stream, one each token group in it, and one finds none left. In the
/// `visit_item_use` of [`AliasFinder`] and of [`Dictation`], a round reads one part of a `use`
/// item's tree; in [`unrolled_repetitions`], a token, a repetition or the end of a group.
const TOKEN_GROUPS_MAX: u32 = 4_000_000;

/// Every token sequence in `stream`: the stream itself and the content of every group inside
/// it, at any depth. Tokens that are neighbours in the source are neighbours in one sequence.
#[must_use]
pub(crate) fn sequences(stream: TokenStream) -> Vec<Vec<TokenTree>> {
    sequences_within(stream, TOKEN_GROUPS_MAX)
}

/// [`sequences`], in at most `rounds_max` rounds of its walk. Each round takes one sequence, and
/// one more finds none left and returns, so a stream of `rounds_max` sequences or more panics.
fn sequences_within(stream: TokenStream, rounds_max: u32) -> Vec<Vec<TokenTree>> {
    let mut pending = vec![stream];
    let mut found = Vec::new();
    for _ in 0..rounds_max {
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
    panic!("{rounds_max} or more token sequences in one stream, the stream and its groups");
}

/// The code of one doctest: a code block in a doc comment that rustdoc compiles.
pub(crate) struct Doctest {
    /// The tokens of the code, hidden lines included, with lines counted from 1 in the code.
    pub stream: TokenStream,
    /// The line of the file that holds each line of the code, in order.
    pub lines: Vec<usize>,
}

impl Doctest {
    /// The line of the file that holds line `line` of the doctest's code, counted from 1, as a
    /// span in [`Doctest::stream`] gives it.
    #[must_use]
    pub(crate) fn file_line(&self, line: usize) -> usize {
        assert!(line > 0, "lines count from 1");
        let found = line.checked_sub(1).and_then(|index| self.lines.get(index)).copied();
        let file_line = found.expect("a span of the code lies on one of its lines");
        assert!(file_line > 0, "the file's lines count from 1");
        file_line
    }
}

/// Every doctest in the doc comments of `stream`, at any depth: the code of each code block that
/// rustdoc compiles, with the leading `# ` of each hidden line removed, as rustdoc compiles it.
/// A doc comment is a run of doc attributes in a token sequence, all `#[doc = ".."]` or all
/// `#![doc = ".."]`, with only other attributes between them: that is how the tokenizer writes
/// `///`, `//!`, `/** */` and `/*! */` comments, and rustdoc joins an item's doc attributes in
/// the same way. A doc attribute inside a `cfg_attr` counts too ([`conditional_fragments`]).
/// rustdoc unindents the comment ([`unindented`]) and reads it as Markdown: its code blocks are
/// found as `CommonMark` finds them, in block quotes, list items and footnote definitions too
/// ([`code_blocks`]). A fenced block is compiled when its tags say so ([`compiles_block`]), an
/// indented one always. Code that does not tokenise yields nothing: it does not compile either.
///
/// Known limits. Not read, although rustdoc compiles it: a doc attribute whose value is not a
/// string literal, such as `include_str!(..)`, which only macro expansion reads and tidy's
/// `doc-attribute-value` reports instead. Read,
/// although rustdoc does not compile it: a doc attribute in a `cfg_attr` whose condition fails
/// in doctests, such as `not(doctest)`; and a code block inside an HTML block, which is read as
/// a paragraph. Escapes and entities in a fence's tags are not decoded.
#[must_use]
pub(crate) fn doctests(stream: TokenStream) -> Vec<Doctest> {
    let mut found = Vec::new();
    for sequence in sequences(stream) {
        for comment in doc_comments(&sequence) {
            found.extend(code_blocks(&unindented(&comment)));
        }
    }
    let ordered = found.iter().all(|doctest| doctest.lines.is_sorted());
    assert!(ordered, "the lines of each doctest follow the file");
    found
}

/// The text of one doc attribute ([`doc_comments`]).
struct Fragment {
    /// Who wrote the text.
    kind: DocKind,
    /// The lines of the text, each with the line of the file that holds it.
    lines: Vec<(usize, String)>,
}

/// Who wrote the text of a doc attribute, as rustdoc's `DocFragmentKind` tells them apart:
/// rustdoc unindents the two kinds apart ([`unindented`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocKind {
    /// A doc comment, `///`, `//!`, `/** */` or `/*! */`.
    Sugared,
    /// An attribute written out, `#[doc = ".."]`.
    Raw,
}

/// The doc comments of one token sequence ([`doctests`]), each as the text of its doc
/// attributes ([`doc_fragments`]).
fn doc_comments(sequence: &[TokenTree]) -> Vec<Vec<Fragment>> {
    let mut comments = Vec::new();
    let mut current: Vec<Fragment> = Vec::new();
    // Whether the current comment is an inner one, `//!` or `#![doc = ".."]`.
    let mut current_inner = false;
    let is_hash = |token: Option<&TokenTree>| token.is_some_and(|found| is_punct(found, '#'));
    let (mut earlier, mut previous): (Option<&TokenTree>, Option<&TokenTree>) = (None, None);
    for tree in sequence {
        let inner = is_hash(earlier) && previous.is_some_and(|found| is_punct(found, '!'));
        let attribute = match tree {
            TokenTree::Group(group)
                if group.delimiter() == Delimiter::Bracket && (inner || is_hash(previous)) =>
            {
                Some(group)
            }
            TokenTree::Group(_)
            | TokenTree::Ident(_)
            | TokenTree::Punct(_)
            | TokenTree::Literal(_) => None,
        };
        let fragments = attribute.map_or_else(Vec::new, doc_fragments);
        // An attribute and the `#` and `!` before one keep a comment going; any other token
        // ends it, and so does a doc attribute of the other kind, inner or outer.
        let ends = if fragments.is_empty() {
            attribute.is_none() && !is_punct(tree, '#') && !is_punct(tree, '!')
        } else {
            inner != current_inner
        };
        if ends && !current.is_empty() {
            comments.push(mem::take(&mut current));
        }
        if !fragments.is_empty() {
            current_inner = inner;
            current.extend(fragments);
        }
        earlier = previous.replace(tree);
    }
    if !current.is_empty() {
        comments.push(current);
    }
    assert!(comments.iter().all(|comment| !comment.is_empty()), "a comment has a fragment");
    comments
}

/// The text of the doc attributes in the attribute group `group`: its own, if it is
/// `[doc = ".."]` ([`doc_attribute_lines`]), and those inside it if it is a `cfg_attr`
/// ([`conditional_fragments`]). Empty for any other group.
fn doc_fragments(group: &Group) -> Vec<Fragment> {
    let own = doc_attribute_lines(group);
    let written = own.is_some();
    let fragments: Vec<Fragment> = own.into_iter().chain(conditional_fragments(group)).collect();
    assert!(!written || fragments.len() == 1, "a doc attribute is no `cfg_attr`");
    assert!(fragments.iter().all(|fragment| !fragment.lines.is_empty()), "text has a line");
    fragments
}

/// The text of the `[doc = ".."]` attribute group `group` ([`doc_text`]); `None` for any other
/// group. The tokenizer gives a doc comment's attribute group and its text the comment's span,
/// while the text of an attribute written out starts after `doc = `: so the two spans start
/// together only for a doc comment's text ([`DocKind::Sugared`]).
fn doc_attribute_lines(group: &Group) -> Option<Fragment> {
    let inner: Vec<TokenTree> = group.stream().into_iter().collect();
    let [TokenTree::Ident(name), equals, TokenTree::Literal(literal)] = inner.as_slice() else {
        return None;
    };
    let comment = group.span().start() == literal.span().start();
    let kind = if comment { DocKind::Sugared } else { DocKind::Raw };
    let fragment = doc_text(name, equals, literal, kind)?;
    let (first, last) = (group.span().start().line, group.span().end().line);
    let inside = fragment.lines.iter().all(|(line, _)| (first..=last).contains(line));
    assert!(inside, "the text lies on the attribute's lines");
    assert!(!fragment.lines.is_empty(), "a text has a line");
    Some(fragment)
}

/// The text of the doc attribute `name equals literal`, `doc = ".."`, as a fragment of the kind
/// `kind` ([`Fragment`]); `None` for any other attribute. Each line of the text comes with
/// the line of the file that holds it. A comment's lines, and those of a string that spans as
/// many lines of the file, lie on consecutive lines; when a string's escaped line breaks make
/// more lines than it spans, all of them are given its first line. The column of `*` of a
/// `/** */` or `/*! */` comment is removed as rustc removes it ([`without_star_column`]), and
/// nothing from the text of a `#[doc = ".."]` attribute written out. A line break that ends the
/// text starts no line, as in rustdoc, which splits the text with `str::lines`.
fn doc_text(
    name: &Ident,
    equals: &TokenTree,
    literal: &Literal,
    kind: DocKind,
) -> Option<Fragment> {
    let Lit::Str(text) = Lit::new(literal.clone()) else {
        return None;
    };
    if name != "doc" || !is_punct(equals, '=') {
        return None;
    }
    let (start, end) = (literal.span().start().line, literal.span().end().line);
    assert!(start > 0, "lines count from 1");
    assert!(end >= start, "a literal ends on or after the line it starts on");
    let value = text.value();
    let split: Vec<&str> = value.split('\n').collect();
    // `rustc` strips a column of `*` only from a comment's text of more than one line, which
    // only `/** */` and `/*! */` give.
    let block = kind == DocKind::Sugared && split.len() > 1;
    let parts = if block { without_star_column(split) } else { split };
    let spanned = end.checked_sub(start).and_then(|extra| extra.checked_add(1));
    let consecutive = spanned == Some(parts.len());
    let enumerated = parts.into_iter().enumerate();
    let mut lines: Vec<(usize, String)> = enumerated
        .map(|(index, part)| {
            let line = if consecutive { start + index } else { start };
            (line, part.to_owned())
        })
        .collect();
    if value.ends_with('\n') && lines.len() > 1 {
        lines.truncate(lines.len() - 1);
    }
    Some(Fragment { kind, lines })
}

/// The text of the doc attributes inside the `[cfg_attr(..)]` attribute group `group`, nested
/// `cfg_attr` included, in the order of the file; empty for any other group. Each is read
/// whatever its condition, since it holds in some build: rustdoc compiles the doctests of
/// `#[cfg_attr(doctest, doc = "..")]`. Each is raw ([`DocKind::Raw`]).
fn conditional_fragments(group: &Group) -> Vec<Fragment> {
    let mut pending: Vec<TokenStream> = vec![group.stream()];
    let mut found: Vec<((usize, usize), Fragment)> = Vec::new();
    for _ in 0..TOKEN_GROUPS_MAX {
        let Some(stream) = pending.pop() else {
            found.sort_by_key(|(start, _)| *start);
            let fragments: Vec<Fragment> = found.into_iter().map(|(_, text)| text).collect();
            let (first, last) = (group.span().start().line, group.span().end().line);
            let within = |(line, _): &(usize, String)| (first..=last).contains(line);
            let inside = fragments.iter().all(|fragment| fragment.lines.iter().all(within));
            assert!(inside, "each text lies on the attribute's lines");
            return fragments;
        };
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        let [TokenTree::Ident(name), TokenTree::Group(arguments)] = trees.as_slice() else {
            continue;
        };
        if name != "cfg_attr" || arguments.delimiter() != Delimiter::Parenthesis {
            continue;
        }
        let inside: Vec<TokenTree> = arguments.stream().into_iter().collect();
        // The condition comes first; each attribute after it is a doc attribute, another
        // `cfg_attr`, read in a later round, or neither.
        for attribute in inside.split(|tree| is_punct(tree, ',')).skip(1) {
            if let [TokenTree::Ident(key), equals, TokenTree::Literal(literal)] = attribute {
                let start = literal.span().start();
                let text = doc_text(key, equals, literal, DocKind::Raw);
                found.extend(text.map(|fragment| ((start.line, start.column), fragment)));
            } else {
                pending.push(attribute.iter().cloned().collect());
            }
        }
    }
    panic!("{TOKEN_GROUPS_MAX} or more `cfg_attr` in one attribute");
}

/// The lines `parts` of a block comment's text without the column of `*` that rustc's
/// `beautify_doc_string` removes from a `/** */` or `/*! */` comment ([`star_column`]): each
/// line that starts with the column's prefix loses it, and then its `*` too when the `*` is
/// alone or followed by a space or another `*`. Without such a column, the lines are left as
/// they are.
fn without_star_column(parts: Vec<&str>) -> Vec<&str> {
    let Some(prefix) = star_column(&parts) else {
        return parts;
    };
    let stripped: Vec<&str> = parts
        .iter()
        .map(|part| {
            let rest = part.strip_prefix(prefix).unwrap_or(part);
            let star = rest == "*" || rest.starts_with("* ") || rest.starts_with("**");
            if star { rest.strip_prefix('*').unwrap_or(rest) } else { rest }
        })
        .collect();
    let suffixes = stripped.iter().zip(&parts).all(|(after, before)| before.ends_with(after));
    assert!(suffixes, "each line loses at most a prefix");
    assert!(prefix.chars().all(|found| found == ' ' || found == '\t'), "the prefix is blank");
    stripped
}

/// The spaces and tabs before the column of `*` of a block comment whose lines are `parts`, by
/// the rule of rustc's `get_horizontal_trim`: a first line of `*` alone, or empty, and a last
/// line of `*` alone are dropped; then the first line, unless its first character that is not
/// whitespace is a `*`, and blank lines at both ends. Each line left must pass [`star_on`] at
/// the column that the first one gives. `None` when no line is left or one fails.
fn star_column<'a>(parts: &[&'a str]) -> Option<&'a str> {
    let only_stars = |line: &&str| line.chars().all(|found| found == '*');
    let mut start = usize::from(parts.first().is_some_and(only_stars));
    let mut end = parts.len();
    if parts.last().is_some_and(|line| !line.is_empty() && only_stars(line)) && end > start {
        end -= 1;
    }
    let starred = |line: &&str| line.trim_start().starts_with('*');
    if parts.get(start).is_some_and(|line| !starred(line)) {
        start += 1;
    }
    let blank = |index: usize| parts.get(index).is_some_and(|line| line.trim().is_empty());
    let leading = (start..end).take_while(|index| blank(*index)).count();
    let trailing = (start..end).rev().take_while(|index| blank(*index)).count();
    let lines = parts.get(start + leading..end.saturating_sub(trailing).max(start + leading))?;
    let mut column: Option<usize> = None;
    for line in lines {
        column = Some(star_on(line, column)?);
    }
    let prefix = lines.first().and_then(|line| line.get(..column?))?;
    assert!(column.is_some(), "a column was found on the lines left");
    Some(prefix)
}

/// The column of the `*` on `line`, given `column`, the one of the lines before it, as rustc's
/// `get_horizontal_trim` checks each line: only spaces and tabs may come before the `*`, which
/// must sit at `column` when that is known. A line without a `*` passes, keeping `column`, only
/// when it is blank and exactly one longer than `column`. `None` when the line fails.
fn star_on(line: &str, column: Option<usize>) -> Option<usize> {
    for (index, character) in line.char_indices() {
        let past = column.is_some_and(|star| index > star);
        if past || !matches!(character, '*' | ' ' | '\t') {
            return None;
        }
        if character == '*' {
            return column.is_none_or(|star| star == index).then_some(index);
        }
    }
    assert!(line.trim().is_empty(), "a line without a `*` that passed so far is blank");
    column.filter(|star| *star < line.len())
}

/// The lines of the doc comment `comment` as rustdoc reads them, each with the line of the file
/// that holds it. They are unindented as rustdoc's `unindent_doc_fragments` does: each line that
/// is not blank loses as many leading spaces and tabs, each one counted alike, as the fewest
/// that start such a line. When sugared fragments and raw ones mix ([`DocKind`]), one more is
/// counted for each line of the others, and then taken back from what they lose, so that the
/// space after `///` does not count. Tabs then become spaces to the next column that is a
/// multiple of four ([`expanded`]), as `CommonMark` reads them.
fn unindented(comment: &[Fragment]) -> Vec<(usize, String)> {
    let mixed = comment.windows(2).any(|pair| {
        let [first, second] = pair else { return false };
        first.kind != second.kind
    });
    let added =
        usize::from(mixed && comment.iter().any(|fragment| fragment.kind == DocKind::Sugared));
    let blank = |text: &str| text.chars().all(char::is_whitespace);
    let leading = |text: &str| text.chars().take_while(|found| [' ', '\t'].contains(found)).count();
    let fewest = comment
        .iter()
        .flat_map(|fragment| {
            let extra = if fragment.kind == DocKind::Sugared { 0 } else { added };
            let texts = fragment.lines.iter().map(|(_, text)| text.as_str());
            texts.filter(|text| !blank(text)).map(move |text| leading(text) + extra)
        })
        .min()
        .unwrap_or(0);
    let mut lines = Vec::new();
    for fragment in comment {
        let sugared = fragment.kind == DocKind::Sugared;
        let cut = if sugared || fewest == 0 { fewest } else { fewest - added };
        for (line, text) in &fragment.lines {
            let kept = if blank(text) { Some(text.as_str()) } else { text.get(cut..) };
            lines.push((*line, expanded(kept.expect("a line has the indentation it loses"))));
        }
    }
    let count: usize = comment.iter().map(|fragment| fragment.lines.len()).sum();
    assert_eq!(lines.len(), count, "each line is kept");
    assert!(lines.iter().all(|(line, _)| *line > 0), "lines count from 1");
    lines
}

/// `text` with each tab replaced by the spaces up to the next column that is a multiple of four,
/// as `CommonMark` reads a tab in the structure of its blocks.
fn expanded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0_usize;
    for character in text.chars() {
        if character == '\t' {
            let next = (column + 1).next_multiple_of(4);
            out.push_str(&" ".repeat(next - column));
            column = next;
        } else {
            out.push(character);
            column += 1;
        }
    }
    assert!(!out.contains('\t'), "no tab is left");
    assert_eq!(column, out.chars().count(), "each character is one column");
    out
}

/// The doctests among the code blocks of one doc comment, given as its lines of text with the
/// line of the file that holds each one ([`doctests`], [`unindented`]). The lines are read as
/// `CommonMark` reads them, in the subset that decides where code blocks are ([`Blocks`]),
/// with HTML blocks read as paragraphs, so a code block inside one is read too. A code block
/// that is never closed runs to the end of the container that holds it.
fn code_blocks(comment: &[(usize, String)]) -> Vec<Doctest> {
    let mut blocks = Blocks::new(HtmlBlocks::Paragraphs);
    for (line, text) in comment {
        blocks.read(*line, text);
    }
    blocks.close();
    let found = blocks.found;
    let (first, last) = (comment.first(), comment.last());
    let span = first.zip(last).map(|((start, _), (end, _))| *start..=*end);
    let within = |line: &usize| span.as_ref().is_some_and(|lines| lines.contains(line));
    let inside = found.iter().all(|doctest| doctest.lines.iter().all(within));
    assert!(inside, "each doctest's lines lie within its comment's lines");
    assert!(found.iter().all(|doctest| !doctest.lines.is_empty()), "a doctest has a line");
    found
}

/// The lines of the fenced code blocks of one `///` or `//!` comment, given as the text of each
/// line after its marker with the line of the file that holds it: for each block, the lines
/// from its opening fence to its closing one, both included, whether rustdoc compiles it or
/// not. The comment is unindented and its blocks are found as for [`doctests`], so a fence in
/// a block quote, a list item or a footnote definition counts, but HTML blocks are read too,
/// as raw text: a fence inside one does not count. A fenced block counts only when
/// a fence closes it: one that runs to the end of its container or of the comment does not,
/// and neither does an indented code block.
#[must_use]
pub(crate) fn fenced_code_lines(comment: &[(usize, String)]) -> Vec<RangeInclusive<usize>> {
    let unindented = unindented(&[Fragment { kind: DocKind::Sugared, lines: comment.to_vec() }]);
    let mut blocks = Blocks::new(HtmlBlocks::Raw);
    for (line, text) in &unindented {
        blocks.read(*line, text);
    }
    blocks.close();
    let fenced = blocks.fenced;
    let within = |line: &usize| comment.iter().any(|(held, _)| held == line);
    let inside = fenced.iter().all(|block| within(block.start()) && within(block.end()));
    assert!(inside, "each fenced block's fences are lines of its comment");
    let ordered = fenced.is_sorted_by(|above, below| above.end() < below.start());
    assert!(ordered, "the fenced blocks follow one another and do not overlap");
    fenced
}

/// The blocks of a doc comment open after its lines so far ([`code_blocks`]): the container
/// blocks, outermost first, and the leaf block open in the innermost one. A line continues the
/// containers that it can ([`Container::continued_by`]); if it cannot continue them all, it
/// still continues an open paragraph lazily when it starts no other block, as in `CommonMark`,
/// where any list item counts as one: pulldown-cmark limits the items that interrupt a
/// paragraph only on a line that continues all its containers. Otherwise the containers it does
/// not continue close. Then a code block or an HTML block takes the line,
/// or it opens new containers and a new leaf ([`Blocks::block_start`]). An HTML block is read
/// as [`HtmlBlocks`] says. Tables and link reference definitions are read as paragraphs, and
/// so is a definition `: ..`, as rustdoc reads one when it collects doctests.
struct Blocks<'a> {
    /// How HTML blocks are read.
    html: HtmlBlocks,
    /// The containers open, outermost first.
    containers: Vec<Container>,
    /// The leaf block open in the innermost container.
    leaf: Leaf<'a>,
    /// The doctests of the code blocks closed so far.
    found: Vec<Doctest>,
    /// The line of the file that holds the fence of the open fenced block, if one is open.
    opened: Option<usize>,
    /// The lines of the file from the opening fence to the closing one of each fenced block
    /// that a fence closed so far, compiled or not ([`fenced_code_lines`]).
    fenced: Vec<RangeInclusive<usize>>,
}

/// How [`Blocks`] reads an HTML block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HtmlBlocks {
    /// As `CommonMark` reads it, as raw text up to its end, in which no code block starts
    /// ([`html_start`]), as rustdoc renders it ([`fenced_code_lines`]).
    Raw,
    /// As a paragraph, so a code block inside it is read ([`code_blocks`]): a known limit of
    /// [`doctests`], which reads it although rustdoc does not compile it.
    Paragraphs,
}

impl<'a> Blocks<'a> {
    /// The blocks of a doc comment before its first line: none open, none found. They read
    /// HTML blocks as `html` says ([`HtmlBlocks`]).
    fn new(html: HtmlBlocks) -> Self {
        let blocks = Self {
            html,
            containers: Vec::new(),
            leaf: Leaf::Closed,
            found: Vec::new(),
            opened: None,
            fenced: Vec::new(),
        };
        assert!(blocks.containers.is_empty(), "no container is open");
        assert!(blocks.opened.is_none(), "no fence is open");
        blocks
    }

    /// The block that the line `rest` starts after its open containers when `leaf` is the open
    /// leaf block ([`block_start`]), but no HTML block when the blocks read HTML blocks as
    /// paragraphs ([`HtmlBlocks::Paragraphs`]): then the line starts no block.
    fn block_start<'line>(&self, rest: &'line str, leaf: &Leaf<'_>) -> Option<Start<'line>> {
        let start = block_start(rest, leaf);
        let html = matches!(start, Some(Start::Html { .. }));
        assert!(!html || rest.trim_start().starts_with('<'), "an HTML block starts with `<`");
        start.filter(|_| self.html == HtmlBlocks::Raw || !html)
    }

    /// Reads the line `text`, the line `line` of the file.
    fn read(&mut self, line: usize, text: &'a str) {
        let depth = self.containers.len();
        let mut rest = text;
        let mut continued = 0;
        for container in &self.containers {
            let Some(after) = container.continued_by(rest) else {
                break;
            };
            (rest, continued) = (after, continued + 1);
        }
        if continued < depth {
            let paragraph = matches!(self.leaf, Leaf::Paragraph);
            let blank = rest.trim().is_empty();
            // An HTML block that cannot interrupt a paragraph starts no block here either.
            let starts = self
                .block_start(rest, &Leaf::Closed)
                .is_some_and(|start| !matches!(start, Start::Html { interrupts: false, .. }));
            if paragraph && !blank && !starts {
                return;
            }
            self.containers.truncate(continued);
            self.close();
        }
        // An item whose first line was blank holds content once a line continues it.
        for container in self.containers.iter_mut().take(continued) {
            if let Container::EmptyItem { width } = *container {
                *container = Container::Item { width };
            }
        }
        assert!(self.containers.len() <= depth, "no container opened yet");
        if self.continue_code(line, rest) || self.continue_html(rest) {
            return;
        }
        let (content, start) = self.open_containers(rest);
        self.open_leaf(line, content, start);
    }

    /// True if the open code block takes `rest`, the rest of the line `line` of the file after
    /// its containers, as a line of code or as the fence that closes it. An indented code block
    /// takes a blank line or one indented by four columns, and closes at any other.
    fn continue_code(&mut self, line: usize, rest: &'a str) -> bool {
        let closes = match &self.leaf {
            Leaf::Fence(fence) => indentation(rest) < 4 && fence.closes_at(rest.trim()),
            Leaf::Indented(_) => !rest.trim().is_empty() && indentation(rest) < 4,
            Leaf::Closed | Leaf::Paragraph | Leaf::Html(_) => return false,
        };
        let fenced = matches!(self.leaf, Leaf::Fence(_));
        if closes {
            if fenced {
                let opened = self.opened.take().expect("an open fence has its line");
                // A `#[doc = ".."]` on one line holds both fences on that line.
                assert!(opened <= line, "a fence closes no line above its opening one");
                self.fenced.push(opened..=line);
            }
            self.close();
            return fenced;
        }
        match &mut self.leaf {
            Leaf::Fence(OpenFence { code, .. }) | Leaf::Indented(code) => {
                let follows = code.last().is_none_or(|(previous, _)| *previous <= line);
                assert!(follows, "the code's lines follow the file");
                code.push((line, shown_line(rest)));
            }
            Leaf::Closed | Leaf::Paragraph | Leaf::Html(_) => unreachable!("a code block is open"),
        }
        true
    }

    /// True if the open HTML block takes `rest`, the rest of a line after its containers, as
    /// raw text. A block that a blank line ends ([`HtmlEnd::Blank`]) closes at one and leaves
    /// it to the other blocks; one that a text ends takes the line that holds it, and closes.
    fn continue_html(&mut self, rest: &str) -> bool {
        let Leaf::Html(end) = self.leaf else {
            return false;
        };
        let ends = match end {
            HtmlEnd::Blank => rest.trim().is_empty(),
            HtmlEnd::Holds(text) => rest.contains(text),
        };
        if ends {
            self.close();
        }
        assert!(!ends || matches!(self.leaf, Leaf::Closed), "an HTML block that ends closes");
        !ends || end != HtmlEnd::Blank
    }

    /// Opens each container that starts `rest`, one inside the other, and returns the rest of
    /// the line after their markers, with the leaf block that starts it, if any.
    fn open_containers(&mut self, text: &'a str) -> (&'a str, Option<Start<'a>>) {
        let mut rest = text;
        for _ in 0..=text.len() {
            match self.block_start(rest, &self.leaf) {
                Some(Start::Container(container, after)) => {
                    assert!(after.len() < rest.len(), "a container's marker is read");
                    self.close();
                    self.containers.push(container);
                    rest = after;
                }
                start => return (rest, start),
            }
        }
        panic!("each container reads at least one character of its line");
    }

    /// Opens the leaf block that `rest`, the rest of the line `line` of the file after its
    /// containers, starts or continues: `start`, the leaf that [`block_start`] finds there, if
    /// any; else an indented code block, unless a paragraph is open, which takes the line, or
    /// no block if the line is blank; else a paragraph, which a line of `=` or `-` alone ends, as
    /// heading's underline.
    fn open_leaf(&mut self, line: usize, rest: &'a str, start: Option<Start<'a>>) {
        let paragraph = matches!(self.leaf, Leaf::Paragraph);
        let trimmed = rest.trim();
        let underline = ['=', '-']
            .iter()
            .any(|mark| !trimmed.is_empty() && trimmed.chars().all(|found| found == *mark));
        let leaf = match start {
            Some(Start::Fence(fence)) => Leaf::Fence(fence),
            Some(Start::Line) => Leaf::Closed,
            // An HTML block whose end its first line holds is that line alone.
            Some(Start::Html { end: HtmlEnd::Holds(text), .. }) if rest.contains(text) => {
                Leaf::Closed
            }
            Some(Start::Html { end, .. }) => Leaf::Html(end),
            Some(Start::Container(..)) => unreachable!("the containers are open"),
            None if trimmed.is_empty() => Leaf::Closed,
            None if indentation(rest) >= 4 && !paragraph => {
                Leaf::Indented(vec![(line, shown_line(rest))])
            }
            None if paragraph && underline && indentation(rest) < 4 => Leaf::Closed,
            None => Leaf::Paragraph,
        };
        if !matches!(leaf, Leaf::Paragraph) {
            self.close();
        }
        if matches!(leaf, Leaf::Fence(_)) {
            self.opened = Some(line);
        }
        self.leaf = leaf;
        assert!(!trimmed.is_empty() || matches!(self.leaf, Leaf::Closed), "a blank line ends");
    }

    /// Closes the open leaf block, and keeps its code if it is a code block that rustdoc
    /// compiles and that tokenises.
    fn close(&mut self) {
        let before = self.found.len();
        match mem::replace(&mut self.leaf, Leaf::Closed) {
            Leaf::Fence(fence) if fence.compiled => self.found.extend(tokenised(&fence.code)),
            Leaf::Indented(code) => self.found.extend(tokenised(&code)),
            Leaf::Fence(_) | Leaf::Paragraph | Leaf::Closed | Leaf::Html(_) => {}
        }
        self.opened = None;
        assert!(self.found.len() <= before + 1, "a block is at most one doctest");
        assert!(matches!(self.leaf, Leaf::Closed), "the leaf is closed");
    }
}

/// A container block of `CommonMark` in a doc comment ([`Blocks`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Container {
    /// A block quote, `> ..`.
    Quote,
    /// A list item, `- ..` or `1. ..`, whose content starts `width` columns in.
    Item {
        /// The columns of the item's indentation, its marker and the spaces after it, before
        /// the content.
        width: usize,
    },
    /// A list item whose first line holds only its marker, `-` or `1.`, until a line continues
    /// it. As in `CommonMark`, a blank line ends it, since an item starts with one blank line at
    /// most.
    EmptyItem {
        /// The columns of the item's indentation, its marker and the one space after it,
        /// before the content.
        width: usize,
    },
    /// A footnote definition, `[^label]: ..`.
    Footnote,
}

impl Container {
    /// The rest of `rest` after the container's mark, if the line `rest` continues it: a block
    /// quote's `>` ([`quote_marker`]); or the columns of a list item's width, or four for a
    /// footnote definition, as pulldown-cmark reads one, when `rest` is indented by as many or
    /// blank. A blank line does not continue an item whose first line was blank.
    fn continued_by(self, rest: &str) -> Option<&str> {
        let blank = rest.trim().is_empty();
        let width = match self {
            Self::Quote => return quote_marker(rest),
            Self::EmptyItem { .. } if blank => return None,
            Self::Item { width } | Self::EmptyItem { width } => width,
            Self::Footnote => 4,
        };
        assert!(width > 0, "a container has a width");
        if blank {
            return Some("");
        }
        let after = (indentation(rest) >= width).then(|| rest.get(width..)).flatten();
        assert!(after.is_none_or(|text| rest.ends_with(text)), "a prefix is removed");
        after
    }
}

/// The leaf block open in the innermost container of a doc comment ([`Blocks`]).
enum Leaf<'a> {
    /// No leaf block, or one that no line continues, such as a heading.
    Closed,
    /// A paragraph, which a line may continue lazily ([`Blocks::read`]).
    Paragraph,
    /// A fenced code block.
    Fence(OpenFence<'a>),
    /// An indented code block, with each line of code so far, as rustdoc compiles it, and the
    /// line of the file that holds it.
    Indented(Vec<(usize, &'a str)>),
    /// An HTML block, raw text up to its end ([`html_start`]).
    Html(HtmlEnd),
}

/// What ends an HTML block ([`html_start`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HtmlEnd {
    /// The line that holds this text, which is part of the block.
    Holds(&'static str),
    /// A blank line, which is not.
    Blank,
}

/// A block that starts a line ([`block_start`]).
enum Start<'a> {
    /// A container, and the rest of the line after its marker.
    Container(Container, &'a str),
    /// A fence that opens a fenced code block ([`opening_fence`]).
    Fence(OpenFence<'a>),
    /// A leaf block of one line: a heading or a thematic break.
    Line,
    /// An HTML block ([`html_start`]).
    Html {
        /// What ends it.
        end: HtmlEnd,
        /// Whether it may interrupt a paragraph.
        interrupts: bool,
    },
}

/// The block that the line `rest` starts after its open containers, if any, when `leaf` is the
/// open leaf block: a block quote, a thematic break, a heading, a fence, an HTML block
/// ([`html_start`]), a footnote definition or a list item, indented by three columns at most.
/// An indented line or a blank one starts none of them.
fn block_start<'a>(rest: &'a str, leaf: &Leaf<'_>) -> Option<Start<'a>> {
    let trimmed = rest.trim_start_matches(' ');
    if indentation(rest) >= 4 || trimmed.trim().is_empty() {
        return None;
    }
    if let Some(after) = quote_marker(rest) {
        return Some(Start::Container(Container::Quote, after));
    }
    if is_thematic_break(trimmed) || is_heading(trimmed) {
        return Some(Start::Line);
    }
    if let Some(fence) = opening_fence(trimmed.trim_end()) {
        return Some(Start::Fence(fence));
    }
    if let Some((end, interrupts)) = html_start(trimmed) {
        let paragraph = matches!(leaf, Leaf::Paragraph);
        return (interrupts || !paragraph).then_some(Start::Html { end, interrupts });
    }
    if let Some(after) = footnote_content(trimmed) {
        return Some(Start::Container(Container::Footnote, after));
    }
    let item = list_item(rest, leaf);
    assert!(rest.ends_with(trimmed), "only spaces are trimmed");
    item.map(|(width, after)| {
        let empty = after.trim().is_empty();
        let container =
            if empty { Container::EmptyItem { width } } else { Container::Item { width } };
        Start::Container(container, after)
    })
}

/// The tags whose HTML block runs to the line that closes the tag, with that closing tag, as
/// pulldown-cmark 0.13 reads them (`get_html_end_tag` in its `firstpass.rs`).
const HTML_RAW_TAGS: [(&str, &str); 4] = [
    ("pre", "</pre>"),
    ("style", "</style>"),
    ("script", "</script>"),
    ("textarea", "</textarea>"),
];

/// The starts of the other HTML blocks that run to a line holding their end, with that end,
/// as pulldown-cmark 0.13 reads them (`get_html_end_tag`): a comment, a processing
/// instruction and a `CDATA` section. A declaration, `<!` and a letter, ends at `>`.
const HTML_MARKUP_STARTS: [(&str, &str); 3] = [("<!--", "-->"), ("<?", "?>"), ("<![CDATA[", "]]>")];

/// The tags that start an HTML block which a blank line ends, as pulldown-cmark 0.13 lists
/// them (`HTML_TAGS` in its `scanners.rs`).
const HTML_BLOCK_TAGS: [&str; 62] = [
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// The white space that may separate the parts of an HTML tag on one line.
const HTML_SPACE: [char; 4] = [' ', '\t', '\u{b}', '\u{c}'];

/// The HTML block that the line `trimmed`, without its indentation, starts, if any: what ends
/// it, and whether it may interrupt a paragraph. These are `CommonMark`'s seven kinds, as
/// pulldown-cmark 0.13 reads them. A tag of [`HTML_RAW_TAGS`], or one of
/// [`HTML_MARKUP_STARTS`], or a declaration, ends at a line holding its end, matched in its
/// case. A tag of [`HTML_BLOCK_TAGS`], opening or closing, in any case, and then white space,
/// `>`, `/>` or the end of the line, ends at a blank line. So does any other whole tag alone on
/// its line ([`html_tag_end`]), but that one does not interrupt a paragraph.
fn html_start(trimmed: &str) -> Option<(HtmlEnd, bool)> {
    let after = trimmed.strip_prefix('<')?;
    for (tag, end) in HTML_RAW_TAGS {
        let named = after.get(..tag.len()).is_some_and(|name| name.eq_ignore_ascii_case(tag));
        let following = after.get(tag.len()..).filter(|_| named).map(|rest| rest.chars().next());
        if following.is_some_and(|next| {
            next.is_none_or(|found| found.is_ascii_whitespace() || found == '>')
        }) {
            return Some((HtmlEnd::Holds(end), true));
        }
    }
    let markup = HTML_MARKUP_STARTS.iter().find(|(start, _)| trimmed.starts_with(start));
    if let Some((_, end)) = markup {
        return Some((HtmlEnd::Holds(end), true));
    }
    let declaration = after.strip_prefix('!').and_then(|rest| rest.chars().next());
    if declaration.is_some_and(|first| first.is_ascii_alphabetic()) {
        return Some((HtmlEnd::Holds(">"), true));
    }
    let tag = after.strip_prefix('/').unwrap_or(after);
    let rest = tag.trim_start_matches(|found: char| found.is_ascii_alphanumeric());
    let name = tag.strip_suffix(rest).unwrap_or("");
    let block_tag = HTML_BLOCK_TAGS.iter().any(|known| known.eq_ignore_ascii_case(name));
    let name_ends = rest.is_empty() || rest.starts_with([' ', '\t', '>']) || rest.starts_with("/>");
    if block_tag && name_ends {
        return Some((HtmlEnd::Blank, true));
    }
    let tag_end = html_tag_end(after);
    let alone =
        tag_end.is_some_and(|after_tag| after_tag.trim_start_matches(HTML_SPACE).is_empty());
    assert!(trimmed.starts_with('<'), "an HTML block starts with `<`");
    alone.then_some((HtmlEnd::Blank, false))
}

/// The rest of the line after the whole HTML tag whose text after its `<` starts `text`, if
/// one does, as pulldown-cmark 0.13 reads one on a line (`scan_html_block_inner`): a closing
/// tag `</name>`, or an opening tag `<name>` with attributes, each after white space, and an
/// optional `/` before its `>`. A name is an ASCII letter, then letters, digits and `-`.
fn html_tag_end(text: &str) -> Option<&str> {
    let closing = text.strip_prefix('/');
    let tag = closing.unwrap_or(text);
    if !tag.starts_with(|first: char| first.is_ascii_alphabetic()) {
        return None;
    }
    let mut rest =
        tag.trim_start_matches(|found: char| found.is_ascii_alphanumeric() || found == '-');
    if closing.is_none() {
        rest = html_attributes_end(rest)?;
    }
    let spaced = rest.trim_start_matches(HTML_SPACE);
    let slashed =
        if closing.is_none() { spaced.strip_prefix('/').unwrap_or(spaced) } else { spaced };
    let end = slashed.strip_prefix('>');
    assert!(end.is_none_or(|after| text.ends_with(after)), "the tag is a prefix of the text");
    end
}

/// The rest of an opening HTML tag after its attributes, which `text` starts after the tag's
/// name ([`html_tag_end`]): at the `/` or `>` that follows them, past any white space. Each
/// attribute needs white space before it. `None` if the attributes do not end so on the line.
fn html_attributes_end(text: &str) -> Option<&str> {
    let mut rest = text;
    for _ in 0..=text.len() {
        let spaced = rest.trim_start_matches(HTML_SPACE);
        if spaced.starts_with(['/', '>']) {
            return Some(spaced);
        }
        if spaced.len() == rest.len() {
            return None;
        }
        rest = html_attribute_end(spaced)?;
        assert!(rest.len() < spaced.len(), "an attribute reads at least its name");
    }
    panic!("each attribute reads at least one character of the line");
}

/// The rest of the line after the HTML attribute that starts `text`, as pulldown-cmark 0.13
/// reads one (`scan_attribute`): a name, a letter, `_` or `:` and then also digits, `.` and
/// `-`; and optionally `=` and a value, quoted with `"` or `'`, or unquoted, which holds no
/// space, quote, `=`, `<`, `>` or backtick. White space may surround the `=`.
fn html_attribute_end(text: &str) -> Option<&str> {
    let first = text
        .chars()
        .next()
        .filter(|found| found.is_ascii_alphabetic() || ['_', ':'].contains(found))?;
    let named = text.get(first.len_utf8()..)?.trim_start_matches(|found: char| {
        found.is_ascii_alphanumeric() || ['_', '.', ':', '-'].contains(&found)
    });
    let Some(assigned) = named.trim_start_matches(HTML_SPACE).strip_prefix('=') else {
        return Some(named);
    };
    let value = assigned.trim_start_matches(HTML_SPACE);
    let unquoted = |found: char| !['\'', '"', ' ', '=', '>', '<', '`'].contains(&found);
    let end = match value.chars().next()? {
        quote @ ('"' | '\'') => value.get(1..)?.split_once(quote).map(|(_, after)| after),
        ' ' | '=' | '>' | '<' | '`' => None,
        _ => Some(value.trim_start_matches(unquoted)),
    };
    assert!(end.is_none_or(|after| after.len() < text.len()), "the attribute is read");
    end
}

/// The columns of the spaces that start `text`.
fn indentation(text: &str) -> usize {
    let columns = text.len() - text.trim_start_matches(' ').len();
    let ends = text.get(columns..).is_some_and(|after| !after.starts_with(' '));
    assert!(ends, "the indentation ends before a character that is no space");
    columns
}

/// The rest of `rest` after a block quote's marker: up to three spaces, a `>`, and a space
/// after it if there is one. `None` without that marker.
fn quote_marker(rest: &str) -> Option<&str> {
    let trimmed = rest.trim_start_matches(' ');
    let after = trimmed.strip_prefix('>').filter(|_| indentation(rest) < 4)?;
    let content = after.strip_prefix(' ').unwrap_or(after);
    assert!(content.len() < rest.len(), "the marker is removed");
    Some(content)
}

/// True if the line `trimmed`, without its indentation, is a thematic break: three or more `-`,
/// `*` or `_`, all the same, with only spaces between them.
fn is_thematic_break(trimmed: &str) -> bool {
    let Some(mark) = trimmed.chars().next().filter(|first| ['-', '*', '_'].contains(first)) else {
        return false;
    };
    let marks = trimmed.chars().filter(|found| *found == mark).count();
    let spaces = trimmed.chars().filter(|found| *found == ' ').count();
    let only = marks + spaces == trimmed.chars().count();
    let alone = trimmed.chars().all(|found| found == mark || found == ' ');
    assert_eq!(only, alone, "a break holds its marks and spaces alone");
    marks >= 3 && only
}

/// True if the line `trimmed`, without its indentation, is an ATX heading: one to six `#`,
/// then a space or the end of the line.
fn is_heading(trimmed: &str) -> bool {
    let marks = trimmed.chars().take_while(|found| *found == '#').count();
    let after = trimmed.get(marks..).unwrap_or("");
    assert!(marks <= trimmed.len(), "the marks lie in the line");
    (1..=6).contains(&marks) && (after.is_empty() || after.starts_with(' '))
}

/// The content of a footnote definition that the line `trimmed`, without its indentation,
/// starts: the text after `[^label]:` and the spaces after it, for a label that is not empty.
fn footnote_content(trimmed: &str) -> Option<&str> {
    let (label, after) = trimmed.strip_prefix("[^")?.split_once("]:")?;
    if label.is_empty() || label.contains(']') {
        return None;
    }
    let content = after.trim_start_matches(' ');
    assert!(trimmed.ends_with(content), "the content ends the line");
    Some(content)
}

/// The width of the list item that the line `rest` starts, and the rest of the line after its
/// marker and the spaces that follow it, when `leaf` is the open leaf block. A
/// marker is a `-`, `*` or `+`, or one to nine digits and a `.` or `)`, after up to three
/// spaces and before a space or the end of the line. The width runs to the content: past one
/// space if none or more than four follow the marker, else past them all. While a paragraph is
/// open, only an item that holds text and is unordered or numbered 1 starts; [`Blocks::read`]
/// passes no paragraph for a line that does not continue all its containers, where any item
/// starts.
fn list_item<'a>(rest: &'a str, leaf: &Leaf<'_>) -> Option<(usize, &'a str)> {
    let trimmed = rest.trim_start_matches(' ');
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    let number = trimmed.get(..digits).and_then(|text| text.parse::<u32>().ok());
    let marker = if trimmed.starts_with(['-', '*', '+']) {
        1
    } else if (1..=9).contains(&digits) && trimmed.get(digits..)?.starts_with(['.', ')']) {
        digits + 1
    } else {
        return None;
    };
    let after = trimmed.get(marker..)?;
    let content = after.trim_start_matches(' ');
    let spaces = after.len() - content.len();
    if spaces == 0 && !content.is_empty() {
        return None;
    }
    if matches!(leaf, Leaf::Paragraph)
        && (content.is_empty() || number.is_some_and(|start| start != 1))
    {
        return None;
    }
    let gap = if content.is_empty() || spaces > 4 { 1 } else { spaces };
    let width = indentation(rest) + marker + gap;
    let inside = rest.get(width..).unwrap_or("");
    assert!(width > marker, "the width passes the marker");
    assert!(rest.ends_with(inside), "the item's content ends the line");
    Some((width, inside))
}

/// A fence in a doc comment whose block has not closed yet, and the code read in it so far.
struct OpenFence<'a> {
    /// The fence's character, a backtick or a tilde.
    mark: char,
    /// How many of them open the fence; a closing fence has at least as many.
    length: usize,
    /// Whether rustdoc compiles the block ([`compiles_block`]).
    compiled: bool,
    /// Each line of code so far, as rustdoc compiles it, with the line of the file that holds it.
    code: Vec<(usize, &'a str)>,
}

impl OpenFence<'_> {
    /// True if the trimmed line `trimmed` closes the fence: its character alone, at least as
    /// many times as the opening fence.
    fn closes_at(&self, trimmed: &str) -> bool {
        assert!(self.length >= 3, "a fence has three marks or more");
        assert!(self.mark == '`' || self.mark == '~', "a fence is backticks or tildes");
        trimmed.len() >= self.length && trimmed.chars().all(|character| character == self.mark)
    }
}

/// The fence that the trimmed line `trimmed` opens, if any: three or more backticks or tildes,
/// then the tags, which decide whether rustdoc compiles the block ([`fence_tags`],
/// [`compiles_block`]). As in `CommonMark`, a run of backticks followed by text that holds
/// another backtick opens no fence: it starts inline code.
fn opening_fence<'a>(trimmed: &str) -> Option<OpenFence<'a>> {
    let mark = trimmed.chars().next().filter(|first| *first == '`' || *first == '~')?;
    let tags = trimmed.trim_start_matches(mark);
    let length = trimmed.len().checked_sub(tags.len()).expect("the tags end the line");
    if length < 3 || (mark == '`' && tags.contains('`')) {
        return None;
    }
    assert!(length < trimmed.len() || tags.is_empty(), "the tags follow the fence");
    let compiled = fence_tags(tags).is_some_and(|found| compiles_block(&found));
    Some(OpenFence { mark, length, compiled, code: Vec::new() })
}

/// The tags `rust<edition>` for each edition that rustdoc parses, `future` included. rustdoc warns
/// that each is an unknown attribute but still compiles the block, as if the tag were absent.
const EDITION_TAGS: [&str; 5] = ["rust2015", "rust2018", "rust2021", "rust2024", "rustfuture"];

/// The tags of a fence whose text after its marks is `text`, as rustdoc's `TagIterator` reads
/// them; `None` when it reports an error, after which rustdoc compiles no block. Tags are
/// separated by commas, spaces and tabs. A tag is a word that starts with an ASCII letter or
/// digit, `_`, `-` or `:` ([`starts_tag`], [`continues_tag`]), or the text of a `".."` string;
/// a comment `(..)` runs to the first `)`, and an attribute block `{..}` holds attributes and is
/// skipped ([`attribute_block_end`]). A word directly before a `{` is dropped, as rustdoc drops
/// it. Any other character is an error, and so is a word or a string directly before one that
/// is not a separator, `(` or `{`, and a comment, block or string never closed.
fn fence_tags(text: &str) -> Option<Vec<&str>> {
    let mut tags = Vec::new();
    let mut rest = text;
    for _ in 0..=text.len() {
        let Some(first) = rest.chars().next() else {
            assert!(tags.iter().all(|tag| text.contains(tag)), "each tag is in the text");
            return Some(tags);
        };
        rest = if is_separator(first) {
            rest.get(1..)?
        } else if first == '(' {
            rest.split_once(')')?.1
        } else if first == '{' {
            attribute_block_end(rest.get(1..)?)?
        } else if first == '"' {
            let (tag, after) = rest.get(1..)?.split_once('"')?;
            let next = after.chars().next();
            if !next.is_none_or(|found| is_separator(found) || found == '(' || found == '{') {
                return None;
            }
            tags.push(tag);
            after
        } else if starts_tag(first) {
            let end = rest.find(|found| !continues_tag(found)).unwrap_or(rest.len());
            let (tag, after) = rest.split_at_checked(end)?;
            match after.chars().next() {
                None | Some(' ' | ',' | '\t' | '(') => tags.push(tag),
                Some('{') => {}
                Some(_) => return None,
            }
            after
        } else {
            return None;
        };
    }
    panic!("each round of `fence_tags` reads at least one character");
}

/// True if `character` separates the tags of a fence: a comma, a space or a tab.
fn is_separator(character: char) -> bool {
    matches!(character, ',' | ' ' | '\t')
}

/// True if `character` may start a tag or an attribute's key in a fence's tags ([`fence_tags`]):
/// an ASCII letter or digit, `_`, `-` or `:`.
fn starts_tag(character: char) -> bool {
    character.is_ascii_alphanumeric() || "_-:".contains(character)
}

/// True if `character` may continue a tag, a class or an attribute's key or value in a fence's
/// tags ([`fence_tags`]): one that may start a tag, or one of `.!#$%&*+/;<>?@^|~`.
fn continues_tag(character: char) -> bool {
    starts_tag(character) || ".!#$%&*+/;<>?@^|~".contains(character)
}

/// The rest of a fence's tags after the attribute block whose text after its `{` is `block`, as
/// rustdoc reads it ([`fence_tags`]); `None` when it reports an error. The block holds, apart
/// from separators, classes `.name` and attributes `key=value`, whose key and value are a word
/// or a string ([`key_value_end`]), each directly before a separator, a `(` or the `}` that
/// closes the block. A `(` inside the block is an error.
fn attribute_block_end(block: &str) -> Option<&str> {
    let mut rest = block;
    for _ in 0..=block.len() {
        let first = rest.chars().next()?;
        rest = if is_separator(first) {
            rest.get(1..)?
        } else if first == '}' {
            let after = rest.get(1..)?;
            assert!(after.len() < block.len(), "the block is read");
            return Some(after);
        } else if first == '.' {
            let class = rest.get(1..)?;
            let end = class.find(|found| !continues_tag(found)).unwrap_or(class.len());
            let after = class.get(end..).filter(|_| end > 0)?;
            ends_attribute(after)?
        } else if first == '"' || starts_tag(first) {
            key_value_end(rest)?
        } else {
            return None;
        };
    }
    panic!("each round of `attribute_block_end` reads at least one character");
}

/// The rest of an attribute block after the attribute `key=value` that starts `text`
/// ([`attribute_block_end`]); `None` when rustdoc reports an error: an empty key or value, a
/// key not directly before `=`, or a value that is neither a string nor a word.
fn key_value_end(text: &str) -> Option<&str> {
    let (key, rest) = attribute_word(text)?;
    let value_text = rest.strip_prefix('=').filter(|_| !key.is_empty())?;
    let first = value_text.chars().next()?;
    if first != '"' && !continues_tag(first) {
        return None;
    }
    let (value, after) = attribute_word(value_text)?;
    assert!(after.len() < text.len(), "the attribute is read");
    if value.is_empty() {
        return None;
    }
    ends_attribute(after)
}

/// The word or the text of the string that starts `text`, and the rest of `text` after it;
/// `None` for a string never closed.
fn attribute_word(text: &str) -> Option<(&str, &str)> {
    if let Some(quoted) = text.strip_prefix('"') {
        return quoted.split_once('"');
    }
    let end = text.find(|found| !continues_tag(found)).unwrap_or(text.len());
    let (word, after) = text.split_at_checked(end)?;
    assert!(word.chars().all(continues_tag), "a word is made of tag characters");
    Some((word, after))
}

/// `after`, the rest of an attribute block after a class or an attribute, if it starts with a
/// separator, a `(` or a `}`, or is empty, as rustdoc's `check_after_token` allows.
fn ends_attribute(after: &str) -> Option<&str> {
    let next = after.chars().next();
    let allowed = next.is_none_or(|found| is_separator(found) || found == '(' || found == '}');
    allowed.then_some(after)
}

/// True if rustdoc compiles a fenced block whose tags are `tags` ([`fence_tags`]). This is the
/// rule of rustdoc's `LangString::parse` on the stable toolchain, where an error code such as
/// `E0277` is an unknown tag. A block is Rust unless it has `custom`, or it has an unknown tag
/// and the mark of a Rust tag is unset after its last tag. `rust` sets the mark;
/// `compile_fail`, `test_harness` and `standalone_crate` set it unless an unknown tag came
/// before them, and keep it if it was set; `should_panic`, `no_run`, `ignore` and
/// `ignore-<target>` set it if no unknown tag came before them and unset it otherwise, so
/// `rust,foo,no_run` is not Rust; `edition<year>`, and `rust<edition>` ([`EDITION_TAGS`]), of
/// which rustdoc only warns, change nothing. A Rust block is compiled unless it has `ignore`
/// and no `ignore-<target>`, which overrides it.
fn compiles_block(tags: &[&str]) -> bool {
    let (mut seen_rust, mut seen_other, mut seen_custom) = (false, false, false);
    let (mut ignored, mut ignored_on_targets) = (false, false);
    for tag in tags {
        match *tag {
            "rust" => seen_rust = true,
            "custom" => seen_custom = true,
            "compile_fail" | "test_harness" | "standalone_crate" => {
                seen_rust = !seen_other || seen_rust;
            }
            "should_panic" | "no_run" => seen_rust = !seen_other,
            "ignore" => (ignored, seen_rust) = (true, !seen_other),
            _ if tag.starts_with("ignore-") => {
                (ignored_on_targets, seen_rust) = (true, !seen_other);
            }
            _ if tag.starts_with("edition") || EDITION_TAGS.contains(tag) => {}
            _ => seen_other = true,
        }
    }
    let rust = !seen_custom && (!seen_other || seen_rust);
    assert!(rust || seen_custom || seen_other, "a block without unknown tags is Rust");
    rust && (!ignored || ignored_on_targets)
}

/// The line `text` of a doctest as rustdoc compiles it: a hidden line, `#` alone or `#` and a
/// space before the code, without that mark, and `##` as `#`.
fn shown_line(text: &str) -> &str {
    let trimmed = text.trim_start();
    if trimmed == "#" {
        return "";
    }
    let shown = if trimmed.starts_with("##") {
        trimmed.strip_prefix('#')
    } else {
        trimmed.strip_prefix("# ")
    };
    let line = shown.unwrap_or(text);
    assert!(line.len() <= text.len(), "the shown line is part of the line");
    line
}

/// The doctest whose code is `code`, each line with the line of the file that holds it, if the
/// code tokenises.
fn tokenised(code: &[(usize, &str)]) -> Option<Doctest> {
    let text: Vec<&str> = code.iter().map(|(_, line)| *line).collect();
    let lines: Vec<usize> = code.iter().map(|(line, _)| *line).collect();
    assert!(lines.is_sorted(), "the code's lines follow the file");
    let stream = text.join("\n").parse::<TokenStream>().ok()?;
    (!lines.is_empty()).then_some(Doctest { stream, lines })
}

/// What the ban and literal rules look for in the tokens of a macro invocation.
pub(crate) struct Findings<'a> {
    /// Identifiers that start a path: `libm` in `libm::sqrt` or `::libm::sqrt`, but not in
    /// `kernels::libm::sqrt`.
    pub path_starts: Vec<&'a Ident>,
    /// Names of macros that are invoked: `debug_assert` in `debug_assert!(..)`.
    pub macro_calls: Vec<&'a Ident>,
    /// Every literal, of any kind; the tolerance rule checks the floats among them.
    pub literals: Vec<&'a Literal>,
}

/// Collects the path starts, macro invocations and literals in one token sequence. Call it on
/// each of [`sequences`] to cover a whole macro body.
#[must_use]
pub(crate) fn findings(sequence: &[TokenTree]) -> Findings<'_> {
    let mut found =
        Findings { path_starts: Vec::new(), macro_calls: Vec::new(), literals: Vec::new() };
    // Whether the previous tokens were a path segment followed by `::`, so that the next
    // identifier continues that path instead of starting one.
    let mut continues_path = false;
    for (position, tree) in sequence.iter().enumerate() {
        let after = sequence.get(position + 1..).unwrap_or_default();
        if let TokenTree::Literal(literal) = tree {
            found.literals.push(literal);
        }
        if let TokenTree::Ident(ident) = tree {
            if !continues_path && starts_with_path_separator(after) {
                found.path_starts.push(ident);
            }
            if let [bang, TokenTree::Group(_), ..] = after
                && is_punct(bang, '!')
            {
                found.macro_calls.push(ident);
            }
        }
        continues_path = ends_path_segment(tree) && starts_with_path_separator(after)
            || continues_path && is_punct(tree, ':');
    }
    found
}

/// True if a path can continue after `tree`: an identifier, or the `>` that closes generic
/// arguments.
fn ends_path_segment(tree: &TokenTree) -> bool {
    matches!(tree, TokenTree::Ident(_)) || is_punct(tree, '>')
}

/// True if `trees` start with `::`, which continues a path.
fn starts_with_path_separator(trees: &[TokenTree]) -> bool {
    matches!(trees, [first, second, ..] if is_punct(first, ':') && is_punct(second, ':'))
}

/// The slice methods that iterate over the items mutably: a statement of a kernel that calls one
/// writes every item it reaches, so `kernel-shape` counts it as a loop. `into_iter` is among
/// them because on `&mut [f64]` it yields each item mutably; on a value that it only reads, it
/// counts a loop too, which is stricter than needed: the arguments are then asserted before
/// it, a float output's backstop comes after it, and a public function with it takes no `self`.
pub(crate) const MUTABLE_ITERATIONS: [&str; 6] =
    ["iter_mut", "chunks_mut", "chunks_exact_mut", "rchunks_mut", "rchunks_exact_mut", "into_iter"];

/// The identifiers that the condition of an assertion with `arguments` names as values, at any
/// depth, for `kernel-shape`: the tokens before the first top-level comma, or before the second
/// for `assert_eq!` and `assert_ne!`, whose `operands` are two. A name that follows a single
/// `.`, a field or a method, is left out, but not one after a range's `..`; so is a path's
/// segment after `::`, as in `Self::dt`, and so are the message and its format arguments. A
/// name that the condition binds, as a closure's parameter (`|dt|`), in a `let` pattern, in a
/// `match` arm's pattern, or in a `matches!` pattern ([`pattern_names`]), and every name in a
/// `match` arm's guard or after a block in an arm's body, bound there or not, is left out of the
/// whole condition on purpose, even where it also names the argument outside the binding, so that a
/// bound name is never credited: `dt > 0.0 && y.iter().all(|dt| ..)` credits no `dt`; such an
/// argument needs an assertion of its own.
pub(crate) fn condition_identifiers(arguments: TokenStream, operands: u32) -> Vec<String> {
    assert!((1..=2).contains(&operands), "an assertion compares one or two operands");
    let mut commas = 0_u32;
    let condition: TokenStream = arguments
        .into_iter()
        .take_while(|token| {
            commas += u32::from(is_punct(token, ','));
            commas < operands
        })
        .collect();
    let mut found = Vec::new();
    let mut bound = Vec::new();
    for sequence in sequences(condition) {
        // The dots or colons just before the token: one dot is a field access, two a range, and
        // two colons go on with a path.
        let (mut dots, mut colons) = (0_u32, 0_u32);
        // The punctuation that ends the binding the token stands in: the `|` that closes a
        // closure's parameters, or the `=` after a `let` pattern.
        let mut binding: Option<char> = None;
        let mut previous: Option<&TokenTree> = None;
        for token in &sequence {
            match (binding, token) {
                (Some(end), TokenTree::Punct(punct)) if punct.as_char() == end => binding = None,
                (None, TokenTree::Punct(_)) if is_punct(token, '|') && opens_closure(previous) => {
                    binding = Some('|');
                }
                (None, TokenTree::Ident(name)) if name == "let" => binding = Some('='),
                (Some(_), TokenTree::Ident(name)) => bound.push(name.to_string()),
                (Some(_), TokenTree::Group(group)) => bound.extend(identifiers(group.stream())),
                (None, TokenTree::Ident(name)) if dots != 1 && colons != 2 => {
                    found.push(name.to_string());
                }
                _ => {}
            }
            dots = if is_punct(token, '.') { dots + 1 } else { 0 };
            colons = if is_punct(token, ':') { colons + 1 } else { 0 };
            previous = Some(token);
        }
        bound.extend(pattern_names(&sequence));
    }
    found.retain(|name| !bound.contains(name));
    found
}

/// The names that [`condition_identifiers`] leaves out for the patterns in `sequence`: every
/// name before the `=>` of each arm of each `match` ([`arm_names`]), its guard's names
/// included, in every brace group after a `match` in the sequence, which is stricter than the
/// names the patterns bind, and the names of a `matches!`
/// pattern, after its first top-level comma and before its guard's `if`.
fn pattern_names(sequence: &[TokenTree]) -> Vec<String> {
    let mut names = Vec::new();
    for window in sequence.windows(3) {
        if let [TokenTree::Ident(word), bang, TokenTree::Group(arguments)] = window
            && word == "matches"
            && is_punct(bang, '!')
        {
            let pattern = arguments.stream().into_iter().skip_while(|tree| !is_punct(tree, ','));
            let guard = |tree: &TokenTree| matches!(tree, TokenTree::Ident(name) if name == "if");
            names.extend(identifiers(pattern.take_while(|tree| !guard(tree)).collect()));
        }
    }
    // True after the first `match`. Every brace group after it in the sequence is read as arms,
    // a block in a scrutinee or after the arms too, which only leaves out more names.
    let mut after_match = false;
    for tree in sequence {
        match tree {
            TokenTree::Ident(name) if name == "match" => after_match = true,
            TokenTree::Group(arms) if after_match && arms.delimiter() == Delimiter::Brace => {
                names.extend(arm_names(arms.stream()));
            }
            TokenTree::Group(_)
            | TokenTree::Ident(_)
            | TokenTree::Punct(_)
            | TokenTree::Literal(_) => {}
        }
    }
    names
}

/// Every name in the patterns and guards of the `arms` of a `match`, before each `=>`. An arm
/// whose body ends in braces, such as a block, an `if`, a `match` or `unsafe { .. }`, may leave
/// out its comma, so every brace group in a body starts a pattern again: the rest of an `if`'s
/// body, its `else`, then counts as a pattern too, which only leaves out more names.
fn arm_names(arms: TokenStream) -> Vec<String> {
    let mut names = Vec::new();
    // True while the tokens are an arm's pattern or guard: at the start, after an arm's `,`, and
    // after a brace group in an arm's body.
    let mut in_pattern = true;
    let mut previous: Option<TokenTree> = None;
    for token in arms {
        let is_arrow =
            previous.as_ref().is_some_and(|tree| is_punct(tree, '=')) && is_punct(&token, '>');
        if is_arrow {
            in_pattern = false;
        } else if in_pattern {
            names.extend(identifiers(TokenStream::from(token.clone())));
        } else {
            let is_block = matches!(&token, TokenTree::Group(group)
                if group.delimiter() == Delimiter::Brace);
            in_pattern = is_punct(&token, ',') || is_block;
        }
        previous = Some(token);
    }
    names
}

/// Every identifier in `stream`, at any depth.
fn identifiers(stream: TokenStream) -> Vec<String> {
    let trees = sequences(stream).into_iter().flatten();
    trees
        .filter_map(|tree| match tree {
            TokenTree::Ident(name) => Some(name.to_string()),
            TokenTree::Group(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => None,
        })
        .collect()
}

/// True if a `|` after `previous`, the token before it in its sequence, opens a closure's
/// parameters: it starts the sequence or follows `move` or punctuation other than `|`. A `|`
/// after a value is a bitwise or, and the second `|` of `||` a logical one.
fn opens_closure(previous: Option<&TokenTree>) -> bool {
    match previous {
        None => true,
        Some(TokenTree::Ident(name)) => name == "move",
        Some(TokenTree::Punct(punct)) => punct.as_char() != '|',
        Some(TokenTree::Group(_) | TokenTree::Literal(_)) => false,
    }
}

/// True if a macro's `arguments` hold a loop at any depth, for `kernel-shape`: `for`, `while`
/// or `loop`, the name `for_each` or `try_for_each` wherever it stands, which covers a
/// method and a path call, or one of [`MUTABLE_ITERATIONS`] after a single `.` or after `::`,
/// a method or a path call such as `IntoIterator::into_iter(output)`. `syn` keeps a macro's
/// arguments as tokens, so the syntax walk does not see a loop inside them.
pub(crate) fn has_loop(arguments: TokenStream) -> bool {
    let loops = ["for", "while", "loop", "for_each", "try_for_each"];
    let (mut dots, mut colons) = (0_u32, 0_u32);
    for token in sequences(arguments).iter().flatten() {
        if let TokenTree::Ident(name) = token {
            let word = name.to_string();
            let is_called = dots == 1 || colons == 2;
            let is_iteration = is_called && MUTABLE_ITERATIONS.contains(&word.as_str());
            if loops.contains(&word.as_str()) || is_iteration {
                return true;
            }
        }
        dots = if is_punct(token, '.') { dots + 1 } else { 0 };
        colons = if is_punct(token, ':') { colons + 1 } else { 0 };
    }
    false
}

/// The identifiers in the arguments of every call of `all_finite`, the per-row backstop
/// (ADR-0004), in a macro's `arguments`, for `kernel-shape`: `state` in `all_finite(state)`.
pub(crate) fn finite_checked(arguments: TokenStream) -> Vec<String> {
    let mut found = Vec::new();
    for pair in sequences(arguments).iter().flat_map(|sequence| sequence.windows(2)) {
        let [TokenTree::Ident(callee), TokenTree::Group(inner)] = pair else {
            continue;
        };
        if callee == "all_finite" && inner.delimiter() == Delimiter::Parenthesis {
            let names = sequences(inner.stream()).into_iter().flatten();
            found.extend(names.filter_map(|token| match token {
                TokenTree::Ident(name) => Some(name.to_string()),
                TokenTree::Group(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => None,
            }));
        }
    }
    found
}

/// Upper bound on the slices, arrays and type aliases that [`is_mutable_float_slice`] reads
/// through, around a float output's element type.
const OUTPUT_TYPE_STEPS_MAX: u32 = 8;

/// Upper bound on the paths that [`Aliases::find`] expands, each once, to reach one alias: the
/// path written and the distinct paths that `use` items lead it to. A kernel file's `use`
/// items lead to a few dozen at most; a search that needs more fails tidy with a panic instead
/// of reading the output as no float output.
const PATH_EXPANSIONS_MAX: u32 = 256;

/// A type alias that a file declares, as `kernel-shape` and `callbacks-last` read it.
struct Alias<'ast> {
    /// The names of its type parameters, in order.
    parameters: Vec<String>,
    /// The type it stands for.
    aliased: &'ast syn::Type,
    /// The modules around it, inside the file, outermost first.
    module: Vec<String>,
    /// Whether the file declares its path more than once, as under two `cfg`s.
    repeated: bool,
    /// Whether a `cfg` or `cfg_attr` is on it, so that under another configuration another
    /// item may take its name.
    gated: bool,
}

/// A `use` item of a file, as `kernel-shape` follows it to an alias.
struct Import {
    /// The modules around it, inside the file, outermost first.
    module: Vec<String>,
    /// The name it brings into its module, or `None` for a glob, which brings in every name.
    local: Option<String>,
    /// The path it names, as written: of the item, or of the module for a glob.
    target: Vec<String>,
}

/// The type aliases and `use` items of a file, outside function bodies, with what else may
/// take an alias's name: outside test modules, or with [`AliasFinder::tests`] set, outside
/// the test modules whose attributes are exactly `#[cfg(test)]` and doc comments.
#[derive(Default)]
pub(crate) struct Aliases<'ast> {
    /// The aliases, by their path inside the file, such as `types::Out`.
    by_path: BTreeMap<String, Alias<'ast>>,
    /// The `use` items, in the order of the file.
    imports: Vec<Import>,
    /// How deep the file's deepest module lies below its root: 0 for a file without modules.
    deepest: usize,
    /// The paths of the file's structs, enums, unions, traits, modules and `extern crate`
    /// names.
    items: BTreeSet<String>,
    /// The modules, outermost first, where a macro may declare an item: one invoked as an item,
    /// or an attribute that [`declares_nothing`] does not vouch for.
    macro_modules: BTreeSet<Vec<String>>,
    /// The names that the file's `use` items bring in, by name or rename, with a leading `::`
    /// or without, in any module.
    used: BTreeSet<String>,
    /// Whether the file holds a glob `use`, with a leading `::` or without.
    globbed: bool,
    /// Whether a `mod` item of the file has an attribute other than a doc comment.
    module_attributes: bool,
    /// The test modules, outermost first, whose attributes are exactly `#[cfg(test)]` and doc
    /// comments, which [`AliasFinder::tests`] records but does not enter.
    test_modules: BTreeSet<Vec<String>>,
}

impl<'ast> Aliases<'ast> {
    /// The alias that `start`, a path inside the file, names: declared there, or reached through
    /// the file's own `use` items, named, renamed or glob, which may bring in the alias itself
    /// or any module on its path, as `use a::types;` does for `types::Out`. Each path is
    /// expanded once, so globs that import each other end the search, and a path that a `use`
    /// leads to is followed only while it is no longer than `start` or than a name in the
    /// file's deepest module, since a glob brings in any name, its own module's too
    /// (`use b::*;` leads `b::O` on to `b::b::O`). At most [`PATH_EXPANSIONS_MAX`] paths are
    /// expanded. A `use` of a name the file does not declare, such as one from another file,
    /// leads nowhere.
    ///
    /// # Panics
    ///
    /// If paths are still pending after [`PATH_EXPANSIONS_MAX`] expansions, the path written
    /// included.
    fn find(&self, start: Vec<String>) -> Option<&Alias<'ast>> {
        let longest = start.len().max(self.deepest + 1);
        assert!(longest > self.deepest, "a name in the deepest module is never cut off");
        let mut seen = BTreeSet::from([start.clone()]);
        let mut pending = vec![start];
        for _ in 0..PATH_EXPANSIONS_MAX {
            let path = pending.pop()?;
            if let Some(alias) = self.by_path.get(&path.join("::")) {
                return Some(alias);
            }
            // Each split is a module on the path and the name in it that a `use` may bring in.
            let steps = (0..path.len()).filter_map(|split| {
                let (module, after) = path.split_at(split);
                after.split_first().map(|(name, rest)| self.imported(module, name, rest))
            });
            let fresh = |next: &Vec<String>| next.len() <= longest && seen.insert(next.clone());
            pending.extend(steps.flatten().filter(fresh));
        }
        assert!(
            pending.is_empty(),
            "kernel-shape: the alias search expanded {PATH_EXPANSIONS_MAX} paths, the path \
             written included, and more are pending; import the alias directly instead of \
             through a chain of `use` items"
        );
        None
    }

    /// The paths inside the file that `module`'s `use` items lead `name` to, each with the
    /// path's `rest` after it: those of a `use` that brings in `name`, or else those of the
    /// globs, since a named import shadows a glob in Rust, whatever their order.
    fn imported(&self, module: &[String], name: &String, rest: &[String]) -> Vec<Vec<String>> {
        let (mut named, mut globbed) = (Vec::new(), Vec::new());
        for import in self.imports.iter().filter(|import| import.module == module) {
            let (target, found) = match &import.local {
                Some(local) if local == name => (import.target.clone(), &mut named),
                Some(_) => continue,
                None => ([import.target.clone(), vec![name.clone()]].concat(), &mut globbed),
            };
            found.extend(within(module, &target).map(|path| [path, rest.to_vec()].concat()));
        }
        if named.is_empty() { globbed } else { named }
    }

    /// The alias at `path`, a path inside the file that a type written in `reading` names, if
    /// nothing else can take its name as far as the file shows, else `None`. Outside the
    /// [`Aliases::test_modules`], which are not read, the file holds no glob `use`, no `mod`
    /// item with an attribute other than a doc comment, and no `use` of the alias's name or of
    /// a module's on its path; the alias is the file's only one of its name, declared once,
    /// with no `cfg` or `cfg_attr`; no other item of the file is at its path; no module around
    /// it is one of the [`Aliases::macro_modules`]; and `reading` lies in no test module. No
    /// `use` is followed, since another under another `cfg` may lead elsewhere.
    fn exact(&self, reading: &[String], path: &[String]) -> Option<&Alias<'ast>> {
        let (name, module) = path.split_last()?;
        // A test module's own items, which are not read, may shadow an alias.
        if self.test_modules.iter().any(|test| reading.starts_with(test)) {
            return None;
        }
        let key = path.join("::");
        let alias = self.by_path.get(&key)?;
        assert_eq!(alias.module, module, "an alias's path is its module's");
        let named = |other: &&String| other.rsplit("::").next() == Some(name.as_str());
        let alone = !alias.repeated && self.by_path.keys().filter(named).count() == 1;
        let file_clear = !self.globbed && !self.module_attributes;
        let taken = path.iter().any(|segment| self.used.contains(segment))
            || self.items.contains(&key)
            || self.macro_modules.iter().any(|outer| alias.module.starts_with(outer));
        (file_clear && alone && !alias.gated && !taken).then_some(alias)
    }
}

/// Collects the [`Aliases`] of a file for `kernel-shape` and `callbacks-last`, at any depth
/// outside function bodies, and outside test modules, or with `tests` set outside those whose
/// attributes are exactly `#[cfg(test)]` and doc comments. An alias's path
/// declared twice, as under two `cfg`s, keeps its first type and is marked: `kernel-shape`
/// reports it, and `callbacks-last` leaves the path unresolved.
#[derive(Default)]
pub(crate) struct AliasFinder<'ast> {
    /// The aliases and `use` items found.
    pub(crate) aliases: Aliases<'ast>,
    /// The line and path of each declaration of a path already declared.
    pub(crate) repeated: Vec<(u32, String)>,
    /// The modules around the current item, outermost first.
    module: Vec<String>,
    /// Whether test modules are read too, as `callbacks-last` does and `kernel-shape` does not;
    /// a module whose attributes are exactly `#[cfg(test)]` and doc comments is then recorded
    /// in [`Aliases::test_modules`] instead.
    pub(crate) tests: bool,
}

impl<'ast> Visit<'ast> for AliasFinder<'ast> {
    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        let names = node.generics.type_params().map(|bound| bound.ident.to_string());
        let module = self.module.clone();
        let path = [module.as_slice(), &[node.ident.to_string()]].concat().join("::");
        let parameters = names.collect();
        let gated = is_gated(&node.attrs);
        let alias = Alias { parameters, aliased: &node.ty, module, repeated: false, gated };
        match self.aliases.by_path.entry(path) {
            btree_map::Entry::Vacant(first) => _ = first.insert(alias),
            btree_map::Entry::Occupied(mut earlier) => {
                earlier.get_mut().repeated = true;
                let line = super::rust_source::line_of(node.ident.span());
                self.repeated.push((line, earlier.key().clone()));
            }
        }
        visit::visit_item_type(self, node);
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        // A path with a leading `::` leaves the crate: it leads nowhere, but takes its name.
        let leaves = node.leading_colon.is_some();
        let mut pending = vec![(Vec::new(), &node.tree)];
        // Each tree pushed is a part of the item's tree, which has fewer parts than tokens.
        for _ in 0..TOKEN_GROUPS_MAX {
            let Some((prefix, tree)) = pending.pop() else {
                break;
            };
            let (local, target) = match tree {
                syn::UseTree::Path(step) => {
                    let inner = [prefix, vec![step.ident.to_string()]].concat();
                    pending.push((inner, &*step.tree));
                    continue;
                }
                syn::UseTree::Group(group) => {
                    pending.extend(group.items.iter().map(|item| (prefix.clone(), item)));
                    continue;
                }
                syn::UseTree::Name(name) if name.ident == "self" => {
                    (prefix.last().cloned(), prefix)
                }
                syn::UseTree::Name(name) => {
                    let named = name.ident.to_string();
                    (Some(named.clone()), [prefix, vec![named]].concat())
                }
                syn::UseTree::Rename(renamed) => {
                    let target = [prefix, vec![renamed.ident.to_string()]].concat();
                    (Some(renamed.rename.to_string()), target)
                }
                syn::UseTree::Glob(_) => (None, prefix),
            };
            let module = self.module.clone();
            self.aliases.globbed |= local.is_none();
            self.aliases.used.extend(local.clone());
            if !leaves {
                self.aliases.imports.push(Import { module, local, target });
            }
        }
        assert!(pending.is_empty(), "every part of a `use` item is read");
    }

    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        self.declare_item(&node.ident);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast syn::ItemEnum) {
        self.declare_item(&node.ident);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_union(&mut self, node: &'ast syn::ItemUnion) {
        self.declare_item(&node.ident);
        visit::visit_item_union(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.declare_item(&node.ident);
        visit::visit_item_trait(self, node);
    }

    fn visit_item_macro(&mut self, node: &'ast syn::ItemMacro) {
        // A macro's attribute on the definition or invocation may declare an item beside it.
        node.attrs.iter().for_each(|attribute| self.visit_attribute(attribute));
        // A `macro_rules!` definition declares only its macro; an invocation may declare items.
        if !node.mac.path.is_ident("macro_rules") {
            _ = self.aliases.macro_modules.insert(self.module.clone());
        }
    }

    fn visit_attribute(&mut self, node: &'ast syn::Attribute) {
        if !declares_nothing(node) {
            _ = self.aliases.macro_modules.insert(self.module.clone());
        }
    }

    fn visit_item_extern_crate(&mut self, node: &'ast syn::ItemExternCrate) {
        let renamed = node.rename.as_ref().map(|(_, name)| name);
        self.declare_item(renamed.unwrap_or(&node.ident));
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        self.declare_item(&node.ident);
        // A macro's attribute on the module may declare an item beside it.
        node.attrs.iter().for_each(|attribute| self.visit_attribute(attribute));
        if self.tests && is_test_module(&node.attrs) {
            let path = [self.module.as_slice(), &[node.ident.to_string()]].concat();
            _ = self.aliases.test_modules.insert(path);
            return;
        }
        let documented = |attribute: &syn::Attribute| attribute.path().is_ident("doc");
        self.aliases.module_attributes |= !node.attrs.iter().all(documented);
        if self.tests || !super::rust_source::is_test_only(&node.attrs) {
            self.module.push(node.ident.to_string());
            self.aliases.deepest = self.aliases.deepest.max(self.module.len());
            visit::visit_item_mod(self, node);
            let left = self.module.pop();
            assert_eq!(left, Some(node.ident.to_string()), "the module entered is the one left");
        }
    }

    fn visit_block(&mut self, _block: &'ast syn::Block) {
        // An alias inside a body is local to it; the kernels' outputs are named in signatures.
    }
}

impl AliasFinder<'_> {
    /// Records `ident`, a struct, enum, union, trait, module or `extern crate` name of the
    /// current module.
    fn declare_item(&mut self, ident: &Ident) {
        let path = [self.module.as_slice(), &[ident.to_string()]].concat().join("::");
        assert!(!path.is_empty(), "an item has a name");
        _ = self.aliases.items.insert(path);
    }
}

/// The parameter names that a trait outside the tree dictates to its implementations and that
/// `abbreviation` would report, by the trait's full path, with the re-exports that the tree
/// writes (ADR-20261202-2241, point 1; clippy's `renamed_function_params`).
pub(super) const DICTATED_PARAMETERS: [(&str, &[&str]); 5] = [
    ("core::alloc::GlobalAlloc", &["ptr"]),
    ("std::alloc::GlobalAlloc", &["ptr"]),
    ("rand_core::TryRng", &["dst"]),
    ("rsa::rand_core::TryRng", &["dst"]),
    ("std::io::Write", &["buf"]),
];

/// What a file shows of the traits that its `impl` blocks name, for `abbreviation`: the names
/// that its `use` items bring in, each with the module that holds the item and the path it
/// names; the modules that hold a glob `use`; and the names of the items that the file declares,
/// at any depth, function bodies and test modules included. A `use` inside a block, such as a
/// function body, is not recorded.
///
/// A row of [`DICTATED_PARAMETERS`] spares an implementation's parameter only where either:
/// - the `impl` writes the row's full path (`impl std::io::Write for S`); or
/// - the `impl` names the trait by one name, outside any block, and its own module (not a parent or
///   a sibling) holds a `use` of exactly the row's path that brings that name in, renamed or not,
///   and every `use` there of that name agrees; that module holds no glob `use`; and the file
///   declares no item of that name anywhere.
///
/// Anything else is read, such as a trait reached through `crate::`, `super::`, `self::`, a
/// module (`io::Write`) or a glob, or one that the file declares. A trait in the tree has its
/// own parameter names read where it declares them, and one that it declares as `_` or `_name`
/// is the implementation's to name, which clippy does not check. Known limit: an item that a
/// macro call declares is not seen.
#[derive(Default)]
pub(super) struct Dictation {
    /// Each name that a `use` item outside a block brings in, with the module that holds the
    /// item, outermost first, and the path that it names.
    uses: Vec<(Vec<String>, String, String)>,
    /// The modules that hold a glob `use`, outside a block.
    globbed: BTreeSet<Vec<String>>,
    /// The names of the items that the file declares.
    declared: BTreeSet<String>,
    /// The modules around the current item, inside the file, outermost first, or `None` inside
    /// a block.
    module: Option<Vec<String>>,
}

impl Dictation {
    /// The [`Dictation`] of `file`.
    pub(super) fn of_file(file: &syn::File) -> Self {
        let mut dictation = Self { module: Some(Vec::new()), ..Self::default() };
        dictation.visit_file(file);
        assert_eq!(dictation.module, Some(Vec::new()), "every module entered was left");
        assert!(
            dictation.uses.iter().all(|(_, local, path)| !local.is_empty() && !path.is_empty()),
            "every name that a `use` brings in has a path"
        );
        dictation
    }

    /// The parameter names that the trait at `path` dictates, which an `impl` block names in
    /// `module`, the modules around it inside the file, or `None` inside a block.
    pub(super) fn parameters(
        &self,
        path: &syn::Path,
        module: Option<&[String]>,
    ) -> &'static [&'static str] {
        let segments: Vec<String> =
            path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        assert!(!segments.is_empty(), "a trait's path has a segment");
        let full = match (segments.as_slice(), module) {
            ([name], Some(own)) if !self.globbed.contains(own) && !self.declared.contains(name) => {
                let mut paths = self
                    .uses
                    .iter()
                    .filter(|(held, local, _path)| held == own && local == name)
                    .map(|(_, _, target)| target);
                let first = paths.next();
                first.filter(|target| paths.all(|other| other == *target)).cloned()
            }
            ([_name], _) => None,
            _ => Some(segments.join("::")),
        };
        let row = DICTATED_PARAMETERS.iter().find(|(row, _)| full.as_deref() == Some(*row));
        row.map_or(&[], |(_row, parameters)| *parameters)
    }
}

impl<'ast> Visit<'ast> for Dictation {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let name = node.ident.to_string();
        self.module.iter_mut().for_each(|module| module.push(name.clone()));
        visit::visit_item_mod(self, node);
        let left = self.module.as_mut().map(Vec::pop);
        assert!(left.is_none_or(|last| last == Some(name)), "the module entered is the one left");
    }

    fn visit_block(&mut self, node: &'ast syn::Block) {
        let outer = self.module.take();
        visit::visit_block(self, node);
        self.module = outer;
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        let Some(module) = self.module.clone() else {
            return;
        };
        let mut pending = vec![(Vec::new(), &node.tree)];
        // Each tree pushed is a part of the item's tree, which has fewer parts than tokens.
        for _ in 0..TOKEN_GROUPS_MAX {
            let Some((prefix, tree)) = pending.pop() else {
                break;
            };
            let (local, name) = match tree {
                syn::UseTree::Path(step) => {
                    pending.push(([prefix, vec![step.ident.to_string()]].concat(), &*step.tree));
                    continue;
                }
                syn::UseTree::Group(group) => {
                    pending.extend(group.items.iter().map(|item| (prefix.clone(), item)));
                    continue;
                }
                syn::UseTree::Name(named) => (&named.ident, &named.ident),
                syn::UseTree::Rename(renamed) => (&renamed.rename, &renamed.ident),
                syn::UseTree::Glob(_) => {
                    _ = self.globbed.insert(module.clone());
                    continue;
                }
            };
            let path = [prefix, vec![name.to_string()]].concat().join("::");
            self.uses.push((module.clone(), local.to_string(), path));
        }
        assert!(pending.is_empty(), "every part of a `use` item is read");
    }

    fn visit_item(&mut self, node: &'ast syn::Item) {
        let ident = match node {
            syn::Item::Const(item) => Some(&item.ident),
            syn::Item::Enum(item) => Some(&item.ident),
            syn::Item::ExternCrate(item) => {
                Some(item.rename.as_ref().map_or(&item.ident, |(_as, rename)| rename))
            }
            syn::Item::Fn(item) => Some(&item.sig.ident),
            syn::Item::Macro(item) => item.ident.as_ref(),
            syn::Item::Mod(item) => Some(&item.ident),
            syn::Item::Static(item) => Some(&item.ident),
            syn::Item::Struct(item) => Some(&item.ident),
            syn::Item::Trait(item) => Some(&item.ident),
            syn::Item::TraitAlias(item) => Some(&item.ident),
            syn::Item::Type(item) => Some(&item.ident),
            syn::Item::Union(item) => Some(&item.ident),
            syn::Item::ForeignMod(_)
            | syn::Item::Impl(_)
            | syn::Item::Use(_)
            | syn::Item::Verbatim(_)
            | _ => None,
        };
        self.declared.extend(ident.map(ToString::to_string));
        visit::visit_item(self, node);
    }
}

/// True if `attributes` are exactly `#[cfg(test)]` and doc comments, as on a test module,
/// whose items code outside it can name only in a build with tests.
fn is_test_module(attributes: &[syn::Attribute]) -> bool {
    let mut others = attributes.iter().filter(|attribute| !attribute.path().is_ident("doc"));
    let only = others.next().is_some_and(|attribute| {
        matches!(&attribute.meta, syn::Meta::List(list)
            if list.path.is_ident("cfg") && list.tokens.to_string() == "test")
    });
    only && others.next().is_none()
}

/// True if `attributes` hold a `cfg` or a `cfg_attr`, under which another item may take a name.
fn is_gated(attributes: &[syn::Attribute]) -> bool {
    let gates = |attribute: &syn::Attribute| {
        let path = attribute.path();
        path.is_ident("cfg") || path.is_ident("cfg_attr")
    };
    attributes.iter().any(gates)
}

/// The attributes that declare no item, by the first segment of their path: the compiler's
/// own, and those of its tools. A `cfg_attr` may hold any attribute, so it is none of them.
const INERT_ATTRIBUTES: [&str; 29] = [
    "allow",
    "automatically_derived",
    "cfg",
    "clippy",
    "cold",
    "deny",
    "deprecated",
    "diagnostic",
    "doc",
    "expect",
    "export_name",
    "forbid",
    "ignore",
    "inline",
    "link",
    "link_name",
    "link_section",
    "macro_export",
    "macro_use",
    "must_use",
    "no_mangle",
    "non_exhaustive",
    "path",
    "repr",
    "rustfmt",
    "should_panic",
    "test",
    "track_caller",
    "warn",
];

/// The traits that the standard library derives, whose `derive` declares no item.
const STD_DERIVES: [&str; 9] =
    ["Clone", "Copy", "Debug", "Default", "Eq", "Hash", "Ord", "PartialEq", "PartialOrd"];

/// True if `attribute` declares no item: one of [`INERT_ATTRIBUTES`], or a `derive` of
/// [`STD_DERIVES`] only. Any other attribute is a macro's, which may declare one, such as a
/// struct that shadows a glob's alias.
fn declares_nothing(attribute: &syn::Attribute) -> bool {
    let path = attribute.path();
    let Some(first) = path.segments.first() else {
        return false;
    };
    if !path.is_ident("derive") {
        return INERT_ATTRIBUTES.iter().any(|name| first.ident == name);
    }
    let mut derives_std = true;
    let parsed = attribute.parse_nested_meta(|derived| {
        let last = derived.path.segments.last();
        derives_std &= last.is_some_and(|name| STD_DERIVES.iter().any(|std| name.ident == std));
        Ok(())
    });
    parsed.is_ok() && derives_std
}

/// The path inside the file that `segments`, written in `module`, names, as Rust reads a path:
/// from `module`, down through child modules, with `self` staying and `super` going up one.
/// `crate` starts from the file's root, which is exact in a crate's root file and elsewhere
/// reads the file as if it were the root. `None` for a `super` above the file's root.
fn within(module: &[String], segments: &[String]) -> Option<Vec<String>> {
    let mut path = module.to_vec();
    for segment in segments {
        match segment.as_str() {
            "crate" => path.clear(),
            "self" => {}
            "super" => _ = path.pop()?,
            child => path.push(child.to_owned()),
        }
    }
    Some(path)
}

/// A type that `kernel-shape` reads: the module inside the file whose names it uses, and the
/// types that the type parameters in it stand for, each read from where it was written. Each
/// alias read through nests the readings at most one deeper, and [`aliased`] reads none past
/// the cap.
///
/// Nesting depth capped by `OUTPUT_TYPE_STEPS_MAX`.
#[derive(Clone)]
struct Reading<'ast> {
    /// The type.
    written: &'ast syn::Type,
    /// The modules around the place it is written, inside the file, outermost first.
    module: Vec<String>,
    /// Each type parameter of the alias it was written in, with the type it stands for.
    bindings: Vec<(String, Reading<'ast>)>,
    /// How deep its bindings nest at most: one more than the reading it was read from, for a
    /// type that an alias stands for, and the depth of the reading that bound it, for a type
    /// that a type parameter stands for.
    depth: u32,
}

/// True if `written`, a parameter's type in `module`, is a kernel's output: a mutable reference
/// to a slice or an array of `f64`, nested, such as `&mut [f64]`, `&mut [f64; N]` or the states
/// of `&mut [[f64; N]]`. The type and its parts are read through the file's type `aliases`
/// ([`aliased`]), so `&mut States` with `type States = [[f64; 5]];` is one too, and so is
/// `&mut Pencil<f64>` with `type Pencil<T> = [T];`. At most [`OUTPUT_TYPE_STEPS_MAX`] slices,
/// arrays and aliases are read through, around the reference and inside it.
pub(crate) fn is_mutable_float_slice<'ast>(
    written: &'ast syn::Type,
    module: &[String],
    aliases: &Aliases<'ast>,
) -> bool {
    let mut outer = Reading { written, module: module.to_vec(), bindings: Vec::new(), depth: 0 };
    let mut steps = 0_u32;
    for _ in 0..OUTPUT_TYPE_STEPS_MAX {
        let Some(named) = aliased(&outer, aliases) else {
            break;
        };
        outer = named;
        steps += 1;
    }
    let syn::Type::Reference(reference) = outer.written else {
        return false;
    };
    let mut element = Reading { written: &reference.elem, ..outer };
    let mut is_sequence = false;
    for _ in steps..OUTPUT_TYPE_STEPS_MAX {
        if let syn::Type::Slice(syn::TypeSlice { elem, .. })
        | syn::Type::Array(syn::TypeArray { elem, .. }) = element.written
        {
            is_sequence = true;
            element.written = elem;
        } else if let Some(named) = aliased(&element, aliases) {
            element = named;
        } else {
            break;
        }
    }
    let syn::Type::Path(element_path) = element.written else {
        return false;
    };
    let is_float = element_path.qself.is_none() && element_path.path.is_ident("f64");
    reference.mutability.is_some() && is_sequence && is_float
}

/// What the type `reading` stands for, one step on: the type that a type parameter of its alias
/// is bound to, or the type of the file's alias that its path names, with that alias's type
/// parameters bound to the path's type arguments in order. A path is read from the module of
/// `reading` ([`within`]) and through the file's `use` items ([`Aliases::find`]): `Out` names
/// that module's own `Out` or the one that a `use` there brings in, and `types::Out` its
/// child's. `None` for any other type, for a name that leads to no alias of the file, and for a
/// path with a leading `::`, which leaves the crate.
fn aliased<'ast>(reading: &Reading<'ast>, aliases: &Aliases<'ast>) -> Option<Reading<'ast>> {
    let cap = OUTPUT_TYPE_STEPS_MAX;
    assert!(reading.depth < cap, "fewer than {cap} aliases are read through before this one");
    let syn::Type::Path(path) = reading.written else {
        return None;
    };
    if path.qself.is_some() || path.path.leading_colon.is_some() {
        return None;
    }
    let segments: Vec<String> =
        path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
    let last = path.path.segments.last()?;
    if let [name] = segments.as_slice()
        && last.arguments.is_none()
    {
        let binding = reading.bindings.iter().find(|(parameter, _)| parameter == name);
        if let Some((_, bound)) = binding {
            return Some(bound.clone());
        }
    }
    let alias = aliases.find(within(&reading.module, &segments)?)?;
    let arguments = match &last.arguments {
        syn::PathArguments::AngleBracketed(angle) => angle.args.iter().collect(),
        syn::PathArguments::None | syn::PathArguments::Parenthesized(_) => Vec::new(),
    };
    let types = arguments.into_iter().filter_map(|argument| {
        if let syn::GenericArgument::Type(bound) = argument { Some(bound) } else { None }
    });
    let bound = |written| Reading { written, ..reading.clone() };
    let bindings = alias.parameters.iter().cloned().zip(types.map(bound)).collect();
    let depth = reading.depth + 1;
    Some(Reading { written: alias.aliased, module: alias.module.clone(), bindings, depth })
}

/// True if `tree` is the punctuation `character`.
pub(crate) fn is_punct(tree: &TokenTree, character: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == character)
}

/// The id of the rule that an assertion's condition is neither an equality nor a conjunction.
const ASSERTION_SHAPE: &str = "assertion-shape";

/// Files that `assertion-shape` skips: compiler test input, whose code is part of the case.
const ASSERTION_SHAPE_EXEMPT: &str = "lints/ui";

/// The assertion macros whose conditions `assertion-shape` reads: the style guide's assertion
/// rules hold for `debug_assert!`, the form of `crates/kernels`' per-cell checks, as for
/// `assert!`.
const ASSERTION_MACROS: [&str; 2] = ["assert", "debug_assert"];

/// The name in [`ASSERTION_MACROS`] that `name` is, if it is one.
fn assertion_macro(name: &Ident) -> Option<&'static str> {
    ASSERTION_MACROS.into_iter().find(|&assertion| name == assertion)
}

/// What is wrong with the condition of an `assert!` or a `debug_assert!`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssertionShape {
    /// `a == b`, which `assert_eq!` says better.
    Equality,
    /// `a != b`, which `assert_ne!` says better.
    Inequality,
    /// `a && b`, which two assertions say better.
    Conjunction,
}

impl AssertionShape {
    /// The fix that the report names, for an assertion written with the macro `name`, one of
    /// [`ASSERTION_MACROS`].
    fn fix(self, name: &str) -> String {
        assert!(ASSERTION_MACROS.contains(&name), "the fix names an assertion macro: {name}");
        let compared = |suffix: &str| {
            format!(
                "write `{name}_{suffix}!(a, b, ..)`, which prints both sides. If the sides are \
                 floats, compare within a named tolerance instead: `{name}_{suffix}!` is only \
                 for an exact sentinel or a bitwise determinism test"
            )
        };
        match self {
            Self::Equality => compared("eq"),
            Self::Inequality => compared("ne"),
            Self::Conjunction => {
                format!("write one `{name}!` per condition, which says which of them failed")
            }
        }
    }
}

/// The shape problem of an `assert!` or a `debug_assert!` whose arguments are `arguments`, if
/// it has one: its condition is `a == b`, `a != b` or `a && b` at the top. A comparison with a
/// float literal on either side is no problem here, because `clippy::float_cmp` covers it.
#[must_use]
pub(crate) fn assertion_shape(arguments: TokenStream) -> Option<AssertionShape> {
    let condition = |input: ParseStream<'_>| {
        let condition: Expr = input.parse()?;
        let _rest: TokenStream = input.parse()?;
        Ok(condition)
    };
    let Ok(Expr::Binary(binary)) = condition.parse2(arguments) else {
        return None;
    };
    let compares_float = is_float_literal(&binary.left) || is_float_literal(&binary.right);
    if matches!(binary.op, BinOp::And(_)) {
        Some(AssertionShape::Conjunction)
    } else if compares_float {
        None
    } else if matches!(binary.op, BinOp::Eq(_)) {
        Some(AssertionShape::Equality)
    } else {
        matches!(binary.op, BinOp::Ne(_)).then_some(AssertionShape::Inequality)
    }
}

/// Every `assert!` and `debug_assert!` inside the tokens of a macro, at any depth, as the line
/// of its `!`, its name and its shape problem: syn keeps a macro's arguments and a `macro_rules!`
/// body as tokens, so the syntax walk does not see them. Their conditions are read as
/// [`macro_assertion_shape`] says.
#[must_use]
pub(crate) fn nested_assertion_shapes(
    tokens: TokenStream,
) -> Vec<(u32, &'static str, AssertionShape)> {
    let mut found = Vec::new();
    for sequence in sequences(tokens) {
        for window in sequence.array_windows::<3>() {
            let [TokenTree::Ident(name), bang, TokenTree::Group(arguments)] = window else {
                continue;
            };
            let Some(assertion) = assertion_macro(name) else {
                continue;
            };
            if !is_punct(bang, '!') {
                continue;
            }
            let Some(shape) = macro_assertion_shape(&arguments.stream()) else {
                continue;
            };
            let start = bang.span().start().line;
            let line = u32::try_from(start).expect("source files have fewer than 2^32 lines");
            found.push((line, assertion, shape));
        }
    }
    assert!(found.iter().all(|&(line, _, _)| line > 0), "lines count from 1");
    found
}

/// The shape problem of an `assert!` or a `debug_assert!` whose arguments `arguments` lie in
/// a macro's tokens, where metavariables may stand in the condition. Each repetition, at any
/// depth, is written out twice with its separator, so `$($c)&&+` reads as `($c) && ($c)`
/// and `[$($e),*]` as `[($e), ($e)]`, and the parser decides the top operator:
/// `assert!($($c)&&+)` is a conjunction, and `assert!($x || $($c)&&+)` is not. Then a
/// metavariable such as `$a` is read as the name `a`, so that `assert!($a == $b)` parses: the
/// `$` sign is dropped where the token printer sets it apart, `$ a`, which leaves literals such
/// as `'$'` alone.
fn macro_assertion_shape(arguments: &TokenStream) -> Option<AssertionShape> {
    let unrolled = unrolled_repetitions(arguments);
    let named = unrolled.replace("$ ", "");
    named.parse::<TokenStream>().ok().and_then(assertion_shape)
}

/// Upper bound on the separator tokens of one repetition: a separator is one Rust token, which
/// `proc_macro2` splits into one punctuation per character, and the longest, such as `<<=` or
/// `..=`, have three.
const REPETITION_SEPARATOR_MAX: usize = 3;

/// How a token sequence that [`unrolled_repetitions`] rewrites closes.
enum Closing {
    /// The arguments themselves: their text is the result.
    Arguments,
    /// A group, rebuilt with its delimiter.
    Group(Delimiter),
    /// The inside of a repetition, written out with its separator, which may be empty.
    Repetition(Vec<TokenTree>),
}

/// One token sequence that [`unrolled_repetitions`] rewrites.
struct Rewrite {
    /// The sequence's tokens.
    trees: Vec<TokenTree>,
    /// The index of the next token to read.
    next: usize,
    /// The tokens written so far.
    written: TokenStream,
    /// How the sequence closes.
    closing: Closing,
}

/// The text of `arguments` with each repetition `$(inner) sep op`, at any depth, written out as
/// `(inner) sep (inner)`, or as `(inner)` when it has no separator. A `$` before a group that
/// [`repetition_at`] does not read as a repetition is left as it is. The walk keeps the open
/// groups on a stack, without recursion.
fn unrolled_repetitions(arguments: &TokenStream) -> String {
    let rewrite = |stream: TokenStream, closing| Rewrite {
        trees: stream.into_iter().collect(),
        next: 0,
        written: TokenStream::new(),
        closing,
    };
    let mut open = vec![rewrite(arguments.clone(), Closing::Arguments)];
    for _ in 0..TOKEN_GROUPS_MAX {
        let top = open.last_mut().expect("the arguments close last, and then the walk ends");
        if let Some((inner, separator)) = repetition_at(&top.trees, top.next) {
            top.next += 3 + separator.len();
            open.push(rewrite(inner, Closing::Repetition(separator)));
        } else if let Some(tree) = top.trees.get(top.next).cloned() {
            top.next += 1;
            if let TokenTree::Group(group) = tree {
                open.push(rewrite(group.stream(), Closing::Group(group.delimiter())));
            } else {
                top.written.extend([tree]);
            }
        } else {
            let done = open.pop().expect("a sequence was open");
            let once = TokenTree::Group(Group::new(Delimiter::Parenthesis, done.written.clone()));
            let closed = match done.closing {
                Closing::Arguments => {
                    assert!(open.is_empty(), "the arguments close last");
                    return done.written.to_string();
                }
                Closing::Group(delimiter) => {
                    vec![TokenTree::Group(Group::new(delimiter, done.written))]
                }
                Closing::Repetition(separator) if separator.is_empty() => vec![once],
                Closing::Repetition(separator) => {
                    [vec![once.clone()], separator, vec![once]].concat()
                }
            };
            open.last_mut().expect("a group closes inside the arguments").written.extend(closed);
        }
    }
    panic!(
        "more than {TOKEN_GROUPS_MAX} steps, a token, a repetition or the end of a group each, \
         in the arguments of an `assert!` or a `debug_assert!`"
    );
}

/// The repetition that starts at `trees[index]`, as its inside and its separator: a `$`, a
/// parenthesised group, a separator of at most [`REPETITION_SEPARATOR_MAX`] tokens and an
/// operator `*`, `+` or `?`. An operator joined to an `=` after it is the start of a token
/// such as `*=` or `+=`, so the separator `*=` in `$($a)*=*` is not read as the operator
/// `*`; any other punctuation after it, such as the comma in `$($c)&&+, "message"`, is not.
fn repetition_at(trees: &[TokenTree], index: usize) -> Option<(TokenStream, Vec<TokenTree>)> {
    let Some(TokenTree::Group(inner)) = trees.get(index + 1) else {
        return None;
    };
    if !trees.get(index).is_some_and(|sign| is_punct(sign, '$'))
        || inner.delimiter() != Delimiter::Parenthesis
    {
        return None;
    }
    let after = trees.get(index + 2..).unwrap_or_default();
    let is_operator = |(position, tree): &(usize, &TokenTree)| {
        let joins_equals = after.get(position + 1).is_some_and(|next| is_punct(next, '='));
        matches!(tree, TokenTree::Punct(punct)
            if ['*', '+', '?'].contains(&punct.as_char())
                && !(punct.spacing() == Spacing::Joint && joins_equals))
    };
    let window = after.iter().take(REPETITION_SEPARATOR_MAX + 1);
    let (count, _) = window.clone().enumerate().find(is_operator)?;
    let separator: Vec<TokenTree> = window.take(count).cloned().collect();
    assert!(separator.len() <= REPETITION_SEPARATOR_MAX, "a separator is one token");
    Some((inner.stream(), separator))
}

/// True if `expression` is a float literal, negated or not: `0.0` or `-1.5e3`.
fn is_float_literal(expression: &Expr) -> bool {
    let operand = if let Expr::Unary(unary) = expression
        && matches!(unary.op, UnOp::Neg(_))
    {
        &*unary.expr
    } else {
        expression
    };
    matches!(operand, Expr::Lit(literal) if matches!(literal.lit, Lit::Float(_)))
}

/// Reports every `assert!` and `debug_assert!` in `file` whose condition has an
/// [`AssertionShape`] problem, except in const contexts, where `assert_eq!` cannot run, and in
/// `lints/ui/`. An assertion inside a macro's tokens counts too ([`nested_assertion_shapes`]).
#[must_use]
pub(crate) fn assertion_shapes(path: &Path, file: &syn::File) -> Vec<Violation> {
    if path.starts_with(ASSERTION_SHAPE_EXEMPT) {
        return Vec::new();
    }
    let mut finder = AssertionFinder { const_depth: 0, found: Vec::new() };
    finder.visit_file(file);
    assert_eq!(finder.const_depth, 0, "every const context that was entered was left");
    let violations: Vec<Violation> = finder
        .found
        .iter()
        .map(|&(line, assertion, shape)| {
            let message = format!("{} (TIGER_STYLE.md, Assertions)", shape.fix(assertion));
            Violation::new(path, line, ASSERTION_SHAPE, message)
        })
        .collect();
    assert!(violations.iter().all(|violation| violation.line > 0), "lines count from 1");
    violations
}

/// Finds the `assert!` and `debug_assert!` invocations whose condition has a shape problem,
/// outside const contexts.
struct AssertionFinder {
    /// Depth of const contexts around the current node: constants, statics, `const fn` bodies
    /// and `const` blocks.
    const_depth: u32,
    /// The line of each problem, the assertion macro's name, and the problem.
    found: Vec<(u32, &'static str, AssertionShape)>,
}

impl AssertionFinder {
    /// Visits a node with `visit`, `levels` const contexts deeper: one for a const context,
    /// none for any other node.
    fn within(&mut self, levels: u32, visit: impl FnOnce(&mut Self)) {
        assert!(levels <= 1, "a node opens at most one const context");
        self.const_depth += levels;
        visit(self);
        assert!(self.const_depth >= levels, "a const context is left once");
        self.const_depth -= levels;
    }
}

impl<'ast> Visit<'ast> for AssertionFinder {
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let assertion = node.path.segments.last().and_then(|last| assertion_macro(&last.ident));
        if let Some(name) = assertion
            && self.const_depth == 0
            && let Some(shape) = assertion_shape(node.tokens.clone())
        {
            let start = node.bang_token.span.start().line;
            let line = u32::try_from(start).expect("source files have fewer than 2^32 lines");
            self.found.push((line, name, shape));
        }
        if self.const_depth == 0 {
            self.found.extend(nested_assertion_shapes(node.tokens.clone()));
        }
        visit::visit_macro(self, node);
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.within(1, |finder| visit::visit_item_const(finder, node));
    }

    fn visit_impl_item_const(&mut self, node: &'ast syn::ImplItemConst) {
        self.within(1, |finder| visit::visit_impl_item_const(finder, node));
    }

    fn visit_trait_item_const(&mut self, node: &'ast syn::TraitItemConst) {
        self.within(1, |finder| visit::visit_trait_item_const(finder, node));
    }

    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        self.within(1, |finder| visit::visit_item_static(finder, node));
    }

    fn visit_expr_const(&mut self, node: &'ast syn::ExprConst) {
        self.within(1, |finder| visit::visit_expr_const(finder, node));
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let levels = u32::from(node.sig.constness.is_some());
        self.within(levels, |finder| visit::visit_item_fn(finder, node));
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let levels = u32::from(node.sig.constness.is_some());
        self.within(levels, |finder| visit::visit_impl_item_fn(finder, node));
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        let levels = u32::from(node.sig.constness.is_some());
        self.within(levels, |finder| visit::visit_trait_item_fn(finder, node));
    }
}

/// Reports each platform condition in a `cfg` under `crates/`: a name that starts with `target_`
/// (`target_os`, `target_feature`, `target_arch` and the rest) or is `unix` or `windows`, inside
/// the parentheses of a `cfg(..)` or `cfg_attr(..)` that starts a token sequence or follows a
/// comma, of a `cfg!(..)`, or in the condition of an arm of a `cfg_select!`. Results must not
/// depend on the platform (ADR-0005), so only `crates/kernels/src/math.rs` may handle a platform
/// difference. `crates/solver/src/build_fields.rs` may write `target_feature` in a `cfg!(..)`
/// that is an entry of the array that initialises its `const FEATURES` ([`table_entries`]),
/// because that table records the build's target features for the output header; any other
/// platform name there is reported, and so is a `cfg!` anywhere else, such as in another
/// array, an `if` or a call's argument. The code of each doctest ([`doctests`]) is read too and
/// reported at its line of the doc comment. Text that does not tokenise yields nothing: the
/// `parse` rule reports it.
#[must_use]
pub(crate) fn platform_conditions(path: &Path, text: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    if !path.starts_with("crates") || path == Path::new("crates/kernels/src/math.rs") {
        return violations;
    }
    let records_features = path == Path::new("crates/solver/src/build_fields.rs");
    let Ok(stream) = text.parse::<TokenStream>() else {
        return violations;
    };
    let all = sequences(stream.clone());
    let entries = if records_features { table_entries(&all) } else { Vec::new() };
    let mut found = platform_names_in(&all, &entries);
    found.extend(doctest_platform_names(stream));
    found.sort();
    found.dedup();
    for (line_number, _, key_name) in found {
        let line = u32::try_from(line_number).expect("source files have fewer than 2^32 lines");
        let message = format!(
            "`{key_name}` makes code depend on the platform, which nami's results must not \
             (ADR-0005); handle a platform difference only in `crates/kernels/src/math.rs`"
        );
        violations.push(Violation::new(path, line, "target-cfg", message));
    }
    assert!(violations.iter().all(|violation| violation.line > 0), "lines count from 1");
    violations
}

/// The line, column and name of each platform condition in the doctests of `stream`
/// ([`doctests`]), at the line of the file that holds it. A doctest is not the `FEATURES`
/// table, so each one is reported.
fn doctest_platform_names(stream: TokenStream) -> Vec<(usize, usize, String)> {
    let mut found = Vec::new();
    for doctest in doctests(stream) {
        let names = platform_names_in(&sequences(doctest.stream.clone()), &[]).into_iter();
        let at_file_line = |(line, column, key)| (doctest.file_line(line), column, key);
        found.extend(names.map(at_file_line));
    }
    assert!(found.iter().all(|(line, _, _)| *line > 0), "lines count from 1");
    found
}

/// The line, column and name of each platform condition that [`platform_conditions`] reports
/// among the token sequences `all`, unsorted. A `target_feature` in a `cfg` that starts at one
/// of `entries`, the entries of the `FEATURES` table ([`table_entries`]), is not one.
fn platform_names_in(
    all: &[Vec<TokenTree>],
    entries: &[(usize, usize)],
) -> Vec<(usize, usize, String)> {
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    for sequence in all {
        let mut previous: Option<&TokenTree> = None;
        let mut rest = sequence.as_slice();
        for _ in 0..sequence.len() {
            let [tree, after @ ..] = rest else {
                break;
            };
            rest = after;
            let before = previous.replace(tree);
            let TokenTree::Ident(name) = tree else {
                continue;
            };
            if let Some(condition) = condition_group(before, name, after) {
                let start = name.span().start();
                let recorded = entries.contains(&(start.line, start.column));
                let names = platform_names(condition).into_iter();
                found.extend(names.filter(|(_, _, key)| !recorded || key != "target_feature"));
            }
            if let [bang, TokenTree::Group(arms), ..] = after
                && name == "cfg_select"
                && is_punct(bang, '!')
            {
                found.extend(selected_platform_names(arms));
            }
        }
    }
    assert!(found.iter().all(|(line, _, _)| *line > 0), "lines count from 1");
    assert!(entries.iter().all(|(line, _)| *line > 0), "entries lie on lines of the file");
    found
}

/// The start, as line and column, of the `cfg` of each entry of the `FEATURES` table in `all`:
/// a parenthesised `("name", cfg!(..))`, first or after a comma, in the array `[..]` that
/// initialises a `const FEATURES` at the top level of the file ([`features_table`]). A `cfg!`
/// in any other array, call or condition is no entry.
fn table_entries(all: &[Vec<TokenTree>]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let top = all.first().expect("the stream itself is the first sequence");
    let Some(array) = features_table(top) else {
        return found;
    };
    let elements: Vec<TokenTree> = array.stream().into_iter().collect();
    let mut previous: Option<&TokenTree> = None;
    for element in &elements {
        let before = previous.replace(element);
        let starts_element = before.is_none_or(|token| is_punct(token, ','));
        let TokenTree::Group(entry) = element else {
            continue;
        };
        let inner: Vec<TokenTree> = entry.stream().into_iter().collect();
        if let [TokenTree::Literal(label), comma, TokenTree::Ident(name), bang, condition] =
            inner.as_slice()
            && starts_element
            && label.to_string().starts_with('"')
            && matches!(condition, TokenTree::Group(_))
            && entry.delimiter() == Delimiter::Parenthesis
            && is_punct(comma, ',')
            && name == "cfg"
            && is_punct(bang, '!')
        {
            found.push((name.span().start().line, name.span().start().column));
        }
    }
    assert!(found.iter().all(|(line, _)| *line > 0), "lines count from 1");
    found
}

/// The array that initialises `const FEATURES` in the token sequence `top`: the bracket group
/// right after the first `=` that follows the first `const FEATURES` that is not after `<` or
/// `,`, if there is one. A `const FEATURES` after `<` or `,`, with or without attributes
/// `#[..]` between them, is a const generic parameter.
fn features_table(top: &[TokenTree]) -> Option<&Group> {
    let start = (0..top.len()).find(|&index| {
        let before = before_attributes(top, index);
        let parameter = before.is_some_and(|token| is_punct(token, '<') || is_punct(token, ','));
        let named = matches!(top.get(index..),
            Some([TokenTree::Ident(keyword), TokenTree::Ident(name), ..])
                if keyword == "const" && name == "FEATURES");
        named && !parameter
    })?;
    let rest = top.get(start..).expect("`find` found the start within `top`");
    let equals = rest.iter().position(|token| is_punct(token, '='))?;
    if let Some([_, TokenTree::Group(array), ..]) = rest.get(equals..)
        && array.delimiter() == Delimiter::Bracket
    {
        Some(array)
    } else {
        None
    }
}

/// The token before `top[index]` once each attribute `#[..]` right before it is stepped over,
/// if there is one: `<` in `<#[allow(unused)] const N: bool>`.
fn before_attributes(top: &[TokenTree], index: usize) -> Option<&TokenTree> {
    assert!(index <= top.len(), "the index is within the sequence or just past it");
    let mut start = index;
    for _ in 0..index {
        let Some([pound, TokenTree::Group(attribute)]) =
            start.checked_sub(2).and_then(|first| top.get(first..start))
        else {
            break;
        };
        if !is_punct(pound, '#') || attribute.delimiter() != Delimiter::Bracket {
            break;
        }
        start -= 2;
    }
    assert!(start <= index, "stepping back only moves the start earlier");
    start.checked_sub(1).and_then(|previous| top.get(previous))
}

/// The parenthesised condition after the identifier `name`, if `name` and the tokens `after` it
/// open a `cfg(..)` or `cfg_attr(..)` that starts an item, because the token `before` it is a
/// comma or there is none, or a `cfg!(..)` anywhere.
fn condition_group<'a>(
    before: Option<&TokenTree>,
    name: &Ident,
    after: &'a [TokenTree],
) -> Option<&'a Group> {
    let starts_item = before.is_none_or(|token| is_punct(token, ','));
    let is_attribute = starts_item && (name == "cfg" || name == "cfg_attr");
    match after {
        [TokenTree::Group(group), ..] if is_attribute => Some(group),
        [bang, TokenTree::Group(group), ..] if name == "cfg" && is_punct(bang, '!') => Some(group),
        _ => None,
    }
}

/// The platform names in the conditions of the arms of a `cfg_select! { .. }`, whose body is
/// `arms`: the tokens before each `=>` at the top, back to the end of the arm before, which is a
/// comma or a block. An arm's body is code, which the caller reads as such.
fn selected_platform_names(arms: &Group) -> Vec<(usize, usize, String)> {
    let trees: Vec<TokenTree> = arms.stream().into_iter().collect();
    let mut found = Vec::new();
    let mut condition: Vec<TokenTree> = Vec::new();
    let mut in_arrow = false;
    let mut rest = trees.as_slice();
    for _ in 0..trees.len() {
        let [tree, after @ ..] = rest else {
            break;
        };
        rest = after;
        if in_arrow {
            in_arrow = false;
            assert!(is_punct(tree, '>'), "the arrow `=>` ends with `>`");
            continue;
        }
        let ends_arm = is_punct(tree, ',')
            || matches!(tree, TokenTree::Group(block) if block.delimiter() == Delimiter::Brace);
        if is_punct(tree, '=') && after.first().is_some_and(|next| is_punct(next, '>')) {
            let tokens: TokenStream = condition.drain(..).collect();
            found.extend(platform_names(&Group::new(Delimiter::Parenthesis, tokens)));
            in_arrow = true;
        } else if ends_arm {
            condition.clear();
        } else {
            condition.push(tree.clone());
        }
    }
    found
}

/// The line, column and name of each platform name in `condition`, at any depth: a name that
/// starts with `target_`, or is `unix` or `windows`.
fn platform_names(condition: &Group) -> Vec<(usize, usize, String)> {
    let mut found = Vec::new();
    for inner in sequences(condition.stream()).iter().flatten() {
        let TokenTree::Ident(key) = inner else {
            continue;
        };
        let key_name = key.to_string();
        if key_name.starts_with("target_") || key_name == "unix" || key_name == "windows" {
            let start = key.span().start();
            found.push((start.line, start.column, key_name));
        }
    }
    assert!(found.iter().all(|(line, _, _)| *line > 0), "lines count from 1");
    found
}

/// The traits that make a parameter a callback for `callbacks-last`, by the last segment of
/// their path.
const CALLBACK_TRAITS: [&str; 3] = ["Fn", "FnMut", "FnOnce"];

/// The types that hold a callback for a parameter, by the last segment of their path: a
/// parameter of type `Option<fn()>` or `Arc<dyn Fn()>` is a callback.
const CALLBACK_WRAPPER_TYPES: [&str; 4] = ["Arc", "Box", "Option", "Rc"];

/// Upper bound on the wrappers (`&`, `(..)` and [`CALLBACK_WRAPPER_TYPES`]) peeled off a
/// parameter's type, and the type aliases read through, on the way to the type that is tested
/// as a callback, so that aliases that name each other end the walk.
const CALLBACK_WRAPPERS_MAX: u32 = 8;

/// True if `bounds` hold a callback trait: `Fn`, `FnMut` or `FnOnce`.
fn has_callback_bound<'a>(bounds: impl IntoIterator<Item = &'a syn::TypeParamBound>) -> bool {
    bounds.into_iter().any(|bound| {
        let syn::TypeParamBound::Trait(traits) = bound else {
            return false;
        };
        let last = traits.path.segments.last();
        last.is_some_and(|segment| CALLBACK_TRAITS.iter().any(|name| segment.ident == name))
    })
}

/// The type parameters of `generics`, a function's, an `impl` block's or a trait's, each with
/// whether a callback trait bounds it inline, and as callbacks any single-name type that its
/// `where` clause bounds with one, such as an `impl` block's parameter in a method's `where`
/// clause.
pub(crate) fn generic_parameters(generics: &syn::Generics) -> Vec<(Ident, bool)> {
    let parameters = generics.type_params();
    let mut found: Vec<(Ident, bool)> = parameters
        .map(|parameter| (parameter.ident.clone(), has_callback_bound(&parameter.bounds)))
        .collect();
    let predicates = generics.where_clause.iter().flat_map(|clause| &clause.predicates);
    for predicate in predicates {
        if let syn::WherePredicate::Type(typed) = predicate
            && let syn::Type::Path(bounded) = &typed.bounded_ty
            && let Some(ident) = bounded.path.get_ident()
            && has_callback_bound(&typed.bounds)
        {
            found.push((ident.clone(), true));
        }
    }
    found
}

/// True if `written`, a parameter's type in `module`, is a callback: a function pointer, an
/// `impl` or `dyn` callback trait, or one of the type parameters `generics` that a callback
/// trait bounds, behind references, parentheses and [`CALLBACK_WRAPPER_TYPES`], and through
/// the file's type `aliases` ([`alias_of`]), fewer than [`CALLBACK_WRAPPERS_MAX`] wrappers and
/// aliases on the way to the type tested. A type parameter shadows an alias, or a module, of
/// its name, so a path that starts at one, such as `T` or `T::Out`, names no alias: one of
/// `generics`, in the parameter's type, or one of the alias's own, in an alias's type, which
/// names no parameter of the function. The walk binds no type argument of an alias, so
/// `Hold<fn()>` with `type Hold<T> = Box<T>;` is no callback, as without the alias. A module
/// of `None`, as inside a block, whose own items may shadow an alias, reads no alias.
pub(crate) fn is_callback<'ast>(
    written: &'ast syn::Type,
    generics: &[(Ident, bool)],
    module: Option<&[String]>,
    aliases: &Aliases<'ast>,
) -> bool {
    let (mut current, mut reading_module) = (written, module.map(<[String]>::to_vec));
    // The names of the type parameters that the type read last may name.
    let mut parameters: Vec<String> = generics.iter().map(|(name, _)| name.to_string()).collect();
    let mut reading_generics = generics;
    for _ in 0..CALLBACK_WRAPPERS_MAX {
        // A path that starts at a type parameter, such as `T` or `T::Out`, names no alias.
        let names_parameter =
            |first: &syn::PathSegment| parameters.iter().any(|name| first.ident == name);
        let is_parameter = matches!(current, syn::Type::Path(path) if path.qself.is_none()
            && path.path.segments.first().is_some_and(names_parameter));
        if let Some(inner) = unwrapped(current) {
            current = inner;
        } else if is_callback_type(current, reading_generics) {
            return true;
        } else if let Some(alias) = reading_module
            .as_deref()
            .filter(|_| !is_parameter)
            .and_then(|inside| alias_of(current, inside, aliases))
        {
            assert!(alias.module.len() <= aliases.deepest, "an alias lies in one of the modules");
            (current, reading_module, reading_generics) =
                (alias.aliased, Some(alias.module.clone()), &[]);
            parameters.clone_from(&alias.parameters);
        } else {
            return false;
        }
    }
    false
}

/// The type that `written` wraps, if it is a reference, a parenthesized type or one of
/// [`CALLBACK_WRAPPER_TYPES`] with a type argument.
fn unwrapped(written: &syn::Type) -> Option<&syn::Type> {
    if let syn::Type::Reference(reference) = written {
        Some(&reference.elem)
    } else if let syn::Type::Paren(inner) = written {
        Some(&inner.elem)
    } else if let syn::Type::Path(path) = written {
        let last = path.path.segments.last();
        let segment = last.filter(|segment| {
            CALLBACK_WRAPPER_TYPES.iter().any(|wrapper| segment.ident == wrapper)
        })?;
        let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
            return None;
        };
        arguments.args.iter().find_map(|argument| {
            if let syn::GenericArgument::Type(inner) = argument { Some(inner) } else { None }
        })
    } else {
        None
    }
}

/// True if `written`, unwrapped, is a callback: a function pointer, an `impl` or `dyn` callback
/// trait, or one of the generic parameters `generics`.
fn is_callback_type(written: &syn::Type, generics: &[(Ident, bool)]) -> bool {
    if let syn::Type::ImplTrait(implemented) = written {
        has_callback_bound(&implemented.bounds)
    } else if let syn::Type::TraitObject(object) = written {
        has_callback_bound(&object.bounds)
    } else if let syn::Type::Path(path) = written {
        let is_bound = |ident: &Ident| generics.contains(&(ident.clone(), true));
        path.path.get_ident().is_some_and(is_bound)
    } else {
        matches!(written, syn::Type::FnPtr(_))
    }
}

/// The alias of the file that `named`, a path written in `module`, names: read as Rust reads a
/// path ([`within`]), so that `Visit` names the module's own alias, and `m::Visit`,
/// `self::Visit` and `super::Visit` the alias at that path, but only where nothing else can
/// take its name ([`Aliases::exact`]). `None` for any other type, for a path with a leading
/// `::`, which leaves the crate, and for a `crate::` path, since the file may not be the
/// crate's root.
fn alias_of<'map, 'ast>(
    named: &syn::Type,
    module: &[String],
    aliases: &'map Aliases<'ast>,
) -> Option<&'map Alias<'ast>> {
    let syn::Type::Path(path) = named else {
        return None;
    };
    if path.qself.is_some() || path.path.leading_colon.is_some() {
        return None;
    }
    let segments: Vec<String> =
        path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
    if segments.first().is_some_and(|first| first == "crate") {
        return None;
    }
    aliases.exact(module, &within(module, &segments)?)
}

/// The programs that `HERMETIC_BASE` in `bazel/hermetic.sh` lists for both of its systems: a
/// crate test may name one by its path, such as `/bin/sh`, since every machine and executor image
/// has it. A copy of that list, which `host-program` reads and `bazel_hermetic` compares with it.
pub(crate) const BASE_PROGRAMS: &[&str] = &[
    "base64", "basename", "cat", "chmod", "comm", "cp", "cut", "date", "dd", "df", "dirname", "du",
    "echo", "env", "expr", "false", "head", "id", "install", "join", "ln", "ls", "mkdir", "mkfifo",
    "mktemp", "mv", "od", "paste", "printf", "pwd", "readlink", "realpath", "rm", "rmdir", "seq",
    "sleep", "sort", "split", "stat", "tail", "tee", "test", "touch", "tr", "true", "uname",
    "uniq", "wc", "yes", "find", "xargs", "grep", "sed", "bash", "sh",
];

/// Reports each host program that a string literal in `text`, a Rust file, names by its path
/// ([`host_paths`]), at the literal's line: a crate test under Bazel runs with an empty
/// `PATH`, which stops a program looked up by name but not one named by its path, so the test
/// would run the host's copy (ADR-20261207-0215). A literal is read as a shell script if it
/// starts with `#!`, follows a literal `"-c"` in the file, or is the first argument of
/// `write_all` ([`script_literals`]). Text that does not tokenise yields nothing: the `parse`
/// rule reports it.
#[must_use]
pub(crate) fn host_programs(path: &Path, text: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    let Ok(stream) = text.parse::<TokenStream>() else {
        return violations;
    };
    for (literal, value, is_script) in script_literals(&sequences(stream)) {
        let start = literal.span().start().line;
        let line = u32::try_from(start).expect("source files have fewer than 2^32 lines");
        let programs = if is_script { script_paths(&value) } else { host_paths(&value) };
        for program in programs {
            let message = format!(
                "`{program}` names a host program by its path, which the empty `PATH` of a \
                 crate test under Bazel does not stop, so the test would run the host's copy \
                 (ADR-20261207-0215); name a program of the base of `bazel/hermetic.sh` in \
                 `/bin` or `/usr/bin`, such as `/bin/sh`, or a stand-in that the test writes \
                 into its own directory"
            );
            violations.push(Violation::new(path, line, "host-program", message));
        }
    }
    assert!(violations.iter().all(|violation| violation.line > 0), "lines count from 1");
    violations
}

/// The string and byte string literals of `all`, the token sequences of a file, in the order of
/// the file, each with its value and whether it is a shell script handed to a shell: one that
/// follows a literal `"-c"` (`.args(["-c", ".."])`, `.arg("-c").arg("..")`), or the first token
/// of the arguments of `write_all` (`stdin.write_all(b"..")`).
fn script_literals(all: &[Vec<TokenTree>]) -> Vec<(&Literal, String, bool)> {
    let mut written = BTreeSet::new();
    let mut found = Vec::new();
    for sequence in all {
        for pair in sequence.windows(2) {
            if let [TokenTree::Ident(name), TokenTree::Group(arguments)] = pair
                && name == "write_all"
                && let Some(TokenTree::Literal(first)) = arguments.stream().into_iter().next()
            {
                let start = first.span().start();
                let _: bool = written.insert((start.line, start.column));
            }
        }
        for literal in findings(sequence).literals {
            let parsed = Lit::new(literal.clone());
            let value = if let Lit::Str(string) = &parsed {
                Some(string.value())
            } else if let Lit::ByteStr(bytes) = &parsed {
                Some(String::from_utf8_lossy(&bytes.value()).into_owned())
            } else {
                None
            };
            found.extend(value.map(|text| (literal, text)));
        }
    }
    found.sort_by_key(|(literal, _)| {
        let start = literal.span().start();
        (start.line, start.column)
    });
    let mut previous: Option<&str> = None;
    let mut read = Vec::new();
    for (literal, value) in &found {
        let start = literal.span().start();
        let is_script = previous == Some("-c") || written.contains(&(start.line, start.column));
        read.push((*literal, value.clone(), is_script));
        previous = Some(value);
    }
    assert_eq!(read.len(), found.len(), "every literal is read once");
    read
}

/// The directories where a program of the base may be named: where every machine and executor
/// image keeps it. Homebrew's `/opt/homebrew/bin/bash` is not the image's.
const BASE_DIRECTORIES: [&str; 4] = ["/bin", "/usr/bin", "/sbin", "/usr/sbin"];

/// The paths of the host programs that `value`, a string literal's value, names, in order: in a
/// script, a value that starts with `#!`, those of [`script_paths`], the interpreter of the `#!`
/// line among them (`#!/usr/bin/python3`); otherwise the whole value, if it is an absolute path
/// into a directory named `bin` or `sbin`, whatever characters its segments hold but whitespace,
/// if none is empty (`/usr/bin/git`,
/// `/opt/homebrew/opt/python@3.12/bin/python3`), unless [`is_base_path`] holds.
fn host_paths(value: &str) -> Vec<&str> {
    if let Some(script) = value.strip_prefix("#!") {
        return script_paths(script);
    }
    let directory = value.rsplit_once('/').map(|(directory, _)| directory);
    let in_bin = matches!(directory.and_then(|path| path.rsplit('/').next()), Some("bin" | "sbin"));
    let is_path = value.starts_with('/') && !value.contains(char::is_whitespace);
    let whole = value.split('/').skip(1).all(|segment| !segment.is_empty());
    let found: Vec<&str> =
        (in_bin && is_path && whole && !is_base_path(value)).then_some(value).into_iter().collect();
    assert!(found.len() <= 1, "a whole literal names at most one program");
    found
}

/// The paths of the host programs that `script`, the text of a shell script, names, in order:
/// the command words of each line given by an absolute path ([`command_words`]) that are paths
/// to programs ([`is_program_path`]), unless [`is_base_path`] holds (`exec /usr/bin/git "$@"`).
fn script_paths(script: &str) -> Vec<&str> {
    let named = script.lines().flat_map(command_words).filter(|word| is_program_path(word));
    let found: Vec<&str> = named.filter(|path| !is_base_path(path)).collect();
    assert!(found.len() <= script.split_whitespace().count(), "each program is a word");
    found
}

/// The command words of a line of a script that are absolute paths: its command, after any
/// `NAME=value` words and an `exec`, without the quotes around it (`GIT_TRACE=1 /usr/bin/git`,
/// `exec "/usr/bin/git"`), and, if that command is `env`, the command that `env` runs, after
/// its options without an argument and `NAME=value` words (`/usr/bin/env /usr/bin/git`). An
/// option's argument ends the reading: `env -u HOME /usr/bin/git` names no program.
fn command_words(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut after_env = false;
    for word in line.split_whitespace().map(unquoted) {
        let is_assignment = word.split_once('=').is_some_and(|(name, _)| is_variable_name(name));
        if is_assignment || word == "exec" || (after_env && word.starts_with('-')) {
            continue;
        }
        if word.starts_with('/') {
            found.push(word);
        }
        after_env = word == "env" || word.ends_with("/env");
        if !after_env {
            break;
        }
    }
    assert!(found.len() <= line.split_whitespace().count(), "each command is a word");
    found
}

/// `word` without the double or single quotes around it, if it has them.
fn unquoted(word: &str) -> &str {
    let double = word.strip_prefix('"').and_then(|inner| inner.strip_suffix('"'));
    double
        .or_else(|| word.strip_prefix('\'').and_then(|inner| inner.strip_suffix('\'')))
        .unwrap_or(word)
}

/// Whether `name` is a shell variable's name: a letter or `_`, then letters, digits and `_`.
fn is_variable_name(name: &str) -> bool {
    let mut characters = name.chars();
    let first = characters.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    first && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Whether `path`, a command word of a script, is an absolute path to a program: segments that
/// are not empty and hold only letters, digits and `._+-@`. So the Rust text `#!/**/[..]` names
/// no program, since `*` is no such character, and nor do `#!//` and `#!//c`, whose path has an
/// empty segment. The Rust text `#![..]` never reaches here: what follows its `#!` is no
/// absolute path ([`command_words`]). A whole literal is not held to these characters.
fn is_program_path(path: &str) -> bool {
    let plain = |character: char| character.is_ascii_alphanumeric() || "._+-@".contains(character);
    let mut segments = path.split('/');
    let rooted = segments.next() == Some("");
    rooted && segments.all(|segment| !segment.is_empty() && segment.chars().all(plain))
}

/// Whether `path` names a program of the base in one of [`BASE_DIRECTORIES`], such as `/bin/sh`.
fn is_base_path(path: &str) -> bool {
    path.rsplit_once('/').is_some_and(|(directory, program)| {
        BASE_DIRECTORIES.contains(&directory) && BASE_PROGRAMS.contains(&program)
    })
}

/// A `macro_rules!` macro that a file defines.
pub(super) struct Definition {
    /// The macro's name.
    pub(super) name: String,
    /// Its arms, in order.
    pub(super) arms: Vec<ArrowArm>,
}

/// Where a body declares a name with a `$name`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Site {
    /// `fn $name`.
    Function,
    /// `const $name` or `static $name`.
    Constant,
    /// `let $name`, or a parameter `$name: T`.
    Binding,
    /// A named field `$name: T`.
    Field,
    /// A type, trait, module or variant.
    Other,
}

/// A token of a matcher, a call or a body, read flat.
#[derive(Clone, Debug)]
enum Flat {
    /// A token other than a group.
    Token(TokenTree),
    /// A group's opening delimiter.
    Open(Delimiter),
    /// A group's end.
    Close,
}

/// An element of a matcher, other than a repetition.
#[derive(Clone, Debug)]
enum Element {
    /// A token that the call holds as written, by its text.
    Literal(String),
    /// A group's opening delimiter.
    Open(Delimiter),
    /// A group's end.
    Close,
    /// `$name:fragment`, by name and fragment.
    Variable(String, String),
}

/// A part of a matcher: an element, or a repetition of elements.
#[derive(Clone, Debug)]
enum Part {
    /// An element.
    Element(Element),
    /// `$( .. ) sep op`.
    Repetition(Repetition),
}

/// A repetition of a matcher, whose elements hold no repetition of their own.
#[derive(Clone, Debug)]
struct Repetition {
    /// The repeated elements.
    elements: Vec<Element>,
    /// The separator between repeats, if any.
    separator: Option<String>,
    /// `*`, `+` or `?`.
    operator: char,
}

/// A metavariable's name and the identifier of the call that it binds.
type Binding = (String, Ident);

/// The identifiers that `call` passes to the first arm of `arms` that it matches, for its body
/// to declare a name with, each with where it is declared; `None` if the call or the matched
/// arm's body has too many tokens to read. A matcher too large to read passes nothing: its
/// definition is reported.
pub(super) fn passed_names(arms: &[ArrowArm], call: &TokenStream) -> Option<Vec<(Ident, Site)>> {
    let call_tokens = flatten(call)?;
    for arm in arms {
        let last_group = arm.matcher.clone().into_iter().fold(None, |last, token| match token {
            TokenTree::Group(group) => Some(group),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => last,
        });
        let Some(group) = last_group else {
            return Some(Vec::new());
        };
        // A matcher too large to read is reported at the definition, not here.
        let Some(parts) = flatten(&group.stream()).and_then(|flat| matcher_parts(&flat)) else {
            return Some(Vec::new());
        };
        let Some(bindings) = match_matcher(&parts, &call_tokens) else {
            continue;
        };
        let sites = declaring_sites(&flatten(&arm.body)?);
        let passed = sites.iter().flat_map(|(name, site)| {
            bindings.iter().filter(move |(bound, _)| bound == name).map(|(_, ident)| (ident, *site))
        });
        let names: Vec<(Ident, Site)> = passed.map(|(ident, site)| (ident.clone(), site)).collect();
        assert!(bindings.len() <= call_tokens.len(), "each binding takes a token of the call");
        return Some(names);
    }
    Some(Vec::new())
}

/// `tokens` read flat, or `None` when that takes [`MACRO_TOKENS_MAX`] steps or more. Walks the
/// nested groups with a stack.
fn flatten(tokens: &TokenStream) -> Option<Vec<Flat>> {
    let mut flat = Vec::new();
    let mut stack = vec![tokens.clone().into_iter()];
    for _ in 0..MACRO_TOKENS_MAX {
        let Some(rest) = stack.last_mut() else {
            return Some(flat);
        };
        match rest.next() {
            None => {
                let _: Option<token_stream::IntoIter> = stack.pop();
                if !stack.is_empty() {
                    flat.push(Flat::Close);
                }
            }
            Some(TokenTree::Group(group)) => {
                flat.push(Flat::Open(group.delimiter()));
                stack.push(group.stream().into_iter());
            }
            Some(token) => flat.push(Flat::Token(token)),
        }
    }
    None
}

/// The text of `flat` if it is a token: a punctuation's character, else the token as written.
fn text(flat: Option<&Flat>) -> Option<String> {
    match flat {
        Some(Flat::Token(TokenTree::Punct(punct))) => Some(punct.as_char().to_string()),
        Some(Flat::Token(token)) => Some(token.to_string()),
        Some(Flat::Open(_) | Flat::Close) | None => None,
    }
}

/// Whether `flat` is the punctuation `character`.
fn is_flat_punct(flat: Option<&Flat>, character: char) -> bool {
    matches!(flat, Some(Flat::Token(TokenTree::Punct(punct))) if punct.as_char() == character)
}

/// The index after the token tree that starts at `start`: after its group's end, if it opens
/// one. A `start` past the end gives the end.
fn tree_end(flat: &[Flat], start: usize) -> usize {
    let mut depth = 0_u32;
    for (index, item) in flat.iter().enumerate().skip(start) {
        match item {
            Flat::Open(_) => depth += 1,
            Flat::Close => depth = depth.saturating_sub(1),
            Flat::Token(_) => {}
        }
        if depth == 0 {
            return index + 1;
        }
    }
    flat.len()
}

/// The element of a matcher at `index` of `flat`, and the index after it; `None` at the end or
/// at a repetition, `$(`.
fn element_at(flat: &[Flat], index: usize) -> Option<(Element, usize)> {
    let item = flat.get(index)?;
    if is_flat_punct(Some(item), '$') {
        if let Some(Flat::Open(_)) = flat.get(index + 1) {
            return None;
        }
        if let (Some(Flat::Token(TokenTree::Ident(name))), true, Some(fragment)) = (
            flat.get(index + 1),
            is_flat_punct(flat.get(index + 2), ':'),
            text(flat.get(index + 3)),
        ) {
            return Some((Element::Variable(name.to_string(), fragment), index + 4));
        }
    }
    let element = match item {
        Flat::Token(_) => Element::Literal(text(Some(item))?),
        Flat::Open(delimiter) => Element::Open(*delimiter),
        Flat::Close => Element::Close,
    };
    Some((element, index + 1))
}

/// The elements of a repetition's `flat` tokens; `None` if they hold a repetition.
fn flat_elements(flat: &[Flat]) -> Option<Vec<Element>> {
    let mut elements = Vec::new();
    let mut index = 0;
    for _ in 0..flat.len() {
        if index == flat.len() {
            break;
        }
        let (element, next) = element_at(flat, index)?;
        elements.push(element);
        index = next;
    }
    assert_eq!(index, flat.len(), "every token is read, one element per step at least");
    Some(elements)
}

/// The parts of the matcher `flat`; `None` if a repetition nests another or lacks its
/// operator.
fn matcher_parts(flat: &[Flat]) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    let mut index = 0;
    for _ in 0..flat.len() {
        if index == flat.len() {
            break;
        }
        let repeats = is_flat_punct(flat.get(index), '$')
            && matches!(flat.get(index + 1), Some(Flat::Open(Delimiter::Parenthesis)));
        let (part, next) = if repeats {
            matcher_repetition_at(flat, index + 1)?
        } else {
            element_at(flat, index).map(|(element, after)| (Part::Element(element), after))?
        };
        parts.push(part);
        index = next;
    }
    assert_eq!(index, flat.len(), "every token is read, one part per step at least");
    Some(parts)
}

/// The repetition whose group opens at `open` in `flat`, and the index after its operator.
fn matcher_repetition_at(flat: &[Flat], open: usize) -> Option<(Part, usize)> {
    let end = tree_end(flat, open);
    assert!(end > open + 1, "a group ends after it opens");
    let elements = flat_elements(flat.get(open + 1..end - 1)?)?;
    let operator_of = |index: usize| {
        text(flat.get(index))
            .and_then(|operator| operator.chars().next())
            .filter(|first| "*+?".contains(*first))
    };
    let (separator, operator, next) = match operator_of(end) {
        Some(operator) => (None, operator, end + 1),
        None => (
            Some(text(flat.get(end))?),
            operator_of(end + 1).filter(|operator| *operator != '?')?,
            end + 2,
        ),
    };
    Some((Part::Repetition(Repetition { elements, separator, operator }), next))
}

/// The texts at which a fragment at `index` of a matcher's `parts` ends: the literals that can
/// follow it.
fn next_literals(parts: &[Part], index: usize) -> Vec<String> {
    let mut stops = Vec::new();
    for part in parts.iter().skip(index + 1) {
        match part {
            Part::Element(Element::Literal(literal)) => {
                stops.push(literal.clone());
                return stops;
            }
            Part::Repetition(repetition) => {
                if let Some(Element::Literal(first)) = repetition.elements.first() {
                    stops.push(first.clone());
                }
                stops.extend(repetition.separator.iter().cloned());
                if repetition.operator == '+' {
                    return stops;
                }
            }
            Part::Element(Element::Open(_) | Element::Close | Element::Variable(..)) => {
                return stops;
            }
        }
    }
    stops
}

/// The texts at which a fragment at `index` of a repetition's `elements` ends: the next
/// literal, or `after`, the literals that may follow the elements, if no element comes next.
fn next_element_literals(elements: &[Element], index: usize, after: &[String]) -> Vec<String> {
    match elements.get(index + 1) {
        Some(Element::Literal(literal)) => vec![literal.clone()],
        Some(Element::Open(_) | Element::Close | Element::Variable(..)) => Vec::new(),
        None => after.to_vec(),
    }
}

/// The index after a `fragment` that starts at `start` of `call`, and the identifier that it
/// binds if it is one identifier alone, for any fragment but `vis` and `lifetime`; a fragment
/// other than `ident`, `tt`, `literal`, `lifetime`, `block` and `vis` ends before the first of
/// `stops` or the group's end, a `ty`, `path` or `pat` only outside `<` .. `>`.
fn fragment_end(
    call: &[Flat],
    start: usize,
    fragment: &str,
    stops: &[String],
) -> Option<(usize, Option<Ident>)> {
    let item = call.get(start);
    let is_tree = matches!(item, Some(Flat::Token(_) | Flat::Open(_)));
    let end = match fragment {
        "ident" => matches!(item, Some(Flat::Token(TokenTree::Ident(_)))).then_some(start + 1)?,
        "tt" | "literal" => is_tree.then(|| tree_end(call, start))?,
        "lifetime" => is_flat_punct(item, '\'').then_some(start + 2)?,
        "block" => {
            matches!(item, Some(Flat::Open(Delimiter::Brace))).then(|| tree_end(call, start))?
        }
        "vis" => visibility_end(call, start),
        _ => {
            let generic = matches!(fragment, "ty" | "path" | "pat");
            let (mut end, mut depth) = (start, 0_u32);
            for _ in 0..call.len() {
                let stops_here = text(call.get(end)).is_some_and(|word| stops.contains(&word));
                let stop = depth == 0 && stops_here && !is_arrow_head(call, end);
                if stop || matches!(call.get(end), None | Some(Flat::Close)) {
                    break;
                }
                if generic {
                    depth = angle_depth(call, end, depth);
                }
                end = tree_end(call, end);
            }
            (end > start).then_some(end)?
        }
    };
    assert!(end <= call.len(), "a fragment ends inside the call");
    let lone = if let Some(Flat::Token(TokenTree::Ident(ident))) = item
        && end == start + 1
        && !matches!(fragment, "vis" | "lifetime")
    {
        Some(ident.clone())
    } else {
        None
    };
    Some((end, lone))
}

/// The depth of `<` .. `>` in a type, a path or a pattern after the token at `index` of
/// `call`, from `depth` before it: a `<` opens one, a `>` closes one, but not the `>` of `->`
/// ([`is_arrow_head`]).
fn angle_depth(call: &[Flat], index: usize, depth: u32) -> u32 {
    let item = call.get(index);
    if is_flat_punct(item, '<') {
        depth + 1
    } else if is_flat_punct(item, '>') && !is_arrow_head(call, index) {
        depth.saturating_sub(1)
    } else {
        depth
    }
}

/// Whether the token at `index` of `call` is the `>` of an arrow `->`, which neither closes a
/// `<` nor ends a fragment at a literal `>`.
fn is_arrow_head(call: &[Flat], index: usize) -> bool {
    let previous = index.checked_sub(1).and_then(|before| call.get(before));
    let joined = previous.is_some_and(|flat| {
        matches!(flat, Flat::Token(TokenTree::Punct(minus))
            if minus.as_char() == '-' && minus.spacing() == Spacing::Joint)
    });
    joined && is_flat_punct(call.get(index), '>')
}

/// The index after a visibility that starts at `start` of `call`, `pub` with its group if it
/// has one; `start` itself if there is none.
fn visibility_end(call: &[Flat], start: usize) -> usize {
    if text(call.get(start)).as_deref() != Some("pub") {
        return start;
    }
    let after = start + 1;
    if matches!(call.get(after), Some(Flat::Open(Delimiter::Parenthesis))) {
        tree_end(call, after)
    } else {
        after
    }
}

/// The index after `element`, matched at `start` of `call`, and the binding it makes, if any;
/// `None` if it does not match there.
fn match_element(
    element: &Element,
    call: &[Flat],
    start: usize,
    stops: &[String],
) -> Option<(usize, Option<Binding>)> {
    let item = call.get(start);
    let matched = match element {
        Element::Literal(literal) => text(item).as_ref() == Some(literal),
        Element::Open(delimiter) => matches!(item, Some(Flat::Open(open)) if open == delimiter),
        Element::Close => matches!(item, Some(Flat::Close)),
        Element::Variable(name, fragment) => {
            let (end, ident) = fragment_end(call, start, fragment, stops)?;
            return Some((end, ident.map(|bound| (name.clone(), bound))));
        }
    };
    matched.then_some((start + 1, None))
}

/// The index after `elements`, matched in turn from `start` of `call`, and their bindings;
/// `after` are the literals that may follow them.
fn match_flat(
    elements: &[Element],
    call: &[Flat],
    start: usize,
    after: &[String],
) -> Option<(usize, Vec<Binding>)> {
    let mut position = start;
    let mut bindings = Vec::new();
    for (index, element) in elements.iter().enumerate() {
        let stops = next_element_literals(elements, index, after);
        let (end, binding) = match_element(element, call, position, &stops)?;
        bindings.extend(binding);
        position = end;
    }
    assert!(position <= call.len(), "matching stays inside the call");
    Some((position, bindings))
}

/// The index after `repetition`, matched as often as it can be from `start` of `call`, and its
/// bindings; `None` if a `+` matched no repeat. `after` are the literals that may follow it.
fn repeat(
    repetition: &Repetition,
    call: &[Flat],
    start: usize,
    after: &[String],
) -> Option<(usize, Vec<Binding>)> {
    let mut stops: Vec<String> = repetition.separator.iter().cloned().collect();
    if let Some(Element::Literal(first)) = repetition.elements.first() {
        stops.push(first.clone());
    }
    stops.extend(after.iter().cloned());
    let (mut position, mut bindings, mut count) = (start, Vec::new(), 0_usize);
    for _ in 0..=call.len() {
        let separated = match &repetition.separator {
            Some(separator) if count > 0 => text(call.get(position)).as_ref() == Some(separator),
            Some(_) | None => true,
        };
        let next =
            if count > 0 && repetition.separator.is_some() { position + 1 } else { position };
        let found = (separated && !(repetition.operator == '?' && count == 1))
            .then(|| match_flat(&repetition.elements, call, next, &stops))
            .flatten()
            .filter(|(end, _)| *end > next);
        let Some((end, found_bindings)) = found else {
            break;
        };
        (position, count) = (end, count + 1);
        bindings.extend(found_bindings);
    }
    assert!(position <= call.len(), "repeats stay inside the call");
    (repetition.operator != '+' || count > 0).then_some((position, bindings))
}

/// The bindings of `call` if it matches all of the matcher's `parts`.
fn match_matcher(parts: &[Part], call: &[Flat]) -> Option<Vec<Binding>> {
    let mut position = 0;
    let mut bindings = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let stops = next_literals(parts, index);
        position = match part {
            Part::Repetition(repetition) => {
                let (end, found) = repeat(repetition, call, position, &stops)?;
                bindings.extend(found);
                end
            }
            Part::Element(element) => {
                let (end, found) = match_element(element, call, position, &stops)?;
                bindings.extend(found);
                end
            }
        };
    }
    assert!(position <= call.len(), "matching stays inside the call");
    (position == call.len()).then_some(bindings)
}

/// What a group of a body holds, which decides where a `$name: T` declares a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Context {
    /// Code, where a name is declared only after a keyword.
    Code,
    /// A `struct` or `union`'s named fields.
    Fields,
    /// An `enum`'s variants.
    Variants,
    /// A function's parameters.
    Parameters,
}

/// A group of a body that the scan is in.
struct Level {
    /// What the group holds.
    context: Context,
    /// The last of `fn`, `struct`, `union` and `enum` in the group since its last item ended.
    keyword: Option<String>,
    /// The group's delimiter; `None` for a repetition `$( .. )`, which belongs to its group.
    delimiter: Option<Delimiter>,
}

/// The `$name`s that `body` declares a name with, and where, in the order they come.
fn declaring_sites(body: &[Flat]) -> Vec<(String, Site)> {
    let mut sites = Vec::new();
    let mut levels = vec![Level { context: Context::Code, keyword: None, delimiter: None }];
    for (index, item) in body.iter().enumerate() {
        let Some(level) = levels.last_mut() else {
            break;
        };
        match item {
            Flat::Open(delimiter) => {
                let repeated = index
                    .checked_sub(1)
                    .is_some_and(|previous| is_flat_punct(body.get(previous), '$'));
                let opened = if repeated {
                    Level {
                        context: level.context,
                        keyword: level.keyword.clone(),
                        delimiter: None,
                    }
                } else {
                    let context =
                        group_context(*delimiter, level.keyword.as_deref(), level.context);
                    Level { context, keyword: None, delimiter: Some(*delimiter) }
                };
                levels.push(opened);
            }
            Flat::Close => {
                let closed = levels.pop().expect("a group's end closes the level it opened");
                if let (Some(Delimiter::Brace), Some(parent)) =
                    (closed.delimiter, levels.last_mut())
                {
                    parent.keyword = None;
                }
            }
            Flat::Token(_) => {
                let word = text(Some(item));
                match word.as_deref() {
                    Some("fn" | "struct" | "union" | "enum") => level.keyword.clone_from(&word),
                    Some(";") => level.keyword = None,
                    Some(_) | None => {}
                }
                if is_flat_punct(Some(item), '$')
                    && let Some(Flat::Token(TokenTree::Ident(name))) = body.get(index + 1)
                    && let Some(site) = site_at(body, index, level.context)
                {
                    sites.push((name.to_string(), site));
                }
            }
        }
    }
    assert!(!levels.is_empty(), "the body's own level stays open");
    sites
}

/// What a group with `delimiter` holds, after the item `keyword` of its level, a group of
/// `outer`: a variant's braces hold named fields.
fn group_context(delimiter: Delimiter, keyword: Option<&str>, outer: Context) -> Context {
    match (delimiter, keyword) {
        (Delimiter::Brace, Some("struct" | "union")) => Context::Fields,
        (Delimiter::Brace, Some("enum")) => Context::Variants,
        (Delimiter::Brace, None) if outer == Context::Variants => Context::Fields,
        (Delimiter::Parenthesis, Some("fn")) => Context::Parameters,
        (Delimiter::Parenthesis | Delimiter::Brace | Delimiter::Bracket | Delimiter::None, _) => {
            Context::Code
        }
    }
}

/// Where the `$name` whose `$` is at `index` of `body`, in a group of `context`, declares a
/// name, if it does.
fn site_at(body: &[Flat], index: usize, context: Context) -> Option<Site> {
    let before = |back: usize| index.checked_sub(back).and_then(|position| body.get(position));
    let previous = text(before(1));
    let (keyword, ahead) = match previous.as_deref() {
        Some("mut" | "ref") => (text(before(2)), before(3)),
        Some(_) | None => (previous.clone(), before(2)),
    };
    let typed = matches!(body.get(index + 2), Some(Flat::Token(TokenTree::Punct(colon)))
        if colon.as_char() == ':' && colon.spacing() == Spacing::Alone);
    // `*const $t` and `'static $t` name a type, also in a bound such as `*const $t: Send`.
    let in_type = is_flat_punct(ahead, '*') || is_flat_punct(ahead, '\'');
    let declared = match keyword.as_deref() {
        Some("fn") => Some(Site::Function),
        Some("const" | "static") if typed && !in_type => Some(Site::Constant),
        Some("let") => Some(Site::Binding),
        Some("for") if text(body.get(index + 2)).as_deref() == Some("in") => Some(Site::Binding),
        Some("struct" | "enum" | "union" | "trait" | "type" | "mod") => Some(Site::Other),
        Some(_) | None => None,
    };
    if declared.is_some() {
        return declared;
    }
    let starts_variant = matches!(before(1), None | Some(Flat::Open(_) | Flat::Close))
        || previous.as_deref() == Some(",");
    match context {
        Context::Fields if typed => Some(Site::Field),
        Context::Parameters if typed => Some(Site::Binding),
        Context::Variants if starts_variant => Some(Site::Other),
        Context::Code | Context::Fields | Context::Parameters | Context::Variants => None,
    }
}

/// The tokens of a visibility fragment in a matcher: `$`, its name, `:` and `vis`.
const VISIBILITY_FRAGMENT_TOKENS: usize = 4;

/// The names of the metavariables that the matcher `tokens` declares as visibilities,
/// `$vis:vis`: in a body, `$vis` stands for a visibility, which declares no name. Walks the
/// nested groups with a stack, bounded by [`MACRO_TOKENS_MAX`]: `None` at the bound or past it.
pub(super) fn visibility_fragments(tokens: &TokenStream) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut stack = vec![tokens.clone().into_iter()];
    let mut window: Vec<TokenTree> = Vec::new();
    for _ in 0..MACRO_TOKENS_MAX {
        let Some(rest) = stack.last_mut() else {
            return Some(found);
        };
        let Some(token) = rest.next() else {
            let _: Option<token_stream::IntoIter> = stack.pop();
            window.clear();
            continue;
        };
        if let TokenTree::Group(group) = &token {
            stack.push(group.stream().into_iter());
            window.clear();
            continue;
        }
        window.push(token);
        if window.len() > VISIBILITY_FRAGMENT_TOKENS {
            let _: TokenTree = window.remove(0);
        }
        if let [
            ..,
            TokenTree::Punct(dollar),
            TokenTree::Ident(name),
            TokenTree::Punct(colon),
            TokenTree::Ident(kind),
        ] = window.as_slice()
            && dollar.as_char() == '$'
            && colon.as_char() == ':'
            && kind == "vis"
        {
            found.push(name.to_string());
        }
    }
    None
}

/// The match arms of a `macro_rules!` body that expands to them, `a => 1, b => 2`.
pub(super) fn match_arms(input: ParseStream<'_>) -> syn::Result<Vec<syn::Arm>> {
    let mut arms = Vec::new();
    for _ in 0..MACRO_TOKENS_MAX {
        if input.is_empty() {
            return Ok(arms);
        }
        arms.push(input.parse()?);
    }
    Err(input.error("too many match arms to read"))
}

/// Upper bound on the steps of the walks of [`without_metavariables`] and
/// [`visibility_fragments`] over an arm's tokens: about one per token and one per group's end,
/// one for a `$name` pair; and of [`flatten`]'s, for [`passed_names`], over a matcher, a call
/// or a body. An arm or a call whose walk needs more is reported, not skipped, and so is one
/// whose [`flatten`] or [`visibility_fragments`] walk needs exactly as many.
pub(super) const MACRO_TOKENS_MAX: u32 = 100_000;

/// A group of tokens that [`without_metavariables`] is rebuilding.
struct TokenFrame {
    /// The group's tokens still to read.
    rest: token_stream::IntoIter,
    /// The tokens written so far.
    written: Vec<TokenTree>,
    /// The group's delimiter and span; `None` for the outermost tokens and for a `$( .. )`
    /// repetition, whose tokens go into the enclosing group.
    group: Option<(Delimiter, Span)>,
    /// True after a repetition closed in this group: its separator and its operator (`*`, `+`
    /// or `?`) are dropped.
    after_repetition: bool,
}

impl TokenFrame {
    /// A frame that reads `tokens` into `group`.
    fn new(tokens: TokenStream, group: Option<(Delimiter, Span)>) -> Self {
        Self { rest: tokens.into_iter(), written: Vec::new(), group, after_repetition: false }
    }
}

/// `tokens` of a `macro_rules!` body as plain Rust: `$name` becomes `name`, a `$name` among
/// `visibilities` goes, and `$( .. ) sep op` becomes what it repeats, once. Walks the nested groups
/// with a stack, so it is bounded by [`MACRO_TOKENS_MAX`]; beyond that it gives `None`.
pub(super) fn without_metavariables(
    tokens: TokenStream,
    visibilities: &[String],
) -> Option<TokenStream> {
    let mut stack = vec![TokenFrame::new(tokens, None)];
    for _ in 0..MACRO_TOKENS_MAX {
        let Some(frame) = stack.last_mut() else {
            break;
        };
        let after_repetition = frame.after_repetition;
        match frame.rest.next() {
            None => {
                let done = stack.pop().expect("the frame that ended is on the stack");
                let Some(parent) = stack.last_mut() else {
                    return Some(done.written.into_iter().collect());
                };
                if let Some((delimiter, span)) = done.group {
                    let mut group = Group::new(delimiter, done.written.into_iter().collect());
                    group.set_span(span);
                    parent.written.push(TokenTree::Group(group));
                } else {
                    parent.written.extend(done.written);
                    parent.after_repetition = true;
                }
            }
            Some(TokenTree::Punct(punct)) if after_repetition => {
                frame.after_repetition = !matches!(punct.as_char(), '*' | '+' | '?');
            }
            Some(TokenTree::Punct(punct)) if punct.as_char() == '$' => match frame.rest.next() {
                Some(TokenTree::Group(group)) => stack.push(TokenFrame::new(group.stream(), None)),
                Some(TokenTree::Ident(name)) if visibilities.iter().any(|vis| name == vis) => {}
                Some(named) => frame.written.push(named),
                None => frame.written.push(TokenTree::Punct(punct)),
            },
            Some(TokenTree::Group(group)) => {
                let delimited = Some((group.delimiter(), group.span()));
                stack.push(TokenFrame::new(group.stream(), delimited));
            }
            Some(other) => frame.written.push(other),
        }
    }
    None
}

/// An arm of a `macro_rules!` definition, or of a call such as `select!(a => { .. })`.
pub(super) struct ArrowArm {
    /// The tokens before the `=>`, since the previous arm's body: the rule's matcher.
    pub(super) matcher: TokenStream,
    /// The group that follows the `=>`.
    pub(super) body: TokenStream,
}

/// The arms in `tokens`: each group that follows a `=>`, paired with the tokens that precede
/// the arrow since the previous such group, so a body is read with its own matcher only.
pub(super) fn arrow_arms(tokens: &TokenStream) -> Vec<ArrowArm> {
    let mut arms = Vec::new();
    let mut preceding: Vec<TokenTree> = Vec::new();
    let mut after_arrow = false;
    let mut previous_equals = false;
    for token in tokens.clone() {
        let is_arrow_end =
            previous_equals && matches!(&token, TokenTree::Punct(punct) if punct.as_char() == '>');
        previous_equals = matches!(&token, TokenTree::Punct(punct) if punct.as_char() == '=');
        if after_arrow && let TokenTree::Group(group) = &token {
            let matcher = mem::take(&mut preceding).into_iter().collect();
            arms.push(ArrowArm { matcher, body: group.stream() });
        } else {
            preceding.push(token);
        }
        after_arrow = is_arrow_end;
    }
    arms
}

#[cfg(test)]
mod tests {
    use std::panic;
    use std::path::Path;

    use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
    use syn::visit::Visit;

    use super::{
        AliasFinder, Aliases, AssertionShape, Site, TOKEN_GROUPS_MAX, arrow_arms, assertion_shape,
        assertion_shapes, condition_identifiers, findings, has_loop, passed_names, sequences,
        sequences_within, unrolled_repetitions,
    };

    fn names(idents: &[&proc_macro2::Ident]) -> Vec<String> {
        idents.iter().map(ToString::to_string).collect()
    }

    /// The path starts and the macro calls in `text`, at any depth, each list sorted.
    fn found(text: &str) -> (Vec<String>, Vec<String>) {
        let stream: TokenStream = text.parse().unwrap();
        let mut path_starts = Vec::new();
        let mut macro_calls = Vec::new();
        for sequence in sequences(stream) {
            let findings = findings(&sequence);
            path_starts.extend(names(&findings.path_starts));
            macro_calls.extend(names(&findings.macro_calls));
        }
        path_starts.sort();
        macro_calls.sort();
        (path_starts, macro_calls)
    }

    /// The rule and line of each `callbacks-last` report on the Rust source `text`.
    fn fires(text: &str) -> Vec<(&'static str, u32)> {
        let path = Path::new("xtask/src/example.rs");
        let report =
            super::super::rust_source::check(path, text, super::super::Scope::of_path(path));
        let violations = report.violations.iter();
        let callbacks = violations.filter(|violation| violation.rule == "callbacks-last");
        callbacks.map(|violation| (violation.rule, violation.line)).collect()
    }

    // Goal: `callbacks-last` reads a parameter's type through the type aliases that the file
    // declares outside function bodies, by the path written from the function's module, through
    // other aliases and wrappers, in a bounded walk; an alias of no callback or of another
    // module is none, and an alias's type names no generic of the function or alias.
    #[test]
    fn callbacks_last_rule_reads_the_file_s_aliases() {
        let second = [("callbacks-last", 2)];
        let boxed = "type Visit = Box<dyn Fn(u32)>;\nfn walk(visit: Visit, depth: u32) {}";
        assert_eq!(fires(boxed), second, "the issue's alias of a boxed callback");
        let generic = "type Visit<T> = fn(T);\nfn walk(visit: Visit<u32>, depth: u32) {}";
        assert_eq!(fires(generic), second, "an alias with generic arguments");
        let wrapped = "type Visit = fn();\nfn walk(visit: Option<&Visit>, depth: u32) {}";
        assert_eq!(fires(wrapped), second, "an alias inside wrappers");
        let paths = "mod m { pub type Visit = fn(); }\nfn walk(visit: m::Visit, depth: u32) {}";
        assert_eq!(fires(paths), second, "a path to an alias in an inline module");
        let above = "type Visit = fn();\nmod m {\nfn walk(visit: super::Visit, depth: u32) {}\n}";
        assert_eq!(fires(above), [("callbacks-last", 3)], "a path up to an alias");
        let chained = "type Inner = dyn FnMut();\ntype Visit = &'static Inner;\n\
                       fn walk(visit: Visit, depth: u32) {}";
        assert_eq!(fires(chained), [("callbacks-last", 3)], "an alias of an alias");
        let none: [(&str, u32); 0] = [];
        let count = "type Count = u32;\nfn walk(count: Count, visit: fn()) {}";
        assert_eq!(fires(count), none, "an alias of a type that is no callback");
        let last = "type Visit = fn();\nfn walk(depth: u32, visit: Visit) {}";
        assert_eq!(fires(last), none, "an aliased callback that comes last");
        let local = "fn walk() { type Visit = fn(); }\nfn run(visit: Visit, depth: u32) {}";
        assert_eq!(fires(local), none, "an alias inside a body is local to it");
        let cycle = "type First = Second;\ntype Second = First;\nfn walk(a: First, b: u32) {}";
        assert_eq!(fires(cycle), none, "aliases that name each other end the bounded walk");
        let deep = "type Visit = &&&&&&&fn();\nfn walk(visit: Visit, depth: u32) {}";
        assert_eq!(fires(deep), none, "the aliases count toward the bound on wrappers");
        let other = "fn walk(visit: fn(), count: Count) {}\nmod m { pub type Count = fn(); }";
        assert_eq!(fires(other), [("callbacks-last", 1)], "an alias of another module");
        let bound = "type Wrap = Box<F>;\nfn walk<F: Fn()>(visit: F, wrap: Wrap) {}";
        assert_eq!(fires(bound), second, "an alias's type names no generic of the function");
        let hold = "type Visit = fn();\ntype Hold<Visit> = Option<Visit>;\n\
                    fn walk(visit: fn(), hold: Hold<u32>) {}";
        assert_eq!(fires(hold), [("callbacks-last", 3)], "nor its own type parameter");
    }

    // Goal: where Rust's reading of a name is not certain, `callbacks-last` reads no alias, so
    // it reports a callback before a parameter that Rust may read as something else: a struct,
    // enum, union, trait or module, or what a macro, a derive or an attribute may declare,
    // beside a glob; a `use` of the name or a glob; an item beside an alias; a generic of the
    // function, also at the start of a path; a block's own item; a macro's body; and a
    // `crate::` path, written or imported. Nor does it read a name that two aliases of the
    // file share, which it does not tell apart.
    #[test]
    fn callbacks_last_rule_reads_no_alias_rust_may_shadow() {
        let second = [("callbacks-last", 2)];
        let shadowed = "type Visit = fn();\nmod m {\nuse super::*;\nstruct Visit;\n\
                        fn walk(visit: fn(), item: Visit) {}\n}";
        assert_eq!(fires(shadowed), [("callbacks-last", 5)], "a struct shadows a glob's alias");
        let enumerated = shadowed.replace("struct Visit;", "enum Visit {}");
        assert_eq!(fires(&enumerated), [("callbacks-last", 5)], "and so does an enum");
        let macro_item = shadowed.replace("struct Visit;", "make!(Visit);");
        assert_eq!(fires(&macro_item), [("callbacks-last", 5)], "a macro may declare one");
        let derived = shadowed.replace("struct Visit;", "#[derive(Make)]\nenum Kind {}");
        assert_eq!(fires(&derived), [("callbacks-last", 6)], "and so may a derive");
        let marked = shadowed.replace("struct Visit;", "#[make]\nfn other() {}");
        assert_eq!(fires(&marked), [("callbacks-last", 6)], "or an attribute");
        let module_marked = shadowed.replace("struct Visit;", "#[make]\nmod x {}");
        assert_eq!(fires(&module_marked), [("callbacks-last", 6)], "also on a module");
        let unread = "mod y {\npub type Visit = fn();\n}\nuse y::*;\nuse crate::z::Visit;\n\
                      fn walk(visit: fn(), item: Visit) {}";
        assert_eq!(fires(unread), [("callbacks-last", 6)], "a named import shadows a glob");
        let unioned = shadowed.replace("struct Visit;", "union Visit { a: u32 }");
        assert_eq!(fires(&unioned), [("callbacks-last", 5)], "a union shadows a glob's alias");
        let traited = shadowed.replace("struct Visit;", "trait Visit {}");
        assert_eq!(fires(&traited), [("callbacks-last", 5)], "and so does a trait");
        let used = "mod m { pub type Visit = fn(); }\nuse m::Visit;\n\
                    fn walk(visit: fn(), item: Visit) {}";
        assert_eq!(fires(used), [("callbacks-last", 3)], "a `use` of the name is not followed");
        let globbed = used.replace("use m::Visit;", "use m::*;");
        assert_eq!(fires(&globbed), [("callbacks-last", 3)], "nor is a glob");
        let shared = "type Visit = fn();\nmod tests { type Visit = u32; }\n\
                      fn walk(visit: fn(), item: Visit) {}";
        assert_eq!(fires(shared), [("callbacks-last", 3)], "a name that two aliases share");
        let shadowing = "type T = fn();\nfn walk<T: Clone>(visit: fn(), item: T) {}";
        assert_eq!(fires(shadowing), second, "a generic of the function shadows an alias");
        let body = "type Visit = fn();\nfn outer() {\nstruct Visit;\n\
                    fn walk(visit: fn(), item: Visit) {}\n}";
        assert_eq!(fires(body), [("callbacks-last", 4)], "a body reads no alias");
        let constant = body.replace("fn outer() {", "const _: () = {").replace("\n}", "\n};");
        assert_eq!(fires(&constant), [("callbacks-last", 4)], "nor does any other block");
        let associated = "trait Tr { type Out; }\nmod T { pub type Out = fn(); }\n\
                          fn walk<T: Tr>(visit: fn(), item: T::Out) {}";
        assert_eq!(fires(associated), [("callbacks-last", 3)], "a path from a generic");
        let expanded = "type Visit = fn();\nmacro_rules! make {\n() => {\n\
                        fn walk(visit: fn(), item: Visit) {}\n};\n}";
        assert_eq!(fires(expanded), [("callbacks-last", 4)], "a macro's body reads no alias");
        let gated = "#[cfg(a)]\ntype Visit = fn();\n#[cfg(not(a))]\nstruct Visit;\n\
                     fn walk(visit: fn(), item: Visit) {}";
        assert_eq!(fires(gated), [("callbacks-last", 5)], "an item beside an alias");
        let module = "mod y { pub mod a { pub type Visit = fn(); } }\nuse y::*;\nmod a;\n\
                      fn walk(visit: fn(), item: a::Visit) {}";
        assert_eq!(fires(module), [("callbacks-last", 4)], "a module shadows a glob's");
        let root =
            "mod m { pub type Visit = fn(); }\nfn walk(visit: fn(), item: crate::m::Visit) {}";
        assert_eq!(fires(root), second, "nor does a `crate::` path");
        let imported = "mod m { pub type Visit = fn(); }\nuse crate::m::Visit;\n\
                        fn walk(visit: fn(), item: Visit) {}";
        assert_eq!(fires(imported), [("callbacks-last", 3)], "or a `use` of one");
    }

    // Goal: `callbacks-last` reads no alias that another configuration or a `use` may replace,
    // since Rust may read another item there: a gated alias beside a macro's item or a gated
    // `use`, a `use` with a leading `::` beside a glob, a module under two `cfg`s, a gated
    // module beside a `use` of its name, two gated `use` items of a name, and a gated `use`
    // beside a gated glob, and an attribute on a module around it; nor a name aliased in two
    // modules, which it does not tell apart.
    #[test]
    fn callbacks_last_rule_reads_no_alias_another_item_may_replace() {
        let walk = "fn walk(visit: fn(), item: Visit) {}";
        let reported = |line| [("callbacks-last", line)];
        let made = format!(
            "mod p {{\n#[cfg(a)]\ntype Visit = fn();\n#[cfg(not(a))]\nmake!(struct Visit;);\n\
             {walk}\n}}"
        );
        assert_eq!(fires(&made), reported(6), "a gated alias beside a macro's item");
        let imported = format!(
            "mod p {{\n#[cfg(test)]\nuse other::Visit;\n#[cfg(not(test))]\ntype Visit = fn();\n\
             {walk}\n}}"
        );
        assert_eq!(fires(&imported), reported(6), "a gated alias beside a gated `use`");
        let leaving =
            format!("mod m {{ pub type Visit = fn(); }}\nuse m::*;\nuse ::x::Visit;\n{walk}");
        assert_eq!(fires(&leaving), reported(4), "a `use` with a leading `::` beside a glob");
        let switched = "mod other { pub type Visit = u32; }\n#[cfg(a)]\n\
                        mod m { pub type Visit = fn(); }\n#[cfg(not(a))]\n\
                        mod m { pub use super::other::*; }\n\
                        fn run(callback: fn(), item: m::Visit) {}";
        assert_eq!(fires(switched), reported(6), "a module under two `cfg`s");
        let replaced = "mod unix { pub mod imp { pub type Visit = u32; } }\n#[cfg(windows)]\n\
                        mod imp { pub type Visit = fn(); }\n#[cfg(not(windows))]\n\
                        use unix::imp;\nfn run(callback: fn(), item: imp::Visit) {}";
        assert_eq!(fires(replaced), reported(6), "a gated module beside a `use` of its name");
        let exclusive = "mod unix { pub type Visit = fn(); }\n\
                         mod windows { pub type Visit = u32; }\n#[cfg(not(unix))]\n\
                         use windows::Visit;\n#[cfg(unix)]\nuse unix::Visit;\n\
                         fn run(callback: fn(), item: Visit) {}";
        assert_eq!(fires(exclusive), reported(7), "two gated `use` items of the name");
        let beside_glob = format!(
            "mod m {{ pub type Visit = fn(); }}\nmod n {{}}\n#[cfg(a)]\nuse m::Visit;\n\
             #[cfg(not(a))]\nuse n::*;\n{walk}"
        );
        assert_eq!(fires(&beside_glob), reported(7), "a gated `use` beside a gated glob");
        let several = "mod a { pub type Count = fn(); }\nmod b {\npub type Count = u32;\n\
                       pub fn tally(visit: fn(), count: Count) {}\n}";
        assert_eq!(fires(several), reported(4), "a name aliased in two modules");
        let attributed = "#[my_attr]\nmod a { pub mod b { pub type Visit = fn(); } }\n\
                          fn run(callback: fn(), item: a::b::Visit) {}";
        assert_eq!(fires(attributed), reported(3), "an attribute on a module around it");
    }

    // Goal: `callbacks-last` reads an alias only where nothing else can take its name as far as
    // the file shows, since under another configuration, or through what a macro or a `use`
    // brings in, Rust may read another item there: a `cfg` or `cfg_attr` on the alias, its path
    // declared twice, another item of its name, a macro or a derive in its module or in one
    // around it, or a `use` of its name or of a module on its path, with a leading `::` too,
    // makes it read no alias. Each is pinned alone, but a `cfg_attr` on the alias, which is
    // also an attribute in its module that may declare an item. A `macro_rules!` definition,
    // which declares no item where it stands, still lets an alias be read, unless an attribute
    // on it, such as a `cfg_attr`, may declare one.
    #[test]
    fn callbacks_last_rule_reads_only_an_alias_nothing_else_can_take() {
        let walk = "fn walk(visit: fn(), item: Visit) {}";
        let reported = |line| [("callbacks-last", line)];
        let gated = format!("#[cfg(a)]\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&gated), reported(3), "a `cfg` on the alias alone");
        let configured = format!("#[cfg_attr(a, doc = \"x\")]\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&configured), reported(3), "a `cfg_attr` on it");
        let macro_module =
            "mod m { pub type Visit = fn(); make!(); }\nfn walk(visit: fn(), item: m::Visit) {}";
        assert_eq!(fires(macro_module), reported(2), "a macro in the alias's module");
        let macro_around = "mod a {\nmake!();\npub mod b { pub type Visit = fn(); }\n}\n\
                            fn walk(visit: fn(), item: a::b::Visit) {}";
        assert_eq!(fires(macro_around), reported(5), "a macro in a module around it");
        let derived = format!("#[derive(Make)]\nstruct Kind;\ntype Visit = fn();\n{walk}");
        let marked = format!("#[make]\nfn other() {{}}\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&marked), reported(4), "an attribute in the alias's module");
        let derived_around = "#[derive(Make)]\nstruct Kind;\nmod m { pub type Visit = fn(); }\n\
                              fn walk(visit: fn(), item: m::Visit) {}";
        assert_eq!(fires(derived_around), reported(4), "a derive in a module around it");
        assert_eq!(fires(&derived), reported(4), "a derive in the alias's module");
        let beside = format!("use ::x::Visit;\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&beside), reported(3), "a `use` of its name");
        let on_path = "mod m { pub type Visit = fn(); }\nuse ::x::m;\n\
                       fn walk(visit: fn(), item: m::Visit) {}";
        assert_eq!(fires(on_path), reported(3), "a `use` of a module on its path");
        let twice = format!("type Visit = fn();\ntype Visit = u32;\n{walk}");
        assert_eq!(fires(&twice), reported(3), "its path declared twice");
        let item = format!("struct Visit;\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&item), reported(3), "another item of its name in its module");
        let plain = format!("#[derive(Clone)]\nstruct Kind;\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&plain), [], "an alias that nothing else can take is read");
        let defined = "type Visit = fn();\nmacro_rules! make { () => {} }\n\
                       fn walk(visit: Visit, depth: u32) {}";
        assert_eq!(fires(defined), reported(3), "beside a macro's definition, which declares none");
        let configured_definition =
            defined.replace("macro_rules!", "#[cfg_attr(a, make)]\nmacro_rules!");
        assert_eq!(fires(&configured_definition), [], "a `cfg_attr` on a definition");
        let marked_definition = defined.replace("macro_rules!", "#[make]\nmacro_rules!");
        assert_eq!(fires(&marked_definition), [], "an attribute on a definition");
    }

    // Goal: `callbacks-last` reads no alias in a file that holds, anywhere outside function
    // bodies, a glob `use` or a `mod` item with an attribute other than a doc comment, since
    // either may bring in another item of the name. A test module, whose attributes are exactly
    // `#[cfg(test)]` and doc comments, is left out of that scan, but no alias is read in it or
    // through a path into it.
    #[test]
    fn callbacks_last_rule_reads_no_alias_in_a_file_that_may_replace_it() {
        let walk = "fn walk(visit: fn(), item: Visit) {}";
        let reported = |line| [("callbacks-last", line)];
        let caller_glob = "type Visit = fn();\nmod m {\nuse ::x::*;\n\
                           fn walk(visit: fn(), item: super::Visit) {}\n}";
        assert_eq!(fires(caller_glob), reported(4), "a glob around the function");
        let alias_glob = "mod m {\nuse ::x::*;\npub type Visit = fn();\n}\n\
                          fn walk(visit: fn(), item: m::Visit) {}";
        assert_eq!(fires(alias_glob), reported(5), "a glob around the alias");
        let elsewhere = format!("mod m {{ use ::x::*; }}\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&elsewhere), reported(3), "a glob anywhere");
        let around = "#[cfg(a)]\nmod m { pub type Visit = fn(); }\n\
                      fn walk(visit: fn(), item: m::Visit) {}";
        assert_eq!(fires(around), reported(3), "a `cfg` on a module around the alias");
        let allowed = format!("#[allow(dead_code)]\nmod m {{}}\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&allowed), reported(4), "any other attribute on any module");
        let documented = format!("/// A module.\nmod m {{}}\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&documented), [], "a doc comment on a module is none");
        let left_out = format!(
            "#[cfg(test)]\nmod tests {{ use super::*; #[make] mod x {{}} }}\n\
             type Visit = fn();\n{walk}"
        );
        assert_eq!(fires(&left_out), [], "a test module is left out of the scan");
        let macro_use =
            format!("#[cfg(test)]\n#[macro_use]\nmod tests {{}}\ntype Visit = fn();\n{walk}");
        assert_eq!(fires(&macro_use), reported(5), "but not with another attribute");
        let into = "#[cfg(test)]\nmod tests { pub type Visit = fn(); }\n\
                    fn walk(visit: fn(), item: tests::Visit) {}";
        assert_eq!(fires(into), reported(3), "a path into a test module reads no alias");
        let inside = "type Visit = fn();\n#[cfg(test)]\nmod tests {\n\
                      fn walk(visit: fn(), item: super::Visit) {}\n}";
        assert_eq!(fires(inside), reported(4), "nor does a function inside one");
    }
    // Goal: `kernel-shape`'s readers of macro tokens: a condition credits the names it uses as
    // values, a range's bound included, but not a field, a method or the message; a loop is a
    // loop keyword, `for_each` or `try_for_each`, or a mutable iteration, at any depth.
    #[test]
    fn kernel_shape_readers_tell_values_and_loops() {
        let credited = |text: &str, operands| {
            let mut names = condition_identifiers(text.parse().unwrap(), operands);
            names.sort();
            names
        };
        assert_eq!(credited("a.len > b, \"{}\", c", 1), ["a", "b"], "no field, no message");
        assert_eq!(credited("(0..n).contains(&i), \"m\"", 1), ["i", "n"], "a range's bound");
        assert_eq!(credited("(0..=n).contains(&i)", 1), ["i", "n"], "an inclusive one");
        assert_eq!(credited("a, b.c(), \"{}\", d", 2), ["a", "b"], "two operands");
        let closure = "c.iter().all(|dt| dt.is_finite()) && x > 0.0";
        assert_eq!(credited(closure, 1), ["c", "x"], "a closure's parameter, where it is used");
        let moved = "c.iter().all(move |(dt, y)| dt < y)";
        assert_eq!(credited(moved, 1), ["c", "move"], "a `move` closure's pattern");
        assert_eq!(credited("Self::dt < f64::MAX", 1), ["Self", "f64"], "a path's later segment");
        let bound = "if let Some(dt) = c.first() { dt > &0.0 } else { true }";
        assert_eq!(credited(bound, 1), ["c", "else", "if", "true"], "a `let` pattern");
        assert_eq!(credited("a || b | c", 1), ["a", "b", "c"], "an or is no closure");
        let arms = "match c { Some(dt) if dt > y => true, None => { x > 0.0 } _ => z }";
        assert_eq!(credited(arms, 1), ["c", "match", "true", "x", "z"], "a `match` arm's pattern");
        let second = "match a { _ => true } == match b { dt => dt > 0.0 }";
        let nested = "if match c { dt => true } { x } else { y }";
        assert_eq!(credited(nested, 1), ["c", "else", "if", "match", "true"], "braces after arms");
        let bodies = "match { c } { Some(v) => if v > x { true } else { false } dt => dt > 0.0 }";
        let strict = ["if", "match", "true", "x"];
        assert_eq!(credited(bodies, 1), strict, "a block scrutinee, a comma-less `if` body");
        assert_eq!(credited(second, 1), ["a", "b", "match", "match", "true"], "every `match`");
        let matched = "matches!(c, Some(dt) if dt > x)";
        assert_eq!(credited(matched, 1), ["c", "if", "matches", "x"], "a `matches!` pattern");
        let looped = |text: &str| has_loop(text.parse().unwrap());
        assert!(looped("{ for v in y {} }"), "a loop keyword in a group");
        assert!(looped("y.iter().for_each(|v| f(v))"), "`for_each` as a method");
        assert!(looped("Iterator::try_for_each(y, g)"), "`try_for_each` by path");
        assert!(looped("y.chunks_exact_mut(2).count()"), "a mutable iteration");
        assert!(looped("y.into_iter().map(f).count()"), "`into_iter`");
        assert!(looped("IntoIterator::into_iter(y).count()"), "`into_iter` by path");
        assert!(looped("<[f64]>::iter_mut(y).count()"), "`iter_mut` by path");
        assert!(!looped("y.iter().map(f).count()"), "an iteration that only reads");
        assert!(!looped("iter_mut(y)"), "a function of that name is no method");
        assert!(!looped("(0..iter_mut).count()"), "nor a range's bound");
    }

    // Goal: every group at any depth is one sequence, and an empty stream is one empty sequence.
    #[test]
    fn sequences_cover_every_group() {
        let stream: TokenStream = "a (b [c] {d}) e".parse().unwrap();
        let mut lengths: Vec<usize> = sequences(stream).iter().map(Vec::len).collect();
        lengths.sort_unstable();
        assert_eq!(lengths, [1, 1, 3, 3], "the two inner groups, the outer group and the stream");
        assert_eq!(sequences(TokenStream::new()).len(), 1);
    }

    // Goal: the walk of [`sequences`] takes one round for each sequence and one more that
    // finds none left, so the stream and one group fit in three rounds.
    #[test]
    fn sequences_fit_one_round_more_than_they_hold() {
        let stream: TokenStream = "a (b)".parse().unwrap();
        assert_eq!(sequences_within(stream, 3).len(), 2, "the stream and its group");
    }

    // Goal: [`sequences`] walks in `TOKEN_GROUPS_MAX` rounds: a stream of one sequence fewer
    // is read, and one of that many panics. Only this test kills the mutants that move the
    // bound that `sequences` passes, `TOKEN_GROUPS_MAX - 1` and `TOKEN_GROUPS_MAX + 1`. It
    // builds just under four million empty groups: about a second, and 700 MB at its peak.
    #[test]
    fn sequences_stop_at_the_token_groups_bound() {
        let group = || TokenTree::Group(Group::new(Delimiter::Parenthesis, TokenStream::new()));
        let mut stream: TokenStream = (2..TOKEN_GROUPS_MAX).map(|_| group()).collect();
        let found = sequences(stream.clone()).len();
        assert_eq!(found, usize::try_from(TOKEN_GROUPS_MAX - 1).unwrap(), "the most it reads");
        stream.extend([group()]);
        let overrun = panic::catch_unwind(|| sequences(stream)).unwrap_err();
        let message = overrun.downcast_ref::<String>().unwrap();
        assert!(message.starts_with("4000000 or more token sequences"), "{message}");
    }

    // Goal: a stream of as many sequences as the walk has rounds panics.
    #[test]
    #[should_panic(expected = "2 or more token sequences in one stream")]
    fn sequences_panic_at_the_bound() {
        let stream: TokenStream = "a (b)".parse().unwrap();
        let _: Vec<Vec<TokenTree>> = sequences_within(stream, 2);
    }

    // Goal: an identifier starts a path when `::` follows it and no path segment precedes it.
    #[test]
    fn path_starts_are_found() {
        assert_eq!(found("libm::sqrt(x)").0, ["libm"]);
        assert_eq!(found("::libm::sqrt(x)").0, ["libm"], "a leading `::` still starts at libm");
        assert_eq!(found("1.0 + ::libm::sqrt(x)").0, ["libm"], "an operator is no path segment");
        assert_eq!(found("f(y, ::libm::sqrt(x))").0, ["libm"], "nor is a comma");
        assert_eq!(found("a + libm::sqrt(x)").0, ["libm"]);
        assert_eq!(found("f(1.0, (libm::sqrt(x)))").0, ["libm"], "inside nested groups");
        assert_eq!(found("kernels::libm::sqrt(x)").0, ["kernels"], "libm continues a path");
        assert_eq!(found("Vec::<f64>::new()").0, ["Vec"], "`>::` continues a path");
        assert_eq!(found("return libm::sqrt(x)").0, ["libm"], "an identifier before, no `::`");
        assert_eq!(found("a::b + c::d").0, ["a", "c"], "a path ends at its last segment");
        assert_eq!(found("libm").0, Vec::<String>::new(), "a lone identifier is no path");
        assert_eq!(found("x: libm").0, Vec::<String>::new(), "a single colon is no path");
    }

    // Goal: a macro invocation is an identifier, `!` and a group; `!=` is not one.
    #[test]
    fn macro_calls_are_found() {
        assert_eq!(found("debug_assert!(x > 0.0, \"positive\")").1, ["debug_assert"]);
        assert_eq!(found("core::debug_assert!(x)").1, ["debug_assert"]);
        assert_eq!(found("m! { a![1]; b!(2) }").1, ["a", "b", "m"]);
        assert_eq!(found("debug_assert != x").1, Vec::<String>::new());
        assert_eq!(found("!debug_assert").1, Vec::<String>::new());
    }

    /// The lines on which `assertion-shape` reports in the Rust source `text` at `path`.
    fn shape_lines_at(path: &str, text: &str) -> Vec<u32> {
        let file = syn::parse_file(text).unwrap();
        let violations = assertion_shapes(Path::new(path), &file);
        assert!(violations.iter().all(|violation| violation.rule == "assertion-shape"));
        violations.iter().map(|violation| violation.line).collect()
    }

    /// The lines on which `assertion-shape` reports in `body`, the body of a function.
    fn shape_lines(body: &str) -> Vec<u32> {
        shape_lines_at("xtask/src/a.rs", &format!("fn a() {{\n{body}\n}}\n"))
    }

    // Goal: an `assert!` or a `debug_assert!` whose condition is `==`, `!=` or `&&` at the top
    // is reported, on the line of its `!`, with the fix that suits its operator, also inside a
    // macro's tokens, where `$a` reads as `a`, a literal `'$'` stays, and a repetition with a
    // separator, at any depth, reads as written out twice, so one joined by `&&` is a
    // conjunction unless `||` is the top operator, and `[$($e),*]` is an array.
    #[test]
    fn assertion_shape_rule_fires() {
        let shape = |text: &str| assertion_shape(text.parse().unwrap());
        assert_eq!(shape("a == b, \"m\""), Some(AssertionShape::Equality));
        assert_eq!(shape("a.len() != b + 1"), Some(AssertionShape::Inequality));
        assert_eq!(shape("a && b && c, \"m {x}\""), Some(AssertionShape::Conjunction));
        assert_eq!(shape("a == b && c"), Some(AssertionShape::Conjunction), "`&&` binds last");
        assert_eq!(shape("x == y, \"{}\", a == b"), Some(AssertionShape::Equality));
        assert_eq!(shape("x == f64::MAX"), Some(AssertionShape::Equality), "not a literal");
        assert_eq!(shape("a == b || c"), None, "`||` is at the top");
        assert_eq!(shape("!(a && b)"), None, "a negation is at the top");
        assert_eq!(shape("(a == b)"), None, "parentheses are at the top");
        assert_eq!(shape("a <= b, \"a == b\""), None, "the message is no condition");
        assert_eq!(shape("x == 0.0"), None, "float literals are left to `float_cmp`");
        assert_eq!(shape("-1.5e3 != x"), None, "a negated float literal too");
        assert_eq!(shape("$a == $b"), None, "a condition that does not parse");
        assert_eq!(shape_lines("    assert!(a && b);"), [2]);
        assert_eq!(shape_lines("    core::assert!(\n        a == b,\n    );"), [2]);
        assert_eq!(shape_lines("    debug_assert!(a && b);\n    assert_eq!(a, b);"), [2]);
        assert_eq!(shape_lines("    core::debug_assert!(a != b, \"m\");"), [2]);
        assert_eq!(shape_lines("    debug_assert_eq!(a, b);\n    assert_ne!(a, b);"), []);
        let debug_rules = "macro_rules! m {\n    ($a:expr) => { debug_assert!($a == 1); };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", debug_rules), [2], "a debug_assert! in one");
        assert_eq!(shape_lines("    let f = |x| { assert!(x != 1); };"), [2], "in a closure");
        assert_eq!(shape_lines("    m!(1, assert!(a && b));"), [2], "in a macro's arguments");
        let inner = "    assert!(f(|x| {\n        assert!(x != 1);\n        x\n    }));";
        assert_eq!(shape_lines(inner), [3], "in another assertion's condition");
        let rules =
            "macro_rules! m {\n    ($a:expr) => {\n        assert!($a == 1, \"m\");\n    };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", rules), [3], "in a `macro_rules!` body");
        let repeated = "macro_rules! m {\n    ($($a:expr),*) => { assert!($($a)&&*); };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", repeated), [2], "a repetition joined by &&");
        let listed = "macro_rules! m {\n    ($($a:expr),*) => { assert!($($a)||*); };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", listed), [0_u32; 0], "one joined by ||");
        let under_or = "macro_rules! m {\n    ($x:expr, $($a:expr),*) => {\n        \
                        assert!($x || $($a)&&*, \"m\");\n    };\n}\n";
        let found = shape_lines_at("xtask/src/a.rs", under_or);
        assert_eq!(found, [0_u32; 0], "a && repetition under a top-level ||");
        let equal = "macro_rules! m {\n    ($($a:expr),*) => { assert!($($a)-* == 1); };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", equal), [2], "a difference compared");
        let shifted = unrolled_repetitions(&"$($a)<<=* == 1".parse().unwrap());
        assert!(!shifted.contains('*'), "a three-character separator is unrolled: {shifted}");
        assert_eq!(shifted.matches('a').count(), 2, "written out twice: {shifted}");
        let compound = unrolled_repetitions(&"$($a)*=* == 1".parse().unwrap());
        assert_eq!(compound.matches('a').count(), 2, "`*=` is a separator: {compound}");
        let message = "macro_rules! m {\n    ($($c:expr),*) => { assert!($($c)&&+, \"m\"); };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", message), [2], "with a message after it");
        let nested = "macro_rules! m {\n    ($x:expr, $($e:expr),*) => {\n        \
                      assert!($x == [$($e),*]);\n        assert!(f(&[$($e),*]) && $x);\n    \
                      };\n}\n";
        let in_groups = shape_lines_at("xtask/src/a.rs", nested);
        assert_eq!(in_groups, [3, 4], "repetitions inside groups are written out too");
        let sign = "macro_rules! m {\n    ($a:expr) => { assert!($a != '$', \"m\"); };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", sign), [2], "a literal `'$'` stays");
    }

    // Goal: the fix names the macro that the assertion uses: `assert_eq!` for an `assert!`,
    // `debug_assert_ne!` for a `debug_assert!`, and one `debug_assert!` per condition.
    #[test]
    fn assertion_shape_fix_names_the_macro() {
        let messages = |body: &str| -> Vec<String> {
            let text = format!("fn a() {{\n{body}\n}}\n");
            let file = syn::parse_file(&text).unwrap();
            let violations = assertion_shapes(Path::new("xtask/src/a.rs"), &file);
            violations.into_iter().map(|violation| violation.message).collect()
        };
        let plain = messages("    assert!(a == b);");
        assert!(plain[0].starts_with("write `assert_eq!(a, b, ..)`"), "{plain:?}");
        let debug = messages("    debug_assert!(a != b);\n    debug_assert!(a && b);");
        assert!(debug[0].starts_with("write `debug_assert_ne!(a, b, ..)`"), "{debug:?}");
        assert!(debug[0].contains("`debug_assert_ne!` is only"), "{debug:?}");
        assert!(debug[1].starts_with("write one `debug_assert!` per condition"), "{debug:?}");
        let nested = messages("    m!(debug_assert!(a == b));");
        assert!(nested[0].starts_with("write `debug_assert_eq!"), "{nested:?}");
    }

    // Goal: const contexts, where `assert_eq!` cannot run, and `lints/ui/` are exempt, and the
    // exemption ends with the const context.
    #[test]
    fn assertion_shape_exemptions_hold() {
        let none: [u32; 0] = [];
        let contexts = "const _: () = assert!(A == B);\nstatic S: () = assert!(A && B);\n\
                        const fn f() { assert!(A != B); }\n\
                        impl T { const C: () = assert!(A == B); const fn g() { assert!(A); } }\n\
                        fn h() { const { assert!(A == B) }; }\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", contexts), none);
        let after = "const fn f() {}\nfn g() { assert!(a == b); }\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", after), [2], "the exemption ends with f");
        assert_eq!(shape_lines_at("lints/ui/a.rs", "fn a() { assert!(a == b); }"), none);
    }

    /// The lines on which `target-cfg` reports in the Rust source `text` at `path`.
    fn platform_lines(path: &str, text: &str) -> Vec<u32> {
        let violations = super::platform_conditions(Path::new(path), text);
        assert!(violations.iter().all(|violation| violation.rule == "target-cfg"));
        violations.iter().map(|violation| violation.line).collect()
    }

    // Goal: a platform name in a `cfg` attribute, a `cfg_attr`'s condition, a `cfg!` or the
    // condition of a `cfg_select!` arm, but not its body, under `crates/` is reported on its own
    // line, once even when a `cfg` nests in a `cfg_attr`. `crates/kernels/src/math.rs` and paths
    // outside `crates/` are exempt, and `crates/solver/src/build_fields.rs` is checked too; other
    // conditions and names are not reported.
    #[test]
    fn target_configuration_rule_fires() {
        let none: [u32; 0] = [];
        let solver = "crates/solver/src/a.rs";
        assert_eq!(platform_lines(solver, "#[cfg(target_os = \"linux\")]\nfn a() {}\n"), [1]);
        assert_eq!(platform_lines(solver, "#![cfg(unix)]\n"), [1], "an inner attribute");
        assert_eq!(platform_lines(solver, "#[cfg(not(windows))]\nfn a() {}\n"), [1], "nested");
        let any = "#[cfg(any(\n    target_arch = \"x86_64\",\n    target_feature = \"avx\",\n))]\n";
        assert_eq!(platform_lines(solver, &format!("{any}fn a() {{}}\n")), [2, 3], "each name");
        let attr = "#[cfg_attr(target_family = \"unix\", inline)]\nfn a() {}\n";
        assert_eq!(platform_lines(solver, attr), [1], "a `cfg_attr`'s condition");
        let inner = "#[cfg_attr(test, cfg(target_endian = \"big\"))]\nfn a() {}\n";
        assert_eq!(platform_lines(solver, inner), [1], "a `cfg` inside a `cfg_attr`, once");
        let call = "fn a() -> bool {\n    cfg!(target_pointer_width = \"64\")\n}\n";
        assert_eq!(platform_lines(solver, call), [2], "a `cfg!`");
        let in_macro =
            "macro_rules! m {\n    () => {\n        #[cfg(unix)]\n        fn a() {}\n    };\n}\n";
        assert_eq!(platform_lines(solver, in_macro), [3], "in a macro body");
        let select = "fn a() -> u32 {\n    cfg_select! {\n        target_os = \"macos\" => { 1 }\n\
                      \x20       any(unix, test) => 2,\n        _ => { target_dir() }\n    }\n}\n";
        assert_eq!(platform_lines(solver, select), [3, 4], "each arm of a `cfg_select!`");
        assert_eq!(platform_lines(solver, "#[cfg(all(test, feature = \"x\"))]\nfn a() {}\n"), none);
        assert_eq!(platform_lines(solver, "fn a(target_dir: u32) -> u32 { target_dir }\n"), none);
        assert_eq!(platform_lines(solver, "fn a() { f(x, target_os) }\n"), none, "no `cfg`");
        let feature = "const F: bool = cfg!(target_feature = \"avx\");\n";
        assert_eq!(platform_lines("crates/kernels/src/math.rs", feature), none);
        let fields = "crates/solver/src/build_fields.rs";
        assert_eq!(platform_lines(fields, feature), [1], "a feature outside the table");
        assert_eq!(platform_lines("crates/kernels/src/update.rs", feature), [1]);
        assert_eq!(platform_lines("apps/taskui/src/headless.rs", feature), none);
        assert_eq!(platform_lines("xtask/src/hook.rs", feature), none);
    }

    // Goal: a platform condition in a doctest's code is reported at its line of the doc comment,
    // in outer, inner and block doc comments and on hidden lines, but not in a fence that rustdoc
    // does not compile, in inline code, in `crates/kernels/src/math.rs` or outside `crates/`.
    #[test]
    fn target_configuration_rule_reads_doctests() {
        let none: [u32; 0] = [];
        let solver = "crates/solver/src/a.rs";
        let doctest =
            "/// Text.\n///\n/// ```\n/// #[cfg(unix)]\n/// fn a() {}\n/// ```\nfn f() {}\n";
        assert_eq!(platform_lines(solver, doctest), [4]);
        let hidden = "/// ```rust\n/// # #[cfg(windows)]\n/// # fn a() {}\n/// ```\nfn f() {}\n";
        assert_eq!(platform_lines(solver, hidden), [2], "a hidden line");
        let inner = "//! ```no_run\n//! let a = cfg!(target_os = \"linux\");\n//! ```\n";
        assert_eq!(platform_lines(solver, inner), [2], "an inner doc comment");
        let block = "/**\n```\nconst A: bool = cfg!(unix);\n```\n*/\nfn f() {}\n";
        assert_eq!(platform_lines(solver, block), [3], "a block doc comment");
        let starred =
            "/**\n * Text.\n *\n * ```\n * #[cfg(unix)]\n * fn a() {}\n * ```\n */\nfn f() {}\n";
        assert_eq!(platform_lines(solver, starred), [5], "a block comment's column of `*`");
        let nested = "impl A {\n    /// ```\n    /// #[cfg(unix)]\n    /// fn a() {}\n    /// ```\n\
                      \x20   fn f() {}\n}\n";
        assert_eq!(platform_lines(solver, nested), [3], "in an `impl` block");
        let text = "/// ```text\n/// #[cfg(unix)]\n/// ```\nfn f() {}\n";
        assert_eq!(platform_lines(solver, text), none, "a text fence");
        let ignored = "/// ```ignore\n/// #[cfg(unix)]\n/// ```\nfn f() {}\n";
        assert_eq!(platform_lines(solver, ignored), none, "an ignored fence");
        let prose = "/// `#[cfg(unix)]` is prose.\nfn f() {}\n";
        assert_eq!(platform_lines(solver, prose), none, "inline code");
        assert_eq!(platform_lines("crates/kernels/src/math.rs", doctest), none, "math.rs");
        assert_eq!(platform_lines("xtask/src/a.rs", doctest), none, "outside `crates/`");
    }

    /// The lines of the file that hold the code of each doctest in `text`.
    fn doctest_lines(text: &str) -> Vec<Vec<usize>> {
        let stream = text.parse::<TokenStream>().expect("the case tokenises");
        let found = super::doctests(stream);
        found.into_iter().map(|doctest| doctest.lines).collect()
    }

    // Goal: a doc comment is a run of doc attributes of one kind, inner or outer, with only
    // other attributes between them, so a fence never closed runs to the end of its comment and
    // no further; escaped line breaks lie on their string's line; code that does not tokenise
    // is no doctest; a backtick fence closes with at least as many backticks, and a line that
    // starts with inline code opens none; hidden lines lose their `# ` mark.
    #[test]
    fn doctests_are_the_fenced_code_of_doc_comments() {
        let unclosed =
            "/// ```\n/// let a = 1;\nfn f() {}\n/// ```\n/// let b = 2;\n/// ```\nfn g() {}\n";
        assert_eq!(doctest_lines(unclosed), [vec![2], vec![5]], "each comment on its own");
        let split = "/// ```\n#[inline]\n/// let a = 1;\n/// ```\nfn f() {}\n";
        assert_eq!(doctest_lines(split), [vec![3]], "another attribute between doc lines");
        let kinds = "//! ```\n//! let a = 1;\n/// let b = 2;\n/// ```\nfn f() {}\n";
        assert_eq!(doctest_lines(kinds), [vec![2]], "an inner comment ends at an outer one");
        let explicit = "#[doc = \"```\"]\n#[doc = \"let a = 1;\"]\n#[doc = \"```\"]\nfn f() {}\n";
        assert_eq!(doctest_lines(explicit), [vec![2]], "attributes written out");
        let escaped = "#[doc = \"```\\nlet a = 1;\\nlet b = 2;\\n```\"]\nfn f() {}\n";
        assert_eq!(doctest_lines(escaped), [vec![1, 1]], "escaped line breaks");
        let broken = "/// ```\n/// let a = \"open;\n/// ```\nfn f() {}\n";
        assert_eq!(doctest_lines(broken), Vec::<Vec<usize>>::new(), "code that does not tokenise");
        let inline = "/// ```a`b``` is inline.\n///\n/// ```\n/// let a = 1;\n/// ```\nfn f() {}\n";
        assert_eq!(doctest_lines(inline), [vec![4]], "a line that starts with inline code");
        let open = super::opening_fence("````").expect("four backticks open a fence");
        assert!(!open.closes_at("```"), "a shorter fence is code");
        assert!(open.closes_at("`````"), "a longer fence closes it");
        assert!(!open.closes_at("~~~~"), "another character is code");
        assert!(!open.closes_at("```` rust"), "a fence with tags is code");
        assert_eq!(super::shown_line(" # use a::b;"), "use a::b;");
        assert_eq!(super::shown_line(" #"), "");
        assert_eq!(super::shown_line(" ##[derive(Debug)]"), "#[derive(Debug)]");
        assert_eq!(super::shown_line(" #[cfg(test)]"), " #[cfg(test)]", "an attribute is shown");
    }

    // Goal: a block comment loses its column of `*` as rustc's `beautify_doc_string` strips it:
    // only when every line left after the first and blank ends has spaces or tabs and then a
    // `*` at one column, or is blank and one longer than that column, and the `*` only when it
    // stands alone or before a space or a `*`. A comment of one line, as `///` and `//!` give,
    // and an attribute written out keep their text.
    #[test]
    fn block_comments_lose_their_column_of_stars() {
        let strip = |parts: Vec<&'static str>| super::without_star_column(parts);
        let column = strip(vec!["", " * a", " *", " * b", " "]);
        assert_eq!(column, ["", " a", "", " b", ""], "the column of `*` goes");
        assert_eq!(strip(vec!["", " * a", "  ", " * b"]), ["", " a", " ", " b"], "a blank line");
        assert_eq!(strip(vec!["", " *```", " *x"]), ["", "*```", "*x"], "a `*` before text");
        assert_eq!(strip(vec!["", " ** a", " * b"]), ["", "* a", " b"], "a `*` before a `*`");
        let unchanged = [
            vec!["", " * a", "", " * b"],
            vec!["", " * a", "   ", " * b"],
            vec!["", " * a", "  * b"],
            vec!["", " * a", " b"],
        ];
        for parts in unchanged {
            assert_eq!(strip(parts.clone()), parts, "a line breaks the column: {parts:?}");
        }
        let comment = "/**\n * ```\n * let a = 1;\n * ```\n */\nfn f() {}\n";
        assert_eq!(doctest_lines(comment), [vec![3]], "a comment");
        let none = Vec::<Vec<usize>>::new();
        let lines = "/// * ```\n/// let a = 1;\n/// ```\nfn f() {}\n";
        assert_eq!(doctest_lines(lines), none, "`///` lines keep their `*`");
        let written = "#[doc = \"\n * ```\n * let a = 1;\n * ```\n\"]\nfn f() {}\n";
        assert_eq!(doctest_lines(written), none, "an attribute written out");
    }

    // Goal: a fence's tags decide whether rustdoc compiles its block as `LangString::parse`
    // does on the stable toolchain ([`super::compiles_block`]): `custom`, or an unknown tag
    // without the mark of a Rust tag at the end, makes it not Rust, and `ignore` without
    // `ignore-<target>` skips it.
    #[test]
    fn doctests_are_the_fences_that_rustdoc_compiles() {
        let fence = |line: &str| super::opening_fence(line).map(|open| open.compiled);
        assert_eq!(fence("```"), Some(true));
        assert_eq!(fence("~~~~ rust, no_run"), Some(true), "tildes and several tags");
        assert_eq!(fence("```should_panic"), Some(true));
        assert_eq!(fence("```compile_fail,edition2021"), Some(true), "compiled to fail");
        assert_eq!(fence("```test_harness"), Some(true));
        assert_eq!(fence("```standalone_crate"), Some(true));
        assert_eq!(fence("```rust,standalone_crate"), Some(true));
        assert_eq!(fence("```compile_fail,E0277"), Some(true), "an error code after a Rust tag");
        assert_eq!(fence("```rust,unknown"), Some(true), "an unknown tag after `rust`");
        assert_eq!(fence("```ignore-windows"), Some(true), "ignored on one target only");
        assert_eq!(fence("```ignore,ignore-windows"), Some(true), "`ignore-<target>` overrides");
        assert_eq!(fence("```edition2024"), Some(true), "an edition alone");
        assert_eq!(fence("```rust2021"), Some(true), "rustdoc only warns of `rust<edition>`");
        assert_eq!(fence("```text,rust2021"), Some(false), "`rust<edition>` is no Rust tag");
        assert_eq!(fence("```rustfuture"), Some(true), "the future edition");
        assert_eq!(fence("```rust (a comment)"), Some(true), "a comment after `rust`");
        assert_eq!(fence("```(a comment) no_run"), Some(true), "a comment holds no tags");
        assert_eq!(fence("```text ( rust )"), Some(false), "nor does it make a block Rust");
        assert_eq!(fence("```{.class} ignore"), Some(false), "an attribute block holds no tags");
        assert_eq!(fence("```text{.class}"), Some(true), "a word before a block is dropped");
        assert_eq!(fence("```rust text)"), Some(false), "an error makes no block Rust");
        assert_eq!(fence("```text"), Some(false));
        assert_eq!(fence("```text,edition2021"), Some(false), "an edition is no Rust tag");
        assert_eq!(fence("```E0277,compile_fail"), Some(false), "an unknown tag first");
        assert_eq!(fence("```unknown,no_run"), Some(false), "`no_run` after an unknown tag");
        assert_eq!(fence("```rust,unknown,no_run"), Some(false), "`no_run` unsets `rust`");
        assert_eq!(fence("```rust,ignore"), Some(false), "ignored");
        assert_eq!(fence("```rust,custom"), Some(false), "custom");
        assert_eq!(fence("``"), None, "two marks");
        assert_eq!(fence("let a = 1;"), None);
    }

    // Goal: a fence's tags are read as rustdoc's `TagIterator` reads them, as the pinned rustdoc
    // was seen to: a comment `(..)` and an attribute block `{..}` hold no tags, a string is one
    // tag, a word directly before a `{` is dropped, and an error, such as a stray character or a
    // comment, block or string never closed, gives no tags at all.
    #[test]
    fn fence_tags_are_read_as_rustdoc_reads_them() {
        let tags = super::fence_tags;
        assert_eq!(tags("rust, no_run\tignore"), Some(vec!["rust", "no_run", "ignore"]));
        assert_eq!(tags("(a comment) no_run"), Some(vec!["no_run"]), "a comment");
        assert_eq!(tags("text ( rust )"), Some(vec!["text"]), "a comment's words");
        assert_eq!(tags("text(c)rust"), Some(vec!["text", "rust"]), "a comment between words");
        assert_eq!(tags("{.class} no_run"), Some(vec!["no_run"]), "an attribute block");
        let attributes = "{a=b c=\"d e\" .f} text";
        assert_eq!(tags(attributes), Some(vec!["text"]), "attributes and a class");
        assert_eq!(tags("text{.x}"), Some(vec![]), "a word before a block is dropped");
        assert_eq!(tags("\"text\"{.x}"), Some(vec!["text"]), "a string before a block is kept");
        assert_eq!(tags("text \"a,b\""), Some(vec!["text", "a,b"]), "a string is one tag");
        assert_eq!(tags("text$ a;b"), Some(vec!["text$", "a;b"]), "characters inside a word");
        let broken = [
            "$ text",
            "text \"",
            "rust (",
            "rust {",
            "rust text)",
            "(a (b) c) rust",
            "rust \u{e9}",
            "text=rust",
            "text\"rust\"",
            "\"rust\"text",
            "text {rust}",
            "{.} text",
            "{.x(c)} text",
            "{a==b} text",
            "{\"\"=b} text",
            "{a=\"\"} text",
            "{ a = b } text",
        ];
        for text in broken {
            assert_eq!(tags(text), None, "an error: {text}");
        }
    }

    // Goal: the fenced blocks of a comment are found as its doctests are, in list items and
    // block quotes too, each from its opening fence to its closing one, compiled or not; a
    // fence that nothing closes, or that its container's end leaves open, and an indented
    // block, are none.
    #[test]
    fn fenced_code_lines_are_the_closed_fenced_blocks() {
        let fenced = |text: &str| {
            let lines = text.lines().enumerate().map(|(index, line)| (index + 1, line.to_owned()));
            let found = super::fenced_code_lines(&lines.collect::<Vec<_>>());
            found.iter().map(|block| (*block.start(), *block.end())).collect::<Vec<_>>()
        };
        assert_eq!(fenced(" Text:\n ```\n a\n ```\n Text."), [(2, 4)], "at the start of a line");
        assert_eq!(fenced(" - ```\n   a\n   ```"), [(1, 3)], "in a list item");
        assert_eq!(fenced(" > ~~~text\n > a\n > ~~~\n >\n > ```\n > ```"), [(1, 3), (5, 6)]);
        assert_eq!(fenced(" 1. Text\n\n    ```\n    a\n    ```"), [(3, 5)], "an item's paragraph");
        let none = Vec::<(usize, usize)>::new();
        assert_eq!(fenced(" ```\n a"), none, "a fence that nothing closes");
        assert_eq!(fenced(" > ```\n > a\n\n ```"), none, "nor the quote's end");
        assert_eq!(fenced(" - ```\n a\n ```"), none, "nor the item's end");
        assert_eq!(fenced(" Text:\n\n     ```\n     a\n     ```"), none, "an indented block");
        let footnote = " Text[^n].\n\n [^n]: Note.\n\n     ```\n     a\n     ```";
        assert_eq!(fenced(footnote), [(5, 7)], "in a footnote definition");
    }

    // Goal: an HTML block holds raw text, so no fence opens inside it, as the pinned rustdoc
    // reads one: a comment, a processing instruction, a declaration, a `CDATA` section or a
    // `pre`, `script`, `style` or `textarea` tag runs to the line that holds its end, matched in
    // its case; a block tag, in any case, or a whole tag
    // alone on its line runs to a blank line; and only that last kind cannot interrupt a
    // paragraph. A block in a container ends with it, as no HTML line is lazy.
    #[test]
    fn html_blocks_hold_no_code() {
        let fenced = |text: &str| {
            let lines = text.lines().enumerate().map(|(index, line)| (index + 1, line.to_owned()));
            let found = super::fenced_code_lines(&lines.collect::<Vec<_>>());
            found.iter().map(|block| *block.start()).collect::<Vec<_>>()
        };
        let none = Vec::<usize>::new();
        let details = " <details>\n <summary>Sum</summary>\n > ```\n > a\n > ```\n </details>";
        assert_eq!(fenced(details), none, "a block tag, to a blank line");
        assert_eq!(fenced(" <details>\n\n > ```\n > a\n > ```"), [3], "after the blank line");
        assert_eq!(fenced(" <DIV class=\"a\"\n ```\n a\n ```"), none, "in any case, unclosed");
        assert_eq!(fenced(" - <div>\n   ```\n   a\n   ```"), none, "in a list item");
        assert_eq!(fenced(" > <div>\n > a\n ```\n b\n ```"), [3], "it ends with its quote");
        assert_eq!(fenced(" > Text\n <div>\n ```\n a\n ```"), none, "it interrupts lazily");
        let comment = " <!--\n - ```\n   a\n   ```\n -->\n ```\n b\n ```";
        assert_eq!(fenced(comment), [6], "a comment, to `-->`");
        assert_eq!(fenced(" Text\n <!-- c\n ```\n a\n ```\n -->"), none, "it interrupts");
        assert_eq!(fenced(" <!-- c -->\n ```\n a\n ```"), [2], "a comment on its line alone");
        let instruction = " <?php\n ```\n a\n ```\n ?>\n ```\n b\n ```";
        assert_eq!(fenced(instruction), [6], "a processing instruction, to `?>`");
        assert_eq!(fenced(" <!X\n ```\n a\n ```\n >\n ```\n b\n ```"), [6], "a declaration");
        assert_eq!(fenced(" <pre>\n ```\n a\n ```\n </pre>"), none, "a `pre` tag");
        for tag in ["script", "style", "textarea"] {
            let raw = format!(" <{tag}>\n ```\n a\n ```\n </{tag}>\n ```\n b\n ```");
            assert_eq!(fenced(&raw), [6], "a `{tag}` tag, to its closing tag");
        }
        let cdata = " <![CDATA[\n ```\n a\n ```\n ]]>\n ```\n b\n ```";
        assert_eq!(fenced(cdata), [6], "a `CDATA` section, to `]]>`");
        let upper = " <PRE>\n x\n </PRE>\n ```\n a\n ```";
        assert_eq!(fenced(upper), none, "its end is matched in its case");
        let tag = " <a href=\"x\" title='y' data-z=w/>\n ```\n a\n ```";
        assert_eq!(fenced(tag), none, "a whole tag alone");
        assert_eq!(fenced(" </pre>\n ```\n a\n ```"), none, "a closing tag alone");
        assert_eq!(fenced(" Text\n <span>\n ```\n a\n ```"), [3], "it does not interrupt");
        assert_eq!(fenced(" > Text\n <span>\n ```\n a\n ```"), [3], "nor lazily");
        assert_eq!(fenced(" <a href=>\n ```\n a\n ```"), [2], "a value is needed after `=`");
        assert_eq!(fenced(" <a\n ```\n a\n ```"), [2], "a tag closes on its line");
        assert_eq!(fenced(" <custom-tag>\n\n ```\n a\n ```"), [3], "to a blank line");
    }

    // Goal: code blocks are found as `CommonMark` finds them, which the pinned rustdoc was seen
    // to follow: an indented code block, unless its line would continue a paragraph; fences in
    // block quotes, list items and footnote definitions; and a line that does not continue its
    // containers closes them, unless it continues a paragraph lazily. The last case pins a known
    // limit of `doctests`: an HTML block is read as a paragraph, so a code block inside it is
    // read, although rustdoc does not compile it.
    #[test]
    fn doctests_are_the_code_blocks_of_markdown() {
        let none = Vec::<Vec<usize>>::new();
        let indented = "/// Text:\n///\n///     let a = 1;\n///\n///     let b = 2;\nfn f() {}\n";
        assert_eq!(doctest_lines(indented), [vec![3, 4, 5]], "an indented code block");
        let continued = "/// Text\n///     let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(continued), none, "an indented line continues a paragraph");
        let headings = "/// # Heading\n///     let a = 1;\n///\n/// Title\n/// =====\n\
                        ///     let b = 2;\nfn f() {}\n";
        assert_eq!(doctest_lines(headings), [vec![2, 3], vec![6]], "after headings");
        let quoted = "/// > ```\n/// > let a = 1;\n/// > ```\nfn f() {}\n";
        assert_eq!(doctest_lines(quoted), [vec![2]], "a fence in a block quote");
        let lazy = "/// > ```\n/// let a = 1;\n/// ```\n/// let b = 2;\nfn f() {}\n";
        assert_eq!(doctest_lines(lazy), [vec![4]], "a line without `>` closes the quote");
        let paragraph = "/// - Text\n/// continued\n///\n///     let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(paragraph), none, "a lazy line keeps the item open");
        let items = "/// - ```\n///   let a = 1;\n///\n///   let b = 2;\n///   ```\n\
                     /// 1. ```\n///    let c = 3;\n///    ```\n/// 2) ~~~\n///    let d = 4;\n\
                     ///    ~~~\nfn f() {}\n";
        assert_eq!(doctest_lines(items), [vec![2, 3, 4], vec![7], vec![10]], "list items");
        let outdented = "/// - ```\n/// let a = 1;\n/// ```\nfn f() {}\n";
        assert_eq!(doctest_lines(outdented), none, "a line less indented closes the item");
        let nested = "/// > - ```\n/// >   let a = 1;\n/// >   ```\n///\n/// -     let b = 2;\n\
                      fn f() {}\n";
        assert_eq!(doctest_lines(nested), [vec![2], vec![5]], "a quote's item; an item's code");
        let item_text = "/// - a\n///\n///     let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(item_text), none, "four columns are two inside the item");
        let numbered = "/// Text\n/// 2. ```\n///    let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(numbered), none, "only a 1 interrupts a paragraph");
        let sibling =
            "/// 1. Text.\n/// 2. ```\n///    let a = 1;\n///    ```\n///\n/// Prose.\nfn f() {}\n";
        assert_eq!(doctest_lines(sibling), [vec![3]], "any number starts a sibling item");
        let indented_sibling = "/// 1. Text.\n/// 3.     let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(indented_sibling), [vec![2]], "a sibling's indented code");
        let quoted_sibling = "/// > 1. a\n/// > 2. ```\n/// >    let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(quoted_sibling), [vec![3]], "a sibling item in a quote");
        let empty =
            "/// -\n///\n///      let a = 1;\n///\n/// -\n///   ```\n///   let b = 2;\nfn f() {}\n";
        assert_eq!(
            doctest_lines(empty),
            [vec![3, 4], vec![7]],
            "an empty item ends at a blank line"
        );
        let footnote = "/// Text[^n].\n///\n/// [^n]: Note.\n///\n///     Its text.\n///\n\
                        ///         let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(footnote), [vec![7]], "a footnote's text is four columns in");
        let definition = "/// Term\n/// : Its definition.\n///\n///     let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(definition), [vec![4]], "rustdoc's doctests know no `: ` lists");
        let html = "/// <div>\n/// ```\n/// let a = 1;\n/// ```\n/// </div>\nfn f() {}\n";
        assert_eq!(doctest_lines(html), [vec![3]], "an HTML block is read as a paragraph");
    }

    // Goal: a doc comment is unindented as rustdoc unindents it before it reads the Markdown:
    // each line loses the indentation of the least indented one, where a line written out
    // counts one column more than a doc comment's when the two kinds mix, and a final line
    // break of a fragment starts no line.
    #[test]
    fn doc_comments_are_unindented_as_rustdoc_does() {
        let none = Vec::<Vec<usize>>::new();
        let shared = "///   Text:\n///\n///       let a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(shared), [vec![3]], "four columns past the shared three");
        let tab = "/// Text:\n///\n/// \tlet a = 1;\nfn f() {}\n";
        assert_eq!(doctest_lines(tab), [vec![3]], "a tab reaches the fourth column");
        let written = "#[doc = \"Text\"]\n#[doc = \"\"]\n#[doc = \"    let a = 1;\"]\nfn f() {}\n";
        assert_eq!(doctest_lines(written), [vec![3]], "attributes written out");
        let mixed = "/// Text:\n///\n#[doc = \"    let a = 1;\"]\nfn f() {}\n";
        assert_eq!(doctest_lines(mixed), [vec![3]], "the space after `///` does not count");
        let deeper = "///  Text:\n///\n#[doc = \"    let a = 1;\"]\nfn f() {}\n";
        assert_eq!(doctest_lines(deeper), none, "a line written out loses one column less");
        let ending = "#[doc = \"Text\\n\"]\n#[doc = \"    let a = 1;\"]\nfn f() {}\n";
        assert_eq!(doctest_lines(ending), none, "a final line break starts no blank line");
    }

    // Goal: a doc attribute inside a `cfg_attr`, nested ones included, is read whatever its
    // condition, in the order of the file.
    #[test]
    fn doc_attributes_under_conditions_are_read() {
        let conditional = "#[cfg_attr(doctest, doc = \"```\")]\n#[cfg_attr(all(), \
                           cfg_attr(any(), doc = \"let a = 1;\"), doc = \"```\")]\nfn f() {}\n";
        assert_eq!(doctest_lines(conditional), [vec![2]], "conditional doc attributes");
        let ordered = "#[cfg_attr(all(), doc = \"```\", cfg_attr(all(), doc = \"let a = 1;\"), \
                       doc = \"```\")]\nfn f() {}\n";
        assert_eq!(doctest_lines(ordered), [vec![1]], "a nested one in its place");
        let other = "#[cfg_attr(all(), inline)]\n/// ```\n/// let a = 1;\n/// ```\nfn f() {}\n";
        assert_eq!(doctest_lines(other), [vec![3]], "another attribute under a condition");
    }

    // Goal: in `crates/solver/src/build_fields.rs`, `target_feature` passes only in a `cfg!` that
    // is a `("name", cfg!(..))` entry of the array that initialises the top-level
    // `const FEATURES`; one in another array, a `vec!`, a call's argument, a condition, a lone
    // tuple, a `FEATURES` inside a function or an array after a const generic parameter named
    // `FEATURES` is reported, and so is any other platform name.
    #[test]
    fn feature_table_entries_alone_pass() {
        let none: [u32; 0] = [];
        let feature = "const F: bool = cfg!(target_feature = \"avx\");\n";
        let fields = "crates/solver/src/build_fields.rs";
        let table = "pub const FEATURES: [(&str, bool); 2] = [\n    \
                     (\"avx\", cfg!(target_feature = \"avx\")),\n    \
                     (\"fma\", cfg!(target_feature = \"fma\")),\n];\n";
        assert_eq!(platform_lines(fields, table), none, "the table of features");
        let elsewhere = "const T: [(&str, bool); 1] =\n    \
                         [(\"avx\", cfg!(target_feature = \"avx\"))];\n";
        assert_eq!(platform_lines(fields, elsewhere), [2], "an entry of another array");
        let passed = "fn a() -> u32 {\n    \
                      pick(&[(\"fma\", cfg!(target_feature = \"fma\"))])\n}\n";
        assert_eq!(platform_lines(fields, passed), [2], "an array passed to a call");
        let listed = "fn a() -> u32 {\n    \
                      pick(vec![(\"fma\", cfg!(target_feature = \"fma\"))])\n}\n";
        assert_eq!(platform_lines(fields, listed), [2], "a `vec!`");
        let condition = "fn a() -> u32 {\n    \
                         if [(\"fma\", cfg!(target_feature = \"fma\"))].iter().any(|f| f.1) \
                         { 1 } else { 2 }\n}\n";
        assert_eq!(platform_lines(fields, condition), [2], "an array in a condition");
        let nested = "fn a() {\n    const FEATURES: [(&str, bool); 1] =\n        \
                      [(\"fma\", cfg!(target_feature = \"fma\"))];\n}\n";
        assert_eq!(platform_lines(fields, nested), [3], "a `FEATURES` inside a function");
        let generic = "fn scale<const FEATURES: bool>(x: f64) -> f64 { x }\n\
                       const OTHER: [(&str, bool); 1] =\n    \
                       [(\"fma\", cfg!(target_feature = \"fma\"))];\n";
        assert_eq!(platform_lines(fields, generic), [3], "a const generic named `FEATURES`");
        let attributed = "fn scale<#[allow(unused)] const FEATURES: bool>(x: f64) -> f64 { x }\n\
                          const OTHER: [(&str, bool); 1] =\n    \
                          [(\"fma\", cfg!(target_feature = \"fma\"))];\n";
        assert_eq!(platform_lines(fields, attributed), [3], "an attributed const generic");
        assert_eq!(platform_lines(fields, feature), [1], "a feature outside the table");
        let tested = "fn a() -> u32 {\n    if cfg!(target_feature = \"fma\") { 1 } else { 2 }\n}\n";
        assert_eq!(platform_lines(fields, tested), [2], "a branch on a `cfg!` there");
        let branch = "#[cfg(target_feature = \"avx\")]\nfn a() {}\n";
        assert_eq!(platform_lines(fields, branch), [1], "a branch on a feature, even there");
        let other = "const FEATURES: [(&str, bool); 1] =\n    \
                     [(\"x\", cfg!(any(target_feature = \"avx\", target_os = \"linux\")))];\n";
        assert_eq!(platform_lines(fields, other), [2], "another name in a table's `cfg!`");
        let argument = "fn a() -> u32 {\n    pick(1, cfg!(target_feature = \"fma\"))\n}\n";
        assert_eq!(platform_lines(fields, argument), [2], "a call's argument, after a comma");
        let tuple = "const T: (&str, bool) = (\"fma\", cfg!(target_feature = \"fma\"));\n";
        assert_eq!(platform_lines(fields, tuple), [1], "a tuple outside an array");
        let in_array = "const FEATURES: [bool; 1] =\n    \
                        [pick(1, cfg!(target_feature = \"fma\"))];\n";
        assert_eq!(platform_lines(fields, in_array), [2], "a call's argument in an array");
        let unnamed = "const FEATURES: [(u8, bool); 1] =\n    \
                       [(1, cfg!(target_feature = \"fma\"))];\n";
        assert_eq!(platform_lines(fields, unnamed), [2], "an entry without a name");
    }

    // Goal: literals of every kind are collected, at the depth of the sequence only.
    #[test]
    fn literals_are_found() {
        let stream: TokenStream = "x < 1.0e-12 && y == \"s\" && f(3)".parse().unwrap();
        let top: Vec<Vec<String>> = sequences(stream)
            .iter()
            .map(|sequence| findings(sequence).literals.iter().map(ToString::to_string).collect())
            .collect();
        assert_eq!(top, [vec!["1.0e-12".to_owned(), "\"s\"".to_owned()], vec!["3".to_owned()]]);
    }

    /// Whether `kernel-shape` finds an alias at `path`, written in the root of the file `text`.
    fn resolves(text: &str, path: &str) -> bool {
        let file = syn::parse_file(text).unwrap();
        let mut finder = AliasFinder {
            aliases: Aliases::default(),
            repeated: Vec::new(),
            module: Vec::new(),
            tests: false,
        };
        finder.visit_file(&file);
        assert!(finder.repeated.is_empty(), "each alias is declared once");
        finder.aliases.find(path.split("::").map(str::to_owned).collect()).is_some()
    }

    /// A chain of `length` renaming `use` items, from `T{length}` back to the alias `T0`.
    fn renames(length: u32) -> String {
        let chain: Vec<String> =
            (1..=length).map(|link| format!("use self::T{} as T{link};", link - 1)).collect();
        assert_eq!(chain.len(), usize::try_from(length).unwrap(), "one `use` per link");
        format!("type T0 = [f64];\n{}", chain.join("\n"))
    }

    // Goal: the alias search expands each path once, so globs that import each other and a
    // glob that brings in its own module end it, reads a long chain of `use` items through,
    // and fails loudly on a chain longer than its cap instead of finding no alias.
    #[test]
    fn alias_search_is_bounded() {
        let cycle = "mod a {\npub use super::*;\npub use super::b::*;\n}\nmod b {\n\
                     pub type O = [f64];\n}\nuse a::*;";
        assert!(resolves(cycle, "O"), "globs in a cycle end the search, and it finds `O`");
        assert!(!resolves(cycle, "P"), "and find nothing for a name nobody declares");
        let own = "mod b {\npub type O = [f64];\n}\nuse b::*;";
        assert!(!resolves(own, "b::P"), "a glob of its own module does not grow the path");
        assert!(resolves(&renames(200), "T200"), "a long chain is read through");
        let exhausted = panic::catch_unwind(|| resolves(&renames(300), "T300"));
        assert!(exhausted.is_err(), "a chain longer than the cap panics");
    }

    // A program named by its path is a host program unless the base has it in `/bin` or
    // `/usr/bin`: a whole literal that is a path into a `bin` or `sbin` directory, or a
    // script's commands. Text that only mentions such a path, a relative one, or Rust text after
    // `#!` names none. The firing cases are in the fixture `host-program.fires.fixture`, since a
    // literal here that names a host program would fire on this file.
    #[test]
    fn host_programs_are_named_outside_the_base() {
        let none: [&str; 0] = [];
        for base in ["/bin/sh", "/bin/bash", "/usr/bin/env", "#!/bin/sh\nexit 1\n", "#! /bin/sh"] {
            assert_eq!(super::host_paths(base), none, "{base} is in the base");
        }
        for other in ["run: /usr/bin/just check", "test_tools/root/usr/bin/git", "/home/u/bin/"] {
            assert_eq!(super::host_paths(other), none, "{other} names no program by its path");
        }
        for other in ["sh", "/etc/passwd", "#!sh", "#!", "", "#!//", "#!/**/[allow(unused)]"] {
            assert_eq!(super::host_paths(other), none, "{other} names no program by its path");
        }
        for script in ["user.name=nami-test", "echo out; exit 7", "/bin/echo ran", "A=1 /bin/sh"] {
            assert_eq!(super::script_paths(script), none, "{script} runs only the base");
        }
        let comment = "#!//c\n[allow(unused)]";
        assert_eq!(super::host_paths(comment), none, "a line comment after `#!` is no path");
        let text = "const SCRIPT: &str = \"#!/bin/sh\\nexit 0\\n\";\nfn f() { g(\"/bin/cat\"); }\n";
        assert_eq!(super::host_programs(Path::new("xtask/tests/a.rs"), text), [], "the base");
        assert!(!super::BASE_PROGRAMS.contains(&"git"), "git is pinned, not in the base");
    }

    /// The names and sites that `call` passes to the macro `definition`, which is the tokens of
    /// a `macro_rules!` body: its arms.
    fn passed(definition: &str, call: &str) -> Vec<(String, Site)> {
        let tokens: TokenStream = definition.parse().expect("the definition lexes");
        let arms = arrow_arms(&tokens);
        let call_tokens: TokenStream = call.parse().expect("the call lexes");
        let names = passed_names(&arms, &call_tokens).expect("small enough");
        names.into_iter().map(|(ident, site)| (ident.to_string(), site)).collect()
    }

    /// `names` with `site` each.
    fn sited(site: Site, names: &[&str]) -> Vec<(String, Site)> {
        names.iter().map(|name| ((*name).to_owned(), site)).collect()
    }

    // Goal: an identifier that a call binds to a `$name` is passed where the body declares a
    // name with it: after `fn`, `let`, `let mut` and `struct`, after `const` and `static`
    // with a type, between `for` and `in`, as a field or a parameter with a type, and as a
    // variant; a use of it declares nothing, `impl T for $name`, and `*const $t` and
    // `'static $t` in a type or a bound, included.
    #[test]
    fn a_bound_identifier_is_passed_where_the_body_declares_it() {
        let make = "($name:ident) => { fn $name() {} };";
        assert_eq!(passed(make, "tmp"), sited(Site::Function, &["tmp"]), "`fn $name`");
        let bind = "($name:ident) => { let mut $name = 1; let $name = 2; };";
        assert_eq!(passed(bind, "buf"), sited(Site::Binding, &["buf", "buf"]), "`let`, `let mut`");
        let constant = "($a:ident, $b:ident) => { const $a: u32 = 1; static $b: u32 = 2; };";
        assert_eq!(passed(constant, "MAX_A, MAX_B"), sited(Site::Constant, &["MAX_A", "MAX_B"]));
        let field = "($f:ident) => { struct S { pub $f: u32 } };";
        assert_eq!(passed(field, "src_len"), sited(Site::Field, &["src_len"]), "a field");
        let parameter = "($p:ident) => { fn f(&self, mut $p: u32) {} };";
        assert_eq!(passed(parameter, "val"), sited(Site::Binding, &["val"]), "a parameter");
        let variant = "($v:ident) => { enum E { #[doc = \"a\"] $v, B } };";
        assert_eq!(passed(variant, "Tmp"), sited(Site::Other, &["Tmp"]), "a variant");
        let variant_field = "($f:ident) => { enum E { A { $f: u32 }, B($f) } };";
        assert_eq!(passed(variant_field, "tmp"), sited(Site::Field, &["tmp"]), "a variant's field");
        let used = "($name:ident) => { f($name); let a = $name; S { $name: 1 } };";
        assert_eq!(passed(used, "tmp"), [], "uses declare nothing");
        let pointed =
            "($t:ident) => { fn f(p: *const $t, q: &'static mut $t, r: &'static $t) {} };";
        assert_eq!(passed(pointed, "Buf"), [], "a type after `*const` or `'static` is a use");
        let bound = "($t:ident) => { fn f<A>() where *const $t: Send, &'static $t: Sync {} };";
        assert_eq!(passed(bound, "Buf"), [], "so is one in a bound, before a `:`");
        let mutable = "($c:ident) => { static mut $c: u32 = 1; fn g<const $c: usize>() {} };";
        assert_eq!(passed(mutable, "MAX_A"), sited(Site::Constant, &["MAX_A", "MAX_A"]));
        let looped = "($i:ident) => { for $i in 0..3 {} impl T for $i {} };";
        assert_eq!(passed(looped, "idx"), sited(Site::Binding, &["idx"]), "`for $i in`, once");
        let typed = "($t:ident) => { struct $t; type A = $t; };";
        assert_eq!(passed(typed, "Buf"), sited(Site::Other, &["Buf"]), "`struct $t`, not `= $t`");
    }

    // Goal: the call is matched against each arm in turn, literals, groups and fragments, and
    // the first arm that matches all of it is read, also when a later one matches too; one that
    // matches nothing passes nothing. A fragment binds an identifier that it holds alone, except
    // a `vis` or a `lifetime`.
    #[test]
    fn the_first_arm_that_matches_the_whole_call_is_read() {
        let arms = "(a $x:ident) => { fn $x() {} }; ($x:ident) => { let $x = 1; };";
        assert_eq!(passed(arms, "a tmp"), sited(Site::Function, &["tmp"]), "the first arm");
        assert_eq!(passed(arms, "tmp"), sited(Site::Binding, &["tmp"]), "the second arm");
        assert_eq!(passed(arms, "tmp buf"), [], "no arm matches it all");
        let grouped = "(($x:ident) [$y:ident]) => { fn $x() {} fn $y() {} };";
        assert_eq!(passed(grouped, "(tmp) [buf]"), sited(Site::Function, &["tmp", "buf"]));
        assert_eq!(passed(grouped, "[tmp] (buf)"), [], "delimiters must match");
        let fragments = "($v:vis $x:ident: $t:ty = $e:expr; $l:lifetime $b:block $tt:tt) => \
                         { $v fn $x() {} };";
        let call = "pub(crate) tmp: Vec<u32> = a + b(c, d); 'a { e } !";
        assert_eq!(passed(fragments, call), sited(Site::Function, &["tmp"]), "the fragments");
        assert_eq!(passed(fragments, "tmp: u32 = 1; 'a { } !"), sited(Site::Function, &["tmp"]));
        assert_eq!(passed(fragments, "tmp: = 1; 'a { } !"), [], "an empty `ty`");
        let lone = "($t:tt, $p:pat, $e:expr) => { fn $t() {} fn $p() {} fn $e() {} };";
        assert_eq!(passed(lone, "tmp, buf, val"), sited(Site::Function, &["tmp", "buf", "val"]));
        assert_eq!(passed(lone, "tmp, mut buf, val + 1"), sited(Site::Function, &["tmp"]), "alone");
        let marked = "($v:vis $l:lifetime) => { fn $v() {} fn $l() {} };";
        assert_eq!(passed(marked, "pub 'tmp"), [], "a `vis` or `lifetime` binds nothing");
        let both = "($x:ident) => { fn $x() {} }; ($x:ident) => { let $x = 1; };";
        assert_eq!(passed(both, "tmp"), sited(Site::Function, &["tmp"]), "the first of two");
    }

    // Goal: a repetition is matched as often as the call holds it, with its separator and
    // operator, and binds each repeat's identifier, also past a `ty` whose generics hold the
    // separator; a nested repetition, or a matcher that is no group, stops the reading.
    #[test]
    fn repetitions_bind_each_repeat() {
        let list = "($($x:ident),*) => { $( fn $x() {} )* };";
        assert_eq!(passed(list, "tmp, buf"), sited(Site::Function, &["tmp", "buf"]), "`,*`");
        assert_eq!(passed(list, ""), [], "none");
        assert_eq!(passed(list, "tmp,"), [], "a trailing separator is not matched");
        let trailing = "($($x:ident),* $(,)?) => { $( fn $x() {} )* };";
        assert_eq!(passed(trailing, "tmp,"), sited(Site::Function, &["tmp"]), "`$(,)?`");
        let plus = "($($x:ident)+) => { $( fn $x() {} )+ };";
        assert_eq!(passed(plus, ""), [], "`+` needs one repeat");
        assert_eq!(passed(plus, "tmp buf"), sited(Site::Function, &["tmp", "buf"]), "no separator");
        let optional = "($($x:ident)? ; $y:ident) => { fn $y() {} };";
        assert_eq!(passed(optional, "a ; tmp"), sited(Site::Function, &["tmp"]), "`?` once");
        assert_eq!(passed(optional, "a b ; tmp"), [], "`?` at most once");
        let generic = "($($f:ident : $t:ty),*) => { struct S { $($f: $t),* } };";
        let typed = "a: HashMap<String, Vec<u32>>, tmp: u8";
        assert_eq!(passed(generic, typed), sited(Site::Field, &["a", "tmp"]), "`,` in `<..>`");
        let arrow = "($t:ty, $n:ident) => { let $n: $t = f; };";
        let pointer = "fn(u8) -> Vec<u8>, buf";
        assert_eq!(passed(arrow, pointer), sited(Site::Binding, &["buf"]), "`->` closes nothing");
        let inner = "(Vec<$t:ty>, $n:ident) => { let $n: Vec<$t> = f; };";
        let returning = "Vec<fn() -> u8>, buf";
        assert_eq!(passed(inner, returning), sited(Site::Binding, &["buf"]), "`->` stops nothing");
        let pairs = "($($k:ident = $v:expr),*) => { $( let $k = $v; )* };";
        assert_eq!(passed(pairs, "tmp = 1, buf = f(2, 3)"), sited(Site::Binding, &["tmp", "buf"]));
        let fields = "($($f:ident: $t:ty),*) => { struct S { $( $f: $t, )* } };";
        assert_eq!(passed(fields, "tmp: u32, val: Vec<u8>"), sited(Site::Field, &["tmp", "val"]));
        let nested = "($($($x:ident)*);*) => { $( $( fn $x() {} )* )* }; ($x:ident) => \
                      { fn $x() {} };";
        assert_eq!(passed(nested, "tmp"), [], "a nested repetition stops the reading");
        assert_eq!(passed("$x:ident => { fn $x() {} };", "tmp"), [], "a matcher that is no group");
    }

    // Goal: a row of `DICTATED_PARAMETERS` spares a trait's parameters only where the `impl`
    // writes the row's full path, or names the trait by a name that its own module's `use` of
    // exactly that path brings in, in a module without a glob `use`, in a file that declares
    // no item of that name; any other trait dictates nothing.
    #[test]
    fn dictation_reads_the_trait_s_full_path() {
        let dictated = |text: &str, written: &str, module: Option<&[&str]>| {
            let file = super::super::nesting::parse_file(text).expect("the case parses");
            let path = syn::parse_str::<syn::Path>(written).expect("the path parses");
            let held: Option<Vec<String>> =
                module.map(|names| names.iter().map(ToString::to_string).collect());
            super::Dictation::of_file(&file).parameters(&path, held.as_deref()).to_vec()
        };
        let root: Option<&[&str]> = Some(&[]);
        let write = ["buf"];
        assert_eq!(dictated("", "std::io::Write", root), write, "the full path, written out");
        assert_eq!(dictated("", "std::io::Write", None), write, "even inside a block");
        let own_item = "trait Write {}";
        assert_eq!(dictated(own_item, "std::io::Write", root), write, "whatever the file declares");
        assert_eq!(dictated("use std::io::Write;", "Write", root), write, "a `use` of the path");
        assert_eq!(dictated("use std::io::{self, Write};", "Write", root), write, "in a group");
        assert_eq!(dictated("use std::io::Write as W;", "W", root), write, "renamed");
        let inner = "mod a { use std::io::Write; }";
        assert_eq!(dictated(inner, "Write", Some(&["a"])), write, "in the impl's own module");
        let beside = "mod a { use std::io::Write; }\nmod b { use crate::log::*; }";
        assert_eq!(dictated(beside, "Write", Some(&["a"])), write, "a glob in a sibling module");
        let try_rng = ["dst"];
        let rng = "use rsa::rand_core::TryRng;";
        assert_eq!(dictated(rng, "TryRng", root), try_rng, "a re-export");
        let none: [&str; 0] = [];
        assert_eq!(dictated("", "Write", root), none, "no `use`");
        assert_eq!(dictated("use std::io::Write;", "Write", None), none, "a name inside a block");
        assert_eq!(dictated("use std::io;", "io::Write", root), none, "through a module");
        assert_eq!(dictated("use std::io::*;", "Write", root), none, "through a glob");
        assert_eq!(dictated("use crate::x::Write;", "Write", root), none, "a trait in the crate");
        assert_eq!(dictated("", "crate::io::Write", root), none, "a path through `crate::`");
        let renamed = "use std::io::Write as Sink;";
        assert_eq!(dictated(renamed, "Write", root), none, "another name");
        let parent = "use std::io::Write;\nmod a {}";
        assert_eq!(dictated(parent, "Write", Some(&["a"])), none, "a parent's `use`");
        let sibling = "mod b { use std::io::Write; }";
        assert_eq!(dictated(sibling, "Write", Some(&["a"])), none, "a sibling's `use`");
        let reviewer = "use std::io::Write;\nmod a { use crate::log::*; }";
        assert_eq!(dictated(reviewer, "Write", Some(&["a"])), none, "a parent's `use`, own glob");
        let globbed = "use std::io::Write;\nuse crate::log::*;";
        assert_eq!(dictated(globbed, "Write", root), none, "a glob in the impl's own module");
        let other = "mod a { use std::io::Write; }";
        assert_eq!(dictated(other, "Write", root), none, "a child module's `use`");
        let two = "use std::io::Write;\nuse crate::b::Write;";
        assert_eq!(dictated(two, "Write", root), none, "two `use` items of the name that disagree");
        let in_body = "fn a() { use std::io::Write; }";
        assert_eq!(dictated(in_body, "Write", root), none, "a `use` inside a block");
        let own = "use std::io::Write;\nfn a() { struct Write; }";
        assert_eq!(dictated(own, "Write", root), none, "an item of the name, at any depth");
    }
}
