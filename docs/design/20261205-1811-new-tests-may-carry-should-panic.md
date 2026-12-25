# ADR-20261205-1811: New tests may carry should panic

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-0033 (point 7) and ADR-20261202-1021 (point 3)
- Summary: For `cargo xtask test-integrity`, a test that the base does not have may carry
  `#[should_panic]` or `#[ignore]`, bare, without the `changes-tests` label. Adding either to a
  test that the base has still needs the label, and so does a new test's Miri skip; any other
  `cfg` predicate on a new test but the bare `test` still counts as a gate.
- Changed: 2026-12-25, #1310, ruled by the maintainer: Consequences, a new test's
  Miri skip waits for the code owner's approver (ADR-0033, point 7)

## Context

ADR-0033, point 7, fails a pull request that "adds `#[ignore]` or `#[should_panic]`", and
ADR-20261202-1021, point 3, counts an attribute whose predicate is not on the same test in the
base as added. A new test has no base, so the check that PR #502 builds reported every
`should_panic` and `ignore` on a new test.

TigerStyle asks for a test that trips each assertion, and such a test is a new `#[test]` with
`#[should_panic(expected = "...")]`. Every M0 kernel PR adds some: #535 adds five, and #534,
#536, #537 and #538 add more. Each would wait for a code owner's label. Yet a new test removes no
coverage: the label guards against weakening a test that already exists.

## Decision

The maintainer decided, as relayed by his proxy on 2026-12-05: "exempt brand-new test
functions. The `changes-tests` label is still needed when #[should_panic] (or #[ignore]) is
added to an EXISTING test." Asked about the Miri skip, he decided, as relayed the same day: "NO
on the Miri skip. A Miri skip on a new test still needs the changes-tests label."

1. **A new test may carry `should_panic` and `ignore`.** A test that the base does not have, by
   its identity (file and module path), may carry a bare `#[should_panic]` or `#[ignore]`
   without the label. This amends ADR-0033, point 7, and ADR-20261202-1021, point 3, for new
   tests.
2. **An existing test still needs the label.** Adding `should_panic` or `ignore` to a test that
   the base has, or changing its predicate, needs the label as before, and so does weakening a
   `should_panic`'s `expected` (ADR-20261202-2046).
3. **Nothing else changes for new tests.** A new test still takes on the gates of the modules
   around it, and a `cfg` predicate on the test itself, such as the `feature = "slow"` of
   `#[cfg_attr(feature = "slow", ignore)]`, still counts as a gate it gains (ADR-20261202-1021,
   point 4). A Miri skip, `#[cfg_attr(miri, ignore = "..")]`, still needs the label on a new
   test as on any other (ADR-20261202-1021, point 1).

## Enforcement

`xtask/src/test_integrity/compare.rs`: `new_test` reports only a new test's Miri skip and the
module gates around it; `should_panic_changes` and `kept_test` report an added or re-gated
attribute on a kept test; `compare` reports every gate the head gains, a new test's own `cfg`
predicates included.
The test `xtask::test_integrity::tests::new_tests_may_carry_should_panic` pins all three
points:
- a new test with `#[should_panic(expected = "..")]` or `#[ignore]` passes without the label;
- `#[should_panic]` or `#[ignore]` added to a kept test still needs it;
- a new test with `#[cfg_attr(miri, ignore = "..")]` or `#[cfg_attr(feature = "slow", ignore)]`
  still needs it.

## Consequences

- An M0 kernel PR that adds assertion-tripping tests needs no label for them.
- A renamed test is a removed test plus a new one, so it still needs the label.
- A new test that Miri cannot run, skipped with `#[cfg_attr(miri, ignore = "..")]`, still
  waits for the code owner's approver, as ADR-20261202-1021's consequence "Every later Miri
  skip waits for the code owner's approver" says.
- A new test that is ignored from the start adds no coverage. Review sees it in the diff.

## Alternatives considered

- **Keep the label for new tests.** Every M0 kernel PR would wait for a code owner's label for
  tests that add coverage.
- **Exempt only `should_panic` on new tests.** The maintainer's decision exempts new test
  functions as a whole.
- **Exempt a new test's Miri skip too.** The maintainer decided against it: a Miri skip on a
  new test still needs the label.

## Evidence

Before this ADR, PR #502's check reported every `should_panic` and `ignore` on a new test
(`compare.rs`, `new_test`). The maintainer's decision, relayed on 2026-12-05.
