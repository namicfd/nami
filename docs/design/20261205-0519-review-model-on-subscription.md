# ADR-20261205-0519: The CI review's model job may sign in with the maintainer's subscription

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-0023 (the `nami-reviewer` row of the app table, rule 1's one environment per
  app's key, rules 2 and 3 for the subscription's token, and the Consequences item on the
  CI-hosted reviewer), ADR-20261129-0635 (point 5, the Enforcement item on the federation
  rule, and the Consequences item on the cost of a run)
- Summary: `review.yml`'s model job signs in through workload identity federation while the
  repository variable `ANTHROPIC_FEDERATION_RULE_ID` is set, and otherwise with the
  maintainer's Claude subscription token, the secret `CLAUDE_CODE_OAUTH_TOKEN` of
  `nami-reviewer`; a person switches, a run never falls back. The model job now names
  `nami-reviewer` too.

## Context

The CI review (`.github/workflows/review.yml`, ADR-20261129-0635) signs in to the Anthropic API
through workload identity federation, which holds no stored key. On 2026-12-05 the API credit
behind it had about a day left. The maintainer decided that day to keep federation as the
default, and to add the Claude subscription, through the token that `claude setup-token` makes,
as the alternative that a person switches to. No automatic fallback: a run that tries one
sign-in and then the other is machinery that hides a failure (ADR-20261204-1959).

A token is a stored secret, so it needs the protection that ADR-0023 gives an app's key. The
maintainer chose to keep it in the existing environment `nami-reviewer` rather than a new one,
so that there is one environment to set up and check. Naming an environment changes the model
job's OIDC subject, so the federation rule must follow. Two of ADR-0023's rules assume an
app's key, and cannot hold for this token as written:

- rule 2 has the job mint a narrowed token with `xtask/agent-token.sh`. The subscription's
  token is used as it is, and nothing can narrow it;
- rule 3 has the key step only write the key to a file. Claude Code reads the token from its
  own environment, so the step that runs it holds the token while the model reads the PR.

PR #141 did a full switch before, with an isolation probe that ran on every review. It was
parked and is superseded: ADR-20261204-1959 asks for the least machinery.

## Decision

1. **The sign-in is chosen by hand.** The model job uses workload identity federation when the
   repository variable `ANTHROPIC_FEDERATION_RULE_ID` is set and not empty: the default. It
   uses the maintainer's Claude subscription, through the secret `CLAUDE_CODE_OAUTH_TOKEN`,
   when the variable is unset or empty. With neither, it fails. A run never tries the other
   sign-in after one failed: a person switches, by deleting or setting the variable. Only the
   chosen credential reaches Claude Code's process; the other is unset.
2. **The model job names the environment `nami-reviewer`,** and the token is a secret there,
   beside the reviewer app's key (ADR-0023, rule 1: only `main` may deploy to it). It is never
   a repository secret. The model job names only `CLAUDE_CODE_OAUTH_TOKEN`, and the post job
   only `NAMI_REVIEWER_PRIVATE_KEY`. **The trade-off, accepted by the maintainer on
   2026-12-05:** the environment no longer separates the model job, which reads the PR, from
   the app's key. Both secrets are open to any job on `main`, in any workflow, that names
   `nami-reviewer`; what keeps the key out of the model job, and every other job out of the
   environment, is the workflows' text, which the code owner reviews (`.github/` is owned).
3. **The federation rule matches the environment.** With an environment named, GitHub's OIDC
   subject is `repo:namicfd@360887709/nami@1470964610:environment:nami-reviewer` (the
   repository's immutable subject) instead of `…:ref:refs/heads/main`. The rule becomes a
   CEL `condition` that keeps its other pins: `repository_id`, `ref` = `refs/heads/main`,
   `event_name` = `workflow_run` and `job_workflow_ref`. Before the merge, it accepts either
   subject; once a review has run green after the merge, it accepts only the environment's,
   and also pins `environment` = `nami-reviewer`. Runbook step 11 has the final expression.
   GitHub's documentation shows the environment form and the immutable form, but not the two
   together: the model job's log prints the token's claims, and the first run confirms the
   subject.
4. **For the subscription's token, ADR-0023's rule 2 does not apply, and rule 3 reads:**
   exactly one step names the secret, in its `env:`: the step that runs Claude Code. The token
   is in that step's processes only, and Claude Code's environment has it only when it is the
   chosen sign-in. What keeps the model from reading it is what already confines the review:
   no tool that runs a command (`--restricted`, `--tools Read,Grep,Glob,Agent`), file tools
   inside the context and tree directories (`--restricted`), and an export of the head, not a
   checkout. The step fails and uploads nothing when the answer contains the token.
5. **A run refused at the subscription's usage limit is no verdict** that says "subscription
   usage limit reached, re-run later" (Claude Code's `api_error` `usage_limit_reached`). The
   PR waits for a re-run or for a code owner, as for any no verdict.
6. **The budget flag stays.** On federation, `--max-budget-usd` caps API spend as before. On
   the subscription it still stops a run, but at Claude Code's own estimate of the run's cost
   at API prices: it bounds a run's size, not money. The subscription bills no run; its 5-hour
   and weekly limits, shared with the maintainer's own sessions, bound it.

ADR-0023's `nami-reviewer` row thus reads: the environment `nami-reviewer` holds the app's key
and, for the model job's subscription sign-in, `CLAUDE_CODE_OAUTH_TOKEN`; the model job signs
in through federation, whose rule accepts only the OIDC token of `review.yml`'s model job on
`main` in that environment, or with that token. Its Consequences item on the CI-hosted reviewer
reads the same way. ADR-20261129-0635's point 5 reads: "No stored key reaches a PR's code or
an authoring machine. The app's key and the subscription's token are secrets of the
environment `nami-reviewer`, which only `main` may use; the model job names only the token,
the post job only the key, and neither runs PR code." Its Consequences' "capped at about 2
USD" holds on federation; on the subscription, point 6 above applies.

## Enforcement

- **GitHub's deployment branch policy** on `nami-reviewer`, set to `main` only since
  2026-11-29 (docs/operations/github-setup.md, step 11, point 2). It lives on GitHub: only the
  runbook's "Check it" reads it.
- **The federation rule** in the Claude Console matches the subject of point 3. No mechanism
  in the repository checks it; the runbook says what it must match.
- **Tidy, `workflow-key-job`**, checks the model job as any job that names a secret: an
  environment, `workflow_run` only, no PR head read, the secret in one step's `env:` only, no
  cache, and no second secret beside the first, so the model job cannot name the app's key
  beside the token. Its check that the job sets `NAMI_AGENT_PERMISSIONS` (rule 2) skips a job
  whose only secret is `CLAUDE_CODE_OAUTH_TOKEN` (point 4).
- **`xtask/src/review/findings.rs`** reads `usage_limit_reached` as no verdict before anything
  else in the result (point 5), with a test.
- **The model job's leak check** greps the result for every token the step held and uploads
  nothing on a match.
- **CODEOWNERS** on `.github/`: a change to the jobs waits for the code owner.
- **No mechanism** checks that the model job never names `NAMI_REVIEWER_PRIVATE_KEY` instead
  of the token (tidy would then ask for `NAMI_AGENT_PERMISSIONS`, but a job that set it would
  pass). A tidy row that bans the app's key in a job that runs `claude` would close it; it is
  a possible follow-up. Nor does any mechanism check, per run, that the review's flags keep
  the model from the process's environment: that rests on Claude Code's `--restricted` and
  the tool list, which the code owner reviews.

## Consequences

- When the API credit runs out, a person deletes one variable, and reviews run on the
  subscription's limits, shared with the maintainer's own sessions. When those run out,
  reviews give no verdict until they reset, and PRs wait for a re-run or the code owner.
- A stored token exists while the subscription is set up. If it leaks, it can use the
  subscription until revoked; runbook step 11 says how to revoke and replace it. It lasts a
  year.
- On the subscription, the model job holds a credential that lives a year while the model
  reads the PR. On federation it holds a token that lives ten minutes.
- The environment no longer separates the model job from the app's key (point 2).
- The federation rule's subject changes with this ADR's merge. A transitional condition
  that accepts both subjects bridges the merge (point 3).

## Alternatives considered

- **Replace federation with the subscription.** The first design; the maintainer kept
  federation as the default, since the API is preferred while it has credit.
- **An automatic fallback to the subscription.** Rejected: a failure would then go unseen
  (ADR-20261204-1959).
- **A separate environment for the token, `nami-review-model`.** It would keep the app's key
  out of the model job's environment, but needs a second environment to set up and check. The
  maintainer chose one environment.
- **A repository secret.** Rejected: a workflow on any branch of this repository could read it
  (ADR-0023, rule 1).
- **The token in the whole job's `env:`.** Rejected: `cargo` and every build step would hold it.
- **PR #141's per-run isolation probe.** Not chosen: about 1,700 lines of xtask to prove flags
  that the code owner reviews (ADR-20261204-1959).

## Evidence

- `claude -p --max-budget-usd 0.0001` with Claude Code 2.1.335, signed in to a Max
  subscription, 2026-12-05: `subtype` `error_max_budget_usd`, `terminal_reason`
  `budget_exhausted`, after one turn with an estimated `total_cost_usd` of 0.0026.
- PR #141 (parked, superseded): its ADR documents that Claude Code 2.1.332 sets `api_error`
  `usage_limit_reached` on the result of a run that the subscription's usage limit refused.
- GitHub's OIDC reference (docs.github.com, "OpenID Connect reference", read 2026-12-05): the
  subject is `repo:ORG-NAME/REPO-NAME:environment:ENVIRONMENT-NAME` for a job that references
  an environment, and includes the branch "only if the job doesn't reference an
  environment"; the immutable form is `repo:OWNER@OWNER-ID/REPO@REPO-ID:…`; a token with an
  environment still carries `ref`, `event_name`, `repository_id` and `job_workflow_ref`.
