# ADR-0000: Record decisions as ADRs

- Date: 2026-11-24
- Deciders: maintainer
- Summary: Policy lives here, with rationale and an enforcement mechanism.
- Changed: 2026-12-23, #1122, ruled by the maintainer: points 1 and 3 to 6, Enforcement and
  Consequences say what holds since ADR-20261128-1856, ADR-20261129-0742, ADR-20261129-1613,
  ADR-20261201-1517 and ADR-20261222-1352
- Changed: 2026-12-25, #1310, ruled by the maintainer: point 5 and Consequences, the code
  owner's approver may give the approval (ADR-0033, point 7)

## Context

nami is implemented mostly by AI coding agents. Agents cannot ask why a rule exists, and they repeat whatever patterns they find. Decisions therefore have to be written down where an agent can read them, together with the reasoning and the mechanism that enforces them.

## Decision

1. Every decision that constrains how code is written, tested, merged or paid for is recorded as an ADR: a policy ADR in `docs/design/`, a technical one in `docs/decisions/` (ADR-20261129-0742). Its file is `YYYYMMDD-HHMM-<slug>.md`, after its ID, the UTC minute it was started. ADRs 0000 to 0043 keep their numbers (ADR-20261128-1856).
2. Each ADR has the sections **Context**, **Decision**, **Enforcement**, **Consequences**, **Alternatives considered** and **Evidence**. Enforcement names the mechanism (lint, tidy rule, dylint rule, hook, CI job, CODEOWNERS) that makes the rule hold without anyone having to remember it. A rule with no mechanism must say so.
3. An ADR has no status line, with one exception: `- Status: Superseded by ADR-<id>`, which the PR that merges its successor adds (ADR-20261129-1613).
4. An ADR on `main` is edited in place when what it says no longer holds or its decision changes, with a `- Changed:` line in its header. A new ADR is only for a new decision (ADR-20261222-1352).
5. Agents may open PRs that add or edit ADRs. The PR is the proposal, and the merge is the decision (ADR-20261129-1613). Only the code owner decides a policy ADR: `docs/design/` is code-owned (ADR-0008). Their approver may give the approval, but passes a policy choice that no ruling covers to the maintainer (ADR-0033, point 7). A technical ADR merges like any change (ADR-20261129-0742).
6. The index of all ADRs is not committed. `cargo xtask adr index` prints it from the ADRs' headers (ADR-20261201-1517).

## Enforcement

- CODEOWNERS on `docs/design/` (ADR-0008, ADR-0009).
- Tidy (ADR-0006) checks that every ADR has the required sections (`adr-section`), that a status line or a `Changed` line has its form (`adr-status`, `adr-in-force`, `adr-changed`), and that no index is committed (`adr-index-doc`).

## Consequences

- The ADRs are the source of truth for policy. `AGENTS.md` contains only the one-line rules and points here for the reasons.
- Changing a policy costs one edit or one short document, and one code owner's approval. That cost is intended.

## Alternatives considered

- **Policy only in AGENTS.md.** Rejected. Instruction files change agent behaviour but barely change success rates, and long files reduce adherence (research report §1).
- **No written rationale.** Rejected. When agents do not know why a rule exists, they argue with it or route around it.

## Evidence

- Research report: [`docs/research/ai-agent-swarm-repo-readiness.md`](../research/ai-agent-swarm-repo-readiness.md), sections on context files and on progressive disclosure.
