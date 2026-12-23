# ADR-20261204-0914: A stop-gate base counts only if origin/main contains it

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0019 (point 1: which trees skip the stop gate)
- Summary: The stop gate skips a working state that equals the merge base with `main` or with
  `origin/main` only if `origin/main` contains that merge base (on `main` itself, only the
  merge base with `origin/main` counts), or that equals the last passing run. Every other
  state runs the gate.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the merge base with `origin/main` and its
  reasons, folded in from the ADR that decided it

## Context

ADR-0019, point 1, skipped the stop gate for a working state that equals the tree of the merge
base with `main`, and on `main` itself took `origin/main` as the base.

Local `main` lags `origin/main`. It moves only when someone fast-forwards it, every few hours,
while `origin/main` gets about 28 commits a day. Agents branch their worktrees from `origin/main`.
A worktree that changed nothing, such as a review that only reads, then has the tree of
`origin/main`'s merge base, not of `main`'s, and at every stop the hook ran the whole gate cold in
it, for no change (#359). So the merge base with `origin/main` counts too. Both mean "nothing
differs from `main`": `origin/main` is `main` as GitHub holds it, as of the last fetch. Nearly
every commit on it passed CI in the merge queue. The exception is a pull request that the
maintainer merged with the admin bypass, which only they hold; such commits are `main`, which
ADR-0019 already trusts, and an agent cannot make one.

Local `main`, though, can hold a commit that CI never saw. An agent that commits on `main` and
then runs `git switch -c fix` has that commit as its merge base with `main`, and its working state
equals that commit's tree, so its next stop skipped the gate (#376). CI still checks every pull
request and every merge-queue entry, and pushes to `main` are refused, so the gap is in fast
feedback only.

## Decision

1. **A merge base counts as a base only if `origin/main` contains it**
   (`git merge-base --is-ancestor <base> origin/main`). So the stop gate skips a working state
   only when its fingerprint equals:
   - the tree of the merge base of `HEAD` with `main`, or with `origin/main`, each where git
     gives one and `origin/main` contains it; on the branch `main` itself only `origin/main`
     counts; or
   - the fingerprint of the last run that passed.

   Without `origin/main`, no merge base counts. Every other state runs the gate, as ADR-0019 says,
   and a state that git cannot fingerprint runs it too. The rest of ADR-0019 holds unchanged.

## Enforcement

- `hook::base_trees` in `xtask/src/hook.rs` keeps the merge-base tree of each of
  `BASE_BRANCHES`, except the checked-out branch, only if `CHECKED_BRANCH`
  (`refs/remotes/origin/main`) contains the merge base. `hook::gate_decision` skips only on
  one of those trees or on the last pass.
- The test `a_commit_only_on_local_main_is_no_base` in `xtask/tests/checkout.rs` pins it: a commit
  on local `main` that `origin/main` lacks is no base, and runs the gate; once `origin/main`
  contains it, it is a base; without `origin/main`, nothing is a base. The tests
  `an_unchanged_worktree_is_skipped_while_main_lags`,
  `committed_work_runs_the_gate_until_it_passes` and `base_falls_back_to_origin_main` in the same
  file, and `gate_runs_unless_the_state_is_known_good` in `hook.rs`, pin the rest.

## Consequences

- Every base that skips the gate is a commit on `origin/main`: one that the merge queue, or the
  maintainer through the admin bypass, wrote.
- An unchanged worktree made from `origin/main` stops at once, also while local `main` lags.
- A clone without `origin/main` runs the gate at every stop whose state is not that of the
  last passing run, even an unchanged one. Agents' checkouts all have `origin/main`.
- Known limit: `refs/remotes/origin/main` is a local ref, and moving it on purpose to make a state
  a base is a deliberate act to defeat the gate. The stop gate gives fast feedback to honest
  agents, and CI still checks every pull request and every merge-queue entry.

## Alternatives considered

- **Keep counting local `main` when there is no `origin/main`.** Keeps the skip for a clone
  without a remote, which no agent uses, at the price of the same gap there.
- **Drop the merge base with local `main`.** Closes the gap as well. Under this rule a counted
  merge base with local `main` is an ancestor of the merge base with `origin/main`, so it adds a
  skip only for a state that undid later commits of `origin/main`. Dropping it would change more
  than the gap needs.
- **Fast-forward local `main` more often.** Depends on a human or a session remembering to, and
  still leaves the hours between.

## Evidence

- #376: the steps that make a commit only on local `main` a base, filed from the local review
  of #373.
- `a_commit_only_on_local_main_is_no_base` reproduces them.
- #359: the stop gate ran the full gate on unchanged worktrees while local `main` lagged.
