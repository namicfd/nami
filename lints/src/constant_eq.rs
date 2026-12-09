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
//! writes is not reported: the compiler drops a lint's report inside another crate's macro, as
//! every derive is. One that a `macro_rules!` of the crate writes is reported.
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
pub fn check_impl_item(context: &LateContext<'_>, lint: &'static Lint, item: &ImplItem<'_>) {
    let ImplItemKind::Fn(_, body_id) = item.kind else {
        return;
    };
    let Some(trait_ref) = trait_ref_of_method(context, item.owner_id) else {
        return;
    };
    let Some(trait_id) = trait_ref.trait_def_id() else {
        return;
    };
    let Some(name) = context.tcx.get_diagnostic_name(trait_id) else {
        return;
    };
    if !matches!(name, sym::PartialEq | sym::PartialOrd | sym::Ord) {
        return;
    }
    let body = context.tcx.hir_body(body_id);
    let typeck = context.tcx.typeck_body(body_id);
    let Some(reason) = constant_reason(context, typeck, body) else {
        return;
    };
    span_lint(
        context,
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
    context: &LateContext<'tcx>,
    typeck: &TypeckResults<'tcx>,
    body: &Body<'tcx>,
) -> Option<String> {
    let reads: Vec<bool> = body
        .params
        .iter()
        .map(|parameter| {
            let mut bindings: Vec<HirId> = Vec::new();
            parameter.pat.each_binding(|_, binding, _, _| bindings.push(binding));
            bindings.iter().any(|binding| is_local_used(context, body.value, *binding))
        })
        .collect();
    let types: Vec<_> =
        body.params.iter().map(|parameter| typeck.pat_ty(parameter.pat).peel_refs()).collect();
    // The traits' methods take `Self` and the right-hand side, and `clamp` takes `Self` three
    // times, so the first and the last parameter have every type there is.
    let one_type = types.first() == types.last();
    let unread = body.params.iter().zip(&reads).find(|(_, read)| !**read);
    if reads.iter().all(|read| !read) {
        return Some(
            "reads none of its parameters, so it gives the same answer for every pair \
                     of values"
                .to_owned(),
        );
    }
    if one_type && let Some((parameter, _)) = unread {
        // The fallback is only for a parameter whose source rustc cannot load, one that another
        // crate's macro writes, whose report the compiler drops; so it is never shown:
        // #[gamma::skip(literal.str_to_empty, literal.str_to_xyzzy, reason = "unloadable source")]
        let parameter = snippet(context, parameter.pat.span, "_");
        return Some(format!(
            "compares two values of one type but never reads `{parameter}`, so it is constant \
             or breaks the trait's symmetry"
        ));
    }
    match returns_one_constant(context, typeck, body) {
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
    context: &LateContext<'_>,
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
    let mut same = SpanlessEq::new(context);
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

/// The UI cases at the limit of [`is_constant`]'s walk, [`PARTS_MAX`] parts, which the lint reads,
/// and one part over it, which it reports as too large. They are too long to write by hand, so
/// they are built here from [`PARTS_MAX`], and `limit_cases_are_generated` checks that the files
/// in `ui/` are what this module builds.
#[cfg(test)]
mod tests {
    use super::PARTS_MAX;

    /// The widest line of a generated case, as of any Rust source in nami.
    const LINE_MAX: usize = 100;

    /// The fields of the inner tuple struct, `Inner`, of a case.
    const INNER_FIELDS: usize = 1_000;

    /// The indentation of the fields and arguments that a case lists.
    const INDENT: &str = "        ";

    /// The note at the top of every generated case.
    const GENERATED: &str = "// Generated by the test `limit_cases_are_generated` in\n\
                             // `lints/src/constant_eq.rs`, which checks it. Do not edit it by \
                             hand.\n";

    /// The generated cases, as their file names in `ui/` and their text, every line at most
    /// [`LINE_MAX`] columns wide.
    fn cases() -> [(&'static str, String); 2] {
        let cases = [
            ("constant_eq_limit_at.rs", limit_case(PARTS_MAX)),
            ("constant_eq_limit_over.rs", limit_case(PARTS_MAX + 1)),
        ];
        for (name, case) in &cases {
            let wide = case.lines().position(|line| line.len() > LINE_MAX);
            assert!(wide.is_none(), "line {wide:?} of {name} is wider than {LINE_MAX}");
        }
        cases
    }

    /// `count` copies of `item`, each followed by a comma, in lines that start with [`INDENT`]
    /// and are at most [`LINE_MAX`] columns wide, each line ending in a newline.
    fn listed(item: &str, count: usize) -> String {
        assert!(count > 0, "a list holds an item");
        let width = item.len() + 1;
        let per_line = (LINE_MAX - INDENT.len()) / width;
        assert!(per_line > 0, "an item fits on a line");
        let mut text = String::new();
        for start in (0..count).step_by(per_line) {
            text.push_str(INDENT);
            for _ in start..count.min(start + per_line) {
                text.push_str(item);
                text.push(',');
            }
            text.push('\n');
        }
        text
    }

    /// The case whose `Ord::max` returns a tuple struct `Outer` of `parts` parts: the call of
    /// `Outer`, the calls of `Inner` in it, each with [`INNER_FIELDS`] literals, and the literals
    /// that fill the rest. A local macro, `inner!`, writes each call of `Inner`, so that `max`
    /// stays within the function length that tidy allows; the lint reads the expanded call.
    fn limit_case(parts: usize) -> String {
        let inner_parts = INNER_FIELDS + 1;
        let inners = (parts - 1) / inner_parts;
        let rest = parts - 1 - inners * inner_parts;
        assert!(rest < inner_parts, "the parts left over, {rest}, would make another `Inner`");
        // Over the limit, `max` has a second exit, which differs from the tail: the lint reads
        // the first exit, the tail, before it compares the exits, so it still reports.
        let (verdict, second_exit) = if parts > PARTS_MAX {
            (
                "reports it as too large to read.\n// Another exit, `return other`, differs, but \
                 the lint reads the first exit, the tail,\n// before it compares the exits.",
                "        if self.0.0 == other.0.0 {\n            return other;\n        }\n",
            )
        } else {
            ("reads it, and reports it as one constant.", "")
        };
        let header = format!(
            "{GENERATED}\n// UI test for `nami_constant_eq` at the limit of its walk over an \
             exit: `max` returns a\n// tuple struct of {parts} parts, where the limit is\n// \
             {PARTS_MAX}, and the lint {verdict}\n\nuse std::cmp::Ordering;\n\n"
        );
        let types = format!(
            "#[rustfmt::skip]\nstruct Inner(\n{});\n\n#[rustfmt::skip]\nstruct Outer(\n{}{});\n\n\
             // The call of `Inner` with every field zero.\n#[rustfmt::skip]\n\
             macro_rules! inner {{\n    () => {{\n        Inner(\n{}        )\n    }};\n}}\n\n",
            listed("u8", INNER_FIELDS),
            listed("Inner", inners),
            listed("u8", rest),
            listed("0", INNER_FIELDS),
        );
        let comparisons = "impl PartialEq for Outer {\n    \
                           fn eq(&self, other: &Self) -> bool {\n        \
                           self.0.0 == other.0.0\n    }\n}\n\nimpl Eq for Outer {}\n\n\
                           impl PartialOrd for Outer {\n    \
                           fn partial_cmp(&self, other: &Self) -> Option<Ordering> {\n        \
                           Some(self.cmp(other))\n    }\n}\n\n";
        let order = format!(
            "#[rustfmt::skip]\nimpl Ord for Outer {{\n    fn cmp(&self, other: &Self) -> \
             Ordering {{\n        self.0.0.cmp(&other.0.0)\n    }}\n\n    \
             fn max(self, other: Self) -> Self {{\n{second_exit}        \
             let _ = (self, other);\n        \
             Outer(\n{}{}        )\n    }}\n}}\n\nfn main() {{}}\n",
            listed("inner!()", inners),
            listed("0", rest),
        );
        format!("{header}{types}{comparisons}{order}")
    }

    // Goal: the cases at the limit of the walk, too long to write by hand, are what this module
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
}
