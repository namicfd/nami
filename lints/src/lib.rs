//! The dylint library of nami: rules that need the compiler's types and name resolution (ADR-0006).
//!
//! - `nami_constant_eq`: no hand-written comparison whose result cannot depend on what it compares
//!   (ADR-0033).
//! - `nami_float_reduction`: no naive float sums outside test code (ADR-0005).
//! - `nami_generated_indirection`: no `dyn` or function pointer type that a macro writes
//!   (ADR-20261204-1111).
//! - `nami_recursion`: no function may reach itself through calls (ADR-0006).
//! - `nami_same_type_params`: no two adjacent parameters of the same scalar type, newtype or struct
//!   of scalars (TIGER_STYLE.md, Naming).
//! - `nami_test_gate_in_body`: no `test` predicate inside a function body or a `const` or `static`
//!   that is not test code (ADR-0033).
//! - `nami_unbounded_for`: no `for` over an iterator that never ends (TIGER_STYLE.md, Put a limit
//!   on everything).
//! - `nami_underscore_must_use`: no `#[must_use]` value bound to an `_name` and dropped
//!   (TIGER_STYLE.md, Errors).
//!
//! What every lint misses: code that the gate does not compile. A gate's dylint step builds every
//! workspace member but `taskui`, which the lints' nightly cannot build, for the host it runs on
//! and with no feature but, on the cargo path, a crate's default ones. So its lints never see
//! `taskui`, nor an item under a `cfg` that this build does not set. An item under
//! `#[cfg(target_os = "macos")]` is not seen by the Linux gate of a pull request, only by the
//! macOS gate after merge, and an item for a target that no gate builds is never seen. Tidy's
//! `cargo-feature` refuses features, since no gate builds every feature.
//!
//! This crate is tooling. It walks compiler data structures with the compiler's own (recursive)
//! visitors; the no-recursion rule it enforces applies to nami's crates.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_ast;
extern crate rustc_data_structures;
extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

mod constant_eq;
mod float_reduction;
mod generated_indirection;
mod recursion;
mod same_type_params;
mod test_gate_in_body;
mod unbounded_for;
mod underscore_must_use;

use rustc_hir::Expr;
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_session::Session;

dylint_linting::dylint_library!();

dylint_linting::declare_lint! {
    /// ### What it does
    ///
    /// Reports a method of a hand-written `impl` of `PartialEq`, `PartialOrd` or `Ord` whose
    /// body reads none of its parameters, `self` included, such as
    /// `fn eq(&self, other: &Self) -> bool { true }`; whose operands have one type and whose
    /// body leaves one of them unread, as in the typo `self.0 == self.0`; or whose every way
    /// out, the tail and each `return`, is the same constant, as in `{ let _ = other; true }`.
    /// An `impl` that a derive writes is not reported; one that a `macro_rules!` of the crate
    /// writes is. Not seen, and for review: a body that reads both operands and still returns a
    /// constant in another form (`{ self.ready || true }`), one that reads one operand of two of
    /// different types, and comparisons outside these traits.
    ///
    /// ### Why is this bad?
    ///
    /// The comparison gives the same answer for every pair of values, or, when it leaves one
    /// operand unread, breaks the trait's symmetry or antisymmetry. Either way a test that
    /// compares the values, such as `assert_eq!`, proves nothing (ADR-0033). Compare the
    /// fields, or derive the trait.
    pub NAMI_CONSTANT_EQ,
    Deny,
    "comparison `impl` whose result cannot depend on what it compares (ADR-0033)"
}

dylint_linting::declare_lint_pass!(NamiConstantEq => [NAMI_CONSTANT_EQ]);

impl<'tcx> LateLintPass<'tcx> for NamiConstantEq {
    fn check_impl_item(
        &mut self,
        context: &LateContext<'tcx>,
        item: &'tcx rustc_hir::ImplItem<'tcx>,
    ) {
        constant_eq::check_impl_item(context, NAMI_CONSTANT_EQ, item);
    }
}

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
    /// sums go through `kernels::reduce::sum_fixed`, which fixes a fast order in code, or
    /// through `sum_compensated` for conservation totals (ADR-0005).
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
    /// Reports a `dyn` type or a function pointer type (`fn(u32) -> u32`) that a macro's
    /// expansion writes into the crate: a derive, an attribute macro, a `macro_rules!` or another
    /// crate's macro. The report points at the outermost macro call written in the crate's
    /// source, and names the innermost macro, the one that wrote the type. A type written in the
    /// crate's own source, also as a macro's argument, is not reported: tidy's
    /// `kernel-indirection` reads it. Exempt: the crates `xtask` and `agent_token`, items under
    /// `#[cfg(test)]`, and what core's and std's built-in derives and `format_args!` write,
    /// such as the `&[&dyn Debug]` of `#[derive(Debug)]`. Not seen: a type that a compiler
    /// desugaring writes rather than a macro, a type that a proc macro writes with the spans of
    /// its input, and a function pointer that inference alone introduces.
    ///
    /// ### Why is this bad?
    ///
    /// A call through `dyn Trait` or a stored function pointer can close a cycle that
    /// `nami_recursion` does not see, so such types are banned outside `xtask/`
    /// (ADR-20261204-1111), and a macro that writes one gets past the ban on the source. Make
    /// the call resolve statically, through a generic parameter (`impl Fn`, `F: Fn`) or an enum.
    pub NAMI_GENERATED_INDIRECTION,
    Deny,
    "`dyn` or function pointer type written by a macro (ADR-20261204-1111)"
}

dylint_linting::declare_lint_pass!(NamiGeneratedIndirection => [NAMI_GENERATED_INDIRECTION]);

impl<'tcx> LateLintPass<'tcx> for NamiGeneratedIndirection {
    fn check_ty(
        &mut self,
        context: &LateContext<'tcx>,
        written_type: &'tcx rustc_hir::Ty<'tcx, rustc_hir::AmbigArg>,
    ) {
        generated_indirection::check_ty(context, NAMI_GENERATED_INDIRECTION, written_type);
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
    /// that `just dylint` uses: the MIR inliner (opt-level 2 or more) puts the bodies of some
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
    /// passed twice can be swapped just the same (TIGER_STYLE.md, Naming, "Make arguments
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
    /// Reports, inside a function body or a `const`'s or `static`'s initialiser that is not
    /// test code, an attribute `cfg` whose
    /// predicate names `test` (`#[cfg(test)]`, `#[cfg(not(test))]`) on a statement, an
    /// expression, an item, a match arm or a field; a `cfg_attr` that names `test` and applies
    /// a `cfg` (`#[cfg_attr(test, cfg(any()))]`); and a call `cfg!(..)` whose predicate names
    /// `test`. A `cfg!` or a `#[cfg(..)]` that names `test` inside the tokens of another
    /// macro's call (`assert!(!cfg!(test))`) is reported too. Test code is a `#[test]` function,
    /// and anything under a `cfg` whose predicate implies `test` (`test`, `all(test, unix)`),
    /// but not under one that also builds outside tests (`any(test, unix)`). It reads the code
    /// before macro expansion, where `cfg` has removed nothing yet. Not seen, and for review: a
    /// `test` predicate outside such a body or on a parameter, a `cfg_attr` that applies no
    /// `cfg`, or that applies one inside another macro's tokens, a `cfg!` that a `macro_rules!`
    /// body writes, and code that a macro expands to. A `cfg` predicate too large to read is
    /// reported as such wherever it is, and a macro call or a `cfg_attr` too large to read
    /// where the lint reads it.
    /// A module in a file of its own below an inline test module is linted as code that ships.
    ///
    /// ### Why is this bad?
    ///
    /// Code that behaves differently under test lets a test pass on code that does not ship
    /// (ADR-0033). Move what differs into a parameter that the test passes, or into test code.
    pub NAMI_TEST_GATE_IN_BODY,
    Deny,
    "`test` predicate inside a function or a `const` or `static` that is not test code \
     (ADR-0033)"
}

/// The pass of `nami_test_gate_in_body`, with the scopes that the walk is inside.
#[derive(Default)]
struct NamiTestGateInBody {
    /// The bodies (function bodies, `const` and `static` initialisers) and test code that the
    /// walk is inside.
    scopes: test_gate_in_body::Scopes,
}

impl rustc_lint::LintPass for NamiTestGateInBody {
    // #[gamma::skip(reason = "neither rustc nor dylint reads a lint pass's name")]
    fn name(&self) -> &'static str {
        "NamiTestGateInBody"
    }

    fn get_lints(&self) -> rustc_lint::LintVec {
        vec![NAMI_TEST_GATE_IN_BODY]
    }
}

impl rustc_lint::EarlyLintPass for NamiTestGateInBody {
    fn check_attributes(
        &mut self,
        context: &rustc_lint::EarlyContext<'_>,
        attributes: &[rustc_ast::Attribute],
    ) {
        self.scopes.enter_attributes(context, NAMI_TEST_GATE_IN_BODY, attributes);
    }

    fn check_attributes_post(
        &mut self,
        _context: &rustc_lint::EarlyContext<'_>,
        _attributes: &[rustc_ast::Attribute],
    ) {
        self.scopes.leave_attributes();
    }

    fn check_attribute(
        &mut self,
        context: &rustc_lint::EarlyContext<'_>,
        attribute: &rustc_ast::Attribute,
    ) {
        self.scopes.check_attribute(context, NAMI_TEST_GATE_IN_BODY, attribute);
    }

    fn check_item(&mut self, _context: &rustc_lint::EarlyContext<'_>, item: &rustc_ast::Item) {
        self.scopes.enter_item(item);
    }

    fn check_item_post(&mut self, _context: &rustc_lint::EarlyContext<'_>, item: &rustc_ast::Item) {
        self.scopes.leave_item(item);
    }

    fn check_impl_item(
        &mut self,
        _context: &rustc_lint::EarlyContext<'_>,
        item: &rustc_ast::AssocItem,
    ) {
        self.scopes.enter_associated(item);
    }

    fn check_impl_item_post(
        &mut self,
        _context: &rustc_lint::EarlyContext<'_>,
        item: &rustc_ast::AssocItem,
    ) {
        self.scopes.leave_associated(item);
    }

    fn check_trait_item(
        &mut self,
        _context: &rustc_lint::EarlyContext<'_>,
        item: &rustc_ast::AssocItem,
    ) {
        self.scopes.enter_associated(item);
    }

    fn check_trait_item_post(
        &mut self,
        _context: &rustc_lint::EarlyContext<'_>,
        item: &rustc_ast::AssocItem,
    ) {
        self.scopes.leave_associated(item);
    }

    fn check_mac(&mut self, context: &rustc_lint::EarlyContext<'_>, call: &rustc_ast::MacCall) {
        self.scopes.check_macro_call(context, NAMI_TEST_GATE_IN_BODY, call);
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
    /// limit, and asserts after the loop that it ended for the expected reason (TIGER_STYLE.md,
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
    /// `let _ = ...`, which clippy reports, and an error goes unhandled (TIGER_STYLE.md,
    /// Errors). Give it a plain name and handle it: propagate it with `?`, `match` on it, or
    /// return it. A later read of the `_name` is not this lint's concern: clippy's
    /// `used_underscore_binding` reports it, a pedantic lint that `Cargo.toml` sets to `warn`
    /// and `just clippy` denies with `-D warnings`.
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

/// Registers the lints. dylint calls this once per compiler session.
///
/// dylint finds this function by its symbol name, so the name must not be mangled, and no other
/// symbol in the library has it. dylint's `declare_late_lint!` writes this function, attribute
/// included, for a library of a single lint; this library, with several, writes it itself. No lint
/// reads a configuration, so the session is not read and `dylint_linting::init_config` is not
/// called: a lint that reads one through `dylint_linting::config` gets an error until it is.
///
/// Each lint has its own `register_lints` call, followed by its pass, sorted by name like the
/// lints' blocks above (tidy's `lint-library-order`). So a new lint adds its lines at its own
/// place in each list, and two pull requests that add lints whose names sort into different
/// places edit different lines. Two names that sort between the same neighbours still insert at
/// the same place, and the second pull request resolves that conflict by hand.
#[unsafe(no_mangle)]
pub fn register_lints(_session: &Session, lint_store: &mut LintStore) {
    lint_store.register_lints(&[NAMI_CONSTANT_EQ]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiConstantEq)));
    lint_store.register_lints(&[NAMI_FLOAT_REDUCTION]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiFloatReduction)));
    lint_store.register_lints(&[NAMI_GENERATED_INDIRECTION]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiGeneratedIndirection)));
    lint_store.register_lints(&[NAMI_RECURSION]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiRecursion)));
    lint_store.register_lints(&[NAMI_SAME_TYPE_PARAMS]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiSameTypeParams)));
    lint_store.register_lints(&[NAMI_TEST_GATE_IN_BODY]);
    lint_store
        .register_pre_expansion_lint_pass(Box::new(|| Box::new(NamiTestGateInBody::default())));
    lint_store.register_lints(&[NAMI_UNBOUNDED_FOR]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiUnboundedFor)));
    lint_store.register_lints(&[NAMI_UNDERSCORE_MUST_USE]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiUnderscoreMustUse)));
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

/// The cases of `ui/` that the `ui_cases` test compiles again in a package's `tests/`
/// directory, with the expected output of the one that is still reported there.
#[cfg(test)]
const PACKAGE_CASES: [&str; 3] = [
    "float_reduction_package_harness.rs",
    "float_reduction_package_library.rs",
    "float_reduction_package_library.stderr",
];
