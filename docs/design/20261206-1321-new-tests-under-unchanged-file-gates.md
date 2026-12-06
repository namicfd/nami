# ADR-20261206-1321: New tests under unchanged file gates

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-20261202-1021 (point 4) and ADR-20261205-1811 (point 3)
- Summary: For `cargo xtask test-integrity`, a new test needs no `changes-tests` label for its
  file's own gate, such as `#![cfg(unix)]`, when the base has that gate unchanged and the file
  is in a Cargo `tests/` directory (the `tests/` beside a package's `Cargo.toml`) or held a test
  on the base. A file gate that is added or changed, or that stands in a new file, still needs
  the label.

## Context

A test new in a PR takes on the gates of the modules around it, its file's included
(ADR-20261205-1811, point 3). So every test added to a file that starts with `#![cfg(unix)]` or
`#![cfg(target_os = "linux")]` waits for a code owner's label, though the gate skips nothing
that ran before.

## Decision

The maintainer decided, as relayed by his proxy on 2026-12-06: "new tests are exempt when
they're added to a file whose file-level gate (e.g. `#![cfg(unix)]`) already exists unchanged on
main. A newly added or changed file gate still needs the label."

The code owner confirmed on PR #584, at 2026-12-06T13:50:24Z: "I confirm the file-gate exemption: a new
test added to a file whose file-level gate already exists unchanged on main needs no
`changes-tests` label. That includes both of this PR's details: (a) a crate source file with no
test code on main still needs the label for its first test, and (b) removing a file's only gate
is not a finding (ADR-20261202-1021 point 4)."

Point 1 below narrows (a) further: a crate source that held no test on main needs the label for
its first test even where the check counts it as test code, such as a file that
`#[cfg(test)] mod x;` reaches (Consequences). The code owner confirmed that narrowing on
PR #584, at 2026-12-06T16:14:47Z: "I confirm the narrower rule. Under an unchanged file gate, a
new test is exempt only in Cargo's tests/ directory or in a file that already had a test on
main. So the first test in a `#[cfg(test)] mod x;` file with no test on main needs
`changes-tests` too. This is stricter than my earlier confirmation, and I accept that."

1. **A new test may stand under an unchanged file gate.** A gate of a new test's own file, from
   the file's inner attributes, needs no label when the base has it at the same place (the same
   file, with the same inner attributes' predicates) and the file is in a Cargo `tests/`
   directory or held a test on the base. A Cargo `tests/` directory is the `tests/` in the
   directory that holds a package's `Cargo.toml` on the base, one with a `[package]` table, for
   the package nearest above the file.
2. **Every other gate still counts.** A file gate that is added, changed, or left alone when
   another one of the file's gates is removed, a new file with a gate, and the gates of the
   modules inside the file or of the module declarations above it still need the label on a
   new test. An existing test moved into a gated file is a removed test, which needs the label.

## Enforcement

`xtask/src/test_integrity/model.rs` leaves a test's own file gates out of the gates around it,
which `new_test` in `compare.rs` reports for a new test. `compare` reports every gate of test
code that the base lacks at the same place, a file gate included; a file's place has a name no
module can have, so an inline `mod file` cannot stand in for it. `untested_file_gates` in
`compare.rs` reports the file gates that the base holds for a new test in a file outside a
Cargo `tests/` directory (`in_cargo_tests`, over the base's manifests with `[package]`, which
`packages` keeps) that held no test on the base. The tests
`xtask::test_integrity::tests::new_tests_under_an_unchanged_file_gate`,
`new_tests_under_other_file_gates_need_the_label` and
`first_tests_outside_cargo_tests_need_the_label` pin the exempt cases and each case that still
needs the label.

## Consequences

- A test added to a gated file in a Cargo `tests/` directory, such as `crates/a/tests/x.rs`,
  needs no label, its first one included. A file below another directory named `tests`, such
  as `crates/a/src/tests/x.rs`, `crates/a/benches/tests/x.rs`, `tests/src/lib.rs` of a
  package named `tests`, `tests/x.rs` below a root manifest with only `[workspace]`, or a
  `tests/` with no package manifest above it on the base, is not in one: the check counts it
  as test code, but its first test still needs the label.
- Known limit: the check does not read whether Cargo builds a Cargo `tests/` file as a test
  target. A manifest with `autotests = false` and no `[[test]]` for it leaves the file unbuilt,
  and a new test there still needs no label; the code owner reviews every manifest change
  (ADR-20261202-1021, point 8).
- A crate source that held no test on the base still needs the label for its first test,
  whether or not a module declaration in test code reaches it, such as `#[cfg(test)] mod x;`.
  The check counts every file that such a declaration may reach as test code, by both of
  Cargo's forms, since it cannot tell a crate root from another file: `#[cfg(test)] mod bar;`
  in `src/foo.rs` reaches `src/bar.rs` as well as `src/foo/bar.rs`. So a gate there vouches for
  test code only where a test stood on the base.
- Removing a file's only gate leaves no gate over the new test; a removed gate is no finding,
  as before (ADR-20261202-1021, point 4).

## Alternatives considered

- **Keep the label for every gated file.** Each test added there would wait for a code owner
  for a gate that skips nothing new.
- **Exempt every unchanged gate around a new test,** module gates included. The maintainer's
  decision names the file-level gate only.

## Evidence

The maintainer's decision, relayed on 2026-12-06.
