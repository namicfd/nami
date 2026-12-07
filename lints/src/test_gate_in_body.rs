//! `nami_test_gate_in_body`: no `test` predicate inside the body of a function that is not test
//! code, so that the code a test runs is the code that ships.
//!
//! The lint runs before macro expansion, where `cfg` has not yet removed anything: a
//! `#[cfg(test)]` statement is still in the tree, and `cfg!(test)` is still a macro call. It
//! keeps two stacks as the compiler's walk enters and leaves nodes: the bodies of the functions
//! it is inside, and the attribute lists that make a node test code, `#[test]` or a `cfg` whose
//! predicate names `test`. A module in a file of its own, `#[cfg(test)] mod tests;`, reaches the
//! lint with its own attributes only, and its `cfg` already found true: the lint reads that
//! trace of the `cfg` too. Inside a body, outside test code, it reports:
//!
//! - an attribute `cfg` whose predicate names `test` (`#[cfg(test)]`, `#[cfg(not(test))]`,
//!   `#[cfg(all(test, unix))]`), on a statement, an expression, an item, a match arm or a field;
//! - a call `cfg!(..)` whose predicate names `test`, also inside the tokens of another macro's
//!   call, such as `assert!(!cfg!(test))`.
//!
//! # Known gaps
//!
//! - A `test` predicate outside a function body, such as a `#[cfg(test)]` function beside one
//!   without it, or `const TESTING: bool = cfg!(test);`, is not seen.
//! - `cfg_attr(test, ..)` is not seen: it changes attributes, not which code runs, and
//!   `ignore-reason` and the other tidy rules read it.
//! - A `cfg!` that a `macro_rules!` body writes, or that a macro builds from parts, is not seen,
//!   nor is code that a macro expands to.
//! - Code under a `test` predicate is test code to the lint whatever the predicate says, so a
//!   `cfg!(test)` inside `#[cfg(not(test))] mod real { .. }` is not reported; the
//!   `#[cfg(not(test))]` is, if it is inside a function body.

use clippy_utils::diagnostics::span_lint;
use rustc_ast::attr::data_structures::CfgEntry;
use rustc_ast::token::{Token, TokenKind};
use rustc_ast::tokenstream::{TokenStream, TokenTree};
use rustc_ast::{
    AssocItemKind, AttrArgs, AttrId, AttrKind, Attribute, Item, ItemKind, MacCall, SyntheticAttr,
};
use rustc_lint::{EarlyContext, Lint};
use rustc_span::{Span, sym};

/// The most token groups, or parts of a predicate, that one attribute or macro call is searched
/// through.
const GROUPS_MAX: usize = 10_000;

/// Where the walk is: the bodies it is inside, and the attribute lists that make it test code.
#[derive(Default)]
pub struct Scopes {
    /// The span of each function body that the walk is inside, outermost first.
    bodies: Vec<Span>,
    /// The attribute ids of each node that the walk is inside and that is test code.
    tests: Vec<Vec<AttrId>>,
}

impl Scopes {
    /// Enters the attributes of a node: a node with `#[test]` or a `test` predicate is test code.
    pub fn enter_attributes(&mut self, attributes: &[Attribute]) {
        if attributes.iter().any(is_test_scope) {
            self.tests.push(attributes.iter().map(|attribute| attribute.id).collect());
        }
    }

    /// Leaves the attributes of a node, which [`Scopes::enter_attributes`] entered.
    pub fn leave_attributes(&mut self, attributes: &[Attribute]) {
        if attributes.iter().any(is_test_scope) {
            let left = self.tests.pop();
            assert!(left.is_some(), "every test scope left was entered");
        }
    }

    /// Enters an item: a function's body is pushed.
    pub fn enter_item(&mut self, item: &Item) {
        if let ItemKind::Fn(function) = &item.kind
            && let Some(body) = &function.body
        {
            self.bodies.push(body.span);
        }
    }

    /// Leaves an item, which [`Scopes::enter_item`] entered.
    pub fn leave_item(&mut self, item: &Item) {
        if let ItemKind::Fn(function) = &item.kind
            && let Some(body) = &function.body
        {
            let left = self.bodies.pop();
            assert_eq!(left, Some(body.span), "the body left is the one entered");
        }
    }

    /// Enters an associated item of an `impl` or a trait: a method's body is pushed.
    pub fn enter_associated(&mut self, item: &Item<AssocItemKind>) {
        if let AssocItemKind::Fn(function) = &item.kind
            && let Some(body) = &function.body
        {
            self.bodies.push(body.span);
        }
    }

    /// Leaves an associated item, which [`Scopes::enter_associated`] entered.
    pub fn leave_associated(&mut self, item: &Item<AssocItemKind>) {
        if let AssocItemKind::Fn(function) = &item.kind
            && let Some(body) = &function.body
        {
            let left = self.bodies.pop();
            assert_eq!(left, Some(body.span), "the body left is the one entered");
        }
    }

    /// Reports `attribute` if it is a `cfg` whose predicate names `test`, inside a function body
    /// and outside test code. The node that holds `attribute` does not count as test code here.
    pub fn check_attribute(
        &self,
        cx: &EarlyContext<'_>,
        lint: &'static Lint,
        attribute: &Attribute,
    ) {
        if !is_test_predicate(attribute) {
            return;
        }
        let in_body = self.bodies.iter().any(|body| body.contains(attribute.span));
        let in_test = self.tests.iter().any(|scope| !scope.contains(&attribute.id));
        if in_body && !in_test {
            report(cx, lint, attribute.span, "the attribute");
        }
    }

    /// Reports `call` if it is a `cfg!` whose predicate names `test`, or holds one in its tokens,
    /// inside a function body and outside test code.
    pub fn check_macro_call(&self, cx: &EarlyContext<'_>, lint: &'static Lint, call: &MacCall) {
        let span = call.span();
        let in_body = self.bodies.iter().any(|body| body.contains(span));
        if !in_body || !self.tests.is_empty() {
            return;
        }
        let is_configuration_macro =
            call.path.segments.last().is_some_and(|segment| segment.ident.name == sym::cfg);
        if is_configuration_macro {
            if names_test(&call.args.tokens) {
                report(cx, lint, span, "`cfg!`");
            }
            return;
        }
        for inner in nested_test_calls(&call.args.tokens) {
            report(cx, lint, inner, "`cfg!`");
        }
    }
}

/// Reports the `test` predicate of `what` at `span`.
fn report(cx: &EarlyContext<'_>, lint: &'static Lint, span: Span, what: &str) {
    span_lint(
        cx,
        lint,
        span,
        format!(
            "{what} gates code on `test` inside a function that is not test code, so the code \
             that a test runs is not the code that ships; move what differs into a parameter \
             that the test passes, or into test code"
        ),
    );
}

/// True for `#[test]`, for a `cfg` whose predicate names `test`, and for the `cfg_trace` that
/// stands for such a `cfg` once the compiler has found it true: the attributes of a module in a
/// file of its own, `#[cfg(test)] mod tests;`, reach the lint in that form.
fn is_test_scope(attribute: &Attribute) -> bool {
    let is_traced = match &attribute.kind {
        AttrKind::Synthetic(synthetic) => match &**synthetic {
            SyntheticAttr::CfgTrace(entry) => entry_names_test(entry),
            SyntheticAttr::CfgAttrTrace(_) => false,
        },
        AttrKind::Normal(_) | AttrKind::DocComment(..) => false,
    };
    attribute.has_name(sym::test) || is_test_predicate(attribute) || is_traced
}

/// True for an attribute `cfg(..)` whose predicate names `test`, at any depth.
fn is_test_predicate(attribute: &Attribute) -> bool {
    attribute.has_name(sym::cfg) && names_test_in_arguments(attribute)
}

/// True if the arguments of `attribute`, `(..)`, name `test`, at any depth.
fn names_test_in_arguments(attribute: &Attribute) -> bool {
    match attribute.get_normal_item().args {
        AttrArgs::Delimited(ref arguments) => names_test(&arguments.tokens),
        AttrArgs::Empty | AttrArgs::Eq { .. } => false,
    }
}

/// True if the parsed predicate `entry` names `test`, at any depth.
fn entry_names_test(entry: &CfgEntry) -> bool {
    let mut pending = vec![entry];
    for _ in 0..GROUPS_MAX {
        let Some(next) = pending.pop() else {
            return false;
        };
        match next {
            CfgEntry::NameValue { name, .. } if *name == sym::test => return true,
            CfgEntry::All(entries, _) | CfgEntry::Any(entries, _) => pending.extend(entries.iter()),
            CfgEntry::Not(inner, _) => pending.push(inner),
            _ => {}
        }
    }
    panic!("a predicate holds more than {GROUPS_MAX} parts");
}

/// True if `tokens` hold the identifier `test`, at any depth of groups.
fn names_test(tokens: &TokenStream) -> bool {
    let mut pending = vec![tokens.clone()];
    for _ in 0..GROUPS_MAX {
        let Some(stream) = pending.pop() else {
            return false;
        };
        for tree in stream.iter() {
            match tree {
                TokenTree::Token(token, _) if is_identifier(token, sym::test) => return true,
                TokenTree::Token(..) => {}
                TokenTree::Delimited(.., inner) => pending.push(inner.clone()),
            }
        }
    }
    panic!("a macro call holds more than {GROUPS_MAX} token groups");
}

/// The spans of the calls `cfg!(..)` in `tokens`, at any depth of groups, whose predicate names
/// `test`.
fn nested_test_calls(tokens: &TokenStream) -> Vec<Span> {
    let mut found = Vec::new();
    let mut pending = vec![tokens.clone()];
    for _ in 0..GROUPS_MAX {
        let Some(stream) = pending.pop() else {
            return found;
        };
        let trees: Vec<&TokenTree> = stream.iter().collect();
        for (place, tree) in trees.iter().enumerate() {
            let TokenTree::Delimited(span, .., inner) = tree else {
                continue;
            };
            pending.push(inner.clone());
            let before = place.checked_sub(2).map(|start| (trees[start], trees[start + 1]));
            if let Some((TokenTree::Token(name, _), TokenTree::Token(bang, _))) = before
                && is_identifier(name, sym::cfg)
                && bang.kind == TokenKind::Bang
                && names_test(inner)
            {
                found.push(name.span.to(span.entire()));
            }
        }
    }
    panic!("a macro call holds more than {GROUPS_MAX} token groups");
}

/// True if `token` is the identifier `name`, raw or not.
fn is_identifier(token: &Token, name: rustc_span::Symbol) -> bool {
    token.ident().is_some_and(|(identifier, _raw)| identifier.name == name)
}
