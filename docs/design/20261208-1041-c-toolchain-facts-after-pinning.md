# ADR-20261208-1041: The Bazel ADRs say that Linux links with the pinned C toolchain

- Date: 2026-12-08
- Deciders: maintainer
- Amends: ADR-20261204-1907 (point 6, the bullets on actions, on repository rules and on
  `bazel/bazel.sh`; point 7, the list of results that depend on the image, as ADR-20261207-0215
  point 4 worded it); ADR-20261206-1406 (Summary; point 4, "This is a known gap: ..." to "...
  in one switch."; Enforcement, Rule 4; Consequences, "Until `hermetic-c-toolchain` merges,
  ..."); ADR-20261207-0215 (Consequences, the known gap of the build's C toolchain)
- Summary: Facts only, no rule changes: on Linux the Bazel build and `task_passes`'s `cc` use
  the pinned gcc, binutils and libc6-dev of `@c_toolchain`, rules_cc detects no host toolchain,
  and `bazel/bazel.sh` adds no mold; macOS keeps the image's toolchain.

## Context

The task `hermetic-c-toolchain` (#673, merged as dcbdc7e7) pinned the C toolchain of the Bazel
build on Linux. gcc 13, binutils and libc6-dev are Ubuntu packages, each checked by its sha256,
in the repository `@c_toolchain` (`bazel/debs.bzl`, `deb_c_toolchain`), which `MODULE.bazel`
registers as the only C toolchain on Linux. `.bazelrc` turns rules_cc's detection of the host's
toolchain off there (`common:linux --repo_env=BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=1`), and
`bazel/bazel.sh` no longer adds `-fuse-ld=mold` where mold is installed. On macOS nothing
changed: rules_cc detects the image's toolchain, and `task_passes` gets the image's clang
(#617).

Three policy ADRs still describe the state before that task (#672). An ADR on `main` is not
edited (ADR-0000, point 4; ADR-20261129-1613), so this one amends them. Their text is stale,
not looser: no rule rests on the stale facts, and caching per runner image stays correct.

## Decision

This ADR changes no rule. It replaces stale descriptions with what holds since #673.

1. **ADR-20261204-1907, point 6:**
   - In the bullet on actions, "no `--action_env`, `--host_action_env`, `--repo_env` or
     `--test_env`" now reads: no `--action_env`, `--host_action_env` or `--test_env`, and one
     `--repo_env`, `common:linux --repo_env=BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=1`, a fixed value
     that passes nothing of the environment through.
   - In the bullet on repository rules, "The C toolchain's detection (rules_cc) searches
     `PATH`." now reads: on Linux rules_cc detects no C toolchain, and the pinned one's
     repository rule, `deb_c_toolchain`, reads no variable: it downloads its packages and
     extracts them. On macOS rules_cc's detection searches `PATH`.
   - The bullet on `bazel/bazel.sh` drops "and whether `mold` is on `PATH`, which adds a linker
     flag to every Rust action": the script adds no linker flag.
2. **ADR-20261204-1907, point 7,** as ADR-20261207-0215 point 4 worded it: the list of results
   that depend on the image now reads: what build-script probes (`pkg-config`) find, the host's
   glibc, which the pinned C toolchain's programs load like every program of the build, the
   base's `env`, `bash` and `realpath`, which its wrapper `bazel/c_tool.sh` runs
   (`bazel/README.md`, Known limits), and on macOS the image's C toolchain and libraries, which
   rules_cc detects, and its git, base and clang. `mold` leaves the list. The rest of point 7
   stands: those results are cached per runner image.
3. **ADR-20261206-1406:**
   - Its Summary's "gets the compiler of Bazel's C toolchain as `cc` until the task
     `hermetic-c-toolchain` pins gcc" now reads: gets the compiler of Bazel's C toolchain as
     `cc`, on Linux the pinned gcc.
   - In point 4, the sentences from "This is a known gap" to "in one switch." now read: on
     Linux that compiler, its binutils and its C library's development files are the pinned
     packages of `@c_toolchain`, the build's only C toolchain there. The rest of point 4, on
     macOS's clang (#617) and on the wrapper's check of the compiler, stands.
   - Enforcement, Rule 4's "the gap closes with the task `hermetic-c-toolchain`" now reads: on
     Linux, `cc_comes_from_the_pinned_c_toolchain` (`xtask/tests/bazel_hermetic.rs`) reads
     the build's files as text. It checks that `MODULE.bazel` registers `@c_toolchain`'s
     toolchain and no other C toolchain, that `.bazelrc` adds none and turns rules_cc's detection
     off, that the text of `bazel/xtask.bzl`, comment lines included, holds
     `_LINUX_CC = "@c_toolchain//:bin/gcc"` and `["--cc", "$(rootpath {})".format(_LINUX_CC)]`,
     and that no line there but a comment line holds `$(CC)`. Review holds that the option's
     `_LINUX_CC` is that binding, the `by_host` arm the option sits in, and how `xtask_test`
     forwards `cc` to it.
   - Consequences, "Until `hermetic-c-toolchain` merges, `task_passes` reads the host's gcc,
     binutils and C library files, as every Rust link action of the build already does." now
     reads: on Linux, `task_passes` and every Rust link action of the build use the pinned
     gcc, binutils and C library files; their programs load the host's glibc, and their
     wrapper, `bazel/c_tool.sh`, runs the base's `env`, `bash` and `realpath`
     (`bazel/README.md`, Known limits).
4. **ADR-20261207-0215, Consequences:** the known gap "the build's C toolchain, which
   `task_passes` gets as `cc`, is the host's until the task `hermetic-c-toolchain` pins gcc" is
   closed on Linux and leaves the list. The gaps on macOS's clang (#617) and on the host's
   glibc stay.

## Enforcement

None new: this ADR changes no rule. `cc_comes_from_the_pinned_c_toolchain` in
`xtask/tests/bazel_hermetic.rs` holds some of the facts it states, from the files' text: the
registration, `.bazelrc`'s detection switch, and two literals in the text of
`bazel/xtask.bzl`, `_LINUX_CC = "@c_toolchain//:bin/gcc"` and the `--cc` option over
`_LINUX_CC`, with no `$(CC)` outside its comment lines. Review holds the rest, among them
that the option's `_LINUX_CC` is that binding, the `by_host` arm the option sits in, how
`xtask_test` forwards `cc` to it, and `xtask/BUILD.bazel`'s `LINKING = ["task_passes"]`,
which gives `task_passes` `cc = True`.

## Consequences

- An agent or reviewer who reads ADR-20261204-1907, ADR-20261206-1406 or ADR-20261207-0215
  through `cargo xtask adr index` sees this amendment beside them, and no longer reads mold or
  the host's gcc as inputs of the Linux build.
- Nothing in the build, the checks or the caches changes.

## Alternatives considered

- **Editing the three ADRs in place.** Rejected: an ADR on `main` is not edited beyond a
  `Superseded by` line, links and a mechanical change applied to every ADR
  (ADR-20261129-1613).
- **Leaving them stale.** Rejected: agents and the reviewer read the policy ADRs as the state
  of the build, and would treat mold and the host's toolchain as inputs to keep.

## Evidence

- #673 (dcbdc7e7): `MODULE.bazel` (`deb_c_toolchain`, `register_toolchains("//bazel:c_toolchain")`),
  `.bazelrc` (`BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN`), `bazel/bazel.sh` (no mold), `bazel/xtask.bzl`
  (`_LINUX_CC = "@c_toolchain//:bin/gcc"`, `_MACOS_CC`).
- `bazel/debs.bzl`: `deb_c_toolchain` runs no program and reads no environment variable; it
  fetches with `download_and_extract` and `extract`, and writes files and links.
- #672, which found the stale text.
