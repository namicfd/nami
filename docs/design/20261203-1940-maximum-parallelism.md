# ADR-20261203-1940: Maximum parallelism

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-20261201-2148 (point 3, the stack depth of three; point 6, the rewrites an agent may
  push), ADR-20261129-1827 (point 5, "Every other task stays on its own"), ADR-0021 (point 3, an
  issue's scope of "one small PR")
- Summary: Work is planned and run for maximum throughput. A serial line of tasks is stacked
  whole at once, at any depth, each task on the branch of the one below; a change below is
  merged or rebased in, and once a PR merges the branch above is rebased onto `main` and opens
  its PR. The supervisor starts every workable line up to its agent limit and refills it as
  agents finish; a pending approval holds nothing back. Plans maximise parallelism, and a
  serial chain of small tasks that share files may be one task. Small, related issues may
  share one PR, which says `Fixes #<n>` for each and names each in its Summary.
- Changed: 2026-12-22, #1103, ruled by the maintainer: point 6 amends ADR-20261129-1827, which now
  holds the sizing rule

## Context

ADR-20261201-2148 point 3 let a brief stack a task on a pending dependency "at most three
levels deep", a cap new in that ADR. Its Context gave the cost: "Deep stacks cost a rebase at
each level when a lower PR changes." The cap has its own cost: in a serial line of four or
more tasks, the upper ones sit idle until a PR at its foot merges, often after a code owner's
approval. A rebase is cheap next to that wait, and an agent does it.

On 2026-12-03 the maintainer decided, through their supervisor session (quoted as relayed):
"instead of blocking, I think we should just optimistically build all branches as stack, and
then just rebase to speed things up … we want to optimise for maximum throughput … whenever
we're planning tasks, we want to optimise for maximum parallelism. for large chains of small
changes, we might want to consider merging them into a single task." Later that day, also
relayed: "I think we should be pragmatic. if the changes are small and somewhat related, I
think it should be ok to merge tasks".

Four things limit throughput today:

- **The stack cap,** above.
- **The supervisor waiting to be asked.** The skill already said "Never block work on an
  approval", but no rule said to start every workable line, or to refill the agents as they
  finish.
- **Long serial chains of small tasks.** Each costs a PR, a review and a merge in turn.
  ADR-20261129-1827 point 5 keeps every task that does not wait for the code owner "on its own, as
  small as before", so a chain of them pays that cost at every link.
- **One PR per issue.** ADR-0021 point 3 gives an issue the scope of "one small PR", so the
  CI reviewer blocks a PR that fixes several. Two small issues about the same
  file then cost two PRs, two reviews and two merges, and conflict with each other.

## Decision

1. **Optimistic stacking, at any depth** (amends ADR-20261201-2148 point 3). Every task of a
   serial line may start at once: each claims from a checkout of the pushed branch of the one
   below it (ADR-20261129-1827 point 4). There is no depth cap.
2. **Restacking.**
   - **When a lower branch changes** (a review fix, a merge of `main`), each branch above takes
     the change in, by a merge, or by a rebase onto the new tip pushed with
     `--force-with-lease`. Either way, only the agent's own branch is rewritten, and it has no
     open PR yet (point 3).
   - **When the PR below merges,** the next branch is rebased onto `main`, which drops the
     lower PR's commits (`git rebase --onto origin/main <old tip of the branch below>`), and
     pushed with `--force-with-lease`. Then it opens its PR.

   ADR-20261201-2148 point 6 reads with this: an agent may also rewrite its own stacked
   branch onto a changed branch below it.
3. **A stacked PR is still opened only after the PR below it merged** (ADR-20261129-1827
   point 4, unchanged). Opened earlier, against `main`, it would carry the lower PR's diff, so
   the paid CI review would read that diff twice, and `cargo xtask task check-pr` would fail
   its `gate`, since the PR would set the lower task's `passes` as well as its own. Against
   the lower branch, its push after the rebase would dismiss any approval and run the review
   again anyway. The work is done early; only the PR waits.
4. **A stacked claim is not stale while a PR below it is open.** The stale-claim rule
   (`docs/exec-plans/README.md`, "older than about two hours" with "no open PR") would
   otherwise let a waiting stack be released. A claim whose branch stacks on another task's
   branch counts as live while that branch, or one below it, has an open PR.
5. **The supervisor fills its agents.** It starts every workable line without being asked:
   ready plan tasks, tasks it can stack on pending branches (point 1), and open issues that
   `cargo xtask task ready` lists. It runs up to the agent limit it keeps in memory, and each
   time an agent finishes it refills from the same sources. It never idles below the limit
   while work is startable. A pending approval is no reason to hold work back. The exception
   is a freeze the maintainer orders.
6. **Plans maximise parallelism** (amends ADR-20261129-1827 point 5). A plan adds a dependency
   only where tasks share files or one needs the other's interface, so that as many tasks as
   possible are ready at once. A chain of small tasks that must run in series because they share
   files is a candidate to merge into one task, as long as a reviewer can read its PR in one
   sitting, and the merged task waits for no approval that its parts would not have waited for: a
   chain that merges on the `ratchet`'s proof stays one that does. A task is still one branch and
   one PR, and no PR bundles tasks: `check-pr` lets a PR set only its own branch's task's
   `passes`, so related tasks are combined in the plan.
7. **Small, related issues may share one PR** (amends ADR-0021 point 3, "one small PR").
   Related means that they touch the same files or the same part of the code. The PR says
   `Fixes #<n>` for each issue, and its Summary names each and what fixes it. Together they
   stay a PR that a reviewer reads in one sitting; unrelated or large issues keep their own.
   A plan task's PR may also fix a small issue related to it, within the task's
   `owner_paths`, in the same way.
   - **Claims.** The agent claims every issue (`cargo xtask task claim issue-<n>`), each from
     a checkout of `main` (`git switch --detach origin/main` first: a claim refuses a `HEAD`
     with commits that are not on `main`), then works on the branch of the first,
     `task/issue-<a>`, and opens the PR from it as a draft. Once
     that PR is open, it releases the other claims (`cargo xtask task release issue-<b>`):
     from then on the open PR holds those issues, since `ready` and `claim` leave out an
     issue that an open PR by the bot or a code owner says it fixes.
   - **Not bundled:** a merge-queue failure, whose fix goes to the failing PR's own branch
     (ADR-0021 point 6), and an issue with `needs-decision`, which cannot be claimed.

## Enforcement

- **Points 1 and 2:** no new mechanism. `cargo xtask task claim` already checks a stack at any
  depth: every commit of `HEAD` must be on `main` or on a claimed dependency's pushed branch.
  It never had a depth cap; ADR-20261201-2148 point 3's cap was review only.
- **Point 3:** `cargo xtask task check-pr`, in the required `gate` job, lets a PR set only
  its own branch's task's `passes`, so a stacked PR against `main` fails until the PR below
  merged.
- **Point 4:** review only. Nothing releases claims automatically yet
  (`docs/exec-plans/README.md`); whoever releases one by hand reads the stack first.
- **Points 5 and 6:** review only. Point 5 binds the supervisor, through the `chief-of-staff`
  skill under `.claude/`, which the code owner approves. Point 6 binds plan authors, through
  `docs/exec-plans/README.md` ("Writing a plan"); the backstop is the task's own PR, as in
  ADR-20261129-1827's Enforcement.
- **Point 7:** `cargo xtask task ready` and `claim` already hold every issue that the
  description of an open PR by the bot or a code owner closes, whatever else it closes (they
  read the description only, not the title), and `cargo xtask pr-body` checks on
  `task/issue-<a>` only that the body says `Fixes #<a>`. The reviewer is the gate for the
  rest. `cargo xtask review context` writes `fixes.md`, which describes every issue that the
  PR's title or description mentions, `#<n>` or an issue URL, with a closing word or without,
  so that no form of closing is missed. It describes them as `issues.md` describes the
  follow-ups: number, state, author and title for an open, workable issue by the bot or a code
  owner, and "not described" for any other, a merge-queue failure and an issue that waits for
  a decision included (`describe_mentions` in `xtask/src/review.rs`, tested by
  `issues_that_the_title_or_description_mentions_are_described`). The reviewer reads the
  closing words itself, and its prompt (`.claude/skills/review-pr/ci.md`) blocks an extra
  issue that the PR closes and that `fixes.md` does not describe,
  that the Summary does not name, that is unrelated or large, or, on a plan task's branch,
  whose fix leaves the task's `owner_paths`. Whether issues are small and related stays a
  judgement.
- **The squash message:** the gate holds because the squash commit that lands on `main`
  carries the PR's title and description, not the branch's commit messages (GitHub adds only
  the PR's number to the title and co-author trailers), so GitHub closes exactly the issues
  they name. That is a repository setting (squash-merge commit title: the PR title; message:
  the PR description), which `docs/operations/github-setup.md` lists; the maintainer applied
  it on 2026-12-04. If it is changed, a closing word in a commit message on the branch can
  close an issue that `fixes.md` never saw; `fixes.md` reads no commit messages.

## Consequences

- A serial line runs as fast as its agents write code: by the time the PR at its foot merges,
  the tasks above are built, and each opens its PR after one rebase.
- A deep stack pays more rebases when a low PR changes in review, one per level. An agent
  does them, not the maintainer.
- More agents run at once, so more PRs touch shared files. The supervisor still orders the
  merges of PRs that share files.
- Point 4 holds only in review until a mechanism releases stale claims; that mechanism must
  then follow it.

## Alternatives considered

- **Keep the cap of three.** The upper tasks of a long line wait idle, the cost this ADR
  removes.
- **Open stacked PRs early, against the branch below.** GitHub would show each one's own diff,
  but the paid review would run on every restack push, and the PR still waits for the one
  below. Point 3 keeps the review to one round per PR.
- **Always merge serial chains into one task.** A large PR is harder to review in one sitting,
  and merging tasks that would merge on the `ratchet`'s proof with one that waits for the code
  owner makes them all wait. Point 6 makes merging a candidate, not a rule.
- **Bundle plan tasks at run time, in one PR.** `check-pr` would have to let one PR set
  several tasks' `passes`, a change to that guard for a case the plan already covers: tasks
  that belong together are merged into one task there.
- **Claim several issues on one new branch.** `claim` and `pr-body` know one issue per
  branch; the first issue's branch needs no new code.

## Evidence

- The maintainer's decision of 2026-12-03, as relayed by their supervisor session, quoted in
  Context.
- ADR-20261201-2148's own Context: the cap was new there, not practice, and the cost it
  named was "a rebase at each level when a lower PR changes", which this ADR's point 2 hands
  to agents. That ADR's point 6 already allowed the rebase onto `main`.
