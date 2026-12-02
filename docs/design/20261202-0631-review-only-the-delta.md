# ADR-20261202-0631: The CI review re-reviews only the change since its last verdict

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2, what the reviewer app's approval of a head means,
  and the Consequence "Each pushed head of a reviewed PR costs one model run"), ADR-0022 (the
  edit class, and the Consequence "An edit rests on the independent reviewer": the approval
  they count now has the meaning of point 4 below), ADR-20261201-2148 (point 5: the approval
  that lets an agent queue its PR has that meaning too)
- Summary: After the reviewer app has given a verdict on a PR's head, the CI review of a later
  head covers only the change since that head, plus the app's open threads, when that head is
  an ancestor of the new one. A first review, a force-push or rebase, or a merge of `main`
  that conflicts gets a full review. Approving a head means the full review earlier and every
  delta since were clean, or their findings were fixed or settled.

## Context

The CI review (ADR-20261129-0635) is stateless: each run reviews the whole PR. On 2026-12-02
the maintainer's supervisor measured what that costs:

- agents spend about 45% of their active time waiting for the reviewer app, about 15 minutes
  per push at the median;
- a merged PR averages 2.7 paid reviews, most of them re-reviews after a push of fixes;
- each re-review often raises new points about text that did not change, so fix rounds loop.
  #138 took six CI rounds and #147 five (ADR-20261201-2148).

On 2026-11-29 the maintainer deferred this fix ("B: re-review only the change since the last
review") and chose to make the reviewer read code owners' decisions first (#137). On
2026-12-02 the maintainer decided to build it.

## Decision

1. **A verdict** is a review by the reviewer app (`NAMI_REVIEWER_LOGIN`, a GitHub App) whose
   body starts with `**Approved**` or `**Not approved**` and the commit it was posted on. A
   "No verdict" review judged nothing and is not one.
2. **The scope of a review of head H.** Let P be the head of the PR's latest verdict:
   - no verdict yet: a **full review** of the PR's diff against its merge base with `main`;
   - P is not in the review job's clone, or not an ancestor of H (a force-push or a rebase): a
     full review;
   - P is an ancestor of H, and `main` was not merged in since: a **delta review** of
     `git diff P H`;
   - P is an ancestor of H, and `main` was merged in since (P does not contain H's merge base
     B with `main`): git merges P with B without touching the work tree
     (`git merge-tree --write-tree B P`). When that is clean, the delta is the diff from that
     merge to H: `main`'s own changes are left out, and whatever the author changed beyond
     git's own merge, an edit inside the merge commit included, is in it. When it
     conflicts, a full review.

   The same head reviewed again, for example after a code owner's reply, is a delta review of
   an empty delta: only the open threads are judged.
3. **A delta review** reviews what the delta adds, removes or changes, and code elsewhere that
   the delta breaks. It raises no point on code or text that the delta neither touches nor
   breaks. It still judges every open thread of the app's, as before, and the description as
   far as the delta makes it untrue. `numerics-verifier` runs whenever the PR touches
   `crates/` or `tools/`, as before, even when the delta does not.
4. **What the approval means.** The app approves H only when its review finds nothing blocking
   and none of its threads stays open, as before. Every blocking finding of every verdict is a
   thread, which only a fix, the app, or a code owner settles (ADR-20261129-2029,
   ADR-20261129-1954). The first verdict in the chain is a full review, and each later one
   covers the change since the one before. So the app's approval of H means: **a full review
   of an earlier head, and a review of every change since, found nothing that is still open**.
   It no longer means that one run read the whole PR at H. ADR-0022's edit class and
   ADR-20261201-2148's queueing rule count this approval with this meaning.
5. **The post job checks the chain.** The review names the head its delta starts from. The job
   that posts, which holds the app's key and runs no PR code, gives no verdict when the app
   gave no verdict on that head. Each review's body says its scope: the whole PR, or the
   change since a named head.

## Enforcement

- `cargo xtask review scope` (`xtask/src/review/scope.rs`) finds the last verdict, decides the
  scope with git, and writes `scope.md` and `delta.patch` for the model. Its tests build real
  git histories: a push on a reviewed head, the same head again, no verdict, an unknown head, a
  force-push, a clean merge of `main` and a conflicting one.
- `cargo xtask review post --since` checks point 5, and `decide` writes the scope into the
  review's body (`xtask/src/review/tests.rs`).
- `review.yml` runs `scope` in the model job, after it fetched the head's history, and passes
  the head the delta builds on to the post job.
- Point 3 is the lead's prompt (`.claude/skills/review-pr/ci.md`), which tells the reviewers
  and drops findings outside the delta. No mechanism checks that a finding is inside the
  delta: one outside it still blocks.

## Consequences

- A push of fixes costs a review of the fixes, not of the PR, and the review stops raising new
  points about text it already passed. Fix rounds should converge.
- **This loosens the gate in two ways**, and the maintainer accepts both. Code that has not
  changed since an earlier verdict gets no second look from the CI review:
  1. **An earlier miss stays missed.** A stateless re-review could catch, by chance, a defect
     that an earlier review missed. A delta review never looks again.
  2. **Later rules and a later `main` do not reach it.** The review reads its prompt and the
     reviewers' definitions from `main` at run time, and the PR's tree holds the `main` it
     last merged. Before, a re-review judged the whole PR against both as they are now: a
     review rule tightened on `main`, or a change on `main` that makes the PR's unchanged code
     wrong, after a merge of `main`. Now only the delta is judged against them. The unchanged
     code was clean when it was reviewed, against the rules and the `main` of that time.
     `ci`, the base gate (ADR-0020) and the merge queue still check the whole PR against
     `main`'s mechanical rules; only the AI review's judgment stops there. Nothing asks for a
     full review again except a force-push, a rebase or a conflicting merge of `main`.
- A merge of `main` leaves `main`'s own changes out of the delta, as the full review's diff
  against the merge base always did. Whatever the author changed in the merge commit is in
  the delta.
- A force-push or rebase costs a full review again. Agents never rebase a pushed branch, so
  this is rare.
- **Known gaps:**
  - Point 3 is in the prompt only (Enforcement). A model that ignores it raises findings
    outside the delta, which costs rounds but loosens nothing.
  - The PR's description has no diff. A delta review cannot tell an edited description from an
    unchanged one; it checks only what the delta makes untrue.
  - The post job checks that the app gave a verdict on the delta's start, not that it is an
    ancestor of the head: the model job checked that with git, from `main`'s code, before the
    model ran, and the model has no tool that could change the job's outputs.

## Alternatives considered

- **Keep full re-reviews** and tell the reviewer not to raise points on unchanged code. The
  model cannot tell what changed without the delta, and the loops show it raises them anyway.
- **Diff the two heads directly after a merge of `main`.** Simple, but the delta would hold all
  of `main`'s changes since, which the review has no business judging, and costs a review of
  them.
- **Fall back to a full review after every merge of `main`.** Safe, but agents merge `main`
  often (they may not rebase), so many re-reviews would be full again. The merge-tree
  approach keeps the delta and falls back only on a conflict.
- **Approve only on a full review**, with deltas for findings only. Every approval would cost a
  full review, which is the cost this decision removes.
- **On owned PRs, make "maintainer should confirm" a non-blocking note** (option C of
  2026-11-29). Not decided; it does not address re-raised points on unowned PRs.

## Evidence

- The supervisor's measurements of 2026-12-02 (Context): about 45% of agents' active time
  waiting for the review, about 15 minutes per push at the median, and 2.7 paid reviews per
  merged PR.
- #138 (six CI rounds) and #147 (five), whose later rounds raised points on unchanged text.
- `git merge-tree --write-tree` (git 2.38 and later) merges two commits without a work tree,
  and exits 1 on a conflict; GitHub's `ubuntu-latest` runners have a newer git.
