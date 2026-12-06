# ADR-20261206-1406: Hermetic test path and linker

- Date: 2026-12-06
- Deciders: maintainer (the code owner, through his proxy, on 2026-12-06)
- Summary: Bazel's test runner keeps its own PATH. Every test program runs through a hermetic
  wrapper in `bazel/` that sets the program's PATH, and a test whose cargo links a binary gets
  the compiler of Bazel's C toolchain as `cc` until the task `hermetic-c-toolchain` pins gcc.

## Context

The plan `hermetic-bazel` (#545) asked that every Bazel test get the empty string as its `PATH`
from its rule's `env`, and that a test that needs programs build its own `PATH`. It also said
that if Bazel's own test setup cannot run with an empty `PATH`, the task stops and the code
owner decides, through a policy ADR.

It cannot. Bazel runs every test through `test-setup.sh` and then `generate-xml.sh`, both from
`@bazel_tools`, which start with `#!/usr/bin/env bash` and run `mkdir`, `dirname`, `date`, `sed`
and `grep`. A test rule with `env = {"PATH": ""}` passes that `PATH` to them, so `env` finds no
`bash`, and every test fails with exit code 127 before any test code runs: an `sh_test`, a
`rust_test` and a doc test alike. No Bazel flag changes how that runner starts on Linux.

The plan also missed a program: `task_passes` runs `cargo nextest` on a fixture crate, which
builds and links its tests, so it needs a C compiler driver as `cc`. That is neither in the
plan's base nor among its pinned tools.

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
4. **A test that links uses the build's C compiler.** A test whose cargo links a binary, today
   only `task_passes`, gets the compiler of Bazel's C toolchain, the one the build links every
   crate with, on its `PATH` as `cc` (`xtask_test(cc = True)`). This is a known gap: that
   compiler, its binutils and its C library's development files are the host's. The task
   `hermetic-c-toolchain` closes it: it pins gcc, binutils and libc6-dev as Ubuntu packages, for
   the build and the tests together, in one switch.

## Enforcement

- Rules 1 and 2: the macros in `bazel/` (`cargo_package`, `xtask_test`, `checkout_test`,
  `deny_test`) create every test with its wrapper, and the wrappers' behaviour is tested by
  `xtask/tests/bazel_hermetic.rs` (`a_test_sees_only_the_pinned_tools_and_the_base`,
  `rust_tools_come_from_the_pinned_toolchains`,
  `no_cargo_configuration_from_the_host_reaches_a_test`). A test rule written by hand outside
  these macros is caught only in review until `hermetic-guard` merges.
- Rule 3: `hermetic-guard`'s `no_test_reads_the_host_environment`, a planned task.
- Rule 4: `xtask_test`'s `cc` argument is the one way to give a test `cc`; the gap closes with
  the task `hermetic-c-toolchain`.

## Consequences

- No test program sees Bazel's `PATH` (`/bin:/usr/bin:/usr/local/bin`) or any other host
  directory; Bazel's own scripts still do, which changes no test result.
- Each crate test has two targets, the wrapper and its compiled test, which doubles the test
  targets in `bazel query`, though not what `bazel test //...` runs.
- Until `hermetic-c-toolchain` merges, `task_passes` reads the host's gcc, binutils and C
  library files, as every Rust link action of the build already does.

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

## Evidence

- A throwaway package with `env = {"PATH": ""}` on an `sh_test` and on a `rust_test` of
  `//crates/kernels` (2026-12-06): both failed with exit 127, `env: 'bash': No such file or
  directory`, and `generate-xml.sh` failed the same way. A third target, a doc test's wrapper,
  never ran: it did not build, because the kernels doc test is not visible to that package.
- `test-setup.sh` of Bazel 9.3.3 begins with `#!/usr/bin/env bash` and sets `PATH=".:$PATH"`.
- With the wrappers, `bazel test //...` passes on the agents' machine, `task_passes` included
  (the pull request of the task `hermetic-rust-tools` lists the targets and counts).
