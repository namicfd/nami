# ADR-20261201-2148: Supervisor briefs for agents

- Date: 2026-12-01
- Deciders: maintainer
- Summary: The maintainer's supervisor session (the `chief-of-staff` skill) briefs agents. A
  brief may cap fix rounds, stack tasks, and park a PR. An agent may queue its own PR only when
  `nami-reviewer[bot]` approved its head and AGENTS.md sends it to no human.

## Context

Since 2026-11-28 the maintainer has run a supervisor session that does no repo work itself. It
starts Paseo agent sessions, each in its own worktree in the sandbox (ADR-0010 phase 1,
ADR-0032), and briefs them. Its practice is now written down as the skill
`.claude/skills/chief-of-staff/`. The skill restates AGENTS.md and the ADRs, which outrank it.

Four parts of its brief template are not in AGENTS.md or any ADR. The CI review of the PR that
adds the skill (#195) found them, and ADR-20261129-0742 point 1 makes the agents' workflow
policy. Each part came from a cost that the supervisor saw:

- **Fix rounds:** the reviewer is stateless and finds new points in each round. #138 took six
  CI rounds and #147 five, each a push and a paid review.
- **Stacking:** while a PR waits for the maintainer, its follow-up task would otherwise sit
  idle.
- **Parking:** the maintainer put #141 on hold for days. A ready PR would have kept running
  paid reviews.
- **Queueing:** agents queued PRs that no human had to approve, such as additive rule-path
  PRs, so that the supervisor did not have to wake them only to queue.

## Decision

1. **The supervisor.** The maintainer may run a session with the `chief-of-staff` skill. It
   changes nothing in the repository itself: every change goes to an agent in its own
   worktree, through a brief. The skill restates AGENTS.md and the ADRs for that session, and
   where they conflict, they win.
2. **Fix rounds.** A brief may cap the rounds an agent spends on review findings, by default
   two after the PR is marked ready. At the cap, the agent reports and stops. A blocking
   finding that is left goes to the maintainer. Only a gap that ADR-20261129-1954 point 3
   allows goes to a filed issue instead. A cap only shortens work; it settles no thread.
3. **Stacking.** A brief may start a task stacked on a pending dependency, as
   ADR-20261129-1827 point 4 allows, at most three levels deep. Each PR still opens only after
   the one below it has merged.
4. **Parking.** The supervisor may park a PR when the maintainer puts it on hold:
   1. its agent stops;
   2. the PR goes back to draft, so no paid review runs;
   3. its state goes to the supervisor's memory;
   4. the agent is archived.
5. **Queueing.** An agent, or the supervisor, may queue a PR with
   `gh pr merge <n> --match-head-commit <full head SHA>` only when both of these hold:
   - `nami-reviewer[bot]` approved that head;
   - AGENTS.md sends the PR to no human. It touches no protected path ("Protected paths"),
     its rule-path changes are additive, it loosens no safeguard, and it is not
     `changes-results`.

   Otherwise the agent reports and stops. It is woken to queue after the maintainer has
   approved the same head.

## Enforcement

- **Points 1 to 4:** review only. The skill lives under `.claude/`, which is code-owned, so
  the maintainer approves every change to it. Nothing checks a brief mechanically.
- **Point 5:** `main`'s ruleset still decides what can merge, whoever queues: the required
  checks, the approval of the last push, the code owner's review of protected paths, and the
  `ratchet`'s class for rule paths. Queueing adds no way past them. That an agent queues only
  what point 5 allows is review only.

## Consequences

- The supervisor's briefs carry no rule that is written nowhere: each one is in AGENTS.md, in
  an ADR, or here.
- Agents queue the PRs that need no human, so the maintainer is asked only for the PRs that
  AGENTS.md sends to them.
- **Known gap:** an agent could queue a PR that loosens a safeguard outside the protected and
  rule paths, if `nami-reviewer[bot]` missed the loosening. The same gap exists without this
  ADR, since that approval alone lets such a PR merge. It closes only with checks for
  loosenings outside the rule paths, such as the planned determinism hash for output bits.

## Alternatives considered

- **Put these rules in AGENTS.md.** Every agent would read them, but they apply only when the
  supervisor briefs one. AGENTS.md stays for rules every session needs.
- **Remove them from the brief.** Agents would loop on findings and idle on approvals, which
  are the costs listed under Context.
- **Leave them unrecorded.** The CI review blocks that: the agents' workflow is policy
  (ADR-20261129-0742).

## Evidence

- The CI review of #195, which found that the brief's rules were written nowhere.
- #138's six CI review rounds, #147's five, and #141 parked as a draft (2026-11-30).
- Agents queuing their own bot-approved PRs, such as #148, which merged without a maintainer
  step.
