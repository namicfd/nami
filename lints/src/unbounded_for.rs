//! `nami_unbounded_for`: no `for` over an iterator that never ends (TIGER_STYLE.md, Put a limit
//! on everything).
//!
//! The lint reads the type of the iterator that a `for` loop walks, the result of
//! `IntoIterator::into_iter` on the expression after `in`, so it sees through variables,
//! arguments of a concrete type, struct fields and function returns, `-> impl Iterator` and
//! `-> impl IntoIterator` included: the type is normalized as after type checking, which
//! reveals the hidden type of every `impl Trait`. The syntax rule `unbounded-loop` reads only
//! the expression after `in`, and misses `let values = repeat(1.0); for value in values {}`.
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
//! - `core::iter::Scan` is endless if the iterator it scans is, whatever its state;
//! - every other adaptor of `core::iter` (`Map`, `StepBy`, `Enumerate`, `Chain`, `TakeWhile`,
//!   `Flatten`, `FlatMap`, ...) is endless if any of its type arguments that is an iterator is. A
//!   predicate that may stop (`take_while`, `map_while`, `scan`) is no fixed bound;
//! - `&mut I` and `Box<I>` are endless if `I` is;
//! - any other type is bounded: a slice or collection iterator, `repeat_n`, `once`, `empty`.
//!
//! A type whose walk takes more than 256 types in all, siblings counted, and a type that cannot
//! be normalized are reported too, because they were not shown to be bounded.
//!
//! # Known gaps
//!
//! - A generic iterator (`fn f<I: Iterator>(values: I)`) and a `dyn Iterator` are not seen: the
//!   type that the caller passes is not known in the loop's body.
//! - The walk looks inside no type outside `core::iter` other than `RangeFrom`, `&mut` and `Box`: a
//!   custom iterator that never ends, and any struct that wraps an endless iterator (a local one,
//!   `core::pin::Pin`, ...), are not seen.
//! - An endless iterator that is an item rather than the source: `once(repeat(1)).flatten()` and
//!   `repeat(repeat(1)).take(1).flatten()` are not seen.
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
    /// Endless if any one of its iterators is: the other adaptors, `&mut`, `Box`.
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
pub fn check_expr<'tcx>(
    context: &LateContext<'tcx>,
    lint: &'static Lint,
    expression: &'tcx Expr<'tcx>,
) {
    let ExprKind::Match(into_iter, [_], MatchSource::ForLoopDesugar) = expression.kind else {
        return;
    };
    let ExprKind::Call(_, [iterable]) = into_iter.kind else {
        return;
    };
    // After type checking, as in code generation: `impl Trait` reveals its hidden type, so
    // `<impl IntoIterator as IntoIterator>::IntoIter` becomes the iterator it names.
    let owner = context.tcx.hir_enclosing_body_owner(expression.hir_id);
    let typing_env = ty::TypingEnv::post_analysis(context.tcx, owner);
    let typeck_type = context.typeck_results().expr_ty(into_iter);
    let normalized = context
        .tcx
        .try_normalize_erasing_regions(typing_env, ty::Unnormalized::new_wip(typeck_type));
    // Type checking normalized this type, and the environment after it differs only in revealing
    // `impl Trait`, whose hidden type type checking proved to meet its bounds. So the type
    // normalizes in every crate that compiles, and a crate with errors fails whatever the lint
    // says:
    // #[gamma::skip(literal.str_to_empty, literal.str_to_xyzzy, reason = "type checking passed")]
    // #[gamma::skip(stmt.delete_call, reason = "type checking normalized the type")]
    let Ok(iterator) = normalized else {
        // Not shown to end: an unnormalized projection would pass as bounded.
        let message = "`for` over an iterator whose type cannot be normalized, so it was not \
                       shown to end; end the chain with `.take(LIMIT)`, or name the iterator's \
                       concrete type, and assert after the loop (TIGER_STYLE.md, Put a limit on \
                       everything)";
        span_lint(context, lint, iterable.span, message);
        return;
    };
    let fix = "bound it with `.take(LIMIT)`, `zip` it with a bounded iterator, use \
               `repeat_n(x, LIMIT)`, or give a range an end (`0..LIMIT`), and assert after the \
               loop (TIGER_STYLE.md, Put a limit on everything)";
    match walk(context, iterator) {
        Verdict::Bounded => {}
        Verdict::Endless(source) => {
            let source = context.tcx.def_path_str(source);
            let message = format!(
                "`for` over an iterator without an end: its type starts from `{source}`, with \
                 no `take` and no `zip` with a bounded side after it; {fix}"
            );
            span_lint(context, lint, iterable.span, message);
        }
        Verdict::TooLarge => {
            let message = "`for` over an iterator whose type has more than 256 types in all, \
                           too many to show that it ends; end the chain with `.take(LIMIT)`, \
                           which bounds it whatever it holds, and assert after the loop \
                           (TIGER_STYLE.md, Put a limit on everything)";
            span_lint(context, lint, iterable.span, message);
        }
    }
}

/// Walks `root` breadth-first and decides whether an iterator of that type ends.
///
/// Every type is recorded with the range of its inner types, which come after it in the list.
/// The verdicts are then settled from the last type to the first, so the inner types of a type
/// are settled before it.
fn walk<'tcx>(context: &LateContext<'tcx>, root: Ty<'tcx>) -> Verdict {
    let types_max: usize = 256;
    let mut types: Vec<Ty<'tcx>> = vec![root];
    let mut kinds: Vec<(Kind, core::ops::Range<usize>)> = Vec::new();
    for index in 0..types_max {
        // Only a found type pushes more, so once `types.get(index)` is `None` every later index
        // is `None` too, and `continue` runs the rest of the loop without effect:
        // #[gamma::skip(loop.break_to_continue, reason = "no later index finds a type")]
        let Some(&current) = types.get(index) else {
            break;
        };
        let (kind, inner) = classify(context, current);
        let start = types.len();
        types.extend(inner);
        kinds.push((kind, start..types.len()));
    }
    if kinds.len() < types.len() {
        return Verdict::TooLarge;
    }
    let mut sources: Vec<Option<DefId>> = vec![None; kinds.len()];
    for (index, (kind, inner)) in kinds.iter().enumerate().rev() {
        let mut inner_sources = inner.clone().map(|position| sources[position]);
        sources[index] = match *kind {
            Kind::Source(source) => Some(source),
            Kind::Bounded => None,
            Kind::Any => inner_sources.find_map(|source| source),
            Kind::Every => {
                let found: Option<Vec<DefId>> = inner_sources.collect();
                found.and_then(|found| found.first().copied())
            }
        };
    }
    sources[0].map_or(Verdict::Bounded, Verdict::Endless)
}

/// How `iterable` decides whether its iterator ends, and the types it holds that decide it.
///
/// The type is normalized, so an `impl Trait` in it is revealed already.
fn classify<'tcx>(context: &LateContext<'tcx>, iterable: Ty<'tcx>) -> (Kind, Vec<Ty<'tcx>>) {
    match *iterable.kind() {
        ty::Ref(_, inner, ty::Mutability::Mut) => (Kind::Any, vec![inner]),
        ty::Adt(adt, args) if adt.is_box() => (Kind::Any, vec![args.type_at(0)]),
        ty::Adt(adt, args) => {
            let did = adt.did();
            if context.tcx.is_lang_item(did, LangItem::RangeFrom) {
                return (Kind::Source(did), Vec::new());
            }
            let path = context.get_def_path(did);
            let [krate, iter, module, ..] = path.as_slice() else {
                return (Kind::Bounded, Vec::new());
            };
            // The pattern above matched three segments, so `last` always finds one and the
            // default is never returned:
            // #[gamma::skip(literal.str_to_xyzzy, reason = "the path has three segments")]
            let name = path.last().map_or("", |name| name.as_str());
            // In `core`, modules named `sources` and `adapters` exist only in `core::iter` (on
            // nightly-2026-08-20, the lints' toolchain), so a path of `core` that matches an arm
            // below is a path of `core::iter` whether `iter` is compared or not:
            // #[gamma::skip(logical.or_remove_right, reason = "core has them only in iter")]
            if *krate != sym::core || *iter != sym::iter {
                return (Kind::Bounded, Vec::new());
            }
            let kind = match (module.as_str(), name) {
                ("sources", "Repeat" | "RepeatWith" | "FromFn" | "Successors")
                | ("adapters", "Cycle") => return (Kind::Source(did), Vec::new()),
                ("adapters", "Take") => return (Kind::Bounded, Vec::new()),
                // `Scan<I, St, F>`: the state `St` may be an iterator, but it is not walked.
                ("adapters", "Scan") => return (Kind::Any, vec![args.type_at(0)]),
                ("adapters", "Zip") => Kind::Every,
                ("adapters", _) => Kind::Any,
                _ => return (Kind::Bounded, Vec::new()),
            };
            let Some(iterator) = context.tcx.get_diagnostic_item(sym::Iterator) else {
                return (Kind::Bounded, Vec::new());
            };
            let inner: Vec<Ty<'tcx>> =
                args.types().filter(|&arg| implements_trait(context, arg, iterator, &[])).collect();
            assert!(kind != Kind::Every || inner.len() == 2, "a `Zip` holds two iterators");
            (kind, inner)
        }
        _ => (Kind::Bounded, Vec::new()),
    }
}
