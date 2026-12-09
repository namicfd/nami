//! `nami_test_gate_in_body`: no `test` predicate inside a function body, or the initialiser of a
//! `const` or `static`, that is not test code, so that the code a test runs is the code that
//! ships.
//!
//! The lint runs before macro expansion, where `cfg` has not yet removed anything: a
//! `#[cfg(test)]` statement is still in the tree, and `cfg!(test)` is still a macro call. It
//! keeps two stacks as the compiler's walk enters and leaves nodes: the bodies it is inside
//! (function bodies, and the initialisers of `const` and `static` items, which ship as well), and
//! the attribute lists that make a node test code. Test code is a `#[test]`
//! function, and anything under a `cfg` whose predicate implies `test`: `test` itself, an
//! `all(..)` with a part that implies it, or an `any(..)` whose every part does. Code under
//! `any(test, unix)` also builds outside tests, so it is not test code. A module in a file of its
//! own, `#[cfg(test)] mod tests;`, reaches the lint with its own attributes only, and its `cfg`
//! already found true: the lint reads that trace of the `cfg` too. Inside a body, outside test
//! code, it reports:
//!
//! - an attribute `cfg` whose predicate names `test` (`#[cfg(test)]`, `#[cfg(not(test))]`,
//!   `#[cfg(any(test, unix))]`), on a statement, an expression, an item, a match arm or a field;
//! - an attribute `cfg_attr` that names `test` and applies a `cfg`, such as `#[cfg_attr(test,
//!   cfg(any()))]`, which removes code under test;
//! - a call `cfg!(..)` whose predicate names `test`, and a `cfg!` or an attribute `cfg` whose
//!   predicate names `test` inside the tokens of another macro's call, such as
//!   `assert!(!cfg!(test))` or `vec![1, #[cfg(test)] 2]`.
//!
//! Each walk reads at most [`PARTS_MAX`] parts: the parts of a predicate, the attributes that a
//! `cfg_attr` applies, or the token groups of an attribute's arguments or of a macro call, each
//! of which it reads whole. One that holds more is reported as too large to read, and counts as
//! no test code; the lint never panics on it. A `cfg` predicate is read, and so reported,
//! wherever it is, since it decides what is test code; a macro call and a `cfg_attr` are read
//! only inside a body, outside test code.
//!
//! # Known gaps
//!
//! - A `test` predicate outside a body, such as a `#[cfg(test)]` function beside one without it, or
//!   a parameter's attribute, `fn f(#[cfg(test)] x: u32)`, is not seen.
//! - A `cfg_attr` that applies no `cfg` is not seen: it changes attributes, not which code is
//!   built.
//! - A `cfg_attr` that applies a `cfg`, inside another macro's tokens, `vec![#[cfg_attr(test,
//!   cfg(any()))] 1]`, is not seen.
//! - A `cfg!` that a `macro_rules!` body writes, or that a macro builds from parts, is not seen,
//!   nor is code that a macro expands to.
//! - A module in a file of its own below an inline test module, `#[cfg(test)] mod a { mod b; }`,
//!   reaches the lint without its parent's attributes, so a gate in `b` is reported although it is
//!   test code. Put the `cfg` on `mod b;` too.

use clippy_utils::diagnostics::span_lint;
use rustc_ast::attr::data_structures::CfgEntry;
use rustc_ast::token::{Delimiter, Token, TokenKind};
use rustc_ast::tokenstream::{TokenStream, TokenTree};
use rustc_ast::{
    AssocItemKind, AttrId, AttrKind, Attribute, Item, ItemKind, MacCall, MetaItem, MetaItemInner,
    SyntheticAttr,
};
use rustc_lint::{EarlyContext, Lint};
use rustc_span::{Span, sym};

/// The most parts that one walk reads: the parts of one predicate, the token groups of one
/// attribute's arguments or of one macro call, or the attributes that one `cfg_attr` applies.
pub const PARTS_MAX: usize = 10_000;

/// A predicate or a macro call with more than [`PARTS_MAX`] parts, which the lint does not read.
#[derive(Debug)]
struct TooLarge;

/// Where the walk is: the bodies it is inside, and the attribute lists that make it test code.
#[derive(Default)]
pub struct Scopes {
    /// The span of each body that the walk is inside, outermost first: a function body, or the
    /// initialiser of a `const` or `static`.
    bodies: Vec<Span>,
    /// The attribute ids of each node that the walk is inside and that is test code.
    tests: Vec<Vec<AttrId>>,
    /// For each attribute list that the walk is inside, whether it pushed onto `tests`.
    entered: Vec<bool>,
}

impl Scopes {
    /// Enters the attributes of a node: a node with `#[test]`, or a `cfg` whose predicate implies
    /// `test`, is test code. A predicate too large to read is reported here, and implies nothing;
    /// [`Scopes::check_attribute`] then leaves it alone, so it is reported once.
    pub fn enter_attributes(
        &mut self,
        context: &EarlyContext<'_>,
        lint: &'static Lint,
        attributes: &[Attribute],
    ) {
        let mut is_test = false;
        for attribute in attributes {
            match is_test_scope(attribute) {
                Ok(scope) => is_test = is_test || scope,
                Err(TooLarge) => report_too_large(context, lint, attribute.span),
            }
        }
        if is_test {
            self.tests.push(attributes.iter().map(|attribute| attribute.id).collect());
        }
        self.entered.push(is_test);
    }

    /// Leaves the attributes of a node, which [`Scopes::enter_attributes`] entered.
    pub fn leave_attributes(&mut self) {
        let entered = self.entered.pop();
        assert!(entered.is_some(), "every attribute list left was entered");
        if entered == Some(true) {
            let left = self.tests.pop();
            assert!(left.is_some(), "every test scope left was entered");
        }
    }

    /// Enters an item: a function's body, or a `const`'s or `static`'s initialiser, is pushed.
    pub fn enter_item(&mut self, item: &Item) {
        if let Some(body) = item_body(item) {
            self.bodies.push(body);
        }
    }

    /// Leaves an item, which [`Scopes::enter_item`] entered.
    pub fn leave_item(&mut self, item: &Item) {
        if let Some(body) = item_body(item) {
            let left = self.bodies.pop();
            assert_eq!(left, Some(body), "the body left is the one entered");
        }
    }

    /// Enters an associated item of an `impl` or a trait: a method's body, or an associated
    /// `const`'s initialiser, is pushed.
    pub fn enter_associated(&mut self, item: &Item<AssocItemKind>) {
        if let Some(body) = associated_body(item) {
            self.bodies.push(body);
        }
    }

    /// Leaves an associated item, which [`Scopes::enter_associated`] entered.
    pub fn leave_associated(&mut self, item: &Item<AssocItemKind>) {
        if let Some(body) = associated_body(item) {
            let left = self.bodies.pop();
            assert_eq!(left, Some(body), "the body left is the one entered");
        }
    }

    /// Reports `attribute` if it gates code on `test`, inside a body (a function body, or a
    /// `const`'s or `static`'s initialiser) and outside test code. The node that holds `attribute`
    /// does not count as test code here. An attribute whose predicate is too large to read was
    /// reported on entry, and is left alone.
    pub fn check_attribute(
        &self,
        context: &EarlyContext<'_>,
        lint: &'static Lint,
        attribute: &Attribute,
    ) {
        let in_body = self.bodies.iter().any(|body| body.contains(attribute.span));
        let in_test = self.tests.iter().any(|scope| !scope.contains(&attribute.id));
        if !in_body || in_test || is_test_scope(attribute).is_err() {
            return;
        }
        match is_test_predicate(attribute).and_then(|gate| Ok(gate || is_test_removal(attribute)?))
        {
            Ok(true) => report(context, lint, attribute.span, "the attribute"),
            Ok(false) => {}
            Err(TooLarge) => report_too_large(context, lint, attribute.span),
        }
    }

    /// Reports `call` if it is a `cfg!` whose predicate names `test`, or holds one, or an
    /// attribute `cfg` that names `test`, in its tokens, inside a body (a function body, or a
    /// `const`'s or `static`'s initialiser) and outside test code.
    pub fn check_macro_call(
        &self,
        context: &EarlyContext<'_>,
        lint: &'static Lint,
        call: &MacCall,
    ) {
        let span = call.span();
        let in_body = self.bodies.iter().any(|body| body.contains(span));
        if !in_body || !self.tests.is_empty() {
            return;
        }
        let is_configuration_macro =
            call.path.segments.last().is_some_and(|segment| segment.ident.name == sym::cfg);
        let gates = if is_configuration_macro {
            names_test(&call.args.tokens)
                .map(|named| if named { vec![(span, "`cfg!`")] } else { Vec::new() })
        } else {
            nested_gates(&call.args.tokens)
        };
        match gates {
            Ok(gates) => {
                for (inner, what) in gates {
                    report(context, lint, inner, what);
                }
            }
            Err(TooLarge) => report_too_large(context, lint, span),
        }
    }
}

/// The span of `item`'s body: a function's body, or a `const`'s or `static`'s initialiser.
fn item_body(item: &Item) -> Option<Span> {
    match &item.kind {
        ItemKind::Fn(function) => function.body.as_ref().map(|body| body.span),
        ItemKind::Const(constant) => constant.body.as_ref().map(|body| body.span),
        ItemKind::Static(stored) => stored.expr.as_ref().map(|body| body.span),
        _ => None,
    }
}

/// The span of an associated item's body: a method's body, or a `const`'s initialiser.
fn associated_body(item: &Item<AssocItemKind>) -> Option<Span> {
    match &item.kind {
        AssocItemKind::Fn(function) => function.body.as_ref().map(|body| body.span),
        AssocItemKind::Const(constant) => constant.body.as_ref().map(|body| body.span),
        _ => None,
    }
}

/// Reports the `test` predicate of `what` at `span`.
fn report(context: &EarlyContext<'_>, lint: &'static Lint, span: Span, what: &str) {
    span_lint(
        context,
        lint,
        span,
        format!(
            "{what} gates code on `test` inside a function body or a `const` or `static` that \
             is not test code, so the code that a test runs is not the code that ships; move what \
             differs into a parameter that the test passes, or into test code"
        ),
    );
}

/// Reports a predicate or a macro call at `span` that holds more than [`PARTS_MAX`] parts.
fn report_too_large(context: &EarlyContext<'_>, lint: &'static Lint, span: Span) {
    span_lint(
        context,
        lint,
        span,
        format!(
            "this holds more than {PARTS_MAX} parts, more than the lint reads, so it cannot tell \
             whether it gates code on `test`; split it"
        ),
    );
}

/// True for `#[test]`, for a `cfg` whose predicate implies `test`, and for the trace of such a
/// `cfg` once the compiler has found it true: the attributes of a module in a file of its own,
/// `#[cfg(test)] mod tests;`, reach the lint in that form.
fn is_test_scope(attribute: &Attribute) -> Result<bool, TooLarge> {
    match &attribute.kind {
        AttrKind::Synthetic(synthetic) => match &**synthetic {
            SyntheticAttr::CfgTrace(entry) => Ok(Predicate::of_entry(entry)?.implies_test()),
            SyntheticAttr::CfgAttrTrace(_) => Ok(false),
        },
        AttrKind::Normal(_) if attribute.has_name(sym::test) => Ok(true),
        AttrKind::Normal(_) if attribute.has_name(sym::cfg) => {
            let list = attribute.meta_item_list().unwrap_or_default();
            let [MetaItemInner::MetaItem(meta)] = list.as_slice() else {
                return Ok(false);
            };
            Ok(Predicate::of_meta(meta)?.implies_test())
        }
        AttrKind::Normal(_) | AttrKind::DocComment(..) => Ok(false),
    }
}

/// True for an attribute `cfg(..)` whose predicate names `test`, at any depth.
fn is_test_predicate(attribute: &Attribute) -> Result<bool, TooLarge> {
    if !attribute.has_name(sym::cfg) {
        return Ok(false);
    }
    attribute_names_test(attribute)
}

/// True for an attribute `cfg_attr(..)` that names `test` and applies a `cfg`, at any depth of
/// `cfg_attr`: it removes code under test, or outside it.
fn is_test_removal(attribute: &Attribute) -> Result<bool, TooLarge> {
    if !attribute.has_name(sym::cfg_attr) || !attribute_names_test(attribute)? {
        return Ok(false);
    }
    let list = attribute.meta_item_list().unwrap_or_default();
    let mut pending: Vec<MetaItemInner> = list.iter().skip(1).cloned().collect();
    for _ in 0..=PARTS_MAX {
        let Some(applied) = pending.pop() else {
            return Ok(false);
        };
        if applied.has_name(sym::cfg) {
            return Ok(true);
        }
        if applied.has_name(sym::cfg_attr) {
            pending.extend(applied.meta_item_list().unwrap_or_default().iter().skip(1).cloned());
        }
    }
    Err(TooLarge)
}

/// True if the tokens of `attribute`'s arguments name `test`, at any depth. The caller has
/// checked the attribute's name, which only a normal attribute, `#[..]`, has.
fn attribute_names_test(attribute: &Attribute) -> Result<bool, TooLarge> {
    assert!(
        matches!(attribute.kind, AttrKind::Normal(_)),
        "only a normal attribute has the name that the caller checked"
    );
    names_test(&attribute.get_normal_item().args.inner_tokens())
}

/// The kind of one part of a `cfg` predicate, for [`Predicate::implies_test`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    /// `test`.
    Test,
    /// `all(..)`.
    All,
    /// `any(..)`.
    Any,
    /// `not(..)`.
    Not,
    /// Any other name, `name = "value"`, `true`, `false` or `version(..)`.
    Other,
}

/// A `cfg` predicate as a list of parts, each after its parent, with the children of each.
struct Predicate {
    /// The kind of each part; part 0 is the whole predicate.
    parts: Vec<Part>,
    /// The parts directly inside each part.
    children: Vec<Vec<usize>>,
}

impl Predicate {
    /// The predicate of an attribute `cfg(..)`, read from its meta item.
    fn of_meta(meta: &MetaItem) -> Result<Self, TooLarge> {
        let mut predicate = Self { parts: Vec::new(), children: Vec::new() };
        let mut pending: Vec<(&MetaItem, Option<usize>)> = vec![(meta, None)];
        for _ in 0..=PARTS_MAX {
            let Some((next, parent)) = pending.pop() else {
                return Ok(predicate);
            };
            let name = next.ident().map(|identifier| identifier.name);
            let part = match name {
                Some(name) if name == sym::test && next.is_word() => Part::Test,
                Some(name) if name == sym::all => Part::All,
                Some(name) if name == sym::any => Part::Any,
                Some(name) if name == sym::not => Part::Not,
                Some(_) | None => Part::Other,
            };
            let place = predicate.push(part, parent);
            if part != Part::Other {
                let inner = next.meta_item_list().unwrap_or_default();
                pending.extend(
                    inner
                        .iter()
                        .filter_map(MetaItemInner::meta_item)
                        .map(|item| (item, Some(place))),
                );
            }
        }
        Err(TooLarge)
    }

    /// The predicate that the compiler parsed and traced.
    fn of_entry(entry: &CfgEntry) -> Result<Self, TooLarge> {
        let mut predicate = Self { parts: Vec::new(), children: Vec::new() };
        let mut pending: Vec<(&CfgEntry, Option<usize>)> = vec![(entry, None)];
        for _ in 0..=PARTS_MAX {
            let Some((next, parent)) = pending.pop() else {
                return Ok(predicate);
            };
            let (part, inner): (Part, Vec<&CfgEntry>) = match next {
                CfgEntry::NameValue { name, value: None, .. } if *name == sym::test => {
                    (Part::Test, Vec::new())
                }
                CfgEntry::All(entries, _) => (Part::All, entries.iter().collect()),
                CfgEntry::Any(entries, _) => (Part::Any, entries.iter().collect()),
                CfgEntry::Not(inner, _) => (Part::Not, vec![&**inner]),
                _ => (Part::Other, Vec::new()),
            };
            let place = predicate.push(part, parent);
            pending.extend(inner.into_iter().map(|child| (child, Some(place))));
        }
        Err(TooLarge)
    }

    /// Adds `part` below `parent`, and returns its place.
    fn push(&mut self, part: Part, parent: Option<usize>) -> usize {
        let place = self.parts.len();
        self.parts.push(part);
        self.children.push(Vec::new());
        if let Some(parent) = parent {
            assert!(parent < place, "a parent comes before its children");
            self.children[parent].push(place);
        }
        place
    }

    /// True if the predicate holds only where `test` does: `test`, an `all(..)` with a part
    /// that implies it, or a non-empty `any(..)` whose every part does. `not(..)` and every
    /// other part imply nothing. A predicate has a part, the whole, so part 0 is there.
    fn implies_test(&self) -> bool {
        let mut implies = vec![false; self.parts.len()];
        for place in (0..self.parts.len()).rev() {
            let children = &self.children[place];
            implies[place] = match self.parts[place] {
                Part::Test => true,
                Part::All => children.iter().any(|child| implies[*child]),
                Part::Any => !children.is_empty() && children.iter().all(|child| implies[*child]),
                Part::Not | Part::Other => false,
            };
        }
        implies.first() == Some(&true)
    }
}

/// True if `tokens` hold the identifier `test`, at any depth of groups.
fn names_test(tokens: &TokenStream) -> Result<bool, TooLarge> {
    let mut pending = vec![tokens.clone()];
    for _ in 0..=PARTS_MAX {
        let Some(stream) = pending.pop() else {
            return Ok(false);
        };
        for tree in stream.iter() {
            match tree {
                TokenTree::Token(token, _) if is_identifier(token, sym::test) => return Ok(true),
                TokenTree::Token(..) => {}
                TokenTree::Delimited(.., inner) => pending.push(inner.clone()),
            }
        }
    }
    Err(TooLarge)
}

/// The gates on `test` in `tokens`, at any depth of groups, with their spans: each call
/// `cfg!(..)` and each attribute `#[cfg(..)]` whose predicate names `test`.
fn nested_gates(tokens: &TokenStream) -> Result<Vec<(Span, &'static str)>, TooLarge> {
    let mut found = Vec::new();
    let mut pending = vec![tokens.clone()];
    for _ in 0..=PARTS_MAX {
        let Some(stream) = pending.pop() else {
            return Ok(found);
        };
        let trees: Vec<&TokenTree> = stream.iter().collect();
        for (place, tree) in trees.iter().enumerate() {
            let TokenTree::Delimited(span, _, delimiter, inner) = tree else {
                continue;
            };
            pending.push(inner.clone());
            let before = place.checked_sub(1).map(|start| trees[start]);
            let call = place.checked_sub(2).map(|start| (trees[start], trees[start + 1]));
            if let Some((TokenTree::Token(name, _), TokenTree::Token(bang, _))) = call
                && is_identifier(name, sym::cfg)
                && bang.kind == TokenKind::Bang
                && names_test(inner)?
            {
                found.push((name.span.to(span.entire()), "`cfg!`"));
            } else if let Some(TokenTree::Token(pound, _)) = before
                && pound.kind == TokenKind::Pound
                && *delimiter == Delimiter::Bracket
                && is_test_attribute_tokens(inner)?
            {
                found.push((pound.span.to(span.entire()), "the attribute"));
            }
        }
    }
    Err(TooLarge)
}

/// True if `tokens`, the inside of `#[..]`, are `cfg(..)` with a predicate that names `test`.
fn is_test_attribute_tokens(tokens: &TokenStream) -> Result<bool, TooLarge> {
    let mut trees = tokens.iter();
    let Some(TokenTree::Token(name, _)) = trees.next() else {
        return Ok(false);
    };
    let Some(TokenTree::Delimited(.., predicate)) = trees.next() else {
        return Ok(false);
    };
    Ok(is_identifier(name, sym::cfg) && names_test(predicate)?)
}

/// True if `token` is the identifier `name`, raw or not.
fn is_identifier(token: &Token, name: rustc_span::Symbol) -> bool {
    token.ident().is_some_and(|(identifier, _raw)| identifier.name == name)
}

/// The UI cases at the limit of each walk, [`PARTS_MAX`] parts, which the lint reads, and one
/// part over it, which it reports as too large. They are too long to write by hand, so they
/// are built here from [`PARTS_MAX`], and `limit_cases_are_generated` checks that the files in
/// `ui/` are what this module builds.
#[cfg(test)]
mod tests {
    use super::PARTS_MAX;

    /// The widest line of a generated case, as of any Rust source in nami.
    const LINE_MAX: usize = 100;

    /// The note at the top of every generated case.
    const GENERATED: &str = "// Generated by the test `limit_cases_are_generated` in\n\
                             // `lints/src/test_gate_in_body.rs`, which checks it. \
                             Do not edit it by hand.\n";

    /// One statement of a body case: a comment, then `head`, `count` copies of `item`, and
    /// `tail`.
    struct Statement {
        /// What the statement shows, and whether it fires.
        comment: &'static str,
        /// The text before the copies.
        head: &'static str,
        /// The text that is copied.
        item: &'static str,
        /// How many copies there are.
        count: usize,
        /// The text after the copies.
        tail: &'static str,
    }

    /// The statements of the body cases: the walks over an attribute's predicate, the attributes
    /// that a `cfg_attr` applies, and the token groups of an attribute or a macro call, each at
    /// [`PARTS_MAX`] parts and one over; and a `cfg!` and a `#[cfg(..)]` in a macro's tokens whose
    /// predicates are over.
    const STATEMENTS: [Statement; 10] = [
        Statement {
            comment: "Does not fire: the limit's parts, but none inside `target(..)`, \
                      which are not read.",
            head: "#[cfg(any(not(unix), target(os = \"linux\"),",
            item: "unix,",
            count: PARTS_MAX - 4,
            tail: "))] let predicate_at = 1;",
        },
        Statement {
            comment: "Fires: one part more, counting the one inside `not(..)`, is too large.",
            head: "#[cfg(any(not(test),",
            item: "unix,",
            count: PARTS_MAX - 2,
            tail: "))] let predicate_over = 1;",
        },
        Statement {
            comment: "Does not fire: a `cfg_attr` applying the limit's attributes, one nested.",
            head: "#[cfg_attr(test, cfg_attr(unix),",
            item: "a,",
            count: PARTS_MAX - 1,
            tail: ")] let applied_at = 1;",
        },
        Statement {
            comment: "Fires: a `cfg_attr` that applies one attribute more is too large.",
            head: "#[cfg_attr(test,",
            item: "a,",
            count: PARTS_MAX + 1,
            tail: ")] let applied_over = 1;",
        },
        Statement {
            comment: "Does not fire: an attribute whose tokens hold the limit's groups.",
            head: "#[cfg_attr(any(), foo(",
            item: "(),",
            count: PARTS_MAX - 3,
            tail: "))] let tokens_at = 1;",
        },
        Statement {
            comment: "Fires: an attribute whose tokens hold one group more is too large.",
            head: "#[cfg_attr(any(), foo(",
            item: "(),",
            count: PARTS_MAX - 2,
            tail: "))] let tokens_over = 1;",
        },
        Statement {
            comment: "Does not fire: a macro call whose tokens hold the limit's groups.",
            head: "ignore! {",
            item: "(),",
            count: PARTS_MAX - 1,
            tail: "}",
        },
        Statement {
            comment: "Fires: a macro call whose tokens hold one group more is too large.",
            head: "ignore! {",
            item: "(),",
            count: PARTS_MAX,
            tail: "}",
        },
        Statement {
            comment: "Fires: a `cfg!` in a macro's tokens with too many groups.",
            head: "ignore! { cfg!(",
            item: "(),",
            count: PARTS_MAX,
            tail: ") }",
        },
        Statement {
            comment: "Fires: a `#[cfg(..)]` in a macro's tokens with too many groups.",
            head: "ignore! { #[cfg(",
            item: "(),",
            count: PARTS_MAX,
            tail: ")] }",
        },
    ];

    /// The generated cases, as their file names in `ui/` and their text, every line at most
    /// [`LINE_MAX`] columns wide.
    fn cases() -> [(&'static str, String); 4] {
        let (predicates, others) = STATEMENTS.split_at(2);
        let cases = [
            (
                "test_gate_limit_predicate.rs",
                body_case(
                    predicates,
                    "// UI test for `nami_test_gate_in_body` at the limit of its walk over a \
                     predicate's parts,",
                    "// `target(..)` in a predicate is unstable.\n\
                     #![feature(cfg_target_compact)]\n\n",
                ),
            ),
            (
                "test_gate_limit_body.rs",
                body_case(
                    others,
                    "// UI test for `nami_test_gate_in_body` at the limit of its walks over the \
                     attributes that\n// a `cfg_attr` applies and the token groups of an \
                     attribute or a macro call,",
                    "",
                ),
            ),
            ("test_gate_limit_trace_at.rs", trace_case(PARTS_MAX)),
            ("test_gate_limit_trace_over.rs", trace_case(PARTS_MAX + 1)),
        ];
        for (name, case) in &cases {
            let wide = case.lines().position(|line| line.len() > LINE_MAX);
            assert!(wide.is_none(), "line {wide:?} of {name} is wider than {LINE_MAX}");
        }
        cases
    }

    /// `count` copies of `item` after `first`, wrapped into lines that start with `indent` and are
    /// at most [`LINE_MAX`] columns wide.
    fn listed(first: &str, item: &str, count: usize, indent: &str) -> String {
        let mut text = String::from(first);
        let mut column = indent.len() + first.len();
        for _ in 0..count {
            let width = item.len();
            if column + width > LINE_MAX {
                text.push('\n');
                text.push_str(indent);
                column = indent.len();
            }
            text.push_str(item);
            column += width;
        }
        assert!(text.lines().all(|line| line.len() <= LINE_MAX), "every line fits");
        text
    }

    /// The text of one statement of a body case, as the initialiser of a `const`, which the lint
    /// reads as a body, and whose layout rustfmt leaves alone.
    fn statement(statement: &Statement) -> String {
        let list = listed("", statement.item, statement.count, "        ");
        format!(
            "// {}\n#[rustfmt::skip]\nconst _: () = {{\n    {}\n        {}\n    {}\n}};\n\n",
            statement.comment,
            statement.head,
            list.trim_end(),
            statement.tail
        )
    }

    /// The case of `statements`, whose walks `walks` names, in comment lines that end with a
    /// comma, with the crate's attributes `prelude`. Two files hold [`STATEMENTS`], since one
    /// would be over the size limit of tidy's `file-size`.
    fn body_case(statements: &[Statement], walks: &str, prelude: &str) -> String {
        assert!(!statements.is_empty(), "a body case holds a statement");
        assert!(walks.starts_with("// "), "`walks` is comment lines");
        assert!(walks.ends_with(','), "`walks` ends with a comma");
        let statements: String = statements.iter().map(statement).collect();
        format!(
            "{GENERATED}\n{walks}\n// {PARTS_MAX} parts, and one part over it. Each case is a \
             `const`'s initialiser, a body to\n// the lint. At the limit the lint reads the input; \
             over it, it reports the input as too\n// large, once.\n\n{prelude}/// Takes any \
             tokens and expands to nothing.\nmacro_rules! ignore {{\n    ($($tokens:tt)*) => \
             {{}};\n}}\n\n{statements}fn main() {{}}\n"
        )
    }

    /// The case for the walk over the predicate that the compiler traced, on a module in a file of
    /// its own: `any(not(test), unix, ..)` of `parts` parts, two of them `not(test)`, which the
    /// lint reads at the limit and reports as too large over it. The module's file,
    /// `test_gate_limit_module.rs`, reports nothing, so every report of the case is in the case's
    /// own file, where the ratchet looks.
    fn trace_case(parts: usize) -> String {
        assert!(parts > 3, "the predicate holds `any`, `not` and `test`");
        let predicate = listed("    any(not(test),", "unix,", parts - 3, "        ");
        let verdict = if parts > PARTS_MAX { "reports it as too large" } else { "reads it" };
        format!(
            "// compile-flags: --test\n\n{GENERATED}\n// UI test for `nami_test_gate_in_body` \
             on the traced predicate of a module in a file of\n// its own, of {parts} parts, where \
             the limit is {PARTS_MAX}: the lint {verdict}.\n\n\
             /// Declares the module under the predicate `$p`.\n\
             macro_rules! gated {{\n    ($p:meta) => {{\n        #[cfg($p)]\n        mod \
             test_gate_limit_module;\n    }};\n}}\n\ngated! {{\n{predicate}\n    )\n}}\n"
        )
    }

    // Goal: the cases at the limits of the walks, too long to write by hand, are what this module
    // builds from the limit. A case that differs is written again, and the test fails, so that the
    // new text is reviewed and committed.
    #[test]
    fn limit_cases_are_generated() {
        let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo runs the test");
        let directory = std::path::Path::new(&manifest).join("ui");
        let mut rewritten: Vec<&str> = Vec::new();
        for (name, case) in cases() {
            let path = directory.join(name);
            if std::fs::read_to_string(&path).ok().as_deref() != Some(case.as_str()) {
                std::fs::write(&path, &case).expect("the case is written");
                rewritten.push(name);
            }
        }
        assert!(rewritten.is_empty(), "rewrote {rewritten:?} from the generator; commit them");
    }

    /// The traced attribute `trace`, as the compiler leaves it on a module in a file of its own.
    fn traced(trace: super::SyntheticAttr) -> super::Attribute {
        super::Attribute {
            kind: super::AttrKind::Synthetic(Box::new(trace)),
            id: super::AttrId::from_u32(0),
            style: rustc_ast::AttrStyle::Outer,
            span: rustc_span::DUMMY_SP,
        }
    }

    /// The traced predicate that is the name `name` alone.
    fn named(name: rustc_span::Symbol) -> super::CfgEntry {
        super::CfgEntry::NameValue { name, value: None, span: rustc_span::DUMMY_SP }
    }

    // Goal: the trace of a `cfg`, such as `test` or `any(..)`, makes test code only when its
    // predicate implies `test`, and the trace of a `cfg_attr` never does, whatever predicate it
    // records. A UI case shows these only through a gate in the module's own file, a report
    // outside the case's file, which the ratchet reads as the case's own; and a gate in a UI case
    // counts as a test's skip.
    #[test]
    fn traces_make_test_code_only_through_test() {
        let scope = |trace| super::is_test_scope(&traced(trace)).expect("one part is read");
        assert!(scope(super::SyntheticAttr::CfgTrace(named(super::sym::test))), "cfg(test)");
        let other = super::SyntheticAttr::CfgTrace(named(super::sym::debug_assertions));
        assert!(!scope(other), "another name implies no `test`");
        let any = |names: &[rustc_span::Symbol]| {
            let entries = names.iter().map(|name| named(*name)).collect();
            super::SyntheticAttr::CfgTrace(super::CfgEntry::Any(entries, rustc_span::DUMMY_SP))
        };
        assert!(scope(any(&[super::sym::test])), "every part of `any(test)` implies `test`");
        let mixed = any(&[super::sym::test, super::sym::debug_assertions]);
        assert!(!scope(mixed), "a part of `any(test, debug_assertions)` implies no `test`");
        let applied = super::SyntheticAttr::CfgAttrTrace(named(super::sym::test));
        assert!(!scope(applied), "a `cfg_attr` builds the same code whatever it applies");
    }
}
