# ADR-20261201-2148: Supervisor briefs for agents

- Date: 2026-12-01
- Deciders: maintainer
- Summary: The maintainer's supervisor session (the `chief-of-staff` skill) briefs agents. A
  brief may cap fix rounds, stack tasks at most three deep, and park a PR. It carries the
  sandbox's working rules. An agent may queue its own PR only when `nami-reviewer[bot]`
  approved its head, and either AGENTS.md sends it to no human or the code owner approved that
  same head.
- Changed: 2026-12-25, #1310, ruled by the maintainer: the Summary, point 5 and
  Enforcement, the code owner's approver may give the approval (ADR-0033, point 7)

## Context

Since 2026-11-28 the maintainer has run a supervisor session that writes no code itself. It
starts Paseo agent sessions, each in its own worktree in the sandbox (ADR-0032), and briefs
them. Its practice is now written down as the skill `.claude/skills/chief-of-staff/`. The skill
restates AGENTS.md and the ADRs, which outrank it.

The CI review of the PR that adds the skill (#195) found parts of its brief template that
AGENTS.md and the ADRs do not record, and ADR-20261129-0742 point 1 makes the agents' workflow
policy. Points 2 to 6 record the supervisor's practice. Two numbers in them are new here, not
practice: the default of two fix rounds (point 2) and the cap of three levels (point 3).
Stacking itself is ADR-20261129-1827 point 4. Each part came from a cost that the supervisor
saw:

- **Fix rounds:** the reviewer is stateless and finds new points in each round. #138 took six
  CI rounds and #147 five, each a push and a paid review.
- **Stack depth:** while a PR waits for the maintainer, its follow-up task would otherwise sit
  idle. Deep stacks cost a rebase at each level when a lower PR changes.
- **Parking:** the maintainer put #141 on hold for days. A ready PR would have kept running
  paid reviews.
- **Queueing:** agents queued PRs that no human had to approve, such as additive rule-path
  PRs, so that the supervisor did not have to wake them only to queue.
- **Working rules:** agent sessions broke in the sandbox in repeatable ways. Each item of
  point 6 below that guards against a failure names it.

## Decision

1. **The supervisor.** The maintainer may run a session with the `chief-of-staff` skill. It
   writes no code itself: every change goes to an agent in its own worktree, through a brief.
   It queues only what point 5 allows. The skill restates AGENTS.md and the ADRs for that
   session, and where they conflict, they win.
2. **Fix rounds.** A brief may cap the rounds an agent spends on review findings. The default,
   new in this ADR, is two after the PR is marked ready. At the cap, the agent reports and
   stops. A blocking finding that is left goes to the maintainer. Only a gap that
   ADR-20261129-1954 point 3 allows goes to a filed issue instead. A cap only shortens work;
   it settles no thread.
3. **Stack depth.** A brief may start a task stacked on a pending dependency, as
   ADR-20261129-1827 point 4 allows, at most three levels deep (a cap new in this ADR).
4. **Parking.** The supervisor may park a PR when the maintainer puts it on hold:
   1. its agent stops;
   2. the PR goes back to draft, so no paid review runs;
   3. its state goes to the supervisor's memory;
   4. the agent is archived.
5. **Queueing.** An agent, or the supervisor, may queue a PR with
   `gh pr merge <n> --match-head-commit <full head SHA>` only when `nami-reviewer[bot]`
   approved that head, and either the code owner approved that same head, in person or
   through their approver (ADR-0033, point 7), or AGENTS.md sends the PR to no human. It
   does that when all of these hold:
   - every protected path it touches ("Protected paths") is a rule path that AGENTS.md lets
     merge on the `ratchet` and `nami-reviewer[bot]`'s approval, never a manifest;
   - nothing in it could loosen a safeguard;
   - it is not `changes-results`.

   In doubt, the PR goes to the maintainer: the agent reports and stops, and it is woken to
   queue only after the code owner has approved the same head.
6. **Working rules in every brief.** A brief carries the rules that AGENTS.md already states
   by pointing to them: `git push origin <branch>`, the `GH_TOKEN` prefix, reading issues only
   with `cargo xtask issue show`, filing findings outside the task as issues, and never
   cancelling, deleting or disabling anything in Actions. It points to ADR-0032 for what the
   sandbox forbids: no `push -u`, since the shared git config is read-only. It also carries
   this recorded practice for agent sessions in the sandbox:
   - **No git stash.** The stash is shared by every worktree of a checkout, so one session
     can pop another's changes.
   - **Wait in the foreground.** An agent that waits for CI, the reviewer or a merge does so
     with a blocking command, in the same turn. It does not use ScheduleWakeup, and it runs its
     subagents in the foreground. A session that ends its turn while waiting is never woken,
     and a background subagent dies with its turn. An agent never waits or polls for a
     human: it reports and stops.
   - **Files through the editor, not heredocs.** Files are written with the Write or Edit
     tools, and commit messages and PR bodies are passed from files (`-F`, `--body-file`). A
     heredoc that ended early once ran runbook text as commands (#69).
   - **No tight API loops.** All agents share the bot's GitHub rate limits. A pagination loop
     stops when its cursor stops changing.
   - **No secrets or personal details out.** An agent never prints the bot's token. It never
     puts the maintainer's personal details in a request to any service: a web request, an
     issue, a PR or a commit.
   - **No raw memories to agents.** The supervisor never hands an agent its raw memories,
     which hold the maintainer's words and personal details. What it hands over carries no
     personal details, money or quota figures, credential or Paseo IDs, or provider name. A
     brief may still quote a maintainer's dated decision about the repo, and carry the
     sandbox's environment prefixes.
   - **Rewrites only where the rules call for them,** pushed with `--force-with-lease`: a
     stacked branch onto `main` (`docs/exec-plans/README.md`), or a merge-queue failure on
     the failing PR's own branch (ADR-0021 point 6). Otherwise an agent adds commits. A
     refused force-push is reported, not worked around.

## Enforcement

- **Points 1 to 4 and 6:** review only. The skill lives under `.claude/`, which is code-owned,
  so the code owner approves every change to it. Nothing checks a brief mechanically. The
  sandbox (ADR-0032) and the auto-mode permission checks refuse some of point 6's failures,
  not all.
- **Point 5:** `main`'s ruleset still decides what can merge, whoever queues: the required
  checks, the approval of the last push, the code owner's review of protected paths, and the
  `ratchet`'s class for rule paths. Queueing adds no way past them. That an agent queues only
  what point 5 allows, and sends a PR to the maintainer when in doubt, is review only.

## Consequences

- The supervisor's briefs carry no rule that is written nowhere: each one is in AGENTS.md, in
  an ADR, or here.
- Agents queue the PRs that need no human, so the maintainer is asked only for the PRs that
  AGENTS.md sends to them.
- Whether a change could loosen a safeguard is judged first by the agent and
  `nami-reviewer[bot]`, as it already was for every PR that reaches the queue without the
  maintainer. Point 5 sends every doubtful case to the maintainer.

## Alternatives considered

- **Put these rules in AGENTS.md.** Every agent would read them, but points 2 to 5 apply only
  when the supervisor briefs one. AGENTS.md stays for rules every session needs. Point 6 could
  move there later if sessions outside the supervisor's briefs keep breaking the same way.
- **Remove them from the brief.** Agents would loop on findings, idle on approvals, and repeat
  the sandbox failures, which are the costs listed under Context.
- **Leave them unrecorded.** The CI review blocks that: the agents' workflow is policy
  (ADR-20261129-0742).

## Evidence

- The CI review of #195, which found that the brief's rules were written nowhere.
- #138's six CI review rounds, #147's five, and #141 parked as a draft (2026-11-30).
- Agents queuing their own bot-approved PRs, such as #148, which merged without a maintainer
  step.
- Reviewer sessions that ended their turn while their subagents ran, and posted nothing
  (2026-11-28); a runaway GraphQL query that used up the shared rate limit (2026-12-01).
