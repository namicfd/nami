# ADR-20261202-2045: A lint registration is a dispatch call only for one new lint

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0022 (point 2 (b): the dispatch calls, as ADR-20261202-1302 left it)
- Summary: The ratchet counts a new `register_lints` statement as an additive dispatch call only
  when it names exactly one lint, a new one: `place.register_lints(&[NEW]);`. A statement that
  names two or more lints, an existing one or none is an edit.

## Context

ADR-0022, point 2 (b), as ADR-20261202-1302 left it, lists among the additive dispatch calls
"`place.register_lints(&[NEW, ..]);` with new lints only". A dispatch call is exempt from mutant
coverage. So `lint_store.register_lints(&[NAMI_NEW_ONE, NAMI_NEW_TWO]);` is additive to the
ratchet.

Two checks keep that statement from merging as additive today, and each covers only part of the
lint library:

- tidy's `lint-library-order` (since #237) refuses a `register_lints` call that names more than
  one lint, but only in the top-level function `register_lints` of `lints/src/lib.rs`. Its own
  test accepts a call that names two lints in another function;
- the ratchet's dialect gives no verdict on any `register_lints` call that is not an
  unconditional statement of that top-level function (`dialect::lints`). So a multi-lint call
  anywhere else never reaches the additive class, and waits for a code owner.

So no multi-lint statement merges unreviewed today. Still, the ratchet's additive class was
wider than the rules, and exempted from mutant coverage a form that no valid change can take.
ADR-20261202-1302 named this gap in its Consequences and left it to issue #271. Its premise,
"Tidy runs on every pull request's head, so no such call merges today", holds only together with
the dialect, as the list above says, and this ADR corrects it so.

## Decision

1. **ADR-0022, point 2 (b).** Read "`place.register_lints(&[NEW, ..]);` with new lints only" as
   "`place.register_lints(&[NEW]);`, naming exactly one lint, a new one". A new
   `register_lints` statement that names two or more lints, an existing lint or no lint is an
   edit like any other new statement of an existing function that is no dispatch call.

## Enforcement

`compare_function` in `xtask/src/ratchet/class.rs` accepts a new statement of an existing
function only through `dispatch::names`, which takes a `register_lints` call only when its
argument is `&[NAME]`, one plain name, and that lint is new (`dispatch::lint_name`). The test
`a_registration_names_one_new_lint` asserts that two new lints, each in a statement of its own,
are additive, and that one new statement naming both, or naming an existing lint or none, is an
edit. Independently of the ratchet's class, tidy's `lint-library-order` refuses a call that names
more than one lint in the top-level `register_lints`, and the ratchet's dialect gives no verdict
on a `register_lints` call anywhere else in the lint library.

`lint_name` reads only a plain name. A qualified one, `&[crate::NAME]`, which tidy's
`registered_lints` accepts by its last segment, makes the statement an edit. That is stricter
than tidy and safe: the statement then needs mutant coverage or a review. `main`'s
`dispatch::lint_names` refused it already, so this is no change.

## Consequences

- In the ratchet's additive class, a lint registration is now exactly what tidy lets through in
  the top-level `register_lints`: one `register_lints(&[NAME]);` statement per new lint, with a
  plain name. The gap that ADR-20261202-1302 lists in its Consequences is closed.
- No supported layout changes: the canonical lint diff and the lint library already register
  one lint per statement, by its plain name.
- A diff that registers several new lints in one statement, if one ever bypassed tidy, now waits
  for the reviewer app's or a code owner's approval, and its statement is no longer exempt from
  mutant coverage.

## Alternatives considered

- **Keep "with new lints only".** Tidy blocks the form on every head, so the gap costs nothing
  today, but it is a coverage exemption for a form the rules refuse, and it would open silently
  if `lint-library-order` were ever relaxed.
- **Refuse it only in tidy and the dialect.** That is the state before this ADR: checks that
  disagree about the same form, where the ratchet's class, which decides what merges without
  review, is the looser one.

## Evidence

- Issue #271, filed by `nami-agent[bot]` while fixing #256 (PR #267).
- ADR-20261202-1302, Consequences, which names the gap and defers it to #271.
- PR #237 (tidy's `lint-library-order`: one lint per `register_lints` call).
