# ADR-20261207-0230: A merge group's ratchet jobs run at home behind `NAMI_BAZEL_RUNNER`

- Date: 2026-12-07
- Deciders: maintainer
- Amends: ADR-20261205-1214 (point 11.2: a merge group's ratchet jobs move home before the
  ratchet's Bazel form, still on cargo); ADR-20261206-1739 (point 1: the head job's 30 minutes
  in a merge group hold only on GitHub's runners); and, for `ratchet (head)` and `ratchet`
  only while `NAMI_BAZEL_RUNNER` is set, as ADR-20261205-1214 already decided for this move:
  ADR-20261204-0829 (point 1: in a merge group they ask for `ubuntu-latest` whatever the
  variable holds; point 3: no merge group's code runs at home through these jobs) and
  ADR-20261205-0356 (point 2: in a merge group the seven jobs behind `NAMI_CHECKS_RUNNER` still
  ask for `ubuntu-latest`; point 5: a merge group's code runs at home only through
  `gate (bazel)`)
- Summary: While `NAMI_BAZEL_RUNNER` is set, a merge group's `ratchet (head)` and `ratchet` run
  on the runner it names, with 15 and 10 minutes; while it is unset, they run on
  `ubuntu-latest`, with 30 and 10. They keep their cargo steps until the ratchet's Bazel form.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Consequences, the merge queue's 60 minutes

## Context

ADR-20261205-1214, point 5 (option A), decided that a merge group's `ratchet (head)` and
`ratchet` run at home on the host's cache while `NAMI_BAZEL_RUNNER` is set, and its point 11.2
moves them home in the same step as the ratchet's Bazel form. Meanwhile they run on GitHub's
4-vCPU runners, where `ratchet (head)` takes 3 to 15 minutes in a merge group, and two pull
requests dropped from the queue on its 15 minutes before ADR-20261206-1739 raised them to 30.
On the home runner, on a pull request, the same job takes 4 to 5 minutes. The runner side
reported on 2026-12-06 that the home pool now has 8 slots (the runbook,
`docs/operations/self-hosted-runners.md`, still says 6), which the Consequences of
ADR-20261205-1214 name as the lever if pull requests wait for the merge groups' ratchet jobs.

The maintainer asked on 2026-12-06, relayed by the supervisor session, for the move now, as
`gate (bazel)` made it for the gate (ADR-20261205-0356), with the runner side's three
requirements: the trust rule of ADR-20261205-1214, point 5, holds; 15 minutes at home, 30 only
on GitHub's runners; and one switch, `NAMI_BAZEL_RUNNER`, with no new toggle and no runs side
by side.

## Decision

1. **A merge group's ratchet jobs follow `NAMI_BAZEL_RUNNER`.** In a merge group,
   `ratchet (head)` and `ratchet` ask for the runner that `NAMI_BAZEL_RUNNER` names, as
   `gate (bazel)` does, and for `ubuntu-latest` while it is unset. A pull request keeps the
   rule of ADR-20261204-0829, point 1 (home behind `NAMI_CHECKS_RUNNER`, a fork's on
   `ubuntu-latest`). This takes point 11.2's move ahead of the ratchet's Bazel form: the jobs
   keep their cargo steps, on either runner, as a pull request's ratchet jobs already do at
   home. No job runs both ways, and deleting `NAMI_BAZEL_RUNNER` sends the next merge groups'
   ratchet jobs back to GitHub's runners, with the gate.
2. **Timeouts.** In a merge group, `ratchet (head)` has 15 minutes while `NAMI_BAZEL_RUNNER` is
   set and 30 while it is unset; ADR-20261206-1739's 30 minutes are for GitHub's runners, for
   which they were set. On a pull request it keeps 15. The judge keeps 10 in a merge group and
   60 on a pull request.
3. **The trust rule of ADR-20261205-1214, point 5, holds as written.** The home runner's
   virtual machine shares one mount with the host, the Bazel cache's read-only snapshot under a
   copy-on-write layer thrown away with the machine. The cargo ratchet does not use it: both
   jobs build into `RUNNER_TEMP`, and the setup action restores and saves nothing at home. So
   the ratchet jobs can at most read the host's cache through that throwaway layer, and nothing
   they build or write reaches another job. What leaves `ratchet (head)` is the
   `ratchet-observations` artifact, which the judge and `ratchet-review.yml` read as data with
   the base's code (ADR-0022), never as a cache. The judge builds and runs only the base, the
   group's parent commit. A fork's merge group runs its code at home as its `gate (bazel)`
   already does (ADR-20261205-0356, point 5; ADR-20261205-1214, point 5).

## Enforcement

- Point 1: the `runs-on:` of `ratchet-head` and `ratchet` in `.github/workflows/guardrails.yml`;
  `xtask/tests/workflow_runners.rs` pins it to the letter (`RATCHET_RUNS_ON`).
- Point 2: their `timeout-minutes:`; no test pins it, as for ADR-20261206-1739.
- Point 3: the home runner's mount (`docs/operations/self-hosted-runners.md`), the setup
  action's `runner.environment == 'github-hosted'` guards, and the jobs' steps; review of each
  change to them. CODEOWNERS on `.github/` makes each such change wait for the code owner.

## Consequences

- A merge group's ratchet jobs wait for home slots beside its `gate (bazel)`, as
  ADR-20261205-1214's Consequences describe: at most 2 slots per group at a time.
- A stuck pool now holds a merge group's ratchet as it holds its gate, until the queue's 60
  minutes run out; the fallback is the same, deleting `NAMI_BAZEL_RUNNER`.
- At home the head job builds without the GitHub build cache that the nightly canonical diffs
  save, and the measured 4 to 5 minutes are with that cold build.
- The ratchet jobs still run cargo while the switch is set, on a pull request as in a merge
  group. Their Bazel form stays the remaining part of ADR-20261205-1214, point 11.2; this move
  changes only where a merge group's ratchet runs, not which tool it uses.

## Alternatives considered

- **Wait for the ratchet's Bazel form, as point 11.2 ordered.** Rejected: the merge queue
  keeps paying 10 to 15 minutes per group meanwhile, and the move does not depend on it.
- **A variable of its own, or `NAMI_CHECKS_RUNNER`, for the merge groups' ratchet jobs.**
  Rejected: ADR-20261205-1214, point 1, allows one switch, and `NAMI_BAZEL_RUNNER` already
  sends a merge group's gate home; a second would let the gate and the ratchet split between
  the pool and GitHub.

## Evidence

- ADR-20261206-1739, Evidence: 3 to 15 minutes on GitHub's runners in a merge group, 4 to 5
  on the home runner on a pull request; #594's and #589's merge groups cancelled at 15
  minutes on 2026-12-06.
- The pool's 8 slots: the runner side's report of 2026-12-06, relayed by the supervisor
  session.
