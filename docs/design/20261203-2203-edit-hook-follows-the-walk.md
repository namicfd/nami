# ADR-20261203-2203: The edit hook checks only the files that tidy reads

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-0019 (point 5: the edit hook runs every tidy rule that can be decided from the one
  file)
- Summary: After an edit, the hook formats a Rust file and runs the single-file tidy rules on
  it only if `cargo xtask tidy` reads that file (`tidy::is_walked`). A file that the walk skips,
  such as a fixture below `xtask/fixtures/`, is only formatted. `cargo xtask tidy --file` does the
  same.

## Context

ADR-0019 point 5 says that after an edit the hook runs every tidy rule that can be decided from
the one file. `check_edit` did that for any file, including those that `cargo xtask tidy` never
reads: `xtask/fixtures/`, `target/`, root `.claude/`, nested checkouts and the parts of `docs/`
that are not ADRs or the style guide. Some of those files break a rule on purpose. For example,
`xtask/fixtures/clippy/unsafe_code.rs` plants an `unsafe` block so that a test can prove clippy
and rustc still report it. Every edit of such a file made the hook block with errors that
`just check` and CI never raise, so the agent was told to fix code that is correct (#110). The
tidy fixtures escaped only because their names end in `.fixture`.

## Decision

1. **The edit hook runs the single-file tidy rules only on a file that `cargo xtask tidy`
   reads.** On any other file it formats a Rust file with the pinned nightly, as before, and
   reports nothing.
2. **`cargo xtask tidy --file` follows the same walk.** A file that the walk skips breaks no
   rule, and a file that cannot be read still fails.
3. **A path with a `..` component is always checked.** The walk is decided on the path as
   written, so a path that climbs out of a skipped directory never counts as skipped.

## Enforcement

- `xtask/src/hook.rs` (`check_edit`) and `xtask/src/tidy/cli.rs` (`tidy_file`) ask
  `tidy::is_walked`, the predicate that the walk of `cargo xtask tidy` uses.
- The tests `edit_hook_only_formats_a_file_that_tidy_skips` and
  `tidy_file_tells_violations_from_failures` edit the same breaking file at a path that is
  read, at one that is skipped and at one that climbs out of a skipped directory.
- Hooks remain defence in depth. The gate (ADR-0009) decides, and it never read these files.

## Consequences

- No file that passes the gate draws a report from the hook any more, so an agent can edit a
  fixture that breaks a rule on purpose.
- An agent that writes a file below a skipped directory learns nothing from tidy about it. The
  gate does not read that file either, so this loses no check that the gate makes.

## Alternatives considered

- **Keep checking every file, and rename the planted files so that tidy's file kinds do not
  match them** (as the tidy fixtures end in `.fixture`). This lost: the clippy fixtures must be
  `.rs` files for clippy and rustc to compile them, and each new fixture would need a new
  exception.
- **A list of fixture directories that only the hook skips.** This lost: a second list would
  drift from the walk's, and the gate is what decides.

## Evidence

- Issue #110: the hook's report on `xtask/fixtures/clippy/unsafe_code.rs` and
  `infinite_loop.rs`, which `just check` passes.
