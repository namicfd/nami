# Delegation rules that other texts cite here

These two rules stay in this file because other texts name it as where they live:
ADR-20261202-0629 (Enforcement of point 5) and ADR-20261202-1217 (Consequences) for the
first, and `.claude/skills/review-pr/SKILL.md` (step 2) for the second. The procedure for
delegating is in the PM skill that [`SKILL.md`](SKILL.md) points to.

- **Requested work.** An issue that a request includes stays listed by `task ready` until the
  request's PR is open: brief no other agent on it (ADR-20261202-0629 point 5, as
  ADR-20261202-1217 point 6 reads it).
- **One session per checkout.** A checkout or worktree is never shared between sessions:
  every agent gets its own worktree.
