# ADR-20261211-1515: The coordinates' per-cell checks have a per-row backstop in every build

- Date: 2026-12-11
- Deciders: maintainer
- Applies: ADR-20261215-1518 (point 1) to the coordinates' per-cell checks
- Summary: The coordinates' per-cell checks in the update's loop, that each cell's face areas
  and Δt/V (or Cartesian's Δt/Δx) are positive and finite, stay `debug_assert!` and are also
  folded without a branch into a flag that the update asserts once per row in every build, as
  ADR-20261215-1518 asks of every per-face check and as LLF does for its checks on the
  wave-speed bounds. So every per-face and per-cell check of the kernels has a per-row
  backstop in `release`, and ADR-0004's per-pencil backstop holds as written.

## Context

Issue #827 found that ADR-0043 and the m0-advection plan said that the per-block backstop backs
the per-face and per-cell checks in release builds. The per-block backstop in
`crates/solver/src/time_loop.rs` checks the state at the start of each step: the initial
conditions in `Solver::init`, the checkpoint that `Solver::restore` sets, and at the start of
every step (`Solver::step`) the state it reads, which from the second step on is the previous
step's output. It checks only that values are finite, and never what a step writes before the
next step reads it.

ADR-20261215-1518 has since replaced ADR-0043's sentence: each per-face check is also asserted
once per row in every build, by a check of the row's values that covers it or through a flag
per face, folded without a branch. LLF folds its checks on the fan into such a flag (#832).

That left the coordinates' per-cell checks, in `crates/kernels/src/coordinates.rs`. The default
`Coordinates::flux_change` checks that each cell's two face areas and Δt/V are positive and
finite, and `Cartesian`'s that Δt/Δx is. They were `debug_assert!` only. In `release`,
`update_row` asserted only that Δt is positive and finite and that the row's first cell has a
positive volume and a positive area on its low face. The finiteness of a step's values was
covered by the kernels' per-row assertions, but their positivity was not: a Δt/V or a Δt/Δx
that underflows to zero, or coordinates whose areas or volumes vary from cell to cell, passed
every check in `release`. ADR-0004 says the per-pencil backstop covers the per-cell checks in
production. Its table gives "all finite and density > 0" over the pencil as the example; the
coordinates' positivity had no such backstop. An earlier draft of this ADR proposed to narrow
ADR-0004 to match. The code owner ruled on this pull request, 2026-12-16, to keep the checks on
in every build instead, folded into a flag asserted once per row, as ADR-20261215-1518 requires.

## Decision

1. **The coordinates' per-cell checks are such checks** (ADR-20261215-1518, point 1).
   `Coordinates::flux_change` returns a `CheckedChange`: the change, and a flag computed
   without a branch (`&` on `bool`s) that holds when each value it checks is positive and
   finite. For the default form these are both face areas and Δt/V; for `Cartesian`'s, Δt/Δx.
   Its `debug_assert!`s stay, so a checked build still names the check that failed.
2. **The update asserts the flags once per row.** `update_row` folds the cells' flags with `&`
   and asserts the result after its loop, in every build, with a message that names the sweep
   and the row's first cell, and says that `release-checked` names the check.
3. **ADR-0004 stands as written.** With point 2, the per-cell checks of the kernels are covered
   in production by assertions once per row, the per-pencil backstop of ADR-0004: the kernels'
   per-row finiteness assertions (`reduce::all_finite`), and the flags of ADR-20261215-1518 and
   of this ADR.

## Enforcement

- The type: `Coordinates::flux_change` returns a `CheckedChange`, the change with its flag, so
  the update cannot get the change without it. The `#[must_use]` on `CheckedChange` warns only
  when the whole value is dropped, not when a caller reads the change and ignores the flag:
  that a new caller asserts the flag is a review item, as in ADR-20261215-1518.
- Tests: `crates/kernels/src/coordinates.rs` shows that the flag is false for each value the
  `debug_assert!`s reject (zero, negative, NaN, infinite) and true for good values, and that
  both forms of `flux_change` return a true flag and the expected change. Each `flux_change`
  computes its change and flag in a function with no `debug_assert!` on the checked values,
  `change_by_areas` or `change_by_length`, as LLF's `flux_flagged` does, since in the builds
  that tests run in the `debug_assert!`s fire first. The tests give those functions, and the
  flag's own `all_positive_and_finite`, a bad value in each place they check, so a flag that
  leaves out a value or is always true fails. `crates/kernels/src/update.rs` shows that a false
  flag in any cell of a row stops the row at the update's assertion, and that true flags update
  as Cartesian's coordinates do, bit for bit.
- Review: that a new per-cell check of the coordinates is folded into the flag, and the fold
  has no branch. No mechanical check reads that.

## Consequences

- A cell whose area, volume or time step fails its checks stops a `release` run at the row
  that has it, with a message that names the sweep and the row, not the cell or the check. A
  checked build (`release-checked`) names the check.
- The update does the checks' comparisons in `release` too. On M0's advection the step took
  about 1.6% longer along x, and no longer along y or z (Evidence).
- The flag changes no arithmetic of the change, so no output bit changes.
- The same pull request corrects the claim of #827 in the m0-advection plan and in the module
  docs of `crates/kernels/src/system.rs` and `crates/solver/src/time_loop.rs`.

## Alternatives considered

- **Narrow ADR-0004 to record that the coordinates' positivity is checked only for the first
  cell of each row in `release`.** This was the earlier draft of this ADR. The code owner
  rejected it, as for the wave-speed bounds in #832.
- **`assert!` per cell.** Rejected for the reason ADR-20261215-1518 gives: an early exit in the
  update's loop stops vectorisation, which ADR-0043 rests on.
- **Check the areas and volumes once per row, outside the loop.** It would cover only
  coordinates whose areas and volumes are the same in every cell, and the per-cell values
  would be computed twice.

## Evidence

- Issue #827, and the code owner's ruling on this pull request, 2026-12-16.
- ADR-20261215-1518, and its Evidence: on M0's advection its flag cost about 4% of a step along
  x and nothing measurable along z.
- This pull request timed the `advection` example in `release`, built from `main` (39dc260c)
  and from the pull request, as ADR-20261215-1518's pull request did: 65,536 cells along one
  axis, `courant = 0.8`, `end = 0.005`, output only at the start and the end, and diagnostics
  only after the last step; each repetition runs both binaries, alternating which goes first,
  pinned to one core with `taskset -c 2`, under `nice -n 19` and the host's heavy-build lock;
  user CPU time. The host is shared (load average 1 to 6 on 32 cores), so this gives the median
  and range of the per-repetition ratios, branch over main, and the ratio of the fastest runs,
  over 15 repetitions per sweep:
  - x, one row of 65,536 cells: median 1.016 (1.010 to 1.198), fastest 1.018;
  - y, 65,536 rows of one cell: median 0.988 (0.978 to 0.991), fastest 0.984;
  - z, 65,536 rows of one cell: median 0.997 (0.904 to 1.168), fastest 0.988.

  Along x, where the flag's comparisons run per cell in one long row, the cost is about 1.6%.
  Along y and z, where the update's loop runs over one cell per row and the assertion once per
  cell, it is not measurable. The branch was about 1% faster along y in every repetition, which
  the change does not explain; code layout is the likelier cause.

  The outputs of `main` and of the pull request are the same from byte 813 on. Before it, the
  header differs only in the commit, the tree state and the output directory path, and in the
  length of the configuration that holds the path.
