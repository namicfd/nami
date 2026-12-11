//! `nami_same_type_params`: no two adjacent parameters of the same scalar type or newtype, which
//! a caller can swap without a compiler error (TIGER_STYLE.md, Naming, "Make arguments impossible
//! to mix up").
//!
//! The lint reads the signature of every function and method that has a name: free functions,
//! inherent methods, and the methods of a trait's definition, required or provided. For each pair
//! of neighbouring parameters, `self` included, it compares their types as the compiler sees
//! them, after aliases are resolved and with lifetimes erased, so `View<'_>` beside `View<'_>`
//! counts as the same type. A pair is reported when both have the same type and that type is one
//! of:
//!
//! - a scalar: `f32`, `f64`, an integer type or `bool`;
//! - a newtype: a struct with exactly one field, such as `CellIndex(u32)`, also from another crate
//!   (`Wrapping<u32>`).
//!
//! A symmetric function, whose result is the same when its two arguments trade places, opts out
//! with a `# Symmetric` section in its doc comment that says why, in at least one line of text
//! before the next heading. A heading with no text under it opts nothing out. The lint checks
//! only that a non-blank line is there, not what it says: review judges the reason against the
//! function's body (`.claude/agents/tigerstyle-reviewer.md`). The section names no pair, so it is
//! honoured only when the function has exactly one reported pair: in a function with two or more,
//! every pair is reported, whatever its doc says.
//!
//! # Not checked, and why
//!
//! - Every type outside the two kinds above, by the plan's scope, which names scalars and newtypes
//!   only, such as slices (`&[f64]`, `&mut [f64]`, which the plan leaves out by name), references,
//!   arrays, tuples, enums, structs with no field or with two or more, and `char`. Neighbours of
//!   such a type can be swapped just the same; that is a known gap, below.
//! - Generics (`T` beside `T`): the type is not known where the function is defined, and a caller
//!   may choose one that is out of scope, such as a slice.
//! - The methods of a trait's `impl`: their signature is the trait's, so the `impl` cannot change
//!   it; the trait's definition is where the pair is reported, if it is local. The impl of a trait
//!   from another crate, `impl Sub for CellCount { fn sub(self, rhs: Self) }`, is therefore never
//!   reported.
//! - Pairs whose types a macro from another crate writes: they are not in nami's source, so nami
//!   cannot change them, and rustc drops a lint's report at a span that such a macro wrote. The
//!   report runs from the first parameter's type to the second's, so it is dropped when the macro
//!   wrote either type and the other is in nami's plain source. A pair whose two types both come
//!   from nami's source is reported, even when such a macro writes the rest of the function around
//!   them.
//!
//! # Known gaps
//!
//! - Closures are not checked, nor are functions in `extern` blocks.
//! - Parameters that are not neighbours (`fn f(a: f64, n: u32, b: f64)`) are not reported.
//! - Neighbours of the same type outside scalars and newtypes are not reported. Among them are
//!   slices of the same length, which pass every length assertion when swapped, such as `low` and
//!   `high` of `FaceFluxes::across_rows` and `left` and `right` of
//!   `Reconstruction::faces_along_row`; and `&CellIndex` beside `&CellIndex`, `[u32; 2]` beside
//!   `[u32; 2]`, and `Direction` beside `Direction`.
//! - A known limit, the other way: a symmetric function with two or more reported pairs, such as
//!   `fn sum(first: f64, second: f64, third: f64)`, cannot opt out, because the `# Symmetric`
//!   section names no pair.

use clippy_utils::diagnostics::span_lint;
use rustc_hir::attrs::AttributeKind;
use rustc_hir::def_id::LocalDefId;
use rustc_hir::{
    Attribute, FnDecl, ImplItem, ImplItemKind, Item, ItemKind, TraitItem, TraitItemKind,
};
use rustc_lint::{LateContext, Lint};
use rustc_middle::ty::{self, Ty};

/// Reports a free function's adjacent parameters of the same type.
pub fn check_item(context: &LateContext<'_>, lint: &'static Lint, item: &Item<'_>) {
    if let ItemKind::Fn { sig, .. } = item.kind {
        check_signature(context, lint, item.owner_id.def_id, sig.decl);
    }
}

/// Reports an inherent method's adjacent parameters of the same type. A method of a trait's
/// `impl` is skipped: the trait's definition is checked instead.
pub fn check_impl_item(context: &LateContext<'_>, lint: &'static Lint, item: &ImplItem<'_>) {
    let ImplItemKind::Fn(sig, _) = item.kind else {
        return;
    };
    let in_trait_impl = context.tcx.trait_impl_of_assoc(item.owner_id.to_def_id()).is_some();
    if !in_trait_impl {
        check_signature(context, lint, item.owner_id.def_id, sig.decl);
    }
}

/// Reports the adjacent parameters of the same type of a method in a trait's definition.
pub fn check_trait_item(context: &LateContext<'_>, lint: &'static Lint, item: &TraitItem<'_>) {
    if let TraitItemKind::Fn(sig, _) = item.kind {
        check_signature(context, lint, item.owner_id.def_id, sig.decl);
    }
}

/// Reports each pair of neighbouring parameters of `function` that share a scalar type or a
/// newtype, unless it has exactly one such pair and its doc comment has a `# Symmetric` section.
fn check_signature(
    context: &LateContext<'_>,
    lint: &'static Lint,
    function: LocalDefId,
    decl: &FnDecl<'_>,
) {
    let signature = context.tcx.instantiate_bound_regions_with_erased(
        context.tcx.fn_sig(function).instantiate_identity().skip_norm_wip(),
    );
    let types: Vec<Ty<'_>> = signature
        .inputs()
        .iter()
        .map(|input| context.tcx.erase_and_anonymize_regions(*input))
        .collect();
    assert_eq!(types.len(), decl.inputs.len(), "the signature has one type per parameter");
    let names = context.tcx.fn_arg_idents(function);
    let mut pairs = Vec::new();
    for index in 1..types.len() {
        let second_type = types[index];
        if types[index - 1] == second_type && is_swappable(second_type) {
            pairs.push(index);
        }
    }
    let is_symmetric = pairs.len() == 1 && is_documented_symmetric(context, function);
    if is_symmetric {
        return;
    }
    let way_out = if pairs.len() == 1 {
        "; give them distinct newtypes or pass a struct whose fields name them, or, if swapping \
         them gives the same result, say why in a `# Symmetric` section of the function's doc"
    } else {
        "; give them distinct newtypes or pass a struct whose fields name them: a `# Symmetric` \
         section covers a function with one such pair only"
    };
    for index in pairs {
        let first = name(names, index - 1);
        let second = name(names, index);
        let both = decl.inputs[index - 1].span.to(decl.inputs[index].span);
        span_lint(
            context,
            lint,
            both,
            format!(
                "`{first}` and `{second}` are neighbours of the same type `{}`, so a caller can \
                 swap them unnoticed{way_out} (TIGER_STYLE.md, Naming)",
                types[index]
            ),
        );
    }
}

/// True for the types whose values a caller can pass in the wrong order without an error: a
/// float, an integer or `bool`, or a struct with exactly one field.
fn is_swappable(candidate: Ty<'_>) -> bool {
    match candidate.kind() {
        ty::Bool | ty::Int(_) | ty::Uint(_) | ty::Float(_) => true,
        ty::Adt(definition, _) => {
            definition.is_struct() && definition.non_enum_variant().fields.len() == 1
        }
        _ => false,
    }
}

/// The name of parameter `index`, or `_` for a pattern without one.
fn name(names: &[Option<rustc_span::Ident>], index: usize) -> String {
    names.get(index).copied().flatten().map_or_else(|| "_".to_owned(), |ident| ident.to_string())
}

/// True if the doc comment of `function` has a `# Symmetric` heading with a line of text under
/// it, before the next heading.
fn is_documented_symmetric(context: &LateContext<'_>, function: LocalDefId) -> bool {
    let hir_id = context.tcx.local_def_id_to_hir_id(function);
    let mut text = String::new();
    for attribute in context.tcx.hir_attrs(hir_id) {
        if let Attribute::Parsed(AttributeKind::DocComment { comment, .. }) = attribute {
            text.push_str(comment.as_str());
            text.push('\n');
        }
    }
    has_symmetric_section(&text)
}

/// True if `doc` has a line `# Symmetric`, followed by a non-blank line before the next heading.
fn has_symmetric_section(doc: &str) -> bool {
    let mut lines = doc.lines().map(str::trim);
    if !lines.any(|line| line == "# Symmetric") {
        return false;
    }
    let mut section = lines.take_while(|line| !line.starts_with('#'));
    section.any(|line| !line.is_empty())
}
