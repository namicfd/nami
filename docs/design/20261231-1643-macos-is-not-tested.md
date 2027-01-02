# ADR-20261231-1643: macOS is not tested, and a Linux ARM job compares the bits

- Date: 2026-12-31
- Deciders: maintainer
- Supersedes: ADR-20261204-1032, ADR-20261205-1817, ADR-20261222-1104
- Summary: No CI job runs on macOS, and nami's tests and lints run on Linux only. A nightly job on
  GitHub's Linux ARM runner compares the determinism hash with the gate's, in the dev and the
  release profile. nami, its examples and its apps still build and run on an Apple Silicon Mac, but
  nothing checks that they do.

## Context

nami promises the same output, bit for bit, on x86 and on ARM (ADR-0005). The ARM half was checked
only by `gate (macOS arm64)`, and GitHub's macOS runners are scarce: most of the job's runs never
got a machine, as the maintainer's work order says. Around that one comparison stood much that
served macOS alone: two more jobs, a cache of their own with its budget, second pins of git, rustup
and cargo deny, wrappers written for bash 3.2 and BSD tools, and tests compiled only off macOS.

The maintainer ruled on 2026-12-25, in their work order (line 11) and on #1282: "macOS testing
ends, and the PR that does it removes the pins and branches that serve only tests, lints or cargo
deny there. What a build of nami, the examples and the viewer needs on an Apple Silicon Mac stays."
The work order, which is not in the repository, says of the macOS job: "In its place: one nightly job
on a GitHub Linux ARM runner".

## Decision

1. **No CI job runs on macOS.** `gate (macOS arm64)`, `taskui (macos)`, `viewer (macos)`, the
   action `bazel-macos` and its cache are gone.
2. **A Linux ARM job compares the bits.** `determinism (aarch64)` in `post-merge.yml` runs the
   canonical problem set on `ubuntu-24.04-arm`, in the `dev` and the `release` profile, as the macOS
   gate did, and compares both with `crates/solver/determinism.txt`. It runs nightly and on a
   dispatch. It builds with cargo, as `determinism (x86-64)` does, because Bazel's toolchains are
   pinned for Linux on x86_64 only.
3. **Tests, lints and cargo deny run on Linux only.** Their macOS pins and branches go, and so do
   the `cfg`s that left tests out on macOS, except where the tested code is itself compiled on
   Linux only. On another system Bazel refuses to build a test whose data are pinned for Linux, and
   `bazel/hermetic.sh` refuses to run any. Nothing refuses the lints there; they are unsupported.
4. **nami still builds and runs on an Apple Silicon Mac.** What that needs stays: the
   `Darwin-arm64` branch of `bazel/bazel.sh` with its bazelisk and Bazel pins, the
   `aarch64-apple-darwin` Rust toolchains and the triple in `MODULE.bazel`'s `SUPPORTED_TRIPLES`,
   the layout for `gpui_apple`'s build script, and the apps' code for macOS. When in doubt whether a
   build needs something, it stays.

## Enforcement

- Point 1: `xtask/tests/workflow_runners.rs` allows a job only `ubuntu-latest`, `ubuntu-24.04-arm`
  or a listed job's own runner.
- Point 2: `post_merge_compares_aarch64` and `post_merge_compares_profiles` in
  `xtask/tests/workflows.rs` read the job: its runner, its condition and both commands.
- Point 3: `on_linux` in `bazel/cargo_package.bzl`, and the check at the top of `bazel/hermetic.sh`.
- Point 4 has no check. Review keeps what it lists.

## Consequences

- **A loosening: nobody notices when a change or an update breaks the build, an app or a test on a
  Mac.** Whoever builds there finds it. That includes a warning in the code that only macOS
  compiles, which clippy no longer sees, and the headless render through Metal. The dylint lints,
  which run on `taskui` and `viewer` since #1306, never saw that code either: they run on Linux.
- **A loosening: the product's tests run on no ARM machine.** The determinism hash does, on the
  canonical problem set. Code that the set does not run is compared on x86_64 only.
- **A difference between the platforms shows a night after its merge,** where the macOS job could
  show it after a push, when it got a machine.
- The bits of macOS itself are not compared. The promise is for Linux on x86_64 and on aarch64.
  nami calls no maths function of the system (ADR-0005, point 1), so a Mac should give the same
  bits, but nothing checks it.
- The repository's 10 GB of caches no longer hold a macOS Bazel cache.

## Alternatives considered

- **Keep the macOS gate for the hash alone.** Rejected by the ruling: it waits for the same scarce
  runners.
- **Run `//:determinism` with Bazel on ARM.** Rejected: it needs the C toolchain, bazelisk and
  Bazel pinned for a second Linux, for one job that cargo already serves.
- **Run the ARM job on every push.** Rejected by the ruling: one nightly job.

## Evidence

- The maintainer's work order, line 11, and the code owner's comment of 2026-12-25 on #1282.
- ADR-20261204-1032, Evidence: 13 runs of the macOS gate between 2026-12-01 and 2026-12-03 got no
  runner (#389).
- `ubuntu-24.04-arm` is a standard runner, free for public repositories:
  https://docs.github.com/en/actions/reference/runners/github-hosted-runners, read on 2026-12-31.
