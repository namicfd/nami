//! `nami_underscore_must_use`: no `#[must_use]` value bound to an `_name` and dropped unread
//! (TIGER_STYLE.md, Errors).
//!
//! clippy's `let_underscore_must_use` reports `let _ = fallible();`, but only for the bare `_`
//! pattern. `let _written = fallible();` drops the error just the same, and the leading
//! underscore keeps rustc's `unused_variables` quiet. This lint reports such a `let`: its pattern
//! is a single binding whose name starts with `_`, and its initialiser is a value of a
//! `#[must_use]` type (a `Result`, a tuple or array holding one, or any type marked
//! `#[must_use]`) or the result of a call of a `#[must_use]` function or method. A `let` that a
//! macro writes is seen too, and so is test code.
//!
//! # Known gaps
//!
//! - Only a `let` whose whole pattern is one binding is seen: `let (_a, _b) = (fallible(), 1);`
//!   and `let Wrapper(_inner) = ...;` are not.
//! - A borrow of a temporary, `let _borrowed = &fallible();`, is not seen: the `Result` lives
//!   to the end of the scope and is never read, but its type is a reference.
//! - A binding outside a `let`, such as a match arm `Err(_error) => {}` or a parameter
//!   `_result: Result<(), Error>`, is not seen.

use clippy_utils::diagnostics::span_lint;
use clippy_utils::is_must_use_func_call;
use clippy_utils::ty::opt_must_use_path;
use rustc_hir::{LetStmt, LocalSource, PatKind};
use rustc_lint::{LateContext, Lint};

/// Reports `local` if it binds a `#[must_use]` value to a single name that starts with `_`.
pub fn check_local(cx: &LateContext<'_>, lint: &'static Lint, local: &LetStmt<'_>) {
    if !matches!(local.source, LocalSource::Normal) {
        return;
    }
    let PatKind::Binding(_, _, ident, None) = local.pat.kind else {
        return;
    };
    let Some(init) = local.init else {
        return;
    };
    let name = ident.name.as_str();
    if !name.starts_with('_') {
        return;
    }
    let ty = cx.typeck_results().expr_ty(init);
    if opt_must_use_path(cx, ty).is_none() && !is_must_use_func_call(cx, init) {
        return;
    }
    span_lint(
        cx,
        lint,
        local.span,
        format!(
            "`{name}` binds a `#[must_use]` value of type `{ty}` and drops it unread; handle \
             it (`?`, `match`, or pass it on), or, for a guard held to the end of its scope, \
             name it without the underscore and end it with `drop` (TIGER_STYLE.md, Errors)"
        ),
    );
}
