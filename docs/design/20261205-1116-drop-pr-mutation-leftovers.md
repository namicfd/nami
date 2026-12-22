# ADR-20261205-1116: The ratchet and the merge queue drop the leftovers of per-PR mutation testing

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the Mutants row, the null mutant and what an approval settles;
  point 5, the merge queue's carried evidence; Enforcement), ADR-20261204-2002 (point 2, a run
  without `--no-mutants`; Enforcement; Consequences, the code that stays), ADR-0023 and
  ADR-0021 (point 6: the queue-failure job's token goes back to `issues: write` only), ADR-0009
  (an infrastructure failure in the merge queue is re-queued by hand)
- Summary: The ratchet has no mutation code: no mutation or null-mutant runs, no reuse of earlier
  runs, no carried evidence and no `rule-paths` subcommand; `--no-mutants` is accepted and does
  nothing while the workflows pass it. The merge group's step that downloaded the carried evidence
  is gone, with the `ratchet` job's `actions: read`, and so is the queue-failure job's automatic
  re-queue, whose `contents: write` a follow-up drops.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Summary, the Context and point 4 say
  themselves what the automatic re-queue was

## Context

ADR-20261204-2002 turned per-PR mutation testing off and kept its code "for local runs and for
#443". ADR-20261204-1926 (#443) then switched the nightly to cargo-gamma and kept per-PR
mutation testing off. So nothing in CI runs the ratchet's cargo-mutants code, its reuse of
earlier runs or its carried evidence, and no ADR plans to bring them back.

What still ran was the merge group's step "The pull request's mutation evidence": it downloaded
the PR's own observation, which the judge, run with `--no-mutants`, never reads. It stayed only
because `cargo xtask queue failed` re-queued a PR when that step printed that GitHub's egress
limit refused every download. The step was the only source of that line, and the only reason for
the re-queue's `contents: write`. Issues #448 and #465 ask for this dead code to go.
ADR-20261204-1959: less machinery, delete rather than disable.

## Decision

1. **The ratchet runs no mutation testing, and has no code for it.** The mutation and
   null-mutant runs, the reuse of an earlier observation's runs (`--prior`), the merge
   group's carried evidence (`--carried`) and `cargo xtask ratchet rule-paths` are removed.
   ADR-20261204-2002's verdict stands: mutation testing is no part of it. `--no-mutants` is
   accepted and does nothing, because CI runs the base's ratchet with the PR's workflows: a
   workflow that stopped passing it now would make the base's ratchet run its mutation step,
   which CI cannot run, since its setup installs no cargo-mutants. A follow-up, #479, drops it
   from the workflows and the command line once this ratchet is the base.
2. **ADR-0022's mutation parts are void.** Point 3's Mutants row and null mutant, the
   settleable "hunk without a mutant", the never-settled "merge group whose rule-path diff
   differs from the carried one" and the failed null-mutant run, and point 5's carried
   evidence no longer apply. The other checks of the ratchet are unchanged.
3. **No merge-group download.** `guardrails.yml`'s `ratchet` job no longer downloads the PR's
   own observation in a merge group, and no longer has `actions: read`.
4. **No automatic re-queue.** `cargo xtask queue failed` files every merge-queue failure
   (ADR-0021, point 6), and the job needs only `main`'s tip. The CI app's token in `queue.yml`
   goes back to `issues: write` alone, in two steps, because CI checks a PR with `main`'s tidy and
   `main`'s cases: here tidy's `workflow-key-job` also allows `queue failed` with `issues: write`
   alone, and its passing case uses it; then #479 narrows `queue.yml` and drops the wider set from
   the allow-list. A PR that the queue drops for an infrastructure failure is put back by hand, at
   the same head: ADR-0009's automatic retry no longer covers the merge queue.

## Enforcement

- The code is gone: `xtask/src/ratchet/{mutants,reuse,carry,hunks}.rs` and
  `xtask/src/queue/requeue.rs`, with their tests. `ratchet::STEPS` lists no mutation,
  null-run or carry step, and the fault-injection test runs over the steps that are left.
- `xtask/src/ratchet/cli.rs` accepts `--no-mutants` and tests it as a flag that changes
  nothing; `--carried`, `--prior` and `rule-paths` are unknown arguments.
- Tidy's `workflow-key-job` allows `queue failed` with `{"issues":"write"}`, and its passing
  case in `xtask/fixtures/tidy/workflow-key-job.passes.fixture` uses it.

## Consequences

- Less to read and maintain: about 4,300 lines of ratchet and queue code, tests and docs.
- A merge-queue ejection for an infrastructure failure is filed as an issue, as any other, and
  a human or agent re-queues the PR. The download that the egress limit refused in #178 is
  gone.
- Should per-PR mutation testing come back, it is built anew on cargo-gamma, under its own
  ADR.
- Until #479 lands, the workflows still pass `--no-mutants`, which does nothing, and the CI
  app's token in `queue.yml` still holds `contents: write`, which no command uses.

## Alternatives considered

- **Keep the code for a later per-PR run.** ADR-20261204-1926 kept per-PR runs off, and a
  later one would use cargo-gamma, not this cargo-mutants code.
- **Keep the merge-group step for the re-queue.** It downloads an artifact that nothing reads
  only to detect a failure of that download.
- **Drop `--no-mutants` now.** Without it the base's ratchet runs its mutation step, which
  CI cannot run (no cargo-mutants is installed), so no rule PR would get a verdict until this
  merges.

## Evidence

- ADR-20261204-2002, Consequences: "Issue #448 removes both, unless #443 brings carried
  evidence back"; ADR-20261204-1926, point 2: no mutation tests on pull requests stays the
  rule.
- Issues #448 and #465.
