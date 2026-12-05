# ADR-20261205-1627: A package's build file may list its workspace dev-dependencies

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (point 4: the arguments of a package's `cargo_package` call)
- Summary: A package's `BUILD.bazel` may also pass `workspace_dev_deps`, the labels of the
  workspace packages that its Cargo.toml lists under `[dev-dependencies]`; `cargo_package`
  gives them to the unit tests, the doctests and the integration tests only.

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
   `workspace_deps`, and it cannot switch a test off.

## Enforcement

- Point 1: `bazel/cargo_package.bzl`, protected by `.github/CODEOWNERS`. A dev-dependency that
  is missing from `workspace_dev_deps` fails the test's compile under Bazel, as a missing
  `workspace_deps` entry fails the library's.
- Point 2: tidy's `build-file-form` (`BUILD_ARGUMENTS` in `xtask/src/tidy/manifest.rs`) accepts
  the argument as a list of strings, and still refuses `run_tests`, `test_env`, `test_tags` and
  every other argument; its unit test `plain_build_files_pass` passes a file with it.

## Consequences

- A package's tests under Bazel see the same workspace crates as under cargo.
- A label in `workspace_dev_deps` that Cargo.toml does not list compiles under Bazel and fails
  under cargo only if a test uses it. Nothing compares the two lists, as nothing does for
  `workspace_deps`: a missing entry fails the compile, an extra one goes unseen.

## Alternatives considered

- **Put the dev-dependencies in `workspace_deps`.** The library and the binary would depend
  on test-only crates, such as `reference`, which cargo never gives them.
- **Derive the workspace dependencies from Cargo.toml.** crate_universe's `all_crate_deps`
  leaves path dependencies out, and a macro cannot read a file; it would take a repository
  rule, more machinery than one argument.
- **Edit ADR-20261204-1031 in place.** ADR-20261129-1613 forbids it.

## Evidence

- Issue #490, filed by `nami-agent[bot]`.
- A throwaway integration test in `crates/solver/tests/` that uses `alloc_guard` and
  `reference`: without the change, `bazel test` failed with `unresolved import reference` and
  `cannot find module or crate alloc_guard`; with it, the test compiled and passed.
