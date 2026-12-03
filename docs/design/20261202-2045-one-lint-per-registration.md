# ADR-20261202-2045: A lint registration is a dispatch call only for one new lint

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0022 (point 2 (b): the dispatch calls, as ADR-20261202-1302 left it),
  ADR-20261202-1302 (Consequences: the premise that tidy alone keeps a multi-lint registration
  from merging)
- Summary: The ratchet counts a new `register_lints` statement as an additive dispatch call only
  when it names exactly one lint, a new one: `place.register_lints(&[NEW]);`. A statement that
  names two or more lints, an existing one or none is an edit.

## Context

ADR-0022, point 2 (b), as ADR-20261202-1302 left it, lists among the additive dispatch calls
"`place.register_lints(&[NEW, ..]);` with new lints only". A dispatch call is exempt from mutant
coverage. So `lint_store.register_lints(&[NAMI_NEW_ONE, NAMI_NEW_TWO]);` is additive to the
ratchet's class.

Two checks keep that statement from merging today, and each covers only part of the lint
library:

- tidy's `lint-library-order` (since #237) refuses a `register_lints` call that names two or
  more lints, but only in a top-level function `register_lints` of a file below `lints/src/`.
  It lets through a call that names one lint, new or not, or none, and a call of any length in
  another function;
- the ratchet's dialect (`dialect::lints`) refuses, so that the rule-set step fails, every
  `register_lints` call in a file other than `lints/src/lib.rs`, and in `lib.rs` every call
  that is not an unconditional statement of the top-level `register_lints`.

So no multi-lint statement merges unreviewed today. Still, the ratchet's additive class was
wider than the rules, and exempted from mutant coverage a form that no valid change can take.
ADR-20261202-1302 named this gap in its Consequences and left it to issue #271. Its premise there,
"Tidy runs on every pull request's head, so no such call merges today", holds only for tidy and
the dialect together, as the list above says.

## Decision

1. **ADR-0022, point 2 (b).** Read "`place.register_lints(&[NEW, ..]);` with new lints only" as
   "`place.register_lints(&[NEW]);`, naming exactly one lint, a new one, by its plain name". A
   new `register_lints` statement that names two or more lints, an existing lint, no lint, or a
   lint by a qualified path or with an attribute is an edit like any other new statement of an
   existing function that is no dispatch call.
2. **ADR-20261202-1302, Consequences.** Read its premise as: tidy's `lint-library-order` and the
   ratchet's dialect together keep a multi-lint registration from merging unreviewed, each in
   the part of the lint library that the Context above gives it.

## Enforcement

`compare_function` in `xtask/src/ratchet/class.rs` accepts a new statement of an existing
function only through `dispatch::names`, which takes a `register_lints` call only when its
argument is `&[NAME]`, one plain name, and that lint is new (`dispatch::lint_name`). The test
`a_registration_names_one_new_lint` asserts that two new lints, each in a statement of its own,
are additive, and that one new statement is an edit when it names both, an existing lint or
none, or the new lint by a qualified path (`&[crate::NAME]`, `&[<T>::NAME]`) or with an
attribute, or passes the array as `&mut`.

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
  requires the one name to be new. The gap that ADR-20261202-1302 lists in its Consequences is
  closed.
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
- ADR-20261202-1302, Consequences, which names the gap and defers it to #271.
- PR #237 (tidy's `lint-library-order`: one lint per `register_lints` call).
