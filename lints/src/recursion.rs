//! `nami_recursion`: no function may reach itself through calls (ADR-0006).
//!
//! The lint works on function instances: a function of this crate together with the generic
//! arguments it is called with. For every function it searches breadth-first from that function,
//! with its own generic parameters as arguments, and reports it if the search comes back to it
//! with any arguments.
//!
//! One step of the search takes a call in the body of the current instance, substitutes the
//! instance's arguments into the generic arguments of the call, and resolves the result:
//!
//! - a free function, an inherent method, or a trait method whose impl is now known: the search
//!   continues in that function, with the resolved arguments;
//! - a trait method that is still too generic to name an impl: the search continues in the
//!   trait's own declaration. A default body there is taken to be the one that runs, so a
//!   default method that calls itself is found; a method without a body ends the path;
//! - a call through `dyn Trait`: the search continues in the trait's declaration, as above, and
//!   in the method of every type whose values become `dyn Trait` somewhere in this crate;
//! - a function of another crate: the path ends.
//!
//! So `fn through<P: Probe>(p: &P) { p.value() }` has no cycle on its own, but
//! `impl Probe for Cycle` whose `value` calls `through(self)` does: from there `P` is `Cycle`,
//! and `p.value()` resolves to the function the search started from. A generic decorator
//! (`impl<T: Flux> Flux for Wrapper<T>` calling `self.inner.flux()`) is not reported, however
//! deeply it is nested, because for a generic `T` no impl is known.
//!
//! Closures count as part of the function that defines them, whether or not they are called.
//!
//! A call is any of these in a function body:
//!
//! - a path to a function, whether it is called or used as a value: `f(x)`, `T::f(x)`, and the
//!   `f` in `apply(f, x)` or `.map(T::f)`;
//! - a method call `x.f()`;
//! - an operator that type checking resolved to a trait method: `a + b`, `a == b`, `-a`, `!a`,
//!   `*a`, `a += b` and `a[i]` (`Index::index`; type checking names `index_mut` where the place
//!   is mutated);
//! - a deref that the compiler inserts through `Deref` or `DerefMut`: autoderef of a method
//!   receiver or a field access, and deref coercion;
//! - a value that the function owns, which it may drop: a binding by value, a parameter, or a
//!   temporary. Dropping it calls `Drop::drop` of every type of this crate that the value holds:
//!   its own type, and the types it holds in turn, which are the fields of a type of this crate,
//!   the type arguments of a type of another crate (as `Vec<T>` and `Box<T>` drop their `T`),
//!   the elements of tuples, arrays and slices, the captures of closures, and, for a
//!   `dyn Trait`, every type whose values become `dyn Trait` in this crate. Only
//!   types whose drop can run code count, so `PhantomData<T>`, `ManuallyDrop<T>` and `&T` hold
//!   no `T`.
//!
//! A value that is moved away is counted as dropped too: the lint does not track moves, and so
//! over-approximates.
//!
//! The types whose values become `dyn Trait` are found at every unsizing coercion in the
//! crate, written or implicit: `&value as &dyn Trait`, `Box::new(value)` where a
//! `Box<dyn Trait>` is expected, and the same inside a `static` or a `const`. A `dyn Sub` that
//! is upcast to a `dyn Super` brings its types along. A type that depends on the generic
//! parameters of the function that coerces it, as in `fn boxed<T: Trait>(t: T) -> Box<dyn Trait>`,
//! is not known there, and stands for the self type of every impl of the trait in this crate that
//! has no generic parameters.
//!
//! A function used as a value is taken to be called by the function that names it. That
//! over-approximates: the function may be stored and never called, and it may be called later
//! by someone else. In return, the lint need not follow the value into the receiver, so a
//! callback handed down the call stack closes its cycle whatever the receiver is: a generic
//! `F: Fn`, a `dyn Fn`, or a function pointer. A function that names itself without calling
//! itself, for example to return a pointer to itself, is reported too.
//!
//! The search from one function is bounded in instances and in call depth. A function whose
//! search hits a bound is reported too, because it was not shown to be free of recursion. That
//! happens when a callee calls itself with generic arguments that grow with every call. The
//! types that one dropped value holds are bounded too, for a type that holds ever larger types.
//!
//! # Known gaps
//!
//! - A cycle that crosses crates through a generic callback is not seen. If a function of this
//!   crate calls a generic function of another crate, which calls back through a trait impl or
//!   a closure of this crate, the path ends at the foreign function: its body is not available
//!   under `cargo check`. Closures still count for the function that defines them.
//! - A call through a function pointer or an `Fn` bound is not an edge, and neither is a call
//!   of a `dyn Fn`. A function value is seen only where it is named, so a pointer that is stored
//!   (in a struct, a static or a table) and called from a function that did not name it closes
//!   no cycle. Kernels ban `dyn` and function pointers (ADR-0003), but not `impl Fn` parameters.
//! - A type coerced to `dyn Trait` in a generic function, where it depends on the function's
//!   parameters, does not stand for the self types of the trait's generic impls: a call through
//!   `dyn Trait` does not reach `impl<T> Trait for Wrapper<T>` from such a coercion.
//! - Values coerced to `dyn Trait` in another crate are not seen.
//! - The drop glue of a type that holds itself, such as `struct Node(Option<Box<Node>>)`,
//!   recurses as deep as the value is, but it is generated by the compiler and is not reported.
//!   Only a `Drop::drop` of this crate that reaches itself is. So the usual way to drop a list
//!   in a loop, inside `impl Drop for Node`, is reported, because each round drops a `Node`.
//!   Put the `Drop` impl on a type that owns the head instead, such as `struct List(Option<..>)`.
//! - Dropping an `async` block or a coroutine does not drop what it captured, as far as the
//!   lint sees. nami bans `async` (tidy's `async`), so its code has none.
//! - A type that cannot be normalized is not followed into: a dropped value of it, or a field of
//!   it. Under `cargo check` of a crate that compiles, this does not happen.
//! - A cycle through a standard-library impl that forwards to a local one is not seen: `&a == &b`
//!   calls `<&A as PartialEq<&B>>::eq`, whose body is in `core`.
//! - A generic function is searched with its own parameters, so it is reported only if its
//!   cycle does not depend on them. If only some instantiation is recursive, the report is at
//!   the function whose call chooses that instantiation, when that function is in this crate.

use clippy_utils::diagnostics::span_lint;
use rustc_data_structures::Limit;
use rustc_data_structures::fx::{FxIndexMap, FxIndexSet};
use rustc_hir::def::{DefKind, Namespace, Res};
use rustc_hir::intravisit::{self, Visitor};
use rustc_hir::{Body, ByRef, Expr, ExprKind, Pat, PatKind};
use rustc_lint::{LateContext, Lint};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind, PointerCoercion};
use rustc_middle::ty::print::{FmtPrinter, Printer};
use rustc_middle::ty::{
    EarlyBinder, GenericArgs, GenericArgsRef, Instance, InstanceKind, Ty, TyCtxt, TyKind,
    TypeVisitableExt, TypeckResults, TypingEnv, Unnormalized,
};
use rustc_span::def_id::{DefId, LocalDefId};
use rustc_span::sym;

/// Upper bound on the instances expanded in the search from one function.
const INSTANCES_PER_ROOT_MAX: usize = 100_000;

/// Upper bound on the calls between the start of a search and any instance it expands. Generic
/// arguments can grow with every call, and the compiler recurses over them when it resolves a
/// call, so this bound also keeps the compiler's own stack shallow.
const CALL_DEPTH_MAX: usize = 500;

/// Upper bound on the types printed for one function in a message. The rest is elided.
const TYPES_PER_NAME_MAX: usize = 32;

/// Upper bound on the types that one dropped value holds, itself included. A type can hold ever
/// larger types, as `struct Tree<T>(Option<Box<Tree<(T, T)>>>, T)` does, but the compiler does
/// not finish checking a crate that drops such a value, so this bound is a backstop.
const DROPPED_TYPES_MAX: usize = 10_000;

/// Upper bound on the pairs of types compared to find the `dyn` in one unsizing coercion. Each
/// pair is one pointer or type argument deeper than the pair it came from.
const UNSIZE_STEPS_MAX: usize = 64;

/// A call in a function body: the declared callee and the call's generic arguments, written in
/// the generic parameters of the function that contains the call.
type CallSite<'tcx> = (DefId, GenericArgsRef<'tcx>);

/// The call sites of every function of the crate that has a body. Closures are merged into the
/// function that defines them.
type CallSites<'tcx> = FxIndexMap<LocalDefId, FxIndexSet<CallSite<'tcx>>>;

/// A function of this crate and the generic arguments it is called with, written in the generic
/// parameters of the function the search started from.
type FunctionInstance<'tcx> = (LocalDefId, GenericArgsRef<'tcx>);

/// Where the values of a `dyn Trait` come from, as one unsizing coercion shows it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum DynSource<'tcx> {
    /// A value of the type becomes a `dyn` of the trait. The type is written in the generic
    /// parameters of the function that contains the coercion.
    Value(DefId, Ty<'tcx>),
    /// A `dyn` of the first trait becomes a `dyn` of the second, its supertrait.
    Upcast(DefId, DefId),
}

/// Everything the search follows, collected once for the crate.
struct Graph<'tcx> {
    /// The call sites of every function of the crate that has a body.
    calls: CallSites<'tcx>,
    /// The types of the values that each function may drop, written in its generic parameters.
    drops: FxIndexMap<LocalDefId, FxIndexSet<Ty<'tcx>>>,
    /// For every trait, the types whose values become a `dyn` of it somewhere in the crate.
    dyn_values: FxIndexMap<DefId, FxIndexSet<Ty<'tcx>>>,
    /// `Drop::drop`, if the crate can name it.
    drop_method: Option<DefId>,
}

/// How the search first reached an instance.
#[derive(Clone, Copy)]
struct Reach {
    /// Index of the calling instance, in the order reached. The start is its own caller.
    caller: usize,
    /// Number of calls from the start of the search.
    depth: usize,
}

/// What the search from one function found.
enum Outcome<'tcx> {
    /// The function cannot reach itself.
    Acyclic,
    /// One shortest call path from the function back to itself, both ends included.
    Cycle(Vec<FunctionInstance<'tcx>>),
    /// The search hit `INSTANCES_PER_ROOT_MAX` or `CALL_DEPTH_MAX`, in this function.
    Unbounded(LocalDefId),
    /// A value of the type, dropped in the function, holds more than `DROPPED_TYPES_MAX` types.
    UnboundedDrop(LocalDefId, Ty<'tcx>),
}

/// Reports every function of the crate that can reach itself.
pub fn check_crate(cx: &LateContext<'_>, lint: &'static Lint) {
    let tcx = cx.tcx;
    let graph = graph(tcx);
    for &root in graph.calls.keys() {
        let name = tcx.def_path_str(root.to_def_id());
        let message = match search(tcx, &graph, root) {
            Outcome::Acyclic => continue,
            Outcome::Cycle(path) => {
                let names: Vec<String> =
                    path.iter().map(|&instance| instance_name(tcx, instance)).collect();
                format!(
                    "`{name}` is recursive: {}. Rewrite it as a bounded loop (ADR-0006)",
                    names.join(" -> ")
                )
            }
            Outcome::Unbounded(stopped_in) => format!(
                "`{name}` cannot be shown to be free of recursion: its calls reach more than \
                 {INSTANCES_PER_ROOT_MAX} function instances, or nest more than {CALL_DEPTH_MAX} \
                 deep. The search stopped in `{}`, which probably calls itself with generic \
                 arguments that grow with every call. Rewrite it as a bounded loop (ADR-0006)",
                tcx.def_path_str(stopped_in.to_def_id())
            ),
            Outcome::UnboundedDrop(stopped_in, dropped) => format!(
                "`{name}` cannot be shown to be free of recursion: `{}` drops a value of type \
                 `{dropped}`, which holds more than {DROPPED_TYPES_MAX} types, so the `Drop` \
                 impls it runs are not known. Give the type a bounded nesting (ADR-0006)",
                tcx.def_path_str(stopped_in.to_def_id())
            ),
        };
        span_lint(cx, lint, tcx.def_span(root), message);
    }
}

/// Prints an instance as a path. Generic arguments are shown only where the search filled them
/// in, so a function with its own parameters prints as its plain path.
fn instance_name<'tcx>(tcx: TyCtxt<'tcx>, (function, args): FunctionInstance<'tcx>) -> String {
    let own = tcx.erase_and_anonymize_regions(GenericArgs::identity_for_item(tcx, function));
    if args == own {
        return tcx.def_path_str(function.to_def_id());
    }
    let limit = Limit::new(TYPES_PER_NAME_MAX);
    let mut printer = FmtPrinter::new_with_limit(tcx, Namespace::ValueNS, limit);
    printer.print_def_path(function.to_def_id(), args).expect("printing to a string cannot fail");
    printer.into_buffer()
}

/// Collects the calls and drops of every function, and the coercions to `dyn` of every body,
/// including the bodies of statics and constants.
fn graph(tcx: TyCtxt<'_>) -> Graph<'_> {
    let mut calls = CallSites::default();
    let mut drops: FxIndexMap<LocalDefId, FxIndexSet<Ty<'_>>> = FxIndexMap::default();
    let mut sources = FxIndexSet::default();
    for owner in tcx.hir_body_owners() {
        let root = tcx.typeck_root_def_id_local(owner);
        let mut collector = CallCollector {
            tcx,
            typeck: tcx.typeck(owner),
            typing_env: TypingEnv::post_analysis(tcx, root),
            sites: FxIndexSet::default(),
            drops: FxIndexSet::default(),
            sources: FxIndexSet::default(),
        };
        collector.visit_body(tcx.hir_body_owned_by(owner));
        sources.extend(collector.sources);
        if !matches!(tcx.def_kind(owner), DefKind::Fn | DefKind::AssocFn | DefKind::Closure) {
            continue;
        }
        calls.entry(root).or_default().extend(collector.sites);
        drops.entry(root).or_default().extend(collector.drops);
    }
    assert_eq!(calls.len(), drops.len(), "every function has its calls and its drops");
    let drop_method = tcx.lang_items().drop_trait().and_then(|drop_trait| {
        let methods = tcx.associated_item_def_ids(drop_trait).iter().copied();
        methods.into_iter().find(|&method| tcx.item_name(method) == sym::drop)
    });
    Graph { calls, drops, dyn_values: dyn_values(tcx, &sources), drop_method }
}

/// For every trait, the types whose values become a `dyn` of it: those coerced to it, the self
/// types of its impls without generic parameters if a coerced type was generic, and those of
/// every trait whose `dyn` is upcast to it.
fn dyn_values<'tcx>(
    tcx: TyCtxt<'tcx>,
    sources: &FxIndexSet<DynSource<'tcx>>,
) -> FxIndexMap<DefId, FxIndexSet<Ty<'tcx>>> {
    let mut values: FxIndexMap<DefId, FxIndexSet<Ty<'tcx>>> = FxIndexMap::default();
    let mut generic: FxIndexSet<DefId> = FxIndexSet::default();
    let mut upcasts: Vec<(DefId, DefId)> = Vec::new();
    for &source in sources {
        match source {
            DynSource::Value(trait_id, value) if value.has_param() => {
                let _newly_added = generic.insert(trait_id);
            }
            // Normalizing reveals an opaque `impl Trait`, so that the drop walk and the
            // resolution of a call see the type behind it.
            DynSource::Value(trait_id, value) => {
                let revealed = tcx.try_normalize_erasing_regions(
                    TypingEnv::fully_monomorphized(),
                    Unnormalized::new(value),
                );
                if let Ok(revealed) = revealed {
                    let _newly_added = values.entry(trait_id).or_default().insert(revealed);
                }
            }
            DynSource::Upcast(sub, sup) => upcasts.push((sub, sup)),
        }
    }
    for trait_id in generic {
        // A local trait has local impls only. For a trait of another crate, its impls there
        // have no body here, so they are skipped before they are resolved.
        let impls = tcx
            .all_impls(trait_id)
            .filter(|impl_id| impl_id.is_local())
            .filter(|&impl_id| !tcx.generics_of(impl_id).requires_monomorphization(tcx));
        let self_types: Vec<Ty<'tcx>> = impls
            .map(|impl_id| tcx.type_of(impl_id).instantiate_identity())
            .filter_map(|self_type| {
                tcx.try_normalize_erasing_regions(TypingEnv::fully_monomorphized(), self_type).ok()
            })
            .collect();
        values.entry(trait_id).or_default().extend(self_types);
    }
    // Each round carries the types one upcast further. A chain has at most one upcast per
    // source, so the last round finds nothing new.
    for _ in 0..=upcasts.len() {
        let mut grown = false;
        for &(sub, sup) in &upcasts {
            let carried: Vec<Ty<'tcx>> = values.get(&sub).into_iter().flatten().copied().collect();
            let target = values.entry(sup).or_default();
            for value in carried {
                grown |= target.insert(value);
            }
        }
        if !grown {
            return values;
        }
    }
    unreachable!("upcasts carry types along chains of at most {} upcasts", upcasts.len());
}

struct CallCollector<'tcx> {
    tcx: TyCtxt<'tcx>,
    typeck: &'tcx TypeckResults<'tcx>,
    /// The typing environment of the function that the body belongs to.
    typing_env: TypingEnv<'tcx>,
    sites: FxIndexSet<CallSite<'tcx>>,
    /// The types of the values that the body may drop.
    drops: FxIndexSet<Ty<'tcx>>,
    sources: FxIndexSet<DynSource<'tcx>>,
}

impl<'tcx> CallCollector<'tcx> {
    /// Adds what the adjustments that the compiler inserts around `expression` do. A deref
    /// through `Deref` or `DerefMut` (autoderef of a method receiver or a field access, and deref
    /// coercion) is a call to `deref` or `deref_mut`. An unsizing coercion may make a value into
    /// a `dyn`. Each step adjusts the type that the step before produced.
    fn add_adjustments(&mut self, expression: &Expr<'tcx>) {
        let adjustments = self.typeck.expr_adjustments(expression);
        if adjustments.is_empty() {
            return;
        }
        let mut source = self.typeck.expr_ty(expression);
        for adjustment in adjustments {
            match adjustment.kind {
                Adjust::Deref(DerefAdjustKind::Overloaded(deref)) => {
                    let method = deref.method_call(self.tcx);
                    // `add_call` drops a call whose arguments are incomplete, which is right
                    // only for desugared calls. These arguments are built here, so they must be
                    // complete.
                    assert_eq!(
                        self.tcx.generics_of(method).count(),
                        1,
                        "`deref` and `deref_mut` have `Self` as their only generic parameter"
                    );
                    self.add_call(method, self.tcx.mk_args(&[source.into()]));
                }
                Adjust::Pointer(PointerCoercion::Unsize) => {
                    self.add_unsizing(source, adjustment.target);
                }
                _ => {}
            }
            source = adjustment.target;
        }
    }

    /// Finds the `dyn` that an unsizing coercion from `source` to `target` creates, by walking
    /// both types in step through pointers and the type arguments of the same type: `&S` to
    /// `&dyn T`, `Box<S>` to `Box<dyn T>`, or `Rc<RefCell<S>>` to `Rc<RefCell<dyn T>>`.
    fn add_unsizing(&mut self, source: Ty<'tcx>, target: Ty<'tcx>) {
        // Only pairs that differ are walked: an equal pair holds no coercion. An unsizing
        // adjustment can leave the type as it is, up to regions: `Box<dyn T>` to `Box<dyn T>`.
        if source == target {
            return;
        }
        let mut pending = vec![(source, target)];
        for _ in 0..UNSIZE_STEPS_MAX {
            let Some((from, to)) = pending.pop() else {
                return;
            };
            match (from.kind(), to.kind()) {
                (TyKind::Dynamic(from_bounds, _), TyKind::Dynamic(to_bounds, _)) => {
                    if let (Some(sub), Some(sup)) =
                        (from_bounds.principal_def_id(), to_bounds.principal_def_id())
                        && sub != sup
                    {
                        let _newly_added = self.sources.insert(DynSource::Upcast(sub, sup));
                    }
                }
                (_, TyKind::Dynamic(bounds, _)) => {
                    if let Some(trait_id) = bounds.principal_def_id() {
                        let value = self.tcx.erase_and_anonymize_regions(from);
                        let _newly_added = self.sources.insert(DynSource::Value(trait_id, value));
                    }
                }
                // `CoerceUnsized` changes only type arguments: `Box<S>` to `Box<dyn T>`.
                (TyKind::Adt(from_adt, from_args), TyKind::Adt(to_adt, to_args)) => {
                    assert_eq!(from_adt.did(), to_adt.did(), "unsizing keeps the outer type");
                    let differing = from_args.types().zip(to_args.types()).filter(|(a, b)| a != b);
                    pending.extend(differing);
                }
                _ => {
                    if let (Some(from_pointee), Some(to_pointee)) =
                        (from.builtin_deref(true), to.builtin_deref(true))
                        && from_pointee != to_pointee
                    {
                        pending.push((from_pointee, to_pointee));
                    }
                }
            }
        }
        assert!(
            pending.is_empty(),
            "an unsizing coercion nests fewer than {UNSIZE_STEPS_MAX} pointers and type arguments"
        );
    }

    /// Adds a value of type `value` that the body owns, if dropping it can run any code.
    fn add_drop(&mut self, value: Ty<'tcx>) {
        let value = self.tcx.erase_and_anonymize_regions(value);
        if value.needs_drop(self.tcx, self.typing_env) {
            let _newly_added = self.drops.insert(value);
        }
    }

    fn add_call(&mut self, callee: DefId, args: GenericArgsRef<'tcx>) {
        // Desugared calls (`for` loops, `?`) can carry no recorded arguments. Resolving those
        // would crash the compiler, so they are dropped. Their callees are lang items of the
        // standard library, never functions of this crate.
        let complete = args.len() == self.tcx.generics_of(callee).count();
        assert!(
            complete || !callee.is_local(),
            "a call to a function of this crate records all its generic arguments"
        );
        if complete {
            let _newly_added = self.sites.insert((callee, args));
        }
    }
}

impl<'tcx> Visitor<'tcx> for CallCollector<'tcx> {
    fn visit_expr(&mut self, expression: &'tcx Expr<'tcx>) {
        self.add_adjustments(expression);
        // A value expression makes a temporary or moves a value, which may be dropped here. A
        // place expression (a local, a field, an index or a deref) names a value held elsewhere.
        if !expression.is_syntactic_place_expr() {
            self.add_drop(self.typeck.expr_ty(expression));
        }
        match expression.kind {
            // A path to a function, called or not: `f(x)`, `T::f(x)`, and `apply(f, x)`.
            ExprKind::Path(ref path) => {
                if let Res::Def(DefKind::Fn | DefKind::AssocFn, def_id) =
                    self.typeck.qpath_res(path, expression.hir_id)
                {
                    self.add_call(def_id, self.typeck.node_args(expression.hir_id));
                }
            }
            // A method call, or an operator that type checking resolved to a trait method:
            // binary operators and comparisons (`a + b`, `a == b`, `a < b`), `-a`, `!a`, `*a`,
            // `a += b` and `a[i]`. Type checking names `deref_mut` and `index_mut` where the
            // place is mutated. Operators on primitive types record no method: they are built in.
            ExprKind::MethodCall(..)
            | ExprKind::Binary(..)
            | ExprKind::Unary(..)
            | ExprKind::AssignOp(..)
            | ExprKind::Index(..) => {
                if let Some(def_id) = self.typeck.type_dependent_def_id(expression.hir_id) {
                    self.add_call(def_id, self.typeck.node_args(expression.hir_id));
                }
            }
            _ => {}
        }
        intravisit::walk_expr(self, expression);
    }

    /// A binding by value owns its value, which is dropped at the end of its scope unless it is
    /// moved. A parameter is a binding too. A binding by reference owns nothing.
    fn visit_pat(&mut self, pattern: &'tcx Pat<'tcx>) {
        if let PatKind::Binding(..) = pattern.kind
            && let Some(mode) = self.typeck.pat_binding_modes().get(pattern.hir_id)
            && mode.0 == ByRef::No
        {
            self.add_drop(self.typeck.node_type(pattern.hir_id));
        }
        intravisit::walk_pat(self, pattern);
    }

    fn visit_body(&mut self, body: &Body<'tcx>) {
        intravisit::walk_body(self, body);
    }
}

/// Breadth-first search over the instances that `root` can reach, starting from `root` with its
/// own generic parameters, until one of them is `root` again with any arguments.
fn search<'tcx>(tcx: TyCtxt<'tcx>, graph: &Graph<'tcx>, root: LocalDefId) -> Outcome<'tcx> {
    let typing_env = TypingEnv::post_analysis(tcx, root);
    let own = tcx.erase_and_anonymize_regions(GenericArgs::identity_for_item(tcx, root));
    // Every instance reached so far, in the order reached, which is also the order of depth.
    let mut reached: FxIndexMap<FunctionInstance<'tcx>, Reach> = FxIndexMap::default();
    reached.insert((root, own), Reach { caller: 0, depth: 0 });
    let mut callees = Vec::new();
    for index in 0..=INSTANCES_PER_ROOT_MAX {
        let Some((&(function, args), &Reach { depth, .. })) = reached.get_index(index) else {
            return Outcome::Acyclic;
        };
        if index == INSTANCES_PER_ROOT_MAX || depth == CALL_DEPTH_MAX {
            return Outcome::Unbounded(function);
        }
        callees.clear();
        if let Err(dropped) =
            instance_callees(tcx, graph, typing_env, (function, args), &mut callees)
        {
            return Outcome::UnboundedDrop(function, dropped);
        }
        for &callee in &callees {
            if callee.0 == root {
                return Outcome::Cycle(cycle_path(&reached, index, callee));
            }
            reached.entry(callee).or_insert(Reach { caller: index, depth: depth + 1 });
        }
    }
    unreachable!("the search returns at the latest when it reaches the instance bound");
}

/// Adds to `callees` the instances of this crate that an instance calls, its calls first and its
/// drops after them. Returns the type of a dropped value that holds too many types to search.
fn instance_callees<'tcx>(
    tcx: TyCtxt<'tcx>,
    graph: &Graph<'tcx>,
    typing_env: TypingEnv<'tcx>,
    (function, args): FunctionInstance<'tcx>,
    callees: &mut Vec<FunctionInstance<'tcx>>,
) -> Result<(), Ty<'tcx>> {
    for &site in graph.calls.get(&function).into_iter().flatten() {
        call_callees(tcx, graph, typing_env, args, site, callees);
    }
    for &dropped in graph.drops.get(&function).into_iter().flatten() {
        // Resolving `Drop::drop` needs a normalized type, so a type that does not normalize is
        // not followed.
        let dropped = EarlyBinder::bind(tcx, dropped);
        if let Ok(instantiated) =
            tcx.try_instantiate_and_normalize_erasing_regions(args, typing_env, dropped)
        {
            drop_callees(tcx, graph, typing_env, instantiated, callees)?;
        }
    }
    Ok(())
}

/// Adds to `callees` the instance that a call site reaches when the function around it is
/// instantiated with `caller_args`, unless the callee has no body in this crate. A call through
/// `dyn` reaches the trait's method and the method of every type that becomes that `dyn`.
fn call_callees<'tcx>(
    tcx: TyCtxt<'tcx>,
    graph: &Graph<'tcx>,
    typing_env: TypingEnv<'tcx>,
    caller_args: GenericArgsRef<'tcx>,
    (declared, call_args): CallSite<'tcx>,
    callees: &mut Vec<FunctionInstance<'tcx>>,
) {
    let call_args = EarlyBinder::bind(tcx, call_args);
    let normalized =
        tcx.try_instantiate_and_normalize_erasing_regions(caller_args, typing_env, call_args);
    let (callee, args) = match normalized {
        Ok(args) => match Instance::try_resolve(tcx, typing_env, declared, args) {
            // A function with a body.
            Ok(Some(Instance { def: InstanceKind::Item(callee), args })) => (callee, args),
            // A call through `dyn`, which names the trait's method.
            Ok(Some(Instance { def: InstanceKind::Virtual(callee, _), args })) => {
                callees.extend(local_instance(tcx, callee, args));
                virtual_callees(tcx, graph, typing_env, callee, args, callees);
                return;
            }
            // An intrinsic or a compiler-generated shim: no body in this crate.
            Ok(Some(_)) => return,
            // Too generic to name an impl: the trait's own declaration stands in.
            Ok(None) | Err(_) => (declared, args),
        },
        // Resolving needs normalized arguments, so the declared callee stands in.
        Err(_) => (declared, call_args.instantiate(tcx, caller_args).skip_normalization()),
    };
    callees.extend(local_instance(tcx, callee, args));
}

/// Adds to `callees` the impls of `method` that a call through `dyn` can run: `args` names the
/// `dyn` as `Self`, and each type whose values become that `dyn` takes its place.
fn virtual_callees<'tcx>(
    tcx: TyCtxt<'tcx>,
    graph: &Graph<'tcx>,
    typing_env: TypingEnv<'tcx>,
    method: DefId,
    args: GenericArgsRef<'tcx>,
    callees: &mut Vec<FunctionInstance<'tcx>>,
) {
    let TyKind::Dynamic(bounds, _) = args.type_at(0).kind() else {
        unreachable!("a call through `dyn` has a `dyn` as `Self`");
    };
    let Some(principal) = bounds.principal_def_id() else {
        return;
    };
    for &value in graph.dyn_values.get(&principal).into_iter().flatten() {
        let value_args =
            tcx.mk_args_from_iter(std::iter::once(value.into()).chain(args.iter().skip(1)));
        if let Ok(Some(Instance { def: InstanceKind::Item(callee), args })) =
            Instance::try_resolve(tcx, typing_env, method, value_args)
        {
            callees.extend(local_instance(tcx, callee, args));
        }
    }
}

/// Adds to `callees` the `Drop::drop` of every type of this crate that dropping a value of
/// `dropped` runs. Returns `dropped` if it holds more than `DROPPED_TYPES_MAX` types.
fn drop_callees<'tcx>(
    tcx: TyCtxt<'tcx>,
    graph: &Graph<'tcx>,
    typing_env: TypingEnv<'tcx>,
    dropped: Ty<'tcx>,
    callees: &mut Vec<FunctionInstance<'tcx>>,
) -> Result<(), Ty<'tcx>> {
    // Every type that the value holds, in the order found. It is also the work list.
    let mut held: FxIndexSet<Ty<'tcx>> = FxIndexSet::default();
    let _newly_added = held.insert(dropped);
    for index in 0..=DROPPED_TYPES_MAX {
        let Some(&value) = held.get_index(index) else {
            return Ok(());
        };
        if index == DROPPED_TYPES_MAX {
            return Err(dropped);
        }
        // A type whose drop runs no code holds nothing that is dropped: `PhantomData<T>`,
        // `ManuallyDrop<T>` and `&T` hold no `T` in this sense.
        if !value.needs_drop(tcx, typing_env) {
            continue;
        }
        match *value.kind() {
            TyKind::Adt(adt, adt_args) if adt.did().is_local() => {
                if adt.destructor(tcx).is_some()
                    && let Some(drop_method) = graph.drop_method
                    && let Ok(Some(Instance { def: InstanceKind::Item(callee), args })) =
                        Instance::try_resolve(
                            tcx,
                            typing_env,
                            drop_method,
                            tcx.mk_args(&[value.into()]),
                        )
                {
                    callees.extend(local_instance(tcx, callee, args));
                }
                let fields = adt.all_fields().map(|field| field.ty(tcx, adt_args));
                held.extend(fields.filter_map(|field_type| {
                    tcx.try_normalize_erasing_regions(typing_env, field_type).ok()
                }));
            }
            // A type of another crate: its type arguments are taken to be dropped with it.
            TyKind::Adt(_, adt_args) => held.extend(adt_args.types()),
            TyKind::Tuple(elements) => held.extend(elements),
            TyKind::Array(element, _) | TyKind::Slice(element) => {
                let _newly_added = held.insert(element);
            }
            TyKind::Closure(_, closure_args) => held.extend(closure_args.as_closure().upvar_tys()),
            TyKind::Dynamic(bounds, _) => {
                if let Some(principal) = bounds.principal_def_id() {
                    held.extend(graph.dyn_values.get(&principal).into_iter().flatten().copied());
                }
            }
            _ => {}
        }
    }
    unreachable!("the walk returns at the latest when it reaches the type bound");
}

/// The instance of the function of this crate whose body contains `callee`, with `args` cut to
/// that function's own generic parameters, or `None` if `callee` is of another crate.
fn local_instance<'tcx>(
    tcx: TyCtxt<'tcx>,
    callee: DefId,
    args: GenericArgsRef<'tcx>,
) -> Option<FunctionInstance<'tcx>> {
    let root = tcx.typeck_root_def_id(callee).as_local()?;
    let generics = tcx.generics_of(root);
    assert!(args.len() >= generics.count(), "an instance has an argument for every parameter");
    Some((root, args.truncate_to(tcx, generics)))
}

/// Walks back from the instance at `last` to the start of the search, then appends `closing`,
/// the instance that closed the cycle. A self-call gives `[root, root]`.
fn cycle_path<'tcx>(
    reached: &FxIndexMap<FunctionInstance<'tcx>, Reach>,
    last: usize,
    closing: FunctionInstance<'tcx>,
) -> Vec<FunctionInstance<'tcx>> {
    let mut reversed = vec![closing];
    let mut index = last;
    for _ in 0..reached.len() {
        let (&instance, reach) =
            reached.get_index(index).expect("every caller is a reached instance");
        reversed.push(instance);
        if index == 0 {
            break;
        }
        assert!(reach.caller < index, "an instance is reached after its caller");
        index = reach.caller;
    }
    reversed.reverse();
    assert_eq!(reversed[0].0, closing.0, "the path starts and ends at the same function");
    reversed
}
