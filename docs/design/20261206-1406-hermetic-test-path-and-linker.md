# ADR-20261206-1406: Hermetic test path and linker

- Date: 2026-12-06
- Deciders: maintainer (the code owner, through their proxy, on 2026-12-06)
- Summary: Bazel's test runner keeps its own PATH. Every test program runs through a hermetic
  wrapper in `bazel/` that sets the program's PATH, with no C compiler on it. On Linux the build
  links with a pinned C toolchain. On the macOS jobs' host, the Rust tools and git are pinned as
  on Linux, and the base is the image's.
- Changed: 2026-12-22, #1103, ruled by the maintainer: points 4 and 5, Enforcement and Consequences:
  Linux's pinned gcc and macOS's pinned git
- Changed: 2026-12-24, #1251, ruled by the maintainer: the Summary, Context, points 4 and 5,
  Enforcement and Consequences: no test runs cargo-nextest or a cargo that links, so neither
  cargo-nextest nor `cc` is on a test's `PATH`
- Changed: 2026-12-25, #1307, ruled by the maintainer: point 4 and Consequences:
  a doc example links on Linux, as `bazel/c_tool.sh` names its `bash` by path and runs no `env`
- Changed: 2026-12-25, #1283, ruled by the maintainer: Enforcement, rule 5, which wrappers the
  macOS gate runs (ADR-20261222-1807)

## Context

The plan `hermetic-bazel` (#545) asked that every Bazel test get the empty string as its `PATH`
from its rule's `env`, and that a test that needs programs build its own `PATH`. It also said
that if Bazel's own test setup cannot run with an empty `PATH`, the task stops and the code
owner decides, through a policy ADR.

It cannot. Bazel runs every test through `test-setup.sh` and then `generate-xml.sh`, both from
`@bazel_tools`, which start with `#!/usr/bin/env bash` and run `mkdir`, `dirname`, `date`, `sed`
and `grep`. A test rule with `env = {"PATH": ""}` passes that `PATH` to them, so `env` finds no
`bash`, and every test fails with exit code 127 before any test code runs: an `sh_test` and a
`rust_test` alike, and so would a doc test's wrapper, an `sh_test` too. No Bazel flag changes how
that runner starts on Linux.

The plan also missed a program: `task_passes` then ran `cargo nextest` on a fixture crate, which
builds and links its tests, so it needed a C compiler driver as `cc`. That was neither in the
plan's base nor among its pinned tools. Since ADR-20261222-2121 the test runs a stand-in for
Bazel instead, and no test's cargo links a binary.

Nor did the plan know the macOS jobs. #523 moved `gate (macOS arm64)` and `taskui (macos)` to
Bazel on aarch64 macOS while this task was open. GitHub's macOS image has bash 3.2 and BSD tools,
no glibc, and no Ubuntu packages, and the hermetic environment as first built needed bash 4,
GNU coreutils, glibc and the Ubuntu git.

## Decision

1. **The wrapper sets the PATH, not the rule.** Bazel's test runner keeps the `PATH` that Bazel
   gives it. Every test program runs through a wrapper in `bazel/` that sources
   `bazel/hermetic.sh` and gives the program its `PATH`:
   - a crate's unit and integration tests: none (`bazel/crate_test.sh`);
   - a crate's doc tests: the base (`bazel/crate_test.sh`), since rules_rust's doc test runner
     runs `env` and `ln` before it clears the environment for rustdoc;
   - xtask's tests and the checkout tests (tidy, `fmt_check`): the base and the pinned tools
     (`bazel/xtask_test.sh`, `bazel/checkout_test.sh`);
   - cargo deny's tests: the base (`bazel/deny/deny_test.sh`).
2. **Only the wrapper runs a compiled test.** A doc test's `rust_doc_test` is tagged `manual`.
   A crate's compiled unit and integration tests, like xtask's test binaries, are tagged
   `run_by_wrapper`, which `.bazelrc`'s `--test_tag_filters` keeps `bazel test` from running.
   They are not tagged `manual`, because `//...` must still build them: the clippy, rustfmt and
   dylint aspects reach a test only as a target of the pattern, not through a wrapper's `data`.
3. **The guard checks the wrapper.** The check that `hermetic-guard` adds holds that every test
   runs through a hermetic wrapper, in one of the forms above, instead of that the rule's `PATH`
   is empty.
4. **The build links with one C toolchain, and no test has a `cc`.** On Linux the build's only C
   toolchain is `@c_toolchain`: gcc, its binutils and the C library's development files, as
   pinned packages. On macOS it is the image's, which rules_cc detects. No test's cargo links a
   binary, so no wrapper puts a `cc` on a test's `PATH`. A test that comes to need one gets the
   compiler of the build's C toolchain, as a declared input. rules_rust names that compiler to a
   doc test's rustdoc by its path. A doc example links with it, as `CellSlice`'s
   in `crates/base` does.
5. **macOS: the Rust tools and git pinned, the base the image's.** On the macOS jobs' aarch64
   macOS, the wrappers give a test the same pinned Rust tools as on Linux: rules_rust's
   aarch64-apple-darwin toolchains through rustup 1.29.3, each by sha256. git comes from the pinned
   conda-forge packages of `test_tools_macos` (ADR-20261222-1104); `sh` and the rest of the base
   come from the runner image, as base programs. The glibc check applies on Linux only. The
   wrappers and `bazel/hermetic.sh` run on bash 3.2 and BSD tools as well as on GNU ones, and the
   base list is written per system: what both have, plus `sha256sum` on Linux and `shasum` on
   macOS.

The code owner confirmed point 2's `run_by_wrapper` in place of the `manual` first approved
for compiled tests (2026-12-06, on #588).

## Enforcement

- Rules 1 and 2: the macros in `bazel/` (`cargo_package`, `xtask_test`, `checkout_test`,
  `deny_test`) create every test with its wrapper, and the wrappers' behaviour is tested by
  `xtask/tests/bazel_hermetic.rs` (`a_test_sees_only_the_pinned_tools_and_the_base`,
  `rust_tools_come_from_the_pinned_toolchains`,
  `no_cargo_configuration_from_the_host_reaches_a_test`). A test rule written by hand outside
  these macros fails the guard of rule 3 unless it runs a wrapper.
- Rule 3: `no_test_reads_the_host_environment` in the same file (ADR-20261207-0215).
- Rule 4: `a_test_sees_only_the_pinned_tools_and_the_base` puts a decoy `cc` on the caller's
  `PATH` and checks that the test finds none. `cc_comes_from_the_pinned_c_toolchain` (the same
  file) reads the build's files as text. It checks that `MODULE.bazel` registers
  `@c_toolchain`'s toolchain and no other C toolchain, that `.bazelrc` adds none and turns
  rules_cc's detection off on Linux, and that no line of `bazel/xtask.bzl` but a comment line
  holds `$(CC)`. Review holds that a compiler given to a test later is the build's.
- Rule 5: `bazel/xtask.bzl` and `bazel/checks.bzl` pick the host's pinned tools with a `select`
  that fails the build on any system but Linux and macOS, and `bazel/hermetic.sh` fails on any
  system but Linux and Darwin, on a missing base program, and without `--tools`. The macOS Bazel
  gate (`post-merge.yml`) runs `bazel/crate_test.sh` and `bazel/checkout_test.sh` on bash 3.2, but
  not `bazel/xtask_test.sh` or `bazel/deny/deny_test.sh`, as it runs only the product's tests and
  the determinism hash (ADR-20261222-1807). The `gpui apps` jobs (`gpui-apps.yml`) run
  `bazel/crate_test.sh` there too, with the apps' tests. On Linux,
  `xtask/tests/bazel_hermetic.rs` tests the first three, and `deny_test.sh` runs only as the
  gate's own cargo deny tests (`//:deny_workspace` and the others in `BUILD.bazel`).

## Consequences

- No test program sees Bazel's `PATH` (`/bin:/usr/bin:/usr/local/bin`) or any other host
  directory; Bazel's own scripts still do, which changes no test result.
- Each crate test has two targets, the wrapper and its compiled test, which doubles the test
  targets in `bazel query`, though not what `bazel test //...` runs.
- On Linux, every Rust link action of the build uses the pinned gcc, binutils and C library files;
  their programs load the host's glibc, and their wrapper, `bazel/c_tool.sh`, runs the base's
  `bash` (`bazel/README.md`, Known limits).
- On macOS, a new runner image can change the base programs that the tests run and the clang that
  the build links with. The macOS Bazel cache is keyed by the image (ADR-20261205-1214, point 6),
  so a new image starts a new cache, but within one image those programs are pinned by nothing.

## Alternatives considered

- **An empty `PATH` in the rule:** impossible, as the Context says.
- **A rule `PATH` that names a directory of base links in the runfiles:** it would depend on
  Bazel's output layout and on the directory Bazel's runner changes into, which differ between
  configurations. Fragile, and still a `PATH` that Bazel's runner shares.
- **Replacing `@bazel_tools`' test runner:** a fork of Bazel's own scripts, to keep for every
  Bazel release.
- **Pinning gcc for `task_passes` alone, now:** the build links with the host's compiler
  anyway, so pinning it for one test would make the test and the build link differently.
  Pinning it for both is a switch of its own.
- **On macOS, pinning GNU bash, coreutils, findutils, sed and grep** as Homebrew bottles with
  their libraries, so that the wrappers could stay GNU-only: a new kind of pin, several times
  the size of keeping the wrappers to what both systems have.
- **Switching the macOS jobs back to cargo:** the switch `NAMI_BAZEL_RUNNER` also moves Linux
  CI, so this would need a second switch for macOS alone.

## Evidence

- A throwaway package with `env = {"PATH": ""}` on an `sh_test` and on a `rust_test` of
  `//crates/kernels` (2026-12-06): both failed with exit 127, `env: 'bash': No such file or
  directory`, and `generate-xml.sh` failed the same way. A third target, a doc test's wrapper,
  never ran: it did not build, because the kernels doc test is not visible to that package.
- `test-setup.sh` of Bazel 9.3.3 begins with `#!/usr/bin/env bash` and sets `PATH=".:$PATH"`.
- With the wrappers, `bazel test //...` passes on the agents' machine, `task_passes` included
  (the pull request of the task `hermetic-rust-tools` lists the targets and counts).
- GitHub's macos-15 arm64 image (runner-images readme, image 20261130) lists bash 3.2.57 and no
  GNU coreutils, findutils, sed or grep, only GNU tar as `gtar`. The macOS Bazel gate on `main`
  after #523 (post-merge run 47659946686) failed 25 of 46 tests on `sed: illegal option -- z`,
  the GNU-only copy that #599 then made portable.
