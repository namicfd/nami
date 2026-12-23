# ADR-20261206-1739: `ratchet (head)` has 30 minutes in a merge group

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-0022 (point 5, the merge queue: the head job's time in a merge group);
  ADR-20261204-1926 (point 13: the same); ADR-20261203-0937 (point 8: how the ratchet's budget fits
  the merge queue's timeout); ADR-20261204-0829 (Consequences: the merge-group timeouts);
  ADR-20261204-2002 (Enforcement: the head job's time in a merge group)
- Summary: In a merge group `ratchet (head)` has 30 minutes on GitHub's runners and 15 at home, and
  on a pull request still 15. The timeouts of the ratchet's three jobs, at most 42 minutes together,
  bound its chain there, within the merge queue's 60.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the merge queue's 60 minutes and its 2 groups
  at once, as the code owner ruled on #1044; point 1 and the Summary give the 15 minutes at home

## Context

ADR-0022, point 5, first gave the ratchet's jobs 15 minutes (`ratchet (head)`) and 10 (the judge)
in a merge group, against about 2 minutes each measured; `ratchet (pull request head)` has 2 more.
ADR-20261204-1926, point 13, kept the head job's 15 after its tools were cut to `cargo-dylint`.
ADR-20261203-0937, point 8, requires that budget to keep fitting a GitHub-hosted runner, and when
this was decided a merge group always ran there (ADR-20261204-0829).

On GitHub's 4-vCPU runner, `ratchet (head)` then took 3 to 15 minutes in a merge group, 10 to 13
commonly, as the maintainer's session measured. On 2026-12-06 it hit its 15 minutes while still
building, for two pull requests in a row, and each dropped from the queue: slow, not hung. On a
pull request, on the home runner, it takes 4 to 5 minutes.

The merge queue's timeout is 60 minutes (`check_response_timeout_minutes` in the live ruleset),
and it builds at most 2 merge groups at once (`max_entries_to_build`). The setup table once
gave 30 and 5, and several ADRs the 30; the code owner ruled on #1044 that the live values are
right.

## Decision

1. **In a merge group, `ratchet (head)` has 30 minutes** on GitHub's runners, and 15 at home,
   while `NAMI_BAZEL_RUNNER` is set (ADR-20261207-0230). On a pull request it keeps 15. The judge
   keeps 10 in a merge group and 60 on a pull request, and `ratchet (pull request head)` keeps 2.
2. **The ratchet jobs' timeouts bound the chain, and the chain fits the merge queue's 60
   minutes.** In a merge group the three jobs run one after another. Their timeouts, 2, 30 and 10,
   add to at most 42 minutes, which leaves 18 for runners to pick the jobs up. A merge group whose
   checks have not finished in 60 minutes leaves the queue (ADR-20261203-0937, Consequences).
3. **No check changes.** The ratchet runs the same steps and judges the same way; only the
   time the head job may take before GitHub cancels it changes.

## Enforcement

- Point 1: `timeout-minutes` of `ratchet-head` in `.github/workflows/guardrails.yml`. No test pins
  it.
- Point 2: the three jobs' `timeout-minutes` in that file and the ruleset's
  `check_response_timeout_minutes`, which `docs/operations/github-setup.md` gives in the merge
  queue's row. No check compares them; CODEOWNERS sends a change to either file to the code owner.
- Point 3: no mechanism; the diff that makes this ADR changes only the timeout, its comments
  and the documents that give it.

## Consequences

- A merge group whose head job takes 15 to 30 minutes on GitHub's runners merges instead of
  leaving the queue. A hung head job is ended by its own timeout, before the queue's, and holds
  the queue up to 15 minutes longer than before.
- A merge group that waits for a runner can hold the queue for up to 60 minutes. That is the cost
  for which ADR-20261204-0829, Alternatives, did not choose a longer timeout; the ruling on #1044
  keeps the live 60 minutes.

## Alternatives considered

- **Keep 15 and wait for the merge-group ratchets to move to the home runner.** Rejected: pull
  requests keep dropping from the queue meanwhile, and that move is a later step.
- **Shrink the judge's 10.** Rejected: the judge takes about 2 minutes, and a smaller cap buys
  nothing.
- **Set the ruleset's timeout to 30 minutes.** The code owner ruled it out on #1044.

## Evidence

- `ratchet (head)`'s times as the maintainer's supervisor session reported them, over runs it
  did not list: 3 to 15 minutes on GitHub's runners in a merge group, 10 to 13 commonly
  (`bazel/README.md` gives 586 to 726 s for the merge-queue runs of 2026-12-03 and 12-04);
  4 to 5 minutes on the home runner on a pull request.
  The pull request head's "seconds" is that session's report as well.
- The code owner's comment on issue #1044, and the live ruleset `main`, read on 2026-12-22:
  `max_entries_to_build` 2, `check_response_timeout_minutes` 60.
- 2026-12-06: the merge group of #594 (run 47674909686) cancelled at 15 minutes while still
  building, and then that of #589, on the same timeout.
