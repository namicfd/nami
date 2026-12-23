# ADR-20261209-2357: `results label` labels a pull request that changes the hashes

- Date: 2026-12-09
- Deciders: maintainer
- Amends: ADR-20261203-1937 (point 4's reading "which has not landed; until it does, the
  author applies the label"; the Enforcement bullet "The label itself"; the known gaps
  "Nothing labels a pull request yet" and "Removing the label"), ADR-0038 (the Enforcement
  bullet "Determinism": "the planned `determinism-hash` job compares runs")
- Summary: ADR-20261203-1937's passages on who applies `changes-results` now say what is true:
  `ci`'s job `results label` is built and labels every pull request that changes
  `crates/solver/determinism.txt`, and a label removed by hand stays removed until the next
  push (#636). ADR-0038's "planned `determinism-hash` job" is built.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the alternative of no ADR, since
  ADR-20261222-1352 has ended the freeze of ADRs

## Context

ADR-20261203-1937 made the reviewer app hold its approval of a pull request labelled
`changes-results`, and left the labelling to the `determinism-hash` task (guardrails plan),
which had not landed. Until it did, the author applied the label. The ADR also expected the
task's required check, "which computes the hash itself", to close the gap of a label removed by
hand.

`determinism-hash` (#634) built two things:

- `cargo xtask determinism`, in both paths of the required `gate`, runs the canonical problem
  set twice and fails when the rerun gives other bits or when the hashes differ from the
  committed `crates/solver/determinism.txt`. A pull request that changes the output bits of
  that set therefore has to change that file. Code that the set does not run is not covered
  (the registry's `determinism-hash` row, `xtask/src/tidy/registry.rs`).
- The job `results label` in `ci`. For every pull request from this repository it diffs the
  test merge against the merge's first parent, `main`'s tip, and labels the pull request
  `changes-results` when that file changed. It holds `pull-requests: write`, builds and runs
  none of the pull request's code, and only adds the label. It runs inside `ci`, so the label
  is on the pull request before `ci` completes and the CI review starts.

The check compares with the pull request's own committed hashes, so it passes on a pull request
that wrote its new hashes and cannot tell that the label was removed. Four passages of
ADR-20261203-1937, and one of ADR-0038 that calls the check planned, no longer describe the
tree.

## Decision

1. **ADR-20261203-1937, point 4.** In its reading of ADR-20261129-0635, Decision 1, read
   "What labels such a pull request is the `determinism-hash` task, which has not landed; until
   it does, the author applies the label." as "What labels such a pull request is `ci`'s job
   `results label` (ADR-20261209-2357), which labels any change to
   `crates/solver/determinism.txt`."
2. **ADR-20261203-1937, Enforcement.** Read "The label itself: the `determinism-hash` task
   (guardrails plan). Not built yet." as "The label itself: `ci`'s job `results label`
   (ADR-20261209-2357)."
3. **ADR-20261203-1937, known gap "Nothing labels a pull request yet".** It no longer holds:
   `results label` labels every pull request from this repository that changes
   `crates/solver/determinism.txt`, including one that moves no bits, such as a new problem or
   an edited comment.
4. **ADR-20261203-1937, known gap "Removing the label".** Read its last clause, "the required
   check of `determinism-hash`, which computes the hash itself, closes it", as "it stays open
   until the next push, whose `results label` run labels the pull request again; #636 tracks
   it". The maintainer accepted this gap on #634.
5. **ADR-0038, Enforcement.** In the bullet "Determinism (ADR-0005)", read "the planned
   `determinism-hash` job compares runs" as "the `determinism-hash` check, `cargo xtask
   determinism` in the `gate`, compares runs (ADR-20261209-2357)". The rest of the bullet is
   unchanged.

## Enforcement

- `.github/workflows/ci.yml`, job `results label`. Its shape (one condition, two steps, no
  cargo or `just`, the check that the checkout is the test merge) is pinned by
  `ci_gate_reruns_the_determinism_hash` in `xtask/tests/workflows.rs`.
- `cargo xtask determinism` (`xtask/src/determinism.rs`) in `gate (tests)` and `gate (bazel)`,
  which fails until a pull request that changes the canonical problem set's output bits
  changes the hashes file.

## Consequences

- ADR-20261203-1937 and ADR-0038 describe the tree again. No rule changes: the label still holds the
  reviewer app's approval, and a labelled pull request still waits for a code owner.
- **Known gaps:** a label removed by hand, until the next push (point 4; #636).

## Alternatives considered

- **Leave ADR-20261203-1937 as it is** and record the change only in the pull request. Until
  ADR-20261222-1352, ADR-0000, point 4, and ADR-20261129-1613 asked for a new ADR that amends it.

## Evidence

- #634, the `determinism-hash` task, and its CI review, which found the passages this ADR
  amends.
- #636: the label-removal gap.
