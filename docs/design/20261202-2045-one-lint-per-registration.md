# ADR-20261202-2045: A lint registration is a dispatch call only for one new lint

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0022 (point 2 (b): the dispatch calls; point 3, the Mutants row: the exempt hunks)
- Summary: The ratchet counts a new `register_lints` statement as an additive dispatch call only
  when it names exactly one lint, a new one: `place.register_lints(&[NEW]);`. A statement that
  names two or more lints, an existing one or none is an edit, and so is a lint appended to an
  existing registration.
- Changed: 2026-12-22, #1103, ruled by the maintainer: new point 2, a changed registration is an
  edit, folded in from the ADR that decided it

## Context

ADR-0022, point 2 (b), first listed among the additive dispatch calls a registration of several
new lints, and the base's registration with new lints appended, whose hunk the Mutants row
exempted on both sides. Since #237, tidy's `lint-library-order` refuses a `register_lints` call
that names more than one lint, so no change that passes tidy can append one. #256 made the
appended form an edit; the list then held "`place.register_lints(&[NEW, ..]);` with new lints
only". A dispatch call is exempt from mutant coverage. So
`lint_store.register_lints(&[NAMI_NEW_ONE, NAMI_NEW_TWO]);` is additive to the ratchet's class.

Two checks keep that statement from merging today, and each covers only part of the lint
library:

- tidy's `lint-library-order` (since #237) refuses a `register_lints` call that names two or
  more lints, but only in a top-level function `register_lints` of a file below `lints/src/`.
  It lets through a call that names one lint, new or not, or none, and a call of any length in
  another function;
- the ratchet's dialect (`dialect::lints`) refuses, so that the rule-set step fails, every
  `register_lints` call in a file other than `lints/src/lib.rs`, and in `lib.rs` every call
  that is not an unconditional statement of the top-level `register_lints`.

So no multi-lint statement merges unreviewed today. Still, the ratchet's additive class was wider
than the rules, and exempted from mutant coverage a form that no valid change can take. Issue #271
records this gap.

## Decision

1. **The additive form is `place.register_lints(&[NEW]);`,** naming exactly one lint, a new one,
   by its plain name (ADR-0022, point 2 (b)). A new `register_lints` statement that names two or
   more lints, an existing lint, no lint, or a lint by a qualified path or with an attribute is an
   edit like any other new statement of an existing function that is no dispatch call.
2. **A changed `register_lints` statement is an edit,** new lints appended to it among them, like
   any other changed statement of an existing function. The base side of its hunk is not exempt
   from mutant coverage.

## Enforcement

`compare_function` in `xtask/src/ratchet/class.rs` accepts a new statement of an existing function
only through `dispatch::names`, which takes a `register_lints` call only when its argument is
`&[NAME]`, one plain name, and that lint is new (`dispatch::lint_name`). The test
`a_registration_names_one_new_lint` asserts that two new lints, each in a statement of its own,
are additive, and that one new statement is an edit when it names both, an existing lint or none,
or the new lint by a qualified path (`&[crate::NAME]`, `&[<T>::NAME]`) or with an attribute, or
passes the array as `&mut`. The test `declarations_are_recorded_with_their_lines` asserts that a
lint appended to the base's registration is an edit (point 2).

Apart from the class, tidy's `lint-library-order` refuses a call that names two or more lints
in a top-level `register_lints` below `lints/src/`, and the ratchet's dialect refuses every other
`register_lints` call, as the Context says.

`lint_name` reads only a plain name: no qualified path and no attribute. A qualified one,
`&[crate::NAME]`, which tidy's `registered_lints` accepts by its last segment, makes the
statement an edit. That is stricter
than tidy and safe: the statement then needs mutant coverage or a review. `main`'s
`dispatch::lint_names` refused it already, so this is no change.

## Consequences

- The ratchet's additive class accepts one new lint, by its plain name, per `register_lints`
  statement. That is stricter than tidy, which refuses only two or more names; the class also
  requires the one name to be new. The gap of #271 is closed.
- No supported layout changes: the canonical lint diff and the lint library already register
  one new lint per statement, by its plain name.
- A diff that registers several new lints in one statement, if one ever got past tidy and the
  dialect, now waits for the reviewer app's or a code owner's approval, and its statement is no
  longer exempt from mutant coverage.

## Alternatives considered

- **Keep "with new lints only".** Tidy and the dialect block the form on every head, so the gap
  costs nothing today, but it is a coverage exemption for a form the rules refuse, and it would
  open silently if either check were ever relaxed.
- **Refuse it only in tidy and the dialect.** That is the state before this ADR: checks that
  disagree about the same form, where the ratchet's class, which decides what merges without
  review, is the looser one.

## Evidence

- Issue #271, filed by `nami-agent[bot]` while fixing #256 (PR #267).
- Issue #256, filed by `nami-agent[bot]`, and PR #267: the appended form.
- PR #237 (tidy's `lint-library-order`: one lint per `register_lints` call).
