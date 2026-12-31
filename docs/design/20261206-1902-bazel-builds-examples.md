# ADR-20261206-1902: Bazel builds examples

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-20261204-1031 (Enforcement, point 1: the layouts on which `cargo_package`
  fails, as ADR-20261205-1758 amended it)
- Summary: `cargo_package` builds each `examples/<name>.rs` as the binary `<name>_example`,
  with the library and the dev-dependencies, as cargo does; it still fails on
  `examples/<dir>/main.rs` and every other layout it does not model.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the alternative of an edit in place, which
  ADR-20261222-1352 has since allowed
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, `bazel/cargo_package.bzl` has
  no code owner (ADR-20261222-1353)
- Changed: 2026-12-31, #1338, ruled by the maintainer: Consequences, a test reads the solver's
  configurations under `examples/`

## Context

ADR-20261204-1031 has `cargo_package` fail on every file under `examples/`, because the macro
did not model examples: a target that cargo builds and Bazel does not would go unbuilt and
unlinted by the Bazel gate. ADR-0041, point 2, makes a problem crate a binary, and the M0 plan
(`docs/exec-plans/active/m0-advection/plan.md`, task `m0-cli`) asks for an example problem
binary at `crates/solver/examples/advection.rs`, the one that problem authors copy. With the
guard as it was, that file fails the Bazel build.

## Decision

1. **`cargo_package` builds `examples/<name>.rs`** when a package has one, as cargo finds it:
   a `rust_binary` named `<name>_example`, whose crate name writes `-` as `_`, with the
   package's library, its dependencies and its dev-dependencies, as cargo gives an example.
   It is built and linted by `//...` like every other target, and not run. A package's
   `BUILD.bazel` is unchanged: the macro finds the file, and takes no new argument.
2. **A layout the macro does not model still fails the build.** Cargo also builds
   `examples/<dir>/main.rs` as an example; the macro does not model it, so it fails, as
   `src/bin/`, `benches/` and `tests/<dir>/main.rs` do. ADR-20261204-1031's Decision, point 1,
   holds.

ADR-20261204-1031, Enforcement, point 1, as ADR-20261205-1758 amended it: read
"`cargo_package` fails on `src/bin/`, `benches/`, `examples/` and `tests/<dir>/main.rs`, and
builds `build.rs`" as "`cargo_package` fails on `src/bin/`, `benches/`,
`examples/<dir>/main.rs` and `tests/<dir>/main.rs`, and builds `build.rs` (ADR-20261205-1758)
and `examples/<name>.rs` (ADR-20261206-1902)".

## Enforcement

- Points 1 and 2: `bazel/cargo_package.bzl`, which has no code owner: the reviewer app reviews a
  change to it (ADR-20261222-1353). Its `UNMODELLED` list holds `examples/*/main.rs` in place of
  `examples/**`, and `example_names` finds the examples that it builds.
- tidy's `build-file-form` is unchanged: a package's `BUILD.bazel` is still one `cargo_package`
  call with the same arguments, so it gains no way to switch a test off.
- tidy's `cargo-target-table` is unchanged: an `[[example]]` table, which the macro does not
  read, is still refused.

## Consequences

- An example under `examples/<name>.rs` is compiled, and linted by clippy, rustfmt and dylint,
  under both builds. Neither build runs it; what it does is tested, if at all, by the
  package's tests.
- The guard is no narrower in what it protects: every example cargo builds is either built by
  Bazel or fails the build.
- Known gap: a file under `examples/` that is neither `<name>.rs` nor `<dir>/main.rs`, such as
  a configuration, is not a target under either build, and is checked only if a test reads it.
  `crates/solver/tests/example_configurations.rs` runs the solver's configurations, each by its
  name, so a new one is unchecked until a test names it.

## Alternatives considered

- **No example binary.** The plan's problem binary would then exist only as a test, and
  ADR-0041's "a problem crate is a binary" would have no runnable instance in the repository.
- **The example as `src/bin/advection.rs`.** It would be a binary of the `solver` package
  itself, which `cargo install` installs, not an example of a problem crate; and `src/bin/` is
  unmodelled too.
- **Edit ADR-20261204-1031 in place.** ADR-20261129-1613 forbade it until ADR-20261222-1352.

## Evidence

- On the m0-cli branch, `bazelisk build //crates/solver:advection_example
  //crates/solver:commands_test` built the example, and `bazelisk test
  //crates/solver:commands_test //crates/solver:solver_unit_test` passed.
- The same branch's `ci` passed with the example. Its `gate (bazel)` job runs
  `bazel/check-full.sh` (`bazel test //... --config=check`, `bazel build --config=dylint` on
  `//...`, and more), so the example is built and linted there.
