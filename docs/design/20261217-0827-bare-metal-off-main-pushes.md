# ADR-20261217-0827: The bare-metal build leaves `main`'s pushes

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261205-1214 (point 2, the Bazel form of each cargo check), ADR-0003 (Enforcement,
  CI's bare-metal build)
- Summary: While `NAMI_BAZEL_RUNNER` is set, CI's `bare metal` build of `base` and `kernels`
  for `x86_64-unknown-none` takes the gate's cargo path, and `gate (bazel)` builds
  `//bazel:bare_metal` in its place, so a push to `main` runs neither. Pull requests and the
  merge queue still build the two crates for the target.
- Changed: 2026-12-22, #1103, ruled by the maintainer: point 3 and the Context cite ADR-0003 for the
  bare-metal build

## Context

ADR-0003 keeps `std` out of `base` and `kernels`. Its Enforcement names tidy's `extern-crate-std`
rule and CI's `bare metal` job, which builds both crates for `x86_64-unknown-none`, a target with
no `std`. Until #967, that job ran on every pull request, merge group and push to `main`, on cargo
only (#944).

ADR-20261205-1214, point 1, puts every check on Bazel while `NAMI_BAZEL_RUNNER` is set: no
check runs on cargo, and nothing runs on both. ADR-20261205-0356, point 6, runs no gate path
on a push to `main` while the variable is set: the merge queue checked the commit, and the
host's cache builder builds it with Bazel. ADR-20261205-1214, point 2, gave each cargo check
its Bazel form and named one loss on a push, the lints' UI tests. It did not name
`bare metal`.

Pull request #967 gives `bare metal` its Bazel form, `//bazel:bare_metal`, which
`bazel/check-full.sh` builds in `gate (bazel)`. The job takes the cargo path's `if:`, so
while the variable is set it is skipped where `gate (bazel)` runs, and also on a push to
`main`, where `gate (bazel)` does not run. A commit that reaches `main` through the bypass,
outside the merge queue, then gets no blocking bare-metal build on Linux. In CI, only the macOS
gate of `post-merge.yml`, `gate (macOS arm64)`, builds it, late and only if no newer push
replaces its job. The CI review asked for the code owner's decision on that loss, and for
this ADR to record it.

## Decision

1. **`bare metal` joins the gate's cargo path.** Its job-level `if:` is the one of
   `gate (checks)`. While `NAMI_BAZEL_RUNNER` is set, `gate (bazel)` builds `base` and
   `kernels` for `x86_64-unknown-none` through `//bazel:bare_metal` on a pull request from
   this repository and in a merge group. A fork's pull request, and every run while the
   variable is unset, run the cargo build. Deleting the variable switches back.
2. **A push to `main` gets no bare-metal build in `ci` while the variable is set.** This is
   accepted. Pull requests and the merge queue build the two crates for the target on the
   exact tree that lands. This adds `bare metal` to the losses on a push that
   ADR-20261205-1214, point 2, names, beside the lints' UI tests.
3. **ADR-0003's enforcement holds on pull requests and merge groups.** CI's bare-metal build, on
   cargo or on Bazel, keeps `std` out there. On a push to `main` while the variable is set,
   `bazel/check-full.sh`, with tidy's `extern-crate-std` rule and the build of
   `//bazel:bare_metal`, runs only in the host's cache builder, which is no CI check, and in
   `post-merge.yml`'s `gate (macOS arm64)`, which runs after the push, blocks nothing, and checks
   only the newest `main` (ADR-20261204-1032).

## Enforcement

- `.github/workflows/ci.yml`: `bare metal`'s `if:`.
- `xtask/tests/workflows.rs`, `ci_gate_builds_the_no_std_crates_for_bare_metal`: the job's
  `if:` equals `gate (checks)`'s, which `ci_gate_recipes` pins to the cargo path's, and
  `bazel/check-full.sh`'s `check` part names `//bazel:bare_metal`, which builds both crates
  for the platform `//bazel:x86_64-unknown-none`.

## Consequences

- A pull request that the maintainer merges with the bypass skips the merge queue
  (ADR-20261205-0356, Consequences, "a bypass merge gets no Linux gate on `main`"), so
  while the variable is set its commit gets no blocking build for `x86_64-unknown-none`:
  in CI only `gate (macOS arm64)` builds it, late, unless a newer push replaces its job. The next
  pull request's run builds it, as part of its test merge.
- `docs/operations/github-setup.md`, step 14, says where the job runs.

## Alternatives considered

- **Keep `bare metal` running on every push to `main`.** That puts a cargo check beside the
  Bazel path while the variable is set, which ADR-20261205-1214, point 1, rules out, or adds
  a Bazel job that runs only on a push. The code owner chose the loss instead.

## Evidence

- The code owner's ruling on #967, option (a):
  https://github.com/namicfd/nami/pull/967#issuecomment-7799875749.
- The CI review's thread on #967 that asked for the decision (`.github/workflows/ci.yml`,
  `bare metal`'s `if:`).
