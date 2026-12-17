# ADR-20261217-1057: A second local review covers only the change since the first, and two rounds are the cap

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2, "The order": the local review iterates at most two
  rounds, not until it has no blocking finding)
- Summary: The local `/review-pr <n>` reviews a PR in at most two rounds. The first is a full
  review. The second reviews only the change since the head of the first, plus the first's
  open threads. After that, a run reviews nothing new: it resolves the threads the head fixed,
  and asks the code owner to settle the rest, while the author marks the PR ready.

## Context

The local review (`.claude/skills/review-pr/SKILL.md`) is stateless: every run reviews the
whole PR again. AGENTS.md ("Done means", step 2) tells the author to iterate it until it has
no blocking finding. A re-review of the whole PR raises new points about text that did not
change, so local rounds loop the way the CI review's did before ADR-20261202-0631, which made
the CI review re-review only the change since its last verdict.

#950 (the plans of the outputs and the viewer) had ten full local rounds, whose blocking
counts went 6, 5, 3, 0, 1, 1, 2, 1, 1, 3: each fix rewrote some text, and the next full review
found a new edge. On 2026-12-17 the maintainer stopped that loop and asked to be pragmatic and
get it in, which the supervisor session took as: cap the full rounds and hand the rest to the
code owner. The same day the maintainer's red-tape review, relayed
by the supervisor session (item C2), asked for this for the local review: later local rounds
review only the new commits since the previous local review and its open threads, and every
PR gets at most two local rounds, after which open disagreements go to the code owner.

## Decision

1. **A local round** is a review that `/review-pr <n>` posts as `nami-agent[bot]` with a body
   that starts with `**Local review**`. The skill counts the PR's local rounds, and takes the
   head of the latest one, from the PR's reviews on GitHub (their `commit_id`). Reviews
   without that start, such as the replies on threads or the local reviews posted before this
   decision, do not count.
2. **Round 1 is a full review,** as before: the PR's diff against its merge base with `main`.
3. **Round 2 reviews the change since round 1.** Let P be the head of round 1, H the PR's
   head. When P is in the fetched history and an ancestor of H, the reviewers review
   `git diff P H`, plus round 1's open threads, and code elsewhere that the change breaks.
   After a merge of `main`, they judge only the lines that the PR's own diff
   (`git diff <merge base>...H`) also changes. When P is not an ancestor of H (a force-push or
   a rebase), round 2 is a full review. A run on the head of the latest round, for example to
   pick up a code owner's reply, is no round unless it is a `full` run (point 5): it judges
   only the open threads, as step 6 of the skill does, and posts nothing. After two rounds it
   also asks the code owner to settle the threads that stay open, as point 4 says.
4. **After two rounds, no reviewer runs.** A later run judges only the open threads of the
   bot's on H, as step 6 of the skill does: it resolves the ones H fixes or that are settled,
   posts nothing new, and when threads stay open it asks the code owner to review the PR
   (`gh pr edit <n> --add-reviewer`). The author then marks the PR ready; the open threads
   still block the merge until a fix or the code owner settles them.
5. **Full runs outside the iteration.** A run for a PR that the CI review gave no verdict on
   twice, or one the maintainer asks for as a second opinion, is `/review-pr <n> full`: a full
   review whatever the count, and a local round like the others.
6. **Nothing else changes.** Blocking findings still become threads that block the merge. The
   CI review, its scope (ADR-20261202-0631) and its approval are unchanged, and the first CI
   verdict is still a full review of the PR.

## Enforcement

- `.claude/skills/review-pr/SKILL.md`, its usage line, steps 2, 3, 5 and 6 and the new "Rounds"
  section: the count, the scope of each round and the cap. AGENTS.md, "Done means", step 2,
  says the cap, and its No-verdict item says `/review-pr <n> full`.
- No mechanism checks the scope or the count: they are in the skill's prompt, as the local
  review itself is (ADR-20261129-0635, Consequences: "The local review is not checked").
- The merge still needs the CI review's approval or the code owner's (`main`'s ruleset), and
  every open thread resolved.

## Consequences

- A PR spends at most two local rounds before it is marked ready, and the second costs a
  review of the fixes, not of the PR.
- A PR can reach the CI review with local threads still open. They block the merge until the
  code owner settles them, so the code owner sees disagreements that more local rounds would
  otherwise have argued over.
- **This narrows the local review, and loosens nothing that gates a merge.** Round 2 no
  longer rereads unchanged code (except after a force-push or a rebase), and no third round
  runs except a `full` run (point 5). The local review approves nothing. What it
  stops catching after round 2, or in code that round 2 does not reread, the CI review's
  first verdict still reads, as a full review.
- **Known gaps:** the count rests on the body's start, so a review that a session posts by
  hand with that start counts as a round. That costs a round, never a check.

## Alternatives considered

- **Keep full local re-reviews** until nothing blocks. The loops this decision removes.
- **A cap of three rounds.** The red-tape review asked for two, and the CI review's full first
  verdict follows anyway.
- **A helper in `cargo xtask review`** that computes the local scope, like `review scope` for
  the CI review. More machinery than two `gh` and `git` calls in the skill need.

## Evidence

- #950: ten full local rounds, blocking counts 6, 5, 3, 0, 1, 1, 2, 1, 1, 3, stopped by the
  maintainer on 2026-12-17.
- The red-tape review, item C2, relayed by the supervisor session on 2026-12-17.
- ADR-20261202-0631, Context: whole-PR re-reviews raised new points about unchanged text and
  looped (#138, #147).
