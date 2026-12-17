# ADR-20261217-0423: `bazel/crate_test.sh` gives crate tests a fresh `TMPDIR`, not the client's

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261216-2101 (title; Summary; point 1, the bullet on the unit and integration tests;
  points 2, 3 and 4; Enforcement; Consequences, the first bullet)
- Summary: `bazel/crate_test.sh` sets `TMPDIR` to a fresh, empty directory below `TEST_TMPDIR`
  before it starts a package's unit, integration or doc test runner, so the client's `TMPDIR`,
  which Bazel sets outside the test's key, no longer reaches a test; `USER` still does. The
  directory is a plain one, not a symbolic link like the `TMPDIR` that xtask's tests get.

## Context

ADR-20261216-2101 found that Bazel, on Linux, sets `TMPDIR` in every test's environment to the
client's, or `/tmp`, outside the test's key, and that `bazel/crate_test.sh` passed it on to the
unit and integration tests of every package but xtask. Several of them create their files below
it through `env::temp_dir()`, and `a_path_of_384_bytes_is_rejected` in
`crates/solver/src/output.rs` sizes a path by it, so a cached result could rest on a value that
no key holds. #929 records the gap and proposes the fix; ADR-20261216-2101's Alternatives left it
open. An ADR on `main` is not edited (ADR-20261129-1613, point 3), so this one amends it.

## Decision

1. **`bazel/crate_test.sh` sets `TMPDIR`** to `$TEST_TMPDIR/tmp`, a directory it creates, fresh
   and empty, before it starts the test, in both of its `--path` modes. The client's `TMPDIR`
   does not reach a package's unit or integration test, or a doc test's runner, whose rustdoc
   gets `TEST_TMPDIR` from rules_rust's runner as before.
2. **ADR-20261216-2101 is amended to match.**
   - Its title now reads: On Linux, Bazel gives every test `TMPDIR` and `USER`; crate tests
     keep `USER`.
   - Its Summary now reads: Facts only, no rule changes: on Linux, where this was checked,
     Bazel sets `TMPDIR` in every test's environment to the client's, and `USER` to the name
     of the account that runs the test, outside the test's key; `bazel/crate_test.sh` replaces
     `TMPDIR` with a fresh directory below `TEST_TMPDIR` (ADR-20261217-0423) and passes `USER`
     on to the unit and integration tests of every package but xtask, so `USER` reaches a test
     from the host without a flag. macOS was not checked.
   - Its point 1, the bullet on the unit and integration tests of every package but xtask:
     `bazel/crate_test.sh` replaces `PATH` and `TMPDIR` and keeps the rest; no code of the
     workspace reads `USER`. Point 1's facts on what Bazel itself sets in the environment it
     gives a test, and so the wrapper, stand.
   - Its point 2: ADR-20261207-0215's Summary and point 1 now hold except through the
     machine's flags and except `USER`, which Bazel itself sets in a test's environment, as
     ADR-20261216-2101 point 1 found on Linux, and which `bazel/crate_test.sh` passes on to the
     unit and integration tests of every package but xtask. The rest of that point stands.
   - Its point 3: ADR-20261204-1907 point 6's sentence now reads: So no test inherits a
     variable except through the machine's flags, and except `USER`, which Bazel itself sets in
     a test's environment, on Linux to the name of the account that runs the test, and which
     `bazel/crate_test.sh` passes on to the unit and integration tests of every package but
     xtask (ADR-20261216-2101, point 1). It is not in a test's key, so a result cached under
     one value serves a run under another. The rest of the bullet stands.
   - Its point 4, the known gap of `TMPDIR` in ADR-20261207-0215's Consequences, is closed:
     the gap is removed.
   - Its Enforcement: `no_test_reads_the_host_environment` reads the checkout's text, in which
     nothing passes either variable through or sets `USER` for a crate's test;
     `bazel/crate_test.sh` sets `TMPDIR` for one, to a directory below `TEST_TMPDIR`
     (point 1 of this ADR). The rest of it stands.
   - Its Consequences, the first bullet: an agent or reviewer who reads ADR-20261207-0215 or
     ADR-20261204-1907 through `cargo xtask adr index` sees the amendments beside them and finds
     `USER` named as the one variable that reaches a test from the host without a flag.

Whether to hold `USER` out too stays open, as ADR-20261216-2101 left it.

## Enforcement

`crate_tests_get_a_fresh_tmpdir_below_test_tmpdir` in `xtask/tests/bazel_hermetic.rs` runs the
wrapper in both modes with a caller's `TMPDIR` set, and checks that the test sees
`$TEST_TMPDIR/tmp`, an empty directory, instead.

## Consequences

- A crate's test writes its temporary files below its own `TEST_TMPDIR`, which Bazel removes,
  and its result no longer depends on the client's `TMPDIR`.
- `a_path_of_384_bytes_is_rejected` sizes its path by `TEST_TMPDIR`'s length, which depends on
  the output base; its own assertion fails if that leaves no room for a name.
- Under cargo nothing changes: the wrapper runs only under Bazel.

## Alternatives considered

- **A symbolic link, as `hermetic_tools_env` gives xtask's tests.** Not taken: that link
  exists to make xtask's path comparisons fail on Linux as on macOS; the crates' tests have no
  such comparison, and a plain directory is the smaller change.
- **Leaving it and recording the gap only.** Rejected: ADR-20261216-2101 already recorded it,
  and the fix is a few lines.

## Evidence

- ADR-20261216-2101, point 1 and its Evidence, for what Bazel sets and which tests read
  `TMPDIR`.
- #929.
- `bazel/crate_test.sh` and `crate_tests_get_a_fresh_tmpdir_below_test_tmpdir`, which passes
  under `bazel test //xtask:bazel_hermetic`.
