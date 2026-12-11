# ADR-20261211-1515: What backs per-face checks in release builds

- Date: 2026-12-11
- Deciders: maintainer
- Amends: ADR-0043 (Consequences, what backs per-face checks), ADR-0004 (Consequences, what
  covers the per-cell checks in production)
- Summary: The Riemann solver's, systems' and coordinates' own per-face and per-cell checks are
  `debug_assert!`, so they do not run in the `release` profile. There, their finiteness checks
  are backed by the kernels' per-row finiteness assertions, and the fan's bounds by the
  `assert!`s of `math::max`, not by the per-block backstop; the checks of the fan's ordering
  and speed bound have no counterpart (#832). No code changes, but this narrows what ADR-0043
  and ADR-0004 promised for `release` (Consequences).

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. ADR-0043, under
Consequences, says: "Per-face checks must be `debug_assert!` (ADR-0004), backed by the
per-block backstop" (#827). ADR-0004, under Consequences, says the same of the per-cell checks
in other words: they are "the per-cell checks, which the per-pencil backstop still covers in
production, just more coarsely". The code does otherwise.

- **The profiles.** `Cargo.toml` sets `debug-assertions = false` in `[profile.release]` and
  `debug-assertions = true` in `[profile.release-checked]`, which inherits from `release`
  (ADR-0004). So every `debug_assert!` runs in `dev`, `test` and `release-checked` builds, and
  none runs in `release`.
- **What runs in `release`, per row.** `DonorCell::faces_along_row` and `faces_across_rows`
  (`crates/kernels/src/reconstruct.rs`) assert that the face states they write are finite,
  `combine_registers` (`crates/kernels/src/integrator.rs`) that S1 and S2 are, and `update_row`
  (`crates/kernels/src/update.rs`) that the new state is, each with `assert!` once it has
  written the row. The fluxes are not asserted: the update reads every flux, so a flux that is
  not finite makes the new state not finite, and the update's assertion stops the run. These
  assertions check only that the row is finite. `update_row` also asserts, once per row, that
  Δt is positive and finite and that the row's first cell has a positive volume and a positive
  area on its low face.
- **What runs in `release`, per face.** `LocalLaxFriedrichs::flux` takes the LLF speed with
  `math::max` (`crates/kernels/src/math.rs`), which asserts with `assert!` that both of its
  arguments, the magnitudes of the fan's bounds, are finite.
- **What runs only outside `release`.** The per-face and per-cell checks that are not about
  finiteness: in `LocalLaxFriedrichs::flux` (`crates/kernels/src/riemann.rs`), that the fan's
  bounds are ordered and that the LLF speed bounds each state's signal speed; and in
  `crates/kernels/src/coordinates.rs`, that each cell's face areas and Δt/V are positive (the
  default `Coordinates::flux_change`) and that Δt/Δx is positive (`Cartesian`'s). The fan's
  ordering and the speed bound have no counterpart in `release`. An understated wave-speed
  bound gives a finite flux with too little dissipation, which every check in `release`
  passes. A reversed pair goes unnoticed too; it leaves the LLF flux as it is, since the LLF
  speed is the larger of the bounds' magnitudes whichever order they come in, but it would
  mislead a solver that uses the bounds' signs, such as HLL. It is latent in M0, whose
  advection bounds are exact; #832 tracks it. The positivity checks are
  covered in `release` for `Cartesian`, the only coordinates outside tests: its face area is 1
  and its volume the same in every cell, so `update_row`'s assertions on Δt and the row's first
  cell, with `Cartesian::new`'s on the spacing, leave out only a Δt/Δx that underflows to zero.
  Coordinates whose areas or volumes vary from cell to cell would have only the first cell of
  each row checked in `release`, and only that its volume and its low face's area are
  positive.
- **The per-block backstop** in `crates/solver/src/time_loop.rs` checks only the state that
  comes from outside a step: the initial conditions in `Solver::init`, the checkpoint that
  `Solver::restore` sets, and before each step's stages the state that a restart or a test may
  have set. There is none after the stages, and the module doc says why.

## Decision

1. **ADR-0043, Consequences.** Read "Per-face checks must be `debug_assert!` (ADR-0004), backed
   by the per-block backstop" as "Per-face checks must be `debug_assert!` (ADR-0004), so they
   run in `dev`, `test` and `release-checked` builds and not in `release`. In `release`, their
   finiteness checks are backed by the kernels' per-row assertions: each kernel that writes a
   row of face states or state asserts, once it has written the row, that the row is finite,
   and a flux that is not finite is caught by the update's assertion on the state it makes;
   the LLF flux also asserts per face, through `math::max`, that the fan's bounds are finite.
   The checks of the fan's ordering and speed bound have no counterpart in `release` (#832),
   and the per-cell positivity checks have only `update_row`'s once-per-row assertions on Δt
   and the row's first cell. The per-block backstop checks only the state that comes from
   outside a step". The rest of ADR-0043 stands.
2. **ADR-0004, Consequences, first item.** Read "except for the per-cell checks, which the
   per-pencil backstop still covers in production, just more coarsely" as "except for the
   per-cell checks. In production, the kernels' per-row finiteness assertions cover their
   finiteness checks, more coarsely; their other checks, such as a Riemann solver's ordering
   and speed bound, have no counterpart there, or a coarser one, as ADR-0043 reads under
   point 1". The rest of ADR-0004 stands, but the example that its rule "Pair assertions
   across boundaries" gives, "a Riemann solver's outputs and the update kernel's inputs", is
   not met: `LocalLaxFriedrichs::flux` asserts its flux in no profile, and `update_row` does
   not assert the fluxes it reads (#834).

## Enforcement

- The profiles: `[profile.release]` and `[profile.release-checked]` in `Cargo.toml`.
- The per-row assertions: the `assert!(all_finite(..))` calls of `reconstruct.rs`,
  `integrator.rs` and `update.rs` in `crates/kernels/src/`, and the tests that pin each of them.
  Tidy's `kernel-shape` rule requires a function in `crates/kernels` with a float output
  (`&mut [f64]` and the like) to assert `all_finite` on it after its last loop, within the
  known limits written in its row of `xtask/src/tidy/registry.rs`, so a new row kernel gets its
  assertion there and in review.
- Tidy's `debug-assert-placement` rule keeps `debug_assert!` inside `kernels`.

## Consequences

- This narrows what ADR-0043 and ADR-0004 promised for `release`. These checks lose the
  release backing that those ADRs state:
  - the LLF fan-ordering check (`lower <= upper`, `crates/kernels/src/riemann.rs`);
  - the LLF speed-bound checks (the LLF speed bounds each state's signal speed);
  - the per-cell positivity checks of face areas and Δt/V in the default `flux_change`
    (`crates/kernels/src/coordinates.rs`), in every cell of a row, except the first cell's
    volume and low-face area;
  - `Cartesian::flux_change`'s check that Δt/Δx is positive, which nothing in `release`
    replaces when Δt/Δx underflows to zero.

  And ADR-0004's example of a paired assertion, a Riemann solver's outputs and the update
  kernel's inputs, is not met (#834). It records what the code already does: no code changes.
  The maintainer decides it as policy by approving this ADR. The choice of how to close the
  gap for the wave-speed bounds stays with #832, and for the paired assertion with #834.
- The same pull request corrects the same claim in the m0-advection plan's "Rules that apply"
  and in the module docs of `crates/kernels/src/system.rs` and `crates/kernels/src/riemann.rs`.

## Alternatives considered

- **Leave ADR-0043 and ADR-0004 as they are.** They would point readers at a backstop that
  never checks a step's output within that step, after its stages, and imply that every
  per-face and per-cell check is backed in `release`.

## Evidence

- Issue #827, and the module doc of `crates/solver/src/time_loop.rs`, "What catches a value
  that is not finite".
- The CI review of pull request #830, thread r4889609926, which found the checks that have no
  counterpart in `release`.
- The local review of this pull request, which found that a reversed pair of bounds leaves the
  LLF flux unchanged, bit for bit, in a `release` build.
