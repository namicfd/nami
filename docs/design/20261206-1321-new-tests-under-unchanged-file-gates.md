# ADR-20261206-1321: New tests under unchanged file gates

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-20261202-1021 (point 4) and ADR-20261205-1811 (point 3)
- Summary: For `cargo xtask test-integrity`, a new test needs no `changes-tests` label for its
  file's own gate, such as `#![cfg(unix)]`, when the base has that gate unchanged over test
  code. A file gate that is added or changed, or that stands in a new file, still needs the
  label.

## Context

A test new in a PR takes on the gates of the modules around it, its file's included
(ADR-20261205-1811, point 3). So every test added to a file that starts with `#![cfg(unix)]` or
`#![cfg(target_os = "linux")]` waits for a code owner's label, though the gate skips nothing
that ran before.

## Decision

The maintainer decided, as relayed by his proxy on 2026-12-06: "new tests are exempt when
they're added to a file whose file-level gate (e.g. `#![cfg(unix)]`) already exists unchanged on
main. A newly added or changed file gate still needs the label."

1. **A new test may stand under an unchanged file gate.** A gate of a new test's own file, from
   the file's inner attributes, needs no label when the base has it at the same place: the same
   file, with the same inner attributes' predicates, gating test code there.
2. **Every other gate still counts.** A file gate that is added, changed, or left alone when
   another one of the file's gates is removed, a new file with a gate, and the gates of the
   modules inside the file or of the module declarations above it still need the label on a
   new test. An existing test moved into a gated file is a removed test, which needs the label.

## Enforcement

`xtask/src/test_integrity/model.rs` leaves a test's own file gates out of the gates around it,
which `new_test` in `compare.rs` reports for a new test. `compare` reports every gate of test
code that the base lacks at the same place, a file gate included; a file's place has a name no
module can have, so an inline `mod file` cannot stand in for it. `unsure_file_gates` in
`compare.rs` reports the file gates of a new test whose file the base cannot vouch for: one
that a module declaration in test code reaches by one of several forms present, on the base or
in the head (`Model::ambiguous`), with no test there on the base. The tests
`xtask::test_integrity::tests::new_tests_under_an_unchanged_file_gate` and
`new_tests_under_other_file_gates_need_the_label` pin the exempt cases and each case that still
needs the label.

## Consequences

- A test added to a gated file under `tests/` needs no label.
- A crate source whose gate gated no test code in the base, one without tests, still needs the
  label for its first test: the base's model keeps only the gates of test code. A file under
  `tests/`, or one that `#[cfg(test)] mod x;` reaches, is test code throughout, so its first
  test needs none. The check takes both of Cargo's forms for a declared module, since it cannot
  tell a crate root from another file; where both are present outside `tests/`, on the base or
  in the head, it cannot tell which one is test code, so the first test in either still needs
  the label.
- Removing a file's only gate leaves no gate over the new test; a removed gate is no finding,
  as before (ADR-20261202-1021, point 4).

## Alternatives considered

- **Keep the label for every gated file.** Each test added there would wait for a code owner
  for a gate that skips nothing new.
- **Exempt every unchanged gate around a new test,** module gates included. The maintainer's
  decision names the file-level gate only.

## Evidence

The maintainer's decision, relayed on 2026-12-06.
