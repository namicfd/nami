# Hermetic Bazel tests

## Goal

Every Bazel test reads only its declared inputs, so that it can run on any machine, locally or
by remote execution, and so that a cached result from one machine can be trusted on another. The
maintainer decided on 2026-12-05 that the tests must be made hermetic (#545). This plan does that
in six PRs.

The BuildBuddy remote-execution spike of 2026-12-05 found what is not hermetic today. On a stock
Ubuntu 24.04 image, the crates built and their tests passed, but these did not:

| What | Why | Task |
|---|---|---|
| Every xtask test, `//:tidy_*` and `//:fmt_check` | `bazel/xtask_test.sh` and `bazel/checkout_test.sh` copy the declared data with `cpio`, which the image lacks | `hermetic-test-tools` |
| The xtask tests that run `git` or `bash` | they take them from the host's `/usr/bin` | `hermetic-rust-tools` |
| `unit_test_rustup`, `clippy_fixtures_rustup`, `crate_graph_rustup`, `style_guide_examples_rustup`, `task_passes_rustup` and `//:fmt_check` | they run rustup's cargo, clippy, rustfmt and nextest, and whatever `RUSTC_WRAPPER` the host's cargo configuration sets (one failed through the host's sccache) | `hermetic-rust-tools` |
| taskui's unit tests | they need a Vulkan driver and fonts, and take Mesa's and the fonts from the host | `hermetic-taskui-lavapipe` |

A related cost is that `apps/taskui` depends on `//xtask:xtask_lib`, so every xtask edit relinks
the GUI app and its tests in two configurations. That is about half of what a fresh runner
downloads from a remote cache after an xtask change. `taskui-task-model` removes that dependency.

Why it matters: with remote execution, the spike cut a fresh runner's download for an xtask
change from 1,568 MB to 121 MB. All of the 121 MB that remained were the binaries of the tests
above, which had to run locally. On every run, the rustup tests, which no remote cache holds,
download 131 MB by themselves. And a result produced with the host's tools depends on whatever
that host has installed.

Which remote cache, or remote execution, comes next is still the maintainer's choice.
ADR-20261205-1214 took GitHub's cache action for macOS for now, left a remote cache on R2 as
its option B, and set BuildBuddy aside; the spike of 2026-12-05 measured BuildBuddy again for
that choice. Nothing in this plan assumes R2, BuildBuddy or neither. The tasks make the tests
hermetic, which any of them needs. The cache and executor settings are not part of this plan
(see Out of scope).

**#545.** This plan is part of #545, which is closed. The last of its tasks to merge,
`hermetic-c-toolchain`, says `Part of #545`.

## What hermetic means here

A test may use:

- **its declared inputs:** the files in its `data`, the test binary, and the tools that Bazel
  downloads, each pinned by sha256 (ADR-20261204-1031, point 2);
- **the base,** which every Linux machine and executor image has: the kernel, glibc 2.39 or
  later with its dynamic loader (the glibc of Ubuntu 24.04, which the pinned packages need),
  and a fixed list of programs from Debian's Essential set: coreutils, findutils, grep and sed,
  and bash for the wrapper scripts themselves, which `sh_test` starts with the host's bash. The
  Bazel toolchains already link against the host's glibc, so this is the boundary the build
  has today. The wrappers write the list down once, check the glibc version and fail with a
  message that names it, and `bazel/README.md` names both. As built (`hermetic-rust-tools`),
  the base also holds `sh`, which the fake programs of xtask's tests name in `#!/bin/sh` lines
  and `xtask/src/hook.rs` runs, and a test's `bash` is the base's: with `xtask/agent-token.sh`
  replaced by Rust (#591), no test needs a pinned one.

Nothing else. In particular, the test process gets no `PATH`, `HOME`, `RUSTUP_HOME` or
`CARGO_HOME` from the host, and no directory of the host such as `/usr/bin` on its `PATH`.
Bazel's own test runner keeps Bazel's `PATH`, which it cannot run without; the wrapper that runs
the test program gives the program its own (ADR-20261206-1406). No test's cargo
links a binary, so there is no `cc` on that `PATH` (point 4 there). A program outside the base and
the pinned tools is not found, so the test fails hard and names the program. It never falls back
to whatever the host has.

**No exception, taskui's tests included.** They need a Vulkan driver and fonts, and those
become pinned inputs too: Mesa's software Vulkan driver (lavapipe), the Vulkan loader, a font
and their libraries, which the test process loads (`hermetic-taskui-lavapipe`). This plan
counts a pinned driver loaded into a test process as a pinned tool; `hermetic-guard`'s ADR writes
that down, and the code owner decides at `hermetic-taskui-lavapipe`'s review whether an ADR must
come first (that task's section says how). The maintainer would like everything
hermetic, and would have accepted a local-only exception for taskui only if this were a major
pain (2026-12-05, through his proxy). The lavapipe spike of 2026-12-05 found it cheap: 39
pinned Ubuntu packages and a few environment variables. So no test is tagged `no-remote`, and
the guard allows no exception.

**Git at the workspace root.** Since #544, `bazel/workspace_status.sh` runs as Bazel's
`--workspace_status_command` and fails unless git's top level is the workspace root. So every
Bazel build needs a git checkout, and a tree exported with `git archive` does not build. The
command runs on the Bazel client, before any action, and only stamped actions read its output
files as inputs, so remote execution does not need git on the executor. No task in this plan
builds with Bazel from an exported tree: the xtask tests copy trees and run cargo or xtask in
them, not Bazel.

## Order

```
hermetic-test-tools ── hermetic-rust-tools ── hermetic-taskui-lavapipe ──┐
miri (strict-rust) ──────────────────────────────────────────────────────┴── hermetic-guard
hermetic-guard, bans-and-file-rules (strict-rust) ── taskui-task-model
taskui-task-model ── rustdoc-gate (strict-rust)
taskui-task-model ── hermetic-c-toolchain
```

`hermetic-c-toolchain`, added by `hermetic-rust-tools` (ADR-20261206-1406), changes
`MODULE.bazel`, `bazel/` and `xtask/BUILD.bazel`. Every task of this plan owns
`xtask/BUILD.bazel`, and most also `MODULE.bazel` or `bazel/`, so it comes after the last of
them.

`hermetic-rust-tools` and `hermetic-taskui-lavapipe` each also wait for `miri` if, and only if,
the code owner asks that task for an ADR (their sections say why); the diagram shows the case
without one.

- **The Bazel tasks run in series.** They all change `bazel/`, `xtask/BUILD.bazel` and
  `xtask/tests/bazel_hermetic.rs`, and the second and third also `MODULE.bazel` and
  `MODULE.bazel.lock`. All of them wait for the code owner anyway, so the plans README would merge
  them into one task if a reviewer could read the result in one sitting. Pinned system packages,
  a pinned Vulkan driver, rustup over Bazel's toolchains, the guard and its policy ADR together
  are too much for that.
- **One switch-over.** Old and new never run side by side (ADR-20261205-0442), so every test
  moves to the hermetic environment in one PR, `hermetic-rust-tools`, which is the largest
  task. The one thing it leaves to the next task is taskui's Vulkan driver and fonts, which the
  test process loads rather than runs: a gap that `hermetic-taskui-lavapipe` closes.
  `hermetic-test-tools` comes first with the one change that is the same for every target: the
  copy without `cpio`, which lets the xtask tests and tidy's three checks run on an
  image without `cpio`. `hermetic-taskui-lavapipe` follows `hermetic-rust-tools`, whose rule
  for Ubuntu packages it reuses.
- **`hermetic-guard` waits for `miri` too.** Its policy ADR goes in `docs/design`, which `miri`
  (strict-rust) owns, and tidy requires that tasks which may run at the same time own disjoint
  paths. Until it merges, nothing stops a new test from reading the host: a known gap that this
  task closes.
- **`taskui-task-model` comes last.** It also changes `MODULE.bazel` (a new workspace
  manifest), `xtask/BUILD.bazel` and `docs/design`. It changes `apps/taskui/src`, the root
  `Cargo.toml` and `xtask/src/tidy.rs` too, and open tasks of strict-rust and tracking-view own
  those: `literal-and-cfg-forms`, `bans-and-file-rules`, `rustdoc-gate` and the taskui tasks.
  So it joins strict-rust's line between
  `bans-and-file-rules` and `rustdoc-gate`: it depends on the former, and `rustdoc-gate` now
  depends on it. `rustdoc-gate` also waits for M0's `m0-restart` and `m0-wire-references`,
  which are several tasks away, so this task should be done before `rustdoc-gate` could start,
  and strict-rust should not slip.
- **Every task touches protected paths, so each waits for the code owner:**
  - `hermetic-test-tools`: `bazel/`, `xtask/`;
  - `hermetic-rust-tools`: `bazel/`, `MODULE.bazel`, `MODULE.bazel.lock`, `.bazelrc`, the root
    `BUILD.bazel`, `xtask/`, and its policy ADR in `docs/design/` (ADR-20261206-1406);
  - `hermetic-c-toolchain`: `bazel/`, `MODULE.bazel`, `MODULE.bazel.lock`, `.bazelrc`,
    `xtask/`;
  - `hermetic-taskui-lavapipe`: `bazel/`, `MODULE.bazel`, `MODULE.bazel.lock`, `xtask/`;
  - `hermetic-guard`: `bazel/`, `xtask/`, `docs/design/`;
  - `taskui-task-model`: `Cargo.toml`, `Cargo.lock`, `MODULE.bazel`, `MODULE.bazel.lock`,
    `xtask/`, `.github/CODEOWNERS`, `.github/workflows/gpui-apps.yml`, `docs/design/`, `AGENTS.md`,
    `.claude/agents/tigerstyle-reviewer.md`, and the manifests of taskui and the new package.

  None of them is a rule path, so none can merge on the ratchet's proof alone.

This PR changes two other plans, only as far as this plan needs:

- strict-rust: `rustdoc-gate` gains the dependency on `taskui-task-model`;
- tracking-view: a note at the top of `taskui-model`'s section says that after
  `taskui-task-model` merges it reads `task_model::...` instead of `xtask::...`, and that its
  fixture gives its claims as data, not as git branches. The wording of its acceptance test
  `states_match_a_hand_written_fixture` changes to match; `claims::list` itself stays covered by
  xtask's `xtask/tests/task_claims.rs`. Its `tasks.json` entry does not change.

## Rules for every task

- **Fail hard, with one way.** A missing program is "command not found". A wrong sha256 fails
  the fetch. There is no fallback to the host's tool, no "if installed" branch and no branch
  that keeps some targets on the old way.
- **No side by side** (ADR-20261205-0442). The PR that adds the hermetic way removes the old one,
  for every target at once: the `cpio` copy, the inherited environment, the `*_rustup` targets,
  `RUSTUP_ENV`, the `rustup` and `external` tags. The short gaps between tasks are named in the
  task that opens them, with the task that closes them.
- **A rule that cannot hold stops the task.** If Bazel cannot run a test the way this plan
  says, such as with an empty `PATH`, the task stops and the code owner decides, through a
  policy ADR. A task never weakens this plan's rules or the guard in its own PR.
- **The xtask tests' code stays as it is.** The wrappers give the tests the environment they
  need: a scratch `HOME` with no git configuration, the pinned tools on `PATH`. If a test cannot
  pass that way, the PR says why and changes only the test's environment, never an expected
  value.
- **Nothing is skipped.** Every test that runs today still runs in `bazel test //...`. Each PR
  lists the test targets before and after, and the counts of tests each target ran.
- **Document the result.** `bazel/README.md`, sections "xtask's tests" and "Known limits", says
  what is hermetic and what is not, after each task.

## Out of scope

- **The remote cache and remote execution:** flags, credentials, an executor image, and CI's
  use of them. They depend on the maintainer's choice of a remote cache, and are CI
  phase 3 (ADR-20261204-1031, point 6; ADR-20261205-1214). Once these tasks are done, both work
  without further test changes.
- **Repository rules,** which run on the client when Bazel fetches, not in a test:
  `@crate_sources` fetches git dependencies with the host's `git`, and crate_universe resolves
  with its own cargo. Their results are checked by commit hash and sha256. They stay in
  `bazel/README.md`'s Known limits.
- **cargo:** `just check`, `cargo xtask task check-pr`, the lints' UI tests and mutation
  testing keep running rustup's tools, as before.
- **`ci.yml`'s `env -i` step,** which pins the environment so that the rustup tests' action keys
  match the cached ones. It is still needed for the repository rules, which see `PATH` and
  `CARGO_TARGET_DIR`. Other open tasks own `ci.yml`, so `hermetic-rust-tools` files a docs issue
  for the comment that it makes stale, and does not edit the file.
- **taskui's tests under cargo,** in `ci.yml`'s and `post-merge.yml`'s cargo jobs, which keep
  installing Mesa and a font on the runner. Only Bazel's tests are made hermetic.

## Tasks

### hermetic-test-tools

Make the two wrappers copy the declared data without `cpio`, the same way for every target.

**The copy.** `bazel/xtask_test.sh` and `bazel/checkout_test.sh` copy the declared data,
dereferenced, into `$TEST_TMPDIR/checkout` with `find | cpio -pdmL`. Replace `cpio` with
coreutils, for example `cp -L --parents` per file. The copy still takes only the declared data,
and leaves out the binaries and the tool trees below. The wrappers then use only base programs,
which the copy loop and `run_one` already do apart from `cpio`. Every target, the `*_rustup`
ones included, copies this one way; nothing else changes, so nothing runs old and new side by
side.

**Acceptance.** A new test file, `xtask/tests/bazel_hermetic.rs`, with its `INTEGRATION` entry
in `xtask/BUILD.bazel`. It runs the wrappers under cargo on a small fake runfiles tree, with a
script as the test binary:

- `the_wrappers_copy_with_only_the_base_programs`: both wrappers, run with `PATH` holding links
  to the base programs only, copy every declared file and run the fake test. Today this fails,
  because `cpio` is not in the base.

The PR also reports `bazel test //...` passing, and the targets and test counts before and
after.

**Out of scope:** the tests' environment and tools (next task).

### hermetic-rust-tools

The switch-over: every Bazel test gets the hermetic environment in this one PR. The xtask tests
get `git` from Bazel; the rustup tests and `//:fmt_check` get Rust tools that Bazel pins; every
test program runs through a wrapper that gives it its `PATH`; and nothing inherits the host's
environment. One gap stays until the next task: taskui's tests still load the host's Vulkan
driver and fonts, which `hermetic-taskui-lavapipe` pins.

**As built.** Where the PR differs from the plan as first written, this list holds; the text
after it is updated to match:

- **An empty `PATH` in a rule cannot hold.** Bazel's `test-setup.sh` and `generate-xml.sh`
  start with `#!/usr/bin/env bash` and run coreutils, so every test with `env = {"PATH": ""}`
  exits 127 before its code runs. The task stopped, and the code owner decided
  (ADR-20261206-1406, 2026-12-06): Bazel's runner keeps its `PATH`, and every test program runs
  through a wrapper that sets the program's. A crate's compiled tests run through
  `bazel/crate_test.sh` with an empty `PATH`, its doc tests with the base's (rules_rust's doc
  test runner runs `env` and `ln`); xtask's tests and the checkout tests through
  `xtask_test.sh` and `checkout_test.sh` with the base and the pinned tools; cargo deny's with
  the base. Doc tests' `rust_doc_test` is tagged `manual`. The compiled tests are tagged
  `run_by_wrapper`, which `.bazelrc` filters out of `bazel test`, and not `manual`, so that
  `//...` still builds them and the clippy, rustfmt and dylint aspects still check them.
- **The packages are git and its two libraries** (libpcre2-8-0, zlib1g). #591 replaced
  `xtask/agent-token.sh` with Rust, and #589 stopped `hook.rs` and its tests running `kill`,
  `cat` and `mkfifo` (both at the code owner's request, 2026-12-06), so no test runs `openssl`,
  `jq`, `kill` or a pinned `bash`. `sh` joins the base instead of being pinned.
- **rustup accepts the toolchains** that `bazel/rust_tools.bzl` links into its home, so no proxy.
  One component is downloaded beside them: rules_rust gives the stable toolchain the nightly's
  rustfmt, which cannot load the stable compiler's library, so the 1.100.0 toolchain gets
  `rustfmt-1.100.0`'s own programs, by the sha256 that `MODULE.bazel` already pins.
- **A test that links needs `cc`.** `task_passes` runs `cargo nextest` on a fixture crate, which
  links. It gets the compiler of Bazel's C toolchain as `cc` (`xtask_test(cc = True)`), the
  host's gcc, which the build links with: a known gap that `hermetic-c-toolchain` closes.
  Since #1251 no test runs nextest or links through cargo, and the `cc` option is gone.
- **A declared file whose link points nowhere fails the copy,** naming it, instead of being left
  out silently (#573's review); `a_declared_link_that_points_nowhere_fails` tests it, and
  `crate_tests_get_an_empty_path_and_doc_tests_the_base` tests `crate_test.sh`.
- **macOS.** #523 moved the macOS jobs to Bazel on aarch64 macOS while this task was open. The
  code owner decided (ADR-20261206-1406, point 5, 2026-12-06): there, the Rust tools are pinned
  as on Linux (rules_rust's aarch64-apple-darwin toolchains, rustup and nextest by sha256), and
  git, `sh` and the rest of the base are the image's, git a known gap (#606). The glibc check is
  Linux only. The wrappers keep to bash 3.2 and to what GNU and BSD tools share (#599 did so
  for the copy first), and the base list is written per system. `task_passes`'s `cc` there is
  the image's `/usr/bin/clang`, since rules_cc's compiler is a relative path to a wrapper
  script outside the test's files: another known gap (#617). Later, ADR-20261222-1104 closed
  the gap on git: on macOS it is pinned too, as conda-forge's packages.

**The packages.** Pin `git` and any other program outside the base that a test runs, as Ubuntu
24.04 packages from `snapshot.ubuntu.com`. Pin each by URL and sha256 in `MODULE.bazel`,
together with every library they load beyond glibc. One repository rule in `bazel/` unpacks them
into one tree and exposes the files it keeps (`:tree`) and a marker (`:MARKER`) by which the
wrappers find them; `hermetic-taskui-lavapipe` reuses it. That is git alone (As built, above),
without its http and imap helpers, which load libcurl.

Whether these need an ADR is the code owner's question, when they review the `MODULE.bazel`
edit. ADR-20261204-1031, point 2, allows pinned build-time tools by an edit of `MODULE.bazel`,
and asks for an ADR for a new kind of tool, such as a second language's toolchain. This plan's
view is that they are the kind it allows: like cargo-deny's release binary, each is a prebuilt
program downloaded by URL, checked by sha256 and never linked into a nami crate, and a package
format with its libraries is a way to download such a program, not a new kind of tool. The PR
asks the question explicitly. If the code owner judges them a new kind, the task waits for
`miri`, which owns `docs/design`, and adds the policy ADR: a conditional edge that the Order
section names.

**The Rust tools.** The rustup tests use rustup's interface. They run `cargo`, `cargo clippy`,
`rustfmt` with a `+<toolchain>` argument, `RUSTUP_TOOLCHAIN` and `rust-toolchain.toml`, and
`cargo nextest`. Give them that interface over the toolchains that `MODULE.bazel` already pins:

- rustup itself, pinned: `rustup-init` from `static.rust-lang.org/rustup/archive/<version>/`,
  by sha256;
- a `RUSTUP_HOME` whose toolchains, `1.100.0` and `nightly-2026-08-20` with the components the
  tests use, are the toolchain repositories of rules_rust. Point rustup's download server at an
  address that does not resolve, and turn auto-install off, so that an attempt to install
  anything fails hard;
- cargo-nextest's release binary, at the version `.github/actions/setup` installs, as an
  `http_archive` like `cargo_deny`.

If rustup refuses toolchains it did not install, write a small proxy in `bazel/` instead. It
implements exactly the interface the tests use, for exactly the two pinned toolchains, and fails
on any other. The PR says which of the two it uses and why. This is a choice made once in the
PR, not a fallback at run time.

**The environment.** The wrappers run each test with:

- `PATH` set to one directory the wrapper builds in `$TEST_TMPDIR`. It holds links to the
  pinned tools, the Rust tools above and the base programs, which one array lists; `bash` and
  `sh` are the base's. No host directory is on `PATH`.
- Every path compiled into a pinned tool pointed into the tree or switched off: git's exec path
  (`GIT_EXEC_PATH`), its system configuration (`GIT_CONFIG_NOSYSTEM=1`), and the libraries
  (`LD_LIBRARY_PATH`, the tree's libraries only, never glibc).
- `HOME` in `$TEST_TMPDIR`, empty, whatever the host's is.
- No cargo configuration from the host. Cargo reads `$CARGO_HOME/config.toml` and also the
  `.cargo/config.toml` of every directory above the one it runs in, whatever `CARGO_HOME` says.
  Bazel's output base can lie below `$HOME` or a checkout, and the agents' `~/.cargo/config.toml`
  sets `rustc-wrapper` to sccache, which is how the spike's failure came about. So the wrapper
  makes the checkout copy, `CARGO_HOME` and `RUSTUP_HOME` below a fresh scratch directory (as
  it already does for `TMPDIR`), checks that no directory above the copy holds a `.cargo/config`
  or `.cargo/config.toml`, and fails hard, naming the file, if one does. The scratch
  directory's parent is a wrapper argument: `bazel/xtask.bzl` passes `/tmp`, and the tests
  below pass a private directory of their own. `RUSTC_WRAPPER` and the other variables of
  cargo's configuration are unset. The checkout's own `.cargo/config.toml` is a declared input
  inside the copy, and stays.

`bazel/xtask.bzl` and `bazel/checks.bzl` pass the tool trees to the wrappers. The list of base
programs and the code that builds the `PATH` directory live in one file in `bazel/`, which every
test script uses.

**Every test program runs through a wrapper that sets its `PATH`** (ADR-20261206-1406; the plan
first asked for `PATH = ""` in each rule's `env`, which Bazel's own test runner cannot run with).
A wrapper that needs programs builds its `PATH` from that file.

- **cargo deny's tests.** `deny_test` (`//:deny_workspace` and `//:deny_apps`) runs
  `bazel/deny/deny_test.sh`, which expects cargo-deny to log that it failed to run cargo, which
  a `cargo` on `PATH` would change. `deny_test.sh` builds the base-only `PATH`, and copies the
  workspace below a fresh scratch directory, since cargo-deny's index lookup reads the cargo
  configuration of every directory above the workspace.
- **The crates' tests.** No crate test runs a program, and nor do taskui's, so
  `bazel/crate_test.sh` runs them with an empty `PATH`: one that starts to run a program fails
  hard instead of using the host's. A test that needs a program belongs in xtask's tests, which
  get the pinned tools.
- **The doc tests.** rules_rust's doc test runner runs `env` and `ln` before it clears the
  environment for rustdoc, so `crate_test.sh` gives it the base's `PATH`. The `rust_doc_test`
  itself is tagged `manual`, so that `bazel test //...` runs it once, through the wrapper.

**The targets.** Remove `RUSTUP_ENV`, `env_inherit`, the `rustup` parameter and tag,
`no-remote`, and `cached = False` with its `external` tag. A `*_rustup` target merges back
into its sibling where the data allow, or keeps its own target under a name without the suffix.
xtask's code does not change.

**Acceptance** (in `xtask/tests/bazel_hermetic.rs`):

- `a_test_sees_only_the_pinned_tools_and_the_base`: given a fake tool tree, and with decoy
  `git`, `openssl`, `cpio` and `bash` programs on the caller's `PATH`, the fake test records
  `command -v git openssl bash cpio`, `PATH` and `HOME`. `PATH` is exactly the one directory
  that the wrapper builds below `$TEST_TMPDIR`, with nothing of the caller's `PATH` after it.
  `git` resolves into the tree and `bash` to the base's; `openssl` and `cpio` resolve nowhere;
  `HOME` lies below `$TEST_TMPDIR`.
- `rust_tools_come_from_the_pinned_toolchains`: given fake toolchain, rustup and nextest trees,
  the wrapper's fake test records `command -v cargo rustfmt rustup cargo-nextest`,
  `RUSTUP_HOME`, `CARGO_HOME` and `RUSTC_WRAPPER`. Each tool resolves into its declared tree, the
  homes lie below the wrapper's scratch directory, and `RUSTC_WRAPPER` is unset even when the
  caller set it.
- `no_cargo_configuration_from_the_host_reaches_a_test`: the caller's `HOME` and `TEST_TMPDIR`
  lie below a directory whose `.cargo/config.toml` sets `build.rustc-wrapper`. The fake test
  records every `.cargo/config` and `.cargo/config.toml` in its working directory's parents
  above the copy, and in `CARGO_HOME`: there is none. A second case gives the wrapper a scratch
  parent inside the test's own temporary directory, puts such a file above it, and checks that
  the wrapper fails, naming it. Neither case writes outside the test's own temporary directory,
  never to the shared `/tmp/.cargo`.

The PR also reports `bazel test //...` passing on the agents' machine, whose `/usr/bin` has
`git`, `cpio` and `openssl`; that a warm `bazel test //... --config=check` with nothing changed
reruns no test (today it reruns `task_passes_rustup`, which is never cached); and the targets
and test counts before and after.

**Also:** update `bazel/README.md`, and file a docs issue for the comment in `ci.yml` that this
makes stale (Out of scope).

**A known gap until `hermetic-guard`.** Policy ADR-20261204-1907, points 6 and 7, describes
`RUSTUP_ENV`, the rustup tests' `no-remote` and `task_passes_rustup`'s `external` tag, which this
task removes. From this task's merge to `hermetic-guard`'s, the ADR still describes that older,
looser setup while `main` is stricter, which loosens nothing. `hermetic-guard`, which changes
the check those points describe, amends it; this task's own ADR, ADR-20261206-1406, decides
only what the plan did not.

**Out of scope:** taskui's driver and fonts, the named gap above, which the next task closes.

### hermetic-taskui-lavapipe

Give taskui's tests a pinned Vulkan driver and font, so that under Bazel they load nothing from
the host but glibc.

**The packages.** Pin 39 Ubuntu 24.04 packages from `snapshot.ubuntu.com`, each by URL and
sha256 in `MODULE.bazel`: `mesa-vulkan-drivers` 25.2.8, `libvulkan1`, `fonts-dejavu-core`,
`libegl1` and `libglvnd0`, with every library they load, but not `libc6`. They are unpacked with
Bazel 9's own `.deb` extraction, by the rule for Ubuntu packages that `hermetic-rust-tools`
added, into a tree of their own. Its glob keeps only the lavapipe driver, its library and its
`lvp_icd` manifest, of the drivers that `mesa-vulkan-drivers` ships. The driver needs glibc
2.38 or later, within the base.

**The environment.** `bazel/cargo_package.bzl` sets it for the tests of the package `taskui`,
on Linux only, beside the empty `PATH` that every test has: tidy's `build-file-form` refuses
`test_env` in a package's `BUILD.bazel`, so it cannot go in `apps/taskui/BUILD.bazel`. macOS
does not change: its taskui job runs Bazel since #523, and renders with the system's Metal.

- `LD_LIBRARY_PATH`: the tree's library directories, derived through the runfiles, never from
  the repository's canonical name;
- `VK_DRIVER_FILES` and `VK_ICD_FILENAMES`: the tree's `lvp_icd` manifest;
- `VK_LOADER_LAYERS_DISABLE=~implicit~`, so that no layer from the host loads;
- `XDG_DATA_DIRS=/nonexistent` and `__EGL_VENDOR_LIBRARY_FILENAMES` set to a path that does not
  exist, so that neither the Vulkan loader nor libglvnd reads the host's manifests;
- `MESA_SHADER_CACHE_DISABLE=true`, so that Mesa writes no cache to `HOME`;
- `FONTCONFIG_FILE`: a `fonts.conf` that the rule generates, whose fonts directory is relative,
  in the tree.

**CI.** `gate (bazel)` runs on the home runner's image and has no Mesa step, so `ci.yml` does
not change. The cargo jobs in `ci.yml` and `post-merge.yml` keep their Mesa steps, because
cargo runs taskui's tests with the host's driver (Out of scope).

**Acceptance** (in `xtask/tests/bazel_hermetic.rs`):

- `taskui_tests_get_only_the_pinned_driver_and_fonts`: it reads `bazel/cargo_package.bzl` as
  text, under cargo, where the pinned tree itself does not exist. The macro gives the tests of
  `taskui`, on Linux, exactly the variables above with the values above, every path among them
  referring to the pinned tree or to one that does not exist, and no other package's tests get
  them.

The PR also reports `bazel test //apps/taskui/...` passing in a container without Mesa, Vulkan
or fonts installed, with an `strace -f -e trace=openat` (or equivalent) of the run that shows
that the only libraries and data files opened from the host are glibc's (the kernel's files
under `/proc`, `/sys` and `/dev` aside), and so that the `lvp_icd` manifest it loads names the
tree's driver.

**As built.** Where the PR differs from the above:

- **47 packages, not the spike's 39.** The pins are the whole Depends closure of the five
  packages but `libc6`, each at its highest version in the snapshot (46), and the globs keep
  only what a test may load. The 47th is `libegl-dev`, alone, for its
  link `libEGL.so`: khronos-egl opens `libEGL.so` as well as `libEGL.so.1`, so without it a
  host with `libegl-dev` would give the test a second libEGL.
- **Two more variables:** `VK_LAYER_PATH=/nonexistent`, so that no explicit layer of the
  host's loads, such as the validation layer that wgpu asks for in a debug build, and
  `XDG_CONFIG_DIRS=/nonexistent`, so that the loader does not read `/etc/xdg`.
- **Known limits** (`bazel/README.md`): the loader, version 1.3.275, has no variable to move
  `/etc/vulkan/implicit_layer.d` and `/etc/vulkan/loader_settings.d`, so it reads the host's
  manifests there, though `~implicit~` loads none of their libraries; and the environment also
  reaches the programs that start the test, Bazel's `test-setup.sh` and `crate_test.sh`.
- **Failing hard instead of falling back:** the `lvp_icd` manifest is the tree's own, written
  by `deb_tree`, and names lavapipe by a path relative to itself, which the loader resolves in
  the manifest's directory, so a missing driver cannot load the host's. `crate_test.sh`
  refuses to start a taskui test whose `FONTCONFIG_FILE` or `VK_DRIVER_FILES` is unset or
  names no readable file (`--needs`); `a_needed_file_that_is_missing_fails_the_test` tests
  it, and the acceptance test also checks that `cargo_package` hands the environment and
  `--needs` to taskui's test wrappers.
- **The container run:** the agents' sandbox cannot start a container. It was not run: a known
  gap, accepted by the code owner on 2026-12-07 on the strace evidence, the strace of the tests
  on a host with its own Mesa, NVIDIA EGL and fonts.
- **Mechanics:** `deb_tree` gains `files`, which writes the `fonts.conf` and the manifest into
  the tree, and exports each file of the tree as a target, for `$(rootpath)`. `LD_LIBRARY_PATH` is a make
  variable of a small rule in `bazel/cargo_package.bzl` that takes a file's runfiles directory,
  which `$(rootpath)` cannot give. `by_host` moves there from `bazel/xtask.bzl`, which loads
  `cargo_package.bzl`. The integration tests of taskui, if it gets any, get the environment
  too.

**The ADR question.** These packages put a pinned driver into the test process, not only a
program the test runs. This plan treats such a driver as a pinned tool, and `hermetic-guard`'s
ADR writes that down. Whether it already falls under ADR-20261204-1031, point 2, is the code
owner's question at this task's review, as for `hermetic-rust-tools`' packages. If they judge
that it needs an ADR first, this task waits for `miri`, which owns `docs/design`, and adds it.

### hermetic-guard

Record in a policy ADR that every Bazel test is hermetic, with no local-only exception, and add
the test that keeps it so.

**The policy ADR** (`cargo xtask adr new --policy`) amends ADR-20261204-1907:

- point 6, which lists `RUSTUP_ENV` as the only variables a test inherits: no test inherits a
  variable any more;
- point 7, which says the rustup tests carry `no-remote`, that `task_passes_rustup` is never
  cached, and that no other test gets a tag for this. Now no test is tagged `no-remote`, every
  test result depends only on declared inputs and the base, and
  `no_test_reads_the_host_environment` keeps it so.

It also says that a pinned driver loaded into a test process, such as taskui's lavapipe, counts
as a pinned tool. How a test gets its `PATH` is already decided, by ADR-20261206-1406: through a
hermetic wrapper, not its rule's `env`.

**The guard.** `no_test_reads_the_host_environment` in `xtask/tests/bazel_hermetic.rs`. It reads
every `*.bzl` and `BUILD.bazel` file of the checkout (those below `bazel/dylint/` and
`bazel/deny/` included), `.bazelrc`, the scripts in `bazel/` that pass Bazel flags (`bazel.sh`
with the flags it writes into `.bazelrc.local`, `check.sh`, `check-full.sh`, `ratchet.sh`,
`measure.sh`), and the workflows in `.github/workflows/` and the composite actions in
`.github/actions/*/action.yml`, whose `run:` steps can pass flags too. Its `INTEGRATION` entry in
`xtask/BUILD.bazel` declares those files as its data. It fails on:

- `env_inherit`;
- the tags `no-remote`, `no-remote-exec`, `no-remote-cache`, `no-cache`, `external`, `local`,
  `no-sandbox` and `requires-network`;
- `local = True`;
- a `--test_env`, `--action_env` or `--host_action_env` that passes a host variable through (a
  name without a value), or that names `PATH` or `HOME`, with or without a value;
- a test that does not run through a hermetic wrapper (ADR-20261206-1406, point 3). A test
  that `bazel test //...` runs must be an `sh_test` whose `srcs` is one of the wrappers
  (`//bazel:crate_test.sh`, `//bazel:xtask_test.sh`, `//bazel:checkout_test.sh`,
  `//bazel/deny:deny_test.sh`). A compiled test (`rust_test`) must be tagged `run_by_wrapper`,
  and a `rust_doc_test` `manual`, and each must be the `data` of such a wrapper; a bare one
  fails. A test rule that sets `PATH` in its `env` fails too: the wrappers build every `PATH`
  at run time. This covers `xtask_test`, `xtask_test_binary`, `checkout_test`, `deny_test` and
  `cargo_package`'s tests, as well as any new test.

The guard allows no exception: no test is tagged `no-remote`, taskui's included, and every test
runs through a wrapper. The test scans text, so a tag assembled
from pieces gets past it. That would be a deliberate act, not an
honest mistake (ADR-20261202-1638), and the test's module doc says so as a known limit.

By the time this task runs, `hermetic-rust-tools` has removed every form the guard bans, so the
guard on the real tree alone would also pass if it checked nothing. So its checker is a function
that is also run on short planted texts, one per banned form, each of which must fire.

**Acceptance** (in `xtask/tests/bazel_hermetic.rs`):

- `no_test_reads_the_host_environment`, as above, on the checkout.
- `the_guard_fires_on_every_banned_form`: the guard's checker, run on one planted text per
  banned form above, reports each one, and reports nothing on a clean text. The planted forms
  include a test rule with `PATH = "/usr/bin:/bin"`, an `sh_test` that runs a script of its
  own, a `rust_test` without `run_by_wrapper`, `--test_env=PATH=/usr/bin`, `--action_env=HOME`,
  such a flag in a workflow's `run:` step and in a composite action's, and a bare
  `rust_doc_test`. The clean texts include an `xtask_test`-style rule and a crate test and doc
  test wrapped as `hermetic-rust-tools` wraps them.
- `no_test_is_tagged_no_remote`: no `*.bzl` or `BUILD.bazel` file of the checkout tags a test
  `no-remote`, `bazel/cargo_package.bzl` and taskui's tests included. Today it fails: the
  `*_rustup` targets carry the tag, until `hermetic-rust-tools` removes it.

**Also:** update `bazel/README.md`'s Known limits.

**As built.** Where the PR differs from the above:

- **The policy ADR** is ADR-20261207-0215. It also records the code owner's decision that
  pinned distro packages, the loaded lavapipe driver included, count as pinned tools under
  ADR-20261204-1031 point 2.
- **The guard's data** is the whole checkout (`//:checkout`), not a list of files, so that a
  new Starlark file, script or workflow is read without an edit of `xtask/BUILD.bazel`. It
  reads more than the plan lists: plain `BUILD` files, every `*.bazelrc`, every script in
  `bazel/` and below `.github/`, the `justfile`, and `docs/` and `.claude/`, where Bazel
  would load a package too.
- **More forms fail:** a test rule other than `sh_test`, `rust_test` and `rust_doc_test`
  (`rust_test_suite` included), a custom test rule (`test = True`), a `--test_tag_filters`
  without `-run_by_wrapper` or a `.bazelrc` without it, a strategy flag set to `local` or
  `standalone`, a `--modify_execution_info` that adds a banned tag,
  `--incompatible_strict_action_env` turned off, a bazelrc `import` or `--bazelrc` flag that
  names a file the guard does not read, and a macro named `sh_test`, `rust_test` or
  `rust_doc_test`. A plain call of any other test rule's name is judged as the rule unless its
  file defines that macro or, since #643, loads it from the `.bzl` file that defines it
  (ADR-20261216-0158). A compiled test counts as "the `data` of such a wrapper" when its file
  also defines an `sh_test` that runs a wrapper; the guard does not check that this wrapper
  runs that test, a known limit the test's module doc names.
- **`no_test_is_tagged_no_remote` passes from the start:** `hermetic-rust-tools` removed the
  `*_rustup` targets before this task began.
- **The tests that read text run on macOS too:** `bazel_hermetic`'s Linux-only gate now covers
  only the wrappers' tests, which fake Linux's pinned trees. Since #1283 no CI job runs either
  on macOS (ADR-20261222-1807).

### taskui-task-model

taskui stops depending on xtask. Today it reads two types from it, `xtask::task::State` and
`xtask::task::claims::Claim` (`apps/taskui/src/board.rs`, `view.rs`), and tracking-view's
`taskui-model` plans to read `plan::load`, `claims::list`, `states` and `json` as well. Through
them it links the whole xtask library, so every xtask edit relinks the GUI app and its tests
twice.

- **A new workspace package, `task-model/`,** with no dependencies, in the tooling scope like
  xtask (tidy's `Scope::Tooling`: it lies outside `crates/`). It takes from xtask the task model
  that `cargo xtask task status` computes: the plan loading and its `Task`, the claims listing
  and `Claim`, `State` and `states`, and `json`. xtask uses them from there, and
  `cargo xtask task` behaves as before.
- **Rule code stays in xtask.** The checks that report tidy violations (`plan-files`,
  `plan-stage`, `tasks-json`, `task-graph`, `task-owner-paths`, `plan-section`) stay in
  `xtask/src/task/plan.rs`. The loader in `task-model` returns its own error type (file, line,
  rule id and message), which xtask's wrapper of the loader turns into `tidy::Violation`s. The
  check that a task id does not start with `issue-` (ADR-0021), in `task_from_json` today,
  moves from the loader into that wrapper, so `issue::ID_PREFIX` keeps one source in xtask, and
  the tidy rules do not change. taskui, which will call the loader once tracking-view's
  `taskui-model` lands, needs no such check of its own: tidy runs that check on every plan
  before it reaches `main`, which taskui reads.
  As built, the loader reports what keeps it from loading a task, a plan directory without both
  files and a schema error, as a `Problem` that names its rule (`plan-files`, `tasks-json`),
  and xtask's wrapper reports it as a tidy violation; the other rules' checks are xtask's.
- **It stays guarded like xtask.** The moved code includes what `task check-pr` and tidy use to
  read plans, and what the ratchet, the review and the queue use to parse JSON. So
  `/task-model/ @cxkoda` goes in `.github/CODEOWNERS`, `task-model/` in AGENTS.md's protected
  paths, and `task-model/` in the ratchet's `TOOLING_DIRECTORIES`
  (`xtask/src/ratchet/scope.rs`), so that an edit there gets the ratchet's checks as an edit of
  xtask's core does. The tests that pin the CODEOWNERS list (`xtask/src/pull_request.rs`) follow.
  As built, `task-model` is also one of the ratchet's scope classes
  (`TOOLING_CLASSES` in `xtask/src/ratchet/plant.rs`, `CLASS_DIRECTORIES` in
  `xtask/src/ratchet/snapshot.rs`, with the snapshots under `xtask/fixtures/tidy` refreshed),
  so that a rule narrowed to spare it meets a planted case, as one narrowed to spare xtask does;
  the ratchet's skip note and the tigerstyle reviewer's list of guarded paths name it too. The
  task's `owner_paths` grew by those files.
- **No program in its own tests.** Under Bazel the package's tests have an empty `PATH`
  (`hermetic-rust-tools`). Its code that runs git, the claims listing, is tested through
  xtask's tests, which get the pinned git.
- **taskui depends on `task-model`,** not on `xtask`: `apps/taskui/Cargo.toml` and
  `apps/taskui/BUILD.bazel` (`workspace_deps`). xtask's own `BUILD.bazel` gains the dependency.
- **The manifests:** the root `Cargo.toml`'s `members`, `Cargo.lock`, and the manifest in
  `MODULE.bazel`'s `WORKSPACE_MANIFESTS` (and its lock). The new package's `BUILD.bazel` is one
  `cargo_package` call.
- **A policy ADR** that amends ADR-20261201-2115, point 2. That point lists an app's allowed
  direct dependencies and names `xtask`. The ADR puts `task-model` in its place, for the same
  reason: an app reads the plans and claims with the code that `cargo xtask task` uses. It also
  records the new protected path.
- **`AGENTS.md`:** a row for the package in the repository map.

- **`.github/workflows/gpui-apps.yml`** starts its job on edits to `xtask/**`, because taskui builds
  from xtask. It now starts on `task-model/**` in its place.

After this task, `taskui-model` (tracking-view) reads the same functions as `task_model::...`.
Its tests get an empty `PATH`, so its fixture builds its claims without git. Its section in the
tracking-view plan says so.

**Acceptance** (in `xtask/tests/crate_graph.rs`):

- `taskui_does_not_depend_on_xtask`: in `cargo metadata`, taskui has no dependency on `xtask`,
  of any kind.
- `task_model_has_no_dependencies`: `task-model` depends on nothing.
- `bazel_workspace_deps_match_the_path_dependencies`: every package's `workspace_deps` and
  `workspace_dev_deps` in its `BUILD.bazel` name exactly its path dependencies and
  dev-dependencies in `Cargo.toml`. A missing one already fails the build; this catches an
  extra one, such as `//xtask:xtask_lib` left in taskui's `BUILD.bazel`, which builds fine and
  keeps the relink. It reads the files rather than running `bazel query`, because acceptance
  tests run under cargo, where Bazel is not an input. If it fires on another package today, this
  task fixes that `BUILD.bazel`.

The PR also reports what an xtask-only edit rebuilds before and after, for example with
`bazel build //... --explain`. taskui's binary and test binaries must no longer be among them.
Its description says `Part of #545`, as does that of `hermetic-c-toolchain`, which follows.

### hermetic-c-toolchain

Pin the C toolchain that links every Rust binary, for the build and the tests together, in one
switch (ADR-20261206-1406, point 4). Added by `hermetic-rust-tools`, at the code owner's
decision of 2026-12-06.

**The gap.** Bazel's C toolchain is rules_cc's autoconfigured one: the host's `gcc`, its
binutils and the C library's development files (`crt1.o`, `libc.so`'s linker script,
`libc_nonshared.a`). Every Rust link action of the build uses it, and so does `task_passes`,
which gets its compiler as `cc` so that its nextest can link a fixture crate
(`xtask_test(cc = True)`). The result of a link therefore depends on what the host installed.

**The change.**

- Pin gcc, binutils and libc6-dev as Ubuntu 24.04 packages from the snapshot that
  `hermetic-rust-tools` uses, with every package they need beyond glibc (gcc's `cc1` and
  `collect2`, its libraries such as libgmp, libmpfr, libmpc and libisl, libgcc's development
  files, binutils' libraries), through `deb_tree` (`bazel/debs.bzl`).
- Register a C toolchain over that tree for the build, in place of the autoconfigured one, so
  that rules_rust links with it. Nothing of the host's `/usr/bin` or `/usr/lib/gcc` reaches a
  link; a missing file fails the build.
- `task_passes` keeps getting the registered toolchain's compiler as `cc`, which is now the
  pinned one: no second way to give a test a compiler.
- Old and new never run side by side: the autoconfigured toolchain is not registered once the
  pinned one is.

If the doc tests' runner (rules_rust's `rust_doc_test`, which links through the C toolchain
too) or the dylint driver cannot use the registered toolchain, the task stops and reports, as
`hermetic-rust-tools` did.

**Acceptance** (in `xtask/tests/bazel_hermetic.rs`):

- `cc_comes_from_the_pinned_c_toolchain`: `.bazelrc` turns rules_cc's detection of the host's
  toolchain off (`--repo_env=BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=1`), and `MODULE.bazel`
  registers a C toolchain whose tools lie in a `deb_tree` repository. Today it fails: the
  toolchain is detected from the host.

The PR also reports `bazel test //...` passing, `bazel build --config=dylint` passing, the
targets and test counts before and after, and which programs of the host a link still opens,
from `strace -f -e trace=execve,openat` on one link action: none outside the base's glibc.
Its description says `Part of #545`.

**As built.** Where the PR differs from the above:

- **A rule of its own beside `deb_tree`.** `deb_c_toolchain` (`bazel/debs.bzl`) unpacks with
  `deb_tree`'s code, but into two directories: gcc 13 and binutils with every library they load
  beyond glibc (34 packages) into `root/`, and the C library that a link reads into `sysroot/`
  (7 packages, `libc6` included). libc6-dev's linker scripts name `libc.so.6`, so a link with
  the pinned libc6-dev needs a libc6 too; it lies apart from `root/` so that the tools'
  `LD_LIBRARY_PATH` never holds a glibc that differs from the host's loader. So the acceptance
  test reads "a `deb_c_toolchain` repository" for "a `deb_tree` repository".
- **One wrapper, `bazel/c_tool.sh`.** Each tool is a copy of it, `bin/<tool>`: it gives gcc
  `--sysroot` and `-B` into the tree, the packages' libraries and a `PATH` of the tree's
  programs alone, and it finds the tree from its own path, through the link that
  `bazel/hermetic.sh` makes as `cc`. #1251 deleted that link and the step that followed it.
- **`cc` by label.** rules_cc's `$(CC)` is the tool's path in the execution root, which a
  test's runfiles do not hold, so `xtask_test(cc = True)` names the same file,
  `@c_toolchain//:bin/gcc`, with the files a link reads. #1251 deleted that option and the
  `cc` link with the last test that used them.
- **The toolchain target lies in `bazel/BUILD.bazel`,** so that toolchain resolution on macOS
  does not fetch the Linux packages to read its constraints. On macOS, rules_cc still detects
  the image's toolchain (#617).
- **No mold.** `bazel/bazel.sh` no longer adds `-fuse-ld=mold` where the machine has it:
  with `-B` and `PATH` into the tree, which holds no mold, the flag would fail every link.
  Bazel's link actions run the pinned binutils' `ld`.
- **Known limit:** the wrapper runs the base's `bash` (and `realpath`, until #1251, and `env`, until
  #1256), which loads libraries of the host's, as every wrapper in `bazel/` does.
- **C compiles pass Bazel's header check:** the wrapper gives gcc its own and the sysroot's
  header directories by paths below the execution root (`-nostdinc`, `-idirafter`), after
  the caller's, and the toolchain declares them (`cxx_builtin_include_directories`), so that a
  `cc_library` builds. It includes the sysroot's `stdc-predef.h`, which stock gcc includes in
  a hosted compile, in every compile.
- **A glibc in `root/` fails the fetch,** naming the file: it belongs in `sysroot_packages`.

**Also:** update `bazel/README.md`'s Known limits and Pins.
