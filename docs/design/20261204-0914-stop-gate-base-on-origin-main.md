# ADR-20261204-0914: A stop-gate base counts only if origin/main contains it

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0019 (point 1: which trees skip the stop gate), ADR-20261204-0500 (the Summary,
  point 1, Enforcement and the known gap in Consequences)
- Summary: The stop gate skips a working state that equals the merge base with `main` or with
  `origin/main` only if `origin/main` contains that merge base (on `main` itself, only the
  merge base with `origin/main` counts), or that equals the last passing run. Every other
  state runs the gate.

## Context

ADR-20261204-0500 skips the stop gate for a working state that equals the tree of the merge
base of `HEAD` with `main` or with `origin/main`. Its Consequences name a gap, older than that
ADR: local `main` can hold a commit that CI never saw. An agent that commits on `main` and then
runs `git switch -c fix` has that commit as its merge base with `main`, and its working state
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

   Without `origin/main`, no merge base counts. The rest of ADR-0019 and ADR-20261204-0500
   holds unchanged.

## Enforcement

- `hook::base_trees` in `xtask/src/hook.rs` keeps the merge-base tree of each of
  `BASE_BRANCHES`, except the checked-out branch, only if `CHECKED_BRANCH`
  (`refs/remotes/origin/main`) contains the merge base. `hook::gate_decision` skips only on
  one of those trees or on the last pass.
- The test `a_commit_only_on_local_main_is_no_base` in `xtask/tests/checkout.rs` pins it: a
  commit on local `main` that `origin/main` lacks is no base, and runs the gate; once
  `origin/main` contains it, it is a base; without `origin/main`, nothing is a base. The tests
  that ADR-20261204-0500 names still pin the rest.

## Consequences

- Every base that skips the gate is a commit on `origin/main`: one that the merge queue, or the
  maintainer through the admin bypass, wrote, as ADR-20261204-0500 says.
- A clone without `origin/main` runs the gate at every stop whose state is not that of the
  last passing run, even an unchanged one. Agents' checkouts all have `origin/main`.
- The known limit of ADR-20261204-0500 stays: `refs/remotes/origin/main` is a local ref, and
  moving it on purpose to make a state a base is a deliberate act to defeat the gate.

## Alternatives considered

- **Keep counting local `main` when there is no `origin/main`.** Keeps the skip for a clone
  without a remote, which no agent uses, at the price of the same gap there.
- **Drop the merge base with local `main`.** Closes the gap as well. Under this rule a counted
  merge base with local `main` is an ancestor of the merge base with `origin/main`, so it adds
  a skip only for a state that undid later commits of `origin/main`. Dropping it would change
  more of ADR-20261204-0500's decision than the gap needs.

## Evidence

- #376: the steps that make a commit only on local `main` a base, filed from the local review
  of #373.
- `a_commit_only_on_local_main_is_no_base` reproduces them.
