//! `nami_constant_eq`: no hand-written comparison whose result cannot depend on what it compares.
//!
//! A method of a hand-written `impl` of `PartialEq`, `PartialOrd` or `Ord`, such as
//! `fn eq(&self, other: &Self) -> bool { true }`, is reported when:
//!
//! - its body reads none of its parameters, `self` included;
//! - its operands have one type and its body leaves one of them unread, as in the typo `self.0 ==
//!   self.0`: the trait asks for symmetry (`PartialEq`) or antisymmetry (`PartialOrd`, `Ord`), so
//!   such a body is either constant or breaks the trait's contract;
//! - or every way out of its body, the tail and each `return`, is the same constant (a literal, a
//!   constant, a unit variant, or a tuple variant or struct of those), as in `{ let _ = other; true
//!   }`. A tail of type `!`, such as a `return` or a block that ends in one, is no way out; the
//!   `return`s in it are.
//!
//! Under the first and the third, its result is the same for every pair of values, so every
//! `assert_eq!` on the type passes, or every one fails, whatever the values are; under the
//! second, it is that or it breaks the trait's symmetry or antisymmetry. An `impl` that a derive
//! writes is not read; one that a `macro_rules!` writes is.
//!
//! The lint reads at most [`PARTS_MAX`] parts of an exit. One that holds more is reported as too
//! large to read; the lint never panics on it.
//!
//! # Known gaps
//!
//! - A body that reads both operands and still returns a constant in another form, `{ self.ready ||
//!   true }` or `if self.0 == other.0 { true } else { true }`, is not seen.
//! - For operands of two types, `impl PartialEq<u32> for Meters`, a body that reads one operand
//!   only is not seen: its result may depend on that operand alone.
//! - An exit that is a block with statements, `{ let _ = self; true }`, is not read as a constant.
//! - `Hash`, and comparisons written as inherent methods or free functions, are not read.

use std::ops::ControlFlow;

use clippy_utils::diagnostics::span_lint;
use clippy_utils::source::snippet;
use clippy_utils::visitors::{for_each_expr_without_closures, is_local_used};
use clippy_utils::{SpanlessEq, peel_blocks, trait_ref_of_method};
use rustc_hir::def::{CtorKind, DefKind, Res};
use rustc_hir::{Body, Expr, ExprKind, HirId, ImplItem, ImplItemKind};
use rustc_lint::{LateContext, Lint};
use rustc_middle::ty::TypeckResults;
use rustc_span::sym;

/// The most parts of an exit that [`is_constant`] reads.
const PARTS_MAX: usize = 100_000;

/// An exit of more than [`PARTS_MAX`] parts, which the lint does not read.
#[derive(Debug)]
struct TooLarge;

/// Reports `item` if it is a method of a hand-written comparison `impl` whose result cannot
/// depend on what it compares.
pub fn check_impl_item(cx: &LateContext<'_>, lint: &'static Lint, item: &ImplItem<'_>) {
    let ImplItemKind::Fn(_, body_id) = item.kind else {
        return;
    };
    if item.span.in_derive_expansion() {
        return;
    }
    let Some(trait_ref) = trait_ref_of_method(cx, item.owner_id) else {
        return;
    };
    let Some(trait_id) = trait_ref.trait_def_id() else {
        return;
    };
    let Some(name) = cx.tcx.get_diagnostic_name(trait_id) else {
        return;
    };
    if ![sym::PartialEq, sym::PartialOrd, sym::Ord].contains(&name) {
        return;
    }
    let body = cx.tcx.hir_body(body_id);
    let typeck = cx.tcx.typeck_body(body_id);
    let Some(reason) = constant_reason(cx, typeck, body) else {
        return;
    };
    span_lint(
        cx,
        lint,
        item.span,
        format!(
            "`{name}::{}` {reason}, so a test that compares such values proves nothing; compare \
             the fields, or derive `{name}`",
            item.ident
        ),
    );
}

/// Why `body`'s result cannot depend on what it compares, or `None` if it can.
fn constant_reason<'tcx>(
    cx: &LateContext<'tcx>,
    typeck: &TypeckResults<'tcx>,
    body: &Body<'tcx>,
) -> Option<String> {
    let reads: Vec<bool> = body
        .params
        .iter()
        .map(|parameter| {
            let mut bindings: Vec<HirId> = Vec::new();
            parameter.pat.each_binding(|_, binding, _, _| bindings.push(binding));
            bindings.iter().any(|binding| is_local_used(cx, body.value, *binding))
        })
        .collect();
    let types: Vec<_> =
        body.params.iter().map(|parameter| typeck.pat_ty(parameter.pat).peel_refs()).collect();
    let one_type = types.windows(2).all(|pair| pair[0] == pair[1]);
    let unread = body.params.iter().zip(&reads).find(|(_, read)| !**read);
    if reads.iter().all(|read| !read) {
        return Some(
            "reads none of its parameters, so it gives the same answer for every pair \
                     of values"
                .to_owned(),
        );
    }
    if one_type && let Some((parameter, _)) = unread {
        let parameter = snippet(cx, parameter.pat.span, "_");
        return Some(format!(
            "compares two values of one type but never reads `{parameter}`, so it is constant \
             or breaks the trait's symmetry"
        ));
    }
    match returns_one_constant(cx, typeck, body) {
        Ok(true) => Some(
            "returns the same constant on every path, so it gives the same answer for every \
             pair of values"
                .to_owned(),
        ),
        Ok(false) => None,
        Err(TooLarge) => Some(format!(
            "returns an expression of more than {PARTS_MAX} parts, more than the lint reads, so \
             it cannot tell whether the result depends on the operands; split the expression"
        )),
    }
}

/// True if the tail of `body` and each of its `return`s, outside closures, are the same
/// constant, and there is at least one of them. A tail that never finishes, of type `!` (a
/// `return`, a block that ends in one, a `loop` without `break` or a `panic!`), is no exit; its
/// `return`s are.
fn returns_one_constant(
    cx: &LateContext<'_>,
    typeck: &TypeckResults<'_>,
    body: &Body<'_>,
) -> Result<bool, TooLarge> {
    let mut exits: Vec<&Expr<'_>> = Vec::new();
    let peeled = peel_blocks(body.value);
    let tail = match peeled.kind {
        ExprKind::Block(block, _) => block.expr,
        _ => Some(peeled),
    };
    exits.extend(tail.filter(|tail| !typeck.expr_ty(tail).is_never()));
    let stopped: Option<()> = for_each_expr_without_closures(body.value, |expression| {
        if let ExprKind::Ret(Some(value)) = expression.kind {
            exits.push(value);
        }
        ControlFlow::Continue(())
    });
    assert!(stopped.is_none(), "the walk of the body never stops early");
    let Some(first) = exits.first() else {
        return Ok(false);
    };
    let mut same = SpanlessEq::new(cx);
    Ok(is_constant(typeck, first)?
        && exits.iter().all(|exit| same.eq_expr(first.span.ctxt(), first, exit)))
}

/// True if `expression` is a constant: a literal, a constant, a unit variant or unit struct, or
/// a tuple variant or tuple struct, a reference, a negation or a block of constants. An
/// expression of more than [`PARTS_MAX`] parts is too large to read.
fn is_constant(typeck: &TypeckResults<'_>, expression: &Expr<'_>) -> Result<bool, TooLarge> {
    let mut pending = vec![expression];
    for _ in 0..=PARTS_MAX {
        let Some(next) = pending.pop() else {
            return Ok(true);
        };
        match peel_blocks(next).kind {
            ExprKind::Lit(_) => {}
            ExprKind::Path(ref path) => {
                let constant = matches!(
                    typeck.qpath_res(path, next.hir_id),
                    Res::Def(
                        DefKind::Ctor(_, CtorKind::Const)
                            | DefKind::Const { .. }
                            | DefKind::AssocConst { .. },
                        _
                    )
                );
                if !constant {
                    return Ok(false);
                }
            }
            ExprKind::Call(callee, arguments) => {
                let ExprKind::Path(ref path) = callee.kind else {
                    return Ok(false);
                };
                let constructor = matches!(
                    typeck.qpath_res(path, callee.hir_id),
                    Res::Def(DefKind::Ctor(_, CtorKind::Fn), _)
                );
                if !constructor {
                    return Ok(false);
                }
                pending.extend(arguments.iter());
            }
            ExprKind::Unary(_, inner) | ExprKind::AddrOf(_, _, inner) => pending.push(inner),
            _ => return Ok(false),
        }
    }
    Err(TooLarge)
}
