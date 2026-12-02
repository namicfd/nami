# ADR-20261202-1304: The ratchet judges a pull request's own lint UI cases

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the Lint corpus row)
- Summary: The ratchet also runs the head's lint library on the head's own UI cases, and each
  place where that run does not reproduce the head's `.stderr` files is a finding, so that no
  pull request can bring a case that breaks the base's lint-corpus check for the next one.

## Context

ADR-0022's Lint corpus row compiles only the base's UI cases, and before it judges anything it
checks that the base's library reproduces the base's `.stderr` files. A pull request's new or
changed cases never went through that harness before they merged. #147 added a case whose
`.stderr` was right only in edition 2015, the edition the lint library's UI test then compiled
its cases in, while the ratchet compiles them in edition 2024. Its own ratchet passed. Once it
merged, the base check failed, and every pull request below `lints/` got no verdict (#185),
including the fix (#186), which merged by the admin bypass.

## Decision

1. **The head's own cases are judged.** The observing job also runs the head's lint library on
   the head's own UI cases, through the same harness as the base's and under a random package
   name of its own. The judge's `lint head cases` step requires that run to reproduce the
   head's `.stderr` files as the base's run must reproduce the base's: each located error there
   is a diagnostic of the run, and each diagnostic of a declared lint, at any level, is located
   there. Notes, and the run's diagnostics without a lint code, are left to the UI test.
2. **A mismatch is a finding on the pull request.** Each place where the run and a `.stderr`
   disagree is a `lint-corpus` finding at that place, as is a head case that the harness cannot
   read. A head without UI cases, and a missing or broken run, is no verdict, as for the base.
3. **Scope.** The head's cases are judged as one package, and are not also planted in a crate
   as the base's are for the end-to-end check. Entries of `lints/ui` other than top-level `.rs`
   files are judged by neither check (#208).

## Enforcement

- `xtask/src/ratchet/lint.rs`: `observe_head_cases` and `head_cases_step`.
- Tests: `the_head_s_own_ui_cases_must_reproduce_their_stderr`,
  `a_mismatch_on_an_unchanged_case_points_at_the_base` and
  `a_head_without_ui_cases_gets_no_verdict` in `xtask/tests/ratchet.rs`, and the fault-injection
  test, which covers the step and its observe phase.

## Consequences

- A pull request that brings a case the UI test and the ratchet compile differently fails
  before it merges, instead of breaking the base check for every later pull request below
  `lints/`.
- The observing job compiles the head's cases once more, in the head's target directory, so
  the lint library is built only once.
- A base that is already broken still gives every pull request below `lints/` no verdict, and
  its unchanged broken cases are findings too. How such a base is repaired is not decided here
  (#266).

## Alternatives considered

- **Judge only the head's new or changed cases.** Judging all of them is as cheap, and it also
  catches a change to the lint library that alters an unchanged case's output without
  re-blessing its `.stderr`.
- **Run the head's UI test instead.** The UI test is the head's code and has its own harness;
  the point is that the ratchet's harness, which judges the next pull request, reproduces the
  cases.

## Evidence

- #147, #185, #186 and #187. A run of the ratchet with a head whose
  `recursion_drop_capture.stderr` moved one diagnostic gave exactly the two findings at that
  case, with the real dylint library.
