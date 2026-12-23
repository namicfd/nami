# ADR-20261129-0635: The reviewer app's approval of the head stands in for a human's

- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0008 ("Everything else merges automatically", the AI review), ADR-0022 (an additive
  PR "with no approval needed": it needs the reviewer app's approval of its last push), ADR-0012
  (point 2, the model mix: the merge gate's reviewer runs a cheaper model, Decision 6)
- Summary: `main` keeps "approve the last push", so every PR needs an approval of its head by
  someone other than its last pusher. The `nami-reviewer` app gives it from the CI-hosted review
  (`review.yml`) when nothing blocks. A push dismisses it; code owners still approve protected
  paths.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Summary and Consequences leave out the
  `bot/passes` PR, point 3 says that it is gone, and Consequences gives the review's budget of today
- Changed: 2026-12-23, #1122, ruled by the maintainer: the alternative that `nami-ci` approves, the
  `bot/passes` PR is gone (ADR-20261129-1827, point 8)
- Changed: 2026-12-23, #1123, ruled by the maintainer: point 5 and Consequences, the model job may
  sign in with the subscription's stored token (ADR-20261205-0519)
- Changed: 2026-12-23, #1168, ruled by the maintainer: the alternative of a stored API
  key, it is federation that has no secret to leak

## Context

ADR-0008 says that PRs touching no owned path merge once the gates pass and an AI review has run.
The `bot/passes` PR, which then set a finished task's `passes`, needed no human either. Both
assumed that `main`'s ruleset asks for no approval when no owned path changed. It does: "Require
approval of the most recent reviewable push" asks for one approval of every PR by someone other
than its last pusher, whatever the approval count. Every PR's last push is a bot's, so every PR
waited for the maintainer's click. #84, the first `passes` PR, and #47, which touched only
`docs/research/`, both sat green and blocked until the maintainer approved them.

On 2026-11-28 the maintainer decided to keep the setting on (runbook, step 3). An approval
that names the head commit proves that a review ran on exactly that commit, and the ruleset's
"dismiss stale approvals" voids it on the next push. What was missing is an approver that is
not a human and not a pusher. Issue #59 asked for the CI-hosted reviewer, and PR #98 built it.

## Decision

1. **"Approve the last push" stays on.** The approval that it asks for comes from the reviewer
   app, `nami-reviewer[bot]`, for every PR that it reviews. Code-owner review still holds the
   protected paths (ADR-0008, ADR-0015). **ADR-0008's rule that a PR that changes output bits
   waits for a human has no mechanism yet:** the `determinism-hash` task (guardrails plan),
   which labels such a PR `changes-results`, has not landed, and the reviewer reads no labels.
   Until #102 lands, an unowned PR that changes output bits merges on the app's approval. The
   maintainer accepted this on 2026-11-29: no solver output exists before M0's `m0-time-loop`
   and `m0-cli`, and #102 lands with `determinism-hash`.
2. **The AI review of ADR-0008 is the CI-hosted review.** `.github/workflows/review.yml` runs
   after `ci` passes on an open, non-draft PR into `main` from this repository, by
   `nami-agent[bot]` or a code owner. It approves the head commit when there is no blocking
   finding and none of its threads stays open. Otherwise it comments, with a thread per
   blocking finding. It says "No verdict" and approves nothing when:
   - the run went over its budget, or stopped early;
   - it could not reach the model, through an API error or a failed sign-in;
   - its answer cannot be read in the schema's shape;
   - files under `crates/` or `tools/` changed and `numerics-verifier` did not run;
   - a blocking finding cannot be placed on any line of the diff.

   The module docs of `cargo xtask review` (`xtask/src/review.rs`) are the full list.

   **The order: the local review first, the CI review once, at the end.** A PR is opened as a
   draft and reviewed with the local `/review-pr` skill until it has no blocking finding, then
   marked ready. The CI review skips drafts, and runs when the PR is marked ready and on every
   later push while it stays ready. The local review runs on the subscription, the CI review on
   API money (AGENTS.md, "Done means"). The local review approves nothing.
3. **An additive rule-path PR needs the app's approval too.** ADR-0022's "with no approval needed"
   no longer holds for it: it merges on the ratchet's proof plus the app's approval of its last
   push. The `bot/passes` PR got the app's approval without a model run, until ADR-20261129-1827,
   point 8, removed that PR and the approval.
4. **Only the reviewer resolves its threads** (ADR-0022). A thread that anyone else resolves
   stays open, and the app opens it again. The app reads replies only from `nami-agent[bot]`
   and the code owners.
5. **No stored key reaches a PR's code or an authoring machine.** The app's key and the token of the
   maintainer's Claude subscription are secrets of the environment `nami-reviewer`, which only
   `main` may use (ADR-0023). The post job names only the key, the model job only the token, and
   neither runs PR code. The model job signs in to Anthropic through workload identity federation,
   whose rule accepts only the OIDC token of `review.yml`'s model job on `main`, or with that token
   (ADR-20261205-0519).
6. **The CI review runs Claude Haiku 5.5 at xhigh effort, for the lead and both reviewers**
   (the maintainer's decision of 2026-11-29: a review budget of about 200 USD a month). Opus
   5.5 at high cost 0.61 to 1.23 USD a run. The choice rests on replays of the CI review, with
   the same inputs, on two past heads whose real blocking findings are known:
   - #101 at 88b19f3: "the output-bits gate has no mechanism";
   - #103 at 1f0d813: "ADR-0023 still records the narrower token".

   Haiku at xhigh caught them in all 4 runs, 2 per PR, at 0.06 to 0.30 USD. Opus at high
   caught both, in CI. Haiku at high caught 5 of 6. Sonnet 5.5 at high caught 0 of 2, but only
   in runs whose subagents ran in the background (Evidence), so that row is confounded. **This
   can loosen the gate**: two non-numerical PRs are a small sample, and no numerical PR was
   replayed. The maintainer decides it. Revisit it on the first PR whose `numerics-verifier`
   runs: replay that review on Opus and on Haiku, and compare.

## Enforcement

- `main`'s ruleset: "approve the last push", "dismiss stale approvals" and code-owner review
  (runbook, step 3). It lives on GitHub, and only the runbook's checks read it.
- **No mechanism yet** for the output-bits rule of Decision 1: #102, with the `determinism-hash`
  task.
- `review.yml` and `cargo xtask review` (`xtask/src/review.rs` and its tests). They select the
  PRs, read the model's answer as untrusted data, place the threads, and approve only the
  head they reviewed.
- The ratchet counts the same app's reviews and threads for rule paths (ADR-0022,
  `NAMI_REVIEWER_LOGIN`).
- The federation rule lives in the Claude Console. No mechanism in the repository checks it;
  runbook step 11 says what it must match.

## Consequences

- A PR that touches no owned path merges with no human once the app approves. Protected paths still
  wait for the code owner.
- Each pushed head of a reviewed PR costs one model run, capped at 10 USD (ADR-20261217-0951). On
  the subscription the cap bounds the run's size, not money (ADR-20261205-0519, point 6).
- A review that a PR misleads could approve it: the model reads the PR. Only trusted authors'
  PRs are reviewed, the model's tools only read, and the sampled audits of ADR-0008 stand
  behind it.
- When the model API or the sign-in fails, the review gives no verdict, and the PR waits for
  a re-run or for the code owner.
- **Known gaps:**
  - **The local review is not checked.** Nothing checks that a PR was a draft and passed the
    local review before it was marked ready. A PR opened ready gets the CI review only.
  - **The model** (Decision 6). Haiku 5.5 was replayed on two non-numerical PRs only, one
    known finding each, so the sample cannot tell xhigh from high, nor show that Haiku blocks
    every head it should. #113 replays the first numerical review on both models.
  - **The shipped settings were not replayed together.** No replay set
    `CLAUDE_CODE_DISABLE_EXPLORE_PLAN_AGENTS`, and nothing checks that Claude Code reads the
    three variables that `review.yml` adds. A misspelt one is ignored silently. The model job's
    log prints each run's subagent counts, so the first CI review on Haiku shows them.
  - **Output bits** (Decision 1). No mechanism makes a PR that changes output bits wait for a
    human until #102 lands, with the `determinism-hash` task and before any M0 task after
    `m0-cli` that changes solver output. Until then the sampled audits of ADR-0008 are the
    only check.
  - **Contents write.** Third-party reports, not GitHub's documentation, say that an app's
    approval counts only with contents write. The app has it. The first app-approved PR that
    touches no owned path settles it: if that PR stays BLOCKED after the app approves, the
    permissions are wrong. #101, which added this ADR, could not show it, because it needed
    the code owner anyway.

## Alternatives considered

- **Turn "approve the last push" off.** The maintainer chose it briefly on 2026-11-28, then
  kept the setting. Off, no approval would name the reviewed commit.
- **`nami-ci` approves.** It could not: it opened the `bot/passes` PR, which this was about, and
  authors cannot approve. It would also only have repeated the required checks.
- **A local session posts as the reviewer.** Rejected in #59: the key would be on the machines
  that write the PRs.
- **A stored Anthropic API key in CI.** Replaced by federation at the maintainer's request:
  federation has no secret to leak or rotate.

## Evidence

- #84 and #47: green PRs held by "approve the last push" until the maintainer approved.
- GitHub: "Pull request authors cannot approve their own pull requests" (approving a pull
  request with required reviews).
- PR #98: its reviews, its probes of Claude Code's federation sign-in, and runbook step 11.
- PR #101, the first PR the CI-hosted review reviewed:
  - Review run 46234798357, attempt 2, signed in with `job_workflow_ref` in its name-based form
    under the repository's immutable OIDC subject. It reached the model and posted a blocking
    finding.
  - Run 46238158246 could not resolve the app's own thread while its token had only pull
    requests write, which #103 fixed.
  - Run 46241603790 resolved the thread and approved the head.
- **The replays behind Decision 6** (2026-11-29, PR #109). Each Sonnet and Haiku row ran the
  CI review locally; the Opus row is the CI's own runs, whose subagents also ran in the
  background:
  - the same inputs: `cargo xtask review context` on the PR's head, from `main`'s checkout;
  - the description as it was at that head, and no threads;
  - the same `claude -p` flags as `review.yml`, with only `--model` and `--effort` varied.

  Costs are Claude Code's `total_cost_usd`, at list price.

  | Model, effort | #101 at 88b19f3 caught | #103 at 1f0d813 caught | USD per run |
  |---|---|---|---|
  | Opus 5.5, high (the CI runs) | 1 of 1 | 1 of 1 | 0.61 to 1.23 |
  | Sonnet 5.5, high | 0 of 1 | 0 of 1 | 0.24 to 0.38 |
  | Haiku 5.5, high | 2 of 3 | 3 of 3 | 0.03 to 0.09 |
  | Haiku 5.5, xhigh | 2 of 2 | 2 of 2 | 0.06 to 0.30 |

  The Sonnet runs, and the first Haiku run on each PR, let subagents run in the background,
  and their leads answered before the reviewer had reported. The other runs had
  `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` and `CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION`, as
  `review.yml` now sets, and no subagent ran in the background.
  `CLAUDE_CODE_DISABLE_EXPLORE_PLAN_AGENTS` was not set in any replay.
