# ADR-20261222-1807: The release profiles test product code only; the tools are tested in dev

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-0004 (Enforcement: "CI builds and tests both `release` and `release-checked`" is of
  `crates/` and `apps/` only); ADR-0009 (Blocking gate: "build (`--locked`, `release` and
  `release-checked`)", likewise)
- Summary: The gate's `release-checked` and `release` parts build and test `crates/` and `apps/`
  only. The project's own tools (`xtask`, `agent-token`, `task-model`) are tested in the dev
  profile, with everything else.

## Context

The maintainer ruled on 2026-12-22, through their supervisor session, in a work order that
simplifies the project's tooling: "The `release-checked` and `release` parts of
`bazel/check-full.sh` test only `//crates/...` and `//apps/...`. The dev part still tests
everything, with tidy, fmt and deny." The same dividing line holds for the nightly's mutants
(ADR-20261222-1311) and the `changes-tests` label (ADR-20261222-1326).

- **The tools run as dev builds.** The gate, the hooks and the agents start them with
  `cargo xtask` or from Bazel's default build. The two release parts tested them in profiles in
  which nobody runs them; only `task-model` also reaches a user, inside the apps (Consequences).
- **It cost much of the gate.** The work order counts 39 gates on 2026-12-22 of pull requests that
  touch xtask: the two parts took 185 of a median 348 seconds.

The release profiles exist for the numerical code (ADR-0004): checks at optimised speed, an
`assert!` that must stay on in release, and results that do not depend on the profile (ADR-0005).

## Decision

1. **The parts `test-checked` and `test-release` select `//crates/...` and `//apps/...`.** A new
   crate or app is in both without an edit. The part `check` still tests `//...` in the dev
   profile, and the four part names and the status file (ADR-20261204-1907) do not change.
2. **The `just` recipes of the same names do the same** while they exist (ADR-20261217-0159): they
   exclude the packages `agent-token`, `task-model` and `xtask`.
3. **The determinism probe in `crates/kernels` still runs in all three profiles**
   (ADR-20261205-1418, Enforcement).

## Enforcement

- Points 1 and 2: `the_release_parts_test_the_crates_and_the_apps` in
  `xtask/tests/ci_gate_recipes.rs` reads the two lines of `bazel/check-full.sh` and the two
  recipes to the letter.
- Point 3 follows from point 1: the probe is `//crates/kernels:determinism_test`.

## Consequences

- **A loosening:** a tool's test that fails only with optimisations, or only without debug
  assertions, no longer fails the gate.
- **`task-model` is linked into the three apps.** Its own tests leave the release parts. The
  apps' tests, which run its code, stay in them.
- **`//bazel:bare_metal` is built in the dev profile only.** It checks product code: that `base`
  and `kernels` build without `std` (ADR-0003). The part `check` still builds it. An item of
  either crate that needs `std` and is compiled only when debug assertions are off would no
  longer be found. Today there is none: outside tests, `kernels` uses debug assertions only
  through `debug_assert!`, whose condition is compiled in every profile, and `base` not at all.
- A new tool outside `crates/` and `apps/` is left out of the Bazel parts by itself. The recipes
  would still test it in release until it is added to their excludes, which errs on the strict side.

## Alternatives considered

- **Exclude the tools by name in Bazel too (`-//xtask/...` and so on).** Rejected: a new tool would
  join the two parts unasked.
- **Drop only the slowest tests of xtask from the two parts.** Rejected by the ruling: the line is
  product code against tools, not fast against slow.

## Evidence

- `bazel query` of `//...` against `//crates/... + //apps/...`, both without `manual` targets, at
  9e09a66: every target that leaves lies outside `crates/` and `apps/`. The pull request lists them.
- The times are the work order's. This change's pull request did not repeat the measurement.
