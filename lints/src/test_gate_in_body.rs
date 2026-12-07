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
//! Each walk reads at most [`PARTS_MAX`] parts: the parts of a predicate, or the token groups of
//! an attribute's arguments or of a macro call, each of which it reads whole. One that holds
//! more is reported as too large to read, and counts as no test code; the lint never panics on
//! it. A `cfg` predicate is read, and so reported, wherever it is, since it decides what is test
//! code; a macro call and a `cfg_attr` are read only inside a body, outside test code.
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
pub const PARTS_MAX: usize = 100_000;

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
        cx: &EarlyContext<'_>,
        lint: &'static Lint,
        attributes: &[Attribute],
    ) {
        let mut is_test = false;
        for attribute in attributes {
            match is_test_scope(attribute) {
                Ok(scope) => is_test = is_test || scope,
                Err(TooLarge) => report_too_large(cx, lint, attribute.span),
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
        cx: &EarlyContext<'_>,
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
            Ok(true) => report(cx, lint, attribute.span, "the attribute"),
            Ok(false) => {}
            Err(TooLarge) => report_too_large(cx, lint, attribute.span),
        }
    }

    /// Reports `call` if it is a `cfg!` whose predicate names `test`, or holds one, or an
    /// attribute `cfg` that names `test`, in its tokens, inside a body (a function body, or a
    /// `const`'s or `static`'s initialiser) and outside test code.
    pub fn check_macro_call(&self, cx: &EarlyContext<'_>, lint: &'static Lint, call: &MacCall) {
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
                    report(cx, lint, inner, what);
                }
            }
            Err(TooLarge) => report_too_large(cx, lint, span),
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
fn report(cx: &EarlyContext<'_>, lint: &'static Lint, span: Span, what: &str) {
    span_lint(
        cx,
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
fn report_too_large(cx: &EarlyContext<'_>, lint: &'static Lint, span: Span) {
    span_lint(
        cx,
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

/// True if the tokens of `attribute`'s arguments name `test`, at any depth.
fn attribute_names_test(attribute: &Attribute) -> Result<bool, TooLarge> {
    let AttrKind::Normal(normal) = &attribute.kind else {
        return Ok(false);
    };
    names_test(&normal.item.args.inner_tokens())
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
    /// other part imply nothing.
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
        implies.first().copied().unwrap_or(false)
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
