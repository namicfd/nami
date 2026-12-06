# ADR-20261206-1739: `ratchet (head)` has 30 minutes in a merge group

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-0022 (point 5, the merge queue: the head job's 15 minutes in a merge group;
  Consequences: "In a merge group they have 15 and 10"); ADR-20261204-1926 (point 13: "the job
  keeps its 15 minutes"); ADR-20261203-0937 (point 8: how the ratchet's budget fits the merge queue's 30 minutes);
  ADR-20261204-0829 (Consequences: the merge-group timeouts "are unchanged");
  ADR-20261204-2002 (Enforcement: "`ratchet (head)` has 15 minutes, on a pull request as in a
  merge group")
- Summary: In a merge group `ratchet (head)` has 30 minutes, on a pull request still 15; the
  merge queue's 30 minutes, not the sum of the jobs' timeouts, bound the ratchet's chain there.

## Context

ADR-0022, point 5, gives the ratchet's jobs 15 minutes (`ratchet (head)`) and 10 (the judge) in
a merge group, against about 2 minutes each measured, which "fits ADR-0009's 30 with time for
runners to pick the jobs up"; `ratchet (pull request head)` has 2 more. ADR-20261204-1926,
point 13, kept the head job's 15 after its tools were cut to `cargo-dylint`. ADR-20261203-0937,
point 8, requires
that budget to keep fitting a GitHub-hosted runner, and a merge group always runs there
(ADR-20261204-0829).

On GitHub's 4-vCPU runner, `ratchet (head)` now takes 3 to 15 minutes in a merge group, 10 to
13 commonly, as the maintainer's session measured. On 2026-12-06 it hit its 15 minutes while
still building, for two pull requests in a row, and each dropped from the queue: slow, not
hung. On a pull request, on the home runner, it takes 4 to 5 minutes.

## Decision

1. **In a merge group, `ratchet (head)` has 30 minutes.** On a pull request it keeps 15. The
   judge keeps 10 in a merge group and 60 on a pull request, and `ratchet (pull request head)`
   keeps 2. This replaces the head job's 15 in ADR-0022, point 5 and Consequences, and in
   ADR-20261204-1926, point 13.
2. **The merge queue's 30 minutes bound the chain.** The three jobs run one after another, and
   their timeouts in a merge group now add to 42 minutes, more than the queue's 30. They no
   longer have to add up to it: the queue's own timeout is the limit, and a merge group whose
   checks have not finished in 30 minutes leaves the queue, as before (ADR-20261203-0937,
   Consequences). With the pull request head in seconds and the judge at about 2 minutes, the
   head job can use about 27 of them. When the group changes `lints/` or `xtask/src/dylint.rs`,
   the judge also installs `cargo-dylint` and `dylint-link` from source, which took 1 min 46 s
   on GitHub's runners (ADR-20261204-1926, point 13), so it takes about 4 and the head job
   gets about 25. This is how ADR-20261203-0937, point 8's "the ratchet's
   budget in the merge queue's 30 minutes" reads from now on; that point's rule, that the
   budget fits a GitHub-hosted runner, stands, and this decision is made for such a runner.
3. **No check changes.** The ratchet runs the same steps and judges the same way; only the
   time the head job may take before GitHub cancels it changes.

## Enforcement

- Point 1: `timeout-minutes` of `ratchet-head` in `.github/workflows/guardrails.yml`,
  `${{ github.event_name == 'merge_group' && 30 || 15 }}`. No test pins it.
- Point 2: GitHub's merge queue timeout, 30 minutes (`docs/operations/github-setup.md`, the
  merge queue's row). No check reads it.
- Point 3: no mechanism; the diff that makes this ADR changes only the timeout, its comments
  and the documents that give it.

## Consequences

- A merge group whose head job takes 15 to about 25 or 27 minutes now merges instead of leaving the
  queue. One that takes longer still leaves it, now at the queue's 30 minutes rather than the
  job's 15, so a hung job holds the queue up to 15 minutes longer than before.
- The per-job timeouts no longer show at a glance that the chain fits the queue; the queue's
  timeout does that.

## Alternatives considered

- **Keep 15 and wait for the merge-group ratchets to move to the home runner.** Rejected: pull
  requests keep dropping from the queue meanwhile, and that move is a later step.
- **Shrink the judge's 10 so the caps still add to 30.** Rejected: the judge takes about 2
  minutes, and a smaller cap buys nothing that the queue's timeout does not already give.

## Evidence

- `ratchet (head)`'s times as the maintainer's supervisor session reported them, over runs it
  did not list: 3 to 15 minutes on GitHub's runners in a merge group, 10 to 13 commonly
  (`bazel/README.md` gives 586 to 726 s for the merge-queue runs of 2026-12-03 and 12-04);
  4 to 5 minutes on the home runner on a pull request.
  The pull request head's "seconds" is that session's report as well.
- 2026-12-06: the merge group of #594 (run 47674909686) cancelled at 15 minutes while still
  building, and then that of #589, on the same timeout.
