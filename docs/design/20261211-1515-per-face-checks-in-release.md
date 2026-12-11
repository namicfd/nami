# ADR-20261211-1515: What backs per-face checks in release builds

- Date: 2026-12-11
- Deciders: maintainer
- Amends: ADR-0043 (Consequences, what backs per-face checks)
- Summary: Per-face checks are `debug_assert!`. In the `release` profile, only their
  finiteness checks are backed, by the kernels' per-row finiteness assertions, not by the
  per-block backstop; the ordering, bound and positivity checks run only in `dev`, `test` and
  `release-checked` builds (#832). The rules are unchanged.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. ADR-0043, under
Consequences, says: "Per-face checks must be `debug_assert!` (ADR-0004), backed by the
per-block backstop" (#827). The code does otherwise.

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
  Δt is positive and finite and that the row's first cell has a positive face area and volume.
- **What runs only outside `release`.** The per-face and per-cell checks that are not about
  finiteness: in `LocalLaxFriedrichs::flux` (`crates/kernels/src/riemann.rs`), that the fan's
  bounds are ordered and that the LLF speed bounds each state's signal speed; and in
  `crates/kernels/src/coordinates.rs`, that each cell's face areas and Δt/V are positive (the
  default `Coordinates::flux_change`) and that Δt/Δx is positive (`Cartesian`'s). A reversed or
  understated wave-speed bound therefore gives a finite, wrong flux that every check in
  `release` passes. It is latent in M0, whose advection bounds are exact; #832 tracks it.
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
   and a flux that is not finite is caught by the update's assertion on the state it makes.
   The ordering, bound and positivity checks have no counterpart in `release` (#832). The
   per-block backstop checks only the state that comes from outside a step". The rest of
   ADR-0043 stands.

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

- No rule changes: this records what the code does.
- The release-build gap for wave-speed bounds is written down where the rule is, and #832
  carries the choice of how to close it.
- The same pull request corrects the same claim in the m0-advection plan's "Rules that apply"
  and in the module docs of `crates/kernels/src/system.rs` and `crates/kernels/src/riemann.rs`.

## Alternatives considered

- **Leave ADR-0043 as it is.** It would point readers at a backstop that never sees a step's
  own output, and imply that every per-face check is backed in `release`.

## Evidence

- Issue #827, and the module doc of `crates/solver/src/time_loop.rs`, "What catches a value
  that is not finite".
- The CI review of pull request #830, thread r4889609926, which found the checks that have no
  counterpart in `release`.
