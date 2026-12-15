# ADR-20261211-1515: What backs per-face checks in release builds

- Date: 2026-12-11
- Deciders: maintainer
- Amends: ADR-0004 (Consequences, what covers the per-cell checks in production)
- Summary: The per-face and per-cell checks of the kernels are `debug_assert!`, so they do not
  run in the `release` profile. There, they are backed by assertions once per row, not by the
  per-block backstop: the kernels' per-row finiteness assertions, and the per-row flag of the
  Riemann solver's checks on the wave-speed bounds (ADR-20261215-1518). The coordinates'
  per-cell positivity checks have only the update's once-per-row assertions on Δt and the row's
  first cell. No code changes, but this narrows what ADR-0004 promised for `release`
  (Consequences).

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. Issue #827 found two
sentences that say the per-block backstop backs the per-face and per-cell checks in release
builds. ADR-0043, under Consequences, said: "Per-face checks must be `debug_assert!`
(ADR-0004), backed by the per-block backstop". ADR-20261215-1518 has since replaced that
sentence: each per-face check is also asserted once per row in every build, by a check of the
row's values that covers it or through a flag per face, and the per-block backstop stays. So
ADR-0043 needs nothing more here. ADR-0004, under Consequences, still says the same of the
per-cell checks in other words: they are "the per-cell checks, which the per-pencil backstop
still covers in production, just more coarsely". The code does otherwise.

- **The profiles.** `Cargo.toml` sets `debug-assertions = false` in `[profile.release]` and
  `debug-assertions = true` in `[profile.release-checked]`, which inherits from `release`
  (ADR-0004). So every `debug_assert!` runs in `dev`, `test` and `release-checked` builds, and
  none runs in `release`.
- **What runs in `release`, per row.** `DonorCell::faces_along_row` and `faces_across_rows`
  (`crates/kernels/src/reconstruct.rs`) assert that the face states they write are finite,
  `combine_registers` (`crates/kernels/src/integrator.rs`) that S1 and S2 are, and `update_row`
  (`crates/kernels/src/update.rs`) that the new state is, each with `assert!` once it has
  written the row. The update's flux constructors, `FaceFluxes::along_row` and `across_rows`,
  assert that the fluxes they read are finite (#834). The face loops of
  `crates/solver/src/time_loop.rs` assert, once per row, the flag into which LLF folds its
  checks on the fan's bounds: finite, ordered, and bounding each state's signal speed
  (ADR-20261215-1518). `update_row` also asserts, once per row, that Δt is positive and finite
  and that the row's first cell has a positive volume and a positive area on its low face.
- **What has no per-row counterpart in `release`.** The per-cell positivity checks of
  `crates/kernels/src/coordinates.rs`: that each cell's face areas and Δt/V are positive (the
  default `Coordinates::flux_change`), and that Δt/Δx is positive (`Cartesian`'s). They are
  covered in `release` for `Cartesian`, the only coordinates outside tests: its face area is 1
  and its volume the same in every cell, so `update_row`'s assertions on Δt and the row's first
  cell, with `Cartesian::new`'s on the spacing, leave out only a Δt/Δx that underflows to zero.
  Coordinates whose areas or volumes vary from cell to cell would have only the first cell of
  each row checked in `release`, and only that its volume and its low face's area are positive.
- **The per-block backstop** in `crates/solver/src/time_loop.rs` checks only the state that
  comes from outside a step: the initial conditions in `Solver::init`, the checkpoint that
  `Solver::restore` sets, and before each step's stages the state that a restart or a test may
  have set. There is none after the stages, and the module doc says why.

## Decision

1. **ADR-0004, Consequences, first item.** Read "except for the per-cell checks, which the
   per-pencil backstop still covers in production, just more coarsely" as "except for the
   per-cell checks. In production, assertions once per row cover them, more coarsely: the
   kernels' per-row finiteness assertions, and the flags of ADR-20261215-1518. The per-cell
   positivity checks of the coordinates have only the update's once-per-row assertions on Δt
   and the row's first cell. The per-block backstop checks only the state that comes from
   outside a step". The rest of ADR-0004 stands.

## Enforcement

- The profiles: `[profile.release]` and `[profile.release-checked]` in `Cargo.toml`.
- The per-row assertions: the `assert!(all_finite(..))` calls of `reconstruct.rs`,
  `integrator.rs` and `update.rs` in `crates/kernels/src/`, and the tests that pin each of them.
  Tidy's `kernel-shape` rule requires a function in `crates/kernels` with a float output
  (`&mut [f64]` and the like) to assert `all_finite` on it after its last loop, within the
  known limits written in its row of `xtask/src/tidy/registry.rs`, so a new row kernel gets its
  assertion there and in review.
- The flags: as ADR-20261215-1518's Enforcement says.
- Tidy's `debug-assert-placement` rule keeps `debug_assert!` inside `kernels`.

## Consequences

- This narrows what ADR-0004 promised for `release`. These checks lose the release backing
  that it states:
  - the per-cell positivity checks of face areas and Δt/V in the default `flux_change`
    (`crates/kernels/src/coordinates.rs`), in every cell of a row, except the first cell's
    volume and low-face area;
  - `Cartesian::flux_change`'s check that Δt/Δx is positive, which nothing in `release`
    replaces when Δt/Δx underflows to zero.

  It records what the code already does: no code changes. The maintainer decides it as policy
  by approving this ADR.
- The same pull request corrects the same claim in the m0-advection plan's "Rules that apply"
  and in the module doc of `crates/kernels/src/system.rs`.

## Alternatives considered

- **Leave ADR-0004 as it is.** It would point readers at a backstop that never checks a step's
  output within that step, after its stages, and imply that every per-cell check is backed in
  `release`.

## Evidence

- Issue #827, and the module doc of `crates/solver/src/time_loop.rs`, "What catches a value
  that is not finite".
- The CI review of pull request #830, thread r4889609926, which found the checks that had no
  counterpart in `release`; #832 (ADR-20261215-1518) and #834 have since given the wave-speed
  bounds and the fluxes theirs.
