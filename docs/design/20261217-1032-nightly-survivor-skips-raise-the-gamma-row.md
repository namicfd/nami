# ADR-20261217-1032: Nightly survivor skips raise the gamma row

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261215-1734 (point 4: the scoped budget raise holds for every pull request that
  fixes nightly survivors, not only for #812 and the pull requests that fix the issues #817,
  #818 and #819)
- Summary: A pull request that fixes mutants that survived the nightly cargo-gamma run may raise a
  file's `gamma` row of `xtask/expect-budget.txt`, and the total, by exactly the reasoned
  cargo-gamma directives, such as `gamma::skip`, it adds to that file, each listed under Rule
  changes with its reason; that rise needs no ruling per pull request, and any other still
  needs the code owner's approval.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Amends and the Context say which raise point
  4 of ADR-20261215-1734 gave
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, the expect budget has a line of
  its own in CODEOWNERS (ADR-20261222-1353)
- Changed: 2026-12-25, #1310, ruled by the maintainer: point 3, any other rise needs the code
  owner's approval, which their approver may give (ADR-0033, point 7)
- Changed: 2027-01-02, #1413, ruled by the maintainer: the Summary, the Context,
  Enforcement, Consequences and an alternative, the base gate is gone (ADR-20261222-1448)

## Context

The nightly cargo-gamma shards fail on any mutant that survives (ADR-20261204-1926, point 7). Some
survivors are equivalent, and ADR-20261215-1734 (points 2 and 3) answers them with a reasoned
`gamma::skip`, which counts in the suppression budget (ADR-20261204-1926, point 10). Its point 4
lets #812 and the pull requests that fix the issues #817,
#818 and #819 raise the budget by exactly the skips they add. Every later survivor fix needs the
same raise, and so a code owner's confirmation on each pull request, though the
ruling is the same each time.

When this was decided, the job `base gate` ran `main`'s tidy on the pull request's tree with
`main`'s budget file, so it failed on any raise, also on one that point 4 allows. The code owner, or
the approver that acts for them, then had to read the log and tell an allowed raise from another.
ADR-20261222-1448, point 3, has since removed that job.

By the Chief of Staff's relay, the maintainer asked for this change on 2026-12-17 (red-tape item
B): let a survivor fix raise the `gamma` row by exactly its new reasoned skips, keep every other
raise red, and say so in an ADR. The request is relayed to the author and not recorded in the
tree. This decision holds only once a code owner confirms it, and the matching points of the
reviewers' instructions, in a comment on pull request #1001.

## Decision

1. **Every survivor fix may raise the `gamma` row.** A pull request that answers mutants that
   survived the nightly run may raise a file's `gamma` row of `xtask/expect-budget.txt`, and
   the total by the same amount, by exactly the reasoned cargo-gamma directives that it adds
   to that file under ADR-20261215-1734, points 2 and 3. It lists each one under Rule changes
   with its reason, as point 4 of that ADR asks. No ruling per pull request is needed.
2. **Only reasoned directives pay for a rise.** A directive without `reason = "..."` adds
   nothing to what the row may rise by, and `gamma-reason` fails it.
3. **No other rise.** A `gamma` row that rises by more or less than the reasoned directives
   its file gains, and any rise of another row, such as `unsafe_code` or a `clippy::` lint,
   still needs the code owner's approval (ADR-0006).

## Enforcement

- Points 1 to 3, the count: the pull request's own tidy holds the total and the rows equal to the
  tree's suppressions (`expect-budget`, `expect-listed`), and asks each cargo-gamma directive for a
  reason (`gamma-reason`). For a rise of another row, the code owner's approval of
  `xtask/expect-budget.txt` and the AI review (ADR-20261222-1448).
- The count against `main`: tidy's policy mode, `tidy --root <tree> --policy <base>`, which no
  workflow runs (ADR-0018, point 8). It accepts a file's `gamma`
  row beyond `main`'s row only if the rise equals the reasoned directives that the file holds beyond
  those of the same file on `main`, and the pull request's own budget file lists the file's `gamma`
  row at its new count (`workspace::accepted_gamma_rises` in `xtask/src/tidy/workspace.rs`). A file
  with no `gamma` row on `main`, or none at all, rises from none. A refused rise is reported with
  the reasoned directives the file gained. The total may rise by the sum of the accepted rises.
  Every other rise, and every rise of another kind, fails `expect-listed` and `expect-budget` there.
  Tests, in `xtask/src/tidy.rs`:
  `foreign_gate_accepts_a_gamma_rise_of_the_new_reasoned_directives` and
  `foreign_gate_counts_a_gamma_rise_from_no_row_and_per_file`.
- Point 1, what the pull request is: review. Tidy cannot tell a survivor fix from another pull
  request; the AI review checks that the skips
  answer survivors, are listed with their reasons, and keep live code's form
  (ADR-20261215-1734, points 2 and 3; `.claude/skills/review-pr/ci.md` and `SKILL.md`, and
  `.claude/agents/tigerstyle-reviewer.md`).
- The decision itself: a code owner's comment on pull request #1001 confirms it (Context).
- `xtask/expect-budget.txt` has a line of its own in CODEOWNERS, so GitHub still asks the code
  owner to approve the pull request; that approval no longer needs a ruling on the raise.

## Consequences

- A survivor fix with equivalent mutants merges on the usual approvals, with no
  per-pull-request decision by the maintainer.
- The budget grows by one place per equivalent mutant, each with its reason in the code and
  in the pull request.
- A pull request that is not a survivor fix and adds reasoned skips passes tidy too.
  Review is what holds it to point 1.
- The rise is counted per file as a net change: a pull request that removes a reasoned
  directive from a file and adds one elsewhere in it gains none there, and needs no rise.

## Alternatives considered

- **Keep a code owner's confirmation per pull request.** Rejected: the ruling is the same each
  time, and the wait is the cost the maintainer asked to remove.
- **Accept any `gamma` rise.** Rejected: the ruling is the same each time only for a rise by new
  reasoned directives that answer survivors. Any other rise still needs the code owner's approval
  (point 3).
- **Mark survivor fixes with a label that the check reads.** Rejected: one more thing to set
  and to trust, while the count in the tree already says what the rise may be.

## Evidence

- ADR-20261215-1734, point 4: the raises merged under it were each exactly their listed skips,
  98 to 102 in #812, 102 to 104 in #883 (for #818) and 104 to 106 in #894 (for #819).
- The maintainer's request of 2026-12-17, red-tape item B, as the Chief of Staff relayed it;
  not recorded in the tree, and to be confirmed by a code owner on pull request #1001.
