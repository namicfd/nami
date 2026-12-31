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
//! - a trait method that is still too generic to name an impl, or a call through `dyn`: the search
//!   continues in the trait's own declaration. A default body there is taken to be the one that
//!   runs, so a default method that calls itself is found; a method without a body ends the path;
//! - a function of another crate, whose body is not available under `cargo check`: the search
//!   continues in every function of this crate that it may call back (below).
//!
//! So `fn through<P: Probe>(p: &P) { p.value() }` has no cycle on its own, but
//! `impl Probe for Cycle` whose `value` calls `through(self)` does: from there `P` is `Cycle`,
//! and `p.value()` resolves to the function the search started from. A generic decorator
//! (`impl<T: Flux> Flux for Wrapper<T>` calling `self.inner.flux()`) is not reported, however
//! deeply it is nested, because for a generic `T` no impl is known.
//!
//! A cycle can cross crates: a generic function of `kernels` calls a trait method whose impl, in
//! `solver`, calls the function back. A static call from a function of another crate reaches a
//! trait method of this crate only through a bound, so the function is taken to call every method
//! that an impl of this crate gives to a trait that its bounds name, with the types of the call in
//! place of its parameters (`callbacks`). The bounds are its own, those of the impl or trait around
//! it, the supertraits of a trait that they name and the bounds on that trait's associated types,
//! and in turn those of an impl of another crate that meets one: comparing two `Vec<Cell>` calls
//! `Cell`'s `eq`. The `Clone` that the compiler implements for a tuple or a closure clones each
//! part. The same holds for the `Drop` impl of another crate that a drop runs: dropping a
//! `BufWriter<Port>` calls `Port`'s `write`.
//!
//! This over-approximates: the function may call another method of the trait, or none. The
//! report then names the function of the other crate on the path and says what the lint took it to
//! do. It needs no exemption: the method that closes such a cycle can move to an impl of its own
//! type.
//!
//! Closures count as part of the function that defines them, whether or not they are called.
//!
//! A call is any of these in a function body:
//!
//! - a path to a function, whether it is called or used as a value: `f(x)`, `T::f(x)`, and the `f`
//!   in `apply(f, x)` or `.map(T::f)`;
//! - a call that the compiler writes for `for` or `?`, such as `Iterator::next` and
//!   `FromResidual::from_residual`, which converts an error with `From::from`;
//! - a method call `x.f()`;
//! - an operator that type checking resolved to a trait method: `a + b`, `a == b`, `-a`, `!a`,
//!   `*a`, `a += b` and `a[i]` (`Index::index`; type checking names `index_mut` where the place is
//!   mutated);
//! - a deref that the compiler inserts through `Deref` or `DerefMut`: autoderef of a method
//!   receiver or a field access, and deref coercion;
//! - a drop of a value: a `Drop` terminator in the function's MIR, which is where the compiler
//!   drops a local, a temporary or the old value of an assigned place. A value that is moved away,
//!   returned or passed on is not dropped there. Dropping a value calls `Drop::drop` of every type
//!   of this crate that the value holds. Those are its own type and the types it holds in turn: the
//!   fields of a struct or enum, the elements of tuples, arrays and slices, and the captures of
//!   closures. Below a type of another crate with a `Drop` impl, a `PhantomData<T>` holds a `T`:
//!   that is how `Box<T>`, `Vec<T>`, `Rc<T>` and the maps say that they own values behind a
//!   pointer, and what the compiler's drop check reads. It also stands for the `T`s that the impl's
//!   body may drop, which the lint does not walk. `Weak<T>` has no such field and holds no `T`. A
//!   type of this crate would need `unsafe` to own a value behind a pointer, which nami bans, and
//!   its `Drop` body is walked, so its `PhantomData<T>` holds nothing, as it does elsewhere. A
//!   `ManuallyDrop<T>` holds a `T` in the same places: its `T` is not dropped with it, but the
//!   `Drop` impl of another crate around it may drop the `T`, as `array::IntoIter` does with the
//!   `[MaybeUninit<T>; N]` it holds (`MaybeUninit<T>` holds a `ManuallyDrop<T>`). Unlike a
//!   `PhantomData<T>`'s, its `T` sits inline in that impl's own storage, so the parts of the `T`
//!   count as below the impl too, through types of other crates, tuples, arrays and pattern types
//!   (`NonNull<T>` holds a `*const T is !null`). The walk stops counting them so at a type of this
//!   crate and at a closure's captures, whose parts it walks as values of their own. Elsewhere it
//!   holds nothing, and neither does `&T`. Below such an impl, a raw pointer or a `NonNull` to a
//!   `T` holds a `T` too, walked as a value of its own, as a `PhantomData<T>`'s is: many types of
//!   `std` own values through one without a `PhantomData` of them, such as `vec::Drain`, the maps'
//!   `Drain`s and the `mpsc` channels. `rc::Weak`, `sync::Weak` and `RwLockReadGuard` point to a
//!   value they never drop, and are named so that their pointers hold nothing. Elsewhere a raw
//!   pointer holds nothing;
//! - a call through `FnOnce::call_once`, such as `f()` for `f: F` with `F: FnOnce()`, which
//!   consumes the value it calls. A closure of kind `Fn` or `FnMut` called so runs in a shim that
//!   the compiler generates, which drops the closure's captures after the call. So the call counts
//!   as a drop of the value, unless the value is a closure of this crate of kind `FnOnce`, whose
//!   own body drops its captures or moves them out, and is searched as part of the function that
//!   defines it. A closure of another crate has no body here, so calling it counts as dropping its
//!   captures, whatever its kind. A `Box<F>` is called by moving the `F` out and calling it, so a
//!   boxed closure counts as the closure it holds. `Box` is the only owning pointer that implements
//!   `FnOnce`. A box with an allocator other than the global one counts as dropped, because the
//!   call drops the allocator with the box. The arguments, which `call_once` takes as one tuple by
//!   value, count as dropped too, as for a call to a function of another crate (below): so `fn
//!   apply<T, F: FnOnce(T)>(t: T, f: F) { f(t) }` called as `apply(value, drop)` drops `value`;
//! - a call to a function of another crate, or through a function pointer. A call to a method of a
//!   trait of another crate counts too, even where it resolves to an impl of this crate, such as
//!   `Iterator::next` on a type of this crate, whose body the search also follows: the MIR names
//!   the trait's method. It counts as a drop of each value passed to it by value, as `drop(value)`
//!   drops its argument inside `core`, and of the place behind each `&mut` or `*mut` that an
//!   argument is or holds, as `Vec::clear(&mut held)` drops the elements of `held` inside `alloc`,
//!   and as a function may clear the `&mut Vec<T>` that a struct passed to it by value holds. Where
//!   such a place, or an argument passed by value, is a `ManuallyDrop<T>` or a `MaybeUninit<T>`,
//!   alone or as the elements of an array or a slice, its `T` counts too, which the `unsafe`
//!   `ManuallyDrop::drop` and `MaybeUninit::assume_init_drop` drop inside `core`. What an
//!   `UnsafeCell` holds counts wherever an argument reaches it, through a shared reference or a
//!   `*const` too, as `RefCell::borrow_mut(&cell).clear()` drops what the cell holds. Behind a
//!   shared reference nothing else counts, except the place behind a `*mut`, whose copy writes as
//!   well; a `&mut` there gives shared access only. What an argument holds is read as for a dropped
//!   value, with references added. A value counts as dropped even where the function may return it,
//!   as `cmp::max(a, b)` returns one value and drops the other, and `fn checked<T>(x: T) ->
//!   Result<T, Invalid>` may drop `x` on its error path. Only a fixed list of functions is taken to
//!   keep what it takes: `mem::forget`, `Box::new`, `ManuallyDrop::new` and `MaybeUninit::new`,
//!   which never drop it. This over-approximates: `Vec::push(&mut held, value)` counts as dropping
//!   the elements of `held` and `value`, `convert::identity(value)` as dropping `value`, and
//!   `vec.into_boxed_slice()` as dropping the vector.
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
//! happens when a callee calls itself with generic arguments that grow with every call. The walk
//! over the bounds of a function of another crate is bounded in the functions and traits it
//! reaches, and a function whose search meets one past that bound is reported too. The
//! types that one dropped value holds are bounded too, and a function whose search meets a
//! value past that bound is reported in the same way, as is one whose search meets a dropped
//! value, or a type it holds, that does not normalize, or whose `Drop` impl does not resolve
//! because a `where` bound that names `Drop` hides it: the walk fails closed.
//!
//! The search can call a trait's method on a type nested deeper than the compiler's recursion
//! limit, for which the compiler does not say which impl runs. The lint then takes the only impl
//! whose header matches: the types that the program names meet the impl's bounds, and a larger type
//! of the search is taken to meet them too. Where the headers do not single out one impl, the
//! function is reported.
//!
//! The drops are read from optimized MIR. With the MIR inliner on (opt-level 2 or more, without
//! incremental builds), the body of an inlined function of another crate becomes part of the
//! MIR, and its drops are read from that body instead of from the call. So the verdict can
//! differ between profiles wherever reading the call differs from reading the body: where the
//! call over-approximates, and where a known gap below misses a drop that the body shows, as for
//! a value that the function reaches through a `static`. `bazel/check.sh` checks in the dev
//! profile, which does not inline.
//!
//! The lint also reports a struct or enum of this crate that holds itself, such as
//! `struct Node(Option<Box<Node>>)`, two types that hold each other, or a `Tree<T>` with a
//! `Vec<Tree<T>>`. What a type holds is read as for a dropped value, from its fields, with the
//! type's own generic parameters; the known gaps below list the shapes it misses. Dropping
//! such a value runs drop glue that the compiler generates, which drops the values of the same
//! type that it holds, so the drop recurses as deep as the values are linked. A `Drop` impl on
//! a type that owns the first value, which unlinks the rest in a loop, does not help: a value
//! dropped anywhere else still recurses. Store the values in one boxed slice and link them by
//! `u32` index instead, as nami stores everything. A type that holds itself only through a
//! `Weak`, a reference, a `ManuallyDrop` or a `PhantomData` holds no value of itself, and is not
//! reported. A type whose fields hold more than `DROPPED_TYPES_MAX` types, or hold a type that
//! does not normalize, is reported too, whatever its doc says: the check fails closed.
//!
//! One exception is written down on the type (ADR-20261202-0649): a type that holds itself is
//! not reported if a line of its doc starts with `Nesting depth capped by` and then names, in
//! backticks, an integer `const` item declared directly in the type's module, such as
//! ``/// Nesting depth capped by `DEPTH_MAX`.``. The constant caps how deep the values nest, so
//! it bounds the drop's stack depth too; the code that links the values must check it, which the
//! lint does not verify. A line with that start that names no such constant is reported, and so
//! is one on a type that does not hold itself, with its own parameters or in an instance that the
//! lint checks (see the known gaps). The exception covers only the drop glue: a
//! `Drop::drop` of the type that reaches itself is still reported as above.
//!
//! # Known gaps
//!
//! - A call back from a function of another crate is seen only where a bound of that function leads
//!   to it with the types of the call. Missed are an impl that the function reaches through `dyn
//!   Trait`, as `DebugStruct::field` reaches the `Debug` impl of a field, and a bound whose
//!   arguments do not normalize, or name an associated type of itself that no `where` clause
//!   resolves, as `C::Next::Next`, and nothing of this crate beside it.
//! - A method with type or const parameters of its own that a function of another crate calls back
//!   is searched with all of its parameters abstract, those of its impl included, since what the
//!   caller passes is not known (`called_back`). A cycle that only some instantiation closes is
//!   missed there.
//! - Calls through `dyn Trait` are followed only into the trait's default methods, not into the
//!   impls whose values were coerced to `dyn Trait`. For the same reason, dropping a `dyn Trait`
//!   drops nothing that the lint sees, and a type that holds itself through a `Box<dyn Any>` or
//!   another `dyn Trait` is not reported. Tidy bans `dyn` everywhere except in `xtask`,
//!   `#[cfg(test)]` modules, the UI cases in `lints/ui/` and a table of excused functions
//!   (ADR-20261204-1111), so the gap is open in those, and in code that a macro generates, which
//!   tidy does not see (ADR-20261223-0701).
//! - A type that holds itself only in some instantiation, as `struct Node<F: Family> { next:
//!   F::Next }` does as `Node<Boxed>` when `Boxed`'s `Next` is `Option<Box<Node<Boxed>>>`, is
//!   reported only where that instance names no generic parameter and a struct or enum of this
//!   crate holds it, or a function of this crate drops it (`check_instances`). Missed are an
//!   instance that names a parameter, such as `Node<(T, Boxed)>` in a generic function, and one
//!   that this crate only builds and hands on, or that only another crate drops. A type whose doc
//!   line names the cap is not reported for its instances either, and a doc line on a type that the
//!   lint sees hold itself only through a missed instance is reported as misplaced.
//! - A call through a function pointer or an `Fn` bound is not an edge. A function value is seen
//!   only where it is named, so a pointer that is stored (in a struct, a static or a table) and
//!   called from a function that did not name it closes no cycle. Tidy bans function pointers where
//!   it bans `dyn` (ADR-20261204-1111), but not `impl Fn` parameters.
//! - A drop inside a function of another crate is read only from the types of the arguments of the
//!   call, so a value that the function reaches otherwise is missed: through a `static`, a
//!   thread-local, or a pointer whose type does not say what it points to, such as one cast from an
//!   integer, or a `*const` that the function casts to a `*mut`. Only a `ManuallyDrop` or a
//!   `MaybeUninit` that is an argument passed by value or a place the function may write (behind a
//!   `&mut` or a `*mut`, or in an `UnsafeCell`), or the elements of an array or a slice there, has
//!   its `T` counted, not one in a field of a struct.
//! - Below a `Drop` impl of another crate, a raw pointer or a `NonNull` counts as holding what it
//!   points to, even where the impl never drops through it. Only `rc::Weak`, `sync::Weak` and
//!   `RwLockReadGuard` are named as not dropping through theirs (`points_without_owning`). Any
//!   other type of another crate like them, such as the unstable `MappedMutexGuard` or a
//!   `cell::Ref` held inline below another `Drop` impl, is read as dropping what it points to. That
//!   is a false positive, not a missed cycle.
//! - A type of another crate with a `Drop` impl that owns values through a pointer whose type does
//!   not say what they are, such as a `*mut u8` or a `*const ()`, without a `PhantomData` of them
//!   among its fields, is not followed into those values. Nor is such an impl followed into the
//!   parts of a value it holds through a pointer or a `PhantomData`: that value is taken to be
//!   dropped as a whole, as `Rc` drops its `RcInner<T>`'s `value`, and is walked as a type of its
//!   own. So a type inside it with a `Drop` impl of its own is still followed, as in
//!   `Rc<array::IntoIter<T, 1>>`, which reaches the `T`. Missed is only a `ManuallyDrop` or a
//!   `MaybeUninit` in that value that no `Drop` impl of the value's own types holds, which the
//!   outer impl alone could reach into, as `btree_map::IntoIter` drops the keys and values that a
//!   node holds in `MaybeUninit`s. Counting the parts of a pointed-to value as below the impl would
//!   close that, but would read `vec![ManuallyDrop::new(value)]` as dropping the `value`, through
//!   the `Box` the macro builds.
//! - Below a `Drop` impl of another crate, a `ManuallyDrop` or a `MaybeUninit` inside a value that
//!   the impl holds inline, in a `ManuallyDrop` of its own, counts as dropping what it holds,
//!   though the impl may drop the value as a whole and drop nothing inside it.
//!   `array::IntoIter<(ManuallyDrop<T>, String), 1>` is read as dropping a `T`. That is a false
//!   positive, not a missed cycle.
//! - The other way round, a `MaybeUninit` or a `ManuallyDrop` inside a type of this crate, or in a
//!   closure's captures, that such an impl holds inline is not counted as dropping what it holds:
//!   the walk stops counting parts as below the impl there. In `array::IntoIter<ManuallyDrop<Wrap>,
//!   1>` with a local `struct Wrap(MaybeUninit<T>)`, the `T` is not reached. Safe drop glue never
//!   drops what a `MaybeUninit` holds, so a cycle through it needs the foreign impl to reach into
//!   the local type's storage.
//! - Dropping an `async` block, an async closure's future or another coroutine does not drop what
//!   it captured, as far as the lint sees. nami bans `async` (tidy's `async` and `async-closure`),
//!   but tidy does not see code inside a macro call.
//! - A closure of kind `FnOnce` in a `std::panic::AssertUnwindSafe`, called through `FnOnce`, is
//!   read as dropping its captures: only a `Box` around it is peeled off. That is a false positive,
//!   not a missed cycle.
//! - A `Drop` type of another nami crate, such as a handle that only tags a type with
//!   `PhantomData<T>`, reads as owning a `T`, though it cannot own one without `unsafe`. That is a
//!   false positive, kept on purpose: the body of a `Drop` impl of another crate is not walked, and
//!   it may drop a `T` that its bounds let it make, so the `PhantomData<T>` is what stands for it.
//!   Tag with `PhantomData<fn() -> T>`, which the walk does not read as owning.
//! - A generic function is searched with its own parameters, so it is reported only if its cycle
//!   does not depend on them. If only some instantiation is recursive, the report is at the
//!   function whose call chooses that instantiation, when that function is in this crate.

use clippy_utils::diagnostics::span_lint;
use rustc_data_structures::fx::{FxIndexMap, FxIndexSet};
use rustc_hir::def::{DefKind, Namespace, Res};
use rustc_hir::intravisit::{self, Visitor};
use rustc_hir::{Body, Expr, ExprKind};
use rustc_lint::{LateContext, Lint};
use rustc_middle::mir::{Operand, TerminatorKind};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
use rustc_middle::ty::print::{FmtPrinter, Printer};
use rustc_middle::ty::{
    ClosureKind, EarlyBinder, GenericArg, GenericArgs, GenericArgsRef, Instance, InstanceKind,
    ShimKind, Ty, TyCtxt, TyKind, TypeckResults, TypingEnv,
};
use rustc_span::def_id::{DefId, LocalDefId};
use rustc_span::sym;
use rustc_structures::Limit;

use crate::solver::{self, Resolution};

/// Upper bound on the instances expanded in the search from one function. A function whose calls
/// reach more is reported. Above the instances of a chain `CALL_DEPTH_MAX` deep, yet small enough
/// that a search cut off here ends in seconds (ADR-20261208-1045). A test that runs many controls
/// through generic checks can come near it without a cycle: split such a test.
const INSTANCES_PER_ROOT_MAX: usize = 2_048;

/// Upper bound on the calls between the start of a search and any instance it expands. Generic
/// arguments can grow with every call, and the compiler recurses over them when it resolves a
/// call, so this bound also keeps the compiler's own stack shallow.
const CALL_DEPTH_MAX: usize = 500;

/// Upper bound on the types printed for one function in a message. The rest is elided.
const TYPES_PER_NAME_MAX: usize = 32;

/// Upper bound on the types that one dropped value holds, itself included, so that the walk ends
/// whatever the type. The search instantiates a function that calls itself with a growing
/// generic argument with ever larger types, so a value it drops can hold ever more types. A value
/// of gpui's, such as its `Window`, holds more than 2,000 (ADR-20261225-0901).
const DROPPED_TYPES_MAX: usize = 5_000;

/// Upper bound on the `Box`es peeled off a value called through `FnOnce::call_once`. A value
/// boxed deeper than this counts as dropped when it is called, so the search fails closed.
const BOXES_MAX: usize = 64;

/// How a doc line of a type that holds itself starts when it names the constant that caps how
/// deep its values nest, such as ``/// Nesting depth capped by `DEPTH_MAX`.``. Such a type is
/// not reported if the constant is an integer `const` item of its module: the stack depth of
/// its drop glue is bounded by that constant (ADR-20261202-0649).
const DEPTH_CAP_MARKER: &str = "Nesting depth capped by";

/// A call in a function body: the declared callee and the call's generic arguments, written in
/// the generic parameters of the function that contains the call.
type CallSite<'tcx> = (DefId, GenericArgsRef<'tcx>);

/// The call sites of every function of the crate that has a body. Closures are merged into the
/// function that defines them.
type CallSites<'tcx> = FxIndexMap<LocalDefId, FxIndexSet<CallSite<'tcx>>>;

/// A function of this crate and the generic arguments it is called with, written in the generic
/// parameters of the function the search started from.
type FunctionInstance<'tcx> = (LocalDefId, GenericArgsRef<'tcx>);

/// The instances that a search reached, each with the typing environment in whose generic
/// parameters its arguments are written, and how it was first reached.
type Reached<'tcx> = FxIndexMap<(FunctionInstance<'tcx>, TypingEnv<'tcx>), Reach>;

/// Everything the search follows, collected once for the crate.
struct Graph<'tcx> {
    /// The call sites of every function of the crate that has a body.
    calls: CallSites<'tcx>,
    /// The types of the values that each function may drop, written in its generic parameters,
    /// each with how it may drop them. Closures are merged into the function that defines them.
    drops: FxIndexMap<LocalDefId, FxIndexSet<(Ty<'tcx>, Dropped)>>,
    /// `Drop::drop`.
    drop_method: DefId,
}

/// How a function may drop a value that its MIR names.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Dropped {
    /// A `Drop` terminator drops the value itself.
    Value,
    /// A call through `FnOnce::call_once` calls the value, which drops it unless it is a closure
    /// of this crate of kind `FnOnce` (`instance_callees`).
    Called,
    /// The value is passed by value to a function of another crate, which may drop it and the
    /// values it reaches through it (`passed_drops`).
    Passed,
}

/// How a function of another crate reaches a place through the values passed to it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Access {
    /// Passed by value: the function owns the place and may drop it.
    Owned,
    /// Through a `&mut` or a `*mut`: the function may drop the place, by replacing it, or by
    /// dropping the `T` of a `ManuallyDrop<T>` or a `MaybeUninit<T>` in place.
    Mutable,
    /// Through a `&` or a `*const`: the function may drop only what an `UnsafeCell` in the place
    /// holds, by interior mutability.
    Shared,
}

/// What the search works in at one instance: the crate, its call graph, and a typing
/// environment.
#[derive(Clone, Copy)]
struct Scope<'graph, 'tcx> {
    /// The crate.
    tcx: TyCtxt<'tcx>,
    /// The call sites and drops of the crate's functions.
    graph: &'graph Graph<'tcx>,
    /// The typing environment in which the instance at hand is resolved: the root's, or that of a
    /// generic method that a function of another crate calls back (`called_back`).
    typing_env: TypingEnv<'tcx>,
}

/// How the search first reached an instance.
#[derive(Clone, Copy)]
struct Reach {
    /// Index of the calling instance, in the order reached. The start is its own caller.
    caller: usize,
    /// Number of calls from the start of the search.
    depth: usize,
    /// The function of another crate that the caller calls and that may call the instance back.
    through: Option<DefId>,
}

/// An instance that another one calls.
#[derive(Clone, Copy)]
struct Called<'tcx> {
    /// The instance called.
    instance: FunctionInstance<'tcx>,
    /// The typing environment in whose generic parameters the instance's arguments are written.
    typing_env: TypingEnv<'tcx>,
    /// The function of another crate that may call the instance back, or `None` for a call in
    /// the caller's own body.
    through: Option<DefId>,
}

/// The functions that an instance calls, with their arguments.
#[derive(Default)]
struct Callees<'tcx> {
    /// Those of this crate, whose bodies the search follows.
    local: Vec<FunctionInstance<'tcx>>,
    /// Those of other crates, whose bounds say what they may call back (`callbacks`).
    foreign: FxIndexSet<CallSite<'tcx>>,
}

impl<'tcx> Callees<'tcx> {
    /// Adds a resolved function of any crate.
    fn add(&mut self, tcx: TyCtxt<'tcx>, (callee, args): CallSite<'tcx>) {
        match local_instance(tcx, callee, args) {
            Some(instance) => self.local.push(instance),
            None => {
                let _newly_added = self.foreign.insert((callee, args));
            }
        }
    }
}

/// One function on the path of a cycle.
struct Step<'tcx> {
    /// The function and its arguments.
    instance: FunctionInstance<'tcx>,
    /// The function of another crate through which the step before calls it, if any.
    through: Option<DefId>,
}

/// Why the functions that an instance calls are not known.
enum CalleesUnknown {
    /// The drops of a value are not known.
    Drops(DropUnknown),
    /// This function of another crate may call back into more than `INSTANCES_PER_ROOT_MAX`
    /// functions and traits.
    Callbacks(DefId),
    /// Which impl a method is called on is not known (`Resolution::TooDeep`).
    Unresolved,
}

impl From<DropUnknown> for CalleesUnknown {
    fn from(value: DropUnknown) -> Self {
        Self::Drops(value)
    }
}

impl CalleesUnknown {
    /// What a search finds that stops in `function` for this reason.
    fn outcome<'tcx>(self, function: LocalDefId) -> Outcome<'tcx> {
        match self {
            Self::Drops(DropUnknown::TooLarge) => Outcome::UnboundedDrop(function),
            Self::Drops(DropUnknown::Unnormalized) => Outcome::UnnormalizedDrop(function),
            Self::Callbacks(foreign) => Outcome::UnboundedCallbacks(function, foreign),
            Self::Unresolved => Outcome::Unresolved(function),
        }
    }
}

/// What the search from one function found.
enum Outcome<'tcx> {
    /// The function cannot reach itself.
    Acyclic,
    /// One shortest call path from the function back to itself, both ends included.
    Cycle(Vec<Step<'tcx>>),
    /// The search hit `INSTANCES_PER_ROOT_MAX`, in this function.
    TooManyInstances(LocalDefId),
    /// The search hit `CALL_DEPTH_MAX`, in this function.
    TooDeepCalls(LocalDefId),
    /// This function calls a function of another crate, the second, whose bounds lead to more than
    /// `INSTANCES_PER_ROOT_MAX` functions and traits.
    UnboundedCallbacks(LocalDefId, DefId),
    /// This function calls a trait method, or a function of another crate that may call one, on a
    /// type nested too deep to tell which impl the call reaches.
    Unresolved(LocalDefId),
    /// A value that the function drops holds more than `DROPPED_TYPES_MAX` types.
    UnboundedDrop(LocalDefId),
    /// A value that the function drops, or a type it holds, does not normalize or has a `Drop`
    /// impl that does not resolve.
    UnnormalizedDrop(LocalDefId),
}

/// Why the drops of a value are not known.
enum DropUnknown {
    /// The value holds more than `DROPPED_TYPES_MAX` types.
    TooLarge,
    /// The value's type, or a type it holds, does not normalize, or the `Drop` impl of a type
    /// that it holds does not resolve, as under a `where` bound that names `Drop`.
    Unnormalized,
}

/// The message for `name`, whose search hit `INSTANCES_PER_ROOT_MAX` in `stopped_in`.
fn too_many_instances_message(name: &str, stopped_in: &str) -> String {
    format!(
        "`{name}` cannot be shown to be free of recursion: its calls reach more than \
         {INSTANCES_PER_ROOT_MAX} function instances. The search stopped in `{stopped_in}`. If a \
         function on the way there calls itself with generic arguments that grow with every call, \
         rewrite that one as a bounded loop. If there is no such cycle, `{name}` calls too many \
         instances of generic functions: split it, so that each part reaches fewer (ADR-0006)"
    )
}

/// The message for `name`, whose search hit `CALL_DEPTH_MAX` in `stopped_in`.
fn too_deep_calls_message(name: &str, stopped_in: &str) -> String {
    format!(
        "`{name}` cannot be shown to be free of recursion: its calls nest more than \
         {CALL_DEPTH_MAX} deep. The search stopped in `{stopped_in}`, which probably calls itself \
         with generic arguments that grow with every call. Rewrite it as a bounded loop (ADR-0006)"
    )
}

/// Reports every function of the crate that can reach itself.
pub fn check_crate(context: &LateContext<'_>, lint: &'static Lint) {
    let tcx = context.tcx;
    let graph = graph(tcx);
    for &root in graph.calls.keys() {
        let name = tcx.def_path_str(root.to_def_id());
        let message = match search(tcx, &graph, root) {
            Outcome::Acyclic => continue,
            Outcome::Cycle(path) => cycle_message(tcx, &name, &path),
            Outcome::TooManyInstances(stopped_in) => {
                too_many_instances_message(&name, &tcx.def_path_str(stopped_in.to_def_id()))
            }
            Outcome::TooDeepCalls(stopped_in) => {
                too_deep_calls_message(&name, &tcx.def_path_str(stopped_in.to_def_id()))
            }
            Outcome::UnboundedCallbacks(caller, foreign) => format!(
                "`{name}` cannot be shown to be free of recursion: the search reached `{}`, \
                 which calls `{}` of another crate, whose bounds lead to more than \
                 {INSTANCES_PER_ROOT_MAX} functions and traits. Most likely an impl of one of the \
                 traits has an associated type that grows without end: call the function with \
                 types whose bounds end (ADR-0006)",
                tcx.def_path_str(caller.to_def_id()),
                tcx.def_path_str(foreign)
            ),
            Outcome::Unresolved(stopped_in) => format!(
                "`{name}` cannot be shown to be free of recursion: the search reached `{}`, \
                 which calls a trait method, or a function of another crate that may call one, on \
                 a type nested deeper than the compiler's recursion limit, so the impl that runs \
                 is not known. Most likely the type grows with generic arguments that grow with \
                 every call: rewrite the call as a bounded loop (ADR-0006)",
                tcx.def_path_str(stopped_in.to_def_id())
            ),
            // The type is not printed: it is what grew too large.
            Outcome::UnboundedDrop(stopped_in) => format!(
                "`{name}` cannot be shown to be free of recursion: the search reached `{}`, \
                 which drops a value whose type holds more than {DROPPED_TYPES_MAX} types. \
                 If the type grows with generic arguments that grow with every call, rewrite \
                 the call as a bounded loop; if it is simply that large, split it (ADR-0006)",
                tcx.def_path_str(stopped_in.to_def_id())
            ),
            Outcome::UnnormalizedDrop(stopped_in) => format!(
                "`{name}` cannot be shown to be free of recursion: the search reached `{}`, \
                 which drops a value whose type, or a type that it holds, does not normalize \
                 or has a `Drop` impl that does not resolve, so the `Drop` impls that the drop \
                 runs are not known. A `where` bound that names `Drop` hides the impl: remove \
                 it (the compiler warns of it as `drop_bounds`). Otherwise, most likely the type \
                 grows with generic arguments that grow with every call until the compiler \
                 gives up on it, then rewrite the call as a bounded loop. If not, this is a gap \
                 in the lint: file it with `cargo xtask issue file --kind bug <file.md>` \
                 (ADR-0006)",
                tcx.def_path_str(stopped_in.to_def_id())
            ),
        };
        span_lint(context, lint, tcx.def_span(root), message);
    }
    let held_by_instance = check_instances(context, lint, &graph);
    check_types(context, lint, &held_by_instance);
}

/// The report of the function `name`, which reaches itself along `path`. A path through a
/// function of another crate may be one that never runs, so the report says what it rests on.
fn cycle_message<'tcx>(tcx: TyCtxt<'tcx>, name: &str, path: &[Step<'tcx>]) -> String {
    assert!(path.len() >= 2, "a cycle holds its function at both ends");
    let mut names: Vec<String> = Vec::new();
    for step in path {
        names.extend(step.through.map(|foreign| tcx.def_path_str(foreign)));
        names.push(instance_name(tcx, step.instance));
    }
    let crosses = path.iter().any(|step| step.through.is_some());
    let assumed = if crosses {
        ". The lint does not see the body of a function of another crate, so it takes the one on \
         this path to call back every method of the traits that its bounds name. If it never \
         calls the method shown, move that method's trait impl to a type of its own"
    } else {
        ""
    };
    format!(
        "`{name}` is recursive: {}. Rewrite it as a bounded loop (ADR-0006){assumed}",
        names.join(" -> ")
    )
}

/// Reports the structs and enums of the crate that hold themselves only with some generic
/// arguments, which `check_types` does not see: in `struct Node<F: Family> { next: F::Next }`,
/// `Node<Boxed>` holds itself if `Boxed`'s `Next` is `Option<Box<Node<Boxed>>>`. Checked are the
/// instances without generic parameters that a struct or enum of the crate holds, with its own
/// parameters, or that a function of the crate drops, as far as `held_types` reaches. A type
/// that holds itself with its own parameters, or cannot be shown not to, is left to
/// `check_types`, which reports it. Each type is reported once, at its definition, naming its
/// first such instance. A doc line that names the constant capping how deep the values nest
/// exempts the type, as in `check_types` (ADR-20261202-0649), where the walk finishes: an
/// instance whose walk fails is reported whatever the doc says, and its doc line is not judged.
/// Returns the types with an instance that holds itself or cannot be shown not to, so that
/// `check_types` does not report their cap line as misplaced.
fn check_instances<'tcx>(
    context: &LateContext<'tcx>,
    lint: &'static Lint,
    graph: &Graph<'tcx>,
) -> FxIndexSet<DefId> {
    let tcx = context.tcx;
    let mut roots = Vec::new();
    for item in tcx.hir_crate_items(()).definitions() {
        if matches!(tcx.def_kind(item), DefKind::Struct | DefKind::Enum) {
            let own = GenericArgs::identity_for_item(tcx, item);
            roots.push((item, Ty::new_adt(tcx, tcx.adt_def(item), own)));
        }
    }
    for (&function, dropped) in &graph.drops {
        roots.extend(dropped.iter().map(|&(value, _)| (function, value)));
    }
    let mut instances: FxIndexSet<Ty<'_>> = FxIndexSet::default();
    for (owner, root) in roots {
        instances.extend(concrete_instances(tcx, owner, root));
    }
    let mut held_by_instance: FxIndexSet<DefId> = FxIndexSet::default();
    for instance in instances {
        let TyKind::Adt(adt, _) = *instance.kind() else {
            unreachable!("`concrete_instances` returns only structs and enums");
        };
        let item = adt.did().expect_local();
        if held_by_instance.contains(&adt.did()) || !matches!(holds_itself(tcx, item), Ok(false)) {
            continue;
        }
        // The walk of the root that holds the instance finished, and the instance holds only
        // types that the root holds, so the walk below fails only if normalizing a field here
        // differs from normalizing it for the root. It then fails closed.
        let message = match (instance_holds_itself(tcx, instance), depth_cap(tcx, item)) {
            (Ok(false), _) => continue,
            (Ok(true), Some(DepthCap::Named)) => None,
            (Ok(true), None) => Some(format!(
                "`{instance}` holds values of its own type, so dropping one recurses through \
                 the drop glue that the compiler generates, as deep as the values are linked. \
                 Store the values in one boxed slice and link them by `u32` index instead. If a \
                 constant caps how deep they nest, and the code that links them checks it, name \
                 it in a doc line of the type: ``{DEPTH_CAP_MARKER} `NAME`.`` (ADR-0006, \
                 ADR-20261202-0649)"
            )),
            (Ok(true), Some(DepthCap::Unnamed)) => Some(format!(
                "`{instance}` holds values of its own type, and the doc line that starts \
                 `{DEPTH_CAP_MARKER}` does not go on with the name of an integer `const` item of \
                 the type's module in backticks. Write ``{DEPTH_CAP_MARKER} `NAME`.``, naming \
                 the constant that caps how deep the values nest (ADR-20261202-0649)"
            )),
            (Err(_), _) => Some(format!(
                "`{instance}` cannot be shown not to hold itself: its fields hold more than \
                 {DROPPED_TYPES_MAX} types, or a type that does not normalize (ADR-0006)"
            )),
        };
        let _newly_added = held_by_instance.insert(adt.did());
        if let Some(message) = message {
            span_lint(context, lint, tcx.def_span(adt.did()), message);
        }
    }
    held_by_instance
}

/// The structs and enums of this crate, with generic arguments and none of them a parameter,
/// that a value of type `root` holds, `root` included, where `root` is written in the generic
/// parameters of `owner`. A walk that fails yields none: `check_types` and the search from
/// `owner` walk the same value and report it.
fn concrete_instances<'tcx>(tcx: TyCtxt<'tcx>, owner: LocalDefId, root: Ty<'tcx>) -> Vec<Ty<'tcx>> {
    assert!(
        matches!(tcx.def_kind(owner), DefKind::Struct | DefKind::Enum)
            || tcx.hir_maybe_body_owned_by(owner).is_some(),
        "a root is held by a type or dropped by a function"
    );
    let typing_env = TypingEnv::post_analysis(tcx, owner);
    let root = solver::normalize(tcx, typing_env, rustc_middle::ty::Unnormalized::new_wip(root));
    let Ok(root) = root else {
        return Vec::new();
    };
    let Ok(held) = held_types(tcx, typing_env, [root]) else {
        return Vec::new();
    };
    let instances: Vec<Ty<'tcx>> = held
        .iter()
        .map(|&(value, _)| value)
        .filter(|value| {
            matches!(value.kind(), TyKind::Adt(adt, args) if adt.did().is_local()
                && (adt.is_struct() || adt.is_enum())
                && args.non_erasable_generics().next().is_some())
                && !rustc_middle::ty::TypeVisitableExt::has_param(value)
        })
        .collect();
    assert_eq!(held.get_index(0), Some(&(root, false)), "the walk starts at the root: {root}");
    instances
}

/// Whether dropping a value of `instance`, a struct or enum of this crate with generic arguments
/// that name no parameter, drops a value of `instance` itself through its fields. An instance
/// of the same struct or enum with other arguments does not count, as `Wrapper<u32>` in
/// `Wrapper<Wrapper<u32>>`: an instance whose arguments grow without end holds more than
/// `DROPPED_TYPES_MAX` types, and the walk fails. Fails as `held_types` does.
fn instance_holds_itself<'tcx>(tcx: TyCtxt<'tcx>, instance: Ty<'tcx>) -> Result<bool, DropUnknown> {
    assert!(
        !rustc_middle::ty::TypeVisitableExt::has_param(&instance),
        "an instance names no generic parameter: {instance}"
    );
    let TyKind::Adt(adt, args) = *instance.kind() else {
        unreachable!("only a struct or an enum is checked as an instance");
    };
    assert!(adt.is_struct() || adt.is_enum(), "only a struct or an enum is checked: {instance}");
    let typing_env = TypingEnv::fully_monomorphized();
    let mut fields = Vec::new();
    for field in adt.all_fields() {
        let field_type = solver::normalize(tcx, typing_env, field.ty(tcx, args))
            .map_err(|_| DropUnknown::Unnormalized)?;
        fields.push(field_type);
    }
    let held = held_types(tcx, typing_env, fields)?;
    // Both sides are normalized with their regions erased, so equal types compare equal.
    Ok(held.iter().any(|&(value, _)| value == instance))
}

/// Reports the structs and enums of the crate that hold themselves, as far as `holds_itself`
/// sees. Dropping a value of such a type drops the values of its own type that it holds, through
/// drop glue that the compiler generates, so the drop recurses as deep as the values are linked,
/// whatever `Drop` impls say. Every struct and enum is checked, but a field that holds a value
/// of the type without ever dropping it, through a `ManuallyDrop` or a `PhantomData` of itself,
/// a reference or a `Weak`, does not count as holding it. A type whose doc names
/// the constant that caps how deep its values nest (see `DEPTH_CAP_MARKER`) is not reported, and
/// a doc line that names no such constant, or sits on a type that does not hold itself, is. The
/// exemption applies only where the walk finishes: a type that the walk cannot finish
/// (`DropUnknown::TooLarge`, `DropUnknown::Unnormalized`) is reported whatever its doc says.
/// A type in `held_by_instance` has an instance that holds itself or cannot be shown not to,
/// which `check_instances` reported or exempted, so its doc line is not reported here.
fn check_types(
    context: &LateContext<'_>,
    lint: &'static Lint,
    held_by_instance: &FxIndexSet<DefId>,
) {
    let tcx = context.tcx;
    for item in tcx.hir_crate_items(()).definitions() {
        if !matches!(tcx.def_kind(item), DefKind::Struct | DefKind::Enum) {
            continue;
        }
        let name = tcx.def_path_str(item.to_def_id());
        let message = match (holds_itself(tcx, item), depth_cap(tcx, item)) {
            (Ok(false), None) | (Ok(true), Some(DepthCap::Named)) => continue,
            (Ok(false), Some(_)) if held_by_instance.contains(&item.to_def_id()) => continue,
            (Ok(false), Some(_)) => format!(
                "`{name}` holds no value of its own type, but its doc says `{DEPTH_CAP_MARKER} \
                 ..`: remove that line, which exempts only a type that holds itself \
                 (ADR-20261202-0649)"
            ),
            (Ok(true), None) => format!(
                "`{name}` holds values of its own type, so dropping one recurses through the drop \
                 glue that the compiler generates, as deep as the values are linked. Store the \
                 values in one boxed slice and link them by `u32` index instead. If a constant \
                 caps how deep they nest, and the code that links them checks it, name it in a \
                 doc line of the type: ``{DEPTH_CAP_MARKER} `NAME`.`` (ADR-0006, \
                 ADR-20261202-0649)"
            ),
            (Ok(true), Some(DepthCap::Unnamed)) => format!(
                "`{name}` holds values of its own type, and the doc line that starts \
                 `{DEPTH_CAP_MARKER}` does not go on with the name of an integer `const` item of \
                 the type's module in backticks. Write ``{DEPTH_CAP_MARKER} `NAME`.``, naming \
                 the constant that caps how deep the values nest (ADR-20261202-0649)"
            ),
            (Err(DropUnknown::TooLarge), _) => format!(
                "`{name}` cannot be shown not to hold itself: its fields hold more than \
                 {DROPPED_TYPES_MAX} types. If they grow with its generic arguments, it holds \
                 ever larger versions of itself, and dropping one recurses (ADR-0006)"
            ),
            (Err(DropUnknown::Unnormalized), _) => format!(
                "`{name}` cannot be shown not to hold itself: a projection in a type that its \
                 fields hold does not normalize, so the lint could not finish walking what they \
                 hold, and it reports `{name}`. Most likely normalizing the projection grows \
                 with generic arguments or nests deeper than the compiler's recursion limit. If \
                 it does neither, file it with `cargo xtask issue file --kind bug <file.md>` \
                 (ADR-0006)"
            ),
        };
        span_lint(context, lint, tcx.def_span(item), message);
    }
}

/// What the doc of the struct or enum `item` says caps how deep its values nest: `None` if no
/// doc line starts with `DEPTH_CAP_MARKER`, else what the first such line names.
fn depth_cap(tcx: TyCtxt<'_>, item: LocalDefId) -> Option<DepthCap> {
    assert!(
        matches!(tcx.def_kind(item), DefKind::Struct | DefKind::Enum),
        "only a struct or an enum has its depth cap read"
    );
    let docs: Vec<_> = tcx
        .hir_attrs(tcx.local_def_id_to_hir_id(item))
        .iter()
        .filter_map(rustc_attr_ir::Attribute::doc_str)
        .collect();
    let line = docs
        .iter()
        .flat_map(|doc| doc.as_str().lines())
        .find_map(|line| line.trim().strip_prefix(DEPTH_CAP_MARKER))?;
    let quoted = line.trim_start().strip_prefix('`').and_then(|rest| rest.split_once('`'));
    match quoted {
        Some((name, _)) if is_integer_constant(tcx, item, name) => Some(DepthCap::Named),
        _ => Some(DepthCap::Unnamed),
    }
}

/// What a doc line that starts with `DEPTH_CAP_MARKER` names.
enum DepthCap {
    /// An integer `const` item declared directly in the type's module, in backticks right after
    /// the marker.
    Named,
    /// Nothing else counts as naming the cap.
    Unnamed,
}

/// Whether `name` is the name of a `const` item declared directly in the module that declares
/// the type `item`, whose type is an integer. A constant of another module, or one declared
/// inside a function or a block of the same module, does not count, so that renaming or
/// deleting the cap next to the type cannot leave the line naming an unrelated constant. A type
/// declared inside a function has no module of its own to hold a cap, so it never counts.
fn is_integer_constant(tcx: TyCtxt<'_>, item: LocalDefId, name: &str) -> bool {
    let module = tcx.local_parent(item);
    if tcx.def_kind(module) != DefKind::Mod {
        return false;
    }
    // The type of a `const` item is written out in full, so it needs no normalizing.
    tcx.hir_crate_items(()).definitions().any(|constant| {
        matches!(tcx.def_kind(constant), DefKind::Const)
            && tcx.local_parent(constant) == module
            && tcx.item_name(constant.to_def_id()).as_str() == name
            && tcx.type_of(constant).instantiate_identity().skip_norm_wip().is_integral()
    })
}

/// Whether dropping a value of the struct or enum `item`, with its own generic parameters, drops
/// a value of `item` with any arguments, through its fields. Fails as `held_types` does.
fn holds_itself(tcx: TyCtxt<'_>, item: LocalDefId) -> Result<bool, DropUnknown> {
    let typing_env = TypingEnv::post_analysis(tcx, item);
    let adt = tcx.adt_def(item);
    assert!(adt.is_struct() || adt.is_enum(), "only a struct or an enum is checked");
    let own = GenericArgs::identity_for_item(tcx, item);
    let mut fields = Vec::new();
    for field in adt.all_fields() {
        // Type checking normalized every field with its own parameters, and a field that does
        // not normalize fails to compile (E0275), so this fails only in a crate with errors.
        let field_type = solver::normalize(tcx, typing_env, field.ty(tcx, own))
            .map_err(|_| DropUnknown::Unnormalized)?;
        fields.push(field_type);
    }
    let held = held_types(tcx, typing_env, fields)?;
    Ok(held.iter().any(|&(value, _)| {
        matches!(value.kind(), TyKind::Adt(held_adt, _) if held_adt.did() == item.to_def_id())
    }))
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

/// Collects the calls and the drops of every function of the crate that has a body.
fn graph(tcx: TyCtxt<'_>) -> Graph<'_> {
    let mut calls = CallSites::default();
    let mut drops: FxIndexMap<LocalDefId, FxIndexSet<(Ty<'_>, Dropped)>> = FxIndexMap::default();
    for owner in tcx.hir_body_owners() {
        if !matches!(tcx.def_kind(owner), DefKind::Fn | DefKind::AssocFn | DefKind::Closure) {
            continue;
        }
        let root = tcx.typeck_root_def_id_local(owner);
        let mut collector =
            CallCollector { tcx, typeck: tcx.typeck(owner), sites: FxIndexSet::default() };
        collector.visit_body(tcx.hir_body_owned_by(owner));
        calls.entry(root).or_default().extend(collector.sites);
        drops.entry(root).or_default().extend(body_drops(tcx, owner, root));
    }
    let drop_trait = tcx.lang_items().drop_trait().expect("every crate has core's `Drop` trait");
    let methods = tcx.associated_item_def_ids(drop_trait).iter().copied();
    let drop_method = methods
        .into_iter()
        .find(|&method| tcx.item_name(method) == sym::drop)
        .expect("the `Drop` trait has a `drop` method");
    Graph { calls, drops, drop_method }
}

/// The types of the values that the MIR of `owner` drops, written in the generic parameters of
/// `root`, the function that defines it. Drop elaboration has run, so a value that is moved
/// away, returned or passed on has no drop here.
///
/// A call through `FnOnce::call_once` counts as a drop of the value it calls, marked
/// `Dropped::Called`. When that value is a closure of kind `Fn` or `FnMut`, the compiler runs it
/// in a shim that drops its captures after the call, and the shim has no MIR in this crate. A
/// closure of kind `FnOnce` handles its captures in its own body, which may move them out
/// instead, so `instance_callees` skips the marked drop once it knows the value is such a
/// closure. The tuple of arguments that `call_once` takes is passed by value, as to a function
/// of another crate.
///
/// A call to a function of another crate passes what `foreign_passed` says, marked
/// `Dropped::Passed`.
fn body_drops<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: LocalDefId,
    root: LocalDefId,
) -> Vec<(Ty<'tcx>, Dropped)> {
    let body = tcx.optimized_mir(owner.to_def_id());
    let root_parameters = tcx.generics_of(root).count();
    let mut found = Vec::new();
    for block in body.basic_blocks.iter() {
        match &block.terminator().kind {
            TerminatorKind::Drop { place, .. } => {
                found.push((place.ty(body, tcx).ty, Dropped::Value));
            }
            TerminatorKind::Call { func, args, .. } if is_call_once(tcx, func) => {
                let called = args.first().expect("`call_once` takes the value it calls");
                found.push((called.node.ty(body, tcx), Dropped::Called));
                // `call_once` takes its arguments as one tuple, by value, and the callee may drop
                // them, as `drop` does: a by-value argument of a call of another crate.
                let passed = args.get(1).expect("`call_once` takes the tuple of its arguments");
                found.push((passed.node.ty(body, tcx), Dropped::Passed));
            }
            // A function of another crate, or one called through a pointer, which names none.
            TerminatorKind::Call { func, args, destination, .. }
                if !func.const_fn_def().is_some_and(|(callee, _)| callee.is_local()) =>
            {
                let passed: Vec<Ty<'tcx>> = args.iter().map(|arg| arg.node.ty(body, tcx)).collect();
                let result = destination.ty(body, tcx).ty;
                let passed_there = foreign_passed(tcx, func, passed, result);
                found.extend(passed_there.into_iter().map(|value| (value, Dropped::Passed)));
            }
            _ => {}
        }
    }
    let mut dropped = Vec::with_capacity(found.len());
    for (value, called) in found {
        let value = tcx.erase_and_anonymize_regions(value);
        // A closure's body is written in the parameters of the function that defines it.
        // The closure's own parameters only stand for its kind, signature and captures,
        // which its type spells out.
        assert!(
            value.walk().filter_map(GenericArg::as_type).all(|part| match part.kind() {
                TyKind::Param(parameter) => {
                    usize::try_from(parameter.index).is_ok_and(|index| index < root_parameters)
                }
                _ => true,
            }),
            "a dropped value's type uses only the parameters of the function that defines it"
        );
        dropped.push((value, called));
    }
    dropped
}

/// The types of the arguments through which `func`, a function of another crate or a method of
/// a trait of another crate, may drop values, when it is called with arguments of the types
/// `passed` and returns a `result`: every argument, unless the function `keeps_its_value`. What
/// it may drop through each is read once the types are instantiated (`passed_drops`). The lint
/// does not see the function's body, or, for a method that resolves to an impl of this crate,
/// reads it as well, so this over-approximates: a value passed by value counts as dropped
/// whether or not the function returns it too, as `fn checked<T>(x: T) -> Result<T, Invalid>`
/// may drop `x` on its error path.
fn foreign_passed<'tcx>(
    tcx: TyCtxt<'tcx>,
    func: &Operand<'tcx>,
    passed: Vec<Ty<'tcx>>,
    result: Ty<'tcx>,
) -> Vec<Ty<'tcx>> {
    if let Some((callee, _)) = func.const_fn_def()
        && keeps_its_value(tcx, callee)
    {
        // The list of keepers rests on both: a keeper takes one value, and all but `mem::forget`
        // move it into what they return.
        assert_eq!(
            passed.len(),
            1,
            "a function that keeps its value takes it as its only argument"
        );
        assert!(
            tcx.is_diagnostic_item(sym::mem_forget, callee)
                || passed
                    .first()
                    .is_some_and(|&kept| result.walk().any(|part| part.as_type() == Some(kept))),
            "a function that keeps its value, other than `mem::forget`, returns it"
        );
        return Vec::new();
    }
    passed
}

/// The places that a function of another crate may drop through an argument of type `passed`,
/// instantiated, as far as the types say:
///
/// - the argument itself, as `drop(value)` drops it;
/// - the place behind a `&mut` or a `*mut` that the argument is or holds, as `Vec::clear(&mut
///   held)` drops the elements of `held`, and as a struct passed by value may hold a `&mut Vec<T>`
///   that the function clears. That counts every such call, `push` as well as `clear`, so it
///   over-approximates. A `*mut` counts so even behind a shared reference, since a copy of it
///   writes as well;
/// - the `T` of such a place, or of the argument itself, that is a `ManuallyDrop<T>` or a
///   `MaybeUninit<T>`, alone or as the elements of an array or a slice: the `unsafe`
///   `ManuallyDrop::drop` and `MaybeUninit::assume_init_drop` drop it in place, and a function that
///   takes one by value may take the `T` out and drop it;
/// - what an `UnsafeCell` holds, wherever the argument reaches it, through a shared reference or a
///   `*const` too, as `RefCell::borrow_mut(&cell).clear()` drops the elements of the vector in the
///   cell. Behind a shared reference nothing else counts, except the place behind a `*mut`, and
///   behind a `&` a `&mut` gives shared access only.
///
/// What an argument holds, and so reaches, is read as for a dropped value (`held_types`), with
/// references added. A `NonNull<T>` holds a `*const T` in its pattern type (`pointer_holds`), so
/// it reaches what it points to as a `*const T` does, below a `Drop` impl or not. Fails as
/// `held_types` does, and if it reaches `DROPPED_TYPES_MAX` places or more.
fn passed_drops<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    passed: Ty<'tcx>,
) -> Result<Vec<Ty<'tcx>>, DropUnknown> {
    // Every place reached, in the order found, with how. It is also the work list.
    let mut places: FxIndexSet<(Ty<'tcx>, Access)> = FxIndexSet::default();
    let _newly_added = places.insert((passed, Access::Owned));
    let mut dropped = Vec::new();
    for index in 0..DROPPED_TYPES_MAX {
        let Some(&(place, access)) = places.get_index(index) else {
            assert_eq!(dropped.first(), Some(&passed), "the argument itself counts as dropped");
            return Ok(dropped);
        };
        assert!(
            index > 0 || access == Access::Owned,
            "the walk starts at the argument, which is passed by value"
        );
        if access != Access::Shared {
            dropped.push(place);
            if let Some(inner) = left_in_place(tcx, place) {
                let _newly_added = places.insert((inner, access));
            }
        }
        let held = held_types(tcx, typing_env, [place])?;
        places.extend(held.iter().filter_map(|&(part, _)| reached_through(part, access)));
    }
    Err(DropUnknown::TooLarge)
}

/// The place that `part`, a type that a place reached with `access` holds, reaches in turn, and
/// how, or `None` if it reaches none: the place behind a reference, mutably only through a `&mut`
/// in a place not reached through a shared reference; the place behind a raw pointer, mutably
/// through a `*mut` whatever the access, since a copy of the pointer writes as well as the
/// original; and what an `UnsafeCell` holds, mutably whatever the access (`passed_drops`).
fn reached_through(part: Ty<'_>, access: Access) -> Option<(Ty<'_>, Access)> {
    match *part.kind() {
        TyKind::Ref(_, behind, mutability) => {
            let mutable = mutability.is_mut() && access != Access::Shared;
            Some((behind, if mutable { Access::Mutable } else { Access::Shared }))
        }
        TyKind::RawPtr(behind, mutability) => {
            Some((behind, if mutability.is_mut() { Access::Mutable } else { Access::Shared }))
        }
        TyKind::Adt(adt, adt_args) if adt.is_unsafe_cell() => {
            Some((adt_args.type_at(0), Access::Mutable))
        }
        _ => None,
    }
}

/// The `T` of a `place` that is a `ManuallyDrop<T>` or a `MaybeUninit<T>`, or an array or a
/// slice of either, which dropping the place leaves, but which the `unsafe`
/// `ManuallyDrop::drop` and `MaybeUninit::assume_init_drop` drop in place. `None` for any other
/// place.
fn left_in_place<'tcx>(tcx: TyCtxt<'tcx>, place: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let single = match *place.kind() {
        TyKind::Array(element, _) | TyKind::Slice(element) => element,
        _ => place,
    };
    let TyKind::Adt(adt, adt_args) = *single.kind() else {
        return None;
    };
    let is_maybe_uninit = tcx.lang_items().maybe_uninit() == Some(adt.did());
    let inner = (adt.is_manually_drop() || is_maybe_uninit).then(|| adt_args.type_at(0));
    assert_ne!(inner, Some(single), "a `ManuallyDrop` or a `MaybeUninit` cannot hold itself");
    inner
}

/// Whether `callee` is a function of another crate known never to drop the value it takes:
/// `mem::forget`, and `Box::new`, `ManuallyDrop::new` and `MaybeUninit::new`, which move it into
/// what they return. The caller drops that, or passes it on, where the lint sees it. No other
/// function counts, whatever its signature (`foreign_passed`).
fn keeps_its_value(tcx: TyCtxt<'_>, callee: DefId) -> bool {
    if tcx.is_diagnostic_item(sym::mem_forget, callee) {
        return true;
    }
    if tcx.item_name(callee) != sym::new {
        return false;
    }
    let Some(implementation) = tcx.inherent_impl_of_assoc(callee) else {
        return false;
    };
    let self_type = tcx.type_of(implementation).instantiate_identity().skip_norm_wip();
    self_type.ty_adt_def().is_some_and(|adt| {
        adt.is_box() || adt.is_manually_drop() || tcx.lang_items().maybe_uninit() == Some(adt.did())
    })
}

/// Whether `func`, the callee of a MIR call, is `FnOnce::call_once`.
fn is_call_once(tcx: TyCtxt<'_>, func: &Operand<'_>) -> bool {
    // `call_once` is the only method of `FnOnce`.
    func.const_fn_def()
        .is_some_and(|(callee, _)| tcx.lang_items().fn_once_trait() == Some(tcx.parent(callee)))
}

struct CallCollector<'tcx> {
    tcx: TyCtxt<'tcx>,
    typeck: &'tcx TypeckResults<'tcx>,
    sites: FxIndexSet<CallSite<'tcx>>,
}

impl<'tcx> CallCollector<'tcx> {
    /// Adds a call to `Deref::deref` or `DerefMut::deref_mut` for every overloaded deref that
    /// the compiler inserts around `expression`: autoderef of a method receiver or a field
    /// access, and deref coercion. Each step derefs the type that the step before produced.
    fn add_overloaded_derefs(&mut self, expression: &Expr<'tcx>) {
        let adjustments = self.typeck.expr_adjustments(expression);
        let mut source = self.typeck.expr_ty(expression);
        for adjustment in adjustments {
            if let Adjust::Deref(DerefAdjustKind::Overloaded(deref)) = adjustment.kind {
                let method = deref.method_call(self.tcx);
                // These arguments are built here, so they must be complete.
                assert_eq!(
                    self.tcx.generics_of(method).count(),
                    1,
                    "`deref` and `deref_mut` have `Self` as their only generic parameter"
                );
                self.add_call(method, self.tcx.mk_args(&[source.into()]));
            }
            source = adjustment.target;
        }
    }

    /// Adds a call to `function`, which the path `expression` names. Type checking records no
    /// arguments at the paths that the compiler writes for `for` and `?`, but the type of every
    /// path to a function has them.
    fn add_path(&mut self, expression: &'tcx Expr<'tcx>, function: DefId) {
        let TyKind::FnDef(_, args) = *self.typeck.expr_ty(expression).kind() else {
            unreachable!("a path to a function has the type of that function");
        };
        self.add_call(function, self.tcx.instantiate_bound_regions_with_erased(args));
    }

    fn add_call(&mut self, callee: DefId, args: GenericArgsRef<'tcx>) {
        // Resolving a call without all its arguments would crash the compiler.
        assert_eq!(
            args.len(),
            self.tcx.generics_of(callee).count(),
            "a call names an argument for every generic parameter of its callee"
        );
        let _newly_added = self.sites.insert((callee, args));
    }
}

impl<'tcx> Visitor<'tcx> for CallCollector<'tcx> {
    fn visit_expr(&mut self, ex: &'tcx Expr<'tcx>) {
        self.add_overloaded_derefs(ex);
        match ex.kind {
            // A path to a function, called or not: `f(x)`, `T::f(x)`, and `apply(f, x)`.
            ExprKind::Path(ref path) => {
                if let Res::Def(DefKind::Fn | DefKind::AssocFn, def_id) =
                    self.typeck.qpath_res(path, ex.hir_id)
                {
                    self.add_path(ex, def_id);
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
                if let Some(def_id) = self.typeck.type_dependent_def_id(ex.hir_id) {
                    self.add_call(def_id, self.typeck.node_args(ex.hir_id));
                }
            }
            _ => {}
        }
        intravisit::walk_expr(self, ex);
    }

    fn visit_body(&mut self, b: &'tcx Body<'tcx>) {
        intravisit::walk_body(self, b);
    }
}

/// Breadth-first search over the instances that `root` can reach, starting from `root` with its
/// own generic parameters, until one of them is `root` again with any arguments.
fn search<'tcx>(tcx: TyCtxt<'tcx>, graph: &Graph<'tcx>, root: LocalDefId) -> Outcome<'tcx> {
    let own = tcx.erase_and_anonymize_regions(GenericArgs::identity_for_item(tcx, root));
    // Every instance reached so far, in the order reached, which is also the order of depth.
    let mut reached = Reached::default();
    // The start is its own caller, at index 0.
    reached.insert(
        ((root, own), TypingEnv::post_analysis(tcx, root)),
        Reach { caller: 0, depth: 0, through: None },
    );
    // The body returns when `index` is `INSTANCES_PER_ROOT_MAX`, the range's last value.
    let indices = 0..=INSTANCES_PER_ROOT_MAX;
    for index in indices {
        let Some((&(instance, typing_env), &Reach { depth, .. })) = reached.get_index(index) else {
            return Outcome::Acyclic;
        };
        let function = instance.0;
        if index == INSTANCES_PER_ROOT_MAX {
            return Outcome::TooManyInstances(function);
        }
        if depth == CALL_DEPTH_MAX {
            return Outcome::TooDeepCalls(function);
        }
        let mut callees = Callees::default();
        let scope = Scope { tcx, graph, typing_env };
        let known = instance_callees(scope, instance, &mut callees)
            .and_then(|()| foreign_callees(scope, &callees.foreign));
        let called_back = match known {
            Ok(called_back) => called_back,
            Err(unknown) => return unknown.outcome(function),
        };
        let direct = callees.local.into_iter().map(|callee| Called {
            instance: callee,
            typing_env,
            through: None,
        });
        for called in direct.chain(called_back) {
            if called.instance.0 == root {
                return Outcome::Cycle(cycle_path(&reached, index, called));
            }
            let reach = Reach { caller: index, depth: depth + 1, through: called.through };
            reached.entry((called.instance, called.typing_env)).or_insert(reach);
        }
    }
    unreachable!("the search returns at the latest when it reaches the instance bound");
}

/// The instances of this crate that `foreign`, the functions of other crates that an instance
/// calls or whose `Drop` impls it runs, may call back (`callbacks`), in their order.
fn foreign_callees<'tcx>(
    scope: Scope<'_, 'tcx>,
    foreign: &FxIndexSet<CallSite<'tcx>>,
) -> Result<Vec<Called<'tcx>>, CalleesUnknown> {
    let mut found = Vec::new();
    for &(callee, args) in foreign {
        found.extend(callbacks(scope, callee, args)?);
    }
    Ok(found)
}

/// The functions of this crate that `foreign`, a function of another crate, may call when it is
/// called with `args`: every method that an impl of this crate gives to a trait that a bound of
/// `foreign` names, whether or not its body calls it. The lint does not see the body, but a
/// static call there reaches a trait method of a crate that depends on its own only through a
/// bound. Values that the function drops are read elsewhere (`passed_drops`).
/// The bounds are read with the call's arguments, so a method is found by resolving it for the
/// type that the bound is on. The walk follows:
///
/// - the bounds of the function, those of the impl or trait around it included;
/// - the supertraits of a trait, and the bounds on its associated types;
/// - an impl of another crate, whose methods are functions of another crate with bounds of their
///   own: `Vec<Cell>: PartialEq` leads to `Cell: PartialEq`.
///
/// A bound from which no impl of this crate can be reached is not followed
/// (`may_reach_local_impl`). Nor is an `Fn` bound: a closure and a function used as a value count
/// for the function that names them. Fails if the walk reaches more than `INSTANCES_PER_ROOT_MAX`
/// functions and traits.
fn callbacks<'tcx>(
    scope: Scope<'_, 'tcx>,
    foreign: DefId,
    args: GenericArgsRef<'tcx>,
) -> Result<Vec<Called<'tcx>>, CalleesUnknown> {
    assert!(!foreign.is_local(), "the body of a function of this crate is searched instead");
    let Scope { tcx, typing_env, .. } = scope;
    // Every function and trait of another crate reached, in the order found, with its arguments.
    // It is also the work list.
    let mut items: FxIndexSet<CallSite<'tcx>> = FxIndexSet::default();
    let mut found = Vec::new();
    if may_reach_local_impl(args) {
        let _newly_added = items.insert((foreign, args));
    }
    // The body returns when `index` is `INSTANCES_PER_ROOT_MAX`, the range's last value.
    let indices = 0..=INSTANCES_PER_ROOT_MAX;
    for index in indices {
        let Some(&(item, item_args)) = items.get_index(index) else {
            return Ok(found);
        };
        if index == INSTANCES_PER_ROOT_MAX {
            return Err(CalleesUnknown::Callbacks(foreign));
        }
        items.extend(bounds(tcx, typing_env, (item, item_args)));
        if tcx.def_kind(item) != DefKind::Trait {
            continue;
        }
        for (method, method_args) in trait_methods(tcx, typing_env, (item, item_args))? {
            match local_instance(tcx, method, method_args) {
                Some(instance) => found.push(called_back(scope, instance, foreign)),
                None => {
                    let _newly_added = items.insert((method, method_args));
                }
            }
        }
    }
    unreachable!("the walk returns at the latest when it reaches the instance bound");
}

/// The traits that the bounds of `item`, a function or a trait, name when it is instantiated
/// with `args`, each with its own arguments, `Self` first. For a trait these are the trait
/// itself, its supertraits and the bounds on its associated types, and for the `Clone` of a tuple
/// or a closure, which the compiler implements, the `Clone` of each part. Left out are the `Fn`
/// traits, a trait from which no impl of this crate can be reached, and one whose arguments do not
/// normalize, since resolving a method needs normalized arguments.
fn bounds<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    (item, args): CallSite<'tcx>,
) -> Vec<CallSite<'tcx>> {
    let mut clauses = tcx.clauses_of(item).instantiate(tcx, args).clauses;
    if tcx.def_kind(item) == DefKind::Trait {
        let associated = tcx.associated_items(item).in_definition_order();
        let types = associated
            .filter(|of_trait| matches!(of_trait.kind, rustc_middle::ty::AssocKind::Type { .. }));
        for associated_type in types {
            let own = with_own_parameters(tcx, associated_type.def_id, args);
            let bounded = tcx.explicit_item_bounds(associated_type.def_id);
            clauses.extend(bounded.iter_instantiated_copied(tcx, own).map(|bound| bound.unzip().0));
        }
    }
    let mut named: Vec<CallSite<'tcx>> = cloned_parts(tcx, (item, args))
        .into_iter()
        .map(|part| (item, tcx.mk_args(&[part.into()])))
        .filter(|&(_, part_args)| may_reach_local_impl(part_args))
        .collect();
    for clause in clauses {
        // A bound that is no trait, such as `T::Item = f64`, gives the function nothing to call.
        let Some(bound) = clause.skip_norm_wip().as_trait_clause() else {
            continue;
        };
        let bound = tcx.instantiate_bound_regions_with_erased(bound).trait_ref;
        if tcx.is_fn_trait(bound.def_id) {
            continue;
        }
        let normalized =
            solver::normalize(tcx, typing_env, rustc_middle::ty::Unnormalized::new_wip(bound.args));
        named.extend(
            normalized.ok().filter(|&own| may_reach_local_impl(own)).map(|own| (bound.def_id, own)),
        );
    }
    named
}

/// The functions that the methods of a trait resolve to for the trait's arguments `args`, `Self`
/// first, each with its own arguments. A generic method keeps its own parameters, since only the
/// calling function's body says what it passes for them. Left out is a method that resolves to no
/// impl, as for a `Self` that is a generic parameter, and the trait's own default body. That body
/// can call only what the trait's bounds and its own method's `where` clauses name, as
/// `Iterator::max` needs `Self::Item: Ord`. A caller in another crate must meet those clauses, so
/// the caller's own bounds cover them, or they name nothing of this crate. Fails if which impl a
/// method resolves to is not known.
fn trait_methods<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    (item, args): CallSite<'tcx>,
) -> Result<Vec<CallSite<'tcx>>, CalleesUnknown> {
    let mut methods = Vec::new();
    for associated in tcx.associated_items(item).in_definition_order() {
        if !matches!(associated.kind, rustc_middle::ty::AssocKind::Fn { .. }) {
            continue;
        }
        let own = with_own_parameters(tcx, associated.def_id, args);
        match solver::resolve(tcx, typing_env, associated.def_id, own) {
            Resolution::Known(Instance { def: InstanceKind::Item(method), args: resolved })
                if method != associated.def_id =>
            {
                methods.push((method, resolved));
            }
            Resolution::TooDeep => return Err(CalleesUnknown::Unresolved),
            Resolution::Known(_) | Resolution::Generic => {}
        }
    }
    Ok(methods)
}

/// The generic arguments of `associated`, an item of a trait, for the trait's arguments `args`:
/// those, and the item's own parameters as themselves.
fn with_own_parameters<'tcx>(
    tcx: TyCtxt<'tcx>,
    associated: DefId,
    args: GenericArgsRef<'tcx>,
) -> GenericArgsRef<'tcx> {
    let own = args.extend_to(tcx, associated, |parameter, _| tcx.mk_param_from_def(parameter));
    assert!(own.len() >= args.len(), "an item of a trait has the trait's parameters");
    tcx.erase_and_anonymize_regions(own)
}

/// `instance`, which `foreign` may call back. A method with type or const parameters of its own
/// is searched with every parameter abstract, its impl's included, in its own typing environment:
/// what the caller passes for them is not known, and their bounds hold only there.
fn called_back<'tcx>(
    scope: Scope<'_, 'tcx>,
    (function, args): FunctionInstance<'tcx>,
    foreign: DefId,
) -> Called<'tcx> {
    let Scope { tcx, typing_env, .. } = scope;
    let through = Some(foreign);
    if tcx.generics_of(function).own_requires_monomorphization() {
        let own = tcx.erase_and_anonymize_regions(GenericArgs::identity_for_item(tcx, function));
        let typing_env = TypingEnv::post_analysis(tcx, function);
        return Called { instance: (function, own), typing_env, through };
    }
    Called { instance: (function, args), typing_env, through }
}

/// The types of the values that the compiler's own `clone` clones, if `item` is `Clone` and `args`
/// name a tuple or a closure as its `Self`: the elements, or the captures. Empty for any other
/// trait or type. The compiler also clones the parts of an async closure and a coroutine, which are
/// left out because nami bans `async`.
fn cloned_parts<'tcx>(tcx: TyCtxt<'tcx>, (item, args): CallSite<'tcx>) -> Vec<Ty<'tcx>> {
    if tcx.lang_items().clone_trait() != Some(item) {
        return Vec::new();
    }
    assert_eq!(args.len(), 1, "`Clone` has `Self` as its only generic parameter");
    match args.type_at(0).kind() {
        TyKind::Tuple(elements) => elements.to_vec(),
        TyKind::Closure(_, closure_args) => closure_args.as_closure().upvar_tys().to_vec(),
        _ => Vec::new(),
    }
}

/// Whether an impl of this crate may be reached from a bound with the arguments `args`: whether
/// they name, at any depth, a struct, enum or union of this crate, a trait object of a trait of
/// this crate, a function of this crate, or a generic parameter. An impl of this crate for a
/// trait of another crate names one of the first two in the trait's arguments (the orphan rule).
/// The others can lead to one through an associated type: the function's type to what the function
/// returns, as `Cell` in `map(Cell)`, and the parameter to what a `where` clause says of it, as
/// in `S: Iterator<Item = Cell>`.
///
/// A parameter does not count where the arguments name an associated type of itself, as
/// `C::Next::Next`, so that the walk ends for a `trait Chain { type Next: Chain; }`. The rest
/// still does: the closure in `rows.flatten().map(|value| Cell(value))` names `Rows::Item::Item`
/// and `Cell`.
fn may_reach_local_impl(args: GenericArgsRef<'_>) -> bool {
    let parts = || args.iter().flat_map(GenericArg::walk).filter_map(GenericArg::as_type);
    let endless = parts().any(projects_from_itself);
    parts().any(|part| match part.kind() {
        TyKind::Adt(adt, _) => adt.did().is_local(),
        TyKind::Dynamic(bounds, ..) => bounds.principal_def_id().is_some_and(DefId::is_local),
        TyKind::FnDef(function, _) => function.is_local(),
        TyKind::Param(_) => !endless,
        _ => false,
    })
}

/// Whether `part` is an associated type of a type that names the same associated type, as
/// `C::Next::Next`, which no `where` clause resolved.
fn projects_from_itself(part: Ty<'_>) -> bool {
    let TyKind::Alias(_, projection) = part.kind() else {
        return false;
    };
    let within = projection.args.iter().flat_map(GenericArg::walk).filter_map(GenericArg::as_type);
    within.into_iter().any(
        |inner| matches!(inner.kind(), TyKind::Alias(_, other) if other.kind == projection.kind),
    )
}

/// Adds to `callees` the functions that an instance calls, its calls first and the `Drop` impls
/// that its drops run after them. Fails if the drops of a value, or the impl that a call reaches,
/// are not known.
fn instance_callees<'tcx>(
    scope: Scope<'_, 'tcx>,
    (function, args): FunctionInstance<'tcx>,
    callees: &mut Callees<'tcx>,
) -> Result<(), CalleesUnknown> {
    let Scope { tcx, graph, typing_env } = scope;
    for &site in graph.calls.get(&function).into_iter().flatten() {
        if let Some(callee) = resolved_callee(tcx, typing_env, args, site)? {
            callees.add(tcx, callee);
        }
    }
    for &(dropped, how) in graph.drops.get(&function).into_iter().flatten() {
        // Resolving `Drop::drop` needs a normalized type, so a type that does not normalize
        // leaves the drops unknown, and the search fails closed.
        let dropped = EarlyBinder::bind(tcx, dropped).instantiate(tcx, args);
        let instantiated =
            solver::normalize(tcx, typing_env, dropped).map_err(|_| DropUnknown::Unnormalized)?;
        // A closure of kind `FnOnce` called so drops, or moves out, its captures in its own
        // body, which the search reaches through the function that defines it. So does one in
        // a box, which the call moves out and calls. Only a closure of this crate has its body
        // in the graph: one of another crate counts as dropping its captures.
        if how == Dropped::Called
            && let TyKind::Closure(closure, closure_args) = unboxed(tcx, instantiated).kind()
            && closure.is_local()
            && closure_args.as_closure().kind() == ClosureKind::FnOnce
        {
            continue;
        }
        if how == Dropped::Passed {
            for place in passed_drops(tcx, typing_env, instantiated)? {
                drop_callees(scope, place, callees)?;
            }
        } else {
            drop_callees(scope, instantiated, callees)?;
        }
    }
    Ok(())
}

/// What a call through `FnOnce::call_once` on a value of type `called` finally calls: `called`
/// with every `Box` of the global allocator around it peeled off. A `Box<F>` is called by moving
/// the `F` out and calling it. A box with another allocator is left, because the call drops the
/// allocator, and so is one past `BOXES_MAX` boxes. A box left counts as dropped: the search
/// fails closed.
fn unboxed<'tcx>(tcx: TyCtxt<'tcx>, called: Ty<'tcx>) -> Ty<'tcx> {
    let mut inner = called;
    for _ in 0..BOXES_MAX {
        let Some(content) = inner.boxed_ty().filter(|_| inner.is_box_global(tcx)) else {
            return inner;
        };
        inner = content;
    }
    inner
}

/// The function that a call site reaches when the function around it is instantiated with
/// `caller_args`, of any crate, or `None` if it is an intrinsic or a compiler-generated shim other
/// than that of `Clone::clone`, which its declaration stands in for. Fails if the call is of a
/// trait method and which impl it reaches is not known.
fn resolved_callee<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    caller_args: GenericArgsRef<'tcx>,
    (declared, call_args): CallSite<'tcx>,
) -> Result<Option<CallSite<'tcx>>, CalleesUnknown> {
    let call_args = EarlyBinder::bind(tcx, call_args);
    let normalized = solver::normalize(tcx, typing_env, call_args.instantiate(tcx, caller_args));
    let callee = match normalized {
        Ok(args) => match solver::resolve(tcx, typing_env, declared, args) {
            // A function with a body, or a call through `dyn`, which names the trait's method.
            Resolution::Known(Instance {
                def: InstanceKind::Item(callee) | InstanceKind::Virtual(callee, _),
                args,
            }) => Some((callee, args)),
            // The compiler's `clone` of a tuple or a closure, which clones its parts (`bounds`), or
            // a call too generic to name an impl: the trait's own declaration stands in.
            Resolution::Known(Instance {
                def: InstanceKind::Shim(ShimKind::Clone(..)), ..
            })
            | Resolution::Generic => Some((declared, args)),
            // An intrinsic or another compiler-generated shim: no body in this crate.
            Resolution::Known(_) => None,
            Resolution::TooDeep => return Err(CalleesUnknown::Unresolved),
        },
        // Resolving needs normalized arguments, so the declared callee stands in.
        Err(_) => Some((declared, call_args.instantiate(tcx, caller_args).skip_normalization())),
    };
    Ok(callee)
}

/// Adds to `callees` the `Drop::drop` of every type, of any crate, that dropping a value of
/// `dropped` runs. Fails if the value holds more than `DROPPED_TYPES_MAX` types, a type that
/// does not normalize, or a type whose `Drop` impl does not resolve.
fn drop_callees<'tcx>(
    scope: Scope<'_, 'tcx>,
    dropped: Ty<'tcx>,
    callees: &mut Callees<'tcx>,
) -> Result<(), DropUnknown> {
    let Scope { tcx, graph, typing_env } = scope;
    for &(value, _) in &held_types(tcx, typing_env, [dropped])? {
        // Its `drop` is found by resolving `Drop::drop` for the type, as a call to a trait
        // method is resolved. An impl of another crate has no body here, but its bounds say what
        // it may call back.
        let TyKind::Adt(adt, _) = *value.kind() else {
            continue;
        };
        if adt.destructor(tcx).is_none() {
            continue;
        }
        let args = tcx.mk_args(&[value.into()]);
        match solver::resolve(tcx, typing_env, graph.drop_method, args) {
            Resolution::Known(Instance { def: InstanceKind::Item(callee), args }) => {
                callees.add(tcx, (callee, args));
            }
            // A `Drop` impl may not add bounds (E0367), but a caller may write `where
            // Wrapper<U>: Drop`; resolution then picks that bound, not the impl, and the drop
            // is not known, so the search fails closed (`ui/recursion_drop_bound.rs`).
            _ => return Err(DropUnknown::Unnormalized),
        }
    }
    Ok(())
}

/// Every type that dropping values of the types `roots` drops, the roots included, each with
/// whether it is a part of a type of another crate with a `Drop` impl, in the order found.
/// Fails if they hold more than `DROPPED_TYPES_MAX` types, or a type that does not normalize.
///
/// A type with a `Drop` impl may own values that it reaches through a pointer, as `Box<T>`,
/// `Vec<T>` and `Rc<T>` do. Such a type of another crate says so with a `PhantomData<T>` among
/// its fields, directly or in a field's fields, which is what the compiler's drop check reads as
/// well. So below such a `Drop` impl, whose body the lint does not walk, a `PhantomData<T>`
/// holds a `T`. Such an impl may also drop a value that it holds inline but not as itself, in a
/// `ManuallyDrop<T>`, as `array::IntoIter` drops the elements of its `[MaybeUninit<T>; N]`
/// (`MaybeUninit<T>` holds a `ManuallyDrop<T>`), so there a `ManuallyDrop<T>` holds a `T` too
/// (`marker_holds`). The `T` of such a `ManuallyDrop<T>` sits inline in the impl's own storage,
/// which the impl may reach into, so it is walked as below that impl too: a `ManuallyDrop` of a
/// type of another crate that holds a `MaybeUninit<U>` still reaches the `U`. That
/// over-approximates where the impl drops the `T` as a whole. The flag passes on through types
/// of other crates, tuples, arrays and pattern types (such as `NonNull<T>`'s `*const T is !null`)
/// only: a type of this crate and a closure's captures are walked with it off, a known gap. The `T`
/// of a `PhantomData<T>` is taken to be a value behind a pointer that the impl drops as a whole, so
/// it is walked as a value of its own, and a `Vec<ManuallyDrop<U>>` holds no `U`. An impl that
/// reaches into that value instead is a known gap.
///
/// Many such types of `std` own values through a raw pointer or a `NonNull` without a
/// `PhantomData` of them: `vec::Drain` through a `NonNull<Vec<T>>`, the maps' `Drain`s through
/// the `NonNull<T>` of a `Bucket`, and the `mpsc` channels through a `*mut` to the channel. So
/// below such an impl a raw pointer holds what it points to, walked as a value of its own, as a
/// `PhantomData`'s is (`pointer_holds`). `btree_map::IntoIter` reaches into the node it points
/// to, whose keys sit in `MaybeUninit`s: that is the known gap above. `rc::Weak`, `sync::Weak`
/// and `RwLockReadGuard` hold a pointer that they never drop through, and are named so that
/// they hold no `T` (`points_without_owning`).
///
/// A type without a `Drop` impl drops only its fields. A type of this crate cannot make its own
/// `PhantomData<T>` own a `T` without `unsafe` (ADR-0014), so there a `PhantomData<T>` holds
/// nothing. Nor does its `ManuallyDrop<T>`: dropping the value around it does not drop the `T`.
/// The `T` is dropped only by code that reaches it. The walk sees the drop where it happens in a
/// body of this crate: when code assigns through `DerefMut`, or moves the `T` out with
/// `into_inner` or the `unsafe` `take` and drops it there, and where it passes the `T` by value
/// to a function of another crate, as `drop(ManuallyDrop::into_inner(value))` does
/// (`passed_drops`). The `unsafe` `ManuallyDrop::drop(&mut value)`, which drops the `T` inside
/// `core`, is not seen here: `passed_drops` counts that `T` for a call of another crate.
fn held_types<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    roots: impl IntoIterator<Item = Ty<'tcx>>,
) -> Result<FxIndexSet<(Ty<'tcx>, bool)>, DropUnknown> {
    // Every type that the value holds, in the order found, and whether it is still below a `Drop`
    // impl of another crate (`marker_holds`). It is also the work list. A type without drop glue
    // is walked too: it holds no `Drop` impl, except behind the markers and pointers the walk
    // stops at, and asking the compiler about drop glue overflows on a type nested deeper than
    // its limit.
    let mut held: FxIndexSet<(Ty<'tcx>, bool)> =
        roots.into_iter().map(|root| (root, false)).collect();
    // The body returns when `index` is `DROPPED_TYPES_MAX`, the range's last value.
    let indices = 0..=DROPPED_TYPES_MAX;
    for index in indices {
        let Some(&(value, below_drop_impl)) = held.get_index(index) else {
            return Ok(held);
        };
        if index == DROPPED_TYPES_MAX {
            return Err(DropUnknown::TooLarge);
        }
        if let Some(marked) = marker_holds(value, below_drop_impl) {
            held.extend(marked);
            continue;
        }
        if let Some(pointed) = pointer_holds(value, below_drop_impl) {
            held.extend(pointed);
            continue;
        }
        match *value.kind() {
            TyKind::Adt(adt, adt_args) => {
                let has_drop_impl = adt.destructor(tcx).is_some();
                // Only a type of another crate makes its `PhantomData` own a value: a type of this
                // crate would need `unsafe`, which nami bans. Dropping it does not drop the `T` of
                // its `ManuallyDrop` either: only code that reaches that `T` drops it
                // (`held_types`). A `Weak` or a read guard owns nothing through its pointer
                // (`points_without_owning`).
                let owning = !adt.did().is_local()
                    && !points_without_owning(tcx, adt.did())
                    && (below_drop_impl || has_drop_impl);
                for field in adt.all_fields() {
                    let field_type = solver::normalize(tcx, typing_env, field.ty(tcx, adt_args))
                        .map_err(|_| DropUnknown::Unnormalized)?;
                    let _newly_added = held.insert((field_type, owning));
                }
            }
            TyKind::Tuple(elements) => {
                held.extend(elements.iter().map(|element| (element, below_drop_impl)));
            }
            // An array of known length 0, as in the `_align: [T; 0]` idiom, holds no element.
            TyKind::Array(_, length) if length.try_to_target_usize(tcx) == Some(0) => {}
            TyKind::Array(element, _) | TyKind::Slice(element) => {
                let _newly_added = held.insert((element, below_drop_impl));
            }
            TyKind::Closure(_, closure_args) => {
                let captures = closure_args.as_closure().upvar_tys();
                held.extend(captures.iter().map(|capture| (capture, false)));
            }
            _ => {}
        }
    }
    unreachable!("the walk returns at the latest when it reaches the type bound");
}

/// What a `PhantomData<T>` or a `ManuallyDrop<T>` holds for the walk, or `None` if `value` is
/// neither. Neither drops a `T` when it is dropped: a `PhantomData<T>` has none, and a
/// `ManuallyDrop<T>` holds one but leaves it. Both count as holding a `T` below a `Drop` impl of
/// another crate, which may drop one, and as holding nothing elsewhere. `MaybeUninit<T>` holds a
/// `ManuallyDrop<T>`, so it follows.
///
/// The `T` held comes with whether it is still below that impl. A `ManuallyDrop` holds its `T`
/// inline, in the storage of the `Drop` type around it, whose impl may reach into the `T` as into
/// its own fields, so it is. A `PhantomData` is taken to stand for a value behind a pointer that
/// the impl drops as a whole, so it is not (`held_types`).
fn marker_holds(value: Ty<'_>, below_drop_impl: bool) -> Option<Option<(Ty<'_>, bool)>> {
    let TyKind::Adt(adt, adt_args) = *value.kind() else {
        return None;
    };
    let inline = adt.is_manually_drop();
    let is_phantom_or_manually_drop = adt.is_phantom_data() || inline;
    is_phantom_or_manually_drop.then(|| below_drop_impl.then(|| (adt_args.type_at(0), inline)))
}

/// What a raw pointer, or a pattern type such as `NonNull<T>`'s `*const T is !null`, holds for
/// the walk, or `None` if `value` is neither. Below a `Drop` impl of another crate, a raw pointer
/// holds what it points to, walked as a value of its own, as a `PhantomData`'s is: many such
/// impls own values through one (`held_types`). Elsewhere it holds nothing: a type of this crate
/// cannot drop through one without `unsafe`. A pattern type holds what its base type holds.
fn pointer_holds(value: Ty<'_>, below_drop_impl: bool) -> Option<Option<(Ty<'_>, bool)>> {
    match *value.kind() {
        TyKind::RawPtr(pointee, _) => Some(below_drop_impl.then_some((pointee, false))),
        TyKind::Pat(base, _) => Some(Some((base, below_drop_impl))),
        _ => None,
    }
}

/// Whether `adt` is `rc::Weak`, `sync::Weak` or `RwLockReadGuard`, the stable types of `std`
/// with a `Drop` impl and a `NonNull` to a `T` that they never drop: a `Weak` points to the
/// shared allocation and the guard to the lock's data. Their fields hold nothing for the walk,
/// unlike the raw pointers of the other `Drop` types of other crates (`held_types`).
fn points_without_owning(tcx: TyCtxt<'_>, adt: DefId) -> bool {
    [sym::RcWeak, sym::ArcWeak, sym::RwLockReadGuard]
        .into_iter()
        .any(|name| tcx.is_diagnostic_item(name, adt))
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
/// the call that closed the cycle. A self-call gives `[root, root]`.
fn cycle_path<'tcx>(
    reached: &Reached<'tcx>,
    last: usize,
    closing: Called<'tcx>,
) -> Vec<Step<'tcx>> {
    let mut reversed = vec![Step { instance: closing.instance, through: closing.through }];
    let mut index = last;
    // Each step moves to a caller with a smaller index, as asserted, so the walk breaks at index
    // 0 within `last + 1` steps, at most `reached.len()`.
    let steps = 0..reached.len();
    for _ in steps {
        let (&(instance, _), reach) =
            reached.get_index(index).expect("every caller is a reached instance");
        reversed.push(Step { instance, through: reach.through });
        if index == 0 {
            assert_eq!(reach.caller, 0, "the start of the search is its own caller");
            break;
        }
        assert!(reach.caller < index, "an instance is reached after its caller");
        index = reach.caller;
    }
    reversed.reverse();
    let start = reversed[0].instance.0;
    assert_eq!(start, closing.instance.0, "the path starts and ends at the same function");
    reversed
}
