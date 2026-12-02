# ADR-20261202-1239: A filed fix settles a thread even while someone works on it

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261129-1954 (point 3, its last condition; point 4, which issues `issues.md`
  describes; point 6, where the open issue stays)
- Summary: A filed issue settles a review thread about an allowed gap when it passes
  `trust::unworkable`: opened by `nami-agent[bot]` or a code owner, open, one kind label, no
  decision pending. A claim on it, or an open trusted PR that fixes it, does not stop it.

## Context

ADR-20261129-1954 point 3 settles a thread about an allowed gap when "`cargo xtask task ready`
would list the issue", and then names the check as `ready`'s own, `trust::unworkable`. When it
was written the two were the same. They are not any more: `ready` also leaves out an issue that
is claimed, that an open PR by `nami-agent[bot]` or a code owner fixes (#230,
`fixing_pull_hold`), or that ADR-0021 point 6 holds after a queue failure
(`queue_failure_hold`). `trust::unworkable` applies none of these.

So the CI review, which applies `trust::unworkable` only, settled a thread with a claimed issue,
and the local review, which asked that `ready` lists the issue, did not (#253). The maintainer
decided on 2026-12-02, through their supervisor session, for `trust::unworkable` only: an issue
that someone is already fixing is still a filed fix, and the maintainer still sees it.

## Decision

1. **The check is `trust::unworkable`, not `ready`.** In ADR-20261129-1954 point 3, read the
   last condition as: the issue passes `trust::unworkable` (opened by `nami-agent[bot]` or a
   code owner, open, with exactly one kind label, and no decision pending, from the label's
   history too), and its title names the gap. A claim on the issue, an open trusted PR that
   fixes it, and a queue-failure hold do not stop it from settling the thread.
2. **`issues.md` describes the issues that pass `trust::unworkable`.** In point 4, read "an issue
   that `ready` would list" as that, and "`ready`'s reason" as `trust::unworkable`'s reason.
3. **The open issue stays where the maintainer sees it.** In point 6, read "stays in
   `cargo xtask task ready`" as: stays open on GitHub, named in the PR's `## Follow-up issues`.
   While it is claimed or held, `ready` does not list it.
4. **Both reviews apply the same check.** The local review (`.claude/skills/review-pr/SKILL.md`)
   and the CI review (`.claude/skills/review-pr/ci.md`) say the same.

## Enforcement

- `cargo xtask review context` (`xtask/src/review.rs`, `follow_up`) describes an issue when
  `issue::trust::unworkable` passes, and reads no claim or pull request; its test is
  `only_trusted_follow_up_issues_reach_the_model`.
- Point 4: the text of `SKILL.md` and `ci.md`, the model's judgement. No check compares them.

## Consequences

- A thread settles by an issue that another session is already fixing. The PR that names it
  does not wait for that fix.
- The local reviewer checks `trust::unworkable`'s conditions by hand with `cargo xtask issue
  show`, since no command prints that check alone.

## Alternatives considered

- **`ready`'s full check** (reading (b) of #253): an issue that someone is fixing would no longer
  settle a thread, so the PR would wait for, or work around, a fix that is already under way.
  Rejected by the maintainer.

## Evidence

- #253: the two readings, found in the CI review of #252.
- #230: `ready` leaves out an issue that is claimed or that an open trusted PR fixes.
