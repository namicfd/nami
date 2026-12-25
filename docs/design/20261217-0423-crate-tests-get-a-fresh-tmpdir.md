# ADR-20261217-0423: `bazel/crate_test.sh` gives crate tests a fresh `TMPDIR`, not the client's

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261207-0215 (Summary and point 1: the one variable of the host that reaches a test
  without a flag, `USER`); ADR-20261204-1907 (point 6, the bullet on actions: the same)
- Summary: `bazel/crate_test.sh` sets `TMPDIR` to a symbolic link to a fresh, empty directory, both
  below `TEST_TMPDIR`, before it starts a package's unit, integration or doc test runner, so the
  client's `TMPDIR`, which Bazel sets outside the test's key, no longer reaches a test; `USER`
  still does. A doc test's `TEST_TMPDIR` is that link too. As with the link that xtask's tests get,
  a test that compares a path below `TMPDIR` with the same path resolved fails on Linux as on
  macOS.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Context and Evidence say what Bazel sets
  in a test's environment; new point 2, `USER`
- Changed: 2026-12-23, #1174, ruled by the maintainer: `TMPDIR` is a symbolic link, for a doc
  test's examples too (Summary, points 1 and 2, Enforcement, Consequences, Alternatives, Evidence)
- Changed: 2026-12-25, #1283, ruled by the maintainer: point 1, where a test that compares such
  paths would fail without the link (ADR-20261222-1807)

## Context

Bazel sets two variables in every test's environment that no rule, flag or script of the checkout
passes through. This was checked on Linux only, under the processwrapper sandbox (Evidence).

- `TMPDIR`: for each test that it runs on the machine, Bazel sets it to the `TMPDIR` of the
  environment that the `bazel` command runs in, and to `/tmp` when that is empty or unset.
- `USER`: Bazel's test runner, its `tools/test/test-setup.sh`, sets it to the output of `whoami`
  when it is empty. Bazel passes no `USER` of the client's, so it is the name of the account that
  runs the test, whatever the client's `USER` is.

Neither is in a test's key: Bazel adds `TMPDIR` when it starts the test, and the runner adds
`USER`. Nothing else of the host's is in that environment: the rest is Bazel's own values, such as
the `TEST_*` variables, `HOME` set to `TEST_TMPDIR`, `TZ=UTC` and a fixed `PATH`, and the rule's
`env`. On macOS, Bazel's environment provider is another one, and what it sets there was not
checked.

xtask's tests, the checkout tests and cargo deny get neither: their wrappers start them with `env
-i` and the environment of `bazel/hermetic.sh`. Nor does a doc example: rules_rust's runner gives
it `TEST_TMPDIR` as its `TMPDIR`. But `bazel/crate_test.sh` passed both on to the unit and
integration tests of every package but xtask. Several of them create their files below `TMPDIR`
through `env::temp_dir()`, and `a_path_of_384_bytes_is_rejected` in `crates/solver/src/output.rs`
sizes a path by it, so a cached result could rest on a value that no key holds (#929). No code of
the workspace reads `USER`.

## Decision

1. **`bazel/crate_test.sh` sets `TMPDIR`** to `$TEST_TMPDIR/tmp`, a symbolic link to
   `$TEST_TMPDIR/real-tmp`, a directory it creates, fresh and empty, before it starts the test,
   in both of its `--path` modes. The client's `TMPDIR` does not reach a package's unit or
   integration test, or a doc test's runner. That runner, rules_rust's, gives rustdoc
   `TEST_TMPDIR` as the examples' `TMPDIR`, so for a doc test the script sets `TEST_TMPDIR` to
   the same link.

   It is a link because on macOS `TMPDIR` lies below `/var`, a link to `/private/var`: a test
   that compares a path below `TMPDIR` with the same path resolved, such as a shell's `$PWD`,
   would fail there only. For `crates/` that is after the merge. For `apps/` it is before the
   merge only in the `gpui apps` jobs (`gpui-apps.yml`), which are not required. For the tools
   it is in no CI job, as no macOS job runs their tests (ADR-20261222-1807). With the link it
   fails on every platform.
   `hermetic_tools_env` gives xtask's tests such a link for the same reason.
2. **`USER` still reaches those tests.** `bazel/crate_test.sh` replaces `PATH` and `TMPDIR`, and
   for a doc test `TEST_TMPDIR` too (point 1), and keeps the rest. Whether to hold `USER` out too
   stays open.

## Enforcement

`crate_tests_get_a_fresh_tmpdir_below_test_tmpdir` in `xtask/tests/bazel_hermetic.rs` runs the
wrapper in both modes with a caller's `TMPDIR` set, and checks that the test sees
`$TEST_TMPDIR/tmp`, a link to the empty directory `$TEST_TMPDIR/real-tmp`, instead, and that a
doc test's `TEST_TMPDIR` is that link.

## Consequences

- A crate's test writes its temporary files below its own `TEST_TMPDIR`, which Bazel removes,
  and its result no longer depends on the client's `TMPDIR`.
- `a_path_of_384_bytes_is_rejected` sizes its path by `TEST_TMPDIR`'s length, which depends on
  the output base; its own assertion fails if that leaves no room for a name.
- Under cargo nothing changes: the wrapper runs only under Bazel. cargo-gamma, Miri and a
  `cargo test` by hand get the `TMPDIR` of whoever runs them.

## Alternatives considered

- **A plain directory.** This was the first choice, as the smaller change, while the cargo gate
  ran the crates' tests with a link of its own. That gate is gone (ADR-20261222-2121), so with a
  plain directory no check before the merge would catch such a comparison in a crate's test.
- **Leaving it and recording the gap only.** Rejected: the fix is a few lines.

## Evidence

- What Bazel sets, at Bazel 9.3.3: its embedded `tools/test/test-setup.sh`, lines 70 to 73, for
  `USER`; and `PosixLocalEnvProvider` in its server jar, which `LinuxSandboxedSpawnRunner` and
  `ProcessWrapperSandboxedSpawnRunner` use, for `TMPDIR`. A throwaway `sh_test` that printed its
  environment, on a Linux host, saw `USER` as the account's name with the client's `USER=bogus867`
  and under a CI-like `env -i`, and the client's `TMPDIR`, or `/tmp` without one. Bazel's
  execution logs of two of the runs list the action's environment without either.
- #867, which found the gap for `USER`, and #929, which records the one for `TMPDIR`.
- `bazel/crate_test.sh` and `crate_tests_get_a_fresh_tmpdir_below_test_tmpdir`, which passes
  under `bazel test //xtask:bazel_hermetic`.
- What a doc test's runner gives rustdoc: `write_test_runner_unix` in rules_rust 0.75.0's
  `rust/private/rustdoc/rustdoc_test_writer.rs`.
