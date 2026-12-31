# ADR-20261222-1807: Release and macOS test product code only; the tools are tested in dev

- Date: 2026-12-22
- Deciders: maintainer
- Summary: The gate's `release` part builds and tests `crates/` and `apps/` only. The project's
  own tools (`xtask`, `agent-token`, `task-model`) are tested in the dev profile, with everything
  else, on Linux. The post-merge job `gate (macOS arm64)` runs the tests of `crates/` and `apps/`
  and the determinism hash, in the dev and the release profile, and clippy on two apps.
- Changed: 2026-12-25, #1283, ruled by the maintainer: the Summary, points 1 and 3 and new point
  4, Enforcement and Consequences: the part `test-checked` is gone, and the macOS job runs the
  product's tests only, by the ruling of 2026-12-24
- Changed: 2026-12-25, #1306, ruled by the maintainer: Consequences, the dylint lints now run on
  `taskui` and `viewer`, so the items of theirs that only macOS compiles go unlinted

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
either system.

## Decision

1. **The part `test-release` selects `//crates/...` and `//apps/...`.** A new crate or app is in
   it without an edit. The part `check` still tests `//...` in the dev profile. The gate's parts,
   and the names in the status file (ADR-20261204-1907), are `check`, `dylint` and `test-release`,
   in that order.
2. **The `just` recipes of the same names do the same** while they exist (ADR-20261217-0159): they
   exclude the packages `agent-token`, `task-model` and `xtask`.
3. **The determinism probe in `crates/kernels` runs in both profiles** (ADR-20261205-1418,
   Enforcement).
4. **The macOS job tests the product.** `gate (macOS arm64)` runs `//crates/...`, `//apps/...` and
   `//:determinism` in the dev and in the release profile. It also runs clippy on
   `//apps/taskui/...` and `//apps/viewer/...`, the only packages of the product with items that
   Linux never compiles: `application` and `text_system`, under `#[cfg(not(target_os = "linux"))]`,
   in each app's `src/window.rs` and `src/headless.rs`. It costs a few compile steps beside the
   dev tests, whose dependencies it reuses.

## Enforcement

- Point 1: `ci_gate_runs_check_full` in `xtask/tests/workflows.rs` reads the script's parts to the
  letter.
- Point 2 has nothing left to enforce: `just` is gone (ADR-20261222-2121).
- Point 3 follows from point 1: the probe is `//crates/kernels:determinism_test`.
- Point 4: `the_macos_gate_runs_the_product_s_tests_and_only_main_pushes_save_its_cache`, in the
  same file, reads the job's steps to the letter. That no other package of `crates/` or `apps/` has
  items that only macOS compiles is for review.

## Consequences

- **A loosening:** a tool's test that fails only with optimisations, or only without debug
  assertions, no longer fails the gate.
- **A loosening:** no check tests at opt-level 3 with debug assertions (ADR-0004, Enforcement).
- **A loosening:** no check runs these on macOS any more:
  - clippy and rustc's warnings on `crates/`, `viewer-core` and the tools. None of these packages
    of the product has an item that only macOS compiles, so what is lost there is a warning that
    only the absence of a Linux item causes, such as an unused import;
  - the dylint lints. They run on Linux only, on `taskui` and `viewer` too since #1306. So they do
    not lint the items of those two apps that only macOS compiles, which point 4 names;
  - formatting, tidy and cargo deny, which read the same files on Linux. cargo deny's graphs do not
    depend on the system it runs on;
  - the tools' tests. A tool that breaks only on macOS, such as xtask on a file system that ignores
    case, is found by whoever runs it there. Agents' sessions run on Linux only (ADR-0032);
  - `//bazel:bare_metal`, which builds for `x86_64-unknown-none` on either system. The gate still
    builds it before every merge (ADR-20261217-0827).
- **A failure on macOS hides the steps after it.** `bazel/check-full.sh` runs every part whatever
  failed before; the macOS job's steps stop at the first failure. So when the dev tests fail, the
  release tests and clippy report nothing until that is fixed. The job is red either way.
- **`task-model` is linked into the three apps.** Its own tests are not in the release part. The
  apps' tests, which run its code, stay in the release part.
- **`//bazel:bare_metal` is built in the dev profile only.** It checks product code: that `base`
  and `kernels` build without `std` (ADR-0003). The part `check` still builds it. An item of
  either crate that needs `std` and is compiled only when debug assertions are off would no
  longer be found. Today there is none: outside tests, `kernels` uses debug assertions only
  through `debug_assert!`, whose condition is compiled in every profile, and `base` not at all.
- A new tool outside `crates/` and `apps/` is left out of the release part and the macOS job by
  itself.

## Alternatives considered

- **Exclude the tools by name in Bazel too (`-//xtask/...` and so on).** Rejected: a new tool would
  join the release part unasked.
- **Drop only the slowest tests of xtask from the release parts.** Rejected by the ruling: the line
  is product code against tools, not fast against slow.

## Evidence

- `bazel query` of `//...` against `//crates/... + //apps/...`, both without `manual` targets, at
  9e09a66: every target that leaves lies outside `crates/` and `apps/`. The pull request lists them.
- The times are the work order's. This change's pull request did not repeat the measurement.
