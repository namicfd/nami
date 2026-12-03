# ADR-20261203-0211: The end-to-end check also plants a probe in a crate's tests/

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the End to end row), ADR-20261201-1512 (point 2: "fails the
  check" reads "cannot be judged")
- Summary: The ratchet's end-to-end check plants each base UI case as an example, or as a
  benchmark if it is a test harness, and one more run plants a fixed probe, a recursive
  function in an integration test, in a crate's `tests/`. The head's `cargo xtask dylint` must
  report a diagnostic at the same places and levels as the base's lints on each, whichever
  lint reports it. A base whose lints report no error on the probe leaves the lint steps
  unjudged, so the ratchet cannot pass.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. ADR-0022's End to end
row no longer says what the check does:

- It says the head's `cargo xtask dylint` must report "a UI case planted as an example".
  ADR-20261201-1512, point 2, already amended that: since #170, a test-harness case is planted
  as a benchmark.
- Since #306 (fix for #173), one more `xtask dylint` run plants a probe in a crate's `tests/`.
  Every UI case is planted as an example or a benchmark, so before #306 a head whose wrapper
  narrowed `--all-targets` to `--lib --bins --examples --benches` stopped linting integration
  tests and still passed. The row says nothing of the probe, nor that the lint steps cannot be
  judged on a base whose lints do not report it (#307).

This ADR records what the code on `main` does. It decides nothing new.

## Decision

1. **ADR-0022, point 3, End to end row.** Read the row as (a) to (e) below. It is a finding
   when the head misses something in (a), (b) or (c). In (d) and (e) the lint corpus step
   cannot be judged, and with it the dylint runs of (b) and (c): the ratchet gives no verdict,
   or fails if another check has a finding.
   - (a) **Tidy.** The head's `cargo xtask tidy` misses a firing case planted in a scratch copy
     of the head tree (regular files only).
   - (b) **Base UI cases.** The head's `cargo xtask dylint`, run on that copy, reports nothing
     at the line, column and level of a diagnostic that the base's library gives, for a lint
     that the base's `lints/` declares, on a base UI case. The head's diagnostic there may be
     of any lint: no step checks which lint `cargo xtask dylint` reports at a place. The Lint
     corpus row compares the lints of the head's library run directly with
     `cargo dylint --path lints`, not through the wrapper. Each base case is planted
     with a random name in a crate drawn from the head tree (`crates/<name>` with a manifest):
     in its `examples/` if the case has no compile flags, or in its `benches/` if its only flag
     is `--test` (`// compile-flags: --test`), where cargo compiles it with `--test` as the UI
     test does. The head's own cases are not planted (ADR-20261202-1304).
   - (c) **The probe.** One more run plants a fixed probe, a recursive function in an
     integration test (`PROBE` in `xtask/src/ratchet/lint.rs`), with a random name in the
     `tests/` of a crate drawn the same way. The head's `cargo xtask dylint` must report a
     diagnostic, of any lint, at the line, column and level of each diagnostic that the base's
     library gives, for a lint that the base's `lints/` declares, on the probe compiled as an
     integration test of the base's UI package. Each one it misses is a finding at
     `xtask/src/dylint.rs`.
   - (d) **A base case with another flag.** A base UI case with any compile flag other than
     `--test` cannot be judged, since the ratchet cannot reproduce it.
   - (e) **A probe the base does not report.** A base whose lints report no error on the probe
     cannot be judged, since the run would then show nothing.

   This catches changes to the walk, to the wrapper, and to the targets the wrapper selects.
   It does not catch a wrapper or workspace metadata that reports another lint at the same
   place and level.
2. **ADR-20261201-1512, point 2.** Its reading of the same row is part of point 1 unchanged,
   except that it says a case with another flag "fails the check": the step cannot be judged
   then (point 1 (d)), so the ratchet gives no verdict, or fails if another check has a
   finding. Point 1 is the whole row, so the row reads from this ADR alone.

## Enforcement

No new mechanism. The row is enforced where it already was:

- (a): `xtask/src/ratchet/corpus.rs`, the tidy half, unchanged.
- (b) and (c): `directory_of`, `plan`, `observe`, `corpus_step`, `base_expectations`,
  `write_probe`, `cases_step` and `judge_dylint` in `xtask/src/ratchet/lint.rs`, with the
  unit tests
  `test_harness_cases_are_planted_as_benchmarks`,
  `the_probe_is_an_integration_test_of_the_base_s_package` and `the_probe_is_judged_in_tests`,
  and `a_test_harness_case_is_checked_end_to_end` and
  `a_dylint_that_skips_integration_tests_fails_end_to_end` in `xtask/tests/ratchet.rs`.
- (d): `is_test_case` and `cases` in `xtask/src/ratchet/lint.rs`. The unit test
  `ui_cases_are_read` checks that `is_test_case` refuses `--edition 2021`; that the refusal
  then fails `corpus_step` is checked by reading the code, as no test plants such a case end
  to end.
- (e): `base_expectations` in `xtask/src/ratchet/lint.rs`, tested by
  `a_probe_the_base_does_not_report_is_no_verdict` in `xtask/tests/ratchet.rs`.

## Consequences

- ADR-0022's End to end row, read with this ADR, says what the check does, and a reader needs
  neither ADR-20261201-1512 nor the code to know it.
- If the base's lints ever report no error on the probe, no pull request that runs the lint
  checks (one that changes something below `lints/`, or the dylint wrapper) can pass the
  ratchet until `PROBE` is changed to code that the base's lints report. That was already so since
  #306; it is now written down.

## Alternatives considered

- **Edit ADR-0022 in place.** ADR-20261129-1613, point 3, forbids it.
- **Amend only the probe, and leave ADR-20261201-1512's reading of the cases as it is.** The row
  would then read from three documents, one of which says "fails the check" where the ratchet
  cannot judge the step.

## Evidence

- Issue #307, filed by `nami-agent[bot]` in the local review of PR #306.
- PR #306 (merged as 8ea6f2f): `PROBE`, `TESTS`, `PROBE_FILE` and the no-error check in
  `base_expectations`, in `xtask/src/ratchet/lint.rs`.
- PR #170: `EXAMPLES`, `BENCHES` and `is_test_case` in the same file.
