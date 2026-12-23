# ADR-20261205-1627: A package's build file may list its workspace dev-dependencies

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (point 4: the arguments of a package's `cargo_package` call)
- Summary: A package's `BUILD.bazel` may also pass `workspace_dev_deps`, the labels of the
  workspace packages that its Cargo.toml lists under `[dev-dependencies]`; `cargo_package`
  gives them to the unit tests, the doctests and the integration tests only.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the alternative of an edit in place, which
  ADR-20261222-1352 has since allowed
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, `bazel/cargo_package.bzl` has
  no code owner (ADR-20261222-1353)

## Context

ADR-20261204-1031, point 4, holds a package's `BUILD.bazel` to one `cargo_package` call with
`name`, and optionally `workspace_deps`, `data` and `test_data`. `cargo_package` takes the
crates.io and git dependencies from Cargo.toml through crate_universe, and `workspace_deps`
lists the path dependencies on other workspace packages by hand. A path dev-dependency had no
argument: crate_universe's dev-dependencies hold only crates.io and git crates.

M0's scaffold gives `solver` the dev-dependencies `alloc-guard` and `reference`. The first
`solver` test that uses one compiles under cargo and fails under Bazel, with the crate
unresolved (#490). It blocks the M0 tasks whose `solver` tests use one, such as
m0-diagnostics (`alloc-guard`) and m0-wire-references (`reference`).

## Decision

1. **`cargo_package` takes `workspace_dev_deps`:** labels of the workspace packages that the
   package's Cargo.toml lists under `[dev-dependencies]`. They go to the `deps` of the unit
   tests, the doctests and the integration tests, never to the library or the binary, as cargo
   builds them.
2. **ADR-20261204-1031, point 4:** read "`name`, and optionally `workspace_deps`, `data` and
   `test_data`" as "`name`, and optionally `workspace_deps`, `workspace_dev_deps`, `data` and
   `test_data`". The rest of point 4 holds: the new argument is a list of strings, like
   `workspace_deps`, and it is not one of the arguments that switch a test off (`run_tests`,
   `test_env`, `test_tags`). Its labels are checked no more than `workspace_deps`' are: tidy
   does not read what a label points to.

## Enforcement

- Point 1: `bazel/cargo_package.bzl`, which has no code owner: the reviewer app reviews a change
  to it (ADR-20261222-1353). A dev-dependency that is missing from `workspace_dev_deps` fails the
  compile of a test that uses it under Bazel, as a missing `workspace_deps` entry fails the
  library's once the library uses it.
- Point 2: tidy's `build-file-form` (`BUILD_ARGUMENTS` in `xtask/src/tidy/manifest.rs`) accepts
  the argument as a list of strings, and still refuses `run_tests`, `test_env`, `test_tags` and
  every other argument; its unit test `plain_build_files_pass` passes a file with it.

## Consequences

- A package's tests under Bazel can see the same workspace crates as under cargo; until now
  they could not see its workspace dev-dependencies.
- Known gap: nothing compares `workspace_dev_deps` with Cargo.toml, as nothing does for
  `workspace_deps`. A missing label fails the compile of the first target that uses the
  crate, and goes unseen until then; an extra one goes unseen, so a test could use a crate
  under Bazel that cargo does not give it. Issue #533 proposes a tidy check.

## Alternatives considered

- **Put the dev-dependencies in `workspace_deps`.** The library and the binary would depend
  on test-only crates, such as `reference`, which cargo never gives them.
- **Derive the workspace dependencies from Cargo.toml.** crate_universe's `all_crate_deps`
  leaves path dependencies out, and a macro cannot read a file; it would take a repository
  rule, more machinery than one argument.
- **Edit ADR-20261204-1031 in place.** ADR-20261129-1613 forbade it until ADR-20261222-1352.

## Evidence

- Issue #490, filed by `nami-agent[bot]`.
- A throwaway integration test in `crates/solver/tests/` that uses `alloc_guard` and
  `reference`: without the change, `bazel test` failed with `unresolved import reference` and
  `cannot find module or crate alloc_guard`; with it, the test compiled and passed.
