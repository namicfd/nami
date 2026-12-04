# ADR-20261204-2002: No mutation testing on pull requests

- Date: 2026-12-04
- Deciders: maintainer, recorded on PR #449
  (https://github.com/namicfd/nami/pull/449#discussion_r4806177484)
- Amends: ADR-0009 (the advisory `cargo mutants --in-diff` check on a pull request's changes),
  ADR-0022 (point 3, the Mutants row and the null mutant; point 4, what an additive diff rests
  on; point 5, the merge queue's carried evidence; Enforcement; Consequences, the jobs' time),
  ADR-20261203-2351 (point 4: with no per-PR mutation run left, the exclusion has nothing to
  apply to), ADR-20261204-1241 (CI no longer gives the observer a previous observation)
- Summary: No mutation testing runs on a pull request or in the merge queue: CI runs the
  ratchet with `--no-mutants`, a judge run with `--no-mutants` counts mutation testing as no
  part of the verdict rather than as missing evidence, and the advisory `mutants (diff)`
  workflow is gone. Every other check of the ratchet is unchanged. The nightly
  `mutants (full)` run reports missed mutants of the root workspace after merge; the lint
  library has none in CI. Interim, until the cargo-gamma ADR (#443) decides the per-PR
  question.

## Context

A rule-path pull request's `ratchet (head)` job ran `cargo mutants --in-diff` and the null
mutant on every push: up to 120 minutes, holding a 6-vCPU slot of the maintainer's home runner
(ADR-20261203-0937). Reusing outcomes between pushes (ADR-20261204-1241) only helps when the
inputs did not change. Every pull request also ran the advisory `mutants (diff)` workflow
(`mutants.yml`, ADR-0009) on up to 8 GitHub runners a push, leaving out the base's rule
paths (ADR-20261203-2351). The maintainer, on 2026-12-04,
about PR #356: "let's please kill 356 and wait until per-PR mutation checks were turned off.
this is crazy." Their standing position: "no mutation tests on every PR unless they get very
cheap".

Until now a judge run with `--no-mutants` recorded "mutation testing was skipped" as missing
evidence, which no approval settles. So the flag could not simply be passed on a pull request:
every rule-path PR would have stayed at no verdict.

## Decision

The maintainer's decision, recorded by the code owner on PR #449
(https://github.com/namicfd/nami/pull/449#discussion_r4806177484): per-PR mutation testing is
off, in the ratchet and in the advisory `mutants (diff)` job, and the nightly run is the
mutation check until the cargo-gamma switch (#443) decides the per-PR question.

1. **The ratchet's mutation testing is off on every pull request and merge group.**
   `ratchet (head)` in `guardrails.yml` always observes with `--no-mutants`, and the judge
   `ratchet`, in `guardrails.yml` and in `ratchet-review.yml`, always judges with it. No
   toggle, no shadow run: off.
2. **No missing evidence.** A judge run with `--no-mutants` skips the mutation and null-mutant
   steps and adds a note that mutation testing is off; it no longer records it as unproven.
   The verdict rests on the other checks, which are unchanged: the scope, the rule set, the
   observations, the tidy, workspace and lint corpora with end to end, the class and the review
   gate. A run without the flag, such as a local one, still runs and judges the mutants as
   ADR-0022 says.
3. **The additive route's proof** is that every case `main` writes down still holds and the
   rule tables only tighten; "mutation testing misses nothing" is no longer part of it.
4. **No advisory per-PR run either.** `mutants.yml`, whose only trigger was a pull request, is
   removed. Its exclusion of the ratchet's rule paths (ADR-20261203-2351) goes with it: no
   per-PR mutation run is left, in the ratchet or elsewhere, so its point 4 has nothing to
   apply to.
5. **Mutation evidence after merge.** The nightly `mutants (full)` run (ADR-20261202-1025,
   ADR-20261202-2031), unchanged, tests the root workspace, `xtask`'s rule code included, and
   reports a missed mutant after merge. It does not mutate the lint library (`lints/`, a
   workspace of its own), so the dylint lints get no mutation testing in CI.
6. **Interim.** The cargo-gamma ADR (#443) decides whether a capped per-PR run comes back on
   rule-path PRs, and is where the nightly can come to cover `lints/`. Until it does, this
   holds.

## Enforcement

- `.github/workflows/guardrails.yml` passes `--no-mutants` to `ratchet observe` and
  `ratchet judge`, and `.github/workflows/ratchet-review.yml` to `ratchet judge`. The search
  for the pull request's previous observation (ADR-20261204-1241), which only fed mutation
  runs, is gone, with the `actions: read` permission of `ratchet (pull request head)`, and the
  judge is no longer given the merge group's carried evidence (ADR-0022, point 5).
  `ratchet (head)` has 15 minutes, on a pull request as in a merge group.
- `xtask/src/ratchet/mutants.rs` (`mutation_step`) adds the note instead of an unproven item.
  `mutation_testing_off_is_no_missing_evidence` in `xtask/tests/ratchet.rs` shows that a
  rule-path change that yields no mutant, unproven with mutants on, passes as additive with
  them off, and that cargo-mutants did not run.
- `.github/workflows/mutants.yml` is deleted. `mutation_jobs_install_software_vulkan` in
  `xtask/tests/workflows.rs` finds every job of any workflow that runs `cargo mutants`
  directly, and expects exactly `post-merge.yml`'s `mutants-full`, so a new one is seen; a
  program that runs cargo-mutants itself, such as `cargo xtask ratchet`, is not read: review
  keeps the `--no-mutants` flag on its runs in the workflows.

## Consequences

- A rule-path PR's ratchet takes minutes instead of up to two hours, and holds the home runner
  that long; no pull request holds runners for mutation testing.
- **Known gaps, until #443 decides:**
  - a change whose tests do not pin its code merges; below `xtask/src/` and in the rest of the
    root workspace, the nightly reports its missed mutants after merge, as a red
    `mutants (full)` shard for someone to fix, and for a dylint lint nothing does;
  - a changed hunk without a mutant of its own is no longer unproven, since nothing places
    mutants on a PR;
  - the null mutant runs nowhere in CI, so a test that pins the source text of the file it
    tests (ADR-0022, point 3) through an existing helper is left to review (the class still
    refuses one that names `include_str!`, `file!`, `env!` or `fs`); the nightly's mutants of
    that file then look caught;
  - the merge queue no longer compares the queued rule-path diff with an observed one, which
    guarded the window of a push just before `ratchet (pull request head)` reads the head. The
    rest of the ratchet judges the group's own trees, and an edit's review gate needs an
    approval of the new head, which does not exist seconds after its push.
- The code for mutation runs, their reuse (`--prior`) and carried evidence (`--carried`) stays,
  for local runs and for #443, though CI no longer passes the last two. So does
  `cargo xtask ratchet rule-paths`, which no workflow runs now. The merge group's step that
  downloads the carried evidence still runs and decides nothing in the verdict:
  `cargo xtask queue failed` re-queues the pull request on the egress line it prints
  (ADR-20261202-0658), and a test pins that line. Issue #448 removes both, unless #443 brings
  carried evidence back.
- The `strict-rust` plan's task `miri`, whose first part would have made `mutants (diff)` a
  required check (ADR-0009), has no workflow left for that part; its plan owner decides
  what becomes of it.

## Alternatives considered

- **Keep mutation testing and count it as missing evidence when skipped.** That is the
  behaviour this replaces: every rule-path PR would get no verdict with the flag passed.
- **Keep `mutants.yml` on pull requests, with its exclusion amended.** It is still a per-PR
  mutation run on every push, which the maintainer's position rules out.
- **A capped per-PR run, or a shadow run beside the verdict.** That is #443's question, with
  cargo-gamma's cost in hand; the maintainer asked for it off now, without a toggle.
- **Remove the mutation code from the ratchet.** More change, and #443 may bring a capped run
  back.

## Evidence

- The maintainer's words of 2026-12-04, relayed by their supervisor session, quoted in Context,
  and the code owner's decision on PR #449, linked in Decision.
- ADR-0022, Consequences: "On a pull request, the head job has 120 minutes"; ADR-20261204-1241,
  Context: mutation testing was 640 s of 662 s of a local rule-path ratchet run on #375's diff.
