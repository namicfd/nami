# ADR-20261222-1150: The gates run the determinism probe in the release profile too

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261205-1418 (Enforcement: "in the dev and release-checked profiles", and "The
  release profile (`bazel/README.md`) and cargo at `-Ctarget-cpu=x86-64` run in no gate")
- Summary: The gates run the determinism probe in the dev, release-checked and release profiles,
  under cargo and under Bazel. Only the probe with cargo at `-Ctarget-cpu=x86-64` is still
  checked by hand.

## Context

ADR-20261205-1418's Enforcement says that the gates run the determinism probe,
`crates/kernels/tests/determinism.rs`, in the dev and release-checked profiles only, and that
the release profile and cargo at `-Ctarget-cpu=x86-64` are checked by hand. Two pull requests
have merged since:

- **#901** added the workspace's tests in the release profile to both paths of the gate, so the
  probe runs there too. The part of the text about the release profile is outdated (#913).
- **#1027** added the post-merge job `determinism (x86-64)`, which builds for
  `target-cpu=x86-64`. It runs `cargo xtask determinism`, the canonical problem set of the
  solver's example, and not the probe. The part about the target CPU is still true.

## Decision

In ADR-20261205-1418's Enforcement, read the first two sentences, from "The gates run the probe"
to "they are checked by hand", as:

> The gates run the probe under cargo and Bazel in the dev, release-checked and release
> profiles. The probe with cargo at `-Ctarget-cpu=x86-64` runs in no gate: it is checked by hand.

The rest of that ADR stands. No check changes.

## Enforcement

No new mechanism. What the new text describes is held where it already was:

- **Cargo's path of the gate:** `just test` in `gate (tests)`, and `just test-checked
  test-release` in `gate (release-checked tests)` (`.github/workflows/ci.yml`).
- **Bazel's path:** the parts `check`, `test-checked` and `test-release` of
  `bazel/check-full.sh`, in `gate (bazel)`.
- **Both paths** run every recipe of `just check-full`: the tests in
  `xtask/tests/ci_gate_recipes.rs` fail when one drops a recipe.
- **The probe at `-Ctarget-cpu=x86-64`** has no mechanism.

## Consequences

- A difference in the probe's results between the profiles fails the gate, before the merge.
- **Known gap:** a difference that only the probe at `-Ctarget-cpu=x86-64` shows is found by
  hand. The post-merge job `determinism (x86-64)` finds a difference between the target CPUs
  only if it changes the canonical problem set's hashes, and only after the merge.

## Alternatives considered

- **Edit ADR-20261205-1418.** Not allowed: an ADR on `main` changes only through a new ADR
  (ADR-20261129-1613, point 3).
- **Run the probe in the job `determinism (x86-64)` as well.** Not part of this ADR, which only
  corrects the text; it would change a workflow.

## Evidence

- #901 (30ba824): the recipe `test-release` in the `justfile`, `gate (release-checked tests)`
  and `bazel/check-full.sh`.
- #1027 (56bec89): the job `determinism (x86-64)` in `.github/workflows/post-merge.yml`, whose
  three hash steps are `cargo xtask determinism` with `--target-cpu x86-64`, `--profile release`
  and `--miri`. `xtask/src/determinism.rs` runs the example `advection` of `crates/solver`.
