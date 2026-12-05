//! Rules decided on tokens, where the syntax tree does not look.
//!
//! `syn` keeps the arguments of a macro invocation and the inside of an attribute as raw tokens,
//! so a syntax rule sees neither `assert!(libm::sqrt(x) > 0.0)` nor
//! `#[cfg_attr(all(), expect(..))]`. The rules here read those tokens directly.
//!
//! Token trees nest. Every walk over tokens here uses an explicit work list with a bound and no
//! recursion, because the no-recursion lint also checks `xtask` (ADR-0006). The one walk over a
//! syntax tree, the `assertion-shape` rule's search for `assert!` invocations, goes through
//! `syn::visit` under the tooling exception that `rust_source` states: the depth is bounded by
//! the nesting of one file, and the recursion happens inside `syn`. That rule then reads each
//! condition's tokens.

use std::path::Path;

use proc_macro2::{Delimiter, Group, Ident, Literal, TokenStream, TokenTree};
use syn::parse::{ParseStream, Parser};
use syn::visit::{self, Visit};
use syn::{BinOp, Expr, Lit, UnOp};

use super::Violation;

/// Upper bound on the token groups in one file, so the walk is bounded.
const TOKEN_GROUPS_MAX: u32 = 4_000_000;

/// Every token sequence in `stream`: the stream itself and the content of every group inside
/// it, at any depth. Tokens that are neighbours in the source are neighbours in one sequence.
#[must_use]
pub(crate) fn sequences(stream: TokenStream) -> Vec<Vec<TokenTree>> {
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
    panic!("more than {TOKEN_GROUPS_MAX} token groups in one stream");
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
    let mut rest = sequence;
    for _ in 0..sequence.len() {
        let [tree, after @ ..] = rest else {
            break;
        };
        rest = after;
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

/// True if `tree` is the punctuation `character`.
pub(crate) fn is_punct(tree: &TokenTree, character: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == character)
}

/// The id of the rule that an assertion's condition is neither an equality nor a conjunction.
const ASSERTION_SHAPE: &str = "assertion-shape";

/// Files that `assertion-shape` skips: compiler test input, whose code is part of the case.
const ASSERTION_SHAPE_EXEMPT: &str = "lints/ui";

/// What is wrong with the condition of an `assert!`.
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
    /// The fix that the report names.
    const fn fix(self) -> &'static str {
        match self {
            Self::Equality => {
                "write `assert_eq!(a, b, ..)`, which prints both sides. If the sides are \
                 floats, compare within a named tolerance instead: `assert_eq!` is only for \
                 an exact sentinel or a bitwise determinism test"
            }
            Self::Inequality => {
                "write `assert_ne!(a, b, ..)`, which prints both sides. If the sides are \
                 floats, compare within a named tolerance instead: `assert_ne!` is only for \
                 an exact sentinel or a bitwise determinism test"
            }
            Self::Conjunction => {
                "write one assertion per condition, which says which of them failed"
            }
        }
    }
}

/// The shape problem of an `assert!` whose arguments are `arguments`, if it has one: its
/// condition is `a == b`, `a != b` or `a && b` at the top. A comparison with a float literal
/// on either side is no problem here, because `clippy::float_cmp` covers it.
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

/// Every `assert!` inside the tokens of a macro, at any depth, as the line of its `!` and its
/// shape problem: syn keeps a macro's arguments and a `macro_rules!` body as tokens, so the
/// syntax walk does not see them. Their conditions are read as [`macro_assertion_shape`] says.
#[must_use]
pub(crate) fn nested_assertion_shapes(tokens: TokenStream) -> Vec<(u32, AssertionShape)> {
    let mut found = Vec::new();
    for sequence in sequences(tokens) {
        for window in sequence.array_windows::<3>() {
            let [TokenTree::Ident(name), bang, TokenTree::Group(arguments)] = window else {
                continue;
            };
            if name != "assert" || !is_punct(bang, '!') {
                continue;
            }
            let Some(shape) = macro_assertion_shape(&arguments.stream()) else {
                continue;
            };
            let line = u32::try_from(bang.span().start().line);
            found.push((line.expect("source files have fewer than 2^32 lines"), shape));
        }
    }
    assert!(found.iter().all(|&(line, _)| line > 0), "lines count from 1");
    found
}

/// The shape problem of an `assert!` whose arguments `arguments` lie in a macro's tokens, where
/// metavariables may stand in the condition. Each repetition among the arguments' top-level
/// tokens is written out twice with its separator, so `$($c)&&+` reads as `($c) && ($c)` and
/// the parser decides the top operator: `assert!($($c)&&+)` is a conjunction, and
/// `assert!($x || $($c)&&+)` is not. Then a metavariable such as `$a` is read as the name `a`,
/// so that `assert!($a == $b)` parses: the `$` sign is dropped where the token printer sets it
/// apart, `$ a`, which leaves literals such as `'$'` alone.
fn macro_assertion_shape(arguments: &TokenStream) -> Option<AssertionShape> {
    let unrolled = unrolled_repetitions(arguments);
    let named = unrolled.replace("$ ", "");
    assert!(named.len() <= unrolled.len(), "dropping signs never adds text");
    named.parse::<TokenStream>().ok().and_then(assertion_shape)
}

/// Upper bound on the separator tokens of one repetition: a separator is one Rust token, which
/// `proc_macro2` splits into one punctuation per character, and the longest, such as `<<=` or
/// `..=`, have three.
const REPETITION_SEPARATOR_MAX: usize = 3;

/// The text of `arguments` with each top-level repetition `$(inner) sep op` written out as
/// `(inner) sep (inner)`, or as `(inner)` when it has no separator. A `$` before a group that
/// no repetition operator (`*`, `+` or `?`) follows is left as it is.
fn unrolled_repetitions(arguments: &TokenStream) -> String {
    let trees: Vec<TokenTree> = arguments.clone().into_iter().collect();
    let is_operator = |tree: &TokenTree| ['*', '+', '?'].iter().any(|&sign| is_punct(tree, sign));
    let mut unrolled = TokenStream::new();
    let mut skip_through = 0;
    for (index, tree) in trees.iter().enumerate() {
        if index < skip_through {
            continue;
        }
        let after = trees.get(index + 2..).unwrap_or_default();
        let repetition = if is_punct(tree, '$')
            && let Some(TokenTree::Group(inner)) = trees.get(index + 1)
        {
            let window = after.iter().take(REPETITION_SEPARATOR_MAX + 1);
            window.clone().position(is_operator).map(|count| (inner, window.take(count)))
        } else {
            None
        };
        let Some((inner, separators)) = repetition else {
            unrolled.extend([tree.clone()]);
            continue;
        };
        let once = Group::new(Delimiter::Parenthesis, inner.stream());
        unrolled.extend([TokenTree::Group(once.clone())]);
        let separator: Vec<TokenTree> = separators.cloned().collect();
        if !separator.is_empty() {
            unrolled.extend(separator.iter().cloned());
            unrolled.extend([TokenTree::Group(once)]);
        }
        skip_through = index + 3 + separator.len();
    }
    assert!(skip_through <= trees.len(), "a repetition ends inside the arguments");
    unrolled.to_string()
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

/// Reports every `assert!` in `file` whose condition has an [`AssertionShape`] problem, except
/// in const contexts, where `assert_eq!` cannot run, and in `lints/ui/`. An `assert!` inside a
/// macro's tokens counts too ([`nested_assertion_shapes`]).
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
        .map(|&(line, shape)| {
            let message = format!("{} (TIGER_STYLE.md, Assertions)", shape.fix());
            Violation::new(path, line, ASSERTION_SHAPE, message)
        })
        .collect();
    assert!(violations.iter().all(|violation| violation.line > 0), "lines count from 1");
    violations
}

/// Finds the `assert!` invocations whose condition has a shape problem, outside const contexts.
struct AssertionFinder {
    /// Depth of const contexts around the current node: constants, statics, `const fn` bodies
    /// and `const` blocks.
    const_depth: u32,
    /// The line of each problem, and the problem.
    found: Vec<(u32, AssertionShape)>,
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
        let is_assert = node.path.segments.last().is_some_and(|last| last.ident == "assert");
        if is_assert
            && self.const_depth == 0
            && let Some(shape) = assertion_shape(node.tokens.clone())
        {
            let line = u32::try_from(node.bang_token.span.start().line);
            self.found.push((line.expect("source files have fewer than 2^32 lines"), shape));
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use proc_macro2::TokenStream;

    use super::{
        AssertionShape, assertion_shape, assertion_shapes, findings, sequences,
        unrolled_repetitions,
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

    // Goal: every group at any depth is one sequence, and an empty stream is one empty sequence.
    #[test]
    fn sequences_cover_every_group() {
        let stream: TokenStream = "a (b [c] {d}) e".parse().unwrap();
        let mut lengths: Vec<usize> = sequences(stream).iter().map(Vec::len).collect();
        lengths.sort_unstable();
        assert_eq!(lengths, [1, 1, 3, 3], "the two inner groups, the outer group and the stream");
        assert_eq!(sequences(TokenStream::new()).len(), 1);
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

    // Goal: an `assert!` whose condition is `==`, `!=` or `&&` at the top is reported, on the
    // line of its `!`, with the fix that suits its operator, also inside a macro's tokens, where
    // `$a` reads as `a`, a literal `'$'` stays, and a repetition with a separator reads as
    // written out twice, so one joined by `&&` is a conjunction unless `||` is the top operator.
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
        assert_eq!(shape_lines("    debug_assert!(a && b);\n    assert_eq!(a, b);"), []);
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
        let sign = "macro_rules! m {\n    ($a:expr) => { assert!($a != '$', \"m\"); };\n}\n";
        assert_eq!(shape_lines_at("xtask/src/a.rs", sign), [2], "a literal `'$'` stays");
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
}
