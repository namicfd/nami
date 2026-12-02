# ADR-20261202-1021: A test skipped under a `cfg` predicate counts as an added ignore

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (point 7, "adds `#[ignore]` or `#[should_panic]`")
- Summary: `#[cfg_attr(<predicate>, ignore)]` and `#[cfg_attr(<predicate>, should_panic)]` count
  as the bare attribute for the test-integrity check, whatever the predicate, Miri's included,
  and so do a `#[cfg]` gate other than `test` that a test gains and a `cfg!` added in its body:
  adding one needs the `changes-tests` label from a code owner, removing one never does. The
  `cfg_attr` form of `ignore` needs a reason.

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

`cfg_attr` is not the only way to skip a test under a predicate. `#[cfg(not(miri))]` on the
test, or on a module that holds it, removes it from Miri's build, and `if cfg!(miri) { return; }`
in its body makes it pass there without doing anything. A check that finds tests by name and
counts their assertions sees neither: the test is still in the source, with the same
assertions. A rule for `cfg_attr` alone would charge a label for the honest form and leave the
quieter ones free.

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
3. **A `cfg` gate that a test gains counts as an added ignore.** A test's gates are the
   predicates of the `#[cfg(...)]` attributes on the test itself, on every module that encloses
   it, and at the top of its file, except `test`, which every unit test's module has. A test
   gains a gate when one of its gates in the head is not among its gates in the base. For a test
   that is new in the PR, its gates in the base are those its enclosing modules had there, so a
   new test in an unchanged `#[cfg(test)] mod tests` gains nothing. A test also gains a gate
   when its body gains a `cfg!` macro. A gained gate needs the label, as point 1 does, in the
   same tests in which point 1 judges an attribute. Removing a gate never fails the check.
4. **The `cfg_attr` form of `ignore` needs a reason.** Tidy's `ignore-reason` reports an
   `ignore` without a reason inside a `cfg_attr`, at any depth, as it reports a bare one: the
   form to write is `#[cfg_attr(miri, ignore = "why Miri cannot run it")]`.

This ADR does not decide whether removing or changing `should_panic`'s `expected = "..."`
counts; that is #249.

## Enforcement

- Points 1 to 3: `cargo xtask test-integrity`, built by the strict-rust task `test-integrity`,
  with one acceptance test for each, each checking both directions (it fails without the label,
  and a code owner's label lifts it):
  - `added_cfg_attr_ignore_needs_the_label`: an added `#[cfg_attr(miri, ignore = "...")]`, and an
    added `should_panic` inside a nested `cfg_attr`;
  - `changed_ignore_predicate_needs_the_label`: `cfg_attr(miri, ignore)` becoming
    `cfg_attr(any(miri, test), ignore)`;
  - `added_cfg_gate_on_a_test_needs_the_label`: an added `#[cfg(not(miri))]` on a test and on its
    module, and an added `if cfg!(miri) { return; }` in its body; and, passing without the
    label, a new test in an unchanged `#[cfg(test)] mod tests` and a removed
    `#[cfg(not(miri))]`.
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
  cause, and a test can often be made smaller under Miri instead of skipped.
- **A skip under a predicate is visible, whatever the predicate.** The check need not
  understand predicates, so `cfg_attr(any(miri, test), ignore)` and `cfg_attr(all(), ignore)`,
  which skip a test in normal builds too, cannot pass as a Miri-only skip.
- **Moving tests between modules with different `cfg` gates needs the label.** That is rare,
  and renaming a test already does.
- **Skips that use no `cfg` stay outside this rule:** an early return on a runtime condition,
  for example. ADR-0033's other checks and review still see them.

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
