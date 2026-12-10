# ADR-20261209-2322: The CI app's token step runs only `cargo xtask` as its cargo program

- Date: 2026-12-09
- Deciders: maintainer
- Amends: ADR-20261204-1039 (point 1, the words on #458; point 3, the clause on #458)
- Summary: In the CI app's token step, `workflow-key-job` reports every `cargo` program whose
  second word is not `xtask`, so #458's gap is closed and ADR-20261204-1039 no longer lists it.

## Context

ADR-20261204-1039 lists, in point 1 and in point 3, a gap of `workflow-key-job` in the CI
app's token step: a `cargo` program other than the allowed `cargo xtask` command passes when
the step's words name that command elsewhere, as in an `echo` (issue #458). Its Consequences
say that the ADR which closes a gap amends point 3. Since ADR-20261129-1613, an ADR on `main`
changes only through a new ADR.

## Decision

1. **ADR-20261204-1039, point 1.** Read "The rule does not check that the one `cargo` program
   is that `cargo xtask` command (#458) or what an `echo` prints" as "The rule does not check
   what an `echo` prints". The rest of point 1 stands.
2. **ADR-20261204-1039, point 3.** Drop the clause "in the CI app's token step, a `cargo`
   program other than the allowed `cargo xtask` command, when the step's words name that
   command elsewhere, as in an `echo` (issue #458);". The rest of the list stands.

## Enforcement

`token_step_problem` in `xtask/src/tidy/text.rs` reports the token step when a `cargo` program
that `script_commands` finds, also inside `$(..)` and backticks, has a second word other than
`xtask`, beside its other checks. The rule's detail in `xtask/src/tidy/registry.rs` says so.
The unit test `token_step_reads_the_command_only_from_cargo_xtask` and the fixture
`workflow-key-job.fires.fixture` (job `echoed`) pin it.

## Consequences

- The rule only tightens: a step it reported before is still reported.

## Alternatives considered

- **Leave points 1 and 3 as they are.** They would list a gap that the code no longer has,
  which ADR-20261204-1039's Consequences rule out.

## Evidence

- Issue #458.
- PR #761: the check, its tests and the rule's detail.
