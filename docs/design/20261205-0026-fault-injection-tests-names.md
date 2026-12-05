# ADR-20261205-0026: The ratchet's fault-injection test is four tests

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-0022 (point 3, "The fault-injection test", and the Enforcement line for point 3:
  the test's name), ADR-20261202-0814 (Summary, Context, Decision and Enforcement: the
  test's name)
- Summary: Where ADR-0022 and ADR-20261202-0814 name the fault-injection test
  `no_failed_step_drops_another_step_s_finding`, read "the tests whose names start with
  `no_failed_step_drops_another_step_s_finding`": four tests in `xtask/tests/ratchet.rs` that
  together check what the ADRs describe. No code or rule changes.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. ADR-0022 (point 3,
"The fault-injection test", and its Enforcement line for point 3) and ADR-20261202-0814
(Summary, Context, Decision and Enforcement) describe the whole fault matrix and the failing
phases of `observe` as one test, `no_failed_step_drops_another_step_s_finding`.

PR #394 split that test into four, so that none comes near nextest's time limit on a slow
runner (#391). The coverage is the same, and the old name is the prefix of all four, so a
filter on it runs them all, but the ADRs' text names one function (#395).

ADR-20261204-2002 has since turned mutation testing off on pull requests. That changes nothing
these two ADRs say about the test: the tests judge with mutation testing on (`Tools::mutants`,
against a fake cargo-mutants), as a local run without `--no-mutants` does, so every step of
`STEPS`, the mutation and null-mutant steps included, is still in the matrix. The path with
mutation testing off is tested by `mutation_testing_off_is_no_missing_evidence`, as
ADR-20261204-2002's Enforcement records.

## Decision

1. **ADR-0022, point 3 ("The fault-injection test") and the Enforcement line for point 3;
   ADR-20261202-0814, Summary, Context, Decision and Enforcement.** Read
   "`no_failed_step_drops_another_step_s_finding`" and "the test" as "the tests whose names
   start with `no_failed_step_drops_another_step_s_finding`", in `xtask/tests/ratchet.rs`:
   - `no_failed_step_drops_another_step_s_finding`: the accounting (each step of `STEPS`
     reaches its body or records why it skipped, with observations, without them and with
     carried evidence that cannot be read) and the matrix for each failing step S in the first
     half of `STEPS`;
   - `no_failed_step_drops_another_step_s_finding_second_half`: the matrix for each failing
     step S in the second half of `STEPS`;
   - `no_failed_step_drops_another_step_s_finding_observing_first_half`: the first half of the
     failing phases of `observe`;
   - `no_failed_step_drops_another_step_s_finding_observing_second_half`: the second half of
     the failing phases of `observe`, the last of them without a fixed seed, as in CI.

   What the ADRs require of the test, they require of the four together.

## Enforcement

No new mechanism. The four tests are the enforcement that ADR-0022 and ADR-20261202-0814
already name. A filter on the shared prefix, such as
`cargo nextest run -p xtask no_failed_step_drops_another_step_s_finding`, runs all four.

## Consequences

- ADR-0022 and ADR-20261202-0814, read with this ADR, name the tests that exist.
- The run counts and timings in ADR-20261202-0814 are measurements of the single test at the
  time and stay as recorded.

## Alternatives considered

- **Edit the two ADRs in place.** ADR-20261129-1613, point 3, forbids it: this is not a status
  line, links or a mechanical change applied to every ADR.
- **Merge the four tests back into one.** It brings back the risk of nextest's time limit on a
  slow runner, which #394 removed.

## Evidence

- Issue #395, filed by `nami-agent[bot]`.
- PR #394 (`xtask/tests/ratchet.rs`: the four tests and their `Goal` comments).
- PR #449 and ADR-20261204-2002 (`mutation_testing_off_is_no_missing_evidence`).
