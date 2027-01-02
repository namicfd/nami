# ADR-20261205-1920: A dispatch of post-merge can run without the mutants and canonical diffs

- Date: 2026-12-05
- Deciders: maintainer
- Summary: A dispatch of `post-merge.yml` with `only: determinism` runs the determinism matrix, its
  ARM job included, and Miri, without the nightly's mutants and canonical diffs; a dispatch of
  `only: all` (the default) runs what the schedule runs.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Amends and point 3 no longer name a deleted
  ADR
- Changed: 2026-12-31, #1344, ruled by the maintainer: title, Summary, Context,
  points 1 to 3, Enforcement, Consequences and Alternatives: the choice is `determinism`, for the
  determinism matrix with its ARM job, as the macOS gate is gone (ADR-20261231-1643)

## Context

`post-merge.yml` ran a macOS gate on every push to `main` and nightly, and on a
`workflow_dispatch`, which the maintainer starts (agents only re-run, as AGENTS.md's rule on
Actions write says). A dispatch also runs the nightly's other jobs, which run only on the schedule
or a dispatch: `ratchet (canonical diffs)` and the mutants (full) shards. On `main`, the shards'
matrix runs for hours on the home runners (ADR-20261202-2031). On another branch, the home runners
refuse it (ADR-20261203-0937, point 3), so it fails there, or runs on `ubuntu-latest` while
`NAMI_NIGHTLY_RUNNER` is unset.

CI phase 3, step 1 (#523, ADR-20261205-1214) moved the macOS gate to Bazel. The gate ran by itself
only on `main`'s pushes and the schedule, so testing a branch's change to it on macOS needed a
dispatch on that branch. Each such dispatch would also start the canonical diffs and a night's
mutants shards, on a branch, for nothing, and the shards would fail at home. Building step 1 took
five of them. The macOS gate is gone since; `determinism (aarch64)`, which compares the bits on
Linux ARM (ADR-20261231-1643), runs nightly and on a dispatch, so a branch needs one in the same
way.

## Decision

1. **A dispatch can choose to run without the mutants and the canonical diffs.**
   `post-merge.yml`'s dispatch has an input `only`, a choice of `all` or `determinism`, `all`
   by default. With `determinism`, the canonical diffs and the mutants (full) shards, and so the
   matrix that needs them, do not run. `determinism (aarch64)`, `determinism (x86-64)` and
   Miri run as on any dispatch.
2. **Nothing else changes.** The schedule and a push to `main` run what they ran, and a dispatch
   of `all`, or one that gives no `only`, runs every job a scheduled run runs. The nightly's
   checks keep their schedule; `only: determinism` affects only the dispatch that chose it.
3. **Who may dispatch is unchanged:** the maintainer. An agent that needs the ARM job on its
   branch asks for the dispatch and names its inputs.

## Enforcement

- Points 1 and 2: `xtask/tests/workflows.rs`,
  `a_determinism_dispatch_runs_no_mutants_or_canonical_diffs`, pins the input's choices and default,
  and the conditions of the canonical diffs and the mutants shards: the schedule, or a dispatch
  whose `only` is not `determinism`. It also pins the workflow's job list, so that a new job's
  condition is decided when it is added.
- Point 3: AGENTS.md's rule on Actions write (ADR-0023); no check, as before.

## Consequences

- Running the ARM job on a branch costs its runner, and those of `determinism (x86-64)` and Miri, as
  every run of the workflow does; no mutants and no canonical diffs run.
- A dispatch with `only: determinism` that was meant to repeat a dropped night does not repeat
  it; its run's jobs show the nightly's jobs skipped. A dispatch of `all` does.

## Alternatives considered

- **A separate workflow that runs only the job to test:** a second copy of the job, which has to
  be kept the same as the first. The input keeps one job.
- **No input:** every such dispatch on a branch also starts the canonical diffs and a
  night's mutants shards, for a branch that no mutants result is for, and the shards fail
  wherever the home runners refuse them.

## Evidence

- #523: dispatches 47538264525, 47542136267, 47548100421, 47550268861 and 47553343863, each
  with `only: macos-gate`, ran the macOS gate alone (the workflow had no Miri job then); their
  nightly jobs were skipped.
