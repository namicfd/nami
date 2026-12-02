# ADR-20261202-1239: A filed fix settles a thread even while someone works on it

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261129-1954 (point 3, its last condition; point 4, which issues `issues.md`
  describes; point 6 and the Consequences, where the open issue stays)
- Summary: A filed issue settles a review thread about an allowed gap when it is opened by
  `nami-agent[bot]` or a code owner and passes `trust::unworkable`: open, one kind label, no
  decision pending. A claim on it, or an open trusted PR that fixes it, does not stop it.

## Context

ADR-20261129-1954 point 3 settles a thread about an allowed gap when "`cargo xtask task ready`
would list the issue", and then names the check as `ready`'s own, `trust::unworkable`. Those
were never quite the same. `ready` already left out an issue that is claimed or that ADR-0021
point 6 holds after a queue failure (`queue_failure_hold`), and lists nothing while the
repository has no `needs-decision` label. #230 added an issue that an open PR by
`nami-agent[bot]` or a code owner fixes (`fixing_pull_hold`). `trust::unworkable` applies none
of these.

So the CI review, which applies `trust::unworkable` only, settled a thread with a claimed issue,
and the local review, which asked that `ready` lists the issue, did not (#253). The maintainer
decided on 2026-12-02, through their supervisor session, for `trust::unworkable` only: an issue
that someone is already fixing is still a filed fix, and the maintainer still sees it.

## Decision

1. **The check is `trust::unworkable`, not `ready`.** In ADR-20261129-1954 point 3, read the
   last condition as: the issue is opened by `nami-agent[bot]` or a code owner, passes
   `trust::unworkable` (open, exactly one kind label, and no decision pending, from the label's
   history too), and its title names the gap. None of `ready`'s other refusals stops it from
   settling the thread: a claim, an open trusted PR that fixes it, a queue-failure hold, or a
   repository without the `needs-decision` label.
2. **`issues.md` describes the issues that pass that check.** In point 4, read "an issue that
   `ready` would list" as that, and "`ready`'s reason" as `trust::unworkable`'s reason.
3. **The open issue stays where the maintainer sees it.** Read point 6's "stays in
   `cargo xtask task ready`", and the Consequences' "its gap stays in `ready`", as: stays open
   on GitHub, named in the PR's `## Follow-up issues`. While it is held, `ready` does not list
   it.
4. **Both reviews apply the same check.** `cargo xtask issue show` prints `trust::unworkable`'s
   verdict as a `workable:` line, so the local review (`.claude/skills/review-pr/SKILL.md`)
   reads the same verdict that the CI review (`.claude/skills/review-pr/ci.md`) reads in
   `issues.md`.

## Enforcement

- `cargo xtask review context` (`xtask/src/review.rs`, `follow_up`) describes an issue by a
  trusted author when `issue::trust::unworkable` passes. It reads no claim and no pull request;
  no test pins that.
- `cargo xtask issue show` (`xtask/src/issue.rs`, `render`) prints the `workable:` line; its
  test is `show_prints_only_trusted_text`.
- Points 1 and 4 are the model's judgement, from `SKILL.md` and `ci.md`. No check compares
  them.

## Consequences

- A thread settles by an issue that another session is already fixing. The PR that names it
  does not wait for that fix.
- `workable: yes` in `issue show` does not mean `claim` will take the issue: any of
  `ready`'s other holds, listed in point 1, still stops a claim.

## Alternatives considered

- **`ready`'s full check** (reading (b) of #253): an issue that someone is fixing would no longer
  settle a thread, so the PR would wait for, or work around, a fix that is already under way.
  Rejected by the maintainer.
- **The local reviewer checks the conditions by hand.** `issue show` printed no label history,
  so a decision held by an uncounted removal of `needs-decision` looked settled: the local
  review would fail open where the CI review fails closed.

## Evidence

- #253: the two readings, found in the CI review of #252.
- #230: `ready` leaves out an issue that an open trusted PR fixes.
