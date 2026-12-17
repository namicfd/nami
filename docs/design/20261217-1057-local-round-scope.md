# ADR-20261217-1057: A later local review covers only the change since the previous one

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2, "The order": the local review still iterates until it
  has no blocking finding, but each round after the first reviews only the change since the
  previous round)
- Summary: The local `/review-pr <n>` reviews a PR in full in its first round. Each later round
  reviews only the change since the head of the previous round, plus the open threads. There
  is no cap on the number of rounds.

## Context

The local review (`.claude/skills/review-pr/SKILL.md`) is stateless: every run reviews the
whole PR again. AGENTS.md ("Done means", step 2) tells the author to iterate it until it has
no blocking finding. A re-review of the whole PR raises new points about text that did not
change, so local rounds loop the way the CI review's did before ADR-20261202-0631, which made
the CI review re-review only the change since its last verdict.

#950 (the plans of the outputs and the viewer) had ten full local rounds, whose blocking
counts went 6, 5, 3, 0, 1, 1, 2, 1, 1, 3: each fix rewrote some text, and the next full review
found a new edge. On 2026-12-17 the maintainer stopped that loop. The same day the
maintainer's red-tape review, relayed by the supervisor session (item C2), asked that later
local rounds review only the new commits since the previous local review and its open
threads, and that every PR get at most two local rounds, after which open disagreements go
to the code owner.

The first version of this ADR, on #999, wrote down both. The maintainer then ruled on #999,
relayed by the supervisor session and posted on the PR by the code owner on 2026-12-17: keep
the delta-only later round, and drop the two-round cap and the step that sends the remaining
threads to the code owner. This ADR follows that ruling.

## Decision

1. **A local round** is a review that `/review-pr <n>` posts as `nami-agent[bot]` with a body
   that starts with `**Local review**`. The skill finds the PR's local rounds, and the head of
   the latest one, from the PR's reviews on GitHub (their `commit_id`). Reviews without that
   start, such as the replies on threads or the local reviews posted before this decision, do
   not count.
2. **Round 1 is a full review,** as before: the PR's diff against its merge base with `main`.
3. **Each later round reviews the change since the previous round.** Let P be the head of the
   latest round, H the PR's head. When P is in the fetched history and an ancestor of H, the
   reviewers review `git diff P H`, plus the bot's open threads, and code elsewhere that the
   change breaks. After a merge of `main` since P, they judge only the lines that the PR's own
   diff (`git diff <merge base>...H`) also changes. When P is not an ancestor of H (a
   force-push or a rebase), the round is a full review.
4. **A run on the head of the latest round is no round,** for example one that picks up a code
   owner's reply. Unless it is a `full` run (point 5), no reviewer runs: it judges only the
   open threads, as step 6 of the skill does, and posts nothing.
5. **Full runs outside the iteration.** A run for a PR that the CI review gave no verdict on
   twice, or one the maintainer asks for as a second opinion, is `/review-pr <n> full`: a full
   review whatever came before, and a local round like the others.
6. **Nothing else changes.** The author iterates until no blocking finding is left, as
   ADR-20261129-0635 says; there is no cap on the rounds. Blocking findings still become
   threads that block the merge. The CI review, its scope (ADR-20261202-0631) and its approval
   are unchanged, and the first CI verdict is still a full review of the PR.

## Enforcement

- `.claude/skills/review-pr/SKILL.md`, its usage line, steps 2, 3, 5 and 6 and the new "Rounds"
  section: how a round is found and the scope of each. AGENTS.md, "Done means", step 2, says
  that later rounds review only the change, and its No-verdict item says `/review-pr <n> full`.
- No mechanism checks the scope: it is in the skill's prompt, as the local review itself is
  (ADR-20261129-0635, Consequences: "The local review is not checked").
- The merge still needs the CI review's approval or the code owner's (`main`'s ruleset), and
  every open thread resolved.

## Consequences

- A round after the first costs a review of the fixes, not of the PR, and stops raising new
  points about text that did not change.
- **This narrows the local review, and loosens nothing that gates a merge.** A later round no
  longer rereads unchanged code (except after a force-push or a rebase). The local review
  approves nothing. What it stops catching in code that a later round does not reread, the CI
  review's first verdict still reads, as a full review.
- **Known gaps:** the scope rests on the body's start, so a review that a session posts by
  hand with that start counts as a round and moves P. That narrows the next round's diff,
  never a check that gates a merge.

## Alternatives considered

- **Keep full local re-reviews** until nothing blocks. The loops this decision removes.
- **A cap of two rounds, then the code owner settles the open threads.** The first version of
  this ADR; the maintainer dropped it on #999. Without the cap the author keeps iterating
  until the review is clean, and the code owner is not asked for threads an author can fix.
- **A helper in `cargo xtask review`** that computes the local scope, like `review scope` for
  the CI review. More machinery than two `gh` and `git` calls in the skill need.

## Evidence

- #950: ten full local rounds, blocking counts 6, 5, 3, 0, 1, 1, 2, 1, 1, 3, stopped by the
  maintainer on 2026-12-17.
- The red-tape review, item C2, relayed by the supervisor session on 2026-12-17.
- The maintainer's ruling on #999, 2026-12-17: keep the delta-only later round, drop the cap
  and the code-owner step.
- ADR-20261202-0631, Context: whole-PR re-reviews raised new points about unchanged text and
  looped (#138, #147).
