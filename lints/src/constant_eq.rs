//! `nami_constant_eq`: no hand-written comparison whose result cannot depend on what it compares.
//!
//! A method of a hand-written `impl` of `PartialEq`, `PartialOrd` or `Ord`, such as
//! `fn eq(&self, other: &Self) -> bool { true }`, is reported when its body reads none of its
//! parameters, `self` included: its result is then the same for every pair of values, so every
//! `assert_eq!` on the type passes, or every one fails, whatever the values are. An `impl` that
//! a derive or another macro writes is not read, since its span comes from the expansion.
//!
//! # Known gaps
//!
//! - A body that reads a parameter and still returns a constant, `{ let _ = other; true }` or `{
//!   self.ready || true }`, is not seen.
//! - A body that reads one operand only, `{ self.x == 0.0 }`, is not seen: its result can depend on
//!   that operand, if not on both.
//! - `Hash`, `Eq` without `PartialEq`, and comparisons written as inherent methods or free
//!   functions are not read.

use clippy_utils::diagnostics::span_lint;
use clippy_utils::trait_ref_of_method;
use clippy_utils::visitors::is_local_used;
use rustc_hir::{HirId, ImplItem, ImplItemKind};
use rustc_lint::{LateContext, Lint};
use rustc_span::sym;

/// Reports `item` if it is a method of a hand-written comparison `impl` that reads none of its
/// parameters.
pub fn check_impl_item(cx: &LateContext<'_>, lint: &'static Lint, item: &ImplItem<'_>) {
    let ImplItemKind::Fn(_, body_id) = item.kind else {
        return;
    };
    if item.span.from_expansion() {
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
    let mut bindings: Vec<HirId> = Vec::new();
    for parameter in body.params {
        parameter.pat.each_binding(|_, binding, _, _| bindings.push(binding));
    }
    if bindings.iter().any(|binding| is_local_used(cx, body.value, *binding)) {
        return;
    }
    span_lint(
        cx,
        lint,
        item.span,
        format!(
            "`{name}::{}` reads none of its parameters, so it gives the same answer for every \
             pair of values, and a test that compares them proves nothing; compare the fields, \
             or derive `{name}`",
            item.ident
        ),
    );
}
