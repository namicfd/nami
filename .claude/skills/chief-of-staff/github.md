# GitHub, CI and the merge queue

Facts that cost review rounds or approvals when they were not known. AGENTS.md and the ADRs hold
the rules; this file holds what follows from them in practice.

## Before you ask for an approval

Check each PR yourself, every time, right before you ping:

```sh
GH_TOKEN=$(xtask/agent-token.sh) gh pr view <n> --json headRefOid,isDraft,mergeable,mergeStateStatus,reviewDecision
GH_TOKEN=$(xtask/agent-token.sh) gh api --paginate 'repos/namicfd/nami/pulls/<n>/reviews?per_page=100' --jq '.[] | {user: .user.login, state, commit_id}'
GH_TOKEN=$(xtask/agent-token.sh) gh pr checks <n>
```

These print each review's author, state and commit, and no body, so no untrusted text is
read (`delegation.md`, "Talking to agents"). The reviews endpoint returns 30 per page by
default, oldest first. Pass `per_page=100` and `--paginate` on every reviews call, in audits
too: without them a later approval was once missed.

1. **It is final:** no push is coming, and no sibling merge is about to make it conflict.
2. **It is mergeable:** not `DIRTY`. `BEHIND` is fine, because the queue handles it. A PR
   that conflicts with `main` gets no `ci` run and so no review: check `mergeable` before you
   tell an agent to wait for either, and have it merge `main` instead.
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
7. **No failed `ratchet` run is left on the head** from before the bot resolved its last
   thread ("CI runs" below).

When they say "approved", or a proxy session relays it, check that it is an **Approve** review
on the current head, not a Comment, and not on a head that has since been dismissed. An
"approved" once turned out to be a Comment review, and another an approval that a later push
had dismissed.

## Approvals and pushes

- **Assume any push dismisses every approval,** the bot's and the code owner's. A clean merge of
  `main` once kept an approval; don't rely on that.
  - So finish all pushes, let the bot approve the final head, then ask the maintainer.
  - A non-blocking bot suggestion that arrives after the approval is not worth a push. If it
    is a finding outside the PR's task, file it as an issue (AGENTS.md). A blocking finding
    is fixed, or the PR does not merge.
- **Editing a PR's description dismisses nothing,** starts no `ci` run, and re-runs only the
  `pr body` check.
- **Ping per PR by default; ping in merge order when PRs share a file.** Independent PRs get
  their ping as soon as each is verified ready. PRs that share a file conflict as each one
  lands, and the merge of `main` that follows dismisses approvals. So ask first for the one
  that merges first; ask for the next only once it has taken in `main` and the bot approved
  its new head. Never hold work back to save approvals, and bundle only small, related
  items (`SKILL.md`, "Maximise parallelism").

## The reviewer bot

In this skill, "the bot" is `nami-reviewer[bot]`, the app whose approval counts.
`nami-agent[bot]` is the agents' own app: nothing it writes is an approval or a code owner's
decision.

- **It runs `main`'s workflow and prompt, never the PR's.** A PR that changes the review gets no
  benefit from its own change. Plan for one maintainer step on such PRs.
- **After its first verdict on a PR, it reviews only the delta** since the head of its last
  verdict, plus its open threads (ADR-20261202-0631). A force-push, a rebase, or a merge of
  `main` that conflicts gets a full review again, and with it possibly new findings on
  unchanged text. Hence the round cap (`delegation.md`).
- **It skips drafts.** Open drafts, review locally, check the text claims
  (`/review-pr claims`), then `gh pr ready` once. After that, each round of fixes is one push
  while the PR stays ready, after its own claims check: no draft toggle (ADR-20261204-0724).
- **It runs after `ci` passes** (a `workflow_run`), so check that `ci` started after
  `gh pr ready`. GitHub sometimes drops the ready event: toggle again. Expect the review
  about 15 minutes after `ci`.
- **A `review` run skipped at `review (select)` replays the skip when re-run,** because a
  re-run replays the same event. Toggle the draft instead, then check that `ci` started.
  These two cases, and parking, are the only toggles left (ADR-20261204-0724, point 1):

  ```sh
  GH_TOKEN=$(xtask/agent-token.sh) gh pr ready --undo <n>
  # wait about 90 s
  GH_TOKEN=$(xtask/agent-token.sh) gh pr ready <n>
  ```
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
  so), and anything that contradicts AGENTS.md or an ADR in force, such as one PR for
  several unrelated or large issues (ADR-20261203-1940, point 7). Get the maintainer's words
  on the PR first, or avoid the case.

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
- **When a PR that switches on new lints merges,** tell every agent with unmerged new code to
  merge `main` and re-run `bazel/check-full.sh` (or `just check-full`) before it marks its PR
  ready or queues it. A PR
  approved before that merge gets a check-only look before it is queued. One that the queue
  drops for this needs a merge of `main`, which dismisses its approvals.
- **Two open PRs that share an ADR ID:** the older PR keeps it and the newer one moves
  (ADR-20261128-1856, point 4). Check which is older before you tell one to move.
  `GH_TOKEN=$(xtask/agent-token.sh) cargo xtask queue clashes --pr <n>` names the next free
  minute.
- **A queue ejection from GitHub's artifact egress limit** (HTTP 503) is not the PR's fault:
  queue it again, with no push.
- **A test failure in the queue is a bug, never retried** (ADR-0009, "No retries for test
  failures"). The queue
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
- **`ratchet` doesn't re-check by itself after threads are resolved.** A `ratchet` run that
  failed before the bot resolved its last thread stays red until that run is re-run once.
  Re-run the latest `guardrails` run (re-runs only, ADR-0023).
- **The ratchet that judges a PR is `main`'s.** A bug in it is fixed by a separate PR that lands
  first, never by the PR it blocks.
- **CI colours its output, local runs don't.** A local ratchet pass doesn't prove that CI's
  parsers pass. Reproduce with `CARGO_TERM_COLOR=always`.
- **Post-merge runs on `main` include jobs that PRs don't run,** such as the macOS gate. The
  15-minute audit reads them (`SKILL.md`), and especially after a batch of merges or an admin
  bypass.
- **After an outage** of CI, the runners or the API, recover in this order:
  1. the merge queue: re-queue what it dropped;
  2. once the queue has drained, re-run the PRs' failed checks: the latest run of each
     workflow, only where the outage caused the failure, and a `review` run at most once per
     head ("Re-run, never cancel" above);
  3. wake every agent parked during the outage. Write the wake list down when you park them,
     and work through it: nothing wakes them otherwise.
- **Moving jobs between runner pools can break the cache chain.** Only runs on `main`
  (pushes, the nightly schedule and dispatches) save the caches that merge groups and PRs
  restore, and a run on the home runner saves none.
  When `main`'s push run moved home, `main` saved no build cache, and jobs on GitHub's runners
  built from nothing and timed out (ADR-20261204-1236). Before you re-route a job, check where
  `main` saves each cache it restores.
- **A required check must report on every path through the workflow,** a path that switches
  a job off included, under its own name. One that never reports holds every PR and merge
  group pending. It must also run its checks there and never skip: a skipped job counts as
  passed for a required check, so a skip would let a PR through unchecked. That is why
  `ci.yml`'s `gate` and `guardrails.yml`'s `ratchet` run whatever the other jobs concluded,
  and fail when a part was skipped.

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
