# Architecture decision records: technical

Decisions made within the rules of [the policy ADRs](../design/README.md): numerics, data
layout, architecture and interfaces. They merge like any change, once the AI review is clean. A
technical ADR never amends or supersedes a policy ADR; a decision that has to is a policy ADR.

**The index** of both kinds is printed by `cargo xtask adr index`. It is not committed, so that
two pull requests that each add an ADR never conflict over it (ADR-20261201-1517). The process,
how to edit an ADR in place and how to start a new one are in
[the policy ADRs' README](../design/README.md).

Research behind these decisions: [the report](../research/ai-agent-swarm-repo-readiness.md) and
[its source notes](../research/ai-agent-swarm-repo-readiness-notes/).
