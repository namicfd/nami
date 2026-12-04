# ADR-20261204-0724: A fix round is one push to the ready PR, after a check of its text claims

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-20261129-1827 (point 9, "One CI review per round of fixes": the author no longer
  turns a ready PR back into a draft to push fixes), ADR-20261129-0635 (Decision 2, "The
  order": a check of the text claims comes before the PR is marked ready)
- Summary: Push each round of fixes to a ready PR as one push, and leave it ready: never turn
  it back into a draft to push fixes. Before you first mark a PR ready, and before each such
  push, run `/review-pr claims`: one subagent checks each claim that the round's changed text
  makes against the code, and you fix what it confirms wrong.

## Context

On 2026-11-29 the review-cost decision (#109) settled the order of reviews: a PR is a draft
while the local `/review-pr` iterates on it, and is marked ready for one paid CI review at the
end (ADR-20261129-0635, Decision 2). ADR-20261129-1827, point 9, then made each round of fixes
to a ready PR a draft toggle: turn it back into a draft, push everything, mark it ready again,
so that the CI review, which reviewed the whole PR on every push, ran once per round.

Two things have changed since:

- Since ADR-20261202-0631 the CI review covers only the change since its last verdict. A push
  to a ready PR costs one review of that delta.
- The toggle itself costs runs. Marking a PR ready fires `ready_for_review`, which starts `ci`,
  `mutants` and the other workflows that list that event again, on a head they have usually
  already tested when it was pushed as a draft.

The maintainer's supervisor session measured the cost on 101 merged PRs and relayed it on
2026-12-04 (Evidence):

- 316 ready events and 212 to-draft events in three days, which ran about 400 `ci` and
  `mutants` runs that tested nothing new, and added about 3 minutes to each review round;
- 214 "Not approved" verdicts, 2.1 per PR. PRs with a policy ADR average 3.4 rounds, the
  others 1.5. 88% of the reviewer app's threads are about whether text is accurate (doc
  comments, messages, the wording of ADRs), not about behaviour.

The maintainer accepted both changes below on 2026-12-04, relayed by the supervisor session
("let's continue as recommended").

## Decision

1. **A round of fixes is one push to the ready PR.** Once a PR has been marked ready, its
   author commits all of a round's fixes and pushes them once, while the PR stays ready. That
   push starts one `ci` run and, after it, one review of the delta. The author never turns a
   ready PR back into a draft to push fixes. The draft is for the PR's first iterations, with
   the local `/review-pr`, before it is first marked ready. These uses of the draft state
   stay: a parked PR goes back to draft (ADR-20261201-2148, point 4); and when a ready event
   started no `ci` run, or `review (select)` skipped the head (a re-run of that `review` run
   replays the skip), the PR may be turned back into a draft and marked ready again, to start
   `ci` and the review that follows it.
2. **A check of the text claims before each paid review.** Before the author first marks a PR
   ready, and before each push of a round of fixes to a ready PR, the author runs
   `/review-pr claims` (`.claude/skills/review-pr/SKILL.md`) on the round: on the whole PR the
   first time, and on the change since the head of the reviewer app's last verdict after that,
   which holds the delta that the CI review will read (after a merge of `main`, also `main`'s
   own changes, which the author tells the checker to leave out). One `tigerstyle-reviewer` subagent lists each
   claim that the changed text makes (ADRs and other documents, doc comments, comments,
   messages, the PR description) and checks it against the tree. The author verifies each claim
   it reports and fixes those that are wrong. It is a focused pass, not a second full review:
   it posts nothing, approves nothing and needs no fresh session, because its checker starts
   without the author's context.
3. **The workflows stay as they are.** A push to a ready PR fires `pull_request`'s
   `synchronize`, so `ci` runs, and `review.yml` runs after `ci` passes on that head. Each of
   the two workflows cancels its own older run for the same PR when a newer one starts, so a
   round pushed at once gets exactly one review. `ready_for_review` stays in `ci.yml`'s triggers for the first time a PR is marked
   ready, when the draft's head has had no review.

## Enforcement

- No mechanism checks either rule. They are steps in AGENTS.md ("Done means") and in the
  `review-pr` and `chief-of-staff` skills, which the supervisor's briefs copy.
- Point 3 rests on `ci.yml`'s `pull_request` triggers and on the `concurrency` groups of
  `ci.yml` and `review.yml`, which this ADR does not change.

## Consequences

- A round of fixes costs one `ci` run, one `mutants` run and one delta review, with no extra
  runs for a ready event on a head that was already tested.
- A round pushed in several pushes costs one review for each push whose `ci` passes before
  the next push lands. Rule 1 asks for one push for that reason.
- The claims check costs one subagent run on the subscription per round. It should catch most
  inaccurate text before the CI review does, so that a PR with a policy ADR needs fewer paid
  rounds.
- Nothing here loosens a safeguard. As under the toggle, the newest head of a ready PR is
  reviewed once its `ci` passes, and a head that a later push replaces before then is
  cancelled and not reviewed; the delta of the newest head covers every change since the last
  verdict, so nothing in between goes unreviewed. The reviewer app's approval still means what
  ADR-20261202-0631 says.
- **Known gaps:**
  - **Neither rule is checked.** Nothing checks that a round was one push, or that the claims
    check ran, as ADR-20261129-0635 already notes for the local review. GitHub's timeline of a
    PR shows its ready and to-draft events, so the next throughput analysis can measure
    whether rule 1 holds.
  - **The claims check can miss.** It is one subagent with no second reader. The CI review
    still reads the text, and its findings are fixed as before.
  - **The checker is the full reviewer, narrowed by a brief.** `tigerstyle-reviewer`'s own
    definition asks for a whole review; only the author's focus keeps it to claims. If the
    check turns out slow or wide, a dedicated agent definition is the fix.

## Alternatives considered

- **Keep the draft toggle.** It was useful while every push cost a full review. Since
  ADR-20261202-0631 it saves nothing and reruns `ci` and `mutants` on each ready event.
- **Drop `ready_for_review` from the workflows' triggers.** Then a PR marked ready after the
  last push of its draft would get no `ci` run on that event, and no CI review until its next
  push.
- **A full local `/review-pr` before every round.** It needs a fresh session, and reviews the
  whole PR again where the CI review reads only the delta. Most blocking threads are about
  text, so a check of the claims alone is the cheaper filter.
- **A mechanical check of text claims.** Claims are prose about code; no lint can tell whether
  a sentence is true.

## Evidence

- The maintainer's supervisor session's throughput analysis of 101 merged PRs, relayed on
  2026-12-04 with the decision: the ready and to-draft events, the redundant runs, the minutes
  per round, the verdict counts and the share of text threads above. The analysis read the
  PRs' timelines, reviews and threads on GitHub; its data is not in the repository.
- `ci.yml`'s triggers (`opened`, `synchronize`, `reopened`, `ready_for_review`) and the
  `concurrency` groups of `ci.yml` and `review.yml`, at the base of this ADR's PR.
