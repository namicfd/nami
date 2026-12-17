# ADR-20261217-1031: Test integrity matches assertion content

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-0033 (point 7), ADR-20261202-1021 (point 4), ADR-20261202-2046 (point 6) and
  ADR-20261205-1811 (point 3)
- Summary: `cargo xtask test-integrity` no longer counts assertions per test. Each assertion of
  the base's tests, normalised to its macro's name and condition arguments, the message left
  out, must still appear in the head's tests of the same package, as a multiset, among tests
  that run under the same conditions or fewer: a moved assertion passes, with the float
  literals of its conditions, a removed or changed one needs `changes-tests`, an added one is
  free. A `cfg` gate on a new test's own attributes needs no label. A renamed test of the
  base is still a removed one.

## Context

ADR-0033, point 7, fails a pull request that "removes an assertion from a test that still
exists". The check built it as a count per test: a kept test with fewer assertion macros than on
the base fails. That count both misfires and misses:

- **It fails a move.** PR #975 (2026-12-17) split `indirection_exceptions_are_narrow` and moved
  `assert_eq!((violation.rule, violation.line), ("kernel-indirection", 1), "{text}")` into the
  new test `indirection_exception_rows_match_the_file`. The count fell from 6 to 4, and the PR
  waited for a code owner's `changes-tests` for an assertion that still ran.
- **It passes a swap.** A kept test that drops one assertion and gains another keeps its count,
  so the check sees nothing.

ADR-20261205-1811, point 3, kept every `cfg` predicate on a new test as a gate it gains (under
ADR-20261202-1021, point 4). PR #964 (2026-12-17) added
`crate_tests_get_a_fresh_tmpdir_below_test_tmpdir` to `xtask/tests/bazel_hermetic.rs` under
`#[cfg(target_os = "linux")]`, like the tests around it, and that gate was the PR's only
finding. A new test removes no coverage: ADR-20261205-1811 exempted its `ignore` and
`should_panic` for that reason, and a gate on it skips nothing that ran before.

The maintainer asked, relayed by the Chief of Staff on 2026-12-17: replace the per-test count
with content matching, the normalised base assertions each still present in the head's tests of
the same crate as a multiset (a moved assertion passes, a deleted one fails, additions are free),
and allow a `cfg` gate on a new test, a renamed old test still counting as a removal. Asked
about assertion messages, the code owner ruled, relayed the same day at 11:54Z: ignore the
format message when matching, exactly and mechanically, so that a reworded message needs no
label.

## Decision

1. **Assertions are matched by content, per package.** An assertion is an `assert*!` or
   `debug_assert*!` invocation in a test's body, at any depth, normalised to its macro's name
   and its condition arguments' tokens: spacing, comments and the delimiter do not count, and a
   float literal counts by its value and suffix, as the check already compares floats. The check
   collects the base's assertions of every test, by the package that holds the test's file (the
   directory of the nearest manifest with `[package]` above it, read from each tree), and fails
   for each one that the head's tests of that package hold fewer times. A moved assertion
   passes, a removed or changed one fails, and an added one is free. This replaces point 7's
   "removes an assertion from a test that still exists" in ADR-0033. The float literals of a
   moved assertion's condition arguments move with it: point 7's check that a test keeps its
   float literals does not look for them in the test that the assertion left, as a multiset,
   where that test's head holds no assertion that its base lacks, so any other copy of such a
   float there, and every float outside the moved assertions, still counts. A test that gains
   an assertion keeps all its base floats to account for, so an assertion replaced in place,
   such as `err() < 1e-12` loosened to `err() < 1e-6` while a copy of the old one stands in
   another test, still needs the label. A float inside the arguments of an assertion nested in
   another belongs to the nested one only, so each float of a test counts once. An assertion
   moved to another test is one that a head assertion of another test matches, where its own
   test's head copy does not.
2. **The message does not count.** The condition arguments are the first of `assert!` and
   `debug_assert!`; the first two of `assert_eq!`, `assert_ne!`, `debug_assert_eq!` and
   `debug_assert_ne!`; and for any other assertion macro, such as `approx`'s
   `assert_relative_eq!`, every argument before the format string, which is the first argument
   after the first that is a lone string literal, so positional conditions and named arguments
   such as `epsilon = ..` or `max_relative = ..` count. The format string and its arguments
   do not: rewording, adding or dropping a message needs no label, and changing a condition or
   a named argument does. Arguments are split at the commas outside groups and outside generic
   arguments, such as those of `f::<A, B>()`; a `<` opens generic arguments at an argument's
   start, after a punctuation mark but `?` and a shift's first `<`, anywhere after an `as` in
   the argument, and inside generic arguments, so `x <= tol` compares.
   Where the check takes a comparing `<` for an opener, the message only stays part of the
   match, which fails towards the label.
3. **Only under the same conditions or fewer.** An assertion counts as kept only in a head test
   whose conditions are among those of the base test that held it: the predicates of the gates
   that stand around it on every route of module declarations and on the test itself, its
   `ignore` and `should_panic` attributes, and whether its body names a way to catch a panic.
   A `should_panic` of the head counts among the base test's if the base test has one under the
   same predicate whose `expected` the head's does not weaken, by ADR-20261202-2046's rule: an
   `expected` added or grown to a string that contains the old one keeps the test's
   assertions, as that ADR's point 2 has it, and a shorter or removed one does not.
   Without this, point 4 below would let an assertion move into a new test that is gated,
   ignored or `should_panic` and stop running, which is a deletion. A test that loses a
   condition keeps its assertions, so removing a skip stays free, as ADR-20261202-1021 has it.
   This is stricter than the request's words and follows its intent: a real deletion still
   fails.
4. **A gate on a new test is allowed.** A test that the base does not have, by its identity
   (file, module path and name), may carry a `cfg` or `cfg_attr` predicate on its own attributes,
   such as `#[cfg(target_os = "linux")]` or the `feature = "slow"` of
   `#[cfg_attr(feature = "slow", ignore)]`, without the label. This amends ADR-20261205-1811,
   point 3, and narrows ADR-20261202-1021, point 4, for new tests only.
5. **Everything else stays.** A test of the base that the head lacks, removed or renamed, still
   needs the label, so a renamed test carrying a new gate still fails; a gate gained by a test of
   the base, a gate inside a new test's body (a gated statement or a `cfg!`), the gates of a new
   module around a new test, a file gate over a new test in a file outside a Cargo `tests/`
   directory that held no test (ADR-20261206-1321), and a new test's Miri skip (ADR-20261205-1811)
   all still need it. No rule lets an agent add the label itself: the trust rule of
   ADR-0033, point 7, is unchanged.

## Enforcement

`xtask/src/test_integrity/model.rs`: `assertions` keeps each test's assertions normalised
(`conditions_of`, `argument_parts`, `normalised`, `float_text`), each with the float literals
of its condition arguments (`Assertion`), and `Test::own_gates` keeps the gates of a test's
own attributes. `xtask/src/test_integrity/compare.rs`: `removed_assertions` reports each
missing assertion by package (`package_of`) and conditions (`conditions`, `Runs::within`) and
returns the floats of the moved ones, which `kept_test` no longer looks for in the test they
left, and `compare` leaves out a new test's own gates. These tests in
`xtask::test_integrity::tests` pin it:

- `assertions_are_matched_by_content`: #975's move passes; a deleted, changed or
  duplicate-dropped assertion fails; one moved to another package or into a new ignored,
  `should_panic`, gated or panic-catching test fails.
- `gates_on_new_tests_pass`: #964's Linux-gated new test passes; a gate on a test of the base or
  on a renamed one, in a new test's body, around it, and a new test's Miri skip fail.
- `assertion_messages_are_not_matched`: a reworded, added or dropped message passes; a changed
  condition, `max_relative =` or generic argument fails.
- `moved_tolerance_assertions_pass`: `assert!(err() < 1e-12, ..)` moved to a kept or a new test
  passes; deleted, moved while another copy of `1e-12` in the test it left changes, or replaced
  in place by `1e-6` while a copy of the old one stands in another test, it fails.
- `should_panic_expected_changes_keep_assertions`: an `expected` added or lengthened keeps a
  `should_panic` test's assertions; a shortened or removed one fails.

The case `a new test gated by feature = "slow"` of `new_tests_may_carry_should_panic` now
passes without the label.

## Consequences

- Splitting a test, or moving its assertions to another test or file of the same package, needs
  no label, and neither does rewording an assertion's message. Changing a condition still does,
  even where the change is a rename forced by the code: in #975, the edited condition
  `violation.message.contains("correct the row's count")` and the removed
  `functions_with_indirection` field would still need the label.
- A tolerance assertion, such as `assert!(err < 1e-12, ..)`, may move with its float: the float
  check does not look for it in the test it left, unless that test gains an assertion.
- A kept `should_panic` test keeps its assertions when its `expected` is added or lengthened,
  as ADR-20261202-2046, point 2, allows.
- A kept test that swaps one assertion for another now fails, which the count missed.
- A new test may be gated on its own attributes, as #964's was.
- Known limits, written in the check's module doc: an assertion is matched by its tokens, not by
  what it checks or whether it runs, so it may move into a branch that never runs or after an
  early `return` of another test under the same conditions, and its test's other statements
  may change around it, as with the count before; the assertions of helpers that a test calls
  are not matched. The match is greedy: copies of one assertion that move between tests under
  different conditions may be reported though a match exists, which fails towards the label.
- ADR-20261202-2046's remark that removing an assertion is "still seen by point 7's assertion
  count" now reads as this content match; its text is unchanged.
- The finding names the missing assertion and the test of the base that held it, so the
  maintainer sees what would be lost.

## Alternatives considered

- **Keep the count per test.** It fails every split of a test and misses a swap.
- **Match per test, by content.** A moved assertion would still fail, which is what #975 hit.
- **Match across the whole workspace.** An assertion moved to another crate tests other code;
  the request names the same crate.
- **Match the message too.** The request's first wording, macro name and all its arguments, made
  every reworded message wait for a code owner: two of the last 30 merges before this ADR, #990
  and #963, would have for a message alone. The code owner ruled it out.
- **Match regardless of the conditions.** Combined with point 4, an assertion could move into a
  new gated or ignored test and stop running unseen.
- **Exempt every gate around a new test.** A gated module or a gated statement can hold kept
  code or assertions moved in; the request names a gate on the new test.

## Evidence

- PR #975 (merged as de059aac): the check before this ADR reported
  `indirection_exceptions_are_narrow` with 4 assertion macros, 6 in the base. With this ADR it
  reports only the two changed assertions.
- PR #964 (merged as b8729216): the check before this ADR reported only the gate
  `target_os = "linux"` of its new test. With this ADR it reports nothing.
- The maintainer's request and ruling, relayed by the Chief of Staff on 2026-12-17.
