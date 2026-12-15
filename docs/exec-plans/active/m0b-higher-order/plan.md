# Plan M0b: second order for linear advection

## Goal

M0 built the pipeline for 1D linear advection with donor cell, LLF and forward Euler
(`docs/exec-plans/active/m0-advection/plan.md`). M0b adds the second-order methods it left out:

- PLM reconstruction, with the minmod, van Leer and MC limiters;
- the HLLE Riemann solver;
- the SSP-RK2 and SSP-RK3 integrators;
- the configuration's choice of one compiled combination at init (ADR-0035, point 2), which M0
  never needed because it had one.

The system stays linear advection, 1D along x, y or z, on one Cartesian block with periodic
boundaries. Every new combination gets its row in `reference::combinations::TABLE` before the
solver can select it (ADR-0042, point 1).

**Where the scope comes from.** Neither `docs/ARCHITECTURE.md` nor ADR-0035 names M0b. The only
source is one sentence of the M0 plan: "PLM, the limiters, HLLE and the Runge–Kutta integrators
come in a later plan (M0b)". ARCHITECTURE.md § 3.1 and ADR-0036 give the menu those methods come
from. Open questions 1 and 2 ask the maintainer about the places where the sources disagree or
say nothing.

**Out of scope:**

- VL2, RK4 and SSP-RK(5,4) (open question 1);
- PPM and characteristic reconstruction: a scalar system has no characteristic variables;
- new boundary types or systems;
- positivity mechanisms and their activation counts. Slope limiters are not one of the
  counted mechanisms of ARCHITECTURE.md § 3.2, and the guardrails plan already says that
  `floor-activation-count` has no target in M0 or M0b.

## Numerics

Notation follows the M0 plan: ūᵢ is the average of cell i, Δx = 1/N, and ν is the Courant number.

- **PLM** (van Leer 1979; LeVeque, *Finite Volume Methods for Hyperbolic Problems*, 2002,
  § 6.8–6.12). The slope of cell i is σᵢ = L(Δ⁻, Δ⁺), where Δ⁻ = ūᵢ − ūᵢ₋₁ and Δ⁺ = ūᵢ₊₁ − ūᵢ.
  The face states are ūᵢ ∓ σᵢ/2. The ghost width is 2. The limiters are:
  - minmod: L = minmod(Δ⁻, Δ⁺);
  - van Leer: L = 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) where Δ⁻Δ⁺ > 0, and 0 otherwise;
  - MC: L = minmod(2Δ⁻, 2Δ⁺, (Δ⁻ + Δ⁺)/2).

  minmod(a, b, …) is the argument of smallest magnitude if all arguments have the same sign,
  and 0 otherwise. All three lie in Sweby's TVD region (Sweby 1984), with φ(r) ≤ 2. Each is
  written symmetric in Δ⁻ and Δ⁺ and odd under negation, bit for bit. The reference's mirror,
  rotation and translation checks rely on that.
- **HLLE** (Einfeldt 1988; Toro, *Riemann Solvers and Numerical Methods for Fluid Dynamics*,
  § 10.3). It uses b⁺ = max(upper, 0) and b⁻ = min(lower, 0), where upper and lower are the bounds
  from `WaveSpeedBounds::signal_speeds`:

  F = (b⁺ f(U_L) − b⁻ f(U_R) + b⁺ b⁻ (U_R − U_L)) / (b⁺ − b⁻).

  It is generic over every system with wave-speed bounds (ADR-0037). For advection both bounds
  are a·n, so b⁺b⁻ = 0 and HLLE equals upwind up to round-off. The advection reference therefore
  never exercises the b⁺b⁻ term. The kernel's unit tests do, through a test system with distinct
  bounds, and M1 and M2 cover it in their references (open question 1).
- **SSP-RK2 and SSP-RK3** (Shu & Osher 1988; Gottlieb & Shu 1998). These are the Shu–Osher forms,
  each written as a table in the 3S* form that M0's driver already runs. In SSP-RK3, for example,
  stage 2 is u⁽²⁾ = ¾u⁰ + ¼u⁽¹⁾ + ¼Δt L(u⁽¹⁾), which is γ₁ = ¼, γ₃ = ¾, β = ¼. Both have SSP
  coefficient 1.
- **Time step and Courant limit.** The time step is still Δt = ν Δx / |a|. PLM with any of the
  three limiters takes a TVD forward-Euler step for ν ≤ ½: the incremental coefficient of
  Harten's lemma lies in [0, 2ν] when 0 ≤ φ(r) ≤ 2 and 0 ≤ φ(r)/r ≤ 2 (Harten 1983; Sweby
  1984). SSP-RK2 and SSP-RK3 keep that bound, because their SSP coefficient is 1 (Gottlieb & Shu
  1998). So a combination declares its largest Courant number: ½ with PLM, and 1 with donor cell
  and forward Euler. Init refuses a larger one, with a message that names the key and the limit.
  The references run at ν = 0.45, below both limits.

## Rules that bite

- **Assertions (ADR-0004, ADR-0043).** Per-cell and per-face checks are `debug_assert!`. Each row
  kernel asserts the rows it writes in every build, as M0's kernels do (#874). Bounds that only
  a per-face check could see get the deferred per-row flag of #832's ruling: a branch-free flag
  per face, asserted once per row in every build. Two kernels need it:
  - PLM: each face state lies between the averages of the two cells beside its face;
  - HLLE: the bounds are finite and ordered, b⁺ − b⁻ > 0, and max(|lower|, |upper|) is at
    least each side's `signal_speed_max`, as LLF checks.
- **No allocation after init (ADR-0003).** `kernels` stays `no_std` without `alloc`. The new
  stages reuse M0's three registers and flux pools, so `Solver::init` allocates no more pools. PLM's
  wider ghost zone comes from `GHOST_WIDTH`. `m0b-no-alloc` asserts it for every combination.
- **Determinism (ADR-0005).** Math goes through `kernels::math` only, which today provides
  `sqrt`, `min` and `max`. A missing function, such as a sign function, goes there. There is no
  `mul_add`. The reference checks bitwise determinism, mirror symmetry, rotation and translation
  per row. The determinism hash (#634, task `determinism-hash`) gets one canonical problem per
  new component.
- **Tolerances only in `thresholds.rs` (ADR-0042, point 7).** Kernel tests compare bits, and pick
  dyadic inputs where an identity is exact only up to rounding.
- **One named type per combination.** Tidy's `combination-listed` rule and `type_name_of` in
  `crates/solver/tests/advection_reference.rs` require it.

## Sessions

`m0b-reference-checks` and `m0b-reference-rows` are references (ADR-0007). Each is written by a
session that claims no other task of this plan, and each merges only with the maintainer's
approval (`crates/reference/` is protected).

**What the references test.** They test the combinations that the solver can select. So
`m0b-combinations`, which makes them selectable, depends on both reference tasks. The kernel
tasks `m0b-plm`, `m0b-hlle` and `m0b-ssp-rk` are units with their own unit tests. M0 did the
same: its kernel tasks ran beside the references, and `m0-time-loop` waited for
`m0-reference-advection`. This lets the kernels and the references run in parallel.

## Order

```
m0b-reference-checks ── m0b-reference-rows ──┐
m0b-plm ─────────────────────────────────────┤
m0b-hlle (after #832's fix merges) ──────────┼─ m0b-combinations ─┬─ m0b-select (also after determinism-hash)
m0b-ssp-rk ──────────────────────────────────┘                    └─ m0b-no-alloc (also after alloc-after-init)
m0b-select, m0b-no-alloc ── rustdoc-gate (strict-rust)
```

- Four tasks can start now: both reference tasks (the rows stack on the checks), `m0b-plm` and
  `m0b-ssp-rk`. `m0b-hlle` follows once #832's fix (PR #881) merges.
- **`rustdoc-gate` waits for M0b.** That task owns all of `crates`, so it cannot run beside any
  task of M0b. Since 2026-12-05 the milestone goes first where plans share a path (the
  m0-advection and strict-rust plans), so this plan adds `m0b-select` and `m0b-no-alloc` to
  `rustdoc-gate`'s dependencies. Through them it waits for every M0b task. `determinism-matrix`
  owns `xtask/src/determinism.rs` too, and it already waits for `rustdoc-gate`.
- **`m0b-hlle` and issue #832.** #832's fix is in flight on `crates/kernels/src/riemann.rs`, as
  an issue rather than a task, so `tasks.json` cannot order the two. Claim `m0b-hlle` only after
  the PR that fixes #832 has merged, and follow its per-row flag.

## Tasks

Acceptance tests are named `<crate>::<module or test file>::<test>`.

| Task | Protected paths | `changes-results` |
|---|---|---|
| `m0b-reference-checks` | `crates/reference/` | no |
| `m0b-reference-rows` | `crates/reference/` | no |
| `m0b-plm`, `m0b-hlle`, `m0b-ssp-rk` | none | no: the M0 combination's code path does not change |
| `m0b-combinations` | none | no: it adds combinations and changes no output of an existing one |
| `m0b-select` | `xtask/src/determinism.rs` | yes: new lines in `crates/solver/determinism.txt`, so `RESULTS_VERSION` goes up (ADR-0041, point 6) |
| `m0b-no-alloc` | none | no |

### m0b-reference-checks

The checks for second-order, TVD schemes, in `reference`. This task adds no rows.

- `Properties` gains `tvd: bool` (ADR-0042, point 1, names TVD as a property). `select` maps it
  to the maximum principle and a new **total-variation check**: on the square pulse, the total
  variation of the averages at the end, and at each intermediate time the check advances to, is
  at most that of the initial data plus a round-off margin derived like `OVERSHOOT_CONSTANT`.
  `select` still refuses a monotone claim above first order (Harten, Hyman and Lax 1976), and now also refuses a
  TVD claim together with a monotone one. M0's row gets `tvd: false`.
- **Order 2.** `order_verdict` gets a ratio for p = 2: 2^1.9, correctly rounded, in
  `thresholds.rs`. It is tested through the residual c¹⁰ − 2¹⁹ against a named tolerance that
  both neighbouring `f64` values fail, like M0's 2^0.9. `ceiling_verdict` gets an error ceiling
  for p = 2. Derive it as M0 derived first order's. A reasonable start is the leading
  dispersive term of the unlimited scheme on the smooth profile, which needs ‖u₀‴‖₁ as a derived
  constant. Add a margin for clipping at the profile's two extrema, and show in the doc comment
  that the margin holds for all three limiters. The δ that the order check uses is open
  question 3.
- **Positive control.** Write a second-order scheme inside `reference`'s tests, PLM-MC with
  SSP-RK2 written independently, that passes every check its properties select. A no-op does
  not.
- **Self-tests:**
  - a known-order scheme passes order 2 with q = ¼ and fails it with q = 0.3;
  - a scheme with twice the dispersion fails the p = 2 ceiling;
  - an unlimited central-slope scheme (Fromm) fails the total-variation check;
  - a TVD claim selects both TVD checks.
- **Test edits.** Three existing tests change:
  - `an_order_without_a_reference_fails` and
    `the_verdicts_fail_unsupported_orders_single_bits_and_nan` (`advection.rs`) move from order 2
    to order 3;
  - `a_monotone_second_order_claim_is_refused` (`checks/tests.rs`) gains the `tvd` field in its
    `Properties` literal.

  So the PR asks the code owner for `changes-tests` (ADR-0033, point 7).

### m0b-reference-rows

The rows of `reference::combinations::TABLE` for M0b's combinations, as open question 2 decides
them. Each row has a doc comment that derives its claims, as M0's row does:

- PLM rows: formal order 2, not monotone, TVD for ν ≤ ½, periodic;
- donor cell with HLLE and forward Euler: order 1, monotone, as M0's row.

The rows fix the component names that the solver must use: `PLM minmod`, `PLM van Leer`,
`PLM MC`, `HLLE`, `SSP-RK2` and `SSP-RK3`. `the_m0_row_declares_order_one_monotone_periodic`
asserts one row, and `a_combination_without_a_row_fails` uses `HLLE` and `RK2` as names with no
row. Both change, so this PR also asks the code owner for `changes-tests`.

### m0b-plm

`kernels::limiter` (new): the `Limiter` trait, one function from (Δ⁻, Δ⁺) to a slope, and
`Minmod`, `VanLeer` and `MonotonizedCentral`. `kernels::reconstruct`: `Plm<L: Limiter>`, with
`GHOST_WIDTH` 2, along rows and across rows. The module doc leaves the across-rows stencil to
this task: centred on the face (4 rows) or on the cell (3 rows). Choose one, and record why in
the doc. Both forms must give the same bits as `faces_along_row`, or the reference's rotation
check fails. Donor cell's code does not change.

### m0b-hlle

`kernels::riemann`: `Hlle`, generic over `WaveSpeedBounds`, with the per-face `debug_assert!`s
and the per-row release flag of "Rules that bite". Test the formula with distinct bounds
through a test system like the existing `Misreported`. Antisymmetry under mirroring is exact,
since mirroring maps b⁺ to −b⁻ and b⁻ to −b⁺: the denominator b⁺ − b⁻ keeps its value and
the numerator's terms change sign exactly. So test it bit for bit. Start only
after #832's fix has merged (see Order).

### m0b-ssp-rk

`kernels::integrator`: `SSP_RK2` and `SSP_RK3` in the 3S* form, both added to `TABLES`, with
their Shu–Osher coefficients and sources in the doc comments. The driver in
`solver::time_loop` already runs any table and does not change. Test each table on
du/dt = λu with dyadic λΔt: one step must reproduce the table's stability polynomial
(1 + z + z²/2, and + z³/6 for SSP-RK3), evaluated in the same operation order.

### m0b-combinations

- `solver::problem`: one named type per combination of `m0b-reference-rows`, each listed in
  `COMBINATIONS`. `Combination` gains `const COURANT_MAX: f64`. `Solver::init`
  (`time_loop.rs`) refuses a larger Courant number with an `InitError` that names
  `KEY_COURANT` and the limit.
- `crates/solver/tests/advection_reference.rs`: `Named` for the new components, a line in
  `combinations_listed` and an arm in the `match` for each combination, and a test that runs
  every M0b combination against its row.

### m0b-select

The configuration picks one compiled combination at init (ADR-0035, point 2).

- **The keys.** `solver::cli` lets a problem binary choose its combination from configuration
  keys, before `Solver::init`. The example `advection` declares `scheme.reconstruction`,
  `scheme.riemann_solver` and `scheme.integrator`, spelt as in `TABLE`. A choice that is not
  compiled is a configuration error that names the key and lists the allowed values. There are
  no defaults, so every configuration of the example, its tests and the canonical problem set
  gains the keys.
- **Restart** runs the checkpoint's combination: it already reads the resolved configuration and
  the `combination` header line.
- **The determinism hash:** one canonical problem in `xtask/src/determinism.rs` per new component,
  with the new lines in `crates/solver/determinism.txt`. The existing three lines must not
  change. `RESULTS_VERSION` goes up by one, as every `changes-results` PR's does.

### m0b-no-alloc

`crates/solver/tests/no_alloc_after_init.rs`, which `alloc-after-init` writes: run every entry
of `COMBINATIONS` through `Solver::init` and wrap several steps in `assert_no_allocations`.

## Open questions for the maintainer

1. **Which integrators, and is HLLE in M0b?** The M0 plan says "the Runge–Kutta integrators".
   ARCHITECTURE.md § 3.1 lists VL2, SSP-RK2 and SSP-RK3 as the baseline, and its milestone table
   puts HLLE in M2 (Euler).
   - (a) SSP-RK2, SSP-RK3 and HLLE, as this plan does;
   - (b) also VL2, whose first stage is donor cell with half a step: the driver then needs a
     reconstruction per stage;
   - (c) also RK4 and SSP-RK(5,4).

   Recommendation: (a). VL2 is not Runge–Kutta, and its per-stage reconstruction is worth
   designing with constrained transport (M5), which needs it. HLLE costs one small task here, and
   M1 and M2 reach it at no extra cost.
2. **Which combinations can the configuration select?** Each costs a named type, a row and one
   run of the reference suite.
   - (a) every product of {donor cell, PLM ×3} × {LLF, HLLE} × {forward Euler, SSP-RK2,
     SSP-RK3}: 24;
   - (b) PLM ×3 × {LLF, HLLE} × {SSP-RK2, SSP-RK3}, plus donor cell with LLF and with HLLE under
     forward Euler: 14, M0's included;
   - (c) each new component once, beside M0's choices: about 7.

   Recommendation: (b). It drops the combinations with no use: second order in space with first
   order in time, and first order in space with a multi-stage integrator.
3. **δ for limited PLM.** TVD limiters clip smooth extrema, and the smooth profile has two. The
   observed order of minmod at N = 32, 64, 128 may fall a little below 2 − δ = 1.9.
   - (a) keep δ = 0.1 and, for order 2 only, measure on N = 64, 128, 256;
   - (b) a δ per limiter in `thresholds.rs`;
   - (c) keep N and δ, and let a failure show.

   Recommendation: (a). The run costs little in 1D, and no tolerance is loosened. The reference
   session tries it on its own positive control before the rows land.
