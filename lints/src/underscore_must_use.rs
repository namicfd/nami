//! `nami_underscore_must_use`: no `#[must_use]` value bound to an `_name` and dropped unread
//! (`TIGER_STYLE.md`, Errors).
//!
//! clippy's `let_underscore_must_use` reports `let _ = fallible();`, but only for the bare `_`
//! pattern. `let _written = fallible();` drops the error just the same, and the leading
//! underscore keeps rustc's `unused_variables` quiet. This lint reports such a `let`: its pattern
//! is a single binding whose name starts with `_`, and its initialiser is a value of a
//! `#[must_use]` type (a `Result`, a tuple or array holding one, or any type marked
//! `#[must_use]`) or the result of a call of a `#[must_use]` function or method. A `let` that a
//! macro writes is seen too, and so is test code. So are the `let`s that rustc writes to move the
//! parameters of an `async` or `gen` function or closure into its body: a parameter `_result:
//! Result<(), Error>` of one is reported. Some of those reports are false, because rustc names the
//! binding: a pattern parameter, `(first, second): (Result<(), Error>, u32)`, is reported as
//! `__arg0`, and a wildcard `_: Result<(), Error>` as `_`, names the code cannot change. All of
//! them need `async`, which tidy bans outside macro tokens, or `gen`, which tidy cannot parse in a
//! `gen fn` and which needs a nightly feature that nami's crates, built on the stable toolchain,
//! do not have.
//!
//! # Known gaps
//!
//! - Only a `let` whose whole pattern is one binding is seen: `let (_a, _b) = (fallible(), 1);` and
//!   `let Wrapper(_inner) = ...;` are not.
//! - A borrow of a temporary, `let _borrowed = &fallible();`, is not seen: the `Result` lives to
//!   the end of the scope and is never read, but its type is a reference.
//! - A binding outside a `let`, such as a match arm `Err(_error) => {}` or a parameter `_result:
//!   Result<(), Error>` of a function or closure that is neither `async` nor `gen`, is not seen.
//! - A value dropped explicitly is not seen: `let result = fallible(); drop(result);` and
//!   `drop(fallible())` hand the value to `drop`, so no check reports the error left unread.
//! - A read that discards the value is not seen: `if fallible().is_ok() {}` reads the `Result` and
//!   throws the answer away, and no check reports it.
//! - A known limit, the other way: an `async` function or closure written inside a macro's tokens,
//!   a `macro_rules!` body or a call such as `vec![..]`, gets past tidy's `async` ban, which does
//!   not read macro tokens. A pattern or wildcard parameter of one is falsely reported, as `__arg0`
//!   or `_`.

use clippy_utils::diagnostics::span_lint;
use clippy_utils::is_must_use_func_call;
use clippy_utils::ty::opt_must_use_path;
use rustc_hir::{LetStmt, PatKind};
use rustc_lint::{LateContext, Lint};

/// Reports `local` if it binds a `#[must_use]` value to a single name that starts with `_`.
pub fn check_local(context: &LateContext<'_>, lint: &'static Lint, local: &LetStmt<'_>) {
    let PatKind::Binding(_, _, ident, None) = local.pat.kind else {
        return;
    };
    let Some(initialiser) = local.init else {
        return;
    };
    let name = ident.name.as_str();
    if !name.starts_with('_') {
        return;
    }
    let value_type = context.typeck_results().expr_ty(initialiser);
    let value = if opt_must_use_path(context, value_type).is_some() {
        format!("a value of the `#[must_use]` type `{value_type}`")
    } else if is_must_use_func_call(context, initialiser) {
        format!("the result of a `#[must_use]` call, of type `{value_type}`,")
    } else {
        return;
    };
    span_lint(
        context,
        lint,
        local.span,
        format!(
            "`{name}` binds {value} to a name that marks it unused; give it a plain name and \
             handle it: propagate it with `?`, `match` on it, or return it \
             (TIGER_STYLE.md, Errors)"
        ),
    );
}
