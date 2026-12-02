# ADR-20261202-1302: A lint appended to an existing registration is an edit

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0022 (point 2 (b): the dispatch calls; point 3, the Mutants row: the exempt
  hunks)
- Summary: The ratchet calls a new lint additive only when it adds its own
  `register_lints(&[NAME]);` statement; a lint appended to an existing `register_lints` call
  is an edit, and the base side of that hunk is not exempt from mutant coverage.

## Context

ADR-0022, point 2 (b), lists among the additive dispatch calls "the base's registration with
new lints appended", and its Mutants row counts such a registration "as a dispatch call on both
sides of its hunk", so the base's statement needs no mutant. The ratchet implemented that with
`dispatch::appended_lints` and the `Class::replaced` exemption.

Since #237, tidy's `lint-library-order` refuses a `register_lints` call that names more than one
lint, so a new lint adds its own `register_lints(&[NAME]);` statement. No change that passes
tidy can append a lint to an existing call any more. The ratchet still accepted the form, and
still exempted the base's statement from mutant coverage: a tolerance and a coverage exemption
that serve only a form the rules refuse (#256).

## Decision

1. **ADR-0022, point 2 (b).** Read "`place.register_lints(&[NEW, ..]);` with new lints only, or
   the base's registration with new lints appended" as "`place.register_lints(&[NEW, ..]);`
   with new lints only". A changed existing `register_lints` statement, new lints appended to
   it among them, is an edit like any other changed statement of an existing function.
2. **ADR-0022, point 3, Mutants row.** The sentence "A registration with new lints appended
   counts as a dispatch call on both sides of its hunk." no longer holds. On the base side,
   only the test module and comments or blank lines are exempt.

## Enforcement

`compare_function` in `xtask/src/ratchet/class.rs` accepts a new or changed statement of an
existing function only through `dispatch::names`, which takes a `register_lints` call only when
every lint it names is new. `mutants::uncovered_hunks` exempts on the base side only what
`hunks::exempt_ranges` returns. The test `declarations_are_recorded_with_their_lines` asserts
that a lint appended to the base's registration is an edit; `a_new_lint_is_additive` asserts
that a new lint with its own statement stays additive. Tidy's `lint-library-order` refuses the
appended form before the ratchet sees it.

## Consequences

- The ratchet's additive class is narrower: what it accepts is what tidy accepts.
- A diff that appends a lint to an existing registration, if one ever bypassed tidy, now waits
  for the reviewer app's or a code owner's approval.
- No supported layout changes: the canonical lint diff and the lint library already register
  one lint per statement.

## Alternatives considered

- **Keep the tolerance.** It costs nothing at runtime, but it is an exemption from mutant
  coverage for a form no valid change can take, and the ratchet's additive class should not be
  wider than the rules allow.
- **Leave ADR-0022's text as it is.** The ADR would then call additive what the ratchet calls an
  edit; ADR-20261129-1613 makes a change to an ADR on `main` go through a new ADR.

## Evidence

- Issue #256, filed by `nami-agent[bot]`.
- PR #237 (tidy's `lint-library-order`: one lint per `register_lints` call) and PR #259 (the
  ratchet's tests and canonical lint diff in the sorted, one-lint-per-call layout).
