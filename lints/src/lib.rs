//! The dylint library of nami: rules that need the compiler's types and name resolution (ADR-0006).
//!
//! - `nami_float_reduction`: no naive float sums outside test code (ADR-0005).
//! - `nami_recursion`: no function may reach itself through calls (ADR-0006).
//! - `nami_same_type_params`: no two adjacent parameters of the same scalar type, newtype or struct
//!   of scalars (`TIGER_STYLE.md`, Naming).
//! - `nami_unbounded_for`: no `for` over an iterator that never ends (`TIGER_STYLE.md`, Put a limit
//!   on everything).
//! - `nami_underscore_must_use`: no `#[must_use]` value bound to an `_name` and dropped
//!   (`TIGER_STYLE.md`, Errors).
//! - `nami_usize_alias`: no `usize` in a public signature, a public constant or static, or a field
//!   outside `base::index`, after aliases are resolved (ADR-0002).
//!
//! What every lint misses: the repository's own tools, which the gate does not lint
//! (ADR-20261223-0701), and code that the gate does not compile. A gate's dylint step builds every
//! member under `crates/` and `apps/` for the host it runs on and with no feature: `cargo_package`
//! passes rustc none. So its lints never see an item under a `cfg` that this build does not set.
//! The gate runs on Linux only, so an item under `#[cfg(target_os = "macos")]`, or for any other
//! target, is never seen.
//! Tidy's `cargo-feature` refuses features, since no gate builds any.
//!
//! This crate is tooling. It walks compiler data structures with the compiler's own (recursive)
//! visitors; the no-recursion rule it enforces applies to nami's crates.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_attr_ir;
extern crate rustc_data_structures;
extern crate rustc_hir;
extern crate rustc_infer;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;
extern crate rustc_structures;
extern crate rustc_trait_selection;

mod float_reduction;
mod recursion;
mod same_type_params;
mod solver;
mod unbounded_for;
mod underscore_must_use;
mod usize_alias;

use rustc_hir::Expr;
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_session::Session;

dylint_linting::dylint_library!();

dylint_linting::declare_lint! {
    /// ### What it does
    ///
    /// Reports `sum` and `product` with a float result, also inside `Option` or `Result`, and
    /// `fold`, `rfold`, `try_fold`, `try_rfold` and `reduce` with a float accumulator whose
    /// function adds to or subtracts from it: a path to `Add::add` or `Sub::sub` such as
    /// `f64::add`, or a closure in which the accumulator is an operand of `+`, `-`, `+=`, `-=`,
    /// `add`, `sub`, `add_assign`, `sub_assign`, or the addend of a `mul_add`. An argmin or
    /// argmax closure, which only compares differences with the accumulator and returns its
    /// parameters unchanged, is exempt; an addition never is. Test code is exempt. A sum
    /// written as a `for` loop is not seen, and is for review.
    ///
    /// ### Why is this bad?
    ///
    /// A naive sum adds in sequence. That is deterministic but slow, and the usual way to make
    /// it fast, letting the compiler reorder the additions, changes the result bits. nami's
    /// sums go through `kernels::reduce::sum_fixed`, which fixes a fast order in code,
    /// through `sum_compensated` where small terms matter, or through `kernels::exact_sum` for
    /// conservation totals (ADR-0005, ADR-0039).
    pub NAMI_FLOAT_REDUCTION,
    Deny,
    "naive float sum (ADR-0005)"
}

dylint_linting::declare_lint_pass!(NamiFloatReduction => [NAMI_FLOAT_REDUCTION]);

impl<'tcx> LateLintPass<'tcx> for NamiFloatReduction {
    fn check_expr(&mut self, context: &LateContext<'tcx>, expression: &'tcx Expr<'tcx>) {
        float_reduction::check_expr(context, NAMI_FLOAT_REDUCTION, expression);
    }
}

dylint_linting::declare_lint! {
    /// ### What it does
    ///
    /// Reports functions that call themselves, directly or through other functions, including
    /// through closures, through trait methods resolved to a concrete impl, through generic
    /// functions that call back into a trait impl, through functions passed as values, through
    /// overloaded operators and derefs, and through the `Drop` impls that dropping a value runs.
    /// It also reports a struct or enum that holds itself, such as
    /// `struct Node(Option<Box<Node>>)`, whose compiler-generated drop glue recurses, unless a
    /// line of the type's doc names the integer constant that caps how deep its values nest:
    /// ``/// Nesting depth capped by `DEPTH_MAX`.`` (ADR-20261202-0649). Such a line that names
    /// no integer `const` of the type's module, or that sits on a type that does not hold
    /// itself, is reported. The exemption applies only where the lint's walk of the type finishes:
    /// a type whose fields hold too many types, or whose fields hold a type that does not
    /// normalize, is reported whatever its doc says. It misses, among others, types that hold
    /// themselves only through an associated type or a `dyn Trait`, calls through `dyn Trait`
    /// into impls, calls through stored function pointers, and some drops inside functions of
    /// other crates, which it reads only from what a call passes by value or behind a `&mut`
    /// (`drop(value)` and `Vec::clear` are seen); the module doc of `lints/src/recursion.rs` lists
    /// every known gap. Drops are read from optimized MIR, so its verdict holds for the dev profile
    /// that `--config=dylint` uses: the MIR inliner (opt-level 2 or more) puts the bodies of some
    /// functions of other crates into the MIR, and their drops are read from there.
    ///
    /// ### Why is this bad?
    ///
    /// Recursion makes stack depth depend on the input, so some executions that should be
    /// bounded are not (TigerStyle, NASA Power of Ten). Use a loop over a bounded range with an
    /// explicit work list instead.
    pub NAMI_RECURSION,
    Deny,
    "function that can call itself (ADR-0006)"
}

dylint_linting::declare_lint_pass!(NamiRecursion => [NAMI_RECURSION]);

impl<'tcx> LateLintPass<'tcx> for NamiRecursion {
    fn check_crate_post(&mut self, context: &LateContext<'tcx>) {
        recursion::check_crate(context, NAMI_RECURSION);
    }
}

dylint_linting::declare_lint! {
    /// ### What it does
    ///
    /// Reports two neighbouring parameters of a function, `self` included, that have the same
    /// type when that type is a scalar (`f32`, `f64`, an integer type, `bool`), a newtype (a
    /// struct with exactly one field, such as `CellIndex`) or a struct of scalars (a struct with
    /// two or more fields that are all scalars, such as `Range<u32>`). Free functions,
    /// inherent methods and the methods of a trait's definition are checked; the methods of a
    /// trait's `impl` keep the trait's signature and are not. Lifetimes are erased before the
    /// types are compared. A function with exactly one such pair opts out if it is symmetric,
    /// with a `# Symmetric` section in its doc comment that says, in at least one line, why
    /// swapping the arguments gives the same result; with two or more pairs, every pair is
    /// reported. The lint checks only that the section holds a non-blank line; review judges
    /// the reason. Not seen, and for review: references, slices (`&[f64]`), arrays, tuples,
    /// enums, `char`, structs with no field, structs of two or more fields of which one is not
    /// a scalar (such as `Range<CellIndex>`), generics, parameters that are not neighbours,
    /// closures, and pairs whose types a macro from another crate writes.
    ///
    /// ### Why is this bad?
    ///
    /// A caller can swap two such arguments and the compiler says nothing. Give them distinct
    /// types, or pass one struct whose fields name them at the call site: the same struct
    /// passed twice can be swapped just the same (`TIGER_STYLE.md`, Naming, "Make arguments
    /// impossible to mix up").
    pub NAMI_SAME_TYPE_PARAMS,
    Deny,
    "adjacent parameters of the same type, which a caller can swap (TIGER_STYLE.md, Naming)"
}

dylint_linting::declare_lint_pass!(NamiSameTypeParams => [NAMI_SAME_TYPE_PARAMS]);

impl<'tcx> LateLintPass<'tcx> for NamiSameTypeParams {
    fn check_item(&mut self, context: &LateContext<'tcx>, item: &'tcx rustc_hir::Item<'tcx>) {
        same_type_params::check_item(context, NAMI_SAME_TYPE_PARAMS, item);
    }

    fn check_impl_item(
        &mut self,
        context: &LateContext<'tcx>,
        item: &'tcx rustc_hir::ImplItem<'tcx>,
    ) {
        same_type_params::check_impl_item(context, NAMI_SAME_TYPE_PARAMS, item);
    }

    fn check_trait_item(
        &mut self,
        context: &LateContext<'tcx>,
        item: &'tcx rustc_hir::TraitItem<'tcx>,
    ) {
        same_type_params::check_trait_item(context, NAMI_SAME_TYPE_PARAMS, item);
    }
}

dylint_linting::declare_lint! {
    /// ### What it does
    ///
    /// Reports a `for` loop whose iterator, by its type, never ends: it starts from `start..`,
    /// `repeat`, `repeat_with`, `from_fn`, `successors` or `cycle`, and no `take` and no `zip`
    /// with a bounded side follows. The type is read through any other adaptor of
    /// `core::iter`, `&mut` and `Box`, with every `impl Trait` revealed, so an iterator bound to
    /// a variable, held in a field or returned by a function, also as `impl IntoIterator`, is
    /// seen. A type of more than 256 types in all, and one that cannot be normalized, are
    /// reported too. A `scan` state is not walked. Not seen, and for review: a generic or `dyn`
    /// iterator, a custom iterator that never ends, a struct that wraps an endless iterator, an
    /// endless iterator that is an item (`once(repeat(1)).flatten()`), and consuming methods
    /// other than `for` (`for_each`, `count`).
    ///
    /// ### Why is this bad?
    ///
    /// A loop without a fixed upper bound can run forever on bad input. Every loop names its
    /// limit, and asserts after the loop that it ended for the expected reason (`TIGER_STYLE.md`,
    /// Put a limit on everything).
    pub NAMI_UNBOUNDED_FOR,
    Deny,
    "`for` over an iterator that never ends (TIGER_STYLE.md, Put a limit on everything)"
}

dylint_linting::declare_lint_pass!(NamiUnboundedFor => [NAMI_UNBOUNDED_FOR]);

impl<'tcx> LateLintPass<'tcx> for NamiUnboundedFor {
    fn check_expr(&mut self, context: &LateContext<'tcx>, expression: &'tcx Expr<'tcx>) {
        unbounded_for::check_expr(context, NAMI_UNBOUNDED_FOR, expression);
    }
}

dylint_linting::declare_lint! {
    /// ### What it does
    ///
    /// Reports a `let` whose pattern is a single binding named with a leading underscore
    /// (`_written`, `mut _result`) and whose initialiser is a value of a `#[must_use]` type,
    /// such as a `Result` or a tuple holding one, or the result of a `#[must_use]` function or
    /// method, also in a `let` that a macro writes. Test code is not exempt. Not seen: a
    /// pattern of several bindings (`let (_a, _b) = ...`), a borrow of a temporary
    /// (`let _borrowed = &fallible();`), a binding outside a `let`, such as a match arm
    /// `Err(_error) => {}`, a value handed to `drop` (`let result = fallible();
    /// drop(result);`, `drop(fallible())`), and a read that discards the value
    /// (`if fallible().is_ok() {}`); no check reports these.
    ///
    /// ### Why is this bad?
    ///
    /// A leading underscore marks a binding as unused, so the value goes unread, as with
    /// `let _ = ...`, which clippy reports, and an error goes unhandled (`TIGER_STYLE.md`,
    /// Errors). Give it a plain name and handle it: propagate it with `?`, `match` on it, or
    /// return it. A later read of the `_name` is not this lint's concern: clippy's
    /// `used_underscore_binding` reports it, a pedantic lint that `Cargo.toml` sets to `warn`
    /// and the gate denies with `-D warnings`.
    pub NAMI_UNDERSCORE_MUST_USE,
    Deny,
    "`#[must_use]` value bound to an `_name` and dropped (TIGER_STYLE.md, Errors)"
}

dylint_linting::declare_lint_pass!(NamiUnderscoreMustUse => [NAMI_UNDERSCORE_MUST_USE]);

impl<'tcx> LateLintPass<'tcx> for NamiUnderscoreMustUse {
    fn check_local(&mut self, context: &LateContext<'tcx>, local: &'tcx rustc_hir::LetStmt<'tcx>) {
        underscore_must_use::check_local(context, NAMI_UNDERSCORE_MUST_USE, local);
    }
}

dylint_linting::declare_lint! {
    /// ### What it does
    ///
    /// Reports a parameter or return type of a function declared visible outside its own module,
    /// the type of a constant or static declared visible so, associated constants included, the
    /// type of any field of a struct, enum variant or union, and any associated type that a
    /// trait's `impl` sets, such as the `Item` of an `Iterator`, if it is or holds `usize` once
    /// aliases and associated types are resolved, such as `Idx` after `type Idx = usize;` or
    /// `&[Idx]`. A method or constant of a trait's definition is as visible as its trait. The
    /// module `base::index` is exempt, and so are the methods and constants of a trait's `impl`,
    /// whose types the trait dictates but for those that the `impl` chooses, and `Index::Output`,
    /// whose element is reported at the field that stores it. An array length and a const generic
    /// are `usize` by the language, and are not reported.
    ///
    /// Locals are out of scope, whether their type is written or inferred: `values.len()`, the
    /// position from `enumerate` and the bounds of a slice are `usize`, and must stay usable. Not
    /// seen either: a private function (tidy's `usize` reports one that names `usize`), a private
    /// constant or static, a type that an `impl` puts in for a trait's type parameter, the return
    /// type of an `async fn`, a function or static in an `extern` block, a closure, a bound such as
    /// `F: Fn(Idx)` or `impl Iterator<Item = Idx>`, and a `usize` inside a type that shows none in
    /// its arguments, such as a struct of another crate.
    ///
    /// ### Why is this bad?
    ///
    /// Indices and counts are `u32` newtypes, so that the compiler refuses a cell index where a
    /// face index belongs, and only `base::index` converts them (ADR-0002). An alias of `usize`
    /// looks like such a type and is none.
    pub NAMI_USIZE_ALIAS,
    Deny,
    "`usize` in a public signature, constant, static or any field, aliases resolved (ADR-0002)"
}

dylint_linting::declare_lint_pass!(NamiUsizeAlias => [NAMI_USIZE_ALIAS]);

impl<'tcx> LateLintPass<'tcx> for NamiUsizeAlias {
    fn check_item(&mut self, context: &LateContext<'tcx>, item: &'tcx rustc_hir::Item<'tcx>) {
        usize_alias::check_item(context, NAMI_USIZE_ALIAS, item);
    }

    fn check_impl_item(
        &mut self,
        context: &LateContext<'tcx>,
        item: &'tcx rustc_hir::ImplItem<'tcx>,
    ) {
        usize_alias::check_impl_item(context, NAMI_USIZE_ALIAS, item);
    }

    fn check_trait_item(
        &mut self,
        context: &LateContext<'tcx>,
        item: &'tcx rustc_hir::TraitItem<'tcx>,
    ) {
        usize_alias::check_trait_item(context, NAMI_USIZE_ALIAS, item);
    }

    fn check_field_def(
        &mut self,
        context: &LateContext<'tcx>,
        field: &'tcx rustc_hir::FieldDef<'tcx>,
    ) {
        usize_alias::check_field(context, NAMI_USIZE_ALIAS, field);
    }
}

/// Registers the lints. dylint calls this once per compiler session.
///
/// dylint finds this function by its symbol name, so the name must not be mangled, and no other
/// symbol in the library has it. dylint's `declare_late_lint!` writes this function, attribute
/// included, for a library of a single lint; this library, with several, writes it itself. No lint
/// reads a configuration, so the session is not read and `dylint_linting::init_config` is not
/// called: a lint that reads one through `dylint_linting::config` gets an error until it is.
///
/// Each lint has its own `register_lints` call, followed by its pass, sorted by name like the
/// lints' blocks above. So a new lint adds its lines at its own
/// place in each list, and two pull requests that add lints whose names sort into different
/// places edit different lines. Two names that sort between the same neighbours still insert at
/// the same place, and the second pull request resolves that conflict by hand.
#[unsafe(no_mangle)]
pub fn register_lints(_session: &Session, lint_store: &mut LintStore) {
    lint_store.register_lints(&[NAMI_FLOAT_REDUCTION]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiFloatReduction)));
    lint_store.register_lints(&[NAMI_RECURSION]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiRecursion)));
    lint_store.register_lints(&[NAMI_SAME_TYPE_PARAMS]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiSameTypeParams)));
    lint_store.register_lints(&[NAMI_UNBOUNDED_FOR]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiUnboundedFor)));
    lint_store.register_lints(&[NAMI_UNDERSCORE_MUST_USE]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiUnderscoreMustUse)));
    lint_store.register_lints(&[NAMI_USIZE_ALIAS]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiUsizeAlias)));
}

// Goal: each lint fires exactly on the cases in `ui/`, compared against the expected output in
// `ui/*.stderr`, and stays silent on the false-positive cases there. The cases are compiled in
// edition 2024, nami's edition, which the ratchet compiles them in too. `ui_test` passes no
// edition for a directory of cases, so without the flag they would be edition 2015 code, where a
// closure captures whole variables, not the fields it uses.
//
// Goal, too: `nami_float_reduction` exempts an integration test, a test harness whose root file
// lies in the `tests/` directory of its package, and nothing else there. The cases in
// `PACKAGE_CASES` are compiled again as the files of a scratch package's `tests/` directory, with
// that package's root as `CARGO_MANIFEST_DIR` (their `rustc-env` line): the harness reports
// nothing, since its expected output is not copied, and the crate that is no harness reports what
// it reports in `ui/`. Like `ui/`, the package is named relative to the working directory, the
// package root, so that the cases can name it as `{{cwd}}/{{src-base}}`. The package is removed
// whether its run passes or panics, and the panic then goes on.
//
// Both case directories run in this one test, `ui/` first: dylint_testing runs one directory at a
// time under a global mutex, which a failed run poisons, so a second test would fail with it.
#[test]
fn ui_cases() {
    dylint_testing::ui::Test::src_base(env!("CARGO_PKG_NAME"), "ui")
        .rustc_flags(["--edition=2024"])
        .run();
    let package = std::path::PathBuf::from(format!("target/ui-package-{}", std::process::id()));
    let run = std::panic::catch_unwind(|| {
        let tests = package.join("tests");
        std::fs::create_dir_all(&tests).expect("the scratch package's tests directory");
        for file in PACKAGE_CASES {
            let case = std::path::Path::new("ui").join(file);
            let copied = std::fs::copy(case, tests.join(file)).expect("a case in the package");
            assert!(copied > 0, "{file} is not empty");
        }
        dylint_testing::ui::Test::src_base(env!("CARGO_PKG_NAME"), &package)
            .rustc_flags(["--edition=2024"])
            .run();
    });
    if package.exists() {
        std::fs::remove_dir_all(&package).expect("the scratch package removed");
    }
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}

// Goal: the lints' nightly has `str::trim_prefix` stable, which `gpui_macros` calls, so that it
// can build the gpui apps and the lints run on them. On a nightly where the method is unstable,
// this does not compile.
#[test]
fn the_nightly_has_str_trim_prefix() {
    assert_eq!("gpui_macros".trim_prefix("gpui_"), "macros", "the prefix is removed");
    assert_eq!("macros".trim_prefix("gpui_"), "macros", "a string without the prefix is kept");
}

/// The cases of `ui/` that the `ui_cases` test compiles again in a package's `tests/`
/// directory, with the expected output of the one that is still reported there.
#[cfg(test)]
const PACKAGE_CASES: [&str; 3] = [
    "float_reduction_package_harness.rs",
    "float_reduction_package_library.rs",
    "float_reduction_package_library.stderr",
];
