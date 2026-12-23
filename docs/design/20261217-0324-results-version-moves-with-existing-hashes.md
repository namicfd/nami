# ADR-20261217-0324: `results_version` goes up only when an existing hash line changes

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-0041 (point 6: `results_version` goes up when an existing hash line in
  `crates/solver/determinism.txt` changes, not on every `changes-results` pull request; and its
  Enforcement: the planned check compares those lines, not the label)
- Summary: `results_version` goes up by one only when a pull request changes a hash line that
  `crates/solver/determinism.txt` already has. A new problem's line or an edited comment does
  not bump it, though the `results label` job still labels the pull request `changes-results`.
  The planned check compares the existing lines, not the label. Same `results_version`, same
  bits now holds only for the problems that an existing hash line covers.

## Context

ADR-0041, point 6, says that `results_version` is the field "which every `changes-results` PR
increments", and its Enforcement plans "a CI check that a PR labelled `changes-results`
increments `results_version`". The `results label` job in `.github/workflows/ci.yml` labels
every pull request that changes `crates/solver/determinism.txt`, whether or not its bits moved:
a new canonical problem's line or an edited comment changes the file too.

#926 adds the canonical problem `advection-pulse-x`. Its existing hashes are unchanged and it
rightly keeps `RESULTS_VERSION`, yet it carries `changes-results`. Under point 6 as written it
would have to bump `results_version` for bits that did not move, and the planned check would
fail it if it did not (#930). The code owner ruled on #930: "`results_version` goes up only when
an existing hash line in `crates/solver/determinism.txt` changes. Adding a new problem's line,
or editing a comment, does not bump it. The planned check compares the existing lines, not the
`changes-results` label; the label job stays as it is." This ADR records that ruling
(ADR-20261129-1613, point 1).

## Decision

1. **`results_version` goes up by one when an existing hash line changes.** An existing hash
   line is a problem's line that `crates/solver/determinism.txt` has on `main`. A pull request
   that changes the hash of such a line, or removes or renames the line, increments
   `results_version`. A pull request that only
   adds a new problem's line, or edits a comment, does not. This replaces the words "which
   every `changes-results` PR increments" in ADR-0041, point 6; the rest of point 6 stands.
2. **The planned check compares the existing lines, not the label.** It replaces the first half
   of ADR-0041's planned CI check: it fails a pull request that changes an existing hash line
   without incrementing `results_version`. The `changes-results` label plays no part in it. The
   second half, that a pull request which changes output bits without the label fails the
   determinism hash, stands.
3. **The `results label` job stays as it is.** It labels every pull request that changes
   `crates/solver/determinism.txt` `changes-results`, a new problem's line or an edited comment
   included, so that the pull request still waits for a human (ADR-0005, ADR-0008).

## Enforcement

- Point 1: review, until the check of point 2 is built.
- Point 2: planned, a CI check; not built yet (#952).
- Point 3: the `results label` job in `.github/workflows/ci.yml`, unchanged.

## Consequences

- A pull request that adds a canonical problem, such as #926, keeps `results_version` and still
  waits for a human through `changes-results`.
- **Known limit: the rule narrows to the canonical problem set.** Under ADR-0041, point 6, every
  `changes-results` pull request bumped `results_version`, whatever configuration's bits moved.
  Now `results_version` goes up only when the bits of a problem that an existing hash line
  covers move. Two outputs with the same `results_version` and configuration therefore have
  the same bits (ADR-0041, point 8) only for those problems. A pull request that moves bits only
  on a path no such problem runs keeps `results_version`: for example a fix to PLM, HLLE or
  SSP-RK before `m0b-select` gives them hash lines. ADR-0041, point 7's restart check then
  accepts a restart across that change. The gap closes as the canonical set grows to cover each
  compiled path.
- `changes-results` and a bump of `results_version` no longer go together: a labelled pull
  request may leave `results_version` alone.

## Alternatives considered

- **Bump `results_version` on every `changes-results` pull request,** as point 6 said. The code
  owner ruled that adding a new problem's line, or editing a comment, does not bump it; such a
  pull request would bump the version for bits that did not move.
- **Label only the pull requests that change an existing line.** The code owner ruled that the
  label job stays as it is.

## Evidence

- #930 and the code owner's ruling on it.
- #926, which adds `advection-pulse-x` and keeps `RESULTS_VERSION` at 1.
