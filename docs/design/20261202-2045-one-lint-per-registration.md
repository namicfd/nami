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

Tidy's `lint-library-order` refuses that statement: since #237, every `register_lints` call in
the lint library names exactly one lint. Tidy runs on every pull request's head, so no such call
merges today, but the ratchet's additive class is wider than the rules, and exempts from mutant
coverage a form no valid change can take. ADR-20261202-1302 named this gap in its Consequences
and left it to issue #271.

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
edit. Tidy's `lint-library-order` refuses a call that names more than one lint before the
ratchet sees it.

## Consequences

- The ratchet's additive class for the lint library now equals what tidy lets through: one
  `register_lints(&[NAME]);` statement per new lint. The gap that ADR-20261202-1302 lists in its
  Consequences is closed.
- No supported layout changes: the canonical lint diff and the lint library already register
  one lint per statement.
- A diff that registers several new lints in one statement, if one ever bypassed tidy, now waits
  for the reviewer app's or a code owner's approval, and its statement is no longer exempt from
  mutant coverage.

## Alternatives considered

- **Keep "with new lints only".** Tidy blocks the form on every head, so the gap costs nothing
  today, but it is a coverage exemption for a form the rules refuse, and it would open silently
  if `lint-library-order` were ever relaxed.
- **Refuse it only in tidy.** That is the state before this ADR: two checks that disagree about
  the same form, where the ratchet, which decides what merges without review, is the looser one.

## Evidence

- Issue #271, filed by `nami-agent[bot]` while fixing #256 (PR #267).
- ADR-20261202-1302, Consequences, which names the gap and defers it to #271.
- PR #237 (tidy's `lint-library-order`: one lint per `register_lints` call).
