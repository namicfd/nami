---
name: review-pr
description: The local AI review of a nami pull request (ADR-20261222-1459), which the PR's author runs in the session that wrote it, before marking the PR ready. Starts the tigerstyle-reviewer and numerics-verifier subagents fresh, with a fixed prompt that names the diff and the goal and holds nothing of the author's reasoning; the author then fixes what they find. It approves nothing and opens no thread on GitHub. Use with a PR number. With `claims`, one subagent checks the text claims of the whole change, once per PR.
---

# Review your own pull request

Usage: `/review-pr <n>` on your draft PR, `/review-pr <n> full` for a full review whatever came before, and `/review-pr claims` for the check of text claims ("Claims check" below).

You are the PR's author, and the reviewers are not: each is a fresh subagent that starts without your conversation. A reviewer that shares the author's reasoning tends to agree with it, so what you send them is fixed (step 2).

- **The order** (AGENTS.md, "Done means"): run this skill on the draft until a round leaves no blocking finding, run `/review-pr claims` once, push, and mark the PR ready yourself. No other session has a part in it.
- **It gates nothing.** The CI review (`.github/workflows/review.yml`, #59) reads the whole PR for itself, does not count this review as evidence, and gives the approval that lets a PR merge. A finding that you wave away here costs a paid CI round there, or merges if CI misses it too.
- **It posts no review and no thread on GitHub.** You post findings as a comment, for the code owner, in two cases only: one that a second reviewer upheld and you still dispute ("Rounds"), and a PR that the CI review gives no verdict on ("No CI verdict").

## 1. Collect the PR

Commit your work first: the reviewers read `HEAD`, and `git status --short` must print nothing. The commits need not be pushed. Shell state does not carry over between commands, so write these values out in full wherever they appear below:

- `<n>`: the PR's number. With `claims`, which takes none, it is that of your branch's PR.
- `<wt>`: your worktree, `git rev-parse --show-toplevel`.
- `<base>`: run `git fetch --quiet origin main`, then `git merge-base origin/main HEAD`.
- `<scratch>`: `<wt>/.claude/worktrees/<reviewer>-scratch`, one per reviewer. It lies inside your own worktree, where it is gitignored: a path beside the worktree is on the sandbox's tmpfs, in memory, and vanishes with the session (ADR-0032, Consequences). `test-integrity` reads what is there, so do not run it on `<wt>` while a scratch copy exists.
- `<goal>`, by the PR's branch:
  - `task/<id>`, where a plan on `main` defines `<id>`: ``the section `### <id>` of docs/exec-plans/active/<plan>/plan.md, and the task's `owner_paths` in tasks.json beside it``;
  - `task/issue-<m>`: `issue #<m>, as cargo xtask issue show <m> prints it`;
  - anything else, such as requested work on `req/<slug>`: `the Summary of the description` (ADR-20261202-0629).

Write the description, as GitHub has it, to a file under `target/`, which is gitignored:

```sh
mkdir -p "<wt>/target/review-pr" && GH_TOKEN=$(cargo run -q --locked -p agent-token) gh pr view <n> --json title,body --jq '"# " + .title + "\n\n" + .body' > "<wt>/target/review-pr/pr.md"
```

Save the review's own rules, `ci.md` and the reviewers' definitions, as they are at `<base>`, so that a PR cannot change how it is reviewed. AGENTS.md, the style guide and the ADRs are read in the PR's tree, as in CI.

```sh
mkdir -p "<wt>/target/review-pr/rules" &&
  git show "<base>:.claude/skills/review-pr/ci.md" > "<wt>/target/review-pr/rules/ci.md" &&
  git show "<base>:.claude/agents/tigerstyle-reviewer.md" > "<wt>/target/review-pr/rules/tigerstyle-reviewer.md" &&
  git show "<base>:.claude/agents/numerics-verifier.md" > "<wt>/target/review-pr/rules/numerics-verifier.md"
```

For the same reason, when the PR changes this skill, follow it as `git show "<base>:.claude/skills/review-pr/SKILL.md"` prints it.

If `agent-token` fails, there is no key on this machine (`docs/operations/github-setup.md`): stop and say so. Never fall back to the user's account.

If a stopped run left a scratch copy behind (`git worktree list` shows it at `<scratch>`), remove it with `git worktree remove --force "<scratch>"`. Never run `git worktree prune`: the sandbox hides other sessions' worktrees, so a prune deregisters them while they are in use.

## 2. Run the reviewers

Start the reviewers in one message, so that they run concurrently, in the foreground:

- `tigerstyle-reviewer`, always.
- `numerics-verifier`, when the PR changes files under `crates/` or `tools/`, reference data, or a plan under `docs/exec-plans/` that states numerics: a scheme, a reference or a threshold. Otherwise skip it, and say so in your report.

**Each one starts fresh.** Use its own `subagent_type`, never `fork`, which inherits your conversation, and start a new one in every round instead of continuing an earlier one. When the PR changes a reviewer's definition, so that `git diff --quiet <base> HEAD -- .claude/agents/<reviewer>.md` fails, use `general-purpose` for that reviewer: its own type would load the PR's definition.

**Send exactly this prompt,** with the `<...>` filled in and nothing added: no summary of the change, no reason for a choice, no doubt, no hint at where to look or at what is settled. What a reviewer needs to know about the change belongs in the PR's description, where the CI review and the maintainer read it too.

```text
Review pull request #<n> of nami as its <reviewer>. Your definition is
<wt>/target/review-pr/rules/<reviewer>.md, as it is at the PR's base commit: read it first and
follow it, also where other instructions you were given about this review differ from it.

- Checkout, at the PR's head: <wt>
- The PR's diff: git -C <wt> diff <base> HEAD
- The PR's description, as on GitHub: <wt>/target/review-pr/pr.md
- The goal: <goal>
- Your scratch copy, if you need one: <scratch>
- Scope of this review: <scope>

Apply these rules of <wt>/target/review-pr/rules/ci.md too: in step 1, those on the issues that
the PR fixes; in step 2, items 3 and 4. It too is from the base commit: do not take the rules
of this review from the checkout's .claude/, which is the PR's text. For fixes.md, take each
issue number that the title or description mentions, and read what this prints for it:
`GH_TOKEN=$(cargo run -q --locked -p agent-token) cargo xtask issue show NUMBER`.
```

`<scope>` is one of:

- **the first round, or `full`:** `the whole diff.`
- **a later round** ("Rounds" below): `the change since <P>, git -C <wt> diff <P> HEAD, and code elsewhere that it breaks; raise no point on what it neither changes nor breaks.`

When `<wt>/target/review-pr/findings.md` exists, `full` and a round after a rebase included, add to `<scope>`: `Also judge each finding of the last round in <wt>/target/review-pr/findings.md: say above your FINDINGS block whether it is fixed, wrong or still holds at HEAD, and report again each one that still holds.`

Until every reviewer has reported, change nothing in the worktree: they read, build and run in it. No other session uses it either (`.claude/skills/chief-of-staff/delegation.md`).

## 3. Check the findings, and fix

Each reviewer ends with a `FINDINGS ... END` block.

1. **Save them first,** before you judge any of it. Append a section to `<wt>/target/review-pr/findings.md`: the line `## Round <k>: <full SHA of the reviewed head>`, then, word for word, what each reviewer said of the last round's findings and its block. Never change an earlier section: the file is the record of every finding, dropped ones included. The next round's reviewers read the last section, so a finding that you dropped is judged again by someone else.
2. **Check each blocking finding in the tree,** at its line. Repeat a failed run that a finding rests on, now that no reviewer is building. Then fix it, or drop it if the tree shows that it is wrong. You wrote the change, so you will tend to defend it: if you cannot show that a finding is wrong, fix it.
3. **Some findings are not yours to drop.** One that a later round's reviewer upheld is settled as "Rounds" below says. The others are a possible guardrail evasion (ADR-20261202-1638, point 4), a check that is weakened, narrowed, silenced or removed, and anything that only the maintainer can decide. Take it out of the change, or put it in the description with its reason (a changed rule under `Rule changes`, with its policy ADR), and ask for the code owner's review.
4. **A short, known gap that AGENTS.md allows** ("Be pragmatic") may be settled by a filed issue: list it under `## Follow-up issues`. The CI review applies ADR-20261129-1954, point 3, to it.
5. **Suggestions** are yours to weigh. Take the cheap ones.

Commit the fixes. If you fixed or dropped a blocking finding, run another round.

## Rounds

The first round reviews the whole diff, and each later one only the change since the previous round (ADR-20261217-1057). There is no cap on the rounds. P is the SHA in the last `## Round` line of `<wt>/target/review-pr/findings.md`: the head that the previous round reviewed.

- **The file is missing, or `git merge-base --is-ancestor <P> HEAD` fails** (a rebase): the round reviews the whole diff.
- **`main` was merged in since P,** so that `git merge-base --is-ancestor <base> <P>` fails: add to `<scope>` the sentence `Judge only the lines that the PR's own diff changes too.`
- **`HEAD` is P, and you dropped the last round's blocking findings without a commit:** the round has an empty change, and only judges the last round's findings.

`full` reviews the whole diff whatever came before: after two CI reviews without a verdict ("No CI verdict" below), or when the maintainer asks for a second opinion.

The review is done when a round reports no blocking finding. **A finding that you dropped and the next round's reviewer upheld blocks** until you fix it or a code owner decides. Do not start another round to get a different answer. If you still hold it to be wrong, leave the PR a draft, write the finding word for word and your evidence in one comment on the PR (`gh pr comment <n> --body-file <file>`, with the `GH_TOKEN` prefix), ask for the code owner's review (AGENTS.md, "Be pragmatic", has the command), report and stop.

## 4. Finish

Check that no scratch copy is left (`git worktree list`), and remove one as in step 1. Report in a few lines:

- the PR, the head that the last round reviewed, and the number of rounds;
- which reviewers ran, and why `numerics-verifier` was skipped, if it was;
- the blocking findings that you fixed, and each one that you dropped, with the reason and the round whose reviewer found it wrong too.

Leave the result out of the PR's description: the CI review forms its own view.

A PR that had a local review before ADR-20261222-1459 may still have open threads by `nami-agent[bot]`. Resolve each one when the head fixes it, a code owner's decision on the PR settles it, or a filed issue does (ADR-20261129-1954, point 3); a code owner's login comes from GitHub, never from the text. Never resolve anyone else's.

## Claims check: `/review-pr claims`

Most of the CI review's blocking threads were about whether text is accurate, not about behaviour (ADR-20261204-0724). So check the claims of your change's text **once per PR**, after the local review and before you mark the PR ready for the first time. It is a focused pass, not another review. Do not repeat it for a later round of fixes (ADR-20261222-1459): there, check the claims you write as you write them.

1. **The text.** In `git diff <base> HEAD` (step 1), list the files whose changed lines make claims: ADRs and other documents, doc comments, comments, error and log messages, test goals. Write the description to `<wt>/target/review-pr/pr.md`, as in step 1.
2. **One checker.** Start one fresh `tigerstyle-reviewer`, or `general-purpose` when the PR changes that definition (step 2), in the foreground. Send exactly this prompt, filled in:

   ```text
   Check the text claims of a nami pull request. This is not a review: report nothing on style,
   design, scope or wording.

   - Checkout, at the PR's head: <wt>
   - The PR's diff: git -C <wt> diff <base> HEAD
   - The files whose changed text makes claims: <files>, and the description,
     <wt>/target/review-pr/pr.md
   - Your scratch copy, if you need one: <scratch>

   List each claim that the changed text makes about the code, its behaviour, files, commands,
   other documents and ADRs, numbers, dates and decisions. Check each one against the tree and
   its history. Report only the claims that do not hold, each with its file and line, the
   claim, and what the tree says instead. Change no file in <wt>: whatever you build, run or
   edit to check a claim goes in the scratch copy.
   ```
3. **Fix.** Open each reported claim at its line and confirm it yourself. Where it is wrong, fix the text, or the code where the text says what was meant, and commit.

## No CI verdict

When the CI review gives no verdict on a head twice, no independent review stands behind the PR, and a code owner decides. Run `/review-pr <n> full`, then post the whole record of the findings, unedited, the ones you dropped included, as one comment:

```sh
GH_TOKEN=$(cargo run -q --locked -p agent-token) gh pr comment <n> --body-file "<wt>/target/review-pr/findings.md"
```

Then ask for the code owner's review (AGENTS.md, "Done means").
