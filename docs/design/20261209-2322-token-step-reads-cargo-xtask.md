# ADR-20261209-2322: The CI app's token step runs only `cargo xtask` as its cargo program

- Date: 2026-12-09
- Deciders: maintainer
- Amends: ADR-20261204-1039 (point 1, the sentence on #458; point 3, the clause on #458 and
  the text forms of #397)
- Summary: In the CI app's token step, `workflow-key-job` reports every command whose program
  is `cargo` and whose second word is not `xtask`, where the rule reads a command start, so
  #458's gap is closed; a `cargo` command inside a `$(` or backtick in double quotes joins
  #397's text forms.

## Context

ADR-20261204-1039 lists, in point 1 and in point 3, a gap of `workflow-key-job` in the CI
app's token step: a `cargo` program other than the allowed `cargo xtask` command passes when
the step's words name that command elsewhere, as in an `echo` (issue #458). Its Consequences
say that the ADR which closes a gap amends point 3. Since ADR-20261129-1613, an ADR on `main`
changes only through a new ADR.

## Decision

1. **ADR-20261204-1039, point 1.** Read "The rule does not check that the one `cargo` program
   is that `cargo xtask` command (#458) or what an `echo` prints" as "Every command in the step
   whose program is `cargo`, where the rule reads a command start, must have `xtask` as its
   second word; the rule does not check what an `echo` prints". The rest of point 1 stands.
2. **ADR-20261204-1039, point 3.** Drop the clause "in the CI app's token step, a `cargo`
   program other than the allowed `cargo xtask` command, when the step's words name that
   command elsewhere, as in an `echo` (issue #458);". Read "such as a quoted first word
   (`"trap"`) in the CI app's token step" as "such as a quoted first word (`"trap"`), or a
   `cargo` command inside a `$(` or backtick in double quotes, whose second word is not
   checked, in the CI app's token step". The rest of the list stands.

## Enforcement

`token_step_problem` in `xtask/src/tidy/text.rs` reports the token step when a command whose
program is `cargo`, as `command_segments` cuts each line, has a second word other than
`xtask`, beside its other checks. The rule's detail in `xtask/src/tidy/registry.rs` says so,
and lists the quoted `$(` and backtick among its known limits. The unit test
`token_step_reads_the_command_only_from_cargo_xtask` and the fixture
`workflow-key-job.fires.fixture` (job `echoed`) pin it.

## Consequences

- The rule only tightens: a step it reported before is still reported.
- A step such as `echo cargo xtask queue failed --run 1` beside
  `echo "$(cargo run --package evil)"` still passes: `command_segments` starts no command at a
  `$(` inside double quotes. Issue #397 holds it with the other text forms.

## Alternatives considered

- **Leave point 3 as it is.** It would list a gap that the code no longer has, for the forms
  the rule reads, which ADR-20261204-1039's Consequences rule out.

## Evidence

- Issue #458.
- PR #761: the check, its tests and the rule's detail.
