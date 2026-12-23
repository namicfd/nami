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

The process is defined in ADR-0000, with the details in ADR-20261128-1856, ADR-20261129-0742,
ADR-20261129-1613, ADR-20261201-1517 and ADR-20261222-1352. Every ADR on `main` is in force: its
pull request was the proposal, and the merge was the decision.

**To correct or change an ADR on `main`, edit it in place,** so that it reads true from top to
bottom, and add one line to the end of its header (ADR-20261222-1352, point 3,
which also says whom to name and which three edits need no line):

    - Changed: YYYY-MM-DD, #<pull request>, ruled by <who>: <what changed>

An edit here waits for the code owner. One in `docs/decisions/` merges like any change, and never
changes policy.

**A new ADR is only for a new decision.** It starts with `cargo xtask adr new --policy <slug>` or
`cargo xtask adr new --technical <slug>`. Its ID is the UTC minute it was started,
`ADR-YYYYMMDD-HHMM`, and its file is `YYYYMMDD-HHMM-<slug>.md`. ADRs 0000 to 0043 keep their
numbers. If it also changes a part of an older ADR, it names that part in a `- Amends: ADR-…`
line, or the same pull request edits the part in place.

Research behind these decisions: [the report](../research/ai-agent-swarm-repo-readiness.md) and
[its source notes](../research/ai-agent-swarm-repo-readiness-notes/).
