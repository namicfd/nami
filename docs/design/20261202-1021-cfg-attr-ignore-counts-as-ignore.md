# ADR-20261202-1021: An `ignore` or `should_panic` inside `cfg_attr` counts as added

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (point 7, "adds `#[ignore]` or `#[should_panic]`")
- Summary: `#[cfg_attr(<predicate>, ignore)]` and `#[cfg_attr(<predicate>, should_panic)]` count
  as the bare attribute for the test-integrity check, whatever the predicate, Miri's included:
  adding one to a test needs the `changes-tests` label from a code owner. The `cfg_attr` form
  of `ignore` needs a reason, as the bare form does.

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
   `#[ignore]`, needs the label. A changed reason alone does not. Removing an attribute never
   fails the check.
3. **The `cfg_attr` form of `ignore` needs a reason.** Tidy's `ignore-reason` reports an
   `ignore` without a reason inside a `cfg_attr` as it reports a bare one: the form to write is
   `#[cfg_attr(miri, ignore = "why Miri cannot run it")]`.

## Enforcement

- Points 1 and 2: `cargo xtask test-integrity`, built by the strict-rust task `test-integrity`.
  Its acceptance test `added_cfg_attr_ignore_needs_the_label` checks both directions: an added
  `cfg_attr(miri, ignore = "...")` fails without the label, and a code owner's label lifts it.
- Point 3: tidy rule `ignore-reason`, extended by the task `bans-and-file-rules`, with the
  acceptance test `ignore_reason_rule_fires_in_cfg_attr`. That task owns
  `xtask/src/tidy/rust_source.rs`, where the rule lives; `test-integrity` cannot, because it
  runs beside `literal-and-cfg-forms`, which owns the same file.

Two known gaps, both closed by planned tasks. Until `test-integrity` merges, nothing enforces
point 7 in either form; it comes before `miri`, the first task that adds a `cfg_attr(miri,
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
- **A skip under any predicate is visible.** The check need not understand predicates, so
  `cfg_attr(any(miri, test), ignore)` and `cfg_attr(all(), ignore)`, which skip a test in normal
  builds too, cannot pass as a Miri-only skip.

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
  the skip but does not ask anyone. Point 3 keeps its good part, the required reason, on top of
  the label. If the label proves too costly for the Miri skips, this is the fallback, by a new
  policy ADR, ideally limited to crates without `unsafe`.

## Evidence

- #242, found in review of the strict-rust re-plan: the gap and the `alloc-guard` scenario.
- ADR-0033, Context: in ImpossibleBench (2025), most of the cheating by Claude models was editing
  tests, and making tests read-only stopped it without hurting legitimate work.
- `xtask/src/tidy/rust_source.rs`: `ignore-reason` matches only `node.path().is_ident("ignore")`
  on a bare path.
