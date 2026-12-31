//! `nami_usize_alias`: no `usize` in a public signature, a public constant or static, or a field
//! outside `base::index`, after aliases are resolved (ADR-0002).
//!
//! Tidy's `usize` rule reads the source, so it sees the name `usize` and nothing behind another
//! name. This lint reads the types that the compiler resolved: an alias, also one from another
//! crate, and an associated type whose impl is known are what they stand for. The type is
//! reported when `usize` is that type or stands anywhere in it: behind a reference, in a slice,
//! array or tuple, in a function pointer, or in a generic argument (`Option<Idx>`).
//!
//! What is read:
//!
//! - the parameters and the return type of a free function, an inherent method and a method of a
//!   trait's definition, if the function is declared visible outside the module that holds it. So
//!   `pub(crate)` counts as public, except at the crate's root, where it says no more than no `pub`
//!   at all;
//! - the type of a constant or static, free or an associated constant of an inherent `impl` or of a
//!   trait's definition, if it is declared visible outside the module that holds it, as above;
//! - every field of a struct, an enum's variant and a union, private ones too: a field is storage,
//!   which ADR-0002 wants in `u32`;
//! - every associated type that a trait's `impl` sets, such as the `Item` of an `Iterator`,
//!   whatever the visibility of the trait and of the type: the `impl` chooses it, and its methods
//!   and generic code hand it on. `Index::Output` is exempt (below).
//!
//! # Not checked, and why
//!
//! - Locals, written or inferred. ADR-0002 covers an index variable in a body too, and wants a
//!   typed iterator there, but a slice's length and a position from `enumerate` are `usize` because
//!   Rust's slices are, and must stay usable. The lint cannot tell the two uses apart, so a local
//!   index is for review.
//! - The module `index` of the crate `base`, with everything below it: it owns the conversions.
//! - The methods and constants of a trait's `impl`: the trait dictates their types, but for those
//!   that the `impl` chooses. Of those, an associated type is reported where the `impl` sets it,
//!   and a trait's type parameter is a known gap (below). The definition of a local trait is read
//!   like any other signature or constant.
//! - `Index::Output`: it is the type of an element that the indexed value stores, so a `usize`
//!   there is reported at the field that stores it, not a second time.
//! - An array's length and the value of a const generic: the language makes them `usize`.
//!
//! # Known gaps
//!
//! - A private function whose signature hides `usize` behind another name. Tidy reports a `type`
//!   alias of `usize` where nami declares it, and the name `usize` in any signature.
//! - A private constant or static whose type is or holds `usize`, named or behind an alias. Tidy
//!   does not report it either.
//! - Bounds: `F: Fn(Idx)`, `where I: Iterator<Item = Idx>`, and the `Item` of an argument or return
//!   type `impl Iterator<Item = Idx>`.
//! - The return type of an `async fn`, which the compiler wraps in a `Future`. Tidy's `async` rule
//!   refuses the function itself.
//! - An `Index::Output` of `usize` whose element is not stored in a field of a local type.
//! - Functions and statics in `extern` blocks, and closures.
//! - A type that holds `usize` in its own fields but shows none in its arguments, such as a struct
//!   of another crate. A local one is reported at its field.
//! - A `usize` that an `impl` puts in for a trait's type parameter: with `trait At<P> { fn
//!   at(&self, place: P); }`, neither the definition nor `impl At<Idx>` is reported.
//! - An associated type that depends on a type parameter (`T::Position`): only the caller knows it.

use clippy_utils::diagnostics::span_lint;
use rustc_hir::def_id::LocalDefId;
use rustc_hir::{
    FieldDef, FnDecl, ImplItem, ImplItemKind, Item, ItemKind, TraitItem, TraitItemKind,
};
use rustc_lint::{LateContext, Lint};
use rustc_middle::ty::{self, Ty};
use rustc_span::Span;

use crate::solver;

/// Reports `usize` in the signature of a free function and in the type of a free constant or
/// static, if the item is visible outside its module.
pub fn check_item(context: &LateContext<'_>, lint: &'static Lint, item: &Item<'_>) {
    let member = item.owner_id.def_id;
    match item.kind {
        ItemKind::Fn { sig, .. } => check_signature(context, lint, member, sig.decl),
        ItemKind::Const(_, _, written, _) => {
            check_value_type(context, lint, member, written.span, "constant");
        }
        ItemKind::Static(_, _, written, _) => {
            check_value_type(context, lint, member, written.span, "static");
        }
        _ => {}
    }
}

/// Reports `usize` in the signature of an inherent method and in the type of an inherent associated
/// constant, if it is visible outside its module, and in an associated type that a trait's `impl`
/// sets. A method or constant of a trait's `impl` is skipped: the trait dictates its type, but for
/// the types that the `impl` chooses.
pub fn check_impl_item(context: &LateContext<'_>, lint: &'static Lint, item: &ImplItem<'_>) {
    let member = item.owner_id.def_id;
    let in_trait_impl = context.tcx.trait_impl_of_assoc(member.to_def_id()).is_some();
    match item.kind {
        ImplItemKind::Fn(sig, _) if !in_trait_impl => {
            check_signature(context, lint, member, sig.decl);
        }
        ImplItemKind::Const(written, _) if !in_trait_impl => {
            check_value_type(context, lint, member, written.span, "associated constant");
        }
        ImplItemKind::Type(written) => check_associated_type(context, lint, item, written.span),
        ImplItemKind::Fn(..) | ImplItemKind::Const(..) => {}
    }
}

/// Reports `usize` in the associated type `item` of an `impl`, written at `span`, unless it is
/// `Index::Output`, the type of a stored element, which is reported at the field that stores it.
fn check_associated_type(
    context: &LateContext<'_>,
    lint: &'static Lint,
    item: &ImplItem<'_>,
    span: Span,
) {
    let associated = item.owner_id.def_id;
    let implemented = context
        .tcx
        .trait_impl_of_assoc(associated.to_def_id())
        .map(|implementation| context.tcx.impl_trait_id(implementation));
    let is_index = implemented.is_some() && implemented == context.tcx.lang_items().index_trait();
    if is_index || is_in_index_module(context, associated) {
        return;
    }
    let chosen = context.tcx.type_of(associated).instantiate_identity().skip_norm_wip();
    if holds_usize(context, chosen) {
        let place = format!("the associated type `{}` that this `impl` sets", item.ident);
        report(context, lint, span, &place);
    }
}

/// Reports `usize` in the signature of a method and in the type of a constant in the definition of
/// a trait that is visible outside its module.
pub fn check_trait_item(context: &LateContext<'_>, lint: &'static Lint, item: &TraitItem<'_>) {
    let member = item.owner_id.def_id;
    match item.kind {
        TraitItemKind::Fn(sig, _) => check_signature(context, lint, member, sig.decl),
        TraitItemKind::Const(written, ..) => {
            check_value_type(context, lint, member, written.span, "associated constant");
        }
        TraitItemKind::Type(..) => {}
    }
}

/// Reports `usize` in the type, written at `span`, of the constant or static `value`, if it is
/// visible outside its module. `kind` is what the message calls it.
fn check_value_type(
    context: &LateContext<'_>,
    lint: &'static Lint,
    value: LocalDefId,
    span: Span,
    kind: &str,
) {
    if !is_visible_outside_module(context, value) || is_in_index_module(context, value) {
        return;
    }
    let value_type = context.tcx.type_of(value).instantiate_identity().skip_norm_wip();
    if holds_usize(context, value_type) {
        let name = context.tcx.item_name(value.to_def_id());
        report(context, lint, span, &format!("the type of the public {kind} `{name}`"));
    }
}

/// Reports `usize` in the type of a field, whatever its visibility.
pub fn check_field(context: &LateContext<'_>, lint: &'static Lint, field: &FieldDef<'_>) {
    if is_in_index_module(context, field.def_id) {
        return;
    }
    let field_type = context.tcx.type_of(field.def_id).instantiate_identity().skip_norm_wip();
    if holds_usize(context, field_type) {
        report(context, lint, field.ty.span, &format!("the type of the field `{}`", field.ident));
    }
}

/// Reports each parameter of `function` and its return type if `usize` is in it and the function
/// is visible outside its module.
fn check_signature(
    context: &LateContext<'_>,
    lint: &'static Lint,
    function: LocalDefId,
    decl: &FnDecl<'_>,
) {
    if !is_visible_outside_module(context, function) || is_in_index_module(context, function) {
        return;
    }
    let signature = context.tcx.instantiate_bound_regions_with_erased(
        context.tcx.fn_sig(function).instantiate_identity().skip_norm_wip(),
    );
    assert_eq!(signature.inputs().len(), decl.inputs.len(), "one type per parameter");
    let name = context.tcx.item_name(function.to_def_id());
    for (input, written) in signature.inputs().iter().zip(decl.inputs) {
        if holds_usize(context, *input) {
            let place = format!("a parameter of the public function `{name}`");
            report(context, lint, written.span, &place);
        }
    }
    if holds_usize(context, signature.output()) {
        let place = format!("the return type of the public function `{name}`");
        report(context, lint, decl.output.span(), &place);
    }
}

/// Reports the type at `span`, which is in `place`.
fn report(context: &LateContext<'_>, lint: &'static Lint, span: Span, place: &str) {
    let message = format!(
        "`usize` in {place}, once aliases are resolved; use a typed index or count such as \
         `CellIndex` or `CellCount`, or `u32` (ADR-0002)"
    );
    span_lint(context, lint, span, message);
}

/// True if `item` is declared visible outside the module that holds it. Only its own
/// visibility is read: a `pub` method of a private struct counts, though no outside code names it.
fn is_visible_outside_module(context: &LateContext<'_>, item: LocalDefId) -> bool {
    let module = context.tcx.parent_module_from_def_id(item).to_def_id();
    match context.tcx.visibility(item) {
        ty::Visibility::Public => true,
        ty::Visibility::Restricted(scope) => scope.to_def_id() != module,
    }
}

/// True inside `base::index`, the one module that may have `usize` in its interface.
fn is_in_index_module(context: &LateContext<'_>, item: LocalDefId) -> bool {
    let module = context.tcx.parent_module_from_def_id(item).to_def_id();
    let path = context.get_def_path(module);
    let names: Vec<&str> = path.iter().map(rustc_span::Symbol::as_str).collect();
    is_index_path(&names)
}

/// True if `module`, a module's path from its crate's name on, is `base::index` or lies in it.
fn is_index_path(module: &[&str]) -> bool {
    module.starts_with(&["base", "index"])
}

/// True if `usize` is `candidate` or stands anywhere in it, with aliases and associated types
/// resolved. A constant in the type, such as an array's length, is skipped with its own type.
fn holds_usize<'tcx>(context: &LateContext<'tcx>, candidate: Ty<'tcx>) -> bool {
    // A type that does not normalize is read as written: the compiler reports its error.
    let written = ty::Unnormalized::new_wip(candidate);
    let resolved =
        solver::normalize(context.tcx, context.typing_env(), written).unwrap_or(candidate);
    let mut walker = resolved.walk();
    while let Some(argument) = walker.next() {
        if argument.as_const().is_some() {
            walker.skip_current_subtree();
        } else if argument.as_type() == Some(context.tcx.types.usize) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::is_index_path;

    // Goal: only the module `index` of the crate `base` is exempt, not a module of that name in
    // another crate, nor another module of `base`, nor one whose name starts the same.
    #[test]
    fn only_the_index_module_of_base_is_exempt() {
        assert!(is_index_path(&["base", "index"]), "the index module");
        assert!(is_index_path(&["base", "index", "tests"]), "a module below it");
        assert!(!is_index_path(&["solver", "index"]), "another crate");
        assert!(!is_index_path(&["base", "rows"]), "another module of base");
        assert!(!is_index_path(&["base", "indexing"]), "a longer name");
        assert!(!is_index_path(&["base", "rows", "index"]), "a module further down");
        assert!(!is_index_path(&["base"]), "the crate's root");
    }
}
