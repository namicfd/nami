//! The bound on how deep a Rust source file nests, checked before `syn` parses it.
//!
//! `syn` parses, walks and drops a syntax tree by recursion, so a file that nests deep enough
//! overflows the stack of the thread that reads it, and tidy aborts instead of reporting. On a
//! test thread's 2 MiB, about 300 nested generic arguments overflow the parser, and a chain of
//! 10 000 calls, `x()()()…`, which parses in a loop, overflows the walk. So tidy's verdict on
//! such a file would depend on the thread that runs it. [`parse_file`] measures the nesting on
//! the file's tokens first, which `proc_macro2` reads without recursion, and refuses a file that
//! nests deeper than [`NESTING_MAX`], as one that does not parse, which the `parse` rule
//! reports. Every syntax tree of a whole file that tidy reads comes from [`parse_file`], and the
//! ratchet and test-integrity parse a whole file only once [`parse_file`] has accepted its text:
//! each treats a refusal as a file that does not parse.
//!
//! The measure counts what can nest in the syntax tree, since each level of the tree takes at
//! least one token or one group:
//! - a group counts as one token of its run, and one level over what its deepest run counts;
//! - a run, the tokens between two separators, counts its tokens, plus what the deepest group in it
//!   counts. A `:` counts nothing: a path or a type annotation nests no deeper for it;
//! - a separator is a `;`; a `,`, unless a `<` of the run is open or the run has read a `|`, since
//!   the generic arguments or closure parameters that it lists can nest (`V<u8, V<u8, …>>`); and a
//!   `#` that starts an attribute of an item, a statement or a field, at the start of a run or
//!   after the attributes that start it. A `#` within an expression counts as a token, its
//!   attribute too;
//! - a brace group ends the run, unless a punctuation mark other than `#` follows it, which
//!   continues the expression (`{ a } + b`), or `else`. An `else` counts one level for the link of
//!   its chain, and starts the next arm, so an `if … else if …` chain counts its links and its
//!   deepest arm.
//!
//! So a long expression counts by its length, even where it nests less: a sum of 100 terms
//! counts about 200. The tokens tell a `<` that opens generic arguments from one that compares,
//! and a closure's `|` from an or, only in the parser, so the measure takes each for the first:
//! a `>` closes a `<` (but not as the end of `->` or `=>`, nor does `<=` open one), and a `|`
//! opens parameters that no later `|` closes, since an or's `|` before a closure would shift
//! which `|` closes (`a | |c, d| …`). A `=>` closes both, since a pattern ends there, and so does
//! the `else` of a chain, since its arm starts an expression. A comparison or an or leaves its
//! run open across `,` until a `=>` or such an `else`, or until the run or its group ends, so a
//! list after it counts longer than it nests; no honest file lists hundreds of tokens so.

use std::vec::IntoIter;
use std::{cmp, mem};

use proc_macro2::{Delimiter, Spacing, Span, TokenStream, TokenTree};

/// The deepest nesting that tidy parses. It is as high as the stack allows with a margin, since a
/// long expression counts by its length: on a 2 MiB thread, a test thread's stack, tidy reads
/// every shape of `deep_shapes_are_refused_without_overflow` at this bound, and the first of them
/// to overflow, nested references (`& & … u8`), does between 704 and 736.
pub(crate) const NESTING_MAX: u32 = 512;

/// Parses `text` as a file, unless it nests deeper than [`NESTING_MAX`]: then the error names
/// the depth, at the start of the innermost run that is too deep.
///
/// # Errors
///
/// A file that does not lex, that nests too deep, or that does not parse.
pub(crate) fn parse_file(text: &str) -> syn::Result<syn::File> {
    let parsed = without_shebang(text);
    let stream: TokenStream = parsed.parse().map_err(syn::Error::from)?;
    bounded(stream, parsed)?;
    syn::parse_file(text)
}

/// Parses `text`, a file's text without a shebang line, as [`parse_file`] does, but with spans
/// that count from the start of the text: `syn::parse_file` counts from after a byte order mark.
/// The ratchet blanks a shebang line as spaces first, to keep every byte offset.
///
/// # Errors
///
/// A text that does not lex, that nests too deep, or that does not parse.
pub(crate) fn parse_spanned(text: &str) -> syn::Result<syn::File> {
    let stream: TokenStream = text.parse().map_err(syn::Error::from)?;
    bounded(stream, text)?;
    syn::parse_str::<syn::File>(text)
}

/// Parses `tokens` as the items of a file, unless they nest deeper than [`NESTING_MAX`], as
/// [`parse_file`] does for a file's text: tidy reads a macro's tokens so. The tokens must come
/// from lexed text, or be rebuilt from such tokens with their delimiters: the bound on the walk
/// counts on each group printing its two delimiters, which a `Delimiter::None` group does not.
///
/// # Errors
///
/// Tokens that nest too deep, or that do not parse as items.
pub(crate) fn parse_tokens(tokens: TokenStream) -> syn::Result<syn::File> {
    // Printed, each token takes at least the byte that the text it was lexed from did, and a
    // doc comment more, so the printed text bounds the walk as the text would.
    bounded(tokens.clone(), &tokens.to_string())?;
    syn::parse2::<syn::File>(tokens)
}

/// Refuses `stream`, the tokens of `text`, if it nests deeper than [`NESTING_MAX`]: then the
/// error names the depth of the first innermost run that is too deep, at its start.
fn bounded(stream: TokenStream, text: &str) -> syn::Result<()> {
    // The length of the text bounds the steps of the walk, not the depth, which
    // [`NESTING_MAX`] bounds: the walk ends within `3 * bytes + 1` steps ([`nesting`]), so a
    // larger bound is never reached. So gamma's `expr.increment` mutant of the line below, which
    // passes `text.len() + 1` for `text.len()`, cannot be killed:
    // #[gamma::skip(expr.increment, reason = "`text.len() + 1` only raises the walk's bound")]
    let (depth, too_deep) = nesting(stream, text.len());
    if let Some((start, run)) = too_deep {
        assert!(run > NESTING_MAX, "a run is too deep only if it nests deeper than the bound");
        assert!(depth >= run, "the file nests as deep as its deepest run");
        return Err(syn::Error::new(
            start,
            format!(
                "this run measures {run} levels deep, more than the {NESTING_MAX} that xtask \
                 parses (`syn` would overflow its stack; each token of a run counts a level, \
                 since the next may nest in it); split this expression, type or chain"
            ),
        ));
    }
    assert!(depth <= NESTING_MAX, "a file that is too deep has a run that is");
    Ok(())
}

/// The part of `text` that `syn::parse_file` parses as tokens: without a leading byte order
/// mark, and then without a first line that is a shebang, a `#!` that no `[` follows. Between
/// `#!` and `[`, `syn` skips whitespace, the marks U+200E and U+200F, and comments. This skips
/// the same whitespace and marks, and keeps any first line where a block comment follows `#!`,
/// so of an inner attribute that `syn` parses it leaves out at most the `#!` before a line
/// comment, and never the bracket group, which starts on a later line. A kept line is
/// lexed and measured even where `syn` takes it for a shebang, and refused if it does not lex.
fn without_shebang(text: &str) -> &str {
    let content = text.strip_prefix('\u{feff}').unwrap_or(text);
    let opens_attribute = |rest: &str| {
        let after = rest.trim_start_matches(|mark: char| {
            mark.is_whitespace() || mark == '\u{200e}' || mark == '\u{200f}'
        });
        after.starts_with('[') || after.starts_with("/*")
    };
    match content.strip_prefix("#!") {
        Some(rest) if !opens_attribute(rest) => {
            // The line's newline stays, so the lines after it keep their numbers.
            let end = content.find('\n').unwrap_or(content.len());
            &content[end..]
        }
        Some(_) | None => content,
    }
}

/// The run being read in one token sequence.
struct Run {
    /// The tokens of the arm being read, the brace group that ends it included.
    tokens: u32,
    /// The deepest group in the arm being read, as [`nesting`] counts it.
    deepest_group: u32,
    /// The `else` links that the run has passed.
    links: u32,
    /// The deepest arm before the last `else`: its tokens and its deepest group.
    deepest_arm: u32,
    /// Where the run starts: at its first token, once it has one.
    start: Span,
    /// The `<` of the run that no `>`, `=>` or `else` of a chain has closed yet: while one is
    /// open, a `,` lists generic arguments, which can nest, and does not end the run.
    angles: u32,
    /// The run has read a `|` since its last `=>` or `else` of a chain: the `|` may open a
    /// closure, whose `,` lists parameters, so a `,` does not end the run. A later `|` leaves it
    /// set, since one that closes the parameters is told from one that opens the next closure
    /// only in the parser.
    bars: bool,
    /// Every token of the run so far belongs to an attribute, which a `#` starts: such a run is
    /// the start of an item, a statement or a field, and the next `#` ends it.
    lead: bool,
}

impl Run {
    /// A run with no token yet.
    fn new() -> Self {
        Self {
            tokens: 0,
            deepest_group: 0,
            links: 0,
            deepest_arm: 0,
            start: Span::call_site(),
            angles: 0,
            bars: false,
            lead: true,
        }
    }

    /// Whether the run has no token yet, and so no start.
    fn is_empty(&self) -> bool {
        self.tokens == 0 && self.links == 0
    }

    /// How deep the run nests: its links, and its deepest arm.
    fn depth(&self) -> u32 {
        self.links + cmp::max(self.deepest_arm, self.tokens + self.deepest_group)
    }

    /// Passes an `else`: the arm read so far is done, and the chain gains a link. The next arm
    /// starts an expression, so no `<` or `|` of the arm before stays open in it.
    fn link(&mut self) {
        let before = self.depth();
        self.deepest_arm = cmp::max(self.deepest_arm, self.tokens + self.deepest_group);
        self.tokens = 0;
        self.deepest_group = 0;
        self.angles = 0;
        self.bars = false;
        self.links += 1;
        assert_eq!(self.depth(), before + 1, "a link adds one level to the run's depth");
    }
}

/// One token sequence being read: the stream itself or the content of a group.
struct Sequence {
    /// The token trees not read yet.
    trees: IntoIter<TokenTree>,
    /// The run being read.
    run: Run,
    /// The deepest run that ended.
    deepest: u32,
    /// Where the first innermost run deeper than [`NESTING_MAX`] starts, in this sequence or a
    /// group in it, and how deep that run nests.
    too_deep: Option<(Span, u32)>,
    /// The last token tree was a brace group, which ends the run unless what follows goes on.
    after_brace: bool,
    /// The last token tree was a `#`, or the `!` after a `#` that starts the run, so that a
    /// bracket group continues the attribute.
    after_hash: bool,
    /// The last token tree was a punctuation mark joined to the next one, as `-` is in `->`.
    joint: Option<char>,
}

impl Sequence {
    /// The sequence of `stream`'s trees, none read yet.
    fn new(stream: TokenStream) -> Self {
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        Self {
            trees: trees.into_iter(),
            run: Run::new(),
            deepest: 0,
            too_deep: None,
            after_brace: false,
            after_hash: false,
            joint: None,
        }
    }

    /// Ends the run being read, and starts an empty one.
    fn end_run(&mut self) {
        let depth = self.run.depth();
        assert!(!self.run.is_empty() || depth == 0, "a run without a token holds no group");
        self.deepest = cmp::max(self.deepest, depth);
        if depth > NESTING_MAX && self.too_deep.is_none() {
            self.too_deep = Some((self.run.start, depth));
        }
        self.run = Run::new();
    }

    /// Reads `tree` into the run: a group counts as one token, and its content is read apart.
    fn read(&mut self, tree: &TokenTree) {
        if self.after_brace {
            self.after_brace = false;
            match tree {
                TokenTree::Ident(ident) if ident == "else" => self.run.link(),
                // An attribute starts the next item or statement.
                TokenTree::Punct(punct) if punct.as_char() == '#' => self.end_run(),
                // A separator ends the run below; any other mark goes on with the expression.
                TokenTree::Punct(_) => {}
                TokenTree::Ident(_) | TokenTree::Group(_) | TokenTree::Literal(_) => {
                    self.end_run();
                }
            }
        }
        if self.run.is_empty() {
            self.run.start = tree.span();
        }
        let joint = self.joint.take();
        match tree {
            TokenTree::Punct(punct) => {
                self.read_mark(punct.as_char(), joint);
                if punct.spacing() == Spacing::Joint {
                    self.joint = Some(punct.as_char());
                }
            }
            TokenTree::Group(group) => {
                self.run.tokens += 1;
                let attribute = mem::take(&mut self.after_hash);
                self.run.lead &= attribute && group.delimiter() == Delimiter::Bracket;
                self.after_brace = group.delimiter() == Delimiter::Brace;
            }
            TokenTree::Ident(_) | TokenTree::Literal(_) => {
                self.run.tokens += 1;
                self.run.lead = false;
                self.after_hash = false;
            }
        }
    }

    /// Reads the punctuation mark `character`, which follows `joint` if that is joined to it.
    /// A `;` ends the run, and so does a `,` unless it lists generic arguments or a closure's
    /// parameters, and a `#` that starts the run's attributes. A `:` counts nothing; any other
    /// mark counts as a token.
    fn read_mark(&mut self, character: char, joint: Option<char>) {
        let after_hash = mem::take(&mut self.after_hash);
        let listing = self.run.angles > 0 || self.run.bars;
        match character {
            ';' => return self.end_run(),
            ',' if !listing => return self.end_run(),
            '#' if self.run.lead => {
                self.end_run();
                self.after_hash = true;
                return;
            }
            ':' => return,
            _ => {}
        }
        self.run.tokens += 1;
        self.run.lead &= after_hash && character == '!';
        self.after_hash = character == '#' || self.run.lead;
        match (joint, character) {
            // `=>` ends a pattern, which no generic argument list or closure's parameters span.
            (Some('='), '>') => {
                self.run.angles = 0;
                self.run.bars = false;
            }
            // `->` closes no `<`; `<=` opens none.
            (Some('-'), '>') => {}
            (Some('<'), '=') | (_, '>') => self.run.angles = self.run.angles.saturating_sub(1),
            (_, '<') => self.run.angles += 1,
            (_, '|') => self.run.bars = true,
            _ => {}
        }
        assert!(self.run.angles <= self.run.tokens, "each open `<` is a token of the run");
        assert!(
            !self.run.lead || (self.run.angles == 0 && !self.run.bars),
            "the attributes that start a run open no list"
        );
    }
}

/// How deep `stream` nests, by the measure of the module doc, and where the first innermost run
/// deeper than [`NESTING_MAX`] starts and how deep it nests, if one is. `bytes`, the length of
/// the text, bounds the walk.
fn nesting(stream: TokenStream, bytes: usize) -> (u32, Option<(Span, u32)>) {
    let mut sequences = vec![Sequence::new(stream)];
    // Each step reads one token tree or leaves one sequence. A token takes at least one byte and
    // one step, a group at least two bytes and two steps, and a doc comment, at least three bytes,
    // becomes at most six trees, one of them a group: seven steps. The stream's own end is one
    // more. `//!` alone takes eight steps of the ten. A larger bound is never reached:
    // #[gamma::skip(literal.int_increment, reason = "the walk ends before a larger bound")]
    let steps_max = 3 * bytes + 1;
    // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "a larger bound")]
    let steps = 0..steps_max;
    for _ in steps {
        let top = sequences.last_mut().expect("the stream is read until it is done");
        let Some(tree) = top.trees.next() else {
            top.end_run();
            let done = sequences.pop().expect("the sequence being read is on the stack");
            let Some(parent) = sequences.last_mut() else {
                return (done.deepest, done.too_deep);
            };
            let group = done.deepest + 1;
            parent.run.deepest_group = cmp::max(parent.run.deepest_group, group);
            parent.too_deep = parent.too_deep.or(done.too_deep);
            continue;
        };
        top.read(&tree);
        if let TokenTree::Group(group) = tree {
            sequences.push(Sequence::new(group.stream()));
        }
    }
    panic!("more than {steps_max} steps through the token trees of {bytes} bytes");
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::thread::{self, Builder};

    use super::{NESTING_MAX, nesting, parse_file};
    use crate::tidy::check_rust_source;

    /// The stack of a test thread, on which tidy's tests run it.
    const TEST_STACK_BYTES: usize = 2 << 20;

    fn depth(text: &str) -> u32 {
        nesting(text.parse().expect("the text lexes"), text.len()).0
    }

    // Goal: the measure's exact counts. A group counts one level more than its content; a token
    // one; an `else` one for its link, and its arm afresh; a sequence starts after no brace.
    #[test]
    fn nesting_counts_exact_levels() {
        assert_eq!(depth(""), 0, "nothing nests nothing");
        assert_eq!(depth("x"), 1, "a token is one level");
        assert_eq!(depth("(x)"), 3, "the group as a token, and the group's own level over `x`");
        assert_eq!(depth("else"), 1, "an `else` that follows no brace is a token");
        let arms = "if {} else a b c d e f g h";
        assert_eq!(depth(arms), 10, "the link, and the second arm alone: `else` and 8 names");
    }

    // Goal: the measure's exact counts across a `,` that lists generic arguments or a closure's
    // parameters, and across an attribute within an expression; a `,` that lists nothing and the
    // `#` of an attribute that starts a run still end the run.
    #[test]
    fn lists_and_attributes_count_exact_levels() {
        assert_eq!(depth("V<a, V<b, c>>"), 11, "each token of the nested arguments, `,` too");
        assert_eq!(depth("a<b>, c"), 4, "a `,` after the `>` ends the run");
        assert_eq!(depth("a -> b, c"), 4, "`->` closes no `<`, and opens none");
        assert_eq!(depth("a <= b, c"), 4, "`<=` opens no list");
        assert_eq!(depth("a < b, c"), 5, "a comparison's `<` is taken for a list's");
        assert_eq!(depth("x if a < b => c, d"), 8, "`=>` closes the pattern's `<`");
        assert_eq!(depth("|a, b| x"), 6, "a closure's parameters do not end the run");
        assert_eq!(depth("|| a, b"), 5, "`||` may open a closure, so its run goes on across `,`");
        assert_eq!(depth("a | |c, d| x"), 8, "an or's `|` does not close the closure's `|`");
        assert_eq!(depth("a | b => c, d"), 6, "`=>` ends the pattern, and its `|`");
        assert_eq!(depth("#[a] #[b] x"), 4, "attributes that start a run end the one before");
        assert_eq!(depth("#![a] x"), 5, "an inner attribute starts a run too");
        assert_eq!(depth("- #[a] - x"), 7, "an attribute within an expression counts its tokens");
        assert_eq!(depth("{} #[a] x"), 4, "an attribute after a brace group starts a run");
        let shifts = "if a << b << c == 0 {} else if -x > 0 {}";
        assert_eq!(
            depth(shifts),
            14,
            "an `else` closes its arm's `<`: the link, and the first arm"
        );
    }

    // Goal: the walk's bound holds for the text that takes the most steps per byte: `//!`
    // becomes `# ! [doc = ""]`, eight steps for three bytes.
    #[test]
    fn walk_bound_holds_for_an_inner_doc_comment() {
        assert_eq!(depth("//!"), 6, "`!` and the group, over `doc = \"\"`");
        assert!(parse_file("//!").is_ok(), "a file of one inner doc comment parses");
    }

    /// The line at which `parse_file` refuses `text` as too deep, if it does.
    fn refused_at(text: &str) -> Option<usize> {
        let error = parse_file(text).err()?;
        assert!(error.to_string().contains("levels deep"), "refused as too deep: {error}");
        Some(error.span().start().line)
    }

    // Goal: the refusal names the line where the first innermost run that is too deep starts:
    // an `if` chain starts at its `if`, not at a later token, its `else` or its end, and a
    // chain in a function's body at the chain, not at the function.
    #[test]
    fn refusal_names_the_start_of_the_first_innermost_run_too_deep() {
        let chain = format!("if\nx\n{{}}\nelse x{};\n", "()".repeat(600));
        assert_eq!(refused_at(&format!("a;\n{chain}{chain}")), Some(2), "the first `if`");
        let body = format!("fn f() {{\n    x{};\n}}\nfn g() {{}}\n", "()".repeat(600));
        assert_eq!(refused_at(&body), Some(2), "the chain, not `f`, which holds it");
    }

    /// The message with which `parse_file` refuses `text`, if it does.
    fn refusal(text: &str) -> Option<String> {
        parse_file(text).err().map(|error| error.to_string())
    }

    // Goal: the refusal names the depth of the run at which it points, not the file's deepest,
    // and says that a run counts its tokens.
    #[test]
    fn refusal_names_the_depth_of_its_run() {
        let text = format!("a;\nx{};\nx{};\n", "()".repeat(600), "()".repeat(1_000));
        assert_eq!(refused_at(&text), Some(2), "the first run that is too deep");
        let message = refusal(&text).expect("the text is refused");
        assert!(message.contains("this run measures 602 levels deep"), "its depth: {message}");
        let flat = refusal(&format!("const C: u8 = {}1;", "x ".repeat(600)));
        let counted = "each token of a run counts a level";
        assert!(flat.is_some_and(|said| said.contains(counted)), "a flat run is long, not deep");
    }

    /// Whether `read` returns on a thread with a test thread's stack: a stack overflow aborts
    /// the process instead.
    fn on_test_stack(read: impl FnOnce() + Send) -> bool {
        thread::scope(|scope| {
            let reader = Builder::new().stack_size(TEST_STACK_BYTES);
            reader.spawn_scoped(scope, read).expect("the thread starts").join().is_ok()
        })
    }

    // Goal: a `,` within open generic arguments, or after a `|`, does not end its run, so 600
    // levels of `V<u8, V<u8, u8, u8>, u8>`, or of closures after an or, `a | |c, d| …`, which
    // nest one level per `,`-separated piece and would overflow `syn`'s parser on a test thread's
    // stack, count every token and are refused before `syn` parses them, on such a stack.
    #[test]
    fn listed_generics_are_refused_on_a_test_thread() {
        let listed = format!("type T = {}u8{};\n", "V<u8, ".repeat(600), ", u8>".repeat(600));
        let closures = format!("fn f() {{ {}x }}\n", "a | |c, d| ".repeat(600));
        assert!(depth(&listed) > 4_000, "every level of the generics counts its tokens");
        assert!(depth(&closures) > 4_000, "every level of the closures counts its tokens");
        let read = || {
            for text in [&listed, &closures] {
                assert!(refused(text), "tidy reports the file as one that does not parse");
                assert_eq!(refused_at(text), Some(1), "at the type or the body");
            }
        };
        assert!(on_test_stack(read), "tidy reads them on a test thread's stack");
    }

    // Goal: a shebang line is left out, as `syn` leaves it out, and the bracket group of an
    // inner attribute is not, even after a comment.
    #[test]
    fn shebang_is_left_out_of_the_measure() {
        assert!(parse_file("#!/bin/sh ]\nfn main() {}").is_ok(), "a shebang that does not lex");
        assert!(parse_file("#!/bin/sh ]").is_ok(), "a shebang without a newline");
        assert!(parse_file("\u{feff}fn main() {}").is_ok(), "a byte order mark");
        let marked = "\u{feff}#!/bin/sh ]\nfn main() {}";
        assert!(parse_file(marked).is_ok(), "a shebang after a byte order mark");
        let chain = format!("x{}", "()".repeat(600));
        let line = refused_at(&format!("#!/bin/sh ]\nfn f() {{ {chain} }}"));
        assert_eq!(line, Some(2), "the lines after a shebang keep their numbers");
        let attribute = format!("#! [allow(unused)] fn f() {{ {chain} }}");
        assert_eq!(refused_at(&attribute), Some(1), "an inner attribute is not a shebang");
        let block = format!("#!/**/[allow(unused)] fn f() {{ {chain} }}");
        assert_eq!(refused_at(&block), Some(1), "nor one after a block comment");
        let commented = format!("#!//\n[allow(unused)] fn f() {{ {chain} }}");
        assert_eq!(
            refused_at(&commented),
            Some(2),
            "an attribute after a line comment is measured"
        );
        let marks = format!("#!\u{200e}\u{200f}[allow(unused)] fn f() {{ {chain} }}");
        assert_eq!(refused_at(&marks), Some(1), "nor one after the marks that `syn` skips");
    }

    // Goal: the measure counts what nests, and not what only lists.
    #[test]
    fn nesting_counts_chains_and_groups_but_not_lists() {
        let flat = depth("fn f() { g(0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0); }");
        assert!(flat < 10, "a long list is flat: {flat}");
        let paths = depth("fn f() { a::b::c::d::e::f::g::h(); }");
        let names = depth("fn f() { a b c d e f g h(); }");
        assert_eq!(paths, names, "a path's `::` counts nothing");
        let chain = depth(&format!("fn f() {{ x{} }}", "()".repeat(100)));
        assert!(chain > 100, "a chain of 100 calls nests 100 deep: {chain}");
        let groups = depth(&format!("fn f() {{ {}x{} }}", "(".repeat(100), ")".repeat(100)));
        assert!(groups > 100, "100 nested parentheses nest 100 deep: {groups}");
        let added = depth(&format!("fn f() {{ x{} }}", " + { 1 }".repeat(100)));
        assert!(added > 100, "a sum of 100 blocks nests 100 deep: {added}");
        let arms = |count: usize| {
            let arm = " else if a == b && c == d && e == f {}";
            depth(&format!("fn f() {{ if a {{}}{} else {{}} }}", arm.repeat(count)))
        };
        assert_eq!(arms(20), arms(10) + 10, "each arm of an `else if` chain adds one level");
        let items = depth(&"fn f() {}\n".repeat(100));
        assert!(items < 10, "items one after another are flat: {items}");
        let documented = depth(&format!("{}fn f() {{}}", "/// A line.\n".repeat(100)));
        assert!(documented < 10, "a doc comment's lines are flat: {documented}");
    }

    /// The shapes that nest, each `levels` deep: the forms that take the most stack per level in
    /// `syn`'s parser, its walk and its drop, and tidy's own walk of a macro's tokens.
    fn shapes(levels: usize) -> [(&'static str, String); 15] {
        [
            ("calls", format!("fn f() {{ x{} }}", "()".repeat(levels))),
            ("sum", format!("fn f() {{ 1{} }}", " + 1".repeat(levels))),
            ("generics", format!("type T = {}u8{};", "V<".repeat(levels), ">".repeat(levels))),
            ("references", format!("type T = {}u8;", "& ".repeat(levels))),
            ("blocks", format!("fn f() {{ {}{} }}", "{".repeat(levels), "}".repeat(levels))),
            ("modules", format!("{}{}", "mod m { ".repeat(levels), "}".repeat(levels))),
            ("negations", format!("fn f() {{ {}x }}", "! ".repeat(levels))),
            ("macro", format!("ignore! {{ x{} }}", "()".repeat(levels))),
            ("else if", format!("fn f() {{ if a {{}}{} }}", " else if a {}".repeat(levels))),
            ("tries", format!("fn f() {{ x{} }}", "?".repeat(levels))),
            ("dereferences", format!("fn f() {{ {}x }}", "* ".repeat(levels))),
            (
                "listed generics",
                format!("type T = {}u8{};", "V<u8, ".repeat(levels), ", u8>".repeat(levels)),
            ),
            ("closures", format!("fn f() {{ {}x }}", "|a, b| ".repeat(levels))),
            ("closures after an or", format!("fn f() {{ {}x }}", "a | |c, d| ".repeat(levels))),
            ("attributes", format!("fn f() {{ {}x }}", "- #[a] ".repeat(levels))),
        ]
    }

    /// Whether tidy reports `text` as one that does not parse.
    fn refused(text: &str) -> bool {
        let (violations, _) = check_rust_source(Path::new("xtask/src/deep.rs"), text);
        violations.iter().any(|violation| violation.rule == "parse")
    }

    // Goal: tidy reads every shape at the bound and refuses it one level deeper, without
    // overflowing a test thread's stack, and refuses a chain of 10 000 calls in a macro.
    #[test]
    fn deep_shapes_are_refused_without_overflow() {
        let joined = thread::scope(|scope| {
            let reader = Builder::new().stack_size(TEST_STACK_BYTES);
            reader.spawn_scoped(scope, read_every_shape).expect("the thread starts").join()
        });
        assert!(joined.is_ok(), "tidy reads every shape on a test thread's stack");
    }

    /// Reads every shape at the bound and one level over it, and a chain of 10 000 calls in a
    /// macro.
    fn read_every_shape() {
        let deepest = usize::try_from(NESTING_MAX).expect("the bound fits a usize");
        for (index, (name, _)) in shapes(1).iter().enumerate() {
            let fits = (1..=deepest)
                .take_while(|&levels| depth(&shapes(levels)[index].1) <= NESTING_MAX)
                .last()
                .expect("one level fits");
            assert!(!refused(&shapes(fits)[index].1), "{name}: {fits} levels are read");
            let over = &shapes(fits + 1)[index].1;
            assert!(depth(over) > NESTING_MAX, "{name}: a level more is over the bound");
            assert!(refused(over), "{name}: {} levels are refused", fits + 1);
            let message = parse_file(over).err().map(|error| error.to_string());
            let deep = message.as_deref().is_some_and(|text| text.contains("levels deep"));
            assert!(deep, "{name}: a file over the bound is too deep: {message:?}");
        }
        let original = format!("ignore! {{ {} }}", "()".repeat(10_000));
        assert!(refused(&original), "a chain of 10 000 calls in a macro is refused");
    }

    // Goal: the spanned parse and the parse of tokens refuse what `parse_file` refuses, with
    // the depth named, and parse what it parses; the spanned parse reads a text with a byte
    // order mark and counts its spans from the start of the text, the mark included.
    #[test]
    fn spanned_and_token_parses_share_the_bound() {
        let over = format!("type T = {}u8{};\n", "V<".repeat(600), ">".repeat(600));
        let deep = |refusal: Option<syn::Error>| {
            refusal.is_some_and(|error| error.to_string().contains("levels deep"))
        };
        assert!(deep(super::parse_spanned(&over).err()), "the spanned parse refuses it");
        let deep_tokens: proc_macro2::TokenStream = over.parse().expect("the type lexes");
        assert!(deep(super::parse_tokens(deep_tokens).err()), "the parse of tokens refuses it");
        let file = super::parse_spanned("\u{feff}fn main() {}").expect("a marked text parses");
        let Some(syn::Item::Fn(main)) = file.items.first() else {
            panic!("the text holds a function");
        };
        assert_eq!(main.sig.fn_token.span.start().column, 1, "the mark counts");
        assert!(super::parse_spanned("fn a() { \"").is_err(), "a text that does not lex");
        assert!(
            super::parse_spanned("//!").is_ok(),
            "an inner doc comment, whose walk the length bounds"
        );
        let fitting: proc_macro2::TokenStream = "fn a() {}\nfn b() {}".parse().expect("items");
        let items = super::parse_tokens(fitting).map(|parsed| parsed.items.len());
        assert_eq!(items.ok(), Some(2), "tokens that fit are read as items");
    }

    // Goal: each parse holds the depth limit itself: `parse_file`, the spanned parse and the
    // parse of tokens each read a file that nests exactly [`NESTING_MAX`] levels, and refuse it
    // one level deeper.
    #[test]
    fn every_parse_reads_the_limit_and_refuses_one_level_more() {
        let negations = |levels: usize| format!("const C: bool = {}true;\n", "! ".repeat(levels));
        let deepest = usize::try_from(NESTING_MAX).expect("the bound fits a usize");
        let limit = (1..=deepest)
            .map(negations)
            .find(|text| depth(text) == NESTING_MAX)
            .expect("a count of negations nests exactly to the limit");
        let over = format!("const C: bool = ! {}", limit.trim_start_matches("const C: bool = "));
        assert_eq!(depth(&over), NESTING_MAX + 1, "one negation more is one level more");
        let tokens = |text: &str| -> proc_macro2::TokenStream { text.parse().expect("it lexes") };
        let deep = |refusal: Option<syn::Error>| {
            refusal.is_some_and(|error| error.to_string().contains("levels deep"))
        };
        assert!(parse_file(&limit).is_ok(), "parse_file reads the limit");
        assert!(deep(parse_file(&over).err()), "parse_file refuses one level more");
        assert!(super::parse_spanned(&limit).is_ok(), "the spanned parse reads the limit");
        assert!(deep(super::parse_spanned(&over).err()), "and refuses one level more");
        assert!(super::parse_tokens(tokens(&limit)).is_ok(), "the parse of tokens reads the limit");
        assert!(deep(super::parse_tokens(tokens(&over)).err()), "and refuses one level more");
    }
}
