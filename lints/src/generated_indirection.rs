//! `nami_generated_indirection`: no `dyn` type and no function pointer type that a macro writes
//! into a nami crate (ADR-20261204-1111).
//!
//! Tidy's `kernel-indirection` bans `dyn` and function pointer types in the source of every nami
//! crate outside `xtask/`, so that `nami_recursion` has no call through them to miss. Tidy reads
//! source text, macro tokens included, but not what a macro expands to: a derive, an attribute
//! macro or another crate's macro can write such a type into a crate where no file holds it.
//! This lint reads the HIR after expansion and reports each `dyn` type (`TyKind::TraitObject`)
//! and function pointer type (`TyKind::FnPtr`) whose span comes from a macro's expansion, at the
//! outermost macro call written in the crate's source, naming the innermost macro. A type
//! whose span is in the crate's own source, also when it is a macro's argument, is not reported:
//! it is tidy's.
//!
//! Exempt (ADR-20261217-0631, point 2; its point 3 names where this differs from the tidy rule):
//!
//! - the crates `xtask` and `agent_token`, by crate name, so the integration-test crates below
//!   `xtask/tests/` are checked;
//! - code inside an item under `#[cfg(test)]`, out-of-line test modules included, which tidy still
//!   reads;
//! - code that core's or std's built-in derives write, such as the `&[&dyn Debug]` of
//!   `#[derive(Debug)]` on a struct of more than five fields, and code that `format_args!` and its
//!   variants write. Their calls end in core's formatting code and close no cycle in nami.
//!
//! The rule's other exemptions need no code here: the UI cases in `lints/ui/` are not in the
//! workspace that `just dylint` lints, and the one row of `INDIRECTION_EXCEPTIONS`, in
//! `apps/taskui`, is source text, which this lint does not report, in a crate that dylint skips.
//!
//! # Known gaps
//!
//! - Only expansions of macros are read. A type that a compiler desugaring writes, such as the
//!   lowering of `async`, is not reported: no macro writes it.
//! - The macro that is judged is the innermost one, the expansion that wrote the type's tokens. A
//!   built-in derive that a nami macro writes is exempt like any other.
//! - A `dyn` or function pointer reached without a type written in the HIR, such as a closure
//!   coerced to a function pointer by inference, is not seen, here or by tidy.
//! - A proc macro that gives the tokens it writes the spans of its input (`quote_spanned!`,
//!   `set_span`) leaves the type in the crate's own context, so neither this lint nor tidy sees it.
//!   Of the crates this lint checks, none depends on a proc macro today (ADR-0001).

use clippy_utils::diagnostics::span_lint;
use clippy_utils::is_in_cfg_test;
use rustc_hir::{AmbigArg, Ty, TyKind};
use rustc_lint::{LateContext, Lint};
use rustc_span::def_id::LOCAL_CRATE;
use rustc_span::hygiene::{ExpnKind, MacroKind};

/// Reports `written_type` if it is a `dyn` or function pointer type that a macro, other than a
/// built-in derive or `format_args!` of core or std, writes into a crate other than `xtask` and
/// `agent_token`, outside `#[cfg(test)]`.
pub fn check_ty(context: &LateContext<'_>, lint: &'static Lint, written_type: &Ty<'_, AmbigArg>) {
    let kind = match written_type.kind {
        TyKind::TraitObject(..) => "`dyn` type",
        TyKind::FnPtr(..) => "function pointer type",
        _ => return,
    };
    if !written_type.span.from_expansion() {
        return;
    }
    let expansion = written_type.span.ctxt().outer_expn_data();
    let ExpnKind::Macro(macro_kind, name) = expansion.kind else {
        return;
    };
    assert!(
        expansion.macro_def_id.is_some(),
        "the expansion of `{name}` names its macro's definition, whose crate the exemption reads"
    );
    let tcx = context.tcx;
    let crate_name = tcx.crate_name(LOCAL_CRATE);
    if matches!(crate_name.as_str(), "xtask" | "agent_token") {
        return;
    }
    let from_core = expansion
        .macro_def_id
        .is_some_and(|def_id| matches!(tcx.crate_name(def_id.krate).as_str(), "core" | "std"));
    let formatting =
        matches!(name.as_str(), "format_args" | "format_args_nl" | "const_format_args");
    let exempt_macro = from_core && (macro_kind == MacroKind::Derive || formatting);
    if exempt_macro || is_in_cfg_test(tcx, written_type.hir_id) {
        return;
    }
    let call_site = written_type.span.source_callsite();
    assert!(
        !call_site.from_expansion(),
        "the report of `{name}` points at a macro call written in the crate's own source"
    );
    assert!(!call_site.is_dummy(), "the report of `{name}` points at a real macro call");
    span_lint(
        context,
        lint,
        call_site,
        format!(
            "the expansion of `{name}` writes a {kind}, which hides calls from `nami_recursion`; \
             change the macro or its input so that the call resolves statically, through a \
             generic parameter (`impl Fn`, `F: Fn`) or an enum (ADR-20261204-1111)"
        ),
    );
}
