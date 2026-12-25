# Plan M3: 1D shallow water

## Goal

M3 is the fourth equation system of ADR-0035's roadmap, and the first with a source term. Its row
in `docs/ARCHITECTURE.md` § 2 reads "Source terms and well-balancing. Then a review of the
equation-system interface across all four systems, before it is frozen". M3 adds:

- the shallow water equations over a bed of variable height, as an equation system (ADR-0037,
  point 4: a new implementation of an existing extension point, so no ADR), with guaranteed bounds
  on the Riemann fan (ADR-0036, point 2);
- the source-term extension point that ADR-0037, point 2, lists and no code has yet: phase 5 of
  the step (ADR-0038);
- hydrostatic reconstruction (ADR-0036, point 1), which keeps a lake at rest, over M0's LLF and
  M0b's HLLE;
- shallow water's references: its contract, the exact Riemann solver anchored to published star
  states, the lake at rest, smooth waves, a steady flow over a bump and a wave on a uniform slope
  (ADR-0007), and the property `well_balanced` that ADR-0042, point 1, names;
- the combinations that the configuration can select, each run against its row, and an example
  problem whose canonical problems join the determinism hash;
- the review of the equation-system interface, whose output is an ADR that the maintainer accepts
  or rejects (ADR-0035, Enforcement).

M3 reuses donor cell, PLM with its three limiters, the SSP Runge–Kutta integrators, the outflow
boundary and the admissibility trait. It stays 1D, along x or y, on one Cartesian block that
covers the unit cube.

"Open questions", at the end, holds the questions to the code owner, each with its options.
All eight are decided and none is open: six as the plan recommended, question 2 with one more
reference, and question 8 with a sentence in ADR-0042. The plan is written to those decisions.

**Out of scope:**

- wet/dry fronts, which ADR-0035, point 3, defers, and with them bed steps that reach the surface
  (open question 4);
- HLLC for shallow water (open question 3);
- friction, rain and every source term but the bed's (open question 5);
- tuples of source terms (`docs/ARCHITECTURE.md` § 4(b)): they come with the second source term;
- source terms for the other systems, such as static gravity in Euler;
- a second active axis, which is M4.

## Numerics

Everything marked "prototype" below was measured with a throwaway Python script of the scheme
described here, which is not in the repository. Those numbers show that the plan's checks are
feasible. They are no thresholds: each task derives or measures its own.

- **The system.** Along the face normal, ∂U/∂t + ∂F(U)/∂x = S with U = (h, hu, hv, b),
  F = (hu, hu² + ½gh², huv, 0) and S = (0, −g h ∂b/∂x, 0, 0): the depth h, the normal and
  transverse velocities u and v, and the height b of the bed. The primitive state is (h, u, v, b).
  The parameter is g, spelt out in the configuration as `shallow.gravity`, positive and finite,
  with no default.
- **The bed is a variable of the state,** with zero flux and no source, so that it is constant in
  time (open question 1). Outputs, checkpoints and ghost fills then carry it with no new code, and
  PLM reconstructs it as it does every variable.
  - Both sides of a face get the same bed height (below), so the bed's flux is ±0 and its
    update changes nothing.
  - SSP-RK3's register combinations with weights such as ⅓ and ⅔ can move it by round-off. In the
    prototype, a constant moved by at most 2 ulps in 3000 steps and then stayed. So nothing holds
    the bed fixed by force, and the lake check bounds the drift.
- **Axes.** The velocity has two components, along x and y; z is the vertical. The face frame of
  an x face is (u, v), that of a y face (v, u): ADR-0037's cyclic order without the component
  along z. Init refuses an active z axis for this system (`m3-combinations`).
- **Admissible states** have h > 0, and every variable, u², v² and gh finite and gh > 0. Nothing
  raises a depth: a run that leaves the set stops (AGENTS.md, non-negotiable 8), through M2's
  per-row flag and backstop.
- **Signal speeds.** c = √(gh). A state's range is [u − c, u + c]; `signal_speed_max` is |u| + c.
- **Bounds on the fan.** The depth h* between the outer waves is the root of
  φ(h) = f_L(h) + f_R(h) + u_R − u_L, where f_K(h) is 2(√(gh) − √(gh_K)) for h ≤ h_K, a
  rarefaction, and (h − h_K) √(½g (h + h_K)/(h h_K)) above it, a shock. (x)₊ is max(x, 0).
  - **The two-rarefaction depth** h_RR = (2c_L + 2c_R + u_L − u_R)₊² / (16g) is at least h*
    (Muñoz-Moncayo, Quezada de Luna and Ketcheson, arXiv:2209.12235, Lemma 2.1; Toro, Müller and
    Siviglia, arXiv:2005.04898, Lemma 3). For a shock into a shallow state it is far too large:
    the speed it gives grows without limit as the depth ratio falls, while the exact one tends
    to 2c of the deep side.
  - **So the bound uses a chord,** as method TMSb of the latter paper does (its Theorem 5). φ is
    increasing and concave: each f_K is, on both branches, with the slope √(g/h_K) from both sides
    at h_K. With a the smaller of h_L and h_R, φ(a) ≥ 0 means two rarefactions, and ĥ = h_RR is
    exact. Otherwise the chord of φ from a to h_RR lies below φ, so its root
    ĥ = a − φ(a) (h_RR − a)/(φ(h_RR) − φ(a)) satisfies h* ≤ ĥ ≤ h_RR. The paper leaves out the
    proof of concavity (its Lemma 5), so the module doc gives it.
  - **Nearly equal states** make that quotient 0/0 in `f64`: φ(a) is a negative round-off and h_RR
    rounds to a. So the chord is used only where φ(a) < 0 and φ(h_RR) > 0 as computed, which makes
    the denominator positive, and ĥ = h_RR everywhere else. That is a bound too, not a clamp.
    Prototype: without the second condition, 12 % of 200 000 nearly equal pairs divide by zero.
  - Then λ⁻ = u_L − c_L √(½ĥ(ĥ + h_L))/h_L where ĥ > h_L, else u_L − c_L; λ⁺ mirrors it. As for
    Euler, the bounds are widened to hold both states' ranges: min(λ⁻, u_R − c_R) and
    max(λ⁺, u_L + c_L). Even a plain dam break needs that: its shock is slower than the deep
    side's u_L + c_L.
  - **Why not h_RR itself.** Prototype: with the dam break 0.001 | 1 at N = 32 and ν = 0.45, the
    step comes from the cells' |u| + c = 3.13 while h_RR bounds the fan by 18.7, so the face's
    Courant number is near 2.7 and LLF drives a depth negative in the first steps. The chord
    gives 5.31, the paper's 5.3080 (the exact shock is at 4.71), and every scheme stays
    positive. On 200 000 random pairs of states, with depth ratios down to 10⁻⁸ and speeds up to
    about c, the chord's bound stayed below twice the larger |u| + c of the pair. That factor is
    an observation, not a proof.
  - The bound is guaranteed in `f64`, as Euler's is: each operation is rounded away from the fan
    (`crates/kernels/src/shallow_water.rs`, Rounding). It needs `math::sqrt` and arithmetic, and no
    other function.
- **Hydrostatic reconstruction** (Audusse, Bouchut, Bristeau, Klein and Perthame, SIAM J. Sci.
  Comput. 25, 2004; equations 2.8 to 2.14 and 3.1 to 3.9). At a face with states L and R:
  - b* = max(b_L, b_R), and h*_K = h_K − (b* − b_K) for K = L, R;
  - the numerical flux is LLF's or HLLE's between (h*_L, u_L, v_L, b*) and (h*_R, u_R, v_R, b*).
    It is one flux per face, shared by its two cells, so mass is conserved exactly.
  - Audusse et al. take h* = max(0, h − (b* − b)), which handles a bed step that rises above the
    water. That maximum is a silent clamp in the sense of non-negotiable 8, and the case is a dry
    front. So a face with h*_K ≤ 0 fails the row's flag, and the run stops (open question 4).
  - **Such a face never reaches the inner solver.** Where h*_K < 0, √(gh*_K) would panic with its
    own message before the flag is returned: `math::sqrt` asserts in every build that its argument
    is not negative. Where h*_K = 0 the square root passes, but a zero depth is not admissible. For
    both, `Hydrostatic` returns a zero flux with the flag false. It has no `debug_assert!` on h*, so
    that every build stops with the same message.
  - **The message** is the row's, `RowChecksFailed` in `time_loop.rs`, which names the sweep, the
    row, the cell above the first face that failed, and one of three causes (`FaceFailure`): no
    finite bounds on the waves, a flux that is not finite, or another check. For the last it gives
    two examples, a wave-speed bound and the states between the waves, so `m3-combinations` adds a
    bed step that reaches the water's surface.
- **The source term** of a cell, with its states "lo" and "hi" at its low and high face and the
  h* of its own side of those faces, enters the momentum only:

  S = (½g h*²_hi − ½g h*²_lo) − ½g(h_hi + h_lo)((h_hi + b_hi) − (h_lo + b_lo)).

  This is the sum of Audusse et al.'s interface and centred terms (their 2.14 and the second-order
  S_c), written with the surface level h + b.
  - **At rest** the second term is zero, and the first is the difference of the two faces' fluxes
    ½gh*². S is in units of a flux difference, and the update multiplies it by the same factor
    βΔt/Δx as the flux difference. **Each pressure ½gh*² is computed and rounded exactly as the
    physical flux computes it,** and only then subtracted: ½g(h*²_hi − h*²_lo) rounds
    differently, and leaves a momentum of round-off. With that, donor cell keeps the lake bit for
    bit where h + b and h* are exact in `f64`, g = 9.8 included; elsewhere rounding moves it
    (Checks).
  - **On a flat bed** h* = h, and S is zero for donor cell and round-off for PLM.
- **PLM** reconstructs h, u, v and b. At rest the slopes of h and b are opposite, because every
  limiter is an odd function, so h + b keeps its level at the faces up to rounding. Audusse et al.
  reconstruct h and h + b, for the sake of wet/dry fronts, which M3 does not have.
- **Mirror symmetry.** (h, u, v, b)(x, t) → (h, −u, v, b)(1 − x, t) maps solutions to solutions,
  and S changes sign with hu. The scheme is written so that this holds bitwise, as Euler's is.
- **Time step.** Δt = ν Δx / s with s the largest |u| + c over the cells. Since h*_K ≤ h_K, the
  hydrostatic step raises neither state's own |u| + c, and it needs no stricter CFL condition than
  the inner solver (Audusse et al., Proposition 2.2, for the first-order scheme). The bound on the
  fan between two states can exceed both, at a jump in h* as at one in h. The references run at
  ν = 0.45.

## The references

### Problems

g = 9.8, as in the anchor's table. The Riemann problems have a flat bed b = 0 on [0, 1] with
outflow boundaries. The others are periodic, but for the wave on a slope.

| Problem | Left: h, u | Right: h, u | x₀ | t | What it has |
|---|---|---|---|---|---|
| Dam break | 1, 0 | 0.7, 0 | 0.5 | 0.1 | a rarefaction and a shock |
| Near-dry bore | 0.001, 0 | 1, 0 | 0.6 | 0.08 | a strong shock moving left, a sonic point |
| Two shocks | 1, 3 | 0.5, 0 | 0.4 | 0.1 | two shocks |
| Two rarefactions | 1, −5 | 1, 5 | 0.5 | 0.05 | a shallow middle, h* ≈ 0.04 |
| Sheared dam break | dam break, v = ½ | dam break, v = −¼ | 0.5 | 0.1 | a jump in v |

- **Lake at rest:** u = v = 0 and h + b uniform, once over a smooth bump and once over a bed with
  a step, both submerged.
- **Shear wave:** h = 1/g (so c = 1), u = ½, flat bed, and v M0's profile 16x²(1 − x)², advected
  unchanged at speed u; to t = ¼.
- **Simple wave:** c₀ = 1 + a · 16x²(1 − x)² with a = ⅛, u₀ = 2(c₀ − 1) and h₀ = c₀²/g, so that
  u − 2c is uniform. Characteristics move at 3c − 2, and their feet come from M1's bisection. It
  breaks at t = 1/(3a · 16/(3√3)) ≈ 0.87 and runs to t = ¼.
- **Steady flow over a bump:** the flow hu = q, h = h₀(1 − ¼ · 16x²(1 − x)²), v = 0, and b from
  Bernoulli's relation u²/2 + g(h + b) = const (SWASHES, arXiv:1110.0288, equation 8; choosing h
  and solving for b is its inverse method, § 3.2). With h₀ = 1/g and q = 0.3 h₀ it is subcritical
  everywhere, with a Froude number of at most 0.3/0.75^1.5 ≈ 0.462. To t = ¼.
- **Wave on a uniform slope** (open question 2): the simple wave over the bed b = s(1 − x) with
  gs = 2, to t = ⅛, with outflow boundaries and checked in a window only.
  - **It is exact.** Let H(X, t) and U(X, t) solve the equations on a flat bed, and set
    X = x − ½gst², h = H(X, t) and u = U(X, t) + gst. Then ∂h/∂t + ∂(hu)/∂x is the flat bed's
    mass equation at X, since ∂X/∂t = −gst cancels the advection by gst. In the same way
    ∂u/∂t + u ∂u/∂x + g ∂h/∂x is the flat bed's velocity equation plus gs, which is −g ∂b/∂x. The
    solution is smooth, so its conserved form holds too.
  - **It moves.** By t = ⅛ the slope has added gst = ¼ to the velocity and shifted the wave by
    ½gst² = 1/64, on top of the wave's own motion. The profile is continued periodically for the
    exact averages, which come from the simple wave's; b's are exact, since b is linear.
  - **The window is ¼ ≤ x ≤ ¾.** Neither boundary is exact there: an outflow ghost cell copies the
    bed next to it, so the slope stops at the face. No characteristic of the solution is faster than
    1.625, so none from a boundary passes x = 0.204 or 1 − 0.204 by t = ⅛. The scheme's own
    signals are faster but decay: the prototype compared the run with one on [−½, 3/2], and at
    N = 128 and 256 the boundaries changed the window's error by less than 2 % of itself. At
    N = 64 it was up to 8 %.

**The anchor** (ADR-0007, point 3) is Toro, Müller and Siviglia, *Bounds for wave speeds in the
Riemann problem*, 2020, arXiv:2005.04898, Table 10: the star depth and velocity of five tests at
g = 9.8. The planner solved all five from the data in the paper:

| Test | h_L, u_L, h_R, u_R | h* solved | h* printed | u* solved | u* printed |
|---|---|---|---|---|---|
| 1 | 1, 0, 0.7, 0 | 0.843087 | 0.8430 | 0.512163 | 0.5121 |
| 2 | 0.001, 0, 1, 0 | 0.066830 | 0.0668 | −4.642433 | −4.6424 |
| 3 | 1, 3, 0.5, 0 | 1.167107 | 1.1671 | 2.495945 | 2.4959 |
| 4 | 1, 100, 0.5, 0 | 19.083932 | 19.0839 | 58.934100 | 58.9340 |
| 5 | 1, −5, 1, 5 | 0.040564 | 0.0406 | 0 | 0 |

**The table does not round consistently.** Test 1's exact values round to 0.8431 and 0.5122, and
test 4's velocity to 58.9341. So "to the printed digits" becomes: a solved value lies within one
unit of the last printed digit. That holds for every h* and u* of the table but test 4's u*, which
is off by 1.003 units.

- **The anchor is** the nine other values, and the exact outer wave speeds S_L and S_R of all five
  tests, printed to four decimals in the paper's Tables 12 and 11. The planner's ten speeds agree
  to 0.51 units or better, test 4's 56.6632 and 60.5197 included, and those two depend on its u*
  only through h*.
- **Test 4's printed u* is left out by name,** with this reason in the test, instead of a wider
  tolerance for all.
- As a second source for test 1, its star state satisfies Stoker's polynomial for the dam break as
  SWASHES § 4.1.1 prints it.

Tests 1, 2, 3 and 5 are also runs; test 4 anchors the solver only.

**The exact solver** follows M2's `reference::euler`: arithmetic only, the root of φ and square
roots by iterations with named limits and asserted convergence. Inside a rarefaction c is linear in
x/t and h is c²/g, so the cell averages over a fan are integrals of polynomials.

### Checks

From `m3-reference-contract`:

- **finite, determinism, admissible, wave-speed bound and step rule,** as M2's checks have them,
  with |u| + √(gh);
- **rotation** between x and y only, since z is the vertical (question 8), and **mirror** with
  u negated and the bed reflected, from a state with u ≠ 0 over a bed that is not symmetric;
- **conservation** of h and hv on every run but the wave on a slope, whose state at the boundaries
  is not constant, and of hu on a flat bed only, since the bed exerts a force. The bed keeps its
  values up to round-off. The margins count the source's rounding;
- **lake at rest,** for every row that declares `well_balanced`: |hu| and |h + b − η₀| stay below
  a rounding bound that the session derives, as a number of units 2⁻⁵³ per step times the steps
  taken. ADR-0007's table asks for "exact or a few ULP"; `m3-reference-contract` edits it to a few
  ULP a step for the lake (open question 2). Prototype: over 2 beds, 3 water levels, 3 grids and
  every scheme of the rows, |hu|/√g and |h + b − η₀| stayed within 2 units of 2⁻⁵³ per step taken,
  with h + b ≤ 1.
  A centred source without the hydrostatic step gives |hu|/√g = 0.016 at N = 64, some 10¹⁴ units.

From `m3-reference-riemann`, for every row, derived as M2's are. No Riemann problem has an L1 error
ceiling or a rate bound, although ADR-0007's table names both for the dam break (question 7):

- **moved correctly** on every Riemann problem. Prototype: the L1 distance to the exact averages is
  at most 0.27 of the initial data's at N = 32, over every problem and scheme;
- **the shock position** from h and from hu, of the shock that moves right in the dam break and in
  the two shocks. Prototype, donor cell: within 0.3 cells. The left shock of the two shocks is not
  checked: at N = 64 and 128 a prototype put it 0.9 to 1.2 cells off from h, and more from hu, whose
  jump there is small. Nor is the near-dry bore's, which moves left: the state behind it is only
  0.07 wide, 4.5 cells at N = 64, so donor cell smears it, and the prototype put the shock 2.1 to
  2.7 cells off from h there and further at N = 128 and 256. "Moved correctly" covers both
  problems, and the mirror check, which compares bits, covers a scheme that treats shocks to the
  left differently;
- **outflow:** the dam break and its mirror image, run past the times their waves leave.
  Prototype at t = ¼: 0.013 of the initial distance, against 0.24 with a reflecting face.

From `m3-reference-smooth` on the flat-bed waves, and `m3-reference-bed` on the two problems over a
bed, at N = 64, 128 and 256:

- **observed order** on the shear wave, the simple wave, the steady flow and the wave on a slope,
  for every row. On the slope, the L1 error sums the cells of the window only;
- **error ceilings:** derived for order 1 on the shear wave, where v obeys an advection equation
  with diffusion ½Δx(D − νu²/(|u| + c)) with D = |u| + c for LLF and max(|u|, c) for HLLE;
  measured for order 2 on all four, by ADR-20261215-2128. Prototype at N = 256: donor cell's
  error is within 2 % of the derived one for both fluxes. On the shear wave the finest pair's
  error ratio is 3.62 or more for minmod, above `ERROR_RATIO_SECOND_ORDER_MINMOD` = 3.482, and
  4.12 or more for van Leer and MC. At t = 1 minmod's margin almost vanishes, hence t = ¼. On the
  slope it is 1.99 or more for donor cell, 3.66 or more for minmod, and 4.05 or more for van Leer
  and MC;
- **the anchor of the measured ceilings** (ADR-20261215-2128, rule 3) is Fromm's scheme on the shear
  wave: the same control code with the unlimited central slope, held within a factor of 1.5 either
  way of its derived leading error. That is tuΔx²(1/12 + μ²/6)‖v₀‴‖₁ for SSP-RK2, with
  μ = νu/(|u| + c), and tuΔx²‖v₀‴‖₁/12 for SSP-RK3, as for M0b's advection: v is advected at speed
  u, and the flux's dissipation enters only at Δx³. Prototype: 1.00 to 1.13 times the derived error
  for both fluxes and integrators at N = 64 to 256. For the simple wave, the steady flow and the
  wave on a slope no derived term is known, so the anchor covers only the code that their controls
  share with the shear wave's. The PRs that record their ceilings say so.

**What each source check can and cannot see.**

| Wrong source | Lake at rest | Steady flow | Wave on a slope |
|---|---|---|---|
| none | fails | fails: the error does not shrink with N | fails: the error does not shrink |
| centred, not well balanced | fails | passes: it still converges | not relied on |
| kept from a step's first stage | passes | passes | fails for order 2 |

The lake and the steady flow are steady, and ADR-0007 does not accept steady checks alone. The wave
on a slope is the one that moves over a bed. Prototype: with the source of the first stage used in
every stage, the finest pair's error ratio on the slope falls to 2.6 or less for every limiter with
SSP-RK2 and SSP-RK3, below minmod's 3.482, while the steady flow's ratio and the lake's bound do
not notice. `m3-source-terms` also tests that error directly, in one step.

## Rules that bite

- **No silent floors or clamps (non-negotiable 8).** No max(0, h*), no least depth, no velocity set
  to zero in shallow water.
- **Assertions (ADR-0004, ADR-20261215-1518).** The hydrostatic solver's checks, h*_L > 0 and
  h*_R > 0, join the inner solver's in the row's flag. The source has a flag of its own.
- **Determinism (ADR-0005).** Existing combinations have no source term, so phase 5 does not run
  for them and their bits stay. The hash's existing lines show it.
- **No allocation after init (ADR-0003).** The pool of source values is allocated in init, and
  only for a combination that has a source, so the memory of the others does not grow.
- **`reference` uses arithmetic only,** and tolerances live only in `thresholds.rs`.
- **One named type per combination,** listed in `COMBINATIONS` (tidy's `combination-listed`).

## Sessions

The five `m3-reference-*` tasks are references (ADR-0007): a session that claims one claims no
other task of this plan but a reference. Each merges only with the maintainer's approval, since
`crates/reference/` is protected. The kernel and solver tasks never edit `crates/reference/`.

`m3-interface-review` goes to a session that wrote none of the plan's code.

## Order

```
m2-reference-rows ── m3-reference-contract ── m3-reference-riemann ── m3-reference-smooth
m3-reference-smooth ── m3-reference-bed ── m3-reference-rows
m2-euler ── m3-shallow-water
m3-shallow-water, m2-combinations ── m3-source-terms ── m3-hydrostatic
m3-reference-rows, m3-hydrostatic ── m3-combinations
m3-combinations, m2-example ── m3-example
m3-combinations ── m3-interface-review
```

- **The references** run in series: they share `reference`'s files. They follow
  `m2-reference-rows`, the last M2 task that owns those files, which is on `main`, so
  `m3-reference-contract` can start at once.
- **`m3-shallow-water`** needs only `m2-euler`, which is on `main`, so it can start at once too.
- **`m3-source-terms`** follows `m2-combinations`, which owns `problem.rs` and `time_loop.rs`, and
  `m3-shallow-water`, with which it shares `crates/kernels/src/lib.rs`.
- **`m3-combinations`** needs the rows it runs against: references land before the feature.
- **`m3-example`** follows `m2-example`, with which it shares `cli.rs`, the determinism files and
  the root `BUILD.bazel`.
- Two lines run in parallel: the references, and the kernels with the source-term point.

## Tasks

Acceptance tests are named `<crate>::<module or test file>::<test>`. Every PR needs the reviewer
app's approval; the table names what it needs beyond that.

| Task | Code owner's approval | Label |
|---|---|---|
| `m3-reference-contract` | yes: `crates/reference/`, ADR-0007 and ADR-0042 | none |
| `m3-reference-riemann` | yes: `crates/reference/` | none |
| `m3-reference-smooth` | yes: `crates/reference/` | none |
| `m3-reference-bed` | yes: `crates/reference/` | none |
| `m3-reference-rows` | yes: `crates/reference/` | none |
| `m3-shallow-water` | no | none |
| `m3-source-terms` | no | none: existing results keep their bits |
| `m3-hydrostatic` | no | none |
| `m3-combinations` | no | none: new combinations only |
| `m3-example` | no | none: new hash lines only (ADR-20261217-1026) |
| `m3-interface-review` | yes: a policy ADR in `docs/design/` | none |

A task that edits an existing test asks for `changes-tests` only if `cargo xtask test-integrity`
reports the edit.

### m3-reference-contract

Shallow water's contract in `reference`, and the generic checks on it.

- `System::ShallowWater`, displayed as `Shallow`, the system's name in the rows
  (`m3-reference-rows`), and a problem: an axis (x or y), a Courant number, g, the boundaries and
  the initial averages of h, hu, hv and b. The scheme advances step by step as `EulerScheme` does.
  Reuse the shared checks; write none twice.
- The checks of "Checks", first list, and `well_balanced` in `Properties`, `false` in every
  existing row. The property selects the lake's check; a row of another system that claims it is
  refused.
- The derived margins: conservation with the source's rounding, and the lake's units per step.
- **The policy edits,** in place (ADR-20261222-1352): those of the answer to question 2 and of
  option (b) of question 8. This task makes no others:
  - ADR-0007's row on invariants: the lake at rest to a few ULP a step. Every other invariant of
    that row keeps "exact or a few ULP";
  - ADR-0042, point 2: the steady flow over a bump and the wave on a uniform slope as anchors of
    shallow water's source term. SymPy's manufactured solutions stay the anchor of the others;
  - ADR-0042, point 4: a sentence that records that shallow water is rotated between x and y only,
    since z is its vertical (question 8).

  `docs/ARCHITECTURE.md` § 7.2 is updated to match. The code owner's answers are not their approval:
  this task's PR still waits for it.
- **The contract carries what the later references need:** a bed that is not flat with outflow
  boundaries, and an L1 error over a window of whole cells.
- **Positive control,** independent of `kernels`: donor cell with Rusanov's flux, hydrostatic
  reconstruction, the source and forward Euler.
- **Negative controls:** no source, and a centred one, −g h̄ Δb, each fail the lake; a scheme that
  takes the x velocity as normal along y fails rotation; a mirror that does not negate u, and one
  that does not reflect the bed, each fail the mirror check; a bound without c fails the wave-speed
  bound; a scheme that updates h and u in place of h and hu fails conservation; a negative depth
  fails admissibility.

### m3-reference-riemann

`reference::shallow_water`: the exact solver, the exact averages of the five Riemann problems, and
the checks "moved correctly", shock position and outflow.

- Self-tests: the anchor's star states and outer wave speeds, as "The anchor" says; Stoker's
  polynomial at test 1; the iterations converge within their limits and fail their assertions with
  too few; averages match a quadrature of the sampled solution and conserve each total.
- **Positive controls:** donor cell with LLF and with HLLE over the chord's bound, and with
  Godunov's flux from the exact solver, on every problem. **If a control's depth is not positive
  on a problem,** the session stops and reports it: the decision on open question 4 may then have
  to be asked again.
- **Negative controls:** a no-op fails every moved-correctly check; a control with g halved in its
  flux fails the shock position; reflecting ghost cells at either face alone fail outflow.
- The moved-correctly check is also public on averages, for `m3-example`, as Euler's is.

### m3-reference-smooth

The two waves over a flat bed, shear and simple: exact averages, observed order and ceilings.

- **Positive controls:** the donor-cell controls, and PLM with each limiter and each of LLF and
  HLLE under SSP-RK2 and SSP-RK3.
- **Fromm's anchor** of the measured ceilings on the shear wave, with the derivation in the doc
  comments of its constants (Checks).
- **Negative controls:** twice the dissipation fails each order-1 ceiling; g halved in the flux
  fails the simple wave's ceilings.
- The error ceiling is also public on averages, for `m3-example`.

### m3-reference-bed

The two exact solutions over a bed that is not flat, which anchor the source term: the steady flow
over a bump and the wave on a uniform slope (Problems). Exact averages, observed order and measured
order-2 ceilings, on the controls of `m3-reference-smooth`.

- The steady flow's averages of b hold h⁻², which is not a polynomial. The session takes them from
  a quadrature with a derived error, below the rounding of the runs.
- **The wave on a slope** takes its averages from the simple wave's, shifted by ½gst², with gst · h
  added to hu. Self-tests: they match a quadrature of the solution that Problems states; that
  solution satisfies the two balance laws over a cell and a time interval, up to the quadrature's
  error; and the window lies beyond the reach of every characteristic from a boundary.
- **The window's margin.** The session measures again, on its controls, what the boundaries add to
  the window's error, against a run on a domain twice as wide. **If it is more than a tenth of the
  error at N = 128 or 256,** the session stops and reports it: the window or the end time must then
  change, not the ceiling.
- **Negative controls:** no source fails the order of both problems; a source kept from the first
  stage of a step fails the order of the wave on a slope for a PLM control.

### m3-reference-rows

The 14 shallow water rows of `reference::combinations::TABLE`, each with a doc comment that derives
its claims:

- donor cell with forward Euler and each of `hydrostatic LLF` and `hydrostatic HLLE`, 2 rows of
  formal order 1; PLM with each limiter, each of the two solvers and each of SSP-RK2 and SSP-RK3,
  12 rows of formal order 2;
- every row: `well_balanced`, neither `tvd` nor `monotone`, the boundaries `periodic` and
  `outflow`, and the Courant limit that its derivation on the linearised system gives, as M2's.

**The rows' names are fixed here,** because existing tests compare them with other files:

- `system` is `Shallow`, not `shallow water`.
  `the_canonical_set_covers_the_components_of_the_other_systems` in `xtask/src/determinism.rs`
  finds a canonical problem's row by the system's name in lower case, which must be the example's
  name, `shallow` (`m3-example`). `every_m3_component_has_a_row` asserts it;
- `riemann_solver` is `hydrostatic LLF` or `hydrostatic HLLE`, and the other components keep the
  names of the other systems' rows.

`every_m2_component_has_a_row` asserts the length of the whole table, 56 today, so this task
raises it by the 14 rows.

There are no rows without the hydrostatic step: on a flat bed it changes nothing, and over a
variable bed plain LLF or HLLE is wrong.

### m3-shallow-water

`kernels::shallow_water` (new): the system, its face frame, `WaveSpeedBounds` with the chord's
bound, and `AdmissibleStates` (Numerics). It has no source yet. The module doc derives the bound,
with the concavity of φ.

The face frame asserts that the direction is x or y. The tests compare bits where the values are
dyadic. The bounds hold the outer wave speeds S_L and S_R that Tables 12 and 11 print for the
anchor's five tests: lower ≤ S_L + 0.00005 and upper ≥ S_R − 0.00005, since the table rounds some
speeds outward. Before the widening of Numerics, the bounds are the paper's TMSb values for tests
1, 2 and 5.
**The printed TMSb values of tests 3 and 4 do not follow from the paper's own Theorem 5,** which
gives −0.5284 and 4.3776, and 55.8813 and 61.6253, so no test compares with them.

A test of the chord's degenerate case asserts on the depth ĥ itself: it is finite, and between the
smaller depth and h_RR up to rounding, on a pair of states for which the test also asserts that the
unguarded denominator is 0, such as h_L = h_R = 1, u_L = 1.4667e−16 and u_R = 0. The bounds alone
would hide a NaN, since `ĥ > h_L` is then false.

### m3-source-terms

The extension point (ADR-0037, point 2; ADR-0038, phase 5). An empty implementation keeps every
existing combination as it is.

- `kernels::source` (new): a trait `SourceTerm<E>` whose function takes the states at both sides of
  a cell's low and high faces and the system's parameters, and returns the source of the cell in
  units of a flux difference, with a flag; and `NoSource`, which the solver recognises by an
  associated constant and skips. The source's sign is that of the right-hand side.
- `solver::problem`: `Combination::Source`, `NoSource` in all existing combinations.
- `solver::time_loop`: phase 2 also evaluates the source of each cell of a block, while the
  block's face states are in the scratch arrays, into a pool of its own. Phase 5, after the flux
  update, adds it times the factor βΔt/Δx of that update. The coordinates own that factor, hence
  `coordinates.rs` and `update.rs` in the owner paths. The row's flag is asserted in every build.
- **Tests,** with a test-local system and source: the source in one step matches hand-computed
  values. One SSP-RK2 step of the decay S = −k·u gives 1 − z + z²/2, which a source kept from the
  first stage does not. A failed flag stops the run at its row. A combination without a source
  allocates what it does today.

Every existing implementation of `Combination`, in `time_loop.rs`'s tests and in three test files,
gets its `Source`: `boundaries.rs`, `restart.rs` and `euler_reference.rs`, whose implementation came
with `m2-combinations` and which is not in the owner paths. The existing determinism lines must not
change.

### m3-hydrostatic

In `kernels::shallow_water::hydrostatic` (new): `Hydrostatic<R>`, a
`RiemannSolver<ShallowWater>` over an inner `R`, LLF or HLLE, and `BedSource`, the `SourceTerm` of
Numerics. Both compute b* and h* with one shared function, so that they agree bit for bit.

Tests: on a flat bed the flux is the inner solver's, bitwise; at rest over a submerged step the
flux difference equals the source, bitwise, with g = 9.8 and dyadic h and b for which
½g(h*²_hi − h*²_lo) rounds differently, which the test asserts, such as h* = 0.75 and 0.6875; the
flux of the bed is zero; the flux and the source are mirror symmetric; h*_K = 0 and h*_K < 0, on
either side, clear the flag without a panic, in every build (Numerics).

One more test compares the source with hand-computed values for face states whose level h + b
differs. No other test here sees a source that omits the centred term or flips its sign: the term
is zero at rest, and mirror symmetry holds either way.

### m3-combinations

- `solver::problem`: `Variables for ShallowWater`, one named type per row of `m3-reference-rows`
  in `COMBINATIONS`, and the directions that a system can run along, in `Variables`: x, y and z for
  the others, x and y here. Init refuses another active axis, naming the key and the system.
- **Names that existing tests compare:** each combination's type name starts with its system's,
  `ShallowWater`, and each reference test file's copy of `RUNNERS` gets a line that gives that name
  to `tests/shallow_water_reference.rs`. In `problem.rs`, `Named` spells the solvers
  `hydrostatic LLF` and `hydrostatic HLLE`, as the rows do, and the system `shallow`, which the
  outputs record; the tests' `SystemName` spells it `Shallow`, as the rows do.
- `crates/solver/tests/shallow_water_reference.rs` (new): the contract over the solver, and every
  combination against its row. The listing test sees one more file.
- `RowChecksFailed`'s text also gives a bed step that reaches the water's surface as a cause.
- Tests: an unsubmerged bed step stops the run, and the test asserts on that message with its
  sweep and row, so that an unrelated panic does not pass; a depth that is not positive is refused
  naming its cell; every combination steps without allocating.
- The PR reports the suite's time in CI. If it binds, the lever is ADR-0042's split gate
  (point 6), not fewer combinations.

### m3-example

- **The example is named `shallow`:** `crates/solver/examples/shallow.rs`, `solver::shallow` (new)
  and the table `[shallow]`. Three existing tests of `xtask/src/determinism.rs` fix that name and
  its problems' names, and none of them needs an edit:
  - `the_problems_are_named_once_and_set_no_directory`: a problem's name is lower-case words of
    letters, joined by dashes;
  - `each_canonical_problem_runs_with_the_example_it_names`: it starts with the example's name and a
    dash, and its configuration has the example's table;
  - `the_canonical_set_covers_the_components_of_the_other_systems`: the example's name is the rows'
    system, `Shallow`, in lower case; each problem's scheme has a row; and exactly one problem whose
    name starts with `shallow-hydrostatic-llf-`, and one with `shallow-hydrostatic-hlle-`, runs that
    solver.
- **The task adds `"shallow"` to the `examples` of `//:determinism`,** the target
  `determinism_hash(name = "determinism", …)` in the root `BUILD.bazel`. The list holds
  `"advection"` and `"burgers"` today, and `m2-example` adds `"euler"`. It names the binaries that
  the test gets: without the new entry, the test fails on the example's first problem.
- `VariableNames` in `cli.rs` names the variables h, hu, hv and b.
- It is built as `m2-example`'s are. The keys choose a dam break (h, u, v on each side and x₀),
  the lake at rest over the bump or the step, the shear wave, or the steady flow. Every key is
  spelt out.
- Tests through `solver::cli::execute`: a missing or unknown key and a g that is not positive are
  refused by name; an active z axis is refused; the dam break passes the public moved-correctly
  check; the lake stays at rest; the shear wave meets its row's public ceiling.
- **The determinism hash** gets three problems. Existing lines must not change, so
  `RESULTS_VERSION` stays (ADR-20261217-0324):
  - `shallow-hydrostatic-hlle-dam-break-x`: PLM MC, hydrostatic HLLE and SSP-RK2;
  - `shallow-hydrostatic-llf-lake-x`, over the bump: PLM van Leer, hydrostatic LLF and SSP-RK3;
  - `shallow-steady-flow-x`: donor cell, hydrostatic HLLE and forward Euler. It is not named after
    its solver, since only one problem may be.

### m3-interface-review

The review that ADR-0035 and `docs/ARCHITECTURE.md` § 2 ask for, across advection, Burgers, Euler
and shallow water. **Its output is one policy ADR, which the maintainer accepts or rejects.** It is
a policy ADR, since it may amend ADR-0037. The ADR gives, for each trait of the equation-system
point and for those that take a system, what stays, what changes and why, and what "frozen" means
(open question 6). It changes no kernel: a change that it asks for becomes a task, in M4's plan or
in one of its own, after the maintainer has accepted it.

What this plan already knows it must cover:

- the face frame permutes three components, and shallow water has two;
- a variable that is constant in time lives in the conserved state (open question 1);
- admissibility is a trait of its own beside `WaveSpeedBounds`;
- the source takes face states and is in units of a flux difference, which fits Cartesian
  coordinates only. Static gravity, user sources and curvilinear coordinates may need the cell's
  state, its position and the time;
- `Coordinates::geometric_source` has a provisional signature and no caller;
- the equation of state has no trait (M2's open question 2);
- what MHD needs next: the normal magnetic field given by the face, and HLLD.

`docs/ARCHITECTURE.md` § 4(b) is updated to match. **Its test,**
`crates/kernels/tests/equation_systems.rs` (new), runs all four systems through one generic set of
checks of what the ADR says every system must do: conversions round-trip, the generic solvers'
flux of equal states is the physical flux, the signal range lies within `signal_speed_max`, and the
face frame round-trips. MHD joins it in M5. The test cannot show that the review is complete: the
maintainer's decision on the ADR is what does.

## Sources

- **Read by the planner:** Audusse et al. 2004, in its preprint, and Toro, Müller and Siviglia
  2020.
- **Read by a subagent, which reported the statements used here:** SWASHES (Delestre et al.,
  arXiv:1110.0288); Muñoz-Moncayo, Quezada de Luna and Ketcheson (arXiv:2209.12235); and
  Delestre, Cordier, Darboux and James (arXiv:1206.4986), who show that hydrostatic
  reconstruction gives wrong flows where a bed step is as high as the water is deep. M3 refuses
  the unsubmerged steps among those.
- **Not checked:** the published version of Audusse et al., Toro's books on shallow water, LeVeque's
  chapter 13, and Stoker's book. Nothing above rests on them alone.
- **The wave on a slope** rests on the derivation in Problems, checked by the planner's prototype
  against the equations, and on no published source. Mangeney, Heinrich and Roche (*Analytical
  solution for testing debris avalanche numerical models*, Pure Appl. Geophys. 157, 2000) solve a
  dam break on a slope, and may use the same change of frame. The planner could not get the text:
  `m3-reference-bed`'s session cites it if it reads it there.

The session that uses a statement checks it against its source, as in M2.

## Open questions for the code owner

All eight are decided by the code owner: questions 1 to 6 on 2026-12-24 in
<https://github.com/namicfd/nami/pull/1235#issuecomment-8025869016>, and questions 7 and 8, which
came up in review after it, in
<https://github.com/namicfd/nami/pull/1235#issuecomment-8034522267>. Each question keeps its options
and their reasons, and ends with the option that holds.

1. **Where the bed lives.**
   - (a) **In the state, as a fourth variable with zero flux.** Pro: outputs, checkpoints, ghost
     cells and PLM work as they are. Con: three registers and a flux for a constant; round-off can
     move it by an ulp or two under SSP-RK3; `docs/ARCHITECTURE.md` § 2 counts 3 variables.
   - (b) **A static field per block beside the state.** Pro: exactly constant, and less memory.
     Con: a new kind of block data, with its own ghost fill, output, checkpoint and
     reconstruction, designed from one example.

   Decided: (a), as recommended. The interface review takes it up again with M4 in view.

2. **The references for the source term.** Two ADRs bear on it. ADR-0042, point 2, anchors shallow
   water in "the exact dam break and the lake at rest", and in another line "source terms" in
   "SymPy-generated manufactured solutions". ADR-0007's table compares the lake at rest "exact or a
   few ULP", which nobody may change without you; round-off builds up over a run's steps.
   - (a) **The lake, to a few ULP a step, and the exact steady flow over a bump.**
     `m3-reference-contract` edits both ADRs to say so. Pro: both exact, no new tool. Con: it
     loosens ADR-0007's row, and neither problem is a moving solution over a bed; only the
     per-stage test of `m3-source-terms` then covers the error that this could hide.
   - (b) **(a), and an exact wave on a uniform slope:** a flat-bed solution seen from a frame that
     accelerates with the slope. Pro: it moves. Con: it is not periodic, so it needs a window away
     from the boundaries and more reference code.
   - (c) **(a), and a SymPy manufactured solution.** Pro: ADR-0042's line read literally. Con: the
     Python toolchain, a protected task in `tools/`, and a forcing term in the solver that depends
     on place and time. The lake's bound needs its edit under every option.

   Decided: (b), where the plan had recommended (a). `m3-reference-contract` may edit ADR-0007, for
   the lake's bound per step and that row only, and ADR-0042, for the two exact solutions as
   anchors; its PR still needs a code owner's approval.

3. **HLLC for shallow water.** § 3.1 of `docs/ARCHITECTURE.md` lists it.
   - (a) **With M4,** where shear in 2D flows makes the difference. Con: until then LLF and HLLE
     smear jumps in v.
   - (b) **In M3.** Pro: complete. Con: one more kernel task and 7 more rows, for a field that
     carries only v in 1D.

   Decided: (a), as recommended.

4. **Bed steps that reach the surface, and dry states.** ADR-0035 defers wet/dry fronts.
   - (a) **Stop the run,** with a message. Pro: no clamp, and no wrong flow computed silently.
     Con: no beaches or islands.
   - (b) **Audusse et al.'s max(0, h*),** counted and reported per step. Pro: robust over any bed.
     Con: it is a clamp, dry cells also need a rule for u = hu/h, and it opens the deferred topic.

   Decided: (a), as recommended.

5. **Friction.** No ADR names it.
   - (a) **Not in M3.** Pro: small. Con: the source-term point is tested by one real source.
   - (b) **Manning's law in M3.** Pro: a second source, so tuples too. Con: stiff in shallow water,
     so it needs an implicit step that nami does not have, and references of its own.

   Decided: (a), as recommended.

6. **What "frozen" means after the interface review.**
   - (a) **The ADR lists the traits, and a later PR that changes one edits that ADR.** Policy ADRs
     are protected, so such a PR reaches you. Pro: no machinery. Con: a PR that forgets the ADR is
     caught by review only.
   - (b) **(a), and a check** that compares the traits with a stored list. Pro: mechanical. Con: a
     new check for a mistake that has not happened.
   - (c) **No freeze:** the ADR records the review, and traits change like any code.

   Decided: (a), as recommended, with no new check.

7. **The dam break without an L1 error ceiling.** ADR-0007's table lists the dam break among the
   exact solutions of discontinuous problems, compared by "L1 error ceiling, one-sided rate
   bounds". The plan has neither. No derivation of a captured shock's L1 error is known, and
   ADR-20261215-2128 admits a measured ceiling only for formal order 2, as error · N², which the
   error at a shock does not follow. M2's open question 6 settled the same point for Euler; it does
   not speak of shallow water.
   - (a) **Derived checks only,** as in M2: moved correctly, the shock position and outflow. Pro: no
     new policy, and a wrong wave speed or star state still fails. Con: a bug that only adds
     dissipation at a shock passes while it stays under the separation ratios.
   - (b) **A measured L1 ceiling per row on each Riemann problem,** by a policy ADR that extends
     ADR-20261215-2128 to discontinuous problems. Pro: ADR-0007's row as written. Con: a policy
     change, and 14 rows times five problems of pinned ceilings.

   Decided: (a), as recommended.

8. **Rotation between x and y only.** ADR-0007's table asks for "a 1D problem rotated to y and z",
   and ADR-0042, point 4, for rotation along x, y and z. Shallow water has no velocity along z,
   which is the vertical, and init refuses an active z axis.
   - (a) **x and y only, for this system.** Pro: it is all that the equations have. Con: the two
     ADRs' text is not met to the letter.
   - (b) **(a), and a sentence in ADR-0042, point 4, that records it.** Pro: the ADR and the check
     agree. Con: one more policy edit in `m3-reference-contract`.

   Decided: (b).
