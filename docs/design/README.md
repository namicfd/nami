# Architecture decision records: policy

The rules for how nami is written, tested, reviewed, merged and paid for, and why: review,
merging, CI, protected paths, the rules and checks, the agents' workflow, and anything else that
could loosen a safeguard. The code owner approves every change here. The decisions made within
these rules are the technical ADRs, in [`docs/decisions/`](../decisions/README.md).

**The index** of both kinds is printed by `cargo xtask adr index`: for each ADR its title, its
`- Summary:` line, the successors that its `- Status: Superseded by ADR-…` line names, and the
ADRs whose `- Amends: ADR-…` line names it. It is not committed, so that two pull requests that
each add an ADR never conflict over it (ADR-20261201-1517). The files here are named after their
IDs, so this directory lists them in order.

The process is defined in ADR-0000, amended by ADR-20261128-1856, ADR-20261129-0742,
ADR-20261129-1613 and ADR-20261201-1517. Every ADR on `main` is in force: its pull request was
the proposal, and the merge was the decision. An ADR on `main` is not edited; a new ADR amends or
supersedes it. The exceptions are a `- Status: Superseded by ADR-…` line, links, and a mechanical
change that is applied to every ADR and recorded in the ADR that makes it (ADR-0015,
ADR-20261128-1856, ADR-20261129-1613).

**A new ADR** starts with `cargo xtask adr new --policy <slug>` or `cargo xtask adr new
--technical <slug>`. Its ID is the UTC minute it was started, `ADR-YYYYMMDD-HHMM`, and its file
is `YYYYMMDD-HHMM-<slug>.md`. ADRs 0000 to 0043 keep their numbers. An ADR that changes another
says so in a `- Amends: ADR-…` line.

Research behind these decisions: [the report](../research/ai-agent-swarm-repo-readiness.md) and
[its source notes](../research/ai-agent-swarm-repo-readiness-notes/).
