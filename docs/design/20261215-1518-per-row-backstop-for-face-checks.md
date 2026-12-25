# ADR-20261215-1518: Per-face checks have a per-row backstop in every build

- Date: 2026-12-15
- Deciders: maintainer
- Amends: ADR-0043 (Consequences, the item on vectorising the face loop: its last sentence, on
  per-face checks)
- Summary: A per-face check in the face loop is `debug_assert!` and is also folded, without a
  branch, into a flag that the loop asserts once per row in every build; LLF does this for its
  checks on the wave-speed bounds. A check that a run's data can fail without a programmer error,
  such as that the flux fits in an `f64`, may be in the flag alone.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context drops the freeze of ADRs, which
  ADR-20261222-1352 ended
- Changed: 2026-12-24, #1278, ruled by the maintainer: Enforcement, Tests, names a test that sees
  `LocalLaxFriedrichs::flux` itself return a false flag, where it said that none does
- Changed: 2026-12-25, #1292, ruled by the maintainer: the Summary, point 1 and Enforcement, Review, a
  check on an operating condition may be in the flag alone; Consequences, the message names the
  cell too; the ruling is the approval of #1292 itself

## Context

ADR-0043's Consequences say: "Per-face checks must be `debug_assert!` (ADR-0004), backed by the
per-block backstop." That backstop checks only that values are finite. Issue #832 found that a
wrong wave-speed bound is a finite wrong flux: in `release`, where `debug_assert!` is off, LLF's
checks that the bounds are ordered and that its speed bounds each state's signal speed do not
run, and the run goes on with too little dissipation. (There a bound that is not finite already
stops the run in `math::max`, which asserts its arguments in every build.) The code owner ruled on
issue #832, 2026-12-15, for the first option it proposed: keep these checks on in `release`,
deferred per row, as configuration E of `docs/research/layout-prototype.md` measured.

## Decision

1. **ADR-0043, Consequences, the item on vectorising the face loop.** Read its last sentence
   as: "Per-face checks are `debug_assert!` (ADR-0004). Each is also asserted once per row with
   `assert!`, in every build: by a check of the row's values that covers it, such as the
   update's check that the fluxes are finite, or else through a flag per face into which the
   face folds it without a branch (`&` on `bool`s, not `&&` or an early exit), and which the
   loop over the row's faces folds with `&` and asserts after the loop, naming the sweep and
   the row (configuration E of the layout prototype). The per-block backstop stays. A check on
   an operating condition, which a run's data can fail without a programmer error, such as that
   the flux of two admissible states fits in an `f64`, may be in the flag alone, without a
   `debug_assert!`: one would stop a checked build at the face, which does not know the cell,
   before the row's assertion can name it. The flag must be false wherever the `debug_assert!`
   would fire." The rest of the item stands.
2. **The Riemann solvers' checks on the fan are such checks.** `LocalLaxFriedrichs` folds into
   its flag that both bounds are finite, that they are ordered, and that its speed is at least
   each side's `signal_speed_max`. Its `debug_assert!`s stay, so a checked build still names
   the check.

## Enforcement

- The type: `RiemannSolver::flux` returns a `CheckedFlux`, the flux with its flag, so a caller
  cannot get the flux without it. The solver's face loops assert the folded flag after each row
  (`crates/solver/src/time_loop.rs`). The `#[must_use]` on `CheckedFlux` warns only when the
  whole value is dropped, not when a caller reads the flux and ignores the flag: that a new
  caller asserts the flag is a review item.
- Tests: `crates/kernels/src/riemann.rs` shows that the flag of `flux_flagged`, whose result
  LLF returns, is false for each wrong bound and true for right ones. It has no `debug_assert!`
  on the fan, so the tests call it directly with the wrong bounds (with a finite speed for a
  bound that is not finite, on which LLF returns nothing: in a checked build its
  `debug_assert!` on the bound stops it first, and in every build `math::max` does), and check
  on one right case that LLF returns its flux and flag bit for bit. In a checked build a
  `debug_assert!` stops LLF at each of these wrong bounds before it returns its flag. A fan
  without finite bounds, `SignalSpeeds::UNBOUNDED`, is not one of them: there
  `LocalLaxFriedrichs::flux` itself returns a false flag, in every build, as the test
  `an_unbounded_fan_is_refused_by_the_flag` shows. `crates/solver/src/time_loop.rs` shows that
  a false flag stops the run at the row's assertion, along a row and across rows, and that true
  flags step as LLF does.
- Review: that a new per-face check is folded into the flag, that the fold has no branch, and
  that a check without a `debug_assert!` is on an operating condition. No mechanical check reads
  that.

## Consequences

- A wrong wave-speed bound stops a `release` run at the row that has it, with a message that
  names the sweep, the row and the cell above the first face that failed, but not the check. A
  checked build (`release-checked`) names the check that failed, but not the face.
- The face loop does the checks' arithmetic in `release` too: each side's `signal_speed_max` and
  the comparisons. On M0's advection the step took about 4% longer along x and no measurable
  time longer along z (Evidence).
- The flag changes no arithmetic of the flux, so no output bit changes.

## Alternatives considered

- **Record in ADR-0043 that the bounds are checked only in `release-checked` builds and by the
  references,** the second option of issue #832. The code owner chose the backstop.
- **`assert!` per face.** Rejected: an early exit in the face loop stops vectorisation, which is
  what ADR-0043 rests on (configurations A and B of the layout prototype).

## Evidence

- Issue #832, and the code owner's ruling on it, 2026-12-15.
- `docs/research/layout-prototype.md`, Checks that stay on in release: configuration E cost
  3.6 to 5% of a step for structure of arrays on 3D Euler, against configuration C without
  checks in release.
- The pull request that adds this ADR timed the `advection` example in `release`, built from
  `main` (06c816b1) and from the pull request, interleaved and pinned to one core on a shared
  host: 65,536 cells, 410 steps. Along x, one row of 65,537 faces, the per-repetition ratio
  had a median of 1.039 over 15 repetitions and 1.040 over 25 more, and the fastest runs a
  ratio of 1.040 in both. Along z, 65,537 rows of one face, it had a median of 0.995 over 15
  repetitions: no cost above the noise. The output bits were the same.
