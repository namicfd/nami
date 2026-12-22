# ADR-20261202-0629: Requested work needs no task

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0011 (point 5, one source of truth for work), ADR-0021 (point 3, the table of
  what is claimed), ADR-20261129-1827 (point 5, "One task, one branch, one PR"; point 6,
  "Issues are claimed the same way")
- Summary: Work that the maintainer asks for directly goes on a branch `req/<slug>`, with no
  plan task, issue or claim. Its PR's Summary says what was asked and what the PR touches, and
  the reviewer judges its scope against that Summary: a missing task is not a finding, a change
  the Summary does not account for blocks. Plan tasks keep `task/<id>`, issues keep
  `task/issue-<n>`, except an issue that a request includes, which its PR closes unclaimed.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Context, Enforcement of point 5 and
  Consequences: `ready` and `claim` hold an issue once the pull request that closes it is open

## Context

The agents' workflow knew two kinds of work: plan tasks (ADR-0011) and issues (ADR-0021). Each
has a branch `task/<id>` that is its claim, and one PR (ADR-20261129-1827, points 3, 5 and 6).
AGENTS.md said "One task per session" and "One task, one branch `task/<id>`, one PR".

The maintainer also asks for work directly, through their supervisor session
(ADR-20261201-2148). The `chief-of-staff` skill (#195) was such work. No plan defined it, and
no rule said where it went, so it went on `task/chief-of-staff-skill`. `cargo xtask review
context` then wrote into the reviewer's `pr.md` that the task's plan section and `owner_paths`
exist, for any `task/<id>` branch, whether a plan defined `<id>` or not. The CI reviewer read
that line as part of the description, found no such section, and blocked the PR for a false
claim (#215). Nothing else stopped it: `check-pr` only warns about a branch whose task does not
exist at the base, and `pr-body` checks no task.

The task branch protects four things:

1. **The claim.** Pushing `task/<id>` is the mutex that keeps two sessions off the same work.
2. **`passes`.** A task's own PR sets its `passes`, and only from its own branch.
3. **Disjoint `owner_paths`.** A plan gives the tasks that may run at once paths that do not
   overlap, so their PRs do not conflict.
4. **A scope for the reviewer.** The plan section and `owner_paths` say what the PR may touch,
   and the reviewer blocks changes outside them.

Requested work needs only the last. The maintainer gives it to one session, so no other session is
offered it, except for an issue that the request includes, which `ready` lists until the request's
pull request is open (see Consequences). It has no `passes` to set. It lies outside the plans, so
it has no `owner_paths`, and the maintainer, or the supervisor on their behalf, keeps it apart
from the tasks that run at the same time. What is left is the reviewer's scope, and the PR's
description can give it: the Summary already says what changed and why.

The maintainer decided this on 2026-12-02, through their supervisor session, and asked for
the fix of #215 to be part of the same request.

## Decision

1. **Requested work goes on `req/<slug>`.** Work that the maintainer asks for directly, in
   their own words or through their supervisor session, goes on a branch `req/<slug>`, where
   `<slug>` is lowercase letters, digits and dashes. It needs no plan task, no issue and no
   claim. It is one piece of work and one PR, like a task.
2. **Its Summary is its scope.** The PR description's `## Summary` says what was asked, and
   what the PR touches. The reviewer judges the PR's scope against it. A missing plan task or
   issue is not a finding. A change that the Summary does not account for blocks, as a change
   outside a task's `owner_paths` does.
3. **The same holds for any PR that no plan task or issue bounds,** such as a `task/<id>`
   branch whose `<id>` no plan on `main` defines: its scope is its Summary.
4. **The review context says which kind of work a PR is.** `cargo xtask review context` writes
   a `Task:` line that names a plan section and `owner_paths` only when a plan on `main`
   defines the task. For `req/<slug>` it writes that the PR has no plan task and that its
   scope is the Summary; for an undefined task, that it has none. The line copies no text of
   the branch's own, only an issue number that parses or a task that `main` defines. The
   reviewer reads it as data, like the rest of the PR, but not as a claim of the description.
5. **Plan tasks are unchanged; issues are, but for those a request includes.** A plan task
   keeps one branch `task/<id>` and one PR (ADR-20261129-1827, point 5). An issue keeps its
   branch `task/issue-<n>` and its claim (ADR-20261129-1827, point 6; ADR-0021, point 3).
   Work that a plan or an issue already describes is claimed as such, not done as requested
   work, unless the maintainer's request names it. A request may include issues. Such an issue
   drops its claim, the branch `task/issue-<n>`: it is fixed on the request's `req/<slug>`
   branch, whose PR says `Fixes #<n>` for it, so that the merge closes it, and whose Summary
   names it as part of the request.
6. **A requested PR sets no `passes`.** Only a task's own branch may set its `passes`
   (ADR-20261129-1827, point 1).

This amends ADR-0011 point 5, ADR-0021 point 3 and ADR-20261129-1827 point 6, for the issues
that a request includes. Plans and issues stay the only work that `cargo xtask task ready`
offers, and requested work is a third kind, which the maintainer assigns to a session and
nothing lists.

## Enforcement

- **Points 2 to 4:** `describe_scope` in `xtask/src/review.rs` writes the line, from `main`'s
  plans; `only_a_defined_task_gets_a_plan_section` in `xtask/src/review/tests.rs` tests a
  defined task, an undefined `task/` branch and a `req/` branch. The reviewer's instructions
  say how to judge scope: `.claude/agents/tigerstyle-reviewer.md` (point 9, Scope),
  `.claude/skills/review-pr/ci.md` and `SKILL.md`. AGENTS.md (Workflow) tells agents.
- **Point 6:** `check-pr` refuses a change to `passes` from any branch but the task's own;
  `check_pr_accepts_requested_work_but_no_flip_from_it` in `xtask/tests/task_passes.rs` tests
  it for `req/`, and that a `req/` PR that sets no `passes` gets no warning.
- **Point 5:** not checked. `pr-body` asks for `Fixes #<n>` only on a `task/issue-<n>` branch, so
  nothing checks that a request's PR closes the issues it includes, or that its Summary names
  them; the reviewer reads the Summary. That no other agent is briefed on such an issue is the
  supervisor's practice (`.claude/skills/chief-of-staff/delegation.md`) until the request's pull
  request is open; from then on `fixing_pull_hold` in `xtask/src/task.rs` holds the issue in
  `ready` and `claim`.
- **Point 1:** not checked. Nothing proves that the maintainer asked for the work, and nothing
  checks the slug's form. The reviewer sees the Summary; the maintainer and the supervisor see
  every `req/` branch they started.

## Consequences

- The supervisor can hand an agent a request without first writing a plan task or filing an
  issue that would only repeat what the maintainer said.
- The reviewer no longer blocks a requested PR for a task section that does not exist.
- `cargo xtask task ready` does not list requested work, so no other session sees it. Keeping
  it from overlapping running tasks is the supervisor's job, as the Context says; a conflict
  shows up as a merge conflict, not earlier.
- An issue that a request includes (point 5) has no claim, so `cargo xtask task ready` offers it
  until the request's pull request is open, and another session could take it. From then on
  `ready` leaves it out and `claim` refuses it, as every issue that an open pull request by the
  bot or a code owner closes. Until then the supervisor, who assigns both kinds of work, does not
  brief another agent on such an issue.
- An agent could put unrequested work on a `req/` branch. The reviewer still judges it against
  its Summary, and protected paths still wait for the code owner, but nothing else stops it.
  The same holds for a `task/<id>` branch that no plan defines (point 3): it has no
  `owner_paths`, and `check-pr` only warns about it.

## Alternatives considered

- **(a) A plan task for each request.** Keeps one kind of work, but each request then needs a
  plan change first, and a claim, for work that one session does at the maintainer's word. The
  plan would record what the brief already says.
- **An issue for each request.** The same cost, and an issue is for findings that another
  session fixes later (ADR-0021, point 1), not for work already assigned.
- **Keep `task/<id>` for requests and only fix the review context's line (#215).** Stops the
  false claim, but leaves agents with no rule for where requested work goes, and leaves
  `check-pr` warning on every such PR.

## Evidence

- #195: the CI reviewer blocked the `chief-of-staff` skill's PR because `pr.md` claimed a plan
  section for `task/chief-of-staff-skill`.
- #215: the issue filed from that review, which this ADR's enforcement fixes.
