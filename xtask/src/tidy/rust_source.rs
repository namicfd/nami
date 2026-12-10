//! Rules that need the syntax tree, parsed with `syn`.
//!
//! The visitor walks the syntax tree recursively through `syn::visit`. That is the tooling
//! exception to the no-recursion rule: the depth is bounded by the nesting of one source file,
//! which [`super::nesting`] bounds before `syn` parses it, and the recursion happens inside
//! `syn`, not in a function of this crate. Everything written here is a loop over a bounded
//! range.
//!
//! `syn` does not parse the arguments of a macro invocation, so the rules that can be decided on
//! tokens (the bans and `magic-tolerance`) also read macro bodies through [`super::tokens`].
//!
//! The naming rules (`abbreviation`, `qualifier-last`, `callbacks-last`) parse a macro call's
//! tokens, or each `macro_rules!` arm's body, as items, expressions or statements.
//! `abbreviation` and `qualifier-last` also read an arm's body that parses as none of these as
//! named fields (`pub $name: u32,`), match arms or parameters; `callbacks-last` does not check
//! such a parameter list. Known limit: a body that parses as none of these either is not read
//! and not reported, since reporting it would fire on ordinary macros. A call of a
//! `macro_rules!` macro defined before it in the file declares the names that it passes to the
//! body to declare (`make_fn!(tmp)` with `fn $name() {}`), read by [`super::tokens::passed_names`].
//! Known limit: a call of a macro defined elsewhere, and the other limits in that module's doc,
//! pass no names, so `abbreviation` and `qualifier-last` read them as uses
//! (ADR-20261204-1501, point 4).

use std::path::Path;
use std::{cmp, mem};

use proc_macro2::{Ident, Span, TokenTree};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::{Comma, If};
use syn::visit::{self, Visit};
use syn::{Attribute, Block, Expr, Signature, Type, UseTree, Visibility};

use super::registry::{self, MACRO_BANS, NAME_BANS, PATH_BANS};
use super::tokens::{
    ArrowArm, MACRO_TOKENS_MAX, arrow_arms, match_arms, visibility_fragments, without_metavariables,
};
use super::{Scope, Violation, assertions, tokens};

/// Hard limit on physical lines per function, closures included (`TIGER_STYLE.md`).
const FUNCTION_LINES_MAX: u32 = 70;

/// Functions longer than this must contain at least one assertion (ADR-0004).
const FUNCTION_LINES_UNASSERTED_MAX: u32 = 10;

/// The only crate that may contain `unsafe` code (ADR-0014).
const UNSAFE_ALLOWED_CRATE: &str = "crates/alloc-guard";

/// The build tooling, which `kernel-indirection` leaves out: it is not numerics code
/// (ADR-20261204-1111). Every other Rust file that tidy walks, except the lints' test programs
/// ([`INDIRECTION_TEST_PROGRAMS`]), is covered, so a new crate is too.
const INDIRECTION_TOOLING: &str = "xtask";

/// The dylint UI cases: test programs whose job is to hold the calls that the lints judge, such
/// as a cycle through a function pointer. They are test code, like a `#[cfg(test)]` module
/// (ADR-20261204-1111).
const INDIRECTION_TEST_PROGRAMS: &str = "lints/ui";

/// A function that may hold `dyn` trait objects and function pointers, because an API of
/// another crate hands one over or asks for one (ADR-20261204-1111).
struct IndirectionException {
    /// The file, relative to the workspace root.
    path: &'static str,
    /// The function's name.
    function: &'static str,
    /// How many functions of that name in the file hold an indirection that the row excuses, in
    /// their own signature or body: more than one only for the variants of one function under
    /// different `#[cfg]`s. Any other count is reported, so a new function of the same name is
    /// not excused unseen, unless the same change also removes the indirection from an excused
    /// one (ADR-20261204-1111, known limits).
    functions_with_indirection: u32,
    /// Why the indirection cannot be replaced by a generic or an enum.
    reason: &'static str,
}

/// The exceptions to `kernel-indirection`. A new row needs a policy ADR that amends
/// ADR-20261204-1111. A row whose count no longer matches is reported, so a fix that removes an
/// indirection also corrects or removes its row.
const INDIRECTION_EXCEPTIONS: [IndirectionException; 1] = [IndirectionException {
    path: "apps/taskui/src/headless.rs",
    function: "text_system",
    functions_with_indirection: 2,
    reason: "gpui's headless platform takes its text system as `Arc<dyn PlatformTextSystem>`, \
             and `gpui_platform::current_platform(..).text_system()` returns one",
}];

/// Largest float literal that is taken for a tolerance, epsilon or floor. A literal in
/// `(0, MAGIC_TOLERANCE_MAX]` must be a documented constant (`TIGER_STYLE.md`, Floating point).
/// Physical values this small are rare in nami's units; a real one is named as a constant too.
const MAGIC_TOLERANCE_MAX: f64 = 1.0e-6;

/// Functions in `core::iter` whose iterator never ends, or ends only when a closure says so.
const UNBOUNDED_SOURCES: [&str; 4] = ["from_fn", "repeat", "repeat_with", "successors"];

/// The iterator method that repeats its receiver forever.
const UNBOUNDED_METHOD: &str = "cycle";

/// Upper bound on the steps of the walk over the iterable of a `for` loop.
const ITERABLE_STEPS_MAX: u32 = 256;

/// Upper bound on the subtrees of one `use` item, so the walk is bounded.
const USE_TREES_MAX: u32 = 100_000;

/// The one file of `xtask` that may parse a whole file with `syn` directly: the nesting bound,
/// whose functions parse only what it has measured.
const UNBOUNDED_PARSE_ALLOWED: &[&str] = &["xtask/src/tidy/nesting.rs"];

/// The message of `unbounded-parse` on a call.
const UNBOUNDED_PARSE_MESSAGE: &str = "`syn` may parse a whole file here without the nesting \
                                       bound, so a file nested deep enough overflows the stack: \
                                       call `tidy::nesting::parse_file`, which refuses such a \
                                       file as one that does not parse, or, to parse a part of \
                                       a file, name its type, as in \
                                       `syn::parse_str::<syn::Expr>` (ADR-0006)";

/// The message of `unbounded-parse` on a rename of `syn::File`.
const UNBOUNDED_PARSE_RENAME_MESSAGE: &str = "renaming `syn::File`, by `use … as` or a \
                                              `type` alias of a type that names it, hides a \
                                              parse of a whole file from the check: write \
                                              the type out with `syn::File` or `File`, and \
                                              parse a whole file through \
                                              `tidy::nesting::parse_file` (ADR-0006)";

/// The message of `unbounded-parse` on an import.
const UNBOUNDED_PARSE_IMPORT_MESSAGE: &str = "this import lets a call by the bare name parse \
                                              a whole file with `syn` unseen, without the \
                                              nesting bound: drop it, and call \
                                              `tidy::nesting::parse_file` for a whole file, \
                                              or the function by its full path with its type \
                                              named, as in `syn::parse_str::<syn::Expr>`, for \
                                              a part of one (ADR-0006)";

/// Upper bound on the `cfg_attr` attributes nested inside one attribute, so the walk is bounded.
const CONDITIONAL_ATTRIBUTES_MAX: u32 = 1_000;

/// The directory of a crate's integration tests, which are test code as a whole.
const TESTS_DIRECTORY: &str = "tests";

/// The result of checking one file.
pub(crate) struct Report {
    /// The violations of the syntax rules, or one `parse` violation if the file does not parse.
    pub violations: Vec<Violation>,
}

/// Parses `text` and runs every syntax rule that applies to `scope`.
pub(crate) fn check(path: &Path, text: &str, scope: Scope) -> Report {
    let file = match super::nesting::parse_file(text) {
        Ok(file) => file,
        Err(error) => {
            let line = line_of(error.span());
            let message = format!("cannot parse this file: {error}");
            let violations = vec![Violation::new(path, line, "parse", message)];
            return Report { violations };
        }
    };
    let mut visitor = Visitor {
        path,
        scope,
        test_depth: 0,
        test_function_depth: 0,
        is_test_file: path.components().any(|part| part.as_os_str() == TESTS_DIRECTORY),
        in_trait_impl: false,
        const_depth: 0,
        const_holds_tolerance: false,
        function: None,
        functions_entered: 0,
        excepted_functions: Vec::new(),
        violations: Vec::new(),
    };
    visitor.visit_file(&file);
    visitor.violations.extend(async_closures(&visitor, &file));
    visitor.violations.extend(lint_library_order(&visitor, &file));
    visitor.violations.extend(naming(&visitor, &file));
    visitor.violations.extend(miscounted_indirection_exceptions(&visitor));
    visitor.violations.extend(compile_time_paths(&visitor, text));
    visitor.violations.extend(kernel_shape(&visitor, &file));
    visitor.violations.extend(tokens::assertion_shapes(path, &file));
    visitor.violations.extend(tokens::platform_conditions(path, text));
    visitor.violations.extend(tokens::host_programs(path, text));
    visitor.violations.extend(float_literal_forms(&visitor, text));
    assert_eq!(visitor.test_depth, 0, "every test module that was entered was left");
    assert_eq!(visitor.const_depth, 0, "every constant that was entered was left");
    assert!(visitor.function.is_none(), "every function that was entered was left");
    Report { violations: visitor.violations }
}

/// Walks one file's syntax tree and collects the violations of the syntax rules.
struct Visitor<'a> {
    /// The file being checked.
    path: &'a Path,
    /// Where the file lives, which decides the rules that apply to it.
    scope: Scope,
    /// Depth of `#[cfg(test)]` modules around the current item.
    test_depth: u32,
    /// Depth of `#[test]` functions around the current item.
    test_function_depth: u32,
    /// True if the file lies under a `tests/` directory.
    is_test_file: bool,
    /// True while visiting the items of an `impl Trait for Type` block.
    in_trait_impl: bool,
    /// Depth of `const` items around the current expression.
    const_depth: u32,
    /// True once the innermost `const` item around the current expression holds a tolerance.
    const_holds_tolerance: bool,
    /// The innermost function around the current item: its name, and its number in the order
    /// the walk entered functions, which tells apart functions of the same name. An item other
    /// than a function item, and raw tokens (a macro's, an attribute's arguments), inside a
    /// function belong to no function, so no row of [`INDIRECTION_EXCEPTIONS`] excuses them; a
    /// nested function item is a function of its own.
    function: Option<(Ident, u32)>,
    /// The number of functions the walk has entered so far.
    functions_entered: u32,
    /// The functions in which a row of [`INDIRECTION_EXCEPTIONS`] excused an indirection, each
    /// once: the row's function name and the function's number.
    excepted_functions: Vec<(&'static str, u32)>,
    /// The violations found so far, in the order the walk finds them.
    violations: Vec<Violation>,
}

/// Who chose the parameter types of a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParameterTypes {
    /// The function's author: a free function, an inherent method or a trait's own method.
    Chosen,
    /// A trait: the function is a method of an `impl Trait for Type` block.
    DictatedByTrait,
}

/// The state of the `const` item around a `const` item that the walk enters, handed back when
/// it leaves.
#[derive(Clone, Copy, Debug)]
struct OuterConst {
    /// True if the outer `const` item already holds a tolerance.
    holds_tolerance: bool,
}

/// The parts of a function with a body that the rules look at.
struct Function<'a> {
    /// Its attributes, such as `#[test]`.
    attributes: &'a [Attribute],
    /// Its signature: its name goes in messages, its `fn` token marks its first line and where
    /// reports go, and its typed parameters seed the float-equality check.
    signature: &'a Signature,
    /// Its body, whose closing brace is its last line, and in which assertions and float
    /// comparisons are found.
    block: &'a Block,
}

impl Visitor<'_> {
    /// Records a violation of `rule` on the line where `span` starts.
    fn report(&mut self, span: Span, rule: &'static str, message: impl Into<String>) {
        self.violations.push(Violation::new(self.path, line_of(span), rule, message));
    }

    /// True inside a `#[cfg(test)]` module.
    fn in_tests(&self) -> bool {
        self.test_depth > 0
    }

    /// Test code: `#[cfg(test)]` modules, `#[test]` functions and files under `tests/`.
    fn in_test_code(&self) -> bool {
        self.in_tests() || self.test_function_depth > 0 || self.is_test_file
    }

    /// True where `usize` is banned: in nami crates, outside the index module (ADR-0002).
    fn usize_restricted(&self) -> bool {
        self.scope.is_nami() && self.scope != Scope::IndexModule
    }

    /// Rules about a signature, whose parameter types `types` says who chose.
    fn check_signature(&mut self, signature: &Signature, types: ParameterTypes) {
        let name = &signature.ident;
        if let syn::Safety::Unsafe(unsafety) = &signature.safety {
            self.report_unsafe(unsafety.span);
        }
        if let Some(asyncness) = &signature.asyncness {
            let message =
                "async functions are banned; functions run to completion (TIGER_STYLE.md)";
            self.report(asyncness.span, "async", message);
        }
        let is_chosen = types == ParameterTypes::Chosen;
        if self.usize_restricted() && is_chosen && signature_mentions_usize(signature) {
            let message = format!(
                "`usize` in the signature of function `{name}`; use a typed index or count such \
                 as `CellIndex` or `CellCount` (ADR-0002)"
            );
            self.report(signature.fn_token.span, "usize", message);
        }
    }

    /// Rules about a function body: its length, its assertions and its float equalities.
    fn check_body(&mut self, function: &Function<'_>) {
        let name = &function.signature.ident;
        let first = line_of(function.signature.fn_token.span);
        let last = line_of_end(function.block.brace_token.span.close());
        assert!(last >= first, "a function ends after it starts");
        let lines = last - first + 1;
        if lines > FUNCTION_LINES_MAX {
            let message = format!(
                "function `{name}` has {lines} lines; the limit is 70. Split it: push ifs up and \
                 fors down, keep leaf functions pure (TIGER_STYLE.md)"
            );
            self.report(function.signature.fn_token.span, "function-length", message);
        }
        let is_test = self.in_tests() || has_attribute(function.attributes, "test");
        if self.scope.is_nami() && !is_test {
            self.count_assertions(function, lines);
        }
        self.check_float_equality(function);
    }

    /// Reports a function of `lines` lines, more than [`FUNCTION_LINES_UNASSERTED_MAX`], that
    /// has no assertion.
    fn count_assertions(&mut self, function: &Function<'_>, lines: u32) {
        if lines > FUNCTION_LINES_UNASSERTED_MAX && assertions::count_in(function.block) == 0 {
            let message = format!(
                "function `{}` has {lines} lines and no assertions; assert its arguments, results \
                 and invariants (ADR-0004)",
                function.signature.ident
            );
            self.report(function.signature.fn_token.span, "unasserted-function", message);
        }
    }

    /// Reports each derive of `Default` among `attributes` in nami crates.
    fn check_derives(&mut self, attributes: &[Attribute]) {
        if !self.scope.is_nami() {
            return;
        }
        for attribute in attributes.iter().filter(|attribute| derives_default(attribute)) {
            let message = "`Default` is banned in nami crates; spell out every field at the call \
                           site, especially numerical configuration (TIGER_STYLE.md)";
            self.report(attribute.span(), "default", message);
        }
    }

    /// Rules about the type of a field in nami crates: no `usize` outside the index module, and
    /// no `Vec`.
    fn check_field_type(&mut self, field_type: &Type) {
        if self.usize_restricted() && type_mentions_usize(field_type) {
            let message = "`usize` in a field; use a typed index or count (ADR-0002)";
            self.report(field_type.span(), "usize", message);
        }
        if self.scope.is_nami() && type_mentions_vec(field_type) {
            let message = "`Vec` in a field type; storage that must not grow is `Box<[T]>`, \
                           allocated once in init (ADR-0003, TIGER_STYLE.md)";
            self.report(field_type.span(), "vec-field", message);
        }
    }

    /// Rules about the type of a constant, static or type alias: no `usize` if it is public.
    fn check_public_item_type(&mut self, visibility: &Visibility, item_type: &Type) {
        if is_public(visibility) && self.usize_restricted() && type_mentions_usize(item_type) {
            let message = "`usize` in a public constant, static or alias; use a typed index or \
                           count, or `u32` (ADR-0002)";
            self.report(item_type.span(), "usize", message);
        }
    }

    /// Applies [`PATH_BANS`] to the first segment of a path, a `use` or an `extern crate`.
    fn check_path_start(&mut self, segment: &Ident) {
        for ban in PATH_BANS {
            let applies = ban.scope.includes(self.scope);
            if segment == ban.segment && applies && !registry::is_allowed(ban.allowed, self.path) {
                self.report(segment.span(), ban.identifier, ban.message);
            }
        }
    }

    /// Reports `unbounded-parse` at `span`, a direct parse of a whole file with `syn` or an
    /// import that allows one, with `message`, in `xtask`'s code outside the tests and outside
    /// [`UNBOUNDED_PARSE_ALLOWED`].
    fn check_unbounded_parse(&mut self, span: Span, message: &'static str) {
        let in_xtask = self.path.starts_with("xtask");
        if in_xtask
            && !self.in_test_code()
            && !registry::is_allowed(UNBOUNDED_PARSE_ALLOWED, self.path)
        {
            self.report(span, "unbounded-parse", message);
        }
    }

    /// Checks the body, `block`, of a function whose return type is `output` for the untyped
    /// parses that the return type may give `File` as their type ([`returns_file`]).
    fn check_returned_parses(&mut self, output: &syn::ReturnType, block: &Block) {
        if returns_file(output) {
            for span in untyped_parses_in_block(block) {
                self.check_unbounded_parse(span, UNBOUNDED_PARSE_MESSAGE);
            }
        }
    }

    /// Applies [`NAME_BANS`] to one identifier of a path, a type, an import or a macro body.
    fn check_name(&mut self, name: &Ident) {
        for ban in NAME_BANS {
            let is_banned = ban.names.iter().any(|banned| name == banned);
            let applies = ban.scope.includes(self.scope);
            if is_banned && applies && !registry::is_allowed(ban.allowed, self.path) {
                self.report(name.span(), ban.identifier, ban.message);
            }
        }
    }

    /// Applies [`MACRO_BANS`] to the name of an invoked macro.
    fn check_macro_name(&mut self, name: &Ident) {
        for ban in MACRO_BANS {
            let is_banned = ban.names.iter().any(|banned| name == banned);
            let applies = ban.scope.includes(self.scope);
            if is_banned && applies && !registry::is_allowed(ban.allowed, self.path) {
                self.report(name.span(), ban.identifier, ban.message);
            }
        }
    }

    /// A small float literal is a tolerance, an epsilon or a floor. It must be a named,
    /// documented constant, so that its origin is written down exactly once.
    fn check_tolerance(&mut self, literal: &syn::LitFloat) {
        if !self.scope.is_nami() || self.in_test_code() {
            return;
        }
        let Ok(value) = literal.base10_parse::<f64>() else {
            return;
        };
        if !is_tolerance(value) {
            return;
        }
        if self.const_depth > 0 {
            self.const_holds_tolerance = true;
            return;
        }
        let message = format!(
            "magic tolerance `{literal}`; name it as a documented constant that says where it \
             comes from. If it floors or clamps a state, that is banned outright \
             (TIGER_STYLE.md, Floating point; Physical admissibility)"
        );
        self.report(literal.span(), "magic-tolerance", message);
    }

    /// Enters a `const` item. Returns the state to hand back to [`Self::leave_const`].
    fn enter_const(&mut self) -> OuterConst {
        self.const_depth += 1;
        OuterConst { holds_tolerance: mem::replace(&mut self.const_holds_tolerance, false) }
    }

    /// Leaves a `const` item: a constant that holds a tolerance must say where it comes from.
    /// `outer` is what [`Self::enter_const`] returned for it.
    fn leave_const(&mut self, outer: OuterConst, name: &Ident, attributes: &[Attribute]) {
        assert!(self.const_depth > 0, "a constant is left only after it was entered");
        self.const_depth -= 1;
        if self.const_holds_tolerance && !has_doc_comment(attributes) {
            let message = format!(
                "constant `{name}` holds a tolerance but has no doc comment; add one that says \
                 where the value comes from (TIGER_STYLE.md, Floating point)"
            );
            self.report(name.span(), "magic-tolerance", message);
        }
        self.const_holds_tolerance = outer.holds_tolerance;
    }

    /// Applies the bans and the tolerance rule to one token sequence of a macro body;
    /// [`Self::check_token_indirections`] applies `kernel-indirection` to the whole body.
    fn check_macro_tokens(&mut self, sequence: &[TokenTree]) {
        let found = tokens::findings(sequence);
        for segment in found.path_starts {
            self.check_path_start(segment);
        }
        for name in found.macro_calls {
            self.check_macro_name(name);
        }
        for tree in sequence {
            if let TokenTree::Ident(name) = tree {
                self.check_name(name);
            }
        }
        let filled = fill_fragments(sequence);
        for path in syn_paths(&filled) {
            if is_unbounded_parse(&path) {
                self.check_unbounded_parse(path.span(), UNBOUNDED_PARSE_MESSAGE);
            }
        }
        for span in macro_parse_calls(&filled) {
            self.check_unbounded_parse(span, UNBOUNDED_PARSE_MESSAGE);
        }
        let literals = found.literals.into_iter().cloned().map(syn::Lit::new);
        for literal in literals {
            if let syn::Lit::Float(float) = literal {
                self.check_tolerance(&float);
            }
        }
    }

    /// Reports the `dyn` trait objects and function pointer types in raw tokens that `syn` does
    /// not parse: a macro's arguments or body, or an attribute's arguments. Such tokens may
    /// declare items, such as the `static` of `thread_local!`, and do not say which, so no row of
    /// [`INDIRECTION_EXCEPTIONS`] excuses them, even inside an excused function.
    fn check_token_indirections(&mut self, stream: proc_macro2::TokenStream) {
        let outer = self.function.take();
        for sequence in tokens::sequences(stream) {
            for (span, what) in token_indirections(&sequence) {
                self.report_kernel_indirection(span, what);
            }
        }
        let left = mem::replace(&mut self.function, outer);
        assert!(left.is_none(), "raw tokens enter no function");
    }

    /// Reports `unsafe` at `span`, unless the file lies in [`UNSAFE_ALLOWED_CRATE`].
    fn report_unsafe(&mut self, span: Span) {
        if !self.path.starts_with(UNSAFE_ALLOWED_CRATE) {
            let message = "`unsafe` outside crates/alloc-guard; nami has no other unsafe \
                           code. Find a safe formulation, or propose an ADR (ADR-0014)";
            self.report(span, "unsafe", message);
        }
    }

    /// Reports `what`, an indirect call such as a `dyn` trait object, at `span`, unless the file
    /// is build tooling or a lint's test program, the code is in a `#[cfg(test)]` module, or a
    /// row of [`INDIRECTION_EXCEPTIONS`] excuses the function around it.
    fn report_kernel_indirection(&mut self, span: Span, what: &str) {
        let is_exempt = self.path.starts_with(INDIRECTION_TOOLING)
            || self.path.starts_with(INDIRECTION_TEST_PROGRAMS)
            || self.in_tests();
        if is_exempt {
            return;
        }
        if let Some(excused) = self.indirection_exception() {
            if !self.excepted_functions.contains(&excused) {
                self.excepted_functions.push(excused);
            }
            return;
        }
        let message = format!(
            "{what} outside xtask; use a generic or an enum, so that every call resolves \
             statically. If an API of another crate requires it, the exception needs a policy \
             ADR (ADR-0003, ADR-20261204-1111)"
        );
        self.report(span, "kernel-indirection", message);
    }

    /// The row of [`INDIRECTION_EXCEPTIONS`] that covers the function around the current item in
    /// this file, if one does, as the row's function name and the function's number.
    fn indirection_exception(&self) -> Option<(&'static str, u32)> {
        let (function, number) = self.function.as_ref()?;
        let row = INDIRECTION_EXCEPTIONS
            .iter()
            .find(|row| self.path == Path::new(row.path) && *function == row.function)?;
        assert!(!row.reason.is_empty(), "every exception says why: {}", row.function);
        Some((row.function, *number))
    }

    /// Runs `visit` with `name` as the innermost function, and restores the outer one after.
    fn in_function(&mut self, name: &Ident, visit: impl FnOnce(&mut Self)) {
        self.functions_entered += 1;
        let entered = (name.clone(), self.functions_entered);
        let outer = self.function.replace(entered.clone());
        visit(self);
        let left = mem::replace(&mut self.function, outer);
        assert_eq!(left, Some(entered), "the walk leaves the function it entered last");
    }
}

/// The `dyn` trait objects and function pointer types in one sequence of raw tokens, which `syn`
/// does not parse: each `dyn`, and each `fn` directly followed by its parameters in
/// parentheses. A function item's `fn` is followed by its name, so it is not one.
fn token_indirections(sequence: &[TokenTree]) -> Vec<(Span, &'static str)> {
    let following = sequence.iter().skip(1).map(Some).chain([None]);
    sequence
        .iter()
        .zip(following)
        .filter_map(|(tree, after)| {
            let TokenTree::Ident(ident) = tree else {
                return None;
            };
            let opens_parameters = matches!(after, Some(TokenTree::Group(group))
                if group.delimiter() == proc_macro2::Delimiter::Parenthesis);
            if ident == "dyn" {
                Some((ident.span(), "`dyn` trait object"))
            } else if ident == "fn" && opens_parameters {
                Some((ident.span(), "function pointer"))
            } else {
                None
            }
        })
        .collect()
}

/// Reports every row of [`INDIRECTION_EXCEPTIONS`] for the visitor's file whose count of
/// excused functions differs from what the walk found: a new function of the row's name with an
/// indirection, or a fix that removed one, which also corrects or removes the row.
fn miscounted_indirection_exceptions(visitor: &Visitor<'_>) -> Vec<Violation> {
    let rows = INDIRECTION_EXCEPTIONS.iter().filter(|row| visitor.path == Path::new(row.path));
    let mut violations = Vec::new();
    for row in rows {
        assert!(
            row.functions_with_indirection > 0,
            "a row excuses at least one function: {}",
            row.function
        );
        let excused = visitor.excepted_functions.iter().filter(|(name, _)| *name == row.function);
        let found = u32::try_from(excused.count()).expect("fewer than 2^32 functions in a file");
        if found != row.functions_with_indirection {
            let message = format!(
                "the exception for `{}` in INDIRECTION_EXCEPTIONS (xtask/src/tidy/rust_source.rs) \
                 is for {} function(s) with a `dyn` trait object or a function pointer, but this \
                 file has {found}; remove the indirection from a new function, and correct the \
                 row's count or remove the row after a fix (ADR-20261204-1111)",
                row.function, row.functions_with_indirection
            );
            violations.push(Violation::new(visitor.path, 1, "kernel-indirection", message));
        }
    }
    violations
}

impl<'ast> Visit<'ast> for Visitor<'_> {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let is_test_module = is_test_only(&node.attrs);
        self.test_depth += u32::from(is_test_module);
        visit::visit_item_mod(self, node);
        self.test_depth -= u32::from(is_test_module);
    }

    // An item declared inside a function, such as a `static` table, belongs to no function, so
    // no row of `INDIRECTION_EXCEPTIONS` excuses it. A function item names its own function.
    fn visit_item(&mut self, node: &'ast syn::Item) {
        if matches!(node, syn::Item::Fn(_)) {
            visit::visit_item(self, node);
        } else {
            let outer = self.function.take();
            visit::visit_item(self, node);
            let left = mem::replace(&mut self.function, outer);
            assert!(left.is_none(), "every function inside the item was left");
        }
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.check_signature(&node.sig, ParameterTypes::Chosen);
        self.check_body(&Function {
            attributes: &node.attrs,
            signature: &node.sig,
            block: &node.block,
        });
        let is_test = has_attribute(&node.attrs, "test");
        self.test_function_depth += u32::from(is_test);
        self.check_returned_parses(&node.sig.output, &node.block);
        self.in_function(&node.sig.ident, |visitor| visit::visit_item_fn(visitor, node));
        self.test_function_depth -= u32::from(is_test);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let types = if self.in_trait_impl {
            ParameterTypes::DictatedByTrait
        } else {
            ParameterTypes::Chosen
        };
        self.check_returned_parses(&node.sig.output, &node.block);
        self.check_signature(&node.sig, types);
        self.check_body(&Function {
            attributes: &node.attrs,
            signature: &node.sig,
            block: &node.block,
        });
        self.in_function(&node.sig.ident, |visitor| visit::visit_impl_item_fn(visitor, node));
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        self.check_signature(&node.sig, ParameterTypes::Chosen);
        if let Some(block) = &node.default {
            self.check_returned_parses(&node.sig.output, block);
            self.check_body(&Function { attributes: &node.attrs, signature: &node.sig, block });
        }
        self.in_function(&node.sig.ident, |visitor| visit::visit_trait_item_fn(visitor, node));
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        let message = "`loop` is unbounded; use `for _ in 0..LIMIT` and assert after the loop \
                       (TIGER_STYLE.md, Put a limit on everything)";
        self.report(node.loop_token.span, "unbounded-loop", message);
        visit::visit_expr_loop(self, node);
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        let message = "`while` is unbounded; use `for _ in 0..LIMIT` and assert after the loop \
                       (TIGER_STYLE.md, Put a limit on everything)";
        self.report(node.while_token.span, "unbounded-loop", message);
        visit::visit_expr_while(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        if let Verdict::Unbounded { bare_source } = iterates_without_bound(&node.expr) {
            let hint = bare_source.map_or_else(String::new, |name| {
                format!(
                    "; if the bare `{name}` is not the `core::iter` function (for example \
                     `core::array::from_fn`), call it by a qualified path such as \
                     `array::from_fn`, so that it is not taken for an iterator source"
                )
            });
            let message = format!(
                "`for` over an iterator without an end (`start..`, `repeat`, `repeat_with`, \
                 `from_fn`, `successors`, `cycle`) is unbounded; bound it with `.take(LIMIT)`, \
                 `zip` it with a bounded iterator, use `repeat_n(x, LIMIT)`, or give a range an \
                 end (`0..LIMIT`), and assert after the loop{hint} (TIGER_STYLE.md, Put a limit \
                 on everything)"
            );
            self.report(node.for_token.span, "unbounded-loop", message);
        }
        visit::visit_expr_for_loop(self, node);
    }

    fn visit_expr_async(&mut self, node: &'ast syn::ExprAsync) {
        let message = "async blocks are banned; functions run to completion (TIGER_STYLE.md)";
        self.report(node.async_token.span, "async", message);
        visit::visit_expr_async(self, node);
    }

    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        self.check_derives(&node.attrs);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast syn::ItemEnum) {
        self.check_derives(&node.attrs);
        visit::visit_item_enum(self, node);
    }

    // Fields of structs, enum variants and unions.
    fn visit_field(&mut self, node: &'ast syn::Field) {
        self.check_field_type(&node.ty);
        visit::visit_field(self, node);
    }

    fn visit_expr_unsafe(&mut self, node: &'ast syn::ExprUnsafe) {
        self.report_unsafe(node.unsafe_token.span);
        visit::visit_expr_unsafe(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        if let Some(unsafety) = &node.unsafety {
            self.report_unsafe(unsafety.span);
        }
        visit::visit_item_trait(self, node);
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        if let Some(unsafety) = &node.unsafety {
            self.report_unsafe(unsafety.span);
        }
        let implements_default =
            node.trait_.as_ref().is_some_and(|(path, _)| last_segment_is(path, "Default"));
        if self.scope.is_nami() && implements_default {
            let message = "`impl Default` is banned in nami crates; spell out every field at the \
                           call site (TIGER_STYLE.md)";
            self.report(node.impl_token.span, "default", message);
        }
        let outer = mem::replace(&mut self.in_trait_impl, node.trait_.is_some());
        visit::visit_item_impl(self, node);
        self.in_trait_impl = outer;
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.check_public_item_type(&node.vis, &node.ty);
        let outer = self.enter_const();
        visit::visit_item_const(self, node);
        self.leave_const(outer, &node.ident, &node.attrs);
    }

    fn visit_impl_item_const(&mut self, node: &'ast syn::ImplItemConst) {
        let outer = self.enter_const();
        visit::visit_impl_item_const(self, node);
        self.leave_const(outer, &node.ident, &node.attrs);
    }

    fn visit_trait_item_const(&mut self, node: &'ast syn::TraitItemConst) {
        let outer = self.enter_const();
        visit::visit_trait_item_const(self, node);
        self.leave_const(outer, &node.ident, &node.attrs);
    }

    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        self.check_public_item_type(&node.vis, &node.ty);
        visit::visit_item_static(self, node);
    }

    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        if self.usize_restricted() && type_mentions_usize(&node.ty) {
            let message = "type alias to `usize`; use a typed index or count (ADR-0002)";
            self.report(node.type_token.span, "usize", message);
        }
        if type_mentions_file(&node.ty) {
            self.check_unbounded_parse(node.ident.span(), UNBOUNDED_PARSE_RENAME_MESSAGE);
        }
        visit::visit_item_type(self, node);
    }

    fn visit_type_trait_object(&mut self, node: &'ast syn::TypeTraitObject) {
        self.report_kernel_indirection(node.span(), "`dyn` trait object");
        visit::visit_type_trait_object(self, node);
    }

    fn visit_type_fn_ptr(&mut self, node: &'ast syn::TypeFnPtr) {
        self.report_kernel_indirection(node.fn_token.span, "function pointer");
        visit::visit_type_fn_ptr(self, node);
    }

    fn visit_attribute(&mut self, node: &'ast Attribute) {
        let applied = conditionally_applied(node);
        if is_bare_ignore(&node.meta) || applied.iter().any(is_bare_ignore) {
            let message = "`#[ignore]` without a reason; write `#[ignore = \"why\"]`, or fix the \
                           test (ADR-0006)";
            self.report(node.span(), "ignore-reason", message);
        }
        // `syn` keeps a list attribute's arguments, as in `#[attr(f: fn(u8))]`, as raw tokens.
        if let syn::Meta::List(list) = &node.meta {
            self.check_token_indirections(list.tokens.clone());
        }
        visit::visit_attribute(self, node);
    }

    // Every path in expressions, types, patterns and macro names. A lone identifier is not a
    // path into a crate, so only paths of two or more segments are checked.
    fn visit_path(&mut self, node: &'ast syn::Path) {
        if node.segments.len() > 1
            && let Some(first) = node.segments.first()
        {
            self.check_path_start(&first.ident);
        }
        for segment in &node.segments {
            self.check_name(&segment.ident);
        }
        if is_unbounded_parse(node) {
            self.check_unbounded_parse(node.span(), UNBOUNDED_PARSE_MESSAGE);
        }
        visit::visit_path(self, node);
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        for root in use_roots(&node.tree) {
            self.check_path_start(root);
        }
        for name in use_names(&node.tree) {
            self.check_name(name);
        }
        visit::visit_item_use(self, node);
    }

    fn visit_use_path(&mut self, node: &'ast syn::UsePath) {
        if node.ident == "syn" {
            for span in parse_imports(&node.tree) {
                self.check_unbounded_parse(span, UNBOUNDED_PARSE_IMPORT_MESSAGE);
            }
            for span in file_renames(&node.tree) {
                self.check_unbounded_parse(span, UNBOUNDED_PARSE_RENAME_MESSAGE);
            }
        }
        visit::visit_use_path(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        if node.method == "parse" && node.turbofish.as_ref().is_some_and(turbofish_names_file) {
            self.check_unbounded_parse(node.method.span(), UNBOUNDED_PARSE_MESSAGE);
        }
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_path(&mut self, node: &'ast syn::ExprPath) {
        if is_qualified_file_parse(node) {
            self.check_unbounded_parse(node.span(), UNBOUNDED_PARSE_MESSAGE);
        }
        visit::visit_expr_path(self, node);
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        if returns_file(&node.output) {
            for span in untyped_parses(&node.body) {
                self.check_unbounded_parse(span, UNBOUNDED_PARSE_MESSAGE);
            }
        }
        visit::visit_expr_closure(self, node);
    }

    // `let file: syn::File = input.parse()?;`: the method's type comes from the annotation.
    fn visit_local(&mut self, node: &'ast syn::Local) {
        if let Some(span) = annotated_parse(node) {
            self.check_unbounded_parse(span, UNBOUNDED_PARSE_MESSAGE);
        }
        visit::visit_local(self, node);
    }

    fn visit_item_extern_crate(&mut self, node: &'ast syn::ItemExternCrate) {
        self.check_path_start(&node.ident);
        visit::visit_item_extern_crate(self, node);
    }

    fn visit_lit_float(&mut self, node: &'ast syn::LitFloat) {
        self.check_tolerance(node);
        visit::visit_lit_float(self, node);
    }

    // `syn` keeps macro arguments as tokens, so the token rules read them here.
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if let Some(name) = node.path.segments.last() {
            self.check_macro_name(&name.ident);
        }
        for sequence in tokens::sequences(node.tokens.clone()) {
            self.check_macro_tokens(&sequence);
        }
        self.check_token_indirections(node.tokens.clone());
        visit::visit_macro(self, node);
    }
}

/// Finds a path that satisfies `matches` anywhere inside a type or signature.
struct PathFinder {
    /// The test a path must pass.
    matches: fn(&syn::Path) -> bool,
    /// True once a path passes it.
    found: bool,
}

impl<'ast> Visit<'ast> for PathFinder {
    fn visit_path(&mut self, node: &'ast syn::Path) {
        self.found |= (self.matches)(node);
        visit::visit_path(self, node);
    }
}

/// True for the bare path `usize`.
fn is_usize(path: &syn::Path) -> bool {
    path.is_ident("usize")
}

/// True for a path that ends in `Vec`.
fn is_vec(path: &syn::Path) -> bool {
    last_segment_is(path, "Vec")
}

/// True for `usize` anywhere inside the type.
fn type_mentions_usize(node: &Type) -> bool {
    let mut finder = PathFinder { matches: is_usize, found: false };
    finder.visit_type(node);
    finder.found
}

/// True for `Vec` anywhere inside the type: `Vec<f64>`, `Option<Vec<f64>>`, `[Vec<f64>; 3]`.
fn type_mentions_vec(node: &Type) -> bool {
    let mut finder = PathFinder { matches: is_vec, found: false };
    finder.visit_type(node);
    finder.found
}

/// Checks parameters and the return type. Const generic parameters may be `usize`, because
/// array lengths have to be.
fn signature_mentions_usize(signature: &Signature) -> bool {
    let mut finder = PathFinder { matches: is_usize, found: false };
    for input in &signature.inputs {
        finder.visit_fn_arg(input);
    }
    finder.visit_return_type(&signature.output);
    finder.found
}

/// How two iterators combine: `zip` ends with the shorter, `chain` runs both.
#[derive(Clone, Copy)]
enum Combine {
    /// `a.zip(b)` or `iter::zip(a, b)`: unbounded only if both are.
    Zip,
    /// `a.chain(b)` or `iter::chain(a, b)`: unbounded if either is.
    Chain,
}

/// What [`iterates_without_bound`] found.
enum Verdict<'ast> {
    /// The loop has an upper bound, or tidy cannot tell that it has none.
    Bounded,
    /// The loop has no upper bound.
    Unbounded {
        /// A source called by its bare name, such as `from_fn`, which may be another function
        /// of that name imported from elsewhere.
        bare_source: Option<&'ast Ident>,
    },
}

/// One step of the walk over an iterable.
enum Step<'ast> {
    /// The iterable is known: unbounded (`true`) or not.
    Known(bool),
    /// An unbounded source called by its bare name: `repeat(x)` as imported from `core::iter`.
    BareSource(&'ast Ident),
    /// The iterable is bounded exactly when this expression is: a wrapper or an adaptor.
    Through(&'ast Expr),
    /// The iterable combines two iterators.
    Pair(Combine, &'ast Expr, &'ast Expr),
}

/// Work left in [`iterates_without_bound`]: an expression to look at, or two results to combine.
enum Pending<'ast> {
    /// An expression whose boundedness is still to decide.
    Visit(&'ast Expr),
    /// Combines the last two results in the way `zip` or `chain` does.
    Combine(Combine),
}

/// Whether a `for` loop over `iterable` has no upper bound. The iterable starts from an
/// unbounded source (see [`step`]) under parentheses, references and adaptors, and no `take`
/// follows it. A `zip` is unbounded only if both sides are, a `chain` if either side is.
fn iterates_without_bound(iterable: &Expr) -> Verdict<'_> {
    // An explicit stack instead of recursion: expressions to visit, and results to combine.
    let mut pending = vec![Pending::Visit(iterable)];
    let mut results: Vec<bool> = Vec::new();
    let mut bare_source = None;
    for _ in 0..ITERABLE_STEPS_MAX {
        let Some(work) = pending.pop() else {
            assert_eq!(results.len(), 1, "the walk leaves exactly one result");
            if results.pop().is_some_and(|unbounded| unbounded) {
                return Verdict::Unbounded { bare_source };
            }
            return Verdict::Bounded;
        };
        match work {
            Pending::Visit(expression) => match step(expression) {
                Step::Known(unbounded) => results.push(unbounded),
                Step::BareSource(name) => {
                    bare_source = Some(name);
                    results.push(true);
                }
                Step::Through(inner) => pending.push(Pending::Visit(inner)),
                Step::Pair(combine, left, right) => {
                    pending.push(Pending::Combine(combine));
                    pending.push(Pending::Visit(left));
                    pending.push(Pending::Visit(right));
                }
            },
            Pending::Combine(combine) => {
                // The right side is pushed last, so it is visited first: its result lies deeper.
                let left = results.pop().expect("a pair leaves the result of its left side");
                let right = results.pop().expect("a pair leaves the result of its right side");
                results.push(match combine {
                    Combine::Zip => left && right,
                    Combine::Chain => left || right,
                });
            }
        }
    }
    // Deeper than any real iterable: it cannot be shown to be bounded, so it is reported.
    Verdict::Unbounded { bare_source }
}

/// Classifies one expression of an iterable. The unbounded sources are a range without an end
/// (`start..`), `iterator.cycle()`, and a call to one of [`UNBOUNDED_SOURCES`] in `core::iter`
/// (see [`is_iter_function`]).
fn step(expression: &Expr) -> Step<'_> {
    if let Expr::Paren(paren) = expression {
        return Step::Through(&paren.expr);
    }
    if let Expr::Group(group) = expression {
        return Step::Through(&group.expr);
    }
    if let Expr::Reference(reference) = expression {
        return Step::Through(&reference.expr);
    }
    if let Expr::Range(range) = expression {
        return Step::Known(range.end.is_none());
    }
    if let Expr::MethodCall(call) = expression {
        return method_step(call);
    }
    if let Expr::Call(call) = expression
        && let Expr::Path(function) = &*call.func
    {
        return function_step(&function.path, call);
    }
    Step::Known(false)
}

/// [`step`] for `receiver.method(..)`, judged by [`adaptor_step`] from the method's name and
/// its first argument.
fn method_step(call: &syn::ExprMethodCall) -> Step<'_> {
    adaptor_step(&call.method, &call.receiver, call.args.first())
}

/// [`step`] for an iterator method on `receiver`, called as `receiver.method(argument)` or as
/// `Iterator::method(receiver, argument)`: `cycle` never ends, `take` ends, `zip` and `chain`
/// combine the receiver with their argument, and any other adaptor passes the receiver through.
fn adaptor_step<'ast>(
    method: &Ident,
    receiver: &'ast Expr,
    argument: Option<&'ast Expr>,
) -> Step<'ast> {
    if method == UNBOUNDED_METHOD {
        return Step::Known(true);
    }
    if method == "take" {
        return Step::Known(false);
    }
    match (combine_of(method), argument) {
        (Some(combine), Some(other)) => Step::Pair(combine, receiver, other),
        _ => Step::Through(receiver),
    }
}

/// [`step`] for a call of the function at `path`. `Iterator::cycle(it)` and the other methods
/// called through `Iterator` are [`adaptor_step`]s. `iter::zip(a, b)` and `iter::chain(a, b)`
/// combine their arguments, and the [`UNBOUNDED_SOURCES`] never end. Only functions that can
/// be in `core::iter` count (see [`is_iter_function`]).
fn function_step<'ast>(path: &'ast syn::Path, call: &'ast syn::ExprCall) -> Step<'ast> {
    let mut arguments = call.args.iter();
    let (first, second, third) = (arguments.next(), arguments.next(), arguments.next());
    let Some(last) = path.segments.last() else {
        return Step::Known(false);
    };
    if is_iterator_method(path) {
        return first
            .map_or(Step::Known(false), |receiver| adaptor_step(&last.ident, receiver, second));
    }
    if !is_iter_function(path) {
        return Step::Known(false);
    }
    if let (Some(combine), Some(left), Some(right), None) =
        (combine_of(&last.ident), first, second, third)
    {
        return Step::Pair(combine, left, right);
    }
    if !UNBOUNDED_SOURCES.iter().any(|name| last.ident == name) {
        return Step::Known(false);
    }
    if path.segments.len() == 1 { Step::BareSource(&last.ident) } else { Step::Known(true) }
}

/// `zip` and `chain`, by name.
fn combine_of(name: &Ident) -> Option<Combine> {
    if name == "zip" {
        Some(Combine::Zip)
    } else if name == "chain" {
        Some(Combine::Chain)
    } else {
        None
    }
}

/// True for a function path that can name `core::iter`: a bare name as imported from it
/// (`repeat`), or a path whose last qualifier is `iter` (`iter::repeat`, `std::iter::repeat`).
/// Any other qualifier names something else: `array::from_fn`, `Self::repeat`.
fn is_iter_function(path: &syn::Path) -> bool {
    let mut qualifiers = path.segments.iter().rev().skip(1);
    match qualifiers.next() {
        None => path.leading_colon.is_none(),
        Some(qualifier) => qualifier.ident == "iter",
    }
}

/// True for a method called through the `Iterator` trait: `Iterator::cycle`, and the same
/// under `iter::` or `core::iter::`.
fn is_iterator_method(path: &syn::Path) -> bool {
    let mut qualifiers = path.segments.iter().rev().skip(1);
    let through_trait = qualifiers.next().is_some_and(|qualifier| qualifier.ident == "Iterator");
    through_trait
        && match qualifiers.next() {
            None => path.leading_colon.is_none(),
            Some(qualifier) => qualifier.ident == "iter",
        }
}

/// The first segment of every path that a `use` item imports: `a` and `c` in
/// `use {a::b, c as d};`.
fn use_roots(tree: &UseTree) -> Vec<&Ident> {
    let mut pending = vec![tree];
    let mut roots = Vec::new();
    for _ in 0..USE_TREES_MAX {
        let Some(subtree) = pending.pop() else {
            return roots;
        };
        match subtree {
            UseTree::Path(path) => roots.push(&path.ident),
            UseTree::Name(name) => roots.push(&name.ident),
            UseTree::Rename(rename) => roots.push(&rename.ident),
            UseTree::Glob(_) => {}
            UseTree::Group(group) => pending.extend(&group.items),
        }
    }
    panic!("a `use` item has more than {USE_TREES_MAX} subtrees");
}

/// True for `ignore` written without a reason.
fn is_bare_ignore(meta: &syn::Meta) -> bool {
    matches!(meta, syn::Meta::Path(path) if path.is_ident("ignore"))
}

/// The attributes that `attribute` applies through `cfg_attr`, at any depth of nesting: `ignore`
/// in `#[cfg_attr(miri, ignore)]` and in `#[cfg_attr(miri, cfg_attr(unix, ignore))]`. Empty for
/// an attribute that is not a `cfg_attr`; a `cfg_attr` whose arguments do not parse adds nothing.
fn conditionally_applied(attribute: &Attribute) -> Vec<syn::Meta> {
    let mut pending: Vec<proc_macro2::TokenStream> = Vec::new();
    if let syn::Meta::List(list) = &attribute.meta
        && list.path.is_ident("cfg_attr")
    {
        pending.push(list.tokens.clone());
    }
    let mut applied = Vec::new();
    for _ in 0..CONDITIONAL_ATTRIBUTES_MAX {
        let Some(tokens) = pending.pop() else {
            return applied;
        };
        let parser = Punctuated::<syn::Meta, Comma>::parse_terminated;
        let Ok(arguments) = parser.parse2(tokens) else {
            continue;
        };
        // The first argument is the condition; the rest are the attributes it applies.
        for meta in arguments.into_iter().skip(1) {
            if let syn::Meta::List(inner) = &meta
                && inner.path.is_ident("cfg_attr")
            {
                pending.push(inner.tokens.clone());
            } else {
                applied.push(meta);
            }
        }
    }
    panic!("an attribute holds more than {CONDITIONAL_ATTRIBUTES_MAX} nested `cfg_attr`s");
}

/// Every identifier of a `use` tree: each path segment and each imported name, but not the
/// new name of a renamed import, which is local.
fn use_names(tree: &UseTree) -> Vec<&Ident> {
    let mut pending = vec![tree];
    let mut names = Vec::new();
    for _ in 0..USE_TREES_MAX {
        let Some(subtree) = pending.pop() else {
            return names;
        };
        match subtree {
            UseTree::Path(path) => {
                names.push(&path.ident);
                pending.push(&path.tree);
            }
            UseTree::Name(name) => names.push(&name.ident),
            UseTree::Rename(rename) => names.push(&rename.ident),
            UseTree::Glob(_) => {}
            UseTree::Group(group) => pending.extend(&group.items),
        }
    }
    panic!("a `use` item has more than {USE_TREES_MAX} subtrees");
}

/// The functions of `syn` that parse text or tokens into the type their generic argument
/// names, `syn::parse_str::<T>`, which may be a whole file, `syn::File`.
const SYN_GENERIC_PARSES: [&str; 3] = ["parse_str", "parse2", "parse"];

/// The paths in `sequence`, a macro's tokens with their fragments filled ([`fill_fragments`]),
/// that start at an identifier `syn`, or at `File` that no `::` precedes, as an expression
/// reads them: `syn::parse_file` in `assert!(syn::parse_file(t).is_ok())`, and
/// `syn::parse_str::<FRAGMENT>` in a `macro_rules!` body that wrote `syn::parse_str::<$t>`.
fn syn_paths(sequence: &[TokenTree]) -> Vec<syn::Path> {
    let mut found = Vec::new();
    for (index, tree) in sequence.iter().enumerate() {
        let colon_at = |back: usize| {
            let earlier = index.checked_sub(back).and_then(|position| sequence.get(position));
            earlier.is_some_and(|token| tokens::is_punct(token, ':'))
        };
        let after_colons = colon_at(1) && colon_at(2);
        let starts = matches!(tree, TokenTree::Ident(ident)
            if ident == "syn" || (ident == "File" && !after_colons));
        if starts {
            let rest: proc_macro2::TokenStream = sequence.iter().skip(index).cloned().collect();
            // Tokens that do not parse as a path, as in `syn::<`, name no function to check.
            let parsed = Parser::parse2(leading::<syn::ExprPath>, rest).ok();
            found.extend(parsed.map(|expression| expression.path));
        }
    }
    let started = |path: &syn::Path| {
        path.segments.first().is_some_and(|first| first.ident == "syn" || first.ident == "File")
    };
    assert!(found.iter().all(started), "each path starts where the walk found `syn` or `File`");
    found
}

/// The name that stands for a `macro_rules!` fragment such as `$t` in a macro's tokens, once
/// [`fill_fragments`] has put it there, so that the tokens around it parse. The type that a
/// fragment stands for is not known, so it may be `File` ([`is_file`]).
const FRAGMENT: &str = "macro_rules_fragment";

/// `sequence`, a macro's tokens, with each fragment, a `$` and the identifier after it,
/// replaced by the identifier [`FRAGMENT`].
fn fill_fragments(sequence: &[TokenTree]) -> Vec<TokenTree> {
    let mut filled: Vec<TokenTree> = Vec::with_capacity(sequence.len());
    for tree in sequence {
        let after_dollar = filled.last().is_some_and(|last| tokens::is_punct(last, '$'));
        if let TokenTree::Ident(name) = tree
            && after_dollar
        {
            let dollar = filled.pop();
            assert!(dollar.is_some_and(|last| tokens::is_punct(&last, '$')), "a fragment's `$`");
            filled.push(TokenTree::Ident(Ident::new(FRAGMENT, name.span())));
        } else {
            filled.push(tree.clone());
        }
    }
    assert!(filled.len() <= sequence.len(), "filling a fragment drops its `$`");
    filled
}

/// A `T` parsed from the start of `input`, the rest read as tokens: a probe of a macro's
/// tokens at one of them.
fn leading<T: Parse>(input: ParseStream<'_>) -> syn::Result<T> {
    let parsed = input.parse()?;
    input.parse::<proc_macro2::TokenStream>().map(|_rest| parsed)
}

/// The spans of the parses in `sequence`, a macro's tokens with their fragments filled, that
/// an expression, a statement or a function writes as a method, a qualified path, an
/// annotated `let` or an untyped parse in a function that returns `File`:
/// `input.parse::<syn::File>()` and `<syn::File as Parse>::parse` in `assert!(…)`, or
/// `input.parse::<$t>()` and `let file: syn::File = input.parse()?;` in a `macro_rules!`
/// body. A method is read from its name, `parse` after a `.`, a qualified path from each `<`,
/// a statement from each `let` and a function from each `fn`.
fn macro_parse_calls(sequence: &[TokenTree]) -> Vec<Span> {
    let mut found = Vec::new();
    for (index, tree) in sequence.iter().enumerate() {
        let rest = |start: usize| sequence.iter().skip(start).cloned().collect();
        let after_dot = index.checked_sub(1).and_then(|before| sequence.get(before));
        match tree {
            TokenTree::Ident(name)
                if name == "parse" && after_dot.is_some_and(|dot| tokens::is_punct(dot, '.')) =>
            {
                let arguments = Parser::parse2(leading, rest(index + 1));
                if arguments.is_ok_and(|named| turbofish_names_file(&named)) {
                    found.push(name.span());
                }
            }
            TokenTree::Punct(open) if open.as_char() == '<' => {
                let path = Parser::parse2(leading, rest(index));
                if path.is_ok_and(|parsed| is_qualified_file_parse(&parsed)) {
                    found.push(open.span());
                }
            }
            TokenTree::Ident(keyword) if keyword == "let" => {
                if let Ok(syn::Stmt::Local(local)) = Parser::parse2(leading, rest(index)) {
                    found.extend(annotated_parse(&local));
                }
            }
            TokenTree::Ident(keyword) if keyword == "fn" => {
                let function = Parser::parse2(leading::<syn::ItemFn>, rest(index));
                if let Ok(read) = function
                    && returns_file(&read.sig.output)
                {
                    found.extend(untyped_parses_in_block(&read.block));
                }
            }
            TokenTree::Group(_)
            | TokenTree::Ident(_)
            | TokenTree::Punct(_)
            | TokenTree::Literal(_) => {}
        }
    }
    found
}

/// True for a turbofish whose first generic argument is a type that may be `File`, as in
/// `input.parse::<syn::File>()`.
fn turbofish_names_file(arguments: &syn::AngleBracketedGenericArguments) -> bool {
    matches!(arguments.args.first(), Some(syn::GenericArgument::Type(named)) if is_file(named))
}

/// True for a qualified path to the function `parse` of a type that may be `File`:
/// `<syn::File>::parse` or `<syn::File as Parse>::parse`.
fn is_qualified_file_parse(node: &syn::ExprPath) -> bool {
    let of_file = node.qself.as_ref().is_some_and(|qself| is_file(&qself.ty));
    of_file && node.path.segments.last().is_some_and(|last| last.ident == "parse")
}

/// True for a type that may be `File`: one whose last segment is `File`, `syn::File` or an
/// imported `File`, or a `macro_rules!` fragment, [`FRAGMENT`], whose type is not known.
fn is_file(named: &Type) -> bool {
    let Type::Path(path) = named else {
        return false;
    };
    path.path.segments.last().is_some_and(|last| last.ident == "File" || last.ident == FRAGMENT)
}

/// True for a path that ends in `File`, unless `std` qualifies it, as in `std::fs::File`, or
/// in a fragment ([`FRAGMENT`]) that may stand for it.
fn names_file(path: &syn::Path) -> bool {
    let of_std = path.segments.first().is_some_and(|first| first.ident == "std");
    (last_segment_is(path, "File") && !of_std) || last_segment_is(path, FRAGMENT)
}

/// True for a type that leaves a part to inference, `_` at any depth, as `syn::Result<_>` does.
fn leaves_part_to_inference(node: &Type) -> bool {
    let mut finder = InferFinder { found: false };
    finder.visit_type(node);
    finder.found
}

/// Finds `_` in a type.
struct InferFinder {
    /// True once a `_` is found.
    found: bool,
}

impl<'ast> Visit<'ast> for InferFinder {
    fn visit_type_infer(&mut self, _node: &'ast syn::TypeInfer) {
        self.found = true;
    }
}

/// The span of the type of `local`, a `let`, if it mentions `File` and its value calls an
/// untyped parse ([`UntypedParseFinder`]), whose type the annotation names:
/// `let file: syn::File = input.parse()?;`.
fn annotated_parse(local: &syn::Local) -> Option<Span> {
    let syn::Pat::Type(annotated) = &local.pat else {
        return None;
    };
    let init = local.init.as_ref()?;
    let parses = type_mentions_file(&annotated.ty) && !untyped_parses(&init.expr).is_empty();
    parses.then(|| annotated.ty.span())
}

/// True for a return type, `output`, that mentions `File`, which may give an untyped parse
/// in the body its type: `fn read(input: ParseStream<'_>) -> syn::Result<syn::File> {
/// input.parse() }`.
fn returns_file(output: &syn::ReturnType) -> bool {
    matches!(output, syn::ReturnType::Type(_, returned) if type_mentions_file(returned))
}

/// True for a type that mentions `File` anywhere, as in `syn::File` or `syn::Result<File>`, or
/// a fragment.
fn type_mentions_file(node: &Type) -> bool {
    let mut finder = PathFinder { matches: names_file, found: false };
    finder.visit_type(node);
    finder.found
}

/// The spans of the untyped parses ([`UntypedParseFinder`]) in `block`.
fn untyped_parses_in_block(block: &Block) -> Vec<Span> {
    let mut finder = UntypedParseFinder { found: Vec::new() };
    finder.visit_block(block);
    finder.found
}

/// True for a method's turbofish, `turbofish`, that leaves its type to inference: none, or
/// `::<_>`.
fn leaves_type_to_inference(turbofish: Option<&syn::AngleBracketedGenericArguments>) -> bool {
    turbofish.is_none_or(|arguments| {
        matches!(arguments.args.first(), Some(syn::GenericArgument::Type(Type::Infer(_))))
    })
}

/// The spans of the untyped parses ([`UntypedParseFinder`]) in `sequence`, a macro's tokens:
/// a `parse` after a `.` whose turbofish, if any, leaves its type to inference, and
/// `Parse::parse` or `<_ as Parse>::parse`, not a qualified path that names its type, as in
/// `<syn::Expr as Parse>::parse`.
/// A turbofish that does not parse, as with a fragment, `::<$t>`, names no type.
fn untyped_macro_parses(sequence: &[TokenTree]) -> Vec<Span> {
    let mut found = Vec::new();
    for (index, tree) in sequence.iter().enumerate() {
        let rest = |start: usize| sequence.iter().skip(start).cloned().collect();
        let after_dot = index.checked_sub(1).and_then(|before| sequence.get(before));
        match tree {
            TokenTree::Ident(name)
                if name == "parse" && after_dot.is_some_and(|dot| tokens::is_punct(dot, '.')) =>
            {
                let turbofish = Parser::parse2(leading, rest(index + 1)).ok();
                if leaves_type_to_inference(turbofish.as_ref()) {
                    found.push(name.span());
                }
            }
            TokenTree::Ident(name) if name == "Parse" => {
                let path = Parser::parse2(leading, rest(index));
                if path.is_ok_and(|parsed| is_untyped_trait_parse(&parsed)) {
                    found.push(name.span());
                }
            }
            TokenTree::Punct(open) if open.as_char() == '<' => {
                let path = Parser::parse2(leading, rest(index));
                if path.is_ok_and(|parsed| is_untyped_trait_parse(&parsed)) {
                    found.push(open.span());
                }
            }
            TokenTree::Group(_)
            | TokenTree::Ident(_)
            | TokenTree::Punct(_)
            | TokenTree::Literal(_) => {}
        }
    }
    found
}

/// True for the trait's function with its type left to inference: `Parse::parse`,
/// `syn::parse::Parse::parse` or `<_ as Parse>::parse`, not `<syn::Expr as Parse>::parse`.
fn is_untyped_trait_parse(node: &syn::ExprPath) -> bool {
    let mut reversed = node.path.segments.iter().rev();
    let of_trait = matches!((reversed.next(), reversed.next()), (Some(last), Some(owner))
        if last.ident == "parse" && owner.ident == "Parse");
    let inferred = node.qself.as_ref().is_none_or(|qself| matches!(*qself.ty, Type::Infer(_)));
    of_trait && inferred
}

/// The spans of the untyped parses ([`UntypedParseFinder`]) in `node`.
fn untyped_parses(node: &Expr) -> Vec<Span> {
    let mut finder = UntypedParseFinder { found: Vec::new() };
    finder.visit_expr(node);
    finder.found
}

/// Finds the parses whose type is left to inference, outside the closures, items and `let`s
/// annotated with a whole type, no `_` in it, inside, though a macro's tokens are read whole,
/// closures and `let`s included:
/// a method `parse` without a turbofish or with `::<_>`, as in `input.parse()?`,
/// `input.parse::<_>()?` or `input.parse().map_err(wrap)?`, and the trait's function,
/// `Parse::parse(input)` or `<_ as Parse>::parse(input)`. A `let` or a return type that names
/// `File` gives such a parse its type.
struct UntypedParseFinder {
    /// The spans of the parses found.
    found: Vec<Span>,
}

impl<'ast> Visit<'ast> for UntypedParseFinder {
    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        if node.method == "parse" && leaves_type_to_inference(node.turbofish.as_ref()) {
            self.found.push(node.method.span());
        }
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_path(&mut self, node: &'ast syn::ExprPath) {
        if is_untyped_trait_parse(node) {
            self.found.push(node.span());
        }
        // No walk into the path: it holds an expression only in a const context, a const
        // generic argument or an array length, which runs at compile time, where no parse of a
        // file can.
    }

    // A closure or an item inside has its own return type, which its own check reads, and
    // a `let` annotated with a whole type, no `_` in it, types its value, which
    // [`annotated_parse`] reads.
    fn visit_expr_closure(&mut self, _node: &'ast syn::ExprClosure) {}

    fn visit_local(&mut self, node: &'ast syn::Local) {
        let typed = matches!(&node.pat, syn::Pat::Type(annotated)
            if !leaves_part_to_inference(&annotated.ty));
        if !typed {
            visit::visit_local(self, node);
        }
    }

    // `Ok(id!(input.parse()?))`: a macro's arguments stay tokens, read here whole, closures
    // and `let`s included.
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        for sequence in tokens::sequences(node.tokens.clone()) {
            self.found.extend(untyped_macro_parses(&sequence));
        }
    }

    fn visit_item(&mut self, _node: &'ast syn::Item) {}
}

/// True for `syn::parse_file`, and for `syn::parse_str`, `syn::parse2` or `syn::parse` unless
/// its first generic argument names a type other than `File`: `syn::parse_str::<syn::File>`,
/// and `syn::parse_str` or `syn::parse_str::<_>`, with the type left to inference, may parse
/// the text of a whole file. Also true for a path that ends in `File::parse`, the parser that
/// `Parser::parse_str(syn::File::parse, text)` runs on a whole file.
fn is_unbounded_parse(path: &syn::Path) -> bool {
    let mut reversed = path.segments.iter().rev();
    if let (Some(last), Some(owner)) = (reversed.next(), reversed.next())
        && last.ident == "parse"
        && owner.ident == "File"
    {
        return true;
    }
    let mut segments = path.segments.iter();
    let (Some(first), Some(last), None) = (segments.next(), segments.next(), segments.next())
    else {
        return false;
    };
    if first.ident != "syn" {
        return false;
    }
    if last.ident == "parse_file" {
        return true;
    }
    if !SYN_GENERIC_PARSES.iter().any(|name| last.ident == name) {
        return false;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &last.arguments else {
        return true;
    };
    let Some(syn::GenericArgument::Type(named @ Type::Path(_))) = arguments.args.first() else {
        return true;
    };
    is_file(named)
}

/// The spans of the imports in `tree`, the rest of a `use syn::…`, that would let a call by the
/// bare name parse a whole file unseen: `parse_file`, and `parse_str` and `parse2` with the type
/// left to inference, alone, in a group or renamed, and the glob `*`. A group inside the group
/// is not read.
fn parse_imports(tree: &UseTree) -> Vec<Span> {
    let items: Vec<&UseTree> = match tree {
        UseTree::Group(group) => group.items.iter().collect(),
        UseTree::Path(_) | UseTree::Name(_) | UseTree::Rename(_) | UseTree::Glob(_) => vec![tree],
    };
    let spans: Vec<Span> = items
        .into_iter()
        .filter_map(|item| match item {
            UseTree::Name(name) => is_parse_name(&name.ident).then(|| name.ident.span()),
            UseTree::Rename(rename) => is_parse_name(&rename.ident).then(|| rename.ident.span()),
            UseTree::Glob(glob) => Some(glob.star_token.span),
            UseTree::Path(_) | UseTree::Group(_) => None,
        })
        .collect();
    spans
}

/// The spans of the renames of `File` in `tree`, the rest of a `use syn::…`: `File as Parsed`,
/// alone or in a group. A group inside the group is not read.
fn file_renames(tree: &UseTree) -> Vec<Span> {
    let items: Vec<&UseTree> = match tree {
        UseTree::Group(group) => group.items.iter().collect(),
        UseTree::Path(_) | UseTree::Name(_) | UseTree::Rename(_) | UseTree::Glob(_) => vec![tree],
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            UseTree::Rename(rename) if rename.ident == "File" => Some(rename.ident.span()),
            UseTree::Path(_)
            | UseTree::Name(_)
            | UseTree::Rename(_)
            | UseTree::Glob(_)
            | UseTree::Group(_) => None,
        })
        .collect()
}

/// True for the functions of `syn` that may parse a whole file when called by a bare name.
fn is_parse_name(ident: &Ident) -> bool {
    matches!(ident.to_string().as_str(), "parse_file" | "parse_str" | "parse2")
}

/// True for a value in `(0, MAGIC_TOLERANCE_MAX]`. A literal carries no sign, so `-1.0e-12` is
/// seen as `1.0e-12`, and zero is exempt.
fn is_tolerance(value: f64) -> bool {
    value > 0.0 && value <= MAGIC_TOLERANCE_MAX
}

/// True for any visibility written out, `pub(crate)` and `pub(super)` among them.
fn is_public(visibility: &Visibility) -> bool {
    !matches!(visibility, Visibility::Inherited)
}

/// True if the last segment of `path` is `name`, so `Vec` and `std::vec::Vec` both match.
fn last_segment_is(path: &syn::Path, name: &str) -> bool {
    path.segments.last().is_some_and(|segment| segment.ident == name)
}

/// True if one of `attributes` has the single-segment path `name`, such as `test`.
fn has_attribute(attributes: &[Attribute], name: &str) -> bool {
    attributes.iter().any(|attribute| attribute.path().is_ident(name))
}

/// True for `/// ...` or `#[doc = "..."]`. `#[doc(hidden)]` documents nothing.
fn has_doc_comment(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("doc") && attribute.meta.require_name_value().is_ok()
    })
}

/// True if one of `attributes` is a `#[cfg(..)]` that names `test`.
pub(super) fn is_test_only(attributes: &[Attribute]) -> bool {
    attributes.iter().filter(|attribute| attribute.path().is_ident("cfg")).any(|attribute| {
        let mut found = false;
        let parsed = attribute.parse_nested_meta(|meta| {
            found |= meta.path.is_ident("test");
            Ok(())
        });
        parsed.is_ok() && found
    })
}

/// True for a `#[derive(..)]` that names `Default`, by any path.
fn derives_default(attribute: &Attribute) -> bool {
    if !attribute.path().is_ident("derive") {
        return false;
    }
    let mut found = false;
    let parsed = attribute.parse_nested_meta(|meta| {
        found |= last_segment_is(&meta.path, "Default");
        Ok(())
    });
    parsed.is_ok() && found
}

// The `float-eq-in-eq-fn` rule. Clippy's `float_cmp` is silent in a function named `eq`, `ne`
// or `is_nan`, or whose name starts with `eq_` or ends with `_eq` (ADR-0006, Known gaps). Tidy
// has no types, so a float operand is recognised by its syntax alone.

/// Function names, besides those that contain `eq`, that the rule checks: `float_cmp` is
/// silent in them too.
const FLOAT_CMP_SILENT_NAMES: [&str; 2] = ["ne", "is_nan"];

/// The float types a parameter can be declared with.
const FLOAT_TYPES: [&str; 2] = ["f32", "f64"];

/// The associated constants of `f32` and `f64` that are floats themselves.
const FLOAT_CONSTANTS: [&str; 7] =
    ["EPSILON", "INFINITY", "MAX", "MIN", "MIN_POSITIVE", "NAN", "NEG_INFINITY"];

/// Upper bound on the wrappers peeled off an operand or a parameter type.
const FLOAT_WRAPPERS_MAX: u32 = 64;

impl Visitor<'_> {
    /// Reports `==` and `!=` with a float operand in a function where `float_cmp` is silent.
    fn check_float_equality(&mut self, function: &Function<'_>) {
        let name = function.signature.ident.to_string();
        let is_test = self.in_test_code() || has_attribute(function.attributes, "test");
        if !self.scope.is_nami() || is_test || !float_cmp_is_silent_in(&name) {
            return;
        }
        let mut finder = FloatEqualityFinder { floats: Vec::new(), found: Vec::new() };
        for input in &function.signature.inputs {
            if let syn::FnArg::Typed(typed) = input {
                finder.bind_typed(typed);
            }
        }
        finder.visit_block(function.block);
        for (span, operator) in finder.found {
            let message = format!(
                "`{operator}` between floats in function `{name}`, where clippy's `float_cmp` \
                 is silent; compare against a named tolerance. This rule is stricter than \
                 clippy on purpose and reports `== 0.0` too: test an exact zero with \
                 `classify() == FpCategory::Zero`, and a bitwise check with `to_bits()`, and \
                 say which it is (TIGER_STYLE.md, Floating point)"
            );
            self.report(span, "float-eq-in-eq-fn", message);
        }
    }
}

/// Finds `==` and `!=` with a float operand in one function body, closures included. Nested
/// items are left to the visitor, which checks each function under its own name.
struct FloatEqualityFinder {
    /// The names in scope that are declared as floats: parameters and `let` bindings.
    floats: Vec<Ident>,
    /// The span and spelling of every offending operator.
    found: Vec<(Span, &'static str)>,
}

impl FloatEqualityFinder {
    /// Binds the names of a pattern: every name it binds stops being a float, and a single name
    /// declared `f32` or `f64` (or a reference to one) becomes one.
    fn bind(&mut self, pattern: &syn::Pat) {
        if let syn::Pat::Type(typed) = pattern {
            self.bind_typed(typed);
        } else {
            self.unbind(pattern);
        }
    }

    /// Binds a pattern with a type: its names stop being floats, and a single name becomes one
    /// if the type is a float type as [`is_float_type`] reads it, arrays and slices included.
    fn bind_typed(&mut self, typed: &syn::PatType) {
        self.unbind(&typed.pat);
        if let syn::Pat::Ident(pattern) = &*typed.pat
            && is_float_type(&typed.ty)
        {
            self.floats.push(pattern.ident.clone());
        }
    }

    /// Every name that `pattern` binds stops being a float.
    fn unbind(&mut self, pattern: &syn::Pat) {
        let mut bindings = BindingCollector { names: Vec::new() };
        bindings.visit_pat(pattern);
        self.floats.retain(|float| !bindings.names.contains(float));
    }

    /// Visits one statement of a block. A `let` binds after its initialiser, which still sees
    /// the names it rebinds.
    fn visit_statement(&mut self, statement: &syn::Stmt) {
        if let syn::Stmt::Local(local) = statement {
            if let Some(init) = &local.init {
                self.visit_local_init(init);
            }
            self.bind(&local.pat);
        } else {
            self.visit_stmt(statement);
        }
    }

    /// Visits a scope that binds `patterns`; the bindings end with the scope.
    fn in_scope(&mut self, patterns: &[&syn::Pat], visit_scope: impl FnOnce(&mut Self)) {
        let outer = self.floats.clone();
        for pattern in patterns {
            self.bind(pattern);
        }
        visit_scope(self);
        self.floats = outer;
    }
}

/// Collects every name that a pattern binds.
struct BindingCollector {
    /// The names bound, in the order the pattern binds them.
    names: Vec<Ident>,
}

impl<'ast> Visit<'ast> for BindingCollector {
    fn visit_pat_ident(&mut self, node: &'ast syn::PatIdent) {
        self.names.push(node.ident.clone());
        visit::visit_pat_ident(self, node);
    }

    // An expression in a pattern, such as a guard or a range bound, binds nothing.
    fn visit_expr(&mut self, _node: &'ast Expr) {}
}

impl<'ast> Visit<'ast> for FloatEqualityFinder {
    // A `let` binds from the next statement to the end of the block.
    fn visit_block(&mut self, node: &'ast Block) {
        self.in_scope(&[], |finder| {
            for statement in &node.stmts {
                finder.visit_statement(statement);
            }
        });
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        let patterns: Vec<&syn::Pat> = node.inputs.iter().collect();
        self.in_scope(&patterns, |finder| finder.visit_expr(&node.body));
    }

    // The guard is part of the pattern (`Pat::Guard`), so it sees the arm's bindings too.
    fn visit_arm(&mut self, node: &'ast syn::Arm) {
        self.in_scope(&[&node.pat], |finder| visit::visit_arm(finder, node));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.visit_expr(&node.expr);
        self.in_scope(&[&node.pat], |finder| finder.visit_block(&node.body));
    }

    fn visit_expr_binary(&mut self, node: &'ast syn::ExprBinary) {
        let operator = if matches!(node.op, syn::BinOp::Eq(_)) {
            Some("==")
        } else if matches!(node.op, syn::BinOp::Ne(_)) {
            Some("!=")
        } else {
            None
        };
        let floats = &self.floats;
        let has_float =
            is_float_operand(&node.left, floats) || is_float_operand(&node.right, floats);
        if let Some(spelled) = operator
            && has_float
        {
            self.found.push((node.op.span(), spelled));
        }
        visit::visit_expr_binary(self, node);
    }

    fn visit_item(&mut self, _node: &'ast syn::Item) {}
}

/// True for a function name in which clippy's `float_cmp` reports nothing. Every name that
/// contains `eq` is included, a superset of clippy's `eq`, `eq_*` and `*_eq`.
fn float_cmp_is_silent_in(name: &str) -> bool {
    name.contains("eq") || FLOAT_CMP_SILENT_NAMES.contains(&name)
}

/// True for `f32` or `f64` under references, parentheses, arrays and slices: `&[f64; NVAR]`,
/// nami's state, is a float type here.
fn is_float_type(written: &Type) -> bool {
    let mut declared = written;
    for _ in 0..FLOAT_WRAPPERS_MAX {
        if let Type::Reference(reference) = declared {
            declared = &reference.elem;
        } else if let Type::Array(array) = declared {
            declared = &array.elem;
        } else if let Type::Slice(slice) = declared {
            declared = &slice.elem;
        } else if let Type::Paren(paren) = declared {
            declared = &paren.elem;
        } else if let Type::Group(group) = declared {
            declared = &group.elem;
        } else {
            return matches!(declared, Type::Path(path) if path.qself.is_none()
                && FLOAT_TYPES.iter().any(|float| path.path.is_ident(float)));
        }
    }
    panic!("a type is wrapped in more than {FLOAT_WRAPPERS_MAX} references, arrays or parentheses");
}

/// True for `1.5`, `1e3` and `1.0_f32`, and for an integer with a float suffix such as `1f64`,
/// which `syn` reads as an integer literal.
fn is_float_literal(literal: &syn::Lit) -> bool {
    matches!(literal, syn::Lit::Float(_))
        || matches!(literal, syn::Lit::Int(integer) if FLOAT_TYPES.contains(&integer.suffix()))
}

/// True for a float name in scope, or a float constant such as `f64::NAN` or
/// `core::f32::INFINITY`.
fn is_float_path(path: &syn::Path, floats: &[Ident]) -> bool {
    let names: Vec<&Ident> = path.segments.iter().map(|segment| &segment.ident).collect();
    let is_constant = matches!(names.as_slice(), [.., float, constant]
        if FLOAT_TYPES.iter().any(|name| *float == name)
            && FLOAT_CONSTANTS.iter().any(|name| *constant == name));
    is_constant || floats.iter().any(|float| path.is_ident(float))
}

/// True for an operand that is a float by its syntax: a float literal, a float constant, a cast
/// to a float type, or a name in `floats`, under parentheses, references, negation,
/// dereference and indexing.
fn is_float_operand(written: &Expr, floats: &[Ident]) -> bool {
    let mut operand = written;
    for _ in 0..FLOAT_WRAPPERS_MAX {
        if let Expr::Paren(paren) = operand {
            operand = &paren.expr;
        } else if let Expr::Group(group) = operand {
            operand = &group.expr;
        } else if let Expr::Reference(reference) = operand {
            operand = &reference.expr;
        } else if let Expr::Unary(unary) = operand {
            operand = &unary.expr;
        } else if let Expr::Index(index) = operand {
            operand = &index.expr;
        } else if let Expr::Lit(literal) = operand {
            return is_float_literal(&literal.lit);
        } else if let Expr::Cast(cast) = operand {
            return is_float_type(&cast.ty);
        } else {
            return matches!(operand, Expr::Path(path) if path.qself.is_none()
                && is_float_path(&path.path, floats));
        }
    }
    panic!("an operand is wrapped in more than {FLOAT_WRAPPERS_MAX} operators or parentheses");
}

/// Reports every `async` closure in `file`, test code included, at the path of the file that
/// `visitor` checks. `syn` does not parse macro arguments, so one written inside a macro call
/// is not seen.
fn async_closures(visitor: &Visitor<'_>, file: &syn::File) -> Vec<Violation> {
    let path = visitor.path;
    let mut finder = AsyncClosureFinder { lines: Vec::new() };
    finder.visit_file(file);
    let message = "async closures are banned; write a plain closure that runs to completion \
                   (TIGER_STYLE.md, Control flow)";
    let mut violations = Vec::new();
    for line in &finder.lines {
        assert!(*line > 0, "a closure's `async` keyword lies on a line of the file");
        violations.push(Violation::new(path, *line, "async-closure", message));
    }
    assert!(finder.lines.is_sorted(), "syn visits the closures in source order");
    violations
}

/// Collects the line of each `async` closure's `async` keyword.
struct AsyncClosureFinder {
    /// The lines found, in source order.
    lines: Vec<u32>,
}

impl<'ast> Visit<'ast> for AsyncClosureFinder {
    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        if let Some(asyncness) = &node.asyncness {
            self.lines.push(line_of(asyncness.span));
        }
        visit::visit_expr_closure(self, node);
    }
}

/// The directory of the lint library, whose lists [`lint_library_order`] keeps sorted.
const LINT_LIBRARY: &str = "lints/src";

/// The macros that declare a lint, by the last segment of their path.
const LINT_DECLARING_MACROS: [&str; 2] = ["declare_lint", "declare_tool_lint"];

/// The macro that declares a lint pass, by the last segment of its path.
const LINT_PASS_MACRO: &str = "declare_lint_pass";

/// The traits that a lint pass implements, by the last segment of their path.
const LINT_PASS_TRAITS: [&str; 2] = ["EarlyLintPass", "LateLintPass"];

/// The function that dylint calls, and the method of it that registers lints.
const LINT_REGISTRATION: &str = "register_lints";

/// The methods that register a lint pass.
const LINT_PASS_REGISTRATIONS: [&str; 2] = ["register_early_lint_pass", "register_late_lint_pass"];

/// The file name of the lint library's root, whose inner doc comment lists the lints.
const LINT_LIBRARY_ROOT: &str = "lib.rs";

/// The start of an item of the root's list of lints, in its inner doc comment, before the
/// lint's name in backticks.
const LINT_DOC_ITEM: &str = "- `";

/// One sorted list of the lint library: what it holds, and each entry's name and line.
struct LintLibraryList {
    /// What the list holds, in the plural that the messages use, such as `lint declarations`.
    holds: &'static str,
    /// Each entry's name and line, in source order.
    entries: Vec<(String, u32)>,
}

/// What the lint library holds in the lists that [`lint_library_order`] keeps sorted.
struct LintLibrary {
    /// The documented lints, the lint declarations, the lint pass declarations, the lint pass
    /// `impl`s, the registered lints and the registered lint passes, in that order.
    lists: [LintLibraryList; 6],
    /// The `register_lints` calls that name more than one lint: their first name and line.
    shared_registrations: Vec<(String, u32)>,
}

/// Reports, in a file of the lint library, each entry of a list whose name does not sort after
/// the entry before it, and each `register_lints` call that names more than one lint. The lists
/// are the items of the inner doc comment's lint list, the lint declarations, the
/// `declare_lint_pass!` items, the lint pass `impl`s, and in the function `register_lints` the
/// lints its `register_lints` calls name, in order across calls, and the passes it registers.
/// Two pull requests that each add a lint then insert at different places, and git merges them.
fn lint_library_order(visitor: &Visitor<'_>, file: &syn::File) -> Vec<Violation> {
    let path = visitor.path;
    let mut violations = Vec::new();
    if !path.starts_with(LINT_LIBRARY) {
        return violations;
    }
    let library = lint_library(file, path);
    for list in &library.lists {
        let in_source_order = list.entries.is_sorted_by_key(|(_, line)| *line);
        assert!(in_source_order, "the {} are read in source order", list.holds);
        for pair in list.entries.windows(2) {
            let [(before, _), (name, line)] = pair else {
                panic!("`windows(2)` yields pairs");
            };
            let (before_key, key) = (sort_key(before), sort_key(name));
            let message = match before_key.cmp(&key) {
                cmp::Ordering::Less => continue,
                cmp::Ordering::Equal => format!(
                    "`{name}` repeats `{before}` among the lint library's {}; remove one of \
                     them, so that each lint has one line in each list (ADR-0022)",
                    list.holds
                ),
                cmp::Ordering::Greater => format!(
                    "`{name}` is out of order among the lint library's {}: it sorts before \
                     `{before}`; move it to its place by name, so that pull requests that add \
                     lints whose names sort apart edit different lines (ADR-0022)",
                    list.holds
                ),
            };
            violations.push(Violation::new(path, *line, "lint-library-order", message));
        }
    }
    for (first, line) in &library.shared_registrations {
        let message = format!(
            "this `register_lints` call names `{first}` and more lints; give each lint its own \
             `register_lints(&[NAME]);` statement, so that a new lint adds a statement instead \
             of editing a shared one (ADR-0022)"
        );
        violations.push(Violation::new(path, *line, "lint-library-order", message));
    }
    violations
}

/// The key that the lint library's lists sort by: the name in lower case without underscores,
/// so that `NAMI_FLOAT_REDUCTION`, `NamiFloatReduction` and `nami_float_reduction` sort alike.
fn sort_key(name: &str) -> String {
    let key: String = name
        .chars()
        .filter(|&character| character != '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    key
}

/// The lists of the lint library that [`lint_library_order`] keeps sorted, read from `file`,
/// which lies at `location`.
fn lint_library(file: &syn::File, location: &Path) -> LintLibrary {
    let is_root = location.file_name().is_some_and(|name| name == LINT_LIBRARY_ROOT);
    let list = |holds| LintLibraryList { holds, entries: Vec::new() };
    let [mut documented, mut lints, mut passes, mut impls, mut registered, mut pass_registered] = [
        list("documented lints"),
        list("lint declarations"),
        list("lint pass declarations"),
        list("lint pass `impl`s"),
        list("registered lints"),
        list("registered lint passes"),
    ];
    if is_root {
        documented.entries.extend(file.attrs.iter().filter_map(documented_lint));
    }
    let mut shared_registrations = Vec::new();
    for item in &file.items {
        if let syn::Item::Macro(invocation) = item {
            let path = &invocation.mac.path;
            let macro_name = path.segments.last().map(|last| last.ident.to_string());
            let tokens: Vec<TokenTree> = invocation.mac.tokens.clone().into_iter().collect();
            if macro_name.as_deref() == Some(LINT_PASS_MACRO) {
                passes.entries.extend(tokens.iter().find_map(identifier).map(named));
            } else if macro_name.is_some_and(|name| LINT_DECLARING_MACROS.contains(&&*name)) {
                lints.entries.extend(declared_lint(&tokens));
            } else {
                // Any other macro declares nothing that these lists hold.
            }
        } else if let syn::Item::Impl(implementation) = item {
            impls.entries.extend(lint_pass_impl(implementation));
        } else if let syn::Item::Fn(function) = item
            && function.sig.ident == LINT_REGISTRATION
        {
            let lists = [&mut registered, &mut pass_registered];
            read_registrations(function, lists, &mut shared_registrations);
        } else {
            // Any other item belongs to no list.
        }
    }
    let lists = [documented, lints, passes, impls, registered, pass_registered];
    LintLibrary { lists, shared_registrations }
}

/// The lint that `attribute` names, if it is a line `//! - `name`: ...` of an inner doc comment.
fn documented_lint(attribute: &Attribute) -> Option<(String, u32)> {
    let syn::Meta::NameValue(pair) = &attribute.meta else {
        return None;
    };
    let Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) = &pair.value else {
        return None;
    };
    if !pair.path.is_ident("doc") {
        return None;
    }
    let value = text.value();
    let (name, _) = value.trim_start().strip_prefix(LINT_DOC_ITEM)?.split_once('`')?;
    let line = line_of(attribute.span());
    assert!(line > 0, "a doc comment lies on a line of the file");
    Some((name.to_owned(), line))
}

/// Adds the lints and the passes that the statements of `function` register, in order, to
/// `lints` and `passes`, and each call that registers more than one lint to `shared`.
fn read_registrations(
    function: &syn::ItemFn,
    [lints, passes]: [&mut LintLibraryList; 2],
    shared: &mut Vec<(String, u32)>,
) {
    assert_eq!(function.sig.ident, LINT_REGISTRATION, "only dylint's entry point registers");
    for statement in &function.block.stmts {
        let syn::Stmt::Expr(Expr::MethodCall(call), _) = statement else {
            continue;
        };
        let [argument] = call.args.iter().collect::<Vec<_>>()[..] else {
            continue;
        };
        if call.method == LINT_REGISTRATION {
            let names = registered_lints(argument);
            if let [first, _, ..] = &names[..] {
                shared.push(first.clone());
            }
            lints.entries.extend(names);
        } else if LINT_PASS_REGISTRATIONS.iter().any(|method| call.method == method) {
            passes.entries.extend(registered_pass(argument));
        } else {
            // Any other call registers nothing.
        }
    }
}

/// The name and line of `ident`.
fn named(ident: &Ident) -> (String, u32) {
    let line = line_of(ident.span());
    assert!(line > 0, "an identifier of the file lies on one of its lines");
    (ident.to_string(), line)
}

/// The lint that the arguments `tokens` of a declaring macro declare: the last identifier
/// between the first top-level `pub` and the comma after it, so `NAME` in `pub NAME, ..` and in
/// `pub tool::NAME, ..`.
fn declared_lint(tokens: &[TokenTree]) -> Option<(String, u32)> {
    let is_pub = |token: &&TokenTree| identifier(token).is_some_and(|ident| ident == "pub");
    let after = tokens.iter().skip_while(|token| !is_pub(token)).skip(1);
    let path = after.take_while(|token| !tokens::is_punct(token, ','));
    path.filter_map(identifier).last().map(named)
}

/// The identifier that `token` is, if it is one.
fn identifier(token: &TokenTree) -> Option<&Ident> {
    match token {
        TokenTree::Ident(ident) => Some(ident),
        TokenTree::Group(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => None,
    }
}

/// The type that `item` implements a lint pass trait for, if it does.
fn lint_pass_impl(item: &syn::ItemImpl) -> Option<(String, u32)> {
    let (trait_path, _) = item.trait_.as_ref()?;
    let trait_name = &trait_path.segments.last()?.ident;
    if !LINT_PASS_TRAITS.iter().any(|known| trait_name == known) {
        return None;
    }
    let Type::Path(self_type) = &*item.self_ty else {
        return None;
    };
    self_type.path.segments.last().map(|last| named(&last.ident))
}

/// The lints that `argument`, the argument `&[NAME, ..]` of a `register_lints` call, names.
fn registered_lints(argument: &Expr) -> Vec<(String, u32)> {
    let Expr::Reference(reference) = argument else {
        return Vec::new();
    };
    let Expr::Array(array) = &*reference.expr else {
        return Vec::new();
    };
    let names: Vec<(String, u32)> = array
        .elems
        .iter()
        .filter_map(|element| {
            let Expr::Path(path) = element else {
                return None;
            };
            path.path.segments.last().map(|last| named(&last.ident))
        })
        .collect();
    names
}

/// The pass that `argument`, such as `Box::new(|_| Box::new(Pass))`, registers: the last path
/// of one segment in it.
fn registered_pass(argument: &Expr) -> Option<(String, u32)> {
    let mut finder = SingleSegmentPaths { found: Vec::new() };
    finder.visit_expr(argument);
    finder.found.last().map(named)
}

/// Collects every path of one segment in an expression, such as the pass in a registration.
struct SingleSegmentPaths {
    /// The identifiers of those paths, in the order the visit meets them.
    found: Vec<Ident>,
}

impl<'ast> Visit<'ast> for SingleSegmentPaths {
    fn visit_expr_path(&mut self, node: &'ast syn::ExprPath) {
        if let [segment] = node.path.segments.iter().collect::<Vec<_>>()[..] {
            self.found.push(segment.ident.clone());
        }
        visit::visit_expr_path(self, node);
    }
}

/// The abbreviations that `TIGER_STYLE.md`, Naming, forbids, each with what to write instead;
/// an empty replacement marks a vague word, for which the message asks what the value holds.
/// `abbreviation` alone reports them, as segments of any name the code declares: clippy's
/// `disallowed_names` would also report a whole name that a trait chose, such as `buf` in
/// `io::Write::write`, which an implementation may keep (ADR-20261204-1501, point 3).
const ABBREVIATIONS: [(&str, &str); 15] = [
    ("buf", "buffer"),
    ("cfg", "configuration"),
    ("cnt", "count"),
    ("ctx", "context"),
    ("data", ""),
    ("dst", "target"),
    ("idx", "index"),
    ("info", ""),
    ("ptr", "pointer"),
    ("res", "result"),
    ("ret", "result"),
    ("src", "source"),
    ("temp", "temporary"),
    ("tmp", "temporary"),
    ("val", "value"),
];

/// The qualifiers that go last in a name, not first (`TIGER_STYLE.md`, Naming), each with the
/// suffix that the rewritten name ends in. `maximum`, `minimum` and `number_of` are the full
/// spellings of `max`, `min` and `num`.
const QUALIFIERS: [(&str, &str); 11] = [
    ("count", "count"),
    ("first", "first"),
    ("last", "last"),
    ("max", "max"),
    ("maximum", "max"),
    ("min", "min"),
    ("minimum", "min"),
    ("n", "count"),
    ("num", "count"),
    ("number_of", "count"),
    ("total", "total"),
];

/// The parameter names that a trait outside the tree dictates to its implementations and that
/// `abbreviation` would report, by the last segment of the trait's path: `GlobalAlloc`'s `ptr`,
/// `rand_core`'s `TryRng` and its `dst`, and `io::Write`'s `buf` (ADR-20261202-2241, point 1;
/// clippy's `renamed_function_params`). Every other parameter of a trait's implementation is
/// read like an inherent method's:
/// - a trait declared in the tree has its parameter names read where it declares them, so an
///   implementation that keeps a name is reported only if the trait's own name is;
/// - a parameter that a trait declares as `_` or `_name` is named by the implementation, and clippy
///   does not check that name;
/// - syn's `Visit` and the conversions leave their parameters' names to the code (points 2 and 3).
///
/// Known limit: a trait in the tree that has a row's name, such as a `Write` of its own, lets
/// its implementations keep that row's parameter names.
const DICTATED_PARAMETERS: [(&str, &[&str]); 3] =
    [("GlobalAlloc", &["ptr"]), ("TryRng", &["dst"]), ("Write", &["buf"])];

/// What kind of item a declared name names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameKind {
    /// A binding or a parameter: `let`, closure, `match`, `for` and function parameters.
    Binding,
    /// A named field of a struct, an enum variant or a union.
    Field,
    /// A function or a method.
    Function,
    /// A `const` or a `static`.
    Constant,
    /// A type, trait, variant, module, generic parameter or `use` rename.
    Other,
}

/// Who chose a declared name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chooser {
    /// The code that declares it.
    Code,
    /// A trait: a method, constant or type of an `impl Trait for Type` block, or one of its
    /// methods' parameters whose name the trait dictates (ADR-20261202-2241).
    Trait,
    /// A `#[test]` function's own name, which is a sentence.
    Test,
}

/// A name that the code declares, with what it names and who chose it.
struct DeclaredName {
    /// The name, whose span is where reports go.
    ident: Ident,
    /// What it names.
    kind: NameKind,
    /// Who chose it.
    chooser: Chooser,
}

/// A parameter list that the code chose, in order, each parameter with its name and whether
/// it is a callback.
struct ParameterList {
    /// The function's name, for messages.
    function: String,
    /// Each typed parameter's label for messages ([`parameter_label`]), line and whether its
    /// type is a callback.
    parameters: Vec<(String, u32, bool)>,
}

/// Reports the names that `file` declares and that break `abbreviation` (anywhere) or
/// `qualifier-last` (in nami crates), and the parameter lists that break `callbacks-last`. Names
/// and parameter lists that a trait dictates are exempt from `abbreviation` and `callbacks-last`
/// (ADR-20261202-2241), and a test's own name from `qualifier-last`. Names declared inside a
/// macro call are read where its tokens parse ([`NameFinder::visit_tokens`]).
fn naming(visitor: &Visitor<'_>, file: &syn::File) -> Vec<Violation> {
    let path = visitor.path;
    let mut alias_finder = tokens::AliasFinder::default();
    alias_finder.tests = true;
    alias_finder.visit_file(file);
    let mut finder = NameFinder {
        aliases: alias_finder.aliases,
        module: Some(Vec::new()),
        names: Vec::new(),
        lists: Vec::new(),
        impl_block: ImplBlock::Inherent,
        impl_generics: Vec::new(),
        oversized: Vec::new(),
        macros: Vec::new(),
    };
    finder.visit_file(file);
    let mut violations = Vec::new();
    for line in &finder.oversized {
        let message = format!(
            "this macro has an arm, or this call of a macro has tokens, too large for the \
             naming rules to read: reading it takes more than {MACRO_TOKENS_MAX} steps, about \
             one per token; split it into smaller macros or calls (TIGER_STYLE.md, Naming)"
        );
        violations.push(Violation::new(path, *line, "abbreviation", message));
    }
    for name in &finder.names {
        let line = line_of(name.ident.span());
        if let Some(message) = abbreviation_message(name) {
            violations.push(Violation::new(path, line, "abbreviation", message));
        }
        if visitor.scope.is_nami()
            && let Some(message) = qualifier_message(name)
        {
            violations.push(Violation::new(path, line, "qualifier-last", message));
        }
    }
    for list in &finder.lists {
        if let Some((line, message)) = callbacks_message(list) {
            violations.push(Violation::new(path, line, "callbacks-last", message));
        }
    }
    violations
}

/// The `abbreviation` message for `name`, if a segment of it is a forbidden abbreviation and
/// the code chose it.
fn abbreviation_message(name: &DeclaredName) -> Option<String> {
    if name.chooser == Chooser::Trait {
        return None;
    }
    let text = name.ident.unraw().to_string();
    let segments = name_segments(&text);
    let (short, long) = segments.iter().find_map(|segment| {
        let singular = segment.strip_suffix('s').unwrap_or(segment);
        ABBREVIATIONS.iter().find(|(short, _long)| short == segment || *short == singular)
    })?;
    let fix = if long.is_empty() {
        format!(
            "`{short}` says nothing of what the value is; name what it holds, such as `fluxes` \
             or `cells_count`"
        )
    } else {
        format!("`{short}` is an abbreviation; write {long} instead")
    };
    Some(format!(
        "`{text}`: {fix} (TIGER_STYLE.md, Naming). A name that a trait dictates is exempt"
    ))
}

/// The `qualifier-last` message for `name`, if it starts with a qualifier and is a binding,
/// field, function or constant other than a test's own name, with the name rewritten. A trait's
/// names are not exempt: ADR-20261202-2241 lets a trait's short and abbreviated names win, not
/// its qualifier-first ones.
fn qualifier_message(name: &DeclaredName) -> Option<String> {
    if name.chooser == Chooser::Test || name.kind == NameKind::Other {
        return None;
    }
    let text = name.ident.unraw().to_string();
    let lower = text.to_lowercase();
    let unmarked = lower.trim_start_matches('_');
    let underscores = &lower[..lower.len() - unmarked.len()];
    let (qualifier, suffix, rest) = QUALIFIERS.iter().find_map(|(qualifier, suffix)| {
        let rest = unmarked.strip_prefix(qualifier)?.strip_prefix('_')?;
        (!rest.is_empty()).then_some((qualifier, suffix, rest))
    })?;
    let lower_rewritten = format!("{underscores}{rest}_{suffix}");
    let rewritten = if text == lower { lower_rewritten } else { lower_rewritten.to_uppercase() };
    Some(format!(
        "`{text}` starts with the qualifier `{qualifier}`; put qualifiers last: `{rewritten}` \
         (TIGER_STYLE.md, Naming)"
    ))
}

/// The line and message of `callbacks-last` for `list`, if a parameter that is not a callback
/// follows a callback.
fn callbacks_message(list: &ParameterList) -> Option<(u32, String)> {
    let first = list.parameters.iter().position(|(_name, _line, is_callback)| *is_callback)?;
    let (callback, line, _is_callback) = list.parameters.get(first)?;
    let (after, _line, _callback) =
        list.parameters.iter().skip(first).find(|(_name, _line, is_callback)| !is_callback)?;
    let function = &list.function;
    Some((
        *line,
        format!(
            "the callback {callback} of `{function}` comes before {after}; callbacks and \
             closures go last in a parameter list (TIGER_STYLE.md, Naming)"
        ),
    ))
}

/// The segments of a name, lower-cased: split at `_`, at a lower-case letter followed by an
/// upper-case one, and between letters and digits. Empty segments are dropped.
fn name_segments(name: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    for character in name.chars() {
        let boundary = previous.is_some_and(|before| {
            (before.is_lowercase() && character.is_uppercase())
                || (before.is_alphabetic() && character.is_ascii_digit())
                || (before.is_ascii_digit() && character.is_alphabetic())
        });
        if character == '_' || boundary {
            segments.extend((!current.is_empty()).then(|| mem::take(&mut current)));
        }
        if character != '_' {
            current.extend(character.to_lowercase());
        }
        previous = Some(character);
    }
    segments.extend((!current.is_empty()).then_some(current));
    segments
}

/// How a message names the parameter at `position`, counted from 1, whose pattern is
/// `pattern`: its name in backticks, or its position for a pattern that is not a plain name.
fn parameter_label(pattern: &syn::Pat, position: usize) -> String {
    if let syn::Pat::Ident(named) = pattern {
        format!("`{}`", named.ident)
    } else {
        format!("parameter {position}")
    }
}

/// The kind of the `impl` block `node`: inherent, or of a trait, with the parameter names that
/// the trait dictates ([`DICTATED_PARAMETERS`]).
fn impl_block_of(node: &syn::ItemImpl) -> ImplBlock {
    let Some((path, _for)) = &node.trait_ else {
        return ImplBlock::Inherent;
    };
    let last = path.segments.last();
    let row = DICTATED_PARAMETERS
        .iter()
        .find(|(name, _parameters)| last.is_some_and(|segment| segment.ident == name));
    let dictated = row.map_or(&[][..], |(_name, parameters)| *parameters);
    ImplBlock::Trait { dictated }
}

/// Collects the names that a file declares and the parameter lists that it chose.
struct NameFinder<'file> {
    /// The type aliases that the file declares, by path: a parameter's type is read through
    /// them for a callback.
    aliases: tokens::Aliases<'file>,
    /// The modules around the current item, inside the file, outermost first, or `None` inside
    /// a block, such as a function body or a constant's, whose own items may shadow the
    /// module's aliases, and in a macro's tokens, which Rust reads where the macro expands.
    module: Option<Vec<String>>,
    /// The names, in the order the walk finds them.
    names: Vec<DeclaredName>,
    /// The parameter lists of the functions whose signatures the code chose.
    lists: Vec<ParameterList>,
    /// The kind of `impl` block whose items the walk is visiting.
    impl_block: ImplBlock,
    /// The type parameters of the enclosing `impl` block or trait, which its methods'
    /// parameters may name, each with whether a callback trait bounds it.
    impl_generics: Vec<(Ident, bool)>,
    /// The lines of the macro calls with an arm too large to read, whose walk passes
    /// [`MACRO_TOKENS_MAX`] steps, and of the calls with too many tokens to match against
    /// their macro's arms.
    oversized: Vec<u32>,
    /// The `macro_rules!` macros defined so far, whose calls may pass names to declare.
    macros: Vec<tokens::Definition>,
}

/// The kind of `impl` block around an item, which decides who chose the item's names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImplBlock {
    /// No `impl` block, or an inherent one: the code chose every name.
    Inherent,
    /// `impl Trait for Type`: the trait chose the names of the methods and of the associated
    /// items, and of the methods' parameters named `dictated` ([`DICTATED_PARAMETERS`]); the
    /// code chose the names of the other parameters.
    Trait {
        /// The parameter names that the trait dictates and that `abbreviation` spares.
        dictated: &'static [&'static str],
    },
}

impl NameFinder<'_> {
    /// Records `ident` as a name of `kind` that `chooser` chose.
    fn declare(&mut self, ident: &Ident, kind: NameKind, chooser: Chooser) {
        self.names.push(DeclaredName { ident: ident.clone(), kind, chooser });
    }

    /// Records every name that `pattern` binds, chosen by `chooser`. A name that starts with an
    /// upper-case letter is a constant or a unit variant that the pattern matches, not a binding.
    fn declare_bindings(&mut self, pattern: &syn::Pat, chooser: Chooser) {
        let mut collector = BindingCollector { names: Vec::new() };
        collector.visit_pat(pattern);
        for ident in &collector.names {
            let is_binding = !ident.unraw().to_string().starts_with(char::is_uppercase);
            if is_binding {
                self.declare(ident, NameKind::Binding, chooser);
            }
        }
    }

    /// Records the name and parameters of a function with `signature`, whose name `name_chooser`
    /// chose, and its parameter list unless a trait chose the function, and with it the order
    /// of its parameters. A parameter is the code's choice unless its pattern is a plain name
    /// in `dictated`, which a trait chose.
    fn declare_function(
        &mut self,
        signature: &Signature,
        name_chooser: Chooser,
        dictated: &[&str],
    ) {
        assert!(
            dictated.is_empty() || name_chooser == Chooser::Trait,
            "only a trait's method has parameter names that the trait dictates"
        );
        self.declare(&signature.ident, NameKind::Function, name_chooser);
        let mut generics = tokens::generic_parameters(&signature.generics);
        generics.extend(self.impl_generics.iter().cloned());
        let mut parameters = Vec::new();
        let typed = signature.inputs.iter().filter_map(|input| {
            if let syn::FnArg::Typed(typed) = input { Some(typed) } else { None }
        });
        for (index, parameter) in typed.enumerate() {
            let is_dictated = matches!(
                &*parameter.pat,
                syn::Pat::Ident(named) if dictated.iter().any(|name| named.ident == name)
            );
            let chooser = if is_dictated { Chooser::Trait } else { Chooser::Code };
            self.declare_bindings(&parameter.pat, chooser);
            let label = parameter_label(&parameter.pat, index + 1);
            let line = line_of(parameter.pat.span());
            let is_callback = tokens::is_callback(
                &parameter.ty,
                &generics,
                self.module.as_deref(),
                &self.aliases,
            );
            parameters.push((label, line, is_callback));
        }
        if name_chooser != Chooser::Trait {
            self.lists.push(ParameterList { function: signature.ident.to_string(), parameters });
        }
    }

    /// Visits a function's body, where no `impl` block's items are being declared: an item
    /// nested in the body neither takes the block's names from its trait nor sees the block's
    /// generic parameters.
    fn visit_body(&mut self, block: &Block) {
        let outer = mem::replace(&mut self.impl_block, ImplBlock::Inherent);
        let outer_generics = mem::take(&mut self.impl_generics);
        self.visit_block(block);
        self.impl_block = outer;
        self.impl_generics = outer_generics;
    }

    /// The chooser of the names of the current `impl` block's items.
    fn impl_item_chooser(&self) -> Chooser {
        if self.impl_block == ImplBlock::Inherent { Chooser::Code } else { Chooser::Trait }
    }

    /// The parameter names that the trait of the current `impl` block dictates to its methods.
    fn dictated_parameters(&self) -> &'static [&'static str] {
        match self.impl_block {
            ImplBlock::Inherent => &[],
            ImplBlock::Trait { dictated } => dictated,
        }
    }
}

impl<'ast> Visit<'ast> for NameFinder<'_> {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let is_test = has_attribute(&node.attrs, "test");
        let name_chooser = if is_test { Chooser::Test } else { Chooser::Code };
        self.declare_function(&node.sig, name_chooser, &[]);
        visit::visit_signature(self, &node.sig);
        self.visit_body(&node.block);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let (name_chooser, dictated) = (self.impl_item_chooser(), self.dictated_parameters());
        self.declare_function(&node.sig, name_chooser, dictated);
        visit::visit_signature(self, &node.sig);
        self.visit_body(&node.block);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        self.declare_function(&node.sig, Chooser::Code, &[]);
        visit::visit_signature(self, &node.sig);
        if let Some(block) = &node.default {
            self.visit_body(block);
        }
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        self.visit_generics(&node.generics);
        let outer = mem::replace(&mut self.impl_block, impl_block_of(node));
        let outer_generics =
            mem::replace(&mut self.impl_generics, tokens::generic_parameters(&node.generics));
        for item in &node.items {
            self.visit_impl_item(item);
        }
        self.impl_block = outer;
        self.impl_generics = outer_generics;
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_local(self, node);
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        for input in &node.inputs {
            self.declare_bindings(input, Chooser::Code);
        }
        visit::visit_expr_closure(self, node);
    }

    fn visit_arm(&mut self, node: &'ast syn::Arm) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_arm(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_expr_for_loop(self, node);
    }

    fn visit_expr_let(&mut self, node: &'ast syn::ExprLet) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_expr_let(self, node);
    }

    fn visit_field(&mut self, node: &'ast syn::Field) {
        if let Some(ident) = &node.ident {
            self.declare(ident, NameKind::Field, Chooser::Code);
        }
        visit::visit_field(self, node);
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_item_const(self, node);
    }

    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_item_static(self, node);
    }

    fn visit_impl_item_const(&mut self, node: &'ast syn::ImplItemConst) {
        self.declare(&node.ident, NameKind::Constant, self.impl_item_chooser());
        visit::visit_impl_item_const(self, node);
    }

    fn visit_trait_item_const(&mut self, node: &'ast syn::TraitItemConst) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_trait_item_const(self, node);
    }

    fn visit_impl_item_type(&mut self, node: &'ast syn::ImplItemType) {
        self.declare(&node.ident, NameKind::Other, self.impl_item_chooser());
        visit::visit_impl_item_type(self, node);
    }

    fn visit_trait_item_type(&mut self, node: &'ast syn::TraitItemType) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_trait_item_type(self, node);
    }

    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast syn::ItemEnum) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_union(&mut self, node: &'ast syn::ItemUnion) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_union(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        // A trait's methods may name its generic parameters, as an `impl` block's methods do.
        let outer_generics =
            mem::replace(&mut self.impl_generics, tokens::generic_parameters(&node.generics));
        visit::visit_item_trait(self, node);
        self.impl_generics = outer_generics;
    }

    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_type(self, node);
    }

    fn visit_block(&mut self, node: &'ast Block) {
        let outer_module = self.module.take();
        visit::visit_block(self, node);
        self.module = outer_module;
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        let name = node.ident.to_string();
        self.module.iter_mut().for_each(|module| module.push(name.clone()));
        visit::visit_item_mod(self, node);
        let left = self.module.as_mut().map(Vec::pop);
        assert!(left.is_none_or(|last| last == Some(name)), "the module entered is the one left");
    }

    fn visit_variant(&mut self, node: &'ast syn::Variant) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_variant(self, node);
    }

    fn visit_type_param(&mut self, node: &'ast syn::TypeParam) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_type_param(self, node);
    }

    fn visit_const_param(&mut self, node: &'ast syn::ConstParam) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_const_param(self, node);
    }

    fn visit_use_rename(&mut self, node: &'ast syn::UseRename) {
        self.declare(&node.rename, NameKind::Other, Chooser::Code);
        visit::visit_use_rename(self, node);
    }

    fn visit_item_macro(&mut self, node: &'ast syn::ItemMacro) {
        if let Some(ident) = &node.ident {
            self.declare(ident, NameKind::Other, Chooser::Code);
            if node.mac.path.is_ident("macro_rules") {
                let arms = arrow_arms(&node.mac.tokens);
                let definition = tokens::Definition { name: ident.to_string(), arms };
                self.macros.push(definition);
            }
        }
        visit::visit_item_macro(self, node);
    }

    // A `matches!` call's pattern declares its bindings. Other macro calls' tokens are read as
    // items (`thread_local!`), comma-separated expressions (`assert!`) or statements. Failing
    // those, and always for `macro_rules!`, each group after a `=>` is read so, with `$name` read
    // as `name`, a `$name` that its own arm's matcher declares a visibility (`$vis:vis`) left
    // out, and `$( .. )*` read as what it repeats.
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let is_pattern_match =
            node.path.segments.last().is_some_and(|last| last.ident.unraw() == "matches");
        let matched =
            is_pattern_match.then(|| node.parse_body_with(MatchesArguments::parse).ok()).flatten();
        if let Some(arguments) = matched {
            self.visit_matches(&arguments);
        } else {
            self.visit_macro_tokens(node);
        }
        visit::visit_macro(self, node);
    }
}

/// The arguments of `matches!(scrutinee, pattern if guard)`.
struct MatchesArguments {
    /// The value matched.
    scrutinee: Expr,
    /// The pattern, whose names are bindings.
    pattern: syn::Pat,
    /// The guard after `if`, if any.
    guard: Option<Expr>,
}

impl Parse for MatchesArguments {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let scrutinee = input.parse()?;
        let _: Comma = input.parse()?;
        let pattern = syn::Pat::parse_multi_with_leading_vert(input)?;
        let guard = if input.peek(If) {
            let _: If = input.parse()?;
            Some(input.parse()?)
        } else {
            None
        };
        let _: Option<Comma> = input.parse()?;
        Ok(Self { scrutinee, pattern, guard })
    }
}

/// The comma-separated expressions of a macro call such as `assert!(a, "b")`.
type MacroArguments = Punctuated<Expr, Comma>;

impl NameFinder<'_> {
    /// Reads the bindings of a `matches!` call's pattern, and its scrutinee and guard.
    fn visit_matches(&mut self, arguments: &MatchesArguments) {
        self.visit_expr(&arguments.scrutinee);
        self.declare_bindings(&arguments.pattern, Chooser::Code);
        if let Some(guard) = &arguments.guard {
            self.visit_expr(guard);
        }
    }

    /// Reads the names that the macro call `node` declares: its tokens as items, expressions or
    /// statements, else, and always for `macro_rules!`, each arm after a `=>`, whose body is
    /// read as named fields, match arms or parameters if it is none of those
    /// ([`Self::visit_macro_arm`]); and, for a call, the names it passes to a `macro_rules!`
    /// macro defined before it in the file ([`Self::visit_passed_names`]).
    fn visit_macro_tokens(&mut self, node: &syn::Macro) {
        // Rust reads the names in a macro's tokens where it expands, so no alias is read there.
        let outer_module = self.module.take();
        let is_definition = node.path.is_ident("macro_rules");
        if is_definition || !self.visit_tokens(node.tokens.clone()) {
            for arm in arrow_arms(&node.tokens) {
                self.visit_macro_arm(arm, line_of(node.path.span()));
            }
        }
        if !is_definition {
            self.visit_passed_names(node);
        }
        self.module = outer_module;
    }

    /// Declares the names that the call `node` passes to a `macro_rules!` macro defined
    /// before it in the file, for the macro's body to declare ([`tokens::passed_names`]), or
    /// records the call's line as too large to read.
    fn visit_passed_names(&mut self, node: &syn::Macro) {
        let Some(name) = node.path.get_ident() else {
            return;
        };
        let defined = self.macros.iter().rev().find(|definition| name == &definition.name);
        let Some(definition) = defined else {
            return;
        };
        match tokens::passed_names(&definition.arms, &node.tokens) {
            Some(names) => {
                for (ident, site) in &names {
                    self.declare(ident, site_kind(*site), Chooser::Code);
                }
            }
            None => self.oversized.push(line_of(node.path.span())),
        }
    }

    /// Reads the names that `arm`'s body declares, as plain Rust ([`without_metavariables`]), or
    /// records the macro's `line` as too large to read.
    fn visit_macro_arm(&mut self, arm: ArrowArm, line: u32) {
        let rewritten = visibility_fragments(&arm.matcher)
            .and_then(|visibilities| without_metavariables(arm.body, &visibilities));
        match rewritten {
            Some(body) => {
                if !self.visit_tokens(body.clone()) {
                    self.visit_fragments(body);
                }
            }
            None => self.oversized.push(line),
        }
    }

    /// Reads the names that `tokens` declare, if they parse as items, comma-separated
    /// expressions or statements, and returns whether they did.
    fn visit_tokens(&mut self, tokens: proc_macro2::TokenStream) -> bool {
        if let Ok(file) = super::nesting::parse_tokens(tokens.clone()) {
            self.visit_file(&file);
        } else if let Ok(arguments) =
            Parser::parse2(MacroArguments::parse_terminated, tokens.clone())
        {
            for argument in &arguments {
                self.visit_expr(argument);
            }
        } else if let Ok(statements) = Parser::parse2(Block::parse_within, tokens) {
            for statement in &statements {
                self.visit_stmt(statement);
            }
        } else {
            return false;
        }
        true
    }

    /// Reads the names that an arm's body declares that parses as none of items, expressions
    /// or statements, but as a fragment of them: named fields (`pub a: u32,`), match arms
    /// (`a => 1,`) or parameters (`mut a: u32, b: u32`), tried in that order. A parameter list
    /// read so is not checked for `callbacks-last`.
    fn visit_fragments(&mut self, tokens: proc_macro2::TokenStream) {
        let braced = proc_macro2::Group::new(proc_macro2::Delimiter::Brace, tokens.clone());
        let fields = Parser::parse2(syn::FieldsNamed::parse, TokenTree::Group(braced).into());
        if let Ok(named) = fields {
            for field in &named.named {
                self.visit_field(field);
            }
            return;
        }
        if let Ok(arms) = Parser::parse2(match_arms, tokens.clone()) {
            for arm in &arms {
                self.visit_arm(arm);
            }
            return;
        }
        let parameters = Parser::parse2(Punctuated::<syn::FnArg, Comma>::parse_terminated, tokens);
        for parameter in parameters.iter().flatten() {
            if let syn::FnArg::Typed(typed) = parameter {
                self.declare_bindings(&typed.pat, Chooser::Code);
            }
        }
    }
}

/// The kind of a name that a macro body declares at `site`.
fn site_kind(site: tokens::Site) -> NameKind {
    match site {
        tokens::Site::Function => NameKind::Function,
        tokens::Site::Constant => NameKind::Constant,
        tokens::Site::Binding => NameKind::Binding,
        tokens::Site::Field => NameKind::Field,
        tokens::Site::Other => NameKind::Other,
    }
}

/// Checks the functions of a file for `kernel-shape` as the walk meets them: every function with
/// a body, except inside `#[cfg(test)]` modules, impls, functions and methods and `#[test]`
/// functions.
struct KernelFinder<'file> {
    /// The lines and messages found, in the order the walk finds them.
    messages: Vec<(u32, String)>,
    /// The type aliases that the file declares, by path: an output's type is read through them.
    aliases: tokens::Aliases<'file>,
    /// Depth of test-only items around the current item.
    test_depth: u32,
    /// The modules around the current item, inside the file, outermost first.
    module: Vec<String>,
}

impl KernelFinder<'_> {
    /// Checks a function unless it lies in test code. A trait's method has no `visibility` of
    /// its own.
    fn record(&mut self, signature: &Signature, block: &Block, visibility: Option<&Visibility>) {
        if self.test_depth > 0 {
            return;
        }
        let kernel = Kernel { signature, block, visibility, module: &self.module };
        self.messages.extend(kernel_shape_messages(&kernel, &self.aliases));
    }
}

impl<'ast> Visit<'ast> for KernelFinder<'_> {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let is_test = is_test_only(&node.attrs);
        self.test_depth += u32::from(is_test);
        self.module.push(node.ident.to_string());
        visit::visit_item_mod(self, node);
        let left = self.module.pop();
        assert_eq!(left, Some(node.ident.to_string()), "the module entered is the one left");
        self.test_depth -= u32::from(is_test);
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        let is_test = is_test_only(&node.attrs);
        self.test_depth += u32::from(is_test);
        visit::visit_item_impl(self, node);
        self.test_depth -= u32::from(is_test);
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let is_test = has_attribute(&node.attrs, "test") || is_test_only(&node.attrs);
        self.test_depth += u32::from(is_test);
        self.record(&node.sig, &node.block, Some(&node.vis));
        visit::visit_item_fn(self, node);
        self.test_depth -= u32::from(is_test);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let is_test = is_test_only(&node.attrs);
        self.test_depth += u32::from(is_test);
        self.record(&node.sig, &node.block, Some(&node.vis));
        visit::visit_impl_item_fn(self, node);
        self.test_depth -= u32::from(is_test);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        let is_test = is_test_only(&node.attrs);
        self.test_depth += u32::from(is_test);
        if let Some(block) = &node.default {
            self.record(&node.sig, block, None);
        }
        visit::visit_trait_item_fn(self, node);
        self.test_depth -= u32::from(is_test);
    }
}

/// True if `invocation` is an assertion that `kernel-shape` credits: `assert!`, `assert_eq!` or
/// `assert_ne!`, by the last segment of its path. The `debug_` forms are not among them: in
/// `crates/kernels` they are for per-cell checks inside a loop (ADR-0004).
fn is_credited_assertion(invocation: &syn::Macro) -> bool {
    let credited = ["assert", "assert_eq", "assert_ne"];
    credited.iter().any(|name| last_segment_is(&invocation.path, name))
}
/// What one top-level statement of a body holds, for `kernel-shape`.
struct StatementScan {
    /// The identifiers in the credited assertions in it, at any depth outside nested items.
    asserted: Vec<String>,
    /// The identifiers in the arguments of each `all_finite` call in those assertions.
    checked_finite: Vec<String>,
    /// True if it holds a `for`, `while` or `loop`, a call of `for_each` or `try_for_each`, or
    /// a mutable iteration of a slice ([`tokens::MUTABLE_ITERATIONS`]), inside a closure or a
    /// macro's tokens or not.
    has_loop: bool,
}

impl StatementScan {
    /// Scans one top-level statement of a body.
    fn scan(statement: &syn::Stmt) -> Self {
        let mut scan =
            StatementScan { asserted: Vec::new(), checked_finite: Vec::new(), has_loop: false };
        scan.visit_stmt(statement);
        scan
    }
}

impl<'ast> Visit<'ast> for StatementScan {
    fn visit_item(&mut self, _item: &'ast syn::Item) {
        // A nested item's functions are functions of their own, which the rule checks apart.
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if is_credited_assertion(node) {
            let operands = if last_segment_is(&node.path, "assert") { 1 } else { 2 };
            self.asserted.extend(tokens::condition_identifiers(node.tokens.clone(), operands));
            self.checked_finite.extend(tokens::finite_checked(node.tokens.clone()));
        }
        // `syn` does not parse a macro's arguments, so its tokens are read for the loops.
        self.has_loop |= tokens::has_loop(node.tokens.clone());
        visit::visit_macro(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.has_loop = true;
        visit::visit_expr_for_loop(self, node);
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.has_loop = true;
        visit::visit_expr_while(self, node);
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        self.has_loop = true;
        visit::visit_expr_loop(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        // `for_each` and `try_for_each` are loops written as calls. `fold` is not counted: it
        // is how a reduction such as `all_finite` visits every value without a loop body. A
        // mutable iteration of a slice writes every item, whatever adaptor consumes it.
        let method = node.method.to_string();
        self.has_loop |= method == "for_each"
            || method == "try_for_each"
            || tokens::MUTABLE_ITERATIONS.contains(&method.as_str());
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        // The same loops called by path, such as `Iterator::for_each(cells, ..)` or
        // `IntoIterator::into_iter(output)`.
        if let Expr::Path(callee) = &*node.func {
            let path = &callee.path;
            let mut loops = tokens::MUTABLE_ITERATIONS.iter().chain(&["for_each", "try_for_each"]);
            self.has_loop |= loops.any(|name| last_segment_is(path, name));
        }
        visit::visit_expr_call(self, node);
    }
}

/// Reports the functions of `crates/kernels`, outside test code, that break the template of
/// `crates/kernels/src/update.rs` (`kernel-shape`). `syn` does not parse macro arguments, so an
/// assertion written inside another macro's arguments is not seen; a loop there is read from the
/// tokens.
fn kernel_shape(visitor: &Visitor<'_>, file: &syn::File) -> Vec<Violation> {
    if visitor.scope != Scope::Kernels || visitor.is_test_file {
        return Vec::new();
    }
    let mut alias_finder = tokens::AliasFinder::default();
    alias_finder.visit_file(file);
    let tokens::AliasFinder { aliases, repeated, .. } = alias_finder;
    let mut finder =
        KernelFinder { messages: Vec::new(), aliases, test_depth: 0, module: Vec::new() };
    finder.visit_file(file);
    assert_eq!(finder.test_depth, 0, "every test item that was entered was left");
    assert!(finder.module.is_empty(), "every module that was entered was left");
    let mut violations = Vec::new();
    for (line, name) in repeated {
        let message = format!(
            "the type alias `{name}` is declared twice in this file; `kernel-shape` reads an \
             output's type through the file's aliases by path, so give each its own name"
        );
        violations.push(Violation::new(visitor.path, line, "kernel-shape", message));
    }
    for (line, message) in finder.messages {
        assert!(line > 0, "a report lies on a line of the file");
        violations.push(Violation::new(visitor.path, line, "kernel-shape", message));
    }
    violations
}

/// One function that `kernel-shape` checks.
struct Kernel<'a> {
    /// Its signature.
    signature: &'a Signature,
    /// Its body.
    block: &'a Block,
    /// Its visibility, which a trait's method does not have.
    visibility: Option<&'a Visibility>,
    /// The modules around it, inside the file, outermost first.
    module: &'a [String],
}

/// The lines and messages of `kernel-shape` for `kernel`, whose output types are read through
/// the file's type `aliases`, from the kernel's module.
fn kernel_shape_messages(kernel: &Kernel<'_>, aliases: &tokens::Aliases<'_>) -> Vec<(u32, String)> {
    let Kernel { signature, block, visibility, module } = *kernel;
    let name = &signature.ident;
    let is_public = visibility.is_some_and(is_public);
    let scans: Vec<StatementScan> = block.stmts.iter().map(StatementScan::scan).collect();
    let first_loop = scans.iter().position(|scan| scan.has_loop);
    let after_last_loop = scans.iter().rposition(|scan| scan.has_loop).map_or(0, |last| last + 1);
    let mut messages = Vec::new();
    if is_public
        && first_loop.is_some()
        && let Some(receiver) = signature.receiver()
    {
        messages.push((
            line_of(receiver.span()),
            format!(
                "`{name}` loops and takes `self`; a public function of `crates/kernels` with a \
                 loop is a free function over rows, primitives and small `Copy` structs, as \
                 `update_row` in `crates/kernels/src/update.rs` is (TIGER_STYLE.md, Numerical \
                 code)"
            ),
        ));
    }
    let typed = signature
        .inputs
        .iter()
        .filter_map(|input| if let syn::FnArg::Typed(typed) = input { Some(typed) } else { None });
    let before = scans.iter().take(first_loop.unwrap_or(0));
    let asserted: Vec<&String> = before.flat_map(|scan| &scan.asserted).collect();
    let after = scans.iter().skip(after_last_loop);
    let checked_finite: Vec<&String> = after.flat_map(|scan| &scan.checked_finite).collect();
    for parameter in typed {
        let syn::Pat::Ident(named) = &*parameter.pat else {
            continue;
        };
        let argument = named.ident.to_string();
        let line = line_of(named.ident.span());
        if is_public && first_loop.is_some() && !asserted.contains(&&argument) {
            messages.push((
                line,
                format!(
                    "`{name}` asserts nothing on its argument `{argument}` before its first loop; \
                     assert what the loop relies on, such as its length or range, as \
                     `update_row` in `crates/kernels/src/update.rs` does (TIGER_STYLE.md, \
                     Numerical code). A helper that asserts for the caller is not credited"
                ),
            ));
        }
        let is_output = tokens::is_mutable_float_slice(&parameter.ty, module, aliases);
        if is_output && !checked_finite.contains(&&argument) {
            messages.push((
                line,
                format!(
                    "`{name}` takes `{argument}` as a mutable slice or array of `f64` but does not \
                     assert `all_finite` on it after its last loop, or anywhere if the body has \
                     no loop; add `assert!(all_finite({argument}), \"..\")` there, the \
                     per-row backstop (ADR-0004, TIGER_STYLE.md, Numerical code)"
                ),
            ));
        }
    }
    messages
}

/// The line on which `span` starts, counted from 1.
pub(super) fn line_of(span: Span) -> u32 {
    u32::try_from(span.start().line).expect("source files have fewer than 2^32 lines")
}

/// The line on which `span` ends, counted from 1.
fn line_of_end(span: Span) -> u32 {
    u32::try_from(span.end().line).expect("source files have fewer than 2^32 lines")
}

/// Reports, at any depth of `text`'s tokens, each `env!` or `option_env!` whose first argument
/// is a string naming `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_PATH`, `CARGO_TARGET_TMPDIR` or a
/// `CARGO_BIN_EXE_*` variable, and each `include_str!` or `include_bytes!` whose first argument
/// is a string starting with `/`, at the path of the file that `visitor` checks. Each value is a
/// path that the compiler bakes into the build. So is `OUT_DIR`, reported unless it is an
/// argument of `include_str!` or `include_bytes!` ([`out_dir_content_reads`]). It also reports
/// every `include!`, which ADR-20261202-1021 forbids, since its file may lie where no rule reads
/// it. Text that does not tokenise yields nothing: the `parse` rule reports it.
#[must_use]
fn compile_time_paths(visitor: &Visitor<'_>, text: &str) -> Vec<Violation> {
    let path = visitor.path;
    let mut violations = Vec::new();
    let Ok(stream) = text.parse::<proc_macro2::TokenStream>() else {
        return violations;
    };
    let sequences = tokens::sequences(stream);
    let content_reads = out_dir_content_reads(&sequences);
    for sequence in &sequences {
        for window in sequence.windows(3) {
            let Some((name, name_span, arguments)) = macro_call(window) else {
                continue;
            };
            let macro_name = name.as_str();
            // Empty unless the first argument is a string literal; only `include` matches then.
            let value = first_string(arguments);
            let is_path_variable = value == "CARGO_MANIFEST_DIR"
                || value == "CARGO_MANIFEST_PATH"
                || value.starts_with("CARGO_BIN_EXE_");
            let start = name_span.start();
            let is_content_read = content_reads.contains(&(start.line, start.column));
            let message = match macro_name {
                "include" => "`include!` compiles in code from another file, which the rules \
                              may not read; move the code into a module of its own \
                              (ADR-20261202-1021, point 6)"
                    .to_owned(),
                "env" | "option_env" if value == "CARGO_TARGET_TMPDIR" => format!(
                    "`{macro_name}!(\"{value}\")` compiles in the target directory of the tree \
                     that built this file, and a caching `rustc-wrapper` hands that build to \
                     other worktrees; make a scratch directory under `std::env::temp_dir()` at \
                     run time instead (TIGER_STYLE.md, Tooling)"
                ),
                "env" | "option_env" if value == "OUT_DIR" && !is_content_read => format!(
                    "`{macro_name}!(\"OUT_DIR\")` outside `include_str!` or `include_bytes!` \
                     compiles in the build directory of the tree that built this file; read the \
                     build script's output only as data, as in \
                     `include_str!(concat!(env!(\"OUT_DIR\"), \"/x\"))` (TIGER_STYLE.md, Tooling)"
                ),
                "env" | "option_env" if is_path_variable => format!(
                    "`{macro_name}!(\"{value}\")` compiles in a path of the tree that built this \
                     file, and a caching `rustc-wrapper` hands that build to other worktrees; \
                     read the variable at run time with `std::env::var_os`, or, in `xtask`, \
                     search up from the current directory with `xtask::workspace_root_of` \
                     (TIGER_STYLE.md, Tooling)"
                ),
                "include_str" | "include_bytes" if value.starts_with('/') => format!(
                    "`{macro_name}!` of the absolute path `{value}` compiles in one machine's \
                     tree; give a path relative to this file, such as \
                     `{macro_name}!(\"../fixtures/x\")` (TIGER_STYLE.md, Tooling)"
                ),
                _ => continue,
            };
            let line = line_of(name_span);
            assert!(line > 0, "a macro's name lies on a line of the file");
            violations.push(Violation::new(path, line, "compile-time-path", message));
        }
    }
    violations
}

/// The macro that `window` invokes, if it is a name, `!` and a group: the name, with a raw
/// identifier's `r#` dropped, since `r#env` names the same macro, the name's span, and the
/// group of arguments.
fn macro_call(window: &[TokenTree]) -> Option<(String, Span, &proc_macro2::Group)> {
    let [TokenTree::Ident(name), bang, TokenTree::Group(arguments)] = window else {
        return None;
    };
    if !tokens::is_punct(bang, '!') {
        return None;
    }
    let written = name.to_string();
    let unraw = written.strip_prefix("r#").unwrap_or(&written).to_owned();
    assert!(!unraw.is_empty(), "an identifier has a name");
    Some((unraw, name.span(), arguments))
}

/// The text of the first argument in `arguments` if it is a string literal, raw or not, and
/// empty otherwise.
fn first_string(arguments: &proc_macro2::Group) -> String {
    let first = arguments.stream().into_iter().next();
    if let Some(TokenTree::Literal(literal)) = first
        && let syn::Lit::Str(argument) = syn::Lit::new(literal)
    {
        argument.value()
    } else {
        String::new()
    }
}

/// The start, as line and column, of each `env!("OUT_DIR")` or `option_env!("OUT_DIR")` in
/// `sequences` that is an argument of an `include_str!` or `include_bytes!`, directly or inside
/// a `concat!` there: the data that a build script writes for the same build.
fn out_dir_content_reads(sequences: &[Vec<TokenTree>]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for window in sequences.iter().flat_map(|sequence| sequence.windows(3)) {
        if let Some((name, _, arguments)) = macro_call(window)
            && (name == "include_str" || name == "include_bytes")
        {
            found.extend(out_dir_reads_in(arguments));
        }
    }
    assert!(found.iter().all(|(line, _)| *line > 0), "each read lies on a line of the file");
    found
}

/// The start, as line and column, of each `env!("OUT_DIR")` or `option_env!("OUT_DIR")` among
/// `arguments`, directly or inside a `concat!` there.
fn out_dir_reads_in(arguments: &proc_macro2::Group) -> Vec<(usize, usize)> {
    let outer: Vec<TokenTree> = arguments.stream().into_iter().collect();
    let mut lists = vec![outer.clone()];
    for window in outer.windows(3) {
        if let Some((name, _, inner)) = macro_call(window)
            && name == "concat"
        {
            lists.push(inner.stream().into_iter().collect());
        }
    }
    let mut found = Vec::new();
    for call in lists.iter().flat_map(|list| list.windows(3)) {
        if let Some((name, span, reader_arguments)) = macro_call(call)
            && (name == "env" || name == "option_env")
            && first_string(reader_arguments) == "OUT_DIR"
        {
            found.push((span.start().line, span.start().column));
        }
    }
    assert!(!lists.is_empty(), "the arguments themselves are a list");
    found
}

/// Reports the float literals that `float-literal-form` rejects, in the file that `visitor`
/// checks: each one with an exponent whose mantissa has no fractional digits, such as `1e-12`,
/// anywhere in the tokens of `text`, macro bodies included. Text that does not tokenise yields
/// nothing: the `parse` rule reports it.
#[must_use]
fn float_literal_forms(visitor: &Visitor<'_>, text: &str) -> Vec<Violation> {
    let path = visitor.path;
    let mut violations = Vec::new();
    for (line, written) in bare_exponents(text) {
        let message = format!(
            "`{written}` has no digit after a decimal point before its exponent; write the \
             mantissa with a fractional part, as in `1.0e-12` (ADR-0033, point 10)"
        );
        violations.push(Violation::new(path, line, "float-literal-form", message));
    }
    assert!(violations.iter().all(|violation| violation.line > 0), "lines count from 1");
    violations
}

/// The line and text of each float literal in the tokens of `text` whose exponent follows a
/// mantissa without fractional digits ([`lacks_fractional_mantissa`]), in the order of the file.
fn bare_exponents(text: &str) -> Vec<(u32, String)> {
    let Ok(stream) = text.parse::<proc_macro2::TokenStream>() else {
        return Vec::new();
    };
    let mut found: Vec<(u32, usize, String)> = tokens::sequences(stream)
        .iter()
        .flat_map(|sequence| {
            let literals = tokens::findings(sequence).literals;
            let bare = literals.into_iter().filter(|literal| lacks_fractional_mantissa(literal));
            bare.map(|literal| {
                let column = literal.span().start().column;
                (line_of(literal.span()), column, literal.to_string())
            })
            .collect::<Vec<_>>()
        })
        .collect();
    found.sort();
    assert!(found.iter().all(|(line, _, _)| *line > 0), "lines count from 1");
    found.into_iter().map(|(line, _, written)| (line, written)).collect()
}

/// True if `literal` is a float with an exponent whose mantissa has no digit after a decimal
/// point: `1e-12`, `1_000E3_f64`. An integer is none, also one whose suffix holds an `e`, such as
/// `0_usize`, and so is a hexadecimal integer such as `0x1e3`.
fn lacks_fractional_mantissa(literal: &proc_macro2::Literal) -> bool {
    let syn::Lit::Float(float) = syn::Lit::new(literal.clone()) else {
        return false;
    };
    let written = float.to_string();
    let unsuffixed = written.strip_suffix(float.suffix()).unwrap_or(&written);
    assert!(!unsuffixed.is_empty(), "a float literal has digits");
    let Some((mantissa, _exponent)) = unsuffixed.split_once(['e', 'E']) else {
        return false;
    };
    let fraction = mantissa.split_once('.').map_or("", |(_, fraction)| fraction);
    !fraction.chars().any(|character| character.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::check;
    use crate::tidy::Scope;

    const NONE: [&str; 0] = [];

    fn rules(text: &str, scope: Scope) -> Vec<&'static str> {
        let report = check(Path::new("fixture.rs"), text, scope);
        report.violations.iter().map(|violation| violation.rule).collect()
    }

    /// The rules that fire on `text` in a file at `relative`. The scope follows from the path.
    fn rules_at(relative: &str, text: &str) -> Vec<&'static str> {
        let path = Path::new(relative);
        let report = check(path, text, Scope::of_path(path));
        report.violations.iter().map(|violation| violation.rule).collect()
    }

    /// The rules that fire on `text` in an ordinary nami crate.
    fn rules_in_crate(text: &str) -> Vec<&'static str> {
        rules_at("crates/solver/src/example.rs", text)
    }

    // Goal: a float literal whose exponent follows a mantissa without fractional digits is
    // reported anywhere in the file, macro bodies and other scopes included, but not an integer
    // with an `e` in its suffix or digits, nor a literal without an exponent, suffixed or not.
    #[test]
    fn float_literal_form_rule_fires() {
        let rule = ["float-literal-form"];
        let tooling = |text: &str| rules(text, Scope::Tooling);
        assert_eq!(rules_in_crate("const A: f64 = 1e-3;"), rule);
        assert_eq!(rules_in_crate("const A: f64 = 1_000E3;"), rule, "an upper-case exponent");
        assert_eq!(tooling("fn a() -> f64 { 2e3_f64 }"), rule, "with a suffix, in tooling too");
        assert_eq!(tooling("fn a() { m!(1e-6); }"), rule, "in a macro's arguments");
        assert_eq!(tooling("macro_rules! m {\n    () => { 5e2 };\n}\n"), rule, "in a body");
        assert_eq!(rules_in_crate("const A: f64 = 1.0e3;"), NONE);
        assert_eq!(rules_in_crate("const A: f64 = 1.5E+3;"), NONE);
        assert_eq!(tooling("fn a() -> f64 { 1.0e3_f64 }"), NONE);
        assert_eq!(tooling("fn a() -> usize { 0_usize + 0x1e3 }"), NONE, "integers");
        assert_eq!(tooling("fn a() -> &'static str { \"1e-12\" }"), NONE, "a string");
        let annotated = "fn a() { let x: f64 = 1.0_f64; }";
        assert_eq!(tooling(annotated), NONE, "a suffix is no concern of the rule");
        assert_eq!(rules_in_crate("const A: f64 = 1.5;"), NONE, "no exponent");
    }

    /// How many lines a test function's body has, and how many of them are assertions.
    #[derive(Clone, Copy)]
    struct Body {
        /// The lines of the body.
        lines: u32,
        /// The assertions among them, which come first.
        assertions: u32,
    }

    /// A function `name` whose body has `body.lines` lines, the first `body.assertions` of them
    /// assertions.
    fn function_with_lines(name: &str, body: Body) -> String {
        let Body { lines: body_lines, assertions } = body;
        let mut text = format!("fn {name}() {{\n");
        for _ in 0..assertions {
            text.push_str("    assert!(true, \"x\");\n");
        }
        for _ in assertions..body_lines {
            text.push_str("    let _ = 1;\n");
        }
        text.push_str("}\n");
        text
    }

    // Goal: functions over 70 physical lines are flagged, functions of exactly 70 are not.
    #[test]
    fn function_length_rule_fires() {
        let at_limit = function_with_lines("a", Body { lines: 68, assertions: 2 });
        assert_eq!(rules(&at_limit, Scope::Tooling), NONE);
        let over_limit = function_with_lines("a", Body { lines: 69, assertions: 2 });
        assert_eq!(rules(&over_limit, Scope::Tooling), ["function-length"]);
    }

    // Goal: long unasserted functions in nami crates are flagged; tooling is exempt.
    #[test]
    fn assertion_rules_fire() {
        assert_eq!(
            rules(&function_with_lines("a", Body { lines: 9, assertions: 1 }), Scope::Crate),
            NONE
        );
        assert_eq!(
            rules(&function_with_lines("a", Body { lines: 9, assertions: 0 }), Scope::Crate),
            ["unasserted-function"]
        );
        assert_eq!(
            rules(&function_with_lines("a", Body { lines: 9, assertions: 0 }), Scope::Tooling),
            NONE
        );
    }

    // Goal: `loop`, `while` and `async` are rejected everywhere.
    #[test]
    fn control_flow_rules_fire() {
        assert_eq!(rules("fn a() { loop {} }", Scope::Tooling), ["unbounded-loop"]);
        assert_eq!(rules("fn a() { while true {} }", Scope::Tooling), ["unbounded-loop"]);
        assert_eq!(rules("async fn a() {}", Scope::Tooling), ["async"]);
        assert_eq!(rules("trait T { async fn a(); }", Scope::Tooling), ["async"]);
        assert_eq!(rules("fn a() { for _ in 0..3 {} }", Scope::Tooling), NONE);
    }

    // Goal: a `for` over a range without an end, or over `repeat`, `repeat_with`, `from_fn`,
    // `successors` or `cycle`, is unbounded, however it is wrapped, zipped with another unbounded
    // iterator, or chained.
    #[test]
    fn unbounded_iterators_are_reported() {
        let unbounded = [
            "for step in 0_u32.. {}",
            "for step in (0_u32..) {}",
            "for step in start.. {}",
            "for step in (0..).step_by(2) {}",
            "for step in (0..).map(|i| i * 2).filter(|i| *i > 2) {}",
            "for step in &mut (0..) {}",
            "for step in (0..).take_while(|i| *i < 3) {}",
            "for step in (0..).skip(3) {}",
            "for value in core::iter::repeat(1.0) {}",
            "for value in repeat(1.0).map(|v| v * 2.0) {}",
            "for value in std::iter::repeat_with(|| 1.0) {}",
            "for value in iter::from_fn(|| Some(1)) {}",
            "for step in successors(Some(0_u32), |step| Some(step + 1)) {}",
            "for value in values.iter().cycle() {}",
            "for value in values.iter().take(3).cycle() {}",
            "for value in &mut values.iter().cycle() {}",
            "for (step, value) in (0..).zip(repeat(1.0)) {}",
            "for (value, step) in values.iter().cycle().zip((0..).skip(1)) {}",
            "for value in ::core::iter::repeat(1.0) {}",
            "for value in cells.iter().chain(repeat(&1.0)) {}",
            "for value in (0..).chain(cells) {}",
            "for value in cells.iter().chain(other.iter().cycle()).take_while(|v| **v > 0.0) {}",
            "for (step, value) in iter::zip(0.., repeat(1.0)) {}",
            "for value in core::iter::chain(cells, repeat(&1.0)) {}",
            "for value in Iterator::cycle(values.iter()) {}",
            "for value in core::iter::Iterator::cycle(values.iter()) {}",
            "for value in iter::Iterator::chain(cells.iter(), repeat(&1.0)) {}",
            "for value in Iterator::chain(0.., cells) {}",
            "for (step, value) in Iterator::zip(0.., repeat(1.0)) {}",
            "for value in Iterator::map(repeat(1.0), |v| v * 2.0) {}",
        ];
        for body in unbounded {
            let text = format!("fn a() {{ {body} }}");
            assert_eq!(rules(&text, Scope::Tooling), ["unbounded-loop"], "{body}");
        }
    }

    // Goal: a bare `from_fn` or `repeat` may be another function of that name, so its message
    // says to qualify it; a qualified source and an open range get no such hint.
    #[test]
    fn bare_sources_suggest_a_qualified_path() {
        let message = |body: &str| {
            let text = format!("fn a() {{ {body} }}");
            let report = check(Path::new("fixture.rs"), &text, Scope::Tooling);
            assert_eq!(report.violations.len(), 1, "{body}");
            report
                .violations
                .first()
                .map_or_else(String::new, |violation| violation.message.clone())
        };
        let hint = "call it by a qualified path such as `array::from_fn`";
        for body in ["for x in from_fn(|| Some(1)) {}", "for x in repeat(1).map(|v| v + 1) {}"] {
            assert!(message(body).contains(hint), "{body}");
        }
        assert!(message("for x in from_fn(|| Some(1)) {}").contains("the bare `from_fn`"));
        for body in ["for x in iter::repeat(1) {}", "for x in 0.. {}", "for x in a.cycle() {}"] {
            assert!(!message(body).contains(hint), "{body}");
        }
    }

    // Goal: a range with an end is bounded, and `take` or `zip` bound a range or an iterator
    // without one, unless `zip` pairs two unbounded iterators. `chain` is bounded when both
    // sides are. A function that is not in `core::iter` (`array::from_fn`) is not a source.
    #[test]
    fn bounded_iterators_pass() {
        let bounded = [
            "for step in 0..10 {}",
            "for step in 0..=10 {}",
            "for step in (0..10).rev() {}",
            "for step in (0..).take(3) {}",
            "for step in (0..).step_by(2).take(3) {}",
            "for step in (0..).take(3).map(|i| i * 2) {}",
            "for (step, cell) in (0_u32..).zip(cells) {}",
            "for (cell, step) in cells.iter().zip(0..) {}",
            "for cell in cells {}",
            "for cell in cells.iter().skip(1) {}",
            "for value in core::iter::repeat(1.0).take(3) {}",
            "for value in values.iter().cycle().take(6) {}",
            "for step in successors(Some(0_u32), |step| Some(step + 1)).take(3) {}",
            "for (value, cell) in repeat(1.0).zip(cells) {}",
            "for (cell, value) in cells.iter().zip(repeat_with(|| 1.0)) {}",
            "for (step, value) in (0..).zip(repeat(1.0).take(3)) {}",
            "for value in core::iter::repeat_n(1.0, 3) {}",
            "for value in core::iter::once(1.0) {}",
            "for value in text.repeat(3).chars() {}",
            "for value in core::array::from_fn::<f64, 3, _>(|i| 1.0) {}",
            "for value in array::from_fn::<f64, 3, _>(|i| 1.0) {}",
            "for value in Self::repeat(1.0) {}",
            "for step in my_mod::successors(0) {}",
            "for value in cells.iter().chain(other) {}",
            "for value in cells.iter().chain(repeat(&1.0)).take(3) {}",
            "for (step, value) in iter::zip(0.., cells) {}",
            "for (cell, value) in zip(cells, repeat(1.0)) {}",
            "for value in Iterator::take(Iterator::cycle(values.iter()), 3) {}",
            "for value in Iterator::chain(cells.iter(), other) {}",
            "for (step, value) in core::iter::Iterator::zip(0.., cells) {}",
            "for value in Iterator::cycle(values.iter()).take(3) {}",
            "for value in my_mod::Iterator::cycle(values.iter()) {}",
            "for value in Iterator::cycle() {}",
        ];
        for body in bounded {
            let text = format!("fn a() {{ {body} }}");
            assert_eq!(rules(&text, Scope::Tooling), NONE, "{body}");
        }
    }

    // Goal: `usize` is rejected in signatures, fields, public items and aliases, except in the
    // index module and in tooling. Private constants and const generics stay allowed.
    #[test]
    fn usize_rule_fires() {
        assert_eq!(rules("pub fn a(n: usize) {}", Scope::Crate), ["usize"]);
        assert_eq!(rules("fn a(n: usize) {}", Scope::Crate), ["usize"], "private functions too");
        assert_eq!(rules("fn a() -> usize { 0 }", Scope::Crate), ["usize"], "return types too");
        assert_eq!(rules("fn a(n: &[usize]) {}", Scope::Crate), ["usize"], "nested in a type");
        assert_eq!(rules("struct S { n: usize }", Scope::Crate), ["usize"]);
        assert_eq!(rules("enum E { A(usize) }", Scope::Crate), ["usize"], "variant fields too");
        assert_eq!(rules("pub const N: usize = 1;", Scope::Crate), ["usize"]);
        assert_eq!(rules("type I = usize;", Scope::Crate), ["usize"]);
        assert_eq!(rules("pub fn a(n: usize) {}", Scope::IndexModule), NONE);
        assert_eq!(rules("fn a(n: usize) {}", Scope::IndexModule), NONE);
        assert_eq!(rules("const N: usize = 1;", Scope::Crate), NONE);
        assert_eq!(rules("pub fn a<const N: usize>() {}", Scope::Crate), NONE);
        assert_eq!(rules("fn a() { let _n: usize = 1; }", Scope::Crate), NONE, "not a signature");
        assert_eq!(rules("pub fn a(n: usize) {}", Scope::Tooling), NONE);
        assert_eq!(rules("fn a(n: usize) {}", Scope::Tooling), NONE);
    }

    // Goal: a trait dictates the signatures of its impls, so those are exempt from the `usize`
    // rule. The trait's own declaration, inherent methods and functions nested in an impl are
    // not.
    #[test]
    fn usize_rule_exempts_trait_impls_only() {
        assert_eq!(rules("impl T for S { fn a(&self, n: usize) {} }", Scope::Crate), NONE);
        assert_eq!(rules("impl S { fn a(&self, n: usize) {} }", Scope::Crate), ["usize"]);
        assert_eq!(rules("trait T { fn a(&self, n: usize); }", Scope::Crate), ["usize"]);
        assert_eq!(rules("trait T { fn a(&self, n: usize) {} }", Scope::Crate), ["usize"]);
        let nested = "impl T for S { fn a(&self) { fn b(n: usize) {} } }";
        assert_eq!(rules(nested, Scope::Crate), ["usize"], "a nested function is not dictated");
        let inherent_inside = "impl T for S { fn a(&self) { impl R { fn b(n: usize) {} } } }";
        assert_eq!(rules(inherent_inside, Scope::Crate), ["usize"], "nor a nested inherent impl");
        let after = "impl T for S { fn a(&self) {} }\nimpl S { fn b(n: usize) {} }";
        assert_eq!(rules(after, Scope::Crate), ["usize"], "the exemption ends with the impl");
    }

    // Goal: `Default` derives and impls are rejected in nami crates.
    #[test]
    fn default_rule_fires() {
        assert_eq!(rules("#[derive(Debug, Default)]\nstruct S;", Scope::Crate), ["default"]);
        assert_eq!(rules("impl Default for S {}", Scope::Crate), ["default"]);
        assert_eq!(rules("#[derive(Default)]\nstruct S;", Scope::Tooling), NONE);
    }

    // Goal: `Vec` is rejected anywhere inside a field type, in structs, tuple structs and enum
    // variants. Types that merely contain the letters are not `Vec`.
    #[test]
    fn vec_field_rule_fires() {
        assert_eq!(rules("struct S { v: Vec<f64> }", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("struct S { v: Option<Vec<f64>> }", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("struct S { v: [Vec<f64>; 2] }", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("struct S { v: Box<[Vec<f64>]> }", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("struct S { v: (u32, std::vec::Vec<f64>) }", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("struct S(Vec<f64>);", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("enum E { A(Vec<f64>) }", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("enum E { A { v: Option<Vec<f64>> } }", Scope::Crate), ["vec-field"]);
        assert_eq!(rules("struct S { v: Box<[f64]> }", Scope::Crate), NONE);
        assert_eq!(rules("struct S { v: Option<Box<[f64]>> }", Scope::Crate), NONE);
        assert_eq!(rules("struct S { v: VecDeque<f64> }", Scope::Crate), NONE);
        assert_eq!(rules("struct S { v: Vec<f64> }", Scope::Tooling), NONE);
    }

    // Goal: `dyn` and function pointers are rejected in every crate but `xtask`, whatever the
    // file's scope, outside tests only (ADR-20261204-1111).
    #[test]
    fn kernel_indirection_rule_fires() {
        assert_eq!(rules("fn a(f: &dyn Fn()) {}", Scope::Kernels), ["kernel-indirection"]);
        assert_eq!(rules("fn a(f: fn(f64) -> f64) {}", Scope::Kernels), ["kernel-indirection"]);
        assert_eq!(rules("fn a(f: &dyn Fn()) {}", Scope::Crate), ["kernel-indirection"]);
        let covered = [
            "crates/kernels/src/lib.rs",
            "crates/solver/src/lib.rs",
            "crates/reference/tests/exact.rs",
            "apps/taskui/src/main.rs",
            "lints/src/lib.rs",
            "lints/uix/main.rs",
            "a-new-crate/src/lib.rs",
        ];
        for path in covered {
            assert_eq!(rules_at(path, "struct S { f: fn() }"), ["kernel-indirection"], "{path}");
        }
        for path in ["xtask/src/tidy.rs", "xtask/tests/tidy.rs", "lints/ui/recursion.rs"] {
            assert_eq!(rules_at(path, "fn a(f: &dyn Fn()) {}"), NONE, "{path}");
        }
        let in_tests = "#[cfg(test)]\nmod tests { fn a(f: &dyn Fn()) {} }";
        assert_eq!(rules(in_tests, Scope::Kernels), NONE);
        let message = &check(Path::new("a.rs"), "type F = fn();", Scope::Crate).violations[0];
        assert!(message.message.contains("outside xtask"), "{}", message.message);
    }

    // Goal: `dyn` and function pointer types inside macro tokens and attribute arguments, which
    // `syn` does not parse, are reported as well; a function item's `fn` and a string are not.
    // The `macro_rules!` cases also fire `declarative-macro`, which is not this test's subject.
    #[test]
    fn kernel_indirection_reads_macro_tokens() {
        let reported = [
            "fn a() { let v = vec![Box::new(f) as Box<dyn Fn(f64) -> f64>]; }",
            "thread_local! { static H: Slot<Option<fn()>> = Slot::new(None); }",
            "macro_rules! m { () => { fn(f64) -> f64 } }",
            "fn a() { assert!(call(f as unsafe extern \"C\" fn(u32)), \"message\"); }",
            "#[attr(f: fn(u8))]\nstruct S;",
            "#[attr(ty = Box<dyn Trait>)]\nfn a() {}",
            "#![attr(handler = fn())]",
            "fn a() {\n#[attr(f: fn(u8))]\nlet x = 1;\n}",
        ];
        let other_than_macros = |text: &str| -> Vec<&'static str> {
            let fired = rules(text, Scope::Crate);
            fired.into_iter().filter(|rule| *rule != "declarative-macro").collect()
        };
        for text in reported {
            assert_eq!(other_than_macros(text), ["kernel-indirection"], "{text}");
        }
        let silent = [
            "macro_rules! m { ($name:ident) => { fn $name(x: f64) -> f64 { x } } }",
            "macro_rules! m { () => { fn f(x: f64) -> f64 { x } } }",
            "fn a() { assert!(ready, \"dyn fn(x)\"); }",
            "fn a() { let v = vec![Box::new(f) as Box<impl Fn(f64)>]; }",
            "#[cfg(test)]\nmod t { fn a() { let v = vec![x as Box<dyn T>]; } }",
            "#[attr(name = \"dyn fn(x)\")]\nstruct S;",
            "#[derive(Clone, Debug)]\nstruct S;",
            "#[cfg(test)]\nmod t { #[attr(f: fn(u8))]\nfn a() {} }",
        ];
        for text in silent {
            assert_eq!(other_than_macros(text), NONE, "{text}");
        }
        assert_eq!(rules_at("xtask/src/a.rs", "fn a() { vec![x as Box<dyn T>]; }"), NONE);
    }

    // Goal: a row of the exception table excuses exactly as many functions of its name in its
    // file as it says, and nothing else; any other count is reported once, on the first line.
    #[test]
    fn indirection_exceptions_are_narrow() {
        let row = &super::INDIRECTION_EXCEPTIONS[0];
        let (path, name) = (row.path, row.function);
        assert_eq!(
            row.functions_with_indirection, 2,
            "the cases below are written for a row of two functions"
        );
        let pair =
            format!("#[cfg(a)]\nfn {name}(f: fn()) {{}}\n#[cfg(b)]\nfn {name}(f: fn()) {{}}");
        let excused = [
            pair.clone(),
            format!(
                "impl S {{ fn {name}(&self) {{ let f: &dyn Fn() = &|| {{}}; }} }}\n\
                     trait T {{ fn {name}(&self) -> Box<dyn U>; }}"
            ),
            format!("{pair}\nfn {name}() {{}}"),
        ];
        for text in &excused {
            assert_eq!(rules_at(path, text), NONE, "{text}");
        }
        let reported = [
            format!("{pair}\nfn other(f: fn()) {{}}"),
            format!("{pair}\nstruct S {{ f: fn() }}"),
            format!(
                "fn {name}() {{ fn inner(f: fn()) {{}} let g: &dyn Fn() = &|| {{}}; }}\n\
                 fn {name}(f: fn()) {{}}"
            ),
            format!(
                "fn {name}(f: fn()) {{ static TABLE: [fn(); 0] = []; }}\nfn {name}(f: fn()) {{}}"
            ),
            format!("fn {name}(f: fn()) {{ struct S {{ f: fn() }} }}\nfn {name}(f: fn()) {{}}"),
            format!("fn {name}(f: fn()) {{ vec![x as Box<dyn T>]; }}\nfn {name}(f: fn()) {{}}"),
            format!(
                "fn {name}(f: fn()) {{ thread_local! {{ static H: Cell<Option<fn()>> = \
                 Cell::new(None); }} }}\nfn {name}(f: fn()) {{}}"
            ),
            format!("#[attr(f: fn(u8))]\nfn {name}(f: fn()) {{}}\nfn {name}(f: fn()) {{}}"),
            format!(
                "fn {name}(f: fn()) {{ #[attr(f: fn(u8))]\nlet x = 1; }}\nfn {name}(f: fn()) {{}}"
            ),
        ];
        for text in &reported {
            assert_eq!(rules_at(path, text), ["kernel-indirection"], "{text}");
        }
        assert_eq!(rules_at("apps/taskui/src/other.rs", &pair).len(), 2, "{pair}");
        let miscounted = [
            format!("fn {name}() {{}}"),
            format!("fn {name}(f: fn()) {{}}"),
            format!("{pair}\nimpl S {{ fn {name}(&self) -> Box<dyn T> {{ make() }} }}"),
        ];
        for text in &miscounted {
            let report = check(Path::new(path), text, Scope::of_path(Path::new(path)));
            let [violation] = report.violations.as_slice() else {
                panic!(
                    "one report for the miscounted row, not {}: {text}",
                    report.violations.len()
                );
            };
            assert_eq!((violation.rule, violation.line), ("kernel-indirection", 1), "{text}");
            assert!(violation.message.contains("correct the row's count"), "{}", violation.message);
        }
    }

    // Goal: every row of the exception table names a file that exists and says why, so a row
    // never outlives its file unseen.
    #[test]
    fn indirection_exceptions_name_real_files() {
        for row in &super::INDIRECTION_EXCEPTIONS {
            let file = crate::workspace_root().join(row.path);
            assert!(file.is_file(), "the exception's file {} exists", row.path);
            assert!(!row.reason.is_empty(), "the exception for {} says why", row.function);
        }
    }

    // Goal: `unsafe` is rejected everywhere except in the allocation guard crate.
    #[test]
    fn unsafe_rule_fires() {
        assert_eq!(rules("fn a() { unsafe {} }", Scope::Tooling), ["unsafe"]);
        assert_eq!(rules("unsafe fn a() {}", Scope::Crate), ["unsafe"]);
        assert_eq!(rules("unsafe impl Send for S {}", Scope::Crate), ["unsafe"]);
        assert_eq!(rules("unsafe trait T {}", Scope::Crate), ["unsafe"]);
        assert_eq!(rules("trait T { unsafe fn a(); }", Scope::Crate), ["unsafe"]);
        assert_eq!(rules_at("crates/alloc-guard/src/lib.rs", "unsafe fn a() {}"), NONE);
    }

    // Goal: every kind of function body is visited, so its rules apply.
    #[test]
    fn all_function_kinds_are_visited() {
        assert_eq!(rules("impl S { fn a() { loop {} } }", Scope::Tooling), ["unbounded-loop"]);
        assert_eq!(rules("trait T { fn a() { loop {} } }", Scope::Tooling), ["unbounded-loop"]);
        assert_eq!(rules("fn a() { let _f = async {}; }", Scope::Tooling), ["async"]);
        assert_eq!(rules("pub static N: usize = 1;", Scope::Crate), ["usize"]);
        let enum_default = "#[derive(Default)]\nenum E { #[default] A }";
        assert_eq!(rules(enum_default, Scope::Crate), ["default"]);
    }

    // Goal: only `#[cfg(test)]` modules are exempt, and the exemption ends with the module.
    #[test]
    fn test_module_exemption_is_scoped() {
        let after_tests = "#[cfg(test)]\nmod t {}\nfn a(f: &dyn Fn()) {}";
        assert_eq!(rules(after_tests, Scope::Kernels), ["kernel-indirection"]);
        let other_condition = "#[cfg(unix)]\nmod m { fn a(f: &dyn Fn()) {} }";
        assert_eq!(rules(other_condition, Scope::Kernels), ["kernel-indirection"]);
    }

    // Goal: an `ignore` that a `cfg_attr` applies needs a reason too, at any depth of nesting
    // and in any position after the condition (ADR-0006).
    #[test]
    fn ignore_reason_rule_fires_in_conditional_attributes() {
        let fires = [
            "#[cfg_attr(miri, ignore)]\nfn a() {}",
            "#[cfg_attr(miri, inline, ignore)]\nfn a() {}",
            "#[cfg_attr(all(unix, miri), cfg_attr(test, ignore))]\nfn a() {}",
            "#[cfg_attr(miri, cfg_attr(unix, cfg_attr(test, ignore)))]\nfn a() {}",
        ];
        for text in fires {
            assert_eq!(rules(text, Scope::Tooling), ["ignore-reason"], "{text}");
        }
        let passes = [
            "#[cfg_attr(miri, ignore = \"slow under Miri\")]\nfn a() {}",
            "#[cfg_attr(miri, cfg_attr(unix, ignore = \"slow\"))]\nfn a() {}",
            "#[cfg_attr(ignore, inline)]\nfn a() {}",
        ];
        for text in passes {
            assert_eq!(rules(text, Scope::Tooling), NONE, "{text}");
        }
    }

    // Goal: `Rc`, `Arc`, `RefCell`, `Mutex` and `Cell` are banned in nami crates, anywhere in a
    // path, a type, an import or a macro body; `Cell` is allowed in `crates/alloc-guard` only,
    // and tooling may use them all (ADR-0033, point 5).
    #[test]
    fn shared_state_type_rule_fires() {
        let fires = [
            ("use std::rc::Rc;", "shared-state-type"),
            ("use std::sync::{Arc, Mutex};", "shared-state-type"),
            ("fn a(x: std::rc::Rc<u8>) {}", "shared-state-type"),
            ("fn a() { let _ = RefCell::new(1); }", "shared-state-type"),
            ("fn a() { let _ = vec![Rc::new(1)]; }", "shared-state-type"),
            ("struct S { count: Cell<u64> }", "shared-state-cell"),
        ];
        for (text, rule) in fires {
            let fired = rules_at("crates/solver/src/fixture.rs", text);
            assert!(fired.contains(&rule), "`{text}` must fire {rule}, fired {fired:?}");
        }
        let cell = "use std::cell::Cell;";
        assert_eq!(rules_at("crates/alloc-guard/src/lib.rs", cell), NONE, "alloc-guard's Cell");
        let arc = "use std::sync::Arc;";
        let fired = rules_at("crates/alloc-guard/src/lib.rs", arc);
        assert!(fired.contains(&"shared-state-type"), "alloc-guard is exempt from Cell only");
        assert_eq!(rules_at("xtask/src/fixture.rs", "use std::rc::Rc;"), NONE, "tooling");
        let lookalikes = "use crate::{CellIndex, CellPosition};\nfn rc() {}";
        assert_eq!(rules_at("crates/solver/src/fixture.rs", lookalikes), NONE, "other names");
    }

    // Goal: `#[ignore]` needs a reason.
    #[test]
    fn ignore_reason_rule_fires() {
        assert_eq!(rules("#[ignore]\nfn a() {}", Scope::Tooling), ["ignore-reason"]);
        assert_eq!(rules("#[ignore = \"slow\"]\nfn a() {}", Scope::Tooling), NONE);
    }

    // Goal: a small float literal outside a constant is a magic tolerance, in plain code and
    // in macro arguments; the threshold is exactly 1e-6, and zero and larger values pass.
    #[test]
    fn magic_tolerance_rule_fires() {
        let fires = [
            "fn a(rho: f64) -> f64 { rho.max(1.0e-12) }",
            "fn a(x: f64) -> bool { x < 1.0e-9 }",
            "fn a(x: f64) -> bool { x > -1.0e-12 }",
            "fn a(x: f64) -> bool { x < 1.0e-12_f64 }",
            "fn a(x: f64) -> bool { x < 0.000_000_5 }",
            "fn a(x: f64) -> bool { x < 1.0e-6 }",
            "fn a(x: f64) { assert!(x > 1.0e-12, \"positive\"); }",
            "fn a(x: f64) { assert!(f(x, [1.0e-12]), \"nested in a macro\"); }",
            "static FLOOR: f64 = 1.0e-12;",
            "fn a() -> f64 { const { 1.0e-12 } }",
        ];
        for text in fires {
            assert_eq!(rules_in_crate(text), ["magic-tolerance"], "{text}");
        }
        let passes = [
            "fn a(x: f64) -> bool { x < 1.0e-5 }",
            "fn a(x: f64) -> bool { x < 1.000_001e-6 }",
            "fn a(x: f64) -> bool { x > 0.0 && x < 1.0 }",
            "fn a(x: f64) -> bool { x < 1.0e12 }",
            "fn a(x: u32) -> bool { x < 1 }",
            "fn a(x: f64) { assert!(x > 0.5, \"large\"); }",
        ];
        for text in passes {
            assert_eq!(rules_in_crate(text), NONE, "{text}");
        }
    }

    // Goal: a tolerance is allowed in the initialiser of a `const` item, and that constant
    // must have a doc comment. `#[doc(hidden)]` is not one.
    #[test]
    fn tolerances_live_in_documented_constants() {
        let documented = "/// Relative change below round-off.\nconst TOLERANCE: f64 = 1.0e-12;";
        assert_eq!(rules_in_crate(documented), NONE);
        let derived = "/// Twice the round-off.\nconst TOLERANCE: f64 = 2.0 * (1.0e-12);";
        assert_eq!(rules_in_crate(derived), NONE);
        let associated =
            "impl S {\n    /// Floor of the scheme.\n    const FLOOR: f64 = 1.0e-9;\n}";
        assert_eq!(rules_in_crate(associated), NONE);
        let in_trait = "trait T {\n    /// Floor of the scheme.\n    const FLOOR: f64 = 1.0e-9;\n}";
        assert_eq!(rules_in_crate(in_trait), NONE);
        assert_eq!(rules_in_crate("const TOLERANCE: f64 = 1.0e-12;"), ["magic-tolerance"]);
        assert_eq!(rules_in_crate("impl S { const FLOOR: f64 = 1.0e-9; }"), ["magic-tolerance"]);
        assert_eq!(rules_in_crate("trait T { const FLOOR: f64 = 1.0e-9; }"), ["magic-tolerance"]);
        let hidden = "#[doc(hidden)]\nconst TOLERANCE: f64 = 1.0e-12;";
        assert_eq!(rules_in_crate(hidden), ["magic-tolerance"]);
        let large = "const CFL: f64 = 0.5;";
        assert_eq!(rules_in_crate(large), NONE, "a constant without a tolerance needs no doc");
        let after = "/// Documented.\nconst A: f64 = 1.0e-9;\nfn a(x: f64) -> bool { x < 1.0e-9 }";
        assert_eq!(rules_in_crate(after), ["magic-tolerance"], "the exemption ends with the item");
        let nested = "/// Outer.\nconst A: f64 = {\n    const B: f64 = 1.0e-9;\n    B\n};";
        assert_eq!(rules_in_crate(nested), ["magic-tolerance"], "the inner constant needs a doc");
    }

    // Goal: test code and tooling are exempt from the tolerance rule: `#[cfg(test)]` modules,
    // `#[test]` functions and files under `tests/`. The exemption ends with the test.
    #[test]
    fn tolerance_rule_exempts_test_code() {
        let literal = "fn a(x: f64) -> bool { x < 1.0e-9 }";
        assert_eq!(rules_in_crate(&format!("#[cfg(test)]\nmod tests {{ {literal} }}")), NONE);
        assert_eq!(rules_in_crate("#[test]\nfn a() { let _x = 1.0e-9; }"), NONE);
        assert_eq!(rules_at("crates/solver/tests/sod.rs", literal), NONE);
        assert_eq!(rules_at("xtask/src/example.rs", literal), NONE);
        let after = format!("#[test]\nfn t() {{}}\n{literal}");
        assert_eq!(rules_in_crate(&after), ["magic-tolerance"]);
        assert_eq!(rules_at("crates/solver/src/tests_helper.rs", literal), ["magic-tolerance"]);
    }

    // Goal: every way of naming `libm` is rejected outside `kernels::math`: a call, a type, a
    // `use` in each form, an `extern crate`, and a call inside macro arguments.
    #[test]
    fn direct_libm_ban_fires() {
        let fires = [
            "fn a(x: f64) -> f64 { libm::sqrt(x) }",
            "fn a(x: f64) -> f64 { ::libm::sqrt(x) }",
            "fn a(x: libm::Libm<f64>) {}",
            "use libm::sqrt;",
            "use libm;",
            "use libm as m;",
            "use ::libm::sqrt;",
            "use {core::f64::consts::PI, libm::sqrt};",
            "extern crate libm;",
            "fn a(x: f64) { assert!(libm::sqrt(x) >= 0.0, \"non-negative\"); }",
            "fn a(x: f64) -> f64 { f(&[libm::sqrt(x)]) }",
            "fn a(x: f64) -> f64 { g!(1.0, (h![libm::cbrt(x)])) }",
        ];
        for text in fires {
            assert_eq!(rules_in_crate(text), ["direct-libm"], "{text}");
            assert_eq!(rules_at("crates/kernels/src/reduce.rs", text), ["direct-libm"], "{text}");
            assert_eq!(rules_at("xtask/src/example.rs", text), ["direct-libm"], "{text}");
            assert_eq!(rules_at("crates/kernels/src/math.rs", text), NONE, "{text}");
        }
    }

    // Goal: the ban is on paths that start with `libm`, not on the letters.
    #[test]
    fn direct_libm_ban_is_exact() {
        let passes = [
            "fn a(x: f64) -> f64 { kernels::math::sqrt(x) }",
            "fn a(x: f64) -> f64 { crate::libm::sqrt(x) }",
            "fn a(libm: f64) -> f64 { libm + 1.0 }",
            "fn a(x: f64) -> f64 { libm_like::sqrt(x) }",
            "use kernels::math::sqrt;",
            "fn a(x: f64) { assert!(math::sqrt(x) >= 0.0, \"libm::sqrt is wrapped\"); }",
        ];
        for text in passes {
            assert_eq!(rules_in_crate(text), NONE, "{text}");
        }
    }

    // Goal: the `debug_assert!` family is rejected everywhere outside `crates/kernels`,
    // including in tests and nested inside another macro.
    #[test]
    fn debug_assert_ban_fires() {
        let fires = [
            "fn a(x: f64) { debug_assert!(x > 0.0, \"positive\"); }",
            "fn a(x: u32) { debug_assert_eq!(x, 1, \"one\"); }",
            "fn a(x: u32) { debug_assert_ne!(x, 1, \"not one\"); }",
            "fn a(x: f64) { core::debug_assert!(x > 0.0, \"positive\"); }",
            "fn a(x: f64) { assert!({ debug_assert!(x > 0.0, \"nested\"); true }, \"outer\"); }",
            "#[cfg(test)]\nmod tests { fn a(x: f64) { debug_assert!(x > 0.0, \"positive\"); } }",
        ];
        for text in fires {
            assert_eq!(rules_in_crate(text), ["debug-assert-placement"], "{text}");
            assert_eq!(rules_at("xtask/src/example.rs", text), ["debug-assert-placement"]);
            assert_eq!(rules_at("crates/kernels/src/update.rs", text), NONE, "{text}");
        }
        let passes = "fn a(x: f64) { assert!(x > 0.0, \"debug_assert! is for kernels\"); }";
        assert_eq!(rules_in_crate(passes), NONE);
    }

    // Goal: in a function where clippy's `float_cmp` is silent, `==` and `!=` with a float
    // literal, a float cast or a float parameter on either side are reported, closures
    // included, in every kind of function.
    #[test]
    fn float_eq_in_eq_fn_rule_fires() {
        let fires = [
            "fn eq(a: f64, b: f64) -> bool { a == b }",
            "fn ne(a: f64, b: f64) -> bool { a != b }",
            "fn is_nan(a: f64) -> bool { a != a }",
            "fn eq_exact(a: f32, b: f32) -> bool { a == b }",
            "fn almost_eq(a: &f64, b: &f64) -> bool { *a == *b }",
            "fn is_equal(a: &mut f64) -> bool { (*a) == 0.0 }",
            "fn equals(a: u32) -> bool { 0.5 == a as f64 }",
            "fn equals(a: u32) -> bool { f64::from(a) == -1.0 }",
            "fn equals(a: u32) -> bool { f(a) == 1f64 }",
            "fn eq(a: f64) -> bool { let c = || a == 2.5; c() }",
            "impl S { fn eq(&self, a: f64) -> bool { self.x == a } }",
            "impl PartialEq for S { fn eq(&self, other: &Self) -> bool { self.x == 0.0 } }",
            "trait T { fn eq(&self, a: f64) -> bool { a == 1.0 } }",
            "fn eq(a: u32) -> bool { let b: f64 = f(a); b == g(a) }",
            "fn eq(a: u32) -> bool { let c = |b: &f32| b == g(a); c(&h()) }",
            "fn eq(a: f64) -> bool { { let a = 1_u32; } a == g() }",
            "fn states_eq(a: [f64; 3], b: [f64; 3]) -> bool { a == b }",
            "fn states_eq(a: &[f32; 3]) -> bool { a[0] == g() }",
            "fn states_eq(a: &mut [f64]) -> bool { a[g()] != g() }",
            "fn eq(a: u32) -> bool { g(a) == f64::INFINITY }",
            "fn eq(a: u32) -> bool { g(a) != core::f32::NAN }",
            "fn eq(a: u32) -> bool { -f64::MAX == g(a) }",
            "fn eq(a: u32) -> bool { g(a) == f32::MIN_POSITIVE }",
            "fn eq(a: f64) -> bool { match g() { 0 => a == g(), _ => false } }",
            "fn eq(a: f64) -> bool { match g() { b if a == g() => b, _ => false } }",
            "fn eq(a: f64) -> bool { for i in 0..2_u32 { h(a == g(i)); } true }",
            "fn eq(a: f64) -> bool { let c = |a: u32| a == 1; c(1) && a == g() }",
            "fn eq(a: f64) -> bool { let a = a.to_bits(); h(a == 0); let a: f64 = g(); a == g() }",
        ];
        for text in fires {
            assert_eq!(rules_in_crate(text), ["float-eq-in-eq-fn"], "{text}");
        }
        let both = "fn eq(a: f64, b: f64) -> bool { a == b || a != 1.0 }";
        assert_eq!(rules_in_crate(both), ["float-eq-in-eq-fn", "float-eq-in-eq-fn"]);
    }

    // Goal: the rule is silent outside the functions it covers, on comparisons it cannot show
    // to be between floats, in test code and in tooling. A nested function is judged by its
    // own name.
    #[test]
    fn float_eq_in_eq_fn_rule_passes() {
        let passes = [
            "fn same(a: f64, b: f64) -> bool { a == b }",
            "fn eq(a: u32, b: u32) -> bool { a == b }",
            "fn eq(a: u32) -> bool { a == 1 && a as u64 == 2 }",
            "fn eq(a: f64, b: f64) -> bool { a < b || a > 1.0 }",
            "fn eq(a: f64, b: f64) -> bool { a.to_bits() == b.to_bits() }",
            "fn eq((a, b): (f64, f64)) -> bool { a.to_bits() == b.to_bits() }",
            "fn eq(a: [f64; 2], b: [f64; 2]) -> bool { a.len() == b.len() }",
            "fn eq(a: f64) -> bool { fn inner(b: f64) -> bool { b == 1.0 } inner(a) }",
            "fn eq(a: [u32; 2], b: &[u32]) -> bool { a[0] == 1 && b == g() }",
            "fn eq(a: Option<f64>) -> bool { a == g() }",
            "fn eq(a: u32) -> bool { a == u32::MAX || a == f64::RADIX || a == MAX }",
            "fn eq(a: u32) -> bool { a == f64::MANTISSA_DIGITS || a == NAN }",
            "fn eq(a: f64) -> bool { let a = a.to_bits(); a == 0 }",
            "fn eq(a: f64) -> bool { let (a, _) = (a.to_bits(), 1); a == 0 }",
            "fn eq(a: f64) -> bool { let c = |a: u32| a == 1; c(2) }",
            "fn eq(a: f64) -> bool { let c = |a| a == g(); c(2) }",
            "fn eq(a: f64) -> bool { match a.to_bits() { a if a == 0 => true, a => a == 1 } }",
            "fn eq(a: f64) -> bool { for a in 0..2_u32 { h(a == 1); } a < 1.0 }",
        ];
        for text in passes {
            assert_eq!(rules_in_crate(text), NONE, "{text}");
        }
        let nested_eq = "fn same() -> bool { fn eq(b: f64) -> bool { b == 1.0 } eq(0.5) }";
        assert_eq!(rules_in_crate(nested_eq), ["float-eq-in-eq-fn"], "judged by its own name");
        let literal = "fn eq(a: f64) -> bool { a == 1.0 }";
        assert_eq!(rules_in_crate(&format!("#[cfg(test)]\nmod tests {{ {literal} }}")), NONE);
        assert_eq!(rules_in_crate("#[test]\nfn eq_holds() { let _x = 1.0 == 1.0; }"), NONE);
        assert_eq!(rules_at("crates/solver/tests/eq.rs", literal), NONE);
        assert_eq!(rules_at("xtask/src/example.rs", literal), NONE);
        assert_eq!(rules_at("crates/kernels/src/example.rs", literal), ["float-eq-in-eq-fn"]);
    }

    // Goal: an `async` closure is rejected everywhere, test code included, however it captures
    // and wherever it is nested; a plain closure and a `move` closure are not.
    #[test]
    fn async_closures_are_reported() {
        let fires = [
            "fn a() { let _f = async || {}; }",
            "fn a() { let _f = async move |x: u32| x; }",
            "fn a() { let _f = |x: u32| async move || x; }",
            "const F: () = { let _f = async || (); };",
            "#[cfg(test)]\nmod tests { fn a() { let _f = async || {}; } }",
        ];
        for text in fires {
            assert_eq!(rules(text, Scope::Tooling), ["async-closure"], "{text}");
            assert_eq!(rules_in_crate(text), ["async-closure"], "{text}");
        }
        let both = "fn a() { let _f = async || async {}; }";
        assert_eq!(rules(both, Scope::Tooling), ["async", "async-closure"]);
        assert_eq!(
            rules("fn a() { let _f = || {}; let _g = move |x: u32| x; }", Scope::Tooling),
            NONE
        );
    }

    // Goal: in the lint library, an entry that does not sort after the one before it is
    // reported in each list, and only there; sorted lists and other directories pass.
    #[test]
    fn lint_library_lists_are_sorted() {
        let library = "lints/src/lib.rs";
        let fires = [
            "declare_lint! { pub B, Deny, \"b\" }\nd::declare_lint! { pub A, Deny, \"a\" }",
            "declare_tool_lint! { pub a::B, Deny, \"b\" }\ndeclare_lint! { pub A, Deny, \"\" }",
            "declare_lint! { pub FLOATS_A, Deny, \"\" }\ndeclare_lint! { pub FLOAT_B, Deny, \"\" }",
            "declare_lint_pass!(B => [B]);\ndeclare_lint_pass!(A => [A]);",
            "declare_lint_pass!(NB => []);\ndeclare_lint_pass!(Na => []);",
            "impl<'t> LateLintPass<'t> for B {}\nimpl rustc_lint::EarlyLintPass for A {}",
            "fn register_lints(s: &mut S) { s.register_lints(&[B]); s.register_lints(&[A]); }",
            "fn register_lints(s: &mut S) { s.register_lints(&[A]); s.register_lints(&[A]); }",
            "fn register_lints(s: &mut S) { s.register_lints(&[A, B]); }",
            "fn register_lints(s: &mut S) {\n    s.register_late_lint_pass(f(B));\n    \
                 s.register_early_lint_pass(f(A));\n}",
            "fn register_lints(s: &mut S) {\n    s.note(a, b);\n    \
                 s.register_late_lint_pass(f(B));\n    s.register_early_lint_pass(f(A));\n}",
        ];
        for text in fires {
            assert_eq!(rules_at(library, text), ["lint-library-order"], "{text}");
            assert_eq!(rules_at("lints/src/other.rs", text), ["lint-library-order"], "{text}");
            assert_eq!(rules_at("xtask/src/example.rs", text), NONE, "{text}");
        }
        let unsorted_list = "//! - `nami_b`: b.\n//! - `nami_a`: a.";
        assert_eq!(rules_at(library, unsorted_list), ["lint-library-order"]);
        assert_eq!(rules_at("lints/src/other.rs", unsorted_list), NONE, "only the root's list");
        let passes = [
            "//! - `nami_a`: a.\n//!   more.\n//! Text.\n//! - `nami_b`: b.\nmod b;\nmod a;",
            "declare_lint! { pub A, Deny, \"\" }\ndeclare_lint! { pub B, Deny, \"\" }",
            "declare_tool_lint! { pub z::A, Deny, \"\" }\ndeclare_lint! { pub B, Deny, \"\" }",
            "declare_lint! { pub FLOAT_B, Deny, \"\" }\ndeclare_lint! { pub FLOATS_A, Deny, \"\" }",
            "declare_lint_pass!(FloatB => []);\ndeclare_lint_pass!(FloatsA => []);",
            "declare_lint_pass!(A => [A]);\nimpl<'t> LateLintPass<'t> for A {}\nstruct B;",
            "impl Other for B {}\nimpl Other for A {}\nmacro_rules! b { () => {} }\nb!();",
            "fn register_lints(s: &mut S) { s.register_lints(&[A]); s.register_lints(&[B]); }",
            "fn other(s: &mut S) { s.register_lints(&[B, A]); s.register_lints(&[A]); }",
            "fn register_lints(s: &mut S) {\n    s.register_late_lint_pass(Box::new(|_| f(A)));\n\
                 s.register_late_lint_pass(Box::new(|_| f(B)));\n}",
            "fn register_lints(s: &mut S) { s.register_late_lint_pass(f(B)); s.note(A); }",
        ];
        for text in passes {
            assert_eq!(rules_at(library, text), NONE, "{text}");
        }
    }

    // Goal: each report of the lint library's order names what is wrong, points at the entry to
    // move or the shared call to split, and says how to fix it.
    #[test]
    fn lint_library_reports_name_the_entry() {
        let library = "lints/src/lib.rs";
        let messages = |text: &str| -> Vec<String> {
            let path = Path::new(library);
            let report = check(path, text, Scope::of_path(path));
            report.violations.into_iter().map(|violation| violation.message).collect()
        };
        let lines = |text: &str| -> Vec<u32> {
            let path = Path::new(library);
            let report = check(path, text, Scope::of_path(path));
            report.violations.iter().map(|violation| violation.line).collect()
        };
        let late = "declare_lint_pass!(C => []);\n\ndeclare_lint_pass!(B => []);\nstruct A;";
        assert_eq!(lines(late), [3], "the entry that is out of order is reported");
        let call = "fn register_lints(s: &mut S) {\n    s.register_lints(&[A]);\n    \
                    s.register_lints(&[B,\n        C]);\n}";
        assert_eq!(lines(call), [3], "a shared call is reported at its first name");
        let both = messages("fn register_lints(s: &mut S) { s.register_lints(&[B, A]); }");
        assert_eq!(both.len(), 2, "out of order, and shared: {both:?}");
        let repeated = messages("declare_lint_pass!(A => []);\ndeclare_lint_pass!(A => []);");
        assert!(repeated[0].contains("repeats `A`"));
        assert!(repeated[0].contains("remove one"));
        let unsorted = messages("declare_lint_pass!(B => []);\ndeclare_lint_pass!(A => []);");
        assert!(unsorted[0].contains("sorts before `B`; move it"), "{unsorted:?}");
        let shared = messages("fn register_lints(s: &mut S) { s.register_lints(&[A, B]); }");
        assert!(shared[0].contains("names `A` and more lints"), "{shared:?}");
    }

    /// The rules among the naming rules that fire on `text` at `relative`, with their lines.
    fn naming_at(relative: &str, text: &str) -> Vec<(&'static str, u32)> {
        let path = Path::new(relative);
        let report = check(path, text, Scope::of_path(path));
        let naming = ["abbreviation", "qualifier-last", "callbacks-last"];
        report
            .violations
            .iter()
            .filter(|violation| naming.contains(&violation.rule))
            .map(|violation| (violation.rule, violation.line))
            .collect()
    }

    /// The messages of the naming rules on `text` in an ordinary nami crate.
    fn naming_messages(text: &str) -> Vec<String> {
        let path = Path::new("crates/solver/src/example.rs");
        let report = check(path, text, Scope::of_path(path));
        let naming = ["abbreviation", "qualifier-last", "callbacks-last"];
        report
            .violations
            .into_iter()
            .filter(|violation| naming.contains(&violation.rule))
            .map(|violation| violation.message)
            .collect()
    }

    // Goal: a binding, parameter, field, function or constant that a nami crate names with a
    // qualifier first is reported, with the name rewritten, also where a trait chose it or a
    // macro call declares it; a test function's name and a type are not, and nor is anything
    // outside nami crates.
    #[test]
    fn qualifier_last_rule_fires() {
        let crate_file = "crates/solver/src/example.rs";
        let fires = |text: &str| naming_at(crate_file, text);
        assert_eq!(fires("const MAX_STEPS: u32 = 1;"), [("qualifier-last", 1)], "a constant");
        assert_eq!(fires("static MIN_DT: f64 = 1.0;"), [("qualifier-last", 1)], "a static");
        assert_eq!(fires("struct S {\n    num_cells: u32,\n}"), [("qualifier-last", 2)]);
        assert_eq!(fires("fn total_mass() {}"), [("qualifier-last", 1)], "a function");
        assert_eq!(fires("fn a(n_cells: u32) {}"), [("qualifier-last", 1)], "a parameter");
        assert_eq!(fires("fn a() {\n    let first_cell = 1;\n}"), [("qualifier-last", 2)]);
        assert_eq!(fires("fn a() { let f = |last_cell: u32| last_cell; }").len(), 1, "closure");
        assert_eq!(fires("fn a() { for count_x in 0..2 {} }").len(), 1, "a `for` binding");
        assert_eq!(fires("fn a() { match b { Some(max_y) => {} } }").len(), 1, "a match arm");
        assert_eq!(fires("fn a() { if let Some(min_z) = b {} }").len(), 1, "an `if let`");
        assert_eq!(fires("impl S { fn max_x(&self) {} }").len(), 1, "an inherent method");
        assert_eq!(fires("impl S { const MAX_X: u32 = 1; }").len(), 1, "an inherent constant");
        assert_eq!(fires("trait T { fn max_x(&self, n_y: u32); }").len(), 2, "a trait's own");
        assert_eq!(fires("trait T { const MAX_X: u32; }").len(), 1, "a trait's own constant");
        assert_eq!(fires("fn a<const N_X: usize>() {}").len(), 1, "a const parameter");
        let none: [(&str, u32); 0] = [];
        assert_eq!(fires("const STEPS_MAX: u32 = 1;\nfn cells_count(n: u32) {}"), none);
        assert_eq!(fires("const MAX: u32 = 1;\nfn max_() {}\nfn maximum() {}"), none, "no rest");
        assert_eq!(fires("struct MaxNorm;\ntrait MinMod {}\nenum Max { First }"), none, "types");
        assert_eq!(fires("fn a() { match b { MAX_X => {} } }"), none, "a constant matched");
        assert_eq!(fires("#[test]\nfn first_cell_is_interior() {}"), none, "a test's name");
        assert_eq!(fires("fn a() { let r#max_x = 1; }").len(), 1, "a raw identifier");
        assert_eq!(fires("fn a(_max_dt: f64) {}").len(), 1, "a leading underscore");
        let written = "fn a(maximum_speed: f64, minimum_dt: f64, number_of_cells: u32) {}";
        assert_eq!(fires(written).len(), 3, "qualifiers written out");
        let spelled = naming_messages("fn a(number_of_cells: u32, maximum_speed: f64) {}");
        assert!(spelled[0].contains("`cells_count`"), "{spelled:?}");
        assert!(spelled[1].contains("`speed_max`"), "{spelled:?}");
        assert_eq!(fires("fn a(maximal: f64, numbers: u32) {}"), none, "other words");
        let underscored = naming_messages("fn a(__n_cells: u32) {}");
        assert!(underscored[0].contains("`__cells_count`"), "kept in the rewrite: {underscored:?}");
        let raw_constant = "const STEPS_MAX: u32 = 1;\nfn a() { match b { r#MAX_X => {} } }";
        assert_eq!(fires(raw_constant), none, "a raw constant matched is no binding");
        let in_test = "#[test]\nfn a() { let max_x = 1; }";
        assert_eq!(fires(in_test).len(), 1, "a binding in a test is still checked");
        let dictated = "impl T for S { fn max_x(&self, n_y: u32) {} }";
        assert_eq!(fires(dictated).len(), 2, "a trait's names are not exempt from this rule");
        assert_eq!(fires("impl T for S { const MAX_X: u32 = 1; }").len(), 1, "nor its constants");
        let in_macro = "thread_local! { static MAX_X: u32 = 1; }
fn a() { assert!(b.all(|n_x| n_x)); }";
        assert_eq!(fires(in_macro).len(), 2, "names declared in a macro call");
        let nested = "impl T for S { fn a(&self) { fn max_x() {} } }";
        assert_eq!(fires(nested).len(), 1, "a nested function is not dictated");
        let inherent = "impl T for S { fn a(&self) { impl R { fn max_x() {} } } }";
        assert_eq!(fires(inherent).len(), 1, "nor a nested inherent impl's method");
        let after = "impl T for S { fn a(&self) {} }\nimpl S { fn max_x() {} }";
        assert_eq!(fires(after), [("qualifier-last", 2)], "the exemption ends with the impl");
        assert_eq!(naming_at("xtask/src/a.rs", "fn max_x() {}"), none, "tooling is not a crate");
        let messages = naming_messages("const MAX_STEPS: u32 = 1;\nfn n_cells() {}");
        assert!(messages[0].contains("`MAX_STEPS`"));
        assert!(messages[0].contains("`STEPS_MAX`"));
        assert!(messages[0].contains("qualifier `max`"), "{messages:?}");
        assert!(messages[1].contains("`cells_count`"), "`n_` becomes `_count`: {messages:?}");
    }

    // Goal: every name the code declares is split into segments at `_`, at a change from lower
    // to upper case and between letters and digits, and a segment that is a forbidden
    // abbreviation or its plural is reported, in every crate and in `lints/ui/`, the dylint
    // lints' compiler test input, like any other directory; names the code only uses and names
    // a trait dictates are not.
    #[test]
    fn abbreviation_rule_fires() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let none: [(&str, u32); 0] = [];
        assert_eq!(tooling("fn a() {\n    let tmp = 1;\n}"), [("abbreviation", 2)], "a binding");
        assert_eq!(tooling("fn a(buf_len: u32) {}").len(), 1, "a segment of a parameter");
        assert_eq!(tooling("struct ReadBuf;").len(), 1, "a segment after a case change");
        assert_eq!(tooling("fn idx2() {}").len(), 1, "a segment before a digit");
        assert_eq!(tooling("fn a(r#tmp: u32) {}").len(), 1, "a raw identifier");
        assert_eq!(tooling("fn a2val() {}").len(), 1, "a segment after a digit");
        assert_eq!(tooling("const SRC_DIR: u32 = 1;").len(), 1, "a constant, in upper case");
        assert_eq!(tooling("static DST: u32 = 1;").len(), 1, "a static");
        assert_eq!(tooling("struct S { ctx: u32 }").len(), 1, "a field");
        assert_eq!(tooling("enum E { Info }").len(), 1, "a variant");
        assert_eq!(tooling("trait Data {}\ntype Res = u32;").len(), 2, "a trait and an alias");
        assert_eq!(tooling("union TmpBits { a: u32 }\nmod cfg {}").len(), 2, "union, module");
        assert_eq!(tooling("fn a<Val>() {}").len(), 1, "a generic parameter");
        assert_eq!(tooling("use a::Reader as BufReader;").len(), 1, "a `use` rename");
        assert_eq!(tooling("fn a() { b.map(|ret| ret); }").len(), 1, "a closure parameter");
        assert_eq!(tooling("trait T { fn a(&self, cnt: u32); type Temp; }").len(), 2, "trait");
        assert_eq!(tooling("impl S { fn a(&self, cnt: u32) {} }").len(), 1, "an inherent method");
        assert_eq!(tooling("impl S { type Temp = u32; }").len(), 1, "an inherent associated type");
        let test = "#[test]\nfn reads_data() {}";
        assert_eq!(tooling(test).len(), 1, "a test's name is still checked");
        let used = "use std::io::BufReader;\n#[cfg_attr(test, derive(Debug))]\nstruct Reader;";
        assert_eq!(tooling(used), none, "names the code only uses");
        let written = "fn configuration(metadata: u32, temporary: u32, buffer: u32) {}";
        assert_eq!(tooling(written), none, "words written out, and a longer segment");
        assert_eq!(tooling("fn a(_: u32, _tmp: u32, __: u32) {}").len(), 1, "underscores");
        let dictated = "impl Write for S { fn write(&mut self, buf: &[u8]) {} type Res = u32; }";
        assert_eq!(tooling(dictated), none, "a trait dictates the names of its implementations");
        let body = "impl Write for S { fn write(&mut self, buf: &[u8]) { let tmp = buf; } }";
        assert_eq!(tooling(body).len(), 1, "but not the bindings in their bodies");
        let visitor =
            "impl<'ast> Visit<'ast> for S { fn visit_item(&mut self, ctx_item: &u32) {} }";
        assert_eq!(
            tooling(visitor).len(),
            1,
            "syn's visitor leaves its parameters' names to the code"
        );
        let conversion = "impl From<u32> for S { fn from(src_value: u32) -> Self { S } }";
        assert_eq!(tooling(conversion).len(), 1, "and so do the conversions");
        let names = "impl syn::visit::Visit for S { fn visit_data(&mut self, node: &u32) {} }";
        assert_eq!(tooling(names), none, "but not their methods' names");
        assert_eq!(naming_at("crates/solver/src/a.rs", "fn a(idx: u32) {}").len(), 1, "crates");
        assert_eq!(naming_at("lints/ui/a.rs", "fn a(idx: u32) {}").len(), 1, "compiler input");
        let messages = naming_messages("fn a(dst: u32, info: u32) {}");
        assert!(messages[0].contains("`dst`"));
        assert!(messages[0].contains("write target"));
        assert!(messages[1].contains("`info` says nothing of what the value is"), "{messages:?}");
        let plurals = "fn a(vals: u32, bufs: u32, src_files: u32, idxs: u32, datas: u32) {}";
        assert_eq!(tooling(plurals).len(), 5, "plurals, beside singular segments");
        assert_eq!(tooling("fn a(values: u32, buffers: u32, sources: u32) {}"), none, "words");
        assert_eq!(tooling("fn a() { let ptr = b; }").len(), 1, "`ptr`");
        let dealloc = "impl GlobalAlloc for A { fn dealloc(&self, ptr: *mut u8, layout: L) {} }";
        assert_eq!(tooling(dealloc), none, "`ptr` where a trait chose it");
        let fill = "impl TryRng for A { fn try_fill_bytes(&mut self, dst: &mut [u8]) {} }";
        assert_eq!(tooling(fill), none, "`dst` where a trait chose it");
    }

    // Goal: a trait's implementation keeps only the parameter names that a trait outside the
    // tree dictates; every other parameter it names is read, such as one that the trait
    // declares as `_` or `_name`, whose name clippy's `renamed_function_params` leaves to it.
    #[test]
    fn abbreviation_reads_trait_parameters() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let local = "trait Sink { fn put(&mut self, _: u32); }\n\
                     impl Sink for Log { fn put(&mut self, tmp: u32) {} }";
        assert_eq!(tooling(local), [("abbreviation", 2)], "a trait's `_` parameter");
        let marked = "impl Sink for Log { fn put(&mut self, idx: u32) {} }";
        assert_eq!(tooling(marked).len(), 1, "a trait declared in another file");
        let lint = "impl<'tcx> LateLintPass<'tcx> for L {\n    \
                    fn check_expr(&mut self, ctx: &LateContext<'tcx>, e: &Expr<'tcx>) {}\n}";
        assert_eq!(tooling(lint), [("abbreviation", 2)], "rustc's `_` parameters");
        let other = "impl Write for S { fn write_all(&mut self, src: &[u8]) {} }";
        assert_eq!(tooling(other).len(), 1, "a name other than the row's");
        let pattern = "impl Write for S { fn write(&mut self, (buf, tmp): (u8, u8)) {} }";
        assert_eq!(tooling(pattern).len(), 2, "a row's name only as the whole parameter");
        let shadowed = "impl GlobalAlloc for A { fn dealloc(&self, buf: *mut u8) {} }";
        assert_eq!(tooling(shadowed).len(), 1, "another trait's row");
        for (name, parameters) in super::DICTATED_PARAMETERS {
            for parameter in parameters {
                let text = format!("fn a({parameter}: u32) {{}}");
                assert_eq!(tooling(&text).len(), 1, "{name}'s `{parameter}` is reported elsewhere");
            }
        }
    }

    // Goal: the names that a macro call declares are read where its tokens parse: as items,
    // expressions or statements, else each group after a `=>`, with a `macro_rules!` body's
    // `$` variables and repetitions read as plain Rust and its arm's `$vis:vis` left out; the
    // bindings of a `matches!` pattern, guard included, are read too.
    #[test]
    fn abbreviation_reads_macro_calls() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let none: [(&str, u32); 0] = [];
        let thread_local = "thread_local! { static TMP_BITS: u32 = 1; }";
        assert_eq!(tooling(thread_local).len(), 1, "an item declared in a macro call");
        let argument = "fn a() { assert!(b.iter().all(|val| val > 0), \"c\"); }";
        assert_eq!(tooling(argument).len(), 1, "a closure in a macro's arguments");
        let rules = "macro_rules! m { () => { fn tmp() {} }; (x) => { let buf = 1; }; }";
        assert_eq!(tooling(rules).len(), 2, "items and statements in a `macro_rules!` body");
        let variables = "macro_rules! m { ($name:ident) => { fn $name(tmp: u32) {} }; }";
        assert_eq!(tooling(variables).len(), 1, "a body with `$` variables");
        let repeated = "macro_rules! m { ($($x:ident),*) => { $( fn $x(buf: u32) {} )* }; }";
        assert_eq!(tooling(repeated).len(), 1, "a repetition, read once");
        let separated = "macro_rules! m { () => { $( let a = 1; )+ $( fn tmp() {} );? }; }";
        assert_eq!(tooling(separated).len(), 1, "separators and operators dropped");
        let bare = "macro_rules! m { () => { fn val() -> u32 { $ } }; }";
        assert_eq!(tooling(bare), none, "a lone `$` stays, and the body does not parse");
        assert_eq!(tooling("macro_rules! tmp_rules { () => {}; }").len(), 1, "the macro's name");
        assert_eq!(tooling("fn a() { m!(let tmp = 1;); }").len(), 1, "statements in a call");
        let arms = "fn a() { m!(=> tmp); n!(a => { fn tmp() {} }); }";
        assert_eq!(tooling(arms).len(), 1, "a call's arms; an arrow before no group reads nothing");
        let mixed = "fn a() { n!(x, { let tmp = 1; } => { let buf = 2; }); }";
        assert_eq!(tooling(mixed).len(), 1, "what precedes an arrow is not read");
        let crate_file = |text: &str| naming_at("crates/solver/src/example.rs", text);
        let pattern = "fn a() { matches!(b, Some(max_len) | Ok(tmp)); }";
        assert_eq!(crate_file(pattern).len(), 2, "the bindings of a `matches!` pattern");
        let guarded = "fn a() { core::matches!(b, Some(max_len) if max_len > c(|val| val),); }";
        assert_eq!(crate_file(guarded).len(), 2, "with a guard, its closure, and a comma");
        let raw = "fn a() { r#matches!(b, Some(tmp)); }";
        assert_eq!(crate_file(raw).len(), 1, "a raw `r#matches!`");
        let visibility = "macro_rules! m { ($vis:vis $name:ident) => \
                          { $vis struct $name { max_len: usize } }; }";
        assert_eq!(crate_file(visibility).len(), 1, "a body whose `$vis` declares no name");
        let nested = "macro_rules! m { ($($v:vis),*) => { $( $v fn buf() {} )* }; }";
        assert_eq!(tooling(nested).len(), 1, "a `$v:vis` declared inside a repetition");
        let other_kind = "macro_rules! m { ($v:ident) => { struct $v { tmp: usize } }; }";
        assert_eq!(tooling(other_kind).len(), 1, "only a `vis` fragment is left out");
        let large = format!("macro_rules! m {{ () => {{ {} }}; }}", "a; ".repeat(50_001));
        assert_eq!(tooling(&large), [("abbreviation", 1)], "an arm too large to read");
        let messages = naming_messages(&large);
        assert!(messages[0].contains("too large for the naming rules"), "{messages:?}");
        let wide = format!("macro_rules! m {{ ({}) => {{}}; }}", "a, ".repeat(50_001));
        assert_eq!(tooling(&wide).len(), 1, "a matcher too large to read");
        let per_arm = "macro_rules! m { ($vis:vis) => {}; \
                       ($vis:ident) => { struct $vis { max_len: usize } }; }";
        assert_eq!(crate_file(per_arm).len(), 1, "a `$vis:vis` in another arm leaves `$vis`");
    }

    // Goal: a `macro_rules!` body that parses as none of items, expressions or statements is
    // read as named fields, match arms or parameters; and a call of a `macro_rules!` macro
    // defined before it in the file declares the names that it passes to the body to declare,
    // not those that the body only uses; a call too large to match is reported.
    #[test]
    fn naming_rules_read_macro_fragments_and_passed_names() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let crate_file = |text: &str| naming_at("crates/solver/src/example.rs", text);
        let none: [(&str, u32); 0] = [];
        let fields = "macro_rules! m { ($f:ident) => { pub $f: u32, pub tmp_len: u32, }; }";
        assert_eq!(tooling(fields).len(), 1, "a body of named fields");
        let match_arms = "macro_rules! m { () => { Some(val) => 1, None => 2, }; }";
        assert_eq!(tooling(match_arms).len(), 1, "a body of match arms");
        let parameters = "macro_rules! m { () => { buf: &[u8], mut pos: u32 }; }";
        assert_eq!(tooling(parameters).len(), 1, "a body of parameters");
        assert_eq!(tooling("macro_rules! m { () => { a b }; }"), none, "none of these");
        let make = "macro_rules! make { ($name:ident) => { fn $name() {} }; }\nmake!(tmp);";
        assert_eq!(tooling(make), [("abbreviation", 2)], "a name that a call passes");
        let earlier = "make!(tmp);\nmacro_rules! make { ($name:ident) => { fn $name() {} }; }";
        assert_eq!(tooling(earlier), none, "a call before the definition");
        let used = "macro_rules! show { ($name:ident) => { f($name) }; }\nfn a() { show!(tmp); }";
        assert_eq!(tooling(used), none, "a name that the body only uses");
        let qualified = "macro_rules! m { ($($f:ident),*) => { struct S { $($f: u32,)* } }; }\n\
                         m!(cell, num_cells);";
        assert_eq!(crate_file(qualified), [("qualifier-last", 2)], "a field passed in a list");
        let large =
            format!("macro_rules! m {{ ($($x:tt)*) => {{}}; }}\nm!({});", "a; ".repeat(50_001));
        assert_eq!(tooling(&large), [("abbreviation", 2)], "a call too large to match");
        let messages = naming_messages(&large);
        assert!(messages[0].contains("this call of a macro has tokens, too large"), "{messages:?}");
    }

    // Goal: a parameter that is not a callback may not follow one; a callback is a function
    // pointer, an `impl` or `dyn` `Fn`, `FnMut` or `FnOnce`, or a generic parameter that one of
    // them bounds, behind references, parentheses, `Box`, `Arc`, `Rc` and `Option`. A trait's
    // implementation keeps the trait's order.
    #[test]
    fn callbacks_last_rule_fires() {
        let fires = |text: &str| naming_at("xtask/src/example.rs", text);
        let one = [("callbacks-last", 1)];
        assert_eq!(fires("fn a(f: impl Fn(), b: u32) {}"), one, "an `impl Fn`");
        assert_eq!(fires("fn a(f: &dyn FnMut(), b: u32) {}"), one, "a `&dyn FnMut`");
        assert_eq!(fires("fn a(f: &mut (dyn FnOnce()), b: u32) {}"), one, "in parentheses");
        assert_eq!(fires("fn a(f: Box<dyn Fn()>, b: u32) {}"), one, "in a `Box`");
        assert_eq!(fires("fn a(f: fn(), b: u32) {}"), one, "a function pointer");
        assert_eq!(fires("fn a<F: Fn()>(f: F, b: u32) {}"), one, "a bounded generic");
        assert_eq!(fires("fn a<F>(f: F, b: u32) where F: core::ops::Fn() {}"), one, "`where`");
        assert_eq!(fires("fn a(b: u32, f: fn(), c: u32) {}"), one, "in the middle");
        assert_eq!(fires("impl S { fn a(&self, f: fn(), b: u32) {} }"), one, "a method");
        assert_eq!(fires("trait T { fn a(&self, f: fn(), b: u32); }"), one, "a trait's own");
        let none: [(&str, u32); 0] = [];
        assert_eq!(fires("fn a(b: u32, f: impl Fn(), g: fn()) {}"), none, "callbacks last");
        assert_eq!(fires("fn a(&self, f: fn()) {}"), none, "after the receiver");
        assert_eq!(fires("fn a<F: Clone>(f: F, b: u32) {}"), none, "a generic, not a callback");
        assert_eq!(fires("fn a<F>(f: F, b: u32) where F: Clone {}"), none, "nor bounded later");
        assert_eq!(fires("fn a<F>(f: F, b: u32) where Vec<F>: Fn() {}"), none, "not a name");
        assert_eq!(fires("fn a(f: Box<u32>, g: Box<'static>, b: u32) {}"), none, "a `Box`");
        assert_eq!(fires("fn a(f: Arc<u32>, g: Rc<str>, h: Option<u32>) {}"), none, "other boxes");
        assert_eq!(fires("fn a(f: impl Clone, g: &dyn Debug, b: u32) {}"), none, "other traits");
        assert_eq!(fires("fn a(f: Option<fn()>, b: u32) {}"), one, "in an `Option`");
        assert_eq!(fires("fn a(f: Arc<dyn Fn()>, b: u32) {}"), one, "in an `Arc`");
        assert_eq!(fires("fn a(f: Rc<dyn FnMut()>, b: u32) {}"), one, "in an `Rc`");
        assert_eq!(fires("fn a(f: Option<Box<dyn Fn()>>, b: u32) {}"), one, "nested wrappers");
        assert_eq!(fires("fn a(f: Vec<fn()>, b: u32) {}"), none, "a callback inside another type");
        assert_eq!(fires("fn a(f: (u32, u32), b: [u32; 2]) {}"), none, "neither");
        let deep = "fn a(f: &&&&&&&&&&fn(), b: u32) {}";
        assert_eq!(fires(deep), none, "too deep to unwrap: the walk is bounded");
        assert_eq!(fires("impl T for S { fn a(&self, f: fn(), b: u32) {} }"), none, "dictated");
        let visit = "impl Visit for S { fn a(&self, f: fn(), b: u32) {} }";
        assert_eq!(fires(visit), none, "a trait that names no parameter still sets their order");
        let two = "fn a<G: Fn(), F: Fn()>(g: G, f: F, b: u32) where G: FnOnce() {}";
        assert_eq!(fires(two), one, "two generics, one bounded twice");
        let twice = "fn a<F: Fn()>(f: F, b: u32) where F: FnOnce() {}";
        assert_eq!(fires(twice), one, "a generic bounded inline and in the `where` clause");
        let outer = "impl<T> S<T> { fn a(&self, value: u32) where T: Fn() {} }";
        assert_eq!(fires(outer), none, "a `where` clause on the block's generic");
        let solver = "trait Solver<F: Fn(f64) -> f64> { fn step(&self, flux: F, dt: f64); }";
        assert_eq!(fires(solver), one, "a callback generic declared on the trait");
        let block = "impl<F: Fn(u32)> Cache<F> { fn get(&self, f: F, key: u32) {} }";
        assert_eq!(fires(block), one, "a callback generic declared on the `impl` block");
        let block_where = "impl<F> Cache<F> where F: FnMut() { fn get(&self, f: F, key: u32) {} }";
        assert_eq!(fires(block_where), one, "bounded in the block's `where` clause");
        let after = "impl<F: Fn()> Cache<F> {}\nfn get<F: Clone>(f: F, key: u32) {}";
        assert_eq!(fires(after), none, "the block's generics end with the block");
        let nested = "impl<F: Fn()> Cache<F> { fn run(&self) { fn helper<F>(f: F, n: u32) {} } }";
        assert_eq!(fires(nested), none, "nor reach an item nested in a method's body");
        let in_default = "trait T<F: Fn()> { fn run(&self) { fn helper<F>(f: F, n: u32) {} } }";
        assert_eq!(fires(in_default), none, "nor one nested in a trait's default method");
        let method_where = "impl<T> S<T> { fn a(&self, f: T, value: u32) where T: Fn() {} }";
        assert_eq!(fires(method_where), one, "the method's `where` clause on the block's generic");
        assert_eq!(naming_at("lints/ui/a.rs", "fn a(f: fn(), b: u32) {}"), one, "test input");
        let messages = naming_messages("fn walk(visit: fn(), (a, b): (u32, u32), depth: u32) {}");
        assert_eq!(messages.len(), 1, "one report per function: {messages:?}");
        assert!(messages[0].contains("`visit` of `walk` comes before parameter 2"), "{messages:?}");
        let named = naming_messages("fn walk(visit: fn(), depth: u32) {}");
        assert!(named[0].contains("before `depth`"), "{named:?}");
    }

    // Goal: the abbreviations are tidy's alone. `clippy.toml` configures no `disallowed-names`,
    // whose lint would report a name that a trait chose and an implementation may keep
    // (ADR-20261204-1501, point 3), and tidy's sorted list holds exactly the words of Naming's
    // sentence "none contains `tmp`, ... as a word".
    #[test]
    fn abbreviations_are_tidy_s_alone() {
        let configuration = fs::read_to_string(crate::workspace_root().join("clippy.toml"))
            .expect("clippy.toml is readable");
        let configured = configuration.lines().any(|line| {
            let setting = line.split('#').next().unwrap_or_default();
            let written = setting.split_once('=').map_or("", |(key, _value)| key);
            let key = written.trim().trim_matches(['"', '\'']);
            key == "disallowed-names" || key == "disallowed_names"
        });
        assert!(!configured, "clippy.toml leaves the abbreviations to tidy");
        let words: Vec<&str> = super::ABBREVIATIONS.iter().map(|(short, _long)| *short).collect();
        assert!(words.is_sorted(), "tidy's list is sorted");
        let guide = fs::read_to_string(crate::workspace_root().join("docs/TIGER_STYLE.md"))
            .expect("the style guide is readable");
        let (_before, after) = guide.split_once("none contains ").expect("Naming's list");
        let (list, _rest) = after.split_once(" as a word").expect("the list ends");
        let mut listed: Vec<&str> = list.split('`').skip(1).step_by(2).collect();
        listed.sort_unstable();
        assert_eq!(listed, words, "Naming and tidy forbid the same words");
    }

    // Goal: `clippy.toml` allows exactly the equation symbols of up to two characters that
    // Naming lists as short names, at the threshold that reports other names that short (but
    // those `min_ident_chars` spares, such as generic parameters), so adding `dt` or
    // `id` to the allowed list alone, or a short symbol to Naming alone, is seen here.
    #[test]
    fn short_names_are_naming_s_symbols() {
        let root = crate::workspace_root();
        let configuration =
            fs::read_to_string(root.join("clippy.toml")).expect("clippy.toml is readable");
        let value = |key: &str| -> String {
            let line = configuration.lines().find(|line| line.starts_with(key)).expect("the key");
            let (_key, value) = line.split_once('=').expect("a key = value line");
            value.trim().to_owned()
        };
        assert_eq!(value("min-ident-chars-threshold"), "2", "names of up to two characters");
        let allowed = value("allowed-idents-below-min-chars");
        let mut configured: Vec<&str> = allowed.split('"').skip(1).step_by(2).collect();
        configured.sort_unstable();
        let guide = fs::read_to_string(root.join("docs/TIGER_STYLE.md")).expect("the guide");
        let (_before, after) = guide.split_once("referenced equations**").expect("the symbols");
        let (list, _rest) = after.split_once(')').expect("the list ends");
        let mut symbols: Vec<&str> = list
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|symbol| symbol.chars().count() <= 2)
            .collect();
        symbols.sort_unstable();
        assert_eq!(configured, symbols, "clippy.toml allows exactly Naming's short symbols");
    }

    /// The line and message of each report of `compile-time-path` on `text`, by line.
    fn compile_time_path_reports(text: &str) -> Vec<(u32, String)> {
        let path = Path::new("xtask/tests/example.rs");
        let report = check(path, text, Scope::of_path(path));
        let mut found = Vec::new();
        for violation in report.violations {
            if violation.rule == "compile-time-path" {
                assert_eq!(violation.path, path, "reported at the checked file");
                found.push((violation.line, violation.message));
            }
        }
        found.sort();
        found
    }

    /// The lines on which `compile-time-path` fires in `text`, sorted.
    fn compile_time_path_lines(text: &str) -> Vec<u32> {
        compile_time_path_reports(text).into_iter().map(|(line, _)| line).collect()
    }

    // Goal: `env!` and `option_env!` of a path variable fire on the macro's line, at any depth,
    // with any delimiter and under a raw name, and so do `include_str!` and `include_bytes!` of
    // an absolute path and every `include!`, whatever its argument.
    #[test]
    fn compile_time_paths_fire() {
        let text = "fn a() {\n\
                    let _ = env!(\"CARGO_MANIFEST_DIR\");\n\
                    let _ = option_env!(\"CARGO_MANIFEST_PATH\");\n\
                    let _ = f(std::env![\"CARGO_BIN_EXE_xtask\"]);\n\
                    let _ = concat!(env!{r\"CARGO_MANIFEST_DIR\"}, \"/x\");\n\
                    let _ = include_str!(\"/abs/x.md\");\n\
                    let _ = include_bytes!(\"/abs/x.bin\");\n\
                    include!(\"/abs/x.rs\");\n\
                    let _ = env!(\"CARGO_BIN_EXE_xtask\", \"a message\");\n\
                    let _ = option_env!(\"CARGO_TARGET_TMPDIR\");\n\
                    let _ = r#env!(\"CARGO_MANIFEST_DIR\");\n\
                    include!(\"paths.inc\");\n\
                    include!(\"generated/x.rs\");\n\
                    include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"));\n\
                    let _ = Path::new(env!(\"OUT_DIR\"));\n\
                    let _ = option_env!(\"OUT_DIR\");\n\
                    let _ = include_str!(f(env!(\"OUT_DIR\")));\n\
                    let _ = include_str!(concat!(\"a\", g(env!(\"OUT_DIR\"))));\n\
                    }\n";
        // Line 14 has two reports: the `include!`, and the `OUT_DIR` that is not data.
        let lines = [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 14, 15, 16, 17, 18];
        assert_eq!(compile_time_path_lines(text), lines);
    }

    // Goal: `OUT_DIR` passes as the argument of `include_str!` or `include_bytes!`, directly or
    // inside a `concat!` there, and fires anywhere else on the same line.
    #[test]
    fn out_dir_passes_only_as_content() {
        let text = "fn a() {\n\
                    let _ = include_str!(env!(\"OUT_DIR\"));\n\
                    let _ = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/x.bin\"));\n\
                    let _ = r#include_str!(concat!(r#option_env!(\"OUT_DIR\"), \"/x\"));\n\
                    let _ = (include_str!(env!(\"OUT_DIR\")), env!(\"OUT_DIR\"));\n\
                    }\n";
        let reports = compile_time_path_reports(text);
        let [(line, message)] = &reports[..] else {
            panic!("one report expected, found {reports:?}");
        };
        assert_eq!(*line, 5, "the second `OUT_DIR` on line 5 is a path, not data");
        assert!(message.starts_with("`env!(\"OUT_DIR\")` outside `include_str!`"), "{message}");
        assert!(
            message.contains("`include_str!(concat!(env!(\"OUT_DIR\"), \"/x\"))`"),
            "{message}"
        );
    }

    // Goal: each kind of report names what is wrong and its fix.
    #[test]
    fn compile_time_path_messages_name_the_fix() {
        let text = "fn a() {\n\
                    let _ = env!(\"CARGO_MANIFEST_DIR\");\n\
                    let _ = include_str!(\"/abs/x.md\");\n\
                    let _ = env!(\"CARGO_TARGET_TMPDIR\");\n\
                    include!(\"paths.inc\");\n\
                    }\n";
        let reports = compile_time_path_reports(text);
        let messages: Vec<&str> = reports.iter().map(|(_, message)| message.as_str()).collect();
        let [variable, include, scratch, code] = messages[..] else {
            panic!("four reports expected, found {reports:?}");
        };
        assert!(code.starts_with("`include!` compiles in code"), "{code}");
        assert!(code.contains("a module of its own (ADR-20261202-1021, point 6)"), "{code}");
        assert!(variable.starts_with("`env!(\"CARGO_MANIFEST_DIR\")` compiles in"), "{variable}");
        assert!(variable.contains("`std::env::var_os`"), "{variable}");
        assert!(variable.contains("`xtask::workspace_root_of`"), "{variable}");
        assert!(include.contains("absolute path `/abs/x.md`"), "{include}");
        assert!(include.contains("`include_str!(\"../fixtures/x\")`"), "{include}");
        assert!(scratch.contains("target directory"), "{scratch}");
        assert!(scratch.contains("`std::env::temp_dir()`"), "{scratch}");
    }

    // Goal: a variable that holds no path, a relative `include_str!` or `include_bytes!`, a call
    // without `!`, an argument that is no string, and text inside a string or comment do not
    // fire.
    #[test]
    fn compile_time_paths_pass() {
        let text = "fn a() {\n\
                    let _ = env!(\"CARGO_PKG_NAME\");\n\
                    let _ = include_str!(concat!(env!(\"OUT_DIR\"), \"/x.md\"));\n\
                    let _ = option_env!(\"CARGO_MANIFEST_DIRS\");\n\
                    let _ = include_str!(\"../x.md\");\n\
                    let _ = env(\"CARGO_MANIFEST_DIR\");\n\
                    let _ = env!(CARGO_MANIFEST_DIR);\n\
                    let _ = format!(\"/{}\", 1);\n\
                    let _ = assert!(\"/abs\");\n\
                    let _ = \"env!(\\\"CARGO_MANIFEST_DIR\\\")\";\n\
                    // env!(\"CARGO_MANIFEST_DIR\")\n\
                    let _ = env!(b\"CARGO_MANIFEST_DIR\");\n\
                    let _ = include_bytes!(\"x.bin\");\n\
                    let _ = include_str!(concat!(\"a\", \"/x.md\"));\n\
                    }\n";
        assert_eq!(compile_time_path_lines(text), Vec::<u32>::new());
        assert_eq!(compile_time_path_lines("fn a( {"), Vec::<u32>::new(), "no tokens, no report");
    }

    /// The reports of `kernel-shape` alone on `text` in `crates/kernels`: `while` and `loop`
    /// are also `unbounded-loop`, and `rules` checks the path `fixture.rs`, outside
    /// `crates/kernels`, where a `debug_assert!` is also `debug-assert-placement`.
    fn kernel(text: &str) -> Vec<&'static str> {
        let mut found = rules(text, Scope::Kernels);
        found.retain(|rule| *rule == "kernel-shape");
        found
    }

    // Goal: a kernel in `crates/kernels` follows the template of `update.rs`. A public method
    // with a loop and `self`, an argument not asserted before the first loop and an output slice
    // or array without `all_finite` after the last loop are each reported; other crates,
    // private helpers' arguments, loop-free functions, `debug_assert!` credit and the loops
    // written as calls are told apart.
    #[test]
    fn kernel_shape_rule_fires() {
        let template = "pub fn a(x: &[f64], y: &mut [f64]) {\n\
                        assert_eq!(x.len(), y.len(), \"m\");\n\
                        for v in y.iter_mut() { *v = 1.0; }\n\
                        assert!(all_finite(y), \"m\");\n}";
        assert_eq!(kernel(template), NONE, "the template passes");
        assert_eq!(rules(template, Scope::Crate), NONE, "only the kernels are checked");
        let receiver = "impl S { pub fn a(&self) { for _ in 0..1 {} } }";
        assert_eq!(kernel(receiver), ["kernel-shape"], "a public method with a loop takes `self`");
        assert_eq!(kernel("impl S { fn a(&self) { loop {} } }"), NONE, "a private method may");
        let accessor = "impl S { pub fn a(&self) -> f64 { self.x } }";
        assert_eq!(kernel(accessor), NONE, "and so may a public method without a loop");
        let unasserted = "pub fn a(x: f64, n: u32) {\nassert!(n > 0, \"m\");\nfor _ in 0..n {}\n}";
        assert_eq!(kernel(unasserted), ["kernel-shape"], "`x` is not asserted");
        let late = "pub fn a(n: u32) {\nfor _ in 0..1 {}\nassert!(n > 0, \"m\");\n}";
        assert_eq!(kernel(late), ["kernel-shape"], "an assertion after the loop is too late");
        let debug = "pub fn a(n: u32) {\ndebug_assert!(n > 0, \"m\");\nwhile false {}\n}";
        assert_eq!(kernel(debug), ["kernel-shape"], "`debug_assert!` is not credited");
        assert_eq!(kernel("pub fn a(x: f64) -> f64 { x }"), NONE, "no loop, nothing to precede");
        assert_eq!(kernel("fn a(n: u32) { loop {} }"), NONE, "a private function's arguments");
        let unchecked = "fn a(y: &mut [f64]) {\nfor v in y.iter_mut() { *v = 1.0; }\n}";
        assert_eq!(kernel(unchecked), ["kernel-shape"], "no backstop");
        let early = "fn a(y: &mut [f64]) {\nassert!(all_finite(y), \"m\");\nloop {}\n}";
        assert_eq!(kernel(early), ["kernel-shape"], "a backstop before the loop is too early");
        let other = "fn a(y: &mut [f64], z: &[f64]) {\nassert!(all_finite(z), \"m\");\n}";
        assert_eq!(kernel(other), ["kernel-shape"], "the backstop names the output");
        let qualified = "fn a(y: &mut [f64]) {\nassert!(reduce::all_finite(&y[..]), \"m\");\n}";
        assert_eq!(kernel(qualified), NONE, "a qualified call on a reborrow counts");
        let integers = "fn a(y: &mut [u32]) {\nfor v in y.iter_mut() { *v = 1; }\n}";
        assert_eq!(kernel(integers), NONE, "only float output slices need the backstop");
        assert_eq!(kernel("fn a(y: &mut [f64; 3]) {}"), ["kernel-shape"], "and float arrays");
        assert_eq!(kernel("fn a(y: &mut [u32; 3]) {}"), NONE, "but not integer arrays");
        let array = "fn a(y: &mut [f64; 3]) {\nfor v in y.iter_mut() { *v = 1.0; }\n\
                     assert!(all_finite(y), \"m\");\n}";
        assert_eq!(kernel(array), NONE, "a float array with its backstop passes");
        let states = "fn a(y: &mut [[f64; 3]]) {}";
        assert_eq!(kernel(states), ["kernel-shape"], "and nested arrays of states need one");
        let for_each = "pub fn a(x: f64, y: &mut [f64]) {\nassert!(all_finite(y), \"m\");\n\
                        y.iter_mut().for_each(|v| *v = x);\n}";
        let found = kernel(for_each);
        assert_eq!(found, ["kernel-shape"; 2], "`for_each` is a loop: `x` and the backstop");
        let by_path = "fn a(y: &mut [f64]) {\nassert!(all_finite(y), \"m\");\n\
                       Iterator::for_each(y.iter_mut(), |v| *v = 1.0);\n}";
        assert_eq!(
            kernel(by_path),
            ["kernel-shape"],
            "a loop called by path: the backstop is early"
        );
        let try_for_each = "fn a(y: &mut [f64]) -> Option<()> {\nassert!(all_finite(y), \"m\");\n\
                            y.iter_mut().try_for_each(|v| Some(*v = 1.0))\n}";
        assert_eq!(kernel(try_for_each), ["kernel-shape"], "and so is `try_for_each`");
        let fold =
            "pub fn a(y: &[f64]) -> bool {\ny.iter().fold(true, |all, v| all & v.is_finite())\n}";
        assert_eq!(kernel(fold), NONE, "`fold` is not a loop, as in `all_finite`");
    }

    // Goal: `kernel-shape` counts a mutable iteration that another adaptor consumes, and a loop
    // inside a macro's tokens, as loops; and credits an argument only where an assertion's
    // condition names it as a value.
    #[test]
    fn kernel_shape_rule_reads_adaptors_macros_and_conditions() {
        let counted = "pub fn a(x: &[f64], f: f64, y: &mut [f64]) {\n\
                       assert!(all_finite(y), \"m\");\n\
                       let n = y.iter_mut().zip(x).map(|(v, &w)| *v = f * w).count();\n\
                       assert!(n == x.len(), \"m\");\n}";
        let found = kernel(counted);
        assert_eq!(found, ["kernel-shape"; 3], "`map` over `iter_mut`: `x`, `f` and the backstop");
        let chunks = "fn a(y: &mut [f64]) {\nassert!(all_finite(y), \"m\");\n\
                      let _: Vec<()> = y.chunks_exact_mut(2).map(|c| c[0] = 1.0).collect();\n}";
        assert_eq!(kernel(chunks), ["kernel-shape"], "and so is `chunks_exact_mut`");
        let read = "pub fn a(y: &[f64]) -> usize {\ny.iter().map(|v| v.abs()).count()\n}";
        assert_eq!(kernel(read), NONE, "an iteration that only reads is not a loop");
        let in_macro = "pub fn a(x: f64, y: &mut [f64]) {\nassert!(all_finite(y), \"m\");\n\
                        wrap!(for v in y.iter_mut() { *v = x; });\n}";
        assert_eq!(
            kernel(in_macro),
            ["kernel-shape"; 2],
            "a loop in a macro: `x` and the backstop"
        );
        let mutable_in_macro = "fn a(y: &mut [f64]) {\nassert!(all_finite(y), \"m\");\n\
                                wrap!(y.iter_mut().count());\n}";
        assert_eq!(kernel(mutable_in_macro), ["kernel-shape"], "and a mutable iteration in one");
        let by_path = "fn a(y: &mut [f64]) {\nassert!(all_finite(y), \"m\");\n\
                       IntoIterator::into_iter(y).count();\n}";
        assert_eq!(kernel(by_path), ["kernel-shape"], "and a mutable iteration by path");
        let method = "pub fn a(len: f64, y: &mut [f64]) {\n\
                      assert!(!y.is_empty(), \"{}\", y.len());\n\
                      for v in y.iter_mut() { *v = len; }\n\
                      assert!(all_finite(y), \"m\");\n}";
        assert_eq!(kernel(method), ["kernel-shape"], "a method of the same name credits nothing");
        let field = "pub fn a(s: S, x: f64) {\nassert!(s.x > 0.0, \"m\");\nfor _ in 0..1 {}\n}";
        assert_eq!(kernel(field), ["kernel-shape"], "a field of the same name credits nothing");
    }

    // Goal: `kernel-shape` reads an output's type through the file's type aliases, by their
    // path from the kernel's module and through the file's `use` items, binding their type
    // parameters, at most eight deep.
    #[test]
    fn kernel_shape_rule_reads_outputs_through_aliases() {
        let states =
            "type States = [[f64; 5]];\nfn a(y: &mut States) {\nfor v in y.iter_mut() {}\n}";
        assert_eq!(
            kernel(states),
            ["kernel-shape"],
            "an output behind an alias needs the backstop"
        );
        let element = "type Real = f64;\nfn a(y: &mut [Real]) {}";
        assert_eq!(kernel(element), ["kernel-shape"], "and so does an aliased element");
        let reference = "type Out<'a> = &'a mut [f64];\nfn a(y: Out<'_>) {}";
        assert_eq!(kernel(reference), ["kernel-shape"], "and an aliased reference");
        let checked =
            "type Pencil = [f64];\nfn a(y: &mut Pencil) {\nassert!(all_finite(y), \"m\");\n}";
        assert_eq!(kernel(checked), NONE, "an aliased output with its backstop passes");
        let integers = "type Counts = [u32];\nfn a(y: &mut Counts) {}";
        assert_eq!(kernel(integers), NONE, "an alias of integers is no float output");
        let local = "fn a() {\ntype Pencil = [f64];\n}\nfn b(y: &mut Pencil) {}";
        assert_eq!(kernel(local), NONE, "an alias inside a body is local to it");
        let generic = "type R<T> = [T];\ntype W<U> = R<U>;\nfn a(y: &mut W<f64>) {}";
        assert_eq!(kernel(generic), ["kernel-shape"], "a generic alias, its parameter bound");
        let deep = "type A=B;type B=C;type C=D;type D=E;type E=F;type F=G;type G=H;type H=I;\
                    type I=J;type J=[f64];fn a(y: &mut A) {}";
        assert_eq!(kernel(deep), NONE, "no more than eight aliases are read through");
        let paths = "mod t {\npub type O = [f64];\n}\nfn a(y: &mut t::O) {}\nmod u {\n\
                     fn b(y: &mut super::t::O) {}\nfn c(y: &mut O) {}\n}";
        assert_eq!(kernel(paths), ["kernel-shape"; 2], "a path from the module, not a bare name");
        let used = "type C = [f64];\nmod k {\nuse super::C;\nfn a(y: &mut C) {}\n}\nmod g {\n\
                    use super::*;\nfn b(y: &mut C) {}\n}\nuse k::C as D;\nfn c(y: &mut D) {}\n\
                    fn d(y: &mut crate::C) {}";
        assert_eq!(kernel(used), ["kernel-shape"; 4], "through `use` items and `crate::`");
        let module = "mod a {\npub mod types {\npub type Out = [f64];\n}\n}\nuse a::types;\n\
                      fn f(y: &mut types::Out) {}";
        assert_eq!(kernel(module), ["kernel-shape"], "through a `use` of a module on the path");
        let shadowed = "mod a {\npub type O = [f64];\n}\nmod b {\npub type O = [u32];\n}\n\
                        use b::*;\nuse a::O;\nfn f(y: &mut O) {}";
        assert_eq!(kernel(shadowed), ["kernel-shape"], "a named `use` shadows a glob");
        let globbed = shadowed.replace("use b::*;\nuse a::O;", "use a::O;\nuse b::*;");
        assert_eq!(kernel(&globbed), ["kernel-shape"], "whatever their order");
        let twice = "type P = [f64];\nmod m {\ntype P = [u32];\n}\n#[cfg(any())]\ntype P = u8;\n\
                     #[cfg(test)]\nmod t {\ntype P = u8;\n}";
        assert_eq!(kernel(twice), ["kernel-shape"], "a path declared twice outside tests");
    }

    // Goal: `kernel-shape` leaves test code alone: `#[cfg(test)]` modules, impls, functions and
    // methods, `#[test]` functions and test files. Other modules and trait bodies are checked.
    #[test]
    fn kernel_shape_rule_exempts_test_code() {
        let tests = "#[cfg(test)]\nmod tests {\nfn a(y: &mut [f64]) { loop {} }\n}";
        assert_eq!(kernel(tests), NONE, "test modules are exempt");
        let module = "mod inner {\nfn a(y: &mut [f64]) {}\n}";
        assert_eq!(kernel(module), ["kernel-shape"], "other modules are not");
        let test_method =
            "impl S {\n#[cfg(test)]\nfn a(y: &mut [f64]) {}\nfn b(y: &mut [f64]) {}\n}";
        assert_eq!(kernel(test_method), ["kernel-shape"], "a test-only method is exempt alone");
        let trait_default = "trait T {\nfn a(y: &mut [f64]) {}\n}";
        assert_eq!(kernel(trait_default), ["kernel-shape"], "a trait's default body is checked");
        let test_trait =
            "trait T {\n#[cfg(test)]\nfn a(y: &mut [f64]) {}\nfn b(y: &mut [f64]) {}\n}";
        assert_eq!(kernel(test_trait), ["kernel-shape"], "a test-only trait method is exempt");
        let test_impl = "#[cfg(test)]\nimpl S {\nfn a(y: &mut [f64]) {}\n}\nfn b(y: &mut [f64]) {}";
        assert_eq!(kernel(test_impl), ["kernel-shape"], "a test-only impl is exempt");
        let test_function = "#[cfg(test)]\nfn a(y: &mut [f64]) {}\nfn b(y: &mut [f64]) {}";
        assert_eq!(kernel(test_function), ["kernel-shape"], "a test-only function is exempt");
        assert_eq!(kernel("#[test]\nfn a() { fn b(y: &mut [f64]) {} }"), NONE, "and tests");
        let path = "crates/kernels/tests/a.rs";
        assert_eq!(rules_at(path, "fn a(y: &mut [f64]) {}"), NONE, "and test files");
    }

    // Goal: `unbounded-parse` reports, in `xtask`'s code, `syn::parse_file` and a generic parse
    // of `syn` that may read a whole file, called or imported, but not a parse that names
    // another type, a `parse_file` of another module, test code, the bound's own file, or code
    // outside `xtask`; another file of `xtask` is not exempt.
    #[test]
    fn unbounded_parse_rule_fires_on_a_whole_file_parse_in_xtask() {
        let rule = ["unbounded-parse"];
        let xtask = |text: &str| rules_at("xtask/src/example.rs", text);
        let called = |call: &str| xtask(&format!("fn a(t: &str) -> bool {{ {call}.is_ok() }}"));
        assert_eq!(called("syn::parse_file(t)"), rule, "the direct parse");
        assert_eq!(called("::syn::parse_file(t)"), rule, "with a leading `::`");
        assert_eq!(called("syn::parse_str::<syn::File>(t)"), rule, "a file named");
        assert_eq!(called("syn::parse2::<File>(t.parse()?)"), rule, "a file from tokens");
        assert_eq!(called("syn::parse_str(t)"), rule, "the type left to inference");
        assert_eq!(called("syn::parse_str::<_>(t)"), rule, "the type inferred from `_`");
        assert_eq!(called("syn::parse2::<File, Extra>(t)"), rule, "the first argument counts");
        let parser = "Parser::parse_str(syn::File::parse, t)";
        assert_eq!(called(parser), rule, "the parser of a whole file");
        assert_eq!(called("Parser::parse_str(File::parse, t)"), rule, "`File` imported");
        assert_eq!(called("Parser::parse_str(syn::Expr::parse, t)"), NONE, "another parser");
        assert_eq!(called("Parser::parse_str(File::read, t)"), NONE, "another function");
        assert_eq!(xtask("fn a() { let _ = [\"\"].map(syn::parse_file); }"), rule, "passed");
        assert_eq!(xtask("use syn::parse_file;"), rule, "an import");
        assert_eq!(xtask("use syn::{Expr, parse_str};"), rule, "an import in a group");
        assert_eq!(xtask("use syn::parse2 as tokens;"), rule, "a renamed import");
        assert_eq!(xtask("use syn::*;"), rule, "a glob");
        assert_eq!(xtask("use crate::syn::parse_file;"), rule, "`syn` re-exported");
        assert_eq!(called("syn::parse_str::<syn::Expr>(t)"), NONE, "another type named");
        assert_eq!(called("nesting::parse_file(t)"), NONE, "the bounded parse");
        assert_eq!(called("syn::parse::<File>"), rule, "`syn::parse` too");
        assert_eq!(xtask("use syn::parse::{Parse, ParseStream};"), NONE, "the parse module");
        assert_eq!(xtask("use syn::{Expr, File};\nuse other::parse_file;"), NONE, "other names");
        assert_eq!(xtask("use syn::Expr as Parsed;"), NONE, "another name renamed");
        assert_eq!(xtask("use other::parse2 as tokens;\nuse other::*;"), NONE, "outside `syn`");
        assert_eq!(xtask("use syn::{visit::*, parse::Parse};"), NONE, "a glob of a module");
        let parse = "fn a(t: &str) -> bool { syn::parse_file(t).is_ok() }";
        let test_module = format!("#[cfg(test)]\nmod tests {{\n{parse}\n}}");
        assert_eq!(xtask(&test_module), NONE, "test code");
        assert_eq!(rules_at("xtask/tests/example.rs", parse), NONE, "a test file");
        assert_eq!(rules_at("xtask/src/tidy/nesting.rs", parse), NONE, "the bound itself");
        let source = "xtask/src/ratchet/source.rs";
        assert_eq!(rules_at(source, parse), rule, "only the bound's own file may");
        assert_eq!(rules_at("lints/src/example.rs", parse), NONE, "outside `xtask`");
    }

    // Goal: `unbounded-parse` reads a macro's arguments too, as an expression's paths, and its
    // message on a call names the bounded parse, while the one on an import says to drop it.
    #[test]
    fn unbounded_parse_rule_reads_macros_and_names_the_fix() {
        let rule = ["unbounded-parse"];
        let example = Path::new("xtask/src/example.rs");
        let xtask = |text: &str| rules_at("xtask/src/example.rs", text);
        let asserted = |call: &str| xtask(&format!("fn a(t: &str) {{ assert!({call}.is_ok()); }}"));
        assert_eq!(asserted("syn::parse_file(t)"), rule, "in `assert!`");
        let printed =
            "fn a(t: &str) -> String { format!(\"{:?}\", syn::parse_str::<syn::File>(t)) }";
        assert_eq!(xtask(printed), rule, "in `format!`");
        let matched = "fn a(t: &str) -> bool { matches!(syn::parse_str::<_>(t), Ok(_)) }";
        assert_eq!(xtask(matched), rule, "in `matches!`, the type inferred");
        assert_eq!(asserted("syn::parse_str::<syn::Expr>(t)"), NONE, "another type named");
        assert_eq!(asserted("nesting::parse_file(t)"), NONE, "the bounded parse");
        assert_eq!(asserted("syn"), NONE, "`syn` alone");
        assert_eq!(xtask("fn a() { m!(syn::<); }"), NONE, "`syn` that starts no path");
        let tested =
            "#[cfg(test)]\nmod tests {\nfn a(t: &str) { assert!(syn::parse_file(t).is_ok()); }\n}";
        assert_eq!(xtask(tested), NONE, "test code");
        let messages = |text: &str| -> Vec<String> {
            let report = check(example, text, Scope::Tooling);
            report.violations.into_iter().map(|violation| violation.message).collect()
        };
        let calls = messages("fn a(t: &str) -> bool { syn::parse_file(t).is_ok() }");
        let [call] = calls.as_slice() else { panic!("one finding on a call, not {calls:?}") };
        assert!(call.starts_with("`syn` may parse a whole file here"), "{call}");
        assert!(call.contains("call `tidy::nesting::parse_file`"), "{call}");
        let imports = messages("use syn::parse_str;");
        let [import] = imports.as_slice() else {
            panic!("one finding on an import, not {imports:?}")
        };
        assert!(import.contains("drop it"), "{import}");
        assert!(import.contains("by its full path"), "{import}");
    }

    // Goal: `unbounded-parse` reports the other spellings of a whole-file parse: `syn::File`
    // renamed by `use` or `type`, a method `parse` that names `File`, a qualified path on
    // `File`, `File::parse` in a macro's arguments, and a generic parse of a `macro_rules!`
    // fragment; it leaves alone the same forms with another type or function.
    #[test]
    fn unbounded_parse_rule_reads_renames_methods_and_fragments() {
        let rule = ["unbounded-parse"];
        let xtask = |text: &str| rules_at("xtask/src/example.rs", text);
        let called = |call: &str| xtask(&format!("fn a(t: &str) -> bool {{ {call}.is_ok() }}"));
        assert_eq!(xtask("use syn::File as Parsed;"), rule, "a renamed `File`");
        assert_eq!(xtask("use syn::{Expr, File as Parsed};"), rule, "renamed in a group");
        assert_eq!(xtask("type Parsed = syn::File;"), rule, "a `type` alias");
        assert_eq!(xtask("type Parsed = File;"), rule, "an alias of an imported `File`");
        assert_eq!(xtask("type Pair = (u8, u8);"), NONE, "an alias of a type that is no path");
        let others = "use syn::File;\ntype Parsed = syn::Expr;\nuse std::fs::File as Disk;";
        assert_eq!(xtask(others), NONE, "other names and renames");
        assert_eq!(called("input.parse::<syn::File>()"), rule, "a method that names `File`");
        assert_eq!(called("input.parse::<syn::Expr>()"), NONE, "a method with another type");
        assert_eq!(called("input.read::<File>()"), NONE, "another method");
        assert_eq!(called("input.parse::<File, Extra>()"), rule, "the first type counts");
        assert_eq!(called("t.parse()"), NONE, "a method without a type");
        assert_eq!(called("t.parse::<(File, u8)>()"), NONE, "a type that is no path");
        assert_eq!(called("<syn::File>::parse(t)"), rule, "a qualified path");
        let trait_path = "Parser::parse_str(<syn::File as Parse>::parse, t)";
        assert_eq!(called(trait_path), rule, "a qualified path through the trait");
        assert_eq!(called("<syn::Expr as Parse>::parse(t)"), NONE, "another type");
        assert_eq!(called("<syn::File as Parse>::read(t)"), NONE, "another function");
        let asserted = |call: &str| xtask(&format!("fn a(t: &str) {{ assert!({call}.is_ok()); }}"));
        assert_eq!(asserted("Parser::parse_str(File::parse, t)"), rule, "in a macro");
        assert_eq!(asserted("Parser::parse_str(syn::File::parse, t)"), rule, "reported once");
        assert_eq!(asserted("File::open(t)"), NONE, "another function of `File`");
        let field = "fn a() { m!(parser: File::parse); }";
        assert_eq!(xtask(field), rule, "after a single `:`");
        let borrowed = "fn a() { m!(parser: &File::parse); }";
        assert_eq!(xtask(borrowed), rule, "after a `:` and another token");
        let fragment = "macro_rules! m {\n    ($kind:ty) => { syn::parse_str::<$kind>(t) };\n}";
        assert_eq!(xtask(fragment), rule, "a fragment for the type");
        let bound =
            "macro_rules! m {\n    ($kind:ty) => { let parsed = syn::parse_str::<$kind>(t); };\n}";
        assert_eq!(xtask(bound), rule, "a fragment after other tokens");
        let owned =
            "macro_rules! m {\n    ($kind:ty) => { let parsed = File::parse::<$kind>; };\n}";
        assert_eq!(xtask(owned), rule, "`File::parse` before a fragment");
        let named =
            "macro_rules! m {\n    ($text:expr) => { syn::parse_str::<syn::Expr>($text) };\n}";
        assert_eq!(xtask(named), NONE, "a type named");
    }

    // Goal: `unbounded-parse` reads a macro's methods, qualified paths and `let`s, a fragment
    // standing for a type that may be `File`, and reports a `let` whose annotation names
    // `File` for an untyped `parse`; it leaves alone other types, a comparison, another
    // fragment, and a `let` without an annotation, a `parse` or a value.
    #[test]
    fn unbounded_parse_rule_reads_macro_methods_and_annotated_lets() {
        let rule = ["unbounded-parse"];
        let xtask = |text: &str| rules_at("xtask/src/example.rs", text);
        let asserted = |call: &str| xtask(&format!("fn a(t: &str) {{ assert!({call}.is_ok()); }}"));
        assert_eq!(asserted("input.parse::<syn::File>()"), rule, "a method in a macro");
        assert_eq!(asserted("input.parse::<syn::Expr>()"), NONE, "another type in a macro");
        assert_eq!(asserted("t.parse()"), NONE, "a method without a type in a macro");
        assert_eq!(asserted("input.read::<syn::File>()"), NONE, "another method in a macro");
        assert_eq!(asserted("syn::parse::<syn::Expr>(t)"), NONE, "a function, not a method");
        assert_eq!(asserted("<syn::File>::parse(t)"), rule, "a qualified path in a macro");
        assert_eq!(asserted("<File as Parse>::parse(t)"), rule, "through the trait");
        assert_eq!(asserted("<syn::Expr as Parse>::parse(t)"), NONE, "another qualified type");
        let compared = "fn a(n: u8, m: u8) { assert!(n < m, \"ordered\"); }";
        assert_eq!(xtask(compared), NONE, "a comparison");
        let method = "macro_rules! m {\n    ($kind:ty) => { input.parse::<$kind>() };\n}";
        assert_eq!(xtask(method), rule, "a method with a fragment for the type");
        let qualified = "macro_rules! m {\n    ($kind:ty) => { <$kind as Parse>::parse };\n}";
        assert_eq!(xtask(qualified), rule, "a qualified path with a fragment for the type");
        let crate_path = "macro_rules! m {\n    () => { $crate::parse::<Expr>(t) };\n}";
        assert_eq!(xtask(crate_path), NONE, "another fragment");
        let local = |statement: &str| xtask(&format!("fn a() {{ {statement} }}"));
        assert_eq!(local("let file: syn::File = input.parse()?;"), rule, "an annotated `let`");
        let wrapped = "let file: syn::Result<File> = input.parse().map_err(wrap);";
        assert_eq!(local(wrapped), rule, "`File` inside the annotation, the call inside");
        let typed = "let file: syn::File = input.parse::<syn::File>()?;";
        assert_eq!(local(typed), rule, "reported once");
        assert_eq!(local("let count: u32 = t.parse()?;"), NONE, "another type");
        assert_eq!(local("let file = t.parse()?;"), NONE, "no annotation");
        let inferred = "let file: syn::File = input.parse::<_>()?;";
        assert_eq!(local(inferred), rule, "a turbofish that leaves the type to inference");
        let named = "let count: syn::File = input.parse::<u32>()?;";
        assert_eq!(local(named), NONE, "a turbofish that names another type");
        assert_eq!(local("let file: File = File::open(t)?;"), NONE, "no `parse`");
        assert_eq!(local("let file: File;"), NONE, "no initializer");
        assert_eq!(local("let (file, n): (File, u8) = t.parse()?;"), rule, "a tuple");
        let in_macro = "fn a() { m!({ let file: syn::File = input.parse()?; }); }";
        assert_eq!(xtask(in_macro), rule, "an annotated `let` in a macro");
        let other = "fn a() { m!({ let count: u32 = t.parse()?; let file = t.parse()?; }); }";
        assert_eq!(xtask(other), NONE, "another type, and no annotation, in a macro");
        let unread = "macro_rules! m {\n    ($kind:ty) => { let value: $kind = t.parse()?; };\n}";
        assert_eq!(xtask(unread), rule, "a fragment for the annotation");
    }

    // Goal: `unbounded-parse` reports the trait's function, `Parse::parse`, as an untyped
    // parse, and an untyped parse in a function, method or closure whose return type names
    // `File`, a function in a macro too; it leaves alone another type or function, a parse that an
    // annotated `let`, a closure or an item inside types, and a function without a body or a
    // return type.
    #[test]
    fn unbounded_parse_rule_reads_trait_parses_and_return_types() {
        let rule = ["unbounded-parse"];
        let xtask = |text: &str| rules_at("xtask/src/example.rs", text);
        let local = |value: &str| xtask(&format!("fn a() {{ let file: syn::File = {value}?; }}"));
        assert_eq!(local("Parse::parse(input)"), rule, "the trait's function");
        assert_eq!(local("syn::parse::Parse::parse(input)"), rule, "by its full path");
        assert_eq!(local("<_ as Parse>::parse(input)"), rule, "through the trait, inferred");
        assert_eq!(local("<syn::Expr as Parse>::parse(input)"), NONE, "another type named");
        assert_eq!(local("Other::parse(input)"), NONE, "another owner");
        assert_eq!(local("Parse::read(input)"), NONE, "another function");
        let read = |signature: &str, body: &str| {
            xtask(&format!("fn read(input: ParseStream<'_>){signature} {{ {body} }}"))
        };
        let file = " -> syn::Result<syn::File>";
        assert_eq!(read(file, "input.parse()"), rule, "the return type names `File`");
        let field = "Ok(Module { body: input.parse()? }.body)";
        assert_eq!(read(file, field), rule, "anywhere in the body");
        assert_eq!(read(" -> syn::Result<syn::Expr>", "input.parse()"), NONE, "another type");
        assert_eq!(read("", "input.parse();"), NONE, "no return type");
        let inferred = "let file = input.parse()?; Ok(file)";
        assert_eq!(read(file, inferred), rule, "through a `let` without an annotation");
        let typed = "let count: u32 = input.parse()?; nesting::parse_file(input)";
        assert_eq!(read(file, typed), NONE, "typed by a `let`");
        let annotated = "let file: syn::File = input.parse()?; Ok(file)";
        assert_eq!(read(file, annotated), rule, "reported once, at the `let`");
        let closure = "let parse = |t: &str| t.parse(); nesting::parse_file(input)";
        assert_eq!(read(file, closure), NONE, "typed by a closure inside");
        let item = "fn inner(t: &str) -> u32 { t.parse() } nesting::parse_file(input)";
        assert_eq!(read(file, item), NONE, "typed by an item inside");
        let closed =
            |output: &str| xtask(&format!("fn a() {{ let f = |i: In|{output} {{ i.parse() }}; }}"));
        assert_eq!(closed(file), rule, "a closure that returns `File`");
        assert_eq!(closed(" -> syn::Result<u32>"), NONE, "a closure that returns another type");
        assert_eq!(closed(""), NONE, "a closure without a return type");
        let method = "impl Reader { fn read(i: In) -> syn::Result<File> { i.parse() } }";
        assert_eq!(xtask(method), rule, "a method");
        let provided = "trait Reader { fn read(i: In) -> syn::Result<File> { i.parse() } }";
        assert_eq!(xtask(provided), rule, "a trait's provided method");
        let required = "trait Reader { fn read(i: In) -> syn::Result<File>; }";
        assert_eq!(xtask(required), NONE, "a trait's required method");
        let defined =
            "macro_rules! m {\n    () => { fn read(i: In) -> syn::Result<File> { i.parse() } };\n}";
        assert_eq!(xtask(defined), rule, "a function in a macro");
        let other = "macro_rules! m {\n    () => { fn read(i: In) -> u32 { i.parse() } };\n}";
        assert_eq!(xtask(other), NONE, "a function in a macro that returns another type");
    }

    // Goal: `unbounded-parse` reads an untyped parse in a macro's arguments where a return
    // type or an annotation names `File`, a `let` annotated `_`, and an alias of a type that
    // names `File`; it leaves alone a typed parse, another method, a `#[test]` function, and
    // an alias of another type.
    #[test]
    fn unbounded_parse_rule_reads_wrapped_parses_and_aliases() {
        let rule = ["unbounded-parse"];
        let xtask = |text: &str| rules_at("xtask/src/example.rs", text);
        let read = |body: &str| {
            xtask(&format!("fn read(i: In) -> syn::Result<syn::File> {{ Ok(id!({body})) }}"))
        };
        assert_eq!(read("i.parse()?"), rule, "a method in a macro");
        assert_eq!(read("i.parse::<_>()?"), rule, "a turbofish of `_` in a macro");
        assert_eq!(read("Parse::parse(i)?"), rule, "the trait's function in a macro");
        assert_eq!(read("<_ as Parse>::parse(i)?"), rule, "through the trait, inferred");
        assert_eq!(read("<syn::Expr as Parse>::parse(i)?"), NONE, "through the trait, typed");
        assert_eq!(read("i.parse::<u32>()?"), NONE, "a turbofish that names a type");
        assert_eq!(read("i.read()?"), NONE, "another method");
        assert_eq!(read("parse(i)?"), NONE, "a function named `parse`");
        assert_eq!(read("Other::parse(i)?"), NONE, "another owner");
        assert_eq!(read("Parse::read(i)?"), NONE, "another function of the trait");
        assert_eq!(read("syn::parse::Parse::parse(i)?"), rule, "the trait by its full path");
        assert_eq!(read("n < m"), NONE, "a comparison");
        let wrapped = "fn a() { let file: syn::File = dbg!(i.parse()?); }";
        assert_eq!(xtask(wrapped), rule, "an annotated `let` around a macro");
        let inferred = "fn read(i: In) -> syn::Result<File> { let file: _ = i.parse()?; Ok(file) }";
        assert_eq!(xtask(inferred), rule, "a `let` annotated `_`");
        let partial =
            "fn read(i: In) -> syn::Result<File> { let file: syn::Result<_> = i.parse(); file }";
        assert_eq!(xtask(partial), rule, "a `let` annotated with a `_` inside");
        let error =
            "fn read(i: In) -> syn::Result<File> { let file: Result<_, E> = i.parse(); file }";
        assert_eq!(xtask(error), rule, "a `_` beside a named type");
        assert_eq!(xtask("type Disk = std::fs::File;"), NONE, "the standard library's `File`");
        let opened = "fn open(t: &str) -> std::io::Result<std::fs::File> { t.parse() }";
        assert_eq!(xtask(opened), NONE, "a return type of the standard library's `File`");
        let test = "#[test]\nfn read(i: In) -> syn::Result<syn::File> { i.parse() }";
        assert_eq!(xtask(test), NONE, "a test function");
        assert_eq!(xtask("type Parsed = syn::Result<syn::File>;"), rule, "an alias that names it");
        assert_eq!(xtask("type Files = Vec<File>;"), rule, "an alias of a list of `File`");
        assert_eq!(xtask("type Parsed = syn::Result<syn::Expr>;"), NONE, "another type");
    }
}
