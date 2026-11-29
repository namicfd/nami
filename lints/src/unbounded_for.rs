//! `nami_unbounded_for`: no `for` over an iterator that never ends (TIGER_STYLE.md, Put a limit
//! on everything).
//!
//! The lint reads the type of the iterator that a `for` loop walks, the result of
//! `IntoIterator::into_iter` on the expression after `in`, so it sees through variables,
//! arguments of a concrete type, struct fields and function returns, `-> impl Iterator`
//! included. The syntax rule `unbounded-loop` reads only the expression after `in`, and misses
//! `let values = repeat(1.0); for value in values {}` (issue #33).
//!
//! The type is endless when it is, or holds through the rules below, one of these sources:
//!
//! - `core::ops::RangeFrom` (`start..`);
//! - `core::iter::Repeat`, `RepeatWith`, `FromFn` or `Successors`;
//! - `core::iter::Cycle`, whatever it cycles.
//!
//! The rules, from the outside in:
//!
//! - `core::iter::Take` is bounded, whatever it takes from;
//! - `core::iter::Zip` is endless only if both of its sides are;
//! - every other adaptor of `core::iter` (`Map`, `StepBy`, `Enumerate`, `Chain`, `TakeWhile`,
//!   `Flatten`, `FlatMap`, ...) is endless if any of its type arguments that is an iterator is.
//!   A predicate that may stop (`take_while`, `map_while`, `scan`) is no fixed bound;
//! - `&mut I`, `Box<I>` and an opaque `impl Iterator` are endless if the type behind them is;
//! - any other type is bounded: a slice or collection iterator, `repeat_n`, `once`, `empty`.
//!
//! A type whose walk takes more than 256 types is reported too, because it was not shown to be
//! bounded.
//!
//! # Known gaps
//!
//! - A generic iterator (`fn f<I: Iterator>(values: I)`) and a `dyn Iterator` are not seen: the
//!   type that the caller passes is not known in the loop's body.
//! - A custom iterator that never ends, and a struct of another crate than `core` that wraps an
//!   endless iterator, are not seen.
//! - An endless iterator that is an item rather than the source: `once(repeat(1)).flatten()`
//!   and `repeat(repeat(1)).take(1).flatten()` are not seen.
//! - Only `for` loops are checked: `values.for_each(..)`, `values.count()` and other consuming
//!   methods on an endless iterator are not.

use clippy_utils::diagnostics::span_lint;
use clippy_utils::ty::implements_trait;
use rustc_hir::attrs::lang_items::LangItem;
use rustc_hir::def_id::DefId;
use rustc_hir::{Expr, ExprKind, MatchSource};
use rustc_lint::{LateContext, Lint};
use rustc_middle::ty::{self, Ty};
use rustc_span::sym;

/// How a type in the walk decides whether the iterator ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// An endless source.
    Source(DefId),
    /// Bounded, whatever it holds: `Take`, the iterators of `core::iter::sources` other than
    /// the endless ones (`Once`, `Empty`, `RepeatN`, ...), and every type outside `core::iter`
    /// other than `RangeFrom`, `&mut` and `Box`.
    Bounded,
    /// Endless if every one of its iterators is: `Zip`.
    Every,
    /// Endless if any one of its iterators is: the other adaptors, `&mut`, `Box`, `impl`.
    Any,
}

/// The outcome of walking the type of a loop's iterator.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Verdict {
    /// The iterator ends.
    Bounded,
    /// The iterator never ends, because of this source.
    Endless(DefId),
    /// The type is too large to walk.
    TooLarge,
}

/// Reports `expression` if it is a `for` loop whose iterator never ends.
pub fn check_expr<'tcx>(cx: &LateContext<'tcx>, lint: &'static Lint, expression: &'tcx Expr<'tcx>) {
    let ExprKind::Match(into_iter, [_], MatchSource::ForLoopDesugar) = expression.kind else {
        return;
    };
    let ExprKind::Call(_, [iterable]) = into_iter.kind else {
        return;
    };
    let iterator = cx.typeck_results().expr_ty(into_iter);
    let fix = "bound it with `.take(LIMIT)`, `zip` it with a bounded iterator, use \
               `repeat_n(x, LIMIT)`, or give a range an end (`0..LIMIT`), and assert after the \
               loop (TIGER_STYLE.md, Put a limit on everything)";
    match walk(cx, iterator) {
        Verdict::Bounded => {}
        Verdict::Endless(source) => {
            let source = cx.tcx.def_path_str(source);
            let message = format!(
                "`for` over an iterator without an end: its type starts from `{source}`, with \
                 no `take` and no `zip` with a bounded side after it; {fix}"
            );
            span_lint(cx, lint, iterable.span, message);
        }
        Verdict::TooLarge => {
            let message = "`for` over an iterator whose type has more than 256 nested types, \
                           too many to show that it ends; end the chain with `.take(LIMIT)`, \
                           which bounds it whatever it holds, and assert after the loop \
                           (TIGER_STYLE.md, Put a limit on everything)";
            span_lint(cx, lint, iterable.span, message);
        }
    }
}

/// Walks `root` breadth-first and decides whether an iterator of that type ends.
///
/// Every type is recorded with the range of its inner types, which come after it in the list.
/// The verdicts are then settled from the last type to the first, so the inner types of a type
/// are settled before it.
fn walk<'tcx>(cx: &LateContext<'tcx>, root: Ty<'tcx>) -> Verdict {
    let types_max: usize = 256;
    let mut types: Vec<Ty<'tcx>> = vec![root];
    let mut kinds: Vec<(Kind, core::ops::Range<usize>)> = Vec::new();
    for index in 0..types_max {
        let Some(&current) = types.get(index) else {
            break;
        };
        let (kind, inner) = classify(cx, current);
        let start = types.len();
        types.extend(inner);
        kinds.push((kind, start..types.len()));
    }
    if kinds.len() < types.len() {
        return Verdict::TooLarge;
    }
    assert_eq!(kinds.len(), types.len(), "every type in the walk is classified");
    let mut sources: Vec<Option<DefId>> = vec![None; kinds.len()];
    for (index, (kind, inner)) in kinds.iter().enumerate().rev() {
        assert!(inner.start > index || inner.is_empty(), "inner types come after their type");
        let mut endless = inner.clone().map(|position| sources[position]);
        sources[index] = match *kind {
            Kind::Source(source) => Some(source),
            Kind::Bounded => None,
            Kind::Any => endless.find_map(|source| source),
            Kind::Every => {
                let found: Option<Vec<DefId>> = endless.collect();
                found.and_then(|found| found.first().copied())
            }
        };
    }
    sources[0].map_or(Verdict::Bounded, Verdict::Endless)
}

/// How `ty` decides whether its iterator ends, and the types it holds that decide it.
fn classify<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> (Kind, Vec<Ty<'tcx>>) {
    match *ty.kind() {
        ty::Ref(_, inner, ty::Mutability::Mut) => (Kind::Any, vec![inner]),
        ty::Alias(_, ty::AliasTy { kind: ty::Opaque { def_id }, args, .. }) => {
            // The hidden type may hold projections of the opaque type's generic arguments,
            // such as `<RangeFrom<u32> as IntoIterator>::IntoIter`: normalize them away.
            let unnormalized = cx.tcx.type_of(def_id).instantiate(cx.tcx, args);
            let hidden = cx
                .tcx
                .try_normalize_erasing_regions(cx.typing_env(), unnormalized)
                .unwrap_or_else(|_| unnormalized.skip_norm_wip());
            (Kind::Any, vec![hidden])
        }
        ty::Adt(adt, args) if adt.is_box() => (Kind::Any, vec![args.type_at(0)]),
        ty::Adt(adt, args) => {
            let did = adt.did();
            if cx.tcx.is_lang_item(did, LangItem::RangeFrom) {
                return (Kind::Source(did), Vec::new());
            }
            let path = cx.get_def_path(did);
            let [krate, iter, module, ..] = path.as_slice() else {
                return (Kind::Bounded, Vec::new());
            };
            let name = path.last().map_or("", |name| name.as_str());
            if *krate != sym::core || *iter != sym::iter {
                return (Kind::Bounded, Vec::new());
            }
            let kind = match (module.as_str(), name) {
                ("sources", "Repeat" | "RepeatWith" | "FromFn" | "Successors")
                | ("adapters", "Cycle") => return (Kind::Source(did), Vec::new()),
                ("adapters", "Take") => return (Kind::Bounded, Vec::new()),
                ("adapters", "Zip") => Kind::Every,
                ("adapters", _) => Kind::Any,
                _ => return (Kind::Bounded, Vec::new()),
            };
            let Some(iterator) = cx.tcx.get_diagnostic_item(sym::Iterator) else {
                return (Kind::Bounded, Vec::new());
            };
            let inner: Vec<Ty<'tcx>> =
                args.types().filter(|&arg| implements_trait(cx, arg, iterator, &[])).collect();
            assert!(kind != Kind::Every || inner.len() == 2, "a `Zip` holds two iterators");
            (kind, inner)
        }
        _ => (Kind::Bounded, Vec::new()),
    }
}
