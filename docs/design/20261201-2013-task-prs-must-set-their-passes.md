# ADR-20261201-2013: A task's PR must set its own `passes`

- Date: 2026-12-01
- Deciders: maintainer
- Amends: ADR-20261129-1827 (point 1, "GitHub is asked for the PR's head only when the entry
  sets `passes`"; its Known gaps, "A task PR may leave its `passes` false")
- Summary: `check-pr` refuses a PR from `task/<id>` that leaves `passes` of `<id>` false while
  `<id>` is in the base's plans and does not pass there, in the PR's `gate` and in the merge
  queue alike. Issue branches (`task/issue-<n>`) and every other branch set no `passes` and
  pass as before.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Context stands on its own, without a
  deleted ADR

## Context

Under ADR-20261129-1827 (T1) a task's own PR sets its `passes`, and the merge's deletion of
`task/<id>` ends the claim. `check-pr` only warned when a PR from `task/<id>` left that task's
`passes` false, so that PRs opened before it, which set no `passes`, still merged. The known gap:
a task PR that forgets the flip merges, its branch is deleted, and the task shows as ready again,
so another session claims finished work (#139, found in #135's CI review).

The last such PR, #127, has merged, so the warning has no reason left.

## Decision

1. **A task's PR sets its own `passes`.** `check-pr` refuses a change that sets no `passes`
   when it comes from `task/<id>` in this repository and `<id>` is in the base's plans with
   `passes` false. The error names the task and `cargo xtask task test <id>`. It does not
   apply to:
   - an issue's branch, `task/issue-<n>` (ADR-0021): issues have no `passes`;
   - any branch that is not `task/<id>`, such as a plan change from `plan/<name>`, and a
     fork's branch of that name;
   - a task that is not in the base's plans, or that passes there already.
2. **The same in the merge queue.** Each entry is judged on its own squashed commit, as
   before. GitHub is now asked for every entry's head, not only for one that sets `passes`,
   because the queue branch names the PR and not its branch. An entry whose PR GitHub cannot
   name fails, as an entry that sets `passes` already did.

A task PR that has to stop unfinished releases the task (`cargo xtask task release <id>`),
which closes the PR, and records why in a PR from a `plan/<name>` branch; a task too big for
one PR is re-planned there too. The error says so.

## Enforcement

- `check-pr` in `ci`'s required `gate` (`xtask/src/task/passes.rs`, `left_unset`).
- Tests in `xtask/tests/task_passes.rs`: `check_pr_refuses_a_task_pr_that_leaves_its_passes_unset`
  (the PR event and the branch name, and every exception in point 1) and
  `check_pr_judges_each_queue_entry_on_its_own_commit` (point 2: a task's entry behind
  another task's flip is refused, an entry that sets no `passes` asks GitHub for its head, and
  one whose PR GitHub cannot name fails).

## Consequences

- A task is done exactly when its PR merges; a merged task PR can no longer leave its task
  ready again.
- Every merge-queue entry makes one GitHub API call for its PR's head, also one that sets no
  `passes`. If GitHub cannot answer, the entry fails: GitHub drops it from the queue,
  `nami-ci` files a queue-failure issue (ADR-0023), and a session queues the PR again by
  hand. Before, only an entry that set `passes` carried that risk.
- A task PR can no longer carry its own task's plan note when it gives up; the note goes in a
  separate PR from a `plan/<name>` branch.
- The known gap "A task PR may leave its `passes` false" of ADR-20261129-1827 is closed. A task
  that is not at the base, such as one that a later plan change adds under a name whose branch
  already exists, is still not covered; claims are made only for tasks on `main`, so this needs
  a hand-pushed branch.

## Alternatives considered

- **Keep the warning.** Rejected: an agent that misses one line in the gate's log leaves the
  task to be claimed again, and nothing else notices.
- **Check only the PR event, not the queue.** Rejected: the PR's `gate` runs on the base of
  its time, and the queue on the entry's own commit; judging both the same way keeps the
  queue the authority, as for flips.

## Evidence

- Issue #139, from the CI review of #135 (ADR-20261129-1827).
- #127, the last PR opened before ADR-20261129-1827, merged before this change.
