# ADR-20261129-1827: A task's own PR sets its `passes`, and its branch is its claim

- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0011 (point 2, "Only CI may set `passes`"; point 3, claims on the `claims`
  branch; point 4, the CLI; its enforcement), ADR-0021 (its table's "Claimed by" and "Done
  when" rows, and "The claim is the mutex")
- Summary: A task's own PR, from `task/<id>`, sets its `passes` from false to true, and `check-pr`
  lets it through only with that task's acceptance tests passing in the PR and in the merge queue.
  No PR sets `passes` back to false. A claim is the branch `task/<id>` with a claim commit; the
  merge's branch deletion ends it. A task may be claimed on top of its claimed dependencies'
  branches. `bot/passes`, its workflow and the `claims` branch go away.
- Changed: 2026-12-22, #1103, ruled by the maintainer: point 3, the session's ID in a claim; point
  5, how plans size tasks; point 7 states the form of an acceptance name itself
- Changed: 2026-12-23, #1122, ruled by the maintainer: Amends no longer names ADR-0023 and
  ADR-20261129-0635, which say themselves that the `bot/passes` PR is gone; point 5, the exception
  has a sentence of its own
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, `check-pr` has no code owner
  (ADR-20261222-1353)

## Context

Until now, four things tracked one task: its `passes` in `tasks.json`, a lock file on the `claims`
branch, its branch `task/<id>` and PR, and the `nami-ci` bot's PR from `bot/passes` that set
`passes` after the task's PR merged. That cost:

- **A lag.** A task was done only after a second trip through the merge queue, by a PR that
  waited for the next post-merge run and an approval of its own (ADR-20261129-0635, point 3).
  Its dependants waited the whole time.
- **Moving parts.** `passes.yml` with two jobs and a key, the branch and its ruleset, a review
  kind just for that PR, `nami-ci`'s contents and pull-requests write, and claims that
  outlived their PR because nothing could tell them apart from live ones.

The maintainer decided on 2026-11-29, after a design discussion with the research session,
to fold this into the task's own branch and PR ("T1"). They also refused #129, which asked for
a way to set `passes` back to false in a PR.

## Decision

1. **A PR may change only its own task's `passes`, from false to true, with its tests
   passing in the queue.** `cargo xtask task check-pr`, in the required `gate`, lets a change
   to `passes` through only when all of these hold:
   - its branch is `task/<id>` in this repository, and `<id>` is the only task it flips. A
     PR's branch comes from the `pull_request` event; in the merge queue, GitHub is asked for
     the PR's head, and only when the entry sets `passes`;
   - the task exists at the base: a task that is new in the change starts with `false`;
   - every dependency that the base gives the task passes after the change, so that dropping
     one from its own `depends_on` in the same change does not help;
   - the tests that the base names as the task's acceptance tests run and pass in this run. The
     names come from the base; the test code is the change's own. They run in the PR's `gate` and
     again in the merge queue, where each entry is judged on its own squashed commit.

   tidy's `task-graph` rule still holds: no task passes before its dependencies.
2. **No PR sets `passes` back to false** (#129 refused). `check-pr` refuses a change after
   which a task that passes at the base does not pass, from any branch: set back to false,
   removed, or renamed. A task is reopened or removed only in a maintainer's PR merged with
   the admin bypass. Moving a plan from `active/` to `completed/` keeps its tasks, and passes.
   That removal and renaming count was a supervisor decision of 2026-11-29, under the
   maintainer's #129 decision that nothing goes from true back to false; the maintainer may
   overrule it at review.
3. **A claim is the branch `task/<id>`.** `cargo xtask task claim <id>` builds an empty claim
   commit, `Claim <id>`, whose message records `$NAMI_AGENT_ID` and `$NAMI_SESSION_ID` and a
   nonce, on `HEAD`, and pushes it with a lease that the branch must not exist. Git creates a ref
   once, so of two claims exactly one lands; what decides is whether the remote's branch holds the
   claim commit afterwards, never what git push printed. `claim` then points the local `task/<id>`
   at the claim commit. `release` deletes the remote branch, which closes an open PR from it.
   GitHub's deletion of a merged PR's branch ends the claim, and the PR's own flip has made the
   task done by then. The `claims` branch goes away. The session-start hook sets
   `$NAMI_SESSION_ID` (ADR-0019, point 4). `claim` refuses one that is not 1 to 128 letters,
   digits, `_` and `-` with a letter or digit among them. Under Claude Code (`CLAUDECODE` set), it
   also refuses to claim when the variable is not set; outside Claude Code, a claim without one
   records `-`. The agent never makes an ID up: it asks the human for a new session, which the
   hook gives an ID, and says so if that session's start reports that the hook could not export
   one.
4. **Stacking.** A task whose unfinished dependencies are all claimed may be claimed from a
   checkout of their branches: each one's tip must be an ancestor of `HEAD`. In every claim,
   each commit of `HEAD` must be on the remote's `main` or on the branch of a dependency of
   the task, so a claim never publishes other work. A stack is local: each PR is opened only
   after the one below it has merged, and then sets its own `passes`.
5. **One task, one branch, one PR.** No PR bundles tasks, and plans size tasks to one approval.
   Tasks that wait for the code owner anyway and share files are one task, as long as a reviewer can
   read its PR in one sitting. Every other task stays on its own, as small as before. That holds for
   a task that merges on the ratchet's proof (ADR-0022), so that it never waits for the owner, and
   for one that edits existing rule code, which waits for the reviewer app's or a code owner's
   approval (ADR-0022) and is reviewed on its own. The exception is a chain of small tasks that
   ADR-20261203-1940, point 6, lets a plan merge. The maintainer decided the sizing on 2026-11-29.
6. **Issues are claimed the same way,** as `task/issue-<n>` (ADR-0021). A queue-failure
   issue's branch is only a lock, because its fix goes to the failed PR's branch: it holds the
   claim commit alone, and is released once the issue closes.
7. **An acceptance name is a test's full name:** `<crate>::<module path>::<test>`, or
   `<crate>::<test target>::<module path>::<test>` for a test under `tests/`, with `-` in the
   crate's name written `_`. Each must match at least one test that `cargo nextest list` reports and
   does not ignore, in the root workspace or `lints/`. It matches more than one when tests in two
   targets of a crate have the same full name, such as one in the library and one in a binary; then
   all of them run. The task's tests run in one `cargo nextest run` per workspace, through a filter
   that names each one exactly, with `--no-tests=fail`. A name that matches no test fails the task.
   `cargo xtask task test <id>` runs them the same way, so an agent sees the verdict before it sets
   `passes`.
8. **What is removed.** `.github/workflows/passes.yml`, the branch `bot/passes`, `cargo xtask
   task passes`, and the review workflow's `passes` kind with `cargo xtask review
   approve-passes` (ADR-20261129-0635, point 3). `nami-ci` opens no PR any more; it keeps
   filing queue-failure issues (ADR-0023), and its contents and pull-requests write go unused.
9. **One CI review per round of fixes.** Before pushing fixes to a ready PR, its author turns
   it back into a draft, pushes everything, then marks it ready again (AGENTS.md, "Done
   means", and the `review-pr` skill).

## Enforcement

- `check-pr` in `ci`'s `gate`, a required check, with points 1 and 2.
  `xtask/tests/task_passes.rs` tests each condition both ways:
  `check_pr_lets_a_task_set_only_its_own_passes`,
  `check_pr_never_sets_passes_back_or_starts_a_task_done`,
  `check_pr_refuses_removing_or_renaming_a_done_task_but_not_completing_its_plan`,
  `check_pr_judges_each_queue_entry_on_its_own_commit` and
  `check_pr_takes_the_head_from_the_event`.
- The session of a claim (point 3): `cargo xtask task claim` (`xtask/src/task.rs`), tested by
  `a_claim_records_the_session_id` and `claiming_under_claude_code_needs_a_session_id`, and end to
  end by `claim_under_claude_code_needs_a_session_id` and
  `a_claim_under_claude_code_records_its_session` in `xtask/tests/checkout.rs`.
- Point 5's sizing has no mechanical check: a task's size is a judgement, and
  `docs/exec-plans/README.md` ("Writing a plan") states the rule for the agents who write plans.
  The backstop is the task's own PR: a task that waits for the code owner anyway is one whose PR
  touches a path that CODEOWNERS names, so the code owner reviews that PR, at its larger size,
  before it merges.
- Claims: `xtask/tests/task_claims.rs` against real repositories (exclusive claims, races, pushes
  that die after landing, refusals), and `commands_follow_a_task_through_its_life` in
  `xtask/tests/task_commands.rs` for the stacking rule and the local branch.
- tidy's `task-graph` rule: no task passes before its dependencies.
- CODEOWNERS on `.github/`: a change to the gate's workflow waits for the code owner. `check-pr` is
  in `xtask/`, where it has no owner: a change to it waits for the reviewer app's approval
  (ADR-20261222-1353).

### Known gaps

- **The test code is the change's own.** `check-pr` takes the acceptance test names from the base,
  but runs the tests as the change has them, so a PR can weaken its own task's test and set its
  `passes`. The `bot/passes` PR had the same gap: its tests ran on `main` after the merge. Tasks
  often write their own acceptance tests, so the gate cannot refuse a change to them. Code-owned
  references (`crates/reference/`, ADR-0007) and review are the defence; mutation testing of the
  change is advisory evidence, not a gate.
- **A plan change moves the base.** A PR that sets no `passes` may drop a task's dependency or
  change its acceptance names, and a later flip is judged on that new base. Re-planning does this
  on purpose, so the gate does not refuse it. Such a PR is a plan change, reviewed as one, and
  `check-pr` warns about each dependency it drops on a task that does not pass
  (`check_pr_warns_when_a_plan_change_drops_an_open_dependency`). The maintainer decided on
  2026-11-29 that it warns only and is not refused, so that re-plans that loosen a chain need no
  admin bypass.
- **A task PR may leave its `passes` false.** `check-pr` only warns, so that a PR opened before
  this ADR, such as #127, still merges. The task is then ready again once its branch is deleted; a
  PR from `task/<id>` that only sets `passes` repairs it. #139 makes the warning an error once no
  such PR is open.
- **The admin bypass skips `check-pr`.** A PR merged with it can set any `passes`. Only the
  maintainer has it.
- **Anyone with write access can push or delete `task/<id>`.** Agents share one identity, so
  a claim holds against honest mistakes, as the `claims` branch did, not against a session
  that ignores it. A branch pushed by hand is a claim with no check of readiness, and with no
  claim commit `status` names no holder.
- **The claim commit can be rewritten away,** by a squash before the push for example. The
  branch still holds the claim; only its holder is unknown.
- **Old claims are not carried over.** A task or issue claimed on the `claims` branch whose
  branch was never pushed shows as ready.
- **`status` and `ready` read the checkout's plans,** as before: a stale checkout shows stale
  states.

## Consequences

- A task is done when its PR merges, and its dependants are ready at once: no second trip
  through the queue, no bot PR, no approval for it.
- Two systems are left, git (plans, branches, claims) and GitHub's PRs and issues.
- The tests of a flipped task run twice, in the PR and in the queue, instead of three times.
- The maintainer has a few settings to change once, listed in this ADR's PR: the `bot/passes`
  ruleset can go, branch deletion on merge must stay on, and `nami-ci`'s write permissions can
  narrow to issues.

## Alternatives considered

- **Keep `bot/passes`.** Rejected: the lag and the moving parts above.
- **Claims in GitHub (assignees, labels) or Linear.** Rejected: not atomic, and Linear cannot
  check that a task is done. Linear stays deferred as a private inbox for findings.
- **Native GitHub stacked PRs.** Deferred: the local stack covers the need with nothing new.
- **Bundling several tasks into one PR at run time.** Refused: tasks are sized at plan time.
- **Letting a PR set `passes` back to false (#129).** Refused: reopening is the maintainer's
  call, through the admin bypass.

## Evidence

- The maintainer's decision of 2026-11-29 (T1), as relayed by the supervisor session.
- The `bot/passes` PRs, #84 and #123; issue #62.
- Issue #129, refused.
