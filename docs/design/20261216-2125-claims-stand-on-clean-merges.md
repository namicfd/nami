# ADR-20261216-2125: Claims stand on clean merges

- Date: 2026-12-16
- Deciders: maintainer
- Amends: ADR-20261129-1827 (point 4, which commits of `HEAD` a claim may stand on),
  ADR-20261203-1940 (Enforcement, the line on points 1 and 2)
- Summary: A claim may also stand on a two-parent merge of commits it may stand on, such as
  `origin/main` merged into a claimed dependency's tip, when the merge's tree is the tree
  `git merge-tree --write-tree` makes from its parents without conflicts.

## Context

ADR-20261129-1827 point 4 says that "each commit of `HEAD` must be on the remote's `main` or on
the branch of a dependency of the task, so a claim never publishes other work", and
ADR-20261203-1940's Enforcement says that `cargo xtask task claim` checks this.

A stacked task can need both a claimed dependency's branch and a dependency that merged into
`main` after that branch last merged `main` (#904: `m0b-combinations` needs `m0b-plm`, claimed,
and `m0b-reference-rows`, merged). No `HEAD` satisfied the rule. From the dependency's tip, the
merged task does not pass yet. From `main`, `HEAD` is not on the claimed branch. A merge of
`origin/main` into the tip is a commit on neither, so the claim refused it as other work. The
stacked task could not start until the branch below merged `main`, a push to a PR that may
already be approved, or merged itself.

## Decision

1. **A clean merge of allowed commits is no other work.** In ADR-20261129-1827 point 4, read
   the rule as: each commit of `HEAD` must be on the remote's `main` or on the branch of a
   dependency of the task, or be a merge of exactly two parents, each of them such a commit or
   such a merge, whose tree is the tree that `git merge-tree --write-tree` makes from those
   parents without conflicts. So a claim still never publishes other work. Such a merge holds
   only what its parents hold, combined the way git combines them by itself.
2. **Anything else is still refused.** That covers a merge whose tree differs from that merge,
   a merge that conflicts (whatever its resolution, since a resolution is work), a merge with
   more than two parents or the same parent twice, and a merge with a refused parent.
3. **Enforcement reads the same.** In ADR-20261203-1940's Enforcement, read "every commit of
   `HEAD` must be on `main` or on a claimed dependency's pushed branch" with point 1's clean
   merges added.

## Enforcement

`cargo xtask task claim` (`other_work` and `clean_merge` in `xtask/src/task.rs`). It lists
`HEAD`'s commits outside the bases, parents first, and refuses every commit that point 1 does
not let through. A `git merge-tree` failure other than a conflict is an error, not a refusal.
The tests are `a_claim_stacks_on_a_clean_merge_of_main_into_a_dependency` and
`a_claim_does_not_stack_on_a_conflicted_merge` in `xtask/tests/task_commands.rs`.

## Consequences

- A task can stack on a claimed branch that `main` has moved past, by merging `origin/main`
  into the branch's tip locally, the same way the Stacking rule in `docs/exec-plans/README.md`
  merges a changed branch below in. The merge is pushed with the claim, on the stacked task's
  branch, and never on the branch below.
- The check runs one `git merge-tree` per merge commit outside the bases, which is cheap.
- `git merge-tree --write-tree` needs git 2.38 or later. An older git makes the claim fail with
  git's error.

## Alternatives considered

- **Merge `main` into the branch below first.** That pushes to a PR that may be approved,
  which dismisses its approval and costs a CI review, only so that another task can start.
- **Wait for the branch below to merge.** That serialises a line that ADR-20261203-1940 lets
  start at once.
- **Accept any merge of allowed parents.** A merge commit can hold any tree, so that would let
  a claim publish other work hidden in a merge.

## Evidence

- #904, found in task `m0b-combinations`: the three `HEAD`s above and their refusals.
