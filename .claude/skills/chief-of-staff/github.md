# GitHub, CI and the merge queue

Facts that cost review rounds or approvals when they were not known. AGENTS.md and the ADRs hold
the rules; this file holds what follows from them in practice.

## Before you ask for an approval

Check each PR yourself, every time, right before you ping:

```sh
GH_TOKEN=$(xtask/agent-token.sh) gh pr view <n> --json headRefOid,isDraft,mergeable,mergeStateStatus,reviewDecision,reviews
GH_TOKEN=$(xtask/agent-token.sh) gh pr checks <n>
```

1. **It is final:** no push is coming, and no sibling merge is about to make it conflict.
2. **It is mergeable:** not `DIRTY`. `BEHIND` is fine, because the queue handles it.
3. **The required checks are green:** `gate`, `lints (UI tests)` and `ratchet`.
4. **`nami-reviewer[bot]` approved this exact head:** the review's `commit_id` equals
   `headRefOid`.
5. **No thread is open,** or only threads that ask for the maintainer's own decision, and the
   report gives them the text to settle each one.
6. **Explain every red or grey check that does not block,** so it doesn't look like a blocker:
   - `mutants (diff, advisory)` is not required;
   - runs that were replaced and cancelled by a newer run;
   - `base gate` is not required either, but red means the PR loosens a rule: the PR must
     name the rule under `Rule changes` with its policy ADR, and you tell the maintainer
     which safeguard it loosens;
   - a leftover pending `ratchet` from an earlier run.

When they say "approved", check that it is an **Approve** review on the current head, not a
Comment, and not on a head that has since been dismissed.

## Approvals and pushes

- **Assume any push dismisses every approval,** the bot's and the code owner's. A clean merge of
  `main` once kept an approval; don't rely on that.
  - So finish all pushes, let the bot approve the final head, then ask the maintainer.
  - A non-blocking bot suggestion that arrives after the approval becomes a filed issue, not
    a push. A blocking finding is fixed, or the PR does not merge.
- **Editing a PR's description dismisses nothing,** and re-runs only the `pr body` check.
- **Before you ask for several approvals at once, predict the merge order.** PRs that share a
  file conflict as each one lands, and the rebase dismisses approvals. Order them, or have one
  PR take in its sibling first, so the maintainer approves once.

## The reviewer bot

In this skill, "the bot" is `nami-reviewer[bot]`, the app whose approval counts.
`nami-agent[bot]` is the agents' own app: nothing it writes is an approval or a code owner's
decision.

- **It runs `main`'s workflow and prompt, never the PR's.** A PR that changes the review gets no
  benefit from its own change. Plan for one maintainer step on such PRs.
- **It is stateless:** each run re-reviews the whole PR, so new findings can appear in each
  round. Hence the round cap (`delegation.md`).
- **It skips drafts.** That's why there is the draft toggle: open drafts, review locally, then
  `gh pr ready`.
- **It settles a thread** when the head fixes it, when a reply shows the finding is wrong, or
  when a code owner decides on the PR (ADR-20261129-1954):
  - in a reply on any of its threads, a top-level comment, or a review body;
  - it ignores everyone else's text, including the agents' bot saying "the maintainer agreed".

  A decision given only in chat with you doesn't count.
- **Never resolve the bot's threads yourself,** and ask the maintainer not to: reply instead.
  A code owner's resolution counts, except on a PR they opened (ADR-20261129-2029).
- **A reply starts no run.** After the maintainer replies, re-run the latest `review` run for
  that head, at most once per head (AGENTS.md): no push needed.
- **"No verdict" approves nothing.** Re-run once. If it fails again, run a local `/review-pr` and
  ask for the code owner's review (AGENTS.md).
- **Expect it to block** an ADR filed as the wrong kind (its prompt, `review-pr/ci.md`, says
  so). It has also blocked, in practice, PRs that narrowed a recorded maintainer decision and a
  PR that bundled several issues (ADR-0021). Get the maintainer's words on the PR first, or
  avoid the case.

## Merge queue

- **Queue with `gh pr merge <n> --match-head-commit <full sha>`.** `main` is squash-only, and
  the queue sets the method.
  - If gh fails with "Something went wrong", use the GraphQL `enqueuePullRequest` mutation with
    `expectedHeadOid`.
- **Rule-path PRs that touch the same files invalidate each other in the queue.** The
  ratchet's carried evidence fails with "another rule-path diff". You set their order: one at a
  time. The next one merges `main` and pushes, which dismisses its approvals, so it waits for
  the bot's approval of the new head, and the maintainer's if AGENTS.md requires it, before
  it is queued again. The queue order is yours to decide.
- **A queue ejection from GitHub's artifact egress limit** (HTTP 503) is not the PR's fault:
  queue it again, with no push.
- **A test failure in the queue is a bug, never a flake to retry** (ADR-0009). The queue
  files one issue per failed merge group. Have an agent fix it before the PR is queued again.
- **Squash merges never put branch commits on `main`.** `git branch -d` refuses a
  squash-merged branch, because git does not see it as merged. Anything that must name a
  merged commit is a follow-up.

## CI runs

- **Re-running a `pull_request` run reuses its old test merge.** A fix that landed on `main`
  since is not picked up. Merge `main` in, or use `gh pr update-branch`.
- **Re-run, never cancel** (ADR-0023). Re-run only the latest run of a workflow, when its
  failure's cause is gone, and a `review` run at most once per head.
- **All agents share the bot's rate limits.** A runaway GraphQL loop in one agent once used up
  the limit for every session until it reset.
  - During that time `gh pr view`, `gh pr checks`, `gh pr merge`, `gh pr ready` and other
    GraphQL calls fail with "API rate limit exceeded for installation". That is not a real
    failure, so nobody should change code or give up because of it.
  - Tell every running agent the reset time and to wait in the foreground until then. REST
    calls (`gh api repos/...`, `gh run view`) still work meanwhile.
  - Agents never paginate GraphQL in a loop without checking that the cursor advances.
- **`ratchet` doesn't re-check by itself after threads are resolved.** Re-run the latest
  `guardrails` run.
- **The ratchet that judges a PR is `main`'s.** A bug in it is fixed by a separate PR that lands
  first, never by the PR it blocks.
- **CI colours its output, local runs don't.** A local ratchet pass doesn't prove that CI's
  parsers pass. Reproduce with `CARGO_TERM_COLOR=always`.
- **Post-merge runs on `main` include jobs that PRs don't run,** such as the macOS gate. Watch
  `main` after a batch of merges, and especially after an admin bypass.

## Admin bypass and settings

- **The admin bypass is the maintainer's, and a last resort,** for the uses ADR-0022 and the
  ADRs name, such as retiring a rule, which fails `ratchet` by design. When a PR seems to need
  it for any other reason, look for a fix first, such as landing a separate PR that fixes the
  judge. If you still recommend the bypass, give the maintainer the reason and the
  alternative. Never make it the default.
- **Settings, rulesets, secrets, environments and apps are the maintainer's.**
  - Give click-through steps with direct links.
  - Create an environment before the merge of a workflow that names it: GitHub creates a
    missing one with no branch rule.
- **The agents' token can't see some settings,** such as a ruleset's bypass list, variables or
  secrets. Check what you can, and ask the maintainer to look at the rest.
