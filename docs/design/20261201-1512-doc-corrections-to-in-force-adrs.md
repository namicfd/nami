# ADR-20261201-1512: Three ADRs say what the code now does

- Date: 2026-12-01
- Deciders: maintainer
- Amends: ADR-0019 (the Summary and point 4: what the session-start hook does), ADR-0022
  (point 3, the End to end row: where a UI case is planted), ADR-20261129-2041 (point 3: the
  threads the reviewer app opens again)
- Summary: The session-start hook also exports the session's ID as `NAMI_SESSION_ID`, and
  under Claude Code `cargo xtask task claim` refuses to claim without it. The ratchet plants a
  UI case with `// compile-flags: --test` as a benchmark, any other as an example. The
  reviewer app opens again a thread resolved by anyone but itself or a code owner whose
  resolution counts under ADR-20261129-2029.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. Three ADRs no longer
describe what their own mechanisms do, because later changes moved the mechanism and left the
text behind:

- **ADR-0019** says the session-start hook fixes `PATH` and checks tool versions. Since #172 it
  also exports the session's ID, and `cargo xtask task claim` needs that ID under Claude Code
  (#174).
- **ADR-0022**'s End to end row says every UI case is planted as an example. Since #170, a case
  with `// compile-flags: --test` is planted as a benchmark, because `cargo check
  --all-targets` compiles a benchmark with `--test` and an example without it, so an example
  would compile the case's `#[test]` functions out (#167, #169).
- **ADR-20261129-2041**, point 3, says the reviewer app opens again the threads "that someone
  else resolved". ADR-20261129-2029 lets a code owner resolve them, and its `Amends:` line
  names only ADR-0022 and ADR-20261129-0635, so the two ADRs' texts disagree (#165).

None of these is a new rule. Each correction states a decision already made: the merge of
#170 and #172, and ADR-20261129-2029.

## Decision

1. **ADR-0019, Summary and point 4.** The `SessionStart` hook also appends
   `export NAMI_SESSION_ID=<session_id>` to the file that `CLAUDE_ENV_FILE` names, so that a
   claim records the session. Under Claude Code (`CLAUDECODE` set), `cargo xtask task claim`
   refuses to claim when `NAMI_SESSION_ID` is not set; the agent starts a new session rather
   than make an ID up.
2. **ADR-0022, point 3, End to end row.** Read "a UI case planted as an example with a random
   name" as "a UI case planted with a random name, as an example, or as a benchmark if the
   case is a test harness (`// compile-flags: --test`)".
3. **ADR-20261129-2041, point 3.** Read "opens again those that someone else resolved" as
   "opens again those that someone else resolved, except a code owner whose resolution counts
   under ADR-20261129-2029".

## Enforcement

No new mechanism. The rules corrected here are enforced where they already were:

- Point 1: `cargo xtask hook session-start` and `cargo xtask task claim` (`xtask/src/hook.rs`,
  `xtask/src/task.rs`), with their tests in `xtask/tests/checkout.rs`.
- Point 2: the placements of `xtask/src/ratchet/lint.rs`, with its unit tests.
- Point 3: the review gate of `cargo xtask ratchet` and `cargo xtask review post`, as
  ADR-20261129-2029 records.

## Consequences

- The three ADRs, read with this one, say what the code does. `AGENTS.md` and
  `docs/exec-plans/README.md` say the same in the same pull request.
- If this merges before #170 or #172, the text runs ahead of `main` until they land.

## Alternatives considered

- **Edit the three ADRs in place.** ADR-20261129-1613, point 3, forbids it: these are not a
  status line, links or a mechanical change applied to every ADR.
- **One ADR per issue.** Three code-owner approvals for three sentences of correction.

## Evidence

- Issues #165, #169 and #174, filed by `nami-agent[bot]`.
- PR #170 (`xtask/src/ratchet/lint.rs`: `EXAMPLES` and `BENCHES`) and PR #172
  (`xtask/src/hook.rs`: `SESSION_ID_VARIABLE`; `xtask/src/task.rs`: the `CLAUDECODE` check).
