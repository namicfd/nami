# ADR-0020: Guardrails that grow: findings and the pull-request record

- Date: 2026-11-25
- Deciders: maintainer
- Amends: ADR-0008, ADR-0015
- Summary: Agents add guardrails at the lowest rung that works, or file an issue (ADR-0021). The PR description lists the rule changes and the issues that the work filed. The `ratchet` check compares the tidy rules and dylint lints of every PR with those of `main` (ADR-0022).
- Changed: 2026-12-23, #1122, ruled by the maintainer: "When an ADR is needed" and the tables of
  points 3 and 5, the policy ADR has no status (ADR-20261129-1613) and may be an edit in place
  (ADR-20261222-1352); point 2, the rules document is not committed (ADR-20261201-1517)
- Changed: 2026-12-23, #1178, ruled by the maintainer: point 5 and Consequences, who approves a
  guardrail PR (ADR-20261222-1353)
- Changed: 2027-01-02, #1404, ruled by the maintainer: Consequences, two tests hold some of
  the style guide's lint tags, since the doc-tag check is gone (ADR-20261223-0701), and the ratchet
  stands where the base gate did (ADR-20261222-1448)
- Changed: 2027-01-02, #1411, ruled by the maintainer: the title, the Summary, points 4 and 5,
  Enforcement, Consequences and the first alternative, the base gate is gone and the ratchet's
  cuts are the signal (ADR-20261222-1448)
- Changed: 2027-01-02, #1413, ruled by the maintainer: the title, the Summary,
  Context, points 1 to 3, Enforcement, Consequences, the alternatives and Evidence, a finding is an
  issue (ADR-0021) and the PR description has no list of protected files (ADR-20261222-2013)

## Context

The guardrails are meant to grow with the project: every mistake an agent makes should become a check that stops the next agent from making it. A review of the setup on 2026-11-25 found that nothing made this happen.

- **Nobody was asked to add a rule.** `AGENTS.md` said what to do when a rule is wrong for your case. It never said what to do when a rule is missing. `TIGER_STYLE.md` notes that "a rule that keeps getting broken in review is a candidate for a mechanism", but names no owner and no process.
- **A discovery had nowhere to go.** A session has one task, may touch only that task's `owner_paths` and may leave no debt markers. `docs/exec-plans/`, where unfinished work is recorded, did not exist. What an agent learned ended with its session.
- **Tightening cost as much as loosening.** Every guardrail path is protected (ADR-0015), so a PR that adds a ban waits for the same review as a PR that removes one, and the reviewer cannot tell them apart without reading the diff.
- **A PR is judged by its own gate.** ADR-0015 records this: CI runs the PR's `xtask/`, so a PR that weakens tidy passes tidy.
- **The PR description carried rules that nothing checked.** `AGENTS.md` asked for a list of the protected files a PR changes. No template asked for it and no check read it.

## Decision

### 1. Agents add guardrails

When one of these happens, the agent turns it into a check or files an issue (point 2):

- a bug, or a wrong turn that cost time, would have been caught by a check;
- a reviewer says something that no check enforces;
- an error message did not say how to fix the problem;
- a rule fired on correct code.

**The ladder.** Use the lowest rung that catches the problem. Lower rungs are cheaper to add, cheaper to review and harder to get around.

| Rung | Mechanism | Typical cost |
|---|---|---|
| 1 | A type, or the compiler (`no_std`, a newtype, a private field) | a design change |
| 2 | A clippy lint in the workspace table, or a ban in `clippy.toml` with a reason | one line |
| 3 | A row in a tidy ban table (ADR-0018) | one row and two fixtures |
| 4 | A tidy rule | a visitor method, a registry entry and two fixtures |
| 5 | A dylint lint | a lint pass and a UI test, on the pinned nightly |
| 6 | A reference or invariant test (ADR-0007) | a reference PR, written by another session |
| 7 | A playbook in `docs/playbooks/`, or a paragraph in `TIGER_STYLE.md` tagged `[review]` | prose |
| 8 | A line in `AGENTS.md` | prose that every session pays for |

Rungs 7 and 8 are requests, not guarantees (ADR-0006). They are for what cannot be checked.

**Scope.** A guardrail that the current task needs goes into the same PR, in its own commit (ADR-0015). Anything else becomes an issue (point 2), so that a kernel PR does not also rewrite tidy.

**When an ADR is needed.** A check for a rule that an ADR or `TIGER_STYLE.md` already states needs no new ADR: the decision exists, and only its mechanism is new. A new constraint needs a paragraph in `TIGER_STYLE.md`. A change that reverses or narrows an earlier decision needs a policy ADR: an edit in place of the one that holds the decision, or a new one if none does (ADR-20261129-1613, point 7).

**A new rule that fires on existing code** is fixed by changing that code in the same PR. The rule is never narrowed to make it pass.

### 2. A finding outside the task is an issue

A guardrail gap that the current task does not need fixed becomes a GitHub issue of kind `guardrail-gap`. ADR-0021 decides how issues are filed, trusted and claimed.

- **Filing.** `cargo xtask issue file --kind guardrail-gap <file>`. The body says what happened and proposes a fix that names a rung of the ladder.
- **Access.** Any session may file one, whatever its task's `owner_paths` say. It costs the agent one small file and no review.
- **Open `guardrail-gap` issues are the guardrail backlog,** next to the planned mechanisms that `cargo xtask rules` prints (ADR-0018). Another session claims one and fixes it in one small PR.

### 3. The pull-request description is a record

`.github/pull_request_template.md` has three sections. `cargo xtask pr-body` checks the last one.

| Section | Content | Checked |
|---|---|---|
| `## Summary` | What changed and why. Output changes with before/after numbers (ADR-0008). | no |
| `## Rule changes` | `None`, or each changed check or threshold, whether it tightens or loosens, and the policy ADR that the PR edits or adds for it. | no |
| `## Follow-up issues` | `None`, or every issue that the work filed, as `#<number>` (ADR-0021, point 4). | The section says `None` or names issues, and the bot or a code owner opened each issue it names. |

On a branch `task/issue-<number>`, `cargo xtask pr-body` also checks that the description closes that issue, as `Fixes #<number>` does.

The description does not list the protected files that a PR changes, because GitHub shows them to the code owner (ADR-20261222-2013, point 5). `cargo xtask protected` prints them, so that the agent can put them in a commit of their own (ADR-0015).

### 4. The ratchet shows what a PR loosens

The required check `ratchet` compares a PR's tidy rules and dylint lints with those of `main` (ADR-0022). The judge is the base's own code, not the PR's. A PR that loosens one on purpose lists every cut that the ratchet finds in its policy ADR, and merges only with a code owner's approval of its head commit (ADR-20261222-1448, point 2). The ratchet does not vouch for the trusted core (ADR-0022, point 1), such as tidy's file walk and the allow-lists in `xtask/src/tidy.rs`: look for a loosening there in the diff and under `Rule changes`.

### 5. How review uses this

A guardrail PR that touches a protected path waits for the code owner (ADR-0015). Any other merges on the checks and the reviewer app's approval (ADR-20261222-1353). The two signals say how to read it.

| Signal | The approver checks |
|---|---|
| The policy ADR lists cuts, or `Rule changes` says "loosens" | The policy ADR that the PR edits or adds, first. This is the case ADR-0008 exists for. |
| No cuts, and only additions | That the rule has a firing and a non-firing fixture, that its message names the fix, and that it does not fire on correct code. This should take a minute. |

## Enforcement

- `AGENTS.md`, section "When a check is missing": the triggers, the ladder and the pointer to `docs/playbooks/add-a-guardrail.md`.
- `cargo xtask issue file`: the sections of an issue's body, and its one kind label (ADR-0021).
- `.github/pull_request_template.md`, and the `pr body` job in `.github/workflows/pr-body.yml`, which runs `cargo xtask pr-body`.
- The required check `ratchet` (point 4), in `.github/workflows/guardrails.yml`. ADR-0022 and ADR-20261222-1448 say what enforces it.
- `.github/CODEOWNERS` deliberately does not list `docs/playbooks/`.
- **No mechanism:** whether an agent files an issue when it should. The PR-body check forces an explicit `None` or a list of issues, nothing more. The sampled audits (ADR-0008) are the place to notice a PR that says `None` and should not.

## Consequences

- A guardrail gap costs an agent one issue, and a ban costs one row. `cargo xtask task ready` lists the issues that a session may claim, next to the plan tasks.
- The approver sees at a glance which cuts the ratchet found in a guardrail PR, and what `Rule changes` says of the rest.
- **The ratchet judges tidy rules and dylint lints only** (ADR-0022). No check compares a loosened clippy level, `clippy.toml` entry or `deny.toml` list with `main`, so it shows in the diff. Tests cover part of this. Two hold some of the style guide's lint tags (ADR-0018, point 4): while the style guide tags a clippy or rustc lint by name, `xtask/tests/clippy_fixtures.rs` fails when the workspace lint table no longer switches that lint on, and `strict_rust_rules_are_tagged`, in `xtask/src/tidy/registry.rs`, fails when the dylint lint `nami_same_type_params` is removed. Others hold some lints and `clippy.toml` bans by name.
- More small PRs touch the guardrails. That is intended: they are quick to review, and the alternative is that the gap stays open.

## Alternatives considered

- **Merge tightening-only PRs without review.** Rejected here. Whether a change to `xtask/` only tightens cannot be decided mechanically, and a rule that fires on correct code stalls every agent at once. ADR-0022 has since let additive changes to tidy rules and dylint lints merge without a code owner's approval, on the ratchet's proof.
- **One shared `LEARNINGS.md`.** Rejected. Parallel agents appending to one file conflict, and a long file is read by nobody.
- **A stop hook that asks for findings at every stop.** Rejected. It costs every session a turn, including sessions that changed nothing. The PR description asks once, at the point where the work is summarised anyway.
- **Labels (`tightens`, `loosens`) set by CI.** Rejected. Workflow tokens are read-only (ADR-0009, `docs/operations/github-setup.md`). The check status and the job summary carry the same information.
- **Keeping findings in the agent's own memory files.** Rejected. That is state on one machine, invisible to other agents and vendors (the same reasons as ADR-0011).
- **Making the PR-body check required.** Rejected for now. It would block a merge over wording. To revisit if descriptions are left unfilled.

## Evidence

- Review of 2026-11-25: ten planted violations of documented rules passed `just check-full` (ADR-0018 lists them). None of those gaps had been written down anywhere before the review found them.
- ADR-0015, Consequences: "A PR that weakens `justfile`, `xtask/` or `clippy.toml` passes its own gate."
- OpenAI's harness team: agents replicate existing patterns, and custom lints whose messages carry the remediation are the cheapest way to change behaviour ([openai.com](https://openai.com/index/harness-engineering/)).
- Claude Code's guidance on where a rule belongs: an instruction is a request, a hook or a check is enforcement (research report, section on hooks).
- 27.67% of simulated merges of agent PRs conflicted ([arXiv 2604.03551](https://arxiv.org/abs/2604.03551)), which speaks against one shared file of findings.
