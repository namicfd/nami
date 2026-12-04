# ADR-20261204-0500: The stop gate also skips the merge base with origin/main

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0019 (point 1: which trees skip the stop gate)
- Summary: The stop gate skips a working state that equals the merge base with `main` or the
  merge base with `origin/main` (on `main` itself, only the latter), or the last passing run.
  Every other state runs the gate, as before.

## Context

ADR-0019, point 1, skips the stop gate for a working state that equals "the tree of the merge
base with `main` (nothing differs from `main`)", and on `main` itself takes `origin/main` as the
base. The code also fell back to `origin/main` when there was no local `main`, but it used
only the first of the two that gave a merge base.

Local `main` lags `origin/main`. It moves only when someone fast-forwards it, every few hours,
while `origin/main` gets about 28 commits a day. Agents branch their worktrees from
`origin/main`. A worktree that changed nothing, such as a review or an investigation that only
reads, then has the tree of `origin/main`'s merge base, not of `main`'s, and at every stop and
subagent stop the hook ran the whole `just check dylint` cold in it: a full build, the tests and
the lints, for no change (#359). On the maintainer's machine, where many sessions run at once,
that costs the host's CPU.

Both bases mean "nothing differs from `main`": `origin/main` is `main` as GitHub holds it, as
of the last fetch. Nearly every commit on it passed CI in the merge queue. The exception is a
pull request that the admin role merged with the bypass of ADR-0017, point 5, which skips the
other required checks; only the maintainer holds that role. ADR-0017 is superseded, but the
ADRs in force say the same: the admin bypass skips `check-pr` and only the maintainer has it
(ADR-20261129-1827, Enforcement), and it skips every other check (ADR-20261129-2029,
Alternatives considered). This ADR counts such commits as
known good for the stop gate too: they are `main`, which ADR-0019 already trusts, and an agent
cannot make one. The maintainer decides on this rule as written here by approving its pull
request (ADR-20261129-1613).

## Decision

1. **The stop gate skips a working state only when its fingerprint equals:**
   - the tree of the merge base of `HEAD` with `main`, or with `origin/main`, each where git
     gives one; on the branch `main` itself only `origin/main` counts, so that commits made
     directly on `main` are still checked; or
   - the fingerprint of the last run that passed.
2. **Every other state runs the gate**, as ADR-0019 says, and a state that git cannot
   fingerprint runs it too. The rest of ADR-0019 holds unchanged.

## Enforcement

- Point 1: `hook::base_trees` in `xtask/src/hook.rs` returns the merge-base tree for each of
  `BASE_BRANCHES` except the checked-out branch, and `hook::gate_decision` skips only on one of
  them or on the last pass. The tests `an_unchanged_worktree_is_skipped_while_main_lags`,
  `committed_work_runs_the_gate_until_it_passes` and `base_falls_back_to_origin_main` in
  `xtask/tests/checkout.rs`, and `gate_runs_unless_the_state_is_known_good` in `hook.rs`, pin
  which states skip and which run.
- The `AGENTS.md` line "unless your tree equals `main` or the last tree that passed" stays true:
  both bases are `main`.

## Consequences

- An unchanged worktree made from `origin/main` stops at once, also while local `main` lags.
- No state that an agent changed is newly skipped, as long as `refs/remotes/origin/main` names
  what GitHub's `main` held at a fetch: a commit that the merge queue, or the maintainer through
  the admin bypass, wrote.
- Known limit: the ref is local. An agent that runs `git update-ref refs/remotes/origin/main
  HEAD` makes its own committed state a base, and the gate then skips it. That is a deliberate
  act whose only purpose is to defeat the gate, like the same command on local `main` before
  this ADR; the stop gate gives fast feedback to honest agents, and CI still checks every pull
  request and every merge-queue entry (`.github/workflows/ci.yml`).
- Known gap, older than this ADR: the merge base with local `main` can be a commit that CI never
  saw, made on local `main` before the agent switched branch. #376 proposes to count it only
  when `origin/main` also contains it. CI still checks every pull request and every merge-queue
  entry (`.github/workflows/ci.yml`).

## Alternatives considered

- **Use only `origin/main`.** Loses the skip for a checkout whose `origin/main` is older than
  its local `main`, and for a clone without a remote, and changes more than #359 needs.
- **Fast-forward local `main` more often.** Depends on a human or a session remembering to, and
  still leaves the hours between.

## Evidence

- #359: the stop gate ran the full gate on unchanged worktrees while local `main` lagged.
- `an_unchanged_worktree_is_skipped_while_main_lags` reproduces it: a clone whose local `main`
  lags its fetched `origin/main`, with `work` started from `origin/main`.
