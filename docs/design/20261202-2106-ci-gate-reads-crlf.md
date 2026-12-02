# ADR-20261202-2106: The CI gate test reads a CRLF workflow

- Date: 2026-12-02
- Deciders: maintainer
- Summary: `workflow_recipes` in `xtask/tests/ci_gate_recipes.rs` reads `\r\n` as `\n` and
  checks the workflow as usual. It still fails a workflow with a lone `\r` (one not followed by
  `\n`), U+0085, U+2028 or U+2029 anywhere in it.

## Context

`ci_gate_runs_every_check_full_recipe_once` reads `.github/workflows/ci.yml` line by line, with
`str::lines`, to prove that the jobs `gate` needs run every recipe of `just check-full`. PR #273
made it fail any workflow containing `\r`, U+0085, U+2028 or U+2029. A YAML parser can break a
line at those characters where `str::lines` does not, so a key such as `if: false` could hide
inside what this reader takes for one line.

That ban also caught `\r\n`, though YAML and `str::lines` both read `\r\n` as one line break, so
it can hide nothing. A CRLF checkout, such as Windows with `core.autocrlf`, failed the test
(#286). The doc and message also said that YAML breaks lines at U+0085, U+2028 and U+2029, which
holds for YAML 1.1 but not for YAML 1.2 (section 5.4), which breaks only at LF and CR.

The test now passes for a CRLF workflow that it used to fail, so it is easier to pass. This ADR
records that change (`.claude/agents/tigerstyle-reviewer.md`, item 1).

## Decision

1. `workflow_recipes` replaces each `\r\n` with `\n`, then reads the result.
2. After that replacement, any `\r`, U+0085, U+2028 or U+2029 fails the workflow. A lone `\r`
   breaks a line in YAML 1.1 and 1.2. The other three break a line in YAML 1.1, so a parser that
   follows it could see a key that this reader does not.

## Enforcement

`needed_jobs_are_plain_yaml` in `xtask/tests/ci_gate_recipes.rs` covers both rules. It has one
failing case for a lone `\r` in a step's line, one in a script, and one among `\r\n` line ends,
including `\r\r\n`. It also has one failing case for each of U+0085, U+2028 and U+2029, and one
CRLF workflow that reads.

## Consequences

- A workflow checked out with CRLF line ends passes the test whenever its LF form does.
- Nothing that was hidden from the reader before is now visible to YAML only. The one new input
  that passes, `\r\n`, reads as one break in YAML and in `str::lines`.

## Alternatives considered

- **Keep rejecting every `\r` and explain why in the doc.** #286 offers this. It lost because a
  CRLF checkout is an ordinary setup, and failing it guards nothing.
- **Allow U+0085, U+2028 and U+2029, as YAML 1.2 does.** It lost because the parser that GitHub
  Actions uses is not pinned to a YAML version here, and rejecting the characters costs nothing.

## Evidence

- #286, filed from the CI review of PR #273.
- YAML 1.2.2, section 5.4 (line break characters), and YAML 1.1, section 4.1.4.
