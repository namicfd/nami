# ADR-20261210-0117: Naming rules read names passed to macros

- Date: 2026-12-10
- Deciders: maintainer
- Amends: ADR-20261204-1501 (point 4, the item on macro arguments; Enforcement, the issue that
  tracks it)
- Summary: `abbreviation` and `qualifier-last` read a name that a call passes to a
  `macro_rules!` macro defined before it in the same file, for the body to declare, so
  ADR-20261204-1501 keeps only the rest of that limit, tracked by #770, #773 and #774.

## Context

ADR-20261204-1501, point 4, lists as a known limit of the naming rules, accepted by the code
owner: "`abbreviation` and `qualifier-last` do not read a name that a macro call passes to a
`macro_rules!` body to declare, such as `tmp` in `make_fn!(tmp)` with `fn $name() {}`"
(issue #446). Its Enforcement names #446 as the issue that tracks the fix. Issue #446 is now
fixed for a macro that the same file defines before the call, so the item's example no longer
holds. Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR.

## Decision

1. **ADR-20261204-1501, point 4, the item on macro arguments.** Read it as: "`abbreviation`
   and `qualifier-last` do not read a name that a call passes, for the body to declare, to a
   `macro_rules!` macro that another file defines or that the call names through a path, nor
   when tidy's reading of the macro's arms does not match the call (#770), nor when the body
   binds the name in a closure's parameters, a `match` arm or a larger pattern, or the call's
   fragment holds it with other tokens (#773), nor when the body declares it as a type or
   lifetime generic parameter or a `use` rename (#774); the narrower rest of the limit of #446,
   accepted in comment 4805407289, 2026-12-04,
   <https://github.com/namicfd/nami/pull/336#discussion_r4805407289>;". The rest of point 4
   stands.
2. **ADR-20261204-1501, Enforcement, point 4.** Read "issues #442, #446, #460, #461 and #462
   track their fixes" as "issues #442, #770, #773, #774, #460, #461 and #462 track their fixes".
   The rest stands.

## Enforcement

`passed_names` in `xtask/src/tidy/tokens.rs` matches a call of a `macro_rules!` macro,
defined before it in the file, against the macro's arms, and the naming rules declare each
identifier that a fragment of the matched arm holds alone and binds to a `$name` that the body
declares a name with. The unit tests of `passed_names` in that module,
`naming_rules_read_macro_fragments_and_passed_names` in `xtask/src/tidy/rust_source.rs`, and
the fixture `abbreviation.fires.fixture` pin it. The
rest of the limit is recorded in the `abbreviation` and `qualifier-last` rows of
`xtask/src/tidy/registry.rs`, in the module docs of `rust_source.rs` and `tokens.rs`, and
in issues #770, #773 and #774.

## Consequences

- The rules only tighten: a name they reported before is still reported.

## Alternatives considered

- **Leave point 4 as it is.** Its example, `make_fn!(tmp)`, would name a gap that the code no
  longer has.

## Evidence

- Issues #446, #770, #773 and #774.
- The pull request that fixes #421 and #446: the matching, its tests and the rows' detail.
