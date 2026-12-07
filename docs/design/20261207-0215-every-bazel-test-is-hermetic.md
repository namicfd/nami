# ADR-20261207-0215: Every Bazel test is hermetic

- Date: 2026-12-07
- Deciders: maintainer (the code owner; point 2 decided on #623, 2026-12-07)
- Amends: ADR-20261204-1907 (point 6, "The only variables a test inherits are `RUSTUP_ENV` in
  `bazel/xtask.bzl`, ..."; point 7, "The rustup tests carry `no-remote` ..." to "No other test
  gets a tag for this.")
- Summary: Every Bazel test is hermetic, with no local-only exception: it runs through a hermetic
  wrapper in `bazel/`, inherits no host variable, and carries no tag that takes it out of the
  sandbox or a cache; `no_test_reads_the_host_environment` keeps it so.

## Context

ADR-20261204-1907 let some tests read the host. Its point 6 passed `PATH`, `HOME` and the rustup
variables through to the tests that ran the image's rustup toolchains (`RUSTUP_ENV`). Its point
7 tagged those tests `no-remote`, and `task_passes_rustup` `external`, so that their results
stayed out of a remote cache or out of every cache, and it cached taskui's render tests per
runner image, because they loaded the host's Mesa driver and fonts.

The plan `hermetic-bazel` (#545) removed each of those reads. `hermetic-test-tools` and
`hermetic-rust-tools` give every test the pinned tools and the base through a wrapper
(ADR-20261206-1406), and `hermetic-taskui-lavapipe` gives taskui's tests a pinned lavapipe,
Vulkan loader and fonts, Ubuntu packages checked by sha256 (#623). Today no rule passes a host
variable to a test and no test carries such a tag. Nothing keeps it so: a new `env_inherit`, a
`no-remote` tag or a test rule written by hand outside the macros of `bazel/` would be caught
only in review (ADR-20261206-1406, Enforcement).

## Decision

1. **Every Bazel test is hermetic, with no exception for local runs.** A test's result depends
   only on its declared inputs, the base programs and the pinned tools (ADR-20261206-1406,
   points 1 and 5), and the known gaps that Consequences lists. No test inherits a variable
   from the host: no rule sets `env_inherit`, and no `--test_env`, `--action_env` or
   `--host_action_env` in `.bazelrc`, in the scripts of `bazel/`, or in a workflow or composite
   action passes one through (a name without a value) or names `PATH` or `HOME`. No test is
   tagged `no-remote`, `no-remote-exec`, `no-remote-cache`, `no-cache`, `external`, `local`,
   `no-sandbox` or `requires-network`, and no rule sets `local = True`, taskui's tests
   included.
2. **Pinned distro packages, the loaded lavapipe driver included, count as pinned tools under
   ADR-20261204-1031 point 2.**
3. **Every test runs through a hermetic wrapper,** as ADR-20261206-1406 point 3 decided, not
   through a rule whose `PATH` is empty. A test that `bazel test //...` runs is an `sh_test`
   whose only source is one of the wrappers (`//bazel:crate_test.sh`,
   `//bazel:xtask_test.sh`, `//bazel:checkout_test.sh`, `//bazel/deny:deny_test.sh`). A
   compiled test (`rust_test`) is tagged `run_by_wrapper` and a `rust_doc_test` `manual`, each
   beside the wrapper that runs it. No rule sets a test's `PATH`: the wrappers build it at run
   time. No other test rule is used, and the build defines none of its own (`test = True`).
4. **This amends ADR-20261204-1907's points 6 and 7.** Point 6's sentence on the variables a
   test inherits now reads: no test inherits a variable; `.bazelrc` passes none through, nor
   does any script of `bazel/`, workflow or composite action. Point 7's sentences from "The
   rustup tests carry `no-remote`" to "No other test gets a tag for this" now read: no test is
   tagged `no-remote`, `external` or any tag of point 1, and every result is cached as any
   other. The rest of point 7 stands: the results that still depend on the image, the build's
   C toolchain and libraries and `mold`, and on macOS the image's git, base and clang, are
   cached per runner image. taskui's render tests and the rustup tests are no longer among
   them.

## Enforcement

- Rules 1 and 3: `no_test_reads_the_host_environment` in `xtask/tests/bazel_hermetic.rs` reads
  every `*.bzl` and `BUILD.bazel` file of the checkout, `.bazelrc`, the scripts in `bazel/`, the
  workflows and the composite actions, and fails on each form of rule 1 and on a test that runs
  no hermetic wrapper. `the_guard_fires_on_every_banned_form` runs its checker on one planted
  text per form, each of which must be reported, and on clean texts, which must not be.
  `no_test_is_tagged_no_remote` fails on a `no-remote` in any Starlark file. They run under cargo
  and under Bazel, on Linux and macOS; under Bazel their data is the walked tree, so a new file
  is read without an edit of `xtask/BUILD.bazel`.
- The guard reads text, so a form assembled from pieces gets past it: a tag or flag built by
  concatenation, a rule loaded under another name, a wrapper's label in a variable, a package
  reached through a link to a directory. That is a deliberate act, not an honest mistake
  (ADR-20261202-1638), and the test's module doc names it as a known limit. A compiled test
  counts as wrapped when its file also defines a wrapper `sh_test`; the guard does not check
  that this wrapper runs it.
- Rule 2: a decision, with no mechanism of its own; adding a package is an edit of
  `MODULE.bazel`, which the code owner reviews (ADR-20261204-1031, point 2).
- Rule 4: this ADR.

## Consequences

- A test rule written by hand, outside the macros of `bazel/`, now fails the guard unless it runs
  a wrapper, which closes the gap that ADR-20261206-1406's Enforcement left to review.
- Every test result can go to any cache, a remote one included (ADR-20261205-1214, option B),
  with no tag to keep one out.
- `bazel_hermetic` reruns under Bazel on any change of the walked tree, a few seconds.
- Known gaps, each with its fix or its record:
  - the build's C toolchain, which `task_passes` gets as `cc`, is the host's until the task
    `hermetic-c-toolchain` pins gcc (ADR-20261206-1406, point 4);
  - on macOS, git and the base programs (#606) and clang (#617) are the image's
    (ADR-20261206-1406, point 5);
  - a test process loads the host's glibc, and the Vulkan loader lists `/etc/vulkan`'s implicit
    layers and reads its settings (`bazel/README.md`, Known limits);
  - taskui's doc test gets none of the pinned driver's environment (#625), and taskui has no doc
    example for it to run;
  - the container proof of taskui's tests was not run: a known gap, accepted by the code owner
    on 2026-12-07 on the strace evidence of #623.

## Alternatives considered

- **A guard on `bazel query` or `bazel aquery` output:** exact where the text scan is not, but
  it cannot run as a test, inside Bazel's sandbox, so it would be a new CI step beside
  `bazel test`, more machinery for the deliberate routes the text scan misses
  (ADR-20261204-1959).
- **An empty `PATH` in each test rule's `env`:** impossible, as ADR-20261206-1406 shows; the
  wrapper is the check's subject instead.
- **Keeping `no-remote` on taskui's tests,** so that a host driver's results stay out of a
  remote cache: unneeded once the driver is pinned, and the code owner decided that a pinned
  driver counts as a pinned tool (point 2).

## Evidence

- On `main` after #623, no Starlark file, `.bazelrc`, script of `bazel/`, workflow or composite
  action holds a form of point 1, and every test is created by `cargo_package`, `xtask_test`,
  `checkout_test` or `deny_test` with its wrapper: `no_test_reads_the_host_environment` passes,
  and each planted form fails it.
- taskui's tests under strace open nothing of the host but glibc, `/etc/ld.so.cache` and the
  listing of `/etc/vulkan/implicit_layer.d` (#623).
- The code owner's decision on pinned distro packages, on #623 (2026-12-07).
