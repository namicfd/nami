# ADR-20261222-1807: Release tests product code only; the tools are tested in dev

- Date: 2026-12-22
- Deciders: maintainer
- Summary: The gate's `release` part builds and tests `crates/` and `apps/` only. The project's
  own tools (`xtask`, `agent-token`, `task-model`) are tested in the dev profile, with everything
  else, on Linux.
- Changed: 2026-12-25, #1283, ruled by the maintainer: the Summary, points 1 and 3 and new point
  4, Enforcement and Consequences: the part `test-checked` is gone, and the macOS job runs the
  product's tests only, by the ruling of 2026-12-24
- Changed: 2026-12-25, #1306, ruled by the maintainer: Consequences, the dylint lints now run on
  `taskui` and `viewer`, so the items of theirs that only macOS compiles go unlinted
- Changed: 2026-12-31, #1344, ruled by the maintainer: title, Summary, Context,
  point 4, Enforcement and Consequences: no job runs on macOS (ADR-20261231-1643)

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

The maintainer ruled again on 2026-12-24, once #1266 had built the crates of `crates/` at opt-level
1 in the dev profile. The part `test-checked`, which ran the product's tests in the
`release-checked` profile, nearly repeated the dev tests, and goes. And the macOS job, which ran
the whole gate, runs the product's tests in both remaining profiles and the determinism hash in
both, "and no longer the lints, formatting, tidy or cargo deny", which read the same sources on
either system. On 2026-12-25 they ended the macOS job altogether (ADR-20261231-1643).

## Decision

1. **The part `test-release` selects `//crates/...` and `//apps/...`.** A new crate or app is in
   it without an edit. The part `check` still tests `//...` in the dev profile. The gate's parts,
   and the names in the status file (ADR-20261204-1907), are `check`, `dylint` and `test-release`,
   in that order.
2. **The `just` recipes of the same names do the same** while they exist (ADR-20261217-0159): they
   exclude the packages `agent-token`, `task-model` and `xtask`.
3. **The determinism probe in `crates/kernels` runs in both profiles** (ADR-20261205-1418,
   Enforcement).
4. **No job runs on macOS** (ADR-20261231-1643).

## Enforcement

- Point 1: `ci_gate_runs_check_full` in `xtask/tests/workflows.rs` reads the script's parts to the
  letter.
- Point 2 has nothing left to enforce: `just` is gone (ADR-20261222-2121).
- Point 3 follows from point 1: the probe is `//crates/kernels:determinism_test`.
- Point 4: ADR-20261231-1643, Enforcement.

## Consequences

- **A loosening:** a tool's test that fails only with optimisations, or only without debug
  assertions, no longer fails the gate.
- **A loosening:** no check tests at opt-level 3 with debug assertions (ADR-0004, Enforcement).
- **`task-model` is linked into the three apps.** Its own tests are not in the release part. The
  apps' tests, which run its code, stay in the release part.
- **`//bazel:bare_metal` is built in the dev profile only.** It checks product code: that `base`
  and `kernels` build without `std` (ADR-0003). The part `check` still builds it. An item of
  either crate that needs `std` and is compiled only when debug assertions are off would no
  longer be found. Today there is none: outside tests, `kernels` uses debug assertions only
  through `debug_assert!`, whose condition is compiled in every profile, and `base` not at all.
- A new tool outside `crates/` and `apps/` is left out of the release part by itself.

## Alternatives considered

- **Exclude the tools by name in Bazel too (`-//xtask/...` and so on).** Rejected: a new tool would
  join the release part unasked.
- **Drop only the slowest tests of xtask from the release parts.** Rejected by the ruling: the line
  is product code against tools, not fast against slow.

## Evidence

- `bazel query` of `//...` against `//crates/... + //apps/...`, both without `manual` targets, at
  9e09a66: every target that leaves lies outside `crates/` and `apps/`. The pull request lists them.
- The times are the work order's. This change's pull request did not repeat the measurement.
