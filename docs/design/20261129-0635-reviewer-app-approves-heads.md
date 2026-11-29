# ADR-20261129-0635: The reviewer app's approval of the head stands in for a human's

- Status: Proposed
- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0008 ("Everything else merges automatically", the AI review), ADR-0017 (point 8)
- Summary: `main` keeps "approve the last push", so every PR needs an approval of its head by
  someone other than its last pusher. The `nami-reviewer` app gives it from the CI-hosted
  review (`review.yml`) when nothing blocks, and for the `bot/passes` PR once `ci` passed on
  its head. A push dismisses it; code owners still approve protected paths.

## Context

ADR-0008 says that PRs touching no owned path merge once the gates pass and an AI review has
run. ADR-0017, point 8, says that the `bot/passes` PR needs no human. Both assumed that `main`'s
ruleset asks for no approval when no owned path changed. It does: "Require approval of the most
recent reviewable push" asks for one approval of every PR by someone other than its last
pusher, whatever the approval count. Every PR's last push is a bot's, so every PR waited for
the maintainer's click. #84, the first `passes` PR, and #47, which touched only
`docs/research/`, both sat green and blocked until the maintainer approved them.

On 2026-11-28 the maintainer decided to keep the setting on (runbook, step 3). An approval
that names the head commit proves that a review ran on exactly that commit, and the ruleset's
"dismiss stale approvals" voids it on the next push. What was missing is an approver that is
not a human and not a pusher. Issue #59 asked for the CI-hosted reviewer, and PR #98 built it.

## Decision

1. **"Approve the last push" stays on.** The approval that it asks for comes from the reviewer
   app, `nami-reviewer[bot]`, for every PR that it reviews. Code-owner review still holds the
   protected paths (ADR-0008, ADR-0015), and a PR that changes output bits still waits for a
   human (ADR-0008).
2. **The AI review of ADR-0008 is the CI-hosted review.** `.github/workflows/review.yml` runs
   after `ci` passes on an open, non-draft PR into `main` from this repository, by
   `nami-agent[bot]` or a code owner. It approves the head commit when there is no blocking
   finding and none of its threads stays open. Otherwise it comments, with a thread per
   blocking finding. A run over its budget, or an answer it cannot read, says "No verdict" and
   approves nothing. The local `/review-pr` skill is the fallback, and its review approves
   nothing.
3. **This replaces ADR-0017, point 8.** The `bot/passes` PR needs the reviewer app's
   approval. The app gives it without a model run, once `ci` passed on the head, after checking
   the PR's shape again: open, by `nami-ci[bot]`, from `bot/passes` in this repository. That
   PR's review is `cargo xtask task check-pr` in `ci`'s `gate`, which judges every flip
   (ADR-0017, point 4). `nami-ci` cannot approve it itself: GitHub never lets a PR's author
   approve it, and its approval would only repeat the required checks.
4. **Only the reviewer resolves its threads** (ADR-0022). A thread that anyone else resolves
   stays open, and the app opens it again. The app reads replies only from `nami-agent[bot]`
   and the code owners.
5. **No stored key reaches a PR's code or an authoring machine.** The app's key is a secret of
   the environment `nami-reviewer`, which only `main` may use, in a job that runs no PR code
   (ADR-0023). The model job signs in to Anthropic through workload identity federation, whose
   rule accepts only the OIDC token of `review.yml` on `main`.

## Enforcement

- `main`'s ruleset: "approve the last push", "dismiss stale approvals" and code-owner review
  (runbook, step 3). It lives on GitHub, and only the runbook's checks read it.
- `review.yml` and `cargo xtask review` (`xtask/src/review.rs` and its tests). They select the
  PRs, read the model's answer as untrusted data, place the threads, and approve only the
  head they reviewed.
- The ratchet counts the same app's reviews and threads for rule paths (ADR-0022,
  `NAMI_REVIEWER_LOGIN`).
- The federation rule lives in the Claude Console. No mechanism in the repository checks it;
  runbook step 11 says what it must match.

## Consequences

- A PR that touches no owned path, and the `bot/passes` PR, merge with no human once the app
  approves. Protected paths still wait for the code owner.
- Each pushed head of a reviewed PR costs one model run, capped at about 2 USD (#59).
- A review that a PR misleads could approve it: the model reads the PR. Only trusted authors'
  PRs are reviewed, the model's tools only read, and the sampled audits of ADR-0008 stand
  behind it.
- When the model API or the sign-in fails, the review gives no verdict, and the PR waits for
  a re-run or for the code owner.
- **Known gaps, settled by the first reviewed PR:**
  - Third-party reports, not GitHub's documentation, say that an app's approval counts only
    with contents write. The app has it; if the first agent PR stays BLOCKED after the app
    approves, the permissions are wrong.
  - Whether `job_workflow_ref` keeps its name-based form under the repository's immutable
    OIDC subject is unconfirmed. If not, the sign-in fails closed, and the job's log shows the
    real claim.

## Alternatives considered

- **Turn "approve the last push" off.** The maintainer chose it briefly on 2026-11-28, then
  kept the setting. Off, no approval would name the reviewed commit.
- **`nami-ci` approves.** It cannot: it opens the PR, and authors cannot approve. It would
  also only repeat the required checks.
- **A local session posts as the reviewer.** Rejected in #59: the key would be on the machines
  that write the PRs.
- **A stored Anthropic API key in CI.** Replaced by federation at the maintainer's request:
  there is no secret to leak or rotate.

## Evidence

- #84 and #47: green PRs held by "approve the last push" until the maintainer approved.
- GitHub: "Pull request authors cannot approve their own pull requests" (approving a pull
  request with required reviews).
- PR #98: its reviews, its probes of Claude Code's federation sign-in, and runbook step 11.
