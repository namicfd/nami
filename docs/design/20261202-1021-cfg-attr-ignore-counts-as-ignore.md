# ADR-20261202-1021: A test skipped under a `cfg` predicate counts as an added ignore

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (point 7, "adds `#[ignore]` or `#[should_panic]`")
- Summary: `#[cfg_attr(<predicate>, ignore)]` and `#[cfg_attr(<predicate>, should_panic)]` count
  as the bare attribute for the test-integrity check, whatever the predicate, Miri's included,
  and so does any `cfg` predicate other than `test` that an item of test code gains, and any
  gained predicate that names `miri` elsewhere: each needs the `changes-tests` label from a code
  owner, and removing one never does. The `cfg_attr` form of `ignore` needs a reason.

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
3. **A `cfg` predicate gained in test code counts as an added ignore.** Rather than list the
   forms, the check compares predicates:
   - *A test* is a function with `test` among its attributes, bare or inside a `cfg_attr` at
     any depth. *Test code* is every test, every module that encloses a test, every item in a
     module whose predicate names `test`, and every file under a `tests/` directory, with the
     attributes at the top of their files.
   - *A predicate* is the condition of a `#[cfg(...)]`, of a `#[cfg_attr(...)]` or of a
     `cfg!(...)`, also a `cfg` or `cfg_attr` nested inside a `cfg_attr`, wherever it stands: on
     an item, a module, a statement or an expression, and inside a macro invocation, read as
     tokens (the identifier `cfg` or `cfg_attr`, an optional `!`, then a parenthesised group).
     The bare predicate `test` is not counted, since every unit test module has it.
   - Each occurrence belongs to the innermost item that holds it: a test, a function, a
     constant, a module, or a file for the attributes at its top. Items are identified as the
     removed-test check identifies a test, by crate, module path and name. A predicate is gained
     when its item holds it more often in the head than in the base, an item new in the PR
     holding nothing in the base. A test also gains each predicate, other than `test`, that a
     module enclosing it holds in the head and did not hold for it in the base, so a new test in
     a module gated by `not(miri)` gains `not(miri)`, and a new test in an unchanged
     `#[cfg(test)] mod tests` gains nothing. Moving a gate from one test to another is a gain
     for the second.
   - Outside test code, a predicate that names `miri` and that its item gains is gained too, so
     that a helper or constant that reads `cfg!(miri)` cannot be added to skip a test from
     elsewhere. Nothing outside test code has a reason to ask whether it runs under Miri.

   A gained predicate needs the label, as point 1 does. Removing one never fails the check.
4. **The `cfg_attr` form of `ignore` needs a reason.** Tidy's `ignore-reason` reports an
   `ignore` without a reason inside a `cfg_attr`, at any depth, as it reports a bare one: the
   form to write is `#[cfg_attr(miri, ignore = "why Miri cannot run it")]`.

This ADR does not decide whether removing or changing `should_panic`'s `expected = "..."`
counts; that is #249.

## Enforcement

- Points 1 to 3: `cargo xtask test-integrity`, built by the strict-rust task `test-integrity`,
  with one acceptance test for each. Each checks that every failing case fails without the
  label and passes with a code owner's, and that every passing case passes without it:
  - `added_cfg_attr_ignore_needs_the_label`: fails for an added
    `#[cfg_attr(miri, ignore = "...")]` and an added `should_panic` inside a nested `cfg_attr`;
    passes for a changed reason and a removed `cfg_attr(miri, ignore)`;
  - `changed_ignore_predicate_needs_the_label`: fails for `cfg_attr(miri, ignore)` becoming
    `cfg_attr(any(miri, test), ignore)`, and becoming a bare `#[ignore]`;
  - `gained_cfg_predicate_needs_the_label`: fails for each form that Context lists, the helper
    included, for a `#[cfg(not(miri))]` moved from one test to another in the same file, and
    for a `cfg!(miri)` inside an assertion macro; passes for a new test in an unchanged
    `#[cfg(test)] mod tests` and a removed `#[cfg(not(miri))]`.
- Point 4: tidy rule `ignore-reason`, extended by the task `bans-and-file-rules`, with the
  acceptance test `ignore_reason_rule_fires_in_cfg_attr`, which covers a nested `cfg_attr`. That
  task owns `xtask/src/tidy/rust_source.rs`, where the rule lives; `test-integrity` cannot,
  because it runs beside `literal-and-cfg-forms`, which owns the same file.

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
- **Moving or renaming an item that holds a predicate needs the label,** since the item in the
  head is new. That is rare, and renaming a test already does.
- **What stays outside this rule,** seen only by review:
  - a skip that uses no `cfg`, such as an early return on a runtime condition;
  - a helper outside test code that skips under a predicate not naming `miri`, such as
    `cfg!(debug_assertions)`. It is not specific to Miri: it skips the test in some normal
    build too;
  - a test that starts calling a helper that already reads `cfg!(miri)`. Adding that helper
    needed the label, so a code owner saw it once;
  - a predicate that a macro defined elsewhere emits. ADR-0033, point 5, bans `macro_rules!`
    in the nami crates, so only tooling and the standard library's macros remain.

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
  the skip but does not ask anyone. Point 4 keeps its good part, the required reason, on top of
  the label. If the label proves too costly for the Miri skips, this is the fallback, by a new
  policy ADR, ideally limited to crates without `unsafe`.
- **Cover `cfg_attr` only, not `#[cfg]` and `cfg!`.** The narrowest reading of #242. Rejected:
  the label would then cost the honest form and leave the quieter forms free, as Context says.

## Evidence

- #242, found in review of the strict-rust re-plan: the gap and the `alloc-guard` scenario.
- ADR-0033, Context: in ImpossibleBench (2025), most of the cheating by Claude models was editing
  tests, and making tests read-only stopped it without hurting legitimate work.
- `xtask/src/tidy/rust_source.rs`: `ignore-reason` matches only `node.path().is_ident("ignore")`
  on a bare path.
- The planned dylint lint `nami_cfg_test_in_body` (task `test-cheat-lints`) matches only
  `cfg!(test)` and `#[cfg(test)]` in functions that are not tests, so it does not see a
  `cfg!(miri)` in a test.
