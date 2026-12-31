# Plan M1: 1D Burgers

## Goal

M1 is the second equation system of ADR-0035's roadmap, and the first nonlinear one. Its row in
`docs/ARCHITECTURE.md` § 2 reads "Nonlinearity: a Riemann solution that is physical at a
transonic rarefaction, shocks with known speeds", and ADR-0042, point 2, names its anchor: the
exact Riemann solution and the Rankine–Hugoniot speeds. M1 adds:

- inviscid Burgers' equation as an equation system (ADR-0037, point 4: a new implementation of
  an existing extension point, so no ADR);
- its exact Riemann solver, the Godunov flux, which ADR-0036, point 1, lists ("exact solvers for
  advection and Burgers");
- a signed range of signal speeds per state in `WaveSpeedBounds`, which the M0b plan (Rules that
  bite) and `kernels::riemann`'s module doc ask M1 to add, so that HLLE's checks see a bound that
  is too narrow on one side;
- Burgers' references: its contract, the generic checks on it, exact cell averages of smooth and
  Riemann problems, and the checks against them (ADR-0007);
- the combinations that the configuration can select, each run against its row, and an example
  problem with its canonical problems in the determinism hash.

M1 reuses M0b's PLM, limiters, HLLE flux and SSP Runge–Kutta integrators unchanged: they are
generic over the system (ADR-0037). Only the checks on the fan, which HLLE shares with M0's
LLF, gain the signed range (`m1-signed-speeds`). It stays 1D along x, y or z, on one Cartesian
block with periodic boundaries (decision 2).

"Decisions", at the end, records the code owner's rulings on the draft's six open questions,
which the numbered decisions below cite.

**Out of scope:**

- outflow, which comes with M2 (decision 2), and the other boundary types;
- Roe's solver and an entropy fix (decision 3);
- manufactured solutions and the SymPy generator of ADR-0007: Burgers has no source term, and
  its smooth exact solution comes from the characteristics (below). They come with the first
  source term (`docs/ARCHITECTURE.md` § 7.2);
- viscous Burgers, Burgers in 2D or 3D, VL2, PPM and characteristic reconstruction;
- positivity mechanisms: Burgers has no positivity constraint.

LeVeque's *Finite Volume Methods for Hyperbolic Problems* (2002) is FVM, as in
`crates/reference/src/thresholds.rs`. Its section numbers below are from memory: each session
checks the ones it cites against the book, as ADR-0007 asks for Toro's tables.

## Numerics

ū is a cell average, Δx = 1/N and ν the Courant number, as in the M0 plan.

- **The system.** ∂u/∂t + ∂(½u²)/∂x = 0 for one scalar u (FVM ch. 11; Toro, *Riemann Solvers
  and Numerical Methods for Fluid Dynamics*, ch. 2). In the 3D data model the flux along every
  face normal is ½u², that is ∂u/∂t + ∇·(½u² (1, 1, 1)) = 0. The parameters are an empty struct,
  so the configuration has no key for a parameter of the equation, and the face frame leaves the
  state as it is, which makes the problem along y and z give the bits of the problem along x
  (ADR-0042, point 4). The
  alternative, a flux ½u² **b** with a direction **b** as a parameter, like advection's velocity,
  adds a key and buys nothing in 1D. The variable count is 1 (`docs/ARCHITECTURE.md` § 2).
- **Signal speeds.** The characteristic speed is u. `signal_speed_max` is |u|. The fan of the
  Riemann problem between u_L and u_R lies in [min(u_L, u_R), max(u_L, u_R)]: a shock moves at
  s = ½(u_L + u_R), between the two, and a rarefaction fills [u_L, u_R] (FVM ch. 11). So
  `WaveSpeedBounds` gives those two. They are guaranteed bounds, exact for a rarefaction; for a
  shock, whose fan is the single speed s, they are wider than the fan. A state's signed range is
  [u, u].
- **The exact Riemann solver** is Godunov's flux for a convex flux (FVM § 12.1–12.2):
  F = min f over [u_L, u_R] if u_L ≤ u_R, and max f over [u_R, u_L] if u_L > u_R. For f = ½u²:
  - u_L ≤ u_R, a rarefaction: f(u_L) if u_L ≥ 0, f(u_R) if u_R ≤ 0, and f(0) = 0 if
    u_L < 0 < u_R. The last case is the transonic rarefaction, where the solution at the face
    is the sonic state u = 0;
  - u_L > u_R, a shock at s = ½(u_L + u_R): f(u_L) if s > 0, f(u_R) if s < 0, and either if
    s = 0, where they are equal.

  Written so that F(u_L, u_R) = F(−u_R, −u_L) bit for bit, which the mirror check needs.
- **LLF and HLLE on Burgers** are M0's and M0b's generic solvers. At the transonic face
  u_L = −1, u_R = 1 both give −½: LLF is ½(½ + ½) − ½ · 1 · 2, and HLLE, with b⁺ = 1 and
  b⁻ = −1, is (½ + ½ − 2)/2. Both open the rarefaction. This is where Burgers exercises HLLE's
  b⁺b⁻ term, which advection never does (the M0b plan, Numerics). Burgers at rest, u_L = u_R = 0,
  is HLLE's degenerate fan b⁺ = b⁻ = 0, whose flux is ½(f(U_L) + f(U_R)) (`kernels::riemann`).
- **Roe's flux without an entropy fix** (Murman–Roe; Roe 1981) upwinds by the Roe speed
  ½(u_L + u_R). At u_L = −1, u_R = 1 that speed is 0 and the flux is ½ = f(u_L) = f(u_R), so the
  jump stays: a stationary expansion shock, which violates the entropy condition (FVM § 12.3).
  It is the negative control of the transonic check, written in `reference`'s tests
  (`m1-reference-exact`), and M1 has no Roe solver (decision 3).
- **Mirror symmetry.** If u(x, t) solves Burgers' equation, so does −u(1 − x, t). So Burgers'
  mirror check reflects the data about x = ½ and negates it, and expects the reflected, negated
  averages, bitwise. Advection's check reverses the speed instead; Burgers has none.
- **Time step.** Δt = ν Δx / s with s the largest |ū| of the state, as the solver already computes
  it (`solver::time_loop`, from `signal_speed_max`), so Δt changes from step to step. A state at
  rest everywhere has s = 0 and no finite time step, which the solver already refuses.
- **Courant limits.** The M0b plan gives 1 for donor cell with forward Euler and ½ for PLM, from
  advection's fixed speed. Burgers' fluxes depend on the states, through the speed
  max(|u_L|, |u_R|) of LLF and the bounds of HLLE, and those derivatives enter the incremental
  coefficients of Harten's lemma and the monotonicity of the update. So the monotone and TVD
  limits are derived again for each Burgers row (`m1-reference-rows`), and may come out below
  M0b's. Each Burgers combination declares the limit its row derives.

## The references

### Problems

All on [0, 1) with periodic boundaries, along x, y and z, with |ū| at most a few.

- **Smooth:** u₀(x) = c + b · 16 x²(1 − x)², M0's profile shifted and scaled, for example c = 1
  and b = ½, so that u lies in [1, 1.5] and has no sonic point. Its negation gives the other
  sign. It is run before the breaking time t_b = 1/max(−u₀′), 9/(8√3) ≈ 0.65 for that example.
  - **Exact cell averages without quadrature.** Along a characteristic, x = ξ + t u₀(ξ) and
    u = u₀(ξ), so with dx = (1 + t u₀′(ξ)) dξ, ∫ u dx over a cell is [U₀(ξ) + ½ t u₀(ξ)²]
    between the feet ξ_a and ξ_b of its edges, where U₀ is an antiderivative of u₀. Every term
    is a polynomial, so `reference` needs no `libm`, which it may not use (`thresholds.rs`).
  - **The wrap.** u moves right by up to 1.5 t, so at t = ¼ the feet of the cells near x = 0 lie
    below 0. The feet are taken on the periodic extension of u₀ over the whole line, and U₀ is
    the antiderivative of that extension, which is not periodic when the mean c̄ = ∫₀¹ u₀ is
    not 0: U₀(ξ + 1) = U₀(ξ) + c̄. With that, the closed form holds across the wrap.
  - **The feet** solve ξ + t u₀(ξ) = x, whose left side increases in ξ for t < t_b. Bisection
    finds them: a loop with a named iteration limit and an assertion that it converged
    (AGENTS.md, non-negotiable 1).
- **Riemann problems:** u_A on [0, ½) and u_B on [½, 1). Each has two waves, at x = ½ (u_A | u_B)
  and at x = 0 (u_B | u_A), and is exact until they meet. Inside a fan u = (x − x₀)/t, so every
  cell average is a closed form of a few operations.
  1. u_A = 2, u_B = 1: a shock at ½ moving at 3/2 and a rarefaction at 0 from 1 to 2, neither
     transonic. The waves meet at t = 1.
  2. u_A = −1, u_B = 1: a transonic rarefaction at ½ and a stationary shock at 0. The waves meet
     at t = ½. Its mirror is itself.
  3. u_A = 2, u_B = −1: a shock at ½ moving at ½, with states of both signs, and a transonic
     rarefaction at 0 from −1 to 2. The waves meet at t = 1/3. It is not symmetric, so it catches
     a sign-dependent bug that problem 2 hides.

  Run to t = ¼, before every meeting.

The published anchor (ADR-0007, point 3) is the closed-form Riemann solution of Burgers'
equation: the Rankine–Hugoniot speed s = ½(u_L + u_R) and the centred fan u = x/t (FVM ch. 11;
Toro ch. 2). `reference` checks its solution against both formulas at states where they are
exact in binary, and names the sections it used.

### Checks

What the generic checks become for Burgers (`m1-reference-contract`):

- finite, conservation, determinism and rotation: as for advection;
- mirror: reflect and negate (Numerics);
- maximum principle and total variation, selected by `tvd`, with margins derived again for the
  Burgers fluxes' roundings;
- wave-speed bound: in each step the scheme's bound is at least the largest |ū| of the state the
  step starts from;
- the step rule: each step but the last is ν Δx / max |ū| of the state it starts from, up to
  round-off from both sides, and the last is shortened to end at the time asked for;
- **what the contract gains for those two.** Today a scheme reports only the bound of its last
  step, and the checks never see its state between steps (`contract.rs`): with advection's
  constant speed, that is enough. Burgers' speed changes from step to step, so its contract
  gains one step: the scheme advances by one step of its own length, toward a time it is given.
  The checks read the averages before each step, and the bound it used and the time it reached
  after it;
- **entropy decay** (ADR-0007's invariants tier), selected by `monotone`: Σ ½ū² Δx does not grow
  by more than round-off. A monotone scheme satisfies a discrete entropy inequality for every
  convex entropy (Crandall and Majda 1980, Math. Comp. 34), and on a periodic grid the entropy
  fluxes cancel in the sum. No such theorem covers the TVD rows, so they do not select it.

The periodic boundary selects translation invariance for both systems (`checks::boundary_checks`).
It is written once over the contract: the run from the data moved by N/2 cells must give the
run's averages moved alike and its steps, bitwise. Advection also keeps its periodic check, a
pulse moved across x = 0 against its exact shift. Burgers gets no such check of its own, since
moved correctly below holds each Riemann problem against its exact solution, and each has a
wave at x = 0. `reference::burgers::checks` lists a Burgers row's generic and boundary checks,
and a test that runs a row runs them all, with the checks against the exact solution. They run
on the smooth profile, its negation and the three Riemann problems. An upwind flux depends on a
face's right state only where u < 0, and only the negation makes the flux at x = 0 depend on
its right state, so without it translation invariance misses a wrap that reads that state one
cell too far, ū₁ for ū₀. The Riemann problems hide such a wrap at x = 0. Problem 1 has positive
data there. Problem 2's standing shock takes its flux from the left state, since the problem is
its own mirror image, so ū_{N−1} = −ū₀, and ū₁ stays at least as near 0 as ū₀. Problem 3's
sonic point gives the flux 0 whatever non-negative right state it reads. In the run moved by
N/2 cells, x = 0 holds the data of x = ½, and they hide it there too. Problem 1 is positive
everywhere. Problem 2's sonic point gives the flux 0, since ū_{N−1} stays negative and ū₀ and
ū₁ positive. Problem 3's shock has a left state ū_{N−1} above 1, so its flux is ½ ū_{N−1}² for
every right state in [−1, 2], the range the run keeps.

What the checks against the exact solution test (`m1-reference-exact`), for every Burgers row:

- **moved correctly:** on each Riemann problem, the L1 distance to the exact averages is at most
  a fraction of the initial data's distance to them, derived by separation as M0's
  `MOVED_CORRECTLY_RATIO` is. A no-op has ratio 1;
- **the shock position:** the shocks of problems 1 and 3 lie at ½ + s t. The integral of ū over a
  window round the shock whose edges lie in the constant states gives the shock's position; a
  conservative, consistent scheme keeps it at the Rankine–Hugoniot position up to the flux that
  leaks through the window's edges. A non-conservative update (FVM § 12.9) and a wrong flux, such
  as u² for ½u², fail;
- **the transonic rarefaction opens:** on problems 2 and 3, the L1 distance to the exact
  averages over the fan, and a few cells round it, is at most a fraction of the distance of
  the unopened jump, derived by separation as the moved-correctly ratio is. Roe's flux without
  a fix keeps the jump, and fails;
- **order and error ceiling** on the smooth problem, at N = 64, 128 and 256 for the order-2 rows,
  as ADR-20261215-2128 has it for advection. The order-1 ceiling is derived in closed form
  (decision 4, `m1-reference-exact`). The order-2 ceilings are measured from `reference`'s own
  PLM control for Burgers, which ADR-20261215-2128 allows for any order-2 ceiling without a
  derivation. Its rule 6 (δ = 0.2 for minmod) applies to Burgers' minmod rows too. Three of its
  rules need saying for Burgers:
  - **One ceiling per row** (rule 1: "the row's scheme"): per limiter, Riemann solver and
    integrator, the 18 PLM rows of decision 1, each from the control with that row's flux. On
    advection LLF and HLLE give the same flux, so M0b's six, one per limiter and integrator,
    serve both. On the smooth problem u has one sign everywhere, so HLLE and the
    exact flux both give the upwind flux (½u_L² for u > 0, ½u_R² for u < 0), and LLF differs
    from it by −¼|Δu|Δu, O(Δx⁴) at PLM's face jumps of O(Δx²). The three share the leading
    error, but LLF's differs one order higher, which can move a rounded ceiling, so a ceiling
    pooled over the fluxes would read rule 1 only to leading order.
  - **The anchor** (rule 3) holds only where the scheme has a relative with a derived leading
    term. The Burgers controls reuse `checks::plm`'s slope and stage code with a Burgers flux,
    so advection's Fromm anchor still covers that shared code. The Burgers fluxes themselves
    are anchored by the derived order-1 ceiling (decision 4), which the donor-cell controls,
    sharing those fluxes, must meet. Under decision 4's fallback that anchor goes, and the
    fallback's policy ADR says so among its consequences. Fromm on Burgers may have a derived
    term too: along a characteristic, with J = 1 + t u₀′(ξ), u_x = u₀′/J and u_xx = u₀″/J³,
    and the higher derivatives are sums of powers of t over powers of J, which integrate in
    closed form over time. The session derives it if it can. If it
    cannot, rule 3 has no Burgers relative, and the Burgers-specific code of the PLM controls is
    anchored only through the donor-cell fluxes it shares.
  - **The re-measure** (rule 4): a test re-measures every Burgers ceiling from its control and
    compares it bitwise with its constant, as `measured_ceilings_match_their_controls` does for
    advection.

Each threshold is derived or falls under ADR-20261215-2128 (ADR-0042, point 7). Decisions 4 and
5 settle the two places where theory may not give one: the order-1 ceiling is derived, with a
measured fallback that needs a policy ADR, and the Riemann problems get derived checks only, with
no L1 ceiling and no rate bound.

## Rules that bite

- **Assertions (ADR-0004, ADR-0043).** Per-face checks are `debug_assert!`, and each is also
  asserted once per row in every build (ADR-20261215-1518, point 1): by a check of the row's
  values that covers it, or folded into the solver's per-row flag with `&` and no branch. The
  signed range adds to LLF's and HLLE's flag: lower ≤ each side's lower and upper ≥ each side's
  upper. The exact solver uses no bounds, so it has no fan to check; it folds into its flag
  Godunov's inequalities instead: with u_L ≤ u_R its flux is at most f(u_L) and f(u_R), and
  with u_L > u_R at least both (Numerics). They catch every wrong case at a shock, whose flux is
  the larger of the two, and a rarefaction's flux taken from the wrong side. They do not catch a
  rarefaction's flux at or below its bound, such as 0 where the rarefaction is not transonic, or
  the smaller of f(u_L) and f(u_R) where it is. Those fall to the unit tests of `m1-burgers`, which
  take every case, and to the reference checks that `m1-combinations` runs on every row: the
  smooth problem's error ceiling, whose faces all expand or compress without a sonic point, and
  the transonic check.
- **No allocation after init (ADR-0003).** `kernels` stays `no_std` without `alloc`. Burgers has
  one variable, so the pools M0 allocates serve it.
- **Determinism (ADR-0005).** Math only through `kernels::math`; min and max are there, and the
  exact solver needs nothing else. The mirror check is bitwise, so each solver is written
  symmetric under (u_L, u_R) → (−u_R, −u_L), as M0b's plan writes each limiter.
- **`reference` uses arithmetic only** (`thresholds.rs`'s module doc). The smooth problem is a
  polynomial for that reason. A threshold that needs a logarithm (the order-1 ceiling,
  decision 4) gets it as a correctly rounded constant tested with arithmetic, as
  `ERROR_RATIO_FIRST_ORDER` is.
- **Tolerances only in `thresholds.rs`** (ADR-0042, point 7). Kernel tests compare bits.
- **One named type per combination.** Tidy's `combination-listed` rule and
  `crates/solver/tests/advection_reference.rs` require it. The rule's message names that file
  only; once Burgers' combinations are wired in another file, `m1-combinations` files an issue
  for the message.

## Sessions

`m1-reference-contract`, `m1-reference-exact` and `m1-reference-rows` are references
(ADR-0007). Each is written by a session that claims no other task of this plan, and each merges
only with the maintainer's approval (`crates/reference/` is protected).

**What the references test.** They test the combinations that the solver can select, so
`m1-combinations` depends on `m1-reference-rows`. The kernel tasks `m1-signed-speeds` and
`m1-burgers` are units with their own tests, and run beside the references, as M0b's did.

## Order

```
m1-reference-contract ── m1-reference-exact ── m1-reference-rows
m0b-select ── m1-signed-speeds ── m1-burgers
m1-reference-rows, m1-burgers, m0b-no-alloc ── m1-combinations
m1-signed-speeds, m1-combinations, determinism-matrix ── outputs-checkpoint (outputs plan)
m1-combinations, determinism-matrix, outputs-checkpoint ── m1-example ── rustdoc-gate
```

- **M1 goes before `rustdoc-gate`** (decision 6), all of it since 12-17. That task of the
  strict-rust plan owns all of `crates`, so tidy's `task-owner-paths` rule needs every M1 task
  ordered before or after it. M1 first keeps the precedent that strict-rust's plan records for
  M0 ("Where the plans share a path, M0 goes first", 2026-12-05), which the M0b plan extended
  to M0b.
- **The `tasks.json` files hold that order** in four dependencies:
  - `rustdoc-gate`, in strict-rust's `tasks.json`, also depends on `m1-example` (on
    `m1-combinations` until 12-17);
  - `m1-reference-contract` depends on nothing;
  - `m1-signed-speeds` depends on `m0b-select`, which owns `restart.rs` too;
  - `m1-combinations` also depends on `m0b-no-alloc`, which owns `no_alloc_after_init.rs` too.
- **M1's references can start at once,** and its kernels once M0b's `m0b-select` merges.
  Until 12-17 `m1-example` came after `rustdoc-gate`, through `determinism-matrix`. Now
  `determinism-matrix` waits for nothing open and `rustdoc-gate` waits for it, so
  `rustdoc-gate` can wait for `m1-example` without a cycle. The cost is that every open task
  behind `rustdoc-gate` waits for all of M1, and for the outputs plan and the viewer's chain to
  its profile view:
  - strict-rust: `markdown-title`, `retag-style-guide` and `review-tag-ratchet`;
  - guardrails, through `review-tag-ratchet`: `usize-alias`, `recursion-cross-crate`,
    `glossary`, `tier-tag` and `floor-activation-count`;
  - tracking-view: `taskui-model`, `taskui-agent-driver`, `taskui-board` and `taskui-live`,
    and `lints-nightly-port`, through `recursion-cross-crate` and `taskui-live`;
  - viewer: `heatmap`, `scalars-view`, `reference-exact-public` and `producer-advection`, and
    the views after them.
- **`m1-example` also waits for `determinism-matrix`,** which owns `xtask/src/determinism.rs`
  too, and for the outputs plan's `outputs-checkpoint`, which owns it as well (below).
- **The viewer runs next to M1, and M1 never waits for the viewer** (Dave's 12-17 rulings). No
  task on the viewer's way to its profile view waits for an M1 task, and no M1 task waits for a
  viewer task (viewer plan, Order):
  - `m1-reference-exact` owns only its fallback's policy ADR in `docs/design`, not all of it,
    so `viewer-scaffold` no longer waits for it. The ADR's ID is the minute that
    `cargo xtask adr new` gives it, so the owner path holds `YYYYMMDD-HHMM` in its place:
    `docs/design/YYYYMMDD-HHMM-measured-order-one-ceilings.md`. If the task takes the
    fallback, its PR writes the real file name there, and `cargo xtask task check-pr` warns
    about that PR's ADR file and its edit to `tasks.json`, as expected (viewer plan, Order).
  - `rustdoc-gate` waits for the outputs plan's `ndf-crate`, `test-binaries` and
    `ndf-container` and the viewer plan's chain up to `profile-view`, instead of they for it,
    and for `m1-example` and the outputs plan's `outputs-cast`. No M1 task waits for it.
  - **`outputs-checkpoint` (outputs plan) comes before `m1-example`,** so that the example
    `burgers` writes `.ndf` from its first run and M1's runs show in the profile view during
    M1. It waits for `m1-signed-speeds` and `m1-combinations`, which own solver files it
    rewrites, and `m1-example` waits for it: the ruling accepts that serialisation. Through it
    `m1-example` waits for the outputs plan's `ndf-crate`, `test-binaries` and
    `ndf-container`, none of them a viewer task. `outputs-cast` comes after `m1-example`.
  - `ndf-crate` owns `crates/solver/src/config.rs` and the solver's `Cargo.toml` and
    `BUILD.bazel`, which no M1 task owns. It is ready first, so it needs no dependency
    (outputs plan, Order).
- Two lines run in parallel: the references, in series because they share `reference`'s files
  and each builds on the one before, and the kernels.

## Tasks

Acceptance tests are named `<crate>::<module or test file>::<test>`.

| Task | Protected paths | `changes-results` |
|---|---|---|
| `m1-reference-contract` | `crates/reference/` | no |
| `m1-reference-exact` | `crates/reference/`; under the fallback, its ADR in `docs/design/` | no |
| `m1-reference-rows` | `crates/reference/` | no |
| `m1-signed-speeds` | none | no: exact bounds pass the new checks, and no flux changes |
| `m1-burgers` | none | no |
| `m1-combinations` | none | no: new combinations, no existing output changes |
| `m1-example` | none | no: only new lines in `crates/solver/determinism.txt` (ADR-20261217-1026) |

### m1-reference-contract

Burgers' contract in `reference`, and the generic checks on it (The references, Checks).

- **The contract** (ADR-0042, point 1: one per system): a Burgers problem is an axis, a Courant
  number and the initial averages, with no speed. A scheme is set up from it, advances one step
  at a time toward a time it is given, in steps of ν Δx / max |ū|, and reports its averages, its
  cells along each axis, its steps, its time, and the bound its last step used (Checks: what
  the contract gains). Reuse the advection checks wherever they apply unchanged,
  whether by making them generic over the contract or by another route the session picks; a
  check that applies to both systems is not written twice.
- **The checks** of the list in "Checks", with `select` mapping Burgers' properties to them.
  `monotone` selects entropy decay for Burgers.
- **Margins.** Derive the conservation, maximum-principle and total-variation margins for the
  Burgers fluxes (LLF, HLLE, exact) and the PLM stages, as `CONSERVATION_CONSTANT` and
  `OVERSHOOT_CONSTANT` are derived, and the entropy margin. The Riemann solver now enters the
  roundings, where for advection it did not (`contract::Method`'s doc).
- **Controls.** In `reference`'s tests: Godunov's method for Burgers, written independently of
  `kernels`, passes every generic check its properties select. Each bad scheme fails the check
  it targets:
  - a scheme that reflects without negating fails the mirror check;
  - a wave-speed bound below max |ū| fails the bound;
  - a step longer than ν Δx / max |ū| fails the step rule;
  - an anti-diffusive scheme, such as LLF with its speed negated, fails entropy decay;
  - a non-conservative update fails conservation.
- **Existing tests** whose `Properties` literals or signatures change are edited openly. The PR
  asks the code owner for `changes-tests` (ADR-0033, point 7) only if `cargo xtask
  test-integrity` reports one of those edits.

### m1-reference-exact

`reference::burgers`: the exact cell averages of the smooth and Riemann problems, and the checks
against them (The references).

- **Exact averages,** with their rounding bound in `thresholds.rs`, derived as
  `EXACT_AVERAGE_ROUNDING` is. Self-tests: the averages conserve mass; they match the published
  formulas (the anchor); the bisection converges within its limit on every cell edge of every
  run, and a test makes it fail its assertion when given too few iterations; and the smooth
  problem's averages match a fine quadrature of the characteristic solution.
- **The checks** of "Checks": moved correctly, the shock position, the transonic rarefaction,
  order and error ceiling. The Riemann problems get those derived checks only, with no measured
  L1 ceiling and no rate bound (decision 5). Two of them are also public on averages, so that
  `m1-example`'s tests can apply them to the example's output: the transonic check, given one
  of the transonic Riemann problems' runs and the averages at its end time; and the error
  ceiling, given a Burgers row, one of the smooth problem's runs and the averages at its end
  time. A run is one that the checks themselves make (its profile, cells, Courant number and end
  time), since their thresholds are derived for those runs. Each compares the averages with the
  exact ones, under the thresholds the checks already use. Tests: the public transonic check
  fails a jump left in place, and the public error ceiling passes a control's averages at the
  end time and fails those of a wrong c or b.
- **The order-1 ceiling,** derived in closed form (decision 4). To leading order the
  error e of a first-order scheme obeys e_t + (u e)_x = Δx ∂x(β(u) u_x), with
  β(u) = ½(|u| − ν u²/U) and U = max |u₀|: the modified equation of upwind with forward Euler
  (FVM § 8.6, here with the nonlinear flux). LLF, HLLE and the exact solver share it where u > 0
  everywhere. Along a characteristic, with J = 1 + t u₀′(ξ), the product e J obeys
  ∂(e J)/∂t = J g, where g is the right-hand side, and that integrates to
  e J = Δx ∂ξ[β(u₀(ξ)) ln(1 + t u₀′(ξ))]. So ‖e(t)‖₁ = Δx · TV_ξ(β(u₀) ln(1 + t u₀′)), and the
  ceiling is 1.5 times it, as M0's is. For small t it is Δx t ‖(β(u₀) u₀′)′‖₁, M0's
  t D ‖u₀″‖₁ with a D that varies with u. The session checks the derivation, and tests it on
  its own donor-cell control, which must also fail the ceiling with twice the dissipation.
- **The fallback** (decision 4), only if the derivation does not survive this session or the
  code owner's review: each donor-cell row's ceiling is measured instead, 1.5 times the error of
  `reference`'s donor-cell control with that row's flux, recorded and re-measured as
  ADR-20261215-2128's rules 1 and 4 ask, and the PR adds a policy ADR
  (`cargo xtask adr new --policy measured-order-one-ceilings`) that extends ADR-20261215-2128
  to order 1, and writes its file name into the task's `owner_paths` (Order). Twice the
  dissipation must still fail the ceiling.
- **Positive controls,** written in `reference` independently of `kernels`: donor cell with LLF,
  HLLE and Godunov under forward Euler, and PLM with each limiter and each of the three fluxes
  under SSP-RK2 and SSP-RK3, the Burgers versions of `checks::plm`, which reuse its slope and
  stage code. Each passes every check its properties select.
- **The measured order-2 ceilings,** one per PLM row (Checks), from those controls, with
  their re-measure test (ADR-20261215-2128, rule 4).
- **Negative controls:** a no-op fails every moved-correctly check; a non-conservative update and
  a flux of u² fail the shock position; Roe's flux without an entropy fix (Numerics), written
  in `reference`'s tests independently of `kernels`, fails the transonic check (decision 3);
  twice the dissipation fails the ceiling.

### m1-reference-rows

The 21 Burgers rows of `reference::combinations::TABLE` (decision 1), each with a doc comment
that derives its claims:

- donor cell with forward Euler and each of LLF, HLLE and exact, 3 rows: formal order 1, and
  monotone and TVD only for the Courant number its derivation gives for that flux (Numerics,
  Courant limits);
- PLM with each limiter and each of the three Riemann solvers under SSP-RK2 or SSP-RK3, 18 rows:
  formal order 2, not monotone, TVD for the derived limit;
- the Courant limit of each row, which `m1-combinations` copies into `COURANT_MAX`. If a limit
  falls below the reference runs' ν = 0.45, the row either declares less or the Burgers runs get
  a Courant number of their own in `thresholds.rs`, derived like `COURANT_NUMBER`. The runs of
  `checks` and `reference::burgers` then read it, the derived order-1 ceilings are derived again
  at it (their β depends on ν), and the measured ceilings are measured again at it, which their
  re-measure test enforces (ADR-20261215-2128, rule 4); the task owns those files for that,
  after the two tasks that write them.

The rows fix the names the solver uses: `Burgers` for the system and `exact` for the exact
solver; the rest are M0b's. `every_m1_component_has_a_row` checks the Burgers rows as
`every_m0b_component_has_a_row` checks advection's: 21 rows, 6 uses of each limiter, 7 of each
Riemann solver and 9 of each SSP integrator, each combination once, and donor cell exactly
with forward Euler. Those tests and the two on the declared orders read the table only. So the
seven tests `every_burgers_row_of_*_holds_on_its_control`, one per method, run, for each Burgers
row, the positive control of `m1-reference-exact` with that row's scheme against every check that
the row's properties select: a row whose TVD or monotone claim its control breaks at the runs'
Courant number, as a wrongly derived limit would make it, fails before the solver exists.
`every_burgers_row_holds_on_its_control` checks that every Burgers row is of exactly one of their
methods. Two existing tests change. `every_m0b_component_has_a_row` asserts, over the whole
table, 14 rows, 4 uses of each limiter, 7 of HLLE, 6 of each SSP integrator and that every row is
advection: it comes to count the advection rows only, so its numbers stay and its advection
assertion holds. `a_combination_without_a_row_fails` uses `Burgers` as a system with no row: that
element of its array becomes a system that no row names. The PR asks the code owner for
`changes-tests` only if `cargo xtask test-integrity` reports these edits.

### m1-signed-speeds

`kernels::system`: `WaveSpeedBounds` gains the signed range of the signal speeds of one state,
in the face frame, as `SignalSpeeds`. Advection's is [a·n, a·n]. In `kernels::riemann`, LLF's
and HLLE's checks on the fan, the `debug_assert!`s and the per-row flag, gain lower ≤ each
side's lower and upper ≥ each side's upper, beside the magnitude check, which stays: it ties
the fan to `signal_speed_max`, which sets the time step, and the range does not. The
module doc's "Known limit of the checks on the fan" goes: a fan of [−3, 5] reported as [−1, 5]
now trips the flag. Every implementation of the trait states its range: advection, the test
system `Misreported` in `riemann.rs`, and `Scaled` in `crates/solver/tests/restart.rs`. No
default method.

### m1-burgers

`kernels::burgers` (new): Burgers' equation as an `EquationSystem` with `WaveSpeedBounds`
(Numerics), and `ExactBurgers`, its exact Riemann solver, as a `RiemannSolver<Burgers>`, which is
per system like HLLC (ADR-0037, point 2). Its state may be advection's `Scalar` or its own.
Tests compare bits:

- the flux is ½u² along every normal, and the bounds are min and max of the two states;
- the exact flux takes each case of Numerics: shocks moving right, left and not at all,
  rarefactions on either side, and the transonic rarefaction, whose flux is 0;
- the exact flux is consistent, F(u, u) = f(u), and F(u_L, u_R) = F(−u_R, −u_L) bitwise;
- LLF and HLLE on Burgers give the hand-computed −½ at u_L = −1, u_R = 1, and HLLE at rest
  gives 0.

### m1-combinations

- `solver::problem`: `Variables for Burgers`, and one named type per Burgers row of
  `m1-reference-rows`, each in `COMBINATIONS` with its row's `COURANT_MAX`.
- `crates/solver/tests/burgers_reference.rs` (new): the Burgers contract over the solver, as
  `advection_reference.rs` does advection's, and a test that runs every Burgers combination
  against its row. `advection_reference.rs` lists and runs every entry of `COMBINATIONS` today,
  both ways (`every_combination_of_the_solver_is_run_against_its_row`). After this task every
  entry is run against its row by exactly one of the two files, and the listing test keeps its
  strength: an entry that neither file runs fails, and so does one that both run, or a listed
  type that is not an entry. That edits the existing test, so the PR asks the code owner for
  `changes-tests` (ADR-0033, point 7) only if `cargo xtask test-integrity` reports the edit.
  It takes each row's checks from `reference::burgers::checks(&properties)`, its generic and
  boundary checks, so that the row's translation invariance runs too, and runs them on
  `reference::burgers::cases()`, with the checks against the exact solution.
- `crates/solver/tests/no_alloc_after_init.rs`: every Burgers combination steps without
  allocating after init.
- The PR reports the Burgers suite's time in CI. If it binds, the lever is ADR-0042's split
  gate (point 6), not fewer combinations (decision 1).
- File the issue for `combination-listed`'s message (Rules that bite).

### m1-example

- `crates/solver/examples/burgers.rs` (new): the example problem `burgers`. Its own keys choose
  the smooth profile u₀ = c + b · 16 x²(1 − x)² of The references, with c and b, or a two-state
  Riemann problem as in The references, with u_A and u_B; the `scheme.*` keys of `m0b-select`
  choose its combination. There are no defaults: every key is spelt out.
- **The problem lives in the library,** in `solver::burgers` (new): its keys, its profiles and
  its initial averages, as a `Problem`. The example's `main` only hands its
  combinations to `cli::main_compiled`, since the configuration chooses one. A
  test cannot import an example, and `#[path]` is forbidden (ADR-20261202-1021), so this is how
  the tests below run the example's own problem rather than a copy, as `commands.rs` runs its
  own problems in process.
- **Its tests,** in `crates/solver/tests/burgers_example.rs` (new), drive `solver::burgers`
  through `solver::cli::execute_compiled`:
  - a configuration that lacks one of its keys, each `scheme.*` key and each problem key in
    turn, or that adds an unknown one, is refused with a configuration error that names the
    key, and writes nothing;
  - two configurations of the smooth profile that differ only in their `scheme.*` keys run the
    two combinations they name, as the `combination` that their outputs' `.ndf` index records
    (ADR-20261217-0003; `outputs-checkpoint` comes first, Order);
  - the smooth canonical problem's configuration, which is one of `reference`'s smooth runs (its
    c, b, cells, Courant number and end time), reaches the exact solution: its last output
    passes its combination's row's error ceiling, which `m1-reference-exact` makes public on
    averages. A wrong c, b or shape, or a branch left unwritten, errs by O(1) against a ceiling
    of O(Δx), and fails;
  - each transonic canonical problem's configuration, which is one of `reference`'s runs of
    Riemann problem 2, opens the rarefaction: its last output passes the transonic check that
    `m1-reference-exact` makes public on averages, and the initial jump, left in place, fails
    it.
- **The determinism hash:** before this task, `xtask/src/determinism.rs` ran the example
  `advection` only (`cargo run --example advection`); now each canonical problem names its
  example. The task adds three canonical problems of the example `burgers`, which cover its new components: the smooth
  profile, as one of `reference`'s smooth runs, and the transonic Riemann problem 2
  (u_A = −1, u_B = 1), as one of its runs, once with the exact solver and once with HLLE, whose
  b⁺b⁻ term advection never hashes. The new lines go in
  `crates/solver/determinism.txt`, the existing ones must not change, and `RESULTS_VERSION` stays,
  since no existing line changes (ADR-20261217-0324); new lines alone need no `changes-results`
  (ADR-20261217-1026). `cargo xtask
  determinism`, which `ci` runs on every pull request, runs each canonical problem with the
  example it names, and a run that the example refuses fails it. Its test
  `each_canonical_problem_runs_with_the_example_it_names` checks, for each problem, that the
  command the run builds names that example. The command itself refuses a problem for which
  `crates/solver/examples/<name>.rs` does not exist, and the test checks that on a scratch tree:
  Bazel gives that test no crate's code. The hashes pin the bits, not their meaning: the tests of
  `burgers_example.rs` above check the last output of each of the three against `reference`, on
  copies of their configurations.
  Their earlier outputs and their scalars files are hashed, and checked by nothing else.

## Decisions

The code owner ruled on the six open questions of this plan's draft in
<https://github.com/namicfd/nami/pull/918#issuecomment-7790043942>. Each ruling took the
draft's recommendation.

1. **Combinations: M0b's rule applied to Burgers, 21 rows.** Donor cell with forward Euler and
   each of LLF, HLLE and exact (3), and PLM with each limiter and each Riemann solver under
   SSP-RK2 or SSP-RK3 (18) (`m1-reference-rows`, `m1-combinations`). Every component meets every
   other wherever the orders match, for named types and rows but no kernel code. If CI time
   binds, the lever is ADR-0042's split gate (point 6), not fewer combinations. Not taken: the
   exact solver with every reconstruction and integrator, and LLF and HLLE with donor cell only
   (9 rows), or each component once (6 rows).
2. **Boundaries: periodic only.** Every reference problem fits a periodic domain. Outflow comes
   with M2, where Sod and Toro's tests need it, and M2's plan designs ADR-0037's per-face
   dispatch with a system that has waves in both directions at once. Not taken: outflow in M1,
   about three tasks more (a ghost-fill kind, the dispatch with its configuration, and a
   reference check), for which Burgers is an awkward first test: whether a boundary is inflow
   or outflow depends on the sign of u.
3. **Entropy fix: no Roe solver in M1.** Roe's flux without a fix, written in `reference`'s
   tests (`m1-reference-exact`), is the negative control that the transonic check must fail.
   M1's solvers need no fix: LLF and HLLE are dissipative at the transonic rarefaction, and the
   exact solver takes the sonic value. `docs/ARCHITECTURE.md` § 3.1 puts Roe among the later
   methods. Not taken: Roe's solver with the Harten–Hyman entropy fix (Harten and Hyman 1983) as
   a per-system solver.
4. **The order-1 error ceiling on the smooth problem is derived** in closed form in
   `m1-reference-exact`: ‖e(t)‖₁ = Δx · TV_ξ(β(u₀) ln(1 + t u₀′)) to leading order, from the
   modified equation integrated along the characteristics. It needs no policy change; the
   logarithms become constants tested with arithmetic. If the derivation does not survive the
   reference session or the code owner's review, the fallback is a measured ceiling, 1.5 times
   the error of `reference`'s donor-cell control, with a policy ADR in that PR that extends
   ADR-20261215-2128 to order 1. Not taken: no order-1 ceiling for Burgers, which lets a "right
   order, wrong constant" bug, such as an LLF speed twice too large, pass.
5. **Riemann problem thresholds: derived checks only.** The moved-correctly and transonic
   ratios, derived by separation, and the shock position against Rankine–Hugoniot. No measured
   L1 ceiling and no rate bound on these problems. ADR-0007's exact-solutions tier names both;
   the smooth problem runs them. No derivation of a captured shock's L1 error is known to this
   plan: the discrete shock profile is a few cells wide, too narrow for the modified equation
   to describe it. And an upper bound on the error, such as Kuznetsov's O(Δx^½) for monotone
   schemes (Kuznetsov 1976), bounds no observed rate from below. The Riemann problems are there
   to catch wrong physics, a wrong shock speed or an entropy-violating solution, and the
   derived checks catch both. A wrong constant is the smooth problem's ceiling's job, and the
   kernels' unit tests compare every flux with hand-computed values. The known cost: a bug that
   only adds dissipation at discontinuities passes, as long as it stays under the separation
   ratios. Not taken: a measured L1 ceiling per row on each Riemann problem, through a policy
   ADR that extends ADR-20261215-2128 beyond the order-2 ceilings of smooth problems.
6. **Order: M1 goes before `rustdoc-gate`,** keeping the precedent that the milestone goes first
   where plans share a path (Order). M1's three references, the longest line and the one that
   waits for the code owner's reviews, can then start while M0b finishes, and its kernels after
   `m0b-select`. The open tasks of Order's list wait for M1: up to `m1-combinations` until
   12-17, and since then for all of it, `m1-example` included (Dave's rulings, Order).
   Order lists the four dependencies that hold it, one of them in strict-rust's `tasks.json`.
   Not taken: M1 after `rustdoc-gate`, which changes no other plan but starts
   no M1 task until M0b's last tasks and `rustdoc-gate` have merged.
