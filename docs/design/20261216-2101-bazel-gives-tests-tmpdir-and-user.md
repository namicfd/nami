# ADR-20261216-2101: On Linux, Bazel gives every test `TMPDIR` and `USER`; crate tests keep them

- Date: 2026-12-16
- Deciders: maintainer
- Amends: ADR-20261207-0215 (Summary, "inherits no host variable"; point 1, "No test inherits a
  variable from the host"; as ADR-20261212-1616 point 4 and ADR-20261215-1107 point 1 left
  them; Consequences, the known gaps); ADR-20261204-1907 (point 6, the bullet on actions, as
  ADR-20261212-1616 point 2 and ADR-20261215-1107 point 1 left it)
- Summary: Facts only, no rule changes: on Linux, where this was checked, Bazel sets `TMPDIR` in
  every test's environment to the client's, and `USER` to the name of the account that runs the
  test, outside the test's key; `bazel/crate_test.sh` passes both on to the unit and
  integration tests of every package but xtask, so those two reach a test from the host without
  a flag. macOS was not checked.

## Context

ADR-20261207-0215, point 1, says that no test inherits a variable from the host, and its
Summary that a test "inherits no host variable". ADR-20261212-1616, point 4, qualified both
with "except through the machine's flags". Its point 2 replaced the sentence that
ADR-20261207-0215 point 4 had given ADR-20261204-1907 point 6's bullet on actions, "no test
inherits a variable", with "So no test inherits a variable except through the machine's flags."
ADR-20261215-1107 kept those words.

`bazel/crate_test.sh` replaces the `PATH` of a crate's test and keeps "the rest of the
environment that Bazel gives it, which holds nothing of the host's but USER" (its lines 7 to 9).
The CI review of #865 found that the ADRs leave that `USER` out, and #867 records it. Checking
the comment against Bazel on Linux for this ADR found two variables, not one:

- `TMPDIR` is a variable of the host's environment: Bazel passes the client's through to every
  test.
- `USER` is not passed through: Bazel's test runner sets it to the name of the account that runs
  the test, whatever the client's `USER` is. Its value is the host's, but it is no variable of
  the host's environment.

No rule, flag or script of the checkout passes either through, or sets either for a crate's
test, so the guard of ADR-20261207-0215 has nothing to read. The texts are incomplete, not
looser: no rule rests on them. An ADR on `main` is not edited (ADR-20261129-1613, point 3), so
this one amends them.

## Decision

This ADR changes no rule.

1. **Bazel sets `TMPDIR` and `USER` in every test's environment.** This point was checked on
   Linux only, under the processwrapper sandbox (Evidence).
   - `TMPDIR`: Bazel sets it, for each test that it runs on the machine, to the `TMPDIR` of the
     environment that the `bazel` command runs in, and to `/tmp` when that is empty or unset.
     On the Linux job `gate (bazel)`, whose `env -i` passes no `TMPDIR` (ADR-20261204-1907,
     point 6), it is `/tmp`.
   - `USER`: Bazel's test runner, its `tools/test/test-setup.sh`, sets it to the output of
     `whoami` when it is empty, "unless passed by Bazel via --test_env". Bazel passes no `USER`
     of the client's, and no rule's `env` or flag of the checkout sets one, so it is the name of
     the account that runs the test, also under that job's `env -i`.
   - macOS was not checked. Its Bazel jobs, `post-merge.yml`'s `gate (macOS arm64)` and
     `taskui.yml`'s `taskui (macos)`, run Bazel without `env -i`, and Bazel's environment
     provider there is `XcodeLocalEnvProvider`, not the one the probe ran through. This ADR
     records no value of `TMPDIR` or `USER` for those jobs.

   Neither is in a test's key: the environment of the test action, which Bazel's execution log
   records, holds neither. Bazel adds `TMPDIR` when it starts the test, and the runner adds
   `USER`. Nothing else of the host's is in that environment: the rest is Bazel's own values,
   such as the `TEST_*` variables, `HOME` set to `TEST_TMPDIR`, `TZ=UTC` and a fixed `PATH`,
   and the rule's `env`. Which tests keep the two:
   - the unit and integration tests of every package but xtask: `bazel/crate_test.sh` replaces
     `PATH` and keeps the rest. Several of them create their files below `TMPDIR`, through
     `env::temp_dir()`, and one sizes a path by it (#929). No code of the workspace reads
     `USER`;
   - not a doc example: rules_rust 0.75.0's runner starts rustdoc's process wrapper with
     `env -`, passing Bazel's `TEST_*` and `RUNFILES_*` variables, `TMPDIR`, `TMP` and `TEMP`
     set to `TEST_TMPDIR`, and fixed values of its own
     (`rust/private/rustdoc/rustdoc_test_writer.rs`). So a doc example gets Bazel's
     `TEST_TMPDIR` as its `TMPDIR`, not the client's;
   - not xtask's tests, the checkout tests or cargo deny: `bazel/xtask_test.sh`,
     `bazel/checkout_test.sh` and `bazel/deny/deny_test.sh` start them with `env -i` and the
     environment of `bazel/hermetic.sh`, which holds no `USER`, and either a `TMPDIR` below the
     test's own scratch directory or none.
2. **ADR-20261207-0215, the Summary's "inherits no host variable" and point 1's "No test
   inherits a variable from the host",** which ADR-20261212-1616 point 4 and
   ADR-20261215-1107 point 1 left holding except through the machine's flags, now hold except
   through the machine's flags and except `TMPDIR` and `USER`, which Bazel itself sets in a
   test's environment from the host, as point 1 found on Linux, and which `bazel/crate_test.sh`
   passes on to the unit and integration tests of every package but xtask. The rest of point 1
   stands: no rule sets `env_inherit`, and no flag in the files it names passes a variable
   through or names `PATH` or `HOME`.
3. **ADR-20261204-1907, point 6, the bullet on actions,** as ADR-20261212-1616 point 2 and
   ADR-20261215-1107 point 1 left it: its sentence "So no test inherits a variable except
   through the machine's flags." now reads: So no test inherits a variable except through the
   machine's flags, and except `TMPDIR` and `USER`, which Bazel itself sets in a test's
   environment, on Linux `TMPDIR` to the client's or `/tmp` and `USER` to the name of the
   account that runs the test, and which `bazel/crate_test.sh` passes on to the unit and
   integration tests of every package but xtask (ADR-20261216-2101, point 1). Neither is in a
   test's key, so a result cached under one value serves a run under another; under the job's
   `env -i`, which the builder shares, `TMPDIR` is `/tmp`. The rest of the bullet stands.
4. **ADR-20261207-0215, Consequences, the known gaps,** gain one: the unit and integration
   tests of every package but xtask keep the `TMPDIR` that Bazel gives them, on Linux the
   client's, create their files below it, and one, `a_path_of_384_bytes_is_rejected` in
   `crates/solver/src/output.rs`, sizes a path by it, a value that no key holds.
   `no_test_reads_the_host_environment` does not see it: no file of the checkout passes it
   (#929).

This ADR changes nothing else in ADR-20261204-1907's point 6 or in ADR-20261207-0215.

## Enforcement

None new: this ADR changes no rule. `no_test_reads_the_host_environment` reads the checkout's
text, in which nothing passes either variable through or sets either for a crate's test; review
holds these texts against `bazel/crate_test.sh`, the
other wrappers and the Bazel of `.bazelversion`.

## Consequences

- An agent or reviewer who reads ADR-20261207-0215 or ADR-20261204-1907 through
  `cargo xtask adr index` sees this amendment beside them and finds `TMPDIR` and `USER` named as
  the two variables that reach a test from the host without a flag.
- Nothing in the build, the checks or the caches changes.

## Alternatives considered

- **Editing the ADRs in place.** Rejected: an ADR on `main` is not edited beyond a
  `Superseded by` line, links and a mechanical change applied to every ADR
  (ADR-20261129-1613, point 3).
- **Recording only `USER`, as #867 proposed.** Rejected: `TMPDIR` reaches the same tests the
  same way, and it is the one of the two that the tests read.
- **Holding `TMPDIR` and `USER` out of the crates' tests in `bazel/crate_test.sh`.** Not decided
  here: it changes a wrapper, and so the tests' environment. #929 proposes it for `TMPDIR`;
  whether to hold `USER` out too is the code owner's call.

## Evidence

- `bazel/crate_test.sh` on `main` (b1573470), lines 7 to 9, and its `PATH="$path" exec`, which
  changes nothing else of the environment.
- Bazel 9.3.3, the version of `.bazelversion`: its embedded `tools/test/test-setup.sh`, lines 70
  to 73 (`if [[ -z "$USER" ]]; then export USER=$(whoami)`); and, in its server jar,
  `PosixLocalEnvProvider`, which holds the client's environment and the strings `TMPDIR` and
  `/tmp`, and which `LinuxSandboxedSpawnRunner` and `ProcessWrapperSandboxedSpawnRunner` use.
  `LocalEnvProvider.forCurrentOs` chooses among it, `XcodeLocalEnvProvider` and
  `WindowsLocalEnvProvider`.
- A throwaway `sh_test`, run on a Linux host under the processwrapper sandbox, never committed,
  and run on no macOS host. It was the target `env_test` of a package of its own,
  `sh_test(name = "env_test", srcs = ["env_test.sh"])` with `sh_test` loaded from
  `@rules_shell//shell:sh_test.bzl`, and `env_test.sh` was:

  ```sh
  #!/bin/sh
  echo "USER is set: ${USER+yes} value=[${USER-}]"
  echo "LOGNAME=[${LOGNAME-unset}] HOME=[${HOME-unset}]"
  /usr/bin/env | /usr/bin/sort
  ```

  Each run was `bazel/bazel.sh test //<package>:env_test --test_output=all
  --nocache_test_results`, and the `USER=bogus867` run and the first probe run added
  `--execution_log_json_file=<file>`. It saw `USER` as the account's name with the client's
  `USER=bogus867`, and under a CI-like `env -i` with only `PATH`, `HOME`, `LANG` and
  `NAMI_BAZEL_JOBS`, after a restart of the server. With the client's `TMPDIR` set to a probe
  directory it saw that directory, also after a restart, and with `TMPDIR` unset, `/tmp`.
  Bazel's execution logs (`--execution_log_json_file`) of the `USER=bogus867` run and of the
  first probe run list the test action's environment without `USER` or `TMPDIR`, and hold
  neither `bogus867` nor the probe directory.
- `env::temp_dir()` in `crates/solver/tests/faults.rs`, `restart.rs` and `commands.rs`,
  `crates/solver/src/output.rs`, `task-model/src/plan.rs`, `task-model/tests/claims_git.rs` and
  `xtask/agent-token/tests/agent_token.rs`; no `"USER"` in `crates/`, `apps/`, `task-model/` or
  `xtask/agent-token/`.
- rules_rust 0.75.0's `rust/private/rustdoc/rustdoc_test_writer.rs`, whose runner adds
  `TMPDIR`, `TMP` and `TEMP` set to `TEST_TMPDIR` to the `TEST_*` and `RUNFILES_*` variables
  before its `exec env -`.
- `bazel/hermetic.sh`'s `hermetic_tools_env`, `hermetic_base_env` and
  `hermetic_test_variables`, and the `env -i` of `bazel/xtask_test.sh`,
  `bazel/checkout_test.sh` and `bazel/deny/deny_test.sh`.
- #865's CI review and #867, which found the gap for `USER`; #929, which records the one for
  `TMPDIR`.
