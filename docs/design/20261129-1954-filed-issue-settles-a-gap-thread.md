# ADR-20261129-1954: What settles a review thread besides a fix

- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decisions 2 and 4: when a thread counts as fixed, and whose
  comments the review reads), ADR-0021 (point 2: the CI review reads follow-up issues' facts
  through its own filter, not through `cargo xtask issue show`), ADR-0022 (point 6: a thread
  the app opened on a rule-path PR can now settle without a fix, in the two cases below)
- Summary: A thread settles when a code owner, verified by the workflow, gives the
  confirmation or decision it asks for on the PR, or when it is about a gap that
  AGENTS.md ("Be pragmatic") allows and the PR lists the gap's fix as an open issue by
  `nami-agent[bot]` or a code owner. The model sees code owners' comments and those issues'
  facts only, never anyone else's text.
- Changed: 2026-12-23, #1123, ruled by the maintainer: Consequences, an issue that others edited
  last no longer reaches the model (ADR-20261203-2250)
- Changed: 2026-12-25, #1310, ruled by the maintainer: point 2, a comment that the
  code owner's approver signs is no decision of the maintainer (ADR-0033, point 7)

## Context

ADR-20261129-0635 has the reviewer app approve a head only when none of its threads stays open
(Decision 2), and Decision 4 says: "Only the reviewer resolves its threads ... The app reads
replies only from `nami-agent[bot]` and the code owners." `cargo xtask review context` read
those replies on the open threads only, and the model treated them all as unverified. Two
cases kept threads open that should have closed, each costing a human round trip and another
paid review:

- **A filed fix.** AGENTS.md allows "a short, known gap in a safeguard ... during a migration
  when its fix is already filed as an issue or task and comes soon. Name that issue or task in
  the PR, and do not build a workaround to close the gap meanwhile." The review could not read
  issues, so on #130 a thread about such a gap stayed open until the maintainer vouched that #132
  existed (#137).
- **The maintainer's confirmation.** On #130 the maintainer replied on the reviewer's thread to
  confirm its point. The next review saw the reply and kept the thread open: "A reply is text I
  cannot verify". A confirmation in a top-level comment, or on an older thread, was not read at
  all.

## Decision

1. **The workflow, not the model, says who wrote a comment.** `cargo xtask review context`
   checks each author's login from GitHub's API against `main`'s `.github/CODEOWNERS`
   (`Trust::is_owner`), and leaves out a comment that anyone but its author or a code owner
   edited last, or that was edited by an account GitHub no longer names: GitHub lets anyone
   with write access, the agents' app included, rewrite another's comment without changing its
   author. It withholds the finding of an open thread that anyone but the reviewer app or a
   code owner edited last: the thread is never resolved, and it blocks the approval until a
   code owner settles the PR, by approving it or by deleting the thread. It marks a code
   owner's reply on an open thread as verified, and writes `owners.md`: the code owners' comments from the PR's conversation, its
   reviews' bodies and the replies on the reviewer's resolved threads, the latest 30 by time,
   each cut to 4,000 characters. Nobody else's comment is written there, not even the agents'
   app's. An inline comment in a thread that a code owner opened is not read.
2. **A verified code owner's confirmation settles the point.** Where a thread asks for the
   maintainer's confirmation or decision, and a verified code owner's comment in one of the
   places of point 1 gives it, the thread counts as fixed and the point is not raised again.
   It settles only what it says. A comment signed as the maintainer's approver agent comes from
   the same login, but gives no such confirmation or decision: that agent acts under the login
   for two other things only (ADR-0033, point 7). A reply by `nami-agent[bot]` stays a
   claim to check, and never speaks for the maintainer.
3. **A thread about an allowed gap counts as fixed when its fix is filed.** The reviewer
   resolves it when all of these hold, checked in the tree, the diff and the context:
   - the finding is a gap in a safeguard, in the order in which safeguards are built or switched
     on, which is what AGENTS.md means by "during a migration". It is not a bug that the PR
     adds, nor a check that the PR silences, nor a gap that the PR's own task needs closed
     (ADR-0021, point 1);
   - the diff builds no workaround to close the gap meanwhile;
   - the description lists the issue under `## Follow-up issues`;
   - `cargo xtask task ready` would list the issue: the review applies `ready`'s own check
     (`trust::unworkable`): opened by `nami-agent[bot]` or a code owner, open, with exactly one
     kind label, and no decision pending, from the label's history too. Its title names the
     gap.
4. **The CI review sees only an issue's facts.** `issues.md` holds, for each number under
   `## Follow-up issues`, at most 20, the number, author and title, cut to one line of 120
   characters, of an issue that `ready` would list. Any other number gets only why it is not
   described: fixed words, without its author's login, for a stranger's issue or a pull
   request, and `ready`'s reason, which quotes no issue text, for a trusted author's. No
   issue's body or comments are ever written. The job reads with the workflow's own token, which
   gains `issues: read` (ADR-0023, rule 2). This amends ADR-0021, point 2, which has agents
   read issues only through `cargo xtask issue show`: the CI review is a second reader, with the
   same trust rule and a narrower output, since it writes no body and no comment. Agents in
   sessions still read issues only through that command.
5. **A follow-up issue that cannot be read fails closed for its thread, not for the review.**
   Its error goes to the job's log, and `issues.md` says it was not found, so a thread that cites
   it stays open. A wrong number in a description is the author's mistake, not an outage, and it
   should not cost the whole review its verdict.
6. **"Short" and "comes soon" are not checked by the review.** Nothing in the tree says when an
   issue will be fixed. These two conditions rest on the agent that files the issue, as before.
   The open issue stays in `cargo xtask task ready`, where the maintainer sees it.

## Enforcement

- `cargo xtask review context` (`xtask/src/review.rs`: `describe_threads`, `who`,
  `describe_owner_comments`, `describe_follow_ups`) and its tests:
  `a_code_owner_s_confirmation_reaches_the_model_as_verified` (modelled on #130),
  `only_code_owners_comments_reach_the_model` and `only_trusted_follow_up_issues_reach_the_model`.
- `.github/workflows/review.yml`: `issues: read` on the model job's read-only token only.
- Points 2 and 3 are the model's judgement, from `.claude/skills/review-pr/ci.md` and the
  `review-pr` skill. No check sees it.
- Point 6 has no mechanism.

## Consequences

- A thread closes in the review round after the filing or the maintainer's comment, with no
  further human step.
- An agent could file an issue for a gap that is not short, and the review would let it close
  the thread. The PR names the issue, and the issue stays open where the maintainer sees it.
- A trusted author's issue title, and a code owner's comment, reach the model that approves. A
  trusted author could paste a stranger's words into either. That is the trust ADR-0021 already
  gives those authors. An issue that others edited last is not described to the model
  (ADR-20261203-2250).
- A code owner's confirmation counts whatever head it was given on. If the code changes after
  it in a way that matters, a reviewer raises a new finding about the new code; the maintainer
  may narrow this to the head it was given on.
- On a rule-path PR (ADR-0022), the app can now approve a rule-code edit after a thread
  settled by a code owner's comment or a filed issue, without a fix. The code owner's comment
  is the maintainer's own decision; the filed issue is the AGENTS.md case, and its gap stays
  in `ready`.
- Only the latest 100 conversation comments and 100 reviews are read. On a longer PR an older
  confirmation is missed, and its thread stays open: the review fails closed.

## Alternatives considered

- **The maintainer vouches by hand each time.** The status quo; it costs a human round trip
  per case.
- **The model reads issue bodies, or every comment.** Rejected: the repository is public, and a
  stranger's text could steer the run that approves.
- **The model decides who wrote a comment.** Rejected: it cannot verify a login, and on #130 it
  rightly refused to.

## Evidence

- #130: the thread that stayed open until #132 was confirmed by hand (#137), and the
  maintainer's confirmation that the next review would not accept.
- #138: this change, and its reviews.
