# ADR-20261201-1512: Four ADRs say what the code does and how plans size tasks

- Date: 2026-12-01
- Deciders: maintainer (point 4 records the maintainer's decision of 2026-11-29)
- Amends: ADR-0019 (the Summary and point 4: what the session-start hook does), ADR-0022
  (point 3, the End to end row: where a UI case is planted), ADR-20261129-1827 (point 3: the
  claim's session ID; point 5: how plans size tasks), ADR-20261129-2041 (point 3: the threads
  the reviewer app opens again)
- Summary: The session-start hook also exports the session's ID as `NAMI_SESSION_ID`, which a
  claim records, and under Claude Code `cargo xtask task claim` refuses to claim without it.
  The ratchet plants a UI case with `// compile-flags: --test` as a benchmark, one without
  compile flags as an example, and refuses other flags. The reviewer app leaves standing a
  thread that a code owner resolved, as ADR-20261129-2029 says. Plans size tasks to one
  approval; a task is still one branch and one PR.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. Four ADRs no longer
say what binds, because later changes moved the mechanism or the decision and left the text
behind:

- **ADR-0019** says the session-start hook fixes `PATH` and checks tool versions. Since #172 it
  also exports the session's ID, and `cargo xtask task claim` needs that ID under Claude Code
  (#174).
- **ADR-20261129-1827**, point 3, says the `claim-session-id` task "still has to make
  `$NAMI_SESSION_ID` real". #172 was that task.
- **ADR-20261129-1827**, point 5, says "plans size tasks to one PR". On 2026-11-29 the
  maintainer decided: "one task = one branch = one PR stays; instead, plans size tasks to one
  approval". PR #131 regrouped the `strict-rust` plan to that rule and quotes it in the plan,
  but `docs/exec-plans/README.md` still says tasks are "reviewable in minutes" (#134).
- **ADR-0022**'s End to end row says every UI case is planted as an example. Since #170, a case
  with `// compile-flags: --test` is planted as a benchmark, because `cargo check
  --all-targets` compiles a benchmark with `--test` and an example without it, so an example
  would compile the case's `#[test]` functions out (#167, #169).
- **ADR-20261129-2041**, point 3, says the reviewer app opens again the threads "that someone
  else resolved". ADR-20261129-2029 point 5 has the app leave a code owner's resolution
  standing, and its `Amends:` line names only ADR-0022 and ADR-20261129-0635, so the two ADRs'
  texts disagree (#165).

Points 1 to 3 below state what the code already does: the merges of #170 and #172, and
ADR-20261129-2029. Point 4 records the maintainer's sizing decision, which no ADR has yet.

## Decision

1. **ADR-0019, Summary and point 4; ADR-20261129-1827, point 3.** The `SessionStart` hook also
   appends `export NAMI_SESSION_ID=<session_id>` to the file that `CLAUDE_ENV_FILE` names, so
   that a claim records the session. The hook exports nothing, and says why, when
   `CLAUDE_ENV_FILE` is not set or the payload's `session_id` is missing or not a safe ID.
   `cargo xtask task claim` refuses a `NAMI_SESSION_ID` that is not 1 to 128 letters, digits,
   `_` and `-` with a letter or digit among them. Under Claude Code (`CLAUDECODE` set), it
   also refuses to claim when `NAMI_SESSION_ID` is not set; outside Claude Code, a claim
   without one records `-`. The agent never makes an ID up: it asks the human for a new
   session, which the hook gives an ID, and says so if that session's start reports that the
   hook could not export one.
2. **ADR-0022, point 3, End to end row.** Read "a UI case planted as an example with a random
   name" as "a UI case planted with a random name: as an example if it has no compile flags,
   or as a benchmark if its only flag is `--test` (`// compile-flags: --test`). Any other flag
   fails the check, since the ratchet cannot reproduce it".
3. **ADR-20261129-2041, point 3.** Read "opens again those that someone else resolved" as
   "opens again those that someone else resolved, except those that a code owner resolved,
   which it leaves standing as ADR-20261129-2029 point 5 says (not on a pull request that the
   owner opened, ADR-20261129-2029 point 2)".
4. **ADR-20261129-1827, point 5.** Read "plans size tasks to one PR" as "plans size tasks to
   one approval". A task is still one branch and one PR, and no PR bundles tasks. Tasks that
   wait for the code owner anyway and share files are one task, as long as a reviewer can read
   its PR in one sitting. Every other task stays on its own, as small as before: one that
   merges on the ratchet's proof (ADR-0022), so that it never waits for the owner, and one
   that edits existing rule code, which waits for the reviewer app's or a code owner's
   approval (ADR-0022) and is reviewed on its own.

## Enforcement

No new mechanism. Points 1 to 3 are enforced where they already were:

- Point 1: `cargo xtask hook session-start` (`xtask/src/hook.rs`, tested by
  `session_start_exports_the_session_id`) and `cargo xtask task claim` (`xtask/src/task.rs`,
  tested by `a_claim_records_the_session_id` and
  `claiming_under_claude_code_needs_a_session_id`, and end to end by
  `claim_under_claude_code_needs_a_session_id` and
  `a_claim_under_claude_code_records_its_session` in `xtask/tests/checkout.rs`).
- Point 2: `is_test_case` and the placements of `xtask/src/ratchet/lint.rs`, with its unit
  tests and `a_test_harness_case_is_checked_end_to_end` in `xtask/tests/ratchet.rs`.
- Point 3: `unsettled` and `reopened` in `xtask/src/review.rs`, as ADR-20261129-2029's
  Enforcement records for its point 5.
- Point 4 has no mechanical check: a task's size is a judgement, and
  `docs/exec-plans/README.md` ("Writing a plan") states the rule for the agents who write
  plans. A plan change alone has no code owner (`.github/CODEOWNERS` names none for
  `docs/exec-plans/`) and merges on the reviewer app's approval. The backstop is the task's
  own PR: a task "that waits for the code owner anyway" is one whose PR touches a path that
  CODEOWNERS names, so the code owner reviews that PR, at its larger size, before it merges.

## Consequences

- The four ADRs, read with this one, say what binds. `AGENTS.md` and
  `docs/exec-plans/README.md` say the same in the same pull request.
- Plans may hold larger tasks than "reviewable in minutes" when the code owner reviews them
  anyway; tasks that merge without the owner stay as small as before.

## Alternatives considered

- **Edit the four ADRs in place.** ADR-20261129-1613, point 3, forbids it: these are not a
  status line, links or a mechanical change applied to every ADR.
- **One ADR per issue.** Four code-owner approvals for a few sentences.
- **Leave point 4 to the README alone.** ADR-20261129-1827 point 5 would then still say "one
  PR" while the plans follow "one approval".

## Evidence

- Issues #134, #165, #169 and #174, filed by `nami-agent[bot]`.
- PR #170 (`xtask/src/ratchet/lint.rs`: `EXAMPLES`, `BENCHES` and `is_test_case`) and PR #172
  (`xtask/src/hook.rs`: `SESSION_ID_VARIABLE`; `xtask/src/task.rs`: the `CLAUDECODE` check and
  its refusal message).
- The maintainer's decision of 2026-11-29, as an agent quoted it in the `strict-rust` plan
  (`docs/exec-plans/active/strict-rust/plan.md`, "Tasks are sized to one approval"), and PR
  #131, which applied it. That quote is the only record in the tree; the code owner's
  approval of this ADR is the decision that puts it in force (ADR-20261129-1613, point 1).
