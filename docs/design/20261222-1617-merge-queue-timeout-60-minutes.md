# ADR-20261222-1617: The ratchet's chain fits the merge queue's 60 minutes

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261206-1739 (point 2: the merge queue's 30 minutes bound the ratchet's chain; and
  the same 30 minutes in its Summary, Context, Enforcement for point 2, Consequences and
  Alternatives); and, only to read the merge queue's 30 minutes as 60: ADR-0022 (point 5);
  ADR-20261203-0937 (point 8; Consequences); ADR-20261204-0829 (Context; Consequences);
  ADR-20261204-1907 (Context; Alternatives); ADR-20261204-1926 (point 13); ADR-20261205-0356
  (points 2 and 3); ADR-20261205-1214 (Consequences); ADR-20261207-0230 (Consequences)
- Summary: The merge queue times out after 60 minutes, not 30, so in a merge group the ratchet
  jobs' own timeouts, at most 42 minutes together, bound its chain within the queue's timeout.

## Context

ADR-20261206-1739, point 2, says that the merge queue's 30 minutes bound the ratchet's chain in
a merge group, because the three jobs' timeouts add to 42. The live ruleset has other values:
`check_response_timeout_minutes` is 60, and `max_entries_to_build` is 2 where the setup table
said 5. The code owner ruled on issue #1044:

> the live ruleset is right: `max_entries_to_build` 2 and `check_response_timeout_minutes` 60.
> The setup table and the comments listed above change to match, and the reasoning that rests on
> 30 minutes, including ADR-20261206-1739, is checked again. The ruleset does not change.

This ADR is the result of that check. The ruling settles the two values; what follows from them
for point 2 is decided here.

## Decision

1. **The ratchet jobs' timeouts bound the chain, and the chain fits the merge queue's 60
   minutes.** This replaces ADR-20261206-1739, point 2. In a merge group the jobs run one after
   another, with at most 2 minutes for `ratchet (pull request head)`, 30 for `ratchet (head)`
   (15 while `NAMI_BAZEL_RUNNER` is set, ADR-20261207-0230) and 10 for the judge, `ratchet`.
   They add to at most 42 minutes, which leaves 18 for runners to pick the jobs up. A merge
   group whose checks have not finished in 60 minutes leaves the queue.

ADR-20261206-1739's points 1 and 3 stand, and no job's timeout changes.

## Enforcement

- Point 1: the jobs' `timeout-minutes` in `.github/workflows/guardrails.yml` and the ruleset's
  `check_response_timeout_minutes`, which `docs/operations/github-setup.md` gives in the merge
  queue's row. No check compares them; CODEOWNERS sends a change to either file to the code
  owner.

## Consequences

- `ratchet (head)` may use its whole 30 minutes, not the 25 to 27 that point 2 left it. A hung
  one is ended by its own timeout, before the queue's, so ADR-20261206-1739's consequence that it
  holds the queue until the queue's timeout no longer holds.
- A merge group that waits for a runner can hold the queue for up to 60 minutes, not 30. This is
  the cost for which ADR-20261204-0829, Alternatives, did not choose a longer timeout; the ruling
  keeps the live 60 minutes.
- **Other ADRs quote the queue's 30 minutes as its setting.** Their rules stand, and the number
  to read there is 60, except where they record a past run:
  - ADR-0022, point 5, and ADR-20261204-1926, point 13: the ratchet's budget fits the queue;
  - ADR-20261203-0937, point 8 (the budget fits a GitHub-hosted runner) and Consequences;
  - ADR-20261204-0829, Context and Consequences, and ADR-20261204-1907, Context and
    Alternatives: a wait for a home slot can use up the queue's time;
  - ADR-20261205-0356, points 2 and 3, ADR-20261205-1214, Consequences, and ADR-20261207-0230,
    Consequences: a merge group's jobs at home finish within the queue's time or it leaves the
    queue.

## Alternatives considered

- **Set the ruleset back to 30 minutes.** The code owner ruled it out on #1044 (Context).
- **Only a note in the setup table that the ADR's value is older.** Rejected: an ADR on `main`
  is in force and changes only through a new ADR (ADR-20261129-1613, point 3).

## Evidence

- The code owner's comment on issue #1044, quoted in Context.
- The live ruleset `main`, read on 2026-12-22: `max_entries_to_build` 2,
  `check_response_timeout_minutes` 60.
- The `needs:` and `timeout-minutes` of `ratchet (pull request head)`, `ratchet (head)` and
  `ratchet` in `.github/workflows/guardrails.yml`.
