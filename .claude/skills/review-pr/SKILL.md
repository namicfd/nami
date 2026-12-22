---
name: review-pr
description: AI review of a nami pull request (ADR-0008). Runs the tigerstyle-reviewer and numerics-verifier subagents on the PR in parallel, checks their findings, and posts one review as nami-agent[bot] with every blocking finding as an inline thread that must be resolved before merge. Use with a PR number, in a session that did not write the PR. With `claims`, the PR's author runs a light check of the text claims of their own change before a paid CI review, and nothing is posted.
---

# Review a pull request

Usage: `/review-pr <number> [full]`, or `/review-pr claims [<base>]` for the author's check of text claims ("Claims check" below). A PR's first local round is a full review; each later one reviews only the change since the previous one ("Rounds" below, ADR-20261217-1057).

This review is the AI half of ADR-0008, run locally. It never approves, merges or pushes. Only the PR's author fixes things, and only a human approves protected paths.

- **This review comes first, the CI review last.** Run this skill on the draft PR until it finds nothing blocking, each round after the first on the change since the previous one ("Rounds" below); it runs on the subscription, not on API money. Then the author checks the text claims ("Claims check" below), marks the PR ready, and `.github/workflows/review.yml` runs the same reviewers in CI when the PR is marked ready, and again on each later push while it stays ready, and posts as `nami-reviewer[bot]`, whose approval of the head is what lets a PR merge (#59). Its lead follows `ci.md` in this directory, which is this skill's steps 3, 4 and 6 for CI. Use `/review-pr <n> full` also when the CI review gives no verdict twice, or when the maintainer asks for a second opinion. Its review, by `nami-agent[bot]`, approves nothing, so a PR that the CI review gives no verdict on then also needs the code owner's approval.

- **Fresh session.** Run it in a session that did not write the change (the `claims` mode is the exception: its checker is a fresh subagent). A reviewer that shares the author's context tends to agree with it.
- **Blocking findings** become inline review threads. The `main` ruleset requires every conversation to be resolved before merge, so they block the merge queue until they are fixed.

## 1. Act as the bot

Every `gh` call in this skill runs as `nami-agent[bot]`, never as the maintainer. Shell state does not carry over between commands, so prefix each one:

```sh
GH_TOKEN=$(cargo run -q --locked -p agent-token) gh ...
```

If `cargo run -q --locked -p agent-token` fails, there is no key on this machine (`docs/operations/github-setup.md`). Stop and say so; do not fall back to the user's account.

## 2. Collect the PR

First fix the worktree's path, once. Run `git rev-parse --show-toplevel` in the session's own checkout or worktree, where the session started, not inside a review worktree. `<wt>` below stands for the absolute path `<that output>/.claude/worktrees/review-<n>-head`: write it out in full, in this step and in step 7, because shell state does not carry over between commands.

```sh
GH_TOKEN=$(cargo run -q --locked -p agent-token) gh pr view <n> --json number,title,body,headRefName,headRefOid,baseRefOid,files,isDraft
```

Clear a leftover of an earlier run, then read its result before you go on. On a first run it fails with `is not a working tree`, which is expected (see below):

```sh
git worktree remove --force "<wt>"
```

Clear the reviewers' scratch worktrees (step 3) the same way, each run on its own, read like the one above: a stopped run can leave them behind too.

```sh
git worktree remove --force "<wt>-tigerstyle-reviewer-scratch"
```

```sh
git worktree remove --force "<wt>-numerics-verifier-scratch"
```

```sh
git fetch --quiet origin "+pull/<n>/head:refs/nami/review/<n>" &&
  git worktree add --detach "<wt>" "refs/nami/review/<n>" &&
  test "$(git -C "<wt>" rev-parse HEAD)" = "<headRefOid>"
```

- The worktree goes under the `.claude/worktrees/` of the checkout or worktree the session runs in, never under `$TMPDIR`: the agent sandbox leaves `TMPDIR` unset (#91), and worktrees live inside the checkout, because one made elsewhere under `$HOME` vanishes with the session (ADR-0032, Consequences). That directory is gitignored.
- That path outlives the session, so a run that stopped before step 7 leaves its worktree and ref behind. The `git worktree remove --force` clears such a leftover, also when only its registration is left, and the `+` in the fetch lets a force-pushed head replace the old ref. On a first run the removal fails with `is not a working tree`, which means that no worktree is registered at `<wt>`: go on if `<wt>` does not exist. If the directory is still there, the error shows that nothing is registered at it: another session's `git worktree prune`, which the sandbox hid the directory from, deregistered it (see below). Look at it with `ls -la "<wt>"`; it is a leftover of this checkout, which no other session uses, so delete it with `rm -rf "<wt>"` and go on. Any other error means the leftover is still there: stop and report it. Never run `git worktree prune` here: the sandbox hides other sessions' worktrees, so a prune deregisters them while they are in use.
- One run of this skill per PR per repository: the checkout and all its linked worktrees share the ref `refs/nami/review/<n>`, which a second run's fetch would overwrite, and a second run from the same checkout would remove the first one's worktree. The `&&` keeps a failed fetch from reviewing a stale ref. If the fetch or the `worktree add` fails, its error shows: stop and report it. Once both succeeded, the `test` checks that the fetched head is the `headRefOid` that step 5 posts as `commit_id`: if it fails then, the author pushed in between, so run this step again from `gh pr view`.
- A review worktree holds the PR's head, including its `xtask/`, `build.rs`, `justfile` and `.claude/`: code in the checkout that may later run as the maintainer outside the sandbox (ADR-0032, point 2). Only this run's reviewers use it, inside the sandbox. Never run anything from inside one that an interrupted run left behind: clear it. `git worktree list` shows the leftovers, but it reads the registry that every checkout of the repository shares, so it also lists other sessions' live review worktrees, some of them nested deeper inside your own checkout (`.claude/worktrees/<their worktree>/.claude/worktrees/review-<m>-head`). Clear only a path that is exactly `<that output>/.claude/worktrees/review-<m>-head`, or that followed by `-tigerstyle-reviewer-scratch` or `-numerics-verifier-scratch`, directly under your own `.claude/worktrees/`, which only your session uses (a checkout is never shared between sessions, `.claude/skills/chief-of-staff/delegation.md`): remove each with `git worktree remove --force <path>`, then delete its ref with `git update-ref -d refs/nami/review/<m>`. Never remove any other.
- Find this run's round and scope now ("Rounds" below), with the worktree's fetched history.
- Drafts are reviewed: this local review is how a draft gets to clean before it is marked ready (AGENTS.md, "Done means"; "Rounds" below). The CI review then runs once, on the ready PR.
- If the branch is `task/<id>` and a plan on `main` defines `<id>`, find the task's `### <id>` section in `docs/exec-plans/active/*/plan.md` (in the worktree) and its `owner_paths` in `tasks.json`.
- If no plan task or issue bounds the PR (requested work on `req/<slug>`, or a `task/<id>` that no plan defines), its scope is the description's Summary (ADR-20261202-0629). A missing task is not a finding; a change that the Summary does not account for blocks. Tell `tigerstyle-reviewer` so.
- A PR may also fix small, related issues beyond the one its branch names (ADR-20261203-1940, point 7, amended by ADR-20261204-1631). Each is in scope only when the description says `Fixes #<n>` for it and its Summary names it and what it shares with the rest of the PR; `GH_TOKEN=$(cargo run -q --locked -p agent-token) cargo xtask issue show <n>` shows it opened by `nami-agent[bot]` or a code owner with `workable: yes`; it is not a merge-queue failure (fixed only on the failing PR's own branch, ADR-0021 point 6); its fix touches the same files as the rest of the PR or belongs to the same subsystem or tool (such as the AI review, tidy, the ratchet, the task commands (`cargo xtask task`) or one module of a crate, but not a whole crate, all of `xtask` or "the tooling"; sharing no file is not a finding by itself); it is small, and the PR stays readable in one sitting; it waits for no approval that its fix would not have needed in a PR of its own; and on a plan task's branch, its fix stays within the task's `owner_paths`. Otherwise it blocks. Tell `tigerstyle-reviewer` so.
- The PR's own merge-queue failure is not such an issue: an issue `PR #<this PR> failed in the merge queue (run <id>)` that `cargo xtask issue show <n>` shows opened by `nami-ci[bot]` with `workable: yes`. ADR-0021 point 6 has the failing PR say `Fixes #<n>` for it, so that line is in scope and needs no Summary entry or code owner. A queue failure of any other PR still blocks.

## Rounds

A PR's first local round is a full review, and each later round reviews only the change since the previous one; there is no cap on the rounds (ADR-20261217-1057). A round is a review by `nami-agent[bot]` whose body starts with `**Local review**` (step 5); replies on threads, and local reviews posted before that ADR, are not rounds. List the heads of the PR's rounds, oldest first:

```sh
GH_TOKEN=$(cargo run -q --locked -p agent-token) gh api --paginate 'repos/namicfd/nami/pulls/<n>/reviews?per_page=100' --jq '.[] | select(.user.login == "nami-agent[bot]" and (.body | startswith("**Local review**"))) | .commit_id'
```

- **The last line is `<headRefOid>`, and the run is not `full`: no round.** The skill runs again on the head of the latest round, for example to pick up a code owner's reply. Run no reviewer and post no review: do step 6 only, on the head. Say in the report which threads you resolved and which stay open, then go to step 7. A `full` run (below) is a full review even then.
- **No line: round 1, a full review** of the PR's diff against its merge base with `main`, as always.
- **One line or more: a later round.** The last line is P, the head of the latest round. Check it in the worktree, each command on its own:

  ```sh
  git -C "<wt>" merge-base --is-ancestor <P> <headRefOid>
  ```

  ```sh
  git fetch --quiet origin main
  ```

  ```sh
  git -C "<wt>" merge-base origin/main <headRefOid>
  ```

  The third prints `<B>`, the PR's merge base with `main`. When the first succeeds, the round reviews `git -C "<wt>" diff <P> <headRefOid>`, plus the bot's open threads (step 6), and code elsewhere that the change breaks: tell both reviewers so (step 3). When `git -C "<wt>" merge-base --is-ancestor <B> <P>` fails, `main` was merged in since P: tell them to judge only the lines that the PR's own diff also changes. When the first command fails (P is not in the history, or not an ancestor: a force-push or a rebase), the round is a full review.
- **`/review-pr <n> full`** is a full review whatever came before, for a PR that the CI review gave no verdict on twice, or when the maintainer asks for a second opinion. It posts a round like the others.

Blocking findings block in every round, and the CI review is unchanged: its first verdict is a full review of the PR (ADR-20261202-0631).

## 3. Run both reviewers in parallel

Start `tigerstyle-reviewer` and `numerics-verifier` in the same message, so they run concurrently. Give each one:
- the PR number and title, and the PR description;
- the worktree path, and the base commit (`baseRefOid`);
- the task section and owner paths, if any;
- the list of changed files;
- the round's scope ("Rounds" above): the whole PR, or the change since the latest round's head P,
  with that head, the bot's open threads and the rule of a delta review (what the change adds,
  removes or changes, and code elsewhere that it breaks; no point on code or text that the
  change neither touches nor breaks). After a merge of `main`, also that they judge only the
  lines that the PR's own diff, `git -C "<wt>" diff <B> <headRefOid>`, changes too.

Do not pass on your own opinion of the change. Each reviewer forms its own.

Both reviewers build and run in the same worktree and `target/` at once, so a file one of them changes there can make the other's runs fail. Each definition says never to change a file in it and to try patches only in a scratch worktree of its own, `<wt>-<reviewer>-scratch`, beside `<wt>` rather than inside it, so that tree walks in `<wt>` (such as `cargo xtask test-integrity`) do not read it. When you verify a finding (step 4) that rests on a failed run, repeat the run yourself in `<wt>` after both reviewers have finished, and run `git -C "<wt>" status --short` first: it must print nothing.

Run `numerics-verifier` whenever any of these changed:
- files under `crates/`;
- reference data;
- `tools/`.

Otherwise skip it, and say so in the review body.

## 4. Check the findings

Each reviewer ends with a `FINDINGS … END` block. Before posting anything:

1. **Verify each finding yourself.** Open the file at that line and confirm the problem is real and correctly described. Drop findings that do not hold up, and say in the review body how many you dropped.
2. **Merge duplicates** that both reviewers report.
3. **Weigh evasion routes** (ADR-20261202-1638). A route round a check is deliberate when it needs an act whose only purpose is to defeat the check, which no agent doing its task would take by accident: a symlink that points a path rule at another file, a banned string assembled at run time, a check's name or `cfg` assembled from parts, an unusual `build.rs`, an exotic Cargo or YAML feature, a path that points out of the tree a check walks, input made so that two parsers disagree. Judge the route, not where it ends: if an ordinary change could reach the same unchecked place without such an act (a common spelling the rule does not match, a file that an ordinary change writes where the rule does not look, a usual Cargo or YAML form the parser misreads), that is an honest-mistake gap: a separate finding, which blocks.
   - **A hypothetical route is a suggestion:** a deliberate route that the diff neither takes nor adds the construct of, such as "a later PR could bypass this by X". Name the route; the suggestion may propose a follow-up issue.
   - **A route present in the diff blocks, as possible guardrail evasion:** the diff takes such a route, so that its code gets past a check by it, whether the construct is new or already on `main`; or the diff adds such a construct, such as an added symlink, a Miri or `cfg` check assembled from parts, an unusual `build.rs`, a path pointing out of the walked tree, or a test skipped by a new route. The comment starts `**Blocking** (<reviewer>, possible guardrail evasion)`, names the construct and the check, and says that a code owner decides unless the head stops taking or adding it. This holds on every PR, rule-path ones included.
   - **Still blocking, as before:** a PR that weakens, narrows, silences or removes a check, which needs a policy ADR and the maintainer; and a route that lets external input reach or steer an agent, a review or CI: issues and comments by authors that ADR-0021 does not trust, or a fork's PR (ADR-20261129-0635, ADR-0023).
   - **A `gamma` row raised by the new reasoned skips is no loosening** (ADR-20261217-1032): in a fix for nightly survivors, a file's `gamma` row of `xtask/expect-budget.txt` and the total may rise by exactly the reasoned cargo-gamma directives, such as `gamma::skip`, it adds there, which `base gate` accepts. Block a skip that is not listed under Rule changes with its reason, a reason that does not hold, or a reshape of live code (ADR-20261215-1734, points 2 and 3).
   - **Ask for no extra machinery** (ADR-20261204-1959; AGENTS.md, "Be pragmatic"). Do not ask for a quiet skip, a shadow or side-by-side run, a trial period or an extra toggle to soften a failure, or for a new expensive check on every PR: drop a suggestion that only asks for one, and drop that request from a finding. A PR that adds such machinery gets a finding that asks for the simpler design: let it fail hard, with one plain switch or fallback back, or run the expensive check less often than on every PR (the ADR's points 2 and 5). A PR that runs old and new side by side, or falls back to the old path automatically, gets that finding whatever its reason, GitHub's runners included: switch over, with one switch back that a person flips (ADR-20261205-0442 defines old and new and its exceptions). The blocking cases above are unchanged (ADR-20261204-1959's point 8): failing hard means a check fires, never that one is silenced, so a skip or toggle that silences a check, weakens it or skips a test still blocks, and a finding that is a blocking case still blocks whatever its fix.
4. **Check each ADR that the PR adds, moves, changes or deletes.** Its kind, in `docs/decisions/` (ADR-20261129-0742): one that decides policy (review, merging, CI, protected paths, the rules and checks, the agents' workflow, or anything else that could loosen a safeguard), or that a change gives policy, belongs in `docs/design/`: that is a blocking finding. An ADR on `main`, in either directory, is edited in place, and a new ADR is only for a new decision (ADR-20261222-1352). An edit blocks when, in the whole PR, its header gains no `- Changed: YYYY-MM-DD, #<pull request>, ruled by <who>: <what changed>` line, when that line is not true (this PR's number; `the maintainer` for every policy ADR, and for a technical one only if the PR says where they ruled, otherwise `the review`), when the ADR then contradicts itself, or when a technical ADR then contradicts a policy ADR. Three edits need no line: a `Superseded by` line; a repaired link or citation that leaves the meaning as it was (one that changes what binds, such as a new ADR in an `- Amends:` line, needs the line); and a mechanical change that is applied to every ADR and recorded in the ADR that makes it. Deleting an ADR blocks too: one whose decision is replaced or withdrawn is superseded instead.
5. **Place each blocking finding on a line of the diff.** GitHub only accepts inline comments on lines inside the PR's hunks (`gh pr diff <n>`). If a finding points elsewhere, attach it to the nearest changed line in the same file, or else to the first changed line of the PR, and name the real location in the comment.

## 5. Post one review

Write the review as JSON, then post it:

```json
{
  "commit_id": "<headRefOid>",
  "event": "COMMENT",
  "body": "<summary>",
  "comments": [
    { "path": "crates/kernels/src/flux.rs", "line": 42, "side": "RIGHT",
      "body": "**Blocking** (numerics-verifier): …" }
  ]
}
```

```sh
GH_TOKEN=$(cargo run -q --locked -p agent-token) gh api "repos/{owner}/{repo}/pulls/<n>/reviews" --method POST --input review.json
```

- **Event:** always `COMMENT`; never `APPROVE` or `REQUEST_CHANGES`. The open threads are what block.
- **Each comment:** starts with `**Blocking**` and names the reviewer, then says what is wrong, why it matters, and what would fix it.
- **The body** starts with `**Local review**` and the round, such as
  `**Local review** (round 2, the change since <P>)`: that start is how a later run finds the
  rounds ("Rounds" above). It has:
  - one line on what was reviewed, and its scope;
  - which reviewers ran;
  - the suggestions, as a list, which are non-blocking and not threads;
  - how many findings were dropped as unconfirmed.

  With no blocking findings, the body says so plainly.

## 6. Re-review after fixes

When the author has pushed fixes, run this skill again on the same PR: the new round reviews the change since the previous one ("Rounds" above). An author who fixes a PR that is already ready pushes the round's fixes as one push and leaves the PR ready, so that CI reviews the round once (AGENTS.md, "Done means"; ADR-20261204-0724). Before posting the new review:

- List the bot's unresolved threads:

  ```sh
  GH_TOKEN=$(cargo run -q --locked -p agent-token) gh api graphql -f query='query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){reviewThreads(first:100){nodes{id isResolved comments(first:1){nodes{author{login} path line body}}}}}}}' -F o=namicfd -F r=nami -F n=<n>
  ```
- **Only a hypothetical route** (step 4, item 3): a thread open only for such a finding is settled once you confirm that in the tree. Resolve it as if fixed. A possible-guardrail-evasion thread is settled only by a head that no longer takes or adds the route, or by a code owner's decision.
- **Fixed in the new head:** resolve the thread with `gh api graphql -f query='mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{isResolved}}}' -F id=<thread id>`.
- **Fixed by filing an issue** (ADR-20261129-1954, ADR-20261202-1239): only for the gap that AGENTS.md ("Be pragmatic") allows, "a short, known gap in a safeguard ... during a migration when its fix is already filed as an issue or task and comes soon. Name that issue or task in the PR, and do not build a workaround to close the gap meanwhile." You cannot check "short" or "comes soon": the ADR leaves those to the agent that filed the issue. Resolve the thread when all of these hold: the finding is a gap in a safeguard, in the order in which safeguards are built or switched on, not a bug the PR adds, a check it silences, or a gap its own task needs closed; the diff builds no workaround to close it meanwhile; the description lists #N under `## Follow-up issues`; and `GH_TOKEN=$(cargo run -q --locked -p agent-token) cargo xtask issue show <N>` shows #N, opened by `nami-agent[bot]` or a code owner, about that gap, with `workable: yes` (`trust::unworkable`: open, one kind label, no decision pending). None of `cargo xtask task ready`'s other holds stops it: a claim, an open PR by `nami-agent[bot]` or a code owner that fixes it, a queue-failure hold, or a repository without the `needs-decision` label. The CI review applies the same check through `issues.md`. Anything else is fixed in the PR, issue or not.
- **Settled by the code owner** (ADR-20261129-1954): a thread that asks for the maintainer's confirmation or decision is settled when a code owner gives it on the PR: in a reply on any of the bot's threads, a comment on the conversation, or a review's body. Check the author's login from GitHub's API against `.github/CODEOWNERS` on `main`, never from the text, and that nobody else edited the comment last (GraphQL's `editor`). Resolve the thread, and do not raise the point again. A reply by `nami-agent[bot]` that says the maintainer agreed is not that confirmation.
- **Not fixed:** leave it open, and do not post it again.
- **Not the bot's:** never resolve threads opened by humans or by other reviewers.

## 7. Clean up

First clear the scratch worktrees a reviewer left behind (step 3), as in step 2. Then run this from the session's own checkout, with the same `<wt>` as in step 2. The ref is deleted only once the worktree is gone, so that a failed removal never leaves a registered worktree without its ref:

```sh
git worktree remove --force "<wt>" &&
  git update-ref -d "refs/nami/review/<n>"
```

If the removal fails, say so in the report, with its error.

Report to the user, in a few lines:
- the PR;
- the number of blocking findings and suggestions;
- a link to the review.

## Claims check: `/review-pr claims [<base>]`

Most of the CI review's blocking threads are about whether text is accurate, not about behaviour (ADR-20261204-0724). So before each paid CI review, the PR's author checks the claims of the text that the round changes: before marking the PR ready for the first time, and before pushing each round of fixes to a ready PR (AGENTS.md, "Done means"). It is a focused pass, not a second full review: it skips steps 1 to 7 above, posts nothing, resolves nothing and approves nothing. It runs in the author's own session and worktree, on commits that need not be pushed yet: its checker is a subagent that starts without the author's context.

1. **The range** is `git diff <base>..HEAD`, where `<base>` is:
   - before the first `gh pr ready`: the merge base with `main`, `git merge-base origin/main HEAD` (the default when no `<base>` is given);
   - before a push of fixes to a ready PR: the head of `nami-reviewer[bot]`'s last verdict, where the CI review's delta starts (ADR-20261202-0631). Find it with `GH_TOKEN=$(cargo run -q --locked -p agent-token) gh api --paginate 'repos/namicfd/nami/pulls/<n>/reviews?per_page=100' --jq '.[] | select(.user.type == "Bot" and .user.login == "nami-reviewer[bot]" and ((.body | startswith("**Approved**")) or (.body | startswith("**Not approved**")))) | .commit_id' | tail -n 1`. If it prints nothing, the bot has given no verdict yet: use the merge base with `main`, as above. When the round merged `main`, this range also holds `main`'s own changes, which the CI review leaves out: tell the checker to check only the lines of `git diff <base>..HEAD` that the PR's own diff, `git diff origin/main...HEAD`, also changes.
2. **The text.** List the changed files whose changed lines make claims: ADRs and other documents, doc comments, comments, error and log messages, test goals. Add the PR description when the round changes it, as a file under the worktree's `target/`, which is gitignored, so that the fix step cannot commit it.
3. **One checker.** Start one `tigerstyle-reviewer`, in the foreground. Give it the worktree path, `<base>`, the files from step 2 and the description's file, and this focus in your own words: list each claim that the changed text makes about the code, its behaviour, files, commands, other documents and ADRs, numbers, dates and decisions; check each one against the tree and its history; report only the claims that do not hold, each with its file and line, the claim, and what the tree says instead; review nothing else (no style, design or scope). Do not pass on your own opinion of the change.
4. **Fix.** Open each reported claim at its line and confirm it yourself. Fix the text, or the code where the text says what was meant, for each claim that is wrong, and commit. One run per round: run it again only when the fixes make new claims.
