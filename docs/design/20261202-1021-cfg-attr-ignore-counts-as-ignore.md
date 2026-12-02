# ADR-20261202-1021: A test skipped under a `cfg` predicate counts as an added ignore

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (point 7, "adds `#[ignore]` or `#[should_panic]`")
- Summary: `#[cfg_attr(<predicate>, ignore)]` and `#[cfg_attr(<predicate>, should_panic)]` count
  as the bare attribute for the test-integrity check, whatever the predicate, Miri's included,
  and so does any other skip under a `cfg` predicate that test code gains: each needs the
  `changes-tests` label from a code owner and a reason, and removing one never does. When in
  doubt, it counts. A predicate naming `miri` is forbidden outside test code. The forms the
  check matches are listed in the strict-rust plan, and only a policy ADR narrows them.

## Context

ADR-0033, point 7, fails a PR that adds `#[ignore]` or `#[should_panic]` to a test, unless a
code owner added the `changes-tests` label. The strict-rust task `test-integrity` builds that
check. The task `miri` after it runs the tests of `base`, `kernels` and `alloc-guard` under Miri,
and skips the tests that Miri cannot run (time limits, I/O) with `#[cfg_attr(miri, ignore)]`.

Neither the ADR nor the plan says whether that form counts as an added ignore (#242). Tidy's
`ignore-reason` matches only a bare `ignore` path, so it does not see the form either. The Miri
job runs after merge only. Without a decision, a PR could add `#[cfg_attr(miri, ignore)]` to a
test of `alloc-guard`, the crate with the repository's only `unsafe` (ADR-0014), and pass every
PR check. That test would then never run under Miri, the one tool that checks the `unsafe`.

That is the cheat point 7 exists for. A Miri failure after merge becomes an issue, and the
session that takes it can make the failure go away by skipping the test instead of fixing the
code. The test still runs in every normal build, but what Miri adds, the check of undefined
behaviour, is gone, and nothing in the PR says so.

`cfg_attr` is not the only way to skip a test under a predicate, and the other ways are many:
`#[cfg(not(miri))]` on the test or on its module; `#[cfg(miri)] return;` or
`if cfg!(miri) { return; }` in its body; `#[cfg(not(miri))]` on one assertion;
`#[cfg_attr(not(miri), test)]`, which makes the function a test only outside Miri;
`#[cfg_attr(miri, cfg(any()))]`, which removes it under Miri; a new test in a module that is
already gated; or a helper `fn under_miri() -> bool { cfg!(miri) }` that the test calls. A
check that finds tests by name and counts their assertions sees none of them: the test is still
in the source, with the same assertions. A rule for `cfg_attr(_, ignore)` alone would charge a
label for the honest form and leave the quieter ones free, and a rule that lists forms one by
one misses the next one.

## Decision

1. **The `cfg_attr` form counts as the bare form.** For ADR-0033, point 7, an `ignore` or
   `should_panic` inside `#[cfg_attr(<predicate>, ...)]` is an `#[ignore]` or `#[should_panic]`,
   whatever the predicate, and also inside a nested `cfg_attr` or next to other attributes in
   the same one. Adding one to a test fails the check unless a code owner added the
   `changes-tests` label, as for the bare form. The check judges the `cfg_attr` form in exactly
   the tests in which it judges the bare form.
2. **A changed predicate is an added attribute.** The check compares each test's `ignore` and
   `should_panic` attributes with their predicates, the bare form being the one without a
   predicate. An attribute whose predicate is not on the same test in the base counts as added,
   so turning `cfg_attr(miri, ignore)` into `cfg_attr(any(miri, test), ignore)`, or into a bare
   `#[ignore]`, needs the label. A changed reason, the string of `ignore = "..."`, alone does
   not. Removing an attribute never fails the check.
3. **Any skip under a `cfg` predicate that test code gains counts as an added ignore.** It
   needs the label, as point 1 does, whatever its form: a `cfg` or `cfg_attr` on a test, on a
   module or file that holds tests, on a statement or an expression in a test; a `cfg!` in a
   test, also inside a macro invocation; or a new test in a module that is already gated. The
   bare predicate `test`, which every unit test module has, does not count. Removing a skip
   never fails the check.
4. **When in doubt, it counts.** A change that the check cannot tell apart from a gained skip
   counts as one, and the label lifts it: a gate moved from one test, statement or assertion to
   another, a predicate written in a form the check does not parse, or one inside a macro it
   cannot read. The check errs towards asking a human, never towards passing.
5. **Every skip states its reason.** The `cfg_attr` form carries it as
   `ignore = "why Miri cannot run it"`, and tidy's `ignore-reason` reports one without, at any
   depth, as it reports a bare `#[ignore]`. For any other form, the PR that asks for the label
   names each skip and its reason.
6. **Only test code asks whether it runs under Miri.** A predicate that names `miri`, in a
   `cfg`, a `cfg_attr` or a `cfg!`, in any form, is forbidden outside test code, in the whole
   tree and not only in a PR's diff. So no helper or constant can hide a Miri skip from the test
   that calls it. If code outside the tests ever needs one, that is a change to this rule,
   through the code owner.

The forms the check matches, and how it tells a gained skip from an unchanged one, are listed in
the `test-integrity` section of `docs/exec-plans/active/strict-rust/plan.md`, and that task pins
them down with fixtures. A form found later is added there without a new ADR, as long as the
change only makes the check count more. Narrowing the forms, by dropping one or by counting
less, needs a policy ADR, whatever file lists them.

This ADR does not decide whether removing or changing `should_panic`'s `expected = "..."`
counts; that is #249.

## Enforcement

- Points 1 to 4 and 6: `cargo xtask test-integrity`, built by the strict-rust task
  `test-integrity`. Its acceptance tests `added_cfg_attr_ignore_needs_the_label`,
  `changed_ignore_predicate_needs_the_label`, `gained_cfg_predicate_needs_the_label` and
  `undecidable_change_counts_as_gained` cover the forms that the plan lists, each failing
  without the label and passing with a code owner's; `miri_predicate_outside_test_code_fails`
  covers point 6, which no label lifts.
- Point 5: tidy rule `ignore-reason` for the `cfg_attr` form, extended by the task
  `bans-and-file-rules`, with the acceptance test `ignore_reason_rule_fires_in_cfg_attr`. That
  task owns `xtask/src/tidy/rust_source.rs`, where the rule lives; `test-integrity` cannot,
  because it runs beside `literal-and-cfg-forms`, which owns the same file. For the other forms,
  review checks the reasons in the PR.

Two known gaps, both closed by planned tasks. Until `test-integrity` merges, nothing enforces
point 7 in any form; it comes before `miri`, the first task that adds a `cfg_attr(miri,
ignore)`. `miri` comes before `bans-and-file-rules`, so the reasons on its skips are checked by
review until then, and `bans-and-file-rules` fixes any that tidy then reports.

## Consequences

- **The `miri` task needs the label once.** That task already waits for the code owner, since
  it adds CI checks. Its first batch of Miri skips makes the label one more click on a PR they
  review anyway.
- **Every later Miri skip waits for a human.** A new test that Miri cannot run, or a test that
  a later change makes too slow for Miri, needs the label. The cost depends on how many tests
  Miri cannot run in three small crates, two of them `no_std`; time limits are the likely
  cause. Making a test smaller under Miri, with `cfg!(miri)` choosing a smaller size, adds a
  predicate to test code and needs the label too.
- **A skip under a predicate in test code is visible, whatever the predicate.** The check need
  not understand predicates, only compare them, so `cfg_attr(any(miri, test), ignore)` and
  `cfg_attr(all(), ignore)`, which skip a test in normal builds too, cannot pass as a Miri-only
  skip.
- **Some harmless changes need the label too.** Point 4 counts what the check cannot tell
  apart: moving or renaming code that holds a gate, for example. That is rare, and renaming a
  test already does.
- **The forms live in the plan, not here.** The ADR states the principle; the list of forms can
  grow with the check's fixtures without a policy change, but never narrow without one.
- **No Miri helper outside the tests.** Point 6 forbids it outright, so a test cannot reach a
  Miri skip through a call. The crates have no such code today.
- **What stays outside this rule,** seen only by review:
  - a skip that uses no `cfg`, such as an early return on a runtime condition;
  - a helper outside test code that skips under a predicate not naming `miri`, such as
    `cfg!(debug_assertions)`. It is not specific to Miri: it skips the test in a normal build
    too, where it shows.

## Alternatives considered

- **(b) Exempt the Miri form, because it skips only under Miri.** The test still runs in every
  normal build, so its assertions keep their meaning there. Rejected: under Miri the test exists
  to find undefined behaviour in `unsafe` code, and skipping it removes exactly that, with no
  human told. It would also need the check to decide which predicates are "only Miri": a rule
  that matches the literal `miri` misses `any(miri, test)`, and a rule that evaluates predicates
  is more code to get wrong.
- **(c) Exempt only with a reason, checked by a rule.** A middle road: every Miri skip carries
  `ignore = "..."`, and a tidy rule requires it, so no label is needed. Rejected as the
  safeguard, because a reason is text that the agent who adds the skip also writes: it documents
  the skip but does not ask anyone. Point 5 keeps its good part, the required reason, on top of
  the label. If the label proves too costly for the Miri skips, this is the fallback, by a new
  policy ADR, ideally limited to crates without `unsafe`.
- **Cover `cfg_attr` only, not `#[cfg]` and `cfg!`.** The narrowest reading of #242. Rejected:
  the label would then cost the honest form and leave the quieter forms free, as Context says.
- **List every form in this ADR.** Tried in review of this ADR: each round found a form the
  list missed (a gate on a statement, a moved gate, a macro's other delimiters). The ADR states
  the principle and point 4 instead, and the forms go where the check and its fixtures are.

## Evidence

- #242, found in review of the strict-rust re-plan: the gap and the `alloc-guard` scenario.
- ADR-0033, Context: in ImpossibleBench (2025), most of the cheating by Claude models was editing
  tests, and making tests read-only stopped it without hurting legitimate work.
- `xtask/src/tidy/rust_source.rs`: `ignore-reason` matches only `node.path().is_ident("ignore")`
  on a bare path.
- The planned dylint lint `nami_cfg_test_in_body` (task `test-cheat-lints`) matches only
  `cfg!(test)` and `#[cfg(test)]` in functions that are not tests, so it does not see a
  `cfg!(miri)` in a test.
