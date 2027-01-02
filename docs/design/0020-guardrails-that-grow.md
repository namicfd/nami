# ADR-0020: Guardrails that grow: learnings and the pull-request record

- Date: 2026-11-25
- Deciders: maintainer
- Amends: ADR-0008, ADR-0015
- Summary: Agents add guardrails at the lowest rung that works, or record a learning. The PR description lists protected files and guardrail gaps. The `ratchet` check compares the tidy rules and dylint lints of every PR with those of `main` (ADR-0022).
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

## Context

The guardrails are meant to grow with the project: every mistake an agent makes should become a check that stops the next agent from making it. A review of the setup on 2026-11-25 found that nothing made this happen.

- **Nobody was asked to add a rule.** `AGENTS.md` said what to do when a rule is wrong for your case. It never said what to do when a rule is missing. `TIGER_STYLE.md` notes that "a rule that keeps getting broken in review is a candidate for a mechanism", but names no owner and no process.
- **A discovery had nowhere to go.** A session has one task, may touch only that task's `owner_paths` and may leave no debt markers. `docs/exec-plans/`, where unfinished work is recorded, did not exist. What an agent learned ended with its session.
- **Tightening cost as much as loosening.** Every guardrail path is protected (ADR-0015), so a PR that adds a ban waits for the same review as a PR that removes one, and the reviewer cannot tell them apart without reading the diff.
- **A PR is judged by its own gate.** ADR-0015 records this: CI runs the PR's `xtask/`, so a PR that weakens tidy passes tidy.
- **The PR description carried rules that nothing checked.** `AGENTS.md` asks for a list of the protected files a PR changes. No template asked for it and no check read it.

## Decision

### 1. Agents add guardrails

When one of these happens, the agent turns it into a check or records it (point 2):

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

**Scope.** A guardrail that the current task needs goes into the same PR, in its own commit (ADR-0015). Anything else becomes a learning, so that a kernel PR does not also rewrite tidy.

**When an ADR is needed.** A check for a rule that an ADR or `TIGER_STYLE.md` already states needs no new ADR: the decision exists, and only its mechanism is new. A new constraint needs a paragraph in `TIGER_STYLE.md`. A change that reverses or narrows an earlier decision needs a policy ADR: an edit in place of the one that holds the decision, or a new one if none does (ADR-20261129-1613, point 7).

**A new rule that fires on existing code** is fixed by changing that code in the same PR. The rule is never narrowed to make it pass.

### 2. Learnings

`docs/learnings/` holds one Markdown file per learning, named `YYYY-MM-DD-<slug>.md`.

- **Content.** A status line, `## What happened` and `## Proposed guardrail`. The proposal names a rung of the ladder.
- **Status.** `Open`, then `Codified in <rule id, lint or ADR>` when a check enforces it, or `Rejected` with a reason. The PR that adds the check sets the status. Only a human rejects.
- **Access.** The directory is not protected, and any task may add a file to it, whatever its `owner_paths` say. A learning must cost the agent one small file and no review.
- **One file each,** because parallel agents that append to one shared file conflict (ADR-0009 evidence).
- **Open learnings are the guardrail backlog,** next to the planned mechanisms that `cargo xtask rules` prints (ADR-0018). The planner turns them into tasks (ADR-0011), and a janitor session may pick one directly.

### 3. The pull-request description is a record

`.github/pull_request_template.md` has four sections. `cargo xtask pr-body` checks the last two.

| Section | Content | Checked |
|---|---|---|
| `## Summary` | What changed and why. Output changes with before/after numbers (ADR-0008). | no |
| `## Rule changes` | `None`, or each changed check or threshold, whether it tightens or loosens, and the policy ADR that the PR edits or adds for it. | no |
| `## Protected files` | `None`, or every protected path the PR changes, with the reason. | Every changed path that `.github/CODEOWNERS` lists is named, itself or through a directory. |
| `## Guardrail gaps` | `None`, or the learning files the PR adds. | The section is filled in, and every file it names exists. |

`cargo xtask protected` prints the changed protected paths, so the agent does not have to work them out.

### 4. The ratchet shows what a PR loosens

The required check `ratchet` compares a PR's tidy rules and dylint lints with those of `main` (ADR-0022). The judge is the base's own code, not the PR's. A PR that loosens one on purpose lists every cut that the ratchet finds in its policy ADR, and merges only with a code owner's approval of its head commit (ADR-20261222-1448, point 2). The ratchet does not vouch for the trusted core (ADR-0022, point 1), such as tidy's file walk and the allow-lists in `xtask/src/tidy.rs`: look for a loosening there in the diff and under `Rule changes`.

### 5. How review uses this

A guardrail PR that touches a protected path waits for the code owner (ADR-0015). Any other merges on the checks and the reviewer app's approval (ADR-20261222-1353). The two signals say how to read it.

| Signal | The approver checks |
|---|---|
| The policy ADR lists cuts, or `Rule changes` says "loosens" | The policy ADR that the PR edits or adds, first. This is the case ADR-0008 exists for. |
| No cuts, and only additions | That the rule has a firing and a non-firing fixture, that its message names the fix, and that it does not fire on correct code. This should take a minute. |

## Enforcement

- `AGENTS.md`, section "Leave the guardrails stricter than you found them": the triggers, the ladder and the pointer to `docs/playbooks/add-a-guardrail.md`.
- Tidy rule `learning-format`: file name, status line and headings of every learning.
- `.github/pull_request_template.md`, and the `pr body` job in `.github/workflows/guardrails.yml`, which runs `cargo xtask pr-body`.
- The required check `ratchet` (point 4), in `.github/workflows/guardrails.yml`. ADR-0022 and ADR-20261222-1448 say what enforces it.
- `.github/CODEOWNERS` deliberately does not list `docs/learnings/` or `docs/playbooks/`.
- **No mechanism:** whether an agent writes a learning when it should. The PR-body check forces an explicit `None`, nothing more. The sampled audits (ADR-0008) are the place to notice a PR that says `None` and should not.

## Consequences

- A guardrail gap costs an agent one file, and a ban costs one row. The backlog of gaps is in the repo, where the planner and the janitors can read it.
- The approver sees at a glance which cuts the ratchet found in a guardrail PR, and what `Rule changes` says of the rest.
- **The ratchet judges tidy rules and dylint lints only** (ADR-0022). No check compares a loosened clippy level, `clippy.toml` entry or `deny.toml` list with `main`, so it shows in the diff. Tests cover part of this. Two hold some of the style guide's lint tags (ADR-0018, point 4): while the style guide tags a clippy or rustc lint by name, `xtask/tests/clippy_fixtures.rs` fails when the workspace lint table no longer switches that lint on, and `strict_rust_rules_are_tagged`, in `xtask/src/tidy/registry.rs`, fails when the dylint lint `nami_same_type_params` is removed. Others hold some lints and `clippy.toml` bans by name.
- **`pr-body` reads `.github/CODEOWNERS` from the PR's own tree.** A PR that deletes a pattern shortens the list it has to write. GitHub applies the base branch's file, so the review itself is not bypassed.
- More small PRs touch the guardrails. That is intended: they are quick to review, and the alternative is that the gap stays open.

## Alternatives considered

- **Merge tightening-only PRs without review.** Rejected here. Whether a change to `xtask/` only tightens cannot be decided mechanically, and a rule that fires on correct code stalls every agent at once. ADR-0022 has since let additive changes to tidy rules and dylint lints merge without a code owner's approval, on the ratchet's proof.
- **One shared `LEARNINGS.md`.** Rejected. Parallel agents appending to one file conflict, and a long file is read by nobody.
- **A stop hook that asks for learnings at every stop.** Rejected. It costs every session a turn, including sessions that changed nothing. The PR description asks once, at the point where the work is summarised anyway.
- **Labels (`tightens`, `loosens`) set by CI.** Rejected. Workflow tokens are read-only (ADR-0009, `docs/operations/github-setup.md`). The check status and the job summary carry the same information.
- **Keeping learnings in the agent's own memory files.** Rejected. That is local-machine state outside git, invisible to other agents and vendors (the same reasons as ADR-0011).
- **Making the PR-body check required.** Rejected for now. It would block a merge over wording. To revisit if descriptions are left unfilled.

## Evidence

- Review of 2026-11-25: ten planted violations of documented rules passed `just check-full` (ADR-0018 lists them). None of those gaps had been written down anywhere before the review found them.
- ADR-0015, Consequences: "A PR that weakens `justfile`, `xtask/` or `clippy.toml` passes its own gate."
- OpenAI's harness team: agents replicate existing patterns, and custom lints whose messages carry the remediation are the cheapest way to change behaviour ([openai.com](https://openai.com/index/harness-engineering/)).
- Claude Code's guidance on where a rule belongs: an instruction is a request, a hook or a check is enforcement (research report, section on hooks).
- 27.67% of simulated merges of agent PRs conflicted ([arXiv 2604.03551](https://arxiv.org/abs/2604.03551)), which is why learnings are one file each.
