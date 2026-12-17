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
  - **PLM: the slope lies in Sweby's region**, on the differences as computed. σ·Δ⁻ ≥ 0,
    σ·Δ⁺ ≥ 0, and |σ| ≤ 2 min(|Δ⁻|, |Δ⁺|), with no rounding allowance (c = 0). This is the
    condition that the TVD argument above needs. All three limiters meet it as computed:
    - minmod's and MC's σ is one of their arguments;
    - 2Δ is exact;
    - rounding (Δ⁻ + Δ⁺)/2 keeps its sign;
    - van Leer is computed as 2m/(1 + m/M), with m the difference of smaller magnitude and M the
      other: the harmonic mean 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺), also written 2m·(M/(m + M)). It takes no
      product, and by the monotonicity of rounding alone it lies in [|m|, 2|m|] until 2m
      overflows, so |σ| ≤ 2|m| exactly, subnormal differences included.

    The textbook form 2Δ⁻Δ⁺/(Δ⁻ + Δ⁺) does not meet it: where the product Δ⁻Δ⁺ is subnormal
    it keeps only about 17 to 19 of its 53 bits. In the leading tail of the reference's pulse
    runs that put the slope a relative 1.3 · 10⁻⁶ to 5 · 10⁻⁶ above the bound, far beyond the
    allowance c = 3 that was derived for its three roundings without underflow, with a margin
    of two more, and stopped valid runs (#905). The stronger
    statement "each face state lies between its two neighbouring averages" is **not**
    asserted. With σ = 2Δ, the face
    fl(ūᵢ ± fl(ū_nbr − ūᵢ)) can round one ulp past ū_nbr. The review measured thousands of such
    faces for MC and van Leer on the reference's pulse runs, so a correct kernel would abort valid
    runs.
  - **HLLE:** the bounds are finite and ordered, and max(|lower|, |upper|) is at least each
    side's `signal_speed_max`, as LLF checks. b⁺ ≥ 0 ≥ b⁻, so b⁺ − b⁻ = 0 only when both bounds
    are 0. An example is Burgers at rest in M1. The flux is then defined as ½(f(U_L) + f(U_R)),
    not 0/0, and that keeps the mirror antisymmetry bitwise. **Known limit:** the system interface
    gives only a magnitude per state. A fan of [−3, 5] reported as [−1, 5] passes the magnitude
    check, though HLLE uses b⁻ = −1. Advection's bounds are exact, so this limit is not reachable in
    M0b. `m0b-hlle` writes it in the module doc, and M1's plan, with the first estimated bounds,
    adds a signed per-state range to `WaveSpeedBounds` and checks it.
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
  owns `xtask/src/determinism.rs` too, and waited for `rustdoc-gate` until 2026-12-17, when
  `m0b-select` had merged (#960).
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
| `m0b-select` | `xtask/src/determinism.rs` | no: only new lines in `crates/solver/determinism.txt`; the existing lines do not change, so `RESULTS_VERSION` stays (ADR-20261217-0324) and no label is needed (ADR-20261217-1026) |
| `m0b-no-alloc` | none | no |

### m0b-reference-checks

The checks for second-order, TVD schemes, in `reference`. The only row it edits is M0's.

- **The TVD property.** `Properties` gains `tvd: bool` (ADR-0042, point 1, names TVD as a
  property). `select` maps it to the maximum principle and a new **total-variation check**. On
  the square pulse, the total variation of the averages at the end, and at each intermediate
  time the check advances to, is at most that of the initial data plus a round-off margin. That
  margin is derived like `OVERSHOOT_CONSTANT`.
- **Monotone implies TVD** (Harten 1983). `select` refuses a monotone claim without `tvd`, and
  still refuses a monotone claim above first order (Harten, Hyman and Lax 1976). M0's row in
  `combinations.rs` gets `tvd: true`, since upwind is TVD. That row's combination then also
  runs the total-variation check.
- **The maximum principle's margin.** `OVERSHOOT_CONSTANT` counts the roundings of one upwind
  forward-Euler step. Re-derive the margin for PLM with SSP-RK2 and SSP-RK3, per stage. Either
  give each its own constant, or derive one constant that covers all of them.
- **Order 2: the ratio.** `order_verdict` gets ratios for p = 2: 2^(2 − δ) for each δ that open
  question 3 settles, correctly rounded, in `thresholds.rs`. Each is tested through a residual
  with plain multiplication, such as c¹⁰ − 2¹⁹ for 2^1.9, against a named tolerance that both
  neighbouring `f64` values fail, like M0's 2^0.9.
- **Order 2: the error ceiling, per row.** One ceiling cannot serve all three limiters. The
  review measured error·N² at N = 256, with SSP-RK2 / SSP-RK3:

  | Scheme | SSP-RK2 | SSP-RK3 |
  |---|---|---|
  | Fromm (unlimited) | 2.76 | 1.97 |
  | MC | 5.40 | 4.03 |
  | van Leer | 6.92 | 5.72 |
  | minmod | 15.6 | 14.9 |

  The limiters' errors have different causes:
  - minmod's slope is always one of Δ⁻ and Δ⁺, a one-sided difference over the whole profile;
  - MC takes the central slope wherever Δ⁺/Δ⁻ lies in [1/3, 3], which is everywhere but
    within O(Δx) of the two extrema, so its excess over Fromm comes from clipping there.

  Either way, a ceiling that admits minmod also admits a scheme with twice Fromm's dispersion.
  Each order-2 row therefore names its own ceiling coefficient in `thresholds.rs`, one per
  limiter and integrator, and `ErrorCeiling` reads it from the row's properties.
  - **Fromm's leading term is derived, and it depends on the integrator,** with
    ‖u₀‴‖₁ = 96 (u₀‴ = 192(2x − 1)). With SSP-RK2 it is t(1/12 + ν²/6)‖u₀‴‖₁ Δx², where ν²/6
    comes from SSP-RK2's z³/6 term. With SSP-RK3 the time error is O(Δx³), so the leading term
    is t/12 · ‖u₀‴‖₁ Δx². At t = ¼ these are 2.81 and 2.0, against the 2.76 and 1.97 measured.
  - **The limited schemes** have no closed-form error that the review found. thresholds.rs's
    module doc and ADR-0042, point 7, require each threshold to be derived from theory, never
    from a solver's output. So a ceiling taken from a measured error is open question 4, which
    the maintainer decides. Until then, this task derives what it can and proposes nothing
    measured.
- **Positive controls.** Inside `reference`'s tests, write PLM with each of the three limiters,
  with SSP-RK2 and SSP-RK3, independently of `kernels`. Each must pass every check its
  properties select, minmod included, and a no-op must not.
- **Self-tests:**
  - a known-order scheme passes order 2 with q = ¼ and fails it with q = 0.3;
  - for each limiter, the control with twice its error fails that limiter's ceiling;
  - an unlimited central-slope scheme (Fromm) fails the total-variation check;
  - a TVD claim selects both TVD checks, and a monotone claim without `tvd` is refused.
- **Test edits.** Four existing tests change:
  - `properties_choose_the_checks` (`checks/tests.rs`): it asserts that M0's row selects
    exactly `Check::GENERIC` and that the row declared not monotone selects no maximum
    principle. With `tvd: true` on that row, both change;
  - `an_order_without_a_reference_fails` and
    `the_verdicts_fail_unsupported_orders_single_bits_and_nan` (`advection.rs`) move from order 2
    to order 3;
  - `a_monotone_second_order_claim_is_refused` (`checks/tests.rs`) gains the new fields in its
    `Properties` literal.

  M0's row in `combinations.rs` gains the new fields too: `tvd: true`, and the derived ceiling
  of order 1 that it has today.

  So the PR asks the code owner for `changes-tests` (ADR-0033, point 7).

### m0b-reference-rows

The rows of `reference::combinations::TABLE` for M0b's combinations, as open question 2 decides
them. Each row has a doc comment that derives its claims, as M0's row does:

- PLM rows with SSP-RK2 or SSP-RK3: formal order 2, not monotone, TVD for ν ≤ ½, periodic,
  with their own ceiling coefficients;
- PLM rows with forward Euler, if open question 2 picks (a): formal order 1, since the method
  is first order in time (the review measured a ratio of about 2.0), and TVD;
- donor cell with HLLE and forward Euler: order 1, monotone and TVD, as M0's row.

The rows fix the component names that the solver must use: `PLM minmod`, `PLM van Leer`,
`PLM MC`, `HLLE`, `SSP-RK2` and `SSP-RK3`. `the_m0_row_declares_order_one_monotone_periodic`
asserts one row, and `a_combination_without_a_row_fails` uses `HLLE` and `RK2` as names with no
row. Both change, so this PR also asks the code owner for `changes-tests`.

### m0b-plm

`kernels::limiter` (new): the `Limiter` trait, one function from (Δ⁻, Δ⁺) to a slope, and
`Minmod`, `VanLeer` and `MonotonizedCentral`. `kernels::reconstruct`: `Plm<L: Limiter>`, with
`GHOST_WIDTH` 2, along rows and across rows. The module doc leaves the across-rows stencil to
this task. Keep the face-centred form, with 4 rows: the cell-centred form would change the
contract of `Reconstruction::faces_across_rows` ("the face in the middle of `rows`") and its
caller in `crates/solver/src/time_loop.rs`, which writes one face row per call. That file is
outside this task. Update the module doc to say so. The
across-rows form must give the same bits as `faces_along_row`, or the reference's rotation
check fails. Donor cell's code does not change. Van Leer takes no product (see "Rules that
bite"), so it needs no rounding allowance and has no known limit in the subnormal range; its
known limit near overflow, where twice the smaller difference overflows, goes in
`kernels::limiter`'s module doc.

### m0b-hlle

`kernels::riemann`: `Hlle`, generic over `WaveSpeedBounds`, with the per-face `debug_assert!`s
and the per-row release flag of "Rules that bite". Test the formula with distinct bounds
through a test system like the existing `Misreported`. Antisymmetry under mirroring is exact,
since mirroring maps b⁺ to −b⁻ and b⁻ to −b⁺: the denominator b⁺ − b⁻ keeps its value and
the numerator's terms change sign exactly. So test it bit for bit. Test the degenerate fan
b⁺ = b⁻ = 0 too, and record the known limit of the magnitude check in the module doc (see
"Rules that bite"). Start only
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
  `KEY_COURANT` and the limit. The constant has no default, so every `impl Combination` states
  it: the test impls in `time_loop.rs`, and `ScaledDonorCellLlf` in
  `crates/solver/tests/restart.rs`, which is 1 like M0's.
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
  change, so `RESULTS_VERSION` stays: only a changed existing line bumps it (ADR-20261217-0324).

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
3. **δ for PLM with minmod.** With δ = 0.1, order 2 needs a finest-pair error ratio of at
   least 2^1.9 = 3.732. Minmod stays below that on every grid a test can afford. The review
   measured these ratios on the reference's protocol:

   | Integrator | 64/128 | 128/256 | 256/512 | 512/1024 |
   |---|---|---|---|---|
   | SSP-RK2 | 3.511 | 3.646 | | 3.668 |
   | SSP-RK3 | | 3.660 | 3.729 | 3.786 |

   MC passes: its ratio is 3.908 at 64/128. Van Leer has not been measured yet, and the reference
   session measures it.
   - (a) δ = 0.2 for minmod only, which needs a ratio of 2^1.8 = 3.482, on N = 64, 128, 256 for
     every order-2 row; MC and van Leer keep δ = 0.1;
   - (b) δ = 0.2 for every order-2 row;
   - (c) keep δ = 0.1, and drop minmod from the selectable set;
   - (d) keep δ = 0.1, and declare minmod's rows first order. Minmod is then checked less, and
     ADR-0042 calls a claim that is too low a review finding.

   Recommendation: (a). Minmod's ratio is 3.646 with SSP-RK2 and 3.660 with SSP-RK3 at 128/256,
   both well above 3.482. MC and van Leer stay as strict as M0. The new δ is a new threshold for
   a new check, which needs your approval in `thresholds.rs`, not a loosened one. The reference
   session confirms every row on its own controls before the rows land.
4. **Error ceilings for limited PLM.** One ceiling cannot serve minmod, van Leer and MC (see
   `m0b-reference-checks`). Fromm's term is derived, but no closed form was found for a limited
   scheme's error. thresholds.rs's module doc and ADR-0042, point 7, allow only derived
   thresholds.
   - (a) A policy ADR, in `m0b-reference-checks`'s PR, that amends ADR-0042, point 7. It would
     allow an order-2 ceiling of 1.5 times the error of `reference`'s own independent
     implementation of that row's scheme, recorded with its provenance, like the reference
     regression tier of ADR-0007.
   - (b) Derived ceilings only. Each limiter gets one where a derivation exists; minmod's
     one-sided modified equation looks tractable. A row without one runs no ceiling, so a
     "right order, wrong constant" bug in it goes uncaught.
   - (c) One derived ceiling for every limiter, from the least accurate one. The
     twice-the-dispersion self-test is then built on that limiter, so the ceiling catches only
     gross errors in MC and van Leer.

   Recommendation: (a). It keeps a tight ceiling per row, and the reference stays independent
   of `kernels`. The acceptance test `twice_each_limiters_error_fails_its_ceiling` assumes (a)
   or (b). Under (c) it becomes a test on that one limiter.
