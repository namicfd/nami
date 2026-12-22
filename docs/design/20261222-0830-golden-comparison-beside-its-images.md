# ADR-20261222-0830: Golden comparison beside its images

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261217-0002 (point 5, where an app keeps the code that compares its stored
  expectations, and its Enforcement)
- Summary: An app's stored expectations stay in `apps/<name>/tests/golden/`; the code that
  compares them, tolerance included, is the integration test `apps/<name>/tests/golden.rs`
  beside that directory. `.github/CODEOWNERS` has a line for the directory and one for the
  file, so both are code-owned.

## Context

ADR-20261217-0002, point 5, puts an app's stored expectations, such as golden images and
snapshots of scenes and SVG, and the code that compares them, tolerance included, in
`apps/<name>/tests/golden/`. Cargo makes a test target of a directory under `tests/` only
from its `tests/<dir>/main.rs`, and Bazel's `cargo_package` macro refuses that layout
(`UNMODELLED` in `bazel/cargo_package.bzl`; ADR-20261204-1031, Enforcement, point 1, kept by
ADR-20261206-1902). A module under `tests/golden/` that another test includes would not build
under Bazel either: the macro compiles each integration test from its one file
`tests/<name>.rs`. So the comparison cannot live in that directory without a change to the
macro.

The plan `viewer` (`docs/exec-plans/active/viewer/plan.md`, `viewer-scaffold`) weighed two
routes: amend ADR-20261204-1031 so that the macro models `tests/<dir>/main.rs`, which changes
the macro, its test and `bazel/README.md`; or keep the comparison in a plain integration test
next to the directory, which Bazel already builds.

## Decision

1. **The comparison sits beside its expectations.** An app keeps the files its tests compare
   with in `apps/<name>/tests/golden/`, as ADR-20261217-0002, point 5, says, and the code that
   compares them, its tolerance constants included, in the one integration test
   `apps/<name>/tests/golden.rs`. No other file holds a golden comparison or its tolerance.
2. **Both are code-owned.** `.github/CODEOWNERS` has a line for `apps/<name>/tests/golden/`
   and a line for `apps/<name>/tests/golden.rs`, for each app that stores expectations.
   Nothing that point 5 put under the code owner becomes less owned.
3. **The rest of point 5 stands.** Expectations written in a test's code stay under ADR-0033,
   point 7. A later app that stores expectations adds both lines in the PR that creates it.
   taskui, whose directory line exists and which stores no golden yet, gets its
   `tests/golden.rs` line now, so that its comparison, when it comes, is owned too.

## Enforcement

- Points 1 to 3: `viewer-scaffold` adds `/apps/taskui/tests/golden.rs`,
  `/apps/viewer/tests/golden/`, `/apps/viewer/tests/golden.rs`,
  `/apps/viewer-core/tests/golden/` and `/apps/viewer-core/tests/golden.rs`, each for
  `@cxkoda`, to `.github/CODEOWNERS`, which is
  itself code-owned. `real_codeowners_protects_the_documented_paths`
  (`xtask/src/pull_request.rs`) checks a file in each, so that a lost line fails a test.
- Point 1's "no other file": review. A tolerance placed in another test file is not owned; the
  code owner's review of the task that adds the first golden checks where it goes.
- Point 3: the code owner's review of a new app's `Cargo.toml`, as for ADR-20261217-0002,
  point 5.
- The images reach the test under Bazel through `cargo_package`'s `data`, one line per image in
  the package's `BUILD.bazel`, the form tidy's `build-file-form` allows. The macro and its ADRs
  are unchanged.

## Consequences

- The Bazel macro, its test and `bazel/README.md`'s account of the layouts stay as they are.
- Each app with goldens has two code-owned lines instead of one.
- The task that adds an image also adds its line to the package's `BUILD.bazel`, which is not
  code-owned; the image itself is.
- Known gap: a comparison or tolerance written in another file under `tests/` is not caught by a
  check, only by review (Enforcement, point 1).

## Alternatives considered

- **The macro models `tests/<dir>/main.rs`.** Rejected: it amends ADR-20261204-1031 and changes
  `cargo_package`, its test and `bazel/README.md`, to move one file into a directory.
- **The comparison anywhere under `tests/`, with `tests/` code-owned.** Rejected: every
  integration test of the app would wait for the code owner.

## Evidence

- `UNMODELLED` in `bazel/cargo_package.bzl` lists `tests/*/main.rs`, and `cargo_package` fails
  on a package that has one.
- The plan `viewer`, task `viewer-scaffold` (`docs/exec-plans/active/viewer/plan.md`).
