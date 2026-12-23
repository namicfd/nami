# ADR-20261222-2013: No queue-failure issues, no heredoc hook, no list of protected files

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-0015 (Decision, point 4: "The PR description lists every protected file changed and
  says why"; Enforcement, the `AGENTS.md` item: "list it in the PR"), ADR-0020 (Summary and
  point 3, the `Protected files` row; Consequences, `pr-body` reads CODEOWNERS), ADR-0021
  (point 2, the trust in `nami-ci[bot]`; point 6; point 7, "Point 6 does not rest on the
  label" and `issue decide` on a queue failure;
  Enforcement, `queue failed` and the queue-failure holds), ADR-0023 (the `nami-ci` row, what
  agents trust `nami-ci[bot]` for, and the Enforcement items on `queue failed`, its issues and
  `queue.yml`), ADR-0032 (Consequences: the heredoc rule "enforced by #74"), ADR-20261128-1856
  (point 4, `cargo xtask queue clashes`; Enforcement and Known gaps, the `adr clashes` job),
  ADR-20261129-0742 (point 5 and Enforcement, the same job), ADR-20261129-1827 (point 6, a
  queue-failure issue's branch; point 8, what `nami-ci` keeps doing), ADR-20261201-2013
  (Consequences, the issue for an entry that GitHub cannot answer for), ADR-20261201-2148
  (point 6, the rewrite after a queue failure),
  ADR-20261202-1239 (point 1, "a queue-failure hold"), ADR-20261202-2031 (point 3, `queue.yml`),
  ADR-20261203-0937 (points 2 and 3, `queue.yml`), ADR-20261203-1940 (point 7, "Not bundled", and
  its Enforcement), ADR-20261203-2250 (points 1 and 2, `queue failed` and the sibling holds;
  Enforcement, `issue decide` on a queue failure),
  ADR-20261204-1631 (point 1, its last sentence), ADR-20261205-1116 (point 4), ADR-20261205-1214
  (the jobs of `queue.yml`), ADR-20261217-0159 (the same jobs, and the command `queue`;
  point 3, the hook's check before each Bash command),
  ADR-20261222-1353 (Consequences, `cargo xtask queue failed`), ADR-20261222-1448
  (Consequences, the issue for a pull request that is queued too early)
- Summary: Supersedes ADR-20261217-1413. CI files no issue when a PR fails in the merge queue, and
  no job warns of ADR IDs that clash before the queue: the PR is fixed on its own branch and queued
  again. No hook refuses heredocs; the rule to write files with the Write tool stays, as prose. The
  PR description no longer lists the protected files.

## Context

The maintainer ruled on 2026-12-22, through their supervisor session, in a work order that
simplifies the project's tooling. Among its "small cuts" are "`queue.yml` and the queue module",
with "Keep `queue_entry` and `pull_of_message`", and "The heredoc hook, and the 'Protected files'
PR section with its check. Keep `Fixes #n`." Each of the three cost more than it caught (Evidence):

- **`queue.yml` ran two jobs.** `file queue failure` filed an issue, as `nami-ci[bot]`, for a PR
  that failed in the merge queue (ADR-0021, point 6). It needed an app, a key, a check that an
  issue's body is exactly what the job writes, and holds in `task ready`, `claim` and `status`.
  The PRs merged, and their issues stayed open. `adr clashes` warned a PR whose ADR has the ID of
  another ADR (ADR-20261128-1856), which tidy reports anyway once both are in one tree.
- **The heredoc hook** ran xtask before every Bash call. It dates from one incident (#69), in which
  a heredoc that ended early ran `gh variable set`, most likely with the maintainer's login. The
  sandbox (ADR-0032) has since kept that login away from the agents.
- **The `Protected files` section** repeats what GitHub shows: CODEOWNERS asks the code owner for
  a review, and the review page marks the files they own.

## Decision

1. **A PR that fails in the merge queue is fixed on its own branch and queued again. No issue is
   filed.** `queue.yml`, `cargo xtask queue` and the queue-failure holds are deleted. This replaces
   ADR-0021, point 6, of which three rules stay: a new PR does not repeat the change; no agent
   pushes to a PR while it is in the queue; and agents do this only for a PR that
   `nami-agent[bot]` opened with its branch in this repository. A human fixes any other.
2. **Agents trust nothing that `nami-ci[bot]` writes.** This ends the exception of ADR-0023 for the
   queue-failure issues, so ADR-0021, point 2, holds without it: agents act on issues by
   `nami-agent[bot]` and the code owners only. An issue by either whose title reads like a queue
   failure is an issue like any other. No job uses the app. Its key, its environment and the
   repository variable stay until the maintainer removes them, and ADR-0023's rules for a job that
   holds an app's key stay for the jobs that do.
3. **No job looks for ADR IDs that clash across open PRs.** A clash is still moved, not renumbered
   (ADR-20261128-1856, point 4), and the PR on which tidy reports it moves its own ADR to a free
   minute. Of two open PRs, that is the one that merges second, whichever is older.
4. **No hook reads a Bash command.** "Write files with the Write tool, never with a shell heredoc"
   stays a rule in `AGENTS.md`, with its reason.
5. **The PR description has no `Protected files` section,** and `cargo xtask pr-body` does not ask
   for one. It still checks `Follow-up issues`, and `Fixes #<n>` on an issue's branch. Protected
   changes still go in a commit of their own (ADR-0015), and `cargo xtask protected` still lists
   them.
6. **Every other text that names what is deleted here is read without it.** Those are the jobs
   `file queue failure` and `adr clashes`, the file `queue.yml`, the commands `queue failed` and
   `queue clashes`, the queue-failure issues and their holds, in the ADRs that `Amends` lists. Their
   other rules do not change.

## Enforcement

- **Point 1:** none for how the PR is fixed, or by whom: `AGENTS.md` and
  `docs/exec-plans/README.md` say it. The merge queue tests the PR again, whoever queues it.
- **Point 2:** `refused` in `xtask/src/issue/trust.rs`, tested by
  `nothing_by_the_ci_app_is_trusted`. The file has a code owner.
- **Point 3:** tidy's `adr-number` compares the IDs of all ADRs of `docs/design/` and
  `docs/decisions/`. It runs in `bazel/check.sh`, and in the required `gate` on every PR and on
  every merge group, whose tree holds both ADRs.
- **Point 4:** none. It is prose, in `AGENTS.md`.
- **Point 5:** CODEOWNERS and the ruleset's code-owner review (ADR-0015) hold the approval, as
  before. That protected changes have their own commit is review only, as before.

## Consequences

Five safeguards loosen:

- **A PR that drops out of the merge queue is not reported in the repository.** Its page on GitHub
  shows the failed checks. Whoever queued it has to look; the maintainer's supervisor session does,
  with a tool outside this repository. If nobody looks, the PR waits.
- **That agents leave a human's failed PR alone is prose only.** `task ready` and `claim` held the
  issue of such a PR. Now there is no issue to claim, and nothing checks who pushes a fix.
- **An ADR ID that clashes is found later.** While neither PR has merged, both pass, and the second
  fails in the merge queue. That costs one queue run, and a move by one minute. Once the first has
  merged, `bazel/check.sh` finds it on a branch that holds `main`, before the queue.
- **A heredoc runs.** One that ends early runs the rest of its text as commands, in the sandbox:
  without the maintainer's credentials, but with the agents' key in reach (ADR-0032, point 4).
- **The author of a PR no longer says why it changes each protected file.** The Summary says what
  changed and why, and the code owner sees the files on GitHub.

Also:

- One trust rule tightens (point 2). The open issues by `nami-ci[bot]` leave `cargo xtask task
  ready`, and a person closes them on GitHub.
- An issue by the bot with a queue failure's title, from before `nami-ci` filed them, is no longer
  held for the PR it names.
- Tidy's `workflow-key-job` still allows a job with the CI app's key to run `cargo xtask queue
  failed`, a command that no longer exists. Such a job would fail. The rule's allow-list, and
  its fixture that describes the job of `queue.yml`, can go with the app.
- To bring one of the three back, revert its part of this ADR's pull request, under a new ADR.

## Alternatives considered

- **Keep `adr clashes` alone.** Rejected: it builds xtask on every PR for a clash that needs two
  ADRs started in the same minute, and the queue finds the same clash.
- **A one-line `grep` hook for heredocs.** Rejected: it would refuse a `<<` in a quoted string or an
  arithmetic shift, and the harm that justified a hook is gone.
- **Print the protected files as a job summary.** Rejected: GitHub already shows them.
- **Delete `cargo xtask protected` as well.** Not decided here: `AGENTS.md` points agents to it, and
  the ratchet uses the function behind it.

## Evidence

Counted by the audits behind the work order, on or before 2026-12-22:

- **Queue failures:** the job filed 16 issues, for 13 PRs. All 13 have merged, and 15 of the 16
  issues were still open.
- **ADR clashes:** `queue clashes` failed 10 times, 9 of them on PR #300. The job commented on 4
  PRs, the last on 2026-12-02. From 2026-12-17 it ran on PRs 281 times, about 2 minutes each.
  A second ADR with this ADR's ID, put into this tree for a try, made tidy report `adr-number` on
  both files.
- **The heredoc hook:** 429 refusals in 28,010 Bash calls in one count. Another counted 639
  refusals, and 335 calls on which the hook could not run because xtask did not build; duplicated
  transcripts may inflate both. It kept a target directory of 247 to 382 MB in each worktree.
- **`pr-body`:** in its last 1,000 runs it failed 7 times, 6 for a protected path that was not
  listed and once for a missing `Fixes #<n>`.
- **Size:** the queue module had 3,917 lines with its tests, and the heredoc scanner 546.
